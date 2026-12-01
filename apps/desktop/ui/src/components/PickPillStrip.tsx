import { useState, type FC } from "react";
import { MousePointerClick, Scan, Table2, X } from "lucide-react";
import type { SchemeId, ThemePolarity } from "../commandMatrix";
import type { PickAttachment } from "../harnesses";

const KindMicroIcon: FC<{ kind: PickAttachment["kind"]; color: string }> = ({
  kind,
  color,
}) => {
  if (kind === "button") {
    return <MousePointerClick className="size-3 shrink-0" style={{ color }} />;
  }
  if (kind === "table") {
    return <Table2 className="size-3 shrink-0" style={{ color }} />;
  }
  return <Scan className="size-3 shrink-0" style={{ color }} />;
};

interface HoverPreviewState {
  item: PickAttachment;
  x: number;
  y: number;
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
  maxVisible = 5,
  readonly = false,
  onRemove,
  onClearAll,
}) => {
  const [expanded, setExpanded] = useState(false);
  const [hoverPreview, setHoverPreview] = useState<HoverPreviewState | null>(null);

  if (items.length === 0) return null;

  const isLight = polarity === "light";
  const overflowCount = items.length > maxVisible ? items.length - maxVisible : 0;
  const visibleItems =
    expanded || overflowCount === 0 ? items : items.slice(0, maxVisible);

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

  return (
    <>
      <div
        className={`flex flex-wrap items-center gap-1.5 ${
          expanded && items.length > 7
            ? `max-h-[86px] overflow-y-auto pr-1 ${
                isLight ? "atp-scroll-light" : "atp-scroll-dark"
              }`
            : ""
        }`}
      >
        {visibleItems.map((item) => (
          <span
            key={item.id}
            onMouseEnter={(e) => {
              const rect = e.currentTarget.getBoundingClientRect();
              setHoverPreview({
                item,
                x: Math.max(12, Math.min(rect.left, window.innerWidth - 200)),
                y: Math.max(12, rect.top - 56),
              });
            }}
            onMouseLeave={() => setHoverPreview(null)}
            className={`inline-flex h-6 max-w-[126px] items-center gap-1 border pr-1.5 pl-2 text-[11.5px] leading-none transition-colors ${radiusCls} ${pillCls}`}
          >
            <KindMicroIcon kind={item.kind} color={item.accentColor} />
            <span className="truncate font-medium">{item.title}</span>

            {!readonly && onRemove && (
              <button
                type="button"
                onClick={(e) => {
                  e.stopPropagation();
                  setHoverPreview(null);
                  onRemove(item.id);
                }}
                aria-label={`移除 ${item.title}`}
                className={`ml-0.5 flex size-3.5 shrink-0 items-center justify-center rounded-full transition-colors ${
                  isLight
                    ? "text-[#64748B] hover:bg-black/10 hover:text-[#0F172A]"
                    : "text-[#8C96A8] hover:bg-white/15 hover:text-white"
                }`}
              >
                <X className="size-2.5" />
              </button>
            )}
          </span>
        ))}

        {overflowCount > 0 && (
          <button
            type="button"
            onClick={() => setExpanded((e) => !e)}
            className={`inline-flex h-6 shrink-0 items-center border px-2 text-[11px] font-medium transition-colors ${radiusCls} ${metaBtnCls}`}
          >
            {expanded ? `收起 (${items.length})` : `+${overflowCount}`}
          </button>
        )}

        {!readonly && onClearAll && items.length >= 3 && (
          <button
            type="button"
            onClick={() => {
              setExpanded(false);
              setHoverPreview(null);
              onClearAll();
            }}
            className={`inline-flex h-6 shrink-0 items-center px-1.5 text-[11px] transition-colors ${
              isLight
                ? "text-[#64748B] hover:text-[#0F172A]"
                : "text-[#8A94A6] hover:text-white"
            }`}
          >
            清空
          </button>
        )}
      </div>

      {/* Fixed-position preview — never clipped by overflow scroll */}
      {hoverPreview && (
        <div
          style={{ left: hoverPreview.x, top: hoverPreview.y }}
          className={`pointer-events-none fixed z-[90] flex w-48 items-center gap-2 rounded-xl border p-1.5 ${
            isLight
              ? "border-black/12 bg-white/96 text-[#0F172A] shadow-[0_12px_30px_rgba(15,23,42,0.18)] backdrop-blur-md"
              : "border-white/16 bg-[#141822]/96 text-[#F1F5F9] shadow-[0_14px_34px_rgba(0,0,0,0.72)] backdrop-blur-md"
          }`}
        >
          <div className="h-8 w-11 shrink-0 overflow-hidden rounded-md bg-[#0E131F]">
            <svg viewBox="0 0 60 42" className="h-full w-full">
              <rect x="0" y="0" width="60" height="8" fill="#1E293B" />
              <rect
                x="6"
                y="13"
                width="26"
                height="11"
                rx="2"
                fill="rgba(59,130,246,0.22)"
                stroke={hoverPreview.item.accentColor}
                strokeWidth="1.6"
              />
              <rect x="36" y="13" width="18" height="11" rx="2" fill="#273244" />
              <rect x="6" y="28" width="48" height="8" rx="2" fill="#172030" />
            </svg>
          </div>
          <div className="flex min-w-0 flex-col leading-tight">
            <span className="truncate text-[11.5px] font-medium">
              {hoverPreview.item.title}
            </span>
            <span className="truncate text-[10px] opacity-65">
              {hoverPreview.item.appName} {hoverPreview.item.resolution}
            </span>
          </div>
        </div>
      )}
    </>
  );
};
