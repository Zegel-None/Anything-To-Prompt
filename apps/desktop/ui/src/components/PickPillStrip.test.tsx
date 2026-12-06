import test from "node:test";
import assert from "node:assert/strict";
import * as React from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { formatCapsulePresentation } from "../capsuleFormat";
import { makeDefaultSelection } from "../commandMatrix";
import type { PickAttachment } from "../harnesses";
import { SchemeHorizontalBar } from "./FourSchemes";
import { HarnessRuntime } from "./HarnessRuntime";
import {
  PickCapsuleHoverDetailCard,
  PickPillStrip,
} from "./PickPillStrip";

function withReactGlobal<T>(fn: () => T): T {
  const g = globalThis as Record<string, unknown>;
  const hadReact = "React" in g;
  const prevReact = g.React;
  g.React = React;
  try {
    return fn();
  } finally {
    if (hadReact) g.React = prevReact;
    else delete g.React;
  }
}

const SAMPLE_9_PICKS: PickAttachment[] = [
  {
    id: "cap-1",
    title: "表格：Sheet1!E3:E8",
    displayName: "Sheet1!E3:E8",
    subtitle: "Excel · 6 单元格",
    cuaReady: true,
    summary: "Sheet1!E3:E8 汇总公式区",
    category: "table",
    seq: 1,
    appName: "Excel",
    kind: "table",
    resolution: "6 单元格",
    accentColor: "#059669",
  },
  {
    id: "cap-2",
    title: "幻灯片第4页",
    displayName: "PPT·第4页",
    summary: "PowerPoint 第 4 页红笔双图",
    category: "region",
    seq: 2,
    appName: "PowerPoint",
    kind: "region",
    resolution: "1280×720",
    accentColor: "#2563EB",
  },
  {
    id: "cap-3",
    title: "Word 第4页空白页",
    displayName: "Word·第4页(空白页)",
    summary: "Word 空白页边界",
    category: "text",
    seq: 3,
    appName: "Word",
    kind: "region",
    resolution: "A4",
    accentColor: "#2563EB",
  },
  {
    id: "cap-4",
    title: "圆角特征",
    displayName: "圆角1 R4mm",
    geometry: {
      shape: "edge_chain_3d",
      chains: [
        [
          [10, 20],
          [80, 40],
        ],
      ],
      anchor: [45, 30],
    },
    summary: "SOLIDWORKS 圆角1 R4mm 3D 边",
    category: "region",
    seq: 4,
    appName: "SOLIDWORKS",
    kind: "region",
    resolution: "3D 边",
    accentColor: "#2563EB",
  },
  {
    id: "cap-5",
    title: "组件源码",
    displayName: "DeployCard.tsx",
    subtitle: "src/components/DeployCard.tsx:42",
    summary: "DeployCard.tsx 组件定位",
    category: "code",
    seq: 5,
    appName: "Microsoft Edge",
    kind: "region",
    resolution: "320×180",
    accentColor: "#0284C7",
  },
  {
    id: "cap-6",
    title: "桌面多选",
    displayName: "桌面·4项",
    summary: "桌面 4 个文件夹路径",
    category: "region",
    seq: 6,
    appName: "File Explorer",
    kind: "region",
    resolution: "4 项",
    accentColor: "#475569",
  },
  {
    id: "cap-7",
    title: "终端日志",
    displayName: "Terminal·报错堆栈",
    summary: "TypeError: Cannot read properties of undefined",
    category: "log",
    seq: 7,
    appName: "Windows Terminal",
    kind: "region",
    resolution: "680×140",
    accentColor: "#DC2626",
  },
  {
    id: "cap-8",
    title: "按钮：保存配置",
    summary: "主设置页保存配置按钮",
    category: "button",
    seq: 8,
    appName: "Antigravity",
    kind: "button",
    resolution: "96×32",
    accentColor: "#7C3AED",
  },
  {
    id: "cap-9",
    title: "文本：第9颗折叠项",
    displayName: "Visio·3个节点",
    summary: "Visio 流程图 3 节点与连线",
    category: "region",
    seq: 9,
    appName: "Visio",
    kind: "region",
    resolution: "3 节点",
    accentColor: "#0D9488",
  },
];

test("PickPillStrip displays all 8 capsules by default without folding", () => {
  const html = withReactGlobal(() =>
    renderToStaticMarkup(
      <PickPillStrip
        items={SAMPLE_9_PICKS.slice(0, 8)}
        scheme="liquid"
        polarity="dark"
        onRemove={() => {}}
        onClearAll={() => {}}
      />,
    ),
  );

  for (let i = 1; i <= 8; i += 1) {
    assert.ok(
      html.includes(`data-testid="pick-capsule-${i}"`),
      `capsule ${i} should be visible`,
    );
  }
  assert.doesNotMatch(
    html,
    /data-testid="pick-capsule-overflow"/,
    "8 capsules must NOT render an overflow +N button",
  );
  assert.match(html, /①/);
  assert.match(html, /Sheet1!E3:E8/);
  assert.match(html, /②/);
  assert.match(html, /PPT·第4页/);
  assert.match(html, /④/);
  assert.match(html, /圆角1 R4mm/);
  assert.match(html, /⑤/);
  assert.match(html, /DeployCard\.tsx/);
  assert.match(html, /⑥/);
  assert.match(html, /桌面·4项/);
  assert.match(html, /⑧/);
  assert.match(html, /保存配置/);
  // Must never display mechanical category prefixes or `#N` tags in pills
  assert.doesNotMatch(html, /(?:表格|文本|文字|区域)[:：]/);
  assert.doesNotMatch(html, /(?:表格|文本|文字|区域|按钮)\s*#\d+/);
});

test("PickPillStrip folds the 9th capsule into +1 by default", () => {
  const html = withReactGlobal(() =>
    renderToStaticMarkup(
      <PickPillStrip
        items={SAMPLE_9_PICKS}
        scheme="daylight"
        polarity="light"
        onRemove={() => {}}
        onClearAll={() => {}}
      />,
    ),
  );

  for (let i = 1; i <= 8; i += 1) {
    assert.ok(html.includes(`data-testid="pick-capsule-${i}"`));
  }
  assert.doesNotMatch(
    html,
    /data-testid="pick-capsule-9"/,
    "9th capsule should be folded while collapsed",
  );
  assert.doesNotMatch(html, /Visio·3个节点/);
  assert.match(
    html,
    /data-testid="pick-capsule-overflow"[^>]*>\+1<\/button>/,
    "overflow button must display +1 for 9 items",
  );
});

test("PickPillStrip respects compact maxVisible={4} and readonly mode", () => {
  const html = withReactGlobal(() =>
    renderToStaticMarkup(
      <PickPillStrip
        items={SAMPLE_9_PICKS.slice(0, 6)}
        scheme="linear"
        polarity="dark"
        maxVisible={4}
        readonly
      />,
    ),
  );

  for (let i = 1; i <= 4; i += 1) {
    assert.ok(html.includes(`data-testid="pick-capsule-${i}"`));
  }
  assert.doesNotMatch(html, /data-testid="pick-capsule-5"/);
  assert.match(html, /data-testid="pick-capsule-overflow"[^>]*>\+2<\/button>/);
  assert.doesNotMatch(html, /aria-label="移除 /, "readonly hides remove buttons");
  assert.doesNotMatch(html, />清空<\/button>/, "readonly hides clear-all button");
});

test("PickCapsuleHoverDetailCard renders untruncated title, subtitle, CUA badge, geometry label, and full summary", () => {
  const longSummary =
    "完整未截断切墩备料信息：包含工作表公式 =SUM(E3:E7)、窗口句柄 hwnd=0x102A4 及后台直控坐标";
  const formatted = formatCapsulePresentation(
    {
      ...SAMPLE_9_PICKS[0],
      displayName: "Sheet1!E3:E8 超长工作表明细统计区域名称验证",
      summary: longSummary,
      geometry: {
        shape: "edge_chain_3d",
        chains: [[[0, 0], [10, 10]]],
        anchor: [5, 5],
      },
      cuaReady: true,
    },
    0,
    { maxVisualUnits: 16 },
  );

  // Pill label is truncated, while hover detail card displays full untruncated title & summary
  assert.ok(formatted.pillLabel.endsWith("…"));
  const cardHtml = withReactGlobal(() =>
    renderToStaticMarkup(
      <PickCapsuleHoverDetailCard formatted={formatted} isLight={false} />,
    ),
  );
  assert.match(cardHtml, /① Sheet1!E3:E8 超长工作表明细统计区域名称验证/);
  assert.match(cardHtml, /data-capsule-subtitle="true"[^>]*>Excel · 6 单元格/);
  assert.match(cardHtml, /data-capsule-geometry="true"[^>]*>3D 边线/);
  assert.match(cardHtml, /data-capsule-cua="ready"[^>]*>CUA 就绪/);
  assert.ok(cardHtml.includes(longSummary), "hover card must include untruncated fullSummary");
});

test("SchemeHorizontalBar renders all capsules inline inside the composer and shows clear-all only when picks.length > 2", () => {
  const selection = makeDefaultSelection("antigravity");
  const html2 = withReactGlobal(() =>
    renderToStaticMarkup(
      <HarnessRuntime
        messages={[]}
        isRunning={false}
        onSendText={() => {}}
        onCancel={() => {}}
      >
        <SchemeHorizontalBar
          scheme="liquid"
          polarity="dark"
          selection={selection}
          picks={SAMPLE_9_PICKS.slice(0, 2)}
          pinned={false}
          onSelectionChange={() => {}}
          onRemovePick={() => {}}
          onClearPicks={() => {}}
          onTogglePin={() => {}}
        />
      </HarnessRuntime>,
    ),
  );
  assert.match(html2, /data-testid="inline-capsule-composer"/);
  assert.ok(html2.includes('data-testid="pick-capsule-1"'));
  assert.ok(html2.includes('data-testid="pick-capsule-2"'));
  assert.doesNotMatch(html2, /data-testid="inline-picks-clear-all"/);

  const html9 = withReactGlobal(() =>
    renderToStaticMarkup(
      <HarnessRuntime
        messages={[]}
        isRunning={false}
        onSendText={() => {}}
        onCancel={() => {}}
      >
        <SchemeHorizontalBar
          scheme="liquid"
          polarity="dark"
          selection={selection}
          picks={SAMPLE_9_PICKS}
          pinned={false}
          onSelectionChange={() => {}}
          onRemovePick={() => {}}
          onClearPicks={() => {}}
          onTogglePin={() => {}}
        />
      </HarnessRuntime>,
    ),
  );
  for (let i = 1; i <= 9; i += 1) {
    assert.ok(
      html9.includes(`data-testid="pick-capsule-${i}"`),
      `expected inline capsule ${i} to render inside composer`,
    );
  }
  assert.doesNotMatch(html9, /data-testid="pick-capsule-overflow"/);
  assert.match(html9, /data-testid="inline-picks-clear-all"[^>]*>清空<\/button>/);
});
