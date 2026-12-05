import type {
  CapturedGeometry,
  PickAttachment,
  PickCapsuleCategory,
} from "./harnesses";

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
    hay.includes("bom") ||
    /[a-z0-9_]+![a-z]+\d+/i.test(hay)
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

export const DEFAULT_CAPSULE_MAX_VISUAL_UNITS = 24;

const LEADING_CIRCLED_SEQ_RE =
  /^[\u2460-\u2473\u3251-\u325F\u32B1-\u32BF]\s*/;
const BRACKETED_CATEGORY_PREFIX_RE =
  /^[\[【]\s*(?:红线标注|红笔标注|表格|文本|文字|区域|按钮|背景|图片|图像|图标|窗口|日志|代码|选区|元素|控件|红笔|截图|摘录|已选|table|text|region|button|background|image|icon|window|log|code|selection|element)\s*[\]】]\s*/i;
const CN_CATEGORY_PREFIX_RE =
  /^(?:红线标注|红笔标注|表格|文本|文字|区域|按钮|背景|图片|图像|图标|窗口|日志|代码|选区|元素|控件|红笔|截图|摘录|已选)(?:\s*[:：\-—·|/]\s*|\s+)/;
const EN_CATEGORY_PREFIX_RE =
  /^(?:table|text|region|button|background|image|icon|window|log|code|selection|element)\s*[:：\-—|/]\s*/i;
const GENERIC_CATEGORY_PLACEHOLDER_RE =
  /^(?:红线标注|红笔标注|表格|文本|文字|区域|按钮|背景|图片|图像|图标|窗口|日志|代码|选区|元素|控件|红笔|截图|摘录|已选|table|text|region|button|background|image|icon|window|log|code)(?:\s*#\d+|\s*[:：\-—·|/])?$/i;
const BARE_SEQ_PLACEHOLDER_RE = /^#\d+$/;

/**
 * Formats a 1-based capsule sequence number as a circled numeral (`①`..`⑳`),
 * falling back to `(N)` above 20 where cross-font circled glyphs vary.
 */
export function formatCircledSeq(seqNumber: number): string {
  const n =
    typeof seqNumber === "number" && Number.isFinite(seqNumber) && seqNumber > 0
      ? Math.floor(seqNumber)
      : 1;
  if (n >= 1 && n <= 20) {
    return String.fromCharCode(0x245f + n);
  }
  return `(${n})`;
}

/**
 * Removes mechanical category prefixes (`表格:` / `表格：` / `文本:` / `文字：` / `区域：` / `Table:` etc.),
 * duplicate leading circled digits, and bare legacy placeholders (`表格 #1`, `区域 #2`).
 * Preserves authentic compound names like `文本框组件`, `表格视图`, `Code Review`, `PPT·第4页`.
 */
export function stripMechanicalPrefix(raw: string): string {
  let text = raw.replace(/[\r\n]+/g, " ").replace(/\s+/g, " ").trim();
  if (!text) return "";

  for (let pass = 0; pass < 3; pass += 1) {
    if (
      GENERIC_CATEGORY_PLACEHOLDER_RE.test(text) ||
      BARE_SEQ_PLACEHOLDER_RE.test(text)
    ) {
      return "";
    }
    const next = text
      .replace(LEADING_CIRCLED_SEQ_RE, "")
      .replace(BRACKETED_CATEGORY_PREFIX_RE, "")
      .replace(CN_CATEGORY_PREFIX_RE, "")
      .replace(EN_CATEGORY_PREFIX_RE, "")
      .trim();
    if (next === text) break;
    text = next;
  }

  if (
    !text ||
    GENERIC_CATEGORY_PLACEHOLDER_RE.test(text) ||
    BARE_SEQ_PLACEHOLDER_RE.test(text)
  ) {
    return "";
  }
  return text;
}

function charVisualUnits(ch: string): number {
  const cp = ch.codePointAt(0) ?? 0;
  if (
    (cp >= 0x1100 && cp <= 0x115f) ||
    (cp >= 0x2e80 && cp <= 0x9fff) ||
    (cp >= 0xac00 && cp <= 0xd7a3) ||
    (cp >= 0xf900 && cp <= 0xfaff) ||
    (cp >= 0xfe10 && cp <= 0xfe6f) ||
    (cp >= 0xff00 && cp <= 0xff60) ||
    (cp >= 0xffe0 && cp <= 0xffe6) ||
    cp >= 0x1f300
  ) {
    return 2;
  }
  return 1;
}

/**
 * Visual-width-aware truncation (CJK/full-width = 2 units, ASCII = 1 unit) for narrow capsules.
 * Appends `…` only when the label exceeds `maxVisualUnits`.
 */
export function truncateCapsuleLabel(
  label: string,
  maxVisualUnits = DEFAULT_CAPSULE_MAX_VISUAL_UNITS,
): string {
  const clean = label.trim();
  if (!clean) return "";
  const budget = Math.max(4, Math.floor(maxVisualUnits));
  const chars = Array.from(clean);
  let total = 0;
  for (const ch of chars) {
    total += charVisualUnits(ch);
  }
  if (total <= budget) return clean;

  const target = Math.max(2, budget - 1);
  let acc = 0;
  let out = "";
  for (const ch of chars) {
    const w = charVisualUnits(ch);
    if (acc + w > target) break;
    out += ch;
    acc += w;
  }
  const trimmed = out.replace(/[\s·\-—:/|]+$/, "").trim();
  return `${trimmed || out}…`;
}

export function formatGeometryLabel(geometry?: CapturedGeometry): string {
  if (!geometry) return "";
  switch (geometry.shape) {
    case "rotated_rect":
      return Math.abs(geometry.angle_deg) >= 0.5
        ? `旋转框 ${Math.round(geometry.angle_deg)}°`
        : "旋转框";
    case "polyline":
      return geometry.closed ? "多边形轮廓" : "折线/直线";
    case "edge_chain_3d":
      return "3D 边线";
    case "multi_node":
      return `多节点 · ${geometry.nodes.length}`;
    case "rect":
    default:
      return "";
  }
}

function pickRefinedLine(raw?: string | null): string {
  if (!raw) return "";
  const lines = raw.split(/\r?\n/);
  let inspected = 0;
  for (const line of lines) {
    const trimmed = line.trim();
    if (!trimmed) continue;
    inspected += 1;
    const cleaned = stripMechanicalPrefix(trimmed);
    if (cleaned) return cleaned;
    if (inspected >= 3) break;
  }
  return "";
}

/**
 * Resolves the refined true name for a capsule without circled sequence numbers or mechanical prefixes.
 */
export function resolveCapsuleDisplayName(item: PickAttachment): string {
  const fromDisplayName = pickRefinedLine(item.displayName);
  if (fromDisplayName) return fromDisplayName;

  const fromTitle = pickRefinedLine(item.title);
  if (fromTitle) return fromTitle;

  const fromSubtitle = pickRefinedLine(item.subtitle);
  if (fromSubtitle) return fromSubtitle;

  const fromSummary = pickRefinedLine(item.summary);
  if (fromSummary) return fromSummary;

  const appName = (item.appName ?? "").trim();
  if (appName && appName !== "屏幕拾取") {
    return stripMechanicalPrefix(appName) || appName;
  }

  return "屏幕目标";
}

export interface FormattedCapsule {
  category: PickCapsuleCategory;
  categoryLabel: string;
  seqNumber: number;
  /** Circled sequence badge (e.g. "①") */
  circledSeq: string;
  /** Sequence display token aligned with `circledSeq` */
  seqText: string;
  /** Refined untruncated true name (no mechanical prefix, no circled number) */
  displayName: string;
  /** Narrow-width-safe pill label (may end with `…` when long) */
  pillLabel: string;
  /** Compact default pill display text (e.g. "① Sheet1!E3:E8") */
  badgeText: string;
  /** Full untruncated `circledSeq + displayName` for hover detail header & aria-label */
  fullBadgeText: string;
  /** Optional secondary metadata subtitle from backend (e.g. "Excel · 6 单元格") */
  subtitle: string;
  /** Whether backend attached a background CUA target hint */
  cuaReady: boolean;
  /** Optional non-rect geometry badge label (e.g. "3D 边线", "多节点 · 4") */
  geometryLabel: string;
  /** Full untruncated description shown inside the hover detail popover */
  fullSummary: string;
  appLabel: string;
  resolutionLabel: string;
  accentLight: string;
  accentDark: string;
}

/**
 * Formats a `PickAttachment` into the two-tier presentation model:
 * - Default capsule: `circledSeq + refined displayName` (e.g. `① Sheet1!E3:E8`, zero mechanical prefixes).
 * - Hover detail card: untruncated title, optional subtitle/CUA/geometry metadata, and full summary.
 */
export function formatCapsulePresentation(
  item: PickAttachment,
  fallbackIndex: number,
  opts?: { maxVisualUnits?: number },
): FormattedCapsule {
  const category = normalizeCapsuleCategory(
    item.category,
    item.kind,
    `${item.displayName ?? ""} ${item.title ?? ""}`.trim(),
    `${item.subtitle ?? ""} ${item.summary ?? ""}`.trim(),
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
  const circledSeq = formatCircledSeq(seqNumber);
  const displayName = resolveCapsuleDisplayName(item);
  const pillLabel = truncateCapsuleLabel(
    displayName,
    opts?.maxVisualUnits ?? DEFAULT_CAPSULE_MAX_VISUAL_UNITS,
  );
  const badgeText = `${circledSeq} ${pillLabel}`;
  const fullBadgeText = `${circledSeq} ${displayName}`;
  const subtitle = (item.subtitle ?? "").trim();
  const cuaReady = Boolean(item.cuaReady);
  const geometryLabel = formatGeometryLabel(item.geometry);

  const rawSummary = (item.summary ?? "").trim();
  const rawTitle = (item.title ?? "").trim();
  const fullSummary = rawSummary || rawTitle || displayName;

  return {
    category,
    categoryLabel,
    seqNumber,
    circledSeq,
    seqText: circledSeq,
    displayName,
    pillLabel,
    badgeText,
    fullBadgeText,
    subtitle,
    cuaReady,
    geometryLabel,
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
