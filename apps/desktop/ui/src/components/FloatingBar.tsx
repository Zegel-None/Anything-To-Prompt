import { useState, type FC } from "react";
import { AuiIf, ComposerPrimitive } from "@assistant-ui/react";
import {
  ArrowUp,
  Crosshair,
  GripVertical,
  PanelRightOpen,
  Pin,
  Plus,
  Square,
  X,
} from "lucide-react";
import {
  HARNESS_ORDER,
  HARNESSES,
  type HarnessControlState,
  type HarnessId,
  type PickAttachment,
} from "../harnesses";
import { HarnessControls } from "./HarnessControls";
import { HarnessIcon } from "./HarnessIcons";
import { PickThumbnail } from "./PickAttachments";

interface FloatingBarProps {
  harnessId: HarnessId;
  controlState: HarnessControlState;
  picks: PickAttachment[];
  pinned: boolean;
  showHarnessTabs?: boolean;
  onSelectHarness?: (id: HarnessId) => void;
  onControlChange: (patch: Partial<HarnessControlState>) => void;
  onAddPick: () => void;
  onRemovePick: (id: string) => void;
  onTogglePin: () => void;
  onExpandVertical?: () => void;
}

export const FloatingBar: FC<FloatingBarProps> = ({
  harnessId,
  controlState,
  picks,
  pinned,
  showHarnessTabs = true,
  onSelectHarness,
  onControlChange,
  onAddPick,
  onRemovePick,
  onTogglePin,
  onExpandVertical,
}) => {
  const [focused, setFocused] = useState(false);
  const cfg = HARNESSES[harnessId];

  return (
    <div
      className="w-full overflow-visible rounded-2xl border shadow-[0_22px_54px_-16px_rgba(0,0,0,0.78)] transition-colors"
      style={{
        backgroundColor: cfg.shellBg,
        borderColor: cfg.shellBorder,
      }}
    >
      {/* Top quiet window chrome */}
      <div
        className="flex h-9 items-center justify-between rounded-t-2xl border-b px-2.5"
        style={{
          backgroundColor: cfg.headerBg,
          borderColor: "rgba(255,255,255,0.06)",
        }}
      >
        <div className="flex min-w-0 items-center gap-1.5">
          <GripVertical className="size-3.5 shrink-0 text-[#5C6370]" />
          {showHarnessTabs && onSelectHarness ? (
            <div className="flex items-center gap-0.5">
              {HARNESS_ORDER.map((id) => {
                const h = HARNESSES[id];
                const active = id === harnessId;
                return (
                  <button
                    key={id}
                    type="button"
                    onClick={() => onSelectHarness(id)}
                    className={`flex h-6 items-center gap-1.5 rounded-md px-2 text-xs transition-colors ${
                      active
                        ? "bg-white/[0.10] font-medium text-white"
                        : "text-[#8C93A1] hover:bg-white/[0.05] hover:text-[#DCE0E8]"
                    }`}
                  >
                    <HarnessIcon id={id} className="size-3.5 shrink-0" />
                    <span>{h.shortName}</span>
                  </button>
                );
              })}
            </div>
          ) : (
            <div className="flex items-center gap-1.5 pl-0.5">
              <HarnessIcon id={harnessId} className="size-3.5 shrink-0" />
              <span className="text-xs font-medium text-[#ECEEF2]">{cfg.name}</span>
            </div>
          )}
        </div>

        <div className="flex items-center gap-0.5">
          {onExpandVertical && (
            <button
              type="button"
              onClick={onExpandVertical}
              title="切换至竖版侧边对话"
              className="flex h-6 items-center gap-1 rounded-md px-2 text-[11px] text-[#969CA8] transition-colors hover:bg-white/[0.07] hover:text-white"
            >
              <PanelRightOpen className="size-3.5" />
              <span>竖版</span>
            </button>
          )}
          <button
            type="button"
            onClick={onTogglePin}
            title={pinned ? "已置顶" : "置顶窗口"}
            className={`flex size-6 items-center justify-center rounded-md transition-colors ${
              pinned
                ? "bg-white/[0.10] text-white"
                : "text-[#7F8694] hover:bg-white/[0.07] hover:text-[#ECEEF2]"
            }`}
          >
            <Pin className="size-3.5" />
          </button>
          <button
            type="button"
            title="收起悬浮条"
            className="flex size-6 items-center justify-center rounded-md text-[#7F8694] transition-colors hover:bg-white/[0.07] hover:text-[#ECEEF2]"
          >
            <X className="size-3.5" />
          </button>
        </div>
      </div>

      {/* Real @assistant-ui/react ComposerPrimitive */}
      <div className="p-2.5">
        <ComposerPrimitive.Root
          onFocus={() => setFocused(true)}
          onBlur={() => setFocused(false)}
          className={`flex w-full flex-col gap-2 border px-3 pt-2.5 pb-2 transition-colors ${cfg.composerRadius}`}
          style={{
            backgroundColor: cfg.composerBg,
            borderColor: focused ? cfg.composerFocusBorder : cfg.composerBorder,
          }}
        >
          {picks.length > 0 && (
            <div className="atp-scroll flex items-center gap-2 overflow-x-auto pb-0.5">
              {picks.map((item) => (
                <PickThumbnail
                  key={item.id}
                  item={item}
                  compact
                  onRemove={onRemovePick}
                />
              ))}
            </div>
          )}

          <ComposerPrimitive.Input
            rows={1}
            placeholder={cfg.placeholder}
            className="max-h-32 min-h-[26px] w-full resize-none bg-transparent text-sm leading-6 text-[#F2F4F8] outline-none placeholder:text-[#787F8C]"
          />

          <div className="flex items-center justify-between gap-2 pt-0.5">
            <div className="flex min-w-0 flex-wrap items-center gap-1">
              <button
                type="button"
                onClick={onAddPick}
                title="模拟按住 Ctrl 拾取屏幕控件"
                className="flex h-7 items-center gap-1 rounded-lg px-2 text-xs text-[#9EA5B3] transition-colors hover:bg-white/[0.07] hover:text-white"
              >
                <Plus className="size-3.5" />
                <Crosshair className="size-3.5 opacity-80" />
              </button>

              <HarnessControls
                harnessId={harnessId}
                state={controlState}
                onChange={onControlChange}
              />
            </div>

            <div className="flex shrink-0 items-center">
              <AuiIf condition={(s) => s.thread.isRunning}>
                <ComposerPrimitive.Cancel
                  aria-label="停止生成"
                  className={`flex size-8 items-center justify-center transition-colors ${cfg.sendBtnClass}`}
                >
                  <Square className="size-3 fill-current" />
                </ComposerPrimitive.Cancel>
              </AuiIf>
              <AuiIf condition={(s) => !s.thread.isRunning}>
                <ComposerPrimitive.Send
                  aria-label="发送"
                  className={`flex size-8 items-center justify-center transition-all disabled:opacity-35 ${cfg.sendBtnClass}`}
                >
                  <ArrowUp className="size-4" />
                </ComposerPrimitive.Send>
              </AuiIf>
            </div>
          </div>
        </ComposerPrimitive.Root>
      </div>
    </div>
  );
};
