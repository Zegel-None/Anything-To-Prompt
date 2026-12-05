//! Windows Desktop & File Explorer (`explorer.exe`) deep semantic adapter (Wave M5 `m5-explorer`).
//!
//! Capabilities:
//! 1. Iterates all `ctx.elements` (plus `ctx.primary_element` fallback) in order, resolving real
//!    disk paths and bounded `fs_meta` (type, size, modified timestamp, direct child count) with
//!    order-preserving case-insensitive deduplication.
//! 2. Hidden-extension recovery: when `folder.join(name)` does not exist, scans the target folder
//!    by case-insensitive `file_stem`, supporting `.lnk` shortcut priority/disambiguation, UIA
//!    type-hint & active-selection disambiguation, and explicit multi-extension candidate hints.
//! 3. Merged Desktop coverage: desktop scenes (`Progman`/`WorkerW`/`Desktop`) search both user
//!    Desktop roots (Known Folder Desktop + `%USERPROFILE%\Desktop`) and Public Desktop
//!    (`%PUBLIC%\Desktop` / `C:\Users\Public\Desktop`).
//! 4. Win11 multi-tab `CabinetWClass` disambiguation: extracts active tab title & address-bar path
//!    via budgeted read-only `IUIAutomation6` and window-title parsing, disambiguates multi-tab
//!    candidates without mutating `broker.rs` protocol, and filters cross-tab `ShellSelection`
//!    bleed.
//! 5. Emits refined `display_name` (`桌面·4项`, `<文件夹名>·N项`, or single file/dir name), full
//!    resolved `paths`, conformal `MultiNode`/`Rect` `geometry`, and background-mode `cua_hint`.

use crate::broker::BrokerRequest;
use crate::captures::ScreenRect;
use crate::pick::adapters::{AdapterContext, AdapterOutput};
use crate::pick::cua_bridge;
use crate::pick::fs_meta;
use crate::pick::types::{empty_screen_rect, CapturedGeometry, CuaTargetHint, PickGestureKind};
use crate::pick::UiaElementInfo;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

/// Hard UIA connection & transaction timeout (ms) for Explorer tab/address-bar probing.
pub const EXPLORER_UIA_TIMEOUT_MS: u32 = 120;
/// Hard wall-clock budget (ms) for Explorer UIA tab/address-bar probing.
pub const EXPLORER_UIA_WALL_BUDGET_MS: u64 = 140;
/// Tighter UIA budget (ms) when invoked during Right-button Red Doodle enrichment.
const EXPLORER_RED_UIA_WALL_BUDGET_MS: u64 = 90;
/// Total wall-clock budget (ms) for recursive directory size scans across a batch of items.
pub const EXPLORER_FS_META_TOTAL_BUDGET_MS: u64 = 240;
/// Timeout (ms) for multi-tab `Shell.Application.Windows()` fallback enumeration via `RunPs51`.
const MULTI_TAB_SHELL_ENUM_TIMEOUT_MS: u64 = 650;
/// Cap on direct directory entries inspected per folder for direct child counts.
const MAX_DIRECT_DIR_ENTRIES: usize = 4096;
/// Cap on recursive entries walked inside a single directory's size scan.
const MAX_RECURSIVE_DIR_ENTRIES: usize = 5000;
/// Maximum number of resolved paths emitted into `AdapterOutput.paths`.
pub const MAX_EXPLORER_RESOLVED_PATHS: usize = 32;
/// Maximum character length for refined `display_name` (aligned with `pick::generate_refined_display_name`).
pub const MAX_DISPLAY_NAME_CHARS: usize = 26;
/// Maximum folder prefix chars inside `<folder>·N项`.
const MAX_FOLDER_PREFIX_CHARS: usize = 14;
/// Maximum candidate paths emitted for an unresolved ambiguous `file_stem`.
const MAX_AMBIGUOUS_CANDIDATES: usize = 4;

const FOLDER_ALIAS_GROUPS: &[&[&str]] = &[
    &["desktop", "桌面"],
    &["downloads", "下载"],
    &["documents", "my documents", "文档", "我的文档"],
    &["pictures", "my pictures", "图片", "我的图片"],
    &["music", "my music", "音乐", "我的音乐"],
    &["videos", "my videos", "视频", "我的视频"],
];

const WINDOWS_PUBLIC_DESKTOP_FALLBACK: &str = r"C:\Users\Public\Desktop";

/// Origin classification for a search root directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchRootKind {
    ActiveFolder,
    UserDesktop,
    PublicDesktop,
}

impl SearchRootKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ActiveFolder => "active_folder",
            Self::UserDesktop => "user_desktop",
            Self::PublicDesktop => "public_desktop",
        }
    }
}

/// A filesystem directory searched when resolving Explorer / Desktop UIA items.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchRoot {
    pub path: PathBuf,
    pub kind: SearchRootKind,
}

/// Filesystem item kind surfaced in `ExplorerFsMeta`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExplorerItemKind {
    Directory,
    File,
    Shortcut,
}

impl ExplorerItemKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Directory => "dir",
            Self::File => "file",
            Self::Shortcut => "shortcut",
        }
    }
}

/// Compact filesystem metadata attached to every resolved Explorer / Desktop item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExplorerFsMeta {
    pub path: String,
    pub kind: ExplorerItemKind,
    pub is_dir: bool,
    pub size_bytes: u64,
    pub size_complete: bool,
    pub modified_epoch_secs: Option<u64>,
    pub modified_utc: Option<String>,
    /// Exact direct child count for directories (`None` for files and shortcuts).
    pub direct_child_count: Option<usize>,
    pub direct_dir_count: usize,
    pub direct_file_count: usize,
    pub extension: Option<String>,
    pub git_root: Option<String>,
    pub git_branch: Option<String>,
}

/// How an Explorer UIA item name was resolved to an on-disk path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StemMatchKind {
    Exact,
    HiddenExtension,
    ShortcutLnk,
    TypeHintDisambiguated,
    ShellSelectionDisambiguated,
    AmbiguousMultiExt,
}

impl StemMatchKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::HiddenExtension => "hidden_ext",
            Self::ShortcutLnk => "shortcut_lnk",
            Self::TypeHintDisambiguated => "type_hint",
            Self::ShellSelectionDisambiguated => "shell_selection",
            Self::AmbiguousMultiExt => "ambiguous_multi_ext",
        }
    }
}

/// Single resolved item produced from an Explorer / Desktop UIA element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedExplorerItem {
    pub query_name: String,
    pub path: PathBuf,
    pub source: SearchRootKind,
    pub match_kind: StemMatchKind,
    pub alternative_paths: Vec<PathBuf>,
    pub note: Option<String>,
    pub fs_meta: Option<ExplorerFsMeta>,
    pub element_rect: Option<ScreenRect>,
}

/// Batch resolution summary across all `ctx.elements`.
#[derive(Debug, Clone, Default)]
pub struct ExplorerBatchResolution {
    pub items: Vec<ResolvedExplorerItem>,
    pub unresolved_names: Vec<String>,
}

/// Active-tab & address-bar signals gathered from UIA and window title for Win11 multi-tab
/// `CabinetWClass` disambiguation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExplorerTabSignals {
    pub uia_active_tab: Option<String>,
    pub uia_tab_names: Vec<String>,
    pub uia_address_bar_raw: Option<String>,
    pub uia_address_bar_path: Option<String>,
    pub window_title_tab: Option<String>,
    pub is_multi_tab: bool,
}

impl ExplorerTabSignals {
    pub fn preferred_tab_name(&self) -> Option<&str> {
        self.uia_active_tab
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                self.window_title_tab
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
    }

    pub fn has_any_signal(&self) -> bool {
        self.uia_active_tab.is_some()
            || self.uia_address_bar_path.is_some()
            || self.uia_address_bar_raw.is_some()
            || self.window_title_tab.is_some()
    }
}

/// Candidate folder tab returned by Explorer broker/UIA/Shell COM enumeration.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExplorerTabCandidate {
    #[serde(alias = "path")]
    pub folder_path: String,
    #[serde(default, alias = "locationName")]
    pub location_name: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default, alias = "selectedPaths")]
    pub selected_paths: Vec<String>,
    #[serde(default)]
    pub source: String,
}

/// Disambiguation winner selected from one or more Explorer tab candidates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabDisambiguationOutcome {
    pub chosen: ExplorerTabCandidate,
    pub score: i32,
    pub matched_active_signal: bool,
    pub reason: String,
    pub candidate_count: usize,
}

/// Returns `true` when the target window belongs to Windows Explorer or the Windows Desktop.
pub fn matches(ctx: &AdapterContext) -> bool {
    ctx.proc_meta.exe_name.eq_ignore_ascii_case("explorer.exe")
        || matches_explorer_window_class(&ctx.window_class)
}

fn matches_explorer_window_class(window_class: &str) -> bool {
    let cls = window_class.trim();
    cls.eq_ignore_ascii_case("CabinetWClass")
        || cls.eq_ignore_ascii_case("ExploreWClass")
        || is_desktop_class_name(cls)
}

fn is_desktop_class_name(window_class: &str) -> bool {
    let cls = window_class.trim();
    cls.eq_ignore_ascii_case("Progman")
        || cls.eq_ignore_ascii_case("WorkerW")
        || cls.eq_ignore_ascii_case("Desktop")
}

/// Returns `true` when the window class or title identifies the Windows Desktop surface itself.
pub fn is_desktop_window(window_class: &str, window_title: &str) -> bool {
    if is_desktop_class_name(window_class) {
        return true;
    }
    let title = strip_invisible_formatting(window_title);
    title.eq_ignore_ascii_case("Program Manager")
}

/// Returns `true` when `folder` points to a known User Desktop or Public Desktop directory.
pub fn is_desktop_folder_path(folder: &str) -> bool {
    let norm = normalize_path_key(Path::new(folder));
    if norm.is_empty() {
        return false;
    }
    if let Some(d) = dirs::desktop_dir() {
        if normalize_path_key(&d) == norm {
            return true;
        }
    }
    if let Some(up) = std::env::var_os("USERPROFILE") {
        if normalize_path_key(&PathBuf::from(up).join("Desktop")) == norm {
            return true;
        }
    }
    if let Some(pub_dir) = std::env::var_os("PUBLIC") {
        if normalize_path_key(&PathBuf::from(pub_dir).join("Desktop")) == norm {
            return true;
        }
    }
    norm == normalize_path_key(Path::new(WINDOWS_PUBLIC_DESKTOP_FALLBACK))
}

/// Returns `true` for desktop windows (`Progman`/`WorkerW`/`Desktop`) or Explorer views opened to
/// the system Desktop directory.
pub fn is_desktop_context(
    window_class: &str,
    window_title: &str,
    current_folder: Option<&str>,
) -> bool {
    is_desktop_window(window_class, window_title)
        || current_folder.is_some_and(is_desktop_folder_path)
}

/// Strips invisible Unicode bidi/formatting marks that Windows Explorer inserts into UIA strings.
fn strip_invisible_formatting(raw: &str) -> String {
    raw.chars()
        .filter(|&c| {
            !matches!(
                c,
                '\u{FEFF}'
                    | '\u{200B}'..='\u{200F}'
                    | '\u{202A}'..='\u{202E}'
                    | '\u{2066}'..='\u{2069}'
            )
        })
        .collect::<String>()
        .trim()
        .to_string()
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let trimmed = s.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let keep = max_chars.saturating_sub(1);
    let mut out: String = trimmed.chars().take(keep).collect();
    out.push('…');
    out
}

/// Normalizes a Windows filesystem path into a case-insensitive deduplication key.
pub fn normalize_path_key(path: &Path) -> String {
    let raw = strip_invisible_formatting(&path.to_string_lossy());
    if raw.is_empty() {
        return String::new();
    }
    let stripped = raw
        .strip_prefix(r"\\?\UNC\")
        .map(|rest| format!(r"\\{rest}"))
        .or_else(|| raw.strip_prefix(r"\\?\").map(ToString::to_string))
        .unwrap_or(raw);

    let mut normalized = stripped.replace('/', "\\");
    // Collapse redundant backslashes while preserving leading UNC `\\`.
    let is_unc = normalized.starts_with(r"\\");
    let body = if is_unc {
        normalized.trim_start_matches('\\')
    } else {
        normalized.as_str()
    };
    let mut collapsed = String::with_capacity(normalized.len());
    if is_unc {
        collapsed.push_str(r"\\");
    }
    let mut prev_sep = false;
    for ch in body.chars() {
        if ch == '\\' {
            if !prev_sep {
                collapsed.push('\\');
                prev_sep = true;
            }
        } else {
            collapsed.push(ch);
            prev_sep = false;
        }
    }
    normalized = collapsed;

    // Strip trailing backslashes except for drive roots like `C:\`.
    while normalized.ends_with('\\') {
        let bytes = normalized.as_bytes();
        if bytes.len() == 3 && bytes[1] == b':' && bytes[2] == b'\\' {
            break;
        }
        normalized.pop();
    }
    normalized.to_lowercase()
}

fn clean_display_path(path: &Path) -> String {
    let raw = strip_invisible_formatting(&path.to_string_lossy());
    raw.strip_prefix(r"\\?\UNC\")
        .map(|rest| format!(r"\\{rest}"))
        .or_else(|| raw.strip_prefix(r"\\?\").map(ToString::to_string))
        .unwrap_or(raw)
}

fn is_shortcut_extension(ext_lower: &str) -> bool {
    matches!(ext_lower, "lnk" | "url")
}

fn path_extension_lower(path: &Path) -> Option<String> {
    path.extension()
        .map(|e| e.to_string_lossy().trim().to_ascii_lowercase())
        .filter(|e| !e.is_empty())
}

fn path_display_leaf(path: &Path) -> Option<String> {
    if let Some(name) = path.file_name() {
        let s = strip_invisible_formatting(&name.to_string_lossy());
        if !s.is_empty() {
            return Some(s);
        }
    }
    // Drive root fallback (e.g. `D:\` -> `D:`).
    let cleaned = clean_display_path(path);
    let trimmed = cleaned.trim_end_matches(['\\', '/']);
    if trimmed.len() == 2 && trimmed.as_bytes()[1] == b':' {
        return Some(trimmed.to_ascii_uppercase());
    }
    None
}

fn names_match_or_alias(a: &str, b: &str) -> bool {
    let na = strip_invisible_formatting(a).to_lowercase();
    let nb = strip_invisible_formatting(b).to_lowercase();
    if na.is_empty() || nb.is_empty() {
        return false;
    }
    if na == nb {
        return true;
    }
    for group in FOLDER_ALIAS_GROUPS {
        let a_in = group.iter().any(|&g| g == na);
        let b_in = group.iter().any(|&g| g == nb);
        if a_in && b_in {
            return true;
        }
    }
    false
}

/// Resolves localized/English well-known Shell folder names (e.g. `"下载"`, `"Desktop"`) to disk paths.
fn resolve_known_folder_alias(name: &str) -> Option<PathBuf> {
    let n = strip_invisible_formatting(name).to_lowercase();
    match n.as_str() {
        "desktop" | "桌面" => dirs::desktop_dir().or_else(|| {
            std::env::var_os("USERPROFILE").map(|up| PathBuf::from(up).join("Desktop"))
        }),
        "downloads" | "下载" => dirs::download_dir(),
        "documents" | "my documents" | "文档" | "我的文档" => dirs::document_dir(),
        "pictures" | "my pictures" | "图片" | "我的图片" => dirs::picture_dir(),
        "music" | "my music" | "音乐" | "我的音乐" => dirs::audio_dir(),
        "videos" | "my videos" | "视频" | "我的视频" => dirs::video_dir(),
        _ => None,
    }
}

/// Extracts a Windows drive root (`"D:\\"`) from labels such as `"本地磁盘 (D:)"`, `"Windows (C:)"`, or `"D:"`.
fn extract_drive_root_from_label(label: &str) -> Option<String> {
    let clean = strip_invisible_formatting(label);
    let bytes = clean.as_bytes();
    if bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Some(format!("{}:\\", (bytes[0] as char).to_ascii_uppercase()));
    }
    if bytes.len() == 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
    {
        return Some(format!("{}:\\", (bytes[0] as char).to_ascii_uppercase()));
    }
    for open_close in [('(', ')'), ('（', '）')] {
        if let Some(start) = clean.rfind(open_close.0) {
            let after = &clean[start + open_close.0.len_utf8()..];
            if let Some(end) = after.find(open_close.1) {
                let inner = after[..end].trim();
                let ib = inner.as_bytes();
                if ib.len() == 2 && ib[0].is_ascii_alphabetic() && ib[1] == b':' {
                    return Some(format!("{}:\\", (ib[0] as char).to_ascii_uppercase()));
                }
            }
        }
    }
    None
}

fn looks_like_drive_or_unc_path(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        return b.len() == 2 || b[2] == b'\\' || b[2] == b'/';
    }
    s.starts_with(r"\\") && s.len() >= 5 && s[2..].contains('\\')
}

/// Parses a Windows 10/11 File Explorer window title into `(active_tab_name, is_multi_tab)`.
///
/// Examples:
/// - `"Projects 和另外 2 个标签页 - 文件资源管理器"` -> `(Some("Projects"), true)`
/// - `"Downloads and 1 more tab - File Explorer"` -> `(Some("Downloads"), true)`
/// - `"Projects - 文件资源管理器"` -> `(Some("Projects"), false)`
/// - `"Program Manager"` -> `(None, false)`
pub fn parse_window_title_tab_name(window_title: &str) -> (Option<String>, bool) {
    let cleaned = strip_invisible_formatting(window_title);
    if cleaned.is_empty()
        || cleaned.eq_ignore_ascii_case("Program Manager")
        || cleaned == "文件资源管理器"
        || cleaned.eq_ignore_ascii_case("File Explorer")
        || cleaned.eq_ignore_ascii_case("Windows Explorer")
    {
        return (None, false);
    }

    let mut base = cleaned.as_str();
    for suffix in [
        " - 文件资源管理器",
        " — 文件资源管理器",
        " - File Explorer",
        " — File Explorer",
        " - Windows Explorer",
    ] {
        if let Some(stripped) = strip_suffix_case_insensitive(base, suffix) {
            base = stripped.trim();
            break;
        }
    }

    let mut is_multi_tab = false;
    // Win11 Chinese multi-tab suffix: `"<tab> 和另外 N 个标签页"` (or `"和另外N个标签页"`).
    if let Some(idx) = base.rfind("和另外") {
        let tail = &base[idx..];
        if tail.contains("标签页") {
            base = base[..idx].trim();
            is_multi_tab = true;
        }
    }
    // Win11 English multi-tab suffix: `"<tab> and N more tab(s)"`.
    if !is_multi_tab {
        let lower = base.to_ascii_lowercase();
        if let Some(idx) = lower.rfind(" and ") {
            let tail = &lower[idx + 5..];
            if tail.contains(" more tab") {
                base = base[..idx].trim();
                is_multi_tab = true;
            }
        }
    }

    let tab = base.trim();
    if tab.is_empty()
        || tab == "文件资源管理器"
        || tab.eq_ignore_ascii_case("File Explorer")
    {
        (None, is_multi_tab)
    } else {
        (Some(tab.to_string()), is_multi_tab)
    }
}

fn strip_suffix_case_insensitive<'a>(text: &'a str, suffix: &str) -> Option<&'a str> {
    if text.len() < suffix.len() {
        return None;
    }
    let split_at = text.len() - suffix.len();
    if !text.is_char_boundary(split_at) {
        return None;
    }
    if text[split_at..].eq_ignore_ascii_case(suffix) {
        Some(&text[..split_at])
    } else {
        None
    }
}

fn strip_address_bar_prefix(raw: &str) -> String {
    let cleaned = strip_invisible_formatting(raw);
    for prefix in ["地址:", "地址：", "Address:", "Address：", "Location:", "位置:", "位置："] {
        if let Some(rest) = cleaned.strip_prefix(prefix) {
            return rest.trim().to_string();
        }
        if cleaned.len() >= prefix.len()
            && cleaned.is_char_boundary(prefix.len())
            && cleaned[..prefix.len()].eq_ignore_ascii_case(prefix)
        {
            return cleaned[prefix.len()..].trim().to_string();
        }
    }
    cleaned
}

/// Parses an Explorer address-bar string or breadcrumb trail into a normalized filesystem path
/// when deterministically resolvable (drive path, UNC path, drive breadcrumb, or known folder).
pub fn parse_address_bar_text(raw: &str) -> Option<String> {
    let body = strip_address_bar_prefix(raw);
    if body.is_empty() {
        return None;
    }

    if looks_like_drive_or_unc_path(&body) {
        let mut p = body.replace('/', "\\");
        if p.len() == 2 && p.as_bytes()[1] == b':' {
            p.push('\\');
        }
        while p.ends_with('\\') && !(p.len() == 3 && p.as_bytes()[1] == b':') {
            p.pop();
        }
        return Some(p);
    }

    // Drive label alone, e.g. `"本地磁盘 (D:)"`.
    if !body.contains('>') && !body.contains('›') {
        if let Some(drive) = extract_drive_root_from_label(&body) {
            return Some(drive);
        }
        if let Some(known) = resolve_known_folder_alias(&body) {
            return Some(clean_display_path(&known));
        }
        return None;
    }

    // Breadcrumb trail, e.g. `"此电脑 > 本地磁盘 (D:) > Work > Projects"`.
    let segments: Vec<String> = body
        .split(['>', '›'])
        .map(strip_invisible_formatting)
        .filter(|s| !s.is_empty())
        .collect();
    parse_breadcrumb_segments(&segments)
}

/// Reconstructs a filesystem path from Explorer address-bar breadcrumb segments.
pub fn parse_breadcrumb_segments(segments: &[String]) -> Option<String> {
    if segments.is_empty() {
        return None;
    }
    let mut current: Option<PathBuf> = None;
    for seg in segments {
        let s = strip_invisible_formatting(seg);
        if s.is_empty() {
            continue;
        }
        if current.is_none() {
            if looks_like_drive_or_unc_path(&s) {
                let normalized = if s.len() == 2 && s.as_bytes()[1] == b':' {
                    format!("{s}\\")
                } else {
                    s.replace('/', "\\")
                };
                current = Some(PathBuf::from(normalized));
                continue;
            }
            if let Some(drive) = extract_drive_root_from_label(&s) {
                current = Some(PathBuf::from(drive));
                continue;
            }
            // Skip virtual container prefixes before a known folder or drive root.
            if matches!(
                s.to_lowercase().as_str(),
                "此电脑" | "this pc" | "计算机" | "computer" | "快速访问" | "quick access" | "主文件夹" | "home"
            ) {
                continue;
            }
            if let Some(known) = resolve_known_folder_alias(&s) {
                current = Some(known);
                continue;
            }
        } else if let Some(ref mut base) = current {
            base.push(&s);
        }
    }
    current.map(|p| clean_display_path(&p))
}

/// Parses `BrokerRequest::ExplorerFolder` response text (single path, multi-line paths, JSON
/// string array, or JSON array of `ExplorerTabCandidate`) into candidate entries.
pub fn parse_explorer_folder_candidates(
    raw: &str,
    default_source: &str,
) -> Vec<ExplorerTabCandidate> {
    let trimmed = strip_invisible_formatting(raw);
    if trimmed.is_empty() {
        return Vec::new();
    }

    if trimmed.starts_with('[') || trimmed.starts_with('{') {
        if let Ok(mut list) = serde_json::from_str::<Vec<ExplorerTabCandidate>>(&trimmed) {
            for item in &mut list {
                item.folder_path = strip_invisible_formatting(&item.folder_path);
                if item.source.trim().is_empty() {
                    item.source = default_source.to_string();
                }
            }
            list.retain(|c| !c.folder_path.is_empty());
            if !list.is_empty() {
                return list;
            }
        }
        if let Ok(mut single) = serde_json::from_str::<ExplorerTabCandidate>(&trimmed) {
            single.folder_path = strip_invisible_formatting(&single.folder_path);
            if !single.folder_path.is_empty() {
                if single.source.trim().is_empty() {
                    single.source = default_source.to_string();
                }
                return vec![single];
            }
        }
        if let Ok(paths) = serde_json::from_str::<Vec<String>>(&trimmed) {
            let list: Vec<ExplorerTabCandidate> = paths
                .into_iter()
                .map(|p| strip_invisible_formatting(&p))
                .filter(|p| !p.is_empty())
                .map(|folder_path| ExplorerTabCandidate {
                    folder_path,
                    source: default_source.to_string(),
                    ..Default::default()
                })
                .collect();
            if !list.is_empty() {
                return list;
            }
        }
    }

    trimmed
        .lines()
        .map(strip_invisible_formatting)
        .filter(|l| !l.is_empty())
        .map(|folder_path| ExplorerTabCandidate {
            folder_path,
            source: default_source.to_string(),
            ..Default::default()
        })
        .collect()
}

fn candidate_matches_tab_label(cand: &ExplorerTabCandidate, label: &str) -> bool {
    let lbl = strip_invisible_formatting(label);
    if lbl.is_empty() {
        return false;
    }
    let cand_path = Path::new(&cand.folder_path);

    // Full path match (e.g. Win10 "Display full path in title bar").
    if looks_like_drive_or_unc_path(&lbl)
        && normalize_path_key(Path::new(&lbl)) == normalize_path_key(cand_path)
    {
        return true;
    }

    // Drive root match (e.g. `"本地磁盘 (D:)"` vs `"D:\\"`).
    if let Some(drive) = extract_drive_root_from_label(&lbl) {
        if normalize_path_key(Path::new(&drive)) == normalize_path_key(cand_path) {
            return true;
        }
    }

    if let Some(leaf) = path_display_leaf(cand_path) {
        if names_match_or_alias(&leaf, &lbl) {
            return true;
        }
    }
    if let Some(ref loc) = cand.location_name {
        if names_match_or_alias(loc, &lbl) {
            return true;
        }
    }
    if let Some(ref title) = cand.title {
        if names_match_or_alias(title, &lbl) {
            return true;
        }
    }
    false
}

fn count_breadcrumb_suffix_matches(folder_path: &str, address_bar_raw: &str) -> usize {
    let body = strip_address_bar_prefix(address_bar_raw);
    if body.is_empty() {
        return 0;
    }
    let raw_segs: Vec<String> = body
        .split(['>', '›', '\\', '/'])
        .map(strip_invisible_formatting)
        .filter(|s| !s.is_empty())
        .collect();
    if raw_segs.is_empty() {
        return 0;
    }
    let path_segs: Vec<String> = Path::new(folder_path)
        .components()
        .filter_map(|c| {
            let s = strip_invisible_formatting(&c.as_os_str().to_string_lossy());
            let trimmed = s.trim_end_matches('\\');
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        })
        .collect();
    if path_segs.is_empty() {
        return 0;
    }

    let mut matched = 0usize;
    for (p_seg, r_seg) in path_segs.iter().rev().zip(raw_segs.iter().rev()) {
        let drive_match = extract_drive_root_from_label(r_seg)
            .map(|d| d.trim_end_matches('\\').eq_ignore_ascii_case(p_seg))
            .unwrap_or(false);
        if names_match_or_alias(p_seg, r_seg) || drive_match {
            matched += 1;
        } else {
            break;
        }
    }
    matched
}

fn count_element_names_present_in_folder(folder_path: &str, element_names: &[String]) -> usize {
    if element_names.is_empty() {
        return 0;
    }
    let dir = Path::new(folder_path);
    if !dir.is_dir() {
        return 0;
    }
    let index = FolderIndex::scan(dir);
    let mut hits = 0usize;
    for name in element_names.iter().take(12) {
        let clean = strip_invisible_formatting(name);
        if clean.is_empty() || clean.contains('\\') || clean.contains('/') {
            continue;
        }
        if index.find_exact(&clean).is_some() || !index.find_by_stem(&clean).is_empty() {
            hits += 1;
        }
    }
    hits
}

/// Scores and disambiguates Explorer tab/window candidates against UIA active-tab, address-bar,
/// window-title, and (when multiple candidates exist) filesystem item-existence evidence.
pub fn disambiguate_tab_candidates(
    candidates: &[ExplorerTabCandidate],
    signals: &ExplorerTabSignals,
    element_names: &[String],
) -> Option<TabDisambiguationOutcome> {
    if candidates.is_empty() {
        return None;
    }

    // Deduplicate candidates by normalized path, merging richer metadata (`location_name`, `selected_paths`).
    let mut deduped: Vec<ExplorerTabCandidate> = Vec::with_capacity(candidates.len());
    let mut key_to_idx: HashMap<String, usize> = HashMap::new();
    for cand in candidates {
        let clean_path = strip_invisible_formatting(&cand.folder_path);
        if clean_path.is_empty() {
            continue;
        }
        let key = normalize_path_key(Path::new(&clean_path));
        if let Some(&idx) = key_to_idx.get(&key) {
            let existing = &mut deduped[idx];
            if existing.location_name.is_none() && cand.location_name.is_some() {
                existing.location_name = cand.location_name.clone();
            }
            if existing.title.is_none() && cand.title.is_some() {
                existing.title = cand.title.clone();
            }
            if existing.selected_paths.is_empty() && !cand.selected_paths.is_empty() {
                existing.selected_paths = cand.selected_paths.clone();
            }
            if existing.source != "uia_address_bar" && cand.source == "uia_address_bar" {
                existing.source = cand.source.clone();
            }
        } else {
            key_to_idx.insert(key, deduped.len());
            let mut copy = cand.clone();
            copy.folder_path = clean_path;
            deduped.push(copy);
        }
    }
    if deduped.is_empty() {
        return None;
    }

    let addr_path_key = signals
        .uia_address_bar_path
        .as_deref()
        .map(|p| normalize_path_key(Path::new(p)))
        .filter(|k| !k.is_empty());
    let has_strong_signal = addr_path_key.is_some()
        || signals.uia_active_tab.is_some()
        || signals.window_title_tab.is_some();

    let mut best_idx = 0usize;
    let mut best_score = i32::MIN;
    let mut best_matched_signal = false;
    let mut best_reason = String::new();

    for (idx, cand) in deduped.iter().enumerate() {
        let mut score = 0i32;
        let mut reasons: Vec<String> = Vec::new();
        let mut matched_signal = !has_strong_signal;
        let cand_key = normalize_path_key(Path::new(&cand.folder_path));

        if let Some(ref target_key) = addr_path_key {
            if &cand_key == target_key {
                score += 1000;
                matched_signal = true;
                reasons.push("address_bar_exact".to_string());
            }
        }

        if let Some(ref active_tab) = signals.uia_active_tab {
            if candidate_matches_tab_label(cand, active_tab) {
                score += 420;
                matched_signal = true;
                reasons.push("uia_active_tab".to_string());
            }
        }

        if let Some(ref title_tab) = signals.window_title_tab {
            if candidate_matches_tab_label(cand, title_tab) {
                score += 260;
                matched_signal = true;
                reasons.push("window_title_tab".to_string());
            }
        }

        if let Some(ref addr_raw) = signals.uia_address_bar_raw {
            let depth = count_breadcrumb_suffix_matches(&cand.folder_path, addr_raw);
            if depth > 0 {
                let bonus = (depth.min(4) as i32) * 140;
                score += bonus;
                if addr_path_key.is_none() {
                    matched_signal = true;
                }
                reasons.push(format!("breadcrumb_depth={depth}"));
            }
        }

        // Filesystem item-existence tie-breaker when multiple tabs exist (handles two tabs with
        // identical folder basenames like `projA\src` vs `projB\src`).
        if deduped.len() > 1 && !element_names.is_empty() {
            let hits = count_element_names_present_in_folder(&cand.folder_path, element_names);
            if hits > 0 {
                let bonus = (hits.min(4) as i32) * 120;
                score += bonus;
                reasons.push(format!("fs_item_hits={hits}"));
            }
        }

        if Path::new(&cand.folder_path).is_dir() {
            score += 20;
        }

        score += match cand.source.as_str() {
            "uia_address_bar" => 15,
            "shell_windows_enum" => 10,
            "broker_explorer_folder" => 5,
            _ => 0,
        };

        if score > best_score {
            best_score = score;
            best_idx = idx;
            best_matched_signal = matched_signal;
            best_reason = if reasons.is_empty() {
                "single_or_default".to_string()
            } else {
                reasons.join("+")
            };
        }
    }

    Some(TabDisambiguationOutcome {
        chosen: deduped[best_idx].clone(),
        score: best_score,
        matched_active_signal: best_matched_signal,
        reason: best_reason,
        candidate_count: deduped.len(),
    })
}

/// Builds deduplicated, priority-ordered Desktop search roots combining user Desktop directories
/// and Public Desktop directories.
pub fn build_desktop_search_roots(
    broker_folder: Option<&str>,
    user_desktops: &[PathBuf],
    public_desktops: &[PathBuf],
) -> Vec<SearchRoot> {
    let mut roots: Vec<SearchRoot> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    let mut push_root = |path: PathBuf, kind: SearchRootKind| {
        if !path.is_dir() {
            return;
        }
        let key = normalize_path_key(&path);
        if key.is_empty() || !seen.insert(key) {
            return;
        }
        roots.push(SearchRoot { path, kind });
    };

    if let Some(folder) = broker_folder
        .map(strip_invisible_formatting)
        .filter(|s| !s.is_empty())
    {
        let p = PathBuf::from(folder);
        let kind = if normalize_path_key(&p)
            == normalize_path_key(Path::new(WINDOWS_PUBLIC_DESKTOP_FALLBACK))
        {
            SearchRootKind::PublicDesktop
        } else {
            SearchRootKind::UserDesktop
        };
        push_root(p, kind);
    }

    for p in user_desktops {
        push_root(p.clone(), SearchRootKind::UserDesktop);
    }

    for p in public_desktops {
        push_root(p.clone(), SearchRootKind::PublicDesktop);
    }

    roots
}

/// Builds the live Desktop search roots on Windows:
/// 1. `broker_folder` (when present)
/// 2. Known Folder Desktop (`dirs::desktop_dir()`)
/// 3. `%USERPROFILE%\Desktop`
/// 4. Public Desktop (`SHGetKnownFolderPath(FOLDERID_PublicDesktop)` / `%PUBLIC%\Desktop` / `C:\Users\Public\Desktop`)
pub fn default_desktop_search_roots(broker_folder: Option<&str>) -> Vec<SearchRoot> {
    let mut user_desktops = Vec::new();
    if let Some(d) = dirs::desktop_dir() {
        user_desktops.push(d);
    }
    if let Some(up) = std::env::var_os("USERPROFILE") {
        user_desktops.push(PathBuf::from(up).join("Desktop"));
    }

    let mut public_desktops = Vec::new();
    if let Some(known_pub) = query_known_public_desktop_dir() {
        public_desktops.push(known_pub);
    }
    if let Some(pub_env) = std::env::var_os("PUBLIC") {
        public_desktops.push(PathBuf::from(pub_env).join("Desktop"));
    }
    public_desktops.push(PathBuf::from(WINDOWS_PUBLIC_DESKTOP_FALLBACK));

    build_desktop_search_roots(broker_folder, &user_desktops, &public_desktops)
}

#[cfg(target_os = "windows")]
fn query_known_public_desktop_dir() -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_PublicDesktop, SHGetKnownFolderPath, KF_FLAG_DEFAULT};

    unsafe {
        let pwstr = SHGetKnownFolderPath(&FOLDERID_PublicDesktop, KF_FLAG_DEFAULT, None).ok()?;
        let text = pwstr.to_string().ok();
        CoTaskMemFree(Some(pwstr.0 as *const std::ffi::c_void));
        let path_str = text.map(|s| strip_invisible_formatting(&s))?;
        if path_str.is_empty() {
            None
        } else {
            Some(PathBuf::from(path_str))
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn query_known_public_desktop_dir() -> Option<PathBuf> {
    None
}

/// Filters `ShellSelection` paths to those belonging to one of the active `search_roots`,
/// preventing Win11 multi-tab `CabinetWClass` Tab #1 selections from leaking into Tab #2.
pub fn filter_shell_selection_for_roots(
    shell_paths: &[String],
    roots: &[SearchRoot],
) -> (Vec<String>, usize) {
    if shell_paths.is_empty() {
        return (Vec::new(), 0);
    }
    if roots.is_empty() {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for p in shell_paths {
            let clean = strip_invisible_formatting(p);
            if clean.is_empty() {
                continue;
            }
            let key = normalize_path_key(Path::new(&clean));
            if seen.insert(key) {
                out.push(clean);
            }
        }
        return (out, 0);
    }

    let root_keys: HashSet<String> = roots
        .iter()
        .map(|r| normalize_path_key(&r.path))
        .filter(|k| !k.is_empty())
        .collect();

    let mut kept = Vec::new();
    let mut seen = HashSet::new();
    let mut dropped = 0usize;

    for raw in shell_paths {
        let clean = strip_invisible_formatting(raw);
        if clean.is_empty() {
            continue;
        }
        let path = Path::new(&clean);
        let parent_matches = path
            .parent()
            .map(|p| root_keys.contains(&normalize_path_key(p)))
            .unwrap_or(false);
        let self_matches = root_keys.contains(&normalize_path_key(path));

        if parent_matches || self_matches {
            let key = normalize_path_key(path);
            if seen.insert(key) {
                kept.push(clean);
            }
        } else {
            dropped += 1;
        }
    }

    (kept, dropped)
}

#[derive(Debug, Clone)]
struct FolderDirEntry {
    path: PathBuf,
    file_name_lower: String,
    ext_lower: Option<String>,
    is_dir: bool,
}

#[derive(Debug, Default)]
struct FolderIndex {
    entries: Vec<FolderDirEntry>,
    by_exact: HashMap<String, usize>,
    by_stem: HashMap<String, Vec<usize>>,
}

impl FolderIndex {
    fn scan(dir: &Path) -> Self {
        let mut idx = Self::default();
        let Ok(rd) = fs::read_dir(dir) else {
            return idx;
        };
        for entry in rd.flatten().take(MAX_DIRECT_DIR_ENTRIES) {
            let path = entry.path();
            let file_name = entry.file_name().to_string_lossy().to_string();
            let file_name_lower = file_name.to_lowercase();
            let is_dir = entry.file_type().map(|ft| ft.is_dir()).unwrap_or(false);
            let ext_lower = if is_dir {
                None
            } else {
                path_extension_lower(&path)
            };
            let stem_lower = if is_dir {
                file_name_lower.clone()
            } else {
                path.file_stem()
                    .map(|s| s.to_string_lossy().to_lowercase())
                    .unwrap_or_else(|| file_name_lower.clone())
            };

            let pos = idx.entries.len();
            idx.by_exact.entry(file_name_lower.clone()).or_insert(pos);
            if !is_dir && ext_lower.is_some() {
                idx.by_stem.entry(stem_lower).or_default().push(pos);
            }
            idx.entries.push(FolderDirEntry {
                path,
                file_name_lower,
                ext_lower,
                is_dir,
            });
        }
        idx
    }

    fn find_exact(&self, name: &str) -> Option<&FolderDirEntry> {
        let key = name.to_lowercase();
        self.by_exact.get(&key).map(|&i| &self.entries[i])
    }

    fn find_by_stem(&self, stem: &str) -> Vec<&FolderDirEntry> {
        let key = stem.to_lowercase();
        let Some(indices) = self.by_stem.get(&key) else {
            return Vec::new();
        };
        let mut out: Vec<&FolderDirEntry> = indices.iter().map(|&i| &self.entries[i]).collect();
        out.sort_by(|a, b| a.file_name_lower.cmp(&b.file_name_lower));
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum TypeHint {
    Directory,
    Extensions(&'static [&'static str]),
}

fn infer_type_hint_from_element(el: &UiaElementInfo, item_name: &str) -> Option<TypeHint> {
    let mut parts: Vec<String> = Vec::new();
    for raw in [&el.help_text, &el.value, &el.text_snippet] {
        let cleaned = strip_invisible_formatting(raw);
        if cleaned.is_empty() || cleaned.eq_ignore_ascii_case(item_name) {
            continue;
        }
        parts.push(cleaned);
    }
    if parts.is_empty() {
        return None;
    }
    let hay = parts.join(" ").to_lowercase();

    // Order from specific format signatures to broader categories.
    if hay.contains("快捷方式")
        || hay.contains("shortcut")
        || hay.contains(".lnk")
        || hay.contains(".url")
    {
        return Some(TypeHint::Extensions(&["lnk", "url"]));
    }
    if hay.contains("docx")
        || hay.contains("microsoft word")
        || hay.contains("word 文档")
        || hay.contains("word document")
        || hay.contains("wps 文字")
    {
        return Some(TypeHint::Extensions(&["docx", "doc", "docm", "rtf", "wps"]));
    }
    if hay.contains("pdf")
        || hay.contains("acrobat")
        || hay.contains("foxit")
        || hay.contains("sumatrapdf")
    {
        return Some(TypeHint::Extensions(&["pdf"]));
    }
    if hay.contains("xlsx")
        || hay.contains("microsoft excel")
        || hay.contains("excel 工作表")
        || hay.contains("excel worksheet")
        || hay.contains("wps 表格")
        || hay.contains("工作表")
        || hay.contains("csv")
    {
        return Some(TypeHint::Extensions(&[
            "xlsx", "xls", "xlsm", "xlsb", "csv", "et",
        ]));
    }
    if hay.contains("pptx")
        || hay.contains("microsoft powerpoint")
        || hay.contains("powerpoint")
        || hay.contains("wps 演示")
        || hay.contains("演示文稿")
        || hay.contains("幻灯片")
    {
        return Some(TypeHint::Extensions(&["pptx", "ppt", "pptm", "dps"]));
    }
    if hay.contains("png") {
        return Some(TypeHint::Extensions(&["png"]));
    }
    if hay.contains("jpeg") || hay.contains("jpg") {
        return Some(TypeHint::Extensions(&["jpg", "jpeg"]));
    }
    if hay.contains("webp") {
        return Some(TypeHint::Extensions(&["webp"]));
    }
    if hay.contains("gif") {
        return Some(TypeHint::Extensions(&["gif"]));
    }
    if hay.contains("svg") {
        return Some(TypeHint::Extensions(&["svg"]));
    }
    if hay.contains("bmp") || hay.contains("位图") {
        return Some(TypeHint::Extensions(&["bmp"]));
    }
    if hay.contains("photoshop") || hay.contains("psd") {
        return Some(TypeHint::Extensions(&["psd", "psb"]));
    }
    if hay.contains("图像") || hay.contains("图片") || hay.contains("image") {
        return Some(TypeHint::Extensions(&[
            "png", "jpg", "jpeg", "webp", "gif", "bmp", "svg", "tif", "tiff",
        ]));
    }
    if hay.contains("markdown") || hay.contains(".md") {
        return Some(TypeHint::Extensions(&["md", "markdown"]));
    }
    if hay.contains("json") {
        return Some(TypeHint::Extensions(&["json", "jsonc"]));
    }
    if hay.contains("yaml") || hay.contains("yml") {
        return Some(TypeHint::Extensions(&["yaml", "yml"]));
    }
    if hay.contains("xml") {
        return Some(TypeHint::Extensions(&["xml"]));
    }
    if hay.contains("文本文档") || hay.contains("text document") || hay.contains("txt") {
        return Some(TypeHint::Extensions(&["txt", "log"]));
    }
    if hay.contains("zip") || hay.contains("压缩") || hay.contains("compressed") {
        return Some(TypeHint::Extensions(&["zip", "7z", "rar", "tar", "gz"]));
    }
    if hay.contains("应用程序") || hay.contains("application") || hay.contains(".exe") {
        return Some(TypeHint::Extensions(&["exe", "msi", "bat", "cmd"]));
    }
    if hay.contains("powershell") || hay.contains(".ps1") {
        return Some(TypeHint::Extensions(&["ps1"]));
    }
    if hay.contains("python") {
        return Some(TypeHint::Extensions(&["py"]));
    }
    if hay.contains("solidworks") {
        return Some(TypeHint::Extensions(&["sldprt", "sldasm", "slddrw"]));
    }
    if hay.contains("autocad") || hay.contains("dwg") {
        return Some(TypeHint::Extensions(&["dwg", "dxf"]));
    }
    if hay.contains("blender") {
        return Some(TypeHint::Extensions(&["blend"]));
    }
    if hay.contains("mp4") || hay.contains("视频") || hay.contains("video") {
        return Some(TypeHint::Extensions(&["mp4", "mkv", "mov", "avi", "webm"]));
    }
    if hay.contains("mp3") || hay.contains("音频") || hay.contains("audio") {
        return Some(TypeHint::Extensions(&["mp3", "wav", "flac", "m4a", "ogg"]));
    }
    if hay.contains("文件夹") || hay.contains("file folder") || hay.contains("directory") {
        return Some(TypeHint::Directory);
    }

    None
}

fn is_chrome_control_type(control_type: &str) -> bool {
    matches!(
        control_type.trim(),
        "Window"
            | "Pane"
            | "List"
            | "Tab"
            | "TabItem"
            | "ToolBar"
            | "MenuBar"
            | "Menu"
            | "MenuItem"
            | "TitleBar"
            | "ScrollBar"
            | "StatusBar"
            | "Header"
            | "HeaderItem"
            | "Thumb"
            | "Separator"
            | "SplitButton"
    )
}

fn extract_name_from_item_ancestor(ancestors: &[String]) -> Option<String> {
    for entry in ancestors.iter().take(4) {
        let Some((role, rest)) = entry.split_once('(') else {
            continue;
        };
        if !matches!(role.trim(), "ListItem" | "DataItem" | "TreeItem") {
            continue;
        }
        if let Some(after) = rest.split("name=\"").nth(1) {
            if let Some((raw, _)) = after.split_once('"') {
                let clean = strip_invisible_formatting(raw);
                if !clean.is_empty() {
                    return Some(clean);
                }
            }
        }
    }
    None
}

fn extract_element_item_name(el: &UiaElementInfo) -> Option<String> {
    if el.is_root_or_empty || is_chrome_control_type(&el.control_type) {
        return None;
    }
    let name = strip_invisible_formatting(&el.name);
    if !name.is_empty() {
        return Some(name);
    }
    let val = strip_invisible_formatting(&el.value);
    if !val.is_empty() && !val.contains('\n') && val.len() <= 240 {
        return Some(val);
    }
    extract_name_from_item_ancestor(&el.ancestors)
}

fn collect_ordered_candidate_elements<'a>(
    elements: &'a [UiaElementInfo],
    primary_element: Option<&'a UiaElementInfo>,
) -> Vec<(&'a UiaElementInfo, String)> {
    let mut out: Vec<(&'a UiaElementInfo, String)> = Vec::new();
    let mut seen_instances: HashSet<(String, i32, i32, i32, i32)> = HashSet::new();

    for el in elements {
        let Some(name) = extract_element_item_name(el) else {
            continue;
        };
        let key = (
            name.to_lowercase(),
            el.rect.x,
            el.rect.y,
            el.rect.w,
            el.rect.h,
        );
        if seen_instances.insert(key) {
            out.push((el, name));
        }
    }
    if let Some(pe) = primary_element {
        // Avoid duplicating `primary_element` when `elements` already carried the same named item
        // with empty synthetic rect in tests.
        if let Some(pe_name) = extract_element_item_name(pe) {
            let pe_has_rect = pe.rect.w > 0 && pe.rect.h > 0;
            let already_by_name_no_rect = !pe_has_rect
                && out
                    .iter()
                    .any(|(_, n)| n.eq_ignore_ascii_case(&pe_name));
            if !already_by_name_no_rect {
                let key = (
                    pe_name.to_lowercase(),
                    pe.rect.x,
                    pe.rect.y,
                    pe.rect.w,
                    pe.rect.h,
                );
                if seen_instances.insert(key) {
                    out.push((pe, pe_name));
                }
            }
        }
    }

    out
}

#[derive(Debug, Clone)]
struct StemCandidate {
    root_idx: usize,
    source: SearchRootKind,
    path: PathBuf,
    ext_lower: Option<String>,
    is_dir: bool,
}

fn resolve_single_item(
    el: &UiaElementInfo,
    item_name: &str,
    roots: &[SearchRoot],
    indexes: &[FolderIndex],
    shell_sel_keys: &HashSet<String>,
    claimed_keys: &HashSet<String>,
) -> Option<ResolvedExplorerItem> {
    let rect_opt = (el.rect.w > 0 && el.rect.h > 0).then_some(el.rect);

    // 1. Direct absolute path in element name (rare, e.g. full-path view).
    if looks_like_drive_or_unc_path(item_name) {
        let p = PathBuf::from(item_name);
        if p.exists() {
            return Some(ResolvedExplorerItem {
                query_name: item_name.to_string(),
                path: p,
                source: SearchRootKind::ActiveFolder,
                match_kind: StemMatchKind::Exact,
                alternative_paths: Vec::new(),
                note: None,
                fs_meta: None,
                element_rect: rect_opt,
            });
        }
        return None;
    }

    if item_name.contains('\\') || item_name.contains('/') {
        return None;
    }

    // 2. Exact filename match across roots in priority order (UserDesktop before PublicDesktop).
    for (root_idx, root) in roots.iter().enumerate() {
        if let Some(entry) = indexes[root_idx].find_exact(item_name) {
            return Some(ResolvedExplorerItem {
                query_name: item_name.to_string(),
                path: entry.path.clone(),
                source: root.kind,
                match_kind: StemMatchKind::Exact,
                alternative_paths: Vec::new(),
                note: None,
                fs_meta: None,
                element_rect: rect_opt,
            });
        }
        let direct = root.path.join(item_name);
        if direct.exists() {
            return Some(ResolvedExplorerItem {
                query_name: item_name.to_string(),
                path: direct,
                source: root.kind,
                match_kind: StemMatchKind::Exact,
                alternative_paths: Vec::new(),
                note: None,
                fs_meta: None,
                element_rect: rect_opt,
            });
        }
    }

    // 3. Hidden-extension / `.lnk` `file_stem` exact match (case-insensitive) across all roots.
    let mut candidates: Vec<StemCandidate> = Vec::new();
    let mut seen_cand_keys: HashSet<String> = HashSet::new();
    for (root_idx, root) in roots.iter().enumerate() {
        for entry in indexes[root_idx].find_by_stem(item_name) {
            let key = normalize_path_key(&entry.path);
            if seen_cand_keys.insert(key) {
                candidates.push(StemCandidate {
                    root_idx,
                    source: root.kind,
                    path: entry.path.clone(),
                    ext_lower: entry.ext_lower.clone(),
                    is_dir: entry.is_dir,
                });
            }
        }
    }

    if candidates.is_empty() {
        return None;
    }

    // Sort deterministically: root priority first, then case-insensitive path.
    candidates.sort_by(|a, b| {
        a.root_idx
            .cmp(&b.root_idx)
            .then_with(|| normalize_path_key(&a.path).cmp(&normalize_path_key(&b.path)))
    });

    // If multiple distinct icons share the same display stem and earlier icons already claimed a
    // candidate, prefer unclaimed candidates first.
    let unclaimed: Vec<StemCandidate> = candidates
        .iter()
        .filter(|c| !claimed_keys.contains(&normalize_path_key(&c.path)))
        .cloned()
        .collect();
    let pool: &[StemCandidate] = if !unclaimed.is_empty() {
        &unclaimed
    } else {
        &candidates
    };

    if pool.len() == 1 {
        let chosen = &pool[0];
        let is_shortcut = chosen
            .ext_lower
            .as_deref()
            .is_some_and(is_shortcut_extension);
        let alternatives: Vec<PathBuf> = candidates
            .iter()
            .filter(|c| normalize_path_key(&c.path) != normalize_path_key(&chosen.path))
            .map(|c| c.path.clone())
            .collect();
        return Some(ResolvedExplorerItem {
            query_name: item_name.to_string(),
            path: chosen.path.clone(),
            source: chosen.source,
            match_kind: if is_shortcut {
                StemMatchKind::ShortcutLnk
            } else {
                StemMatchKind::HiddenExtension
            },
            alternative_paths: alternatives,
            note: None,
            fs_meta: None,
            element_rect: rect_opt,
        });
    }

    // Disambiguation Stage 1: Active-tab `ShellSelection` exact path match.
    if !shell_sel_keys.is_empty() {
        let sel_hits: Vec<&StemCandidate> = pool
            .iter()
            .filter(|c| shell_sel_keys.contains(&normalize_path_key(&c.path)))
            .collect();
        if sel_hits.len() == 1 {
            let chosen = sel_hits[0];
            let alternatives = collect_alternatives(&candidates, &chosen.path);
            return Some(ResolvedExplorerItem {
                query_name: item_name.to_string(),
                path: chosen.path.clone(),
                source: chosen.source,
                match_kind: StemMatchKind::ShellSelectionDisambiguated,
                alternative_paths: alternatives,
                note: Some("disambiguated via active ShellSelection".to_string()),
                fs_meta: None,
                element_rect: rect_opt,
            });
        }
    }

    // Disambiguation Stage 2: UIA type hint from `help_text` / `value` / `text_snippet`.
    if let Some(hint) = infer_type_hint_from_element(el, item_name) {
        let hint_hits: Vec<&StemCandidate> = pool
            .iter()
            .filter(|c| match &hint {
                TypeHint::Directory => c.is_dir,
                TypeHint::Extensions(exts) => {
                    c.ext_lower.as_deref().is_some_and(|e| exts.contains(&e))
                }
            })
            .collect();
        if hint_hits.len() == 1 {
            let chosen = hint_hits[0];
            let alternatives = collect_alternatives(&candidates, &chosen.path);
            return Some(ResolvedExplorerItem {
                query_name: item_name.to_string(),
                path: chosen.path.clone(),
                source: chosen.source,
                match_kind: StemMatchKind::TypeHintDisambiguated,
                alternative_paths: alternatives,
                note: Some("disambiguated via UIA file-type hint".to_string()),
                fs_meta: None,
                element_rect: rect_opt,
            });
        }
    }

    // Disambiguation Stage 3: `.lnk` shortcut priority (Windows always hides `.lnk` extensions
    // even when file extensions are shown; UserDesktop `.lnk` outranks PublicDesktop `.lnk`).
    let lnk_hits: Vec<&StemCandidate> = pool
        .iter()
        .filter(|c| c.ext_lower.as_deref() == Some("lnk"))
        .collect();
    if !lnk_hits.is_empty() {
        let chosen = lnk_hits[0];
        let alternatives = collect_alternatives(&candidates, &chosen.path);
        let note = if alternatives.is_empty() {
            None
        } else {
            Some("preferred .lnk shortcut among same-stem candidates".to_string())
        };
        return Some(ResolvedExplorerItem {
            query_name: item_name.to_string(),
            path: chosen.path.clone(),
            source: chosen.source,
            match_kind: StemMatchKind::ShortcutLnk,
            alternative_paths: alternatives,
            note,
            fs_meta: None,
            element_rect: rect_opt,
        });
    }

    // Stage 4: Unresolved multi-extension ambiguity (e.g. `demo.docx` + `demo.pdf` without hint).
    let primary = &pool[0];
    let alternatives = collect_alternatives(pool, &primary.path);
    let cand_names: Vec<String> = pool
        .iter()
        .take(MAX_AMBIGUOUS_CANDIDATES)
        .filter_map(|c| path_display_leaf(&c.path))
        .collect();
    Some(ResolvedExplorerItem {
        query_name: item_name.to_string(),
        path: primary.path.clone(),
        source: primary.source,
        match_kind: StemMatchKind::AmbiguousMultiExt,
        alternative_paths: alternatives,
        note: Some(format!(
            "multiple files share hidden-extension stem \"{item_name}\": {}",
            cand_names.join(", ")
        )),
        fs_meta: None,
        element_rect: rect_opt,
    })
}

fn collect_alternatives(candidates: &[StemCandidate], chosen: &Path) -> Vec<PathBuf> {
    let chosen_key = normalize_path_key(chosen);
    candidates
        .iter()
        .filter(|c| normalize_path_key(&c.path) != chosen_key)
        .take(MAX_AMBIGUOUS_CANDIDATES)
        .map(|c| c.path.clone())
        .collect()
}

/// Converts a UNIX epoch timestamp (seconds) into an ISO-8601 UTC string (`YYYY-MM-DDTHH:MM:SSZ`).
pub fn epoch_secs_to_iso8601_utc(epoch_secs: u64) -> String {
    let days = (epoch_secs / 86_400) as i64;
    let secs_of_day = epoch_secs % 86_400;
    let hour = secs_of_day / 3_600;
    let minute = (secs_of_day % 3_600) / 60;
    let second = secs_of_day % 60;

    // Howard Hinnant's exact `civil_from_days` algorithm.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);

    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Inspects fast, budget-bounded filesystem metadata for an Explorer file, shortcut, or directory.
/// Always reports item type, size, modified timestamp, and exact direct child counts for directories.
pub fn inspect_explorer_fs_meta(path: &Path, recursive_budget: Duration) -> Option<ExplorerFsMeta> {
    let meta = fs::metadata(path).ok()?;
    let modified_epoch_secs = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs());
    let modified_utc = modified_epoch_secs.map(epoch_secs_to_iso8601_utc);
    let (git_root, git_branch) = fs_meta::detect_git_repo(path);
    let path_str = clean_display_path(path);

    if !meta.is_dir() {
        let ext = path_extension_lower(path);
        let kind = if ext.as_deref().is_some_and(is_shortcut_extension) {
            ExplorerItemKind::Shortcut
        } else {
            ExplorerItemKind::File
        };
        return Some(ExplorerFsMeta {
            path: path_str,
            kind,
            is_dir: false,
            size_bytes: meta.len(),
            size_complete: true,
            modified_epoch_secs,
            modified_utc,
            direct_child_count: None,
            direct_dir_count: 0,
            direct_file_count: 0,
            extension: ext,
            git_root,
            git_branch,
        });
    }

    let mut direct_dir_count = 0usize;
    let mut direct_file_count = 0usize;
    let mut direct_other_count = 0usize;
    let mut total_bytes = 0u64;
    let mut subdirs: Vec<PathBuf> = Vec::new();
    let mut size_complete = true;

    if let Ok(rd) = fs::read_dir(path) {
        for (seen_direct, entry) in rd.flatten().enumerate() {
            if seen_direct >= MAX_DIRECT_DIR_ENTRIES {
                size_complete = false;
                break;
            }
            let Ok(ft) = entry.file_type() else {
                direct_other_count += 1;
                continue;
            };
            if ft.is_dir() {
                direct_dir_count += 1;
                if !ft.is_symlink() {
                    subdirs.push(entry.path());
                }
            } else if ft.is_file() {
                direct_file_count += 1;
                if let Ok(m) = entry.metadata() {
                    total_bytes = total_bytes.saturating_add(m.len());
                }
            } else {
                direct_other_count += 1;
            }
        }
    } else {
        size_complete = false;
    }

    let direct_child_count = direct_dir_count + direct_file_count + direct_other_count;

    if !subdirs.is_empty() {
        if recursive_budget.is_zero() {
            size_complete = false;
        } else {
            let deadline = Instant::now() + recursive_budget;
            let mut walked = 0usize;
            while let Some(curr) = subdirs.pop() {
                if Instant::now() >= deadline || walked >= MAX_RECURSIVE_DIR_ENTRIES {
                    size_complete = false;
                    break;
                }
                let Ok(rd) = fs::read_dir(&curr) else {
                    continue;
                };
                for entry in rd.flatten() {
                    walked += 1;
                    if walked >= MAX_RECURSIVE_DIR_ENTRIES || Instant::now() >= deadline {
                        size_complete = false;
                        break;
                    }
                    let Ok(ft) = entry.file_type() else {
                        continue;
                    };
                    if ft.is_symlink() {
                        continue;
                    }
                    if ft.is_dir() {
                        subdirs.push(entry.path());
                    } else if ft.is_file() {
                        if let Ok(m) = entry.metadata() {
                            total_bytes = total_bytes.saturating_add(m.len());
                        }
                    }
                }
            }
        }
    }

    Some(ExplorerFsMeta {
        path: path_str,
        kind: ExplorerItemKind::Directory,
        is_dir: true,
        size_bytes: total_bytes,
        size_complete,
        modified_epoch_secs,
        modified_utc,
        direct_child_count: Some(direct_child_count),
        direct_dir_count,
        direct_file_count,
        extension: None,
        git_root,
        git_branch,
    })
}

/// Resolves all `elements` (and `primary_element` fallback) against `roots` in order,
/// deduplicating resolved paths while preserving order and inspecting bounded `fs_meta`.
pub fn resolve_elements_in_roots(
    elements: &[UiaElementInfo],
    primary_element: Option<&UiaElementInfo>,
    roots: &[SearchRoot],
    shell_selection_paths: &[String],
    fs_meta_total_budget: Duration,
) -> ExplorerBatchResolution {
    let mut out = ExplorerBatchResolution::default();
    if roots.is_empty() {
        return out;
    }

    let ordered_elements = collect_ordered_candidate_elements(elements, primary_element);
    if ordered_elements.is_empty() {
        return out;
    }

    let indexes: Vec<FolderIndex> = roots.iter().map(|r| FolderIndex::scan(&r.path)).collect();
    let shell_sel_keys: HashSet<String> = shell_selection_paths
        .iter()
        .map(|p| normalize_path_key(Path::new(p)))
        .filter(|k| !k.is_empty())
        .collect();

    let mut claimed_keys: HashSet<String> = HashSet::new();
    for (el, item_name) in ordered_elements {
        match resolve_single_item(
            el,
            &item_name,
            roots,
            &indexes,
            &shell_sel_keys,
            &claimed_keys,
        ) {
            Some(resolved) => {
                let key = normalize_path_key(&resolved.path);
                if claimed_keys.insert(key) {
                    out.items.push(resolved);
                }
            }
            None => {
                if !out.unresolved_names.iter().any(|n| n.eq_ignore_ascii_case(&item_name)) {
                    out.unresolved_names.push(item_name);
                }
            }
        }
    }

    let meta_deadline = Instant::now() + fs_meta_total_budget;
    let remaining_items = out.items.len().max(1);
    for (idx, item) in out.items.iter_mut().enumerate() {
        let now = Instant::now();
        let left_items = (remaining_items - idx).max(1) as u32;
        let per_item_budget = meta_deadline
            .saturating_duration_since(now)
            .checked_div(left_items)
            .unwrap_or(Duration::ZERO);
        item.fs_meta = inspect_explorer_fs_meta(&item.path, per_item_budget);
    }

    out
}

/// Formats the refined capsule `display_name` for Desktop & File Explorer picks:
/// - Multi-item Desktop: `桌面·4项`
/// - Multi-item Folder: `<文件夹名>·N项`
/// - Single item: filename or folder name directly (or stem when extension is ambiguous)
/// - Folder/Desktop background: `桌面` or `<文件夹名>`
pub fn format_explorer_display_name(
    is_desktop: bool,
    current_folder: Option<&str>,
    active_tab_name: Option<&str>,
    resolved_items: &[ResolvedExplorerItem],
    fallback_paths: &[String],
) -> Option<String> {
    let folder_label = || -> String {
        if is_desktop {
            return "桌面".to_string();
        }
        if let Some(folder) = current_folder.map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(leaf) = path_display_leaf(Path::new(folder)) {
                return leaf;
            }
        }
        if let Some(tab) = active_tab_name
            .map(strip_invisible_formatting)
            .filter(|s| !s.is_empty())
        {
            return tab;
        }
        "文件夹".to_string()
    };

    if !resolved_items.is_empty() {
        let count = resolved_items.len();
        if count == 1 {
            let item = &resolved_items[0];
            if item.match_kind == StemMatchKind::AmbiguousMultiExt {
                return Some(truncate_chars(&item.query_name, MAX_DISPLAY_NAME_CHARS));
            }
            let leaf = path_display_leaf(&item.path).unwrap_or_else(|| item.query_name.clone());
            return Some(truncate_chars(&leaf, MAX_DISPLAY_NAME_CHARS));
        }
        if is_desktop {
            return Some(format!("桌面·{count}项"));
        }
        let prefix = truncate_chars(&folder_label(), MAX_FOLDER_PREFIX_CHARS);
        return Some(format!("{prefix}·{count}项"));
    }

    if !fallback_paths.is_empty() {
        let count = fallback_paths.len();
        if count == 1 {
            let leaf = path_display_leaf(Path::new(&fallback_paths[0]))
                .unwrap_or_else(|| fallback_paths[0].clone());
            return Some(truncate_chars(&leaf, MAX_DISPLAY_NAME_CHARS));
        }
        if is_desktop {
            return Some(format!("桌面·{count}项"));
        }
        let prefix = truncate_chars(&folder_label(), MAX_FOLDER_PREFIX_CHARS);
        return Some(format!("{prefix}·{count}项"));
    }

    if is_desktop {
        Some("桌面".to_string())
    } else if current_folder.is_some() || active_tab_name.is_some() {
        Some(truncate_chars(&folder_label(), MAX_DISPLAY_NAME_CHARS))
    } else {
        None
    }
}

fn format_fs_meta_summary(meta: &ExplorerFsMeta) -> String {
    let approx = if meta.size_complete { "" } else { "+" };
    let size = format!("{}{approx}", fs_meta::format_human_bytes(meta.size_bytes));
    let modified = meta.modified_utc.as_deref().unwrap_or("unknown");
    let mut parts = vec![
        format!("type={}", meta.kind.as_str()),
        format!("size={size}"),
        format!("modified={modified}"),
    ];
    if let Some(children) = meta.direct_child_count {
        parts.push(format!(
            "direct_children={children} (dirs={}, files={})",
            meta.direct_dir_count, meta.direct_file_count
        ));
    }
    if let Some(ref branch) = meta.git_branch {
        parts.push(format!("git_branch={branch}"));
    }
    parts.join(" ")
}

fn compute_union_rect(rects: &[ScreenRect]) -> Option<ScreenRect> {
    let valid: Vec<&ScreenRect> = rects.iter().filter(|r| r.w > 0 && r.h > 0).collect();
    let first = valid.first()?;
    let mut left = first.x;
    let mut top = first.y;
    let mut right = first.x.saturating_add(first.w);
    let mut bottom = first.y.saturating_add(first.h);
    for r in valid.iter().skip(1) {
        left = left.min(r.x);
        top = top.min(r.y);
        right = right.max(r.x.saturating_add(r.w));
        bottom = bottom.max(r.y.saturating_add(r.h));
    }
    let w = right.saturating_sub(left);
    let h = bottom.saturating_sub(top);
    (w > 0 && h > 0).then_some(ScreenRect {
        x: left,
        y: top,
        w,
        h,
    })
}

fn build_explorer_geometry(
    ctx: &AdapterContext,
    resolution: &ExplorerBatchResolution,
) -> Option<CapturedGeometry> {
    let mut rects: Vec<ScreenRect> = resolution
        .items
        .iter()
        .filter_map(|i| i.element_rect)
        .filter(|r| r.w > 0 && r.h > 0)
        .collect();

    if rects.is_empty() {
        for el in &ctx.elements {
            if el.rect.w > 0
                && el.rect.h > 0
                && !is_chrome_control_type(&el.control_type)
                && !rects.contains(&el.rect)
            {
                rects.push(el.rect);
            }
        }
    }
    if rects.is_empty() {
        if let Some(ref pe) = ctx.primary_element {
            if pe.rect.w > 0 && pe.rect.h > 0 {
                rects.push(pe.rect);
            }
        }
    }

    match rects.len() {
        0 => ctx
            .selection_bbox
            .filter(|r| r.w > 0 && r.h > 0)
            .map(|rect| CapturedGeometry::Rect { rect }),
        1 => Some(CapturedGeometry::Rect { rect: rects[0] }),
        _ => Some(CapturedGeometry::MultiNode { nodes: rects }),
    }
}

fn build_explorer_cua_hint(
    ctx: &AdapterContext,
    is_desktop: bool,
    current_folder: Option<&str>,
    active_tab_name: Option<&str>,
    display_name: Option<&str>,
    resolution: &ExplorerBatchResolution,
) -> Option<CuaTargetHint> {
    let mut menu_path: Vec<String> = Vec::new();
    if is_desktop {
        menu_path.push("桌面".to_string());
    } else if let Some(folder) = current_folder.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(leaf) = path_display_leaf(Path::new(folder)) {
            menu_path.push(leaf);
        }
    } else if let Some(tab) = active_tab_name.map(str::trim).filter(|s| !s.is_empty()) {
        menu_path.push(tab.to_string());
    }

    let win_rect = if ctx.hwnd != 0 {
        query_hwnd_screen_rect(ctx.hwnd)
    } else {
        None
    };

    let item_rects: Vec<ScreenRect> = resolution
        .items
        .iter()
        .filter_map(|i| i.element_rect)
        .filter(|r| r.w > 0 && r.h > 0)
        .collect();

    let name_label = display_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            ctx.primary_element
                .as_ref()
                .map(|e| e.name.trim())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or(if is_desktop { "桌面" } else { "Explorer" });

    if resolution.items.len() <= 1 {
        if let Some(ref pe) = ctx.primary_element {
            if pe.rect.w > 0 && pe.rect.h > 0 {
                let mut hint = cua_bridge::build_cua_target_hint_from_element(
                    ctx.proc_meta.pid,
                    ctx.hwnd,
                    pe,
                    ctx.tap_point,
                    win_rect,
                );
                if hint.menu_path.is_empty() {
                    hint.menu_path = menu_path;
                }
                if hint.name.trim().is_empty() {
                    hint.name = name_label.to_string();
                }
                return Some(hint);
            }
        }
    }

    let target_rect = compute_union_rect(&item_rects)
        .or_else(|| ctx.selection_bbox.filter(|r| r.w > 0 && r.h > 0))
        .unwrap_or_else(empty_screen_rect);

    let role = if resolution.items.len() > 1 {
        "List"
    } else {
        ctx.primary_element
            .as_ref()
            .map(|e| e.control_type.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or("ListItem")
    };

    if target_rect.w > 0 && target_rect.h > 0 {
        let mut hint = cua_bridge::build_cua_target_hint_for_region(
            ctx.proc_meta.pid,
            ctx.hwnd,
            target_rect,
            ctx.tap_point,
            win_rect,
            role,
            name_label,
        );
        if hint.menu_path.is_empty() {
            hint.menu_path = menu_path;
        }
        if is_desktop && resolution.items.len() > 1 && hint.automation_id.is_empty() {
            hint.automation_id = "DesktopList".to_string();
        }
        return Some(hint);
    }

    if ctx.hwnd != 0 || ctx.proc_meta.pid != 0 || display_name.is_some() {
        return Some(CuaTargetHint {
            delivery_mode: cua_bridge::CUA_DELIVERY_MODE_BACKGROUND.to_string(),
            pid: ctx.proc_meta.pid,
            hwnd: ctx.hwnd,
            window_rel_rect: empty_screen_rect(),
            window_rel_pt: (0, 0),
            control_type: role.to_string(),
            automation_id: if is_desktop && resolution.items.len() > 1 {
                "DesktopList".to_string()
            } else {
                ctx.primary_element
                    .as_ref()
                    .map(|e| e.automation_id.clone())
                    .unwrap_or_default()
            },
            name: name_label.to_string(),
            menu_path,
        });
    }

    None
}

/// Pure assembly helper that turns resolved Explorer / Desktop items, tab disambiguation metadata,
/// and filtered `ShellSelection` paths into a complete `AdapterOutput`.
#[allow(clippy::too_many_arguments)]
pub fn build_explorer_adapter_output(
    ctx: &AdapterContext,
    is_desktop: bool,
    current_folder: Option<&str>,
    tab_outcome: Option<&TabDisambiguationOutcome>,
    signals: &ExplorerTabSignals,
    resolution: &ExplorerBatchResolution,
    filtered_shell_selection: &[String],
    dropped_cross_tab_selection: usize,
) -> Option<AdapterOutput> {
    let mut out = AdapterOutput::new("explorer");

    if is_desktop {
        out.lines.push("explorer_scene: desktop".to_string());
    }
    if let Some(folder) = current_folder.map(str::trim).filter(|s| !s.is_empty()) {
        out.lines.push(format!("explorer_folder: {folder}"));
    }

    let active_tab_name = signals.preferred_tab_name();
    if let Some(tab) = active_tab_name {
        if !is_desktop {
            out.lines.push(format!("explorer_active_tab: {tab}"));
        }
    }
    if let Some(outcome) = tab_outcome {
        if outcome.candidate_count > 1 || signals.is_multi_tab {
            out.lines.push(format!(
                "explorer_tab_disambiguated: source={} reason={} candidates={} matched_active={}",
                outcome.chosen.source,
                outcome.reason,
                outcome.candidate_count,
                outcome.matched_active_signal
            ));
        }
    }

    let mut seen_paths: HashSet<String> = HashSet::new();
    let mut push_unique_path = |out_paths: &mut Vec<String>, path: &Path| {
        if out_paths.len() >= MAX_EXPLORER_RESOLVED_PATHS {
            return;
        }
        let clean = clean_display_path(path);
        if clean.is_empty() {
            return;
        }
        let key = normalize_path_key(Path::new(&clean));
        if seen_paths.insert(key) {
            out_paths.push(clean);
        }
    };

    for (idx, item) in resolution.items.iter().enumerate() {
        let p_str = clean_display_path(&item.path);
        push_unique_path(&mut out.paths, &item.path);

        let meta_str = item
            .fs_meta
            .as_ref()
            .map(format_fs_meta_summary)
            .unwrap_or_else(|| "type=unknown".to_string());
        let source_tag = if item.source == SearchRootKind::PublicDesktop {
            " source=public_desktop"
        } else {
            ""
        };
        let match_tag = if item.match_kind == StemMatchKind::Exact {
            String::new()
        } else {
            format!(" match={}", item.match_kind.as_str())
        };
        out.lines.push(format!(
            "explorer_item[{}]: path=\"{p_str}\" {meta_str}{source_tag}{match_tag}",
            idx + 1
        ));

        if item.match_kind == StemMatchKind::AmbiguousMultiExt {
            let mut all_cands: Vec<String> = vec![p_str.clone()];
            for alt in &item.alternative_paths {
                push_unique_path(&mut out.paths, alt);
                all_cands.push(clean_display_path(alt));
            }
            let quoted: Vec<String> = all_cands.iter().map(|c| format!("\"{c}\"")).collect();
            out.lines.push(format!(
                "explorer_ambiguous_stem: name=\"{}\" candidates=[{}] (hidden file extension ambiguity; confirm target extension)",
                item.query_name,
                quoted.join(", ")
            ));
            for alt in &item.alternative_paths {
                if let Some(alt_meta) = inspect_explorer_fs_meta(alt, Duration::from_millis(15)) {
                    out.lines.push(format!(
                        "  ambiguous_candidate_meta: path=\"{}\" {}",
                        clean_display_path(alt),
                        format_fs_meta_summary(&alt_meta)
                    ));
                }
            }
        } else if !item.alternative_paths.is_empty() {
            let alts: Vec<String> = item
                .alternative_paths
                .iter()
                .map(|a| format!("\"{}\"", clean_display_path(a)))
                .collect();
            out.lines.push(format!(
                "  stem_disambiguated: by={} alternatives=[{}]",
                item.match_kind.as_str(),
                alts.join(", ")
            ));
        }
    }

    if !resolution.unresolved_names.is_empty() {
        out.lines.push(format!(
            "explorer_unresolved_items: {}",
            resolution.unresolved_names.join(", ")
        ));
    }

    // Merge active-tab `ShellSelection` cleanly without polluting explicit Box/Lasso selections
    // with unrelated previously-selected Explorer items.
    let should_merge_shell_selection = if resolution.items.is_empty() {
        !filtered_shell_selection.is_empty()
    } else if ctx.gesture == PickGestureKind::Tap {
        let sel_keys: HashSet<String> = filtered_shell_selection
            .iter()
            .map(|p| normalize_path_key(Path::new(p)))
            .collect();
        resolution
            .items
            .iter()
            .any(|item| sel_keys.contains(&normalize_path_key(&item.path)))
    } else {
        false
    };

    if should_merge_shell_selection {
        out.lines.push(format!(
            "explorer_selected_count: {}",
            filtered_shell_selection.len()
        ));
        for p in filtered_shell_selection
            .iter()
            .take(MAX_EXPLORER_RESOLVED_PATHS)
        {
            let before = out.paths.len();
            push_unique_path(&mut out.paths, Path::new(p));
            if out.paths.len() > before {
                if let Some(meta) = inspect_explorer_fs_meta(Path::new(p), Duration::from_millis(20))
                {
                    out.lines.push(format!(
                        "explorer_selected_item: path=\"{}\" {}",
                        clean_display_path(Path::new(p)),
                        format_fs_meta_summary(&meta)
                    ));
                }
            }
        }
    } else if !filtered_shell_selection.is_empty() {
        out.lines.push(format!(
            "explorer_background_selection_count: {}",
            filtered_shell_selection.len()
        ));
    }

    if dropped_cross_tab_selection > 0 {
        out.lines.push(format!(
            "explorer_shell_selection_filtered: ignored={dropped_cross_tab_selection} cross_tab_items"
        ));
    }

    // For background/red-doodle picks with zero resolved items or selections, preserve the active
    // folder path itself when it exists on disk.
    if out.paths.is_empty() {
        if let Some(folder) = current_folder.map(str::trim).filter(|s| !s.is_empty()) {
            let folder_path = Path::new(folder);
            if folder_path.exists() {
                push_unique_path(&mut out.paths, folder_path);
            }
        }
    }

    let fallback_selection_for_name: &[String] = if should_merge_shell_selection {
        filtered_shell_selection
    } else {
        &[]
    };
    let display_name = format_explorer_display_name(
        is_desktop,
        current_folder,
        active_tab_name,
        &resolution.items,
        fallback_selection_for_name,
    );
    out.display_name = display_name.clone();
    out.badge = if resolution.items.len() == 1 {
        display_name.clone()
    } else {
        display_name.clone().or_else(|| {
            current_folder
                .and_then(|f| path_display_leaf(Path::new(f)))
        })
    };
    out.geometry = build_explorer_geometry(ctx, resolution);
    out.cua_hint = build_explorer_cua_hint(
        ctx,
        is_desktop,
        current_folder,
        active_tab_name,
        display_name.as_deref(),
        resolution,
    );

    if out.lines.is_empty() && out.paths.is_empty() {
        None
    } else {
        Some(out)
    }
}

/// Runs the Explorer / Desktop deep semantic adapter for the given `AdapterContext`.
pub fn run(ctx: &AdapterContext) -> Option<AdapterOutput> {
    let mut is_desktop = is_desktop_window(&ctx.window_class, &ctx.window_title);
    let (window_title_tab, title_is_multi_tab) = parse_window_title_tab_name(&ctx.window_title);

    let mut signals = ExplorerTabSignals {
        window_title_tab,
        is_multi_tab: title_is_multi_tab,
        ..Default::default()
    };

    let is_explorer_window = !is_desktop
        && (ctx.window_class.eq_ignore_ascii_case("CabinetWClass")
            || ctx.window_class.eq_ignore_ascii_case("ExploreWClass"));

    if is_explorer_window && ctx.hwnd != 0 {
        let uia_budget_ms = if ctx.is_red_doodle {
            EXPLORER_RED_UIA_WALL_BUDGET_MS
        } else {
            EXPLORER_UIA_WALL_BUDGET_MS
        };
        let uia_probe = probe_explorer_uia_tab_context(ctx.hwnd, ctx.proc_meta.pid, uia_budget_ms);
        signals.uia_active_tab = uia_probe.active_tab;
        signals.uia_tab_names = uia_probe.tab_names;
        signals.uia_address_bar_raw = uia_probe.address_bar_raw;
        signals.uia_address_bar_path = uia_probe.address_bar_path;
        if signals.uia_tab_names.len() > 1 {
            signals.is_multi_tab = true;
        }
    }

    let ordered_names: Vec<String> =
        collect_ordered_candidate_elements(&ctx.elements, ctx.primary_element.as_ref())
            .into_iter()
            .map(|(_, n)| n)
            .collect();

    let broker_class_name = if is_desktop {
        "Progman".to_string()
    } else {
        ctx.window_class.clone()
    };

    let mut tab_candidates: Vec<ExplorerTabCandidate> = Vec::new();
    if ctx.hwnd != 0 || is_desktop {
        let folder_resp = ctx.broker.call(BrokerRequest::ExplorerFolder {
            hwnd: ctx.hwnd,
            class_name: broker_class_name.clone(),
        });
        if folder_resp.ok && !folder_resp.text.trim().is_empty() {
            tab_candidates.extend(parse_explorer_folder_candidates(
                &folder_resp.text,
                "broker_explorer_folder",
            ));
        }
    }

    if let Some(ref addr_path) = signals.uia_address_bar_path {
        if Path::new(addr_path).is_dir() {
            tab_candidates.push(ExplorerTabCandidate {
                folder_path: addr_path.clone(),
                location_name: signals.uia_active_tab.clone(),
                title: signals.window_title_tab.clone(),
                selected_paths: Vec::new(),
                source: "uia_address_bar".to_string(),
            });
        }
    }

    if let Some(tab_name) = signals.preferred_tab_name() {
        if let Some(known) = resolve_known_folder_alias(tab_name) {
            if known.is_dir() {
                tab_candidates.push(ExplorerTabCandidate {
                    folder_path: clean_display_path(&known),
                    location_name: Some(tab_name.to_string()),
                    title: None,
                    selected_paths: Vec::new(),
                    source: "known_folder_alias".to_string(),
                });
            }
        }
    }

    let mut tab_outcome = if !is_desktop {
        disambiguate_tab_candidates(&tab_candidates, &signals, &ordered_names)
    } else {
        tab_candidates.first().cloned().map(|chosen| TabDisambiguationOutcome {
            chosen,
            score: 100,
            matched_active_signal: true,
            reason: "desktop_folder".to_string(),
            candidate_count: tab_candidates.len(),
        })
    };

    // Win11 multi-tab `CabinetWClass` disambiguation fallback:
    // Because `BrokerRequest::ExplorerFolder` returns only the first matching HWND tab, if our
    // UIA active-tab / window-title signals conflict with the single returned folder (and UIA
    // address bar did not already give an exact disk path), enumerate all Shell.Application tabs
    // sharing `ctx.hwnd` via existing `BrokerRequest::RunPs51` without changing `broker.rs`.
    let needs_multi_tab_shell_enum = is_explorer_window
        && ctx.hwnd != 0
        && !ctx.is_red_doodle
        && signals.uia_address_bar_path.as_deref().is_none_or(|p| !Path::new(p).is_dir())
        && match &tab_outcome {
            None => signals.has_any_signal(),
            Some(o) => {
                !o.matched_active_signal
                    || (signals.is_multi_tab
                        && o.candidate_count <= 1
                        && !ordered_names.is_empty()
                        && count_element_names_present_in_folder(
                            &o.chosen.folder_path,
                            &ordered_names,
                        ) == 0)
            }
        };

    if needs_multi_tab_shell_enum {
        let shell_tabs = query_all_shell_windows_for_hwnd(ctx);
        if !shell_tabs.is_empty() {
            tab_candidates.extend(shell_tabs);
            tab_outcome = disambiguate_tab_candidates(&tab_candidates, &signals, &ordered_names);
        }
    }

    let current_folder = tab_outcome
        .as_ref()
        .map(|o| o.chosen.folder_path.clone())
        .filter(|s| !s.is_empty());

    if current_folder.as_deref().is_some_and(is_desktop_folder_path) {
        is_desktop = true;
    }

    let search_roots = if is_desktop {
        default_desktop_search_roots(current_folder.as_deref())
    } else if let Some(ref folder) = current_folder {
        let p = PathBuf::from(folder);
        if p.is_dir() {
            vec![SearchRoot {
                path: p,
                kind: SearchRootKind::ActiveFolder,
            }]
        } else {
            Vec::new()
        }
    } else {
        Vec::new()
    };

    let raw_shell_selection: Vec<String> = if let Some(ref o) = tab_outcome {
        if o.chosen.source == "shell_windows_enum" {
            o.chosen.selected_paths.clone()
        } else if ctx.hwnd != 0 {
            let sel_resp = ctx.broker.call(BrokerRequest::ShellSelection {
                hwnd: ctx.hwnd,
                class_name: broker_class_name,
            });
            if sel_resp.ok {
                sel_resp.paths
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        }
    } else if ctx.hwnd != 0 {
        let sel_resp = ctx.broker.call(BrokerRequest::ShellSelection {
            hwnd: ctx.hwnd,
            class_name: broker_class_name,
        });
        if sel_resp.ok {
            sel_resp.paths
        } else {
            Vec::new()
        }
    } else {
        Vec::new()
    };

    let (filtered_shell_selection, dropped_cross_tab) =
        filter_shell_selection_for_roots(&raw_shell_selection, &search_roots);

    let fs_budget = if ctx.is_red_doodle {
        Duration::from_millis(80)
    } else {
        Duration::from_millis(EXPLORER_FS_META_TOTAL_BUDGET_MS)
    };
    let resolution = resolve_elements_in_roots(
        &ctx.elements,
        ctx.primary_element.as_ref(),
        &search_roots,
        &filtered_shell_selection,
        fs_budget,
    );

    let effective_folder = current_folder.or_else(|| {
        search_roots
            .first()
            .map(|r| clean_display_path(&r.path))
    });

    build_explorer_adapter_output(
        ctx,
        is_desktop,
        effective_folder.as_deref(),
        tab_outcome.as_ref(),
        &signals,
        &resolution,
        &filtered_shell_selection,
        dropped_cross_tab,
    )
}

/// Enumerates ALL `Shell.Application.Windows()` tab objects sharing `ctx.hwnd` via existing
/// `BrokerRequest::RunPs51` (no `broker.rs` protocol modifications).
fn query_all_shell_windows_for_hwnd(ctx: &AdapterContext) -> Vec<ExplorerTabCandidate> {
    if ctx.hwnd == 0 {
        return Vec::new();
    }
    let hwnd = ctx.hwnd;
    let script = format!(
        r#"
$targetHwnd = [int64]{hwnd}
$shell = New-Object -ComObject Shell.Application
$tabs = New-Object System.Collections.Generic.List[object]
foreach ($w in $shell.Windows()) {{
  try {{
    if ([int64]$w.HWND -eq $targetHwnd -and $null -ne $w.Document -and $null -ne $w.Document.Folder) {{
      $p = ''
      try {{ $p = [string]$w.Document.Folder.Self.Path }} catch {{}}
      if (-not [string]::IsNullOrWhiteSpace($p)) {{
        $loc = ''
        try {{ $loc = [string]$w.LocationName }} catch {{}}
        $title = ''
        try {{ $title = [string]$w.Document.Folder.Title }} catch {{}}
        $sel = @()
        try {{ $sel = @($w.Document.SelectedItems() | ForEach-Object {{ $_.Path }} | Where-Object {{ $_ }}) }} catch {{}}
        $tabs.Add([ordered]@{{
          folder_path = $p
          location_name = $loc
          title = $title
          selected_paths = $sel
          source = 'shell_windows_enum'
        }})
      }}
    }}
  }} catch {{}}
}}
ConvertTo-Json -InputObject @($tabs) -Compress -Depth 4
"#
    );
    let resp = ctx.broker.call(BrokerRequest::RunPs51 {
        script,
        timeout_ms: MULTI_TAB_SHELL_ENUM_TIMEOUT_MS,
    });
    if !resp.ok || resp.text.trim().is_empty() {
        return Vec::new();
    }
    parse_explorer_folder_candidates(&resp.text, "shell_windows_enum")
}

#[derive(Debug, Default)]
struct ExplorerUiaProbe {
    active_tab: Option<String>,
    tab_names: Vec<String>,
    address_bar_raw: Option<String>,
    address_bar_path: Option<String>,
}

#[cfg(target_os = "windows")]
struct ComMtaGuard(bool);

#[cfg(target_os = "windows")]
impl ComMtaGuard {
    fn init() -> Self {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        Self(hr.is_ok())
    }
}

#[cfg(target_os = "windows")]
impl Drop for ComMtaGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                windows::Win32::System::Com::CoUninitialize();
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn create_explorer_budgeted_uia() -> Option<(uiautomation::UIAutomation, ComMtaGuard)> {
    use windows::core::Interface;
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, CUIAutomation8, ConnectionRecoveryBehaviorOptions_Enabled, IUIAutomation,
        IUIAutomation6,
    };

    let com = ComMtaGuard::init();
    let automation: IUIAutomation = unsafe {
        CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
            .or_else(|_| CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER))
            .ok()?
    };
    if let Ok(auto6) = automation.cast::<IUIAutomation6>() {
        unsafe {
            let _ =
                auto6.SetConnectionRecoveryBehavior(ConnectionRecoveryBehaviorOptions_Enabled);
            let _ = auto6.SetConnectionTimeout(EXPLORER_UIA_TIMEOUT_MS);
            let _ = auto6.SetTransactionTimeout(EXPLORER_UIA_TIMEOUT_MS);
        }
    }
    Some((uiautomation::UIAutomation::from(automation), com))
}

#[cfg(target_os = "windows")]
fn probe_explorer_uia_tab_context(
    hwnd: isize,
    pid: u32,
    wall_budget_ms: u64,
) -> ExplorerUiaProbe {
    use uiautomation::patterns::UISelectionItemPattern;
    use uiautomation::types::{ControlType, Handle as UiaHandle, TreeScope, UIProperty};

    let mut out = ExplorerUiaProbe::default();
    if hwnd == 0 || (pid != 0 && crate::pick::uia_fast::is_uia_forbidden_for_pid(pid)) {
        return out;
    }

    let started = Instant::now();
    let Some((automation, _com)) = create_explorer_budgeted_uia() else {
        return out;
    };
    let Ok(root) = automation.element_from_handle(UiaHandle::from(hwnd)) else {
        return out;
    };

    // 1. Probe Win11 Explorer top Tab strip (`TabItem` controls, prioritizing `TabViewItem`).
    if let Ok(tab_cond) = automation.create_property_condition(
        UIProperty::ControlType,
        (ControlType::TabItem as i32).into(),
        None,
    ) {
        if let Ok(tabs) = root.find_all(TreeScope::Descendants, &tab_cond) {
            let mut preferred_active: Option<String> = None;
            let mut fallback_active: Option<String> = None;
            for tab in tabs.into_iter().take(32) {
                if started.elapsed().as_millis() as u64 >= wall_budget_ms {
                    break;
                }
                let cls = tab.get_classname().unwrap_or_default();
                // Ignore Win10 Ribbon tabs (`NetUIRibbonTab`).
                if cls.eq_ignore_ascii_case("NetUIRibbonTab") {
                    continue;
                }
                let raw_name = tab.get_name().unwrap_or_default();
                let name = strip_invisible_formatting(&raw_name);
                if name.is_empty() {
                    continue;
                }
                let is_win11_tab = cls.contains("TabViewItem");
                if !out.tab_names.contains(&name) {
                    out.tab_names.push(name.clone());
                }
                let is_selected = tab
                    .get_pattern::<UISelectionItemPattern>()
                    .ok()
                    .and_then(|sp| sp.is_selected().ok())
                    .unwrap_or(false);
                if is_selected {
                    if is_win11_tab {
                        preferred_active = Some(name);
                    } else if fallback_active.is_none() {
                        fallback_active = Some(name);
                    }
                }
            }
            out.active_tab = preferred_active.or(fallback_active);
        }
    }

    // 2. Probe classic Win10 / Win11 22H2 address ToolBar (`AutomationId == "1001"` / `ToolbarWindow32`).
    if (started.elapsed().as_millis() as u64) < wall_budget_ms {
        if let Ok(tb_cond) = automation.create_property_condition(
            UIProperty::ControlType,
            (ControlType::ToolBar as i32).into(),
            None,
        ) {
            if let Ok(bars) = root.find_all(TreeScope::Descendants, &tb_cond) {
                for bar in bars.into_iter().take(16) {
                    if started.elapsed().as_millis() as u64 >= wall_budget_ms {
                        break;
                    }
                    let aid = bar.get_automation_id().unwrap_or_default();
                    let cls = bar.get_classname().unwrap_or_default();
                    let name = strip_invisible_formatting(&bar.get_name().unwrap_or_default());
                    let looks_like_address = aid == "1001"
                        || cls.eq_ignore_ascii_case("ToolbarWindow32")
                        || name.starts_with("地址:")
                        || name.starts_with("地址：")
                        || name.to_ascii_lowercase().starts_with("address:");
                    if looks_like_address && !name.is_empty() {
                        if let Some(parsed) = parse_address_bar_text(&name) {
                            out.address_bar_raw = Some(name);
                            out.address_bar_path = Some(parsed);
                            break;
                        } else if out.address_bar_raw.is_none() {
                            out.address_bar_raw = Some(name);
                        }
                    }
                }
            }
        }
    }

    // 3. Probe Win11 23H2/24H2 WinUI3 Address Bar `Edit` / `AutoSuggestBox` if path still unresolved.
    if out.address_bar_path.is_none() && (started.elapsed().as_millis() as u64) < wall_budget_ms {
        if let Ok(edit_cond) = automation.create_property_condition(
            UIProperty::ControlType,
            (ControlType::Edit as i32).into(),
            None,
        ) {
            if let Ok(edits) = root.find_all(TreeScope::Descendants, &edit_cond) {
                for ed in edits.into_iter().take(16) {
                    if started.elapsed().as_millis() as u64 >= wall_budget_ms {
                        break;
                    }
                    let name_lower = ed.get_name().unwrap_or_default().to_ascii_lowercase();
                    let aid_lower = ed
                        .get_automation_id()
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    let looks_like_addr = name_lower.contains("address")
                        || name_lower.contains("地址")
                        || aid_lower.contains("address")
                        || aid_lower == "textbox"
                        || aid_lower.contains("autosuggest");
                    if !looks_like_addr {
                        continue;
                    }
                    let val_str = ed
                        .get_property_value(UIProperty::ValueValue)
                        .ok()
                        .map(|v| crate::pick::clean_uia_variant_string(&v.to_string()))
                        .unwrap_or_default();
                    let candidate_text = if !val_str.is_empty() {
                        val_str
                    } else {
                        ed.get_name().unwrap_or_default()
                    };
                    let cleaned = strip_invisible_formatting(&candidate_text);
                    if cleaned.is_empty() {
                        continue;
                    }
                    if let Some(parsed) = parse_address_bar_text(&cleaned) {
                        out.address_bar_raw = Some(cleaned);
                        out.address_bar_path = Some(parsed);
                        break;
                    } else if out.address_bar_raw.is_none() {
                        out.address_bar_raw = Some(cleaned);
                    }
                }
            }
        }
    }

    // 4. Probe Win11 WinUI3 `BreadcrumbBar` segments if address path is still unresolved.
    if out.address_bar_path.is_none() && (started.elapsed().as_millis() as u64) < wall_budget_ms {
        if let Ok(bc_cond) = automation.create_property_condition(
            UIProperty::AutomationId,
            "BreadcrumbBar".into(),
            None,
        ) {
            if let Ok(bc_root) = root.find_first(TreeScope::Descendants, &bc_cond) {
                if let Ok(true_cond) = automation.create_true_condition() {
                    if let Ok(nodes) = bc_root.find_all(TreeScope::Descendants, &true_cond) {
                        let mut segs: Vec<String> = Vec::new();
                        for node in nodes.into_iter().take(24) {
                            if started.elapsed().as_millis() as u64 >= wall_budget_ms {
                                break;
                            }
                            let ct = node.get_control_type().ok();
                            if !matches!(
                                ct,
                                Some(ControlType::Button | ControlType::ListItem | ControlType::Text)
                            ) {
                                continue;
                            }
                            let seg = strip_invisible_formatting(&node.get_name().unwrap_or_default());
                            if !seg.is_empty() && segs.last().map(String::as_str) != Some(seg.as_str())
                            {
                                segs.push(seg);
                            }
                        }
                        if !segs.is_empty() {
                            let joined = segs.join(" > ");
                            if let Some(parsed) = parse_breadcrumb_segments(&segs) {
                                out.address_bar_raw = Some(joined);
                                out.address_bar_path = Some(parsed);
                            } else if out.address_bar_raw.is_none() {
                                out.address_bar_raw = Some(joined);
                            }
                        }
                    }
                }
            }
        }
    }

    out
}

#[cfg(not(target_os = "windows"))]
fn probe_explorer_uia_tab_context(
    _hwnd: isize,
    _pid: u32,
    _wall_budget_ms: u64,
) -> ExplorerUiaProbe {
    ExplorerUiaProbe::default()
}

#[cfg(target_os = "windows")]
fn query_hwnd_screen_rect(hwnd: isize) -> Option<ScreenRect> {
    use std::ffi::c_void;
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

    if hwnd == 0 {
        return None;
    }
    let mut rc = RECT::default();
    let ok = unsafe { GetWindowRect(HWND(hwnd as *mut c_void), &mut rc).is_ok() };
    if !ok {
        return None;
    }
    let w = rc.right - rc.left;
    let h = rc.bottom - rc.top;
    (w > 0 && h > 0).then_some(ScreenRect {
        x: rc.left,
        y: rc.top,
        w,
        h,
    })
}

#[cfg(not(target_os = "windows"))]
fn query_hwnd_screen_rect(_hwnd: isize) -> Option<ScreenRect> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct TempTestDir(PathBuf);

    impl TempTestDir {
        fn new(tag: &str) -> Self {
            static SEQ: AtomicU64 = AtomicU64::new(1);
            let seq = SEQ.fetch_add(1, Ordering::Relaxed);
            let pid = std::process::id();
            let dir = std::env::temp_dir().join(format!("atp-m5-explorer-{tag}-{pid}-{seq}"));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("create temp test dir");
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempTestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn make_list_item(name: &str, rect: ScreenRect, help_text: &str) -> UiaElementInfo {
        UiaElementInfo {
            name: name.to_string(),
            control_type: "ListItem".to_string(),
            rect,
            help_text: help_text.to_string(),
            ..Default::default()
        }
    }

    fn desktop_ctx(elements: Vec<UiaElementInfo>, gesture: PickGestureKind) -> AdapterContext {
        let mut ctx = AdapterContext {
            window_class: "Progman".to_string(),
            window_title: "Program Manager".to_string(),
            primary_element: elements.first().cloned(),
            elements,
            gesture,
            ..Default::default()
        };
        ctx.proc_meta.exe_name = "explorer.exe".to_string();
        ctx.proc_meta.pid = 4200;
        ctx
    }

    fn cabinet_ctx(
        window_title: &str,
        elements: Vec<UiaElementInfo>,
        gesture: PickGestureKind,
    ) -> AdapterContext {
        let mut ctx = AdapterContext {
            window_class: "CabinetWClass".to_string(),
            window_title: window_title.to_string(),
            primary_element: elements.first().cloned(),
            elements,
            gesture,
            ..Default::default()
        };
        ctx.proc_meta.exe_name = "explorer.exe".to_string();
        ctx.proc_meta.pid = 4300;
        ctx
    }

    #[test]
    fn batch_resolves_four_desktop_folders_with_fs_meta_dedup_order_and_display_name() {
        let user_desktop = TempTestDir::new("desktop-4dirs");
        let d1 = user_desktop.path().join("项目A");
        let d2 = user_desktop.path().join("设计稿");
        let d3 = user_desktop.path().join("财务报表");
        let d4 = user_desktop.path().join("归档资料");
        fs::create_dir_all(d1.join("sub1")).unwrap();
        fs::write(d1.join("a.txt"), b"hello world").unwrap();
        fs::write(d1.join("b.txt"), b"12345").unwrap();
        fs::create_dir_all(&d2).unwrap();
        fs::write(d2.join("cover.png"), vec![0u8; 256]).unwrap();
        fs::create_dir_all(&d3).unwrap();
        fs::create_dir_all(d4.join("2025")).unwrap();
        fs::create_dir_all(d4.join("2026")).unwrap();

        let r1 = ScreenRect { x: 20, y: 20, w: 80, h: 90 };
        let r2 = ScreenRect { x: 120, y: 20, w: 80, h: 90 };
        let r3 = ScreenRect { x: 220, y: 20, w: 80, h: 90 };
        let r4 = ScreenRect { x: 320, y: 20, w: 80, h: 90 };
        let elements = vec![
            make_list_item("项目A", r1, ""),
            make_list_item("设计稿", r2, ""),
            // Duplicate of first element should be deduplicated while preserving order.
            make_list_item("项目A", r1, ""),
            make_list_item("财务报表", r3, ""),
            make_list_item("归档资料", r4, ""),
        ];
        let ctx = desktop_ctx(elements, PickGestureKind::Lasso);
        let roots = vec![SearchRoot {
            path: user_desktop.path().to_path_buf(),
            kind: SearchRootKind::UserDesktop,
        }];

        let resolution = resolve_elements_in_roots(
            &ctx.elements,
            ctx.primary_element.as_ref(),
            &roots,
            &[],
            Duration::from_millis(240),
        );
        assert_eq!(resolution.items.len(), 4);
        assert_eq!(resolution.items[0].path, d1);
        assert_eq!(resolution.items[1].path, d2);
        assert_eq!(resolution.items[2].path, d3);
        assert_eq!(resolution.items[3].path, d4);

        let m1 = resolution.items[0].fs_meta.as_ref().expect("d1 fs_meta");
        assert_eq!(m1.kind, ExplorerItemKind::Directory);
        assert_eq!(m1.direct_child_count, Some(3));
        assert_eq!(m1.direct_dir_count, 1);
        assert_eq!(m1.direct_file_count, 2);
        assert_eq!(m1.size_bytes, 16);
        assert!(m1.modified_epoch_secs.is_some());
        assert!(m1.modified_utc.as_deref().is_some_and(|s| s.ends_with('Z')));

        let m2 = resolution.items[1].fs_meta.as_ref().expect("d2 fs_meta");
        assert_eq!(m2.direct_child_count, Some(1));
        assert_eq!(m2.size_bytes, 256);

        let m3 = resolution.items[2].fs_meta.as_ref().expect("d3 fs_meta");
        assert_eq!(m3.direct_child_count, Some(0));

        let m4 = resolution.items[3].fs_meta.as_ref().expect("d4 fs_meta");
        assert_eq!(m4.direct_child_count, Some(2));
        assert_eq!(m4.direct_dir_count, 2);

        let out = build_explorer_adapter_output(
            &ctx,
            true,
            Some(&user_desktop.path().to_string_lossy()),
            None,
            &ExplorerTabSignals::default(),
            &resolution,
            &[],
            0,
        )
        .expect("adapter output");

        assert_eq!(out.display_name.as_deref(), Some("桌面·4项"));
        assert_eq!(out.paths.len(), 4);
        assert_eq!(out.paths[0], clean_display_path(&d1));
        assert_eq!(out.paths[1], clean_display_path(&d2));
        assert_eq!(out.paths[2], clean_display_path(&d3));
        assert_eq!(out.paths[3], clean_display_path(&d4));
        assert!(out.lines.iter().any(|l| l.contains("direct_children=3")));
        assert!(out.lines.iter().any(|l| l.contains("modified=")));
        assert!(matches!(
            out.geometry,
            Some(CapturedGeometry::MultiNode { ref nodes }) if nodes.len() == 4
        ));
        let cua = out.cua_hint.as_ref().expect("cua_hint preserved");
        assert_eq!(cua.delivery_mode, "background");
        assert_eq!(cua.name, "桌面·4项");
        assert_eq!(cua.menu_path, vec!["桌面".to_string()]);
    }

    #[test]
    fn resolves_hidden_extensions_via_case_insensitive_file_stem() {
        let dir = TempTestDir::new("hidden-ext");
        let f1 = dir.path().join("QuarterlyReport.XLSX");
        let f2 = dir.path().join("v1.2.spec.pdf");
        let f3 = dir.path().join("README.md");
        fs::write(&f1, vec![1u8; 1024]).unwrap();
        fs::write(&f2, vec![2u8; 2048]).unwrap();
        fs::write(&f3, b"# Hello").unwrap();

        let elements = vec![
            make_list_item("quarterlyreport", ScreenRect { x: 10, y: 10, w: 90, h: 24 }, ""),
            make_list_item("V1.2.SPEC", ScreenRect { x: 10, y: 40, w: 90, h: 24 }, ""),
            make_list_item("readme", ScreenRect { x: 10, y: 70, w: 90, h: 24 }, ""),
        ];
        let ctx = cabinet_ctx("Reports - 文件资源管理器", elements, PickGestureKind::Box);
        let roots = vec![SearchRoot {
            path: dir.path().to_path_buf(),
            kind: SearchRootKind::ActiveFolder,
        }];

        let resolution = resolve_elements_in_roots(
            &ctx.elements,
            ctx.primary_element.as_ref(),
            &roots,
            &[],
            Duration::from_millis(200),
        );
        assert_eq!(resolution.items.len(), 3);
        assert_eq!(resolution.items[0].path, f1);
        assert_eq!(resolution.items[0].match_kind, StemMatchKind::HiddenExtension);
        assert_eq!(resolution.items[0].fs_meta.as_ref().unwrap().size_bytes, 1024);
        assert_eq!(resolution.items[1].path, f2);
        assert_eq!(resolution.items[1].match_kind, StemMatchKind::HiddenExtension);
        assert_eq!(resolution.items[2].path, f3);
        assert_eq!(resolution.items[2].match_kind, StemMatchKind::HiddenExtension);

        // Single-item tap emits the exact resolved filename as `display_name`.
        let single_ctx = cabinet_ctx(
            "Reports - 文件资源管理器",
            vec![ctx.elements[1].clone()],
            PickGestureKind::Tap,
        );
        let single_res = resolve_elements_in_roots(
            &single_ctx.elements,
            single_ctx.primary_element.as_ref(),
            &roots,
            &[],
            Duration::from_millis(120),
        );
        let single_out = build_explorer_adapter_output(
            &single_ctx,
            false,
            Some(&dir.path().to_string_lossy()),
            None,
            &ExplorerTabSignals::default(),
            &single_res,
            &[],
            0,
        )
        .expect("single output");
        assert_eq!(single_out.display_name.as_deref(), Some("v1.2.spec.pdf"));
        assert_eq!(single_out.paths, vec![clean_display_path(&f2)]);
    }

    #[test]
    fn resolves_public_desktop_lnk_alongside_user_desktop_items() {
        let user_desk = TempTestDir::new("user-desk");
        let pub_desk = TempTestDir::new("public-desk");

        let work_dir = user_desk.path().join("工作区");
        let notes = user_desk.path().join("notes.txt");
        let user_shared = user_desk.path().join("SharedApp.lnk");
        let pub_chrome = pub_desk.path().join("Google Chrome.lnk");
        let pub_wechat = pub_desk.path().join("微信.lnk");
        let pub_shared = pub_desk.path().join("SharedApp.lnk");

        fs::create_dir_all(&work_dir).unwrap();
        fs::write(&notes, b"todo").unwrap();
        fs::write(&user_shared, b"user-lnk").unwrap();
        fs::write(&pub_chrome, b"public-chrome-lnk").unwrap();
        fs::write(&pub_wechat, b"public-wechat-lnk").unwrap();
        fs::write(&pub_shared, b"public-shared-lnk").unwrap();

        let roots = build_desktop_search_roots(
            Some(&user_desk.path().to_string_lossy()),
            &[user_desk.path().to_path_buf()],
            &[pub_desk.path().to_path_buf()],
        );
        assert_eq!(roots.len(), 2);
        assert_eq!(roots[0].kind, SearchRootKind::UserDesktop);
        assert_eq!(roots[1].kind, SearchRootKind::PublicDesktop);

        let elements = vec![
            make_list_item("工作区", ScreenRect { x: 10, y: 10, w: 64, h: 72 }, ""),
            make_list_item("notes", ScreenRect { x: 90, y: 10, w: 64, h: 72 }, ""),
            make_list_item("Google Chrome", ScreenRect { x: 170, y: 10, w: 64, h: 72 }, ""),
            make_list_item("微信", ScreenRect { x: 250, y: 10, w: 64, h: 72 }, ""),
        ];
        let ctx = desktop_ctx(elements, PickGestureKind::Lasso);

        let res = resolve_elements_in_roots(
            &ctx.elements,
            ctx.primary_element.as_ref(),
            &roots,
            &[],
            Duration::from_millis(200),
        );
        assert_eq!(res.items.len(), 4);
        assert_eq!(res.items[0].path, work_dir);
        assert_eq!(res.items[1].path, notes);
        assert_eq!(res.items[2].path, pub_chrome);
        assert_eq!(res.items[2].source, SearchRootKind::PublicDesktop);
        assert_eq!(res.items[2].match_kind, StemMatchKind::ShortcutLnk);
        assert_eq!(
            res.items[2].fs_meta.as_ref().unwrap().kind,
            ExplorerItemKind::Shortcut
        );
        assert_eq!(res.items[3].path, pub_wechat);
        assert_eq!(res.items[3].source, SearchRootKind::PublicDesktop);

        let out = build_explorer_adapter_output(
            &ctx,
            true,
            Some(&user_desk.path().to_string_lossy()),
            None,
            &ExplorerTabSignals::default(),
            &res,
            &[],
            0,
        )
        .expect("desktop output");
        assert_eq!(out.display_name.as_deref(), Some("桌面·4项"));
        assert_eq!(out.paths.len(), 4);
        assert!(out.lines.iter().any(|l| l.contains("source=public_desktop")));

        // Duplicate `.lnk` in both user and public desktop prefers user desktop.
        let shared_el = vec![make_list_item(
            "SharedApp",
            ScreenRect { x: 10, y: 100, w: 64, h: 72 },
            "",
        )];
        let shared_res = resolve_elements_in_roots(
            &shared_el,
            shared_el.first(),
            &roots,
            &[],
            Duration::from_millis(100),
        );
        assert_eq!(shared_res.items.len(), 1);
        assert_eq!(shared_res.items[0].path, user_shared);
        assert_eq!(shared_res.items[0].source, SearchRootKind::UserDesktop);
        assert_eq!(shared_res.items[0].alternative_paths, vec![pub_shared]);
    }

    #[test]
    fn disambiguates_multi_extension_stems_via_type_hint_lnk_priority_shell_selection_and_ambiguous_hint()
    {
        let dir = TempTestDir::new("multi-ext");
        let demo_docx = dir.path().join("demo.docx");
        let demo_pdf = dir.path().join("demo.pdf");
        let tool_lnk = dir.path().join("tool.lnk");
        let tool_txt = dir.path().join("tool.txt");
        fs::write(&demo_docx, b"docx-content").unwrap();
        fs::write(&demo_pdf, b"pdf-content-longer").unwrap();
        fs::write(&tool_lnk, b"lnk-shortcut").unwrap();
        fs::write(&tool_txt, b"plain-text").unwrap();

        let roots = vec![SearchRoot {
            path: dir.path().to_path_buf(),
            kind: SearchRootKind::ActiveFolder,
        }];

        // 1. Ambiguous `demo.docx` vs `demo.pdf` without hint emits explicit candidate hint + both paths.
        let ambig_el = vec![make_list_item(
            "demo",
            ScreenRect { x: 10, y: 10, w: 120, h: 24 },
            "",
        )];
        let ambig_ctx = cabinet_ctx("Work - File Explorer", ambig_el, PickGestureKind::Tap);
        let ambig_res = resolve_elements_in_roots(
            &ambig_ctx.elements,
            ambig_ctx.primary_element.as_ref(),
            &roots,
            &[],
            Duration::from_millis(150),
        );
        assert_eq!(ambig_res.items.len(), 1);
        assert_eq!(ambig_res.items[0].match_kind, StemMatchKind::AmbiguousMultiExt);
        assert_eq!(ambig_res.items[0].path, demo_docx);
        assert_eq!(ambig_res.items[0].alternative_paths, vec![demo_pdf.clone()]);

        let ambig_out = build_explorer_adapter_output(
            &ambig_ctx,
            false,
            Some(&dir.path().to_string_lossy()),
            None,
            &ExplorerTabSignals::default(),
            &ambig_res,
            &[],
            0,
        )
        .expect("ambiguous output");
        assert_eq!(ambig_out.display_name.as_deref(), Some("demo"));
        assert_eq!(ambig_out.paths.len(), 2);
        assert!(ambig_out.paths.contains(&clean_display_path(&demo_docx)));
        assert!(ambig_out.paths.contains(&clean_display_path(&demo_pdf)));
        assert!(ambig_out.lines.iter().any(|l| {
            l.contains("explorer_ambiguous_stem")
                && l.contains("demo.docx")
                && l.contains("demo.pdf")
        }));

        // 2. UIA type hint disambiguates `demo` -> `demo.pdf`.
        let pdf_hint_el = vec![make_list_item(
            "demo",
            ScreenRect { x: 10, y: 10, w: 120, h: 24 },
            "类型: Adobe Acrobat PDF 文件",
        )];
        let pdf_ctx = cabinet_ctx("Work - File Explorer", pdf_hint_el, PickGestureKind::Tap);
        let pdf_res = resolve_elements_in_roots(
            &pdf_ctx.elements,
            pdf_ctx.primary_element.as_ref(),
            &roots,
            &[],
            Duration::from_millis(150),
        );
        assert_eq!(pdf_res.items[0].path, demo_pdf);
        assert_eq!(
            pdf_res.items[0].match_kind,
            StemMatchKind::TypeHintDisambiguated
        );
        let pdf_out = build_explorer_adapter_output(
            &pdf_ctx,
            false,
            Some(&dir.path().to_string_lossy()),
            None,
            &ExplorerTabSignals::default(),
            &pdf_res,
            &[],
            0,
        )
        .expect("pdf disambiguated output");
        assert_eq!(pdf_out.display_name.as_deref(), Some("demo.pdf"));
        assert_eq!(pdf_out.paths, vec![clean_display_path(&demo_pdf)]);

        // 3. UIA type hint disambiguates `demo` -> `demo.docx`.
        let docx_hint_el = vec![make_list_item(
            "demo",
            ScreenRect { x: 10, y: 10, w: 120, h: 24 },
            "Type: Microsoft Word Document",
        )];
        let docx_res = resolve_elements_in_roots(
            &docx_hint_el,
            docx_hint_el.first(),
            &roots,
            &[],
            Duration::from_millis(150),
        );
        assert_eq!(docx_res.items[0].path, demo_docx);
        assert_eq!(
            docx_res.items[0].match_kind,
            StemMatchKind::TypeHintDisambiguated
        );

        // 4. `.lnk` shortcut priority wins over `.txt` when no type hint is present.
        let lnk_el = vec![make_list_item(
            "tool",
            ScreenRect { x: 10, y: 50, w: 120, h: 24 },
            "",
        )];
        let lnk_res = resolve_elements_in_roots(
            &lnk_el,
            lnk_el.first(),
            &roots,
            &[],
            Duration::from_millis(150),
        );
        assert_eq!(lnk_res.items[0].path, tool_lnk);
        assert_eq!(lnk_res.items[0].match_kind, StemMatchKind::ShortcutLnk);
        assert_eq!(lnk_res.items[0].alternative_paths, vec![tool_txt.clone()]);

        // 5. Explicit text type hint overrides `.lnk` priority and picks `tool.txt`.
        let txt_hint_el = vec![make_list_item(
            "tool",
            ScreenRect { x: 10, y: 50, w: 120, h: 24 },
            "类型: 文本文档",
        )];
        let txt_res = resolve_elements_in_roots(
            &txt_hint_el,
            txt_hint_el.first(),
            &roots,
            &[],
            Duration::from_millis(150),
        );
        assert_eq!(txt_res.items[0].path, tool_txt);
        assert_eq!(
            txt_res.items[0].match_kind,
            StemMatchKind::TypeHintDisambiguated
        );

        // 6. Active-tab `ShellSelection` disambiguates `demo` -> `demo.pdf`.
        let sel_res = resolve_elements_in_roots(
            &ambig_ctx.elements,
            ambig_ctx.primary_element.as_ref(),
            &roots,
            &[clean_display_path(&demo_pdf)],
            Duration::from_millis(150),
        );
        assert_eq!(sel_res.items[0].path, demo_pdf);
        assert_eq!(
            sel_res.items[0].match_kind,
            StemMatchKind::ShellSelectionDisambiguated
        );
    }

    #[test]
    fn disambiguates_win11_multitab_cabinet_candidates_and_filters_cross_tab_selection() {
        let root = TempTestDir::new("win11-tabs");
        let tab1_docs = root.path().join("Documents");
        let tab2_projects = root.path().join("Projects");
        let tab3_downloads = root.path().join("Downloads");
        let proj_a_src = root.path().join("ProjA").join("src");
        let proj_b_src = root.path().join("ProjB").join("src");
        fs::create_dir_all(&tab1_docs).unwrap();
        fs::create_dir_all(&tab2_projects).unwrap();
        fs::create_dir_all(&tab3_downloads).unwrap();
        fs::create_dir_all(&proj_a_src).unwrap();
        fs::create_dir_all(&proj_b_src).unwrap();
        fs::write(tab1_docs.join("stale_tab1.txt"), b"stale").unwrap();
        fs::write(tab2_projects.join("alpha.rs"), b"fn a(){}").unwrap();
        fs::write(tab2_projects.join("beta.rs"), b"fn b(){}").unwrap();
        fs::write(proj_a_src.join("a_only.rs"), b"a").unwrap();
        fs::write(proj_b_src.join("b_only.rs"), b"b").unwrap();

        // Title & address-bar parsers.
        assert_eq!(
            parse_window_title_tab_name("Projects 和另外 2 个标签页 - 文件资源管理器"),
            (Some("Projects".to_string()), true)
        );
        assert_eq!(
            parse_window_title_tab_name("Downloads and 2 more tabs - File Explorer"),
            (Some("Downloads".to_string()), true)
        );
        assert_eq!(
            parse_window_title_tab_name("Program Manager"),
            (None, false)
        );
        assert_eq!(
            parse_address_bar_text("地址: D:\\Work\\Projects"),
            Some(r"D:\Work\Projects".to_string())
        );
        assert_eq!(
            parse_address_bar_text("此电脑 > 本地磁盘 (D:) > Work > Projects"),
            Some(r"D:\Work\Projects".to_string())
        );

        // Case A: Multi-tab window where broker returned Tab #1 (`Documents`) first, but Tab #2 (`Projects`) is active.
        let candidates = vec![
            ExplorerTabCandidate {
                folder_path: clean_display_path(&tab1_docs),
                location_name: Some("Documents".to_string()),
                source: "shell_windows_enum".to_string(),
                selected_paths: vec![clean_display_path(&tab1_docs.join("stale_tab1.txt"))],
                ..Default::default()
            },
            ExplorerTabCandidate {
                folder_path: clean_display_path(&tab2_projects),
                location_name: Some("Projects".to_string()),
                source: "shell_windows_enum".to_string(),
                selected_paths: vec![clean_display_path(&tab2_projects.join("alpha.rs"))],
                ..Default::default()
            },
            ExplorerTabCandidate {
                folder_path: clean_display_path(&tab3_downloads),
                location_name: Some("Downloads".to_string()),
                source: "shell_windows_enum".to_string(),
                ..Default::default()
            },
        ];
        let signals = ExplorerTabSignals {
            uia_active_tab: Some("Projects".to_string()),
            uia_tab_names: vec![
                "Documents".to_string(),
                "Projects".to_string(),
                "Downloads".to_string(),
            ],
            uia_address_bar_raw: Some(format!("地址: {}", clean_display_path(&tab2_projects))),
            uia_address_bar_path: Some(clean_display_path(&tab2_projects)),
            window_title_tab: Some("Projects".to_string()),
            is_multi_tab: true,
        };
        let outcome = disambiguate_tab_candidates(
            &candidates,
            &signals,
            &["alpha".to_string(), "beta".to_string()],
        )
        .expect("tab outcome");
        assert_eq!(outcome.chosen.folder_path, clean_display_path(&tab2_projects));
        assert!(outcome.matched_active_signal);
        assert_eq!(outcome.candidate_count, 3);

        // Case B: Localized CN tab title (`"下载"`) matches English `Downloads` folder.
        let cn_signals = ExplorerTabSignals {
            uia_active_tab: Some("下载".to_string()),
            window_title_tab: Some("下载".to_string()),
            is_multi_tab: true,
            ..Default::default()
        };
        let cn_outcome = disambiguate_tab_candidates(&candidates, &cn_signals, &[])
            .expect("cn alias tab outcome");
        assert_eq!(
            cn_outcome.chosen.folder_path,
            clean_display_path(&tab3_downloads)
        );
        assert!(cn_outcome.matched_active_signal);

        // Case C: Two tabs with identical leaf name `"src"` (`ProjA\src` vs `ProjB\src`),
        // disambiguated by filesystem item evidence (`b_only.rs`) even without address bar path!
        let same_leaf_cands = vec![
            ExplorerTabCandidate {
                folder_path: clean_display_path(&proj_a_src),
                location_name: Some("src".to_string()),
                source: "shell_windows_enum".to_string(),
                ..Default::default()
            },
            ExplorerTabCandidate {
                folder_path: clean_display_path(&proj_b_src),
                location_name: Some("src".to_string()),
                source: "shell_windows_enum".to_string(),
                ..Default::default()
            },
        ];
        let same_leaf_signals = ExplorerTabSignals {
            uia_active_tab: Some("src".to_string()),
            is_multi_tab: true,
            ..Default::default()
        };
        let same_leaf_outcome = disambiguate_tab_candidates(
            &same_leaf_cands,
            &same_leaf_signals,
            &["b_only".to_string()],
        )
        .expect("same-leaf outcome");
        assert_eq!(
            same_leaf_outcome.chosen.folder_path,
            clean_display_path(&proj_b_src)
        );

        // Case D: Single stale Tab #1 candidate from `BrokerRequest::ExplorerFolder` flags mismatch.
        let stale_only = vec![ExplorerTabCandidate {
            folder_path: clean_display_path(&tab1_docs),
            source: "broker_explorer_folder".to_string(),
            ..Default::default()
        }];
        let stale_outcome = disambiguate_tab_candidates(&stale_only, &signals, &[])
            .expect("stale outcome");
        assert!(!stale_outcome.matched_active_signal);

        // Case E: Cross-tab `ShellSelection` filter rejects Tab #1's selected file when Tab #2 is active.
        let active_roots = vec![SearchRoot {
            path: tab2_projects.clone(),
            kind: SearchRootKind::ActiveFolder,
        }];
        let mixed_shell_sel = vec![
            clean_display_path(&tab1_docs.join("stale_tab1.txt")),
            clean_display_path(&tab2_projects.join("alpha.rs")),
        ];
        let (filtered, dropped) = filter_shell_selection_for_roots(&mixed_shell_sel, &active_roots);
        assert_eq!(dropped, 1);
        assert_eq!(filtered, vec![clean_display_path(&tab2_projects.join("alpha.rs"))]);

        // Case F: Multi-item folder display_name formats as `<folder>·N项`.
        let els = vec![
            make_list_item("alpha", ScreenRect { x: 10, y: 10, w: 80, h: 22 }, ""),
            make_list_item("beta", ScreenRect { x: 10, y: 40, w: 80, h: 22 }, ""),
        ];
        let ctx = cabinet_ctx(
            "Projects 和另外 2 个标签页 - 文件资源管理器",
            els,
            PickGestureKind::Box,
        );
        let batch = resolve_elements_in_roots(
            &ctx.elements,
            ctx.primary_element.as_ref(),
            &active_roots,
            &filtered,
            Duration::from_millis(120),
        );
        let out = build_explorer_adapter_output(
            &ctx,
            false,
            Some(&clean_display_path(&tab2_projects)),
            Some(&outcome),
            &signals,
            &batch,
            &filtered,
            dropped,
        )
        .expect("tab2 output");
        assert_eq!(out.display_name.as_deref(), Some("Projects·2项"));
        assert_eq!(out.paths.len(), 2);
        assert!(out
            .lines
            .iter()
            .any(|l| l.contains("explorer_shell_selection_filtered: ignored=1")));
        assert!(out
            .lines
            .iter()
            .any(|l| l.contains("explorer_tab_disambiguated:")));
    }

    #[test]
    fn matches_explorer_classes_and_formats_utc_timestamps() {
        let mut ctx = AdapterContext::default();
        ctx.proc_meta.exe_name = "Explorer.EXE".to_string();
        assert!(matches(&ctx));

        ctx.proc_meta.exe_name = "other.exe".to_string();
        for cls in ["CabinetWClass", "ExploreWClass", "Progman", "WorkerW", "Desktop"] {
            ctx.window_class = cls.to_string();
            assert!(matches(&ctx), "expected class {cls} to match");
        }
        ctx.window_class = "Notepad".to_string();
        assert!(!matches(&ctx));

        assert_eq!(epoch_secs_to_iso8601_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(
            epoch_secs_to_iso8601_utc(1_709_210_096),
            "2024-02-29T12:34:56Z"
        );
        assert_eq!(
            format_explorer_display_name(true, None, None, &[], &[]),
            Some("桌面".to_string())
        );

        // Multi-line & JSON candidate parsing for `ExplorerFolder` / multi-tab outputs.
        let multiline = parse_explorer_folder_candidates(
            "D:\\TabOne\r\nD:\\TabTwo\n",
            "broker_explorer_folder",
        );
        assert_eq!(multiline.len(), 2);
        assert_eq!(multiline[0].folder_path, r"D:\TabOne");
        assert_eq!(multiline[1].folder_path, r"D:\TabTwo");

        let json_objs = parse_explorer_folder_candidates(
            r#"[{"folder_path":"D:\\Work\\A","location_name":"A","selected_paths":["D:\\Work\\A\\f.txt"]},{"path":"D:\\Work\\B","locationName":"B"}]"#,
            "shell_windows_enum",
        );
        assert_eq!(json_objs.len(), 2);
        assert_eq!(json_objs[0].selected_paths, vec![r"D:\Work\A\f.txt"]);
        assert_eq!(json_objs[1].location_name.as_deref(), Some("B"));
    }
}
