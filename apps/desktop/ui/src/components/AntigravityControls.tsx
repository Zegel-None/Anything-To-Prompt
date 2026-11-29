import { useEffect, useRef, useState, type FC } from "react";
import {
  Check,
  ChevronDown,
  MousePointerClick,
  Scan,
  Table2,
  X,
} from "lucide-react";
import {
  AG_MODELS,
  type AgState,
  type ProposalId,
  type ThemePolarity,
} from "../antigravityData";
import type { PickAttachment } from "../harnesses";

export const AntigravityMark: FC<{ className?: string; color?: string }> = ({
  className = "size-4",
  color = "currentColor",
}) => (
  <svg viewBox="0 0 20 20" fill="none" className={className} aria-hidden="true">
    <path
      d="M10 2.8 16.4 16.2c.2.4-.2.8-.6.6L10 13.8l-5.8 3c-.4.2-.8-.2-.6-.6L10 2.8Z"
      fill={color}
    />
  </svg>
);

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

/**
 * Ultra-minimal 24px micro-pill for picked items.
 * Scales effortlessly from 1 item to 15+ items:
 * - Default compact view shows at most `maxVisible` micro-pills + a `+N` toggle chip
 * - Hovering any pill reveals a lightweight floating thumbnail preview on demand
 * - Includes a quiet clear-all button when >= 3 items are attached
 */
export const PickPillStrip: FC<{
  items: PickAttachment[];
  polarity: ThemePolarity;
  maxVisible?: number;
  readonly?: boolean;
  onRemove?: (id: string) => void;
  onClearAll?: () => void;
}> = ({
  items,
  polarity,
  maxVisible = 5,
  readonly = false,
  onRemove,
  onClearAll,
}) => {
  const [expanded, setExpanded] = useState(false);

  if (items.length === 0) return null;

  const isLight = polarity === "light";
  const overflowCount = items.length > maxVisible ? items.length - maxVisible : 0;
  const visibleItems = expanded || overflowCount === 0 ? items : items.slice(0, maxVisible);

  const pillCls = isLight
    ? "border-black/[0.09] bg-white/85 text-[#1F2430] hover:border-black/20 hover:bg-white shadow-[0_1px_1px_rgba(15,23,42,0.04)]"
    : "border-white/[0.11] bg-white/[0.07] text-[#E6EBF5] hover:border-white/22 hover:bg-white/[0.12]";

  const metaBtnCls = isLight
    ? "border-black/[0.08] bg-black/[0.04] text-[#475569] hover:bg-black/[0.08] hover:text-[#0F172A]"
    : "border-white/[0.10] bg-white/[0.05] text-[#9BA4B5] hover:bg-white/[0.11] hover:text-white";

  const tooltipCls = isLight
    ? "border-black/10 bg-white text-[#1E293B] shadow-[0_10px_26px_rgba(15,23,42,0.16)]"
    : "border-white/14 bg-[#171B24] text-[#F1F5F9] shadow-[0_12px_28px_rgba(0,0,0,0.65)]";

  return (
    <div
      className={`flex flex-wrap items-center gap-1.5 ${
        expanded && items.length > 8
          ? `max-h-[92px] overflow-y-auto pr-1 ${
              isLight ? "atp-scroll-light" : "atp-scroll-dark"
            }`
          : ""
      }`}
    >
      {visibleItems.map((item) => (
        <span
          key={item.id}
          className={`group/pill relative inline-flex h-6 max-w-[132px] items-center gap-1 rounded-full border pr-1.5 pl-2 text-[11.5px] leading-none transition-colors ${pillCls}`}
        >
          <KindMicroIcon kind={item.kind} color={item.accentColor} />
          <span className="truncate font-medium">{item.title}</span>

          {!readonly && onRemove && (
            <button
              type="button"
              onClick={() => onRemove(item.id)}
              aria-label={`移除 ${item.title}`}
              className={`ml-0.5 flex size-3.5 shrink-0 items-center justify-center rounded-full transition-colors ${
                isLight
                  ? "text-[#94A3B8] hover:bg-black/10 hover:text-[#0F172A]"
                  : "text-[#7D8799] hover:bg-white/15 hover:text-white"
              }`}
            >
              <X className="size-2.5" />
            </button>
          )}

          {/* Hover-only lightweight preview — zero resting clutter */}
          <span
            className={`pointer-events-none invisible absolute bottom-7 left-0 z-50 flex w-44 items-center gap-2 rounded-xl border p-1.5 opacity-0 transition-opacity group-hover/pill:visible group-hover/pill:opacity-100 ${tooltipCls}`}
          >
            <span className="h-7 w-10 shrink-0 overflow-hidden rounded-md bg-[#0E131F]">
              <svg viewBox="0 0 60 42" className="h-full w-full">
                <rect x="0" y="0" width="60" height="8" fill="#1E293B" />
                <rect
                  x="6"
                  y="13"
                  width="26"
                  height="11"
                  rx="2"
                  fill="rgba(59,130,246,0.22)"
                  stroke={item.accentColor}
                  strokeWidth="1.6"
                />
                <rect x="36" y="13" width="18" height="11" rx="2" fill="#273244" />
                <rect x="6" y="28" width="48" height="8" rx="2" fill="#172030" />
              </svg>
            </span>
            <span className="flex min-w-0 flex-col leading-tight">
              <span className="truncate text-[11px] font-medium">{item.title}</span>
              <span className="truncate text-[10px] opacity-65">
                {item.appName} {item.resolution}
              </span>
            </span>
          </span>
        </span>
      ))}

      {overflowCount > 0 && (
        <button
          type="button"
          onClick={() => setExpanded((e) => !e)}
          className={`inline-flex h-6 shrink-0 items-center rounded-full border px-2 text-[11px] font-medium transition-colors ${metaBtnCls}`}
        >
          {expanded ? `收起 (${items.length})` : `+${overflowCount}`}
        </button>
      )}

      {!readonly && onClearAll && items.length >= 3 && (
        <button
          type="button"
          onClick={() => {
            setExpanded(false);
            onClearAll();
          }}
          className={`inline-flex h-6 shrink-0 items-center rounded-full px-1.5 text-[11px] transition-colors ${
            isLight
              ? "text-[#64748B] hover:text-[#0F172A]"
              : "text-[#7C8596] hover:text-white"
          }`}
        >
          清空
        </button>
      )}
    </div>
  );
};

interface AgModelMenuProps {
  proposal: ProposalId;
  polarity: ThemePolarity;
  state: AgState;
  onChange: (patch: Partial<AgState>) => void;
  align?: "left" | "right";
}

export const AgModelMenu: FC<AgModelMenuProps> = ({
  proposal,
  polarity,
  state,
  onChange,
  align = "left",
}) => {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  const active = AG_MODELS.find((m) => m.id === state.model) ?? AG_MODELS[0];
  const isLight = polarity === "light";

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node)) setOpen(false);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setOpen(false);
    };
    window.addEventListener("mousedown", onDown);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("mousedown", onDown);
      window.removeEventListener("keydown", onKey);
    };
  }, [open]);

  const triggerCls =
    proposal === "daylight"
      ? isLight
        ? "flex h-7 items-center gap-1 rounded-full px-2.5 text-xs font-medium text-[#3C4043] hover:bg-[#E4ECF9] transition-colors"
        : "flex h-7 items-center gap-1 rounded-full px-2.5 text-xs font-medium text-[#D2D8E4] hover:bg-white/[0.08] transition-colors"
      : isLight
        ? "flex h-7 items-center gap-1 rounded-lg px-2 text-xs font-medium text-[#1E293B] hover:bg-black/[0.06] transition-colors"
        : "flex h-7 items-center gap-1 rounded-lg px-2 text-xs font-medium text-[#DDE3EE] hover:bg-white/[0.10] transition-colors";

  const menuCls = isLight
    ? "border-black/10 bg-white/96 text-[#1E293B] backdrop-blur-xl shadow-[0_14px_34px_rgba(15,23,42,0.16)]"
    : "border-white/14 bg-[#191E29]/96 text-[#F1F5F9] backdrop-blur-xl shadow-[0_18px_40px_rgba(0,0,0,0.68)]";

  const accentCheck = isLight ? "text-[#1A73E8]" : "text-[#60A5FA]";

  return (
    <div ref={ref} className="relative">
      <button
        type="button"
        onClick={() => setOpen((o) => !o)}
        className={triggerCls}
      >
        <span className="whitespace-nowrap">{active.label}</span>
        <ChevronDown className="size-3.5 opacity-60" />
      </button>

      {open && (
        <div
          className={`animate-pop absolute bottom-9 z-50 w-56 rounded-xl border p-1.5 ${
            align === "right" ? "right-0" : "left-0"
          } ${menuCls}`}
        >
          {AG_MODELS.map((m) => (
            <button
              key={m.id}
              type="button"
              onClick={() => {
                onChange({ model: m.id });
                setOpen(false);
              }}
              className={`flex w-full items-start gap-2 rounded-lg px-2.5 py-2 text-left transition-colors ${
                isLight ? "hover:bg-black/[0.045]" : "hover:bg-white/[0.07]"
              }`}
            >
              <span
                className={`mt-0.5 flex size-4 shrink-0 items-center justify-center ${accentCheck}`}
              >
                {m.id === state.model ? <Check className="size-3.5" /> : null}
              </span>
              <span className="flex flex-col">
                <span className="text-xs font-medium">{m.label}</span>
                <span
                  className={`text-[11px] ${
                    isLight ? "text-[#64748B]" : "text-[#8E96A5]"
                  }`}
                >
                  {m.note}
                </span>
              </span>
            </button>
          ))}
        </div>
      )}
    </div>
  );
};

export const AgModeSwitch: FC<{
  proposal: ProposalId;
  polarity: ThemePolarity;
  mode: AgState["mode"];
  onChange: (mode: AgState["mode"]) => void;
}> = ({ proposal, polarity, mode, onChange }) => {
  const isLight = polarity === "light";

  if (proposal === "daylight") {
    return (
      <div
        className={`flex items-center rounded-full p-0.5 text-[11px] ${
          isLight ? "bg-[#E6EDF8]" : "bg-[#191C22]"
        }`}
      >
        {(["planning", "fast"] as const).map((m) => (
          <button
            key={m}
            type="button"
            onClick={() => onChange(m)}
            className={`rounded-full px-2.5 py-0.5 font-medium transition-colors ${
              mode === m
                ? isLight
                  ? "bg-white text-[#1A73E8] shadow-[0_1px_2px_rgba(15,23,42,0.08)]"
                  : "bg-[#313643] text-[#93C5FD]"
                : isLight
                  ? "text-[#5F6368] hover:text-[#1F1F1F]"
                  : "text-[#8E96A5] hover:text-white"
            }`}
          >
            {m === "planning" ? "Planning" : "Fast"}
          </button>
        ))}
      </div>
    );
  }

  return (
    <div
      className={`flex items-center rounded-lg border p-0.5 text-[11px] ${
        isLight
          ? "border-black/[0.08] bg-black/[0.04]"
          : "border-white/12 bg-black/25"
      }`}
    >
      {(["planning", "fast"] as const).map((m) => (
        <button
          key={m}
          type="button"
          onClick={() => onChange(m)}
          className={`rounded-md px-2 py-0.5 font-medium transition-colors ${
            mode === m
              ? isLight
                ? "bg-white text-[#1D4ED8] shadow-[0_1px_2px_rgba(15,23,42,0.08)]"
                : "bg-white/16 text-white"
              : isLight
                ? "text-[#475569] hover:text-[#0F172A]"
                : "text-[#9CA3B2] hover:text-white"
          }`}
        >
          {m === "planning" ? "Planning" : "Fast"}
        </button>
      ))}
    </div>
  );
};
