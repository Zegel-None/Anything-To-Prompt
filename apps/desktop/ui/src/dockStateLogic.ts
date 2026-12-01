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

export const HIT_RECT_SYNC_DELAYS_MS = [36, 96, 175, 270, 390] as const;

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

/**
 * Converts live `[data-atp-hit]` element measurements into DIP hit rects while strictly gating
 * on `expanded`:
 * - When `expanded === false`, ONLY `kind === "edge"` (docked handle) is eligible; `"window"` and
 *   `"popup"` rects are immediately dropped even if a CSS retract transition is still running,
 *   guaranteeing `WS_EX_TRANSPARENT=True` across the desktop with zero lag.
 * - When `expanded === true`, `"edge"` is excluded and `"window"` / `"popup"` rects are padded.
 */
export function collectActiveHitRectsFromSpecs(
  specs: RawHitElementSpec[],
  expanded: boolean,
): HitRectDip[] {
  const rects: HitRectDip[] = [];
  for (const s of specs) {
    if (s.display === "none" || s.visibility === "hidden" || s.pointerEvents === "none") {
      continue;
    }
    if (s.width < 2 || s.height < 2) {
      continue;
    }
    if (!expanded && s.kind !== "edge") {
      continue;
    }
    if (expanded && s.kind === "edge") {
      continue;
    }
    if (s.kind === "window") {
      rects.push({
        x: Math.max(0, Math.floor(s.left - 12)),
        y: Math.max(0, Math.floor(s.top - 28)),
        w: Math.ceil(s.width + 24),
        h: Math.ceil(s.height + 36),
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
