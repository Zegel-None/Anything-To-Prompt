import type { PickAttachment } from "./harnesses";
import { formatCircledSeq } from "./capsuleFormat";

export type ComposerSegment =
  | { kind: "text"; text: string }
  | { kind: "pick"; pickId: string };

export interface InlineSubmissionPayload {
  /** User-authored plain text for chat bubble display & quick inspection. */
  displayText: string;
  /** Agent-facing inline prompt text with circled sequence markers (`①`, `②`, ...) in exact inline positions. */
  agentText: string;
  /** Pick attachment IDs ordered left-to-right / top-to-bottom as present in the composer. */
  orderedPickIds: string[];
}

// Strip bidirectional formatting controls & C0/DEL controls (keep \n and \t).
const BIDI_CONTROL_RE = /[\u200E\u200F\u202A-\u202E\u2066-\u2069]/g;
const DISALLOWED_CTRL_RE = /[\x00-\x08\x0B\x0C\x0E-\x1F\x7F]/g;
const DSB_PICK_SPOOF_RE = /\[DSB-PICK\b/gi;
const DSB_PICK_SEQ_ATTR_RE = /(\[DSB-PICK\s+)seq=(\d+)/gi;

export function formatInlineCircledSeq(seq: number): string {
  return formatCircledSeq(seq);
}

/**
 * Neutralizes invisible bidirectional overrides and control characters in user-authored inline text
 * while leaving punctuation, line breaks, quotes, and code intact.
 */
export function safeInlinePromptText(raw: string): string {
  return raw
    .replace(/\r\n?/g, "\n")
    .replace(BIDI_CONTROL_RE, "")
    .replace(DISALLOWED_CTRL_RE, "");
}

/**
 * Sanitizes capsule metadata strings so untrusted window/element text cannot spoof `[DSB-PICK ...]`
 * boundaries or break single-line layout.
 */
export function safeCapsuleMetaText(raw: string): string {
  return safeInlinePromptText(raw)
    .replace(/\n+/g, " ")
    .replace(DSB_PICK_SPOOF_RE, "[DSB_PICK")
    .trim();
}

export function shouldShowInlineClearAll(picksCount: number): boolean {
  return picksCount > 2;
}

/**
 * Determines whether a newly picked element should be inserted at a saved inline caret
 * (`true`) vs strictly appended in left-to-right, top-to-bottom sequence (`false`).
 */
export function shouldInsertChipAtCaret(opts: {
  hasTypedText: boolean;
  userMovedCaret: boolean;
  existingChipCount: number;
  caretOffsetIsZero: boolean;
}): boolean {
  if (!opts.hasTypedText || !opts.userMovedCaret) {
    return false;
  }
  if (opts.existingChipCount > 0 && opts.caretOffsetIsZero) {
    return false;
  }
  return true;
}

export function normalizeDsbPickSeqHeader(raw: string): string {
  return raw.replace(DSB_PICK_SEQ_ATTR_RE, "$1#$2");
}

export function extractPlainTextFromSegments(
  segments: readonly ComposerSegment[],
): string {
  let out = "";
  let prevEndedByPick = false;
  for (const seg of segments) {
    if (seg.kind === "pick") {
      if (out.length > 0) prevEndedByPick = true;
      continue;
    }
    const clean = safeInlinePromptText(seg.text);
    if (!clean) continue;
    if (
      prevEndedByPick &&
      out.length > 0 &&
      !/\s$/.test(out) &&
      !/^\s/.test(clean)
    ) {
      out += " ";
    }
    out += clean;
    prevEndedByPick = false;
  }
  return out;
}

/**
 * Orders `picks` according to `orderedPickIds` and appends any picks not currently present
 * in `orderedPickIds` at the end without dropping attachments.
 */
export function orderPicksByIds(
  picks: readonly PickAttachment[],
  orderedPickIds: readonly string[],
): PickAttachment[] {
  const byId = new Map<string, PickAttachment>();
  for (const p of picks) {
    byId.set(p.id, p);
  }
  const seen = new Set<string>();
  const ordered: PickAttachment[] = [];
  for (const id of orderedPickIds) {
    const found = byId.get(id);
    if (found && !seen.has(id)) {
      ordered.push(found);
      seen.add(id);
    }
  }
  for (const p of picks) {
    if (!seen.has(p.id)) {
      ordered.push(p);
      seen.add(p.id);
    }
  }
  return ordered;
}

/**
 * Serializes inline composer segments + current `picks` into:
 * - `orderedPickIds`: effective left-to-right pick order
 * - `displayText`: plain user text for chat bubble display
 * - `agentText`: inline text with clean circled markers (`①`, `②`, ...) placed where capsules sit
 */
export function serializeInlineSubmission(
  segments: readonly ComposerSegment[],
  picks: readonly PickAttachment[],
): InlineSubmissionPayload {
  const pickMap = new Map<string, PickAttachment>();
  for (const p of picks) {
    pickMap.set(p.id, p);
  }

  const orderedPickIds: string[] = [];
  const seenPickIds = new Set<string>();
  for (const seg of segments) {
    if (seg.kind === "pick" && pickMap.has(seg.pickId) && !seenPickIds.has(seg.pickId)) {
      orderedPickIds.push(seg.pickId);
      seenPickIds.add(seg.pickId);
    }
  }
  for (const p of picks) {
    if (!seenPickIds.has(p.id)) {
      orderedPickIds.push(p.id);
      seenPickIds.add(p.id);
    }
  }

  const seqByPickId = new Map<string, number>();
  orderedPickIds.forEach((id, idx) => {
    seqByPickId.set(id, idx + 1);
  });

  const displayText = extractPlainTextFromSegments(segments).trim();

  let agentOut = "";
  for (const seg of segments) {
    if (seg.kind === "text") {
      const clean = safeInlinePromptText(seg.text);
      if (!clean) continue;
      if (agentOut.length > 0 && !/\s$/.test(agentOut) && !/^\s/.test(clean)) {
        agentOut += " ";
      }
      agentOut += clean;
    } else {
      const seq = seqByPickId.get(seg.pickId);
      if (!seq) continue;
      const token = formatInlineCircledSeq(seq);
      if (agentOut.length > 0 && !/\s$/.test(agentOut)) {
        agentOut += " ";
      }
      agentOut += token;
    }
  }

  // Append any unmounted picks (e.g. if caller didn't mount a chip yet) at the start/end safely
  for (const p of picks) {
    const inSegments = segments.some((s) => s.kind === "pick" && s.pickId === p.id);
    if (!inSegments) {
      const seq = seqByPickId.get(p.id);
      if (seq) {
        const token = formatInlineCircledSeq(seq);
        agentOut = agentOut.length > 0 ? `${agentOut} ${token}` : token;
      }
    }
  }

  return {
    displayText,
    agentText: agentOut.trim(),
    orderedPickIds,
  };
}

/** Classify locally. Only a fixed hint, never the user's question, goes into router metadata. */
export function contextIntent(text: string) {
  const hints: ("visual" | "env" | "cua" | "file" | "semantic")[] = [];
  if (/截图|样式|布局|外观|配色|界面设计|\b(screenshot|layout|appearance|color)\b/i.test(text)) hints.push("visual");
  if (/进程|启动参数|安装路径|\b(process|command line|dpi)\b/i.test(text)) hints.push("env");
  if (/点击|拖动|滚动|勾选|\b(click|drag|scroll)\b/i.test(text)) hints.push("cua");
  if (/文件内容|读取文件|工作簿|\b(read file|workbook)\b/i.test(text)) hints.push("file");
  if (/报错|代码|文字|分析|解释|\b(error|code|explain)\b/i.test(text)) hints.push("semantic");
  return hints.length === 1 ? hints[0] : undefined;
}

export function remainingDraftPicks(current: PickAttachment[], sent: PickAttachment[]) {
  const ids = new Set(sent.map((pick) => pick.id));
  return current.filter((pick) => !ids.has(pick.id));
}

export type RestoredDraftToken =
  | { kind: "text"; text: string }
  | { kind: "br" }
  | { kind: "pick"; pickId: string };

/**
 * Plans the ordered DOM token sequence needed to restore an unsent composer draft
 * (e.g. after Horizontal <-> Vertical layout switch remounts the contentEditable editor),
 * keeping multiline breaks and exact interleaved capsule positions while dropping stale or
 * duplicate pick IDs.
 */
export function planRestoredDraftTokens(
  segments: readonly ComposerSegment[],
  availablePickIds: ReadonlySet<string>,
): RestoredDraftToken[] {
  const tokens: RestoredDraftToken[] = [];
  const placed = new Set<string>();
  for (const seg of segments) {
    if (seg.kind === "text") {
      if (!seg.text) continue;
      const lines = seg.text.split("\n");
      lines.forEach((line, idx) => {
        if (idx > 0) tokens.push({ kind: "br" });
        if (line.length > 0) tokens.push({ kind: "text", text: line });
      });
    } else if (seg.kind === "pick") {
      if (availablePickIds.has(seg.pickId) && !placed.has(seg.pickId)) {
        placed.add(seg.pickId);
        tokens.push({ kind: "pick", pickId: seg.pickId });
      }
    }
  }
  return tokens;
}
