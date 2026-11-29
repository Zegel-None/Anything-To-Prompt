use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::config::{AppConfig, HarnessConnectionProfile};

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedDockerContainer {
    pub id: String,
    pub name: String,
    pub image: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedRuntimeEnvironments {
    pub docker_available: bool,
    pub docker_containers: Vec<DetectedDockerContainer>,
    pub wsl_available: bool,
    pub wsl_distros: Vec<String>,
    pub ssh_available: bool,
    pub ssh_hosts: Vec<String>,
    pub detected_env_vars: HashMap<String, String>,
    pub resolved_dirs: HashMap<String, String>,
}

pub fn posix_shell_quote(s: &str) -> String {
    if s.is_empty() {
        return "''".to_string();
    }
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for ch in s.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

pub(crate) fn parse_ssh_config_hosts(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(keyword) = parts.next() else {
            continue;
        };
        if !keyword.eq_ignore_ascii_case("host") {
            continue;
        }
        for alias in parts {
            if alias.contains('*') || alias.contains('?') || alias.starts_with('!') {
                continue;
            }
            if !out.iter().any(|h: &String| h == alias) {
                out.push(alias.to_string());
            }
        }
    }
    out
}

const REMOTE_PATH_PREAMBLE: &str = r#"export PATH="$HOME/.local/bin:$HOME/.npm-global/bin:$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"; if [ -d "$HOME/.nvm/versions/node" ]; then _nv="$(ls -1 "$HOME/.nvm/versions/node" 2>/dev/null | sort -V | tail -n 1)"; [ -n "$_nv" ] && export PATH="$HOME/.nvm/versions/node/$_nv/bin:$PATH"; fi"#;

pub fn profile_for(harness: &str) -> HarnessConnectionProfile {
    let cfg = AppConfig::load_or_create();
    let key = normalize_profile_key(harness);
    cfg.harness_profiles
        .get(&key)
        .cloned()
        .unwrap_or_default()
}

pub fn normalize_profile_key(harness: &str) -> String {
    match harness.trim().to_ascii_lowercase().as_str() {
        "deepseek" | "dsh" => "dsh".to_string(),
        "claude" | "claude-code" | "claude_code" => "claude_code".to_string(),
        "codex" => "codex".to_string(),
        "antigravity" | "agy" => "antigravity".to_string(),
        other => other.to_string(),
    }
}

fn non_empty_trimmed(opt: Option<&str>) -> Option<String> {
    opt.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
}

fn env_non_empty(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Resolve DSH home directory: profile.config_dir -> $DSH_HOME -> ~/.dsh
pub fn resolve_dsh_home(profile: Option<&HarnessConnectionProfile>) -> PathBuf {
    if let Some(dir) = profile.and_then(|p| non_empty_trimmed(p.config_dir.as_deref())) {
        return PathBuf::from(dir);
    }
    if let Some(dir) = env_non_empty("DSH_HOME") {
        return PathBuf::from(dir);
    }
    AppConfig::dsh_home_dir()
}

/// Resolve Codex home directory: profile.config_dir -> $CODEX_HOME -> ~/.codex
pub fn resolve_codex_home(profile: Option<&HarnessConnectionProfile>) -> Option<PathBuf> {
    if let Some(dir) = profile.and_then(|p| non_empty_trimmed(p.config_dir.as_deref())) {
        return Some(PathBuf::from(dir));
    }
    if let Some(dir) = env_non_empty("CODEX_HOME") {
        return Some(PathBuf::from(dir));
    }
    dirs::home_dir().map(|h| h.join(".codex"))
}

/// Resolve Claude Code config directory: profile.config_dir -> $CLAUDE_CONFIG_DIR -> ~/.claude
pub fn resolve_claude_home(profile: Option<&HarnessConnectionProfile>) -> Option<PathBuf> {
    if let Some(dir) = profile.and_then(|p| non_empty_trimmed(p.config_dir.as_deref())) {
        return Some(PathBuf::from(dir));
    }
    if let Some(dir) = env_non_empty("CLAUDE_CONFIG_DIR") {
        return Some(PathBuf::from(dir));
    }
    dirs::home_dir().map(|h| h.join(".claude"))
}

/// Resolve Antigravity `.gemini` root directory:
/// profile.config_dir -> $ANTIGRAVITY_HOME / $GEMINI_HOME / $GEMINI_CLI_HOME -> ~/.gemini
/// Note: if the user pointed `config_dir` directly to `.../.gemini/antigravity` or
/// `.../.gemini/antigravity-cli`, normalize to the parent `.gemini` root automatically.
pub fn resolve_antigravity_gemini_dir(
    profile: Option<&HarnessConnectionProfile>,
) -> Option<PathBuf> {
    let raw = profile
        .and_then(|p| non_empty_trimmed(p.config_dir.as_deref()))
        .or_else(|| env_non_empty("ANTIGRAVITY_HOME"))
        .or_else(|| env_non_empty("GEMINI_HOME"))
        .or_else(|| env_non_empty("GEMINI_CLI_HOME"));

    if let Some(dir) = raw {
        let p = PathBuf::from(&dir);
        if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
            let low = name.to_ascii_lowercase();
            if low == "antigravity" || low == "antigravity-cli" {
                if let Some(parent) = p.parent() {
                    return Some(parent.to_path_buf());
                }
            }
        }
        return Some(p);
    }
    dirs::home_dir().map(|h| h.join(".gemini"))
}

/// Map a Windows host workspace path to a container/WSL path when configured.
/// Example: host `D:\Agent-Studio\ATP` with `host_mount_prefix = "D:\\Agent-Studio"`
/// and `container_workdir = "/workspace"` -> `"/workspace/ATP"`.
pub fn map_host_cwd_to_remote(
    host_cwd: Option<&str>,
    profile: &HarnessConnectionProfile,
) -> Option<String> {
    let mode = profile.effective_mode();
    let raw_cwd = non_empty_trimmed(host_cwd);
    let container_wd = non_empty_trimmed(profile.container_workdir.as_deref());

    if mode == "docker" || mode == "ssh" {
        if let Some(ref cwd) = raw_cwd {
            if cwd.starts_with('/') || cwd.starts_with('~') {
                return Some(cwd.clone());
            }
            if let (Some(prefix), Some(target)) = (
                non_empty_trimmed(profile.host_mount_prefix.as_deref()),
                container_wd.as_deref(),
            ) {
                let norm_cwd = cwd.replace('\\', "/");
                let norm_prefix = prefix.replace('\\', "/").trim_end_matches('/').to_string();
                let low_cwd = norm_cwd.to_ascii_lowercase();
                let low_prefix = norm_prefix.to_ascii_lowercase();
                if low_cwd == low_prefix {
                    return Some(target.to_string());
                }
                if low_cwd.starts_with(&format!("{low_prefix}/")) {
                    let rest = &norm_cwd[norm_prefix.len()..];
                    return Some(format!("{}{}", target.trim_end_matches('/'), rest));
                }
            }
        }
        return container_wd;
    }

    if mode == "wsl" {
        if let Some(ref cwd) = raw_cwd {
            if cwd.starts_with('/') {
                return Some(cwd.clone());
            }
            // Convert `D:\foo\bar` -> `/mnt/d/foo/bar`
            let bytes = cwd.as_bytes();
            if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
                let drive = (bytes[0] as char).to_ascii_lowercase();
                let rest = cwd[2..].replace('\\', "/");
                return Some(format!("/mnt/{drive}{rest}"));
            }
        }
        return container_wd;
    }

    raw_cwd
}

/// Build an executable + argv invocation wrapped for `local`, `docker`, or `wsl` transport.
/// Returns `(program, full_args, optional_local_cwd, env_overrides)`.
pub fn build_transport_command(
    harness_key: &str,
    profile: &HarnessConnectionProfile,
    local_exe: &str,
    default_remote_bin: &str,
    args: &[String],
    cwd: Option<&str>,
) -> Result<(String, Vec<String>, Option<String>, Vec<(String, String)>), String> {
    let mode = profile.effective_mode();
    let mut env_overrides = Vec::new();

    match mode {
        "docker" => {
            let container = non_empty_trimmed(profile.docker_container.as_deref())
                .ok_or_else(|| format!("请先为 {harness_key} 指定 Docker 容器名或 ID"))?;
            let bin = non_empty_trimmed(profile.binary_path.as_deref())
                .unwrap_or_else(|| default_remote_bin.to_string());
            let mut full_args = vec!["exec".to_string(), "-i".to_string()];
            if let Some(remote_cwd) = map_host_cwd_to_remote(cwd, profile) {
                full_args.push("-w".to_string());
                full_args.push(remote_cwd);
            }
            full_args.push(container);
            full_args.push(bin);
            full_args.extend(args.iter().cloned());
            Ok(("docker".to_string(), full_args, None, env_overrides))
        }
        "wsl" => {
            let bin = non_empty_trimmed(profile.binary_path.as_deref())
                .unwrap_or_else(|| default_remote_bin.to_string());
            let mut full_args = Vec::new();
            if let Some(distro) = non_empty_trimmed(profile.wsl_distro.as_deref()) {
                full_args.push("-d".to_string());
                full_args.push(distro);
            }
            if let Some(remote_cwd) = map_host_cwd_to_remote(cwd, profile) {
                full_args.push("--cd".to_string());
                full_args.push(remote_cwd);
            }
            full_args.push("--".to_string());
            full_args.push(bin);
            full_args.extend(args.iter().cloned());
            Ok(("wsl.exe".to_string(), full_args, None, env_overrides))
        }
        "ssh" => {
            let host = non_empty_trimmed(profile.ssh_host.as_deref())
                .ok_or_else(|| format!("请先为 {harness_key} 填写 SSH 主机（user@host 或 ~/.ssh/config 别名）"))?;
            let bin = non_empty_trimmed(profile.binary_path.as_deref())
                .unwrap_or_else(|| default_remote_bin.to_string());
            let mut ssh_args = vec![
                "-T".to_string(),
                "-o".to_string(),
                "BatchMode=yes".to_string(),
                "-o".to_string(),
                "ConnectTimeout=8".to_string(),
                "-o".to_string(),
                "ServerAliveInterval=20".to_string(),
            ];
            if let Some(port) = profile.ssh_port.filter(|&p| p > 0) {
                ssh_args.push("-p".to_string());
                ssh_args.push(port.to_string());
            }
            if let Some(key) = non_empty_trimmed(profile.ssh_key_path.as_deref()) {
                ssh_args.push("-i".to_string());
                ssh_args.push(key);
            }
            ssh_args.push(host);

            let mut remote_parts = vec![REMOTE_PATH_PREAMBLE.to_string()];
            if let Some(cfg_dir) = non_empty_trimmed(profile.config_dir.as_deref()) {
                let env_name = match normalize_profile_key(harness_key).as_str() {
                    "codex" => Some("CODEX_HOME"),
                    "claude_code" => Some("CLAUDE_CONFIG_DIR"),
                    "dsh" => Some("DSH_HOME"),
                    _ => None,
                };
                if let Some(k) = env_name {
                    remote_parts.push(format!("export {k}={}", posix_shell_quote(&cfg_dir)));
                }
            }
            if let Some(remote_cwd) = map_host_cwd_to_remote(cwd, profile) {
                remote_parts.push(format!("cd {}", posix_shell_quote(&remote_cwd)));
            }
            let mut exec_cmd = String::from("exec ");
            exec_cmd.push_str(&posix_shell_quote(&bin));
            for a in args {
                exec_cmd.push(' ');
                exec_cmd.push_str(&posix_shell_quote(a));
            }
            remote_parts.push(exec_cmd);
            ssh_args.push(remote_parts.join("; "));
            Ok(("ssh.exe".to_string(), ssh_args, None, env_overrides))
        }
        _ => {
            let exe = non_empty_trimmed(profile.binary_path.as_deref())
                .unwrap_or_else(|| local_exe.to_string());
            if exe.trim().is_empty() {
                return Err(format!("未找到 {harness_key} 可执行文件，请在环境设置中手动指定路径"));
            }
            if let Some(cfg_dir) = non_empty_trimmed(profile.config_dir.as_deref()) {
                match normalize_profile_key(harness_key).as_str() {
                    "codex" => env_overrides.push(("CODEX_HOME".to_string(), cfg_dir)),
                    "claude_code" => {
                        env_overrides.push(("CLAUDE_CONFIG_DIR".to_string(), cfg_dir))
                    }
                    "dsh" => env_overrides.push(("DSH_HOME".to_string(), cfg_dir)),
                    _ => {}
                }
            }
            let local_cwd = non_empty_trimmed(cwd).filter(|p| Path::new(p).is_dir());
            if exe.to_ascii_lowercase().ends_with(".cmd") || exe.to_ascii_lowercase().ends_with(".bat")
            {
                let mut cmd_args = vec!["/C".to_string(), exe];
                cmd_args.extend(args.iter().cloned());
                Ok(("cmd.exe".to_string(), cmd_args, local_cwd, env_overrides))
            } else {
                Ok((exe, args.to_vec(), local_cwd, env_overrides))
            }
        }
    }
}

fn run_quick_probe(program: &str, args: &[&str], timeout_ms: u64) -> Option<String> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW.0);

    let mut child = cmd.spawn().ok()?;
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return None;
                }
                let out = child.wait_with_output().ok()?;
                return Some(String::from_utf8_lossy(&out.stdout).to_string());
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            Err(_) => {
                let _ = child.kill();
                return None;
            }
        }
    }
}

pub fn detect_runtime_environments() -> DetectedRuntimeEnvironments {
    let mut docker_containers = Vec::new();
    let docker_out = run_quick_probe(
        "docker",
        &["ps", "--format", "{{.ID}}\t{{.Names}}\t{{.Image}}\t{{.Status}}"],
        2000,
    );
    let docker_available = docker_out.is_some();
    if let Some(raw) = docker_out {
        for line in raw.lines() {
            let parts: Vec<&str> = line.split('\t').collect();
            if parts.len() >= 3 {
                docker_containers.push(DetectedDockerContainer {
                    id: parts[0].trim().to_string(),
                    name: parts[1].trim().to_string(),
                    image: parts[2].trim().to_string(),
                    status: parts.get(3).map(|s| s.trim()).unwrap_or("").to_string(),
                });
            }
        }
    }

    let mut wsl_distros = Vec::new();
    let wsl_out = run_quick_probe("wsl.exe", &["-l", "-q"], 1500);
    let wsl_available = wsl_out.is_some();
    if let Some(raw) = wsl_out {
        // wsl.exe often emits UTF-16LE NUL-interleaved bytes on Windows
        let cleaned = raw.replace('\0', "");
        for line in cleaned.lines() {
            let name = line.trim().trim_start_matches('\u{feff}');
            if !name.is_empty() {
                wsl_distros.push(name.to_string());
            }
        }
    }

    let ssh_available = run_quick_probe("ssh.exe", &["-V"], 1000).is_some()
        || crate::harness::find_in_path("ssh.exe").is_some();
    let ssh_hosts = dirs::home_dir()
        .and_then(|h| std::fs::read_to_string(h.join(".ssh").join("config")).ok())
        .map(|raw| parse_ssh_config_hosts(&raw))
        .unwrap_or_default();

    let mut detected_env_vars = HashMap::new();
    for key in [
        "DSH_HOME",
        "CODEX_HOME",
        "CLAUDE_CONFIG_DIR",
        "ANTIGRAVITY_HOME",
        "GEMINI_HOME",
        "GEMINI_CLI_HOME",
        "ANTHROPIC_BASE_URL",
        "ANTHROPIC_MODEL",
    ] {
        if let Some(val) = env_non_empty(key) {
            detected_env_vars.insert(key.to_string(), val);
        }
    }

    let cfg = AppConfig::load_or_create();
    let mut resolved_dirs = HashMap::new();
    resolved_dirs.insert(
        "dsh".to_string(),
        resolve_dsh_home(cfg.harness_profiles.get("dsh"))
            .to_string_lossy()
            .to_string(),
    );
    if let Some(p) = resolve_codex_home(cfg.harness_profiles.get("codex")) {
        resolved_dirs.insert("codex".to_string(), p.to_string_lossy().to_string());
    }
    if let Some(p) = resolve_claude_home(cfg.harness_profiles.get("claude_code")) {
        resolved_dirs.insert("claude_code".to_string(), p.to_string_lossy().to_string());
    }
    if let Some(p) = resolve_antigravity_gemini_dir(cfg.harness_profiles.get("antigravity")) {
        resolved_dirs.insert("antigravity".to_string(), p.to_string_lossy().to_string());
    }

    DetectedRuntimeEnvironments {
        docker_available,
        docker_containers,
        wsl_available,
        wsl_distros,
        ssh_available,
        ssh_hosts,
        detected_env_vars,
        resolved_dirs,
    }
}

/// Run a quick read-only shell snippet inside a configured `docker`, `wsl`, or `ssh` target
/// (e.g. reading remote `~/.claude/settings.json` or listing remote session JSONLs).
pub fn run_remote_shell_snippet(
    profile: &HarnessConnectionProfile,
    script: &str,
    timeout_ms: u64,
) -> Option<String> {
    let mode = profile.effective_mode();
    let (program, args): (String, Vec<String>) = match mode {
        "docker" => {
            let container = non_empty_trimmed(profile.docker_container.as_deref())?;
            (
                "docker".to_string(),
                vec![
                    "exec".to_string(),
                    "-i".to_string(),
                    container,
                    "sh".to_string(),
                    "-c".to_string(),
                    format!("{REMOTE_PATH_PREAMBLE}; {script}"),
                ],
            )
        }
        "wsl" => {
            let mut a = Vec::new();
            if let Some(d) = non_empty_trimmed(profile.wsl_distro.as_deref()) {
                a.push("-d".to_string());
                a.push(d);
            }
            a.extend([
                "--".to_string(),
                "sh".to_string(),
                "-c".to_string(),
                format!("{REMOTE_PATH_PREAMBLE}; {script}"),
            ]);
            ("wsl.exe".to_string(), a)
        }
        "ssh" => {
            let host = non_empty_trimmed(profile.ssh_host.as_deref())?;
            let mut a = vec![
                "-T".to_string(),
                "-o".to_string(),
                "BatchMode=yes".to_string(),
                "-o".to_string(),
                "ConnectTimeout=5".to_string(),
            ];
            if let Some(port) = profile.ssh_port.filter(|&p| p > 0) {
                a.push("-p".to_string());
                a.push(port.to_string());
            }
            if let Some(key) = non_empty_trimmed(profile.ssh_key_path.as_deref()) {
                a.push("-i".to_string());
                a.push(key);
            }
            a.push(host);
            a.push(format!("{REMOTE_PATH_PREAMBLE}; {script}"));
            ("ssh.exe".to_string(), a)
        }
        _ => return None,
    };

    let arg_refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    run_quick_probe(&program, &arg_refs, timeout_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_host_windows_paths_to_docker_and_wsl_paths() {
        let docker_prof = HarnessConnectionProfile {
            mode: "docker".into(),
            docker_container: Some("agy-isolated".into()),
            host_mount_prefix: Some(r"D:\Agent-Studio".into()),
            container_workdir: Some("/workspace".into()),
            ..Default::default()
        };
        assert_eq!(
            map_host_cwd_to_remote(Some(r"D:\Agent-Studio\Deepseek Bar"), &docker_prof).as_deref(),
            Some("/workspace/Deepseek Bar")
        );
        assert_eq!(
            map_host_cwd_to_remote(Some(r"C:\Other"), &docker_prof).as_deref(),
            Some("/workspace")
        );

        let wsl_prof = HarnessConnectionProfile {
            mode: "wsl".into(),
            wsl_distro: Some("Ubuntu-24.04".into()),
            ..Default::default()
        };
        assert_eq!(
            map_host_cwd_to_remote(Some(r"D:\Projects\ATP"), &wsl_prof).as_deref(),
            Some("/mnt/d/Projects/ATP")
        );
    }

    #[test]
    fn wraps_commands_for_docker_and_wsl_transports() {
        let docker_prof = HarnessConnectionProfile {
            mode: "docker".into(),
            docker_container: Some("agy-iso".into()),
            host_mount_prefix: Some(r"D:\Work".into()),
            container_workdir: Some("/work".into()),
            ..Default::default()
        };
        let (prog, args, cwd, _) = build_transport_command(
            "antigravity",
            &docker_prof,
            "",
            "agy",
            &["acp".into()],
            Some(r"D:\Work\repo"),
        )
        .unwrap();
        assert_eq!(prog, "docker");
        assert_eq!(
            args,
            vec!["exec", "-i", "-w", "/work/repo", "agy-iso", "agy", "acp"]
        );
        assert!(cwd.is_none());

        let wsl_prof = HarnessConnectionProfile {
            mode: "wsl".into(),
            wsl_distro: Some("Ubuntu".into()),
            ..Default::default()
        };
        let (prog, args, _, _) = build_transport_command(
            "codex",
            &wsl_prof,
            "",
            "codex",
            &["app-server".into()],
            Some(r"D:\Work\repo"),
        )
        .unwrap();
        assert_eq!(prog, "wsl.exe");
        assert_eq!(
            args,
            vec![
                "-d",
                "Ubuntu",
                "--cd",
                "/mnt/d/Work/repo",
                "--",
                "codex",
                "app-server"
            ]
        );
    }

    #[test]
    fn normalizes_antigravity_subdir_overrides_to_gemini_root() {
        let prof = HarnessConnectionProfile {
            config_dir: Some(r"D:\Docker\agy\.gemini\antigravity-cli".into()),
            ..Default::default()
        };
        let resolved = resolve_antigravity_gemini_dir(Some(&prof)).unwrap();
        assert_eq!(resolved, PathBuf::from(r"D:\Docker\agy\.gemini"));
    }
}
