import test from "node:test";
import assert from "node:assert/strict";
import {
  CAPSULE_CATEGORY_META,
  computeHoverCardPosition,
  formatCapsulePresentation,
  formatCircledSeq,
  formatGeometryLabel,
  normalizeCapsuleCategory,
  stripMechanicalPrefix,
  truncateCapsuleLabel,
} from "./capsuleFormat";
import type { PickAttachment } from "./harnesses";

test("normalizeCapsuleCategory honors explicit backend categories and infers fallbacks", () => {
  assert.equal(normalizeCapsuleCategory("text", "region", "hello"), "text");
  assert.equal(normalizeCapsuleCategory("button", "button", "OK"), "button");
  assert.equal(normalizeCapsuleCategory("background", "region", "Edge"), "background");
  assert.equal(normalizeCapsuleCategory("table", "table", "L3-N5"), "table");
  assert.equal(normalizeCapsuleCategory("CODE", "region", "fn main"), "code");

  // Fallbacks when category is missing
  assert.equal(normalizeCapsuleCategory(undefined, "table", "BOM明细表"), "table");
  assert.equal(normalizeCapsuleCategory(undefined, "region", "Sheet1!E3:E8"), "table");
  assert.equal(normalizeCapsuleCategory(undefined, "region", "Microsoft Edge 背景"), "background");
  assert.equal(normalizeCapsuleCategory(undefined, "region", "502堆栈"), "log");
  assert.equal(normalizeCapsuleCategory(undefined, "button", "完全权限按钮"), "button");
  assert.equal(normalizeCapsuleCategory(undefined, "region", "任意选区"), "region");
});

test("formatCircledSeq formats 1..20 with circled numerals and falls back cleanly above 20", () => {
  assert.equal(formatCircledSeq(1), "①");
  assert.equal(formatCircledSeq(5), "⑤");
  assert.equal(formatCircledSeq(8), "⑧");
  assert.equal(formatCircledSeq(20), "⑳");
  assert.equal(formatCircledSeq(21), "(21)");
  assert.equal(formatCircledSeq(0), "①");
});

test("stripMechanicalPrefix removes mechanical category prefixes and legacy #N placeholders without mangling true names", () => {
  assert.equal(stripMechanicalPrefix("表格：Sheet1!E3:E8"), "Sheet1!E3:E8");
  assert.equal(stripMechanicalPrefix("表格: A1:C5"), "A1:C5");
  assert.equal(stripMechanicalPrefix("表格 L3–N5"), "L3–N5");
  assert.equal(stripMechanicalPrefix("文本：接口返回 502"), "接口返回 502");
  assert.equal(stripMechanicalPrefix("文本: Upstream timeout"), "Upstream timeout");
  assert.equal(stripMechanicalPrefix("文字：登录失败提示"), "登录失败提示");
  assert.equal(stripMechanicalPrefix("区域: 顶部导航栏"), "顶部导航栏");
  assert.equal(stripMechanicalPrefix("Table: Sheet2!B2:D9"), "Sheet2!B2:D9");
  assert.equal(stripMechanicalPrefix("Text: hello world"), "hello world");
  assert.equal(stripMechanicalPrefix("[表格] BOM清单"), "BOM清单");
  assert.equal(stripMechanicalPrefix("① Sheet1!E3:E8"), "Sheet1!E3:E8");
  assert.equal(stripMechanicalPrefix("① 表格：Sheet1!E3:E8"), "Sheet1!E3:E8");

  // Legacy bare placeholders become empty so refined fallback takes over
  assert.equal(stripMechanicalPrefix("表格 #1"), "");
  assert.equal(stripMechanicalPrefix("区域 #2"), "");
  assert.equal(stripMechanicalPrefix("文字 #3"), "");
  assert.equal(stripMechanicalPrefix("表格:"), "");
  assert.equal(stripMechanicalPrefix("文本："), "");
  assert.equal(stripMechanicalPrefix("表格"), "");

  // Authentic compound names must never be over-stripped
  assert.equal(stripMechanicalPrefix("文本框组件"), "文本框组件");
  assert.equal(stripMechanicalPrefix("表格视图"), "表格视图");
  assert.equal(stripMechanicalPrefix("Code Review"), "Code Review");
  assert.equal(stripMechanicalPrefix("PPT·第4页"), "PPT·第4页");
  assert.equal(stripMechanicalPrefix("Word·第4页(空白页)"), "Word·第4页(空白页)");
  assert.equal(stripMechanicalPrefix("圆角1 R4mm"), "圆角1 R4mm");
  assert.equal(stripMechanicalPrefix("DeployCard.tsx"), "DeployCard.tsx");
  assert.equal(stripMechanicalPrefix("桌面·4项"), "桌面·4项");
});

test("formatCapsulePresentation renders circled + displayName directly and carries subtitle/cuaReady/geometry", () => {
  const items: PickAttachment[] = [
    {
      id: "d-1",
      title: "表格：Sheet1!E3:E8",
      displayName: "Sheet1!E3:E8",
      subtitle: "Excel · 6 单元格",
      cuaReady: true,
      summary: "Sheet1!E3:E8 汇总列公式 =SUM(E3:E7)",
      category: "table",
      seq: 1,
      appName: "Excel",
      kind: "table",
      resolution: "6 单元格",
      accentColor: "#059669",
    },
    {
      id: "d-2",
      title: "红线标注 · 第4页",
      displayName: "PPT·第4页",
      subtitle: "4 个图形 · 红笔双图",
      summary: "PowerPoint 幻灯片第 4 页卡片歪斜标注",
      category: "region",
      seq: 2,
      appName: "PowerPoint",
      kind: "region",
      resolution: "1280×720",
      accentColor: "#2563EB",
    },
    {
      id: "d-3",
      title: "SolidWorks 特征",
      displayName: "圆角1 R4mm",
      geometry: {
        shape: "edge_chain_3d",
        chains: [
          [
            [100, 100],
            [140, 120],
          ],
        ],
        anchor: [120, 110],
      },
      summary: "Fillet1 Radius=4mm Edge#3",
      category: "region",
      seq: 3,
      appName: "SOLIDWORKS",
      kind: "region",
      resolution: "3D 边",
      accentColor: "#2563EB",
    },
    {
      id: "d-4",
      title: "Web 组件",
      displayName: "DeployCard.tsx",
      subtitle: "src/components/DeployCard.tsx:42",
      summary: "localhost:3000 命中组件 DeployCard.tsx 第 42 行",
      category: "code",
      seq: 4,
      appName: "Microsoft Edge",
      kind: "region",
      resolution: "320×180",
      accentColor: "#0284C7",
    },
    {
      id: "d-5",
      title: "桌面多选",
      displayName: "桌面·4项",
      geometry: {
        shape: "multi_node",
        nodes: [
          { x: 10, y: 10, w: 64, h: 64 },
          { x: 90, y: 10, w: 64, h: 64 },
          { x: 170, y: 10, w: 64, h: 64 },
          { x: 250, y: 10, w: 64, h: 64 },
        ],
      },
      summary: "4 个桌面文件夹完整磁盘路径",
      category: "region",
      seq: 5,
      appName: "File Explorer",
      kind: "region",
      resolution: "4 项",
      accentColor: "#475569",
    },
  ];

  const formatted = items.map((item, idx) => formatCapsulePresentation(item, idx));
  assert.deepEqual(
    formatted.map((f) => f.badgeText),
    [
      "① Sheet1!E3:E8",
      "② PPT·第4页",
      "③ 圆角1 R4mm",
      "④ DeployCard.tsx",
      "⑤ 桌面·4项",
    ],
  );
  assert.equal(formatted[0].cuaReady, true);
  assert.equal(formatted[0].subtitle, "Excel · 6 单元格");
  assert.equal(formatted[2].geometryLabel, "3D 边线");
  assert.equal(formatted[4].geometryLabel, "多节点 · 4");
  assert.equal(
    formatGeometryLabel({
      shape: "rotated_rect",
      cx: 100,
      cy: 100,
      w: 80,
      h: 40,
      angle_deg: 15.2,
    }),
    "旋转框 15°",
  );
  assert.equal(
    formatGeometryLabel({
      shape: "polyline",
      points: [
        [0, 0],
        [50, 50],
      ],
      closed: false,
    }),
    "折线/直线",
  );
  assert.equal(
    formatGeometryLabel({
      shape: "rect",
      rect: { x: 0, y: 0, w: 10, h: 10 },
    }),
    "",
  );
});

test("formatCapsulePresentation produces refined prefix-free fallbacks without displayName and preserves full untruncated summary", () => {
  const longText =
    "接口返回 502 Bad Gateway，上游 upstream timed out 超过 30 秒，请检查 Nginx 代理超时配置与健康检查阈值";
  const items: PickAttachment[] = [
    {
      id: "p-1",
      title: "文本：502 超时文字",
      summary: longText,
      category: "text",
      categoryLabel: "文字",
      seq: 1,
      appName: "Edge DevTools",
      kind: "region",
      resolution: "610×196",
      accentColor: "#2563EB",
    },
    {
      id: "p-2",
      title: "按钮：完全权限按钮",
      summary: "完全权限按钮",
      category: "button",
      categoryLabel: "按钮",
      seq: 2,
      appName: "Codex",
      kind: "button",
      resolution: "128×34",
      accentColor: "#7C3AED",
    },
    {
      id: "p-3",
      title: "区域 #4",
      summary: "区域 #4",
      category: "background",
      categoryLabel: "背景",
      seq: 4, // simulates #3 deleted — monotonic seq must NOT reset or reuse
      appName: "Microsoft Edge",
      kind: "region",
      resolution: "1920×1080",
      accentColor: "#0D9488",
    },
    {
      id: "p-4",
      title: "表格 L3–N5",
      summary: "表格 L3–N5 · BOM 物料单价汇总区",
      category: "table",
      categoryLabel: "表格",
      seq: 5,
      appName: "Excel",
      kind: "table",
      resolution: "780×310",
      accentColor: "#059669",
    },
    {
      id: "p-5",
      title: "表格 #6",
      summary: "",
      category: "table",
      seq: 6,
      appName: "屏幕拾取",
      kind: "table",
      resolution: "",
      accentColor: "#059669",
    },
  ];

  const formatted = items.map((item, idx) => formatCapsulePresentation(item, idx));
  assert.deepEqual(
    formatted.map((f) => f.badgeText),
    [
      "① 502 超时文字",
      "② 完全权限按钮",
      "④ Microsoft Edge",
      "⑤ L3–N5",
      "⑥ 屏幕目标",
    ],
  );
  // Ensure no mechanical prefix or legacy `类别 #N` leaks into default badge text
  for (const f of formatted) {
    assert.doesNotMatch(f.badgeText, /(?:表格|文字|文本|区域|按钮|背景)\s*#\d+/);
    assert.doesNotMatch(f.badgeText, /(?:表格|文本|文字|区域)[:：]/);
  }
  // Full summary must NEVER be truncated
  assert.equal(formatted[0].fullSummary, longText);
  assert.equal(formatted[1].fullSummary, "完全权限按钮");
  assert.equal(formatted[2].fullSummary, "区域 #4");
  assert.equal(formatted[3].fullSummary, "表格 L3–N5 · BOM 物料单价汇总区");
  // All 4 distinct categories retain distinct accent colors
  const lightAccents = new Set(formatted.slice(0, 4).map((f) => f.accentLight));
  assert.equal(lightAccents.size, 4);
  assert.equal(Object.keys(CAPSULE_CATEGORY_META).length, 10);
});

test("truncateCapsuleLabel and formatCapsulePresentation gracefully truncate long labels while keeping fullBadgeText intact", () => {
  const longName =
    "接口返回 502 Bad Gateway，上游 upstream timed out 超过 30 秒，请检查代理配置";
  const truncated = truncateCapsuleLabel(longName, 20);
  assert.ok(truncated.endsWith("…"));
  assert.ok(truncated.length < longName.length);

  const formatted = formatCapsulePresentation(
    {
      id: "long-1",
      title: `文本：${longName}`,
      summary: longName,
      category: "log",
      seq: 7,
      appName: "Edge DevTools",
      kind: "region",
      resolution: "640×120",
      accentColor: "#DC2626",
    },
    0,
    { maxVisualUnits: 18 },
  );
  assert.ok(formatted.badgeText.startsWith("⑦ "));
  assert.ok(formatted.badgeText.endsWith("…"));
  assert.equal(formatted.fullBadgeText, `⑦ ${longName}`);
  assert.equal(formatted.fullSummary, longName);
});

test("computeHoverCardPosition places above normally, flips below near top edge, and clamps horizontally", () => {
  // Normal mid-screen capsule -> placed above with hover bridge
  const mid = computeHoverCardPosition(
    { left: 600, top: 400, right: 700, bottom: 430, width: 100, height: 30 },
    1440,
    900,
    280,
    112,
  );
  assert.equal(mid.placement, "above");
  assert.ok(mid.top < 400);
  assert.ok(mid.left >= 12 && mid.left + 280 <= 1440 - 12);
  assert.ok(mid.bridgeHeight >= 6);

  // Capsule near top-left edge -> flips below and clamps left to edgePadPx
  const topLeft = computeHoverCardPosition(
    { left: 10, top: 24, right: 110, bottom: 54, width: 100, height: 30 },
    1440,
    900,
    280,
    112,
  );
  assert.equal(topLeft.placement, "below");
  assert.equal(topLeft.left, 12);
  assert.ok(topLeft.top >= 54);

  // Capsule near right edge -> clamps right inside viewport
  const rightEdge = computeHoverCardPosition(
    { left: 1320, top: 500, right: 1420, bottom: 530, width: 100, height: 30 },
    1440,
    900,
    280,
    112,
  );
  assert.equal(rightEdge.placement, "above");
  assert.equal(rightEdge.left, 1440 - 280 - 12);
});
