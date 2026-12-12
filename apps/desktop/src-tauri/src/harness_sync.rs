use crate::harness::{
    basename_of_path, clean_windows_path, parse_antigravity_transcript_lines,
    parse_claude_code_transcript_lines, parse_codex_rollout_lines, sanitize_title,
    ExternalChatMessage,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::FromRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Manager};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL, INVALID_HANDLE_VALUE};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES,
};
use windows::Win32::Storage::FileSystem::{
    FlushFileBuffers, PIPE_ACCESS_DUPLEX, PIPE_ACCESS_INBOUND,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

const SYNC_PIPE_SHORT: &str = "atp-harness-sync-v1";
const ANTIGRAVITY_SIDECAR_PIPE_SHORT: &str = "atp-antigravity-sidecar-v1";
const ANTIGRAVITY_SIDECAR_ID: &str = "anything-to-prompt-sync/desktop-bridge";
const PLUGIN_DIR_NAME: &str = "anything-to-prompt-sync";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AntigravitySidecarRequest {
    pub action: String,
    pub conversation_id: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    pub prompt: Option<String>,
    pub title: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub permission_mode: Option<String>,
    #[serde(default)]
    pub plan_mode: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<crate::harness::TurnAttachment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interaction_meta: Option<crate::harness::AntigravityInteractionMeta>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AntigravitySidecarResponse {
    pub ok: bool,
    pub conversation_id: Option<String>,
    #[serde(default)]
    pub running: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub running_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HookSyncNotice {
    pub harness: String,
    pub event: String,
    pub session_id: Option<String>,
    pub cwd: Option<String>,
    pub transcript_path: Option<String>,
    pub last_user_input: Option<String>,
    pub last_assistant_message: Option<String>,
    pub running: Option<bool>,
    pub timestamp_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HarnessSyncPayload {
    pub harness: String,
    pub workspace_id: String,
    pub workspace_path: String,
    pub workspace_label: String,
    pub session_id: String,
    pub title: String,
    #[serde(default)]
    pub title_authoritative: bool,
    pub messages: Vec<ExternalChatMessage>,
    pub running: bool,
    pub source: String, // "hook" | "watch"
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalSyncPluginStatus {
    pub enabled: bool,
    pub dsh_plugin: bool,
    pub antigravity_plugin: bool,
    pub claude_code_plugin: bool,
    pub codex_plugin: bool,
    pub codex_live_watch: bool,
    pub runtime_exe_path: String,
    pub pipe_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PipeControlCommand {
    pub control: String,
    pub arg: Option<String>,
}

pub fn send_control_to_pipe(action: &str, arg: Option<&str>) -> std::io::Result<()> {
    let cmd = PipeControlCommand {
        control: action.to_string(),
        arg: arg.map(|s| s.to_string()),
    };
    let encoded = serde_json::to_string(&cmd)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let mut file = OpenOptions::new()
        .write(true)
        .custom_flags(0)
        .open(sync_pipe_full_path())?;
    writeln!(file, "{encoded}")?;
    file.flush()
}

fn sync_pipe_full_path() -> String {
    format!(r"\\.\pipe\{SYNC_PIPE_SHORT}")
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

use crate::win32_util::{current_user_sid_string, to_wide};

/// Fast-path CLI subcommand executed by Antigravity / Claude Code / Codex hooks:
/// `anything-to-prompt.exe --hook-event <antigravity|claude_code|codex> [optional_json]`
/// Reads hook JSON, forwards a compact `HookSyncNotice` to the running bar's Named Pipe (<5ms),
/// prints `{}` to stdout (strictly compliant with synchronous hook contracts), and exits 0.
pub fn run_hook_event_cli(harness_raw: &str, inline_json: Option<&str>) {
    let harness = match harness_raw.trim().to_ascii_lowercase().as_str() {
        "antigravity" | "agy" => "antigravity",
        "claude_code" | "claude-code" | "claudecode" | "claude" => "claude_code",
        "codex" => "codex",
        _ => {
            println!("{{}}");
            return;
        }
    };

    let raw_input = if let Some(arg) = inline_json.filter(|s| !s.trim().is_empty()) {
        arg.to_string()
    } else {
        let mut buf = String::new();
        let _ = std::io::stdin().read_to_string(&mut buf);
        buf
    };

    if let Some(notice) = parse_hook_payload(harness, &raw_input) {
        let _ = send_notice_to_pipe(&sync_pipe_full_path(), &notice);
    }

    // Always return empty JSON object so synchronous hooks (Antigravity / Claude Code) never block or error.
    println!("{{}}");
}

pub fn parse_hook_payload(harness: &str, raw_json: &str) -> Option<HookSyncNotice> {
    let trimmed = raw_json.trim();
    if trimmed.is_empty() {
        return None;
    }
    let v: serde_json::Value = serde_json::from_str(trimmed).ok()?;

    let event = v
        .get("hookEventName")
        .or_else(|| v.get("hook_event_name"))
        .or_else(|| v.get("type"))
        .and_then(|s| s.as_str())
        .unwrap_or("event")
        .to_string();

    let session_id = v
        .get("conversationId")
        .or_else(|| v.get("session_id"))
        .or_else(|| v.get("sessionId"))
        .or_else(|| v.get("thread-id"))
        .or_else(|| v.get("thread_id"))
        .and_then(|s| s.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let cwd = v
        .get("cwd")
        .and_then(|s| s.as_str())
        .map(clean_windows_path)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            v.get("workspacePaths")
                .and_then(|a| a.as_array())
                .and_then(|arr| arr.first())
                .and_then(|s| s.as_str())
                .map(clean_windows_path)
                .filter(|s| !s.is_empty())
        });

    let transcript_path = v
        .get("transcriptPath")
        .or_else(|| v.get("transcript_path"))
        .and_then(|s| s.as_str())
        .map(clean_windows_path)
        .filter(|s| !s.is_empty());

    let last_user_input = v
        .get("lastUserInput")
        .or_else(|| v.get("prompt"))
        .and_then(|s| s.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let last_assistant_message = v
        .get("last_assistant_message")
        .or_else(|| v.get("last-assistant-message"))
        .and_then(|s| s.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let ev_lower = event.to_ascii_lowercase();
    let running = if ev_lower.contains("stop") || ev_lower.contains("complete") || ev_lower.contains("end") {
        Some(false)
    } else if ev_lower.contains("preinvocation")
        || ev_lower.contains("userpromptsubmit")
        || ev_lower.contains("pretooluse")
    {
        Some(true)
    } else {
        None
    };

    Some(HookSyncNotice {
        harness: harness.to_string(),
        event,
        session_id,
        cwd,
        transcript_path,
        last_user_input,
        last_assistant_message,
        running,
        timestamp_ms: now_ms(),
    })
}

fn send_notice_to_pipe(pipe_path: &str, notice: &HookSyncNotice) -> std::io::Result<()> {
    let encoded = serde_json::to_string(notice)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let mut file = OpenOptions::new()
        .write(true)
        .custom_flags(0)
        .open(pipe_path)?;
    writeln!(file, "{encoded}")?;
    file.flush()
}

pub(crate) fn write_if_changed(path: &Path, content: &str) -> std::io::Result<bool> {
    if let Ok(existing) = fs::read_to_string(path) {
        if existing == content {
            return Ok(false);
        }
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp_name = format!(
        "{}.tmp.{}.{}",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("sync"),
        std::process::id(),
        seq
    );
    let tmp_path = path.with_file_name(tmp_name);
    fs::write(&tmp_path, content)?;
    if let Err(err) = fs::rename(&tmp_path, path) {
        #[cfg(windows)]
        {
            if fs::remove_file(path).is_ok() && fs::rename(&tmp_path, path).is_ok() {
                return Ok(true);
            }
        }
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(true)
}

pub fn build_antigravity_hooks_json(exe_path: &Path) -> String {
    let cmd = format!("\"{}\" --hook-event antigravity", exe_path.to_string_lossy());
    let hook_entry = serde_json::json!({
        "type": "command",
        "command": cmd,
        "timeout": 3
    });
    let root = serde_json::json!({
        "anything-to-prompt-sync": {
            "SessionStart": [hook_entry],
            "PreInvocation": [hook_entry],
            "PostInvocation": [hook_entry],
            "Stop": [hook_entry]
        }
    });
    serde_json::to_string_pretty(&root).unwrap_or_default()
}

pub fn build_claude_code_hooks_json(exe_path: &Path) -> String {
    let slash_exe = exe_path.to_string_lossy().replace('\\', "/");
    let cmd = format!("\"{slash_exe}\" --hook-event claude_code");
    let group = serde_json::json!([
        {
            "hooks": [
                {
                    "type": "command",
                    "command": cmd,
                    "timeout": 5
                }
            ]
        }
    ]);
    let root = serde_json::json!({
        "description": "Anything-to-Prompt real-time workspace and conversation sync hooks",
        "hooks": {
            "SessionStart": group,
            "UserPromptSubmit": group,
            "Stop": group
        }
    });
    serde_json::to_string_pretty(&root).unwrap_or_default()
}

pub fn build_antigravity_mcp_json(exe_path: &Path) -> String {
    let root = serde_json::json!({
        "mcpServers": {
            "anything-to-prompt": {
                "command": exe_path.to_string_lossy(),
                "args": ["--mcp-sidecar", "--harness", "antigravity"]
            }
        }
    });
    serde_json::to_string_pretty(&root).unwrap_or_default()
}

pub fn build_claude_code_mcp_json(exe_path: &Path) -> String {
    let slash_exe = exe_path.to_string_lossy().replace('\\', "/");
    let root = serde_json::json!({
        "mcpServers": {
            "anything-to-prompt": {
                "command": slash_exe,
                "args": ["--mcp-sidecar", "--harness", "claude_code"]
            }
        }
    });
    serde_json::to_string_pretty(&root).unwrap_or_default()
}

pub fn build_codex_mcp_json(exe_path: &Path) -> String {
    let root = serde_json::json!({
        "mcpServers": {
            "anything-to-prompt": {
                "command": exe_path.to_string_lossy(),
                "args": ["--mcp-sidecar", "--harness", "codex"]
            }
        }
    });
    serde_json::to_string_pretty(&root).unwrap_or_default()
}

fn antigravity_plugin_dir(home: &Path) -> PathBuf {
    home.join(".gemini")
        .join("config")
        .join("plugins")
        .join(PLUGIN_DIR_NAME)
}

fn claude_code_plugin_dir(home: &Path) -> PathBuf {
    home.join(".claude").join("skills").join(PLUGIN_DIR_NAME)
}

fn codex_plugin_dir(home: &Path) -> PathBuf {
    home.join(".codex").join("plugins").join(PLUGIN_DIR_NAME)
}

/// Atomically replaces `dst` with `src` even when `dst` is a currently running Windows executable
/// (e.g., locked by `--mcp-sidecar` or `--antigravity-sidecar`): NTFS allows renaming a running `.exe`
/// on the same volume, freeing the canonical path immediately for the new binary.
fn atomic_sync_exe(src: &Path, dst: &Path) -> std::io::Result<()> {
    if let Some(parent) = dst.parent() {
        let _ = fs::create_dir_all(parent);
        // Best-effort cleanup of stale `.old.*` binaries whose sidecar processes have exited
        if let Ok(entries) = fs::read_dir(parent) {
            for ent in entries.flatten() {
                let name = ent.file_name().to_string_lossy().to_ascii_lowercase();
                if name.starts_with("anything-to-prompt.exe.old") {
                    let _ = fs::remove_file(ent.path());
                }
            }
        }
    }
    if fs::copy(src, dst).is_ok() {
        return Ok(());
    }
    if dst.exists() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let backup = dst.with_file_name(format!(
            "anything-to-prompt.exe.old.{}.{}",
            std::process::id(),
            stamp
        ));
        fs::rename(dst, &backup)?;
        if let Err(copy_err) = fs::copy(src, dst) {
            let _ = fs::rename(&backup, dst);
            return Err(copy_err);
        }
        let _ = fs::remove_file(&backup);
        return Ok(());
    }
    fs::copy(src, dst).map(|_| ())
}

/// Mirrors the running executable into `%LOCALAPPDATA%\AnythingToPrompt\bin\anything-to-prompt.exe`
/// so all 4 Harness plugins reference one stable, permanent dependency binary even if the user
/// moves or deletes their downloaded portable EXE.
pub fn ensure_runtime_exe_installed() -> PathBuf {
    let canonical = crate::config::AppConfig::runtime_exe_path();
    let Ok(cur) = std::env::current_exe() else {
        return canonical;
    };
    let cur_name = cur
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    // Never overwrite the runtime bin with a cargo test harness binary
    if !cur_name.eq_ignore_ascii_case("anything-to-prompt.exe") {
        return if canonical.is_file() { canonical } else { cur };
    }
    if cur
        .to_string_lossy()
        .eq_ignore_ascii_case(&canonical.to_string_lossy())
    {
        return canonical;
    }
    let needs_copy = match (fs::metadata(&cur), fs::metadata(&canonical)) {
        (Ok(src), Ok(dst)) => {
            src.len() != dst.len()
                || src.modified().ok() != dst.modified().ok()
        }
        _ => true,
    };
    if needs_copy {
        match atomic_sync_exe(&cur, &canonical) {
            Ok(()) => {
                log::info!("Synced stable runtime dependency exe -> {}", canonical.display());
                return canonical;
            }
            Err(e) => {
                log::warn!(
                    "Failed to sync runtime dependency exe {} -> {}: {e}",
                    cur.display(),
                    canonical.display()
                );
            }
        }
    }
    if canonical.is_file() {
        canonical
    } else {
        cur
    }
}

/// Installs/updates or cleanly removes the lightweight native companion/sync plugins for:
/// - Antigravity (`~/.gemini/config/plugins/anything-to-prompt-sync`: `plugin.json` + `hooks.json` + `mcp_config.json`)
/// - Claude Code (`~/.claude/skills/anything-to-prompt-sync`: `.claude-plugin/plugin.json` + `hooks/hooks.json` + `.mcp.json`)
/// - Codex (`~/.codex/plugins/anything-to-prompt-sync`: `.codex-plugin/plugin.json` + `.mcp.json`, plus zero-invasion JSONL live tail)
///
/// Never mutates third-party databases or `config.toml`.
pub fn apply_external_sync_plugins(enable: bool) -> ExternalSyncPluginStatus {
    apply_external_sync_plugins_with_ag(enable, enable)
}

pub fn apply_external_sync_plugins_with_ag(
    enable: bool,
    enable_ag_sidecar: bool,
) -> ExternalSyncPluginStatus {
    let staged_dsh_ok = crate::plugin_sync::standalone_dsh_bundle_dir()
        .map(|d| d.join("package.json").is_file())
        .unwrap_or(false);
    let profile_dsh_ok = crate::config::AppConfig::dsh_home_dir()
        .join("profiles")
        .join("web")
        .join("local-plugins")
        .join("anything-to-prompt")
        .join("package.json")
        .is_file();
    let dsh_ok = staged_dsh_ok || profile_dsh_ok;

    let Some(home) = dirs::home_dir() else {
        return ExternalSyncPluginStatus {
            enabled: enable,
            dsh_plugin: dsh_ok,
            antigravity_plugin: false,
            claude_code_plugin: false,
            codex_plugin: false,
            codex_live_watch: false,
            runtime_exe_path: crate::config::AppConfig::runtime_exe_path()
                .to_string_lossy()
                .to_string(),
            pipe_name: sync_pipe_full_path(),
        };
    };

    let ag_dir = antigravity_plugin_dir(&home);
    let cc_dir = claude_code_plugin_dir(&home);
    let cx_dir = codex_plugin_dir(&home);
    let has_codex = home.join(".codex").is_dir();

    if !enable {
        enable_antigravity_sidecar_in_config(&home, false);
        for dir in [&ag_dir, &cc_dir, &cx_dir] {
            if dir.exists() {
                let _ = fs::remove_dir_all(dir);
            }
        }
        return ExternalSyncPluginStatus {
            enabled: false,
            dsh_plugin: dsh_ok,
            antigravity_plugin: false,
            claude_code_plugin: false,
            codex_plugin: false,
            codex_live_watch: false,
            runtime_exe_path: crate::config::AppConfig::runtime_exe_path()
                .to_string_lossy()
                .to_string(),
            pipe_name: sync_pipe_full_path(),
        };
    }

    let exe = ensure_runtime_exe_installed();
    let exe_display = exe.to_string_lossy().to_string();

    // 1. Antigravity native plugin (`plugin.json` + root `hooks.json` + `mcp_config.json` + `sidecars/desktop-bridge/sidecar.json`)
    let mut ag_ok = false;
    if home.join(".gemini").is_dir() {
        let manifest = serde_json::to_string_pretty(&serde_json::json!({
            "name": PLUGIN_DIR_NAME,
            "description": "Anything-to-Prompt companion bar launcher, settings bridge, silent Desktop messaging sidecar, and real-time workspace transcript sync."
        }))
        .unwrap_or_default();
        let hooks = build_antigravity_hooks_json(&exe);
        let mcp = build_antigravity_mcp_json(&exe);
        let sidecar_cfg = serde_json::to_string_pretty(&serde_json::json!({
            "display_name": "Anything-to-Prompt Desktop Bridge",
            "description": "Silently delivers prompts from Anything-to-Prompt into existing Antigravity Desktop conversations via official agentapi.",
            "command": exe.to_string_lossy(),
            "args": ["--antigravity-sidecar"],
            "restart_policy": "always"
        }))
        .unwrap_or_default();
        let w1 = write_if_changed(&ag_dir.join("plugin.json"), &manifest);
        let w2 = write_if_changed(&ag_dir.join("hooks.json"), &hooks);
        let w3 = write_if_changed(&ag_dir.join("mcp_config.json"), &mcp);
        let w4 = write_if_changed(
            &ag_dir
                .join("sidecars")
                .join("desktop-bridge")
                .join("sidecar.json"),
            &sidecar_cfg,
        );
        enable_antigravity_sidecar_in_config_with_fallback(
            &home,
            enable_ag_sidecar,
            crate::harness::latest_antigravity_desktop_project_id(),
        );
        ag_ok = w1.is_ok() && w2.is_ok() && w3.is_ok() && w4.is_ok();
        if ag_ok {
            log::info!("Synced Antigravity companion plugin + sidecar at {}", ag_dir.display());
        }
    }

    // 2. Claude Code native skills-dir plugin (`.claude-plugin/plugin.json` + `hooks/hooks.json` + `.mcp.json`)
    let mut cc_ok = false;
    if home.join(".claude").is_dir() {
        let manifest = serde_json::to_string_pretty(&serde_json::json!({
            "name": PLUGIN_DIR_NAME,
            "version": env!("CARGO_PKG_VERSION"),
            "description": "Anything-to-Prompt companion bar launcher, settings bridge, and real-time workspace transcript sync.",
            "author": {
                "name": "Anything-to-Prompt"
            }
        }))
        .unwrap_or_default();
        let hooks = build_claude_code_hooks_json(&exe);
        let mcp = build_claude_code_mcp_json(&exe);
        let w1 = write_if_changed(&cc_dir.join(".claude-plugin").join("plugin.json"), &manifest);
        let w2 = write_if_changed(&cc_dir.join("hooks").join("hooks.json"), &hooks);
        let w3 = write_if_changed(&cc_dir.join(".mcp.json"), &mcp);
        cc_ok = w1.is_ok() && w2.is_ok() && w3.is_ok();
        if cc_ok {
            log::info!("Synced Claude Code companion plugin at {}", cc_dir.display());
        }
    }

    // 3. Codex native plugin bundle (`.codex-plugin/plugin.json` + `.mcp.json`) + zero-invasion JSONL live watch
    let mut cx_ok = false;
    if has_codex {
        let manifest = serde_json::to_string_pretty(&serde_json::json!({
            "version": env!("CARGO_PKG_VERSION"),
            "name": PLUGIN_DIR_NAME,
            "mcpServers": "./.mcp.json",
            "description": "Anything-to-Prompt companion bar launcher and settings bridge for Codex.",
            "author": "Anything-to-Prompt",
            "license": "MIT"
        }))
        .unwrap_or_default();
        let mcp = build_codex_mcp_json(&exe);
        let w1 = write_if_changed(&cx_dir.join(".codex-plugin").join("plugin.json"), &manifest);
        let w2 = write_if_changed(&cx_dir.join(".mcp.json"), &mcp);
        cx_ok = w1.is_ok() && w2.is_ok();
        if cx_ok {
            log::info!("Synced Codex companion plugin at {}", cx_dir.display());
        }
    }

    ExternalSyncPluginStatus {
        enabled: true,
        dsh_plugin: dsh_ok,
        antigravity_plugin: ag_ok,
        claude_code_plugin: cc_ok,
        codex_plugin: cx_ok,
        codex_live_watch: has_codex,
        runtime_exe_path: exe_display,
        pipe_name: sync_pipe_full_path(),
    }
}

pub fn query_external_sync_status(enabled: bool) -> ExternalSyncPluginStatus {
    let staged_dsh_ok = crate::plugin_sync::standalone_dsh_bundle_dir()
        .map(|d| d.join("package.json").is_file())
        .unwrap_or(false);
    let profile_dsh_ok = crate::config::AppConfig::dsh_home_dir()
        .join("profiles")
        .join("web")
        .join("local-plugins")
        .join("anything-to-prompt")
        .join("package.json")
        .is_file();
    let dsh_ok = staged_dsh_ok || profile_dsh_ok;
    let runtime_exe = crate::config::AppConfig::runtime_exe_path()
        .to_string_lossy()
        .to_string();
    let Some(home) = dirs::home_dir() else {
        return ExternalSyncPluginStatus {
            enabled,
            dsh_plugin: dsh_ok,
            antigravity_plugin: false,
            claude_code_plugin: false,
            codex_plugin: false,
            codex_live_watch: false,
            runtime_exe_path: runtime_exe,
            pipe_name: sync_pipe_full_path(),
        };
    };
    ExternalSyncPluginStatus {
        enabled,
        dsh_plugin: dsh_ok,
        antigravity_plugin: antigravity_plugin_dir(&home).join("hooks.json").is_file(),
        claude_code_plugin: claude_code_plugin_dir(&home)
            .join("hooks")
            .join("hooks.json")
            .is_file(),
        codex_plugin: codex_plugin_dir(&home)
            .join(".codex-plugin")
            .join("plugin.json")
            .is_file(),
        codex_live_watch: enabled && home.join(".codex").is_dir(),
        runtime_exe_path: runtime_exe,
        pipe_name: sync_pipe_full_path(),
    }
}

pub fn push_harness_sync_to_bar(app: &AppHandle, payload: &HarnessSyncPayload) {
    if let Some(bar_win) = app.get_webview_window("bar") {
        if let Ok(json) = serde_json::to_string(payload) {
            let js = format!(
                "(function(){{ if (typeof window.__DSB_HARNESS_SYNC__ === 'function') {{ window.__DSB_HARNESS_SYNC__({json}); }} }})();"
            );
            let _ = bar_win.eval(&js);
        }
    }
}

pub fn push_harness_state_sync_to_bar(app: &AppHandle, harness: &str, reason: &str) {
    if let Some(bar_win) = app.get_webview_window("bar") {
        let payload = serde_json::json!({
            "harness": harness,
            "reason": reason,
            "updatedAtMs": now_ms(),
        });
        crate::window::push_bar_lifecycle(&bar_win, "harness-state-sync", payload);
    }
}

fn codex_live_state_signature(home: &Path) -> Vec<(i64, u64)> {
    let dir = home.join(".codex");
    let files = [
        "config.toml",
        "state_5.sqlite",
        "state_5.sqlite-wal",
        ".codex-global-state.sqlite",
        ".codex-global-state.sqlite-wal",
        "models_cache.json",
    ];
    files
        .iter()
        .map(|name| file_sig(&dir.join(name)).unwrap_or((0, 0)))
        .collect()
}

fn file_sig(path: &Path) -> Option<(i64, u64)> {
    let meta = fs::metadata(path).ok()?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    Some((mtime, meta.len()))
}

fn title_from_messages(msgs: &[ExternalChatMessage], fallback: &str) -> String {
    if let Some(first_user) = msgs.iter().find(|m| m.role == "user" && !m.text.trim().is_empty()) {
        return sanitize_title(&first_user.text, fallback);
    }
    fallback.to_string()
}

fn build_sync_payload_from_hook(notice: &HookSyncNotice) -> Option<HarnessSyncPayload> {
    let harness = notice.harness.as_str();
    let session_id = notice.session_id.clone().unwrap_or_default();
    if session_id.is_empty() && notice.transcript_path.is_none() {
        return None;
    }

    let mut messages: Vec<ExternalChatMessage> = Vec::new();
    if let Some(ref tp) = notice.transcript_path {
        if let Ok(raw) = fs::read_to_string(tp) {
            messages = match harness {
                "antigravity" => parse_antigravity_transcript_lines(&raw),
                "claude_code" => parse_claude_code_transcript_lines(&raw),
                "codex" => parse_codex_rollout_lines(&raw),
                _ => Vec::new(),
            };
        }
    }
    if messages.is_empty() && !session_id.is_empty() {
        let kind = crate::harness::HarnessKind::parse(harness);
        messages = crate::harness::load_external_messages(kind, &session_id);
    }

    // Append in-flight user/assistant text from hook payload if async JSONL flush hasn't caught up yet
    if let Some(ref user_txt) = notice.last_user_input {
        let already_last = messages
            .last()
            .map(|m| m.role == "user" && m.text.trim() == user_txt.trim())
            .unwrap_or(false);
        if !already_last && notice.event.to_ascii_lowercase().contains("prompt") {
            messages.push(ExternalChatMessage {
                id: format!("hook-u-{}", notice.timestamp_ms),
                role: "user".to_string(),
                text: user_txt.clone(),
                streaming: false,
            });
        }
    }
    if let Some(ref asst_txt) = notice.last_assistant_message {
        let already_last = messages
            .last()
            .map(|m| m.role == "assistant" && m.text.trim() == asst_txt.trim())
            .unwrap_or(false);
        if !already_last {
            messages.push(ExternalChatMessage {
                id: format!("hook-a-{}", notice.timestamp_ms),
                role: "assistant".to_string(),
                text: asst_txt.clone(),
                streaming: false,
            });
        }
    }

    let mut ws_path = notice.cwd.clone().unwrap_or_default();
    let mut ws_label = if ws_path.is_empty() {
        match harness {
            "antigravity" => "CLI Project".to_string(),
            "claude_code" => "Claude Code".to_string(),
            _ => "Codex".to_string(),
        }
    } else {
        basename_of_path(&ws_path)
    };
    let mut ws_id = if harness == "antigravity" && ws_path.is_empty() {
        "default-cli-project".to_string()
    } else {
        ws_path.clone()
    };

    let fallback_title = format!("{ws_label} · 实时会话");
    let mut title = title_from_messages(&messages, &fallback_title);
    let mut title_authoritative = false;

    if harness == "antigravity" && !session_id.is_empty() {
        if let Some((db_ws_id, db_ws_path, db_ws_label, db_title)) =
            crate::harness::lookup_antigravity_conversation_meta(&session_id)
        {
            if !db_ws_id.is_empty() {
                ws_id = db_ws_id;
            }
            if !db_ws_path.is_empty() {
                ws_path = db_ws_path;
            }
            if !db_ws_label.is_empty() {
                ws_label = db_ws_label;
            }
            if !db_title.is_empty() {
                title = db_title;
                title_authoritative = true;
            }
        }
    }

    Some(HarnessSyncPayload {
        harness: harness.to_string(),
        workspace_id: ws_id,
        workspace_path: ws_path,
        workspace_label: ws_label,
        session_id,
        title,
        title_authoritative,
        messages,
        running: notice.running.unwrap_or(false),
        source: "hook".to_string(),
        updated_at_ms: notice.timestamp_ms,
    })
}

fn create_inbound_sync_pipe(pipe_full: &str) -> Option<HANDLE> {
    let pipe_w = to_wide(pipe_full);
    let sid = current_user_sid_string()?;
    let sddl = format!("D:(A;;GA;;;{sid})S:(ML;;NW;;;ME)");
    let sddl_w = to_wide(&sddl);
    let mut sd = PSECURITY_DESCRIPTOR::default();
    let ok = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl_w.as_ptr()),
            SDDL_REVISION_1,
            &mut sd,
            None,
        )
        .is_ok()
    };
    if !ok || sd.0.is_null() {
        return None;
    }
    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0,
        bInheritHandle: false.into(),
    };

    let handle_res = unsafe {
        CreateNamedPipeW(
            PCWSTR(pipe_w.as_ptr()),
            PIPE_ACCESS_INBOUND,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            16,
            0,
            65536,
            0,
            Some(&sa),
        )
    };
    unsafe {
        let _ = LocalFree(Some(HLOCAL(sd.0)));
    }

    if handle_res != INVALID_HANDLE_VALUE && !handle_res.0.is_null() {
        Some(handle_res)
    } else {
        None
    }
}

fn find_newest_codex_rollout(home: &Path) -> Option<(PathBuf, i64, u64)> {
    let sessions_root = home.join(".codex").join("sessions");
    let mut newest_year: Option<PathBuf> = None;
    let mut best_y = String::new();
    for entry in fs::read_dir(&sessions_root).ok()?.flatten() {
        if entry.path().is_dir() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name >= best_y {
                best_y = name;
                newest_year = Some(entry.path());
            }
        }
    }
    let year_dir = newest_year?;
    let mut newest_month: Option<PathBuf> = None;
    let mut best_m = String::new();
    for entry in fs::read_dir(&year_dir).ok()?.flatten() {
        if entry.path().is_dir() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name >= best_m {
                best_m = name;
                newest_month = Some(entry.path());
            }
        }
    }
    let month_dir = newest_month?;
    let mut day_dirs: Vec<(String, PathBuf)> = fs::read_dir(&month_dir)
        .ok()?
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| (e.file_name().to_string_lossy().to_string(), e.path()))
        .collect();
    day_dirs.sort_by(|a, b| b.0.cmp(&a.0));

    // Check up to the 2 most recent day folders so midnight rollovers never miss
    let mut best: Option<(PathBuf, i64, u64)> = None;
    for (_, day_dir) in day_dirs.into_iter().take(2) {
        let Ok(files) = fs::read_dir(&day_dir) else {
            continue;
        };
        for f in files.flatten() {
            let p = f.path();
            if p.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                continue;
            }
            if let Some((mtime, len)) = file_sig(&p) {
                if len > 0 && best.as_ref().map(|b| mtime > b.1).unwrap_or(true) {
                    best = Some((p, mtime, len));
                }
            }
        }
    }
    best
}

fn parse_codex_rollout_meta(raw: &str) -> (String, String) {
    for line in raw.lines().take(20) {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line.trim()) else {
            continue;
        };
        if v.get("type").and_then(|t| t.as_str()) == Some("session_meta") {
            if let Some(p) = v.get("payload") {
                let id = p
                    .get("id")
                    .and_then(|s| s.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let cwd = p
                    .get("cwd")
                    .and_then(|s| s.as_str())
                    .map(clean_windows_path)
                    .unwrap_or_default();
                if !id.is_empty() {
                    return (id, cwd);
                }
            }
        }
    }
    (String::new(), String::new())
}

fn find_newest_claude_jsonl(home: &Path) -> Option<(PathBuf, i64, u64)> {
    let projects_root = home.join(".claude").join("projects");
    let mut best: Option<(PathBuf, i64, u64)> = None;
    for proj in fs::read_dir(&projects_root).ok()?.flatten() {
        let pp = proj.path();
        if !pp.is_dir() {
            continue;
        }
        let Ok(files) = fs::read_dir(&pp) else {
            continue;
        };
        for f in files.flatten() {
            let fp = f.path();
            if fp.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                continue;
            }
            let stem = fp.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            if stem.starts_with("agent-") {
                continue;
            }
            if let Some((mtime, len)) = file_sig(&fp) {
                if len > 0 && best.as_ref().map(|b| mtime > b.1).unwrap_or(true) {
                    best = Some((fp, mtime, len));
                }
            }
        }
    }
    best
}

fn parse_claude_jsonl_meta(raw: &str, fallback_stem: &str) -> (String, String) {
    let mut sid = fallback_stem.to_string();
    let mut cwd = String::new();
    for line in raw.lines().take(60) {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line.trim()) else {
            continue;
        };
        if let Some(s) = v.get("sessionId").and_then(|x| x.as_str()) {
            if !s.trim().is_empty() {
                sid = s.trim().to_string();
            }
        }
        if cwd.is_empty() {
            if let Some(c) = v.get("cwd").and_then(|x| x.as_str()) {
                if !c.trim().is_empty() {
                    cwd = clean_windows_path(c);
                }
            }
        }
        if !cwd.is_empty() && !sid.is_empty() {
            break;
        }
    }
    (sid, cwd)
}

fn find_newest_antigravity_transcript(home: &Path) -> Option<(PathBuf, String, i64, u64)> {
    let mut best: Option<(PathBuf, String, i64, u64)> = None;
    for sub in ["antigravity", "antigravity-cli"] {
        let brain = home.join(".gemini").join(sub).join("brain");
        let Ok(entries) = fs::read_dir(&brain) else {
            continue;
        };
        for ent in entries.flatten() {
            let dir = ent.path();
            if !dir.is_dir() {
                continue;
            }
            let cid = ent.file_name().to_string_lossy().to_string();
            let tp = dir
                .join(".system_generated")
                .join("logs")
                .join("transcript.jsonl");
            if let Some((mtime, len)) = file_sig(&tp) {
                if len > 0 && best.as_ref().map(|b| mtime > b.2).unwrap_or(true) {
                    best = Some((tp, cid, mtime, len));
                }
            }
        }
    }
    best
}

fn compute_mtime_age_secs(mtime_ms: i64) -> u64 {
    if mtime_ms <= 0 {
        return u64::MAX;
    }
    let now = now_ms();
    if now <= mtime_ms {
        0
    } else {
        ((now - mtime_ms) / 1000) as u64
    }
}

pub(crate) fn parse_antigravity_run_state_value(val: &serde_json::Value) -> Option<bool> {
    let rs = val
        .pointer("/conversation/state/runState")
        .or_else(|| val.pointer("/state/runState"))
        .or_else(|| val.get("runState"))
        .and_then(|v| v.as_str())?
        .trim();
    match rs {
        "RUN_STATE_RUNNING" => Some(true),
        "RUN_STATE_IDLE" | "RUN_STATE_CANCELLING" => Some(false),
        _ => None,
    }
}

/// Fast single-shot probe over the already-running Antigravity Plugin Sidecar pipe.
/// Never sleeps/retries on `SIDE_OFFLINE` and never spawns Antigravity.
pub fn query_antigravity_conversation_running(conversation_id: &str) -> Option<bool> {
    let sid = conversation_id.trim();
    if sid.is_empty() || sid == "__new__" {
        return None;
    }
    let req = AntigravitySidecarRequest {
        action: "get_conversation_run_state".to_string(),
        conversation_id: Some(sid.to_string()),
        ..Default::default()
    };
    let pipe_path = antigravity_sidecar_pipe_full_path();
    let payload = serde_json::to_string(&req).ok()?;
    let mut file = OpenOptions::new().read(true).write(true).open(&pipe_path).ok()?;
    file.write_all(payload.as_bytes()).ok()?;
    file.write_all(b"\n").ok()?;
    file.flush().ok()?;
    let mut reader = BufReader::new(file);
    let mut resp_line = String::new();
    reader.read_line(&mut resp_line).ok()?;
    let resp = serde_json::from_str::<AntigravitySidecarResponse>(resp_line.trim()).ok()?;
    if resp.ok {
        resp.running
    } else {
        None
    }
}

/// Starts two lightweight daemon threads inside Anything-to-Prompt:
/// 1. Named Pipe receiver (`\\.\pipe\atp-harness-sync-v1`) for instant (<10ms) hook push from Antigravity / Claude Code plugins.
/// 2. Zero-invasion read-only JSONL tail watcher (650ms cadence) across Codex / Claude Code / Antigravity so live desktop & terminal conversations stream into the bar automatically.
pub fn start_live_sync_services(app: AppHandle, enabled_flag: Arc<AtomicBool>) {
    // Thread 1: Named Pipe hook event listener
    let app_pipe = app.clone();
    let flag_pipe = enabled_flag.clone();
    let _ = std::thread::Builder::new()
        .name("atp-sync-pipe".to_string())
        .spawn(move || {
            let full_pipe = sync_pipe_full_path();
            loop {
                let Some(handle) = create_inbound_sync_pipe(&full_pipe) else {
                    std::thread::sleep(Duration::from_millis(800));
                    continue;
                };
                let connected = unsafe {
                    match ConnectNamedPipe(handle, None) {
                        Ok(()) => true,
                        Err(e) => {
                            let win_err = windows::core::Error::from_thread();
                            win_err.code().0 as u32 == 0x80070217 || e.code().0 as u32 == 0x80070217
                        }
                    }
                };
                if !connected {
                    unsafe {
                        let _ = CloseHandle(handle);
                    }
                    continue;
                }
                let mut file = unsafe { std::fs::File::from_raw_handle(handle.0) };
                {
                    let reader = BufReader::new(&mut file);
                    for line in reader.lines().map_while(Result::ok) {
                        let trimmed = line.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        if let Ok(ctrl) = serde_json::from_str::<PipeControlCommand>(trimmed) {
                            crate::handle_pipe_control_command(
                                &app_pipe,
                                &ctrl.control,
                                ctrl.arg.as_deref(),
                            );
                            continue;
                        }
                        if !flag_pipe.load(Ordering::Acquire) {
                            continue;
                        }
                        if let Ok(notice) = serde_json::from_str::<HookSyncNotice>(trimmed) {
                            if let Some(payload) = build_sync_payload_from_hook(&notice) {
                                push_harness_sync_to_bar(&app_pipe, &payload);
                            }
                        }
                    }
                }
                unsafe {
                    // Disconnect while `file` still owns `handle` (prevents Use-After-Close!).
                    let _ = DisconnectNamedPipe(handle);
                }
                drop(file);
            }
        });

    // Thread 2: Zero-invasion read-only live JSONL watcher (Codex + Claude Code + Antigravity)
    let app_watch = app;
    let flag_watch = enabled_flag;
    let _ = std::thread::Builder::new()
        .name("atp-sync-tail".to_string())
        .spawn(move || {
            let Some(home) = dirs::home_dir() else {
                return;
            };
            // Seed initial baselines so existing historical files do not fire spurious sync events on boot
            let mut seen: HashMap<String, (PathBuf, i64, u64)> = HashMap::new();
            if let Some((p, mt, ln)) = find_newest_codex_rollout(&home) {
                seen.insert("codex".to_string(), (p, mt, ln));
            }
            if let Some((p, mt, ln)) = find_newest_claude_jsonl(&home) {
                seen.insert("claude_code".to_string(), (p, mt, ln));
            }
            if let Some((p, _, mt, ln)) = find_newest_antigravity_transcript(&home) {
                seen.insert("antigravity".to_string(), (p, mt, ln));
            }
            let mut last_codex_state_sig = codex_live_state_signature(&home);
            let mut ag_last_running: Option<(PathBuf, String, bool)> = None;

            let push_antigravity_transcript_sync =
                |app_handle: &AppHandle, p: &Path, cid: &str, mt: i64, running_override: Option<bool>| -> Option<bool> {
                    let raw = fs::read_to_string(p).ok()?;
                    let msgs = parse_antigravity_transcript_lines(&raw);
                    if cid.is_empty() || msgs.is_empty() {
                        return None;
                    }
                    let (ws_id, ws_path, ws_label, title, title_authoritative) =
                        if let Some((db_ws_id, db_ws_path, db_ws_label, db_title)) =
                            crate::harness::lookup_antigravity_conversation_meta(cid)
                        {
                            let has_title = !db_title.is_empty();
                            (
                                db_ws_id,
                                db_ws_path,
                                db_ws_label,
                                if has_title {
                                    db_title
                                } else {
                                    title_from_messages(&msgs, "Antigravity 实时对话")
                                },
                                has_title,
                            )
                        } else {
                            (
                                "default-cli-project".to_string(),
                                String::new(),
                                "Antigravity".to_string(),
                                title_from_messages(&msgs, "Antigravity 实时对话"),
                                false,
                            )
                        };
                    let age_secs = compute_mtime_age_secs(mt);
                    let ag_running = running_override
                        .or_else(|| query_antigravity_conversation_running(cid))
                        .unwrap_or_else(|| {
                            crate::harness::infer_antigravity_transcript_running(&raw, age_secs)
                        });
                    let payload = HarnessSyncPayload {
                        harness: "antigravity".to_string(),
                        workspace_id: ws_id,
                        workspace_path: ws_path,
                        workspace_label: ws_label,
                        session_id: cid.to_string(),
                        title,
                        title_authoritative,
                        messages: msgs,
                        running: ag_running,
                        source: "watch".to_string(),
                        updated_at_ms: mt,
                    };
                    push_harness_sync_to_bar(app_handle, &payload);
                    Some(ag_running)
                };

            loop {
                std::thread::sleep(Duration::from_millis(650));
                if !flag_watch.load(Ordering::Acquire) {
                    continue;
                }

                // 0. Codex live config/settings/DB watcher (syncs Desktop model/effort/fast/permissions/plugins into ATP <700ms)
                let cur_codex_state_sig = codex_live_state_signature(&home);
                if cur_codex_state_sig != last_codex_state_sig {
                    last_codex_state_sig = cur_codex_state_sig;
                    let now_u = now_ms().max(0) as u64;
                    let last_wb = crate::harness::last_codex_writeback_ms();
                    if now_u.saturating_sub(last_wb) > 1500 {
                        push_harness_state_sync_to_bar(&app_watch, "codex", "codex_state_changed");
                    }
                }

                // 1. Codex live rollout watcher
                if let Some((p, mt, ln)) = find_newest_codex_rollout(&home) {
                    let changed = seen
                        .get("codex")
                        .map(|(op, omt, oln)| *op != p || mt > *omt || ln != *oln)
                        .unwrap_or(true);
                    if changed {
                        seen.insert("codex".to_string(), (p.clone(), mt, ln));
                        if let Ok(raw) = fs::read_to_string(&p) {
                            let (sid, cwd) = parse_codex_rollout_meta(&raw);
                            let msgs = parse_codex_rollout_lines(&raw);
                            if !sid.is_empty() && !msgs.is_empty() {
                                let label = if cwd.is_empty() {
                                    "Codex".to_string()
                                } else {
                                    basename_of_path(&cwd)
                                };
                                let db_name = crate::harness::lookup_codex_thread_name(&sid);
                                let title_authoritative = db_name.is_some();
                                let title = db_name
                                    .unwrap_or_else(|| title_from_messages(&msgs, &label));
                                let age_secs = compute_mtime_age_secs(mt);
                                let payload = HarnessSyncPayload {
                                    harness: "codex".to_string(),
                                    workspace_id: cwd.clone(),
                                    workspace_path: cwd,
                                    workspace_label: label.clone(),
                                    session_id: sid,
                                    title,
                                    title_authoritative,
                                    running: crate::harness::infer_codex_rollout_running(&raw, age_secs),
                                    messages: msgs,
                                    source: "watch".to_string(),
                                    updated_at_ms: mt,
                                };
                                push_harness_sync_to_bar(&app_watch, &payload);
                            }
                        }
                    }
                }

                // 2. Claude Code live JSONL watcher
                if let Some((p, mt, ln)) = find_newest_claude_jsonl(&home) {
                    let changed = seen
                        .get("claude_code")
                        .map(|(op, omt, oln)| *op != p || mt > *omt || ln != *oln)
                        .unwrap_or(true);
                    if changed {
                        seen.insert("claude_code".to_string(), (p.clone(), mt, ln));
                        if let Ok(raw) = fs::read_to_string(&p) {
                            let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                            let (sid, cwd) = parse_claude_jsonl_meta(&raw, stem);
                            let msgs = parse_claude_code_transcript_lines(&raw);
                            if !sid.is_empty() && !msgs.is_empty() {
                                let label = if cwd.is_empty() {
                                    "Claude Code".to_string()
                                } else {
                                    basename_of_path(&cwd)
                                };
                                let age_secs = compute_mtime_age_secs(mt);
                                let payload = HarnessSyncPayload {
                                    harness: "claude_code".to_string(),
                                    workspace_id: cwd.clone(),
                                    workspace_path: cwd,
                                    workspace_label: label.clone(),
                                    session_id: sid,
                                    title: title_from_messages(&msgs, &label),
                                    title_authoritative: false,
                                    running: crate::harness::infer_claude_jsonl_running(&raw, age_secs),
                                    messages: msgs,
                                    source: "watch".to_string(),
                                    updated_at_ms: mt,
                                };
                                push_harness_sync_to_bar(&app_watch, &payload);
                            }
                        }
                    }
                }

                // 3. Antigravity live transcript watcher
                if let Some((p, cid, mt, ln)) = find_newest_antigravity_transcript(&home) {
                    let changed = seen
                        .get("antigravity")
                        .map(|(op, omt, oln)| *op != p || mt > *omt || ln != *oln)
                        .unwrap_or(true);
                    if changed {
                        seen.insert("antigravity".to_string(), (p.clone(), mt, ln));
                        if let Some(ag_running) =
                            push_antigravity_transcript_sync(&app_watch, &p, &cid, mt, None)
                        {
                            ag_last_running = Some((p, cid, ag_running));
                        }
                    } else if let Some((ref rp, ref rcid, true)) = ag_last_running {
                        if let Some(false) = query_antigravity_conversation_running(rcid) {
                            let rp_owned = rp.clone();
                            let rcid_owned = rcid.clone();
                            let _ = push_antigravity_transcript_sync(
                                &app_watch,
                                &rp_owned,
                                &rcid_owned,
                                mt,
                                Some(false),
                            );
                            ag_last_running = Some((rp_owned, rcid_owned, false));
                        }
                    }
                }
            }
        });
}

pub fn antigravity_sidecar_pipe_full_path() -> String {
    format!(r"\\.\pipe\{ANTIGRAVITY_SIDECAR_PIPE_SHORT}")
}

fn sidecar_project_exists_in_gemini(home: &Path, project_id: &str) -> bool {
    let clean = project_id.trim();
    if clean.is_empty()
        || !clean
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return false;
    }
    home.join(".gemini")
        .join("config")
        .join("projects")
        .join(format!("{clean}.json"))
        .is_file()
}

pub(crate) fn enable_antigravity_sidecar_in_config_with_fallback(
    home: &Path,
    enable: bool,
    fallback_project_id: Option<String>,
) {
    let cfg_path = home.join(".gemini").join("config").join("config.json");
    let mut root: serde_json::Value = if cfg_path.exists() {
        let Ok(raw) = fs::read_to_string(&cfg_path) else {
            log::warn!(
                "[ATP-SYNC] unable to read Antigravity config {}; refusing to overwrite",
                cfg_path.display()
            );
            return;
        };
        let cleaned = raw.trim_start_matches('\u{feff}').trim();
        if cleaned.is_empty() {
            serde_json::json!({})
        } else {
            match serde_json::from_str(cleaned) {
                Ok(v) => v,
                Err(e) => {
                    log::error!(
                        "[ATP-SYNC] refusing to overwrite corrupt Antigravity config {}: {e}",
                        cfg_path.display()
                    );
                    return;
                }
            }
        }
    } else {
        if !enable {
            return;
        }
        serde_json::json!({})
    };
    let Some(obj) = root.as_object_mut() else {
        return;
    };
    let sidecars = obj
        .entry("sidecars")
        .or_insert_with(|| serde_json::json!({}));
    let Some(sc_map) = sidecars.as_object_mut() else {
        return;
    };
    if !enable {
        if let Some(entry) = sc_map.get_mut(ANTIGRAVITY_SIDECAR_ID).and_then(|v| v.as_object_mut()) {
            entry.insert("enabled".to_string(), serde_json::Value::Bool(false));
        }
    } else {
        let entry = sc_map
            .entry(ANTIGRAVITY_SIDECAR_ID)
            .or_insert_with(|| serde_json::json!({}));
        if let Some(em) = entry.as_object_mut() {
            em.insert("enabled".to_string(), serde_json::Value::Bool(true));
            let has_valid_pid = em
                .get("projectId")
                .and_then(|v| v.as_str())
                .map(|s| sidecar_project_exists_in_gemini(home, s))
                .unwrap_or(false);
            if !has_valid_pid {
                if let Some(pid) = fallback_project_id.filter(|p| !p.trim().is_empty()) {
                    em.insert("projectId".to_string(), serde_json::Value::String(pid));
                }
            }
        }
    }
    if let Ok(pretty) = serde_json::to_string_pretty(&root) {
        let _ = write_if_changed(&cfg_path, &pretty);
    }
}

fn enable_antigravity_sidecar_in_config(home: &Path, enable: bool) {
    enable_antigravity_sidecar_in_config_with_fallback(
        home,
        enable,
        crate::harness::latest_antigravity_desktop_project_id(),
    );
}

/// Removes `ANTIGRAVITY_SIDECAR_ID` from `~/.gemini/config/config.json`'s `"sidecars"` object
/// using BOM-safe parsing and refuses to overwrite corrupt JSON.
pub(crate) fn remove_antigravity_sidecar_entry(home: &Path) {
    let cfg_path = home.join(".gemini").join("config").join("config.json");
    if !cfg_path.is_file() {
        return;
    }
    let Ok(raw) = fs::read_to_string(&cfg_path) else {
        log::warn!(
            "[ATP-SYNC] unable to read Antigravity config {}; refusing to modify",
            cfg_path.display()
        );
        return;
    };
    let cleaned = raw.trim_start_matches('\u{feff}').trim();
    if cleaned.is_empty() {
        return;
    }
    let mut root: serde_json::Value = match serde_json::from_str(cleaned) {
        Ok(v) => v,
        Err(e) => {
            log::error!(
                "[ATP-SYNC] refusing to modify corrupt Antigravity config {}: {e}",
                cfg_path.display()
            );
            return;
        }
    };
    let Some(sc_map) = root.get_mut("sidecars").and_then(|v| v.as_object_mut()) else {
        return;
    };
    if sc_map.remove(ANTIGRAVITY_SIDECAR_ID).is_some() {
        if let Ok(pretty) = serde_json::to_string_pretty(&root) {
            let _ = write_if_changed(&cfg_path, &pretty);
        }
    }
}

pub fn is_antigravity_sidecar_configured() -> bool {
    let Some(home) = dirs::home_dir() else {
        return false;
    };
    let sc_json = antigravity_plugin_dir(&home)
        .join("sidecars")
        .join("desktop-bridge")
        .join("sidecar.json");
    if !sc_json.is_file() {
        return false;
    }
    let cfg_path = home.join(".gemini").join("config").join("config.json");
    let Ok(raw) = fs::read_to_string(&cfg_path) else {
        return false;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return false;
    };
    v.get("sidecars")
        .and_then(|s| s.get(ANTIGRAVITY_SIDECAR_ID))
        .and_then(|e| e.get("enabled"))
        .and_then(|b| b.as_bool())
        == Some(true)
}

pub fn is_antigravity_sidecar_project_id_valid() -> bool {
    let Some(home) = dirs::home_dir() else {
        return false;
    };
    let cfg_path = home.join(".gemini").join("config").join("config.json");
    let Ok(raw) = fs::read_to_string(&cfg_path) else {
        return false;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return false;
    };
    v.get("sidecars")
        .and_then(|s| s.get(ANTIGRAVITY_SIDECAR_ID))
        .and_then(|e| e.get("projectId"))
        .and_then(|p| p.as_str())
        .is_some_and(|pid| sidecar_project_exists_in_gemini(&home, pid))
}

pub fn set_antigravity_sidecar_enabled(enable: bool) -> Result<(), String> {
    let Some(home) = dirs::home_dir() else {
        return Err("未找到用户主目录".to_string());
    };
    if enable {
        let _ = apply_external_sync_plugins_with_ag(true, true);
    } else {
        enable_antigravity_sidecar_in_config_with_fallback(&home, false, None);
    }
    Ok(())
}

/// Resolves the direct executable and leading subcommand for Antigravity's official `agentapi`.
/// Checks `ANTIGRAVITY_AGENTAPI_EXE` and `%LOCALAPPDATA%\Programs\Antigravity\resources\bin\language_server.exe`
/// first, then falls back to `PATH` and `~/.gemini/antigravity/bin`.
fn resolve_agentapi_command() -> Option<(PathBuf, Vec<String>)> {
    if let Ok(env_exe) = std::env::var("ANTIGRAVITY_AGENTAPI_EXE") {
        let p = PathBuf::from(env_exe.trim());
        if p.is_file() {
            let is_ls = p
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|s| s.eq_ignore_ascii_case("language_server.exe"));
            return Some((p, if is_ls { vec!["agentapi".to_string()] } else { Vec::new() }));
        }
    }
    if let Some(local_app) = dirs::data_local_dir() {
        let ls = local_app
            .join("Programs")
            .join("Antigravity")
            .join("resources")
            .join("bin")
            .join("language_server.exe");
        if ls.is_file() {
            return Some((ls, vec!["agentapi".to_string()]));
        }
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            for name in ["agentapi.exe", "agentapi.bat", "agentapi.cmd", "agentapi"] {
                let p = dir.join(name);
                if p.is_file() {
                    candidates.push(p);
                }
            }
        }
    }
    if let Some(home) = dirs::home_dir() {
        for name in ["agentapi.exe", "agentapi.bat", "agentapi.cmd"] {
            let p = home.join(".gemini").join("antigravity").join("bin").join(name);
            if p.is_file() {
                candidates.push(p);
            }
        }
    }
    for cand in candidates {
        let lower = cand.to_string_lossy().to_ascii_lowercase();
        if lower.ends_with(".exe") {
            return Some((cand, Vec::new()));
        }
        if lower.ends_with(".bat") || lower.ends_with(".cmd") {
            if let Ok(raw) = fs::read_to_string(&cand) {
                for line in raw.lines() {
                    let t = line.trim();
                    if t.is_empty() || t.to_ascii_lowercase().starts_with("@echo") {
                        continue;
                    }
                    if let Some(rest) = t.strip_prefix('"') {
                        if let Some(end_q) = rest.find('"') {
                            let exe_str = &rest[..end_q];
                            let exe_path = PathBuf::from(exe_str);
                            if exe_path.is_file() {
                                let after = rest[end_q + 1..].trim();
                                let leading: Vec<String> = after
                                    .split_whitespace()
                                    .take_while(|tok| !tok.contains('%'))
                                    .map(|s| s.to_string())
                                    .collect();
                                return Some((exe_path, leading));
                            }
                        }
                    }
                }
            }
        }
    }
    None
}

/// Guards against Windows's 32,767-char `CreateProcessW` command-line limit when passing
/// prompts containing many `[SW-TARGET v2]` JSON capsules to CLI tools like `agentapi`.
/// If `prompt` exceeds 24,000 UTF-16 code units, writes the full UTF-8 prompt to a temp file
/// and returns a compact reference prompt pointing to that file.
pub fn bound_cli_prompt_arg(prompt: &str) -> String {
    const MAX_CLI_UTF16_CHARS: usize = 24_000;
    let utf16_len = prompt.encode_utf16().count();
    if utf16_len <= MAX_CLI_UTF16_CHARS {
        return prompt.to_string();
    }
    let dir = std::env::temp_dir().join("atp-prompts");
    let _ = fs::create_dir_all(&dir);
    if let Ok(entries) = fs::read_dir(&dir) {
        let now = std::time::SystemTime::now();
        for entry in entries.flatten() {
            let p = entry.path();
            let fname = entry.file_name().to_string_lossy().to_string();
            if fname.starts_with("prompt-") && fname.ends_with(".md") {
                if let Ok(meta) = entry.metadata() {
                    if let Ok(modified) = meta.modified() {
                        if now.duration_since(modified).unwrap_or_default()
                            > Duration::from_secs(3600)
                        {
                            let _ = fs::remove_file(&p);
                        }
                    }
                }
            }
        }
    }
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let path = dir.join(format!("prompt-{}-{ts}.md", std::process::id()));
    if fs::write(&path, prompt).is_ok() {
        let preview: String = prompt.chars().take(1200).collect();
        return format!(
            "[提示：本次消息总长 {utf16_len} 字符，超过 Windows 命令行安全上限，完整正文与所有引用胶囊已写入文件，请先读取该文件再作答]\n完整内容路径: {}\n\n--- 前 1200 字预览 ---\n{}",
            path.display(),
            preview
        );
    }
    prompt.chars().take(16_000).collect()
}

fn run_command_with_timeout(
    mut cmd: Command,
    timeout: Duration,
) -> std::io::Result<std::process::Output> {
    use std::io::Read;
    let mut child = cmd
        .creation_flags(CREATE_NO_WINDOW.0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut out_pipe = child.stdout.take();
    let mut err_pipe = child.stderr.take();
    let out_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut r) = out_pipe {
            let _ = r.read_to_end(&mut buf);
        }
        buf
    });
    let err_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut r) = err_pipe {
            let _ = r.read_to_end(&mut buf);
        }
        buf
    });
    let deadline = std::time::Instant::now() + timeout;
    let status = loop {
        if let Some(st) = child.try_wait()? {
            break st;
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            let _ = out_thread.join();
            let _ = err_thread.join();
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                format!("agentapi 执行超时（>{}s）", timeout.as_secs()),
            ));
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let stdout = out_thread.join().unwrap_or_default();
    let stderr = err_thread.join().unwrap_or_default();
    Ok(std::process::Output {
        status,
        stdout,
        stderr,
    })
}

pub(crate) fn build_conversation_service_create_body(
    project_id: Option<&str>,
    title: Option<&str>,
    model: Option<&str>,
    prompt: Option<&str>,
) -> serde_json::Value {
    let mut map = serde_json::Map::new();
    if let Some(pid) = project_id
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "default-cli-project" && *s != "outside-of-project")
    {
        map.insert(
            "projectId".to_string(),
            serde_json::Value::String(pid.to_string()),
        );
    }
    if let Some(t) = title.map(str::trim).filter(|s| !s.is_empty()) {
        map.insert("title".to_string(), serde_json::Value::String(t.to_string()));
    }
    if let Some(m) = model.map(str::trim).filter(|s| !s.is_empty()) {
        map.insert("model".to_string(), serde_json::Value::String(m.to_string()));
    }
    if let Some(p) = prompt.map(str::trim).filter(|s| !s.is_empty()) {
        map.insert("prompt".to_string(), serde_json::json!([{ "text": p }]));
    }
    serde_json::Value::Object(map)
}

pub(crate) fn build_conversation_service_delete_body(conversation_id: &str) -> serde_json::Value {
    serde_json::json!({
        "conversationId": conversation_id.trim(),
    })
}

pub(crate) fn build_conversation_service_archive_body(conversation_id: &str) -> serde_json::Value {
    serde_json::json!({
        "conversationId": conversation_id.trim(),
        "annotations": {
            "archived": true
        }
    })
}

fn normalize_antigravity_ls_base(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    let with_scheme = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("http://{trimmed}")
    };
    if let Some(rest) = with_scheme.strip_prefix("http://localhost:") {
        format!("http://127.0.0.1:{rest}")
    } else if let Some(rest) = with_scheme.strip_prefix("https://localhost:") {
        format!("https://127.0.0.1:{rest}")
    } else if with_scheme == "http://localhost" {
        "http://127.0.0.1".to_string()
    } else if with_scheme == "https://localhost" {
        "https://127.0.0.1".to_string()
    } else {
        with_scheme
    }
}

fn call_conversation_service_json(
    method: &str,
    body: serde_json::Value,
) -> Option<Result<serde_json::Value, String>> {
    call_conversation_service_json_with_timeout(method, body, Duration::from_secs(15))
}

fn call_conversation_service_json_with_timeout(
    method: &str,
    body: serde_json::Value,
    timeout: Duration,
) -> Option<Result<serde_json::Value, String>> {
    let addr = std::env::var("ANTIGRAVITY_LS_ADDRESS")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())?;
    let token = std::env::var("ANTIGRAVITY_CSRF_TOKEN")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())?;

    let base = normalize_antigravity_ls_base(&addr);
    let url = format!("{base}/product.v1.ConversationService/{method}");

    let agent = ureq::AgentBuilder::new().timeout(timeout).build();
    let resp = match agent
        .post(&url)
        .set("Content-Type", "application/json")
        .set("Connect-Protocol-Version", "1")
        .set("x-antigravity-csrf-token", &token)
        .send_json(body)
    {
        Ok(r) => r,
        Err(ureq::Error::Status(code, r)) => {
            let txt = r.into_string().unwrap_or_default();
            return Some(Err(format!("{method} HTTP {code}: {txt}")));
        }
        Err(e) => return Some(Err(format!("{method} 请求失败: {e}"))),
    };

    let text = match resp.into_string() {
        Ok(t) => t,
        Err(e) => return Some(Err(format!("{method} 响应读取失败: {e}"))),
    };
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Some(Ok(serde_json::json!({})));
    }
    match serde_json::from_str::<serde_json::Value>(trimmed) {
        Ok(v) => Some(Ok(v)),
        Err(e) => Some(Err(format!("{method} 响应解析失败: {e}"))),
    }
}

pub(crate) fn call_conversation_service_create(
    project_id: Option<&str>,
    title: Option<&str>,
    model: Option<&str>,
    prompt: Option<&str>,
) -> Option<Result<String, String>> {
    let body = build_conversation_service_create_body(project_id, title, model, prompt);
    let val = match call_conversation_service_json("CreateConversation", body)? {
        Ok(v) => v,
        Err(first_err) => {
            let has_pid = project_id
                .map(str::trim)
                .is_some_and(|p| !p.is_empty() && p != "outside-of-project" && p != "default-cli-project");
            if has_pid {
                let fallback_body = build_conversation_service_create_body(None, title, model, prompt);
                match call_conversation_service_json("CreateConversation", fallback_body)? {
                    Ok(v2) => v2,
                    Err(_) => return Some(Err(first_err)),
                }
            } else {
                return Some(Err(first_err));
            }
        }
    };
    let cid = val
        .pointer("/conversation/id")
        .or_else(|| val.get("id"))
        .and_then(|s| s.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    match cid {
        Some(id) => Some(Ok(id)),
        None => Some(Err("CreateConversation 未返回 conversation.id".to_string())),
    }
}

pub fn build_agentapi_send_message_args(
    conversation_id: &str,
    prompt: &str,
    model: Option<&str>,
) -> Vec<String> {
    let mut args = vec!["send-message".to_string(), "--as-user".to_string()];
    if let Some(m) = model.map(|s| s.trim().replace('\0', "")).filter(|s| !s.is_empty()) {
        args.push(format!("--model={m}"));
    }
    args.push("--".to_string());
    args.push(conversation_id.trim().replace('\0', ""));
    args.push(prompt.to_string());
    args
}

pub fn parse_running_ids_from_list_conversations(val: &serde_json::Value) -> Vec<String> {
    val.get("conversations")
        .and_then(|c| c.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|conv| {
                    let st = conv.pointer("/state/runState").and_then(|s| s.as_str())?;
                    if st == "RUN_STATE_RUNNING" || st == "RUN_STATE_CANCELLING" {
                        conv.get("id")
                            .and_then(|s| s.as_str())
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                    } else {
                        None
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

fn call_conversation_service_rename(conversation_id: &str, title: &str) -> AntigravitySidecarResponse {
    let cid = conversation_id.trim();
    let clean_title = title.trim();
    if cid.is_empty() || clean_title.is_empty() {
        return AntigravitySidecarResponse {
            ok: false,
            error: Some("缺少 conversationId 或标题".to_string()),
            ..Default::default()
        };
    }
    match call_conversation_service_json(
        "UpdateConversation",
        serde_json::json!({
            "conversationId": cid,
            "annotations": { "title": clean_title }
        }),
    ) {
        Some(Ok(_)) => AntigravitySidecarResponse {
            ok: true,
            conversation_id: Some(cid.to_string()),
            ..Default::default()
        },
        Some(Err(e)) => AntigravitySidecarResponse {
            ok: false,
            error: Some(e),
            ..Default::default()
        },
        None => AntigravitySidecarResponse {
            ok: false,
            error: Some("Sidecar 环境变量未注入 ANTIGRAVITY_LS_ADDRESS / CSRF_TOKEN".to_string()),
            ..Default::default()
        },
    }
}

fn call_conversation_service_list_running() -> AntigravitySidecarResponse {
    match call_conversation_service_json_with_timeout(
        "ListConversations",
        serde_json::json!({ "pageSize": 50, "includeArchived": false }),
        Duration::from_secs(3),
    ) {
        Some(Ok(val)) => AntigravitySidecarResponse {
            ok: true,
            running_ids: parse_running_ids_from_list_conversations(&val),
            ..Default::default()
        },
        Some(Err(e)) => AntigravitySidecarResponse {
            ok: false,
            error: Some(e),
            ..Default::default()
        },
        None => AntigravitySidecarResponse {
            ok: false,
            error: Some("Sidecar 环境变量未注入 ANTIGRAVITY_LS_ADDRESS / CSRF_TOKEN".to_string()),
            ..Default::default()
        },
    }
}

fn call_conversation_service_dispose(conversation_id: &str, archive: bool) -> AntigravitySidecarResponse {
    let cid = conversation_id.trim();
    if cid.is_empty() {
        return AntigravitySidecarResponse {
            ok: false,
            error: Some("缺少 conversationId".to_string()),
            ..Default::default()
        };
    }
    let (method, body) = if archive {
        ("UpdateConversation", build_conversation_service_archive_body(cid))
    } else {
        ("DeleteConversation", build_conversation_service_delete_body(cid))
    };
    match call_conversation_service_json(method, body) {
        Some(Ok(_)) => AntigravitySidecarResponse {
            ok: true,
            conversation_id: Some(cid.to_string()),
            ..Default::default()
        },
        Some(Err(e)) => AntigravitySidecarResponse {
            ok: false,
            error: Some(e),
            ..Default::default()
        },
        None => AntigravitySidecarResponse {
            ok: false,
            error: Some("Sidecar 环境变量未注入 ANTIGRAVITY_LS_ADDRESS / CSRF_TOKEN".to_string()),
            ..Default::default()
        },
    }
}

fn call_conversation_service_run_state(conversation_id: &str) -> AntigravitySidecarResponse {
    let cid = conversation_id.trim();
    if cid.is_empty() {
        return AntigravitySidecarResponse {
            ok: false,
            error: Some("缺少 conversationId".to_string()),
            ..Default::default()
        };
    }
    match call_conversation_service_json_with_timeout(
        "GetConversation",
        build_conversation_service_delete_body(cid),
        Duration::from_secs(2),
    ) {
        Some(Ok(val)) => AntigravitySidecarResponse {
            ok: true,
            conversation_id: Some(cid.to_string()),
            running: parse_antigravity_run_state_value(&val),
            ..Default::default()
        },
        Some(Err(e)) => AntigravitySidecarResponse {
            ok: false,
            conversation_id: Some(cid.to_string()),
            error: Some(e),
            ..Default::default()
        },
        None => AntigravitySidecarResponse {
            ok: false,
            error: Some("Sidecar 环境变量未注入 ANTIGRAVITY_LS_ADDRESS / CSRF_TOKEN".to_string()),
            ..Default::default()
        },
    }
}

fn execute_agentapi_request(req: &AntigravitySidecarRequest) -> AntigravitySidecarResponse {
    if req.action == "ping" {
        return AntigravitySidecarResponse {
            ok: true,
            ..Default::default()
        };
    }
    if req.action == "get_model_catalog" {
        return match crate::harness::sidecar_fetch_model_catalog_data() {
            Ok(data) => AntigravitySidecarResponse {
                ok: true,
                data: Some(data),
                ..Default::default()
            },
            Err(e) => AntigravitySidecarResponse {
                ok: false,
                error: Some(e),
                ..Default::default()
            },
        };
    }
    if req.action == "sync_conversation_settings" {
        return match crate::harness::sidecar_sync_conversation_settings(
            req.conversation_id.as_deref(),
            req.model.as_deref(),
            req.effort.as_deref(),
            req.permission_mode.as_deref(),
            req.plan_mode,
        ) {
            Ok(data) => AntigravitySidecarResponse {
                ok: true,
                conversation_id: req.conversation_id.clone(),
                data: Some(data),
                ..Default::default()
            },
            Err(e) => AntigravitySidecarResponse {
                ok: false,
                conversation_id: req.conversation_id.clone(),
                error: Some(e),
                ..Default::default()
            },
        };
    }
    if req.action == "cancel_conversation" {
        return match crate::harness::sidecar_cancel_conversation(
            req.conversation_id.as_deref().unwrap_or(""),
        ) {
            Ok(data) => AntigravitySidecarResponse {
                ok: true,
                conversation_id: req.conversation_id.clone(),
                data: Some(data),
                ..Default::default()
            },
            Err(e) => AntigravitySidecarResponse {
                ok: false,
                conversation_id: req.conversation_id.clone(),
                error: Some(e),
                ..Default::default()
            },
        };
    }
    if req.action == "respond_interaction" {
        let Some(ref meta) = req.interaction_meta else {
            return AntigravitySidecarResponse {
                ok: false,
                error: Some("缺少 interactionMeta".to_string()),
                ..Default::default()
            };
        };
        return match crate::harness::sidecar_respond_interaction(meta, req.allow.unwrap_or(false)) {
            Ok(data) => AntigravitySidecarResponse {
                ok: true,
                conversation_id: Some(meta.cascade_id.clone()),
                data: Some(data),
                ..Default::default()
            },
            Err(e) => AntigravitySidecarResponse {
                ok: false,
                conversation_id: Some(meta.cascade_id.clone()),
                error: Some(e),
                ..Default::default()
            },
        };
    }
    if req.action == "get_conversation_run_state" {
        return call_conversation_service_run_state(
            req.conversation_id.as_deref().unwrap_or(""),
        );
    }
    if req.action == "list_running_conversations" {
        return call_conversation_service_list_running();
    }
    if req.action == "rename_conversation" {
        return call_conversation_service_rename(
            req.conversation_id.as_deref().unwrap_or(""),
            req.title.as_deref().unwrap_or(""),
        );
    }
    if req.action == "delete_conversation" {
        return call_conversation_service_dispose(
            req.conversation_id.as_deref().unwrap_or(""),
            false,
        );
    }
    if req.action == "archive_conversation" {
        return call_conversation_service_dispose(
            req.conversation_id.as_deref().unwrap_or(""),
            true,
        );
    }
    if req.action == "create_conversation" {
        return match call_conversation_service_create(
            req.project_id.as_deref(),
            req.title.as_deref(),
            req.model.as_deref(),
            None,
        ) {
            Some(Ok(cid)) => AntigravitySidecarResponse {
                ok: true,
                conversation_id: Some(cid),
                ..Default::default()
            },
            Some(Err(e)) => AntigravitySidecarResponse {
                ok: false,
                error: Some(e),
                ..Default::default()
            },
            None => AntigravitySidecarResponse {
                ok: false,
                error: Some("Sidecar 环境变量未注入 ANTIGRAVITY_LS_ADDRESS / CSRF_TOKEN".to_string()),
                ..Default::default()
            },
        };
    }
    if req.action == "new_conversation" {
        let prompt = bound_cli_prompt_arg(&req.prompt.as_deref().unwrap_or("").replace('\0', ""));
        if prompt.trim().is_empty() {
            return AntigravitySidecarResponse {
                ok: false,
                error: Some("消息内容为空".to_string()),
                ..Default::default()
            };
        }
        if let Some(Ok(cid)) = call_conversation_service_create(
            req.project_id.as_deref(),
            req.title.as_deref(),
            req.model.as_deref(),
            Some(&prompt),
        ) {
            return AntigravitySidecarResponse {
                ok: true,
                conversation_id: Some(cid),
                ..Default::default()
            };
        }
    }

    let Some((exe, leading)) = resolve_agentapi_command() else {
        return AntigravitySidecarResponse {
            ok: false,
            error: Some("未找到官方 agentapi 可执行文件".to_string()),
            ..Default::default()
        };
    };

    let mut cmd = Command::new(&exe);
    for arg in &leading {
        cmd.arg(arg);
    }
    match req.action.as_str() {
        "send_message" => {
            let cid = req.conversation_id.as_deref().unwrap_or("").trim().replace('\0', "");
            let prompt = bound_cli_prompt_arg(&req.prompt.as_deref().unwrap_or("").replace('\0', ""));
            if cid.is_empty() || prompt.trim().is_empty() {
                return AntigravitySidecarResponse {
                    ok: false,
                    error: Some("缺少 conversationId 或消息内容".to_string()),
                    ..Default::default()
                };
            }
            for arg in build_agentapi_send_message_args(&cid, &prompt, req.model.as_deref()) {
                cmd.arg(arg);
            }
        }
        "new_conversation" => {
            let prompt = bound_cli_prompt_arg(&req.prompt.as_deref().unwrap_or("").replace('\0', ""));
            if prompt.trim().is_empty() {
                return AntigravitySidecarResponse {
                    ok: false,
                    error: Some("消息内容为空".to_string()),
                    ..Default::default()
                };
            }
            cmd.arg("new-conversation");
            if let Some(model) = req
                .model
                .as_deref()
                .map(|s| s.trim().replace('\0', ""))
                .filter(|s| !s.is_empty())
            {
                cmd.arg(format!("--model={model}"));
            }
            if let Some(title) = req
                .title
                .as_deref()
                .map(|s| s.replace('\0', ""))
                .filter(|s| !s.trim().is_empty())
            {
                cmd.arg(format!("--title={title}"));
            }
            cmd.arg("--").arg(prompt);
        }
        other => {
            return AntigravitySidecarResponse {
                ok: false,
                error: Some(format!("不支持的 sidecar action: {other}")),
                ..Default::default()
            };
        }
    }

    match run_command_with_timeout(cmd, Duration::from_secs(45)) {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let parsed_json = serde_json::from_str::<serde_json::Value>(&stdout).ok();
            let json_err = parsed_json
                .as_ref()
                .and_then(|v| v.get("error"))
                .and_then(|e| e.as_str())
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.to_string());
            if out.status.success() && json_err.is_none() {
                let cid = parsed_json
                    .as_ref()
                    .and_then(|v| {
                        v.pointer("/response/sendMessage/recipientId")
                            .or_else(|| v.pointer("/response/newConversation/conversationId"))
                            .or_else(|| v.pointer("/response/conversationId"))
                            .and_then(|x| x.as_str())
                    })
                    .map(|s| s.to_string())
                    .or_else(|| req.conversation_id.clone());
                AntigravitySidecarResponse {
                    ok: true,
                    conversation_id: cid,
                    ..Default::default()
                }
            } else {
                let err_msg = json_err
                    .or_else(|| (!stderr.is_empty()).then_some(stderr))
                    .or_else(|| (!stdout.is_empty()).then_some(stdout))
                    .unwrap_or_else(|| format!("agentapi 退出码 {:?}", out.status.code()));
                AntigravitySidecarResponse {
                    ok: false,
                    conversation_id: req.conversation_id.clone(),
                    error: Some(err_msg),
                    ..Default::default()
                }
            }
        }
        Err(e) => AntigravitySidecarResponse {
            ok: false,
            conversation_id: req.conversation_id.clone(),
            error: Some(format!("调用 agentapi 失败: {e}")),
            ..Default::default()
        },
    }
}

fn create_duplex_user_pipe(pipe_full: &str) -> Option<HANDLE> {
    let pipe_w = to_wide(pipe_full);
    let sid = current_user_sid_string();
    let sddl = sid.map(|s| format!("D:(A;;GA;;;{s})"));
    let sddl_w = sddl.as_deref().map(to_wide);
    let mut sd = PSECURITY_DESCRIPTOR::default();
    let mut sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: std::ptr::null_mut(),
        bInheritHandle: false.into(),
    };
    let sa_ptr = if let Some(ref sw) = sddl_w {
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(sw.as_ptr()),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
            .is_ok()
        };
        if ok {
            sa.lpSecurityDescriptor = sd.0;
            Some(&sa as *const SECURITY_ATTRIBUTES)
        } else {
            None
        }
    } else {
        None
    };

    let handle_res = unsafe {
        CreateNamedPipeW(
            PCWSTR(pipe_w.as_ptr()),
            PIPE_ACCESS_DUPLEX,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            8,
            65536,
            65536,
            0,
            sa_ptr,
        )
    };
    if !sd.0.is_null() {
        unsafe {
            let _ = LocalFree(Some(HLOCAL(sd.0)));
        }
    }

    if handle_res != INVALID_HANDLE_VALUE && !handle_res.0.is_null() {
        Some(handle_res)
    } else {
        None
    }
}

/// Runs as an official Antigravity Plugin Sidecar (`anything-to-prompt.exe --antigravity-sidecar`).
/// Antigravity Desktop launches this process in the background with official `agentapi` on PATH,
/// enabling 100% silent background prompt delivery into existing Antigravity Desktop conversations.
pub fn run_antigravity_sidecar_cli() {
    crate::mcp_sidecar::spawn_bar_companion_if_needed(Some("antigravity"));
    let full_pipe = antigravity_sidecar_pipe_full_path();
    loop {
        let Some(handle) = create_duplex_user_pipe(&full_pipe) else {
            std::thread::sleep(Duration::from_millis(800));
            continue;
        };
        let connected = unsafe {
            match ConnectNamedPipe(handle, None) {
                Ok(()) => true,
                Err(e) => {
                    let win_err = windows::core::Error::from_thread();
                    win_err.code().0 as u32 == 0x80070217 || e.code().0 as u32 == 0x80070217
                }
            }
        };
        if !connected {
            unsafe {
                let _ = CloseHandle(handle);
            }
            continue;
        }
        // Spawn a worker per accepted connection so the accept loop immediately creates the next
        // listening pipe instance (prevents concurrent calls or rapid retries from hitting SIDE_OFFLINE).
        let raw_handle = handle.0 as isize;
        let spawn_res = std::thread::Builder::new()
            .name("atp-ag-sidecar-req".to_string())
            .spawn(move || {
                let h = HANDLE(raw_handle as *mut std::ffi::c_void);
                let mut file = unsafe { std::fs::File::from_raw_handle(h.0) };
                let mut line = String::new();
                {
                    let mut reader = BufReader::new(&mut file);
                    let _ = reader.read_line(&mut line);
                }
                match serde_json::from_str::<AntigravitySidecarRequest>(line.trim()) {
                    Ok(req) if req.action == "stream_turn" => {
                        crate::harness::sidecar_stream_turn(&req, &mut |frame| {
                            let Ok(frame_json) = serde_json::to_string(frame) else {
                                return false;
                            };
                            file.write_all(frame_json.as_bytes()).is_ok()
                                && file.write_all(b"\n").is_ok()
                                && file.flush().is_ok()
                        });
                    }
                    Ok(req) => {
                        let resp = execute_agentapi_request(&req);
                        if let Ok(resp_json) = serde_json::to_string(&resp) {
                            let _ = file.write_all(resp_json.as_bytes());
                            let _ = file.write_all(b"\n");
                            let _ = file.flush();
                        }
                    }
                    Err(e) => {
                        let resp = AntigravitySidecarResponse {
                            ok: false,
                            error: Some(format!("无效请求: {e}")),
                            ..Default::default()
                        };
                        if let Ok(resp_json) = serde_json::to_string(&resp) {
                            let _ = file.write_all(resp_json.as_bytes());
                            let _ = file.write_all(b"\n");
                            let _ = file.flush();
                        }
                    }
                }
                unsafe {
                    // CRITICAL on Win32 Named Pipes: wait until client reads all response bytes
                    // before DisconnectNamedPipe, and keep `file` alive until after disconnect!
                    let _ = FlushFileBuffers(h);
                    let _ = DisconnectNamedPipe(h);
                }
                drop(file);
            });
        close_pipe_handle_on_spawn_error(handle, spawn_res);
    }
}

/// Ensures an accepted sidecar Named Pipe handle is disconnected and closed if spawning its worker thread fails.
fn close_pipe_handle_on_spawn_error<T>(handle: HANDLE, spawn_res: std::io::Result<T>) -> bool {
    match spawn_res {
        Ok(_) => true,
        Err(err) => {
            log::warn!("[AG-SIDECAR] failed to spawn request worker thread: {err}");
            if handle != INVALID_HANDLE_VALUE && !handle.0.is_null() {
                unsafe {
                    let _ = DisconnectNamedPipe(handle);
                    let _ = CloseHandle(handle);
                }
            }
            false
        }
    }
}

/// Single-shot non-blocking ping to check whether the Antigravity Plugin Sidecar pipe is alive.
pub fn ping_antigravity_sidecar_quick() -> bool {
    let pipe_path = antigravity_sidecar_pipe_full_path();
    let Ok(mut file) = OpenOptions::new().read(true).write(true).open(&pipe_path) else {
        return false;
    };
    if file.write_all(br#"{"action":"ping"}"#).is_err()
        || file.write_all(b"\n").is_err()
        || file.flush().is_err()
    {
        return false;
    }
    let mut reader = BufReader::new(file);
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return false;
    }
    serde_json::from_str::<AntigravitySidecarResponse>(line.trim())
        .map(|r| r.ok)
        .unwrap_or(false)
}

/// Single-shot non-sleeping Sidecar RPC (returns immediately if Sidecar pipe is offline).
pub fn call_antigravity_sidecar_fast(
    req: &AntigravitySidecarRequest,
) -> Result<AntigravitySidecarResponse, String> {
    let pipe_path = antigravity_sidecar_pipe_full_path();
    let payload = serde_json::to_string(req).map_err(|e| format!("序列化失败: {e}"))?;
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&pipe_path)
        .map_err(|e| format!("SIDE_OFFLINE:{e}"))?;
    file.write_all(payload.as_bytes())
        .and_then(|_| file.write_all(b"\n"))
        .and_then(|_| file.flush())
        .map_err(|e| format!("写入 Sidecar 管道失败: {e}"))?;
    let mut reader = BufReader::new(file);
    let mut resp_line = String::new();
    reader
        .read_line(&mut resp_line)
        .map_err(|e| format!("读取 Sidecar 响应失败: {e}"))?;
    serde_json::from_str::<AntigravitySidecarResponse>(resp_line.trim())
        .map_err(|e| format!("解析 Sidecar 响应失败: {e}"))
}

/// Opens a duplex NDJSON stream against Sidecar (`action = "stream_turn"`).
/// Returns `Err("LEGACY_SIDECAR:...")` if an older Sidecar binary in memory does not yet know `stream_turn`.
pub fn stream_antigravity_sidecar(
    req: &AntigravitySidecarRequest,
    on_frame: &mut dyn FnMut(crate::harness::AntigravitySidecarStreamFrame) -> bool,
) -> Result<(), String> {
    let pipe_path = antigravity_sidecar_pipe_full_path();
    let payload = serde_json::to_string(req).map_err(|e| format!("序列化失败: {e}"))?;
    let mut last_err = String::new();
    let mut opened = None;
    for _ in 0..3 {
        match OpenOptions::new().read(true).write(true).open(&pipe_path) {
            Ok(f) => {
                opened = Some(f);
                break;
            }
            Err(e) => {
                last_err = e.to_string();
                std::thread::sleep(Duration::from_millis(60));
            }
        }
    }
    let Some(mut file) = opened else {
        return Err(format!("SIDE_OFFLINE:{last_err}"));
    };
    file.write_all(payload.as_bytes())
        .and_then(|_| file.write_all(b"\n"))
        .and_then(|_| file.flush())
        .map_err(|e| format!("写入 Sidecar 流管道失败: {e}"))?;
    let mut reader = BufReader::new(file);
    let mut first = true;
    let mut saw_progress = false;
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if first {
                    first = false;
                    if let Ok(legacy) = serde_json::from_str::<AntigravitySidecarResponse>(trimmed) {
                        if !legacy.ok
                            && legacy
                                .error
                                .as_deref()
                                .is_some_and(|e| e.contains("不支持的 sidecar action"))
                        {
                            return Err(format!(
                                "LEGACY_SIDECAR:{}",
                                legacy.error.unwrap_or_default()
                            ));
                        }
                    }
                }
                let frame = serde_json::from_str::<crate::harness::AntigravitySidecarStreamFrame>(trimmed)
                    .map_err(|e| format!("解析 Sidecar 流帧失败: {e}"))?;
                if matches!(frame.kind.as_str(), "replace" | "tool" | "waiting_interaction") {
                    saw_progress = true;
                }
                if frame.kind == "error" && !saw_progress {
                    if let Some(ref err_msg) = frame.error {
                        if err_msg.starts_with("PROTOCOL_UNSUPPORTED:") {
                            return Err(err_msg.clone());
                        }
                    }
                }
                let done = frame.kind == "completed" || frame.kind == "error";
                if !on_frame(frame) || done {
                    break;
                }
            }
            Err(e) => return Err(format!("读取 Sidecar 流管道失败: {e}")),
        }
    }
    Ok(())
}

/// Calls the running Antigravity Plugin Sidecar over the per-user Named Pipe.
pub fn call_antigravity_sidecar(
    req: &AntigravitySidecarRequest,
) -> Result<AntigravitySidecarResponse, String> {
    let pipe_path = antigravity_sidecar_pipe_full_path();
    let payload = serde_json::to_string(req).map_err(|e| format!("序列化失败: {e}"))?;
    let mut last_err = String::new();
    for _ in 0..3 {
        match OpenOptions::new().read(true).write(true).open(&pipe_path) {
            Ok(mut file) => {
                file.write_all(payload.as_bytes())
                    .and_then(|_| file.write_all(b"\n"))
                    .and_then(|_| file.flush())
                    .map_err(|e| format!("写入 Sidecar 管道失败: {e}"))?;
                let mut reader = BufReader::new(file);
                let mut resp_line = String::new();
                reader
                    .read_line(&mut resp_line)
                    .map_err(|e| format!("读取 Sidecar 响应失败: {e}"))?;
                return serde_json::from_str::<AntigravitySidecarResponse>(resp_line.trim())
                    .map_err(|e| format!("解析 Sidecar 响应失败: {e}"));
            }
            Err(e) => {
                last_err = e.to_string();
                std::thread::sleep(Duration::from_millis(60));
            }
        }
    }
    Err(format!("SIDE_OFFLINE:{last_err}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_antigravity_and_claude_and_codex_hook_payloads() {
        let ag_raw = r#"{
            "conversationId": "ag-conv-123",
            "workspacePaths": ["D:\\Work\\Demo"],
            "transcriptPath": "C:\\Users\\Me\\.gemini\\antigravity\\brain\\ag-conv-123\\transcript.jsonl",
            "lastUserInput": "优化编译速度",
            "hookEventName": "PreInvocation",
            "cwd": "D:\\Work\\Demo"
        }"#;
        let ag = parse_hook_payload("antigravity", ag_raw).unwrap();
        assert_eq!(ag.harness, "antigravity");
        assert_eq!(ag.session_id.as_deref(), Some("ag-conv-123"));
        assert_eq!(ag.cwd.as_deref(), Some(r"D:\Work\Demo"));
        assert_eq!(ag.running, Some(true));

        let cc_raw = r#"{
            "session_id": "cc-sess-999",
            "cwd": "D:\\AI\\Ollama Claude",
            "transcript_path": "C:\\Users\\Me\\.claude\\projects\\p\\cc-sess-999.jsonl",
            "hook_event_name": "Stop",
            "last_assistant_message": "已完成重构"
        }"#;
        let cc = parse_hook_payload("claude_code", cc_raw).unwrap();
        assert_eq!(cc.harness, "claude_code");
        assert_eq!(cc.session_id.as_deref(), Some("cc-sess-999"));
        assert_eq!(cc.running, Some(false));
        assert_eq!(cc.last_assistant_message.as_deref(), Some("已完成重构"));

        let cx_raw = r#"{
            "type": "agent-turn-complete",
            "thread-id": "cx-thread-7",
            "cwd": "D:\\Repo",
            "last-assistant-message": "All tests pass."
        }"#;
        let cx = parse_hook_payload("codex", cx_raw).unwrap();
        assert_eq!(cx.harness, "codex");
        assert_eq!(cx.session_id.as_deref(), Some("cx-thread-7"));
        assert_eq!(cx.running, Some(false));
    }

    #[test]
    fn generates_valid_antigravity_and_claude_hooks_json() {
        let exe = Path::new(r"C:\Tools\anything-to-prompt.exe");
        let ag_json: serde_json::Value =
            serde_json::from_str(&build_antigravity_hooks_json(exe)).unwrap();
        assert!(ag_json["anything-to-prompt-sync"]["SessionStart"].is_array());
        assert!(ag_json["anything-to-prompt-sync"]["Stop"].is_array());

        let cc_json: serde_json::Value =
            serde_json::from_str(&build_claude_code_hooks_json(exe)).unwrap();
        assert!(cc_json["hooks"]["SessionStart"].is_array());
        assert!(cc_json["hooks"]["UserPromptSubmit"].is_array());
        assert!(cc_json["hooks"]["Stop"].is_array());
        let cmd = cc_json["hooks"]["Stop"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap();
        assert!(cmd.contains("C:/Tools/anything-to-prompt.exe"));
        assert!(cmd.contains("--hook-event claude_code"));
    }

    #[test]
    fn pipe_roundtrip_delivers_hook_notice_locally() {
        let pipe_name = format!(r"\\.\pipe\atp-sync-test-{}", std::process::id());
        let pipe_for_srv = pipe_name.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let srv = std::thread::spawn(move || {
            let h = create_inbound_sync_pipe(&pipe_for_srv).expect("create pipe");
            let _ = tx.send(());
            unsafe {
                let _ = ConnectNamedPipe(h, None);
            }
            let file = unsafe { std::fs::File::from_raw_handle(h.0) };
            let mut line = String::new();
            let _ = BufReader::new(file).read_line(&mut line);
            line
        });

        rx.recv().unwrap();
        std::thread::sleep(Duration::from_millis(30));
        let notice = HookSyncNotice {
            harness: "claude_code".to_string(),
            event: "Stop".to_string(),
            session_id: Some("sess-pipe-1".to_string()),
            cwd: Some(r"D:\Work".to_string()),
            transcript_path: None,
            last_user_input: None,
            last_assistant_message: Some("Done".to_string()),
            running: Some(false),
            timestamp_ms: 123456,
        };
        send_notice_to_pipe(&pipe_name, &notice).expect("send notice");
        let received = srv.join().unwrap();
        let parsed: HookSyncNotice = serde_json::from_str(received.trim()).unwrap();
        assert_eq!(parsed.session_id.as_deref(), Some("sess-pipe-1"));
        assert_eq!(parsed.last_assistant_message.as_deref(), Some("Done"));
    }

    #[test]
    fn duplex_pipe_flush_prevents_error_233_across_rapid_roundtrips() {
        let pipe = format!(
            r"\\.\pipe\atp-duplex-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()
        );
        let pipe_srv = pipe.clone();
        let srv = std::thread::spawn(move || {
            for i in 0..8 {
                let h = create_duplex_user_pipe(&pipe_srv).expect("create duplex pipe");
                let connected = unsafe {
                    match ConnectNamedPipe(h, None) {
                        Ok(()) => true,
                        Err(e) => e.code().0 as u32 == 0x80070217,
                    }
                };
                assert!(connected);
                let mut f = unsafe { std::fs::File::from_raw_handle(h.0) };
                let mut req_line = String::new();
                {
                    let mut r = BufReader::new(&mut f);
                    let _ = r.read_line(&mut req_line);
                }
                let resp = format!("{{\"ok\":true,\"conversationId\":\"c-{i}\"}}\n");
                f.write_all(resp.as_bytes()).expect("write resp");
                unsafe {
                    let _ = FlushFileBuffers(h);
                    let _ = DisconnectNamedPipe(h);
                }
                drop(f);
            }
        });

        for i in 0..8 {
            let mut resp_line = String::new();
            let mut ok = false;
            for _ in 0..25 {
                if let Ok(mut client) = OpenOptions::new().read(true).write(true).open(&pipe) {
                    client.write_all(b"{\"action\":\"send_message\"}\n").unwrap();
                    let mut r = BufReader::new(client);
                    r.read_line(&mut resp_line).expect("must never hit os error 233");
                    ok = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            assert!(ok, "client failed to connect on iteration {i}");
            assert!(resp_line.contains(&format!("c-{i}")));
        }

        let _ = srv.join();
    }

    #[test]
    fn atomic_sync_exe_replaces_existing_file_and_cleans_stale_backups() {
        let dir = std::env::temp_dir().join(format!("atp-atomic-exe-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let src = dir.join("new.exe");
        let dst = dir.join("anything-to-prompt.exe");
        let stale = dir.join("anything-to-prompt.exe.old.12345");
        fs::write(&src, b"new-binary-payload").unwrap();
        fs::write(&dst, b"old-binary").unwrap();
        fs::write(&stale, b"stale-old").unwrap();

        atomic_sync_exe(&src, &dst).expect("atomic_sync_exe must succeed");
        assert_eq!(fs::read(&dst).unwrap(), b"new-binary-payload");
        assert!(!stale.exists(), "stale .old backup should be cleaned up");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn builds_conversation_service_create_body_for_project_and_prompt() {
        let empty = build_conversation_service_create_body(
            Some("proj-uuid-123"),
            None,
            Some("gemini-4-neon-high"),
            None,
        );
        assert_eq!(empty["projectId"], "proj-uuid-123");
        assert_eq!(empty["model"], "gemini-4-neon-high");
        assert!(empty.get("prompt").is_none());

        let cli_chat = build_conversation_service_create_body(
            Some("default-cli-project"),
            Some("Test"),
            None,
            Some("Hello Antigravity"),
        );
        assert!(cli_chat.get("projectId").is_none());
        assert_eq!(cli_chat["title"], "Test");
        assert_eq!(cli_chat["prompt"][0]["text"], "Hello Antigravity");

        let del_body = build_conversation_service_delete_body(" conv-abc ");
        assert_eq!(del_body["conversationId"], "conv-abc");

        let arch_body = build_conversation_service_archive_body(" conv-xyz ");
        assert_eq!(arch_body["conversationId"], "conv-xyz");
        assert_eq!(arch_body["annotations"]["archived"], true);
    }

    #[test]
    fn normalizes_localhost_to_ipv4_loopback_for_conversation_service() {
        assert_eq!(
            normalize_antigravity_ls_base("localhost:1973"),
            "http://127.0.0.1:1973"
        );
        assert_eq!(
            normalize_antigravity_ls_base("http://localhost:1973/"),
            "http://127.0.0.1:1973"
        );
        assert_eq!(
            normalize_antigravity_ls_base("https://localhost:8443"),
            "https://127.0.0.1:8443"
        );
        assert_eq!(
            normalize_antigravity_ls_base("http://127.0.0.1:1973"),
            "http://127.0.0.1:1973"
        );
    }

    #[test]
    fn close_pipe_handle_on_spawn_error_closes_handle_on_failure_and_keeps_on_ok() {
        let pipe_path = format!(
            r"\\.\pipe\atp-sidecar-spawn-err-test-{}",
            std::process::id()
        );
        let handle = create_duplex_user_pipe(&pipe_path).expect("create test duplex pipe");
        let spawn_err: std::io::Result<()> = Err(std::io::Error::other("simulated thread spawn failure"));
        assert!(!close_pipe_handle_on_spawn_error(handle, spawn_err));
        // Once the sole server instance handle is closed, the named pipe object is destroyed
        // immediately, so opening it must fail with NotFound (avoids UB from double CloseHandle).
        let open_err = OpenOptions::new()
            .read(true)
            .open(&pipe_path)
            .expect_err("named pipe must be destroyed after server handle is closed");
        assert_eq!(
            open_err.kind(),
            std::io::ErrorKind::NotFound,
            "expected NotFound after pipe handle closed, got: {open_err:?}"
        );

        assert!(close_pipe_handle_on_spawn_error(INVALID_HANDLE_VALUE, Ok(())));
    }

    #[test]
    fn parses_antigravity_conversation_service_run_state() {
        assert_eq!(
            parse_antigravity_run_state_value(&serde_json::json!({
                "conversation": { "state": { "runState": "RUN_STATE_RUNNING" } }
            })),
            Some(true)
        );
        assert_eq!(
            parse_antigravity_run_state_value(&serde_json::json!({
                "conversation": { "state": { "runState": "RUN_STATE_IDLE" } }
            })),
            Some(false)
        );
        assert_eq!(
            parse_antigravity_run_state_value(&serde_json::json!({
                "state": { "runState": "RUN_STATE_CANCELLING" }
            })),
            Some(false)
        );
        assert_eq!(parse_antigravity_run_state_value(&serde_json::json!({})), None);
    }

    #[test]
    fn build_agentapi_send_message_args_uses_as_user_and_optional_model() {
        assert_eq!(
            build_agentapi_send_message_args("cid-1", "hello", Some("gemini-4-neon-xhigh")),
            vec![
                "send-message",
                "--as-user",
                "--model=gemini-4-neon-xhigh",
                "--",
                "cid-1",
                "hello",
            ]
        );
        assert_eq!(
            build_agentapi_send_message_args("cid-2", "hi", None),
            vec!["send-message", "--as-user", "--", "cid-2", "hi"]
        );
    }

    #[test]
    fn enable_antigravity_sidecar_rebinds_dangling_project_id() {
        let tmp = std::env::temp_dir().join(format!("atp_ag_pid_rebind_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let cfg_dir = tmp.join(".gemini").join("config");
        let projects_dir = cfg_dir.join("projects");
        fs::create_dir_all(&projects_dir).unwrap();
        fs::write(projects_dir.join("valid-proj.json"), "{}").unwrap();
        fs::write(
            cfg_dir.join("config.json"),
            serde_json::json!({
                "sidecars": {
                    "anything-to-prompt-sync/desktop-bridge": {
                        "enabled": false,
                        "projectId": "deleted-stale-proj"
                    }
                }
            })
            .to_string(),
        )
        .unwrap();

        enable_antigravity_sidecar_in_config_with_fallback(
            &tmp,
            true,
            Some("valid-proj".to_string()),
        );

        let updated: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(cfg_dir.join("config.json")).unwrap()).unwrap();
        let sc = &updated["sidecars"]["anything-to-prompt-sync/desktop-bridge"];
        assert_eq!(sc["enabled"], serde_json::json!(true));
        assert_eq!(sc["projectId"], serde_json::json!("valid-proj"));
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn parse_running_ids_from_list_conversations_filters_active_states() {
        let payload = serde_json::json!({
            "conversations": [
                { "id": "c-run", "state": { "runState": "RUN_STATE_RUNNING" } },
                { "id": "c-idle", "state": { "runState": "RUN_STATE_IDLE" } },
                { "id": "c-cancelling", "state": { "runState": "RUN_STATE_CANCELLING" } }
            ]
        });
        assert_eq!(
            parse_running_ids_from_list_conversations(&payload),
            vec!["c-run".to_string(), "c-cancelling".to_string()]
        );
    }
}
