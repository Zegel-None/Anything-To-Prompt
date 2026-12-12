//! Compile-time embedded runtime helper extraction (`runtime/gozd.exe` & `runtime/atp-codex-bridge.exe`),
//! legacy bin clutter cleanup, and zero-prompt first-run auto-configuration for single-EXE delivery.

use anyhow::{anyhow, bail, Context, Result};
use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

include!(concat!(env!("OUT_DIR"), "/embedded_runtime.rs"));

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtractOutcome {
    NoEmbeddedPayload,
    AlreadyUpToDate,
    Extracted,
    SkippedLocked,
}

/// Returns `%LOCALAPPDATA%\AnythingToPrompt\bin\runtime`.
pub fn runtime_helpers_dir() -> Option<PathBuf> {
    Some(
        crate::config::AppConfig::local_data_dir()
            .join("bin")
            .join("runtime"),
    )
}

/// Computes lowercase hex SHA-256 of an in-memory byte slice.
pub fn compute_bytes_sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

/// Streams a file on disk to compute lowercase hex SHA-256 without loading huge buffers repeatedly.
pub fn compute_file_sha256_hex(path: &Path) -> Result<String> {
    let mut file = File::open(path).with_context(|| format!("open {} for sha256", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn atomic_replace_runtime_file(src: &Path, dst: &Path) -> Result<()> {
    #[cfg(windows)]
    {
        use crate::win32_util::to_wide;
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::{
            MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
        };
        let src_w = to_wide(&src.to_string_lossy());
        let dst_w = to_wide(&dst.to_string_lossy());
        unsafe {
            MoveFileExW(
                PCWSTR(src_w.as_ptr()),
                PCWSTR(dst_w.as_ptr()),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
            .map_err(|e| anyhow!("MoveFileExW failed: {e}"))?;
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        fs::rename(src, dst).map_err(|e| anyhow!("rename failed: {e}"))
    }
}

/// Decompresses `gz_bytes` to `dest` only when `dest` is missing or its SHA-256 differs from
/// `expected_sha256`. Verifies decompressed integrity before replacing `dest`, and gracefully
/// returns `SkippedLocked` when `dest` is held open by another live process (e.g. Codex Desktop).
pub fn extract_gz_asset_if_needed(
    dest: &Path,
    gz_bytes: &[u8],
    expected_sha256: &str,
) -> Result<ExtractOutcome> {
    let expected = expected_sha256.trim().to_ascii_lowercase();
    if gz_bytes.is_empty() || expected.is_empty() {
        return Ok(ExtractOutcome::NoEmbeddedPayload);
    }
    if dest.is_file() {
        if let Ok(existing_hash) = compute_file_sha256_hex(dest) {
            if existing_hash.eq_ignore_ascii_case(&expected) {
                return Ok(ExtractOutcome::AlreadyUpToDate);
            }
        }
    }

    let parent = dest
        .parent()
        .ok_or_else(|| anyhow!("invalid destination path without parent: {}", dest.display()))?;
    if !parent.exists() {
        fs::create_dir_all(parent)?;
    }

    let file_name = dest
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("runtime.bin");
    static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = parent.join(format!(
        ".{file_name}.tmp.{}.{seq}",
        std::process::id()
    ));
    let _ = fs::remove_file(&tmp);

    let write_and_verify = || -> Result<()> {
        let mut decoder = GzDecoder::new(gz_bytes);
        let mut out = File::create(&tmp)?;
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = decoder.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            out.write_all(&buf[..n])?;
        }
        out.sync_all()?;
        drop(out);

        let actual = format!("{:x}", hasher.finalize());
        if !actual.eq_ignore_ascii_case(&expected) {
            bail!(
                "sha256 mismatch for {}: expected {expected}, got {actual}",
                dest.display()
            );
        }
        Ok(())
    };

    if let Err(e) = write_and_verify() {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }

    match atomic_replace_runtime_file(&tmp, dest) {
        Ok(()) => Ok(ExtractOutcome::Extracted),
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            if dest.is_file() && is_lock_or_sharing_error(&e) {
                log::info!(
                    "[RUNTIME-BUNDLE] {} is busy/locked by another process; keeping existing copy ({e})",
                    dest.display()
                );
                Ok(ExtractOutcome::SkippedLocked)
            } else {
                Err(e)
            }
        }
    }
}

fn is_lock_or_sharing_error(err: &anyhow::Error) -> bool {
    // Win32 ERROR_ACCESS_DENIED (5) and ERROR_SHARING_VIOLATION (32)
    err.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .and_then(|io| io.raw_os_error())
            .is_some_and(|code| code == 5 || code == 32)
    })
}

/// Removes superfluous legacy tools (`goz.exe`, `atp-setup-wizard.exe`, `*.old.*`) from `bin_dir`,
/// and sweeps root-level `gozd.exe` / `atp-codex-bridge.exe` once their `runtime/` counterparts exist.
pub fn cleanup_legacy_bin_clutter(bin_dir: &Path) {
    if !bin_dir.is_dir() {
        return;
    }
    let runtime_dir = bin_dir.join("runtime");

    for legacy_cli in ["goz.exe", "atp-setup-wizard.exe"] {
        let p = bin_dir.join(legacy_cli);
        if p.is_file() {
            let _ = fs::remove_file(&p);
        }
    }

    if runtime_dir.join("gozd.exe").is_file() {
        let old_gozd = bin_dir.join("gozd.exe");
        if old_gozd.is_file() {
            let _ = fs::remove_file(&old_gozd);
        }
    }

    if runtime_dir.join("atp-codex-bridge.exe").is_file() {
        let old_bridge = bin_dir.join("atp-codex-bridge.exe");
        if old_bridge.is_file() {
            let _ = fs::remove_file(&old_bridge);
        }
    }

    if let Ok(entries) = fs::read_dir(bin_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if name.contains(".old.") {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

/// Extracts embedded runtime helpers into `%LOCALAPPDATA%\AnythingToPrompt\bin\runtime\` and
/// cleans up legacy clutter in `%LOCALAPPDATA%\AnythingToPrompt\bin\`.
pub fn ensure_runtime_helpers_extracted() {
    let Some(runtime_dir) = runtime_helpers_dir() else {
        return;
    };
    let Some(bin_dir) = runtime_dir.parent() else {
        return;
    };

    for (name, gz, sha) in [
        (
            "atp-codex-bridge.exe",
            EMBEDDED_CODEX_BRIDGE_GZ,
            EMBEDDED_CODEX_BRIDGE_SHA256,
        ),
        ("gozd.exe", EMBEDDED_GOZD_GZ, EMBEDDED_GOZD_SHA256),
    ] {
        let dest = runtime_dir.join(name);
        match extract_gz_asset_if_needed(&dest, gz, sha) {
            Ok(ExtractOutcome::Extracted) => {
                log::info!("[RUNTIME-BUNDLE] Extracted {} -> {}", name, dest.display());
            }
            Ok(ExtractOutcome::AlreadyUpToDate) | Ok(ExtractOutcome::NoEmbeddedPayload) => {}
            Ok(ExtractOutcome::SkippedLocked) => {}
            Err(e) => {
                log::warn!("[RUNTIME-BUNDLE] Failed to extract {name}: {e}");
            }
        }
    }

    cleanup_legacy_bin_clutter(bin_dir);
}

/// Creates a Start Menu shortcut (`Anything-to-Prompt.lnk`) pointing at `target_exe` silently.
#[cfg(windows)]
pub fn ensure_start_menu_shortcut(target_exe: &Path) -> Result<PathBuf> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    use windows::Win32::System::Threading::CREATE_NO_WINDOW;

    let app_data = dirs::data_dir().ok_or_else(|| anyhow!("APPDATA directory unavailable"))?;
    let programs_dir = app_data
        .join("Microsoft")
        .join("Windows")
        .join("Start Menu")
        .join("Programs");
    if !programs_dir.exists() {
        fs::create_dir_all(&programs_dir)?;
    }
    let lnk_path = programs_dir.join("Anything-to-Prompt.lnk");
    let work_dir = target_exe
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();

    let script = concat!(
        "$ws = New-Object -ComObject WScript.Shell; ",
        "$sc = $ws.CreateShortcut($env:ATP_LNK_PATH); ",
        "$sc.TargetPath = $env:ATP_LNK_TARGET; ",
        "$sc.WorkingDirectory = $env:ATP_LNK_WORKDIR; ",
        "$sc.IconLocation = ($env:ATP_LNK_TARGET + ',0'); ",
        "$sc.Description = 'Anything-to-Prompt'; ",
        "$sc.Save()"
    );
    let status = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", script])
        .env("ATP_LNK_PATH", &lnk_path)
        .env("ATP_LNK_TARGET", target_exe)
        .env("ATP_LNK_WORKDIR", &work_dir)
        .creation_flags(CREATE_NO_WINDOW.0)
        .status()
        .context("launch powershell to create Start Menu shortcut")?;

    if !status.success() {
        bail!("powershell CreateShortcut exited with status {status}");
    }
    Ok(lnk_path)
}

#[cfg(not(windows))]
pub fn ensure_start_menu_shortcut(_target_exe: &Path) -> Result<PathBuf> {
    bail!("Start Menu shortcut creation is Windows-only")
}

/// Selects the best initial Harness from live host availability:
/// prefers running Harnesses first (`antigravity` > `codex` > `claude_code` > `dsh`),
/// falling back to the first installed (`available == true`) Harness in the same order.
pub fn pick_best_initial_harness(items: &[crate::harness::HarnessAvailability]) -> Option<String> {
    const PRIORITY: &[&str] = &["antigravity", "codex", "claude_code", "dsh"];
    for id in PRIORITY {
        if items.iter().any(|it| it.id == *id && it.running) {
            return Some((*id).to_string());
        }
    }
    for id in PRIORITY {
        if items.iter().any(|it| it.id == *id && it.available) {
            return Some((*id).to_string());
        }
    }
    None
}

/// Automatically configures `HKCU\Environment\CODEX_CLI_PATH` to point to `runtime\atp-codex-bridge.exe`
/// when Codex is installed on this host, sync is enabled, the user hasn't disabled the bridge, and
/// no non-ATP custom `CODEX_CLI_PATH` exists. Never kills or restarts a running Codex Desktop instance.
pub fn maybe_auto_enable_codex_bridge(
    sync_external_plugins: bool,
    codex_bridge_user_disabled: bool,
) {
    if !sync_external_plugins || codex_bridge_user_disabled {
        return;
    }
    let codex_installed = crate::harness::local_options::resolve_codex_home()
        .is_some_and(|p| p.is_dir())
        || crate::harness::resolve_codex_exe().is_some();
    if !codex_installed {
        return;
    }
    let Some(bridge_exe) = crate::harness::codex_bridge::resolve_installed_bridge_exe() else {
        return;
    };
    let cur = crate::harness::codex_bridge::read_user_codex_cli_path_env();
    if let Some(conflict) =
        crate::harness::codex_bridge::inspect_user_codex_cli_path_conflict(cur.as_deref())
    {
        log::info!(
            "[RUNTIME-BUNDLE] Skipping automatic CODEX_CLI_PATH setup due to custom user value: {conflict}"
        );
        return;
    }
    let target_str = bridge_exe.to_string_lossy().to_string();
    let already_matches = cur
        .as_deref()
        .is_some_and(|c| c.trim().eq_ignore_ascii_case(target_str.trim()));
    if already_matches {
        return;
    }
    match crate::harness::codex_bridge::set_user_codex_cli_path_env(&bridge_exe) {
        Ok(()) => {
            log::info!(
                "[RUNTIME-BUNDLE] Auto-configured HKCU\\Environment\\CODEX_CLI_PATH -> {}",
                bridge_exe.display()
            );
        }
        Err(e) => {
            log::warn!("[RUNTIME-BUNDLE] Auto-configure CODEX_CLI_PATH skipped: {e}");
        }
    }
}

/// Resolves an extracted runtime helper (`gozd.exe`, `atp-codex-bridge.exe`, etc.) in priority order:
/// 1. `<current_exe_dir>\runtime\<file_name>`
/// 2. `%LOCALAPPDATA%\AnythingToPrompt\bin\runtime\<file_name>`
/// 3. `<current_exe_dir>\<file_name>`
/// 4. `%LOCALAPPDATA%\AnythingToPrompt\bin\<file_name>`
/// 5. `%ProgramFiles%\goz\gozd.exe` (only when `file_name == "gozd.exe"`)
pub fn resolve_runtime_helper(file_name: &str) -> Option<PathBuf> {
    if let Ok(cur) = std::env::current_exe() {
        if let Some(dir) = cur.parent() {
            let runtime_sibling = dir.join("runtime").join(file_name);
            if runtime_sibling.is_file() {
                return Some(runtime_sibling);
            }
        }
    }
    if let Some(runtime_dir) = runtime_helpers_dir() {
        let installed = runtime_dir.join(file_name);
        if installed.is_file() {
            return Some(installed);
        }
    }
    if let Ok(cur) = std::env::current_exe() {
        if let Some(dir) = cur.parent() {
            let sibling = dir.join(file_name);
            if sibling.is_file() {
                return Some(sibling);
            }
        }
    }
    if let Some(local_data) = dirs::data_local_dir() {
        let legacy = local_data
            .join("AnythingToPrompt")
            .join("bin")
            .join(file_name);
        if legacy.is_file() {
            return Some(legacy);
        }
    }
    if file_name.eq_ignore_ascii_case("gozd.exe") {
        if let Some(prog_files) = std::env::var_os("ProgramFiles") {
            let candidate = PathBuf::from(prog_files).join("goz").join("gozd.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Removes the Start Menu shortcut (`Anything-to-Prompt.lnk`) if present.
pub fn remove_start_menu_shortcut() -> Result<()> {
    let Some(app_data) = dirs::data_dir() else {
        return Ok(());
    };
    let lnk_path = app_data
        .join("Microsoft")
        .join("Windows")
        .join("Start Menu")
        .join("Programs")
        .join("Anything-to-Prompt.lnk");
    if lnk_path.exists() {
        fs::remove_file(&lnk_path)?;
    }
    Ok(())
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct UninstallReport {
    pub codex_env_cleared: bool,
    pub autostart_removed: bool,
    pub shortcut_removed: bool,
    pub dsh_bundle_removed: bool,
    pub external_plugins: crate::harness_sync::ExternalSyncPluginStatus,
}

/// Removes ATP-owned registrations cleanly (user `CODEX_CLI_PATH` if pointing to ATP bridge,
/// autostart entries, Start Menu shortcut, external Harness plugins/sidecar entry, and staged
/// DSH standalone bundle under `%LOCALAPPDATA%\AnythingToPrompt\dsh-bundles\anything-to-prompt`).
/// Never writes inside `~/.dsh/profiles/web/`.
pub fn uninstall_all() -> UninstallReport {
    let codex_env_cleared = if crate::harness::codex_bridge::read_user_codex_cli_path_env()
        .as_deref()
        .is_some_and(crate::harness::codex_bridge::is_atp_bridge_cli_path)
    {
        crate::harness::codex_bridge::clear_user_codex_cli_path_env().is_ok()
    } else {
        false
    };

    let autostart_removed = crate::tray::apply_autostart_setting(false).is_ok();
    let shortcut_removed = remove_start_menu_shortcut().is_ok();

    let dsh_bundle_removed = if let Some(local_data) = dirs::data_local_dir() {
        let bundle_dir = local_data
            .join("AnythingToPrompt")
            .join("dsh-bundles")
            .join("anything-to-prompt");
        if bundle_dir.exists() {
            fs::remove_dir_all(&bundle_dir).is_ok()
        } else {
            true
        }
    } else {
        false
    };

    let external_plugins = crate::harness_sync::apply_external_sync_plugins(false);
    if let Some(home) = dirs::home_dir() {
        crate::harness_sync::remove_antigravity_sidecar_entry(&home);
    }

    UninstallReport {
        codex_env_cleared,
        autostart_removed,
        shortcut_removed,
        dsh_bundle_removed,
        external_plugins,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::HarnessAvailability;
    use flate2::write::GzEncoder;
    use flate2::Compression;

    fn make_gz(raw: &[u8]) -> (Vec<u8>, String) {
        let mut enc = GzEncoder::new(Vec::new(), Compression::best());
        enc.write_all(raw).unwrap();
        let gz = enc.finish().unwrap();
        let sha = compute_bytes_sha256_hex(raw);
        (gz, sha)
    }

    fn make_avail(id: &str, available: bool, running: bool) -> HarnessAvailability {
        HarnessAvailability {
            id: id.to_string(),
            label: id.to_string(),
            subtitle: String::new(),
            available,
            running,
            exe_path: None,
            sync_note: String::new(),
            model_label: String::new(),
            effort_label: String::new(),
            access_label: String::new(),
            provider_kind: "native".to_string(),
            accent: String::new(),
            badge: String::new(),
            custom: false,
            command: String::new(),
            args: Vec::new(),
        }
    }

    #[test]
    fn extract_gz_asset_is_idempotent_and_rejects_bad_hash() {
        let tmp = std::env::temp_dir().join(format!(
            "atp-runtime-bundle-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        let dest = tmp.join("runtime").join("gozd.exe");
        let payload = b"MZ-fake-gozd-binary-content-v1";
        let (gz, sha) = make_gz(payload);

        // Empty payload -> NoEmbeddedPayload
        assert_eq!(
            extract_gz_asset_if_needed(&dest, &[], &sha).unwrap(),
            ExtractOutcome::NoEmbeddedPayload
        );
        assert!(!dest.exists());

        // First extraction writes verified bytes
        assert_eq!(
            extract_gz_asset_if_needed(&dest, &gz, &sha).unwrap(),
            ExtractOutcome::Extracted
        );
        assert_eq!(fs::read(&dest).unwrap(), payload);

        // Second extraction skips disk write via matching SHA-256
        assert_eq!(
            extract_gz_asset_if_needed(&dest, &gz, &sha).unwrap(),
            ExtractOutcome::AlreadyUpToDate
        );

        // Corrupted expected SHA-256 fails cleanly and leaves no temp file
        let bad_dest = tmp.join("runtime").join("bad.exe");
        let err = extract_gz_asset_if_needed(
            &bad_dest,
            &gz,
            "0000000000000000000000000000000000000000000000000000000000000000",
        );
        assert!(err.is_err());
        assert!(!bad_dest.exists());
        let leftovers: Vec<_> = fs::read_dir(tmp.join("runtime"))
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
            .collect();
        assert!(leftovers.is_empty());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn cleanup_legacy_bin_clutter_only_removes_duplicates_when_runtime_ready() {
        let tmp = std::env::temp_dir().join(format!(
            "atp-runtime-cleanup-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        fs::write(tmp.join("anything-to-prompt.exe"), b"main").unwrap();
        fs::write(tmp.join("goz.exe"), b"cli").unwrap();
        fs::write(tmp.join("atp-setup-wizard.exe"), b"wizard").unwrap();
        fs::write(tmp.join("gozd.exe"), b"old-gozd").unwrap();
        fs::write(tmp.join("atp-codex-bridge.exe"), b"old-bridge").unwrap();
        fs::write(tmp.join("atp-codex-bridge.exe.old.1234"), b"stale").unwrap();

        // Before runtime/ exists, keep root gozd.exe and atp-codex-bridge.exe as fallback
        cleanup_legacy_bin_clutter(&tmp);
        assert!(tmp.join("anything-to-prompt.exe").is_file());
        assert!(!tmp.join("goz.exe").exists());
        assert!(!tmp.join("atp-setup-wizard.exe").exists());
        assert!(!tmp.join("atp-codex-bridge.exe.old.1234").exists());
        assert!(tmp.join("gozd.exe").is_file());
        assert!(tmp.join("atp-codex-bridge.exe").is_file());

        // Once runtime/ copies exist, remove root duplicates
        fs::create_dir_all(tmp.join("runtime")).unwrap();
        fs::write(tmp.join("runtime").join("gozd.exe"), b"new-gozd").unwrap();
        fs::write(tmp.join("runtime").join("atp-codex-bridge.exe"), b"new-bridge").unwrap();
        cleanup_legacy_bin_clutter(&tmp);
        assert!(!tmp.join("gozd.exe").exists());
        assert!(!tmp.join("atp-codex-bridge.exe").exists());
        assert!(tmp.join("anything-to-prompt.exe").is_file());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn pick_best_initial_harness_prefers_running_then_available_in_priority_order() {
        let items = vec![
            make_avail("dsh", true, false),
            make_avail("codex", true, true),
            make_avail("antigravity", true, false),
        ];
        assert_eq!(pick_best_initial_harness(&items).as_deref(), Some("codex"));

        let none_running = vec![
            make_avail("dsh", false, false),
            make_avail("claude_code", true, false),
            make_avail("codex", true, false),
        ];
        assert_eq!(
            pick_best_initial_harness(&none_running).as_deref(),
            Some("codex")
        );

        let all_off = vec![make_avail("dsh", false, false)];
        assert_eq!(pick_best_initial_harness(&all_off), None);
    }

    #[test]
    fn is_lock_or_sharing_error_matches_only_win32_sharing_and_access_codes() {
        let err_sharing: anyhow::Error = std::io::Error::from_raw_os_error(32).into();
        let err_access: anyhow::Error = std::io::Error::from_raw_os_error(5).into();
        let err_disk_full: anyhow::Error = std::io::Error::from_raw_os_error(112).into();
        let err_plain = anyhow::anyhow!("sha256 mismatch");

        assert!(is_lock_or_sharing_error(&err_sharing));
        assert!(is_lock_or_sharing_error(&err_access));
        assert!(!is_lock_or_sharing_error(&err_disk_full));
        assert!(!is_lock_or_sharing_error(&err_plain));
    }

    #[test]
    fn resolve_runtime_helper_returns_option_without_panic() {
        let missing = resolve_runtime_helper("__definitely_missing_helper_12345.exe");
        assert!(missing.is_none());
    }
}
