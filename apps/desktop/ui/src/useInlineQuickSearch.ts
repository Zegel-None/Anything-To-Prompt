import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type CompositionEvent as ReactCompositionEvent,
  type KeyboardEvent as ReactKeyboardEvent,
} from "react";
import { useAui, useAuiState } from "@assistant-ui/react";
import {
  INLINE_QUICK_SEARCH_DEBOUNCE_MS,
  QUICK_SEARCH_PAGE_SIZE,
  clampPageIndex,
  isPrunedByDeadPrefix,
  normalizeInlineSearchQuery,
  queryPreviewQuickSearch,
  resolveInlineQuickSearchKeyCommand,
  shouldResetInlineKindOnQueryChange,
  shouldShowInlineQuickSearch,
} from "./quickSearchLogic";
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
} from "./tauriBridge";

const EMPTY_SEARCH_PAGE: QuickSearchPageDto = {
  items: [],
  total: 0,
  offset: 0,
  limit: QUICK_SEARCH_PAGE_SIZE,
  hasMore: false,
  engineMode: "ntfs",
  indexing: false,
};

interface DeadPrefixEntry {
  prefix: string;
  kind: QuickSearchFilterKind;
  entryCount: number;
  engineMode: string;
}

async function copyTextFallback(text: string): Promise<boolean> {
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
    // fall through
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

export interface UseInlineQuickSearchOptions {
  suppressed: boolean;
  onVisibleChange?: (visible: boolean) => void;
  onCite?: (
    hit: SearchHitDto,
    opts: { keepOpen: boolean },
  ) => void | Promise<void>;
  onNotify?: (message: string) => void;
}

export function useInlineQuickSearch({
  suppressed,
  onVisibleChange,
  onCite,
  onNotify,
}: UseInlineQuickSearchOptions) {
  const tauriMode = useMemo(() => isTauriRuntime(), []);
  const aui = useAui();
  const composerText = useAuiState((s) => s.composer.text);
  const normalizedQuery = useMemo(
    () => normalizeInlineSearchQuery(composerText),
    [composerText],
  );

  const [kind, setKind] = useState<QuickSearchFilterKind>("all");
  const [kindPinnedQuery, setKindPinnedQuery] = useState<string | null>(null);
  const [kindSwitching, setKindSwitching] = useState<boolean>(false);
  const [page, setPage] = useState<number>(0);
  const [selectedIndex, setSelectedIndex] = useState<number>(-1);
  const [dismissedQuery, setDismissedQuery] = useState<string | null>(null);
  const [pageData, setPageData] = useState<QuickSearchPageDto>(EMPTY_SEARCH_PAGE);
  const [indexStatus, setIndexStatus] = useState<SearchIndexStatusDto | null>(null);
  const [refreshTick, setRefreshTick] = useState<number>(0);
  const [composeTick, setComposeTick] = useState<number>(0);

  const kindRef = useRef<QuickSearchFilterKind>(kind);
  kindRef.current = kind;
  const isComposingRef = useRef<boolean>(false);
  const requestSeqRef = useRef<number>(0);
  const pendingSelectEdgeRef = useRef<"none" | "first" | "last">("none");
  const deadPrefixRef = useRef<DeadPrefixEntry | null>(null);
  const indexStatusRef = useRef<SearchIndexStatusDto | null>(indexStatus);
  indexStatusRef.current = indexStatus;
  const pageDataRef = useRef<QuickSearchPageDto>(pageData);
  pageDataRef.current = pageData;
  const dismissedQueryRef = useRef<string | null>(dismissedQuery);
  dismissedQueryRef.current = dismissedQuery;
  const prevQueryRef = useRef<string | null>(normalizedQuery);

  // Reset pagination, stale kind filter & dismissal immediately when user edits the query text
  useEffect(() => {
    if (prevQueryRef.current !== normalizedQuery) {
      const prevQuery = prevQueryRef.current;
      prevQueryRef.current = normalizedQuery;
      pendingSelectEdgeRef.current = "none";
      setPage(0);
      setSelectedIndex(-1);
      if (normalizedQuery === null) {
        isComposingRef.current = false;
        setKindSwitching(false);
      }
      if (
        shouldResetInlineKindOnQueryChange({
          prevQuery,
          nextQuery: normalizedQuery,
          activeKind: kindRef.current,
          prevItemCount: pageDataRef.current.items.length,
        })
      ) {
        deadPrefixRef.current = null;
        setKind("all");
        setKindPinnedQuery(null);
        setKindSwitching(false);
      }
      if (dismissedQueryRef.current !== null && normalizedQuery !== dismissedQueryRef.current) {
        dismissedQueryRef.current = null;
        setDismissedQuery(null);
      }
    }
  }, [normalizedQuery]);

  // Fetch initial index status (and refresh when triggered manually or after indexing)
  useEffect(() => {
    if (!tauriMode) return;
    let alive = true;
    void quickSearchStatus().then((st) => {
      if (!alive || !st) return;
      const prevCount = indexStatusRef.current?.entryCount ?? 0;
      setIndexStatus(st);
      if (st.entryCount > prevCount) {
        deadPrefixRef.current = null;
      }
    });
    return () => {
      alive = false;
    };
  }, [tauriMode, refreshTick]);

  // While background Tier 2 NTFS indexing is running and user has an active query, poll once to pick up new hits
  useEffect(() => {
    if (!tauriMode || suppressed || normalizedQuery === null) return;
    if (!pageData.indexing && !indexStatus?.indexing) return;
    const timer = window.setTimeout(() => {
      deadPrefixRef.current = null;
      setRefreshTick((n) => n + 1);
    }, 800);
    return () => window.clearTimeout(timer);
  }, [indexStatus?.indexing, normalizedQuery, pageData.indexing, suppressed, tauriMode]);

  // Auto-query when composer text matches quick-search criteria; vanish immediately when 0 hits
  useEffect(() => {
    const seq = ++requestSeqRef.current;

    if (suppressed || normalizedQuery === null) {
      isComposingRef.current = false;
      setKindSwitching(false);
      if (normalizedQuery === null) {
        deadPrefixRef.current = null;
      }
      if (kindRef.current !== "all") {
        deadPrefixRef.current = null;
        setKind("all");
        setKindPinnedQuery(null);
      }
      setPageData((prev) => (prev.items.length === 0 ? prev : EMPTY_SEARCH_PAGE));
      setSelectedIndex(-1);
      return;
    }

    if (dismissedQueryRef.current === normalizedQuery) {
      return;
    }

    if (isComposingRef.current) {
      return;
    }

    const dp = deadPrefixRef.current;
    const curCount = indexStatusRef.current?.entryCount ?? 0;
    if (
      dp &&
      dp.kind === kind &&
      dp.entryCount === curCount &&
      dp.engineMode === pageDataRef.current.engineMode &&
      page === 0 &&
      isPrunedByDeadPrefix(normalizedQuery, dp.prefix)
    ) {
      setKindSwitching(false);
      setPageData((prev) =>
        prev.items.length === 0 && prev.total === 0
          ? prev
          : { ...prev, items: [], total: 0, offset: 0, hasMore: false },
      );
      setSelectedIndex(-1);
      return;
    }

    const offset = page * QUICK_SEARCH_PAGE_SIZE;
    const executeQuery = () => {
      if (seq !== requestSeqRef.current) return;

      if (!tauriMode) {
        const res = queryPreviewQuickSearch(normalizedQuery, {
          offset,
          limit: QUICK_SEARCH_PAGE_SIZE,
          kind,
        });
        if (res.items.length === 0 && page === 0) {
          deadPrefixRef.current = {
            prefix: normalizedQuery,
            kind,
            entryCount: 0,
            engineMode: res.engineMode,
          };
        } else if (res.items.length > 0) {
          deadPrefixRef.current = null;
        }
        setKindSwitching(false);
        setPageData(res);
        setSelectedIndex(
          pendingSelectEdgeRef.current === "last"
            ? Math.max(0, res.items.length - 1)
            : pendingSelectEdgeRef.current === "first" && res.items.length > 0
              ? 0
              : -1,
        );
        pendingSelectEdgeRef.current = "none";
        return;
      }

      void quickSearchQuery(normalizedQuery, {
        offset,
        limit: QUICK_SEARCH_PAGE_SIZE,
        kind,
      }).then((res) => {
        if (seq !== requestSeqRef.current) return;
        if (!res || res.items.length === 0) {
          const fallbackPage: QuickSearchPageDto = res ?? {
            ...EMPTY_SEARCH_PAGE,
            offset,
          };
          const clamped = res ? clampPageIndex(page, res.total, QUICK_SEARCH_PAGE_SIZE) : 0;
          if (res && clamped !== page && res.total > 0) {
            setPage(clamped);
            return;
          }
          if (page === 0 && !fallbackPage.indexing) {
            deadPrefixRef.current = {
              prefix: normalizedQuery,
              kind,
              entryCount: indexStatusRef.current?.entryCount ?? 0,
              engineMode: fallbackPage.engineMode,
            };
          }
          setKindSwitching(false);
          setPageData(fallbackPage);
          setSelectedIndex(-1);
          pendingSelectEdgeRef.current = "none";
          return;
        }

        deadPrefixRef.current = null;
        setKindSwitching(false);
        setPageData(res);
        setSelectedIndex(
          pendingSelectEdgeRef.current === "last"
            ? Math.max(0, res.items.length - 1)
            : pendingSelectEdgeRef.current === "first"
              ? 0
              : -1,
        );
        pendingSelectEdgeRef.current = "none";
      });
    };

    const delayMs = tauriMode ? INLINE_QUICK_SEARCH_DEBOUNCE_MS : 16;
    const timer = window.setTimeout(executeQuery, delayMs);
    return () => window.clearTimeout(timer);
  }, [composeTick, dismissedQuery, kind, normalizedQuery, page, refreshTick, suppressed, tauriMode]);

  const visible = shouldShowInlineQuickSearch({
    normalizedQuery,
    dismissedQuery,
    itemCount: pageData.items.length,
    suppressed,
    activeKind: kind,
    kindPinnedQuery,
    isTabSwitching: kindSwitching,
  });

  useEffect(() => {
    onVisibleChange?.(visible);
  }, [onVisibleChange, visible]);

  const dismiss = useCallback(() => {
    isComposingRef.current = false;
    deadPrefixRef.current = null;
    if (normalizedQuery !== null) {
      dismissedQueryRef.current = normalizedQuery;
      setDismissedQuery(normalizedQuery);
    }
    setKind("all");
    setKindPinnedQuery(null);
    setKindSwitching(false);
    setSelectedIndex(-1);
  }, [normalizedQuery]);

  const handleSelectKind = useCallback(
    (nextKind: QuickSearchFilterKind) => {
      deadPrefixRef.current = null;
      pendingSelectEdgeRef.current = "none";
      setKind(nextKind);
      setKindPinnedQuery(nextKind === "all" ? null : normalizedQuery);
      setKindSwitching(true);
      setPage(0);
      setSelectedIndex(-1);
    },
    [normalizedQuery],
  );

  const handleGoPage = useCallback(
    (nextPage: number, selectEdge: "first" | "last" = "first") => {
      pendingSelectEdgeRef.current = selectEdge;
      setPage(Math.max(0, nextPage));
    },
    [],
  );

  const handleRefreshIndex = useCallback(async () => {
    deadPrefixRef.current = null;
    if (tauriMode) {
      await quickSearchRefresh();
      const st = await quickSearchStatus();
      if (st) setIndexStatus(st);
    }
    setRefreshTick((n) => n + 1);
  }, [tauriMode]);

  const handleCite = useCallback(
    async (hit: SearchHitDto, opts: { keepOpen: boolean }) => {
      if (onCite) {
        await onCite(hit, opts);
      }
      if (!opts.keepOpen) {
        isComposingRef.current = false;
        deadPrefixRef.current = null;
        setKind("all");
        setKindPinnedQuery(null);
        setKindSwitching(false);
        dismissedQueryRef.current = null;
        setDismissedQuery(null);
        setSelectedIndex(-1);
        setPageData(EMPTY_SEARCH_PAGE);
        try {
          aui.composer.setText("");
        } catch {
          // ignore if composer already unmounted
        }
      }
    },
    [aui, onCite],
  );

  const handleOpenHit = useCallback(
    async (hit: SearchHitDto, reveal: boolean) => {
      if (!tauriMode) {
        onNotify?.(
          reveal ? `预览：在资源管理器定位 ${hit.name}` : `预览：打开 ${hit.name}`,
        );
        return;
      }
      const res = await quickSearchOpenPath(hit.path, reveal);
      if (res.ok) {
        onNotify?.(reveal ? `已定位：${hit.name}` : `已打开：${hit.name}`);
        if (!reveal) {
          isComposingRef.current = false;
          deadPrefixRef.current = null;
          setKind("all");
          setKindPinnedQuery(null);
          setKindSwitching(false);
          setDismissedQuery(null);
          setSelectedIndex(-1);
          setPageData(EMPTY_SEARCH_PAGE);
          try {
            aui.composer.setText("");
          } catch {
            // ignore
          }
        }
      } else {
        onNotify?.(`打开失败：${res.error || "未知错误"}`);
      }
    },
    [aui, onNotify, tauriMode],
  );

  const onComposerCompositionStart = useCallback(
    (_e: ReactCompositionEvent<HTMLElement>) => {
      isComposingRef.current = true;
    },
    [],
  );

  const onComposerCompositionEnd = useCallback(
    (_e: ReactCompositionEvent<HTMLElement>) => {
      isComposingRef.current = false;
      setComposeTick((n) => n + 1);
    },
    [],
  );

  const onComposerKeyDown = useCallback(
    (e: ReactKeyboardEvent<HTMLElement>) => {
      const nativeEvt = e.nativeEvent as KeyboardEvent;
      if (
        !nativeEvt?.isComposing &&
        e.key !== "Process" &&
        nativeEvt?.keyCode !== 229 &&
        isComposingRef.current
      ) {
        isComposingRef.current = false;
        setComposeTick((n) => n + 1);
      }
      if (!visible) return;
      const cmd = resolveInlineQuickSearchKeyCommand({
        key: e.key,
        shiftKey: e.shiftKey,
        ctrlKey: e.ctrlKey,
        metaKey: e.metaKey,
        altKey: e.altKey,
        isComposing: Boolean(nativeEvt?.isComposing || isComposingRef.current),
        itemCount: pageData.items.length,
        selectedIndex,
        page,
        total: pageData.total,
        pageSize: QUICK_SEARCH_PAGE_SIZE,
        hasMore: pageData.hasMore,
        activeKind: kind,
      });
      if (cmd.type === "noop") return;

      e.preventDefault();
      e.stopPropagation();

      switch (cmd.type) {
        case "close":
          dismiss();
          break;
        case "select":
          setSelectedIndex(cmd.index);
          break;
        case "unselect":
          setSelectedIndex(-1);
          break;
        case "page":
          handleGoPage(cmd.page, cmd.selectEdge);
          break;
        case "switch-kind":
          handleSelectKind(cmd.kind);
          break;
        case "cite": {
          const hit = pageData.items[cmd.index];
          if (hit) void handleCite(hit, { keepOpen: cmd.keepOpen });
          break;
        }
        case "open": {
          const hit = pageData.items[cmd.index];
          if (hit) void handleOpenHit(hit, cmd.reveal);
          break;
        }
        case "copy-path": {
          const hit = pageData.items[cmd.index];
          if (hit) {
            void copyTextFallback(hit.path).then((ok) => {
              onNotify?.(ok ? `已复制路径：${hit.name}` : "复制路径失败");
            });
          }
          break;
        }
      }
    },
    [
      dismiss,
      handleCite,
      handleGoPage,
      handleOpenHit,
      handleSelectKind,
      kind,
      onNotify,
      page,
      pageData.hasMore,
      pageData.items,
      pageData.total,
      selectedIndex,
      visible,
    ],
  );

  return {
    visible,
    normalizedQuery,
    kind,
    page,
    selectedIndex,
    pageData,
    indexStatus,
    setSelectedIndex,
    handleSelectKind,
    handleGoPage,
    handleRefreshIndex,
    handleCite,
    handleOpenHit,
    dismiss,
    onComposerKeyDown,
    onComposerCompositionStart,
    onComposerCompositionEnd,
  };
}
