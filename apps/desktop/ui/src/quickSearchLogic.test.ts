import test from "node:test";
import assert from "node:assert/strict";
import * as React from "react";
import { renderToStaticMarkup } from "react-dom/server";
import type { SchemeId, ThemePolarity } from "./commandMatrix";
import { QuickSearchPanel } from "./components/QuickSearchPanel";
import {
  QUICK_SEARCH_PAGE_SIZE,
  QUICK_SEARCH_TABS,
  buildFallbackQuickSearchCapsule,
  clampPageIndex,
  computeTotalPages,
  cycleQuickSearchTab,
  formatEngineStatusLabel,
  inferQuickSearchCapsuleCategory,
  queryPreviewQuickSearch,
  resolveQuickSearchKeyCommand,
  shouldFlipWheelPage,
} from "./quickSearchLogic";

test("constants expose 8-item page size and all four Listary tabs in order", () => {
  assert.equal(QUICK_SEARCH_PAGE_SIZE, 8);
  assert.deepEqual(
    QUICK_SEARCH_TABS.map((t) => [t.id, t.label]),
    [
      ["all", "全部"],
      ["app", "应用"],
      ["dir", "文件夹"],
      ["file", "文件"],
    ],
  );
});

test("computeTotalPages and clampPageIndex handle boundaries and invalid numbers safely", () => {
  assert.equal(computeTotalPages(0, 8), 1);
  assert.equal(computeTotalPages(-5, 8), 1);
  assert.equal(computeTotalPages(1, 8), 1);
  assert.equal(computeTotalPages(8, 8), 1);
  assert.equal(computeTotalPages(9, 8), 2);
  assert.equal(computeTotalPages(24, 8), 3);
  assert.equal(computeTotalPages(25, 8), 4);
  assert.equal(computeTotalPages(16, 0), 2);
  assert.equal(computeTotalPages(Number.NaN, 8), 1);

  assert.equal(clampPageIndex(-2, 20, 8), 0);
  assert.equal(clampPageIndex(0, 20, 8), 0);
  assert.equal(clampPageIndex(2, 20, 8), 2);
  assert.equal(clampPageIndex(9, 20, 8), 2);
  assert.equal(clampPageIndex(3, 0, 8), 0);
  assert.equal(clampPageIndex(Number.NaN, 20, 8), 0);
});

test("ArrowDown and ArrowUp move within page and auto-flip across pages", () => {
  // Move down inside page
  assert.deepEqual(
    resolveQuickSearchKeyCommand({
      key: "ArrowDown",
      itemCount: 8,
      selectedIndex: 2,
      page: 0,
      total: 20,
      hasMore: true,
      activeKind: "all",
    }),
    { type: "select", index: 3 },
  );

  // Reach last row with hasMore -> auto-flip to next page and select first row
  assert.deepEqual(
    resolveQuickSearchKeyCommand({
      key: "ArrowDown",
      itemCount: 8,
      selectedIndex: 7,
      page: 0,
      total: 20,
      hasMore: true,
      activeKind: "all",
    }),
    { type: "page", page: 1, selectEdge: "first" },
  );

  // Reach last row on final page -> noop
  assert.deepEqual(
    resolveQuickSearchKeyCommand({
      key: "ArrowDown",
      itemCount: 4,
      selectedIndex: 3,
      page: 2,
      total: 20,
      hasMore: false,
      activeKind: "all",
    }),
    { type: "noop" },
  );

  // Move up inside page
  assert.deepEqual(
    resolveQuickSearchKeyCommand({
      key: "ArrowUp",
      itemCount: 8,
      selectedIndex: 4,
      page: 1,
      total: 20,
      hasMore: true,
      activeKind: "all",
    }),
    { type: "select", index: 3 },
  );

  // Reach top row on page > 0 -> auto-flip to previous page and select last row
  assert.deepEqual(
    resolveQuickSearchKeyCommand({
      key: "ArrowUp",
      itemCount: 8,
      selectedIndex: 0,
      page: 1,
      total: 20,
      hasMore: true,
      activeKind: "all",
    }),
    { type: "page", page: 0, selectEdge: "last" },
  );

  // Top row on page 0 -> noop
  assert.deepEqual(
    resolveQuickSearchKeyCommand({
      key: "ArrowUp",
      itemCount: 8,
      selectedIndex: 0,
      page: 0,
      total: 20,
      hasMore: true,
      activeKind: "all",
    }),
    { type: "noop" },
  );
});

test("PageDown and PageUp jump full pages and respect page bounds", () => {
  assert.deepEqual(
    resolveQuickSearchKeyCommand({
      key: "PageDown",
      itemCount: 8,
      selectedIndex: 3,
      page: 0,
      total: 25,
      hasMore: true,
      activeKind: "all",
    }),
    { type: "page", page: 1, selectEdge: "first" },
  );

  assert.deepEqual(
    resolveQuickSearchKeyCommand({
      key: "PageDown",
      itemCount: 1,
      selectedIndex: 0,
      page: 3,
      total: 25,
      hasMore: false,
      activeKind: "all",
    }),
    { type: "noop" },
  );

  assert.deepEqual(
    resolveQuickSearchKeyCommand({
      key: "PageUp",
      itemCount: 8,
      selectedIndex: 5,
      page: 2,
      total: 25,
      hasMore: true,
      activeKind: "all",
    }),
    { type: "page", page: 1, selectEdge: "first" },
  );

  assert.deepEqual(
    resolveQuickSearchKeyCommand({
      key: "PageUp",
      itemCount: 8,
      selectedIndex: 0,
      page: 0,
      total: 25,
      hasMore: true,
      activeKind: "all",
    }),
    { type: "noop" },
  );
});

test("Tab and Shift+Tab cycle category filters cleanly in both directions", () => {
  assert.equal(cycleQuickSearchTab("all", 1), "app");
  assert.equal(cycleQuickSearchTab("app", 1), "dir");
  assert.equal(cycleQuickSearchTab("dir", 1), "file");
  assert.equal(cycleQuickSearchTab("file", 1), "all");

  assert.equal(cycleQuickSearchTab("all", -1), "file");
  assert.equal(cycleQuickSearchTab("file", -1), "dir");

  assert.deepEqual(
    resolveQuickSearchKeyCommand({
      key: "Tab",
      itemCount: 8,
      selectedIndex: 2,
      page: 1,
      total: 18,
      activeKind: "app",
    }),
    { type: "switch-kind", kind: "dir" },
  );

  assert.deepEqual(
    resolveQuickSearchKeyCommand({
      key: "Tab",
      shiftKey: true,
      itemCount: 8,
      selectedIndex: 2,
      page: 1,
      total: 18,
      activeKind: "all",
    }),
    { type: "switch-kind", kind: "file" },
  );
});

test("Enter modifiers, Ctrl+Shift+C, Escape, and IME composition resolve accurately", () => {
  const base = {
    itemCount: 5,
    selectedIndex: 2,
    page: 0,
    total: 5,
    hasMore: false,
    activeKind: "all" as const,
  };

  assert.deepEqual(
    resolveQuickSearchKeyCommand({ ...base, key: "Enter" }),
    { type: "cite", index: 2, keepOpen: false },
  );
  assert.deepEqual(
    resolveQuickSearchKeyCommand({ ...base, key: "Enter", shiftKey: true }),
    { type: "cite", index: 2, keepOpen: true },
  );
  assert.deepEqual(
    resolveQuickSearchKeyCommand({ ...base, key: "Enter", ctrlKey: true }),
    { type: "open", index: 2, reveal: false },
  );
  assert.deepEqual(
    resolveQuickSearchKeyCommand({ ...base, key: "Enter", metaKey: true }),
    { type: "open", index: 2, reveal: false },
  );
  assert.deepEqual(
    resolveQuickSearchKeyCommand({ ...base, key: "Enter", altKey: true }),
    { type: "open", index: 2, reveal: true },
  );
  assert.deepEqual(
    resolveQuickSearchKeyCommand({
      ...base,
      key: "C",
      ctrlKey: true,
      shiftKey: true,
    }),
    { type: "copy-path", index: 2 },
  );
  assert.deepEqual(
    resolveQuickSearchKeyCommand({
      ...base,
      key: "c",
      metaKey: true,
      shiftKey: true,
    }),
    { type: "copy-path", index: 2 },
  );
  assert.deepEqual(
    resolveQuickSearchKeyCommand({ ...base, key: "Escape" }),
    { type: "close" },
  );
  // Empty list guards
  assert.deepEqual(
    resolveQuickSearchKeyCommand({
      ...base,
      itemCount: 0,
      selectedIndex: 0,
      key: "Enter",
    }),
    { type: "noop" },
  );
  assert.deepEqual(
    resolveQuickSearchKeyCommand({
      ...base,
      itemCount: 0,
      selectedIndex: 0,
      key: "C",
      ctrlKey: true,
      shiftKey: true,
    }),
    { type: "noop" },
  );
  // IME composing must not hijack Enter or Escape
  assert.deepEqual(
    resolveQuickSearchKeyCommand({
      ...base,
      key: "Enter",
      isComposing: true,
    }),
    { type: "noop" },
  );
});

test("shouldFlipWheelPage enforces cooldown throttling and direction", () => {
  assert.equal(shouldFlipWheelPage(120, 1000, 1100, 160), 0);
  assert.equal(shouldFlipWheelPage(120, 1000, 1159, 160), 0);
  assert.equal(shouldFlipWheelPage(120, 1000, 1160, 160), 1);
  assert.equal(shouldFlipWheelPage(-80, 1000, 1200, 160), -1);
  assert.equal(shouldFlipWheelPage(0, 1000, 1500, 160), 0);
  assert.equal(shouldFlipWheelPage(Number.NaN, 1000, 1500, 160), 0);
  assert.equal(shouldFlipWheelPage(60, Number.NEGATIVE_INFINITY, 20, 160), 1);
});

test("formatEngineStatusLabel and preview pagination helpers work across modes", () => {
  assert.equal(
    formatEngineStatusLabel({
      ready: true,
      indexing: false,
      entryCount: 128000,
      lastBuildMs: 420,
      engineMode: "everything",
      drives: ["C:", "D:"],
    }),
    "Everything 实时",
  );
  assert.equal(
    formatEngineStatusLabel(null, {
      engineMode: "everything_ipc",
      indexing: false,
    }),
    "Everything 实时",
  );
  assert.equal(
    formatEngineStatusLabel({
      ready: true,
      indexing: false,
      entryCount: 95000,
      lastBuildMs: 310,
      engineMode: "everything_hybrid",
      drives: ["C:", "D:"],
    }),
    "Everything 实时",
  );
  assert.equal(
    formatEngineStatusLabel({
      ready: true,
      indexing: false,
      entryCount: 124000,
      lastBuildMs: 900,
      engineMode: "ntfs_hybrid",
      drives: ["C:", "D:"],
    }),
    "NTFS 全盘 · 12.4万项",
  );
  assert.equal(
    formatEngineStatusLabel(null, {
      engineMode: "ntfs_hybrid",
      indexing: false,
    }),
    "NTFS 全盘",
  );
  assert.equal(
    formatEngineStatusLabel({
      ready: false,
      indexing: true,
      entryCount: 0,
      lastBuildMs: 0,
      engineMode: "ntfs",
      drives: ["C:"],
    }),
    "索引构建中…",
  );

  // Preview pagination spans multiple pages & supports pinyin initials
  const p0 = queryPreviewQuickSearch("", { offset: 0, limit: 8, kind: "all" });
  const p1 = queryPreviewQuickSearch("", { offset: 8, limit: 8, kind: "all" });
  assert.equal(p0.items.length, 8);
  assert.equal(p0.hasMore, true);
  assert.equal(p1.items.length, 8);
  assert.notEqual(p0.items[0].path, p1.items[0].path);

  const wx = queryPreviewQuickSearch("wx", { offset: 0, limit: 8, kind: "app" });
  assert.ok(wx.items.some((i) => i.name.includes("微信")));

  const zjdz = queryPreviewQuickSearch("zjdz", { offset: 0, limit: 8, kind: "all" });
  assert.ok(zjdz.total >= 2);

  const fallback = buildFallbackQuickSearchCapsule(wx.items[0]);
  assert.equal(fallback.summaryLabel, "应用");
  assert.ok(fallback.text.includes(wx.items[0].path));

  assert.equal(inferQuickSearchCapsuleCategory("app", "exe"), "window");
  assert.equal(inferQuickSearchCapsuleCategory("dir", ""), "region");
  assert.equal(inferQuickSearchCapsuleCategory("file", "tsx"), "code");
  assert.equal(inferQuickSearchCapsuleCategory("file", "xlsx"), "table");
  assert.equal(inferQuickSearchCapsuleCategory("file", "log"), "log");
});

test("QuickSearchPanel renders popup hit-rect, pagination bar, and all 5 themes × 2 polarities cleanly", () => {
  const g = globalThis as Record<string, unknown>;
  const hadReact = "React" in g;
  const prevReact = g.React;
  g.React = React;

  try {
    const schemes: SchemeId[] = [
      "daylight",
      "liquid",
      "linear",
      "terminal",
      "neumorphism",
    ];
    const polarities: ThemePolarity[] = ["light", "dark"];

    for (const scheme of schemes) {
      for (const polarity of polarities) {
        const html = renderToStaticMarkup(
          React.createElement(QuickSearchPanel, {
            harness: "antigravity",
            scheme,
            polarity,
            compact: scheme === "linear",
            onClose: () => {},
            onCite: () => {},
          }),
        );
        assert.match(html, /data-atp-hit="popup"/);
        assert.match(html, /role="dialog"/);
        assert.match(html, /aria-label="全盘秒搜面板"/);
        assert.match(html, /data-testid="qs-prev-page"/);
        assert.match(html, /data-testid="qs-next-page"/);
        assert.match(html, /data-testid="qs-tab-all"/);
        assert.match(html, /data-testid="qs-tab-app"/);
        assert.match(html, /data-testid="qs-tab-dir"/);
        assert.match(html, /data-testid="qs-tab-file"/);
        assert.match(html, /第 1 \/ 3 页 · 共 22 项/);
      }
    }
  } finally {
    if (hadReact) {
      g.React = prevReact;
    } else {
      delete g.React;
    }
  }
});
