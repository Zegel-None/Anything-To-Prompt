//! Step-based dual-mode installation orchestrator, progress event emission, failure recovery, and uninstaller.

use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::manifest::{
    component_descriptor, component_provides_mcp, component_slug, mcp_specs_for_components,
    read_sidecar_sha256, resolve_install_order, verify_file_sha256,
};
use crate::types::{
    ComponentId, HarnessId, HarnessRegOutcome, InstallMode, InstallPlanRequest,
    InstallProgressEvent, InstallSummary, McpServerSpec, StepFailureAction, StepStatus,
};

/// Default DeepSeek Harness local workbench / login URL shown on the finish screen.
pub const DEFAULT_DSH_LOGIN_URL: &str = "http://127.0.0.1:3080";

/// Network timeout and transient retry configuration for online downloads and script steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkRetryPolicy {
    pub timeout_ms: u64,
    pub max_retries: u32,
    pub backoff_ms: u64,
}

impl Default for NetworkRetryPolicy {
    fn default() -> Self {
        Self {
            timeout_ms: 30_000,
            max_retries: 2,
            backoff_ms: 300,
        }
    }
}

/// Injectable filesystem layout for the installer so unit tests run strictly in temporary directories.
#[derive(Debug, Clone)]
pub struct InstallerPaths {
    pub atp_bin_dir: PathBuf,
    pub mcp_deps_dir: PathBuf,
    pub ui_profiles_dirs: Vec<PathBuf>,
    pub shortcut_dir: Option<PathBuf>,
    pub scripts_dir: Option<PathBuf>,
    pub bundled_atp_exe: Option<PathBuf>,
    pub dsh_login_url: String,
    pub retry_policy: NetworkRetryPolicy,
}

impl InstallerPaths {
    /// Resolves default production paths on Windows without touching any files on disk.
    pub fn resolve_default() -> Result<Self> {
        let local_app_data = dirs::data_local_dir()
            .ok_or_else(|| anyhow!("无法解析本机 LOCALAPPDATA 目录，请显式指定安装路径"))?;
        let atp_root = local_app_data.join("AnythingToPrompt");
        let atp_bin_dir = atp_root.join("bin");
        let mcp_deps_dir = atp_root.join("mcp-deps");

        let mut ui_profiles_dirs = vec![
            atp_root.join("ui-profiles"),
            local_app_data
                .join("io.anythingtoprompt.desktop")
                .join("ui-profiles"),
        ];
        if let Some(roaming) = dirs::data_dir() {
            ui_profiles_dirs.push(roaming.join("AnythingToPrompt").join("ui-profiles"));
            ui_profiles_dirs.push(
                roaming
                    .join("io.anythingtoprompt.desktop")
                    .join("ui-profiles"),
            );
        }

        let shortcut_dir = dirs::desktop_dir();

        let (bundled_atp_exe, scripts_dir) = resolve_adjacent_bundle_paths();

        Ok(Self {
            atp_bin_dir,
            mcp_deps_dir,
            ui_profiles_dirs,
            shortcut_dir,
            scripts_dir,
            bundled_atp_exe,
            dsh_login_url: DEFAULT_DSH_LOGIN_URL.to_string(),
            retry_policy: NetworkRetryPolicy::default(),
        })
    }

    /// Applies overrides from `InstallPlanRequest` (such as custom `install_dir`).
    pub fn with_plan_overrides(&self, plan: &InstallPlanRequest) -> Self {
        let mut cloned = self.clone();
        if let Some(custom_dir) = &plan.install_dir {
            let trimmed = custom_dir.trim();
            if !trimmed.is_empty() {
                cloned.atp_bin_dir = PathBuf::from(trimmed);
            }
        }
        cloned
    }
}

fn resolve_adjacent_bundle_paths() -> (Option<PathBuf>, Option<PathBuf>) {
    let Ok(exe_path) = std::env::current_exe() else {
        return (None, None);
    };
    let Some(exe_dir) = exe_path.parent() else {
        return (None, None);
    };

    let exe_candidates = [
        exe_dir.join("anything-to-prompt.exe"),
        exe_dir.join("resources").join("anything-to-prompt.exe"),
    ];
    let bundled_exe = exe_candidates.into_iter().find(|p| p.is_file());

    let script_candidates = [
        exe_dir.join("scripts").join("setup-modules"),
        exe_dir
            .join("resources")
            .join("scripts")
            .join("setup-modules"),
    ];
    let scripts_dir = script_candidates.into_iter().find(|p| p.is_dir());

    (bundled_exe, scripts_dir)
}

/// Sink for receiving real-time `InstallProgressEvent` updates during installation.
pub trait ProgressSink {
    fn emit(&mut self, event: InstallProgressEvent);
}

impl ProgressSink for () {
    fn emit(&mut self, _event: InstallProgressEvent) {}
}

impl ProgressSink for Vec<InstallProgressEvent> {
    fn emit(&mut self, event: InstallProgressEvent) {
        self.push(event);
    }
}

impl<F> ProgressSink for F
where
    F: FnMut(InstallProgressEvent),
{
    fn emit(&mut self, event: InstallProgressEvent) {
        self(event);
    }
}

/// Decoupled Harness configuration registration adapter (implemented by `m6-bundle` over `harness_config.rs`).
pub trait HarnessRegistrar {
    fn register_harnesses(
        &mut self,
        harnesses: &[HarnessId],
        mcp_specs: &[McpServerSpec],
        wps_skills_dir: Option<&Path>,
    ) -> Result<Vec<HarnessRegOutcome>>;

    fn rollback_harnesses(&mut self) -> Result<()> {
        Ok(())
    }
}

/// No-op Harness registrar used when Harness registration is disabled or omitted.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopHarnessRegistrar;

impl HarnessRegistrar for NoopHarnessRegistrar {
    fn register_harnesses(
        &mut self,
        _harnesses: &[HarnessId],
        _mcp_specs: &[McpServerSpec],
        _wps_skills_dir: Option<&Path>,
    ) -> Result<Vec<HarnessRegOutcome>> {
        Ok(Vec::new())
    }
}

/// Execution context passed to `ComponentBackend::install_component`.
pub struct ComponentInstallContext<'a> {
    pub component: ComponentId,
    pub paths: &'a InstallerPaths,
    pub offline_bundle_dir: Option<&'a Path>,
    pub expected_sha256: Option<&'a str>,
}

/// Result returned by a single component installation step.
#[derive(Debug, Clone, Default)]
pub struct ComponentInstallOutput {
    pub installed_exe: Option<PathBuf>,
    pub created_paths: Vec<PathBuf>,
    pub replaced_backup: Option<(PathBuf, PathBuf)>,
    pub used_offline_bundle: bool,
    pub detail: String,
    pub warnings: Vec<String>,
}

/// Pluggable backend for installing individual ecosystem components.
pub trait ComponentBackend {
    fn install_component(
        &mut self,
        ctx: &ComponentInstallContext<'_>,
    ) -> Result<ComponentInstallOutput>;
}

/// Summary of poisoned `ui-profiles` cache cleanup.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UiProfilesCleanupReport {
    pub scanned_files: usize,
    pub removed_files: Vec<PathBuf>,
}

/// Scans candidate `ui-profiles` directories and removes corrupted JSON or legacy poisoned
/// `auto_wake_omniparser: true` profile files while leaving healthy profiles untouched.
pub fn clean_poisoned_ui_profiles(dirs: &[PathBuf]) -> Result<UiProfilesCleanupReport> {
    let mut report = UiProfilesCleanupReport::default();
    for dir in dirs {
        if !dir.is_dir() {
            continue;
        }
        let entries = fs::read_dir(dir)
            .with_context(|| format!("读取 ui-profiles 目录失败: {}", dir.display()))?;
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            if !path.is_file()
                || path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_none_or(|ext| !ext.eq_ignore_ascii_case("json"))
            {
                continue;
            }
            report.scanned_files += 1;
            let is_poisoned = match fs::read_to_string(&path) {
                Ok(raw) => match serde_json::from_str::<serde_json::Value>(&raw) {
                    Ok(serde_json::Value::Object(map)) => [
                        "auto_wake_omniparser",
                        "autoWakeOmniparser",
                        "force_omniparser",
                        "scheme_b_auto_wake",
                    ]
                    .iter()
                    .any(|key| map.get(*key).and_then(serde_json::Value::as_bool) == Some(true)),
                    _ => true,
                },
                Err(_) => true,
            };

            if is_poisoned {
                fs::remove_file(&path)
                    .with_context(|| format!("清理异常 ui-profile 失败: {}", path.display()))?;
                report.removed_files.push(path);
            }
        }
    }
    Ok(report)
}

/// Downloads a remote artifact over HTTP(S) with timeout, transient retries, and immediate SHA256 tamper blocking.
pub fn download_file_with_retry(
    url: &str,
    dest: &Path,
    expected_sha256: Option<&str>,
    policy: &NetworkRetryPolicy,
) -> Result<String> {
    let validated_url = validate_login_url(url)?;
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("创建下载目录失败: {}", parent.display()))?;
    }

    let timeout = Duration::from_millis(policy.timeout_ms.max(500));
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(timeout)
        .timeout_read(timeout)
        .timeout_write(timeout)
        .build();

    let total_attempts = policy.max_retries.saturating_add(1);
    let mut last_net_err: Option<anyhow::Error> = None;

    for attempt in 1..=total_attempts {
        match agent.get(validated_url).call() {
            Ok(resp) => {
                let mut reader = resp.into_reader();
                let tmp_path = dest.with_extension("part");
                let mut out_file = fs::File::create(&tmp_path)
                    .with_context(|| format!("创建临时下载文件失败: {}", tmp_path.display()))?;
                if let Err(io_err) = std::io::copy(&mut reader, &mut out_file) {
                    let _ = fs::remove_file(&tmp_path);
                    last_net_err = Some(anyhow!(
                        "下载流读取中断 (第 {attempt}/{total_attempts} 次): {io_err}"
                    ));
                } else {
                    out_file.flush()?;
                    drop(out_file);

                    if let Some(expected) = expected_sha256 {
                        if let Err(hash_err) = verify_file_sha256(&tmp_path, expected) {
                            let _ = fs::remove_file(&tmp_path);
                            // Integrity/tamper failure must block immediately without retrying!
                            return Err(hash_err);
                        }
                    }

                    let sha = crate::manifest::compute_file_sha256(&tmp_path)?;
                    fs::rename(&tmp_path, dest).or_else(|_| {
                        fs::copy(&tmp_path, dest)?;
                        fs::remove_file(&tmp_path)
                    })?;
                    return Ok(sha);
                }
            }
            Err(err) => {
                last_net_err = Some(anyhow!(
                    "网络请求失败或超时 (第 {attempt}/{total_attempts} 次): {err}"
                ));
            }
        }

        if attempt < total_attempts && policy.backoff_ms > 0 {
            thread::sleep(Duration::from_millis(policy.backoff_ms));
        }
    }

    Err(last_net_err.unwrap_or_else(|| anyhow!("下载失败: {validated_url}")))
}

fn copy_dir_recursive_verified(
    src_dir: &Path,
    dst_dir: &Path,
    created_paths: &mut Vec<PathBuf>,
) -> Result<()> {
    if !dst_dir.exists() {
        fs::create_dir_all(dst_dir)
            .with_context(|| format!("创建目标目录失败: {}", dst_dir.display()))?;
        created_paths.push(dst_dir.to_path_buf());
    }

    for entry in fs::read_dir(src_dir)
        .with_context(|| format!("读取离线包目录失败: {}", src_dir.display()))?
    {
        let entry = entry?;
        let src_path = entry.path();
        let file_name = entry.file_name();
        let name_str = file_name.to_string_lossy();
        if name_str.ends_with(".sha256") {
            continue;
        }
        let dst_path = dst_dir.join(&file_name);
        if src_path.is_dir() {
            copy_dir_recursive_verified(&src_path, &dst_path, created_paths)?;
        } else if src_path.is_file() {
            if let Some(expected_sidecar) = read_sidecar_sha256(&src_path)? {
                verify_file_sha256(&src_path, &expected_sidecar)?;
            }
            let existed = dst_path.exists();
            fs::copy(&src_path, &dst_path).with_context(|| {
                format!(
                    "复制离线组件文件失败: {} -> {}",
                    src_path.display(),
                    dst_path.display()
                )
            })?;
            if !existed {
                created_paths.push(dst_path);
            }
        }
    }
    Ok(())
}

fn clean_stale_old_binaries(bin_dir: &Path) {
    if let Ok(entries) = fs::read_dir(bin_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let lossy = name.to_string_lossy();
            if lossy.starts_with("anything-to-prompt.exe.old.")
                || lossy.starts_with("atp-codex-bridge.exe.old.")
            {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

/// Returns `true` iff `HKCU\Environment\CODEX_CLI_PATH` points to `atp-codex-bridge`.
pub fn should_clear_codex_cli_path(val: &str) -> bool {
    val.trim().to_ascii_lowercase().contains("atp-codex-bridge")
}

#[cfg(windows)]
fn clear_codex_bridge_env_if_ours(bin_dir: &Path) -> Option<String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let Ok(default_paths) = InstallerPaths::resolve_default() else {
        return None;
    };
    let same_real_bin = bin_dir
        .to_string_lossy()
        .eq_ignore_ascii_case(&default_paths.atp_bin_dir.to_string_lossy());
    if !same_real_bin {
        return None;
    }

    let query = Command::new("reg.exe")
        .args(["query", r"HKCU\Environment", "/v", "CODEX_CLI_PATH"])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    let Ok(out) = query else {
        return None;
    };
    if !out.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let val = stdout
        .lines()
        .find(|l| l.contains("CODEX_CLI_PATH"))
        .and_then(|l| {
            let parts: Vec<&str> = l.splitn(3, "REG_").collect();
            parts.get(1).and_then(|rest| rest.split_once(char::is_whitespace)).map(|(_, v)| v.trim())
        });
    let Some(cur_val) = val else {
        return None;
    };
    if !should_clear_codex_cli_path(cur_val) {
        return None;
    }

    match Command::new("reg.exe")
        .args(["delete", r"HKCU\Environment", "/v", "CODEX_CLI_PATH", "/f"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    {
        Ok(del_out) if del_out.status.success() => {
            let _ = Command::new("powershell.exe")
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    "Add-Type -Namespace Win32 -Name Native -MemberDefinition '[DllImport(\"user32.dll\",SetLastError=true,CharSet=CharSet::Auto)]public static extern IntPtr SendMessageTimeout(IntPtr hWnd,uint Msg,UIntPtr wParam,string lParam,uint fuFlags,uint uTimeout,out UIntPtr lpdwResult);'; $r=[UIntPtr]::Zero; [void][Win32.Native]::SendMessageTimeout([IntPtr]0xffff,0x001A,[UIntPtr]::Zero,'Environment',2,400,[ref]$r)",
                ])
                .creation_flags(CREATE_NO_WINDOW)
                .output();
            None
        }
        Ok(del_out) => Some(format!(
            "清理 HKCU\\Environment\\CODEX_CLI_PATH 提示: {}",
            String::from_utf8_lossy(&del_out.stderr).trim()
        )),
        Err(err) => Some(format!("清理 HKCU\\Environment\\CODEX_CLI_PATH 失败: {err}")),
    }
}

#[cfg(not(windows))]
fn clear_codex_bridge_env_if_ours(_bin_dir: &Path) -> Option<String> {
    None
}

/// Removes only `sidecars["anything-to-prompt-sync/desktop-bridge"]` from `~/.gemini/config/config.json`,
/// preserving all unrelated keys, plugins, and sibling sidecars using UTF-8 without BOM atomic write.
pub fn remove_atp_antigravity_sidecar_from_config_json(config_path: &Path) -> Result<bool> {
    if !config_path.is_file() {
        return Ok(false);
    }
    let raw = fs::read_to_string(config_path)
        .with_context(|| format!("读取 Antigravity config.json 失败: {}", config_path.display()))?;
    let trimmed = raw.strip_prefix('\u{FEFF}').unwrap_or(&raw);
    let mut root: serde_json::Value = serde_json::from_str(trimmed)
        .with_context(|| format!("解析 Antigravity config.json 失败: {}", config_path.display()))?;
    let Some(sidecars) = root.get_mut("sidecars").and_then(|v| v.as_object_mut()) else {
        return Ok(false);
    };
    if sidecars.remove("anything-to-prompt-sync/desktop-bridge").is_none() {
        return Ok(false);
    }
    let serialized = serde_json::to_string_pretty(&root)?;
    let tmp = config_path.with_extension(format!("tmp.{}", std::process::id()));
    fs::write(&tmp, format!("{serialized}\n").as_bytes())
        .with_context(|| format!("写入临时 config.json 失败: {}", tmp.display()))?;
    if let Err(err) = fs::rename(&tmp, config_path) {
        let _ = fs::remove_file(&tmp);
        return Err(err).with_context(|| {
            format!("替换 Antigravity config.json 失败: {}", config_path.display())
        });
    }
    Ok(true)
}

fn cleanup_atp_sync_plugins_on_uninstall(bin_dir: &Path) -> Vec<String> {
    let mut notes = Vec::new();
    let Ok(default_paths) = InstallerPaths::resolve_default() else {
        return notes;
    };
    if !bin_dir
        .to_string_lossy()
        .eq_ignore_ascii_case(&default_paths.atp_bin_dir.to_string_lossy())
    {
        return notes;
    }
    let Some(home) = dirs::home_dir() else {
        return notes;
    };
    let ag_cfg = home.join(".gemini").join("config").join("config.json");
    if let Err(err) = remove_atp_antigravity_sidecar_from_config_json(&ag_cfg) {
        notes.push(format!("清理 Antigravity sidecar 条目提示: {err}"));
    }
    for plugin_dir in [
        home.join(".gemini")
            .join("config")
            .join("plugins")
            .join("anything-to-prompt-sync"),
        home.join(".claude")
            .join("plugins")
            .join("anything-to-prompt-sync"),
        home.join(".codex")
            .join("plugins")
            .join("anything-to-prompt-sync"),
    ] {
        if plugin_dir.is_dir() {
            if let Err(err) = fs::remove_dir_all(&plugin_dir) {
                notes.push(format!(
                    "清理同步插件目录失败 ({}): {err}",
                    plugin_dir.display()
                ));
            }
        }
    }
    notes
}

/// Default production component installer supporting bundled binaries, verified offline bundles,
/// and modular PowerShell setup scripts (`scripts/setup-modules/*.ps1`) with retry & offline fallback.
#[derive(Debug, Default, Clone)]
pub struct SystemComponentBackend;

impl SystemComponentBackend {
    pub fn new() -> Self {
        Self
    }

    fn install_atp_core_from_file(
        source_exe: &Path,
        ctx: &ComponentInstallContext<'_>,
        used_offline: bool,
    ) -> Result<ComponentInstallOutput> {
        if let Some(expected) = ctx.expected_sha256 {
            verify_file_sha256(source_exe, expected)?;
        } else if let Some(sidecar_hash) = read_sidecar_sha256(source_exe)? {
            verify_file_sha256(source_exe, &sidecar_hash)?;
        }

        let mut created_paths = Vec::new();
        if !ctx.paths.atp_bin_dir.exists() {
            fs::create_dir_all(&ctx.paths.atp_bin_dir).with_context(|| {
                format!("创建安装目录失败: {}", ctx.paths.atp_bin_dir.display())
            })?;
            created_paths.push(ctx.paths.atp_bin_dir.clone());
        }
        clean_stale_old_binaries(&ctx.paths.atp_bin_dir);

        let dest_exe = ctx.paths.atp_bin_dir.join("anything-to-prompt.exe");
        let mut replaced_backup = None;
        let same_file = dest_exe.is_file()
            && dest_exe
                .canonicalize()
                .ok()
                .zip(source_exe.canonicalize().ok())
                .is_some_and(|(a, b)| a == b);

        if !same_file {
            if dest_exe.is_file() {
                let bak = ctx.paths.atp_bin_dir.join(format!(
                    "anything-to-prompt.exe.rollback-bak-{}",
                    std::process::id()
                ));
                fs::copy(&dest_exe, &bak)
                    .with_context(|| format!("备份既有主程序失败: {}", bak.display()))?;
                replaced_backup = Some((dest_exe.clone(), bak));
            } else {
                created_paths.push(dest_exe.clone());
            }
            fs::copy(source_exe, &dest_exe).with_context(|| {
                format!(
                    "复制 ATP 主程序失败: {} -> {}",
                    source_exe.display(),
                    dest_exe.display()
                )
            })?;
        }

        let mut warnings = Vec::new();
        if let Some(src_dir) = source_exe.parent() {
            let bridge_candidates = [
                src_dir.join("atp-codex-bridge.exe"),
                src_dir.join("resources").join("atp-codex-bridge.exe"),
            ];
            if let Some(src_bridge) = bridge_candidates.into_iter().find(|p| p.is_file()) {
                if let Some(sidecar_hash) = read_sidecar_sha256(&src_bridge)? {
                    verify_file_sha256(&src_bridge, &sidecar_hash)?;
                }
                let dest_bridge = ctx.paths.atp_bin_dir.join("atp-codex-bridge.exe");
                let same_bridge = dest_bridge.is_file()
                    && dest_bridge
                        .canonicalize()
                        .ok()
                        .zip(src_bridge.canonicalize().ok())
                        .is_some_and(|(a, b)| a == b);
                if !same_bridge {
                    let existed = dest_bridge.exists();
                    if let Err(copy_err) = fs::copy(&src_bridge, &dest_bridge) {
                        if existed {
                            let stale_bridge = ctx.paths.atp_bin_dir.join(format!(
                                "atp-codex-bridge.exe.old.{}",
                                std::process::id()
                            ));
                            if fs::rename(&dest_bridge, &stale_bridge).is_ok() {
                                if let Err(retry_err) = fs::copy(&src_bridge, &dest_bridge) {
                                    warnings.push(format!(
                                        "更新 atp-codex-bridge.exe 提示: {retry_err}"
                                    ));
                                }
                            } else {
                                warnings.push(format!(
                                    "更新 atp-codex-bridge.exe 被占用，已保留旧版本: {copy_err}"
                                ));
                            }
                        } else {
                            warnings.push(format!("复制 atp-codex-bridge.exe 提示: {copy_err}"));
                        }
                    } else if !existed {
                        created_paths.push(dest_bridge);
                    }
                }
            }
        }

        Ok(ComponentInstallOutput {
            installed_exe: Some(dest_exe.clone()),
            created_paths,
            replaced_backup,
            used_offline_bundle: used_offline,
            detail: format!("已安装核心程序至 {}", dest_exe.display()),
            warnings,
        })
    }

    fn try_install_component_offline(
        ctx: &ComponentInstallContext<'_>,
        offline_root: &Path,
    ) -> Result<Option<ComponentInstallOutput>> {
        let slug = component_slug(ctx.component);
        if ctx.component == ComponentId::AtpCore {
            let candidates = [
                offline_root.join(slug).join("anything-to-prompt.exe"),
                offline_root.join("anything-to-prompt.exe"),
            ];
            if let Some(exe) = candidates.into_iter().find(|p| p.is_file()) {
                return Self::install_atp_core_from_file(&exe, ctx, true).map(Some);
            }
            return Ok(None);
        }

        let src_dir = offline_root.join(slug);
        if !src_dir.is_dir() {
            return Ok(None);
        }

        let target_subdir_name = match ctx.component {
            ComponentId::AtpCore => unreachable!(),
            ComponentId::DshDesktop => "dsh-desktop",
            ComponentId::CuaDriver => "cua-driver",
            ComponentId::OfficeMcp => "office-mcp-bundle",
            ComponentId::WpsSkills => "wps-skills",
            ComponentId::ZegelSw => "zegel-sw-v2",
            ComponentId::AutoCadMcp => "autocad-mcp",
        };
        let dst_dir = ctx.paths.mcp_deps_dir.join(target_subdir_name);
        let mut created_paths = Vec::new();

        if let Some(expected) = ctx.expected_sha256 {
            let marker_archive = src_dir.join("bundle.tar");
            if marker_archive.is_file() {
                verify_file_sha256(&marker_archive, expected)?;
            }
        }

        copy_dir_recursive_verified(&src_dir, &dst_dir, &mut created_paths)?;

        Ok(Some(ComponentInstallOutput {
            installed_exe: None,
            created_paths,
            replaced_backup: None,
            used_offline_bundle: true,
            detail: format!("已从离线扩展包安装 {} -> {}", slug, dst_dir.display()),
            warnings: Vec::new(),
        }))
    }

    fn run_powershell_module(
        script_path: &Path,
        args: &[String],
        policy: &NetworkRetryPolicy,
    ) -> Result<String> {
        if !script_path.is_file() {
            bail!("未找到安装模块脚本: {}", script_path.display());
        }

        let shell = if super_which_pwsh() {
            "pwsh"
        } else {
            "powershell"
        };

        let total_attempts = policy.max_retries.saturating_add(1);
        let mut last_err = None;

        for attempt in 1..=total_attempts {
            let mut cmd = Command::new(shell);
            cmd.arg("-NoProfile")
                .arg("-NonInteractive")
                .arg("-ExecutionPolicy")
                .arg("Bypass")
                .arg("-File")
                .arg(script_path)
                .args(args);

            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                cmd.creation_flags(CREATE_NO_WINDOW);
            }

            match cmd.output() {
                Ok(out) if out.status.success() => {
                    return Ok(String::from_utf8_lossy(&out.stdout).trim().to_string());
                }
                Ok(out) => {
                    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    let detail = if !stderr.is_empty() { stderr } else { stdout };
                    last_err = Some(anyhow!(
                        "脚本执行失败 (第 {attempt}/{total_attempts} 次, exit={:?}): {}",
                        out.status.code(),
                        detail
                    ));
                }
                Err(io_err) => {
                    last_err = Some(anyhow!(
                        "无法启动 PowerShell (第 {attempt}/{total_attempts} 次): {io_err}"
                    ));
                }
            }

            if attempt < total_attempts && policy.backoff_ms > 0 {
                thread::sleep(Duration::from_millis(policy.backoff_ms));
            }
        }

        Err(last_err.unwrap_or_else(|| anyhow!("脚本执行失败: {}", script_path.display())))
    }
}

fn super_which_pwsh() -> bool {
    std::env::var_os("PATH").is_some_and(|paths| {
        std::env::split_paths(&paths).any(|dir| {
            dir.join(if cfg!(windows) { "pwsh.exe" } else { "pwsh" })
                .is_file()
        })
    })
}

impl ComponentBackend for SystemComponentBackend {
    fn install_component(
        &mut self,
        ctx: &ComponentInstallContext<'_>,
    ) -> Result<ComponentInstallOutput> {
        if ctx.component == ComponentId::AtpCore {
            if let Some(bundled) = &ctx.paths.bundled_atp_exe {
                if bundled.is_file() {
                    return Self::install_atp_core_from_file(bundled, ctx, false);
                }
            }
            if let Some(offline_dir) = ctx.offline_bundle_dir {
                if let Some(out) = Self::try_install_component_offline(ctx, offline_dir)? {
                    return Ok(out);
                }
            }
            if let Some(scripts_dir) = &ctx.paths.scripts_dir {
                let script = scripts_dir.join("install-atp-core.ps1");
                if script.is_file() {
                    let mut args = vec![
                        "-InstallDir".to_string(),
                        ctx.paths.atp_bin_dir.to_string_lossy().into_owned(),
                        "-SkipLaunch".to_string(),
                    ];
                    if let Some(sha) = ctx.expected_sha256 {
                        args.push("-ExpectedSha256".to_string());
                        args.push(sha.to_string());
                    }
                    let out =
                        Self::run_powershell_module(&script, &args, &ctx.paths.retry_policy)?;
                    let exe = ctx.paths.atp_bin_dir.join("anything-to-prompt.exe");
                    return Ok(ComponentInstallOutput {
                        installed_exe: Some(exe.clone()),
                        created_paths: vec![exe],
                        replaced_backup: None,
                        used_offline_bundle: false,
                        detail: out,
                        warnings: Vec::new(),
                    });
                }
            }
            bail!(
                "未找到 anything-to-prompt.exe 安装源（请提供安装包内置程序或指定离线包目录 offlineBundleDir）"
            );
        }

        // For non-AtpCore components: if offline_bundle_dir is explicitly provided and contains
        // a valid verified component folder, prefer deterministic offline installation first;
        // otherwise try online script and fall back to offline_bundle_dir if online fails.
        if let Some(offline_dir) = ctx.offline_bundle_dir {
            if let Some(out) = Self::try_install_component_offline(ctx, offline_dir)? {
                return Ok(out);
            }
        }

        let online_result: Result<ComponentInstallOutput> = (|| {
            let scripts_dir = ctx.paths.scripts_dir.as_ref().ok_or_else(|| {
                anyhow!(
                    "未配置在线安装脚本目录且离线包中未包含组件 {}",
                    component_slug(ctx.component)
                )
            })?;

            match ctx.component {
                ComponentId::AtpCore => unreachable!(),
                ComponentId::DshDesktop => {
                    bail!("当前环境未内置 DeepSeek Harness 安装载荷，请提供离线包或先行安装 DSH 桌面端")
                }
                ComponentId::CuaDriver => {
                    let script = scripts_dir.join("install-cua-driver.ps1");
                    let args = vec![
                        "-InstallDir".to_string(),
                        ctx.paths.mcp_deps_dir.to_string_lossy().into_owned(),
                    ];
                    let out =
                        Self::run_powershell_module(&script, &args, &ctx.paths.retry_policy)?;
                    Ok(ComponentInstallOutput {
                        installed_exe: None,
                        created_paths: vec![ctx.paths.mcp_deps_dir.join("cua-driver")],
                        replaced_backup: None,
                        used_offline_bundle: false,
                        detail: out,
                        warnings: Vec::new(),
                    })
                }
                ComponentId::OfficeMcp
                | ComponentId::WpsSkills
                | ComponentId::ZegelSw
                | ComponentId::AutoCadMcp => {
                    let script = scripts_dir.join("install-domain-mcps.ps1");
                    let comp_arg = match ctx.component {
                        ComponentId::OfficeMcp => "officeMcp",
                        ComponentId::WpsSkills => "wpsSkills",
                        ComponentId::ZegelSw => "zegelSw",
                        ComponentId::AutoCadMcp => "autoCadMcp",
                        _ => unreachable!(),
                    };
                    let args = vec![
                        "-Components".to_string(),
                        comp_arg.to_string(),
                        "-InstallDir".to_string(),
                        ctx.paths.mcp_deps_dir.to_string_lossy().into_owned(),
                        "-SkipSkills".to_string(),
                    ];
                    let out =
                        Self::run_powershell_module(&script, &args, &ctx.paths.retry_policy)?;
                    Ok(ComponentInstallOutput {
                        installed_exe: None,
                        created_paths: Vec::new(),
                        replaced_backup: None,
                        used_offline_bundle: false,
                        detail: out,
                        warnings: Vec::new(),
                    })
                }
            }
        })();

        match online_result {
            Ok(output) => Ok(output),
            Err(online_err) => {
                if let Some(offline_dir) = ctx.offline_bundle_dir {
                    if let Some(mut fallback_out) =
                        Self::try_install_component_offline(ctx, offline_dir)?
                    {
                        fallback_out.warnings.push(format!(
                            "组件 {} 在线安装失败，已自动降级至离线包: {online_err}",
                            component_slug(ctx.component)
                        ));
                        return Ok(fallback_out);
                    }
                }
                Err(online_err)
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PlannedStep {
    CleanupUiProfiles,
    InstallComponent(ComponentId),
    CreateShortcut,
    RegisterHarnesses,
}

impl PlannedStep {
    fn step_id(&self) -> String {
        match self {
            PlannedStep::CleanupUiProfiles => "cleanup-ui-profiles".to_string(),
            PlannedStep::InstallComponent(id) => format!("install-{}", component_slug(*id)),
            PlannedStep::CreateShortcut => "create-shortcut".to_string(),
            PlannedStep::RegisterHarnesses => "register-harnesses".to_string(),
        }
    }

    fn title(&self) -> String {
        match self {
            PlannedStep::CleanupUiProfiles => "清理旧版异常拾取缓存 (ui-profiles)".to_string(),
            PlannedStep::InstallComponent(id) => {
                format!("安装 {}", component_descriptor(*id).title)
            }
            PlannedStep::CreateShortcut => "创建桌面快捷启动入口".to_string(),
            PlannedStep::RegisterHarnesses => "生成并合并 AI 客户端 MCP 配置".to_string(),
        }
    }
}

/// Result of advancing an `InstallSession` until either all steps complete or a step pauses on failure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum SessionTurnResult {
    PausedOnFailure {
        failed_event: InstallProgressEvent,
        partial_summary: InstallSummary,
    },
    Completed {
        summary: InstallSummary,
    },
}

/// Resumable step-by-step installation state machine supporting `Retry`, `Skip`, and `RollbackAbort`.
#[derive(Debug)]
pub struct InstallSession {
    plan: InstallPlanRequest,
    paths: InstallerPaths,
    steps: Vec<PlannedStep>,
    current_idx: usize,
    paused_failure: Option<InstallProgressEvent>,
    installed_atp_exe: Option<PathBuf>,
    dsh_bundle_path: Option<String>,
    succeeded_components: BTreeSet<ComponentId>,
    step_results: Vec<InstallProgressEvent>,
    harness_outcomes: Vec<HarnessRegOutcome>,
    created_paths: Vec<PathBuf>,
    replaced_backups: Vec<(PathBuf, PathBuf)>,
    harnesses_registered: bool,
    rolled_back: bool,
    finished: bool,
    warnings: Vec<String>,
}

impl InstallSession {
    /// Constructs a new `InstallSession` enforcing strict `Minimal` vs `Full` mode boundaries.
    pub fn new(plan: InstallPlanRequest, base_paths: InstallerPaths) -> Self {
        let paths = base_paths.with_plan_overrides(&plan);
        let mut steps = Vec::new();

        match plan.mode {
            InstallMode::Minimal => {
                // Strict Minimal invariant: ONLY AtpCore + ui-profiles cleanup + optional shortcut.
                // Never schedules other components or Harness/MCP registration.
                steps.push(PlannedStep::InstallComponent(ComponentId::AtpCore));
                steps.push(PlannedStep::CleanupUiProfiles);
                if plan.create_shortcut {
                    steps.push(PlannedStep::CreateShortcut);
                }
            }
            InstallMode::Full => {
                steps.push(PlannedStep::CleanupUiProfiles);
                for comp in resolve_install_order(InstallMode::Full, &plan.selected_components) {
                    steps.push(PlannedStep::InstallComponent(comp));
                }
                if plan.create_shortcut {
                    steps.push(PlannedStep::CreateShortcut);
                }
                if !plan.selected_harnesses.is_empty() {
                    steps.push(PlannedStep::RegisterHarnesses);
                }
            }
        }

        Self {
            plan,
            paths,
            steps,
            current_idx: 0,
            paused_failure: None,
            installed_atp_exe: None,
            dsh_bundle_path: None,
            succeeded_components: BTreeSet::new(),
            step_results: Vec::new(),
            harness_outcomes: Vec::new(),
            created_paths: Vec::new(),
            replaced_backups: Vec::new(),
            harnesses_registered: false,
            rolled_back: false,
            finished: false,
            warnings: Vec::new(),
        }
    }

    pub fn is_paused(&self) -> bool {
        self.paused_failure.is_some()
    }

    pub fn is_finished(&self) -> bool {
        self.finished
    }

    fn percent_for_step(&self, idx: usize, done: bool) -> u8 {
        let total = self.steps.len().max(1);
        let num = if done { idx.saturating_add(1) } else { idx };
        let pct = (num.saturating_mul(100)) / total;
        pct.min(100) as u8
    }

    fn snapshot_summary(&self, ok: bool) -> InstallSummary {
        InstallSummary {
            ok,
            mode: self.plan.mode,
            installed_atp_exe: self
                .installed_atp_exe
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned()),
            dsh_bundle_path: self.dsh_bundle_path.clone(),
            dsh_login_url: self.paths.dsh_login_url.clone(),
            step_results: self.step_results.clone(),
            harness_outcomes: self.harness_outcomes.clone(),
            rolled_back: self.rolled_back,
            warnings: self.warnings.clone(),
        }
    }

    /// Runs from the current step until either all steps finish or a step fails (returning `PausedOnFailure`).
    pub fn advance(
        &mut self,
        backend: &mut dyn ComponentBackend,
        mut registrar: Option<&mut (dyn HarnessRegistrar + '_)>,
        sink: &mut dyn ProgressSink,
    ) -> SessionTurnResult {
        if let Some(failed_event) = self.paused_failure.clone() {
            return SessionTurnResult::PausedOnFailure {
                failed_event,
                partial_summary: self.snapshot_summary(false),
            };
        }
        if self.finished {
            let ok = !self.rolled_back && self.succeeded_components.contains(&ComponentId::AtpCore);
            return SessionTurnResult::Completed {
                summary: self.snapshot_summary(ok),
            };
        }

        let offline_path = self
            .plan
            .offline_bundle_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);

        while self.current_idx < self.steps.len() {
            let step = self.steps[self.current_idx].clone();
            let step_id = step.step_id();
            let title = step.title();
            let start_pct = self.percent_for_step(self.current_idx, false);

            sink.emit(InstallProgressEvent {
                step_id: step_id.clone(),
                title: title.clone(),
                status: StepStatus::Running,
                percent: start_pct,
                message: format!("正在执行：{title}"),
                detail: None,
                recoverable: true,
            });

            let exec_res: Result<String> = match &step {
                PlannedStep::CleanupUiProfiles => {
                    clean_poisoned_ui_profiles(&self.paths.ui_profiles_dirs).map(|rep| {
                        format!(
                            "已扫描 {} 项缓存，清理 {} 项历史异常配置",
                            rep.scanned_files,
                            rep.removed_files.len()
                        )
                    })
                }
                PlannedStep::InstallComponent(comp_id) => {
                    let desc = component_descriptor(*comp_id);
                    let ctx = ComponentInstallContext {
                        component: *comp_id,
                        paths: &self.paths,
                        offline_bundle_dir: offline_path.as_deref(),
                        expected_sha256: desc.sha256.as_deref(),
                    };
                    backend.install_component(&ctx).map(|out| {
                        if let Some(exe) = out.installed_exe {
                            self.installed_atp_exe = Some(exe);
                        }
                        self.created_paths.extend(out.created_paths);
                        if let Some(bak) = out.replaced_backup {
                            self.replaced_backups.push(bak);
                        }
                        self.warnings.extend(out.warnings);
                        self.succeeded_components.insert(*comp_id);
                        out.detail
                    })
                }
                PlannedStep::CreateShortcut => self.execute_create_shortcut(),
                PlannedStep::RegisterHarnesses => {
                    // Double-lock Minimal mode invariant: never invoke HarnessRegistrar in Minimal mode.
                    if self.plan.mode == InstallMode::Minimal {
                        Ok("极简模式不修改任何 AI 客户端配置".to_string())
                    } else {
                        self.execute_register_harnesses(registrar.as_deref_mut())
                    }
                }
            };

            match exec_res {
                Ok(detail) => {
                    let end_pct = self.percent_for_step(self.current_idx, true);
                    let ok_event = InstallProgressEvent {
                        step_id,
                        title: title.clone(),
                        status: StepStatus::Success,
                        percent: end_pct,
                        message: format!("已完成：{title}"),
                        detail: Some(detail),
                        recoverable: true,
                    };
                    sink.emit(ok_event.clone());
                    self.step_results.push(ok_event);
                    self.current_idx += 1;
                }
                Err(err) => {
                    let failed_event = InstallProgressEvent {
                        step_id,
                        title: title.clone(),
                        status: StepStatus::Failed,
                        percent: start_pct,
                        message: format!("步骤遇到问题：{title}"),
                        detail: Some(format!("{err:#}")),
                        recoverable: true,
                    };
                    sink.emit(failed_event.clone());
                    self.paused_failure = Some(failed_event.clone());
                    return SessionTurnResult::PausedOnFailure {
                        failed_event,
                        partial_summary: self.snapshot_summary(false),
                    };
                }
            }
        }

        // Cleanup temporary rollback backups of pre-existing executables after clean completion
        self.cleanup_staging_backups();
        self.finished = true;
        let ok = self.succeeded_components.contains(&ComponentId::AtpCore);
        if !ok {
            self.warnings
                .push("核心组件未完成安装，请检查已跳过步骤或重试安装".to_string());
        }
        SessionTurnResult::Completed {
            summary: self.snapshot_summary(ok),
        }
    }

    /// Resolves a paused step failure with `Retry`, `Skip`, or `RollbackAbort` and continues execution.
    pub fn resume_from_failure(
        &mut self,
        action: StepFailureAction,
        backend: &mut dyn ComponentBackend,
        registrar: Option<&mut (dyn HarnessRegistrar + '_)>,
        sink: &mut dyn ProgressSink,
    ) -> Result<SessionTurnResult> {
        let Some(failed_event) = self.paused_failure.take() else {
            bail!("当前安装会话未处于单步失败暂停状态");
        };

        match action {
            StepFailureAction::Retry => Ok(self.advance(backend, registrar, sink)),
            StepFailureAction::Skip => {
                let pct = self.percent_for_step(self.current_idx, true);
                let skip_detail = failed_event.detail.clone();
                let skipped_event = InstallProgressEvent {
                    step_id: failed_event.step_id,
                    title: failed_event.title.clone(),
                    status: StepStatus::Skipped,
                    percent: pct,
                    message: format!("已跳过：{}", failed_event.title),
                    detail: skip_detail.clone(),
                    recoverable: true,
                };
                self.warnings.push(format!(
                    "用户选择跳过步骤「{}」{}",
                    failed_event.title,
                    skip_detail
                        .as_deref()
                        .map(|d| format!("（原因: {d}）"))
                        .unwrap_or_default()
                ));
                sink.emit(skipped_event.clone());
                self.step_results.push(skipped_event);
                self.current_idx += 1;
                Ok(self.advance(backend, registrar, sink))
            }
            StepFailureAction::RollbackAbort => {
                self.step_results.push(failed_event.clone());
                self.perform_rollback(registrar);
                let abort_event = InstallProgressEvent {
                    step_id: "rollback-abort".to_string(),
                    title: "回滚并安全退出".to_string(),
                    status: StepStatus::Success,
                    percent: 100,
                    message: "已回滚本次安装改动并恢复原状".to_string(),
                    detail: Some(format!("触发原因：{}", failed_event.title)),
                    recoverable: false,
                };
                sink.emit(abort_event.clone());
                self.step_results.push(abort_event);
                self.rolled_back = true;
                self.finished = true;
                self.installed_atp_exe = None;
                self.dsh_bundle_path = None;
                Ok(SessionTurnResult::Completed {
                    summary: self.snapshot_summary(false),
                })
            }
        }
    }

    fn execute_create_shortcut(&mut self) -> Result<String> {
        let Some(shortcut_dir) = &self.paths.shortcut_dir else {
            return Ok("未指定快捷方式目录，已跳过快捷方式创建".to_string());
        };
        let target_exe = self
            .installed_atp_exe
            .clone()
            .unwrap_or_else(|| self.paths.atp_bin_dir.join("anything-to-prompt.exe"));

        if !shortcut_dir.exists() {
            fs::create_dir_all(shortcut_dir)
                .with_context(|| format!("创建快捷方式目录失败: {}", shortcut_dir.display()))?;
            self.created_paths.push(shortcut_dir.clone());
        }

        let shortcut_file = shortcut_dir.join("Anything-to-Prompt.url");
        let existed = shortcut_file.exists();
        let target_str = target_exe.to_string_lossy().replace('\\', "/");
        let content = format!(
            "[InternetShortcut]\r\nURL=file:///{target_str}\r\nIconIndex=0\r\nIconFile={}\r\n",
            target_exe.display()
        );
        fs::write(&shortcut_file, content.as_bytes())
            .with_context(|| format!("写入桌面快捷方式失败: {}", shortcut_file.display()))?;
        if !existed {
            self.created_paths.push(shortcut_file.clone());
        }
        Ok(format!("已创建快捷方式 {}", shortcut_file.display()))
    }

    fn execute_register_harnesses(
        &mut self,
        registrar: Option<&mut (dyn HarnessRegistrar + '_)>,
    ) -> Result<String> {
        let Some(reg) = registrar else {
            self.warnings
                .push("未注入 Harness 配置执行器，已跳过客户端配置写入".to_string());
            return Ok("未配置 Harness 注册器".to_string());
        };

        let installed_mcp_components: Vec<ComponentId> = self
            .succeeded_components
            .iter()
            .copied()
            .filter(|c| component_provides_mcp(*c))
            .collect();
        let mcp_specs = mcp_specs_for_components(&installed_mcp_components, &self.paths.mcp_deps_dir);

        let wps_skills_dir = if self.succeeded_components.contains(&ComponentId::WpsSkills) {
            let candidate = self.paths.mcp_deps_dir.join("wps-skills").join("skills");
            candidate.is_dir().then_some(candidate)
        } else {
            None
        };

        let outcomes = reg.register_harnesses(
            &self.plan.selected_harnesses,
            &mcp_specs,
            wps_skills_dir.as_deref(),
        )?;
        self.harnesses_registered = true;

        for outcome in &outcomes {
            if outcome.harness == HarnessId::Dsh && outcome.bundle_path.is_some() {
                self.dsh_bundle_path = outcome.bundle_path.clone();
            }
            self.warnings.extend(outcome.warnings.clone());
        }
        let applied_count = outcomes.iter().filter(|o| o.applied).count();
        self.harness_outcomes = outcomes;

        Ok(format!(
            "已完成 {} 个 AI 客户端的配置生成与安全合并（共 {} 项 MCP 服务）",
            applied_count,
            mcp_specs.len()
        ))
    }

    fn perform_rollback(&mut self, registrar: Option<&mut (dyn HarnessRegistrar + '_)>) {
        if self.harnesses_registered {
            if let Some(reg) = registrar {
                if let Err(err) = reg.rollback_harnesses() {
                    self.warnings
                        .push(format!("回滚 AI 客户端配置时出现警告: {err}"));
                }
            }
            self.harness_outcomes.clear();
            self.harnesses_registered = false;
        }

        for path in self.created_paths.drain(..).rev() {
            if path.is_file() {
                let _ = fs::remove_file(&path);
            } else if path.is_dir() {
                let _ = fs::remove_dir_all(&path);
            }
        }

        for (dest, bak) in self.replaced_backups.drain(..).rev() {
            if bak.is_file() {
                let _ = fs::copy(&bak, &dest);
                let _ = fs::remove_file(&bak);
            }
        }
    }

    fn cleanup_staging_backups(&mut self) {
        for (_dest, bak) in self.replaced_backups.drain(..) {
            let _ = fs::remove_file(bak);
        }
    }
}

/// Executes an `InstallPlanRequest` end-to-end using a failure recovery decision callback.
pub fn execute_install_plan<F>(
    plan: InstallPlanRequest,
    paths: InstallerPaths,
    backend: &mut dyn ComponentBackend,
    mut registrar: Option<&mut (dyn HarnessRegistrar + '_)>,
    sink: &mut dyn ProgressSink,
    mut on_failure: F,
) -> Result<InstallSummary>
where
    F: FnMut(&InstallProgressEvent) -> StepFailureAction,
{
    let mut session = InstallSession::new(plan, paths);
    let mut turn = session.advance(backend, registrar.as_deref_mut(), sink);
    let mut consecutive_retries = 0usize;

    loop {
        match turn {
            SessionTurnResult::Completed { summary } => return Ok(summary),
            SessionTurnResult::PausedOnFailure { failed_event, .. } => {
                let mut action = on_failure(&failed_event);
                if action == StepFailureAction::Retry {
                    consecutive_retries += 1;
                    if consecutive_retries > 16 {
                        action = StepFailureAction::RollbackAbort;
                    }
                } else {
                    consecutive_retries = 0;
                }
                turn = session.resume_from_failure(
                    action,
                    backend,
                    registrar.as_deref_mut(),
                    sink,
                )?;
            }
        }
    }
}

/// Summary returned by the one-click uninstaller (`uninstall_atp`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UninstallSummary {
    pub ok: bool,
    pub removed_paths: Vec<String>,
    pub warnings: Vec<String>,
}

/// One-click cleanup & uninstall entry point. Never touches `~/.dsh/profiles/web/`.
pub fn uninstall_atp(
    paths: &InstallerPaths,
    remove_mcp_deps: bool,
    registrar: Option<&mut (dyn HarnessRegistrar + '_)>,
) -> Result<UninstallSummary> {
    let mut removed_paths = Vec::new();
    let mut warnings = Vec::new();

    if let Some(reg) = registrar {
        if let Err(err) = reg.rollback_harnesses() {
            warnings.push(format!("回滚客户端配置提示: {err}"));
        }
    }

    if let Some(w) = clear_codex_bridge_env_if_ours(&paths.atp_bin_dir) {
        warnings.push(w);
    }
    warnings.extend(cleanup_atp_sync_plugins_on_uninstall(&paths.atp_bin_dir));

    let atp_exe = paths.atp_bin_dir.join("anything-to-prompt.exe");
    if atp_exe.is_file() {
        fs::remove_file(&atp_exe)
            .with_context(|| format!("卸载核心程序失败: {}", atp_exe.display()))?;
        removed_paths.push(atp_exe.to_string_lossy().into_owned());
    }
    let bridge_exe = paths.atp_bin_dir.join("atp-codex-bridge.exe");
    if bridge_exe.is_file() {
        match fs::remove_file(&bridge_exe) {
            Ok(()) => removed_paths.push(bridge_exe.to_string_lossy().into_owned()),
            Err(err) => {
                let stale = paths
                    .atp_bin_dir
                    .join(format!("atp-codex-bridge.exe.old.{}", std::process::id()));
                if fs::rename(&bridge_exe, &stale).is_ok() {
                    warnings.push(format!(
                        "Codex 桌面端正在占用 atp-codex-bridge.exe，已重命名为待清理文件: {}",
                        stale.display()
                    ));
                } else {
                    warnings.push(format!("清理 atp-codex-bridge.exe 提示: {err}"));
                }
            }
        }
    }
    clean_stale_old_binaries(&paths.atp_bin_dir);

    if let Some(shortcut_dir) = &paths.shortcut_dir {
        for name in ["Anything-to-Prompt.url", "Anything-to-Prompt.lnk"] {
            let sc = shortcut_dir.join(name);
            if sc.is_file() && fs::remove_file(&sc).is_ok() {
                removed_paths.push(sc.to_string_lossy().into_owned());
            }
        }
    }

    if remove_mcp_deps && paths.mcp_deps_dir.is_dir() {
        match fs::remove_dir_all(&paths.mcp_deps_dir) {
            Ok(()) => removed_paths.push(paths.mcp_deps_dir.to_string_lossy().into_owned()),
            Err(err) => warnings.push(format!(
                "清理 MCP 依赖目录部分文件被占用 ({}): {err}",
                paths.mcp_deps_dir.display()
            )),
        }
    }

    Ok(UninstallSummary {
        ok: true,
        removed_paths,
        warnings,
    })
}

/// Validates an HTTP(S) login/workbench URL to prevent shell/protocol injection.
pub fn validate_login_url(url: &str) -> Result<&str> {
    let trimmed = url.trim();
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        bail!("仅允许打开 http:// 或 https:// 协议地址: {trimmed}");
    }
    const FORBIDDEN: &[char] = &['"', '\'', '`', ';', '|', '&', '$', '\r', '\n', '\0', ' '];
    if trimmed.chars().any(|c| FORBIDDEN.contains(&c)) {
        bail!("登录地址包含非法控制字符: {trimmed}");
    }
    Ok(trimmed)
}

/// Builds the OS command to open the DSH login/workbench page without invoking `cmd.exe`.
pub fn build_dsh_login_command(url: Option<&str>) -> Result<(String, Vec<String>)> {
    let resolved = validate_login_url(url.unwrap_or(DEFAULT_DSH_LOGIN_URL))?;
    if cfg!(windows) {
        Ok((
            "rundll32.exe".to_string(),
            vec!["url.dll,FileProtocolHandler".to_string(), resolved.to_string()],
        ))
    } else if cfg!(target_os = "macos") {
        Ok(("open".to_string(), vec![resolved.to_string()]))
    } else {
        Ok(("xdg-open".to_string(), vec![resolved.to_string()]))
    }
}

/// Opens the DeepSeek Harness login/workbench URL in the user's default browser.
pub fn launch_dsh_login(url: Option<&str>) -> Result<String> {
    let (program, args) = build_dsh_login_command(url)?;
    let target_url = args.last().cloned().unwrap_or_default();
    Command::new(&program)
        .args(&args)
        .spawn()
        .with_context(|| format!("打开浏览器访问 {target_url} 失败"))?;
    Ok(target_url)
}

/// Builds the background companion launch command for `anything-to-prompt.exe`.
pub fn build_atp_companion_command(atp_exe: &Path) -> Result<(PathBuf, Vec<String>)> {
    if !atp_exe.is_file() {
        bail!("未找到已安装的 ATP 主程序: {}", atp_exe.display());
    }
    Ok((
        atp_exe.to_path_buf(),
        vec![
            "--ensure-running".to_string(),
            "--launched-by".to_string(),
            "setup-wizard".to_string(),
        ],
    ))
}

/// Launches `anything-to-prompt.exe` quietly in companion mode after installation completes.
pub fn launch_atp_companion(atp_exe: &Path) -> Result<()> {
    let (exe, args) = build_atp_companion_command(atp_exe)?;
    Command::new(&exe)
        .args(&args)
        .spawn()
        .with_context(|| format!("启动 ATP 悬浮条失败: {}", exe.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::compute_bytes_sha256;
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_SEQ: AtomicU64 = AtomicU64::new(1);

    struct Sandbox {
        root: PathBuf,
    }

    impl Sandbox {
        fn new(tag: &str) -> Self {
            let n = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!(
                "atp-wizard-installer-{}-{}-{}",
                tag,
                std::process::id(),
                n
            ));
            fs::create_dir_all(&root).expect("create sandbox dir");
            Self { root }
        }

        fn paths(&self) -> InstallerPaths {
            InstallerPaths {
                atp_bin_dir: self.root.join("bin"),
                mcp_deps_dir: self.root.join("mcp-deps"),
                ui_profiles_dirs: vec![self.root.join("ui-profiles")],
                shortcut_dir: Some(self.root.join("desktop")),
                scripts_dir: None,
                bundled_atp_exe: None,
                dsh_login_url: DEFAULT_DSH_LOGIN_URL.to_string(),
                retry_policy: NetworkRetryPolicy {
                    timeout_ms: 1_000,
                    max_retries: 1,
                    backoff_ms: 0,
                },
            }
        }
    }

    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[derive(Default)]
    struct SpyHarnessRegistrar {
        register_calls: usize,
        rollback_calls: usize,
        recorded_specs: Vec<McpServerSpec>,
        simulated_config_dir: Option<PathBuf>,
    }

    impl HarnessRegistrar for SpyHarnessRegistrar {
        fn register_harnesses(
            &mut self,
            harnesses: &[HarnessId],
            mcp_specs: &[McpServerSpec],
            _wps_skills_dir: Option<&Path>,
        ) -> Result<Vec<HarnessRegOutcome>> {
            self.register_calls += 1;
            self.recorded_specs = mcp_specs.to_vec();
            let mut outcomes = Vec::new();
            for &h in harnesses {
                if let Some(dir) = &self.simulated_config_dir {
                    fs::create_dir_all(dir)?;
                    fs::write(dir.join(format!("{h:?}.marker")), b"touched")?;
                }
                outcomes.push(HarnessRegOutcome {
                    harness: h,
                    applied: true,
                    backup_path: None,
                    target_path: format!("mock://{h:?}"),
                    bundle_path: (h == HarnessId::Dsh)
                        .then(|| "mock://dsh-bundle/atp-ecosystem-mcp".to_string()),
                    message: "ok".to_string(),
                    warnings: Vec::new(),
                });
            }
            Ok(outcomes)
        }

        fn rollback_harnesses(&mut self) -> Result<()> {
            self.rollback_calls += 1;
            if let Some(dir) = &self.simulated_config_dir {
                let _ = fs::remove_dir_all(dir);
            }
            Ok(())
        }
    }

    struct ScriptedBackend {
        fail_counts_remaining: BTreeMap<ComponentId, usize>,
        call_counts: BTreeMap<ComponentId, usize>,
    }

    impl ScriptedBackend {
        fn new() -> Self {
            Self {
                fail_counts_remaining: BTreeMap::new(),
                call_counts: BTreeMap::new(),
            }
        }

        fn fail_times(&mut self, id: ComponentId, times: usize) {
            self.fail_counts_remaining.insert(id, times);
        }
    }

    impl ComponentBackend for ScriptedBackend {
        fn install_component(
            &mut self,
            ctx: &ComponentInstallContext<'_>,
        ) -> Result<ComponentInstallOutput> {
            *self.call_counts.entry(ctx.component).or_insert(0) += 1;
            if let Some(rem) = self.fail_counts_remaining.get_mut(&ctx.component) {
                if *rem > 0 {
                    *rem -= 1;
                    bail!("模拟组件安装失败: {:?}", ctx.component);
                }
            }

            let mut created = Vec::new();
            let mut installed_exe = None;
            if ctx.component == ComponentId::AtpCore {
                fs::create_dir_all(&ctx.paths.atp_bin_dir)?;
                let exe = ctx.paths.atp_bin_dir.join("anything-to-prompt.exe");
                fs::write(&exe, b"mock-atp-binary")?;
                created.push(exe.clone());
                installed_exe = Some(exe);
            } else {
                let marker_dir = ctx
                    .paths
                    .mcp_deps_dir
                    .join(component_slug(ctx.component));
                fs::create_dir_all(&marker_dir)?;
                let marker_file = marker_dir.join("installed.txt");
                fs::write(&marker_file, b"ok")?;
                created.push(marker_dir);
            }

            Ok(ComponentInstallOutput {
                installed_exe,
                created_paths: created,
                replaced_backup: None,
                used_offline_bundle: false,
                detail: format!("installed {:?}", ctx.component),
                warnings: Vec::new(),
            })
        }
    }

    #[test]
    fn minimal_mode_has_strictly_zero_harness_and_mcp_side_effects() {
        let sandbox = Sandbox::new("minimal-zero-side-effects");
        let mut paths = sandbox.paths();

        // Seed bundled ATP binary + both poisoned and healthy ui-profiles + untouched client config dir
        let src_exe = sandbox.root.join("bundled-atp.exe");
        fs::write(&src_exe, b"atp-v0.12.10-bin").expect("write bundled exe");
        paths.bundled_atp_exe = Some(src_exe);

        let ui_prof_dir = &paths.ui_profiles_dirs[0];
        fs::create_dir_all(ui_prof_dir).expect("create ui-profiles");
        let poisoned_file = ui_prof_dir.join("msedge.json");
        let corrupted_file = ui_prof_dir.join("broken.json");
        let healthy_file = ui_prof_dir.join("notepad.json");
        fs::write(&poisoned_file, r#"{"exe":"msedge.exe","auto_wake_omniparser":true}"#)
            .expect("write poisoned");
        fs::write(&corrupted_file, "{not-valid-json").expect("write corrupted");
        fs::write(&healthy_file, r#"{"exe":"notepad.exe","auto_wake_omniparser":false}"#)
            .expect("write healthy");

        let client_cfg_dir = sandbox.root.join("simulated-ai-clients");
        let mut spy_reg = SpyHarnessRegistrar {
            simulated_config_dir: Some(client_cfg_dir.clone()),
            ..Default::default()
        };
        let mut backend = SystemComponentBackend::new();
        let mut events = Vec::new();

        // Even if caller passes extra components & all 4 harnesses, Minimal MUST ignore them all!
        let plan = InstallPlanRequest {
            mode: InstallMode::Minimal,
            selected_components: vec![
                ComponentId::AtpCore,
                ComponentId::CuaDriver,
                ComponentId::OfficeMcp,
                ComponentId::ZegelSw,
            ],
            selected_harnesses: vec![
                HarnessId::Dsh,
                HarnessId::Antigravity,
                HarnessId::Codex,
                HarnessId::ClaudeCode,
            ],
            install_dir: None,
            offline_bundle_dir: None,
            create_shortcut: true,
            open_dsh_login_on_finish: false,
            launch_atp_on_finish: true,
        };

        let summary = execute_install_plan(
            plan,
            paths.clone(),
            &mut backend,
            Some(&mut spy_reg),
            &mut events,
            |_| StepFailureAction::RollbackAbort,
        )
        .expect("minimal install succeeds");

        assert!(summary.ok);
        assert_eq!(summary.mode, InstallMode::Minimal);
        assert!(!summary.rolled_back);
        assert_eq!(spy_reg.register_calls, 0, "Minimal mode MUST call HarnessRegistrar 0 times");
        assert!(summary.harness_outcomes.is_empty());
        assert!(summary.dsh_bundle_path.is_none());
        assert!(
            !client_cfg_dir.exists(),
            "Minimal mode MUST NOT create or modify any AI client config files"
        );
        assert!(
            !paths.mcp_deps_dir.exists(),
            "Minimal mode MUST NOT install any third-party MCP servers"
        );
        assert!(paths.atp_bin_dir.join("anything-to-prompt.exe").is_file());
        assert!(
            paths
                .shortcut_dir
                .as_ref()
                .unwrap()
                .join("Anything-to-Prompt.url")
                .is_file()
        );

        // Poisoned & corrupted ui-profiles removed; healthy profile preserved
        assert!(!poisoned_file.exists());
        assert!(!corrupted_file.exists());
        assert!(healthy_file.is_file());
    }

    #[test]
    fn full_mode_handles_retry_and_skip_without_deadlocking_and_omits_skipped_mcp() {
        let sandbox = Sandbox::new("retry-and-skip");
        let paths = sandbox.paths();
        let mut backend = ScriptedBackend::new();
        // CuaDriver fails once then succeeds on Retry; ZegelSw fails and user chooses Skip
        backend.fail_times(ComponentId::CuaDriver, 1);
        backend.fail_times(ComponentId::ZegelSw, 5);

        let mut spy_reg = SpyHarnessRegistrar::default();
        let mut events = Vec::new();

        let plan = InstallPlanRequest {
            mode: InstallMode::Full,
            selected_components: vec![
                ComponentId::AtpCore,
                ComponentId::CuaDriver,
                ComponentId::ZegelSw,
            ],
            selected_harnesses: vec![HarnessId::Dsh, HarnessId::Antigravity],
            install_dir: None,
            offline_bundle_dir: None,
            create_shortcut: false,
            open_dsh_login_on_finish: true,
            launch_atp_on_finish: true,
        };

        let mut session = InstallSession::new(plan, paths);

        // 1. Advance until CuaDriver fails
        let turn1 = session.advance(&mut backend, Some(&mut spy_reg), &mut events);
        match turn1 {
            SessionTurnResult::PausedOnFailure { failed_event, .. } => {
                assert_eq!(failed_event.step_id, "install-cua-driver");
                assert_eq!(failed_event.status, StepStatus::Failed);
                assert!(failed_event.recoverable);
            }
            other => panic!("expected PausedOnFailure on cua-driver, got {other:?}"),
        }

        // 2. Resume with Retry -> CuaDriver succeeds, then pauses on ZegelSw
        let turn2 = session
            .resume_from_failure(
                StepFailureAction::Retry,
                &mut backend,
                Some(&mut spy_reg),
                &mut events,
            )
            .expect("resume retry");
        match turn2 {
            SessionTurnResult::PausedOnFailure { failed_event, .. } => {
                assert_eq!(failed_event.step_id, "install-zegel-sw");
            }
            other => panic!("expected PausedOnFailure on zegel-sw, got {other:?}"),
        }

        // 3. Resume with Skip -> ZegelSw marked Skipped, Harnesses registered ONLY with cua-driver!
        let turn3 = session
            .resume_from_failure(
                StepFailureAction::Skip,
                &mut backend,
                Some(&mut spy_reg),
                &mut events,
            )
            .expect("resume skip");
        let summary = match turn3 {
            SessionTurnResult::Completed { summary } => summary,
            other => panic!("expected Completed after skip, got {other:?}"),
        };

        assert!(summary.ok);
        assert!(!summary.rolled_back);
        assert_eq!(spy_reg.register_calls, 1);
        assert_eq!(
            spy_reg
                .recorded_specs
                .iter()
                .map(|s| s.server_name.as_str())
                .collect::<Vec<_>>(),
            vec!["cua-driver"],
            "Skipped ZegelSw must NOT be registered in Harnesses"
        );
        assert_eq!(
            summary.dsh_bundle_path.as_deref(),
            Some("mock://dsh-bundle/atp-ecosystem-mcp")
        );
        assert!(summary
            .step_results
            .iter()
            .any(|e| e.step_id == "install-zegel-sw" && e.status == StepStatus::Skipped));
    }

    #[test]
    fn rollback_abort_cleans_created_artifacts_and_restores_previous_binary() {
        let sandbox = Sandbox::new("rollback-abort");
        let mut paths = sandbox.paths();

        // Pre-existing v0.12.9 binary that should survive rollback!
        fs::create_dir_all(&paths.atp_bin_dir).expect("create bin dir");
        let existing_exe = paths.atp_bin_dir.join("anything-to-prompt.exe");
        fs::write(&existing_exe, b"old-stable-v0.12.9").expect("write existing exe");

        // New bundled v0.12.10 binary
        let new_bundled = sandbox.root.join("new-atp-v0.12.10.exe");
        fs::write(&new_bundled, b"new-v0.12.10").expect("write new exe");
        paths.bundled_atp_exe = Some(new_bundled);

        // Offline bundle has valid cua-driver, but TAMPERED office-mcp sidecar hash!
        let offline_dir = sandbox.root.join("offline-bundle");
        let cua_off = offline_dir.join("cua-driver");
        fs::create_dir_all(&cua_off).expect("create cua offline");
        let cua_bin = cua_off.join("cua-driver-mcp.exe");
        let cua_bytes = b"verified-cua-driver-binary";
        fs::write(&cua_bin, cua_bytes).expect("write cua bin");
        fs::write(
            offline_dir.join("cua-driver").join("cua-driver-mcp.exe.sha256"),
            format!("{}  cua-driver-mcp.exe\n", compute_bytes_sha256(cua_bytes)),
        )
        .expect("write cua sha256");

        let office_off = offline_dir.join("office-mcp");
        fs::create_dir_all(&office_off).expect("create office offline");
        fs::write(office_off.join("payload.bin"), b"corrupted-or-tampered").expect("write tampered");
        fs::write(
            office_off.join("payload.bin.sha256"),
            format!("{}  payload.bin\n", "0".repeat(64)),
        )
        .expect("write wrong sha256");

        let mut backend = SystemComponentBackend::new();
        let mut spy_reg = SpyHarnessRegistrar::default();
        let mut events = Vec::new();

        let plan = InstallPlanRequest {
            mode: InstallMode::Full,
            selected_components: vec![
                ComponentId::AtpCore,
                ComponentId::CuaDriver,
                ComponentId::OfficeMcp,
            ],
            selected_harnesses: vec![HarnessId::Dsh],
            install_dir: None,
            offline_bundle_dir: Some(offline_dir.to_string_lossy().into_owned()),
            create_shortcut: true,
            open_dsh_login_on_finish: false,
            launch_atp_on_finish: false,
        };

        let summary = execute_install_plan(
            plan,
            paths.clone(),
            &mut backend,
            Some(&mut spy_reg),
            &mut events,
            |failed| {
                assert_eq!(failed.step_id, "install-office-mcp");
                assert!(
                    failed
                        .detail
                        .as_deref()
                        .unwrap_or_default()
                        .contains("SHA256 完整性校验失败")
                );
                StepFailureAction::RollbackAbort
            },
        )
        .expect("rollback abort completes cleanly");

        assert!(!summary.ok);
        assert!(summary.rolled_back);
        assert!(summary.installed_atp_exe.is_none());
        // Pre-existing binary restored byte-for-byte!
        assert_eq!(
            fs::read(&existing_exe).expect("read restored exe"),
            b"old-stable-v0.12.9"
        );
        // Newly installed cua-driver directory removed during rollback!
        assert!(!paths.mcp_deps_dir.join("cua-driver").exists());
    }

    #[test]
    fn offline_bundle_dry_run_and_uninstall_work_end_to_end() {
        let sandbox = Sandbox::new("offline-dry-run");
        let paths = sandbox.paths();

        let offline_dir = sandbox.root.join("offline-bundle");
        let atp_off = offline_dir.join("atp-core");
        fs::create_dir_all(&atp_off).expect("atp offline dir");
        let atp_bytes = b"offline-atp-core-exe";
        fs::write(atp_off.join("anything-to-prompt.exe"), atp_bytes).expect("write atp");
        fs::write(
            atp_off.join("anything-to-prompt.exe.sha256"),
            compute_bytes_sha256(atp_bytes),
        )
        .expect("write atp sha256");

        let cua_off = offline_dir.join("cua-driver");
        fs::create_dir_all(&cua_off).expect("cua offline dir");
        let cua_bytes = b"offline-cua-exe";
        fs::write(cua_off.join("cua-driver-mcp.exe"), cua_bytes).expect("write cua");
        fs::write(
            cua_off.join("cua-driver-mcp.exe.sha256"),
            compute_bytes_sha256(cua_bytes),
        )
        .expect("write cua sha256");

        let mut backend = SystemComponentBackend::new();
        let mut spy_reg = SpyHarnessRegistrar::default();
        let mut events = Vec::new();

        let plan = InstallPlanRequest {
            mode: InstallMode::Full,
            selected_components: vec![ComponentId::AtpCore, ComponentId::CuaDriver],
            selected_harnesses: vec![HarnessId::Antigravity],
            install_dir: None,
            offline_bundle_dir: Some(offline_dir.to_string_lossy().into_owned()),
            create_shortcut: true,
            open_dsh_login_on_finish: true,
            launch_atp_on_finish: true,
        };

        let summary = execute_install_plan(
            plan,
            paths.clone(),
            &mut backend,
            Some(&mut spy_reg),
            &mut events,
            |_| StepFailureAction::RollbackAbort,
        )
        .expect("offline full install succeeds");

        assert!(summary.ok);
        assert!(!summary.rolled_back);
        let installed_exe = PathBuf::from(summary.installed_atp_exe.expect("installed exe"));
        assert!(installed_exe.is_file());
        assert!(paths
            .mcp_deps_dir
            .join("cua-driver")
            .join("cua-driver-mcp.exe")
            .is_file());

        // Verify post-install launch command builders (safe, no process spawn)
        let (login_prog, login_args) =
            build_dsh_login_command(Some(&summary.dsh_login_url)).expect("valid login cmd");
        assert!(!login_prog.is_empty());
        assert_eq!(login_args.last().map(String::as_str), Some(DEFAULT_DSH_LOGIN_URL));
        assert!(validate_login_url("http://127.0.0.1:3080 & calc.exe").is_err());

        let (comp_exe, comp_args) =
            build_atp_companion_command(&installed_exe).expect("valid companion cmd");
        assert_eq!(comp_exe, installed_exe);
        assert_eq!(comp_args[0], "--ensure-running");

        // Verify one-click uninstall cleans everything cleanly
        let uninst =
            uninstall_atp(&paths, true, Some(&mut spy_reg)).expect("uninstall succeeds");
        assert!(uninst.ok);
        assert_eq!(spy_reg.rollback_calls, 1);
        assert!(!installed_exe.exists());
        assert!(!paths.mcp_deps_dir.exists());
    }

    #[test]
    fn powershell_setup_modules_have_zero_ast_errors_no_bom_and_no_dsh_profile_writes() {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let modules_dir = manifest_dir
            .parent()
            .and_then(Path::parent)
            .and_then(Path::parent)
            .expect("repo root")
            .join("scripts")
            .join("setup-modules");

        let expected_scripts = [
            "common.ps1",
            "detect-env.ps1",
            "install-atp-core.ps1",
            "install-cua-driver.ps1",
            "install-domain-mcps.ps1",
        ];

        for name in expected_scripts {
            let script_path = modules_dir.join(name);
            assert!(
                script_path.is_file(),
                "expected setup module script missing: {}",
                script_path.display()
            );
            let bytes = fs::read(&script_path).expect("read script bytes");
            assert!(
                !(bytes.len() >= 3 && bytes[0] == 0xEF && bytes[1] == 0xBB && bytes[2] == 0xBF),
                "UTF-8 BOM detected in {}",
                script_path.display()
            );
            let text = std::str::from_utf8(&bytes).expect("valid utf-8 script");
            for line in text.lines() {
                let trimmed = line.trim();
                if trimmed.starts_with('#') || trimmed.starts_with('.') || trimmed.is_empty() {
                    continue;
                }
                assert!(
                    !trimmed.contains("profiles\\web") && !trimmed.contains("profiles/web"),
                    "setup module must never touch ~/.dsh/profiles/web: {name} -> {trimmed}"
                );
            }
        }

        if cfg!(windows) {
            let shell = if super_which_pwsh() {
                "pwsh"
            } else {
                "powershell"
            };
            let ps_check = r#"
$ErrorActionPreference = 'Stop'
$Dir = $env:ATP_TEST_MODULES_DIR
$files = @(Get-ChildItem -LiteralPath $Dir -Filter '*.ps1' -File)
if ($files.Count -lt 5) { throw "Expected >= 5 scripts, got $($files.Count)" }
foreach ($f in $files) {
  $tokens = $null
  $errors = $null
  $null = [System.Management.Automation.Language.Parser]::ParseFile($f.FullName, [ref]$tokens, [ref]$errors)
  if ($errors.Count -gt 0) {
    $msg = ($errors | ForEach-Object { $_.ToString() }) -join '; '
    throw "AST errors in $($f.Name): $msg"
  }
}
Write-Output "AST_OK:$($files.Count)"
"#;
            let out = Command::new(shell)
                .env("ATP_TEST_MODULES_DIR", &modules_dir)
                .args(["-NoProfile", "-NonInteractive", "-Command", ps_check])
                .output()
                .expect("run powershell AST parser");
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(
                out.status.success() && stdout.contains("AST_OK:5"),
                "PowerShell AST check failed: stdout={stdout}, stderr={stderr}"
            );
        }
    }

    #[test]
    fn codex_bridge_companion_install_and_uninstall_cleanup_work() {
        assert!(should_clear_codex_cli_path(
            r"C:\Users\Alice\AppData\Local\AnythingToPrompt\bin\atp-codex-bridge.exe"
        ));
        assert!(!should_clear_codex_cli_path(""));
        assert!(!should_clear_codex_cli_path(r"D:\custom\my-codex.exe"));

        let sandbox = Sandbox::new("bridge-companion");
        let paths = sandbox.paths();
        let stage_dir = sandbox.root.join("stage");
        fs::create_dir_all(&stage_dir).expect("create stage");
        let src_atp = stage_dir.join("anything-to-prompt.exe");
        let src_bridge = stage_dir.join("atp-codex-bridge.exe");
        fs::write(&src_atp, b"atp-exe").expect("write atp");
        fs::write(&src_bridge, b"bridge-exe").expect("write bridge");

        let ctx = ComponentInstallContext {
            component: ComponentId::AtpCore,
            paths: &paths,
            offline_bundle_dir: None,
            expected_sha256: None,
        };
        let out = SystemComponentBackend::install_atp_core_from_file(&src_atp, &ctx, false)
            .expect("install with companion bridge");
        assert!(out.warnings.is_empty());
        assert!(paths.atp_bin_dir.join("anything-to-prompt.exe").is_file());
        assert_eq!(
            fs::read(paths.atp_bin_dir.join("atp-codex-bridge.exe")).expect("read bridge"),
            b"bridge-exe"
        );

        let uninst = uninstall_atp(&paths, false, None).expect("uninstall succeeds");
        assert!(uninst.ok);
        assert!(!paths.atp_bin_dir.join("anything-to-prompt.exe").exists());
        assert!(!paths.atp_bin_dir.join("atp-codex-bridge.exe").exists());
    }

    #[test]
    fn remove_atp_antigravity_sidecar_preserves_siblings_and_has_no_bom() {
        let sandbox = Sandbox::new("ag-sidecar-clean");
        let cfg = sandbox.root.join("config.json");
        fs::write(
            &cfg,
            serde_json::to_string_pretty(&serde_json::json!({
                "theme": "dark",
                "sidecars": {
                    "anything-to-prompt-sync/desktop-bridge": {
                        "enabled": true,
                        "projectId": "proj-1"
                    },
                    "daily-rules-reflect": {
                        "enabled": true
                    }
                }
            }))
            .unwrap(),
        )
        .unwrap();

        assert!(remove_atp_antigravity_sidecar_from_config_json(&cfg).expect("remove succeeds"));
        let bytes = fs::read(&cfg).unwrap();
        assert!(!bytes.starts_with(&[0xEF, 0xBB, 0xBF]), "must not write UTF-8 BOM");
        let parsed: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(parsed["sidecars"]["anything-to-prompt-sync/desktop-bridge"].is_null());
        assert_eq!(parsed["sidecars"]["daily-rules-reflect"]["enabled"], serde_json::json!(true));
        assert_eq!(parsed["theme"], serde_json::json!("dark"));

        // Second call is idempotent
        assert!(!remove_atp_antigravity_sidecar_from_config_json(&cfg).expect("idempotent"));
    }
}
