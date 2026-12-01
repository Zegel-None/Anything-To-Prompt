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

declare global {
  interface Window {
    __TAURI__?: TauriGlobal;
    __DSB_HARNESS_EVENT__?: (evt: HarnessStreamEventPayload) => void;
    __DSB_DOCK_STATE__?: (edge: string, collapsed: boolean, vertical: boolean, unread: boolean) => void;
    __ATP_LIFECYCLE__?: (msg: BarLifecycleMessage) => void;
    __ATP_PENDING_LIFECYCLE__?: BarLifecycleMessage[];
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
    | "completed"
    | "error";
  sessionId?: string | null;
  text?: string | null;
  toolName?: string | null;
  error?: string | null;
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
  readOnlyInDesktop?: boolean;
  sourceNote?: string;
}

export type HarnessTransportMode =
  | "auto"
  | "local"
  | "docker"
  | "wsl"
  | "ssh"
  | "remote_http";

export interface HarnessConnectionProfileDto {
  mode: HarnessTransportMode | string;
  configDir?: string | null;
  binaryPath?: string | null;
  dockerContainer?: string | null;
  containerWorkdir?: string | null;
  hostMountPrefix?: string | null;
  wslDistro?: string | null;
  sshHost?: string | null;
  sshPort?: number | null;
  sshKeyPath?: string | null;
  endpointUrl?: string | null;
  authToken?: string | null;
}

export interface DetectedDockerContainerDto {
  id: string;
  name: string;
  image: string;
  status: string;
}

export interface DetectedRuntimeEnvironmentsDto {
  dockerAvailable: boolean;
  dockerContainers: DetectedDockerContainerDto[];
  wslAvailable: boolean;
  wslDistros: string[];
  sshAvailable: boolean;
  sshHosts: string[];
  detectedEnvVars: Record<string, string>;
  resolvedDirs: Record<string, string>;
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

async function invokeTauri<T>(
  cmd: string,
  args?: Record<string, unknown>,
): Promise<T | null> {
  const fn = window.__TAURI__?.core?.invoke;
  if (typeof fn !== "function") return null;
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
          if (meta?.efforts && meta.efforts.length > 0) {
            const matched = meta.efforts.map((eid) => {
              const found = effortById.get(eid.toLowerCase());
              return (
                found ?? {
                  id: eid,
                  label: eid.charAt(0).toUpperCase() + eid.slice(1),
                  note: eid,
                }
              );
            });
            if (matched.length > 0) modelEfforts = matched;
          }
          const defEffort =
            meta?.defaultEffort ||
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

export async function syncHarnessPrefs(
  id: CompanyHarnessId,
  params: {
    sessionId?: string;
    model?: string;
    effort?: string;
    mode?: string;
  },
): Promise<{ ok: boolean; state?: HarnessSessionStateDto; error?: string }> {
  const fn = window.__TAURI__?.core?.invoke;
  if (typeof fn !== "function") return { ok: false, error: "not-tauri" };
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
  const fn = window.__TAURI__?.core?.invoke;
  if (typeof fn !== "function") return { ok: false, error: "not-tauri" };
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
): Promise<{ ok: boolean; sessionId?: string; error?: string }> {
  const fn = window.__TAURI__?.core?.invoke;
  if (typeof fn !== "function") return { ok: false, error: "not-tauri" };
  try {
    const sessionId = await fn<string>("harness_create_session", {
      harness: toBackendHarness(id),
      cwd: cwd || null,
    });
    return { ok: true, sessionId };
  } catch (err) {
    return { ok: false, error: String(err) };
  }
}

export async function getHarnessProfiles(): Promise<
  Partial<Record<CompanyHarnessId, HarnessConnectionProfileDto>>
> {
  const raw = await invokeTauri<Record<string, HarnessConnectionProfileDto>>(
    "harness_get_profiles",
  );
  const out: Partial<Record<CompanyHarnessId, HarnessConnectionProfileDto>> =
    {};
  if (!raw) return out;
  for (const [k, v] of Object.entries(raw)) {
    out[fromBackendHarness(k)] = v;
  }
  return out;
}

export async function saveHarnessProfile(
  id: CompanyHarnessId,
  profile: HarnessConnectionProfileDto,
): Promise<{ ok: boolean; error?: string }> {
  const fn = window.__TAURI__?.core?.invoke;
  if (typeof fn !== "function") return { ok: false, error: "not-tauri" };
  try {
    await fn("harness_save_profile", {
      harness: toBackendHarness(id),
      profile,
    });
    return { ok: true };
  } catch (err) {
    return { ok: false, error: String(err) };
  }
}

export async function detectRuntimeEnvironments(): Promise<DetectedRuntimeEnvironmentsDto | null> {
  return invokeTauri<DetectedRuntimeEnvironmentsDto>(
    "harness_detect_environments",
  );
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

export async function sendHarnessPrompt(params: {
  harness: CompanyHarnessId;
  turnId: string;
  cwd?: string;
  projectId?: string;
  sessionId?: string;
  model?: string;
  effort?: string;
  permissionMode?: string;
  prompt: string;
  attachments: { kind: string; path: string; name: string }[];
}): Promise<{ ok: boolean; error?: string }> {
  const fn = window.__TAURI__?.core?.invoke;
  if (typeof fn !== "function") {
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
      target_height: 0,
      shapes: [],
      expanded: false,
      popup_open: false,
      modal: false,
      composer_focused: false,
      capsule_count: 0,
      after_insert: false,
      sw_entity_keys: null,
      detail,
    },
  });
}

export async function reportCapsulesCount(
  capsuleCount: number,
  afterInsert = false,
): Promise<void> {
  await invokeTauri("bar_report", {
    payload: {
      kind: capsuleCount === 0 && !afterInsert ? "capsules_cleared" : "capsules",
      width: 0,
      target_height: 0,
      shapes: [],
      expanded: true,
      popup_open: false,
      modal: false,
      composer_focused: false,
      capsule_count: capsuleCount,
      after_insert: afterInsert,
      sw_entity_keys: null,
      detail: `capsules=${capsuleCount}`,
    },
  });
}

export interface AppSettingsSnapshotDto {
  version: string;
  config: {
    hideBarDuringPick?: boolean;
    verticalHeight?: number;
  };
}

export async function getAppSettings(): Promise<AppSettingsSnapshotDto | null> {
  return invokeTauri<AppSettingsSnapshotDto>("app_get_settings");
}

export async function updateAppSettings(patch: {
  hideBarDuringPick?: boolean;
  verticalHeight?: number;
}): Promise<AppSettingsSnapshotDto | null> {
  return invokeTauri<AppSettingsSnapshotDto>("app_update_settings", {
    patch,
  });
}

export async function getMonitorMetrics(): Promise<MonitorMetricsDip | null> {
  return invokeTauri<MonitorMetricsDip>("bar_get_monitor_metrics");
}
