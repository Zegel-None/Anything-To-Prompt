/**
 * Production-ready Dock & Motion physics configuration for Anything-to-Prompt (ATP).
 * Shared 1:1 between this preview workbench and the final Tauri WebView2 + Rust window orchestrator.
 */

import type { CompanyHarnessId } from "./commandMatrix";

export type DockEdge = "floating" | "top" | "bottom" | "left" | "right";
export type BarOrientation = "horizontal" | "vertical";

export interface DockMotionParams {
  /** Edge-docked slide-out duration (ms) */
  expandDurationMs: number;
  /** Edge-docked slide-back duration (ms) — slightly faster for snappy dismissal */
  retractDurationMs: number;
  /** Free-floating (undocked) Ctrl x2 spring summon duration (ms) */
  summonDurationMs: number;
  /** Free-floating dismiss duration (ms) */
  dismissDurationMs: number;
  /** CSS cubic-bezier for docked edge slide-out */
  expandEasing: string;
  /** CSS cubic-bezier for docked edge retract */
  retractEasing: string;
  /** CSS cubic-bezier for free-floating Ctrl x2 summon */
  summonEasing: string;
  /** Initial scale factor for free-floating Ctrl x2 summon (e.g. 0.94 -> 1.0) */
  summonScaleFrom: number;
  /** Initial vertical offset (px) for free-floating Ctrl x2 summon */
  summonTranslateYPx: number;
  /** Dwell confirmation delay (ms) when hovering the screen-edge trigger bar */
  hoverExpandDelayMs: number;
  /** Grace delay (ms) after cursor leaves an unpinned docked window before retracting */
  leaveRetractDelayMs: number;
  /** Maximum interval (ms) between two Ctrl presses to trigger double-Ctrl */
  doubleCtrlWindowMs: number;
  /** Idle thickness (px) of the subtle top/bottom screen-edge slim line */
  handleThicknessPx: number;
  /** Hover thickness (px) of the top/bottom screen-edge slim line */
  handleHoverThicknessPx: number;
  /** Length (px) of the top/bottom screen-edge slim line */
  handleLengthPx: number;
  /** Low-profile idle opacity for all four screen-edge slim lines (0..1) */
  handleIdleOpacity: number;
  /** Idle thickness (px) of the subtle left/right screen-edge slim line */
  sideHandleThicknessPx: number;
  /** Hover thickness (px) of the left/right screen-edge slim line */
  sideHandleHoverThicknessPx: number;
  /** Length (px) of the left/right screen-edge slim line */
  sideHandleLengthPx: number;
  /** Breathing gap (px) from monitor edge or taskbar when expanded */
  edgeGapPx: number;
  /** Windows 11 taskbar reservation height (px) for bottom dock clearance */
  taskbarHeightPx: number;
  /** Optional top/left/right taskbar clearances (px) when taskbar is docked on non-bottom edge */
  taskbarTopPx?: number;
  taskbarLeftPx?: number;
  taskbarRightPx?: number;
  /** Default & allowed width range (px) for horizontal bar resizing */
  horizontalWidthPx: number;
  minHorizontalWidthPx: number;
  maxHorizontalWidthPx: number;
  /** Default & allowed width range (px) for vertical sidebar resizing */
  verticalWidthPx: number;
  minVerticalWidthPx: number;
  maxVerticalWidthPx: number;
  /** Default & allowed height range (px) for vertical sidebar resizing (#3) */
  verticalHeightPx: number;
  minVerticalHeightPx: number;
  maxVerticalHeightPx: number;
}

export type MotionPresetId = "snappy" | "balanced" | "silky";

export interface MotionPreset {
  id: MotionPresetId;
  label: string;
  note: string;
  params: DockMotionParams;
}

export const DEFAULT_MOTION_PARAMS: DockMotionParams = {
  expandDurationMs: 280,
  retractDurationMs: 210,
  summonDurationMs: 220,
  dismissDurationMs: 160,
  expandEasing: "cubic-bezier(0.22, 1, 0.36, 1)",
  retractEasing: "cubic-bezier(0.4, 0, 0.2, 1)",
  summonEasing: "cubic-bezier(0.16, 1, 0.3, 1)",
  summonScaleFrom: 0.94,
  summonTranslateYPx: 12,
  hoverExpandDelayMs: 110,
  leaveRetractDelayMs: 420,
  doubleCtrlWindowMs: 320,
  handleThicknessPx: 2,
  handleHoverThicknessPx: 4,
  handleLengthPx: 88,
  handleIdleOpacity: 0.32,
  sideHandleThicknessPx: 2,
  sideHandleHoverThicknessPx: 4,
  sideHandleLengthPx: 52,
  edgeGapPx: 12,
  taskbarHeightPx: 44,
  horizontalWidthPx: 620,
  minHorizontalWidthPx: 440,
  maxHorizontalWidthPx: 920,
  verticalWidthPx: 372,
  minVerticalWidthPx: 300,
  maxVerticalWidthPx: 560,
  verticalHeightPx: 540,
  minVerticalHeightPx: 320,
  maxVerticalHeightPx: 860,
};

export const MOTION_PRESETS: Record<MotionPresetId, MotionPreset> = {
  snappy: {
    id: "snappy",
    label: "干脆疾速",
    note: "极短延迟，适合高频键鼠流",
    params: {
      ...DEFAULT_MOTION_PARAMS,
      expandDurationMs: 200,
      retractDurationMs: 150,
      summonDurationMs: 165,
      dismissDurationMs: 125,
      hoverExpandDelayMs: 70,
      leaveRetractDelayMs: 280,
    },
  },
  balanced: {
    id: "balanced",
    label: "推荐平衡",
    note: "默认落地参数：丝滑无拖尾且防误触",
    params: DEFAULT_MOTION_PARAMS,
  },
  silky: {
    id: "silky",
    label: "柔和丝滑",
    note: "macOS 式从容阻尼与更长移出缓冲",
    params: {
      ...DEFAULT_MOTION_PARAMS,
      expandDurationMs: 350,
      retractDurationMs: 260,
      summonDurationMs: 270,
      dismissDurationMs: 200,
      hoverExpandDelayMs: 140,
      leaveRetractDelayMs: 540,
    },
  },
};

export const DOCK_EDGE_META: Record<
  DockEdge,
  { label: string; shortLabel: string; hint: string }
> = {
  floating: {
    label: "无停靠（自由悬浮）",
    shortLabel: "自由悬浮",
    hint: "无边缘触发条；移到窗体顶部浮现隐藏小把手可任意拖动，双击 Ctrl 原地缩放拉出/淡出",
  },
  top: {
    label: "贴顶停靠",
    shortLabel: "贴顶 ↑",
    hint: "四边收起态常显 2px 淡淡细线便于定位，鼠标贴近或点击即展开；水平拖到哪里就从哪里收放，可一键回正中",
  },
  bottom: {
    label: "贴底停靠",
    shortLabel: "贴底 ↓",
    hint: "收起态常显 2px 淡淡细线便于定位，自动避让可见任务栏；全屏游戏或隐藏任务栏时自动贴紧屏底（全屏游戏收起态自动隐藏细线，双击 Ctrl 随时唤出）",
  },
  left: {
    label: "贴左停靠",
    shortLabel: "贴左 ←",
    hint: "收起态贴左常显 2px 淡淡细线便于定位，鼠标贴近或点击即展开；新消息到达时以品牌色微亮提示，支持上下自由停靠",
  },
  right: {
    label: "贴右停靠",
    shortLabel: "贴右 →",
    hint: "收起态贴右常显 2px 淡淡细线便于定位，鼠标贴近或点击即展开；新消息到达时以品牌色微亮提示，支持上下自由停靠",
  },
};

export interface CollapsedHandleVisualParams {
  edge: "top" | "bottom" | "left" | "right";
  isLight: boolean;
  hovered: boolean;
  unreadCount: number;
  working?: boolean;
  accentColor: string;
  motion: DockMotionParams;
}

export interface CollapsedHandleVisuals {
  widthPx: number;
  heightPx: number;
  opacity: number;
  backgroundColor: string;
  boxShadow: string;
}

export interface EdgeBreathPalette {
  harness: CompanyHarnessId;
  isRainbow: boolean;
  beamGradientH: string;
  beamGradientV: string;
  bloomGradientH: string;
  bloomGradientV: string;
  glintOpacity: number;
}

const ANTIGRAVITY_RAINBOW_STOPS =
  "#2563EB 0%, #3186FF 22%, #22D3EE 38%, #34A853 52%, #FBBC05 68%, #F97316 82%, #EA4335 100%";

const EDGE_BREATH_PALETTES: Record<CompanyHarnessId, EdgeBreathPalette> = {
  deepseek: {
    harness: "deepseek",
    isRainbow: false,
    beamGradientH:
      "linear-gradient(90deg, #3B5BFF 0%, #4D6BFE 30%, #7AA2FF 50%, #4D6BFE 70%, #3B5BFF 100%)",
    beamGradientV:
      "linear-gradient(180deg, #3B5BFF 0%, #4D6BFE 30%, #7AA2FF 50%, #4D6BFE 70%, #3B5BFF 100%)",
    bloomGradientH:
      "linear-gradient(90deg, rgba(77,107,254,0.85) 0%, rgba(122,162,255,0.96) 50%, rgba(77,107,254,0.85) 100%)",
    bloomGradientV:
      "linear-gradient(180deg, rgba(77,107,254,0.85) 0%, rgba(122,162,255,0.96) 50%, rgba(77,107,254,0.85) 100%)",
    glintOpacity: 0.68,
  },
  antigravity: {
    harness: "antigravity",
    isRainbow: true,
    beamGradientH: `linear-gradient(90deg, ${ANTIGRAVITY_RAINBOW_STOPS})`,
    beamGradientV: `linear-gradient(180deg, ${ANTIGRAVITY_RAINBOW_STOPS})`,
    bloomGradientH: `linear-gradient(90deg, ${ANTIGRAVITY_RAINBOW_STOPS})`,
    bloomGradientV: `linear-gradient(180deg, ${ANTIGRAVITY_RAINBOW_STOPS})`,
    glintOpacity: 0.48,
  },
  codex: {
    harness: "codex",
    isRainbow: false,
    beamGradientH:
      "linear-gradient(90deg, #7C63E6 0%, #9F86FF 30%, #DDD6FE 50%, #9F86FF 70%, #7C63E6 100%)",
    beamGradientV:
      "linear-gradient(180deg, #7C63E6 0%, #9F86FF 30%, #DDD6FE 50%, #9F86FF 70%, #7C63E6 100%)",
    bloomGradientH:
      "linear-gradient(90deg, rgba(139,116,240,0.85) 0%, rgba(196,181,253,0.96) 50%, rgba(139,116,240,0.85) 100%)",
    bloomGradientV:
      "linear-gradient(180deg, rgba(139,116,240,0.85) 0%, rgba(196,181,253,0.96) 50%, rgba(139,116,240,0.85) 100%)",
    glintOpacity: 0.68,
  },
  claude: {
    harness: "claude",
    isRainbow: false,
    beamGradientH:
      "linear-gradient(90deg, #C8613F 0%, #D97757 30%, #FDBA8C 50%, #D97757 70%, #C8613F 100%)",
    beamGradientV:
      "linear-gradient(180deg, #C8613F 0%, #D97757 30%, #FDBA8C 50%, #D97757 70%, #C8613F 100%)",
    bloomGradientH:
      "linear-gradient(90deg, rgba(217,119,87,0.85) 0%, rgba(253,186,140,0.96) 50%, rgba(217,119,87,0.85) 100%)",
    bloomGradientV:
      "linear-gradient(180deg, rgba(217,119,87,0.85) 0%, rgba(253,186,140,0.96) 50%, rgba(217,119,87,0.85) 100%)",
    glintOpacity: 0.65,
  },
  webcodex: {
    harness: "webcodex",
    isRainbow: false,
    beamGradientH:
      "linear-gradient(90deg, #0284C7 0%, #0EA5E9 30%, #7DD3FC 50%, #0EA5E9 70%, #0284C7 100%)",
    beamGradientV:
      "linear-gradient(180deg, #0284C7 0%, #0EA5E9 30%, #7DD3FC 50%, #0EA5E9 70%, #0284C7 100%)",
    bloomGradientH:
      "linear-gradient(90deg, rgba(2,132,199,0.85) 0%, rgba(125,211,252,0.96) 50%, rgba(2,132,199,0.85) 100%)",
    bloomGradientV:
      "linear-gradient(180deg, rgba(2,132,199,0.85) 0%, rgba(125,211,252,0.96) 50%, rgba(2,132,199,0.85) 100%)",
    glintOpacity: 0.68,
  },
};

export function getEdgeBreathPalette(harness: CompanyHarnessId): EdgeBreathPalette {
  return EDGE_BREATH_PALETTES[harness] ?? EDGE_BREATH_PALETTES.deepseek;
}

/**
 * Pure visual calculation for the 4-edge collapsed screen-edge handle.
 * - Working: dedicated 3.5-4px translucent dark/slate optical channel ready for directional breathing light overlays.
 * - Idle (!hovered && unreadCount === 0): strict 2px hairline, low opacity, NO `0 0 0 1px` expanding ring.
 * - Hovered: gently expands to 4px with a crisp contrast outline signaling imminent slide-out.
 * - Unread: 3.5-4px brand accent highlight with a low-noise soft glow.
 */
export function computeCollapsedHandleVisuals(
  params: CollapsedHandleVisualParams,
): CollapsedHandleVisuals {
  const { edge, isLight, hovered, unreadCount, working = false, accentColor, motion } = params;
  const isHorizontal = edge === "top" || edge === "bottom";

  if (working) {
    const hoverThickness = isHorizontal
      ? motion.handleHoverThicknessPx
      : motion.sideHandleHoverThicknessPx;
    const thickness = hovered ? Math.max(4, hoverThickness) : 3.5;
    const length = isHorizontal
      ? motion.handleLengthPx + (hovered ? 16 : 12)
      : motion.sideHandleLengthPx + (hovered ? 18 : 14);

    return {
      widthPx: isHorizontal ? length : thickness,
      heightPx: isHorizontal ? thickness : length,
      opacity: 1,
      backgroundColor: isLight
        ? "rgba(51, 65, 85, 0.22)"
        : "rgba(226, 232, 240, 0.18)",
      boxShadow: "none",
    };
  }

  if (unreadCount > 0) {
    const hoverThickness = isHorizontal
      ? motion.handleHoverThicknessPx
      : motion.sideHandleHoverThicknessPx;
    const thickness = hovered ? Math.min(4, Math.max(3.5, hoverThickness)) : 3.5;
    const length = isHorizontal
      ? motion.handleLengthPx + (hovered ? 10 : 6)
      : motion.sideHandleLengthPx + (hovered ? 14 : 10);

    return {
      widthPx: isHorizontal ? length : thickness,
      heightPx: isHorizontal ? thickness : length,
      opacity: 0.9,
      backgroundColor: accentColor,
      boxShadow: `0 0 8px 1px ${accentColor}55`,
    };
  }

  if (hovered) {
    const thickness = isHorizontal
      ? motion.handleHoverThicknessPx
      : motion.sideHandleHoverThicknessPx;
    const length = isHorizontal
      ? motion.handleLengthPx + 10
      : motion.sideHandleLengthPx + 14;

    return {
      widthPx: isHorizontal ? length : thickness,
      heightPx: isHorizontal ? thickness : length,
      opacity: 0.86,
      backgroundColor: isLight
        ? "rgba(30, 41, 59, 0.72)"
        : "rgba(241, 245, 249, 0.80)",
      boxShadow:
        "0 1px 6px rgba(15, 23, 42, 0.28), 0 0 0 1px rgba(15, 23, 42, 0.22), inset 0 0 0 1px rgba(255, 255, 255, 0.52)",
    };
  }

  const thickness = isHorizontal
    ? motion.handleThicknessPx
    : motion.sideHandleThicknessPx;
  const length = isHorizontal
    ? motion.handleLengthPx
    : motion.sideHandleLengthPx;

  return {
    widthPx: isHorizontal ? length : thickness,
    heightPx: isHorizontal ? thickness : length,
    opacity: motion.handleIdleOpacity,
    backgroundColor: isLight
      ? "rgba(51, 65, 85, 0.44)"
      : "rgba(226, 232, 240, 0.46)",
    boxShadow: "0 0 1px rgba(15, 23, 42, 0.16)",
  };
}
