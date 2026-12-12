//! Event-driven bridge to local Antigravity Desktop & CLI on-disk state.
//!
//! Watches four directories under `~/.gemini` using Win32 `ReadDirectoryChangesW` (zero polling):
//! - `~/.gemini/antigravity`: `conversation_summaries.db*` (catalog) & `antigravity_state.pbtxt` (settings)
//! - `~/.gemini/antigravity/annotations`: `<convId>.pbtxt` (per-conversation permission_preset / plan_execute)
//! - `~/.gemini/config/projects`: `*.json` (workspace creation / deletion / edits)
//! - `~/.gemini/antigravity-cli`: `settings.json` (model / reasoningEffort / approvalMode defaults)
//!
//! Changes are debounced in 220ms bursts and pushed via `antigravity-state-changed` lifecycle events
//! with self-writeback echo suppression so ATP edits never trigger redundant reload loops.

use std::ffi::OsString;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tauri::Manager;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadDirectoryChangesW, FILE_ACTION_ADDED, FILE_ACTION_MODIFIED,
    FILE_ACTION_REMOVED, FILE_ACTION_RENAMED_NEW_NAME, FILE_ACTION_RENAMED_OLD_NAME,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_FILE_NAME,
    FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, OPEN_EXISTING,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgChange {
    Catalog,
    Projects,
    Settings,
    Annotations(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AgWatchDir {
    AntigravityRoot,
    Annotations,
    ConfigProjects,
    CliDir,
}

const WATCH_BUF_BYTES: usize = 16 * 1024;
const WATCH_BUF_WORDS: usize = WATCH_BUF_BYTES / std::mem::size_of::<u32>();
const WATCH_EVENT_QUEUE_CAP: usize = 256;

static WATCHER_STARTED: AtomicBool = AtomicBool::new(false);
static APP_HANDLE: OnceLock<tauri::AppHandle> = OnceLock::new();

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn start_antigravity_state_watcher(app: tauri::AppHandle) {
    if WATCHER_STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    let _ = APP_HANDLE.set(app);
    let Some(gemini_dir) = crate::harness::resolve_antigravity_gemini_dir() else {
        log::info!("[AG-WATCH] .gemini home not found; watcher disabled");
        return;
    };

    let (tx, rx) = sync_channel::<AgChange>(WATCH_EVENT_QUEUE_CAP);
    let targets = [
        (gemini_dir.join("antigravity"), AgWatchDir::AntigravityRoot),
        (
            gemini_dir.join("antigravity").join("annotations"),
            AgWatchDir::Annotations,
        ),
        (
            gemini_dir.join("config").join("projects"),
            AgWatchDir::ConfigProjects,
        ),
        (gemini_dir.join("antigravity-cli"), AgWatchDir::CliDir),
    ];

    for (dir, kind) in targets {
        if dir.is_dir() {
            log::info!("[AG-WATCH] watching {}", dir.display());
        } else {
            log::info!("[AG-WATCH] waiting for {}", dir.display());
        }
        spawn_dir_watcher(dir, tx.clone(), kind);
    }

    std::thread::spawn(move || {
        const QUIET: Duration = Duration::from_millis(220);
        const CATALOG_COOLDOWN: Duration = Duration::from_millis(1500);
        let mut last_catalog_emit: Option<Instant> = None;
        let mut pending_catalog: Option<Instant> = None;
        let mut pending_projects: Option<Instant> = None;
        let mut pending_settings: Option<Instant> = None;
        let mut pending_annotations: Option<(String, Instant)> = None;
        loop {
            match rx.recv_timeout(Duration::from_millis(120)) {
                Ok(change) => {
                    let now = Instant::now();
                    match change {
                        AgChange::Catalog => {
                            pending_catalog = Some(now);
                        }
                        AgChange::Projects => {
                            pending_projects = Some(now);
                        }
                        AgChange::Settings => {
                            pending_settings = Some(now);
                        }
                        AgChange::Annotations(sid) => {
                            pending_annotations = Some((sid, now));
                        }
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    // Always emit Settings / Annotations / Projects promptly (~220ms), never overwriting each other or blocked by Catalog cooldown
                    if let Some((sid, at)) = pending_annotations.take() {
                        if at.elapsed() >= QUIET {
                            emit_change(AgChange::Annotations(sid));
                        } else {
                            pending_annotations = Some((sid, at));
                        }
                    }
                    if let Some(at) = pending_settings {
                        if at.elapsed() >= QUIET {
                            pending_settings = None;
                            emit_change(AgChange::Settings);
                        }
                    }
                    if let Some(at) = pending_projects {
                        if at.elapsed() >= QUIET {
                            pending_projects = None;
                            emit_change(AgChange::Projects);
                        }
                    }
                    if let Some(at) = pending_catalog {
                        let cooldown_ready = last_catalog_emit
                            .is_none_or(|last| last.elapsed() >= CATALOG_COOLDOWN);
                        if at.elapsed() >= QUIET && cooldown_ready {
                            pending_catalog = None;
                            last_catalog_emit = Some(Instant::now());
                            emit_change(AgChange::Catalog);
                        }
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }
    });
}

fn emit_change(change: AgChange) {
    let (reason, session_id): (&str, Option<String>) = match change {
        AgChange::Catalog | AgChange::Projects => ("catalog", None),
        AgChange::Settings => ("settings", None),
        AgChange::Annotations(sid) => ("annotations", Some(sid)),
    };
    log::info!(
        "[AG-WATCH] change reason={reason} session_id={:?}",
        session_id
    );
    if let Some(app) = APP_HANDLE.get() {
        if let Some(bar) = app.get_webview_window("bar") {
            crate::window::push_bar_lifecycle(
                &bar,
                "antigravity-state-changed",
                serde_json::json!({
                    "reason": reason,
                    "sessionId": session_id,
                }),
            );
        }
    }
}

fn spawn_dir_watcher(dir: PathBuf, tx: SyncSender<AgChange>, kind: AgWatchDir) {
    std::thread::spawn(move || {
        // DWORD-aligned buffer as required by Win32 ReadDirectoryChangesW.
        let mut buf = vec![0u32; WATCH_BUF_WORDS];
        loop {
            let Some(handle) = open_dir_handle(&dir) else {
                std::thread::sleep(Duration::from_secs(20));
                continue;
            };
            loop {
                let mut returned = 0u32;
                let ok = unsafe {
                    ReadDirectoryChangesW(
                        handle,
                        buf.as_mut_ptr() as *mut _,
                        WATCH_BUF_BYTES as u32,
                        false,
                        FILE_NOTIFY_CHANGE_FILE_NAME
                            | FILE_NOTIFY_CHANGE_LAST_WRITE
                            | FILE_NOTIFY_CHANGE_SIZE,
                        Some(&mut returned),
                        None,
                        None,
                    )
                };
                if ok.is_err() || returned == 0 {
                    break;
                }
                let valid_bytes = (returned as usize).min(WATCH_BUF_BYTES);
                let bytes = unsafe {
                    std::slice::from_raw_parts(buf.as_ptr() as *const u8, valid_bytes)
                };
                let recent_writeback =
                    now_ms().saturating_sub(crate::harness::last_antigravity_writeback_ms()) < 900;
                for change in classify_notifications(bytes, kind, recent_writeback) {
                    let _ = tx.try_send(change);
                }
            }
            unsafe {
                let _ = CloseHandle(handle);
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    });
}

fn open_dir_handle(dir: &Path) -> Option<HANDLE> {
    if !dir.is_dir() {
        return None;
    }
    let wide: Vec<u16> = OsString::from(dir.as_os_str())
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let handle = unsafe {
        CreateFileW(
            PCWSTR(wide.as_ptr()),
            FILE_LIST_DIRECTORY.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        )
    };
    match handle {
        Ok(h) if h != INVALID_HANDLE_VALUE => Some(h),
        _ => None,
    }
}

fn classify_file_event(name: &str, kind: AgWatchDir, recent_writeback: bool) -> Option<AgChange> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.ends_with(".tmp") {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    match kind {
        AgWatchDir::AntigravityRoot => {
            if lower.starts_with("conversation_summaries.db") {
                Some(AgChange::Catalog)
            } else if lower == "antigravity_state.pbtxt" {
                Some(AgChange::Settings)
            } else {
                None
            }
        }
        AgWatchDir::Annotations => {
            if let Some(stem) = lower.strip_suffix(".pbtxt") {
                if !stem.is_empty() {
                    return Some(AgChange::Annotations(trimmed[..trimmed.len() - 6].to_string()));
                }
            }
            None
        }
        AgWatchDir::ConfigProjects => {
            if lower.ends_with(".json") {
                Some(AgChange::Projects)
            } else {
                None
            }
        }
        AgWatchDir::CliDir => {
            if lower == "settings.json" && !recent_writeback {
                Some(AgChange::Settings)
            } else {
                None
            }
        }
    }
}

fn classify_notifications(
    buf: &[u8],
    kind: AgWatchDir,
    recent_writeback: bool,
) -> Vec<AgChange> {
    let mut out = Vec::new();
    let mut offset = 0usize;
    while offset + 12 <= buf.len() {
        let next = u32::from_le_bytes([
            buf[offset],
            buf[offset + 1],
            buf[offset + 2],
            buf[offset + 3],
        ]) as usize;
        let action = u32::from_le_bytes([
            buf[offset + 4],
            buf[offset + 5],
            buf[offset + 6],
            buf[offset + 7],
        ]);
        let name_len = u32::from_le_bytes([
            buf[offset + 8],
            buf[offset + 9],
            buf[offset + 10],
            buf[offset + 11],
        ]) as usize;
        let name_start = offset + 12;
        let entry_limit = if next >= 12 {
            offset.saturating_add(next).min(buf.len())
        } else {
            buf.len()
        };
        let name_end = name_start.saturating_add(name_len).min(entry_limit);
        if name_end > name_start {
            let even_end = name_start + ((name_end - name_start) & !1);
            let mut units = Vec::with_capacity((even_end - name_start) / 2);
            let mut i = name_start;
            while i + 1 < even_end {
                units.push(u16::from_le_bytes([buf[i], buf[i + 1]]));
                i += 2;
            }
            let name = String::from_utf16_lossy(&units);
            if matches!(
                action,
                a if a == FILE_ACTION_ADDED.0
                    || a == FILE_ACTION_MODIFIED.0
                    || a == FILE_ACTION_REMOVED.0
                    || a == FILE_ACTION_RENAMED_NEW_NAME.0
                    || a == FILE_ACTION_RENAMED_OLD_NAME.0
            ) {
                if let Some(ch) = classify_file_event(&name, kind, recent_writeback) {
                    if !out.contains(&ch) {
                        out.push(ch);
                    }
                }
            }
        }
        if next == 0 || next < 12 || !next.is_multiple_of(4) {
            break;
        }
        let Some(next_offset) = offset.checked_add(next) else {
            break;
        };
        if next_offset >= buf.len() {
            break;
        }
        offset = next_offset;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_notify_record(action: u32, file_name: &str) -> Vec<u8> {
        let units: Vec<u16> = file_name.encode_utf16().collect();
        let name_len = (units.len() * 2) as u32;
        let mut buf = Vec::new();
        buf.extend_from_slice(&0u32.to_le_bytes()); // NextEntryOffset
        buf.extend_from_slice(&action.to_le_bytes());
        buf.extend_from_slice(&name_len.to_le_bytes());
        for u in units {
            buf.extend_from_slice(&u.to_le_bytes());
        }
        buf
    }

    #[test]
    fn classifies_antigravity_watch_events_and_suppresses_cli_echo() {
        let db_buf = encode_notify_record(FILE_ACTION_MODIFIED.0, "conversation_summaries.db-wal");
        assert_eq!(
            classify_notifications(&db_buf, AgWatchDir::AntigravityRoot, false),
            vec![AgChange::Catalog]
        );

        let anno_buf = encode_notify_record(FILE_ACTION_MODIFIED.0, "b4f2f79a-test.pbtxt");
        assert_eq!(
            classify_notifications(&anno_buf, AgWatchDir::Annotations, false),
            vec![AgChange::Annotations("b4f2f79a-test".to_string())]
        );

        let proj_buf = encode_notify_record(FILE_ACTION_ADDED.0, "4a1ef3c5.json");
        assert_eq!(
            classify_notifications(&proj_buf, AgWatchDir::ConfigProjects, false),
            vec![AgChange::Projects]
        );

        let cli_buf = encode_notify_record(FILE_ACTION_MODIFIED.0, "settings.json");
        assert_eq!(
            classify_notifications(&cli_buf, AgWatchDir::CliDir, false),
            vec![AgChange::Settings]
        );
        assert!(
            classify_notifications(&cli_buf, AgWatchDir::CliDir, true).is_empty(),
            "self-writeback within echo window must be suppressed"
        );
    }

    #[test]
    fn rs06_aligned_buffer_and_malformed_notify_bounds_guards() {
        let aligned = vec![0u32; WATCH_BUF_WORDS];
        assert_eq!(aligned.len() * std::mem::size_of::<u32>(), WATCH_BUF_BYTES);
        assert!((aligned.as_ptr() as usize).is_multiple_of(4));

        for (bad_next, bad_name_len, expected) in [
            (4u32, 32u32, vec![AgChange::Settings]),
            (14u32, 32u32, Vec::new()),
            (u32::MAX, u32::MAX, vec![AgChange::Settings]),
            (0u32, u32::MAX, vec![AgChange::Settings]),
        ] {
            let mut malformed = Vec::new();
            malformed.extend_from_slice(&bad_next.to_le_bytes());
            malformed.extend_from_slice(&FILE_ACTION_MODIFIED.0.to_le_bytes());
            malformed.extend_from_slice(&bad_name_len.to_le_bytes());
            for u in "settings.json".encode_utf16() {
                malformed.extend_from_slice(&u.to_le_bytes());
            }
            assert_eq!(
                classify_notifications(&malformed, AgWatchDir::CliDir, false),
                expected
            );
        }
    }
}
