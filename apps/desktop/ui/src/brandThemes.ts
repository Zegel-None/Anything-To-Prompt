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

export function getBrandTokens(
  harness: CompanyHarnessId,
  scheme: SchemeId,
  polarity: ThemePolarity,
): BrandSchemeTokens {
  const isLight = polarity === "light";

  /* ===== SCHEME D: DEVELOPER TERMINAL (stylekit.top/zh/styles/developer-terminal) =====
   * Phosphor Green #4AF626, Terminal Black #0A0E12, Cyan #8BE9FD, Magenta #FF79C6, Amber #FFB86C.
   * Strictly flat 1px borders, zero gradients, zero blurred drop shadows. */
  if (scheme === "terminal") {
    const phosphor = isLight ? "#15803D" : "#4AF626";
    const cyan = isLight ? "#0284C7" : "#8BE9FD";
    const harnessAccent = isLight
      ? BRAND_META[harness].accentLight
      : BRAND_META[harness].accentDark;
    return {
      accentColor: phosphor,
      topStripStyle: { backgroundColor: phosphor },
      shellStyle: {},
      shellFocusedStyle: isLight
        ? {
            borderColor: "#15803D",
            boxShadow: "0 0 0 1px #15803D",
          }
        : {
            borderColor: "#4AF626",
            boxShadow: "0 0 0 1px rgba(74, 246, 38, 0.72)",
          },
      logoIdleStyle: isLight
        ? {
            backgroundColor: "#FFFFFF",
            borderColor: "rgba(21, 128, 61, 0.35)",
            color: "#15803D",
          }
        : {
            backgroundColor: "#0D141B",
            borderColor: "rgba(74, 246, 38, 0.38)",
            color: "#4AF626",
          },
      logoOpenStyle: isLight
        ? {
            backgroundColor: "#DCFCE7",
            borderColor: "#15803D",
            color: "#14532D",
          }
        : {
            backgroundColor: "rgba(74, 246, 38, 0.16)",
            borderColor: "#4AF626",
            color: "#4AF626",
          },
      sendBtnStyle: isLight
        ? {
            backgroundColor: "#15803D",
            color: "#FFFFFF",
            border: "1px solid #14532D",
          }
        : {
            backgroundColor: "#4AF626",
            color: "#0A0E12",
            border: "1px solid #4AF626",
          },
      panelActiveRowStyle: isLight
        ? {
            backgroundColor: "#DCFCE7",
            color: "#14532D",
            boxShadow: "inset 2px 0 0 #15803D",
          }
        : {
            backgroundColor: "rgba(74, 246, 38, 0.14)",
            color: "#4AF626",
            boxShadow: "inset 2px 0 0 #4AF626",
          },
      panelActiveChipStyle: isLight
        ? {
            backgroundColor: "#DCFCE7",
            borderColor: "#15803D",
            color: "#14532D",
          }
        : {
            backgroundColor: "rgba(74, 246, 38, 0.16)",
            borderColor: "#4AF626",
            color: "#4AF626",
          },
      softBadgeStyle: isLight
        ? {
            backgroundColor: "#E0F2FE",
            color: cyan,
            border: "1px solid rgba(2, 132, 199, 0.30)",
          }
        : {
            backgroundColor: "rgba(139, 233, 253, 0.12)",
            color: cyan,
            border: "1px solid rgba(139, 233, 253, 0.32)",
          },
      userBubbleStyle: isLight
        ? {
            backgroundColor: "#FFFFFF",
            borderColor: "rgba(21, 128, 61, 0.36)",
            color: "#0F172A",
          }
        : {
            backgroundColor: "#0F161E",
            borderColor: "rgba(74, 246, 38, 0.36)",
            color: "#E6EDF3",
          },
      linearRailStyle: {
        borderLeftWidth: 2,
        borderLeftColor: harnessAccent,
      },
      pinnedStyle: isLight
        ? {
            backgroundColor: "#DCFCE7",
            color: "#15803D",
            border: "1px solid rgba(21, 128, 61, 0.45)",
          }
        : {
            backgroundColor: "rgba(74, 246, 38, 0.16)",
            color: "#4AF626",
            border: "1px solid rgba(74, 246, 38, 0.48)",
          },
    };
  }

  /* ===== SCHEME E: NEUMORPHISM (stylekit.top/zh/styles/neumorphism) =====
   * Unified matte surface (#E0E5EC light / #232730 dark), zero hard borders,
   * dual-shadow extruded convex vs concave inset physics, #6D5DFC Blurple accent. */
  if (scheme === "neumorphism") {
    const accent = isLight ? "#6D5DFC" : "#8B7FFF";
    const extrudedSm = isLight
      ? "4px 4px 8px #b8bcc2, -4px -4px 8px #ffffff"
      : "4px 4px 8px #151820, -4px -4px 8px #313644";
    const insetSm = isLight
      ? "inset 3px 3px 6px #b8bcc2, inset -3px -3px 6px #ffffff"
      : "inset 3px 3px 6px #151820, inset -3px -3px 6px #313644";
    const surfaceBg = isLight ? "#E0E5EC" : "#232730";
    return {
      accentColor: accent,
      topStripStyle: { background: "transparent" },
      shellStyle: {},
      shellFocusedStyle: isLight
        ? {
            boxShadow:
              "11px 11px 22px #b0b5bc, -11px -11px 22px #ffffff, 0 0 0 2px rgba(109, 93, 252, 0.24)",
          }
        : {
            boxShadow:
              "11px 11px 22px #12151c, -11px -11px 22px #343a49, 0 0 0 2px rgba(139, 127, 255, 0.28)",
          },
      logoIdleStyle: {
        backgroundColor: surfaceBg,
        borderColor: "transparent",
        boxShadow: extrudedSm,
        color: isLight ? "#2D3748" : "#E2E8F0",
      },
      logoOpenStyle: {
        backgroundColor: surfaceBg,
        borderColor: "transparent",
        boxShadow: insetSm,
        color: accent,
      },
      sendBtnStyle: {
        backgroundColor: accent,
        color: "#FFFFFF",
        boxShadow: isLight
          ? "4px 4px 10px rgba(109, 93, 252, 0.36), -3px -3px 8px #ffffff"
          : "4px 4px 10px rgba(0, 0, 0, 0.55), -2px -2px 6px rgba(139, 127, 255, 0.22)",
      },
      panelActiveRowStyle: {
        backgroundColor: surfaceBg,
        color: accent,
        boxShadow: insetSm,
      },
      panelActiveChipStyle: {
        backgroundColor: surfaceBg,
        borderColor: "transparent",
        color: accent,
        boxShadow: insetSm,
      },
      softBadgeStyle: {
        backgroundColor: surfaceBg,
        color: accent,
        boxShadow: insetSm,
      },
      userBubbleStyle: {
        backgroundColor: surfaceBg,
        color: isLight ? "#2D3748" : "#E2E8F0",
        boxShadow: extrudedSm,
      },
      linearRailStyle: {
        borderLeftWidth: 2,
        borderLeftColor: accent,
      },
      pinnedStyle: {
        backgroundColor: surfaceBg,
        color: accent,
        boxShadow: insetSm,
      },
    };
  }

  if (harness === "antigravity") {
    const accent = isLight ? "#1A73E8" : "#669DF6";
    return {
      accentColor: accent,
      topStripStyle: { background: RAINBOW_STRIP },
      shellStyle:
        scheme === "daylight"
          ? isLight
            ? { backgroundColor: "#FFFFFF", borderColor: "#DCE4F2" }
            : { backgroundColor: "#1B1E26", borderColor: "rgba(138, 180, 248, 0.16)" }
          : scheme === "linear"
            ? isLight
              ? { backgroundColor: "#FFFFFF", borderColor: "#CFD8E6" }
              : { backgroundColor: "#0A0C10", borderColor: "#242A38" }
            : {},
      shellFocusedStyle:
        scheme === "liquid"
          ? {
              boxShadow: isLight
                ? "0 24px 56px -12px rgba(15,23,42,0.22), 0 0 0 1.5px rgba(49,134,255,0.48), 0 6px 26px -4px rgba(49,134,255,0.24), 0 -4px 20px -6px rgba(234,67,53,0.14)"
                : "0 28px 64px -12px rgba(0,0,0,0.75), 0 0 0 1.5px rgba(96,165,250,0.56), 0 6px 28px -4px rgba(49,134,255,0.28)",
            }
          : {
              borderColor: isLight ? "rgba(49,134,255,0.58)" : "rgba(96,165,250,0.62)",
              boxShadow: isLight
                ? "0 22px 48px -14px rgba(15,23,42,0.16), 0 0 0 3px rgba(49,134,255,0.16)"
                : "0 24px 56px -14px rgba(0,0,0,0.78), 0 0 0 3px rgba(96,165,250,0.18)",
            },
      logoIdleStyle:
        scheme === "liquid"
          ? {}
          : isLight
            ? { backgroundColor: "#EFF5FF", borderColor: "rgba(49,134,255,0.24)" }
            : { backgroundColor: "rgba(49,134,255,0.12)", borderColor: "rgba(96,165,250,0.26)" },
      logoOpenStyle: isLight
        ? {
            background:
              "linear-gradient(135deg, rgba(49,134,255,0.20) 0%, rgba(49,134,255,0.14) 55%, rgba(251,188,5,0.12) 82%, rgba(234,67,53,0.12) 100%)",
            borderColor: "rgba(49,134,255,0.58)",
            color: "#174EA6",
          }
        : {
            background:
              "linear-gradient(135deg, rgba(49,134,255,0.32) 0%, rgba(49,134,255,0.22) 55%, rgba(251,188,5,0.18) 82%, rgba(234,67,53,0.18) 100%)",
            borderColor: "rgba(96,165,250,0.68)",
            color: "#FFFFFF",
          },
      sendBtnStyle: {
        background: isLight ? RAINBOW_SEND_LIGHT : RAINBOW_SEND_DARK,
        color: "#FFFFFF",
        boxShadow: isLight
          ? "0 4px 14px -2px rgba(49,134,255,0.50), 0 2px 10px -2px rgba(234,67,53,0.20)"
          : "0 4px 16px -2px rgba(49,134,255,0.55), 0 2px 12px -2px rgba(251,188,5,0.22)",
      },
      panelActiveRowStyle: isLight
        ? {
            backgroundColor: "#E8F0FE",
            color: "#174EA6",
            boxShadow: "inset 2.5px 0 0 #4285F4",
          }
        : {
            backgroundColor: "rgba(66, 133, 244, 0.22)",
            color: "#D2E3FC",
            boxShadow: "inset 2.5px 0 0 #669DF6",
          },
      panelActiveChipStyle: isLight
        ? {
            backgroundColor: "#E8F0FE",
            borderColor: "rgba(66,133,244,0.52)",
            color: "#174EA6",
          }
        : {
            backgroundColor: "rgba(66, 133, 244, 0.24)",
            borderColor: "rgba(102,157,246,0.60)",
            color: "#E8F0FE",
          },
      softBadgeStyle: isLight
        ? { backgroundColor: "#E8F0FE", color: "#174EA6" }
        : { backgroundColor: "rgba(66,133,244,0.22)", color: "#AECBFA" },
      userBubbleStyle:
        scheme === "liquid"
          ? isLight
            ? {
                backgroundColor: "rgba(232, 240, 254, 0.85)",
                borderColor: "rgba(66, 133, 244, 0.28)",
                color: "#0F172A",
              }
            : {
                backgroundColor: "rgba(32, 52, 92, 0.78)",
                borderColor: "rgba(102, 157, 246, 0.34)",
                color: "#F1F5F9",
              }
          : isLight
            ? { backgroundColor: "#E8F0FE", color: "#174EA6" }
            : { backgroundColor: "#22304A", color: "#E8F0FE" },
      linearRailStyle: {
        borderLeftWidth: 2,
        borderImage: "linear-gradient(180deg, #3186FF 0%, #2B7FFF 50%, #34A853 68%, #FBBC05 84%, #EA4335 100%) 1",
      },
      pinnedStyle: isLight
        ? { backgroundColor: "rgba(66,133,244,0.14)", color: "#174EA6" }
        : { backgroundColor: "rgba(102,157,246,0.22)", color: "#D2E3FC" },
    };
  }

  if (harness === "codex") {
    /* Ethereal Silver-Lavender palette (inspired by user's pale lilac-silver reference),
     * paired with Codex's strictly monochrome black/white official logo! */
    const accent = isLight ? "#8B74F0" : "#C4B5FD";
    return {
      accentColor: accent,
      topStripStyle: {
        background: "linear-gradient(90deg, #C4B5FD 0%, #8B74F0 52%, #DDD6FE 100%)",
      },
      shellStyle:
        scheme === "daylight"
          ? isLight
            ? { backgroundColor: "#FAF9FE", borderColor: "#E4DDF8" }
            : { backgroundColor: "#1B1926", borderColor: "rgba(196, 181, 253, 0.18)" }
          : scheme === "linear"
            ? isLight
              ? { backgroundColor: "#FCFBFF", borderColor: "#DAD3F0" }
              : { backgroundColor: "#0C0B12", borderColor: "#282438" }
            : {},
      shellFocusedStyle:
        scheme === "liquid"
          ? {
              boxShadow: isLight
                ? "0 24px 56px -12px rgba(24,18,52,0.20), 0 0 0 1.5px rgba(139,116,240,0.46), 0 6px 24px -4px rgba(167,139,250,0.26)"
                : "0 28px 64px -12px rgba(0,0,0,0.78), 0 0 0 1.5px rgba(196,181,253,0.52), 0 6px 28px -4px rgba(139,116,240,0.32)",
            }
          : {
              borderColor: isLight ? "rgba(139,116,240,0.58)" : "rgba(196,181,253,0.56)",
              boxShadow: isLight
                ? "0 22px 48px -14px rgba(24,18,52,0.16), 0 0 0 3px rgba(139,116,240,0.15)"
                : "0 24px 56px -14px rgba(0,0,0,0.80), 0 0 0 3px rgba(196,181,253,0.18)",
            },
      logoIdleStyle:
        scheme === "liquid"
          ? { color: isLight ? "#111116" : "#FFFFFF" }
          : isLight
            ? {
                backgroundColor: "#F3EFFD",
                borderColor: "rgba(139,116,240,0.24)",
                color: "#111116",
              }
            : {
                backgroundColor: "rgba(196,181,253,0.11)",
                borderColor: "rgba(196,181,253,0.24)",
                color: "#FFFFFF",
              },
      logoOpenStyle: isLight
        ? {
            backgroundColor: "#EAE3FD",
            borderColor: "#8B74F0",
            color: "#111116",
          }
        : {
            backgroundColor: "rgba(167, 139, 250, 0.26)",
            borderColor: "#C4B5FD",
            color: "#FFFFFF",
          },
      sendBtnStyle: {
        background:
          scheme === "liquid"
            ? "linear-gradient(180deg, #A794FA 0%, #846CED 100%)"
            : isLight
              ? "#8B74F0"
              : "#9B87F5",
        color: "#FFFFFF",
        boxShadow: isLight
          ? "0 4px 14px -2px rgba(139,116,240,0.44)"
          : "0 4px 16px -2px rgba(167,139,250,0.48)",
      },
      panelActiveRowStyle: isLight
        ? {
            backgroundColor: "#EFEAFE",
            color: "#5B3FD1",
            boxShadow: "inset 2.5px 0 0 #8B74F0",
          }
        : {
            backgroundColor: "rgba(167, 139, 250, 0.22)",
            color: "#EDE9FE",
            boxShadow: "inset 2.5px 0 0 #C4B5FD",
          },
      panelActiveChipStyle: isLight
        ? {
            backgroundColor: "#EFEAFE",
            borderColor: "rgba(139,116,240,0.54)",
            color: "#5B3FD1",
          }
        : {
            backgroundColor: "rgba(167, 139, 250, 0.24)",
            borderColor: "rgba(196,181,253,0.60)",
            color: "#F5F3FF",
          },
      softBadgeStyle: isLight
        ? { backgroundColor: "#EFEAFE", color: "#5B3FD1" }
        : { backgroundColor: "rgba(167,139,250,0.22)", color: "#DDD6FE" },
      userBubbleStyle:
        scheme === "liquid"
          ? isLight
            ? {
                backgroundColor: "rgba(239, 234, 254, 0.88)",
                borderColor: "rgba(139, 116, 240, 0.28)",
                color: "#3B2788",
              }
            : {
                backgroundColor: "rgba(44, 36, 76, 0.82)",
                borderColor: "rgba(196, 181, 253, 0.34)",
                color: "#F5F3FF",
              }
          : isLight
            ? { backgroundColor: "#EFEAFE", color: "#3B2788" }
            : { backgroundColor: "#2B2446", color: "#EDE9FE" },
      linearRailStyle: {
        borderLeftWidth: 2,
        borderLeftColor: accent,
      },
      pinnedStyle: isLight
        ? { backgroundColor: "rgba(139,116,240,0.15)", color: "#5B3FD1" }
        : { backgroundColor: "rgba(196,181,253,0.22)", color: "#EDE9FE" },
    };
  }

  if (harness === "deepseek") {
    const accent = isLight ? "#4D6BFE" : "#738CFF";
    return {
      accentColor: accent,
      topStripStyle: {
        background: "linear-gradient(90deg, #4D6BFE 0%, #6C86FF 100%)",
      },
      shellStyle:
        scheme === "daylight"
          ? isLight
            ? { backgroundColor: "#FDFEFF", borderColor: "#DAE1FA" }
            : { backgroundColor: "#1A1D28", borderColor: "rgba(115, 140, 255, 0.18)" }
          : scheme === "linear"
            ? isLight
              ? { backgroundColor: "#FFFFFF", borderColor: "#CFD5EB" }
              : { backgroundColor: "#090B12", borderColor: "#22273A" }
            : {},
      shellFocusedStyle:
        scheme === "liquid"
          ? {
              boxShadow: isLight
                ? "0 24px 56px -12px rgba(15,23,42,0.22), 0 0 0 1.5px rgba(77,107,254,0.48), 0 6px 24px -4px rgba(77,107,254,0.24)"
                : "0 28px 64px -12px rgba(0,0,0,0.76), 0 0 0 1.5px rgba(115,140,255,0.55), 0 6px 28px -4px rgba(77,107,254,0.32)",
            }
          : {
              borderColor: isLight ? "rgba(77,107,254,0.60)" : "rgba(115,140,255,0.62)",
              boxShadow: isLight
                ? "0 22px 48px -14px rgba(15,23,42,0.16), 0 0 0 3px rgba(77,107,254,0.15)"
                : "0 24px 56px -14px rgba(0,0,0,0.78), 0 0 0 3px rgba(115,140,255,0.18)",
            },
      logoIdleStyle:
        scheme === "liquid"
          ? {}
          : isLight
            ? { backgroundColor: "#EFF2FF", borderColor: "rgba(77,107,254,0.22)" }
            : { backgroundColor: "rgba(77,107,254,0.14)", borderColor: "rgba(115,140,255,0.26)" },
      logoOpenStyle: isLight
        ? {
            backgroundColor: "#E5EAFF",
            borderColor: "#4D6BFE",
            color: "#2B43C6",
          }
        : {
            backgroundColor: "rgba(77, 107, 254, 0.28)",
            borderColor: "#738CFF",
            color: "#E0E7FF",
          },
      sendBtnStyle: {
        background:
          scheme === "liquid"
            ? "linear-gradient(180deg, #6580FF 0%, #4D6BFE 100%)"
            : isLight
              ? "#4D6BFE"
              : "#5B77FF",
        color: "#FFFFFF",
        boxShadow: isLight
          ? "0 4px 14px -2px rgba(77,107,254,0.46)"
          : "0 4px 16px -2px rgba(77,107,254,0.56)",
      },
      panelActiveRowStyle: isLight
        ? {
            backgroundColor: "#E8ECFF",
            color: "#2940BD",
            boxShadow: "inset 2.5px 0 0 #4D6BFE",
          }
        : {
            backgroundColor: "rgba(77, 107, 254, 0.24)",
            color: "#C7D2FE",
            boxShadow: "inset 2.5px 0 0 #738CFF",
          },
      panelActiveChipStyle: isLight
        ? {
            backgroundColor: "#E8ECFF",
            borderColor: "rgba(77,107,254,0.55)",
            color: "#2940BD",
          }
        : {
            backgroundColor: "rgba(77, 107, 254, 0.26)",
            borderColor: "rgba(115,140,255,0.62)",
            color: "#E0E7FF",
          },
      softBadgeStyle: isLight
        ? { backgroundColor: "#E8ECFF", color: "#2940BD" }
        : { backgroundColor: "rgba(77,107,254,0.24)", color: "#A5B4FC" },
      userBubbleStyle:
        scheme === "liquid"
          ? isLight
            ? {
                backgroundColor: "rgba(232, 236, 255, 0.86)",
                borderColor: "rgba(77, 107, 254, 0.30)",
                color: "#1E2F97",
              }
            : {
                backgroundColor: "rgba(28, 40, 92, 0.80)",
                borderColor: "rgba(115, 140, 255, 0.36)",
                color: "#EEF2FF",
              }
          : isLight
            ? { backgroundColor: "#E8ECFF", color: "#1E2F97" }
            : { backgroundColor: "#1F2A54", color: "#E0E7FF" },
      linearRailStyle: {
        borderLeftWidth: 2,
        borderLeftColor: accent,
      },
      pinnedStyle: isLight
        ? { backgroundColor: "rgba(77,107,254,0.14)", color: "#2940BD" }
        : { backgroundColor: "rgba(115,140,255,0.24)", color: "#C7D2FE" },
    };
  }

  /* ===== CLAUDE CODE (Anthropic Official Terracotta #D97757 + Warm Editorial Paper) ===== */
  const accent = isLight ? "#D97757" : "#E88B6C";
  return {
    accentColor: accent,
    topStripStyle: {
      background: "linear-gradient(90deg, #D97757 0%, #EA9A73 100%)",
    },
    shellStyle:
      scheme === "daylight"
        ? isLight
          ? { backgroundColor: "#FCFBF8", borderColor: "#E8DDD3" }
          : { backgroundColor: "#201D1B", borderColor: "rgba(232, 139, 108, 0.18)" }
        : scheme === "linear"
          ? isLight
            ? { backgroundColor: "#FDFCFA", borderColor: "#DFD7CE" }
            : { backgroundColor: "#0E0C0B", borderColor: "#2B2521" }
          : {},
    shellFocusedStyle:
      scheme === "liquid"
        ? {
            boxShadow: isLight
              ? "0 24px 56px -12px rgba(42,24,15,0.20), 0 0 0 1.5px rgba(217,119,87,0.48), 0 6px 24px -4px rgba(217,119,87,0.24)"
              : "0 28px 64px -12px rgba(0,0,0,0.78), 0 0 0 1.5px rgba(232,139,108,0.54), 0 6px 28px -4px rgba(217,119,87,0.28)",
          }
        : {
            borderColor: isLight ? "rgba(217,119,87,0.62)" : "rgba(232,139,108,0.60)",
            boxShadow: isLight
              ? "0 22px 48px -14px rgba(42,24,15,0.16), 0 0 0 3px rgba(217,119,87,0.16)"
              : "0 24px 56px -14px rgba(0,0,0,0.78), 0 0 0 3px rgba(232,139,108,0.18)",
          },
    logoIdleStyle:
      scheme === "liquid"
        ? {}
        : isLight
          ? { backgroundColor: "#F9EFEA", borderColor: "rgba(217,119,87,0.24)" }
          : { backgroundColor: "rgba(217,119,87,0.13)", borderColor: "rgba(232,139,108,0.26)" },
    logoOpenStyle: isLight
      ? {
          backgroundColor: "#F8E5DC",
          borderColor: "#D97757",
          color: "#9E4326",
        }
      : {
          backgroundColor: "rgba(217, 119, 87, 0.28)",
          borderColor: "#E88B6C",
          color: "#FDE7DF",
        },
    sendBtnStyle: {
      background:
        scheme === "liquid"
          ? "linear-gradient(180deg, #E58767 0%, #D97757 100%)"
          : isLight
            ? "#D97757"
            : "#DE7E5E",
      color: "#FFFFFF",
      boxShadow: isLight
        ? "0 4px 14px -2px rgba(217,119,87,0.48)"
        : "0 4px 16px -2px rgba(217,119,87,0.54)",
    },
    panelActiveRowStyle: isLight
      ? {
          backgroundColor: "#FBECE5",
          color: "#9A4124",
          boxShadow: "inset 2.5px 0 0 #D97757",
        }
      : {
          backgroundColor: "rgba(217, 119, 87, 0.24)",
          color: "#FAD1C2",
          boxShadow: "inset 2.5px 0 0 #E88B6C",
        },
    panelActiveChipStyle: isLight
      ? {
          backgroundColor: "#FBECE5",
          borderColor: "rgba(217,119,87,0.56)",
          color: "#9A4124",
        }
      : {
          backgroundColor: "rgba(217, 119, 87, 0.26)",
          borderColor: "rgba(232,139,108,0.62)",
          color: "#FDE7DF",
        },
    softBadgeStyle: isLight
      ? { backgroundColor: "#FBECE5", color: "#9A4124" }
      : { backgroundColor: "rgba(217,119,87,0.24)", color: "#F8B9A3" },
    userBubbleStyle:
      scheme === "liquid"
        ? isLight
          ? {
              backgroundColor: "rgba(251, 236, 229, 0.88)",
              borderColor: "rgba(217, 119, 87, 0.30)",
              color: "#7C321B",
            }
          : {
              backgroundColor: "rgba(74, 38, 26, 0.82)",
              borderColor: "rgba(232, 139, 108, 0.36)",
              color: "#FDECE6",
            }
        : isLight
          ? { backgroundColor: "#FBECE5", color: "#7C321B" }
          : { backgroundColor: "#3A241C", color: "#FDE7DF" },
    linearRailStyle: {
      borderLeftWidth: 2,
      borderLeftColor: accent,
    },
    pinnedStyle: isLight
      ? { backgroundColor: "rgba(217,119,87,0.16)", color: "#9A4124" }
      : { backgroundColor: "rgba(232,139,108,0.24)", color: "#FAD1C2" },
  };
}
