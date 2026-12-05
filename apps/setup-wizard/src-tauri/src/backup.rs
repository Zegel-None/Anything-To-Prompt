//! Atomic configuration backup, UTF-8 (no BOM) writer, and transactional rollback
//! helpers for the Anything-to-Prompt Setup Wizard.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};

/// UTF-8 Byte Order Mark (`EF BB BF`) forbidden in generated configuration files.
pub const UTF8_BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];

static TMP_SEQUENCE: AtomicU64 = AtomicU64::new(1);

/// Strips a leading UTF-8 BOM (`\u{feff}`) if present.
pub fn strip_utf8_bom(input: &str) -> &str {
    input.strip_prefix('\u{feff}').unwrap_or(input)
}

/// Returns `true` if `bytes` begins with the 3-byte UTF-8 BOM (`EF BB BF`).
pub fn has_utf8_bom(bytes: &[u8]) -> bool {
    bytes.starts_with(&UTF8_BOM)
}

/// Reads an existing UTF-8 file, stripping a leading UTF-8 BOM if the user's pre-existing
/// file happened to contain one.
pub fn read_utf8_lossless(path: &Path) -> Result<String> {
    let bytes = fs::read(path)
        .with_context(|| format!("Failed to read file {}", path.display()))?;
    let raw = std::str::from_utf8(&bytes)
        .with_context(|| format!("File is not valid UTF-8: {}", path.display()))?;
    Ok(strip_utf8_bom(raw).to_string())
}

/// Formats a `SystemTime` as a deterministic, filesystem-safe UTC timestamp
/// `YYYYMMDD-HHMMSS-mmm` without requiring external date crates.
pub fn format_utc_timestamp(time: SystemTime) -> String {
    let dur = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    let total_secs = dur.as_secs();
    let millis = dur.subsec_millis();

    let days = (total_secs / 86_400) as i64;
    let rem_secs = total_secs % 86_400;
    let hour = rem_secs / 3_600;
    let minute = (rem_secs % 3_600) / 60;
    let second = rem_secs % 60;

    let (year, month, day) = civil_from_days(days);
    format!("{year:04}{month:02}{day:02}-{hour:02}{minute:02}{second:02}-{millis:03}")
}

/// Howard Hinnant's civil-from-days algorithm (days since 1970-01-01 UTC -> (year, month, day)).
fn civil_from_days(days_since_epoch: i64) -> (i32, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64; // [0, 146096]
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    let year = y + if m <= 2 { 1 } else { 0 };
    (year as i32, m as u32, d as u32)
}

fn build_unique_backup_path(target: &Path, stamp: &str) -> Result<PathBuf> {
    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .with_context(|| format!("Path has no valid UTF-8 file name: {}", target.display()))?;
    let parent = target.parent().unwrap_or_else(|| Path::new("."));

    let primary = parent.join(format!("{file_name}.bak-{stamp}"));
    if !primary.exists() {
        return Ok(primary);
    }

    for suffix in 1..=10_000u32 {
        let candidate = parent.join(format!("{file_name}.bak-{stamp}-{suffix}"));
        if !candidate.exists() {
            return Ok(candidate);
        }
    }
    bail!(
        "Unable to allocate unique backup filename for {}",
        target.display()
    )
}

/// Creates a timestamped `.bak-<timestamp>` backup copy of `path` if `path` exists as a file.
/// Returns `Ok(None)` if `path` does not exist.
pub fn create_timestamped_backup(path: &Path) -> Result<Option<PathBuf>> {
    if !path.exists() {
        return Ok(None);
    }
    if !path.is_file() {
        bail!(
            "Expected regular file for timestamped backup, found non-file: {}",
            path.display()
        );
    }
    let stamp = format_utc_timestamp(SystemTime::now());
    let backup_path = build_unique_backup_path(path, &stamp)?;
    fs::copy(path, &backup_path).with_context(|| {
        format!(
            "Failed to copy backup {} -> {}",
            path.display(),
            backup_path.display()
        )
    })?;
    Ok(Some(backup_path))
}

/// Creates a timestamped `.bak-<timestamp>` directory backup copy if `dir` exists.
/// Returns `Ok(None)` if `dir` does not exist.
pub fn create_timestamped_dir_backup(dir: &Path) -> Result<Option<PathBuf>> {
    if !dir.exists() {
        return Ok(None);
    }
    if !dir.is_dir() {
        bail!(
            "Expected directory for timestamped dir backup, found non-directory: {}",
            dir.display()
        );
    }
    let stamp = format_utc_timestamp(SystemTime::now());
    let backup_dir = build_unique_backup_path(dir, &stamp)?;
    copy_dir_recursive_raw(dir, &backup_dir)?;
    Ok(Some(backup_dir))
}

/// Atomically writes `content` to `path` encoded strictly as UTF-8 **without** BOM.
///
/// Writes to a sibling temporary file, flushes to disk (`sync_all`), and atomically renames
/// over `path`. Cleans up any temporary file if writing or renaming fails.
pub fn atomic_write_utf8_no_bom(path: &Path, content: &str) -> Result<()> {
    if path.exists() && path.is_dir() {
        bail!(
            "Cannot atomically write file over an existing directory: {}",
            path.display()
        );
    }

    let clean = strip_utf8_bom(content);
    let bytes = clean.as_bytes();
    debug_assert!(!has_utf8_bom(bytes));

    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    if !parent.as_os_str().is_empty() && !parent.exists() {
        fs::create_dir_all(parent).with_context(|| {
            format!("Failed to create parent directory {}", parent.display())
        })?;
    }

    let base_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("config");
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = TMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(
        ".{base_name}.atp-tmp-{}-{nanos}-{seq}",
        std::process::id()
    ));

    let write_res = (|| -> Result<()> {
        let mut file = File::create(&tmp_path).with_context(|| {
            format!("Failed to create temporary file {}", tmp_path.display())
        })?;
        file.write_all(bytes).with_context(|| {
            format!("Failed to write temporary file {}", tmp_path.display())
        })?;
        file.sync_all().with_context(|| {
            format!("Failed to flush temporary file {}", tmp_path.display())
        })?;
        drop(file);

        let mut last_err = None;
        for attempt in 0..4 {
            match fs::rename(&tmp_path, path) {
                Ok(()) => return Ok(()),
                Err(err) => {
                    last_err = Some(err);
                    if attempt < 3 {
                        thread::sleep(Duration::from_millis(25 * (attempt + 1)));
                    }
                }
            }
        }
        Err(last_err.expect("rename failed")).with_context(|| {
            format!(
                "Failed to atomically replace {} from {}",
                path.display(),
                tmp_path.display()
            )
        })
    })();

    if write_res.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    write_res
}

fn atomic_write_raw_bytes(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    if !parent.as_os_str().is_empty() && !parent.exists() {
        fs::create_dir_all(parent)?;
    }
    let base_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("restore");
    let seq = TMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".{base_name}.atp-restore-{}-{seq}", std::process::id()));
    let res = (|| -> Result<()> {
        let mut file = File::create(&tmp_path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp_path, path)?;
        Ok(())
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    res
}

/// Validates that `content` is syntactically valid JSON (without BOM).
pub fn validate_json_syntax(content: &str) -> Result<serde_json::Value> {
    if has_utf8_bom(content.as_bytes()) {
        bail!("JSON content must not start with UTF-8 BOM");
    }
    serde_json::from_str(content).context("Invalid JSON syntax")
}

/// Validates that `content` is syntactically valid TOML (without BOM).
pub fn validate_toml_syntax(content: &str) -> Result<toml_edit::DocumentMut> {
    if has_utf8_bom(content.as_bytes()) {
        bail!("TOML content must not start with UTF-8 BOM");
    }
    content
        .parse::<toml_edit::DocumentMut>()
        .context("Invalid TOML syntax")
}

/// Validator callback invoked before committing a staged configuration write.
pub type ContentValidator<'a> = dyn Fn(&str) -> Result<()> + 'a;

/// Outcome of a single file or directory write staged within [`ConfigTransaction`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StagedWriteOutcome {
    pub target_path: PathBuf,
    pub backup_path: Option<PathBuf>,
    pub changed: bool,
    pub created_new: bool,
}

#[derive(Debug)]
enum TrackedEntry {
    ModifiedFile {
        target: PathBuf,
        backup: PathBuf,
        original_bytes: Vec<u8>,
    },
    CreatedFile {
        target: PathBuf,
    },
    ModifiedDir {
        target: PathBuf,
        backup: PathBuf,
    },
    CreatedDirTree {
        target: PathBuf,
    },
}

/// Multi-file configuration transaction with automatic rollback on failure or drop.
///
/// Tracks:
/// - Existing files/directories modified during the transaction (plus their `.bak-<timestamp>` backups)
/// - Newly created files and newly created ancestor directories
///
/// If any step fails to write or fails post-generation syntax validation—or if the transaction
/// is dropped before [`ConfigTransaction::commit`] is called—all modified targets are restored
/// to their exact pre-transaction state and all newly created half-baked files/directories are removed.
#[derive(Debug)]
pub struct ConfigTransaction {
    entries: Vec<TrackedEntry>,
    seen_targets: HashSet<PathBuf>,
    created_parent_dirs: Vec<PathBuf>,
    outcomes: Vec<StagedWriteOutcome>,
    committed: bool,
    rolled_back: bool,
}

impl Default for ConfigTransaction {
    fn default() -> Self {
        Self::new()
    }
}

impl ConfigTransaction {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            seen_targets: HashSet::new(),
            created_parent_dirs: Vec::new(),
            outcomes: Vec::new(),
            committed: false,
            rolled_back: false,
        }
    }

    pub fn is_committed(&self) -> bool {
        self.committed
    }

    pub fn is_rolled_back(&self) -> bool {
        self.rolled_back
    }

    /// Returns all permanent `.bak-<timestamp>` backup paths recorded so far.
    pub fn backup_paths(&self) -> Vec<PathBuf> {
        self.entries
            .iter()
            .filter_map(|e| match e {
                TrackedEntry::ModifiedFile { backup, .. } => Some(backup.clone()),
                TrackedEntry::ModifiedDir { backup, .. } => Some(backup.clone()),
                TrackedEntry::CreatedFile { .. } | TrackedEntry::CreatedDirTree { .. } => None,
            })
            .collect()
    }

    /// Returns all newly created file paths recorded so far.
    pub fn created_files(&self) -> Vec<PathBuf> {
        self.entries
            .iter()
            .filter_map(|e| match e {
                TrackedEntry::CreatedFile { target } => Some(target.clone()),
                _ => None,
            })
            .collect()
    }

    fn ensure_active(&self) -> Result<()> {
        if self.committed {
            bail!("ConfigTransaction has already been committed");
        }
        if self.rolled_back {
            bail!("ConfigTransaction has already been rolled back");
        }
        Ok(())
    }

    fn ensure_parent_dirs_tracked(&mut self, target: &Path) -> Result<()> {
        let Some(parent) = target.parent() else {
            return Ok(());
        };
        if parent.as_os_str().is_empty() || parent.exists() {
            return Ok(());
        }

        let mut missing = Vec::new();
        let mut cursor = Some(parent);
        while let Some(dir) = cursor {
            if dir.as_os_str().is_empty() || dir.exists() {
                break;
            }
            missing.push(dir.to_path_buf());
            cursor = dir.parent();
        }
        missing.reverse();

        for dir in missing {
            fs::create_dir(&dir).with_context(|| {
                format!("Failed to create directory {}", dir.display())
            })?;
            self.created_parent_dirs.push(dir);
        }
        Ok(())
    }

    /// Stages an atomic UTF-8 (no BOM) write to `path`, creating a `.bak-<timestamp>` backup
    /// if `path` existed prior to this transaction.
    ///
    /// If `only_if_changed` is `true` and `path` already exists with identical UTF-8 (no BOM)
    /// bytes, skips rewriting and returns `changed: false, backup_path: None`.
    pub fn stage_write_internal(
        &mut self,
        path: &Path,
        content: &str,
        only_if_changed: bool,
        validator: Option<&ContentValidator<'_>>,
    ) -> Result<StagedWriteOutcome> {
        self.ensure_active()?;

        let clean = strip_utf8_bom(content);
        if let Some(validate_fn) = validator {
            if let Err(err) = validate_fn(clean) {
                let _ = self.rollback();
                return Err(err).with_context(|| {
                    format!("Pre-write validation failed for {}", path.display())
                });
            }
        }

        if path.exists() && path.is_dir() {
            let _ = self.rollback();
            bail!(
                "Target config path is an existing directory, expected file: {}",
                path.display()
            );
        }

        let existed_now = path.exists();
        if only_if_changed && existed_now {
            if let Ok(existing_bytes) = fs::read(path) {
                if !has_utf8_bom(&existing_bytes) && existing_bytes == clean.as_bytes() {
                    let existing_backup = self.find_backup_for(path);
                    let outcome = StagedWriteOutcome {
                        target_path: path.to_path_buf(),
                        backup_path: existing_backup,
                        changed: false,
                        created_new: false,
                    };
                    self.outcomes.push(outcome.clone());
                    return Ok(outcome);
                }
            }
        }

        let first_touch = self.seen_targets.insert(path.to_path_buf());
        let mut created_new = false;
        let mut backup_path = self.find_backup_for(path);

        if first_touch {
            if existed_now {
                let orig_bytes = match fs::read(path) {
                    Ok(b) => b,
                    Err(err) => {
                        self.seen_targets.remove(path);
                        let _ = self.rollback();
                        return Err(err).with_context(|| {
                            format!("Failed to snapshot existing file {}", path.display())
                        });
                    }
                };
                let bak = match create_timestamped_backup(path) {
                    Ok(Some(b)) => b,
                    Ok(None) => {
                        self.seen_targets.remove(path);
                        let _ = self.rollback();
                        bail!("Expected backup for existing file {}", path.display());
                    }
                    Err(err) => {
                        self.seen_targets.remove(path);
                        let _ = self.rollback();
                        return Err(err);
                    }
                };
                backup_path = Some(bak.clone());
                self.entries.push(TrackedEntry::ModifiedFile {
                    target: path.to_path_buf(),
                    backup: bak,
                    original_bytes: orig_bytes,
                });
            } else {
                if let Err(err) = self.ensure_parent_dirs_tracked(path) {
                    self.seen_targets.remove(path);
                    let _ = self.rollback();
                    return Err(err);
                }
                created_new = true;
                self.entries.push(TrackedEntry::CreatedFile {
                    target: path.to_path_buf(),
                });
            }
        }

        if let Err(err) = atomic_write_utf8_no_bom(path, clean) {
            let _ = self.rollback();
            return Err(err);
        }

        // Post-write readback integrity & BOM check
        match fs::read(path) {
            Ok(written) => {
                if has_utf8_bom(&written) || written != clean.as_bytes() {
                    let _ = self.rollback();
                    bail!(
                        "Post-write integrity verification failed for {}",
                        path.display()
                    );
                }
            }
            Err(err) => {
                let _ = self.rollback();
                return Err(err).with_context(|| {
                    format!("Failed to verify written file {}", path.display())
                });
            }
        }

        let outcome = StagedWriteOutcome {
            target_path: path.to_path_buf(),
            backup_path,
            changed: true,
            created_new,
        };
        self.outcomes.push(outcome.clone());
        Ok(outcome)
    }

    fn find_backup_for(&self, path: &Path) -> Option<PathBuf> {
        self.entries.iter().find_map(|e| match e {
            TrackedEntry::ModifiedFile { target, backup, .. } if target == path => {
                Some(backup.clone())
            }
            TrackedEntry::ModifiedDir { target, backup } if target == path => Some(backup.clone()),
            _ => None,
        })
    }

    /// Always writes `content` as UTF-8 (no BOM), backing up `path` first if it existed.
    pub fn write_utf8_no_bom(&mut self, path: &Path, content: &str) -> Result<StagedWriteOutcome> {
        self.stage_write_internal(path, content, false, None)
    }

    /// Writes `content` as UTF-8 (no BOM) only if `path` is missing, has a BOM, or differs in content.
    pub fn write_utf8_if_changed(
        &mut self,
        path: &Path,
        content: &str,
    ) -> Result<StagedWriteOutcome> {
        self.stage_write_internal(path, content, true, None)
    }

    /// Validates `content` with `validate`, then writes `path` if changed; rolls back on failure.
    pub fn write_validated_utf8<F>(
        &mut self,
        path: &Path,
        content: &str,
        validate: F,
    ) -> Result<StagedWriteOutcome>
    where
        F: Fn(&str) -> Result<()>,
    {
        self.stage_write_internal(path, content, true, Some(&validate))
    }

    /// Validates JSON syntax and writes `path` (if changed) as UTF-8 without BOM; rolls back on error.
    pub fn write_json_validated(
        &mut self,
        path: &Path,
        content: &str,
    ) -> Result<StagedWriteOutcome> {
        self.write_validated_utf8(path, content, |raw| {
            validate_json_syntax(raw).map(|_| ())
        })
    }

    /// Validates TOML syntax and writes `path` (if changed) as UTF-8 without BOM; rolls back on error.
    pub fn write_toml_validated(
        &mut self,
        path: &Path,
        content: &str,
    ) -> Result<StagedWriteOutcome> {
        self.write_validated_utf8(path, content, |raw| {
            validate_toml_syntax(raw).map(|_| ())
        })
    }

    /// Synchronizes `src_dir` into `dst_dir` within this transaction.
    ///
    /// - Valid UTF-8 files in `src_dir` are normalized to UTF-8 without BOM.
    /// - If `dst_dir` already exists and has identical contents, returns `changed: false`.
    /// - If `dst_dir` already exists and differs, creates `<dst_dir>.bak-<timestamp>` before syncing.
    /// - Rolls back `dst_dir` automatically if copying or any subsequent step fails.
    pub fn sync_dir_with_backup(
        &mut self,
        src_dir: &Path,
        dst_dir: &Path,
    ) -> Result<StagedWriteOutcome> {
        self.ensure_active()?;

        if !src_dir.is_dir() {
            let _ = self.rollback();
            bail!(
                "Source directory for transactional sync does not exist: {}",
                src_dir.display()
            );
        }

        if dst_dir.exists() && !dst_dir.is_dir() {
            let _ = self.rollback();
            bail!(
                "Destination path exists and is not a directory: {}",
                dst_dir.display()
            );
        }

        if dst_dir.is_dir() && dirs_match_normalized_utf8(src_dir, dst_dir)? {
            let outcome = StagedWriteOutcome {
                target_path: dst_dir.to_path_buf(),
                backup_path: self.find_backup_for(dst_dir),
                changed: false,
                created_new: false,
            };
            self.outcomes.push(outcome.clone());
            return Ok(outcome);
        }

        let existed = dst_dir.exists();
        let first_touch = self.seen_targets.insert(dst_dir.to_path_buf());
        let mut backup_path = self.find_backup_for(dst_dir);
        let mut created_new = false;

        if first_touch {
            if existed {
                let bak = match create_timestamped_dir_backup(dst_dir) {
                    Ok(Some(b)) => b,
                    Ok(None) => {
                        self.seen_targets.remove(dst_dir);
                        let _ = self.rollback();
                        bail!("Expected directory backup for {}", dst_dir.display());
                    }
                    Err(err) => {
                        self.seen_targets.remove(dst_dir);
                        let _ = self.rollback();
                        return Err(err);
                    }
                };
                backup_path = Some(bak.clone());
                self.entries.push(TrackedEntry::ModifiedDir {
                    target: dst_dir.to_path_buf(),
                    backup: bak,
                });
            } else {
                if let Err(err) = self.ensure_parent_dirs_tracked(dst_dir) {
                    self.seen_targets.remove(dst_dir);
                    let _ = self.rollback();
                    return Err(err);
                }
                created_new = true;
                self.entries.push(TrackedEntry::CreatedDirTree {
                    target: dst_dir.to_path_buf(),
                });
            }
        }

        let sync_res = (|| -> Result<()> {
            if dst_dir.exists() {
                fs::remove_dir_all(dst_dir).with_context(|| {
                    format!("Failed to clear destination dir {}", dst_dir.display())
                })?;
            }
            copy_dir_recursive_utf8_no_bom(src_dir, dst_dir)
        })();

        if let Err(err) = sync_res {
            let _ = self.rollback();
            return Err(err);
        }

        let outcome = StagedWriteOutcome {
            target_path: dst_dir.to_path_buf(),
            backup_path,
            changed: true,
            created_new,
        };
        self.outcomes.push(outcome.clone());
        Ok(outcome)
    }

    /// Explicitly aborts the transaction, restoring all modified files/directories from their
    /// snapshots/backups and deleting all newly created files, temporary backups, and empty
    /// directories created during this transaction.
    pub fn rollback(&mut self) -> Result<()> {
        if self.rolled_back || self.committed {
            return Ok(());
        }
        self.rolled_back = true;

        let mut first_err: Option<anyhow::Error> = None;

        for entry in self.entries.iter().rev() {
            match entry {
                TrackedEntry::ModifiedFile {
                    target,
                    backup,
                    original_bytes,
                } => {
                    let restored = if backup.is_file() {
                        fs::copy(backup, target).map(|_| ()).or_else(|_| {
                            atomic_write_raw_bytes(target, original_bytes)
                        })
                    } else {
                        atomic_write_raw_bytes(target, original_bytes)
                    };
                    match restored {
                        Ok(()) => {
                            let _ = fs::remove_file(backup);
                        }
                        Err(err) => {
                            if first_err.is_none() {
                                first_err = Some(err.context(format!(
                                    "Failed to restore {} during rollback",
                                    target.display()
                                )));
                            }
                        }
                    }
                }
                TrackedEntry::CreatedFile { target } => {
                    if target.exists() {
                        if let Err(err) = fs::remove_file(target) {
                            if first_err.is_none() {
                                first_err = Some(err).map(|e| {
                                    anyhow::Error::new(e).context(format!(
                                        "Failed to remove newly created file {}",
                                        target.display()
                                    ))
                                });
                            }
                        }
                    }
                }
                TrackedEntry::ModifiedDir { target, backup } => {
                    let res = (|| -> Result<()> {
                        if target.exists() {
                            fs::remove_dir_all(target)?;
                        }
                        if backup.is_dir() {
                            copy_dir_recursive_raw(backup, target)?;
                            let _ = fs::remove_dir_all(backup);
                        }
                        Ok(())
                    })();
                    if let Err(err) = res {
                        if first_err.is_none() {
                            first_err = Some(err);
                        }
                    }
                }
                TrackedEntry::CreatedDirTree { target } => {
                    if target.exists() {
                        if let Err(err) = fs::remove_dir_all(target) {
                            if first_err.is_none() {
                                first_err = Some(anyhow::Error::new(err).context(format!(
                                    "Failed to remove newly created directory {}",
                                    target.display()
                                )));
                            }
                        }
                    }
                }
            }
        }

        // Remove empty ancestor directories created by this transaction in reverse order.
        for dir in self.created_parent_dirs.iter().rev() {
            let _ = fs::remove_dir(dir);
        }

        if let Some(err) = first_err {
            return Err(err);
        }
        Ok(())
    }

    /// Commits the transaction, keeping all changes and permanent `.bak-<timestamp>` backups.
    pub fn commit(mut self) -> Vec<StagedWriteOutcome> {
        self.committed = true;
        std::mem::take(&mut self.outcomes)
    }
}

impl Drop for ConfigTransaction {
    fn drop(&mut self) {
        if !self.committed && !self.rolled_back {
            let _ = self.rollback();
        }
    }
}

fn copy_dir_recursive_raw(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)
        .with_context(|| format!("Failed to create directory {}", dst.display()))?;
    let mut entries: Vec<_> = fs::read_dir(src)
        .with_context(|| format!("Failed to read directory {}", src.display()))?
        .collect::< std::result::Result<Vec<_>, _>>()
        .with_context(|| format!("Failed to iterate directory {}", src.display()))?;
    entries.sort_by_key(|e| e.file_name());

    for entry in entries {
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        let ft = entry.file_type()?;
        if ft.is_dir() {
            copy_dir_recursive_raw(&src_path, &dst_path)?;
        } else if ft.is_file() {
            fs::copy(&src_path, &dst_path).with_context(|| {
                format!(
                    "Failed to copy {} -> {}",
                    src_path.display(),
                    dst_path.display()
                )
            })?;
        }
    }
    Ok(())
}

fn copy_dir_recursive_utf8_no_bom(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)
        .with_context(|| format!("Failed to create directory {}", dst.display()))?;
    let mut entries: Vec<_> = fs::read_dir(src)
        .with_context(|| format!("Failed to read directory {}", src.display()))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    entries.sort_by_key(|e| e.file_name());

    for entry in entries {
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        let ft = entry.file_type()?;
        if ft.is_dir() {
            copy_dir_recursive_utf8_no_bom(&src_path, &dst_path)?;
        } else if ft.is_file() {
            let bytes = fs::read(&src_path)?;
            if let Ok(text) = std::str::from_utf8(&bytes) {
                atomic_write_utf8_no_bom(&dst_path, text)?;
            } else {
                atomic_write_raw_bytes(&dst_path, &bytes)?;
            }
        }
    }
    Ok(())
}

fn dirs_match_normalized_utf8(src: &Path, dst: &Path) -> Result<bool> {
    let src_files = collect_relative_files(src, src)?;
    let dst_files = collect_relative_files(dst, dst)?;
    if src_files.len() != dst_files.len() {
        return Ok(false);
    }
    for ((s_rel, s_bytes), (d_rel, d_bytes)) in src_files.iter().zip(dst_files.iter()) {
        if s_rel != d_rel {
            return Ok(false);
        }
        if has_utf8_bom(d_bytes) {
            return Ok(false);
        }
        let s_norm = match std::str::from_utf8(s_bytes) {
            Ok(txt) => strip_utf8_bom(txt).as_bytes(),
            Err(_) => s_bytes.as_slice(),
        };
        if s_norm != d_bytes.as_slice() {
            return Ok(false);
        }
    }
    Ok(true)
}

fn collect_relative_files(base: &Path, cur: &Path) -> Result<Vec<(PathBuf, Vec<u8>)>> {
    let mut out = Vec::new();
    let mut entries: Vec<_> = fs::read_dir(cur)?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    entries.sort_by_key(|e| e.file_name());

    for entry in entries {
        let p = entry.path();
        let ft = entry.file_type()?;
        if ft.is_dir() {
            out.extend(collect_relative_files(base, &p)?);
        } else if ft.is_file() {
            let rel = p
                .strip_prefix(base)
                .unwrap_or(&p)
                .to_path_buf();
            out.push((rel, fs::read(&p)?));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempSandbox {
        root: PathBuf,
    }

    impl TempSandbox {
        fn new(label: &str) -> Self {
            static SEQ: AtomicU64 = AtomicU64::new(1);
            let id = SEQ.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let root = std::env::temp_dir()
                .join("atp-setup-wizard-backup-tests")
                .join(format!("{label}-{}-{nanos}-{id}", std::process::id()));
            fs::create_dir_all(&root).expect("create temp sandbox");
            Self { root }
        }

        fn path(&self) -> &Path {
            &self.root
        }
    }

    impl Drop for TempSandbox {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn atomic_write_strips_bom_and_leaves_no_temp_files() {
        let sb = TempSandbox::new("atomic-bom");
        let target = sb.path().join("nested").join("mcp_config.json");
        let with_bom = "\u{feff}{\n  \"mcpServers\": {}\n}\n";

        atomic_write_utf8_no_bom(&target, with_bom).expect("atomic write");

        let raw = fs::read(&target).expect("read written file");
        assert!(!has_utf8_bom(&raw), "output must never contain UTF-8 BOM");
        assert_eq!(
            std::str::from_utf8(&raw).expect("valid utf8"),
            "{\n  \"mcpServers\": {}\n}\n"
        );

        let siblings: Vec<_> = fs::read_dir(target.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(siblings, vec!["mcp_config.json".to_string()]);
    }

    #[test]
    fn timestamped_backup_creates_non_colliding_bak_files() {
        let sb = TempSandbox::new("bak-unique");
        let target = sb.path().join("config.toml");
        atomic_write_utf8_no_bom(&target, "# original\nkey = 1\n").unwrap();

        let bak1 = create_timestamped_backup(&target)
            .expect("bak1")
            .expect("some bak1");
        let bak2 = create_timestamped_backup(&target)
            .expect("bak2")
            .expect("some bak2");

        assert_ne!(bak1, bak2);
        assert!(
            bak1.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("config.toml.bak-")
        );
        assert_eq!(fs::read(&bak1).unwrap(), b"# original\nkey = 1\n");
        assert_eq!(fs::read(&bak2).unwrap(), b"# original\nkey = 1\n");
    }

    #[test]
    fn transaction_rolls_back_modified_and_created_files_on_validation_failure() {
        let sb = TempSandbox::new("tx-rollback");
        let existing_json = sb.path().join("existing.json");
        let original = "{\n  \"keep\": true\n}\n";
        atomic_write_utf8_no_bom(&existing_json, original).unwrap();

        let created_nested = sb.path().join("new_dir").join("sub").join("created.json");
        let broken_toml = sb.path().join("codex").join("config.toml");

        let mut tx = ConfigTransaction::new();
        let out1 = tx
            .write_json_validated(&existing_json, "{\n  \"keep\": false\n}\n")
            .expect("stage existing update");
        assert!(out1.changed);
        assert!(out1.backup_path.is_some());

        let out2 = tx
            .write_json_validated(&created_nested, "{\n  \"hello\": \"world\"\n}\n")
            .expect("stage new nested file");
        assert!(out2.created_new);
        assert!(created_nested.exists());

        // Trigger syntax validation failure on step 3 -> must auto-rollback steps 1 and 2
        let err = tx
            .write_toml_validated(&broken_toml, "[mcp_servers\nbroken ===")
            .expect_err("broken TOML must fail validation");
        assert!(err.to_string().contains("validation failed"));
        assert!(tx.is_rolled_back());

        // Existing file restored byte-for-byte; aborted backup removed; newly created file & dirs gone
        assert_eq!(fs::read_to_string(&existing_json).unwrap(), original);
        assert!(!out1.backup_path.unwrap().exists());
        assert!(!created_nested.exists());
        assert!(!sb.path().join("new_dir").exists());
        assert!(!broken_toml.exists());
    }

    #[test]
    fn transaction_drop_without_commit_automatically_restores_original_state() {
        let sb = TempSandbox::new("tx-drop");
        let cfg = sb.path().join("settings.json");
        let orig = "{\n  \"permissions\": {\n    \"allow\": [\"Read\"]\n  }\n}\n";
        atomic_write_utf8_no_bom(&cfg, orig).unwrap();

        {
            let mut tx = ConfigTransaction::new();
            tx.write_json_validated(&cfg, "{\n  \"mutated\": 1\n}\n")
                .unwrap();
            assert_eq!(fs::read_to_string(&cfg).unwrap(), "{\n  \"mutated\": 1\n}\n");
            // Drop without commit()
        }

        assert_eq!(fs::read_to_string(&cfg).unwrap(), orig);
    }

    #[test]
    fn transaction_dir_sync_backs_up_and_restores_on_rollback() {
        let sb = TempSandbox::new("tx-dir-sync");
        let dst_skill = sb.path().join("skills").join("wps-office");
        fs::create_dir_all(&dst_skill).unwrap();
        atomic_write_utf8_no_bom(&dst_skill.join("SKILL.md"), "# Old Skill v1\n").unwrap();

        let src_skill = sb.path().join("staging").join("wps-office");
        fs::create_dir_all(&src_skill).unwrap();
        atomic_write_utf8_no_bom(&src_skill.join("SKILL.md"), "\u{feff}# New Skill v2\n").unwrap();

        {
            let mut tx = ConfigTransaction::new();
            let out = tx.sync_dir_with_backup(&src_skill, &dst_skill).unwrap();
            assert!(out.changed);
            assert!(out.backup_path.is_some());
            let synced_bytes = fs::read(dst_skill.join("SKILL.md")).unwrap();
            assert!(!has_utf8_bom(&synced_bytes));
            assert_eq!(synced_bytes, b"# New Skill v2\n");
            tx.rollback().unwrap();
        }

        assert_eq!(
            fs::read_to_string(dst_skill.join("SKILL.md")).unwrap(),
            "# Old Skill v1\n"
        );
    }
}
