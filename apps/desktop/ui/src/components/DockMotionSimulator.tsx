import { useCallback, useEffect, useRef, useState, type FC } from "react";
import {
  ArrowDown,
  ArrowLeft,
  ArrowRight,
  ArrowUp,
  BellRing,
  Check,
  Copy,
  Keyboard,
  LocateFixed,
  Monitor,
  Moon,
  Pin,
  PinOff,
  SlidersHorizontal,
  Sparkles,
  Sun,
  Terminal,
  Volume2,
  Wifi,
} from "lucide-react";
import { BRAND_META, getBrandTokens } from "../brandThemes";
import {
  HARNESS_LIST,
  HARNESS_MATRIX,
  SCHEMES,
  makeDefaultSelection,
  type CommandSelection,
  type SchemeId,
  type ThemePolarity,
  type ThemePreference,
} from "../commandMatrix";
import type { PickAttachment } from "../harnesses";
import {
  DOCK_EDGE_META,
  MOTION_PRESETS,
  type BarOrientation,
  type DockEdge,
  type DockMotionParams,
  type MotionPresetId,
} from "../motionConfig";
import { CompanyLogo } from "./CompanyLogos";
import {
  DockMotionShell,
  type AnchorOffset,
  type TriggerReason,
} from "./DockMotionShell";
import { SchemeHorizontalBar, SchemeVerticalDock } from "./FourSchemes";

interface DockMotionSimulatorProps {
  scheme: SchemeId;
  polarity: ThemePolarity;
  themePreference: ThemePreference;
  selection: CommandSelection;
  picks: PickAttachment[];
  pinned: boolean;
  unreadCount: number;
  latestAssistantText: string;
  onSchemeChange: (s: SchemeId) => void;
  onThemePreferenceChange: (p: ThemePreference) => void;
  onSelectionChange: (sel: CommandSelection) => void;
  onAddPick: () => void;
  onRemovePick: (id: string) => void;
  onClearPicks: () => void;
  onTogglePin: () => void;
  onClearThread: () => void;
  onSimulateIncoming: () => void;
  onMarkRead: () => void;
}

const EDGE_OPTIONS: {
  id: DockEdge;
  label: string;
  icon: FC<{ className?: string }>;
}[] = [
  { id: "floating", label: "无停靠（自由悬浮）", icon: Sparkles },
  { id: "top", label: "贴顶", icon: ArrowUp },
  { id: "bottom", label: "贴底（任务栏上）", icon: ArrowDown },
  { id: "left", label: "贴左", icon: ArrowLeft },
  { id: "right", label: "贴右", icon: ArrowRight },
];

const REASON_LABELS: Record<TriggerReason, string> = {
  "hover-bar": "悬停贴边细线触发展开",
  "hover-edge": "悬停左/右贴边细线触发展开",
  "click-bar": "点击边缘热区立即展开",
  "double-ctrl-docked": "停靠态双击 Ctrl → 从当前停靠位置滑出/缩回",
  "double-ctrl-floating": "自由悬浮态双击 Ctrl → 原地缩放拉出/淡出",
  "leave-retract": "鼠标移出超时 → 平滑缩回当前停靠边",
  "blur-dismiss": "点击桌面外部（未固定）→ 缩放淡出",
  "drag-move": "自由拖动调整停靠/悬浮坐标",
  "resize-width": "拖拉边缘自由调节悬浮窗宽度",
  "center-reset": "一键回到屏幕正中",
  manual: "手动切换",
};

export const DockMotionSimulator: FC<DockMotionSimulatorProps> = ({
  scheme,
  polarity,
  themePreference,
  selection,
  picks,
  pinned,
  unreadCount,
  latestAssistantText,
  onSchemeChange,
  onThemePreferenceChange,
  onSelectionChange,
  onAddPick,
  onRemovePick,
  onClearPicks,
  onTogglePin,
  onClearThread,
  onSimulateIncoming,
  onMarkRead,
}) => {
  const [orientation, setOrientation] = useState<BarOrientation>("horizontal");
  const [edge, setEdge] = useState<DockEdge>("bottom");
  const [expanded, setExpanded] = useState<boolean>(true);
  const [interactionLocked, setInteractionLocked] = useState<boolean>(false);
  const [lastTrigger, setLastTrigger] = useState<TriggerReason>("manual");

  const [presetId, setPresetId] = useState<MotionPresetId>("balanced");
  const [motion, setMotion] = useState<DockMotionParams>(
    () => MOTION_PRESETS.balanced.params,
  );
  const [horizontalWidth, setHorizontalWidth] = useState<number>(
    MOTION_PRESETS.balanced.params.horizontalWidthPx,
  );
  const [verticalWidth, setVerticalWidth] = useState<number>(
    MOTION_PRESETS.balanced.params.verticalWidthPx,
  );
  const [anchorOffset, setAnchorOffset] = useState<AnchorOffset>({ x: 0, y: 0 });
  const [ctrlFlash, setCtrlFlash] = useState<0 | 1 | 2>(0);
  const [copiedParams, setCopiedParams] = useState(false);

  const lastCtrlTsRef = useRef<number>(0);
  const flashTimerRef = useRef<number | undefined>(undefined);

  const isLight = polarity === "light";
  const tokens = getBrandTokens(selection.harness, scheme, polarity);
  const bMeta = BRAND_META[selection.harness];
  const currentWidthPx =
    orientation === "horizontal" ? horizontalWidth : verticalWidth;
  const isOffCenter =
    (edge === "floating" && (anchorOffset.x !== 0 || anchorOffset.y !== 0)) ||
    ((edge === "top" || edge === "bottom") && anchorOffset.x !== 0) ||
    ((edge === "left" || edge === "right") && anchorOffset.y !== 0);

  const handleResetCenter = useCallback(() => {
    setAnchorOffset({ x: 0, y: 0 });
    setLastTrigger("center-reset");
  }, []);

  const handleWidthChange = useCallback(
    (nextW: number, nextOffsetX?: number) => {
      if (orientation === "horizontal") {
        setHorizontalWidth(nextW);
      } else {
        setVerticalWidth(nextW);
      }
      if (nextOffsetX !== undefined) {
        setAnchorOffset((prev) => ({ ...prev, x: nextOffsetX }));
      }
      setLastTrigger("resize-width");
    },
    [orientation],
  );

  const triggerDoubleCtrl = useCallback(() => {
    setCtrlFlash(2);
    if (flashTimerRef.current) window.clearTimeout(flashTimerRef.current);
    flashTimerRef.current = window.setTimeout(() => setCtrlFlash(0), 650);

    setExpanded((prev) => {
      const next = !prev;
      setLastTrigger(
        edge === "floating" ? "double-ctrl-floating" : "double-ctrl-docked",
      );
      return next;
    });
  }, [edge]);

  // Real physical keyboard listener for Double-Tap Ctrl!
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== "Control" || e.repeat) return;
      const now = performance.now();
      const delta = now - lastCtrlTsRef.current;
      if (delta > 0 && delta <= motion.doubleCtrlWindowMs) {
        lastCtrlTsRef.current = 0;
        triggerDoubleCtrl();
      } else {
        lastCtrlTsRef.current = now;
        setCtrlFlash(1);
        if (flashTimerRef.current) window.clearTimeout(flashTimerRef.current);
        flashTimerRef.current = window.setTimeout(
          () => setCtrlFlash(0),
          motion.doubleCtrlWindowMs + 80,
        );
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [motion.doubleCtrlWindowMs, triggerDoubleCtrl]);

  const handleSelectEdge = (nextEdge: DockEdge) => {
    // Rule: Horizontal bar forbids left/right docking; Vertical sidebar allows all 4 edges + floating!
    if (
      orientation === "horizontal" &&
      (nextEdge === "left" || nextEdge === "right")
    ) {
      return;
    }
    setEdge(nextEdge);
    setLastTrigger("manual");
    if (nextEdge === "floating") {
      setExpanded(true);
    } else {
      setExpanded(false);
    }
  };

  const handleSelectOrientation = (nextOri: BarOrientation) => {
    setOrientation(nextOri);
    // Horizontal bar forbids left/right -> automatically fall back to bottom dock.
    // Vertical sidebar can freely dock on ALL 4 edges (top/bottom/left/right) + floating!
    if (nextOri === "horizontal" && (edge === "left" || edge === "right")) {
      setEdge("bottom");
      setExpanded(false);
    }
  };

  const applyPreset = (id: MotionPresetId) => {
    setPresetId(id);
    setMotion({ ...MOTION_PRESETS[id].params });
  };

  const copyMotionJson = () => {
    const json = JSON.stringify(motion, null, 2);
    navigator.clipboard?.writeText(json).catch(() => {});
    setCopiedParams(true);
    window.setTimeout(() => setCopiedParams(false), 1600);
  };

  const statusText =
    edge === "floating"
      ? expanded
        ? pinned
          ? `自由悬浮 · 已固定 · 宽 ${currentWidthPx}px（移至窗体顶部浮现隐藏拖动手柄）`
          : `自由悬浮 · 未固定 · 宽 ${currentWidthPx}px（移至顶部拖动，点桌面或双击 Ctrl 淡出）`
        : "自由悬浮已隐藏 · 按两次 Ctrl（或点「模拟双击 Ctrl」）原地缩放拉出"
      : expanded
        ? pinned
          ? `${DOCK_EDGE_META[edge].shortLabel}已展开 · 已固定 · 宽 ${currentWidthPx}px（左右边缘可拉宽）`
          : interactionLocked
            ? `${DOCK_EDGE_META[edge].shortLabel}已展开 · 交互/阅读中（暂停自动收起）`
            : `${DOCK_EDGE_META[edge].shortLabel}已展开 · 宽 ${currentWidthPx}px · 移出 ${motion.leaveRetractDelayMs}ms 后自动收起`
        : edge === "left" || edge === "right"
          ? `${DOCK_EDGE_META[edge].shortLabel}已收起为 ${motion.sideHandleThicknessPx}px 贴边细线 · 悬停或点击即滑出${unreadCount > 0 ? `（${unreadCount} 条未读微亮提示）` : ""}`
          : `${DOCK_EDGE_META[edge].shortLabel}已收起为 ${motion.handleThicknessPx}px 贴边细线 · 悬停或双击 Ctrl 滑出`;

  return (
    <div className="flex flex-col gap-4">
      {/* Row 1: Primary Interaction Bar (Orientation + 5 Dock Positions + Double Ctrl + Pin + Polarity) */}
      <div className="flex flex-wrap items-center justify-between gap-2.5 rounded-2xl border border-white/[0.08] bg-[#13161E] px-3.5 py-2.5">
        <div className="flex flex-wrap items-center gap-2">
          {/* Orientation */}
          <div className="flex items-center rounded-xl border border-white/[0.09] bg-[#0D0F14] p-1 text-xs">
            <button
              type="button"
              onClick={() => handleSelectOrientation("horizontal")}
              className={`h-7 rounded-lg px-2.5 font-medium transition-colors ${
                orientation === "horizontal"
                  ? "bg-white/[0.15] text-white"
                  : "text-[#8E96A5] hover:text-white"
              }`}
            >
              横版悬浮条
            </button>
            <button
              type="button"
              onClick={() => handleSelectOrientation("vertical")}
              className={`h-7 rounded-lg px-2.5 font-medium transition-colors ${
                orientation === "vertical"
                  ? "bg-white/[0.15] text-white"
                  : "text-[#8E96A5] hover:text-white"
              }`}
            >
              竖版侧边栏
            </button>
          </div>

          {/* 5 Dock Edges (Horizontal forbids Left/Right; Vertical allows all 4 edges!) */}
          <div className="flex flex-wrap items-center rounded-xl border border-white/[0.09] bg-[#0D0F14] p-1 text-xs">
            {EDGE_OPTIONS.map((opt) => {
              const Icon = opt.icon;
              const active = edge === opt.id;
              const forbidden =
                orientation === "horizontal" &&
                (opt.id === "left" || opt.id === "right");
              return (
                <button
                  key={opt.id}
                  type="button"
                  disabled={forbidden}
                  onClick={() => handleSelectEdge(opt.id)}
                  title={
                    forbidden
                      ? "横版悬浮条禁止贴左/贴右，请先切至「竖版侧边栏」（竖版四边皆可贴）"
                      : opt.label
                  }
                  className={`flex h-7 items-center gap-1 rounded-lg px-2.5 whitespace-nowrap transition-colors ${
                    forbidden
                      ? "cursor-not-allowed text-[#4A5263] line-through opacity-55"
                      : active
                        ? "bg-white/[0.15] font-medium text-white"
                        : "text-[#8E96A5] hover:text-white"
                  }`}
                >
                  <Icon className="size-3.5" />
                  <span>{opt.label}</span>
                </button>
              );
            })}
          </div>
        </div>

        {/* Action Triggers: Simulate Double-Ctrl, Expand/Retract, Pin, Polarity */}
        <div className="flex flex-wrap items-center gap-2">
          <button
            type="button"
            onClick={triggerDoubleCtrl}
            style={{
              borderColor: ctrlFlash === 2 ? bMeta.accentDark : undefined,
              boxShadow:
                ctrlFlash === 2 ? `0 0 0 2px ${bMeta.accentDark}55` : undefined,
            }}
            className={`flex h-8 items-center gap-1.5 rounded-xl border px-3 text-xs font-medium whitespace-nowrap transition-all ${
              ctrlFlash > 0
                ? "border-white/50 bg-white/[0.18] text-white"
                : "border-white/[0.14] bg-white/[0.07] text-white hover:bg-white/[0.13]"
            }`}
          >
            <Keyboard className="size-3.5" />
            <span>模拟双击 Ctrl</span>
            <span className="font-mono-tech rounded bg-black/35 px-1.5 py-0.5 text-[10px] text-[#CBD5E1]">
              {ctrlFlash === 1 ? "1/2" : ctrlFlash === 2 ? "触发!" : "Ctrl×2"}
            </span>
          </button>

          <button
            type="button"
            onClick={onSimulateIncoming}
            title="推送一条带 Markdown 代码块的模拟新回复，验证边缘未读提示与横版新消息抽屉"
            className="flex h-8 items-center gap-1.5 rounded-xl border border-sky-400/35 bg-sky-500/15 px-2.5 text-xs font-medium whitespace-nowrap text-sky-200 transition-colors hover:bg-sky-500/25 hover:text-white"
          >
            <BellRing className="size-3.5" />
            <span>模拟新消息</span>
            {unreadCount > 0 && (
              <span className="rounded-full bg-sky-400 px-1.5 py-0.2 text-[10px] font-bold text-[#0B1120]">
                {unreadCount}
              </span>
            )}
          </button>

          <button
            type="button"
            onClick={handleResetCenter}
            disabled={!isOffCenter}
            title="一键将悬浮窗/停靠锚点回到屏幕正中"
            className={`flex h-8 items-center gap-1 rounded-xl border px-2.5 text-xs whitespace-nowrap transition-colors ${
              isOffCenter
                ? "border-emerald-400/40 bg-emerald-500/15 font-medium text-emerald-200 hover:bg-emerald-500/25"
                : "cursor-default border-white/[0.08] bg-white/[0.03] text-[#667085]"
            }`}
          >
            <LocateFixed className="size-3.5" />
            <span>{isOffCenter ? "一键正中" : "已居中"}</span>
          </button>

          <button
            type="button"
            onClick={() => {
              setExpanded((v) => !v);
              setLastTrigger("manual");
            }}
            className="flex h-8 items-center gap-1 rounded-xl border border-white/[0.10] bg-white/[0.04] px-2.5 text-xs whitespace-nowrap text-[#DCE0E8] transition-colors hover:bg-white/[0.10] hover:text-white"
          >
            <span>{expanded ? "收起到边缘/隐藏" : "立即展开"}</span>
          </button>

          <button
            type="button"
            onClick={onTogglePin}
            className={`flex h-8 items-center gap-1.5 rounded-xl border px-2.5 text-xs font-medium whitespace-nowrap transition-colors ${
              pinned
                ? "border-amber-400/40 bg-amber-500/15 text-amber-200 hover:bg-amber-500/25"
                : "border-white/[0.10] bg-white/[0.04] text-[#9AA2B1] hover:bg-white/[0.10] hover:text-white"
            }`}
          >
            {pinned ? <Pin className="size-3.5" /> : <PinOff className="size-3.5" />}
            <span>{pinned ? "已固定" : "未固定"}</span>
          </button>

          <div className="flex items-center rounded-xl border border-white/[0.09] bg-[#0D0F14] p-1 text-xs">
            <button
              type="button"
              onClick={() => onThemePreferenceChange("light")}
              className={`flex h-6 items-center gap-1 rounded-lg px-2 transition-colors ${
                themePreference === "light"
                  ? "bg-white/[0.15] font-medium text-white"
                  : "text-[#8E96A5] hover:text-white"
              }`}
            >
              <Sun className="size-3 text-amber-300" />
              <span>浅</span>
            </button>
            <button
              type="button"
              onClick={() => onThemePreferenceChange("dark")}
              className={`flex h-6 items-center gap-1 rounded-lg px-2 transition-colors ${
                themePreference === "dark"
                  ? "bg-white/[0.15] font-medium text-white"
                  : "text-[#8E96A5] hover:text-white"
              }`}
            >
              <Moon className="size-3 text-sky-300" />
              <span>深</span>
            </button>
            <button
              type="button"
              onClick={() => onThemePreferenceChange("system")}
              title={`跟随系统当前主题（当前解析为${polarity === "dark" ? "深色" : "浅色"}）`}
              className={`flex h-6 items-center gap-1 rounded-lg px-2 whitespace-nowrap transition-colors ${
                themePreference === "system"
                  ? "bg-white/[0.15] font-medium text-white"
                  : "text-[#8E96A5] hover:text-white"
              }`}
            >
              <Monitor className="size-3 text-emerald-300" />
              <span>跟随系统</span>
            </button>
          </div>
        </div>
      </div>

      {/* Row 2: Quick Scheme (A/B/C) + 4-Brand Switcher */}
      <div className="flex flex-wrap items-center justify-between gap-2.5 px-0.5">
        <div className="flex flex-wrap items-center gap-1.5">
          {SCHEMES.map((s) => (
            <button
              key={s.id}
              type="button"
              onClick={() => onSchemeChange(s.id)}
              className={`h-8 rounded-xl border px-3 text-xs font-medium transition-colors ${
                scheme === s.id
                  ? "border-white/30 bg-white/[0.12] text-white"
                  : "border-white/[0.07] bg-[#13161E] text-[#949CA9] hover:border-white/20 hover:text-white"
              }`}
            >
              {s.code} {s.name}
            </button>
          ))}
        </div>

        <div className="flex flex-wrap items-center gap-1.5">
          {HARNESS_LIST.map((hid) => {
            const hMeta = HARNESS_MATRIX[hid];
            const bm = BRAND_META[hid];
            const active = selection.harness === hid;
            return (
              <button
                key={hid}
                type="button"
                onClick={() => onSelectionChange(makeDefaultSelection(hid))}
                style={active ? { borderColor: bm.accentDark } : undefined}
                className={`flex h-8 items-center gap-1.5 rounded-xl border px-2.5 text-xs transition-colors ${
                  active
                    ? "bg-white/[0.10] font-medium text-white"
                    : "border-white/[0.07] bg-[#13161E] text-[#9AA2B1] hover:border-white/20 hover:text-white"
                }`}
              >
                <CompanyLogo id={hid} className="size-3.5 shrink-0" />
                <span>{hMeta.name}</span>
                <span
                  className="inline-block size-2 rounded-full"
                  style={bm.swatchStyle}
                />
              </button>
            );
          })}
        </div>
      </div>

      {/* ===== SIMULATED WINDOWS 11 MONITOR STAGE ===== */}
      <div
        onMouseDown={(e) => {
          // Clicking empty desktop in floating (undocked) mode simulates Windows blur dismiss when not 固定
          if (e.target === e.currentTarget && edge === "floating" && expanded && !pinned) {
            setExpanded(false);
            setLastTrigger("blur-dismiss");
          }
        }}
        className="relative h-[670px] w-full overflow-hidden rounded-3xl border border-white/15 shadow-[0_30px_80px_-20px_rgba(0,0,0,0.85)] select-none"
        style={{
          background:
            scheme === "neumorphism"
              ? isLight
                ? "#E0E5EC"
                : "#232730"
              : scheme === "terminal"
                ? isLight
                  ? "radial-gradient(circle at 20% 20%, rgba(21,128,61,0.10), transparent 48%), #E8EFE4"
                  : "radial-gradient(circle at 20% 20%, rgba(74,246,38,0.10), transparent 45%), radial-gradient(circle at 82% 80%, rgba(139,233,253,0.08), transparent 45%), #06090D"
                : isLight
                  ? "radial-gradient(circle at 14% 20%, #38BDF8 0%, transparent 45%), radial-gradient(circle at 86% 18%, #F472B6 0%, transparent 44%), radial-gradient(circle at 50% 85%, #34D399 0%, transparent 48%), radial-gradient(circle at 55% 44%, #818CF8 0%, transparent 55%), #DCE8FA"
                  : "radial-gradient(circle at 14% 22%, #0EA5E9 0%, transparent 44%), radial-gradient(circle at 85% 20%, #8B5CF6 0%, transparent 44%), radial-gradient(circle at 48% 88%, #14B8A6 0%, transparent 46%), radial-gradient(circle at 58% 45%, #2563EB 0%, transparent 50%), #070B16",
        }}
      >
        {/* Mock Background IDE / Document Window (extends down behind bottom-docked bar so Liquid Glass refraction visibly bends color & code) */}
        <div
          onMouseDown={() => {
            if (edge === "floating" && expanded && !pinned) {
              setExpanded(false);
              setLastTrigger("blur-dismiss");
            }
          }}
          className={`absolute top-10 right-12 bottom-[44px] left-12 overflow-hidden rounded-2xl transition-colors ${
            scheme === "neumorphism"
              ? isLight
                ? "neumorph-inset-light text-[#2D3748]/80"
                : "neumorph-inset-dark text-[#CBD5E1]/75"
              : scheme === "terminal"
                ? isLight
                  ? "border border-[#15803D]/25 bg-[#F4F7F2]/92 text-[#0F172A]/85"
                  : "border border-[#4AF626]/25 bg-[#0A0E12]/90 text-[#E6EDF3]/80"
                : isLight
                  ? "border border-white/60 bg-white/58 text-[#0F172A]/80 shadow-[0_18px_48px_rgba(15,23,42,0.14)] backdrop-blur-sm"
                  : "border border-white/14 bg-[#0D111C]/72 text-white/75 shadow-[0_24px_60px_rgba(0,0,0,0.55)] backdrop-blur-sm"
          }`}
        >
          <div
            className={`flex h-9 items-center justify-between border-b px-4 text-xs ${
              isLight ? "border-black/[0.07]" : "border-white/[0.08]"
            }`}
          >
            <div className="flex items-center gap-2">
              <span className="size-2.5 rounded-full bg-rose-400" />
              <span className="size-2.5 rounded-full bg-amber-300" />
              <span className="size-2.5 rounded-full bg-emerald-400" />
              <span className="ml-2 font-medium">
                dock_motion.rs — Anything-to-Prompt 桌面仿真环境
              </span>
            </div>
            <span className="font-mono-tech text-[11px] opacity-65">
              可直接按键盘两次 Ctrl 实测呼出 / 收起
            </span>
          </div>

          <div className="grid h-[calc(100%-36px)] grid-cols-12 gap-5 p-6 text-[12.5px] leading-relaxed">
            <div
              className={`col-span-3 space-y-2 border-r pr-4 font-medium ${
                isLight ? "border-black/[0.06]" : "border-white/[0.07]"
              }`}
            >
              <div className="text-[11px] uppercase tracking-wider opacity-50">
                Explorer
              </div>
              <div>src-tauri/src/lib.rs</div>
              <div style={{ color: tokens.accentColor }}>
                src/motionConfig.ts
              </div>
              <div>src/components/DockMotionShell.tsx</div>
              <div>src/brandThemes.ts</div>
              <div>src/components/FourSchemes.tsx</div>
              <div>src/liquidGlassEngine.ts</div>
            </div>

            <div className="col-span-9 flex flex-col justify-between gap-3 pb-2">
              <div className="space-y-3">
                <div className="flex flex-wrap items-center gap-2">
                  <span className="rounded-md bg-blue-600/75 px-2 py-0.5 text-[11px] font-medium text-white">
                    {DOCK_EDGE_META[edge].label}
                  </span>
                  <span className="rounded-md bg-violet-600/70 px-2 py-0.5 text-[11px] font-medium text-white">
                    展开 {motion.expandDurationMs}ms / 收起 {motion.retractDurationMs}ms
                  </span>
                  <span className="rounded-md bg-emerald-600/70 px-2 py-0.5 text-[11px] font-medium text-white">
                    悬停 {motion.hoverExpandDelayMs}ms · 移出缓冲 {motion.leaveRetractDelayMs}ms
                  </span>
                </div>

                <p className="max-w-2xl">
                  {DOCK_EDGE_META[edge].hint}。支持左右拖拉边缘自由调宽（当前{" "}
                  <strong className="font-mono-tech">{currentWidthPx}px</strong>
                  ）、悬停窗体顶部隐藏把手自由拖动停靠/悬浮坐标，点「模拟新消息」可直测未读提示与横版详细 Markdown 抽屉。
                </p>

                <pre
                  className={`font-mono-tech overflow-x-auto rounded-xl p-3.5 text-[11.5px] leading-6 ${
                    isLight ? "bg-slate-900/[0.07]" : "bg-black/35 text-sky-200/90"
                  }`}
                >{`// 正式落地动效与停靠参数（直接复用 src/motionConfig.ts）
export const DOCK_MOTION = {
  edge: "${edge}", orientation: "${orientation}", widthPx: ${currentWidthPx},
  anchorOffset: { x: ${anchorOffset.x}, y: ${anchorOffset.y} }, // 自由停靠/悬浮坐标，可一键回正中
  pinned: ${pinned}, unreadCount: ${unreadCount}, // 固定=禁止自动收起/隐藏
  handle: { topBottom: "${motion.handleThicknessPx}->${motion.handleHoverThicknessPx}px x ${motion.handleLengthPx}px", side: "${motion.sideHandleThicknessPx}->${motion.sideHandleHoverThicknessPx}px x ${motion.sideHandleLengthPx}px", idleOpacity: ${motion.handleIdleOpacity} }, // 四边收起态常显淡淡细线便于定位
  expand: "${motion.expandDurationMs}ms ${motion.expandEasing}",
  retract: "${motion.retractDurationMs}ms ${motion.retractEasing}",
  summonFloat: "${motion.summonDurationMs}ms ${motion.summonEasing} (scale ${motion.summonScaleFrom} -> 1)",
  hoverDelayMs: ${motion.hoverExpandDelayMs}, leaveRetractDelayMs: ${motion.leaveRetractDelayMs},
};`}</pre>
              </div>

              {/* Clean high-contrast optical refraction color bands positioned behind the bottom-docked bar */}
              {scheme !== "neumorphism" && (
                <div className="grid grid-cols-4 gap-2.5 pt-2">
                  <div className="h-16 rounded-xl bg-gradient-to-br from-sky-500/80 to-indigo-600/85" />
                  <div className="h-16 rounded-xl bg-gradient-to-br from-fuchsia-500/80 to-rose-500/85" />
                  <div className="h-16 rounded-xl bg-gradient-to-br from-amber-400/85 to-orange-500/85" />
                  <div className="h-16 rounded-xl bg-gradient-to-br from-emerald-400/85 to-teal-600/85" />
                </div>
              )}
            </div>
          </div>
        </div>

        {/* Live Telemetry Pill inside Desktop (top-right above IDE window — zero overlap with bottom bar) */}
        <div
          className={`pointer-events-none absolute top-2 right-4 z-20 flex max-w-[calc(100%-32px)] flex-wrap items-center gap-2 rounded-full border px-3 py-1 text-[11px] backdrop-blur-md ${
            isLight
              ? "border-black/10 bg-white/82 text-[#0F172A] shadow-sm"
              : "border-white/14 bg-[#0E121B]/82 text-[#E2E8F0] shadow-md"
          }`}
        >
          <span
            className="inline-block size-2 shrink-0 rounded-full"
            style={{ backgroundColor: expanded ? "#10B981" : tokens.accentColor }}
          />
          <span className="font-medium">{statusText}</span>
          <span className="hidden opacity-45 md:inline">|</span>
          <span className="hidden opacity-70 md:inline">
            最近动作：{REASON_LABELS[lastTrigger]}
          </span>
        </div>

        {/* REAL PRODUCTION DockMotionShell + REAL SchemeHorizontalBar / SchemeVerticalDock */}
        <DockMotionShell
          edge={edge}
          orientation={orientation}
          expanded={expanded}
          pinned={pinned}
          interactionLocked={interactionLocked}
          unreadCount={unreadCount}
          widthPx={currentWidthPx}
          anchorOffset={anchorOffset}
          harness={selection.harness}
          scheme={scheme}
          polarity={polarity}
          motion={motion}
          onExpand={(reason) => {
            setExpanded(true);
            setLastTrigger(reason);
          }}
          onRetract={(reason) => {
            setExpanded(false);
            setLastTrigger(reason);
          }}
          onWidthChange={handleWidthChange}
          onAnchorOffsetChange={(next) => {
            setAnchorOffset(next);
            setLastTrigger("drag-move");
          }}
          onResetCenter={handleResetCenter}
        >
          {orientation === "horizontal" ? (
            <SchemeHorizontalBar
              scheme={scheme}
              polarity={polarity}
              themePreference={themePreference}
              selection={selection}
              picks={picks}
              pinned={pinned}
              defaultPanelOpen={false}
              panelDirection={edge === "bottom" ? "up" : "down"}
              panelAlign="center"
              unreadCount={unreadCount}
              latestAssistantText={latestAssistantText}
              onMarkRead={onMarkRead}
              onSelectionChange={onSelectionChange}
              onSchemeChange={onSchemeChange}
              onThemePreferenceChange={onThemePreferenceChange}
              onAddPick={onAddPick}
              onRemovePick={onRemovePick}
              onClearPicks={onClearPicks}
              onTogglePin={onTogglePin}
              onClearThread={onClearThread}
              onSwitchOrientation={() => {
                onMarkRead();
                handleSelectOrientation("vertical");
              }}
              onInteractChange={setInteractionLocked}
            />
          ) : (
            <SchemeVerticalDock
              scheme={scheme}
              polarity={polarity}
              themePreference={themePreference}
              selection={selection}
              picks={picks}
              pinned={pinned}
              dockSide={
                edge === "left"
                  ? "left"
                  : edge === "right"
                    ? "right"
                    : anchorOffset.x < -100
                      ? "left"
                      : "right"
              }
              defaultPanelOpen={false}
              onSelectionChange={onSelectionChange}
              onSchemeChange={onSchemeChange}
              onThemePreferenceChange={onThemePreferenceChange}
              onAddPick={onAddPick}
              onRemovePick={onRemovePick}
              onClearPicks={onClearPicks}
              onTogglePin={onTogglePin}
              onSwitchOrientation={() => handleSelectOrientation("horizontal")}
              onClearThread={onClearThread}
              onDismiss={() => {
                setExpanded(false);
                setLastTrigger("manual");
              }}
              onInteractChange={setInteractionLocked}
              verticalHeightClass="h-[540px]"
            />
          )}
        </DockMotionShell>

        {/* Simulated Windows 11 Taskbar (h = motion.taskbarHeightPx = 44px) */}
        <div
          style={{ height: `${motion.taskbarHeightPx}px` }}
          className={`absolute right-0 bottom-0 left-0 z-20 flex items-center justify-between border-t px-4 backdrop-blur-xl ${
            isLight
              ? "border-black/10 bg-[#F3F6FC]/85 text-[#1E293B]"
              : "border-white/12 bg-[#141720]/88 text-[#E2E8F0]"
          }`}
        >
          {/* Left Weather / Widget stub */}
          <div className="hidden items-center gap-2 text-[11px] opacity-75 sm:flex">
            <span className="font-medium">Win 11 仿真任务栏</span>
            <span className="opacity-50">· 高度 {motion.taskbarHeightPx}px</span>
          </div>

          {/* Center Pinned App Icons */}
          <div className="mx-auto flex items-center gap-2 sm:mx-0">
            {/* Win11 Start */}
            <div className="flex size-8 items-center justify-center rounded-md bg-sky-500/15">
              <div className="grid grid-cols-2 gap-[2px]">
                <span className="size-1.5 rounded-[1px] bg-[#38BDF8]" />
                <span className="size-1.5 rounded-[1px] bg-[#60A5FA]" />
                <span className="size-1.5 rounded-[1px] bg-[#2563EB]" />
                <span className="size-1.5 rounded-[1px] bg-[#3B82F6]" />
              </div>
            </div>
            {/* Terminal */}
            <div
              className={`flex size-8 items-center justify-center rounded-md ${
                isLight ? "bg-black/[0.06]" : "bg-white/[0.07]"
              }`}
            >
              <Terminal className="size-4 opacity-80" />
            </div>
            {/* Active ATP App Indicator */}
            <button
              type="button"
              onClick={triggerDoubleCtrl}
              title="点击切换展开 / 收起（等效双击 Ctrl）"
              className={`relative flex size-8 items-center justify-center rounded-md transition-colors ${
                isLight
                  ? "bg-black/[0.08] hover:bg-black/[0.12]"
                  : "bg-white/[0.12] hover:bg-white/[0.18]"
              }`}
            >
              <CompanyLogo id={selection.harness} className="size-4" />
              {unreadCount > 0 && (
                <span
                  style={{ backgroundColor: tokens.accentColor }}
                  className="absolute -top-0.5 -right-0.5 flex h-3.5 min-w-3.5 items-center justify-center rounded-full px-1 text-[9px] font-bold text-white"
                >
                  {unreadCount}
                </span>
              )}
              <span
                style={{ backgroundColor: tokens.accentColor }}
                className="absolute bottom-0.5 h-[2.5px] w-3.5 rounded-full"
              />
            </button>
          </div>

          {/* Right System Tray */}
          <div className="flex items-center gap-3 text-[11px] opacity-80">
            <Wifi className="size-3.5" />
            <Volume2 className="size-3.5" />
            <div className="font-mono-tech flex flex-col items-end leading-tight">
              <span>23:05</span>
              <span className="text-[9.5px] opacity-70">2026/11/28</span>
            </div>
          </div>
        </div>
      </div>

      {/* ===== LIVE PRODUCTION MOTION PARAMETERS PANEL ===== */}
      <div className="rounded-2xl border border-white/[0.08] bg-[#13161E] p-4">
        <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <SlidersHorizontal className="size-4 text-[#93C5FD]" />
            <span className="text-sm font-semibold text-white">
              正式落地动效参数（实时生效 · 直接复用至 Tauri）
            </span>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <div className="flex items-center rounded-xl border border-white/[0.09] bg-[#0D0F14] p-1 text-xs">
              {(Object.keys(MOTION_PRESETS) as MotionPresetId[]).map((pid) => {
                const p = MOTION_PRESETS[pid];
                return (
                  <button
                    key={pid}
                    type="button"
                    onClick={() => applyPreset(pid)}
                    title={p.note}
                    className={`h-7 rounded-lg px-2.5 transition-colors ${
                      presetId === pid
                        ? "bg-white/[0.15] font-medium text-white"
                        : "text-[#8E96A5] hover:text-white"
                    }`}
                  >
                    {p.label}
                  </button>
                );
              })}
            </div>

            <button
              type="button"
              onClick={copyMotionJson}
              className="flex h-8 items-center gap-1.5 rounded-xl border border-white/[0.10] bg-white/[0.05] px-2.5 text-xs text-[#DCE0E8] transition-colors hover:bg-white/[0.12] hover:text-white"
            >
              {copiedParams ? (
                <>
                  <Check className="size-3.5 text-emerald-400" />
                  <span>已复制参数 JSON</span>
                </>
              ) : (
                <>
                  <Copy className="size-3.5" />
                  <span>复制参数 JSON</span>
                </>
              )}
            </button>
          </div>
        </div>

        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3 xl:grid-cols-6">
          {[
            {
              key: "expandDurationMs" as const,
              label: "贴边展开时长",
              min: 120,
              max: 500,
              step: 10,
              unit: "ms",
            },
            {
              key: "retractDurationMs" as const,
              label: "贴边收起时长",
              min: 100,
              max: 420,
              step: 10,
              unit: "ms",
            },
            {
              key: "summonDurationMs" as const,
              label: "自由拉出时长",
              min: 100,
              max: 420,
              step: 10,
              unit: "ms",
            },
            {
              key: "hoverExpandDelayMs" as const,
              label: "悬停防误触延迟",
              min: 0,
              max: 300,
              step: 10,
              unit: "ms",
            },
            {
              key: "leaveRetractDelayMs" as const,
              label: "移出自动收起缓冲",
              min: 150,
              max: 900,
              step: 20,
              unit: "ms",
            },
            {
              key: "doubleCtrlWindowMs" as const,
              label: "双击 Ctrl 判定窗",
              min: 180,
              max: 500,
              step: 20,
              unit: "ms",
            },
          ].map((item) => (
            <label
              key={item.key}
              className="flex flex-col gap-1.5 rounded-xl border border-white/[0.06] bg-[#0D0F14] px-3 py-2.5"
            >
              <div className="flex items-center justify-between text-[11.5px]">
                <span className="text-[#9BA4B5]">{item.label}</span>
                <span className="font-mono-tech font-medium text-white">
                  {motion[item.key]}
                  {item.unit}
                </span>
              </div>
              <input
                type="range"
                min={item.min}
                max={item.max}
                step={item.step}
                value={motion[item.key]}
                onChange={(e) =>
                  setMotion((prev) => ({
                    ...prev,
                    [item.key]: Number(e.target.value),
                  }))
                }
                className="h-1.5 w-full cursor-pointer accent-[#8B74F0]"
              />
            </label>
          ))}
        </div>

        <div className="font-mono-tech mt-3 flex flex-wrap items-center gap-x-5 gap-y-1 text-[11px] text-[#7E8796]">
          <span>展开曲线：{motion.expandEasing}</span>
          <span>收起曲线：{motion.retractEasing}</span>
          <span>当前宽：{currentWidthPx}px（可左右拖拉）</span>
          <span>
            左/右细线：{motion.sideHandleThicknessPx}px → {motion.sideHandleHoverThicknessPx}px ×{" "}
            {motion.sideHandleLengthPx}px
          </span>
          <span>
            顶/底细线：{motion.handleThicknessPx}px → {motion.handleHoverThicknessPx}px ×{" "}
            {motion.handleLengthPx}px（闲置透明度 {motion.handleIdleOpacity}）
          </span>
        </div>
      </div>
    </div>
  );
};
