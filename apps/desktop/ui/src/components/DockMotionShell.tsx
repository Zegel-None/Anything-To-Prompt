import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type CSSProperties,
  type FC,
  type PointerEvent as ReactPointerEvent,
  type ReactNode,
} from "react";
import { GripHorizontal, LocateFixed } from "lucide-react";
import { getBrandTokens } from "../brandThemes";
import type {
  CompanyHarnessId,
  SchemeId,
  ThemePolarity,
} from "../commandMatrix";
import type {
  BarOrientation,
  DockEdge,
  DockMotionParams,
} from "../motionConfig";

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
  /** True while user is typing, has 7-col menu open, or has horizontal message drawer open */
  interactionLocked?: boolean;
  /** Number of unread incoming replies (shows subtle unread peek strip on collapsed edges) */
  unreadCount?: number;
  /** Current live window width (px), freely resizable by user */
  widthPx: number;
  /** Free position offset from screen center (px): X used by top/bottom/floating, Y used by left/right/floating */
  anchorOffset: AnchorOffset;
  harness: CompanyHarnessId;
  scheme: SchemeId;
  polarity: ThemePolarity;
  motion: DockMotionParams;
  onExpand: (reason: TriggerReason) => void;
  onRetract: (reason: TriggerReason) => void;
  onWidthChange: (nextWidthPx: number, nextOffsetX?: number) => void;
  onAnchorOffsetChange: (next: AnchorOffset) => void;
  onDockEdgeChange?: (next: DockEdge) => void;
  onResetCenter: () => void;
  children: ReactNode;
}

/**
 * Production-grade Dock, Motion, Free-Position Drag & Width-Resize controller shell.
 * - Left / Right edges: 100% hidden when idle (invisible screen-edge hotzone only); subtle wallet-card peek strip only when unreadCount > 0.
 * - Top / Bottom edges: keeps full generous handle size (120px + 24px hit zone) with low-profile, low-attention translucent fill.
 * - Free-position docking: remembers drag offset along the docked edge (or X/Y in floating) and collapses/expands at that exact spot.
 * - Hidden top drag handle: invisible at rest; fades in on hover for smooth dragging + 1-click "回正中".
 * - Left / Right edge width resizing: 1:1 pointer-tracked resizing for both horizontal and vertical bars.
 */
export const DockMotionShell: FC<DockMotionShellProps> = ({
  edge,
  orientation,
  expanded,
  pinned,
  interactionLocked = false,
  unreadCount = 0,
  widthPx,
  anchorOffset,
  harness,
  scheme,
  polarity,
  motion,
  onExpand,
  onRetract,
  onWidthChange,
  onAnchorOffsetChange,
  onDockEdgeChange,
  onResetCenter,
  children,
}) => {
  const [handleHovered, setHandleHovered] = useState(false);
  const [retractCountdown, setRetractCountdown] = useState(false);
  const [dragHandleHovered, setDragHandleHovered] = useState(false);
  const [isDragging, setIsDragging] = useState(false);
  const [snapPreviewEdge, setSnapPreviewEdge] = useState<DockEdge | null>(null);
  const [isResizing, setIsResizing] = useState<"left" | "right" | null>(null);

  const windowRef = useRef<HTMLDivElement>(null);
  const hoverTimerRef = useRef<number | undefined>(undefined);
  const leaveTimerRef = useRef<number | undefined>(undefined);

  const dragStartRef = useRef<{
    pointerX: number;
    pointerY: number;
    originX: number;
    originY: number;
    stageW: number;
    stageH: number;
  } | null>(null);

  const resizeStartRef = useRef<{
    side: "left" | "right";
    pointerX: number;
    startWidth: number;
    startOffsetX: number;
    stageW: number;
  } | null>(null);

  const clearTimers = useCallback(() => {
    if (hoverTimerRef.current !== undefined) {
      window.clearTimeout(hoverTimerRef.current);
      hoverTimerRef.current = undefined;
    }
    if (leaveTimerRef.current !== undefined) {
      window.clearTimeout(leaveTimerRef.current);
      leaveTimerRef.current = undefined;
    }
    setRetractCountdown(false);
  }, []);

  useEffect(() => clearTimers, [clearTimers]);

  const busy = interactionLocked || isDragging || isResizing !== null;

  useEffect(() => {
    if (pinned || busy || edge === "floating") {
      if (leaveTimerRef.current !== undefined) {
        window.clearTimeout(leaveTimerRef.current);
        leaveTimerRef.current = undefined;
      }
      setRetractCountdown(false);
    }
  }, [pinned, busy, edge]);

  const handleEdgeEnter = () => {
    setHandleHovered(true);
    clearTimers();
    if (expanded) return;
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
    if (leaveTimerRef.current !== undefined) {
      window.clearTimeout(leaveTimerRef.current);
      leaveTimerRef.current = undefined;
    }
    setRetractCountdown(false);
  };

  const handleWindowLeave = () => {
    if (edge === "floating" || !expanded || pinned || busy) return;
    setRetractCountdown(true);
    leaveTimerRef.current = window.setTimeout(() => {
      leaveTimerRef.current = undefined;
      setRetractCountdown(false);
      onRetract("leave-retract");
    }, motion.leaveRetractDelayMs);
  };

  /* ===== Drag-to-Reposition (Floating X/Y, Top/Bottom X, Left/Right Y) ===== */
  const onDragPointerDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    if ((e.target as HTMLElement).closest("button")) return;
    e.preventDefault();
    e.stopPropagation();
    const stageEl = windowRef.current?.parentElement;
    const rect = stageEl?.getBoundingClientRect();
    dragStartRef.current = {
      pointerX: e.clientX,
      pointerY: e.clientY,
      originX: anchorOffset.x,
      originY: anchorOffset.y,
      stageW: rect?.width ?? 1200,
      stageH: rect?.height ?? 670,
    };
    setIsDragging(true);
    e.currentTarget.setPointerCapture(e.pointerId);
  };

  const onDragPointerMove = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (!isDragging || !dragStartRef.current) return;
    const { pointerX, pointerY, originX, originY, stageW, stageH } =
      dragStartRef.current;
    const dx = e.clientX - pointerX;
    const dy = e.clientY - pointerY;

    const maxOffsetX = Math.max(40, Math.floor((stageW - widthPx) / 2) - 16);
    const workH = stageH - motion.taskbarHeightPx;
    const approxWinH = orientation === "vertical" ? 540 : 88;
    const maxOffsetY = Math.max(24, Math.floor((workH - approxWinH) / 2) - 12);

    const clamp = (v: number, min: number, max: number) =>
      Math.max(min, Math.min(max, v));

    if (edge === "floating") {
      onAnchorOffsetChange({
        x: Math.round(clamp(originX + dx, -maxOffsetX, maxOffsetX)),
        y: Math.round(clamp(originY + dy, -maxOffsetY, maxOffsetY)),
      });
      if (onDockEdgeChange) {
        const snapMargin = 26;
        let candidate: DockEdge | null = null;
        if (e.clientY <= snapMargin) {
          candidate = "top";
        } else if (e.clientY >= stageH - motion.taskbarHeightPx - snapMargin) {
          candidate = "bottom";
        } else if (orientation === "vertical" && e.clientX <= snapMargin) {
          candidate = "left";
        } else if (
          orientation === "vertical" &&
          e.clientX >= stageW - snapMargin
        ) {
          candidate = "right";
        }
        setSnapPreviewEdge(candidate);
      }
    } else if (edge === "top" || edge === "bottom") {
      onAnchorOffsetChange({
        x: Math.round(clamp(originX + dx, -maxOffsetX, maxOffsetX)),
        y: originY,
      });
      if (onDockEdgeChange) {
        const inward = edge === "top" ? dy : -dy;
        setSnapPreviewEdge(inward >= 60 ? "floating" : null);
      }
    } else if (edge === "left" || edge === "right") {
      onAnchorOffsetChange({
        x: originX,
        y: Math.round(clamp(originY + dy, -maxOffsetY, maxOffsetY)),
      });
      if (onDockEdgeChange) {
        const inward = edge === "left" ? dx : -dx;
        setSnapPreviewEdge(inward >= 60 ? "floating" : null);
      }
    }
  };

  const onDragPointerUp = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (!isDragging) return;
    const pendingSnap = snapPreviewEdge;
    setIsDragging(false);
    setSnapPreviewEdge(null);
    dragStartRef.current = null;
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
    if (pendingSnap && onDockEdgeChange) {
      onDockEdgeChange(pendingSnap);
    }
  };

  /* ===== Left / Right Edge Width Resizing (1:1 Pointer Tracking) ===== */
  const minW =
    orientation === "horizontal"
      ? motion.minHorizontalWidthPx
      : motion.minVerticalWidthPx;
  const maxW =
    orientation === "horizontal"
      ? motion.maxHorizontalWidthPx
      : motion.maxVerticalWidthPx;

  const startResize =
    (side: "left" | "right") => (e: ReactPointerEvent<HTMLDivElement>) => {
      e.preventDefault();
      e.stopPropagation();
      const stageEl = windowRef.current?.parentElement;
      const stageW = stageEl?.getBoundingClientRect().width ?? 1200;
      resizeStartRef.current = {
        side,
        pointerX: e.clientX,
        startWidth: widthPx,
        startOffsetX: anchorOffset.x,
        stageW,
      };
      setIsResizing(side);
      e.currentTarget.setPointerCapture(e.pointerId);
    };

  const moveResize = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (!isResizing || !resizeStartRef.current) return;
    const { side, pointerX, startWidth, startOffsetX, stageW } =
      resizeStartRef.current;
    const dx = e.clientX - pointerX;
    const hardMax = Math.min(maxW, Math.max(minW, Math.floor(stageW - 36)));

    if (edge === "left") {
      if (side !== "right") return;
      const nextW = Math.round(Math.max(minW, Math.min(hardMax, startWidth + dx)));
      onWidthChange(nextW);
    } else if (edge === "right") {
      if (side !== "left") return;
      const nextW = Math.round(Math.max(minW, Math.min(hardMax, startWidth - dx)));
      onWidthChange(nextW);
    } else {
      // Center-anchored (floating / top / bottom): shift anchorOffset.x by delta/2 so the opposite edge stays rock-solid!
      const rawDelta = side === "right" ? dx : -dx;
      const nextW = Math.round(
        Math.max(minW, Math.min(hardMax, startWidth + rawDelta)),
      );
      const appliedDelta = nextW - startWidth;
      const shiftX = side === "right" ? appliedDelta / 2 : -appliedDelta / 2;
      const maxOffsetX = Math.max(20, Math.floor((stageW - nextW) / 2) - 16);
      const nextOffsetX = Math.round(
        Math.max(-maxOffsetX, Math.min(maxOffsetX, startOffsetX + shiftX)),
      );
      onWidthChange(nextW, nextOffsetX);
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

  if (edge === "floating") {
    anchorStyle = {
      left: `calc(50% + ${offX}px)`,
      top: `calc(50% - ${taskbar / 2}px + ${offY}px)`,
      width: `min(${widthPx}px, calc(100% - 32px))`,
    };
    expandedTransform = "translate3d(-50%, -50%, 0) scale(1)";
    collapsedTransform = `translate3d(-50%, calc(-50% + ${motion.summonTranslateYPx}px), 0) scale(${motion.summonScaleFrom})`;
  } else if (edge === "top") {
    anchorStyle = {
      left: `calc(50% + ${offX}px)`,
      top: `${gap}px`,
      width: `min(${widthPx}px, calc(100% - 32px))`,
    };
    expandedTransform = "translate3d(-50%, 0, 0) scale(1)";
    collapsedTransform = "translate3d(-50%, calc(-100% - 28px), 0) scale(0.985)";
  } else if (edge === "bottom") {
    anchorStyle = {
      left: `calc(50% + ${offX}px)`,
      bottom: `${taskbar + gap}px`,
      width: `min(${widthPx}px, calc(100% - 32px))`,
    };
    expandedTransform = "translate3d(-50%, 0, 0) scale(1)";
    collapsedTransform = "translate3d(-50%, calc(100% + 28px), 0) scale(0.985)";
  } else if (edge === "left") {
    anchorStyle = {
      left: `${gap}px`,
      top: `calc(50% - ${taskbar / 2}px + ${offY}px)`,
      width: `min(${widthPx}px, calc(100% - 32px))`,
    };
    expandedTransform = "translate3d(0, -50%, 0) scale(1)";
    collapsedTransform = "translate3d(calc(-100% - 28px), -50%, 0) scale(0.985)";
  } else if (edge === "right") {
    anchorStyle = {
      right: `${gap}px`,
      top: `calc(50% - ${taskbar / 2}px + ${offY}px)`,
      width: `min(${widthPx}px, calc(100% - 32px))`,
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
  const disableTransition = isDragging || isResizing !== null;

  const windowMotionStyle: CSSProperties = {
    ...anchorStyle,
    transform: expanded ? expandedTransform : collapsedTransform,
    opacity: expanded ? 1 : 0,
    pointerEvents: expanded ? "auto" : "none",
    transition: disableTransition
      ? "none"
      : `transform ${durationMs}ms ${easing}, opacity ${opacityDurationMs}ms ease`,
    willChange: "transform, opacity",
  };

  /* ===== Collapsed Screen-Edge Hit Zone & Visual Handle Rules ===== */
  let handleHitStyle: CSSProperties = {};
  if (edge === "top") {
    handleHitStyle = {
      top: 0,
      left: `calc(50% + ${offX}px)`,
      transform: "translateX(-50%)",
      width: `${motion.handleLengthPx + 52}px`,
      height: "24px",
    };
  } else if (edge === "bottom") {
    handleHitStyle = {
      bottom: `${taskbar}px`,
      left: `calc(50% + ${offX}px)`,
      transform: "translateX(-50%)",
      width: `${motion.handleLengthPx + 52}px`,
      height: "24px",
    };
  } else if (edge === "left") {
    // Invisible edge hotzone anchored right at the user's docked vertical offset!
    handleHitStyle = {
      left: 0,
      top: `calc(50% - ${taskbar / 2}px + ${offY}px)`,
      transform: "translateY(-50%)",
      width: "18px",
      height: orientation === "vertical" ? "280px" : "180px",
    };
  } else if (edge === "right") {
    handleHitStyle = {
      right: 0,
      top: `calc(50% - ${taskbar / 2}px + ${offY}px)`,
      transform: "translateY(-50%)",
      width: "18px",
      height: orientation === "vertical" ? "280px" : "180px",
    };
  }

  // Top/Bottom subtle, low-attention handle (full size kept for easy targeting!)
  const tbThickness = handleHovered
    ? motion.handleHoverThicknessPx
    : motion.handleThicknessPx;
  const tbLength = handleHovered
    ? motion.handleLengthPx + 14
    : motion.handleLengthPx;

  const topBottomPillStyle: CSSProperties = {
    width: `${tbLength}px`,
    height: `${tbThickness}px`,
    backgroundColor:
      unreadCount > 0
        ? tokens.accentColor
        : handleHovered
          ? isLight
            ? "rgba(30, 41, 59, 0.44)"
            : "rgba(226, 232, 240, 0.48)"
          : isLight
            ? `rgba(15, 23, 42, ${Math.min(0.45, motion.handleIdleOpacity * 0.72)})`
            : `rgba(226, 232, 240, ${Math.min(0.45, motion.handleIdleOpacity * 0.78)})`,
    boxShadow:
      unreadCount > 0
        ? `0 0 12px 1px ${tokens.accentColor}66`
        : handleHovered
          ? isLight
            ? "0 1px 6px rgba(15,23,42,0.18), inset 0 0 0 1px rgba(255,255,255,0.45)"
            : "0 1px 8px rgba(0,0,0,0.42), inset 0 0 0 1px rgba(255,255,255,0.30)"
          : "inset 0 0 0 1px rgba(255,255,255,0.20)",
    opacity: unreadCount > 0 ? 0.85 : handleHovered ? 0.86 : 1,
    transition:
      "width 180ms cubic-bezier(0.2, 0.8, 0.2, 1), height 180ms cubic-bezier(0.2, 0.8, 0.2, 1), background-color 180ms ease, box-shadow 180ms ease, opacity 180ms ease",
  };

  // Left/Right side edges: 100% hidden when idle; subtle wallet-card unread peek ONLY when unreadCount > 0
  const showSideUnreadPeek = isSideEdge && unreadCount > 0;

  const handleAlignCls =
    edge === "top"
      ? "items-start justify-center pt-1.5"
      : edge === "bottom"
        ? "items-end justify-center pb-1.5"
        : edge === "left"
          ? "items-center justify-start"
          : "items-center justify-end";

  const dragHintText = snapPreviewEdge
    ? snapPreviewEdge === "floating"
      ? "松手脱离停靠（自由悬浮）"
      : snapPreviewEdge === "top"
        ? "松手贴顶停靠"
        : snapPreviewEdge === "bottom"
          ? "松手贴底停靠"
          : snapPreviewEdge === "left"
            ? "松手贴左停靠"
            : "松手贴右停靠"
    : isFloating
      ? "按住自由拖动"
      : isHorizontalEdge
        ? "按住左右调整停靠点"
        : "按住上下调整停靠点";

  const showLeftResize = edge !== "left";
  const showRightResize = edge !== "right";

  return (
    <>
      {/* 1. Collapsed Screen-Edge Trigger Zone */}
      {!isFloating && (
        <div
          data-atp-hit="edge"
          role="button"
          tabIndex={expanded ? -1 : 0}
          aria-label={
            isSideEdge
              ? `${edge === "left" ? "左侧" : "右侧"}隐形贴边唤出区`
              : `${edge === "top" ? "顶部" : "底部"}柔和唤出把手`
          }
          title={
            isSideEdge
              ? `贴${edge === "left" ? "左" : "右"}隐形热区（鼠标贴边即滑出${unreadCount > 0 ? ` · ${unreadCount} 条未读` : ""}）`
              : `悬停 ${motion.hoverExpandDelayMs}ms 或点击展开（低存在感大尺寸把手）`
          }
          onMouseEnter={handleEdgeEnter}
          onMouseLeave={handleEdgeLeave}
          onClick={() => onExpand("click-bar")}
          onKeyDown={(e) => {
            if (e.key === "Enter" || e.key === " ") onExpand("click-bar");
          }}
          style={{
            ...handleHitStyle,
            opacity: expanded ? 0 : 1,
            pointerEvents: expanded ? "none" : "auto",
            transition: "opacity 160ms ease",
          }}
          className={`group/edge absolute z-30 flex cursor-pointer ${handleAlignCls}`}
        >
          {/* Top / Bottom: Generous-sized low-attention translucent handle */}
          {isHorizontalEdge && (
            <div className="relative flex items-center justify-center">
              <div
                style={topBottomPillStyle}
                className={`rounded-full backdrop-blur-sm ${
                  unreadCount > 0 ? "animate-pulse" : ""
                }`}
              />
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

          {/* Left / Right: 100% hidden when idle! Only peeks a subtle wallet-card strip on unread (legacy window.rs) */}
          {showSideUnreadPeek && (
            <div
              style={{
                backgroundColor: tokens.accentColor,
                boxShadow: `0 0 12px 1px ${tokens.accentColor}77`,
              }}
              className={`animate-pulse flex h-[92px] w-[7px] items-center justify-center ${
                edge === "left" ? "rounded-r-full" : "rounded-l-full"
              }`}
            >
              <span className="size-1.5 rounded-full bg-white" />
            </div>
          )}
        </div>
      )}

      {/* 2. Main Animated Floating / Docked Window Container */}
      <div
        ref={windowRef}
        data-atp-hit="window"
        onMouseEnter={handleWindowEnter}
        onMouseLeave={handleWindowLeave}
        style={windowMotionStyle}
        className="group/win absolute z-40"
      >
        {/* Hidden-at-rest Top Drag Handle (fades in when hovering top rim of window — works in Floating & Docked!) */}
        <div
          onMouseEnter={() => setDragHandleHovered(true)}
          onMouseLeave={() => setDragHandleHovered(false)}
          onPointerDown={onDragPointerDown}
          onPointerMove={onDragPointerMove}
          onPointerUp={onDragPointerUp}
          onPointerCancel={onDragPointerUp}
          data-drag-handle="true"
          className={`absolute -top-6 left-1/2 z-50 flex h-7 -translate-x-1/2 items-end justify-center pb-1 ${
            isDragging ? "cursor-grabbing" : "cursor-grab"
          }`}
          style={{ width: "min(220px, 75%)" }}
        >
          <div
            className={`flex items-center gap-1.5 rounded-full border px-2.5 py-0.5 text-[10px] font-medium whitespace-nowrap backdrop-blur-md transition-all duration-150 ${
              dragHandleHovered || isDragging
                ? "translate-y-0 opacity-100"
                : "pointer-events-none translate-y-1 opacity-0"
            } ${
              isLight
                ? "border-black/12 bg-white/88 text-[#334155] shadow-md"
                : "border-white/16 bg-[#131722]/90 text-[#CBD5E1] shadow-lg"
            }`}
          >
            <GripHorizontal className="size-3 opacity-75" />
            <span>{dragHintText}</span>
            {isOffCenter && (
              <button
                type="button"
                onClick={(e) => {
                  e.stopPropagation();
                  onResetCenter();
                }}
                title="一键回到屏幕正中"
                style={{ color: tokens.accentColor }}
                className={`ml-0.5 flex items-center gap-0.5 rounded-full px-1.5 py-0.5 text-[10px] font-semibold transition-colors ${
                  isLight ? "hover:bg-black/[0.06]" : "hover:bg-white/[0.12]"
                }`}
              >
                <LocateFixed className="size-2.5" />
                <span>回正中</span>
              </button>
            )}
          </div>
        </div>

        {/* Left Width-Resize Handle (1:1 pointer-tracked) */}
        {showLeftResize && (
          <div
            role="separator"
            aria-orientation="vertical"
            aria-label="左侧拖拉调整宽度"
            title="左右拖动调整悬浮窗宽度"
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
            title="左右拖动调整悬浮窗宽度"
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

        {/* Live Width Pill while actively resizing */}
        {isResizing && (
          <div
            className={`pointer-events-none absolute -bottom-6 left-1/2 z-50 -translate-x-1/2 rounded-full border px-2 py-0.5 font-mono text-[10px] backdrop-blur-md ${
              isLight
                ? "border-black/10 bg-white/90 text-[#0F172A] shadow-sm"
                : "border-white/14 bg-[#10141E]/90 text-white shadow-md"
            }`}
          >
            宽度 {widthPx}px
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
