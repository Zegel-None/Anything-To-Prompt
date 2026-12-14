//! WebCodex-MCP local bridge adapter.
//!
//! Enables Anything-to-Prompt to target web AI chats (Edge AI Studio / Gemini / ChatGPT
//! connected via MCP SuperAssistant G -> `localhost:3006/sse` -> `127.0.0.1:7750/mcp`):
//! - Discovers registered WebCodex projects (`%APPDATA%\webcodex\environment\project-registry\*.toml`).
//! - Mirrors `atp.ctx/1` router JSON, leaf files, and screenshots into `<project_root>/.atp-bridge/<turn>/`
//!   with project-relative POSIX paths (so `webcodex.read_files` / `webcodex.read_media` pass containment checks)
//!   and writes `.atp-bridge/.gitignore` (`*`) so user repositories stay clean.
//! - Enumerates open Edge/Chrome browser windows as explicit delivery targets.
//! - Probes `7750` / `3006` ports and invokes `mcp-ops.ps1 -Action restart -NoPause` on demand.

use crate::universal;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

pub const WEBCODEX_SERVER_PORT: u16 = 7750;
pub const WEBCODEX_PROXY_PORT: u16 = 3006;
pub const WEBCODEX_ATP_BRIDGE_PORT: u16 = 17755;
pub const WEBCODEX_BRIDGE_DIR: &str = ".atp-bridge";
pub const MAX_MIRRORED_EXTERNAL_FILE_BYTES: u64 = 20 * 1024 * 1024;
pub const MAX_NATIVE_IMAGE_ATTACH_BYTES: u64 = 4 * 1024 * 1024;
pub const MAX_NATIVE_IMAGE_ATTACH_COUNT: usize = 4;
pub const DEFAULT_MIRROR_KEEP_TURNS: usize = 12;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebCodexProject {
    pub ref_id: String,
    pub full_id: String,
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebTargetWindow {
    pub id: String,
    pub hwnd: isize,
    pub title: String,
    pub process_name: String,
    pub is_ai_web: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebExtensionTab {
    pub tab_id: i64,
    #[serde(default)]
    pub window_id: i64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub site: String,
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub focused: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebCodexBridgeStatus {
    pub server_online: bool,
    pub proxy_online: bool,
    #[serde(default)]
    pub extension_connected: bool,
    #[serde(default)]
    pub tab_count: usize,
    pub active: bool,
    pub configured: bool,
    pub project_count: usize,
    pub ops_script_path: Option<String>,
    pub projects: Vec<WebCodexProject>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebCodexMirrorResult {
    pub project_ref: String,
    pub project_name: String,
    pub router_rel_path: String,
    pub image_rel_paths: Vec<String>,
    pub file_rel_paths: Vec<String>,
    pub pick_count: usize,
}

pub fn strip_win_extended_prefix(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = trimmed.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn project_registry_dir() -> PathBuf {
    if let Ok(env_dir) = std::env::var("WEBCODEX_PROJECT_REGISTRY_DIR") {
        let trimmed = env_dir.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    if let Some(roaming) = dirs::config_dir() {
        return roaming
            .join("webcodex")
            .join("environment")
            .join("project-registry");
    }
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("AppData")
        .join("Roaming")
        .join("webcodex")
        .join("environment")
        .join("project-registry")
}

fn unescape_toml_basic_string(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('\\') => out.push('\\'),
                Some('"') => out.push('"'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn parse_toml_string_value(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        Some(unescape_toml_basic_string(&s[1..s.len() - 1]))
    } else if s.len() >= 2 && s.starts_with('\'') && s.ends_with('\'') {
        Some(s[1..s.len() - 1].to_string())
    } else {
        None
    }
}

pub fn parse_project_registry_toml(
    content: &str,
    stem: &str,
    idx: usize,
) -> Option<WebCodexProject> {
    let cleaned = content.strip_prefix('\u{feff}').unwrap_or(content);
    let mut id = None;
    let mut name = None;
    let mut path = None;
    for raw_line in cleaned.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('[') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let key = k.trim();
        match key {
            "id" => id = parse_toml_string_value(v),
            "name" => name = parse_toml_string_value(v),
            "path" => path = parse_toml_string_value(v),
            _ => {}
        }
    }
    let raw_path = path?;
    let clean_path = strip_win_extended_prefix(&raw_path);
    if clean_path.trim().is_empty() {
        return None;
    }
    Some(WebCodexProject {
        ref_id: format!("~p{idx}"),
        full_id: id.unwrap_or_else(|| stem.to_string()),
        name: name.unwrap_or_else(|| stem.to_string()),
        path: clean_path,
    })
}

pub fn list_projects_in_dir(dir: &Path) -> Vec<WebCodexProject> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut toml_files: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("toml"))
        })
        .collect();
    // Keep exact alphabetical sort matching `webcodex-media-facade/server.py` (`sorted(glob("*.toml"))`)
    // so `~p1`, `~p2`, ... stay 1:1 aligned with upstream WebCodex refs.
    toml_files.sort_by(|a, b| a.file_name().cmp(&b.file_name()));

    let mut out = Vec::new();
    for (i, fp) in toml_files.into_iter().enumerate() {
        let Ok(raw) = fs::read_to_string(&fp) else {
            continue;
        };
        let stem = fp
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("project");
        if let Some(proj) = parse_project_registry_toml(&raw, stem, i + 1) {
            out.push(proj);
        }
    }
    out
}

pub fn list_projects() -> Vec<WebCodexProject> {
    list_projects_in_dir(&project_registry_dir())
}

pub fn resolve_project(needle: &str) -> Option<WebCodexProject> {
    let q = needle.trim();
    if q.is_empty() {
        return list_projects().into_iter().next();
    }
    let q_lower = q.to_ascii_lowercase();
    let projects = list_projects();
    projects
        .iter()
        .find(|p| {
            p.ref_id.eq_ignore_ascii_case(q)
                || p.full_id.eq_ignore_ascii_case(q)
                || p.name.eq_ignore_ascii_case(q)
                || p.path.replace('\\', "/").to_ascii_lowercase()
                    == q_lower.replace('\\', "/")
        })
        .cloned()
        .or_else(|| projects.into_iter().next())
}

pub fn is_tcp_port_open(addr: &str, port: u16, timeout_ms: u64) -> bool {
    let Ok(sock_addr) = format!("{addr}:{port}").parse::<SocketAddr>() else {
        return false;
    };
    TcpStream::connect_timeout(&sock_addr, Duration::from_millis(timeout_ms)).is_ok()
}

pub fn is_webcodex_server_online() -> bool {
    is_tcp_port_open("127.0.0.1", WEBCODEX_SERVER_PORT, 220)
}

pub fn is_webcodex_proxy_online() -> bool {
    is_tcp_port_open("127.0.0.1", WEBCODEX_PROXY_PORT, 220)
        || is_tcp_port_open("[::1]", WEBCODEX_PROXY_PORT, 220)
}

pub fn resolve_ops_script_path(custom: Option<&str>) -> Option<PathBuf> {
    if let Some(raw) = custom {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    if let Some(desktop) = dirs::desktop_dir() {
        let cand = desktop
            .join("项目部署")
            .join("WebCodex-MCP")
            .join("mcp-ops.ps1");
        if cand.is_file() {
            return Some(cand);
        }
    }
    if let Some(home) = dirs::home_dir() {
        let cand = home
            .join("Desktop")
            .join("项目部署")
            .join("WebCodex-MCP")
            .join("mcp-ops.ps1");
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

pub fn inspect_bridge_status(custom_ops_script: Option<&str>) -> WebCodexBridgeStatus {
    let projects = list_projects();
    let server_online = is_webcodex_server_online();
    let proxy_online = is_webcodex_proxy_online();
    let ext_health = fetch_extension_health();
    let extension_connected = ext_health
        .as_ref()
        .map(|h| h.extension_connected)
        .unwrap_or(false);
    let tab_count = ext_health.as_ref().map(|h| h.tabs.len()).unwrap_or(0);
    let ops_script = resolve_ops_script_path(custom_ops_script);
    let configured = !projects.is_empty() || ops_script.is_some();
    WebCodexBridgeStatus {
        server_online,
        proxy_online,
        extension_connected,
        tab_count,
        active: server_online && proxy_online,
        configured,
        project_count: projects.len(),
        ops_script_path: ops_script.map(|p| p.to_string_lossy().to_string()),
        projects,
    }
}

pub fn restart_bridge(custom_ops_script: Option<&str>) -> Result<WebCodexBridgeStatus, String> {
    let Some(script_path) = resolve_ops_script_path(custom_ops_script) else {
        return Err("未找到 WebCodex-MCP 的 mcp-ops.ps1 运维脚本".to_string());
    };
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};
        use windows::Win32::System::Threading::CREATE_NO_WINDOW;

        let output = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
                &script_path.to_string_lossy(),
                "-Action",
                "restart",
                "-NoPause",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW.0)
            .output()
            .map_err(|e| format!("启动 mcp-ops.ps1 失败: {e}"))?;

        if !output.status.success() {
            let err_txt = String::from_utf8_lossy(&output.stderr).trim().to_string();
            log::warn!("[WEBCODEX] mcp-ops.ps1 restart exited {:?}: {err_txt}", output.status.code());
        }
        Ok(inspect_bridge_status(custom_ops_script))
    }
    #[cfg(not(windows))]
    {
        let _ = script_path;
        Err("仅支持 Windows 平台重启 WebCodex-MCP".to_string())
    }
}

fn is_browser_process(proc_name: &str) -> bool {
    matches!(
        proc_name.to_ascii_lowercase().as_str(),
        "msedge" | "chrome" | "brave" | "firefox" | "arc" | "zen" | "chromium" | "vivaldi" | "opera"
    )
}

fn is_ai_web_title(title: &str) -> bool {
    let lower = title.to_ascii_lowercase();
    [
        "ai studio",
        "gemini",
        "chatgpt",
        "claude",
        "deepseek",
        "perplexity",
        "poe",
        "grok",
        "kimi",
        "qwen",
        "tongyi",
        "yuanbao",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
}

#[cfg(windows)]
pub fn list_web_target_windows() -> Vec<WebTargetWindow> {
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, IsWindowVisible};

    struct CollectCtx {
        rows: Vec<WebTargetWindow>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut CollectCtx);
        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        let raw = hwnd.0 as isize;
        let Some(info) = universal::capture_target_window(raw) else {
            return BOOL(1);
        };
        if !is_browser_process(&info.process_name) || info.title.trim().is_empty() {
            return BOOL(1);
        }
        let is_ai_web = is_ai_web_title(&info.title);
        ctx.rows.push(WebTargetWindow {
            id: format!("hwnd:{raw}"),
            hwnd: raw,
            title: info.title,
            process_name: info.process_name,
            is_ai_web,
        });
        BOOL(1)
    }

    let mut ctx = CollectCtx { rows: Vec::new() };
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut ctx as *mut CollectCtx as isize));
    }
    ctx.rows.sort_by(|a, b| {
        b.is_ai_web
            .cmp(&a.is_ai_web)
            .then_with(|| a.title.cmp(&b.title))
    });
    ctx.rows.truncate(12);
    ctx.rows
}

#[cfg(not(windows))]
pub fn list_web_target_windows() -> Vec<WebTargetWindow> {
    Vec::new()
}

pub fn resolve_target_hwnd(session_id: Option<&str>, fallback_hwnd: isize) -> isize {
    if let Some(sid) = session_id {
        if let Some(rest) = sid.trim().strip_prefix("hwnd:") {
            if let Ok(hwnd) = rest.parse::<isize>() {
                if universal::is_target_hwnd_still_valid(hwnd) {
                    return hwnd;
                }
            }
        }
    }
    fallback_hwnd
}

fn to_posix_rel(rel: &Path) -> String {
    rel.to_string_lossy().replace('\\', "/")
}

fn sanitize_segment(raw: &str, fallback: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches(['.', '_']);
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.to_string()
    }
}

fn relative_if_inside(root: &Path, candidate: &Path) -> Option<String> {
    let canon_root = fs::canonicalize(root).ok()?;
    let canon_cand = fs::canonicalize(candidate).ok()?;
    let rel = canon_cand.strip_prefix(&canon_root).ok()?;
    Some(to_posix_rel(rel))
}

fn prune_old_bridge_turns(bridge_root: &Path, keep_turns: usize) {
    let Ok(rd) = fs::read_dir(bridge_root) else {
        return;
    };
    let mut dirs_with_mtime: Vec<(PathBuf, SystemTime)> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_dir()
                && p.file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|n| n.starts_with("turn-"))
        })
        .map(|p| {
            let mtime = fs::metadata(&p)
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            (p, mtime)
        })
        .collect();

    if dirs_with_mtime.len() <= keep_turns {
        return;
    }
    dirs_with_mtime.sort_by(|a, b| b.1.cmp(&a.1));
    for (stale_dir, _) in dirs_with_mtime.into_iter().skip(keep_turns) {
        let _ = fs::remove_dir_all(stale_dir);
    }
}

fn ensure_bridge_gitignore(bridge_root: &Path) -> Result<(), String> {
    let gitignore = bridge_root.join(".gitignore");
    if !gitignore.is_file() {
        fs::write(&gitignore, b"*\n").map_err(|e| format!("写入 .atp-bridge/.gitignore 失败: {e}"))?;
    }
    Ok(())
}

/// Mirrors an `atp.ctx/1` router directory and its referenced screenshots/leaves into
/// `<project_root>/.atp-bridge/<turn_folder>/` and rewrites every path inside `router.json`
/// into project-relative POSIX paths so `webcodex.read_files` and `webcodex.read_media`
/// can read them directly within WebCodex's containment boundary.
pub fn mirror_router_to_project(
    router_path: &Path,
    project_root: &Path,
    project_ref: &str,
    project_name: &str,
    turn_id: &str,
    keep_turns: usize,
) -> Result<WebCodexMirrorResult, String> {
    if !project_root.is_dir() {
        return Err(format!(
            "WebCodex 项目目录不存在：{}",
            project_root.display()
        ));
    }
    let raw_router = fs::read_to_string(router_path)
        .map_err(|e| format!("读取路由文件失败 ({}): {e}", router_path.display()))?;
    let mut doc: Value = serde_json::from_str(&raw_router)
        .map_err(|e| format!("解析 router.json 失败: {e}"))?;

    let bridge_root = project_root.join(WEBCODEX_BRIDGE_DIR);
    fs::create_dir_all(&bridge_root)
        .map_err(|e| format!("创建 .atp-bridge 目录失败: {e}"))?;
    ensure_bridge_gitignore(&bridge_root)?;

    let safe_turn = sanitize_segment(turn_id, "ctx");
    let folder = if safe_turn.starts_with("turn-") {
        safe_turn
    } else {
        format!("turn-{safe_turn}")
    };
    let dst_turn_dir = bridge_root.join(&folder);
    fs::create_dir_all(&dst_turn_dir)
        .map_err(|e| format!("创建镜像轮次目录失败: {e}"))?;

    let rel_prefix = format!("{WEBCODEX_BRIDGE_DIR}/{folder}");
    let mut image_rel_paths = Vec::new();
    let mut file_rel_paths = Vec::new();
    let mut seen_imgs = BTreeSet::new();
    let mut pick_count = 0usize;

    if let Some(picks) = doc.get_mut("picks").and_then(Value::as_array_mut) {
        pick_count = picks.len();
        for (idx, pick) in picks.iter_mut().enumerate() {
            let pid = pick
                .get("id")
                .and_then(Value::as_u64)
                .map(|n| n as usize)
                .unwrap_or(idx + 1);
            let dst_pick_dir = dst_turn_dir.join(pid.to_string());
            let _ = fs::create_dir_all(&dst_pick_dir);

            let Some(nodes) = pick.get_mut("nodes").and_then(Value::as_object_mut) else {
                continue;
            };

            // 1. Leaf JSON files (`semantic`, `cua`, `env`)
            for leaf_key in ["semantic", "cua", "env"] {
                if let Some(leaf) = nodes.get_mut(leaf_key).and_then(Value::as_object_mut) {
                    if let Some(src_str) = leaf.get("p").and_then(Value::as_str).map(|s| s.to_string()) {
                        let src_path = Path::new(&src_str);
                        if src_path.is_file() {
                            let fname = src_path
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or("leaf.json");
                            let dst_path = dst_pick_dir.join(fname);
                            if fs::copy(src_path, &dst_path).is_ok() {
                                let rel = format!("{rel_prefix}/{pid}/{fname}");
                                leaf.insert("p".to_string(), Value::String(rel));
                            }
                        }
                    }
                }
            }

            // 2. Visual screenshots (`annotated`, `clean`)
            if let Some(vis) = nodes.get_mut("visual").and_then(Value::as_object_mut) {
                for vis_key in ["annotated", "clean"] {
                    if let Some(src_str) = vis.get(vis_key).and_then(Value::as_str).map(|s| s.to_string()) {
                        let src_path = Path::new(&src_str);
                        if src_path.is_file() {
                            let ext = src_path
                                .extension()
                                .and_then(|s| s.to_str())
                                .map(|s| s.to_ascii_lowercase())
                                .filter(|s| !s.is_empty())
                                .unwrap_or_else(|| "png".to_string());
                            let fname = format!("{vis_key}.{ext}");
                            let dst_path = dst_pick_dir.join(&fname);
                            if fs::copy(src_path, &dst_path).is_ok() {
                                let rel = format!("{rel_prefix}/{pid}/{fname}");
                                vis.insert(vis_key.to_string(), Value::String(rel.clone()));
                                if seen_imgs.insert(rel.clone()) {
                                    image_rel_paths.push(rel);
                                }
                            }
                        }
                    }
                }
            }

            // 3. Referenced source file (`nodes.file.p`)
            if let Some(fnode) = nodes.get_mut("file").and_then(Value::as_object_mut) {
                if let Some(src_str) = fnode.get("p").and_then(Value::as_str).map(|s| s.to_string()) {
                    let src_path = Path::new(&src_str);
                    if let Some(inside_rel) = relative_if_inside(project_root, src_path) {
                        fnode.insert("p".to_string(), Value::String(inside_rel.clone()));
                        file_rel_paths.push(inside_rel);
                    } else if src_path.is_file() {
                        let meta_len = fs::metadata(src_path).map(|m| m.len()).unwrap_or(u64::MAX);
                        if meta_len <= MAX_MIRRORED_EXTERNAL_FILE_BYTES {
                            let orig_name = src_path
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or("attachment");
                            let safe_name = sanitize_segment(orig_name, "attachment");
                            let fname = format!("attached-{safe_name}");
                            let dst_path = dst_pick_dir.join(&fname);
                            if fs::copy(src_path, &dst_path).is_ok() {
                                let rel = format!("{rel_prefix}/{pid}/{fname}");
                                fnode.insert("p".to_string(), Value::String(rel.clone()));
                                file_rel_paths.push(rel);
                            }
                        }
                    }
                }
            }
        }
    }

    if let Some(obj) = doc.as_object_mut() {
        obj.insert("project".to_string(), Value::String(project_ref.to_string()));
        obj.insert(
            "mcp_hint".to_string(),
            Value::String(
                "Paths are relative to project root. Use webcodex.read_files for leaf files and webcodex.read_media for visual paths."
                    .to_string(),
            ),
        );
    }

    let dst_router_path = dst_turn_dir.join("router.json");
    let serialized = serde_json::to_string(&doc)
        .map_err(|e| format!("序列化镜像 router.json 失败: {e}"))?;
    fs::write(&dst_router_path, serialized.as_bytes())
        .map_err(|e| format!("写入镜像 router.json 失败: {e}"))?;

    prune_old_bridge_turns(&bridge_root, keep_turns.max(4));

    Ok(WebCodexMirrorResult {
        project_ref: project_ref.to_string(),
        project_name: project_name.to_string(),
        router_rel_path: format!("{rel_prefix}/router.json"),
        image_rel_paths,
        file_rel_paths,
        pick_count,
    })
}

pub fn format_webcodex_prompt(
    user_prompt: &str,
    project_ref: &str,
    project_name: &str,
    mirror: Option<&WebCodexMirrorResult>,
) -> String {
    let body = user_prompt.trim();
    let Some(m) = mirror else {
        if body.is_empty() {
            return String::new();
        }
        return format!("{body}\n\n[📎 webcodex] project=`{project_ref}` ({project_name})");
    };

    // Match ATP's compact single-line `atp.ctx/1` router convention used across Antigravity/Codex/DSH:
    // keep the user chat bubble clean and let WebCodex-MCP read `router.json` -> leaves / `read_media` on demand.
    let router_line = format!(
        "[📎 atp-context] project=`{}` path=`{}` (atp.ctx/1)",
        m.project_ref, m.router_rel_path
    );
    if body.is_empty() {
        router_line
    } else {
        format!("{body}\n\n{router_line}")
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionBridgeHealth {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub extension_connected: bool,
    #[serde(default)]
    pub tabs: Vec<WebExtensionTab>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct NativeInjectImagePayload {
    file_name: String,
    mime_type: String,
    data_base64: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct NativeInjectAck {
    #[serde(default)]
    ok: bool,
    #[serde(default)]
    tab_title: Option<String>,
    #[serde(default)]
    site: Option<String>,
    #[serde(default)]
    inserted: bool,
    #[serde(default)]
    attached_count: usize,
    #[serde(default)]
    submitted: bool,
    #[serde(default)]
    error: Option<String>,
}

fn extension_bridge_base_url() -> String {
    if let Ok(port_str) = std::env::var("ATP_BRIDGE_PORT") {
        if let Ok(port) = port_str.trim().parse::<u16>() {
            return format!("http://127.0.0.1:{port}");
        }
    }
    format!("http://127.0.0.1:{WEBCODEX_ATP_BRIDGE_PORT}")
}

/// Queries the local `webcodex-media-facade` ATP bridge (`127.0.0.1:17755/atp/health`)
/// for live MCP SuperAssistant G extension connectivity and open AI tabs.
pub fn fetch_extension_health() -> Option<ExtensionBridgeHealth> {
    let url = format!("{}/atp/health", extension_bridge_base_url());
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_millis(350))
        .build();
    let resp = agent.get(&url).call().ok()?;
    let body = resp.into_string().ok()?;
    serde_json::from_str::<ExtensionBridgeHealth>(&body).ok()
}

pub fn list_extension_ai_tabs() -> Vec<WebExtensionTab> {
    fetch_extension_health()
        .map(|h| h.tabs)
        .unwrap_or_default()
}

pub fn parse_tab_id_from_session(session_id: Option<&str>) -> Option<i64> {
    let raw = session_id?.trim();
    raw.strip_prefix("tab:")?.parse::<i64>().ok()
}

/// Selects at most one primary screenshot per pick directory (`annotated.*` preferred over
/// `clean.*`) so Gemini / AI Studio doesn't receive duplicate attachments for the same pick.
fn select_primary_pick_images(image_rel_paths: &[String]) -> Vec<String> {
    let mut by_pick_dir: std::collections::BTreeMap<String, String> =
        std::collections::BTreeMap::new();
    for rel in image_rel_paths {
        let norm = rel.replace('\\', "/");
        let (dir_key, fname) = match norm.rsplit_once('/') {
            Some((d, f)) => (d.to_string(), f.to_ascii_lowercase()),
            None => (String::new(), norm.to_ascii_lowercase()),
        };
        let is_annotated = fname.starts_with("annotated.");
        match by_pick_dir.get(&dir_key) {
            None => {
                by_pick_dir.insert(dir_key, norm);
            }
            Some(existing) => {
                let existing_is_annotated = existing
                    .rsplit('/')
                    .next()
                    .map(|f| f.to_ascii_lowercase().starts_with("annotated."))
                    .unwrap_or(false);
                if is_annotated && !existing_is_annotated {
                    by_pick_dir.insert(dir_key, norm);
                }
            }
        }
    }
    by_pick_dir
        .into_values()
        .take(MAX_NATIVE_IMAGE_ATTACH_COUNT)
        .collect()
}

fn collect_native_image_attachments(
    project_root: &Path,
    image_rel_paths: &[String],
) -> Vec<NativeInjectImagePayload> {
    use base64::Engine;

    let selected = select_primary_pick_images(image_rel_paths);
    let mut out = Vec::new();
    for (idx, rel) in selected.into_iter().enumerate() {
        let full = project_root.join(&rel);
        let Ok(meta) = fs::metadata(&full) else {
            continue;
        };
        if meta.len() == 0 || meta.len() > MAX_NATIVE_IMAGE_ATTACH_BYTES {
            continue;
        }
        let Ok(bytes) = fs::read(&full) else {
            continue;
        };
        let ext = full
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_else(|| "png".to_string());
        let mime_type = match ext.as_str() {
            "jpg" | "jpeg" => "image/jpeg",
            "webp" => "image/webp",
            "gif" => "image/gif",
            _ => "image/png",
        }
        .to_string();
        let file_name = format!("atp_pick_{}.{ext}", idx + 1);
        let data_base64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
        out.push(NativeInjectImagePayload {
            file_name,
            mime_type,
            data_base64,
        });
    }
    out
}

/// Resolves the effective WebCodex delivery mode from the tray/settings `webcodex_auto_submit`
/// toggle while keeping explicit `clipboard_only` intact.
pub fn resolve_effective_delivery_mode(requested_mode: &str, auto_submit_cfg: bool) -> &'static str {
    if requested_mode.eq_ignore_ascii_case("clipboard_only") {
        "clipboard_only"
    } else if auto_submit_cfg {
        "paste_and_enter"
    } else {
        "paste_only"
    }
}

/// Delivers formatted WebCodex prompt (and native screenshot attachments) directly through
/// `MCP SuperAssistant G`'s own chat-input adapter channel (`127.0.0.1:17755/atp/inject`).
///
/// Zero window activation, zero fake mouse clicks, zero `SendInput`, zero clipboard clobber.
/// Falls back cleanly to clipboard copy with an actionable status message if the extension
/// channel is offline.
pub fn deliver_via_extension_bridge(
    session_id: Option<&str>,
    fallback_title: Option<&str>,
    text: &str,
    mode: &str, // "paste_only" | "paste_and_enter" | "clipboard_only"
    project_root: &Path,
    image_rel_paths: &[String],
) -> Result<String, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("发送内容为空".to_string());
    }
    if mode == "clipboard_only" {
        universal::write_clipboard_unicode_text(trimmed)?;
        return Ok("已复制 Prompt 到剪贴板".to_string());
    }

    let tab_id = parse_tab_id_from_session(session_id);
    let target_title = if tab_id.is_none() {
        fallback_title
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
    } else {
        None
    };
    let images: Vec<NativeInjectImagePayload> = if image_rel_paths.is_empty() {
        Vec::new()
    } else {
        collect_native_image_attachments(project_root, image_rel_paths)
    };
    let auto_submit = mode == "paste_and_enter";

    let body = serde_json::json!({
        "tabId": tab_id,
        "targetTitle": target_title,
        "text": trimmed,
        "autoSubmit": auto_submit,
        "images": images,
    });
    let url = format!("{}/atp/inject", extension_bridge_base_url());
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(15))
        .build();

    let call_res = agent
        .post(&url)
        .set("Content-Type", "application/json")
        .send_string(&body.to_string());

    let (status_code, resp_text) = match call_res {
        Ok(r) => (r.status(), r.into_string().unwrap_or_default()),
        Err(ureq::Error::Status(code, r)) => (code, r.into_string().unwrap_or_default()),
        Err(err) => {
            log::warn!("[WEBCODEX] Extension bridge unreachable ({err}); copying to clipboard");
            let _ = universal::write_clipboard_unicode_text(trimmed);
            return Ok(
                "WebCodex 扩展通道未启动（请点击面板右下角「一键重启修复」），Prompt 已复制到剪贴板"
                    .to_string(),
            );
        }
    };

    let ack = serde_json::from_str::<NativeInjectAck>(&resp_text).ok();
    if status_code == 200 {
        if let Some(ref a) = ack {
            if a.ok && a.inserted {
                let site = a
                    .site
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("网页 AI");
                let tab_lbl = a
                    .tab_title
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(|t| {
                        let short: String = t.chars().take(24).collect();
                        if t.chars().count() > 24 {
                            format!("「{short}…」")
                        } else {
                            format!("「{short}」")
                        }
                    })
                    .unwrap_or_default();
                let att_note = if a.attached_count > 0 {
                    format!("，已附带 {} 张原图", a.attached_count)
                } else {
                    String::new()
                };
                if a.submitted {
                    return Ok(format!(
                        "已通过 MCP 扩展直发至 {site}{tab_lbl}{att_note}"
                    ));
                }
                return Ok(format!(
                    "已通过 MCP 扩展注入至 {site}{tab_lbl}输入栏{att_note}"
                ));
            }
        }
    }

    let reason = ack
        .as_ref()
        .and_then(|a| a.error.as_deref())
        .unwrap_or("unknown");
    log::warn!(
        "[WEBCODEX] Extension bridge inject failed status={status_code} reason={reason}"
    );
    let _ = universal::write_clipboard_unicode_text(trimmed);
    let friendly = match reason {
        "extension_not_connected" => {
            "MCP SuperAssistant G 扩展尚未连上通道（请到 edge://extensions 刷新一次扩展），Prompt 已复制到剪贴板"
        }
        "no_ai_tabs_open" => {
            "当前浏览器未打开 Gemini / AI Studio 等支持的网页标签，Prompt 已复制到剪贴板"
        }
        "no_active_adapter" => {
            "目标标签页的 MCP 扩展尚未就绪（请刷新该网页标签），Prompt 已复制到剪贴板"
        }
        "extension_ack_timeout" => {
            "MCP 扩展注入超时（请确认标签页未休眠），Prompt 已复制到剪贴板"
        }
        _ => "MCP 扩展通道暂未完成注入，Prompt 已复制到剪贴板（可直接 Ctrl+V）",
    };
    Ok(friendly.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::UNIX_EPOCH;

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("atp-webcodex-{tag}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn webcodex_delivery_mode_obeys_auto_submit_toggle_and_preserves_clipboard_only() {
        assert_eq!(
            resolve_effective_delivery_mode("paste_only", false),
            "paste_only"
        );
        assert_eq!(
            resolve_effective_delivery_mode("paste_only", true),
            "paste_and_enter"
        );
        assert_eq!(
            resolve_effective_delivery_mode("paste_and_enter", false),
            "paste_only"
        );
        assert_eq!(
            resolve_effective_delivery_mode("clipboard_only", true),
            "clipboard_only"
        );
    }

    #[test]
    fn parses_webcodex_project_registry_toml_and_strips_extended_prefix() {
        let dir = temp_dir("reg");
        fs::write(
            dir.join("demo-workspace-54299f29.toml"),
            r#"
id = "demo-workspace-54299f29"
name = "Demo-Workspace"
path = "\\\\?\\D:\\Work\\Demo-Workspace"
allow_patch = true
"#,
        )
        .unwrap();
        fs::write(
            dir.join("gemini-a716bfb1.toml"),
            "id = \"gemini-a716bfb1\"\nname = \"Gemini\"\npath = \"\\\\\\\\?\\\\D:\\\\Work\\\\Gemini\"\n",
        )
        .unwrap();

        let projects = list_projects_in_dir(&dir);
        assert_eq!(projects.len(), 2);
        assert_eq!(projects[0].ref_id, "~p1");
        assert_eq!(projects[0].name, "Demo-Workspace");
        assert_eq!(projects[0].path, r"D:\Work\Demo-Workspace");
        assert_eq!(projects[1].ref_id, "~p2");
        assert_eq!(projects[1].name, "Gemini");
        assert_eq!(projects[1].path, r"D:\Work\Gemini");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn mirrors_router_leaves_images_and_files_with_relative_paths_and_gitignore() {
        let root = temp_dir("mirror");
        let project_root = root.join("proj");
        let cap_dir = root.join("captures").join("turn-demo");
        let ext_dir = root.join("external");
        fs::create_dir_all(project_root.join("src")).unwrap();
        fs::create_dir_all(cap_dir.join("1")).unwrap();
        fs::create_dir_all(&ext_dir).unwrap();

        let inside_file = project_root.join("src").join("app.ts");
        fs::write(&inside_file, b"export const ok = true;\n").unwrap();
        let outside_file = ext_dir.join("notes.txt");
        fs::write(&outside_file, b"hello outside").unwrap();
        let ann_img = cap_dir.join("annotated.png");
        fs::write(&ann_img, b"PNGDATA").unwrap();
        let leaf_sem = cap_dir.join("1").join("semantic.json");
        fs::write(&leaf_sem, br#"{"label":"Button"}"#).unwrap();

        let router_path = cap_dir.join("router.json");
        let router_doc = serde_json::json!({
            "v": "atp.ctx/1",
            "picks": [
                {
                    "id": 1,
                    "nodes": {
                        "visual": { "annotated": ann_img.to_string_lossy() },
                        "semantic": { "p": leaf_sem.to_string_lossy() },
                        "file": { "p": inside_file.to_string_lossy() }
                    }
                },
                {
                    "id": 2,
                    "nodes": {
                        "file": { "p": outside_file.to_string_lossy() }
                    }
                }
            ]
        });
        fs::write(&router_path, serde_json::to_vec(&router_doc).unwrap()).unwrap();

        let mirrored = mirror_router_to_project(
            &router_path,
            &project_root,
            "~p1",
            "Demo-Workspace",
            "turn-demo",
            6,
        )
        .unwrap();

        assert_eq!(mirrored.pick_count, 2);
        assert_eq!(mirrored.router_rel_path, ".atp-bridge/turn-demo/router.json");
        assert_eq!(
            mirrored.image_rel_paths,
            vec![".atp-bridge/turn-demo/1/annotated.png"]
        );
        assert_eq!(
            mirrored.file_rel_paths,
            vec!["src/app.ts", ".atp-bridge/turn-demo/2/attached-notes.txt"]
        );
        assert_eq!(
            fs::read_to_string(project_root.join(".atp-bridge").join(".gitignore")).unwrap(),
            "*\n"
        );

        let rewritten: Value = serde_json::from_str(
            &fs::read_to_string(project_root.join(&mirrored.router_rel_path)).unwrap(),
        )
        .unwrap();
        assert_eq!(
            rewritten["picks"][0]["nodes"]["visual"]["annotated"],
            ".atp-bridge/turn-demo/1/annotated.png"
        );
        assert_eq!(
            rewritten["picks"][0]["nodes"]["semantic"]["p"],
            ".atp-bridge/turn-demo/1/semantic.json"
        );
        assert_eq!(rewritten["picks"][0]["nodes"]["file"]["p"], "src/app.ts");
        assert_eq!(
            rewritten["picks"][1]["nodes"]["file"]["p"],
            ".atp-bridge/turn-demo/2/attached-notes.txt"
        );

        let prompt = format_webcodex_prompt("帮我看下布局", "~p1", "Demo-Workspace", Some(&mirrored));
        assert_eq!(
            prompt,
            "帮我看下布局\n\n[📎 atp-context] project=`~p1` path=`.atp-bridge/turn-demo/router.json` (atp.ctx/1)"
        );
        assert_eq!(rewritten["project"], "~p1");
        assert!(rewritten["mcp_hint"].as_str().unwrap_or("").contains("webcodex.read_media"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn prunes_stale_bridge_turns_beyond_limit() {
        let root = temp_dir("prune");
        for i in 0..8 {
            let d = root.join(format!("turn-{i:02}"));
            fs::create_dir_all(&d).unwrap();
            fs::write(d.join("router.json"), b"{}").unwrap();
            std::thread::sleep(Duration::from_millis(8));
        }
        prune_old_bridge_turns(&root, 4);
        let remaining: Vec<_> = fs::read_dir(&root)
            .unwrap()
            .flatten()
            .filter(|e| e.path().is_dir())
            .collect();
        assert_eq!(remaining.len(), 4);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn parses_tab_id_and_selects_primary_annotated_image_per_pick() {
        assert_eq!(parse_tab_id_from_session(Some("tab:4210")), Some(4210));
        assert_eq!(parse_tab_id_from_session(Some("webcodex-auto")), None);
        assert_eq!(parse_tab_id_from_session(Some("hwnd:67838")), None);
        assert_eq!(parse_tab_id_from_session(None), None);

        let selected = select_primary_pick_images(&[
            ".atp-bridge/turn-1/1/clean.png".to_string(),
            ".atp-bridge/turn-1/1/annotated.png".to_string(),
            ".atp-bridge/turn-1/2/clean.webp".to_string(),
        ]);
        assert_eq!(
            selected,
            vec![
                ".atp-bridge/turn-1/1/annotated.png".to_string(),
                ".atp-bridge/turn-1/2/clean.webp".to_string(),
            ]
        );
    }

    #[test]
    fn collects_base64_image_attachments_within_count_limit() {
        let root = temp_dir("img-att");
        fs::create_dir_all(root.join(".atp-bridge/turn-1/1")).unwrap();
        fs::write(root.join(".atp-bridge/turn-1/1/annotated.png"), b"\x89PNGdemo").unwrap();
        fs::write(root.join(".atp-bridge/turn-1/1/clean.png"), b"\x89PNGclean").unwrap();

        let items = collect_native_image_attachments(
            &root,
            &[
                ".atp-bridge/turn-1/1/clean.png".to_string(),
                ".atp-bridge/turn-1/1/annotated.png".to_string(),
            ],
        );
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].file_name, "atp_pick_1.png");
        assert_eq!(items[0].mime_type, "image/png");
        assert!(!items[0].data_base64.is_empty());
        let _ = fs::remove_dir_all(&root);
    }
}
