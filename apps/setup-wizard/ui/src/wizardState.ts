import {
  DEFAULT_COMPONENT_CATALOG,
  DEFAULT_DSH_LOGIN_URL,
  type ComponentDescriptor,
  type ComponentId,
  type HarnessId,
  type HostEnvironmentReport,
  type InstallMode,
  type InstallPlanRequest,
  type InstallProgressEvent,
  type InstallSummary,
  type StepFailureAction,
} from "./types";

export type WizardStep = 1 | 2 | 3 | 4;

export interface WizardLogEntry {
  id: string;
  time: string;
  level: "info" | "success" | "warn" | "error";
  text: string;
  detail: string | null;
}

export interface WizardState {
  step: WizardStep;
  mode: InstallMode;
  envLoading: boolean;
  hostReport: HostEnvironmentReport | null;
  catalog: ComponentDescriptor[];
  selectedComponents: ComponentId[];
  selectedHarnesses: HarnessId[];
  installDir: string;
  offlineBundleDir: string;
  createShortcut: boolean;
  showAdvanced: boolean;
  openDshLoginOnFinish: boolean;
  launchAtpOnFinish: boolean;
  installing: boolean;
  resolvingFailure: boolean;
  progressPercent: number;
  steps: InstallProgressEvent[];
  activeFailedStepId: string | null;
  logs: WizardLogEntry[];
  summary: InstallSummary | null;
  copiedBundlePath: boolean;
  finishLaunched: boolean;
  previewSimulateFailure: boolean;
}

export type WizardAction =
  | { type: "SET_MODE"; mode: InstallMode }
  | { type: "ENV_LOADING" }
  | {
      type: "ENV_LOADED";
      report: HostEnvironmentReport;
      catalog: ComponentDescriptor[];
    }
  | { type: "GO_TO_STEP"; step: WizardStep }
  | { type: "TOGGLE_COMPONENT"; id: ComponentId }
  | { type: "TOGGLE_HARNESS"; id: HarnessId }
  | { type: "SET_INSTALL_DIR"; value: string }
  | { type: "SET_OFFLINE_DIR"; value: string }
  | { type: "SET_CREATE_SHORTCUT"; value: boolean }
  | { type: "TOGGLE_ADVANCED" }
  | { type: "INSTALL_STARTED"; initialSteps?: InstallProgressEvent[] }
  | { type: "PROGRESS_EVENT"; event: InstallProgressEvent; timestamp?: string }
  | { type: "FAILURE_ACTION_DISPATCHED"; action: StepFailureAction; timestamp?: string }
  | { type: "INSTALL_FINISHED"; summary: InstallSummary; timestamp?: string }
  | { type: "INSTALL_ERROR"; message: string; timestamp?: string }
  | { type: "SET_OPEN_DSH_ON_FINISH"; value: boolean }
  | { type: "SET_LAUNCH_ATP_ON_FINISH"; value: boolean }
  | { type: "SET_COPIED_BUNDLE"; value: boolean }
  | { type: "SET_FINISH_LAUNCHED"; value: boolean }
  | { type: "SET_PREVIEW_SIMULATE_FAILURE"; value: boolean };

const COMPONENT_ORDER: ComponentId[] = [
  "atpCore",
  "dshDesktop",
  "cuaDriver",
  "officeMcp",
  "wpsSkills",
  "zegelSw",
  "autoCadMcp",
];

const HARNESS_ORDER: HarnessId[] = ["dsh", "antigravity", "codex", "claudeCode"];

function sortComponents(items: Iterable<ComponentId>): ComponentId[] {
  const set = new Set(items);
  return COMPONENT_ORDER.filter((id) => set.has(id));
}

function sortHarnesses(items: Iterable<HarnessId>): HarnessId[] {
  const set = new Set(items);
  return HARNESS_ORDER.filter((id) => set.has(id));
}

export function formatLogTime(override?: string): string {
  if (override) return override;
  const now = new Date();
  const hh = String(now.getHours()).padStart(2, "0");
  const mm = String(now.getMinutes()).padStart(2, "0");
  const ss = String(now.getSeconds()).padStart(2, "0");
  return `${hh}:${mm}:${ss}`;
}

export function computeDefaultComponentsForMode(
  mode: InstallMode,
  catalog: ComponentDescriptor[],
  report: HostEnvironmentReport | null,
): ComponentId[] {
  if (mode === "minimal") {
    return ["atpCore"];
  }

  const chosen = new Set<ComponentId>(["atpCore", "dshDesktop", "cuaDriver"]);

  if (report) {
    for (const rec of report.recommendedComponents) {
      chosen.add(rec);
    }
    if (report.hasMsOffice) chosen.add("officeMcp");
    if (report.hasWps) chosen.add("wpsSkills");
    if (report.hasSolidworks) chosen.add("zegelSw");
    if (report.hasAutocad) chosen.add("autoCadMcp");
  } else {
    for (const item of catalog) {
      if (item.defaultForFull) {
        chosen.add(item.id);
      }
    }
  }

  return sortComponents(chosen);
}

export function computeDefaultHarnessesForMode(
  mode: InstallMode,
  report: HostEnvironmentReport | null,
): HarnessId[] {
  if (mode === "minimal") {
    return [];
  }
  const chosen = new Set<HarnessId>(["dsh"]);
  if (report) {
    for (const h of report.detectedHarnesses) {
      chosen.add(h);
    }
  }
  return sortHarnesses(chosen);
}

export function createInitialWizardState(
  overrides?: Partial<WizardState>,
): WizardState {
  const mode: InstallMode = overrides?.mode ?? "full";
  const catalog = overrides?.catalog ?? DEFAULT_COMPONENT_CATALOG;
  const hostReport = overrides?.hostReport ?? null;

  return {
    step: 1,
    mode,
    envLoading: false,
    hostReport,
    catalog,
    selectedComponents: computeDefaultComponentsForMode(mode, catalog, hostReport),
    selectedHarnesses: computeDefaultHarnessesForMode(mode, hostReport),
    installDir: "",
    offlineBundleDir: "",
    createShortcut: true,
    showAdvanced: false,
    openDshLoginOnFinish: true,
    launchAtpOnFinish: true,
    installing: false,
    resolvingFailure: false,
    progressPercent: 0,
    steps: [],
    activeFailedStepId: null,
    logs: [],
    summary: null,
    copiedBundlePath: false,
    finishLaunched: false,
    previewSimulateFailure: false,
    ...overrides,
  };
}

export function buildInstallPlanRequest(state: WizardState): InstallPlanRequest {
  const isMinimal = state.mode === "minimal";
  const installDir = state.installDir.trim();
  const offlineBundleDir = state.offlineBundleDir.trim();

  return {
    mode: state.mode,
    selectedComponents: isMinimal ? ["atpCore"] : sortComponents(["atpCore", ...state.selectedComponents]),
    selectedHarnesses: isMinimal ? [] : sortHarnesses(state.selectedHarnesses),
    installDir: installDir.length > 0 ? installDir : null,
    offlineBundleDir: offlineBundleDir.length > 0 ? offlineBundleDir : null,
    createShortcut: state.createShortcut,
    openDshLoginOnFinish: state.openDshLoginOnFinish,
    launchAtpOnFinish: state.launchAtpOnFinish,
  };
}

export function resolveDshBundlePath(summary: InstallSummary | null): string | null {
  if (!summary) return null;
  if (summary.dshBundlePath && summary.dshBundlePath.trim().length > 0) {
    return summary.dshBundlePath;
  }
  const dshOutcome = summary.harnessOutcomes.find(
    (item) => item.harness === "dsh" && item.bundlePath,
  );
  return dshOutcome?.bundlePath ?? null;
}

export function resolveDshLoginUrl(summary: InstallSummary | null): string {
  if (summary?.dshLoginUrl && summary.dshLoginUrl.trim().length > 0) {
    return summary.dshLoginUrl;
  }
  return DEFAULT_DSH_LOGIN_URL;
}

export function wizardReducer(state: WizardState, action: WizardAction): WizardState {
  switch (action.type) {
    case "SET_MODE": {
      const nextMode = action.mode;
      return {
        ...state,
        mode: nextMode,
        selectedComponents: computeDefaultComponentsForMode(
          nextMode,
          state.catalog,
          state.hostReport,
        ),
        selectedHarnesses: computeDefaultHarnessesForMode(nextMode, state.hostReport),
      };
    }

    case "ENV_LOADING":
      return {
        ...state,
        envLoading: true,
      };

    case "ENV_LOADED": {
      const nextCatalog = action.catalog.length > 0 ? action.catalog : state.catalog;
      return {
        ...state,
        envLoading: false,
        hostReport: action.report,
        catalog: nextCatalog,
        selectedComponents: computeDefaultComponentsForMode(
          state.mode,
          nextCatalog,
          action.report,
        ),
        selectedHarnesses: computeDefaultHarnessesForMode(state.mode, action.report),
      };
    }

    case "GO_TO_STEP":
      return {
        ...state,
        step: action.step,
      };

    case "TOGGLE_COMPONENT": {
      if (state.mode === "minimal") {
        return state;
      }
      if (action.id === "atpCore") {
        return state;
      }
      const exists = state.selectedComponents.includes(action.id);
      const next = exists
        ? state.selectedComponents.filter((item) => item !== action.id)
        : [...state.selectedComponents, action.id];
      return {
        ...state,
        selectedComponents: sortComponents(["atpCore", ...next]),
      };
    }

    case "TOGGLE_HARNESS": {
      if (state.mode === "minimal") {
        return state;
      }
      const exists = state.selectedHarnesses.includes(action.id);
      const next = exists
        ? state.selectedHarnesses.filter((item) => item !== action.id)
        : [...state.selectedHarnesses, action.id];
      return {
        ...state,
        selectedHarnesses: sortHarnesses(next),
      };
    }

    case "SET_INSTALL_DIR":
      return { ...state, installDir: action.value };

    case "SET_OFFLINE_DIR":
      return { ...state, offlineBundleDir: action.value };

    case "SET_CREATE_SHORTCUT":
      return { ...state, createShortcut: action.value };

    case "TOGGLE_ADVANCED":
      return { ...state, showAdvanced: !state.showAdvanced };

    case "INSTALL_STARTED": {
      const modeText =
        state.mode === "minimal"
          ? "已启动【极简模式】安装（零改动现有 AI 客户端配置）"
          : "已启动【开箱全能模式】安装，正在准备所需组件与备份保护";
      return {
        ...state,
        step: 3,
        installing: true,
        resolvingFailure: false,
        progressPercent: 2,
        steps: action.initialSteps ?? [],
        activeFailedStepId: null,
        summary: null,
        copiedBundlePath: false,
        finishLaunched: false,
        logs: [
          {
            id: `log-start-${Date.now()}`,
            time: formatLogTime(),
            level: "info",
            text: modeText,
            detail: null,
          },
        ],
      };
    }

    case "PROGRESS_EVENT": {
      const ev = action.event;
      const idx = state.steps.findIndex((s) => s.stepId === ev.stepId);
      const nextSteps =
        idx >= 0
          ? state.steps.map((s, i) => (i === idx ? ev : s))
          : [...state.steps, ev];

      let nextFailedId = state.activeFailedStepId;
      let nextResolving = state.resolvingFailure;
      if (ev.status === "failed") {
        nextFailedId = ev.stepId;
        nextResolving = false;
      } else if (state.activeFailedStepId === ev.stepId) {
        nextFailedId = null;
        nextResolving = false;
      }

      const level: WizardLogEntry["level"] =
        ev.status === "failed"
          ? "error"
          : ev.status === "skipped"
            ? "warn"
            : ev.status === "success"
              ? "success"
              : "info";

      const logEntry: WizardLogEntry = {
        id: `log-${ev.stepId}-${state.logs.length + 1}`,
        time: formatLogTime(action.timestamp),
        level,
        text: `${ev.title}：${ev.message}`,
        detail: ev.detail,
      };

      return {
        ...state,
        steps: nextSteps,
        progressPercent: Math.max(0, Math.min(100, ev.percent)),
        activeFailedStepId: nextFailedId,
        resolvingFailure: nextResolving,
        logs: [...state.logs, logEntry],
      };
    }

    case "FAILURE_ACTION_DISPATCHED": {
      const actionLabel =
        action.action === "retry"
          ? "正在重试当前步骤…"
          : action.action === "skip"
            ? "已选择跳过本步，继续安装后续组件…"
            : "正在安全回滚所有配置备份并恢复原状…";

      return {
        ...state,
        resolvingFailure: true,
        logs: [
          ...state.logs,
          {
            id: `log-act-${state.logs.length + 1}`,
            time: formatLogTime(action.timestamp),
            level: action.action === "rollbackAbort" ? "warn" : "info",
            text: actionLabel,
            detail: null,
          },
        ],
      };
    }

    case "INSTALL_FINISHED": {
      const { summary } = action;
      const mergedSteps =
        summary.stepResults.length > 0 ? summary.stepResults : state.steps;

      // If backend returned early on a recoverable failed step without rolling back, keep Step 3 recovery UI open
      const pendingRecoverableFail =
        !summary.ok && !summary.rolledBack
          ? mergedSteps.find((s) => s.status === "failed" && s.recoverable)
          : undefined;

      if (pendingRecoverableFail) {
        return {
          ...state,
          steps: mergedSteps,
          activeFailedStepId: pendingRecoverableFail.stepId,
          resolvingFailure: false,
          installing: true,
        };
      }

      if (summary.rolledBack) {
        return {
          ...state,
          installing: false,
          resolvingFailure: false,
          activeFailedStepId: null,
          steps: mergedSteps,
          summary,
          logs: [
            ...state.logs,
            {
              id: `log-rollback-done-${state.logs.length + 1}`,
              time: formatLogTime(action.timestamp),
              level: "warn",
              text: "已全部回滚完成，你的电脑与原有 AI 配置已恢复到安装前状态。",
              detail: null,
            },
          ],
        };
      }

      return {
        ...state,
        step: 4,
        installing: false,
        resolvingFailure: false,
        activeFailedStepId: null,
        progressPercent: 100,
        steps: mergedSteps,
        summary,
        logs: [
          ...state.logs,
          {
            id: `log-finish-${state.logs.length + 1}`,
            time: formatLogTime(action.timestamp),
            level: "success",
            text: "安装流程已完成，正在生成安装回执…",
            detail: null,
          },
        ],
      };
    }

    case "INSTALL_ERROR": {
      const fallbackStepId = state.activeFailedStepId ?? "unexpected-install-error";
      const hasExisting = state.steps.some((s) => s.stepId === fallbackStepId);
      const errorStep: InstallProgressEvent = {
        stepId: fallbackStepId,
        title: "安装步骤执行受阻",
        status: "failed",
        percent: state.progressPercent,
        message: "遇到连接或权限小问题，你可以重试、跳过或安全回滚退出",
        detail: action.message,
        recoverable: true,
      };
      const nextSteps = hasExisting
        ? state.steps.map((s) => (s.stepId === fallbackStepId ? errorStep : s))
        : [...state.steps, errorStep];

      return {
        ...state,
        steps: nextSteps,
        activeFailedStepId: fallbackStepId,
        resolvingFailure: false,
        logs: [
          ...state.logs,
          {
            id: `log-err-${state.logs.length + 1}`,
            time: formatLogTime(action.timestamp),
            level: "error",
            text: `执行提示：${action.message}`,
            detail: null,
          },
        ],
      };
    }

    case "SET_OPEN_DSH_ON_FINISH":
      return { ...state, openDshLoginOnFinish: action.value };

    case "SET_LAUNCH_ATP_ON_FINISH":
      return { ...state, launchAtpOnFinish: action.value };

    case "SET_COPIED_BUNDLE":
      return { ...state, copiedBundlePath: action.value };

    case "SET_FINISH_LAUNCHED":
      return { ...state, finishLaunched: action.value };

    case "SET_PREVIEW_SIMULATE_FAILURE":
      return { ...state, previewSimulateFailure: action.value };

    default:
      return state;
  }
}
