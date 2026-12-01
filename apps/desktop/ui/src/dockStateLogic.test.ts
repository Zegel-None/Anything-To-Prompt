import test from "node:test";
import assert from "node:assert/strict";
import {
  clampAnchorOffsetToViewport,
  collectActiveHitRectsFromSpecs,
  computeUnionHitRect,
  detectFloatingSnapCandidate,
  enforceEdgeRule,
  isPointInUnionWithMargin,
  normalizeTaskbarInsets,
  resolveExternalDockEdge,
  resolveNextLockedOpenOnExpand,
  resolveOrientationSwitch,
  shouldAcceptVisibilitySeq,
  shouldPushHitRects,
  shouldSuppressRehoverAfterRetract,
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

test("collectActiveHitRectsFromSpecs drops window/drag-handle/popup on collapse and bridges side-docked expanded rects", () => {
  const sample = [
    {
      kind: "edge",
      display: "flex",
      visibility: "visible",
      pointerEvents: "auto",
      left: 1902,
      top: 380,
      width: 18,
      height: 280,
    },
    {
      kind: "window",
      display: "block",
      visibility: "visible",
      pointerEvents: "auto",
      left: 1528,
      top: 120,
      width: 380,
      height: 760,
    },
    {
      kind: "drag-handle",
      display: "flex",
      visibility: "visible",
      pointerEvents: "auto",
      left: 1528,
      top: 96,
      width: 380,
      height: 28,
    },
    {
      kind: "popup",
      display: "block",
      visibility: "visible",
      pointerEvents: "auto",
      left: 1120,
      top: 400,
      width: 380,
      height: 280,
    },
  ];

  // When collapsed (`expanded = false`), ONLY the docked edge handle remains interactive -> desktop is 100% transparent!
  const collapsedRects = collectActiveHitRectsFromSpecs(sample, false, {
    dockEdge: "right",
    stageWidth: 1920,
    stageHeight: 1080,
  });
  assert.equal(collapsedRects.length, 1);
  assert.deepEqual(collapsedRects[0], { x: 1898, y: 376, w: 26, h: 288 });

  // When expanded (`expanded = true`), window is bridged to right edge (1920), drag-handle + edge + popup are all covered!
  const expandedRects = collectActiveHitRectsFromSpecs(
    sample.map((s) => (s.kind === "edge" ? { ...s, pointerEvents: "none" } : s)),
    true,
    { dockEdge: "right", stageWidth: 1920, stageHeight: 1080 },
  );
  assert.equal(expandedRects.length, 4);
  const union = computeUnionHitRect(expandedRects);
  assert.ok(union);
  // Covers from popup left (1116) all the way to screen right edge (>= 1920) and above drag handle (84)
  assert.ok(union.x <= 1116);
  assert.ok(union.x + union.w >= 1920);
  assert.ok(union.y <= 84);
  assert.equal(isPointInUnionWithMargin(1700, 66, union, 24), true);
  assert.equal(isPointInUnionWithMargin(900, 300, union, 24), false);
});

test("collectActiveHitRectsFromSpecs keeps docked edge hit rect at t=0ms while window is still off-screen sliding in", () => {
  const t0Specs = [
    {
      kind: "edge",
      display: "flex",
      visibility: "visible",
      pointerEvents: "none", // CSS already flipped to none at t=0ms of expanded=true
      left: 1902,
      top: 380,
      width: 18,
      height: 280,
    },
    {
      kind: "window",
      display: "block",
      visibility: "visible",
      pointerEvents: "auto",
      left: 1948, // still off-screen right at t=0ms before transform finishes
      top: 120,
      width: 380,
      height: 760,
    },
  ];
  const rects = collectActiveHitRectsFromSpecs(t0Specs, true, {
    dockEdge: "right",
    stageWidth: 1920,
    stageHeight: 1080,
  });
  // Must still have the right-edge hotzone so cursor on the edge never triggers 1-frame cursor-left!
  assert.equal(rects.length, 1);
  assert.ok(rects[0].x <= 1902 && rects[0].x + rects[0].w >= 1920);
});

test("shouldSuppressRehoverAfterRetract prevents same-second collapse/expand flapping", () => {
  assert.equal(shouldSuppressRehoverAfterRetract(1100, 1000, 450), true);
  assert.equal(shouldSuppressRehoverAfterRetract(1449, 1000, 450), true);
  assert.equal(shouldSuppressRehoverAfterRetract(1450, 1000, 450), false);
  assert.equal(shouldSuppressRehoverAfterRetract(1100, 0, 450), false);
});

test("detectFloatingSnapCandidate excludes accidental top-snap when dragging vertical sidebar via top handle", () => {
  // Moving less than 14px never snaps
  assert.equal(
    detectFloatingSnapCandidate({
      clientX: 1600,
      clientY: 12,
      stageW: 1920,
      workH: 1032,
      winLeft: 1500,
      winRight: 1880,
      winTop: 10,
      winBottom: 770,
      orientation: "vertical",
      gapPx: 12,
      movedDistancePx: 8,
      startedFromDragHandle: true,
    }),
    null,
  );

  // Vertical sidebar grabbed by top handle: winTop near top (14px) with cursor still at y=44 must NOT snap to top!
  assert.equal(
    detectFloatingSnapCandidate({
      clientX: 1400,
      clientY: 44,
      stageW: 1920,
      workH: 1032,
      winLeft: 1210,
      winRight: 1590,
      winTop: 14,
      winBottom: 774,
      orientation: "vertical",
      gapPx: 12,
      movedDistancePx: 80,
      startedFromDragHandle: true,
    }),
    null,
  );

  // Deliberately pushing cursor into top snap band (clientY <= 24) DOES snap to top
  assert.equal(
    detectFloatingSnapCandidate({
      clientX: 960,
      clientY: 18,
      stageW: 1920,
      workH: 1032,
      winLeft: 770,
      winRight: 1150,
      winTop: 14,
      winBottom: 774,
      orientation: "vertical",
      gapPx: 12,
      movedDistancePx: 80,
      startedFromDragHandle: true,
    }),
    "top",
  );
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
