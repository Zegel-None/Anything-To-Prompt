import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type FC,
  type KeyboardEvent as ReactKeyboardEvent,
  type WheelEvent as ReactWheelEvent,
} from "react";
import {
  AppWindow,
  Check,
  ChevronLeft,
  ChevronRight,
  Copy,
  CornerDownLeft,
  ExternalLink,
  FileText,
  Folder,
  FolderOpen,
  Plus,
  RefreshCw,
  Search,
  X,
} from "lucide-react";
import type {
  CompanyHarnessId,
  SchemeId,
  ThemePolarity,
} from "../commandMatrix";
import { getBrandTokens } from "../brandThemes";
import {
  isTauriRuntime,
  quickSearchOpenPath,
  quickSearchQuery,
  quickSearchRefresh,
  quickSearchStatus,
  type QuickSearchFilterKind,
  type QuickSearchPageDto,
  type SearchHitDto,
  type SearchIndexStatusDto,
} from "../tauriBridge";
import {
  QUICK_SEARCH_PAGE_SIZE,
  QUICK_SEARCH_TABS,
  clampPageIndex,
  computeTotalPages,
  formatEngineStatusLabel,
  queryPreviewQuickSearch,
  resolveQuickSearchKeyCommand,
  shouldFlipWheelPage,
} from "../quickSearchLogic";

export interface QuickSearchPanelProps {
  harness: CompanyHarnessId;
  scheme: SchemeId;
  polarity: ThemePolarity;
  compact?: boolean;
  inlineMode?: boolean;
  externalQuery?: string;
  externalKind?: QuickSearchFilterKind;
  externalPage?: number;
  externalSelectedIndex?: number;
  externalPageData?: QuickSearchPageDto;
  externalIndexStatus?: SearchIndexStatusDto | null;
  onExternalSelectIndex?: (idx: number) => void;
  onExternalSelectKind?: (kind: QuickSearchFilterKind) => void;
  onExternalGoPage?: (page: number, selectEdge?: "first" | "last") => void;
  onExternalRefresh?: () => void | Promise<void>;
  onExternalOpen?: (hit: SearchHitDto, reveal: boolean) => void | Promise<void>;
  onClose: () => void;
  onCite: (
    hit: SearchHitDto,
    opts: { keepOpen: boolean },
  ) => void | Promise<void>;
  onNotify?: (message: string) => void;
}

const DEBOUNCE_MS = 80;
const WHEEL_COOLDOWN_MS = 160;

async function copyTextToClipboard(text: string): Promise<boolean> {
  try {
    if (
      typeof navigator !== "undefined" &&
      navigator.clipboard &&
      typeof navigator.clipboard.writeText === "function"
    ) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {
    // fall through to textarea copy fallback
  }
  try {
    if (typeof document === "undefined") return false;
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.setAttribute("readonly", "");
    ta.style.position = "fixed";
    ta.style.opacity = "0";
    document.body.appendChild(ta);
    ta.select();
    const ok = document.execCommand("copy");
    document.body.removeChild(ta);
    return ok;
  } catch {
    return false;
  }
}

const HitTypeIcon: FC<{
  kind: SearchHitDto["kind"];
  accentColor: string;
  isLight: boolean;
}> = ({ kind, accentColor, isLight }) => {
  if (kind === "app") {
    return (
      <AppWindow
        className="size-4 shrink-0"
        style={{ color: accentColor }}
      />
    );
  }
  if (kind === "dir") {
    return (
      <Folder
        className="size-4 shrink-0"
        style={{ color: isLight ? "#D97706" : "#FBBF24" }}
      />
    );
  }
  return (
    <FileText
      className="size-4 shrink-0"
      style={{ color: isLight ? "#059669" : "#34D399" }}
    />
  );
};

export const QuickSearchPanel: FC<QuickSearchPanelProps> = ({
  harness,
  scheme,
  polarity,
  compact = false,
  inlineMode = false,
  externalKind,
  externalPage,
  externalSelectedIndex,
  externalPageData,
  externalIndexStatus,
  onExternalSelectIndex,
  onExternalSelectKind,
  onExternalGoPage,
  onExternalRefresh,
  onExternalOpen,
  onClose,
  onCite,
  onNotify,
}) => {
  const tauriMode = useMemo(() => isTauriRuntime(), []);
  const isLight = polarity === "light";
  const tokens = getBrandTokens(harness, scheme, polarity);

  const [query, setQuery] = useState<string>("");
  const [debouncedQuery, setDebouncedQuery] = useState<string>("");
  const [kind, setKind] = useState<QuickSearchFilterKind>("all");
  const [page, setPage] = useState<number>(0);
  const [selectedIndex, setSelectedIndex] = useState<number>(0);
  const [pageData, setPageData] = useState<QuickSearchPageDto>(() =>
    tauriMode
      ? {
          items: [],
          total: 0,
          offset: 0,
          limit: QUICK_SEARCH_PAGE_SIZE,
          hasMore: false,
          engineMode: "ntfs",
          indexing: false,
        }
      : queryPreviewQuickSearch("", {
          offset: 0,
          limit: QUICK_SEARCH_PAGE_SIZE,
          kind: "all",
        }),
  );
  const [indexStatus, setIndexStatus] = useState<SearchIndexStatusDto | null>(
    null,
  );
  const [loading, setLoading] = useState<boolean>(tauriMode);
  const [refreshing, setRefreshing] = useState<boolean>(false);
  const [refreshTick, setRefreshTick] = useState<number>(0);
  const [feedbackText, setFeedbackText] = useState<string>("");
  const [copiedPath, setCopiedPath] = useState<string | null>(null);

  const inputRef = useRef<HTMLInputElement>(null);
  const requestSeqRef = useRef<number>(0);
  const pendingSelectEdgeRef = useRef<"first" | "last">("first");
  const lastWheelFlipAtRef = useRef<number>(Number.NEGATIVE_INFINITY);
  const feedbackTimerRef = useRef<number | undefined>(undefined);

  const showFeedback = useCallback(
    (msg: string, copied?: string) => {
      setFeedbackText(msg);
      if (copied !== undefined) {
        setCopiedPath(copied);
      }
      onNotify?.(msg);
      if (feedbackTimerRef.current !== undefined) {
        window.clearTimeout(feedbackTimerRef.current);
      }
      feedbackTimerRef.current = window.setTimeout(() => {
        feedbackTimerRef.current = undefined;
        setFeedbackText("");
        setCopiedPath(null);
      }, 1800);
    },
    [onNotify],
  );

  useEffect(() => {
    return () => {
      if (feedbackTimerRef.current !== undefined) {
        window.clearTimeout(feedbackTimerRef.current);
      }
    };
  }, []);

  // Auto-focus search input when standalone panel opens
  useEffect(() => {
    if (inlineMode) return;
    const id = window.requestAnimationFrame(() => {
      inputRef.current?.focus();
    });
    return () => window.cancelAnimationFrame(id);
  }, [inlineMode]);

  // 80ms debounce for standalone search query
  useEffect(() => {
    if (inlineMode) return;
    const timer = window.setTimeout(() => {
      setDebouncedQuery(query);
    }, DEBOUNCE_MS);
    return () => window.clearTimeout(timer);
  }, [inlineMode, query]);

  // Fetch engine status on mount & after manual refresh (standalone mode)
  useEffect(() => {
    if (!tauriMode || inlineMode) return;
    let alive = true;
    void quickSearchStatus().then((st) => {
      if (alive && st) setIndexStatus(st);
    });
    return () => {
      alive = false;
    };
  }, [inlineMode, tauriMode, refreshTick]);

  // Execute paginated query in standalone mode
  useEffect(() => {
    if (inlineMode) return;
    const seq = ++requestSeqRef.current;
    const offset = page * QUICK_SEARCH_PAGE_SIZE;

    if (!tauriMode) {
      const res = queryPreviewQuickSearch(debouncedQuery, {
        offset,
        limit: QUICK_SEARCH_PAGE_SIZE,
        kind,
      });
      setPageData(res);
      setLoading(false);
      setSelectedIndex(
        pendingSelectEdgeRef.current === "last"
          ? Math.max(0, res.items.length - 1)
          : 0,
      );
      pendingSelectEdgeRef.current = "first";
      return;
    }

    setLoading(true);
    void quickSearchQuery(debouncedQuery, {
      offset,
      limit: QUICK_SEARCH_PAGE_SIZE,
      kind,
    }).then((res) => {
      if (seq !== requestSeqRef.current) return;
      setLoading(false);
      if (!res) {
        setPageData((prev) => ({
          ...prev,
          items: [],
          total: 0,
          offset,
          hasMore: false,
        }));
        setSelectedIndex(0);
        pendingSelectEdgeRef.current = "first";
        return;
      }
      setPageData(res);
      const clamped = clampPageIndex(page, res.total, QUICK_SEARCH_PAGE_SIZE);
      if (clamped !== page && res.items.length === 0 && res.total > 0) {
        setPage(clamped);
        return;
      }
      setSelectedIndex(
        pendingSelectEdgeRef.current === "last"
          ? Math.max(0, res.items.length - 1)
          : 0,
      );
      pendingSelectEdgeRef.current = "first";
    });
  }, [debouncedQuery, inlineMode, kind, page, refreshTick, tauriMode]);

  const effectiveKind = inlineMode ? (externalKind ?? kind) : kind;
  const effectivePage = inlineMode ? (externalPage ?? page) : page;
  const effectiveSelectedIndex = inlineMode
    ? (externalSelectedIndex ?? -1)
    : selectedIndex;
  const effectivePageData =
    inlineMode && externalPageData ? externalPageData : pageData;
  const effectiveIndexStatus =
    inlineMode && externalIndexStatus !== undefined
      ? externalIndexStatus
      : indexStatus;

  const items = effectivePageData.items;
  const total = effectivePageData.total;
  const totalPages = computeTotalPages(total, QUICK_SEARCH_PAGE_SIZE);
  const canGoPrev = effectivePage > 0;
  const canGoNext =
    Boolean(effectivePageData.hasMore) || effectivePage + 1 < totalPages;
  const statusLabel = formatEngineStatusLabel(
    effectiveIndexStatus,
    effectivePageData,
  );

  const focusInput = useCallback(() => {
    if (!inlineMode) {
      inputRef.current?.focus();
    }
  }, [inlineMode]);

  const handleQueryChange = useCallback((nextVal: string) => {
    setQuery(nextVal);
    pendingSelectEdgeRef.current = "first";
    setPage(0);
    setSelectedIndex(0);
  }, []);

  const handleClearQuery = useCallback(() => {
    setQuery("");
    setDebouncedQuery("");
    pendingSelectEdgeRef.current = "first";
    setPage(0);
    setSelectedIndex(0);
    focusInput();
  }, [focusInput]);

  const handleSelectKind = useCallback(
    (nextKind: QuickSearchFilterKind) => {
      if (inlineMode && onExternalSelectKind) {
        onExternalSelectKind(nextKind);
        return;
      }
      setKind(nextKind);
      pendingSelectEdgeRef.current = "first";
      setPage(0);
      setSelectedIndex(0);
      focusInput();
    },
    [focusInput, inlineMode, onExternalSelectKind],
  );

  const handleGoPage = useCallback(
    (nextPage: number, selectEdge: "first" | "last" = "first") => {
      const clamped = clampPageIndex(nextPage, total, QUICK_SEARCH_PAGE_SIZE);
      if (
        clamped === effectivePage &&
        !(nextPage > effectivePage && effectivePageData.hasMore)
      ) {
        return;
      }
      const targetPage = Math.max(
        0,
        nextPage > effectivePage && effectivePageData.hasMore ? nextPage : clamped,
      );
      if (inlineMode && onExternalGoPage) {
        onExternalGoPage(targetPage, selectEdge);
        return;
      }
      pendingSelectEdgeRef.current = selectEdge;
      setPage(targetPage);
      focusInput();
    },
    [
      effectivePage,
      effectivePageData.hasMore,
      focusInput,
      inlineMode,
      onExternalGoPage,
      total,
    ],
  );

  const handleRefreshIndex = useCallback(async () => {
    setRefreshing(true);
    if (inlineMode && onExternalRefresh) {
      await onExternalRefresh();
    } else if (tauriMode) {
      await quickSearchRefresh();
      const st = await quickSearchStatus();
      if (st) setIndexStatus(st);
    }
    if (!inlineMode) {
      setRefreshTick((n) => n + 1);
    }
    setRefreshing(false);
    showFeedback(tauriMode ? "已触发索引刷新" : "已刷新预览索引");
    focusInput();
  }, [focusInput, inlineMode, onExternalRefresh, showFeedback, tauriMode]);

  const handleCiteHit = useCallback(
    async (hit: SearchHitDto, keepOpen: boolean) => {
      await onCite(hit, { keepOpen });
      if (keepOpen) {
        showFeedback(`已连选引用「${hit.name}」`);
        focusInput();
      }
    },
    [focusInput, onCite, showFeedback],
  );

  const handleOpenHit = useCallback(
    async (hit: SearchHitDto, reveal: boolean) => {
      if (inlineMode && onExternalOpen) {
        await onExternalOpen(hit, reveal);
        return;
      }
      if (!tauriMode) {
        showFeedback(
          reveal ? `预览：在资源管理器定位 ${hit.name}` : `预览：打开 ${hit.name}`,
        );
        return;
      }
      const res = await quickSearchOpenPath(hit.path, reveal);
      if (res.ok) {
        showFeedback(reveal ? `已定位：${hit.name}` : `已打开：${hit.name}`);
        if (!reveal) {
          onClose();
        }
      } else {
        showFeedback(`打开失败：${res.error || "未知错误"}`);
      }
    },
    [inlineMode, onClose, onExternalOpen, showFeedback, tauriMode],
  );

  const handleCopyPath = useCallback(
    async (hit: SearchHitDto) => {
      const ok = await copyTextToClipboard(hit.path);
      showFeedback(
        ok ? `已复制路径：${hit.name}` : "复制路径失败",
        ok ? hit.path : undefined,
      );
      focusInput();
    },
    [focusInput, showFeedback],
  );

  const handleKeyDown = useCallback(
    (e: ReactKeyboardEvent<HTMLElement>) => {
      const nativeEvt = e.nativeEvent as KeyboardEvent;
      const cmd = resolveQuickSearchKeyCommand({
        key: e.key,
        shiftKey: e.shiftKey,
        ctrlKey: e.ctrlKey,
        metaKey: e.metaKey,
        altKey: e.altKey,
        isComposing: Boolean(nativeEvt?.isComposing),
        itemCount: items.length,
        selectedIndex: effectiveSelectedIndex,
        page: effectivePage,
        total,
        pageSize: QUICK_SEARCH_PAGE_SIZE,
        hasMore: effectivePageData.hasMore,
        activeKind: effectiveKind,
      });

      if (cmd.type === "noop") return;

      e.preventDefault();
      e.stopPropagation();

      switch (cmd.type) {
        case "close":
          onClose();
          break;
        case "select":
          if (inlineMode) {
            onExternalSelectIndex?.(cmd.index);
          } else {
            setSelectedIndex(cmd.index);
          }
          break;
        case "page":
          handleGoPage(cmd.page, cmd.selectEdge);
          break;
        case "switch-kind":
          handleSelectKind(cmd.kind);
          break;
        case "cite": {
          const hit = items[cmd.index];
          if (hit) void handleCiteHit(hit, cmd.keepOpen);
          break;
        }
        case "open": {
          const hit = items[cmd.index];
          if (hit) void handleOpenHit(hit, cmd.reveal);
          break;
        }
        case "copy-path": {
          const hit = items[cmd.index];
          if (hit) void handleCopyPath(hit);
          break;
        }
      }
    },
    [
      effectiveKind,
      effectivePage,
      effectivePageData.hasMore,
      effectiveSelectedIndex,
      handleCiteHit,
      handleCopyPath,
      handleGoPage,
      handleOpenHit,
      handleSelectKind,
      inlineMode,
      items,
      onClose,
      onExternalSelectIndex,
      total,
    ],
  );

  const handleListWheel = useCallback(
    (e: ReactWheelEvent<HTMLDivElement>) => {
      if (totalPages <= 1 && !effectivePageData.hasMore) return;
      const now = performance.now();
      const dir = shouldFlipWheelPage(
        e.deltaY,
        lastWheelFlipAtRef.current,
        now,
        WHEEL_COOLDOWN_MS,
      );
      if (dir === 0) return;
      if (dir > 0 && canGoNext) {
        e.stopPropagation();
        lastWheelFlipAtRef.current = now;
        handleGoPage(effectivePage + 1, "first");
      } else if (dir < 0 && canGoPrev) {
        e.stopPropagation();
        lastWheelFlipAtRef.current = now;
        handleGoPage(effectivePage - 1, "first");
      }
    },
    [
      canGoNext,
      canGoPrev,
      effectivePage,
      effectivePageData.hasMore,
      handleGoPage,
      totalPages,
    ],
  );

  const panelSurfaceCls =
    scheme === "liquid"
      ? isLight
        ? "liquid-panel-light rounded-[22px] text-[#0F172A]"
        : "liquid-panel-dark rounded-[22px] text-[#F8FAFC]"
      : scheme === "terminal"
        ? isLight
          ? "terminal-panel-light rounded-[4px]"
          : "terminal-panel-dark rounded-[4px]"
        : scheme === "neumorphism"
          ? isLight
            ? "neumorph-panel-light rounded-[22px]"
            : "neumorph-panel-dark rounded-[22px]"
          : scheme === "linear"
            ? isLight
              ? "rounded-xl border border-[#CDD3DE] bg-[#FAFBFD] text-[#111827] shadow-[0_22px_54px_-12px_rgba(15,23,42,0.20)]"
              : "rounded-xl border border-[#2A2F3B] bg-[#0D0F14] text-[#F3F4F6] shadow-[0_26px_64px_rgba(0,0,0,0.88)]"
            : isLight
              ? "rounded-[22px] border border-[#DDE4F0] bg-white text-[#1F1F1F] shadow-[0_22px_54px_-14px_rgba(15,23,42,0.20)]"
              : "rounded-[22px] border border-white/10 bg-[#1D2027] text-[#EEF1F6] shadow-[0_26px_64px_-12px_rgba(0,0,0,0.82)]";

  const dividerCls =
    scheme === "neumorphism"
      ? ""
      : isLight
        ? "border-black/[0.08]"
        : "border-white/[0.09]";

  const inputWrapCls =
    scheme === "neumorphism"
      ? isLight
        ? "neumorph-inset-light rounded-xl px-2.5 py-1.5"
        : "neumorph-inset-dark rounded-xl px-2.5 py-1.5"
      : scheme === "terminal"
        ? isLight
          ? "rounded-[3px] border border-[#15803D]/35 bg-white px-2.5 py-1.5"
          : "rounded-[3px] border border-[#4AF626]/35 bg-[#080C10] px-2.5 py-1.5"
        : isLight
          ? "rounded-xl border border-black/[0.08] bg-black/[0.03] px-2.5 py-1.5"
          : "rounded-xl border border-white/[0.10] bg-white/[0.05] px-2.5 py-1.5";

  const chipRadiusCls =
    scheme === "terminal"
      ? "rounded-[3px]"
      : scheme === "linear"
        ? "rounded-md"
        : "rounded-lg";

  const actionBtnIdleCls = isLight
    ? "border-black/[0.08] bg-white/80 text-[#334155] hover:bg-black/[0.06] hover:text-[#0F172A]"
    : "border-white/[0.12] bg-white/[0.07] text-[#CBD5E1] hover:bg-white/[0.14] hover:text-white";

  const mutedTextCls = isLight ? "text-[#64748B]" : "text-[#94A3B8]";

  const pageBtnCls = (disabled: boolean) =>
    `inline-flex h-6 items-center gap-0.5 border px-2 text-[11px] font-medium whitespace-nowrap transition-colors ${chipRadiusCls} ${
      disabled
        ? isLight
          ? "cursor-not-allowed border-black/[0.06] bg-black/[0.02] text-[#94A3B8] opacity-55"
          : "cursor-not-allowed border-white/[0.06] bg-white/[0.03] text-[#64748B] opacity-50"
        : isLight
          ? "border-black/[0.10] bg-white/90 text-[#1E293B] hover:bg-black/[0.06]"
          : "border-white/[0.12] bg-white/[0.07] text-[#E2E8F0] hover:bg-white/[0.14]"
    }`;

  return (
    <div
      data-atp-hit="popup"
      data-testid="quick-search-panel"
      role="dialog"
      aria-label="全盘秒搜面板"
      onMouseDown={(e) => {
        if (inlineMode) {
          // Keep focus inside the main Bar composer input while interacting with inline results
          e.preventDefault();
        }
      }}
      onKeyDown={handleKeyDown}
      style={scheme === "liquid" ? undefined : tokens.shellStyle}
      className={`animate-panel flex w-full flex-col overflow-hidden select-none ${panelSurfaceCls}`}
    >
      {/* Top brand accent hairline (omitted in Neumorphism) */}
      {scheme !== "neumorphism" && (
        <div
          aria-hidden="true"
          className="h-[2.5px] w-full shrink-0"
          style={tokens.topStripStyle}
        />
      )}

      {/* Top Header: Standalone input+tabs OR Inline compact tabs+status header */}
      <div
        className={`flex flex-col gap-2 px-3 ${
          inlineMode ? "pt-2 pb-1.5" : "pt-2.5 pb-2"
        } ${dividerCls ? `border-b ${dividerCls}` : ""}`}
      >
        {!inlineMode && (
          <div className="flex items-center gap-2">
            <div className={`flex min-w-0 flex-1 items-center gap-2 ${inputWrapCls}`}>
              <Search
                className="size-4 shrink-0"
                style={{ color: tokens.accentColor }}
              />
              <input
                ref={inputRef}
                type="text"
                data-testid="qs-search-input"
                value={query}
                onChange={(e) => handleQueryChange(e.target.value)}
                placeholder={
                  compact
                    ? "秒搜应用/文件夹/文件（支持拼音如 wx）"
                    : "Listary 全盘秒搜：输入名称或拼音首字母（如 wx、zjdz）…"
                }
                aria-label="全盘秒搜输入框"
                autoComplete="off"
                spellCheck={false}
                className={`min-w-0 flex-1 bg-transparent text-[13px] leading-5 outline-none select-text ${
                  isLight
                    ? "text-[#0F172A] placeholder:text-[#64748B]/80"
                    : "text-[#F8FAFC] placeholder:text-[#94A3B8]/80"
                }`}
              />
              {query.length > 0 && (
                <button
                  type="button"
                  data-testid="qs-clear-query"
                  onClick={handleClearQuery}
                  aria-label="清空搜索词"
                  title="清空搜索词"
                  className={`flex size-5 shrink-0 items-center justify-center rounded-full transition-colors ${
                    isLight
                      ? "text-[#64748B] hover:bg-black/[0.08] hover:text-[#0F172A]"
                      : "text-[#94A3B8] hover:bg-white/[0.12] hover:text-white"
                  }`}
                >
                  <X className="size-3.5" />
                </button>
              )}
            </div>

            {/* Engine status badge + refresh + close */}
            <div className="flex shrink-0 items-center gap-1">
              <span
                data-testid="qs-engine-status"
                style={tokens.softBadgeStyle}
                className={`inline-flex h-6 max-w-[148px] items-center truncate px-2 text-[10.5px] font-semibold whitespace-nowrap ${chipRadiusCls}`}
                title={statusLabel}
              >
                {statusLabel}
              </span>
              <button
                type="button"
                data-testid="qs-refresh-index"
                onClick={() => void handleRefreshIndex()}
                title="手动刷新全盘索引"
                aria-label="手动刷新全盘索引"
                className={`flex size-6 shrink-0 items-center justify-center border transition-colors ${chipRadiusCls} ${actionBtnIdleCls}`}
              >
                <RefreshCw
                  className={`size-3.5 ${
                    refreshing ||
                    effectivePageData.indexing ||
                    effectiveIndexStatus?.indexing
                      ? "animate-spin"
                      : ""
                  }`}
                />
              </button>
              <button
                type="button"
                onClick={onClose}
                title="关闭秒搜面板 (Esc)"
                aria-label="关闭秒搜面板"
                className={`flex size-6 shrink-0 items-center justify-center rounded-md transition-colors ${
                  isLight
                    ? "text-[#64748B] hover:bg-black/[0.06] hover:text-[#0F172A]"
                    : "text-[#94A3B8] hover:bg-white/[0.10] hover:text-white"
                }`}
              >
                <X className="size-3.5" />
              </button>
            </div>
          </div>
        )}

        {/* Listary Category Filter Tabs */}
        <div className="flex items-center justify-between gap-2">
          <div
            role="tablist"
            aria-label="秒搜分类筛选"
            className="flex flex-wrap items-center gap-1"
          >
            {QUICK_SEARCH_TABS.map((tab) => {
              const active = effectiveKind === tab.id;
              return (
                <button
                  key={tab.id}
                  type="button"
                  role="tab"
                  aria-selected={active}
                  data-testid={`qs-tab-${tab.id}`}
                  onClick={() => handleSelectKind(tab.id)}
                  style={active ? tokens.panelActiveChipStyle : undefined}
                  className={`inline-flex h-6 items-center border px-2 text-[11px] font-medium whitespace-nowrap transition-colors ${chipRadiusCls} ${
                    active
                      ? ""
                      : isLight
                        ? "border-transparent text-[#475569] hover:bg-black/[0.05] hover:text-[#0F172A]"
                        : "border-transparent text-[#94A3B8] hover:bg-white/[0.08] hover:text-white"
                  }`}
                >
                  {tab.label}
                </button>
              );
            })}
          </div>

          <div className={`flex shrink-0 items-center gap-1.5 text-[10.5px] ${mutedTextCls}`}>
            {feedbackText ? (
              <span
                data-testid="qs-feedback"
                style={{ color: tokens.accentColor }}
                className="max-w-[160px] truncate font-medium"
              >
                {feedbackText}
              </span>
            ) : !inlineMode ? (
              <span className="whitespace-nowrap opacity-80">
                <kbd className="font-mono text-[10px]">Tab</kbd> 切分类
              </span>
            ) : null}

            {inlineMode && (
              <>
                <span
                  data-testid="qs-engine-status"
                  style={tokens.softBadgeStyle}
                  className={`inline-flex h-6 max-w-[140px] items-center truncate px-2 text-[10.5px] font-semibold whitespace-nowrap ${chipRadiusCls}`}
                  title={statusLabel}
                >
                  {statusLabel}
                </span>
                <button
                  type="button"
                  data-testid="qs-refresh-index"
                  onClick={() => void handleRefreshIndex()}
                  title="手动刷新全盘索引"
                  aria-label="手动刷新全盘索引"
                  className={`flex size-6 shrink-0 items-center justify-center border transition-colors ${chipRadiusCls} ${actionBtnIdleCls}`}
                >
                  <RefreshCw
                    className={`size-3.5 ${
                      refreshing ||
                      effectivePageData.indexing ||
                      effectiveIndexStatus?.indexing
                        ? "animate-spin"
                        : ""
                    }`}
                  />
                </button>
                <button
                  type="button"
                  onClick={onClose}
                  title="收起当前匹配列表 (Esc)"
                  aria-label="收起匹配列表"
                  className={`flex size-6 shrink-0 items-center justify-center rounded-md transition-colors ${
                    isLight
                      ? "text-[#64748B] hover:bg-black/[0.06] hover:text-[#0F172A]"
                      : "text-[#94A3B8] hover:bg-white/[0.10] hover:text-white"
                  }`}
                >
                  <X className="size-3.5" />
                </button>
              </>
            )}
          </div>
        </div>
      </div>

      {/* Paginated Results List (8 items per page + wheel page flip) */}
      <div
        data-testid="qs-result-list"
        role="listbox"
        aria-label="秒搜结果列表"
        onWheel={handleListWheel}
        className={`flex ${inlineMode ? "max-h-[380px]" : "min-h-[268px]"} flex-col gap-0.5 px-2 py-1.5 ${
          isLight ? "atp-scroll-light" : "atp-scroll-dark"
        }`}
      >
        {!inlineMode && loading && items.length === 0 ? (
          <div className={`my-auto flex flex-col items-center gap-1.5 py-8 text-xs ${mutedTextCls}`}>
            <RefreshCw className="size-4 animate-spin" style={{ color: tokens.accentColor }} />
            <span>正在检索全盘索引…</span>
          </div>
        ) : !inlineMode && items.length === 0 ? (
          <div className={`my-auto flex flex-col items-center gap-1.5 py-8 text-center text-xs ${mutedTextCls}`}>
            <Search className="size-4 opacity-60" />
            <p className="font-medium">
              {effectivePageData.indexing || effectiveIndexStatus?.indexing
                ? "索引正在构建中，稍候自动就绪…"
                : !debouncedQuery.trim() && tauriMode
                  ? "输入关键词或拼音首字母（如 wx、zjdz）开始全盘秒搜 · 支持滚轮 / PgDn 翻页"
                  : "未找到匹配的应用、文件夹或文件"}
            </p>
            <p className="text-[11px] opacity-80">
              {!debouncedQuery.trim() && tauriMode
                ? "Enter 引用 · Shift+Enter 连续引用 · Ctrl+Enter 打开 · Alt+Enter 定位目录"
                : "尝试更短的关键词、拼音首字母，或按 Tab 切换全部分类"}
            </p>
          </div>
        ) : inlineMode && items.length === 0 ? (
          effectiveKind === "all" ? (
            <div
              data-testid="qs-inline-switching-kind"
              className={`flex items-center justify-center gap-1.5 py-4 text-center text-xs ${mutedTextCls}`}
            >
              <span>正在切换分类…</span>
            </div>
          ) : (
            <div
              data-testid="qs-inline-empty-kind"
              className={`flex items-center justify-center gap-1.5 py-4 text-center text-xs ${mutedTextCls}`}
            >
              <span>
                当前「
                {QUICK_SEARCH_TABS.find((t) => t.id === effectiveKind)?.label ??
                  "当前"}
                」分类无匹配 · 按{" "}
                <kbd className="font-mono text-[10.5px]">Tab</kbd>{" "}
                切换其他分类或回「全部」
              </span>
            </div>
          )
        ) : (
          items.map((hit, idx) => {
            const isSelected = idx === effectiveSelectedIndex;
            const isCopied = copiedPath === hit.path;
            const extLabel = hit.ext ? hit.ext.replace(/^\./, "").toUpperCase() : "";

            return (
              <div
                key={`${hit.kind}:${hit.path}`}
                role="option"
                aria-selected={isSelected}
                data-testid={`qs-hit-row-${idx}`}
                onMouseEnter={() => {
                  if (inlineMode) {
                    onExternalSelectIndex?.(idx);
                  } else {
                    setSelectedIndex(idx);
                  }
                }}
                onClick={() => void handleCiteHit(hit, false)}
                style={isSelected ? tokens.panelActiveRowStyle : undefined}
                className={`group flex min-h-[42px] cursor-pointer items-center gap-2 px-2.5 py-1.5 transition-colors ${chipRadiusCls} ${
                  isSelected
                    ? ""
                    : isLight
                      ? "hover:bg-black/[0.04]"
                      : "hover:bg-white/[0.06]"
                }`}
              >
                {/* Type icon */}
                <HitTypeIcon
                  kind={hit.kind}
                  accentColor={tokens.accentColor}
                  isLight={isLight}
                />

                {/* Name + extension pill + parent path */}
                <div className="flex min-w-0 flex-1 flex-col">
                  <div className="flex min-w-0 items-center gap-1.5">
                    <span className="truncate text-[12.5px] font-semibold leading-tight">
                      {hit.name}
                    </span>
                    {extLabel && (
                      <span
                        className={`shrink-0 rounded px-1 py-0.5 font-mono text-[9.5px] font-semibold leading-none ${
                          isLight
                            ? "bg-black/[0.06] text-[#475569]"
                            : "bg-white/[0.10] text-[#CBD5E1]"
                        }`}
                      >
                        {extLabel}
                      </span>
                    )}
                  </div>
                  <span
                    className={`truncate text-[10.5px] leading-tight ${
                      isSelected ? "opacity-85" : mutedTextCls
                    }`}
                    title={hit.path}
                  >
                    {hit.parentDisplay || hit.path}
                  </span>
                </div>

                {/* Quick action buttons (visible on active/hovered row) */}
                <div
                  className={`flex shrink-0 items-center gap-1 transition-opacity ${
                    isSelected
                      ? "opacity-100"
                      : "opacity-0 group-hover:opacity-100"
                  }`}
                >
                  <button
                    type="button"
                    onClick={(e) => {
                      e.stopPropagation();
                      void handleCiteHit(hit, false);
                    }}
                    style={tokens.panelActiveChipStyle}
                    title="引用并关闭 (Enter)"
                    className={`inline-flex h-6 items-center gap-0.5 border px-1.5 text-[10.5px] font-semibold whitespace-nowrap ${chipRadiusCls}`}
                  >
                    <span>引用</span>
                    <CornerDownLeft className="size-2.5" />
                  </button>

                  <button
                    type="button"
                    onClick={(e) => {
                      e.stopPropagation();
                      void handleCiteHit(hit, true);
                    }}
                    title="连续引用多条保持打开 (Shift+Enter)"
                    className={`inline-flex h-6 items-center gap-0.5 border px-1.5 text-[10.5px] font-medium whitespace-nowrap transition-colors ${chipRadiusCls} ${actionBtnIdleCls}`}
                  >
                    <Plus className="size-2.5" />
                    {!compact && <span>连选</span>}
                  </button>

                  <button
                    type="button"
                    onClick={(e) => {
                      e.stopPropagation();
                      void handleOpenHit(hit, false);
                    }}
                    title="直接打开 (Ctrl+Enter)"
                    aria-label={`打开 ${hit.name}`}
                    className={`inline-flex h-6 items-center gap-0.5 border px-1.5 text-[10.5px] font-medium whitespace-nowrap transition-colors ${chipRadiusCls} ${actionBtnIdleCls}`}
                  >
                    <ExternalLink className="size-3" />
                    {!compact && <span>打开</span>}
                  </button>

                  <button
                    type="button"
                    onClick={(e) => {
                      e.stopPropagation();
                      void handleOpenHit(hit, true);
                    }}
                    title="在资源管理器中定位目录 (Alt+Enter)"
                    aria-label={`定位目录 ${hit.name}`}
                    className={`flex size-6 items-center justify-center border transition-colors ${chipRadiusCls} ${actionBtnIdleCls}`}
                  >
                    <FolderOpen className="size-3" />
                  </button>

                  <button
                    type="button"
                    onClick={(e) => {
                      e.stopPropagation();
                      void handleCopyPath(hit);
                    }}
                    title="复制完整路径 (Ctrl+Shift+C)"
                    aria-label={`复制路径 ${hit.name}`}
                    className={`flex size-6 items-center justify-center border transition-colors ${chipRadiusCls} ${actionBtnIdleCls}`}
                  >
                    {isCopied ? (
                      <Check className="size-3 text-emerald-500" />
                    ) : (
                      <Copy className="size-3" />
                    )}
                  </button>
                </div>
              </div>
            );
          })
        )}
      </div>

      {/* Bottom Footer: Shortcut Hints (left) + Explicit Pagination Bar (right) */}
      <div
        className={`flex flex-wrap items-center justify-between gap-2 px-3 py-2 text-[10.5px] ${
          dividerCls ? `border-t ${dividerCls}` : ""
        }`}
      >
        <div
          className={`flex min-w-0 flex-wrap items-center gap-x-2 gap-y-0.5 ${mutedTextCls}`}
        >
          {inlineMode ? (
            <>
              <span className="whitespace-nowrap">Tab切分类</span>
              <span className="whitespace-nowrap">↓选 · 点击/↵引用</span>
              {!compact && (
                <>
                  <span className="whitespace-nowrap">Ctrl+↵打开</span>
                  <span className="whitespace-nowrap">Alt+↵定位</span>
                  <span className="whitespace-nowrap">Esc收起</span>
                </>
              )}
            </>
          ) : (
            <>
              <span className="whitespace-nowrap">↑↓ 跨页</span>
              <span className="whitespace-nowrap">↵ 引用</span>
              {!compact && (
                <>
                  <span className="whitespace-nowrap">Shift+↵ 连选</span>
                  <span className="whitespace-nowrap">Ctrl+↵ 打开</span>
                  <span className="whitespace-nowrap">Alt+↵ 定位</span>
                  <span className="whitespace-nowrap">滚轮翻页</span>
                </>
              )}
            </>
          )}
        </div>

        <div className="flex shrink-0 items-center gap-1.5">
          <button
            type="button"
            data-testid="qs-prev-page"
            disabled={!canGoPrev}
            onClick={() => handleGoPage(effectivePage - 1, "first")}
            className={pageBtnCls(!canGoPrev)}
          >
            <ChevronLeft className="size-3" />
            <span>上一页</span>
          </button>

          <span
            data-testid="qs-page-info"
            className={`px-1 font-mono text-[11px] font-medium whitespace-nowrap ${
              isLight ? "text-[#334155]" : "text-[#CBD5E1]"
            }`}
          >
            第 {effectivePage + 1} / {totalPages} 页 · 共 {total} 项
          </span>

          <button
            type="button"
            data-testid="qs-next-page"
            disabled={!canGoNext}
            onClick={() => handleGoPage(effectivePage + 1, "first")}
            className={pageBtnCls(!canGoNext)}
          >
            <span>下一页</span>
            <ChevronRight className="size-3" />
          </button>
        </div>
      </div>
    </div>
  );
};
