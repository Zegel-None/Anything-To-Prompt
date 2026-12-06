import * as React from "react";
import {
  AlertTriangle,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  CircleDot,
  Copy,
  FolderOpen,
  Laptop,
  Loader2,
  Lock,
  MousePointerClick,
  RefreshCw,
  Rocket,
  RotateCcw,
  ShieldCheck,
  SkipForward,
  Sparkles,
  Wrench,
  Zap,
} from "lucide-react";
import {
  ALL_HARNESSES,
  DEFAULT_DSH_LOGIN_URL,
  type ComponentId,
  type HarnessId,
  type InstallProgressEvent,
  type StepFailureAction,
  type StepStatus,
} from "./types";
import {
  detectHostEnvironment,
  finishWizardLaunch,
  isTauriRuntime,
  listComponentCatalog,
  listenInstallProgress,
  pickWizardDirectory,
  resolveWizardStepFailure,
  startWizardInstall,
  subscribeMockProgress,
} from "./wizardBridge";
import {
  buildInstallPlanRequest,
  createInitialWizardState,
  resolveDshBundlePath,
  resolveDshLoginUrl,
  wizardReducer,
  type WizardAction,
  type WizardState,
  type WizardStep,
} from "./wizardState";

export interface WizardAppProps {
  /** Optional controlled state snapshot for deterministic SSR / unit tests. */
  controlledState?: WizardState;
  /** Optional dispatch hook when controlledState is supplied. */
  onDispatch?: (action: WizardAction) => void;
  /** Optional override for Tauri runtime badge in tests. */
  forceTauriBadge?: boolean;
}

const STEP_LABELS: { step: WizardStep; title: string; subtitle: string }[] = [
  { step: 1, title: "选择模式", subtitle: "极简或全能" },
  { step: 2, title: "环境与组件", subtitle: "智能点亮推荐项" },
  { step: 3, title: "安装进度", subtitle: "白话日志不卡死" },
  { step: 4, title: "完成起飞", subtitle: "回执与快捷引导" },
];

const HARNESS_DISPLAY_NAME: Record<HarnessId, string> = {
  dsh: "DeepSeek Harness (DSH)",
  antigravity: "Google Antigravity",
  codex: "OpenAI Codex",
  claudeCode: "Claude Code",
};

function renderStepStatusBadge(status: StepStatus): React.ReactElement {
  switch (status) {
    case "running":
      return (
        <span className="inline-flex items-center gap-1 rounded-full bg-blue-50 px-2.5 py-0.5 text-xs font-medium text-blue-700 ring-1 ring-blue-200">
          <Loader2 className="h-3.5 w-3.5 animate-spin" />
          正在安装
        </span>
      );
    case "success":
      return (
        <span className="inline-flex items-center gap-1 rounded-full bg-emerald-50 px-2.5 py-0.5 text-xs font-medium text-emerald-700 ring-1 ring-emerald-200">
          <CheckCircle2 className="h-3.5 w-3.5" />
          已完成
        </span>
      );
    case "failed":
      return (
        <span className="inline-flex items-center gap-1 rounded-full bg-rose-50 px-2.5 py-0.5 text-xs font-medium text-rose-700 ring-1 ring-rose-200">
          <AlertTriangle className="h-3.5 w-3.5" />
          等待处理
        </span>
      );
    case "skipped":
      return (
        <span className="inline-flex items-center gap-1 rounded-full bg-amber-50 px-2.5 py-0.5 text-xs font-medium text-amber-700 ring-1 ring-amber-200">
          <SkipForward className="h-3.5 w-3.5" />
          已跳过
        </span>
      );
    default:
      return (
        <span className="inline-flex items-center gap-1 rounded-full bg-slate-100 px-2.5 py-0.5 text-xs font-medium text-slate-600">
          <CircleDot className="h-3.5 w-3.5" />
          排队中
        </span>
      );
  }
}

function isDomainAutoRecommended(
  id: ComponentId,
  state: WizardState,
): { matched: boolean; reason: string | null } {
  const report = state.hostReport;
  if (!report) return { matched: false, reason: null };
  if (id === "officeMcp" && report.hasMsOffice) {
    return { matched: true, reason: "检测到本机 Office，已自动点亮" };
  }
  if (id === "wpsSkills" && report.hasWps) {
    return { matched: true, reason: "检测到本机 WPS，已自动点亮" };
  }
  if (id === "zegelSw" && report.hasSolidworks) {
    return { matched: true, reason: "检测到 SOLIDWORKS，已自动点亮" };
  }
  if (id === "autoCadMcp" && report.hasAutocad) {
    return { matched: true, reason: "检测到 AutoCAD，已自动点亮" };
  }
  if (report.recommendedComponents.includes(id) && id !== "atpCore") {
    return { matched: true, reason: "推荐配齐" };
  }
  return { matched: false, reason: null };
}

export default function WizardApp({
  controlledState,
  onDispatch,
  forceTauriBadge,
}: WizardAppProps = {}): React.ReactElement {
  const [internalState, internalDispatch] = React.useReducer(
    wizardReducer,
    undefined,
    () => createInitialWizardState(),
  );

  const state = controlledState ?? internalState;
  const dispatch = onDispatch ?? internalDispatch;
  const inTauri = forceTauriBadge ?? isTauriRuntime();

  const refreshEnvironment = React.useCallback(async () => {
    dispatch({ type: "ENV_LOADING" });
    try {
      const [report, catalog] = await Promise.all([
        detectHostEnvironment(),
        listComponentCatalog(),
      ]);
      dispatch({ type: "ENV_LOADED", report, catalog });
    } catch (err) {
      dispatch({
        type: "ENV_LOADED",
        report: {
          hasNode: false,
          hasNpm: false,
          hasPython: false,
          hasPywin32: false,
          hasUv: false,
          hasGit: false,
          hasMsOffice: false,
          hasWps: false,
          hasSolidworks: false,
          hasAutocad: false,
          detectedHarnesses: [],
          recommendedComponents: ["atpCore", "dshDesktop", "cuaDriver"],
          notes: [`环境检测返回提示：${String(err)}，你仍可手动勾选需要的组件。`],
        },
        catalog: [],
      });
    }
  }, [dispatch]);

  React.useEffect(() => {
    if (controlledState) return;
    void refreshEnvironment();
  }, [controlledState, refreshEnvironment]);

  React.useEffect(() => {
    if (controlledState) return;
    let unsubTauri: (() => void) | null = null;
    const unsubMock = subscribeMockProgress((event) => {
      dispatch({ type: "PROGRESS_EVENT", event });
    });

    void listenInstallProgress((event) => {
      dispatch({ type: "PROGRESS_EVENT", event });
    }).then((fn) => {
      unsubTauri = fn;
    });

    return () => {
      unsubMock();
      unsubTauri?.();
    };
  }, [controlledState, dispatch]);

  const handleStartInstall = async (): Promise<void> => {
    const plan = buildInstallPlanRequest(state);
    dispatch({ type: "INSTALL_STARTED" });
    try {
      const summary = await startWizardInstall(plan, {
        simulateFailureOnce: state.previewSimulateFailure,
      });
      dispatch({ type: "INSTALL_FINISHED", summary });
    } catch (err) {
      dispatch({
        type: "INSTALL_ERROR",
        message: err instanceof Error ? err.message : String(err),
      });
    }
  };

  const handleFailureAction = async (action: StepFailureAction): Promise<void> => {
    const stepId = state.activeFailedStepId;
    if (!stepId) return;
    dispatch({ type: "FAILURE_ACTION_DISPATCHED", action });
    try {
      const maybeSummary = await resolveWizardStepFailure(stepId, action);
      if (maybeSummary) {
        dispatch({ type: "INSTALL_FINISHED", summary: maybeSummary });
      }
    } catch (err) {
      dispatch({
        type: "INSTALL_ERROR",
        message: err instanceof Error ? err.message : String(err),
      });
    }
  };

  const handlePickFolder = async (
    kind: "installDir" | "offlineBundleDir",
  ): Promise<void> => {
    const picked = await pickWizardDirectory(kind);
    if (!picked) return;
    if (kind === "installDir") {
      dispatch({ type: "SET_INSTALL_DIR", value: picked });
    } else {
      dispatch({ type: "SET_OFFLINE_DIR", value: picked });
    }
  };

  const handleCopyBundlePath = async (bundlePath: string): Promise<void> => {
    try {
      if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(bundlePath);
      }
    } catch {
      // Clipboard may be restricted in non-secure context; path remains selectable
    }
    dispatch({ type: "SET_COPIED_BUNDLE", value: true });
  };

  const handleFinishLaunch = async (): Promise<void> => {
    const dshLoginUrl = resolveDshLoginUrl(state.summary);
    await finishWizardLaunch({
      openDshLogin: state.openDshLoginOnFinish,
      dshLoginUrl,
      launchAtp: state.launchAtpOnFinish,
      installedAtpExe: state.summary?.installedAtpExe ?? null,
    });
    dispatch({ type: "SET_FINISH_LAUNCHED", value: true });
  };

  const activeFailedStep: InstallProgressEvent | undefined = state.activeFailedStepId
    ? state.steps.find((s) => s.stepId === state.activeFailedStepId)
    : state.steps.find((s) => s.status === "failed");

  const dshBundlePath = resolveDshBundlePath(state.summary);
  const dshLoginUrl = resolveDshLoginUrl(state.summary);

  return (
    <div
      className="flex h-screen min-h-[600px] flex-col bg-gradient-to-b from-slate-50 via-slate-50 to-blue-50/40 text-slate-900 select-none"
      data-testid="setup-wizard-root"
    >
      {/* Top Header + 4-Step Progress Bar */}
      <header className="border-b border-slate-200/80 bg-white/90 px-6 py-3.5 backdrop-blur">
        <div className="mx-auto flex max-w-4xl items-center justify-between gap-4">
          <div className="flex items-center gap-3">
            <div className="flex h-9 w-9 items-center justify-center rounded-xl bg-gradient-to-br from-blue-600 to-indigo-600 text-white shadow-sm">
              <Sparkles className="h-5 w-5" />
            </div>
            <div>
              <div className="flex items-center gap-2">
                <h1 className="text-base font-semibold tracking-tight text-slate-900">
                  Anything-to-Prompt 安装向导
                </h1>
                <span className="rounded-md bg-slate-100 px-1.5 py-0.5 text-[11px] font-medium text-slate-600">
                  v0.14.0
                </span>
                <span
                  className={`rounded-full px-2 py-0.5 text-[11px] font-medium ${
                    inTauri
                      ? "bg-emerald-50 text-emerald-700 ring-1 ring-emerald-200"
                      : "bg-amber-50 text-amber-700 ring-1 ring-amber-200"
                  }`}
                  data-testid="runtime-mode-badge"
                >
                  {inTauri ? "本机安装模式" : "网页预览模拟模式"}
                </span>
              </div>
              <p className="text-xs text-slate-500">
                把桌面上任何表格、文档、三维零件一键变成 AI 听得懂的精准指令
              </p>
            </div>
          </div>

          <nav aria-label="安装步骤" className="flex items-center gap-2">
            {STEP_LABELS.map((item, idx) => {
              const isCurrent = state.step === item.step;
              const isDone = state.step > item.step;
              return (
                <React.Fragment key={item.step}>
                  <div
                    data-testid={`stepper-item-${item.step}`}
                    data-active={isCurrent ? "true" : "false"}
                    className={`flex items-center gap-2 rounded-lg px-2.5 py-1.5 text-xs transition ${
                      isCurrent
                        ? "bg-blue-600 font-semibold text-white shadow-xs"
                        : isDone
                          ? "bg-emerald-50 font-medium text-emerald-700"
                          : "bg-slate-100 text-slate-500"
                    }`}
                  >
                    <span
                      className={`flex h-4 w-4 items-center justify-center rounded-full text-[11px] ${
                        isCurrent
                          ? "bg-white/20 text-white"
                          : isDone
                            ? "bg-emerald-600 text-white"
                            : "bg-slate-200 text-slate-600"
                      }`}
                    >
                      {isDone ? <Check className="h-3 w-3" /> : item.step}
                    </span>
                    <span>{item.title}</span>
                  </div>
                  {idx < STEP_LABELS.length - 1 && (
                    <ChevronRight className="h-3.5 w-3.5 text-slate-300" />
                  )}
                </React.Fragment>
              );
            })}
          </nav>
        </div>
      </header>

      {/* Scrollable Main Content */}
      <main className="flex-1 overflow-y-auto px-6 py-5">
        <div className="mx-auto max-w-4xl">
          {/* ==================== STEP 1: MODE SELECTION ==================== */}
          {state.step === 1 && (
            <section data-testid="wizard-step-1" className="space-y-5">
              <div className="space-y-1">
                <h2 className="text-lg font-semibold text-slate-900">
                  第一步：选择最适合你的安装方式
                </h2>
                <p className="text-sm text-slate-600">
                  不确定选哪个？直接保持默认的「开箱全能模式」，全程自动备份，新手零门槛。
                </p>
              </div>

              <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
                {/* Full Mode Card */}
                <button
                  type="button"
                  data-testid="mode-card-full"
                  data-selected={state.mode === "full" ? "true" : "false"}
                  onClick={() => dispatch({ type: "SET_MODE", mode: "full" })}
                  className={`group relative flex flex-col justify-between rounded-2xl border-2 p-5 text-left transition ${
                    state.mode === "full"
                      ? "border-blue-600 bg-white shadow-md shadow-blue-600/10"
                      : "border-slate-200 bg-white/80 hover:border-blue-300 hover:bg-white"
                  }`}
                >
                  <div className="space-y-3">
                    <div className="flex items-center justify-between gap-2">
                      <span className="inline-flex items-center gap-1 rounded-full bg-blue-600 px-2.5 py-0.5 text-xs font-semibold text-white">
                        <Sparkles className="h-3.5 w-3.5" />
                        推荐小白 · 一键配齐
                      </span>
                      <span
                        className={`flex h-5 w-5 items-center justify-center rounded-full border ${
                          state.mode === "full"
                            ? "border-blue-600 bg-blue-600 text-white"
                            : "border-slate-300 bg-white"
                        }`}
                      >
                        {state.mode === "full" && <Check className="h-3.5 w-3.5" />}
                      </span>
                    </div>

                    <div>
                      <h3 className="text-base font-bold text-slate-900">
                        开箱全能模式
                      </h3>
                      <p className="mt-1 text-xs leading-relaxed text-slate-600">
                        一键配齐 ATP + DeepSeek Harness +{" "}
                        <code className="wizard-mono rounded bg-slate-100 px-1 py-0.5 text-[11px] text-blue-700">
                          cua-driver
                        </code>{" "}
                        + 专业软件实时操控底座
                      </p>
                    </div>

                    <ul className="space-y-2 border-t border-slate-100 pt-3 text-xs text-slate-700">
                      <li className="flex items-start gap-2">
                        <CheckCircle2 className="mt-0.5 h-4 w-4 shrink-0 text-blue-600" />
                        <span>
                          装好桌面悬浮条与 DeepSeek 工作台，登录账号就能直接用
                        </span>
                      </li>
                      <li className="flex items-start gap-2">
                        <CheckCircle2 className="mt-0.5 h-4 w-4 shrink-0 text-blue-600" />
                        <span>
                          配齐 <span className="wizard-mono">cua-driver</span> 后台视觉操控底座，AI 干活不抢鼠标
                        </span>
                      </li>
                      <li className="flex items-start gap-2">
                        <CheckCircle2 className="mt-0.5 h-4 w-4 shrink-0 text-blue-600" />
                        <span>
                          自动识别本机 Office / WPS / SOLIDWORKS / AutoCAD 并点亮直连插件
                        </span>
                      </li>
                      <li className="flex items-start gap-2">
                        <ShieldCheck className="mt-0.5 h-4 w-4 shrink-0 text-emerald-600" />
                        <span>
                          DSH 采用独立扩展包目录，其他客户端写入前自动备份，安全可回滚
                        </span>
                      </li>
                    </ul>
                  </div>

                  <div className="mt-4 rounded-xl bg-blue-50/80 px-3 py-2 text-xs text-blue-800">
                    适合：第一次安装、希望让 AI 直接看懂并帮改表格、文档或工程图的用户
                  </div>
                </button>

                {/* Minimal Mode Card */}
                <button
                  type="button"
                  data-testid="mode-card-minimal"
                  data-selected={state.mode === "minimal" ? "true" : "false"}
                  onClick={() => dispatch({ type: "SET_MODE", mode: "minimal" })}
                  className={`group relative flex flex-col justify-between rounded-2xl border-2 p-5 text-left transition ${
                    state.mode === "minimal"
                      ? "border-emerald-600 bg-white shadow-md shadow-emerald-600/10"
                      : "border-slate-200 bg-white/80 hover:border-emerald-300 hover:bg-white"
                  }`}
                >
                  <div className="space-y-3">
                    <div className="flex items-center justify-between gap-2">
                      <span className="inline-flex items-center gap-1 rounded-full bg-emerald-600 px-2.5 py-0.5 text-xs font-semibold text-white">
                        <Zap className="h-3.5 w-3.5" />
                        纯净轻量 · 零侵入
                      </span>
                      <span
                        className={`flex h-5 w-5 items-center justify-center rounded-full border ${
                          state.mode === "minimal"
                            ? "border-emerald-600 bg-emerald-600 text-white"
                            : "border-slate-300 bg-white"
                        }`}
                      >
                        {state.mode === "minimal" && <Check className="h-3.5 w-3.5" />}
                      </span>
                    </div>

                    <div>
                      <h3 className="text-base font-bold text-slate-900">
                        极简模式
                      </h3>
                      <p className="mt-1 text-xs leading-relaxed text-slate-600">
                        仅装轻量 ATP 本体，零改动现有 AI 环境
                      </p>
                    </div>

                    <ul className="space-y-2 border-t border-slate-100 pt-3 text-xs text-slate-700">
                      <li className="flex items-start gap-2">
                        <CheckCircle2 className="mt-0.5 h-4 w-4 shrink-0 text-emerald-600" />
                        <span>
                          只安装几 MB 的 Anything-to-Prompt 桌面悬浮条本体，离线秒装
                        </span>
                      </li>
                      <li className="flex items-start gap-2">
                        <Lock className="mt-0.5 h-4 w-4 shrink-0 text-emerald-600" />
                        <span>
                          <strong>零改动承诺</strong>：绝不读写任何 AI 客户端（DSH / Antigravity / Codex / Claude）配置文件
                        </span>
                      </li>
                      <li className="flex items-start gap-2">
                        <CheckCircle2 className="mt-0.5 h-4 w-4 shrink-0 text-emerald-600" />
                        <span>
                          不额外安装第三方 MCP 服务或 Python 扩展包
                        </span>
                      </li>
                      <li className="flex items-start gap-2">
                        <CheckCircle2 className="mt-0.5 h-4 w-4 shrink-0 text-emerald-600" />
                        <span>
                          顺手清理旧版残留 UI 缓存目录，保持电脑干净利落
                        </span>
                      </li>
                    </ul>
                  </div>

                  <div className="mt-4 rounded-xl bg-emerald-50/80 px-3 py-2 text-xs text-emerald-800">
                    适合：已经自己配好 AI 编程工具与插件、只需要纯净桌面取词条的老玩家
                  </div>
                </button>
              </div>
            </section>
          )}

          {/* ==================== STEP 2: ENV PREFLIGHT & COMPONENTS ==================== */}
          {state.step === 2 && (
            <section data-testid="wizard-step-2" className="space-y-4">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div>
                  <h2 className="text-lg font-semibold text-slate-900">
                    第二步：电脑环境体检与安装项确认
                  </h2>
                  <p className="text-xs text-slate-600">
                    已扫描本机办公/工程软件与 AI 客户端，并为你自动点亮合适的组件。
                  </p>
                </div>
                <button
                  type="button"
                  onClick={() => void refreshEnvironment()}
                  disabled={state.envLoading}
                  className="inline-flex items-center gap-1.5 rounded-lg border border-slate-200 bg-white px-3 py-1.5 text-xs font-medium text-slate-700 hover:bg-slate-50 disabled:opacity-50"
                >
                  <RefreshCw
                    className={`h-3.5 w-3.5 ${state.envLoading ? "animate-spin" : ""}`}
                  />
                  重新扫描本机
                </button>
              </div>

              {/* Minimal Mode Zero-Touch Lock Banner */}
              {state.mode === "minimal" && (
                <div
                  data-testid="minimal-zero-touch-lock"
                  className="flex items-start gap-3 rounded-xl border border-emerald-200 bg-emerald-50/90 p-3.5 text-emerald-900"
                >
                  <Lock className="mt-0.5 h-5 w-5 shrink-0 text-emerald-700" />
                  <div className="space-y-0.5 text-xs">
                    <div className="font-semibold">
                      极简保护已锁定：不改动任何 AI 客户端配置
                    </div>
                    <p className="text-emerald-800/90">
                      当前只安装轻量 ATP 本体，第三方插件与 4 大 AI 客户端配置写入开关已全部锁定关闭；如需一键配齐插件，可返回上一步切换为「开箱全能模式」。
                    </p>
                  </div>
                </div>
              )}

              {/* Detected Software & Runtime Card */}
              <div
                data-testid="host-software-grid"
                className="rounded-2xl border border-slate-200 bg-white p-4 shadow-2xs"
              >
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex items-center gap-2 text-sm font-semibold text-slate-800">
                    <Laptop className="h-4 w-4 text-blue-600" />
                    <span>本机软件智能预检结果</span>
                  </div>
                  {state.hostReport && (
                    <div className="flex flex-wrap items-center gap-1.5 text-[11px]">
                      {[
                        { label: "Node.js", ok: state.hostReport.hasNode },
                        { label: "npm", ok: state.hostReport.hasNpm },
                        { label: "Python", ok: state.hostReport.hasPython },
                        { label: "pywin32", ok: state.hostReport.hasPywin32 },
                        { label: "uv", ok: state.hostReport.hasUv },
                        { label: "Git", ok: state.hostReport.hasGit },
                      ].map((rt) => (
                        <span
                          key={rt.label}
                          className={`rounded-md px-2 py-0.5 font-medium ${
                            rt.ok
                              ? "bg-slate-100 text-slate-700"
                              : "bg-amber-50 text-amber-700"
                          }`}
                        >
                          {rt.label}: {rt.ok ? "就绪" : "待补齐"}
                        </span>
                      ))}
                    </div>
                  )}
                </div>

                <div className="mt-3 grid grid-cols-2 gap-2.5 sm:grid-cols-4">
                  {[
                    {
                      key: "msOffice",
                      name: "Microsoft Office",
                      sub: "Excel / Word / PPT",
                      detected: Boolean(state.hostReport?.hasMsOffice),
                    },
                    {
                      key: "wps",
                      name: "金山 WPS Office",
                      sub: "文字 / 表格 / 演示",
                      detected: Boolean(state.hostReport?.hasWps),
                    },
                    {
                      key: "solidworks",
                      name: "SOLIDWORKS",
                      sub: "三维零件与装配体",
                      detected: Boolean(state.hostReport?.hasSolidworks),
                    },
                    {
                      key: "autocad",
                      name: "AutoCAD",
                      sub: "DWG 二维工程图",
                      detected: Boolean(state.hostReport?.hasAutocad),
                    },
                  ].map((app) => (
                    <div
                      key={app.key}
                      data-testid={`probe-app-${app.key}`}
                      data-detected={app.detected ? "true" : "false"}
                      className={`rounded-xl border px-3 py-2.5 text-xs ${
                        app.detected
                          ? "border-emerald-200 bg-emerald-50/50"
                          : "border-slate-200 bg-slate-50/70"
                      }`}
                    >
                      <div className="flex items-center justify-between gap-1 font-semibold text-slate-800">
                        <span>{app.name}</span>
                        <span
                          className={`rounded-full px-1.5 py-0.5 text-[10px] font-semibold ${
                            app.detected
                              ? "bg-emerald-600 text-white"
                              : "bg-slate-200 text-slate-600"
                          }`}
                        >
                          {app.detected ? "已安装" : "未检测到"}
                        </span>
                      </div>
                      <div className="mt-0.5 text-[11px] text-slate-500">{app.sub}</div>
                    </div>
                  ))}
                </div>

                {state.hostReport && state.hostReport.notes.length > 0 && (
                  <div className="mt-2.5 space-y-1 border-t border-slate-100 pt-2.5 text-xs text-slate-600">
                    {state.hostReport.notes.map((note, idx) => (
                      <div key={idx} className="flex items-center gap-1.5">
                        <Sparkles className="h-3.5 w-3.5 shrink-0 text-blue-600" />
                        <span>{note}</span>
                      </div>
                    ))}
                  </div>
                )}
              </div>

              {/* Component Selection List */}
              <div
                data-testid="component-list"
                className="rounded-2xl border border-slate-200 bg-white p-4 shadow-2xs"
              >
                <div className="mb-2.5 flex items-center justify-between">
                  <div className="flex items-center gap-2 text-sm font-semibold text-slate-800">
                    <Wrench className="h-4 w-4 text-blue-600" />
                    <span>要安装的功能组件（已选 {state.selectedComponents.length} 项）</span>
                  </div>
                  <span className="text-xs text-slate-500">
                    {state.mode === "minimal"
                      ? "极简模式仅装核心悬浮条"
                      : "可按需自由增减可选插件"}
                  </span>
                </div>

                <div className="grid grid-cols-1 gap-2 md:grid-cols-2">
                  {state.catalog.map((comp) => {
                    const checked = state.selectedComponents.includes(comp.id);
                    const isCore = comp.id === "atpCore";
                    const disabled = state.mode === "minimal" || isCore;
                    const rec = isDomainAutoRecommended(comp.id, state);

                    return (
                      <label
                        key={comp.id}
                        data-testid={`component-item-${comp.id}`}
                        data-selected={checked ? "true" : "false"}
                        className={`flex items-start gap-2.5 rounded-xl border p-3 text-xs transition ${
                          checked
                            ? "border-blue-300 bg-blue-50/40"
                            : "border-slate-200 bg-white"
                        } ${disabled ? "opacity-80" : "cursor-pointer hover:border-blue-400"}`}
                      >
                        <input
                          type="checkbox"
                          checked={checked}
                          disabled={disabled}
                          onChange={() =>
                            dispatch({ type: "TOGGLE_COMPONENT", id: comp.id })
                          }
                          className="mt-0.5 h-4 w-4 rounded border-slate-300 text-blue-600"
                        />
                        <div className="min-w-0 flex-1 space-y-1">
                          <div className="flex flex-wrap items-center gap-1.5">
                            <span className="font-semibold text-slate-900">
                              {comp.title}
                            </span>
                            {isCore && (
                              <span className="rounded bg-slate-800 px-1.5 py-0.5 text-[10px] font-medium text-white">
                                核心必装
                              </span>
                            )}
                            {rec.matched && state.mode === "full" && (
                              <span className="rounded bg-blue-100 px-1.5 py-0.5 text-[10px] font-medium text-blue-800">
                                {rec.reason}
                              </span>
                            )}
                            {comp.requiresNetwork && (
                              <span className="rounded bg-slate-100 px-1.5 py-0.5 text-[10px] text-slate-500">
                                需联网或离线包
                              </span>
                            )}
                          </div>
                          <p className="leading-relaxed text-slate-600">
                            {comp.description}
                          </p>
                        </div>
                      </label>
                    );
                  })}
                </div>
              </div>

              {/* 4 Harnesses Selection Card */}
              <div
                data-testid="harness-list"
                className="rounded-2xl border border-slate-200 bg-white p-4 shadow-2xs"
              >
                <div className="mb-2.5 flex flex-wrap items-center justify-between gap-2">
                  <div className="flex items-center gap-2 text-sm font-semibold text-slate-800">
                    <ShieldCheck className="h-4 w-4 text-emerald-600" />
                    <span>4 大 AI 客户端联动（DSH / Antigravity / Codex / Claude Code）</span>
                  </div>
                  <span className="text-xs text-slate-500">
                    {state.mode === "minimal"
                      ? "已锁定：不改动任何 AI 客户端配置"
                      : "每次改动前自动创建备份，支持一键回滚"}
                  </span>
                </div>

                <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                  {ALL_HARNESSES.map((h) => {
                    const detected = Boolean(
                      state.hostReport?.detectedHarnesses.includes(h.id),
                    );
                    const checked =
                      state.mode === "full" && state.selectedHarnesses.includes(h.id);
                    const disabled = state.mode === "minimal";

                    return (
                      <label
                        key={h.id}
                        data-testid={`harness-item-${h.id}`}
                        data-selected={checked ? "true" : "false"}
                        data-detected={detected ? "true" : "false"}
                        className={`flex items-start gap-2.5 rounded-xl border p-3 text-xs transition ${
                          disabled
                            ? "border-slate-200 bg-slate-50 text-slate-400"
                            : checked
                              ? "cursor-pointer border-emerald-300 bg-emerald-50/40"
                              : "cursor-pointer border-slate-200 bg-white hover:border-emerald-300"
                        }`}
                      >
                        <input
                          type="checkbox"
                          checked={checked}
                          disabled={disabled}
                          onChange={() =>
                            dispatch({ type: "TOGGLE_HARNESS", id: h.id })
                          }
                          className="mt-0.5 h-4 w-4 rounded border-slate-300 text-emerald-600"
                        />
                        <div className="min-w-0 flex-1 space-y-1">
                          <div className="flex flex-wrap items-center gap-1.5">
                            <span
                              className={`font-semibold ${
                                disabled ? "text-slate-500" : "text-slate-900"
                              }`}
                            >
                              {h.title}
                            </span>
                            <span
                              className={`rounded px-1.5 py-0.5 text-[10px] font-medium ${
                                detected
                                  ? "bg-emerald-100 text-emerald-800"
                                  : "bg-slate-100 text-slate-600"
                              }`}
                            >
                              {detected ? "本机已检测到" : "未检测到"}
                            </span>
                          </div>
                          <p className={disabled ? "text-slate-400" : "text-slate-600"}>
                            {h.plainDesc}
                          </p>
                          <p className="text-[11px] text-emerald-700/90">
                            保护机制：{h.safetyNote}
                          </p>
                        </div>
                      </label>
                    );
                  })}
                </div>
              </div>

              {/* Collapsible Advanced Options */}
              <div className="rounded-2xl border border-slate-200 bg-white px-4 py-3">
                <div className="flex flex-wrap items-center justify-between gap-3">
                  <label className="flex cursor-pointer items-center gap-2 text-xs font-medium text-slate-700">
                    <input
                      type="checkbox"
                      checked={state.createShortcut}
                      onChange={(e) =>
                        dispatch({
                          type: "SET_CREATE_SHORTCUT",
                          value: e.target.checked,
                        })
                      }
                      className="h-4 w-4 rounded border-slate-300 text-blue-600"
                    />
                    创建桌面与开始菜单快捷方式（推荐）
                  </label>

                  <button
                    type="button"
                    onClick={() => dispatch({ type: "TOGGLE_ADVANCED" })}
                    className="inline-flex items-center gap-1 text-xs font-medium text-slate-600 hover:text-slate-900"
                  >
                    <span>高级路径与离线包设置</span>
                    <ChevronDown
                      className={`h-3.5 w-3.5 transition ${
                        state.showAdvanced ? "rotate-180" : ""
                      }`}
                    />
                  </button>
                </div>

                {state.showAdvanced && (
                  <div className="mt-3 grid grid-cols-1 gap-3 border-t border-slate-100 pt-3 text-xs sm:grid-cols-2">
                    <div className="space-y-1">
                      <label className="block font-medium text-slate-700">
                        自定义安装文件夹（留空则装在默认应用目录）
                      </label>
                      <div className="flex gap-1.5">
                        <input
                          type="text"
                          value={state.installDir}
                          onChange={(e) =>
                            dispatch({
                              type: "SET_INSTALL_DIR",
                              value: e.target.value,
                            })
                          }
                          placeholder="默认：%LOCALAPPDATA%\\AnythingToPrompt"
                          className="wizard-mono flex-1 rounded-lg border border-slate-200 px-2.5 py-1.5 text-xs text-slate-800"
                        />
                        <button
                          type="button"
                          onClick={() => void handlePickFolder("installDir")}
                          className="inline-flex items-center gap-1 rounded-lg border border-slate-200 bg-slate-50 px-2.5 py-1.5 text-slate-700 hover:bg-slate-100"
                        >
                          <FolderOpen className="h-3.5 w-3.5" />
                          浏览
                        </button>
                      </div>
                    </div>

                    <div className="space-y-1">
                      <label className="block font-medium text-slate-700">
                        离线安装包目录（公司内网或没网时选用）
                      </label>
                      <div className="flex gap-1.5">
                        <input
                          type="text"
                          value={state.offlineBundleDir}
                          onChange={(e) =>
                            dispatch({
                              type: "SET_OFFLINE_DIR",
                              value: e.target.value,
                            })
                          }
                          placeholder="留空则在线高速获取"
                          className="wizard-mono flex-1 rounded-lg border border-slate-200 px-2.5 py-1.5 text-xs text-slate-800"
                        />
                        <button
                          type="button"
                          onClick={() => void handlePickFolder("offlineBundleDir")}
                          className="inline-flex items-center gap-1 rounded-lg border border-slate-200 bg-slate-50 px-2.5 py-1.5 text-slate-700 hover:bg-slate-100"
                        >
                          <FolderOpen className="h-3.5 w-3.5" />
                          浏览
                        </button>
                      </div>
                    </div>

                    {!inTauri && (
                      <label className="col-span-full flex cursor-pointer items-center gap-2 rounded-lg bg-amber-50 px-3 py-2 text-amber-800">
                        <input
                          type="checkbox"
                          checked={state.previewSimulateFailure}
                          onChange={(e) =>
                            dispatch({
                              type: "SET_PREVIEW_SIMULATE_FAILURE",
                              value: e.target.checked,
                            })
                          }
                          className="h-4 w-4 rounded border-amber-300 text-amber-600"
                        />
                        <span>
                          演示开关：在下一步模拟一次网络超时故障，体验「重试 / 跳过 / 安全回滚」交互
                        </span>
                      </label>
                    )}
                  </div>
                )}
              </div>
            </section>
          )}

          {/* ==================== STEP 3: PROGRESS & RECOVERY ==================== */}
          {state.step === 3 && (
            <section data-testid="wizard-step-3" className="space-y-4">
              {/* Overall Progress Card */}
              <div className="rounded-2xl border border-slate-200 bg-white p-4 shadow-2xs">
                <div className="flex items-center justify-between gap-2">
                  <div>
                    <h2 className="text-base font-semibold text-slate-900">
                      {state.summary?.rolledBack
                        ? "已安全回滚并恢复电脑原状"
                        : activeFailedStep
                          ? "安装暂停：请决定如何处理当前小状况"
                          : "第三步：正在自动安装并校验组件…"}
                    </h2>
                    <p className="mt-0.5 text-xs text-slate-600">
                      {state.summary?.rolledBack
                        ? "所有新建文件与配置备份均已还原，没有留下任何半成品。"
                        : activeFailedStep
                          ? "不用担心！已有配置毫发无损，你可以重试这一步、跳过它继续装，或一键回滚退出。"
                          : "每一步都会经过哈希防损坏检查与配置备份保护，请稍等片刻。"}
                    </p>
                  </div>
                  <span
                    className="wizard-mono text-lg font-bold text-blue-600"
                    data-testid="install-progress-percent"
                  >
                    {state.progressPercent}%
                  </span>
                </div>

                <div
                  role="progressbar"
                  aria-valuenow={state.progressPercent}
                  aria-valuemin={0}
                  aria-valuemax={100}
                  data-testid="install-progress-bar"
                  className="mt-3 h-2.5 w-full overflow-hidden rounded-full bg-slate-100"
                >
                  <div
                    className={`h-full rounded-full transition-all duration-300 ${
                      activeFailedStep
                        ? "bg-amber-500"
                        : state.summary?.rolledBack
                          ? "bg-slate-400"
                          : "bg-gradient-to-r from-blue-600 to-indigo-600"
                    }`}
                    style={{ width: `${state.progressPercent}%` }}
                  />
                </div>
              </div>

              {/* Step Failure Recovery Panel (retry / skip / rollbackAbort) */}
              {activeFailedStep && !state.summary?.rolledBack && (
                <div
                  data-testid="step-failure-panel"
                  className="rounded-2xl border-2 border-rose-200 bg-rose-50/90 p-4 text-rose-950 shadow-sm"
                >
                  <div className="flex items-start gap-3">
                    <AlertTriangle className="mt-0.5 h-5 w-5 shrink-0 text-rose-600" />
                    <div className="min-w-0 flex-1 space-y-2">
                      <div>
                        <div className="text-sm font-bold">
                          步骤受阻：{activeFailedStep.title}
                        </div>
                        <p className="mt-0.5 text-xs text-rose-900">
                          大白话说明：{activeFailedStep.message}
                        </p>
                        {activeFailedStep.detail && (
                          <pre className="wizard-mono mt-1.5 overflow-x-auto rounded-lg bg-white/80 px-2.5 py-1.5 text-[11px] text-rose-800 ring-1 ring-rose-200/70">
                            {activeFailedStep.detail}
                          </pre>
                        )}
                      </div>

                      <div className="flex flex-wrap items-center gap-2.5 pt-1">
                        <button
                          type="button"
                          data-testid="btn-failure-retry"
                          disabled={state.resolvingFailure}
                          onClick={() => void handleFailureAction("retry")}
                          className="inline-flex items-center gap-1.5 rounded-xl bg-blue-600 px-3.5 py-2 text-xs font-semibold text-white shadow-xs hover:bg-blue-700 disabled:opacity-50"
                        >
                          <RotateCcw className="h-3.5 w-3.5" />
                          重试本步
                        </button>

                        <button
                          type="button"
                          data-testid="btn-failure-skip"
                          disabled={state.resolvingFailure}
                          onClick={() => void handleFailureAction("skip")}
                          className="inline-flex items-center gap-1.5 rounded-xl border border-amber-300 bg-amber-50 px-3.5 py-2 text-xs font-semibold text-amber-900 hover:bg-amber-100 disabled:opacity-50"
                        >
                          <SkipForward className="h-3.5 w-3.5" />
                          跳过继续
                        </button>

                        <button
                          type="button"
                          data-testid="btn-failure-rollback"
                          disabled={state.resolvingFailure}
                          onClick={() => void handleFailureAction("rollbackAbort")}
                          className="inline-flex items-center gap-1.5 rounded-xl border border-rose-300 bg-white px-3.5 py-2 text-xs font-semibold text-rose-800 hover:bg-rose-100 disabled:opacity-50"
                        >
                          <ShieldCheck className="h-3.5 w-3.5" />
                          回滚并退出
                        </button>
                      </div>
                    </div>
                  </div>
                </div>
              )}

              {/* Rollback Completed Banner */}
              {state.summary?.rolledBack && (
                <div
                  data-testid="rollback-complete-banner"
                  className="flex flex-wrap items-center justify-between gap-3 rounded-2xl border border-emerald-200 bg-emerald-50 p-4 text-xs text-emerald-900"
                >
                  <div className="flex items-center gap-2.5">
                    <ShieldCheck className="h-5 w-5 text-emerald-600" />
                    <div>
                      <div className="font-semibold">
                        安全回滚已完成，你的系统与 AI 客户端配置 100% 保持原样
                      </div>
                      <p className="text-emerald-800">
                        你可以返回上一步取消耗时的联网组件，或者切换为极简模式离线秒装。
                      </p>
                    </div>
                  </div>
                  <button
                    type="button"
                    data-testid="btn-after-rollback-step2"
                    onClick={() => dispatch({ type: "GO_TO_STEP", step: 2 })}
                    className="rounded-xl bg-emerald-600 px-3.5 py-2 font-semibold text-white hover:bg-emerald-700"
                  >
                    返回调整安装项
                  </button>
                </div>
              )}

              {/* Step List */}
              <div
                data-testid="install-step-list"
                className="rounded-2xl border border-slate-200 bg-white p-4 shadow-2xs"
              >
                <h3 className="mb-2.5 text-xs font-semibold tracking-wide text-slate-500 uppercase">
                  分步执行清单
                </h3>
                {state.steps.length === 0 ? (
                  <div className="flex items-center gap-2 py-4 text-xs text-slate-500">
                    <Loader2 className="h-4 w-4 animate-spin text-blue-600" />
                    <span>正在初始化安装队列与环境检查…</span>
                  </div>
                ) : (
                  <div className="space-y-2">
                    {state.steps.map((s) => (
                      <div
                        key={s.stepId}
                        data-testid={`progress-step-${s.stepId}`}
                        data-status={s.status}
                        className="flex items-center justify-between gap-3 rounded-xl border border-slate-100 bg-slate-50/70 px-3 py-2 text-xs"
                      >
                        <div className="min-w-0 flex-1">
                          <div className="font-semibold text-slate-800">{s.title}</div>
                          <div className="truncate text-slate-600">{s.message}</div>
                        </div>
                        {renderStepStatusBadge(s.status)}
                      </div>
                    ))}
                  </div>
                )}
              </div>

              {/* Plain-Language Explainable Logs */}
              <div className="rounded-2xl border border-slate-200 bg-slate-900 p-4 text-slate-100">
                <div className="mb-2 flex items-center justify-between text-xs">
                  <span className="font-semibold text-slate-300">
                    实时白话安装日志
                  </span>
                  <span className="text-[11px] text-slate-400">
                    共 {state.logs.length} 条记录
                  </span>
                </div>
                <div
                  data-testid="install-log-list"
                  className="wizard-mono max-h-36 space-y-1 overflow-y-auto text-[11px] leading-relaxed"
                >
                  {state.logs.map((entry) => (
                    <div
                      key={entry.id}
                      className={
                        entry.level === "error"
                          ? "text-rose-300"
                          : entry.level === "warn"
                            ? "text-amber-300"
                            : entry.level === "success"
                              ? "text-emerald-300"
                              : "text-slate-300"
                      }
                    >
                      <span className="text-slate-500">[{entry.time}]</span> {entry.text}
                    </div>
                  ))}
                </div>
              </div>
            </section>
          )}

          {/* ==================== STEP 4: FINISH & ONE-CLICK LAUNCH ==================== */}
          {state.step === 4 && (
            <section data-testid="wizard-step-4" className="space-y-4">
              {/* Celebration & Receipt Card */}
              <div
                data-testid="install-receipt"
                className="rounded-2xl border border-emerald-200 bg-gradient-to-br from-emerald-50/90 via-white to-blue-50/60 p-5 shadow-xs"
              >
                <div className="flex items-start gap-3">
                  <div className="flex h-10 w-10 shrink-0 items-center justify-center rounded-2xl bg-emerald-600 text-white shadow-xs">
                    <CheckCircle2 className="h-6 w-6" />
                  </div>
                  <div className="min-w-0 flex-1 space-y-1">
                    <div className="flex flex-wrap items-center gap-2">
                      <h2 className="text-lg font-bold text-slate-900">
                        安装大功告成！一切准备就绪
                      </h2>
                      <span className="rounded-full bg-emerald-100 px-2.5 py-0.5 text-xs font-semibold text-emerald-800">
                        {state.summary?.mode === "minimal"
                          ? "极简模式（零改动 AI 配置）"
                          : "开箱全能模式"}
                      </span>
                    </div>
                    <p className="text-xs text-slate-600">
                      {state.summary?.installedAtpExe ? (
                        <>
                          ATP 主程序已就位：
                          <span className="wizard-mono ml-1 rounded bg-slate-100 px-1.5 py-0.5 text-[11px] text-slate-800">
                            {state.summary.installedAtpExe}
                          </span>
                        </>
                      ) : (
                        "核心悬浮条与所选扩展组件已完成配置。"
                      )}
                    </p>
                  </div>
                </div>

                {/* Harness Registration Receipt Rows */}
                {state.summary && state.summary.harnessOutcomes.length > 0 && (
                  <div className="mt-3.5 space-y-1.5 border-t border-emerald-200/60 pt-3 text-xs">
                    <div className="font-semibold text-slate-700">
                      AI 客户端配置与备份回执：
                    </div>
                    {state.summary.harnessOutcomes.map((out) => (
                      <div
                        key={out.harness}
                        className="flex flex-wrap items-center justify-between gap-2 rounded-lg bg-white/80 px-3 py-1.5 ring-1 ring-slate-200/70"
                      >
                        <div>
                          <span className="font-semibold text-slate-800">
                            {HARNESS_DISPLAY_NAME[out.harness]}
                          </span>
                          <span className="ml-2 text-slate-600">{out.message}</span>
                        </div>
                        {out.backupPath && (
                          <span className="wizard-mono text-[11px] text-slate-500">
                            已备份: {out.backupPath}
                          </span>
                        )}
                      </div>
                    ))}
                  </div>
                )}

                {/* Warnings (e.g. skipped optional step) */}
                {state.summary && state.summary.warnings.length > 0 && (
                  <div className="mt-3 rounded-xl bg-amber-50 px-3 py-2 text-xs text-amber-900 ring-1 ring-amber-200">
                    {state.summary.warnings.map((w, i) => (
                      <div key={i}>提示：{w}</div>
                    ))}
                  </div>
                )}
              </div>

              {/* Full Mode DSH Bundle Path + Copy Guide */}
              {(state.summary?.mode === "full" || Boolean(dshBundlePath)) && (
                <div
                  data-testid="dsh-bundle-card"
                  className="rounded-2xl border border-blue-200 bg-white p-4 shadow-2xs"
                >
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="text-sm font-semibold text-slate-900">
                      DeepSeek Harness 专属扩展包（Bundle）路径
                    </div>
                    <span className="rounded-full bg-blue-50 px-2.5 py-0.5 text-[11px] font-medium text-blue-700">
                      可在 DSH「Plugins → Add plugin」直接添加
                    </span>
                  </div>
                  <p className="mt-1 text-xs text-slate-600">
                    为了保护你的个人工作台配置，专业软件插件已打包在下方独立目录。打开 DSH 后进入左侧{" "}
                    <strong className="text-slate-900">「Plugins → Add plugin」</strong>
                    ，粘贴该路径即可一键启用！
                  </p>
                  <div className="mt-2.5 flex items-center gap-2">
                    <code
                      data-testid="dsh-bundle-path"
                      className="wizard-mono flex-1 overflow-x-auto rounded-xl border border-slate-200 bg-slate-50 px-3 py-2 text-xs text-slate-800 select-all"
                    >
                      {dshBundlePath ??
                        "C:\\Users\\Public\\AppData\\Local\\AnythingToPrompt\\dsh-bundles\\atp-ecosystem-mcp"}
                    </code>
                    <button
                      type="button"
                      data-testid="btn-copy-dsh-bundle"
                      onClick={() =>
                        void handleCopyBundlePath(
                          dshBundlePath ??
                            "C:\\Users\\Public\\AppData\\Local\\AnythingToPrompt\\dsh-bundles\\atp-ecosystem-mcp",
                        )
                      }
                      className="inline-flex shrink-0 items-center gap-1.5 rounded-xl bg-blue-600 px-3.5 py-2 text-xs font-semibold text-white hover:bg-blue-700"
                    >
                      <Copy className="h-3.5 w-3.5" />
                      {state.copiedBundlePath ? "已复制路径！" : "一键复制路径"}
                    </button>
                  </div>
                </div>
              )}

              {/* Default-Checked Finish Actions */}
              <div className="space-y-2.5 rounded-2xl border border-slate-200 bg-white p-4 shadow-2xs">
                <div className="text-sm font-semibold text-slate-900">
                  完成后立即为你执行（默认已勾选）：
                </div>

                <label
                  data-testid="label-open-dsh-login"
                  className="flex cursor-pointer items-start gap-2.5 rounded-xl border border-slate-200 bg-slate-50/60 p-3 text-xs hover:border-blue-300"
                >
                  <input
                    type="checkbox"
                    data-testid="chk-open-dsh-login"
                    checked={state.openDshLoginOnFinish}
                    onChange={(e) =>
                      dispatch({
                        type: "SET_OPEN_DSH_ON_FINISH",
                        value: e.target.checked,
                      })
                    }
                    className="mt-0.5 h-4 w-4 rounded border-slate-300 text-blue-600"
                  />
                  <div className="space-y-0.5">
                    <div className="font-semibold text-slate-900">
                      立即打开 DeepSeek Harness 登录/工作台页面（
                      <span className="wizard-mono text-blue-700">
                        {DEFAULT_DSH_LOGIN_URL}
                      </span>
                      {dshLoginUrl !== DEFAULT_DSH_LOGIN_URL ? ` · ${dshLoginUrl}` : ""}
                      ）
                    </div>
                    <p className="text-slate-600">
                      在浏览器或本地工作台登录账号后，就能立刻开始和 AI 对话协作。
                    </p>
                  </div>
                </label>

                <label
                  data-testid="label-launch-atp"
                  className="flex cursor-pointer items-start gap-2.5 rounded-xl border border-slate-200 bg-slate-50/60 p-3 text-xs hover:border-blue-300"
                >
                  <input
                    type="checkbox"
                    data-testid="chk-launch-atp"
                    checked={state.launchAtpOnFinish}
                    onChange={(e) =>
                      dispatch({
                        type: "SET_LAUNCH_ATP_ON_FINISH",
                        value: e.target.checked,
                      })
                    }
                    className="mt-0.5 h-4 w-4 rounded border-slate-300 text-blue-600"
                  />
                  <div className="space-y-0.5">
                    <div className="font-semibold text-slate-900">
                      启动 ATP 并展示双击/按住{" "}
                      <kbd className="wizard-mono rounded border border-slate-300 bg-white px-1.5 py-0.5 text-[11px]">
                        Ctrl
                      </kbd>{" "}
                      交互引导
                    </div>
                    <p className="text-slate-600">
                      在桌面边缘轻轻停靠，平时不挡视线，需要时一秒唤出。
                    </p>
                  </div>
                </label>
              </div>

              {/* Ctrl Gesture Quick Guide */}
              {state.launchAtpOnFinish && (
                <div
                  data-testid="atp-gesture-guide"
                  className="grid grid-cols-1 gap-3 rounded-2xl border border-indigo-200 bg-indigo-50/70 p-4 text-xs sm:grid-cols-2"
                >
                  <div className="flex items-start gap-2.5">
                    <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-xl bg-indigo-600 text-white">
                      <Zap className="h-4 w-4" />
                    </div>
                    <div>
                      <div className="font-bold text-indigo-950">
                        手势一：双击{" "}
                        <kbd className="wizard-mono rounded bg-white px-1.5 py-0.5 text-[11px] text-indigo-800 ring-1 ring-indigo-200">
                          Ctrl
                        </kbd>{" "}
                        唤出/收起提问条
                      </div>
                      <p className="mt-0.5 leading-relaxed text-indigo-900/85">
                        在任何软件里连按两下键盘左下角的 Ctrl 键，悬浮提问框立刻弹出，打字回车即可发给 AI。
                      </p>
                    </div>
                  </div>

                  <div className="flex items-start gap-2.5">
                    <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-xl bg-blue-600 text-white">
                      <MousePointerClick className="h-4 w-4" />
                    </div>
                    <div>
                      <div className="font-bold text-indigo-950">
                        手势二：按住{" "}
                        <kbd className="wizard-mono rounded bg-white px-1.5 py-0.5 text-[11px] text-indigo-800 ring-1 ring-indigo-200">
                          Ctrl
                        </kbd>{" "}
                        点选屏幕任意内容
                      </div>
                      <p className="mt-0.5 leading-relaxed text-indigo-900/85">
                        按住 Ctrl 不放，用鼠标点一下 Excel 区域、Word 段落或 SOLIDWORKS 特征，自动变成带编号胶囊塞进提问框！
                      </p>
                    </div>
                  </div>
                </div>
              )}

              {state.finishLaunched && (
                <div
                  data-testid="finish-launched-banner"
                  className="rounded-xl bg-emerald-600 px-4 py-2.5 text-center text-xs font-semibold text-white shadow-xs"
                >
                  已为你启动所选服务！现在试试双击或按住 Ctrl 开启高效桌面 AI 之旅吧。
                </div>
              )}
            </section>
          )}
        </div>
      </main>

      {/* Bottom Sticky Navigation Footer */}
      <footer className="border-t border-slate-200/80 bg-white/95 px-6 py-3.5 backdrop-blur">
        <div className="mx-auto flex max-w-4xl items-center justify-between gap-4">
          <div className="text-xs text-slate-500">
            {state.step === 1 && (
              <span>
                当前已选：
                <strong className="ml-1 text-slate-800">
                  {state.mode === "full" ? "开箱全能模式（推荐）" : "极简模式（零改动 AI 配置）"}
                </strong>
              </span>
            )}
            {state.step === 2 && (
              <span>
                将安装{" "}
                <strong className="text-slate-800">
                  {state.selectedComponents.length}
                </strong>{" "}
                个组件 · 关联{" "}
                <strong className="text-slate-800">
                  {state.mode === "minimal" ? 0 : state.selectedHarnesses.length}
                </strong>{" "}
                个 AI 客户端
              </span>
            )}
            {state.step === 3 && (
              <span>
                {activeFailedStep
                  ? "等待你在上方选择：重试本步 / 跳过继续 / 回滚并退出"
                  : state.installing
                    ? "安装执行中，请勿直接关闭电源…"
                    : "操作已结束"}
              </span>
            )}
            {state.step === 4 && (
              <span>感谢使用 Anything-to-Prompt · 随时可重跑向导增减插件</span>
            )}
          </div>

          <div className="flex items-center gap-2.5">
            {state.step === 1 && (
              <button
                type="button"
                data-testid="btn-next-to-step2"
                onClick={() => dispatch({ type: "GO_TO_STEP", step: 2 })}
                className="inline-flex items-center gap-1.5 rounded-xl bg-blue-600 px-5 py-2 text-sm font-semibold text-white shadow-xs hover:bg-blue-700"
              >
                下一步：检查电脑环境
                <ChevronRight className="h-4 w-4" />
              </button>
            )}

            {state.step === 2 && (
              <>
                <button
                  type="button"
                  data-testid="btn-back-to-step1"
                  onClick={() => dispatch({ type: "GO_TO_STEP", step: 1 })}
                  className="rounded-xl border border-slate-200 bg-white px-4 py-2 text-xs font-semibold text-slate-700 hover:bg-slate-50"
                >
                  上一步
                </button>
                <button
                  type="button"
                  data-testid="btn-start-install"
                  onClick={() => void handleStartInstall()}
                  className="inline-flex items-center gap-1.5 rounded-xl bg-blue-600 px-5 py-2 text-sm font-semibold text-white shadow-xs hover:bg-blue-700"
                >
                  <Rocket className="h-4 w-4" />
                  开始一键安装
                </button>
              </>
            )}

            {state.step === 4 && (
              <button
                type="button"
                data-testid="btn-finish-launch"
                onClick={() => void handleFinishLaunch()}
                className="inline-flex items-center gap-1.5 rounded-xl bg-emerald-600 px-5 py-2 text-sm font-semibold text-white shadow-xs hover:bg-emerald-700"
              >
                <Rocket className="h-4 w-4" />
                {state.finishLaunched ? "已起飞 · 再次执行" : "完成并一键起飞"}
              </button>
            )}
          </div>
        </div>
      </footer>
    </div>
  );
}
