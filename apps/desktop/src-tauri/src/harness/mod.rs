pub mod antigravity_bridge;
mod catalog;
pub mod codex_bridge;
pub mod dsh_api;
mod executors;
mod focus;
pub mod local_options;
mod transcript;

pub use antigravity_bridge::*;
pub use catalog::*;
pub use codex_bridge::*;
pub use dsh_api::*;
pub use executors::*;
pub use focus::*;
pub use local_options::*;
pub use transcript::*;

use crate::broker::{BrokerClient, BrokerRequest};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};
use windows::core::{BOOL, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    CreateProcessW, OpenProcess, QueryFullProcessImageNameW, CREATE_BREAKAWAY_FROM_JOB,
    CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, DETACHED_PROCESS, PROCESS_INFORMATION,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, STARTF_USESHOWWINDOW, STARTUPINFOW,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, EnumWindows, GetWindowRect, GetWindowThreadProcessId,
    IsIconic, IsWindowVisible, SetForegroundWindow, SetWindowPos, ShowWindow, HWND_NOTOPMOST,
    HWND_TOPMOST, SWP_NOMOVE, SWP_NOSIZE, SW_RESTORE, SW_SHOW, SW_SHOWMINNOACTIVE,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HarnessKind {
    #[default]
    Dsh,
    Antigravity,
    Codex,
    ClaudeCode,
}

impl HarnessKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            HarnessKind::Dsh => "dsh",
            HarnessKind::Antigravity => "antigravity",
            HarnessKind::Codex => "codex",
            HarnessKind::ClaudeCode => "claude_code",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "antigravity" | "agy" => HarnessKind::Antigravity,
            "codex" => HarnessKind::Codex,
            "claude_code" | "claude-code" | "claudecode" | "claude" => HarnessKind::ClaudeCode,
            _ => HarnessKind::Dsh,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HarnessAvailability {
    pub id: String,
    pub label: String,
    pub subtitle: String,
    pub available: bool,
    pub running: bool,
    pub exe_path: Option<String>,
    pub sync_note: String,
    pub model_label: String,
    pub effort_label: String,
    pub access_label: String,
    #[serde(default)]
    pub provider_kind: String, // "native" | "acp" | "universal"
    #[serde(default)]
    pub accent: String,
    #[serde(default)]
    pub badge: String,
    #[serde(default)]
    pub custom: bool,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalConversation {
    pub id: String,
    pub title: String,
    pub updated_at: i64,
    pub source: String,
    pub cwd: String,
    pub rollout_path: Option<String>,
    #[serde(default)]
    pub empty: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalWorkspaceGroup {
    pub workspace_id: String,
    pub label: String,
    pub path: String,
    pub convs: Vec<ExternalConversation>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalHarnessCatalog {
    pub harness: String,
    pub available: bool,
    pub exe_path: Option<String>,
    pub groups: Vec<ExternalWorkspaceGroup>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalChatMessage {
    pub id: String,
    pub role: String,
    pub text: String,
    pub streaming: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnAttachment {
    pub kind: String, // "image" | "file" | "folder"
    pub path: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HarnessOptionItem {
    pub id: String,
    pub label: String,
    pub desc: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HarnessModelMeta {
    #[serde(default)]
    pub provider_id: Option<String>,
    #[serde(default)]
    pub provider_name: Option<String>,
    #[serde(default)]
    pub efforts: Vec<String>,
    #[serde(default)]
    pub default_effort: Option<String>,
    #[serde(default)]
    pub badge: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HarnessComposerOptions {
    pub harness: String,
    pub models: Vec<HarnessOptionItem>,
    pub efforts: Vec<HarnessOptionItem>,
    pub modes: Vec<HarnessOptionItem>,
    pub plugins: Vec<HarnessOptionItem>,
    pub actions: Vec<HarnessOptionItem>,
    pub default_model: String,
    pub default_effort: String,
    pub default_mode: String,
    #[serde(default)]
    pub model_meta: HashMap<String, HarnessModelMeta>,
    #[serde(default)]
    pub connected: bool,
    #[serde(default)]
    pub source_note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HarnessStreamEvent {
    pub turn_id: String,
    pub harness: String,
    pub kind: String, // "session" | "delta" | "replace" | "tool" | "approval_request" | "completed" | "error"
    pub session_id: Option<String>,
    pub text: Option<String>,
    pub tool_name: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HarnessApprovalRequest {
    pub approval_id: String,
    pub harness: String,
    pub method: String,
    pub title: String,
    pub command: Option<String>,
    pub cwd: Option<String>,
    pub reason: Option<String>,
    pub diff: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HarnessSessionStats {
    pub harness: String,
    pub session_id: String,
    pub model: String,
    pub turns: usize,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_creation_tokens: u64,
    pub total_tokens: u64,
    pub summary_markdown: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HarnessSessionState {
    pub harness: String,
    pub session_id: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub mode: Option<String>,
    pub fast_speed: Option<bool>,
    pub plan_mode: Option<bool>,
    #[serde(default)]
    pub running: bool,
    pub read_only_in_desktop: bool,
    pub source_note: String,
}

static LAST_CODEX_WRITEBACK_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static LAST_ANTIGRAVITY_WRITEBACK_MS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

pub fn mark_codex_writeback_now() {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    LAST_CODEX_WRITEBACK_MS.store(ms, Ordering::Release);
}

pub fn last_codex_writeback_ms() -> u64 {
    LAST_CODEX_WRITEBACK_MS.load(Ordering::Acquire)
}

pub fn mark_antigravity_writeback_now() {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    LAST_ANTIGRAVITY_WRITEBACK_MS.store(ms, Ordering::Release);
}

pub fn last_antigravity_writeback_ms() -> u64 {
    LAST_ANTIGRAVITY_WRITEBACK_MS.load(Ordering::Acquire)
}

static ACTIVE_TURN_PIDS: OnceLock<Mutex<HashMap<String, u32>>> = OnceLock::new();
type SidecarCancelEntry = (Arc<AtomicBool>, Arc<Mutex<Option<String>>>);
static ACTIVE_SIDECAR_CANCELS: OnceLock<Mutex<HashMap<String, SidecarCancelEntry>>> = OnceLock::new();
static PENDING_HARNESS_APPROVALS: OnceLock<
    Mutex<HashMap<String, (String, std::sync::mpsc::Sender<String>)>>,
> = OnceLock::new();

fn active_turn_pids() -> &'static Mutex<HashMap<String, u32>> {
    ACTIVE_TURN_PIDS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn active_sidecar_cancels() -> &'static Mutex<HashMap<String, SidecarCancelEntry>> {
    ACTIVE_SIDECAR_CANCELS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn pending_harness_approvals(
) -> &'static Mutex<HashMap<String, (String, std::sync::mpsc::Sender<String>)>> {
    PENDING_HARNESS_APPROVALS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn register_approval_waiter(
    turn_id: &str,
    approval_id: &str,
) -> std::sync::mpsc::Receiver<String> {
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    if let Ok(mut map) = pending_harness_approvals().lock() {
        map.insert(approval_id.to_string(), (turn_id.to_string(), tx));
    }
    rx
}

pub fn unregister_approval_waiter(approval_id: &str) {
    if let Ok(mut map) = pending_harness_approvals().lock() {
        map.remove(approval_id);
    }
}

pub fn resolve_approval_in_medium(approval_id: &str, decision: &str) -> bool {
    let tx = pending_harness_approvals()
        .lock()
        .ok()
        .and_then(|mut map| map.remove(approval_id))
        .map(|(_, tx)| tx);
    if let Some(tx) = tx {
        tx.send(decision.to_string()).is_ok()
    } else {
        false
    }
}

pub fn cancel_turn_approvals_in_medium(turn_id: &str) {
    if let Ok(mut map) = pending_harness_approvals().lock() {
        let keys: Vec<String> = map
            .iter()
            .filter(|(_, (tid, _))| tid == turn_id)
            .map(|(k, _)| k.clone())
            .collect();
        for k in keys {
            // 仅移除并丢弃发送端，避免向审批等待线程发送虚假的 "decline" 导致反向否决桌面端正在处理的操作。
            let _ = map.remove(&k);
        }
    }
}

pub fn register_turn_pid(turn_id: &str, pid: u32) {
    if let Ok(mut map) = active_turn_pids().lock() {
        map.insert(turn_id.to_string(), pid);
    }
}

pub fn unregister_turn_pid(turn_id: &str) {
    cancel_turn_approvals_in_medium(turn_id);
    if let Ok(mut map) = active_turn_pids().lock() {
        map.remove(turn_id);
    }
    if let Ok(mut cmap) = active_sidecar_cancels().lock() {
        cmap.remove(turn_id);
    }
}

fn register_sidecar_cancel(turn_id: &str, initial_cid: Option<&str>) -> Arc<AtomicBool> {
    let flag = Arc::new(AtomicBool::new(false));
    let cid_slot = Arc::new(Mutex::new(
        initial_cid
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != "__new__")
            .map(|s| s.to_string()),
    ));
    if let Ok(mut cmap) = active_sidecar_cancels().lock() {
        cmap.insert(turn_id.to_string(), (flag.clone(), cid_slot));
    }
    flag
}

pub(crate) fn bind_sidecar_cancel_conversation(turn_id: &str, conversation_id: &str) {
    let cid = conversation_id.trim();
    if cid.is_empty() || cid == "__new__" {
        return;
    }
    if let Ok(cmap) = active_sidecar_cancels().lock() {
        if let Some((_, slot)) = cmap.get(turn_id) {
            if let Ok(mut guard) = slot.lock() {
                *guard = Some(cid.to_string());
            }
        }
    }
}

pub fn kill_turn_pid_in_medium(turn_id: &str) -> bool {
    cancel_turn_approvals_in_medium(turn_id);
    let mut cancelled = false;
    let mut sidecar_cid_to_cancel: Option<String> = None;
    if let Ok(mut cmap) = active_sidecar_cancels().lock() {
        if let Some((flag, slot)) = cmap.remove(turn_id) {
            flag.store(true, Ordering::Release);
            if let Ok(guard) = slot.lock() {
                sidecar_cid_to_cancel = guard.clone();
            }
            cancelled = true;
        }
    }
    if let Some(cid) = sidecar_cid_to_cancel {
        let req = crate::harness_sync::AntigravitySidecarRequest {
            action: "cancel_conversation".to_string(),
            conversation_id: Some(cid),
            ..Default::default()
        };
        let _ = crate::harness_sync::call_antigravity_sidecar_fast(&req);
    }
    let pid = active_turn_pids()
        .lock()
        .ok()
        .and_then(|mut m| m.remove(turn_id));
    if let Some(pid) = pid {
        let _ = Command::new("taskkill.exe")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .creation_flags(CREATE_NO_WINDOW.0)
            .status();
        cancelled = true;
    }
    cancelled
}

pub fn resolve_agy_exe() -> Option<PathBuf> {
    if let Some(local_app) = dirs::data_local_dir() {
        let candidate = local_app.join("agy").join("bin").join("agy.exe");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if let Some(home) = dirs::home_dir() {
        let candidate = home.join(".local").join("bin").join("agy.exe");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    find_in_path("agy.exe")
}

pub fn resolve_codex_exe() -> Option<PathBuf> {
    // 1. Official Codex Desktop MSIX bundled codex.exe via user-readable AppModel registry
    if let Some(exe) = codex_bridge::find_codex_exe_from_appmodel_registry() {
        return Some(exe);
    }
    // 2. Fallback: Program Files\WindowsApps directory scan (when ACL permits)
    if let Ok(entries) = fs::read_dir(r"C:\Program Files\WindowsApps") {
        let mut matches: Vec<PathBuf> = entries
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().to_string();
                if name.starts_with("OpenAI.Codex_") {
                    let exe = e.path().join("app").join("resources").join("codex.exe");
                    if exe.is_file() {
                        return Some(exe);
                    }
                }
                None
            })
            .collect();
        matches.sort();
        if let Some(latest) = matches.pop() {
            return Some(latest);
        }
    }
    // 2. npm global or PATH fallback
    if let Some(appdata) = dirs::data_dir() {
        let npm_exe = appdata.join("npm").join("codex.cmd");
        if npm_exe.is_file() {
            return Some(npm_exe);
        }
    }
    find_in_path("codex.exe").or_else(|| find_in_path("codex.cmd"))
}

pub fn resolve_claude_exe() -> Option<PathBuf> {
    if let Some(home) = dirs::home_dir() {
        for candidate in [
            home.join(".local").join("bin").join("claude.exe"),
            home.join(".claude").join("local").join("claude.exe"),
        ] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    if let Some(appdata) = dirs::data_dir() {
        let npm_exe = appdata.join("npm").join("claude.cmd");
        if npm_exe.is_file() {
            return Some(npm_exe);
        }
    }
    find_in_path("claude.exe").or_else(|| find_in_path("claude.cmd"))
}

fn format_claude_model_label(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "Claude Opus".to_string();
    }
    let clean = trimmed.split('[').next().unwrap_or(trimmed).trim();
    let lower = clean.to_ascii_lowercase();
    if lower == "opus" {
        return "Claude Opus".to_string();
    }
    if lower == "sonnet" {
        return "Claude Sonnet".to_string();
    }
    if lower == "haiku" {
        return "Claude Haiku".to_string();
    }
    let parts: Vec<&str> = clean.split('-').filter(|p| !p.is_empty()).collect();
    if parts.is_empty() {
        return "Claude".to_string();
    }
    let mut out: Vec<String> = Vec::new();
    for (idx, part) in parts.iter().enumerate() {
        // Drop 8-digit release date suffixes like 20250514
        if part.len() == 8 && part.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        if idx == 0 && part.eq_ignore_ascii_case("claude") {
            out.push("Claude".to_string());
            continue;
        }
        if part.chars().all(|c| c.is_ascii_digit() || c == '.') {
            if let Some(last) = out.last_mut() {
                if last.chars().all(|c| c.is_ascii_digit() || c == '.') {
                    last.push('.');
                    last.push_str(part);
                    continue;
                }
            }
            out.push((*part).to_string());
        } else {
            let mut chars = part.chars();
            if let Some(first) = chars.next() {
                out.push(format!("{}{}", first.to_ascii_uppercase(), chars.as_str()));
            }
        }
    }
    let joined = out.join(" ");
    if joined.is_empty() {
        "Claude".to_string()
    } else {
        joined
    }
}

fn read_claude_code_config_display() -> (String, String, String) {
    let mut model_raw = String::new();
    let mut effort_raw = String::new();
    let mut perm_raw = String::new();

    if let Some(claude_dir) = resolve_claude_home() {
        for file_name in ["settings.local.json", "settings.json"] {
            let path = claude_dir.join(file_name);
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
                continue;
            };
            if model_raw.is_empty() {
                if let Some(m) = v.get("model").and_then(|s| s.as_str()) {
                    model_raw = m.trim().to_string();
                }
            }
            if effort_raw.is_empty() {
                if let Some(e) = v
                    .get("effortLevel")
                    .or_else(|| v.get("effort"))
                    .and_then(|s| s.as_str())
                {
                    effort_raw = e.trim().to_string();
                }
            }
            if perm_raw.is_empty() {
                if let Some(p) = v
                    .get("permissions")
                    .and_then(|p| p.get("defaultMode"))
                    .and_then(|s| s.as_str())
                {
                    perm_raw = p.trim().to_string();
                }
            }
        }
    }

    let model_label = format_claude_model_label(&model_raw);
    let effort_label = match effort_raw.to_ascii_lowercase().as_str() {
        "max" => "Max".to_string(),
        "xhigh" => "极高".to_string(),
        "high" => "高".to_string(),
        "medium" => "中".to_string(),
        "low" => "低".to_string(),
        other if !other.is_empty() => other.to_string(),
        _ => "高".to_string(),
    };
    let access_label = match perm_raw.as_str() {
        "acceptEdits" => "自动编辑".to_string(),
        "plan" => "仅规划".to_string(),
        "dontAsk" => "免询问".to_string(),
        "bypassPermissions" => "完全访问".to_string(),
        "manual" => "手动确认".to_string(),
        _ => "自动".to_string(),
    };

    (model_label, effort_label, access_label)
}

pub(crate) fn find_in_path(binary: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(binary);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

#[derive(Debug, Clone, Default)]
pub(super) struct CodexConfigValues {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub service_tier: Option<String>,
    pub sandbox_mode: Option<String>,
    pub approval_policy: Option<String>,
    pub approvals_reviewer: Option<String>,
}

pub(super) fn parse_codex_config_toml_top_level(text: &str) -> CodexConfigValues {
    let mut out = CodexConfigValues::default();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            break;
        }
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((k, v)) = trimmed.split_once('=') else {
            continue;
        };
        let key = k.trim();
        // Strip optional inline comment outside quotes
        let raw_v = v.trim();
        let val = if raw_v.starts_with('"') {
            raw_v
                .strip_prefix('"')
                .and_then(|rest| rest.split('"').next())
                .unwrap_or("")
                .trim()
                .to_string()
        } else if raw_v.starts_with('\'') {
            raw_v
                .strip_prefix('\'')
                .and_then(|rest| rest.split('\'').next())
                .unwrap_or("")
                .trim()
                .to_string()
        } else {
            raw_v
                .split('#')
                .next()
                .unwrap_or("")
                .trim()
                .to_string()
        };
        if val.is_empty() {
            continue;
        }
        match key {
            "model" if out.model.is_none() => out.model = Some(val),
            "model_reasoning_effort" if out.effort.is_none() => {
                out.effort = Some(val.to_ascii_lowercase());
            }
            "service_tier" if out.service_tier.is_none() => {
                out.service_tier = Some(val.to_ascii_lowercase());
            }
            "sandbox_mode" if out.sandbox_mode.is_none() => {
                out.sandbox_mode = Some(val.to_ascii_lowercase());
            }
            "approval_policy" if out.approval_policy.is_none() => {
                out.approval_policy = Some(val.to_ascii_lowercase());
            }
            "approvals_reviewer" if out.approvals_reviewer.is_none() => {
                out.approvals_reviewer = Some(val.to_ascii_lowercase());
            }
            _ => {}
        }
    }
    out
}

pub(super) fn parse_codex_service_tier_fast(raw: Option<&str>) -> Option<bool> {
    let s = raw?.trim().to_ascii_lowercase();
    if s.is_empty() {
        return None;
    }
    if s == "priority" || s == "fast" {
        Some(true)
    } else if s == "default" || s == "standard" || s == "flex" || s == "none" {
        Some(false)
    } else {
        None
    }
}

fn format_codex_model_display(slug: &str, raw_display: Option<&str>) -> String {
    if let Some(disp) = raw_display.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        // Normalize "GPT-6.2-Sol" -> "GPT-6.2 Sol" while keeping "GPT-6.1 Terra"
        if disp.starts_with("GPT-") && !disp.contains(' ') {
            let parts: Vec<&str> = disp.split('-').collect();
            if parts.len() >= 3 {
                return format!("{}-{} {}", parts[0], parts[1], parts[2..].join(" "));
            }
        }
        return disp.to_string();
    }
    let parts: Vec<String> = slug
        .split('-')
        .enumerate()
        .map(|(i, p)| {
            if i == 0 && p.eq_ignore_ascii_case("gpt") {
                "GPT".to_string()
            } else if p.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false) {
                p.to_string()
            } else {
                let mut chars = p.chars();
                match chars.next() {
                    Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                    None => String::new(),
                }
            }
        })
        .collect();
    if parts.len() >= 2 && parts[0] == "GPT" {
        format!("{}-{} {}", parts[0], parts[1], parts[2..].join(" "))
            .trim()
            .to_string()
    } else {
        parts.join(" ")
    }
}

pub(super) fn read_codex_models_from_cache_in_dir(
    codex_dir: &Path,
    provider_id: &str,
    provider_name: &str,
) -> (Vec<HarnessOptionItem>, HashMap<String, HarnessModelMeta>) {
    let mut out = Vec::new();
    let mut meta = HashMap::new();
    let path = codex_dir.join("models_cache.json");
    let Ok(raw) = fs::read_to_string(&path) else {
        return (out, meta);
    };
    let Ok(doc) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return (out, meta);
    };
    let Some(arr) = doc.get("models").and_then(|v| v.as_array()) else {
        return (out, meta);
    };
    let mut seen = HashSet::new();
    for item in arr {
        let vis = item
            .get("visibility")
            .and_then(|v| v.as_str())
            .unwrap_or("list");
        if vis.eq_ignore_ascii_case("hide") {
            continue;
        }
        let slug = item
            .get("slug")
            .or_else(|| item.get("id"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        if slug.is_empty() || !seen.insert(slug.to_string()) {
            continue;
        }
        let disp = item
            .get("display_name")
            .or_else(|| item.get("name"))
            .and_then(|v| v.as_str());
        let label = format_codex_model_display(slug, disp);
        let efforts: Vec<String> = item
            .get("supported_reasoning_levels")
            .or_else(|| item.get("supported_reasoning_efforts"))
            .and_then(|v| v.as_array())
            .map(|list| {
                list.iter()
                    .filter_map(|e| {
                        e.get("effort")
                            .and_then(|s| s.as_str())
                            .or_else(|| e.as_str())
                            .map(|s| s.trim().to_ascii_lowercase())
                            .filter(|s| !s.is_empty())
                    })
                    .collect()
            })
            .unwrap_or_default();
        let def_eff = item
            .get("default_reasoning_effort")
            .and_then(|s| s.as_str())
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());
        let desc = if efforts.is_empty() {
            provider_name.to_string()
        } else {
            format!("efforts:{}", efforts.join(","))
        };
        out.push(HarnessOptionItem {
            id: slug.to_string(),
            label,
            desc,
        });
        meta.insert(
            slug.to_string(),
            HarnessModelMeta {
                provider_id: Some(provider_id.to_string()),
                provider_name: Some(provider_name.to_string()),
                efforts,
                default_effort: def_eff,
                badge: None,
            },
        );
    }
    (out, meta)
}

fn read_codex_config_display() -> (String, String, String) {
    let cfg = resolve_codex_home()
        .map(|d| read_codex_config_values_in_dir(&d))
        .unwrap_or_default();
    let model_raw = cfg.model.unwrap_or_default();
    let effort_raw = cfg.effort.unwrap_or_default();
    let sandbox_raw = cfg.sandbox_mode.unwrap_or_default();

    let model_label = if model_raw.is_empty() {
        "Codex".to_string()
    } else {
        format_codex_model_display(&model_raw, None)
    };

    let effort_label = match effort_raw.to_ascii_lowercase().as_str() {
        "ultra" => "Ultra".to_string(),
        "max" => "Max".to_string(),
        "xhigh" => "极高".to_string(),
        "high" => "高".to_string(),
        "medium" => "中".to_string(),
        "low" | "minimal" => "轻度".to_string(),
        other if !other.is_empty() => other.to_string(),
        _ => "高".to_string(),
    };

    let access_label = match sandbox_raw.to_ascii_lowercase().as_str() {
        "danger-full-access" => "完全访问".to_string(),
        "workspace-write" => "请求批准".to_string(),
        "read-only" => "只读模式".to_string(),
        _ => "完全访问".to_string(),
    };

    (model_label, effort_label, access_label)
}

fn read_codex_enabled_plugins() -> Vec<HarnessOptionItem> {
    let mut out = Vec::new();
    let Some(codex_dir) = resolve_codex_home() else {
        return out;
    };
    let path = codex_dir.join("config.toml");
    let Ok(raw) = fs::read_to_string(&path) else {
        return out;
    };
    let mut cur_plugin: Option<(String, String)> = None; // (full_id, short_id)
    let mut seen = HashSet::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            cur_plugin = None;
            if let Some(rest) = trimmed.strip_prefix("[plugins.\"") {
                if let Some((raw_id, _)) = rest.split_once('"') {
                    let full_id = raw_id.trim();
                    let short = full_id.split('@').next().unwrap_or(full_id).trim();
                    if !short.is_empty() && !short.contains("anything-to-prompt") {
                        cur_plugin = Some((full_id.to_string(), short.to_string()));
                    }
                }
            }
            continue;
        }
        if let Some((ref full_id, ref short_id)) = cur_plugin {
            if let Some((k, v)) = trimmed.split_once('=') {
                if k.trim() == "enabled" && v.trim() == "true" && seen.insert(short_id.clone()) {
                    let (label, desc) = match short_id.as_str() {
                        "documents" => ("Documents", "Create and edit documents"),
                        "pdf" => ("PDF", "Read, create, and verify PDFs"),
                        "spreadsheets" => ("Spreadsheets", "Create and edit spreadsheets"),
                        "presentations" => ("Presentations", "Create and edit presentations"),
                        "browser" => ("Browser", "Browse and automate web pages"),
                        "visualize" => ("Visualize", "Generate charts and diagrams"),
                        "template-creator" => ("Templates", "Create reusable templates"),
                        "computer-use" | "unified-computer-use" => ("Computer Use", "Control desktop apps"),
                        "codex-app-tools" => ("App Tools", "Codex desktop integration tools"),
                        _ => (short_id.as_str(), "Codex enabled plugin"),
                    };
                    out.push(HarnessOptionItem {
                        id: full_id.clone(),
                        label: label.to_string(),
                        desc: desc.to_string(),
                    });
                }
            }
        }
    }
    out
}

/// Maps an Antigravity model family (base or suffixed) + chosen reasoning effort onto the exact
/// concrete model ID advertised by `agy models` / `ConversationService`.
pub fn resolve_antigravity_model_for_effort(model_id: &str, effort: Option<&str>) -> String {
    let m = model_id.trim();
    if m.is_empty() {
        return String::new();
    }
    let lower = m.to_ascii_lowercase();
    if lower.starts_with("gemini-pro-orchestrator") || lower.starts_with("gpt-oss-") {
        return lower;
    }
    let base = lower
        .strip_suffix("-xhigh")
        .or_else(|| lower.strip_suffix("-high"))
        .or_else(|| lower.strip_suffix("-medium"))
        .or_else(|| lower.strip_suffix("-low"))
        .unwrap_or(&lower);
    let supports_xhigh = base == "gemini-4-neon" || base == "gemini-4-hydrogen";
    let supports_tier_suffix = matches!(
        base,
        "gemini-4-neon"
            | "gemini-4-carbon"
            | "gemini-4-argon"
            | "gemini-4-hydrogen"
            | "gemini-3.8-flash"
            | "claude-opus-5-5"
            | "claude-sonnet-5-5"
    );
    if !supports_tier_suffix {
        return m.to_string();
    }
    let eff_raw = effort
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    let mapped_suffix = match eff_raw.as_deref() {
        Some("low") => "low",
        Some("medium") => "medium",
        Some("high") => "high",
        Some("xhigh") | Some("max") => {
            if supports_xhigh {
                "xhigh"
            } else {
                "high"
            }
        }
        Some(_) => return m.to_string(),
        None => {
            if matches!(base, "gemini-4-neon" | "gemini-4-hydrogen") {
                "high"
            } else {
                "medium"
            }
        }
    };
    format!("{base}-{mapped_suffix}")
}

pub fn load_harness_composer_options(kind: HarnessKind) -> HarnessComposerOptions {
    match kind {
        HarnessKind::Antigravity => load_antigravity_options_local(),
        HarnessKind::Codex => {
            let local_exe = resolve_codex_exe();
            let codex_dir_opt = resolve_codex_home();
            let has_local_dir = codex_dir_opt.as_ref().is_some_and(|d| d.is_dir());

            let cfg_text = codex_dir_opt
                .as_deref()
                .and_then(|d| fs::read_to_string(d.join("config.toml")).ok())
                .unwrap_or_default();
            let cfg = parse_codex_config_toml_top_level(&cfg_text);
            let (active_provider_opt, provider_names) = parse_codex_providers_from_toml(&cfg_text);
            let provider_id = active_provider_opt.unwrap_or_else(|| "openai".to_string());
            let provider_name = provider_names
                .get(&provider_id)
                .cloned()
                .unwrap_or_else(|| {
                    if provider_id.eq_ignore_ascii_case("openai") {
                        "OpenAI".to_string()
                    } else {
                        provider_id.clone()
                    }
                });

            let (mut models, mut model_meta) = codex_dir_opt
                .as_deref()
                .map(|d| read_codex_models_from_cache_in_dir(d, &provider_id, &provider_name))
                .unwrap_or_default();

            // If local `models_cache.json` is absent but `codex` CLI is available, live-probe app-server
            if models.is_empty() {
                if let Some(ref exe) = local_exe {
                    if let Some(opts) = probe_codex_options_via_app_server(exe) {
                        return opts;
                    }
                }
            }

            // Ensure the user's configured `model` in config.toml is always selectable even without models_cache.json
            if let Some(ref cfg_m) = cfg.model {
                if !models.iter().any(|m| m.id == *cfg_m) {
                    models.insert(
                        0,
                        HarnessOptionItem {
                            id: cfg_m.clone(),
                            label: format_codex_model_display(cfg_m, None),
                            desc: format!("来自 config.toml · {provider_name}"),
                        },
                    );
                    model_meta.insert(
                        cfg_m.clone(),
                        HarnessModelMeta {
                            provider_id: Some(provider_id.clone()),
                            provider_name: Some(provider_name.clone()),
                            efforts: vec![
                                "low".into(),
                                "medium".into(),
                                "high".into(),
                                "xhigh".into(),
                                "max".into(),
                            ],
                            default_effort: cfg.effort.clone(),
                            badge: Some("当前".to_string()),
                        },
                    );
                }
            }

            let connected = local_exe.is_some() || has_local_dir || !models.is_empty();
            let default_model = cfg
                .model
                .clone()
                .or_else(|| models.first().map(|m| m.id.clone()))
                .unwrap_or_default();
            let default_effort = match cfg.effort.as_deref().unwrap_or("high") {
                "minimal" | "low" => "low",
                "medium" => "medium",
                "high" => "high",
                "xhigh" => "xhigh",
                "max" => "max",
                "ultra" => "ultra",
                _ => "high",
            }
            .to_string();
            let default_mode = codex_dir_opt
                .as_deref()
                .and_then(|d| transcript::read_codex_global_state_permission_mode_in_dir(d, ""))
                .or_else(|| {
                    transcript::map_codex_permission_mode(
                        cfg.approval_policy.as_deref(),
                        cfg.sandbox_mode.as_deref(),
                        cfg.approvals_reviewer.as_deref(),
                    )
                })
                .unwrap_or_else(|| "danger-full-access".to_string());

            let source_note = if !connected {
                "未检测到本机 Codex 安装".to_string()
            } else {
                "已读取本机 Codex 配置 · 支持实时双向写回".to_string()
            };

            HarnessComposerOptions {
                harness: "codex".to_string(),
                models,
                efforts: codex_standard_efforts(),
                modes: codex_standard_modes(),
                plugins: read_codex_enabled_plugins(),
                actions: vec![
                    HarnessOptionItem { id: "/plan".into(), label: "计划模式".into(), desc: "开启只读计划模式".into() },
                    HarnessOptionItem { id: "/goal".into(), label: "目标".into(), desc: "设置要持续追求的目标".into() },
                ],
                default_model,
                default_effort,
                default_mode,
                model_meta,
                connected,
                source_note,
            }
        }
        HarnessKind::ClaudeCode => load_claude_code_options_dynamic(),
        HarnessKind::Dsh => dsh_api::load_dsh_composer_options(None),
    }
}

pub fn list_harness_availability(
    dsh_connected: bool,
    custom_acp: &[crate::config::CustomAcpHarness],
    target_window_label: Option<&str>,
) -> Vec<HarnessAvailability> {
    let dsh_live = dsh_connected || dsh_api::resolve_live_dsh_launch_url(None).is_some();
    let agy = resolve_agy_exe();
    let codex = resolve_codex_exe();
    let claude = resolve_claude_exe();

    let agy_running = find_main_window_for_exe("antigravity.exe").is_some()
        || is_process_name_running("antigravity.exe");
    let codex_running = find_codex_desktop_window().is_some();
    let claude_running =
        find_main_window_for_exe("claude.exe").is_some() || is_process_name_running("claude.exe");
    let (codex_model, codex_effort, codex_access) = read_codex_config_display();
    let (claude_model, claude_effort, claude_access) = read_claude_code_config_display();
    let (agy_m_opt, agy_e_opt, agy_mode_opt) = local_options::read_antigravity_cli_defaults();
    let agy_model_label = match agy_m_opt.as_deref() {
        Some("gemini-4-neon") => "Gemini 4 Neon".to_string(),
        Some("gemini-4-carbon") => "Gemini 4 Carbon".to_string(),
        Some("gemini-4-hydrogen") => "Gemini 4 Hydrogen".to_string(),
        Some("claude-opus-5-5") => "Claude Opus 5.5".to_string(),
        Some("claude-sonnet-5-5") => "Claude Sonnet 5.5".to_string(),
        Some(other) => other.to_string(),
        None => "Gemini 4 Neon".to_string(),
    };
    let agy_effort_label = match agy_e_opt.as_deref() {
        Some("xhigh") => "XHigh".to_string(),
        Some("high") => "High".to_string(),
        Some("medium") => "Medium".to_string(),
        Some("low") => "Low".to_string(),
        Some(other) => other.to_string(),
        None => "High".to_string(),
    };
    let agy_access_label = match agy_mode_opt.as_deref() {
        Some("turbo") => "极速 (Turbo)".to_string(),
        Some("auto") => "自动 (Auto)".to_string(),
        Some("request-review") | Some("review") | Some("plan") | Some("default") => {
            "请求审查".to_string()
        }
        Some(other) => other.to_string(),
        None => "极速 (Turbo)".to_string(),
    };

    let mut list = vec![
        HarnessAvailability {
            id: "dsh".to_string(),
            label: "DeepSeek Harness".to_string(),
            subtitle: if dsh_live {
                "实时 HTTP RPC 双向同步".to_string()
            } else {
                "未连接本机 DSH 服务（可先启动 dsh web）".to_string()
            },
            available: dsh_live,
            running: dsh_live,
            exe_path: None,
            sync_note: "实时双向同步主程序".to_string(),
            model_label: String::new(),
            effort_label: String::new(),
            access_label: String::new(),
            provider_kind: "native".to_string(),
            accent: "#4d6bfe".to_string(),
            badge: "DS".to_string(),
            custom: false,
            command: String::new(),
            args: Vec::new(),
        },
        HarnessAvailability {
            id: "antigravity".to_string(),
            label: "Antigravity".to_string(),
            subtitle: "CLI / ACP 原生同步".to_string(),
            available: agy.is_some() || resolve_antigravity_desktop_exe().is_some(),
            running: agy_running,
            exe_path: agy.map(|p| p.to_string_lossy().to_string()),
            sync_note: "实时同步工作区、对话与配置".to_string(),
            model_label: agy_model_label,
            effort_label: agy_effort_label,
            access_label: agy_access_label,
            provider_kind: "native".to_string(),
            accent: "#4285f4".to_string(),
            badge: "AG".to_string(),
            custom: false,
            command: String::new(),
            args: Vec::new(),
        },
        HarnessAvailability {
            id: "codex".to_string(),
            label: "Codex".to_string(),
            subtitle: "app-server 双向同步".to_string(),
            available: codex.is_some(),
            running: codex_running,
            exe_path: codex.map(|p| p.to_string_lossy().to_string()),
            sync_note: "通过 app-server 实时写回配置与对话".to_string(),
            model_label: codex_model,
            effort_label: codex_effort,
            access_label: codex_access,
            provider_kind: "native".to_string(),
            accent: "#10a37f".to_string(),
            badge: "CX".to_string(),
            custom: false,
            command: String::new(),
            args: Vec::new(),
        },
        HarnessAvailability {
            id: "claude_code".to_string(),
            label: "Claude Code".to_string(),
            subtitle: "CLI 流式 & settings.json 同步".to_string(),
            available: claude.is_some(),
            running: claude_running,
            exe_path: claude.map(|p| p.to_string_lossy().to_string()),
            sync_note: "实时同步 settings.json 并在对话生效".to_string(),
            model_label: claude_model,
            effort_label: claude_effort,
            access_label: claude_access,
            provider_kind: "native".to_string(),
            accent: "#d97757".to_string(),
            badge: "CC".to_string(),
            custom: false,
            command: String::new(),
            args: Vec::new(),
        },
    ];

    // Append auto-discovered native ACP agents & user-configured custom ACP harnesses
    list.extend(crate::acp::list_acp_availability(custom_acp));

    // Append Universal Focused-Window Drop-In fallback (works with ANY closed app or webpage)
    let tgt_desc = target_window_label
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| format!("目标窗口：{s}"))
        .unwrap_or_else(|| "一键投递到任意聊天窗 / 网页输入框".to_string());
    list.push(HarnessAvailability {
        id: "universal".to_string(),
        label: "任意窗口投递".to_string(),
        subtitle: tgt_desc,
        available: true,
        running: true,
        exe_path: None,
        sync_note: "零侵入 · 粘贴后自动还原原剪贴板".to_string(),
        model_label: "万能投递".to_string(),
        effort_label: String::new(),
        access_label: "仅粘贴".to_string(),
        provider_kind: "universal".to_string(),
        accent: "#06b6d4".to_string(),
        badge: "投".to_string(),
        custom: false,
        command: String::new(),
        args: Vec::new(),
    });

    list
}

pub(crate) fn clean_windows_path(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix(r"\\?\") {
        return rest.to_string();
    }
    if trimmed.starts_with("file:///") {
        if let Ok(parsed) = url::Url::parse(trimmed) {
            if let Ok(path_buf) = parsed.to_file_path() {
                return path_buf.to_string_lossy().to_string();
            }
        }
        let rest = trimmed.trim_start_matches("file:///");
        return rest
            .replace("%3A", ":")
            .replace("%3a", ":")
            .replace("%20", " ")
            .replace('/', r"\");
    }
    trimmed.to_string()
}

/// Returns (and creates if missing) the unified default workspace directory
/// (`~/Documents/AnythingToPrompt`, falling back to `~/AnythingToPrompt`) so brand-new users
/// with zero existing workspaces can start chatting in any installed Harness immediately.
pub fn ensure_default_workspace_dir() -> PathBuf {
    let base = dirs::document_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join("AnythingToPrompt");
    let _ = fs::create_dir_all(&dir);
    dir
}

/// Resolves an explicit workspace directory if it exists on disk, otherwise falls back to
/// `ensure_default_workspace_dir()`.
pub fn resolve_effective_workspace_dir(cwd: Option<&str>) -> Option<String> {
    if let Some(dir) = cwd
        .map(clean_windows_path)
        .filter(|p| !p.trim().is_empty() && Path::new(p).is_dir())
    {
        return Some(dir);
    }
    let fallback = ensure_default_workspace_dir();
    if fallback.is_dir() {
        Some(fallback.to_string_lossy().to_string())
    } else {
        dirs::home_dir().map(|h| h.to_string_lossy().to_string())
    }
}

pub(crate) fn basename_of_path(path: &str) -> String {
    let cleaned = clean_windows_path(path);
    let trimmed = cleaned.trim_end_matches(['\\', '/']);
    if trimmed.is_empty() {
        return "默认工作区".to_string();
    }
    Path::new(trimmed)
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(trimmed)
        .to_string()
}

pub(crate) fn sanitize_title(raw: &str, fallback: &str) -> String {
    let first_line = raw
        .lines()
        .map(|l| l.trim())
        .find(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with("<USER_REQUEST>"))
        .unwrap_or(raw.trim());
    let cleaned = first_line
        .replace("<USER_REQUEST>", "")
        .replace("</USER_REQUEST>", "")
        .replace("\\*", "")
        .trim()
        .to_string();
    if cleaned.is_empty() {
        return fallback.to_string();
    }
    let mut chars = cleaned.chars();
    let truncated: String = chars.by_ref().take(36).collect();
    if chars.next().is_some() {
        format!("{truncated}…")
    } else {
        truncated
    }
}

pub(crate) fn short_id(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

pub fn push_harness_event_to_bar(app: &AppHandle, evt: &HarnessStreamEvent) {
    if let Some(bar_win) = app.get_webview_window("bar") {
        if let Ok(json) = serde_json::to_string(evt) {
            let js = format!(
                "(function(){{ if (typeof window.__DSB_HARNESS_EVENT__ === 'function') {{ window.__DSB_HARNESS_EVENT__({json}); }} }})();"
            );
            let _ = bar_win.eval(&js);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_antigravity_transcript_and_strips_request_tags() {
        let sample = concat!(
            r#"{"step_index":0,"type":"USER_INPUT","content":"<USER_REQUEST>\n帮我检查一下登录按钮\n</USER_REQUEST>\n<ADDITIONAL_METADATA>now</ADDITIONAL_METADATA>"}"#,
            "\n",
            r#"{"step_index":1,"type":"PLANNER_RESPONSE","content":""}"#,
            "\n",
            r#"{"step_index":2,"type":"PLANNER_RESPONSE","content":"已经定位到登录按钮组件。"}"#,
            "\n"
        );
        let msgs = parse_antigravity_transcript_lines(sample);
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0].role, "user");
        assert_eq!(msgs[0].text, "帮我检查一下登录按钮");
        assert_eq!(msgs[1].role, "assistant");
        assert_eq!(msgs[1].text, "已经定位到登录按钮组件。");
    }

    #[test]
    fn parses_codex_rollout_messages_only() {
        let sample = concat!(
            r#"{"type":"response_item","payload":{"type":"message","id":"m1","role":"developer","content":[{"type":"input_text","text":"sys"}]}}"#,
            "\n",
            r#"{"type":"response_item","payload":{"type":"message","id":"m2","role":"user","content":[{"type":"input_text","text":"修复构建报错"}]}}"#,
            "\n",
            r#"{"type":"response_item","payload":{"type":"message","id":"m3","role":"assistant","content":[{"type":"output_text","text":"已修复 Cargo.toml 依赖。"}]}}"#,
            "\n"
        );
        let msgs = parse_codex_rollout_lines(sample);
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0].role, "user");
        assert_eq!(msgs[0].text, "修复构建报错");
        assert_eq!(msgs[1].role, "assistant");
        assert_eq!(msgs[1].text, "已修复 Cargo.toml 依赖。");
    }

    #[test]
    fn cleans_windows_verbatim_paths_and_extracts_basename() {
        assert_eq!(
            clean_windows_path(r"\\?\D:\Projects\Deepseek-Harness\DSH-SampleUI"),
            r"D:\Projects\Deepseek-Harness\DSH-SampleUI"
        );
        assert_eq!(
            basename_of_path(r"\\?\D:\Projects\Deepseek-Harness\DSH-SampleUI"),
            "DSH-SampleUI"
        );
    }

    #[test]
    fn parses_claude_code_transcript_and_skips_thinking_and_sidechain() {
        let sample = concat!(
            r#"{"type":"user","isMeta":true,"message":{"role":"user","content":"<local-command-caveat>ignored</local-command-caveat>"}}"#,
            "\n",
            r#"{"type":"user","uuid":"u1","isSidechain":false,"message":{"role":"user","content":"检查一下 harness.rs 的接口"}}"#,
            "\n",
            r#"{"type":"assistant","uuid":"a1","isSidechain":false,"message":{"id":"msg_1","role":"assistant","content":[{"type":"thinking","thinking":"internal"}]}}"#,
            "\n",
            r#"{"type":"assistant","uuid":"a2","isSidechain":false,"message":{"id":"msg_1","role":"assistant","content":[{"type":"text","text":"已完成接口检查，所有类型匹配。"}]}}"#,
            "\n",
            r#"{"type":"assistant","uuid":"a3","isSidechain":true,"message":{"id":"msg_2","role":"assistant","content":[{"type":"text","text":"subagent noise"}]}}"#,
            "\n"
        );
        let msgs = parse_claude_code_transcript_lines(sample);
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0].role, "user");
        assert_eq!(msgs[0].text, "检查一下 harness.rs 的接口");
        assert_eq!(msgs[1].role, "assistant");
        assert_eq!(msgs[1].text, "已完成接口检查，所有类型匹配。");
    }

    #[test]
    fn parses_claude_code_stream_json_deltas_tools_and_errors() {
        let mut st = ClaudeStreamParseState::default();
        let e1 = parse_claude_stream_json_line(
            "t1",
            r#"{"type":"system","subtype":"init","session_id":"sess-cc-1","model":"claude-opus-5[1m]"}"#,
            &mut st,
        );
        assert_eq!(e1.len(), 1);
        assert_eq!(e1[0].kind, "session");
        assert_eq!(e1[0].session_id.as_deref(), Some("sess-cc-1"));

        let e2 = parse_claude_stream_json_line(
            "t1",
            r#"{"type":"stream_event","event":{"type":"content_block_start","content_block":{"type":"tool_use","name":"Read"}}}"#,
            &mut st,
        );
        assert_eq!(e2.len(), 1);
        assert_eq!(e2[0].kind, "tool");
        assert_eq!(e2[0].tool_name.as_deref(), Some("Read"));

        let e3 = parse_claude_stream_json_line(
            "t1",
            r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"你好，"}}}"#,
            &mut st,
        );
        assert_eq!(e3.len(), 1);
        assert_eq!(e3[0].kind, "delta");
        assert_eq!(e3[0].text.as_deref(), Some("你好，"));

        let e4 = parse_claude_stream_json_line(
            "t1",
            r#"{"type":"result","is_error":false,"result":"你好，世界","session_id":"sess-cc-1"}"#,
            &mut st,
        );
        assert_eq!(e4.len(), 1);
        assert_eq!(e4[0].kind, "completed");

        // Error case (e.g. unauthenticated)
        let mut st_err = ClaudeStreamParseState::default();
        let e_err = parse_claude_stream_json_line(
            "t2",
            r#"{"type":"result","is_error":true,"result":"Not logged in · Please run /login","session_id":"sess-err"}"#,
            &mut st_err,
        );
        assert!(e_err.iter().any(|e| e.kind == "error" && e.error.as_deref() == Some("Not logged in · Please run /login")));
    }

    #[test]
    fn readonly_catalog_loaders_succeed_without_mutating_local_dbs() {
        let avail = list_harness_availability(true, &[], Some("Chrome · ChatGPT"));
        assert!(avail.len() >= 5);
        assert!(avail.iter().any(|a| a.id == "claude_code"));
        assert!(avail.iter().any(|a| a.id == "universal" && a.subtitle.contains("Chrome")));
        let ag = load_antigravity_catalog();
        assert_eq!(ag.harness, "antigravity");
        assert!(ag.error.is_none());
        if let Some(first_conv) = ag.groups.iter().flat_map(|g| g.convs.iter()).next() {
            let msgs = load_external_messages(HarnessKind::Antigravity, &first_conv.id);
            eprintln!(
                "[LIVE-VERIFY] Antigravity: {} groups, first_conv={}, msgs={}",
                ag.groups.len(),
                first_conv.title,
                msgs.len()
            );
        }

        let cx = load_codex_catalog();
        assert_eq!(cx.harness, "codex");
        assert!(cx.error.is_none());
        for g in &cx.groups {
            for c in &g.convs {
                assert_ne!(c.source, "exec", "exec threads must stay filtered out");
                assert!(!c.source.starts_with('{'), "subagents must stay filtered out");
            }
        }
        if let Some(first_conv) = cx.groups.iter().flat_map(|g| g.convs.iter()).next() {
            let msgs = load_external_messages(HarnessKind::Codex, &first_conv.id);
            eprintln!(
                "[LIVE-VERIFY] Codex: {} groups, first_conv={}, msgs={}",
                cx.groups.len(),
                first_conv.title,
                msgs.len()
            );
        }

        let cc = load_claude_code_catalog();
        assert_eq!(cc.harness, "claude_code");
        assert!(cc.error.is_none());
        if let Some(first_conv) = cc.groups.iter().flat_map(|g| g.convs.iter()).next() {
            let msgs = load_external_messages(HarnessKind::ClaudeCode, &first_conv.id);
            eprintln!(
                "[LIVE-VERIFY] ClaudeCode: {} groups, first_conv={}, msgs={}",
                cc.groups.len(),
                first_conv.title,
                msgs.len()
            );
        }
    }

    #[test]
    fn builds_authenticated_dsh_focus_url_with_session_fragment() {
        let with_sid = build_dsh_focus_url(
            "http://127.0.0.1:3080/?token=secret-tok&dsh_bar_clone=1&dsb_mode=lip",
            Some("session-abc-123"),
        );
        assert_eq!(
            with_sid,
            "http://127.0.0.1:3080/?token=secret-tok#atp_session=session-abc-123"
        );
        let without_sid = build_dsh_focus_url("http://127.0.0.1:3080/?token=secret-tok", Some("  "));
        assert_eq!(without_sid, "http://127.0.0.1:3080/?token=secret-tok");
    }

    #[test]
    fn resolves_antigravity_model_variants_and_codex_turn_params_and_claude_stats() {
        // 1. Antigravity model + effort resolution against live `agy models` IDs
        assert_eq!(
            resolve_antigravity_model_for_effort("gemini-4-neon", Some("low")),
            "gemini-4-neon-low"
        );
        assert_eq!(
            resolve_antigravity_model_for_effort("gemini-4-neon-high", Some("xhigh")),
            "gemini-4-neon-xhigh"
        );
        assert_eq!(
            resolve_antigravity_model_for_effort("gemini-4-neon", None),
            "gemini-4-neon-high"
        );
        assert_eq!(
            resolve_antigravity_model_for_effort("claude-opus-5-5-medium", Some("max")),
            "claude-opus-5-5-high"
        );
        assert_eq!(
            resolve_antigravity_model_for_effort("gemini-pro-orchestrator-neon", Some("low")),
            "gemini-pro-orchestrator-neon"
        );

        // 2. Codex TurnStartParams: valid AskForApproval + auto_review + serviceTier priority + native max/ultra + plugin mention
        let cx_params = build_codex_turn_start_params(
            "thread-1",
            Some("gpt-6-luna"),
            Some("max"),
            Some("help-approve"),
            Some(true),
            Some(false),
            &["documents@openai-curated".to_string()],
            &[],
            "整理文档",
        );
        assert_eq!(cx_params["approvalPolicy"], serde_json::json!("on-request"));
        assert_eq!(cx_params["approvalsReviewer"], serde_json::json!("auto_review"));
        assert_eq!(cx_params["effort"], serde_json::json!("max"));
        assert_eq!(cx_params["serviceTier"], serde_json::json!("priority"));
        let inputs = cx_params["input"].as_array().unwrap();
        assert_eq!(inputs[0]["type"], serde_json::json!("mention"));
        assert_eq!(inputs[0]["name"], serde_json::json!("documents"));
        assert_eq!(inputs[0]["path"], serde_json::json!("plugin://documents@openai-curated"));

        // 3. Codex Plan Mode enforces readOnly sandbox
        let cx_plan = build_codex_turn_start_params(
            "thread-1",
            None,
            None,
            Some("danger-full-access"),
            Some(false),
            Some(true),
            &[],
            &[],
            "设计架构",
        );
        assert_eq!(cx_plan["sandboxPolicy"]["type"], serde_json::json!("readOnly"));
        assert_eq!(cx_plan["serviceTier"], serde_json::json!("default"));

        // 4. Claude Code session stats parser
        let cc_jsonl = concat!(
            r#"{"type":"assistant","message":{"id":"m1","model":"claude-opus-5-5","usage":{"input_tokens":1200,"output_tokens":340,"cache_read_input_tokens":5000,"cache_creation_input_tokens":200}}}"#,
            "\n",
            r#"{"type":"assistant","message":{"id":"m1","model":"claude-opus-5-5","usage":{"input_tokens":1200,"output_tokens":340,"cache_read_input_tokens":5000,"cache_creation_input_tokens":200}}}"#,
            "\n",
            r#"{"type":"assistant","message":{"id":"m2","model":"claude-opus-5-5","usage":{"input_tokens":800,"output_tokens":160,"cache_read_input_tokens":6000,"cache_creation_input_tokens":0}}}"#,
            "\n"
        );
        let stats = parse_claude_session_stats_lines("sess-1", cc_jsonl);
        assert_eq!(stats.turns, 2);
        assert_eq!(stats.input_tokens, 2000);
        assert_eq!(stats.output_tokens, 500);
        assert_eq!(stats.cache_read_tokens, 11000);
        assert_eq!(stats.total_tokens, 13700);
        assert!(stats.summary_markdown.contains("13700"));
    }

    #[test]
    fn resolve_effective_workspace_dir_falls_back_to_default_workspace() {
        let fallback = resolve_effective_workspace_dir(None).expect("default workspace must resolve");
        assert!(Path::new(&fallback).is_dir());
        assert!(fallback.ends_with("AnythingToPrompt"));

        let missing = resolve_effective_workspace_dir(Some(r"Z:\definitely_nonexistent_atp_dir_99999"))
            .expect("missing dir should fall back to default workspace");
        assert_eq!(missing, fallback);

        let tmp = std::env::temp_dir();
        let tmp_str = tmp.to_string_lossy().to_string();
        let explicit = resolve_effective_workspace_dir(Some(&tmp_str)).expect("existing dir should be kept");
        assert_eq!(explicit, tmp_str);
    }

    #[test]
    fn parses_per_session_model_effort_and_permission_across_harnesses() {
        // 1. Antigravity canonical base model/effort + permission_preset + plan_execute parser
        assert_eq!(
            parse_antigravity_model_and_effort("claude-opus-5-5-high"),
            (Some("claude-opus-5-5".to_string()), Some("high".to_string()))
        );
        assert_eq!(
            parse_antigravity_model_and_effort("gemini-4-neon-xhigh"),
            (Some("gemini-4-neon".to_string()), Some("xhigh".to_string()))
        );
        assert_eq!(
            parse_antigravity_model_and_effort("gemini-4-neon"),
            (Some("gemini-4-neon".to_string()), None)
        );
        assert_eq!(
            parse_antigravity_permission_preset(
                r#"title:"Debug" permission_preset:AGENT_PERMISSION_PRESET_TURBO plan_execute:true"#
            ),
            Some("turbo".to_string())
        );
        assert_eq!(
            parse_antigravity_permission_preset("permission_preset:AGENT_PERMISSION_PRESET_AUTO"),
            Some("auto".to_string())
        );
        assert_eq!(
            parse_antigravity_permission_preset(
                "permission_preset:AGENT_PERMISSION_PRESET_REQUEST_REVIEW"
            ),
            Some("request-review".to_string())
        );
        assert_eq!(
            transcript::parse_antigravity_last_user_view_seconds(
                r#"title:"Debug" last_user_view_time:{seconds:1796809707 nanos:603000000}"#
            ),
            Some(1_796_809_707)
        );
        let t_old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1000);
        let t_new = std::time::UNIX_EPOCH + std::time::Duration::from_secs(2000);
        assert!(transcript::should_prefer_antigravity_desktop_state_model(
            true,
            true,
            t_new,
            Some(t_old),
        ));
        assert!(!transcript::should_prefer_antigravity_desktop_state_model(
            true,
            false,
            t_new,
            Some(t_old),
        ));
        assert!(!transcript::should_prefer_antigravity_desktop_state_model(
            true,
            true,
            t_old,
            Some(t_new),
        ));
        assert!(transcript::should_prefer_antigravity_desktop_state_model(
            false,
            false,
            t_old,
            None,
        ));
        assert_eq!(
            parse_antigravity_plan_execute("permission_preset:AGENT_PERMISSION_PRESET_TURBO plan_execute:true"),
            Some(true)
        );
        let ag_tail = concat!(
            r#"{"type":"USER_INPUT","content":"hi"}"#,
            "\n",
            r#"{"type":"PLANNER_RESPONSE","model":"gemini-4-carbon-high","content":"ok"}"#,
            "\n"
        );
        assert_eq!(
            parse_antigravity_latest_model_from_transcript(ag_tail),
            Some("gemini-4-carbon-high".to_string())
        );
        assert_eq!(
            parse_antigravity_state_last_model(
                "agent_onboarding_completed: AGENT_ONBOARDING_STATE_COMPLETED\nlast_selected_agent_model:  MODEL_PLACEHOLDER_M537\n"
            ),
            (Some("gemini-pro-orchestrator-neon".to_string()), None)
        );
        assert_eq!(
            parse_antigravity_state_last_model("last_selected_agent_model: MODEL_PLACEHOLDER_M532"),
            (Some("gemini-4-neon".to_string()), Some("high".to_string()))
        );
        assert_eq!(
            parse_antigravity_state_last_model("last_selected_agent_model: MODEL_PLACEHOLDER_M402"),
            (Some("claude-opus-5-5".to_string()), Some("high".to_string()))
        );

        // 2. Codex turn_context + live SQLite precedence parser
        let cx_tail = concat!(
            r#"{"type":"session_meta","payload":{"id":"t1"}}"#,
            "\n",
            r#"{"type":"turn_context","payload":{"model":"gpt-6.1-terra","effort":"xhigh","approval_policy":"on-request","approvals_reviewer":"auto_review","sandbox_policy":{"type":"workspace-write"},"collaboration_mode":{"mode":"plan"}}}"#,
            "\n"
        );
        // 2a. When state_5.sqlite has live thread/settings/update fields, DB wins over stale rollout
        let (cx_m_db, cx_e_db, cx_mode_db, cx_plan_db) =
            parse_codex_session_state_from_turn_context(
                cx_tail,
                Some("gpt-6.2-astra"),
                Some("ultra"),
                Some("never"),
                Some(r#"{"type":"disabled"}"#),
            );
        assert_eq!(cx_m_db.as_deref(), Some("gpt-6.2-astra"));
        assert_eq!(cx_e_db.as_deref(), Some("ultra"));
        assert_eq!(cx_mode_db.as_deref(), Some("danger-full-access"));
        assert_eq!(cx_plan_db, Some(true));

        // 2b. When DB fields are absent, rollout turn_context supplies fallback values
        let (cx_m, cx_e, cx_mode, cx_plan) =
            parse_codex_session_state_from_turn_context(cx_tail, None, None, None, None);
        assert_eq!(cx_m.as_deref(), Some("gpt-6.1-terra"));
        assert_eq!(cx_e.as_deref(), Some("xhigh"));
        assert_eq!(cx_mode.as_deref(), Some("help-approve"));
        assert_eq!(cx_plan, Some(true));

        // 2c. Codex config.toml parser + service_tier + official RPC writeback builders
        let sample_toml = concat!(
            "model = \"gpt-6-luna\"\n",
            "model_reasoning_effort = \"ultra\"\n",
            "sandbox_mode = \"danger-full-access\"\n",
            "service_tier = \"priority\"\n",
            "[plugins.\"pdf@openai-primary-runtime\"]\n",
            "enabled = true\n"
        );
        let parsed_cfg = parse_codex_config_toml_top_level(sample_toml);
        assert_eq!(parsed_cfg.model.as_deref(), Some("gpt-6-luna"));
        assert_eq!(parsed_cfg.effort.as_deref(), Some("ultra"));
        assert_eq!(parsed_cfg.sandbox_mode.as_deref(), Some("danger-full-access"));
        assert_eq!(parse_codex_service_tier_fast(parsed_cfg.service_tier.as_deref()), Some(true));
        assert_eq!(parse_codex_service_tier_fast(Some("fast")), Some(true));
        assert_eq!(parse_codex_service_tier_fast(Some("default")), Some(false));

        let edits = build_codex_config_batch_write_edits(
            Some("gpt-6.2-astra"),
            Some("ultra"),
            Some("help-approve"),
            Some(true),
        );
        assert!(edits.iter().any(|e| e["keyPath"] == "model" && e["value"] == "gpt-6.2-astra"));
        assert!(edits.iter().any(|e| e["keyPath"] == "model_reasoning_effort" && e["value"] == "ultra"));
        assert!(edits.iter().any(|e| e["keyPath"] == "service_tier" && e["value"] == "priority"));
        assert!(edits.iter().any(|e| e["keyPath"] == "approvals_reviewer" && e["value"] == "auto_review"));

        let upd = build_codex_thread_settings_update_params(
            "tid-42",
            Some("gpt-6.2-astra"),
            Some("ultra"),
            Some("danger-full-access"),
            Some(false),
            None,
        );
        assert_eq!(upd["threadId"], serde_json::json!("tid-42"));
        assert_eq!(upd["model"], serde_json::json!("gpt-6.2-astra"));
        assert_eq!(upd["effort"], serde_json::json!("ultra"));
        assert_eq!(upd["serviceTier"], serde_json::Value::Null);
        assert_eq!(upd["approvalPolicy"], serde_json::json!("never"));
        assert_eq!(upd["sandboxPolicy"]["type"], serde_json::json!("dangerFullAccess"));

        // 3. Claude Code JSONL parser (ignores <synthetic> and sidechain)
        let cc_tail = concat!(
            r#"{"type":"user","permissionMode":"acceptEdits","message":{"content":"fix"}}"#,
            "\n",
            r#"{"type":"assistant","message":{"model":"claude-sonnet-5-5-20260514","content":[]}}"#,
            "\n",
            r#"{"type":"assistant","isSidechain":true,"message":{"model":"claude-haiku-5-5","content":[]}}"#,
            "\n",
            r#"{"type":"assistant","message":{"model":"<synthetic>","content":[]}}"#,
            "\n"
        );
        let (cc_m, cc_mode) = parse_claude_session_state_from_jsonl(cc_tail);
        assert_eq!(cc_m.as_deref(), Some("claude-sonnet-5-5"));
        assert_eq!(cc_mode.as_deref(), Some("acceptEdits"));
    }
}
