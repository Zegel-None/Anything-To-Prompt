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
  GripHorizontal,
  PanelBottomClose,
  PanelRightOpen,
  Pin,
  Plus,
  RotateCcw,
  Square,
  X,
} from "lucide-react";
import type { AgState, ProposalId, ThemePolarity } from "../antigravityData";
import type { PickAttachment } from "../harnesses";
import {
  AgModeSwitch,
  AgModelMenu,
  AntigravityMark,
  PickPillStrip,
} from "./AntigravityControls";

export interface ProposalComponentProps {
  proposal: ProposalId;
  polarity: ThemePolarity;
  agState: AgState;
  picks: PickAttachment[];
  pinned: boolean;
  onAgStateChange: (patch: Partial<AgState>) => void;
  onAddPick: () => void;
  onRemovePick: (id: string) => void;
  onClearPicks: () => void;
  onTogglePin: () => void;
  onSwitchOrientation?: () => void;
  onClearThread?: () => void;
  verticalHeightClass?: string;
}

const DarkMarkdown: FC = () => (
  <MarkdownTextPrimitive remarkPlugins={[remarkGfm]} className="aui-md aui-md-dark" />
);

const LightMarkdown: FC = () => (
  <MarkdownTextPrimitive remarkPlugins={[remarkGfm]} className="aui-md aui-md-light" />
);

/* ============================================================================
   HORIZONTAL FLOATING BARS — A / B / E (Each with Light & Dark polarity)
   ============================================================================ */

export const AntigravityHorizontalBar: FC<ProposalComponentProps> = (props) => {
  switch (props.proposal) {
    case "daylight":
      return <DaylightHorizontal {...props} />;
    case "acrylic":
      return <AcrylicHorizontal {...props} />;
    case "island":
      return <IslandHorizontal {...props} />;
  }
};

/* A. 云端白瓷 / 云端暗石 — Google Material Soft Capsule */
const DaylightHorizontal: FC<ProposalComponentProps> = ({
  polarity,
  agState,
  picks,
  pinned,
  onAgStateChange,
  onAddPick,
  onRemovePick,
  onClearPicks,
  onTogglePin,
  onSwitchOrientation,
}) => {
  const [focused, setFocused] = useState(false);
  const isLight = polarity === "light";

  return (
    <div
      className={`w-full rounded-[28px] border p-3 transition-colors ${
        isLight
          ? "border-[#E2E8F0] bg-white text-[#1F1F1F] shadow-[0_22px_48px_-14px_rgba(15,23,42,0.16),0_2px_6px_rgba(15,23,42,0.05)]"
          : "border-white/[0.09] bg-[#1E2026] text-[#EEF1F6] shadow-[0_24px_56px_-14px_rgba(0,0,0,0.72)]"
      }`}
    >
      {/* Ultra-light inline top strip */}
      <div className="mb-2 flex items-center justify-between px-2">
        <div className="flex items-center gap-2">
          <div
            className={`flex size-6 items-center justify-center rounded-full ${
              isLight ? "bg-[#E8F0FE]" : "bg-[#2C3548]"
            }`}
          >
            <AntigravityMark
              className="size-3.5"
              color={isLight ? "#1A73E8" : "#7AA2F7"}
            />
          </div>
          <span className="text-[13px] font-semibold tracking-tight">
            Antigravity
          </span>
        </div>

        <div className="flex shrink-0 items-center gap-1">
          {onSwitchOrientation && (
            <button
              type="button"
              onClick={onSwitchOrientation}
              className={`flex h-7 shrink-0 items-center gap-1 rounded-full px-2.5 text-xs font-medium whitespace-nowrap transition-colors ${
                isLight
                  ? "text-[#5F6368] hover:bg-[#F1F5F9] hover:text-[#1F1F1F]"
                  : "text-[#9CA3B2] hover:bg-white/[0.08] hover:text-white"
              }`}
            >
              <PanelRightOpen className="size-3.5" />
              <span>竖版</span>
            </button>
          )}
          <button
            type="button"
            onClick={onTogglePin}
            title={pinned ? "已置顶" : "置顶"}
            className={`flex size-7 shrink-0 items-center justify-center rounded-full transition-colors ${
              pinned
                ? isLight
                  ? "bg-[#E8F0FE] text-[#1A73E8]"
                  : "bg-[#2D384F] text-[#7AA2F7]"
                : isLight
                  ? "text-[#5F6368] hover:bg-[#F1F5F9]"
                  : "text-[#8E96A5] hover:bg-white/[0.08]"
            }`}
          >
            <Pin className="size-3.5" />
          </button>
          <button
            type="button"
            title="收起"
            className={`flex size-7 shrink-0 items-center justify-center rounded-full transition-colors ${
              isLight
                ? "text-[#5F6368] hover:bg-[#F1F5F9]"
                : "text-[#8E96A5] hover:bg-white/[0.08]"
            }`}
          >
            <X className="size-3.5" />
          </button>
        </div>
      </div>

      {/* Soft inset capsule */}
      <ComposerPrimitive.Root
        onFocus={() => setFocused(true)}
        onBlur={() => setFocused(false)}
        className={`flex w-full flex-col gap-2 rounded-[22px] border px-3.5 pt-2.5 pb-2.5 transition-colors ${
          isLight
            ? focused
              ? "border-[#1A73E8]/55 bg-[#F8FAFE]"
              : "border-transparent bg-[#F3F6FC]"
            : focused
              ? "border-[#60A5FA]/50 bg-[#2A2E38]"
              : "border-transparent bg-[#262932]"
        }`}
      >
        <PickPillStrip
          items={picks}
          polarity={polarity}
          maxVisible={5}
          onRemove={onRemovePick}
          onClearAll={onClearPicks}
        />

        <ComposerPrimitive.Input
          rows={1}
          placeholder="向 Antigravity 提问，按住 Ctrl 拾取屏幕元素…"
          className={`max-h-32 min-h-[26px] w-full resize-none bg-transparent text-[14px] leading-6 outline-none ${
            isLight
              ? "text-[#1F1F1F] placeholder:text-[#74777F]"
              : "text-[#F1F5F9] placeholder:text-[#868E9E]"
          }`}
        />

        <div className="flex items-center justify-between gap-2">
          <div className="flex flex-wrap items-center gap-1.5">
            <button
              type="button"
              onClick={onAddPick}
              title="拾取屏幕控件"
              className={`flex h-7 items-center gap-1 rounded-full px-2.5 text-xs font-medium transition-colors ${
                isLight
                  ? "bg-white text-[#444746] shadow-[0_1px_2px_rgba(15,23,42,0.06)] hover:bg-[#E8F0FE] hover:text-[#1A73E8]"
                  : "bg-[#1E2128] text-[#C8D0DF] hover:bg-[#313747] hover:text-white"
              }`}
            >
              <Crosshair className="size-3.5" />
              <span>拾取</span>
            </button>
            <AgModeSwitch
              proposal="daylight"
              polarity={polarity}
              mode={agState.mode}
              onChange={(mode) => onAgStateChange({ mode })}
            />
            <AgModelMenu
              proposal="daylight"
              polarity={polarity}
              state={agState}
              onChange={onAgStateChange}
            />
          </div>

          <div className="flex shrink-0 items-center">
            <AuiIf condition={(s) => s.thread.isRunning}>
              <ComposerPrimitive.Cancel
                className={`flex size-8 items-center justify-center rounded-full text-white transition-colors ${
                  isLight
                    ? "bg-[#1A73E8] hover:bg-[#1557B0]"
                    : "bg-[#4F8CFF] hover:bg-[#3B7DF8]"
                }`}
              >
                <Square className="size-3 fill-current" />
              </ComposerPrimitive.Cancel>
            </AuiIf>
            <AuiIf condition={(s) => !s.thread.isRunning}>
              <ComposerPrimitive.Send
                className={`flex size-8 items-center justify-center rounded-full text-white transition-all disabled:opacity-35 ${
                  isLight
                    ? "bg-[#1A73E8] shadow-[0_2px_8px_rgba(26,115,232,0.32)] hover:bg-[#1557B0]"
                    : "bg-[#4F8CFF] shadow-[0_2px_10px_rgba(79,140,255,0.38)] hover:bg-[#3B7DF8]"
                }`}
              >
                <ArrowUp className="size-4" />
              </ComposerPrimitive.Send>
            </AuiIf>
          </div>
        </div>
      </ComposerPrimitive.Root>
    </div>
  );
};

/* B. 液态玻璃 — Windows 11 Acrylic Spotlight (Light Glass / Dark Glass) */
const AcrylicHorizontal: FC<ProposalComponentProps> = ({
  polarity,
  agState,
  picks,
  pinned,
  onAgStateChange,
  onAddPick,
  onRemovePick,
  onClearPicks,
  onTogglePin,
  onSwitchOrientation,
}) => {
  const isLight = polarity === "light";

  return (
    <div
      className={`w-full rounded-[24px] border p-3.5 backdrop-blur-2xl transition-colors ${
        isLight
          ? "border-white/75 bg-white/64 text-[#0F172A] shadow-[0_22px_54px_-12px_rgba(15,23,42,0.22),inset_0_1px_0_rgba(255,255,255,0.92)]"
          : "border-white/18 bg-[rgba(20,25,36,0.62)] text-[#F1F5F9] shadow-[0_26px_64px_-12px_rgba(0,0,0,0.65),inset_0_1px_0_rgba(255,255,255,0.24)]"
      }`}
    >
      <ComposerPrimitive.Root className="flex w-full flex-col gap-2.5">
        <PickPillStrip
          items={picks}
          polarity={polarity}
          maxVisible={5}
          onRemove={onRemovePick}
          onClearAll={onClearPicks}
        />

        {/* Spotlight-style hero input row */}
        <div className="flex items-start gap-2.5 px-0.5">
          <div
            className={`mt-0.5 flex size-8 shrink-0 items-center justify-center rounded-xl border ${
              isLight
                ? "border-white/80 bg-white/75 shadow-[0_2px_8px_rgba(15,23,42,0.08)]"
                : "border-white/18 bg-white/[0.10] shadow-[inset_0_1px_0_rgba(255,255,255,0.25)]"
            }`}
          >
            <AntigravityMark
              className="size-4"
              color={isLight ? "#2563EB" : "#93C5FD"}
            />
          </div>
          <ComposerPrimitive.Input
            rows={1}
            placeholder="Spotlight 悬浮输入… 按住 Ctrl 随时拾取屏幕元素"
            className={`max-h-32 min-h-[32px] flex-1 resize-none bg-transparent py-1 text-[14.5px] leading-6 outline-none ${
              isLight
                ? "text-[#0F172A] placeholder:text-[#475569]/75"
                : "text-white placeholder:text-white/45"
            }`}
          />
          <div className="flex shrink-0 items-center pt-0.5">
            <AuiIf condition={(s) => s.thread.isRunning}>
              <ComposerPrimitive.Cancel className="flex size-8 items-center justify-center rounded-xl bg-gradient-to-b from-[#3B82F6] to-[#2563EB] text-white">
                <Square className="size-3 fill-current" />
              </ComposerPrimitive.Cancel>
            </AuiIf>
            <AuiIf condition={(s) => !s.thread.isRunning}>
              <ComposerPrimitive.Send
                className={`flex size-8 items-center justify-center rounded-xl text-white transition-all hover:brightness-110 disabled:opacity-35 ${
                  isLight
                    ? "bg-gradient-to-b from-[#3B82F6] to-[#2563EB] shadow-[0_4px_12px_rgba(37,99,235,0.35)]"
                    : "bg-gradient-to-b from-[#60A5FA] to-[#3B82F6] shadow-[0_4px_14px_rgba(59,130,246,0.45)]"
                }`}
              >
                <ArrowUp className="size-4" />
              </ComposerPrimitive.Send>
            </AuiIf>
          </div>
        </div>

        {/* Frosted glass micro-control rail */}
        <div
          className={`flex items-center justify-between gap-2 border-t pt-2.5 ${
            isLight ? "border-black/[0.08]" : "border-white/12"
          }`}
        >
          <div className="flex flex-wrap items-center gap-1.5">
            <button
              type="button"
              onClick={onAddPick}
              className={`flex h-7 items-center gap-1 rounded-lg border px-2 text-xs transition-colors ${
                isLight
                  ? "border-black/[0.08] bg-white/65 text-[#1E293B] hover:bg-white"
                  : "border-white/12 bg-white/[0.06] text-white/85 hover:bg-white/[0.14]"
              }`}
            >
              <Plus className="size-3.5" />
              <span>拾取</span>
            </button>
            <AgModeSwitch
              proposal="acrylic"
              polarity={polarity}
              mode={agState.mode}
              onChange={(mode) => onAgStateChange({ mode })}
            />
            <AgModelMenu
              proposal="acrylic"
              polarity={polarity}
              state={agState}
              onChange={onAgStateChange}
            />
          </div>

          <div className="flex shrink-0 items-center gap-1">
            {onSwitchOrientation && (
              <button
                type="button"
                onClick={onSwitchOrientation}
                className={`flex h-7 shrink-0 items-center gap-1 rounded-lg px-2 text-xs whitespace-nowrap transition-colors ${
                  isLight
                    ? "text-[#334155] hover:bg-black/[0.06]"
                    : "text-white/75 hover:bg-white/[0.10] hover:text-white"
                }`}
              >
                <PanelRightOpen className="size-3.5" />
                <span>竖版</span>
              </button>
            )}
            <button
              type="button"
              onClick={onTogglePin}
              className={`flex size-7 shrink-0 items-center justify-center rounded-lg transition-colors ${
                pinned
                  ? isLight
                    ? "bg-white/85 text-[#2563EB] shadow-xs"
                    : "bg-white/16 text-white"
                  : isLight
                    ? "text-[#475569] hover:bg-black/[0.06]"
                    : "text-white/60 hover:bg-white/[0.10] hover:text-white"
              }`}
            >
              <Pin className="size-3.5" />
            </button>
          </div>
        </div>
      </ComposerPrimitive.Root>
    </div>
  );
};

/* E. 双层悬浮舱 — Split Floating Island (Light Island / Dark Island) */
const IslandHorizontal: FC<ProposalComponentProps> = ({
  polarity,
  agState,
  picks,
  pinned,
  onAgStateChange,
  onAddPick,
  onRemovePick,
  onClearPicks,
  onTogglePin,
  onSwitchOrientation,
}) => {
  const [focused, setFocused] = useState(false);
  const isLight = polarity === "light";

  return (
    <div className="flex w-full flex-col items-center gap-2.5">
      {/* Main pure input capsule */}
      <ComposerPrimitive.Root
        onFocus={() => setFocused(true)}
        onBlur={() => setFocused(false)}
        className={`flex w-full flex-col gap-2 rounded-[26px] border px-4 py-3 backdrop-blur-xl transition-colors ${
          isLight
            ? focused
              ? "border-[#2563EB]/45 bg-white text-[#0F172A] shadow-[0_22px_50px_-14px_rgba(15,23,42,0.18)]"
              : "border-black/[0.08] bg-white/95 text-[#0F172A] shadow-[0_20px_46px_-14px_rgba(15,23,42,0.14)]"
            : focused
              ? "border-[#7AA2F7]/55 bg-[#141824]/95 text-[#F1F5F9] shadow-[0_24px_56px_-12px_rgba(0,0,0,0.75)]"
              : "border-white/12 bg-[#141824]/95 text-[#F1F5F9] shadow-[0_24px_56px_-12px_rgba(0,0,0,0.75)]"
        }`}
      >
        <PickPillStrip
          items={picks}
          polarity={polarity}
          maxVisible={5}
          onRemove={onRemovePick}
          onClearAll={onClearPicks}
        />

        <div className="flex items-end gap-3">
          <AntigravityMark
            className="mb-1.5 size-4 shrink-0"
            color={isLight ? "#2563EB" : "#7AA2F7"}
          />
          <ComposerPrimitive.Input
            rows={1}
            placeholder="直接输入，控制条悬浮在下方独立浮岛…"
            className={`max-h-32 min-h-[28px] flex-1 resize-none bg-transparent py-0.5 text-[14.5px] leading-6 outline-none ${
              isLight
                ? "text-[#0F172A] placeholder:text-[#64748B]"
                : "text-white placeholder:text-[#78849E]"
            }`}
          />
          <div className="flex shrink-0 items-center">
            <AuiIf condition={(s) => s.thread.isRunning}>
              <ComposerPrimitive.Cancel
                className={`flex size-8 items-center justify-center rounded-full ${
                  isLight
                    ? "bg-[#2563EB] text-white"
                    : "bg-[#7AA2F7] text-[#0D111C]"
                }`}
              >
                <Square className="size-3 fill-current" />
              </ComposerPrimitive.Cancel>
            </AuiIf>
            <AuiIf condition={(s) => !s.thread.isRunning}>
              <ComposerPrimitive.Send
                className={`flex size-8 items-center justify-center rounded-full transition-all disabled:opacity-30 ${
                  isLight
                    ? "bg-[#2563EB] text-white hover:bg-[#1D4ED8]"
                    : "bg-[#7AA2F7] text-[#0D111C] hover:bg-[#93B4FA]"
                }`}
              >
                <ArrowUp className="size-4" />
              </ComposerPrimitive.Send>
            </AuiIf>
          </div>
        </div>
      </ComposerPrimitive.Root>

      {/* Detached companion control island */}
      <div
        className={`flex max-w-full flex-wrap items-center justify-center gap-1.5 rounded-full border px-3 py-1.5 text-xs backdrop-blur-xl ${
          isLight
            ? "border-black/[0.08] bg-white/88 text-[#334155] shadow-[0_10px_28px_rgba(15,23,42,0.10)]"
            : "border-white/12 bg-[#111520]/90 text-[#C8D1E3] shadow-[0_12px_30px_rgba(0,0,0,0.55)]"
        }`}
      >
        <GripHorizontal
          className={`size-3.5 ${isLight ? "text-[#94A3B8]" : "text-[#5D6982]"}`}
        />
        <button
          type="button"
          onClick={onAddPick}
          className={`flex h-7 items-center gap-1 rounded-full px-2 text-xs transition-colors ${
            isLight
              ? "text-[#334155] hover:bg-black/[0.05] hover:text-[#0F172A]"
              : "text-[#C8D1E3] hover:bg-white/[0.09] hover:text-white"
          }`}
        >
          <Crosshair
            className="size-3.5"
            style={{ color: isLight ? "#2563EB" : "#7AA2F7" }}
          />
          <span>拾取</span>
        </button>
        <span
          className={`h-3.5 w-px ${isLight ? "bg-black/10" : "bg-white/10"}`}
        />
        <AgModeSwitch
          proposal="island"
          polarity={polarity}
          mode={agState.mode}
          onChange={(mode) => onAgStateChange({ mode })}
        />
        <AgModelMenu
          proposal="island"
          polarity={polarity}
          state={agState}
          onChange={onAgStateChange}
        />
        <span
          className={`h-3.5 w-px ${isLight ? "bg-black/10" : "bg-white/10"}`}
        />
        {onSwitchOrientation && (
          <button
            type="button"
            onClick={onSwitchOrientation}
            className={`flex h-7 shrink-0 items-center gap-1 rounded-full px-2 text-xs whitespace-nowrap transition-colors ${
              isLight
                ? "text-[#334155] hover:bg-black/[0.05]"
                : "text-[#C8D1E3] hover:bg-white/[0.09] hover:text-white"
            }`}
          >
            <PanelRightOpen className="size-3.5" />
            <span>竖版</span>
          </button>
        )}
        <button
          type="button"
          onClick={onTogglePin}
          className={`flex size-7 shrink-0 items-center justify-center rounded-full transition-colors ${
            pinned
              ? isLight
                ? "bg-[#DBEAFE] text-[#2563EB]"
                : "bg-[#7AA2F7]/20 text-[#7AA2F7]"
              : isLight
                ? "text-[#64748B] hover:bg-black/[0.05]"
                : "text-[#8A96B0] hover:bg-white/[0.09] hover:text-white"
          }`}
        >
          <Pin className="size-3.5" />
        </button>
      </div>
    </div>
  );
};

/* ============================================================================
   VERTICAL SIDE DOCKS — A / B / E (Each with Light & Dark polarity)
   ============================================================================ */

const VerticalUserMsg: FC<{
  proposal: ProposalId;
  polarity: ThemePolarity;
}> = ({ proposal, polarity }) => {
  const isLight = polarity === "light";
  const attachments = useAuiState(
    (s) =>
      ((s.message.metadata?.custom as { attachments?: PickAttachment[] } | undefined)
        ?.attachments ?? []) as PickAttachment[],
  );

  const bubbleCls =
    proposal === "daylight"
      ? isLight
        ? "rounded-2xl bg-[#E8F0FE] text-[#174EA6]"
        : "rounded-2xl bg-[#293347] text-[#E6EEFF]"
      : proposal === "acrylic"
        ? isLight
          ? "rounded-2xl border border-white/75 bg-white/75 text-[#0F172A] backdrop-blur-md"
          : "rounded-2xl border border-white/14 bg-white/[0.11] text-white backdrop-blur-md"
        : isLight
          ? "rounded-2xl bg-[#E9EFFB] text-[#1E3A8A]"
          : "rounded-2xl bg-[#20273A] text-[#EEF2FA]";

  return (
    <MessagePrimitive.Root className="flex w-full flex-col items-end gap-1.5">
      {attachments.length > 0 && (
        <div className="flex max-w-[94%] justify-end">
          <PickPillStrip
            items={attachments}
            polarity={polarity}
            maxVisible={4}
            readonly
          />
        </div>
      )}
      <div className={`max-w-[88%] px-3.5 py-2.5 text-[13.5px] leading-relaxed ${bubbleCls}`}>
        <MessagePrimitive.Parts>
          {({ part }) =>
            part.type === "text" ? (
              isLight ? (
                <LightMarkdown />
              ) : (
                <DarkMarkdown />
              )
            ) : null
          }
        </MessagePrimitive.Parts>
      </div>
    </MessagePrimitive.Root>
  );
};

const VerticalAssistantMsg: FC<{
  proposal: ProposalId;
  polarity: ThemePolarity;
}> = ({ proposal, polarity }) => {
  const isLight = polarity === "light";
  const iconColor =
    proposal === "daylight"
      ? isLight
        ? "#1A73E8"
        : "#7AA2F7"
      : isLight
        ? "#2563EB"
        : "#93C5FD";

  return (
    <MessagePrimitive.Root className="group/msg flex w-full items-start gap-2.5">
      <div
        className={`mt-0.5 flex size-6 shrink-0 items-center justify-center rounded-lg border ${
          isLight
            ? "border-black/10 bg-white/70"
            : "border-white/12 bg-white/[0.06]"
        }`}
      >
        <AntigravityMark className="size-3.5" color={iconColor} />
      </div>
      <div
        className={`min-w-0 flex-1 text-[13.5px] leading-[1.65] ${
          isLight ? "text-[#1E293B]" : "text-[#E6EBF5]"
        }`}
      >
        <MessagePrimitive.Parts>
          {({ part }) =>
            part.type === "text" ? (
              isLight ? (
                <LightMarkdown />
              ) : (
                <DarkMarkdown />
              )
            ) : null
          }
        </MessagePrimitive.Parts>
        <ActionBarPrimitive.Root className="mt-1 flex items-center gap-1 opacity-0 transition-opacity group-hover/msg:opacity-100">
          <ActionBarPrimitive.Copy
            aria-label="复制"
            className={`flex size-6 items-center justify-center rounded-md transition-colors ${
              isLight
                ? "text-[#64748B] hover:bg-black/[0.06] hover:text-[#0F172A]"
                : "text-[#8E96A5] hover:bg-white/[0.09] hover:text-white"
            }`}
          >
            <AuiIf condition={(s) => s.message.isCopied}>
              <Check className="size-3.5 text-emerald-500" />
            </AuiIf>
            <AuiIf condition={(s) => !s.message.isCopied}>
              <Copy className="size-3.5" />
            </AuiIf>
          </ActionBarPrimitive.Copy>
        </ActionBarPrimitive.Root>
      </div>
    </MessagePrimitive.Root>
  );
};

export const AntigravityVerticalDock: FC<ProposalComponentProps> = ({
  proposal,
  polarity,
  agState,
  picks,
  pinned,
  onAgStateChange,
  onAddPick,
  onRemovePick,
  onClearPicks,
  onTogglePin,
  onSwitchOrientation,
  onClearThread,
  verticalHeightClass = "h-[540px]",
}) => {
  const isLight = polarity === "light";

  const shellCls =
    proposal === "daylight"
      ? isLight
        ? "rounded-[24px] border border-[#E2E8F0] bg-white text-[#1F1F1F] shadow-[0_22px_54px_-14px_rgba(15,23,42,0.16)]"
        : "rounded-[24px] border border-white/[0.09] bg-[#1E2026] text-[#EEF1F6] shadow-[0_24px_56px_-14px_rgba(0,0,0,0.72)]"
      : proposal === "acrylic"
        ? isLight
          ? "rounded-[24px] border border-white/75 bg-white/64 text-[#0F172A] shadow-[0_22px_54px_-12px_rgba(15,23,42,0.22),inset_0_1px_0_rgba(255,255,255,0.92)] backdrop-blur-2xl"
          : "rounded-[24px] border border-white/18 bg-[rgba(19,23,34,0.66)] text-[#F1F5F9] shadow-[0_26px_64px_-12px_rgba(0,0,0,0.68),inset_0_1px_0_rgba(255,255,255,0.22)] backdrop-blur-2xl"
        : isLight
          ? "rounded-[26px] border border-black/[0.08] bg-[#F5F7FB] text-[#0F172A] shadow-[0_22px_54px_-14px_rgba(15,23,42,0.16)]"
          : "rounded-[26px] border border-white/12 bg-[#10131D] text-[#F1F5F9] shadow-[0_26px_64px_-14px_rgba(0,0,0,0.8)]";

  const headerCls =
    proposal === "daylight"
      ? isLight
        ? "rounded-t-[24px] border-b border-[#EDF1F7] bg-[#F8FAFD]"
        : "rounded-t-[24px] border-b border-white/[0.07] bg-[#191B20]"
      : proposal === "acrylic"
        ? isLight
          ? "rounded-t-[24px] border-b border-black/[0.07] bg-white/35"
          : "rounded-t-[24px] border-b border-white/10 bg-white/[0.03]"
        : isLight
          ? "rounded-t-[26px] border-b border-black/[0.06] bg-transparent"
          : "rounded-t-[26px] border-b border-white/[0.06] bg-transparent";

  const composerCls =
    proposal === "daylight"
      ? isLight
        ? "rounded-[20px] border border-[#E2E8F0] bg-[#F3F6FC] px-3 pt-2.5 pb-2"
        : "rounded-[20px] border border-white/[0.08] bg-[#262932] px-3 pt-2.5 pb-2"
      : proposal === "acrylic"
        ? isLight
          ? "rounded-[20px] border border-white/80 bg-white/70 px-3 pt-2.5 pb-2 backdrop-blur-lg"
          : "rounded-[20px] border border-white/15 bg-white/[0.07] px-3 pt-2.5 pb-2 backdrop-blur-lg"
        : isLight
          ? "rounded-[22px] border border-black/[0.08] bg-white px-3.5 pt-2.5 pb-2 shadow-[0_12px_30px_rgba(15,23,42,0.10)]"
          : "rounded-[22px] border border-white/14 bg-[#191E2D]/95 px-3.5 pt-2.5 pb-2 shadow-[0_14px_34px_rgba(0,0,0,0.65)] backdrop-blur-xl";

  const sendBtnCls =
    proposal === "daylight"
      ? isLight
        ? "rounded-full bg-[#1A73E8] text-white hover:bg-[#1557B0]"
        : "rounded-full bg-[#4F8CFF] text-white hover:bg-[#3B7DF8]"
      : proposal === "acrylic"
        ? "rounded-xl bg-gradient-to-b from-[#3B82F6] to-[#2563EB] text-white hover:brightness-110"
        : isLight
          ? "rounded-full bg-[#2563EB] text-white hover:bg-[#1D4ED8]"
          : "rounded-full bg-[#7AA2F7] text-[#0D111C] hover:bg-[#93B4FA]";

  const iconColor =
    proposal === "daylight"
      ? isLight
        ? "#1A73E8"
        : "#7AA2F7"
      : isLight
        ? "#2563EB"
        : "#93C5FD";

  return (
    <div className={`relative flex w-full flex-col ${verticalHeightClass} ${shellCls}`}>
      <div className={`flex h-10 shrink-0 items-center justify-between gap-2 px-3 ${headerCls}`}>
        <div className="flex min-w-0 items-center gap-2">
          <AntigravityMark className="size-3.5 shrink-0" color={iconColor} />
          <span className="truncate text-xs font-semibold">Antigravity</span>
        </div>

        <div className="flex shrink-0 items-center gap-0.5">
          {onClearThread && (
            <button
              type="button"
              onClick={onClearThread}
              title="新建对话"
              className={`flex size-6 shrink-0 items-center justify-center rounded-md transition-colors ${
                isLight
                  ? "text-[#64748B] hover:bg-black/[0.06] hover:text-[#0F172A]"
                  : "text-[#8B93A1] hover:bg-white/[0.09] hover:text-white"
              }`}
            >
              <RotateCcw className="size-3.5" />
            </button>
          )}
          {onSwitchOrientation && (
            <button
              type="button"
              onClick={onSwitchOrientation}
              className={`flex h-6 shrink-0 items-center gap-1 rounded-md px-2 text-[11px] whitespace-nowrap transition-colors ${
                isLight
                  ? "text-[#5F6368] hover:bg-black/[0.06] hover:text-[#111827]"
                  : "text-[#9CA3B2] hover:bg-white/[0.09] hover:text-white"
              }`}
            >
              <PanelBottomClose className="size-3.5" />
              <span>横版</span>
            </button>
          )}
          <button
            type="button"
            onClick={onTogglePin}
            className={`flex size-6 shrink-0 items-center justify-center rounded-md transition-colors ${
              pinned
                ? isLight
                  ? "bg-black/[0.08] text-[#111827]"
                  : "bg-white/[0.14] text-white"
                : isLight
                  ? "text-[#64748B] hover:bg-black/[0.06]"
                  : "text-[#8B93A1] hover:bg-white/[0.09]"
            }`}
          >
            <Pin className="size-3.5" />
          </button>
        </div>
      </div>

      <ThreadPrimitive.Root className="relative flex min-h-0 flex-1 flex-col">
        <ThreadPrimitive.Viewport
          className={`relative flex flex-1 flex-col overflow-y-auto px-3.5 pt-4 pb-3 ${
            isLight ? "atp-scroll-light" : "atp-scroll-dark"
          }`}
        >
          <AuiIf condition={(s) => s.thread.isEmpty}>
            <div className="my-auto flex flex-col items-center gap-2 text-center">
              <AntigravityMark className="size-6" color={iconColor} />
              <p className="text-sm font-medium">Antigravity 已就绪</p>
              <p
                className={`max-w-[230px] text-xs ${
                  isLight ? "text-[#64748B]" : "text-[#8D95A5]"
                }`}
              >
                按住 Ctrl 拾取屏幕元素，或直接在此输入。
              </p>
            </div>
          </AuiIf>

          <AuiIf condition={(s) => !s.thread.isEmpty}>
            <div className="flex flex-col gap-4 pb-3">
              <ThreadPrimitive.Messages>
                {({ message }) =>
                  message.role === "user" ? (
                    <VerticalUserMsg proposal={proposal} polarity={polarity} />
                  ) : (
                    <VerticalAssistantMsg proposal={proposal} polarity={polarity} />
                  )
                }
              </ThreadPrimitive.Messages>
            </div>
          </AuiIf>
        </ThreadPrimitive.Viewport>

        <div className="relative shrink-0 px-3 pt-1 pb-3">
          <ThreadPrimitive.ScrollToBottom
            aria-label="回到底部"
            className={`absolute -top-9 left-1/2 z-20 flex size-7 -translate-x-1/2 items-center justify-center rounded-full border shadow-md transition-opacity disabled:pointer-events-none disabled:opacity-0 ${
              isLight
                ? "border-[#CBD5E1] bg-white text-[#334155]"
                : "border-white/15 bg-[#1C212E] text-white"
            }`}
          >
            <ArrowDown className="size-3.5" />
          </ThreadPrimitive.ScrollToBottom>

          <ComposerPrimitive.Root className={`flex w-full flex-col gap-2 ${composerCls}`}>
            <PickPillStrip
              items={picks}
              polarity={polarity}
              maxVisible={4}
              onRemove={onRemovePick}
              onClearAll={onClearPicks}
            />

            <ComposerPrimitive.Input
              rows={1}
              placeholder="继续对话，或按住 Ctrl 拾取…"
              className={`max-h-24 min-h-[24px] w-full resize-none bg-transparent text-[13.5px] leading-6 outline-none ${
                isLight
                  ? "text-[#18181B] placeholder:text-[#64748B]"
                  : "text-[#F3F4F6] placeholder:text-[#768094]"
              }`}
            />

            <div className="flex items-center justify-between gap-1.5">
              <div className="flex min-w-0 flex-wrap items-center gap-1">
                <button
                  type="button"
                  onClick={onAddPick}
                  title="模拟拾取"
                  className={`flex size-7 shrink-0 items-center justify-center rounded-lg transition-colors ${
                    isLight
                      ? "text-[#475569] hover:bg-black/[0.06]"
                      : "text-[#9CA3B2] hover:bg-white/[0.09] hover:text-white"
                  }`}
                >
                  <Crosshair className="size-3.5" />
                </button>
                <AgModeSwitch
                  proposal={proposal}
                  polarity={polarity}
                  mode={agState.mode}
                  onChange={(mode) => onAgStateChange({ mode })}
                />
                <AgModelMenu
                  proposal={proposal}
                  polarity={polarity}
                  state={agState}
                  onChange={onAgStateChange}
                  align="right"
                />
              </div>

              <div className="flex shrink-0 items-center">
                <AuiIf condition={(s) => s.thread.isRunning}>
                  <ComposerPrimitive.Cancel
                    className={`flex size-7 items-center justify-center transition-colors ${sendBtnCls}`}
                  >
                    <Square className="size-2.5 fill-current" />
                  </ComposerPrimitive.Cancel>
                </AuiIf>
                <AuiIf condition={(s) => !s.thread.isRunning}>
                  <ComposerPrimitive.Send
                    className={`flex size-7 items-center justify-center transition-all disabled:opacity-35 ${sendBtnCls}`}
                  >
                    <ArrowUp className="size-3.5" />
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
