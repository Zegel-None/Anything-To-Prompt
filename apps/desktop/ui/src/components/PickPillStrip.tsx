import { useCallback, useEffect, useRef, useState, type FC } from "react";
import { createPortal } from "react-dom";
import {
  AppWindow,
  Code2,
  FileWarning,
  Image as ImageIcon,
  Layers,
  MousePointerClick,
  Scan,
  Sparkles,
  Table2,
  Type,
  X,
} from "lucide-react";
import {
  computeHoverCardPosition,
  formatCapsulePresentation,
  type FormattedCapsule,
  type HoverCardPlacement,
} from "../capsuleFormat";
import type { SchemeId, ThemePolarity } from "../commandMatrix";
import type { PickAttachment, PickCapsuleCategory } from "../harnesses";

export const CategoryMicroIcon: FC<{ category: PickCapsuleCategory; color: string }> = ({
  category,
  color,
}) => {
  const cls = "size-3 shrink-0";
  switch (category) {
    case "text":
      return <Type className={cls} style={{ color }} />;
    case "button":
      return <MousePointerClick className={cls} style={{ color }} />;
    case "background":
      return <Layers className={cls} style={{ color }} />;
    case "table":
      return <Table2 className={cls} style={{ color }} />;
    case "image":
      return <ImageIcon className={cls} style={{ color }} />;
    case "icon":
      return <Sparkles className={cls} style={{ color }} />;
    case "window":
      return <AppWindow className={cls} style={{ color }} />;
    case "log":
      return <FileWarning className={cls} style={{ color }} />;
    case "code":
      return <Code2 className={cls} style={{ color }} />;
    default:
      return <Scan className={cls} style={{ color }} />;
  }
};

interface HoverDetailState {
  itemId: string;
  formatted: FormattedCapsule;
  placement: HoverCardPlacement;
  anchorTop: number;
  anchorBottom: number;
  cardWidth: number;
}

const HOVER_CARD_WIDTH = 312;
const HOVER_CARD_EST_HEIGHT = 116;

export const PickCapsuleHoverDetailCard: FC<{
  formatted: FormattedCapsule;
  isLight: boolean;
}> = ({ formatted, isLight }) => {
  const accent = isLight ? formatted.accentLight : formatted.accentDark;
  const hasMetaRow = Boolean(
    formatted.subtitle || formatted.geometryLabel || formatted.cuaReady,
  );

  return (
    <>
      <div className="flex items-start justify-between gap-2">
        <div className="flex min-w-0 items-center gap-1.5">
          <CategoryMicroIcon category={formatted.category} color={accent} />
          <span className="break-words font-semibold">
            {formatted.fullBadgeText}
          </span>
        </div>
        <span className="shrink-0 truncate text-[10.5px] opacity-65">
          {formatted.appLabel}
          {formatted.resolutionLabel ? ` · ${formatted.resolutionLabel}` : ""}
        </span>
      </div>
      {hasMetaRow && (
        <div className="flex flex-wrap items-center gap-1.5 text-[11px]">
          {formatted.subtitle && (
            <span
              data-capsule-subtitle="true"
              className="min-w-0 truncate opacity-75"
            >
              {formatted.subtitle}
            </span>
          )}
          {formatted.geometryLabel && (
            <span
              data-capsule-geometry="true"
              className={`shrink-0 rounded px-1.5 py-0.5 text-[10px] font-medium ${
                isLight
                  ? "bg-black/[0.06] text-[#334155]"
                  : "bg-white/[0.09] text-[#CBD5E1]"
              }`}
            >
              {formatted.geometryLabel}
            </span>
          )}
          {formatted.cuaReady && (
            <span
              data-capsule-cua="ready"
              className={`shrink-0 rounded px-1.5 py-0.5 text-[10px] font-semibold ${
                isLight
                  ? "bg-emerald-500/12 text-emerald-700"
                  : "bg-emerald-400/16 text-emerald-300"
              }`}
            >
              CUA 就绪
            </span>
          )}
        </div>
      )}
      <div className="max-h-40 overflow-y-auto text-[12px] leading-snug break-words whitespace-pre-wrap select-text">
        {formatted.fullSummary}
      </div>
    </>
  );
};

export function getPickCapsuleSkinClasses(
  scheme: SchemeId,
  polarity: ThemePolarity,
) {
  const isLight = polarity === "light";
  const radiusCls =
    scheme === "terminal"
      ? "rounded-[3px]"
      : scheme === "linear"
        ? "rounded-md"
        : "rounded-full";

  const pillCls =
    scheme === "liquid"
      ? isLight
        ? "liquid-glass-pill-light text-[#0F172A]"
        : "liquid-glass-pill-dark text-[#F1F5F9]"
      : scheme === "terminal"
        ? isLight
          ? "terminal-pill-light hover:border-[#15803D]"
          : "terminal-pill-dark hover:border-[#4AF626]"
        : scheme === "neumorphism"
          ? isLight
            ? "neumorph-pill-light border-transparent text-[#2D3748]"
            : "neumorph-pill-dark border-transparent text-[#E2E8F0]"
          : scheme === "linear"
            ? isLight
              ? "border-[#D2D7E0] bg-white text-[#111827] hover:border-[#9CA3AF]"
              : "border-[#2B303B] bg-[#14171E] text-[#E5E7EB] hover:border-[#464E60]"
            : isLight
              ? "border-black/[0.09] bg-white/90 text-[#1F2430] hover:border-black/20"
              : "border-white/[0.11] bg-white/[0.07] text-[#E6EBF5] hover:border-white/22";

  const metaBtnCls =
    scheme === "liquid"
      ? isLight
        ? "liquid-glass-pill-light text-[#1E293B]"
        : "liquid-glass-pill-dark text-[#D8E2F2]"
      : scheme === "terminal"
        ? isLight
          ? "border-[#15803D]/35 bg-white text-[#15803D] hover:border-[#15803D]"
          : "border-[#4AF626]/35 bg-[#0D141B] text-[#4AF626] hover:border-[#4AF626]"
        : scheme === "neumorphism"
          ? isLight
            ? "neumorph-pill-light border-transparent text-[#4A5568]"
            : "neumorph-pill-dark border-transparent text-[#CBD5E1]"
          : isLight
            ? "border-black/[0.08] bg-black/[0.04] text-[#475569] hover:bg-black/[0.08] hover:text-[#0F172A]"
            : "border-white/[0.10] bg-white/[0.06] text-[#9BA4B5] hover:bg-white/[0.12] hover:text-white";

  const hoverCardCls =
    scheme === "terminal"
      ? isLight
        ? "terminal-panel-light rounded-[4px]"
        : "terminal-panel-dark rounded-[4px]"
      : scheme === "neumorphism"
        ? isLight
          ? "neumorph-panel-light rounded-2xl"
          : "neumorph-panel-dark rounded-2xl"
        : isLight
          ? "rounded-xl border border-black/12 bg-white/96 text-[#0F172A] shadow-[0_14px_34px_rgba(15,23,42,0.20)] backdrop-blur-md"
          : "rounded-xl border border-white/16 bg-[#141822]/96 text-[#F1F5F9] shadow-[0_16px_38px_rgba(0,0,0,0.74)] backdrop-blur-md";

  return { isLight, radiusCls, pillCls, metaBtnCls, hoverCardCls };
}

export const PickPillStrip: FC<{
  items: PickAttachment[];
  scheme: SchemeId;
  polarity: ThemePolarity;
  maxVisible?: number;
  readonly?: boolean;
  onRemove?: (id: string) => void;
  onClearAll?: () => void;
}> = ({
  items,
  scheme,
  polarity,
  maxVisible = 8,
  readonly = false,
  onRemove,
  onClearAll,
}) => {
  const [expanded, setExpanded] = useState(false);
  const [hoverDetail, setHoverDetail] = useState<HoverDetailState | null>(null);
  const closeTimerRef = useRef<number | undefined>(undefined);

  const cancelCloseTimer = useCallback(() => {
    if (closeTimerRef.current !== undefined) {
      window.clearTimeout(closeTimerRef.current);
      closeTimerRef.current = undefined;
    }
  }, []);

  const scheduleClose = useCallback(() => {
    cancelCloseTimer();
    closeTimerRef.current = window.setTimeout(() => {
      closeTimerRef.current = undefined;
      setHoverDetail(null);
    }, 140);
  }, [cancelCloseTimer]);

  useEffect(() => cancelCloseTimer, [cancelCloseTimer]);

  // Clear hover card if its item was removed
  useEffect(() => {
    if (hoverDetail && !items.some((i) => i.id === hoverDetail.itemId)) {
      setHoverDetail(null);
    }
  }, [items, hoverDetail]);

  if (items.length === 0) return null;

  const { isLight, radiusCls, pillCls, metaBtnCls, hoverCardCls } =
    getPickCapsuleSkinClasses(scheme, polarity);
  const overflowCount = items.length > maxVisible ? items.length - maxVisible : 0;
  const visibleItems =
    expanded || overflowCount === 0 ? items : items.slice(0, maxVisible);

  return (
    <>
      <div
        className={`flex flex-wrap items-center gap-1.5 ${
          expanded && items.length > 7
            ? `max-h-[96px] overflow-y-auto pr-1 ${
                isLight ? "atp-scroll-light" : "atp-scroll-dark"
              }`
            : ""
        }`}
      >
        {visibleItems.map((item, idx) => {
          const formatted = formatCapsulePresentation(item, idx);
          const accent = isLight ? formatted.accentLight : formatted.accentDark;

          return (
            <span
              key={item.id}
              data-testid={`pick-capsule-${formatted.seqNumber}`}
              data-capsule-badge={formatted.category}
              data-capsule-cua={formatted.cuaReady ? "1" : undefined}
              onMouseEnter={(e) => {
                cancelCloseTimer();
                const rect = e.currentTarget.getBoundingClientRect();
                const cardW = Math.min(HOVER_CARD_WIDTH, Math.max(220, window.innerWidth - 24));
                const estHeight =
                  formatted.subtitle || formatted.geometryLabel || formatted.cuaReady
                    ? HOVER_CARD_EST_HEIGHT + 24
                    : HOVER_CARD_EST_HEIGHT;
                const placement = computeHoverCardPosition(
                  rect,
                  window.innerWidth,
                  window.innerHeight,
                  cardW,
                  estHeight,
                );
                setHoverDetail({
                  itemId: item.id,
                  formatted,
                  placement,
                  anchorTop: rect.top,
                  anchorBottom: rect.bottom,
                  cardWidth: cardW,
                });
              }}
              onMouseLeave={scheduleClose}
              className={`inline-flex min-h-[26px] max-w-full shrink-0 items-center gap-1 border py-0.5 pr-1.5 pl-2 text-[11.5px] leading-none whitespace-nowrap transition-colors ${radiusCls} ${pillCls}`}
            >
              <CategoryMicroIcon category={formatted.category} color={accent} />
              <span
                style={{ color: accent }}
                data-capsule-seq={formatted.seqNumber}
                className="shrink-0 font-semibold leading-none"
              >
                {formatted.circledSeq}
              </span>
              <span
                data-capsule-label="true"
                className="min-w-0 max-w-[152px] truncate font-medium tracking-tight"
              >
                {formatted.pillLabel}
              </span>

              {!readonly && onRemove && (
                <button
                  type="button"
                  onClick={(e) => {
                    e.stopPropagation();
                    cancelCloseTimer();
                    setHoverDetail(null);
                    onRemove(item.id);
                  }}
                  aria-label={`移除 ${formatted.fullBadgeText}`}
                  className={`ml-0.5 flex size-4 shrink-0 items-center justify-center rounded-full transition-colors ${
                    isLight
                      ? "text-[#64748B] hover:bg-black/10 hover:text-[#0F172A]"
                      : "text-[#8C96A8] hover:bg-white/15 hover:text-white"
                  }`}
                >
                  <X className="size-2.5" />
                </button>
              )}
            </span>
          );
        })}

        {overflowCount > 0 && (
          <button
            type="button"
            data-testid="pick-capsule-overflow"
            onClick={() => setExpanded((e) => !e)}
            className={`inline-flex min-h-[26px] shrink-0 items-center border px-2 text-[11.5px] font-medium transition-colors ${radiusCls} ${metaBtnCls}`}
          >
            {expanded ? `收起 (${items.length})` : `+${overflowCount}`}
          </button>
        )}

        {!readonly && onClearAll && items.length >= 3 && (
          <button
            type="button"
            onClick={() => {
              setExpanded(false);
              cancelCloseTimer();
              setHoverDetail(null);
              onClearAll();
            }}
            className={`inline-flex min-h-[26px] shrink-0 items-center px-1.5 text-[11.5px] transition-colors ${
              isLight
                ? "text-[#64748B] hover:text-[#0F172A]"
                : "text-[#8A94A6] hover:text-white"
            }`}
          >
            清空
          </button>
        )}
      </div>

      {/* Portal to document.body so ancestor `transform`/`backdrop-filter`/`overflow: hidden`
          never traps `position: fixed` coordinates or clips the hover detail card!
          BOTH bridge and card carry `data-atp-hit="popup"` so `bar_set_hit_rects` tracks them. */}
      {hoverDetail &&
        typeof document !== "undefined" &&
        createPortal(
          <>
            <div
              data-atp-hit="popup"
              aria-hidden="true"
              onMouseEnter={cancelCloseTimer}
              onMouseLeave={scheduleClose}
              style={{
                left: hoverDetail.placement.left,
                top:
                  hoverDetail.placement.placement === "above"
                    ? Math.max(0, Math.floor(hoverDetail.anchorTop) - 10)
                    : Math.floor(hoverDetail.anchorBottom) - 2,
                width: hoverDetail.cardWidth,
                height: 12,
              }}
              className="fixed z-[89] bg-transparent"
            />
            <div
              data-atp-hit="popup"
              data-capsule-detail="true"
              data-testid="pick-capsule-hover-detail"
              role="tooltip"
              onMouseEnter={cancelCloseTimer}
              onMouseLeave={scheduleClose}
              style={{
                left: hoverDetail.placement.left,
                ...(hoverDetail.placement.placement === "above"
                  ? {
                      bottom: Math.max(
                        12,
                        Math.round(window.innerHeight - hoverDetail.anchorTop + 6),
                      ),
                    }
                  : {
                      top: Math.max(12, Math.round(hoverDetail.anchorBottom + 6)),
                    }),
                width: hoverDetail.cardWidth,
              }}
              className={`fixed z-[90] flex flex-col gap-1.5 p-3 text-xs leading-relaxed ${hoverCardCls}`}
            >
              <PickCapsuleHoverDetailCard
                formatted={hoverDetail.formatted}
                isLight={isLight}
              />
            </div>
          </>,
          document.body,
        )}
    </>
  );
};
