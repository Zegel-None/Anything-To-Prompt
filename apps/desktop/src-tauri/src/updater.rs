use crate::config::AppConfig;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

pub const GITHUB_LATEST_RELEASE_API: &str =
    "https://api.github.com/repos/Zegel-None/Anything-To-Prompt/releases/latest";
pub const GITHUB_RELEASES_PAGE: &str =
    "https://github.com/Zegel-None/Anything-To-Prompt/releases";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheckStatus {
    pub current_version: String,
    pub latest_version: Option<String>,
    pub has_update: bool,
    pub checking: bool,
    pub release_url: String,
    pub download_url: Option<String>,
    pub release_notes: String,
    pub checked_at_ms: u64,
    pub error: Option<String>,
}

impl Default for UpdateCheckStatus {
    fn default() -> Self {
        Self {
            current_version: env!("CARGO_PKG_VERSION").to_string(),
            latest_version: None,
            has_update: false,
            checking: false,
            release_url: GITHUB_RELEASES_PAGE.to_string(),
            download_url: None,
            release_notes: String::new(),
            checked_at_ms: 0,
            error: None,
        }
    }
}

static LAST_UPDATE_STATUS: Mutex<Option<UpdateCheckStatus>> = Mutex::new(None);

pub fn get_cached_status() -> UpdateCheckStatus {
    LAST_UPDATE_STATUS
        .lock()
        .ok()
        .and_then(|g| g.clone())
        .unwrap_or_default()
}

fn save_cached_status(status: &UpdateCheckStatus) {
    if let Ok(mut g) = LAST_UPDATE_STATUS.lock() {
        *g = Some(status.clone());
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Parses a SemVer string like `"v0.18.2"` or `"0.18.0-beta.1"` into `(major, minor, patch, is_prerelease)`.
pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64, bool)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    if trimmed.is_empty() {
        return None;
    }
    let (core, is_pre) = match trimmed.split_once('-') {
        Some((c, _)) => (c, true),
        None => (trimmed, false),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch, is_pre))
}

/// Returns `true` strictly when `candidate` is a newer release than `current`.
pub fn is_newer_version(candidate: &str, current: &str) -> bool {
    let Some((c_maj, c_min, c_pat, c_pre)) = parse_semver(candidate) else {
        return false;
    };
    let Some((cur_maj, cur_min, cur_pat, cur_pre)) = parse_semver(current) else {
        return false;
    };
    let cmp = (c_maj, c_min, c_pat).cmp(&(cur_maj, cur_min, cur_pat));
    match cmp {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        // Stable release beats prerelease of the same version number
        std::cmp::Ordering::Equal => cur_pre && !c_pre,
    }
}

#[derive(Debug, Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    html_url: Option<String>,
    body: Option<String>,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

/// Queries GitHub Releases API synchronously (intended for background thread / `spawn_blocking`).
pub fn check_for_updates_blocking() -> UpdateCheckStatus {
    let current = env!("CARGO_PKG_VERSION").to_string();
    let mut in_progress = get_cached_status();
    in_progress.checking = true;
    in_progress.error = None;
    save_cached_status(&in_progress);

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(5))
        .timeout_read(Duration::from_secs(8))
        .build();

    let result = agent
        .get(GITHUB_LATEST_RELEASE_API)
        .set("Accept", "application/vnd.github+json")
        .set("User-Agent", &format!("Anything-to-Prompt/{current}"))
        .call();

    let status = match result {
        Ok(resp) => match resp.into_json::<GithubRelease>() {
            Ok(rel) => {
                let latest = rel.tag_name.trim().to_string();
                let has_update = is_newer_version(&latest, &current);
                let download_url = rel
                    .assets
                    .iter()
                    .find(|a| {
                        let lower = a.name.to_ascii_lowercase();
                        lower.ends_with(".exe") && lower.contains("anything-to-prompt")
                    })
                    .or_else(|| {
                        rel.assets
                            .iter()
                            .find(|a| a.name.to_ascii_lowercase().ends_with(".exe"))
                    })
                    .map(|a| a.browser_download_url.clone());
                let release_notes = rel
                    .body
                    .unwrap_or_default()
                    .trim()
                    .chars()
                    .take(1600)
                    .collect();
                UpdateCheckStatus {
                    current_version: current,
                    latest_version: Some(latest),
                    has_update,
                    checking: false,
                    release_url: rel
                        .html_url
                        .filter(|u| !u.trim().is_empty())
                        .unwrap_or_else(|| GITHUB_RELEASES_PAGE.to_string()),
                    download_url,
                    release_notes,
                    checked_at_ms: now_ms(),
                    error: None,
                }
            }
            Err(err) => UpdateCheckStatus {
                current_version: current,
                latest_version: in_progress.latest_version,
                has_update: in_progress.has_update,
                checking: false,
                release_url: in_progress.release_url,
                download_url: in_progress.download_url,
                release_notes: in_progress.release_notes,
                checked_at_ms: now_ms(),
                error: Some(format!("解析版本信息失败：{err}")),
            },
        },
        Err(err) => UpdateCheckStatus {
            current_version: current,
            latest_version: in_progress.latest_version,
            has_update: in_progress.has_update,
            checking: false,
            release_url: in_progress.release_url,
            download_url: in_progress.download_url,
            release_notes: in_progress.release_notes,
            checked_at_ms: now_ms(),
            error: Some(format!("检查更新失败（网络不可达或超时）：{err}")),
        },
    };

    save_cached_status(&status);
    status
}

/// Opens the GitHub Release page in the user's default browser.
pub fn open_release_page(url: Option<&str>) {
    let target = url
        .map(str::trim)
        .filter(|u| u.starts_with("https://"))
        .unwrap_or(GITHUB_RELEASES_PAGE);
    let _ = Command::new("cmd.exe")
        .args(["/C", "start", "", target])
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn();
}

/// Downloads the single-file `.exe` asset from GitHub Release, verifies PE/MZ magic and size,
/// and stages a self-replacing launcher script that swaps the binary once current PID exits.
pub fn download_and_stage_update_exe(download_url: &str) -> Result<PathBuf, String> {
    if !download_url.starts_with("https://") {
        return Err("仅允许从 HTTPS 官方发布地址下载更新".to_string());
    }
    let updates_dir = AppConfig::local_data_dir().join("updates");
    fs::create_dir_all(&updates_dir).map_err(|e| format!("创建更新目录失败：{e}"))?;
    let staged_exe = updates_dir.join("anything-to-prompt-new.exe");

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(120))
        .build();
    let resp = agent
        .get(download_url)
        .set("User-Agent", &format!("Anything-to-Prompt/{}", env!("CARGO_PKG_VERSION")))
        .call()
        .map_err(|e| format!("下载更新包失败：{e}"))?;

    let mut reader = resp.into_reader();
    let mut file = fs::File::create(&staged_exe).map_err(|e| format!("写入更新包失败：{e}"))?;
    let mut buf = [0u8; 64 * 1024];
    let mut total: u64 = 0;
    let mut magic = [0u8; 2];
    loop {
        let n = std::io::Read::read(&mut reader, &mut buf)
            .map_err(|e| format!("读取下载流失败：{e}"))?;
        if n == 0 {
            break;
        }
        if total == 0 && n >= 2 {
            magic = [buf[0], buf[1]];
        }
        file.write_all(&buf[..n])
            .map_err(|e| format!("保存下载文件失败：{e}"))?;
        total += n as u64;
    }
    drop(file);

    // Sanity-check: PE executable header "MZ" and at least 5 MB for single-file Tauri binary
    if &magic != b"MZ" || total < 5 * 1024 * 1024 {
        let _ = fs::remove_file(&staged_exe);
        return Err(format!("下载的安装包校验未通过（大小 {total} 字节）"));
    }

    let current_exe = std::env::current_exe().map_err(|e| format!("无法获取当前程序路径：{e}"))?;
    let pid = std::process::id();
    let script_path = updates_dir.join("apply-update.ps1");
    let staged_s = staged_exe.to_string_lossy().replace('\'', "''");
    let target_s = current_exe.to_string_lossy().replace('\'', "''");
    let script = format!(
        r#"$ErrorActionPreference = 'SilentlyContinue'
for ($i = 0; $i -lt 40; $i++) {{
  if (-not (Get-Process -Id {pid} -ErrorAction SilentlyContinue)) {{ break }}
  Start-Sleep -Milliseconds 250
}}
Start-Sleep -Milliseconds 300
Move-Item -LiteralPath '{staged_s}' -Destination '{target_s}' -Force
Start-Process -FilePath '{target_s}'
"#
    );
    fs::write(&script_path, script.as_bytes()).map_err(|e| format!("写入更新脚本失败：{e}"))?;

    Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-WindowStyle",
            "Hidden",
            "-File",
            &script_path.to_string_lossy(),
        ])
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn()
        .map_err(|e| format!("启动更新替换脚本失败：{e}"))?;

    Ok(staged_exe)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_handles_v_prefix_and_prerelease() {
        assert!(is_newer_version("v0.18.0", "0.17.0"));
        assert!(is_newer_version("0.17.1", "0.17.0"));
        assert!(is_newer_version("v1.0.0", "0.99.99"));
        assert!(!is_newer_version("v0.17.0", "0.17.0"));
        assert!(!is_newer_version("v0.16.9", "0.17.0"));
        assert!(is_newer_version("0.18.0", "0.18.0-beta.1"));
        assert!(!is_newer_version("0.18.0-beta.1", "0.18.0"));
        assert!(!is_newer_version("invalid", "0.17.0"));
    }
}
