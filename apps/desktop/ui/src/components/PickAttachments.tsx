import type { FC } from "react";
import { X } from "lucide-react";
import type { PickAttachment } from "../harnesses";

interface PickThumbnailProps {
  item: PickAttachment;
  compact?: boolean;
  onRemove?: (id: string) => void;
}

const MiniCaptureSvg: FC<{ item: PickAttachment }> = ({ item }) => {
  if (item.kind === "button") {
    return (
      <svg viewBox="0 0 64 44" className="h-full w-full bg-[#0E1117]">
        <rect x="0" y="0" width="64" height="10" fill="#1A1F2B" />
        <circle cx="6" cy="5" r="1.5" fill="#4B5563" />
        <circle cx="11" cy="5" r="1.5" fill="#4B5563" />
        <rect x="6" y="16" width="22" height="10" rx="2.5" fill="#232938" />
        <rect
          x="32"
          y="15"
          width="26"
          height="12"
          rx="3"
          fill="rgba(59,130,246,0.22)"
          stroke={item.accentColor}
          strokeWidth="1.6"
        />
        <rect x="37" y="20" width="16" height="2" rx="1" fill="#E5E7EB" />
        <rect x="6" y="31" width="52" height="7" rx="2" fill="#171B24" />
      </svg>
    );
  }
  if (item.kind === "region") {
    return (
      <svg viewBox="0 0 64 44" className="h-full w-full bg-[#111215]">
        <rect x="5" y="6" width="38" height="3" rx="1.5" fill="#374151" />
        <rect
          x="5"
          y="13"
          width="54"
          height="21"
          rx="3"
          fill="rgba(245,158,11,0.12)"
          stroke={item.accentColor}
          strokeWidth="1.4"
          strokeDasharray="3 2"
        />
        <rect x="9" y="18" width="28" height="2.5" rx="1" fill="#FBBF24" />
        <rect x="9" y="24" width="42" height="2" rx="1" fill="#9CA3AF" />
        <rect x="9" y="29" width="34" height="2" rx="1" fill="#6B7280" />
      </svg>
    );
  }
  return (
    <svg viewBox="0 0 64 44" className="h-full w-full bg-[#101513]">
      <rect
        x="5"
        y="6"
        width="54"
        height="32"
        rx="3"
        fill="rgba(16,185,129,0.10)"
        stroke={item.accentColor}
        strokeWidth="1.3"
      />
      <line x1="5" y1="15" x2="59" y2="15" stroke="#10B981" strokeOpacity="0.45" />
      <line x1="5" y1="24" x2="59" y2="24" stroke="#10B981" strokeOpacity="0.25" />
      <line x1="25" y1="6" x2="25" y2="38" stroke="#10B981" strokeOpacity="0.3" />
      <line x1="43" y1="6" x2="43" y2="38" stroke="#10B981" strokeOpacity="0.3" />
      <rect x="9" y="9" width="12" height="2.5" rx="1" fill="#D1FAE5" />
      <rect x="29" y="9" width="10" height="2.5" rx="1" fill="#A7F3D0" />
    </svg>
  );
};

export const PickThumbnail: FC<PickThumbnailProps> = ({
  item,
  compact = false,
  onRemove,
}) => {
  return (
    <div
      className={`group/chip relative flex shrink-0 items-center gap-2 rounded-xl border border-white/10 bg-white/[0.04] pr-2.5 pl-1.5 transition-colors hover:border-white/18 ${
        compact ? "h-10" : "h-11"
      }`}
    >
      <div
        className={`overflow-hidden rounded-lg border border-white/10 ${
          compact ? "h-7 w-10" : "h-8 w-11"
        }`}
      >
        <MiniCaptureSvg item={item} />
      </div>
      <div className="flex min-w-0 flex-col leading-tight">
        <span className="max-w-[118px] truncate text-xs font-medium text-[#ECEEF2]">
          {item.title}
        </span>
        <span className="max-w-[118px] truncate text-[11px] text-[#8E95A3]">
          {item.appName}
        </span>
      </div>
      {onRemove ? (
        <button
          type="button"
          onClick={() => onRemove(item.id)}
          aria-label={`移除 ${item.title}`}
          className="absolute -top-1.5 -right-1.5 flex size-4 items-center justify-center rounded-full border border-white/15 bg-[#1B1E26] text-[#C8CDD8] opacity-0 transition-opacity group-hover/chip:opacity-100 hover:bg-white hover:text-[#111317] focus:opacity-100"
        >
          <X className="size-2.5" />
        </button>
      ) : null}
    </div>
  );
};
