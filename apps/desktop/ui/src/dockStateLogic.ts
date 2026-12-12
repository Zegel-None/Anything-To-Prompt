import type { BarOrientation, DockEdge } from "./motionConfig";
import type { HitRectDip, MonitorMetricsDip } from "./tauriBridge";

export interface AnchorOffset {
  x: number;
  y: number;
}

export interface TaskbarInsetsDip {
  top: number;
  bottom: number;
  left: number;
  right: number;
}

const MAX_REASONABLE_INSET_DIP = 140;

/**
 * Enforces the horizontal/vertical edge docking rule:
 * - Horizontal bar forbids Left/Right docking (falls back to Bottom).
 * - Vertical sidebar allows all 4 edges + Floating.
 */
export function enforceEdgeRule(
  orientation: BarOrientation,
  edge: DockEdge,
): DockEdge {
  if (orientation === "horizontal" && (edge === "left" || edge === "right")) {
    return "bottom";
  }
  return edge;
}

/**
 * Parses a raw edge string from native Rust (`"none"`, `"floating"`, `"top"`, `"bottom"`, `"left"`, `"right"`)
 * and resolves both `orientation` and `edge`:
 * - Requesting `"left"` or `"right"` while in `"horizontal"` auto-switches `orientation` to `"vertical"`
 *   (matching `apply_dock_edge_inner` in `lib.rs`) instead of silently snapping back to `"bottom"`.
 */
export function resolveExternalDockEdge(
  curOrientation: BarOrientation,
  rawEdge: string | undefined | null,
  curOffset: AnchorOffset,
): {
  orientation: BarOrientation;
  edge: DockEdge;
  anchorOffset: AnchorOffset;
} {
  const norm = (rawEdge ?? "").trim().toLowerCase();
  const mapped: DockEdge =
    norm === "top" || norm === "bottom" || norm === "left" || norm === "right"
      ? norm
      : "floating";
  const nextOrientation: BarOrientation =
    mapped === "left" || mapped === "right" ? "vertical" : curOrientation;
  const validEdge = enforceEdgeRule(nextOrientation, mapped);
  const nextOffset: AnchorOffset =
    validEdge === "top" || validEdge === "bottom"
      ? { x: curOffset.x, y: 0 }
      : validEdge === "left" || validEdge === "right"
        ? { x: 0, y: curOffset.y }
        : curOffset;
  return {
    orientation: nextOrientation,
    edge: validEdge,
    anchorOffset: nextOffset,
  };
}

/**
 * Resolves switching between `"horizontal"` and `"vertical"` (either toggle or explicit target):
 * - Switching from `"vertical"` docked on `"left"`/`"right"` to `"horizontal"` moves cleanly to `"bottom"`
 *   and resets `{ x: 0, y: 0 }` so a side-dock `y` offset never leaves stale state.
 * - Switching from `"horizontal"` to `"vertical"` preserves `"top"`, `"bottom"`, or `"floating"` and axis offset.
 */
export function resolveOrientationSwitch(
  curOrientation: BarOrientation,
  curEdge: DockEdge,
  curOffset: AnchorOffset,
  explicitTarget?: BarOrientation,
): {
  orientation: BarOrientation;
  edge: DockEdge;
  anchorOffset: AnchorOffset;
} {
  const nextOrientation: BarOrientation =
    explicitTarget ?? (curOrientation === "horizontal" ? "vertical" : "horizontal");
  const nextEdge = enforceEdgeRule(nextOrientation, curEdge);
  let nextOffset = curOffset;
  if (nextEdge !== curEdge) {
    nextOffset = { x: 0, y: 0 };
  } else if (nextEdge === "top" || nextEdge === "bottom") {
    nextOffset = { x: curOffset.x, y: 0 };
  } else if (nextEdge === "left" || nextEdge === "right") {
    nextOffset = { x: 0, y: curOffset.y };
  }
  return {
    orientation: nextOrientation,
    edge: nextEdge,
    anchorOffset: nextOffset,
  };
}

function clampInset(v: number | undefined, fallback: number): number {
  if (typeof v !== "number" || !Number.isFinite(v)) return fallback;
  if (v < 0 || v > MAX_REASONABLE_INSET_DIP) return fallback;
  return Math.round(v);
}

/**
 * Extracts per-edge taskbar DIP insets from `MonitorMetricsDip`, preventing a Left/Right/Top taskbar
 * or transient invalid desktop mode value from polluting bottom clearance.
 */
export function normalizeTaskbarInsets(
  metrics: Partial<MonitorMetricsDip> | null | undefined,
  fallbackBottomDip = 44,
): TaskbarInsetsDip {
  if (!metrics) {
    return { top: 0, bottom: fallbackBottomDip, left: 0, right: 0 };
  }
  return {
    top: clampInset(metrics.taskbarTopDip, 0),
    bottom: clampInset(metrics.taskbarHeightDip, fallbackBottomDip),
    left: clampInset(metrics.taskbarLeftDip, 0),
    right: clampInset(metrics.taskbarRightDip, 0),
  };
}

/**
 * Clamps `anchorOffset` to the live stage viewport so resolution/DPI/monitor changes or orientation
 * switches never leave the bar or collapsed dock handle parked outside visible bounds.
 */
export function clampAnchorOffsetToViewport(
  offset: AnchorOffset,
  edge: DockEdge,
  stageW: number,
  stageH: number,
  winW: number,
  winH: number,
  insets: TaskbarInsetsDip,
  gapPx: number,
): AnchorOffset {
  const availW = Math.max(320, stageW - insets.left - insets.right);
  const availH = Math.max(240, stageH - insets.top - insets.bottom);
  const maxOffsetX = Math.max(0, Math.floor((availW - winW) / 2 - gapPx));
  const maxOffsetY = Math.max(0, Math.floor((availH - winH) / 2 - gapPx));
  const clamp = (v: number, lo: number, hi: number) =>
    Math.max(lo, Math.min(hi, Math.round(v)));

  if (edge === "left" || edge === "right") {
    return { x: 0, y: clamp(offset.y, -maxOffsetY, maxOffsetY) };
  }
  if (edge === "top" || edge === "bottom") {
    return { x: clamp(offset.x, -maxOffsetX, maxOffsetX), y: 0 };
  }
  return {
    x: clamp(offset.x, -maxOffsetX, maxOffsetX),
    y: clamp(offset.y, -maxOffsetY, maxOffsetY),
  };
}

/**
 * Resolves whether `onExpand(reason)` should keep `lockedOpen = true`.
 * Prevents a late hover timer (`hover-edge` / `hover-bar`) from downgrading an already locked-open
 * Double-Ctrl summon or clicked bar back to ephemeral hover-peek (`lockedOpen = false`).
 */
export function resolveNextLockedOpenOnExpand(
  reason: string,
  alreadyExpanded: boolean,
  alreadyLockedOpen: boolean,
): boolean {
  const isPureHoverPeek = reason === "hover-edge" || reason === "hover-bar";
  if (!isPureHoverPeek) return true;
  if (alreadyExpanded && alreadyLockedOpen) return true;
  return false;
}

export const HIT_RECT_SYNC_DELAYS_MS = [24, 72, 140, 220, 320, 440] as const;
export const STAGE_UNION_LEAVE_MARGIN_PX = 24;
export const REHOVER_COOLDOWN_AFTER_RETRACT_MS = 450;
export const DRAG_MOVED_ENOUGH_PX = 14;

export interface RawHitElementSpec {
  kind?: string;
  display: string;
  visibility: string;
  pointerEvents: string;
  left: number;
  top: number;
  width: number;
  height: number;
}

export interface HitRectCollectOptions {
  dockEdge?: DockEdge;
  stageWidth?: number;
  stageHeight?: number;
  taskbarInsets?: TaskbarInsetsDip;
}

/**
 * Computes the union bounding box (DIP) across all non-empty hit rects.
 */
export function computeUnionHitRect(rects: HitRectDip[]): HitRectDip | null {
  let minX = Number.POSITIVE_INFINITY;
  let minY = Number.POSITIVE_INFINITY;
  let maxR = Number.NEGATIVE_INFINITY;
  let maxB = Number.NEGATIVE_INFINITY;
  let any = false;
  for (const r of rects) {
    if (r.w <= 0 || r.h <= 0) continue;
    any = true;
    minX = Math.min(minX, r.x);
    minY = Math.min(minY, r.y);
    maxR = Math.max(maxR, r.x + r.w);
    maxB = Math.max(maxB, r.y + r.h);
  }
  if (!any || maxR <= minX || maxB <= minY) return null;
  return {
    x: minX,
    y: minY,
    w: maxR - minX,
    h: maxB - minY,
  };
}

/**
 * Checks whether a point lies inside the union bounding box expanded by `marginPx` on all sides.
 */
export function isPointInUnionWithMargin(
  x: number,
  y: number,
  union: HitRectDip | null,
  marginPx = STAGE_UNION_LEAVE_MARGIN_PX,
): boolean {
  if (!union) return false;
  const m = Math.max(0, marginPx);
  return (
    x >= union.x - m &&
    x <= union.x + union.w + m &&
    y >= union.y - m &&
    y <= union.y + union.h + m
  );
}

/**
 * Extends an expanded window hit rect across the small `edgeGapPx` seam all the way to the
 * docked work-area border (stopping cleanly at the visible taskbar inner edge, never overlapping
 * taskbar icons) so moving between the screen/taskbar seam and bar body never leaves a dead gap.
 */
export function bridgeWindowRectToDockedEdge(
  rect: HitRectDip,
  dockEdge?: DockEdge,
  stageWidth?: number,
  stageHeight?: number,
  insets?: TaskbarInsetsDip,
): HitRectDip {
  const sw = typeof stageWidth === "number" && stageWidth > 0 ? Math.ceil(stageWidth) : 0;
  const sh = typeof stageHeight === "number" && stageHeight > 0 ? Math.ceil(stageHeight) : 0;
  const topBound = Math.max(0, Math.round(insets?.top ?? 0));
  const bottomInset = Math.max(0, Math.round(insets?.bottom ?? 0));
  const leftBound = Math.max(0, Math.round(insets?.left ?? 0));
  const rightInset = Math.max(0, Math.round(insets?.right ?? 0));
  const rightBound = sw > 0 ? Math.max(leftBound, sw - rightInset) : 0;
  const bottomBound = sh > 0 ? Math.max(topBound, sh - bottomInset) : 0;

  let { x, y, w, h } = rect;
  if (dockEdge === "left" && x > leftBound) {
    const right = x + w;
    x = leftBound;
    w = Math.max(w, right - leftBound);
  } else if (dockEdge === "right" && rightBound > 0 && x < rightBound) {
    w = Math.max(w, rightBound - x);
  } else if (dockEdge === "top" && y > topBound) {
    const bottom = y + h;
    y = topBound;
    h = Math.max(h, bottom - topBound);
  } else if (dockEdge === "bottom" && bottomBound > 0 && y < bottomBound) {
    h = Math.max(h, bottomBound - y);
  }
  return { x, y, w, h };
}

/**
 * Converts live `[data-atp-hit]` element measurements into DIP hit rects while strictly gating
 * on `expanded`:
 * - When `expanded === false`, ONLY `kind === "edge"` (docked handle with `pointerEvents !== "none"`)
 *   is eligible; `"window"`, `"drag-handle"`, and `"popup"` rects are immediately dropped even if a
 *   CSS retract transition is still running, guaranteeing `WS_EX_TRANSPARENT=True` across the desktop.
 * - When `expanded === true`, `"window"` (padded & bridged to the docked edge), `"drag-handle"`,
 *   `"popup"`, and the docked `"edge"` bridge (even while `pointerEvents === "none"` during slide-in)
 *   are all included so `t=0ms` hover-peek expansion and fast sweeps toward the top drag handle
 *   never fall into a dead hit-rect gap.
 */
export function collectActiveHitRectsFromSpecs(
  specs: RawHitElementSpec[],
  expanded: boolean,
  options?: HitRectCollectOptions,
): HitRectDip[] {
  const rects: HitRectDip[] = [];
  const sw =
    typeof options?.stageWidth === "number" && options.stageWidth > 0
      ? Math.ceil(options.stageWidth)
      : undefined;
  const sh =
    typeof options?.stageHeight === "number" && options.stageHeight > 0
      ? Math.ceil(options.stageHeight)
      : undefined;

  for (const s of specs) {
    if (s.display === "none" || s.visibility === "hidden") {
      continue;
    }
    if (s.width < 2 || s.height < 2) {
      continue;
    }
    if (!expanded) {
      if ((s.kind !== "edge" && s.kind !== "approval") || s.pointerEvents === "none") {
        continue;
      }
      rects.push({
        x: Math.max(0, Math.floor(s.left - 4)),
        y: Math.max(0, Math.floor(s.top - 4)),
        w: Math.ceil(s.width + 8),
        h: Math.ceil(s.height + 8),
      });
      continue;
    }

    // Expanded state: keep docked edge strip as a zero-gap bridge during slide-in even when
    // its CSS `pointerEvents` flipped to `"none"`, while non-edge nodes must remain interactive.
    if (s.kind !== "edge" && s.pointerEvents === "none") {
      continue;
    }

    // Skip rects that are still completely outside the stage viewport mid-slide
    if (
      (sw !== undefined && (s.left >= sw || s.left + s.width <= 0)) ||
      (sh !== undefined && (s.top >= sh || s.top + s.height <= 0))
    ) {
      continue;
    }

    if (s.kind === "window") {
      const padded: HitRectDip = {
        x: Math.max(0, Math.floor(s.left - 16)),
        y: Math.max(0, Math.floor(s.top - 44)),
        w: Math.ceil(s.width + 32),
        h: Math.ceil(s.height + 56),
      };
      rects.push(
        bridgeWindowRectToDockedEdge(
          padded,
          options?.dockEdge,
          sw,
          sh,
          options?.taskbarInsets,
        ),
      );
    } else if (s.kind === "drag-handle") {
      rects.push({
        x: Math.max(0, Math.floor(s.left - 12)),
        y: Math.max(0, Math.floor(s.top - 12)),
        w: Math.ceil(s.width + 24),
        h: Math.ceil(s.height + 24),
      });
    } else if (s.kind === "edge") {
      rects.push({
        x: Math.max(0, Math.floor(s.left - 4)),
        y: Math.max(0, Math.floor(s.top - 4)),
        w: Math.ceil(s.width + 8),
        h: Math.ceil(s.height + 8),
      });
    } else {
      rects.push({
        x: Math.max(0, Math.floor(s.left - 4)),
        y: Math.max(0, Math.floor(s.top - 4)),
        w: Math.ceil(s.width + 8),
        h: Math.ceil(s.height + 8),
      });
    }
  }
  return rects;
}

/**
 * Suppresses immediate re-hover expansion right after a bar retracts while the cursor is still
 * crossing the edge hotzone, eliminating same-second `[VIS] visible=true/false` flapping.
 */
export function shouldSuppressRehoverAfterRetract(
  nowMs: number,
  lastRetractAtMs: number,
  cooldownMs = REHOVER_COOLDOWN_AFTER_RETRACT_MS,
): boolean {
  if (lastRetractAtMs <= 0) return false;
  const elapsed = nowMs - lastRetractAtMs;
  return elapsed >= 0 && elapsed < cooldownMs;
}

export interface FloatingSnapInput {
  clientX: number;
  clientY: number;
  stageW: number;
  workH: number;
  workLeft?: number;
  workTop?: number;
  workRight?: number;
  workBottom?: number;
  winLeft: number;
  winRight: number;
  winTop: number;
  winBottom: number;
  orientation: BarOrientation;
  gapPx: number;
  movedDistancePx: number;
  startedFromDragHandle: boolean;
  snapMargin?: number;
}

/**
 * Computes the magnetic edge-snap candidate while a dragged bar is in floating state.
 * - Enforces `DRAG_MOVED_ENOUGH_PX` (14px) before snapping.
 * - Snaps against the usable work-area inner boundaries (`[workLeft..workRight]`, `[workTop..workBottom]`)
 *   so Top/Bottom/Left/Right Windows taskbars are respected identically.
 * - For vertical sidebars dragged by the top drag handle (`-top-6`), excludes window-top proximity
 *   (`winTop <= workTop + gapPx + 6`) so grabbing or nudging the top handle never accidentally snaps to Top;
 *   explicit cursor entry into the top snap band (`clientY <= workTop + snapMargin`) is required instead.
 */
export function detectFloatingSnapCandidate(
  input: FloatingSnapInput,
): DockEdge | null {
  if (input.movedDistancePx < DRAG_MOVED_ENOUGH_PX) {
    return null;
  }
  const snapMargin = input.snapMargin ?? 24;
  const {
    clientX,
    clientY,
    stageW,
    workH,
    winLeft,
    winRight,
    winTop,
    winBottom,
    orientation,
    gapPx,
    startedFromDragHandle,
  } = input;
  const workLeft = input.workLeft ?? 0;
  const workTop = input.workTop ?? 0;
  const workRight = input.workRight ?? stageW;
  const workBottom = input.workBottom ?? workH;

  const allowWindowTopSnap = !(
    orientation === "vertical" && startedFromDragHandle
  );
  if (
    clientY <= workTop + snapMargin ||
    (allowWindowTopSnap && winTop <= workTop + gapPx + 6)
  ) {
    return "top";
  }
  if (
    clientY >= workBottom - snapMargin ||
    winBottom >= workBottom - gapPx - 6
  ) {
    return "bottom";
  }
  // Both Horizontal and Vertical bars can snap to Left/Right (#2):
  // Horizontal -> Left/Right automatically transitions to Vertical sidebar in resolveDockEdgeChange.
  if (clientX <= workLeft + snapMargin || winLeft <= workLeft + gapPx + 6) {
    return "left";
  }
  if (clientX >= workRight - snapMargin || winRight >= workRight - gapPx - 6) {
    return "right";
  }
  return null;
}

/**
 * Monotonic sequence guard preventing an older slow IPC `bar_set_visibility_state(true)` from
 * overwriting a newer fast `bar_set_visibility_state(false)`.
 */
export function shouldAcceptVisibilitySeq(
  incomingSeq: number | undefined | null,
  lastAcceptedSeq: number,
): { accept: boolean; nextSeq: number } {
  if (typeof incomingSeq !== "number" || incomingSeq <= 0) {
    return { accept: true, nextSeq: lastAcceptedSeq };
  }
  if (incomingSeq < lastAcceptedSeq) {
    return { accept: false, nextSeq: lastAcceptedSeq };
  }
  return { accept: true, nextSeq: incomingSeq };
}

export function computeHitRectSignature(rects: HitRectDip[]): string {
  return rects.map((r) => `${r.x},${r.y},${r.w},${r.h}`).join("|");
}

/**
 * Decides whether frontend hit rects must be sent over IPC to Rust.
 * When `prevSignature` was invalidated by `"stage-resynced"` (`"__force_resync__"`), always re-pushes
 * even if the CSS-pixel rects themselves are numerically identical on the new monitor!
 */
export function shouldPushHitRects(
  rects: HitRectDip[],
  prevSignature: string,
): { push: boolean; nextSignature: string } {
  const nextSignature = computeHitRectSignature(rects);
  if (prevSignature === "__force_resync__" || nextSignature !== prevSignature) {
    return { push: true, nextSignature };
  }
  return { push: false, nextSignature };
}

/**
 * Resolves a user-initiated dock edge transition (drag snap or edge selector) (#2):
 * - Dragging a Horizontal bar to `"left"` or `"right"` automatically switches orientation to `"vertical"`.
 * - Dragging a Vertical sidebar to `"top"` or `"bottom"` preserves `"vertical"` (never auto-flips to horizontal).
 */
export function resolveDockEdgeChange(
  curOrientation: BarOrientation,
  nextEdge: DockEdge,
  curOffset: AnchorOffset,
  explicitOffset?: AnchorOffset,
): {
  orientation: BarOrientation;
  edge: DockEdge;
  anchorOffset: AnchorOffset;
} {
  const nextOrientation: BarOrientation =
    nextEdge === "left" || nextEdge === "right" ? "vertical" : curOrientation;
  const baseOffset = explicitOffset ?? curOffset;
  const anchorOffset: AnchorOffset =
    nextEdge === "top" || nextEdge === "bottom"
      ? { x: baseOffset.x, y: 0 }
      : nextEdge === "left" || nextEdge === "right"
        ? { x: 0, y: baseOffset.y }
        : { x: baseOffset.x, y: baseOffset.y };
  return {
    orientation: nextOrientation,
    edge: nextEdge,
    anchorOffset,
  };
}

export interface WidthResizeInput {
  orientation: BarOrientation;
  edge: DockEdge;
  side: "left" | "right";
  dx: number;
  startW: number;
  startOffsetX: number;
  minW: number;
  maxW: number;
  stageW: number;
  gapPx: number;
}

/**
 * Computes next width and anchor X offset during horizontal left/right edge resizing (#15):
 * - Horizontal bar: center-symmetric (dragging either edge expands/contracts both sides equally by `2 * delta`, keeping `anchorOffset.x` unchanged!).
 * - Vertical sidebar: single-sided (opposite edge remains fixed; shifts `anchorOffset.x` by `±appliedDelta / 2` when floating/top/bottom).
 */
export function computeWidthResize(input: WidthResizeInput): {
  width: number;
  offsetX: number;
} {
  const {
    orientation,
    edge,
    side,
    dx,
    startW,
    startOffsetX,
    minW,
    maxW,
    stageW,
    gapPx,
  } = input;
  const rawDelta = side === "right" ? dx : -dx;
  const stageHardMax = Math.max(minW, Math.min(maxW, stageW - 2 * gapPx));

  if (orientation === "horizontal") {
    // Bound symmetric expansion so neither side clips outside the viewport around startOffsetX
    const symMax = Math.max(
      minW,
      Math.min(stageHardMax, stageW - 2 * gapPx - 2 * Math.abs(startOffsetX)),
    );
    const nextW = Math.round(
      Math.max(minW, Math.min(symMax, startW + 2 * rawDelta)),
    );
    return { width: nextW, offsetX: Math.round(startOffsetX) };
  }

  const nextW = Math.round(
    Math.max(minW, Math.min(stageHardMax, startW + rawDelta)),
  );
  const appliedDelta = nextW - startW;
  if (edge === "floating" || edge === "top" || edge === "bottom") {
    const nextOffsetX = Math.round(
      startOffsetX + (side === "right" ? appliedDelta / 2 : -appliedDelta / 2),
    );
    return { width: nextW, offsetX: nextOffsetX };
  }
  return { width: nextW, offsetX: Math.round(startOffsetX) };
}

export interface VerticalHeightResizeInput {
  edge: DockEdge;
  side: "top" | "bottom";
  dy: number;
  startH: number;
  startOffsetY: number;
  minH: number;
  maxH: number;
  workH: number;
  gapPx: number;
}

/**
 * Computes next height and anchor Y offset during vertical sidebar top/bottom edge resizing (#3):
 * - Single-sided: opposite edge remains anchored in place.
 */
/**
 * Clamps a persisted vertical sidebar height preference to the live monitor's usable work area,
 * always reserving clearance for the top 3-section handle (>= 28px) and bottom resize edge above
 * the taskbar so switching from a 100% primary monitor to a 125%/150% secondary monitor never
 * pushes the top/bottom resize handles off-screen.
 */
export function computeEffectiveVerticalHeight(
  preferredHeightPx: number,
  stageHeight: number,
  insets: TaskbarInsetsDip,
  gapPx: number,
  minH = 320,
  maxH = 860,
): number {
  const topInset = Math.max(0, insets.top ?? 0);
  const bottomInset = Math.max(0, insets.bottom ?? 0);
  const workH = Math.max(minH, stageHeight - topInset - bottomInset);
  const topClearance = Math.max(gapPx, 28);
  const bottomClearance = Math.max(gapPx, 12);
  const maxFit = Math.max(
    minH,
    Math.min(maxH, Math.floor(workH - topClearance - bottomClearance - 8)),
  );
  return Math.round(Math.max(minH, Math.min(maxFit, preferredHeightPx)));
}

export function computeVerticalHeightResize(input: VerticalHeightResizeInput): {
  height: number;
  offsetY: number;
} {
  const { edge, side, dy, startH, startOffsetY, minH, maxH, workH, gapPx } =
    input;
  const rawDelta = side === "bottom" ? dy : -dy;
  const topClearance = Math.max(gapPx, 28);
  const bottomClearance = Math.max(gapPx, 12);
  const hardMax = Math.max(
    minH,
    Math.min(maxH, Math.floor(workH - topClearance - bottomClearance - 8)),
  );
  const nextH = Math.round(
    Math.max(minH, Math.min(hardMax, startH + rawDelta)),
  );
  const appliedDelta = nextH - startH;
  if (edge === "top" || edge === "bottom") {
    return { height: nextH, offsetY: 0 };
  }
  const maxOffY = Math.max(0, Math.floor((workH - nextH) / 2 - Math.max(gapPx, 12)));
  const rawOffsetY = Math.round(
    startOffsetY + (side === "bottom" ? appliedDelta / 2 : -appliedDelta / 2),
  );
  const nextOffsetY = Math.max(-maxOffY, Math.min(maxOffY, rawOffsetY));
  return { height: nextH, offsetY: nextOffsetY };
}

export interface HandleDoubleTapInput {
  nowMs: number;
  lastTapMs: number;
  dragDistancePx: number;
  tapGapPx: number;
  windowMs?: number;
  maxDragPx?: number;
}

/**
 * Decides whether a pointerup on the top drag handle completes a clean double-click
 * to toggle horizontal/vertical orientation (#16).
 * Strictly rejects drags (`dragDistancePx >= 4px`) so dragging never misfires orientation toggle.
 */
export function shouldToggleOrientationOnHandleTap(
  input: HandleDoubleTapInput,
): boolean {
  const windowMs = input.windowMs ?? 320;
  const maxDragPx = input.maxDragPx ?? 4;
  if (input.dragDistancePx >= maxDragPx) return false;
  if (input.lastTapMs <= 0) return false;
  const dt = input.nowMs - input.lastTapMs;
  return dt >= 0 && dt <= windowMs && input.tapGapPx <= 12;
}

export interface ModelMatchLike {
  id: string;
  efforts: { id: string }[];
  defaultEffort?: string;
}

/**
 * Matches a session's reported `model` and `effort` against the live harness catalog (#11).
 * Handles exact ID match, case-insensitive match, and `provider::model` suffix fallback,
 * and ensures `effort` always resolves to a valid effort supported by the matched model.
 */
export function matchSessionModelAndEffort(
  models: ModelMatchLike[],
  incomingModel: string | null | undefined,
  incomingEffort: string | null | undefined,
  fallbackModel: string,
  fallbackEffort: string,
): { model: string; effort: string } {
  const rawModel = (incomingModel ?? "").trim();
  const rawEffort = (incomingEffort ?? "").trim();

  let matchedModel: ModelMatchLike | undefined;
  if (rawModel) {
    const low = rawModel.toLowerCase();
    matchedModel =
      models.find((m) => m.id === rawModel) ??
      models.find((m) => m.id.toLowerCase() === low) ??
      models.find((m) => {
        const idx = m.id.indexOf("::");
        if (idx < 0) return false;
        const suffix = m.id.slice(idx + 2).toLowerCase();
        return suffix === low || (low.includes("::") && low.endsWith(`::${suffix}`));
      }) ??
      models.find((m) => {
        const idx = low.indexOf("::");
        return idx >= 0 && m.id.toLowerCase() === low.slice(idx + 2);
      });
  }

  const finalModel = matchedModel?.id ?? (rawModel || fallbackModel);
  const modelObj =
    matchedModel ?? models.find((m) => m.id === finalModel);

  let finalEffort = fallbackEffort;
  if (modelObj && modelObj.efforts.length > 0) {
    if (rawEffort) {
      const lowEff = rawEffort.toLowerCase();
      const matchedEff = modelObj.efforts.find(
        (e) => e.id.toLowerCase() === lowEff,
      );
      finalEffort = matchedEff?.id ?? rawEffort;
    } else {
      const stillValid = modelObj.efforts.some(
        (e) => e.id.toLowerCase() === fallbackEffort.toLowerCase(),
      );
      finalEffort = stillValid
        ? fallbackEffort
        : (modelObj.defaultEffort || modelObj.efforts[0]?.id || "");
    }
  } else if (rawEffort) {
    finalEffort = rawEffort;
  } else if (modelObj && modelObj.efforts.length === 0) {
    finalEffort = "";
  }

  return { model: finalModel, effort: finalEffort };
}

/**
 * Proximity-reveal band around the floating 3-section top handle (`DockMotionShell`):
 * reveals the handle only when the cursor approaches the upper-center rim of the bar
 * ([-22px, +8px] relative to `winRect.top`, horizontally within `[72..88]px` of center).
 */
export function isPointerInTopHandleProximity(
  clientX: number,
  clientY: number,
  winRect: { left: number; top: number; width: number; height: number },
): boolean {
  if (winRect.width <= 0 || winRect.height <= 0) return false;
  const cx = winRect.left + winRect.width / 2;
  const halfW = Math.min(Math.max(72, winRect.width * 0.14), 88);
  return (
    Math.abs(clientX - cx) <= halfW &&
    clientY >= winRect.top - 22 &&
    clientY <= winRect.top + 8
  );
}

/**
 * Computes vertical-mode Level-2 flyout `top` (relative to `railRef`) and `maxHeight`
 * so even tall menus (Model / Session / Skin) stay strictly inside `[margin, viewportHeight - margin]`.
 */
export function computeVerticalFlyoutLayout(params: {
  hoveredRowTop: number;
  railTop: number;
  viewportHeight: number;
  flyoutHeight: number;
  margin?: number;
  maxCap?: number;
}): { top: number; maxHeight: number } {
  const margin = params.margin ?? 12;
  const maxCap = params.maxCap ?? 340;
  const maxHeight = Math.max(
    180,
    Math.min(maxCap, params.viewportHeight - margin * 2),
  );
  const clampedH = Math.min(Math.max(1, params.flyoutHeight), maxHeight);
  const rawTop = params.hoveredRowTop - 8;
  const minTop = margin - params.railTop;
  const maxTop = params.viewportHeight - margin - clampedH - params.railTop;
  const top =
    maxTop < minTop
      ? minTop
      : Math.max(minTop, Math.min(rawTop, maxTop));
  return { top: Math.round(top), maxHeight: Math.round(maxHeight) };
}
