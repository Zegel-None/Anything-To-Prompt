/**
 * Production-ready Dock & Motion physics configuration for Anything-to-Prompt (ATP).
 * Shared 1:1 between this preview workbench and the final Tauri WebView2 + Rust window orchestrator.
 */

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
  /** Idle thickness (px) of the subtle top/bottom screen-edge handle */
  handleThicknessPx: number;
  /** Hover thickness (px) of the top/bottom screen-edge handle */
  handleHoverThicknessPx: number;
  /** Length (px) of the top/bottom screen-edge handle (kept generous for effortless targeting) */
  handleLengthPx: number;
  /** Low-profile idle opacity for top/bottom edge handles (0..1) */
  handleIdleOpacity: number;
  /** Left/Right docked edges stay 100% hidden when idle (invisible edge hotzone only; unread strip peeks on new msg) */
  hideSideHandlesWhenIdle: boolean;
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
  handleThicknessPx: 6,
  handleHoverThicknessPx: 9,
  handleLengthPx: 120,
  handleIdleOpacity: 0.34,
  hideSideHandlesWhenIdle: true,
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
    hint: "保留大尺寸低存在感柔和把手；水平拖到哪里就从哪里收放，可一键回正中",
  },
  bottom: {
    label: "贴底停靠（任务栏上方）",
    shortLabel: "贴底 ↓",
    hint: "任务栏上沿保留柔和低存在感把手；支持左右自由停靠位置与一键回正中，菜单/消息抽屉朝上展开",
  },
  left: {
    label: "贴左停靠",
    shortLabel: "贴左 ←",
    hint: "无可见小把手（完全贴边隐藏，鼠标贴左边缘即滑出；仅新消息到达时微探出未读竖条），支持上下自由停靠",
  },
  right: {
    label: "贴右停靠",
    shortLabel: "贴右 →",
    hint: "无可见小把手（完全贴边隐藏，鼠标贴右边缘即滑出；仅新消息到达时微探出未读竖条），支持上下自由停靠",
  },
};
