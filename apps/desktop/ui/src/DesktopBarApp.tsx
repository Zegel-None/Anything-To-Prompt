import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  HARNESS_LIST,
  HARNESS_MATRIX,
  INITIAL_MESSAGES,
  PICK_POOL_12,
  makeDefaultSelection,
  makeEmptyLiveHarnessDef,
  resolveSelectionLabels,
  type CommandSelection,
  type CompanyHarnessId,
  type DockSide,
  type HarnessMatrixDef,
  type SchemeId,
  type ThemePolarity,
  type ThemePreference,
} from "./commandMatrix";
import type { ChatTurn, PickAttachment } from "./harnesses";
import {
  DEFAULT_MOTION_PARAMS,
  type BarOrientation,
  type DockEdge,
  type DockMotionParams,
} from "./motionConfig";
import {
  DockMotionShell,
  type AnchorOffset,
  type TriggerReason,
} from "./components/DockMotionShell";
import {
  SchemeHorizontalBar,
  SchemeVerticalDock,
} from "./components/FourSchemes";
import { HarnessRuntime } from "./components/HarnessRuntime";
import { LiquidGlassSvgDefs } from "./components/LiquidGlassSvgDefs";
import {
  cancelHarnessTurn,
  createHarnessSession,
  detectRuntimeEnvironments,
  focusBarWindow,
  fromBackendHarness,
  getActiveHarness,
  getAppSettings,
  getHarnessProfiles,
  getMonitorMetrics,
  isTauriRuntime,
  listenTauriEvent,
  loadHarnessAvailability,
  loadHarnessLiveMatrix,
  loadHarnessMessages,
  loadHarnessSessionState,
  pickWorkspaceFolder,
  registerHarnessWorkspace,
  reportBarDiagnostic,
  reportCapsulesCount,
  saveHarnessProfile,
  sendHarnessPrompt,
  setActiveHarness,
  setBarHitRects,
  setBarVisibilityState,
  syncHarnessPrefs,
  updateAppSettings,
  type DetectedRuntimeEnvironmentsDto,
  type HarnessAvailabilityDto,
  type HarnessConnectionProfileDto,
  type HarnessStreamEventPayload,
  type MonitorMetricsDip,
  type PickCapturedPayload,
} from "./tauriBridge";
import {
  HIT_RECT_SYNC_DELAYS_MS,
  clampAnchorOffsetToViewport,
  collectActiveHitRectsFromSpecs,
  enforceEdgeRule,
  matchSessionModelAndEffort,
  normalizeTaskbarInsets,
  resolveDockEdgeChange,
  resolveExternalDockEdge,
  resolveNextLockedOpenOnExpand,
  resolveOrientationSwitch,
  shouldPushHitRects,
  type RawHitElementSpec,
  type TaskbarInsetsDip,
} from "./dockStateLogic";

const PREFS_STORAGE_KEY = "atp.desktop.bar.prefs.v1";

interface PersistedPrefs {
  scheme: SchemeId;
  themePreference: ThemePreference;
  orientation: BarOrientation;
  edge: DockEdge;
  horizontalWidth: number;
  verticalWidth: number;
  verticalHeight: number;
  anchorOffset: AnchorOffset;
  pinned: boolean;
  hideBarDuringPick: boolean;
  liquidGlassLowSpec: boolean;
  harness: CompanyHarnessId;
}

const DEFAULT_PREFS: PersistedPrefs = {
  scheme: "liquid",
  themePreference: "system",
  orientation: "horizontal",
  edge: "bottom",
  horizontalWidth: 640,
  verticalWidth: 380,
  verticalHeight: 540,
  anchorOffset: { x: 0, y: 0 },
  pinned: false,
  hideBarDuringPick: false,
  liquidGlassLowSpec: false,
  harness: "antigravity",
};

const DEFAULT_TASKBAR_INSETS: TaskbarInsetsDip = {
  top: 0,
  bottom: DEFAULT_MOTION_PARAMS.taskbarHeightPx,
  left: 0,
  right: 0,
};

function loadPersistedPrefs(): PersistedPrefs {
  try {
    const raw = window.localStorage.getItem(PREFS_STORAGE_KEY);
    if (!raw) return DEFAULT_PREFS;
    const parsed = JSON.parse(raw) as Partial<PersistedPrefs>;
    const orientation: BarOrientation =
      parsed.orientation === "vertical" ? "vertical" : "horizontal";
    const rawEdge: DockEdge =
      parsed.edge === "floating" ||
      parsed.edge === "top" ||
      parsed.edge === "bottom" ||
      parsed.edge === "left" ||
      parsed.edge === "right"
        ? parsed.edge
        : DEFAULT_PREFS.edge;
    const edge = enforceEdgeRule(orientation, rawEdge);
    const scheme: SchemeId =
      parsed.scheme === "daylight" ||
      parsed.scheme === "liquid" ||
      parsed.scheme === "linear" ||
      parsed.scheme === "terminal" ||
      parsed.scheme === "neumorphism"
        ? parsed.scheme
        : DEFAULT_PREFS.scheme;
    const themePreference: ThemePreference =
      parsed.themePreference === "light" ||
      parsed.themePreference === "dark" ||
      parsed.themePreference === "system"
        ? parsed.themePreference
        : DEFAULT_PREFS.themePreference;
    const harness: CompanyHarnessId =
      parsed.harness === "antigravity" ||
      parsed.harness === "codex" ||
      parsed.harness === "deepseek" ||
      parsed.harness === "claude"
        ? parsed.harness
        : DEFAULT_PREFS.harness;
    return {
      scheme,
      themePreference,
      orientation,
      edge,
      horizontalWidth:
        typeof parsed.horizontalWidth === "number"
          ? Math.max(440, Math.min(920, parsed.horizontalWidth))
          : DEFAULT_PREFS.horizontalWidth,
      verticalWidth:
        typeof parsed.verticalWidth === "number"
          ? Math.max(300, Math.min(560, parsed.verticalWidth))
          : DEFAULT_PREFS.verticalWidth,
      verticalHeight:
        typeof parsed.verticalHeight === "number"
          ? Math.max(320, Math.min(860, parsed.verticalHeight))
          : DEFAULT_PREFS.verticalHeight,
      anchorOffset:
        parsed.anchorOffset &&
        typeof parsed.anchorOffset.x === "number" &&
        typeof parsed.anchorOffset.y === "number"
          ? parsed.anchorOffset
          : { x: 0, y: 0 },
      pinned: Boolean(parsed.pinned),
      hideBarDuringPick: Boolean(parsed.hideBarDuringPick),
      liquidGlassLowSpec: Boolean(parsed.liquidGlassLowSpec),
      harness,
    };
  } catch {
    return DEFAULT_PREFS;
  }
}

export function DesktopBarApp() {
  const initial = useMemo(() => loadPersistedPrefs(), []);
  const tauriMode = useMemo(() => isTauriRuntime(), []);

  const [scheme, setScheme] = useState<SchemeId>(initial.scheme);
  const [themePreference, setThemePreference] = useState<ThemePreference>(
    initial.themePreference,
  );
  const [systemDark, setSystemDark] = useState<boolean>(() =>
    typeof window !== "undefined" && typeof window.matchMedia === "function"
      ? window.matchMedia("(prefers-color-scheme: dark)").matches
      : false,
  );
  const [orientation, setOrientation] = useState<BarOrientation>(
    initial.orientation,
  );
  const [edge, setEdge] = useState<DockEdge>(initial.edge);
  const [horizontalWidth, setHorizontalWidth] = useState<number>(
    initial.horizontalWidth,
  );
  const [verticalWidth, setVerticalWidth] = useState<number>(
    initial.verticalWidth,
  );
  const [verticalHeight, setVerticalHeight] = useState<number>(
    initial.verticalHeight,
  );
  const [anchorOffset, setAnchorOffset] = useState<AnchorOffset>(
    initial.anchorOffset,
  );
  const [pinned, setPinned] = useState<boolean>(initial.pinned);
  const [hideBarDuringPick, setHideBarDuringPick] = useState<boolean>(
    initial.hideBarDuringPick,
  );
  const [liquidGlassLowSpec, setLiquidGlassLowSpec] = useState<boolean>(
    initial.liquidGlassLowSpec,
  );
  const [expanded, setExpanded] = useState<boolean>(true);
  const [lockedOpen, setLockedOpen] = useState<boolean>(true);
  const [panelOpen, setPanelOpen] = useState<boolean>(false);
  const [nativePickerOpen, setNativePickerOpen] = useState<boolean>(false);
  const [interacting, setInteracting] = useState<boolean>(false);
  const [taskbarInsets, setTaskbarInsets] = useState<TaskbarInsetsDip>(
    DEFAULT_TASKBAR_INSETS,
  );
  const [workspaceModalOpen, setWorkspaceModalOpen] = useState<boolean>(false);
  const [workspaceModalHint, setWorkspaceModalHint] = useState<string>("");
  const [workspacePathInput, setWorkspacePathInput] = useState<string>("");

  const initialLiveCatalog = useMemo<
    Partial<Record<CompanyHarnessId, HarnessMatrixDef>>
  >(() => {
    if (!tauriMode) return {};
    const empty: Partial<Record<CompanyHarnessId, HarnessMatrixDef>> = {};
    for (const hid of HARNESS_LIST) {
      empty[hid] = makeEmptyLiveHarnessDef(hid);
    }
    return empty;
  }, [tauriMode]);

  const [liveCatalog, setLiveCatalog] = useState<
    Partial<Record<CompanyHarnessId, HarnessMatrixDef>>
  >(initialLiveCatalog);
  const [availability, setAvailability] = useState<
    Partial<Record<CompanyHarnessId, HarnessAvailabilityDto>>
  >({});
  const [profiles, setProfiles] = useState<
    Partial<Record<CompanyHarnessId, HarnessConnectionProfileDto>>
  >({});
  const [detectedEnv, setDetectedEnv] =
    useState<DetectedRuntimeEnvironmentsDto | null>(null);
  const [syncStatusText, setSyncStatusText] = useState<string>("");
  const [syncing, setSyncing] = useState<boolean>(false);
  const workspacePathsRef = useRef<
    Record<CompanyHarnessId, Record<string, string>>
  >({
    antigravity: {},
    codex: {},
    deepseek: {},
    claude: {},
  });

  const [selection, setSelection] = useState<CommandSelection>(() =>
    makeDefaultSelection(initial.harness, initialLiveCatalog),
  );
  const [messages, setMessages] = useState<ChatTurn[]>(() =>
    tauriMode ? [] : [...INITIAL_MESSAGES],
  );
  const [picks, setPicks] = useState<PickAttachment[]>(() =>
    tauriMode ? [] : PICK_POOL_12.slice(0, 2),
  );
  const [isRunning, setIsRunning] = useState<boolean>(false);
  const [unreadCount, setUnreadCount] = useState<number>(0);

  const stageRef = useRef<HTMLDivElement>(null);
  const activeTurnIdRef = useRef<string | null>(null);
  const activeAssistantMsgIdRef = useRef<string | null>(null);
  const expandedRef = useRef<boolean>(expanded);
  const lockedOpenRef = useRef<boolean>(lockedOpen);
  const orientationRef = useRef<BarOrientation>(orientation);
  const edgeRef = useRef<DockEdge>(edge);
  const anchorOffsetRef = useRef<AnchorOffset>(anchorOffset);
  const horizontalWidthRef = useRef<number>(horizontalWidth);
  const verticalWidthRef = useRef<number>(verticalWidth);
  const verticalHeightRef = useRef<number>(verticalHeight);
  const pinnedRef = useRef<boolean>(pinned);
  const nativePickerOpenRef = useRef<boolean>(nativePickerOpen);
  const interactingRef = useRef<boolean>(
    interacting || workspaceModalOpen || nativePickerOpen,
  );
  const draggingRef = useRef<boolean>(false);
  const selectionRef = useRef<CommandSelection>(selection);
  const liveCatalogRef = useRef(liveCatalog);
  const lastLifecycleSeqRef = useRef<number>(0);
  const visSyncSeqRef = useRef<number>(0);
  const syncTimerRef = useRef<number | undefined>(undefined);
  const heightSyncTimerRef = useRef<number | undefined>(undefined);
  const lastHitSignatureRef = useRef<string>("__init__");
  const pickSeqRef = useRef<number>(1);
  const leaveFallbackTimerRef = useRef<number | undefined>(undefined);
  const lastVisReasonRef = useRef<string>("init");
  // The bar boots before any catalog exists, so its session slot starts as `__new__`. Without this
  // marker it would stay there forever while the panel highlighted the newest conversation, and the
  // first send would land in a session the user never picked.
  const sessionChosenRef = useRef<boolean>(false);

  expandedRef.current = expanded;
  lockedOpenRef.current = lockedOpen;
  orientationRef.current = orientation;
  edgeRef.current = edge;
  anchorOffsetRef.current = anchorOffset;
  horizontalWidthRef.current = horizontalWidth;
  verticalWidthRef.current = verticalWidth;
  verticalHeightRef.current = verticalHeight;
  pinnedRef.current = pinned;
  nativePickerOpenRef.current = nativePickerOpen;
  interactingRef.current =
    interacting || workspaceModalOpen || nativePickerOpen;
  selectionRef.current = selection;
  liveCatalogRef.current = liveCatalog;

  // Enable transparent desktop root CSS
  useEffect(() => {
    document.documentElement.dataset.atpDesktop = "1";
    return () => {
      delete document.documentElement.dataset.atpDesktop;
    };
  }, []);

  // Follow system color scheme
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

  // Persist user preferences cleanly
  useEffect(() => {
    try {
      const payload: PersistedPrefs = {
        scheme,
        themePreference,
        orientation,
        edge,
        horizontalWidth,
        verticalWidth,
        verticalHeight,
        anchorOffset,
        pinned,
        hideBarDuringPick,
        liquidGlassLowSpec,
        harness: selection.harness,
      };
      window.localStorage.setItem(PREFS_STORAGE_KEY, JSON.stringify(payload));
    } catch {
      // ignore storage quota errors
    }
  }, [
    scheme,
    themePreference,
    orientation,
    edge,
    horizontalWidth,
    verticalWidth,
    verticalHeight,
    anchorOffset,
    pinned,
    hideBarDuringPick,
    liquidGlassLowSpec,
    selection.harness,
  ]);

  // Report live interactive hit rects to Rust 60Hz click-through controller.
  // Strictly gated on `expandedRef.current` so collapsing immediately drops `"window"` / `"popup"`
  // rects (`WS_EX_TRANSPARENT=True` across desktop) while preserving any docked `"edge"` handle.
  const reportHitRectsNow = useCallback(() => {
    if (!tauriMode) return;
    const nodes = document.querySelectorAll<HTMLElement>("[data-atp-hit]");
    const specs: RawHitElementSpec[] = [];
    nodes.forEach((el) => {
      const cs = window.getComputedStyle(el);
      const r = el.getBoundingClientRect();
      specs.push({
        kind: el.dataset.atpHit,
        display: cs.display,
        visibility: cs.visibility,
        pointerEvents: cs.pointerEvents,
        left: r.left,
        top: r.top,
        width: r.width,
        height: r.height,
      });
    });

    const rects = collectActiveHitRectsFromSpecs(specs, expandedRef.current, {
      dockEdge: edgeRef.current,
      stageWidth: window.innerWidth,
      stageHeight: window.innerHeight,
    });
    const decision = shouldPushHitRects(rects, lastHitSignatureRef.current);
    if (decision.push) {
      lastHitSignatureRef.current = decision.nextSignature;
      void setBarHitRects(rects);
    }
  }, [tauriMode]);

  const collapseBar = useCallback(
    (reason: string, opts?: { unpin?: boolean }) => {
      if (leaveFallbackTimerRef.current) {
        window.clearTimeout(leaveFallbackTimerRef.current);
        leaveFallbackTimerRef.current = undefined;
      }
      lastVisReasonRef.current = reason;
      if (opts?.unpin) {
        setPinned(false);
      }
      // Always reset settings menu panel on bar close while preserving chosen selections (#12)
      setPanelOpen(false);
      setLockedOpen(false);
      setExpanded(false);
    },
    [],
  );

  // Sync bar visibility AND pinned state back to Rust with a monotonic sequence number so Ctrl hook,
  // OutsideClick guard & Z-order topmost guard stay 100% in sync (never clobbered by slow earlier IPC).
  // Also blur any focused input when collapsing so stale DOM focus never blocks subsequent hover-peek retract.
  useEffect(() => {
    expandedRef.current = expanded;
    pinnedRef.current = pinned;
    if (!expanded && typeof document !== "undefined") {
      const ae = document.activeElement as HTMLElement | null;
      if (ae && typeof ae.blur === "function") ae.blur();
    }
    if (!tauriMode) return;
    visSyncSeqRef.current += 1;
    void setBarVisibilityState(
      expanded,
      pinned,
      visSyncSeqRef.current,
      lastVisReasonRef.current,
    );
    reportHitRectsNow();
  }, [expanded, pinned, reportHitRectsNow, tauriMode]);

  // Query real Windows monitor / taskbar metrics on mount
  useEffect(() => {
    if (!tauriMode) return;
    let alive = true;
    void getMonitorMetrics().then((m) => {
      if (!alive || !m) return;
      setTaskbarInsets(
        normalizeTaskbarInsets(m, DEFAULT_MOTION_PARAMS.taskbarHeightPx),
      );
    });
    return () => {
      alive = false;
    };
  }, [tauriMode]);

  // Hydrate active harness, availability, saved profiles, backend settings & runtime environment scan on startup
  useEffect(() => {
    if (!tauriMode) return;
    let alive = true;
    void Promise.all([
      getActiveHarness(),
      loadHarnessAvailability(),
      getHarnessProfiles(),
      detectRuntimeEnvironments(),
      getAppSettings(),
    ]).then(([hid, avail, profs, env, settings]) => {
      if (!alive) return;
      setAvailability(avail);
      setProfiles(profs);
      if (env) setDetectedEnv(env);
      if (settings?.config) {
        if (typeof settings.config.hideBarDuringPick === "boolean") {
          setHideBarDuringPick(settings.config.hideBarDuringPick);
        }
        if (
          typeof settings.config.verticalHeight === "number" &&
          settings.config.verticalHeight >= 320 &&
          settings.config.verticalHeight <= 860
        ) {
          setVerticalHeight(settings.config.verticalHeight);
        }
      }
      if (hid) {
        setSelection((prev) =>
          prev.harness === hid
            ? prev
            : makeDefaultSelection(hid, initialLiveCatalog),
        );
      }
    });
    return () => {
      alive = false;
    };
  }, [initialLiveCatalog, tauriMode]);

  const refreshActiveHarness = useCallback(
    async (hid: CompanyHarnessId, preferredWorkspace?: string) => {
      if (!tauriMode) return;
      const [live, avail] = await Promise.all([
        loadHarnessLiveMatrix(hid),
        loadHarnessAvailability(),
      ]);
      setAvailability(avail);
      workspacePathsRef.current[hid] = live.workspacePaths;
      setLiveCatalog((prev) => ({ ...prev, [hid]: live.def }));
      if (live.def.sourceNote) {
        setSyncStatusText(live.def.sourceNote);
      }
      setSelection((prev) => {
        if (prev.harness !== hid) return prev;
        const targetWsId = preferredWorkspace || prev.workspace;
        const ws =
          live.def.workspaces.find((w) => w.id === targetWsId) ??
          live.def.workspaces[0];
        const sess =
          ws?.sessions.find((s) => s.id === prev.session) ?? ws?.sessions[0];
        // No explicit choice yet and the catalog now knows real conversations: adopt the newest one,
        // which is what the sidebar was already showing.
        const adoptNewest =
          !sessionChosenRef.current &&
          (!prev.session || prev.session === "__new__") &&
          Boolean(sess?.id);
        if (adoptNewest) sessionChosenRef.current = true;
        const model =
          live.def.models.find((m) => m.id === prev.model) ??
          (live.defaultModel
            ? live.def.models.find((m) => m.id === live.defaultModel)
            : undefined) ??
          live.def.models[0];
        const effort =
          model?.efforts.find((e) => e.id === prev.effort) ??
          (live.defaultEffort
            ? model?.efforts.find((e) => e.id === live.defaultEffort)
            : undefined) ??
          model?.efforts.find((e) => e.id === model.defaultEffort) ??
          model?.efforts[0];
        const perm =
          live.def.permissions.find((p) => p.id === prev.permission) ??
          live.def.permissions.find((p) => p.id === live.def.defaultPermission) ??
          live.def.permissions[0];
        return {
          harness: hid,
          workspace: ws?.id ?? "",
          session: adoptNewest
            ? sess!.id
            : prev.session === "__new__"
              ? "__new__"
              : (sess?.id ?? "__new__"),
          model: model?.id ?? "",
          effort: effort?.id ?? "",
          permission: perm?.id ?? "",
        };
      });
    },
    [tauriMode],
  );

  // Load live catalog (workspaces / conversations / models / efforts / permissions) whenever harness changes
  useEffect(() => {
    if (!tauriMode) return;
    const hid = selection.harness;
    void setActiveHarness(hid);
    void refreshActiveHarness(hid);
  }, [selection.harness, refreshActiveHarness, tauriMode]);

  // Re-read the live per-session model/effort/mode.
  //
  // Reading only when the selected session changes is not enough: the model and reasoning effort
  // are edited from Codex's own window, and without a re-read the bar keeps showing whatever it saw
  // when the session was first opened. `state_5.sqlite` already holds the new value, so the fix is
  // to ask again - on expand, on window focus, and on a slow tick while the bar is open.
  const refreshSessionState = useCallback(
    (hid: CompanyHarnessId, sid: string, alive?: () => boolean) => {
      void loadHarnessSessionState(hid, sid).then((st) => {
        if (alive && !alive()) return;
        if (!st) return;
        if (st.sourceNote) setSyncStatusText(st.sourceNote);
        const catalogModels = liveCatalogRef.current[hid]?.models ?? [];
        void reportBarDiagnostic(
          "diag",
          `[DSH-SESSION-UI] harness=${hid} session=${sid} incoming_model=${st.model ?? "none"} incoming_effort=${st.effort ?? "none"} incoming_mode=${st.mode ?? "none"} catalog_models=${catalogModels.length}`,
        );
        setSelection((prev) => {
          if (prev.harness !== hid) return prev;
          const matched = matchSessionModelAndEffort(
            catalogModels,
            st.model,
            st.effort,
            prev.model,
            prev.effort,
          );
          const nextPerm = st.mode?.trim() || prev.permission;
          if (
            matched.model === prev.model &&
            matched.effort === prev.effort &&
            nextPerm === prev.permission
          ) {
            return prev;
          }
          return {
            ...prev,
            model: matched.model,
            effort: matched.effort,
            permission: nextPerm,
          };
        });
      });
    },
    [],
  );

  // Load external messages & real per-session model/effort/mode whenever active session changes
  useEffect(() => {
    if (!tauriMode) return;
    let alive = true;
    const hid = selection.harness;
    const sid = selection.session;
    refreshSessionState(hid, sid, () => alive);
    if (!sid || sid === "__new__") {
      setMessages([]);
      return () => {
        alive = false;
      };
    }
    void loadHarnessMessages(hid, sid).then((rows) => {
      if (!alive || !rows) return;
      setMessages(rows);
    });
    return () => {
      alive = false;
    };
  }, [selection.harness, selection.session, tauriMode, refreshSessionState]);

  // No polling. The Codex bridge is event-driven: a native watcher on `~/.codex` pushes
  // `codex-state-changed` when the settings database or the writer-lock directory really changed,
  // and the bar re-reads exactly once. Opening the settings panel and regaining focus also re-read,
  // because those are the moments a stale value would become visible to the user.
  useEffect(() => {
    if (!tauriMode) return;
    const pull = (alsoCatalog: boolean) => {
      const hid = selectionRef.current.harness;
      const sid = selectionRef.current.session;
      if (!sid || sid === "__new__") return;
      refreshSessionState(hid, sid);
      if (alsoCatalog) void refreshActiveHarness(hid);
    };
    const onFocus = () => pull(false);
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, [tauriMode, refreshSessionState, refreshActiveHarness]);

  // Opening the settings panel is the moment the user can actually see these values.
  useEffect(() => {
    if (!tauriMode || !panelOpen) return;
    const hid = selectionRef.current.harness;
    const sid = selectionRef.current.session;
    if (!sid || sid === "__new__") return;
    refreshSessionState(hid, sid);
  }, [tauriMode, panelOpen, refreshSessionState]);

  // Listen to live streaming harness replies injected via window.__DSB_HARNESS_EVENT__
  useEffect(() => {
    const handler = (evt: HarnessStreamEventPayload) => {
      if (!evt) return;
      if (evt.kind === "session" && evt.sessionId) {
        setSelection((prev) => ({ ...prev, session: evt.sessionId! }));
        void refreshActiveHarness(selectionRef.current.harness);
        return;
      }
      if (evt.kind === "delta" || evt.kind === "replace") {
        const chunk = evt.text ?? "";
        const targetId = activeAssistantMsgIdRef.current ?? `a-${evt.turnId}`;
        activeAssistantMsgIdRef.current = targetId;
        setMessages((prev) => {
          const idx = prev.findIndex((m) => m.id === targetId);
          if (idx === -1) {
            return [...prev, { id: targetId, role: "assistant", text: chunk }];
          }
          const next = [...prev];
          next[idx] = {
            ...next[idx],
            text:
              evt.kind === "replace" ? chunk : `${next[idx].text}${chunk}`,
          };
          return next;
        });
        return;
      }
      if (evt.kind === "tool" && evt.toolName) {
        const targetId = activeAssistantMsgIdRef.current ?? `a-${evt.turnId}`;
        activeAssistantMsgIdRef.current = targetId;
        setMessages((prev) => {
          const idx = prev.findIndex((m) => m.id === targetId);
          const note = `\n> 工具调用：\`${evt.toolName}\`\n`;
          if (idx === -1) {
            return [...prev, { id: targetId, role: "assistant", text: note }];
          }
          const next = [...prev];
          next[idx] = { ...next[idx], text: `${next[idx].text}${note}` };
          return next;
        });
        return;
      }
      if (evt.kind === "completed") {
        if (evt.text) {
          const targetId = activeAssistantMsgIdRef.current ?? `a-${evt.turnId}`;
          setMessages((prev) => {
            const idx = prev.findIndex((m) => m.id === targetId);
            if (idx === -1) {
              return [
                ...prev,
                { id: targetId, role: "assistant", text: evt.text! },
              ];
            }
            const next = [...prev];
            if (!next[idx].text.trim()) {
              next[idx] = { ...next[idx], text: evt.text! };
            }
            return next;
          });
        }
        activeTurnIdRef.current = null;
        activeAssistantMsgIdRef.current = null;
        setIsRunning(false);
        if (!expandedRef.current || !interactingRef.current) {
          setUnreadCount((c) => c + 1);
        }
        return;
      }
      if (evt.kind === "error") {
        const errText = evt.error || "执行失败";
        const targetId = activeAssistantMsgIdRef.current ?? `a-${evt.turnId}`;
        setMessages((prev) => [
          ...prev,
          { id: `${targetId}-err`, role: "assistant", text: `⚠️ ${errText}` },
        ]);
        activeTurnIdRef.current = null;
        activeAssistantMsgIdRef.current = null;
        setIsRunning(false);
      }
    };

    window.__DSB_HARNESS_EVENT__ = handler;
    return () => {
      if (window.__DSB_HARNESS_EVENT__ === handler) {
        delete window.__DSB_HARNESS_EVENT__;
      }
    };
  }, [refreshActiveHarness]);

  // Helper to focus composer textarea smoothly after waking bar
  const focusComposerSoon = useCallback(() => {
    void focusBarWindow();
    window.setTimeout(() => {
      const el = document.querySelector<HTMLTextAreaElement>("textarea");
      el?.focus();
    }, 55);
  }, []);

  // Listen to native Rust lifecycle events via synchronous window.__ATP_LIFECYCLE__ (zero subscription race,
  // zero teardown on catalog refresh) + Tauri event bridge for external harness notifications.
  useEffect(() => {
    if (!tauriMode) return;
    let disposed = false;
    const unsubs: (() => void)[] = [];

    const handleLifecycleAction = (
      action: string,
      rawPayload?: unknown,
      seq?: number,
    ) => {
      if (typeof seq === "number" && seq > 0) {
        if (seq <= lastLifecycleSeqRef.current) return;
        lastLifecycleSeqRef.current = seq;
      }

      switch (action) {
        case "double-ctrl": {
          if (leaveFallbackTimerRef.current) {
            window.clearTimeout(leaveFallbackTimerRef.current);
            leaveFallbackTimerRef.current = undefined;
          }
          // ALWAYS open, lock open & bring to foreground (never toggle closed on Double-Ctrl!)
          lastVisReasonRef.current = "double-ctrl";
          setExpanded(true);
          setLockedOpen(true);
          focusComposerSoon();
          break;
        }
        case "tray-toggle": {
          if (leaveFallbackTimerRef.current) {
            window.clearTimeout(leaveFallbackTimerRef.current);
            leaveFallbackTimerRef.current = undefined;
          }
          setExpanded((prev) => {
            const next = !prev;
            lastVisReasonRef.current = next
              ? "tray-toggle-open"
              : "tray-toggle-close";
            setLockedOpen(next);
            if (next) focusComposerSoon();
            return next;
          });
          break;
        }
        case "pick-hide": {
          // Mode A: user enabled "Hide bar during pick" — temporarily collapse without unpinning (#13b)
          collapseBar("pick-hide");
          break;
        }
        case "single-ctrl":
        case "outside-click": {
          if (
            pinnedRef.current ||
            draggingRef.current ||
            nativePickerOpenRef.current
          ) {
            return;
          }
          collapseBar(action);
          break;
        }
        case "cursor-entered": {
          if (leaveFallbackTimerRef.current) {
            window.clearTimeout(leaveFallbackTimerRef.current);
            leaveFallbackTimerRef.current = undefined;
          }
          break;
        }
        case "cursor-left": {
          // NEVER retract on mouse leave when floating, pinned, or lockedOpen (summoned/clicked/docked)!
          if (
            edgeRef.current === "floating" ||
            !expandedRef.current ||
            pinnedRef.current ||
            lockedOpenRef.current ||
            interactingRef.current ||
            draggingRef.current
          ) {
            return;
          }
          const payload = rawPayload as { outsideMs?: number } | undefined;
          const alreadyOutsideMs =
            typeof payload?.outsideMs === "number" ? payload.outsideMs : 0;
          const remainingMs = Math.max(
            140,
            DEFAULT_MOTION_PARAMS.leaveRetractDelayMs - alreadyOutsideMs,
          );
          if (leaveFallbackTimerRef.current) {
            window.clearTimeout(leaveFallbackTimerRef.current);
          }
          leaveFallbackTimerRef.current = window.setTimeout(() => {
            leaveFallbackTimerRef.current = undefined;
            if (
              edgeRef.current !== "floating" &&
              expandedRef.current &&
              !pinnedRef.current &&
              !lockedOpenRef.current &&
              !interactingRef.current &&
              !draggingRef.current
            ) {
              collapseBar("cursor-left-timer");
            }
          }, remainingMs);
          break;
        }
        case "pick-captured": {
          const payload = rawPayload as PickCapturedPayload | undefined;
          if (!payload || !payload.title) return;
          pickSeqRef.current += 1;
          const accentPalette = ["#2563EB", "#D97706", "#059669", "#7C3AED"];
          const item: PickAttachment = {
            id: payload.id || `pick-${Date.now()}-${pickSeqRef.current}`,
            title: payload.title,
            appName: payload.appName || "屏幕拾取",
            kind: payload.kind || "region",
            resolution: payload.resolution || "已截取",
            accentColor:
              accentPalette[pickSeqRef.current % accentPalette.length],
            imagePaths: payload.imagePaths ?? [],
            promptText: payload.promptText,
          };
          setPicks((prev) => [...prev, item]);
          lastVisReasonRef.current = "pick-captured";
          setExpanded(true);
          setLockedOpen(true);
          focusComposerSoon();
          break;
        }
        case "dock-edge": {
          const p = rawPayload as { edge?: string } | undefined;
          const resolved = resolveExternalDockEdge(
            orientationRef.current,
            p?.edge,
            anchorOffsetRef.current,
          );
          setOrientation(resolved.orientation);
          setEdge(resolved.edge);
          setAnchorOffset(resolved.anchorOffset);
          lastVisReasonRef.current = `dock-edge:${resolved.edge}`;
          setExpanded(true);
          setLockedOpen(true);
          break;
        }
        case "vertical-mode": {
          const p = rawPayload as { vertical?: boolean } | undefined;
          const target: BarOrientation = p?.vertical ? "vertical" : "horizontal";
          const resolved = resolveOrientationSwitch(
            orientationRef.current,
            edgeRef.current,
            anchorOffsetRef.current,
            target,
          );
          setOrientation(resolved.orientation);
          setEdge(resolved.edge);
          setAnchorOffset(resolved.anchorOffset);
          lastVisReasonRef.current = `vertical-mode:${resolved.orientation}`;
          setExpanded(true);
          setLockedOpen(true);
          break;
        }
          case "reset-center": {
            setAnchorOffset({ x: 0, y: 0 });
            break;
          }
          case "codex-state-changed": {
            // Native watcher on ~/.codex fired: the settings database (or its WAL) or the
            // writer-lock directory changed, i.e. Codex itself did something. Re-read once,
            // instead of polling on a timer.
            const reason =
              (rawPayload as { reason?: string } | undefined)?.reason ?? "settings";
            if (reason === "writer-locks") {
              setSyncStatusText("Codex 已释放会话，正在补写暂存设置…");
            }
            const sid = selectionRef.current.session;
            if (!sid || sid === "__new__") break;
            refreshSessionState(selectionRef.current.harness, sid);
            if (reason === "catalog") {
              void refreshActiveHarness(selectionRef.current.harness);
            }
            break;
          }
        case "stage-resynced": {
          // Rust just moved/resized the stage window (or taskbar changed) and cleared `STAGE_HIT_RECTS`.
          // Update per-edge taskbar insets, clamp offset to the new monitor, and force hit-rect push!
          const m = rawPayload as Partial<MonitorMetricsDip> | undefined;
          const nextInsets = normalizeTaskbarInsets(
            m,
            DEFAULT_MOTION_PARAMS.taskbarHeightPx,
          );
          setTaskbarInsets(nextInsets);
          if (
            m &&
            typeof m.widthDip === "number" &&
            typeof m.heightDip === "number"
          ) {
            const winW =
              orientationRef.current === "horizontal"
                ? horizontalWidthRef.current
                : verticalWidthRef.current;
            const winH =
              orientationRef.current === "vertical"
                ? verticalHeightRef.current
                : 92;
            setAnchorOffset((prev) =>
              clampAnchorOffsetToViewport(
                prev,
                edgeRef.current,
                m.widthDip!,
                m.heightDip!,
                winW,
                winH,
                nextInsets,
                DEFAULT_MOTION_PARAMS.edgeGapPx,
              ),
            );
          }
          lastHitSignatureRef.current = "__force_resync__";
          window.requestAnimationFrame(() => {
            lastHitSignatureRef.current = "__force_resync__";
            reportHitRectsNow();
          });
          break;
        }
        case "active-harness": {
          const p = rawPayload as { harness?: string } | undefined;
          if (!p?.harness) return;
          const hid = fromBackendHarness(p.harness);
          setSelection((prev) =>
            prev.harness === hid
              ? prev
              : makeDefaultSelection(hid, liveCatalogRef.current),
          );
          break;
        }
      }
    };

    const syncReceiver = (msg: {
      seq?: number;
      action: string;
      payload?: unknown;
    }) => {
      if (!msg || typeof msg.action !== "string") return;
      handleLifecycleAction(msg.action, msg.payload, msg.seq);
    };

    window.__ATP_LIFECYCLE__ = syncReceiver;
    if (Array.isArray(window.__ATP_PENDING_LIFECYCLE__)) {
      const queued = window.__ATP_PENDING_LIFECYCLE__.splice(0);
      for (const item of queued) {
        syncReceiver(item);
      }
    }

    const bind = async () => {
      unsubs.push(
        await listenTauriEvent<{ harness: string }>("atp:active-harness", (p) =>
          handleLifecycleAction("active-harness", p),
        ),
      );
      if (disposed) {
        unsubs.forEach((u) => u());
      }
    };

    void bind();
    return () => {
      disposed = true;
      if (window.__ATP_LIFECYCLE__ === syncReceiver) {
        delete window.__ATP_LIFECYCLE__;
      }
      if (leaveFallbackTimerRef.current) {
        window.clearTimeout(leaveFallbackTimerRef.current);
      }
      unsubs.forEach((u) => u());
    };
  }, [collapseBar, focusComposerSoon, reportHitRectsNow, tauriMode]);

  useEffect(() => {
    if (!tauriMode) return;
    let rafId: number | null = null;
    const schedule = () => {
      if (rafId !== null) return;
      rafId = window.requestAnimationFrame(() => {
        rafId = null;
        reportHitRectsNow();
      });
    };

    schedule();
    const timers = HIT_RECT_SYNC_DELAYS_MS.map((ms) =>
      window.setTimeout(schedule, ms),
    );

    const mo = new MutationObserver(schedule);
    mo.observe(document.body, {
      subtree: true,
      childList: true,
      attributes: true,
      attributeFilter: ["style", "class", "data-atp-hit"],
    });

    const ro = new ResizeObserver(schedule);
    if (stageRef.current) {
      ro.observe(stageRef.current);
    }

    window.addEventListener("resize", schedule);
    window.addEventListener("transitionend", schedule, true);
    return () => {
      if (rafId !== null) window.cancelAnimationFrame(rafId);
      timers.forEach((tid) => window.clearTimeout(tid));
      mo.disconnect();
      ro.disconnect();
      window.removeEventListener("resize", schedule);
      window.removeEventListener("transitionend", schedule, true);
    };
  }, [
    tauriMode,
    expanded,
    edge,
    orientation,
    horizontalWidth,
    verticalWidth,
    verticalHeight,
    anchorOffset,
    interacting,
    panelOpen,
    workspaceModalOpen,
    taskbarInsets,
    picks.length,
    unreadCount,
    reportHitRectsNow,
  ]);

  // Escape step-down dismiss when no popup/drawer is open (mirrors legacy StateEvent::StepDown)
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      if (workspaceModalOpen) {
        setWorkspaceModalOpen(false);
        return;
      }
      if (pinnedRef.current || interactingRef.current || !expandedRef.current)
        return;
      collapseBar("escape-key");
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [collapseBar, workspaceModalOpen]);

  // Handlers
  const handleExpand = useCallback(
    (reason: TriggerReason) => {
      if (leaveFallbackTimerRef.current) {
        window.clearTimeout(leaveFallbackTimerRef.current);
        leaveFallbackTimerRef.current = undefined;
      }
      const nextLocked = resolveNextLockedOpenOnExpand(
        reason,
        expandedRef.current,
        lockedOpenRef.current,
      );
      lastVisReasonRef.current = `expand:${reason}`;
      setExpanded(true);
      setLockedOpen(nextLocked);
      if (reason !== "hover-edge" && reason !== "hover-bar") {
        focusComposerSoon();
      }
    },
    [focusComposerSoon],
  );

  const handleRetract = useCallback(
    (reason: TriggerReason) => {
      if (
        (reason === "leave-retract" || reason === "blur-dismiss") &&
        (pinnedRef.current || lockedOpenRef.current || draggingRef.current)
      ) {
        return;
      }
      if (pinnedRef.current) return;
      collapseBar(reason);
    },
    [collapseBar],
  );

  const handleWindowEnter = useCallback(() => {
    if (leaveFallbackTimerRef.current) {
      window.clearTimeout(leaveFallbackTimerRef.current);
      leaveFallbackTimerRef.current = undefined;
    }
  }, []);

  const handleTogglePin = useCallback(() => {
    if (leaveFallbackTimerRef.current) {
      window.clearTimeout(leaveFallbackTimerRef.current);
      leaveFallbackTimerRef.current = undefined;
    }
    setPinned((prev) => {
      const next = !prev;
      lastVisReasonRef.current = next ? "pin-on" : "pin-off";
      if (next) {
        setExpanded(true);
        setLockedOpen(true);
      }
      return next;
    });
  }, []);

  const handleLockOpen = useCallback(() => {
    if (leaveFallbackTimerRef.current) {
      window.clearTimeout(leaveFallbackTimerRef.current);
      leaveFallbackTimerRef.current = undefined;
    }
    setLockedOpen(true);
  }, []);

  const handleDragStateChange = useCallback((dragging: boolean) => {
    draggingRef.current = dragging;
    if (dragging) {
      if (leaveFallbackTimerRef.current) {
        window.clearTimeout(leaveFallbackTimerRef.current);
        leaveFallbackTimerRef.current = undefined;
      }
      setLockedOpen(true);
    }
  }, []);

  const handleDragDiag = useCallback(
    (phase: "begin" | "step" | "end", detail: string) => {
      if (!tauriMode) return;
      void reportBarDiagnostic("drag-diag", `${phase} ${detail}`);
    },
    [tauriMode],
  );

  const handleDockEdgeChange = useCallback(
    (nextEdge: DockEdge, nextOffset?: AnchorOffset) => {
      if (leaveFallbackTimerRef.current) {
        window.clearTimeout(leaveFallbackTimerRef.current);
        leaveFallbackTimerRef.current = undefined;
      }
      // Horizontal -> Left/Right automatically transitions to Vertical; Vertical -> Top/Bottom stays Vertical (#2)
      const resolved = resolveDockEdgeChange(
        orientationRef.current,
        nextEdge,
        anchorOffsetRef.current,
        nextOffset,
      );
      setOrientation(resolved.orientation);
      setEdge(resolved.edge);
      setAnchorOffset(resolved.anchorOffset);
      // Stay smoothly expanded & locked open — never flash or auto-hide after docking!
      lastVisReasonRef.current = `dock-edge-change:${resolved.edge}`;
      setExpanded(true);
      setLockedOpen(true);
      lastHitSignatureRef.current = "__force_resync__";
    },
    [],
  );

  const handleSwitchOrientation = useCallback(() => {
    if (leaveFallbackTimerRef.current) {
      window.clearTimeout(leaveFallbackTimerRef.current);
      leaveFallbackTimerRef.current = undefined;
    }
    const resolved = resolveOrientationSwitch(
      orientationRef.current,
      edgeRef.current,
      anchorOffsetRef.current,
    );
    setOrientation(resolved.orientation);
    setEdge(resolved.edge);
    setAnchorOffset(resolved.anchorOffset);
    lastVisReasonRef.current = `switch-orientation:${resolved.orientation}`;
    setExpanded(true);
    setLockedOpen(true);
    lastHitSignatureRef.current = "__force_resync__";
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
    },
    [orientation],
  );

  const handleHeightChange = useCallback(
    (nextH: number, nextOffsetY?: number) => {
      setVerticalHeight(nextH);
      if (nextOffsetY !== undefined) {
        setAnchorOffset((prev) => ({ ...prev, y: nextOffsetY }));
      }
      if (tauriMode) {
        if (heightSyncTimerRef.current !== undefined) {
          window.clearTimeout(heightSyncTimerRef.current);
        }
        heightSyncTimerRef.current = window.setTimeout(() => {
          heightSyncTimerRef.current = undefined;
          void updateAppSettings({ verticalHeight: nextH });
        }, 250);
      }
    },
    [tauriMode],
  );

  const handleToggleHideBarDuringPick = useCallback(() => {
    setHideBarDuringPick((prev) => {
      const next = !prev;
      if (tauriMode) {
        void updateAppSettings({ hideBarDuringPick: next });
      }
      return next;
    });
  }, [tauriMode]);

  const handleResetCenter = useCallback(() => {
    setAnchorOffset({ x: 0, y: 0 });
  }, []);

  const handleAddPick = useCallback(() => {
    if (!tauriMode) {
      const preset = PICK_POOL_12[pickSeqRef.current % PICK_POOL_12.length];
      pickSeqRef.current += 1;
      setPicks((prev) => [
        ...prev,
        { ...preset, id: `${preset.id}-${Date.now()}-${pickSeqRef.current}` },
      ]);
      return;
    }
    // In desktop mode, remind user cleanly via a lightweight assistant hint
    setMessages((prev) => [
      ...prev,
      {
        id: `hint-${Date.now()}`,
        role: "assistant",
        text: "按住 **Ctrl** 在屏幕任意控件上点选或框选即可自动拾取并带入此悬浮条（松开 Ctrl 立即呈现极简胶囊）。",
      },
    ]);
  }, [tauriMode]);

  const handleRemovePick = useCallback(
    (id: string) => {
      setPicks((prev) => {
        const next = prev.filter((p) => p.id !== id);
        if (tauriMode) {
          void reportCapsulesCount(next.length, false);
        }
        return next;
      });
    },
    [tauriMode],
  );

  const handleClearPicks = useCallback(() => {
    setPicks([]);
    if (tauriMode) {
      void reportCapsulesCount(0, false);
    }
  }, [tauriMode]);

  const handleSelectionChange = useCallback(
    (next: CommandSelection) => {
      const prev = selectionRef.current;
      // Any session the user picks or creates is an explicit choice; auto-adoption must not
      // overwrite it on the next catalog refresh.
      if (next.session !== prev.session) sessionChosenRef.current = true;
      setSelection(next);
      if (!tauriMode) return;
      if (
        next.harness === prev.harness &&
        (next.model !== prev.model ||
          next.effort !== prev.effort ||
          next.permission !== prev.permission)
      ) {
        if (syncTimerRef.current) {
          window.clearTimeout(syncTimerRef.current);
        }
        syncTimerRef.current = window.setTimeout(() => {
          syncTimerRef.current = undefined;
          setSyncing(true);
          void syncHarnessPrefs(next.harness, {
            sessionId: next.session,
            model: next.model,
            effort: next.effort,
            mode: next.permission,
          }).then((res) => {
            setSyncing(false);
            if (res.ok) {
              setSyncStatusText(
                res.state?.sourceNote || "已同步至 Harness 配置",
              );
            } else {
              setSyncStatusText(`同步失败: ${res.error || "未知错误"}`);
            }
          });
        }, 240);
      }
    },
    [tauriMode],
  );

  const handleDetectEnv = useCallback(() => {
    if (!tauriMode) return;
    void detectRuntimeEnvironments().then((env) => {
      if (env) setDetectedEnv(env);
    });
  }, [tauriMode]);

  const handleSaveProfile = useCallback(
    async (hid: CompanyHarnessId, profile: HarnessConnectionProfileDto) => {
      setProfiles((prev) => ({ ...prev, [hid]: profile }));
      if (!tauriMode) {
        setSyncStatusText(`预览：已更新 ${HARNESS_MATRIX[hid].name} 连接配置`);
        return;
      }
      setSyncing(true);
      const res = await saveHarnessProfile(hid, profile);
      setSyncing(false);
      if (res.ok) {
        setSyncStatusText("连接配置已保存，正在重新探测…");
        await refreshActiveHarness(hid);
      } else {
        setSyncStatusText(`保存配置失败: ${res.error || "未知错误"}`);
      }
    },
    [refreshActiveHarness, tauriMode],
  );

  const commitWorkspacePath = useCallback(
    async (rawPath: string) => {
      const chosenPath = rawPath.trim();
      if (!chosenPath) return;
      const hid = selectionRef.current.harness;
      setWorkspaceModalOpen(false);

      if (!tauriMode) {
        const label =
          chosenPath.split(/[\\/]/).filter(Boolean).pop() || chosenPath;
        setLiveCatalog((prev) => {
          const cur = prev[hid] ?? HARNESS_MATRIX[hid];
          const exists = cur.workspaces.some((w) => w.id === chosenPath);
          const nextWs = exists
            ? cur.workspaces
            : [{ id: chosenPath, label, sessions: [] }, ...cur.workspaces];
          return { ...prev, [hid]: { ...cur, workspaces: nextWs } };
        });
        setSelection((prev) => ({
          ...prev,
          workspace: chosenPath,
          session: "__new__",
        }));
        setSyncStatusText(`预览：已添加工作区 ${label}`);
        return;
      }

      setSyncing(true);
      const res = await registerHarnessWorkspace(hid, chosenPath);
      setSyncing(false);
      if (res.ok) {
        setSyncStatusText("已添加工作区");
        await refreshActiveHarness(hid, chosenPath);
      } else {
        setSyncStatusText(`添加工作区失败: ${res.error || "未知错误"}`);
      }
    },
    [refreshActiveHarness, tauriMode],
  );

  const pickFolderGuarded = useCallback(async (): Promise<string | null> => {
    nativePickerOpenRef.current = true;
    setNativePickerOpen(true);
    try {
      return await pickWorkspaceFolder();
    } finally {
      // Keep nativePickerOpen guard briefly across focus return so Windows focus-loss / mouseup never collapses the bar (#9)
      window.setTimeout(() => {
        nativePickerOpenRef.current = false;
        setNativePickerOpen(false);
      }, 280);
    }
  }, []);

  const handleAddWorkspace = useCallback(async () => {
    const hid = selectionRef.current.harness;
    const prof = profiles[hid];
    const isRemote =
      prof &&
      (prof.mode === "docker" ||
        prof.mode === "wsl" ||
        prof.mode === "ssh" ||
        Boolean(prof.dockerContainer?.trim()) ||
        Boolean(prof.wslDistro?.trim()) ||
        Boolean(prof.sshHost?.trim()));

    if (tauriMode && !isRemote) {
      const chosenPath = await pickFolderGuarded();
      if (chosenPath) {
        await commitWorkspacePath(chosenPath);
      }
      return;
    }

    setWorkspaceModalHint(
      isRemote
        ? "请输入容器 / WSL / SSH 远程工作区路径（例如 /workspace/app 或 ~/project）"
        : "请输入工作区绝对路径（例如 D:/Projects/my-app）",
    );
    setWorkspacePathInput(prof?.containerWorkdir || "");
    setWorkspaceModalOpen(true);
  }, [commitWorkspacePath, pickFolderGuarded, profiles, tauriMode]);

  const handleCreateSession = useCallback(async () => {
    if (activeTurnIdRef.current) {
      void cancelHarnessTurn(activeTurnIdRef.current);
      activeTurnIdRef.current = null;
    }
    activeAssistantMsgIdRef.current = null;
    setIsRunning(false);
    setMessages([]);

    const cur = selectionRef.current;
    if (!tauriMode) {
      setSelection((prev) => ({ ...prev, session: "__new__" }));
      setSyncStatusText("已新建空白对话");
      return;
    }
    const cwd = workspacePathsRef.current[cur.harness]?.[cur.workspace];
    setSyncing(true);
    const res = await createHarnessSession(cur.harness, cwd);
    setSyncing(false);
    if (res.ok && res.sessionId) {
      setSelection((prev) => ({ ...prev, session: res.sessionId! }));
      if (res.sessionId !== "__new__") {
        setSyncStatusText("已在主程序新建对话");
        await refreshActiveHarness(cur.harness);
      } else {
        setSyncStatusText("已就绪：发送首条消息时自动创建会话");
      }
    } else {
      setSelection((prev) => ({ ...prev, session: "__new__" }));
      setSyncStatusText(
        res.error ? `新建对话提示: ${res.error}` : "已切换至新对话",
      );
    }
  }, [refreshActiveHarness, tauriMode]);

  const handleClearThread = useCallback(() => {
    void handleCreateSession();
  }, [handleCreateSession]);

  const handleCancelReply = useCallback(() => {
    if (activeTurnIdRef.current) {
      void cancelHarnessTurn(activeTurnIdRef.current);
      activeTurnIdRef.current = null;
    }
    activeAssistantMsgIdRef.current = null;
    setIsRunning(false);
  }, []);

  const handleSendMessage = useCallback(
    async (text: string) => {
      const capturedPicks = [...picks];
      const userTurn: ChatTurn = {
        id: `u-${Date.now()}`,
        role: "user",
        text,
        attachments: capturedPicks.length > 0 ? capturedPicks : undefined,
      };
      setMessages((prev) => [...prev, userTurn]);
      setPicks([]);
      if (tauriMode) {
        void reportBarDiagnostic("submitted", `picks=${capturedPicks.length}`);
      }
      setIsRunning(true);

      if (!tauriMode) {
        const { h, ws, model, effort, perm } = resolveSelectionLabels(
          selection,
          liveCatalog,
        );
        window.setTimeout(() => {
          setMessages((prev) => [
            ...prev,
            {
              id: `a-${Date.now()}`,
              role: "assistant",
              text: `已路由至 **${h.name}** / \`${ws.label}\` / **${model.label}**（${effort.label}，${perm.label}）：\n\n${text}`,
            },
          ]);
          setIsRunning(false);
          setUnreadCount((c) => c + 1);
        }, 320);
        return;
      }

      const turnId = `turn-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
      activeTurnIdRef.current = turnId;
      activeAssistantMsgIdRef.current = `a-${turnId}`;

      const attachments: { kind: string; path: string; name: string }[] = [];
      const extraContextBlocks: string[] = [];
      for (const p of capturedPicks) {
        if (p.promptText) extraContextBlocks.push(p.promptText);
        for (const imgPath of p.imagePaths ?? []) {
          attachments.push({
            kind: "image",
            path: imgPath,
            name: p.title,
          });
        }
      }
      const composedPrompt =
        extraContextBlocks.length > 0
          ? `${extraContextBlocks.join("\n\n")}\n\n${text}`
          : text;

      const cwd =
        workspacePathsRef.current[selection.harness]?.[selection.workspace];

      const res = await sendHarnessPrompt({
        harness: selection.harness,
        turnId,
        cwd,
        projectId: selection.workspace,
        sessionId: selection.session,
        model: selection.model,
        effort: selection.effort,
        permissionMode: selection.permission,
        prompt: composedPrompt,
        attachments,
      });

      if (!res.ok) {
        activeTurnIdRef.current = null;
        activeAssistantMsgIdRef.current = null;
        setIsRunning(false);
        setMessages((prev) => [
          ...prev,
          {
            id: `err-${Date.now()}`,
            role: "assistant",
            text: `⚠️ 发送失败（${HARNESS_MATRIX[selection.harness].name}）：${res.error || "后端未响应"}`,
          },
        ]);
      }
    },
    [liveCatalog, picks, selection, tauriMode],
  );

  const motionParams: DockMotionParams = useMemo(
    () => ({
      ...DEFAULT_MOTION_PARAMS,
      taskbarHeightPx: taskbarInsets.bottom,
      taskbarTopPx: taskbarInsets.top,
      taskbarLeftPx: taskbarInsets.left,
      taskbarRightPx: taskbarInsets.right,
    }),
    [taskbarInsets],
  );

  const activeWidthPx =
    orientation === "horizontal" ? horizontalWidth : verticalWidth;

  const panelDirection: "up" | "down" = edge === "top" ? "down" : "up";
  const panelAlign: "center" | "left" | "right" =
    edge === "left" ? "left" : edge === "right" ? "right" : "center";
  const verticalDockSide: DockSide = edge === "left" ? "left" : "right";

  const latestAssistantText = useMemo(
    () =>
      [...messages]
        .reverse()
        .find((m) => m.role === "assistant")
        ?.text.replace(/```[\s\S]*?```/g, "[代码块]")
        .replace(/[*`#\n]+/g, " ")
        .trim() ?? "",
    [messages],
  );

  return (
    <HarnessRuntime
      messages={messages}
      isRunning={isRunning}
      onSendText={handleSendMessage}
      onCancel={handleCancelReply}
    >
      <div
        ref={stageRef}
        data-scheme={scheme}
        data-liquid-low-spec={liquidGlassLowSpec ? "1" : "0"}
        onMouseDown={(e) => {
          if (nativePickerOpenRef.current) return;
          const target = e.target as HTMLElement | null;
          const insideInteractive = Boolean(
            target &&
              (target.closest("[data-atp-hit]") ||
                target.closest('[data-atp-modal="env"]')),
          );
          if (tauriMode) {
            if (insideInteractive) {
              void focusBarWindow();
            } else if (
              expandedRef.current &&
              !pinnedRef.current &&
              !draggingRef.current
            ) {
              collapseBar("stage-outside-click");
            }
            return;
          }
          // In browser preview (?mode=desktop), clicking outside the bar/popups simulates native OutsideClickHide
          if (
            !insideInteractive &&
            expandedRef.current &&
            !pinnedRef.current &&
            !draggingRef.current
          ) {
            collapseBar("stage-outside-click");
          }
        }}
        className="relative h-screen w-screen overflow-hidden bg-transparent select-none"
      >
        <LiquidGlassSvgDefs />
        <DockMotionShell
          edge={edge}
          orientation={orientation}
          expanded={expanded}
          pinned={pinned}
          lockedOpen={lockedOpen}
          interactionLocked={interacting}
          unreadCount={unreadCount}
          widthPx={activeWidthPx}
          heightPx={verticalHeight}
          anchorOffset={anchorOffset}
          harness={selection.harness}
          scheme={scheme}
          polarity={effectivePolarity}
          motion={motionParams}
          onExpand={handleExpand}
          onRetract={handleRetract}
          onWindowEnter={handleWindowEnter}
          onLockOpen={handleLockOpen}
          onDragStateChange={handleDragStateChange}
          onDragDiag={handleDragDiag}
          onWidthChange={handleWidthChange}
          onHeightChange={handleHeightChange}
          onToggleOrientation={handleSwitchOrientation}
          onAnchorOffsetChange={setAnchorOffset}
          onDockEdgeChange={handleDockEdgeChange}
          onResetCenter={handleResetCenter}
        >
          {orientation === "horizontal" ? (
            <SchemeHorizontalBar
              scheme={scheme}
              polarity={effectivePolarity}
              themePreference={themePreference}
              selection={selection}
              catalogOverride={liveCatalog}
              availability={availability}
              syncStatusText={syncStatusText}
              syncing={syncing}
              onRefreshCatalog={() => void refreshActiveHarness(selection.harness)}
              onAddWorkspace={() => void handleAddWorkspace()}
              onCreateSession={() => void handleCreateSession()}
              profiles={profiles}
              detectedEnv={detectedEnv}
              onDetectEnv={handleDetectEnv}
              onSaveProfile={handleSaveProfile}
              onPickFolder={tauriMode ? pickFolderGuarded : undefined}
              picks={picks}
              pinned={pinned}
              panelOpen={panelOpen}
              onPanelOpenChange={setPanelOpen}
              hideBarDuringPick={hideBarDuringPick}
              onToggleHideBarDuringPick={handleToggleHideBarDuringPick}
              liquidGlassLowSpec={liquidGlassLowSpec}
              onLiquidGlassLowSpecChange={setLiquidGlassLowSpec}
              nativePickerOpen={nativePickerOpen}
              dockEdge={edge}
              onDockEdgeChange={handleDockEdgeChange}
              onResetCenter={handleResetCenter}
              defaultPanelOpen={false}
              panelDirection={panelDirection}
              panelAlign={panelAlign}
              unreadCount={unreadCount}
              latestAssistantText={latestAssistantText}
              onMarkRead={() => setUnreadCount(0)}
              onSelectionChange={handleSelectionChange}
              onSchemeChange={setScheme}
              onPolarityChange={setThemePreference}
              onThemePreferenceChange={setThemePreference}
              onAddPick={handleAddPick}
              onRemovePick={handleRemovePick}
              onClearPicks={handleClearPicks}
              onTogglePin={handleTogglePin}
              onClearThread={handleClearThread}
              onInteractChange={setInteracting}
            />
          ) : (
            <SchemeVerticalDock
              scheme={scheme}
              polarity={effectivePolarity}
              themePreference={themePreference}
              selection={selection}
              catalogOverride={liveCatalog}
              availability={availability}
              syncStatusText={syncStatusText}
              syncing={syncing}
              onRefreshCatalog={() => void refreshActiveHarness(selection.harness)}
              onAddWorkspace={() => void handleAddWorkspace()}
              onCreateSession={() => void handleCreateSession()}
              profiles={profiles}
              detectedEnv={detectedEnv}
              onDetectEnv={handleDetectEnv}
              onSaveProfile={handleSaveProfile}
              onPickFolder={tauriMode ? pickFolderGuarded : undefined}
              picks={picks}
              pinned={pinned}
              panelOpen={panelOpen}
              onPanelOpenChange={setPanelOpen}
              hideBarDuringPick={hideBarDuringPick}
              onToggleHideBarDuringPick={handleToggleHideBarDuringPick}
              liquidGlassLowSpec={liquidGlassLowSpec}
              onLiquidGlassLowSpecChange={setLiquidGlassLowSpec}
              nativePickerOpen={nativePickerOpen}
              dockSide={verticalDockSide}
              dockEdge={edge}
              onDockEdgeChange={handleDockEdgeChange}
              onResetCenter={handleResetCenter}
              defaultPanelOpen={false}
              onSelectionChange={handleSelectionChange}
              onSchemeChange={setScheme}
              onPolarityChange={setThemePreference}
              onThemePreferenceChange={setThemePreference}
              onAddPick={handleAddPick}
              onRemovePick={handleRemovePick}
              onClearPicks={handleClearPicks}
              onTogglePin={handleTogglePin}
              onClearThread={handleClearThread}
              onDismiss={() => {
                collapseBar("dismiss-button", { unpin: true });
              }}
              onInteractChange={setInteracting}
              verticalHeightPx={verticalHeight}
            />
          )}
        </DockMotionShell>

        {workspaceModalOpen && (
          <div
            data-atp-modal="env"
            onMouseDown={(e) => {
              if (e.target === e.currentTarget) setWorkspaceModalOpen(false);
            }}
            className="fixed inset-0 z-50 flex items-center justify-center bg-black/30 p-4 backdrop-blur-[2px]"
          >
            <div
              role="dialog"
              aria-modal="true"
              aria-labelledby="atp-add-ws-title"
              data-atp-hit="popup"
              data-atp-modal="env"
              className={`w-full max-w-md rounded-2xl border p-4 shadow-2xl ${
                effectivePolarity === "light"
                  ? "border-slate-200 bg-white text-slate-900"
                  : "border-white/14 bg-[#141821] text-slate-100"
              }`}
            >
              <h3 id="atp-add-ws-title" className="text-sm font-semibold">
                添加工作区路径
              </h3>
              <label
                htmlFor="atp-ws-path-input"
                className="mt-1.5 block text-xs opacity-75"
              >
                {workspaceModalHint}
              </label>
              <input
                id="atp-ws-path-input"
                type="text"
                autoFocus
                value={workspacePathInput}
                onChange={(e) => setWorkspacePathInput(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    e.preventDefault();
                    void commitWorkspacePath(workspacePathInput);
                  } else if (e.key === "Escape") {
                    e.preventDefault();
                    setWorkspaceModalOpen(false);
                  }
                }}
                placeholder="例如 D:/Projects/my-app 或 /workspace/app"
                className={`mt-2.5 w-full rounded-xl border px-3 py-2 text-xs outline-none transition-colors select-text ${
                  effectivePolarity === "light"
                    ? "border-slate-300 bg-slate-50 text-slate-900 focus:border-blue-500 focus:bg-white"
                    : "border-white/16 bg-black/30 text-white focus:border-blue-400"
                }`}
              />
              <div className="mt-3.5 flex items-center justify-end gap-2">
                <button
                  type="button"
                  onClick={() => setWorkspaceModalOpen(false)}
                  className={`rounded-lg px-3 py-1.5 text-xs font-medium transition-colors ${
                    effectivePolarity === "light"
                      ? "text-slate-600 hover:bg-slate-100"
                      : "text-slate-300 hover:bg-white/10"
                  }`}
                >
                  取消
                </button>
                <button
                  type="button"
                  disabled={!workspacePathInput.trim()}
                  onClick={() => void commitWorkspacePath(workspacePathInput)}
                  className="rounded-lg bg-blue-600 px-3.5 py-1.5 text-xs font-semibold text-white transition-opacity hover:bg-blue-500 disabled:cursor-not-allowed disabled:opacity-45"
                >
                  确认添加
                </button>
              </div>
            </div>
          </div>
        )}
      </div>
    </HarnessRuntime>
  );
}

export default DesktopBarApp;
