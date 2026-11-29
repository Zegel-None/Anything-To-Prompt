import { useState, type FC } from "react";
import {
  ActionBarPrimitive,
  AuiIf,
  ComposerPrimitive,
  MessagePrimitive,
  ThreadPrimitive,
  useAuiState,
} from "@assistant-ui/react";
import { MarkdownTextPrimitive } from "@assistant-ui/react-markdown";
import remarkGfm from "remark-gfm";
import {
  ArrowDown,
  ArrowUp,
  Check,
  Copy,
  Crosshair,
  GripVertical,
  PanelBottomClose,
  Pin,
  Plus,
  RotateCcw,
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

interface VerticalDockProps {
  harnessId: HarnessId;
  controlState: HarnessControlState;
  picks: PickAttachment[];
  pinned: boolean;
  heightClass?: string;
  showHarnessTabs?: boolean;
  onSelectHarness?: (id: HarnessId) => void;
  onControlChange: (patch: Partial<HarnessControlState>) => void;
  onAddPick: () => void;
  onRemovePick: (id: string) => void;
  onTogglePin: () => void;
  onCollapseHorizontal?: () => void;
  onClearThread?: () => void;
}

const MarkdownBody: FC = () => (
  <MarkdownTextPrimitive
    remarkPlugins={[remarkGfm]}
    className="aui-md"
  />
);

const UserMessageView: FC<{ harnessId: HarnessId }> = ({ harnessId }) => {
  const cfg = HARNESSES[harnessId];
  const customAttachments = useAuiState(
    (s) =>
      ((s.message.metadata?.custom as { attachments?: PickAttachment[] } | undefined)
        ?.attachments ?? []) as PickAttachment[],
  );

  return (
    <MessagePrimitive.Root className="group/msg flex w-full flex-col items-end gap-1.5">
      {customAttachments.length > 0 && (
        <div className="flex max-w-[92%] flex-wrap justify-end gap-1.5">
          {customAttachments.map((item) => (
            <PickThumbnail key={item.id} item={item} compact />
          ))}
        </div>
      )}
      <div
        className="max-w-[86%] rounded-2xl px-3.5 py-2.5 text-[13.5px] leading-relaxed break-words whitespace-pre-wrap"
        style={{
          backgroundColor: cfg.userBubbleBg,
          color: cfg.userBubbleText,
        }}
      >
        <MessagePrimitive.Parts>
          {({ part }) => {
            if (part.type === "text") return <MarkdownBody />;
            return null;
          }}
        </MessagePrimitive.Parts>
      </div>
    </MessagePrimitive.Root>
  );
};

const AssistantMessageView: FC<{ harnessId: HarnessId }> = ({ harnessId }) => {
  const cfg = HARNESSES[harnessId];
  return (
    <MessagePrimitive.Root className="group/msg flex w-full flex-col gap-1.5">
      <div className="flex items-start gap-2.5">
        <div className="mt-0.5 flex size-6 shrink-0 items-center justify-center rounded-lg border border-white/10 bg-white/[0.04]">
          <HarnessIcon id={harnessId} className="size-3.5" />
        </div>
        <div
          className={`min-w-0 flex-1 text-[13.5px] leading-[1.65] text-[#E4E7EE] ${
            cfg.useSerifProse ? "font-claude-serif text-[14.5px] leading-[1.72] text-[#EFECE5]" : ""
          }`}
        >
          <MessagePrimitive.Parts>
            {({ part }) => {
              if (part.type === "text") return <MarkdownBody />;
              return null;
            }}
          </MessagePrimitive.Parts>

          <ActionBarPrimitive.Root className="mt-1.5 flex items-center gap-1 opacity-0 transition-opacity group-focus-within/msg:opacity-100 group-hover/msg:opacity-100">
            <ActionBarPrimitive.Copy
              aria-label="复制回复"
              className="flex size-6 items-center justify-center rounded-md text-[#8D94A2] transition-colors hover:bg-white/[0.08] hover:text-white"
            >
              <AuiIf condition={(s) => s.message.isCopied}>
                <Check className="size-3.5 text-emerald-400" />
              </AuiIf>
              <AuiIf condition={(s) => !s.message.isCopied}>
                <Copy className="size-3.5" />
              </AuiIf>
            </ActionBarPrimitive.Copy>
          </ActionBarPrimitive.Root>
        </div>
      </div>
    </MessagePrimitive.Root>
  );
};

export const VerticalDock: FC<VerticalDockProps> = ({
  harnessId,
  controlState,
  picks,
  pinned,
  heightClass = "h-[600px]",
  showHarnessTabs = true,
  onSelectHarness,
  onControlChange,
  onAddPick,
  onRemovePick,
  onTogglePin,
  onCollapseHorizontal,
  onClearThread,
}) => {
  const [focused, setFocused] = useState(false);
  const cfg = HARNESSES[harnessId];

  return (
    <div
      className={`flex w-full flex-col overflow-hidden rounded-2xl border shadow-[0_24px_60px_-16px_rgba(0,0,0,0.82)] transition-colors ${heightClass}`}
      style={{
        backgroundColor: cfg.shellBg,
        borderColor: cfg.shellBorder,
      }}
    >
      {/* Unified quiet window chrome */}
      <div
        className="flex h-10 shrink-0 items-center justify-between border-b px-2.5"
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
                    className={`flex h-6 items-center gap-1 rounded-md px-1.5 text-xs transition-colors ${
                      active
                        ? "bg-white/[0.10] font-medium text-white"
                        : "text-[#8C93A1] hover:bg-white/[0.05] hover:text-[#DCE0E8]"
                    }`}
                  >
                    <HarnessIcon id={id} className="size-3.5 shrink-0" />
                    <span className="hidden sm:inline">{h.shortName}</span>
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
          {onClearThread && (
            <button
              type="button"
              onClick={onClearThread}
              title="新建会话"
              className="flex size-6 items-center justify-center rounded-md text-[#7F8694] transition-colors hover:bg-white/[0.07] hover:text-[#ECEEF2]"
            >
              <RotateCcw className="size-3.5" />
            </button>
          )}
          {onCollapseHorizontal && (
            <button
              type="button"
              onClick={onCollapseHorizontal}
              title="收起为横版悬浮条"
              className="flex h-6 items-center gap-1 rounded-md px-2 text-[11px] text-[#969CA8] transition-colors hover:bg-white/[0.07] hover:text-white"
            >
              <PanelBottomClose className="size-3.5" />
              <span>横版</span>
            </button>
          )}
          <button
            type="button"
            onClick={onTogglePin}
            title={pinned ? "已置顶" : "置顶"}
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
            title="关闭"
            className="flex size-6 items-center justify-center rounded-md text-[#7F8694] transition-colors hover:bg-white/[0.07] hover:text-[#ECEEF2]"
          >
            <X className="size-3.5" />
          </button>
        </div>
      </div>

      {/* Real @assistant-ui/react ThreadPrimitive */}
      <ThreadPrimitive.Root className="relative flex min-h-0 flex-1 flex-col">
        <ThreadPrimitive.Viewport className="atp-scroll relative flex flex-1 flex-col overflow-y-auto px-3.5 pt-4 pb-3">
          <AuiIf condition={(s) => s.thread.isEmpty}>
            <div className="my-auto flex flex-col items-center justify-center gap-2.5 px-4 text-center">
              <div className="flex size-10 items-center justify-center rounded-2xl border border-white/10 bg-white/[0.04]">
                <HarnessIcon id={harnessId} className="size-5" />
              </div>
              <p
                className={`text-base text-[#ECEEF2] ${
                  cfg.useSerifProse ? "font-claude-serif text-lg" : "font-medium"
                }`}
              >
                {cfg.name}
              </p>
              <p className="max-w-[260px] text-xs leading-relaxed text-[#8A919E]">
                按住 Ctrl 拾取任意桌面控件或截图，直接在此发起对话。
              </p>
            </div>
          </AuiIf>

          <AuiIf condition={(s) => !s.thread.isEmpty}>
            <div className="flex flex-col gap-5 pb-4">
              <ThreadPrimitive.Messages>
                {({ message }) => {
                  if (message.role === "user") {
                    return <UserMessageView harnessId={harnessId} />;
                  }
                  return <AssistantMessageView harnessId={harnessId} />;
                }}
              </ThreadPrimitive.Messages>
            </div>
          </AuiIf>
        </ThreadPrimitive.Viewport>

        {/* Scroll-to-bottom + Sticky Composer Footer */}
        <div
          className="relative shrink-0 px-3 pt-1 pb-3"
          style={{ backgroundColor: cfg.shellBg }}
        >
          <ThreadPrimitive.ScrollToBottom
            aria-label="回到底部"
            className="absolute -top-9 left-1/2 z-20 flex size-7 -translate-x-1/2 items-center justify-center rounded-full border border-white/12 bg-[#1D2028] text-[#D2D6E0] shadow-lg transition-opacity disabled:pointer-events-none disabled:opacity-0 hover:bg-[#272B36]"
          >
            <ArrowDown className="size-3.5" />
          </ThreadPrimitive.ScrollToBottom>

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
              className="max-h-28 min-h-[24px] w-full resize-none bg-transparent text-[13.5px] leading-6 text-[#F2F4F8] outline-none placeholder:text-[#787F8C]"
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
                  compact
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
      </ThreadPrimitive.Root>
    </div>
  );
};
