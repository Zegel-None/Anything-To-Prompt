import {
  HARNESS_MATRIX,
  type CompanyHarnessId,
  type EffortOption,
  type HarnessMatrixDef,
  type ModelDef,
  type PermissionDef,
  type WorkspaceDef,
} from "./commandMatrix";
import type { ChatTurn } from "./harnesses";

interface TauriCoreApi {
  invoke: <T = unknown>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
}

interface TauriEventPayload<T = unknown> {
  payload: T;
}

interface TauriEventApi {
  listen: <T = unknown>(
    event: string,
    handler: (ev: TauriEventPayload<T>) => void,
  ) => Promise<() => void>;
}

interface TauriGlobal {
  core?: TauriCoreApi;
  event?: TauriEventApi;
}

export interface BarLifecycleMessage {
  seq?: number;
  action: string;
  payload?: unknown;
}

export interface HarnessSyncPushPayload {
  harness: string;
  workspaceId: string;
  workspacePath: string;
  workspaceLabel: string;
  sessionId: string;
  title: string;
  titleAuthoritative?: boolean;
  messages: {
    id: string;
    role: string;
    text: string;
    streaming: boolean;
  }[];
  running: boolean;
  source: string;
  updatedAtMs: number;
}

export interface DockStatePushPayload {
  edge: string;
  collapsed: boolean;
  vertical: boolean;
  unread: boolean;
}

declare global {
  interface Window {
    __TAURI__?: TauriGlobal;
    __DSB_HARNESS_EVENT__?: (evt: HarnessStreamEventPayload) => void;
    __DSB_HARNESS_SYNC__?: (payload: HarnessSyncPushPayload) => void;
    __DSB_DOCK_STATE__?: (state: DockStatePushPayload) => void;
    __ATP_LIFECYCLE__?: (msg: BarLifecycleMessage) => void;
    __ATP_PENDING_LIFECYCLE__?: BarLifecycleMessage[];
    __ATP_BACKDROP_PING__?: (seq: number) => void;
  }
}

export interface HitRectDip {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface MonitorMetricsDip {
  widthDip: number;
  heightDip: number;
  taskbarHeightDip: number;
  taskbarTopDip?: number;
  taskbarLeftDip?: number;
  taskbarRightDip?: number;
  scaleFactor: number;
}

export interface HarnessStreamEventPayload {
  turnId: string;
  harness: string;
  kind:
    | "session"
    | "delta"
    | "replace"
    | "tool"
    | "approval_request"
    | "approval_resolved"
    | "completed"
    | "error";
  sessionId?: string | null;
  text?: string | null;
  toolName?: string | null;
  error?: string | null;
}

export interface HarnessApprovalRequestPayload {
  approvalId: string;
  harness: string;
  method: string;
  title: string;
  command?: string | null;
  cwd?: string | null;
  reason?: string | null;
  diff?: string | null;
}

export function parseApprovalRequestPayload(
  raw?: string | null,
): HarnessApprovalRequestPayload | null {
  if (!raw) return null;
  try {
    const parsed = JSON.parse(raw) as Record<string, unknown>;
    if (
      typeof parsed.approvalId !== "string" ||
      !parsed.approvalId ||
      typeof parsed.harness !== "string" ||
      typeof parsed.title !== "string"
    ) {
      return null;
    }
    return {
      approvalId: parsed.approvalId,
      harness: parsed.harness,
      method: typeof parsed.method === "string" ? parsed.method : "requestApproval",
      title: parsed.title,
      command: typeof parsed.command === "string" ? parsed.command : null,
      cwd: typeof parsed.cwd === "string" ? parsed.cwd : null,
      reason: typeof parsed.reason === "string" ? parsed.reason : null,
      diff: typeof parsed.diff === "string" ? parsed.diff : null,
    };
  } catch {
    return null;
  }
}

export interface PickCapturedPayload {
  id?: string;
  title: string;
  summary?: string;
  category?: string;
  categoryLabel?: string;
  appName?: string;
  kind?: "button" | "region" | "table";
  resolution?: string;
  imagePaths?: string[];
  promptText: string;
}

interface ExternalConversationDto {
  id: string;
  title: string;
  updatedAt: number;
  source: string;
  cwd: string;
  empty?: boolean;
}

interface ExternalWorkspaceGroupDto {
  workspaceId: string;
  label: string;
  path: string;
  convs: ExternalConversationDto[];
}

interface ExternalHarnessCatalogDto {
  harness: string;
  available: boolean;
  exePath?: string | null;
  groups: ExternalWorkspaceGroupDto[];
  error?: string | null;
}

interface HarnessOptionItemDto {
  id: string;
  label: string;
  desc: string;
}

export interface HarnessModelMetaDto {
  providerId?: string | null;
  providerName?: string | null;
  efforts?: string[];
  defaultEffort?: string | null;
  badge?: string | null;
}

interface HarnessComposerOptionsDto {
  harness: string;
  models: HarnessOptionItemDto[];
  efforts: HarnessOptionItemDto[];
  modes: HarnessOptionItemDto[];
  defaultModel: string;
  defaultEffort: string;
  defaultMode: string;
  modelMeta?: Record<string, HarnessModelMetaDto>;
  connected?: boolean;
  sourceNote?: string;
}

export interface HarnessAvailabilityDto {
  id: string;
  label: string;
  subtitle: string;
  available: boolean;
  running: boolean;
  exePath?: string | null;
  syncNote: string;
  modelLabel: string;
  effortLabel: string;
  accessLabel: string;
}

export interface HarnessSessionStateDto {
  harness: string;
  sessionId: string;
  model?: string | null;
  effort?: string | null;
  mode?: string | null;
  fastSpeed?: boolean | null;
  planMode?: boolean | null;
  running?: boolean;
  readOnlyInDesktop?: boolean;
  sourceNote?: string;
}

interface ExternalChatMessageDto {
  id: string;
  role: string;
  text: string;
  streaming: boolean;
}

export function isTauriRuntime(): boolean {
  return (
    typeof window !== "undefined" &&
    typeof window.__TAURI__?.core?.invoke === "function"
  );
}

export function isDesktopStageMode(): boolean {
  if (isTauriRuntime()) return true;
  if (typeof window === "undefined") return false;
  return new URLSearchParams(window.location.search).get("mode") === "desktop";
}

export function toBackendHarness(id: CompanyHarnessId): string {
  switch (id) {
    case "deepseek":
      return "dsh";
    case "claude":
      return "claude_code";
    case "codex":
      return "codex";
    case "antigravity":
      return "antigravity";
  }
}

export function fromBackendHarness(raw: string): CompanyHarnessId {
  const norm = (raw || "").trim().toLowerCase();
  if (norm === "antigravity" || norm === "agy") return "antigravity";
  if (norm === "codex") return "codex";
  if (norm === "claude_code" || norm === "claude-code" || norm === "claude")
    return "claude";
  return "deepseek";
}

function getTauriInvoke(): TauriCoreApi["invoke"] | null {
  if (typeof window === "undefined") return null;
  const fn = window.__TAURI__?.core?.invoke;
  return typeof fn === "function" ? fn : null;
}

async function invokeTauri<T>(
  cmd: string,
  args?: Record<string, unknown>,
): Promise<T | null> {
  const fn = getTauriInvoke();
  if (!fn) return null;
  try {
    return await fn<T>(cmd, args);
  } catch (err) {
    console.warn(`[ATP] invoke(${cmd}) failed:`, err);
    return null;
  }
}

export async function listenTauriEvent<T>(
  event: string,
  handler: (payload: T) => void,
): Promise<() => void> {
  let cancelled = false;
  let realUnsub: (() => void) | null = null;

  const trySubscribe = async (attempt: number): Promise<void> => {
    if (cancelled) return;
    const fn = window.__TAURI__?.event?.listen;
    if (typeof fn !== "function") {
      if (attempt < 25) {
        window.setTimeout(() => void trySubscribe(attempt + 1), 60);
      }
      return;
    }
    try {
      const unsub = await fn<T>(event, (ev) => {
        if (!cancelled) handler(ev.payload);
      });
      if (cancelled) {
        unsub();
      } else {
        realUnsub = unsub;
      }
    } catch (err) {
      console.warn(`[ATP] listen(${event}) failed:`, err);
    }
  };

  await trySubscribe(0);
  return () => {
    cancelled = true;
    realUnsub?.();
  };
}

function formatRelativeTime(ts: number): string {
  if (!ts || !Number.isFinite(ts)) return "刚刚";
  const ms = ts > 1_000_000_000_000 ? ts : ts * 1000;
  const diffMin = Math.max(0, Math.floor((Date.now() - ms) / 60000));
  if (diffMin < 1) return "刚刚";
  if (diffMin < 60) return `${diffMin}m`;
  const diffHr = Math.floor(diffMin / 60);
  if (diffHr < 24) return `${diffHr}h`;
  return `${Math.floor(diffHr / 24)}d`;
}

export async function getActiveHarness(): Promise<CompanyHarnessId | null> {
  const raw = await invokeTauri<string>("harness_get_active");
  return raw ? fromBackendHarness(raw) : null;
}

export async function setActiveHarness(id: CompanyHarnessId): Promise<void> {
  await invokeTauri("harness_set_active", { harness: toBackendHarness(id) });
}

export async function loadHarnessLiveMatrix(
  id: CompanyHarnessId,
): Promise<{
  def: HarnessMatrixDef;
  workspacePaths: Record<string, string>;
  defaultModel?: string;
  defaultEffort?: string;
}> {
  const base = HARNESS_MATRIX[id];
  const backendId = toBackendHarness(id);
  const workspacePaths: Record<string, string> = {};

  if (!isTauriRuntime()) {
    return { def: base, workspacePaths };
  }

  const [catalog, options] = await Promise.all([
    invokeTauri<ExternalHarnessCatalogDto>("harness_load_catalog", {
      harness: backendId,
    }),
    invokeTauri<HarnessComposerOptionsDto>("harness_list_options", {
      harness: backendId,
    }),
  ]);

  // STRICT ZERO MOCK FALLBACK in real Tauri runtime:
  // Never substitute HARNESS_MATRIX demo workspaces / models / permissions when backend returns empty.
  const workspaces: WorkspaceDef[] =
    catalog && Array.isArray(catalog.groups)
      ? catalog.groups.map((g, idx) => {
          const wsId = g.workspaceId || g.path || `ws-${idx}`;
          if (g.path) workspacePaths[wsId] = g.path;
          const sessions = (g.convs ?? []).slice(0, 40).map((c) => {
            if (c.cwd && !workspacePaths[wsId]) workspacePaths[wsId] = c.cwd;
            return {
              id: c.id,
              label: c.title || "未命名对话",
              time: formatRelativeTime(c.updatedAt),
              empty: Boolean(c.empty),
            };
          });
          return {
            id: wsId,
            label: g.label || g.path || "默认工作区",
            sessions,
          };
        })
      : [];

  const allEfforts: EffortOption[] =
    options && Array.isArray(options.efforts)
      ? options.efforts.map((e) => ({
          id: e.id,
          label: e.label,
          note: e.desc || e.label,
        }))
      : [];
  const effortById = new Map(allEfforts.map((e) => [e.id.toLowerCase(), e]));
  const metaMap = options?.modelMeta ?? {};

  const models: ModelDef[] =
    options && Array.isArray(options.models)
      ? options.models.map((m) => {
          const meta = metaMap[m.id];
          let modelEfforts: EffortOption[] = allEfforts;
          if (Array.isArray(meta?.efforts)) {
            modelEfforts = meta.efforts.map((eid) => {
              const found = effortById.get(eid.toLowerCase());
              return (
                found ?? {
                  id: eid,
                  label: eid.charAt(0).toUpperCase() + eid.slice(1),
                  note: eid,
                }
              );
            });
          }
          const defEffort =
            modelEfforts.length === 0
              ? ""
              : meta?.defaultEffort ||
                options.defaultEffort ||
                modelEfforts[0]?.id ||
                "";
          return {
            id: m.id,
            label: m.label,
            note: m.desc || m.label,
            efforts: modelEfforts,
            defaultEffort: defEffort,
            providerId: meta?.providerId ?? undefined,
            providerName: meta?.providerName ?? undefined,
            badge: meta?.badge ?? undefined,
          };
        })
      : [];

  const permissions: PermissionDef[] =
    options && Array.isArray(options.modes)
      ? options.modes.map((p) => {
          const low = `${p.id} ${p.label}`.toLowerCase();
          return {
            id: p.id,
            label: p.label,
            note: p.desc || p.label,
            elevated:
              low.includes("full") ||
              low.includes("turbo") ||
              low.includes("bypass") ||
              low.includes("danger") ||
              low.includes("完全"),
          };
        })
      : [];

  const defaultPermission = options?.defaultMode || permissions[0]?.id || "";
  const connected = Boolean(catalog?.available || options?.connected);
  const statusError = catalog?.error || undefined;
  const sourceNote = options?.sourceNote || undefined;

  return {
    def: {
      ...base,
      workspaces,
      models,
      permissions,
      defaultPermission,
      connected,
      statusError,
      sourceNote,
    },
    workspacePaths,
    defaultModel: options?.defaultModel || undefined,
    defaultEffort: options?.defaultEffort || undefined,
  };
}

export async function loadHarnessAvailability(): Promise<
  Partial<Record<CompanyHarnessId, HarnessAvailabilityDto>>
> {
  const rows = await invokeTauri<HarnessAvailabilityDto[]>(
    "harness_list_available",
  );
  const out: Partial<Record<CompanyHarnessId, HarnessAvailabilityDto>> = {};
  if (!rows) return out;
  for (const row of rows) {
    if (
      row.id === "dsh" ||
      row.id === "antigravity" ||
      row.id === "codex" ||
      row.id === "claude_code"
    ) {
      out[fromBackendHarness(row.id)] = row;
    }
  }
  return out;
}

export async function loadHarnessSessionState(
  id: CompanyHarnessId,
  sessionId: string,
): Promise<HarnessSessionStateDto | null> {
  if (!isTauriRuntime()) return null;
  return invokeTauri<HarnessSessionStateDto>("harness_session_state", {
    harness: toBackendHarness(id),
    sessionId: sessionId === "__new__" ? "" : sessionId,
  });
}

export async function queryHarnessSessionRunning(
  id: CompanyHarnessId,
  sessionId: string,
): Promise<boolean | null> {
  if (!isTauriRuntime()) return null;
  const sid = sessionId.trim();
  if (!sid || sid === "__new__") return false;
  return invokeTauri<boolean>("harness_session_running", {
    harness: toBackendHarness(id),
    sessionId: sid,
  });
}

export async function syncHarnessPrefs(
  id: CompanyHarnessId,
  params: {
    sessionId?: string;
    model?: string;
    effort?: string;
    mode?: string;
  },
): Promise<{ ok: boolean; state?: HarnessSessionStateDto; error?: string }> {
  const fn = getTauriInvoke();
  if (!fn) return { ok: false, error: "not-tauri" };
  try {
    const state = await fn<HarnessSessionStateDto>("harness_sync_prefs", {
      harness: toBackendHarness(id),
      sessionId:
        params.sessionId && params.sessionId !== "__new__"
          ? params.sessionId
          : null,
      model: params.model || null,
      effort: params.effort || null,
      mode: params.mode || null,
      fastSpeed: null,
      planMode: null,
    });
    return { ok: true, state };
  } catch (err) {
    return { ok: false, error: String(err) };
  }
}

export async function pickWorkspaceFolder(): Promise<string | null> {
  return invokeTauri<string | null>("app_pick_folder");
}

export async function registerHarnessWorkspace(
  id: CompanyHarnessId,
  path: string,
): Promise<{ ok: boolean; error?: string }> {
  const fn = getTauriInvoke();
  if (!fn) return { ok: false, error: "not-tauri" };
  try {
    await fn("harness_register_workspace", {
      harness: toBackendHarness(id),
      path,
    });
    return { ok: true };
  } catch (err) {
    return { ok: false, error: String(err) };
  }
}

export async function createHarnessSession(
  id: CompanyHarnessId,
  cwd?: string,
  opts?: { workspaceId?: string; model?: string; effort?: string; title?: string },
): Promise<{ ok: boolean; sessionId?: string; error?: string }> {
  const fn = getTauriInvoke();
  if (!fn) return { ok: false, error: "not-tauri" };
  try {
    const sessionId = await fn<string>("harness_create_session", {
      harness: toBackendHarness(id),
      cwd: cwd || null,
      workspaceId: opts?.workspaceId || null,
      model: opts?.model || null,
      effort: opts?.effort || null,
      title: opts?.title?.trim() || null,
    });
    return { ok: true, sessionId };
  } catch (err) {
    return { ok: false, error: String(err) };
  }
}

export async function disposeHarnessSession(
  id: CompanyHarnessId,
  sessionId: string,
  action: "archive" | "delete",
): Promise<{ ok: boolean; error?: string }> {
  const fn = getTauriInvoke();
  if (!fn) return { ok: false, error: "not-tauri" };
  try {
    await fn("harness_dispose_session", {
      harness: toBackendHarness(id),
      sessionId,
      action,
    });
    return { ok: true };
  } catch (err) {
    return { ok: false, error: String(err) };
  }
}

export async function loadHarnessMessages(
  id: CompanyHarnessId,
  sessionId: string,
): Promise<ChatTurn[] | null> {
  if (!isTauriRuntime() || !sessionId || sessionId === "__new__") return null;
  const rows = await invokeTauri<ExternalChatMessageDto[]>(
    "harness_load_messages",
    {
      harness: toBackendHarness(id),
      sessionId,
    },
  );
  if (!rows) return null;
  return rows.map((r, i) => ({
    id: r.id || `ext-${i}`,
    role: r.role === "user" ? "user" : "assistant",
    text: r.text || "",
  }));
}

export interface TurnContextPickInput {
  seq: number;
  badge: string;
  title: string;
  displayName: string;
  kind: string;
  promptText: string;
  imagePaths: string[];
}

export interface TurnContextRouterOutput {
  turnDir: string;
  routerPath: string;
  pickCount: number;
}

export async function buildTurnContextRouter(
  turnId: string,
  picks: TurnContextPickInput[],
): Promise<TurnContextRouterOutput | null> {
  const fn = getTauriInvoke();
  if (!fn || picks.length === 0) {
    return null;
  }
  try {
    return await fn<TurnContextRouterOutput>("build_turn_context_router", {
      turnId,
      picks,
    });
  } catch {
    return null;
  }
}

export async function sendHarnessPrompt(params: {
  harness: CompanyHarnessId;
  turnId: string;
  cwd?: string;
  projectId?: string;
  sessionId?: string;
  sessionTitle?: string;
  model?: string;
  effort?: string;
  permissionMode?: string;
  prompt: string;
  attachments: { kind: string; path: string; name: string }[];
}): Promise<{ ok: boolean; error?: string }> {
  const fn = getTauriInvoke();
  if (!fn) {
    return { ok: false, error: "not-tauri" };
  }
  try {
    await fn("harness_send_message", {
      payload: {
        harness: toBackendHarness(params.harness),
        turnId: params.turnId,
        cwd: params.cwd || null,
        projectId: params.projectId || null,
        sessionId:
          params.sessionId && params.sessionId !== "__new__"
            ? params.sessionId
            : null,
        sessionTitle: params.sessionTitle?.trim() || null,
        permissionMode: params.permissionMode || null,
        model: params.model || null,
        effort: params.effort || null,
        sandboxMode: params.permissionMode || null,
        executionMode: params.permissionMode || null,
        attachments: params.attachments,
        prompt: params.prompt,
      },
    });
    return { ok: true };
  } catch (err) {
    return { ok: false, error: String(err) };
  }
}

export async function cancelHarnessTurn(turnId: string): Promise<void> {
  await invokeTauri("harness_cancel_turn", { turnId });
}

export async function respondHarnessApproval(
  approvalId: string,
  decision: "accept" | "acceptForSession" | "decline" | "cancel",
): Promise<boolean> {
  return Boolean(
    await invokeTauri<boolean>("harness_respond_approval", {
      approvalId,
      decision,
    }),
  );
}

export async function setBarHitRects(rects: HitRectDip[]): Promise<void> {
  await invokeTauri("bar_set_hit_rects", { rects });
}

export async function focusBarWindow(): Promise<void> {
  await invokeTauri("bar_focus_window");
}

export async function setBarVisibilityState(
  visible: boolean,
  pinned: boolean,
  seq?: number,
  reason?: string,
): Promise<void> {
  await invokeTauri("bar_set_visibility_state", {
    visible,
    pinned,
    seq: typeof seq === "number" ? seq : null,
    reason: reason ?? null,
  });
}

export async function reportBarDiagnostic(
  kind: "drag-diag" | "vis-diag" | "diag" | "capsules_cleared" | "submitted",
  detail: string,
): Promise<void> {
  await invokeTauri("bar_report", {
    payload: {
      kind,
      width: 0,
      targetHeight: 0,
      shapes: [],
      expanded: false,
      popupOpen: false,
      modal: false,
      composerFocused: false,
      capsuleCount: 0,
      afterInsert: false,
      swEntityKeys: null,
      detail,
    },
  });
}

export interface PickOverlaySyncPayload {
  removedPickId?: string | null;
  activePickIds?: string[];
  clearAll?: boolean;
}

export async function reportCapsulesCount(
  capsuleCount: number,
  afterInsert = false,
  sync?: PickOverlaySyncPayload,
): Promise<void> {
  const hasRemovedId =
    typeof sync?.removedPickId === "string" && sync.removedPickId.trim().length > 0;
  const kind =
    sync?.clearAll || (capsuleCount === 0 && !afterInsert && !hasRemovedId)
      ? "capsules_cleared"
      : "capsules";
  await invokeTauri("bar_report", {
    payload: {
      kind,
      width: 0,
      targetHeight: 0,
      shapes: [],
      expanded: true,
      popupOpen: false,
      modal: false,
      composerFocused: false,
      capsuleCount,
      afterInsert,
      swEntityKeys: null,
      activePickIds: sync?.activePickIds ?? null,
      removedPickId: sync?.removedPickId ?? null,
      clearAllPicks: Boolean(sync?.clearAll),
      detail: `capsules=${capsuleCount}`,
    },
  });
}

export interface AppSettingsSnapshotDto {
  version: string;
  config: {
    hideBarDuringPick?: boolean;
    allowSelfPick?: boolean;
    verticalHeight?: number;
  };
}

export interface DesktopBackdropDto {
  dataUrl: string;
  stageWidthDip: number;
  stageHeightDip: number;
}

export async function getAppSettings(): Promise<AppSettingsSnapshotDto | null> {
  return invokeTauri<AppSettingsSnapshotDto>("app_get_settings");
}

export async function updateAppSettings(patch: {
  hideBarDuringPick?: boolean;
  allowSelfPick?: boolean;
  verticalHeight?: number;
}): Promise<AppSettingsSnapshotDto | null> {
  return invokeTauri<AppSettingsSnapshotDto>("app_update_settings", {
    patch,
  });
}

export interface CodexBridgeStatusDto {
  configured: boolean;
  active: boolean;
  bridgeExe?: string | null;
  conflictPath?: string | null;
}

export async function getCodexBridgeStatus(): Promise<CodexBridgeStatusDto | null> {
  const raw = await invokeTauri<string>("app_settings_action", {
    action: "codex_bridge_status",
  });
  if (!raw) return null;
  try {
    return JSON.parse(raw) as CodexBridgeStatusDto;
  } catch {
    return null;
  }
}

export async function setCodexBridgeEnabled(
  enabled: boolean,
): Promise<{ ok: boolean; status: CodexBridgeStatusDto | null; error?: string }> {
  try {
    const raw = await invokeTauri<string>("app_settings_action", {
      action: enabled ? "codex_bridge_enable" : "codex_bridge_disable",
    });
    const status = raw ? (JSON.parse(raw) as CodexBridgeStatusDto) : null;
    return { ok: Boolean(status), status };
  } catch (err) {
    return {
      ok: false,
      status: null,
      error: err instanceof Error ? err.message : String(err),
    };
  }
}

export interface AntigravityBridgeStatusDto {
  configured: boolean;
  active: boolean;
  projectIdValid?: boolean;
}

export async function getAntigravityBridgeStatus(): Promise<AntigravityBridgeStatusDto | null> {
  const raw = await invokeTauri<string>("app_settings_action", {
    action: "antigravity_bridge_status",
  });
  if (!raw) return null;
  try {
    return JSON.parse(raw) as AntigravityBridgeStatusDto;
  } catch {
    return null;
  }
}

export async function setAntigravityBridgeEnabled(
  enabled: boolean,
): Promise<{ ok: boolean; status: AntigravityBridgeStatusDto | null; error?: string }> {
  try {
    const raw = await invokeTauri<string>("app_settings_action", {
      action: enabled ? "antigravity_bridge_enable" : "antigravity_bridge_disable",
    });
    const status = raw ? (JSON.parse(raw) as AntigravityBridgeStatusDto) : null;
    return { ok: Boolean(status), status };
  } catch (err) {
    return {
      ok: false,
      status: null,
      error: err instanceof Error ? err.message : String(err),
    };
  }
}

export async function getMonitorMetrics(): Promise<MonitorMetricsDip | null> {
  return invokeTauri<MonitorMetricsDip>("bar_get_monitor_metrics");
}

export async function captureDesktopBackdrop(): Promise<DesktopBackdropDto | null> {
  return invokeTauri<DesktopBackdropDto>("bar_capture_desktop_backdrop");
}

export async function setBackdropStreamActive(active: boolean): Promise<void> {
  await invokeTauri<DesktopBackdropDto | null>("bar_capture_desktop_backdrop", {
    active,
  });
}

export type SearchEntryKind = "app" | "dir" | "file";
export type QuickSearchFilterKind = "all" | SearchEntryKind;

export interface SearchHitDto {
  kind: SearchEntryKind;
  name: string;
  path: string;
  parentDisplay: string;
  ext: string;
  score: number;
}

export interface QuickSearchPageDto {
  items: SearchHitDto[];
  total: number;
  offset: number;
  limit: number;
  hasMore: boolean;
  engineMode: string;
  indexing: boolean;
}

export interface SearchIndexStatusDto {
  ready: boolean;
  indexing: boolean;
  entryCount: number;
  lastBuildMs: number;
  engineMode: string;
  drives: string[];
}

export interface QuickSearchCapsuleDto {
  summaryLabel: string;
  summaryTitle: string;
  summaryDetail: string;
  summaryBody: string;
  text: string;
}

export async function quickSearchQuery(
  query: string,
  opts?: {
    offset?: number;
    limit?: number;
    kind?: QuickSearchFilterKind | null;
  },
): Promise<QuickSearchPageDto | null> {
  const kindParam = opts?.kind && opts.kind !== "all" ? opts.kind : null;
  return invokeTauri<QuickSearchPageDto>("quick_search_query", {
    query,
    offset: typeof opts?.offset === "number" ? opts.offset : 0,
    limit: typeof opts?.limit === "number" ? opts.limit : 20,
    kind: kindParam,
  });
}

export async function quickSearchStatus(): Promise<SearchIndexStatusDto | null> {
  return invokeTauri<SearchIndexStatusDto>("quick_search_status");
}

export async function quickSearchBuildCapsule(
  path: string,
  name: string,
  kind: SearchEntryKind,
): Promise<QuickSearchCapsuleDto | null> {
  return invokeTauri<QuickSearchCapsuleDto>("quick_search_build_capsule", {
    path,
    name,
    kind,
  });
}

export async function quickSearchOpenPath(
  path: string,
  reveal?: boolean,
): Promise<{ ok: boolean; error?: string }> {
  const fn = getTauriInvoke();
  if (!fn) return { ok: false, error: "not-tauri" };
  try {
    await fn("quick_search_open_path", {
      path,
      reveal: Boolean(reveal),
    });
    return { ok: true };
  } catch (err) {
    return { ok: false, error: String(err) };
  }
}

export async function quickSearchRefresh(): Promise<void> {
  await invokeTauri("quick_search_refresh");
}
