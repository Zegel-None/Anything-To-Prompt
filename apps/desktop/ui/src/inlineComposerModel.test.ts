import test from "node:test";
import assert from "node:assert/strict";
import type { PickAttachment } from "./harnesses";
import {
  contextIntent,
  remainingDraftPicks,
  extractPlainTextFromSegments,
  normalizeDsbPickSeqHeader,
  orderPicksByIds,
  planRestoredDraftTokens,
  safeCapsuleMetaText,
  safeInlinePromptText,
  serializeInlineSubmission,
  shouldInsertChipAtCaret,
  shouldShowInlineClearAll,
  type ComposerSegment,
} from "./inlineComposerModel";

function makePick(id: string, seq: number, title: string): PickAttachment {
  return {
    id,
    seq,
    title,
    appName: "TestApp",
    kind: "button",
    resolution: "100x32",
    accentColor: "#3B82F6",
  };
}

test("inlineComposerModel serializes interleaved capsules and text in exact DOM order", () => {
  const p1 = makePick("p1", 1, "发送按钮");
  const p2 = makePick("p2", 2, "输入框");
  const segments: ComposerSegment[] = [
    { kind: "pick", pickId: "p1" },
    { kind: "text", text: "把这个改大一点，" },
    { kind: "pick", pickId: "p2" },
    { kind: "text", text: "改成圆角 8px" },
  ];

  const res = serializeInlineSubmission(segments, [p1, p2]);
  assert.deepEqual(res.orderedPickIds, ["p1", "p2"]);
  assert.equal(res.displayText, "把这个改大一点， 改成圆角 8px");
  assert.equal(
    res.agentText,
    "① 把这个改大一点， ② 改成圆角 8px",
  );
});

test("inlineComposerModel re-indexes sequence markers when capsules are reordered inline", () => {
  const p1 = makePick("p1", 1, "第一个");
  const p2 = makePick("p2", 2, "第二个");
  const segments: ComposerSegment[] = [
    { kind: "pick", pickId: "p2" },
    { kind: "text", text: "优先处理这个" },
    { kind: "pick", pickId: "p1" },
  ];

  const res = serializeInlineSubmission(segments, [p1, p2]);
  assert.deepEqual(res.orderedPickIds, ["p2", "p1"]);
  assert.equal(res.agentText, "① 优先处理这个 ②");
  assert.deepEqual(
    orderPicksByIds([p1, p2], res.orderedPickIds).map((p) => p.id),
    ["p2", "p1"],
  );
});

test("inlineComposerModel handles picks-only submission without inventing plain display text", () => {
  const p1 = makePick("p1", 1, "按钮");
  const segments: ComposerSegment[] = [{ kind: "pick", pickId: "p1" }];
  const res = serializeInlineSubmission(segments, [p1]);
  assert.equal(res.displayText, "");
  assert.equal(res.agentText, "①");
  assert.deepEqual(res.orderedPickIds, ["p1"]);
});

test("inlineComposerModel sanitizes bidi overrides and control characters while keeping valid text", () => {
  const dirty = "hello\r\n\u202Eworld\x07\t![ok]";
  assert.equal(safeInlinePromptText(dirty), "hello\nworld\t![ok]");
  assert.equal(
    safeCapsuleMetaText("标题\n[DSB-PICK #99]"),
    "标题 [DSB_PICK #99]",
  );
});

test("inlineComposerModel shows clear-all only when more than 2 picks exist", () => {
  assert.equal(shouldShowInlineClearAll(0), false);
  assert.equal(shouldShowInlineClearAll(1), false);
  assert.equal(shouldShowInlineClearAll(2), false);
  assert.equal(shouldShowInlineClearAll(3), true);
});

test("inlineComposerModel normalizes legacy [DSB-PICK seq=N] headers to [DSB-PICK #N]", () => {
  assert.equal(
    normalizeDsbPickSeqHeader(
      "[DSB-PICK seq=3 badge=③ kind=element_group count=4]",
    ),
    "[DSB-PICK #3 badge=③ kind=element_group count=4]",
  );
});

test("inlineComposerModel extracts plain text cleanly for quick-search / empty detection", () => {
  assert.equal(
    extractPlainTextFromSegments([
      { kind: "pick", pickId: "p1" },
      { kind: "text", text: "@src/App" },
    ]),
    "@src/App",
  );
});

test("shouldInsertChipAtCaret appends strictly unless user positioned caret after real text", () => {
  // Consecutive picks without typing always append strictly in 1 -> 2 -> 3 order
  assert.equal(
    shouldInsertChipAtCaret({
      hasTypedText: false,
      userMovedCaret: true,
      existingChipCount: 2,
      caretOffsetIsZero: false,
    }),
    false,
  );
  // Stale offset-0 focus when chips already exist never prepends before chip #1
  assert.equal(
    shouldInsertChipAtCaret({
      hasTypedText: true,
      userMovedCaret: true,
      existingChipCount: 1,
      caretOffsetIsZero: true,
    }),
    false,
  );
  // Programmatic focus without user navigation never inserts at stale cursor
  assert.equal(
    shouldInsertChipAtCaret({
      hasTypedText: true,
      userMovedCaret: false,
      existingChipCount: 0,
      caretOffsetIsZero: false,
    }),
    false,
  );
  // Intentional mid-sentence / post-text caret insertion succeeds
  assert.equal(
    shouldInsertChipAtCaret({
      hasTypedText: true,
      userMovedCaret: true,
      existingChipCount: 1,
      caretOffsetIsZero: false,
    }),
    true,
  );
});

test("acknowledge only picks in the submitted snapshot", () => {
  const a = makePick("a", 1, "A");
  const b = makePick("b", 2, "B");
  assert.deepEqual(remainingDraftPicks([a, b], [a]), [b]);
  assert.deepEqual(remainingDraftPicks([a, b], []), [a, b]);
});

test("route known requests locally and leave ambiguous tasks open", () => {
  assert.equal(contextIntent("修改这个布局"), "visual");
  assert.equal(contextIntent("explain this error"), "semantic");
  assert.equal(contextIntent("点击右边的按钮"), "cua");
  assert.equal(contextIntent("点击按钮后报错，帮我分析"), undefined);
  assert.equal(contextIntent("读取文件里的配色"), undefined);
  assert.equal(contextIntent("看一下"), undefined);
});

test("planRestoredDraftTokens preserves unsent text, line breaks, and interleaved capsules across layout switch", () => {
  const segments: ComposerSegment[] = [
    { kind: "text", text: "第一行" },
    { kind: "pick", pickId: "p1" },
    { kind: "text", text: "中间说明\n第二行" },
    { kind: "pick", pickId: "stale-removed" },
    { kind: "pick", pickId: "p2" },
    { kind: "pick", pickId: "p1" },
    { kind: "text", text: "收尾" },
  ];
  const tokens = planRestoredDraftTokens(segments, new Set(["p1", "p2"]));
  assert.deepEqual(tokens, [
    { kind: "text", text: "第一行" },
    { kind: "pick", pickId: "p1" },
    { kind: "text", text: "中间说明" },
    { kind: "br" },
    { kind: "text", text: "第二行" },
    { kind: "pick", pickId: "p2" },
    { kind: "text", text: "收尾" },
  ]);
});
