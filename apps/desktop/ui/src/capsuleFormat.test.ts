import test from "node:test";
import assert from "node:assert/strict";
import {
  CAPSULE_CATEGORY_META,
  computeHoverCardPosition,
  formatCapsulePresentation,
  normalizeCapsuleCategory,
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
  assert.equal(normalizeCapsuleCategory(undefined, "region", "Microsoft Edge 背景"), "background");
  assert.equal(normalizeCapsuleCategory(undefined, "region", "502堆栈"), "log");
  assert.equal(normalizeCapsuleCategory(undefined, "button", "完全权限按钮"), "button");
  assert.equal(normalizeCapsuleCategory(undefined, "region", "任意选区"), "region");
});

test("formatCapsulePresentation produces short badge + monotonic #N and preserves full untruncated summary", () => {
  const longText =
    "接口返回 502 Bad Gateway，上游 upstream timed out 超过 30 秒，请检查 Nginx 代理超时配置与健康检查阈值";
  const items: PickAttachment[] = [
    {
      id: "p-1",
      title: "502 超时文字",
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
      title: "完全权限按钮",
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
      title: "Microsoft Edge 背景",
      summary: "Microsoft Edge 背景",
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
  ];

  const formatted = items.map((item, idx) => formatCapsulePresentation(item, idx));
  assert.deepEqual(
    formatted.map((f) => f.badgeText),
    ["文字 #1", "按钮 #2", "背景 #4", "表格 #5"],
  );
  // Full summary must NEVER be truncated
  assert.equal(formatted[0].fullSummary, longText);
  assert.equal(formatted[1].fullSummary, "完全权限按钮");
  assert.equal(formatted[2].fullSummary, "Microsoft Edge 背景");
  assert.equal(formatted[3].fullSummary, "表格 L3–N5 · BOM 物料单价汇总区");
  // All 4 categories have distinct accent colors
  const lightAccents = new Set(formatted.map((f) => f.accentLight));
  assert.equal(lightAccents.size, 4);
  assert.equal(Object.keys(CAPSULE_CATEGORY_META).length, 10);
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
