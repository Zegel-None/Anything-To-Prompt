import { FavoriteButton } from "./QuickSessionPicker";
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type FC,
} from "react";
import { createPortal } from "react-dom";
import {
  Archive,
  Check,
  ChevronLeft,
  ChevronRight,
  ChevronUp,
  FolderPlus,
  Monitor,
  Moon,
  Palette,
  Pencil,
  Plus,
  RefreshCw,
  ShieldAlert,
  Sun,
  Trash2,
} from "lucide-react";
import {
  HARNESS_LIST,
  HARNESS_MATRIX,
  SCHEMES,
  makeDefaultSelection,
  resolveSelectionLabels,
  type CommandSelection,
  type CompanyHarnessId,
  type DockSide,
  type HarnessMatrixDef,
  type ModelDef,
  type SchemeId,
  type ThemePolarity,
  type ThemePreference,
} from "../commandMatrix";
import type { DockEdge } from "../motionConfig";
import { computeVerticalFlyoutLayout } from "../dockStateLogic";
import { getBrandTokens } from "../brandThemes";
import {
  computeHoverCardPosition,
  type HoverCardPlacement,
} from "../capsuleFormat";
import { getPickCapsuleSkinClasses } from "./PickPillStrip";
import {
  getColumnSyncPolicy,
  getSessionDisposePolicy,
  resolveHarnessStatusIndicator,
  type ColumnSyncPolicy,
  type ConfigSectionKey,
  type SessionDisposeAction,
} from "../harnessSyncPolicy";
import type {
  HarnessAvailabilityDto,
  WebCodexBridgeStatusDto,
} from "../tauriBridge";
import { CompanyLogo } from "./CompanyLogos";

interface SixColumnPanelProps {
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
  onDisposeSession?: (sessionId: string, action: SessionDisposeAction) => void;
  onChange: (next: CommandSelection) => void;
  onSchemeChange?: (next: SchemeId) => void;
  onPolarityChange?: (next: ThemePolarity) => void;
  onThemePreferenceChange?: (next: ThemePreference) => void;
  allowSelfPick?: boolean;
  onAllowSelfPickChange?: (next: boolean) => void;
  liquidGlassLowSpec?: boolean;
  onLiquidGlassLowSpecChange?: (next: boolean) => void;
  dockEdge?: DockEdge;
  onDockEdgeChange?: (next: DockEdge) => void;
  onResetCenter?: () => void;
  onClose: () => void;
  /** "horizontal" = 7 parallel columns; "vertical" = 2-level compact header rail + aligned hover flyout */
  orientation?: "horizontal" | "vertical";
  /** Only used when orientation="vertical": indicates which screen edge the dock is snapped to */
  dockSide?: DockSide;
}

type SectionKey =
  | "harness"
  | "workspace"
  | "session"
  | "model"
  | "effort"
  | "permission"
  | "skin";

const SECTION_TITLES: Record<SectionKey, string> = {
  harness: "Harness",
  workspace: "工作区",
  session: "对话",
  model: "模型",
  effort: "模型等级",
  permission: "授权等级",
  skin: "皮肤",
};

const SECTION_ORDER: SectionKey[] = [
  "harness",
  "workspace",
  "session",
  "model",
  "effort",
  "permission",
  "skin",
];

export const SixColumnPanel: FC<SixColumnPanelProps> = ({
  scheme,
  polarity,
  themePreference,
  selection,
  catalogOverride,
  availability,
  syncStatusText,
  syncing,
  codexBridgeActive = false,
  codexBridgeConfigured = false,
  onCodexBridgeToggle,
  antigravityBridgeActive = false,
  antigravityBridgeConfigured = false,
  onAntigravityBridgeToggle,
  webcodexBridgeStatus = null,
  webcodexRestarting = false,
  onWebCodexRestart,
  onRefreshCatalog,
  onAddWorkspace,
  onCreateSession,
  editingSessionId = null,
  editingSessionDraft = "",
  onEditingSessionDraftChange,
  onCommitSessionName,
  onCancelRenameSession,
  onStartRenameSession,
  onDisposeSession,
  onChange,
  onSchemeChange,
  onPolarityChange,
  onThemePreferenceChange,
  allowSelfPick = false,
  onAllowSelfPickChange,
  liquidGlassLowSpec = false,
  onLiquidGlassLowSpecChange,
  dockEdge,
  onDockEdgeChange,
  onResetCenter,
  onClose,
  orientation = "horizontal",
  dockSide = "right",
}) => {
  const [hoveredSection, setHoveredSection] = useState<SectionKey | null>(null);
  const [hoveredRowTop, setHoveredRowTop] = useState<number>(42);
  const [measuredFlyoutHeight, setMeasuredFlyoutHeight] = useState<
    number | null
  >(null);
  const [railRectState, setRailRectState] = useState<{
    left: number;
    right: number;
    top: number;
  } | null>(null);
  const [hoveredRowTip, setHoveredRowTip] = useState<{
    title: string;
    subtitle?: string;
    placement: HoverCardPlacement;
    anchorTop: number;
    anchorBottom: number;
  } | null>(null);
  const railRef = useRef<HTMLDivElement>(null);
  const flyoutRef = useRef<HTMLDivElement>(null);
  const closeTimerRef = useRef<number | undefined>(undefined);

  const cancelScheduledClose = useCallback(() => {
    if (closeTimerRef.current !== undefined) {
      window.clearTimeout(closeTimerRef.current);
      closeTimerRef.current = undefined;
    }
  }, []);

  const scheduleClose = useCallback(() => {
    if (editingSessionId != null) return;
    cancelScheduledClose();
    closeTimerRef.current = window.setTimeout(() => {
      closeTimerRef.current = undefined;
      setHoveredSection(null);
    }, 180);
  }, [cancelScheduledClose, editingSessionId]);

  useEffect(() => {
    if (editingSessionId != null) {
      cancelScheduledClose();
      if (orientation === "vertical") {
        setHoveredSection("session");
      }
    }
  }, [cancelScheduledClose, editingSessionId, orientation]);

  useEffect(() => cancelScheduledClose, [cancelScheduledClose]);

  const isLight = polarity === "light";
  const activeThemePref: ThemePreference = themePreference ?? polarity;
  const { h, ws, sess, model, effort, perm } = resolveSelectionLabels(
    selection,
    catalogOverride,
  );
  const tokens = getBrandTokens(selection.harness, scheme, polarity);
  const { hoverCardCls } = getPickCapsuleSkinClasses(scheme, polarity);

  const hideRowTip = useCallback(() => {
    setHoveredRowTip(null);
  }, []);

  const [sessionLimit, setSessionLimit] = useState(50);
  useLayoutEffect(() => setSessionLimit(50), [h.id, ws.id]);
  const showMore = () => setSessionLimit(n => Math.min(ws.sessions.length, n + 50));
  const scrollSessions = (e: React.UIEvent<HTMLDivElement>) => {
    hideRowTip();
    const el = e.currentTarget;
    if (el.scrollHeight - el.scrollTop - el.clientHeight < 72) showMore();
  };
  const showRowTipIfTruncated = useCallback(
    (el: HTMLElement, title: string, subtitle?: string, alwaysShow = false) => {
      if (typeof window === "undefined") return;
      const nodes = el.querySelectorAll<HTMLElement>(".truncate");
      let truncated = false;
      for (const node of nodes) {
        if (node.scrollWidth > node.clientWidth + 1) {
          truncated = true;
          break;
        }
      }
      if (!truncated && el.scrollWidth > el.clientWidth + 1) {
        truncated = true;
      }
      if (!alwaysShow && !truncated) {
        setHoveredRowTip(null);
        return;
      }
      const rect = el.getBoundingClientRect();
      const longestLen = Math.max(title.length, subtitle?.length ?? 0);
      const cardW = Math.min(
        312,
        Math.max(rect.width + 24, Math.min(window.innerWidth - 24, longestLen * 9 + 40)),
      );
      const estH = subtitle ? 54 : 34;
      const placement = computeHoverCardPosition(
        rect,
        window.innerWidth,
        window.innerHeight,
        cardW,
        estH,
        6,
        12,
      );
      setHoveredRowTip({
        title,
        subtitle,
        placement,
        anchorTop: rect.top,
        anchorBottom: rect.bottom,
      });
    },
    [],
  );

  useEffect(() => {
    if (!hoveredSection) setHoveredRowTip(null);
  }, [hoveredSection]);

  const activeSchemeMeta =
    SCHEMES.find((s) => s.id === scheme) ?? SCHEMES[0];

  useLayoutEffect(() => {
    if (orientation !== "vertical" || typeof window === "undefined") {
      setRailRectState(null);
      return;
    }
    const syncRailRect = () => {
      const el = railRef.current;
      if (!el) return;
      const r = el.getBoundingClientRect();
      setRailRectState((prev) =>
        prev && prev.left === r.left && prev.right === r.right && prev.top === r.top
          ? prev
          : { left: r.left, right: r.right, top: r.top },
      );
    };
    syncRailRect();
    window.addEventListener("resize", syncRailRect);
    return () => window.removeEventListener("resize", syncRailRect);
  }, [orientation, hoveredSection, hoveredRowTop, dockSide, selection.harness]);

  useLayoutEffect(() => {
    if (orientation !== "vertical" || !hoveredSection) {
      setMeasuredFlyoutHeight(null);
      return;
    }
    const el = flyoutRef.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    if (rect.height > 0) {
      const hRounded = Math.ceil(rect.height);
      setMeasuredFlyoutHeight((prev) => (prev === hRounded ? prev : hRounded));
    }
  }, [
    orientation,
    hoveredSection,
    hoveredRowTop,
    selection.harness,
    selection.workspace,
    h.models.length,
    h.workspaces.length,
    ws.sessions.length,
  ]);

  const handleSelectThemePref = (pref: ThemePreference) => {
    if (onThemePreferenceChange) {
      onThemePreferenceChange(pref);
    } else if (onPolarityChange) {
      if (pref === "system") {
        const sysDark =
          typeof window !== "undefined" &&
          window.matchMedia?.("(prefers-color-scheme: dark)").matches;
        onPolarityChange(sysDark ? "dark" : "light");
      } else {
        onPolarityChange(pref);
      }
    }
  };

  const selectHarness = (id: CompanyHarnessId) => {
    onChange(makeDefaultSelection(id, catalogOverride));
  };

  const selectWorkspace = (wsId: string) => {
    const nextWs = h.workspaces.find((w) => w.id === wsId) ?? h.workspaces[0];
    if (!nextWs) return;
    onChange({
      ...selection,
      workspace: nextWs.id,
      session: nextWs.sessions[0]?.id ?? "__new__",
    });
  };

  const selectModel = (modelId: string) => {
    const nextM = h.models.find((m) => m.id === modelId) ?? h.models[0];
    if (!nextM) return;
    onChange({
      ...selection,
      model: nextM.id,
      effort: nextM.defaultEffort || nextM.efforts[0]?.id || "",
    });
  };

  const shellCls =
    scheme === "liquid"
      ? isLight
        ? "liquid-panel-light rounded-[20px] text-[#0F172A]"
        : "liquid-panel-dark rounded-[20px] text-[#F1F5F9]"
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
              ? "rounded-xl border border-[#CDD3DE] bg-[#FAFBFD] text-[#111827] shadow-[0_20px_48px_-12px_rgba(15,23,42,0.18)]"
              : "rounded-xl border border-[#2A2F3B] bg-[#0D0F14] text-[#F3F4F6] shadow-[0_24px_60px_rgba(0,0,0,0.85)]"
            : isLight
              ? "rounded-[20px] border border-[#DDE4F0] bg-white text-[#1F1F1F] shadow-[0_22px_54px_-14px_rgba(15,23,42,0.18)]"
              : "rounded-[20px] border border-white/10 bg-[#1D2027] text-[#EEF1F6] shadow-[0_26px_64px_-12px_rgba(0,0,0,0.78)]";

  const dividerCls =
    scheme === "liquid"
      ? isLight
        ? "border-black/[0.08] divide-black/[0.08]"
        : "border-white/14 divide-white/14"
      : scheme === "terminal"
        ? isLight
          ? "border-[#15803D]/22 divide-[#15803D]/22"
          : "border-[#4AF626]/24 divide-[#4AF626]/24"
        : scheme === "neumorphism"
          ? isLight
            ? "border-[#C5CCD6]/55 divide-[#C5CCD6]/45"
            : "border-white/[0.06] divide-white/[0.05]"
          : scheme === "linear"
            ? isLight
              ? "border-[#E2E6EE] divide-[#E2E6EE]"
              : "border-[#1D212B] divide-[#1D212B]"
            : isLight
              ? "border-black/[0.07] divide-black/[0.07]"
              : "border-white/[0.07] divide-white/[0.07]";

  const colHeaderCls =
    scheme === "terminal"
      ? isLight
        ? "text-[11px] font-semibold text-[#15803D] uppercase tracking-wider"
        : "text-[11px] font-semibold text-[#8BE9FD] uppercase tracking-wider"
      : isLight
        ? "text-[11px] font-semibold text-[#556070]"
        : "text-[11px] font-semibold text-[#8E97A8]";

  const itemBase =
    scheme === "terminal"
      ? "rounded-[3px] px-2 py-1.5 text-left transition-colors"
      : scheme === "linear"
        ? "rounded-md px-2 py-1.5 text-left transition-colors"
        : "rounded-xl px-2 py-1.5 text-left transition-colors";

  const activeItemCls = "font-medium";

  const idleItemCls =
    scheme === "terminal"
      ? isLight
        ? "text-[#1E293B] hover:bg-[#15803D]/10"
        : "text-[#C9D1D9] hover:bg-[#4AF626]/10 hover:text-[#4AF626]"
      : scheme === "neumorphism"
        ? isLight
          ? "text-[#3B4758] hover:bg-black/[0.04]"
          : "text-[#C7D0DF] hover:bg-white/[0.05] hover:text-white"
        : isLight
          ? "text-[#334155] hover:bg-black/[0.05]"
          : "text-[#B8C0CF] hover:bg-white/[0.07] hover:text-white";

  const subTextCls =
    scheme === "terminal"
      ? isLight
        ? "text-[#64748B]"
        : "text-[#6272A4]"
      : isLight
        ? "text-[#64748B]"
        : "text-[#838D9F]";

  const actionBtnCls =
    scheme === "terminal"
      ? isLight
        ? "border-[#15803D]/30 bg-white text-[#15803D] hover:bg-[#DCFCE7]"
        : "border-[#4AF626]/30 bg-[#0A0E12] text-[#4AF626] hover:bg-[#4AF626]/14"
      : scheme === "neumorphism"
        ? isLight
          ? "neumorph-pill-light border-transparent text-[#3B4758]"
          : "neumorph-pill-dark border-transparent text-[#CBD5E1]"
        : isLight
          ? "border-black/[0.08] bg-black/[0.025] text-[#334155] hover:bg-black/[0.06]"
          : "border-white/[0.10] bg-white/[0.04] text-[#CBD5E1] hover:bg-white/[0.09] hover:text-white";

  const syncPolicyFor = (key: SectionKey): ColumnSyncPolicy | null => {
    if (key === "skin") return null;
    return getColumnSyncPolicy(
      selection.harness,
      key as ConfigSectionKey,
      selection.session,
      { codexBridgeActive, antigravityBridgeActive },
    );
  };
  const wsPolicy = syncPolicyFor("workspace");
  const modelPolicy = syncPolicyFor("model");
  const effortPolicy = syncPolicyFor("effort");
  const permPolicy = syncPolicyFor("permission");

  const renderSyncBadge = (
    key: SectionKey,
    policy: ColumnSyncPolicy | null,
  ) => {
    if (!policy) return null;
    const badgeCls =
      policy.mode === "host_to_atp"
        ? isLight
          ? "bg-amber-500/12 text-amber-700"
          : "bg-amber-400/14 text-amber-300"
        : policy.mode === "new_only"
          ? isLight
            ? "bg-sky-500/12 text-sky-700"
            : "bg-sky-400/14 text-sky-300"
          : isLight
            ? "bg-emerald-500/12 text-emerald-700"
            : "bg-emerald-400/14 text-emerald-300";
    const testId =
      selection.harness === "codex" && key === "workspace"
        ? "codex-workspace-readonly-hint"
        : selection.harness === "codex" &&
            key === "model" &&
            policy.mode === "host_to_atp"
          ? "codex-session-readonly-notice"
          : undefined;
    return (
      <span
        data-testid={testId}
        data-sync-mode={policy.mode}
        title={policy.tooltip}
        className={`shrink-0 rounded-full px-1.5 py-0.2 text-[9px] leading-tight font-medium ${badgeCls}`}
      >
        {policy.badge}
      </span>
    );
  };

  const renderModelRow = (m: ModelDef) => {
    const active = m.id === model.id;
    const disabled = Boolean(modelPolicy?.disabled);
    return (
      <button
        key={m.id}
        type="button"
        disabled={disabled}
        title={disabled ? modelPolicy?.tooltip : undefined}
        onMouseEnter={(e) =>
          showRowTipIfTruncated(
            e.currentTarget,
            m.badge ? `${m.label} (${m.badge})` : m.label,
            m.note && m.note !== m.label ? m.note : undefined,
          )
        }
        onMouseLeave={hideRowTip}
        onClick={() => {
          hideRowTip();
          if (!disabled) selectModel(m.id);
        }}
        style={active ? tokens.panelActiveRowStyle : undefined}
        className={`flex w-full flex-col ${itemBase} ${
          active ? activeItemCls : idleItemCls
        } ${disabled ? "cursor-not-allowed opacity-60" : ""}`}
      >
        <span className="flex w-full items-center justify-between gap-1">
          <span className="flex min-w-0 items-center gap-1">
            <span className="truncate text-xs">{m.label}</span>
            {m.badge && (
              <span
                className={`shrink-0 rounded px-1 py-0.2 text-[9px] font-medium ${
                  isLight
                    ? "bg-black/[0.06] text-[#475569]"
                    : "bg-white/[0.10] text-[#CBD5E1]"
                }`}
              >
                {m.badge}
              </span>
            )}
          </span>
          {active && (
            <Check
              className="size-3 shrink-0"
              style={{ color: tokens.accentColor }}
            />
          )}
        </span>
        {m.note && m.note !== m.label && (
          <span className={`truncate text-[10px] ${subTextCls}`}>{m.note}</span>
        )}
      </button>
    );
  };

  const renderSectionList = (key: SectionKey) => {
    switch (key) {
      case "harness":
        return (
          <div className="flex flex-col gap-0.5">
            {HARNESS_LIST.map((hid) => {
              const item = HARNESS_MATRIX[hid];
              const active = hid === selection.harness;
              const status = resolveHarnessStatusIndicator(
                hid,
                availability?.[hid],
                catalogOverride?.[hid]?.connected,
              );
              const dotCls =
                status.state === "running"
                  ? "size-1.5 shrink-0 rounded-full bg-emerald-500 shadow-[0_0_5px_rgba(16,185,129,0.55)]"
                  : status.state === "standby"
                    ? `size-[7px] shrink-0 rounded-full border-[1.5px] bg-transparent ${
                        isLight ? "border-slate-500/75" : "border-slate-400/80"
                      }`
                    : status.state === "offline"
                      ? `size-1.5 shrink-0 rounded-full ${
                          isLight ? "bg-slate-300" : "bg-slate-600/50"
                        }`
                      : "size-1.5 shrink-0 rounded-full bg-emerald-500/70";
              return (
                <button
                  key={hid}
                  type="button"
                  onMouseEnter={(e) =>
                    showRowTipIfTruncated(e.currentTarget, item.name, status.label, true)
                  }
                  onMouseLeave={hideRowTip}
                  onClick={() => {
                    hideRowTip();
                    selectHarness(hid);
                  }}
                  style={active ? tokens.panelActiveRowStyle : undefined}
                  className={`flex w-full items-center justify-between gap-1.5 ${itemBase} ${
                    active ? activeItemCls : idleItemCls
                  }`}
                >
                  <span className="flex min-w-0 items-center gap-1.5">
                    <span
                      title={status.label}
                      data-harness-status={status.state}
                      className={dotCls}
                    />
                    <CompanyLogo
                      id={hid}
                      className={`size-3.5 shrink-0 ${
                        hid === "codex"
                          ? isLight
                            ? "text-[#111116]"
                            : "text-white"
                          : ""
                      }`}
                    />
                    <span className="truncate text-xs">{item.name}</span>
                  </span>
                  <span className="flex shrink-0 items-center gap-1">
                    {active && (
                      <Check
                        className="size-3 shrink-0"
                        style={{ color: tokens.accentColor }}
                      />
                    )}
                  </span>
                </button>
              );
            })}

            {onRefreshCatalog && (
              <div
                className={`mt-1.5 flex items-center gap-1 border-t pt-1.5 ${dividerCls}`}
              >
                <button
                  type="button"
                  title="刷新工作区、对话与模型列表"
                  onClick={onRefreshCatalog}
                  className={`flex h-6 flex-1 items-center justify-center gap-1 rounded-lg border px-1.5 text-[10px] font-medium whitespace-nowrap transition-colors ${actionBtnCls}`}
                >
                  <RefreshCw className="size-2.5 shrink-0" />
                  <span>刷新</span>
                </button>
              </div>
            )}
          </div>
        );

      case "workspace":
        return (
          <div className="flex flex-col gap-0.5">
            {!wsPolicy?.hideAddWorkspace && onAddWorkspace && (
              <button
                type="button"
                data-atp-action="add-workspace"
                onClick={onAddWorkspace}
                className={`mb-1 flex h-6.5 w-full items-center justify-center gap-1 rounded-lg border border-dashed px-2 text-[10.5px] font-medium transition-colors ${actionBtnCls}`}
              >
                <FolderPlus className="size-3 shrink-0" />
                <span>添加工作区</span>
              </button>
            )}
            {h.workspaces.length === 0 ? (
              <div
                className={`rounded-lg border border-dashed p-2 text-[10.5px] leading-relaxed ${dividerCls} ${subTextCls}`}
              >
                <div>{h.statusError || "尚未发现工作区"}</div>
              </div>
            ) : (
              h.workspaces.map((w) => {
                const active = w.id === ws.id;
                return (
                  <button
                    key={w.id}
                    type="button"
                    onMouseEnter={(e) =>
                      showRowTipIfTruncated(
                        e.currentTarget,
                        w.label,
                        `工作区 · ${w.sessions.length} 条对话`,
                      )
                    }
                    onMouseLeave={hideRowTip}
                    onClick={() => {
                      hideRowTip();
                      selectWorkspace(w.id);
                    }}
                    style={active ? tokens.panelActiveRowStyle : undefined}
                    className={`flex w-full items-center justify-between gap-2 ${itemBase} ${
                      active ? activeItemCls : idleItemCls
                    }`}
                  >
                    <span className="truncate text-xs">{w.label}</span>
                    <span className="flex shrink-0 items-center gap-1">
                      <span className={`text-[10px] ${subTextCls}`}>
                        {w.sessions.length}
                      </span>
                      {active && (
                        <Check
                          className="size-3 shrink-0"
                          style={{ color: tokens.accentColor }}
                        />
                      )}
                    </span>
                  </button>
                );
              })
            )}
          </div>
        );

      case "session": {
        const visible = ws.sessions.slice(0, sessionLimit);
        // Keep a deep-linked active or renamed session reachable on the first page.
        for (const id of [sess.id, editingSessionId]) {
          if (!id || visible.some(s => s.id === id)) continue;
          const row = ws.sessions.find(s => s.id === id);
          if (row) visible.unshift(row);
        }
        return (
          <div className="flex flex-col gap-0.5">
            {onCreateSession && selection.harness !== "webcodex" && (
              <button
                type="button"
                data-atp-action="create-session"
                onClick={onCreateSession}
                className={`mb-1 flex h-6.5 w-full items-center justify-center gap-1 rounded-lg border border-dashed px-2 text-[10.5px] font-medium transition-colors ${actionBtnCls}`}
              >
                <Plus className="size-3 shrink-0" />
                <span>新建对话</span>
              </button>
            )}
            {ws.sessions.length === 0 ? (
              <div
                className={`rounded-lg border border-dashed p-2 text-[10.5px] leading-relaxed ${dividerCls} ${subTextCls}`}
              >
                当前工作区暂无历史对话，点上方新建或直接发送首条消息。
              </div>
            ) : (
              visible.map((s) => {
                const active = s.id === sess.id;
                const disposePolicy = getSessionDisposePolicy(selection.harness, s);
                if (editingSessionId === s.id) {
                  return (
                    <div
                      key={s.id}
                      style={tokens.panelActiveRowStyle}
                      className={`flex w-full items-center gap-1 ${itemBase} ${activeItemCls}`}
                    >
                      <input
                        type="text"
                        data-testid="new-session-name-input"
                        autoFocus
                        value={editingSessionDraft}
                        placeholder="新对话"
                        onChange={(e) =>
                          onEditingSessionDraftChange?.(e.target.value)
                        }
                        onClick={(e) => e.stopPropagation()}
                        onKeyDown={(e) => {
                          if (e.key === "Enter") {
                            e.preventDefault();
                            e.stopPropagation();
                            onCommitSessionName?.(editingSessionDraft);
                          } else if (e.key === "Escape") {
                            e.preventDefault();
                            e.stopPropagation();
                            if (onCancelRenameSession) {
                              onCancelRenameSession();
                            } else {
                              onCommitSessionName?.("");
                            }
                          }
                        }}
                        onBlur={() =>
                          onCommitSessionName?.(editingSessionDraft)
                        }
                        className={`min-w-0 flex-1 rounded px-1 py-0.5 text-xs outline-none select-text ${
                          isLight
                            ? "bg-black/[0.06] text-[#0F172A] placeholder:text-[#64748B]"
                            : "bg-white/[0.12] text-white placeholder:text-[#94A3B8]"
                        }`}
                      />
                      <button
                        type="button"
                        aria-label="确认对话名称"
                        title="确认（留空则默认「新对话」）"
                        onMouseDown={(e) => e.preventDefault()}
                        onClick={(e) => {
                          e.stopPropagation();
                          onCommitSessionName?.(editingSessionDraft);
                        }}
                        className={`flex size-5 shrink-0 items-center justify-center rounded transition-colors ${
                          isLight
                            ? "hover:bg-black/[0.08]"
                            : "hover:bg-white/[0.14]"
                        }`}
                      >
                        <Check
                          className="size-3"
                          style={{ color: tokens.accentColor }}
                        />
                      </button>
                      {onDisposeSession && (
                        <button
                          type="button"
                          data-testid="session-dispose-btn"
                          data-dispose-action="delete"
                          aria-label="取消新建对话"
                          title="删除未发送的新对话（不创建会话）"
                          onMouseDown={(e) => e.preventDefault()}
                          onClick={(e) => {
                            e.stopPropagation();
                            onDisposeSession(s.id, "delete");
                          }}
                          className={`flex size-5 shrink-0 items-center justify-center rounded transition-colors hover:text-rose-500 ${
                            isLight
                              ? "text-[#64748B] hover:bg-black/[0.08]"
                              : "text-[#94A3B8] hover:bg-white/[0.14]"
                          }`}
                        >
                          <Trash2 className="size-3" />
                        </button>
                      )}
                    </div>
                  );
                }
                return (
                  <div
                    key={s.id}
                    style={active ? tokens.panelActiveRowStyle : undefined}
                    className={`group flex w-full items-center gap-1 ${itemBase} ${
                      active ? activeItemCls : idleItemCls
                    }`}
                  >
                    <button
                      type="button"
                      onMouseEnter={(e) =>
                        showRowTipIfTruncated(e.currentTarget, s.label, s.time || undefined)
                      }
                      onMouseLeave={hideRowTip}
                      onClick={() => {
                        hideRowTip();
                        onChange({ ...selection, session: s.id });
                      }}
                      onDoubleClick={(e) => {
                        if (s.id === "__new__" && onStartRenameSession) {
                          e.stopPropagation();
                          onStartRenameSession(
                            s.id,
                            s.label === "新对话" ? "" : s.label,
                          );
                        }
                      }}
                      className="flex min-w-0 flex-1 items-center justify-between gap-1.5 text-left"
                    >
                      <span className="truncate text-xs">{s.label}</span>
                      {s.time && (
                        <span className={`shrink-0 text-[10px] ${subTextCls}`}>
                          {s.time}
                        </span>
                      )}
                    </button>
                    {s.id !== "__new__" && <FavoriteButton row={{ harness: h.id, workspace: ws.id, space: ws.label, session: s.id, title: s.label, starred: false, lastUsed: 0 }} />}
                    {s.id === "__new__" && onStartRenameSession && (
                      <button
                        type="button"
                        aria-label="自定义对话名称"
                        title="自定义对话名称"
                        onClick={(e) => {
                          e.stopPropagation();
                          onStartRenameSession(
                            s.id,
                            s.label === "新对话" ? "" : s.label,
                          );
                        }}
                        className={`flex size-5 shrink-0 items-center justify-center rounded opacity-60 transition-opacity hover:opacity-100 ${
                          isLight
                            ? "hover:bg-black/[0.06]"
                            : "hover:bg-white/[0.12]"
                        }`}
                      >
                        <Pencil className="size-2.5" />
                      </button>
                    )}
                    {onDisposeSession && selection.harness !== "webcodex" && (
                      <button
                        type="button"
                        data-testid="session-dispose-btn"
                        data-dispose-action={disposePolicy.action}
                        aria-label={disposePolicy.label}
                        title={disposePolicy.tooltip}
                        onClick={(e) => {
                          e.stopPropagation();
                          onDisposeSession(s.id, disposePolicy.action);
                        }}
                        className={`flex size-5 shrink-0 items-center justify-center rounded transition-opacity ${
                          active || s.id === "__new__"
                            ? "opacity-65 hover:opacity-100"
                            : "opacity-0 group-hover:opacity-75 hover:opacity-100"
                        } ${
                          disposePolicy.action === "delete"
                            ? isLight
                              ? "text-[#64748B] hover:bg-rose-500/12 hover:text-rose-600"
                              : "text-[#94A3B8] hover:bg-rose-500/18 hover:text-rose-400"
                            : isLight
                              ? "text-[#64748B] hover:bg-black/[0.08] hover:text-[#0F172A]"
                              : "text-[#94A3B8] hover:bg-white/[0.14] hover:text-white"
                        }`}
                      >
                        {disposePolicy.action === "delete" ? (
                          <Trash2 className="size-3" />
                        ) : (
                          <Archive className="size-3" />
                        )}
                      </button>
                    )}
                  </div>
                );
              })
            )}
            {visible.length < ws.sessions.length && (
              <button type="button" className="py-2 text-xs" onClick={showMore}>
                加载更多对话（剩余 {ws.sessions.length - visible.length}）
              </button>
            )}
          </div>
        );
      }

      case "model": {
        if (h.models.length === 0) {
          return (
            <div
              className={`rounded-lg border border-dashed p-2 text-[10.5px] leading-relaxed ${dividerCls} ${subTextCls}`}
            >
              <div>
                {h.statusError || h.sourceNote || "未读取到可用模型列表"}
              </div>
            </div>
          );
        }
        const hasProviders = h.models.some((m) => Boolean(m.providerName));
        if (!hasProviders) {
          return (
            <div className="flex flex-col gap-0.5">
              {h.models.map(renderModelRow)}
            </div>
          );
        }
        const groups = new Map<string, ModelDef[]>();
        for (const m of h.models) {
          const g = m.providerName || "默认";
          const list = groups.get(g) ?? [];
          list.push(m);
          groups.set(g, list);
        }
        return (
          <div className="flex flex-col gap-1">
            {Array.from(groups.entries()).map(([prov, list]) => (
              <div key={prov} className="flex flex-col gap-0.5">
                <div
                  className={`px-2 pt-1 text-[9.5px] font-semibold tracking-wide uppercase ${subTextCls}`}
                >
                  {prov}
                </div>
                {list.map(renderModelRow)}
              </div>
            ))}
          </div>
        );
      }

      case "effort":
        if (model.efforts.length === 0) {
          return (
            <div
              className={`rounded-lg border border-dashed p-2 text-[10.5px] leading-relaxed ${dividerCls} ${subTextCls}`}
            >
              当前模型未暴露独立思考等级，将沿用软件默认档位。
            </div>
          );
        }
        const effDisabled = Boolean(effortPolicy?.disabled);
        return (
          <div className="flex flex-col gap-0.5">
            {model.efforts.map((ef) => {
              const active = ef.id === effort.id;
              return (
                <button
                  key={ef.id}
                  type="button"
                  disabled={effDisabled}
                  title={effDisabled ? effortPolicy?.tooltip : undefined}
                  onMouseEnter={(e) =>
                    showRowTipIfTruncated(
                      e.currentTarget,
                      ef.label,
                      ef.note && ef.note !== ef.label ? ef.note : undefined,
                    )
                  }
                  onMouseLeave={hideRowTip}
                  onClick={() => {
                    hideRowTip();
                    if (!effDisabled) {
                      onChange({ ...selection, effort: ef.id });
                    }
                  }}
                  style={active ? tokens.panelActiveRowStyle : undefined}
                  className={`flex w-full flex-col ${itemBase} ${
                    active ? activeItemCls : idleItemCls
                  } ${effDisabled ? "cursor-not-allowed opacity-60" : ""}`}
                >
                  <span className="flex w-full items-center justify-between gap-1">
                    <span className="truncate text-xs">{ef.label}</span>
                    {active && (
                      <Check
                        className="size-3 shrink-0"
                        style={{ color: tokens.accentColor }}
                      />
                    )}
                  </span>
                  {ef.note && ef.note !== ef.label && (
                    <span className={`truncate text-[10px] ${subTextCls}`}>
                      {ef.note}
                    </span>
                  )}
                </button>
              );
            })}
          </div>
        );

      case "permission":
        if (h.permissions.length === 0) {
          return (
            <div
              className={`rounded-lg border border-dashed p-2 text-[10.5px] leading-relaxed ${dividerCls} ${subTextCls}`}
            >
              当前 Harness 使用默认权限策略。
            </div>
          );
        }
        const permDisabled = Boolean(permPolicy?.disabled);
        return (
          <div className="flex flex-col gap-0.5">
            {h.permissions.map((p) => {
              const active = p.id === perm.id;
              return (
                <button
                  key={p.id}
                  type="button"
                  disabled={permDisabled}
                  title={permDisabled ? permPolicy?.tooltip : undefined}
                  onMouseEnter={(e) =>
                    showRowTipIfTruncated(
                      e.currentTarget,
                      p.label,
                      p.note && p.note !== p.label ? p.note : undefined,
                    )
                  }
                  onMouseLeave={hideRowTip}
                  onClick={() => {
                    hideRowTip();
                    if (!permDisabled) {
                      onChange({ ...selection, permission: p.id });
                    }
                  }}
                  style={active ? tokens.panelActiveRowStyle : undefined}
                  className={`flex w-full flex-col ${itemBase} ${
                    active ? activeItemCls : idleItemCls
                  } ${permDisabled ? "cursor-not-allowed opacity-60" : ""}`}
                >
                  <span className="flex items-center gap-1 truncate text-xs">
                    {p.elevated && (
                      <ShieldAlert className="size-3 shrink-0 text-amber-500" />
                    )}
                    <span className="truncate">{p.label}</span>
                  </span>
                  {p.note && p.note !== p.label && (
                    <span className={`truncate text-[10px] ${subTextCls}`}>
                      {p.note}
                    </span>
                  )}
                </button>
              );
            })}
          </div>
        );

      case "skin":
        return (
          <div className="flex flex-col gap-1">
            <div className="flex flex-col gap-0.5">
              {SCHEMES.map((s) => {
                const active = s.id === scheme;
                return (
                  <button
                    key={s.id}
                    type="button"
                    onMouseEnter={(e) =>
                      showRowTipIfTruncated(
                        e.currentTarget,
                        `${s.code.replace("方案 ", "")} · ${s.name}`,
                        s.id === "daylight"
                          ? "温润瓷感表面"
                          : s.id === "liquid"
                            ? "光学液态玻璃折射"
                            : s.id === "linear"
                              ? "Linear 锐利工程"
                              : s.id === "terminal"
                                ? "荧光绿等宽终端"
                                : "同色双阴影浮雕",
                      )
                    }
                    onMouseLeave={hideRowTip}
                    onClick={() => {
                      hideRowTip();
                      onSchemeChange?.(s.id);
                    }}
                    style={active ? tokens.panelActiveRowStyle : undefined}
                    className={`flex w-full flex-col ${itemBase} ${
                      active ? activeItemCls : idleItemCls
                    }`}
                  >
                    <span className="flex w-full items-center justify-between gap-1">
                      <span className="truncate text-xs">
                        {s.code.replace("方案 ", "")} · {s.name}
                      </span>
                      {active && (
                        <Check
                          className="size-3 shrink-0"
                          style={{ color: tokens.accentColor }}
                        />
                      )}
                    </span>
                    <span className={`truncate text-[10px] ${subTextCls}`}>
                      {s.id === "daylight"
                        ? "温润瓷感表面"
                        : s.id === "liquid"
                          ? "光学液态玻璃折射"
                          : s.id === "linear"
                            ? "Linear 锐利工程"
                            : s.id === "terminal"
                              ? "荧光绿等宽终端"
                              : "同色双阴影浮雕"}
                    </span>
                  </button>
                );
              })}
            </div>

            {scheme === "liquid" && onLiquidGlassLowSpecChange && (
              <div
                className={`mt-1 flex items-center justify-between gap-2 border-t px-0.5 pt-1.5 ${dividerCls}`}
              >
                <div className="flex flex-col leading-tight">
                  <span className="text-[10.5px] font-medium">低配降级</span>
                  <span className={`text-[9.5px] ${subTextCls}`}>
                    关闭折射滤镜省 GPU
                  </span>
                </div>
                <button
                  type="button"
                  role="switch"
                  aria-checked={liquidGlassLowSpec}
                  aria-label="液态玻璃低配降级模式"
                  data-testid="liquid-low-spec-toggle"
                  onClick={() => onLiquidGlassLowSpecChange(!liquidGlassLowSpec)}
                  style={
                    liquidGlassLowSpec
                      ? { backgroundColor: tokens.accentColor }
                      : undefined
                  }
                  className={`relative inline-flex h-4 w-7 shrink-0 items-center rounded-full transition-colors ${
                    liquidGlassLowSpec
                      ? ""
                      : isLight
                        ? "bg-black/15"
                        : "bg-white/20"
                  }`}
                >
                  <span
                    className={`inline-block size-3 rounded-full bg-white shadow-sm transition-transform ${
                      liquidGlassLowSpec ? "translate-x-3.5" : "translate-x-0.5"
                    }`}
                  />
                </button>
              </div>
            )}

            {onAllowSelfPickChange && (
              <div
                className={`mt-1 flex items-center justify-between gap-2 border-t px-0.5 pt-1.5 ${dividerCls}`}
              >
                <div className="flex flex-col leading-tight">
                  <span className="text-[10.5px] font-medium">拾取自身窗体</span>
                  <span className={`text-[9.5px] ${subTextCls}`}>
                    默认关闭，防抢下层归属
                  </span>
                </div>
                <button
                  type="button"
                  role="switch"
                  aria-checked={allowSelfPick}
                  aria-label="允许拾取悬浮条自身"
                  data-testid="allow-self-pick-toggle"
                  onClick={() => onAllowSelfPickChange(!allowSelfPick)}
                  style={
                    allowSelfPick
                      ? { backgroundColor: tokens.accentColor }
                      : undefined
                  }
                  className={`relative inline-flex h-4 w-7 shrink-0 items-center rounded-full transition-colors ${
                    allowSelfPick
                      ? ""
                      : isLight
                        ? "bg-black/15"
                        : "bg-white/20"
                  }`}
                >
                  <span
                    className={`inline-block size-3 rounded-full bg-white shadow-sm transition-transform ${
                      allowSelfPick ? "translate-x-3.5" : "translate-x-0.5"
                    }`}
                  />
                </button>
              </div>
            )}

            {selection.harness === "codex" && onCodexBridgeToggle && (
              <div
                className={`mt-1 flex items-center justify-between gap-2 border-t px-0.5 pt-1.5 ${dividerCls}`}
              >
                <div className="flex flex-col leading-tight">
                  <span className="text-[10.5px] font-medium">Codex 实时桥接</span>
                  <span className={`text-[9.5px] ${subTextCls}`}>
                    {codexBridgeActive
                      ? "已在线 · 双向同步"
                      : codexBridgeConfigured
                        ? "已开启 · 重启 Codex 生效"
                        : "默认关闭 · 开启后零焦点双向同步"}
                  </span>
                </div>
                <button
                  type="button"
                  role="switch"
                  aria-checked={codexBridgeConfigured}
                  aria-label="启用 Codex 共享 WebSocket 桥接"
                  data-testid="codex-bridge-toggle"
                  onClick={() => onCodexBridgeToggle(!codexBridgeConfigured)}
                  style={
                    codexBridgeConfigured
                      ? { backgroundColor: tokens.accentColor }
                      : undefined
                  }
                  className={`relative inline-flex h-4 w-7 shrink-0 items-center rounded-full transition-colors ${
                    codexBridgeConfigured
                      ? ""
                      : isLight
                        ? "bg-black/15"
                        : "bg-white/20"
                  }`}
                >
                  <span
                    className={`inline-block size-3 rounded-full bg-white shadow-sm transition-transform ${
                      codexBridgeConfigured ? "translate-x-3.5" : "translate-x-0.5"
                    }`}
                  />
                </button>
              </div>
            )}

            {selection.harness === "antigravity" && onAntigravityBridgeToggle && (
              <div
                className={`mt-1 flex items-center justify-between gap-2 border-t px-0.5 pt-1.5 ${dividerCls}`}
              >
                <div className="flex flex-col leading-tight">
                  <span className="text-[10.5px] font-medium">Antigravity 实时桥接</span>
                  <span className={`text-[9.5px] ${subTextCls}`}>
                    {antigravityBridgeActive
                      ? "已在线 · 全部 6 列双向同步与流式直达"
                      : antigravityBridgeConfigured
                        ? "已开启 · 等待 Sidecar 上线"
                        : "默认关闭 · 启用后免焦直达桌面对话"}
                  </span>
                </div>
                <button
                  type="button"
                  role="switch"
                  aria-checked={antigravityBridgeConfigured}
                  aria-label="启用 Antigravity Plugin Sidecar 桥接"
                  data-testid="antigravity-bridge-toggle"
                  onClick={() => onAntigravityBridgeToggle(!antigravityBridgeConfigured)}
                  style={
                    antigravityBridgeConfigured
                      ? { backgroundColor: tokens.accentColor }
                      : undefined
                  }
                  className={`relative inline-flex h-4 w-7 shrink-0 items-center rounded-full transition-colors ${
                    antigravityBridgeConfigured
                      ? ""
                      : isLight
                        ? "bg-black/15"
                        : "bg-white/20"
                  }`}
                >
                  <span
                    className={`inline-block size-3 rounded-full bg-white shadow-sm transition-transform ${
                      antigravityBridgeConfigured ? "translate-x-3.5" : "translate-x-0.5"
                    }`}
                  />
                </button>
              </div>
            )}

            {selection.harness === "webcodex" && (
              <div
                className={`mt-1 flex items-center justify-between gap-2 border-t px-0.5 pt-1.5 ${dividerCls}`}
              >
                <div className="flex min-w-0 flex-col leading-tight">
                  <span className="text-[10.5px] font-medium">WebCodex-MCP 服务</span>
                  <span className={`truncate text-[9.5px] ${subTextCls}`}>
                    {webcodexBridgeStatus
                      ? `7750 ${webcodexBridgeStatus.serverOnline ? "在线" : "离线"} · 3006 ${webcodexBridgeStatus.proxyOnline ? "在线" : "离线"} · 扩展${webcodexBridgeStatus.extensionConnected ? `已连(${webcodexBridgeStatus.tabCount ?? 0}页)` : "未连"}`
                      : "等待探测 7750 / 3006 / 扩展通道"}
                  </span>
                </div>
                {onWebCodexRestart && (
                  <button
                    type="button"
                    disabled={webcodexRestarting}
                    data-testid="webcodex-bridge-restart"
                    onClick={onWebCodexRestart}
                    style={{ borderColor: tokens.accentColor, color: tokens.accentColor }}
                    className={`flex h-6 shrink-0 items-center gap-1 rounded-lg border px-1.5 text-[10px] font-medium whitespace-nowrap transition-opacity ${
                      webcodexRestarting ? "cursor-wait opacity-50" : "hover:opacity-85"
                    }`}
                  >
                    <RefreshCw
                      className={`size-2.5 shrink-0 ${webcodexRestarting ? "animate-spin" : ""}`}
                    />
                    <span>{webcodexRestarting ? "重启中…" : "一键重启修复"}</span>
                  </button>
                )}
              </div>
            )}

            {(onThemePreferenceChange || onPolarityChange) && (
              <div
                className={`mt-1 flex items-center gap-1 border-t pt-1.5 ${dividerCls}`}
              >
                {(
                  [
                    { id: "light", label: "浅色", icon: Sun, iconCls: "text-amber-400" },
                    { id: "dark", label: "深色", icon: Moon, iconCls: "text-sky-400" },
                    { id: "system", label: "跟随系统", icon: Monitor, iconCls: "text-emerald-400" },
                  ] as const
                ).map((opt) => {
                  const Icon = opt.icon;
                  const active = activeThemePref === opt.id;
                  return (
                    <button
                      key={opt.id}
                      type="button"
                      onClick={() => handleSelectThemePref(opt.id)}
                      style={active ? tokens.panelActiveChipStyle : undefined}
                      className={`flex h-6 flex-1 items-center justify-center gap-0.5 rounded-lg border px-1 text-[10px] whitespace-nowrap transition-colors ${
                        active
                          ? "font-medium"
                          : isLight
                            ? "border-black/[0.08] text-[#475569] hover:bg-black/[0.05]"
                            : "border-white/[0.10] text-[#94A3B8] hover:bg-white/[0.08]"
                      }`}
                    >
                      <Icon className={`size-2.5 shrink-0 ${opt.iconCls}`} />
                      <span>{opt.label}</span>
                    </button>
                  );
                })}
              </div>
            )}
            {onDockEdgeChange && (
              <div
                className={`mt-1.5 flex flex-col gap-1 border-t pt-1.5 ${dividerCls}`}
              >
                <div className="flex items-center justify-between px-0.5 text-[10px]">
                  <span className={subTextCls}>停靠位置</span>
                  {onResetCenter && (
                    <button
                      type="button"
                      onClick={onResetCenter}
                      style={{ color: tokens.accentColor }}
                      className="font-medium hover:underline"
                    >
                      回正中
                    </button>
                  )}
                </div>
                <div className="flex items-center gap-1">
                  {(
                    [
                      { id: "floating", label: "悬浮" },
                      { id: "top", label: "顶" },
                      { id: "bottom", label: "底" },
                      { id: "left", label: "左" },
                      { id: "right", label: "右" },
                    ] as const
                  ).map((ed) => {
                    const active = dockEdge === ed.id;
                    return (
                      <button
                        key={ed.id}
                        type="button"
                        onClick={() => onDockEdgeChange(ed.id)}
                        style={active ? tokens.panelActiveChipStyle : undefined}
                        className={`flex h-6 flex-1 items-center justify-center rounded-lg border px-1 text-[10px] whitespace-nowrap transition-colors ${
                          active
                            ? "font-medium"
                            : isLight
                              ? "border-black/[0.08] text-[#475569] hover:bg-black/[0.05]"
                              : "border-white/[0.10] text-[#94A3B8] hover:bg-white/[0.08]"
                        }`}
                      >
                        {ed.label}
                      </button>
                    );
                  })}
                </div>
              </div>
            )}
          </div>
        );
    }
  };

  const renderHoverTipPortal = () => {
    if (!hoveredRowTip || typeof document === "undefined") return null;
    return createPortal(
      <div
        role="tooltip"
        data-testid="option-hover-full-tip"
        style={{
          left: hoveredRowTip.placement.left,
          ...(hoveredRowTip.placement.placement === "above"
            ? {
                bottom: Math.max(
                  12,
                  Math.round(window.innerHeight - hoveredRowTip.anchorTop + 6),
                ),
              }
            : {
                top: Math.max(12, Math.round(hoveredRowTip.anchorBottom + 6)),
              }),
          maxWidth: 320,
        }}
        className={`pointer-events-none fixed z-[95] flex flex-col gap-0.5 px-2.5 py-1.5 text-xs leading-snug ${hoverCardCls}`}
      >
        <span className="font-medium break-words">{hoveredRowTip.title}</span>
        {hoveredRowTip.subtitle && (
          <span className={`text-[10.5px] break-words ${subTextCls}`}>
            {hoveredRowTip.subtitle}
          </span>
        )}
      </div>,
      document.body,
    );
  };

  /* ===== VERTICAL ORIENTATION: 2-Level Compact Header Rail + On-Hover Flyout Sub-Panel ===== */
  if (orientation === "vertical") {
    const summaryMap: Record<SectionKey, string> = {
      harness: h.name,
      workspace: ws.label,
      session: sess.label,
      model: model.label,
      effort: effort.label,
      permission: perm.label,
      skin: `${activeSchemeMeta.name}`,
    };

    const countMap: Partial<Record<SectionKey, number>> = {
      workspace: h.workspaces.length,
      session: ws.sessions.length,
    };

    const rawFlyoutSide: DockSide =
      dockSide === "right" &&
      railRectState &&
      typeof window !== "undefined" &&
      railRectState.left < 268 &&
      window.innerWidth - railRectState.right >= 268
        ? "left"
        : dockSide;

    const flyoutPosCls =
      rawFlyoutSide === "right" ? "right-full mr-2" : "left-full ml-2";
    const bridgePosCls =
      rawFlyoutSide === "right" ? "-right-5 w-6" : "-left-5 w-6";

    // Align Level-2's FIRST option row horizontally with the hovered Level-1 header row (shortest cursor path!)
    // Level-2 has 2.5px accent strip + 6px top padding = 8.5px above Option #1, so top = hoveredRowTop - 8px puts Option #1 dead-level.
    const estHeightMap: Record<SectionKey, number> = {
      harness: 180,
      workspace: 240,
      session: 300,
      model: 340,
      effort: 220,
      permission: 240,
      skin: 340,
    };
    const estH =
      measuredFlyoutHeight ?? (hoveredSection ? estHeightMap[hoveredSection] : 220);
    const railTop = railRectState?.top ?? 0;
    const viewportH =
      typeof window !== "undefined" ? window.innerHeight : 900;
    const flyoutLayout = computeVerticalFlyoutLayout({
      hoveredRowTop,
      railTop,
      viewportHeight: viewportH,
      flyoutHeight: estH,
    });

    const activateHeader = (
      key: SectionKey,
      btnEl: HTMLButtonElement | null,
    ) => {
      cancelScheduledClose();
      if (btnEl && railRef.current) {
        const railRect = railRef.current.getBoundingClientRect();
        const btnRect = btnEl.getBoundingClientRect();
        setHoveredRowTop(Math.round(btnRect.top - railRect.top));
      }
      setHoveredSection(key);
    };

    return (
      <div
        ref={railRef}
        data-harness={selection.harness}
        onMouseEnter={cancelScheduledClose}
        onMouseLeave={scheduleClose}
        className="relative flex items-end"
      >
        {/* Level 2: Outer wrapper has NO overflow-hidden so the hover bridge spans the gap cleanly (#14) */}
        {hoveredSection && (
          <div
            data-atp-hit="popup"
            data-flyout-section={hoveredSection}
            onMouseEnter={cancelScheduledClose}
            onMouseLeave={scheduleClose}
            style={{ top: `${flyoutLayout.top}px` }}
            className={`animate-panel absolute z-50 ${flyoutPosCls}`}
            role="menu"
            aria-label={`${SECTION_TITLES[hoveredSection]} 二级选项面板`}
          >
            {/* Unclipped hover bridge spanning the gap between Level-1 header rail and Level-2 flyout (#14) */}
            <div
              aria-hidden="true"
              data-testid="flyout-hover-bridge"
              onMouseEnter={cancelScheduledClose}
              className={`absolute -top-2 -bottom-2 ${bridgePosCls}`}
            />
            <div
              ref={flyoutRef}
              style={{
                ...(scheme === "liquid" ? {} : tokens.shellStyle),
                maxHeight: `${flyoutLayout.maxHeight}px`,
              }}
              className={`flex w-[252px] flex-col overflow-hidden ${shellCls}`}
            >
              <div
                className="h-[2.5px] w-full shrink-0"
                style={tokens.topStripStyle}
              />
              {/* Option #1 begins immediately at the top so it sits on the exact same row as the hovered header */}
              <div
                onScroll={hoveredSection === "session" ? scrollSessions : hideRowTip}
                className={`flex-1 overflow-y-auto p-1.5 ${
                  isLight ? "atp-scroll-light" : "atp-scroll-dark"
                }`}
              >
                {renderSectionList(hoveredSection)}
              </div>
              <div
                className={`flex h-6 shrink-0 items-center justify-between border-t px-2.5 text-[10px] ${dividerCls} ${subTextCls}`}
              >
                <span className="flex items-center gap-1 font-medium">
                  {hoveredSection === "skin" && (
                    <Palette
                      className="size-2.5"
                      style={{ color: tokens.accentColor }}
                    />
                  )}
                  <span>{SECTION_TITLES[hoveredSection]}</span>
                  {renderSyncBadge(hoveredSection, syncPolicyFor(hoveredSection))}
                </span>
                {countMap[hoveredSection] !== undefined && (
                  <span>共 {countMap[hoveredSection]} 项</span>
                )}
              </div>
            </div>
          </div>
        )}

        {/* Level 1: Compact Single-Column Header Buttons Only */}
        <div
          data-atp-hit="popup"
          style={scheme === "liquid" ? undefined : tokens.shellStyle}
          className={`animate-panel flex w-[188px] flex-col overflow-hidden ${shellCls}`}
          role="dialog"
          aria-label="竖版 7 项表头菜单"
        >
          <div
            className="h-[2.5px] w-full shrink-0"
            style={tokens.topStripStyle}
          />
          <div
            className={`flex h-8.5 shrink-0 items-center justify-between border-b px-2.5 ${dividerCls}`}
          >
            <div className="flex min-w-0 items-center gap-1.5">
              <CompanyLogo
                id={selection.harness}
                className="size-3.5 shrink-0"
              />
              <span className="truncate text-[11.5px] font-semibold">
                快捷设置
              </span>
            </div>
            <button
              type="button"
              onClick={onClose}
              className={`flex h-5.5 shrink-0 items-center gap-0.5 rounded-md px-1.5 text-[10.5px] font-medium whitespace-nowrap transition-colors ${
                isLight
                  ? "text-[#475569] hover:bg-black/[0.06] hover:text-[#0F172A]"
                  : "text-[#9CA3B2] hover:bg-white/[0.10] hover:text-white"
              }`}
            >
              {dockSide === "left" ? (
                <>
                  <ChevronLeft className="size-3" />
                  <span>收起</span>
                </>
              ) : (
                <>
                  <span>收起</span>
                  <ChevronRight className="size-3" />
                </>
              )}
            </button>
          </div>

          <div className="flex flex-col gap-0.5 p-1.5">
            {SECTION_ORDER.map((key) => {
              const active = hoveredSection === key;
              return (
                <button
                  key={key}
                  type="button"
                  data-header-section={key}
                  onMouseEnter={(e) => activateHeader(key, e.currentTarget)}
                  onClick={(e) => {
                    if (hoveredSection === key) {
                      setHoveredSection(null);
                    } else {
                      activateHeader(key, e.currentTarget);
                    }
                  }}
                  style={active ? tokens.panelActiveRowStyle : undefined}
                  className={`flex w-full items-center justify-between gap-1.5 ${itemBase} py-1.5 ${
                    active ? activeItemCls : idleItemCls
                  }`}
                >
                  {dockSide === "right" && (
                    <ChevronLeft
                      className={`size-3 shrink-0 transition-opacity ${
                        active ? "opacity-100" : "opacity-45"
                      }`}
                    />
                  )}
                  <div className="flex min-w-0 flex-1 flex-col">
                    <span className="flex items-center justify-between gap-1 text-[11.5px] font-semibold leading-tight">
                      <span className="flex items-center gap-1 truncate">
                        <span>{SECTION_TITLES[key]}</span>
                        {countMap[key] !== undefined && (
                          <span
                            className={`rounded px-1 text-[9.5px] font-normal ${
                              isLight
                                ? "bg-black/[0.06] text-[#64748B]"
                                : "bg-white/[0.08] text-[#94A3B8]"
                            }`}
                          >
                            {countMap[key]}
                          </span>
                        )}
                      </span>
                      {renderSyncBadge(key, syncPolicyFor(key))}
                    </span>
                    <span className={`truncate text-[10.5px] ${subTextCls}`}>
                      {summaryMap[key]}
                    </span>
                  </div>
                  {dockSide === "left" && (
                    <ChevronRight
                      className={`size-3 shrink-0 transition-opacity ${
                        active ? "opacity-100" : "opacity-45"
                      }`}
                    />
                  )}
                </button>
              );
            })}
          </div>

          <div
            className={`flex items-center justify-between gap-1.5 border-t px-2.5 py-1.5 text-[10px] ${dividerCls} ${subTextCls}`}
          >
            <span className="truncate">
              {syncing
                ? "正在同步…"
                : syncStatusText?.trim()
                  ? syncStatusText
                  : `悬停任意表头向${dockSide === "right" ? "左" : "右"}展开选项`}
            </span>
          </div>
        </div>
        {renderHoverTipPortal()}
      </div>
    );
  }

  /* ===== HORIZONTAL ORIENTATION: 7 Parallel Scrollable Columns (6 Config + 7th Skin) ===== */
  return (
    <div
      data-atp-hit="popup"
      data-harness={selection.harness}
      style={scheme === "liquid" ? undefined : tokens.shellStyle}
      className={`animate-panel w-full overflow-hidden ${shellCls}`}
      role="dialog"
      aria-label="横向 7 列级联配置面板"
    >
      {/* Brand Accent Top Hairline */}
      <div className="h-[2.5px] w-full" style={tokens.topStripStyle} />
      <div
        className={`overflow-x-auto ${
          isLight ? "atp-scroll-light" : "atp-scroll-dark"
        }`}
      >
        <div
          className={`grid min-w-[860px] grid-cols-[minmax(108px,1fr)_minmax(110px,1fr)_minmax(118px,1.05fr)_minmax(116px,1fr)_minmax(96px,0.88fr)_minmax(110px,0.95fr)_minmax(176px,1.45fr)] divide-x ${dividerCls}`}
        >
          {SECTION_ORDER.map((key) => (
            <div key={key} className="flex flex-col p-2">
              <div className={`flex items-center justify-between gap-1 px-2 pb-1.5 ${colHeaderCls}`}>
                <span className="flex items-center gap-1">
                  {key === "skin" && (
                    <Palette
                      className="size-3"
                      style={{ color: tokens.accentColor }}
                    />
                  )}
                  <span>{SECTION_TITLES[key]}</span>
                </span>
                {renderSyncBadge(key, syncPolicyFor(key))}
              </div>
              <div
                onScroll={key === "session" ? scrollSessions : hideRowTip}
                className={`max-h-[288px] overflow-y-auto ${
                  isLight ? "atp-scroll-light" : "atp-scroll-dark"
                }`}
              >
                {renderSectionList(key)}
              </div>
            </div>
          ))}
        </div>
      </div>

      {/* Footer breadcrumb + fold button */}
      <div
        className={`flex items-center justify-between gap-2 border-t px-3 py-1.5 text-[11px] ${dividerCls}`}
      >
        <div className="flex min-w-0 flex-wrap items-center gap-1.5">
          <CompanyLogo id={selection.harness} className="size-3.5 shrink-0" />
          <span className="font-medium">{h.name}</span>
          <span className="opacity-40">/</span>
          <span className="truncate">{ws.label}</span>
          <span className="opacity-40">/</span>
          <span className="truncate">{model.label}</span>
          <span className="opacity-40">/</span>
          <span className="font-medium">{effort.label}</span>
          <span className="opacity-40">/</span>
          <span className={perm.elevated ? "font-medium text-amber-500" : ""}>
            {perm.label}
          </span>
          <span className="opacity-40">/</span>
          <span className="opacity-80">{activeSchemeMeta.name}</span>
          {(syncing || syncStatusText?.trim()) && (
            <>
              <span className="opacity-40">·</span>
              <span className={`truncate text-[10px] ${subTextCls}`}>
                {syncing ? "正在同步…" : syncStatusText}
              </span>
            </>
          )}
        </div>

        <button
          type="button"
          onClick={onClose}
          className={`flex h-6 shrink-0 items-center gap-1 rounded-lg px-2 text-[11px] font-medium whitespace-nowrap transition-colors ${
            isLight
              ? "text-[#475569] hover:bg-black/[0.06] hover:text-[#0F172A]"
              : "text-[#9CA3B2] hover:bg-white/[0.10] hover:text-white"
          }`}
        >
          <ChevronUp className="size-3.5" />
          <span>收起</span>
        </button>
      </div>
      {renderHoverTipPortal()}
    </div>
  );
};
