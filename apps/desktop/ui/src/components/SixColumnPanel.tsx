import { useRef, useState, type FC } from "react";
import {
  Check,
  ChevronLeft,
  ChevronRight,
  ChevronUp,
  Monitor,
  Moon,
  Palette,
  ShieldAlert,
  Sun,
} from "lucide-react";
import {
  HARNESS_LIST,
  HARNESS_MATRIX,
  SCHEMES,
  makeDefaultSelection,
  resolveSelectionLabels,
  type CommandSelection,
  type CompanyHarnessId,
  type DockSide,
  type HarnessMatrixDef,
  type SchemeId,
  type ThemePolarity,
  type ThemePreference,
} from "../commandMatrix";
import type { DockEdge } from "../motionConfig";
import { getBrandTokens } from "../brandThemes";
import { CompanyLogo } from "./CompanyLogos";

interface SixColumnPanelProps {
  scheme: SchemeId;
  polarity: ThemePolarity;
  themePreference?: ThemePreference;
  selection: CommandSelection;
  catalogOverride?: Partial<Record<CompanyHarnessId, HarnessMatrixDef>>;
  onChange: (next: CommandSelection) => void;
  onSchemeChange?: (next: SchemeId) => void;
  onPolarityChange?: (next: ThemePolarity) => void;
  onThemePreferenceChange?: (next: ThemePreference) => void;
  dockEdge?: DockEdge;
  onDockEdgeChange?: (next: DockEdge) => void;
  onResetCenter?: () => void;
  onClose: () => void;
  /** "horizontal" = 7 parallel columns; "vertical" = 2-level compact header rail + aligned hover flyout */
  orientation?: "horizontal" | "vertical";
  /** Only used when orientation="vertical": indicates which screen edge the dock is snapped to */
  dockSide?: DockSide;
}

type SectionKey =
  | "harness"
  | "workspace"
  | "session"
  | "model"
  | "effort"
  | "permission"
  | "skin";

const SECTION_TITLES: Record<SectionKey, string> = {
  harness: "Harness",
  workspace: "工作区",
  session: "对话",
  model: "模型",
  effort: "模型等级",
  permission: "授权等级",
  skin: "皮肤",
};

const SECTION_ORDER: SectionKey[] = [
  "harness",
  "workspace",
  "session",
  "model",
  "effort",
  "permission",
  "skin",
];

export const SixColumnPanel: FC<SixColumnPanelProps> = ({
  scheme,
  polarity,
  themePreference,
  selection,
  catalogOverride,
  onChange,
  onSchemeChange,
  onPolarityChange,
  onThemePreferenceChange,
  dockEdge,
  onDockEdgeChange,
  onResetCenter,
  onClose,
  orientation = "horizontal",
  dockSide = "right",
}) => {
  const [hoveredSection, setHoveredSection] = useState<SectionKey | null>(null);
  const [hoveredRowTop, setHoveredRowTop] = useState<number>(42);
  const railRef = useRef<HTMLDivElement>(null);
  const isLight = polarity === "light";
  const activeThemePref: ThemePreference = themePreference ?? polarity;
  const { h, ws, sess, model, effort, perm } = resolveSelectionLabels(
    selection,
    catalogOverride,
  );
  const tokens = getBrandTokens(selection.harness, scheme, polarity);
  const activeSchemeMeta =
    SCHEMES.find((s) => s.id === scheme) ?? SCHEMES[0];

  const handleSelectThemePref = (pref: ThemePreference) => {
    if (onThemePreferenceChange) {
      onThemePreferenceChange(pref);
    } else if (onPolarityChange) {
      if (pref === "system") {
        const sysDark =
          typeof window !== "undefined" &&
          window.matchMedia?.("(prefers-color-scheme: dark)").matches;
        onPolarityChange(sysDark ? "dark" : "light");
      } else {
        onPolarityChange(pref);
      }
    }
  };

  const selectHarness = (id: CompanyHarnessId) => {
    onChange(makeDefaultSelection(id, catalogOverride));
  };

  const selectWorkspace = (wsId: string) => {
    const nextWs = h.workspaces.find((w) => w.id === wsId) ?? h.workspaces[0];
    onChange({
      ...selection,
      workspace: nextWs.id,
      session: nextWs.sessions[0].id,
    });
  };

  const selectModel = (modelId: string) => {
    const nextM = h.models.find((m) => m.id === modelId) ?? h.models[0];
    onChange({
      ...selection,
      model: nextM.id,
      effort: nextM.defaultEffort,
    });
  };

  const shellCls =
    scheme === "liquid"
      ? isLight
        ? "liquid-panel-light rounded-[20px] text-[#0F172A]"
        : "liquid-panel-dark rounded-[20px] text-[#F1F5F9]"
      : scheme === "linear"
        ? isLight
          ? "rounded-xl border border-[#CDD3DE] bg-[#FAFBFD] text-[#111827] shadow-[0_20px_48px_-12px_rgba(15,23,42,0.18)]"
          : "rounded-xl border border-[#2A2F3B] bg-[#0D0F14] text-[#F3F4F6] shadow-[0_24px_60px_rgba(0,0,0,0.85)]"
        : isLight
          ? "rounded-[20px] border border-[#DDE4F0] bg-white text-[#1F1F1F] shadow-[0_22px_54px_-14px_rgba(15,23,42,0.18)]"
          : "rounded-[20px] border border-white/10 bg-[#1D2027] text-[#EEF1F6] shadow-[0_26px_64px_-12px_rgba(0,0,0,0.78)]";

  const dividerCls =
    scheme === "liquid"
      ? isLight
        ? "border-black/[0.08]"
        : "border-white/14"
      : scheme === "linear"
        ? isLight
          ? "border-[#E2E6EE]"
          : "border-[#1D212B]"
        : isLight
          ? "border-black/[0.07]"
          : "border-white/[0.07]";

  const colHeaderCls = isLight
    ? "text-[11px] font-semibold text-[#556070]"
    : "text-[11px] font-semibold text-[#8E97A8]";

  const itemBase =
    scheme === "linear"
      ? "rounded-md px-2 py-1.5 text-left transition-colors"
      : "rounded-xl px-2 py-1.5 text-left transition-colors";

  const activeItemCls = "font-medium";

  const idleItemCls = isLight
    ? "text-[#334155] hover:bg-black/[0.05]"
    : "text-[#B8C0CF] hover:bg-white/[0.07] hover:text-white";

  const subTextCls = isLight ? "text-[#64748B]" : "text-[#838D9F]";

  const renderSectionList = (key: SectionKey) => {
    switch (key) {
      case "harness":
        return (
          <div className="flex flex-col gap-0.5">
            {HARNESS_LIST.map((hid) => {
              const item = HARNESS_MATRIX[hid];
              const active = hid === selection.harness;
              return (
                <button
                  key={hid}
                  type="button"
                  onClick={() => selectHarness(hid)}
                  style={active ? tokens.panelActiveRowStyle : undefined}
                  className={`flex w-full items-center justify-between gap-2 ${itemBase} ${
                    active ? activeItemCls : idleItemCls
                  }`}
                >
                  <span className="flex min-w-0 items-center gap-2">
                    <CompanyLogo
                      id={hid}
                      className={`size-3.5 shrink-0 ${
                        hid === "codex"
                          ? isLight
                            ? "text-[#111116]"
                            : "text-white"
                          : ""
                      }`}
                    />
                    <span className="truncate text-xs">{item.name}</span>
                  </span>
                  {active && (
                    <Check
                      className="size-3 shrink-0"
                      style={{ color: tokens.accentColor }}
                    />
                  )}
                </button>
              );
            })}
          </div>
        );

      case "workspace":
        return (
          <div className="flex flex-col gap-0.5">
            {h.workspaces.map((w) => {
              const active = w.id === ws.id;
              return (
                <button
                  key={w.id}
                  type="button"
                  onClick={() => selectWorkspace(w.id)}
                  style={active ? tokens.panelActiveRowStyle : undefined}
                  className={`flex w-full items-center justify-between gap-2 ${itemBase} ${
                    active ? activeItemCls : idleItemCls
                  }`}
                >
                  <span className="truncate text-xs">{w.label}</span>
                  <span className="flex shrink-0 items-center gap-1">
                    <span className={`text-[10px] ${subTextCls}`}>
                      {w.sessions.length}
                    </span>
                    {active && (
                      <Check
                        className="size-3 shrink-0"
                        style={{ color: tokens.accentColor }}
                      />
                    )}
                  </span>
                </button>
              );
            })}
          </div>
        );

      case "session":
        return (
          <div className="flex flex-col gap-0.5">
            {ws.sessions.map((s) => {
              const active = s.id === sess.id;
              return (
                <button
                  key={s.id}
                  type="button"
                  onClick={() => onChange({ ...selection, session: s.id })}
                  style={active ? tokens.panelActiveRowStyle : undefined}
                  className={`flex w-full items-center justify-between gap-2 ${itemBase} ${
                    active ? activeItemCls : idleItemCls
                  }`}
                >
                  <span className="truncate text-xs">{s.label}</span>
                  {s.time && (
                    <span className={`shrink-0 text-[10px] ${subTextCls}`}>
                      {s.time}
                    </span>
                  )}
                </button>
              );
            })}
          </div>
        );

      case "model":
        return (
          <div className="flex flex-col gap-0.5">
            {h.models.map((m) => {
              const active = m.id === model.id;
              return (
                <button
                  key={m.id}
                  type="button"
                  onClick={() => selectModel(m.id)}
                  style={active ? tokens.panelActiveRowStyle : undefined}
                  className={`flex w-full flex-col ${itemBase} ${
                    active ? activeItemCls : idleItemCls
                  }`}
                >
                  <span className="flex w-full items-center justify-between gap-1">
                    <span className="truncate text-xs">{m.label}</span>
                    {active && (
                      <Check
                        className="size-3 shrink-0"
                        style={{ color: tokens.accentColor }}
                      />
                    )}
                  </span>
                  <span className={`truncate text-[10px] ${subTextCls}`}>
                    {m.note}
                  </span>
                </button>
              );
            })}
          </div>
        );

      case "effort":
        return (
          <div className="flex flex-col gap-0.5">
            {model.efforts.map((ef) => {
              const active = ef.id === effort.id;
              return (
                <button
                  key={ef.id}
                  type="button"
                  onClick={() => onChange({ ...selection, effort: ef.id })}
                  style={active ? tokens.panelActiveRowStyle : undefined}
                  className={`flex w-full flex-col ${itemBase} ${
                    active ? activeItemCls : idleItemCls
                  }`}
                >
                  <span className="flex w-full items-center justify-between gap-1">
                    <span className="truncate text-xs">{ef.label}</span>
                    {active && (
                      <Check
                        className="size-3 shrink-0"
                        style={{ color: tokens.accentColor }}
                      />
                    )}
                  </span>
                  <span className={`truncate text-[10px] ${subTextCls}`}>
                    {ef.note}
                  </span>
                </button>
              );
            })}
          </div>
        );

      case "permission":
        return (
          <div className="flex flex-col gap-0.5">
            {h.permissions.map((p) => {
              const active = p.id === perm.id;
              return (
                <button
                  key={p.id}
                  type="button"
                  onClick={() => onChange({ ...selection, permission: p.id })}
                  style={active ? tokens.panelActiveRowStyle : undefined}
                  className={`flex w-full flex-col ${itemBase} ${
                    active ? activeItemCls : idleItemCls
                  }`}
                >
                  <span className="flex items-center gap-1 truncate text-xs">
                    {p.elevated && (
                      <ShieldAlert className="size-3 shrink-0 text-amber-500" />
                    )}
                    <span className="truncate">{p.label}</span>
                  </span>
                  <span className={`truncate text-[10px] ${subTextCls}`}>
                    {p.note}
                  </span>
                </button>
              );
            })}
          </div>
        );

      case "skin":
        return (
          <div className="flex flex-col gap-1">
            <div className="flex flex-col gap-0.5">
              {SCHEMES.map((s) => {
                const active = s.id === scheme;
                return (
                  <button
                    key={s.id}
                    type="button"
                    onClick={() => onSchemeChange?.(s.id)}
                    style={active ? tokens.panelActiveRowStyle : undefined}
                    className={`flex w-full flex-col ${itemBase} ${
                      active ? activeItemCls : idleItemCls
                    }`}
                  >
                    <span className="flex w-full items-center justify-between gap-1">
                      <span className="truncate text-xs">
                        {s.code.replace("方案 ", "")} · {s.name}
                      </span>
                      {active && (
                        <Check
                          className="size-3 shrink-0"
                          style={{ color: tokens.accentColor }}
                        />
                      )}
                    </span>
                    <span className={`truncate text-[10px] ${subTextCls}`}>
                      {s.id === "daylight"
                        ? "温润瓷感表面"
                        : s.id === "liquid"
                          ? "64px 厚磨砂折射"
                          : "Linear 锐利工程"}
                    </span>
                  </button>
                );
              })}
            </div>

            {(onThemePreferenceChange || onPolarityChange) && (
              <div
                className={`mt-1 flex items-center gap-1 border-t pt-1.5 ${dividerCls}`}
              >
                {(
                  [
                    { id: "light", label: "浅色", icon: Sun, iconCls: "text-amber-400" },
                    { id: "dark", label: "深色", icon: Moon, iconCls: "text-sky-400" },
                    { id: "system", label: "跟随系统", icon: Monitor, iconCls: "text-emerald-400" },
                  ] as const
                ).map((opt) => {
                  const Icon = opt.icon;
                  const active = activeThemePref === opt.id;
                  return (
                    <button
                      key={opt.id}
                      type="button"
                      onClick={() => handleSelectThemePref(opt.id)}
                      style={active ? tokens.panelActiveChipStyle : undefined}
                      className={`flex h-6 flex-1 items-center justify-center gap-0.5 rounded-lg border px-1 text-[10px] whitespace-nowrap transition-colors ${
                        active
                          ? "font-medium"
                          : isLight
                            ? "border-black/[0.08] text-[#475569] hover:bg-black/[0.05]"
                            : "border-white/[0.10] text-[#94A3B8] hover:bg-white/[0.08]"
                      }`}
                    >
                      <Icon className={`size-2.5 shrink-0 ${opt.iconCls}`} />
                      <span>{opt.label}</span>
                    </button>
                  );
                })}
              </div>
            )}
            {onDockEdgeChange && (
              <div
                className={`mt-1.5 flex flex-col gap-1 border-t pt-1.5 ${dividerCls}`}
              >
                <div className="flex items-center justify-between px-0.5 text-[10px]">
                  <span className={subTextCls}>停靠位置</span>
                  {onResetCenter && (
                    <button
                      type="button"
                      onClick={onResetCenter}
                      style={{ color: tokens.accentColor }}
                      className="font-medium hover:underline"
                    >
                      回正中
                    </button>
                  )}
                </div>
                <div className="flex items-center gap-1">
                  {(orientation === "vertical"
                    ? ([
                        { id: "floating", label: "悬浮" },
                        { id: "top", label: "顶" },
                        { id: "bottom", label: "底" },
                        { id: "left", label: "左" },
                        { id: "right", label: "右" },
                      ] as const)
                    : ([
                        { id: "floating", label: "悬浮" },
                        { id: "top", label: "贴顶" },
                        { id: "bottom", label: "贴底" },
                      ] as const)
                  ).map((ed) => {
                    const active = dockEdge === ed.id;
                    return (
                      <button
                        key={ed.id}
                        type="button"
                        onClick={() => onDockEdgeChange(ed.id)}
                        style={active ? tokens.panelActiveChipStyle : undefined}
                        className={`flex h-6 flex-1 items-center justify-center rounded-lg border px-1 text-[10px] whitespace-nowrap transition-colors ${
                          active
                            ? "font-medium"
                            : isLight
                              ? "border-black/[0.08] text-[#475569] hover:bg-black/[0.05]"
                              : "border-white/[0.10] text-[#94A3B8] hover:bg-white/[0.08]"
                        }`}
                      >
                        {ed.label}
                      </button>
                    );
                  })}
                </div>
              </div>
            )}
          </div>
        );
    }
  };

  /* ===== VERTICAL ORIENTATION: 2-Level Compact Header Rail + On-Hover Flyout Sub-Panel ===== */
  if (orientation === "vertical") {
    const summaryMap: Record<SectionKey, string> = {
      harness: h.name,
      workspace: ws.label,
      session: sess.label,
      model: model.label,
      effort: effort.label,
      permission: perm.label,
      skin: `${activeSchemeMeta.name}`,
    };

    const countMap: Partial<Record<SectionKey, number>> = {
      workspace: h.workspaces.length,
      session: ws.sessions.length,
    };

    const flyoutPosCls =
      dockSide === "right" ? "right-full mr-2" : "left-full ml-2";
    const bridgePosCls =
      dockSide === "right" ? "-right-2.5 w-3" : "-left-2.5 w-3";

    // Align Level-2's FIRST option row horizontally with the hovered Level-1 header row (shortest cursor path!)
    // Level-2 has 2.5px accent strip + 6px top padding = 8.5px above Option #1, so top = hoveredRowTop - 8px puts Option #1 dead-level.
    const estHeightMap: Record<SectionKey, number> = {
      harness: 168,
      workspace: 145,
      session: 248,
      model: 176,
      effort: 196,
      permission: 158,
      skin: onDockEdgeChange ? 248 : 196,
    };
    const estH = hoveredSection ? estHeightMap[hoveredSection] : 180;
    const rawAlignedTop = Math.max(0, hoveredRowTop - 8);
    let alignedTop = rawAlignedTop;
    if (railRef.current && typeof window !== "undefined") {
      const railTop = railRef.current.getBoundingClientRect().top;
      const overflowBottom = railTop + rawAlignedTop + estH - (window.innerHeight - 12);
      if (overflowBottom > 0) {
        alignedTop = Math.max(0, rawAlignedTop - overflowBottom);
      }
    }

    const activateHeader = (
      key: SectionKey,
      btnEl: HTMLButtonElement | null,
    ) => {
      if (btnEl && railRef.current) {
        const railRect = railRef.current.getBoundingClientRect();
        const btnRect = btnEl.getBoundingClientRect();
        setHoveredRowTop(Math.round(btnRect.top - railRect.top));
      }
      setHoveredSection(key);
    };

    return (
      <div
        ref={railRef}
        data-harness={selection.harness}
        onMouseLeave={() => setHoveredSection(null)}
        className="relative flex items-end"
      >
        {/* Level 2: Hover-triggered Single-Section Flyout Box — First item horizontally aligned with hovered header! */}
        {hoveredSection && (
          <div
            data-atp-hit="popup"
            data-flyout-section={hoveredSection}
            style={{
              ...(scheme === "liquid" ? {} : tokens.shellStyle),
              top: `${alignedTop}px`,
            }}
            className={`animate-panel absolute z-50 flex max-h-[340px] w-[252px] flex-col overflow-hidden ${flyoutPosCls} ${shellCls}`}
            role="menu"
            aria-label={`${SECTION_TITLES[hoveredSection]} 二级选项面板`}
          >
            {/* Invisible hover bridge so horizontal cursor travel into Option #1 never closes flyout */}
            <div
              aria-hidden="true"
              className={`absolute top-0 bottom-0 ${bridgePosCls}`}
            />
            <div
              className="h-[2.5px] w-full shrink-0"
              style={tokens.topStripStyle}
            />
            {/* Option #1 begins immediately at the top so it sits on the exact same row as the hovered header */}
            <div
              className={`flex-1 overflow-y-auto p-1.5 ${
                isLight ? "atp-scroll-light" : "atp-scroll-dark"
              }`}
            >
              {renderSectionList(hoveredSection)}
            </div>
            <div
              className={`flex h-6 shrink-0 items-center justify-between border-t px-2.5 text-[10px] ${dividerCls} ${subTextCls}`}
            >
              <span className="flex items-center gap-1 font-medium">
                {hoveredSection === "skin" && (
                  <Palette
                    className="size-2.5"
                    style={{ color: tokens.accentColor }}
                  />
                )}
                <span>{SECTION_TITLES[hoveredSection]}</span>
              </span>
              {countMap[hoveredSection] !== undefined && (
                <span>共 {countMap[hoveredSection]} 项</span>
              )}
            </div>
          </div>
        )}

        {/* Level 1: Compact Single-Column Header Buttons Only */}
        <div
          data-atp-hit="popup"
          style={scheme === "liquid" ? undefined : tokens.shellStyle}
          className={`animate-panel flex w-[188px] flex-col overflow-hidden ${shellCls}`}
          role="dialog"
          aria-label="竖版 7 项表头菜单"
        >
          <div
            className="h-[2.5px] w-full shrink-0"
            style={tokens.topStripStyle}
          />
          <div
            className={`flex h-8.5 shrink-0 items-center justify-between border-b px-2.5 ${dividerCls}`}
          >
            <div className="flex min-w-0 items-center gap-1.5">
              <CompanyLogo
                id={selection.harness}
                className="size-3.5 shrink-0"
              />
              <span className="truncate text-[11.5px] font-semibold">
                快捷设置
              </span>
            </div>
            <button
              type="button"
              onClick={onClose}
              className={`flex h-5.5 shrink-0 items-center gap-0.5 rounded-md px-1.5 text-[10.5px] font-medium whitespace-nowrap transition-colors ${
                isLight
                  ? "text-[#475569] hover:bg-black/[0.06] hover:text-[#0F172A]"
                  : "text-[#9CA3B2] hover:bg-white/[0.10] hover:text-white"
              }`}
            >
              {dockSide === "left" ? (
                <>
                  <ChevronLeft className="size-3" />
                  <span>收起</span>
                </>
              ) : (
                <>
                  <span>收起</span>
                  <ChevronRight className="size-3" />
                </>
              )}
            </button>
          </div>

          <div className="flex flex-col gap-0.5 p-1.5">
            {SECTION_ORDER.map((key) => {
              const active = hoveredSection === key;
              return (
                <button
                  key={key}
                  type="button"
                  data-header-section={key}
                  onMouseEnter={(e) => activateHeader(key, e.currentTarget)}
                  onClick={(e) => {
                    if (hoveredSection === key) {
                      setHoveredSection(null);
                    } else {
                      activateHeader(key, e.currentTarget);
                    }
                  }}
                  style={active ? tokens.panelActiveRowStyle : undefined}
                  className={`flex w-full items-center justify-between gap-1.5 ${itemBase} py-1.5 ${
                    active ? activeItemCls : idleItemCls
                  }`}
                >
                  {dockSide === "right" && (
                    <ChevronLeft
                      className={`size-3 shrink-0 transition-opacity ${
                        active ? "opacity-100" : "opacity-45"
                      }`}
                    />
                  )}
                  <div className="flex min-w-0 flex-1 flex-col">
                    <span className="flex items-center gap-1 text-[11.5px] font-semibold leading-tight">
                      <span>{SECTION_TITLES[key]}</span>
                      {countMap[key] !== undefined && (
                        <span
                          className={`rounded px-1 text-[9.5px] font-normal ${
                            isLight
                              ? "bg-black/[0.06] text-[#64748B]"
                              : "bg-white/[0.08] text-[#94A3B8]"
                          }`}
                        >
                          {countMap[key]}
                        </span>
                      )}
                    </span>
                    <span className={`truncate text-[10.5px] ${subTextCls}`}>
                      {summaryMap[key]}
                    </span>
                  </div>
                  {dockSide === "left" && (
                    <ChevronRight
                      className={`size-3 shrink-0 transition-opacity ${
                        active ? "opacity-100" : "opacity-45"
                      }`}
                    />
                  )}
                </button>
              );
            })}
          </div>

          <div
            className={`border-t px-2.5 py-1.5 text-[10px] ${dividerCls} ${subTextCls}`}
          >
            悬停任意表头向{dockSide === "right" ? "左" : "右"}展开选项
          </div>
        </div>
      </div>
    );
  }

  /* ===== HORIZONTAL ORIENTATION: 7 Parallel Scrollable Columns (6 Config + 7th Skin) ===== */
  return (
    <div
      data-atp-hit="popup"
      data-harness={selection.harness}
      style={scheme === "liquid" ? undefined : tokens.shellStyle}
      className={`animate-panel w-full overflow-hidden ${shellCls}`}
      role="dialog"
      aria-label="横向 7 列级联配置面板"
    >
      {/* Brand Accent Top Hairline */}
      <div className="h-[2.5px] w-full" style={tokens.topStripStyle} />
      <div
        className={`overflow-x-auto ${
          isLight ? "atp-scroll-light" : "atp-scroll-dark"
        }`}
      >
        <div
          className={`grid min-w-[860px] grid-cols-[minmax(108px,1fr)_minmax(110px,1fr)_minmax(118px,1.05fr)_minmax(116px,1fr)_minmax(96px,0.88fr)_minmax(110px,0.95fr)_minmax(176px,1.45fr)] divide-x ${dividerCls}`}
        >
          {SECTION_ORDER.map((key) => (
            <div key={key} className="flex flex-col p-2">
              <div className={`flex items-center justify-between px-2 pb-1.5 ${colHeaderCls}`}>
                <span className="flex items-center gap-1">
                  {key === "skin" && (
                    <Palette
                      className="size-3"
                      style={{ color: tokens.accentColor }}
                    />
                  )}
                  <span>{SECTION_TITLES[key]}</span>
                </span>
              </div>
              <div
                className={`max-h-[236px] overflow-y-auto ${
                  isLight ? "atp-scroll-light" : "atp-scroll-dark"
                }`}
              >
                {renderSectionList(key)}
              </div>
            </div>
          ))}
        </div>
      </div>

      {/* Footer breadcrumb + fold button */}
      <div
        className={`flex items-center justify-between gap-2 border-t px-3 py-1.5 text-[11px] ${dividerCls}`}
      >
        <div className="flex min-w-0 flex-wrap items-center gap-1.5">
          <CompanyLogo id={selection.harness} className="size-3.5 shrink-0" />
          <span className="font-medium">{h.name}</span>
          <span className="opacity-40">/</span>
          <span className="truncate">{ws.label}</span>
          <span className="opacity-40">/</span>
          <span className="truncate">{model.label}</span>
          <span className="opacity-40">/</span>
          <span className="font-medium">{effort.label}</span>
          <span className="opacity-40">/</span>
          <span className={perm.elevated ? "font-medium text-amber-500" : ""}>
            {perm.label}
          </span>
          <span className="opacity-40">/</span>
          <span className="opacity-80">{activeSchemeMeta.name}</span>
        </div>

        <button
          type="button"
          onClick={onClose}
          className={`flex h-6 shrink-0 items-center gap-1 rounded-lg px-2 text-[11px] font-medium whitespace-nowrap transition-colors ${
            isLight
              ? "text-[#475569] hover:bg-black/[0.06] hover:text-[#0F172A]"
              : "text-[#9CA3B2] hover:bg-white/[0.10] hover:text-white"
          }`}
        >
          <ChevronUp className="size-3.5" />
          <span>收起</span>
        </button>
      </div>
    </div>
  );
};
