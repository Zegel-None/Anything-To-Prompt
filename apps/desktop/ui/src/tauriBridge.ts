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

declare global {
  interface Window {
    __TAURI__?: TauriGlobal;
    __DSB_HARNESS_EVENT__?: (evt: HarnessStreamEventPayload) => void;
    __DSB_DOCK_STATE__?: (edge: string, collapsed: boolean, vertical: boolean, unread: boolean) => void;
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
  groups: ExternalWorkspaceGroupDto[];
  error?: string | null;
}

interface HarnessOptionItemDto {
  id: string;
  label: string;
  desc: string;
}

interface HarnessComposerOptionsDto {
  harness: string;
  models: HarnessOptionItemDto[];
  efforts: HarnessOptionItemDto[];
  modes: HarnessOptionItemDto[];
  defaultModel: string;
  defaultEffort: string;
  defaultMode: string;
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
  const fn = window.__TAURI__?.event?.listen;
  if (typeof fn !== "function") {
    return () => {};
  }
  try {
    return await fn<T>(event, (ev) => handler(ev.payload));
  } catch (err) {
    console.warn(`[ATP] listen(${event}) failed:`, err);
    return () => {};
  }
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

  let workspaces: WorkspaceDef[] = base.workspaces;
  if (catalog && Array.isArray(catalog.groups) && catalog.groups.length > 0) {
    const mapped: WorkspaceDef[] = catalog.groups.map((g, idx) => {
      const wsId = g.workspaceId || g.path || `ws-${idx}`;
      if (g.path) workspacePaths[wsId] = g.path;
      const sessions =
        g.convs && g.convs.length > 0
          ? g.convs.slice(0, 30).map((c) => {
              if (c.cwd && !workspacePaths[wsId]) workspacePaths[wsId] = c.cwd;
              return {
                id: c.id,
                label: c.title || "未命名对话",
                time: formatRelativeTime(c.updatedAt),
              };
            })
          : [{ id: "__new__", label: "新建对话", time: "现在" }];
      return {
        id: wsId,
        label: g.label || g.path || "默认工作区",
        sessions,
      };
    });
    if (mapped.length > 0) {
      workspaces = mapped;
    }
  }

  let models: ModelDef[] = base.models;
  let permissions: PermissionDef[] = base.permissions;
  let defaultPermission = base.defaultPermission;

  if (options) {
    const liveEfforts: EffortOption[] =
      options.efforts && options.efforts.length > 0
        ? options.efforts.map((e) => ({
            id: e.id,
            label: e.label,
            note: e.desc || e.label,
          }))
        : base.models[0]?.efforts ?? [
            { id: "medium", label: "Medium", note: "默认思考等级" },
          ];
    const fallbackEffort =
      options.defaultEffort || liveEfforts[0]?.id || "medium";

    if (options.models && options.models.length > 0) {
      models = options.models.map((m) => ({
        id: m.id,
        label: m.label,
        note: m.desc || m.label,
        efforts: liveEfforts,
        defaultEffort: fallbackEffort,
      }));
    }

    if (options.modes && options.modes.length > 0) {
      permissions = options.modes.map((p) => {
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
      });
      defaultPermission = options.defaultMode || permissions[0].id;
    }
  }

  return {
    def: {
      ...base,
      workspaces,
      models,
      permissions,
      defaultPermission,
    },
    workspacePaths,
  };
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

export async function setBarVisibilityState(visible: boolean): Promise<void> {
  await invokeTauri("bar_set_visibility_state", { visible });
}

export async function getMonitorMetrics(): Promise<MonitorMetricsDip | null> {
  return invokeTauri<MonitorMetricsDip>("bar_get_monitor_metrics");
}
