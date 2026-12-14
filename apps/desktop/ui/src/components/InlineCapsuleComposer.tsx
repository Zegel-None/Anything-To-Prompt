import {
  forwardRef,
  useCallback,
  useEffect,
  useImperativeHandle,
  useLayoutEffect,
  useRef,
  useState,
  type ClipboardEvent,
  type CompositionEvent,
  type KeyboardEvent,
} from "react";
import { createPortal } from "react-dom";
import { useAui, useAuiState } from "@assistant-ui/react";
import { X } from "lucide-react";
import {
  computeHoverCardPosition,
  formatCapsulePresentation,
  type FormattedCapsule,
  type HoverCardPlacement,
} from "../capsuleFormat";
import type { SchemeId, ThemePolarity } from "../commandMatrix";
import type { PickAttachment } from "../harnesses";
import {
  extractPlainTextFromSegments,
  planRestoredDraftTokens,
  safeCapsuleMetaText,
  safeInlinePromptText,
  serializeInlineSubmission,
  shouldInsertChipAtCaret,
  shouldShowInlineClearAll,
  type ComposerSegment,
  type InlineSubmissionPayload,
} from "../inlineComposerModel";
import {
  CategoryMicroIcon,
  PickCapsuleHoverDetailCard,
  getPickCapsuleSkinClasses,
} from "./PickPillStrip";

export interface InlineCapsuleComposerHandle {
  submit: () => void;
  focus: () => void;
  getSegments: () => ComposerSegment[];
}

export interface InlineCapsuleComposerProps {
  picks: PickAttachment[];
  scheme: SchemeId;
  polarity: ThemePolarity;
  placeholder: string;
  compact?: boolean;
  disabled?: boolean;
  className?: string;
  onFocus?: () => void;
  onKeyDown?: (e: KeyboardEvent<HTMLElement>) => void;
  onCompositionStart?: (e: CompositionEvent<HTMLElement>) => void;
  onCompositionEnd?: (e: CompositionEvent<HTMLElement>) => void;
  onRemovePick?: (id: string) => void;
  onClearPicks?: () => void;
  onReorderPicks?: (orderedPickIds: string[]) => void;
  onSubmitPayload: (payload: InlineSubmissionPayload) => void | Promise<boolean>;
}

interface MountedChipEntry {
  pickId: string;
  host: HTMLSpanElement;
}

interface HoverDetailState {
  itemId: string;
  formatted: FormattedCapsule;
  placement: HoverCardPlacement;
  anchorTop: number;
  anchorBottom: number;
  cardWidth: number;
}

const HOVER_CARD_WIDTH = 312;
const HOVER_CARD_EST_HEIGHT = 116;

// Preserves unsent text + interleaved capsule positions across Horizontal <-> Vertical
// layout switches (which unmount/remount InlineCapsuleComposer under the same HarnessRuntime).
// Keyed by runtime object so preview page instances never leak drafts into each other.
const DRAFT_SEGMENTS_BY_RUNTIME = new WeakMap<object, ComposerSegment[]>();

export function buildRestoredDraftNodes(
  doc: Document,
  segments: ComposerSegment[],
  picksById: Map<string, PickAttachment>,
  createChipHost: (pick: PickAttachment) => HTMLSpanElement,
): Node[] {
  const tokens = planRestoredDraftTokens(segments, new Set(picksById.keys()));
  const nodes: Node[] = [];
  for (const token of tokens) {
    if (token.kind === "br") {
      nodes.push(doc.createElement("br"));
    } else if (token.kind === "text") {
      nodes.push(doc.createTextNode(token.text));
    } else {
      const pick = picksById.get(token.pickId);
      if (pick) nodes.push(createChipHost(pick));
    }
  }
  return nodes;
}

function readSegmentsFromContainer(root: HTMLElement | null): ComposerSegment[] {
  if (!root) return [];
  const out: ComposerSegment[] = [];

  const pushText = (raw: string) => {
    const clean = safeInlinePromptText(raw.replace(/\u200B/g, ""));
    if (!clean) return;
    const prev = out[out.length - 1];
    if (prev && prev.kind === "text") {
      prev.text += clean;
    } else {
      out.push({ kind: "text", text: clean });
    }
  };

  const walk = (node: Node, isBlockStart: boolean) => {
    if (node.nodeType === Node.TEXT_NODE) {
      pushText(node.textContent ?? "");
      return;
    }
    if (node.nodeType !== Node.ELEMENT_NODE) return;
    const el = node as HTMLElement;
    const pickId = el.dataset?.pickId;
    if (pickId) {
      out.push({ kind: "pick", pickId });
      return;
    }
    if (el.tagName === "BR") {
      // Ignore single trailing sentinel <br> that Chromium/WebView2 keeps at the end of
      // contentEditable (e.g. `[Text("foo"), <br>]` after clearing and re-typing).
      // Real Shift+Enter line breaks either precede content (`nextSibling !== null`) or
      // live inside a new `<div>`/`<p>` line block which already emits `\n`.
      if (el.nextSibling !== null) {
        pushText("\n");
      }
      return;
    }
    const isLineBlock = el.tagName === "DIV" || el.tagName === "P";
    if (isLineBlock && !isBlockStart && out.length > 0) {
      pushText("\n");
    }
    const children = Array.from(el.childNodes);
    children.forEach((child, idx) => {
      walk(child, isBlockStart && idx === 0);
    });
  };

  const children = Array.from(root.childNodes);
  children.forEach((child, idx) => {
    walk(child, idx === 0);
  });

  return out;
}

function stripEmptySentinelNodes(editor: HTMLElement) {
  const hasChip = editor.querySelector("[data-pick-id]") !== null;
  if (!hasChip && (editor.textContent ?? "").trim() === "") {
    editor.replaceChildren();
    return;
  }
  while (editor.lastChild) {
    const last = editor.lastChild;
    if (last instanceof HTMLBRElement) {
      last.remove();
      continue;
    }
    if (
      last instanceof HTMLElement &&
      !last.dataset.pickId &&
      last.querySelector("[data-pick-id]") === null &&
      (last.textContent ?? "").trim() === ""
    ) {
      last.remove();
      continue;
    }
    break;
  }
}

function matchesNavOrEditKey(key: string): boolean {
  return (
    key.startsWith("Arrow") ||
    key === "Home" ||
    key === "End" ||
    key === "PageUp" ||
    key === "PageDown" ||
    key === "Backspace" ||
    key === "Delete"
  );
}

function isCaretAtEditorStart(editor: HTMLElement, range: Range): boolean {
  if (range.startContainer === editor) {
    return range.startOffset === 0;
  }
  return range.startOffset === 0 && range.startContainer === editor.firstChild;
}

function focusEditorAtEnd(root: HTMLElement) {
  if (typeof window === "undefined" || typeof document === "undefined") return;
  if (document.activeElement !== root) {
    root.focus({ preventScroll: true });
  }
  const sel = window.getSelection();
  if (!sel) return;
  const range = document.createRange();
  range.selectNodeContents(root);
  range.collapse(false);
  sel.removeAllRanges();
  sel.addRange(range);
}

function moveCaretAfterNode(root: HTMLElement, target: Node) {
  if (typeof window === "undefined" || typeof document === "undefined") return;
  const sel = window.getSelection();
  if (!sel) return;
  const range = document.createRange();
  let afterText = target.nextSibling;
  if (!afterText || afterText.nodeType !== Node.TEXT_NODE) {
    const space = document.createTextNode(" ");
    target.parentNode?.insertBefore(space, target.nextSibling);
    afterText = space;
  } else if ((afterText.textContent ?? "") === "") {
    afterText.textContent = " ";
  }
  const len = afterText.textContent?.length ?? 0;
  range.setStart(afterText, len > 0 ? 1 : 0);
  range.collapse(true);
  sel.removeAllRanges();
  sel.addRange(range);
  if (document.activeElement !== root) {
    root.focus({ preventScroll: true });
  }
}

export const InlineCapsuleComposer = forwardRef<
  InlineCapsuleComposerHandle,
  InlineCapsuleComposerProps
>(function InlineCapsuleComposer(
  {
    picks,
    scheme,
    polarity,
    placeholder,
    compact = false,
    disabled = false,
    className = "",
    onFocus,
    onKeyDown,
    onCompositionStart,
    onCompositionEnd,
    onRemovePick,
    onClearPicks,
    onReorderPicks,
    onSubmitPayload,
  },
  ref,
) {
  const aui = useAui();
  const composerText = useAuiState((s) => s.composer.text ?? "");

  const editorRef = useRef<HTMLDivElement | null>(null);
  const chipHostsRef = useRef<Map<string, HTMLSpanElement>>(new Map());
  const draftRestoredRef = useRef(false);
  const isComposingRef = useRef(false);
  const lastSyncedPlainRef = useRef(composerText);
  const savedRangeRef = useRef<Range | null>(null);
  const userMovedCaretRef = useRef(false);

  const [mountedChips, setMountedChips] = useState<MountedChipEntry[]>([]);
  const [hasPlainText, setHasPlainText] = useState(() => composerText.length > 0);
  const [hoverDetail, setHoverDetail] = useState<HoverDetailState | null>(null);
  const closeTimerRef = useRef<number | undefined>(undefined);

  const cancelCloseTimer = useCallback(() => {
    if (closeTimerRef.current !== undefined) {
      window.clearTimeout(closeTimerRef.current);
      closeTimerRef.current = undefined;
    }
  }, []);

  const scheduleClose = useCallback(() => {
    cancelCloseTimer();
    closeTimerRef.current = window.setTimeout(() => {
      closeTimerRef.current = undefined;
      setHoverDetail(null);
    }, 140);
  }, [cancelCloseTimer]);

  useEffect(() => cancelCloseTimer, [cancelCloseTimer]);

  useEffect(() => {
    if (hoverDetail && !picks.some((p) => p.id === hoverDetail.itemId)) {
      setHoverDetail(null);
    }
  }, [picks, hoverDetail]);

  const syncPlainTextToRuntime = useCallback(() => {
    const editor = editorRef.current;
    if (!editor) return;
    const segments = readSegmentsFromContainer(editor);
    const plain = extractPlainTextFromSegments(segments);
    if (segments.length > 0) {
      DRAFT_SEGMENTS_BY_RUNTIME.set(aui as unknown as object, segments);
    } else {
      DRAFT_SEGMENTS_BY_RUNTIME.delete(aui as unknown as object);
    }
    setHasPlainText(plain.trim().length > 0);
    lastSyncedPlainRef.current = plain;
    try {
      aui.composer.setText(plain);
    } catch {
      // ignore if composer context unmounted
    }
  }, [aui]);

  const saveSelectionIfInsideEditor = useCallback(() => {
    if (typeof window === "undefined") return;
    const editor = editorRef.current;
    const sel = window.getSelection();
    if (!editor || !sel || sel.rangeCount === 0) return;
    const range = sel.getRangeAt(0);
    if (editor.contains(range.commonAncestorContainer)) {
      savedRangeRef.current = range.cloneRange();
    }
  }, []);

  // Reconcile mounted chip DOM spans with `picks` prop without touching user-typed text nodes.
  useLayoutEffect(() => {
    if (
      typeof document === "undefined" ||
      typeof document.createElement !== "function"
    ) {
      return;
    }
    const editor = editorRef.current;
    if (!editor) return;

    const desiredIds = new Set(picks.map((p) => p.id));
    let changed = false;

    const makeChipHost = (pick: PickAttachment): HTMLSpanElement => {
      const host = document.createElement("span");
      host.setAttribute("data-pick-id", pick.id);
      host.setAttribute("data-testid", `pick-capsule-${pick.seq ?? 1}`);
      host.setAttribute("contenteditable", "false");
      host.style.display = "inline-flex";
      host.style.verticalAlign = "middle";
      host.style.margin = "0 4px 2px 0";
      host.style.lineHeight = "1";
      host.style.userSelect = "none";
      return host;
    };

    // 0. On initial mount (e.g. after switching Horizontal <-> Vertical layout), restore any
    //    unsent text + interleaved capsule positions captured before the previous composer unmounted.
    if (!draftRestoredRef.current) {
      draftRestoredRef.current = true;
      if (editor.childNodes.length === 0) {
        const savedSegments = DRAFT_SEGMENTS_BY_RUNTIME.get(aui as unknown as object);
        const fallbackSegments: ComposerSegment[] | undefined =
          savedSegments && savedSegments.length > 0
            ? savedSegments
            : composerText
              ? [{ kind: "text", text: composerText }]
              : undefined;
        if (fallbackSegments && fallbackSegments.length > 0) {
          const picksById = new Map(picks.map((p) => [p.id, p]));
          const restoredNodes = buildRestoredDraftNodes(
            document,
            fallbackSegments,
            picksById,
            (pick) => {
              const host = makeChipHost(pick);
              chipHostsRef.current.set(pick.id, host);
              return host;
            },
          );
          for (const node of restoredNodes) {
            editor.appendChild(node);
          }
          if (restoredNodes.length > 0) {
            changed = true;
          }
        }
      }
    }

    // 1. Remove stale chip spans whose pick ID disappeared
    for (const [id, host] of Array.from(chipHostsRef.current.entries())) {
      if (!desiredIds.has(id)) {
        host.remove();
        chipHostsRef.current.delete(id);
        changed = true;
      }
    }

    stripEmptySentinelNodes(editor);

    // 2. Insert newly added picks at saved caret only when user intentionally positioned caret in text;
    //    otherwise strictly append left-to-right, top-to-bottom.
    let lastAddedHost: HTMLSpanElement | null = null;
    for (const pick of picks) {
      if (chipHostsRef.current.has(pick.id)) {
        const existing = chipHostsRef.current.get(pick.id)!;
        existing.setAttribute("data-testid", `pick-capsule-${pick.seq ?? 1}`);
        continue;
      }
      const host = makeChipHost(pick);

      const existingCount = editor.querySelectorAll("[data-pick-id]").length;
      const hasTypedText =
        extractPlainTextFromSegments(readSegmentsFromContainer(editor)).trim()
          .length > 0;
      const saved = savedRangeRef.current;
      const savedValid = Boolean(
        saved &&
          editor.contains(saved.commonAncestorContainer) &&
          document.activeElement === editor,
      );
      const allowCaretInsert =
        savedValid &&
        shouldInsertChipAtCaret({
          hasTypedText,
          userMovedCaret: userMovedCaretRef.current,
          existingChipCount: existingCount,
          caretOffsetIsZero: saved ? isCaretAtEditorStart(editor, saved) : true,
        });

      let insertedAtCaret = false;
      if (allowCaretInsert && saved) {
        try {
          const clone = saved.cloneRange();
          clone.collapse(false);
          clone.insertNode(host);
          insertedAtCaret = true;
        } catch {
          insertedAtCaret = false;
        }
      }
      if (!insertedAtCaret) {
        stripEmptySentinelNodes(editor);
        editor.appendChild(host);
      }

      chipHostsRef.current.set(pick.id, host);
      lastAddedHost = host;
      changed = true;
    }

    if (lastAddedHost) {
      userMovedCaretRef.current = false;
      moveCaretAfterNode(editor, lastAddedHost);
      saveSelectionIfInsideEditor();
    }

    if (picks.length === 0 && (editor.textContent ?? "").trim() === "") {
      userMovedCaretRef.current = false;
      editor.replaceChildren();
    }

    if (changed) {
      const nextEntries: MountedChipEntry[] = [];
      editor.querySelectorAll<HTMLSpanElement>("[data-pick-id]").forEach((el) => {
        const id = el.dataset.pickId;
        if (id && desiredIds.has(id)) {
          nextEntries.push({ pickId: id, host: el });
        }
      });
      setMountedChips(nextEntries);
      syncPlainTextToRuntime();

      const domOrder = nextEntries.map((e) => e.pickId);
      const propOrder = picks.map((p) => p.id);
      if (
        onReorderPicks &&
        domOrder.length === propOrder.length &&
        domOrder.some((id, idx) => id !== propOrder[idx])
      ) {
        onReorderPicks(domOrder);
      }
    }
  }, [onReorderPicks, picks, saveSelectionIfInsideEditor, syncPlainTextToRuntime]);

  // Synchronize external runtime clears (e.g. inline quick-search `handleCite` setting composer.text = "")
  // while preserving all inline pick chips and wiping empty <br> sentinels.
  useEffect(() => {
    const editor = editorRef.current;
    if (!editor || isComposingRef.current) return;

    if (composerText === "" && lastSyncedPlainRef.current !== "") {
      for (const child of Array.from(editor.childNodes)) {
        if (
          child.nodeType === Node.ELEMENT_NODE &&
          (child as HTMLElement).dataset?.pickId
        ) {
          continue;
        }
        editor.removeChild(child);
      }
      stripEmptySentinelNodes(editor);
      const remaining = readSegmentsFromContainer(editor);
      if (remaining.length > 0) {
        DRAFT_SEGMENTS_BY_RUNTIME.set(aui as unknown as object, remaining);
      } else {
        DRAFT_SEGMENTS_BY_RUNTIME.delete(aui as unknown as object);
      }
      lastSyncedPlainRef.current = "";
      setHasPlainText(false);
    }
  }, [aui, composerText]);

  // Snapshot unsent draft on unmount (e.g. mid-IME orientation switch before compositionEnd fires).
  useLayoutEffect(() => {
    return () => {
      const editor = editorRef.current;
      if (!editor) return;
      const segments = readSegmentsFromContainer(editor);
      if (segments.length > 0) {
        DRAFT_SEGMENTS_BY_RUNTIME.set(aui as unknown as object, segments);
      }
    };
  }, [aui]);

  const clearEditorAfterSubmit = useCallback(() => {
    const editor = editorRef.current;
    if (editor) {
      editor.replaceChildren();
    }
    DRAFT_SEGMENTS_BY_RUNTIME.delete(aui as unknown as object);
    chipHostsRef.current.clear();
    savedRangeRef.current = null;
    userMovedCaretRef.current = false;
    lastSyncedPlainRef.current = "";
    setMountedChips([]);
    setHasPlainText(false);
    try {
      aui.composer.setText("");
    } catch {
      // ignore
    }
  }, [aui]);

  const submitting = useRef(false);
  const [pending, setPending] = useState(false);
  const handleSubmit = useCallback(async () => {
    if (submitting.current || disabled) return;
    const editor = editorRef.current;
    const segments = editor ? readSegmentsFromContainer(editor) : [];
    const payload = serializeInlineSubmission(segments, picks);
    if (!payload.displayText && payload.orderedPickIds.length === 0) {
      return;
    }
    submitting.current = true;
    setPending(true);
    setHoverDetail(null);
    try {
      const accepted = await onSubmitPayload(payload);
      if (accepted === false || editor !== editorRef.current) return;
      if (accepted === undefined) {
        clearEditorAfterSubmit();
      } else {
        // Clear text before chip reconciliation can resync it into the runtime.
        // The parent removes acknowledged chips. Keep picks added during IPC.
        for (const child of Array.from(editor?.childNodes ?? [])) {
          if (child instanceof HTMLElement && child.dataset.pickId) continue;
          child.remove();
        }
        userMovedCaretRef.current = false;
        savedRangeRef.current = null;
        syncPlainTextToRuntime();
      }
    } finally {
      submitting.current = false;
      setPending(false);
    }
  }, [clearEditorAfterSubmit, disabled, onSubmitPayload, picks, syncPlainTextToRuntime]);

  useEffect(() => {
    if (typeof window === "undefined") return;
    const onSetDraft = (e: Event) => {
      const text = (e as CustomEvent<{ text?: string }>).detail?.text;
      if (typeof text !== "string") return;
      const editor = editorRef.current;
      if (!editor) return;
      const nodes = Array.from(editor.childNodes);
      for (const n of nodes) {
        if (
          n.nodeType === Node.ELEMENT_NODE &&
          (n as HTMLElement).dataset?.pickId
        ) {
          continue;
        }
        n.parentNode?.removeChild(n);
      }
      const clean = safeInlinePromptText(text);
      if (clean) {
        editor.appendChild(document.createTextNode(clean));
      }
      syncPlainTextToRuntime();
      focusEditorAtEnd(editor);
      saveSelectionIfInsideEditor();
    };
    window.addEventListener("atp:set-draft", onSetDraft);
    return () => window.removeEventListener("atp:set-draft", onSetDraft);
  }, [saveSelectionIfInsideEditor, syncPlainTextToRuntime]);

  useImperativeHandle(
    ref,
    () => ({
      submit: handleSubmit,
      focus: () => {
        if (editorRef.current) {
          focusEditorAtEnd(editorRef.current);
          saveSelectionIfInsideEditor();
        }
      },
      getSegments: () => readSegmentsFromContainer(editorRef.current),
    }),
    [handleSubmit, saveSelectionIfInsideEditor],
  );

  const handleEditorInput = useCallback(() => {
    const editor = editorRef.current;
    if (!editor) return;
    userMovedCaretRef.current = true;

    // Detect if native editing (e.g. Ctrl+A -> Backspace or Backspace over chip) removed any mounted chip spans
    const remainingIds = new Set<string>();
    editor.querySelectorAll<HTMLElement>("[data-pick-id]").forEach((el) => {
      if (el.dataset.pickId) remainingIds.add(el.dataset.pickId);
    });
    const removedIds: string[] = [];
    for (const [id] of Array.from(chipHostsRef.current.entries())) {
      if (!remainingIds.has(id)) {
        chipHostsRef.current.delete(id);
        removedIds.push(id);
      }
    }
    if (removedIds.length > 0) {
      setMountedChips((prev) =>
        prev.filter((entry) => remainingIds.has(entry.pickId)),
      );
      if (
        removedIds.length === picks.length &&
        picks.length > 1 &&
        onClearPicks
      ) {
        onClearPicks();
      } else {
        for (const id of removedIds) {
          onRemovePick?.(id);
        }
      }
    }

    if (remainingIds.size === 0 && (editor.textContent ?? "") === "") {
      stripEmptySentinelNodes(editor);
    }

    saveSelectionIfInsideEditor();
    syncPlainTextToRuntime();
  }, [onClearPicks, onRemovePick, picks.length, saveSelectionIfInsideEditor, syncPlainTextToRuntime]);

  const handleEditorKeyDown = useCallback(
    (e: KeyboardEvent<HTMLDivElement>) => {
      onKeyDown?.(e);
      if (e.defaultPrevented) return;

      if (
        e.key === "Enter" &&
        !e.shiftKey &&
        !e.nativeEvent.isComposing &&
        !isComposingRef.current
      ) {
        e.preventDefault();
        handleSubmit();
        return;
      }

      // Reliable single-Backspace deletion when cursor is right after an inline pick chip
      if (e.key === "Backspace" && typeof window !== "undefined") {
        const sel = window.getSelection();
        const editor = editorRef.current;
        if (sel && sel.isCollapsed && editor && sel.rangeCount > 0) {
          const range = sel.getRangeAt(0);
          let targetPickEl: HTMLElement | null = null;
          if (
            range.startContainer === editor &&
            range.startOffset > 0
          ) {
            const prevNode = editor.childNodes[range.startOffset - 1];
            if (
              prevNode instanceof HTMLElement &&
              prevNode.dataset.pickId
            ) {
              targetPickEl = prevNode;
            }
          } else if (
            range.startContainer.nodeType === Node.TEXT_NODE &&
            range.startOffset === 0
          ) {
            const prevSib = range.startContainer.previousSibling;
            if (prevSib instanceof HTMLElement && prevSib.dataset.pickId) {
              targetPickEl = prevSib;
            }
          }
          if (targetPickEl?.dataset.pickId) {
            e.preventDefault();
            const pickId = targetPickEl.dataset.pickId;
            targetPickEl.remove();
            chipHostsRef.current.delete(pickId);
            setMountedChips((prev) => prev.filter((c) => c.pickId !== pickId));
            onRemovePick?.(pickId);
            syncPlainTextToRuntime();
          }
        }
      }
    },
    [handleSubmit, onKeyDown, onRemovePick, syncPlainTextToRuntime],
  );

  const handlePaste = useCallback(
    (e: ClipboardEvent<HTMLDivElement>) => {
      e.preventDefault();
      const plain = safeInlinePromptText(
        e.clipboardData.getData("text/plain") ?? "",
      );
      if (!plain || typeof window === "undefined") return;
      const sel = window.getSelection();
      if (!sel || sel.rangeCount === 0) return;
      const range = sel.getRangeAt(0);
      range.deleteContents();
      const textNode = document.createTextNode(plain);
      range.insertNode(textNode);
      range.setStartAfter(textNode);
      range.collapse(true);
      sel.removeAllRanges();
      sel.addRange(range);
      saveSelectionIfInsideEditor();
      syncPlainTextToRuntime();
    },
    [saveSelectionIfInsideEditor, syncPlainTextToRuntime],
  );

  const { isLight, radiusCls, pillCls, hoverCardCls } =
    getPickCapsuleSkinClasses(scheme, polarity);
  const picksById = new Map<string, PickAttachment>(picks.map((p) => [p.id, p]));
  const showEmptyPlaceholder = !hasPlainText && picks.length === 0;
  const showClearAll = shouldShowInlineClearAll(picks.length) && Boolean(onClearPicks);

  const editorHeightCls = compact
    ? "min-h-[26px] max-h-24 text-[13.5px] leading-6"
    : "min-h-[28px] max-h-24 text-[14px] leading-6";

  const renderChipInner = (pick: PickAttachment, visualIndex: number) => {
    const formatted = formatCapsulePresentation(pick, visualIndex, {
      maxVisualUnits: compact ? 10 : 12,
    });
    const accent = isLight ? formatted.accentLight : formatted.accentDark;
    const safePillLabel = safeCapsuleMetaText(formatted.pillLabel);
    const safeSeqLabel = safeCapsuleMetaText(formatted.circledSeq);

    return (
      <span
        data-capsule-trigger="true"
        onMouseDown={(e) => {
          // Keep focus inside composer rather than stealing selection to chip DOM
          e.preventDefault();
        }}
        onMouseEnter={(e) => {
          cancelCloseTimer();
          if (typeof window === "undefined") return;
          const rect = e.currentTarget.getBoundingClientRect();
          const cardWidth = Math.min(
            HOVER_CARD_WIDTH,
            Math.max(220, window.innerWidth - 24),
          );
          const pos = computeHoverCardPosition(
            {
              left: rect.left,
              top: rect.top,
              right: rect.right,
              bottom: rect.bottom,
              width: rect.width,
              height: rect.height,
            },
            window.innerWidth,
            window.innerHeight,
            cardWidth,
            HOVER_CARD_EST_HEIGHT,
          );
          setHoverDetail({
            itemId: pick.id,
            formatted,
            placement: pos,
            anchorTop: rect.top,
            anchorBottom: rect.bottom,
            cardWidth,
          });
        }}
        onMouseLeave={scheduleClose}
        className={`group/pill inline-flex ${compact ? "max-w-[116px]" : "max-w-[136px]"} items-center gap-1 border py-[1px] pr-1 pl-1.5 text-[11.5px] leading-[18px] transition-colors ${radiusCls} ${pillCls}`}
      >
        <CategoryMicroIcon category={formatted.category} color={accent} />
        <span
          className="shrink-0 font-semibold tabular-nums"
          style={{ color: accent }}
        >
          {safeSeqLabel}
        </span>
        <span className="truncate font-medium">{safePillLabel}</span>
        {onRemovePick && (
          <button
            type="button"
            data-testid={`pick-capsule-remove-${pick.seq ?? visualIndex + 1}`}
            aria-label={`移除 ${formatted.fullBadgeText}`}
            onMouseDown={(e) => {
              e.preventDefault();
              e.stopPropagation();
            }}
            onClick={(e) => {
              e.stopPropagation();
              cancelCloseTimer();
              setHoverDetail(null);
              if (!submitting.current) onRemovePick(pick.id);
            }}
            className={`ml-0.5 inline-flex size-4 shrink-0 items-center justify-center rounded-full opacity-65 transition-opacity group-hover/pill:opacity-100 ${
              isLight
                ? "hover:bg-black/10 hover:text-[#0F172A]"
                : "hover:bg-white/15 hover:text-white"
            }`}
          >
            <X className="size-2.5" />
          </button>
        )}
      </span>
    );
  };

  // Server-side / test fallback rendering (node:test without real DOM element creation)
  const isServerEnv =
    typeof document === "undefined" ||
    typeof document.createElement !== "function";

  return (
    <div className="relative flex min-w-0 flex-1 items-center gap-1.5">
      <div className="relative min-w-0 flex-1">
        {showEmptyPlaceholder && (
          <span
            aria-hidden="true"
            className={`pointer-events-none absolute top-0.5 right-0 left-0 truncate select-none ${
              compact ? "text-[13.5px] leading-6" : "text-[14px] leading-6"
            } ${
              isLight ? "text-[#94A3B8]" : "text-[#6D778B]"
            }`}
          >
            {placeholder}
          </span>
        )}

        <div
          ref={editorRef}
          role="textbox"
          aria-multiline="true"
          aria-label={placeholder}
          data-testid="inline-capsule-composer"
          aria-busy={pending}
          contentEditable={!isServerEnv && !disabled}
          aria-readonly={pending}
          onBeforeInput={(e) => { if (submitting.current) e.preventDefault(); }}
          onCut={(e) => { if (submitting.current) e.preventDefault(); }}
          onDrop={(e) => { if (submitting.current) e.preventDefault(); }}
          suppressContentEditableWarning
          onFocus={() => {
            onFocus?.();
            saveSelectionIfInsideEditor();
          }}
          onBlur={() => {
            isComposingRef.current = false;
            saveSelectionIfInsideEditor();
          }}
          onInput={handleEditorInput}
          onKeyDown={(e) => { if (submitting.current) e.preventDefault(); else handleEditorKeyDown(e); }}
          onKeyUp={(e) => {
            if (
              matchesNavOrEditKey(e.key)
            ) {
              userMovedCaretRef.current = true;
            }
            saveSelectionIfInsideEditor();
          }}
          onMouseUp={() => {
            userMovedCaretRef.current = true;
            saveSelectionIfInsideEditor();
          }}
          onPaste={(e) => { if (submitting.current) e.preventDefault(); else handlePaste(e); }}
          onCompositionStart={(e) => {
            isComposingRef.current = true;
            onCompositionStart?.(e);
          }}
          onCompositionEnd={(e) => {
            isComposingRef.current = false;
            onCompositionEnd?.(e);
            syncPlainTextToRuntime();
          }}
          className={`w-full overflow-x-hidden overflow-y-auto bg-transparent py-0.5 whitespace-pre-wrap break-words outline-none ${editorHeightCls} ${className}`}
        >
          {isServerEnv
            ? picks.map((pick, idx) => (
                <span
                  key={pick.id}
                  data-pick-id={pick.id}
                  data-testid={`pick-capsule-${pick.seq ?? idx + 1}`}
                  className="mr-1 inline-flex align-middle"
                >
                  {renderChipInner(pick, idx)}
                </span>
              ))
            : null}
        </div>
      </div>

      {showClearAll && (
        <button
          type="button"
          data-testid="inline-picks-clear-all"
          onClick={() => {
            cancelCloseTimer();
            setHoverDetail(null);
            if (!submitting.current) onClearPicks?.();
          }}
          className={`inline-flex shrink-0 items-center px-1.5 py-0.5 text-[11.5px] transition-colors ${
            isLight
              ? "text-[#64748B] hover:text-[#0F172A]"
              : "text-[#8A94A6] hover:text-white"
          }`}
        >
          清空
        </button>
      )}

      {!isServerEnv &&
        mountedChips.map((entry, idx) => {
          const pick = picksById.get(entry.pickId);
          if (!pick) return null;
          return createPortal(renderChipInner(pick, idx), entry.host, entry.pickId);
        })}

      {hoverDetail &&
        !isServerEnv &&
        createPortal(
          <>
            <div
              data-atp-hit="popup"
              aria-hidden="true"
              onMouseEnter={cancelCloseTimer}
              onMouseLeave={scheduleClose}
              style={{
                left: hoverDetail.placement.left,
                top:
                  hoverDetail.placement.placement === "above"
                    ? Math.max(0, Math.floor(hoverDetail.anchorTop) - 10)
                    : Math.floor(hoverDetail.anchorBottom) - 2,
                width: hoverDetail.cardWidth,
                height: 12,
              }}
              className="fixed z-[89] bg-transparent"
            />
            <div
              data-atp-hit="popup"
              data-capsule-detail="true"
              data-testid="pick-capsule-hover-detail"
              role="tooltip"
              onMouseEnter={cancelCloseTimer}
              onMouseLeave={scheduleClose}
              style={{
                left: hoverDetail.placement.left,
                ...(hoverDetail.placement.placement === "above"
                  ? {
                      bottom: Math.max(
                        12,
                        Math.round(window.innerHeight - hoverDetail.anchorTop + 6),
                      ),
                    }
                  : {
                      top: Math.max(12, Math.round(hoverDetail.anchorBottom + 6)),
                    }),
                width: hoverDetail.cardWidth,
              }}
              className={`fixed z-[90] flex flex-col gap-1.5 p-3 text-xs leading-relaxed ${hoverCardCls}`}
            >
              <PickCapsuleHoverDetailCard
                formatted={hoverDetail.formatted}
                isLight={isLight}
              />
            </div>
          </>,
          document.body,
        )}
    </div>
  );
});
