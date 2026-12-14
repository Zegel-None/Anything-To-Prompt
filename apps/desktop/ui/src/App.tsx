import { useCallback, useEffect, useRef, useState } from "react";
import {
  Columns2,
  Crosshair,
  Layers,
  LayoutGrid,
  Monitor,
  Moon,
  Move,
  Palette,
  PanelLeft,
  PanelRight,
  PanelTopOpen,
  Rows2,
  Sun,
  Trash2,
} from "lucide-react";
import {
  HARNESS_LIST,
  HARNESS_MATRIX,
  INITIAL_MESSAGES,
  PICK_POOL_12,
  SCHEMES,
  makeDefaultSelection,
  resolveSelectionLabels,
  type CommandSelection,
  type CompanyHarnessId,
  type DockSide,
  type SchemeId,
  type ThemePolarity,
  type ThemePreference,
} from "./commandMatrix";
import { BRAND_META } from "./brandThemes";
import type { ChatTurn, PickAttachment } from "./harnesses";
import { CompanyLogo } from "./components/CompanyLogos";
import { DockMotionSimulator } from "./components/DockMotionSimulator";
import { HarnessRuntime } from "./components/HarnessRuntime";
import {
  SchemeHorizontalBar,
  SchemeVerticalDock,
} from "./components/FourSchemes";
import { LiquidGlassSvgDefs } from "./components/LiquidGlassSvgDefs";

type StageMode =
  | "dock-motion"
  | "single-pair"
  | "scheme-4-brands"
  | "all-horizontal"
  | "all-vertical";

/**
 * Simulated desktop backdrop with REAL dense document & code text underneath
 * so you can verify Scheme B's heavy 48px frosting truly blurs background text away
 * while letting soft color warmth bleed through cleanly.
 */
const RichDesktopBackdrop: React.FC<{
  polarity: ThemePolarity;
  vividGlassTest?: boolean;
  scheme?: SchemeId;
  children: React.ReactNode;
  className?: string;
  contentClassName?: string;
}> = ({
  polarity,
  vividGlassTest = false,
  scheme,
  children,
  className = "",
  contentClassName = "",
}) => {
  if (scheme === "neumorphism") {
    const bg = polarity === "light" ? "#E0E5EC" : "#232730";
    return (
      <div
        className={`relative overflow-visible rounded-3xl ${className}`}
        style={{ background: bg }}
      >
        <div className={`relative z-10 w-full ${contentClassName}`}>{children}</div>
      </div>
    );
  }

  if (polarity === "light") {
    return (
      <div
        className={`relative overflow-visible rounded-3xl border border-black/10 ${className}`}
        style={{
          background:
            scheme === "terminal"
              ? "#E7EFE3"
              : vividGlassTest
                ? "radial-gradient(circle at 12% 20%, #38BDF8 0%, transparent 45%), radial-gradient(circle at 88% 18%, #F472B6 0%, transparent 44%), radial-gradient(circle at 50% 92%, #34D399 0%, transparent 48%), radial-gradient(circle at 55% 45%, #818CF8 0%, transparent 55%), #DCE8FA"
                : "radial-gradient(circle at 20% 15%, rgba(255,255,255,0.95), transparent 55%), radial-gradient(circle at 82% 85%, rgba(191,219,254,0.45), transparent 55%), #ECEFF4",
        }}
      >
        {/* Real text & UI behind the floating window to test frosted legibility */}
        <div
          aria-hidden="true"
          className={`pointer-events-none absolute inset-3.5 overflow-hidden rounded-2xl border select-none ${
            vividGlassTest
              ? "border-white/55 bg-white/45 text-[#0F172A]/75"
              : "border-black/[0.06] bg-white/70 text-[#334155]/60"
          }`}
        >
          <div className="flex h-8 items-center justify-between border-b border-black/[0.07] px-3 text-[11px]">
            <div className="flex items-center gap-1.5">
              <span className="size-2.5 rounded-full bg-[#FB7185]" />
              <span className="size-2.5 rounded-full bg-[#FBBF24]" />
              <span className="size-2.5 rounded-full bg-[#34D399]" />
              <span className="ml-2 font-medium">Review_Notes.md — Workspace IDE</span>
            </div>
            <span className="font-mono-tech opacity-65">UTF-8 · Rust / TSX</span>
          </div>
          <div className="grid grid-cols-12 gap-4 p-5 text-[12px] leading-relaxed">
            <div className="col-span-3 space-y-1.5 border-r border-black/[0.06] pr-3 font-medium">
              <div>src-tauri/src/lib.rs</div>
              <div className="text-[#1D4ED8]">orchestrator/win_tracker.rs</div>
              <div>pick/native_inject.rs</div>
              <div>ui/SixColumnPanel.tsx</div>
              <div>config/settings.json</div>
            </div>
            <div className="col-span-9 space-y-2">
              <div className="flex items-center gap-2">
                <span className="rounded-md bg-blue-600/70 px-2 py-0.5 text-[11px] font-medium text-white">
                  编译通过 151/151
                </span>
                <span className="rounded-md bg-rose-500/65 px-2 py-0.5 text-[11px] font-medium text-white">
                  背景文字抗透射压测区
                </span>
                <span className="rounded-md bg-emerald-600/65 px-2 py-0.5 text-[11px] font-medium text-white">
                  磨砂对比测试
                </span>
              </div>
              <p>
                检查后台窗口高对比度正文在经过 64px 厚磨砂折射后是否会透字干扰前景可读性：
                如果磨砂厚度足够，这段深色文字在玻璃后方应彻底融化为柔和色雾，绝不与前景输入框和 6 列选项打架。
              </p>
              <div className="font-mono-tech rounded-lg bg-slate-900/10 p-2.5 text-[11px]">
                pub fn sync_dock_side(hwnd: HWND, side: DockSide) -&gt; Result&lt;Rect&gt; {"{"}
                <br />
                &nbsp;&nbsp;let anchor = compute_inward_popout(side, 292);
                <br />
                &nbsp;&nbsp;apply_win11_acrylic_blur(hwnd, 64.0, 0.76)?;
                <br />
                {"}"}
              </div>
              <div className="grid grid-cols-3 gap-2 pt-1">
                <div className="h-12 rounded-xl bg-gradient-to-br from-sky-500/60 to-indigo-500/60" />
                <div className="h-12 rounded-xl bg-gradient-to-br from-amber-400/60 to-rose-500/60" />
                <div className="h-12 rounded-xl bg-gradient-to-br from-emerald-400/60 to-cyan-500/60" />
              </div>
            </div>
          </div>
        </div>
        <div className={`relative z-10 w-full ${contentClassName}`}>{children}</div>
      </div>
    );
  }

  return (
    <div
      className={`relative overflow-visible rounded-3xl border border-white/10 ${className}`}
      style={{
        background:
          scheme === "terminal"
            ? "#06090D"
            : vividGlassTest
              ? "radial-gradient(circle at 12% 24%, #0EA5E9 0%, transparent 45%), radial-gradient(circle at 86% 20%, #A855F7 0%, transparent 44%), radial-gradient(circle at 48% 92%, #14B8A6 0%, transparent 48%), radial-gradient(circle at 58% 46%, #2563EB 0%, transparent 52%), #070B16"
              : "radial-gradient(circle at 22% 18%, rgba(56,189,248,0.10), transparent 46%), #12151C",
      }}
    >
      <div
        aria-hidden="true"
        className={`pointer-events-none absolute inset-3.5 overflow-hidden rounded-2xl border select-none ${
          vividGlassTest
            ? "border-white/15 bg-black/30 text-white/75"
            : "border-white/[0.06] bg-black/30 text-white/45"
        }`}
      >
        <div className="flex h-8 items-center justify-between border-b border-white/[0.08] px-3 text-[11px]">
          <div className="flex items-center gap-1.5">
            <span className="size-2.5 rounded-full bg-rose-400/80" />
            <span className="size-2.5 rounded-full bg-amber-300/80" />
            <span className="size-2.5 rounded-full bg-emerald-400/80" />
            <span className="ml-2 font-medium">win_tracker.rs — Antigravity Workspace</span>
          </div>
          <span className="font-mono-tech opacity-65">Release · x86_64</span>
        </div>
        <div className="grid grid-cols-12 gap-4 p-5 text-[12px] leading-relaxed">
          <div className="col-span-3 space-y-1.5 border-r border-white/[0.07] pr-3 font-medium">
            <div>lib.rs</div>
            <div className="text-sky-300">native_inject.rs</div>
            <div>pick/mod.rs</div>
            <div>SixColumnPanel.tsx</div>
            <div>FourSchemes.tsx</div>
          </div>
          <div className="col-span-9 space-y-2">
            <div className="flex items-center gap-2">
              <span className="rounded-md bg-sky-500/65 px-2 py-0.5 text-[11px] font-medium text-white">
                Cargo Test 151 Pass
              </span>
              <span className="rounded-md bg-fuchsia-500/60 px-2 py-0.5 text-[11px] font-medium text-white">
                暗色背景抗透字测试
              </span>
              <span className="rounded-md bg-teal-500/60 px-2 py-0.5 text-[11px] font-medium text-white">
                64px 厚磨砂
              </span>
            </div>
            <p>
              验证暗色液态玻璃浮在亮色代码与彩色窗口上时，厚磨砂层会把背后高频文字柔和虚化掉，只留细腻环境光晕而不干扰阅读前景文字。
            </p>
            <div className="font-mono-tech rounded-lg bg-white/[0.06] p-2.5 text-[11px] text-sky-200">
              if dock_side == DockSide::Right {"{"} popout_panel_on_left(292); {"}"}
              <br />
              else {"{"} popout_panel_on_right(292); {"}"}
            </div>
            <div className="grid grid-cols-3 gap-2 pt-1">
              <div className="h-12 rounded-xl bg-gradient-to-br from-sky-400/55 to-blue-600/55" />
              <div className="h-12 rounded-xl bg-gradient-to-br from-fuchsia-500/55 to-purple-700/55" />
              <div className="h-12 rounded-xl bg-gradient-to-br from-emerald-400/55 to-cyan-600/55" />
            </div>
          </div>
        </div>
      </div>
      <div className={`relative z-10 w-full ${contentClassName}`}>{children}</div>
    </div>
  );
};

export function App() {
  const [stageMode, setStageMode] = useState<StageMode>("dock-motion");
  const [activeScheme, setActiveScheme] = useState<SchemeId>("liquid");
  const [themePreference, setThemePreference] =
    useState<ThemePreference>("system");
  const [systemDark, setSystemDark] = useState<boolean>(() =>
    typeof window !== "undefined" && typeof window.matchMedia === "function"
      ? window.matchMedia("(prefers-color-scheme: dark)").matches
      : false,
  );
  useEffect(() => {
    if (typeof window === "undefined" || typeof window.matchMedia !== "function")
      return;
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const onChange = (ev: MediaQueryListEvent) => setSystemDark(ev.matches);
    setSystemDark(mq.matches);
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  }, []);
  const effectivePolarity: ThemePolarity =
    themePreference === "system"
      ? systemDark
        ? "dark"
        : "light"
      : themePreference;
  const [brandCompareOrientation, setBrandCompareOrientation] = useState<
    "horizontal" | "vertical"
  >("horizontal");
  const [dockSide, setDockSide] = useState<DockSide>("right");
  const [panelDefaultOpen, setPanelDefaultOpen] = useState(true);
  const [pinned, setPinned] = useState(false);

  const [selection, setSelection] = useState<CommandSelection>(() =>
    makeDefaultSelection("claude"),
  );
  const [brandSelections, setBrandSelections] = useState<
    Record<CompanyHarnessId, CommandSelection>
  >(() => ({
    antigravity: makeDefaultSelection("antigravity"),
    codex: makeDefaultSelection("codex"),
    deepseek: makeDefaultSelection("deepseek"),
    claude: makeDefaultSelection("claude"),
    webcodex: makeDefaultSelection("webcodex"),
  }));
  const [messages, setMessages] = useState<ChatTurn[]>(() => [
    ...INITIAL_MESSAGES,
  ]);
  const [picks, setPicks] = useState<PickAttachment[]>(() =>
    PICK_POOL_12.slice(0, 3),
  );
  const [isRunning, setIsRunning] = useState(false);
  const [unreadCount, setUnreadCount] = useState(0);

  const timerRef = useRef<number | undefined>(undefined);
  const pickSeqRef = useRef(3);
  const simReplyIdxRef = useRef(0);

  const addOnePick = useCallback(() => {
    const preset = PICK_POOL_12[pickSeqRef.current % PICK_POOL_12.length];
    pickSeqRef.current += 1;
    setPicks((prev) => [
      ...prev,
      { ...preset, id: `${preset.id}-${Date.now()}-${pickSeqRef.current}` },
    ]);
  }, []);

  const loadTwelvePicks = useCallback(() => {
    const stamp = Date.now();
    setPicks(
      PICK_POOL_12.map((item, idx) => ({
        ...item,
        id: `${item.id}-${stamp}-${idx}`,
      })),
    );
  }, []);

  const removePick = useCallback((id: string) => {
    setPicks((prev) => prev.filter((p) => p.id !== id));
  }, []);

  const clearPicks = useCallback(() => setPicks([]), []);

  const clearThread = useCallback(() => {
    if (timerRef.current) window.clearTimeout(timerRef.current);
    setIsRunning(false);
    setMessages([]);
  }, []);

  const cancelReply = useCallback(() => {
    if (timerRef.current) window.clearTimeout(timerRef.current);
    setIsRunning(false);
  }, []);

  const sendMessage = useCallback(
    (text: string) => {
      const count = picks.length;
      const userTurn: ChatTurn = {
        id: `u-${Date.now()}`,
        role: "user",
        text,
        attachments: count > 0 ? [...picks] : undefined,
      };
      setMessages((prev) => [...prev, userTurn]);
      setPicks([]);
      setIsRunning(true);

      const { h, ws, model, effort, perm } = resolveSelectionLabels(selection);
      const replyText = `已路由至 **${h.name}** / \`${ws.label}\` / **${model.label}**（${effort.label}，${perm.label}）：\n\n${text}\n\n${
        count > 0 ? `已随原生文件句柄附带 ${count} 项拾取截图。` : "纯文本已投递。"
      }`;

      timerRef.current = window.setTimeout(() => {
        setMessages((prev) => [
          ...prev,
          { id: `a-${Date.now()}`, role: "assistant", text: replyText },
        ]);
        setIsRunning(false);
        setUnreadCount((c) => c + 1);
      }, 360);
    },
    [picks, selection],
  );

  const simulateIncomingReply = useCallback(() => {
    const { h, ws, model } = resolveSelectionLabels(selection);
    const samples = [
      `已完成 **${ws.label}** 静态检查（由 **${h.name} · ${model.label}** 推送）：\n\n- 检测到左右停靠隐形热区坐标已与自由偏移 \`anchorOffset.y\` 对齐；\n- 横版 4 品牌输入条高度已统一锁定，无换行撑高。\n\n\`\`\`ts\nexport const verified = { sideHandleIdle: "hidden", topBottomOpacity: 0.34 };\n\`\`\``,
      `已生成 **${h.name}** 新一轮回归结论：\n\n1. 竖版点击 Logo 仅展开 7 项表头，悬停单项向内侧独立弹出可滚动列表；\n2. 点击顶部「一键正中」可将停靠锚点丝滑归零。`,
    ];
    const text = samples[simReplyIdxRef.current % samples.length];
    simReplyIdxRef.current += 1;
    setMessages((prev) => [
      ...prev,
      { id: `a-sim-${Date.now()}`, role: "assistant", text },
    ]);
    setUnreadCount((c) => c + 1);
  }, [selection]);

  const markRead = useCallback(() => setUnreadCount(0), []);

  const latestAssistantText =
    [...messages]
      .reverse()
      .find((m) => m.role === "assistant")
      ?.text.replace(/```[\s\S]*?```/g, "[代码块]")
      .replace(/[*`#\n]+/g, " ")
      .trim() ?? "";

  const currentMeta =
    SCHEMES.find((s) => s.id === activeScheme) ?? SCHEMES[0];

  return (
    <HarnessRuntime
      messages={messages}
      isRunning={isRunning}
      onSendText={sendMessage}
      onCancel={cancelReply}
    >
      <div
        data-scheme={activeScheme}
        className="min-h-screen bg-[#0D0F14] text-[#ECEEF2]"
      >
        <LiquidGlassSvgDefs />
        {/* Top Workbench Header */}
        <header className="sticky top-0 z-40 border-b border-white/[0.08] bg-[#0D0F14]/94 backdrop-blur-md">
          <div className="mx-auto flex h-14 max-w-[1520px] items-center justify-between gap-3 px-5">
            <div className="flex items-center gap-2.5">
              <span className="text-sm font-semibold whitespace-nowrap text-white">
                悬浮窗五强（A / B / C / D / E）× 4 家品牌配色
              </span>
              <span className="hidden text-xs whitespace-nowrap text-[#7E8796] 2xl:inline">
                切换 Harness 整条自动切换官网品牌色系
              </span>
            </div>

            <nav className="flex items-center rounded-xl border border-white/[0.08] bg-[#151820] p-1 text-xs">
              <button
                type="button"
                onClick={() => setStageMode("dock-motion")}
                className={`flex h-7 items-center gap-1.5 rounded-lg px-2.5 whitespace-nowrap transition-colors ${
                  stageMode === "dock-motion"
                    ? "bg-white/[0.14] font-medium text-white"
                    : "text-[#8E96A5] hover:text-white"
                }`}
              >
                <Move className="size-3.5" />
                <span>停靠动效实测</span>
              </button>
              <button
                type="button"
                onClick={() => setStageMode("single-pair")}
                className={`flex h-7 items-center gap-1.5 rounded-lg px-2.5 whitespace-nowrap transition-colors ${
                  stageMode === "single-pair"
                    ? "bg-white/[0.13] font-medium text-white"
                    : "text-[#8E96A5] hover:text-white"
                }`}
              >
                <Columns2 className="size-3.5" />
                <span>单套明暗细看</span>
              </button>
              <button
                type="button"
                onClick={() => setStageMode("scheme-4-brands")}
                className={`flex h-7 items-center gap-1.5 rounded-lg px-2.5 whitespace-nowrap transition-colors ${
                  stageMode === "scheme-4-brands"
                    ? "bg-white/[0.13] font-medium text-white"
                    : "text-[#8E96A5] hover:text-white"
                }`}
              >
                <Palette className="size-3.5" />
                <span>4 家品牌全比</span>
              </button>
              <button
                type="button"
                onClick={() => setStageMode("all-horizontal")}
                className={`flex h-7 items-center gap-1.5 rounded-lg px-2.5 whitespace-nowrap transition-colors ${
                  stageMode === "all-horizontal"
                    ? "bg-white/[0.13] font-medium text-white"
                    : "text-[#8E96A5] hover:text-white"
                }`}
              >
                <Rows2 className="size-3.5" />
                <span>五套横版</span>
              </button>
              <button
                type="button"
                onClick={() => setStageMode("all-vertical")}
                className={`flex h-7 items-center gap-1.5 rounded-lg px-2.5 whitespace-nowrap transition-colors ${
                  stageMode === "all-vertical"
                    ? "bg-white/[0.13] font-medium text-white"
                    : "text-[#8E96A5] hover:text-white"
                }`}
              >
                <LayoutGrid className="size-3.5" />
                <span>五套竖版</span>
              </button>
            </nav>

            <div className="flex items-center gap-1.5">
              <button
                type="button"
                onClick={() => setPanelDefaultOpen((v) => !v)}
                className={`flex h-8 shrink-0 items-center gap-1.5 rounded-lg border px-2.5 text-xs font-medium whitespace-nowrap transition-colors ${
                  panelDefaultOpen
                    ? "border-emerald-400/40 bg-emerald-500/15 text-emerald-200 hover:bg-emerald-500/25"
                    : "border-white/[0.10] bg-white/[0.05] text-[#DCE0E8] hover:bg-white/[0.10]"
                }`}
              >
                <PanelTopOpen className="size-3.5" />
                <span>{panelDefaultOpen ? "收起配置面板" : "展开配置面板"}</span>
              </button>

              <button
                type="button"
                onClick={addOnePick}
                className="flex h-8 shrink-0 items-center gap-1 rounded-lg border border-white/[0.10] bg-white/[0.04] px-2.5 text-xs whitespace-nowrap text-[#DCE0E8] transition-colors hover:bg-white/[0.10] hover:text-white"
              >
                <Crosshair className="size-3.5" />
                <span>+1</span>
              </button>
              <button
                type="button"
                onClick={loadTwelvePicks}
                className="flex h-8 shrink-0 items-center gap-1 rounded-lg border border-[#60A5FA]/35 bg-[#3B82F6]/16 px-2.5 text-xs font-medium whitespace-nowrap text-[#BFDBFE] transition-colors hover:bg-[#3B82F6]/28 hover:text-white"
              >
                <Layers className="size-3.5" />
                <span>12 拾取 ({picks.length})</span>
              </button>
              {picks.length > 0 && (
                <button
                  type="button"
                  onClick={clearPicks}
                  title="清空拾取"
                  className="flex size-8 shrink-0 items-center justify-center rounded-lg border border-white/[0.08] text-[#8E96A5] transition-colors hover:bg-white/[0.08] hover:text-white"
                >
                  <Trash2 className="size-3.5" />
                </button>
              )}
            </div>
          </div>
        </header>

        <main className="mx-auto max-w-[1520px] px-5 py-6">
          {/* MODE 0: Interactive Simulated Windows 11 Desktop — Dock & Motion Physics Lab */}
          {stageMode === "dock-motion" && (
            <DockMotionSimulator
              scheme={activeScheme}
              polarity={effectivePolarity}
              themePreference={themePreference}
              selection={selection}
              picks={picks}
              pinned={pinned}
              unreadCount={unreadCount}
              latestAssistantText={latestAssistantText}
              onSchemeChange={setActiveScheme}
              onThemePreferenceChange={setThemePreference}
              onSelectionChange={setSelection}
              onAddPick={addOnePick}
              onRemovePick={removePick}
              onClearPicks={clearPicks}
              onTogglePin={() => setPinned((v) => !v)}
              onClearThread={clearThread}
              onSimulateIncoming={simulateIncomingReply}
              onMarkRead={markRead}
            />
          )}

          {/* Global 4-Harness Official Brand Switcher (synced with Logo / 7-col panel) */}
          {stageMode !== "scheme-4-brands" && stageMode !== "dock-motion" && (
            <div className="mb-5 flex flex-wrap items-center justify-between gap-2.5 rounded-2xl border border-white/[0.08] bg-[#13161E] px-3.5 py-2.5">
              <div className="flex items-center gap-2 text-xs text-[#9AA2B1]">
                <Palette className="size-3.5 text-white/75" />
                <span className="font-medium text-white">当前 Harness 品牌配色</span>
                <span className="hidden text-[11px] text-[#7E8796] md:inline">
                  （与悬浮条左侧 Logo 7 列/2 级配置及换肤实时联动）
                </span>
              </div>
              <div className="flex flex-wrap items-center gap-2">
                {HARNESS_LIST.map((hid) => {
                  const hMeta = HARNESS_MATRIX[hid];
                  const bMeta = BRAND_META[hid];
                  const active = selection.harness === hid;
                  return (
                    <button
                      key={hid}
                      type="button"
                      onClick={() => setSelection(makeDefaultSelection(hid))}
                      style={
                        active
                          ? {
                              borderColor: bMeta.accentDark,
                              backgroundColor: "rgba(255,255,255,0.09)",
                            }
                          : undefined
                      }
                      className={`flex items-center gap-2 rounded-xl border px-3 py-1.5 text-left transition-all ${
                        active
                          ? "text-white shadow-sm"
                          : "border-white/[0.08] bg-white/[0.03] text-[#9EA7B8] hover:border-white/20 hover:text-white"
                      }`}
                    >
                      <CompanyLogo id={hid} className="size-4 shrink-0" />
                      <div className="flex flex-col leading-tight">
                        <span className="flex items-center gap-1.5 text-xs font-medium">
                          <span>{hMeta.name}</span>
                          <span
                            className="inline-block size-2.5 rounded-full ring-1 ring-white/25"
                            style={bMeta.swatchStyle}
                          />
                        </span>
                        <span className="font-mono-tech text-[10px] opacity-65">
                          {bMeta.colorName}
                        </span>
                      </div>
                    </button>
                  );
                })}
              </div>
            </div>
          )}

          {/* MODE 1: Single Scheme — Light vs Dark Detailed */}
          {stageMode === "single-pair" && (
            <div className="flex flex-col gap-8">
              {/* 5-Scheme Selector */}
              <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2 lg:grid-cols-5">
                {SCHEMES.map((s) => {
                  const active = s.id === activeScheme;
                  return (
                    <button
                      key={s.id}
                      type="button"
                      onClick={() => setActiveScheme(s.id)}
                      className={`flex flex-col items-start rounded-2xl border px-4 py-3 text-left transition-all ${
                        active
                          ? "border-white/32 bg-white/[0.10]"
                          : "border-white/[0.07] bg-[#14171F] hover:border-white/18 hover:bg-[#191D27]"
                      }`}
                    >
                      <span className="text-sm font-semibold text-white">
                        {s.code} {s.name}
                      </span>
                      <span className="mt-0.5 text-[11.5px] leading-snug text-[#8E96A5]">
                        {s.tagline}
                      </span>
                    </button>
                  );
                })}
              </div>

              {/* Section 1: Horizontal Bar — Light vs Dark */}
              <section className="flex flex-col gap-3">
                <div className="flex flex-wrap items-baseline justify-between gap-2 px-1">
                  <h2 className="text-sm font-semibold text-white">
                    {currentMeta.code}「{currentMeta.name}」×{" "}
                    {HARNESS_MATRIX[selection.harness].name}（
                    {BRAND_META[selection.harness].colorName}）横版悬浮条
                  </h2>
                  <span className="font-mono-tech text-xs text-[#8E96A5]">
                    官方主色：{BRAND_META[selection.harness].hexLabel}
                  </span>
                </div>

                <div className="grid grid-cols-1 gap-5 2xl:grid-cols-2">
                  {(["light", "dark"] as const).map((pol) => (
                    <div key={pol} className="flex flex-col gap-2">
                      <div className="flex items-center gap-1.5 px-1 text-xs text-[#A1A9B8]">
                        {pol === "light" ? (
                          <Sun className="size-3.5 text-amber-300" />
                        ) : (
                          <Moon className="size-3.5 text-sky-300" />
                        )}
                        <span>{pol === "light" ? "浅色模式" : "暗色模式"}</span>
                      </div>

                      <RichDesktopBackdrop
                        polarity={pol}
                        vividGlassTest={activeScheme === "liquid"}
                        scheme={activeScheme}
                        className={`flex flex-col items-center px-6 pt-8 transition-all ${
                          panelDefaultOpen
                            ? "min-h-[505px] justify-start pb-8"
                            : "min-h-[220px] justify-center pb-8"
                        }`}
                      >
                        <div className="mx-auto w-full max-w-[660px]">
                          <SchemeHorizontalBar
                            scheme={activeScheme}
                            polarity={pol}
                            themePreference={themePreference}
                            selection={selection}
                            picks={picks}
                            pinned={pinned}
                            defaultPanelOpen={panelDefaultOpen}
                            unreadCount={unreadCount}
                            latestAssistantText={latestAssistantText}
                            onMarkRead={markRead}
                            onSelectionChange={setSelection}
                            onSchemeChange={setActiveScheme}
                            onPolarityChange={setThemePreference}
                            onThemePreferenceChange={setThemePreference}
                            onAddPick={addOnePick}
                            onRemovePick={removePick}
                            onClearPicks={clearPicks}
                            onTogglePin={() => setPinned((v) => !v)}
                            onClearThread={clearThread}
                          />
                        </div>
                      </RichDesktopBackdrop>
                    </div>
                  ))}
                </div>
              </section>

              {/* Section 2: Vertical Dock — Dock-Side-Aware 2-Level Vertical Header Menu */}
              <section className="flex flex-col gap-3">
                <div className="flex flex-wrap items-center justify-between gap-3 px-1">
                  <div>
                    <h2 className="text-sm font-semibold text-white">
                      {currentMeta.code}「{currentMeta.name}」竖版侧边栏 —{" "}
                      {dockSide === "right"
                        ? "靠右停靠（点 Logo 在左侧先弹 7 项表头，悬停再弹单项列表）"
                        : "靠左停靠（点 Logo 在右侧先弹 7 项表头，悬停再弹单项列表）"}
                    </h2>
                    <p className="mt-0.5 text-xs text-[#8E96A5]">
                      模拟整块桌面屏幕边缘：点 Logo 只弹紧凑表头列，悬停任意表头再朝内侧独立弹出可滚动选项框（含第 7 项换肤）
                    </p>
                  </div>

                  {/* Explicit Dock Side Switcher */}
                  <div className="flex items-center rounded-xl border border-white/[0.10] bg-[#151820] p-1 text-xs">
                    <button
                      type="button"
                      onClick={() => setDockSide("left")}
                      className={`flex h-7 items-center gap-1.5 rounded-lg px-3 whitespace-nowrap transition-colors ${
                        dockSide === "left"
                          ? "bg-white/[0.15] font-medium text-white"
                          : "text-[#8E96A5] hover:text-white"
                      }`}
                    >
                      <PanelLeft className="size-3.5" />
                      <span>停靠屏幕左侧 → 面板弹右边</span>
                    </button>
                    <button
                      type="button"
                      onClick={() => setDockSide("right")}
                      className={`flex h-7 items-center gap-1.5 rounded-lg px-3 whitespace-nowrap transition-colors ${
                        dockSide === "right"
                          ? "bg-white/[0.15] font-medium text-white"
                          : "text-[#8E96A5] hover:text-white"
                      }`}
                    >
                      <PanelRight className="size-3.5" />
                      <span>停靠屏幕右侧 ← 面板弹左边</span>
                    </button>
                  </div>
                </div>

                {/* Each Polarity gets a full-width simulated screen stage so Left/Right dock + 284px vertical popout have room with zero clipping */}
                <div className="flex flex-col gap-5">
                  {(["light", "dark"] as const).map((pol) => (
                    <div key={pol} className="flex flex-col gap-2">
                      <div className="flex items-center gap-1.5 px-1 text-xs text-[#A1A9B8]">
                        {pol === "light" ? (
                          <Sun className="size-3.5 text-amber-300" />
                        ) : (
                          <Moon className="size-3.5 text-sky-300" />
                        )}
                        <span>
                          {pol === "light" ? "浅色竖版" : "暗色竖版"} ·{" "}
                          {dockSide === "right" ? "贴右停靠" : "贴左停靠"}
                        </span>
                      </div>

                      <RichDesktopBackdrop
                        polarity={pol}
                        vividGlassTest={activeScheme === "liquid"}
                        scheme={activeScheme}
                        className="p-5"
                        contentClassName={`flex ${
                          dockSide === "right" ? "justify-end" : "justify-start"
                        }`}
                      >
                        <div
                          className={`w-[390px] max-w-full ${
                            dockSide === "right" ? "ml-auto" : "mr-auto"
                          }`}
                        >
                          <SchemeVerticalDock
                            scheme={activeScheme}
                            polarity={pol}
                            themePreference={themePreference}
                            selection={selection}
                            picks={picks}
                            pinned={pinned}
                            dockSide={dockSide}
                            defaultPanelOpen={panelDefaultOpen}
                            onSelectionChange={setSelection}
                            onSchemeChange={setActiveScheme}
                            onPolarityChange={setThemePreference}
                            onThemePreferenceChange={setThemePreference}
                            onAddPick={addOnePick}
                            onRemovePick={removePick}
                            onClearPicks={clearPicks}
                            onTogglePin={() => setPinned((v) => !v)}
                            onClearThread={clearThread}
                            verticalHeightClass="h-[600px]"
                          />
                        </div>
                      </RichDesktopBackdrop>
                    </div>
                  ))}
                </div>
              </section>
            </div>
          )}

          {/* MODE 2: Current Scheme (A / B / C) × All 4 Official Brand Palettes Side-by-Side */}
          {stageMode === "scheme-4-brands" && (
            <div className="flex flex-col gap-6">
              <div className="flex flex-wrap items-center justify-between gap-3">
                <div className="flex flex-wrap items-center gap-2">
                  {SCHEMES.map((s) => {
                    const active = s.id === activeScheme;
                    return (
                      <button
                        key={s.id}
                        type="button"
                        onClick={() => setActiveScheme(s.id)}
                        className={`flex h-9 items-center gap-2 rounded-xl border px-3.5 text-xs font-medium transition-all ${
                          active
                            ? "border-white/35 bg-white/[0.12] text-white"
                            : "border-white/[0.08] bg-[#14171F] text-[#969FAD] hover:border-white/20 hover:text-white"
                        }`}
                      >
                        <span>
                          {s.code} {s.name}
                        </span>
                      </button>
                    );
                  })}
                </div>

                <div className="flex flex-wrap items-center gap-2">
                  <div className="flex items-center rounded-xl border border-white/[0.09] bg-[#151820] p-1 text-xs">
                    <button
                      type="button"
                      onClick={() => setBrandCompareOrientation("horizontal")}
                      className={`flex h-7 items-center gap-1 rounded-lg px-2.5 transition-colors ${
                        brandCompareOrientation === "horizontal"
                          ? "bg-white/[0.14] font-medium text-white"
                          : "text-[#8E96A5] hover:text-white"
                      }`}
                    >
                      <span>横版条</span>
                    </button>
                    <button
                      type="button"
                      onClick={() => setBrandCompareOrientation("vertical")}
                      className={`flex h-7 items-center gap-1 rounded-lg px-2.5 transition-colors ${
                        brandCompareOrientation === "vertical"
                          ? "bg-white/[0.14] font-medium text-white"
                          : "text-[#8E96A5] hover:text-white"
                      }`}
                    >
                      <span>竖版栏</span>
                    </button>
                  </div>

                  <div className="flex items-center rounded-xl border border-white/[0.09] bg-[#151820] p-1 text-xs">
                    <button
                      type="button"
                      onClick={() => setThemePreference("light")}
                      className={`flex h-7 items-center gap-1.5 rounded-lg px-2.5 transition-colors ${
                        themePreference === "light"
                          ? "bg-white/[0.14] font-medium text-white"
                          : "text-[#8E96A5] hover:text-white"
                      }`}
                    >
                      <Sun className="size-3.5 text-amber-300" />
                      <span>浅色</span>
                    </button>
                    <button
                      type="button"
                      onClick={() => setThemePreference("dark")}
                      className={`flex h-7 items-center gap-1.5 rounded-lg px-2.5 transition-colors ${
                        themePreference === "dark"
                          ? "bg-white/[0.14] font-medium text-white"
                          : "text-[#8E96A5] hover:text-white"
                      }`}
                    >
                      <Moon className="size-3.5 text-sky-300" />
                      <span>暗色</span>
                    </button>
                    <button
                      type="button"
                      onClick={() => setThemePreference("system")}
                      className={`flex h-7 items-center gap-1.5 rounded-lg px-2.5 transition-colors ${
                        themePreference === "system"
                          ? "bg-white/[0.14] font-medium text-white"
                          : "text-[#8E96A5] hover:text-white"
                      }`}
                    >
                      <Monitor className="size-3.5 text-emerald-300" />
                      <span>跟随系统</span>
                    </button>
                  </div>
                </div>
              </div>

              <div className="grid grid-cols-1 gap-5 xl:grid-cols-2">
                {HARNESS_LIST.map((hid) => {
                  const hMeta = HARNESS_MATRIX[hid];
                  const bMeta = BRAND_META[hid];
                  const cardSel = brandSelections[hid];
                  return (
                    <section key={hid} className="flex flex-col gap-2">
                      <div className="flex items-center justify-between gap-2 px-1">
                        <div className="flex items-center gap-2">
                          <CompanyLogo id={hid} className="size-4 shrink-0" />
                          <span className="text-sm font-semibold text-white">
                            {hMeta.name}
                          </span>
                          <span className="inline-flex items-center gap-1.5 rounded-full border border-white/[0.09] bg-white/[0.04] px-2 py-0.5 text-[11px] text-[#C8D0DF]">
                            <span
                              className="inline-block size-2 rounded-full"
                              style={bMeta.swatchStyle}
                            />
                            <span>{bMeta.colorName}</span>
                          </span>
                        </div>
                        <div className="flex items-center gap-2.5">
                          <span className="font-mono-tech hidden text-[11px] text-[#7E8796] sm:inline">
                            {bMeta.hexLabel}
                          </span>
                          <button
                            type="button"
                            onClick={() => {
                              setSelection(cardSel);
                              setStageMode("single-pair");
                            }}
                            className="text-xs text-[#93C5FD] transition-colors hover:text-white"
                          >
                            单套细看
                          </button>
                        </div>
                      </div>

                      {brandCompareOrientation === "horizontal" ? (
                        <RichDesktopBackdrop
                          polarity={effectivePolarity}
                          vividGlassTest={activeScheme === "liquid"}
                          scheme={activeScheme}
                          className="flex min-h-[220px] items-center justify-center px-5 py-8"
                        >
                          <div className="mx-auto w-full max-w-[600px]">
                            <SchemeHorizontalBar
                              scheme={activeScheme}
                              polarity={effectivePolarity}
                              themePreference={themePreference}
                              selection={cardSel}
                              picks={picks}
                              pinned={pinned}
                              defaultPanelOpen={false}
                              unreadCount={unreadCount}
                              latestAssistantText={latestAssistantText}
                              onMarkRead={markRead}
                              onSelectionChange={(next) =>
                                setBrandSelections((prev) => ({
                                  ...prev,
                                  [hid]: next,
                                }))
                              }
                              onSchemeChange={setActiveScheme}
                              onPolarityChange={setThemePreference}
                              onThemePreferenceChange={setThemePreference}
                              onAddPick={addOnePick}
                              onRemovePick={removePick}
                              onClearPicks={clearPicks}
                              onTogglePin={() => setPinned((v) => !v)}
                              onClearThread={clearThread}
                              onSwitchOrientation={() =>
                                setBrandCompareOrientation("vertical")
                              }
                            />
                          </div>
                        </RichDesktopBackdrop>
                      ) : (
                        <RichDesktopBackdrop
                          polarity={effectivePolarity}
                          vividGlassTest={activeScheme === "liquid"}
                          scheme={activeScheme}
                          className="p-4"
                          contentClassName="flex justify-center"
                        >
                          <div className="w-[390px] max-w-full">
                            <SchemeVerticalDock
                              scheme={activeScheme}
                              polarity={effectivePolarity}
                              themePreference={themePreference}
                              selection={cardSel}
                              picks={picks}
                              pinned={pinned}
                              dockSide={dockSide}
                              defaultPanelOpen={false}
                              onSelectionChange={(next) =>
                                setBrandSelections((prev) => ({
                                  ...prev,
                                  [hid]: next,
                                }))
                              }
                              onSchemeChange={setActiveScheme}
                              onPolarityChange={setThemePreference}
                              onThemePreferenceChange={setThemePreference}
                              onAddPick={addOnePick}
                              onRemovePick={removePick}
                              onClearPicks={clearPicks}
                              onTogglePin={() => setPinned((v) => !v)}
                              onSwitchOrientation={() =>
                                setBrandCompareOrientation("horizontal")
                              }
                              onClearThread={clearThread}
                              verticalHeightClass="h-[520px]"
                            />
                          </div>
                        </RichDesktopBackdrop>
                      )}
                    </section>
                  );
                })}
              </div>
            </div>
          )}

          {/* MODE 3: All 3 Horizontal Bars — Light vs Dark */}
          {stageMode === "all-horizontal" && (
            <div className="flex flex-col gap-9">
              {SCHEMES.map((s) => (
                <section key={s.id} className="flex flex-col gap-3">
                  <div className="flex flex-wrap items-baseline justify-between gap-2 px-1">
                    <div className="flex items-baseline gap-2.5">
                      <h2 className="text-sm font-semibold text-white">
                        {s.code}：{s.name}
                      </h2>
                      <span className="text-xs text-[#949CA9]">{s.tagline}</span>
                    </div>
                    <button
                      type="button"
                      onClick={() => {
                        setActiveScheme(s.id);
                        setStageMode("single-pair");
                      }}
                      className="text-xs text-[#93C5FD] transition-colors hover:text-white"
                    >
                      进入此方案明暗细看
                    </button>
                  </div>

                  <div className="grid grid-cols-1 gap-4 xl:grid-cols-2">
                    {(["light", "dark"] as const).map((pol) => (
                      <RichDesktopBackdrop
                        key={pol}
                        polarity={pol}
                        vividGlassTest={s.id === "liquid"}
                        scheme={s.id}
                        className="flex min-h-[210px] items-center justify-center px-5 py-8"
                      >
                        <div className="mx-auto w-full max-w-[600px]">
                          <SchemeHorizontalBar
                            scheme={s.id}
                            polarity={pol}
                            themePreference={themePreference}
                            selection={selection}
                            picks={picks}
                            pinned={pinned}
                            defaultPanelOpen={false}
                            unreadCount={unreadCount}
                            latestAssistantText={latestAssistantText}
                            onMarkRead={markRead}
                            onSelectionChange={setSelection}
                            onSchemeChange={setActiveScheme}
                            onPolarityChange={setThemePreference}
                            onThemePreferenceChange={setThemePreference}
                            onAddPick={addOnePick}
                            onRemovePick={removePick}
                            onClearPicks={clearPicks}
                            onTogglePin={() => setPinned((v) => !v)}
                            onClearThread={clearThread}
                            onSwitchOrientation={() => {
                              setActiveScheme(s.id);
                              setStageMode("single-pair");
                            }}
                          />
                        </div>
                      </RichDesktopBackdrop>
                    ))}
                  </div>
                </section>
              ))}
            </div>
          )}

          {/* MODE 3: All 3 Vertical Docks */}
          {stageMode === "all-vertical" && (
            <div className="flex flex-col gap-5">
              <div className="flex flex-wrap items-center justify-between gap-3 px-1">
                <span className="text-sm font-semibold text-white">
                  A / B / C / D / E 竖版侧边栏同屏对比（点左侧 Logo 弹出 7 项表头，悬停再弹单项列表）
                </span>
                <div className="flex items-center gap-2">
                  <div className="flex items-center rounded-xl border border-white/[0.09] bg-[#151820] p-1 text-xs">
                    <button
                      type="button"
                      onClick={() => setDockSide("left")}
                      className={`flex h-7 items-center gap-1 rounded-lg px-2.5 transition-colors ${
                        dockSide === "left"
                          ? "bg-white/[0.14] font-medium text-white"
                          : "text-[#8E96A5] hover:text-white"
                      }`}
                    >
                      <PanelLeft className="size-3.5" />
                      <span>贴左</span>
                    </button>
                    <button
                      type="button"
                      onClick={() => setDockSide("right")}
                      className={`flex h-7 items-center gap-1 rounded-lg px-2.5 transition-colors ${
                        dockSide === "right"
                          ? "bg-white/[0.14] font-medium text-white"
                          : "text-[#8E96A5] hover:text-white"
                      }`}
                    >
                      <PanelRight className="size-3.5" />
                      <span>贴右</span>
                    </button>
                  </div>

                  <div className="flex items-center rounded-xl border border-white/[0.09] bg-[#151820] p-1 text-xs">
                    <button
                      type="button"
                      onClick={() => setThemePreference("light")}
                      className={`flex h-7 items-center gap-1.5 rounded-lg px-2.5 transition-colors ${
                        themePreference === "light"
                          ? "bg-white/[0.14] font-medium text-white"
                          : "text-[#8E96A5] hover:text-white"
                      }`}
                    >
                      <Sun className="size-3.5 text-amber-300" />
                      <span>浅色</span>
                    </button>
                    <button
                      type="button"
                      onClick={() => setThemePreference("dark")}
                      className={`flex h-7 items-center gap-1.5 rounded-lg px-2.5 transition-colors ${
                        themePreference === "dark"
                          ? "bg-white/[0.14] font-medium text-white"
                          : "text-[#8E96A5] hover:text-white"
                      }`}
                    >
                      <Moon className="size-3.5 text-sky-300" />
                      <span>暗色</span>
                    </button>
                    <button
                      type="button"
                      onClick={() => setThemePreference("system")}
                      className={`flex h-7 items-center gap-1.5 rounded-lg px-2.5 transition-colors ${
                        themePreference === "system"
                          ? "bg-white/[0.14] font-medium text-white"
                          : "text-[#8E96A5] hover:text-white"
                      }`}
                    >
                      <Monitor className="size-3.5 text-emerald-300" />
                      <span>跟随系统</span>
                    </button>
                  </div>
                </div>
              </div>

              <div className="grid grid-cols-1 gap-6 lg:grid-cols-3">
                {SCHEMES.map((s) => (
                  <section key={s.id} className="flex flex-col gap-2.5">
                    <div className="flex items-baseline justify-between px-1">
                      <h2 className="text-sm font-semibold text-white">
                        {s.code}：{s.name}
                      </h2>
                      <button
                        type="button"
                        onClick={() => {
                          setActiveScheme(s.id);
                          setStageMode("single-pair");
                        }}
                        className="text-xs text-[#93C5FD] transition-colors hover:text-white"
                      >
                        明暗细看
                      </button>
                    </div>

                    <RichDesktopBackdrop
                      polarity={effectivePolarity}
                      vividGlassTest={s.id === "liquid"}
                      scheme={s.id}
                      className="p-3.5"
                    >
                      <SchemeVerticalDock
                        scheme={s.id}
                        polarity={effectivePolarity}
                        themePreference={themePreference}
                        selection={selection}
                        picks={picks}
                        pinned={pinned}
                        dockSide={dockSide}
                        defaultPanelOpen={false}
                        onSelectionChange={setSelection}
                        onSchemeChange={setActiveScheme}
                        onPolarityChange={setThemePreference}
                        onThemePreferenceChange={setThemePreference}
                        onAddPick={addOnePick}
                        onRemovePick={removePick}
                        onClearPicks={clearPicks}
                        onTogglePin={() => setPinned((v) => !v)}
                        onSwitchOrientation={() => {
                          setActiveScheme(s.id);
                          setStageMode("single-pair");
                        }}
                        onClearThread={clearThread}
                        verticalHeightClass="h-[540px]"
                      />
                    </RichDesktopBackdrop>
                  </section>
                ))}
              </div>
            </div>
          )}
        </main>
      </div>
    </HarnessRuntime>
  );
}

export default App;
