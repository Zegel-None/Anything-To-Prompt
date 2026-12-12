import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type CSSProperties,
  type FC,
  type MouseEvent as ReactMouseEvent,
  type PointerEvent as ReactPointerEvent,
  type ReactNode,
} from "react";
import {
  ArrowDownToLine,
  ArrowLeftToLine,
  ArrowRightToLine,
  ArrowUpToLine,
  LocateFixed,
  Move,
  MoveHorizontal,
  MoveVertical,
  PanelBottom,
  PanelRight,
} from "lucide-react";
import { getBrandTokens } from "../brandThemes";
import type {
  CompanyHarnessId,
  SchemeId,
  ThemePolarity,
} from "../commandMatrix";
import {
  computeCollapsedHandleVisuals,
  getEdgeBreathPalette,
  type BarOrientation,
  type DockEdge,
  type DockMotionParams,
} from "../motionConfig";
import {
  DRAG_MOVED_ENOUGH_PX,
  STAGE_UNION_LEAVE_MARGIN_PX,
  bridgeWindowRectToDockedEdge,
  computeUnionHitRect,
  computeVerticalHeightResize,
  computeWidthResize,
  detectFloatingSnapCandidate,
  isPointerInTopHandleProximity,
  isPointInUnionWithMargin,
  shouldSuppressRehoverAfterRetract,
} from "../dockStateLogic";
import type { HitRectDip } from "../tauriBridge";

export type TriggerReason =
  | "hover-bar"
  | "hover-edge"
  | "click-bar"
  | "double-ctrl-docked"
  | "double-ctrl-floating"
  | "leave-retract"
  | "blur-dismiss"
  | "drag-move"
  | "resize-width"
  | "center-reset"
  | "manual";

export interface AnchorOffset {
  x: number;
  y: number;
}

interface DockMotionShellProps {
  edge: DockEdge;
  orientation: BarOrientation;
  expanded: boolean;
  pinned: boolean;
  /** True when summoned via Double-Ctrl / click / drag-dock / internal interaction (only outside-click or Single-Ctrl hides) */
  lockedOpen?: boolean;
  /** True while user is typing, has 7-col menu open, or has horizontal message drawer open */
  interactionLocked?: boolean;
  /** Number of unread incoming replies (shows subtle unread peek strip on collapsed edges) */
  unreadCount?: number;
  /** True when the bound conversation is currently running / thinking / generating */
  working?: boolean;
  /** Current live window width (px), freely resizable by user */
  widthPx: number;
  /** Current live vertical dock height (px), freely resizable via top/bottom edges (#3) */
  heightPx?: number;
  /** Free position offset from screen center (px): X used by top/bottom/floating, Y used by left/right/floating */
  anchorOffset: AnchorOffset;
  harness: CompanyHarnessId;
  scheme: SchemeId;
  polarity: ThemePolarity;
  motion: DockMotionParams;
  /** Option B: hide collapsed edge hairline & disable hover-peek when a fullscreen game occludes this monitor */
  suppressCollapsedEdge?: boolean;
  onExpand: (reason: TriggerReason) => void;
  onRetract: (reason: TriggerReason) => void;
  onWindowEnter?: () => void;
  onLockOpen?: () => void;
  onDragStateChange?: (dragging: boolean) => void;
  onDragDiag?: (phase: "begin" | "step" | "end", detail: string) => void;
  onWidthChange: (nextWidthPx: number, nextOffsetX?: number) => void;
  onHeightChange?: (nextHeightPx: number, nextOffsetY?: number) => void;
  onToggleOrientation?: () => void;
  onAnchorOffsetChange: (next: AnchorOffset) => void;
  onDockEdgeChange?: (next: DockEdge, nextOffset?: AnchorOffset) => void;
  onResetCenter: () => void;
  children: ReactNode;
}

/**
 * Production-grade Dock, Motion, QQ-Style Free-Position Drag & Width-Resize controller shell.
 * - All four docked edges: always show an ultra-slim 2px low-profile hairline when idle for easy visual
 *   location, paired with a generous invisible hover/click hit zone (22px top/bottom, 18px left/right).
 * - QQ-style seamless dragging: drag from top grip OR any empty bar rim; peel off docked edges live mid-drag with 0px jump;
 *   snap onto any allowed edge at the exact drop position without flashing, teleporting, or auto-hiding.
 * - Legacy state-machine parity: summoned / clicked / docked-after-drag windows stay open (lockedOpen) until outside-click or Single-Ctrl;
 *   only unclicked edge hover-peek auto-retracts when cursor leaves.
 */
export const DockMotionShell: FC<DockMotionShellProps> = ({
  edge,
  orientation,
  expanded,
  pinned,
  lockedOpen = false,
  interactionLocked = false,
  unreadCount = 0,
  working = false,
  widthPx,
  heightPx,
  anchorOffset,
  harness,
  scheme,
  polarity,
  motion,
  suppressCollapsedEdge = false,
  onExpand,
  onRetract,
  onWindowEnter,
  onLockOpen,
  onDragStateChange,
  onDragDiag,
  onWidthChange,
  onHeightChange,
  onToggleOrientation,
  onAnchorOffsetChange,
  onDockEdgeChange,
  onResetCenter,
  children,
}) => {
  const [handleHovered, setHandleHovered] = useState(false);
  const [retractCountdown, setRetractCountdown] = useState(false);
  const [dragHandleHovered, setDragHandleHovered] = useState(false);
  const [handleProximityVisible, setHandleProximityVisible] = useState(false);
  const [dragHandleFocused, setDragHandleFocused] = useState(false);
  const [isDragging, setIsDragging] = useState(false);
  const [snapPreviewEdge, setSnapPreviewEdge] = useState<DockEdge | null>(null);
  const [isResizing, setIsResizing] = useState<
    "left" | "right" | "top" | "bottom" | null
  >(null);
  const [edgeJustSwitched, setEdgeJustSwitched] = useState(false);

  const windowRef = useRef<HTMLDivElement>(null);
  const hoverTimerRef = useRef<number | undefined>(undefined);
  const leaveTimerRef = useRef<number | undefined>(undefined);
  const handleHideTimerRef = useRef<number | undefined>(undefined);
  const marginWatchCleanupRef = useRef<(() => void) | null>(null);
  const pointerInsideWindowRef = useRef<boolean>(false);
  const prevEdgeRef = useRef<DockEdge>(edge);
  const prevExpandedRef = useRef<boolean>(expanded);
  const lastRetractAtRef = useRef<number>(0);

  const dragStartRef = useRef<{
    pointerId: number;
    pointerX: number;
    pointerY: number;
    originX: number;
    originY: number;
    stageW: number;
    stageH: number;
    winW: number;
    winH: number;
    startedEdge: DockEdge;
    activeEdge: DockEdge;
    startedFromDragHandle: boolean;
    liveOffset: AnchorOffset;
    moved: boolean;
    maxMoveDist: number;
    movedEnough: boolean;
    undockedInDrag: boolean;
    lastLoggedMovedEnough: boolean;
    lastLoggedSnap: DockEdge | null;
    lastLoggedUndocked: boolean;
  } | null>(null);

  const resizeStartRef = useRef<{
    side: "left" | "right" | "top" | "bottom";
    pointerX: number;
    pointerY: number;
    startWidth: number;
    startHeight: number;
    startOffsetX: number;
    startOffsetY: number;
    stageW: number;
    workH: number;
  } | null>(null);

  const stopMarginWatch = useCallback(() => {
    if (marginWatchCleanupRef.current) {
      marginWatchCleanupRef.current();
      marginWatchCleanupRef.current = null;
    }
  }, []);

  const cancelHandleHideTimer = useCallback(() => {
    if (handleHideTimerRef.current !== undefined) {
      window.clearTimeout(handleHideTimerRef.current);
      handleHideTimerRef.current = undefined;
    }
  }, []);

  const scheduleHandleHide = useCallback(() => {
    cancelHandleHideTimer();
    handleHideTimerRef.current = window.setTimeout(() => {
      handleHideTimerRef.current = undefined;
      setHandleProximityVisible(false);
    }, 150);
  }, [cancelHandleHideTimer]);

  const clearTimers = useCallback(() => {
    if (hoverTimerRef.current !== undefined) {
      window.clearTimeout(hoverTimerRef.current);
      hoverTimerRef.current = undefined;
    }
    if (leaveTimerRef.current !== undefined) {
      window.clearTimeout(leaveTimerRef.current);
      leaveTimerRef.current = undefined;
    }
    cancelHandleHideTimer();
    stopMarginWatch();
    setRetractCountdown(false);
  }, [cancelHandleHideTimer, stopMarginWatch]);

  useEffect(() => clearTimers, [clearTimers]);

  // Suppress CSS coordinate-flip flicker for 1 frame whenever edge anchor system switches (e.g. floating <-> bottom/top/left/right)
  useEffect(() => {
    if (prevEdgeRef.current !== edge) {
      prevEdgeRef.current = edge;
      setEdgeJustSwitched(true);
      const id = window.requestAnimationFrame(() => {
        setEdgeJustSwitched(false);
      });
      return () => window.cancelAnimationFrame(id);
    }
  }, [edge]);

  const busy =
    interactionLocked || lockedOpen || isDragging || isResizing !== null;
  const pinnedLiveRef = useRef(pinned);
  const busyLiveRef = useRef(busy);
  const edgeLiveRef = useRef(edge);
  const expandedLiveRef = useRef(expanded);
  const taskbarInsetsLiveRef = useRef({
    top: motion.taskbarTopPx ?? 0,
    bottom: motion.taskbarHeightPx,
    left: motion.taskbarLeftPx ?? 0,
    right: motion.taskbarRightPx ?? 0,
  });
  pinnedLiveRef.current = pinned;
  busyLiveRef.current = busy;
  edgeLiveRef.current = edge;
  expandedLiveRef.current = expanded;
  taskbarInsetsLiveRef.current = {
    top: motion.taskbarTopPx ?? 0,
    bottom: motion.taskbarHeightPx,
    left: motion.taskbarLeftPx ?? 0,
    right: motion.taskbarRightPx ?? 0,
  };

  useEffect(() => {
    if (prevExpandedRef.current && !expanded) {
      lastRetractAtRef.current = performance.now();
      pointerInsideWindowRef.current = false;
      setHandleProximityVisible(false);
      setDragHandleHovered(false);
      setDragHandleFocused(false);
      clearTimers();
    }
    prevExpandedRef.current = expanded;
    if (expanded && hoverTimerRef.current !== undefined) {
      window.clearTimeout(hoverTimerRef.current);
      hoverTimerRef.current = undefined;
    }
  }, [clearTimers, expanded]);

  useEffect(() => {
    if (suppressCollapsedEdge && !expanded) {
      setHandleHovered(false);
      if (hoverTimerRef.current !== undefined) {
        window.clearTimeout(hoverTimerRef.current);
        hoverTimerRef.current = undefined;
      }
    }
  }, [suppressCollapsedEdge, expanded]);

  useEffect(() => {
    if (pinned || busy || edge === "floating") {
      if (leaveTimerRef.current !== undefined) {
        window.clearTimeout(leaveTimerRef.current);
        leaveTimerRef.current = undefined;
      }
      stopMarginWatch();
      setRetractCountdown(false);
    }
  }, [pinned, busy, edge, stopMarginWatch]);

  // Safety cleanup so drag/resize state can NEVER get stuck if pointer releases outside WebView or window blurs
  useEffect(() => {
    if (!isDragging && isResizing === null) return;
    const cancelAll = () => {
      dragStartRef.current = null;
      resizeStartRef.current = null;
      setIsDragging(false);
      setIsResizing(null);
      setSnapPreviewEdge(null);
      onDragStateChange?.(false);
    };
    window.addEventListener("pointerup", cancelAll);
    window.addEventListener("pointercancel", cancelAll);
    window.addEventListener("blur", cancelAll);
    return () => {
      window.removeEventListener("pointerup", cancelAll);
      window.removeEventListener("pointercancel", cancelAll);
      window.removeEventListener("blur", cancelAll);
    };
  }, [isDragging, isResizing, onDragStateChange]);

  const measureExpandedUnionRect = useCallback((): HitRectDip | null => {
    const scope = windowRef.current?.parentElement ?? document;
    const stageRect = windowRef.current?.parentElement?.getBoundingClientRect();
    const stageW = stageRect?.width ?? window.innerWidth;
    const stageH = stageRect?.height ?? window.innerHeight;
    const nodeSet = new Set<HTMLElement>();
    scope
      .querySelectorAll<HTMLElement>(
        '[data-atp-hit="window"], [data-atp-hit="drag-handle"], [data-atp-hit="popup"], [data-atp-hit="edge"]',
      )
      .forEach((el) => nodeSet.add(el));
    // Also include document.body portaled popups (e.g. capsule hover detail cards)
    document
      .querySelectorAll<HTMLElement>('[data-atp-hit="popup"]')
      .forEach((el) => nodeSet.add(el));
    const rects: HitRectDip[] = [];
    nodeSet.forEach((el) => {
      const cs = window.getComputedStyle(el);
      if (cs.display === "none" || cs.visibility === "hidden") return;
      const r = el.getBoundingClientRect();
      if (r.width < 2 || r.height < 2) return;
      const kind = el.dataset.atpHit;
      if (kind === "window") {
        rects.push(
          bridgeWindowRectToDockedEdge(
            {
              x: Math.max(0, Math.floor(r.left - 16)),
              y: Math.max(0, Math.floor(r.top - 44)),
              w: Math.ceil(r.width + 32),
              h: Math.ceil(r.height + 56),
            },
            edgeLiveRef.current,
            stageW,
            stageH,
            taskbarInsetsLiveRef.current,
          ),
        );
      } else {
        rects.push({
          x: Math.max(0, Math.floor(r.left - 8)),
          y: Math.max(0, Math.floor(r.top - 8)),
          w: Math.ceil(r.width + 16),
          h: Math.ceil(r.height + 16),
        });
      }
    });
    return computeUnionHitRect(rects);
  }, []);

  const scheduleLeaveRetract = useCallback(() => {
    if (
      edgeLiveRef.current === "floating" ||
      !expandedLiveRef.current ||
      pinnedLiveRef.current ||
      busyLiveRef.current
    ) {
      return;
    }
    if (leaveTimerRef.current !== undefined) {
      window.clearTimeout(leaveTimerRef.current);
    }
    const delayMs = Math.max(260, motion.leaveRetractDelayMs);
    setRetractCountdown(true);
    leaveTimerRef.current = window.setTimeout(() => {
      leaveTimerRef.current = undefined;
      setRetractCountdown(false);
      if (
        pointerInsideWindowRef.current ||
        !expandedLiveRef.current ||
        pinnedLiveRef.current ||
        busyLiveRef.current ||
        edgeLiveRef.current === "floating"
      ) {
        return;
      }
      onRetract("leave-retract");
    }, delayMs);
  }, [motion.leaveRetractDelayMs, onRetract]);

  const handleEdgeEnter = () => {
    setHandleHovered(true);
    if (expanded) return;
    // Prevent same-second retract -> re-hover flapping right after the bar collapses under cursor
    if (
      shouldSuppressRehoverAfterRetract(
        performance.now(),
        lastRetractAtRef.current,
      )
    ) {
      return;
    }
    clearTimers();
    const isSideEdge = edge === "left" || edge === "right";
    hoverTimerRef.current = window.setTimeout(() => {
      hoverTimerRef.current = undefined;
      onExpand(isSideEdge ? "hover-edge" : "hover-bar");
    }, motion.hoverExpandDelayMs);
  };

  const handleEdgeLeave = () => {
    setHandleHovered(false);
    if (hoverTimerRef.current !== undefined) {
      window.clearTimeout(hoverTimerRef.current);
      hoverTimerRef.current = undefined;
    }
  };

  const handleWindowEnter = () => {
    pointerInsideWindowRef.current = true;
    stopMarginWatch();
    if (leaveTimerRef.current !== undefined) {
      window.clearTimeout(leaveTimerRef.current);
      leaveTimerRef.current = undefined;
    }
    setRetractCountdown(false);
    onWindowEnter?.();
  };

  const handleWindowMouseMove = (e: ReactMouseEvent<HTMLDivElement>) => {
    if (!expanded) return;
    const winEl = windowRef.current;
    if (!winEl) return;
    const inBand = isPointerInTopHandleProximity(
      e.clientX,
      e.clientY,
      winEl.getBoundingClientRect(),
    );
    if (inBand) {
      cancelHandleHideTimer();
      setHandleProximityVisible(true);
    } else if (!dragHandleHovered) {
      scheduleHandleHide();
    }
  };

  const handleWindowLeave = (e: ReactMouseEvent<HTMLDivElement>) => {
    scheduleHandleHide();
    if (edge === "floating" || !expanded || pinned || busy) return;
    pointerInsideWindowRef.current = false;
    const union = measureExpandedUnionRect();
    if (
      isPointInUnionWithMargin(
        e.clientX,
        e.clientY,
        union,
        STAGE_UNION_LEAVE_MARGIN_PX,
      )
    ) {
      // Pointer is still within the 24px outer tolerance envelope or inside a portaled
      // [data-atp-hit="popup"] hover card. Watch subsequent mousemove events so staying over the
      // hover card or returning to the bar keeps it seamlessly open, while leaving all active hit
      // rects starts the >=260ms retract timer.
      stopMarginWatch();
      const onMove = (ev: MouseEvent) => {
        if (
          pointerInsideWindowRef.current ||
          !expandedLiveRef.current ||
          pinnedLiveRef.current ||
          busyLiveRef.current ||
          edgeLiveRef.current === "floating"
        ) {
          stopMarginWatch();
          return;
        }
        const liveUnion = measureExpandedUnionRect();
        if (
          !isPointInUnionWithMargin(
            ev.clientX,
            ev.clientY,
            liveUnion,
            STAGE_UNION_LEAVE_MARGIN_PX,
          )
        ) {
          pointerInsideWindowRef.current = false;
          stopMarginWatch();
          scheduleLeaveRetract();
        }
      };
      window.addEventListener("mousemove", onMove, { passive: true });
      marginWatchCleanupRef.current = () => {
        window.removeEventListener("mousemove", onMove);
      };
      return;
    }
    scheduleLeaveRetract();
  };

  /* ===== QQ-Style Continuous Drag-to-Reposition & Seamless Live Edge Docking ===== */
  const beginDrag = (e: ReactPointerEvent<HTMLDivElement>, immediate: boolean) => {
    if (e.button !== 0) return;
    const stageEl = windowRef.current?.parentElement;
    const stageRect = stageEl?.getBoundingClientRect();
    const winRect = windowRef.current?.getBoundingClientRect();
    pointerInsideWindowRef.current = true;
    onLockOpen?.();
    clearTimers();
    dragStartRef.current = {
      pointerId: e.pointerId,
      pointerX: e.clientX,
      pointerY: e.clientY,
      originX: anchorOffset.x,
      originY: anchorOffset.y,
      stageW: stageRect?.width ?? 1200,
      stageH: stageRect?.height ?? 670,
      winW: winRect?.width ?? widthPx,
      winH: winRect?.height ?? (orientation === "vertical" ? 540 : 88),
      startedEdge: edge,
      activeEdge: edge,
      startedFromDragHandle: immediate,
      liveOffset: { ...anchorOffset },
      moved: immediate,
      maxMoveDist: 0,
      movedEnough: false,
      undockedInDrag: false,
      lastLoggedMovedEnough: false,
      lastLoggedSnap: null,
      lastLoggedUndocked: false,
    };
    if (immediate) {
      setIsDragging(true);
      onDragStateChange?.(true);
      onDragDiag?.(
        "begin",
        `started_edge=${edge} moved_enough=false snap_preview=none undocked_in_drag=false handle=true pt=(${Math.round(e.clientX)},${Math.round(e.clientY)})`,
      );
      try {
        windowRef.current?.setPointerCapture(e.pointerId);
      } catch {
        // ignore if capture unavailable
      }
    }
  };

  const onDragPointerDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    if ((e.target as HTMLElement).closest("button")) return;
    e.preventDefault();
    e.stopPropagation();
    beginDrag(e, true);
  };

  const onWindowShellPointerDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    const target = e.target as HTMLElement | null;
    if (!target) return;
    // Never hijack clicks on interactive controls, inputs, buttons, popups, or resize handles
    if (
      target.closest(
        'button, textarea, input, select, a, [contenteditable="true"], [role="button"], [role="menu"], [role="dialog"], [role="separator"], [data-atp-hit="popup"], [data-drag-handle="true"], [data-no-drag]',
      )
    ) {
      return;
    }
    beginDrag(e, false);
  };

  const onDragPointerMove = (e: ReactPointerEvent<HTMLDivElement>) => {
    const st = dragStartRef.current;
    if (!st) return;
    const dx = e.clientX - st.pointerX;
    const dy = e.clientY - st.pointerY;
    const movedDistancePx = Math.hypot(dx, dy);
    if (movedDistancePx > st.maxMoveDist) {
      st.maxMoveDist = movedDistancePx;
    }

    if (!st.moved) {
      if (movedDistancePx < 4) return;
      st.moved = true;
      setIsDragging(true);
      onDragStateChange?.(true);
      onDragDiag?.(
        "begin",
        `started_edge=${st.startedEdge} moved_enough=false snap_preview=none undocked_in_drag=false handle=false pt=(${Math.round(e.clientX)},${Math.round(e.clientY)})`,
      );
      try {
        windowRef.current?.setPointerCapture(st.pointerId);
      } catch {
        // ignore
      }
    }

    if (movedDistancePx >= DRAG_MOVED_ENOUGH_PX) {
      st.movedEnough = true;
    }

    const { stageW, stageH, winW, winH } = st;
    const gapPx = motion.edgeGapPx;
    const tbTop = motion.taskbarTopPx ?? 0;
    const tbBottom = motion.taskbarHeightPx;
    const tbLeft = motion.taskbarLeftPx ?? 0;
    const tbRight = motion.taskbarRightPx ?? 0;
    const workW = Math.max(320, stageW - tbLeft - tbRight);
    const workH = Math.max(240, stageH - tbTop - tbBottom);
    const workCenterX = tbLeft + workW / 2;
    const workCenterY = tbTop + workH / 2;
    const maxOffsetX = Math.max(0, Math.floor((workW - winW) / 2 - gapPx));
    const maxOffsetY = Math.max(0, Math.floor((workH - winH) / 2 - gapPx));

    const clamp = (v: number, min: number, max: number) =>
      Math.max(min, Math.min(max, v));

    const emitStepDiagIfChanged = (candidate: DockEdge | null) => {
      if (
        st.lastLoggedMovedEnough !== st.movedEnough ||
        st.lastLoggedSnap !== candidate ||
        st.lastLoggedUndocked !== st.undockedInDrag
      ) {
        st.lastLoggedMovedEnough = st.movedEnough;
        st.lastLoggedSnap = candidate;
        st.lastLoggedUndocked = st.undockedInDrag;
        onDragDiag?.(
          "step",
          `started_edge=${st.startedEdge} moved_enough=${st.movedEnough} snap_preview=${candidate ?? "none"} undocked_in_drag=${st.undockedInDrag} pt=(${Math.round(e.clientX)},${Math.round(e.clientY)})`,
        );
      }
    };

    // Seamless live QQ undock mid-drag when pulling inward off any docked edge (0px jump!)
    if (st.activeEdge !== "floating" && onDockEdgeChange) {
      const inward =
        st.activeEdge === "top"
          ? dy
          : st.activeEdge === "bottom"
            ? -dy
            : st.activeEdge === "left"
              ? dx
              : -dx;
      if (inward >= 36) {
        let floatOriginX = st.originX;
        let floatOriginY = st.originY;
        if (st.activeEdge === "top") {
          floatOriginY = -(workH / 2 - Math.max(gapPx, 28) - winH / 2);
        } else if (st.activeEdge === "bottom") {
          floatOriginY = workH / 2 - gapPx - winH / 2;
        } else if (st.activeEdge === "left") {
          floatOriginX = -(workW / 2 - gapPx - winW / 2);
        } else if (st.activeEdge === "right") {
          floatOriginX = workW / 2 - gapPx - winW / 2;
        }
        st.activeEdge = "floating";
        st.undockedInDrag = true;
        st.originX = Math.round(clamp(floatOriginX, -maxOffsetX, maxOffsetX));
        st.originY = Math.round(clamp(floatOriginY, -maxOffsetY, maxOffsetY));
        const nextOff: AnchorOffset = {
          x: Math.round(clamp(st.originX + dx, -maxOffsetX, maxOffsetX)),
          y: Math.round(clamp(st.originY + dy, -maxOffsetY, maxOffsetY)),
        };
        st.liveOffset = nextOff;
        setSnapPreviewEdge(null);
        emitStepDiagIfChanged(null);
        onDockEdgeChange("floating", nextOff);
        return;
      }
    }

    if (st.activeEdge === "floating") {
      const nextOff: AnchorOffset = {
        x: Math.round(clamp(st.originX + dx, -maxOffsetX, maxOffsetX)),
        y: Math.round(clamp(st.originY + dy, -maxOffsetY, maxOffsetY)),
      };
      st.liveOffset = nextOff;
      onAnchorOffsetChange(nextOff);

      let candidate: DockEdge | null = null;
      if (onDockEdgeChange) {
        const winTop = workCenterY + nextOff.y - winH / 2;
        const winBottom = workCenterY + nextOff.y + winH / 2;
        const winLeft = workCenterX + nextOff.x - winW / 2;
        const winRight = workCenterX + nextOff.x + winW / 2;
        candidate = detectFloatingSnapCandidate({
          clientX: e.clientX,
          clientY: e.clientY,
          stageW,
          workH,
          workLeft: tbLeft,
          workTop: tbTop,
          workRight: stageW - tbRight,
          workBottom: stageH - tbBottom,
          winLeft,
          winRight,
          winTop,
          winBottom,
          orientation,
          gapPx,
          movedDistancePx,
          startedFromDragHandle: st.startedFromDragHandle,
        });
        setSnapPreviewEdge(candidate);
      }
      emitStepDiagIfChanged(candidate);
    } else if (st.activeEdge === "top" || st.activeEdge === "bottom") {
      const nextOff: AnchorOffset = {
        x: Math.round(clamp(st.originX + dx, -maxOffsetX, maxOffsetX)),
        y: 0,
      };
      st.liveOffset = nextOff;
      onAnchorOffsetChange(nextOff);
      setSnapPreviewEdge(null);
      emitStepDiagIfChanged(null);
    } else if (st.activeEdge === "left" || st.activeEdge === "right") {
      const nextOff: AnchorOffset = {
        x: 0,
        y: Math.round(clamp(st.originY + dy, -maxOffsetY, maxOffsetY)),
      };
      st.liveOffset = nextOff;
      onAnchorOffsetChange(nextOff);
      setSnapPreviewEdge(null);
      emitStepDiagIfChanged(null);
    }
  };

  const onDragPointerUp = (e: ReactPointerEvent<HTMLDivElement>) => {
    const st = dragStartRef.current;
    if (!st) return;
    const wasDragging = st.moved;
    const pendingSnap = snapPreviewEdge;
    const finalOffset = st.liveOffset;
    const startedEdge = st.startedEdge;
    const movedEnough = st.movedEnough;
    const undockedInDrag = st.undockedInDrag;
    dragStartRef.current = null;
    if (windowRef.current?.hasPointerCapture(e.pointerId)) {
      try {
        windowRef.current.releasePointerCapture(e.pointerId);
      } catch {
        // ignore
      }
    }
    if (!wasDragging) return;
    onDragDiag?.(
      "end",
      `started_edge=${startedEdge} moved_enough=${movedEnough} snap_preview=${pendingSnap ?? "none"} undocked_in_drag=${undockedInDrag}`,
    );
    setIsDragging(false);
    setSnapPreviewEdge(null);
    onDragStateChange?.(false);

    if (pendingSnap && onDockEdgeChange) {
      if (pendingSnap === "top" || pendingSnap === "bottom") {
        onDockEdgeChange(pendingSnap, { x: finalOffset.x, y: 0 });
      } else if (pendingSnap === "left" || pendingSnap === "right") {
        onDockEdgeChange(pendingSnap, { x: 0, y: finalOffset.y });
      } else {
        onDockEdgeChange(pendingSnap, finalOffset);
      }
    }
  };

  /* ===== Edge Resizing: Horizontal Center-Symmetric (#15) & Vertical Width/Height (#3) ===== */
  const minW =
    orientation === "horizontal"
      ? motion.minHorizontalWidthPx
      : motion.minVerticalWidthPx;
  const maxW =
    orientation === "horizontal"
      ? motion.maxHorizontalWidthPx
      : motion.maxVerticalWidthPx;
  const minH = motion.minVerticalHeightPx ?? 320;
  const maxH = motion.maxVerticalHeightPx ?? 860;
  const liveHeightPx = heightPx ?? motion.verticalHeightPx ?? 540;

  const startResize =
    (side: "left" | "right" | "top" | "bottom") =>
    (e: ReactPointerEvent<HTMLDivElement>) => {
      e.preventDefault();
      e.stopPropagation();
      const stageEl = windowRef.current?.parentElement;
      const stageRect = stageEl?.getBoundingClientRect();
      const stageW = stageRect?.width ?? 1200;
      const stageH = stageRect?.height ?? 800;
      const workW = Math.max(
        320,
        stageW - (motion.taskbarLeftPx ?? 0) - (motion.taskbarRightPx ?? 0),
      );
      const workH = Math.max(
        360,
        stageH - motion.taskbarHeightPx - (motion.taskbarTopPx ?? 0),
      );
      const measuredH =
        windowRef.current?.getBoundingClientRect().height ?? liveHeightPx;
      resizeStartRef.current = {
        side,
        pointerX: e.clientX,
        pointerY: e.clientY,
        startWidth: widthPx,
        startHeight: Math.round(
          measuredH > 0 ? Math.min(liveHeightPx, measuredH) : liveHeightPx,
        ),
        startOffsetX: anchorOffset.x,
        startOffsetY: anchorOffset.y,
        stageW: workW,
        workH,
      };
      setIsResizing(side);
      e.currentTarget.setPointerCapture(e.pointerId);
    };

  const moveResize = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (!isResizing || !resizeStartRef.current) return;
    const st = resizeStartRef.current;
    if (st.side === "left" || st.side === "right") {
      if (edge === "left" && st.side !== "right") return;
      if (edge === "right" && st.side !== "left") return;
      const dx = e.clientX - st.pointerX;
      const res = computeWidthResize({
        orientation,
        edge,
        side: st.side,
        dx,
        startW: st.startWidth,
        startOffsetX: st.startOffsetX,
        minW,
        maxW,
        stageW: st.stageW,
        gapPx: motion.edgeGapPx,
      });
      if (edge === "left" || edge === "right") {
        onWidthChange(res.width);
      } else {
        onWidthChange(res.width, res.offsetX);
      }
      return;
    }

    if (orientation !== "vertical" || !onHeightChange) return;
    if (edge === "top" && st.side !== "bottom") return;
    if (edge === "bottom" && st.side !== "top") return;
    const dy = e.clientY - st.pointerY;
    const res = computeVerticalHeightResize({
      edge,
      side: st.side,
      dy,
      startH: st.startHeight,
      startOffsetY: st.startOffsetY,
      minH,
      maxH,
      workH: st.workH,
      gapPx: motion.edgeGapPx,
    });
    if (edge === "top" || edge === "bottom") {
      onHeightChange(res.height);
    } else {
      onHeightChange(res.height, res.offsetY);
    }
  };

  const endResize = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (!isResizing) return;
    setIsResizing(null);
    resizeStartRef.current = null;
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
  };

  const tokens = getBrandTokens(harness, scheme, polarity);
  const isLight = polarity === "light";
  const isHorizontalEdge = edge === "top" || edge === "bottom";
  const isSideEdge = edge === "left" || edge === "right";
  const isFloating = edge === "floating";

  const gap = motion.edgeGapPx;
  const taskbar = motion.taskbarHeightPx;
  const taskbarTop = motion.taskbarTopPx ?? 0;
  const taskbarLeft = motion.taskbarLeftPx ?? 0;
  const taskbarRight = motion.taskbarRightPx ?? 0;
  const centerShiftX = (taskbarLeft - taskbarRight) / 2;
  const centerShiftY = (taskbarTop - taskbar) / 2;
  const offX = edge === "left" || edge === "right" ? 0 : anchorOffset.x;
  const offY = edge === "top" || edge === "bottom" ? 0 : anchorOffset.y;
  const isOffCenter =
    (edge === "floating" && (anchorOffset.x !== 0 || anchorOffset.y !== 0)) ||
    ((edge === "top" || edge === "bottom") && anchorOffset.x !== 0) ||
    ((edge === "left" || edge === "right") && anchorOffset.y !== 0);

  /* ===== Compute Anchor Position & Transform for GPU-Accelerated Motion ===== */
  let anchorStyle: CSSProperties = {};
  let collapsedTransform = "";
  let expandedTransform = "translate3d(0, 0, 0) scale(1)";

  const responsiveWidthCap = `min(${widthPx}px, calc(100% - ${taskbarLeft + taskbarRight + 32}px))`;

  if (edge === "floating") {
    anchorStyle = {
      left: `calc(50% + ${centerShiftX + offX}px)`,
      top: `calc(50% + ${centerShiftY + offY}px)`,
      width: responsiveWidthCap,
    };
    expandedTransform = "translate3d(-50%, -50%, 0) scale(1)";
    collapsedTransform = `translate3d(-50%, calc(-50% + ${motion.summonTranslateYPx}px), 0) scale(${motion.summonScaleFrom})`;
  } else if (edge === "top") {
    // Reserve >=28px top clearance so the slim 22px 3-section handle strip stays 100% inside the viewport
    anchorStyle = {
      left: `calc(50% + ${centerShiftX + offX}px)`,
      top: `${taskbarTop + Math.max(gap, 28)}px`,
      width: responsiveWidthCap,
    };
    expandedTransform = "translate3d(-50%, 0, 0) scale(1)";
    collapsedTransform = "translate3d(-50%, calc(-100% - 36px), 0) scale(0.985)";
  } else if (edge === "bottom") {
    anchorStyle = {
      left: `calc(50% + ${centerShiftX + offX}px)`,
      bottom: `${taskbar + gap}px`,
      width: responsiveWidthCap,
    };
    expandedTransform = "translate3d(-50%, 0, 0) scale(1)";
    collapsedTransform = "translate3d(-50%, calc(100% + 28px), 0) scale(0.985)";
  } else if (edge === "left") {
    anchorStyle = {
      left: `${taskbarLeft + gap}px`,
      top: `calc(50% + ${centerShiftY + offY}px)`,
      width: responsiveWidthCap,
    };
    expandedTransform = "translate3d(0, -50%, 0) scale(1)";
    collapsedTransform = "translate3d(calc(-100% - 28px), -50%, 0) scale(0.985)";
  } else if (edge === "right") {
    anchorStyle = {
      right: `${taskbarRight + gap}px`,
      top: `calc(50% + ${centerShiftY + offY}px)`,
      width: responsiveWidthCap,
    };
    expandedTransform = "translate3d(0, -50%, 0) scale(1)";
    collapsedTransform = "translate3d(calc(100% + 28px), -50%, 0) scale(0.985)";
  }

  const durationMs = isFloating
    ? expanded
      ? motion.summonDurationMs
      : motion.dismissDurationMs
    : expanded
      ? motion.expandDurationMs
      : motion.retractDurationMs;

  const easing = isFloating
    ? motion.summonEasing
    : expanded
      ? motion.expandEasing
      : motion.retractEasing;

  const opacityDurationMs = Math.max(110, Math.round(durationMs * 0.72));
  const disableTransition =
    isDragging || isResizing !== null || edgeJustSwitched;

  // Tear down the promoted GPU layer (`visibility: hidden`, `willChange: auto`) once the
  // dismiss/retract transition finishes so Chromium DirectComposition can never leave a
  // partial-swap ghost tile behind on cross-DPI monitor switches.
  const [settledHidden, setSettledHidden] = useState<boolean>(() => !expanded);
  useEffect(() => {
    if (expanded) {
      setSettledHidden(false);
      return;
    }
    const delay = disableTransition
      ? 16
      : Math.max(durationMs, opacityDurationMs) + 48;
    const timer = window.setTimeout(() => setSettledHidden(true), delay);
    return () => window.clearTimeout(timer);
  }, [expanded, disableTransition, durationMs, opacityDurationMs]);

  const windowMotionStyle: CSSProperties = {
    ...anchorStyle,
    transform: expanded ? expandedTransform : collapsedTransform,
    opacity: expanded ? 1 : 0,
    visibility: !expanded && settledHidden ? "hidden" : "visible",
    pointerEvents: expanded ? "auto" : "none",
    transition: disableTransition
      ? "none"
      : `transform ${durationMs}ms ${easing}, opacity ${opacityDurationMs}ms ease`,
    willChange: expanded || !settledHidden ? "transform, opacity" : "auto",
  };

  /* ===== Collapsed Screen-Edge Hit Zone & Visual Handle Rules ===== */
  let handleHitStyle: CSSProperties = {};
  if (edge === "top") {
    // Only inset downward by 10px when no top taskbar exists (avoids Windows Snap Layouts bar at y=0)
    handleHitStyle = {
      top: `${taskbarTop > 0 ? taskbarTop : 10}px`,
      left: `calc(50% + ${centerShiftX + offX}px)`,
      transform: "translateX(-50%)",
      width: `${motion.handleLengthPx + 52}px`,
      height: "22px",
    };
  } else if (edge === "bottom") {
    handleHitStyle = {
      bottom: `${taskbar}px`,
      left: `calc(50% + ${centerShiftX + offX}px)`,
      transform: "translateX(-50%)",
      width: `${motion.handleLengthPx + 52}px`,
      height: "22px",
    };
  } else if (edge === "left") {
    handleHitStyle = {
      left: `${taskbarLeft}px`,
      top: `calc(50% + ${centerShiftY + offY}px)`,
      transform: "translateY(-50%)",
      width: "18px",
      height: orientation === "vertical" ? "280px" : "180px",
    };
  } else if (edge === "right") {
    handleHitStyle = {
      right: `${taskbarRight}px`,
      top: `calc(50% + ${centerShiftY + offY}px)`,
      transform: "translateY(-50%)",
      width: "18px",
      height: orientation === "vertical" ? "280px" : "180px",
    };
  }

  const collapsedHandleTransition =
    "width 180ms cubic-bezier(0.2, 0.8, 0.2, 1), height 180ms cubic-bezier(0.2, 0.8, 0.2, 1), background-color 180ms ease, box-shadow 180ms ease, opacity 180ms ease";

  const showWorkingBreath = Boolean(working && !expanded);
  const breathPalette = getEdgeBreathPalette(harness);
  const bloomInsets: CSSProperties =
    edge === "top"
      ? { top: "-2px", right: "-2px", bottom: "-5px", left: "-2px" }
      : edge === "bottom"
        ? { top: "-5px", right: "-2px", bottom: "-2px", left: "-2px" }
        : edge === "left"
          ? { top: "-2px", right: "-5px", bottom: "-2px", left: "-2px" }
          : { top: "-2px", right: "-2px", bottom: "-2px", left: "-5px" };

  const collapsedVisuals =
    edge !== "floating"
      ? computeCollapsedHandleVisuals({
          edge,
          isLight,
          hovered: handleHovered,
          unreadCount,
          working: showWorkingBreath,
          accentColor: tokens.accentColor,
          motion,
        })
      : null;

  const topBottomPillStyle: CSSProperties = collapsedVisuals
    ? {
        width: `${collapsedVisuals.widthPx}px`,
        height: `${collapsedVisuals.heightPx}px`,
        backgroundColor: collapsedVisuals.backgroundColor,
        boxShadow: collapsedVisuals.boxShadow,
        opacity: collapsedVisuals.opacity,
        transition: collapsedHandleTransition,
      }
    : {};

  const sideTabStyle: CSSProperties = collapsedVisuals
    ? {
        width: `${collapsedVisuals.widthPx}px`,
        height: `${collapsedVisuals.heightPx}px`,
        backgroundColor: collapsedVisuals.backgroundColor,
        boxShadow: collapsedVisuals.boxShadow,
        opacity: collapsedVisuals.opacity,
        transition: collapsedHandleTransition,
      }
    : {};

  const handleAlignCls =
    edge === "top"
      ? "items-start justify-center pt-1"
      : edge === "bottom"
        ? "items-end justify-center pb-1"
        : edge === "left"
          ? "items-center justify-start"
          : "items-center justify-end";

  const dragHandleAriaLabel = snapPreviewEdge
    ? snapPreviewEdge === "floating"
      ? "松手脱离停靠"
      : snapPreviewEdge === "top"
        ? "松手贴顶停靠"
        : snapPreviewEdge === "bottom"
          ? "松手贴底停靠"
          : snapPreviewEdge === "left"
            ? "松手贴左停靠"
            : "松手贴右停靠"
    : "按住拖动调整悬浮条停靠位置";

  const showLeftResize = edge !== "left";
  const showRightResize = edge !== "right";
  const showTopResize =
    orientation === "vertical" && Boolean(onHeightChange) && edge !== "top";
  const showBottomResize =
    orientation === "vertical" && Boolean(onHeightChange) && edge !== "bottom";

  return (
    <>
      {/* 1. Collapsed Screen-Edge Trigger Zone */}
      {!isFloating && !(suppressCollapsedEdge && !expanded) && (
        <div
          data-atp-hit="edge"
          role="button"
          tabIndex={expanded ? -1 : 0}
          aria-label={
            isSideEdge
              ? `${edge === "left" ? "左侧" : "右侧"}细线唤出把手${showWorkingBreath ? " · 对话思考中" : ""}`
              : `${edge === "top" ? "顶部" : "底部"}细线唤出把手${showWorkingBreath ? " · 对话思考中" : ""}`
          }
          title={
            isSideEdge
              ? `贴${edge === "left" ? "左" : "右"}停靠细线（悬停或点击即滑出${showWorkingBreath ? " · 对话思考中" : unreadCount > 0 ? ` · ${unreadCount} 条未读` : ""}）`
              : `悬停 ${motion.hoverExpandDelayMs}ms 或点击展开（${showWorkingBreath ? "对话思考中 · " : ""}低存在感贴边细线）`
          }
          onMouseEnter={handleEdgeEnter}
          onMouseLeave={handleEdgeLeave}
          onClick={(e) => {
            e.stopPropagation();
            onExpand("click-bar");
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter" || e.key === " ") {
              e.stopPropagation();
              onExpand("click-bar");
            }
          }}
          style={{
            ...handleHitStyle,
            opacity: expanded ? 0 : 1,
            pointerEvents: expanded ? "none" : "auto",
            transition: "opacity 160ms ease",
          }}
          className={`group/edge absolute z-30 flex cursor-pointer ${handleAlignCls}`}
        >
          {/* Top / Bottom: Ultra-slim 2px low-profile hairline (expands into directional optical breathing channel when working) */}
          {isHorizontalEdge && (
            <div className="relative flex items-center justify-center">
              <div
                style={topBottomPillStyle}
                className={`relative rounded-full ${
                  !showWorkingBreath && unreadCount > 0 ? "animate-pulse" : ""
                }`}
              >
                {showWorkingBreath && (
                  <>
                    <span
                      aria-hidden="true"
                      data-atp-breath-active="1"
                      data-atp-breath-harness={harness}
                      data-atp-breath-axis="horizontal"
                      style={bloomInsets}
                      className="atp-edge-breath-envelope-h pointer-events-none absolute rounded-full"
                    >
                      <span
                        style={{ background: breathPalette.bloomGradientH }}
                        className="atp-edge-breath-sweep-h absolute inset-0 rounded-full blur-[4px]"
                      />
                    </span>
                    <span
                      aria-hidden="true"
                      className="atp-edge-breath-envelope-h pointer-events-none absolute inset-0 overflow-hidden rounded-full"
                    >
                      <span
                        style={{ background: breathPalette.beamGradientH }}
                        className="atp-edge-breath-sweep-h absolute inset-0 rounded-full"
                      />
                      <span
                        style={{ opacity: breathPalette.glintOpacity }}
                        className="pointer-events-none absolute inset-0"
                      >
                        <span className="atp-edge-breath-glint-h absolute inset-0 rounded-full" />
                      </span>
                    </span>
                  </>
                )}
              </div>
              {unreadCount > 0 && (
                <span
                  style={{ backgroundColor: tokens.accentColor }}
                  className="ml-1.5 inline-flex h-3.5 min-w-3.5 items-center justify-center rounded-full px-1 text-[9px] font-bold text-white shadow-sm"
                >
                  {unreadCount}
                </span>
              )}
            </div>
          )}

          {/* Left / Right: Ultra-slim 2px low-profile hairline (90° vertical waterfall breathing channel when working) */}
          {isSideEdge && (
            <div
              style={sideTabStyle}
              className={`relative flex items-center justify-center ${
                !showWorkingBreath && unreadCount > 0 ? "animate-pulse" : ""
              } ${edge === "left" ? "rounded-r-full" : "rounded-l-full"}`}
            >
              {showWorkingBreath && (
                <>
                  <span
                    aria-hidden="true"
                    data-atp-breath-active="1"
                    data-atp-breath-harness={harness}
                    data-atp-breath-axis="vertical"
                    style={bloomInsets}
                    className={`atp-edge-breath-envelope-v pointer-events-none absolute ${
                      edge === "left" ? "rounded-r-full" : "rounded-l-full"
                    }`}
                  >
                    <span
                      style={{ background: breathPalette.bloomGradientV }}
                      className={`atp-edge-breath-sweep-v absolute inset-0 blur-[4px] ${
                        edge === "left" ? "rounded-r-full" : "rounded-l-full"
                      }`}
                    />
                  </span>
                  <span
                    aria-hidden="true"
                    className={`atp-edge-breath-envelope-v pointer-events-none absolute inset-0 overflow-hidden ${
                      edge === "left" ? "rounded-r-full" : "rounded-l-full"
                    }`}
                  >
                    <span
                      style={{ background: breathPalette.beamGradientV }}
                      className={`atp-edge-breath-sweep-v absolute inset-0 ${
                        edge === "left" ? "rounded-r-full" : "rounded-l-full"
                      }`}
                    />
                    <span
                      style={{ opacity: breathPalette.glintOpacity }}
                      className="pointer-events-none absolute inset-0"
                    >
                      <span
                        className={`atp-edge-breath-glint-v absolute inset-0 ${
                          edge === "left" ? "rounded-r-full" : "rounded-l-full"
                        }`}
                      />
                    </span>
                  </span>
                </>
              )}
              {!showWorkingBreath && unreadCount > 0 && (
                <span className="size-[2.5px] rounded-full bg-white/85" />
              )}
            </div>
          )}
        </div>
      )}

      {/* 1.5 QQ-Style Magnetic Edge Snap Glow Preview while dragging near a valid edge */}
      {isDragging && snapPreviewEdge && snapPreviewEdge !== "floating" && (
        <div
          aria-hidden="true"
          style={{
            backgroundColor: tokens.accentColor,
            boxShadow: `0 0 18px 2px ${tokens.accentColor}88`,
            ...(snapPreviewEdge === "top"
              ? {
                  top: 2,
                  left: `calc(50% + ${anchorOffset.x}px)`,
                  transform: "translateX(-50%)",
                  width: `${Math.min(widthPx, 420)}px`,
                  height: "4px",
                }
              : snapPreviewEdge === "bottom"
                ? {
                    bottom: `${taskbar + 2}px`,
                    left: `calc(50% + ${anchorOffset.x}px)`,
                    transform: "translateX(-50%)",
                    width: `${Math.min(widthPx, 420)}px`,
                    height: "4px",
                  }
                : snapPreviewEdge === "left"
                  ? {
                      left: 2,
                      top: `calc(50% - ${taskbar / 2}px + ${anchorOffset.y}px)`,
                      transform: "translateY(-50%)",
                      width: "4px",
                      height: "240px",
                    }
                  : {
                      right: 2,
                      top: `calc(50% - ${taskbar / 2}px + ${anchorOffset.y}px)`,
                      transform: "translateY(-50%)",
                      width: "4px",
                      height: "240px",
                    }),
          }}
          className="pointer-events-none absolute z-30 rounded-full opacity-85 transition-opacity"
        />
      )}

      {/* 2. Main Animated Floating / Docked Window Container */}
      <div
        ref={windowRef}
        data-atp-hit="window"
        onMouseEnter={handleWindowEnter}
        onMouseMove={handleWindowMouseMove}
        onMouseLeave={handleWindowLeave}
        onPointerDownCapture={() => onLockOpen?.()}
        onPointerDown={onWindowShellPointerDown}
        onPointerMove={onDragPointerMove}
        onPointerUp={onDragPointerUp}
        onPointerCancel={onDragPointerUp}
        style={windowMotionStyle}
        className="group/win absolute z-40"
      >
        {/* Proximity-Reveal 3-Section Top Handle Bar (Left=Orientation, Center=Drag, Right=Recenter) */}
        <div
          data-atp-hit="drag-handle"
          data-testid="drag-handle-strip"
          onMouseEnter={() => {
            cancelHandleHideTimer();
            setDragHandleHovered(true);
            setHandleProximityVisible(true);
            handleWindowEnter();
          }}
          onMouseLeave={() => {
            setDragHandleHovered(false);
            scheduleHandleHide();
          }}
          onFocusCapture={() => setDragHandleFocused(true)}
          onBlurCapture={(e) => {
            if (!e.currentTarget.contains(e.relatedTarget as Node | null)) {
              setDragHandleFocused(false);
            }
          }}
          className="absolute left-1/2 -top-[22px] z-50 flex h-[22px] w-[min(148px,70%)] -translate-x-1/2 items-end justify-center pb-[3px]"
        >
          <div
            data-testid="drag-handle-bar"
            className={`flex h-4 w-auto max-w-[min(180px,92%)] items-stretch overflow-hidden border px-0.5 backdrop-blur-xl transition-[opacity,transform,background-color,border-color,color] duration-150 ease-out ${
              isDragging ||
              dragHandleHovered ||
              handleProximityVisible ||
              dragHandleFocused
                ? "pointer-events-auto translate-y-0 scale-100 opacity-100"
                : "pointer-events-none translate-y-1 scale-[0.97] opacity-0"
            } ${
              scheme === "linear" ? "rounded-[4px]" : "rounded-full"
            } ${
              isLight
                ? scheme === "liquid"
                  ? "border-black/10 bg-white/80 text-[#1E293B] shadow-[0_3px_10px_-4px_rgba(15,23,42,0.16)]"
                  : "border-black/12 bg-white/92 text-[#1E293B] shadow-[0_3px_10px_-4px_rgba(15,23,42,0.14)]"
                : scheme === "liquid"
                  ? "border-white/15 bg-[#121723]/76 text-[#E2E8F0] shadow-[0_4px_14px_-4px_rgba(0,0,0,0.48)]"
                  : "border-white/14 bg-[#131722]/90 text-[#E2E8F0] shadow-[0_4px_14px_-4px_rgba(0,0,0,0.46)]"
            }`}
          >
            {/* Left Section: Toggle Horizontal <-> Vertical Orientation (button, never starts drag) */}
            <button
              type="button"
              data-testid="handle-toggle-orientation"
              data-no-drag="true"
              onPointerDown={(e) => e.stopPropagation()}
              onClick={(e) => {
                e.stopPropagation();
                onToggleOrientation?.();
              }}
              disabled={!onToggleOrientation}
              aria-label={
                orientation === "horizontal"
                  ? "切换为竖版侧栏"
                  : "切换为横版悬浮条"
              }
              title={
                orientation === "horizontal"
                  ? "切换为竖版侧栏"
                  : "切换为横版悬浮条"
              }
              className={`flex h-full w-7 shrink-0 items-center justify-center transition-colors disabled:opacity-40 ${
                scheme === "linear" ? "rounded-l-[3px]" : "rounded-l-full"
              } ${
                isLight
                  ? "hover:bg-black/[0.06] active:bg-black/[0.10]"
                  : "hover:bg-white/[0.10] active:bg-white/[0.16]"
              }`}
            >
              {orientation === "horizontal" ? (
                <PanelRight className="size-[11px] stroke-[1.9] opacity-80" />
              ) : (
                <PanelBottom className="size-[11px] stroke-[1.9] opacity-80" />
              )}
            </button>

            <div
              aria-hidden="true"
              className={`my-[3px] w-px shrink-0 ${
                isLight ? "bg-black/10" : "bg-white/14"
              }`}
            />

            {/* Center Section: Exclusive Drag & Dock Zone (ONLY this segment binds onDragPointerDown) */}
            <div
              data-drag-handle="true"
              data-testid="handle-drag-zone"
              onPointerDown={onDragPointerDown}
              title={dragHandleAriaLabel}
              aria-label={dragHandleAriaLabel}
              className={`flex h-full w-14 shrink-0 items-center justify-center transition-colors ${
                isDragging ? "cursor-grabbing" : "cursor-grab"
              } ${
                isLight
                  ? "hover:bg-black/[0.04]"
                  : "hover:bg-white/[0.06]"
              }`}
            >
              {snapPreviewEdge === "top" ? (
                <ArrowUpToLine
                  className="size-3 animate-bounce"
                  style={{ color: tokens.accentColor }}
                />
              ) : snapPreviewEdge === "bottom" ? (
                <ArrowDownToLine
                  className="size-3 animate-bounce"
                  style={{ color: tokens.accentColor }}
                />
              ) : snapPreviewEdge === "left" ? (
                <ArrowLeftToLine
                  className="size-3 animate-pulse"
                  style={{ color: tokens.accentColor }}
                />
              ) : snapPreviewEdge === "right" ? (
                <ArrowRightToLine
                  className="size-3 animate-pulse"
                  style={{ color: tokens.accentColor }}
                />
              ) : isDragging ? (
                isFloating ? (
                  <Move
                    className="size-3 scale-105 transition-transform"
                    style={{ color: tokens.accentColor }}
                  />
                ) : isHorizontalEdge ? (
                  <MoveHorizontal
                    className="size-3 scale-105 transition-transform"
                    style={{ color: tokens.accentColor }}
                  />
                ) : (
                  <MoveVertical
                    className="size-3 scale-105 transition-transform"
                    style={{ color: tokens.accentColor }}
                  />
                )
              ) : dragHandleHovered ? (
                isFloating ? (
                  <Move className="size-3 opacity-85 transition-transform duration-150" />
                ) : isHorizontalEdge ? (
                  <MoveHorizontal className="size-3 opacity-85 transition-transform duration-150" />
                ) : (
                  <MoveVertical className="size-3 opacity-85 transition-transform duration-150" />
                )
              ) : (
                <span
                  aria-hidden="true"
                  className={`h-[2.5px] w-6 rounded-full transition-all duration-150 ${
                    isLight ? "bg-[#1E293B]/38" : "bg-white/42"
                  }`}
                />
              )}
            </div>

            <div
              aria-hidden="true"
              className={`my-[3px] w-px shrink-0 ${
                isLight ? "bg-black/10" : "bg-white/14"
              }`}
            />

            {/* Right Section: Recenter to Screen Center (icon-only button, never starts drag) */}
            <button
              type="button"
              data-testid="handle-reset-center"
              data-no-drag="true"
              onPointerDown={(e) => e.stopPropagation()}
              onClick={(e) => {
                e.stopPropagation();
                onResetCenter();
              }}
              aria-label="回到屏幕正中"
              title="一键回到屏幕正中"
              style={isOffCenter ? { color: tokens.accentColor } : undefined}
              className={`flex h-full w-7 shrink-0 items-center justify-center transition-colors ${
                scheme === "linear" ? "rounded-r-[3px]" : "rounded-r-full"
              } ${
                isLight
                  ? "hover:bg-black/[0.06] active:bg-black/[0.10]"
                  : "hover:bg-white/[0.10] active:bg-white/[0.16]"
              }`}
            >
              <LocateFixed
                className={`size-[11px] stroke-[1.9] ${isOffCenter ? "opacity-100" : "opacity-75"}`}
              />
            </button>
          </div>
        </div>

        {/* Top Height-Resize Handle (vertical dock only, #3) */}
        {showTopResize && (
          <div
            role="separator"
            aria-orientation="horizontal"
            aria-label="顶部拖拉调整高度"
            title="上下拖动调整竖版高度"
            data-testid="resize-top"
            onPointerDown={startResize("top")}
            onPointerMove={moveResize}
            onPointerUp={endResize}
            onPointerCancel={endResize}
            className="group/rest absolute top-0 right-4 left-4 z-50 flex h-2 cursor-ns-resize items-center justify-center"
          >
            <div
              style={{ backgroundColor: tokens.accentColor }}
              className={`h-[2.5px] w-10 rounded-full transition-opacity ${
                isResizing === "top"
                  ? "opacity-95"
                  : "opacity-0 group-hover/rest:opacity-75"
              }`}
            />
          </div>
        )}

        {/* Bottom Height-Resize Handle (vertical dock only, #3) */}
        {showBottomResize && (
          <div
            role="separator"
            aria-orientation="horizontal"
            aria-label="底部拖拉调整高度"
            title="上下拖动调整竖版高度"
            data-testid="resize-bottom"
            onPointerDown={startResize("bottom")}
            onPointerMove={moveResize}
            onPointerUp={endResize}
            onPointerCancel={endResize}
            className="group/resb absolute right-4 -bottom-1.5 left-4 z-50 flex h-3 cursor-ns-resize items-center justify-center"
          >
            <div
              style={{ backgroundColor: tokens.accentColor }}
              className={`h-[2.5px] w-10 rounded-full transition-opacity ${
                isResizing === "bottom"
                  ? "opacity-95"
                  : "opacity-0 group-hover/resb:opacity-75"
              }`}
            />
          </div>
        )}

        {/* Left Width-Resize Handle (1:1 pointer-tracked) */}
        {showLeftResize && (
          <div
            role="separator"
            aria-orientation="vertical"
            aria-label="左侧拖拉调整宽度"
            title={
              orientation === "horizontal"
                ? "左右拖动居中对称调整宽度"
                : "左右拖动调整悬浮窗宽度"
            }
            data-testid="resize-left"
            onPointerDown={startResize("left")}
            onPointerMove={moveResize}
            onPointerUp={endResize}
            onPointerCancel={endResize}
            className="group/resl absolute top-2 bottom-2 -left-1.5 z-50 flex w-3 cursor-ew-resize items-center justify-center"
          >
            <div
              style={{ backgroundColor: tokens.accentColor }}
              className={`h-8 w-[2.5px] rounded-full transition-opacity ${
                isResizing === "left"
                  ? "opacity-95"
                  : "opacity-0 group-hover/resl:opacity-75"
              }`}
            />
          </div>
        )}

        {/* Right Width-Resize Handle (1:1 pointer-tracked) */}
        {showRightResize && (
          <div
            role="separator"
            aria-orientation="vertical"
            aria-label="右侧拖拉调整宽度"
            title={
              orientation === "horizontal"
                ? "左右拖动居中对称调整宽度"
                : "左右拖动调整悬浮窗宽度"
            }
            data-testid="resize-right"
            onPointerDown={startResize("right")}
            onPointerMove={moveResize}
            onPointerUp={endResize}
            onPointerCancel={endResize}
            className="group/resr absolute top-2 bottom-2 -right-1.5 z-50 flex w-3 cursor-ew-resize items-center justify-center"
          >
            <div
              style={{ backgroundColor: tokens.accentColor }}
              className={`h-8 w-[2.5px] rounded-full transition-opacity ${
                isResizing === "right"
                  ? "opacity-95"
                  : "opacity-0 group-hover/resr:opacity-75"
              }`}
            />
          </div>
        )}

        {/* Live Size Pill while actively resizing */}
        {isResizing && (
          <div
            className={`pointer-events-none absolute -bottom-6 left-1/2 z-50 -translate-x-1/2 rounded-full border px-2 py-0.5 font-mono text-[10px] backdrop-blur-md ${
              isLight
                ? "border-black/10 bg-white/90 text-[#0F172A] shadow-sm"
                : "border-white/14 bg-[#10141E]/90 text-white shadow-md"
            }`}
          >
            {isResizing === "top" || isResizing === "bottom"
              ? `高度 ${liveHeightPx}px`
              : `宽度 ${widthPx}px`}
          </div>
        )}

        {/* Subtle visual indicator while waiting out leaveRetractDelayMs */}
        {retractCountdown && !pinned && !busy && !isFloating && (
          <div
            className={`pointer-events-none absolute -top-6 right-2 rounded-full px-2 py-0.5 text-[10px] font-medium backdrop-blur-md ${
              isLight
                ? "bg-white/85 text-[#475569] shadow-sm"
                : "bg-black/65 text-[#CBD5E1]"
            }`}
          >
            移出 {motion.leaveRetractDelayMs}ms 后自动收起…
          </div>
        )}

        {children}
      </div>
    </>
  );
};
