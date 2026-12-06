//! Excel / WPS Spreadsheets COM adapter (Wave M4 slice `m4-word-excel`).
//!
//! Connects to `Excel.Application` (`excel.exe`) or `KET.Application` (`et.exe` / `wps.exe` /
//! `wpsoffice.exe`) exclusively through the medium-integrity persistent STA broker channel
//! (`BrokerClient::call_office_com`).
//!
//! Design invariants:
//! - **Floating objects first**: prior to worksheet cell fallback, hit-tests the active sheet's
//!   `ChartObjects` and `Shapes` (extracting chart title, chart type, `=SERIES(...)` formulas,
//!   parsed data-source ranges, shape text, and exact screen rectangle).
//! - **Strictly read-only**: zero selection-mutating COM calls anywhere in scripts (never modifies
//!   active cell/selection or triggers dirty workbook state).
//! - **No `exit` in persistent STA scripts**: scripts wrap body in `& { ... }` and use `return` so
//!   the shared PowerShell 5.1 STA host stays alive across requests.
//! - **Built-in `RPC_E_CALL_REJECTED` (0x80010001) retry** for active cell-editing / busy states.
//! - **Refined prefix-free `display_name`**: e.g. `Sheet1!E3:E8` (no `表格:` prefix) or chart/shape
//!   name, paired with `CapturedGeometry::Rect`.

use crate::broker::{BrokerClient, ComScriptReq};
use crate::captures::ScreenRect;
use crate::pick::adapters::office::{
    format_live_edit_guidance, map_office_rect_to_physical, validate_office_rect_against_anchors,
};
use crate::pick::adapters::{AdapterContext, AdapterOutput};
use crate::pick::grounding::{dpi_scale_for_point, sanitize_dpi_scale};
use crate::pick::types::CapturedGeometry;
use crate::window::dpi_scale_for_hwnd;
use serde::{Deserialize, Serialize};
use std::path::Path;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::UI::HiDpi::{
    LogicalToPhysicalPointForPerMonitorDPI, PhysicalToLogicalPointForPerMonitorDPI,
};
use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

const EXCEL_TAP_TIMEOUT_MS: u64 = 1800;
const EXCEL_RANGE_TIMEOUT_MS: u64 = 3200;

/// Returns `true` if `exe_name` belongs to WPS Spreadsheets (`et.exe` / `wps.exe` / `wpsoffice.exe`).
pub fn is_wps_excel_exe(exe_name: &str) -> bool {
    matches!(
        exe_name.trim().to_ascii_lowercase().as_str(),
        "et.exe" | "wps.exe" | "wpsoffice.exe"
    )
}

/// Returns `true` if `exe_name` belongs to Microsoft Excel (`excel.exe`).
pub fn is_ms_excel_exe(exe_name: &str) -> bool {
    exe_name.trim().eq_ignore_ascii_case("excel.exe")
}

/// Strictly maps process executable name to isolated COM ProgIDs to prevent cross-talk
/// when Microsoft Excel and WPS Spreadsheets are open simultaneously.
pub fn excel_com_prog_ids_for_exe(exe_name: &str) -> &'static [&'static str] {
    if is_ms_excel_exe(exe_name) {
        &["Excel.Application"]
    } else if is_wps_excel_exe(exe_name) {
        &["KET.Application", "Ket.Application"]
    } else {
        &["Excel.Application", "KET.Application", "Ket.Application"]
    }
}

/// Canonical cache key inside the persistent STA host `$global:ATP_COM_CACHE`.
pub fn excel_com_cache_key(exe_name: &str, target_pid: Option<u32>) -> String {
    let prog = excel_com_prog_ids_for_exe(exe_name)[0];
    format!("excel:{}:{}", prog, target_pid.unwrap_or(0))
}

/// Maps an Excel `XlChartType` integer constant to a human-readable bilingual chart type label.
pub fn excel_chart_type_name(chart_type_id: i32) -> &'static str {
    match chart_type_id {
        51 => "簇状柱形图 (ColumnClustered)",
        52 => "堆积柱形图 (ColumnStacked)",
        53 => "百分比堆积柱形图 (ColumnStacked100)",
        54 => "三维簇状柱形图 (3DColumnClustered)",
        57 => "簇状条形图 (BarClustered)",
        58 => "堆积条形图 (BarStacked)",
        59 => "百分比堆积条形图 (BarStacked100)",
        4 => "折线图 (Line)",
        65 => "带数据标记折线图 (LineMarkers)",
        63 => "堆积折线图 (LineStacked)",
        5 => "饼图 (Pie)",
        69 => "复合饼图 (PieOfPie)",
        -4120 => "圆环图 (Doughnut)",
        1 => "面积图 (Area)",
        76 => "堆积面积图 (AreaStacked)",
        -4169 => "散点图 (XYScatter)",
        72 => "平滑线散点图 (XYScatterSmooth)",
        74 => "直线散点图 (XYScatterLines)",
        15 => "气泡图 (Bubble)",
        -4151 => "雷达图 (Radar)",
        82 => "带数据标记雷达图 (RadarMarkers)",
        83 => "曲面图 (Surface)",
        88 => "股价图 (StockHLC)",
        117 => "树状图 (Treemap)",
        118 => "旭日图 (Sunburst)",
        119 => "直方图 (Histogram)",
        120 => "排列图 (Pareto)",
        121 => "箱形图 (Boxwhisker)",
        122 => "瀑布图 (Waterfall)",
        123 => "漏斗图 (Funnel)",
        -4111 => "组合图 (Combo)",
        _ => "图表 (Chart)",
    }
}

/// Formats a clean, sheetless, prefix-free cell or range `display_name` (e.g. `E3:E8` or `F7`).
/// Never emits mechanical prefixes like `表格:` or worksheet names (`Sheet1!`).
pub fn format_excel_cell_display_name(sheet: &str, address: &str) -> String {
    let clean_addr = address.trim().replace('$', "");
    let bare = clean_addr
        .rsplit_once('!')
        .map(|(_, rhs)| rhs.trim())
        .unwrap_or(clean_addr.as_str())
        .to_string();
    if !bare.is_empty() {
        return bare;
    }
    sheet.trim().to_string()
}

/// Formats a clean `display_name` for a floating Excel `ChartObject` or `Shape`.
/// Prefers chart title for charts, object name for shapes, falling back to first line of text or type.
pub fn format_excel_floating_display_name(
    kind: ExcelFloatingKind,
    object_name: &str,
    chart_title: &str,
    shape_text: &str,
    shape_type: &str,
) -> String {
    let clean = |s: &str| -> String {
        let one_line = s
            .replace(['\r', '\n'], " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let trimmed = one_line.trim();
        for prefix in ["表格:", "表格：", "图表:", "图表：", "图形:", "图形："] {
            if let Some(rest) = trimmed.strip_prefix(prefix) {
                let r = rest.trim();
                if !r.is_empty() {
                    return r.to_string();
                }
            }
        }
        trimmed.to_string()
    };

    match kind {
        ExcelFloatingKind::Chart => {
            let ct = clean(chart_title);
            if !ct.is_empty() {
                return ct;
            }
            let on = clean(object_name);
            if !on.is_empty() {
                return on;
            }
            "图表".to_string()
        }
        ExcelFloatingKind::Shape => {
            let on = clean(object_name);
            if !on.is_empty() {
                return on;
            }
            let first_line = shape_text
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .map(clean)
                .unwrap_or_default();
            if !first_line.is_empty() {
                return first_line;
            }
            let st = clean(shape_type);
            if !st.is_empty() {
                return st;
            }
            "浮动图形".to_string()
        }
    }
}

/// Parses an Excel chart `=SERIES(...)` formula and extracts clean data-source range references
/// (e.g. `=SERIES(Sheet1!$B$1,Sheet1!$A$2:$A$10,Sheet1!$B$2:$B$10,1)` ->
/// `["Sheet1!B1", "Sheet1!A2:A10", "Sheet1!B2:B10"]`).
pub fn extract_series_source_ranges(formula: &str) -> Vec<String> {
    let trimmed = formula.trim();
    let upper = trimmed.to_ascii_uppercase();
    let Some(open_idx) = upper.find("SERIES(") else {
        return Vec::new();
    };
    let rest = &trimmed[open_idx + "SERIES(".len()..];
    let inner = rest.strip_suffix(')').unwrap_or(rest);

    let args = split_top_level_csv(inner);
    let mut out = Vec::new();
    // Arguments 0 (series name ref), 1 (category X ref), 2 (values Y ref) may hold range references.
    for arg in args.into_iter().take(3) {
        let a = arg.trim();
        if a.is_empty() || a.starts_with('"') || a.starts_with('{') {
            continue;
        }
        if a.starts_with('(') && a.ends_with(')') && a.len() > 2 {
            for part in split_top_level_csv(&a[1..a.len() - 1]) {
                push_range_if_valid(&mut out, part.trim());
            }
        } else {
            push_range_if_valid(&mut out, a);
        }
    }
    out
}

fn push_range_if_valid(out: &mut Vec<String>, candidate: &str) {
    if candidate.is_empty() || candidate.starts_with('"') || candidate.starts_with('{') {
        return;
    }
    if candidate.contains('!') || looks_like_a1_ref(candidate) {
        let cleaned = candidate.replace('$', "");
        if !cleaned.is_empty() && !out.contains(&cleaned) {
            out.push(cleaned);
        }
    }
}

fn looks_like_a1_ref(s: &str) -> bool {
    let clean = s.replace('$', "");
    let Some(first) = clean.chars().next() else {
        return false;
    };
    first.is_ascii_alphabetic() && clean.chars().any(|c| c.is_ascii_digit())
}

fn split_top_level_csv(s: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut paren_depth: usize = 0;
    let mut brace_depth: usize = 0;

    for ch in s.chars() {
        match ch {
            '\'' if !in_double => {
                in_single = !in_single;
                cur.push(ch);
            }
            '"' if !in_single => {
                in_double = !in_double;
                cur.push(ch);
            }
            '(' if !in_single && !in_double => {
                paren_depth += 1;
                cur.push(ch);
            }
            ')' if !in_single && !in_double => {
                paren_depth = paren_depth.saturating_sub(1);
                cur.push(ch);
            }
            '{' if !in_single && !in_double => {
                brace_depth += 1;
                cur.push(ch);
            }
            '}' if !in_single && !in_double => {
                brace_depth = brace_depth.saturating_sub(1);
                cur.push(ch);
            }
            ',' if !in_single && !in_double && paren_depth == 0 && brace_depth == 0 => {
                parts.push(std::mem::take(&mut cur));
            }
            _ => cur.push(ch),
        }
    }
    if !cur.is_empty() || !parts.is_empty() {
        parts.push(cur);
    }
    parts
}

/// Kind of floating worksheet object hit above Excel / WPS cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExcelFloatingKind {
    Chart,
    Shape,
}

/// One data series inside an Excel floating chart.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExcelChartSeriesInfo {
    pub name: String,
    pub formula: String,
    pub source_ranges: Vec<String>,
}

/// Resolved floating `ChartObject` or `Shape` picked on an Excel / WPS worksheet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExcelFloatingObjectPick {
    pub prog_id: String,
    pub full_name: String,
    pub workbook_name: String,
    pub sheet: String,
    pub kind: ExcelFloatingKind,
    pub object_name: String,
    pub shape_id: i32,
    pub shape_type: String,
    pub chart_title: String,
    pub chart_type_id: Option<i32>,
    pub chart_type_name: String,
    pub series: Vec<ExcelChartSeriesInfo>,
    pub source_ranges: Vec<String>,
    pub text: String,
    pub z_order: i32,
    pub top_left_cell: String,
    pub bottom_right_cell: String,
    pub screen_rect: ScreenRect,
    pub display_name: String,
    pub geometry: CapturedGeometry,
    pub rect_method: String,
}

/// Resolved read-only worksheet cell or cell-range pick when no floating object was hit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExcelCellRangePick {
    pub prog_id: String,
    pub full_name: String,
    pub workbook_name: String,
    pub sheet: String,
    pub address: String,
    pub is_range: bool,
    pub rows: usize,
    pub cols: usize,
    pub display_text: String,
    pub value: String,
    pub formula: String,
    pub col_header: String,
    pub row_header: String,
    pub table_preview: String,
    pub formulas_preview: String,
    pub screen_rect: Option<ScreenRect>,
    pub rect_method: String,
    pub display_name: String,
    pub geometry: Option<CapturedGeometry>,
}

/// Unified result from `pick_excel_at` / `pick_excel_range` (floating object takes priority over cells).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "targetKind", rename_all = "snake_case")]
pub enum ExcelPickOutcome {
    Floating(ExcelFloatingObjectPick),
    CellOrRange(ExcelCellRangePick),
}

impl ExcelPickOutcome {
    pub fn display_name(&self) -> &str {
        match self {
            Self::Floating(f) => &f.display_name,
            Self::CellOrRange(c) => &c.display_name,
        }
    }

    pub fn geometry(&self) -> Option<&CapturedGeometry> {
        match self {
            Self::Floating(f) => Some(&f.geometry),
            Self::CellOrRange(c) => c.geometry.as_ref(),
        }
    }

    pub fn screen_rect(&self) -> Option<ScreenRect> {
        match self {
            Self::Floating(f) => Some(f.screen_rect),
            Self::CellOrRange(c) => c.screen_rect,
        }
    }
}

fn deserialize_vec_or_single<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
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
        serde_json::Value::Object(_) => Ok(serde_json::from_value::<T>(val).into_iter().collect()),
        _ => Ok(Vec::new()),
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawChartSeries {
    #[serde(default)]
    name: String,
    #[serde(default)]
    formula: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawFloatingObject {
    #[serde(default)]
    kind: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    shape_id: i32,
    #[serde(default)]
    shape_type: String,
    #[serde(default)]
    chart_title: String,
    #[serde(default)]
    chart_type_id: Option<i32>,
    #[serde(default, deserialize_with = "deserialize_vec_or_single")]
    series: Vec<RawChartSeries>,
    #[serde(default)]
    text: String,
    #[serde(default)]
    z_order: i32,
    #[serde(default)]
    left_pt: f64,
    #[serde(default)]
    top_pt: f64,
    #[serde(default)]
    width_pt: f64,
    #[serde(default)]
    height_pt: f64,
    #[serde(default)]
    p2s_rect: Option<ScreenRect>,
    #[serde(default)]
    origin_x: Option<f64>,
    #[serde(default)]
    origin_y: Option<f64>,
    #[serde(default)]
    vr_left_pt: Option<f64>,
    #[serde(default)]
    vr_top_pt: Option<f64>,
    #[serde(default)]
    vr_screen_x: Option<f64>,
    #[serde(default)]
    vr_screen_y: Option<f64>,
    #[serde(default)]
    direct_hit: bool,
    #[serde(default)]
    top_left_cell: String,
    #[serde(default)]
    bottom_right_cell: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawCellRange {
    #[serde(default)]
    address: String,
    #[serde(default)]
    is_range: bool,
    #[serde(default)]
    rows: usize,
    #[serde(default)]
    cols: usize,
    #[serde(default)]
    display_text: String,
    #[serde(default)]
    value: String,
    #[serde(default)]
    formula: String,
    #[serde(default)]
    col_header: String,
    #[serde(default)]
    row_header: String,
    #[serde(default)]
    table_preview: String,
    #[serde(default)]
    formulas_preview: String,
    #[serde(default)]
    screen_rect: Option<ScreenRect>,
    #[serde(default)]
    coord_space: String,
    #[serde(default)]
    rect_method: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawExcelPayload {
    #[serde(default)]
    prog_id: String,
    #[serde(default)]
    full_name: String,
    #[serde(default)]
    workbook_name: String,
    #[serde(default)]
    sheet: String,
    #[serde(default)]
    zoom_pct: f64,
    #[serde(default)]
    coord_space: String,
    #[serde(default, deserialize_with = "deserialize_vec_or_single")]
    floating_objects: Vec<RawFloatingObject>,
    #[serde(default)]
    cell: Option<RawCellRange>,
}

fn physical_to_window_logical(hwnd: HWND, x: i32, y: i32, dpi_scale: f64) -> (i32, i32) {
    if !hwnd.0.is_null() {
        let mut pt = POINT { x, y };
        let ok = unsafe { PhysicalToLogicalPointForPerMonitorDPI(Some(hwnd), &mut pt).as_bool() };
        if ok {
            return (pt.x, pt.y);
        }
    }
    let scale = sanitize_dpi_scale(dpi_scale);
    (
        ((x as f64) / scale).round() as i32,
        ((y as f64) / scale).round() as i32,
    )
}

fn scale_screen_rect(rect: ScreenRect, scale: f64) -> ScreenRect {
    let s = sanitize_dpi_scale(scale);
    ScreenRect {
        x: ((rect.x as f64) * s).round() as i32,
        y: ((rect.y as f64) * s).round() as i32,
        w: (((rect.w as f64) * s).round() as i32).max(8),
        h: (((rect.h as f64) * s).round() as i32).max(8),
    }
}

fn window_logical_rect_to_physical(hwnd: HWND, rect: ScreenRect, dpi_scale: f64) -> ScreenRect {
    if !hwnd.0.is_null() {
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
            return ScreenRect {
                x: tl.x,
                y: tl.y,
                w: (br.x - tl.x).max(8),
                h: (br.y - tl.y).max(8),
            };
        }
    }
    scale_screen_rect(rect, dpi_scale)
}

fn query_window_bounds_tuple(hwnd: HWND) -> (i32, i32, i32, i32) {
    let mut rc = RECT::default();
    if !hwnd.0.is_null() && unsafe { GetWindowRect(hwnd, &mut rc).is_ok() } && rc.right > rc.left {
        (rc.left, rc.top, rc.right, rc.bottom)
    } else {
        (-32000, -32000, 32000, 32000)
    }
}

fn query_window_rect_opt(hwnd: HWND) -> Option<ScreenRect> {
    if hwnd.0.is_null() {
        return None;
    }
    let mut rc = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rc).is_ok() } && rc.right > rc.left && rc.bottom > rc.top {
        Some(ScreenRect {
            x: rc.left,
            y: rc.top,
            w: rc.right - rc.left,
            h: rc.bottom - rc.top,
        })
    } else {
        None
    }
}

fn point_in_rect_tol(pt: (i32, i32), rect: ScreenRect, tol: i32) -> bool {
    pt.0 >= rect.x - tol
        && pt.0 <= rect.x + rect.w + tol
        && pt.1 >= rect.y - tol
        && pt.1 <= rect.y + rect.h + tol
}

fn rect_overlap_ratio(a: ScreenRect, b: ScreenRect) -> f64 {
    let ix1 = a.x.max(b.x);
    let iy1 = a.y.max(b.y);
    let ix2 = (a.x + a.w).min(b.x + b.w);
    let iy2 = (a.y + a.h).min(b.y + b.h);
    if ix2 <= ix1 || iy2 <= iy1 {
        return 0.0;
    }
    let inter = ((ix2 - ix1) as f64) * ((iy2 - iy1) as f64);
    let area_a = ((a.w.max(1) as f64) * (a.h.max(1) as f64)).max(1.0);
    (inter / area_a).clamp(0.0, 1.0)
}

/// Resolves a floating Excel `ChartObject` / `Shape` bounding box to physical screen pixels
/// using single Rust-side Per-Monitor DPI projection, supporting Excel 365 Per-Monitor DPI,
/// Excel 2016 96-DPI, and WPS Spreadsheets raw-points coordinates (including scrolled viewports).
fn resolve_floating_object_screen_rect(
    raw: &RawFloatingObject,
    root_hwnd: HWND,
    zoom_pct: f64,
    dpi_scale: f64,
    win_rect: Option<ScreenRect>,
    probe_pt: Option<(i32, i32)>,
) -> Option<(ScreenRect, &'static str)> {
    let scale = sanitize_dpi_scale(dpi_scale);
    let zoom = if zoom_pct.is_finite() && (10.0..=500.0).contains(&zoom_pct) {
        zoom_pct / 100.0
    } else {
        1.0
    };
    let pt_to_px_phys = (96.0 / 72.0) * scale * zoom;
    let expected_w = (raw.width_pt * pt_to_px_phys).max(6.0);
    let expected_h = (raw.height_pt * pt_to_px_phys).max(6.0);

    let mut cands: Vec<(ScreenRect, &'static str, f64)> = Vec::with_capacity(6);

    if let Some(p2s) = raw.p2s_rect {
        if p2s.w >= 4 && p2s.h >= 4 {
            cands.push((p2s, "p2s_direct", 0.0));
            if (scale - 1.0).abs() > 0.02 || !root_hwnd.0.is_null() {
                let mapped = window_logical_rect_to_physical(root_hwnd, p2s, scale);
                cands.push((mapped, "p2s_hwnd_dpi", 0.01));
                if (scale - 1.0).abs() > 0.02 {
                    cands.push((scale_screen_rect(p2s, scale), "p2s_div_dpi", 0.02));
                }
            }
            if let (Some(ox), Some(oy)) = (raw.origin_x, raw.origin_y) {
                if (scale - 1.0).abs() > 0.02 {
                    let rx = (ox + ((p2s.x as f64) - ox) * scale).round() as i32;
                    let ry = (oy + ((p2s.y as f64) - oy) * scale).round() as i32;
                    let rw = (((p2s.w as f64) * scale).round() as i32).max(6);
                    let rh = (((p2s.h as f64) * scale).round() as i32).max(6);
                    cands.push((
                        ScreenRect {
                            x: rx,
                            y: ry,
                            w: rw,
                            h: rh,
                        },
                        "p2s_origin_dpi",
                        0.03,
                    ));
                }
            }
        }
    }

    // Scroll-invariant visible-range anchor projection (handles WPS raw-points bug accurately).
    if let (Some(vr_l), Some(vr_t), Some(vr_sx), Some(vr_sy)) = (
        raw.vr_left_pt,
        raw.vr_top_pt,
        raw.vr_screen_x,
        raw.vr_screen_y,
    ) {
        if raw.width_pt > 0.5 && raw.height_pt > 0.5 {
            let w_px = expected_w.round().clamp(6.0, 4800.0) as i32;
            let h_px = expected_h.round().clamp(6.0, 3000.0) as i32;
            let x_phys = (vr_sx + (raw.left_pt - vr_l) * pt_to_px_phys).round() as i32;
            let y_phys = (vr_sy + (raw.top_pt - vr_t) * pt_to_px_phys).round() as i32;
            cands.push((
                ScreenRect {
                    x: x_phys,
                    y: y_phys,
                    w: w_px,
                    h: h_px,
                },
                "vr_anchor_phys",
                0.04,
            ));
            if (scale - 1.0).abs() > 0.02 {
                let x_scaled =
                    (vr_sx * scale + (raw.left_pt - vr_l) * pt_to_px_phys).round() as i32;
                let y_scaled =
                    (vr_sy * scale + (raw.top_pt - vr_t) * pt_to_px_phys).round() as i32;
                cands.push((
                    ScreenRect {
                        x: x_scaled,
                        y: y_scaled,
                        w: w_px,
                        h: h_px,
                    },
                    "vr_anchor_scaled_origin",
                    0.05,
                ));
            }
        }
    } else if let (Some(ox), Some(oy)) = (raw.origin_x, raw.origin_y) {
        if raw.width_pt > 0.5 && raw.height_pt > 0.5 {
            let w_px = expected_w.round().clamp(6.0, 4800.0) as i32;
            let h_px = expected_h.round().clamp(6.0, 3000.0) as i32;
            cands.push((
                ScreenRect {
                    x: (ox + raw.left_pt * pt_to_px_phys).round() as i32,
                    y: (oy + raw.top_pt * pt_to_px_phys).round() as i32,
                    w: w_px,
                    h: h_px,
                },
                "origin_pt_phys",
                0.05,
            ));
        }
    }

    let has_pt_dims = raw.width_pt > 1.0 && raw.height_pt > 1.0;
    let mut best: Option<(f64, ScreenRect, &'static str)> = None;

    for (cand, method, bias) in cands {
        if cand.w < 4 || cand.h < 4 || cand.w > 4800 || cand.h > 3000 {
            continue;
        }
        let mut score = bias;
        if has_pt_dims {
            let w_err = ((cand.w as f64) - expected_w).abs() / expected_w.max(1.0);
            let h_err = ((cand.h as f64) - expected_h).abs() / expected_h.max(1.0);
            score += (w_err + h_err) * 5.0;
        }
        if let Some(wr) = win_rect {
            let ov = rect_overlap_ratio(cand, wr);
            if ov < 0.20 {
                score += 10.0;
            } else {
                score += (1.0 - ov) * 2.0;
            }
        }
        if raw.direct_hit {
            if let Some(pt) = probe_pt {
                if point_in_rect_tol(pt, cand, 6) {
                    score -= 3.0;
                } else {
                    score += 4.0;
                }
            }
        }
        if best.is_none_or(|(bs, _, _)| score < bs) {
            best = Some((score, cand, method));
        }
    }

    best.map(|(_, r, m)| (r, m))
}

fn build_floating_pick(
    payload: &RawExcelPayload,
    raw: &RawFloatingObject,
    screen_rect: ScreenRect,
    rect_method: &'static str,
) -> ExcelFloatingObjectPick {
    let kind = if raw.kind.eq_ignore_ascii_case("chart") || raw.chart_type_id.is_some() {
        ExcelFloatingKind::Chart
    } else {
        ExcelFloatingKind::Shape
    };

    let mut series = Vec::with_capacity(raw.series.len());
    let mut all_source_ranges = Vec::new();
    for s in &raw.series {
        let ranges = extract_series_source_ranges(&s.formula);
        for r in &ranges {
            if !all_source_ranges.contains(r) {
                all_source_ranges.push(r.clone());
            }
        }
        series.push(ExcelChartSeriesInfo {
            name: s.name.trim().to_string(),
            formula: s.formula.trim().to_string(),
            source_ranges: ranges,
        });
    }

    let chart_type_name = raw
        .chart_type_id
        .map(|id| excel_chart_type_name(id).to_string())
        .unwrap_or_default();
    let clean_text = raw.text.replace('\r', "\n").trim().to_string();
    let display_name = format_excel_floating_display_name(
        kind,
        &raw.name,
        &raw.chart_title,
        &clean_text,
        &raw.shape_type,
    );

    ExcelFloatingObjectPick {
        prog_id: payload.prog_id.clone(),
        full_name: payload.full_name.clone(),
        workbook_name: payload.workbook_name.clone(),
        sheet: payload.sheet.clone(),
        kind,
        object_name: raw.name.trim().to_string(),
        shape_id: raw.shape_id,
        shape_type: raw.shape_type.trim().to_string(),
        chart_title: raw.chart_title.trim().to_string(),
        chart_type_id: raw.chart_type_id,
        chart_type_name,
        series,
        source_ranges: all_source_ranges,
        text: clean_text,
        z_order: raw.z_order,
        top_left_cell: raw.top_left_cell.trim().to_string(),
        bottom_right_cell: raw.bottom_right_cell.trim().to_string(),
        screen_rect,
        display_name,
        geometry: CapturedGeometry::Rect { rect: screen_rect },
        rect_method: rect_method.to_string(),
    }
}

fn build_cell_pick(
    payload: &RawExcelPayload,
    cell: &RawCellRange,
    root_hwnd: HWND,
    dpi_scale: f64,
    anchors: &[(i32, i32)],
    allow_single_anchor: bool,
) -> Option<ExcelCellRangePick> {
    let clean_addr = cell.address.trim().replace('$', "");
    if clean_addr.is_empty() {
        return None;
    }
    let scale = sanitize_dpi_scale(dpi_scale);
    let space = if !cell.coord_space.is_empty() {
        cell.coord_space.as_str()
    } else {
        payload.coord_space.as_str()
    };
    let screen_rect = cell.screen_rect.and_then(|raw_rect| {
        let phys = map_office_rect_to_physical(root_hwnd, raw_rect, space, scale);
        let tol = if anchors.len() > 1 { 12 } else { 10 };
        let strict = validate_office_rect_against_anchors(phys, anchors, tol);
        if strict.is_some() || !allow_single_anchor || anchors.len() <= 1 {
            strict
        } else {
            anchors
                .iter()
                .find_map(|&pt| validate_office_rect_against_anchors(phys, &[pt], tol))
        }
    });
    let display_name = format_excel_cell_display_name(&payload.sheet, &clean_addr);
    let rows = cell.rows.max(1);
    let cols = cell.cols.max(1);

    Some(ExcelCellRangePick {
        prog_id: payload.prog_id.clone(),
        full_name: payload.full_name.clone(),
        workbook_name: payload.workbook_name.clone(),
        sheet: payload.sheet.clone(),
        address: clean_addr,
        is_range: cell.is_range || rows > 1 || cols > 1,
        rows,
        cols,
        display_text: cell.display_text.clone(),
        value: cell.value.clone(),
        formula: cell.formula.clone(),
        col_header: cell.col_header.clone(),
        row_header: cell.row_header.clone(),
        table_preview: cell.table_preview.clone(),
        formulas_preview: cell.formulas_preview.clone(),
        screen_rect,
        rect_method: cell.rect_method.clone(),
        display_name,
        geometry: screen_rect.map(|rect| CapturedGeometry::Rect { rect }),
    })
}

/// Parses raw JSON from the Excel / WPS tap script.
/// Floating `ChartObjects` / `Shapes` ALWAYS take priority over underlying cells at `(x, y)`.
pub fn parse_excel_tap_json(
    raw_json: &str,
    root_hwnd: HWND,
    tap_pt: (i32, i32),
    win_rect: Option<ScreenRect>,
    dpi_scale: f64,
) -> Option<ExcelPickOutcome> {
    let trimmed = raw_json.trim();
    if trimmed.is_empty() {
        return None;
    }
    let payload: RawExcelPayload = serde_json::from_str(trimmed).ok()?;

    // Priority 1: Hit-test floating ChartObjects & Shapes before falling back to worksheet cells.
    let mut best_floating: Option<((u8, u8, i32, i64), ExcelFloatingObjectPick)> = None;
    for raw_obj in &payload.floating_objects {
        let Some((rect, method)) = resolve_floating_object_screen_rect(
            raw_obj,
            root_hwnd,
            payload.zoom_pct,
            dpi_scale,
            win_rect,
            Some(tap_pt),
        ) else {
            continue;
        };
        let hit = raw_obj.direct_hit || point_in_rect_tol(tap_pt, rect, 2);
        if !hit {
            continue;
        }
        let picked = build_floating_pick(&payload, raw_obj, rect, method);
        let area = (rect.w.max(1) as i64) * (rect.h.max(1) as i64);
        let direct_rank = u8::from(raw_obj.direct_hit);
        let chart_rank = u8::from(picked.kind == ExcelFloatingKind::Chart);
        // Higher direct_rank, higher chart_rank, higher z_order, smaller area wins.
        let key = (direct_rank, chart_rank, picked.z_order, -area);
        if best_floating.as_ref().is_none_or(|(bk, _)| key > *bk) {
            best_floating = Some((key, picked));
        }
    }
    if let Some((_, floating)) = best_floating {
        return Some(ExcelPickOutcome::Floating(floating));
    }

    // Priority 2: Underlying worksheet cell fallback.
    let cell = payload.cell.as_ref()?;
    build_cell_pick(&payload, cell, root_hwnd, dpi_scale, &[tap_pt], false)
        .map(ExcelPickOutcome::CellOrRange)
}

/// Parses raw JSON from the Excel / WPS range drag script.
/// If a floating chart/shape predominantly covers the drag box (or cell lookup failed over a chart),
/// returns the floating object; otherwise returns the read-only cell range with prefix-free `display_name`.
pub fn parse_excel_range_json(
    raw_json: &str,
    root_hwnd: HWND,
    p1: (i32, i32),
    p2: (i32, i32),
    win_rect: Option<ScreenRect>,
    dpi_scale: f64,
) -> Option<ExcelPickOutcome> {
    let trimmed = raw_json.trim();
    if trimmed.is_empty() {
        return None;
    }
    let payload: RawExcelPayload = serde_json::from_str(trimmed).ok()?;

    let drag_rect = ScreenRect {
        x: p1.0.min(p2.0),
        y: p1.1.min(p2.1),
        w: (p1.0 - p2.0).abs().max(4),
        h: (p1.1 - p2.1).abs().max(4),
    };
    let drag_center = (drag_rect.x + drag_rect.w / 2, drag_rect.y + drag_rect.h / 2);
    let has_valid_cell = payload
        .cell
        .as_ref()
        .is_some_and(|c| !c.address.trim().is_empty());

    // If user dragged inside/around a floating ChartObject/Shape (either >=65% enclosed inside the
    // floating object or no cell range was found underneath), prefer the floating object.
    let mut best_floating: Option<((u8, u8, i32, i64), ExcelFloatingObjectPick)> = None;
    for raw_obj in &payload.floating_objects {
        let Some((rect, method)) = resolve_floating_object_screen_rect(
            raw_obj,
            root_hwnd,
            payload.zoom_pct,
            dpi_scale,
            win_rect,
            Some(drag_center),
        ) else {
            continue;
        };
        let drag_in_obj = rect_overlap_ratio(drag_rect, rect);
        let obj_in_drag = rect_overlap_ratio(rect, drag_rect);
        let center_in_obj = point_in_rect_tol(drag_center, rect, 2);
        let matches_drag = (center_in_obj && drag_in_obj >= 0.65)
            || obj_in_drag >= 0.70
            || (!has_valid_cell && (drag_in_obj >= 0.35 || obj_in_drag >= 0.35));
        if !matches_drag {
            continue;
        }
        let picked = build_floating_pick(&payload, raw_obj, rect, method);
        let area = (rect.w.max(1) as i64) * (rect.h.max(1) as i64);
        let direct_rank = u8::from(raw_obj.direct_hit || obj_in_drag >= 0.70);
        let chart_rank = u8::from(picked.kind == ExcelFloatingKind::Chart);
        let key = (direct_rank, chart_rank, picked.z_order, -area);
        if best_floating.as_ref().is_none_or(|(bk, _)| key > *bk) {
            best_floating = Some((key, picked));
        }
    }
    if let Some((_, floating)) = best_floating {
        return Some(ExcelPickOutcome::Floating(floating));
    }

    let cell = payload.cell.as_ref()?;
    build_cell_pick(&payload, cell, root_hwnd, dpi_scale, &[p1, p2], true)
        .map(ExcelPickOutcome::CellOrRange)
}

const EXCEL_COM_SHARED_HELPERS_PS: &str = r#"
function Invoke-ComRetry([scriptblock]$Action) {
  $delays = @(120, 150, 200)
  for ($attempt = 0; $attempt -le $delays.Count; $attempt++) {
    try {
      return (& $Action)
    } catch {
      $hr = 0
      try { if ($null -ne $_.Exception) { $hr = [int]$_.Exception.HResult } } catch {}
      $msg = if ($null -ne $_.Exception) { [string]$_.Exception.Message } else { [string]$_ }
      $isRejected = ($hr -eq -2147418111) -or ($hr -eq -2147417846) -or ($msg -match '0x80010001|0x8001010A|RPC_E_CALL_REJECTED|rejected by callee')
      if (-not $isRejected -or $attempt -ge $delays.Count) {
        throw
      }
      Start-Sleep -Milliseconds $delays[$attempt]
    }
  }
}

function Get-ExcelAppCached([string[]]$ProgIds, [string]$CacheKey) {
  if ($null -ne $global:ATP_COM_CACHE -and -not [string]::IsNullOrWhiteSpace($CacheKey) -and $global:ATP_COM_CACHE.ContainsKey($CacheKey)) {
    $entry = $global:ATP_COM_CACHE[$CacheKey]
    if ($null -ne $entry -and $null -ne $entry.app) {
      try {
        $null = Invoke-ComRetry { $entry.app.Workbooks.Count }
        return $entry
      } catch {
        $global:ATP_COM_CACHE.Remove($CacheKey)
      }
    }
  }
  foreach ($prog in $ProgIds) {
    try {
      $cand = [Runtime.InteropServices.Marshal]::GetActiveObject($prog)
      if ($null -ne $cand) {
        $res = @{ app = $cand; progId = $prog }
        if ($null -ne $global:ATP_COM_CACHE -and -not [string]::IsNullOrWhiteSpace($CacheKey)) {
          $global:ATP_COM_CACHE[$CacheKey] = $res
        }
        return $res
      }
    } catch {}
  }
  return $null
}

function Find-ExcelPaneForPt($win, [double]$leftPt, [double]$topPt) {
  try {
    if ($null -ne $win.Panes -and [int]$win.Panes.Count -gt 1) {
      foreach ($pane in $win.Panes) {
        try {
          $vr = $pane.VisibleRange
          if ($null -ne $vr -and $leftPt -ge [double]$vr.Left -and $leftPt -le ([double]$vr.Left + [double]$vr.Width) -and $topPt -ge [double]$vr.Top -and $topPt -le ([double]$vr.Top + [double]$vr.Height)) {
            return $pane
          }
        } catch {}
      }
    }
  } catch {}
  return $win
}

function ConvertTo-ExcelColName([int]$colNum) {
  if ($colNum -lt 1) { return '' }
  $colName = ''
  $n = [int]$colNum
  while ($n -gt 0) {
    [int]$rem = ($n - 1) % 26
    $colName = [char]([int](65 + $rem)) + $colName
    $n = [int][math]::Floor(($n - 1) / 26)
  }
  return $colName
}

function Get-ExcelAddress($rng) {
  if ($null -eq $rng) { return '' }
  try {
    $a = Invoke-ComRetry { $rng.Address($false, $false) }
    if ($a -is [string] -and -not [string]::IsNullOrWhiteSpace($a)) { return $a.Replace('$', '').Trim() }
  } catch {}
  try {
    $a = Invoke-ComRetry { $rng.Address() }
    if ($a -is [string] -and -not [string]::IsNullOrWhiteSpace($a)) { return $a.Replace('$', '').Trim() }
  } catch {}
  try {
    $raw = Invoke-ComRetry { $rng.Address }
    if ($raw -is [string] -and -not [string]::IsNullOrWhiteSpace($raw)) { return $raw.Replace('$', '').Trim() }
  } catch {}
  try {
    $r1 = [int](Invoke-ComRetry { $rng.Row })
    $c1 = [int](Invoke-ComRetry { $rng.Column })
    $rc = [int](Invoke-ComRetry { $rng.Rows.Count })
    $cc = [int](Invoke-ComRetry { $rng.Columns.Count })
    if ($r1 -ge 1 -and $c1 -ge 1 -and $rc -ge 1 -and $cc -ge 1) {
      $col1 = ConvertTo-ExcelColName $c1
      if ($rc -eq 1 -and $cc -eq 1) {
        return "${col1}${r1}"
      }
      $r2 = $r1 + $rc - 1
      $c2 = $c1 + $cc - 1
      $col2 = ConvertTo-ExcelColName $c2
      return "${col1}${r1}:${col2}${r2}"
    }
  } catch {}
  return ''
}

function Get-ExcelDirectHitFloatingName($win, [int]$hx, [int]$hy, [int]$px, [int]$py, [int]$lx, [int]$ly) {
  $order = @(@($hx, $hy, 'hwnd'), @($px, $py, 'physical'), @($lx, $ly, 'div_dpi'))
  $seen = @{}
  foreach ($item in $order) {
    $cx = [int]$item[0]; $cy = [int]$item[1]; $sp = [string]$item[2]
    $key = "$cx,$cy"
    if ($seen.ContainsKey($key)) { continue }
    $seen[$key] = $true
    try {
      $obj = Invoke-ComRetry { $win.RangeFromPoint($cx, $cy) }
      if ($null -eq $obj) { continue }
      $isCellRange = $false
      try {
        $addr = Get-ExcelAddress $obj
        if (-not [string]::IsNullOrWhiteSpace($addr)) { $isCellRange = $true }
      } catch {}
      if ($isCellRange) { continue }

      # Non-Range COM hit: walk up to 4 Parent hops for ChartObject (e.g. Point -> Series -> Chart -> ChartObject)
      $hitName = ''
      $cur = $obj
      for ($hop = 0; $hop -lt 4 -and $null -ne $cur; $hop++) {
        try {
          if ($null -ne $cur.Chart -and -not [string]::IsNullOrWhiteSpace([string]$cur.Name)) {
            $hitName = [string]$cur.Name
            break
          }
        } catch {}
        try { $cur = $cur.Parent } catch { $cur = $null }
      }
      if ([string]::IsNullOrWhiteSpace($hitName)) {
        try { $hitName = [string]$obj.Name } catch {}
      }
      if (-not [string]::IsNullOrWhiteSpace($hitName)) {
        return @{ name = $hitName; space = $sp }
      }
    } catch {}
  }
  return $null
}

function Extract-ExcelChartMetadata($chartObj) {
  $title = ''
  $typeId = $null
  $seriesList = New-Object System.Collections.ArrayList
  if ($null -eq $chartObj) {
    return @{ title = $title; typeId = $typeId; series = @() }
  }
  try {
    if ($chartObj.HasTitle) {
      $title = ([string]$chartObj.ChartTitle.Text -replace "[\r\n]+", " ").Trim()
    }
  } catch {}
  try { $typeId = [int]$chartObj.ChartType } catch {}
  try {
    $sc = $chartObj.SeriesCollection()
    $scCnt = [Math]::Min([int]$sc.Count, 20)
    for ($si = 1; $si -le $scCnt; $si++) {
      try {
        $ser = $sc.Item($si)
        $sName = ''; try { $sName = [string]$ser.Name } catch {}
        $sForm = ''; try { $sForm = [string]$ser.Formula } catch {}
        [void]$seriesList.Add(@{ name = $sName; formula = $sForm })
      } catch {}
    }
  } catch {}
  return @{ title = $title; typeId = $typeId; series = @($seriesList) }
}

function Collect-ExcelFloatingObjects($win, $sh, [string]$directHitName) {
  $out = New-Object System.Collections.ArrayList
  $chartSeen = @{}
  $shapeTypeMap = @{
    1='AutoShape'; 2='Callout'; 3='Chart'; 4='Comment'; 5='Freeform'; 6='Group';
    7='EmbeddedOLE'; 8='FormControl'; 9='Line'; 10='LinkedOLE'; 11='LinkedPicture';
    12='OLEControl'; 13='Picture'; 14='Placeholder'; 15='TextEffect'; 16='Media';
    17='TextBox'; 19='Table'; 24='SmartArt'; 28='Graphic'
  }

  # 1. Priority enumeration of active sheet ChartObjects
  try {
    $charts = Invoke-ComRetry { $sh.ChartObjects() }
    $cCount = 0; try { $cCount = [int]$charts.Count } catch {}
    $cLimit = [Math]::Min($cCount, 80)
    for ($ci = 1; $ci -le $cLimit; $ci++) {
      try {
        $co = $charts.Item($ci)
        try { if (-not $co.Visible) { continue } } catch {}
        $l = [double]$co.Left; $t = [double]$co.Top; $w = [double]$co.Width; $h = [double]$co.Height
        if ($w -lt 2.0 -or $h -lt 2.0) { continue }
        $name = ''; try { $name = [string]$co.Name } catch {}
        $sid = 0; try { $sid = [int]$co.ShapeRange.Item(1).Id } catch {}
        $z = $ci; try { $z = [int]$co.ZOrder } catch { try { $z = [int]$co.ShapeRange.ZOrderPosition } catch {} }
        $tlCell = ''; try { $tlCell = Get-ExcelAddress $co.TopLeftCell } catch {}
        $brCell = ''; try { $brCell = Get-ExcelAddress $co.BottomRightCell } catch {}

        $pane = Find-ExcelPaneForPt $win $l $t
        $ox = $null; $oy = $null; $p2sRc = $null
        $vrL = $null; $vrT = $null; $vrSx = $null; $vrSy = $null
        try {
          $ox = [double]$pane.PointsToScreenPixelsX(0.0)
          $oy = [double]$pane.PointsToScreenPixelsY(0.0)
          $rx1 = [int][Math]::Round([double]$pane.PointsToScreenPixelsX($l))
          $ry1 = [int][Math]::Round([double]$pane.PointsToScreenPixelsY($t))
          $rx2 = [int][Math]::Round([double]$pane.PointsToScreenPixelsX($l + $w))
          $ry2 = [int][Math]::Round([double]$pane.PointsToScreenPixelsY($t + $h))
          if (($rx2 - $rx1) -ge 4 -and ($ry2 - $ry1) -ge 4) {
            $p2sRc = @{ x = $rx1; y = $ry1; w = ($rx2 - $rx1); h = ($ry2 - $ry1) }
          }
        } catch {}
        try {
          $vr = $pane.VisibleRange
          if ($null -ne $vr) {
            $vrL = [double]$vr.Left; $vrT = [double]$vr.Top
            $vrSx = [double]$pane.PointsToScreenPixelsX($vrL)
            $vrSy = [double]$pane.PointsToScreenPixelsY($vrT)
          }
        } catch {}

        $meta = Extract-ExcelChartMetadata $co.Chart
        $isDirect = (-not [string]::IsNullOrWhiteSpace($directHitName)) -and ($name -eq $directHitName)
        if (-not [string]::IsNullOrWhiteSpace($name)) { $chartSeen[$name] = $true }
        [void]$out.Add(@{
          kind = 'chart'
          name = $name
          shapeId = $sid
          shapeType = 'Chart'
          chartTitle = [string]$meta.title
          chartTypeId = $meta.typeId
          series = @($meta.series)
          text = ''
          zOrder = $z
          leftPt = [Math]::Round($l, 2)
          topPt = [Math]::Round($t, 2)
          widthPt = [Math]::Round($w, 2)
          heightPt = [Math]::Round($h, 2)
          p2sRect = $p2sRc
          originX = $ox
          originY = $oy
          vrLeftPt = $vrL
          vrTopPt = $vrT
          vrScreenX = $vrSx
          vrScreenY = $vrSy
          directHit = $isDirect
          topLeftCell = $tlCell
          bottomRightCell = $brCell
        })
      } catch {}
    }
  } catch {}

  # 2. Reverse Z-order enumeration of active sheet Shapes (skipping duplicates already captured as ChartObjects)
  try {
    $shapes = Invoke-ComRetry { $sh.Shapes }
    $sCount = 0; try { $sCount = [int]$shapes.Count } catch {}
    $collectedShapes = 0
    for ($si = $sCount; $si -ge 1 -and $collectedShapes -lt 160; $si--) {
      try {
        $sp = $shapes.Item($si)
        try { if (-not $sp.Visible) { continue } } catch {}
        $name = ''; try { $name = [string]$sp.Name } catch {}
        $tc = 0; try { $tc = [int]$sp.Type } catch {}
        if ($chartSeen.ContainsKey($name)) { continue }
        # Skip invisible comment boxes unless explicitly visible
        if ($tc -eq 4) { continue }

        $l = [double]$sp.Left; $t = [double]$sp.Top; $w = [double]$sp.Width; $h = [double]$sp.Height
        if ($w -lt 1.0 -and $h -lt 1.0) { continue }
        $effW = [Math]::Max($w, 4.0); $effH = [Math]::Max($h, 4.0)
        $sid = 0; try { $sid = [int]$sp.Id } catch {}
        $z = $si; try { $z = [int]$sp.ZOrderPosition } catch {}
        $tn = if ($shapeTypeMap.ContainsKey($tc)) { $shapeTypeMap[$tc] } else { "Shape($tc)" }
        $tlCell = ''; try { $tlCell = Get-ExcelAddress $sp.TopLeftCell } catch {}
        $brCell = ''; try { $brCell = Get-ExcelAddress $sp.BottomRightCell } catch {}

        $hasChart = $false
        try { if ($tc -eq 3 -or [int]$sp.HasChart -ne 0) { $hasChart = $true } } catch {}

        $txt = ''
        $chartTitle = ''
        $chartTypeId = $null
        $seriesArr = @()
        if ($hasChart) {
          $meta = Extract-ExcelChartMetadata $sp.Chart
          $chartTitle = [string]$meta.title
          $chartTypeId = $meta.typeId
          $seriesArr = @($meta.series)
        } else {
          try { if ($sp.TextFrame2.HasText) { $txt = [string]$sp.TextFrame2.TextRange.Text } } catch {}
          if ([string]::IsNullOrWhiteSpace($txt)) {
            try { $txt = [string]$sp.TextFrame.Characters().Text } catch {}
          }
          if ([string]::IsNullOrWhiteSpace($txt)) {
            try { $txt = [string]$sp.AlternativeText } catch {}
          }
          $txt = ($txt -replace "`r", "`n").Trim()
          if ($txt.Length -gt 800) { $txt = $txt.Substring(0, 800) }
        }

        $pane = Find-ExcelPaneForPt $win $l $t
        $ox = $null; $oy = $null; $p2sRc = $null
        $vrL = $null; $vrT = $null; $vrSx = $null; $vrSy = $null
        try {
          $ox = [double]$pane.PointsToScreenPixelsX(0.0)
          $oy = [double]$pane.PointsToScreenPixelsY(0.0)
          $rx1 = [int][Math]::Round([double]$pane.PointsToScreenPixelsX($l))
          $ry1 = [int][Math]::Round([double]$pane.PointsToScreenPixelsY($t))
          $rx2 = [int][Math]::Round([double]$pane.PointsToScreenPixelsX($l + $effW))
          $ry2 = [int][Math]::Round([double]$pane.PointsToScreenPixelsY($t + $effH))
          if (($rx2 - $rx1) -ge 4 -and ($ry2 - $ry1) -ge 4) {
            $p2sRc = @{ x = $rx1; y = $ry1; w = ($rx2 - $rx1); h = ($ry2 - $ry1) }
          }
        } catch {}
        try {
          $vr = $pane.VisibleRange
          if ($null -ne $vr) {
            $vrL = [double]$vr.Left; $vrT = [double]$vr.Top
            $vrSx = [double]$pane.PointsToScreenPixelsX($vrL)
            $vrSy = [double]$pane.PointsToScreenPixelsY($vrT)
          }
        } catch {}

        $isDirect = (-not [string]::IsNullOrWhiteSpace($directHitName)) -and ($name -eq $directHitName)
        [void]$out.Add(@{
          kind = if ($hasChart) { 'chart' } else { 'shape' }
          name = $name
          shapeId = $sid
          shapeType = $tn
          chartTitle = $chartTitle
          chartTypeId = $chartTypeId
          series = $seriesArr
          text = $txt
          zOrder = $z
          leftPt = [Math]::Round($l, 2)
          topPt = [Math]::Round($t, 2)
          widthPt = [Math]::Round($effW, 2)
          heightPt = [Math]::Round($effH, 2)
          p2sRect = $p2sRc
          originX = $ox
          originY = $oy
          vrLeftPt = $vrL
          vrTopPt = $vrT
          vrScreenX = $vrSx
          vrScreenY = $vrSy
          directHit = $isDirect
          topLeftCell = $tlCell
          bottomRightCell = $brCell
        })
        $collectedShapes++
      } catch {}
    }
  } catch {}

  return @($out)
}

function Try-ExcelCellAt($w, $cx, $cy) {
  try {
    $c = Invoke-ComRetry { $w.RangeFromPoint([int]$cx, [int]$cy) }
    if ($null -ne $c) {
      $a = Get-ExcelAddress $c
      if (-not [string]::IsNullOrWhiteSpace($a)) { return $c }
    }
  } catch {}
  return $null
}

function Try-ExcelCellWithSpace($w, $hx, $hy, $px, $py, $lx, $ly, $prefSpace) {
  $order = @()
  if ($prefSpace -eq 'hwnd') {
    $order = @(@($hx, $hy, 'hwnd'), @($px, $py, 'physical'), @($lx, $ly, 'div_dpi'))
  } elseif ($prefSpace -eq 'physical') {
    $order = @(@($px, $py, 'physical'), @($hx, $hy, 'hwnd'), @($lx, $ly, 'div_dpi'))
  } elseif ($prefSpace -eq 'div_dpi') {
    $order = @(@($lx, $ly, 'div_dpi'), @($hx, $hy, 'hwnd'), @($px, $py, 'physical'))
  } else {
    $order = @(@($hx, $hy, 'hwnd'), @($px, $py, 'physical'), @($lx, $ly, 'div_dpi'))
  }
  $seen = @{}
  foreach ($item in $order) {
    $cx = [int]$item[0]; $cy = [int]$item[1]; $sp = [string]$item[2]
    $key = "$cx,$cy"
    if ($seen.ContainsKey($key)) { continue }
    $seen[$key] = $true
    $c = Try-ExcelCellAt $w $cx $cy
    if ($null -ne $c) {
      return @{ cell = $c; x = $cx; y = $cy; space = $sp }
    }
  }
  return $null
}

function Test-InExcelRange($w, $px, $py, $rMin, $rMax, $cMin, $cMax) {
  try {
    $hc = $w.RangeFromPoint([int]$px, [int]$py)
    if ($null -eq $hc) { return $false }
    $hr = [int]$hc.Row
    $hcol = [int]$hc.Column
    return ($hr -ge $rMin -and $hr -le $rMax -and $hcol -ge $cMin -and $hcol -le $cMax)
  } catch { return $false }
}

function Verify-ExcelRect($w, $x1, $y1, $x2, $y2, $rMin, $rMax, $cMin, $cMax, $axL, $ayT, $axR, $ayB, $leftProbeY, $rightProbeY, $topProbeX, $bottomProbeX) {
  $bw = $x2 - $x1; $bh = $y2 - $y1
  if ($bw -lt 6 -or $bh -lt 6 -or $bw -gt 4800 -or $bh -gt 3000) { return $false }
  if ($axL -lt ($x1 - 2) -or $axL -gt ($x2 + 2) -or $axR -lt ($x1 - 2) -or $axR -gt ($x2 + 2)) { return $false }
  if ($ayT -lt ($y1 - 2) -or $ayT -gt ($y2 + 2) -or $ayB -lt ($y1 - 2) -or $ayB -gt ($y2 + 2)) { return $false }
  $inL = [Math]::Min($x2 - 1, $x1 + 2)
  $inR = [Math]::Max($x1 + 1, $x2 - 2)
  $inT = [Math]::Min($y2 - 1, $y1 + 2)
  $inB = [Math]::Max($y1 + 1, $y2 - 2)
  if (-not (Test-InExcelRange $w $inL $leftProbeY $rMin $rMax $cMin $cMax)) { return $false }
  if (Test-InExcelRange $w ($x1 - 3) $leftProbeY $rMin $rMax $cMin $cMax) { return $false }
  if (-not (Test-InExcelRange $w $inR $rightProbeY $rMin $rMax $cMin $cMax)) { return $false }
  if (Test-InExcelRange $w ($x2 + 3) $rightProbeY $rMin $rMax $cMin $cMax) { return $false }
  if (-not (Test-InExcelRange $w $topProbeX $inT $rMin $rMax $cMin $cMax)) { return $false }
  if (Test-InExcelRange $w $topProbeX ($y1 - 3) $rMin $rMax $cMin $cMax) { return $false }
  if (-not (Test-InExcelRange $w $bottomProbeX $inB $rMin $rMax $cMin $cMax)) { return $false }
  if (Test-InExcelRange $w $bottomProbeX ($y2 + 3) $rMin $rMax $cMin $cMax) { return $false }
  return $true
}

function Find-ExcelEdge($w, [int]$fixedCoord, [int]$startIn, [int]$dir, [int]$limit, [bool]$isHorizontal, [int]$rMin, [int]$rMax, [int]$cMin, [int]$cMax) {
  $inV = [int]$startIn
  $step = 16
  $outV = $inV
  $foundOut = $false
  for ($k = 0; $k -lt 9; $k++) {
    $probe = $inV + ($dir * $step)
    if (($dir -lt 0 -and $probe -lt $limit) -or ($dir -gt 0 -and $probe -gt $limit)) {
      $probe = $limit
    }
    $ok = if ($isHorizontal) {
      Test-InExcelRange $w $probe $fixedCoord $rMin $rMax $cMin $cMax
    } else {
      Test-InExcelRange $w $fixedCoord $probe $rMin $rMax $cMin $cMax
    }
    if (-not $ok) {
      $outV = $probe
      $foundOut = $true
      break
    }
    $inV = $probe
    if ($probe -eq $limit) { return $limit }
    $step = $step * 2
  }
  if (-not $foundOut) { return $inV }
  while ([Math]::Abs($outV - $inV) -gt 1) {
    $mid = [int][Math]::Floor(($inV + $outV) / 2.0)
    if ($mid -eq $inV -or $mid -eq $outV) { break }
    $ok = if ($isHorizontal) {
      Test-InExcelRange $w $mid $fixedCoord $rMin $rMax $cMin $cMax
    } else {
      Test-InExcelRange $w $fixedCoord $mid $rMin $rMax $cMin $cMax
    }
    if ($ok) { $inV = $mid } else { $outV = $mid }
  }
  return $inV
}

function Resolve-ExcelRangeRect($w, $rng, $ax1, $ay1, $ax2, $ay2, $dpiScale, $minX, $minY, $maxX, $maxY) {
  $rMin = [int]$rng.Row
  $cMin = [int]$rng.Column
  $rMax = $rMin + [int]$rng.Rows.Count - 1
  $cMax = $cMin + [int]$rng.Columns.Count - 1

  $axL = [Math]::Min([int]$ax1, [int]$ax2)
  $axR = [Math]::Max([int]$ax1, [int]$ax2)
  $ayT = [Math]::Min([int]$ay1, [int]$ay2)
  $ayB = [Math]::Max([int]$ay1, [int]$ay2)

  $leftProbeY = $ayT; $topProbeX = $axL
  if (-not (Test-InExcelRange $w $axL $ayT $rMin $rMax $cMin $cMax)) {
    $leftProbeY = if ($ax1 -le $ax2) { [int]$ay1 } else { [int]$ay2 }
    $topProbeX = if ($ay1 -le $ay2) { [int]$ax1 } else { [int]$ax2 }
  }
  $rightProbeY = $ayB; $bottomProbeX = $axR
  if (-not (Test-InExcelRange $w $axR $ayB $rMin $rMax $cMin $cMax)) {
    $rightProbeY = if ($ax2 -ge $ax1) { [int]$ay2 } else { [int]$ay1 }
    $bottomProbeX = if ($ay2 -ge $ay1) { [int]$ax2 } else { [int]$ax1 }
  }

  $cands = New-Object System.Collections.ArrayList
  $p2sTargets = New-Object System.Collections.ArrayList
  try {
    $leftPt = [double]$rng.Left
    $topPt = [double]$rng.Top
    $rightPt = $leftPt + [double]$rng.Width
    $bottomPt = $topPt + [double]$rng.Height
    $pane = Find-ExcelPaneForPt $w $leftPt $topPt
    if ($pane -ne $w) { [void]$p2sTargets.Add($pane) }
    [void]$p2sTargets.Add($w)

    $zoom = 1.0
    try { $zv = [double]$w.Zoom; if ($zv -ge 10 -and $zv -le 400) { $zoom = $zv / 100.0 } } catch {}
    $ptToPx = (96.0 / 72.0) * $dpiScale * $zoom
    $ptToPx96 = (96.0 / 72.0) * $zoom

    foreach ($t in $p2sTargets) {
      try {
        $rx1 = [double]$t.PointsToScreenPixelsX($leftPt)
        $ry1 = [double]$t.PointsToScreenPixelsY($topPt)
        $rx2 = [double]$t.PointsToScreenPixelsX($rightPt)
        $ry2 = [double]$t.PointsToScreenPixelsY($bottomPt)
        $ox = [double]$t.PointsToScreenPixelsX(0.0)
        $oy = [double]$t.PointsToScreenPixelsY(0.0)
        [void]$cands.Add(@($rx1, $ry1, $rx2, $ry2))
        if ([Math]::Abs([double]$dpiScale - 1.0) -gt 0.01) {
          [void]$cands.Add(@(($rx1 * $dpiScale), ($ry1 * $dpiScale), ($rx2 * $dpiScale), ($ry2 * $dpiScale)))
          [void]$cands.Add(@(($ox + ($rx1 - $ox) * $dpiScale), ($oy + ($ry1 - $oy) * $dpiScale), ($ox + ($rx2 - $ox) * $dpiScale), ($oy + ($ry2 - $oy) * $dpiScale)))
        }
        [void]$cands.Add(@(($ox + $leftPt * $ptToPx), ($oy + $topPt * $ptToPx), ($ox + $rightPt * $ptToPx), ($oy + $bottomPt * $ptToPx)))
        [void]$cands.Add(@(($ox + ($rx1 - $ox) * $ptToPx), ($oy + ($ry1 - $oy) * $ptToPx), ($ox + ($rx2 - $ox) * $ptToPx), ($oy + ($ry2 - $oy) * $ptToPx)))
        if ([Math]::Abs([double]$dpiScale - 1.0) -gt 0.01) {
          [void]$cands.Add(@(($ox + ($rx1 - $ox) * $ptToPx96), ($oy + ($ry1 - $oy) * $ptToPx96), ($ox + ($rx2 - $ox) * $ptToPx96), ($oy + ($ry2 - $oy) * $ptToPx96)))
        }
      } catch {}
    }
  } catch {}

  foreach ($cand in $cands) {
    $cx1 = [int][Math]::Round($cand[0])
    $cy1 = [int][Math]::Round($cand[1])
    $cx2 = [int][Math]::Round($cand[2])
    $cy2 = [int][Math]::Round($cand[3])
    if (Verify-ExcelRect $w $cx1 $cy1 $cx2 $cy2 $rMin $rMax $cMin $cMax $axL $ayT $axR $ayB $leftProbeY $rightProbeY $topProbeX $bottomProbeX) {
      return @{ rect = @{ x = $cx1; y = $cy1; w = [Math]::Max(8, $cx2 - $cx1); h = [Math]::Max(8, $cy2 - $cy1) }; method = 'p2s_verified' }
    }
  }

  $leftIn = Find-ExcelEdge $w $leftProbeY $axL (-1) $minX $true $rMin $rMax $cMin $cMax
  $rightIn = Find-ExcelEdge $w $rightProbeY $axR 1 $maxX $true $rMin $rMax $cMin $cMax
  $topIn = Find-ExcelEdge $w $topProbeX $ayT (-1) $minY $false $rMin $rMax $cMin $cMax
  $bottomIn = Find-ExcelEdge $w $bottomProbeX $ayB 1 $maxY $false $rMin $rMax $cMin $cMax
  if ($rightIn -ge $leftIn -and $bottomIn -ge $topIn) {
    $sw = [Math]::Max(8, $rightIn - $leftIn + 1)
    $shPx = [Math]::Max(8, $bottomIn - $topIn + 1)
    if ($sw -lt 4800 -and $shPx -lt 3000) {
      return @{ rect = @{ x = $leftIn; y = $topIn; w = $sw; h = $shPx }; method = 'rfp_bsearch' }
    }
  }

  return $null
}
"#;

const EXCEL_TAP_BODY_PS: &str = r#"
$entry = Get-ExcelAppCached $__atp_progs $__atp_cache_key
if ($null -eq $entry) { return }
$app = $entry.app
$usedProgId = [string]$entry.progId

$wb = $null; $win = $null; $sh = $null
try { $wb = Invoke-ComRetry { $app.ActiveWorkbook } } catch {}
try { $win = Invoke-ComRetry { $app.ActiveWindow } } catch {}
try { $sh = Invoke-ComRetry { $app.ActiveSheet } } catch {}
if ($null -eq $wb -or $null -eq $win -or $null -eq $sh) { return }

$zoomPct = 100.0
try {
  $zv = [double](Invoke-ComRetry { $win.Zoom })
  if ($zv -ge 10 -and $zv -le 500) { $zoomPct = $zv }
} catch {}

# Priority 1: Direct COM floating hit check + ChartObjects / Shapes enumeration BEFORE cell fallback
$directHit = Get-ExcelDirectHitFloatingName $win $__atp_hx $__atp_hy $__atp_px $__atp_py $__atp_lx $__atp_ly
$directName = if ($null -ne $directHit) { [string]$directHit.name } else { '' }
$coordSpace = if ($null -ne $directHit) { [string]$directHit.space } else { '' }
$floating = @(Collect-ExcelFloatingObjects $win $sh $directName)

# Priority 2: Read-only worksheet cell probe (skipped if RangeFromPoint directly hit a floating object)
$cellObj = $null
if ([string]::IsNullOrWhiteSpace($directName)) {
  $hit = Try-ExcelCellWithSpace $win $__atp_hx $__atp_hy $__atp_px $__atp_py $__atp_lx $__atp_ly ''
  if ($null -ne $hit) {
    $cell = $hit.cell
    $rng = $cell
    try { if ($cell.MergeCells) { $rng = $cell.MergeArea } } catch {}
    $addr = Get-ExcelAddress $rng
    if (-not [string]::IsNullOrWhiteSpace($addr)) {
      $coordSpace = [string]$hit.space
      $row = [int]$cell.Row
      $col = [int]$cell.Column
      $disp = ''; try { $disp = [string]$cell.Text } catch {}
      $val = ''; try { if ($null -ne $cell.Value2) { $val = [string]$cell.Value2 } } catch {}
      $formula = ''; try { $f = [string]$cell.Formula; if ($f.StartsWith('=')) { $formula = $f } } catch {}
      $colHdr = ''; if ($row -gt 1) { try { $colHdr = ([string]$sh.Cells.Item(1, $col).Text).Trim() } catch {} }
      $rowHdr = ''; if ($col -gt 1) { try { $rowHdr = ([string]$sh.Cells.Item($row, 1).Text).Trim() } catch {} }

      $minX = if ($hit.space -eq 'hwnd') { $__atp_hwl } elseif ($hit.space -eq 'div_dpi') { $__atp_lwl } else { $__atp_wl }
      $minY = if ($hit.space -eq 'hwnd') { $__atp_hwt } elseif ($hit.space -eq 'div_dpi') { $__atp_lwt } else { $__atp_wt }
      $maxX = if ($hit.space -eq 'hwnd') { $__atp_hwr } elseif ($hit.space -eq 'div_dpi') { $__atp_lwr } else { $__atp_wr }
      $maxY = if ($hit.space -eq 'hwnd') { $__atp_hwb } elseif ($hit.space -eq 'div_dpi') { $__atp_lwb } else { $__atp_wb }

      $solved = Resolve-ExcelRangeRect $win $rng $hit.x $hit.y $hit.x $hit.y $__atp_scale ($minX - 4) ($minY - 4) ($maxX + 4) ($maxY + 4)
      $rectObj = if ($null -ne $solved) { $solved.rect } else { $null }
      $rectMethod = if ($null -ne $solved) { [string]$solved.method } else { '' }
      $cellObj = @{
        address = $addr
        isRange = ([int]$rng.Rows.Count -gt 1 -or [int]$rng.Columns.Count -gt 1)
        rows = [int]$rng.Rows.Count
        cols = [int]$rng.Columns.Count
        displayText = $disp
        value = $val
        formula = $formula
        colHeader = $colHdr
        rowHeader = $rowHdr
        screenRect = $rectObj
        coordSpace = [string]$hit.space
        rectMethod = $rectMethod
      }
    }
  }
}

if ($floating.Count -eq 0 -and $null -eq $cellObj) { return }

@{
  progId = $usedProgId
  fullName = [string]$wb.FullName
  workbookName = [string]$wb.Name
  sheet = [string]$sh.Name
  zoomPct = [Math]::Round($zoomPct, 2)
  coordSpace = $coordSpace
  floatingObjects = @($floating)
  cell = $cellObj
} | ConvertTo-Json -Compress -Depth 6
"#;

const EXCEL_RANGE_BODY_PS: &str = r#"
$entry = Get-ExcelAppCached $__atp_progs $__atp_cache_key
if ($null -eq $entry) { return }
$app = $entry.app
$usedProgId = [string]$entry.progId

$wb = $null; $win = $null; $sh = $null
try { $wb = Invoke-ComRetry { $app.ActiveWorkbook } } catch {}
try { $win = Invoke-ComRetry { $app.ActiveWindow } } catch {}
try { $sh = Invoke-ComRetry { $app.ActiveSheet } } catch {}
if ($null -eq $wb -or $null -eq $win -or $null -eq $sh) { return }

$zoomPct = 100.0
try {
  $zv = [double](Invoke-ComRetry { $win.Zoom })
  if ($zv -ge 10 -and $zv -le 500) { $zoomPct = $zv }
} catch {}

# Priority check: enumerate floating ChartObjects & Shapes around drag center
$chx = [int][Math]::Round(($__atp_hx1 + $__atp_hx2) / 2.0)
$chy = [int][Math]::Round(($__atp_hy1 + $__atp_hy2) / 2.0)
$cpx = [int][Math]::Round(($__atp_px1 + $__atp_px2) / 2.0)
$cpy = [int][Math]::Round(($__atp_py1 + $__atp_py2) / 2.0)
$clx = [int][Math]::Round(($__atp_lx1 + $__atp_lx2) / 2.0)
$cly = [int][Math]::Round(($__atp_ly1 + $__atp_ly2) / 2.0)
$directHit = Get-ExcelDirectHitFloatingName $win $chx $chy $cpx $cpy $clx $cly
$directName = if ($null -ne $directHit) { [string]$directHit.name } else { '' }
$floating = @(Collect-ExcelFloatingObjects $win $sh $directName)

# Read-only range resolution via RangeFromPoint + bulk SafeArray preview (zero selection mutation)
$hit1 = Try-ExcelCellWithSpace $win $__atp_hx1 $__atp_hy1 $__atp_px1 $__atp_py1 $__atp_lx1 $__atp_ly1 ''
$prefSpace = if ($null -ne $hit1) { [string]$hit1.space } else { '' }
if ($null -eq $hit1) {
  foreach ($off in @(@(3, 3), @(-3, 3), @(3, -3), @(-3, -3))) {
    $ox = [int]$off[0]; $oy = [int]$off[1]
    $jhx = [Math]::Max($__atp_hwl, [Math]::Min($__atp_hwr, $__atp_hx1 + $ox))
    $jhy = [Math]::Max($__atp_hwt, [Math]::Min($__atp_hwb, $__atp_hy1 + $oy))
    $jpx = [Math]::Max($__atp_wl, [Math]::Min($__atp_wr, $__atp_px1 + $ox))
    $jpy = [Math]::Max($__atp_wt, [Math]::Min($__atp_wb, $__atp_py1 + $oy))
    $jlx = [Math]::Max($__atp_lwl, [Math]::Min($__atp_lwr, $__atp_lx1 + $ox))
    $jly = [Math]::Max($__atp_lwt, [Math]::Min($__atp_lwb, $__atp_ly1 + $oy))
    $cand = Try-ExcelCellWithSpace $win $jhx $jhy $jpx $jpy $jlx $jly $prefSpace
    if ($null -ne $cand) { $hit1 = $cand; $prefSpace = [string]$cand.space; break }
  }
}
if ($null -eq $hit1) {
  foreach ($t in @(0.06, 0.14, 0.28, 0.50)) {
    $ihx = [int][Math]::Round($__atp_hx1 + ($__atp_hx2 - $__atp_hx1) * $t)
    $ihy = [int][Math]::Round($__atp_hy1 + ($__atp_hy2 - $__atp_hy1) * $t)
    $ipx = [int][Math]::Round($__atp_px1 + ($__atp_px2 - $__atp_px1) * $t)
    $ipy = [int][Math]::Round($__atp_py1 + ($__atp_py2 - $__atp_py1) * $t)
    $ilx = [int][Math]::Round($__atp_lx1 + ($__atp_lx2 - $__atp_lx1) * $t)
    $ily = [int][Math]::Round($__atp_ly1 + ($__atp_ly2 - $__atp_ly1) * $t)
    $cand = Try-ExcelCellWithSpace $win $ihx $ihy $ipx $ipy $ilx $ily $prefSpace
    if ($null -ne $cand) { $hit1 = $cand; if (-not $prefSpace) { $prefSpace = [string]$cand.space }; break }
  }
}

$hit2 = Try-ExcelCellWithSpace $win $__atp_hx2 $__atp_hy2 $__atp_px2 $__atp_py2 $__atp_lx2 $__atp_ly2 $prefSpace
if ($null -eq $hit2) {
  foreach ($off in @(@(-3, -3), @(3, -3), @(-3, 3), @(3, 3))) {
    $ox = [int]$off[0]; $oy = [int]$off[1]
    $jhx = [Math]::Max($__atp_hwl, [Math]::Min($__atp_hwr, $__atp_hx2 + $ox))
    $jhy = [Math]::Max($__atp_hwt, [Math]::Min($__atp_hwb, $__atp_hy2 + $oy))
    $jpx = [Math]::Max($__atp_wl, [Math]::Min($__atp_wr, $__atp_px2 + $ox))
    $jpy = [Math]::Max($__atp_wt, [Math]::Min($__atp_wb, $__atp_py2 + $oy))
    $jlx = [Math]::Max($__atp_lwl, [Math]::Min($__atp_lwr, $__atp_lx2 + $ox))
    $jly = [Math]::Max($__atp_lwt, [Math]::Min($__atp_lwb, $__atp_ly2 + $oy))
    $cand = Try-ExcelCellWithSpace $win $jhx $jhy $jpx $jpy $jlx $jly $prefSpace
    if ($null -ne $cand) { $hit2 = $cand; break }
  }
}
if ($null -eq $hit2) {
  foreach ($t in @(0.94, 0.86, 0.72, 0.50)) {
    $ihx = [int][Math]::Round($__atp_hx1 + ($__atp_hx2 - $__atp_hx1) * $t)
    $ihy = [int][Math]::Round($__atp_hy1 + ($__atp_hy2 - $__atp_hy1) * $t)
    $ipx = [int][Math]::Round($__atp_px1 + ($__atp_px2 - $__atp_px1) * $t)
    $ipy = [int][Math]::Round($__atp_py1 + ($__atp_py2 - $__atp_py1) * $t)
    $ilx = [int][Math]::Round($__atp_lx1 + ($__atp_lx2 - $__atp_lx1) * $t)
    $ily = [int][Math]::Round($__atp_ly1 + ($__atp_ly2 - $__atp_ly1) * $t)
    $cand = Try-ExcelCellWithSpace $win $ihx $ihy $ipx $ipy $ilx $ily $prefSpace
    if ($null -ne $cand) { $hit2 = $cand; break }
  }
}

$cellObj = $null
$usedSpace = ''
if ($null -ne $hit1 -or $null -ne $hit2) {
  if ($null -eq $hit1) { $hit1 = $hit2 }
  if ($null -eq $hit2) { $hit2 = $hit1 }
  $c1 = $hit1.cell
  $c2 = $hit2.cell
  $usedSpace = [string]$hit1.space
  $rng = $null
  try { $rng = Invoke-ComRetry { $sh.Range($c1, $c2) } } catch {}
  $a1 = Get-ExcelAddress $c1
  $a2 = Get-ExcelAddress $c2
  if ($null -eq $rng -and -not [string]::IsNullOrWhiteSpace($a1) -and -not [string]::IsNullOrWhiteSpace($a2)) {
    try { $rng = Invoke-ComRetry { $sh.Range("${a1}:${a2}") } } catch {}
  }
  $rMin = 0; $cMin = 0; $rMax = 0; $cMax = 0
  try {
    $r1 = [int]$c1.Row; $col1 = [int]$c1.Column
    $r2 = [int]$c2.Row; $col2 = [int]$c2.Column
    $rc1 = [Math]::Max(1, [int]$c1.Rows.Count); $cc1 = [Math]::Max(1, [int]$c1.Columns.Count)
    $rc2 = [Math]::Max(1, [int]$c2.Rows.Count); $cc2 = [Math]::Max(1, [int]$c2.Columns.Count)
    $rMin = [Math]::Min($r1, $r2)
    $cMin = [Math]::Min($col1, $col2)
    $rMax = [Math]::Max($r1 + $rc1 - 1, $r2 + $rc2 - 1)
    $cMax = [Math]::Max($col1 + $cc1 - 1, $col2 + $cc2 - 1)
  } catch {}
  if ($null -eq $rng -and $rMin -ge 1 -and $cMin -ge 1 -and $rMax -ge $rMin -and $cMax -ge $cMin) {
    try { $rng = Invoke-ComRetry { $sh.Range($sh.Cells.Item($rMin, $cMin), $sh.Cells.Item($rMax, $cMax)) } } catch {}
  }
  $addr = Get-ExcelAddress $rng
  if ([string]::IsNullOrWhiteSpace($addr) -and $rMin -ge 1 -and $cMin -ge 1 -and $rMax -ge $rMin -and $cMax -ge $cMin) {
    $sc1 = ConvertTo-ExcelColName $cMin
    $sc2 = ConvertTo-ExcelColName $cMax
    $addr = if ($rMin -eq $rMax -and $cMin -eq $cMax) { "${sc1}${rMin}" } else { "${sc1}${rMin}:${sc2}${rMax}" }
  }
  if (-not [string]::IsNullOrWhiteSpace($addr)) {
    $rowCount = if ($null -ne $rng) { [int]$rng.Rows.Count } else { [Math]::Max(1, $rMax - $rMin + 1) }
    $colCount = if ($null -ne $rng) { [int]$rng.Columns.Count } else { [Math]::Max(1, $cMax - $cMin + 1) }
    $firstRow = if ($null -ne $rng) { [int]$rng.Row } else { $rMin }
    $firstCol = if ($null -ne $rng) { [int]$rng.Column } else { $cMin }

    $maxR = [Math]::Min($rowCount, 40)
    $maxC = [Math]::Min($colCount, 15)
    $tableLines = New-Object System.Collections.Generic.List[string]
    $formulaLines = New-Object System.Collections.Generic.List[string]
    $subEndRow = $firstRow + $maxR - 1
    $subEndCol = $firstCol + $maxC - 1
    $subRng = $null
    try { $subRng = Invoke-ComRetry { $sh.Range($sh.Cells.Item($firstRow, $firstCol), $sh.Cells.Item($subEndRow, $subEndCol)) } } catch {}
    if ($null -eq $subRng) { $subRng = $rng }

    if ($firstRow -gt 1) {
      $hdrCells = @()
      try {
        $hdrRng = Invoke-ComRetry { $sh.Range($sh.Cells.Item(1, $firstCol), $sh.Cells.Item(1, $subEndCol)) }
        $hv = $hdrRng.Value2
        if ($hv -is [System.Array] -and $hv.Rank -eq 2) {
          $lb2 = $hv.GetLowerBound(1)
          for ($ci = 0; $ci -lt $maxC; $ci++) {
            $raw = $hv.GetValue($hv.GetLowerBound(0), $lb2 + $ci)
            $hdrCells += if ($null -eq $raw) { '' } else { ([string]$raw -replace "[\r\n]+", " ").Trim() }
          }
        } else {
          $hdrCells += if ($null -eq $hv) { '' } else { ([string]$hv -replace "[\r\n]+", " ").Trim() }
        }
      } catch {}
      if (($hdrCells -join '').Length -gt 0) {
        $tableLines.Add("Headers(Row1): " + ($hdrCells -join " | "))
      }
    }

    $bulkVals = $null
    $bulkForms = $null
    try { $bulkVals = Invoke-ComRetry { $subRng.Value2 } } catch {}
    try { $bulkForms = Invoke-ComRetry { $subRng.Formula } } catch {}

    $has2dVals = ($bulkVals -is [System.Array] -and $bulkVals.Rank -eq 2)
    $has2dForms = ($bulkForms -is [System.Array] -and $bulkForms.Rank -eq 2)
    $vlb0 = if ($has2dVals) { $bulkVals.GetLowerBound(0) } else { 0 }
    $vlb1 = if ($has2dVals) { $bulkVals.GetLowerBound(1) } else { 0 }
    $flb0 = if ($has2dForms) { $bulkForms.GetLowerBound(0) } else { 0 }
    $flb1 = if ($has2dForms) { $bulkForms.GetLowerBound(1) } else { 0 }

    for ($ri = 0; $ri -lt $maxR; $ri++) {
      $rowCells = @()
      for ($ci = 0; $ci -lt $maxC; $ci++) {
        $rawV = if ($has2dVals) {
          $bulkVals.GetValue($vlb0 + $ri, $vlb1 + $ci)
        } elseif ($ri -eq 0 -and $ci -eq 0) {
          $bulkVals
        } else { $null }
        $t = if ($null -eq $rawV) { '' } else { ([string]$rawV -replace "[\r\n]+", " ").Trim() }
        $rowCells += $t
        if ($formulaLines.Count -lt 20) {
          $rawF = if ($has2dForms) {
            $bulkForms.GetValue($flb0 + $ri, $flb1 + $ci)
          } elseif ($ri -eq 0 -and $ci -eq 0) {
            $bulkForms
          } else { $null }
          if ($null -ne $rawF) {
            $fs = [string]$rawF
            if ($fs.StartsWith('=')) {
              $colNum = $firstCol + $ci
              $colName = ''
              while ($colNum -gt 0) {
                $rem = ($colNum - 1) % 26
                $colName = [char](65 + $rem) + $colName
                $colNum = [math]::Floor(($colNum - 1) / 26)
              }
              $formulaLines.Add("$colName$($firstRow + $ri) = $fs")
            }
          }
        }
      }
      $tableLines.Add(($rowCells -join " | "))
    }
    if ($rowCount -gt $maxR -or $colCount -gt $maxC) {
      $tableLines.Add("... (truncated: showing ${maxR}x${maxC} of ${rowCount}x${colCount})")
    }

    $minX = if ($usedSpace -eq 'hwnd') { $__atp_hwl } elseif ($usedSpace -eq 'div_dpi') { $__atp_lwl } else { $__atp_wl }
    $minY = if ($usedSpace -eq 'hwnd') { $__atp_hwt } elseif ($usedSpace -eq 'div_dpi') { $__atp_lwt } else { $__atp_wt }
    $maxX = if ($usedSpace -eq 'hwnd') { $__atp_hwr } elseif ($usedSpace -eq 'div_dpi') { $__atp_lwr } else { $__atp_wr }
    $maxY = if ($usedSpace -eq 'hwnd') { $__atp_hwb } elseif ($usedSpace -eq 'div_dpi') { $__atp_lwb } else { $__atp_wb }

    $rectObj = $null
    $rectMethod = ''
    $rectTarget = if ($null -ne $rng) { $rng } else { $subRng }
    if ($null -ne $rectTarget) {
      $solved = Resolve-ExcelRangeRect $win $rectTarget $hit1.x $hit1.y $hit2.x $hit2.y $__atp_scale ($minX - 4) ($minY - 4) ($maxX + 4) ($maxY + 4)
      if ($null -ne $solved) {
        $rectObj = $solved.rect
        $rectMethod = [string]$solved.method
      }
    }
    $cellObj = @{
      address = $addr
      isRange = ($rowCount -gt 1 -or $colCount -gt 1)
      rows = $rowCount
      cols = $colCount
      displayText = if ($rowCount -eq 1 -and $colCount -eq 1) { [string]$c1.Text } else { "" }
      tablePreview = ($tableLines -join "`n")
      formulasPreview = ($formulaLines -join "; ")
      screenRect = $rectObj
      coordSpace = $usedSpace
      rectMethod = $rectMethod
    }
  }
}

if ($floating.Count -eq 0 -and $null -eq $cellObj) { return }

@{
  progId = $usedProgId
  fullName = [string]$wb.FullName
  workbookName = [string]$wb.Name
  sheet = [string]$sh.Name
  zoomPct = [Math]::Round($zoomPct, 2)
  coordSpace = $usedSpace
  floatingObjects = @($floating)
  cell = $cellObj
} | ConvertTo-Json -Compress -Depth 6
"#;

fn format_ps_string_array(items: &[&str]) -> String {
    let inner: Vec<String> = items
        .iter()
        .map(|s| format!("'{}'", s.replace('\'', "''")))
        .collect();
    format!("@({})", inner.join(", "))
}

/// Builds the strictly read-only Excel / WPS tap script (floating ChartObjects/Shapes priority + cell fallback).
#[allow(clippy::too_many_arguments)]
pub fn build_excel_tap_script(
    exe_name: &str,
    hx: i32,
    hy: i32,
    px: i32,
    py: i32,
    lx: i32,
    ly: i32,
    bounds_phys: (i32, i32, i32, i32),
    bounds_hwnd: (i32, i32, i32, i32),
    bounds_div: (i32, i32, i32, i32),
    dpi_scale: f64,
    cache_key: &str,
) -> String {
    let progs_ps = format_ps_string_array(excel_com_prog_ids_for_exe(exe_name));
    let safe_key = cache_key.replace('\'', "''");
    let scale = sanitize_dpi_scale(dpi_scale);
    let (wl, wt, wr, wb) = bounds_phys;
    let (hwl, hwt, hwr, hwb) = bounds_hwnd;
    let (lwl, lwt, lwr, lwb) = bounds_div;
    format!(
        "& {{\n$__atp_progs = {progs_ps}\n$__atp_cache_key = '{safe_key}'\n$__atp_scale = {scale}\n$__atp_hx = {hx}; $__atp_hy = {hy}; $__atp_px = {px}; $__atp_py = {py}; $__atp_lx = {lx}; $__atp_ly = {ly}\n$__atp_wl = {wl}; $__atp_wt = {wt}; $__atp_wr = {wr}; $__atp_wb = {wb}\n$__atp_hwl = {hwl}; $__atp_hwt = {hwt}; $__atp_hwr = {hwr}; $__atp_hwb = {hwb}\n$__atp_lwl = {lwl}; $__atp_lwt = {lwt}; $__atp_lwr = {lwr}; $__atp_lwb = {lwb}\n{EXCEL_COM_SHARED_HELPERS_PS}\n{EXCEL_TAP_BODY_PS}\n}}"
    )
}

/// Builds the strictly read-only Excel / WPS range drag script (zero selection mutation, `RPC_E_CALL_REJECTED` retry).
#[allow(clippy::too_many_arguments)]
pub fn build_excel_range_script(
    exe_name: &str,
    p1_hwnd: (i32, i32),
    p1_phys: (i32, i32),
    p1_div: (i32, i32),
    p2_hwnd: (i32, i32),
    p2_phys: (i32, i32),
    p2_div: (i32, i32),
    bounds_phys: (i32, i32, i32, i32),
    bounds_hwnd: (i32, i32, i32, i32),
    bounds_div: (i32, i32, i32, i32),
    dpi_scale: f64,
    cache_key: &str,
) -> String {
    let progs_ps = format_ps_string_array(excel_com_prog_ids_for_exe(exe_name));
    let safe_key = cache_key.replace('\'', "''");
    let scale = sanitize_dpi_scale(dpi_scale);
    let (wl, wt, wr, wb) = bounds_phys;
    let (hwl, hwt, hwr, hwb) = bounds_hwnd;
    let (lwl, lwt, lwr, lwb) = bounds_div;
    format!(
        "& {{\n$__atp_progs = {progs_ps}\n$__atp_cache_key = '{safe_key}'\n$__atp_scale = {scale}\n$__atp_hx1 = {}; $__atp_hy1 = {}; $__atp_px1 = {}; $__atp_py1 = {}; $__atp_lx1 = {}; $__atp_ly1 = {}\n$__atp_hx2 = {}; $__atp_hy2 = {}; $__atp_px2 = {}; $__atp_py2 = {}; $__atp_lx2 = {}; $__atp_ly2 = {}\n$__atp_wl = {wl}; $__atp_wt = {wt}; $__atp_wr = {wr}; $__atp_wb = {wb}\n$__atp_hwl = {hwl}; $__atp_hwt = {hwt}; $__atp_hwr = {hwr}; $__atp_hwb = {hwb}\n$__atp_lwl = {lwl}; $__atp_lwt = {lwt}; $__atp_lwr = {lwr}; $__atp_lwb = {lwb}\n{EXCEL_COM_SHARED_HELPERS_PS}\n{EXCEL_RANGE_BODY_PS}\n}}",
        p1_hwnd.0, p1_hwnd.1, p1_phys.0, p1_phys.1, p1_div.0, p1_div.1,
        p2_hwnd.0, p2_hwnd.1, p2_phys.0, p2_phys.1, p2_div.0, p2_div.1,
    )
}

/// COM-backed Excel / WPS Spreadsheets single-point pick at physical `(x, y)` via persistent STA broker.
///
/// Hit-tests floating `ChartObjects` and `Shapes` FIRST; falls back to read-only single cell
/// (with `MergeArea` expansion and row/column headers) when no floating object is under `(x, y)`.
#[allow(clippy::too_many_arguments)]
pub fn pick_excel_at(
    broker: &BrokerClient,
    root_hwnd: HWND,
    target_pid: Option<u32>,
    exe_name: &str,
    x: i32,
    y: i32,
    dpi_scale: f64,
) -> Option<ExcelPickOutcome> {
    let scale = sanitize_dpi_scale(dpi_scale);
    let (hx, hy) = physical_to_window_logical(root_hwnd, x, y, scale);
    let lx = ((x as f64) / scale).round() as i32;
    let ly = ((y as f64) / scale).round() as i32;

    let (wl, wt, wr, wb) = query_window_bounds_tuple(root_hwnd);
    let (hwl, hwt) = physical_to_window_logical(root_hwnd, wl, wt, scale);
    let (hwr, hwb) = physical_to_window_logical(root_hwnd, wr, wb, scale);
    let lwl = ((wl as f64) / scale).round() as i32;
    let lwt = ((wt as f64) / scale).round() as i32;
    let lwr = ((wr as f64) / scale).round() as i32;
    let lwb = ((wb as f64) / scale).round() as i32;

    let prog_id = excel_com_prog_ids_for_exe(exe_name)[0].to_string();
    let cache_key = excel_com_cache_key(exe_name, target_pid);
    let script = build_excel_tap_script(
        exe_name,
        hx,
        hy,
        x,
        y,
        lx,
        ly,
        (wl, wt, wr, wb),
        (hwl, hwt, hwr, hwb),
        (lwl, lwt, lwr, lwb),
        scale,
        &cache_key,
    );

    let resp = broker.call_office_com(ComScriptReq {
        prog_id,
        target_pid,
        script,
        timeout_ms: EXCEL_TAP_TIMEOUT_MS,
        cache_key: Some(cache_key),
    });
    if !resp.ok || resp.text.trim().is_empty() {
        if let Some(err) = resp.error {
            log::debug!("excel_com::pick_excel_at failed: {err}");
        }
        return None;
    }

    let win_rect = query_window_rect_opt(root_hwnd);
    parse_excel_tap_json(&resp.text, root_hwnd, (x, y), win_rect, scale)
}

/// COM-backed Excel / WPS Spreadsheets cell-range / floating-object drag pick between `(x1, y1)` and `(x2, y2)`.
/// Strictly read-only (zero selection mutation) via persistent STA broker with `RPC_E_CALL_REJECTED` retry.
#[allow(clippy::too_many_arguments)]
pub fn pick_excel_range(
    broker: &BrokerClient,
    root_hwnd: HWND,
    target_pid: Option<u32>,
    exe_name: &str,
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
    dpi_scale: f64,
) -> Option<ExcelPickOutcome> {
    let scale = sanitize_dpi_scale(dpi_scale);
    let p1_hwnd = physical_to_window_logical(root_hwnd, x1, y1, scale);
    let p2_hwnd = physical_to_window_logical(root_hwnd, x2, y2, scale);
    let p1_div = (
        ((x1 as f64) / scale).round() as i32,
        ((y1 as f64) / scale).round() as i32,
    );
    let p2_div = (
        ((x2 as f64) / scale).round() as i32,
        ((y2 as f64) / scale).round() as i32,
    );

    let (wl, wt, wr, wb) = query_window_bounds_tuple(root_hwnd);
    let (hwl, hwt) = physical_to_window_logical(root_hwnd, wl, wt, scale);
    let (hwr, hwb) = physical_to_window_logical(root_hwnd, wr, wb, scale);
    let lwl = ((wl as f64) / scale).round() as i32;
    let lwt = ((wt as f64) / scale).round() as i32;
    let lwr = ((wr as f64) / scale).round() as i32;
    let lwb = ((wb as f64) / scale).round() as i32;

    let prog_id = excel_com_prog_ids_for_exe(exe_name)[0].to_string();
    let cache_key = excel_com_cache_key(exe_name, target_pid);
    let script = build_excel_range_script(
        exe_name,
        p1_hwnd,
        (x1, y1),
        p1_div,
        p2_hwnd,
        (x2, y2),
        p2_div,
        (wl, wt, wr, wb),
        (hwl, hwt, hwr, hwb),
        (lwl, lwt, lwr, lwb),
        scale,
        &cache_key,
    );

    let resp = broker.call_office_com(ComScriptReq {
        prog_id,
        target_pid,
        script,
        timeout_ms: EXCEL_RANGE_TIMEOUT_MS,
        cache_key: Some(cache_key),
    });
    if !resp.ok || resp.text.trim().is_empty() {
        log::warn!(
            "excel_com::pick_excel_range returned empty/err (ok={}, err={:?})",
            resp.ok,
            resp.error
        );
        return None;
    }

    let win_rect = query_window_rect_opt(root_hwnd);
    parse_excel_range_json(&resp.text, root_hwnd, (x1, y1), (x2, y2), win_rect, scale)
}

/// Converts an `ExcelPickOutcome` into a standard `AdapterOutput` with refined `display_name`,
/// `CapturedGeometry::Rect`, structured chart/shape/cell lines, and live-edit MCP guidance.
pub fn outcome_to_adapter_output(outcome: &ExcelPickOutcome, exe_name: &str) -> AdapterOutput {
    let mut out = AdapterOutput::new("excel_com");
    let is_wps = is_wps_excel_exe(exe_name);

    match outcome {
        ExcelPickOutcome::Floating(f) => {
            out.display_name = Some(f.display_name.clone());
            out.geometry = Some(f.geometry.clone());
            if !f.full_name.is_empty() {
                out.lines
                    .push(format!("office_document_path: {}", f.full_name));
                if Path::new(&f.full_name).exists() {
                    out.paths.push(f.full_name.clone());
                }
                out.badge = Path::new(&f.full_name)
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string());
            } else if !f.workbook_name.is_empty() {
                out.badge = Some(f.workbook_name.clone());
            }
            if !f.prog_id.is_empty() {
                out.lines.push(format!("office_prog_id: {}", f.prog_id));
            }
            if !f.sheet.is_empty() {
                out.lines.push(format!("excel_sheet: {}", f.sheet));
            }
            let kind_str = match f.kind {
                ExcelFloatingKind::Chart => "chart",
                ExcelFloatingKind::Shape => "shape",
            };
            out.lines.push(format!("excel_floating_kind: {kind_str}"));
            out.lines.push(format!(
                "excel_object_name: {} (type={})",
                f.object_name, f.shape_type
            ));
            if !f.chart_title.is_empty() {
                out.lines
                    .push(format!("excel_chart_title: {}", f.chart_title));
            }
            if !f.chart_type_name.is_empty() {
                out.lines
                    .push(format!("excel_chart_type: {}", f.chart_type_name));
            }
            if !f.source_ranges.is_empty() {
                out.lines.push(format!(
                    "excel_chart_source_ranges: {}",
                    f.source_ranges.join(", ")
                ));
            }
            if !f.series.is_empty() {
                out.lines.push("excel_chart_series:".to_string());
                for (i, s) in f.series.iter().enumerate() {
                    let s_name = if s.name.is_empty() {
                        format!("Series{}", i + 1)
                    } else {
                        s.name.clone()
                    };
                    out.lines.push(format!("  [{}] {}: {}", i + 1, s_name, s.formula));
                }
            }
            if !f.text.is_empty() {
                out.lines.push(format!("excel_shape_text:\n{}", f.text));
            }
            if !f.top_left_cell.is_empty() && !f.bottom_right_cell.is_empty() {
                out.lines.push(format!(
                    "excel_anchor_cells: {}:{}",
                    f.top_left_cell, f.bottom_right_cell
                ));
            }
            let doc_id = if !f.full_name.is_empty() {
                f.full_name.as_str()
            } else {
                f.workbook_name.as_str()
            };
            let locator = format!("{doc_id} | {}!{}", f.sheet, f.object_name);
            out.lines
                .extend(format_live_edit_guidance("excel", is_wps, &locator));
        }
        ExcelPickOutcome::CellOrRange(c) => {
            out.display_name = Some(c.display_name.clone());
            out.geometry = c.geometry.clone();
            if !c.full_name.is_empty() {
                out.lines
                    .push(format!("office_document_path: {}", c.full_name));
                if Path::new(&c.full_name).exists() {
                    out.paths.push(c.full_name.clone());
                }
                out.badge = Path::new(&c.full_name)
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string());
            } else if !c.workbook_name.is_empty() {
                out.badge = Some(c.workbook_name.clone());
            }
            if !c.prog_id.is_empty() {
                out.lines.push(format!("office_prog_id: {}", c.prog_id));
            }
            if !c.sheet.is_empty() {
                out.lines.push(format!("excel_sheet: {}", c.sheet));
            }
            out.lines.push(format!(
                "excel_address: {} ({} rows × {} cols)",
                c.address, c.rows, c.cols
            ));
            if !c.col_header.is_empty() {
                out.lines.push(format!("excel_col_header: {}", c.col_header));
            }
            if !c.row_header.is_empty() {
                out.lines.push(format!("excel_row_header: {}", c.row_header));
            }
            if !c.display_text.is_empty() {
                out.lines
                    .push(format!("excel_display_text: {}", c.display_text));
            }
            if !c.formula.is_empty() {
                out.lines.push(format!("excel_formula: {}", c.formula));
            }
            if !c.table_preview.is_empty() {
                out.lines
                    .push(format!("excel_table_preview:\n{}", c.table_preview));
            }
            if !c.formulas_preview.is_empty() {
                out.lines
                    .push(format!("excel_formulas: {}", c.formulas_preview));
            }
            let doc_id = if !c.full_name.is_empty() {
                c.full_name.as_str()
            } else {
                c.workbook_name.as_str()
            };
            let locator = format!("{doc_id} | {}", c.display_name);
            out.lines
                .extend(format_live_edit_guidance("excel", is_wps, &locator));
        }
    }

    out
}

/// Standard deep adapter entry point for Excel / WPS Spreadsheets (usable by `office::run`, red doodle, etc.).
pub fn run_excel_adapter(ctx: &AdapterContext) -> Option<AdapterOutput> {
    let root_hwnd = HWND(ctx.hwnd as *mut std::ffi::c_void);
    let pid = (ctx.proc_meta.pid != 0).then_some(ctx.proc_meta.pid);
    let exe = ctx.proc_meta.exe_name.as_str();

    let outcome = if let Some(bbox) = ctx.selection_bbox {
        let p1 = (bbox.x + 2, bbox.y + 2);
        let p2 = (bbox.x + bbox.w - 2, bbox.y + bbox.h - 2);
        let scale = if !root_hwnd.0.is_null() {
            dpi_scale_for_hwnd(root_hwnd)
        } else {
            dpi_scale_for_point(p1.0, p1.1)
        };
        pick_excel_range(&ctx.broker, root_hwnd, pid, exe, p1.0, p1.1, p2.0, p2.1, scale)
    } else if let Some((x, y)) = ctx.tap_point {
        let scale = if !root_hwnd.0.is_null() {
            dpi_scale_for_hwnd(root_hwnd)
        } else {
            dpi_scale_for_point(x, y)
        };
        pick_excel_at(&ctx.broker, root_hwnd, pid, exe, x, y, scale)
    } else {
        let center = query_window_rect_opt(root_hwnd)
            .map(|r| (r.x + r.w / 2, r.y + r.h / 2))?;
        let scale = dpi_scale_for_hwnd(root_hwnd);
        pick_excel_at(&ctx.broker, root_hwnd, pid, exe, center.0, center.1, scale)
    }?;

    Some(outcome_to_adapter_output(&outcome, exe))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excel_prog_ids_strictly_isolate_ms_excel_from_wps_et() {
        assert_eq!(excel_com_prog_ids_for_exe("excel.exe"), &["Excel.Application"]);
        assert_eq!(excel_com_prog_ids_for_exe("EXCEL.EXE"), &["Excel.Application"]);
        assert_eq!(
            excel_com_prog_ids_for_exe("et.exe"),
            &["KET.Application", "Ket.Application"]
        );
        assert_eq!(
            excel_com_prog_ids_for_exe("wps.exe"),
            &["KET.Application", "Ket.Application"]
        );
    }

    #[test]
    fn floating_chart_and_shape_take_priority_over_underlying_cells() {
        // Both a floating ChartObject ("季度营收趋势") and an underlying cell ("H6") are present
        // at tap point (720, 420). The floating chart MUST beat the underlying cell!
        let win_rect = Some(ScreenRect {
            x: 0,
            y: 0,
            w: 1920,
            h: 1080,
        });
        let raw_chart_json = serde_json::json!({
            "progId": "Excel.Application",
            "fullName": r"D:\finance\q1.xlsx",
            "workbookName": "q1.xlsx",
            "sheet": "Sheet1",
            "zoomPct": 100.0,
            "coordSpace": "physical",
            "floatingObjects": [
                {
                    "kind": "chart",
                    "name": "Chart 1",
                    "shapeId": 12,
                    "shapeType": "Chart",
                    "chartTitle": "季度营收趋势",
                    "chartTypeId": 51,
                    "series": [
                        {
                            "name": "实际营收",
                            "formula": "=SERIES(Sheet1!$B$1,Sheet1!$A$2:$A$5,Sheet1!$B$2:$B$5,1)"
                        },
                        {
                            "name": "目标营收",
                            "formula": "=SERIES('Q1 汇总'!$C$1,'Q1 汇总'!$A$2:$A$5,'Q1 汇总'!$C$2:$C$5,2)"
                        }
                    ],
                    "zOrder": 3,
                    "leftPt": 240.0,
                    "topPt": 90.0,
                    "widthPt": 360.0,
                    "heightPt": 216.0,
                    "p2sRect": { "x": 520, "y": 280, "w": 480, "h": 288 },
                    "originX": 200.0,
                    "originY": 160.0,
                    "directHit": false,
                    "topLeftCell": "F5",
                    "bottomRightCell": "L18"
                }
            ],
            "cell": {
                "address": "H6",
                "isRange": false,
                "rows": 1,
                "cols": 1,
                "displayText": "1234",
                "value": "1234",
                "screenRect": { "x": 680, "y": 400, "w": 80, "h": 24 },
                "coordSpace": "physical",
                "rectMethod": "p2s_verified"
            }
        })
        .to_string();

        let outcome =
            parse_excel_tap_json(&raw_chart_json, HWND::default(), (720, 420), win_rect, 1.0)
                .expect("should resolve floating chart");

        match &outcome {
            ExcelPickOutcome::Floating(f) => {
                assert_eq!(f.kind, ExcelFloatingKind::Chart);
                assert_eq!(f.display_name, "季度营收趋势");
                assert_eq!(f.chart_type_name, "簇状柱形图 (ColumnClustered)");
                assert_eq!(f.series.len(), 2);
                assert_eq!(
                    f.source_ranges,
                    vec![
                        "Sheet1!B1",
                        "Sheet1!A2:A5",
                        "Sheet1!B2:B5",
                        "'Q1 汇总'!C1",
                        "'Q1 汇总'!A2:A5",
                        "'Q1 汇总'!C2:C5",
                    ]
                );
                assert_eq!(
                    f.screen_rect,
                    ScreenRect {
                        x: 520,
                        y: 280,
                        w: 480,
                        h: 288
                    }
                );
                assert_eq!(
                    f.geometry,
                    CapturedGeometry::Rect {
                        rect: f.screen_rect
                    }
                );
            }
            other => panic!("expected Floating chart, got {other:?}"),
        }

        let adapter_out = outcome_to_adapter_output(&outcome, "excel.exe");
        assert_eq!(adapter_out.display_name.as_deref(), Some("季度营收趋势"));
        assert!(adapter_out.geometry.is_some());
        assert!(adapter_out
            .lines
            .iter()
            .any(|l| l.contains("excel_chart_source_ranges: Sheet1!B1")));

        // Tap OUTSIDE the chart at (700, 700) when cell is at (700, 700) -> falls back to cell!
        let cell_only_json = serde_json::json!({
            "progId": "Excel.Application",
            "fullName": r"D:\finance\q1.xlsx",
            "workbookName": "q1.xlsx",
            "sheet": "Sheet1",
            "zoomPct": 100.0,
            "coordSpace": "physical",
            "floatingObjects": [
                {
                    "kind": "shape",
                    "name": "标注框 1",
                    "shapeId": 7,
                    "shapeType": "TextBox",
                    "text": "重点增长项",
                    "zOrder": 2,
                    "leftPt": 100.0,
                    "topPt": 60.0,
                    "widthPt": 150.0,
                    "heightPt": 60.0,
                    "p2sRect": { "x": 300, "y": 240, "w": 200, "h": 80 },
                    "directHit": false
                }
            ],
            "cell": {
                "address": "$E$3",
                "isRange": false,
                "rows": 1,
                "cols": 1,
                "displayText": "¥58,000",
                "value": "58000",
                "formula": "=SUM(E1:E2)",
                "screenRect": { "x": 660, "y": 688, "w": 80, "h": 24 },
                "coordSpace": "physical",
                "rectMethod": "p2s_verified"
            }
        })
        .to_string();

        // Hit inside the floating TextBox -> Shape wins over underlying cell
        let shape_hit =
            parse_excel_tap_json(&cell_only_json, HWND::default(), (380, 270), win_rect, 1.0)
                .expect("floating shape should win when cursor is inside it");
        match shape_hit {
            ExcelPickOutcome::Floating(s) => {
                assert_eq!(s.kind, ExcelFloatingKind::Shape);
                assert_eq!(s.display_name, "标注框 1");
                assert_eq!(s.text, "重点增长项");
            }
            other => panic!("expected Floating shape, got {other:?}"),
        }

        // Hit outside the floating TextBox -> clean cell fallback with prefix-free display_name
        let cell_hit =
            parse_excel_tap_json(&cell_only_json, HWND::default(), (700, 700), win_rect, 1.0)
                .expect("cell fallback should succeed outside floating shape");
        match cell_hit {
            ExcelPickOutcome::CellOrRange(c) => {
                assert_eq!(c.display_name, "E3");
                assert!(!c.display_name.contains("表格"));
                assert_eq!(c.formula, "=SUM(E1:E2)");
                assert_eq!(
                    c.geometry,
                    Some(CapturedGeometry::Rect {
                        rect: ScreenRect {
                            x: 660,
                            y: 688,
                            w: 80,
                            h: 24
                        }
                    })
                );
            }
            other => panic!("expected CellOrRange, got {other:?}"),
        }
    }

    #[test]
    fn excel_range_display_name_is_prefix_free_and_parses_series_formulas() {
        assert_eq!(
            format_excel_cell_display_name("Sheet1", "$E$3:$E$8"),
            "E3:E8"
        );
        assert_eq!(format_excel_cell_display_name("营收汇总", "营收汇总!B2:D10"), "B2:D10");
        assert_eq!(format_excel_cell_display_name("", "E3:E8"), "E3:E8");

        let range_json = serde_json::json!({
            "progId": "KET.Application",
            "fullName": r"D:\work\budget.xlsx",
            "workbookName": "budget.xlsx",
            "sheet": "Sheet1",
            "zoomPct": 100.0,
            "coordSpace": "physical",
            "floatingObjects": [],
            "cell": {
                "address": "E3:E8",
                "isRange": true,
                "rows": 6,
                "cols": 1,
                "tablePreview": "Headers(Row1): 金额\n100\n200",
                "formulasPreview": "E8 = =SUM(E3:E7)",
                "screenRect": { "x": 500, "y": 300, "w": 90, "h": 144 },
                "coordSpace": "physical",
                "rectMethod": "p2s_verified"
            }
        })
        .to_string();

        let range_out = parse_excel_range_json(
            &range_json,
            HWND::default(),
            (510, 310),
            (580, 435),
            None,
            1.0,
        )
        .expect("should parse Excel range");
        assert_eq!(range_out.display_name(), "E3:E8");
        assert!(!range_out.display_name().starts_with("表格"));
        assert!(matches!(
            range_out.geometry(),
            Some(CapturedGeometry::Rect {
                rect: ScreenRect {
                    x: 500,
                    y: 300,
                    w: 90,
                    h: 144
                }
            })
        ));

        // Verify union series formula extraction
        let union_ranges = extract_series_source_ranges(
            r#"=SERIES("合计",(Sheet1!$A$2:$A$4,Sheet1!$A$6:$A$8),Sheet1!$B$2:$B$8,1)"#,
        );
        assert_eq!(
            union_ranges,
            vec!["Sheet1!A2:A4", "Sheet1!A6:A8", "Sheet1!B2:B8"]
        );
    }

    #[test]
    fn excel_com_scripts_include_rpc_retry_have_zero_select_and_zero_exit() {
        let tap_script = build_excel_tap_script(
            "excel.exe",
            400,
            300,
            600,
            450,
            400,
            300,
            (0, 0, 1920, 1080),
            (0, 0, 1280, 720),
            (0, 0, 1280, 720),
            1.5,
            "excel:Excel.Application:1001",
        );
        let range_script = build_excel_range_script(
            "et.exe",
            (400, 300),
            (600, 450),
            (400, 300),
            (600, 500),
            (900, 750),
            (600, 500),
            (0, 0, 1920, 1080),
            (0, 0, 1280, 720),
            (0, 0, 1280, 720),
            1.5,
            "excel:KET.Application:2002",
        );

        for (name, script) in [("tap", &tap_script), ("range", &range_script)] {
            let lower = script.to_ascii_lowercase();
            assert!(
                !lower.contains(".select("),
                "{name} script must never invoke selection-mutating .Select()"
            );
            assert!(
                !lower.contains("exit 0"),
                "{name} script must never call exit 0 inside persistent STA host"
            );
            assert!(
                script.contains("RPC_E_CALL_REJECTED") && script.contains("0x80010001"),
                "{name} script must include RPC_E_CALL_REJECTED retry logic"
            );
            assert!(
                script.contains("ChartObjects") && script.contains("Shapes"),
                "{name} script must inspect floating ChartObjects and Shapes"
            );
            assert!(
                script.contains("ATP_COM_CACHE"),
                "{name} script must reuse persistent STA host ATP_COM_CACHE"
            );
        }

        // Verify strict ProgID isolation
        assert!(tap_script.contains("'Excel.Application'"));
        assert!(!tap_script.contains("KET.Application"));
        assert!(range_script.contains("'KET.Application'"));
        assert!(!range_script.contains("'Excel.Application'"));
    }

    #[test]
    fn wps_raw_points_floating_chart_projects_accurately_at_150_dpi() {
        // WPS Spreadsheets raw-points bug: p2s returns origin + raw_pt instead of scaled px.
        // Chart at leftPt=120, topPt=60, widthPt=300, heightPt=180 at 150% DPI, 100% zoom:
        // Expected physical size = 300 * (96/72) * 1.5 = 600px, 180 * 2 = 360px.
        // VisibleRange starts at (0pt, 0pt) -> physical screen (200, 160).
        // True physical chart box = [200 + 240, 160 + 120, 600, 360] = [440, 280, 600, 360].
        let wps_json = serde_json::json!({
            "progId": "KET.Application",
            "fullName": r"D:\wps\sales.xlsx",
            "workbookName": "sales.xlsx",
            "sheet": "销售明细",
            "zoomPct": 100.0,
            "coordSpace": "physical",
            "floatingObjects": [
                {
                    "kind": "chart",
                    "name": "图表 1",
                    "shapeType": "Chart",
                    "chartTitle": "月度销量对比",
                    "chartTypeId": 4,
                    "series": [{ "name": "销量", "formula": "=SERIES(销售明细!$B$1,销售明细!$A$2:$A$13,销售明细!$B$2:$B$13,1)" }],
                    "zOrder": 1,
                    "leftPt": 120.0,
                    "topPt": 60.0,
                    "widthPt": 300.0,
                    "heightPt": 180.0,
                    "p2sRect": { "x": 320, "y": 220, "w": 300, "h": 180 },
                    "originX": 200.0,
                    "originY": 160.0,
                    "vrLeftPt": 0.0,
                    "vrTopPt": 0.0,
                    "vrScreenX": 200.0,
                    "vrScreenY": 160.0,
                    "directHit": false
                }
            ],
            "cell": null
        })
        .to_string();

        let win = Some(ScreenRect {
            x: 0,
            y: 0,
            w: 2560,
            h: 1440,
        });
        let parsed = parse_excel_tap_json(&wps_json, HWND::default(), (700, 450), win, 1.5)
            .expect("should project WPS raw-pt floating chart at 150% DPI");
        match parsed {
            ExcelPickOutcome::Floating(f) => {
                assert_eq!(f.display_name, "月度销量对比");
                assert_eq!(f.chart_type_name, "折线图 (Line)");
                assert_eq!(
                    f.screen_rect,
                    ScreenRect {
                        x: 440,
                        y: 280,
                        w: 600,
                        h: 360
                    }
                );
            }
            other => panic!("expected Floating, got {other:?}"),
        }
    }

    #[test]
    fn ps51_excel_retry_and_floating_collector_work_end_to_end() {
        let mock_ps = format!(
            r#"
{EXCEL_COM_SHARED_HELPERS_PS}
$script:attempts = 0
$res = Invoke-ComRetry {{
  $script:attempts++
  if ($script:attempts -eq 1) {{
    throw (New-Object System.Runtime.InteropServices.COMException('RPC_E_CALL_REJECTED (0x80010001)', -2147418111))
  }}
  'recovered'
}}
$mockWin = [pscustomobject]@{{ Zoom = 100; Panes = [pscustomobject]@{{ Count = 1 }} }}
$mockWin | Add-Member -MemberType ScriptMethod -Name PointsToScreenPixelsX -Value {{ param([double]$pt) [int][Math]::Round(200.0 + $pt * 1.333333) }}
$mockWin | Add-Member -MemberType ScriptMethod -Name PointsToScreenPixelsY -Value {{ param([double]$pt) [int][Math]::Round(160.0 + $pt * 1.333333) }}

$mockSer = [pscustomobject]@{{ Name = '营收'; Formula = '=SERIES(Sheet1!$B$1,Sheet1!$A$2:$A$5,Sheet1!$B$2:$B$5,1)' }}
$mockSc = [pscustomobject]@{{ Count = 1 }}
$mockSc | Add-Member -MemberType ScriptMethod -Name Item -Value {{ param($i) $mockSer }}
$mockChart = [pscustomobject]@{{ HasTitle = $true; ChartTitle = [pscustomobject]@{{ Text = '年度趋势' }}; ChartType = 51 }}
$mockChart | Add-Member -MemberType ScriptMethod -Name SeriesCollection -Value {{ $mockSc }}
$mockCo = [pscustomobject]@{{ Visible = $true; Name = 'Chart 1'; Left = 120.0; Top = 60.0; Width = 300.0; Height = 180.0; ZOrder = 2; Chart = $mockChart }}
$mockCharts = [pscustomobject]@{{ Count = 1 }}
$mockCharts | Add-Member -MemberType ScriptMethod -Name Item -Value {{ param($i) $mockCo }}

$mockSh = [pscustomobject]@{{ Name = 'Sheet1'; Shapes = [pscustomobject]@{{ Count = 0 }} }}
$mockSh | Add-Member -MemberType ScriptMethod -Name ChartObjects -Value {{ $mockCharts }}
$floating = @(Collect-ExcelFloatingObjects $mockWin $mockSh 'Chart 1')
@{{ attempts = $script:attempts; res = $res; count = $floating.Count; first = $floating[0] }} | ConvertTo-Json -Compress -Depth 6
"#
        );
        let out = crate::broker::execute_ps51_local(&mock_ps, 5000)
            .expect("mock PS5.1 Excel retry + floating collector should succeed");
        let v: serde_json::Value = serde_json::from_str(&out).expect("valid JSON");
        assert_eq!(v["attempts"].as_i64(), Some(2));
        assert_eq!(v["res"].as_str(), Some("recovered"));
        assert_eq!(v["count"].as_i64(), Some(1));
        assert_eq!(v["first"]["kind"].as_str(), Some("chart"));
        assert_eq!(v["first"]["chartTitle"].as_str(), Some("年度趋势"));
        assert_eq!(v["first"]["directHit"].as_bool(), Some(true));
        assert_eq!(v["first"]["p2sRect"]["w"].as_i64(), Some(400));
    }

    #[test]
    fn ps51_get_excel_address_supports_two_arg_zero_arg_property_and_non_range() {
        let tap_script = build_excel_tap_script(
            "et.exe", 400, 300, 600, 450, 400, 300,
            (0, 0, 1920, 1080), (0, 0, 1280, 720), (0, 0, 1280, 720), 1.5, "excel:KET.Application:1",
        );
        let range_script = build_excel_range_script(
            "et.exe", (400, 300), (600, 450), (400, 300), (600, 500), (900, 750), (600, 500),
            (0, 0, 1920, 1080), (0, 0, 1280, 720), (0, 0, 1280, 720), 1.5, "excel:KET.Application:1",
        );
        for s in [&tap_script, &range_script] {
            assert!(s.contains("Get-ExcelAddress"));
            assert_eq!(s.matches(".Address($false, $false)").count(), 1);
        }

        let mock_ps = format!(
            r#"
{EXCEL_COM_SHARED_HELPERS_PS}
$r2 = [pscustomobject]@{{}}
$r2 | Add-Member -MemberType ScriptMethod -Name Address -Value {{ param($a, $b) 'B3:D8' }}

$r0 = [pscustomobject]@{{}}
$r0 | Add-Member -MemberType ScriptMethod -Name Address -Value {{
  if ($args.Count -gt 0) {{ throw '找不到“Address”的重载，参数计数为:“2”。' }}
  '$C$5:$E$9'
}}

$rp = [pscustomobject]@{{ Address = '$A$1' }}
$rFallback = [pscustomobject]@{{
  Row = 3
  Column = 5
  Rows = [pscustomobject]@{{ Count = 6 }}
  Columns = [pscustomobject]@{{ Count = 2 }}
}}
$rFallbackSingle = [pscustomobject]@{{
  Row = 7
  Column = 28
  Rows = [pscustomobject]@{{ Count = 1 }}
  Columns = [pscustomobject]@{{ Count = 1 }}
}}
$nonRange = [pscustomobject]@{{ Name = 'Chart 1' }}

@{{
  twoArg = (Get-ExcelAddress $r2)
  zeroArg = (Get-ExcelAddress $r0)
  prop = (Get-ExcelAddress $rp)
  rowColRange = (Get-ExcelAddress $rFallback)
  rowColSingle = (Get-ExcelAddress $rFallbackSingle)
  colAA = (ConvertTo-ExcelColName 27)
  nonRange = (Get-ExcelAddress $nonRange)
}} | ConvertTo-Json -Compress
"#
        );
        let out = crate::broker::execute_ps51_local(&mock_ps, 5000)
            .expect("PS 5.1 Get-ExcelAddress test should succeed");
        let v: serde_json::Value = serde_json::from_str(out.trim()).expect("valid JSON");
        assert_eq!(v["twoArg"].as_str(), Some("B3:D8"));
        assert_eq!(v["zeroArg"].as_str(), Some("C5:E9"));
        assert_eq!(v["prop"].as_str(), Some("A1"));
        assert_eq!(v["rowColRange"].as_str(), Some("E3:F8"));
        assert_eq!(v["rowColSingle"].as_str(), Some("AB7"));
        assert_eq!(v["colAA"].as_str(), Some("AA"));
        assert_eq!(v["nonRange"].as_str(), Some(""));
    }
}
