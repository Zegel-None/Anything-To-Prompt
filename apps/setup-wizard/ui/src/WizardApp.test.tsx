import test from "node:test";
import assert from "node:assert/strict";
import * as React from "react";
import { renderToStaticMarkup } from "react-dom/server";
import WizardApp from "./WizardApp";
import {
  DEFAULT_COMPONENT_CATALOG,
  DEFAULT_DSH_LOGIN_URL,
  type HostEnvironmentReport,
  type InstallProgressEvent,
  type InstallSummary,
} from "./types";
import {
  WIZARD_TAURI_COMMANDS,
  WIZARD_TAURI_EVENTS,
  detectHostEnvironment,
  finishWizardLaunch,
  isTauriRuntime,
  listenInstallProgress,
  resolveWizardStepFailure,
  startWizardInstall,
  subscribeMockProgress,
  type WizardTauriGlobal,
} from "./wizardBridge";
import {
  buildInstallPlanRequest,
  createInitialWizardState,
  wizardReducer,
  type WizardState,
} from "./wizardState";

function renderWizard(state: WizardState): string {
  return renderToStaticMarkup(<WizardApp controlledState={state} />);
}

function withMockWindow(
  tauri: WizardTauriGlobal | undefined,
  fn: () => Promise<void> | void,
): Promise<void> {
  const g = globalThis as unknown as { window?: { __TAURI__?: WizardTauriGlobal } };
  const prev = g.window;
  if (tauri === undefined) {
    delete g.window;
  } else {
    g.window = { __TAURI__: tauri };
  }
  return Promise.resolve()
    .then(fn)
    .finally(() => {
      if (prev === undefined) {
        delete g.window;
      } else {
        g.window = prev;
      }
    });
}

const SAMPLE_REPORT: HostEnvironmentReport = {
  hasNode: true,
  hasNpm: true,
  hasPython: true,
  hasPywin32: false,
  hasUv: true,
  hasGit: true,
  hasMsOffice: true,
  hasWps: false,
  hasSolidworks: true,
  hasAutocad: true,
  detectedHarnesses: ["dsh", "antigravity", "codex"],
  recommendedComponents: ["atpCore", "dshDesktop", "cuaDriver", "officeMcp", "zegelSw"],
  notes: ["检测到 Office、SOLIDWORKS 与 AutoCAD，已自动点亮推荐插件。"],
};

test("4-step navigation renders Step 1 -> Step 2 -> Step 3 -> Step 4 cleanly", () => {
  let state = createInitialWizardState();
  assert.equal(state.step, 1);
  assert.equal(state.mode, "full");

  const step1Html = renderWizard(state);
  assert.match(step1Html, /data-testid="wizard-step-1"/);
  assert.match(step1Html, /data-testid="mode-card-full"[^>]*data-selected="true"/);
  assert.match(step1Html, /data-testid="mode-card-minimal"[^>]*data-selected="false"/);
  assert.match(step1Html, /开箱全能模式/);
  assert.match(step1Html, /极简模式/);

  // Load host report & advance to Step 2
  state = wizardReducer(state, {
    type: "ENV_LOADED",
    report: SAMPLE_REPORT,
    catalog: DEFAULT_COMPONENT_CATALOG,
  });
  state = wizardReducer(state, { type: "GO_TO_STEP", step: 2 });
  assert.equal(state.step, 2);

  const step2Html = renderWizard(state);
  assert.match(step2Html, /data-testid="wizard-step-2"/);
  assert.match(step2Html, /data-testid="probe-app-msOffice"[^>]*data-detected="true"/);
  assert.match(step2Html, /data-testid="probe-app-wps"[^>]*data-detected="false"/);
  assert.match(step2Html, /data-testid="probe-app-solidworks"[^>]*data-detected="true"/);
  assert.match(step2Html, /data-testid="probe-app-autocad"[^>]*data-detected="true"/);

  // Start installation -> Step 3
  state = wizardReducer(state, { type: "INSTALL_STARTED" });
  assert.equal(state.step, 3);
  state = wizardReducer(state, {
    type: "PROGRESS_EVENT",
    timestamp: "12:00:01",
    event: {
      stepId: "install-atpCore",
      title: "安装 Anything-to-Prompt 核心悬浮条",
      status: "running",
      percent: 35,
      message: "正在校验文件完整性…",
      detail: null,
      recoverable: true,
    },
  });

  const step3Html = renderWizard(state);
  assert.match(step3Html, /data-testid="wizard-step-3"/);
  assert.match(step3Html, /aria-valuenow="35"/);
  assert.match(step3Html, /安装 Anything-to-Prompt 核心悬浮条/);

  // Finish installation -> Step 4
  const summary: InstallSummary = {
    ok: true,
    mode: "full",
    installedAtpExe: "C:\\ATP\\bin\\anything-to-prompt.exe",
    dshBundlePath: "C:\\ATP\\dsh-bundles\\atp-ecosystem-mcp",
    dshLoginUrl: DEFAULT_DSH_LOGIN_URL,
    stepResults: [
      {
        stepId: "install-atpCore",
        title: "安装 Anything-to-Prompt 核心悬浮条",
        status: "success",
        percent: 100,
        message: "已完成",
        detail: null,
        recoverable: true,
      },
    ],
    harnessOutcomes: [
      {
        harness: "dsh",
        applied: true,
        backupPath: null,
        targetPath: "C:\\ATP\\dsh-bundles\\atp-ecosystem-mcp",
        bundlePath: "C:\\ATP\\dsh-bundles\\atp-ecosystem-mcp",
        message: "已生成独立 DSH 扩展包",
        warnings: [],
      },
    ],
    rolledBack: false,
    warnings: [],
  };

  state = wizardReducer(state, { type: "INSTALL_FINISHED", summary });
  assert.equal(state.step, 4);

  const step4Html = renderWizard(state);
  assert.match(step4Html, /data-testid="wizard-step-4"/);
  assert.match(step4Html, /data-testid="install-receipt"/);
});

test("Minimal vs Full mode default selections and Minimal zero-touch harness lock", () => {
  let state = createInitialWizardState();
  state = wizardReducer(state, {
    type: "ENV_LOADED",
    report: SAMPLE_REPORT,
    catalog: DEFAULT_COMPONENT_CATALOG,
  });

  // In Full mode: core trio + detected Office, SOLIDWORKS, AutoCAD are auto-checked; WPS is unchecked
  assert.deepEqual(state.selectedComponents, [
    "atpCore",
    "dshDesktop",
    "cuaDriver",
    "officeMcp",
    "zegelSw",
    "autoCadMcp",
  ]);
  assert.deepEqual(state.selectedHarnesses, ["dsh", "antigravity", "codex"]);

  // Switch to Minimal mode: strictly only atpCore, 0 harnesses, locked against toggles
  state = wizardReducer(state, { type: "SET_MODE", mode: "minimal" });
  state = wizardReducer(state, { type: "GO_TO_STEP", step: 2 });
  assert.deepEqual(state.selectedComponents, ["atpCore"]);
  assert.deepEqual(state.selectedHarnesses, []);

  // Attempting to toggle optional components or harnesses in Minimal mode is a strict no-op
  const afterAttempt = wizardReducer(
    wizardReducer(state, { type: "TOGGLE_COMPONENT", id: "officeMcp" }),
    { type: "TOGGLE_HARNESS", id: "antigravity" },
  );
  assert.deepEqual(afterAttempt.selectedComponents, ["atpCore"]);
  assert.deepEqual(afterAttempt.selectedHarnesses, []);

  const plan = buildInstallPlanRequest(afterAttempt);
  assert.equal(plan.mode, "minimal");
  assert.deepEqual(plan.selectedComponents, ["atpCore"]);
  assert.deepEqual(plan.selectedHarnesses, []);
  for (const key of Object.keys(plan)) {
    assert.ok(!key.includes("_"), `plan key must be camelCase: ${key}`);
  }

  const minimalStep2Html = renderWizard(afterAttempt);
  assert.match(minimalStep2Html, /data-testid="minimal-zero-touch-lock"/);
  assert.match(minimalStep2Html, /不改动任何 AI 客户端配置/);
  assert.match(
    minimalStep2Html,
    /data-testid="harness-item-dsh"[^>]*data-selected="false"/,
  );
  assert.match(
    minimalStep2Html,
    /data-testid="component-item-officeMcp"[^>]*data-selected="false"/,
  );

  // Switching back to Full restores smart recommendations
  const backToFull = wizardReducer(afterAttempt, { type: "SET_MODE", mode: "full" });
  assert.ok(backToFull.selectedComponents.includes("officeMcp"));
  assert.ok(backToFull.selectedComponents.includes("zegelSw"));
  assert.ok(backToFull.selectedHarnesses.includes("dsh"));
});

test("Step 3 failure recovery supports retry, skip, and rollbackAbort without hanging", async () => {
  // 1. Verify Step 3 failed step UI renders retry / skip / rollbackAbort buttons
  let state = createInitialWizardState({ step: 3, installing: true });
  const failedEvent: InstallProgressEvent = {
    stepId: "install-cuaDriver",
    title: "安装 cua-driver 桌面视觉操控底座",
    status: "failed",
    percent: 45,
    message: "网络连接超时，未修改任何现有配置",
    detail: "ETIMEDOUT",
    recoverable: true,
  };
  state = wizardReducer(state, {
    type: "PROGRESS_EVENT",
    event: failedEvent,
    timestamp: "12:10:00",
  });
  assert.equal(state.activeFailedStepId, "install-cuaDriver");

  const failHtml = renderWizard(state);
  assert.match(failHtml, /data-testid="step-failure-panel"/);
  assert.match(failHtml, /data-testid="btn-failure-retry"/);
  assert.match(failHtml, /data-testid="btn-failure-skip"/);
  assert.match(failHtml, /data-testid="btn-failure-rollback"/);

  // 2. End-to-end Preview Mock install with failure -> RETRY -> completes to Step 4
  const retryEvents: InstallProgressEvent[] = [];
  const unsubRetry = subscribeMockProgress((ev) => {
    retryEvents.push(ev);
    if (ev.status === "failed") {
      queueMicrotask(() => {
        void resolveWizardStepFailure(ev.stepId, "retry");
      });
    }
  });
  try {
    const plan = buildInstallPlanRequest(createInitialWizardState());
    const retrySummary = await startWizardInstall(plan, {
      simulateFailureOnce: true,
      stepDelayMs: 0,
    });
    assert.equal(retrySummary.ok, true);
    assert.equal(retrySummary.rolledBack, false);
    assert.ok(retryEvents.some((e) => e.status === "failed"));
    assert.ok(retrySummary.stepResults.every((s) => s.status === "success"));
  } finally {
    unsubRetry();
  }

  // 3. End-to-end Preview Mock install with failure -> SKIP -> completes remaining steps with warning
  const unsubSkip = subscribeMockProgress((ev) => {
    if (ev.status === "failed") {
      queueMicrotask(() => {
        void resolveWizardStepFailure(ev.stepId, "skip");
      });
    }
  });
  try {
    const plan = buildInstallPlanRequest(createInitialWizardState());
    const skipSummary = await startWizardInstall(plan, {
      simulateFailureOnce: true,
      stepDelayMs: 0,
    });
    assert.equal(skipSummary.ok, true);
    assert.ok(skipSummary.stepResults.some((s) => s.status === "skipped"));
    assert.ok(skipSummary.warnings.length > 0);

    const afterSkipState = wizardReducer(state, {
      type: "INSTALL_FINISHED",
      summary: skipSummary,
    });
    assert.equal(afterSkipState.step, 4);
  } finally {
    unsubSkip();
  }

  // 4. End-to-end Preview Mock install with failure -> ROLLBACK_ABORT -> safe rollback banner
  const unsubRollback = subscribeMockProgress((ev) => {
    if (ev.status === "failed") {
      queueMicrotask(() => {
        void resolveWizardStepFailure(ev.stepId, "rollbackAbort");
      });
    }
  });
  try {
    const plan = buildInstallPlanRequest(createInitialWizardState());
    const rbSummary = await startWizardInstall(plan, {
      simulateFailureOnce: true,
      stepDelayMs: 0,
    });
    assert.equal(rbSummary.ok, false);
    assert.equal(rbSummary.rolledBack, true);

    const rbState = wizardReducer(state, {
      type: "INSTALL_FINISHED",
      summary: rbSummary,
    });
    assert.equal(rbState.step, 3);
    assert.equal(rbState.installing, false);
    const rbHtml = renderWizard(rbState);
    assert.match(rbHtml, /data-testid="rollback-complete-banner"/);
  } finally {
    unsubRollback();
  }
});

test("Step 4 finish screen defaults both checkboxes to checked and displays DSH Bundle path + Ctrl guide", async () => {
  const initial = createInitialWizardState();
  assert.equal(initial.openDshLoginOnFinish, true);
  assert.equal(initial.launchAtpOnFinish, true);

  const bundlePath =
    "C:\\Users\\Demo\\AppData\\Local\\AnythingToPrompt\\dsh-bundles\\atp-ecosystem-mcp";
  const summary: InstallSummary = {
    ok: true,
    mode: "full",
    installedAtpExe:
      "C:\\Users\\Demo\\AppData\\Local\\AnythingToPrompt\\bin\\anything-to-prompt.exe",
    dshBundlePath: bundlePath,
    dshLoginUrl: "http://127.0.0.1:3080",
    stepResults: [],
    harnessOutcomes: [
      {
        harness: "dsh",
        applied: true,
        backupPath: null,
        targetPath: bundlePath,
        bundlePath,
        message: "独立扩展包已就绪",
        warnings: [],
      },
      {
        harness: "antigravity",
        applied: true,
        backupPath: "C:\\Users\\Demo\\.gemini\\antigravity\\mcp_config.json.bak-1",
        targetPath: "C:\\Users\\Demo\\.gemini\\antigravity\\mcp_config.json",
        bundlePath: null,
        message: "已自动备份并写入",
        warnings: [],
      },
    ],
    rolledBack: false,
    warnings: [],
  };

  const step4State = wizardReducer(initial, { type: "INSTALL_FINISHED", summary });
  assert.equal(step4State.step, 4);

  const html = renderWizard(step4State);
  // Both checkboxes rendered as checked by default
  assert.match(html, /data-testid="chk-open-dsh-login"[^>]*checked=""/);
  assert.match(html, /http:\/\/127\.0\.0\.1:3080/);
  assert.match(html, /data-testid="chk-launch-atp"[^>]*checked=""/);
  // DSH Bundle absolute path + Plugins -> Add plugin guidance + copy button
  assert.match(html, /data-testid="dsh-bundle-card"/);
  assert.ok(html.includes(bundlePath), "must display full DSH bundle path");
  assert.match(html, /Plugins → Add plugin/);
  assert.match(html, /data-testid="btn-copy-dsh-bundle"/);
  // Ctrl double-tap & hold interactive guide
  assert.match(html, /data-testid="atp-gesture-guide"/);
  assert.match(html, /双击/);
  assert.match(html, /按住/);
  assert.match(html, /Ctrl/);

  // Verify Tauri IPC bridge contract calls exact command names and camelCase payloads
  const invoked: { cmd: string; args?: Record<string, unknown> }[] = [];
  let registeredEventName = "";

  await withMockWindow(
    {
      core: {
        invoke: async <T = unknown>(
          cmd: string,
          args?: Record<string, unknown>,
        ): Promise<T> => {
          invoked.push({ cmd, args });
          if (cmd === WIZARD_TAURI_COMMANDS.DETECT_ENV) {
            return SAMPLE_REPORT as unknown as T;
          }
          return null as unknown as T;
        },
      },
      event: {
        listen: async (event) => {
          registeredEventName = event;
          return () => {};
        },
      },
    },
    async () => {
      assert.equal(isTauriRuntime(), true);
      const env = await detectHostEnvironment();
      assert.equal(env.hasSolidworks, true);
      const unsub = await listenInstallProgress(() => {});
      unsub();
      assert.equal(registeredEventName, WIZARD_TAURI_EVENTS.INSTALL_PROGRESS);

      await finishWizardLaunch({
        openDshLogin: step4State.openDshLoginOnFinish,
        dshLoginUrl: summary.dshLoginUrl,
        launchAtp: step4State.launchAtpOnFinish,
        installedAtpExe: summary.installedAtpExe,
      });
    },
  );

  assert.equal(invoked[0]?.cmd, "wizard_detect_environment");
  assert.deepEqual(invoked[1], {
    cmd: "wizard_finish_launch",
    args: {
      openDshLogin: true,
      dshLoginUrl: "http://127.0.0.1:3080",
      launchAtp: true,
      installedAtpExe:
        "C:\\Users\\Demo\\AppData\\Local\\AnythingToPrompt\\bin\\anything-to-prompt.exe",
    },
  });
});
