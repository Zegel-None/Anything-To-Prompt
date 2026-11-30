use crate::broker::{BrokerClient, BrokerRequest};
use crate::config::AppConfig;
use serde::{Deserialize, Serialize};
use std::fs;
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Url};
use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
use windows::Win32::System::Threading::{
    GetExitCodeProcess, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct InstanceRecord {
    pub pid: u32,
    pub port: u16,
    #[serde(alias = "url", alias = "launch_url")]
    pub launch_url: String,
    #[serde(default)]
    pub started_at: serde_json::Value,
    #[serde(default)]
    pub plugin_version: String,
}

#[derive(Debug, Clone)]
pub enum DiscoveryOutcome {
    Connected { port: u16, launch_url: String },
    MissingPlugin { port: u16 },
    Unavailable { reason: String },
}

#[derive(Debug, Default)]
pub struct DshConnectionState {
    pub active_port: Option<u16>,
    pub active_origin: Option<String>,
    pub launch_url: Option<String>,
    pub desired_initial_mode: String,
    pub status_label: String,
}

pub fn is_pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let mut code = 0u32;
        let ok = GetExitCodeProcess(handle, &mut code).is_ok() && code == STILL_ACTIVE.0 as u32;
        if !ok {
            let _ = CloseHandle(handle);
            return false;
        }
        // Guard against Windows PID recycling: if image path is readable, ensure it is a Node/DSH runtime
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let name_ok = if QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok()
            && len > 0
        {
            let full = String::from_utf16_lossy(&buf[..len as usize]).to_ascii_lowercase();
            let exe = full.rsplit(['\\', '/']).next().unwrap_or(&full);
            exe.contains("node")
                || exe.contains("dsh")
                || exe.contains("bun")
                || exe.contains("deno")
                || exe.contains("cmd")
        } else {
            true
        };
        let _ = CloseHandle(handle);
        name_ok
    }
}

pub fn is_port_listening(port: u16, timeout_ms: u64) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    TcpStream::connect_timeout(&addr, Duration::from_millis(timeout_ms)).is_ok()
}

pub fn select_best_instance(
    mut candidates: Vec<InstanceRecord>,
    preferred_port: u16,
) -> Option<InstanceRecord> {
    if candidates.is_empty() {
        return None;
    }
    candidates.sort_by_key(|c| (c.port != preferred_port, c.port));
    candidates.into_iter().next()
}

/// Scans all instance JSON records whose port is currently listening, returning `(pid_alive, record)`
/// ordered with live-PID + preferred-port + newest-mtime records first.
pub fn scan_listening_instance_records(
    dsh_home: &Path,
    preferred_port: u16,
) -> Vec<(bool, InstanceRecord)> {
    let dirs_to_scan = [
        dsh_home.join("anything-to-prompt").join("instances"),
        dsh_home.join("deepseek-bar").join("instances"),
    ];
    let mut raw_hits: Vec<(bool, u64, InstanceRecord)> = Vec::new();

    for dir in dirs_to_scan {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            let Ok(raw) = fs::read_to_string(&path) else {
                continue;
            };
            let Ok(rec) = serde_json::from_str::<InstanceRecord>(&raw) else {
                continue;
            };
            if rec.port == 0 || rec.launch_url.trim().is_empty() {
                continue;
            }
            if !is_port_listening(rec.port, 250) {
                continue;
            }
            let mtime_secs = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let alive = is_pid_alive(rec.pid);
            raw_hits.push((alive, mtime_secs, rec));
        }
    }

    raw_hits.sort_by(|a, b| {
        (!a.0)
            .cmp(&(!b.0))
            .then_with(|| (a.2.port != preferred_port).cmp(&(b.2.port != preferred_port)))
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.2.port.cmp(&b.2.port))
    });

    let mut out: Vec<(bool, InstanceRecord)> = Vec::new();
    for (alive, _mtime, rec) in raw_hits {
        if !out.iter().any(|(_, existing)| existing.launch_url == rec.launch_url) {
            out.push((alive, rec));
        }
    }
    out
}

pub fn scan_live_instances(dsh_home: &Path, preferred_port: u16) -> Option<InstanceRecord> {
    let mut valid = Vec::new();
    for (alive, rec) in scan_listening_instance_records(dsh_home, preferred_port) {
        if alive
            && !valid
                .iter()
                .any(|existing: &InstanceRecord| existing.port == rec.port)
        {
            valid.push(rec);
        }
    }
    select_best_instance(valid, preferred_port)
}

fn read_fallback_url(config: &AppConfig, dsh_home: &Path) -> Option<(u16, String)> {
    if let Some(custom) = config.dsh_url.as_ref() {
        let trimmed = custom.trim();
        if let Ok(parsed) = Url::parse(trimmed) {
            if let Some(port) = parsed.port_or_known_default() {
                if is_port_listening(port, 300) {
                    return Some((port, trimmed.to_string()));
                }
            }
        }
    }

    let stdout_log = dsh_home.join("web.stdout.log");
    let last_web_file = dsh_home.join("LAST-WEB-URL.txt");
    let stdout_mtime = fs::metadata(&stdout_log)
        .ok()
        .and_then(|m| m.modified().ok());
    let last_mtime = fs::metadata(&last_web_file)
        .ok()
        .and_then(|m| m.modified().ok());

    let mut file_candidates: Vec<(bool, PathBuf)> = Vec::new();
    if stdout_mtime >= last_mtime {
        file_candidates.push((true, stdout_log));
        file_candidates.push((false, last_web_file));
    } else {
        file_candidates.push((false, last_web_file));
        file_candidates.push((true, stdout_log));
    }

    for (is_stdout, path) in file_candidates {
        if let Ok(raw) = fs::read_to_string(path) {
            let extracted = if is_stdout {
                extract_latest_url_from_web_stdout_log(&raw)
            } else {
                extract_url_from_last_web_txt(&raw)
            };
            if let Some(url_str) = extracted {
                if let Ok(parsed) = Url::parse(&url_str) {
                    if let Some(port) = parsed.port_or_known_default() {
                        if is_port_listening(port, 300) {
                            return Some((port, url_str));
                        }
                    }
                }
            }
        }
    }

    None
}

pub fn extract_url_from_last_web_txt(raw: &str) -> Option<String> {
    for token in raw.split_whitespace() {
        let candidate = token.strip_prefix("URL=").unwrap_or(token).trim();
        if candidate.starts_with("http://127.0.0.1:") || candidate.starts_with("http://localhost:")
        {
            return Some(candidate.to_string());
        }
    }
    None
}

/// Scans `web.stdout.log` from newest line to oldest for `http://127.0.0.1:...` or `http://localhost:...`,
/// preferring URLs that carry `?token=...`.
pub fn extract_latest_url_from_web_stdout_log(raw: &str) -> Option<String> {
    let mut fallback_plain: Option<String> = None;
    for line in raw.lines().rev() {
        for prefix in ["http://127.0.0.1:", "http://localhost:"] {
            if let Some(idx) = line.find(prefix) {
                let tail = &line[idx..];
                let end = tail
                    .find(|c: char| {
                        c.is_whitespace()
                            || matches!(c, '"' | '\'' | '>' | ')' | ']' | '\x1b' | '\r')
                    })
                    .unwrap_or(tail.len());
                let candidate = tail[..end].trim();
                if Url::parse(candidate).is_ok() {
                    if candidate.contains("token=") {
                        return Some(candidate.to_string());
                    }
                    if fallback_plain.is_none() {
                        fallback_plain = Some(candidate.to_string());
                    }
                }
            }
        }
    }
    fallback_plain
}

fn resolve_dsh_cmd_path() -> Option<PathBuf> {
    if let Some(appdata) = dirs::data_dir() {
        let npm_cmd = appdata.join("npm").join("dsh.cmd");
        if npm_cmd.exists() {
            return Some(npm_cmd);
        }
    }
    Some(PathBuf::from("dsh.cmd"))
}

pub fn discover_or_start_dsh(
    config: &AppConfig,
    broker: &BrokerClient,
    allow_auto_start: bool,
) -> DiscoveryOutcome {
    let dsh_home = AppConfig::dsh_home_dir();

    if let Some(inst) = scan_live_instances(&dsh_home, config.preferred_port) {
        return DiscoveryOutcome::Connected {
            port: inst.port,
            launch_url: inst.launch_url,
        };
    }

    // If user explicitly configured a custom dshUrl, honor it when reachable
    if let Some(custom) = config.dsh_url.as_ref() {
        let trimmed = custom.trim();
        if let Ok(parsed) = Url::parse(trimmed) {
            if let Some(port) = parsed.port_or_known_default() {
                if is_port_listening(port, 300) {
                    return DiscoveryOutcome::Connected {
                        port,
                        launch_url: trimmed.to_string(),
                    };
                }
            }
        }
    }

    if let Some((port, url)) = read_fallback_url(config, &dsh_home) {
        return DiscoveryOutcome::Connected {
            port,
            launch_url: url,
        };
    }

    if is_port_listening(config.preferred_port, 300) {
        return DiscoveryOutcome::Connected {
            port: config.preferred_port,
            launch_url: format!("http://127.0.0.1:{}/", config.preferred_port),
        };
    }

    if !allow_auto_start {
        return DiscoveryOutcome::Unavailable {
            reason: "未检测到运行中的 DeepSeek Harness".to_string(),
        };
    }

    // Spawn `dsh.cmd web --no-open` at medium integrity via broker.
    //
    // Its printed entry URL (`dsh web: http://127.0.0.1:<port>/?token=<launch-token>`) is the only
    // place a launch token ever exists outside the host process, and the token is minted fresh per
    // process. Redirecting the child's output into `<dsh_home>/web.stdout.log` is therefore what keeps
    // every later reconnect of this bar able to obtain the current token instead of a stale one.
    if let Some(dsh_cmd) = resolve_dsh_cmd_path() {
        let entry_log = dsh_home.join("web.stdout.log");
        let spawned_at = std::time::SystemTime::now();
        let command = format!(
            "call \"{}\" web --no-open >> \"{}\" 2>&1",
            dsh_cmd.display(),
            entry_log.display()
        );
        log::info!(
            "No live DSH found; spawning dsh web via medium broker (entry log: {:?})",
            entry_log
        );
        let resp = broker.call(BrokerRequest::Spawn {
            exe: "cmd.exe".to_string(),
            args: vec!["/C".to_string(), command],
            cwd: dirs::home_dir().map(|p| p.to_string_lossy().to_string()),
            hidden: true,
        });
        if !resp.ok {
            log::warn!("Failed to spawn DSH via broker: {:?}", resp.error);
        }

        let deadline = Instant::now() + Duration::from_secs(60);
        while Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(600));
            if let Some(inst) = scan_live_instances(&dsh_home, config.preferred_port) {
                return DiscoveryOutcome::Connected {
                    port: inst.port,
                    launch_url: inst.launch_url,
                };
            }
            // The instance record may never appear (wrapper exited, port kept open by the child), so
            // also accept the entry URL this very spawn just printed — but only once the log proves it
            // advanced, so an older token cannot be mistaken for the new one.
            let log_is_fresh = fs::metadata(&entry_log)
                .ok()
                .and_then(|m| m.modified().ok())
                .map(|modified| modified >= spawned_at)
                .unwrap_or(false);
            if log_is_fresh {
                if let Some((port, url)) = read_fallback_url(config, &dsh_home) {
                    return DiscoveryOutcome::Connected {
                        port,
                        launch_url: url,
                    };
                }
            }
        }

        if is_port_listening(config.preferred_port, 300) {
            return DiscoveryOutcome::MissingPlugin {
                port: config.preferred_port,
            };
        }
    }

    DiscoveryOutcome::Unavailable {
        reason: "无法自动启动或连接 DeepSeek Harness".to_string(),
    }
}

pub fn build_bar_entry_url(launch_url: &str, initial_mode: &str) -> Result<Url, url::ParseError> {
    let mut parsed = Url::parse(launch_url)?;
    // If launch_url already has ?token=..., keep it intact so DSH sets its session cookie first;
    // on_page_load will append ?dsh_bar_clone=1 after the 302 redirect to `/`.
    let has_token = parsed.query_pairs().any(|(k, _)| k == "token");
    if !has_token {
        parsed.query_pairs_mut().append_pair("dsh_bar_clone", "1");
        if initial_mode == "lip" {
            parsed.query_pairs_mut().append_pair("dsb_mode", "lip");
        }
    }
    Ok(parsed)
}

pub fn build_post_auth_bar_url(current: &Url, desired_mode: &str) -> Option<Url> {
    let has_clone = current
        .query_pairs()
        .any(|(k, v)| k == "dsh_bar_clone" && v == "1");
    let has_token = current.query_pairs().any(|(k, _)| k == "token");
    if has_clone || has_token {
        return None;
    }
    let mut next = current.clone();
    next.query_pairs_mut().append_pair("dsh_bar_clone", "1");
    if desired_mode == "lip" {
        next.query_pairs_mut().append_pair("dsb_mode", "lip");
    }
    Some(next)
}

pub fn apply_discovery_to_bar(
    app: &AppHandle,
    conn_state: &Arc<Mutex<DshConnectionState>>,
    outcome: DiscoveryOutcome,
) {
    match outcome {
        DiscoveryOutcome::Connected { port, launch_url } => {
            if let Ok(mut st) = conn_state.lock() {
                st.active_port = Some(port);
                st.active_origin = Some(format!("http://127.0.0.1:{port}"));
                st.launch_url = Some(launch_url.clone());
                st.status_label = format!("DSH 已连接 (端口 {port})");
            }
            log::info!("DSH discovered on port {port}; syncing native DSH window if created");
            crate::orchestrator::adapters::sync_dsh_native_window_url(app, &launch_url);
        }

        DiscoveryOutcome::MissingPlugin { port } => {
            let fallback_url = format!("http://127.0.0.1:{port}/");
            if let Ok(mut st) = conn_state.lock() {
                st.active_port = Some(port);
                st.active_origin = Some(format!("http://127.0.0.1:{port}"));
                st.launch_url = Some(fallback_url.clone());
                st.status_label = format!("DSH 已运行 (端口 {port})");
            }
            crate::orchestrator::adapters::sync_dsh_native_window_url(app, &fallback_url);
        }

        DiscoveryOutcome::Unavailable { reason } => {
            if let Ok(mut st) = conn_state.lock() {
                st.active_port = None;
                st.active_origin = None;
                st.launch_url = None;
                st.status_label = reason.clone();
            }
            log::warn!("DSH unavailable: {reason}");
        }
    }

    crate::tray::refresh_tray_status(app);
    crate::orchestrator::push_snapshot_to_strip(app);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_configured_port_3080_else_lowest_port() {
        let real_json = r#"{
          "port": 3080,
          "url": "http://127.0.0.1:3080/?token=abc",
          "pid": 37672,
          "profile": "web",
          "startedAt": "2026-11-24T12:01:26.108Z",
          "pluginVersion": "2.0.0"
        }"#;
        let parsed_real: InstanceRecord = serde_json::from_str(real_json).unwrap();
        assert_eq!(parsed_real.port, 3080);
        assert_eq!(parsed_real.launch_url, "http://127.0.0.1:3080/?token=abc");

        let list = vec![
            InstanceRecord {
                pid: 10,
                port: 3091,
                launch_url: "http://127.0.0.1:3091/?token=b".into(),
                started_at: serde_json::json!(2),
                plugin_version: "2.0.0".into(),
            },
            parsed_real,
        ];
        let picked = select_best_instance(list, 3080).unwrap();
        assert_eq!(picked.port, 3080);

        let no_default = vec![
            InstanceRecord {
                pid: 10,
                port: 3095,
                launch_url: "http://127.0.0.1:3095/".into(),
                started_at: serde_json::json!("2026-11-24T12:00:00Z"),
                plugin_version: "2.0.0".into(),
            },
            InstanceRecord {
                pid: 12,
                port: 3082,
                launch_url: "http://127.0.0.1:3082/".into(),
                started_at: serde_json::json!("2026-11-24T12:01:00Z"),
                plugin_version: "2.0.0".into(),
            },
        ];
        let picked2 = select_best_instance(no_default, 3080).unwrap();
        assert_eq!(picked2.port, 3082);

        let kv_line = "RESTART_TIME=2026-11-24 17:00:16 NEW_PID=37672 URL=http://127.0.0.1:3080/?token=xyz HTTP=200";
        assert_eq!(
            extract_url_from_last_web_txt(kv_line).as_deref(),
            Some("http://127.0.0.1:3080/?token=xyz")
        );

        let stdout_sample = "2026-11-24 dsh web: http://127.0.0.1:3080/?token=old_tok\n[info] ready\n2026-11-29 dsh web: http://127.0.0.1:3080/?token=fresh_tok_99\n";
        assert_eq!(
            extract_latest_url_from_web_stdout_log(stdout_sample).as_deref(),
            Some("http://127.0.0.1:3080/?token=fresh_tok_99")
        );
    }

    #[test]
    fn post_auth_url_adds_bar_clone_only_after_token_redirect() {
        let with_token = Url::parse("http://127.0.0.1:3080/?token=secret123").unwrap();
        assert!(build_post_auth_bar_url(&with_token, "summon").is_none());

        let redirected = Url::parse("http://127.0.0.1:3080/").unwrap();
        let bar_url = build_post_auth_bar_url(&redirected, "lip").unwrap();
        assert_eq!(
            bar_url.as_str(),
            "http://127.0.0.1:3080/?dsh_bar_clone=1&dsb_mode=lip"
        );

        assert!(build_post_auth_bar_url(&bar_url, "lip").is_none());
    }
}
