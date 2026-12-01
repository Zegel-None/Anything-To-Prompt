//! Event-driven bridge to Codex Desktop's on-disk state.
//!
//! Codex owns two things ATP has to stay in step with, and both live in `~/.codex` as files:
//!
//! - `state_5.sqlite` plus its `-wal`: the live per-thread `model` / `reasoning_effort` /
//!   approval settings. A change there means the user edited settings inside Codex itself.
//! - `thread-writer-locks/<threadId>.lock`: the single-writer mutex. While a lock is held by the
//!   Codex app, a second app-server cannot resume that thread, so ATP cannot write settings for it.
//!
//! Polling those files would be both wasteful and imprecise, so this module watches them with
//! `ReadDirectoryChangesW`: one handle on `~/.codex` for the database and the global state file,
//! one on the tiny lock directory. Changes are debounced, then pushed to the bar as a lifecycle
//! event so the frontend can re-read exactly once. Nothing here runs on a timer.

use std::ffi::OsString;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadDirectoryChangesW, FILE_ACTION_ADDED, FILE_ACTION_MODIFIED,
    FILE_ACTION_REMOVED, FILE_ACTION_RENAMED_NEW_NAME, FILE_ACTION_RENAMED_OLD_NAME,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_FILE_NAME,
    FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::Foundation::GENERIC_READ;
use tauri::Manager;

/// What changed, so the frontend knows whether it needs to re-read settings, the catalog, or both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodexChange {
    /// `state_5.sqlite` / `-wal` changed: per-thread settings may differ now.
    Settings,
    /// `.codex-global-state.json` changed: workspace/thread assignment may differ now.
    Catalog,
    /// Something in `thread-writer-locks` changed: a thread may have become writable.
    WriterLocks,
}

static CHANGE_TX: OnceLock<Sender<CodexChange>> = OnceLock::new();
static WATCHER_STARTED: AtomicBool = AtomicBool::new(false);
static APP_HANDLE: OnceLock<tauri::AppHandle> = OnceLock::new();

/// Starts the watchers once. Safe to call repeatedly.
pub fn start_codex_state_watcher(app: tauri::AppHandle) {
    if WATCHER_STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    let _ = APP_HANDLE.set(app);
    let Some(codex_dir) = resolve_codex_dir() else {
        log::info!("[CODEX-WATCH] codex home not found; watcher disabled");
        return;
    };
    let (tx, rx) = channel::<CodexChange>();
    if CHANGE_TX.set(tx.clone()).is_err() {
        return;
    }

    log::info!(
        "[CODEX-WATCH] watcher starting on {}",
        codex_dir.display()
    );
    spawn_dir_watcher(codex_dir.clone(), tx.clone(), DirKind::Root);
    let lock_dir = codex_dir.join("thread-writer-locks");
    if lock_dir.is_dir() {
        log::info!("[CODEX-WATCH] lock dir watched: {}", lock_dir.display());
        spawn_dir_watcher(lock_dir, tx.clone(), DirKind::Locks);
    } else {
        // The directory is created on first use; watch it once it exists rather than spinning.
        log::info!("[CODEX-WATCH] thread-writer-locks missing yet; lock events inactive");
    }

    std::thread::spawn(move || {
        // Debounce: a single turn touches the WAL dozens of times. Coalesce bursts into one event
        // so the frontend re-reads once per burst instead of once per write.
        const QUIET: Duration = Duration::from_millis(220);
        let mut pending: Option<(CodexChange, Instant)> = None;
        loop {
            match rx.recv_timeout(Duration::from_millis(120)) {
                Ok(change) => {
                    let merged = match (pending, change) {
                        (Some((prev, _)), next) if prev == next => prev,
                        (Some((prev, _)), CodexChange::Settings) => prev,
                        _ => change,
                    };
                    pending = Some((merged, Instant::now()));
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    if let Some((change, at)) = pending {
                        if at.elapsed() >= QUIET {
                            pending = None;
                            emit_change(change);
                        }
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }
    });
}

fn emit_change(change: CodexChange) {
    let reason = match change {
        CodexChange::Settings => "settings",
        CodexChange::Catalog => "catalog",
        CodexChange::WriterLocks => "writer-locks",
    };
    log::info!("[CODEX-WATCH] change reason={reason}");
    if let Some(app) = APP_HANDLE.get() {
        if let Some(bar) = app.get_webview_window("bar") {
            crate::window::push_bar_lifecycle(
                &bar,
                "codex-state-changed",
                serde_json::json!({ "reason": reason }),
            );
        }
    }
    if change == CodexChange::WriterLocks {
        crate::flush_pending_codex_settings();
    }
}

fn resolve_codex_dir() -> Option<PathBuf> {
    let dir = crate::harness::env::profile_for("codex");
    crate::harness::env::resolve_codex_home(Some(&dir))
}

enum DirKind {
    Root,
    Locks,
}

fn spawn_dir_watcher(dir: PathBuf, tx: Sender<CodexChange>, kind: DirKind) {
    std::thread::spawn(move || {
        let mut buf = vec![0u8; 16 * 1024];
        loop {
            let Some(handle) = open_dir_handle(&dir) else {
                std::thread::sleep(Duration::from_secs(30));
                continue;
            };
            loop {
                let mut returned = 0u32;
                let ok = unsafe {
                    ReadDirectoryChangesW(
                        handle,
                        buf.as_mut_ptr() as *mut _,
                        buf.len() as u32,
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
                    log::warn!(
                        "[CODEX-WATCH] ReadDirectoryChangesW stopped on {}: {:?} returned={returned}",
                        dir.display(),
                        unsafe { windows::Win32::Foundation::GetLastError() }
                    );
                    break;
                }
                for change in classify_notifications(&buf[..returned as usize], &kind) {
                    let _ = tx.send(change);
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
    let wide: Vec<u16> = OsString::from(dir.as_os_str())
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // A directory is opened for watching with FILE_LIST_DIRECTORY, not GENERIC_READ: the latter
    // opens the directory but leaves ReadDirectoryChangesW failing on it.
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
        other => {
            log::warn!(
                "[CODEX-WATCH] cannot open {} for watching: {:?} last_error={:?}",
                dir.display(),
                other.map(|_| "invalid handle").map_err(|e| e.code().0),
                unsafe { windows::Win32::Foundation::GetLastError() }
            );
            None
        }
    }
}

/// Walks the `FILE_NOTIFY_INFORMATION` chain and maps file names to the change class we care about.
fn classify_notifications(buf: &[u8], kind: &DirKind) -> Vec<CodexChange> {
    let mut out = Vec::new();
    let mut offset = 0usize;
    while offset + 12 <= buf.len() {
        // FILE_NOTIFY_INFORMATION layout: NextEntryOffset @0, Action @4, FileNameLength @8,
        // FileName @12. Reading Action from offset 0 makes every action code mismatch, so events
        // are dropped silently - which looks exactly like "the watcher never fires".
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
        let name_end = (name_start + name_len).min(buf.len());
        if name_end > name_start {
            let units: Vec<u16> = buf[name_start..name_end]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            let name = String::from_utf16_lossy(&units);
            if matches!(
                action,
                a if a == FILE_ACTION_ADDED.0
                    || a == FILE_ACTION_MODIFIED.0
                    || a == FILE_ACTION_REMOVED.0
                    || a == FILE_ACTION_RENAMED_NEW_NAME.0
                    || a == FILE_ACTION_RENAMED_OLD_NAME.0
            ) {
                match kind {
                    DirKind::Locks => {
                        if name.ends_with(".lock") && !out.contains(&CodexChange::WriterLocks) {
                            out.push(CodexChange::WriterLocks);
                        }
                    }
                    DirKind::Root => {
                        // Ignore the churn in tmp/logs dirs: only the two files ATP reads matter.
                        if name.starts_with("state_5.sqlite") {
                            if !out.contains(&CodexChange::Settings) {
                                out.push(CodexChange::Settings);
                            }
                        } else if name.starts_with(".codex-global-state.json") {
                            if !out.contains(&CodexChange::Catalog) {
                                out.push(CodexChange::Catalog);
                            }
                        }
                    }
                }
            }
        }
        if next == 0 {
            break;
        }
        offset += next;
    }
    out
}
