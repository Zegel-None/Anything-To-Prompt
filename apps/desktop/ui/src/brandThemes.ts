import type { CSSProperties } from "react";
import type { CompanyHarnessId, SchemeId, ThemePolarity } from "./commandMatrix";

export interface BrandMeta {
  id: CompanyHarnessId;
  colorName: string;
  hexLabel: string;
  swatchStyle: CSSProperties;
  accentLight: string;
  accentDark: string;
  isRainbow?: boolean;
}

export const BRAND_META: Record<CompanyHarnessId, BrandMeta> = {
  antigravity: {
    id: "antigravity",
    colorName: "Antigravity 蓝主导彩虹",
    hexLabel: "#3186FF (50%) · #34A853 · #FBBC05 · #EA4335",
    swatchStyle: {
      background:
        "linear-gradient(135deg, #2563EB 0%, #3186FF 52%, #34A853 68%, #FBBC05 84%, #EA4335 100%)",
    },
    accentLight: "#2563EB",
    accentDark: "#60A5FA",
    isRainbow: true,
  },
  codex: {
    id: "codex",
    colorName: "银白淡紫（黑白标）",
    hexLabel: "#8B74F0 · #C4B5FD",
    swatchStyle: {
      background: "linear-gradient(135deg, #F3F0FF 0%, #C4B5FD 48%, #8B74F0 100%)",
    },
    accentLight: "#8B74F0",
    accentDark: "#C4B5FD",
  },
  deepseek: {
    id: "deepseek",
    colorName: "DeepSeek 鲸鱼蓝",
    hexLabel: "#4D6BFE",
    swatchStyle: { backgroundColor: "#4D6BFE" },
    accentLight: "#4D6BFE",
    accentDark: "#738CFF",
  },
  claude: {
    id: "claude",
    colorName: "Anthropic 陶土橙",
    hexLabel: "#D97757",
    swatchStyle: { backgroundColor: "#D97757" },
    accentLight: "#D97757",
    accentDark: "#E88B6C",
  },
  webcodex: {
    id: "webcodex",
    colorName: "WebCodex 极光青蓝",
    hexLabel: "#0284C7 · #38BDF8",
    swatchStyle: {
      background: "linear-gradient(135deg, #0284C7 0%, #0EA5E9 55%, #38BDF8 100%)",
    },
    accentLight: "#0284C7",
    accentDark: "#38BDF8",
  },
};

export interface BrandSchemeTokens {
  /** Top hairline bar (used prominently in Scheme C Linear, subtly in A/B) */
  topStripStyle: CSSProperties;
  /** Subtle surface & border overrides for Daylight / Linear shells */
  shellStyle: CSSProperties;
  shellFocusedStyle: CSSProperties;
  /** Logo trigger button idle / open styles */
  logoIdleStyle: CSSProperties;
  logoOpenStyle: CSSProperties;
  /** Send / Stop button fill + shadow */
  sendBtnStyle: CSSProperties;
  /** Active row in 6-col / vertical panel */
  panelActiveRowStyle: CSSProperties;
  /** Active pill chip in vertical 6-section panel */
  panelActiveChipStyle: CSSProperties;
  /** Active checkmark / icon tint */
  accentColor: string;
  /** Soft badge tint for active status / header pill */
  softBadgeStyle: CSSProperties;
  /** User chat message bubble in vertical dock */
  userBubbleStyle: CSSProperties;
  /** Linear user chat left rail color */
  linearRailStyle: CSSProperties;
  /** Pinned icon active pill style */
  pinnedStyle: CSSProperties;
}

const RAINBOW_STRIP =
  "linear-gradient(90deg, #3186FF 0%, #2B7FFF 46%, #34A853 64%, #FBBC05 81%, #EA4335 100%)";

const RAINBOW_SEND_LIGHT =
  "linear-gradient(135deg, #1D68F5 0%, #3186FF 54%, #FBBC05 84%, #EA4335 100%)";

const RAINBOW_SEND_DARK =
  "linear-gradient(135deg, #2B7FFF 0%, #4C94FF 54%, #FBBF24 84%, #F43F5E 100%)";

interface PolarityPair<T> {
  light: T;
  dark: T;
}

/* ===== SCHEME D: DEVELOPER TERMINAL (stylekit.top/zh/styles/developer-terminal) =====
 * Phosphor Green #4AF626, Terminal Black #0A0E12, Cyan #8BE9FD, Magenta #FF79C6, Amber #FFB86C.
 * Strictly flat 1px borders, zero gradients, zero blurred drop shadows. */
const TERMINAL_BASE_TOKENS: PolarityPair<Omit<BrandSchemeTokens, "linearRailStyle">> = {
  light: {
    accentColor: "#15803D",
    topStripStyle: { backgroundColor: "#15803D" },
    shellStyle: {},
    shellFocusedStyle: { borderColor: "#15803D", boxShadow: "0 0 0 1px #15803D" },
    logoIdleStyle: { backgroundColor: "#FFFFFF", borderColor: "rgba(21, 128, 61, 0.35)", color: "#15803D" },
    logoOpenStyle: { backgroundColor: "#DCFCE7", borderColor: "#15803D", color: "#14532D" },
    sendBtnStyle: { backgroundColor: "#15803D", color: "#FFFFFF", border: "1px solid #14532D" },
    panelActiveRowStyle: { backgroundColor: "#DCFCE7", color: "#14532D", boxShadow: "inset 2px 0 0 #15803D" },
    panelActiveChipStyle: { backgroundColor: "#DCFCE7", borderColor: "#15803D", color: "#14532D" },
    softBadgeStyle: { backgroundColor: "#E0F2FE", color: "#0284C7", border: "1px solid rgba(2, 132, 199, 0.30)" },
    userBubbleStyle: { backgroundColor: "#FFFFFF", borderColor: "rgba(21, 128, 61, 0.36)", color: "#0F172A" },
    pinnedStyle: { backgroundColor: "#DCFCE7", color: "#15803D", border: "1px solid rgba(21, 128, 61, 0.45)" },
  },
  dark: {
    accentColor: "#4AF626",
    topStripStyle: { backgroundColor: "#4AF626" },
    shellStyle: {},
    shellFocusedStyle: { borderColor: "#4AF626", boxShadow: "0 0 0 1px rgba(74, 246, 38, 0.72)" },
    logoIdleStyle: { backgroundColor: "#0D141B", borderColor: "rgba(74, 246, 38, 0.38)", color: "#4AF626" },
    logoOpenStyle: { backgroundColor: "rgba(74, 246, 38, 0.16)", borderColor: "#4AF626", color: "#4AF626" },
    sendBtnStyle: { backgroundColor: "#4AF626", color: "#0A0E12", border: "1px solid #4AF626" },
    panelActiveRowStyle: { backgroundColor: "rgba(74, 246, 38, 0.14)", color: "#4AF626", boxShadow: "inset 2px 0 0 #4AF626" },
    panelActiveChipStyle: { backgroundColor: "rgba(74, 246, 38, 0.16)", borderColor: "#4AF626", color: "#4AF626" },
    softBadgeStyle: { backgroundColor: "rgba(139, 233, 253, 0.12)", color: "#8BE9FD", border: "1px solid rgba(139, 233, 253, 0.32)" },
    userBubbleStyle: { backgroundColor: "#0F161E", borderColor: "rgba(74, 246, 38, 0.36)", color: "#E6EDF3" },
    pinnedStyle: { backgroundColor: "rgba(74, 246, 38, 0.16)", color: "#4AF626", border: "1px solid rgba(74, 246, 38, 0.48)" },
  },
};

function buildTerminalTokens(harness: CompanyHarnessId, polarity: ThemePolarity): BrandSchemeTokens {
  const harnessAccent = polarity === "light"
    ? BRAND_META[harness].accentLight
    : BRAND_META[harness].accentDark;
  return {
    ...TERMINAL_BASE_TOKENS[polarity],
    linearRailStyle: { borderLeftWidth: 2, borderLeftColor: harnessAccent },
  };
}

interface NeumorphismPaletteDef {
  accent: string;
  surfaceBg: string;
  textColor: string;
  extrudedSm: string;
  insetSm: string;
  focusedShadow: string;
  sendBtnShadow: string;
}

/* ===== SCHEME E: NEUMORPHISM (stylekit.top/zh/styles/neumorphism) =====
 * Unified matte surface (#E0E5EC light / #232730 dark), zero hard borders,
 * dual-shadow extruded convex vs concave inset physics, #6D5DFC Blurple accent. */
const NEUMORPHISM_PALETTES: PolarityPair<NeumorphismPaletteDef> = {
  light: {
    accent: "#6D5DFC",
    surfaceBg: "#E0E5EC",
    textColor: "#2D3748",
    extrudedSm: "4px 4px 8px #b8bcc2, -4px -4px 8px #ffffff",
    insetSm: "inset 3px 3px 6px #b8bcc2, inset -3px -3px 6px #ffffff",
    focusedShadow: "11px 11px 22px #b0b5bc, -11px -11px 22px #ffffff, 0 0 0 2px rgba(109, 93, 252, 0.24)",
    sendBtnShadow: "4px 4px 10px rgba(109, 93, 252, 0.36), -3px -3px 8px #ffffff",
  },
  dark: {
    accent: "#8B7FFF",
    surfaceBg: "#232730",
    textColor: "#E2E8F0",
    extrudedSm: "4px 4px 8px #151820, -4px -4px 8px #313644",
    insetSm: "inset 3px 3px 6px #151820, inset -3px -3px 6px #313644",
    focusedShadow: "11px 11px 22px #12151c, -11px -11px 22px #343a49, 0 0 0 2px rgba(139, 127, 255, 0.28)",
    sendBtnShadow: "4px 4px 10px rgba(0, 0, 0, 0.55), -2px -2px 6px rgba(139, 127, 255, 0.22)",
  },
};

function buildNeumorphismTokens(polarity: ThemePolarity): BrandSchemeTokens {
  const { accent, surfaceBg, textColor, extrudedSm, insetSm, focusedShadow, sendBtnShadow } =
    NEUMORPHISM_PALETTES[polarity];
  const insetSurface: CSSProperties = { backgroundColor: surfaceBg, color: accent, boxShadow: insetSm };
  const insetBorderless: CSSProperties = { ...insetSurface, borderColor: "transparent" };
  return {
    accentColor: accent,
    topStripStyle: { background: "transparent" },
    shellStyle: {},
    shellFocusedStyle: { boxShadow: focusedShadow },
    logoIdleStyle: { backgroundColor: surfaceBg, borderColor: "transparent", boxShadow: extrudedSm, color: textColor },
    logoOpenStyle: insetBorderless,
    sendBtnStyle: { backgroundColor: accent, color: "#FFFFFF", boxShadow: sendBtnShadow },
    panelActiveRowStyle: insetSurface,
    panelActiveChipStyle: insetBorderless,
    softBadgeStyle: insetSurface,
    userBubbleStyle: { backgroundColor: surfaceBg, color: textColor, boxShadow: extrudedSm },
    linearRailStyle: { borderLeftWidth: 2, borderLeftColor: accent },
    pinnedStyle: insetSurface,
  };
}

type LightDark<T> = readonly [light: T, dark: T];

interface BrandPaletteDef {
  accent: LightDark<string>;
  topStrip: string;
  shellDaylight: LightDark<CSSProperties>;
  shellLinear: LightDark<CSSProperties>;
  focusLiquid: LightDark<CSSProperties>;
  focusFlat: LightDark<CSSProperties>;
  logoIdleLiquid?: LightDark<CSSProperties>;
  logoIdleFlat: LightDark<CSSProperties>;
  logoOpen: LightDark<CSSProperties>;
  sendBg: LightDark<string>;
  sendLiquidBg?: string;
  sendShadow: LightDark<string>;
  panelActiveRow: LightDark<CSSProperties>;
  panelActiveChip: LightDark<CSSProperties>;
  softBadge: LightDark<CSSProperties>;
  userBubbleLiquid: LightDark<CSSProperties>;
  userBubbleFlat: LightDark<CSSProperties>;
  linearRail?: CSSProperties;
  pinned: LightDark<CSSProperties>;
}

const BRAND_PALETTES: Record<CompanyHarnessId, BrandPaletteDef> = {
  antigravity: {
    accent: ["#1A73E8", "#669DF6"],
    topStrip: RAINBOW_STRIP,
    shellDaylight: [
      { backgroundColor: "#FFFFFF", borderColor: "#DCE4F2" },
      { backgroundColor: "#1B1E26", borderColor: "rgba(138, 180, 248, 0.16)" },
    ],
    shellLinear: [
      { backgroundColor: "#FFFFFF", borderColor: "#CFD8E6" },
      { backgroundColor: "#0A0C10", borderColor: "#242A38" },
    ],
    focusLiquid: [
      { boxShadow: "0 24px 56px -12px rgba(15,23,42,0.22), 0 0 0 1.5px rgba(49,134,255,0.48), 0 6px 26px -4px rgba(49,134,255,0.24), 0 -4px 20px -6px rgba(234,67,53,0.14)" },
      { boxShadow: "0 28px 64px -12px rgba(0,0,0,0.75), 0 0 0 1.5px rgba(96,165,250,0.56), 0 6px 28px -4px rgba(49,134,255,0.28)" },
    ],
    focusFlat: [
      { borderColor: "rgba(49,134,255,0.58)", boxShadow: "0 22px 48px -14px rgba(15,23,42,0.16), 0 0 0 3px rgba(49,134,255,0.16)" },
      { borderColor: "rgba(96,165,250,0.62)", boxShadow: "0 24px 56px -14px rgba(0,0,0,0.78), 0 0 0 3px rgba(96,165,250,0.18)" },
    ],
    logoIdleFlat: [
      { backgroundColor: "#EFF5FF", borderColor: "rgba(49,134,255,0.24)" },
      { backgroundColor: "rgba(49,134,255,0.12)", borderColor: "rgba(96,165,250,0.26)" },
    ],
    logoOpen: [
      { background: "linear-gradient(135deg, rgba(49,134,255,0.20) 0%, rgba(49,134,255,0.14) 55%, rgba(251,188,5,0.12) 82%, rgba(234,67,53,0.12) 100%)", borderColor: "rgba(49,134,255,0.58)", color: "#174EA6" },
      { background: "linear-gradient(135deg, rgba(49,134,255,0.32) 0%, rgba(49,134,255,0.22) 55%, rgba(251,188,5,0.18) 82%, rgba(234,67,53,0.18) 100%)", borderColor: "rgba(96,165,250,0.68)", color: "#FFFFFF" },
    ],
    sendBg: [RAINBOW_SEND_LIGHT, RAINBOW_SEND_DARK],
    sendShadow: [
      "0 4px 14px -2px rgba(49,134,255,0.50), 0 2px 10px -2px rgba(234,67,53,0.20)",
      "0 4px 16px -2px rgba(49,134,255,0.55), 0 2px 12px -2px rgba(251,188,5,0.22)",
    ],
    panelActiveRow: [
      { backgroundColor: "#E8F0FE", color: "#174EA6", boxShadow: "inset 2.5px 0 0 #4285F4" },
      { backgroundColor: "rgba(66, 133, 244, 0.22)", color: "#D2E3FC", boxShadow: "inset 2.5px 0 0 #669DF6" },
    ],
    panelActiveChip: [
      { backgroundColor: "#E8F0FE", borderColor: "rgba(66,133,244,0.52)", color: "#174EA6" },
      { backgroundColor: "rgba(66, 133, 244, 0.24)", borderColor: "rgba(102,157,246,0.60)", color: "#E8F0FE" },
    ],
    softBadge: [{ backgroundColor: "#E8F0FE", color: "#174EA6" }, { backgroundColor: "rgba(66,133,244,0.22)", color: "#AECBFA" }],
    userBubbleLiquid: [
      { backgroundColor: "rgba(232, 240, 254, 0.85)", borderColor: "rgba(66, 133, 244, 0.28)", color: "#0F172A" },
      { backgroundColor: "rgba(32, 52, 92, 0.78)", borderColor: "rgba(102, 157, 246, 0.34)", color: "#F1F5F9" },
    ],
    userBubbleFlat: [{ backgroundColor: "#E8F0FE", color: "#174EA6" }, { backgroundColor: "#22304A", color: "#E8F0FE" }],
    linearRail: { borderLeftWidth: 2, borderImage: "linear-gradient(180deg, #3186FF 0%, #2B7FFF 50%, #34A853 68%, #FBBC05 84%, #EA4335 100%) 1" },
    pinned: [{ backgroundColor: "rgba(66,133,244,0.14)", color: "#174EA6" }, { backgroundColor: "rgba(102,157,246,0.22)", color: "#D2E3FC" }],
  },
  /* Ethereal Silver-Lavender palette, paired with Codex's strictly monochrome black/white official logo. */
  codex: {
    accent: ["#8B74F0", "#C4B5FD"],
    topStrip: "linear-gradient(90deg, #C4B5FD 0%, #8B74F0 52%, #DDD6FE 100%)",
    shellDaylight: [
      { backgroundColor: "#FAF9FE", borderColor: "#E4DDF8" },
      { backgroundColor: "#1B1926", borderColor: "rgba(196, 181, 253, 0.18)" },
    ],
    shellLinear: [
      { backgroundColor: "#FCFBFF", borderColor: "#DAD3F0" },
      { backgroundColor: "#0C0B12", borderColor: "#282438" },
    ],
    focusLiquid: [
      { boxShadow: "0 24px 56px -12px rgba(24,18,52,0.20), 0 0 0 1.5px rgba(139,116,240,0.46), 0 6px 24px -4px rgba(167,139,250,0.26)" },
      { boxShadow: "0 28px 64px -12px rgba(0,0,0,0.78), 0 0 0 1.5px rgba(196,181,253,0.52), 0 6px 28px -4px rgba(139,116,240,0.32)" },
    ],
    focusFlat: [
      { borderColor: "rgba(139,116,240,0.58)", boxShadow: "0 22px 48px -14px rgba(24,18,52,0.16), 0 0 0 3px rgba(139,116,240,0.15)" },
      { borderColor: "rgba(196,181,253,0.56)", boxShadow: "0 24px 56px -14px rgba(0,0,0,0.80), 0 0 0 3px rgba(196,181,253,0.18)" },
    ],
    logoIdleLiquid: [{ color: "#111116" }, { color: "#FFFFFF" }],
    logoIdleFlat: [
      { backgroundColor: "#F3EFFD", borderColor: "rgba(139,116,240,0.24)", color: "#111116" },
      { backgroundColor: "rgba(196,181,253,0.11)", borderColor: "rgba(196,181,253,0.24)", color: "#FFFFFF" },
    ],
    logoOpen: [
      { backgroundColor: "#EAE3FD", borderColor: "#8B74F0", color: "#111116" },
      { backgroundColor: "rgba(167, 139, 250, 0.26)", borderColor: "#C4B5FD", color: "#FFFFFF" },
    ],
    sendBg: ["#8B74F0", "#9B87F5"],
    sendLiquidBg: "linear-gradient(180deg, #A794FA 0%, #846CED 100%)",
    sendShadow: ["0 4px 14px -2px rgba(139,116,240,0.44)", "0 4px 16px -2px rgba(167,139,250,0.48)"],
    panelActiveRow: [
      { backgroundColor: "#EFEAFE", color: "#5B3FD1", boxShadow: "inset 2.5px 0 0 #8B74F0" },
      { backgroundColor: "rgba(167, 139, 250, 0.22)", color: "#EDE9FE", boxShadow: "inset 2.5px 0 0 #C4B5FD" },
    ],
    panelActiveChip: [
      { backgroundColor: "#EFEAFE", borderColor: "rgba(139,116,240,0.54)", color: "#5B3FD1" },
      { backgroundColor: "rgba(167, 139, 250, 0.24)", borderColor: "rgba(196,181,253,0.60)", color: "#F5F3FF" },
    ],
    softBadge: [{ backgroundColor: "#EFEAFE", color: "#5B3FD1" }, { backgroundColor: "rgba(167,139,250,0.22)", color: "#DDD6FE" }],
    userBubbleLiquid: [
      { backgroundColor: "rgba(239, 234, 254, 0.88)", borderColor: "rgba(139, 116, 240, 0.28)", color: "#3B2788" },
      { backgroundColor: "rgba(44, 36, 76, 0.82)", borderColor: "rgba(196, 181, 253, 0.34)", color: "#F5F3FF" },
    ],
    userBubbleFlat: [{ backgroundColor: "#EFEAFE", color: "#3B2788" }, { backgroundColor: "#2B2446", color: "#EDE9FE" }],
    pinned: [{ backgroundColor: "rgba(139,116,240,0.15)", color: "#5B3FD1" }, { backgroundColor: "rgba(196,181,253,0.22)", color: "#EDE9FE" }],
  },
  deepseek: {
    accent: ["#4D6BFE", "#738CFF"],
    topStrip: "linear-gradient(90deg, #4D6BFE 0%, #6C86FF 100%)",
    shellDaylight: [
      { backgroundColor: "#FDFEFF", borderColor: "#DAE1FA" },
      { backgroundColor: "#1A1D28", borderColor: "rgba(115, 140, 255, 0.18)" },
    ],
    shellLinear: [
      { backgroundColor: "#FFFFFF", borderColor: "#CFD5EB" },
      { backgroundColor: "#090B12", borderColor: "#22273A" },
    ],
    focusLiquid: [
      { boxShadow: "0 24px 56px -12px rgba(15,23,42,0.22), 0 0 0 1.5px rgba(77,107,254,0.48), 0 6px 24px -4px rgba(77,107,254,0.24)" },
      { boxShadow: "0 28px 64px -12px rgba(0,0,0,0.76), 0 0 0 1.5px rgba(115,140,255,0.55), 0 6px 28px -4px rgba(77,107,254,0.32)" },
    ],
    focusFlat: [
      { borderColor: "rgba(77,107,254,0.60)", boxShadow: "0 22px 48px -14px rgba(15,23,42,0.16), 0 0 0 3px rgba(77,107,254,0.15)" },
      { borderColor: "rgba(115,140,255,0.62)", boxShadow: "0 24px 56px -14px rgba(0,0,0,0.78), 0 0 0 3px rgba(115,140,255,0.18)" },
    ],
    logoIdleFlat: [
      { backgroundColor: "#EFF2FF", borderColor: "rgba(77,107,254,0.22)" },
      { backgroundColor: "rgba(77,107,254,0.14)", borderColor: "rgba(115,140,255,0.26)" },
    ],
    logoOpen: [
      { backgroundColor: "#E5EAFF", borderColor: "#4D6BFE", color: "#2B43C6" },
      { backgroundColor: "rgba(77, 107, 254, 0.28)", borderColor: "#738CFF", color: "#E0E7FF" },
    ],
    sendBg: ["#4D6BFE", "#5B77FF"],
    sendLiquidBg: "linear-gradient(180deg, #6580FF 0%, #4D6BFE 100%)",
    sendShadow: ["0 4px 14px -2px rgba(77,107,254,0.46)", "0 4px 16px -2px rgba(77,107,254,0.56)"],
    panelActiveRow: [
      { backgroundColor: "#E8ECFF", color: "#2940BD", boxShadow: "inset 2.5px 0 0 #4D6BFE" },
      { backgroundColor: "rgba(77, 107, 254, 0.24)", color: "#C7D2FE", boxShadow: "inset 2.5px 0 0 #738CFF" },
    ],
    panelActiveChip: [
      { backgroundColor: "#E8ECFF", borderColor: "rgba(77,107,254,0.55)", color: "#2940BD" },
      { backgroundColor: "rgba(77, 107, 254, 0.26)", borderColor: "rgba(115,140,255,0.62)", color: "#E0E7FF" },
    ],
    softBadge: [{ backgroundColor: "#E8ECFF", color: "#2940BD" }, { backgroundColor: "rgba(77,107,254,0.24)", color: "#A5B4FC" }],
    userBubbleLiquid: [
      { backgroundColor: "rgba(232, 236, 255, 0.86)", borderColor: "rgba(77, 107, 254, 0.30)", color: "#1E2F97" },
      { backgroundColor: "rgba(28, 40, 92, 0.80)", borderColor: "rgba(115, 140, 255, 0.36)", color: "#EEF2FF" },
    ],
    userBubbleFlat: [{ backgroundColor: "#E8ECFF", color: "#1E2F97" }, { backgroundColor: "#1F2A54", color: "#E0E7FF" }],
    pinned: [{ backgroundColor: "rgba(77,107,254,0.14)", color: "#2940BD" }, { backgroundColor: "rgba(115,140,255,0.24)", color: "#C7D2FE" }],
  },
  /* Anthropic Official Terracotta #D97757 + Warm Editorial Paper */
  claude: {
    accent: ["#D97757", "#E88B6C"],
    topStrip: "linear-gradient(90deg, #D97757 0%, #EA9A73 100%)",
    shellDaylight: [
      { backgroundColor: "#FCFBF8", borderColor: "#E8DDD3" },
      { backgroundColor: "#201D1B", borderColor: "rgba(232, 139, 108, 0.18)" },
    ],
    shellLinear: [
      { backgroundColor: "#FDFCFA", borderColor: "#DFD7CE" },
      { backgroundColor: "#0E0C0B", borderColor: "#2B2521" },
    ],
    focusLiquid: [
      { boxShadow: "0 24px 56px -12px rgba(42,24,15,0.20), 0 0 0 1.5px rgba(217,119,87,0.48), 0 6px 24px -4px rgba(217,119,87,0.24)" },
      { boxShadow: "0 28px 64px -12px rgba(0,0,0,0.78), 0 0 0 1.5px rgba(232,139,108,0.54), 0 6px 28px -4px rgba(217,119,87,0.28)" },
    ],
    focusFlat: [
      { borderColor: "rgba(217,119,87,0.62)", boxShadow: "0 22px 48px -14px rgba(42,24,15,0.16), 0 0 0 3px rgba(217,119,87,0.16)" },
      { borderColor: "rgba(232,139,108,0.60)", boxShadow: "0 24px 56px -14px rgba(0,0,0,0.78), 0 0 0 3px rgba(232,139,108,0.18)" },
    ],
    logoIdleFlat: [
      { backgroundColor: "#F9EFEA", borderColor: "rgba(217,119,87,0.24)" },
      { backgroundColor: "rgba(217,119,87,0.13)", borderColor: "rgba(232,139,108,0.26)" },
    ],
    logoOpen: [
      { backgroundColor: "#F8E5DC", borderColor: "#D97757", color: "#9E4326" },
      { backgroundColor: "rgba(217, 119, 87, 0.28)", borderColor: "#E88B6C", color: "#FDE7DF" },
    ],
    sendBg: ["#D97757", "#DE7E5E"],
    sendLiquidBg: "linear-gradient(180deg, #E58767 0%, #D97757 100%)",
    sendShadow: ["0 4px 14px -2px rgba(217,119,87,0.48)", "0 4px 16px -2px rgba(217,119,87,0.54)"],
    panelActiveRow: [
      { backgroundColor: "#FBECE5", color: "#9A4124", boxShadow: "inset 2.5px 0 0 #D97757" },
      { backgroundColor: "rgba(217, 119, 87, 0.24)", color: "#FAD1C2", boxShadow: "inset 2.5px 0 0 #E88B6C" },
    ],
    panelActiveChip: [
      { backgroundColor: "#FBECE5", borderColor: "rgba(217,119,87,0.56)", color: "#9A4124" },
      { backgroundColor: "rgba(217, 119, 87, 0.26)", borderColor: "rgba(232,139,108,0.62)", color: "#FDE7DF" },
    ],
    softBadge: [{ backgroundColor: "#FBECE5", color: "#9A4124" }, { backgroundColor: "rgba(217,119,87,0.24)", color: "#F8B9A3" }],
    userBubbleLiquid: [
      { backgroundColor: "rgba(251, 236, 229, 0.88)", borderColor: "rgba(217, 119, 87, 0.30)", color: "#7C321B" },
      { backgroundColor: "rgba(74, 38, 26, 0.82)", borderColor: "rgba(232, 139, 108, 0.36)", color: "#FDECE6" },
    ],
    userBubbleFlat: [{ backgroundColor: "#FBECE5", color: "#7C321B" }, { backgroundColor: "#3A241C", color: "#FDE7DF" }],
    pinned: [{ backgroundColor: "rgba(217,119,87,0.16)", color: "#9A4124" }, { backgroundColor: "rgba(232,139,108,0.24)", color: "#FAD1C2" }],
  },
  /* WebCodex-MCP Cyan/Sky Bridge #0284C7 / #38BDF8 */
  webcodex: {
    accent: ["#0284C7", "#38BDF8"],
    topStrip: "linear-gradient(90deg, #0284C7 0%, #0EA5E9 52%, #38BDF8 100%)",
    shellDaylight: [
      { backgroundColor: "#F8FCFF", borderColor: "#D6ECF8" },
      { backgroundColor: "#141D26", borderColor: "rgba(56, 189, 248, 0.22)" },
    ],
    shellLinear: [
      { backgroundColor: "#FAFDFE", borderColor: "#D5E5EE" },
      { backgroundColor: "#0B1117", borderColor: "#1D2C3A" },
    ],
    focusLiquid: [
      { boxShadow: "0 24px 56px -12px rgba(2,132,199,0.20), 0 0 0 1.5px rgba(14,165,233,0.48), 0 6px 24px -4px rgba(14,165,233,0.24)" },
      { boxShadow: "0 28px 64px -12px rgba(0,0,0,0.78), 0 0 0 1.5px rgba(56,189,248,0.56), 0 6px 28px -4px rgba(14,165,233,0.30)" },
    ],
    focusFlat: [
      { borderColor: "rgba(2,132,199,0.58)", boxShadow: "0 22px 48px -14px rgba(2,132,199,0.16), 0 0 0 3px rgba(14,165,233,0.16)" },
      { borderColor: "rgba(56,189,248,0.58)", boxShadow: "0 24px 56px -14px rgba(0,0,0,0.78), 0 0 0 3px rgba(56,189,248,0.18)" },
    ],
    logoIdleFlat: [
      { backgroundColor: "#EBF7FE", borderColor: "rgba(2,132,199,0.24)" },
      { backgroundColor: "rgba(14,165,233,0.14)", borderColor: "rgba(56,189,248,0.26)" },
    ],
    logoOpen: [
      { backgroundColor: "#E0F2FE", borderColor: "#0284C7", color: "#075985" },
      { backgroundColor: "rgba(14,165,233,0.28)", borderColor: "#38BDF8", color: "#E0F2FE" },
    ],
    sendBg: ["#0284C7", "#0EA5E9"],
    sendLiquidBg: "linear-gradient(180deg, #0EA5E9 0%, #0284C7 100%)",
    sendShadow: ["0 4px 14px -2px rgba(2,132,199,0.46)", "0 4px 16px -2px rgba(14,165,233,0.54)"],
    panelActiveRow: [
      { backgroundColor: "#E0F2FE", color: "#075985", boxShadow: "inset 2.5px 0 0 #0284C7" },
      { backgroundColor: "rgba(14,165,233,0.24)", color: "#BAE6FD", boxShadow: "inset 2.5px 0 0 #38BDF8" },
    ],
    panelActiveChip: [
      { backgroundColor: "#E0F2FE", borderColor: "rgba(2,132,199,0.52)", color: "#075985" },
      { backgroundColor: "rgba(14,165,233,0.26)", borderColor: "rgba(56,189,248,0.60)", color: "#E0F2FE" },
    ],
    softBadge: [{ backgroundColor: "#E0F2FE", color: "#075985" }, { backgroundColor: "rgba(14,165,233,0.24)", color: "#7DD3FC" }],
    userBubbleLiquid: [
      { backgroundColor: "rgba(224, 242, 254, 0.88)", borderColor: "rgba(2, 132, 199, 0.30)", color: "#0C4A6E" },
      { backgroundColor: "rgba(12, 45, 68, 0.82)", borderColor: "rgba(56, 189, 248, 0.36)", color: "#E0F2FE" },
    ],
    userBubbleFlat: [{ backgroundColor: "#E0F2FE", color: "#0C4A6E" }, { backgroundColor: "#122E44", color: "#E0F2FE" }],
    pinned: [{ backgroundColor: "rgba(2,132,199,0.14)", color: "#075985" }, { backgroundColor: "rgba(56,189,248,0.24)", color: "#BAE6FD" }],
  },
};

function buildBrandTokens(
  palette: BrandPaletteDef,
  scheme: SchemeId,
  polarity: ThemePolarity,
): BrandSchemeTokens {
  const idx = polarity === "light" ? 0 : 1;
  const accent = palette.accent[idx];
  const isLiquid = scheme === "liquid";
  const shellStyle =
    scheme === "daylight" ? palette.shellDaylight[idx] : scheme === "linear" ? palette.shellLinear[idx] : {};
  return {
    accentColor: accent,
    topStripStyle: { background: palette.topStrip },
    shellStyle,
    shellFocusedStyle: (isLiquid ? palette.focusLiquid : palette.focusFlat)[idx],
    logoIdleStyle: isLiquid ? (palette.logoIdleLiquid?.[idx] ?? {}) : palette.logoIdleFlat[idx],
    logoOpenStyle: palette.logoOpen[idx],
    sendBtnStyle: {
      background: isLiquid && palette.sendLiquidBg ? palette.sendLiquidBg : palette.sendBg[idx],
      color: "#FFFFFF",
      boxShadow: palette.sendShadow[idx],
    },
    panelActiveRowStyle: palette.panelActiveRow[idx],
    panelActiveChipStyle: palette.panelActiveChip[idx],
    softBadgeStyle: palette.softBadge[idx],
    userBubbleStyle: (isLiquid ? palette.userBubbleLiquid : palette.userBubbleFlat)[idx],
    linearRailStyle: palette.linearRail ?? { borderLeftWidth: 2, borderLeftColor: accent },
    pinnedStyle: palette.pinned[idx],
  };
}

export function getBrandTokens(
  harness: CompanyHarnessId,
  scheme: SchemeId,
  polarity: ThemePolarity,
): BrandSchemeTokens {
  if (scheme === "terminal") return buildTerminalTokens(harness, polarity);
  if (scheme === "neumorphism") return buildNeumorphismTokens(polarity);
  return buildBrandTokens(BRAND_PALETTES[harness], scheme, polarity);
}
