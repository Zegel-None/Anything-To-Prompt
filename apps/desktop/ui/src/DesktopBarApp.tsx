import { SessionTurns, reduceReply, type Receipt } from "./sessionTurns";
import { flushSync } from "react-dom";
import { QuickContext, useQuickSessions } from "./useQuickSessions";
import { acceptedTarget, describe, isReal, resolveExact, sameTarget, type Catalog, type Shortcut } from "./quickSessions";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import {
  HARNESS_LIST,
  HARNESS_MATRIX,
  INITIAL_MESSAGES,
  PICK_POOL_12,
  disposedSessionKey,
  filterDisposedSessionsFromCatalog,
  makeDefaultSelection,
  makeEmptyLiveHarnessDef,
  mergePendingSessionsIntoCatalog,
  normalizeNewSessionTitle,
  pendingSessionKey,
  resolveSelectionLabels,
  upsertOptimisticWorkspace,
  type CommandSelection,
  type CompanyHarnessId,
  type DockSide,
  type HarnessMatrixDef,
  type PendingSessionEntry,
  type SchemeId,
  type ThemePolarity,
  type ThemePreference,
} from "./commandMatrix";
import type { CapturedGeometry, ChatTurn, PickAttachment } from "./harnesses";
import { formatCircledSeq } from "./capsuleFormat";
import {
  orderPicksByIds,
  type InlineSubmissionPayload,
  remainingDraftPicks,
  contextIntent,
} from "./inlineComposerModel";
import {
  DEFAULT_MOTION_PARAMS,
  type BarOrientation,
  type DockEdge,
  type DockMotionParams,
} from "./motionConfig";
import {
  DockMotionShell,
  type AnchorOffset,
  type TriggerReason,
} from "./components/DockMotionShell";
import {
  SchemeHorizontalBar,
  SchemeVerticalDock,
} from "./components/FourSchemes";
import { HarnessRuntime } from "./components/HarnessRuntime";
import { LiquidGlassSvgDefs } from "./components/LiquidGlassSvgDefs";
import {
  buildTurnContextRouter,
  cancelHarnessTurn,
  captureDesktopBackdrop,
  setBackdropStreamActive,
  disposeHarnessSession,
  focusBarWindow,
  fromBackendHarness,
  getActiveHarness,
  getAntigravityBridgeStatus,
  getAppSettings,
  getCodexBridgeStatus,
  getWebCodexBridgeStatus,
  getMonitorMetrics,
  isTauriRuntime,
  listenTauriEvent,
  loadHarnessAvailability,
  loadHarnessLiveMatrix,
  loadHarnessMessages,
  loadHarnessSessionState,
  parseApprovalRequestPayload,
  pickWorkspaceFolder,
  queryHarnessSessionRunning,
  quickSearchBuildCapsule,
  registerHarnessWorkspace,
  reportBarDiagnostic,
  reportCapsulesCount,
  respondHarnessApproval,
  restartWebCodexBridge,
  sendHarnessPrompt,
  setActiveHarness,
  setBarHitRects,
  setBarVisibilityState,
  setAntigravityBridgeEnabled,
  setCodexBridgeEnabled,
  syncHarnessPrefs,
  toBackendHarness,
  updateAppSettings,
  type HarnessApprovalRequestPayload,
  type HarnessAvailabilityDto,
  type HarnessStreamEventPayload,
  type HarnessSyncPushPayload,
  type MonitorMetricsDip,
  type PickCapturedPayload,
  type SearchHitDto,
  type WebCodexBridgeStatusDto,
} from "./tauriBridge";
import {
  buildFallbackQuickSearchCapsule,
  inferQuickSearchCapsuleCategory,
} from "./quickSearchLogic";
import {
  HIT_RECT_SYNC_DELAYS_MS,
  clampAnchorOffsetToViewport,
  collectActiveHitRectsFromSpecs,
  computeEffectiveVerticalHeight,
  enforceEdgeRule,
  matchSessionModelAndEffort,
  normalizeTaskbarInsets,
  resolveDockEdgeChange,
  resolveExternalDockEdge,
  resolveNextLockedOpenOnExpand,
  resolveOrientationSwitch,
  shouldPushHitRects,
  type RawHitElementSpec,
  type TaskbarInsetsDip,
} from "./dockStateLogic";

const PREFS_STORAGE_KEY = "atp.desktop.bar.prefs.v1";

export interface PersistedHarnessSelection {
  workspace?: string;
  session?: string;
}

export type PersistedHarnessSelectionMap = Partial<
  Record<CompanyHarnessId, PersistedHarnessSelection>
>;

interface PersistedPrefs {
  scheme: SchemeId;
  themePreference: ThemePreference;
  orientation: BarOrientation;
  edge: DockEdge;
  horizontalWidth: number;
  verticalWidth: number;
  verticalHeight: number;
  anchorOffset: AnchorOffset;
  pinned: boolean;
  hideBarDuringPick: boolean;
  liquidGlassLowSpec: boolean;
  harness: CompanyHarnessId;
  harnessSelections: PersistedHarnessSelectionMap;
}

const DEFAULT_PREFS: PersistedPrefs = {
  scheme: "liquid",
  themePreference: "system",
  orientation: "horizontal",
  edge: "bottom",
  horizontalWidth: 640,
  verticalWidth: 380,
  verticalHeight: 540,
  anchorOffset: { x: 0, y: 0 },
  pinned: false,
  hideBarDuringPick: false,
  liquidGlassLowSpec: false,
  harness: "antigravity",
  harnessSelections: {},
};

const DEFAULT_TASKBAR_INSETS: TaskbarInsetsDip = {
  top: 0,
  bottom: DEFAULT_MOTION_PARAMS.taskbarHeightPx,
  left: 0,
  right: 0,
};

const DECORATIVE_LIQUID_CLASSES = [
  "liquid-refract-bg",
  "liquid-refract-canvas",
  "liquid-lit-glow",
  "liquid-vl-wrap",
  "liquid-vl-beam",
];
const DECORATIVE_LIQUID_SELECTOR =
  ".liquid-refract-bg, .liquid-refract-canvas, .liquid-lit-glow, .liquid-vl-wrap, .liquid-vl-beam";

const PICK_ACCENT_PALETTE = ["#2563EB", "#D97706", "#059669", "#7C3AED"] as const;

export type PickCapturedEventPayload = Omit<PickCapturedPayload, "title"> & {
  title?: string;
  displayName?: string;
  subtitle?: string;
  geometry?: CapturedGeometry;
  cuaReady?: boolean;
};

const PICK_PROMPT_SEQ_RE = /\[DSB-PICK\s+(?:#|seq=)(\d+)/i;

export function resolveCapturedPickSeq(
  payload: PickCapturedEventPayload | undefined,
  fallbackSeq: number,
): number {
  const prompt = payload?.promptText ?? "";
  const m = prompt.match(PICK_PROMPT_SEQ_RE);
  if (m && m[1]) {
    const parsed = Number.parseInt(m[1], 10);
    if (Number.isFinite(parsed) && parsed > 0) {
      return parsed;
    }
  }
  for (const raw of [payload?.appName, payload?.title]) {
    const first = Array.from((raw ?? "").trim())[0];
    if (!first) continue;
    const cp = first.codePointAt(0);
    if (cp !== undefined && cp >= 0x2460 && cp <= 0x2473) {
      return cp - 0x2460 + 1;
    }
  }
  return fallbackSeq;
}

export function buildPickAttachmentFromCapturedPayload(
  payload: PickCapturedEventPayload | undefined,
  seq: number,
  nowMs = Date.now(),
): PickAttachment | null {
  if (!payload) return null;
  const rawTitle = (payload.title ?? "").trim();
  const rawDisplayName = (payload.displayName ?? "").trim();
  const rawSummary = (payload.summary ?? "").trim();
  if (!rawTitle && !rawDisplayName && !rawSummary) return null;

  const resolvedSeq = resolveCapturedPickSeq(payload, seq);
  const rawSubtitle = (payload.subtitle ?? "").trim();
  const resolvedTitle = rawTitle || rawDisplayName || rawSummary;
  return {
    id: payload.id || `pick-${nowMs}-${resolvedSeq}`,
    title: resolvedTitle,
    displayName: rawDisplayName || undefined,
    subtitle: rawSubtitle || undefined,
    geometry: payload.geometry,
    cuaReady: typeof payload.cuaReady === "boolean" ? payload.cuaReady : undefined,
    summary: rawSummary || resolvedTitle,
    category: payload.category,
    categoryLabel: payload.categoryLabel,
    seq: resolvedSeq,
    appName: payload.appName || "屏幕拾取",
    kind: payload.kind || "region",
    resolution: payload.resolution || "已截取",
    accentColor: PICK_ACCENT_PALETTE[resolvedSeq % PICK_ACCENT_PALETTE.length],
    imagePaths: payload.imagePaths ?? [],
    promptText: payload.promptText,
  };
}

export function applyPickPatchToList(
  prev: PickAttachment[],
  patch: PickCapturedEventPayload | undefined,
): PickAttachment[] {
  const patchId = patch?.id?.trim();
  if (!patch || !patchId) return prev;
  const idx = prev.findIndex((p) => p.id === patchId);
  if (idx < 0) return prev;
  const cur = prev[idx];
  const rawTitle = (patch.title ?? "").trim();
  const rawDisplayName = (patch.displayName ?? "").trim();
  const rawSummary = (patch.summary ?? "").trim();
  const rawSubtitle = (patch.subtitle ?? "").trim();
  const updated: PickAttachment = {
    ...cur,
    title: rawTitle || cur.title,
    displayName: rawDisplayName || cur.displayName,
    subtitle: rawSubtitle || cur.subtitle,
    geometry: patch.geometry ?? cur.geometry,
    cuaReady:
      typeof patch.cuaReady === "boolean" ? patch.cuaReady : cur.cuaReady,
    summary: rawSummary || cur.summary,
    category: patch.category || cur.category,
    categoryLabel: patch.categoryLabel || cur.categoryLabel,
    resolution: patch.resolution || cur.resolution,
    imagePaths: patch.imagePaths && patch.imagePaths.length > 0 ? patch.imagePaths : cur.imagePaths,
    promptText: patch.promptText || cur.promptText,
  };
  const next = [...prev];
  next[idx] = updated;
  return next;
}

const LEADING_PICK_BADGE_RE =
  /^(?:[\u2460-\u2473\u3251-\u325F\u32B1-\u32BF]|#\d+|\(\d+\))\s+/;
const PURE_PICK_BADGE_RE =
  /^(?:[\u2460-\u2473\u3251-\u325F\u32B1-\u32BF]|#\d+|\(\d+\))$/;
const DSB_PICK_HEADER_RE = /\[DSB-PICK\s+(?:#|seq=)\d+[^\]]*\]/i;
const DSB_PICK_BADGE_ATTR_RE =
  /(\bbadge=)(?:[\u2460-\u2473\u3251-\u325F\u32B1-\u32BF]|#\d+|\(\d+\))/i;

function rewriteLeadingPickBadge(raw: string, circled: string): string {
  return LEADING_PICK_BADGE_RE.test(raw)
    ? raw.replace(LEADING_PICK_BADGE_RE, `${circled} `)
    : raw;
}

function rewritePickPromptSeq(
  promptText: string | undefined,
  seq: number,
  circled: string,
): string | undefined {
  if (!promptText) return promptText;
  return promptText.replace(DSB_PICK_HEADER_RE, (header) =>
    header
      .replace(/(\[DSB-PICK\s+)(?:#|seq=)\d+/i, `$1#${seq}`)
      .replace(DSB_PICK_BADGE_ATTR_RE, `$1${circled}`),
  );
}

/**
 * Re-indexes surviving composer capsules strictly left-to-right / top-to-bottom (`1, 2, 3, ...`)
 * so deleting any middle or leading capsule immediately compacts remaining UI badges, `seq`,
 * and `[DSB-PICK #N]` prompt headers without leaving stale numbers like `⑤` before `②`.
 */
export function renumberPickAttachments(
  items: PickAttachment[],
): PickAttachment[] {
  return items.map((item, idx) => {
    const seq = idx + 1;
    const circled = formatCircledSeq(seq);
    const trimmedApp = (item.appName ?? "").trim();
    return {
      ...item,
      seq,
      accentColor: PICK_ACCENT_PALETTE[seq % PICK_ACCENT_PALETTE.length],
      title: rewriteLeadingPickBadge(item.title, circled),
      summary: item.summary
        ? rewriteLeadingPickBadge(item.summary, circled)
        : item.summary,
      appName: PURE_PICK_BADGE_RE.test(trimmedApp) ? circled : item.appName,
      promptText: rewritePickPromptSeq(item.promptText, seq, circled),
    };
  });
}

const BARE_EXCEL_A1_RE = /^[A-Za-z]{1,3}\d+(?::[A-Za-z]{1,3}\d+)?$/;
const DEDUP_EXCEL_A1_RE = /^([A-Za-z]{1,3}\d+(?::[A-Za-z]{1,3}\d+)?)(?:\((\d+)\))?$/i;

function extractExcelSourceFileKey(pick: PickAttachment): string {
  const prompt = pick.promptText ?? "";
  if (prompt) {
    for (const prefix of ["office_document_path:", "office_workbook:"]) {
      const m = prompt.match(new RegExp(`^${prefix}\\s*(.+)$`, "mi"));
      if (m && m[1]?.trim()) {
        return m[1].trim().toLowerCase();
      }
    }
  }
  return (pick.subtitle ?? "").trim().toLowerCase();
}

export function deduplicateExcelCapsuleDisplayName(
  existingPicks: PickAttachment[],
  incoming: PickAttachment,
): string {
  const rawName = (incoming.displayName ?? "").trim();
  if (!rawName || !BARE_EXCEL_A1_RE.test(rawName)) {
    return incoming.displayName ?? incoming.title;
  }
  const incomingBaseUpper = rawName.toUpperCase();
  const incomingKey = extractExcelSourceFileKey(incoming);
  const used = new Set<string>();

  for (const ex of existingPicks) {
    const exName = (ex.displayName ?? "").trim();
    if (!exName) continue;
    const m = exName.match(DEDUP_EXCEL_A1_RE);
    if (!m) continue;
    if (m[1].toUpperCase() !== incomingBaseUpper) continue;

    const exKey = extractExcelSourceFileKey(ex);
    if (incomingKey && exKey && exKey === incomingKey) {
      return exName;
    }
    used.add(exName.toUpperCase());
  }

  if (!used.has(incomingBaseUpper)) {
    return rawName;
  }
  let suffix = 1;
  while (used.has(`${rawName}(${suffix})`.toUpperCase())) {
    suffix += 1;
  }
  return `${rawName}(${suffix})`;
}

export function resolveInitialPickSeq(tauriMode: boolean): number {
  return tauriMode ? 0 : 2;
}

export function buildInitialCatalog(
  tauriMode: boolean,
): Partial<Record<CompanyHarnessId, HarnessMatrixDef>> {
  const catalog: Partial<Record<CompanyHarnessId, HarnessMatrixDef>> = {};
  for (const hid of HARNESS_LIST) {
    if (!tauriMode) {
      const def = HARNESS_MATRIX[hid];
      catalog[hid] = {
        ...def,
        workspaces: def.workspaces.map((w) => ({
          ...w,
          sessions: [...w.sessions],
        })),
      };
    } else {
      catalog[hid] = makeEmptyLiveHarnessDef(hid);
    }
  }
  return catalog;
}

export interface CodexStateChangePlan {
  ignore: boolean;
  statusText: string | null;
  refreshCatalog: boolean;
  refreshSession: boolean;
}

export function planCodexStateChange(
  activeHarness: CompanyHarnessId,
  activeSessionId: string,
  rawReason?: string,
): CodexStateChangePlan {
  if (activeHarness !== "codex") {
    return { ignore: true, statusText: null, refreshCatalog: false, refreshSession: false };
  }
  const reason = rawReason ?? "settings";
  return {
    ignore: false,
    statusText: reason === "writer-locks" ? "Codex 已释放会话，正在补写暂存设置…" : null,
    refreshCatalog: reason === "catalog",
    refreshSession: Boolean(activeSessionId) && activeSessionId !== "__new__",
  };
}

export interface HitMutationNodeLike {
  nodeType?: number;
  tagName?: string;
  classList?: { contains(cls: string): boolean };
  hasAttribute?: (name: string) => boolean;
  closest?: (selector: string) => unknown;
  querySelector?: (selector: string) => unknown;
}

export interface HitMutationRecordLike {
  type: string;
  attributeName?: string | null;
  target?: HitMutationNodeLike | null;
  addedNodes?: ArrayLike<HitMutationNodeLike>;
  removedNodes?: ArrayLike<HitMutationNodeLike>;
}

function isDecorativeLiquidNode(node: HitMutationNodeLike | null | undefined): boolean {
  if (!node || node.nodeType !== 1) return false;
  if (node.hasAttribute?.("data-atp-hit")) return false;
  if (DECORATIVE_LIQUID_CLASSES.some((cls) => node.classList?.contains(cls))) {
    return true;
  }
  return Boolean(node.closest?.(DECORATIVE_LIQUID_SELECTOR));
}

function nodeAffectsHitRects(node: HitMutationNodeLike | null | undefined): boolean {
  if (!node || node.nodeType !== 1 || isDecorativeLiquidNode(node)) return false;
  return Boolean(node.hasAttribute?.("data-atp-hit") || node.querySelector?.("[data-atp-hit]"));
}

export function shouldScheduleHitSyncFromMutations(
  records: ReadonlyArray<HitMutationRecordLike>,
): boolean {
  for (const rec of records) {
    if (rec.type === "attributes") {
      if (rec.attributeName === "data-atp-hit") return true;
      const targetTag = rec.target?.tagName?.toUpperCase();
      const targetIsEditable =
        targetTag === "TEXTAREA" ||
        targetTag === "INPUT" ||
        targetTag === "SELECT" ||
        Boolean(
          (rec.target as unknown as HTMLElement | undefined)?.isContentEditable ||
            rec.target?.closest?.('[contenteditable="true"], [contenteditable=""]'),
        );
      if (targetIsEditable) continue;
      if (nodeAffectsHitRects(rec.target)) return true;
      continue;
    }
    if (rec.type === "childList") {
      const target = rec.target;
      if (isDecorativeLiquidNode(target)) continue;
      const targetInHitTree = Boolean(
        target?.hasAttribute?.("data-atp-hit") ||
          target?.closest?.("[data-atp-hit]") ||
          target?.querySelector?.("[data-atp-hit]"),
      );
      let sawNonDecorativeNode = false;
      for (const list of [rec.addedNodes, rec.removedNodes]) {
        if (!list) continue;
        for (let i = 0; i < list.length; i++) {
          const n = list[i];
          if (isDecorativeLiquidNode(n)) continue;
          if (nodeAffectsHitRects(n)) return true;
          if (n?.nodeType === 1) sawNonDecorativeNode = true;
        }
      }
      if (targetInHitTree && sawNonDecorativeNode) return true;
    }
  }
  return false;
}

export function upsertHarnessSelectionMemory(
  prev: PersistedHarnessSelectionMap,
  harness: CompanyHarnessId,
  workspace: string,
  session: string,
  allowNew = false,
): PersistedHarnessSelectionMap {
  const cleanWs = workspace.trim();
  const cleanSess = session.trim();
  if (!allowNew && (!cleanSess || cleanSess === "__new__")) {
    if (!cleanWs || prev[harness]?.session) {
      return prev;
    }
  }
  const existing = prev[harness];
  const nextEntry: PersistedHarnessSelection = {};
  if (cleanWs) nextEntry.workspace = cleanWs;
  if (cleanSess) nextEntry.session = cleanSess;
  if (!nextEntry.workspace && !nextEntry.session) {
    return prev;
  }
  if (
    existing?.workspace === nextEntry.workspace &&
    existing?.session === nextEntry.session
  ) {
    return prev;
  }
  return {
    ...prev,
    [harness]: nextEntry,
  };
}

export function buildRestoredSelection(
  harness: CompanyHarnessId,
  catalog: Partial<Record<CompanyHarnessId, HarnessMatrixDef>>,
  memory: PersistedHarnessSelectionMap,
): CommandSelection {
  const base = makeDefaultSelection(harness, catalog);
  const saved = memory[harness];
  if (!saved) return base;
  const workspaces = catalog[harness]?.workspaces ?? [];
  let workspace = base.workspace;
  let matchedWs = workspaces.find((w) => w.id === saved.workspace);
  if (!matchedWs && saved.session && saved.session !== "__new__") {
    matchedWs = workspaces.find((w) =>
      w.sessions.some((s) => s.id === saved.session),
    );
  }
  if (matchedWs) {
    workspace = matchedWs.id;
  } else if (workspaces.length === 0 && saved.workspace) {
    workspace = saved.workspace;
  }

  let session = base.session;
  if (saved.session === "__new__") {
    session = "__new__";
  } else if (saved.session) {
    if (matchedWs?.sessions.some((s) => s.id === saved.session)) {
      session = saved.session;
    } else if (workspaces.length === 0) {
      session = saved.session;
    }
  }

  return {
    ...base,
    workspace,
    session,
  };
}

function normalizeWsMatchKey(raw: string): string {
  return raw.trim().replace(/\\/g, "/").replace(/\/+$/, "").toLowerCase();
}

export function resolveCatalogRefreshSelection(params: {
  hid: CompanyHarnessId;
  prev: CommandSelection;
  def: HarnessMatrixDef;
  workspacePaths: Record<string, string>;
  defaultModel?: string;
  defaultEffort?: string;
  preferredWorkspace?: string;
  saved?: PersistedHarnessSelection;
  sessionChosen: boolean;
}): { selection: CommandSelection; nextSessionChosen: boolean } {
  const {
    hid,
    prev,
    def,
    workspacePaths,
    defaultModel,
    defaultEffort,
    preferredWorkspace,
    saved,
    sessionChosen,
  } = params;
  const findWs = (target: string | undefined) => {
    if (!target) return undefined;
    const direct = def.workspaces.find((w) => w.id === target);
    if (direct) return direct;
    const normTarget = normalizeWsMatchKey(target);
    if (!normTarget) return undefined;
    return def.workspaces.find(
      (w) => normalizeWsMatchKey(workspacePaths[w.id] ?? "") === normTarget,
    );
  };

  const wsByPreferredOrPrev = findWs(preferredWorkspace || prev.workspace);
  const wsBySaved = findWs(saved?.workspace);
  const wsBySavedSession =
    saved?.session && saved.session !== "__new__"
      ? def.workspaces.find((w) =>
          w.sessions.some((s) => s.id === saved.session),
        )
      : undefined;
  const ws =
    wsByPreferredOrPrev ?? wsBySaved ?? wsBySavedSession ?? def.workspaces[0];

  const prevMatchedSess = ws?.sessions.find((s) => s.id === prev.session);
  const savedMatchedSess = ws?.sessions.find((s) => s.id === saved?.session);

  let nextSession = "__new__";
  let nextSessionChosen = sessionChosen;
  if (sessionChosen) {
    if (prev.session === "__new__") {
      nextSession = "__new__";
    } else if (prevMatchedSess) {
      nextSession = prevMatchedSess.id;
    } else if (saved?.session === "__new__") {
      nextSession = "__new__";
    } else if (savedMatchedSess) {
      nextSession = savedMatchedSess.id;
    } else {
      nextSession = ws?.sessions[0]?.id ?? "__new__";
    }
  } else if (saved?.session === "__new__") {
    nextSession = "__new__";
    nextSessionChosen = true;
  } else if (savedMatchedSess) {
    nextSession = savedMatchedSess.id;
    nextSessionChosen = true;
  } else if (ws?.sessions[0]?.id) {
    nextSession = ws.sessions[0].id;
    nextSessionChosen = true;
  }

  const model =
    def.models.find((m) => m.id === prev.model) ??
    (defaultModel
      ? def.models.find((m) => m.id === defaultModel)
      : undefined) ??
    def.models[0];
  const effort =
    model?.efforts.find((e) => e.id === prev.effort) ??
    (defaultEffort
      ? model?.efforts.find((e) => e.id === defaultEffort)
      : undefined) ??
    model?.efforts.find((e) => e.id === model.defaultEffort) ??
    model?.efforts[0];
  const perm =
    def.permissions.find((p) => p.id === prev.permission) ??
    def.permissions.find((p) => p.id === def.defaultPermission) ??
    def.permissions[0];

  const resolved: CommandSelection = {
    harness: hid,
    workspace: ws?.id ?? "",
    session: nextSession,
    model: model?.id ?? "",
    effort: effort?.id ?? "",
    permission: perm?.id ?? "",
  };
  const unchanged =
    resolved.harness === prev.harness &&
    resolved.workspace === prev.workspace &&
    resolved.session === prev.session &&
    resolved.model === prev.model &&
    resolved.effort === prev.effort &&
    resolved.permission === prev.permission;

  return {
    selection: unchanged ? prev : resolved,
    nextSessionChosen,
  };
}

export function shouldReportSessionDiagnostic(
  lastSignature: string | null,
  nextSignature: string,
): boolean {
  return lastSignature !== nextSignature;
}

function loadPersistedPrefs(): PersistedPrefs {
  try {
    const raw = window.localStorage.getItem(PREFS_STORAGE_KEY);
    if (!raw) return DEFAULT_PREFS;
    const parsed = JSON.parse(raw) as Partial<PersistedPrefs>;
    const orientation: BarOrientation =
      parsed.orientation === "vertical" ? "vertical" : "horizontal";
    const rawEdge: DockEdge =
      parsed.edge === "floating" ||
      parsed.edge === "top" ||
      parsed.edge === "bottom" ||
      parsed.edge === "left" ||
      parsed.edge === "right"
        ? parsed.edge
        : DEFAULT_PREFS.edge;
    const edge = enforceEdgeRule(orientation, rawEdge);
    const scheme: SchemeId =
      parsed.scheme === "daylight" ||
      parsed.scheme === "liquid" ||
      parsed.scheme === "linear" ||
      parsed.scheme === "terminal" ||
      parsed.scheme === "neumorphism"
        ? parsed.scheme
        : DEFAULT_PREFS.scheme;
    const themePreference: ThemePreference =
      parsed.themePreference === "light" ||
      parsed.themePreference === "dark" ||
      parsed.themePreference === "system"
        ? parsed.themePreference
        : DEFAULT_PREFS.themePreference;
    const harness: CompanyHarnessId =
      parsed.harness === "antigravity" ||
      parsed.harness === "codex" ||
      parsed.harness === "deepseek" ||
      parsed.harness === "claude" ||
      parsed.harness === "webcodex"
        ? parsed.harness
        : DEFAULT_PREFS.harness;
    const harnessSelections: PersistedHarnessSelectionMap = {};
    if (
      parsed.harnessSelections &&
      typeof parsed.harnessSelections === "object"
    ) {
      for (const hid of HARNESS_LIST) {
        const entry = (
          parsed.harnessSelections as Record<string, unknown>
        )[hid];
        if (entry && typeof entry === "object") {
          const ws =
            typeof (entry as { workspace?: unknown }).workspace === "string"
              ? (entry as { workspace: string }).workspace.trim()
              : "";
          const sess =
            typeof (entry as { session?: unknown }).session === "string"
              ? (entry as { session: string }).session.trim()
              : "";
          if (ws || sess) {
            harnessSelections[hid] = {
              ...(ws ? { workspace: ws } : {}),
              ...(sess ? { session: sess } : {}),
            };
          }
        }
      }
    }
    return {
      scheme,
      themePreference,
      orientation,
      edge,
      horizontalWidth:
        typeof parsed.horizontalWidth === "number"
          ? Math.max(440, Math.min(920, parsed.horizontalWidth))
          : DEFAULT_PREFS.horizontalWidth,
      verticalWidth:
        typeof parsed.verticalWidth === "number"
          ? Math.max(300, Math.min(560, parsed.verticalWidth))
          : DEFAULT_PREFS.verticalWidth,
      verticalHeight:
        typeof parsed.verticalHeight === "number"
          ? Math.max(320, Math.min(860, parsed.verticalHeight))
          : DEFAULT_PREFS.verticalHeight,
      anchorOffset:
        parsed.anchorOffset &&
        typeof parsed.anchorOffset.x === "number" &&
        typeof parsed.anchorOffset.y === "number"
          ? parsed.anchorOffset
          : { x: 0, y: 0 },
      pinned: Boolean(parsed.pinned),
      hideBarDuringPick: Boolean(parsed.hideBarDuringPick),
      liquidGlassLowSpec: Boolean(parsed.liquidGlassLowSpec),
      harness,
      harnessSelections,
    };
  } catch {
    return DEFAULT_PREFS;
  }
}

export function DesktopBarApp() {
  const initial = useMemo(() => loadPersistedPrefs(), []);
  const tauriMode = useMemo(() => isTauriRuntime(), []);

  const [scheme, setScheme] = useState<SchemeId>(initial.scheme);
  const [themePreference, setThemePreference] = useState<ThemePreference>(
    initial.themePreference,
  );
  const [systemDark, setSystemDark] = useState<boolean>(() =>
    typeof window !== "undefined" && typeof window.matchMedia === "function"
      ? window.matchMedia("(prefers-color-scheme: dark)").matches
      : false,
  );
  const [orientation, setOrientation] = useState<BarOrientation>(
    initial.orientation,
  );
  const [edge, setEdge] = useState<DockEdge>(initial.edge);
  const [horizontalWidth, setHorizontalWidth] = useState<number>(
    initial.horizontalWidth,
  );
  const [verticalWidth, setVerticalWidth] = useState<number>(
    initial.verticalWidth,
  );
  const [verticalHeight, setVerticalHeight] = useState<number>(
    initial.verticalHeight,
  );
  const [anchorOffset, setAnchorOffset] = useState<AnchorOffset>(
    initial.anchorOffset,
  );
  const [pinned, setPinned] = useState<boolean>(initial.pinned);
  const [hideBarDuringPick, setHideBarDuringPick] = useState<boolean>(
    initial.hideBarDuringPick,
  );
  const [allowSelfPick, setAllowSelfPick] = useState<boolean>(false);
  const [liquidGlassLowSpec, setLiquidGlassLowSpec] = useState<boolean>(
    initial.liquidGlassLowSpec,
  );
  const [backdropRefreshTick, setBackdropRefreshTick] = useState<number>(0);
  const [expanded, setExpanded] = useState<boolean>(true);
  const [lockedOpen, setLockedOpen] = useState<boolean>(true);
  const [panelOpen, setPanelOpen] = useState<boolean>(false);
  const [searchOpen, setSearchOpen] = useState<boolean>(false);
  const [nativePickerOpen, setNativePickerOpen] = useState<boolean>(false);
  const [interacting, setInteracting] = useState<boolean>(false);
  const [taskbarInsets, setTaskbarInsets] = useState<TaskbarInsetsDip>(
    DEFAULT_TASKBAR_INSETS,
  );
  const [fullscreenOccluded, setFullscreenOccluded] = useState<boolean>(false);
  const taskbarInsetsRef = useRef<TaskbarInsetsDip>(taskbarInsets);
  taskbarInsetsRef.current = taskbarInsets;
  const [stageViewport, setStageViewport] = useState<{ w: number; h: number }>(
    () => ({
      w: typeof window !== "undefined" && window.innerWidth > 0 ? window.innerWidth : 1920,
      h: typeof window !== "undefined" && window.innerHeight > 0 ? window.innerHeight : 1080,
    }),
  );
  const [stageFlushTick, setStageFlushTick] = useState<number>(0);
  const [workspaceModalOpen, setWorkspaceModalOpen] = useState<boolean>(false);
  const [workspaceModalHint, setWorkspaceModalHint] = useState<string>("");
  const [workspacePathInput, setWorkspacePathInput] = useState<string>("");

  const initialLiveCatalog = useMemo<
    Partial<Record<CompanyHarnessId, HarnessMatrixDef>>
  >(() => buildInitialCatalog(tauriMode), [tauriMode]);

  const [liveCatalog, setLiveCatalog] = useState<
    Partial<Record<CompanyHarnessId, HarnessMatrixDef>>
  >(initialLiveCatalog);
  const [pendingSessions, setPendingSessions] = useState<
    Record<string, PendingSessionEntry>
  >({});
  const [disposedSessions, setDisposedSessions] = useState<Record<string, number>>({});
  const [editingSessionId, setEditingSessionId] = useState<string | null>(null);
  const [editingSessionDraft, setEditingSessionDraft] = useState<string>("");
  const [availability, setAvailability] = useState<
    Partial<Record<CompanyHarnessId, HarnessAvailabilityDto>>
  >({});
  const [syncStatusText, setSyncStatusText] = useState<string>("");
  const [syncing, setSyncing] = useState<boolean>(false);
  const [codexBridgeActive, setCodexBridgeActive] = useState<boolean>(false);
  const [codexBridgeConfigured, setCodexBridgeConfigured] =
    useState<boolean>(false);
  const [antigravityBridgeActive, setAntigravityBridgeActive] =
    useState<boolean>(false);
  const [antigravityBridgeConfigured, setAntigravityBridgeConfigured] =
    useState<boolean>(false);
  const [webcodexBridgeStatus, setWebcodexBridgeStatus] =
    useState<WebCodexBridgeStatusDto | null>(null);
  const [webcodexRestarting, setWebcodexRestarting] = useState<boolean>(false);
  const workspacePathsRef = useRef<
    Record<CompanyHarnessId, Record<string, string>>
  >({
    antigravity: {},
    codex: {},
    deepseek: {},
    claude: {},
    webcodex: {},
  });

  const [harnessSelections, setHarnessSelections] =
    useState<PersistedHarnessSelectionMap>(initial.harnessSelections);
  const harnessSelectionsRef =
    useRef<PersistedHarnessSelectionMap>(harnessSelections);
  harnessSelectionsRef.current = harnessSelections;

  const rememberHarnessSelection = useCallback(
    (
      harness: CompanyHarnessId,
      workspace: string,
      session: string,
      allowNew = false,
    ): PersistedHarnessSelectionMap => {
      const nextMap = upsertHarnessSelectionMemory(
        harnessSelectionsRef.current,
        harness,
        workspace,
        session,
        allowNew,
      );
      if (nextMap !== harnessSelectionsRef.current) {
        harnessSelectionsRef.current = nextMap;
        setHarnessSelections(nextMap);
      }
      return nextMap;
    },
    [],
  );

  const [selection, setSelection] = useState<CommandSelection>(() =>
    buildRestoredSelection(
      initial.harness,
      initialLiveCatalog,
      initial.harnessSelections,
    ),
  );
  const [messages, setMessages] = useState<ChatTurn[]>(() =>
    tauriMode ? [] : [...INITIAL_MESSAGES],
  );
  const [picks, setPicks] = useState<PickAttachment[]>(() =>
    tauriMode ? [] : PICK_POOL_12.slice(0, 2),
  );
  const [isRunning, setIsRunning] = useState<boolean>(false);
  const [watchEnabled, setWatchEnabled] = useState(false);
  const [externalRunning, setExternalRunning] = useState<boolean>(false);
  const [unreadCount, setUnreadCount] = useState<number>(0);
  const [pendingApproval, setPendingApproval] =
    useState<HarnessApprovalRequestPayload | null>(null);
  const [approvalBusy, setApprovalBusy] = useState<boolean>(false);

  const handleApprovalDecision = useCallback(
    async (decision: "accept" | "acceptForSession" | "decline") => {
      if (!pendingApproval || approvalBusy) return;
      setApprovalBusy(true);
      try {
        const ok = await respondHarnessApproval(
          pendingApproval.approvalId,
          decision,
        );
        if (ok) {
          setPendingApproval(null);
        }
      } finally {
        setApprovalBusy(false);
      }
    },
    [pendingApproval, approvalBusy],
  );

  const [startupHydrated, setStartupHydrated] = useState<boolean>(!tauriMode);
  const stageRef = useRef<HTMLDivElement>(null);
  const quickEpoch = useRef(0);
  const switchingRef = useRef(false);
  const [switching, setSwitching] = useState(false);
  const validatedCatalog = useRef<CommandSelection | null>(null);
  const quickBound = useRef<CommandSelection | null>(null);
  const receipt = useRef<Receipt | null>(null);
  const [parked] = useState(() => new SessionTurns());
  const currentMessages = useRef(messages);
  currentMessages.current = messages;
  const approvalRef = useRef(pendingApproval);
  approvalRef.current = pendingApproval;
  const restoredConversation = useRef<CommandSelection | null>(null);
  const historyVersion = useRef(0);

  const activeTurnIdRef = useRef<string | null>(null);
  const activeTurnHarnessRef = useRef<string | null>(null);
  const activeAssistantMsgIdRef = useRef<string | null>(null);
  // A delayed IPC result must never release the next turn's lock.
  const releaseTurn = useCallback((id: string) => {
    if (activeTurnIdRef.current !== id) return;
    activeTurnIdRef.current = null;
    activeTurnHarnessRef.current = null;
    activeAssistantMsgIdRef.current = null;
    setPendingApproval(null);
    setIsRunning(false);
    setExternalRunning(false);
    // Keep the accepted receipt for an in-flight history merge only.
    if (receipt.current?.id === id && !receipt.current.accepted) receipt.current = null;
  }, []);
  const harnessRefreshSeqRef = useRef<number>(0);
  const sessionRefreshSeqRef = useRef<number>(0);
  const picksRef = useRef<PickAttachment[]>(picks);
  const expandedRef = useRef<boolean>(expanded);
  const lockedOpenRef = useRef<boolean>(lockedOpen);
  const orientationRef = useRef<BarOrientation>(orientation);
  const edgeRef = useRef<DockEdge>(edge);
  const anchorOffsetRef = useRef<AnchorOffset>(anchorOffset);
  const horizontalWidthRef = useRef<number>(horizontalWidth);
  const verticalWidthRef = useRef<number>(verticalWidth);
  const verticalHeightRef = useRef<number>(verticalHeight);
  const pinnedRef = useRef<boolean>(pinned);
  const panelOpenRef = useRef<boolean>(panelOpen);
  const searchOpenRef = useRef<boolean>(searchOpen);
  const imeComposingRef = useRef<boolean>(false);
  const typingQuietUntilRef = useRef<number>(0);
  const catalogDirtyRef = useRef<boolean>(false);
  const nativePickerOpenRef = useRef<boolean>(nativePickerOpen);
  const editingSessionIdRef = useRef<string | null>(editingSessionId);
  const editingSessionDraftRef = useRef<string>(editingSessionDraft);
  const pendingSessionsRef = useRef<Record<string, PendingSessionEntry>>(pendingSessions);
  const disposedSessionsRef = useRef<Record<string, number>>(disposedSessions);
  const interactingRef = useRef<boolean>(
    interacting ||
      searchOpen ||
      workspaceModalOpen ||
      nativePickerOpen ||
      editingSessionId !== null,
  );
  const draggingRef = useRef<boolean>(false);
  const selectionRef = useRef<CommandSelection>(selection);
  const liveCatalogRef = useRef(liveCatalog);
  const lastLifecycleSeqRef = useRef<number>(0);
  const visSyncSeqRef = useRef<number>(0);
  const syncTimerRef = useRef<number | undefined>(undefined);
  const heightSyncTimerRef = useRef<number | undefined>(undefined);
  const focusComposerTimerRef = useRef<number | undefined>(undefined);
  const nativePickerTimerRef = useRef<number | undefined>(undefined);
  const disposedTimersRef = useRef<Set<number>>(new Set());
  const lastSessionDiagRef = useRef<string | null>(null);
  const lastHitSignatureRef = useRef<string>("__init__");
  const lastBackdropCaptureAtRef = useRef<number>(0);
  const pickSeqRef = useRef<number>(resolveInitialPickSeq(tauriMode));
  const leaveFallbackTimerRef = useRef<number | undefined>(undefined);
  const lastVisReasonRef = useRef<string>("init");
  // The bar boots before any catalog exists, so its session slot starts as `__new__` unless restored
  // from persisted per-harness memory. Without this marker it would stay there forever while the panel
  // highlighted the newest conversation, and the first send would land in a session the user never picked.
  const sessionChosenRef = useRef<boolean>(
    Boolean(initial.harnessSelections[initial.harness]?.session),
  );

  expandedRef.current = expanded;
  lockedOpenRef.current = lockedOpen;
  picksRef.current = picks;
  orientationRef.current = orientation;
  edgeRef.current = edge;
  anchorOffsetRef.current = anchorOffset;
  horizontalWidthRef.current = horizontalWidth;
  verticalWidthRef.current = verticalWidth;
  verticalHeightRef.current = verticalHeight;
  pinnedRef.current = pinned;
  panelOpenRef.current = panelOpen;
  searchOpenRef.current = searchOpen;
  nativePickerOpenRef.current = nativePickerOpen;
  editingSessionIdRef.current = editingSessionId;
  editingSessionDraftRef.current = editingSessionDraft;
  pendingSessionsRef.current = pendingSessions;
  disposedSessionsRef.current = disposedSessions;
  interactingRef.current =
    interacting ||
    searchOpen ||
    workspaceModalOpen ||
    nativePickerOpen ||
    editingSessionId !== null;
  selectionRef.current = selection;
  liveCatalogRef.current = liveCatalog;

  const displayCatalog = useMemo(
    () =>
      filterDisposedSessionsFromCatalog(
        mergePendingSessionsIntoCatalog(liveCatalog, pendingSessions),
        disposedSessions,
      ),
    [disposedSessions, liveCatalog, pendingSessions],
  );

  const quick = useQuickSessions(tauriMode, selection, displayCatalog as Catalog);
  const { change: changeShortcut, observe: observeShortcut, markLocal } = quick;
  useEffect(() => {
    if (!expanded || panelOpen) {
      ++quickEpoch.current;
      quick.setOpen(false);
    }
  }, [expanded, panelOpen, quick.setOpen]);

  // Defer background catalog/session refreshes while typing or IME composing to prevent candidate lag.
  useEffect(() => {
    const markTypingBurst = (delayMs: number) => {
      typingQuietUntilRef.current = performance.now() + delayMs;
    };
    const isEditableTarget = (target: EventTarget | null) => {
      if (!(target instanceof HTMLElement)) return false;
      const tag = target.tagName;
      if (tag === "TEXTAREA" || tag === "INPUT" || tag === "SELECT") return true;
      return Boolean(
        target.isContentEditable ||
          target.closest('[contenteditable="true"], [contenteditable=""]'),
      );
    };
    const onCompositionStart = (e: CompositionEvent) => {
      if (!isEditableTarget(e.target)) return;
      imeComposingRef.current = true;
    };
    const onCompositionEnd = (e: CompositionEvent) => {
      if (!isEditableTarget(e.target)) return;
      imeComposingRef.current = false;
      markTypingBurst(160);
    };
    const onInputOrKey = (e: Event) => {
      if (!isEditableTarget(e.target)) return;
      markTypingBurst(280);
    };
    window.addEventListener("compositionstart", onCompositionStart, true);
    window.addEventListener("compositionend", onCompositionEnd, true);
    window.addEventListener("keydown", onInputOrKey, true);
    window.addEventListener("input", onInputOrKey, true);
    return () => {
      window.removeEventListener("compositionstart", onCompositionStart, true);
      window.removeEventListener("compositionend", onCompositionEnd, true);
      window.removeEventListener("keydown", onInputOrKey, true);
      window.removeEventListener("input", onInputOrKey, true);
    };
  }, []);

  // Clear all pending UI timers on unmount (UI-08a)
  useEffect(() => {
    const disposedTimers = disposedTimersRef.current;
    return () => {
      if (heightSyncTimerRef.current !== undefined) {
        window.clearTimeout(heightSyncTimerRef.current);
        heightSyncTimerRef.current = undefined;
      }
      if (syncTimerRef.current !== undefined) {
        window.clearTimeout(syncTimerRef.current);
        syncTimerRef.current = undefined;
      }
      if (focusComposerTimerRef.current !== undefined) {
        window.clearTimeout(focusComposerTimerRef.current);
        focusComposerTimerRef.current = undefined;
      }
      if (nativePickerTimerRef.current !== undefined) {
        window.clearTimeout(nativePickerTimerRef.current);
        nativePickerTimerRef.current = undefined;
      }
      disposedTimers.forEach((tid) => window.clearTimeout(tid));
      disposedTimers.clear();
    };
  }, []);

  // Enable transparent desktop root CSS
  useEffect(() => {
    document.documentElement.dataset.atpDesktop = "1";
    return () => {
      delete document.documentElement.dataset.atpDesktop;
    };
  }, []);

  // Follow system color scheme
  useEffect(() => {
    if (typeof window === "undefined" || typeof window.matchMedia !== "function")
      return;
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const onChange = (ev: MediaQueryListEvent) => setSystemDark(ev.matches);
    setSystemDark(mq.matches);
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  }, []);

  const effectivePolarity: ThemePolarity =
    themePreference === "system"
      ? systemDark
        ? "dark"
        : "light"
      : themePreference;

  // Persist user preferences cleanly
  useEffect(() => {
    try {
      const payload: PersistedPrefs = {
        scheme,
        themePreference,
        orientation,
        edge,
        horizontalWidth,
        verticalWidth,
        verticalHeight,
        anchorOffset,
        pinned,
        hideBarDuringPick,
        liquidGlassLowSpec,
        harness: selection.harness,
        harnessSelections,
      };
      window.localStorage.setItem(PREFS_STORAGE_KEY, JSON.stringify(payload));
    } catch {
      // ignore storage quota errors
    }
  }, [
    scheme,
    themePreference,
    orientation,
    edge,
    horizontalWidth,
    verticalWidth,
    verticalHeight,
    anchorOffset,
    pinned,
    hideBarDuringPick,
    liquidGlassLowSpec,
    selection.harness,
    harnessSelections,
  ]);

  // Report live interactive hit rects to Rust 60Hz click-through controller.
  // Strictly gated on `expandedRef.current` so collapsing immediately drops `"window"` / `"popup"`
  // rects (`WS_EX_TRANSPARENT=True` across desktop) while preserving any docked `"edge"` handle.
  const reportHitRectsNow = useCallback(() => {
    if (!tauriMode) return;
    const nodes = document.querySelectorAll<HTMLElement>("[data-atp-hit]");
    const specs: RawHitElementSpec[] = [];
    nodes.forEach((el) => {
      const cs = window.getComputedStyle(el);
      const r = el.getBoundingClientRect();
      specs.push({
        kind: el.dataset.atpHit,
        display: cs.display,
        visibility: cs.visibility,
        pointerEvents: cs.pointerEvents,
        left: r.left,
        top: r.top,
        width: r.width,
        height: r.height,
      });
    });

    const rects = collectActiveHitRectsFromSpecs(specs, expandedRef.current, {
      dockEdge: edgeRef.current,
      stageWidth: window.innerWidth,
      stageHeight: window.innerHeight,
      taskbarInsets: taskbarInsetsRef.current,
    });
    const decision = shouldPushHitRects(rects, lastHitSignatureRef.current);
    if (decision.push) {
      lastHitSignatureRef.current = decision.nextSignature;
      void setBarHitRects(rects);
    }
  }, [tauriMode]);

  const collapseBar = useCallback(
    (reason: string, opts?: { unpin?: boolean }) => {
      if (leaveFallbackTimerRef.current) {
        window.clearTimeout(leaveFallbackTimerRef.current);
        leaveFallbackTimerRef.current = undefined;
      }
      lastVisReasonRef.current = reason;
      if (opts?.unpin) {
        setPinned(false);
      }
      // Always reset settings menu & quick search popups on bar close while preserving chosen selections (#12)
      setPanelOpen(false);
      setSearchOpen(false);
      ++quickEpoch.current;
      setLockedOpen(false);
      setExpanded(false);
    },
    [],
  );

  // Sync bar visibility AND pinned state back to Rust with a monotonic sequence number so Ctrl hook,
  // OutsideClick guard & Z-order topmost guard stay 100% in sync (never clobbered by slow earlier IPC).
  // Also blur any focused input when collapsing so stale DOM focus never blocks subsequent hover-peek retract.
  useEffect(() => {
    expandedRef.current = expanded;
    pinnedRef.current = pinned;
    if (!expanded && typeof document !== "undefined") {
      const ae = document.activeElement as HTMLElement | null;
      if (ae && typeof ae.blur === "function") ae.blur();
    }
    if (!tauriMode) return;
    visSyncSeqRef.current += 1;
    void setBarVisibilityState(
      expanded,
      pinned,
      visSyncSeqRef.current,
      lastVisReasonRef.current,
    );
    reportHitRectsNow();
  }, [expanded, pinned, reportHitRectsNow, tauriMode]);

  // Track live viewport resize so vertical height clamping reacts immediately on DPI/monitor switch
  useEffect(() => {
    const onResize = () => {
      if (window.innerWidth > 0 && window.innerHeight > 0) {
        setStageViewport({ w: window.innerWidth, h: window.innerHeight });
      }
    };
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);

  // Query real Windows monitor / taskbar metrics on mount
  useEffect(() => {
    if (!tauriMode) return;
    let alive = true;
    void getMonitorMetrics().then((m) => {
      if (!alive || !m) return;
      setTaskbarInsets(
        normalizeTaskbarInsets(m, DEFAULT_MOTION_PARAMS.taskbarHeightPx),
      );
      setFullscreenOccluded(Boolean(m.fullscreenOccluded));
      if (typeof m.widthDip === "number" && typeof m.heightDip === "number" && m.widthDip > 0 && m.heightDip > 0) {
        setStageViewport({ w: m.widthDip, h: m.heightDip });
      }
    });
    return () => {
      alive = false;
    };
  }, [tauriMode]);

  // Hydrate active harness, availability, and backend settings on startup
  useEffect(() => {
    if (!tauriMode) return;
    let alive = true;
    void Promise.all([
      getActiveHarness(),
      loadHarnessAvailability(),
      getAppSettings(),
      getCodexBridgeStatus(),
      getAntigravityBridgeStatus(),
      getWebCodexBridgeStatus(),
    ]).then(([hid, avail, settings, bridgeStatus, agBridgeStatus, wcBridgeStatus]) => {
      if (!alive) return;
      setAvailability(avail);
      if (bridgeStatus) {
        setCodexBridgeConfigured(bridgeStatus.configured);
        setCodexBridgeActive(bridgeStatus.active);
      }
      if (agBridgeStatus) {
        setAntigravityBridgeConfigured(agBridgeStatus.configured);
        setAntigravityBridgeActive(agBridgeStatus.active);
      }
      if (wcBridgeStatus) {
        setWebcodexBridgeStatus(wcBridgeStatus);
      }
      if (settings?.config) {
        setWatchEnabled(settings.config.syncExternalPlugins === true);
        if (typeof settings.config.hideBarDuringPick === "boolean") {
          setHideBarDuringPick(settings.config.hideBarDuringPick);
        }
        if (typeof settings.config.allowSelfPick === "boolean") {
          setAllowSelfPick(settings.config.allowSelfPick);
        }
        if (
          typeof settings.config.verticalHeight === "number" &&
          settings.config.verticalHeight >= 320 &&
          settings.config.verticalHeight <= 860
        ) {
          setVerticalHeight(settings.config.verticalHeight);
        }
      }
      if (hid) {
        setSelection((prev) => {
          if (prev.harness === hid) return prev;
          const mem = harnessSelectionsRef.current;
          sessionChosenRef.current = Boolean(mem[hid]?.session);
          return buildRestoredSelection(hid, initialLiveCatalog, mem);
        });
      }
      setStartupHydrated(true);
    }).catch(() => {
      if (alive) setStartupHydrated(true);
    });
    return () => {
      alive = false;
    };
  }, [initialLiveCatalog, tauriMode]);

  const refreshActiveHarness = useCallback(
    async (hid: CompanyHarnessId, preferredWorkspace?: string) => {
      if (!tauriMode) return;
      const reqSeq = ++harnessRefreshSeqRef.current;
      const [live, avail] = await Promise.all([
        loadHarnessLiveMatrix(hid),
        loadHarnessAvailability(),
      ]);
      if (
        reqSeq !== harnessRefreshSeqRef.current ||
        selectionRef.current.harness !== hid
      ) {
        return;
      }
      setAvailability(avail);
      workspacePathsRef.current[hid] = live.workspacePaths;
      setLiveCatalog((prev) => ({ ...prev, [hid]: live.def }));
      if (live.def.sourceNote) {
        setSyncStatusText(live.def.sourceNote);
      }
      const resolvedMemoryBox: { val: { ws: string; session: string } | null } = {
        val: null,
      };
      setSelection((prev) => {
        if (prev.harness !== hid) return prev;
        if (activeTurnIdRef.current && !preferredWorkspace) return prev;
        if (quickBound.current && sameTarget(quickBound.current,prev) && !preferredWorkspace &&
            !resolveExact(live.def,prev)) return prev;
        const { selection: nextSel, nextSessionChosen } =
          resolveCatalogRefreshSelection({
            hid,
            prev,
            def: live.def,
            workspacePaths: live.workspacePaths,
            defaultModel: live.defaultModel,
            defaultEffort: live.defaultEffort,
            preferredWorkspace,
            saved: harnessSelectionsRef.current[hid],
            sessionChosen: sessionChosenRef.current,
          });
        sessionChosenRef.current = nextSessionChosen;
        if (nextSel.workspace || (nextSel.session && nextSel.session !== "__new__")) {
          resolvedMemoryBox.val = { ws: nextSel.workspace, session: nextSel.session };
        }
        return nextSel;
      });
      if (resolvedMemoryBox.val) {
        rememberHarnessSelection(
          hid,
          resolvedMemoryBox.val.ws,
          resolvedMemoryBox.val.session,
          false,
        );
      }
    },
    [rememberHarnessSelection, tauriMode],
  );

  // Load live catalog (workspaces / conversations / models / efforts / permissions) whenever harness changes
  useEffect(() => {
    if (!tauriMode || !startupHydrated) return;
    const hid = selection.harness;
    void setActiveHarness(hid);
    const validated = validatedCatalog.current;
    validatedCatalog.current = null;
    if (!validated || !sameTarget(validated, selection)) void refreshActiveHarness(hid);
  }, [selection.harness, startupHydrated, refreshActiveHarness, tauriMode]);

  // Re-read the live per-session model/effort/mode.
  //
  // Reading only when the selected session changes is not enough: the model and reasoning effort
  // are edited from Codex's own window, and without a re-read the bar keeps showing whatever it saw
  // when the session was first opened. `state_5.sqlite` already holds the new value, so the fix is
  // to ask again - on expand, on window focus, and on a slow tick while the bar is open.
  const refreshSessionState = useCallback(
    (hid: CompanyHarnessId, sid: string, alive?: () => boolean) => {
      const reqSeq = ++sessionRefreshSeqRef.current;
      void loadHarnessSessionState(hid, sid).then((st) => {
        if (alive && !alive()) return;
        if (reqSeq !== sessionRefreshSeqRef.current) return;
        if (!st) return;
        if (
          selectionRef.current.harness !== hid ||
          selectionRef.current.session !== sid
        ) {
          return;
        }
        setExternalRunning(Boolean(st.running));
        if (st.sourceNote) setSyncStatusText(st.sourceNote);
        if (hid === "codex" && typeof st.readOnlyInDesktop === "boolean") {
          setCodexBridgeActive(!st.readOnlyInDesktop);
        }
        const catalogModels = liveCatalogRef.current[hid]?.models ?? [];
        const diagMsg = `[DSH-SESSION-UI] harness=${hid} session=${sid} incoming_model=${st.model ?? "none"} incoming_effort=${st.effort ?? "none"} incoming_mode=${st.mode ?? "none"} catalog_models=${catalogModels.length}`;
        if (shouldReportSessionDiagnostic(lastSessionDiagRef.current, diagMsg)) {
          lastSessionDiagRef.current = diagMsg;
          void reportBarDiagnostic("diag", diagMsg);
        }
        setSelection((prev) => {
          if (prev.harness !== hid || prev.session !== sid) return prev;
          const matched = matchSessionModelAndEffort(
            catalogModels,
            st.model,
            st.effort,
            prev.model,
            prev.effort,
          );
          const nextPerm = st.mode?.trim() || prev.permission;
          if (
            matched.model === prev.model &&
            matched.effort === prev.effort &&
            nextPerm === prev.permission
          ) {
            return prev;
          }
          return {
            ...prev,
            model: matched.model,
            effort: matched.effort,
            permission: nextPerm,
          };
        });
      });
    },
    [],
  );

  // Reattach a running turn before paint regardless of which chooser selected it.
  useLayoutEffect(() => {
    const prior = parked.resume(selection);
    if (!prior) return;
    ++historyVersion.current;
    restoredConversation.current = selection;
    if (!prior.done) markLocal(selection);
    setMessages(prior.messages);
    setPendingApproval(prior.approval);
    setIsRunning(!prior.done);
    if (!prior.done) {
      receipt.current = prior.receipt;
      activeTurnIdRef.current = prior.receipt.id;
      activeTurnHarnessRef.current = toBackendHarness(selection.harness);
      activeAssistantMsgIdRef.current = "a-" + prior.receipt.id;
    }
  }, [selection.harness, selection.workspace, selection.session, parked, markLocal]);

  // Load external messages & real per-session model/effort/mode whenever active session changes
  useEffect(() => {
    setExternalRunning(false);
    if (!tauriMode) return;
    let alive = true;
    const hid = selection.harness;
    const sid = selection.session;
    refreshSessionState(hid, sid, () => alive);
    if (!sid || sid === "__new__") {
      setMessages([]);
      return () => {
        alive = false;
      };
    }
    if (restoredConversation.current && sameTarget(restoredConversation.current, selection)) {
      restoredConversation.current = null;
      return () => {
        alive = false;
      };
    }
    const version = ++historyVersion.current;
    if (activeTurnIdRef.current)
      return () => {
        alive = false;
      };
    void loadHarnessMessages(hid, sid).then((rows) => {
      if (
        !alive ||
        !rows ||
        version !== historyVersion.current ||
        !sameTarget(selectionRef.current, selection)
      )
        return;
      setMessages((prev) => {
        const tx = receipt.current;
        if (!tx || !acceptedTarget(tx.origin, selection, tx.assigned)) return rows;
        const pending = prev.filter((m) => m.id === tx.userId || m.id.startsWith("a-" + tx.id));
        return pending.length && pending.some((m) => m.id === tx.userId)
          ? [...rows, ...pending.filter((m) => !rows.some((old) => old.id === m.id))]
          : rows;
      });
    });
    return () => {
      alive = false;
    };
  }, [selection.harness, selection.workspace, selection.session, tauriMode, refreshSessionState]);

  // No polling. Codex & Antigravity bridges are event-driven: native watchers push
  // `codex-state-changed` / `antigravity-state-changed` when on-disk state changes,
  // and opening the settings panel / regaining focus also re-reads once.
  useEffect(() => {
    if (!tauriMode) return;
    const pull = (alsoCatalog: boolean) => {
      const hid = selectionRef.current.harness;
      const sid = selectionRef.current.session;
      refreshSessionState(hid, sid);
      if (alsoCatalog) void refreshActiveHarness(hid);
    };
    const onFocus = () => pull(false);
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, [tauriMode, refreshSessionState, refreshActiveHarness]);

  // Opening the settings panel is the moment the user can actually see these values.
  useEffect(() => {
    if (!tauriMode || !panelOpen) return;
    const hid = selectionRef.current.harness;
    const sid = selectionRef.current.session;
    refreshSessionState(hid, sid);
    void getCodexBridgeStatus().then((st) => {
      if (!st) return;
      setCodexBridgeConfigured(st.configured);
      setCodexBridgeActive(st.active);
    });
    void getAntigravityBridgeStatus().then((st) => {
      if (!st) return;
      setAntigravityBridgeConfigured(st.configured);
      setAntigravityBridgeActive(st.active);
    });
    void getWebCodexBridgeStatus().then((st) => {
      if (!st) return;
      setWebcodexBridgeStatus(st);
    });
    if (hid === "antigravity" || hid === "webcodex" || catalogDirtyRef.current) {
      catalogDirtyRef.current = false;
      void refreshActiveHarness(hid);
    }
  }, [tauriMode, panelOpen, refreshSessionState, refreshActiveHarness]);

  // Poll authoritative bound-session running state while collapsed on a screen edge OR while an
  // external turn is currently active so working/breathing status clears promptly on completion.
  useEffect(() => {
    const collapsedOnEdge = !expanded && edge !== "floating";
    if (
      !tauriMode ||
      (!collapsedOnEdge && !externalRunning) ||
      !selection.session ||
      selection.session === "__new__"
    ) {
      return;
    }
    let alive = true;
    let inFlight = false;
    const hid = selection.harness;
    const sid = selection.session;
    const poll = () => {
      if (!alive || inFlight) return;
      inFlight = true;
      void queryHarnessSessionRunning(hid, sid)
        .then((res) => {
          if (
            !alive ||
            res === null ||
            selectionRef.current.harness !== hid ||
            selectionRef.current.session !== sid
          ) {
            return;
          }
          setExternalRunning(Boolean(res));
        })
        .finally(() => {
          inFlight = false;
        });
    };
    poll();
    // Watchers deliver changes immediately. Only back off the idle safety check.
    const watched = watchEnabled && ["codex", "antigravity", "claude"].includes(hid);
    const timer = window.setInterval(poll, externalRunning ? 1000 : watched ? 8000 : 1800);
    return () => {
      alive = false;
      window.clearInterval(timer);
    };
  }, [tauriMode, expanded, edge, externalRunning, watchEnabled, selection.harness, selection.session]);

  // Listen to live streaming harness replies injected via window.__DSB_HARNESS_EVENT__
  useEffect(() => {
    const handler = (evt: HarnessStreamEventPayload) => {
      if (!evt?.turnId) return;
      if (evt.turnId !== activeTurnIdRef.current) {
        const turn = parked.receive(evt);
        if (turn && (turn.done || evt.kind.startsWith("approval_"))) {
          markLocal(turn.target, {
            running: !turn.done,
            unread: turn.done,
            approval: !!turn.approval,
          });
          if (turn.done || turn.approval) setUnreadCount((n) => n + 1);
        }
        return;
      }
      const tx = receipt.current;
      if (
        !tx ||
        tx.completed ||
        tx.id !== evt.turnId ||
        !acceptedTarget(tx.origin, selectionRef.current, tx.assigned)
      )
        return;
      if (
        activeTurnHarnessRef.current &&
        evt.harness &&
        evt.harness !== activeTurnHarnessRef.current
      ) {
        return;
      }
      if (evt.kind === "session" && evt.sessionId) {
        const curSel = selectionRef.current;
        if (isReal(curSel) && evt.sessionId !== curSel.session) return;
        tx.assigned = evt.sessionId;
        const bound = { ...curSel, session: evt.sessionId };
        selectionRef.current = bound;
        if (tx.accepted && !isReal(tx.origin))
          changeShortcut({
            type: "use",
            row: describe(bound, liveCatalogRef.current[bound.harness]!),
            time: Date.now(),
          });
        const wsKey = pendingSessionKey(curSel.harness, curSel.workspace);
        const existingPending = pendingSessionsRef.current[wsKey];
        if (existingPending && existingPending.id === "__new__") {
          const upgraded: PendingSessionEntry = {
            ...existingPending,
            id: evt.sessionId,
            time: "刚刚",
          };
          pendingSessionsRef.current = {
            ...pendingSessionsRef.current,
            [wsKey]: upgraded,
          };
          setPendingSessions(pendingSessionsRef.current);
        }
        rememberHarnessSelection(curSel.harness, curSel.workspace, evt.sessionId!, false);
        sessionChosenRef.current = true;
        setSelection((prev) => ({ ...prev, session: evt.sessionId! }));
        void refreshActiveHarness(curSel.harness);
        return;
      }
      if (evt.kind === "delta" || evt.kind === "replace" || evt.kind === "tool") {
        setMessages((prev) => reduceReply(prev, evt));
        return;
      }
      if (evt.kind === "approval_request") {
        const req = parseApprovalRequestPayload(evt.text);
        if (req) {
          setPendingApproval(req);
        }
        return;
      }
      if (evt.kind === "approval_resolved") {
        setPendingApproval((prev) =>
          !prev || !evt.text || prev.approvalId === evt.text ? null : prev,
        );
        return;
      }
      if (evt.kind === "completed" || evt.kind === "error") {
        tx.completed = true;
        setMessages((prev) => reduceReply(prev, evt));
        // A terminal event can precede the native acknowledgement.
        if (tx.accepted) releaseTurn(tx.id);
        if (evt.kind === "completed" && (!expandedRef.current || !interactingRef.current)) {
          setUnreadCount((c) => c + 1);
        }
      }
    };

    window.__DSB_HARNESS_EVENT__ = handler;
    return () => {
      if (window.__DSB_HARNESS_EVENT__ === handler) {
        delete window.__DSB_HARNESS_EVENT__;
      }
    };
  }, [refreshActiveHarness, releaseTurn]);

  // Listen to real-time hook & transcript-tail pushes from `harness_sync.rs`
  useEffect(() => {
    if (!tauriMode) return;
    const syncHandler = (payload: HarnessSyncPushPayload) => {
      if (!payload) return;
      const cur = selectionRef.current;
      observeShortcut(payload,cur);
      if (toBackendHarness(cur.harness) !== payload.harness) return;
      if (
        payload.sessionId === cur.session &&
        Array.isArray(payload.messages) &&
        payload.messages.length > 0 &&
        !activeTurnIdRef.current
      ) {
        ++historyVersion.current;
        setMessages(
          payload.messages.map((m, i) => ({
            id: m.id || `sync-${i}`,
            role: m.role === "user" ? "user" : "assistant",
            text: m.text || "",
          })),
        );
      }
      if (payload.sessionId) {
        if (payload.sessionId === cur.session) {
          setExternalRunning(Boolean(payload.running));
          refreshSessionState(cur.harness, payload.sessionId);
        }
        const catalogWs = liveCatalogRef.current[cur.harness]?.workspaces ?? [];
        const known = catalogWs.some((w) =>
          w.sessions.some((s) => s.id === payload.sessionId),
        );
        if (!known) {
          void refreshActiveHarness(cur.harness);
        }
      }
    };
    window.__DSB_HARNESS_SYNC__ = syncHandler;
    return () => {
      if (window.__DSB_HARNESS_SYNC__ === syncHandler) {
        delete window.__DSB_HARNESS_SYNC__;
      }
    };
  }, [tauriMode, refreshActiveHarness, refreshSessionState]);

  // Helper to focus composer input cleanly at the end after waking bar or picking
  const focusComposerSoon = useCallback(() => {
    void focusBarWindow();
    if (focusComposerTimerRef.current !== undefined) {
      window.clearTimeout(focusComposerTimerRef.current);
    }
    focusComposerTimerRef.current = window.setTimeout(() => {
      focusComposerTimerRef.current = undefined;
      const el = document.querySelector<HTMLElement>(
        '[data-testid="inline-capsule-composer"], textarea',
      );
      if (!el) return;
      el.focus({ preventScroll: true });
      if (el.isContentEditable && typeof window !== "undefined") {
        const sel = window.getSelection();
        if (sel) {
          const alreadyInside =
            sel.rangeCount > 0 && el.contains(sel.getRangeAt(0).commonAncestorContainer);
          if (!alreadyInside) {
            const range = document.createRange();
            range.selectNodeContents(el);
            range.collapse(false);
            sel.removeAllRanges();
            sel.addRange(range);
          }
        }
      }
    }, 55);
  }, []);

  // Listen to native Rust lifecycle events via synchronous window.__ATP_LIFECYCLE__ (zero subscription race,
  // zero teardown on catalog refresh) + Tauri event bridge for external harness notifications.
  useEffect(() => {
    if (!tauriMode) return;
    let disposed = false;
    const unsubs: (() => void)[] = [];

    const handleLifecycleAction = (
      action: string,
      rawPayload?: unknown,
      seq?: number,
    ) => {
      if (typeof seq === "number" && seq > 0) {
        if (seq <= lastLifecycleSeqRef.current) return;
        lastLifecycleSeqRef.current = seq;
      }

      switch (action) {
        case "double-ctrl": {
          if (leaveFallbackTimerRef.current) {
            window.clearTimeout(leaveFallbackTimerRef.current);
            leaveFallbackTimerRef.current = undefined;
          }
          // ALWAYS open, lock open & bring to foreground (never toggle closed on Double-Ctrl!)
          lastVisReasonRef.current = "double-ctrl";
          setExpanded(true);
          setLockedOpen(true);
          setBackdropRefreshTick((n) => n + 1);
          focusComposerSoon();
          break;
        }
        case "tray-toggle": {
          if (leaveFallbackTimerRef.current) {
            window.clearTimeout(leaveFallbackTimerRef.current);
            leaveFallbackTimerRef.current = undefined;
          }
          setExpanded((prev) => {
            const next = !prev;
            lastVisReasonRef.current = next
              ? "tray-toggle-open"
              : "tray-toggle-close";
            setLockedOpen(next);
            if (next) focusComposerSoon();
            return next;
          });
          break;
        }
        case "pick-hide": {
          // Mode A: user enabled "Hide bar during pick" — temporarily collapse without unpinning (#13b)
          collapseBar("pick-hide");
          break;
        }
        case "single-ctrl":
        case "outside-click": {
          if (
            pinnedRef.current ||
            draggingRef.current ||
            nativePickerOpenRef.current
          ) {
            return;
          }
          collapseBar(action);
          break;
        }
        case "cursor-entered": {
          if (leaveFallbackTimerRef.current) {
            window.clearTimeout(leaveFallbackTimerRef.current);
            leaveFallbackTimerRef.current = undefined;
          }
          break;
        }
        case "cursor-left": {
          // NEVER retract on mouse leave when floating, pinned, or lockedOpen (summoned/clicked/docked)!
          if (
            edgeRef.current === "floating" ||
            !expandedRef.current ||
            pinnedRef.current ||
            lockedOpenRef.current ||
            interactingRef.current ||
            draggingRef.current
          ) {
            return;
          }
          const payload = rawPayload as { outsideMs?: number } | undefined;
          const alreadyOutsideMs =
            typeof payload?.outsideMs === "number" ? payload.outsideMs : 0;
          const remainingMs = Math.max(
            140,
            DEFAULT_MOTION_PARAMS.leaveRetractDelayMs - alreadyOutsideMs,
          );
          if (leaveFallbackTimerRef.current) {
            window.clearTimeout(leaveFallbackTimerRef.current);
          }
          leaveFallbackTimerRef.current = window.setTimeout(() => {
            leaveFallbackTimerRef.current = undefined;
            if (
              edgeRef.current !== "floating" &&
              expandedRef.current &&
              !pinnedRef.current &&
              !lockedOpenRef.current &&
              !interactingRef.current &&
              !draggingRef.current
            ) {
              collapseBar("cursor-left-timer");
            }
          }, remainingMs);
          break;
        }
        case "pick-captured": {
          const payload = rawPayload as PickCapturedEventPayload | undefined;
          const prev = picksRef.current;
          const fallbackSeq = pickSeqRef.current + 1;
          const item = buildPickAttachmentFromCapturedPayload(payload, fallbackSeq);
          if (!item) return;
          const dedupName = deduplicateExcelCapsuleDisplayName(prev, item);
          const finalItem =
            dedupName && dedupName !== (item.displayName ?? "")
              ? { ...item, displayName: dedupName }
              : item;
          const next = renumberPickAttachments([...prev, finalItem]);
          picksRef.current = next;
          pickSeqRef.current = next.length;
          setPicks(next);
          if (tauriMode) {
            void reportCapsulesCount(next.length, true);
          }
          lastVisReasonRef.current = "pick-captured";
          setExpanded(true);
          setLockedOpen(true);
          focusComposerSoon();
          break;
        }
        case "open-settings": {
          lastVisReasonRef.current = "open-settings";
          setExpanded(true);
          setLockedOpen(true);
          setSearchOpen(false);
          setPanelOpen(true);
          break;
        }
        case "refresh-settings": {
          void getAppSettings().then((settings) => {
            if (!settings?.config) return;
            setWatchEnabled(settings.config.syncExternalPlugins === true);
            if (typeof settings.config.hideBarDuringPick === "boolean") {
              setHideBarDuringPick(settings.config.hideBarDuringPick);
            }
            if (typeof settings.config.allowSelfPick === "boolean") {
              setAllowSelfPick(settings.config.allowSelfPick);
            }
            if (
              typeof settings.config.verticalHeight === "number" &&
              settings.config.verticalHeight >= 320 &&
              settings.config.verticalHeight <= 860
            ) {
              setVerticalHeight(settings.config.verticalHeight);
            }
          });
          break;
        }
        case "reset-anchor": {
          handleResetCenter();
          setExpanded(true);
          setLockedOpen(true);
          break;
        }
        case "focus-composer": {
          setExpanded(true);
          setLockedOpen(true);
          focusComposerSoon();
          break;
        }
        case "set-draft": {
          const p = rawPayload as { text?: string } | undefined;
          const text = typeof p?.text === "string" ? p.text : "";
          setExpanded(true);
          setLockedOpen(true);
          window.setTimeout(() => {
            window.dispatchEvent(
              new CustomEvent("atp:set-draft", { detail: { text } }),
            );
          }, 40);
          break;
        }
        case "harness-state-sync": {
          const p = rawPayload as
            | { harness?: string; reason?: string }
            | undefined;
          if (p?.harness && toBackendHarness(selectionRef.current.harness) === p.harness) {
            const curH = selectionRef.current.harness;
            if (p.reason === "catalog") {
              void refreshActiveHarness(curH);
            } else {
              refreshSessionState(curH, selectionRef.current.session);
            }
          }
          break;
        }
        case "pick-updated": {
          const payload = rawPayload as PickCapturedEventPayload | undefined;
          setPicks((prev) =>
            renumberPickAttachments(applyPickPatchToList(prev, payload)),
          );
          break;
        }
        case "dock-edge": {
          const p = rawPayload as { edge?: string } | undefined;
          const resolved = resolveExternalDockEdge(
            orientationRef.current,
            p?.edge,
            anchorOffsetRef.current,
          );
          setOrientation(resolved.orientation);
          setEdge(resolved.edge);
          setAnchorOffset(resolved.anchorOffset);
          lastVisReasonRef.current = `dock-edge:${resolved.edge}`;
          setExpanded(true);
          setLockedOpen(true);
          break;
        }
        case "vertical-mode": {
          const p = rawPayload as { vertical?: boolean } | undefined;
          const target: BarOrientation = p?.vertical ? "vertical" : "horizontal";
          const resolved = resolveOrientationSwitch(
            orientationRef.current,
            edgeRef.current,
            anchorOffsetRef.current,
            target,
          );
          setOrientation(resolved.orientation);
          setEdge(resolved.edge);
          setAnchorOffset(resolved.anchorOffset);
          lastVisReasonRef.current = `vertical-mode:${resolved.orientation}`;
          setExpanded(true);
          setLockedOpen(true);
          break;
        }
          case "reset-center": {
            setAnchorOffset({ x: 0, y: 0 });
            break;
          }
          case "codex-state-changed": {
            // Native watcher on ~/.codex fired: guard against non-codex harness and refresh catalog even on __new__.
            const reason = (rawPayload as { reason?: string } | undefined)?.reason;
            const sid = selectionRef.current.session;
            const plan = planCodexStateChange(selectionRef.current.harness, sid, reason);
            if (plan.ignore) break;
            if (plan.statusText) {
              setSyncStatusText(plan.statusText);
            }
            if (plan.refreshCatalog) {
              void refreshActiveHarness("codex");
            }
            if (plan.refreshSession) {
              refreshSessionState("codex", sid);
            }
            break;
          }
          case "antigravity-state-changed": {
            if (selectionRef.current.harness !== "antigravity") break;
            const p = rawPayload as
              | { reason?: string; sessionId?: string | null }
              | undefined;
            const reason = p?.reason ?? "settings";
            const targetSid = p?.sessionId ?? undefined;
            const curSid = selectionRef.current.session;
            const inputBusy =
              imeComposingRef.current ||
              performance.now() < typingQuietUntilRef.current;
            if (imeComposingRef.current) {
              if (reason === "catalog") catalogDirtyRef.current = true;
              break;
            }
            if (reason !== "catalog") {
              refreshSessionState("antigravity", curSid);
            }
            if (reason === "catalog" || reason === "annotations") {
              if (reason === "catalog" && (!panelOpenRef.current || inputBusy)) {
                catalogDirtyRef.current = true;
              } else {
                catalogDirtyRef.current = false;
                void refreshActiveHarness("antigravity");
              }
            }
            if (
              reason === "annotations" &&
              targetSid &&
              targetSid === curSid &&
              !activeTurnIdRef.current
            ) {
              void loadHarnessMessages("antigravity", targetSid).then((rows) => {
                if (rows && !activeTurnIdRef.current && selectionRef.current.harness==="antigravity" && selectionRef.current.session === targetSid) {
                  setMessages(rows);
                }
              });
            }
            break;
          }
        case "stage-resynced": {
          // Rust just moved/resized the stage window (or taskbar changed) and cleared `STAGE_HIT_RECTS`.
          // Update per-edge taskbar insets, live viewport, clamp vertical height + offset, and flush compositor!
          const m = rawPayload as Partial<MonitorMetricsDip> | undefined;
          const nextInsets = normalizeTaskbarInsets(
            m,
            DEFAULT_MOTION_PARAMS.taskbarHeightPx,
          );
          taskbarInsetsRef.current = nextInsets;
          setTaskbarInsets(nextInsets);
          setFullscreenOccluded(Boolean(m?.fullscreenOccluded));
          setBackdropRefreshTick((n) => n + 1);
          setStageFlushTick((n) => n + 1);
          if (
            m &&
            typeof m.widthDip === "number" &&
            typeof m.heightDip === "number"
          ) {
            if (m.widthDip > 0 && m.heightDip > 0) {
              setStageViewport({ w: m.widthDip, h: m.heightDip });
            }
            const winW =
              orientationRef.current === "horizontal"
                ? horizontalWidthRef.current
                : verticalWidthRef.current;
            const winH =
              orientationRef.current === "vertical"
                ? computeEffectiveVerticalHeight(
                    verticalHeightRef.current,
                    m.heightDip,
                    nextInsets,
                    DEFAULT_MOTION_PARAMS.edgeGapPx,
                    DEFAULT_MOTION_PARAMS.minVerticalHeightPx,
                    DEFAULT_MOTION_PARAMS.maxVerticalHeightPx,
                  )
                : 92;
            setAnchorOffset((prev) =>
              clampAnchorOffsetToViewport(
                prev,
                edgeRef.current,
                m.widthDip!,
                m.heightDip!,
                winW,
                winH,
                nextInsets,
                DEFAULT_MOTION_PARAMS.edgeGapPx,
              ),
            );
          }
          lastHitSignatureRef.current = "__force_resync__";
          window.requestAnimationFrame(() => {
            lastHitSignatureRef.current = "__force_resync__";
            reportHitRectsNow();
          });
          break;
        }
        case "active-harness": {
          const p = rawPayload as { harness?: string } | undefined;
          if (!p?.harness || activeTurnIdRef.current || switchingRef.current) return;
          quickBound.current=null;
          const hid = fromBackendHarness(p.harness);
          setSelection((prev) => {
            if (prev.harness === hid) return prev;
            const mem = rememberHarnessSelection(
              prev.harness,
              prev.workspace,
              prev.session,
              prev.session === "__new__" && sessionChosenRef.current,
            );
            sessionChosenRef.current = Boolean(mem[hid]?.session);
            return buildRestoredSelection(hid, liveCatalogRef.current, mem);
          });
          break;
        }
      }
    };

    const syncReceiver = (msg: {
      seq?: number;
      action: string;
      payload?: unknown;
    }) => {
      if (!msg || typeof msg.action !== "string") return;
      handleLifecycleAction(msg.action, msg.payload, msg.seq);
    };

    window.__ATP_LIFECYCLE__ = syncReceiver;
    if (Array.isArray(window.__ATP_PENDING_LIFECYCLE__)) {
      const queued = window.__ATP_PENDING_LIFECYCLE__.splice(0);
      for (const item of queued) {
        syncReceiver(item);
      }
    }

    return () => {
      if (window.__ATP_LIFECYCLE__ === syncReceiver) {
        delete window.__ATP_LIFECYCLE__;
      }
      if (leaveFallbackTimerRef.current) {
        window.clearTimeout(leaveFallbackTimerRef.current);
      }
    };
  }, [collapseBar, focusComposerSoon, refreshActiveHarness, refreshSessionState, reportHitRectsNow, tauriMode]);

  useEffect(() => {
    if (!tauriMode) return;
    let rafId: number | null = null;
    const schedule = () => {
      if (rafId !== null) return;
      rafId = window.requestAnimationFrame(() => {
        rafId = null;
        reportHitRectsNow();
      });
    };

    schedule();
    const timers = HIT_RECT_SYNC_DELAYS_MS.map((ms) =>
      window.setTimeout(schedule, ms),
    );

    const mo = new MutationObserver((records) => {
      if (shouldScheduleHitSyncFromMutations(records)) {
        schedule();
      }
    });
    mo.observe(document.body, {
      subtree: true,
      childList: true,
      attributes: true,
      attributeFilter: ["style", "class", "data-atp-hit"],
    });

    const ro = new ResizeObserver(schedule);
    if (stageRef.current) {
      ro.observe(stageRef.current);
    }

    window.addEventListener("resize", schedule);
    window.addEventListener("transitionend", schedule, true);
    return () => {
      if (rafId !== null) window.cancelAnimationFrame(rafId);
      timers.forEach((tid) => window.clearTimeout(tid));
      mo.disconnect();
      ro.disconnect();
      window.removeEventListener("resize", schedule);
      window.removeEventListener("transitionend", schedule, true);
    };
  }, [
    tauriMode,
    expanded,
    edge,
    orientation,
    horizontalWidth,
    verticalWidth,
    verticalHeight,
    anchorOffset,
    interacting,
    panelOpen,
    searchOpen,
    workspaceModalOpen,
    taskbarInsets,
    fullscreenOccluded,
    picks.length,
    unreadCount,
    reportHitRectsNow,
  ]);

  // Global Ctrl+K (Cmd+K) shortcut expands & focuses the main Bar composer for immediate quick search
  useEffect(() => {
    const onShortcut = (e: KeyboardEvent) => {
      if (
        (e.ctrlKey || e.metaKey) &&
        !e.altKey &&
        !e.shiftKey &&
        e.key.toLowerCase() === "k"
      ) {
        e.preventDefault();
        setPanelOpen(false);
        lastVisReasonRef.current = "ctrl-k-search";
        setExpanded(true);
        setLockedOpen(true);
        focusComposerSoon();
      }
    };
    window.addEventListener("keydown", onShortcut);
    return () => window.removeEventListener("keydown", onShortcut);
  }, [focusComposerSoon]);

  // Escape step-down dismiss when no popup/drawer is open (mirrors legacy StateEvent::StepDown)
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      if (workspaceModalOpen) {
        setWorkspaceModalOpen(false);
        return;
      }
      if (searchOpenRef.current) {
        setSearchOpen(false);
        return;
      }
      if (pinnedRef.current || interactingRef.current || !expandedRef.current)
        return;
      collapseBar("escape-key");
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [collapseBar, workspaceModalOpen]);

  // Handlers
  const handleExpand = useCallback(
    (reason: TriggerReason) => {
      if (leaveFallbackTimerRef.current) {
        window.clearTimeout(leaveFallbackTimerRef.current);
        leaveFallbackTimerRef.current = undefined;
      }
      const nextLocked = resolveNextLockedOpenOnExpand(
        reason,
        expandedRef.current,
        lockedOpenRef.current,
      );
      lastVisReasonRef.current = `expand:${reason}`;
      setExpanded(true);
      setLockedOpen(nextLocked);
      if (reason !== "hover-edge" && reason !== "hover-bar") {
        focusComposerSoon();
      }
    },
    [focusComposerSoon],
  );

  const handleRetract = useCallback(
    (reason: TriggerReason) => {
      if (
        (reason === "leave-retract" || reason === "blur-dismiss") &&
        (pinnedRef.current || lockedOpenRef.current || draggingRef.current)
      ) {
        return;
      }
      if (pinnedRef.current) return;
      collapseBar(reason);
    },
    [collapseBar],
  );

  const handleWindowEnter = useCallback(() => {
    if (leaveFallbackTimerRef.current) {
      window.clearTimeout(leaveFallbackTimerRef.current);
      leaveFallbackTimerRef.current = undefined;
    }
  }, []);

  const handleTogglePin = useCallback(() => {
    if (leaveFallbackTimerRef.current) {
      window.clearTimeout(leaveFallbackTimerRef.current);
      leaveFallbackTimerRef.current = undefined;
    }
    setPinned((prev) => {
      const next = !prev;
      lastVisReasonRef.current = next ? "pin-on" : "pin-off";
      if (next) {
        setExpanded(true);
        setLockedOpen(true);
      }
      return next;
    });
  }, []);

  const handleLockOpen = useCallback(() => {
    if (leaveFallbackTimerRef.current) {
      window.clearTimeout(leaveFallbackTimerRef.current);
      leaveFallbackTimerRef.current = undefined;
    }
    setLockedOpen(true);
  }, []);

  const handleDragStateChange = useCallback((dragging: boolean) => {
    draggingRef.current = dragging;
    if (dragging) {
      if (leaveFallbackTimerRef.current) {
        window.clearTimeout(leaveFallbackTimerRef.current);
        leaveFallbackTimerRef.current = undefined;
      }
      setLockedOpen(true);
      if (
        document.documentElement.getAttribute("data-atp-backdrop-stream") !== "1" &&
        performance.now() - lastBackdropCaptureAtRef.current >= 400
      ) {
        setBackdropRefreshTick((n) => n + 1);
      }
    }
  }, []);

  const handleDragDiag = useCallback(
    (phase: "begin" | "step" | "end", detail: string) => {
      if (!tauriMode) return;
      void reportBarDiagnostic("drag-diag", `${phase} ${detail}`);
    },
    [tauriMode],
  );

  const handleDockEdgeChange = useCallback(
    (nextEdge: DockEdge, nextOffset?: AnchorOffset) => {
      if (leaveFallbackTimerRef.current) {
        window.clearTimeout(leaveFallbackTimerRef.current);
        leaveFallbackTimerRef.current = undefined;
      }
      // Horizontal -> Left/Right automatically transitions to Vertical; Vertical -> Top/Bottom stays Vertical (#2)
      const resolved = resolveDockEdgeChange(
        orientationRef.current,
        nextEdge,
        anchorOffsetRef.current,
        nextOffset,
      );
      setOrientation(resolved.orientation);
      setEdge(resolved.edge);
      setAnchorOffset(resolved.anchorOffset);
      // Stay smoothly expanded & locked open — never flash or auto-hide after docking!
      lastVisReasonRef.current = `dock-edge-change:${resolved.edge}`;
      setExpanded(true);
      setLockedOpen(true);
      if (tauriMode && expandedRef.current) {
        visSyncSeqRef.current += 1;
        void setBarVisibilityState(
          true,
          pinnedRef.current,
          visSyncSeqRef.current,
          lastVisReasonRef.current,
        );
      }
      lastHitSignatureRef.current = "__force_resync__";
    },
    [tauriMode],
  );

  const handleSwitchOrientation = useCallback(() => {
    if (leaveFallbackTimerRef.current) {
      window.clearTimeout(leaveFallbackTimerRef.current);
      leaveFallbackTimerRef.current = undefined;
    }
    const resolved = resolveOrientationSwitch(
      orientationRef.current,
      edgeRef.current,
      anchorOffsetRef.current,
    );
    setOrientation(resolved.orientation);
    setEdge(resolved.edge);
    setAnchorOffset(resolved.anchorOffset);
    lastVisReasonRef.current = `switch-orientation:${resolved.orientation}`;
    setExpanded(true);
    setLockedOpen(true);
    lastHitSignatureRef.current = "__force_resync__";
  }, []);

  const handleWidthChange = useCallback(
    (nextW: number, nextOffsetX?: number) => {
      if (orientation === "horizontal") {
        setHorizontalWidth(nextW);
      } else {
        setVerticalWidth(nextW);
      }
      if (nextOffsetX !== undefined) {
        setAnchorOffset((prev) => ({ ...prev, x: nextOffsetX }));
      }
    },
    [orientation],
  );

  const handleHeightChange = useCallback(
    (nextH: number, nextOffsetY?: number) => {
      setVerticalHeight(nextH);
      if (nextOffsetY !== undefined) {
        setAnchorOffset((prev) => ({ ...prev, y: nextOffsetY }));
      }
      if (tauriMode) {
        if (heightSyncTimerRef.current !== undefined) {
          window.clearTimeout(heightSyncTimerRef.current);
        }
        heightSyncTimerRef.current = window.setTimeout(() => {
          heightSyncTimerRef.current = undefined;
          void updateAppSettings({ verticalHeight: nextH });
        }, 250);
      }
    },
    [tauriMode],
  );

  const handleToggleHideBarDuringPick = useCallback(() => {
    setHideBarDuringPick((prev) => {
      const next = !prev;
      if (tauriMode) {
        void updateAppSettings({ hideBarDuringPick: next });
      }
      return next;
    });
  }, [tauriMode]);

  const handleAllowSelfPickChange = useCallback(
    (next: boolean) => {
      setAllowSelfPick(next);
      if (tauriMode) {
        void updateAppSettings({ allowSelfPick: next });
      }
    },
    [tauriMode],
  );

  const handleToggleAntigravityBridge = useCallback(
    (next: boolean) => {
      if (!tauriMode) {
        setAntigravityBridgeConfigured(next);
        setSyncStatusText(
          next
            ? "预览：已开启 Antigravity 实时桥接（Sidecar 托管生效）"
            : "预览：已关闭 Antigravity 实时桥接",
        );
        return;
      }
      void setAntigravityBridgeEnabled(next).then((res) => {
        if (!res.ok || !res.status) {
          setSyncStatusText(`Antigravity 桥接切换失败: ${res.error || "未知错误"}`);
          return;
        }
        setAntigravityBridgeConfigured(res.status.configured);
        setAntigravityBridgeActive(res.status.active);
        if (next) {
          setSyncStatusText(
            res.status.active
              ? "Antigravity Sidecar 桥接已开启且在线"
              : "已开启 Antigravity Sidecar 桥接，请重启一次 Antigravity 生效",
          );
        } else {
          setSyncStatusText("已关闭 Antigravity Sidecar 桥接，回退只读监听与 CLI");
        }
      });
    },
    [tauriMode],
  );

  const handleRestartWebCodexBridge = useCallback(() => {
    if (!tauriMode) {
      setSyncStatusText("预览：已模拟重启 WebCodex-MCP 服务（7750 + 3006）");
      return;
    }
    setWebcodexRestarting(true);
    setSyncStatusText("正在重启 WebCodex-MCP（7750 + 3006）…");
    void restartWebCodexBridge()
      .then((res) => {
        if (res.status) setWebcodexBridgeStatus(res.status);
        if (!res.ok) {
          setSyncStatusText(`WebCodex-MCP 重启失败: ${res.error || "请检查 mcp-ops.ps1"}`);
          return;
        }
        const st = res.status;
        if (st && st.serverOnline && st.proxyOnline) {
          setSyncStatusText(`WebCodex-MCP 重启成功 · 7750/3006 已就绪（${st.projectCount} 个项目）`);
        } else {
          setSyncStatusText("WebCodex-MCP 已执行重启，请确认端口状态");
        }
        if (selectionRef.current.harness === "webcodex") {
          void refreshActiveHarness("webcodex");
        }
      })
      .finally(() => {
        setWebcodexRestarting(false);
      });
  }, [tauriMode, refreshActiveHarness]);

  const handleToggleCodexBridge = useCallback(
    (next: boolean) => {
      if (!tauriMode) {
        setCodexBridgeConfigured(next);
        setSyncStatusText(
          next
            ? "预览：已开启 Codex 实时桥接（正式环境需重启 Codex 生效）"
            : "预览：已关闭 Codex 实时桥接",
        );
        return;
      }
      void setCodexBridgeEnabled(next).then((res) => {
        if (!res.ok || !res.status) {
          setSyncStatusText(`Codex 桥接切换失败: ${res.error || "未知错误"}`);
          return;
        }
        setCodexBridgeConfigured(res.status.configured);
        setCodexBridgeActive(res.status.active);
        if (next) {
          setSyncStatusText(
            res.status.active
              ? "Codex 共享桥接已开启且在线"
              : "已开启 Codex 共享桥接，请重启一次 Codex 桌面端生效",
          );
        } else {
          setSyncStatusText(
            res.status.active
              ? "已关闭桥接注册表入口，当前会话将在 Codex 重启后恢复默认"
              : "已关闭 Codex 共享桥接",
          );
        }
      });
    },
    [tauriMode],
  );

  // Scheme B (Liquid Glass) transparent-window desktop backdrop lifecycle (Fix A):
  // Captures the live desktop behind the full-stage window on show / scheme switch / resync,
  // and releases it immediately when collapsed or switched away from Liquid Glass.
  useEffect(() => {
    const root = document.documentElement;
    if (!tauriMode || !expanded || scheme !== "liquid") {
      root.removeAttribute("data-atp-backdrop-wanted");
      root.removeAttribute("data-atp-has-backdrop");
      root.removeAttribute("data-atp-backdrop-stream");
      root.style.removeProperty("--atp-backdrop-url");
      root.style.removeProperty("--atp-stage-w");
      root.style.removeProperty("--atp-stage-h");
      if (tauriMode) {
        void setBackdropStreamActive(false).catch(() => {});
      }
      return;
    }
    let cancelled = false;
    root.setAttribute("data-atp-backdrop-wanted", "1");
    lastBackdropCaptureAtRef.current = performance.now();
    void captureDesktopBackdrop()
      .then((shot) => {
        if (cancelled || !shot?.dataUrl) return;
        root.style.setProperty("--atp-backdrop-url", `url("${shot.dataUrl}")`);
        root.style.setProperty("--atp-stage-w", `${shot.stageWidthDip}px`);
        root.style.setProperty("--atp-stage-h", `${shot.stageHeightDip}px`);
        root.setAttribute("data-atp-has-backdrop", "1");
      })
      .catch(() => {});
    return () => {
      cancelled = true;
      if (tauriMode) {
        void setBackdropStreamActive(false).catch(() => {});
      }
    };
  }, [tauriMode, expanded, scheme, backdropRefreshTick]);

  useEffect(() => {
    if (!tauriMode) return;
    reportHitRectsNow();
  }, [pendingApproval, tauriMode, reportHitRectsNow]);

  const handleResetCenter = useCallback(() => {
    setAnchorOffset({ x: 0, y: 0 });
  }, []);

  const handleAddPick = useCallback(() => {
    if (!tauriMode) {
      const preset = PICK_POOL_12[pickSeqRef.current % PICK_POOL_12.length];
      pickSeqRef.current += 1;
      setPicks((prev) =>
        renumberPickAttachments([
          ...prev,
          { ...preset, id: `${preset.id}-${Date.now()}-${pickSeqRef.current}` },
        ]),
      );
      return;
    }
    // In desktop mode, remind user cleanly via a lightweight assistant hint
    setMessages((prev) => [
      ...prev,
      {
        id: `hint-${Date.now()}`,
        role: "assistant",
        text: "按住 **Ctrl** 在屏幕任意控件上点选或框选即可自动拾取并带入此悬浮条（松开 Ctrl 立即呈现极简胶囊）。",
      },
    ]);
  }, [tauriMode]);

  const handleRemovePick = useCallback(
    (id: string) => {
      const next = renumberPickAttachments(
        picksRef.current.filter((p) => p.id !== id),
      );
      picksRef.current = next;
      pickSeqRef.current = next.length;
      setPicks(next);
      if (tauriMode) {
        void reportCapsulesCount(next.length, false, {
          removedPickId: id,
          activePickIds: next.map((p) => p.id),
        });
      }
    },
    [tauriMode],
  );

  const handlePanelOpenChange = useCallback((open: boolean) => {
    setPanelOpen(open);
    if (open) {
      setSearchOpen(false);
    }
  }, []);

  // Re-probe live Harness running state whenever the settings panel opens
  useEffect(() => {
    if (!tauriMode || !panelOpen) return;
    let alive = true;
    void loadHarnessAvailability().then((avail) => {
      if (alive && Object.keys(avail).length > 0) {
        setAvailability(avail);
      }
    });
    return () => {
      alive = false;
    };
  }, [panelOpen, tauriMode]);

  const handleSearchOpenChange = useCallback((open: boolean) => {
    setSearchOpen(open);
    if (open) {
      setPanelOpen(false);
    }
  }, []);

  const handleQuickSearchCite = useCallback(
    async (hit: SearchHitDto, opts: { keepOpen: boolean }) => {
      const capsule =
        (tauriMode
          ? await quickSearchBuildCapsule(hit.path, hit.name, hit.kind)
          : null) ?? buildFallbackQuickSearchCapsule(hit);

      pickSeqRef.current += 1;
      const seq = pickSeqRef.current;
      const category = inferQuickSearchCapsuleCategory(hit.kind, hit.ext);
      const categoryLabel =
        hit.kind === "app" ? "应用" : hit.kind === "dir" ? "目录" : "文件";
      const accentColor =
        hit.kind === "app"
          ? "#2563EB"
          : hit.kind === "dir"
            ? "#D97706"
            : "#059669";
      const extLabel = hit.ext ? hit.ext.replace(/^\./, "").toUpperCase() : "";

      const item: PickAttachment = {
        id: `qs-${Date.now()}-${seq}`,
        title: capsule.summaryTitle || hit.name,
        displayName: hit.name,
        subtitle: hit.parentDisplay || hit.path,
        summary: capsule.summaryBody || capsule.summaryDetail || hit.path,
        category,
        categoryLabel,
        seq,
        appName:
          hit.kind === "app"
            ? "应用秒搜"
            : hit.kind === "dir"
              ? "文件夹秒搜"
              : "文件秒搜",
        kind: "region",
        resolution: extLabel || categoryLabel,
        accentColor,
        promptText: capsule.text,
      };

      const prev = picksRef.current;
      const nextSeq = prev.length + 1;
      const nextItem = {
        ...item,
        id: `qs-${Date.now()}-${nextSeq}`,
        seq: nextSeq,
      };
      const next = renumberPickAttachments([...prev, nextItem]);
      picksRef.current = next;
      pickSeqRef.current = next.length;
      setPicks(next);
      if (tauriMode) {
        void reportCapsulesCount(next.length, true);
      }
      setSyncStatusText(`已引用：${hit.name}`);

      if (!opts.keepOpen) {
        setSearchOpen(false);
        focusComposerSoon();
      }
    },
    [focusComposerSoon, tauriMode],
  );

  const handleClearPicks = useCallback(() => {
    pickSeqRef.current = 0;
    setPicks([]);
    if (tauriMode) {
      void reportCapsulesCount(0, false, {
        activePickIds: [],
        clearAll: true,
      });
    }
  }, [tauriMode]);

  const handleReorderPicks = useCallback(
    (orderedPickIds: string[]) => {
      const prev = picksRef.current;
      const reordered = renumberPickAttachments(
        orderPicksByIds(prev, orderedPickIds),
      );
      const unchanged =
        reordered.length === prev.length &&
        reordered.every((p, idx) => p.id === prev[idx]?.id && p.seq === prev[idx]?.seq);
      if (unchanged) return;
      picksRef.current = reordered;
      pickSeqRef.current = reordered.length;
      setPicks(reordered);
      if (tauriMode) {
        void reportCapsulesCount(reordered.length, false, {
          activePickIds: reordered.map((p) => p.id),
        });
      }
    },
    [tauriMode],
  );

  const handleSelectionChange = useCallback(
    (next: CommandSelection) => {
      const prev = selectionRef.current;
      if (approvalRef.current || switchingRef.current || (activeTurnIdRef.current && !sameTarget(prev,next))) {
        setSyncStatusText("请等待当前操作完成，或先停止生成");
        return;
      }
      if (!sameTarget(prev,next)) quickBound.current=null;
      if (
        next.harness !== prev.harness ||
        next.session !== prev.session ||
        next.workspace !== prev.workspace
      ) {
        if (syncTimerRef.current) {
          window.clearTimeout(syncTimerRef.current);
          syncTimerRef.current = undefined;
        }
      }
      if (next.harness !== prev.harness) {
        const updatedMem = rememberHarnessSelection(
          prev.harness,
          prev.workspace,
          prev.session,
          prev.session === "__new__" && sessionChosenRef.current,
        );
        const restored = buildRestoredSelection(
          next.harness,
          liveCatalogRef.current,
          updatedMem,
        );
        sessionChosenRef.current = Boolean(updatedMem[next.harness]?.session);
        setSelection(restored);
        return;
      }
      // Any session or workspace the user picks is an explicit choice; auto-adoption must not
      // overwrite it on the next catalog refresh, and it must persist across restarts.
      if (next.session !== prev.session || next.workspace !== prev.workspace) {
        sessionChosenRef.current = true;
        rememberHarnessSelection(
          next.harness,
          next.workspace,
          next.session,
          true,
        );
      }
      setSelection(next);
      if (!tauriMode) return;
      if (
        next.harness === prev.harness &&
        (next.model !== prev.model ||
          next.effort !== prev.effort ||
          next.permission !== prev.permission)
      ) {
        if (syncTimerRef.current) {
          window.clearTimeout(syncTimerRef.current);
        }
        syncTimerRef.current = window.setTimeout(() => {
          syncTimerRef.current = undefined;
          setSyncing(true);
          void syncHarnessPrefs(next.harness, {
            sessionId: next.session,
            model: next.model,
            effort: next.effort,
            mode: next.permission,
          }).then((res) => {
            setSyncing(false);
            if (
              next.harness === "codex" &&
              typeof res.state?.readOnlyInDesktop === "boolean"
            ) {
              setCodexBridgeActive(!res.state.readOnlyInDesktop);
            }
            if (res.ok) {
              setSyncStatusText(
                res.state?.sourceNote || "已同步至 Harness 配置",
              );
            } else {
              setSyncStatusText(`同步失败: ${res.error || "未知错误"}`);
            }
          });
        }, 240);
      }
    },
    [rememberHarnessSelection, tauriMode],
  );

  const commitWorkspacePath = useCallback(
    async (rawPath: string) => {
      const chosenPath = rawPath.trim();
      if (!chosenPath || activeTurnIdRef.current || switchingRef.current) return;
      const hid = selectionRef.current.harness;
      setWorkspaceModalOpen(false);

      if (!tauriMode) {
        const label =
          chosenPath.split(/[\\/]/).filter(Boolean).pop() || chosenPath;
        setLiveCatalog((prev) => ({
          ...prev,
          [hid]: upsertOptimisticWorkspace(
            prev[hid] ?? HARNESS_MATRIX[hid],
            chosenPath,
          ),
        }));
        rememberHarnessSelection(hid, chosenPath, "__new__", true);
        setSelection((prev) => ({
          ...prev,
          workspace: chosenPath,
          session: "__new__",
        }));
        setSyncStatusText(`预览：已添加工作区 ${label}`);
        return;
      }

      setSyncing(true);
      const res = await registerHarnessWorkspace(hid, chosenPath);
      setSyncing(false);
      if (selectionRef.current.harness!==hid || activeTurnIdRef.current || switchingRef.current) return;
      if (res.ok) {
        setLiveCatalog((prev) => ({
          ...prev,
          [hid]: upsertOptimisticWorkspace(
            prev[hid] ?? makeEmptyLiveHarnessDef(hid),
            chosenPath,
          ),
        }));
        rememberHarnessSelection(hid, chosenPath, "__new__", true);
        setSelection((prev) => ({
          ...prev,
          workspace: chosenPath,
          session: "__new__",
        }));
        setSyncStatusText("已添加工作区");
        await refreshActiveHarness(hid, chosenPath);
      } else {
        setSyncStatusText(`添加工作区失败: ${res.error || "未知错误"}`);
      }
    },
    [refreshActiveHarness, tauriMode],
  );

  const pickFolderGuarded = useCallback(async (): Promise<string | null> => {
    nativePickerOpenRef.current = true;
    setNativePickerOpen(true);
    try {
      return await pickWorkspaceFolder();
    } finally {
      // Keep nativePickerOpen guard briefly across focus return so Windows focus-loss / mouseup never collapses the bar (#9)
      if (nativePickerTimerRef.current !== undefined) {
        window.clearTimeout(nativePickerTimerRef.current);
      }
      nativePickerTimerRef.current = window.setTimeout(() => {
        nativePickerTimerRef.current = undefined;
        nativePickerOpenRef.current = false;
        setNativePickerOpen(false);
      }, 280);
    }
  }, []);

  const handleAddWorkspace = useCallback(async () => {
    if (tauriMode) {
      const chosenPath = await pickFolderGuarded();
      if (chosenPath) {
        await commitWorkspacePath(chosenPath);
      }
      return;
    }

    setWorkspaceModalHint("请输入本机工作区绝对路径（例如 D:/Projects/my-app）");
    setWorkspacePathInput("");
    setWorkspaceModalOpen(true);
  }, [commitWorkspacePath, pickFolderGuarded, tauriMode]);

  const commitNewSessionWithTitle = useCallback(
    (rawTitle: string, curSel?: CommandSelection) => {
      const cur = curSel ?? selectionRef.current;
      const wsKey = pendingSessionKey(cur.harness, cur.workspace);
      const { customTitle, displayLabel } = normalizeNewSessionTitle(rawTitle);

      // Keep the newly created conversation as an unsent local draft (`__new__`) so clicking
      // `+ 新建对话` NEVER spawns empty "Untitled Conversation" rows in Antigravity/DSH before
      // a message is actually sent. First-message send creates the real conversation on the host,
      // and deleting an unsent draft cleanly discards it locally.
      const draftEntry: PendingSessionEntry = {
        id: "__new__",
        label: displayLabel,
        time: "新对话",
        customTitle,
      };
      pendingSessionsRef.current = {
        ...pendingSessionsRef.current,
        [wsKey]: draftEntry,
      };
      setPendingSessions(pendingSessionsRef.current);
      rememberHarnessSelection(cur.harness, cur.workspace, "__new__", true);
      sessionChosenRef.current = true;
      setSelection((prev) =>
        prev.harness === cur.harness && prev.workspace === cur.workspace
          ? { ...prev, session: "__new__" }
          : prev,
      );
      setSyncStatusText(
        tauriMode
          ? `新对话「${displayLabel}」已就绪（发首条消息时同步创建，点右侧删除可取消）`
          : `已新建对话：${displayLabel}`,
      );
    },
    [tauriMode],
  );

  const handleDisposeSession = useCallback(
    async (sessionId: string, action: "archive" | "delete") => {
      if (activeTurnIdRef.current || switchingRef.current) return;
      const cur = selectionRef.current;
      const background=parked.find({...cur,session:sessionId});
      if (background && !background.done) { setSyncStatusText("请先停止该对话的后台任务");return; }
      const wsKey = pendingSessionKey(cur.harness, cur.workspace);

      if (sessionId === "__new__") {
        editingSessionIdRef.current = null;
        editingSessionDraftRef.current = "";
        setEditingSessionId(null);
        setEditingSessionDraft("");

        const nextPending = { ...pendingSessionsRef.current };
        delete nextPending[wsKey];
        pendingSessionsRef.current = nextPending;
        setPendingSessions(nextPending);

        const baseWs = liveCatalogRef.current[cur.harness]?.workspaces.find(
          (w) => w.id === cur.workspace,
        );
        const fallbackSid = baseWs?.sessions[0]?.id ?? "";
        if (cur.session === "__new__") {
          setMessages([]);
          setSelection((prev) => ({ ...prev, session: fallbackSid }));
        }
        setSyncStatusText("已取消新建对话（未创建主程序会话）");
        return;
      }


      if (pendingSessionsRef.current[wsKey]?.id === sessionId) {
        const nextPending = { ...pendingSessionsRef.current };
        delete nextPending[wsKey];
        pendingSessionsRef.current = nextPending;
        setPendingSessions(nextPending);
      }

      const curCatalogDef = liveCatalogRef.current[cur.harness];
      const targetWs = curCatalogDef?.workspaces.find((w) => w.id === cur.workspace);
      const removedIndex = targetWs?.sessions.findIndex((s) => s.id === sessionId) ?? -1;
      const removedSession =
        removedIndex >= 0 && targetWs ? targetWs.sessions[removedIndex] : null;
      const nextRemainingSid =
        targetWs?.sessions.filter((s) => s.id !== sessionId)[0]?.id ?? "";

      const dKey = disposedSessionKey(cur.harness, sessionId);
      const untilMs = Date.now() + 4500;
      const nextDisposed = { ...disposedSessionsRef.current, [dKey]: untilMs };
      disposedSessionsRef.current = nextDisposed;
      setDisposedSessions(nextDisposed);
      const pruneTid = window.setTimeout(() => {
        disposedTimersRef.current.delete(pruneTid);
        const now = Date.now();
        const curMap = disposedSessionsRef.current;
        if (dKey in curMap && (curMap[dKey] ?? 0) <= now) {
          const pruned = { ...curMap };
          delete pruned[dKey];
          disposedSessionsRef.current = pruned;
          setDisposedSessions(pruned);
        }
      }, 4600);
      disposedTimersRef.current.add(pruneTid);

      setLiveCatalog((prev) => {
        const target = prev[cur.harness];
        if (!target) return prev;
        const nextWorkspaces = target.workspaces.map((w) => {
          if (w.id !== cur.workspace) return w;
          return { ...w, sessions: w.sessions.filter((s) => s.id !== sessionId) };
        });
        return { ...prev, [cur.harness]: { ...target, workspaces: nextWorkspaces } };
      });

      if (cur.session === sessionId) {
        setMessages([]);
        setSelection((prev) =>
          prev.harness === cur.harness && prev.session === sessionId
            ? { ...prev, session: nextRemainingSid }
            : prev,
        );
      }

      if (!tauriMode) {
        setSyncStatusText(action === "delete" ? "预览：已删除对话" : "预览：已归档对话");
        return;
      }

      setSyncing(true);
      const res = await disposeHarnessSession(cur.harness, sessionId, action);
      setSyncing(false);
      if (res.ok) {
        parked.resume({...cur,session:sessionId});
        markLocal({...cur,session:sessionId});
        if (curCatalogDef) changeShortcut({type:"missing",row:describe({...cur,session:sessionId},curCatalogDef),text:action==="delete"?"已删除":"已归档"});
        setSyncStatusText(action === "delete" ? "已删除对话" : "已归档对话");
        await new Promise((r) => setTimeout(r, 180));
        await refreshActiveHarness(cur.harness);
      } else {
        const restoredDisposed = { ...disposedSessionsRef.current };
        delete restoredDisposed[dKey];
        disposedSessionsRef.current = restoredDisposed;
        setDisposedSessions(restoredDisposed);
        if (removedSession) {
          setLiveCatalog((prev) => {
            const target = prev[cur.harness];
            if (!target) return prev;
            const nextWorkspaces = target.workspaces.map((w) => {
              if (w.id !== cur.workspace || w.sessions.some((s) => s.id === removedSession.id)) {
                return w;
              }
              const copy = [...w.sessions];
              const insertAt = Math.min(Math.max(removedIndex, 0), copy.length);
              copy.splice(insertAt, 0, removedSession);
              return { ...w, sessions: copy };
            });
            return { ...prev, [cur.harness]: { ...target, workspaces: nextWorkspaces } };
          });
        }
        setSyncStatusText(
          `${action === "delete" ? "删除" : "归档"}失败: ${res.error || "未知错误"}`,
        );
        await refreshActiveHarness(cur.harness);
      }
    },
    [refreshActiveHarness, tauriMode],
  );

  const handleCreateSession = useCallback(
    async (opts?: { inlineRename?: boolean }) => {
      if (activeTurnIdRef.current || switchingRef.current) {
        setSyncStatusText("请等待回复完成，或先停止生成");
        return;
      }
      quickBound.current=null;
      activeAssistantMsgIdRef.current = null;
      setIsRunning(false);
      setMessages([]);
      sessionChosenRef.current = true;

      const cur = selectionRef.current;
      const inlineRename = opts?.inlineRename ?? true;
      if (!inlineRename) {
        editingSessionIdRef.current = null;
        editingSessionDraftRef.current = "";
        setEditingSessionId(null);
        setEditingSessionDraft("");
        await commitNewSessionWithTitle("", cur);
        return;
      }

      const wsKey = pendingSessionKey(cur.harness, cur.workspace);
      const initialEntry: PendingSessionEntry = {
        id: "__new__",
        label: "新对话",
        time: "新对话",
        customTitle: "",
      };
      pendingSessionsRef.current = {
        ...pendingSessionsRef.current,
        [wsKey]: initialEntry,
      };
      rememberHarnessSelection(cur.harness, cur.workspace, "__new__", true);
      setPendingSessions(pendingSessionsRef.current);
      setSelection((prev) => ({ ...prev, session: "__new__" }));
      editingSessionIdRef.current = "__new__";
      editingSessionDraftRef.current = "";
      setEditingSessionId("__new__");
      setEditingSessionDraft("");
      setSyncStatusText("请在对话列表输入名称（留空默认「新对话」）");
    },
    [commitNewSessionWithTitle],
  );

  const handleCommitSessionName = useCallback(
    (rawTitle: string) => {
      if (editingSessionIdRef.current == null) return;
      editingSessionIdRef.current = null;
      editingSessionDraftRef.current = "";
      setEditingSessionId(null);
      setEditingSessionDraft("");
      void commitNewSessionWithTitle(rawTitle, selectionRef.current);
    },
    [commitNewSessionWithTitle],
  );

  const handleStartRenameSession = useCallback(
    (sessionId: string, currentLabel: string) => {
      editingSessionIdRef.current = sessionId;
      editingSessionDraftRef.current = currentLabel;
      setEditingSessionId(sessionId);
      setEditingSessionDraft(currentLabel);
    },
    [],
  );

  const handleCancelRenameSession = useCallback(() => {
    editingSessionIdRef.current = null;
    editingSessionDraftRef.current = "";
    setEditingSessionId(null);
    setEditingSessionDraft("");
  }, []);

  const handleClearThread = useCallback(() => {
    void handleCreateSession({ inlineRename: false });
  }, [handleCreateSession]);

  const selectQuick = async (row: Shortcut, send: boolean): Promise<string | null> => {
    const origin = selectionRef.current;
    const canLeave = () =>
      !activeTurnIdRef.current ||
      (receipt.current?.accepted && isReal(origin) && !approvalRef.current);
    if (approvalBusy || !canLeave() || (isRunning && !tauriMode))
      return "请等待提交完成或先处理审批";
    if (
      send &&
      (sameTarget(row, origin) ? activeTurnIdRef.current : parked.find(row)?.done === false)
    )
      return "目标正在回复，请先切换查看";
    if (
      switchingRef.current ||
      !startupHydrated ||
      syncing ||
      workspaceModalOpen ||
      nativePickerOpen
    )
      return "正在连接，请稍后重试";
    if (!isReal(row)) return "请选择已有对话";
    if (syncTimerRef.current !== undefined) {
      window.clearTimeout(syncTimerRef.current);
      syncTimerRef.current = undefined;
    }
    const ticket = ++quickEpoch.current;
    switchingRef.current = true;
    setSwitching(true);
    try {
      const [live, state] = await Promise.all([
        loadHarnessLiveMatrix(row.harness),
        loadHarnessSessionState(row.harness, row.session),
      ]);
      if (
        ticket !== quickEpoch.current ||
        !expandedRef.current ||
        !sameTarget(origin, selectionRef.current) ||
        !canLeave()
      ) {
        return "切换已取消";
      }
      if (
        tauriMode &&
        (!live.def.connected ||
          !state ||
          state.sessionId !== row.session ||
          state.harness !== toBackendHarness(row.harness))
      ) {
        return "暂时无法确认目标对话，已保留原对话";
      }
      if (
        !resolveExact(live.def, row) ||
        disposedSessionsRef.current[disposedSessionKey(row.harness, row.session)] > Date.now()
      ) {
        quick.change({ type: "missing", row, text: "目录中未找到，点击重试" });
        return "该工作区中未找到此对话，请检查是否已归档或移动";
      }
      if (send && state?.running) return "目标正在运行，请先切换查看";
      const matched = matchSessionModelAndEffort(
        live.def.models,
        state?.model,
        state?.effort,
        live.defaultModel || live.def.models[0]?.id || "",
        live.defaultEffort || "",
      );
      const next: CommandSelection = {
        harness: row.harness,
        workspace: row.workspace,
        session: row.session,
        model: matched.model,
        effort: matched.effort,
        permission: state?.mode?.trim() || live.def.defaultPermission,
      };
      // Commit a validated tuple in one render. Never take handleSelectionChange's
      // restore-last-session path or synchronize the old client's preferences.
      ++harnessRefreshSeqRef.current;
      ++sessionRefreshSeqRef.current;
      workspacePathsRef.current[row.harness] = live.workspacePaths;
      sessionChosenRef.current = true;
      quickBound.current = next;
      validatedCatalog.current = origin.harness !== next.harness ? next : null;
      switchingRef.current = false;
      flushSync(() => {
        if (!sameTarget(origin, next)) {
          if (activeTurnIdRef.current && receipt.current) {
            parked.park(origin, receipt.current, currentMessages.current);
            markLocal(origin, { running: true, unread: false });
            activeTurnIdRef.current = null;
            activeTurnHarnessRef.current = null;
            activeAssistantMsgIdRef.current = null;
            receipt.current = null;
            setIsRunning(false);
          }
          setMessages([]);
        }
        if (row.unavailable) changeShortcut({ type: "missing", row, text: "" });
        setLiveCatalog((prev) => ({ ...prev, [row.harness]: live.def }));
        rememberHarnessSelection(next.harness, next.workspace, next.session, true);
        setExternalRunning(!!state?.running);
        setSelection(next);
        setSwitching(false);
      });
      return sameTarget(selectionRef.current, next) ? null : "目标已变化，未发送";
    } finally {
      switchingRef.current = false;
      setSwitching(false);
    }
  };

  const handleCancelReply = useCallback(() => {
    const id = activeTurnIdRef.current;
    if (!id) return;
    const tx = receipt.current;
    if (tx && !tx.accepted) setMessages((prev) => prev.filter((m) => m.id !== tx.userId));
    receipt.current = null;
    releaseTurn(id);
    void cancelHarnessTurn(id);
  }, [releaseTurn]);

  const handleSendMessage = useCallback(
    async (text: string, inlinePayload?: InlineSubmissionPayload) => {
      if (
        switchingRef.current ||
        activeTurnIdRef.current ||
        !sameTarget(selection, selectionRef.current)
      )
        return false;
      if (
        tauriMode &&
        quickBound.current &&
        sameTarget(quickBound.current, selection) &&
        !resolveExact(liveCatalog[selection.harness]!, selection)
      ) {
        setSyncStatusText("目标暂时不可用，请重新选择对话");
        return false;
      }
      const ordered = inlinePayload
        ? orderPicksByIds(picks, inlinePayload.orderedPickIds)
        : [...picks];
      const capturedPicks = renumberPickAttachments(ordered);
      const displayText = inlinePayload ? inlinePayload.displayText : text;
      const agentInlineText = inlinePayload ? inlinePayload.agentText : text;
      const userTurn: ChatTurn = {
        id: `u-${Date.now()}`,
        role: "user",
        text: displayText,
        attachments: capturedPicks.length > 0 ? capturedPicks : undefined,
      };
      const acknowledge = () => {
        const remaining = renumberPickAttachments(
          remainingDraftPicks(picksRef.current, capturedPicks),
        );
        picksRef.current = remaining;
        pickSeqRef.current = remaining.length;
        setPicks(remaining);
        return true;
      };
      if (tauriMode) {
        void reportBarDiagnostic("submitted", `picks=${capturedPicks.length}`);
      }
      setIsRunning(true);

      if (!tauriMode) {
        setMessages((prev) => [...prev, userTurn]);
        changeShortcut({
          type: "use",
          row: describe(selection, liveCatalog[selection.harness]!),
          time: Date.now(),
        });
        const { h, ws, model, effort, perm } = resolveSelectionLabels(selection, liveCatalog);
        window.setTimeout(() => {
          setMessages((prev) => [
            ...prev,
            {
              id: `a-${Date.now()}`,
              role: "assistant",
              text: `已路由至 **${h.name}** / \`${ws.label}\` / **${model.label}**（${effort.label}，${perm.label}）：\n\n${agentInlineText || displayText}`,
            },
          ]);
          setIsRunning(false);
          setUnreadCount((c) => c + 1);
        }, 320);
        return acknowledge();
      }

      const turnId = `turn-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
      receipt.current = { id: turnId, origin: selection, userId: userTurn.id, accepted: false };
      activeTurnIdRef.current = turnId;
      activeTurnHarnessRef.current = toBackendHarness(selection.harness);
      activeAssistantMsgIdRef.current = `a-${turnId}`;

      const attachments: { kind: string; path: string; name: string }[] = [];
      let composedPrompt = agentInlineText;
      if (capturedPicks.length > 0) {
        const intent = contextIntent(agentInlineText);
        const routerOut = await buildTurnContextRouter(
          turnId,
          capturedPicks.map((p, idx) => ({
            seq: idx + 1,
            badge: formatCircledSeq(idx + 1),
            title: p.title,
            displayName: p.displayName || "",
            kind: p.kind,
            intent,
            promptText: p.promptText || "",
            imagePaths: p.imagePaths ?? [],
          })),
        );
        if (activeTurnIdRef.current !== turnId) return false;
        const current = selectionRef.current;
        if (
          !routerOut?.routerPath ||
          routerOut.pickCount !== capturedPicks.length ||
          current.harness !== selection.harness ||
          current.workspace !== selection.workspace ||
          current.session !== selection.session
        ) {
          releaseTurn(turnId);
          setMessages((prev) => prev.filter((m) => m.id !== userTurn.id));
          setSyncStatusText("上下文构建失败或对话已切换，草稿已保留，请重试");
          return false;
        }
        attachments.push({
          kind: "context_router",
          path: routerOut.routerPath,
          name: "router.json",
        });
        composedPrompt =
          agentInlineText || capturedPicks.map((_, idx) => formatCircledSeq(idx + 1)).join(" ");
      }

      const cwd = workspacePathsRef.current[selection.harness]?.[selection.workspace];
      const wsKey = pendingSessionKey(selection.harness, selection.workspace);
      let resolvedSessionTitle = pendingSessionsRef.current[wsKey]?.customTitle?.trim() || "";
      if (editingSessionIdRef.current === "__new__") {
        const { customTitle, displayLabel } = normalizeNewSessionTitle(
          editingSessionDraftRef.current,
        );
        editingSessionIdRef.current = null;
        editingSessionDraftRef.current = "";
        setEditingSessionId(null);
        setEditingSessionDraft("");
        resolvedSessionTitle = customTitle;
        const committedEntry: PendingSessionEntry = {
          id: "__new__",
          label: displayLabel,
          time: "新对话",
          customTitle,
        };
        pendingSessionsRef.current = {
          ...pendingSessionsRef.current,
          [wsKey]: committedEntry,
        };
        setPendingSessions(pendingSessionsRef.current);
      }

      if (activeTurnIdRef.current !== turnId || !sameTarget(selectionRef.current, selection)) {
        releaseTurn(turnId);
        return false;
      }
      setMessages((prev) => [...prev, userTurn]);
      const res = await sendHarnessPrompt({
        harness: selection.harness,
        turnId,
        cwd,
        projectId: selection.workspace,
        sessionId: selection.session,
        sessionTitle: resolvedSessionTitle || undefined,
        model: selection.model,
        effort: selection.effort,
        permissionMode: selection.permission,
        prompt: composedPrompt,
        attachments,
      });

      const tx = receipt.current;
      if (
        !tx ||
        tx.id !== turnId ||
        activeTurnIdRef.current !== turnId ||
        !acceptedTarget(selection, selectionRef.current, tx.assigned)
      ) {
        releaseTurn(turnId);
        setMessages((prev) => prev.filter((m) => m.id !== userTurn.id));
        return false;
      }
      if (!res.ok) {
        releaseTurn(turnId);
        setMessages((prev) => [
          ...prev.filter((m) => m.id !== userTurn.id),
          {
            id: `err-${Date.now()}`,
            role: "assistant",
            text: `⚠️ 发送失败（${HARNESS_MATRIX[selection.harness].name}）：${res.error || "后端未响应"}`,
          },
        ]);
        return false;
      }
      tx.accepted = true;
      if (tx.completed) releaseTurn(turnId);
      const target = selectionRef.current;
      if (isReal(target))
        changeShortcut({
          type: "use",
          row: describe(target, liveCatalogRef.current[target.harness]!),
          time: Date.now(),
        });
      return acknowledge();
    },
    [changeShortcut, liveCatalog, picks, selection, tauriMode, releaseTurn],
  );

  const motionParams: DockMotionParams = useMemo(
    () => ({
      ...DEFAULT_MOTION_PARAMS,
      taskbarHeightPx: taskbarInsets.bottom,
      taskbarTopPx: taskbarInsets.top,
      taskbarLeftPx: taskbarInsets.left,
      taskbarRightPx: taskbarInsets.right,
    }),
    [taskbarInsets],
  );

  const activeWidthPx =
    orientation === "horizontal" ? horizontalWidth : verticalWidth;

  const panelDirection: "up" | "down" = edge === "top" ? "down" : "up";
  const panelAlign: "center" | "left" | "right" =
    edge === "left" ? "left" : edge === "right" ? "right" : "center";
  const verticalDockSide: DockSide = edge === "left" ? "left" : "right";

  const latestAssistantText = useMemo(
    () =>
      [...messages]
        .reverse()
        .find((m) => m.role === "assistant")
        ?.text.replace(/```[\s\S]*?```/g, "[代码块]")
        .replace(/[*`#\n]+/g, " ")
        .trim() ?? "",
    [messages],
  );

  return (
    <QuickContext.Provider value={{...quick,busy:switching,running:isRunning || externalRunning,scheme,polarity:effectivePolarity,
      select:selectQuick,create:()=>{if(!activeTurnIdRef.current) void handleCreateSession({inlineRename:false});},
      setOpen:(next)=>{if(next===false) ++quickEpoch.current;quick.setOpen(next);}}}>
    <HarnessRuntime
      messages={messages}
      isRunning={isRunning}
      onSendText={handleSendMessage}
      onCancel={handleCancelReply}
    >
      <div
        ref={stageRef}
        data-scheme={scheme}
        data-liquid-low-spec={liquidGlassLowSpec ? "1" : "0"}
        onMouseDown={(e) => {
          if (nativePickerOpenRef.current) return;
          const target = e.target as HTMLElement | null;
          const insideInteractive = Boolean(
            target &&
              (target.closest("[data-atp-hit]") ||
                target.closest('[data-atp-modal="env"]')),
          );
          if (tauriMode) {
            if (insideInteractive) {
              void focusBarWindow();
            } else if (
              expandedRef.current &&
              !pinnedRef.current &&
              !draggingRef.current
            ) {
              collapseBar("stage-outside-click");
            }
            return;
          }
          // In browser preview (?mode=desktop), clicking outside the bar/popups simulates native OutsideClickHide
          if (
            !insideInteractive &&
            expandedRef.current &&
            !pinnedRef.current &&
            !draggingRef.current
          ) {
            collapseBar("stage-outside-click");
          }
        }}
        data-stage-flush={stageFlushTick % 2}
        className="relative h-screen w-screen overflow-hidden bg-transparent select-none"
      >
        <LiquidGlassSvgDefs />
        <DockMotionShell
          edge={edge}
          orientation={orientation}
          expanded={expanded}
          pinned={pinned}
          lockedOpen={lockedOpen}
          interactionLocked={interacting || searchOpen || quick.open || switching}
          unreadCount={unreadCount}
          working={isRunning || externalRunning}
          widthPx={activeWidthPx}
          heightPx={computeEffectiveVerticalHeight(
            verticalHeight,
            stageViewport.h,
            taskbarInsets,
            DEFAULT_MOTION_PARAMS.edgeGapPx,
            DEFAULT_MOTION_PARAMS.minVerticalHeightPx,
            DEFAULT_MOTION_PARAMS.maxVerticalHeightPx,
          )}
          anchorOffset={anchorOffset}
          harness={selection.harness}
          scheme={scheme}
          polarity={effectivePolarity}
          motion={motionParams}
          suppressCollapsedEdge={fullscreenOccluded}
          onExpand={handleExpand}
          onRetract={handleRetract}
          onWindowEnter={handleWindowEnter}
          onLockOpen={handleLockOpen}
          onDragStateChange={handleDragStateChange}
          onDragDiag={handleDragDiag}
          onWidthChange={handleWidthChange}
          onHeightChange={handleHeightChange}
          onToggleOrientation={handleSwitchOrientation}
          onAnchorOffsetChange={setAnchorOffset}
          onDockEdgeChange={handleDockEdgeChange}
          onResetCenter={handleResetCenter}
        >
          {orientation === "horizontal" ? (
            <SchemeHorizontalBar
              scheme={scheme}
              polarity={effectivePolarity}
              themePreference={themePreference}
              selection={selection}
              catalogOverride={displayCatalog}
              availability={availability}
              syncStatusText={syncStatusText}
              syncing={syncing}
              codexBridgeActive={codexBridgeActive}
              codexBridgeConfigured={codexBridgeConfigured}
              onCodexBridgeToggle={handleToggleCodexBridge}
              antigravityBridgeActive={antigravityBridgeActive}
              antigravityBridgeConfigured={antigravityBridgeConfigured}
              onAntigravityBridgeToggle={handleToggleAntigravityBridge}
              webcodexBridgeStatus={webcodexBridgeStatus}
              webcodexRestarting={webcodexRestarting}
              onWebCodexRestart={handleRestartWebCodexBridge}
              onRefreshCatalog={() => void refreshActiveHarness(selection.harness)}
              onAddWorkspace={() => void handleAddWorkspace()}
              onCreateSession={() => void handleCreateSession({ inlineRename: true })}
              editingSessionId={editingSessionId}
              editingSessionDraft={editingSessionDraft}
              onEditingSessionDraftChange={setEditingSessionDraft}
              onCommitSessionName={handleCommitSessionName}
              onCancelRenameSession={handleCancelRenameSession}
              onStartRenameSession={handleStartRenameSession}
              onDisposeSession={(sid, act) => void handleDisposeSession(sid, act)}
              picks={picks}
              pinned={pinned}
              panelOpen={panelOpen}
              onPanelOpenChange={handlePanelOpenChange}
              searchOpen={searchOpen}
              onSearchOpenChange={handleSearchOpenChange}
              onQuickSearchCite={handleQuickSearchCite}
              onQuickSearchNotify={setSyncStatusText}
              hideBarDuringPick={hideBarDuringPick}
              onToggleHideBarDuringPick={handleToggleHideBarDuringPick}
              allowSelfPick={allowSelfPick}
              onAllowSelfPickChange={handleAllowSelfPickChange}
              liquidGlassLowSpec={liquidGlassLowSpec}
              onLiquidGlassLowSpecChange={setLiquidGlassLowSpec}
              nativePickerOpen={nativePickerOpen}
              dockEdge={edge}
              onDockEdgeChange={handleDockEdgeChange}
              onResetCenter={handleResetCenter}
              defaultPanelOpen={false}
              panelDirection={panelDirection}
              panelAlign={panelAlign}
              unreadCount={unreadCount}
              latestAssistantText={latestAssistantText}
              onMarkRead={() => setUnreadCount(0)}
              onSelectionChange={handleSelectionChange}
              onSchemeChange={setScheme}
              onPolarityChange={setThemePreference}
              onThemePreferenceChange={setThemePreference}
              onAddPick={handleAddPick}
              onRemovePick={handleRemovePick}
              onClearPicks={handleClearPicks}
              onReorderPicks={handleReorderPicks}
              onSendInline={(payload) => handleSendMessage(payload.displayText, payload)}
              onTogglePin={handleTogglePin}
              onClearThread={handleClearThread}
              onInteractChange={setInteracting}
            />
          ) : (
            <SchemeVerticalDock
              scheme={scheme}
              polarity={effectivePolarity}
              themePreference={themePreference}
              selection={selection}
              catalogOverride={displayCatalog}
              availability={availability}
              syncStatusText={syncStatusText}
              syncing={syncing}
              codexBridgeActive={codexBridgeActive}
              codexBridgeConfigured={codexBridgeConfigured}
              onCodexBridgeToggle={handleToggleCodexBridge}
              antigravityBridgeActive={antigravityBridgeActive}
              antigravityBridgeConfigured={antigravityBridgeConfigured}
              onAntigravityBridgeToggle={handleToggleAntigravityBridge}
              webcodexBridgeStatus={webcodexBridgeStatus}
              webcodexRestarting={webcodexRestarting}
              onWebCodexRestart={handleRestartWebCodexBridge}
              onRefreshCatalog={() => void refreshActiveHarness(selection.harness)}
              onAddWorkspace={() => void handleAddWorkspace()}
              onCreateSession={() => void handleCreateSession({ inlineRename: true })}
              editingSessionId={editingSessionId}
              editingSessionDraft={editingSessionDraft}
              onEditingSessionDraftChange={setEditingSessionDraft}
              onCommitSessionName={handleCommitSessionName}
              onCancelRenameSession={handleCancelRenameSession}
              onStartRenameSession={handleStartRenameSession}
              onDisposeSession={(sid, act) => void handleDisposeSession(sid, act)}
              picks={picks}
              pinned={pinned}
              panelOpen={panelOpen}
              onPanelOpenChange={handlePanelOpenChange}
              searchOpen={searchOpen}
              onSearchOpenChange={handleSearchOpenChange}
              onQuickSearchCite={handleQuickSearchCite}
              onQuickSearchNotify={setSyncStatusText}
              hideBarDuringPick={hideBarDuringPick}
              onToggleHideBarDuringPick={handleToggleHideBarDuringPick}
              allowSelfPick={allowSelfPick}
              onAllowSelfPickChange={handleAllowSelfPickChange}
              liquidGlassLowSpec={liquidGlassLowSpec}
              onLiquidGlassLowSpecChange={setLiquidGlassLowSpec}
              nativePickerOpen={nativePickerOpen}
              dockSide={verticalDockSide}
              dockEdge={edge}
              onDockEdgeChange={handleDockEdgeChange}
              onResetCenter={handleResetCenter}
              defaultPanelOpen={false}
              onSelectionChange={handleSelectionChange}
              onSchemeChange={setScheme}
              onPolarityChange={setThemePreference}
              onThemePreferenceChange={setThemePreference}
              onAddPick={handleAddPick}
              onRemovePick={handleRemovePick}
              onClearPicks={handleClearPicks}
              onReorderPicks={handleReorderPicks}
              onSendInline={(payload) => handleSendMessage(payload.displayText, payload)}
              onTogglePin={handleTogglePin}
              onClearThread={handleClearThread}
              onDismiss={() => {
                collapseBar("dismiss-button", { unpin: true });
              }}
              onInteractChange={setInteracting}
              verticalHeightPx={computeEffectiveVerticalHeight(
                verticalHeight,
                stageViewport.h,
                taskbarInsets,
                DEFAULT_MOTION_PARAMS.edgeGapPx,
                DEFAULT_MOTION_PARAMS.minVerticalHeightPx,
                DEFAULT_MOTION_PARAMS.maxVerticalHeightPx,
              )}
            />
          )}
        </DockMotionShell>

        {pendingApproval && (
          <div
            role="alertdialog"
            aria-label={pendingApproval.title}
            data-atp-hit="approval"
            style={{
              bottom: (taskbarInsets.bottom ?? 0) + 16,
              right: (taskbarInsets.right ?? 0) + 16,
            }}
            className={`fixed z-[90] w-[360px] max-w-[calc(100vw-32px)] rounded-xl border p-3 shadow-2xl backdrop-blur-md ${
              effectivePolarity === "light"
                ? "border-black/15 bg-white/95 text-slate-900"
                : "border-white/15 bg-slate-900/95 text-slate-100"
            }`}
          >
            <div className="flex items-start justify-between gap-2">
              <div className="min-w-0">
                <div className="text-[11px] font-medium uppercase tracking-wide text-amber-500">
                  {pendingApproval.harness} · 需要审批
                </div>
                <div className="truncate text-[13px] font-semibold">
                  {pendingApproval.title}
                </div>
              </div>
            </div>
            {(pendingApproval.command || pendingApproval.cwd) && (
              <div
                className={`mt-2 max-h-24 overflow-auto rounded-lg px-2 py-1.5 font-mono text-[11px] leading-snug ${
                  effectivePolarity === "light"
                    ? "bg-slate-100 text-slate-800"
                    : "bg-black/40 text-slate-200"
                }`}
              >
                {pendingApproval.command && (
                  <div className="break-all whitespace-pre-wrap">
                    {pendingApproval.command}
                  </div>
                )}
                {pendingApproval.cwd && (
                  <div className="mt-0.5 truncate text-[10px] opacity-70">
                    目录：{pendingApproval.cwd}
                  </div>
                )}
              </div>
            )}
            {pendingApproval.reason && (
              <div className="mt-1.5 line-clamp-2 text-[11px] opacity-80">
                {pendingApproval.reason}
              </div>
            )}
            <div className="mt-2.5 flex items-center justify-end gap-1.5">
              <button
                type="button"
                disabled={approvalBusy}
                onClick={() => void handleApprovalDecision("decline")}
                className={`rounded-md px-2.5 py-1 text-[11px] font-medium transition-colors disabled:opacity-50 ${
                  effectivePolarity === "light"
                    ? "bg-slate-200 text-slate-800 hover:bg-slate-300"
                    : "bg-white/10 text-slate-200 hover:bg-white/20"
                }`}
              >
                拒绝
              </button>
              <button
                type="button"
                disabled={approvalBusy}
                onClick={() => void handleApprovalDecision("acceptForSession")}
                className="rounded-md bg-sky-600/90 px-2.5 py-1 text-[11px] font-medium text-white transition-colors hover:bg-sky-500 disabled:opacity-50"
              >
                始终允许
              </button>
              <button
                type="button"
                disabled={approvalBusy}
                onClick={() => void handleApprovalDecision("accept")}
                className="rounded-md bg-emerald-600 px-2.5 py-1 text-[11px] font-medium text-white transition-colors hover:bg-emerald-500 disabled:opacity-50"
              >
                允许一次
              </button>
            </div>
          </div>
        )}

        {workspaceModalOpen && (
          <div
            data-atp-modal="env"
            onMouseDown={(e) => {
              if (e.target === e.currentTarget) setWorkspaceModalOpen(false);
            }}
            className="fixed inset-0 z-50 flex items-center justify-center bg-black/30 p-4 backdrop-blur-[2px]"
          >
            <div
              role="dialog"
              aria-modal="true"
              aria-labelledby="atp-add-ws-title"
              data-atp-hit="popup"
              data-atp-modal="env"
              className={`w-full max-w-md rounded-2xl border p-4 shadow-2xl ${
                effectivePolarity === "light"
                  ? "border-slate-200 bg-white text-slate-900"
                  : "border-white/14 bg-[#141821] text-slate-100"
              }`}
            >
              <h3 id="atp-add-ws-title" className="text-sm font-semibold">
                添加工作区路径
              </h3>
              <label
                htmlFor="atp-ws-path-input"
                className="mt-1.5 block text-xs opacity-75"
              >
                {workspaceModalHint}
              </label>
              <input
                id="atp-ws-path-input"
                type="text"
                autoFocus
                value={workspacePathInput}
                onChange={(e) => setWorkspacePathInput(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    e.preventDefault();
                    void commitWorkspacePath(workspacePathInput);
                  } else if (e.key === "Escape") {
                    e.preventDefault();
                    setWorkspaceModalOpen(false);
                  }
                }}
                placeholder="例如 D:/Projects/my-app 或 /workspace/app"
                className={`mt-2.5 w-full rounded-xl border px-3 py-2 text-xs outline-none transition-colors select-text ${
                  effectivePolarity === "light"
                    ? "border-slate-300 bg-slate-50 text-slate-900 focus:border-blue-500 focus:bg-white"
                    : "border-white/16 bg-black/30 text-white focus:border-blue-400"
                }`}
              />
              <div className="mt-3.5 flex items-center justify-end gap-2">
                <button
                  type="button"
                  onClick={() => setWorkspaceModalOpen(false)}
                  className={`rounded-lg px-3 py-1.5 text-xs font-medium transition-colors ${
                    effectivePolarity === "light"
                      ? "text-slate-600 hover:bg-slate-100"
                      : "text-slate-300 hover:bg-white/10"
                  }`}
                >
                  取消
                </button>
                <button
                  type="button"
                  disabled={!workspacePathInput.trim()}
                  onClick={() => void commitWorkspacePath(workspacePathInput)}
                  className="rounded-lg bg-blue-600 px-3.5 py-1.5 text-xs font-semibold text-white transition-opacity hover:bg-blue-500 disabled:cursor-not-allowed disabled:opacity-45"
                >
                  确认添加
                </button>
              </div>
            </div>
          </div>
        )}
      </div>
    </HarnessRuntime>
    </QuickContext.Provider>
  );
}

export default DesktopBarApp;
