import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  HARNESS_MATRIX,
  INITIAL_MESSAGES,
  PICK_POOL_12,
  makeDefaultSelection,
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
import {
  cancelHarnessTurn,
  fromBackendHarness,
  getActiveHarness,
  getMonitorMetrics,
  isTauriRuntime,
  listenTauriEvent,
  loadHarnessLiveMatrix,
  loadHarnessMessages,
  sendHarnessPrompt,
  setActiveHarness,
  setBarHitRects,
  setBarVisibilityState,
  focusBarWindow,
  type HarnessStreamEventPayload,
  type HitRectDip,
  type PickCapturedPayload,
} from "./tauriBridge";

const PREFS_STORAGE_KEY = "atp.desktop.bar.prefs.v1";

interface PersistedPrefs {
  scheme: SchemeId;
  themePreference: ThemePreference;
  orientation: BarOrientation;
  edge: DockEdge;
  horizontalWidth: number;
  verticalWidth: number;
  anchorOffset: AnchorOffset;
  pinned: boolean;
  harness: CompanyHarnessId;
}

const DEFAULT_PREFS: PersistedPrefs = {
  scheme: "liquid",
  themePreference: "system",
  orientation: "horizontal",
  edge: "bottom",
  horizontalWidth: 640,
  verticalWidth: 380,
  anchorOffset: { x: 0, y: 0 },
  pinned: false,
  harness: "antigravity",
};

function enforceEdgeRule(orientation: BarOrientation, edge: DockEdge): DockEdge {
  if (orientation === "horizontal" && (edge === "left" || edge === "right")) {
    return "bottom";
  }
  return edge;
}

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
      parsed.scheme === "linear"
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
      anchorOffset:
        parsed.anchorOffset &&
        typeof parsed.anchorOffset.x === "number" &&
        typeof parsed.anchorOffset.y === "number"
          ? parsed.anchorOffset
          : { x: 0, y: 0 },
      pinned: Boolean(parsed.pinned),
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
  const [anchorOffset, setAnchorOffset] = useState<AnchorOffset>(
    initial.anchorOffset,
  );
  const [pinned, setPinned] = useState<boolean>(initial.pinned);
  const [expanded, setExpanded] = useState<boolean>(true);
  const [interacting, setInteracting] = useState<boolean>(false);
  const [taskbarHeightPx, setTaskbarHeightPx] = useState<number>(
    DEFAULT_MOTION_PARAMS.taskbarHeightPx,
  );

  const [liveCatalog, setLiveCatalog] = useState<
    Partial<Record<CompanyHarnessId, HarnessMatrixDef>>
  >({});
  const workspacePathsRef = useRef<
    Record<CompanyHarnessId, Record<string, string>>
  >({
    antigravity: {},
    codex: {},
    deepseek: {},
    claude: {},
  });

  const [selection, setSelection] = useState<CommandSelection>(() =>
    makeDefaultSelection(initial.harness),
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
  const edgeRef = useRef<DockEdge>(edge);
  const pinnedRef = useRef<boolean>(pinned);
  const interactingRef = useRef<boolean>(interacting);
  const lastHitSignatureRef = useRef<string>("");
  const pickSeqRef = useRef<number>(1);
  const leaveFallbackTimerRef = useRef<number | undefined>(undefined);

  expandedRef.current = expanded;
  edgeRef.current = edge;
  pinnedRef.current = pinned;
  interactingRef.current = interacting;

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
        anchorOffset,
        pinned,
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
    anchorOffset,
    pinned,
    selection.harness,
  ]);

  // Sync bar visibility state back to Rust so Ctrl hook knows whether Single-Ctrl should close vs Double-Ctrl should open
  useEffect(() => {
    if (!tauriMode) return;
    void setBarVisibilityState(expanded);
  }, [expanded, tauriMode]);

  // Query real Windows monitor / taskbar metrics on mount
  useEffect(() => {
    if (!tauriMode) return;
    let alive = true;
    void getMonitorMetrics().then((m) => {
      if (!alive || !m) return;
      if (m.taskbarHeightDip >= 0 && m.taskbarHeightDip <= 120) {
        setTaskbarHeightPx(m.taskbarHeightDip);
      }
    });
    return () => {
      alive = false;
    };
  }, [tauriMode]);

  // Hydrate active harness from Rust config on startup
  useEffect(() => {
    if (!tauriMode) return;
    let alive = true;
    void getActiveHarness().then((hid) => {
      if (!alive || !hid) return;
      setSelection((prev) =>
        prev.harness === hid ? prev : makeDefaultSelection(hid),
      );
    });
    return () => {
      alive = false;
    };
  }, [tauriMode]);

  // Load live catalog (workspaces / conversations / models / efforts / permissions) whenever harness changes
  useEffect(() => {
    if (!tauriMode) return;
    let alive = true;
    const hid = selection.harness;
    void setActiveHarness(hid);
    void loadHarnessLiveMatrix(hid).then(({ def, workspacePaths }) => {
      if (!alive) return;
      workspacePathsRef.current[hid] = workspacePaths;
      setLiveCatalog((prev) => ({ ...prev, [hid]: def }));
      setSelection((prev) => {
        if (prev.harness !== hid) return prev;
        const ws =
          def.workspaces.find((w) => w.id === prev.workspace) ??
          def.workspaces[0];
        const sess =
          ws.sessions.find((s) => s.id === prev.session) ?? ws.sessions[0];
        const model =
          def.models.find((m) => m.id === prev.model) ?? def.models[0];
        const effort =
          model.efforts.find((e) => e.id === prev.effort) ??
          model.efforts.find((e) => e.id === model.defaultEffort) ??
          model.efforts[0];
        const perm =
          def.permissions.find((p) => p.id === prev.permission) ??
          def.permissions.find((p) => p.id === def.defaultPermission) ??
          def.permissions[0];
        return {
          harness: hid,
          workspace: ws.id,
          session: sess.id,
          model: model.id,
          effort: effort.id,
          permission: perm.id,
        };
      });
    });
    return () => {
      alive = false;
    };
  }, [selection.harness, tauriMode]);

  // Load external messages whenever active session changes
  useEffect(() => {
    if (!tauriMode) return;
    let alive = true;
    const hid = selection.harness;
    const sid = selection.session;
    if (!sid || sid === "__new__") {
      setMessages([]);
      return;
    }
    void loadHarnessMessages(hid, sid).then((rows) => {
      if (!alive || !rows) return;
      setMessages(rows);
    });
    return () => {
      alive = false;
    };
  }, [selection.harness, selection.session, tauriMode]);

  // Listen to live streaming harness replies injected via window.__DSB_HARNESS_EVENT__
  useEffect(() => {
    const handler = (evt: HarnessStreamEventPayload) => {
      if (!evt) return;
      if (evt.kind === "session" && evt.sessionId) {
        setSelection((prev) => ({ ...prev, session: evt.sessionId! }));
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
  }, []);

  // Helper to focus composer textarea smoothly after waking bar
  const focusComposerSoon = useCallback(() => {
    void focusBarWindow();
    window.setTimeout(() => {
      const el = document.querySelector<HTMLTextAreaElement>("textarea");
      el?.focus();
    }, 55);
  }, []);

  // Listen to native Rust lifecycle events (Double-Ctrl, Single-Ctrl, OutsideClick, PickCaptured, CursorLeft, Tray)
  useEffect(() => {
    if (!tauriMode) return;
    let disposed = false;
    const unsubs: (() => void)[] = [];

    const bind = async () => {
      unsubs.push(
        await listenTauriEvent("atp:double-ctrl", () => {
          if (leaveFallbackTimerRef.current) {
            window.clearTimeout(leaveFallbackTimerRef.current);
            leaveFallbackTimerRef.current = undefined;
          }
          setExpanded((prev) => {
            const next = !prev;
            if (next) focusComposerSoon();
            return next;
          });
        }),
      );

      unsubs.push(
        await listenTauriEvent("atp:single-ctrl", () => {
          if (pinnedRef.current) return;
          setExpanded(false);
        }),
      );

      unsubs.push(
        await listenTauriEvent("atp:outside-click", () => {
          if (pinnedRef.current) return;
          setExpanded(false);
        }),
      );

      unsubs.push(
        await listenTauriEvent("atp:cursor-left", () => {
          if (
            edgeRef.current === "floating" ||
            !expandedRef.current ||
            pinnedRef.current ||
            interactingRef.current
          ) {
            return;
          }
          if (leaveFallbackTimerRef.current) {
            window.clearTimeout(leaveFallbackTimerRef.current);
          }
          leaveFallbackTimerRef.current = window.setTimeout(() => {
            leaveFallbackTimerRef.current = undefined;
            if (
              edgeRef.current !== "floating" &&
              expandedRef.current &&
              !pinnedRef.current &&
              !interactingRef.current
            ) {
              setExpanded(false);
            }
          }, DEFAULT_MOTION_PARAMS.leaveRetractDelayMs);
        }),
      );

      unsubs.push(
        await listenTauriEvent<PickCapturedPayload>(
          "atp:pick-captured",
          (payload) => {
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
            setExpanded(true);
            focusComposerSoon();
          },
        ),
      );

      unsubs.push(
        await listenTauriEvent<{ edge: string }>("atp:dock-edge", (p) => {
          const raw = (p?.edge || "").toLowerCase();
          const mapped: DockEdge =
            raw === "top" ||
            raw === "bottom" ||
            raw === "left" ||
            raw === "right"
              ? raw
              : "floating";
          setOrientation((curOri) => {
            const validEdge = enforceEdgeRule(curOri, mapped);
            setEdge(validEdge);
            return curOri;
          });
        }),
      );

      unsubs.push(
        await listenTauriEvent<{ harness: string }>("atp:active-harness", (p) => {
          if (!p?.harness) return;
          const hid = fromBackendHarness(p.harness);
          setSelection((prev) =>
            prev.harness === hid ? prev : makeDefaultSelection(hid, liveCatalog),
          );
        }),
      );

      if (disposed) {
        unsubs.forEach((u) => u());
      }
    };

    void bind();
    return () => {
      disposed = true;
      if (leaveFallbackTimerRef.current) {
        window.clearTimeout(leaveFallbackTimerRef.current);
      }
      unsubs.forEach((u) => u());
    };
  }, [focusComposerSoon, liveCatalog, tauriMode]);

  // Report live interactive hit rects to Rust 60Hz click-through controller
  const reportHitRectsNow = useCallback(() => {
    if (!tauriMode) return;
    const nodes = document.querySelectorAll<HTMLElement>("[data-atp-hit]");
    const rects: HitRectDip[] = [];

    nodes.forEach((el) => {
      const kind = el.dataset.atpHit;
      const cs = window.getComputedStyle(el);
      if (cs.display === "none" || cs.visibility === "hidden") return;
      if (cs.pointerEvents === "none") return;
      if (parseFloat(cs.opacity || "1") < 0.02) return;

      const r = el.getBoundingClientRect();
      if (r.width < 2 || r.height < 2) return;

      if (kind === "window") {
        // Generous top padding covers hidden -top-6 drag handle & side padding covers resize handles
        rects.push({
          x: Math.max(0, Math.floor(r.left - 12)),
          y: Math.max(0, Math.floor(r.top - 28)),
          w: Math.ceil(r.width + 24),
          h: Math.ceil(r.height + 36),
        });
      } else {
        rects.push({
          x: Math.max(0, Math.floor(r.left - 4)),
          y: Math.max(0, Math.floor(r.top - 4)),
          w: Math.ceil(r.width + 8),
          h: Math.ceil(r.height + 8),
        });
      }
    });

    const sig = rects.map((r) => `${r.x},${r.y},${r.w},${r.h}`).join("|");
    if (sig !== lastHitSignatureRef.current) {
      lastHitSignatureRef.current = sig;
      void setBarHitRects(rects);
    }
  }, [tauriMode]);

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
    const t1 = window.setTimeout(schedule, 80);
    const t2 = window.setTimeout(schedule, 260);
    const t3 = window.setTimeout(schedule, 420);

    const mo = new MutationObserver(schedule);
    if (stageRef.current) {
      mo.observe(stageRef.current, {
        subtree: true,
        childList: true,
        attributes: true,
        attributeFilter: ["style", "class", "data-atp-hit"],
      });
    }

    const ro = new ResizeObserver(schedule);
    if (stageRef.current) {
      ro.observe(stageRef.current);
    }

    window.addEventListener("resize", schedule);
    return () => {
      if (rafId !== null) window.cancelAnimationFrame(rafId);
      window.clearTimeout(t1);
      window.clearTimeout(t2);
      window.clearTimeout(t3);
      mo.disconnect();
      ro.disconnect();
      window.removeEventListener("resize", schedule);
    };
  }, [
    tauriMode,
    expanded,
    edge,
    orientation,
    horizontalWidth,
    verticalWidth,
    anchorOffset,
    interacting,
    picks.length,
    unreadCount,
    reportHitRectsNow,
  ]);

  // Handlers
  const handleExpand = useCallback(
    (reason: TriggerReason) => {
      if (leaveFallbackTimerRef.current) {
        window.clearTimeout(leaveFallbackTimerRef.current);
        leaveFallbackTimerRef.current = undefined;
      }
      setExpanded(true);
      if (reason === "click-bar" || reason.startsWith("double-ctrl")) {
        focusComposerSoon();
      }
    },
    [focusComposerSoon],
  );

  const handleRetract = useCallback((_reason: TriggerReason) => {
    setExpanded(false);
  }, []);

  const handleDockEdgeChange = useCallback(
    (nextEdge: DockEdge) => {
      const valid = enforceEdgeRule(orientation, nextEdge);
      setEdge(valid);
      setAnchorOffset({ x: 0, y: 0 });
      setExpanded(true);
    },
    [orientation],
  );

  const handleSwitchOrientation = useCallback(() => {
    setOrientation((prev) => {
      const next: BarOrientation =
        prev === "horizontal" ? "vertical" : "horizontal";
      setEdge((curEdge) => enforceEdgeRule(next, curEdge));
      return next;
    });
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
    // In desktop mode, remind user cleanly via a lightweight assistant hint if they click the crosshair button
    setMessages((prev) => [
      ...prev,
      {
        id: `hint-${Date.now()}`,
        role: "assistant",
        text: "按住 **Ctrl** 在屏幕任意控件上点选或框选即可自动拾取并带入此悬浮条（松开 Ctrl 立即呈现极简胶囊）。",
      },
    ]);
  }, [tauriMode]);

  const handleRemovePick = useCallback((id: string) => {
    setPicks((prev) => prev.filter((p) => p.id !== id));
  }, []);

  const handleClearPicks = useCallback(() => setPicks([]), []);

  const handleClearThread = useCallback(() => {
    if (activeTurnIdRef.current) {
      void cancelHarnessTurn(activeTurnIdRef.current);
      activeTurnIdRef.current = null;
    }
    activeAssistantMsgIdRef.current = null;
    setIsRunning(false);
    setMessages([]);
    setSelection((prev) => ({ ...prev, session: "__new__" }));
  }, []);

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
      taskbarHeightPx,
    }),
    [taskbarHeightPx],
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
        onMouseDown={() => {
          if (tauriMode) void focusBarWindow();
        }}
        className="relative h-screen w-screen overflow-hidden bg-transparent select-none"
      >
        <DockMotionShell
          edge={edge}
          orientation={orientation}
          expanded={expanded}
          pinned={pinned}
          interactionLocked={interacting}
          unreadCount={unreadCount}
          widthPx={activeWidthPx}
          anchorOffset={anchorOffset}
          harness={selection.harness}
          scheme={scheme}
          polarity={effectivePolarity}
          motion={motionParams}
          onExpand={handleExpand}
          onRetract={handleRetract}
          onWidthChange={handleWidthChange}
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
              picks={picks}
              pinned={pinned}
              dockEdge={edge}
              onDockEdgeChange={handleDockEdgeChange}
              onResetCenter={handleResetCenter}
              defaultPanelOpen={false}
              panelDirection={panelDirection}
              panelAlign={panelAlign}
              unreadCount={unreadCount}
              latestAssistantText={latestAssistantText}
              onMarkRead={() => setUnreadCount(0)}
              onSelectionChange={setSelection}
              onSchemeChange={setScheme}
              onPolarityChange={setThemePreference}
              onThemePreferenceChange={setThemePreference}
              onAddPick={handleAddPick}
              onRemovePick={handleRemovePick}
              onClearPicks={handleClearPicks}
              onTogglePin={() => setPinned((v) => !v)}
              onSwitchOrientation={handleSwitchOrientation}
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
              picks={picks}
              pinned={pinned}
              dockSide={verticalDockSide}
              dockEdge={edge}
              onDockEdgeChange={handleDockEdgeChange}
              onResetCenter={handleResetCenter}
              defaultPanelOpen={false}
              onSelectionChange={setSelection}
              onSchemeChange={setScheme}
              onPolarityChange={setThemePreference}
              onThemePreferenceChange={setThemePreference}
              onAddPick={handleAddPick}
              onRemovePick={handleRemovePick}
              onClearPicks={handleClearPicks}
              onTogglePin={() => setPinned((v) => !v)}
              onSwitchOrientation={handleSwitchOrientation}
              onClearThread={handleClearThread}
              onInteractChange={setInteracting}
              verticalHeightClass="h-[540px]"
            />
          )}
        </DockMotionShell>
      </div>
    </HarnessRuntime>
  );
}

export default DesktopBarApp;
