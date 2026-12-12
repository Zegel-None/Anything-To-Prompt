import test from "node:test";
import assert from "node:assert/strict";
import {
  bridgeWindowRectToDockedEdge,
  clampAnchorOffsetToViewport,
  collectActiveHitRectsFromSpecs,
  computeEffectiveVerticalHeight,
  computeUnionHitRect,
  computeVerticalFlyoutLayout,
  computeVerticalHeightResize,
  computeWidthResize,
  detectFloatingSnapCandidate,
  enforceEdgeRule,
  isPointerInTopHandleProximity,
  isPointInUnionWithMargin,
  matchSessionModelAndEffort,
  normalizeTaskbarInsets,
  resolveDockEdgeChange,
  resolveExternalDockEdge,
  resolveNextLockedOpenOnExpand,
  resolveOrientationSwitch,
  shouldAcceptVisibilitySeq,
  shouldPushHitRects,
  shouldSuppressRehoverAfterRetract,
  shouldToggleOrientationOnHandleTap,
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

test("horizontal bar snaps to Left/Right and auto-switches to vertical while vertical stays vertical on Top/Bottom (#2)", () => {
  const snapLeft = detectFloatingSnapCandidate({
    clientX: 12,
    clientY: 500,
    stageW: 1920,
    workH: 1032,
    winLeft: 4,
    winRight: 644,
    winTop: 450,
    winBottom: 540,
    orientation: "horizontal",
    gapPx: 12,
    movedDistancePx: 120,
    startedFromDragHandle: true,
  });
  assert.equal(snapLeft, "left");

  const snapRight = detectFloatingSnapCandidate({
    clientX: 1908,
    clientY: 500,
    stageW: 1920,
    workH: 1032,
    winLeft: 1276,
    winRight: 1916,
    winTop: 450,
    winBottom: 540,
    orientation: "horizontal",
    gapPx: 12,
    movedDistancePx: 120,
    startedFromDragHandle: true,
  });
  assert.equal(snapRight, "right");

  // Horizontal -> Left/Right transitions to Vertical
  const hToLeft = resolveDockEdgeChange("horizontal", "left", { x: 100, y: 40 });
  assert.equal(hToLeft.orientation, "vertical");
  assert.equal(hToLeft.edge, "left");
  assert.deepEqual(hToLeft.anchorOffset, { x: 0, y: 40 });

  // Vertical -> Top/Bottom stays Vertical (directionality invariant!)
  const vToTop = resolveDockEdgeChange("vertical", "top", { x: 0, y: 60 }, { x: 80, y: 0 });
  assert.equal(vToTop.orientation, "vertical");
  assert.equal(vToTop.edge, "top");
  assert.deepEqual(vToTop.anchorOffset, { x: 80, y: 0 });

  const vToBottom = resolveDockEdgeChange("vertical", "bottom", { x: 0, y: -30 }, { x: -45, y: 0 });
  assert.equal(vToBottom.orientation, "vertical");
  assert.equal(vToBottom.edge, "bottom");
  assert.deepEqual(vToBottom.anchorOffset, { x: -45, y: 0 });
});

test("computeWidthResize expands horizontal bar symmetrically around center and vertical single-sided (#15)", () => {
  // Horizontal right-drag +50px -> width increases by +100px, anchorOffset.x stays locked at 40!
  const hRight = computeWidthResize({
    orientation: "horizontal",
    edge: "bottom",
    side: "right",
    dx: 50,
    startW: 640,
    startOffsetX: 40,
    minW: 440,
    maxW: 920,
    stageW: 1920,
    gapPx: 12,
  });
  assert.deepEqual(hRight, { width: 740, offsetX: 40 });

  // Horizontal left-drag -40px (pulling left outward) -> width increases by +80px, offsetX still 40!
  const hLeft = computeWidthResize({
    orientation: "horizontal",
    edge: "floating",
    side: "left",
    dx: -40,
    startW: 640,
    startOffsetX: 40,
    minW: 440,
    maxW: 920,
    stageW: 1920,
    gapPx: 12,
  });
  assert.deepEqual(hLeft, { width: 720, offsetX: 40 });

  // Vertical floating right-drag +60px -> width +60px, offsetX shifts +30px so left edge stays pinned
  const vFloat = computeWidthResize({
    orientation: "vertical",
    edge: "floating",
    side: "right",
    dx: 60,
    startW: 380,
    startOffsetX: 100,
    minW: 300,
    maxW: 560,
    stageW: 1920,
    gapPx: 12,
  });
  assert.deepEqual(vFloat, { width: 440, offsetX: 130 });
});

test("computeVerticalHeightResize resizes vertical sidebar top/bottom within clamped range (#3)", () => {
  const expandBottom = computeVerticalHeightResize({
    edge: "right",
    side: "bottom",
    dy: 80,
    startH: 540,
    startOffsetY: 0,
    minH: 320,
    maxH: 860,
    workH: 1032,
    gapPx: 12,
  });
  assert.deepEqual(expandBottom, { height: 620, offsetY: 40 });

  const shrinkTop = computeVerticalHeightResize({
    edge: "right",
    side: "top",
    dy: 60,
    startH: 540,
    startOffsetY: 0,
    minH: 320,
    maxH: 860,
    workH: 1032,
    gapPx: 12,
  });
  assert.deepEqual(shrinkTop, { height: 480, offsetY: 30 });

  // Clamp at minH (320)
  const clampedMin = computeVerticalHeightResize({
    edge: "top",
    side: "bottom",
    dy: -500,
    startH: 540,
    startOffsetY: 0,
    minH: 320,
    maxH: 860,
    workH: 1032,
    gapPx: 12,
  });
  assert.deepEqual(clampedMin, { height: 320, offsetY: 0 });
});

test("shouldToggleOrientationOnHandleTap accepts crisp double-click and rejects drags >= 4px (#16)", () => {
  assert.equal(
    shouldToggleOrientationOnHandleTap({
      nowMs: 1220,
      lastTapMs: 1000,
      dragDistancePx: 1.5,
      tapGapPx: 3,
    }),
    true,
  );
  // Drag distance >= 4px must NEVER misfire orientation toggle
  assert.equal(
    shouldToggleOrientationOnHandleTap({
      nowMs: 1200,
      lastTapMs: 1000,
      dragDistancePx: 4,
      tapGapPx: 2,
    }),
    false,
  );
  // Too slow (> 320ms)
  assert.equal(
    shouldToggleOrientationOnHandleTap({
      nowMs: 1450,
      lastTapMs: 1000,
      dragDistancePx: 0,
      tapGapPx: 0,
    }),
    false,
  );
});

test("matchSessionModelAndEffort resolves provider::model IDs and valid per-model effort (#11)", () => {
  const models = [
    {
      id: "openai::gpt-5.4",
      efforts: [{ id: "low" }, { id: "medium" }, { id: "high" }],
      defaultEffort: "medium",
    },
    {
      id: "anthropic::claude-sonnet-4-6",
      efforts: [{ id: "standard" }, { id: "extended" }],
      defaultEffort: "standard",
    },
  ];
  // Suffix match when session reports bare model id
  assert.deepEqual(
    matchSessionModelAndEffort(models, "gpt-5.4", "HIGH", "anthropic::claude-sonnet-4-6", "standard"),
    { model: "openai::gpt-5.4", effort: "high" },
  );
  // Switches to matched model's defaultEffort if previous effort doesn't belong to new model
  assert.deepEqual(
    matchSessionModelAndEffort(models, "anthropic::claude-sonnet-4-6", null, "openai::gpt-5.4", "high"),
    { model: "anthropic::claude-sonnet-4-6", effort: "standard" },
  );
  // Clears stale effort when matched model (e.g. Orchestrator) exposes no independent efforts
  const withOrchestrator = [
    ...models,
    { id: "gemini-pro-orchestrator-neon", efforts: [] },
  ];
  assert.deepEqual(
    matchSessionModelAndEffort(withOrchestrator, "gemini-pro-orchestrator-neon", null, "openai::gpt-5.4", "high"),
    { model: "gemini-pro-orchestrator-neon", effort: "" },
  );
});

test("isPointerInTopHandleProximity triggers only near top-center handle halo", () => {
  const win = { left: 500, top: 400, width: 720, height: 96 };
  // cx = 860, halfW = min(max(72, 720 * 0.14 = 100.8), 88) = 88
  // Inside 22px halo just above the bar
  assert.equal(isPointerInTopHandleProximity(860, 386, win), true);
  // Inside top 8px bezel inside the bar
  assert.equal(isPointerInTopHandleProximity(910, 405, win), true);
  // Outside horizontal ±88px band around top-center
  assert.equal(isPointerInTopHandleProximity(760, 402, win), false);
  assert.equal(isPointerInTopHandleProximity(960, 402, win), false);
  // Main body below top 8px bezel stays unobtrusive
  assert.equal(isPointerInTopHandleProximity(860, 414, win), false);
  // More than 22px above the bar stays hidden
  assert.equal(isPointerInTopHandleProximity(860, 372, win), false);
});

test("computeEffectiveVerticalHeight preserves 860px on 1080p@100% and clamps cleanly on 1080p@125% secondary monitor", () => {
  const primary = computeEffectiveVerticalHeight(
    860,
    1080,
    { top: 0, bottom: 48, left: 0, right: 0 },
    12,
  );
  assert.equal(primary, 860);

  // 1920x1080 @ 125% DPI => 1536x864 DIP, taskbar 48 DIP => workH=816 DIP.
  // Must leave >= 48px clearance (top 3-section handle + bottom resize handle above taskbar).
  const secondary = computeEffectiveVerticalHeight(
    860,
    864,
    { top: 0, bottom: 48, left: 0, right: 0 },
    12,
  );
  assert.equal(secondary, 768);
  assert.ok(secondary <= 864 - 48 - 48);

  // Dragging bottom edge upward from clamped 768px shrinks 1:1 without jumping
  const shrunk = computeVerticalHeightResize({
    edge: "floating",
    side: "bottom",
    dy: -80,
    startH: secondary,
    startOffsetY: 0,
    minH: 320,
    maxH: 860,
    workH: 816,
    gapPx: 12,
  });
  assert.equal(shrunk.height, 688);
  assert.equal(shrunk.offsetY, -40);
});

test("computeVerticalFlyoutLayout shifts flyout upward past railTop=0 to stay inside viewport", () => {
  // Lower vertical rail (e.g., railTop=480 on 864px viewport) opening a 340px Model flyout at rowTop=180
  const layout = computeVerticalFlyoutLayout({
    hoveredRowTop: 180,
    railTop: 480,
    viewportHeight: 864,
    flyoutHeight: 340,
  });
  // Max allowed bottom = 864 - 12 = 852; 480 + top + 340 <= 852 => top <= 32
  assert.ok(480 + layout.top + 340 <= 864 - 12);
  assert.ok(480 + layout.top >= 12);

  // Even when the rail sits very close to the bottom (railTop=540, rowTop=200), top goes negative instead of overflowing bottom
  const lowRail = computeVerticalFlyoutLayout({
    hoveredRowTop: 200,
    railTop: 540,
    viewportHeight: 864,
    flyoutHeight: 340,
  });
  assert.ok(lowRail.top < 0);
  assert.ok(540 + lowRail.top + 340 <= 864 - 12);
});

test("detectFloatingSnapCandidate respects Top/Left/Right taskbar work boundaries", () => {
  // Top taskbar = 48px -> workTop = 48; cursor at y=60 is inside [48, 72] top snap band
  assert.equal(
    detectFloatingSnapCandidate({
      clientX: 960,
      clientY: 60,
      stageW: 1920,
      workH: 1032,
      workLeft: 0,
      workTop: 48,
      workRight: 1920,
      workBottom: 1080,
      winLeft: 650,
      winRight: 1270,
      winTop: 62,
      winBottom: 154,
      orientation: "horizontal",
      gapPx: 12,
      movedDistancePx: 60,
      startedFromDragHandle: true,
    }),
    "top",
  );

  // Left taskbar = 64px -> workLeft = 64; cursor at x=80 is inside [64, 88] left snap band
  assert.equal(
    detectFloatingSnapCandidate({
      clientX: 80,
      clientY: 500,
      stageW: 1920,
      workH: 1080,
      workLeft: 64,
      workTop: 0,
      workRight: 1920,
      workBottom: 1080,
      winLeft: 76,
      winRight: 448,
      winTop: 300,
      winBottom: 800,
      orientation: "vertical",
      gapPx: 12,
      movedDistancePx: 90,
      startedFromDragHandle: true,
    }),
    "left",
  );

  // Right taskbar = 64px -> workRight = 1856; cursor at x=1840 is inside [1832, 1856] right snap band
  assert.equal(
    detectFloatingSnapCandidate({
      clientX: 1840,
      clientY: 500,
      stageW: 1920,
      workH: 1080,
      workLeft: 0,
      workTop: 0,
      workRight: 1856,
      workBottom: 1080,
      winLeft: 1472,
      winRight: 1844,
      winTop: 300,
      winBottom: 800,
      orientation: "vertical",
      gapPx: 12,
      movedDistancePx: 90,
      startedFromDragHandle: true,
    }),
    "right",
  );
});

test("bridgeWindowRectToDockedEdge stops at taskbar inner seam and reaches monitor border when inset is 0", () => {
  // Bottom taskbar 48px on 1080p stage -> bridged bottom hit rect stops at y+h = 1032 (taskbar stays clickable!)
  const bottomBridged = bridgeWindowRectToDockedEdge(
    { x: 600, y: 920, w: 640, h: 100 },
    "bottom",
    1920,
    1080,
    { top: 0, bottom: 48, left: 0, right: 0 },
  );
  assert.equal(bottomBridged.y + bottomBridged.h, 1032);

  // Fullscreen / auto-hide (bottom inset = 0) -> bridges all the way to 1080
  const bottomFullscreen = bridgeWindowRectToDockedEdge(
    { x: 600, y: 968, w: 640, h: 100 },
    "bottom",
    1920,
    1080,
    { top: 0, bottom: 0, left: 0, right: 0 },
  );
  assert.equal(bottomFullscreen.y + bottomFullscreen.h, 1080);

  // Top taskbar 48px -> bridged top hit rect starts at y = 48
  const topBridged = bridgeWindowRectToDockedEdge(
    { x: 600, y: 60, w: 640, h: 100 },
    "top",
    1920,
    1080,
    { top: 48, bottom: 0, left: 0, right: 0 },
  );
  assert.equal(topBridged.y, 48);
  assert.equal(topBridged.h, 112);

  // Left taskbar 64px -> bridged left hit rect starts at x = 64
  const leftBridged = bridgeWindowRectToDockedEdge(
    { x: 76, y: 200, w: 380, h: 520 },
    "left",
    1920,
    1080,
    { top: 0, bottom: 0, left: 64, right: 0 },
  );
  assert.equal(leftBridged.x, 64);
  assert.equal(leftBridged.w, 392);

  // Right taskbar 64px -> bridged right hit rect ends at x+w = 1856
  const rightBridged = bridgeWindowRectToDockedEdge(
    { x: 1464, y: 200, w: 380, h: 520 },
    "right",
    1920,
    1080,
    { top: 0, bottom: 0, left: 0, right: 64 },
  );
  assert.equal(rightBridged.x + rightBridged.w, 1856);
});

test("collectActiveHitRectsFromSpecs yields empty rects when Option B suppresses collapsed edge in fullscreen", () => {
  const rects = collectActiveHitRectsFromSpecs([], false, {
    dockEdge: "bottom",
    stageWidth: 1920,
    stageHeight: 1080,
    taskbarInsets: { top: 0, bottom: 0, left: 0, right: 0 },
  });
  assert.deepEqual(rects, []);
});

