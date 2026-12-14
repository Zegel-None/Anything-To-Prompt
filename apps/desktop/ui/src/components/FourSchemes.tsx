import { QuickSessionPicker } from "./QuickSessionPicker";
import { QuickContext } from "../useQuickSessions";
import { useContext, useCallback, useEffect, useRef, useState, type FC } from "react";
import {
  ActionBarPrimitive,
  AuiIf,
  ComposerPrimitive,
  MessagePrimitive,
  ThreadPrimitive,
  useAui,
  useAuiState,
} from "@assistant-ui/react";
import { MarkdownTextPrimitive } from "@assistant-ui/react-markdown";
import remarkGfm from "remark-gfm";
import {
  ArrowDown,
  ArrowUp,
  Check,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  ChevronUp,
  Copy,
  Crosshair,
  EyeOff,
  MessageSquareText,
  Pin,
  RotateCcw,
  Square,
  X,
} from "lucide-react";
import {
  resolveSelectionLabels,
  type CommandSelection,
  type CompanyHarnessId,
  type DockSide,
  type HarnessMatrixDef,
  type SchemeId,
  type ThemePolarity,
  type ThemePreference,
} from "../commandMatrix";
import type { DockEdge } from "../motionConfig";
import type { PickAttachment } from "../harnesses";
import type {
  HarnessAvailabilityDto,
  SearchHitDto,
  WebCodexBridgeStatusDto,
} from "../tauriBridge";
import { getBrandTokens } from "../brandThemes";
import { CompanyLogo } from "./CompanyLogos";
import { PickPillStrip } from "./PickPillStrip";
import {
  InlineCapsuleComposer,
  type InlineCapsuleComposerHandle,
} from "./InlineCapsuleComposer";
import type { InlineSubmissionPayload } from "../inlineComposerModel";
import { QuickSearchPanel } from "./QuickSearchPanel";
import { SixColumnPanel } from "./SixColumnPanel";
import { useInlineQuickSearch } from "../useInlineQuickSearch";

export interface SchemeComponentProps {
  scheme: SchemeId;
  polarity: ThemePolarity;
  themePreference?: ThemePreference;
  selection: CommandSelection;
  catalogOverride?: Partial<Record<CompanyHarnessId, HarnessMatrixDef>>;
  availability?: Partial<Record<CompanyHarnessId, HarnessAvailabilityDto>>;
  syncStatusText?: string;
  syncing?: boolean;
  codexBridgeActive?: boolean;
  codexBridgeConfigured?: boolean;
  onCodexBridgeToggle?: (next: boolean) => void;
  antigravityBridgeActive?: boolean;
  antigravityBridgeConfigured?: boolean;
  onAntigravityBridgeToggle?: (next: boolean) => void;
  webcodexBridgeStatus?: WebCodexBridgeStatusDto | null;
  webcodexRestarting?: boolean;
  onWebCodexRestart?: () => void;
  onRefreshCatalog?: () => void;
  onAddWorkspace?: () => void;
  onCreateSession?: () => void;
  editingSessionId?: string | null;
  editingSessionDraft?: string;
  onEditingSessionDraftChange?: (value: string) => void;
  onCommitSessionName?: (title: string) => void;
  onCancelRenameSession?: () => void;
  onStartRenameSession?: (sessionId: string, currentLabel: string) => void;
  onDisposeSession?: (sessionId: string, action: "archive" | "delete") => void;
  picks: PickAttachment[];
  pinned: boolean;
  defaultPanelOpen?: boolean;
  /** Optional controlled menu panel state (#12) */
  panelOpen?: boolean;
  onPanelOpenChange?: (open: boolean) => void;
  /** Optional controlled Listary quick-search panel state */
  searchOpen?: boolean;
  onSearchOpenChange?: (open: boolean) => void;
  /** Called when user cites a quick-search result into composer picks */
  onQuickSearchCite?: (
    hit: SearchHitDto,
    opts: { keepOpen: boolean },
  ) => void | Promise<void>;
  /** Optional quick-search notification feedback */
  onQuickSearchNotify?: (message: string) => void;
  /** Persistent "Hide bar during pick" mode toggle (#5, #13b) */
  hideBarDuringPick?: boolean;
  onToggleHideBarDuringPick?: () => void;
  /** Opt-in self-pick guard toggle (default false so full-stage bar never steals attribution) */
  allowSelfPick?: boolean;
  onAllowSelfPickChange?: (next: boolean) => void;
  /** Liquid Glass low-spec fallback toggle (#6b) */
  liquidGlassLowSpec?: boolean;
  onLiquidGlassLowSpecChange?: (next: boolean) => void;
  /** True while a native OS folder/file dialog is open so menu stays open (#9) */
  nativePickerOpen?: boolean;
  dockSide?: DockSide;
  dockEdge?: DockEdge;
  onDockEdgeChange?: (next: DockEdge) => void;
  onResetCenter?: () => void;
  /** Direction for Horizontal 7-col panel: "down" (default) or "up" (when bottom-docked above taskbar) */
  panelDirection?: "down" | "up";
  /** Horizontal alignment for 7-col panel so docked horizontal bars never clip */
  panelAlign?: "center" | "left" | "right";
  onSelectionChange: (next: CommandSelection) => void;
  onSchemeChange?: (next: SchemeId) => void;
  onPolarityChange?: (next: ThemePolarity) => void;
  onThemePreferenceChange?: (next: ThemePreference) => void;
  onAddPick?: () => void;
  onRemovePick: (id: string) => void;
  onClearPicks: () => void;
  onReorderPicks?: (orderedPickIds: string[]) => void;
  onSendInline?: (payload: InlineSubmissionPayload) => void | Promise<boolean>;
  onTogglePin: () => void;
  onSwitchOrientation?: () => void;
  onClearThread?: () => void;
  onDismiss?: () => void;
  onInteractChange?: (interacting: boolean) => void;
  /** Unread incoming message count (horizontal badge + new-message peek banner) */
  unreadCount?: number;
  /** Plain-text snippet of latest assistant reply for horizontal new-message peek */
  latestAssistantText?: string;
  /** Callback to clear unread badge when user opens horizontal message drawer */
  onMarkRead?: () => void;
  verticalHeightClass?: string;
  /** Live resizable height in px for Vertical Dock (#3) */
  verticalHeightPx?: number;
}

const DarkMarkdown: FC = () => (
  <MarkdownTextPrimitive remarkPlugins={[remarkGfm]} className="aui-md aui-md-dark" />
);

const LightMarkdown: FC = () => (
  <MarkdownTextPrimitive remarkPlugins={[remarkGfm]} className="aui-md aui-md-light" />
);

/* ============================================================================
   HORIZONTAL FLOATING BARS — A (Daylight) / B (Heavy Frosted Liquid Glass) / C (Linear)
   Left AI Company Logo opens horizontal 6-Column Cascading Panel
   ============================================================================ */

export const SchemeHorizontalBar: FC<SchemeComponentProps> = ({
  scheme,
  polarity,
  themePreference,
  selection,
  catalogOverride,
  availability,
  syncStatusText,
  syncing,
  codexBridgeActive,
  codexBridgeConfigured,
  onCodexBridgeToggle,
  antigravityBridgeActive,
  antigravityBridgeConfigured,
  onAntigravityBridgeToggle,
  webcodexBridgeStatus,
  webcodexRestarting,
  onWebCodexRestart,
  onRefreshCatalog,
  onAddWorkspace,
  onCreateSession,
  editingSessionId,
  editingSessionDraft,
  onEditingSessionDraftChange,
  onCommitSessionName,
  onCancelRenameSession,
  onStartRenameSession,
  onDisposeSession,
  picks,
  pinned,
  defaultPanelOpen = false,
  panelOpen: controlledPanelOpen,
  onPanelOpenChange,
  onSearchOpenChange,
  onQuickSearchCite,
  onQuickSearchNotify,
  hideBarDuringPick = false,
  onToggleHideBarDuringPick,
  allowSelfPick = false,
  onAllowSelfPickChange,
  liquidGlassLowSpec = false,
  onLiquidGlassLowSpecChange,
  nativePickerOpen = false,
  dockEdge,
  onDockEdgeChange,
  onResetCenter,
  panelDirection = "down",
  panelAlign = "center",
  onSelectionChange,
  onSchemeChange,
  onPolarityChange,
  onThemePreferenceChange,
  onAddPick,
  onRemovePick,
  onClearPicks,
  onReorderPicks,
  onSendInline,
  onTogglePin,
  onClearThread,
  onInteractChange,
  unreadCount = 0,
  latestAssistantText = "",
  onMarkRead,
}) => {
  const [internalPanelOpen, setInternalPanelOpen] = useState(defaultPanelOpen);
  const isControlledPanel = controlledPanelOpen !== undefined;
  const panelOpen = isControlledPanel ? controlledPanelOpen : internalPanelOpen;
  const panelOpenRef = useRef(panelOpen);
  panelOpenRef.current = panelOpen;

  const setPanelOpen = useCallback(
    (next: boolean | ((prev: boolean) => boolean)) => {
      const resolved =
        typeof next === "function" ? next(panelOpenRef.current) : next;
      if (!isControlledPanel) {
        setInternalPanelOpen(resolved);
      }
      onPanelOpenChange?.(resolved);
    },
    [isControlledPanel, onPanelOpenChange],
  );

  const [drawerOpen, setDrawerOpen] = useState(false);
  const [peekDismissed, setPeekDismissed] = useState(false);
  const [focused, setFocused] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);
  const quickOpen = useContext(QuickContext)?.open ?? false;
  const inlineComposerRef = useRef<InlineCapsuleComposerHandle>(null);
  const aui = useAui();
  const composerText = useAuiState((s) => s.composer.text ?? "");
  const canSend = composerText.trim().length > 0 || picks.length > 0;
  const handleInlineSubmit = useCallback(
    (payload: InlineSubmissionPayload) => {
      if (onSendInline) {
        return onSendInline(payload);
      }
      const fallbackText = payload.agentText || payload.displayText;
      if (!fallbackText) return;
      try {
        aui.composer.setText(fallbackText);
        aui.composer.send();
      } catch {
        // ignore when standalone preview runtime is unmounted
      }
    },
    [aui, onSendInline],
  );
  const prevUnreadRef = useRef(unreadCount);

  const inlineSearch = useInlineQuickSearch({
    suppressed: quickOpen || panelOpen || drawerOpen,
    onVisibleChange: onSearchOpenChange,
    onCite: onQuickSearchCite,
    onNotify: onQuickSearchNotify,
  });

  useEffect(() => {
    if (!isControlledPanel) {
      setInternalPanelOpen(defaultPanelOpen);
    }
    if (defaultPanelOpen) {
      setDrawerOpen(false);
    }
  }, [defaultPanelOpen, isControlledPanel]);

  useEffect(() => {
    if (inlineSearch.visible) {
      setDrawerOpen(false);
    }
  }, [inlineSearch.visible]);

  useEffect(() => {
    if (unreadCount > prevUnreadRef.current) {
      setPeekDismissed(false);
    }
    prevUnreadRef.current = unreadCount;
  }, [unreadCount]);

  useEffect(() => {
    onInteractChange?.(quickOpen || panelOpen || drawerOpen || inlineSearch.visible || focused);
  }, [quickOpen, panelOpen, drawerOpen, inlineSearch.visible, focused, onInteractChange]);

  const inlineSearchVisible = inlineSearch.visible;
  const inlineSearchDismiss = inlineSearch.dismiss;
  useEffect(() => {
    if (!panelOpen && !drawerOpen && !inlineSearchVisible) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        setPanelOpen(false);
        setDrawerOpen(false);
        inlineSearchDismiss();
      }
    };
    const onDown = (e: MouseEvent) => {
      if (nativePickerOpen) return;
      if (rootRef.current && !rootRef.current.contains(e.target as Node)) {
        setPanelOpen(false);
        inlineSearchDismiss();
      }
    };
    window.addEventListener("keydown", onKey);
    window.addEventListener("mousedown", onDown);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("mousedown", onDown);
    };
  }, [panelOpen, drawerOpen, inlineSearchVisible, inlineSearchDismiss, nativePickerOpen, setPanelOpen]);

  const toggleMenuPanel = () => {
    setPanelOpen((prev) => {
      const next = !prev;
      if (next) {
        setDrawerOpen(false);
      }
      return next;
    });
  };

  const toggleMessageDrawer = () => {
    setDrawerOpen((prev) => {
      const next = !prev;
      if (next) {
        setPanelOpen(false);
        onMarkRead?.();
      }
      return next;
    });
  };

  const isLight = polarity === "light";
  const { h, ws, sess, model, effort, perm } = resolveSelectionLabels(
    selection,
    catalogOverride,
  );
  const tokens = getBrandTokens(selection.harness, scheme, polarity);

  const shellCls =
    scheme === "liquid"
      ? isLight
        ? "liquid-glass-light rounded-[26px] px-3.5 py-3 text-[#0F172A]"
        : "liquid-glass-dark rounded-[26px] px-3.5 py-3 text-[#F8FAFC]"
      : scheme === "terminal"
        ? isLight
          ? "terminal-shell-light rounded-[4px] px-3 py-2"
          : "terminal-shell-dark rounded-[4px] px-3 py-2"
        : scheme === "neumorphism"
          ? isLight
            ? "neumorph-shell-light rounded-[26px] px-4 py-3"
            : "neumorph-shell-dark rounded-[26px] px-4 py-3"
          : scheme === "linear"
            ? isLight
              ? "rounded-xl border px-3 py-2 text-[#111827] shadow-[0_18px_44px_-12px_rgba(15,23,42,0.16)]"
              : "rounded-xl border px-3 py-2 text-[#F3F4F6] shadow-[0_24px_56px_rgba(0,0,0,0.85)]"
            : isLight
              ? "rounded-[28px] border px-3.5 py-2.5 text-[#1F1F1F] shadow-[0_22px_48px_-14px_rgba(15,23,42,0.16)]"
              : "rounded-[28px] border px-3.5 py-2.5 text-[#EEF1F6] shadow-[0_24px_56px_-14px_rgba(0,0,0,0.72)]";

  const logoBtnCls =
    scheme === "liquid"
      ? isLight
        ? "liquid-glass-pill-light rounded-2xl text-[#0F172A]"
        : "liquid-glass-pill-dark rounded-2xl text-white"
      : scheme === "terminal"
        ? "rounded-[3px] border hover:brightness-110"
        : scheme === "neumorphism"
          ? isLight
            ? "neumorph-pill-light rounded-2xl"
            : "neumorph-pill-dark rounded-2xl"
          : scheme === "linear"
            ? isLight
              ? "rounded-lg border text-[#0F172A] hover:brightness-95"
              : "rounded-lg border text-white hover:brightness-115"
            : isLight
              ? "rounded-2xl border text-[#1F1F1F] hover:brightness-95"
              : "rounded-2xl border text-white hover:brightness-115";

  const sendRadiusCls =
    scheme === "terminal"
      ? "rounded-[3px]"
      : scheme === "linear"
        ? "rounded-lg"
        : "rounded-full";

  const iconBtnRadiusCls =
    scheme === "terminal" ? "rounded-[3px]" : "rounded-full";

  const quietIconBtn =
    scheme === "liquid"
      ? isLight
        ? "text-[#1E293B]/85 hover:bg-white/60 hover:text-[#0F172A]"
        : "text-white/80 hover:bg-white/15 hover:text-white"
      : scheme === "terminal"
        ? isLight
          ? "text-[#475569] hover:bg-[#DCFCE7] hover:text-[#15803D]"
          : "text-[#6272A4] hover:bg-[#4AF626]/14 hover:text-[#4AF626]"
        : scheme === "neumorphism"
          ? isLight
            ? "neumorph-pill-light text-[#4A5568] hover:text-[#6D5DFC]"
            : "neumorph-pill-dark text-[#94A3B8] hover:text-[#8B7FFF]"
          : isLight
            ? "text-[#64748B] hover:bg-black/[0.06] hover:text-[#0F172A]"
            : "text-[#8C95A6] hover:bg-white/[0.09] hover:text-white";

  const shellInlineStyle = {
    ...tokens.shellStyle,
    ...(focused || panelOpen ? tokens.shellFocusedStyle : {}),
  };

  return (
    <div
      ref={rootRef}
      data-harness={selection.harness}
      className="relative flex w-full flex-col items-center"
    >
      <div
        style={shellInlineStyle}
        className={`relative w-full overflow-hidden transition-[box-shadow,border-color,opacity] ${shellCls}`}
      >
        {/* Scheme C (Linear) / D (Terminal): Crisp 2px top indicator; Scheme E (Neumorphism): zero hairline */}
        {scheme !== "neumorphism" && (
          <div
            aria-hidden="true"
            style={tokens.topStripStyle}
            className={`pointer-events-none absolute top-0 right-0 left-0 ${
              scheme === "linear" || scheme === "terminal"
                ? "h-[2px] opacity-95"
                : selection.harness === "antigravity"
                  ? "h-[2px] opacity-75"
                  : "h-[1.5px] opacity-55"
            }`}
          />
        )}

        <ComposerPrimitive.Root
          onFocus={() => setFocused(true)}
          onBlur={() => setFocused(false)}
          className="flex w-full flex-col gap-2"
        >
          <div className="flex min-h-[38px] items-center gap-2.5">
            <button
              type="button"
              onClick={toggleMenuPanel}
              style={panelOpen ? tokens.logoOpenStyle : tokens.logoIdleStyle}
              title={`${h.name} · ${model.label} · ${effort.label} · ${perm.label}（点击展开 7 列设置与换肤）`}
              className={`flex h-9 shrink-0 items-center gap-1 px-2.5 transition-all ${logoBtnCls}`}
            >
              <CompanyLogo id={selection.harness} className="size-4.5 shrink-0" />
              <ChevronDown
                style={panelOpen ? { color: tokens.accentColor } : undefined}
                className={`size-3 opacity-70 transition-transform ${
                  panelOpen ? "rotate-180 opacity-100" : ""
                }`}
              />
            </button>
            <QuickSessionPicker editor={inlineComposerRef} canSend={canSend}
              prepare={()=>{setPanelOpen(false);setDrawerOpen(false);inlineSearch.dismiss();}}
              showAll={()=>setPanelOpen(true)}/>

            <div
              className={`flex min-w-0 flex-1 items-center gap-1.5 ${
                scheme === "neumorphism"
                  ? isLight
                    ? "neumorph-inset-light rounded-2xl px-3.5 py-1.5"
                    : "neumorph-inset-dark rounded-2xl px-3.5 py-1.5"
                  : ""
              }`}
            >
              {scheme === "terminal" && (
                <span
                  aria-hidden="true"
                  className={`shrink-0 select-none text-[13px] font-bold ${
                    isLight ? "text-[#15803D]" : "text-[#4AF626]"
                  }`}
                >
                  $
                </span>
              )}
              <InlineCapsuleComposer
                ref={inlineComposerRef}
                picks={picks}
                scheme={scheme}
                polarity={polarity}
                placeholder={
                  scheme === "terminal" ? `atp --${selection.harness} "${h.placeholder}"` : h.placeholder
                }
                onFocus={() => {
                  if (panelOpenRef.current) setPanelOpen(false);
                }}
                onKeyDown={inlineSearch.onComposerKeyDown}
                onCompositionStart={inlineSearch.onComposerCompositionStart}
                onCompositionEnd={inlineSearch.onComposerCompositionEnd}
                onRemovePick={onRemovePick}
                onClearPicks={onClearPicks}
                onReorderPicks={onReorderPicks}
                onSubmitPayload={handleInlineSubmit}
                className={`${
                  isLight ? "atp-scroll-light" : "atp-scroll-dark"
                } ${
                  scheme === "liquid"
                    ? isLight
                      ? "text-[#0F172A]"
                      : "text-white"
                    : scheme === "terminal"
                      ? isLight
                        ? "text-[#0F172A]"
                        : "text-[#E6EDF3]"
                      : scheme === "neumorphism"
                        ? isLight
                          ? "text-[#2D3748]"
                          : "text-[#E2E8F0]"
                        : isLight
                          ? "text-[#111827]"
                          : "text-[#F3F4F6]"
                }`}
              />
            </div>

            <div className="flex shrink-0 items-center gap-1.5">
              {onToggleHideBarDuringPick ? (
                <button
                  type="button"
                  data-testid="pick-hide-toggle"
                  onClick={onToggleHideBarDuringPick}
                  style={hideBarDuringPick ? tokens.pinnedStyle : undefined}
                  aria-pressed={hideBarDuringPick}
                  aria-label={
                    hideBarDuringPick
                      ? "选择模式下隐藏窗口：已开启"
                      : "选择模式下隐藏窗口：已关闭"
                  }
                  title={
                    hideBarDuringPick
                      ? "选择模式下隐藏窗口（已开启：长按 Ctrl 拾取时隐藏悬浮条，松开恢复）"
                      : "选择模式下隐藏窗口（已关闭：长按 Ctrl 拾取时保持悬浮条可见，可直接拾取条内界面）"
                  }
                  className={`flex size-8 items-center justify-center transition-colors ${iconBtnRadiusCls} ${
                    hideBarDuringPick ? "" : quietIconBtn
                  }`}
                >
                  {hideBarDuringPick ? (
                    <EyeOff className="size-4" />
                  ) : (
                    <Crosshair className="size-4" />
                  )}
                </button>
              ) : (
                onAddPick && (
                  <button
                    type="button"
                    onClick={onAddPick}
                    title="按住 Ctrl 拾取屏幕元素"
                    className={`flex size-8 items-center justify-center transition-colors ${iconBtnRadiusCls} ${quietIconBtn}`}
                  >
                    <Crosshair className="size-4" />
                  </button>
                )
              )}

              {/* Message History & Unread Notification Drawer Toggle */}
              <button
                type="button"
                onClick={toggleMessageDrawer}
                style={
                  drawerOpen
                    ? tokens.pinnedStyle
                    : unreadCount > 0
                      ? {
                          color: tokens.accentColor,
                          backgroundColor: isLight
                            ? "rgba(0,0,0,0.04)"
                            : "rgba(255,255,255,0.08)",
                        }
                      : undefined
                }
                title={
                  unreadCount > 0
                    ? `${unreadCount} 条新回复，点击展开详细消息记录`
                    : drawerOpen
                      ? "收起详细消息记录"
                      : "展开详细消息记录"
                }
                aria-label={drawerOpen ? "收起详细消息记录" : "展开详细消息记录"}
                className={`relative flex size-8 items-center justify-center transition-colors ${iconBtnRadiusCls} ${
                  drawerOpen ? "" : quietIconBtn
                }`}
              >
                <MessageSquareText className="size-4" />
                {unreadCount > 0 && (
                  <span className="pointer-events-none absolute -top-0.5 -right-0.5 flex size-4 items-center justify-center">
                    <span
                      style={{ backgroundColor: tokens.accentColor }}
                      className="absolute inline-flex h-full w-full animate-ping rounded-full opacity-55"
                    />
                    <span
                      style={{ backgroundColor: tokens.accentColor }}
                      className="relative inline-flex h-3.5 min-w-3.5 items-center justify-center rounded-full px-1 text-[9px] font-bold text-white shadow-xs"
                    >
                      {unreadCount}
                    </span>
                  </span>
                )}
              </button>

              <button
                type="button"
                onClick={onTogglePin}
                style={pinned ? tokens.pinnedStyle : undefined}
                title={
                  pinned
                    ? "已固定置顶（点击外部与单击 Ctrl 均不隐藏）"
                    : "固定置顶（保持常驻不隐藏）"
                }
                aria-label={pinned ? "已固定" : "固定"}
                aria-pressed={pinned}
                className={`flex size-8 items-center justify-center transition-colors ${iconBtnRadiusCls} ${
                  pinned ? "" : quietIconBtn
                }`}
              >
                <Pin className={pinned ? "size-3.5 fill-current" : "size-3.5"} />
              </button>

              <AuiIf condition={(s) => s.thread.isRunning}>
                <ComposerPrimitive.Cancel
                  aria-label="停止"
                  style={tokens.sendBtnStyle}
                  className={`flex size-8 items-center justify-center transition-all hover:brightness-110 ${sendRadiusCls}`}
                >
                  <Square className="size-3 fill-current drop-shadow-[0_1px_1px_rgba(0,0,0,0.28)]" />
                </ComposerPrimitive.Cancel>
              </AuiIf>
              <AuiIf condition={(s) => !s.thread.isRunning}>
                <button
                  type="button"
                  disabled={!canSend}
                  onClick={() => inlineComposerRef.current?.submit()}
                  aria-label="发送"
                  style={tokens.sendBtnStyle}
                  className={`flex size-8 items-center justify-center transition-all hover:brightness-110 disabled:opacity-40 ${sendRadiusCls}`}
                >
                  <ArrowUp className="size-4 drop-shadow-[0_1px_1px_rgba(0,0,0,0.28)]" />
                </button>
              </AuiIf>
            </div>
          </div>
        </ComposerPrimitive.Root>
      </div>

      {/* New Message Peek Banner (appears gently when unread reply arrives & drawer is collapsed) */}
      {unreadCount > 0 && !drawerOpen && !panelOpen && !inlineSearch.visible && !peekDismissed && (
        <div
          className={`absolute z-45 w-full ${
            panelDirection === "up" ? "bottom-full mb-2" : "top-full mt-2"
          }`}
        >
          <div
            data-atp-hit="popup"
            role="status"
            style={scheme === "liquid" ? undefined : tokens.shellStyle}
            className={`animate-panel flex w-full items-center gap-2.5 px-3 py-2 text-xs ${
              scheme === "liquid"
                ? isLight
                  ? "liquid-panel-light rounded-2xl text-[#0F172A]"
                  : "liquid-panel-dark rounded-2xl text-[#F1F5F9]"
                : scheme === "terminal"
                  ? isLight
                    ? "terminal-panel-light rounded-[4px]"
                    : "terminal-panel-dark rounded-[4px]"
                  : scheme === "neumorphism"
                    ? isLight
                      ? "neumorph-panel-light rounded-2xl"
                      : "neumorph-panel-dark rounded-2xl"
                    : scheme === "linear"
                      ? isLight
                        ? "rounded-xl border border-[#CDD3DE] bg-white text-[#0F172A] shadow-lg"
                        : "rounded-xl border border-[#2A2F3B] bg-[#0D0F14] text-[#F3F4F6] shadow-xl"
                      : isLight
                        ? "rounded-2xl border border-[#DDE4F0] bg-white text-[#1F1F1F] shadow-lg"
                        : "rounded-2xl border border-white/12 bg-[#1D2027] text-[#EEF1F6] shadow-xl"
            }`}
          >
            <span
              style={{ backgroundColor: tokens.accentColor }}
              className="size-2 shrink-0 animate-pulse rounded-full"
            />
            <CompanyLogo id={selection.harness} className="size-3.5 shrink-0" />
            <span
              style={tokens.softBadgeStyle}
              className="shrink-0 rounded-full px-1.5 py-0.5 text-[10px] font-semibold"
            >
              新回复 {unreadCount > 1 ? `×${unreadCount}` : ""}
            </span>
            <button
              type="button"
              onClick={toggleMessageDrawer}
              className="min-w-0 flex-1 truncate text-left opacity-90 hover:opacity-100"
            >
              {latestAssistantText || "AI 已完成本轮回复，点击展开查看详细 Markdown 内容…"}
            </button>
            <button
              type="button"
              onClick={toggleMessageDrawer}
              style={{ color: tokens.accentColor }}
              className="shrink-0 font-semibold whitespace-nowrap hover:underline"
            >
              展开详情
            </button>
            <button
              type="button"
              onClick={() => setPeekDismissed(true)}
              aria-label="关闭提示"
              className="flex size-5 shrink-0 items-center justify-center rounded-md opacity-55 transition-opacity hover:opacity-100"
            >
              <X className="size-3" />
            </button>
          </div>
        </div>
      )}

      {/* Horizontal Detailed Message Drawer (Markdown + GFM history attached to Horizontal Bar) */}
      {drawerOpen && (
        <div
          className={`absolute z-50 w-full ${
            panelDirection === "up" ? "bottom-full mb-2.5" : "top-full mt-2.5"
          }`}
        >
          <div
            data-atp-hit="popup"
            role="dialog"
            aria-label="横版详细消息记录抽屉"
            style={scheme === "liquid" ? undefined : tokens.shellStyle}
            className={`animate-panel flex w-full flex-col overflow-hidden ${
              scheme === "liquid"
                ? isLight
                  ? "liquid-panel-light rounded-[22px] text-[#0F172A]"
                  : "liquid-panel-dark rounded-[22px] text-[#F8FAFC]"
                : scheme === "terminal"
                  ? isLight
                    ? "terminal-panel-light rounded-[4px]"
                    : "terminal-panel-dark rounded-[4px]"
                  : scheme === "neumorphism"
                    ? isLight
                      ? "neumorph-panel-light rounded-[22px]"
                      : "neumorph-panel-dark rounded-[22px]"
                    : scheme === "linear"
                      ? isLight
                        ? "rounded-xl border border-[#CDD3DE] bg-[#FAFBFD] text-[#111827] shadow-[0_22px_54px_-12px_rgba(15,23,42,0.20)]"
                        : "rounded-xl border border-[#2A2F3B] bg-[#0D0F14] text-[#F3F4F6] shadow-[0_26px_64px_rgba(0,0,0,0.88)]"
                      : isLight
                        ? "rounded-[22px] border border-[#DDE4F0] bg-white text-[#1F1F1F] shadow-[0_22px_54px_-14px_rgba(15,23,42,0.20)]"
                        : "rounded-[22px] border border-white/10 bg-[#1D2027] text-[#EEF1F6] shadow-[0_26px_64px_-12px_rgba(0,0,0,0.82)]"
            }`}
          >
          {scheme !== "neumorphism" && (
            <div className="h-[2.5px] w-full shrink-0" style={tokens.topStripStyle} />
          )}
          <div
            className={`flex h-9 shrink-0 items-center justify-between gap-2 px-3 ${
              scheme === "neumorphism"
                ? ""
                : isLight
                  ? "border-b border-black/[0.07]"
                  : "border-b border-white/[0.08]"
            }`}
          >
            <div className="flex min-w-0 items-center gap-2 text-xs">
              <CompanyLogo id={selection.harness} className="size-3.5 shrink-0" />
              <span className="font-semibold">{h.name}</span>
              <span className="opacity-35">/</span>
              <span className="truncate opacity-75">
                {ws.label} · {sess.label}
              </span>
            </div>
            <div className="flex shrink-0 items-center gap-1">
              {onClearThread && (
                <button
                  type="button"
                  onClick={onClearThread}
                  title="新建对话"
                  className={`flex size-6 items-center justify-center rounded-md transition-colors ${
                    isLight
                      ? "text-[#475569] hover:bg-black/[0.06]"
                      : "text-[#94A3B8] hover:bg-white/[0.10] hover:text-white"
                  }`}
                >
                  <RotateCcw className="size-3.5" />
                </button>
              )}
              <button
                type="button"
                onClick={() => setDrawerOpen(false)}
                className={`flex h-6 items-center gap-0.5 rounded-md px-1.5 text-[11px] font-medium whitespace-nowrap transition-colors ${
                  isLight
                    ? "text-[#475569] hover:bg-black/[0.06] hover:text-[#0F172A]"
                    : "text-[#94A3B8] hover:bg-white/[0.10] hover:text-white"
                }`}
              >
                {panelDirection === "up" ? (
                  <ChevronDown className="size-3.5" />
                ) : (
                  <ChevronUp className="size-3.5" />
                )}
                <span>收起</span>
              </button>
            </div>
          </div>

          <ThreadPrimitive.Root className="relative flex h-[300px] flex-col">
            <ThreadPrimitive.Viewport
              className={`relative flex flex-1 flex-col overflow-y-auto px-4 pt-3.5 pb-4 ${
                isLight ? "atp-scroll-light" : "atp-scroll-dark"
              }`}
            >
              <AuiIf condition={(s) => s.thread.isEmpty}>
                <div className="my-auto flex flex-col items-center gap-1.5 text-center opacity-70">
                  <CompanyLogo id={selection.harness} className="size-5" />
                  <p className="text-xs font-medium">暂无对话记录</p>
                  <p className="text-[11px]">
                    在下方输入指令开始对话
                  </p>
                </div>
              </AuiIf>
              <AuiIf condition={(s) => !s.thread.isEmpty}>
                <div className="flex flex-col gap-3.5">
                  <ThreadPrimitive.Messages>
                    {({ message }) =>
                      message.role === "user" ? (
                        <VerticalUserMsg
                          scheme={scheme}
                          polarity={polarity}
                          harnessId={selection.harness}
                        />
                      ) : (
                        <VerticalAssistantMsg
                          scheme={scheme}
                          polarity={polarity}
                          harnessId={selection.harness}
                        />
                      )
                    }
                  </ThreadPrimitive.Messages>
                </div>
              </AuiIf>
            </ThreadPrimitive.Viewport>
          </ThreadPrimitive.Root>
          </div>
        </div>
      )}

      {/* Listary-style Always-On Inline Quick Search Popover (auto-shows on hit, auto-hides at 0 hits) */}
      {inlineSearch.visible && (
        <div
          className={`absolute z-50 w-[min(680px,96vw)] ${
            panelDirection === "up" ? "bottom-full mb-2.5" : "top-full mt-2.5"
          } ${
            panelAlign === "left"
              ? "left-0"
              : panelAlign === "right"
                ? "right-0"
                : "left-1/2 -translate-x-1/2"
          }`}
        >
          <QuickSearchPanel
            inlineMode
            harness={selection.harness}
            scheme={scheme}
            polarity={polarity}
            externalQuery={inlineSearch.normalizedQuery ?? ""}
            externalKind={inlineSearch.kind}
            externalPage={inlineSearch.page}
            externalSelectedIndex={inlineSearch.selectedIndex}
            externalPageData={inlineSearch.pageData}
            externalIndexStatus={inlineSearch.indexStatus}
            onExternalSelectIndex={inlineSearch.setSelectedIndex}
            onExternalSelectKind={inlineSearch.handleSelectKind}
            onExternalGoPage={inlineSearch.handleGoPage}
            onExternalRefresh={inlineSearch.handleRefreshIndex}
            onExternalOpen={inlineSearch.handleOpenHit}
            onClose={inlineSearch.dismiss}
            onCite={inlineSearch.handleCite}
            onNotify={onQuickSearchNotify}
          />
        </div>
      )}

      {/* Horizontal 7-Column Panel Popover (flips upward when bottom-docked; aligns inward when left/right docked) */}
      {panelOpen && (
        <div
          className={`absolute z-50 w-[min(920px,96vw)] ${
            panelDirection === "up" ? "bottom-full mb-2.5" : "top-full mt-2.5"
          } ${
            panelAlign === "left"
              ? "left-0"
              : panelAlign === "right"
                ? "right-0"
                : "left-1/2 -translate-x-1/2"
          }`}
        >
          <SixColumnPanel
            scheme={scheme}
            polarity={polarity}
            themePreference={themePreference}
            selection={selection}
            catalogOverride={catalogOverride}
            availability={availability}
            syncStatusText={syncStatusText}
            syncing={syncing}
            codexBridgeActive={codexBridgeActive}
            codexBridgeConfigured={codexBridgeConfigured}
            onCodexBridgeToggle={onCodexBridgeToggle}
            antigravityBridgeActive={antigravityBridgeActive}
            antigravityBridgeConfigured={antigravityBridgeConfigured}
            onAntigravityBridgeToggle={onAntigravityBridgeToggle}
            webcodexBridgeStatus={webcodexBridgeStatus}
            webcodexRestarting={webcodexRestarting}
            onWebCodexRestart={onWebCodexRestart}
            onRefreshCatalog={onRefreshCatalog}
            onAddWorkspace={onAddWorkspace}
            onCreateSession={onCreateSession}
            editingSessionId={editingSessionId}
            editingSessionDraft={editingSessionDraft}
            onEditingSessionDraftChange={onEditingSessionDraftChange}
            onCommitSessionName={onCommitSessionName}
            onCancelRenameSession={onCancelRenameSession}
            onStartRenameSession={onStartRenameSession}
            onDisposeSession={onDisposeSession}
            dockEdge={dockEdge}
            onDockEdgeChange={onDockEdgeChange}
            onResetCenter={onResetCenter}
            onChange={onSelectionChange}
            onSchemeChange={onSchemeChange}
            onPolarityChange={onPolarityChange}
            onThemePreferenceChange={onThemePreferenceChange}
            allowSelfPick={allowSelfPick}
            onAllowSelfPickChange={onAllowSelfPickChange}
            liquidGlassLowSpec={liquidGlassLowSpec}
            onLiquidGlassLowSpecChange={onLiquidGlassLowSpecChange}
            onClose={() => setPanelOpen(false)}
            orientation="horizontal"
          />
        </div>
      )}
    </div>
  );
};

/* ============================================================================
   VERTICAL SIDE DOCKS — A / B / C
   Dock-side-aware Vertical 6-Section Panel:
   - dockSide="right" (snapped right) => vertical 6-section panel pops to the LEFT!
   - dockSide="left"  (snapped left)  => vertical 6-section panel pops to the RIGHT!
   ============================================================================ */

const VerticalUserMsg: FC<{
  scheme: SchemeId;
  polarity: ThemePolarity;
  harnessId: CommandSelection["harness"];
}> = ({ scheme, polarity, harnessId }) => {
  const isLight = polarity === "light";
  const tokens = getBrandTokens(harnessId, scheme, polarity);
  const attachments = useAuiState(
    (s) =>
      ((s.message.metadata?.custom as { attachments?: PickAttachment[] } | undefined)
        ?.attachments ?? []) as PickAttachment[],
  );

  if (scheme === "linear") {
    return (
      <MessagePrimitive.Root className="flex w-full flex-col gap-1.5">
        {attachments.length > 0 && (
          <PickPillStrip
            items={attachments}
            scheme={scheme}
            polarity={polarity}
            maxVisible={4}
            readonly
          />
        )}
        <div
          style={tokens.linearRailStyle}
          className={`px-3 py-2 text-[13px] leading-relaxed ${
            isLight
              ? "bg-[#F4F6FA] text-[#0F172A]"
              : "bg-[#13161E] text-[#F3F4F6]"
          }`}
        >
          <MessagePrimitive.Parts>
            {({ part }) =>
              part.type === "text" ? (
                isLight ? (
                  <LightMarkdown />
                ) : (
                  <DarkMarkdown />
                )
              ) : null
            }
          </MessagePrimitive.Parts>
        </div>
      </MessagePrimitive.Root>
    );
  }

  const bubbleCls =
    scheme === "liquid"
      ? "rounded-2xl border backdrop-blur-md"
      : scheme === "terminal"
        ? "rounded-[3px] border"
        : "rounded-2xl";

  return (
    <MessagePrimitive.Root className="flex w-full flex-col items-end gap-1.5">
      {attachments.length > 0 && (
        <div className="flex max-w-[94%] justify-end">
          <PickPillStrip
            items={attachments}
            scheme={scheme}
            polarity={polarity}
            maxVisible={4}
            readonly
          />
        </div>
      )}
      <div
        style={tokens.userBubbleStyle}
        className={`max-w-[88%] px-3.5 py-2.5 text-[13.5px] leading-relaxed ${bubbleCls}`}
      >
        <MessagePrimitive.Parts>
          {({ part }) =>
            part.type === "text" ? (
              isLight ? (
                <LightMarkdown />
              ) : (
                <DarkMarkdown />
              )
            ) : null
          }
        </MessagePrimitive.Parts>
      </div>
    </MessagePrimitive.Root>
  );
};

const VerticalAssistantMsg: FC<{
  scheme: SchemeId;
  polarity: ThemePolarity;
  harnessId: CommandSelection["harness"];
}> = ({ scheme, polarity, harnessId }) => {
  const isLight = polarity === "light";

  return (
    <MessagePrimitive.Root className="group/msg flex w-full items-start gap-2.5">
      <div
        className={`mt-0.5 flex size-6 shrink-0 items-center justify-center ${
          scheme === "liquid"
            ? isLight
              ? "liquid-glass-pill-light rounded-lg border"
              : "liquid-glass-pill-dark rounded-lg border"
            : scheme === "terminal"
              ? isLight
                ? "rounded-[3px] border border-[#15803D]/35 bg-white"
                : "rounded-[3px] border border-[#4AF626]/35 bg-[#0D141B]"
              : scheme === "neumorphism"
                ? isLight
                  ? "neumorph-pill-light rounded-xl"
                  : "neumorph-pill-dark rounded-xl"
                : isLight
                  ? "rounded-lg border border-black/10 bg-white/85"
                  : "rounded-lg border border-white/12 bg-white/[0.06]"
        }`}
      >
        <CompanyLogo id={harnessId} className="size-3.5" />
      </div>
      <div
        className={`min-w-0 flex-1 text-[13.5px] leading-[1.65] ${
          scheme === "neumorphism"
            ? isLight
              ? "text-[#2D3748]"
              : "text-[#E2E8F0]"
            : isLight
              ? "text-[#0F172A]"
              : scheme === "liquid"
                ? "text-[#F8FAFC]"
                : "text-[#E6EBF5]"
        }`}
      >
        <MessagePrimitive.Parts>
          {({ part }) =>
            part.type === "text" ? (
              isLight ? (
                <LightMarkdown />
              ) : (
                <DarkMarkdown />
              )
            ) : null
          }
        </MessagePrimitive.Parts>
        <ActionBarPrimitive.Root className="mt-1 flex items-center gap-1 opacity-0 transition-opacity group-hover/msg:opacity-100">
          <ActionBarPrimitive.Copy
            aria-label="复制"
            className={`flex size-6 items-center justify-center rounded-md transition-colors ${
              isLight
                ? "text-[#475569] hover:bg-black/[0.06] hover:text-[#0F172A]"
                : "text-[#8E96A5] hover:bg-white/[0.09] hover:text-white"
            }`}
          >
            <AuiIf condition={(s) => s.message.isCopied}>
              <Check className="size-3.5 text-emerald-500" />
            </AuiIf>
            <AuiIf condition={(s) => !s.message.isCopied}>
              <Copy className="size-3.5" />
            </AuiIf>
          </ActionBarPrimitive.Copy>
        </ActionBarPrimitive.Root>
      </div>
    </MessagePrimitive.Root>
  );
};

export const SchemeVerticalDock: FC<SchemeComponentProps> = ({
  scheme,
  polarity,
  themePreference,
  selection,
  catalogOverride,
  availability,
  syncStatusText,
  syncing,
  codexBridgeActive,
  codexBridgeConfigured,
  onCodexBridgeToggle,
  antigravityBridgeActive,
  antigravityBridgeConfigured,
  onAntigravityBridgeToggle,
  webcodexBridgeStatus,
  webcodexRestarting,
  onWebCodexRestart,
  onRefreshCatalog,
  onAddWorkspace,
  onCreateSession,
  editingSessionId,
  editingSessionDraft,
  onEditingSessionDraftChange,
  onCommitSessionName,
  onCancelRenameSession,
  onStartRenameSession,
  onDisposeSession,
  picks,
  pinned,
  defaultPanelOpen = false,
  panelOpen: controlledPanelOpen,
  onPanelOpenChange,
  onSearchOpenChange,
  onQuickSearchCite,
  onQuickSearchNotify,
  hideBarDuringPick = false,
  onToggleHideBarDuringPick,
  allowSelfPick = false,
  onAllowSelfPickChange,
  liquidGlassLowSpec = false,
  onLiquidGlassLowSpecChange,
  nativePickerOpen = false,
  dockSide = "right",
  dockEdge,
  onDockEdgeChange,
  onResetCenter,
  onSelectionChange,
  onSchemeChange,
  onPolarityChange,
  onThemePreferenceChange,
  onAddPick,
  onRemovePick,
  onClearPicks,
  onReorderPicks,
  onSendInline,
  onTogglePin,
  onClearThread,
  onDismiss,
  onInteractChange,
  verticalHeightClass = "h-[540px]",
  verticalHeightPx,
}) => {
  const [internalPanelOpen, setInternalPanelOpen] = useState(defaultPanelOpen);
  const isControlledPanel = controlledPanelOpen !== undefined;
  const panelOpen = isControlledPanel ? controlledPanelOpen : internalPanelOpen;
  const panelOpenRef = useRef(panelOpen);
  panelOpenRef.current = panelOpen;

  const setPanelOpen = useCallback(
    (next: boolean | ((prev: boolean) => boolean)) => {
      const resolved =
        typeof next === "function" ? next(panelOpenRef.current) : next;
      if (!isControlledPanel) {
        setInternalPanelOpen(resolved);
      }
      onPanelOpenChange?.(resolved);
    },
    [isControlledPanel, onPanelOpenChange],
  );

  const [focused, setFocused] = useState(false);
  const wrapRef = useRef<HTMLDivElement>(null);
  const quickOpen = useContext(QuickContext)?.open ?? false;
  const inlineComposerRef = useRef<InlineCapsuleComposerHandle>(null);
  const aui = useAui();
  const composerText = useAuiState((s) => s.composer.text ?? "");
  const canSend = composerText.trim().length > 0 || picks.length > 0;
  const handleInlineSubmit = useCallback(
    (payload: InlineSubmissionPayload) => {
      if (onSendInline) {
        return onSendInline(payload);
      }
      const fallbackText = payload.agentText || payload.displayText;
      if (!fallbackText) return;
      try {
        aui.composer.setText(fallbackText);
        aui.composer.send();
      } catch {
        // ignore when standalone preview runtime is unmounted
      }
    },
    [aui, onSendInline],
  );
  const isLight = polarity === "light";
  const { h, model, effort, perm } = resolveSelectionLabels(
    selection,
    catalogOverride,
  );
  const tokens = getBrandTokens(selection.harness, scheme, polarity);

  const inlineSearch = useInlineQuickSearch({
    suppressed: quickOpen || panelOpen,
    onVisibleChange: onSearchOpenChange,
    onCite: onQuickSearchCite,
    onNotify: onQuickSearchNotify,
  });

  const toggleVerticalPanel = () => {
    setPanelOpen((prev) => !prev);
  };

  useEffect(() => {
    if (!isControlledPanel) {
      setInternalPanelOpen(defaultPanelOpen);
    }
  }, [defaultPanelOpen, isControlledPanel]);

  useEffect(() => {
    onInteractChange?.(quickOpen || panelOpen || inlineSearch.visible || focused);
  }, [quickOpen, panelOpen, inlineSearch.visible, focused, onInteractChange]);

  const verticalInlineSearchVisible = inlineSearch.visible;
  const verticalInlineSearchDismiss = inlineSearch.dismiss;
  useEffect(() => {
    if (!panelOpen && !verticalInlineSearchVisible) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        setPanelOpen(false);
        verticalInlineSearchDismiss();
      }
    };
    const onDown = (e: MouseEvent) => {
      if (nativePickerOpen) return;
      if (wrapRef.current && !wrapRef.current.contains(e.target as Node)) {
        setPanelOpen(false);
        verticalInlineSearchDismiss();
      }
    };
    window.addEventListener("keydown", onKey);
    window.addEventListener("mousedown", onDown);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("mousedown", onDown);
    };
  }, [panelOpen, verticalInlineSearchVisible, verticalInlineSearchDismiss, nativePickerOpen, setPanelOpen]);

  const shellCls =
    scheme === "liquid"
      ? isLight
        ? "liquid-glass-light rounded-[26px] text-[#0F172A]"
        : "liquid-glass-dark rounded-[26px] text-[#F8FAFC]"
      : scheme === "terminal"
        ? isLight
          ? "terminal-shell-light rounded-[4px]"
          : "terminal-shell-dark rounded-[4px]"
        : scheme === "neumorphism"
          ? isLight
            ? "neumorph-shell-light rounded-[26px]"
            : "neumorph-shell-dark rounded-[26px]"
          : scheme === "linear"
            ? isLight
              ? "rounded-xl border text-[#111827] shadow-[0_20px_48px_-12px_rgba(15,23,42,0.16)]"
              : "rounded-xl border text-[#F3F4F6] shadow-[0_24px_56px_rgba(0,0,0,0.85)]"
            : isLight
              ? "rounded-[24px] border text-[#1F1F1F] shadow-[0_22px_54px_-14px_rgba(15,23,42,0.16)]"
              : "rounded-[24px] border text-[#EEF1F6] shadow-[0_24px_56px_-14px_rgba(0,0,0,0.72)]";

  const headerCls =
    scheme === "liquid"
      ? isLight
        ? "border-b border-black/[0.08] bg-white/40"
        : "border-b border-white/15 bg-white/[0.06]"
      : scheme === "terminal"
        ? isLight
          ? "border-b border-[#15803D]/25 bg-[#EAF2E6]"
          : "border-b border-[#4AF626]/25 bg-[#0D141B]"
        : scheme === "neumorphism"
          ? "border-b border-transparent"
          : scheme === "linear"
            ? isLight
              ? "border-b border-[#E5E9F0] bg-[#F8FAFC]/80"
              : "border-b border-[#1E222C] bg-[#0F1117]/80"
            : isLight
              ? "border-b border-black/[0.06] bg-black/[0.015]"
              : "border-b border-white/[0.07] bg-white/[0.02]";

  const composerCls =
    scheme === "liquid"
      ? isLight
        ? "liquid-glass-pill-light rounded-[20px] px-2.5 py-2"
        : "liquid-glass-pill-dark rounded-[20px] px-2.5 py-2"
      : scheme === "terminal"
        ? isLight
          ? "rounded-[3px] border border-[#15803D]/35 bg-white px-2.5 py-2"
          : "rounded-[3px] border border-[#4AF626]/35 bg-[#080C10] px-2.5 py-2"
        : scheme === "neumorphism"
          ? isLight
            ? "neumorph-inset-light rounded-[20px] px-3 py-2.5"
            : "neumorph-inset-dark rounded-[20px] px-3 py-2.5"
          : scheme === "linear"
            ? isLight
              ? "rounded-lg border border-[#CFD6E2] bg-[#F8FAFC] px-2.5 py-2"
              : "rounded-lg border border-[#252A36] bg-[#12151D] px-2.5 py-2"
            : isLight
              ? "rounded-[20px] border border-black/[0.08] bg-black/[0.025] px-2.5 py-2"
              : "rounded-[20px] border border-white/[0.08] bg-white/[0.04] px-2.5 py-2";

  const sendRadiusCls =
    scheme === "terminal"
      ? "rounded-[3px]"
      : scheme === "linear"
        ? "rounded-md"
        : "rounded-full";

  const sidePopout = panelOpen ? (
    <div
      className={`absolute bottom-0 z-50 ${
        dockSide === "right" ? "right-full mr-2.5" : "left-full ml-2.5"
      }`}
    >
      <SixColumnPanel
        scheme={scheme}
        polarity={polarity}
        themePreference={themePreference}
        selection={selection}
        catalogOverride={catalogOverride}
        availability={availability}
        syncStatusText={syncStatusText}
        syncing={syncing}
        codexBridgeActive={codexBridgeActive}
        codexBridgeConfigured={codexBridgeConfigured}
        onCodexBridgeToggle={onCodexBridgeToggle}
        antigravityBridgeActive={antigravityBridgeActive}
        antigravityBridgeConfigured={antigravityBridgeConfigured}
        onAntigravityBridgeToggle={onAntigravityBridgeToggle}
        webcodexBridgeStatus={webcodexBridgeStatus}
        webcodexRestarting={webcodexRestarting}
        onWebCodexRestart={onWebCodexRestart}
        onRefreshCatalog={onRefreshCatalog}
        onAddWorkspace={onAddWorkspace}
        onCreateSession={onCreateSession}
        editingSessionId={editingSessionId}
        editingSessionDraft={editingSessionDraft}
        onEditingSessionDraftChange={onEditingSessionDraftChange}
        onCommitSessionName={onCommitSessionName}
        onStartRenameSession={onStartRenameSession}
        onDisposeSession={onDisposeSession}
        dockEdge={dockEdge}
        onDockEdgeChange={onDockEdgeChange}
        onResetCenter={onResetCenter}
        onChange={onSelectionChange}
        onSchemeChange={onSchemeChange}
        onPolarityChange={onPolarityChange}
        onThemePreferenceChange={onThemePreferenceChange}
        allowSelfPick={allowSelfPick}
        onAllowSelfPickChange={onAllowSelfPickChange}
        liquidGlassLowSpec={liquidGlassLowSpec}
        onLiquidGlassLowSpecChange={onLiquidGlassLowSpecChange}
        onClose={() => setPanelOpen(false)}
        orientation="vertical"
        dockSide={dockSide}
      />
    </div>
  ) : null;

  const searchSidePopout = inlineSearch.visible ? (
    <div
      className={`absolute bottom-0 z-50 w-[min(480px,calc(100vw-396px))] min-w-[280px] max-w-[calc(100vw-24px)] ${
        dockSide === "right" ? "right-full mr-2.5" : "left-full ml-2.5"
      }`}
    >
      <QuickSearchPanel
        inlineMode
        harness={selection.harness}
        scheme={scheme}
        polarity={polarity}
        compact
        externalQuery={inlineSearch.normalizedQuery ?? ""}
        externalKind={inlineSearch.kind}
        externalPage={inlineSearch.page}
        externalSelectedIndex={inlineSearch.selectedIndex}
        externalPageData={inlineSearch.pageData}
        externalIndexStatus={inlineSearch.indexStatus}
        onExternalSelectIndex={inlineSearch.setSelectedIndex}
        onExternalSelectKind={inlineSearch.handleSelectKind}
        onExternalGoPage={inlineSearch.handleGoPage}
        onExternalRefresh={inlineSearch.handleRefreshIndex}
        onExternalOpen={inlineSearch.handleOpenHit}
        onClose={inlineSearch.dismiss}
        onCite={inlineSearch.handleCite}
        onNotify={onQuickSearchNotify}
      />
    </div>
  ) : null;

  return (
    <div
      ref={wrapRef}
      data-harness={selection.harness}
      style={
        verticalHeightPx
          ? { height: `min(${verticalHeightPx}px, calc(100vh - 56px))` }
          : undefined
      }
      className={`relative w-full ${verticalHeightPx ? "" : verticalHeightClass}`}
    >
      {/* Dock-side-aware Vertical 6-Section Popout & Listary Quick Search Popout */}
      {sidePopout}
      {searchSidePopout}

      {/* Main Vertical Dock Shell */}
      <div
        style={scheme === "liquid" ? undefined : tokens.shellStyle}
        className={`relative flex h-full w-full flex-col overflow-hidden ${shellCls}`}
      >
        {/* Top Brand Accent Hairline (omitted in Neumorphism for seamless clay surface) */}
        {scheme !== "neumorphism" && (
          <div
            aria-hidden="true"
            style={tokens.topStripStyle}
            className="h-[2.5px] w-full shrink-0"
          />
        )}

        <div className={`flex h-10 shrink-0 items-center justify-between gap-2 px-3 ${headerCls}`}>
          <div className="flex min-w-0 items-center gap-2">
            <CompanyLogo id={selection.harness} className="size-4 shrink-0" />
            <QuickSessionPicker vertical editor={inlineComposerRef} canSend={canSend}
              prepare={()=>{setPanelOpen(false);inlineSearch.dismiss();}}
              showAll={()=>setPanelOpen(true)}/>
            <span
              style={tokens.softBadgeStyle}
              className="hidden shrink-0 rounded-full px-1.5 py-0.5 text-[10px] font-medium sm:inline"
            >
              {model.label}
            </span>
          </div>

          <div className="flex shrink-0 items-center gap-0.5">
            {onClearThread && (
              <button
                type="button"
                onClick={onClearThread}
                title="新建对话"
                className={`flex size-6 shrink-0 items-center justify-center rounded-md transition-colors ${
                  isLight
                    ? "text-[#475569] hover:bg-black/[0.07]"
                    : "text-[#8B93A1] hover:bg-white/[0.10] hover:text-white"
                }`}
              >
                <RotateCcw className="size-3.5" />
              </button>
            )}
            <button
              type="button"
              onClick={onTogglePin}
              style={pinned ? tokens.pinnedStyle : undefined}
              title={
                pinned
                  ? "已固定置顶（点击外部与单击 Ctrl 均不隐藏）"
                  : "固定置顶（保持常驻不隐藏）"
              }
              aria-label={pinned ? "已固定" : "固定"}
              aria-pressed={pinned}
              className={`flex size-6 shrink-0 items-center justify-center rounded-md transition-colors ${
                pinned
                  ? ""
                  : isLight
                    ? "text-[#475569] hover:bg-black/[0.07]"
                    : "text-[#8B93A1] hover:bg-white/[0.10]"
              }`}
            >
              <Pin className={pinned ? "size-3.5 fill-current" : "size-3.5"} />
            </button>
            <button
              type="button"
              onClick={onDismiss}
              title="收起"
              aria-label="收起"
              className={`flex size-6 shrink-0 items-center justify-center rounded-md transition-colors ${
                isLight
                  ? "text-[#475569] hover:bg-black/[0.07]"
                  : "text-[#8B93A1] hover:bg-white/[0.10]"
              }`}
            >
              <X className="size-3.5" />
            </button>
          </div>
        </div>

        <ThreadPrimitive.Root className="relative flex min-h-0 flex-1 flex-col">
          <ThreadPrimitive.Viewport
            className={`relative flex flex-1 flex-col overflow-y-auto px-3.5 pt-4 pb-3 ${
              isLight ? "atp-scroll-light" : "atp-scroll-dark"
            }`}
          >
            <AuiIf condition={(s) => s.thread.isEmpty}>
              <div className="my-auto flex flex-col items-center gap-2 text-center">
                <CompanyLogo id={selection.harness} className="size-6" />
                <p className="text-sm font-medium">{h.name} 已就绪</p>
                <p className="max-w-[230px] text-xs opacity-65">
                  点输入框左侧 Logo 在{dockSide === "right" ? "左侧" : "右侧"}展开 7 项表头菜单，悬停单项再弹出列表。
                </p>
              </div>
            </AuiIf>

            <AuiIf condition={(s) => !s.thread.isEmpty}>
              <div className="flex flex-col gap-4 pb-3">
                <ThreadPrimitive.Messages>
                  {({ message }) =>
                    message.role === "user" ? (
                      <VerticalUserMsg
                        scheme={scheme}
                        polarity={polarity}
                        harnessId={selection.harness}
                      />
                    ) : (
                      <VerticalAssistantMsg
                        scheme={scheme}
                        polarity={polarity}
                        harnessId={selection.harness}
                      />
                    )
                  }
                </ThreadPrimitive.Messages>
              </div>
            </AuiIf>
          </ThreadPrimitive.Viewport>

          <div className="relative shrink-0 px-3 pt-1 pb-3">
            <ThreadPrimitive.ScrollToBottom
              aria-label="回到底部"
              className={`absolute -top-9 left-1/2 z-20 flex size-7 -translate-x-1/2 items-center justify-center rounded-full border shadow-md transition-opacity disabled:pointer-events-none disabled:opacity-0 ${
                isLight
                  ? "border-black/12 bg-white text-[#334155]"
                  : "border-white/16 bg-[#1C212E] text-white"
              }`}
            >
              <ArrowDown className="size-3.5" />
            </ThreadPrimitive.ScrollToBottom>

            <ComposerPrimitive.Root
              onFocus={() => setFocused(true)}
              onBlur={() => setFocused(false)}
              className={`flex w-full flex-col gap-2 ${composerCls}`}
            >
              <div className="flex items-center gap-2">
                <button
                  type="button"
                  onClick={toggleVerticalPanel}
                  style={panelOpen ? tokens.logoOpenStyle : tokens.logoIdleStyle}
                  title={`${h.name} · ${model.label} · ${effort.label} · ${perm.label}（向${
                    dockSide === "right" ? "左" : "右"
                  }展开 7 项表头菜单与换肤）`}
                  className={`flex h-8 shrink-0 items-center gap-0.5 px-2 transition-colors ${
                    scheme === "terminal"
                      ? "rounded-[3px] border"
                      : scheme === "neumorphism"
                        ? isLight
                          ? "neumorph-pill-light rounded-xl"
                          : "neumorph-pill-dark rounded-xl"
                        : "rounded-xl border border-transparent"
                  }`}
                >
                  {dockSide === "right" && (
                    <ChevronLeft
                      style={panelOpen ? { color: tokens.accentColor } : undefined}
                      className={`size-3 opacity-70 transition-transform ${
                        panelOpen ? "rotate-180 opacity-100" : ""
                      }`}
                    />
                  )}
                  <CompanyLogo id={selection.harness} className="size-4 shrink-0" />
                  {dockSide === "left" && (
                    <ChevronRight
                      style={panelOpen ? { color: tokens.accentColor } : undefined}
                      className={`size-3 opacity-70 transition-transform ${
                        panelOpen ? "rotate-180 opacity-100" : ""
                      }`}
                    />
                  )}
                </button>

                <InlineCapsuleComposer
                  ref={inlineComposerRef}
                  compact
                  picks={picks}
                  scheme={scheme}
                  polarity={polarity}
                  placeholder="输入指令…"
                  onFocus={() => {
                    if (panelOpenRef.current) setPanelOpen(false);
                  }}
                  onKeyDown={inlineSearch.onComposerKeyDown}
                  onCompositionStart={inlineSearch.onComposerCompositionStart}
                  onCompositionEnd={inlineSearch.onComposerCompositionEnd}
                  onRemovePick={onRemovePick}
                  onClearPicks={onClearPicks}
                  onReorderPicks={onReorderPicks}
                  onSubmitPayload={handleInlineSubmit}
                  className={`${
                    isLight ? "atp-scroll-light" : "atp-scroll-dark"
                  } ${
                    isLight
                      ? "text-[#0F172A]"
                      : scheme === "liquid"
                        ? "text-white"
                        : "text-[#F3F4F6]"
                  }`}
                />

                {onToggleHideBarDuringPick ? (
                  <button
                    type="button"
                    data-testid="pick-hide-toggle"
                    onClick={onToggleHideBarDuringPick}
                    style={hideBarDuringPick ? tokens.pinnedStyle : undefined}
                    aria-pressed={hideBarDuringPick}
                    aria-label={
                      hideBarDuringPick
                        ? "选择模式下隐藏窗口：已开启"
                        : "选择模式下隐藏窗口：已关闭"
                    }
                    title={
                      hideBarDuringPick
                        ? "选择模式下隐藏窗口（已开启：长按 Ctrl 拾取时隐藏悬浮条，松开恢复）"
                        : "选择模式下隐藏窗口（已关闭：长按 Ctrl 拾取时保持悬浮条可见）"
                    }
                    className={`flex size-7 shrink-0 items-center justify-center rounded-full transition-colors ${
                      hideBarDuringPick
                        ? ""
                        : isLight
                          ? "text-[#475569] hover:bg-black/[0.06]"
                          : "text-[#9CA3B2] hover:bg-white/[0.10] hover:text-white"
                    }`}
                  >
                    {hideBarDuringPick ? (
                      <EyeOff className="size-3.5" />
                    ) : (
                      <Crosshair className="size-3.5" />
                    )}
                  </button>
                ) : (
                  onAddPick && (
                    <button
                      type="button"
                      onClick={onAddPick}
                      title="拾取屏幕元素"
                      className={`flex size-7 shrink-0 items-center justify-center rounded-full transition-colors ${
                        isLight
                          ? "text-[#475569] hover:bg-black/[0.06]"
                          : "text-[#9CA3B2] hover:bg-white/[0.10] hover:text-white"
                      }`}
                    >
                      <Crosshair className="size-3.5" />
                    </button>
                  )
                )}

                <AuiIf condition={(s) => s.thread.isRunning}>
                  <ComposerPrimitive.Cancel
                    aria-label="停止生成"
                    title="停止生成"
                    style={tokens.sendBtnStyle}
                    className={`flex size-7 shrink-0 items-center justify-center transition-all hover:brightness-110 ${sendRadiusCls}`}
                  >
                    <Square className="size-2.5 fill-current drop-shadow-[0_1px_1px_rgba(0,0,0,0.28)]" />
                  </ComposerPrimitive.Cancel>
                </AuiIf>
                <AuiIf condition={(s) => !s.thread.isRunning}>
                  <button
                    type="button"
                    disabled={!canSend}
                    onClick={() => inlineComposerRef.current?.submit()}
                    aria-label="发送"
                    title="发送"
                    style={tokens.sendBtnStyle}
                    className={`flex size-7 shrink-0 items-center justify-center transition-all hover:brightness-110 disabled:opacity-40 ${sendRadiusCls}`}
                  >
                    <ArrowUp className="size-3.5 drop-shadow-[0_1px_1px_rgba(0,0,0,0.28)]" />
                  </button>
                </AuiIf>
              </div>
            </ComposerPrimitive.Root>
          </div>
        </ThreadPrimitive.Root>
      </div>
    </div>
  );
};
