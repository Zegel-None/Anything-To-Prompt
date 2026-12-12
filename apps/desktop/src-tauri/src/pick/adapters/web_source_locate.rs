//! Local `file:///` HTML element locator & `localhost` millisecond component reverse-search
//! engine (Wave M5 slice `m5-web-locate`).
//!
//! Design invariants:
//! - Strictly read-only, zero browser extensions, zero shell commands, zero `unsafe` blocks.
//! - Uses only Rust standard library + existing crate dependencies (`url`, `serde`, `log`).
//! - Hard wall-clock budget (`DEFAULT_LOCATE_BUDGET_MS = 180ms`) cooperatively checked during both
//!   directory indexing and concurrent content scanning; on timeout returns best match found so far
//!   or `None`.
//! - Strictly skips `node_modules`, `.git`, `dist`, `.next`, `target`, `build`, `out` (and common
//!   frontend build/cache directories) before descending, and never follows symlinks.

use crate::pick::adapters::AdapterContext;
use crate::pick::process::{find_listening_pid_for_tcp_port, read_process_cwd};
use crate::pick::UiaElementInfo;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, UNIX_EPOCH};
use url::Url;

/// Default total wall-clock budget for `localhost` component reverse-search and `file:///` locate.
pub const DEFAULT_LOCATE_BUDGET_MS: u64 = 180;
/// Maximum number of project roots retained in the in-memory LRU file index.
pub const MAX_LRU_PROJECTS: usize = 8;

/// TTL before a cached project file list is refreshed from disk.
const INDEX_TTL: Duration = Duration::from_secs(20);
/// Maximum number of source files indexed per project root.
const MAX_INDEXED_FILES_PER_PROJECT: usize = 5_000;
/// Maximum directory depth walked relative to the project root.
const MAX_WALK_DEPTH: usize = 12;
/// Maximum file size (bytes) read for `localhost` component scanning.
const MAX_COMPONENT_FILE_BYTES: u64 = 512 * 1024;
/// Maximum file size (bytes) read for `file:///` local HTML locating.
const MAX_HTML_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// Per-file size cap for retaining text in the in-memory content cache.
const MAX_CACHED_FILE_BYTES: usize = 128 * 1024;
/// Total UTF-8 text cache cap per indexed project root.
const MAX_PROJECT_CONTENT_CACHE_BYTES: usize = 4 * 1024 * 1024;
/// Minimum total score required for a `localhost` component match when DOM/text signals exist.
const MIN_COMPONENT_MATCH_SCORE: i32 = 45;
/// Minimum total score required for a `file:///` local HTML element match.
const MIN_HTML_MATCH_SCORE: i32 = 35;
/// Maximum snippet character count emitted in `outer_tag_snippet`.
const MAX_SNIPPET_CHARS: usize = 220;

const IGNORED_DIRS: &[&str] = &[
    "node_modules",
    ".git",
    "dist",
    ".next",
    "target",
    "build",
    "out",
    ".nuxt",
    ".svelte-kit",
    ".turbo",
    ".cache",
    ".vite",
    ".parcel-cache",
    ".output",
    ".vercel",
    ".astro",
    ".angular",
    ".expo",
    "coverage",
    "__pycache__",
    ".venv",
    "venv",
    "vendor",
    ".idea",
    ".vscode",
    ".hg",
    ".svn",
];

const PRIORITY_SOURCE_DIRS: &[&str] = &[
    "src",
    "app",
    "pages",
    "components",
    "views",
    "routes",
    "ui",
    "client",
    "web",
    "frontend",
    "apps",
    "packages",
];

const SUPPORTED_WEB_SOURCE_EXTS: &[&str] = &["tsx", "jsx", "vue", "svelte", "html", "htm"];

const HTML_VOID_TAGS: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

const BROWSER_INTERNAL_CLASSES: &[&str] = &[
    "chrome_widgetwin_1",
    "chrome_widgetwin_0",
    "chrome_renderwidgethosthwnd",
    "intermediate d3d window",
    "browserrootview",
    "rootview",
    "webview",
    "mozillawindowclass",
    "applicationframewindow",
    "document",
];

const UTILITY_CLASS_EXACT: &[&str] = &[
    "flex",
    "inline-flex",
    "grid",
    "inline-grid",
    "block",
    "inline-block",
    "inline",
    "hidden",
    "relative",
    "absolute",
    "fixed",
    "sticky",
    "static",
    "container",
    "row",
    "col",
    "active",
    "disabled",
    "selected",
    "open",
    "closed",
    "show",
    "fade",
    "border",
    "rounded",
    "shadow",
    "truncate",
    "sr-only",
    "contents",
    "group",
    "peer",
    "prose",
    "transition",
    "duration-150",
    "duration-200",
    "duration-300",
    "cursor-pointer",
    "select-none",
    "overflow-hidden",
    "overflow-auto",
    "items-center",
    "items-start",
    "items-end",
    "justify-between",
    "justify-center",
    "justify-start",
    "justify-end",
    "flex-col",
    "flex-row",
    "flex-1",
    "flex-wrap",
    "w-full",
    "h-full",
    "min-w-0",
    "shrink-0",
    "grow",
];

const UTILITY_CLASS_PREFIXES: &[&str] = &[
    "p-", "px-", "py-", "pt-", "pr-", "pb-", "pl-", "m-", "mx-", "my-", "mt-", "mr-", "mb-", "ml-",
    "gap-", "space-x-", "space-y-", "w-", "h-", "min-w-", "max-w-", "min-h-", "max-h-", "text-",
    "bg-", "border-", "rounded-", "shadow-", "font-", "leading-", "tracking-", "opacity-", "z-",
    "top-", "right-", "bottom-", "left-", "inset-", "grid-cols-", "col-span-", "sm:", "md:", "lg:",
    "xl:", "2xl:", "hover:", "focus:", "dark:",
];

const BROWSER_TITLE_SUFFIXES: &[&str] = &[
    " - google chrome",
    " - microsoft edge",
    " - microsoft\u{200b} edge",
    " — mozilla firefox",
    " - mozilla firefox",
    " - brave",
    " - vivaldi",
    " - opera",
    " - arc",
    " - zen browser",
    " - waterfox",
    " - chromium",
];

/// Classification of the located web source target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebSourceKind {
    LocalHtmlFile,
    LocalhostComponent,
}

impl WebSourceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::LocalHtmlFile => "local_html_file",
            Self::LocalhostComponent => "localhost_component",
        }
    }
}

/// Structured query signals extracted from the browser URL and picked UIA element(s).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WebLocateQuery {
    pub url: String,
    #[serde(default)]
    pub route_segments: Vec<String>,
    #[serde(default)]
    pub visible_texts: Vec<String>,
    #[serde(default)]
    pub element_ids: Vec<String>,
    #[serde(default)]
    pub class_names: Vec<String>,
    #[serde(default)]
    pub aria_labels: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_title: Option<String>,
}

/// Located web source file, 1-based line number, outer tag/line snippet, and diagnostic metrics.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebSourceMatch {
    pub kind: WebSourceKind,
    pub abs_path: PathBuf,
    pub rel_path: String,
    pub file_name: String,
    pub line: usize,
    pub location: String,
    pub outer_tag_snippet: String,
    pub score: i32,
    pub matched_signals: Vec<String>,
    pub elapsed_ms: u64,
    pub timed_out: bool,
    pub files_scanned: usize,
}

#[derive(Debug, Clone)]
struct IndexedFile {
    abs_path: PathBuf,
    rel_path: String,
    rel_path_lower: String,
    file_name: String,
    stem_lower: String,
    stem_tokens: Vec<String>,
    ext_lower: String,
    size_bytes: u64,
    mtime_secs: u64,
    is_test_like: bool,
}

#[derive(Debug, Clone)]
struct CachedFileText {
    mtime_secs: u64,
    size_bytes: u64,
    text: Arc<String>,
    lower: Arc<String>,
}

#[derive(Debug)]
struct CachedProjectIndex {
    root_key: String,
    indexed_at: Instant,
    complete: bool,
    files: Vec<IndexedFile>,
    content_cache: Mutex<ProjectContentCache>,
}

#[derive(Debug, Default)]
struct ProjectContentCache {
    entries: HashMap<String, CachedFileText>,
    total_bytes: usize,
}

#[derive(Debug, Default)]
struct ProjectLruCache {
    /// Ordered from least-recently-used (front) to most-recently-used (back).
    entries: VecDeque<Arc<CachedProjectIndex>>,
    max_entries: usize,
}

impl ProjectLruCache {
    fn new(max_entries: usize) -> Self {
        Self {
            entries: VecDeque::with_capacity(max_entries),
            max_entries: max_entries.max(1),
        }
    }

    fn get_fresh(&mut self, root_key: &str, now: Instant) -> Option<Arc<CachedProjectIndex>> {
        let pos = self
            .entries
            .iter()
            .position(|entry| entry.root_key == root_key)?;
        let entry = self.entries.remove(pos)?;
        if entry.complete && now.saturating_duration_since(entry.indexed_at) <= INDEX_TTL {
            let cloned = Arc::clone(&entry);
            self.entries.push_back(entry);
            Some(cloned)
        } else {
            None
        }
    }

    fn put(&mut self, entry: Arc<CachedProjectIndex>) {
        if let Some(pos) = self
            .entries
            .iter()
            .position(|existing| existing.root_key == entry.root_key)
        {
            self.entries.remove(pos);
        }
        while self.entries.len() >= self.max_entries {
            self.entries.pop_front();
        }
        self.entries.push_back(entry);
    }

    fn clear(&mut self) {
        self.entries.clear();
    }

    fn len(&self) -> usize {
        self.entries.len()
    }
}

static GLOBAL_INDEX_CACHE: OnceLock<Mutex<ProjectLruCache>> = OnceLock::new();

fn global_cache() -> &'static Mutex<ProjectLruCache> {
    GLOBAL_INDEX_CACHE.get_or_init(|| Mutex::new(ProjectLruCache::new(MAX_LRU_PROJECTS)))
}

/// Clears all entries from the in-memory project LRU file index.
pub fn clear_index_cache() {
    if let Ok(mut guard) = global_cache().lock() {
        guard.clear();
    }
}

/// Returns the current number of cached project roots in the in-memory LRU index.
pub fn lru_cache_len() -> usize {
    global_cache().lock().map(|g| g.len()).unwrap_or(0)
}

/// Returns `true` when `name` is a build/dependency/VCS directory that must never be descended.
pub fn is_ignored_dir_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    IGNORED_DIRS.contains(&lower.as_str())
}

/// Returns `true` when `ext` (without leading dot) is a supported frontend component extension.
pub fn is_supported_web_source_ext(ext: &str) -> bool {
    let lower = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    SUPPORTED_WEB_SOURCE_EXTS.contains(&lower.as_str())
}

/// Decodes a `file:///` (or `file://`) URL into a local filesystem path, supporting Chinese/UTF-8
/// percent-encoding, percent-encoded Windows drive colons (`%3A`), query strings, and fragments.
pub fn decode_file_url_to_path(raw_url: &str) -> Option<PathBuf> {
    let trimmed = raw_url.trim();
    if !trimmed
        .get(..5)
        .is_some_and(|pfx| pfx.eq_ignore_ascii_case("file:"))
    {
        return None;
    }

    // Fast path: standard `url::Url` parsing (strip query/fragment first for reliable `to_file_path`).
    if let Ok(mut parsed) = Url::parse(trimmed) {
        if parsed.scheme().eq_ignore_ascii_case("file") {
            parsed.set_query(None);
            parsed.set_fragment(None);
            if let Ok(path) = parsed.to_file_path() {
                if !path.as_os_str().is_empty()
                    && crate::win32_util::is_safe_local_non_unc_path(&path)
                {
                    return Some(path);
                }
            }
        }
    }

    // Fallback path: handles `file:///C%3A/...`, `file://D:/...`, or loosely encoded UTF-8 paths.
    let without_scheme = trimmed.get(5..)?;
    let without_query_frag = without_scheme
        .split(['?', '#'])
        .next()
        .unwrap_or(without_scheme);

    let after_slashes = without_query_frag
        .strip_prefix("//")
        .unwrap_or(without_query_frag);

    let host_stripped = if after_slashes
        .get(..10)
        .is_some_and(|pfx| pfx.eq_ignore_ascii_case("localhost/"))
    {
        &after_slashes[9..]
    } else {
        after_slashes
    };

    let decoded = percent_decode_utf8(host_stripped);
    let mut normalized = decoded.as_str();

    // Windows drive path `/C:/foo` or `/C|/foo` -> `C:/foo`
    if let Some(rest) = normalized.strip_prefix('/') {
        let bytes = rest.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && matches!(bytes[1], b':' | b'|') {
            normalized = rest;
        }
    }

    let mut path_str = normalized.to_string();
    if path_str.len() >= 2
        && path_str.as_bytes()[0].is_ascii_alphabetic()
        && path_str.as_bytes()[1] == b'|'
    {
        path_str.replace_range(1..2, ":");
    }

    if cfg!(windows) {
        // Reject UNC `file://server/share/...` from untrusted browser URLs to prevent outbound SMB NTLM leaks.
        let is_drive_path = path_str.len() >= 2
            && path_str.as_bytes()[0].is_ascii_alphabetic()
            && path_str.as_bytes()[1] == b':';
        if !after_slashes.starts_with('/')
            && !after_slashes
                .get(..10)
                .is_some_and(|pfx| pfx.eq_ignore_ascii_case("localhost/"))
            && !is_drive_path
        {
            return None;
        }
        path_str = path_str.replace('/', "\\");
    }

    if path_str.trim().is_empty() {
        None
    } else {
        let p = PathBuf::from(path_str);
        if crate::win32_util::is_safe_local_non_unc_path(&p) {
            Some(p)
        } else {
            None
        }
    }
}

/// Decodes `%XX` UTF-8 byte sequences while keeping malformed `%` literals intact.
fn percent_decode_utf8(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(&e.into_bytes()).into_owned())
}

#[inline]
fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Extracts normalized route segments from a browser URL path (plus hash-router `#/...` paths).
pub fn extract_url_route_segments(normalized_url: &str) -> Vec<String> {
    let Ok(parsed) = Url::parse(normalized_url) else {
        return Vec::new();
    };
    let mut segments = Vec::new();
    let mut seen = HashSet::new();

    let mut push_segment = |raw: &str| {
        let decoded = percent_decode_utf8(raw);
        let cleaned = decoded.trim().trim_matches('/');
        if cleaned.is_empty() || is_noise_route_segment(cleaned) {
            return;
        }
        let stem = cleaned
            .rsplit_once('.')
            .map(|(s, _)| s)
            .unwrap_or(cleaned)
            .trim();
        if stem.len() < 2 || is_noise_route_segment(stem) {
            return;
        }
        let key = stem.to_ascii_lowercase();
        if seen.insert(key) {
            segments.push(stem.to_string());
        }
    };

    if let Some(path_segs) = parsed.path_segments() {
        for seg in path_segs {
            push_segment(seg);
        }
    }

    if let Some(frag) = parsed.fragment() {
        let frag_trimmed = frag.trim();
        if let Some(hash_route) = frag_trimmed.strip_prefix('/') {
            let route_only = hash_route.split('?').next().unwrap_or(hash_route);
            for seg in route_only.split('/') {
                push_segment(seg);
            }
        }
    }

    segments
}

fn extract_url_fragment_id(normalized_url: &str) -> Option<String> {
    let parsed = Url::parse(normalized_url).ok()?;
    let frag = parsed.fragment()?.trim();
    if frag.is_empty() || frag.starts_with('/') || frag.contains('/') {
        return None;
    }
    let decoded = percent_decode_utf8(frag);
    let cleaned = decoded.trim();
    if cleaned.len() >= 2 && !is_noise_id(cleaned) {
        Some(cleaned.to_string())
    } else {
        None
    }
}

fn is_noise_route_segment(seg: &str) -> bool {
    let s = seg.trim();
    if s.is_empty() || s.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    if is_uuid_like(s) {
        return true;
    }
    matches!(
        s.to_ascii_lowercase().as_str(),
        "index" | "app" | "api" | "v1" | "v2" | "en" | "zh" | "zh-cn"
    )
}

fn is_uuid_like(s: &str) -> bool {
    if s.len() >= 32 {
        let hex_dash = s.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-');
        if hex_dash {
            return true;
        }
    }
    false
}

fn is_noise_id(id: &str) -> bool {
    let s = id.trim();
    if s.len() < 2 || s.len() > 80 {
        return true;
    }
    if s.chars().all(|c| c.is_ascii_digit()) || is_uuid_like(s) {
        return true;
    }
    let lower = s.to_ascii_lowercase();
    if lower.starts_with(":r") && lower.ends_with(':') {
        return true;
    }
    if lower.starts_with("radix-:") || lower.starts_with("mui-") || lower.starts_with("headlessui-")
    {
        return true;
    }
    if BROWSER_INTERNAL_CLASSES.contains(&lower.as_str()) {
        return true;
    }
    false
}

fn is_noise_class(cls: &str) -> bool {
    let s = cls.trim();
    if s.len() < 2 || s.len() > 80 {
        return true;
    }
    let lower = s.to_ascii_lowercase();
    if BROWSER_INTERNAL_CLASSES.contains(&lower.as_str()) {
        return true;
    }
    // Reject pure numeric or CSS-in-JS random hash classes like `css-1a2b3c4`
    if s.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    false
}

fn is_utility_class(cls: &str) -> bool {
    let lower = cls.to_ascii_lowercase();
    if UTILITY_CLASS_EXACT.contains(&lower.as_str()) {
        return true;
    }
    UTILITY_CLASS_PREFIXES
        .iter()
        .any(|prefix| lower.starts_with(prefix))
}

fn strip_browser_title_suffix(title: &str) -> Option<String> {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    for suffix in BROWSER_TITLE_SUFFIXES {
        if lower.ends_with(suffix) && trimmed.len() > suffix.len() {
            let cut = trimmed.len() - suffix.len();
            if trimmed.is_char_boundary(cut) {
                let res = trimmed[..cut].trim();
                if !res.is_empty() {
                    return Some(res.to_string());
                }
            }
        }
    }
    Some(trimmed.to_string())
}

/// Builds a [`WebLocateQuery`] from an [`AdapterContext`] and normalized browser URL.
///
/// Aggregates signals from `primary_element`, all multi-selected `elements`, `ancestors`,
/// `chained_selector`, `window_title`, and URL route segments / hash fragment.
pub fn build_query_from_context(ctx: &AdapterContext, normalized_url: &str) -> WebLocateQuery {
    let mut query = WebLocateQuery {
        url: normalized_url.to_string(),
        route_segments: extract_url_route_segments(normalized_url),
        page_title: strip_browser_title_suffix(&ctx.window_title),
        ..WebLocateQuery::default()
    };

    let mut seen_texts = HashSet::new();
    let mut seen_ids = HashSet::new();
    let mut seen_classes = HashSet::new();
    let mut seen_arias = HashSet::new();

    let push_text = |raw: &str, out: &mut Vec<String>, seen: &mut HashSet<String>| {
        for line in raw.lines() {
            let collapsed = collapse_whitespace(line);
            let char_len = collapsed.chars().count();
            if !(2..=120).contains(&char_len) || looks_like_url(&collapsed) {
                continue;
            }
            let key = collapsed.to_ascii_lowercase();
            if seen.insert(key) {
                out.push(collapsed);
            }
            if out.len() >= 10 {
                return;
            }
        }
    };

    let push_id = |raw: &str, out: &mut Vec<String>, seen: &mut HashSet<String>| {
        let trimmed = raw.trim().trim_start_matches('#');
        if is_noise_id(trimmed) {
            return;
        }
        let key = trimmed.to_ascii_lowercase();
        if seen.insert(key) && out.len() < 8 {
            out.push(trimmed.to_string());
        }
    };

    let push_classes = |raw: &str, out: &mut Vec<String>, seen: &mut HashSet<String>| {
        for token in raw.split(|c: char| c.is_whitespace() || c == ',' || c == '.') {
            let trimmed = token.trim();
            if is_noise_class(trimmed) {
                continue;
            }
            let key = trimmed.to_ascii_lowercase();
            if seen.insert(key) && out.len() < 12 {
                out.push(trimmed.to_string());
            }
        }
    };

    let push_aria = |raw: &str, out: &mut Vec<String>, seen: &mut HashSet<String>| {
        let collapsed = collapse_whitespace(raw);
        let char_len = collapsed.chars().count();
        if !(2..=120).contains(&char_len) || looks_like_url(&collapsed) {
            return;
        }
        let key = collapsed.to_ascii_lowercase();
        if seen.insert(key) && out.len() < 8 {
            out.push(collapsed);
        }
    };

    let mut ingest_element = |el: &UiaElementInfo, is_primary: bool| {
        if is_primary && !el.control_type.trim().is_empty() && query.control_type.is_none() {
            query.control_type = Some(el.control_type.trim().to_string());
        }
        push_text(&el.name, &mut query.visible_texts, &mut seen_texts);
        push_text(&el.text_snippet, &mut query.visible_texts, &mut seen_texts);
        if !looks_like_url(&el.value) {
            push_text(&el.value, &mut query.visible_texts, &mut seen_texts);
        }

        // In Chromium/Edge/Firefox UIA, `aria-label` surfaces via `name` and `aria-description`/`title` via `help_text`.
        push_aria(&el.name, &mut query.aria_labels, &mut seen_arias);
        push_aria(&el.help_text, &mut query.aria_labels, &mut seen_arias);

        push_id(&el.automation_id, &mut query.element_ids, &mut seen_ids);
        push_classes(&el.class_name, &mut query.class_names, &mut seen_classes);

        // Extract `id="..."`, `class="..."`, `name="..."` from the closest 3 ancestor entries.
        for anc in el.ancestors.iter().take(3) {
            if let Some(id_val) = extract_quoted_field(anc, "id=\"") {
                push_id(&id_val, &mut query.element_ids, &mut seen_ids);
            }
            if let Some(cls_val) = extract_quoted_field(anc, "class=\"") {
                push_classes(&cls_val, &mut query.class_names, &mut seen_classes);
            }
            if is_primary {
                if let Some(name_val) = extract_quoted_field(anc, "name=\"") {
                    push_aria(&name_val, &mut query.aria_labels, &mut seen_arias);
                }
            }
        }

        // Parse `#id` and `.class` fragments from `chained_selector` if present.
        for token in el.chained_selector.split([' ', '>', '[', ']', '(', ')']) {
            if let Some(id_part) = token.strip_prefix('#') {
                push_id(id_part, &mut query.element_ids, &mut seen_ids);
            } else if let Some(cls_part) = token.strip_prefix('.') {
                push_classes(cls_part, &mut query.class_names, &mut seen_classes);
            }
        }
    };

    if let Some(primary) = &ctx.primary_element {
        ingest_element(primary, true);
    }
    for el in ctx.elements.iter().take(12) {
        ingest_element(el, false);
    }

    if let Some(frag_id) = extract_url_fragment_id(normalized_url) {
        push_id(&frag_id, &mut query.element_ids, &mut seen_ids);
    }

    query
}

fn looks_like_url(s: &str) -> bool {
    let t = s.trim();
    t.starts_with("http://")
        || t.starts_with("https://")
        || t.starts_with("file://")
        || t.starts_with("localhost:")
        || t.starts_with("127.0.0.1:")
}

fn extract_quoted_field(raw: &str, key_prefix: &str) -> Option<String> {
    let start = raw.find(key_prefix)? + key_prefix.len();
    let rest = raw.get(start..)?;
    let end = rest.find('"')?;
    let val = rest.get(..end)?.trim();
    if val.is_empty() {
        None
    } else {
        Some(val.to_string())
    }
}

fn collapse_whitespace(s: &str) -> String {
    let mut out = String::with_capacity(s.len().min(256));
    let mut prev_ws = true;
    for ch in s.chars() {
        if ch.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else if !ch.is_control() {
            out.push(ch);
            prev_ws = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        return s.to_string();
    }
    let keep = max_chars.saturating_sub(1);
    let mut out: String = s.chars().take(keep).collect();
    out.push('…');
    out
}

fn decode_html_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    input
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
}

/// Resolves the local project root directory for a `localhost:PORT` server using strictly
/// read-only strategies:
/// 1. Existing `localhost_cwd` already fetched by `browser.rs`;
/// 2. Explicit `mapped_source_dir` if configured;
/// 3. Read-only TCP listener PID -> PEB `read_process_cwd(pid)`;
/// 4. Project directory hint parsed from server `cmdline` (e.g. path before `\node_modules\`,
///    `--directory`, `--root`).
pub fn resolve_localhost_project_root(
    port: u16,
    existing_cwd: Option<&str>,
    cmdline: Option<&str>,
    mapped_source_dir: Option<&str>,
) -> Option<PathBuf> {
    if let Some(cwd) = existing_cwd.map(str::trim).filter(|s| !s.is_empty()) {
        let p = PathBuf::from(cwd);
        if p.is_dir() {
            return Some(p);
        }
    }

    if let Some(mapped) = mapped_source_dir.map(str::trim).filter(|s| !s.is_empty()) {
        let p = PathBuf::from(mapped);
        if p.is_dir() {
            return Some(p);
        }
    }

    if port > 0 {
        if let Some(pid) = find_listening_pid_for_tcp_port(port) {
            if let Some(cwd) = read_process_cwd(pid) {
                let p = PathBuf::from(cwd.trim());
                if p.is_dir() {
                    return Some(p);
                }
            }
        }
    }

    if let Some(cmd) = cmdline.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(dir) = extract_project_dir_from_cmdline(cmd) {
            if dir.is_dir() {
                return Some(dir);
            }
        }
    }

    None
}

fn extract_project_dir_from_cmdline(cmdline: &str) -> Option<PathBuf> {
    let tokens = split_cmdline_tokens(cmdline);
    for (idx, tok) in tokens.iter().enumerate() {
        let lower = tok.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "--directory" | "-d" | "--root" | "--dir" | "--cwd"
        ) {
            if let Some(next) = tokens.get(idx + 1) {
                let p = PathBuf::from(next);
                if p.is_dir() {
                    return Some(p);
                }
            }
        }
        if let Some(val) = tok
            .strip_prefix("--directory=")
            .or_else(|| tok.strip_prefix("--root="))
            .or_else(|| tok.strip_prefix("--cwd="))
        {
            let p = PathBuf::from(val.trim_matches('"'));
            if p.is_dir() {
                return Some(p);
            }
        }
        if let Some(nm_idx) = lower.find("\\node_modules\\").or_else(|| lower.find("/node_modules/"))
        {
            if let Some(prefix) = tok.get(..nm_idx) {
                let p = PathBuf::from(prefix);
                if p.is_dir() {
                    return Some(p);
                }
            }
        }
    }
    None
}

fn split_cmdline_tokens(cmdline: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    for ch in cmdline.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            c if c.is_whitespace() && !in_quotes => {
                if !cur.is_empty() {
                    tokens.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

// ============================================================================
// Task 1: `file:///` Local HTML Locator
// ============================================================================

/// Decodes a `file:///` URL and locates the matched element's 1-based line number and outer tag
/// snippet within `budget`.
pub fn locate_file_url_source(
    raw_url: &str,
    query: &WebLocateQuery,
    budget: Duration,
) -> Option<WebSourceMatch> {
    let path = decode_file_url_to_path(raw_url)?;
    locate_in_local_html(&path, query, budget)
}

#[derive(Debug, Clone)]
struct HtmlElementSpan {
    tag_name: String,
    start_byte: usize,
    open_end_byte: usize,
    end_byte: usize,
    start_line: usize,
    depth: usize,
    id: String,
    classes: Vec<String>,
    aria_label: String,
    title: String,
    placeholder: String,
    alt: String,
    data_testid: String,
    direct_text: String,
    full_text: String,
}

/// Locates the best matching element (1-based line number + outer tag snippet) in a local HTML
/// file based on visible text, `id`, `class`, and `aria-label`.
pub fn locate_in_local_html(
    path: &Path,
    query: &WebLocateQuery,
    budget: Duration,
) -> Option<WebSourceMatch> {
    if !crate::win32_util::is_safe_local_non_unc_path(path) {
        return None;
    }
    let ext_ok = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "html" | "htm" | "xhtml" | "svg"));
    if !ext_ok {
        return None;
    }
    let start = Instant::now();
    let deadline = start + budget;

    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_HTML_FILE_BYTES {
        return None;
    }

    let content = fs::read_to_string(path).ok()?;
    if content.as_bytes().contains(&0) {
        return None;
    }

    let file_name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string_lossy().to_string());

    let needles = PreparedNeedles::from_query(query);
    if !needles.has_content_signals() {
        return None;
    }

    let (elements, timed_out) = parse_html_elements(&content, deadline);
    let mut best: Option<(i32, usize, String, Vec<String>)> = None;

    for el in &elements {
        if Instant::now() >= deadline {
            break;
        }
        let (score, signals) = score_html_element(el, &needles);
        if score < MIN_HTML_MATCH_SCORE {
            continue;
        }
        let replace = match &best {
            None => true,
            Some((best_score, best_line, _, _)) => {
                score > *best_score || (score == *best_score && el.start_line < *best_line)
            }
        };
        if replace {
            let snippet = build_html_outer_snippet(&content, el);
            best = Some((score, el.start_line, snippet, signals));
        }
    }

    // Fallback to line-level scoring if HTML is heavily malformed or fragment-only.
    if best.is_none() && Instant::now() < deadline {
        if let Some(line_hit) = score_text_lines(&content, &content.to_ascii_lowercase(), &needles, false)
        {
            if line_hit.score >= MIN_HTML_MATCH_SCORE {
                best = Some((
                    line_hit.score,
                    line_hit.best_line,
                    line_hit.snippet,
                    line_hit.matched_signals,
                ));
            }
        }
    }

    let (score, line, outer_tag_snippet, matched_signals) = best?;
    let elapsed_ms = start.elapsed().as_millis() as u64;
    let location = format!("{file_name}:{line}");

    Some(WebSourceMatch {
        kind: WebSourceKind::LocalHtmlFile,
        abs_path: path.to_path_buf(),
        rel_path: file_name.clone(),
        file_name,
        line,
        location,
        outer_tag_snippet,
        score,
        matched_signals,
        elapsed_ms,
        timed_out,
        files_scanned: 1,
    })
}

fn parse_html_elements(html: &str, deadline: Instant) -> (Vec<HtmlElementSpan>, bool) {
    let bytes = html.as_bytes();
    let len = bytes.len();
    let mut elements: Vec<HtmlElementSpan> = Vec::new();
    let mut stack: Vec<usize> = Vec::new();

    let mut i = 0usize;
    let mut line = 1usize;
    let mut raw_text_tag: Option<String> = None;
    let mut timed_out = false;
    let mut iter_count = 0usize;

    while i < len {
        iter_count += 1;
        if iter_count.is_multiple_of(512) && Instant::now() >= deadline {
            timed_out = true;
            break;
        }
        if elements.len() >= 20_000 {
            break;
        }

        // Inside `<script>` or `<style>`, skip until the matching closing tag.
        if let Some(ref raw_tag) = raw_text_tag {
            if bytes[i] == b'<' && i + 2 < len && bytes[i + 1] == b'/' {
                let name_start = i + 2;
                let mut name_end = name_start;
                while name_end < len
                    && (bytes[name_end].is_ascii_alphanumeric()
                        || bytes[name_end] == b'-'
                        || bytes[name_end] == b'_')
                {
                    name_end += 1;
                }
                if html[name_start..name_end].eq_ignore_ascii_case(raw_tag) {
                    let close_gt = find_tag_end(bytes, name_end, &mut line);
                    raw_text_tag = None;
                    i = close_gt;
                    continue;
                }
            }
            if bytes[i] == b'\n' {
                line += 1;
            }
            i += 1;
            continue;
        }

        if bytes[i] == b'<' {
            // HTML comment `<!-- ... -->`
            if bytes.get(i..i + 4) == Some(b"<!--") {
                i += 4;
                while i < len {
                    if bytes.get(i..i + 3) == Some(b"-->") {
                        i += 3;
                        break;
                    }
                    if bytes[i] == b'\n' {
                        line += 1;
                    }
                    i += 1;
                }
                continue;
            }

            // Doctype / declaration / processing instruction (`<!...>` or `<?...>`)
            if i + 1 < len && matches!(bytes[i + 1], b'!' | b'?') {
                i = find_tag_end(bytes, i + 2, &mut line);
                continue;
            }

            // Closing tag `</tag>`
            if i + 1 < len && bytes[i + 1] == b'/' {
                let mut name_start = i + 2;
                while name_start < len && bytes[name_start].is_ascii_whitespace() {
                    if bytes[name_start] == b'\n' {
                        line += 1;
                    }
                    name_start += 1;
                }
                let mut name_end = name_start;
                while name_end < len
                    && (bytes[name_end].is_ascii_alphanumeric()
                        || bytes[name_end] == b'-'
                        || bytes[name_end] == b'_'
                        || bytes[name_end] == b':')
                {
                    name_end += 1;
                }
                let close_name = html[name_start..name_end].to_ascii_lowercase();
                let next_i = find_tag_end(bytes, name_end, &mut line);

                if !close_name.is_empty() {
                    if let Some(pos) = stack
                        .iter()
                        .rposition(|&idx| elements[idx].tag_name == close_name)
                    {
                        for popped_idx in stack.drain(pos..) {
                            elements[popped_idx].end_byte = next_i;
                        }
                    }
                }
                i = next_i;
                continue;
            }

            // Opening tag `<tag ...>`
            if i + 1 < len && bytes[i + 1].is_ascii_alphabetic() {
                let start_byte = i;
                let start_line = line;
                let mut name_end = i + 1;
                while name_end < len
                    && (bytes[name_end].is_ascii_alphanumeric()
                        || bytes[name_end] == b'-'
                        || bytes[name_end] == b'_'
                        || bytes[name_end] == b':')
                {
                    name_end += 1;
                }
                let tag_name = html[i + 1..name_end].to_ascii_lowercase();
                let open_end_byte = find_tag_end(bytes, name_end, &mut line);

                let attr_slice = html
                    .get(name_end..open_end_byte.saturating_sub(1))
                    .unwrap_or("");
                let self_closing = attr_slice.trim_end().ends_with('/')
                    || HTML_VOID_TAGS.contains(&tag_name.as_str());

                if matches!(tag_name.as_str(), "script" | "style") {
                    if !self_closing {
                        raw_text_tag = Some(tag_name);
                    }
                    i = open_end_byte;
                    continue;
                }

                let attrs = parse_html_attributes(attr_slice);
                let depth = stack.len();
                let idx = elements.len();
                elements.push(HtmlElementSpan {
                    tag_name,
                    start_byte,
                    open_end_byte,
                    end_byte: open_end_byte,
                    start_line,
                    depth,
                    id: attrs.id,
                    classes: attrs.classes,
                    aria_label: attrs.aria_label,
                    title: attrs.title,
                    placeholder: attrs.placeholder,
                    alt: attrs.alt,
                    data_testid: attrs.data_testid,
                    direct_text: String::new(),
                    full_text: String::new(),
                });

                if !self_closing {
                    stack.push(idx);
                }
                i = open_end_byte;
                continue;
            }
        }

        // Plain text segment until next `<`
        let text_start = i;
        while i < len && bytes[i] != b'<' {
            if bytes[i] == b'\n' {
                line += 1;
            }
            i += 1;
        }
        if let Some(raw_text) = html.get(text_start..i) {
            let decoded = decode_html_entities(raw_text);
            let cleaned = collapse_whitespace(&decoded);
            if !cleaned.is_empty() {
                if let Some(&top_idx) = stack.last() {
                    append_bounded_text(&mut elements[top_idx].direct_text, &cleaned, 240);
                }
                // Propagate concise text up to enclosing ancestor elements (up to 6 levels up)
                // so a clicked button wrapping `<span>Label</span>` still knows its inner label.
                let start_anc = stack.len().saturating_sub(6);
                for &anc_idx in &stack[start_anc..] {
                    append_bounded_text(&mut elements[anc_idx].full_text, &cleaned, 320);
                }
            }
        }
    }

    (elements, timed_out)
}

fn find_tag_end(bytes: &[u8], mut idx: usize, line: &mut usize) -> usize {
    let mut quote: Option<u8> = None;
    while idx < bytes.len() {
        let b = bytes[idx];
        if b == b'\n' {
            *line += 1;
        }
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return idx + 1,
            None => {}
        }
        idx += 1;
    }
    bytes.len()
}

fn append_bounded_text(buf: &mut String, piece: &str, max_chars: usize) {
    if buf.chars().count() >= max_chars {
        return;
    }
    if !buf.is_empty() {
        buf.push(' ');
    }
    let remaining = max_chars.saturating_sub(buf.chars().count());
    for ch in piece.chars().take(remaining) {
        buf.push(ch);
    }
}

#[derive(Default)]
struct ParsedHtmlAttrs {
    id: String,
    classes: Vec<String>,
    aria_label: String,
    title: String,
    placeholder: String,
    alt: String,
    data_testid: String,
}

fn parse_html_attributes(attr_slice: &str) -> ParsedHtmlAttrs {
    let mut out = ParsedHtmlAttrs::default();
    let bytes = attr_slice.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;

    while i < len {
        while i < len && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        if i >= len {
            break;
        }
        let name_start = i;
        while i < len
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'/'
            && bytes[i] != b'>'
        {
            i += 1;
        }
        let name = attr_slice[name_start..i].to_ascii_lowercase();
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let val = if i < len && bytes[i] == b'=' {
            i += 1;
            while i < len && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < len && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let q = bytes[i];
                i += 1;
                let v_start = i;
                while i < len && bytes[i] != q {
                    i += 1;
                }
                let raw_v = attr_slice.get(v_start..i).unwrap_or("");
                if i < len {
                    i += 1;
                }
                decode_html_entities(raw_v)
            } else {
                let v_start = i;
                while i < len && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
                    i += 1;
                }
                decode_html_entities(attr_slice.get(v_start..i).unwrap_or(""))
            }
        } else {
            String::new()
        };

        match name.as_str() {
            "id" => out.id = val.trim().to_string(),
            "class" => {
                out.classes = val
                    .split_whitespace()
                    .map(|c| c.to_string())
                    .collect();
            }
            "aria-label" => out.aria_label = collapse_whitespace(&val),
            "title" => out.title = collapse_whitespace(&val),
            "placeholder" => out.placeholder = collapse_whitespace(&val),
            "alt" => out.alt = collapse_whitespace(&val),
            "data-testid" | "data-test-id" => out.data_testid = val.trim().to_string(),
            _ => {}
        }
    }

    out
}

fn score_html_element(el: &HtmlElementSpan, needles: &PreparedNeedles) -> (i32, Vec<String>) {
    let mut score = 0i32;
    let mut signals = Vec::new();
    let mut categories = 0i32;

    // 1. Exact ID / data-testid match
    if !el.id.is_empty() || !el.data_testid.is_empty() {
        let el_id_lower = el.id.to_ascii_lowercase();
        let el_tid_lower = el.data_testid.to_ascii_lowercase();
        if needles
            .ids
            .iter()
            .any(|n| n.lower == el_id_lower || n.lower == el_tid_lower)
        {
            score += 130;
            categories += 1;
            signals.push("id".to_string());
        }
    }

    // 2. Class match (semantic vs utility)
    if !el.classes.is_empty() {
        let mut sem_hits = 0i32;
        let mut util_hits = 0i32;
        for c in &el.classes {
            let cl = c.to_ascii_lowercase();
            if needles.semantic_classes.iter().any(|n| n.lower == cl) {
                sem_hits += 1;
            } else if needles.utility_classes.iter().any(|n| n.lower == cl) {
                util_hits += 1;
            }
        }
        if sem_hits > 0 {
            score += (sem_hits * 55).min(110);
            categories += 1;
            signals.push("class".to_string());
        } else if util_hits > 0 {
            score += (util_hits * 8).min(16);
        }
    }

    // 3. aria-label / title / placeholder / alt match
    let attr_labels = [
        el.aria_label.as_str(),
        el.title.as_str(),
        el.placeholder.as_str(),
        el.alt.as_str(),
    ];
    let mut matched_aria = false;
    for attr_val in attr_labels.iter().filter(|s| !s.is_empty()) {
        let attr_lower = attr_val.to_ascii_lowercase();
        for a in &needles.arias {
            if attr_lower == a.lower {
                score += 95;
                matched_aria = true;
                break;
            } else if attr_lower.contains(&a.lower) {
                score += 65;
                matched_aria = true;
                break;
            }
        }
        if matched_aria {
            break;
        }
    }
    if matched_aria {
        categories += 1;
        signals.push("aria".to_string());
    }

    // 4. Visible inner text match (direct text preferred over broad wrapper text)
    let direct_lower = el.direct_text.to_ascii_lowercase();
    let full_lower = el.full_text.to_ascii_lowercase();
    let mut text_hits = 0i32;
    let mut best_text_score = 0i32;

    for (idx, t) in needles.texts.iter().enumerate() {
        let is_primary = idx == 0;
        let needle_chars = t.orig.chars().count();
        let len_bonus = (needle_chars.min(24) as i32) / 2;

        let hit_score = if !direct_lower.is_empty() && direct_lower == t.lower {
            (if is_primary { 110 } else { 70 }) + len_bonus
        } else if !full_lower.is_empty() && full_lower == t.lower {
            (if is_primary { 100 } else { 65 }) + len_bonus
        } else if !direct_lower.is_empty() && direct_lower.contains(&t.lower) {
            (if is_primary { 82 } else { 50 }) + len_bonus
        } else if !full_lower.is_empty() && full_lower.contains(&t.lower) {
            // Penalize huge containers (`<body>`, `<main>`) so innermost leaf/component wins.
            let full_chars = el.full_text.chars().count();
            if full_chars <= needle_chars.saturating_mul(4).saturating_add(40) {
                if is_primary { 45 } else { 30 }
            } else {
                10
            }
        } else {
            0
        };

        if hit_score > 0 {
            text_hits += 1;
            best_text_score = best_text_score.max(hit_score);
        }
    }

    if text_hits > 0 {
        score += best_text_score + ((text_hits - 1).min(3) * 24);
        categories += 1;
        signals.push("text".to_string());
    }

    if score == 0 {
        return (0, signals);
    }

    // 5. Synergy bonus when multiple independent signal categories agree on the same element.
    if categories >= 2 {
        score += (categories - 1) * 35;
    }

    // 6. Control-type tag affinity tie-breaker.
    if let Some(ref ct) = needles.control_type_lower {
        if tag_matches_control_type(&el.tag_name, ct) {
            score += 14;
        }
    }

    // Slight specificity preference for deeper concrete elements over `html`/`body` wrappers.
    if matches!(el.tag_name.as_str(), "html" | "body" | "head") {
        score -= 40;
    } else {
        score += (el.depth.min(10)) as i32;
    }

    (score, signals)
}

fn tag_matches_control_type(tag: &str, control_type_lower: &str) -> bool {
    match control_type_lower {
        "button" | "splitbutton" => matches!(tag, "button" | "input" | "a"),
        "hyperlink" | "link" => tag == "a",
        "edit" | "textbox" => matches!(tag, "input" | "textarea"),
        "heading" => matches!(tag, "h1" | "h2" | "h3" | "h4" | "h5" | "h6"),
        "image" => matches!(tag, "img" | "svg" | "picture"),
        "listitem" => tag == "li",
        "checkbox" | "radiobutton" => tag == "input",
        "combobox" => tag == "select",
        "table" => tag == "table",
        _ => false,
    }
}

fn build_html_outer_snippet(html: &str, el: &HtmlElementSpan) -> String {
    let raw_full = html
        .get(el.start_byte..el.end_byte)
        .unwrap_or_else(|| html.get(el.start_byte..el.open_end_byte).unwrap_or(""));
    let compact_full = collapse_whitespace(raw_full);
    if compact_full.chars().count() <= MAX_SNIPPET_CHARS {
        return compact_full;
    }

    let open_tag = collapse_whitespace(html.get(el.start_byte..el.open_end_byte).unwrap_or(""));
    let preview = if !el.direct_text.is_empty() {
        truncate_chars(&el.direct_text, 64)
    } else {
        truncate_chars(&el.full_text, 64)
    };
    let close_tag = format!("</{}>", el.tag_name);

    let combined = if el.end_byte > el.open_end_byte {
        if preview.is_empty() {
            format!("{open_tag}…{close_tag}")
        } else {
            format!("{open_tag} {preview} … {close_tag}")
        }
    } else {
        open_tag
    };
    truncate_chars(&combined, MAX_SNIPPET_CHARS)
}

// ============================================================================
// Task 2: `localhost:PORT` Millisecond Local Project Component Reverse-Search
// ============================================================================

/// Reverse-searches `project_root` for the frontend source component (`.tsx`/`.jsx`/`.vue`/
/// `.svelte`/`.html`) matching `query` within a strict wall-clock `budget` (default `180ms`).
///
/// Uses a thread-safe in-memory LRU file index (skipping `node_modules`/`.git`/`dist`/`.next`/
/// `target`/`build`/`out`) and concurrent weighted scanning across candidate files.
/// On timeout, immediately returns the best match found so far (or `None`).
pub fn locate_localhost_source(
    project_root: &Path,
    query: &WebLocateQuery,
    budget: Duration,
) -> Option<WebSourceMatch> {
    let start = Instant::now();
    if budget.is_zero() || !project_root.is_dir() {
        return None;
    }

    // Reserve a tiny join margin so total wall-clock duration stays strictly `<= budget`.
    let join_margin = if budget >= Duration::from_millis(30) {
        Duration::from_millis(8)
    } else if budget >= Duration::from_millis(12) {
        Duration::from_millis(3)
    } else {
        Duration::ZERO
    };
    let hard_deadline = start + budget;
    let scan_deadline = start + budget.saturating_sub(join_margin);
    let walk_budget = Duration::from_millis(((budget.as_millis() as u64) * 40 / 100).max(15));
    let walk_deadline = (start + walk_budget).min(scan_deadline);

    let needles = PreparedNeedles::from_query(query);
    if !needles.has_any_signals() {
        return None;
    }

    // 1. Obtain or build project index via the in-memory LRU cache.
    let (index, walk_timed_out) = get_or_build_project_index(project_root, walk_deadline);
    if index.files.is_empty() {
        return None;
    }

    // 2. Pre-score and order candidate files by route/path/stem relevance (takes <0.3ms).
    let mut ranked_indices: Vec<(usize, i32, bool)> = index
        .files
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let (pscore, route_hit) = score_file_path(f, &needles);
            (i, pscore, route_hit)
        })
        .collect();
    ranked_indices.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| index.files[a.0].rel_path.cmp(&index.files[b.0].rel_path))
    });

    // Pure route-only query (no DOM text/id/class/aria at all): pick top route-matched file immediately.
    if !needles.has_content_signals() {
        let &(top_idx, path_score, route_hit) = ranked_indices.first()?;
        if !route_hit || path_score < 20 {
            return None;
        }
        let f = &index.files[top_idx];
        let elapsed_ms = start.elapsed().as_millis() as u64;
        return Some(WebSourceMatch {
            kind: WebSourceKind::LocalhostComponent,
            abs_path: f.abs_path.clone(),
            rel_path: f.rel_path.clone(),
            file_name: f.file_name.clone(),
            line: 1,
            location: format!("{}:1", f.rel_path),
            outer_tag_snippet: String::new(),
            score: path_score,
            matched_signals: vec!["route".to_string()],
            elapsed_ms,
            timed_out: walk_timed_out,
            files_scanned: 1,
        });
    }

    // 3. Concurrent weighted content scan within `scan_deadline`.
    let files_scanned = AtomicUsize::new(0);
    let scan_timed_out = AtomicBool::new(false);
    let decisive_found = AtomicBool::new(false);
    let next_cursor = AtomicUsize::new(0);

    let worker_count = if ranked_indices.len() <= 64 || Instant::now() >= scan_deadline {
        1
    } else {
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .clamp(2, 4)
            .min(ranked_indices.len().div_ceil(32))
    };

    let best_match: Option<ScoredCandidate> = if worker_count <= 1 {
        scan_worker_loop(
            &index,
            &ranked_indices,
            &needles,
            &next_cursor,
            &files_scanned,
            &scan_timed_out,
            &decisive_found,
            scan_deadline,
        )
    } else {
        std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(worker_count);
            for _ in 0..worker_count {
                let idx_ref = &index;
                let ranked_ref = &ranked_indices;
                let needles_ref = &needles;
                let cursor_ref = &next_cursor;
                let scanned_ref = &files_scanned;
                let timed_ref = &scan_timed_out;
                let decisive_ref = &decisive_found;
                handles.push(scope.spawn(move || {
                    scan_worker_loop(
                        idx_ref,
                        ranked_ref,
                        needles_ref,
                        cursor_ref,
                        scanned_ref,
                        timed_ref,
                        decisive_ref,
                        scan_deadline,
                    )
                }));
            }

            let mut best: Option<ScoredCandidate> = None;
            for h in handles {
                if let Ok(Some(cand)) = h.join() {
                    best = pick_better_candidate(best, cand, &index.files);
                }
            }
            best
        })
    };

    let winner = best_match?;
    if winner.total_score < MIN_COMPONENT_MATCH_SCORE {
        return None;
    }

    let file = &index.files[winner.file_idx];
    let timed_out = walk_timed_out
        || scan_timed_out.load(Ordering::Relaxed)
        || Instant::now() >= hard_deadline;
    let elapsed_ms = start.elapsed().as_millis() as u64;
    let location = format!("{}:{}", file.rel_path, winner.line);

    Some(WebSourceMatch {
        kind: WebSourceKind::LocalhostComponent,
        abs_path: file.abs_path.clone(),
        rel_path: file.rel_path.clone(),
        file_name: file.file_name.clone(),
        line: winner.line,
        location,
        outer_tag_snippet: winner.snippet,
        score: winner.total_score,
        matched_signals: winner.matched_signals,
        elapsed_ms,
        timed_out,
        files_scanned: files_scanned.load(Ordering::Relaxed),
    })
}

struct ScoredCandidate {
    file_idx: usize,
    total_score: i32,
    line: usize,
    snippet: String,
    matched_signals: Vec<String>,
}

fn pick_better_candidate(
    current: Option<ScoredCandidate>,
    incoming: ScoredCandidate,
    files: &[IndexedFile],
) -> Option<ScoredCandidate> {
    match current {
        None => Some(incoming),
        Some(cur) => {
            if incoming.total_score > cur.total_score
                || (incoming.total_score == cur.total_score
                    && files[incoming.file_idx].rel_path < files[cur.file_idx].rel_path)
            {
                Some(incoming)
            } else {
                Some(cur)
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn scan_worker_loop(
    index: &CachedProjectIndex,
    ranked_indices: &[(usize, i32, bool)],
    needles: &PreparedNeedles,
    next_cursor: &AtomicUsize,
    files_scanned: &AtomicUsize,
    scan_timed_out: &AtomicBool,
    decisive_found: &AtomicBool,
    scan_deadline: Instant,
) -> Option<ScoredCandidate> {
    const CHUNK_SIZE: usize = 8;
    let total = ranked_indices.len();
    let min_files_before_early_stop = total.min(12);
    let required_cats = needles.content_category_count();
    let mut local_best: Option<ScoredCandidate> = None;

    loop {
        if decisive_found.load(Ordering::Relaxed)
            && files_scanned.load(Ordering::Relaxed) >= min_files_before_early_stop
        {
            break;
        }
        if Instant::now() >= scan_deadline {
            scan_timed_out.store(true, Ordering::Relaxed);
            break;
        }
        let start_pos = next_cursor.fetch_add(CHUNK_SIZE, Ordering::Relaxed);
        if start_pos >= total {
            break;
        }
        let end_pos = (start_pos + CHUNK_SIZE).min(total);

        for &(file_idx, path_score, route_hit) in &ranked_indices[start_pos..end_pos] {
            if decisive_found.load(Ordering::Relaxed)
                && files_scanned.load(Ordering::Relaxed) >= min_files_before_early_stop
            {
                return local_best;
            }
            if Instant::now() >= scan_deadline {
                scan_timed_out.store(true, Ordering::Relaxed);
                return local_best;
            }
            let file = &index.files[file_idx];
            let Some((text, lower)) = load_or_cache_file_text(index, file) else {
                continue;
            };
            files_scanned.fetch_add(1, Ordering::Relaxed);

            // Fast file-level pre-filter: skip line-by-line parsing if no needle occurs anywhere.
            if !file_contains_any_needle(&text, &lower, needles) {
                continue;
            }

            let is_sfc_or_html = matches!(file.ext_lower.as_str(), "vue" | "svelte" | "html" | "htm");
            let Some(mut line_hit) = score_text_lines(&text, &lower, needles, is_sfc_or_html) else {
                continue;
            };

            let content_hits = line_hit.matched_signals.len();
            let mut total_score = line_hit.score + path_score;
            if route_hit {
                line_hit.matched_signals.push("route".to_string());
                total_score += 20;
            }
            if file.is_test_like {
                total_score -= 50;
            }

            if total_score < MIN_COMPONENT_MATCH_SCORE {
                continue;
            }

            if !file.is_test_like
                && required_cats >= 3
                && content_hits >= required_cats
                && total_score >= 300
            {
                decisive_found.store(true, Ordering::Relaxed);
            }

            let cand = ScoredCandidate {
                file_idx,
                total_score,
                line: line_hit.best_line,
                snippet: line_hit.snippet,
                matched_signals: line_hit.matched_signals,
            };
            local_best = pick_better_candidate(local_best, cand, &index.files);
        }
    }

    local_best
}

fn get_or_build_project_index(
    project_root: &Path,
    walk_deadline: Instant,
) -> (Arc<CachedProjectIndex>, bool) {
    let root_key = canonical_root_key(project_root);
    let now = Instant::now();

    if let Ok(mut guard) = global_cache().lock() {
        if let Some(hit) = guard.get_fresh(&root_key, now) {
            return (hit, false);
        }
    }

    let (files, timed_out) = walk_project_files(project_root, walk_deadline);
    let entry = Arc::new(CachedProjectIndex {
        root_key,
        indexed_at: Instant::now(),
        complete: !timed_out,
        files,
        content_cache: Mutex::new(ProjectContentCache::default()),
    });

    if let Ok(mut guard) = global_cache().lock() {
        guard.put(Arc::clone(&entry));
    }

    (entry, timed_out)
}

fn canonical_root_key(root: &Path) -> String {
    let resolved = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    resolved
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_ascii_lowercase()
}

fn walk_project_files(root: &Path, deadline: Instant) -> (Vec<IndexedFile>, bool) {
    let mut files = Vec::new();
    let mut priority_queue: VecDeque<(PathBuf, usize)> = VecDeque::new();
    let mut normal_queue: VecDeque<(PathBuf, usize)> = VecDeque::new();
    priority_queue.push_back((root.to_path_buf(), 0));

    let mut timed_out = false;
    let mut visited_entries = 0usize;

    while let Some((dir, depth)) = priority_queue
        .pop_front()
        .or_else(|| normal_queue.pop_front())
    {
        if Instant::now() >= deadline {
            timed_out = true;
            break;
        }
        if files.len() >= MAX_INDEXED_FILES_PER_PROJECT {
            break;
        }

        let Ok(read_dir) = fs::read_dir(&dir) else {
            continue;
        };

        for entry_res in read_dir {
            visited_entries += 1;
            if visited_entries.is_multiple_of(8) && Instant::now() >= deadline {
                timed_out = true;
                break;
            }
            if files.len() >= MAX_INDEXED_FILES_PER_PROJECT {
                break;
            }

            let Ok(entry) = entry_res else {
                continue;
            };
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }

            let name_os = entry.file_name();
            let name = name_os.to_string_lossy();
            let path = entry.path();

            if ft.is_dir() {
                if depth >= MAX_WALK_DEPTH || is_ignored_dir_name(&name) {
                    continue;
                }
                let lower_name = name.to_ascii_lowercase();
                if PRIORITY_SOURCE_DIRS.contains(&lower_name.as_str()) {
                    priority_queue.push_back((path, depth + 1));
                } else {
                    normal_queue.push_back((path, depth + 1));
                }
                continue;
            }

            if !ft.is_file() {
                continue;
            }
            let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
                continue;
            };
            if !is_supported_web_source_ext(ext) {
                continue;
            }
            let ext_lower = ext.to_ascii_lowercase();
            let lower_name = name.to_ascii_lowercase();
            if lower_name.ends_with(".min.html") || lower_name.ends_with(".bundle.jsx") {
                continue;
            }

            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let size_bytes = meta.len();
            if size_bytes == 0 || size_bytes > MAX_COMPONENT_FILE_BYTES {
                continue;
            }
            let mtime_secs = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);

            let rel_path = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            let rel_path_lower = rel_path.to_ascii_lowercase();
            let file_name = name.into_owned();
            let stem_raw = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(&file_name);
            let stem_lower = stem_raw.to_ascii_lowercase();
            let stem_tokens = split_identifier_tokens(stem_raw);
            let is_test_like = is_test_or_story_path(&rel_path_lower);

            files.push(IndexedFile {
                abs_path: path,
                rel_path,
                rel_path_lower,
                file_name,
                stem_lower,
                stem_tokens,
                ext_lower,
                size_bytes,
                mtime_secs,
                is_test_like,
            });
        }
    }

    (files, timed_out)
}

fn is_test_or_story_path(rel_lower: &str) -> bool {
    rel_lower.contains("/__tests__/")
        || rel_lower.starts_with("__tests__/")
        || rel_lower.contains("/__mocks__/")
        || rel_lower.contains(".test.")
        || rel_lower.contains(".spec.")
        || rel_lower.contains(".stories.")
}

fn load_or_cache_file_text(
    index: &CachedProjectIndex,
    file: &IndexedFile,
) -> Option<(Arc<String>, Arc<String>)> {
    if let Ok(guard) = index.content_cache.lock() {
        if let Some(cached) = guard.entries.get(&file.rel_path) {
            if cached.mtime_secs == file.mtime_secs && cached.size_bytes == file.size_bytes {
                return Some((Arc::clone(&cached.text), Arc::clone(&cached.lower)));
            }
        }
    }

    let raw = fs::read_to_string(&file.abs_path).ok()?;
    if raw.as_bytes().contains(&0) {
        return None;
    }
    let lower_str = raw.to_ascii_lowercase();
    let text_arc = Arc::new(raw);
    let lower_arc = Arc::new(lower_str);

    let byte_cost = text_arc.len().saturating_mul(2);
    if text_arc.len() <= MAX_CACHED_FILE_BYTES {
        if let Ok(mut guard) = index.content_cache.lock() {
            if guard.total_bytes.saturating_add(byte_cost) <= MAX_PROJECT_CONTENT_CACHE_BYTES {
                guard.total_bytes = guard.total_bytes.saturating_add(byte_cost);
                guard.entries.insert(
                    file.rel_path.clone(),
                    CachedFileText {
                        mtime_secs: file.mtime_secs,
                        size_bytes: file.size_bytes,
                        text: Arc::clone(&text_arc),
                        lower: Arc::clone(&lower_arc),
                    },
                );
            }
        }
    }

    Some((text_arc, lower_arc))
}

// ============================================================================
// Weighted Scoring & Token Matching
// ============================================================================

#[derive(Debug, Clone)]
struct Needle {
    orig: String,
    lower: String,
    is_ascii: bool,
}

impl Needle {
    fn new(raw: &str) -> Self {
        let orig = raw.to_string();
        let lower = raw.to_ascii_lowercase();
        let is_ascii = raw.is_ascii();
        Self {
            orig,
            lower,
            is_ascii,
        }
    }
}

struct PreparedNeedles {
    route_segments_lower: Vec<String>,
    route_tokens: Vec<String>,
    texts: Vec<Needle>,
    ids: Vec<Needle>,
    semantic_classes: Vec<Needle>,
    utility_classes: Vec<Needle>,
    arias: Vec<Needle>,
    hint_tokens: Vec<String>,
    control_type_lower: Option<String>,
}

impl PreparedNeedles {
    fn from_query(query: &WebLocateQuery) -> Self {
        let mut route_segments_lower = Vec::new();
        let mut route_tokens_set = HashSet::new();
        let mut route_tokens = Vec::new();

        for seg in &query.route_segments {
            let clean = seg.trim().to_ascii_lowercase();
            if clean.len() < 2 {
                continue;
            }
            route_segments_lower.push(clean.clone());
            for tok in split_identifier_tokens(&clean) {
                for variant in stem_variants(&tok) {
                    if variant.len() >= 3 && route_tokens_set.insert(variant.clone()) {
                        route_tokens.push(variant);
                    }
                }
            }
        }

        let texts: Vec<Needle> = query
            .visible_texts
            .iter()
            .map(|s| collapse_whitespace(s))
            .filter(|s| s.chars().count() >= 2)
            .take(8)
            .map(|s| Needle::new(&s))
            .collect();

        let ids: Vec<Needle> = query
            .element_ids
            .iter()
            .map(|s| s.trim())
            .filter(|s| !is_noise_id(s))
            .take(6)
            .map(Needle::new)
            .collect();

        let mut semantic_classes = Vec::new();
        let mut utility_classes = Vec::new();
        for cls in query.class_names.iter().take(12) {
            let trimmed = cls.trim();
            if is_noise_class(trimmed) {
                continue;
            }
            if is_utility_class(trimmed) {
                if utility_classes.len() < 4 {
                    utility_classes.push(Needle::new(trimmed));
                }
            } else if semantic_classes.len() < 8 {
                semantic_classes.push(Needle::new(trimmed));
            }
        }

        let arias: Vec<Needle> = query
            .aria_labels
            .iter()
            .map(|s| collapse_whitespace(s))
            .filter(|s| s.chars().count() >= 2)
            .take(6)
            .map(|s| Needle::new(&s))
            .collect();

        let mut hint_set = HashSet::new();
        let mut hint_tokens = Vec::new();
        for src in ids
            .iter()
            .chain(semantic_classes.iter())
            .map(|n| n.orig.as_str())
            .chain(query.page_title.as_deref())
        {
            for tok in split_identifier_tokens(src) {
                if tok.len() >= 3 && hint_set.insert(tok.clone()) {
                    hint_tokens.push(tok);
                }
            }
        }

        Self {
            route_segments_lower,
            route_tokens,
            texts,
            ids,
            semantic_classes,
            utility_classes,
            arias,
            hint_tokens,
            control_type_lower: query
                .control_type
                .as_deref()
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty()),
        }
    }

    fn content_category_count(&self) -> usize {
        usize::from(!self.texts.is_empty())
            + usize::from(!self.ids.is_empty())
            + usize::from(!self.semantic_classes.is_empty())
            + usize::from(!self.arias.is_empty())
    }

    fn has_content_signals(&self) -> bool {
        self.content_category_count() > 0
    }

    fn has_any_signals(&self) -> bool {
        self.has_content_signals() || !self.route_segments_lower.is_empty()
    }
}

fn split_identifier_tokens(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = input.chars().collect();

    for (idx, &ch) in chars.iter().enumerate() {
        if !ch.is_alphanumeric() {
            if !cur.is_empty() {
                tokens.push(cur.to_ascii_lowercase());
                cur.clear();
            }
            continue;
        }
        let split_camel = idx > 0
            && ch.is_uppercase()
            && chars[idx - 1].is_lowercase()
            && !cur.is_empty();
        if split_camel {
            tokens.push(cur.to_ascii_lowercase());
            cur.clear();
        }
        cur.push(ch);
    }
    if !cur.is_empty() {
        tokens.push(cur.to_ascii_lowercase());
    }
    tokens
}

fn stem_variants(token: &str) -> Vec<String> {
    let mut out = vec![token.to_string()];
    if token.len() >= 6 && token.ends_with("ments") {
        out.push(token[..token.len() - 5].to_string());
        out.push(token[..token.len() - 1].to_string());
    } else if token.len() >= 5 && token.ends_with("ment") {
        out.push(token[..token.len() - 4].to_string());
    } else if token.len() >= 5 && token.ends_with("ies") {
        out.push(format!("{}y", &token[..token.len() - 3]));
    } else if token.len() >= 4 && token.ends_with('s') && !token.ends_with("ss") {
        out.push(token[..token.len() - 1].to_string());
    }
    out
}

fn score_file_path(file: &IndexedFile, needles: &PreparedNeedles) -> (i32, bool) {
    let mut score = 0i32;
    let mut route_hit = false;

    for seg in &needles.route_segments_lower {
        if file.stem_lower == *seg {
            score += 36;
            route_hit = true;
        } else if file.rel_path_lower.contains(&format!("/{seg}/"))
            || file.rel_path_lower.starts_with(&format!("{seg}/"))
        {
            score += 24;
            route_hit = true;
        } else if file.stem_lower.contains(seg) {
            score += 20;
            route_hit = true;
        }
    }

    let mut route_tok_hits = 0i32;
    for rtok in &needles.route_tokens {
        if file
            .stem_tokens
            .iter()
            .any(|st| st == rtok || (rtok.len() >= 4 && st.starts_with(rtok)))
        {
            route_tok_hits += 1;
            route_hit = true;
        }
    }
    score += (route_tok_hits * 16).min(32);

    let mut hint_hits = 0i32;
    for htok in &needles.hint_tokens {
        if file.stem_tokens.iter().any(|st| st == htok) {
            hint_hits += 1;
        }
    }
    score += (hint_hits * 18).min(36);

    if file.rel_path_lower.contains("components/")
        || file.rel_path_lower.contains("pages/")
        || file.rel_path_lower.contains("views/")
    {
        score += 4;
    }
    if file.is_test_like {
        score -= 40;
    }

    (score, route_hit)
}

fn file_contains_any_needle(text: &str, lower: &str, needles: &PreparedNeedles) -> bool {
    for n in needles
        .ids
        .iter()
        .chain(needles.texts.iter())
        .chain(needles.semantic_classes.iter())
        .chain(needles.arias.iter())
    {
        if needle_in_haystack(text, lower, n) {
            return true;
        }
    }
    false
}

#[inline]
fn needle_in_haystack(orig_haystack: &str, lower_haystack: &str, needle: &Needle) -> bool {
    if needle.is_ascii {
        lower_haystack.contains(&needle.lower)
    } else {
        orig_haystack.contains(&needle.orig) || lower_haystack.contains(&needle.lower)
    }
}

fn contains_css_token(haystack_lower: &str, token_lower: &str) -> bool {
    if token_lower.is_empty() || haystack_lower.len() < token_lower.len() {
        return false;
    }
    let h_bytes = haystack_lower.as_bytes();
    let mut offset = 0usize;
    while let Some(rel_pos) = haystack_lower[offset..].find(token_lower) {
        let start = offset + rel_pos;
        let end = start + token_lower.len();
        let before_ok = start == 0 || !is_ident_byte(h_bytes[start - 1]);
        let after_ok = end == h_bytes.len() || !is_ident_byte(h_bytes[end]);
        if before_ok && after_ok {
            return true;
        }
        offset = start + 1;
        while offset < haystack_lower.len() && !haystack_lower.is_char_boundary(offset) {
            offset += 1;
        }
        if offset >= haystack_lower.len() {
            break;
        }
    }
    false
}

#[inline]
fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}

struct LineScanResult {
    score: i32,
    best_line: usize,
    snippet: String,
    matched_signals: Vec<String>,
}

fn score_text_lines(
    text: &str,
    lower: &str,
    needles: &PreparedNeedles,
    track_style_blocks: bool,
) -> Option<LineScanResult> {
    let orig_lines: Vec<&str> = text.lines().collect();
    let lower_lines: Vec<&str> = lower.lines().collect();
    let count = orig_lines.len().min(lower_lines.len());
    if count == 0 {
        return None;
    }

    let mut line_scores: Vec<i32> = vec![0; count];
    let mut best_idx: Option<usize> = None;
    let mut best_line_score = 0i32;

    let mut file_hit_id = false;
    let mut file_hit_aria = false;
    let mut file_hit_class = false;
    let mut file_hit_texts: HashSet<usize> = HashSet::new();
    let mut in_style_block = false;

    for idx in 0..count {
        let raw = orig_lines[idx];
        let low = lower_lines[idx];
        let trimmed_low = low.trim_start();

        if track_style_blocks {
            if trimmed_low.starts_with("<style") {
                in_style_block = true;
            }
            if trimmed_low.contains("</style>") {
                in_style_block = false;
            }
        }

        if trimmed_low.is_empty() {
            continue;
        }

        let is_comment = trimmed_low.starts_with("//")
            || trimmed_low.starts_with("/*")
            || trimmed_low.starts_with('*')
            || trimmed_low.starts_with("<!--");

        let mut lscore = 0i32;
        let has_id_attr = low.contains("id=") || low.contains("data-testid");
        let has_class_attr = low.contains("classname")
            || low.contains("class=")
            || low.contains("class:")
            || low.contains("styles.")
            || low.contains("cn(")
            || low.contains("clsx(");
        let has_aria_attr = low.contains("aria-label")
            || low.contains("aria-labelledby")
            || low.contains("title=")
            || low.contains("placeholder=")
            || low.contains("alt=");

        // 1. Element IDs
        for id_n in &needles.ids {
            if contains_css_token(low, &id_n.lower) {
                lscore += if has_id_attr { 115 } else { 45 };
                file_hit_id = true;
                break;
            }
        }

        // 2. Aria labels / titles
        if has_aria_attr {
            for aria_n in &needles.arias {
                if needle_in_haystack(raw, low, aria_n) {
                    lscore += 85;
                    file_hit_aria = true;
                    break;
                }
            }
        }

        // 3. Visible text matches
        for (t_idx, t_n) in needles.texts.iter().enumerate() {
            if !needle_in_haystack(raw, low, t_n) {
                continue;
            }
            let exact_case = raw.contains(&t_n.orig);
            let in_markup_text = raw.contains('>') && raw.contains('<');
            let len_bonus = (t_n.orig.chars().count().min(24) as i32) / 2;
            let base = if t_idx == 0 {
                if exact_case && in_markup_text {
                    95
                } else if exact_case {
                    82
                } else {
                    65
                }
            } else if exact_case {
                55
            } else {
                40
            };
            lscore += base + len_bonus;
            file_hit_texts.insert(t_idx);
            break;
        }

        // 4. CSS classes (semantic classes heavily weighted over Tailwind utilities)
        let mut sem_cls_hits = 0i32;
        for cls_n in &needles.semantic_classes {
            if contains_css_token(low, &cls_n.lower) {
                sem_cls_hits += 1;
            }
        }
        if sem_cls_hits > 0 {
            let per_hit = if has_class_attr { 55 } else { 28 };
            lscore += (sem_cls_hits * per_hit).min(110);
            file_hit_class = true;
        } else if has_class_attr {
            let mut util_hits = 0i32;
            for cls_n in &needles.utility_classes {
                if contains_css_token(low, &cls_n.lower) {
                    util_hits += 1;
                }
            }
            lscore += (util_hits * 8).min(16);
        }

        if lscore == 0 {
            continue;
        }

        // 5. Control-type tag affinity bonus on matched line
        if let Some(ref ct) = needles.control_type_lower {
            if line_matches_control_type(low, ct) {
                lscore += 12;
            }
        }

        if is_comment {
            lscore /= 4;
        } else if in_style_block {
            lscore = (lscore * 35) / 100;
        }

        line_scores[idx] = lscore;
        if lscore > best_line_score {
            best_line_score = lscore;
            best_idx = Some(idx);
        }
    }

    let best_idx = best_idx?;
    if best_line_score <= 0 {
        return None;
    }

    // Aggregate nearby component context (±12 lines around the peak line).
    let win_start = best_idx.saturating_sub(12);
    let win_end = (best_idx + 13).min(count);
    let mut neighbor_bonus = 0i32;
    for (idx, &sc) in line_scores[win_start..win_end].iter().enumerate() {
        let abs_idx = win_start + idx;
        if abs_idx != best_idx && sc > 0 {
            neighbor_bonus += (sc / 2).min(45);
        }
    }
    neighbor_bonus = neighbor_bonus.min(120);

    let mut matched_signals = Vec::new();
    let mut categories = 0i32;
    if file_hit_id {
        matched_signals.push("id".to_string());
        categories += 1;
    }
    if !file_hit_texts.is_empty() {
        matched_signals.push("text".to_string());
        categories += 1;
    }
    if file_hit_class {
        matched_signals.push("class".to_string());
        categories += 1;
    }
    if file_hit_aria {
        matched_signals.push("aria".to_string());
        categories += 1;
    }

    let multi_text_bonus = ((file_hit_texts.len().saturating_sub(1)).min(4) as i32) * 20;
    let synergy_bonus = (categories.saturating_sub(1)) * 35;
    let total_score = best_line_score + neighbor_bonus + multi_text_bonus + synergy_bonus;

    let snippet = truncate_chars(&collapse_whitespace(orig_lines[best_idx]), MAX_SNIPPET_CHARS);
    Some(LineScanResult {
        score: total_score,
        best_line: best_idx + 1,
        snippet,
        matched_signals,
    })
}

fn line_matches_control_type(line_lower: &str, ct: &str) -> bool {
    match ct {
        "button" | "splitbutton" => line_lower.contains("<button") || line_lower.contains("<btn"),
        "hyperlink" | "link" => line_lower.contains("<a ") || line_lower.contains("<link"),
        "edit" | "textbox" => line_lower.contains("<input") || line_lower.contains("<textarea"),
        "heading" => {
            line_lower.contains("<h1")
                || line_lower.contains("<h2")
                || line_lower.contains("<h3")
                || line_lower.contains("<h4")
        }
        "image" => line_lower.contains("<img") || line_lower.contains("<svg"),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "atp_web_locate_{}_{}_{}",
            tag,
            std::process::id(),
            nanos
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn write_utf8_file(path: &Path, content: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent dirs");
        }
        fs::write(path, content.as_bytes()).expect("write test file");
    }

    #[test]
    fn decodes_file_url_with_chinese_utf8_percent_encoding_and_locates_exact_html_line_and_outer_tag()
    {
        let root = make_temp_dir("file_url_cn");
        let cn_dir = root.join("测试项目").join("静态页面");
        let html_path = cn_dir.join("演示 卡片.html");

        let html = r#"<!DOCTYPE html>
<html lang="zh-CN">
<head>
  <meta charset="UTF-8" />
  <title>部署控制台</title>
</head>
<body>
  <!-- <button id="btn-deploy" class="deploy-cta">立即部署</button> -->
  <main id="app" class="page-shell">
    <section id="deploy-panel" class="deploy-card shadow-lg">
      <h2 class="panel-heading">生产环境发布</h2>
      <p class="panel-desc">确认版本后执行灰度发布</p>
      <button id="btn-deploy" class="deploy-cta btn-primary" aria-label="立即触发部署">立即部署</button>
    </section>
  </main>
</body>
</html>
"#;
        write_utf8_file(&html_path, html);

        // Build percent-encoded `file:///` URL with Chinese directories, space, query, and fragment.
        let parsed = Url::from_file_path(&html_path).expect("Url::from_file_path");
        let raw_url = format!("{}?env=prod#btn-deploy", parsed.as_str());
        assert!(
            raw_url.contains("%E6%B5%8B%E8%AF%95%E9%A1%B9%E7%9B%AE"),
            "expected UTF-8 percent-encoded Chinese segment in {raw_url}"
        );

        let decoded = decode_file_url_to_path(&raw_url).expect("decode file:/// URL");
        assert_eq!(
            decoded.to_string_lossy().to_ascii_lowercase(),
            html_path.to_string_lossy().to_ascii_lowercase()
        );

        // Also test percent-encoded Windows drive colon `file:///C%3A/...`
        let encoded_colon = "file:///C%3A/%E6%B5%8B%E8%AF%95/hello%20world.html#top";
        let decoded_colon = decode_file_url_to_path(encoded_colon).expect("decode %3A path");
        assert_eq!(
            decoded_colon.to_string_lossy().replace('\\', "/"),
            "C:/测试/hello world.html"
        );

        let query = WebLocateQuery {
            url: raw_url.clone(),
            visible_texts: vec!["立即部署".to_string()],
            element_ids: vec!["btn-deploy".to_string()],
            class_names: vec!["deploy-cta".to_string(), "btn-primary".to_string()],
            aria_labels: vec!["立即触发部署".to_string()],
            control_type: Some("Button".to_string()),
            ..WebLocateQuery::default()
        };

        let hit = locate_file_url_source(
            &raw_url,
            &query,
            Duration::from_millis(DEFAULT_LOCATE_BUDGET_MS),
        )
        .expect("locate local HTML button");

        assert_eq!(hit.kind, WebSourceKind::LocalHtmlFile);
        assert_eq!(hit.file_name, "演示 卡片.html");
        assert_eq!(hit.line, 13, "must match line 13 (skipping commented line 8)");
        assert_eq!(hit.location, "演示 卡片.html:13");
        assert!(
            hit.outer_tag_snippet.starts_with("<button ")
                && hit.outer_tag_snippet.contains("id=\"btn-deploy\"")
                && hit.outer_tag_snippet.ends_with("</button>"),
            "unexpected outer tag snippet: {}",
            hit.outer_tag_snippet
        );
        assert!(
            hit.elapsed_ms <= DEFAULT_LOCATE_BUDGET_MS,
            "HTML locate took {}ms > {}ms",
            hit.elapsed_ms,
            DEFAULT_LOCATE_BUDGET_MS
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn locates_react_deploy_card_within_180ms_and_skips_ignored_directories() {
        let root = make_temp_dir("react_mini_app");

        // Decoy copies inside ALL ignored directories with identical/higher matching keywords.
        let decoy_code = r#"export function DeployCard() {
  return (
    <section id="deploy-card-prod" className="deploy-card" aria-label="生产部署卡片">
      <button className="deploy-cta">立即发布到生产</button>
    </section>
  );
}
"#;
        for ignored in ["node_modules", ".git", "dist", ".next", "target", "build", "out"] {
            write_utf8_file(
                &root.join(ignored).join("pkg").join("DeployCard.tsx"),
                decoy_code,
            );
        }

        // Decoy test file (should lose to real component).
        write_utf8_file(
            &root.join("src").join("components").join("DeployCard.test.tsx"),
            r#"import { DeployCard } from './DeployCard';
test('renders deploy cta', () => {
  expect('立即发布到生产').toBeTruthy();
});
"#,
        );

        // Decoy unrelated components to exercise concurrent multi-file scanning (>64 files).
        for i in 0..80 {
            write_utf8_file(
                &root
                    .join("src")
                    .join("components")
                    .join(format!("MetricTile{i}.tsx")),
                &format!(
                    "export function MetricTile{i}() {{\n  return <div className=\"metric-tile\">Metric #{i}</div>;\n}}\n"
                ),
            );
        }

        // Target React component with exact line 42 button!
        let mut target_lines: Vec<String> = Vec::new();
        target_lines.push("import React from 'react';".to_string());
        for idx in 2..=38 {
            target_lines.push(format!("// filler comment line {idx}"));
        }
        target_lines.push("export function DeployCard() {".to_string()); // line 39
        target_lines.push("  return (".to_string()); // line 40
        target_lines.push(
            "    <section id=\"deploy-card-prod\" className=\"deploy-card rounded-xl p-4\">"
                .to_string(),
        ); // line 41
        target_lines.push(
            "      <button className=\"deploy-cta\" aria-label=\"生产部署按钮\">立即发布到生产</button>"
                .to_string(),
        ); // line 42
        target_lines.push("    </section>".to_string()); // line 43
        target_lines.push("  );".to_string()); // line 44
        target_lines.push("}".to_string()); // line 45
        write_utf8_file(
            &root.join("src").join("components").join("DeployCard.tsx"),
            &target_lines.join("\n"),
        );

        let query = WebLocateQuery {
            url: "http://localhost:5173/deployments/production".to_string(),
            route_segments: extract_url_route_segments(
                "http://localhost:5173/deployments/production",
            ),
            visible_texts: vec!["立即发布到生产".to_string()],
            element_ids: vec!["deploy-card-prod".to_string()],
            class_names: vec!["deploy-card".to_string(), "deploy-cta".to_string()],
            aria_labels: vec!["生产部署按钮".to_string()],
            control_type: Some("Button".to_string()),
            page_title: Some("Deployments".to_string()),
        };

        let wall_start = Instant::now();
        let hit = locate_localhost_source(
            &root,
            &query,
            Duration::from_millis(DEFAULT_LOCATE_BUDGET_MS),
        )
        .expect("locate DeployCard.tsx");
        let wall_ms = wall_start.elapsed().as_millis() as u64;

        assert_eq!(hit.kind, WebSourceKind::LocalhostComponent);
        assert_eq!(hit.rel_path, "src/components/DeployCard.tsx");
        assert_eq!(hit.file_name, "DeployCard.tsx");
        assert_eq!(hit.line, 42);
        assert_eq!(hit.location, "src/components/DeployCard.tsx:42");
        assert!(
            wall_ms <= DEFAULT_LOCATE_BUDGET_MS && hit.elapsed_ms <= DEFAULT_LOCATE_BUDGET_MS,
            "React locate exceeded 180ms budget: wall={}ms, reported={}ms",
            wall_ms,
            hit.elapsed_ms
        );

        // Verify ignored directories were completely absent from the index.
        let (idx, _) = get_or_build_project_index(&root, Instant::now() + Duration::from_secs(1));
        for f in &idx.files {
            for ignored in ["node_modules", ".git", "dist", ".next", "target", "build", "out"] {
                assert!(
                    !f.rel_path_lower.starts_with(&format!("{ignored}/"))
                        && !f.rel_path_lower.contains(&format!("/{ignored}/")),
                    "ignored directory `{ignored}` leaked into index: {}",
                    f.rel_path
                );
            }
        }

        // Warm LRU cache re-query should be even faster and deterministic.
        let warm_start = Instant::now();
        let warm_hit = locate_localhost_source(
            &root,
            &query,
            Duration::from_millis(DEFAULT_LOCATE_BUDGET_MS),
        )
        .expect("warm LRU locate DeployCard.tsx");
        let warm_ms = warm_start.elapsed().as_millis() as u64;
        assert_eq!(warm_hit.location, "src/components/DeployCard.tsx:42");
        assert!(warm_ms <= DEFAULT_LOCATE_BUDGET_MS);

        eprintln!(
            "[web_source_locate benchmark] react_cold_ms={wall_ms} react_warm_ms={warm_ms} scanned={}",
            hit.files_scanned
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn locates_vue_and_html_components_within_180ms_and_prefers_template_over_style() {
        let root = make_temp_dir("vue_html_mini_app");

        write_utf8_file(
            &root.join("src").join("views").join("ReleaseCard.vue"),
            r#"<template>
  <div id="release-card" class="release-card" aria-label="发布进度卡">
    <h3>灰度发布状态</h3>
    <button class="release-btn">回滚上一版本</button>
  </div>
</template>

<script setup lang="ts">
const status = 'running';
</script>

<style scoped>
.release-card {
  padding: 16px;
}
.release-btn {
  color: white;
}
</style>
"#,
        );

        write_utf8_file(
            &root.join("public").join("landing.html"),
            r#"<!DOCTYPE html>
<html>
<body>
  <section id="pricing-box" class="pricing-banner">
    <h1>企业版订阅方案</h1>
  </section>
</body>
</html>
"#,
        );

        // Vue lookup
        let vue_query = WebLocateQuery {
            url: "http://localhost:3000/release".to_string(),
            route_segments: extract_url_route_segments("http://localhost:3000/release"),
            visible_texts: vec!["回滚上一版本".to_string()],
            class_names: vec!["release-btn".to_string()],
            control_type: Some("Button".to_string()),
            ..WebLocateQuery::default()
        };
        let vue_hit = locate_localhost_source(
            &root,
            &vue_query,
            Duration::from_millis(DEFAULT_LOCATE_BUDGET_MS),
        )
        .expect("locate ReleaseCard.vue");
        assert_eq!(vue_hit.rel_path, "src/views/ReleaseCard.vue");
        assert_eq!(vue_hit.file_name, "ReleaseCard.vue");
        assert_eq!(
            vue_hit.line, 4,
            "must locate <template> button line 4 rather than <style> rule"
        );
        assert!(vue_hit.elapsed_ms <= DEFAULT_LOCATE_BUDGET_MS);

        // HTML lookup inside localhost workspace
        let html_query = WebLocateQuery {
            url: "http://127.0.0.1:8080/landing.html".to_string(),
            route_segments: extract_url_route_segments("http://127.0.0.1:8080/landing.html"),
            visible_texts: vec!["企业版订阅方案".to_string()],
            element_ids: vec!["pricing-box".to_string()],
            class_names: vec!["pricing-banner".to_string()],
            ..WebLocateQuery::default()
        };
        let html_hit = locate_localhost_source(
            &root,
            &html_query,
            Duration::from_millis(DEFAULT_LOCATE_BUDGET_MS),
        )
        .expect("locate public/landing.html");
        assert_eq!(html_hit.rel_path, "public/landing.html");
        assert_eq!(html_hit.file_name, "landing.html");
        assert!(matches!(html_hit.line, 4 | 5));
        assert!(html_hit.elapsed_ms <= DEFAULT_LOCATE_BUDGET_MS);

        eprintln!(
            "[web_source_locate benchmark] vue_ms={} html_ms={}",
            vue_hit.elapsed_ms, html_hit.elapsed_ms
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn project_lru_cache_evicts_least_recently_used_and_honors_zero_budget_gracefully() {
        let mut lru = ProjectLruCache::new(2);
        let mk = |key: &str| {
            Arc::new(CachedProjectIndex {
                root_key: key.to_string(),
                indexed_at: Instant::now(),
                complete: true,
                files: Vec::new(),
                content_cache: Mutex::new(ProjectContentCache::default()),
            })
        };

        lru.put(mk("proj_a"));
        lru.put(mk("proj_b"));
        assert_eq!(lru.len(), 2);
        // Touch proj_a so proj_b becomes LRU
        assert!(lru.get_fresh("proj_a", Instant::now()).is_some());
        lru.put(mk("proj_c"));
        assert_eq!(lru.len(), 2);
        assert!(lru.get_fresh("proj_b", Instant::now()).is_none());
        assert!(lru.get_fresh("proj_a", Instant::now()).is_some());
        assert!(lru.get_fresh("proj_c", Instant::now()).is_some());

        // Zero budget returns None cleanly without panicking.
        let root = make_temp_dir("zero_budget");
        write_utf8_file(&root.join("src/App.tsx"), "export const App = () => <div>Hi</div>;");
        let q = WebLocateQuery {
            visible_texts: vec!["Hi".to_string()],
            ..WebLocateQuery::default()
        };
        assert!(locate_localhost_source(&root, &q, Duration::ZERO).is_none());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn locates_svelte_component_and_resolves_project_root_from_port_and_cmdline() {
        let root = make_temp_dir("svelte_and_root_resolve");
        write_utf8_file(
            &root.join("src").join("routes").join("DeployWidget.svelte"),
            r#"<script lang="ts">
  export let env = "staging";
</script>

<article id="svelte-deploy-box" class="svelte-deploy-card" aria-label="Svelte部署卡片">
  <h2>预发环境发布</h2>
  <button class="svelte-deploy-btn">触发构建</button>
</article>
"#,
        );

        let ctx = AdapterContext {
            window_title: "Deploy Widget - Google Chrome".to_string(),
            primary_element: Some(UiaElementInfo {
                name: "触发构建".to_string(),
                control_type: "Button".to_string(),
                class_name: "svelte-deploy-btn".to_string(),
                ancestors: vec![
                    "Group(name=\"Svelte部署卡片\", id=\"svelte-deploy-box\", class=\"svelte-deploy-card\")"
                        .to_string(),
                ],
                ..UiaElementInfo::default()
            }),
            ..AdapterContext::default()
        };

        let url = "http://localhost:4173/#/deploy/staging";
        let query = build_query_from_context(&ctx, url);
        assert!(query.route_segments.iter().any(|s| s == "deploy"));
        assert!(query.element_ids.iter().any(|s| s == "svelte-deploy-box"));
        assert!(query.class_names.iter().any(|s| s == "svelte-deploy-btn"));

        let hit = locate_localhost_source(
            &root,
            &query,
            Duration::from_millis(DEFAULT_LOCATE_BUDGET_MS),
        )
        .expect("locate DeployWidget.svelte");
        assert_eq!(hit.rel_path, "src/routes/DeployWidget.svelte");
        assert_eq!(hit.file_name, "DeployWidget.svelte");
        assert!(matches!(hit.line, 5 | 7));
        assert!(hit.elapsed_ms <= DEFAULT_LOCATE_BUDGET_MS);

        // Read-only TCP port -> listening PID -> PEB CWD fallback test.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind loopback port");
        let port = listener.local_addr().expect("local_addr").port();
        let resolved_port_cwd = resolve_localhost_project_root(port, None, None, None)
            .expect("resolve cwd from listening TCP port");
        assert!(resolved_port_cwd.is_dir());
        drop(listener);

        // Command-line `--directory` and `\node_modules\` fallback test.
        let cmdline_dir = format!("python.exe -m http.server 8000 --directory \"{}\"", root.display());
        let resolved_cmd = resolve_localhost_project_root(0, None, Some(&cmdline_dir), None)
            .expect("resolve root from --directory");
        assert_eq!(
            resolved_cmd.to_string_lossy().to_ascii_lowercase(),
            root.to_string_lossy().to_ascii_lowercase()
        );

        let nm_bin = root
            .join("node_modules")
            .join("vite")
            .join("bin")
            .join("vite.js");
        let cmdline_nm = format!("node.exe \"{}\"", nm_bin.display());
        let resolved_nm = resolve_localhost_project_root(0, None, Some(&cmdline_nm), None)
            .expect("resolve root from node_modules cmdline");
        assert_eq!(
            resolved_nm.to_string_lossy().to_ascii_lowercase(),
            root.to_string_lossy().to_ascii_lowercase()
        );

        let _ = fs::remove_dir_all(&root);
    }
}
