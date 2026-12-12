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
use std::sync::mpsc::{sync_channel, SyncSender};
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

const WATCH_BUF_BYTES: usize = 16 * 1024;
const WATCH_BUF_WORDS: usize = WATCH_BUF_BYTES / std::mem::size_of::<u32>();
const WATCH_EVENT_QUEUE_CAP: usize = 256;

static WATCHER_STARTED: AtomicBool = AtomicBool::new(false);
static APP_HANDLE: OnceLock<tauri::AppHandle> = OnceLock::new();
static FLUSH_IN_FLIGHT: AtomicBool = AtomicBool::new(false);
static FLUSH_RERUN_NEEDED: AtomicBool = AtomicBool::new(false);

fn missing_dir_retry_delay(attempt: u32) -> Duration {
    match attempt {
        0 => Duration::from_secs(5),
        1 => Duration::from_secs(10),
        _ => Duration::from_secs(20),
    }
}

fn schedule_pending_codex_flush() {
    // Dekker store-load ordering (SeqCst): mark rerun BEFORE checking in-flight, and worker
    // clears in-flight BEFORE re-checking rerun so a trailing flush can never be dropped.
    FLUSH_RERUN_NEEDED.store(true, Ordering::SeqCst);
    if FLUSH_IN_FLIGHT.swap(true, Ordering::SeqCst) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("atp-codex-flush".into())
        .spawn(|| loop {
            while FLUSH_RERUN_NEEDED.swap(false, Ordering::SeqCst) {
                crate::flush_pending_codex_settings();
            }
            FLUSH_IN_FLIGHT.store(false, Ordering::SeqCst);
            if FLUSH_RERUN_NEEDED.load(Ordering::SeqCst)
                && !FLUSH_IN_FLIGHT.swap(true, Ordering::SeqCst)
            {
                continue;
            }
            break;
        });
    if spawned.is_err() {
        FLUSH_IN_FLIGHT.store(false, Ordering::SeqCst);
    }
}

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
    let (tx, rx) = sync_channel::<CodexChange>(WATCH_EVENT_QUEUE_CAP);

    log::info!(
        "[CODEX-WATCH] watcher starting on {}",
        codex_dir.display()
    );
    spawn_dir_watcher(codex_dir.clone(), tx.clone(), DirKind::Root);
    let lock_dir = codex_dir.join("thread-writer-locks");
    if lock_dir.is_dir() {
        log::info!("[CODEX-WATCH] lock dir watched: {}", lock_dir.display());
    } else {
        log::info!(
            "[CODEX-WATCH] waiting for thread-writer-locks at {}",
            lock_dir.display()
        );
    }
    spawn_dir_watcher(lock_dir, tx, DirKind::Locks);

    std::thread::spawn(move || {
        // Debounce: a single turn touches the WAL dozens of times. Coalesce bursts cleanly per kind
        // so Settings / Catalog / WriterLocks never drop one another during concurrent bursts.
        const QUIET: Duration = Duration::from_millis(220);
        let mut pending_settings: Option<Instant> = None;
        let mut pending_catalog: Option<Instant> = None;
        let mut pending_locks: Option<Instant> = None;
        loop {
            match rx.recv_timeout(Duration::from_millis(120)) {
                Ok(change) => {
                    let now = Instant::now();
                    match change {
                        CodexChange::Settings => pending_settings = Some(now),
                        CodexChange::Catalog => pending_catalog = Some(now),
                        CodexChange::WriterLocks => pending_locks = Some(now),
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    if let Some(at) = pending_locks {
                        if at.elapsed() >= QUIET {
                            pending_locks = None;
                            emit_change(CodexChange::WriterLocks);
                        }
                    }
                    if let Some(at) = pending_catalog {
                        if at.elapsed() >= QUIET {
                            pending_catalog = None;
                            emit_change(CodexChange::Catalog);
                        }
                    }
                    if let Some(at) = pending_settings {
                        if at.elapsed() >= QUIET {
                            pending_settings = None;
                            emit_change(CodexChange::Settings);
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
        schedule_pending_codex_flush();
    }
}

fn resolve_codex_dir() -> Option<PathBuf> {
    crate::harness::resolve_codex_home()
}

enum DirKind {
    Root,
    Locks,
}

fn spawn_dir_watcher(dir: PathBuf, tx: SyncSender<CodexChange>, kind: DirKind) {
    std::thread::spawn(move || {
        // DWORD-aligned buffer as required by Win32 ReadDirectoryChangesW.
        let mut buf = vec![0u32; WATCH_BUF_WORDS];
        let mut missing_attempts = 0u32;
        loop {
            let Some(handle) = open_dir_handle(&dir) else {
                let delay = missing_dir_retry_delay(missing_attempts);
                missing_attempts = missing_attempts.saturating_add(1);
                std::thread::sleep(delay);
                continue;
            };
            missing_attempts = 0;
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
                    log::warn!(
                        "[CODEX-WATCH] ReadDirectoryChangesW stopped on {}: {:?} returned={returned}",
                        dir.display(),
                        unsafe { windows::Win32::Foundation::GetLastError() }
                    );
                    break;
                }
                let valid_bytes = (returned as usize).min(WATCH_BUF_BYTES);
                let bytes = unsafe {
                    std::slice::from_raw_parts(buf.as_ptr() as *const u8, valid_bytes)
                };
                for change in classify_notifications(bytes, &kind) {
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
                        } else if name.starts_with(".codex-global-state.json")
                            && !out.contains(&CodexChange::Catalog)
                        {
                            out.push(CodexChange::Catalog);
                        }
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

    fn encode_notify_chain(records: &[(u32, &str)]) -> Vec<u8> {
        let mut buf = Vec::new();
        for (idx, &(action, file_name)) in records.iter().enumerate() {
            let units: Vec<u16> = file_name.encode_utf16().collect();
            let name_len = (units.len() * 2) as u32;
            let raw_len = 12 + units.len() * 2;
            let padded_len = (raw_len + 3) & !3;
            let next_off = if idx + 1 < records.len() {
                padded_len as u32
            } else {
                0u32
            };
            buf.extend_from_slice(&next_off.to_le_bytes());
            buf.extend_from_slice(&action.to_le_bytes());
            buf.extend_from_slice(&name_len.to_le_bytes());
            for u in units {
                buf.extend_from_slice(&u.to_le_bytes());
            }
            buf.resize(buf.len() + (padded_len - raw_len), 0);
        }
        buf
    }

    #[test]
    fn classifies_codex_root_settings_and_catalog_and_ignores_unrelated() {
        let chain = encode_notify_chain(&[
            (FILE_ACTION_MODIFIED.0, "state_5.sqlite-wal"),
            (FILE_ACTION_MODIFIED.0, "state_5.sqlite"),
            (FILE_ACTION_MODIFIED.0, ".codex-global-state.json"),
            (FILE_ACTION_ADDED.0, "debug.log"),
        ]);
        assert_eq!(
            classify_notifications(&chain, &DirKind::Root),
            vec![CodexChange::Settings, CodexChange::Catalog]
        );

        let unrelated = encode_notify_chain(&[(FILE_ACTION_ADDED.0, "tmp.txt")]);
        assert!(classify_notifications(&unrelated, &DirKind::Root).is_empty());

        let unknown_action = encode_notify_chain(&[(999, "state_5.sqlite")]);
        assert!(classify_notifications(&unknown_action, &DirKind::Root).is_empty());
    }

    #[test]
    fn classifies_codex_writer_locks_and_handles_empty_or_short_buffers() {
        let locks = encode_notify_chain(&[
            (FILE_ACTION_ADDED.0, "thread-a.lock"),
            (FILE_ACTION_REMOVED.0, "thread-b.lock"),
            (FILE_ACTION_MODIFIED.0, "notes.txt"),
        ]);
        assert_eq!(
            classify_notifications(&locks, &DirKind::Locks),
            vec![CodexChange::WriterLocks]
        );

        let non_lock = encode_notify_chain(&[(FILE_ACTION_MODIFIED.0, "notes.txt")]);
        assert!(classify_notifications(&non_lock, &DirKind::Locks).is_empty());

        assert!(classify_notifications(&[], &DirKind::Root).is_empty());
        assert!(classify_notifications(&[0u8; 8], &DirKind::Root).is_empty());
    }

    #[test]
    fn rs06_rs12_aligned_buffer_malformed_notify_and_retry_backoff_guards() {
        let aligned = vec![0u32; WATCH_BUF_WORDS];
        assert_eq!(aligned.len() * std::mem::size_of::<u32>(), WATCH_BUF_BYTES);
        assert!((aligned.as_ptr() as usize).is_multiple_of(4));

        // Malformed NextEntryOffset (<12, unaligned, or u32::MAX) and overflowing FileNameLength
        for (bad_next, bad_name_len, expected) in [
            (4u32, 28u32, vec![CodexChange::Settings]),
            (14u32, 28u32, Vec::new()),
            (u32::MAX, u32::MAX, vec![CodexChange::Settings]),
            (0u32, u32::MAX, vec![CodexChange::Settings]),
        ] {
            let mut malformed = Vec::new();
            malformed.extend_from_slice(&bad_next.to_le_bytes());
            malformed.extend_from_slice(&FILE_ACTION_MODIFIED.0.to_le_bytes());
            malformed.extend_from_slice(&bad_name_len.to_le_bytes());
            for u in "state_5.sqlite".encode_utf16() {
                malformed.extend_from_slice(&u.to_le_bytes());
            }
            let res = classify_notifications(&malformed, &DirKind::Root);
            assert_eq!(res, expected);
        }

        // Progressive lazy-retry backoff for missing thread-writer-locks directory
        assert_eq!(missing_dir_retry_delay(0), Duration::from_secs(5));
        assert_eq!(missing_dir_retry_delay(1), Duration::from_secs(10));
        assert_eq!(missing_dir_retry_delay(2), Duration::from_secs(20));
        assert_eq!(missing_dir_retry_delay(99), Duration::from_secs(20));
        assert!(open_dir_handle(Path::new(r"Z:\nonexistent-codex-watch-dir-999")).is_none());
    }
}
