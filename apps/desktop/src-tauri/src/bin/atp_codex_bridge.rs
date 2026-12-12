#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use anything_to_prompt_lib::harness::codex_bridge::{
    bridge_dir, clear_user_codex_cli_path_env, discover_active_codex_bridge,
    find_codex_exe_from_appmodel_registry, find_codex_exe_from_parent_process,
    inspect_user_codex_cli_path_conflict, is_atp_bridge_cli_path, random_bytes,
    read_user_codex_cli_path_env, set_user_codex_cli_path_env, CodexBridgeState, LoopbackWsClient,
    BRIDGE_STATE_FILENAME,
};
use std::fs;
use std::io::{self, BufRead, Write};
use std::net::TcpListener;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

struct KillOnDropJob(HANDLE);

impl KillOnDropJob {
    fn create_kill_on_close() -> Option<Self> {
        unsafe {
            let job = CreateJobObjectW(None, None).ok()?;
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
            .is_ok();
            if !ok {
                let _ = CloseHandle(job);
                return None;
            }
            Some(Self(job))
        }
    }

    fn assign(&self, child: &Child) -> bool {
        let raw = child.as_raw_handle();
        unsafe { AssignProcessToJobObject(self.0, HANDLE(raw as _)).is_ok() }
    }
}

impl Drop for KillOnDropJob {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

struct BridgeCleanupGuard {
    state_path: PathBuf,
    token_path: PathBuf,
    bridge_pid: u32,
}

impl Drop for BridgeCleanupGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.token_path);
        if let Ok(raw) = fs::read_to_string(&self.state_path) {
            if let Ok(st) = serde_json::from_str::<CodexBridgeState>(&raw) {
                if st.bridge_pid == self.bridge_pid {
                    let _ = fs::remove_file(&self.state_path);
                }
            }
        }
    }
}

fn is_self_path(candidate: &Path, self_canon: Option<&Path>) -> bool {
    let Some(me) = self_canon else {
        return false;
    };
    fs::canonicalize(candidate)
        .ok()
        .map(|c| c == me)
        .unwrap_or(false)
}

/// Resolves the genuine `codex.exe` binary while guarding against calling ourselves recursively.
fn resolve_real_codex_exe() -> Option<PathBuf> {
    let self_canon = std::env::current_exe()
        .ok()
        .and_then(|p| fs::canonicalize(p).ok());

    if let Some(exe) =
        find_codex_exe_from_parent_process().filter(|p| !is_self_path(p, self_canon.as_deref()))
    {
        return Some(exe);
    }

    if let Some(exe) =
        find_codex_exe_from_appmodel_registry().filter(|p| !is_self_path(p, self_canon.as_deref()))
    {
        return Some(exe);
    }

    if let Ok(entries) = fs::read_dir(r"C:\Program Files\WindowsApps") {
        let mut matches: Vec<PathBuf> = entries
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().to_string();
                if name.starts_with("OpenAI.Codex_") {
                    let exe = e.path().join("app").join("resources").join("codex.exe");
                    if exe.is_file() && !is_self_path(&exe, self_canon.as_deref()) {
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

    if let Some(appdata) = dirs::data_dir() {
        let npm_exe = appdata.join("npm").join("codex.cmd");
        if npm_exe.is_file() && !is_self_path(&npm_exe, self_canon.as_deref()) {
            return Some(npm_exe);
        }
    }

    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            for name in ["codex.exe", "codex.cmd"] {
                let cand = dir.join(name);
                if cand.is_file() && !is_self_path(&cand, self_canon.as_deref()) {
                    return Some(cand);
                }
            }
        }
    }

    None
}

/// Derives `OpenAI.Codex_<publisher>` from `...\WindowsApps\OpenAI.Codex_<ver>_<arch>__<pub>\app\resources\codex.exe`.
fn derive_msix_package_family(real_codex: &Path) -> Option<String> {
    let resources_dir = real_codex.parent()?;
    let app_dir = resources_dir.parent()?;
    let pkg_dir = app_dir.parent()?;
    let folder = pkg_dir.file_name()?.to_string_lossy();
    let prefix = folder.split('_').next()?;
    let pub_id = folder.rsplit("__").next()?;
    if prefix.is_empty() || pub_id.is_empty() || pub_id == folder {
        return None;
    }
    Some(format!("{prefix}_{pub_id}"))
}

fn should_bridge(args: &[String]) -> bool {
    let has_app_server = args.iter().any(|a| a == "app-server");
    if !has_app_server {
        return false;
    }
    !args.iter().any(|a| {
        matches!(
            a.as_str(),
            "--listen"
                | "--stdio"
                | "--ws-auth"
                | "--ws-token-file"
                | "--ws-token-sha256"
                | "--ws-shared-secret-file"
                | "--print-startup-config"
                | "--startup-oauth"
                | "--startup-sign-out"
                | "--startup-client-info"
                | "--help"
                | "-h"
                | "help"
                | "daemon"
                | "proxy"
                | "generate-ts"
                | "generate-json-schema"
        ) || a.starts_with("--listen=")
            || a.starts_with("--startup-")
            || a.starts_with("--ws-")
    })
}

fn handle_management_flag(flag: &str, all_args: &[String]) -> Option<ExitCode> {
    match flag {
        "--atp-enable-bridge" => {
            let force = all_args.iter().any(|a| a == "--force");
            let current = read_user_codex_cli_path_env();
            if !force {
                if let Some(conflict) = inspect_user_codex_cli_path_conflict(current.as_deref()) {
                    let msg = format!(
                        "检测到用户已自定义 CODEX_CLI_PATH={conflict}，已取消自动覆盖（传 --force 可强制启用）"
                    );
                    eprintln!("{msg}");
                    println!(
                        "{}",
                        serde_json::json!({
                            "ok": false,
                            "conflictPath": conflict,
                            "error": msg,
                        })
                    );
                    return Some(ExitCode::from(1));
                }
            }
            let Ok(self_exe) = std::env::current_exe() else {
                eprintln!("无法定位当前 bridge 可执行文件路径");
                return Some(ExitCode::from(1));
            };
            if let Err(err) = set_user_codex_cli_path_env(&self_exe) {
                eprintln!("{err}");
                return Some(ExitCode::from(1));
            }
            println!(
                "{}",
                serde_json::json!({
                    "ok": true,
                    "codexCliPath": self_exe.to_string_lossy(),
                    "note": "已写入 HKCU\\Environment\\CODEX_CLI_PATH，重启 Codex Desktop 后生效"
                })
            );
            Some(ExitCode::SUCCESS)
        }
        "--atp-disable-bridge" => {
            let cur = read_user_codex_cli_path_env();
            if cur.as_deref().map(is_atp_bridge_cli_path).unwrap_or(false) {
                if let Err(err) = clear_user_codex_cli_path_env() {
                    eprintln!("{err}");
                    return Some(ExitCode::from(1));
                }
            }
            println!(
                "{}",
                serde_json::json!({
                    "ok": true,
                    "previousCodexCliPath": cur,
                    "note": "已恢复默认 Codex CLI 路径"
                })
            );
            Some(ExitCode::SUCCESS)
        }
        "--atp-bridge-status" => {
            let configured = read_user_codex_cli_path_env();
            let active = discover_active_codex_bridge();
            let real_codex = resolve_real_codex_exe().map(|p| p.to_string_lossy().to_string());
            println!(
                "{}",
                serde_json::json!({
                    "configuredCodexCliPath": configured,
                    "realCodexExe": real_codex,
                    "activeBridge": active,
                })
            );
            Some(ExitCode::SUCCESS)
        }
        _ => None,
    }
}

fn run_passthrough(real_codex: &Path, args: &[String]) -> ExitCode {
    let mut cmd = Command::new(real_codex);
    cmd.args(args)
        .env("CODEX_CLI_PATH", real_codex)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .creation_flags(CREATE_NO_WINDOW.0);
    match cmd.status() {
        Ok(status) => ExitCode::from(status.code().unwrap_or(1) as u8),
        Err(err) => {
            eprintln!("[atp-codex-bridge] passthrough spawn failed: {err}");
            ExitCode::from(1)
        }
    }
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0f) as usize] as char);
    }
    s
}

fn build_bridge_child_args(real_codex: &Path, incoming_args: &[String]) -> Vec<String> {
    let mut out = incoming_args.to_vec();
    let resources_dir = real_codex.parent();
    let is_msix = real_codex
        .to_string_lossy()
        .to_ascii_lowercase()
        .contains("windowsapps");

    if is_msix && !out.iter().any(|a| a.contains("windows_sandbox_service")) {
        out.push("-c".to_string());
        out.push("features.windows_sandbox_service=true".to_string());
    }

    if is_msix && !out.iter().any(|a| a == "--mcp-launch-cwd") {
        let node_repl = resources_dir
            .map(|r| r.join("cua_node").join("bin").join("node_repl.exe"))
            .filter(|p| p.is_file());
        let codex_home = std::env::var("CODEX_HOME")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .or_else(|| dirs::home_dir().map(|h| h.join(".codex")));

        if let (Some(node_repl_path), Some(ch)) = (node_repl, codex_home) {
            let nr = node_repl_path.to_string_lossy().to_string();
            let ch_s = ch.to_string_lossy().to_string();
            out.extend([
                "--plugin-mcp-launch-cwd".to_string(),
                "unified-computer-use@openai-bundled".to_string(),
                "cua_repl".to_string(),
                ch_s.clone(),
                "--mcp-launch-cwd".to_string(),
                "node_repl".to_string(),
                nr.clone(),
                ch_s.clone(),
                "--mcp-launch-cwd".to_string(),
                "artifact_session".to_string(),
                nr,
                ch_s,
            ]);
        }
    }

    out
}

fn run_ws_bridge(real_codex: &Path, incoming_args: &[String]) -> ExitCode {
    let Some(dir) = bridge_dir() else {
        return run_passthrough(real_codex, incoming_args);
    };
    if fs::create_dir_all(&dir).is_err() {
        return run_passthrough(real_codex, incoming_args);
    }

    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(l) => l,
        Err(_) => return run_passthrough(real_codex, incoming_args),
    };
    let port = match listener.local_addr() {
        Ok(addr) => addr.port(),
        Err(_) => return run_passthrough(real_codex, incoming_args),
    };
    drop(listener);

    let bridge_pid = std::process::id();
    let token = hex_encode(&random_bytes(32));
    let token_path = dir.join(format!("codex-bridge-{bridge_pid}.token"));
    if fs::write(&token_path, &token).is_err() {
        return run_passthrough(real_codex, incoming_args);
    }

    let state_path = dir.join(BRIDGE_STATE_FILENAME);
    let _cleanup = BridgeCleanupGuard {
        state_path: state_path.clone(),
        token_path: token_path.clone(),
        bridge_pid,
    };

    let ws_url = format!("ws://127.0.0.1:{port}");
    let mut child_args = build_bridge_child_args(real_codex, incoming_args);
    child_args.extend([
        "--listen".to_string(),
        ws_url.clone(),
        "--ws-auth".to_string(),
        "capability-token".to_string(),
        "--ws-token-file".to_string(),
        token_path.to_string_lossy().to_string(),
    ]);

    let mut cmd = Command::new(real_codex);
    cmd.args(&child_args)
        .env("CODEX_CLI_PATH", real_codex)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .creation_flags(CREATE_NO_WINDOW.0);

    if std::env::var_os("CODEX_WINDOWS_SANDBOX_PACKAGE_FAMILY").is_none() {
        if let Some(family) = derive_msix_package_family(real_codex) {
            cmd.env("CODEX_WINDOWS_SANDBOX_PACKAGE_FAMILY", family);
        }
    }

    let job = KillOnDropJob::create_kill_on_close();
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(err) => {
            eprintln!("[atp-codex-bridge] WS spawn failed ({err}), falling back to passthrough");
            drop(_cleanup);
            return run_passthrough(real_codex, incoming_args);
        }
    };
    if let Some(ref j) = job {
        let _ = j.assign(&child);
    }

    let codex_pid = child.id();

    let deadline = Instant::now() + Duration::from_secs(8);
    let client = loop {
        if let Ok(Some(status)) = child.try_wait() {
            eprintln!(
                "[atp-codex-bridge] codex.exe --listen ws exited early ({status}), falling back to passthrough"
            );
            drop(_cleanup);
            drop(job);
            return run_passthrough(real_codex, incoming_args);
        }
        match LoopbackWsClient::connect(&ws_url, Some(&token)) {
            Ok(c) => break c,
            Err(err) => {
                if Instant::now() >= deadline {
                    eprintln!(
                        "[atp-codex-bridge] timed out connecting to {ws_url} ({err}), falling back to passthrough"
                    );
                    let _ = child.kill();
                    let _ = child.wait();
                    drop(_cleanup);
                    drop(job);
                    return run_passthrough(real_codex, incoming_args);
                }
                std::thread::sleep(Duration::from_millis(40));
            }
        }
    };

    let started_at_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let state = CodexBridgeState {
        ws_url,
        token_file: token_path.to_string_lossy().to_string(),
        bridge_pid,
        codex_pid,
        codex_exe: real_codex.to_string_lossy().to_string(),
        started_at_ms,
    };
    if let Ok(json_str) = serde_json::to_string_pretty(&state) {
        let tmp_state = dir.join(format!("codex-bridge.{bridge_pid}.tmp"));
        if fs::write(&tmp_state, json_str).is_ok() {
            let _ = fs::rename(&tmp_state, &state_path);
        }
    }

    let (mut ws_reader, ws_writer) = client.into_split();

    let out_thread = std::thread::spawn(move || {
        let stdout = io::stdout();
        let mut out = io::BufWriter::new(stdout.lock());
        while let Ok(Some(msg)) = ws_reader.try_recv_text(None) {
            if out.write_all(msg.as_bytes()).is_err()
                || out.write_all(b"\n").is_err()
                || out.flush().is_err()
            {
                break;
            }
        }
    });

    let stdin = io::stdin();
    let mut reader = io::BufReader::new(stdin.lock());
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if ws_writer.send_text(trimmed).is_err() {
                    break;
                }
            }
        }
    }

    ws_writer.send_close();
    let _ = out_thread.join();
    let _ = child.kill();
    let _ = child.wait();
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(first) = args.first() {
        if let Some(code) = handle_management_flag(first, &args) {
            return code;
        }
    }

    let Some(real_codex) = resolve_real_codex_exe() else {
        eprintln!("[atp-codex-bridge] could not locate bundled or PATH codex.exe");
        return ExitCode::from(1);
    };

    if should_bridge(&args) {
        run_ws_bridge(&real_codex, &args)
    } else {
        run_passthrough(&real_codex, &args)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_bridge_detects_desktop_app_server_only() {
        assert!(should_bridge(&[
            "-c".into(),
            "features.code_mode_host=true".into(),
            "app-server".into(),
            "--analytics-default-enabled".into(),
        ]));
        assert!(!should_bridge(&["--version".into()]));
        assert!(!should_bridge(&["queue".into(), "--thread".into(), "t1".into()]));
        assert!(!should_bridge(&[
            "app-server".into(),
            "--listen".into(),
            "ws://127.0.0.1:9000".into()
        ]));
        assert!(!should_bridge(&[
            "app-server".into(),
            "daemon".into(),
            "version".into()
        ]));
        assert!(!should_bridge(&["app-server".into(), "--help".into()]));
        assert!(!should_bridge(&["app-server".into(), "help".into()]));
        assert!(!should_bridge(&["app-server".into(), "--stdio".into()]));
        assert!(!should_bridge(&[
            "app-server".into(),
            "--ws-auth".into(),
            "capability-token".into()
        ]));
        assert!(!should_bridge(&[
            "-c".into(),
            "features.code_mode_host=true".into(),
            "app-server".into(),
            "--analytics-default-enabled".into(),
            "--startup-oauth".into(),
            "--startup-client-info".into(),
            "{}".into(),
        ]));
        assert!(!should_bridge(&[
            "-c".into(),
            "features.code_mode_host=true".into(),
            "app-server".into(),
            "--analytics-default-enabled".into(),
            "--print-startup-config".into(),
            "--startup-client-info".into(),
            "{}".into(),
        ]));
        assert!(!should_bridge(&[
            "-c".into(),
            "features.code_mode_host=true".into(),
            "app-server".into(),
            "--analytics-default-enabled".into(),
            "--print-startup-config".into(),
            "--startup-sign-out".into(),
        ]));
    }

    #[test]
    fn derive_msix_package_family_extracts_publisher() {
        let p = Path::new(
            r"C:\Program Files\WindowsApps\OpenAI.Codex_26.1201.5006.0_x64__2p2nqsd0c76g0\app\resources\codex.exe",
        );
        assert_eq!(
            derive_msix_package_family(p),
            Some("OpenAI.Codex_2p2nqsd0c76g0".to_string())
        );
    }
}
