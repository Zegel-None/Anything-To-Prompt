import { useEffect, useRef, useState, type FC } from "react";
import {
  Brain,
  Check,
  ChevronDown,
  Folder,
  Gauge,
  Shield,
  Sparkles,
  Zap,
} from "lucide-react";
import {
  CODEX_EFFORTS,
  CODEX_PERMISSIONS,
  DSH_WORKSPACES,
  HARNESSES,
  type HarnessControlState,
  type HarnessId,
} from "../harnesses";

interface HarnessControlsProps {
  harnessId: HarnessId;
  state: HarnessControlState;
  onChange: (patch: Partial<HarnessControlState>) => void;
  compact?: boolean;
}

type OpenMenu = "model" | "effort" | "permission" | "workspace" | "agMode" | null;

export const HarnessControls: FC<HarnessControlsProps> = ({
  harnessId,
  state,
  onChange,
  compact = false,
}) => {
  const [openMenu, setOpenMenu] = useState<OpenMenu>(null);
  const rootRef = useRef<HTMLDivElement>(null);
  const cfg = HARNESSES[harnessId];
  const activeModel =
    cfg.models.find((m) => m.id === state.model) ?? cfg.models[0];

  useEffect(() => {
    if (!openMenu) return;
    const onPointerDown = (e: MouseEvent) => {
      if (rootRef.current && !rootRef.current.contains(e.target as Node)) {
        setOpenMenu(null);
      }
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") setOpenMenu(null);
    };
    window.addEventListener("mousedown", onPointerDown);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("mousedown", onPointerDown);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [openMenu]);

  const toggleMenu = (m: OpenMenu) =>
    setOpenMenu((prev) => (prev === m ? null : m));

  const popoverSurface =
    harnessId === "claude"
      ? "border-[#4A463F] bg-[#242320]"
      : "border-white/12 bg-[#1B1D23]";

  const pillBtn =
    "flex h-7 items-center gap-1.5 rounded-lg px-2 text-xs text-[#C6CBD4] transition-colors hover:bg-white/[0.07] hover:text-white";

  // 1. DSH controls: Model + DeepThink toggle + Workspace
  if (harnessId === "dsh") {
    return (
      <div ref={rootRef} className="relative flex flex-wrap items-center gap-1">
        <div className="relative">
          <button
            type="button"
            onClick={() => toggleMenu("model")}
            className={pillBtn}
          >
            <span className="font-medium text-[#ECEEF2]">{activeModel.label}</span>
            <ChevronDown className="size-3.5 opacity-60" />
          </button>
          {openMenu === "model" && (
            <div
              className={`animate-popover absolute bottom-9 left-0 z-40 w-56 rounded-xl border p-1.5 shadow-2xl ${popoverSurface}`}
            >
              {cfg.models.map((m) => (
                <button
                  key={m.id}
                  type="button"
                  onClick={() => {
                    onChange({ model: m.id });
                    setOpenMenu(null);
                  }}
                  className="flex w-full items-start gap-2 rounded-lg px-2.5 py-2 text-left transition-colors hover:bg-white/[0.07]"
                >
                  <span className="mt-0.5 flex size-4 shrink-0 items-center justify-center text-[#4D6BFE]">
                    {m.id === state.model ? <Check className="size-3.5" /> : null}
                  </span>
                  <span className="flex flex-col">
                    <span className="text-xs font-medium text-[#F2F4F8]">{m.label}</span>
                    <span className="text-[11px] text-[#8E95A3]">{m.note}</span>
                  </span>
                </button>
              ))}
            </div>
          )}
        </div>

        <button
          type="button"
          onClick={() => onChange({ deepThink: !state.deepThink })}
          className={`flex h-7 items-center gap-1.5 rounded-lg border px-2 text-xs transition-colors ${
            state.deepThink
              ? "border-[#4D6BFE]/45 bg-[#4D6BFE]/14 text-[#93A8FF]"
              : "border-transparent text-[#969CA8] hover:bg-white/[0.06] hover:text-[#ECEEF2]"
          }`}
        >
          <Brain className="size-3.5" />
          <span>深度思考</span>
        </button>

        {!compact && (
          <div className="relative">
            <button
              type="button"
              onClick={() => toggleMenu("workspace")}
              className={pillBtn}
            >
              <Folder className="size-3.5 opacity-70" />
              <span className="max-w-[92px] truncate">{state.workspace}</span>
              <ChevronDown className="size-3 opacity-50" />
            </button>
            {openMenu === "workspace" && (
              <div
                className={`animate-popover absolute bottom-9 left-0 z-40 w-48 rounded-xl border p-1.5 shadow-2xl ${popoverSurface}`}
              >
                {DSH_WORKSPACES.map((ws) => (
                  <button
                    key={ws}
                    type="button"
                    onClick={() => {
                      onChange({ workspace: ws });
                      setOpenMenu(null);
                    }}
                    className="flex w-full items-center justify-between rounded-lg px-2.5 py-1.5 text-xs text-[#ECEEF2] transition-colors hover:bg-white/[0.07]"
                  >
                    <span className="truncate">{ws}</span>
                    {ws === state.workspace && (
                      <Check className="size-3.5 text-[#4D6BFE]" />
                    )}
                  </button>
                ))}
              </div>
            )}
          </div>
        )}
      </div>
    );
  }

  // 2. Codex controls: Permission + Model & 6-stop Reasoning Effort selector
  if (harnessId === "codex") {
    const effort = CODEX_EFFORTS[state.codexEffort] ?? CODEX_EFFORTS[4];
    const perm =
      CODEX_PERMISSIONS.find((p) => p.id === state.codexPermission) ??
      CODEX_PERMISSIONS[2];

    return (
      <div ref={rootRef} className="relative flex flex-wrap items-center gap-1">
        {/* Permission selector */}
        <div className="relative">
          <button
            type="button"
            onClick={() => toggleMenu("permission")}
            className={`flex h-7 items-center gap-1.5 rounded-lg px-2 text-xs transition-colors hover:bg-white/[0.08] ${
              state.codexPermission === "full"
                ? "text-[#F59E0B]"
                : "text-[#B8BCC6]"
            }`}
          >
            <Shield className="size-3.5" />
            <span>{perm.label}</span>
          </button>
          {openMenu === "permission" && (
            <div className="animate-popover absolute bottom-9 left-0 z-40 w-56 rounded-xl border border-white/12 bg-[#1D1D1D] p-1.5 shadow-2xl">
              {CODEX_PERMISSIONS.map((p) => (
                <button
                  key={p.id}
                  type="button"
                  onClick={() => {
                    onChange({ codexPermission: p.id });
                    setOpenMenu(null);
                  }}
                  className="flex w-full items-start gap-2 rounded-lg px-2.5 py-2 text-left transition-colors hover:bg-white/[0.07]"
                >
                  <span className="mt-0.5 flex size-4 shrink-0 items-center justify-center text-white">
                    {p.id === state.codexPermission ? (
                      <Check className="size-3.5" />
                    ) : null}
                  </span>
                  <span className="flex flex-col">
                    <span className="text-xs font-medium text-[#F0F0F0]">
                      {p.label}
                    </span>
                    <span className="text-[11px] text-[#8E9199]">{p.desc}</span>
                  </span>
                </button>
              ))}
            </div>
          )}
        </div>

        {/* Codex combined Model + 6-stop Reasoning Effort popover */}
        <div className="relative">
          <button
            type="button"
            onClick={() => toggleMenu("effort")}
            className="flex h-7 items-center gap-1.5 rounded-lg px-2 text-xs text-[#E4E4E7] transition-colors hover:bg-white/[0.08]"
          >
            <Zap className="size-3.5 text-[#D4D4D8]" />
            <span className="font-medium">{activeModel.label}</span>
            <span className="rounded bg-white/[0.09] px-1.5 py-0.5 text-[11px] text-[#D4D4D8]">
              {effort.short}
            </span>
            <ChevronDown className="size-3 opacity-55" />
          </button>
          {openMenu === "effort" && (
            <div className="animate-popover absolute bottom-9 left-0 z-40 w-72 rounded-2xl border border-white/12 bg-[#1D1D1D] p-3 shadow-2xl">
              <div className="mb-2 flex flex-col gap-0.5">
                {cfg.models.map((m) => (
                  <button
                    key={m.id}
                    type="button"
                    onClick={() => onChange({ model: m.id })}
                    className={`flex items-center justify-between rounded-lg px-2.5 py-1.5 text-left text-xs transition-colors ${
                      m.id === state.model
                        ? "bg-white/[0.10] text-white"
                        : "text-[#B4B6BD] hover:bg-white/[0.05] hover:text-white"
                    }`}
                  >
                    <span>{m.label}</span>
                    {m.id === state.model && <Check className="size-3.5" />}
                  </button>
                ))}
              </div>

              <div className="border-t border-white/10 pt-2.5">
                <div className="mb-2 flex items-center justify-between text-xs">
                  <span className="flex items-center gap-1.5 text-[#A1A1AA]">
                    <Gauge className="size-3.5" />
                    推理强度
                  </span>
                  <span className="font-medium text-white">{effort.label}</span>
                </div>
                <div className="grid grid-cols-6 gap-1 rounded-lg bg-black/40 p-1">
                  {CODEX_EFFORTS.map((step) => (
                    <button
                      key={step.id}
                      type="button"
                      onClick={() => onChange({ codexEffort: step.id })}
                      className={`rounded-md py-1 text-[11px] transition-colors ${
                        state.codexEffort === step.id
                          ? "bg-white font-medium text-[#0D0D0D]"
                          : "text-[#9CA3AF] hover:bg-white/[0.08] hover:text-white"
                      }`}
                    >
                      {step.short}
                    </button>
                  ))}
                </div>
                <p className="mt-2 text-[11px] text-[#8E9199]">{effort.desc}</p>
              </div>
            </div>
          )}
        </div>
      </div>
    );
  }

  // 3. Claude controls: Serif model selector + Extended Thinking toggle
  if (harnessId === "claude") {
    return (
      <div ref={rootRef} className="relative flex flex-wrap items-center gap-1">
        <button
          type="button"
          onClick={() => onChange({ claudeThinking: !state.claudeThinking })}
          className={`flex h-7 items-center gap-1.5 rounded-lg border px-2 text-xs transition-colors ${
            state.claudeThinking
              ? "border-[#C96442]/50 bg-[#C96442]/15 text-[#E5987E]"
              : "border-transparent text-[#A3A098] hover:bg-white/[0.05] hover:text-[#EEE]"
          }`}
        >
          <Sparkles className="size-3.5" />
          <span>深度思考</span>
        </button>

        <div className="relative">
          <button
            type="button"
            onClick={() => toggleMenu("model")}
            className="flex h-7 items-center gap-1 rounded-lg px-2.5 text-sm text-[#EEE] transition-colors hover:bg-white/[0.06]"
          >
            <span className="font-claude-serif">{activeModel.label}</span>
            <ChevronDown className="size-3.5 opacity-60" />
          </button>
          {openMenu === "model" && (
            <div
              className={`animate-popover absolute bottom-9 left-0 z-40 w-60 rounded-xl border p-1.5 shadow-2xl ${popoverSurface}`}
            >
              {cfg.models.map((m) => (
                <button
                  key={m.id}
                  type="button"
                  onClick={() => {
                    onChange({ model: m.id });
                    setOpenMenu(null);
                  }}
                  className="flex w-full items-start gap-2.5 rounded-lg px-2.5 py-2 text-left transition-colors hover:bg-white/[0.06]"
                >
                  <span className="mt-0.5 flex size-4 shrink-0 items-center justify-center text-[#C96442]">
                    {m.id === state.model ? <Check className="size-3.5" /> : null}
                  </span>
                  <span className="flex flex-col">
                    <span className="font-claude-serif text-sm text-[#F2EFE8]">
                      {m.label}
                    </span>
                    <span className="text-[11px] text-[#A3A098]">{m.note}</span>
                  </span>
                </button>
              ))}
            </div>
          )}
        </div>
      </div>
    );
  }

  // 4. Antigravity controls: Planning / Fast mode + Model picker
  return (
    <div ref={rootRef} className="relative flex flex-wrap items-center gap-1">
      <div className="flex items-center rounded-lg border border-white/10 bg-black/25 p-0.5 text-xs">
        <button
          type="button"
          onClick={() => onChange({ agMode: "planning" })}
          className={`rounded-md px-2 py-0.5 transition-colors ${
            state.agMode === "planning"
              ? "bg-[#5B8DEF]/20 font-medium text-[#A9C5FA]"
              : "text-[#8E95A3] hover:text-[#ECEEF2]"
          }`}
        >
          Planning
        </button>
        <button
          type="button"
          onClick={() => onChange({ agMode: "fast" })}
          className={`rounded-md px-2 py-0.5 transition-colors ${
            state.agMode === "fast"
              ? "bg-white/12 font-medium text-white"
              : "text-[#8E95A3] hover:text-[#ECEEF2]"
          }`}
        >
          Fast
        </button>
      </div>

      <div className="relative">
        <button
          type="button"
          onClick={() => toggleMenu("model")}
          className={pillBtn}
        >
          <span className="font-medium text-[#ECEEF2]">{activeModel.label}</span>
          <ChevronDown className="size-3.5 opacity-60" />
        </button>
        {openMenu === "model" && (
          <div
            className={`animate-popover absolute bottom-9 left-0 z-40 w-56 rounded-xl border p-1.5 shadow-2xl ${popoverSurface}`}
          >
            {cfg.models.map((m) => (
              <button
                key={m.id}
                type="button"
                onClick={() => {
                  onChange({ model: m.id });
                  setOpenMenu(null);
                }}
                className="flex w-full items-start gap-2 rounded-lg px-2.5 py-2 text-left transition-colors hover:bg-white/[0.07]"
              >
                <span className="mt-0.5 flex size-4 shrink-0 items-center justify-center text-[#5B8DEF]">
                  {m.id === state.model ? <Check className="size-3.5" /> : null}
                </span>
                <span className="flex flex-col">
                  <span className="text-xs font-medium text-[#F2F4F8]">{m.label}</span>
                  <span className="text-[11px] text-[#8E95A3]">{m.note}</span>
                </span>
              </button>
            ))}
          </div>
        )}
      </div>
    </div>
  );
};
