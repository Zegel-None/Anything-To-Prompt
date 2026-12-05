//! Anything-to-Prompt Setup Wizard core library and Tauri IPC command wiring.

pub mod backup;
pub mod harness_config;
pub mod installer;
pub mod manifest;
pub mod types;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Condvar, Mutex};

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use tauri::Emitter;

use crate::harness_config::{
    HarnessRegistrationOptions, HarnessTargetRoots, StatefulHarnessSession,
};
use crate::installer::{
    build_atp_companion_command, execute_install_plan, launch_atp_companion, launch_dsh_login,
    uninstall_atp, validate_login_url, ComponentBackend, HarnessRegistrar, InstallerPaths,
    ProgressSink, SystemComponentBackend, DEFAULT_DSH_LOGIN_URL,
};
use crate::manifest::{builtin_component_catalog, detect_host_environment_default};
use crate::types::{
    ComponentDescriptor, HarnessId, HarnessRegOutcome, HostEnvironmentReport, InstallPlanRequest,
    InstallProgressEvent, InstallSummary, McpServerSpec, StepFailureAction,
};

/// Real-time Tauri event channel name consumed by `apps/setup-wizard/ui/src/wizardBridge.ts`.
pub const INSTALL_PROGRESS_EVENT: &str = "wizard://install-progress";

/// Folder picker target kind matching frontend `wizard_pick_directory({ kind })`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DirectoryPickKind {
    InstallDir,
    OfflineBundleDir,
}

impl DirectoryPickKind {
    pub fn dialog_prompt(self) -> &'static str {
        match self {
            DirectoryPickKind::InstallDir => "请选择 Anything-to-Prompt 核心程序安装目录",
            DirectoryPickKind::OfflineBundleDir => "请选择 Anything-to-Prompt 离线扩展包目录",
        }
    }
}

/// Thin adapter bridging `harness_config::StatefulHarnessSession` to `installer::HarnessRegistrar`.
///
/// Stages harness configurations during the `register-harnesses` step, backfills `dsh_bundle_path`
/// onto `InstallSummary`, commits on clean completion, and rolls back on failure or abort.
#[derive(Debug)]
pub struct WizardHarnessRegistrar {
    session: StatefulHarnessSession,
    staged_dsh_bundle_path: Option<String>,
}

impl WizardHarnessRegistrar {
    pub fn new(session: StatefulHarnessSession) -> Self {
        Self {
            session,
            staged_dsh_bundle_path: None,
        }
    }

    pub fn from_roots(roots: HarnessTargetRoots, run_dsh_cli_validation: bool) -> Self {
        let options = HarnessRegistrationOptions {
            dsh_skills: Vec::new(),
            run_dsh_cli_validation,
        };
        Self::new(StatefulHarnessSession::new(roots, options))
    }

    pub fn try_default() -> Result<Self> {
        let roots = HarnessTargetRoots::resolve_default()?;
        Ok(Self::from_roots(roots, true))
    }

    pub fn staged_dsh_bundle_path(&self) -> Option<&str> {
        self.staged_dsh_bundle_path.as_deref()
    }

    /// Finalizes the underlying `StatefulHarnessSession` once `execute_install_plan` finishes:
    /// backfills `dsh_bundle_path` and commits when `summary.ok && !summary.rolled_back`,
    /// otherwise rolls back any uncommitted staged configuration changes.
    pub fn finalize_summary(&mut self, summary: &mut InstallSummary) -> Result<()> {
        if summary.ok && !summary.rolled_back {
            if summary.dsh_bundle_path.is_none() {
                summary.dsh_bundle_path = self.staged_dsh_bundle_path.clone().or_else(|| {
                    summary
                        .harness_outcomes
                        .iter()
                        .find(|o| o.harness == HarnessId::Dsh)
                        .and_then(|o| o.bundle_path.clone())
                });
            }
            self.session.commit();
            Ok(())
        } else {
            summary.dsh_bundle_path = None;
            self.staged_dsh_bundle_path = None;
            self.session.rollback()
        }
    }
}

impl HarnessRegistrar for WizardHarnessRegistrar {
    fn register_harnesses(
        &mut self,
        harnesses: &[HarnessId],
        mcp_specs: &[McpServerSpec],
        wps_skills_dir: Option<&Path>,
    ) -> Result<Vec<HarnessRegOutcome>> {
        let outcomes = self
            .session
            .stage_harnesses(harnesses, mcp_specs, wps_skills_dir)?;
        self.staged_dsh_bundle_path = outcomes
            .iter()
            .find(|o| o.harness == HarnessId::Dsh)
            .and_then(|o| o.bundle_path.clone());
        Ok(outcomes)
    }

    fn rollback_harnesses(&mut self) -> Result<()> {
        self.staged_dsh_bundle_path = None;
        self.session.rollback()
    }
}

#[derive(Debug, Default)]
struct FailureGateInner {
    install_running: bool,
    paused_step_id: Option<String>,
    pending_decision: Option<StepFailureAction>,
}

/// Thread-safe synchronization coordinator pausing `wizard_start_install` on step failure until
/// the user dispatches `Retry`, `Skip`, or `RollbackAbort` via `wizard_resolve_step_failure`.
#[derive(Debug, Default)]
pub struct WizardRuntimeState {
    gate: Mutex<FailureGateInner>,
    cv: Condvar,
}

struct ActiveInstallGuard<'a> {
    state: &'a WizardRuntimeState,
}

impl Drop for ActiveInstallGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.state.gate.lock() {
            guard.install_running = false;
            guard.paused_step_id = None;
            guard.pending_decision = None;
            self.state.cv.notify_all();
        }
    }
}

impl WizardRuntimeState {
    pub fn new() -> Self {
        Self::default()
    }

    fn begin_install(&self) -> Result<ActiveInstallGuard<'_>> {
        let mut guard = self
            .gate
            .lock()
            .map_err(|_| anyhow!("安装向导内部状态锁异常"))?;
        if guard.install_running {
            bail!("已有正在执行的安装任务，请等待当前流程处理完成");
        }
        guard.install_running = true;
        guard.paused_step_id = None;
        guard.pending_decision = None;
        Ok(ActiveInstallGuard { state: self })
    }

    /// Parks the background installer worker thread when `step_id` fails until `resolve_failure`
    /// supplies a `StepFailureAction`.
    pub fn wait_for_step_decision(&self, step_id: &str) -> StepFailureAction {
        let Ok(mut guard) = self.gate.lock() else {
            return StepFailureAction::RollbackAbort;
        };
        guard.paused_step_id = Some(step_id.to_string());
        guard.pending_decision = None;
        self.cv.notify_all();

        while guard.pending_decision.is_none() && guard.install_running {
            guard = match self.cv.wait(guard) {
                Ok(g) => g,
                Err(_) => return StepFailureAction::RollbackAbort,
            };
        }

        let decision = guard
            .pending_decision
            .take()
            .unwrap_or(StepFailureAction::RollbackAbort);
        guard.paused_step_id = None;
        decision
    }

    /// Returns the currently paused `step_id`, if the installer thread is waiting on a failure decision.
    pub fn paused_step_id(&self) -> Option<String> {
        self.gate
            .lock()
            .ok()
            .and_then(|g| g.paused_step_id.clone())
    }

    /// Supplies `Retry | Skip | RollbackAbort` to wake the paused installer worker thread.
    pub fn resolve_failure(&self, step_id: &str, action: StepFailureAction) -> Result<()> {
        let trimmed = step_id.trim();
        if trimmed.is_empty() {
            bail!("步骤标识 stepId 不能为空");
        }
        let mut guard = self
            .gate
            .lock()
            .map_err(|_| anyhow!("安装向导内部状态锁异常"))?;
        let Some(active_step) = guard.paused_step_id.as_deref() else {
            bail!("当前没有处于暂停等待处理的失败安装步骤");
        };
        if active_step != trimmed {
            bail!(
                "待处理失败步骤不匹配：当前暂停在 `{active_step}`，收到 `{trimmed}`"
            );
        }
        guard.pending_decision = Some(action);
        self.cv.notify_all();
        Ok(())
    }
}

/// Runs an installation plan with `WizardRuntimeState` pause/resume coordination and `WizardHarnessRegistrar`.
pub fn run_coordinated_install(
    state: &WizardRuntimeState,
    plan: InstallPlanRequest,
    paths: InstallerPaths,
    backend: &mut dyn ComponentBackend,
    mut registrar: Option<&mut WizardHarnessRegistrar>,
    sink: &mut dyn ProgressSink,
) -> Result<InstallSummary> {
    let _install_guard = state.begin_install()?;

    let mut summary = {
        let reg_trait: Option<&mut (dyn HarnessRegistrar + '_)> = match registrar.as_deref_mut() {
            Some(r) => Some(r),
            None => None,
        };
        execute_install_plan(plan, paths, backend, reg_trait, sink, |failed_ev| {
            state.wait_for_step_decision(&failed_ev.step_id)
        })?
    };

    if let Some(reg) = registrar {
        reg.finalize_summary(&mut summary)?;
    }

    Ok(summary)
}

/// Validates parameters and invokes post-install finish actions (`launch_dsh_login` / `launch_atp_companion`).
pub fn execute_finish_launch_with<FDsh, FAtp>(
    open_dsh_login: bool,
    dsh_login_url: &str,
    launch_atp: bool,
    installed_atp_exe: Option<&str>,
    default_atp_bin_dir: Option<&Path>,
    mut run_dsh: FDsh,
    mut run_atp: FAtp,
) -> Result<()>
where
    FDsh: FnMut(&str) -> Result<()>,
    FAtp: FnMut(&Path) -> Result<()>,
{
    if open_dsh_login {
        let candidate_url = if dsh_login_url.trim().is_empty() {
            DEFAULT_DSH_LOGIN_URL
        } else {
            dsh_login_url.trim()
        };
        let validated_url = validate_login_url(candidate_url)?;
        run_dsh(validated_url)?;
    }

    if launch_atp {
        let exe_path = installed_atp_exe
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .or_else(|| default_atp_bin_dir.map(|dir| dir.join("anything-to-prompt.exe")))
            .ok_or_else(|| anyhow!("未找到已安装的 ATP 主程序路径，无法自动启动悬浮条"))?;

        let (validated_exe, _) = build_atp_companion_command(&exe_path)?;
        run_atp(&validated_exe)?;
    }

    Ok(())
}

fn pick_native_directory_blocking(kind: DirectoryPickKind) -> Result<Option<String>> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let script = r#"
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
Add-Type -AssemblyName System.Windows.Forms
[System.Windows.Forms.Application]::EnableVisualStyles()
$dlg = New-Object System.Windows.Forms.FolderBrowserDialog
$dlg.Description = $env:ATP_WIZARD_PICK_DESC
$dlg.ShowNewFolderButton = $true
if ($env:ATP_WIZARD_PICK_INIT -and (Test-Path -LiteralPath $env:ATP_WIZARD_PICK_INIT)) {
    $dlg.SelectedPath = $env:ATP_WIZARD_PICK_INIT
}
$owner = New-Object System.Windows.Forms.Form
$owner.TopMost = $true
$owner.StartPosition = [System.Windows.Forms.FormStartPosition]::CenterScreen
$owner.Width = 0
$owner.Height = 0
$owner.ShowInTaskbar = $false
$res = $dlg.ShowDialog($owner)
$owner.Dispose()
if ($res -eq [System.Windows.Forms.DialogResult]::OK -and $dlg.SelectedPath) {
    [Console]::Out.Write($dlg.SelectedPath)
}
"#;

        let initial_dir = match kind {
            DirectoryPickKind::InstallDir => dirs::data_local_dir()
                .map(|d| d.join("AnythingToPrompt"))
                .unwrap_or_default(),
            DirectoryPickKind::OfflineBundleDir => dirs::download_dir().unwrap_or_default(),
        };

        let output = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Sta",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                script,
            ])
            .env("ATP_WIZARD_PICK_DESC", kind.dialog_prompt())
            .env("ATP_WIZARD_PICK_INIT", initial_dir)
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .context("无法启动 Windows 原生文件夹选择框")?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            bail!("文件夹选择框返回异常: {stderr}");
        }

        let selected = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if selected.is_empty() {
            Ok(None)
        } else {
            Ok(Some(selected))
        }
    }

    #[cfg(not(windows))]
    {
        let _ = kind;
        Ok(None)
    }
}

#[tauri::command]
async fn wizard_detect_environment() -> Result<HostEnvironmentReport, String> {
    tauri::async_runtime::spawn_blocking(detect_host_environment_default)
        .await
        .map_err(|err| format!("环境检测任务执行异常: {err}"))
}

#[tauri::command]
fn wizard_list_components() -> Vec<ComponentDescriptor> {
    builtin_component_catalog()
}

#[tauri::command]
async fn wizard_pick_directory(kind: DirectoryPickKind) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || pick_native_directory_blocking(kind))
        .await
        .map_err(|err| format!("目录选择任务异常: {err}"))?
        .map_err(|err| format!("{err:#}"))
}

#[tauri::command]
async fn wizard_start_install(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<WizardRuntimeState>>,
    plan: InstallPlanRequest,
) -> Result<InstallSummary, String> {
    let runtime = Arc::clone(&*state);
    tauri::async_runtime::spawn_blocking(move || -> Result<InstallSummary> {
        let paths = InstallerPaths::resolve_default()?;
        let mut backend = SystemComponentBackend::new();
        let mut registrar = if plan.mode == crate::types::InstallMode::Full
            && !plan.selected_harnesses.is_empty()
        {
            Some(WizardHarnessRegistrar::try_default()?)
        } else {
            None
        };
        let mut emit_sink = |event: InstallProgressEvent| {
            let _ = app.emit(INSTALL_PROGRESS_EVENT, &event);
        };

        run_coordinated_install(
            &runtime,
            plan,
            paths,
            &mut backend,
            registrar.as_mut(),
            &mut emit_sink,
        )
    })
    .await
    .map_err(|err| format!("安装后台线程异常退出: {err}"))?
    .map_err(|err| format!("{err:#}"))
}

#[tauri::command]
fn wizard_resolve_step_failure(
    state: tauri::State<'_, Arc<WizardRuntimeState>>,
    step_id: String,
    action: StepFailureAction,
) -> Result<Option<InstallSummary>, String> {
    state
        .resolve_failure(&step_id, action)
        .map(|()| None)
        .map_err(|err| format!("{err:#}"))
}

#[tauri::command]
async fn wizard_finish_launch(
    open_dsh_login: bool,
    dsh_login_url: String,
    launch_atp: bool,
    installed_atp_exe: Option<String>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || -> Result<()> {
        let default_bin = InstallerPaths::resolve_default()
            .ok()
            .map(|p| p.atp_bin_dir);
        execute_finish_launch_with(
            open_dsh_login,
            &dsh_login_url,
            launch_atp,
            installed_atp_exe.as_deref(),
            default_bin.as_deref(),
            |url| launch_dsh_login(Some(url)).map(|_| ()),
            launch_atp_companion,
        )
    })
    .await
    .map_err(|err| format!("完成页启动任务异常: {err}"))?
    .map_err(|err| format!("{err:#}"))
}

/// Optional headless CLI entry point (`--version` / `--headless-uninstall`) invoked before starting WebView.
pub fn try_handle_cli_args<I>(args: I) -> Result<bool>
where
    I: IntoIterator<Item = String>,
{
    let collected: Vec<String> = args.into_iter().skip(1).collect();
    if collected.iter().any(|a| a == "--version" || a == "-V") {
        println!("atp-setup-wizard {}", env!("CARGO_PKG_VERSION"));
        return Ok(true);
    }
    if collected.iter().any(|a| a == "--headless-uninstall") {
        let remove_mcp_deps = collected.iter().any(|a| a == "--purge-mcp-deps");
        let paths = InstallerPaths::resolve_default()?;
        let _ = uninstall_atp(&paths, remove_mcp_deps, None)?;
        return Ok(true);
    }
    Ok(false)
}

pub fn run() {
    if let Ok(true) = try_handle_cli_args(std::env::args()) {
        return;
    }

    tauri::Builder::default()
        .manage(Arc::new(WizardRuntimeState::new()))
        .invoke_handler(tauri::generate_handler![
            wizard_detect_environment,
            wizard_list_components,
            wizard_pick_directory,
            wizard_start_install,
            wizard_resolve_step_failure,
            wizard_finish_launch,
        ])
        .run(tauri::generate_context!())
        .expect("error while running ATP Setup Wizard");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::installer::{ComponentInstallContext, ComponentInstallOutput, NetworkRetryPolicy};
    use crate::types::{ComponentId, InstallMode, StepStatus};
    use std::collections::BTreeMap;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::thread;
    use std::time::Duration;

    static LIB_TEST_SEQ: AtomicU64 = AtomicU64::new(1);

    struct TempWizardSandbox {
        root: PathBuf,
    }

    impl TempWizardSandbox {
        fn new(label: &str) -> Self {
            let seq = LIB_TEST_SEQ.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!(
                "atp-wizard-lib-{label}-{}-{seq}",
                std::process::id()
            ));
            fs::create_dir_all(&root).expect("create temp wizard sandbox");
            Self { root }
        }

        fn installer_paths(&self) -> InstallerPaths {
            let bundled = self.root.join("bundled").join("anything-to-prompt.exe");
            if let Some(parent) = bundled.parent() {
                fs::create_dir_all(parent).expect("create bundled dir");
            }
            fs::write(&bundled, b"mock-atp-release-exe").expect("seed bundled exe");

            InstallerPaths {
                atp_bin_dir: self.root.join("install-bin"),
                mcp_deps_dir: self.root.join("mcp-deps"),
                ui_profiles_dirs: vec![self.root.join("ui-profiles")],
                shortcut_dir: Some(self.root.join("desktop")),
                scripts_dir: None,
                bundled_atp_exe: Some(bundled),
                dsh_login_url: DEFAULT_DSH_LOGIN_URL.to_string(),
                retry_policy: NetworkRetryPolicy {
                    timeout_ms: 1_000,
                    max_retries: 0,
                    backoff_ms: 0,
                },
            }
        }

        fn harness_roots(&self) -> HarnessTargetRoots {
            let home = self.root.join("mock-home");
            let dsh_home = home.join(".dsh");
            let local_app_data = self.root.join("mock-localappdata");
            fs::create_dir_all(&home).expect("create mock home");
            fs::create_dir_all(dsh_home.join("profiles").join("web"))
                .expect("create mock dsh web profile");
            fs::create_dir_all(&local_app_data).expect("create mock localappdata");
            HarnessTargetRoots::new(home, dsh_home, local_app_data)
        }
    }

    impl Drop for TempWizardSandbox {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    struct FlakyComponentBackend {
        remaining_failures: BTreeMap<ComponentId, usize>,
    }

    impl FlakyComponentBackend {
        fn new() -> Self {
            Self {
                remaining_failures: BTreeMap::new(),
            }
        }

        fn fail_component(&mut self, component: ComponentId, times: usize) {
            self.remaining_failures.insert(component, times);
        }
    }

    impl ComponentBackend for FlakyComponentBackend {
        fn install_component(
            &mut self,
            ctx: &ComponentInstallContext<'_>,
        ) -> Result<ComponentInstallOutput> {
            if let Some(rem) = self.remaining_failures.get_mut(&ctx.component) {
                if *rem > 0 {
                    *rem -= 1;
                    bail!("模拟步骤失败: {:?}", ctx.component);
                }
            }

            if ctx.component == ComponentId::AtpCore {
                fs::create_dir_all(&ctx.paths.atp_bin_dir)?;
                let exe = ctx.paths.atp_bin_dir.join("anything-to-prompt.exe");
                fs::write(&exe, b"installed-atp-binary")?;
                return Ok(ComponentInstallOutput {
                    installed_exe: Some(exe.clone()),
                    created_paths: vec![exe],
                    replaced_backup: None,
                    used_offline_bundle: false,
                    detail: "installed atpCore".to_string(),
                    warnings: Vec::new(),
                });
            }

            let comp_dir = ctx
                .paths
                .mcp_deps_dir
                .join(crate::manifest::component_slug(ctx.component));
            fs::create_dir_all(&comp_dir)?;
            let marker = comp_dir.join("ready.txt");
            fs::write(&marker, b"ready")?;
            Ok(ComponentInstallOutput {
                installed_exe: None,
                created_paths: vec![comp_dir],
                replaced_backup: None,
                used_offline_bundle: false,
                detail: format!("installed {:?}", ctx.component),
                warnings: Vec::new(),
            })
        }
    }

    #[test]
    fn thin_harness_registrar_commits_dsh_bundle_path_and_preserves_dsh_web_profile() {
        let sandbox = TempWizardSandbox::new("registrar-commit");
        let paths = sandbox.installer_paths();
        let roots = sandbox.harness_roots();

        // Seed simulated ~/.dsh/profiles/web files including @local/dsh-donegate to verify zero touch.
        let web_pkg = roots
            .dsh_home_dir
            .join("profiles")
            .join("web")
            .join("package.json");
        let web_patch = roots
            .dsh_home_dir
            .join("profiles")
            .join("web")
            .join("cordis.patch.yml");
        let web_pkg_orig = r#"{"name":"dsh-web-profile","dependencies":{"@local/dsh-donegate":"0.4.0"}}"#;
        let web_patch_orig = "plugins:\n  '@local/dsh-donegate': {}\n";
        fs::write(&web_pkg, web_pkg_orig).expect("seed web package.json");
        fs::write(&web_patch, web_patch_orig).expect("seed web cordis.patch.yml");

        let state = WizardRuntimeState::new();
        let mut backend = FlakyComponentBackend::new();
        let mut registrar = WizardHarnessRegistrar::from_roots(roots.clone(), false);
        let mut events = Vec::new();

        let plan = InstallPlanRequest {
            mode: InstallMode::Full,
            selected_components: vec![ComponentId::AtpCore, ComponentId::CuaDriver],
            selected_harnesses: vec![HarnessId::Dsh, HarnessId::Antigravity],
            install_dir: None,
            offline_bundle_dir: None,
            create_shortcut: false,
            open_dsh_login_on_finish: true,
            launch_atp_on_finish: true,
        };

        let summary = run_coordinated_install(
            &state,
            plan,
            paths,
            &mut backend,
            Some(&mut registrar),
            &mut events,
        )
        .expect("coordinated install succeeds");

        assert!(summary.ok);
        assert!(!summary.rolled_back);
        let bundle_path = summary
            .dsh_bundle_path
            .as_deref()
            .expect("dsh_bundle_path populated in InstallSummary");
        assert!(Path::new(bundle_path).join("cordis.patch.yml").is_file());
        assert!(roots.antigravity_mcp_config_path().is_file());

        // Verify simulated ~/.dsh/profiles/web was strictly untouched!
        assert_eq!(fs::read_to_string(&web_pkg).unwrap(), web_pkg_orig);
        assert_eq!(fs::read_to_string(&web_patch).unwrap(), web_patch_orig);
    }

    #[test]
    fn failure_condvar_wakes_on_retry_and_rolls_back_cleanly_on_abort() {
        let sandbox = TempWizardSandbox::new("condvar-retry-rollback");
        let paths = sandbox.installer_paths();
        let roots = sandbox.harness_roots();

        // Seed existing Antigravity config to verify rollback restores exact bytes on abort.
        let agy_cfg = roots.antigravity_mcp_config_path();
        fs::create_dir_all(agy_cfg.parent().unwrap()).expect("create agy parent");
        let original_agy = "{\n  \"mcpServers\": {\n    \"existing\": {\n      \"command\": \"node\"\n    }\n  }\n}\n";
        fs::write(&agy_cfg, original_agy).expect("seed agy config");

        let state = Arc::new(WizardRuntimeState::new());

        // Part A: CuaDriver fails once -> resolver thread sends Retry -> OfficeMcp fails -> resolver sends RollbackAbort!
        let mut backend = FlakyComponentBackend::new();
        backend.fail_component(ComponentId::CuaDriver, 1);
        backend.fail_component(ComponentId::OfficeMcp, 3);

        let state_for_resolver = Arc::clone(&state);
        let resolver_handle = thread::spawn(move || {
            // 1. Wait until `install-cua-driver` pauses, verify wrong stepId is rejected, then send Retry.
            let step1 = loop {
                if let Some(s) = state_for_resolver.paused_step_id() {
                    break s;
                }
                thread::sleep(Duration::from_millis(5));
            };
            assert_eq!(step1, "install-cua-driver");
            assert!(
                state_for_resolver
                    .resolve_failure("wrong-step", StepFailureAction::Retry)
                    .is_err()
            );
            state_for_resolver
                .resolve_failure(&step1, StepFailureAction::Retry)
                .expect("resolve retry");

            // 2. Wait until `install-office-mcp` pauses, then send RollbackAbort.
            let step2 = loop {
                if let Some(s) = state_for_resolver.paused_step_id() {
                    if s != step1 {
                        break s;
                    }
                }
                thread::sleep(Duration::from_millis(5));
            };
            assert_eq!(step2, "install-office-mcp");
            state_for_resolver
                .resolve_failure(&step2, StepFailureAction::RollbackAbort)
                .expect("resolve rollback abort");
        });

        let mut registrar = WizardHarnessRegistrar::from_roots(roots, false);
        let mut emitted = Vec::new();
        let plan = InstallPlanRequest {
            mode: InstallMode::Full,
            selected_components: vec![
                ComponentId::AtpCore,
                ComponentId::CuaDriver,
                ComponentId::OfficeMcp,
            ],
            selected_harnesses: vec![HarnessId::Dsh, HarnessId::Antigravity],
            install_dir: None,
            offline_bundle_dir: None,
            create_shortcut: true,
            open_dsh_login_on_finish: false,
            launch_atp_on_finish: false,
        };

        let summary = run_coordinated_install(
            &state,
            plan,
            paths.clone(),
            &mut backend,
            Some(&mut registrar),
            &mut emitted,
        )
        .expect("coordinated rollback completes");

        resolver_handle.join().expect("resolver thread finishes");

        assert!(!summary.ok);
        assert!(summary.rolled_back);
        assert!(summary.dsh_bundle_path.is_none());
        assert!(summary.installed_atp_exe.is_none());
        assert!(!paths.atp_bin_dir.join("anything-to-prompt.exe").exists());
        assert!(!paths.mcp_deps_dir.join("cua-driver").exists());
        assert_eq!(fs::read_to_string(&agy_cfg).unwrap(), original_agy);
        assert!(
            emitted
                .iter()
                .any(|e| e.step_id == "install-cua-driver" && e.status == StepStatus::Success),
            "cua-driver should have succeeded after Retry before office-mcp triggered RollbackAbort"
        );
    }

    #[test]
    fn finish_launch_validates_urls_and_executable_paths_without_spawning_real_processes() {
        let sandbox = TempWizardSandbox::new("finish-launch");
        let fake_exe = sandbox.root.join("anything-to-prompt.exe");
        fs::write(&fake_exe, b"fake-atp-exe").expect("write fake exe");

        let mut opened_urls: Vec<String> = Vec::new();
        let mut launched_exes: Vec<PathBuf> = Vec::new();

        // 1. Valid URL + explicit installed_atp_exe -> both callbacks invoked
        execute_finish_launch_with(
            true,
            "http://127.0.0.1:3080",
            true,
            Some(&fake_exe.to_string_lossy()),
            None,
            |url| {
                opened_urls.push(url.to_string());
                Ok(())
            },
            |exe| {
                launched_exes.push(exe.to_path_buf());
                Ok(())
            },
        )
        .expect("valid finish launch succeeds");
        assert_eq!(opened_urls, vec!["http://127.0.0.1:3080".to_string()]);
        assert_eq!(launched_exes, vec![fake_exe.clone()]);

        // 2. Empty URL falls back to DEFAULT_DSH_LOGIN_URL; None exe falls back to default_atp_bin_dir
        opened_urls.clear();
        launched_exes.clear();
        execute_finish_launch_with(
            true,
            "   ",
            true,
            None,
            Some(&sandbox.root),
            |url| {
                opened_urls.push(url.to_string());
                Ok(())
            },
            |exe| {
                launched_exes.push(exe.to_path_buf());
                Ok(())
            },
        )
        .expect("fallback finish launch succeeds");
        assert_eq!(opened_urls, vec![DEFAULT_DSH_LOGIN_URL.to_string()]);
        assert_eq!(launched_exes, vec![fake_exe]);

        // 3. Protocol / shell injection URL is strictly blocked before invoking callback
        let bad_url_err = execute_finish_launch_with(
            true,
            "javascript:alert(1)",
            false,
            None,
            None,
            |_| panic!("must not invoke run_dsh on invalid scheme"),
            |_| Ok(()),
        )
        .unwrap_err();
        assert!(bad_url_err.to_string().contains("http://"));

        // 4. Missing executable path when launch_atp=true fails cleanly
        let missing_exe = sandbox.root.join("nonexistent-atp.exe");
        let missing_err = execute_finish_launch_with(
            false,
            "",
            true,
            Some(&missing_exe.to_string_lossy()),
            None,
            |_| Ok(()),
            |_| panic!("must not invoke run_atp when binary does not exist"),
        )
        .unwrap_err();
        assert!(missing_err.to_string().contains("未找到已安装的 ATP 主程序"));
    }
}
