import type { PickAttachment, PickCapsuleCategory } from "./harnesses";

export interface CapsuleCategoryMeta {
  id: PickCapsuleCategory;
  label: string;
  accentLight: string;
  accentDark: string;
}

export const CAPSULE_CATEGORY_META: Record<
  PickCapsuleCategory,
  CapsuleCategoryMeta
> = {
  text: {
    id: "text",
    label: "文字",
    accentLight: "#2563EB",
    accentDark: "#60A5FA",
  },
  button: {
    id: "button",
    label: "按钮",
    accentLight: "#7C3AED",
    accentDark: "#A78BFA",
  },
  background: {
    id: "background",
    label: "背景",
    accentLight: "#0D9488",
    accentDark: "#2DD4BF",
  },
  table: {
    id: "table",
    label: "表格",
    accentLight: "#059669",
    accentDark: "#34D399",
  },
  image: {
    id: "image",
    label: "图片",
    accentLight: "#DB2777",
    accentDark: "#F472B6",
  },
  icon: {
    id: "icon",
    label: "图标",
    accentLight: "#D97706",
    accentDark: "#FBBF24",
  },
  window: {
    id: "window",
    label: "窗口",
    accentLight: "#4F46E5",
    accentDark: "#818CF8",
  },
  log: {
    id: "log",
    label: "日志",
    accentLight: "#DC2626",
    accentDark: "#F87171",
  },
  code: {
    id: "code",
    label: "代码",
    accentLight: "#0284C7",
    accentDark: "#38BDF8",
  },
  region: {
    id: "region",
    label: "区域",
    accentLight: "#475569",
    accentDark: "#94A3B8",
  },
};

const VALID_CATEGORIES = new Set<PickCapsuleCategory>(
  Object.keys(CAPSULE_CATEGORY_META) as PickCapsuleCategory[],
);

export function isPickCapsuleCategory(
  value: unknown,
): value is PickCapsuleCategory {
  return (
    typeof value === "string" &&
    VALID_CATEGORIES.has(value as PickCapsuleCategory)
  );
}

/**
 * Normalizes a raw category string (from Rust `pick-captured` or local preset) into a canonical
 * `PickCapsuleCategory`, with clean fallback heuristics for legacy items lacking `category`.
 */
export function normalizeCapsuleCategory(
  rawCategory?: string | null,
  fallbackKind?: PickAttachment["kind"],
  title?: string,
  summary?: string,
): PickCapsuleCategory {
  const norm = (rawCategory ?? "").trim().toLowerCase();
  if (isPickCapsuleCategory(norm)) {
    return norm;
  }

  const hay = `${title ?? ""} ${summary ?? ""}`.toLowerCase();
  if (
    fallbackKind === "table" ||
    hay.includes("表格") ||
    hay.includes("明细") ||
    hay.includes("excel") ||
    hay.includes("bom")
  ) {
    return "table";
  }
  if (
    hay.includes("背景") ||
    hay.includes("桌面") ||
    hay.includes("background") ||
    hay.includes("wallpaper")
  ) {
    return "background";
  }
  if (
    hay.includes("堆栈") ||
    hay.includes("报错") ||
    hay.includes("日志") ||
    hay.includes("error") ||
    hay.includes("trace")
  ) {
    return "log";
  }
  if (
    hay.includes("代码") ||
    hay.includes("code") ||
    hay.includes("函数") ||
    hay.includes("tsx")
  ) {
    return "code";
  }
  if (hay.includes("图片") || hay.includes("截图") || hay.includes("image")) {
    return "image";
  }
  if (hay.includes("图标") || hay.includes("icon")) {
    return "icon";
  }
  if (hay.includes("窗口") || hay.includes("window")) {
    return "window";
  }
  if (
    fallbackKind === "button" ||
    hay.includes("按钮") ||
    hay.includes("开关") ||
    hay.includes("下拉") ||
    hay.includes("button")
  ) {
    return "button";
  }
  if (hay.includes("文字") || hay.includes("文本") || hay.includes("text")) {
    return "text";
  }
  return "region";
}

export interface FormattedCapsule {
  category: PickCapsuleCategory;
  categoryLabel: string;
  seqNumber: number;
  seqText: string;
  /** Compact default pill display text (e.g. "文字 #1") */
  badgeText: string;
  /** Full untruncated description shown inside the hover detail popover */
  fullSummary: string;
  appLabel: string;
  resolutionLabel: string;
  accentLight: string;
  accentDark: string;
}

/**
 * Formats a `PickAttachment` into the two-tier presentation model:
 * - Default capsule: short category badge + monotonic `#N` sequence (zero ellipsis).
 * - Hover detail card: full untruncated description + app name + resolution.
 */
export function formatCapsulePresentation(
  item: PickAttachment,
  fallbackIndex: number,
): FormattedCapsule {
  const category = normalizeCapsuleCategory(
    item.category,
    item.kind,
    item.title,
    item.summary,
  );
  const meta = CAPSULE_CATEGORY_META[category];
  const explicitLabel = (item.categoryLabel ?? "").trim();
  const categoryLabel =
    explicitLabel.length > 0 && explicitLabel.length <= 4
      ? explicitLabel
      : meta.label;
  const seqNumber =
    typeof item.seq === "number" && Number.isFinite(item.seq) && item.seq > 0
      ? Math.floor(item.seq)
      : Math.max(1, fallbackIndex + 1);
  const seqText = `#${seqNumber}`;

  const rawSummary = (item.summary ?? "").trim();
  const rawTitle = (item.title ?? "").trim();
  const fullSummary = rawSummary || rawTitle || `${categoryLabel} ${seqText}`;

  return {
    category,
    categoryLabel,
    seqNumber,
    seqText,
    badgeText: `${categoryLabel} ${seqText}`,
    fullSummary,
    appLabel: (item.appName ?? "").trim() || "屏幕拾取",
    resolutionLabel: (item.resolution ?? "").trim(),
    accentLight: meta.accentLight,
    accentDark: meta.accentDark,
  };
}

export interface RectLike {
  left: number;
  top: number;
  right: number;
  bottom: number;
  width: number;
  height: number;
}

export interface HoverCardPlacement {
  left: number;
  top: number;
  placement: "above" | "below";
  bridgeTop: number;
  bridgeHeight: number;
}

/**
 * Computes viewport-clamped `position: fixed` coordinates for the capsule hover detail card.
 * Prefers placing above the capsule, flipping cleanly below when near the top of the screen,
 * and returns an exact hover-bridge span connecting capsule and card so pointer transitions never drop.
 */
export function computeHoverCardPosition(
  anchor: RectLike,
  viewportW: number,
  viewportH: number,
  cardW = 280,
  cardH = 112,
  gapPx = 6,
  edgePadPx = 12,
): HoverCardPlacement {
  const safeW = Math.max(200, Math.min(cardW, viewportW - edgePadPx * 2));
  const anchorCenterX = anchor.left + anchor.width / 2;
  const rawLeft = anchorCenterX - safeW / 2;
  const maxLeft = Math.max(edgePadPx, viewportW - safeW - edgePadPx);
  const left = Math.round(Math.max(edgePadPx, Math.min(maxLeft, rawLeft)));

  const canPlaceAbove = anchor.top - gapPx - cardH >= edgePadPx;
  const canPlaceBelow = anchor.bottom + gapPx + cardH <= viewportH - edgePadPx;
  const placement: "above" | "below" =
    canPlaceAbove || !canPlaceBelow ? "above" : "below";

  if (placement === "above") {
    const top = Math.max(edgePadPx, Math.round(anchor.top - gapPx - cardH));
    return {
      left,
      top,
      placement,
      bridgeTop: top + cardH,
      bridgeHeight: Math.max(gapPx + 2, Math.ceil(anchor.top - (top + cardH)) + 2),
    };
  }

  const top = Math.min(
    Math.max(edgePadPx, viewportH - cardH - edgePadPx),
    Math.round(anchor.bottom + gapPx),
  );
  return {
    left,
    top,
    placement,
    bridgeTop: Math.floor(anchor.bottom) - 1,
    bridgeHeight: Math.max(gapPx + 2, Math.ceil(top - anchor.bottom) + 2),
  };
}
