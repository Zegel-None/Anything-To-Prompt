import type {
  QuickSearchCapsuleDto,
  QuickSearchFilterKind,
  QuickSearchPageDto,
  SearchEntryKind,
  SearchHitDto,
  SearchIndexStatusDto,
} from "./tauriBridge";

export const QUICK_SEARCH_PAGE_SIZE = 8;
export const INLINE_QUICK_SEARCH_DEBOUNCE_MS = 40;
export const INLINE_QUICK_SEARCH_MAX_CHARS = 64;

const CJK_SENTENCE_PUNCT_RE = /[，。！？；：、“”‘’（）【】《》]/;
const DEAD_PREFIX_RESET_RE = /[\\/*?]/;

/**
 * Extracts a searchable query from the main composer text.
 * Returns `null` for empty text, multi-line drafts, natural-language punctuation,
 * or long sentences (> 64 chars) so normal chatting never triggers search IPCs.
 */
export function normalizeInlineSearchQuery(rawText: string): string | null {
  if (!rawText) return null;
  const trimmed = rawText.trim();
  if (!trimmed || trimmed.length > INLINE_QUICK_SEARCH_MAX_CHARS) return null;
  if (trimmed.includes("\n") || trimmed.includes("\r")) return null;
  if (CJK_SENTENCE_PUNCT_RE.test(trimmed)) return null;
  return trimmed;
}

/**
 * Monotonic prefix pruning: if a shorter prefix already yielded 0 hits (and neither
 * the old prefix nor the new query uses path separators/wildcards), extending that
 * prefix cannot produce hits under substring/pinyin matching, allowing 0ms client bailout.
 */
export function isPrunedByDeadPrefix(
  query: string,
  deadPrefix: string | null,
): boolean {
  if (!deadPrefix || !query || query.length < deadPrefix.length) return false;
  if (DEAD_PREFIX_RESET_RE.test(query) || DEAD_PREFIX_RESET_RE.test(deadPrefix)) {
    return false;
  }
  return query.toLowerCase().startsWith(deadPrefix.toLowerCase());
}

export function shouldShowInlineQuickSearch(args: {
  normalizedQuery: string | null;
  dismissedQuery: string | null;
  itemCount: number;
  suppressed: boolean;
  activeKind?: QuickSearchFilterKind;
  kindPinnedQuery?: string | null;
  isTabSwitching?: boolean;
}): boolean {
  if (
    args.suppressed ||
    args.normalizedQuery === null ||
    args.normalizedQuery === args.dismissedQuery
  ) {
    return false;
  }
  if (args.itemCount > 0) {
    return true;
  }
  if (args.isTabSwitching) {
    return true;
  }
  return (
    args.activeKind !== undefined &&
    args.activeKind !== "all" &&
    args.kindPinnedQuery !== undefined &&
    args.kindPinnedQuery !== null &&
    args.kindPinnedQuery === args.normalizedQuery
  );
}

export function shouldResetInlineKindOnQueryChange(args: {
  prevQuery: string | null;
  nextQuery: string | null;
  activeKind: QuickSearchFilterKind;
  prevItemCount: number;
}): boolean {
  if (args.activeKind === "all") return false;
  if (args.nextQuery === null || args.prevQuery === null) return true;
  if (args.prevItemCount <= 0) return true;
  return !args.nextQuery.toLowerCase().startsWith(args.prevQuery.toLowerCase());
}

export interface QuickSearchTabDef {
  id: QuickSearchFilterKind;
  label: string;
}

export const QUICK_SEARCH_TABS: ReadonlyArray<QuickSearchTabDef> = [
  { id: "all", label: "全部" },
  { id: "app", label: "应用" },
  { id: "dir", label: "文件夹" },
  { id: "file", label: "文件" },
];

export function computeTotalPages(
  total: number,
  pageSize: number = QUICK_SEARCH_PAGE_SIZE,
): number {
  const safePageSize =
    Number.isFinite(pageSize) && pageSize >= 1
      ? Math.floor(pageSize)
      : QUICK_SEARCH_PAGE_SIZE;
  if (!Number.isFinite(total) || total <= 0) {
    return 1;
  }
  return Math.max(1, Math.ceil(Math.floor(total) / safePageSize));
}

export function clampPageIndex(
  page: number,
  total: number,
  pageSize: number = QUICK_SEARCH_PAGE_SIZE,
): number {
  const totalPages = computeTotalPages(total, pageSize);
  if (!Number.isFinite(page) || page <= 0) {
    return 0;
  }
  return Math.min(Math.floor(page), totalPages - 1);
}

export function cycleQuickSearchTab(
  current: QuickSearchFilterKind,
  direction: 1 | -1,
): QuickSearchFilterKind {
  const idx = QUICK_SEARCH_TABS.findIndex((tab) => tab.id === current);
  const safeIdx = idx >= 0 ? idx : 0;
  const nextIdx =
    (safeIdx + direction + QUICK_SEARCH_TABS.length) % QUICK_SEARCH_TABS.length;
  return QUICK_SEARCH_TABS[nextIdx].id;
}

export interface QuickSearchKeyInput {
  key: string;
  shiftKey?: boolean;
  ctrlKey?: boolean;
  metaKey?: boolean;
  altKey?: boolean;
  isComposing?: boolean;
  itemCount: number;
  selectedIndex: number;
  page: number;
  total: number;
  pageSize?: number;
  hasMore?: boolean;
  activeKind: QuickSearchFilterKind;
}

export type QuickSearchKeyCommand =
  | { type: "noop" }
  | { type: "close" }
  | { type: "select"; index: number }
  | { type: "page"; page: number; selectEdge: "first" | "last" }
  | { type: "switch-kind"; kind: QuickSearchFilterKind }
  | { type: "cite"; index: number; keepOpen: boolean }
  | { type: "open"; index: number; reveal: boolean }
  | { type: "copy-path"; index: number };

export function resolveQuickSearchKeyCommand(
  input: QuickSearchKeyInput,
): QuickSearchKeyCommand {
  if (input.isComposing) {
    return { type: "noop" };
  }

  const pageSize = input.pageSize ?? QUICK_SEARCH_PAGE_SIZE;
  const safeItemCount = Math.max(0, Math.floor(input.itemCount));
  const safePage = Math.max(0, Math.floor(input.page));
  const totalPages = computeTotalPages(input.total, pageSize);
  const canGoNext = Boolean(input.hasMore) || safePage + 1 < totalPages;
  const hasSelection =
    safeItemCount > 0 &&
    input.selectedIndex >= 0 &&
    input.selectedIndex < safeItemCount;

  if (input.key === "Escape") {
    return { type: "close" };
  }

  if (input.key === "Tab") {
    return {
      type: "switch-kind",
      kind: cycleQuickSearchTab(input.activeKind, input.shiftKey ? -1 : 1),
    };
  }

  if (input.key === "ArrowDown") {
    if (safeItemCount <= 0) {
      return { type: "noop" };
    }
    if (input.selectedIndex < safeItemCount - 1) {
      return { type: "select", index: Math.max(0, input.selectedIndex + 1) };
    }
    if (canGoNext) {
      return { type: "page", page: safePage + 1, selectEdge: "first" };
    }
    return { type: "noop" };
  }

  if (input.key === "ArrowUp") {
    if (safeItemCount > 0 && input.selectedIndex > 0) {
      return {
        type: "select",
        index: Math.min(safeItemCount - 1, input.selectedIndex - 1),
      };
    }
    if (safePage > 0) {
      return { type: "page", page: safePage - 1, selectEdge: "last" };
    }
    return { type: "noop" };
  }

  if (input.key === "PageDown") {
    if (canGoNext) {
      return { type: "page", page: safePage + 1, selectEdge: "first" };
    }
    return { type: "noop" };
  }

  if (input.key === "PageUp") {
    if (safePage > 0) {
      return { type: "page", page: safePage - 1, selectEdge: "first" };
    }
    return { type: "noop" };
  }

  if (input.key === "Enter") {
    if (!hasSelection) {
      return { type: "noop" };
    }
    if (input.ctrlKey || input.metaKey) {
      return { type: "open", index: input.selectedIndex, reveal: false };
    }
    if (input.altKey) {
      return { type: "open", index: input.selectedIndex, reveal: true };
    }
    return {
      type: "cite",
      index: input.selectedIndex,
      keepOpen: Boolean(input.shiftKey),
    };
  }

  if (
    (input.ctrlKey || input.metaKey) &&
    input.shiftKey &&
    input.key.toLowerCase() === "c"
  ) {
    if (!hasSelection) {
      return { type: "noop" };
    }
    return { type: "copy-path", index: input.selectedIndex };
  }

  return { type: "noop" };
}

export type InlineQuickSearchKeyCommand = QuickSearchKeyCommand | { type: "unselect" };

/**
 * Inline auto-search key dispatcher when focus remains in the main Bar composer.
 * Preserves plain `Enter` for normal message submission unless the user has explicitly
 * navigated into a result row (`selectedIndex >= 0` via ArrowDown/hover).
 */
export function resolveInlineQuickSearchKeyCommand(
  input: QuickSearchKeyInput,
): InlineQuickSearchKeyCommand {
  if (input.isComposing) {
    return { type: "noop" };
  }

  const pageSize = input.pageSize ?? QUICK_SEARCH_PAGE_SIZE;
  const safeItemCount = Math.max(0, Math.floor(input.itemCount));
  const safePage = Math.max(0, Math.floor(input.page));
  const totalPages = computeTotalPages(input.total, pageSize);
  const canGoNext = Boolean(input.hasMore) || safePage + 1 < totalPages;
  const hasExplicitSelection =
    safeItemCount > 0 &&
    input.selectedIndex >= 0 &&
    input.selectedIndex < safeItemCount;

  if (input.key === "Escape") {
    return { type: "close" };
  }

  if (input.key === "Tab") {
    return {
      type: "switch-kind",
      kind: cycleQuickSearchTab(input.activeKind, input.shiftKey ? -1 : 1),
    };
  }

  if (input.key === "ArrowDown") {
    if (safeItemCount <= 0) {
      return { type: "noop" };
    }
    if (input.selectedIndex < 0) {
      return { type: "select", index: 0 };
    }
    if (input.selectedIndex < safeItemCount - 1) {
      return { type: "select", index: input.selectedIndex + 1 };
    }
    if (canGoNext) {
      return { type: "page", page: safePage + 1, selectEdge: "first" };
    }
    return { type: "noop" };
  }

  if (input.key === "ArrowUp") {
    if (hasExplicitSelection && input.selectedIndex > 0) {
      return { type: "select", index: input.selectedIndex - 1 };
    }
    if (hasExplicitSelection && input.selectedIndex === 0) {
      if (safePage > 0) {
        return { type: "page", page: safePage - 1, selectEdge: "last" };
      }
      return { type: "unselect" };
    }
    return { type: "noop" };
  }

  if (input.key === "PageDown") {
    if (canGoNext) {
      return { type: "page", page: safePage + 1, selectEdge: "first" };
    }
    return { type: "noop" };
  }

  if (input.key === "PageUp") {
    if (safePage > 0) {
      return { type: "page", page: safePage - 1, selectEdge: "first" };
    }
    return { type: "noop" };
  }

  if (input.key === "Enter") {
    if (safeItemCount <= 0) {
      return { type: "noop" };
    }
    const targetIdx = hasExplicitSelection ? input.selectedIndex : 0;
    if (input.ctrlKey || input.metaKey) {
      return { type: "open", index: targetIdx, reveal: false };
    }
    if (input.altKey) {
      return { type: "open", index: targetIdx, reveal: true };
    }
    if (hasExplicitSelection) {
      return {
        type: "cite",
        index: input.selectedIndex,
        keepOpen: Boolean(input.shiftKey),
      };
    }
    return { type: "noop" };
  }

  if (
    (input.ctrlKey || input.metaKey) &&
    input.shiftKey &&
    input.key.toLowerCase() === "c"
  ) {
    if (safeItemCount <= 0) {
      return { type: "noop" };
    }
    return {
      type: "copy-path",
      index: hasExplicitSelection ? input.selectedIndex : 0,
    };
  }

  return { type: "noop" };
}

export function shouldFlipWheelPage(
  deltaY: number,
  lastFlipAtMs: number,
  nowMs: number,
  cooldownMs: number = 160,
): -1 | 0 | 1 {
  if (!Number.isFinite(deltaY) || deltaY === 0) {
    return 0;
  }
  if (!Number.isFinite(nowMs)) {
    return 0;
  }
  const safeCooldown =
    Number.isFinite(cooldownMs) && cooldownMs > 0 ? cooldownMs : 0;
  if (Number.isFinite(lastFlipAtMs) && nowMs - lastFlipAtMs < safeCooldown) {
    return 0;
  }
  return deltaY > 0 ? 1 : -1;
}

export function formatEngineStatusLabel(
  status: SearchIndexStatusDto | null,
  page?: Pick<QuickSearchPageDto, "engineMode" | "indexing"> | null,
): string {
  const indexing = Boolean(page?.indexing || status?.indexing);
  if (indexing) {
    return "索引构建中…";
  }
  const mode = (page?.engineMode || status?.engineMode || "").trim().toLowerCase();
  if (mode === "everything" || mode.startsWith("everything_")) {
    return "Everything 实时";
  }
  if (mode === "preview") {
    return "预览演示索引";
  }
  const count = status?.entryCount ?? 0;
  if (mode === "goz" || mode.startsWith("goz_")) {
    if (count >= 10_000) {
      const wan = (count / 10_000).toFixed(1).replace(/\.0$/, "");
      return `goz 全盘 · ${wan}万项`;
    }
    return count > 0 ? `goz 全盘 · ${count}项` : "goz 全盘实时";
  }
  if (count >= 10_000) {
    const wan = (count / 10_000).toFixed(1).replace(/\.0$/, "");
    return `NTFS 全盘 · ${wan}万项`;
  }
  if (count > 0) {
    return `NTFS 全盘 · ${count}项`;
  }
  if (!mode || mode === "ntfs" || mode.startsWith("ntfs_")) {
    return "NTFS 全盘";
  }
  return `索引引擎 · ${mode}`;
}

export function buildFallbackQuickSearchCapsule(
  hit: SearchHitDto,
): QuickSearchCapsuleDto {
  const kindLabel =
    hit.kind === "app" ? "应用" : hit.kind === "dir" ? "文件夹" : "文件";
  return {
    summaryLabel: kindLabel,
    summaryTitle: hit.name,
    summaryDetail: hit.parentDisplay || hit.path,
    summaryBody: `${hit.name}\n${hit.path}`,
    text: `[${kindLabel}引用] ${hit.name}\n路径: ${hit.path}`,
  };
}

interface PreviewSearchItem extends SearchHitDto {
  aliases: string;
}

const PREVIEW_SEARCH_ITEMS: ReadonlyArray<PreviewSearchItem> = [
  {
    kind: "app",
    name: "微信 (WeChat)",
    path: "C:\\Program Files\\Tencent\\WeChat\\WeChat.exe",
    parentDisplay: "C:\\Program Files\\Tencent\\WeChat",
    ext: "exe",
    score: 990,
    aliases: "wx weixin wechat 聊天",
  },
  {
    kind: "app",
    name: "Visual Studio Code",
    path: "C:\\Users\\Zegel\\AppData\\Local\\Programs\\Microsoft VS Code\\Code.exe",
    parentDisplay: "C:\\Users\\Zegel\\AppData\\Local\\Programs\\Microsoft VS Code",
    ext: "exe",
    score: 980,
    aliases: "vscode code 编辑器",
  },
  {
    kind: "app",
    name: "Microsoft Edge",
    path: "C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe",
    parentDisplay: "C:\\Program Files (x86)\\Microsoft\\Edge\\Application",
    ext: "exe",
    score: 960,
    aliases: "edge msedge 浏览器 llq",
  },
  {
    kind: "app",
    name: "Windows Terminal",
    path: "C:\\Users\\Zegel\\AppData\\Local\\Microsoft\\WindowsApps\\wt.exe",
    parentDisplay: "C:\\Users\\Zegel\\AppData\\Local\\Microsoft\\WindowsApps",
    ext: "exe",
    score: 950,
    aliases: "wt terminal pwsh 终端 zd",
  },
  {
    kind: "app",
    name: "SOLIDWORKS 2024",
    path: "C:\\Program Files\\SOLIDWORKS Corp\\SOLIDWORKS\\SLDWORKS.exe",
    parentDisplay: "C:\\Program Files\\SOLIDWORKS Corp\\SOLIDWORKS",
    ext: "exe",
    score: 940,
    aliases: "sw solidworks sldworks cad",
  },
  {
    kind: "app",
    name: "Figma Desktop",
    path: "C:\\Users\\Zegel\\AppData\\Local\\Figma\\Figma.exe",
    parentDisplay: "C:\\Users\\Zegel\\AppData\\Local\\Figma",
    ext: "exe",
    score: 920,
    aliases: "figma 设计 sj",
  },
  {
    kind: "dir",
    name: "Deepseek Bar",
    path: "D:\\Agent-Studio\\Antigravity-Workspace\\Deepseek Bar",
    parentDisplay: "D:\\Agent-Studio\\Antigravity-Workspace",
    ext: "",
    score: 970,
    aliases: "deepseek bar atp 工作区 gzq",
  },
  {
    kind: "dir",
    name: "最近对照文档",
    path: "D:\\Documents\\最近对照文档",
    parentDisplay: "D:\\Documents",
    ext: "",
    score: 930,
    aliases: "zjdz zuijin duizhao wendang",
  },
  {
    kind: "dir",
    name: "Desktop",
    path: "C:\\Users\\Zegel\\Desktop",
    parentDisplay: "C:\\Users\\Zegel",
    ext: "",
    score: 910,
    aliases: "zm zhuomian desktop 桌面",
  },
  {
    kind: "dir",
    name: "Downloads",
    path: "C:\\Users\\Zegel\\Downloads",
    parentDisplay: "C:\\Users\\Zegel",
    ext: "",
    score: 905,
    aliases: "xz xiazai downloads 下载",
  },
  {
    kind: "dir",
    name: "components",
    path: "D:\\Agent-Studio\\Antigravity-Workspace\\Deepseek Bar\\apps\\desktop\\ui\\src\\components",
    parentDisplay: "Deepseek Bar\\apps\\desktop\\ui\\src",
    ext: "",
    score: 890,
    aliases: "zj components 组件",
  },
  {
    kind: "dir",
    name: "Screenshots",
    path: "C:\\Users\\Zegel\\Pictures\\Screenshots",
    parentDisplay: "C:\\Users\\Zegel\\Pictures",
    ext: "",
    score: 870,
    aliases: "jt jietu screenshots 截图",
  },
  {
    kind: "file",
    name: "DesktopBarApp.tsx",
    path: "D:\\Agent-Studio\\Antigravity-Workspace\\Deepseek Bar\\apps\\desktop\\ui\\src\\DesktopBarApp.tsx",
    parentDisplay: "Deepseek Bar\\apps\\desktop\\ui\\src",
    ext: "tsx",
    score: 965,
    aliases: "desktopbarapp tsx 主界面",
  },
  {
    kind: "file",
    name: "QuickSearchPanel.tsx",
    path: "D:\\Agent-Studio\\Antigravity-Workspace\\Deepseek Bar\\apps\\desktop\\ui\\src\\components\\QuickSearchPanel.tsx",
    parentDisplay: "Deepseek Bar\\apps\\desktop\\ui\\src\\components",
    ext: "tsx",
    score: 962,
    aliases: "quicksearchpanel listary 秒搜 ms",
  },
  {
    kind: "file",
    name: "FourSchemes.tsx",
    path: "D:\\Agent-Studio\\Antigravity-Workspace\\Deepseek Bar\\apps\\desktop\\ui\\src\\components\\FourSchemes.tsx",
    parentDisplay: "Deepseek Bar\\apps\\desktop\\ui\\src\\components",
    ext: "tsx",
    score: 955,
    aliases: "fourschemes 皮肤 主题",
  },
  {
    kind: "file",
    name: "tauriBridge.ts",
    path: "D:\\Agent-Studio\\Antigravity-Workspace\\Deepseek Bar\\apps\\desktop\\ui\\src\\tauriBridge.ts",
    parentDisplay: "Deepseek Bar\\apps\\desktop\\ui\\src",
    ext: "ts",
    score: 948,
    aliases: "tauribridge ipc bridge",
  },
  {
    kind: "file",
    name: "主界面对照清单.md",
    path: "D:\\Documents\\最近对照文档\\主界面对照清单.md",
    parentDisplay: "D:\\Documents\\最近对照文档",
    ext: "md",
    score: 935,
    aliases: "zjdz zjm dz qd markdown",
  },
  {
    kind: "file",
    name: "Cargo.toml",
    path: "D:\\Agent-Studio\\Antigravity-Workspace\\Deepseek Bar\\apps\\desktop\\src-tauri\\Cargo.toml",
    parentDisplay: "Deepseek Bar\\apps\\desktop\\src-tauri",
    ext: "toml",
    score: 915,
    aliases: "cargo rust toml",
  },
  {
    kind: "file",
    name: "季度BOM汇总.xlsx",
    path: "D:\\Documents\\季度BOM汇总.xlsx",
    parentDisplay: "D:\\Documents",
    ext: "xlsx",
    score: 895,
    aliases: "jdbom bom excel 表格 bg",
  },
  {
    kind: "file",
    name: "系统运行日志.log",
    path: "C:\\Users\\Zegel\\AppData\\Local\\Temp\\atp-runtime.log",
    parentDisplay: "C:\\Users\\Zegel\\AppData\\Local\\Temp",
    ext: "log",
    score: 880,
    aliases: "xtyxrz log 日志 rz",
  },
  {
    kind: "file",
    name: "brandThemes.ts",
    path: "D:\\Agent-Studio\\Antigravity-Workspace\\Deepseek Bar\\apps\\desktop\\ui\\src\\brandThemes.ts",
    parentDisplay: "Deepseek Bar\\apps\\desktop\\ui\\src",
    ext: "ts",
    score: 875,
    aliases: "brandthemes theme 配色",
  },
  {
    kind: "file",
    name: "package.json",
    path: "D:\\Agent-Studio\\Antigravity-Workspace\\Deepseek Bar\\package.json",
    parentDisplay: "D:\\Agent-Studio\\Antigravity-Workspace\\Deepseek Bar",
    ext: "json",
    score: 860,
    aliases: "package json npm",
  },
];

export function queryPreviewQuickSearch(
  query: string,
  opts?: {
    offset?: number;
    limit?: number;
    kind?: QuickSearchFilterKind | null;
  },
): QuickSearchPageDto {
  const limit =
    typeof opts?.limit === "number" && opts.limit > 0
      ? Math.floor(opts.limit)
      : QUICK_SEARCH_PAGE_SIZE;
  const offset =
    typeof opts?.offset === "number" && opts.offset > 0
      ? Math.floor(opts.offset)
      : 0;
  const kind = opts?.kind && opts.kind !== "all" ? opts.kind : "all";
  const tokens = query
    .trim()
    .toLowerCase()
    .split(/\s+/)
    .filter(Boolean);

  const filtered = PREVIEW_SEARCH_ITEMS.filter((item) => {
    if (kind !== "all" && item.kind !== kind) return false;
    if (tokens.length === 0) return true;
    const hay = `${item.name} ${item.path} ${item.ext} ${item.aliases}`.toLowerCase();
    return tokens.every((tok) => hay.includes(tok));
  });

  const sliced: SearchHitDto[] = filtered
    .slice(offset, offset + limit)
    .map(({ aliases: _aliases, ...hit }) => hit);

  return {
    items: sliced,
    total: filtered.length,
    offset,
    limit,
    hasMore: offset + sliced.length < filtered.length,
    engineMode: "preview",
    indexing: false,
  };
}

export function inferQuickSearchCapsuleCategory(
  kind: SearchEntryKind,
  ext?: string,
): "window" | "region" | "code" | "image" | "log" | "table" | "text" {
  if (kind === "app") return "window";
  if (kind === "dir") return "region";
  const lowExt = (ext ?? "").trim().toLowerCase().replace(/^\./, "");
  if (
    [
      "ts",
      "tsx",
      "js",
      "jsx",
      "rs",
      "py",
      "go",
      "java",
      "c",
      "cpp",
      "h",
      "cs",
      "json",
      "toml",
      "yaml",
      "yml",
      "css",
      "html",
      "sql",
      "sh",
      "ps1",
    ].includes(lowExt)
  ) {
    return "code";
  }
  if (["png", "jpg", "jpeg", "webp", "gif", "svg", "bmp", "ico"].includes(lowExt)) {
    return "image";
  }
  if (["log", "err", "trace"].includes(lowExt)) {
    return "log";
  }
  if (["xlsx", "xls", "csv", "tsv"].includes(lowExt)) {
    return "table";
  }
  return "text";
}
