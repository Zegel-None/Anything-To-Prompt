import {
  DEFAULT_COMPONENT_CATALOG,
  DEFAULT_DSH_LOGIN_URL,
  DEFAULT_MOCK_HOST_REPORT,
  type ComponentDescriptor,
  type ComponentId,
  type HarnessRegOutcome,
  type HostEnvironmentReport,
  type InstallPlanRequest,
  type InstallProgressEvent,
  type InstallSummary,
  type StepFailureAction,
} from "./types";

/**
 * Frozen Setup Wizard Tauri IPC command & event names for `m6-bundle` wiring in `src-tauri/src/lib.rs`.
 */
export const WIZARD_TAURI_COMMANDS = {
  DETECT_ENV: "wizard_detect_environment",
  LIST_COMPONENTS: "wizard_list_components",
  PICK_DIRECTORY: "wizard_pick_directory",
  START_INSTALL: "wizard_start_install",
  RESOLVE_STEP_FAILURE: "wizard_resolve_step_failure",
  FINISH_LAUNCH: "wizard_finish_launch",
} as const;

export const WIZARD_TAURI_EVENTS = {
  INSTALL_PROGRESS: "wizard://install-progress",
} as const;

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

export interface WizardTauriGlobal {
  core?: TauriCoreApi;
  event?: TauriEventApi;
}

declare global {
  interface Window {
    __TAURI__?: WizardTauriGlobal;
  }
}

export function isTauriRuntime(): boolean {
  return (
    typeof window !== "undefined" &&
    typeof window.__TAURI__?.core?.invoke === "function"
  );
}

function getTauriInvoke(): TauriCoreApi["invoke"] | null {
  if (typeof window === "undefined") return null;
  const fn = window.__TAURI__?.core?.invoke;
  return typeof fn === "function" ? fn : null;
}

export async function listenInstallProgress(
  handler: (event: InstallProgressEvent) => void,
): Promise<() => void> {
  if (typeof window === "undefined") {
    return () => {};
  }
  const listenFn = window.__TAURI__?.event?.listen;
  if (typeof listenFn !== "function") {
    return () => {};
  }
  const unsub = await listenFn<InstallProgressEvent>(
    WIZARD_TAURI_EVENTS.INSTALL_PROGRESS,
    (ev) => {
      handler(ev.payload);
    },
  );
  return unsub;
}

export async function detectHostEnvironment(): Promise<HostEnvironmentReport> {
  const invoke = getTauriInvoke();
  if (!invoke) {
    return structuredClone(DEFAULT_MOCK_HOST_REPORT);
  }
  return invoke<HostEnvironmentReport>(WIZARD_TAURI_COMMANDS.DETECT_ENV);
}

export async function listComponentCatalog(): Promise<ComponentDescriptor[]> {
  const invoke = getTauriInvoke();
  if (!invoke) {
    return structuredClone(DEFAULT_COMPONENT_CATALOG);
  }
  return invoke<ComponentDescriptor[]>(WIZARD_TAURI_COMMANDS.LIST_COMPONENTS);
}

export async function pickWizardDirectory(
  kind: "installDir" | "offlineBundleDir",
): Promise<string | null> {
  const invoke = getTauriInvoke();
  if (!invoke) {
    return kind === "installDir"
      ? "C:\\Users\\Public\\AppData\\Local\\AnythingToPrompt"
      : "D:\\ATP-Offline-Packages";
  }
  try {
    return await invoke<string | null>(WIZARD_TAURI_COMMANDS.PICK_DIRECTORY, {
      kind,
    });
  } catch {
    return null;
  }
}

// --- Preview Mock Interactive Session Support (only used when !isTauriRuntime()) ---

let pendingMockDecision: ((action: StepFailureAction) => void) | null = null;
const mockProgressSubscribers = new Set<(ev: InstallProgressEvent) => void>();

export function subscribeMockProgress(
  handler: (ev: InstallProgressEvent) => void,
): () => void {
  mockProgressSubscribers.add(handler);
  return () => {
    mockProgressSubscribers.delete(handler);
  };
}

function emitMockProgress(ev: InstallProgressEvent): void {
  for (const sub of mockProgressSubscribers) {
    sub(ev);
  }
}

function delayMs(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

const COMPONENT_STEP_TITLES: Record<ComponentId, { title: string; doneMsg: string }> = {
  atpCore: {
    title: "安装 Anything-to-Prompt 核心悬浮条",
    doneMsg: "已写入主程序并清理旧版 UI 缓存",
  },
  dshDesktop: {
    title: "部署 DeepSeek Harness 桌面工作台",
    doneMsg: "DSH 桌面服务已就绪（本地端口 3080）",
  },
  cuaDriver: {
    title: "安装 cua-driver 桌面视觉操控底座",
    doneMsg: "后台无感窗口操控驱动已配齐",
  },
  officeMcp: {
    title: "配置 Microsoft Office 实时操控插件",
    doneMsg: "Excel / Word / PowerPoint 直连服务已就绪",
  },
  wpsSkills: {
    title: "配置金山 WPS Office 智能操控插件",
    doneMsg: "WPS 文档联动组件已安装完成",
  },
  zegelSw: {
    title: "配置 SOLIDWORKS 三维建模操控插件",
    doneMsg: "SOLIDWORKS COM 实时接口校验通过",
  },
  autoCadMcp: {
    title: "配置 AutoCAD 工程图纸操控插件",
    doneMsg: "AutoCAD 图元操控服务已就绪",
  },
};

async function runPreviewMockInstall(
  plan: InstallPlanRequest,
  opts?: { simulateFailureOnce?: boolean; stepDelayMs?: number },
): Promise<InstallSummary> {
  const stepDelay = opts?.stepDelayMs ?? 120;
  let shouldFailOnce = Boolean(opts?.simulateFailureOnce);

  const plannedSteps: { stepId: string; title: string; doneMsg: string }[] =
    plan.selectedComponents.map((cid) => ({
      stepId: `install-${cid}`,
      title: COMPONENT_STEP_TITLES[cid].title,
      doneMsg: COMPONENT_STEP_TITLES[cid].doneMsg,
    }));

  if (plan.mode === "full" && plan.selectedHarnesses.length > 0) {
    plannedSteps.push({
      stepId: "register-harnesses",
      title: "生成安全备份并写入所选 AI 客户端插件包",
      doneMsg: "已完成配置备份与独立扩展包生成",
    });
  }

  const results: InstallProgressEvent[] = [];
  const warnings: string[] = [];

  for (let i = 0; i < plannedSteps.length; i += 1) {
    const item = plannedSteps[i];
    const runningPct = Math.max(8, Math.round(((i + 0.4) / plannedSteps.length) * 100));

    emitMockProgress({
      stepId: item.stepId,
      title: item.title,
      status: "running",
      percent: runningPct,
      message: "正在校验文件完整性并执行安装…",
      detail: null,
      recoverable: true,
    });
    if (stepDelay > 0) await delayMs(stepDelay);

    const failTargetIdx = plannedSteps.length > 1 ? 1 : 0;
    if (shouldFailOnce && i === failTargetIdx) {
      shouldFailOnce = false;
      const failedEv: InstallProgressEvent = {
        stepId: item.stepId,
        title: item.title,
        status: "failed",
        percent: runningPct,
        message: "下载组件包连接超时，未改动任何现有配置",
        detail: "ETIMEDOUT: mirror connection timed out after 15000ms",
        recoverable: true,
      };
      emitMockProgress(failedEv);

      const decision = await new Promise<StepFailureAction>((resolve) => {
        pendingMockDecision = resolve;
      });
      pendingMockDecision = null;

      if (decision === "rollbackAbort") {
        const rbEv: InstallProgressEvent = {
          stepId: item.stepId,
          title: item.title,
          status: "skipped",
          percent: runningPct,
          message: "已按你的指令中止并回滚先前步骤",
          detail: null,
          recoverable: true,
        };
        emitMockProgress(rbEv);
        results.push(rbEv);
        return {
          ok: false,
          mode: plan.mode,
          installedAtpExe: null,
          dshBundlePath: null,
          dshLoginUrl: DEFAULT_DSH_LOGIN_URL,
          stepResults: results,
          harnessOutcomes: [],
          rolledBack: true,
          warnings: ["已执行安全事务回滚，未保留任何半成品文件。"],
        };
      }

      if (decision === "skip") {
        const skipEv: InstallProgressEvent = {
          stepId: item.stepId,
          title: item.title,
          status: "skipped",
          percent: Math.round(((i + 1) / plannedSteps.length) * 100),
          message: "已跳过本步骤，不影响其余核心功能使用",
          detail: null,
          recoverable: true,
        };
        emitMockProgress(skipEv);
        results.push(skipEv);
        warnings.push(`已跳过可选步骤「${item.title}」，稍后可随时重新运行向导补装。`);
        continue;
      }

      // decision === "retry"
      emitMockProgress({
        stepId: item.stepId,
        title: item.title,
        status: "running",
        percent: runningPct,
        message: "正在重新连接镜像源并重试本步…",
        detail: null,
        recoverable: true,
      });
      if (stepDelay > 0) await delayMs(stepDelay);
    }

    const donePct = Math.round(((i + 1) / plannedSteps.length) * 100);
    const doneEv: InstallProgressEvent = {
      stepId: item.stepId,
      title: item.title,
      status: "success",
      percent: donePct,
      message: item.doneMsg,
      detail: null,
      recoverable: true,
    };
    emitMockProgress(doneEv);
    results.push(doneEv);
  }

  const baseDir =
    plan.installDir || "C:\\Users\\Public\\AppData\\Local\\AnythingToPrompt";
  const dshBundle =
    plan.mode === "full" &&
    (plan.selectedHarnesses.includes("dsh") ||
      plan.selectedComponents.includes("dshDesktop"))
      ? `${baseDir}\\dsh-bundles\\atp-ecosystem-mcp`
      : null;

  const harnessOutcomes: HarnessRegOutcome[] =
    plan.mode === "minimal"
      ? []
      : plan.selectedHarnesses.map((h) => {
          if (h === "dsh") {
            const bundle = `${baseDir}\\dsh-bundles\\atp-ecosystem-mcp`;
            return {
              harness: "dsh",
              applied: true,
              backupPath: null,
              targetPath: bundle,
              bundlePath: bundle,
              message: "已在独立目录生成合规 DSH 扩展包（零触碰个人 web profile）",
              warnings: [],
            };
          }
          if (h === "antigravity") {
            return {
              harness: "antigravity",
              applied: true,
              backupPath: "C:\\Users\\Demo\\.gemini\\antigravity\\mcp_config.json.bak-20261206",
              targetPath: "C:\\Users\\Demo\\.gemini\\antigravity\\mcp_config.json",
              bundlePath: null,
              message: "已自动备份原配置并合并 MCP 服务列表",
              warnings: [],
            };
          }
          if (h === "codex") {
            return {
              harness: "codex",
              applied: true,
              backupPath: "C:\\Users\\Demo\\.codex\\config.toml.bak-20261206",
              targetPath: "C:\\Users\\Demo\\.codex\\config.toml",
              bundlePath: null,
              message: "已保留全部原有 TOML 注释并合并服务项",
              warnings: [],
            };
          }
          return {
            harness: "claudeCode",
            applied: true,
            backupPath: "C:\\Users\\Demo\\.claude.json.bak-20261206",
            targetPath: "C:\\Users\\Demo\\.claude.json",
            bundlePath: null,
            message: "已自动备份并幂等合并 mcpServers",
            warnings: [],
          };
        });

  return {
    ok: true,
    mode: plan.mode,
    installedAtpExe: `${baseDir}\\bin\\anything-to-prompt.exe`,
    dshBundlePath: dshBundle,
    dshLoginUrl: DEFAULT_DSH_LOGIN_URL,
    stepResults: results,
    harnessOutcomes,
    rolledBack: false,
    warnings,
  };
}

export async function startWizardInstall(
  plan: InstallPlanRequest,
  previewOpts?: { simulateFailureOnce?: boolean; stepDelayMs?: number },
): Promise<InstallSummary> {
  const invoke = getTauriInvoke();
  if (!invoke) {
    return runPreviewMockInstall(plan, previewOpts);
  }
  return invoke<InstallSummary>(WIZARD_TAURI_COMMANDS.START_INSTALL, { plan });
}

export async function resolveWizardStepFailure(
  stepId: string,
  action: StepFailureAction,
): Promise<InstallSummary | null> {
  const invoke = getTauriInvoke();
  if (!invoke) {
    pendingMockDecision?.(action);
    return null;
  }
  const result = await invoke<InstallSummary | null | undefined>(
    WIZARD_TAURI_COMMANDS.RESOLVE_STEP_FAILURE,
    { stepId, action },
  );
  return result ?? null;
}

export async function finishWizardLaunch(params: {
  openDshLogin: boolean;
  dshLoginUrl: string;
  launchAtp: boolean;
  installedAtpExe: string | null;
}): Promise<void> {
  const invoke = getTauriInvoke();
  if (!invoke) {
    if (params.openDshLogin && typeof window !== "undefined" && typeof window.open === "function") {
      try {
        window.open(params.dshLoginUrl || DEFAULT_DSH_LOGIN_URL, "_blank", "noopener,noreferrer");
      } catch {
        // Ignore popup block in headless preview
      }
    }
    return;
  }
  await invoke(WIZARD_TAURI_COMMANDS.FINISH_LAUNCH, {
    openDshLogin: params.openDshLogin,
    dshLoginUrl: params.dshLoginUrl,
    launchAtp: params.launchAtp,
    installedAtpExe: params.installedAtpExe,
  });
}
