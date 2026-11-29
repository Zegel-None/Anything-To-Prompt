use crate::config::{AppConfig, CustomNativeHostProfile};
use crate::dsh::{discover_or_start_dsh, DiscoveryOutcome};
use crate::harness::{
    collect_pids_for_exe, find_msix_app_launch_uri, launch_uri_or_exe_foreground,
    query_exe_path_for_pid, resolve_antigravity_desktop_exe, resolve_claude_desktop_exe,
};
use crate::win32_util::{to_wide, window_title_text};
use crate::window::hwnd_of;
use crate::AppShared;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use tauri::{AppHandle, Manager, Url, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use windows::core::{BOOL, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible,
    SW_SHOW,
};

pub const DSH_NATIVE_WINDOW_LABEL: &str = "dsh-native";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeHostDescriptor {
    pub id: String,
    pub label: String,
    pub short_label: String,
    pub accent: String,
    pub is_custom: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostCandidateWindow {
    pub hwnd_raw: isize,
    pub pid: u32,
    pub title: String,
    pub width: i32,
    pub height: i32,
    pub iconic: bool,
}

pub fn builtin_host_descriptors() -> Vec<NativeHostDescriptor> {
    vec![
        NativeHostDescriptor {
            id: "dsh".to_string(),
            label: "DeepSeek Harness".to_string(),
            short_label: "DSH".to_string(),
            accent: "#60a5fa".to_string(),
            is_custom: false,
        },
        NativeHostDescriptor {
            id: "codex".to_string(),
            label: "Codex".to_string(),
            short_label: "Codex".to_string(),
            accent: "#e5e7eb".to_string(),
            is_custom: false,
        },
        NativeHostDescriptor {
            id: "claude_code".to_string(),
            label: "Claude".to_string(),
            short_label: "Claude".to_string(),
            accent: "#d97757".to_string(),
            is_custom: false,
        },
        NativeHostDescriptor {
            id: "antigravity".to_string(),
            label: "Antigravity".to_string(),
            short_label: "AG".to_string(),
            accent: "#8ab4f8".to_string(),
            is_custom: false,
        },
    ]
}

pub fn all_host_descriptors(custom: &[CustomNativeHostProfile]) -> Vec<NativeHostDescriptor> {
    let mut out = builtin_host_descriptors();
    for c in custom {
        let id = normalize_host_id(&c.id);
        if id.is_empty() || out.iter().any(|x| x.id == id) {
            continue;
        }
        let short_label: String = c.label.trim().chars().take(10).collect();
        out.push(NativeHostDescriptor {
            id,
            label: c.label.trim().to_string(),
            short_label: if short_label.is_empty() {
                c.exe_name.trim().to_string()
            } else {
                short_label
            },
            accent: if c.accent.trim().starts_with('#') {
                c.accent.trim().to_string()
            } else {
                "#38bdf8".to_string()
            },
            is_custom: true,
        });
    }
    out
}

pub fn normalize_host_id(raw: &str) -> String {
    let low = raw.trim().to_ascii_lowercase();
    match low.as_str() {
        "" | "dsh" | "deepseek" | "deepseek_harness" => "dsh".to_string(),
        "codex" | "openai_codex" => "codex".to_string(),
        "claude" | "claude_code" | "claude-code" => "claude_code".to_string(),
        "antigravity" | "agy" | "hunter" => "antigravity".to_string(),
        other => other
            .chars()
            .map(|ch| {
                if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
                    ch
                } else {
                    '_'
                }
            })
            .collect(),
    }
}

pub fn host_display_label(host_id: &str, custom: &[CustomNativeHostProfile]) -> String {
    let norm = normalize_host_id(host_id);
    all_host_descriptors(custom)
        .into_iter()
        .find(|d| d.id == norm)
        .map(|d| d.label)
        .unwrap_or(norm)
}

fn enumerate_windows_for_pids(
    pids: &HashSet<u32>,
    title_contains_lower: Option<&str>,
    strict_codex_fallback_title: bool,
) -> Vec<HostCandidateWindow> {
    if pids.is_empty() {
        return Vec::new();
    }
    struct EnumCtx<'a> {
        pids: &'a HashSet<u32>,
        title_filter: Option<String>,
        strict_codex_fallback: bool,
        found: Vec<HostCandidateWindow>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut EnumCtx<'_>);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if !ctx.pids.contains(&pid) {
            return BOOL(1);
        }
        let iconic = IsIconic(hwnd).as_bool();
        let visible = IsWindowVisible(hwnd).as_bool();
        if !visible && !iconic {
            return BOOL(1);
        }
        let title = window_title_text(hwnd).trim().to_string();
        if ctx.strict_codex_fallback {
            let tl = title.to_ascii_lowercase();
            if tl != "codex" && !tl.starts_with("codex ") && !tl.contains("codex") {
                return BOOL(1);
            }
        }
        if let Some(ref needle) = ctx.title_filter {
            if !needle.is_empty() && !title.to_ascii_lowercase().contains(needle) {
                return BOOL(1);
            }
        }
        let mut rc = RECT::default();
        let _ = GetWindowRect(hwnd, &mut rc);
        let w = (rc.right - rc.left).max(0);
        let h = (rc.bottom - rc.top).max(0);
        if !iconic && (w < 260 || h < 200) {
            return BOOL(1);
        }
        ctx.found.push(HostCandidateWindow {
            hwnd_raw: hwnd.0 as isize,
            pid,
            title,
            width: w,
            height: h,
            iconic,
        });
        BOOL(1)
    }

    let mut ctx = EnumCtx {
        pids,
        title_filter: title_contains_lower.map(|s| s.trim().to_ascii_lowercase()),
        strict_codex_fallback: strict_codex_fallback_title,
        found: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(
            Some(enum_proc),
            LPARAM(&mut ctx as *mut EnumCtx<'_> as isize),
        );
    }
    ctx.found.sort_by_key(|c| c.hwnd_raw);
    ctx.found
}

/// Pure window selector:
/// 1. If `preferred_hwnd` is still among candidates, keep it (stable binding).
/// 2. If >= 2 windows exist for Codex / Antigravity, prefer the secondary (smaller non-maximized)
///    window so the user's primary full IDE/main window stays undisturbed.
/// 3. Otherwise pick the largest visible (or first iconic) candidate.
pub fn select_preferred_window(
    host_id: &str,
    candidates: &[HostCandidateWindow],
    preferred_hwnd: Option<isize>,
) -> Option<HostCandidateWindow> {
    if candidates.is_empty() {
        return None;
    }
    if let Some(pref) = preferred_hwnd {
        if let Some(found) = candidates.iter().find(|c| c.hwnd_raw == pref) {
            return Some(found.clone());
        }
    }
    if candidates.len() >= 2 && matches!(host_id, "codex" | "antigravity") {
        // Prefer secondary (smaller area) non-iconic window when user opened a 2nd window
        if let Some(secondary) = candidates
            .iter()
            .filter(|c| !c.iconic && c.width > 0 && c.height > 0)
            .min_by_key(|c| (c.width as i64) * (c.height as i64))
        {
            return Some(secondary.clone());
        }
    }
    candidates
        .iter()
        .max_by_key(|c| {
            if c.iconic {
                100_000i64
            } else {
                (c.width as i64) * (c.height as i64)
            }
        })
        .cloned()
}

pub fn enumerate_windows_for_host(
    app: &AppHandle,
    host_id: &str,
    custom_hosts: &[CustomNativeHostProfile],
) -> Vec<HostCandidateWindow> {
    let norm = normalize_host_id(host_id);
    match norm.as_str() {
        "dsh" => {
            if let Some(win) = app.get_webview_window(DSH_NATIVE_WINDOW_LABEL) {
                if let Some(hwnd) = hwnd_of(&win) {
                    if unsafe { IsWindow(Some(hwnd)).as_bool() } {
                        let mut rc = RECT::default();
                        unsafe {
                            let _ = GetWindowRect(hwnd, &mut rc);
                        }
                        return vec![HostCandidateWindow {
                            hwnd_raw: hwnd.0 as isize,
                            pid: std::process::id(),
                            title: "DeepSeek Harness".to_string(),
                            width: (rc.right - rc.left).max(0),
                            height: (rc.bottom - rc.top).max(0),
                            iconic: unsafe { IsIconic(hwnd).as_bool() },
                        }];
                    }
                }
            }
            Vec::new()
        }
        "codex" => {
            let mut codex_pids = collect_pids_for_exe("codex.exe");
            let mut fallback_chatgpt_pids = HashSet::new();
            for pid in collect_pids_for_exe("chatgpt.exe") {
                match query_exe_path_for_pid(pid) {
                    Some(path) if path.to_ascii_lowercase().contains("openai.codex") => {
                        codex_pids.insert(pid);
                    }
                    None => {
                        fallback_chatgpt_pids.insert(pid);
                    }
                    _ => {}
                }
            }
            let direct = enumerate_windows_for_pids(&codex_pids, None, false);
            if !direct.is_empty() {
                direct
            } else {
                enumerate_windows_for_pids(&fallback_chatgpt_pids, None, true)
            }
        }
        "claude_code" => {
            let pids = collect_pids_for_exe("claude.exe");
            enumerate_windows_for_pids(&pids, None, false)
        }
        "antigravity" => {
            let pids = collect_pids_for_exe("antigravity.exe");
            enumerate_windows_for_pids(&pids, None, false)
        }
        other => {
            let Some(profile) = custom_hosts
                .iter()
                .find(|p| normalize_host_id(&p.id) == other)
            else {
                return Vec::new();
            };
            let mut exe = profile.exe_name.trim().to_ascii_lowercase();
            if exe.is_empty() {
                return Vec::new();
            }
            if !exe.ends_with(".exe") {
                exe.push_str(".exe");
            }
            let pids = collect_pids_for_exe(&exe);
            let title_filter = if profile.title_contains.trim().is_empty() {
                None
            } else {
                Some(profile.title_contains.as_str())
            };
            enumerate_windows_for_pids(&pids, title_filter, false)
        }
    }
}

/// Creates (or retrieves) the clean, unmodified native Tauri window (`dsh-native`) that hosts
/// official DeepSeek Harness WebUI without any `?dsh_bar_clone=1` DOM hijacking.
pub fn ensure_dsh_native_window(app: &AppHandle) -> Result<HWND, String> {
    let launch_url_opt = resolve_dsh_native_url(app);

    if let Some(existing) = app.get_webview_window(DSH_NATIVE_WINDOW_LABEL) {
        if let Some(url_str) = launch_url_opt {
            let cur_url = existing.url().ok().map(|u| u.to_string()).unwrap_or_default();
            if cur_url.contains("tauri.localhost") || cur_url.is_empty() {
                if let Ok(parsed) = Url::parse(&url_str) {
                    let _ = existing.navigate(parsed);
                }
            }
        }
        return hwnd_of(&existing).ok_or_else(|| "无法获取 DSH 原生窗口句柄".to_string());
    }

    let initial_url = if let Some(url_str) = launch_url_opt {
        Url::parse(&url_str)
            .map(WebviewUrl::External)
            .unwrap_or_else(|_| WebviewUrl::App("index.html".into()))
    } else {
        WebviewUrl::App("index.html".into())
    };

    let tier = if crate::elevation::is_elevated() {
        "admin"
    } else {
        "user"
    };
    let data_dir = AppConfig::local_data_dir()
        .join("webview")
        .join(format!("dsh-native-{tier}"));
    let _ = std::fs::create_dir_all(&data_dir);

    let win = WebviewWindowBuilder::new(app, DSH_NATIVE_WINDOW_LABEL, initial_url)
        .title("DeepSeek Harness")
        .inner_size(1080.0, 760.0)
        .min_inner_size(480.0, 480.0)
        .decorations(true)
        .resizable(true)
        .visible(false)
        .focused(false)
        .data_directory(data_dir)
        .build()
        .map_err(|e| format!("创建 DSH 原生窗口失败: {e}"))?;

    // Intercept user clicking the window close 'X' so we hide cleanly instead of destroying WebView2
    let win_for_close = win.clone();
    let app_for_close = app.clone();
    win.on_window_event(move |ev| {
        if let WindowEvent::CloseRequested { api, .. } = ev {
            api.prevent_close();
            let _ = win_for_close.hide();
            crate::orchestrator::on_hosted_window_closed_or_hidden(&app_for_close, "dsh");
        }
    });

    hwnd_of(&win).ok_or_else(|| "DSH 原生窗口未返回有效 HWND".to_string())
}

pub fn resolve_dsh_native_url(app: &AppHandle) -> Option<String> {
    let shared = app.try_state::<AppShared>()?;
    if let Ok(st) = shared.dsh_conn.lock() {
        if let Some(ref url) = st.launch_url {
            if !url.trim().is_empty() {
                return Some(url.clone());
            }
        }
        if let Some(port) = st.active_port {
            return Some(format!("http://127.0.0.1:{port}/"));
        }
    }
    let cfg = shared.config.lock().map(|c| c.clone()).unwrap_or_default();
    match discover_or_start_dsh(&cfg, &shared.broker, false) {
        DiscoveryOutcome::Connected { port, launch_url } => {
            if let Ok(mut st) = shared.dsh_conn.lock() {
                st.active_port = Some(port);
                st.active_origin = Some(format!("http://127.0.0.1:{port}"));
                st.launch_url = Some(launch_url.clone());
                st.status_label = format!("DSH 已连接 (端口 {port})");
            }
            Some(launch_url)
        }
        DiscoveryOutcome::MissingPlugin { port } => Some(format!("http://127.0.0.1:{port}/")),
        DiscoveryOutcome::Unavailable { .. } => None,
    }
}

pub fn sync_dsh_native_window_url(app: &AppHandle, launch_url: &str) {
    if let Some(win) = app.get_webview_window(DSH_NATIVE_WINDOW_LABEL) {
        let cur = win.url().ok().map(|u| u.to_string()).unwrap_or_default();
        if cur.contains("tauri.localhost") || cur.is_empty() {
            if let Ok(parsed) = Url::parse(launch_url) {
                let _ = win.navigate(parsed);
            }
        }
    }
}

/// Launches an external native host app if no window is currently running.
pub fn launch_external_host(
    app: &AppHandle,
    host_id: &str,
    custom_hosts: &[CustomNativeHostProfile],
) -> Result<bool, String> {
    let norm = normalize_host_id(host_id);
    match norm.as_str() {
        "dsh" => {
            // Trigger DSH server auto-start in background if not yet running, and ensure window exists
            let _ = ensure_dsh_native_window(app)?;
            if let Some(shared) = app.try_state::<AppShared>() {
                let connected = shared
                    .dsh_conn
                    .lock()
                    .map(|c| c.active_port.is_some())
                    .unwrap_or(false);
                if !connected {
                    crate::trigger_dsh_reconnect(app.clone());
                }
            }
            Ok(true)
        }
        "codex" => {
            if let Some(apps_uri) = find_msix_app_launch_uri("openai.codex_") {
                let verb_w = to_wide("open");
                let exp_w = to_wide("explorer.exe");
                let arg_w = to_wide(&apps_uri);
                unsafe {
                    let _ = ShellExecuteW(
                        None,
                        PCWSTR(verb_w.as_ptr()),
                        PCWSTR(exp_w.as_ptr()),
                        PCWSTR(arg_w.as_ptr()),
                        PCWSTR::null(),
                        SW_SHOW,
                    );
                }
                return Ok(true);
            }
            Err("未检测到已安装的 Codex Desktop (OpenAI.Codex MSIX)".to_string())
        }
        "claude_code" => {
            if let Some(exe) = resolve_claude_desktop_exe() {
                launch_uri_or_exe_foreground(&exe.to_string_lossy());
                return Ok(true);
            }
            if let Some(apps_uri) = find_msix_app_launch_uri("claude_") {
                let verb_w = to_wide("open");
                let exp_w = to_wide("explorer.exe");
                let arg_w = to_wide(&apps_uri);
                unsafe {
                    let _ = ShellExecuteW(
                        None,
                        PCWSTR(verb_w.as_ptr()),
                        PCWSTR(exp_w.as_ptr()),
                        PCWSTR(arg_w.as_ptr()),
                        PCWSTR::null(),
                        SW_SHOW,
                    );
                }
                return Ok(true);
            }
            Err("未检测到已安装的 Claude Desktop".to_string())
        }
        "antigravity" => {
            if let Some(exe) = resolve_antigravity_desktop_exe() {
                launch_uri_or_exe_foreground(&exe.to_string_lossy());
                return Ok(true);
            }
            Err("未检测到已安装的 Antigravity Desktop".to_string())
        }
        other => {
            let Some(profile) = custom_hosts
                .iter()
                .find(|p| normalize_host_id(&p.id) == other)
            else {
                return Err(format!("未知原生宿主：{host_id}"));
            };
            let target = if !profile.launch_cmd.trim().is_empty() {
                profile.launch_cmd.trim()
            } else {
                profile.exe_name.trim()
            };
            if target.is_empty() {
                return Err(format!("{} 未配置启动路径", profile.label));
            }
            launch_uri_or_exe_foreground(target);
            Ok(true)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_secondary_smaller_window_for_codex_and_antigravity() {
        let main_win = HostCandidateWindow {
            hwnd_raw: 1001,
            pid: 500,
            title: "Codex".into(),
            width: 1920,
            height: 1040,
            iconic: false,
        };
        let second_win = HostCandidateWindow {
            hwnd_raw: 2002,
            pid: 500,
            title: "Codex".into(),
            width: 600,
            height: 750,
            iconic: false,
        };
        let picked = select_preferred_window("codex", &[main_win.clone(), second_win.clone()], None)
            .expect("should pick secondary window");
        assert_eq!(picked.hwnd_raw, 2002);

        // Explicit preferred binding wins even if main_win is larger
        let kept = select_preferred_window("codex", &[main_win, second_win], Some(1001))
            .expect("should keep bound window");
        assert_eq!(kept.hwnd_raw, 1001);
    }

    #[test]
    fn normalizes_host_id_aliases_cleanly() {
        assert_eq!(normalize_host_id("DSH"), "dsh");
        assert_eq!(normalize_host_id("claude-code"), "claude_code");
        assert_eq!(normalize_host_id("Claude"), "claude_code");
        assert_eq!(normalize_host_id("agy"), "antigravity");
        assert_eq!(normalize_host_id("hunter"), "antigravity");
        assert_eq!(normalize_host_id("Cursor App"), "cursor_app");
    }
}
