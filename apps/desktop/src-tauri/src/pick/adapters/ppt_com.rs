//! PowerPoint / WPS Presentation COM adapter (Wave M4 slice `m4-ppt-com`).
//!
//! Resolves all 6 PPT / WPP breakpoints:
//! 1. Unified medium-integrity persistent STA channel via `BrokerClient::call_office_com`
//!    (reusing `$global:ATP_COM_CACHE` across hover, tap, drag, and deep adapter calls).
//! 2. Complete 7-tuple cache key `(hwnd, win_rect, dpi_milli, slide_index, zoom_pct, scroll_x, scroll_y)`
//!    with per-HWND and global invalidation hooks (`scout::on_scroll_invalidate`), without
//!    self-destroying valid cache before tap/drag.
//! 3. Edit-mode & view-mode resilience: `RPC_E_CALL_REJECTED (0x80010001)` 150ms x 3 retries,
//!    `Selection.SlideRange(1)` & `SlideShowWindows(1).View.Slide` fallbacks, and
//!    `TextFrame` / `TextFrame2` (`TextRange2`) / Table cell text chains.
//! 4. Full shape depth: recursive multi-level `GroupItems` expansion (no `ratio >= 0.85` gate),
//!    `Table` cell decomposition `(row, col, text, rect)`, `SmartArt.AllNodes`, `Chart` title &
//!    series, thin line preservation (`Width < 1 || Height < 1` padded to `>= 6dip` hit band with
//!    `CapturedGeometry::Polyline`), reverse Z-order enumeration (topmost first under 160 cap),
//!    and explicit `is_ppt_full_slide_backdrop` exclusion in drag.
//! 5. Single-pass Rust-side Per-Monitor DPI scaling (zero `$dpiScale` in PowerShell) outputting
//!    `CapturedGeometry::RotatedRect` / `Polyline` / `Rect`, strict process-to-ProgID binding
//!    (`wpp.exe`/`wps.exe` -> `KWPP.Application`, `powerpnt.exe` -> `PowerPoint.Application`),
//!    `slide.NotesPage` speaker notes + thumbnail slide indices, canonical `display_name`
//!    (`PPT·第4页` / `WPS演示·第4页`), and strictly ZERO `.Select()` side effects.

use crate::broker::{BrokerClient, ComScriptReq};
use crate::captures::ScreenRect;
use crate::pick::adapters::office::{self, OfficeAppKind};
use crate::pick::adapters::{AdapterContext, AdapterOutput};
use crate::pick::blue_selection::{polyline_touches_or_encloses_rect, rects_intersect};
use crate::pick::grounding::{dip_to_px, sanitize_dpi_scale, MonitorSpace};
use crate::pick::types::CapturedGeometry;
use crate::window::dpi_scale_for_hwnd;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::UI::HiDpi::LogicalToPhysicalPointForPerMonitorDPI;
use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

const PPT_HOVER_FRESH_MS: u64 = 1200;
const PPT_HOVER_STALE_SERVE_MS: u64 = 4500;
const PPT_HOVER_FAIL_COOLDOWN_MS: u64 = 450;
const PPT_MAX_SHAPES_PER_SLIDE: usize = 160;
const PPT_MAX_DRAG_RESULTS: usize = 40;
const PPT_MIN_LINE_HIT_BAND_DIP: i32 = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PptHostApp {
    PowerPoint,
    WpsPresentation,
}

impl PptHostApp {
    pub fn primary_prog_id(self) -> &'static str {
        match self {
            Self::PowerPoint => "PowerPoint.Application",
            Self::WpsPresentation => "KWPP.Application",
        }
    }

    pub fn prog_id_candidates(self) -> &'static [&'static str] {
        match self {
            // Strictly bound to Microsoft PowerPoint — never cross-talks to WPS!
            Self::PowerPoint => &["PowerPoint.Application"],
            // Strictly bound to WPS Presentation — never cross-talks to PowerPoint!
            Self::WpsPresentation => &["KWPP.Application", "Kwpp.Application"],
        }
    }

    pub fn display_prefix(self) -> &'static str {
        match self {
            Self::PowerPoint => "PPT",
            Self::WpsPresentation => "WPS演示",
        }
    }

    pub fn is_wps(self) -> bool {
        matches!(self, Self::WpsPresentation)
    }
}

/// Strictly resolves the PPT host suite from executable name (or path).
/// Returns `None` for non-PPT processes so dual-open PowerPoint and WPS never cross-talk.
pub fn resolve_ppt_host_app(exe_name: &str) -> Option<PptHostApp> {
    let trimmed = exe_name.trim();
    if trimmed.is_empty() {
        return None;
    }
    let base = Path::new(trimmed)
        .file_name()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_else(|| trimmed.to_ascii_lowercase());
    match base.as_str() {
        "powerpnt.exe" => Some(PptHostApp::PowerPoint),
        "wpp.exe" | "wps.exe" | "wpsoffice.exe" => Some(PptHostApp::WpsPresentation),
        _ => None,
    }
}

/// Strictly maps process executable name to its canonical COM ProgID.
/// - `powerpnt.exe` -> `Some("PowerPoint.Application")`
/// - `wpp.exe` / `wps.exe` / `wpsoffice.exe` -> `Some("KWPP.Application")`
pub fn strict_prog_id_for_exe(exe_name: &str) -> Option<&'static str> {
    resolve_ppt_host_app(exe_name).map(PptHostApp::primary_prog_id)
}

/// Returns the strict non-overlapping ProgID candidate list for `exe_name`.
pub fn strict_prog_id_candidates_for_exe(exe_name: &str) -> &'static [&'static str] {
    resolve_ppt_host_app(exe_name)
        .map(PptHostApp::prog_id_candidates)
        .unwrap_or(&[])
}

/// Formats canonical concise capsule `display_name` (e.g. `PPT·第4页` / `WPS演示·第4页`).
pub fn format_ppt_display_name(host_app: PptHostApp, slide_index: i32) -> String {
    let prefix = host_app.display_prefix();
    if slide_index > 0 {
        format!("{prefix}·第{slide_index}页")
    } else {
        prefix.to_string()
    }
}

/// Full 7-tuple slide snapshot cache key covering window identity, geometry, DPI,
/// active slide, zoom percentage, and scroll origin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PptCacheKey {
    pub hwnd: isize,
    pub win_rect: (i32, i32, i32, i32),
    pub dpi_milli: i32,
    pub slide_index: i32,
    pub zoom_pct: i32,
    pub scroll_x: i32,
    pub scroll_y: i32,
}

impl PptCacheKey {
    pub fn window_matches(&self, hwnd: isize, win_rect: ScreenRect, dpi_scale: f64) -> bool {
        self.hwnd == hwnd
            && self.win_rect == (win_rect.x, win_rect.y, win_rect.w, win_rect.h)
            && self.dpi_milli == dpi_scale_to_milli(dpi_scale)
    }

    /// Compact token passed to the persistent STA script to verify view-state equality
    /// in a single COM roundtrip without tearing down valid cache.
    pub fn view_token(&self) -> String {
        format!(
            "{}:{}:{}:{}",
            self.slide_index, self.zoom_pct, self.scroll_x, self.scroll_y
        )
    }
}

#[inline]
pub fn dpi_scale_to_milli(dpi_scale: f64) -> i32 {
    (sanitize_dpi_scale(dpi_scale) * 1000.0).round() as i32
}

/// Returns `true` ONLY for a full-slide (>=85% slide area) textless visual backdrop plate
/// (excluding Tables, Charts, SmartArt, and TableCells).
pub fn is_ppt_full_slide_backdrop(shape_type: &str, text: &str, slide_area_ratio: f64) -> bool {
    slide_area_ratio >= 0.85
        && text.trim().is_empty()
        && !matches!(shape_type, "Table" | "Chart" | "SmartArt" | "TableCell")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PptTableCell {
    pub row: usize,
    pub col: usize,
    pub text: String,
    pub rect: ScreenRect,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PptSmartArtNode {
    pub level: i32,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PptChartSeries {
    pub name: String,
    pub formula: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PptChartInfo {
    pub title: String,
    pub chart_type: String,
    pub series: Vec<PptChartSeries>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PptShapeNode {
    pub shape_id: i32,
    pub shape_name: String,
    pub shape_type: String,
    pub text: String,
    pub z_order: i32,
    pub layer: String,
    pub parent_group_id: Option<i32>,
    pub parent_group_name: String,
    pub group_path: Vec<String>,
    pub group_depth: u8,
    pub rotation_deg: f32,
    pub is_line: bool,
    pub slide_area_ratio: f64,
    pub rect: ScreenRect,
    pub geometry: CapturedGeometry,
    pub geometry_desc: String,
    pub style: String,
    pub table_cells: Vec<PptTableCell>,
    pub smart_art_nodes: Vec<PptSmartArtNode>,
    pub chart_info: Option<PptChartInfo>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PptSlideSnapshot {
    pub cache_key: PptCacheKey,
    pub host_app: PptHostApp,
    pub prog_id: String,
    pub full_name: String,
    pub pres_name: String,
    pub slide_index: i32,
    pub slide_count: i32,
    pub slide_pt_w: f64,
    pub slide_pt_h: f64,
    pub slide_rect: ScreenRect,
    #[serde(default)]
    pub slide_rect_estimated: bool,
    pub notes_text: String,
    pub thumbnail_slides: Vec<i32>,
    pub active_pane_type: i32,
    pub is_slide_show: bool,
    pub display_name: String,
    pub shapes: Vec<PptShapeNode>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PptHoverHit {
    pub slide_index: i32,
    pub shape_id: i32,
    pub rect: ScreenRect,
    pub geometry: CapturedGeometry,
    pub label: String,
    pub display_name: String,
    pub target_key: String,
    pub is_background: bool,
    pub table_cell: Option<PptTableCell>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PptHoverLookup {
    Hit(PptHoverHit),
    InsideSlideEmpty {
        slide_index: i32,
        slide_rect: ScreenRect,
        display_name: String,
    },
    OutsideSlideChrome {
        slide_rect: Option<ScreenRect>,
        slide_index: i32,
        notes_text: String,
        thumbnail_slides: Vec<i32>,
    },
    Loading,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PptProbeOutcome {
    pub host_app: PptHostApp,
    pub prog_id: String,
    pub full_name: String,
    pub pres_name: String,
    pub slide_index: i32,
    pub slide_count: i32,
    pub display_name: String,
    pub notes_text: String,
    pub thumbnail_slides: Vec<i32>,
    pub slide_rect: ScreenRect,
    pub hit_shape: Option<PptShapeNode>,
    pub hit_table_cell: Option<PptTableCell>,
    pub is_background: bool,
    pub rect: ScreenRect,
    pub geometry: CapturedGeometry,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PptDragOutcome {
    pub host_app: PptHostApp,
    pub prog_id: String,
    pub full_name: String,
    pub pres_name: String,
    pub slide_index: i32,
    pub slide_count: i32,
    pub display_name: String,
    pub notes_text: String,
    pub thumbnail_slides: Vec<i32>,
    pub slide_rect: ScreenRect,
    pub shapes: Vec<PptShapeNode>,
    pub matched_cells: Vec<(i32, String, PptTableCell)>,
    pub union_rect: ScreenRect,
    pub geometry: CapturedGeometry,
}

// ---------------------------------------------------------------------------
// Raw JSON schema deserialized from PowerShell 5.1 STA COM script
// ---------------------------------------------------------------------------

fn deserialize_vec_or_single<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: DeserializeOwned,
{
    let val = serde_json::Value::deserialize(deserializer)?;
    match val {
        serde_json::Value::Null => Ok(Vec::new()),
        serde_json::Value::Array(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                if let Ok(parsed) = serde_json::from_value::<T>(item) {
                    out.push(parsed);
                }
            }
            Ok(out)
        }
        other => Ok(serde_json::from_value::<T>(other).into_iter().collect()),
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawTableCellJson {
    #[serde(default)]
    row: usize,
    #[serde(default)]
    col: usize,
    #[serde(default)]
    text: String,
    #[serde(default)]
    pt_left: f64,
    #[serde(default)]
    pt_top: f64,
    #[serde(default)]
    pt_width: f64,
    #[serde(default)]
    pt_height: f64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawSmartArtNodeJson {
    #[serde(default)]
    level: i32,
    #[serde(default)]
    text: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawChartSeriesJson {
    #[serde(default)]
    name: String,
    #[serde(default)]
    formula: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawChartInfoJson {
    #[serde(default)]
    title: String,
    #[serde(default)]
    chart_type: String,
    #[serde(default, deserialize_with = "deserialize_vec_or_single")]
    series: Vec<RawChartSeriesJson>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawShapeJson {
    #[serde(default)]
    shape_id: i32,
    #[serde(default)]
    shape_name: String,
    #[serde(default)]
    shape_type: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    z_order: i32,
    #[serde(default)]
    layer: String,
    #[serde(default)]
    parent_group_id: Option<i32>,
    #[serde(default)]
    parent_group_name: String,
    #[serde(default, deserialize_with = "deserialize_vec_or_single")]
    group_path: Vec<String>,
    #[serde(default)]
    group_depth: u8,
    #[serde(default)]
    pt_left: f64,
    #[serde(default)]
    pt_top: f64,
    #[serde(default)]
    pt_width: f64,
    #[serde(default)]
    pt_height: f64,
    #[serde(default)]
    rotation_deg: f64,
    #[serde(default)]
    is_line: bool,
    #[serde(default)]
    horizontal_flip: bool,
    #[serde(default)]
    vertical_flip: bool,
    #[serde(default)]
    style: String,
    #[serde(default, deserialize_with = "deserialize_vec_or_single")]
    table_cells: Vec<RawTableCellJson>,
    #[serde(default, deserialize_with = "deserialize_vec_or_single")]
    smart_art_nodes: Vec<RawSmartArtNodeJson>,
    #[serde(default)]
    chart_info: Option<RawChartInfoJson>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawSnapshotJson {
    #[serde(default)]
    unchanged: bool,
    #[serde(default)]
    prog_id: String,
    #[serde(default)]
    full_name: String,
    #[serde(default)]
    pres_name: String,
    #[serde(default)]
    slide_index: i32,
    #[serde(default)]
    slide_count: i32,
    #[serde(default)]
    slide_pt_w: f64,
    #[serde(default)]
    slide_pt_h: f64,
    #[serde(default)]
    zoom_pct: i32,
    #[serde(default)]
    scroll_x: i32,
    #[serde(default)]
    scroll_y: i32,
    #[serde(default)]
    raw_slide_rect: Option<ScreenRect>,
    #[serde(default)]
    notes_text: String,
    #[serde(default, deserialize_with = "deserialize_vec_or_single")]
    thumbnail_slides: Vec<i32>,
    #[serde(default)]
    active_pane_type: i32,
    #[serde(default)]
    win_view_type: i32,
    #[serde(default)]
    measured_pane_type: i32,
    #[serde(default = "default_neg_one_f64")]
    split_horizontal: f64,
    #[serde(default = "default_neg_one_f64")]
    split_vertical: f64,
    #[serde(default)]
    is_slide_show: bool,
    #[serde(default, deserialize_with = "deserialize_vec_or_single")]
    shapes: Vec<RawShapeJson>,
}

fn default_neg_one_f64() -> f64 {
    -1.0
}

// ---------------------------------------------------------------------------
// Cache store (per-HWND map + generation guard + scroll invalidation closure)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct CachedSnapshotEntry {
    snapshot: PptSlideSnapshot,
    fetched_at: Instant,
}

#[derive(Debug, Clone, Copy)]
struct TrustedSlideRectEntry {
    win_rect: (i32, i32, i32, i32),
    dpi_milli: i32,
    slide_pt_w_tenths: i32,
    slide_pt_h_tenths: i32,
    slide_rect: ScreenRect,
}

#[derive(Default)]
struct PptCacheStore {
    entries: HashMap<isize, CachedSnapshotEntry>,
    last_trusted_slide_rect: HashMap<isize, TrustedSlideRectEntry>,
    fail_at: HashMap<isize, Instant>,
    inflight: HashSet<isize>,
    generation: u64,
}

static PPT_CACHE: OnceLock<Mutex<PptCacheStore>> = OnceLock::new();

fn ppt_cache() -> &'static Mutex<PptCacheStore> {
    PPT_CACHE.get_or_init(|| Mutex::new(PptCacheStore::default()))
}

/// Invalidates cached PPT slide snapshots for a specific window HWND and bumps generation
/// so any in-flight background refresh from before the invalidation cannot write stale state.
pub fn invalidate_ppt_cache_for_hwnd(hwnd: isize) {
    if let Ok(mut st) = ppt_cache().lock() {
        st.entries.remove(&hwnd);
        st.last_trusted_slide_rect.remove(&hwnd);
        st.fail_at.remove(&hwnd);
        st.generation = st.generation.saturating_add(1);
    }
}

/// Global PPT cache invalidation hook (called by `scout::on_scroll_invalidate`).
pub fn invalidate_ppt_cache_all() {
    if let Ok(mut st) = ppt_cache().lock() {
        st.entries.clear();
        st.last_trusted_slide_rect.clear();
        st.fail_at.clear();
        st.generation = st.generation.saturating_add(1);
    }
}

/// Returns the cached `PptSlideSnapshot` if it matches `(hwnd, win_rect, dpi_milli)` and
/// is within the stale-serve lifetime. Does NOT destroy the cache.
pub fn cached_ppt_slide_snapshot(
    hwnd: isize,
    win_rect: ScreenRect,
    dpi_scale: f64,
) -> Option<PptSlideSnapshot> {
    let st = ppt_cache().lock().ok()?;
    let entry = st.entries.get(&hwnd)?;
    if !entry.snapshot.cache_key.window_matches(hwnd, win_rect, dpi_scale) {
        return None;
    }
    if entry.fetched_at.elapsed() > Duration::from_millis(PPT_HOVER_STALE_SERVE_MS) {
        return None;
    }
    Some(entry.snapshot.clone())
}

fn record_trusted_slide_rect(st: &mut PptCacheStore, hwnd: isize, snapshot: &PptSlideSnapshot) {
    if !snapshot.slide_rect_estimated
        && snapshot.slide_rect.w >= 40
        && snapshot.slide_rect.h >= 30
    {
        st.last_trusted_slide_rect.insert(
            hwnd,
            TrustedSlideRectEntry {
                win_rect: snapshot.cache_key.win_rect,
                dpi_milli: snapshot.cache_key.dpi_milli,
                slide_pt_w_tenths: (snapshot.slide_pt_w * 10.0).round() as i32,
                slide_pt_h_tenths: (snapshot.slide_pt_h * 10.0).round() as i32,
                slide_rect: snapshot.slide_rect,
            },
        );
    }
}

fn cached_trusted_slide_rect(
    hwnd: isize,
    win_rect: ScreenRect,
    dpi_scale: f64,
    slide_pt_w: f64,
    slide_pt_h: f64,
) -> Option<ScreenRect> {
    let st = ppt_cache().lock().ok()?;
    let entry = st.last_trusted_slide_rect.get(&hwnd)?;
    let pt_w_tenths = (slide_pt_w * 10.0).round() as i32;
    let pt_h_tenths = (slide_pt_h * 10.0).round() as i32;
    if entry.win_rect == (win_rect.x, win_rect.y, win_rect.w, win_rect.h)
        && entry.dpi_milli == dpi_scale_to_milli(dpi_scale)
        && (entry.slide_pt_w_tenths - pt_w_tenths).abs() <= 2
        && (entry.slide_pt_h_tenths - pt_h_tenths).abs() <= 2
    {
        Some(entry.slide_rect)
    } else {
        None
    }
}

/// Stores a snapshot into the cache (also used by unit tests to verify cache closure).
pub fn store_ppt_snapshot_in_cache(snapshot: PptSlideSnapshot) {
    if let Ok(mut st) = ppt_cache().lock() {
        let hwnd = snapshot.cache_key.hwnd;
        record_trusted_slide_rect(&mut st, hwnd, &snapshot);
        st.entries.insert(
            hwnd,
            CachedSnapshotEntry {
                snapshot,
                fetched_at: Instant::now(),
            },
        );
        st.fail_at.remove(&hwnd);
    }
}

/// Checks whether physical point `(x, y)` lies inside the cached slide rectangle and returns
/// `(slide_index, slide_rect, display_name)`.
pub fn cached_ppt_slide_at(
    root_hwnd: HWND,
    win_rect: ScreenRect,
    dpi_scale: f64,
    x: i32,
    y: i32,
) -> Option<(i32, ScreenRect, String)> {
    let snap = cached_ppt_slide_snapshot(root_hwnd.0 as isize, win_rect, dpi_scale)?;
    let sr = snap.slide_rect;
    if sr.w < 40 || sr.h < 40 {
        return None;
    }
    if x >= sr.x - 6 && x <= sr.x + sr.w + 6 && y >= sr.y - 6 && y <= sr.y + sr.h + 6 {
        Some((snap.slide_index, sr, snap.display_name))
    } else {
        None
    }
}

/// Returns `true` when `(x, y)` is known from the valid cache to lie outside the slide canvas
/// (e.g. Left Thumbnail Strip, Bottom Notes Pane, or Top Ribbon).
pub fn is_point_outside_cached_ppt_slide(
    root_hwnd: HWND,
    win_rect: ScreenRect,
    dpi_scale: f64,
    x: i32,
    y: i32,
) -> bool {
    let Some(snap) = cached_ppt_slide_snapshot(root_hwnd.0 as isize, win_rect, dpi_scale) else {
        return false;
    };
    if snap.slide_rect_estimated {
        return false;
    }
    let sr = snap.slide_rect;
    if sr.w < 40 || sr.h < 40 {
        return false;
    }
    x < sr.x - 8 || x > sr.x + sr.w + 8 || y < sr.y - 8 || y > sr.y + sr.h + 8
}

// ---------------------------------------------------------------------------
// Single-pass Rust-side Per-Monitor DPI scaling & Geometry projection
// ---------------------------------------------------------------------------

fn logical_rect_to_physical_win32(hwnd: HWND, rect: ScreenRect) -> Option<ScreenRect> {
    if hwnd.0.is_null() {
        return None;
    }
    let mut tl = POINT {
        x: rect.x,
        y: rect.y,
    };
    let mut br = POINT {
        x: rect.x + rect.w,
        y: rect.y + rect.h,
    };
    let ok1 = unsafe { LogicalToPhysicalPointForPerMonitorDPI(Some(hwnd), &mut tl).as_bool() };
    let ok2 = unsafe { LogicalToPhysicalPointForPerMonitorDPI(Some(hwnd), &mut br).as_bool() };
    if ok1 && ok2 && br.x > tl.x && br.y > tl.y {
        Some(ScreenRect {
            x: tl.x,
            y: tl.y,
            w: br.x - tl.x,
            h: br.y - tl.y,
        })
    } else {
        None
    }
}

fn linear_scale_rect(rect: ScreenRect, scale: f64) -> ScreenRect {
    let s = sanitize_dpi_scale(scale);
    ScreenRect {
        x: ((rect.x as f64) * s).round() as i32,
        y: ((rect.y as f64) * s).round() as i32,
        w: (((rect.w as f64) * s).round() as i32).max(1),
        h: (((rect.h as f64) * s).round() as i32).max(1),
    }
}

fn letterbox_slide_in_rect(bounds: ScreenRect, slide_pt_w: f64, slide_pt_h: f64) -> Option<ScreenRect> {
    if bounds.w < 40 || bounds.h < 40 {
        return None;
    }
    let sw = if slide_pt_w > 10.0 { slide_pt_w } else { 960.0 };
    let sh = if slide_pt_h > 10.0 { slide_pt_h } else { 540.0 };
    let scale = ((bounds.w as f64) / sw).min((bounds.h as f64) / sh);
    let w = (sw * scale).round() as i32;
    let h = (sh * scale).round() as i32;
    if w < 40 || h < 30 {
        return None;
    }
    let x = bounds.x + (bounds.w - w) / 2;
    let y = bounds.y + (bounds.h - h) / 2;
    Some(ScreenRect { x, y, w, h })
}

/// Resolves the raw COM slide rect (returned unscaled by PowerShell) to physical virtual-screen
/// pixels in a SINGLE pass on the Rust side, supporting:
/// - Office 365 Per-Monitor DPI-aware COM (already physical pixels)
/// - WPS / legacy 96-DPI-virtualized COM (converted once via Per-Monitor logical->physical)
/// - WPS hybrid quirk (physical origin with unscaled size)
/// - Full-screen SlideShow letterboxing when `raw_slide_rect` is absent
#[allow(clippy::too_many_arguments)]
pub fn resolve_slide_rect_single_pass(
    raw_slide_rect: Option<ScreenRect>,
    hwnd_mapped_slide: Option<ScreenRect>,
    monitor: Option<&MonitorSpace>,
    win_rect: ScreenRect,
    canvas_rc: Option<ScreenRect>,
    dpi_scale: f64,
    zoom_pct: i32,
    slide_pt_w: f64,
    slide_pt_h: f64,
    is_slide_show: bool,
) -> Option<ScreenRect> {
    let sw = if slide_pt_w > 10.0 { slide_pt_w } else { 960.0 };
    let sh = if slide_pt_h > 10.0 { slide_pt_h } else { 540.0 };

    let Some(raw) = raw_slide_rect else {
        if is_slide_show {
            return letterbox_slide_in_rect(canvas_rc.unwrap_or(win_rect), sw, sh);
        }
        return None;
    };
    if raw.w < 20 || raw.h < 20 {
        return if is_slide_show {
            letterbox_slide_in_rect(canvas_rc.unwrap_or(win_rect), sw, sh)
        } else {
            None
        };
    }

    let scale = sanitize_dpi_scale(dpi_scale);
    let zoom = (zoom_pct as f64) / 100.0;
    let has_zoom = (0.05..=5.0).contains(&zoom);
    let expected_w = sw * (96.0 / 72.0) * scale * zoom;
    let expected_h = sh * (96.0 / 72.0) * scale * zoom;
    let ref_rc = canvas_rc.unwrap_or(win_rect);

    let mut cands: Vec<ScreenRect> = Vec::with_capacity(6);
    // Candidate 0: COM already returned physical screen pixels (Office 365 Per-Monitor DPI).
    cands.push(raw);
    // Candidate 1: Win32 Per-Monitor LogicalToPhysicalPointForPerMonitorDPI mapping.
    if let Some(hm) = hwnd_mapped_slide {
        if hm.w >= 20 && hm.h >= 20 && !cands.contains(&hm) {
            cands.push(hm);
        }
    }
    // Candidate 2: Monitor-anchored single logical->physical conversion for multi-monitor setups.
    if (scale - 1.0).abs() > 0.02 {
        if let Some(mon) = monitor {
            let (px1, py1) = mon.dip_to_point(raw.x, raw.y);
            let (px2, py2) = mon.dip_to_point(raw.x + raw.w, raw.y + raw.h);
            if px2 > px1 + 19 && py2 > py1 + 19 {
                let mc = ScreenRect {
                    x: px1,
                    y: py1,
                    w: px2 - px1,
                    h: py2 - py1,
                };
                if !cands.contains(&mc) {
                    cands.push(mc);
                }
            }
        }
        // Candidate 3: Single linear DPI scale from 96-DPI logical coordinates.
        let lin = linear_scale_rect(raw, scale);
        if !cands.contains(&lin) {
            cands.push(lin);
        }
        // Candidate 4: Physical origin with 96-DPI unscaled width/height (WPS quirk).
        let hybrid = ScreenRect {
            x: raw.x,
            y: raw.y,
            w: (((raw.w as f64) * scale).round() as i32).max(20),
            h: (((raw.h as f64) * scale).round() as i32).max(20),
        };
        if !cands.contains(&hybrid) {
            cands.push(hybrid);
        }
    }
    // Candidate 5: Analytical zoom size anchored at raw origin as fallback.
    if has_zoom {
        let pw = expected_w.round() as i32;
        let ph = expected_h.round() as i32;
        if pw >= 40 && ph >= 30 {
            let zc = ScreenRect {
                x: raw.x,
                y: raw.y,
                w: pw,
                h: ph,
            };
            if !cands.contains(&zc) {
                cands.push(zc);
            }
        }
    }

    let ref_x2 = ref_rc.x + ref_rc.w;
    let ref_y2 = ref_rc.y + ref_rc.h;
    let ref_area = ((ref_rc.w.max(1) as f64) * (ref_rc.h.max(1) as f64)).max(1.0);
    let target_aspect = sw / sh;
    let mut best: Option<(f64, ScreenRect)> = None;

    for (idx, c) in cands.into_iter().enumerate() {
        if c.w < 40 || c.h < 30 {
            continue;
        }
        let cx2 = c.x + c.w;
        let cy2 = c.y + c.h;
        let ix1 = c.x.max(ref_rc.x);
        let iy1 = c.y.max(ref_rc.y);
        let ix2 = cx2.min(ref_x2);
        let iy2 = cy2.min(ref_y2);
        let inter_area = if ix2 > ix1 && iy2 > iy1 {
            ((ix2 - ix1) as f64) * ((iy2 - iy1) as f64)
        } else {
            0.0
        };
        let c_area = ((c.w as f64) * (c.h as f64)).max(1.0);
        let overlap_ratio = inter_area / c_area;

        let mut score = (idx as f64) * 0.01;
        if overlap_ratio < 0.25 {
            score += 12.0;
        } else {
            score += (1.0 - overlap_ratio) * 2.5;
        }
        if c.y < ref_rc.y - 16 {
            score += 4.0;
        }
        if c.x < ref_rc.x - 16 {
            score += 2.0;
        }
        let aspect = (c.w as f64) / (c.h as f64);
        score += ((aspect - target_aspect).abs() / target_aspect.max(0.1)) * 2.0;
        if has_zoom {
            let w_err = ((c.w as f64) - expected_w).abs() / expected_w.max(1.0);
            let h_err = ((c.h as f64) - expected_h).abs() / expected_h.max(1.0);
            score += (w_err + h_err) * 6.0;
        } else {
            let fill = c_area / ref_area;
            if fill < 0.15 {
                score += (0.15 - fill) * 6.0;
            } else if fill > 1.35 {
                score += (fill - 1.35) * 4.0;
            }
        }
        if best.is_none_or(|(bs, _)| score < bs) {
            best = Some((score, c));
        }
    }

    best.map(|(_, rect)| rect).or(Some(raw))
}

#[derive(Debug, Clone, Copy)]
struct SlideRectGuardContext<'a> {
    host_app: PptHostApp,
    raw_slide_rect: Option<ScreenRect>,
    hwnd_mapped_slide: Option<ScreenRect>,
    monitor: Option<&'a MonitorSpace>,
    win_rect: ScreenRect,
    canvas_rc: Option<ScreenRect>,
    dpi_scale: f64,
    zoom_pct: i32,
    slide_pt_w: f64,
    slide_pt_h: f64,
    is_slide_show: bool,
    win_view_type: i32,
    active_pane_type: i32,
    measured_pane_type: i32,
    split_horizontal: f64,
    split_vertical: f64,
    prev_trusted_slide_rect: Option<ScreenRect>,
}

fn trim_canvas_to_slide_pane(
    base_rc: ScreenRect,
    split_horizontal: f64,
    split_vertical: f64,
) -> (ScreenRect, bool) {
    let mut pane = base_rc;
    let mut has_left_split = false;
    if (3.0..=55.0).contains(&split_horizontal) {
        let left_w = ((base_rc.w as f64) * split_horizontal / 100.0).round() as i32;
        if left_w > 24 && base_rc.w - left_w >= 80 {
            pane.x += left_w;
            pane.w -= left_w;
            has_left_split = true;
        }
    }
    if (35.0..=99.5).contains(&split_vertical) {
        let top_h = ((base_rc.h as f64) * split_vertical / 100.0).round() as i32;
        if top_h >= 80 && top_h < base_rc.h {
            pane.h = top_h;
        }
    }
    (pane, has_left_split)
}

fn resolve_slide_rect_with_pane_guard(ctx: &SlideRectGuardContext<'_>) -> Option<(ScreenRect, bool)> {
    let base_rc = ctx.canvas_rc.unwrap_or(ctx.win_rect);
    let (slide_pane_rc, has_explicit_left_split) = if ctx.is_slide_show {
        (base_rc, false)
    } else {
        trim_canvas_to_slide_pane(base_rc, ctx.split_horizontal, ctx.split_vertical)
    };

    let candidate = resolve_slide_rect_single_pass(
        ctx.raw_slide_rect,
        ctx.hwnd_mapped_slide,
        ctx.monitor,
        ctx.win_rect,
        Some(slide_pane_rc),
        ctx.dpi_scale,
        ctx.zoom_pct,
        ctx.slide_pt_w,
        ctx.slide_pt_h,
        ctx.is_slide_show,
    )?;

    if ctx.is_slide_show {
        return Some((candidate, false));
    }

    let sw = if ctx.slide_pt_w > 10.0 {
        ctx.slide_pt_w
    } else {
        960.0
    };
    let sh = if ctx.slide_pt_h > 10.0 {
        ctx.slide_pt_h
    } else {
        540.0
    };
    let scale = sanitize_dpi_scale(ctx.dpi_scale);
    let zoom = (ctx.zoom_pct as f64) / 100.0;
    let has_zoom = (0.05..=5.0).contains(&zoom);
    let expected_w = sw * (96.0 / 72.0) * scale * zoom;
    let expected_h = sh * (96.0 / 72.0) * scale * zoom;

    let non_slide_pane_tainted = (ctx.measured_pane_type != 0 && ctx.measured_pane_type != 1)
        || (ctx.measured_pane_type == 0 && ctx.active_pane_type != 0 && ctx.active_pane_type != 1);

    let cond_a_explicit_split = has_explicit_left_split
        && candidate.x < slide_pane_rc.x - 24
        && candidate.w <= slide_pane_rc.w + 24;

    let cond_b_wps_far_left_shrink = ctx.host_app.is_wps()
        && base_rc.x <= ctx.win_rect.x + 24
        && candidate.x <= base_rc.x + 24
        && (candidate.w < ((base_rc.w as f64) * 0.90).round() as i32
            || ((candidate.x + candidate.w / 2)
                < base_rc.x + ((base_rc.w as f64) * 0.42).round() as i32));

    let cond_c_pane_deviation = non_slide_pane_tainted
        && ((has_zoom
            && expected_w > 100.0
            && (((candidate.w as f64) - expected_w).abs() / expected_w > 0.22
                || candidate.x <= base_rc.x + 24))
            || ctx.prev_trusted_slide_rect.is_some_and(|prev| {
                (candidate.x - prev.x).abs() > 80
                    || (candidate.w - prev.w).abs() > (prev.w / 5).max(80)
            }));

    if !(cond_a_explicit_split || cond_b_wps_far_left_shrink || cond_c_pane_deviation) {
        return Some((candidate, false));
    }

    log::warn!(
        "ppt_com rejected dirty slide_rect={:?} (win_view={} active_pane={} measured_pane={} split_h={:.1} raw={:?} zoom={}%)",
        candidate,
        ctx.win_view_type,
        ctx.active_pane_type,
        ctx.measured_pane_type,
        ctx.split_horizontal,
        ctx.raw_slide_rect,
        ctx.zoom_pct
    );

    if let Some(prev) = ctx.prev_trusted_slide_rect {
        if prev.w >= 40 && prev.h >= 30 {
            return Some((prev, true));
        }
    }

    let mut effective_pane = if has_explicit_left_split {
        slide_pane_rc
    } else if ctx.host_app.is_wps() && base_rc.x <= ctx.win_rect.x + 24 && base_rc.w >= 400 {
        let est_left = ((base_rc.w as f64) * 0.175).round() as i32;
        ScreenRect {
            x: base_rc.x + est_left,
            y: base_rc.y,
            w: (base_rc.w - est_left).max(120),
            h: base_rc.h,
        }
    } else {
        slide_pane_rc
    };

    if !non_slide_pane_tainted && has_zoom {
        let pw = expected_w.round() as i32;
        let ph = expected_h.round() as i32;
        if pw >= 40 && ph >= 30 && pw <= effective_pane.w + 48 && ph <= effective_pane.h + 48 {
            let rx = effective_pane.x + ((effective_pane.w - pw) / 2).max(0);
            let ry = effective_pane.y + ((effective_pane.h - ph) / 2).max(0);
            return Some((
                ScreenRect {
                    x: rx,
                    y: ry,
                    w: pw,
                    h: ph,
                },
                true,
            ));
        }
    }

    let inset_x = ((effective_pane.w as f64) * 0.02).round() as i32;
    let inset_y = ((effective_pane.h as f64) * 0.02).round() as i32;
    effective_pane = ScreenRect {
        x: effective_pane.x + inset_x,
        y: effective_pane.y + inset_y,
        w: (effective_pane.w - inset_x * 2).max(40),
        h: (effective_pane.h - inset_y * 2).max(30),
    };
    letterbox_slide_in_rect(effective_pane, sw, sh)
        .map(|r| (r, true))
        .or(Some((candidate, true)))
}

/// Normalizes an angle in degrees to `(-180.0, 180.0]`.
#[inline]
pub fn normalize_angle_deg(angle_deg: f64) -> f32 {
    if !angle_deg.is_finite() {
        return 0.0;
    }
    let mut a = angle_deg % 360.0;
    if a > 180.0 {
        a -= 360.0;
    } else if a <= -180.0 {
        a += 360.0;
    }
    if a.abs() < 1e-4 {
        0.0
    } else {
        a as f32
    }
}

#[inline]
fn rotate_pt_cw(px: f32, py: f32, cx: f32, cy: f32, angle_deg: f32) -> (f32, f32) {
    let rad = angle_deg.to_radians();
    let cos_a = rad.cos();
    let sin_a = rad.sin();
    let dx = px - cx;
    let dy = py - cy;
    (cx + dx * cos_a - dy * sin_a, cy + dx * sin_a + dy * cos_a)
}

/// Computes the physical screen hit-box and `CapturedGeometry` for a PPT shape in one pass:
/// - Thin lines (`pt_width < 1 || pt_height < 1` or `is_line`) -> `CapturedGeometry::Polyline`
///   with a `>= 6dip` hit band in `ScreenRect`.
/// - Rotated shapes (`|angle_deg| > 0.25`) -> `CapturedGeometry::RotatedRect`.
/// - Axis-aligned 2D shapes -> `CapturedGeometry::Rect`.
#[allow(clippy::too_many_arguments)]
pub fn project_ppt_shape_geometry(
    slide_rect: ScreenRect,
    slide_pt_w: f64,
    slide_pt_h: f64,
    pt_left: f64,
    pt_top: f64,
    pt_width: f64,
    pt_height: f64,
    rotation_deg: f64,
    is_line_hint: bool,
    horizontal_flip: bool,
    vertical_flip: bool,
    dpi_scale: f64,
) -> Option<(ScreenRect, CapturedGeometry, bool)> {
    if slide_rect.w < 20 || slide_rect.h < 20 {
        return None;
    }
    if !pt_left.is_finite()
        || !pt_top.is_finite()
        || !pt_width.is_finite()
        || !pt_height.is_finite()
    {
        return None;
    }
    let pw = pt_width.max(0.0);
    let ph = pt_height.max(0.0);
    // Reject only truly degenerate zero-extent points.
    if pw < 1.0 && ph < 1.0 {
        return None;
    }

    let sw = if slide_pt_w > 10.0 { slide_pt_w } else { 960.0 };
    let sh = if slide_pt_h > 10.0 { slide_pt_h } else { 540.0 };
    let sx = (slide_rect.w as f64) / sw;
    let sy = (slide_rect.h as f64) / sh;

    let is_thin_or_line = is_line_hint || pw < 1.0 || ph < 1.0;
    let angle = normalize_angle_deg(rotation_deg);
    let min_band_px = dip_to_px(PPT_MIN_LINE_HIT_BAND_DIP, dpi_scale).max(PPT_MIN_LINE_HIT_BAND_DIP);

    let x1_f = (slide_rect.x as f64 + pt_left * sx) as f32;
    let y1_f = (slide_rect.y as f64 + pt_top * sy) as f32;
    let x2_f = (slide_rect.x as f64 + (pt_left + pw) * sx) as f32;
    let y2_f = (slide_rect.y as f64 + (pt_top + ph) * sy) as f32;
    let cx = (x1_f + x2_f) * 0.5;
    let cy = (y1_f + y2_f) * 0.5;

    if is_thin_or_line {
        let (mut p1, mut p2) = if horizontal_flip ^ vertical_flip {
            ((x1_f, y2_f), (x2_f, y1_f))
        } else {
            ((x1_f, y1_f), (x2_f, y2_f))
        };
        if angle.abs() > 0.25 {
            p1 = rotate_pt_cw(p1.0, p1.1, cx, cy, angle);
            p2 = rotate_pt_cw(p2.0, p2.1, cx, cy, angle);
        }
        let min_x = p1.0.min(p2.0);
        let max_x = p1.0.max(p2.0);
        let min_y = p1.1.min(p2.1);
        let max_y = p1.1.max(p2.1);
        let raw_w = (max_x - min_x).round() as i32;
        let raw_h = (max_y - min_y).round() as i32;
        let (rx, rw) = if raw_w < min_band_px {
            (((min_x + max_x) * 0.5).round() as i32 - min_band_px / 2, min_band_px)
        } else {
            (min_x.floor() as i32, raw_w)
        };
        let (ry, rh) = if raw_h < min_band_px {
            (((min_y + max_y) * 0.5).round() as i32 - min_band_px / 2, min_band_px)
        } else {
            (min_y.floor() as i32, raw_h)
        };
        let rect = ScreenRect {
            x: rx,
            y: ry,
            w: rw.max(min_band_px),
            h: rh.max(min_band_px),
        };
        let geom = CapturedGeometry::Polyline {
            points: vec![p1, p2],
            closed: false,
        };
        return Some((rect, geom, true));
    }

    let phys_w = (pw * sx) as f32;
    let phys_h = (ph * sy) as f32;
    if phys_w < 3.0 && phys_h < 3.0 {
        return None;
    }

    if angle.abs() > 0.25 {
        let hw = phys_w * 0.5;
        let hh = phys_h * 0.5;
        let corners = [
            rotate_pt_cw(cx - hw, cy - hh, cx, cy, angle),
            rotate_pt_cw(cx + hw, cy - hh, cx, cy, angle),
            rotate_pt_cw(cx + hw, cy + hh, cx, cy, angle),
            rotate_pt_cw(cx - hw, cy + hh, cx, cy, angle),
        ];
        let min_x = corners.iter().map(|p| p.0).fold(f32::INFINITY, f32::min);
        let max_x = corners.iter().map(|p| p.0).fold(f32::NEG_INFINITY, f32::max);
        let min_y = corners.iter().map(|p| p.1).fold(f32::INFINITY, f32::min);
        let max_y = corners.iter().map(|p| p.1).fold(f32::NEG_INFINITY, f32::max);
        let aabb = ScreenRect {
            x: min_x.floor() as i32,
            y: min_y.floor() as i32,
            w: ((max_x - min_x).ceil() as i32).max(4),
            h: ((max_y - min_y).ceil() as i32).max(4),
        };
        let geom = CapturedGeometry::RotatedRect {
            cx,
            cy,
            w: phys_w.max(4.0),
            h: phys_h.max(4.0),
            angle_deg: angle,
        };
        Some((aabb, geom, false))
    } else {
        let rx = x1_f.round() as i32;
        let ry = y1_f.round() as i32;
        let rw = ((x2_f.round() as i32) - rx).max(4);
        let rh = ((y2_f.round() as i32) - ry).max(4);
        let rect = ScreenRect {
            x: rx,
            y: ry,
            w: rw,
            h: rh,
        };
        Some((rect, CapturedGeometry::Rect { rect }, false))
    }
}

fn project_table_cell_rect(
    slide_rect: ScreenRect,
    slide_pt_w: f64,
    slide_pt_h: f64,
    pt_left: f64,
    pt_top: f64,
    pt_width: f64,
    pt_height: f64,
) -> Option<ScreenRect> {
    if slide_rect.w < 20 || slide_rect.h < 20 || pt_width <= 0.5 || pt_height <= 0.5 {
        return None;
    }
    let sw = if slide_pt_w > 10.0 { slide_pt_w } else { 960.0 };
    let sh = if slide_pt_h > 10.0 { slide_pt_h } else { 540.0 };
    let sx = (slide_rect.w as f64) / sw;
    let sy = (slide_rect.h as f64) / sh;
    let x1 = (slide_rect.x as f64 + pt_left * sx).round() as i32;
    let y1 = (slide_rect.y as f64 + pt_top * sy).round() as i32;
    let x2 = (slide_rect.x as f64 + (pt_left + pt_width) * sx).round() as i32;
    let y2 = (slide_rect.y as f64 + (pt_top + pt_height) * sy).round() as i32;
    let w = (x2 - x1).max(4);
    let h = (y2 - y1).max(4);
    Some(ScreenRect { x: x1, y: y1, w, h })
}

/// Parses raw JSON returned by the persistent STA PowerShell script and projects all shapes,
/// table cells, SmartArt nodes, charts, and thin lines into physical screen coordinates in one pass.
#[allow(clippy::too_many_arguments)]
pub fn parse_and_project_snapshot_json(
    json_text: &str,
    host_app: PptHostApp,
    hwnd: isize,
    win_rect: ScreenRect,
    canvas_rc: Option<ScreenRect>,
    dpi_scale: f64,
    hwnd_mapped_slide: Option<ScreenRect>,
    monitor: Option<&MonitorSpace>,
) -> Option<PptSlideSnapshot> {
    parse_and_project_snapshot_json_with_prev(
        json_text,
        host_app,
        hwnd,
        win_rect,
        canvas_rc,
        dpi_scale,
        hwnd_mapped_slide,
        monitor,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn parse_and_project_snapshot_json_with_prev(
    json_text: &str,
    host_app: PptHostApp,
    hwnd: isize,
    win_rect: ScreenRect,
    canvas_rc: Option<ScreenRect>,
    dpi_scale: f64,
    hwnd_mapped_slide: Option<ScreenRect>,
    monitor: Option<&MonitorSpace>,
    prev_trusted_slide_rect: Option<ScreenRect>,
) -> Option<PptSlideSnapshot> {
    let raw: RawSnapshotJson = serde_json::from_str(json_text.trim()).ok()?;
    if raw.unchanged {
        return None;
    }

    let slide_pt_w = if raw.slide_pt_w > 10.0 {
        raw.slide_pt_w
    } else {
        960.0
    };
    let slide_pt_h = if raw.slide_pt_h > 10.0 {
        raw.slide_pt_h
    } else {
        540.0
    };
    let slide_area_pt = (slide_pt_w * slide_pt_h).max(1.0);

    let guard_ctx = SlideRectGuardContext {
        host_app,
        raw_slide_rect: raw.raw_slide_rect,
        hwnd_mapped_slide,
        monitor,
        win_rect,
        canvas_rc,
        dpi_scale,
        zoom_pct: raw.zoom_pct,
        slide_pt_w,
        slide_pt_h,
        is_slide_show: raw.is_slide_show,
        win_view_type: raw.win_view_type,
        active_pane_type: raw.active_pane_type,
        measured_pane_type: raw.measured_pane_type,
        split_horizontal: raw.split_horizontal,
        split_vertical: raw.split_vertical,
        prev_trusted_slide_rect,
    };
    let (slide_rect, slide_rect_estimated) = resolve_slide_rect_with_pane_guard(&guard_ctx)?;

    let mut shapes = Vec::with_capacity(raw.shapes.len().min(PPT_MAX_SHAPES_PER_SLIDE));
    for rs in raw.shapes.into_iter().take(PPT_MAX_SHAPES_PER_SLIDE) {
        let Some((rect, geometry, is_line)) = project_ppt_shape_geometry(
            slide_rect,
            slide_pt_w,
            slide_pt_h,
            rs.pt_left,
            rs.pt_top,
            rs.pt_width,
            rs.pt_height,
            rs.rotation_deg,
            rs.is_line || rs.shape_type.eq_ignore_ascii_case("line"),
            rs.horizontal_flip,
            rs.vertical_flip,
            dpi_scale,
        ) else {
            continue;
        };

        let table_cells: Vec<PptTableCell> = rs
            .table_cells
            .into_iter()
            .filter_map(|rc| {
                if rc.row == 0 || rc.col == 0 {
                    return None;
                }
                let cell_rect = project_table_cell_rect(
                    slide_rect,
                    slide_pt_w,
                    slide_pt_h,
                    rc.pt_left,
                    rc.pt_top,
                    rc.pt_width,
                    rc.pt_height,
                )?;
                Some(PptTableCell {
                    row: rc.row,
                    col: rc.col,
                    text: rc.text.trim().to_string(),
                    rect: cell_rect,
                })
            })
            .collect();

        let smart_art_nodes: Vec<PptSmartArtNode> = rs
            .smart_art_nodes
            .into_iter()
            .filter(|n| !n.text.trim().is_empty())
            .map(|n| PptSmartArtNode {
                level: n.level.max(1),
                text: n.text.trim().to_string(),
            })
            .collect();

        let chart_info = rs.chart_info.and_then(|ci| {
            let series: Vec<PptChartSeries> = ci
                .series
                .into_iter()
                .filter(|s| !s.name.trim().is_empty() || !s.formula.trim().is_empty())
                .map(|s| PptChartSeries {
                    name: s.name.trim().to_string(),
                    formula: s.formula.trim().to_string(),
                })
                .collect();
            if ci.title.trim().is_empty() && ci.chart_type.trim().is_empty() && series.is_empty() {
                None
            } else {
                Some(PptChartInfo {
                    title: ci.title.trim().to_string(),
                    chart_type: ci.chart_type.trim().to_string(),
                    series,
                })
            }
        });

        // Synthesize readable text fallback for SmartArt / Chart / Table when shape text is empty.
        let mut text = rs.text.trim().to_string();
        if text.is_empty() && !smart_art_nodes.is_empty() {
            text = smart_art_nodes
                .iter()
                .take(12)
                .map(|n| n.text.as_str())
                .collect::<Vec<_>>()
                .join(" -> ");
        }
        if text.is_empty() {
            if let Some(ref ci) = chart_info {
                let mut parts = Vec::new();
                if !ci.title.is_empty() {
                    parts.push(ci.title.clone());
                }
                if !ci.series.is_empty() {
                    let s_names: Vec<&str> = ci
                        .series
                        .iter()
                        .filter(|s| !s.name.is_empty())
                        .take(5)
                        .map(|s| s.name.as_str())
                        .collect();
                    if !s_names.is_empty() {
                        parts.push(format!("系列: {}", s_names.join(", ")));
                    }
                }
                text = parts.join(" · ");
            }
        }
        if text.is_empty() && !table_cells.is_empty() {
            let preview_cells: Vec<&str> = table_cells
                .iter()
                .filter(|c| !c.text.is_empty())
                .take(6)
                .map(|c| c.text.as_str())
                .collect();
            if !preview_cells.is_empty() {
                text = preview_cells.join(" | ");
            }
        }

        let ratio = if is_line {
            0.0
        } else {
            ((rs.pt_width.max(0.0) * rs.pt_height.max(0.0)) / slide_area_pt).clamp(0.0, 2.0)
        };
        let norm_angle = normalize_angle_deg(rs.rotation_deg);
        let geometry_desc = format!(
            "left={:.1}pt top={:.1}pt size={:.1}x{:.1}pt rot={:.1}deg",
            rs.pt_left, rs.pt_top, rs.pt_width, rs.pt_height, norm_angle
        );

        let layer = if rs.layer.trim().is_empty() {
            "slide".to_string()
        } else {
            rs.layer.trim().to_string()
        };

        shapes.push(PptShapeNode {
            shape_id: rs.shape_id,
            shape_name: rs.shape_name,
            shape_type: if rs.shape_type.is_empty() {
                if is_line {
                    "Line".to_string()
                } else {
                    "Shape".to_string()
                }
            } else {
                rs.shape_type
            },
            text,
            z_order: rs.z_order,
            layer,
            parent_group_id: rs.parent_group_id,
            parent_group_name: rs.parent_group_name,
            group_path: rs.group_path,
            group_depth: rs.group_depth,
            rotation_deg: norm_angle,
            is_line,
            slide_area_ratio: (ratio * 10_000.0).round() / 10_000.0,
            rect,
            geometry,
            geometry_desc,
            style: rs.style,
            table_cells,
            smart_art_nodes,
            chart_info,
        });
    }

    let cache_key = PptCacheKey {
        hwnd,
        win_rect: (win_rect.x, win_rect.y, win_rect.w, win_rect.h),
        dpi_milli: dpi_scale_to_milli(dpi_scale),
        slide_index: raw.slide_index,
        zoom_pct: raw.zoom_pct,
        scroll_x: raw.scroll_x,
        scroll_y: raw.scroll_y,
    };

    let prog_id = if raw.prog_id.trim().is_empty() {
        host_app.primary_prog_id().to_string()
    } else {
        raw.prog_id
    };
    let display_name = format_ppt_display_name(host_app, raw.slide_index);

    Some(PptSlideSnapshot {
        cache_key,
        host_app,
        prog_id,
        full_name: raw.full_name,
        pres_name: raw.pres_name,
        slide_index: raw.slide_index,
        slide_count: raw.slide_count,
        slide_pt_w,
        slide_pt_h,
        slide_rect,
        slide_rect_estimated,
        notes_text: raw.notes_text.trim().to_string(),
        thumbnail_slides: raw.thumbnail_slides,
        active_pane_type: raw.active_pane_type,
        is_slide_show: raw.is_slide_show,
        display_name,
        shapes,
    })
}

// ---------------------------------------------------------------------------
// Hit-testing & Drag filtering (pure, geometry-accurate, backdrop-safe)
// ---------------------------------------------------------------------------

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let prefix: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{prefix}…")
    } else {
        prefix
    }
}

fn point_to_segment_dist(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let vx = bx - ax;
    let vy = by - ay;
    let len_sq = vx * vx + vy * vy;
    if len_sq <= 1e-4 {
        return (px - ax).hypot(py - ay);
    }
    let t = (((px - ax) * vx + (py - ay) * vy) / len_sq).clamp(0.0, 1.0);
    let proj_x = ax + t * vx;
    let proj_y = ay + t * vy;
    (px - proj_x).hypot(py - proj_y)
}

fn point_hits_shape(shape: &PptShapeNode, x: i32, y: i32, dpi_scale: f64) -> bool {
    let r = shape.rect;
    if r.w < 4 || r.h < 4 {
        return false;
    }
    let tol_px = 3;
    if x < r.x - tol_px || x > r.x + r.w + tol_px || y < r.y - tol_px || y > r.y + r.h + tol_px {
        return false;
    }
    match &shape.geometry {
        CapturedGeometry::Polyline { points, .. } if points.len() >= 2 => {
            let half_band =
                (dip_to_px(PPT_MIN_LINE_HIT_BAND_DIP, dpi_scale).max(PPT_MIN_LINE_HIT_BAND_DIP)
                    as f32)
                    * 0.5;
            let threshold = half_band.max(4.0);
            let px = x as f32;
            let py = y as f32;
            points.windows(2).any(|w| {
                point_to_segment_dist(px, py, w[0].0, w[0].1, w[1].0, w[1].1) <= threshold
            })
        }
        CapturedGeometry::RotatedRect {
            cx,
            cy,
            w,
            h,
            angle_deg,
        } => {
            // Transform physical cursor point into the rotated shape's local coordinate frame.
            let (lx, ly) = rotate_pt_cw(x as f32, y as f32, *cx, *cy, -angle_deg);
            (lx - *cx).abs() <= (*w * 0.5 + tol_px as f32)
                && (ly - *cy).abs() <= (*h * 0.5 + tol_px as f32)
        }
        _ => true,
    }
}

fn find_hit_table_cell(shape: &PptShapeNode, x: i32, y: i32) -> Option<PptTableCell> {
    shape
        .table_cells
        .iter()
        .find(|c| {
            x >= c.rect.x - 1
                && x <= c.rect.x + c.rect.w + 1
                && y >= c.rect.y - 1
                && y <= c.rect.y + c.rect.h + 1
        })
        .cloned()
}

/// Pure single-point hit-test over a projected `PptSlideSnapshot`.
/// Respects reverse Z-order priority, foreground-over-backdrop, rotated-rect & polyline
/// distance precision, and table single-cell drill-down.
pub fn hit_test_snapshot_at(
    snapshot: &PptSlideSnapshot,
    x: i32,
    y: i32,
    dpi_scale: f64,
) -> PptHoverLookup {
    let sr = snapshot.slide_rect;
    let valid_slide = sr.w >= 40 && sr.h >= 40;
    if valid_slide {
        let in_slide =
            x >= sr.x - 6 && x <= sr.x + sr.w + 6 && y >= sr.y - 6 && y <= sr.y + sr.h + 6;
        if !in_slide {
            return PptHoverLookup::OutsideSlideChrome {
                slide_rect: Some(sr),
                slide_index: snapshot.slide_index,
                notes_text: snapshot.notes_text.clone(),
                thumbnail_slides: snapshot.thumbnail_slides.clone(),
            };
        }
    }

    let mut best: Option<(&PptShapeNode, bool, i32, i64)> = None;
    for shape in &snapshot.shapes {
        if !point_hits_shape(shape, x, y, dpi_scale) {
            continue;
        }
        let is_backdrop =
            is_ppt_full_slide_backdrop(&shape.shape_type, &shape.text, shape.slide_area_ratio);
        let area = (shape.rect.w as i64) * (shape.rect.h as i64);
        let replace = match best {
            None => true,
            Some((_, best_is_bg, best_z, best_area)) => {
                (best_is_bg && !is_backdrop)
                    || (best_is_bg == is_backdrop
                        && (shape.z_order > best_z
                            || (shape.z_order == best_z && area < best_area)))
            }
        };
        if replace {
            best = Some((shape, is_backdrop, shape.z_order, area));
        }
    }

    if let Some((hit, is_backdrop, _, _)) = best {
        // Drill into specific Table cell when hovering inside a Table shape!
        let cell_hit = if !is_backdrop && !hit.table_cells.is_empty() {
            find_hit_table_cell(hit, x, y)
        } else {
            None
        };

        let (rect, geom, detail_raw, cell_suffix) = if let Some(ref cell) = cell_hit {
            let cell_preview = if !cell.text.is_empty() {
                format!("R{}C{} {}", cell.row, cell.col, cell.text)
            } else {
                format!("表格 R{}C{}", cell.row, cell.col)
            };
            (
                cell.rect,
                CapturedGeometry::Rect { rect: cell.rect },
                cell_preview,
                format!(":r{}c{}", cell.row, cell.col),
            )
        } else {
            let first_line = hit
                .text
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or("");
            let raw_display = if !first_line.is_empty() {
                first_line
            } else if !hit.shape_name.trim().is_empty() {
                hit.shape_name.trim()
            } else if !hit.shape_type.trim().is_empty() {
                hit.shape_type.trim()
            } else {
                "元素"
            };
            (hit.rect, hit.geometry.clone(), raw_display.to_string(), String::new())
        };

        let short = truncate_chars(&detail_raw, 24);
        let layer_tag = if is_backdrop {
            "背景 · "
        } else {
            match hit.layer.as_str() {
                "master" => "母版 · ",
                "layout" => "版式 · ",
                _ => "",
            }
        };
        let label = if snapshot.slide_index > 0 {
            format!("{} · {layer_tag}{short}", snapshot.display_name)
        } else {
            format!("{layer_tag}{short}")
        };
        let layer_key = if hit.layer.is_empty() {
            "slide"
        } else {
            hit.layer.as_str()
        };
        let prefix = if is_backdrop { "bg-ppt" } else { "ppt-hover" };
        let target_key = format!(
            "{prefix}:{}:{layer_key}:{}{cell_suffix}:{}:{}:{}:{}",
            snapshot.slide_index, hit.shape_id, rect.x, rect.y, rect.w, rect.h
        );

        return PptHoverLookup::Hit(PptHoverHit {
            slide_index: snapshot.slide_index,
            shape_id: hit.shape_id,
            rect,
            geometry: geom,
            label,
            display_name: snapshot.display_name.clone(),
            target_key,
            is_background: is_backdrop,
            table_cell: cell_hit,
        });
    }

    if valid_slide {
        PptHoverLookup::InsideSlideEmpty {
            slide_index: snapshot.slide_index,
            slide_rect: sr,
            display_name: snapshot.display_name.clone(),
        }
    } else {
        PptHoverLookup::OutsideSlideChrome {
            slide_rect: None,
            slide_index: snapshot.slide_index,
            notes_text: snapshot.notes_text.clone(),
            thumbnail_slides: snapshot.thumbnail_slides.clone(),
        }
    }
}

/// Pure drag shape filter for Box and Lasso selections:
/// - Explicitly excludes full-slide textless backdrop plates (`is_ppt_full_slide_backdrop`) so
///   dragging across foreground elements NEVER swallows the full-slide background plate.
/// - Deduplicates by `(shape_id, shape_name, rect)` and sorts in natural reading order.
pub fn filter_ppt_shapes_for_drag(
    shapes: &[PptShapeNode],
    bbox: ScreenRect,
    points: &[(i32, i32)],
    is_lasso: bool,
) -> Vec<PptShapeNode> {
    let mut matched: Vec<PptShapeNode> = Vec::new();
    let mut seen: HashSet<(i32, String, i32, i32)> = HashSet::new();

    for item in shapes {
        if is_ppt_full_slide_backdrop(&item.shape_type, &item.text, item.slide_area_ratio) {
            continue;
        }
        let rc = item.rect;
        if rc.w < 4 || rc.h < 4 {
            continue;
        }
        let hit = if is_lasso && points.len() >= 3 {
            polyline_touches_or_encloses_rect(points, rc)
        } else {
            rects_intersect(bbox, rc)
        };
        if !hit {
            continue;
        }
        if !seen.insert((item.shape_id, item.shape_name.clone(), rc.x, rc.y)) {
            continue;
        }
        matched.push(item.clone());
    }

    if matched.is_empty() {
        return matched;
    }

    matched.sort_by(|a, b| {
        (a.rect.y / 20, a.rect.x, b.z_order, a.shape_id).cmp(&(
            b.rect.y / 20,
            b.rect.x,
            a.z_order,
            b.shape_id,
        ))
    });
    matched.truncate(PPT_MAX_DRAG_RESULTS);
    matched
}

fn filter_table_cells_for_drag(
    shapes: &[PptShapeNode],
    bbox: ScreenRect,
    points: &[(i32, i32)],
    is_lasso: bool,
) -> Vec<(i32, String, PptTableCell)> {
    let mut out = Vec::new();
    for sh in shapes {
        if sh.table_cells.is_empty() {
            continue;
        }
        for cell in &sh.table_cells {
            let hit = if is_lasso && points.len() >= 3 {
                polyline_touches_or_encloses_rect(points, cell.rect)
            } else {
                rects_intersect(bbox, cell.rect)
            };
            if hit {
                out.push((sh.shape_id, sh.shape_name.clone(), cell.clone()));
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Persistent STA PowerShell 5.1 COM Script Builder (STRICTLY ZERO `.Select()`,
// ZERO `$dpiScale`, ZERO `exit`, full RPC_E_CALL_REJECTED retry & fallbacks)
// ---------------------------------------------------------------------------

/// Builds the read-only PowerShell 5.1 STA COM snapshot script for PowerPoint / WPS Presentation.
///
/// Guarantees:
/// - Strictly bound to the ProgID(s) for `exe_name` (returns `None` for non-PPT processes).
/// - Uses `$global:ATP_COM_CACHE` and `$global:ATP_CACHE_KEY` in the persistent STA host.
/// - Runs inside `& { ... }` using `return` (NEVER `exit`) so the STA host stays resident.
/// - Retries `RPC_E_CALL_REJECTED (0x80010001)` & `RPC_E_SERVERCALL_RETRYLATER (0x8001010A)`
///   up to 3 times x 150ms.
/// - Resolves active slide with `ActiveWindow.View.Slide` -> `Selection.SlideRange(1)` ->
///   `SlideShowWindows(1).View.Slide` fallbacks.
/// - Enumerates shapes in reverse Z-order (topmost first) up to 160 shapes, recursively expands
///   all `GroupItems` (no `ratio >= 0.85` gate), decomposes `Table` cells, reads `SmartArt.AllNodes`,
///   `Chart` title/series, thin lines (`Width < 1 || Height < 1`), and `slide.NotesPage`.
/// - Strictly ZERO `.Select(` calls and ZERO `$dpiScale` scaling!
pub fn build_ppt_snapshot_com_script(
    exe_name: &str,
    target_hwnd: isize,
    expected_view_token: Option<&str>,
) -> Option<String> {
    let host_app = resolve_ppt_host_app(exe_name)?;
    let prog_ids = host_app.prog_id_candidates();
    let prog_array_ps = prog_ids
        .iter()
        .map(|p| format!("'{p}'"))
        .collect::<Vec<_>>()
        .join(", ");
    let expected_tok = expected_view_token
        .unwrap_or("")
        .replace('\'', "");

    Some(format!(
        r#"& {{
$targetHwnd = [int64]{target_hwnd}
$expectedViewTok = '{expected_tok}'
$strictProgIds = @({prog_array_ps})
$maxShapes = {PPT_MAX_SHAPES_PER_SLIDE}

function Invoke-PptRetry([scriptblock]$Action) {{
  for ($attempt = 0; $attempt -le 3; $attempt++) {{
    try {{
      return (& $Action)
    }} catch {{
      $isBusy = $false
      $ex = $_.Exception
      while ($null -ne $ex) {{
        $hr = 0
        try {{ $hr = [int]$ex.HResult }} catch {{}}
        $msg = ''
        try {{ $msg = [string]$ex.Message }} catch {{}}
        if (($hr -eq -2147418111) -or ($hr -eq -2147417846) -or ($msg -match '0x80010001|0x8001010A|RPC_E_CALL_REJECTED|CALL_REJECTED')) {{
          $isBusy = $true
          break
        }}
        $ex = $ex.InnerException
      }}
      if ($isBusy -and $attempt -lt 3) {{
        [System.Threading.Thread]::Sleep(150)
        continue
      }}
      throw
    }}
  }}
}}

if ($null -eq $global:ATP_COM_CACHE) {{ $global:ATP_COM_CACHE = @{{}} }}
$cacheSlot = if (-not [string]::IsNullOrWhiteSpace([string]$global:ATP_CACHE_KEY)) {{ [string]$global:ATP_CACHE_KEY }} else {{ 'ppt:' + $strictProgIds[0] }}

$app = $null
$usedProgId = ''
if ($global:ATP_COM_CACHE.ContainsKey($cacheSlot)) {{
  $cachedEntry = $global:ATP_COM_CACHE[$cacheSlot]
  if ($null -ne $cachedEntry -and $null -ne $cachedEntry.app) {{
    try {{
      [void](Invoke-PptRetry {{ $cachedEntry.app.Presentations.Count }})
      $app = $cachedEntry.app
      $usedProgId = [string]$cachedEntry.progId
    }} catch {{
      $global:ATP_COM_CACHE.Remove($cacheSlot)
    }}
  }}
}}

if ($null -eq $app) {{
  foreach ($prog in $strictProgIds) {{
    try {{
      $cand = Invoke-PptRetry {{ [Runtime.InteropServices.Marshal]::GetActiveObject($prog) }}
      if ($null -ne $cand) {{
        $app = $cand
        $usedProgId = $prog
        $global:ATP_COM_CACHE[$cacheSlot] = @{{ app = $app; progId = $usedProgId }}
        break
      }}
    }} catch {{}}
  }}
}}
if ($null -eq $app) {{ return }}

$win = $null
if ($targetHwnd -ne 0) {{
  try {{
    $wins = Invoke-PptRetry {{ $app.Windows }}
    $wCnt = 0; try {{ $wCnt = [int]$wins.Count }} catch {{}}
    for ($wi = 1; $wi -le $wCnt; $wi++) {{
      try {{
        $wItem = $wins.Item($wi)
        if ([int64]$wItem.HWND -eq $targetHwnd) {{ $win = $wItem; break }}
      }} catch {{}}
    }}
  }} catch {{}}
}}
if ($null -eq $win) {{
  try {{ $win = Invoke-PptRetry {{ $app.ActiveWindow }} }} catch {{}}
}}

$pres = $null
if ($null -ne $win) {{
  try {{ $pres = Invoke-PptRetry {{ $win.Presentation }} }} catch {{}}
}}
if ($null -eq $pres) {{
  try {{ $pres = Invoke-PptRetry {{ $app.ActivePresentation }} }} catch {{}}
}}
if ($null -eq $pres) {{ return }}

$slide = $null
$isSlideShow = $false
$activeWin = $win
if ($null -ne $win) {{
  try {{ $slide = Invoke-PptRetry {{ $win.View.Slide }} }} catch {{}}
}}
if ($null -eq $slide -and $null -ne $win) {{
  try {{
    $sr = Invoke-PptRetry {{ $win.Selection.SlideRange }}
    if ($null -ne $sr -and [int]$sr.Count -ge 1) {{ $slide = $sr.Item(1) }}
  }} catch {{}}
}}
if ($null -eq $slide) {{
  try {{
    $ssws = Invoke-PptRetry {{ $app.SlideShowWindows }}
    if ($null -ne $ssws -and [int]$ssws.Count -ge 1) {{
      $ssw = $ssws.Item(1)
      $slide = Invoke-PptRetry {{ $ssw.View.Slide }}
      if ($null -ne $slide) {{
        $activeWin = $ssw
        $isSlideShow = $true
        try {{ if ($null -ne $ssw.Presentation) {{ $pres = $ssw.Presentation }} }} catch {{}}
      }}
    }}
  }} catch {{}}
}}
if ($null -eq $slide) {{
  try {{
    if ([int](Invoke-PptRetry {{ $pres.Slides.Count }}) -eq 1) {{
      $slide = Invoke-PptRetry {{ $pres.Slides.Item(1) }}
    }}
  }} catch {{}}
}}
if ($null -eq $slide) {{ return }}

$slideIdx = 0; try {{ $slideIdx = [int](Invoke-PptRetry {{ $slide.SlideIndex }}) }} catch {{}}
$slideCnt = 0; try {{ $slideCnt = [int](Invoke-PptRetry {{ $pres.Slides.Count }}) }} catch {{}}
$sw = 960.0; $sh = 540.0
try {{
  $sw = [double](Invoke-PptRetry {{ $pres.PageSetup.SlideWidth }})
  $sh = [double](Invoke-PptRetry {{ $pres.PageSetup.SlideHeight }})
}} catch {{}}
if ($sw -lt 10.0) {{ $sw = 960.0 }}
if ($sh -lt 10.0) {{ $sh = 540.0 }}

$winViewType = 0
$activePaneType = 0
$measuredPaneType = 0
$splitH = -1.0
$splitV = -1.0
$origPane = $null
$slidePane = $null
$switchedToSlidePane = $false
$thumbSlides = New-Object System.Collections.Generic.List[int]

if (-not $isSlideShow -and $null -ne $activeWin) {{
  try {{ $winViewType = [int]$activeWin.ViewType }} catch {{}}
  try {{ $origPane = $activeWin.ActivePane; $activePaneType = [int]$origPane.ViewType }} catch {{}}
  try {{ $splitH = [double]$activeWin.SplitHorizontal }} catch {{}}
  try {{ $splitV = [double]$activeWin.SplitVertical }} catch {{}}
  $measuredPaneType = $activePaneType

  $isTextEdit = $false
  try {{ if ([int]$activeWin.Selection.Type -eq 3) {{ $isTextEdit = $true }} }} catch {{}}

  if ($activePaneType -ne 1 -and -not $isTextEdit -and ($winViewType -eq 9 -or $winViewType -eq 0)) {{
    try {{
      $panes = $activeWin.Panes
      if ($null -ne $panes -and [int]$panes.Count -ge 2) {{
        $pCnt = [int]$panes.Count
        for ($pi = 1; $pi -le $pCnt; $pi++) {{
          try {{
            $pItem = $panes.Item($pi)
            if ([int]$pItem.ViewType -eq 1) {{ $slidePane = $pItem; break }}
          }} catch {{}}
        }}
      }}
    }} catch {{}}
  }}

  if ($null -ne $slidePane -and $null -ne $win) {{
    try {{
      $tsr = $win.Selection.SlideRange
      if ($null -ne $tsr) {{
        $tCnt = [Math]::Min([int]$tsr.Count, 20)
        for ($ti = 1; $ti -le $tCnt; $ti++) {{
          try {{ $thumbSlides.Add([int]$tsr.Item($ti).SlideIndex) }} catch {{}}
        }}
      }}
    }} catch {{}}
  }}
}}

$zoomPct = if ($isSlideShow) {{ 100 }} else {{ 0 }}
$rawSlideRc = $null
$scrollX = 0
$scrollY = 0
if (-not $isSlideShow -and $null -ne $activeWin) {{
  try {{
    if ($null -ne $slidePane) {{
      try {{
        Invoke-PptRetry {{ $slidePane.Activate() }}
        $switchedToSlidePane = $true
        try {{ $measuredPaneType = [int]$activeWin.ActivePane.ViewType }} catch {{}}
      }} catch {{}}
    }}
    try {{
      $zv = [double](Invoke-PptRetry {{ $activeWin.View.Zoom }})
      if ($zv -ge 10 -and $zv -le 500) {{ $zoomPct = [int][Math]::Round($zv) }}
    }} catch {{}}
    try {{
      $rx1 = [int][Math]::Round([double](Invoke-PptRetry {{ $activeWin.PointsToScreenPixelsX(0.0) }}))
      $ry1 = [int][Math]::Round([double](Invoke-PptRetry {{ $activeWin.PointsToScreenPixelsY(0.0) }}))
      $rx2 = [int][Math]::Round([double](Invoke-PptRetry {{ $activeWin.PointsToScreenPixelsX($sw) }}))
      $ry2 = [int][Math]::Round([double](Invoke-PptRetry {{ $activeWin.PointsToScreenPixelsY($sh) }}))
      $scrollX = $rx1
      $scrollY = $ry1
      if (($rx2 - $rx1) -ge 20 -and ($ry2 - $ry1) -ge 20) {{
        $rawSlideRc = @{{ x = $rx1; y = $ry1; w = ($rx2 - $rx1); h = ($ry2 - $ry1) }}
      }}
    }} catch {{}}
  }} finally {{
    if ($switchedToSlidePane -and $null -ne $origPane) {{
      try {{ $origPane.Activate() }} catch {{}}
    }}
  }}
}}
if (-not $isSlideShow -and $null -eq $rawSlideRc) {{ return }}

$currentViewTok = "$slideIdx`:$zoomPct`:$scrollX`:$scrollY"
if ($expectedViewTok -ne '' -and $currentViewTok -eq $expectedViewTok) {{
  ConvertTo-Json -InputObject @{{ unchanged = $true }} -Compress -Depth 2
  return
}}

$activeEditShapeId = -1
$activeEditText = ''
if (-not $isSlideShow -and $null -ne $win) {{
  try {{
    if ([int]$win.Selection.Type -eq 3) {{
      try {{ $activeEditShapeId = [int]$win.Selection.ShapeRange.Item(1).Id }} catch {{}}
      try {{ $activeEditText = [string]$win.Selection.TextRange2.Text }} catch {{}}
      if ([string]::IsNullOrWhiteSpace($activeEditText)) {{
        try {{ $activeEditText = [string]$win.Selection.TextRange.Text }} catch {{}}
      }}
    }}
  }} catch {{}}
}}

if (-not $isSlideShow -and $null -ne $win -and $thumbSlides.Count -eq 0) {{
  try {{
    $tsr = $win.Selection.SlideRange
    if ($null -ne $tsr) {{
      $tCnt = [Math]::Min([int]$tsr.Count, 20)
      for ($ti = 1; $ti -le $tCnt; $ti++) {{
        try {{ $thumbSlides.Add([int]$tsr.Item($ti).SlideIndex) }} catch {{}}
      }}
    }}
  }} catch {{}}
}}
if ($thumbSlides.Count -eq 0 -and $slideIdx -gt 0) {{ $thumbSlides.Add($slideIdx) }}

$notesText = ''
try {{
  $np = $slide.NotesPage
  if ($null -ne $np -and $null -ne $np.Shapes) {{
    $nParts = New-Object System.Collections.Generic.List[string]
    $npCnt = [int]$np.Shapes.Count
    for ($ni = 1; $ni -le $npCnt; $ni++) {{
      try {{
        $nsh = $np.Shapes.Item($ni)
        $isBody = $false
        $ntc = 0; try {{ $ntc = [int]$nsh.Type }} catch {{}}
        if ($ntc -eq 14) {{
          try {{ if ([int]$nsh.PlaceholderFormat.Type -eq 2) {{ $isBody = $true }} }} catch {{}}
        }} else {{
          $isBody = $true
        }}
        if (-not $isBody) {{ continue }}
        $nt = ''
        try {{ if ($nsh.HasTextFrame -and $nsh.TextFrame.HasText) {{ $nt = [string]$nsh.TextFrame.TextRange.Text }} }} catch {{}}
        if ([string]::IsNullOrWhiteSpace($nt)) {{
          try {{ if ($nsh.HasTextFrame2 -and $nsh.TextFrame2.HasText) {{ $nt = [string]$nsh.TextFrame2.TextRange.Text }} }} catch {{}}
        }}
        $nt = ($nt -replace "`r", "`n").Trim()
        if (-not [string]::IsNullOrWhiteSpace($nt)) {{ $nParts.Add($nt) }}
      }} catch {{}}
    }}
    if ($nParts.Count -gt 0) {{
      $notesText = [string]::Join("`n", $nParts.ToArray())
      if ($notesText.Length -gt 1200) {{ $notesText = $notesText.Substring(0, 1200) }}
    }}
  }}
}} catch {{}}

$shapeTypeMap = @{{
  1='AutoShape'; 2='Callout'; 3='Chart'; 4='Comment'; 5='Freeform'; 6='Group';
  7='EmbeddedOLE'; 8='FormControl'; 9='Line'; 10='LinkedOLE'; 11='LinkedPicture';
  12='OLEControl'; 13='Picture'; 14='Placeholder'; 15='TextEffect'; 16='Media';
  17='TextBox'; 19='Table'; 24='SmartArt'; 28='Graphic'
}}

$chartTypeMap = @{{
  51='ColumnClustered'; 52='ColumnStacked'; 53='ColumnStacked100';
  4='Line'; 65='LineMarkers'; 5='Pie'; 57='BarClustered'; 58='BarStacked';
  1='Area'; -4169='XYScatter'; 72='XYScatterSmooth'; 74='XYScatterLines';
  -4120='Doughnut'; -4151='Radar'; 15='Bubble'
}}

function Read-ShapeText($sh) {{
  $txt = ''
  try {{ if ($sh.HasTextFrame -and $sh.TextFrame.HasText) {{ $txt = [string]$sh.TextFrame.TextRange.Text }} }} catch {{}}
  if ([string]::IsNullOrWhiteSpace($txt)) {{
    try {{ if ($sh.HasTextFrame2 -and $sh.TextFrame2.HasText) {{ $txt = [string]$sh.TextFrame2.TextRange.Text }} }} catch {{}}
  }}
  return (($txt -replace "`r", "`n").Trim())
}}

$outShapes = New-Object System.Collections.Generic.List[object]
$seenKeys = @{{}}
$zBox = @{{ cur = 100000 }}

function Add-PptLeaf($item, [string]$layerName, [bool]$skipEmptyPlaceholder, [int]$depth, $pgId, [string]$pgName, [string[]]$gPath) {{
  if ($outShapes.Count -ge $maxShapes) {{ return }}
  try {{
    $l = [double]$item.Left
    $t = [double]$item.Top
    $w = [double]$item.Width
    $h = [double]$item.Height
    if ($w -lt 1.0 -and $h -lt 1.0) {{ return }}

    $tc = 0; try {{ $tc = [int]$item.Type }} catch {{}}
    $isConn = $false; try {{ if ([int]$item.Connector -ne 0) {{ $isConn = $true }} }} catch {{}}
    $isLine = ($tc -eq 9) -or $isConn -or ($w -lt 1.0) -or ($h -lt 1.0)
    $tn = if ($shapeTypeMap.ContainsKey($tc)) {{ $shapeTypeMap[$tc] }} elseif ($isLine) {{ 'Line' }} else {{ "Shape($tc)" }}

    $sid = 0; try {{ $sid = [int]$item.Id }} catch {{}}
    $sn = ''; try {{ $sn = [string]$item.Name }} catch {{}}
    $rot = 0.0; try {{ $rot = [double]$item.Rotation }} catch {{}}
    $hFlip = $false; try {{ $hFlip = ([int]$item.HorizontalFlip -ne 0) }} catch {{}}
    $vFlip = $false; try {{ $vFlip = ([int]$item.VerticalFlip -ne 0) }} catch {{}}

    $txt = Read-ShapeText $item
    if ([string]::IsNullOrWhiteSpace($txt) -and $sid -eq $activeEditShapeId -and -not [string]::IsNullOrWhiteSpace($activeEditText)) {{
      $txt = ($activeEditText -replace "`r", "`n").Trim()
    }}

    $tableCells = New-Object System.Collections.Generic.List[object]
    $hasTbl = $false; try {{ $hasTbl = [bool]$item.HasTable }} catch {{}}
    if ($hasTbl -or $tc -eq 19) {{
      try {{
        $tbl = $item.Table
        $rCnt = [Math]::Min([int]$tbl.Rows.Count, 24)
        $cCnt = [Math]::Min([int]$tbl.Columns.Count, 16)
        $colWs = New-Object double[] $cCnt
        $rowHs = New-Object double[] $rCnt
        $sumW = 0.0; $sumH = 0.0
        for ($ci = 0; $ci -lt $cCnt; $ci++) {{
          $cw = 0.0; try {{ $cw = [double]$tbl.Columns.Item($ci + 1).Width }} catch {{}}
          if ($cw -le 0.0) {{ $cw = $w / [Math]::Max(1, $cCnt) }}
          $colWs[$ci] = $cw; $sumW += $cw
        }}
        for ($ri = 0; $ri -lt $rCnt; $ri++) {{
          $rh = 0.0; try {{ $rh = [double]$tbl.Rows.Item($ri + 1).Height }} catch {{}}
          if ($rh -le 0.0) {{ $rh = $h / [Math]::Max(1, $rCnt) }}
          $rowHs[$ri] = $rh; $sumH += $rh
        }}
        $scaleW = if ($sumW -gt 1.0 -and $w -gt 1.0) {{ $w / $sumW }} else {{ 1.0 }}
        $scaleH = if ($sumH -gt 1.0 -and $h -gt 1.0) {{ $h / $sumH }} else {{ 1.0 }}
        $tLines = New-Object System.Collections.Generic.List[string]
        $curY = $t
        for ($ri = 0; $ri -lt $rCnt; $ri++) {{
          $rhEff = $rowHs[$ri] * $scaleH
          $curX = $l
          $rowVals = New-Object System.Collections.Generic.List[string]
          for ($ci = 0; $ci -lt $cCnt; $ci++) {{
            $cwEff = $colWs[$ci] * $scaleW
            $ct = ''
            try {{
              $cSh = $tbl.Cell($ri + 1, $ci + 1).Shape
              $ct = (Read-ShapeText $cSh) -replace "[\r\n]+", " "
            }} catch {{}}
            if ($ct.Length -gt 200) {{ $ct = $ct.Substring(0, 200) }}
            $rowVals.Add($ct)
            $tableCells.Add(@{{
              row = ($ri + 1); col = ($ci + 1); text = $ct;
              ptLeft = [Math]::Round($curX, 2); ptTop = [Math]::Round($curY, 2);
              ptWidth = [Math]::Round($cwEff, 2); ptHeight = [Math]::Round($rhEff, 2)
            }})
            $curX += $cwEff
          }}
          if ($ri -lt 12) {{ $tLines.Add([string]::Join(' | ', $rowVals.ToArray())) }}
          $curY += $rhEff
        }}
        if ([string]::IsNullOrWhiteSpace($txt) -and $tLines.Count -gt 0) {{
          $txt = [string]::Join("`n", $tLines.ToArray())
        }}
      }} catch {{}}
    }}

    $saNodes = New-Object System.Collections.Generic.List[object]
    $hasSa = $false; try {{ $hasSa = [bool]$item.HasSmartArt }} catch {{}}
    if ($hasSa -or $tc -eq 24) {{
      try {{
        $allNodes = $item.SmartArt.AllNodes
        $nMax = [Math]::Min([int]$allNodes.Count, 64)
        for ($ni = 1; $ni -le $nMax; $ni++) {{
          try {{
            $nd = $allNodes.Item($ni)
            $nt = ''
            try {{ $nt = [string]$nd.TextFrame2.TextRange.Text }} catch {{}}
            if ([string]::IsNullOrWhiteSpace($nt)) {{
              try {{ $nt = [string]$nd.TextFrame.TextRange.Text }} catch {{}}
            }}
            $nt = ($nt -replace "`r", "`n").Trim()
            if (-not [string]::IsNullOrWhiteSpace($nt)) {{
              $lv = 1; try {{ $lv = [int]$nd.Level }} catch {{}}
              if ($nt.Length -gt 200) {{ $nt = $nt.Substring(0, 200) }}
              $saNodes.Add(@{{ level = $lv; text = $nt }})
            }}
          }} catch {{}}
        }}
      }} catch {{}}
    }}

    $chartObj = $null
    $hasCh = $false; try {{ $hasCh = [bool]$item.HasChart }} catch {{}}
    if ($hasCh -or $tc -eq 3) {{
      try {{
        $ch = $item.Chart
        $cTitle = ''
        try {{ if ($ch.HasTitle) {{ $cTitle = ([string]$ch.ChartTitle.Text -replace "`r", "`n").Trim() }} }} catch {{}}
        $cTypeCode = 0; try {{ $cTypeCode = [int]$ch.ChartType }} catch {{}}
        $cTypeName = if ($chartTypeMap.ContainsKey($cTypeCode)) {{ $chartTypeMap[$cTypeCode] }} else {{ "Chart($cTypeCode)" }}
        $sList = New-Object System.Collections.Generic.List[object]
        try {{
          $sc = $ch.SeriesCollection()
          $sMax = [Math]::Min([int]$sc.Count, 16)
          for ($si = 1; $si -le $sMax; $si++) {{
            try {{
              $ser = $sc.Item($si)
              $serName = ''; try {{ $serName = [string]$ser.Name }} catch {{}}
              $serForm = ''; try {{ $serForm = [string]$ser.Formula }} catch {{}}
              if (-not [string]::IsNullOrWhiteSpace($serName) -or -not [string]::IsNullOrWhiteSpace($serForm)) {{
                $sList.Add(@{{ name = $serName; formula = $serForm }})
              }}
            }} catch {{}}
          }}
        }} catch {{}}
        $chartObj = @{{ title = $cTitle; chartType = $cTypeName; series = @($sList.ToArray()) }}
      }} catch {{}}
    }}

    if ($skipEmptyPlaceholder -and $tc -eq 14 -and [string]::IsNullOrWhiteSpace($txt) -and $tableCells.Count -eq 0 -and $saNodes.Count -eq 0) {{ return }}
    if ($txt.Length -gt 800) {{ $txt = $txt.Substring(0, 800) }}

    $styleParts = New-Object System.Collections.Generic.List[string]
    try {{
      if ($item.HasTextFrame -and $item.TextFrame.HasText) {{
        $fn = [string]$item.TextFrame.TextRange.Font.Name
        $fs = [double]$item.TextFrame.TextRange.Font.Size
        if (-not [string]::IsNullOrWhiteSpace($fn)) {{ $styleParts.Add("font=$fn ${{fs}}pt") }}
      }}
    }} catch {{}}
    try {{
      if ($item.Fill.Visible -and [int]$item.Fill.Type -eq 1) {{
        $rgb = [int]$item.Fill.ForeColor.RGB
        $styleParts.Add(('fill=#{{0:X2}}{{1:X2}}{{2:X2}}' -f ($rgb -band 0xFF), (($rgb -shr 8) -band 0xFF), (($rgb -shr 16) -band 0xFF)))
      }}
    }} catch {{}}

    $dedupKey = "$layerName`:$sid`:$([Math]::Round($l,1)),$([Math]::Round($t,1)),$([Math]::Round($w,1)),$([Math]::Round($h,1))"
    if ($seenKeys.ContainsKey($dedupKey)) {{ return }}
    $seenKeys[$dedupKey] = $true

    $zVal = $zBox.cur
    $zBox.cur = $zVal - 1
    $outShapes.Add(@{{
      shapeId = $sid
      shapeName = $sn
      shapeType = $tn
      text = $txt
      zOrder = $zVal
      layer = $layerName
      parentGroupId = $pgId
      parentGroupName = $pgName
      groupPath = @($gPath)
      groupDepth = $depth
      ptLeft = [Math]::Round($l, 2)
      ptTop = [Math]::Round($t, 2)
      ptWidth = [Math]::Round($w, 2)
      ptHeight = [Math]::Round($h, 2)
      rotationDeg = [Math]::Round($rot, 2)
      isLine = $isLine
      horizontalFlip = $hFlip
      verticalFlip = $vFlip
      style = [string]::Join(', ', $styleParts.ToArray())
      tableCells = @($tableCells.ToArray())
      smartArtNodes = @($saNodes.ToArray())
      chartInfo = $chartObj
    }})
  }} catch {{}}
}}

function Collect-PptTree($item, [string]$layerName, [bool]$skipEmptyPlaceholder, [int]$depth, $pgId, [string]$pgName, [string[]]$gPath) {{
  if ($outShapes.Count -ge $maxShapes -or $depth -gt 8) {{ return }}
  try {{ if (-not $item.Visible) {{ return }} }} catch {{}}
  $tc = 0; try {{ $tc = [int]$item.Type }} catch {{}}
  $isGrp = $false
  try {{
    if ($tc -eq 6 -and $null -ne $item.GroupItems -and [int]$item.GroupItems.Count -gt 0) {{ $isGrp = $true }}
  }} catch {{}}
  if ($isGrp -and $depth -lt 8) {{
    $gid = 0; try {{ $gid = [int]$item.Id }} catch {{}}
    $gn = ''; try {{ $gn = [string]$item.Name }} catch {{}}
    $nextPath = @($gPath) + @($gn)
    $gc = [int]$item.GroupItems.Count
    # Reverse Z-order inside GroupItems so topmost children are collected first.
    for ($gi = $gc; $gi -ge 1; $gi--) {{
      if ($outShapes.Count -ge $maxShapes) {{ break }}
      try {{
        Collect-PptTree ($item.GroupItems.Item($gi)) $layerName $skipEmptyPlaceholder ($depth + 1) $gid $gn $nextPath
      }} catch {{}}
    }}
    return
  }}
  Add-PptLeaf $item $layerName $skipEmptyPlaceholder $depth $pgId $pgName $gPath
}}

function Collect-PptCollection($coll, [int]$zStart, [string]$layerName, [bool]$skipEmptyPlaceholder) {{
  $zBox.cur = $zStart
  $cnt = 0; try {{ $cnt = [int](Invoke-PptRetry {{ $coll.Count }}) }} catch {{}}
  # Reverse Z-order (topmost -> bottommost) so 160-shape cap NEVER truncates foreground elements!
  for ($i = $cnt; $i -ge 1; $i--) {{
    if ($outShapes.Count -ge $maxShapes) {{ break }}
    try {{
      Collect-PptTree ($coll.Item($i)) $layerName $skipEmptyPlaceholder 0 $null '' @()
    }} catch {{}}
  }}
}}

Collect-PptCollection $slide.Shapes 100000 'slide' $false
$showMaster = $true
try {{ if ([int]$slide.DisplayMasterShapes -eq 0) {{ $showMaster = $false }} }} catch {{}}
if ($showMaster -and $outShapes.Count -lt $maxShapes) {{
  try {{ if ($null -ne $slide.CustomLayout -and $null -ne $slide.CustomLayout.Shapes) {{ Collect-PptCollection $slide.CustomLayout.Shapes -10000 'layout' $true }} }} catch {{}}
  if ($outShapes.Count -lt $maxShapes) {{
    try {{
      $mShapes = $null; try {{ $mShapes = $slide.Master.Shapes }} catch {{}}
      if ($null -eq $mShapes) {{ try {{ $mShapes = $slide.Design.SlideMaster.Shapes }} catch {{}} }}
      if ($null -ne $mShapes) {{ Collect-PptCollection $mShapes -20000 'master' $true }}
    }} catch {{}}
  }}
}}

$fullName = ''; try {{ $fullName = [string]$pres.FullName }} catch {{}}
$presName = ''; try {{ $presName = [string]$pres.Name }} catch {{}}

$payload = @{{
  unchanged = $false
  progId = $usedProgId
  fullName = $fullName
  presName = $presName
  slideIndex = $slideIdx
  slideCount = $slideCnt
  slidePtW = $sw
  slidePtH = $sh
  zoomPct = $zoomPct
  scrollX = $scrollX
  scrollY = $scrollY
  rawSlideRect = $rawSlideRc
  notesText = $notesText
  thumbnailSlides = @($thumbSlides.ToArray())
  activePaneType = $activePaneType
  winViewType = $winViewType
  measuredPaneType = $measuredPaneType
  splitHorizontal = $splitH
  splitVertical = $splitV
  isSlideShow = $isSlideShow
  shapes = @($outShapes.ToArray())
}}
ConvertTo-Json -InputObject $payload -Compress -Depth 8
}}"#
    ))
}

// ---------------------------------------------------------------------------
// Live Broker STA Execution & Unified Cache Pipeline
// ---------------------------------------------------------------------------

enum StaFetchOutcome {
    Unchanged,
    Fresh(Box<PptSlideSnapshot>),
    Unavailable,
}

#[allow(clippy::too_many_arguments)]
fn fetch_slide_snapshot_via_broker(
    broker: &BrokerClient,
    root_hwnd: HWND,
    target_pid: u32,
    exe_name: &str,
    win_rect: ScreenRect,
    canvas_rc: Option<ScreenRect>,
    dpi_scale: f64,
    expected_view_token: Option<&str>,
    timeout_ms: u64,
) -> StaFetchOutcome {
    let Some(host_app) = resolve_ppt_host_app(exe_name) else {
        return StaFetchOutcome::Unavailable;
    };
    let hwnd_raw = root_hwnd.0 as isize;
    let Some(script) = build_ppt_snapshot_com_script(exe_name, hwnd_raw, expected_view_token)
    else {
        return StaFetchOutcome::Unavailable;
    };
    let prog_id = host_app.primary_prog_id().to_string();
    let cache_key = format!("ppt:{prog_id}:{target_pid}");
    let resp = broker.call_office_com(ComScriptReq {
        prog_id,
        target_pid: (target_pid != 0).then_some(target_pid),
        script,
        timeout_ms,
        cache_key: Some(cache_key),
    });
    if !resp.ok || resp.text.trim().is_empty() {
        return StaFetchOutcome::Unavailable;
    }
    let trimmed = resp.text.trim();
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) {
        if val.get("unchanged").and_then(|v| v.as_bool()) == Some(true) {
            return StaFetchOutcome::Unchanged;
        }
    }
    let mon = MonitorSpace::for_point(
        win_rect.x + win_rect.w / 2,
        win_rect.y + win_rect.h / 2,
        root_hwnd,
    );
    let raw_parsed = serde_json::from_str::<RawSnapshotJson>(trimmed).ok();
    let hwnd_mapped = raw_parsed
        .as_ref()
        .and_then(|r| r.raw_slide_rect)
        .and_then(|raw_rc| logical_rect_to_physical_win32(root_hwnd, raw_rc));
    let prev_trusted_slide_rect = raw_parsed.as_ref().and_then(|r| {
        let sw = if r.slide_pt_w > 10.0 { r.slide_pt_w } else { 960.0 };
        let sh = if r.slide_pt_h > 10.0 { r.slide_pt_h } else { 540.0 };
        cached_trusted_slide_rect(hwnd_raw, win_rect, dpi_scale, sw, sh)
    });

    match parse_and_project_snapshot_json_with_prev(
        trimmed,
        host_app,
        hwnd_raw,
        win_rect,
        canvas_rc,
        dpi_scale,
        hwnd_mapped,
        Some(&mon),
        prev_trusted_slide_rect,
    ) {
        Some(snap) => StaFetchOutcome::Fresh(Box::new(snap)),
        None => StaFetchOutcome::Unavailable,
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_ppt_hover_refresh(
    broker: Arc<BrokerClient>,
    root_hwnd: HWND,
    target_pid: u32,
    exe_name: String,
    win_rect: ScreenRect,
    canvas_rc: Option<ScreenRect>,
    dpi_scale: f64,
    expected_view_token: Option<String>,
) {
    let hwnd_raw = root_hwnd.0 as isize;
    let start_gen = {
        let Ok(mut st) = ppt_cache().lock() else {
            return;
        };
        if let Some(fail_at) = st.fail_at.get(&hwnd_raw) {
            if fail_at.elapsed() < Duration::from_millis(PPT_HOVER_FAIL_COOLDOWN_MS) {
                return;
            }
        }
        if !st.inflight.insert(hwnd_raw) {
            return;
        }
        st.generation
    };

    let _ = std::thread::Builder::new()
        .name("atp-ppt-hover-sta".to_string())
        .spawn(move || {
            struct InflightGuard(isize);
            impl Drop for InflightGuard {
                fn drop(&mut self) {
                    if let Ok(mut st) = ppt_cache().lock() {
                        st.inflight.remove(&self.0);
                    }
                }
            }
            let _guard = InflightGuard(hwnd_raw);
            let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
            match fetch_slide_snapshot_via_broker(
                &broker,
                hwnd,
                target_pid,
                &exe_name,
                win_rect,
                canvas_rc,
                dpi_scale,
                expected_view_token.as_deref(),
                1400,
            ) {
                StaFetchOutcome::Unchanged => {
                    if let Ok(mut st) = ppt_cache().lock() {
                        if st.generation == start_gen {
                            if let Some(entry) = st.entries.get_mut(&hwnd_raw) {
                                entry.fetched_at = Instant::now();
                            }
                            st.fail_at.remove(&hwnd_raw);
                        }
                    }
                }
                StaFetchOutcome::Fresh(snap) => {
                    if let Ok(mut st) = ppt_cache().lock() {
                        if st.generation == start_gen {
                            let snap_val = *snap;
                            record_trusted_slide_rect(&mut st, hwnd_raw, &snap_val);
                            st.entries.insert(
                                hwnd_raw,
                                CachedSnapshotEntry {
                                    snapshot: snap_val,
                                    fetched_at: Instant::now(),
                                },
                            );
                            st.fail_at.remove(&hwnd_raw);
                        }
                    }
                }
                StaFetchOutcome::Unavailable => {
                    if let Ok(mut st) = ppt_cache().lock() {
                        st.fail_at.insert(hwnd_raw, Instant::now());
                    }
                }
            }
        });
}

/// Non-blocking hover lookup backed by the persistent medium-integrity `OfficeSta` channel.
/// Serves fresh/stale cached snapshots immediately while asynchronously refreshing via Broker STA.
#[allow(clippy::too_many_arguments)]
pub fn lookup_or_refresh_ppt_hover_at(
    broker: Arc<BrokerClient>,
    root_hwnd: HWND,
    target_pid: u32,
    exe_name: &str,
    win_rect: ScreenRect,
    canvas_rc: Option<ScreenRect>,
    dpi_scale: f64,
    x: i32,
    y: i32,
) -> PptHoverLookup {
    if resolve_ppt_host_app(exe_name).is_none() {
        return PptHoverLookup::Loading;
    }
    let hwnd_raw = root_hwnd.0 as isize;
    let cached = if let Ok(st) = ppt_cache().lock() {
        st.entries.get(&hwnd_raw).and_then(|entry| {
            if !entry.snapshot.cache_key.window_matches(hwnd_raw, win_rect, dpi_scale) {
                return None;
            }
            let age = entry.fetched_at.elapsed();
            let fresh_ms = if entry.snapshot.slide_rect_estimated {
                350
            } else {
                PPT_HOVER_FRESH_MS
            };
            let refresh_token = (!entry.snapshot.slide_rect_estimated)
                .then(|| entry.snapshot.cache_key.view_token());
            if age <= Duration::from_millis(fresh_ms) {
                Some((
                    hit_test_snapshot_at(&entry.snapshot, x, y, dpi_scale),
                    false,
                    refresh_token,
                ))
            } else if age <= Duration::from_millis(PPT_HOVER_STALE_SERVE_MS) {
                Some((
                    hit_test_snapshot_at(&entry.snapshot, x, y, dpi_scale),
                    true,
                    refresh_token,
                ))
            } else {
                None
            }
        })
    } else {
        None
    };

    match cached {
        Some((lookup, needs_refresh, token)) => {
            if needs_refresh {
                spawn_ppt_hover_refresh(
                    broker,
                    root_hwnd,
                    target_pid,
                    exe_name.to_string(),
                    win_rect,
                    canvas_rc,
                    dpi_scale,
                    token,
                );
            }
            lookup
        }
        None => {
            spawn_ppt_hover_refresh(
                broker,
                root_hwnd,
                target_pid,
                exe_name.to_string(),
                win_rect,
                canvas_rc,
                dpi_scale,
                None,
            );
            PptHoverLookup::Loading
        }
    }
}

/// Acquires an up-to-date `PptSlideSnapshot` via the persistent STA channel WITHOUT
/// self-destroying valid cache: passes the cached 7-tuple view token so unchanged slides
/// confirm in ~2ms and reuse cached geometry/shapes; any slide/zoom/scroll change refreshes cleanly.
#[allow(clippy::too_many_arguments)]
fn resolve_fresh_or_verified_snapshot(
    broker: &BrokerClient,
    root_hwnd: HWND,
    target_pid: u32,
    exe_name: &str,
    win_rect: ScreenRect,
    canvas_rc: Option<ScreenRect>,
    dpi_scale: f64,
    timeout_ms: u64,
) -> Option<PptSlideSnapshot> {
    let hwnd_raw = root_hwnd.0 as isize;
    let cached_snap = cached_ppt_slide_snapshot(hwnd_raw, win_rect, dpi_scale);
    let expected_tok = cached_snap
        .as_ref()
        .filter(|s| !s.slide_rect_estimated)
        .map(|s| s.cache_key.view_token());

    match fetch_slide_snapshot_via_broker(
        broker,
        root_hwnd,
        target_pid,
        exe_name,
        win_rect,
        canvas_rc,
        dpi_scale,
        expected_tok.as_deref(),
        timeout_ms,
    ) {
        StaFetchOutcome::Unchanged => {
            if let Ok(mut st) = ppt_cache().lock() {
                if let Some(entry) = st.entries.get_mut(&hwnd_raw) {
                    entry.fetched_at = Instant::now();
                }
            }
            cached_snap
        }
        StaFetchOutcome::Fresh(snap) => {
            let snap = *snap;
            store_ppt_snapshot_in_cache(snap.clone());
            Some(snap)
        }
        StaFetchOutcome::Unavailable => cached_snap,
    }
}

/// Synchronous single-point PPT / WPS Presentation probe for Tap picks (zero `.Select()`,
/// preserves valid cache, resolves rotated shapes, thin lines, recursive groups, table cells,
/// SmartArt, charts, and speaker notes).
#[allow(clippy::too_many_arguments)]
pub fn probe_ppt_at(
    broker: &BrokerClient,
    root_hwnd: HWND,
    target_pid: u32,
    exe_name: &str,
    win_rect: ScreenRect,
    canvas_rc: Option<ScreenRect>,
    dpi_scale: f64,
    x: i32,
    y: i32,
) -> Option<PptProbeOutcome> {
    let snap = resolve_fresh_or_verified_snapshot(
        broker,
        root_hwnd,
        target_pid,
        exe_name,
        win_rect,
        canvas_rc,
        dpi_scale,
        1600,
    )?;

    match hit_test_snapshot_at(&snap, x, y, dpi_scale) {
        PptHoverLookup::Hit(hit) => {
            let hit_shape = snap
                .shapes
                .iter()
                .find(|s| s.shape_id == hit.shape_id)
                .cloned();
            Some(PptProbeOutcome {
                host_app: snap.host_app,
                prog_id: snap.prog_id,
                full_name: snap.full_name,
                pres_name: snap.pres_name,
                slide_index: snap.slide_index,
                slide_count: snap.slide_count,
                display_name: snap.display_name,
                notes_text: snap.notes_text,
                thumbnail_slides: snap.thumbnail_slides,
                slide_rect: snap.slide_rect,
                hit_shape,
                hit_table_cell: hit.table_cell,
                is_background: hit.is_background,
                rect: hit.rect,
                geometry: hit.geometry,
                label: hit.label,
            })
        }
        PptHoverLookup::InsideSlideEmpty {
            slide_index,
            slide_rect,
            display_name,
        } => {
            let label = if slide_index > 0 {
                format!("{display_name} · 幻灯片背景")
            } else {
                "幻灯片背景".to_string()
            };
            Some(PptProbeOutcome {
                host_app: snap.host_app,
                prog_id: snap.prog_id,
                full_name: snap.full_name,
                pres_name: snap.pres_name,
                slide_index,
                slide_count: snap.slide_count,
                display_name,
                notes_text: snap.notes_text,
                thumbnail_slides: snap.thumbnail_slides,
                slide_rect,
                hit_shape: None,
                hit_table_cell: None,
                is_background: true,
                rect: slide_rect,
                geometry: CapturedGeometry::Rect { rect: slide_rect },
                label,
            })
        }
        PptHoverLookup::OutsideSlideChrome { .. } | PptHoverLookup::Loading => None,
    }
}

/// Synchronous multi-shape drag selection (`Box` or `Lasso`) for PPT / WPS Presentation.
/// Explicitly excludes full-slide backdrop plates (`is_ppt_full_slide_backdrop`), preserves
/// valid cache, uses strictly zero `.Select()`, and outputs conforming `CapturedGeometry`.
#[allow(clippy::too_many_arguments)]
pub fn pick_ppt_elements_in_rect(
    broker: &BrokerClient,
    root_hwnd: HWND,
    target_pid: u32,
    exe_name: &str,
    win_rect: ScreenRect,
    canvas_rc: Option<ScreenRect>,
    bbox: ScreenRect,
    points: &[(i32, i32)],
    is_lasso: bool,
    dpi_scale: f64,
) -> Option<PptDragOutcome> {
    let snap = resolve_fresh_or_verified_snapshot(
        broker,
        root_hwnd,
        target_pid,
        exe_name,
        win_rect,
        canvas_rc,
        dpi_scale,
        2200,
    )?;

    let shapes = filter_ppt_shapes_for_drag(&snap.shapes, bbox, points, is_lasso);
    if shapes.is_empty() {
        return None;
    }
    let matched_cells = filter_table_cells_for_drag(&shapes, bbox, points, is_lasso);

    let union_rect = compute_union_rect(&shapes, bbox);
    let geometry = if shapes.len() == 1 {
        shapes[0].geometry.clone()
    } else {
        CapturedGeometry::MultiNode {
            nodes: shapes.iter().map(|s| s.rect).collect(),
        }
    };

    Some(PptDragOutcome {
        host_app: snap.host_app,
        prog_id: snap.prog_id,
        full_name: snap.full_name,
        pres_name: snap.pres_name,
        slide_index: snap.slide_index,
        slide_count: snap.slide_count,
        display_name: snap.display_name,
        notes_text: snap.notes_text,
        thumbnail_slides: snap.thumbnail_slides,
        slide_rect: snap.slide_rect,
        shapes,
        matched_cells,
        union_rect,
        geometry,
    })
}

fn compute_union_rect(shapes: &[PptShapeNode], fallback: ScreenRect) -> ScreenRect {
    if shapes.is_empty() {
        return fallback;
    }
    let ux1 = shapes.iter().map(|s| s.rect.x).min().unwrap_or(fallback.x);
    let uy1 = shapes.iter().map(|s| s.rect.y).min().unwrap_or(fallback.y);
    let ux2 = shapes
        .iter()
        .map(|s| s.rect.x + s.rect.w)
        .max()
        .unwrap_or(fallback.x + fallback.w);
    let uy2 = shapes
        .iter()
        .map(|s| s.rect.y + s.rect.h)
        .max()
        .unwrap_or(fallback.y + fallback.h);
    ScreenRect {
        x: ux1,
        y: uy1,
        w: (ux2 - ux1).max(12),
        h: (uy2 - uy1).max(12),
    }
}

// ---------------------------------------------------------------------------
// Deep Adapter Entrypoint (`AdapterContext` -> `AdapterOutput`)
// ---------------------------------------------------------------------------

pub fn matches(ctx: &AdapterContext) -> bool {
    let exe = ctx.proc_meta.exe_name.as_str();
    resolve_ppt_host_app(exe).is_some()
        && office::detect_office_app(exe, &ctx.window_title, &ctx.window_class, "")
            == Some(OfficeAppKind::PowerPoint)
}

fn window_rect_for_hwnd(hwnd: HWND) -> ScreenRect {
    let mut rc = RECT::default();
    if !hwnd.0.is_null() && unsafe { GetWindowRect(hwnd, &mut rc).is_ok() } && rc.right > rc.left {
        ScreenRect {
            x: rc.left,
            y: rc.top,
            w: (rc.right - rc.left).max(1),
            h: (rc.bottom - rc.top).max(1),
        }
    } else {
        ScreenRect {
            x: 0,
            y: 0,
            w: 1920,
            h: 1080,
        }
    }
}

/// Deep adapter enrichment for PowerPoint / WPS Presentation (used by Red Doodle,
/// Notes/Thumbnail taps, and general deep adapter collection).
pub fn run(ctx: &AdapterContext) -> Option<AdapterOutput> {
    if !matches(ctx) {
        return None;
    }
    let root_hwnd = HWND(ctx.hwnd as *mut std::ffi::c_void);
    let win_rect = window_rect_for_hwnd(root_hwnd);
    let dpi_scale = if !root_hwnd.0.is_null() {
        dpi_scale_for_hwnd(root_hwnd)
    } else {
        1.0
    };
    let timeout_ms = if ctx.is_red_doodle { 520 } else { 1200 };
    let (canvas_rc, _) = office::find_office_layout_rects(root_hwnd);
    let snap = resolve_fresh_or_verified_snapshot(
        &ctx.broker,
        root_hwnd,
        ctx.proc_meta.pid,
        &ctx.proc_meta.exe_name,
        win_rect,
        canvas_rc,
        dpi_scale,
        timeout_ms,
    )?;

    let mut out = AdapterOutput::new("ppt_com");
    out.display_name = Some(snap.display_name.clone());

    if !snap.full_name.is_empty() {
        out.lines
            .push(format!("office_document_path: {}", snap.full_name));
        if Path::new(&snap.full_name).exists() {
            out.paths.push(snap.full_name.clone());
        }
        out.badge = Path::new(&snap.full_name)
            .file_name()
            .map(|s| s.to_string_lossy().to_string());
    } else if !snap.pres_name.is_empty() {
        out.badge = Some(snap.pres_name.clone());
    }

    out.lines.push(format!("office_prog_id: {}", snap.prog_id));
    if snap.slide_index > 0 {
        out.lines.push(format!(
            "ppt_slide: {} / {}",
            snap.slide_index, snap.slide_count
        ));
    }
    if !snap.thumbnail_slides.is_empty() {
        let idx_list: Vec<String> = snap
            .thumbnail_slides
            .iter()
            .map(|i| i.to_string())
            .collect();
        out.lines
            .push(format!("ppt_thumbnail_slides: [{}]", idx_list.join(",")));
    }
    if !snap.notes_text.is_empty() {
        out.lines.push(format!(
            "ppt_notes: {}",
            truncate_chars(&snap.notes_text, 400)
        ));
    }

    let mut target_locator = format!(
        "{} | slide={}",
        if snap.full_name.is_empty() {
            snap.pres_name.as_str()
        } else {
            snap.full_name.as_str()
        },
        snap.slide_index
    );

    if let Some((tx, ty)) = ctx.tap_point {
        if let PptHoverLookup::Hit(hit) = hit_test_snapshot_at(&snap, tx, ty, dpi_scale) {
            out.geometry = Some(hit.geometry);
            if let Some(sh) = snap.shapes.iter().find(|s| s.shape_id == hit.shape_id) {
                out.lines.push(format!(
                    "ppt_shape: id={} name=\"{}\" type={} {}",
                    sh.shape_id, sh.shape_name, sh.shape_type, sh.geometry_desc
                ));
                if !sh.group_path.is_empty() {
                    out.lines
                        .push(format!("ppt_group_path: {}", sh.group_path.join(" > ")));
                }
                if let Some(ref cell) = hit.table_cell {
                    out.lines.push(format!(
                        "ppt_table_cell: row={} col={} text=\"{}\"",
                        cell.row, cell.col, cell.text
                    ));
                }
                if !sh.smart_art_nodes.is_empty() {
                    let nodes_str = sh
                        .smart_art_nodes
                        .iter()
                        .take(12)
                        .map(|n| format!("L{}:{}", n.level, n.text))
                        .collect::<Vec<_>>()
                        .join(" | ");
                    out.lines.push(format!("ppt_smartart_nodes: {nodes_str}"));
                }
                if let Some(ref ci) = sh.chart_info {
                    let s_desc = ci
                        .series
                        .iter()
                        .take(6)
                        .map(|s| format!("{}({})", s.name, s.formula))
                        .collect::<Vec<_>>()
                        .join("; ");
                    out.lines.push(format!(
                        "ppt_chart: title=\"{}\" type={} series=[{}]",
                        ci.title, ci.chart_type, s_desc
                    ));
                }
                target_locator.push_str(&format!(
                    " shape_id={} shape_name=\"{}\"",
                    sh.shape_id, sh.shape_name
                ));
            }
        }
    } else if let Some(bbox) = ctx.selection_bbox {
        let matched = filter_ppt_shapes_for_drag(&snap.shapes, bbox, &[], false);
        if matched.len() == 1 {
            out.geometry = Some(matched[0].geometry.clone());
        } else if matched.len() > 1 {
            out.geometry = Some(CapturedGeometry::MultiNode {
                nodes: matched.iter().map(|s| s.rect).collect(),
            });
        }
        if !matched.is_empty() {
            let ids: Vec<String> = matched.iter().map(|s| s.shape_id.to_string()).collect();
            out.lines
                .push(format!("ppt_region_shapes: count={} ids=[{}]", matched.len(), ids.join(",")));
            target_locator.push_str(&format!(" shape_ids=[{}]", ids.join(",")));
        }
    }

    if out.geometry.is_none() && snap.slide_rect.w >= 40 && snap.slide_rect.h >= 40 {
        out.geometry = Some(CapturedGeometry::Rect {
            rect: snap.slide_rect,
        });
    }

    out.lines.extend(office::format_live_edit_guidance(
        "ppt",
        snap.host_app.is_wps(),
        &target_locator,
    ));

    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_monitor_150() -> MonitorSpace {
        MonitorSpace {
            index: 0,
            is_primary: true,
            origin_x: 0,
            origin_y: 0,
            width_px: 2880,
            height_px: 1620,
            dpi_scale: 1.5,
        }
    }

    #[test]
    fn strict_prog_id_mapping_isolates_powerpoint_and_wps_without_crosstalk() {
        assert_eq!(
            resolve_ppt_host_app("powerpnt.exe"),
            Some(PptHostApp::PowerPoint)
        );
        assert_eq!(
            resolve_ppt_host_app(r"C:\Program Files\Microsoft Office\POWERPNT.EXE"),
            Some(PptHostApp::PowerPoint)
        );
        assert_eq!(
            strict_prog_id_for_exe("powerpnt.exe"),
            Some("PowerPoint.Application")
        );
        let ppt_cands = strict_prog_id_candidates_for_exe("powerpnt.exe");
        assert_eq!(ppt_cands, &["PowerPoint.Application"]);
        assert!(!ppt_cands.iter().any(|p| p.to_ascii_lowercase().contains("kwpp")));

        for wps_exe in ["wpp.exe", "WPP.EXE", "wps.exe", "wpsoffice.exe"] {
            assert_eq!(
                resolve_ppt_host_app(wps_exe),
                Some(PptHostApp::WpsPresentation),
                "exe={wps_exe}"
            );
            assert_eq!(strict_prog_id_for_exe(wps_exe), Some("KWPP.Application"));
            let wps_cands = strict_prog_id_candidates_for_exe(wps_exe);
            assert_eq!(wps_cands[0], "KWPP.Application");
            assert!(
                !wps_cands
                    .iter()
                    .any(|p| p.to_ascii_lowercase().contains("powerpoint")),
                "WPS candidates must NEVER fall back to PowerPoint.Application"
            );
        }

        assert_eq!(resolve_ppt_host_app("winword.exe"), None);
        assert_eq!(strict_prog_id_for_exe("excel.exe"), None);
        assert!(strict_prog_id_candidates_for_exe("notepad.exe").is_empty());

        assert_eq!(format_ppt_display_name(PptHostApp::PowerPoint, 4), "PPT·第4页");
        assert_eq!(
            format_ppt_display_name(PptHostApp::WpsPresentation, 4),
            "WPS演示·第4页"
        );
    }

    #[test]
    fn com_scripts_have_zero_select_zero_dpi_scale_zero_exit_and_include_rpc_retry_and_fallbacks() {
        for exe in ["powerpnt.exe", "wpp.exe", "wps.exe"] {
            let script = build_ppt_snapshot_com_script(exe, 0x12345, Some("4:75:300:200"))
                .expect("script should build for PPT/WPS exe");
            let low = script.to_ascii_lowercase();

            // Strictly zero `.Select(` anywhere in script!
            assert!(
                !low.contains(".select("),
                "COM script for {exe} must never invoke .Select("
            );
            // Strictly zero `$dpiScale` in PowerShell!
            assert!(
                !low.contains("$dpiscale"),
                "COM script for {exe} must not perform PowerShell-side DPI scaling"
            );
            // Must never call `exit` inside persistent STA host!
            assert!(
                !low.contains("exit 0") && !low.contains("\nexit "),
                "Persistent STA script must use `return`, never `exit`"
            );
            // Must reuse persistent `$global:ATP_COM_CACHE`
            assert!(script.contains("$global:ATP_COM_CACHE"));
            // Must include RPC_E_CALL_REJECTED (0x80010001 / -2147418111) retry (150ms x 3)
            assert!(script.contains("-2147418111"));
            assert!(script.contains("0x80010001"));
            assert!(script.contains("Sleep(150)"));
            // Must include edit-mode & slideshow fallbacks + TextRange2 + NotesPage + SmartArt + Chart
            assert!(script.contains("Selection.SlideRange"));
            assert!(script.contains("SlideShowWindows"));
            assert!(script.contains("TextFrame2"));
            assert!(script.contains("TextRange2"));
            assert!(script.contains("NotesPage"));
            assert!(script.contains("SmartArt.AllNodes"));
            assert!(script.contains("SeriesCollection"));
            // Must iterate in reverse Z-order (`$i = $cnt; $i -ge 1; $i--`)
            assert!(script.contains("for ($i = $cnt; $i -ge 1; $i--)"));
            // Must not gate GroupItems expansion on ratio >= 0.85
            assert!(!script.contains("0.85"));

            // Strict ProgID isolation in generated script
            if exe == "powerpnt.exe" {
                assert!(script.contains("'PowerPoint.Application'"));
                assert!(!script.contains("KWPP.Application"));
            } else {
                assert!(script.contains("'KWPP.Application'"));
                assert!(!script.contains("PowerPoint.Application"));
            }
        }
    }

    #[test]
    fn parses_complex_ps_json_nested_groups_table_cells_thin_line_smartart_chart_zorder_and_backdrop() {
        let win_100 = ScreenRect {
            x: 0,
            y: 0,
            w: 1920,
            h: 1080,
        };
        let canvas_100 = ScreenRect {
            x: 200,
            y: 150,
            w: 1500,
            h: 850,
        };
        // 100% DPI, 75% zoom -> slide 960x540 pt => 960*(96/72)*0.75 = 960px, 540px
        let raw_json = r#"{
            "unchanged": false,
            "progId": "KWPP.Application",
            "fullName": "D:\\decks\\q4.pptx",
            "presName": "q4.pptx",
            "slideIndex": 4,
            "slideCount": 12,
            "slidePtW": 960.0,
            "slidePtH": 540.0,
            "zoomPct": 75,
            "scrollX": 300,
            "scrollY": 200,
            "rawSlideRect": { "x": 300, "y": 200, "w": 960, "h": 540 },
            "notesText": "讲解重点：突出三层架构与成本优势。",
            "thumbnailSlides": [4],
            "activePaneType": 1,
            "isSlideShow": false,
            "shapes": [
                {
                    "shapeId": 401,
                    "shapeName": "TopBadge",
                    "shapeType": "AutoShape",
                    "text": "顶层前景徽章",
                    "zOrder": 100000,
                    "layer": "slide",
                    "parentGroupId": 300,
                    "parentGroupName": "InnerGroup",
                    "groupPath": ["OuterGroup", "InnerGroup"],
                    "groupDepth": 2,
                    "ptLeft": 100.0,
                    "ptTop": 80.0,
                    "ptWidth": 160.0,
                    "ptHeight": 60.0,
                    "rotationDeg": 0.0,
                    "isLine": false
                },
                {
                    "shapeId": 402,
                    "shapeName": "ThinDivider",
                    "shapeType": "Line",
                    "text": "",
                    "zOrder": 99999,
                    "layer": "slide",
                    "ptLeft": 120.0,
                    "ptTop": 200.0,
                    "ptWidth": 400.0,
                    "ptHeight": 0.0,
                    "rotationDeg": 0.0,
                    "isLine": true
                },
                {
                    "shapeId": 403,
                    "shapeName": "SalesTable",
                    "shapeType": "Table",
                    "text": "",
                    "zOrder": 99998,
                    "layer": "slide",
                    "ptLeft": 100.0,
                    "ptTop": 240.0,
                    "ptWidth": 300.0,
                    "ptHeight": 120.0,
                    "tableCells": [
                        { "row": 1, "col": 1, "text": "季度", "ptLeft": 100.0, "ptTop": 240.0, "ptWidth": 150.0, "ptHeight": 60.0 },
                        { "row": 1, "col": 2, "text": "营收", "ptLeft": 250.0, "ptTop": 240.0, "ptWidth": 150.0, "ptHeight": 60.0 },
                        { "row": 2, "col": 1, "text": "Q4",   "ptLeft": 100.0, "ptTop": 300.0, "ptWidth": 150.0, "ptHeight": 60.0 },
                        { "row": 2, "col": 2, "text": "1.8亿", "ptLeft": 250.0, "ptTop": 300.0, "ptWidth": 150.0, "ptHeight": 60.0 }
                    ]
                },
                {
                    "shapeId": 404,
                    "shapeName": "FlowSmartArt",
                    "shapeType": "SmartArt",
                    "text": "",
                    "zOrder": 99997,
                    "layer": "slide",
                    "ptLeft": 480.0,
                    "ptTop": 240.0,
                    "ptWidth": 220.0,
                    "ptHeight": 120.0,
                    "smartArtNodes": [
                        { "level": 1, "text": "采集" },
                        { "level": 1, "text": "建模" },
                        { "level": 2, "text": "验证" }
                    ]
                },
                {
                    "shapeId": 405,
                    "shapeName": "RevChart",
                    "shapeType": "Chart",
                    "text": "",
                    "zOrder": 99996,
                    "layer": "slide",
                    "ptLeft": 720.0,
                    "ptTop": 240.0,
                    "ptWidth": 200.0,
                    "ptHeight": 140.0,
                    "chartInfo": {
                        "title": "年度增长趋势",
                        "chartType": "ColumnClustered",
                        "series": [
                            { "name": "2026", "formula": "=SERIES(Sheet1!$B$1,Sheet1!$A$2:$A$5,Sheet1!$B$2:$B$5,1)" }
                        ]
                    }
                },
                {
                    "shapeId": 406,
                    "shapeName": "LowerCard",
                    "shapeType": "AutoShape",
                    "text": "底层卡片",
                    "zOrder": 99990,
                    "layer": "slide",
                    "ptLeft": 90.0,
                    "ptTop": 70.0,
                    "ptWidth": 220.0,
                    "ptHeight": 100.0
                },
                {
                    "shapeId": 407,
                    "shapeName": "SlideBackdrop",
                    "shapeType": "Picture",
                    "text": "",
                    "zOrder": 99900,
                    "layer": "slide",
                    "ptLeft": 0.0,
                    "ptTop": 0.0,
                    "ptWidth": 960.0,
                    "ptHeight": 540.0
                }
            ]
        }"#;

        let snap = parse_and_project_snapshot_json(
            raw_json,
            PptHostApp::WpsPresentation,
            9001,
            win_100,
            Some(canvas_100),
            1.0,
            None,
            None,
        )
        .expect("snapshot should parse");

        assert_eq!(snap.display_name, "WPS演示·第4页");
        assert_eq!(snap.notes_text, "讲解重点：突出三层架构与成本优势。");
        assert_eq!(snap.thumbnail_slides, vec![4]);
        assert_eq!(snap.cache_key.slide_index, 4);
        assert_eq!(snap.cache_key.zoom_pct, 75);
        assert_eq!(snap.cache_key.scroll_x, 300);
        assert_eq!(snap.cache_key.scroll_y, 200);
        assert_eq!(snap.shapes.len(), 7);

        // 1. Multi-level GroupItems metadata preserved without ratio>=0.85 gate
        let top_badge = &snap.shapes[0];
        assert_eq!(top_badge.group_depth, 2);
        assert_eq!(top_badge.group_path, vec!["OuterGroup", "InnerGroup"]);
        assert_eq!(top_badge.parent_group_id, Some(300));

        // 2. Thin horizontal line (`ptHeight = 0.0`) preserved with >= 6dip hit band and Polyline
        let line = &snap.shapes[1];
        assert!(line.is_line);
        assert!(line.rect.h >= 6, "thin line height band={}", line.rect.h);
        assert_eq!(line.rect.w, 400);
        match &line.geometry {
            CapturedGeometry::Polyline { points, closed } => {
                assert!(!closed);
                assert_eq!(points.len(), 2);
                assert!((points[0].0 - 420.0).abs() <= 1.0);
                assert!((points[0].1 - 400.0).abs() <= 1.0);
                assert!((points[1].0 - 820.0).abs() <= 1.0);
                assert!((points[1].1 - 400.0).abs() <= 1.0);
            }
            other => panic!("expected Polyline for thin line, got {other:?}"),
        }
        // Hit-testing directly on the thin line hits it cleanly
        match hit_test_snapshot_at(&snap, 600, 401, 1.0) {
            PptHoverLookup::Hit(h) => {
                assert_eq!(h.shape_id, 402);
                assert!(matches!(h.geometry, CapturedGeometry::Polyline { .. }));
            }
            other => panic!("expected thin line hit, got {other:?}"),
        }

        // 3. Table cells decomposed to (row, col, text, rect) and individually hit-testable
        let table = &snap.shapes[2];
        assert_eq!(table.table_cells.len(), 4);
        assert_eq!(table.table_cells[3].row, 2);
        assert_eq!(table.table_cells[3].col, 2);
        assert_eq!(table.table_cells[3].text, "1.8亿");
        assert_eq!(
            table.table_cells[3].rect,
            ScreenRect {
                x: 550,
                y: 500,
                w: 150,
                h: 60
            }
        );
        match hit_test_snapshot_at(&snap, 620, 530, 1.0) {
            PptHoverLookup::Hit(h) => {
                assert_eq!(h.shape_id, 403);
                let cell = h.table_cell.expect("must resolve individual TableCell");
                assert_eq!((cell.row, cell.col, cell.text.as_str()), (2, 2, "1.8亿"));
                assert_eq!(h.rect, cell.rect);
            }
            other => panic!("expected table cell hit, got {other:?}"),
        }

        // 4. SmartArt.AllNodes & Chart title/series parsed
        let sa = &snap.shapes[3];
        assert_eq!(sa.smart_art_nodes.len(), 3);
        assert!(sa.text.contains("采集"));
        assert!(sa.text.contains("验证"));
        let ch = &snap.shapes[4];
        let ci = ch.chart_info.as_ref().expect("chart_info present");
        assert_eq!(ci.title, "年度增长趋势");
        assert_eq!(ci.chart_type, "ColumnClustered");
        assert_eq!(ci.series.len(), 1);
        assert!(ci.series[0].formula.contains("Sheet1!$B$2:$B$5"));

        // 5. Reverse Z-order: TopBadge (z=100000) beats overlapping LowerCard (z=99990) and Backdrop
        match hit_test_snapshot_at(&snap, 450, 300, 1.0) {
            PptHoverLookup::Hit(h) => {
                assert_eq!(h.shape_id, 401);
                assert!(!h.is_background);
            }
            other => panic!("expected TopBadge z-order hit, got {other:?}"),
        }

        // 6. Drag explicitly filters out full-slide backdrop (shape 407) while keeping foregrounds!
        let drag_bbox = ScreenRect {
            x: 380,
            y: 260,
            w: 500,
            h: 320,
        };
        let dragged = filter_ppt_shapes_for_drag(&snap.shapes, drag_bbox, &[], false);
        let dragged_ids: Vec<i32> = dragged.iter().map(|s| s.shape_id).collect();
        assert!(
            !dragged_ids.contains(&407),
            "drag must filter out full-slide backdrop 407, got {dragged_ids:?}"
        );
        assert!(dragged_ids.contains(&401));
        assert!(dragged_ids.contains(&402));
        assert!(dragged_ids.contains(&403));
        assert!(dragged_ids.contains(&404));
    }

    #[test]
    fn rust_single_pass_dpi_scaling_avoids_double_scaling_and_emits_rotated_rect() {
        let win_150 = ScreenRect {
            x: 0,
            y: 0,
            w: 2880,
            h: 1548,
        };
        let canvas_150 = ScreenRect {
            x: 0,
            y: 225,
            w: 2315,
            h: 1287,
        };
        let mon = sample_monitor_150();

        // At 150% DPI & 70% zoom, 960x540 pt slide => exact physical size 1344x756 px.
        // Case A: WPS returns 96-DPI logical coords (281, 200, 896, 504) -> converted ONCE to (422, 300, 1344, 756).
        let wps_logical_json = r#"{
            "progId": "KWPP.Application",
            "slideIndex": 2,
            "slideCount": 5,
            "slidePtW": 960.0,
            "slidePtH": 540.0,
            "zoomPct": 70,
            "scrollX": 281,
            "scrollY": 200,
            "rawSlideRect": { "x": 281, "y": 200, "w": 896, "h": 504 },
            "shapes": [{
                "shapeId": 11,
                "shapeName": "TiltedCard",
                "shapeType": "AutoShape",
                "text": "倾斜卡片",
                "zOrder": 100000,
                "ptLeft": 240.0,
                "ptTop": 135.0,
                "ptWidth": 480.0,
                "ptHeight": 270.0,
                "rotationDeg": 30.0
            }]
        }"#;
        let snap_a = parse_and_project_snapshot_json(
            wps_logical_json,
            PptHostApp::WpsPresentation,
            7001,
            win_150,
            Some(canvas_150),
            1.5,
            None,
            Some(&mon),
        )
        .expect("logical WPS snapshot");
        assert_eq!(
            snap_a.slide_rect,
            ScreenRect {
                x: 422,
                y: 300,
                w: 1344,
                h: 756
            }
        );

        // Case B: Office 365 returns already-physical coords (422, 300, 1344, 756) -> stays (422, 300, 1344, 756) with ZERO double scaling!
        let o365_phys_json = wps_logical_json
            .replace("KWPP.Application", "PowerPoint.Application")
            .replace(
                r#"{ "x": 281, "y": 200, "w": 896, "h": 504 }"#,
                r#"{ "x": 422, "y": 300, "w": 1344, "h": 756 }"#,
            );
        let snap_b = parse_and_project_snapshot_json(
            &o365_phys_json,
            PptHostApp::PowerPoint,
            7002,
            win_150,
            Some(canvas_150),
            1.5,
            Some(ScreenRect {
                x: 633,
                y: 450,
                w: 2016,
                h: 1134,
            }),
            Some(&mon),
        )
        .expect("physical O365 snapshot");
        assert_eq!(snap_b.slide_rect, snap_a.slide_rect);
        assert_eq!(snap_b.display_name, "PPT·第2页");

        // Verify RotatedRect output and exact center/dimensions/angle in physical px:
        // Slide=(422, 300, 1344x756), shape=(240..720 pt, 135..405 pt) -> center at slide midpoint (422+672, 300+378) = (1094, 678), size = 672x378
        let tilted = &snap_b.shapes[0];
        match tilted.geometry {
            CapturedGeometry::RotatedRect {
                cx,
                cy,
                w,
                h,
                angle_deg,
            } => {
                assert!((cx - 1094.0).abs() <= 1.0, "cx={cx}");
                assert!((cy - 678.0).abs() <= 1.0, "cy={cy}");
                assert!((w - 672.0).abs() <= 1.0, "w={w}");
                assert!((h - 378.0).abs() <= 1.0, "h={h}");
                assert!((angle_deg - 30.0).abs() <= 0.01, "angle_deg={angle_deg}");
            }
            ref other => panic!("expected CapturedGeometry::RotatedRect, got {other:?}"),
        }

        // Thin line at 150% DPI must get >= 6dip = 9px hit band!
        let (line_rc, line_geom, is_line) = project_ppt_shape_geometry(
            snap_b.slide_rect,
            960.0,
            540.0,
            100.0,
            200.0,
            300.0,
            0.0,
            0.0,
            false,
            false,
            false,
            1.5,
        )
        .expect("thin line projected");
        assert!(is_line);
        assert!(line_rc.h >= 9, "6dip at 150% DPI must be >= 9px, got {}", line_rc.h);
        assert!(matches!(line_geom, CapturedGeometry::Polyline { .. }));
    }

    #[test]
    fn cache_key_tracks_all_seven_fields_and_invalidation_closure_clears_target_or_all() {
        let win_a = ScreenRect {
            x: 100,
            y: 50,
            w: 1600,
            h: 900,
        };
        let mk_snap = |hwnd: isize, slide: i32, zoom: i32, sx: i32, sy: i32| PptSlideSnapshot {
            cache_key: PptCacheKey {
                hwnd,
                win_rect: (win_a.x, win_a.y, win_a.w, win_a.h),
                dpi_milli: 1250,
                slide_index: slide,
                zoom_pct: zoom,
                scroll_x: sx,
                scroll_y: sy,
            },
            host_app: PptHostApp::PowerPoint,
            prog_id: "PowerPoint.Application".to_string(),
            full_name: r"D:\a.pptx".to_string(),
            pres_name: "a.pptx".to_string(),
            slide_index: slide,
            slide_count: 10,
            slide_pt_w: 960.0,
            slide_pt_h: 540.0,
            slide_rect: ScreenRect {
                x: 300,
                y: 200,
                w: 1000,
                h: 562,
            },
            slide_rect_estimated: false,
            notes_text: String::new(),
            thumbnail_slides: vec![slide],
            active_pane_type: 1,
            is_slide_show: false,
            display_name: format_ppt_display_name(PptHostApp::PowerPoint, slide),
            shapes: Vec::new(),
        };

        let s1 = mk_snap(51001, 4, 80, 300, 200);
        let s2 = mk_snap(51002, 1, 100, 320, 210);
        assert_ne!(
            s1.cache_key.view_token(),
            mk_snap(51001, 5, 80, 300, 200).cache_key.view_token(),
            "slide_index change must change view_token"
        );
        assert_ne!(
            s1.cache_key.view_token(),
            mk_snap(51001, 4, 90, 300, 200).cache_key.view_token(),
            "zoom_pct change must change view_token"
        );
        assert_ne!(
            s1.cache_key.view_token(),
            mk_snap(51001, 4, 80, 305, 200).cache_key.view_token(),
            "scroll_x change must change view_token"
        );
        assert_ne!(
            s1.cache_key.view_token(),
            mk_snap(51001, 4, 80, 300, 220).cache_key.view_token(),
            "scroll_y change must change view_token"
        );

        store_ppt_snapshot_in_cache(s1.clone());
        store_ppt_snapshot_in_cache(s2.clone());

        // Exact window/dpi match hits cache; DPI or win_rect mismatch misses!
        assert!(cached_ppt_slide_snapshot(51001, win_a, 1.25).is_some());
        assert!(cached_ppt_slide_snapshot(51001, win_a, 1.50).is_none());
        assert!(cached_ppt_slide_snapshot(
            51001,
            ScreenRect {
                x: 101,
                ..win_a
            },
            1.25
        )
        .is_none());

        // Per-HWND invalidation clears only 51001, leaving 51002 intact!
        invalidate_ppt_cache_for_hwnd(51001);
        assert!(cached_ppt_slide_snapshot(51001, win_a, 1.25).is_none());
        assert!(cached_ppt_slide_snapshot(51002, win_a, 1.25).is_some());

        // Global invalidation (called by scout::on_scroll_invalidate) clears all HWNDs!
        invalidate_ppt_cache_all();
        assert!(cached_ppt_slide_snapshot(51002, win_a, 1.25).is_none());
    }

    #[test]
    fn rotated_rect_hit_test_and_secondary_monitor_single_pass_dpi_work_accurately() {
        let secondary_mon = MonitorSpace {
            index: 1,
            is_primary: false,
            origin_x: 1920,
            origin_y: 0,
            width_px: 2560,
            height_px: 1440,
            dpi_scale: 1.25,
        };
        let win_sec = ScreenRect {
            x: 1920,
            y: 0,
            w: 2560,
            h: 1400,
        };
        // At 125% DPI & 100% zoom, 960x540 pt -> 960*(96/72)*1.25 = 1600x900 physical px.
        // Logical monitor-relative coords: x=200, y=100, w=1280, h=720 -> single pass maps to
        // x=1920+250=2170, y=125, w=1600, h=900!
        let json = r#"{
            "progId": "PowerPoint.Application",
            "slideIndex": 3,
            "slideCount": 8,
            "slidePtW": 960.0,
            "slidePtH": 540.0,
            "zoomPct": 100,
            "scrollX": 200,
            "scrollY": 100,
            "rawSlideRect": { "x": 200, "y": 100, "w": 1280, "h": 720 },
            "shapes": [{
                "shapeId": 77,
                "shapeName": "DiagonalBar",
                "shapeType": "AutoShape",
                "text": "斜条",
                "zOrder": 100000,
                "ptLeft": 360.0,
                "ptTop": 240.0,
                "ptWidth": 240.0,
                "ptHeight": 30.0,
                "rotationDeg": 45.0
            }]
        }"#;

        let snap = parse_and_project_snapshot_json(
            json,
            PptHostApp::PowerPoint,
            88001,
            win_sec,
            None,
            1.25,
            None,
            Some(&secondary_mon),
        )
        .expect("secondary monitor snapshot");
        assert_eq!(
            snap.slide_rect,
            ScreenRect {
                x: 2170,
                y: 125,
                w: 1600,
                h: 900
            }
        );
        let bar = &snap.shapes[0];
        let (cx, cy) = match bar.geometry {
            CapturedGeometry::RotatedRect {
                cx,
                cy,
                w,
                h,
                angle_deg,
            } => {
                assert!((w - 400.0).abs() <= 1.0, "w={w}");
                assert!((h - 50.0).abs() <= 1.0, "h={h}");
                assert!((angle_deg - 45.0).abs() <= 0.01);
                (cx.round() as i32, cy.round() as i32)
            }
            ref other => panic!("expected RotatedRect, got {other:?}"),
        };

        // Center of rotated bar hits; AABB top-right empty corner (+120, -120 from center) misses!
        assert!(matches!(
            hit_test_snapshot_at(&snap, cx, cy, 1.25),
            PptHoverLookup::Hit(h) if h.shape_id == 77
        ));
        assert!(matches!(
            hit_test_snapshot_at(&snap, cx + 120, cy - 120, 1.25),
            PptHoverLookup::InsideSlideEmpty { .. }
        ));
    }

    #[test]
    fn generated_ps51_script_executes_against_mock_com_with_rpc_retry_reverse_zorder_groups_tables_and_lines() {
        let script = build_ppt_snapshot_com_script("wpp.exe", 0, None)
            .expect("script builds for wpp.exe");
        let expected_tok_script = build_ppt_snapshot_com_script("wpp.exe", 0, Some("4:75:300:200"))
            .expect("unchanged token script builds");

        // Validate syntax via PS 5.1 AST parser AND run end-to-end against a mock COM Application
        // preloaded into `$global:ATP_COM_CACHE` (proving zero syntax errors, RPC_E_CALL_REJECTED
        // retry, reverse Z-order 160-shape foreground preservation, recursive GroupItems without
        // ratio>=0.85, Table cells, SmartArt.AllNodes, Chart series, Height=0 thin line, NotesPage,
        // and unchanged view-token fast path).
        let encoded_main =
            base64::Engine::encode(&base64::engine::general_purpose::STANDARD, script.as_bytes());
        let encoded_unchanged = base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            expected_tok_script.as_bytes(),
        );

        let harness = format!(
            r#"
$mainCode = [System.Text.Encoding]::UTF8.GetString([System.Convert]::FromBase64String('{encoded_main}'))
$unchCode = [System.Text.Encoding]::UTF8.GetString([System.Convert]::FromBase64String('{encoded_unchanged}'))

$tokens = $null; $errs = $null
[void][System.Management.Automation.Language.Parser]::ParseInput($mainCode, [ref]$tokens, [ref]$errs)
if ($errs.Count -gt 0) {{ throw ("AST parse error: " + $errs[0].Message) }}

function New-Collection($arr) {{
  $c = [pscustomobject]@{{ _arr = @($arr); Count = $arr.Count }}
  $c | Add-Member -MemberType ScriptMethod -Name Item -Value {{ param([int]$idx) $this._arr[$idx - 1] }}
  return $c
}}

function New-TextFrame($t) {{
  [pscustomobject]@{{
    HasText = (-not [string]::IsNullOrWhiteSpace($t))
    TextRange = [pscustomobject]@{{ Text = $t; Font = [pscustomobject]@{{ Name = '微软雅黑'; Size = 18.0 }} }}
  }}
}}

function New-MockShape($id, $name, $type, $l, $t, $w, $h, $txt, $rot = 0.0) {{
  [pscustomobject]@{{
    Id = $id; Name = $name; Type = $type; Visible = -1;
    Left = [double]$l; Top = [double]$t; Width = [double]$w; Height = [double]$h;
    Rotation = [double]$rot; Connector = 0; HorizontalFlip = 0; VerticalFlip = 0;
    HasTextFrame = (-not [string]::IsNullOrWhiteSpace($txt));
    TextFrame = (New-TextFrame $txt);
    HasTextFrame2 = $false; HasTable = $false; HasSmartArt = $false; HasChart = $false;
    Fill = [pscustomobject]@{{ Visible = 0; Type = 0 }}
  }}
}}

# Build 162 bottommost shapes + nested 3-level group (ratio << 0.85) + Table + SmartArt + Chart + Height=0 Line + topmost badge
$shapeList = New-Object System.Collections.Generic.List[object]
for ($k = 1; $k -le 158; $k++) {{
  $shapeList.Add((New-MockShape $k ("BgDecor_" + $k) 1 10 10 20 20 ''))
}}
$leafDeep = New-MockShape 501 'DeepLeaf' 17 120 90 140 50 '深层嵌套字' 15.0
$innerGrp = [pscustomobject]@{{ Id = 502; Name = 'InnerGrp'; Type = 6; Visible = -1; GroupItems = (New-Collection @($leafDeep)) }}
$outerGrp = [pscustomobject]@{{ Id = 503; Name = 'OuterGrp'; Type = 6; Visible = -1; GroupItems = (New-Collection @($innerGrp)) }}
$shapeList.Add($outerGrp)

$thinLine = New-MockShape 504 'Hairline' 9 100 220 320 0 '' 0.0
$shapeList.Add($thinLine)

$tblObj = [pscustomobject]@{{
  Rows = (New-Collection @([pscustomobject]@{{ Height = 50.0 }}, [pscustomobject]@{{ Height = 50.0 }}))
  Columns = (New-Collection @([pscustomobject]@{{ Width = 120.0 }}, [pscustomobject]@{{ Width = 120.0 }}))
}}
$tblObj | Add-Member -MemberType ScriptMethod -Name Cell -Value {{
  param([int]$r, [int]$c)
  [pscustomobject]@{{ Shape = (New-MockShape (600 + $r * 10 + $c) "C$r$c" 1 0 0 10 10 "R${{r}}C${{c}}") }}
}}
$tblShape = New-MockShape 505 'DataTbl' 19 100 260 240 100 '' 0.0
$tblShape.HasTable = $true
$tblShape | Add-Member -NotePropertyName Table -NotePropertyValue $tblObj
$shapeList.Add($tblShape)

$saShape = New-MockShape 506 'ProcessSA' 24 420 260 200 100 '' 0.0
$saShape.HasSmartArt = $true
$saShape | Add-Member -NotePropertyName SmartArt -NotePropertyValue ([pscustomobject]@{{
  AllNodes = (New-Collection @(
    [pscustomobject]@{{ Level = 1; TextFrame2 = (New-TextFrame '步骤A') }},
    [pscustomobject]@{{ Level = 2; TextFrame2 = (New-TextFrame '步骤B') }}
  ))
}})
$shapeList.Add($saShape)

$chObj = [pscustomobject]@{{
  HasTitle = $true
  ChartTitle = [pscustomobject]@{{ Text = '营收对比' }}
  ChartType = 51
}}
$chObj | Add-Member -MemberType ScriptMethod -Name SeriesCollection -Value {{
  New-Collection @([pscustomobject]@{{ Name = 'Q4'; Formula = '=SERIES(Sheet1!$B$1,,Sheet1!$B$2:$B$5,1)' }})
}}
$chShape = New-MockShape 507 'SalesChart' 3 660 260 200 120 '' 0.0
$chShape.HasChart = $true
$chShape | Add-Member -NotePropertyName Chart -NotePropertyValue $chObj
$shapeList.Add($chShape)

$topFg = New-MockShape 999 'TopMostFg' 17 50 40 180 48 '最顶层标题' 0.0
$shapeList.Add($topFg)

$notesBody = New-MockShape 801 'Notes Placeholder' 14 0 0 100 100 '这是演讲者备注' 0.0
$notesBody | Add-Member -NotePropertyName PlaceholderFormat -NotePropertyValue ([pscustomobject]@{{ Type = 2 }})
$slide = [pscustomobject]@{{
  SlideIndex = 4
  DisplayMasterShapes = 0
  Shapes = (New-Collection $shapeList.ToArray())
  NotesPage = [pscustomobject]@{{ Shapes = (New-Collection @($notesBody)) }}
}}

$global:__rpcTries = 0
$view = [pscustomobject]@{{ Zoom = 75.0 }}
$view | Add-Member -MemberType ScriptProperty -Name Slide -Value {{
  $global:__rpcTries++
  if ($global:__rpcTries -eq 1) {{
    throw (New-Object System.Runtime.InteropServices.COMException('RPC_E_CALL_REJECTED', -2147418111))
  }}
  $slide
}}

$pres = [pscustomobject]@{{
  FullName = 'D:\decks\demo.pptx'
  Name = 'demo.pptx'
  Slides = (New-Collection @($slide, $slide, $slide, $slide))
  PageSetup = [pscustomobject]@{{ SlideWidth = 960.0; SlideHeight = 540.0 }}
}}

$win = [pscustomobject]@{{
  HWND = 0
  View = $view
  Presentation = $pres
  ActivePane = [pscustomobject]@{{ ViewType = 1 }}
  Selection = [pscustomobject]@{{ Type = 0; SlideRange = (New-Collection @($slide)) }}
}}
$win | Add-Member -MemberType ScriptMethod -Name PointsToScreenPixelsX -Value {{ param([double]$pt) 300.0 + $pt }}
$win | Add-Member -MemberType ScriptMethod -Name PointsToScreenPixelsY -Value {{ param([double]$pt) 200.0 + $pt }}

$mockApp = [pscustomobject]@{{
  Presentations = (New-Collection @($pres))
  ActivePresentation = $pres
  ActiveWindow = $win
  Windows = (New-Collection @($win))
}}

$global:ATP_CACHE_KEY = 'ppt:KWPP.Application:mock'
$global:ATP_COM_CACHE = @{{ 'ppt:KWPP.Application:mock' = @{{ app = $mockApp; progId = 'KWPP.Application' }} }}

$json1 = . ([ScriptBlock]::Create($mainCode))
$json2 = . ([ScriptBlock]::Create($unchCode))
ConvertTo-Json -InputObject @{{ full = $json1; unchanged = $json2; rpcTries = $global:__rpcTries }} -Compress -Depth 3
"#
        );

        let raw_out = crate::broker::execute_ps51_local(&harness, 8000)
            .expect("PS 5.1 mock COM harness should succeed");
        let env: serde_json::Value =
            serde_json::from_str(raw_out.trim()).expect("harness JSON valid");

        // Verify RPC_E_CALL_REJECTED triggered retry and succeeded!
        assert!(
            env["rpcTries"].as_i64().unwrap_or(0) >= 2,
            "expected RPC retry count >= 2, got {}",
            env["rpcTries"]
        );

        // Verify unchanged view-token fast path returned {"unchanged":true}
        let unch_str = env["unchanged"].as_str().unwrap_or("");
        let unch_val: serde_json::Value =
            serde_json::from_str(unch_str).expect("unchanged JSON valid");
        assert_eq!(unch_val["unchanged"], true);

        // Parse the REAL PS 5.1 output through Rust single-pass projection!
        let full_str = env["full"].as_str().expect("full JSON string");
        let win_rect = ScreenRect {
            x: 0,
            y: 0,
            w: 1920,
            h: 1080,
        };
        let snap = parse_and_project_snapshot_json(
            full_str,
            PptHostApp::WpsPresentation,
            4242,
            win_rect,
            None,
            1.0,
            None,
            None,
        )
        .expect("real PS 5.1 snapshot JSON should parse and project cleanly");

        assert_eq!(snap.display_name, "WPS演示·第4页");
        assert_eq!(snap.notes_text, "这是演讲者备注");
        assert_eq!(snap.shapes.len(), PPT_MAX_SHAPES_PER_SLIDE);

        // Reverse Z-order under 160 cap: TopMostFg (999) MUST be first, buried BgDecor_1 (1) truncated!
        assert_eq!(snap.shapes[0].shape_id, 999);
        assert!(
            !snap.shapes.iter().any(|s| s.shape_id == 1),
            "bottommost shape 1 should be truncated before topmost shapes"
        );

        // Recursive GroupItems (depth 2, ratio << 0.85) + RotatedRect
        let deep = snap
            .shapes
            .iter()
            .find(|s| s.shape_id == 501)
            .expect("DeepLeaf expanded recursively");
        assert_eq!(deep.group_depth, 2);
        assert_eq!(deep.group_path, vec!["OuterGrp", "InnerGrp"]);
        assert!(matches!(
            deep.geometry,
            CapturedGeometry::RotatedRect { angle_deg, .. } if (angle_deg - 15.0).abs() < 0.1
        ));

        // Height=0 thin line preserved with Polyline + >=6dip band
        let line = snap
            .shapes
            .iter()
            .find(|s| s.shape_id == 504)
            .expect("Height=0 Hairline preserved");
        assert!(line.is_line);
        assert!(line.rect.h >= 6);
        assert!(matches!(line.geometry, CapturedGeometry::Polyline { .. }));

        // Table decomposed to 4 cells
        let tbl = snap
            .shapes
            .iter()
            .find(|s| s.shape_id == 505)
            .expect("DataTbl present");
        assert_eq!(tbl.table_cells.len(), 4);
        assert!(tbl
            .table_cells
            .iter()
            .any(|c| c.row == 2 && c.col == 2 && c.text == "R2C2"));

        // SmartArt & Chart
        let sa = snap
            .shapes
            .iter()
            .find(|s| s.shape_id == 506)
            .expect("SmartArt present");
        assert_eq!(sa.smart_art_nodes.len(), 2);
        let ch = snap
            .shapes
            .iter()
            .find(|s| s.shape_id == 507)
            .expect("Chart present");
        assert_eq!(ch.chart_info.as_ref().unwrap().title, "营收对比");
    }

    #[test]
    fn thumbnail_pane_left_shrunk_slide_rect_is_detected_corrected_and_never_locks_outside_chrome() {
        let win = ScreenRect {
            x: 0,
            y: 0,
            w: 2560,
            h: 1380,
        };
        let mdi_canvas = ScreenRect {
            x: 0,
            y: 185,
            w: 2069,
            h: 1124,
        };
        let dirty_json = r#"{
            "progId": "KWPP.Application",
            "slideIndex": 3,
            "slideCount": 22,
            "slidePtW": 960.0,
            "slidePtH": 540.0,
            "zoomPct": 103,
            "scrollX": 1,
            "scrollY": 245,
            "rawSlideRect": { "x": 1, "y": 245, "w": 1057, "h": 595 },
            "activePaneType": 11,
            "measuredPaneType": 11,
            "splitHorizontal": 17.6,
            "splitVertical": 92.0,
            "shapes": [{
                "shapeId": 12,
                "shapeName": "Rounded Rectangle 11",
                "shapeType": "AutoShape",
                "text": "不开行车，照样可能成为受害者！",
                "zOrder": 100000,
                "ptLeft": 504.0,
                "ptTop": 342.0,
                "ptWidth": 385.2,
                "ptHeight": 116.6
            }]
        }"#;

        // 1. Without prev_trusted_slide_rect (cold thumbnail switch): rejects (1,245,1057,595),
        //    reconstructs centered slide rect inside the right-of-split slide pane, and marks estimated!
        let snap_cold = parse_and_project_snapshot_json_with_prev(
            dirty_json,
            PptHostApp::WpsPresentation,
            71278,
            win,
            Some(mdi_canvas),
            1.25,
            None,
            None,
            None,
        )
        .expect("cold thumbnail switch snapshot");
        assert!(snap_cold.slide_rect_estimated);
        assert!(
            snap_cold.slide_rect.x >= 350,
            "reconstructed slide_rect must clear left thumbnail strip, got {:?}",
            snap_cold.slide_rect
        );
        assert!(
            snap_cold.slide_rect.w >= 1500,
            "reconstructed slide_rect must not remain shrunk, got {:?}",
            snap_cold.slide_rect
        );

        // Estimated snapshots NEVER lock out clicks as OutsideSlideChrome via cache!
        invalidate_ppt_cache_for_hwnd(71278);
        store_ppt_snapshot_in_cache(snap_cold.clone());
        assert!(!is_point_outside_cached_ppt_slide(
            HWND(71278 as *mut std::ffi::c_void),
            win,
            1.25,
            1548,
            940
        ));

        // 2. Even without splitHorizontal, far-left shrunk WPS rect is caught & recovered cleanly.
        let dirty_no_split = dirty_json.replace(r#""splitHorizontal": 17.6,"#, "");
        let snap_no_split = parse_and_project_snapshot_json_with_prev(
            &dirty_no_split,
            PptHostApp::WpsPresentation,
            71279,
            win,
            Some(mdi_canvas),
            1.25,
            None,
            None,
            None,
        )
        .expect("cold no-split dirty snapshot");
        assert!(snap_no_split.slide_rect_estimated);
        assert!(snap_no_split.slide_rect.x >= 350);
        assert!(snap_no_split.slide_rect.w >= 1500);

        // 3. With prev_trusted_slide_rect=(387,270,1648,927), dirty rect falls back to exact trusted rect
        //    so clicking (1548, 940) hits shape 12 ("不开行车，照样可能成为受害者！")!
        let trusted = ScreenRect {
            x: 387,
            y: 270,
            w: 1648,
            h: 927,
        };
        let snap_prev = parse_and_project_snapshot_json_with_prev(
            dirty_json,
            PptHostApp::WpsPresentation,
            71278,
            win,
            Some(mdi_canvas),
            1.25,
            None,
            None,
            Some(trusted),
        )
        .expect("prev-trusted fallback snapshot");
        assert!(snap_prev.slide_rect_estimated);
        assert_eq!(snap_prev.slide_rect, trusted);
        match hit_test_snapshot_at(&snap_prev, 1548, 940, 1.25) {
            PptHoverLookup::Hit(h) => {
                assert_eq!(h.shape_id, 12);
                assert!(h.label.contains("不开行车"));
            }
            other => panic!("expected hit on Rounded Rectangle 11 at (1548, 940), got {other:?}"),
        }
        invalidate_ppt_cache_for_hwnd(71278);
    }

    #[test]
    fn generated_ps51_script_activates_slide_pane_temporarily_and_restores_thumbnail_pane() {
        let script = build_ppt_snapshot_com_script("wps.exe", 0, None)
            .expect("script builds for wps.exe");
        let encoded_main =
            base64::Engine::encode(&base64::engine::general_purpose::STANDARD, script.as_bytes());

        let harness = format!(
            r#"
$mainCode = [System.Text.Encoding]::UTF8.GetString([System.Convert]::FromBase64String('{encoded_main}'))
$tokens = $null; $errs = $null
[void][System.Management.Automation.Language.Parser]::ParseInput($mainCode, [ref]$tokens, [ref]$errs)
if ($errs.Count -gt 0) {{ throw ("AST parse error: " + $errs[0].Message) }}

function New-Collection($arr) {{
  $c = [pscustomobject]@{{ _arr = @($arr); Count = $arr.Count }}
  $c | Add-Member -MemberType ScriptMethod -Name Item -Value {{ param([int]$idx) $this._arr[$idx - 1] }}
  return $c
}}

$shape = [pscustomobject]@{{
  Id = 12; Name = 'Rounded Rectangle 11'; Type = 1; Visible = -1;
  Left = 504.0; Top = 342.0; Width = 385.2; Height = 116.6;
  Rotation = 0.0; Connector = 0; HorizontalFlip = 0; VerticalFlip = 0;
  HasTextFrame = $true;
  TextFrame = [pscustomobject]@{{ HasText = $true; TextRange = [pscustomobject]@{{ Text = '不开行车'; Font = [pscustomobject]@{{ Name = '思源黑体'; Size = 20.0 }} }} }}
  HasTextFrame2 = $false; HasTable = $false; HasSmartArt = $false; HasChart = $false;
  Fill = [pscustomobject]@{{ Visible = 0; Type = 0 }}
}}
$slide = [pscustomobject]@{{
  SlideIndex = 3; DisplayMasterShapes = 0;
  Shapes = (New-Collection @($shape));
  NotesPage = [pscustomobject]@{{ Shapes = (New-Collection @()) }}
}}
$pres = [pscustomobject]@{{
  FullName = 'C:\demo\deck.pptx'; Name = 'deck.pptx';
  Slides = (New-Collection @($slide, $slide, $slide));
  PageSetup = [pscustomobject]@{{ SlideWidth = 960.0; SlideHeight = 540.0 }}
}}

$state = @{{ activePane = 11; activateCalls = @() }}
$thumbPane = [pscustomobject]@{{ ViewType = 11 }}
$thumbPane | Add-Member -MemberType ScriptMethod -Name Activate -Value {{
  $state.activePane = 11
  $state.activateCalls += 11
  $win.ActivePane = $thumbPane
  $view.Zoom = 66.0
}}
$slidePane = [pscustomobject]@{{ ViewType = 1 }}
$slidePane | Add-Member -MemberType ScriptMethod -Name Activate -Value {{
  $state.activePane = 1
  $state.activateCalls += 1
  $win.ActivePane = $slidePane
  $view.Zoom = 103.0
}}

$view = [pscustomobject]@{{ Zoom = 66.0; Slide = $slide }}
$win = [pscustomobject]@{{
  HWND = 0; ViewType = 9; SplitHorizontal = 17.6; SplitVertical = 92.0;
  View = $view; Presentation = $pres;
  ActivePane = $thumbPane;
  Panes = (New-Collection @($thumbPane, $slidePane));
  Selection = [pscustomobject]@{{ Type = 0; SlideRange = (New-Collection @($slide)) }}
}}
$win | Add-Member -MemberType ScriptMethod -Name PointsToScreenPixelsX -Value {{
  param([double]$pt)
  if ($state.activePane -eq 1) {{ return 388.0 + $pt * 1.716666 }}
  return 1.0 + $pt * 1.101
}}
$win | Add-Member -MemberType ScriptMethod -Name PointsToScreenPixelsY -Value {{
  param([double]$pt)
  if ($state.activePane -eq 1) {{ return 281.0 + $pt * 1.716666 }}
  return 245.0 + $pt * 1.101
}}

$mockApp = [pscustomobject]@{{
  Presentations = (New-Collection @($pres));
  ActivePresentation = $pres; ActiveWindow = $win;
  Windows = (New-Collection @($win))
}}
$global:ATP_CACHE_KEY = 'ppt:KWPP.Application:pane-test'
$global:ATP_COM_CACHE = @{{ 'ppt:KWPP.Application:pane-test' = @{{ app = $mockApp; progId = 'KWPP.Application' }} }}

$json = . ([ScriptBlock]::Create($mainCode))
ConvertTo-Json -InputObject @{{ json = $json; finalPane = $state.activePane; calls = $state.activateCalls }} -Compress -Depth 3
"#
        );

        let raw_out = crate::broker::execute_ps51_local(&harness, 8000)
            .expect("PS 5.1 pane activation test should succeed");
        let env: serde_json::Value = serde_json::from_str(raw_out.trim()).expect("valid JSON");
        assert_eq!(env["finalPane"].as_i64(), Some(11), "must restore origPane=11");
        assert_eq!(
            env["calls"],
            serde_json::json!([1, 11]),
            "must activate SlidePane(1) then restore ThumbPane(11)"
        );

        let parsed: serde_json::Value =
            serde_json::from_str(env["json"].as_str().expect("inner json")).expect("payload json");
        assert_eq!(parsed["activePaneType"].as_i64(), Some(11));
        assert_eq!(parsed["measuredPaneType"].as_i64(), Some(1));
        assert_eq!(parsed["zoomPct"].as_i64(), Some(103));
        assert_eq!(parsed["rawSlideRect"]["x"].as_i64(), Some(388));
        assert!(parsed["rawSlideRect"]["w"].as_i64().unwrap_or(0) >= 1640);
        assert!((parsed["splitHorizontal"].as_f64().unwrap_or(0.0) - 17.6).abs() < 0.01);
        assert!((parsed["splitVertical"].as_f64().unwrap_or(0.0) - 92.0).abs() < 0.01);
    }
}
