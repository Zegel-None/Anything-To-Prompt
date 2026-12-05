import test from "node:test";
import assert from "node:assert/strict";
import {
  DEFAULT_MOTION_PARAMS,
  DOCK_EDGE_META,
  MOTION_PRESETS,
  computeCollapsedHandleVisuals,
  type DockMotionParams,
  type MotionPresetId,
} from "./motionConfig";

const DOCKED_EDGES = ["top", "bottom", "left", "right"] as const;

test("DEFAULT_MOTION_PARAMS uses ultra-slim 2px low-profile handle defaults and drops hideSideHandlesWhenIdle", () => {
  assert.equal(DEFAULT_MOTION_PARAMS.handleThicknessPx, 2);
  assert.equal(DEFAULT_MOTION_PARAMS.handleHoverThicknessPx, 4);
  assert.equal(DEFAULT_MOTION_PARAMS.handleLengthPx, 88);
  assert.equal(DEFAULT_MOTION_PARAMS.handleIdleOpacity, 0.32);
  assert.ok(DEFAULT_MOTION_PARAMS.handleIdleOpacity <= 0.36);
  assert.equal(DEFAULT_MOTION_PARAMS.sideHandleThicknessPx, 2);
  assert.equal(DEFAULT_MOTION_PARAMS.sideHandleHoverThicknessPx, 4);
  assert.equal(DEFAULT_MOTION_PARAMS.sideHandleLengthPx, 52);
  assert.equal(
    "hideSideHandlesWhenIdle" in
      (DEFAULT_MOTION_PARAMS as unknown as Record<string, unknown>),
    false,
    "deprecated hideSideHandlesWhenIdle flag must be removed",
  );
});

test("all MOTION_PRESETS stay aligned with 2px slim-line handle geometry", () => {
  const presetIds: MotionPresetId[] = ["snappy", "balanced", "silky"];
  for (const id of presetIds) {
    const params = MOTION_PRESETS[id].params;
    assert.equal(params.handleThicknessPx, 2, `${id} handleThicknessPx`);
    assert.equal(params.handleHoverThicknessPx, 4, `${id} handleHoverThicknessPx`);
    assert.equal(params.handleLengthPx, 88, `${id} handleLengthPx`);
    assert.ok(params.handleIdleOpacity <= 0.36, `${id} handleIdleOpacity`);
    assert.equal(params.sideHandleThicknessPx, 2, `${id} sideHandleThicknessPx`);
    assert.equal(
      params.sideHandleHoverThicknessPx,
      4,
      `${id} sideHandleHoverThicknessPx`,
    );
    assert.equal(params.sideHandleLengthPx, 52, `${id} sideHandleLengthPx`);
    assert.equal(
      "hideSideHandlesWhenIdle" in (params as unknown as Record<string, unknown>),
      false,
      `${id} must not carry hideSideHandlesWhenIdle`,
    );
  }
});

test("DOCK_EDGE_META describes consistent 2px slim-line behavior across all 4 docked edges", () => {
  for (const edge of DOCKED_EDGES) {
    const hint = DOCK_EDGE_META[edge].hint;
    assert.match(hint, /2px/, `${edge} hint should mention 2px slim line`);
    assert.doesNotMatch(
      hint,
      /无可见小把手|完全贴边隐藏/,
      `${edge} hint must not keep obsolete hidden-side-handle copy`,
    );
  }
});

test("computeCollapsedHandleVisuals renders strict 2px low-opacity slim lines without 0 0 0 1px ring when idle", () => {
  for (const edge of DOCKED_EDGES) {
    for (const isLight of [false, true]) {
      const visuals = computeCollapsedHandleVisuals({
        edge,
        isLight,
        hovered: false,
        unreadCount: 0,
        accentColor: "#3B82F6",
        motion: DEFAULT_MOTION_PARAMS,
      });

      const isHorizontal = edge === "top" || edge === "bottom";
      assert.equal(
        visuals.widthPx,
        isHorizontal ? 88 : 2,
        `${edge} idle widthPx (isLight=${isLight})`,
      );
      assert.equal(
        visuals.heightPx,
        isHorizontal ? 2 : 52,
        `${edge} idle heightPx (isLight=${isLight})`,
      );
      assert.equal(visuals.opacity, DEFAULT_MOTION_PARAMS.handleIdleOpacity);
      assert.ok(visuals.opacity <= 0.36, "idle opacity must remain <= 0.36");
      assert.doesNotMatch(
        visuals.boxShadow,
        /0 0 0 1px/,
        "idle slim line must NOT add outer 0 0 0 1px expanding border ring",
      );
      assert.equal(visuals.boxShadow, "0 0 1px rgba(15, 23, 42, 0.16)");
      assert.equal(
        visuals.backgroundColor,
        isLight ? "rgba(51, 65, 85, 0.44)" : "rgba(226, 232, 240, 0.46)",
      );
    }
  }
});

test("computeCollapsedHandleVisuals gently thickens to 4px with contrast outline on hover", () => {
  for (const edge of DOCKED_EDGES) {
    const visuals = computeCollapsedHandleVisuals({
      edge,
      isLight: false,
      hovered: true,
      unreadCount: 0,
      accentColor: "#3B82F6",
      motion: DEFAULT_MOTION_PARAMS,
    });

    const isHorizontal = edge === "top" || edge === "bottom";
    assert.equal(visuals.widthPx, isHorizontal ? 98 : 4, `${edge} hover widthPx`);
    assert.equal(visuals.heightPx, isHorizontal ? 4 : 66, `${edge} hover heightPx`);
    assert.equal(visuals.opacity, 0.86);
    assert.match(
      visuals.boxShadow,
      /0 0 0 1px/,
      "hovered state should provide clear contrast outline before expanding",
    );
  }
});

test("computeCollapsedHandleVisuals highlights unread state with 3.5-4px thickness and soft accent glow", () => {
  const accent = "#22C55E";
  for (const edge of DOCKED_EDGES) {
    const unreadIdle = computeCollapsedHandleVisuals({
      edge,
      isLight: true,
      hovered: false,
      unreadCount: 2,
      accentColor: accent,
      motion: DEFAULT_MOTION_PARAMS,
    });
    const unreadHovered = computeCollapsedHandleVisuals({
      edge,
      isLight: true,
      hovered: true,
      unreadCount: 2,
      accentColor: accent,
      motion: DEFAULT_MOTION_PARAMS,
    });

    const isHorizontal = edge === "top" || edge === "bottom";
    const idleThickness = isHorizontal ? unreadIdle.heightPx : unreadIdle.widthPx;
    const hoverThickness = isHorizontal
      ? unreadHovered.heightPx
      : unreadHovered.widthPx;

    assert.ok(
      idleThickness >= 3.5 && idleThickness <= 4,
      `${edge} unread idle thickness should be 3.5..4px, got ${idleThickness}`,
    );
    assert.ok(
      hoverThickness >= 3.5 && hoverThickness <= 4,
      `${edge} unread hover thickness should be 3.5..4px, got ${hoverThickness}`,
    );
    assert.equal(unreadIdle.backgroundColor, accent);
    assert.equal(unreadHovered.backgroundColor, accent);
    assert.equal(unreadIdle.opacity, 0.9);
    assert.equal(unreadHovered.opacity, 0.9);
    assert.ok(
      unreadIdle.boxShadow.includes(accent),
      "unread glow should reference accentColor",
    );
    assert.doesNotMatch(
      unreadIdle.boxShadow,
      /0 0 0 1px/,
      "unread glow should stay soft without hard 1px border ring",
    );
  }
});

test("computeCollapsedHandleVisuals respects custom DockMotionParams dimensions and opacity", () => {
  const custom: DockMotionParams = {
    ...DEFAULT_MOTION_PARAMS,
    handleThicknessPx: 2,
    handleHoverThicknessPx: 5,
    handleLengthPx: 96,
    handleIdleOpacity: 0.28,
    sideHandleThicknessPx: 2,
    sideHandleHoverThicknessPx: 5,
    sideHandleLengthPx: 60,
  };

  const bottomIdle = computeCollapsedHandleVisuals({
    edge: "bottom",
    isLight: false,
    hovered: false,
    unreadCount: 0,
    accentColor: "#8B5CF6",
    motion: custom,
  });
  assert.equal(bottomIdle.widthPx, 96);
  assert.equal(bottomIdle.heightPx, 2);
  assert.equal(bottomIdle.opacity, 0.28);

  const rightHover = computeCollapsedHandleVisuals({
    edge: "right",
    isLight: false,
    hovered: true,
    unreadCount: 0,
    accentColor: "#8B5CF6",
    motion: custom,
  });
  assert.equal(rightHover.widthPx, 5);
  assert.equal(rightHover.heightPx, 74);
});
