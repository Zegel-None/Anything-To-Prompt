import test from "node:test";
import assert from "node:assert/strict";
import {
  clampAnchorOffsetToViewport,
  collectActiveHitRectsFromSpecs,
  enforceEdgeRule,
  normalizeTaskbarInsets,
  resolveExternalDockEdge,
  resolveNextLockedOpenOnExpand,
  resolveOrientationSwitch,
  shouldAcceptVisibilitySeq,
  shouldPushHitRects,
} from "./dockStateLogic";

test("enforceEdgeRule forbids left/right in horizontal mode and allows all in vertical", () => {
  assert.equal(enforceEdgeRule("horizontal", "left"), "bottom");
  assert.equal(enforceEdgeRule("horizontal", "right"), "bottom");
  assert.equal(enforceEdgeRule("horizontal", "top"), "top");
  assert.equal(enforceEdgeRule("horizontal", "bottom"), "bottom");
  assert.equal(enforceEdgeRule("horizontal", "floating"), "floating");

  assert.equal(enforceEdgeRule("vertical", "left"), "left");
  assert.equal(enforceEdgeRule("vertical", "right"), "right");
  assert.equal(enforceEdgeRule("vertical", "top"), "top");
  assert.equal(enforceEdgeRule("vertical", "bottom"), "bottom");
});

test("resolveExternalDockEdge auto-switches horizontal bar to vertical when left/right requested", () => {
  const leftRes = resolveExternalDockEdge("horizontal", "left", { x: 120, y: 45 });
  assert.equal(leftRes.orientation, "vertical");
  assert.equal(leftRes.edge, "left");
  assert.deepEqual(leftRes.anchorOffset, { x: 0, y: 45 });

  const floatRes = resolveExternalDockEdge("horizontal", "none", { x: 80, y: -30 });
  assert.equal(floatRes.orientation, "horizontal");
  assert.equal(floatRes.edge, "floating");
  assert.deepEqual(floatRes.anchorOffset, { x: 80, y: -30 });
});

test("resolveOrientationSwitch moves side-docked vertical back to centered bottom horizontal", () => {
  const toHoriz = resolveOrientationSwitch("vertical", "right", { x: 0, y: 180 });
  assert.equal(toHoriz.orientation, "horizontal");
  assert.equal(toHoriz.edge, "bottom");
  assert.deepEqual(toHoriz.anchorOffset, { x: 0, y: 0 });

  const toVert = resolveOrientationSwitch("horizontal", "bottom", { x: -90, y: 0 });
  assert.equal(toVert.orientation, "vertical");
  assert.equal(toVert.edge, "bottom");
  assert.deepEqual(toVert.anchorOffset, { x: -90, y: 0 });
});

test("resolveNextLockedOpenOnExpand never downgrades locked-open summon on late hover timer", () => {
  assert.equal(resolveNextLockedOpenOnExpand("double-ctrl-docked", false, false), true);
  assert.equal(resolveNextLockedOpenOnExpand("hover-bar", false, false), false);
  // Regression guard for Symptom 3: if already summoned & lockedOpen, a late hover-bar/hover-edge must keep lockedOpen=true!
  assert.equal(resolveNextLockedOpenOnExpand("hover-bar", true, true), true);
  assert.equal(resolveNextLockedOpenOnExpand("hover-edge", true, true), true);
});

test("normalizeTaskbarInsets isolates per-edge taskbar thicknesses and rejects absurd values", () => {
  assert.deepEqual(
    normalizeTaskbarInsets({
      widthDip: 1920,
      heightDip: 1080,
      taskbarHeightDip: 0,
      taskbarLeftDip: 56,
      taskbarTopDip: 0,
      taskbarRightDip: 0,
      scaleFactor: 1.25,
    }),
    { top: 0, bottom: 0, left: 56, right: 0 },
  );

  // Rejects transient bogus thickness (e.g. 1920px during RDP desktop switch)
  assert.deepEqual(
    normalizeTaskbarInsets(
      {
        widthDip: 2560,
        heightDip: 1440,
        taskbarHeightDip: 1536,
        scaleFactor: 1.0,
      },
      44,
    ),
    { top: 0, bottom: 44, left: 0, right: 0 },
  );
});

test("shouldPushHitRects forces IPC push after stage-resynced even when CSS rect signature matches", () => {
  const rects = [{ x: 640, y: 1012, w: 172, h: 32 }];
  const first = shouldPushHitRects(rects, "__init__");
  assert.equal(first.push, true);

  const unchanged = shouldPushHitRects(rects, first.nextSignature);
  assert.equal(unchanged.push, false);

  // After Rust `invalidate_stage_hit_rects()` + `"stage-resynced"`, signature is reset to `__force_resync__`:
  const forced = shouldPushHitRects(rects, "__force_resync__");
  assert.equal(forced.push, true);
  assert.equal(forced.nextSignature, first.nextSignature);
});

test("clampAnchorOffsetToViewport keeps off-center bar inside smaller high-DPI display", () => {
  const clamped = clampAnchorOffsetToViewport(
    { x: 780, y: 400 },
    "bottom",
    1280,
    720,
    640,
    92,
    { top: 0, bottom: 48, left: 0, right: 0 },
    12,
  );
  // maxOffsetX = floor((1280 - 640) / 2 - 12) = 308
  assert.deepEqual(clamped, { x: 308, y: 0 });
});

test("collectActiveHitRectsFromSpecs drops window/popup rects immediately on collapse and keeps docked edge handle", () => {
  const sample = [
    {
      kind: "edge",
      display: "flex",
      visibility: "visible",
      pointerEvents: "auto",
      left: 854,
      top: 1008,
      width: 212,
      height: 24,
    },
    {
      kind: "window",
      display: "block",
      visibility: "visible",
      pointerEvents: "auto",
      left: 580,
      top: 920,
      width: 760,
      height: 92,
    },
    {
      kind: "popup",
      display: "block",
      visibility: "visible",
      pointerEvents: "auto",
      left: 600,
      top: 620,
      width: 480,
      height: 280,
    },
  ];

  // When collapsed (`expanded = false`), ONLY the docked edge handle remains interactive -> desktop is 100% transparent!
  const collapsedRects = collectActiveHitRectsFromSpecs(sample, false);
  assert.equal(collapsedRects.length, 1);
  assert.deepEqual(collapsedRects[0], { x: 850, y: 1004, w: 220, h: 32 });

  // When expanded (`expanded = true`), window + popup rects are active and edge handle is excluded!
  const expandedRects = collectActiveHitRectsFromSpecs(sample, true);
  assert.equal(expandedRects.length, 2);
  assert.deepEqual(expandedRects[0], { x: 568, y: 892, w: 784, h: 128 });
  assert.deepEqual(expandedRects[1], { x: 596, y: 616, w: 488, h: 288 });
});

test("shouldAcceptVisibilitySeq rejects out-of-order stale visibility IPC updates", () => {
  const s1 = shouldAcceptVisibilitySeq(1, 0);
  assert.deepEqual(s1, { accept: true, nextSeq: 1 });

  const s2 = shouldAcceptVisibilitySeq(2, s1.nextSeq);
  assert.deepEqual(s2, { accept: true, nextSeq: 2 });

  // Stale seq=1 arriving after seq=2 MUST be rejected!
  const stale = shouldAcceptVisibilitySeq(1, s2.nextSeq);
  assert.deepEqual(stale, { accept: false, nextSeq: 2 });
});
