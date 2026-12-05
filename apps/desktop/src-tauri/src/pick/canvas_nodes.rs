//! Visual canvas node detection engine for owner-drawn / WebGL whiteboards & slides
//! (Figma, XMind, 飞书演示/白板, Canva 可画, Miro, Excalidraw, ProcessOn, etc.) where
//! UIA exposes zero foreground child controls inside the viewport.
//!
//! Pipeline:
//! 1. Estimate dominant canvas background color and compute max-channel RGB Sobel edge gradients.
//! 2. Extract candidate card regions from two complementary pathways (applying DPI-scaled
//!    morphological erosion before connected-component labeling so thin connector arrows
//!    `--->` NEVER fuse distinct flowchart cards into one giant blob):
//!    - Closed-contour interiors (`edge_enclosed`, catches both filled & hollow stroked cards)
//!    - Background-contrast filled masks (`fill_solid`, catches borderless / clipped cards)
//! 3. Peel outer backdrop frames (`> 75%` of region, e.g. Figma artboard or Feishu slide border)
//!    to inspect cards inside while filtering `> 85%` full-region backdrops.
//! 4. Trim soft drop-shadow aprons, merge shadow slivers & nested sub-badges, enforce
//!    `< 24×18dip` anti-speckle and `> 85%` backdrop thresholds, and optionally filter by Lasso polygon.
//! 5. Sort surviving nodes in topological reading order (row bands top->bottom, left->right within row),
//!    run batch `winrt_ocr::ocr_regions`, and emit `CapturedGeometry::MultiNode` + refined display name.

use crate::captures::{RawScreenCapture, ScreenRect};
use crate::pick::types::CapturedGeometry;
use crate::pick::winrt_ocr::{self, OcrStatus};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

/// Minimum card width in logical DIPs (anti-speckle threshold).
pub const MIN_NODE_WIDTH_DIP: f32 = 24.0;
/// Minimum card height in logical DIPs (anti-speckle threshold).
pub const MIN_NODE_HEIGHT_DIP: f32 = 18.0;
/// Maximum card area percentage relative to the selected region (`> 85%` rejected as backdrop).
pub const MAX_BACKDROP_AREA_PCT: i64 = 85;
/// Hard cap on returned nodes per selection to keep OCR latency bounded.
pub const MAX_CANVAS_NODES: usize = 32;
/// Default wall-clock OCR budget (ms) for batch node text recognition.
pub const DEFAULT_CANVAS_OCR_TIMEOUT_MS: u64 = 1200;

/// RGB Sobel `|Gx| + |Gy|` threshold separating crisp card borders from blurry drop shadows.
const EDGE_GRAD_THRESH: u16 = 24;

/// Optional configuration for canvas node detection.
#[derive(Debug, Clone)]
pub struct CanvasDetectOptions<'a> {
    /// Virtual-screen origin `(origin_x, origin_y)` corresponding to pixel `(0, 0)` of `raw_rgba`.
    /// When `None`, auto-inferred as `(region_rect.x, region_rect.y)` if `raw_rgba` matches
    /// `region_rect` dimensions, otherwise `(0, 0)`.
    pub image_origin: Option<(i32, i32)>,
    /// Optional app label (e.g. `"Figma"`, `"XMind"`, `"飞书演示"`, `"Canva"`) used to build the
    /// refined capsule display name such as `"Figma·3个节点"`.
    pub app_name: Option<&'a str>,
    /// Wall-clock timeout in milliseconds for batch WinRT OCR (`0` skips OCR cleanly).
    pub ocr_timeout_ms: u64,
}

impl Default for CanvasDetectOptions<'_> {
    fn default() -> Self {
        Self {
            image_origin: None,
            app_name: None,
            ocr_timeout_ms: DEFAULT_CANVAS_OCR_TIMEOUT_MS,
        }
    }
}

/// Single visual node detected inside a canvas region.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CanvasNode {
    /// 1-based topological reading order (`1..=N`).
    pub index: usize,
    /// 0-based visual row band index (top -> bottom).
    pub row: usize,
    /// 0-based column index within its row band (left -> right).
    pub col: usize,
    /// Bounding rectangle in the same coordinate space as `region_rect`.
    pub rect: ScreenRect,
    /// Full OCR-extracted text inside this node (empty if blank / skipped / unavailable).
    pub text: String,
    /// Compact single-line display label (first non-empty OCR line or `"节点N"` fallback).
    pub label: String,
    /// WinRT OCR outcome status for this node.
    pub ocr_status: OcrStatus,
}

/// Complete structured output of canvas node detection.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CanvasNodesResult {
    /// Detected nodes sorted in topological reading order (left -> right, top -> bottom).
    pub nodes: Vec<CanvasNode>,
    /// Ready-to-render `CapturedGeometry::MultiNode` (`None` when 0 nodes were detected).
    pub geometry: Option<CapturedGeometry>,
    /// Refined capsule display name (e.g. `"Figma·3个节点"` or `"画布·3个节点"`).
    pub display_name: String,
    /// Structured summary lines ready to embed into a `[DSB-PICK]` capsule body.
    pub summary_lines: Vec<String>,
    /// Compact topological flow overview (e.g. `"1. 需求评审 -> 2. 方案设计 -> 3. 研发上线"`).
    pub flow_summary: String,
    /// Count of raw candidate blobs rejected by the `< 24×18dip` anti-speckle gate.
    pub filtered_small_count: usize,
    /// Count of raw candidate blobs rejected by the `> 85%` full-region backdrop gate.
    pub filtered_backdrop_count: usize,
}

impl CanvasNodesResult {
    fn empty(app_name: Option<&str>, filtered_small: usize, filtered_backdrop: usize) -> Self {
        let display_name = match app_name.map(str::trim).filter(|s| !s.is_empty()) {
            Some(app) => format!("{app}·画布区域"),
            None => "画布区域".to_string(),
        };
        Self {
            nodes: Vec::new(),
            geometry: None,
            display_name,
            summary_lines: Vec::new(),
            flow_summary: String::new(),
            filtered_small_count: filtered_small,
            filtered_backdrop_count: filtered_backdrop,
        }
    }
}

/// Infers a clean canvas application badge name from process executable and window title
/// (e.g. Figma, XMind, 飞书演示, 飞书白板, Canva, Miro, Excalidraw, ProcessOn, BoardMix).
pub fn infer_canvas_app_label(exe_name: &str, window_title: &str) -> Option<&'static str> {
    let combined = format!(
        "{} {}",
        exe_name.trim().to_ascii_lowercase(),
        window_title.trim().to_ascii_lowercase()
    );
    if combined.contains("figjam") {
        return Some("FigJam");
    }
    if combined.contains("figma") {
        return Some("Figma");
    }
    if combined.contains("xmind") {
        return Some("XMind");
    }
    if combined.contains("canva") || window_title.contains("可画") {
        return Some("Canva");
    }
    let is_feishu = combined.contains("feishu")
        || combined.contains("lark")
        || window_title.contains("飞书");
    if is_feishu {
        if window_title.contains("画板")
            || window_title.contains("白板")
            || combined.contains("board")
        {
            return Some("飞书白板");
        }
        if window_title.contains("思维笔记") || combined.contains("mindnote") {
            return Some("飞书思维笔记");
        }
        return Some("飞书演示");
    }
    if combined.contains("miro") {
        return Some("Miro");
    }
    if combined.contains("excalidraw") {
        return Some("Excalidraw");
    }
    if combined.contains("processon") {
        return Some("ProcessOn");
    }
    if combined.contains("boardmix") || window_title.contains("博思白板") {
        return Some("BoardMix");
    }
    if combined.contains("mastergo") {
        return Some("MasterGo");
    }
    if combined.contains("jsdesign") || window_title.contains("即时设计") {
        return Some("即时设计");
    }
    if combined.contains("whimsical") {
        return Some("Whimsical");
    }
    None
}

/// Primary canvas visual node detection entrypoint.
///
/// - `raw_rgba`: RGBA8 pixel buffer of size `>= img_w * img_h * 4`.
/// - `img_w`, `img_h`: pixel dimensions of `raw_rgba`.
/// - `region_rect`: selected region bounding box (screen or image coordinates).
/// - `gesture_poly`: optional blue stroke/lasso polyline in the same coordinate space as `region_rect`.
/// - `dpi_scale`: monitor DPI scale factor (e.g. `1.0`, `1.25`, `1.5`, `2.0`).
pub fn detect_canvas_nodes_in_region(
    raw_rgba: &[u8],
    img_w: u32,
    img_h: u32,
    region_rect: ScreenRect,
    gesture_poly: &[(i32, i32)],
    dpi_scale: f32,
) -> CanvasNodesResult {
    detect_canvas_nodes_in_region_with_options(
        raw_rgba,
        img_w,
        img_h,
        region_rect,
        gesture_poly,
        dpi_scale,
        &CanvasDetectOptions::default(),
    )
}

/// Ergonomic wrapper operating directly on a `RawScreenCapture` (automatically honoring
/// multi-monitor `raw.origin_x`/`raw.origin_y` negative offsets and optional app badge hint).
pub fn detect_canvas_nodes_in_capture(
    raw: &RawScreenCapture,
    region_rect: ScreenRect,
    gesture_poly: &[(i32, i32)],
    dpi_scale: f32,
    app_name: Option<&str>,
) -> CanvasNodesResult {
    let opts = CanvasDetectOptions {
        image_origin: Some((raw.origin_x, raw.origin_y)),
        app_name,
        ocr_timeout_ms: DEFAULT_CANVAS_OCR_TIMEOUT_MS,
    };
    detect_canvas_nodes_in_region_with_options(
        raw.image.as_raw(),
        raw.image.width(),
        raw.image.height(),
        region_rect,
        gesture_poly,
        dpi_scale,
        &opts,
    )
}

/// Full-control entrypoint accepting explicit `CanvasDetectOptions` (image origin, app label,
/// and OCR timeout budget).
pub fn detect_canvas_nodes_in_region_with_options(
    raw_rgba: &[u8],
    img_w: u32,
    img_h: u32,
    region_rect: ScreenRect,
    gesture_poly: &[(i32, i32)],
    dpi_scale: f32,
    opts: &CanvasDetectOptions<'_>,
) -> CanvasNodesResult {
    let scale = sanitize_dpi_scale(dpi_scale);
    let expected_bytes = (img_w as usize)
        .checked_mul(img_h as usize)
        .and_then(|px| px.checked_mul(4));
    if img_w == 0
        || img_h == 0
        || region_rect.w <= 0
        || region_rect.h <= 0
        || expected_bytes.is_none_or(|need| raw_rgba.len() < need)
    {
        return CanvasNodesResult::empty(opts.app_name, 0, 0);
    }

    let (origin_x, origin_y) = resolve_image_origin(img_w, img_h, region_rect, opts.image_origin);

    let crop_x0 = (region_rect.x - origin_x).clamp(0, img_w as i32) as u32;
    let crop_y0 = (region_rect.y - origin_y).clamp(0, img_h as i32) as u32;
    let crop_x1 = (region_rect.x.saturating_add(region_rect.w) - origin_x).clamp(0, img_w as i32) as u32;
    let crop_y1 = (region_rect.y.saturating_add(region_rect.h) - origin_y).clamp(0, img_h as i32) as u32;
    let crop_w = crop_x1.saturating_sub(crop_x0);
    let crop_h = crop_y1.saturating_sub(crop_y0);

    let min_w_px = (MIN_NODE_WIDTH_DIP * scale).round().max(8.0) as i32;
    let min_h_px = (MIN_NODE_HEIGHT_DIP * scale).round().max(8.0) as i32;

    if (crop_w as i32) < min_w_px || (crop_h as i32) < min_h_px {
        return CanvasNodesResult::empty(opts.app_name, 0, 0);
    }

    // Choose working downsample factor so large 4K selections stay < 15ms on CPU.
    let max_dim = crop_w.max(crop_h);
    let ds: u32 = if max_dim <= 720 {
        1
    } else if max_dim <= 1440 {
        2
    } else {
        max_dim.div_ceil(720).min(4)
    };
    let gw = (crop_w / ds).max(1) as usize;
    let gh = (crop_h / ds).max(1) as usize;
    if gw < 8 || gh < 8 {
        return CanvasNodesResult::empty(opts.app_name, 0, 0);
    }

    let rgb = build_working_rgb(raw_rgba, img_w, crop_x0, crop_y0, gw, gh, ds);
    let grad = compute_sobel_edges(&rgb, gw, gh);

    let px_per_dip = scale / (ds as f32);
    let erode_r = (3.5 * px_per_dip).round().clamp(2.0, 8.0) as usize;
    let min_w_grid = ((min_w_px as f32) / (ds as f32)).round().max(4.0) as usize;
    let min_h_grid = ((min_h_px as f32) / (ds as f32)).round().max(4.0) as usize;
    let full_grid_area = (gw as i64) * (gh as i64);

    let mut raw_candidates: Vec<GridCandidate> = Vec::new();
    let mut filter_stats = FilterCounters::default();

    detect_in_subregion(
        &rgb,
        &grad,
        gw,
        gh,
        GridBox {
            x0: 0,
            y0: 0,
            x1: gw - 1,
            y1: gh - 1,
        },
        erode_r,
        px_per_dip,
        min_w_grid,
        min_h_grid,
        full_grid_area,
        0,
        &mut raw_candidates,
        &mut filter_stats,
    );

    let merged_grid = merge_and_prune_candidates(
        raw_candidates,
        &rgb,
        &grad,
        gw,
        gh,
        px_per_dip,
        min_w_grid,
        min_h_grid,
        full_grid_area,
    );

    // Map grid rects back to screen coordinates and enforce exact full-resolution dip/backdrop gates.
    let full_crop_area = (crop_w as i64) * (crop_h as i64);
    let mut screen_rects: Vec<ScreenRect> = Vec::with_capacity(merged_grid.len());
    for cand in merged_grid {
        let lx0 = (cand.bx.x0 as u32) * ds;
        let ly0 = (cand.bx.y0 as u32) * ds;
        let lx1 = (((cand.bx.x1 + 1) as u32) * ds).min(crop_w);
        let ly1 = (((cand.bx.y1 + 1) as u32) * ds).min(crop_h);
        let rw = lx1.saturating_sub(lx0) as i32;
        let rh = ly1.saturating_sub(ly0) as i32;
        if rw < min_w_px || rh < min_h_px {
            filter_stats.small += 1;
            continue;
        }
        let area = (rw as i64) * (rh as i64);
        if area * 100 > full_crop_area * MAX_BACKDROP_AREA_PCT {
            filter_stats.backdrop += 1;
            continue;
        }
        screen_rects.push(ScreenRect {
            x: origin_x + crop_x0 as i32 + lx0 as i32,
            y: origin_y + crop_y0 as i32 + ly0 as i32,
            w: rw,
            h: rh,
        });
    }

    // Optional Lasso polygon filtering (auto-disabled for degenerate diagonal Box drags).
    if should_apply_polygon_filter(gesture_poly, region_rect) {
        screen_rects.retain(|r| rect_matches_lasso_polygon(*r, gesture_poly));
    }

    if screen_rects.is_empty() {
        return CanvasNodesResult::empty(opts.app_name, filter_stats.small, filter_stats.backdrop);
    }

    // Cap extreme node counts (prefer larger cards before sorting topologically).
    if screen_rects.len() > MAX_CANVAS_NODES {
        screen_rects.sort_by(|a, b| {
            let area_a = (a.w as i64) * (a.h as i64);
            let area_b = (b.w as i64) * (b.h as i64);
            area_b.cmp(&area_a)
        });
        screen_rects.truncate(MAX_CANVAS_NODES);
    }

    let ordered = sort_rects_topologically(&screen_rects);

    // Batch WinRT OCR on all ordered node rects (translated to raw_rgba pixel coordinates).
    let ocr_results = if opts.ocr_timeout_ms > 0 {
        let local_rects: Vec<ScreenRect> = ordered
            .iter()
            .map(|item| ScreenRect {
                x: item.rect.x - origin_x,
                y: item.rect.y - origin_y,
                w: item.rect.w,
                h: item.rect.h,
            })
            .collect();
        winrt_ocr::ocr_regions(raw_rgba, img_w, img_h, &local_rects, opts.ocr_timeout_ms)
    } else {
        Vec::new()
    };

    let mut nodes: Vec<CanvasNode> = Vec::with_capacity(ordered.len());
    let mut geom_rects: Vec<ScreenRect> = Vec::with_capacity(ordered.len());
    for (i, item) in ordered.into_iter().enumerate() {
        let idx_1 = i + 1;
        let (text, ocr_status) = if let Some(ocr) = ocr_results.get(i) {
            (ocr.text.clone(), ocr.status)
        } else {
            (String::new(), OcrStatus::Timeout)
        };
        let label = compact_node_label(&text, idx_1);
        geom_rects.push(item.rect);
        nodes.push(CanvasNode {
            index: idx_1,
            row: item.row,
            col: item.col,
            rect: item.rect,
            text,
            label,
            ocr_status,
        });
    }

    let count = nodes.len();
    let display_name = match opts.app_name.map(str::trim).filter(|s| !s.is_empty()) {
        Some(app) => format!("{app}·{count}个节点"),
        None => format!("画布·{count}个节点"),
    };

    let flow_summary = nodes
        .iter()
        .map(|n| format!("{}. {}", n.index, n.label))
        .collect::<Vec<_>>()
        .join(" -> ");

    let mut summary_lines = Vec::with_capacity(count + 2);
    summary_lines.push(format!("canvas_nodes_count: {count}"));
    summary_lines.push(format!("canvas_flow: {flow_summary}"));
    for n in &nodes {
        let one_line = normalize_inline_text(&n.text);
        if one_line.is_empty() {
            summary_lines.push(format!(
                "node[{}]: row={} col={} rect=({},{},{}x{})",
                n.index,
                n.row + 1,
                n.col + 1,
                n.rect.x,
                n.rect.y,
                n.rect.w,
                n.rect.h
            ));
        } else {
            summary_lines.push(format!(
                "node[{}]: row={} col={} rect=({},{},{}x{}) text=\"{}\"",
                n.index,
                n.row + 1,
                n.col + 1,
                n.rect.x,
                n.rect.y,
                n.rect.w,
                n.rect.h,
                escape_quotes(&truncate_chars(&one_line, 96))
            ));
        }
    }

    CanvasNodesResult {
        nodes,
        geometry: Some(CapturedGeometry::MultiNode { nodes: geom_rects }),
        display_name,
        summary_lines,
        flow_summary,
        filtered_small_count: filter_stats.small,
        filtered_backdrop_count: filter_stats.backdrop,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct GridBox {
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
}

impl GridBox {
    #[inline]
    fn width(self) -> usize {
        self.x1.saturating_sub(self.x0) + 1
    }

    #[inline]
    fn height(self) -> usize {
        self.y1.saturating_sub(self.y0) + 1
    }

    #[inline]
    fn area(self) -> i64 {
        (self.width() as i64) * (self.height() as i64)
    }

    fn intersection_area(self, other: GridBox) -> i64 {
        let ix0 = self.x0.max(other.x0);
        let iy0 = self.y0.max(other.y0);
        let ix1 = self.x1.min(other.x1);
        let iy1 = self.y1.min(other.y1);
        if ix1 < ix0 || iy1 < iy0 {
            return 0;
        }
        ((ix1 - ix0 + 1) as i64) * ((iy1 - iy0 + 1) as i64)
    }

    fn iou(self, other: GridBox) -> f32 {
        let inter = self.intersection_area(other);
        if inter <= 0 {
            return 0.0;
        }
        let union = self.area() + other.area() - inter;
        if union <= 0 {
            0.0
        } else {
            inter as f32 / union as f32
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CandidateOrigin {
    EdgeEnclosed,
    FillSolid,
}

#[derive(Debug, Clone, Copy)]
struct GridCandidate {
    bx: GridBox,
    origin: CandidateOrigin,
    border_edge_score: f32,
    fill_ratio: f32,
}

#[derive(Debug, Default, Clone, Copy)]
struct FilterCounters {
    small: usize,
    backdrop: usize,
}

#[derive(Debug, Clone, Copy)]
struct OrderedRect {
    row: usize,
    col: usize,
    rect: ScreenRect,
}

#[inline]
fn sanitize_dpi_scale(dpi_scale: f32) -> f32 {
    if dpi_scale.is_finite() && dpi_scale > 0.0 {
        dpi_scale.max(0.5)
    } else {
        1.0
    }
}

fn resolve_image_origin(
    img_w: u32,
    img_h: u32,
    region_rect: ScreenRect,
    explicit: Option<(i32, i32)>,
) -> (i32, i32) {
    if let Some(orig) = explicit {
        return orig;
    }
    if region_rect.w == img_w as i32 && region_rect.h == img_h as i32 {
        (region_rect.x, region_rect.y)
    } else {
        (0, 0)
    }
}

fn build_working_rgb(
    raw_rgba: &[u8],
    img_w: u32,
    crop_x0: u32,
    crop_y0: u32,
    gw: usize,
    gh: usize,
    ds: u32,
) -> Vec<[u8; 3]> {
    let mut rgb = vec![[0u8; 3]; gw * gh];
    let stride = img_w as usize;
    if ds == 1 {
        for gy in 0..gh {
            let sy = (crop_y0 as usize) + gy;
            let row_off = sy * stride + (crop_x0 as usize);
            let dst_off = gy * gw;
            for gx in 0..gw {
                let pi = (row_off + gx) * 4;
                rgb[dst_off + gx] = [raw_rgba[pi], raw_rgba[pi + 1], raw_rgba[pi + 2]];
            }
        }
        return rgb;
    }

    let ds_usize = ds as usize;
    let block_area = (ds_usize * ds_usize) as u32;
    for gy in 0..gh {
        let base_y = (crop_y0 as usize) + gy * ds_usize;
        let dst_off = gy * gw;
        for gx in 0..gw {
            let base_x = (crop_x0 as usize) + gx * ds_usize;
            let mut sr = 0u32;
            let mut sg = 0u32;
            let mut sb = 0u32;
            for dy in 0..ds_usize {
                let row_off = (base_y + dy) * stride + base_x;
                for dx in 0..ds_usize {
                    let pi = (row_off + dx) * 4;
                    sr += raw_rgba[pi] as u32;
                    sg += raw_rgba[pi + 1] as u32;
                    sb += raw_rgba[pi + 2] as u32;
                }
            }
            rgb[dst_off + gx] = [
                (sr / block_area) as u8,
                (sg / block_area) as u8,
                (sb / block_area) as u8,
            ];
        }
    }
    rgb
}

fn compute_sobel_edges(rgb: &[[u8; 3]], gw: usize, gh: usize) -> Vec<u16> {
    let mut grad = vec![0u16; gw * gh];
    if gw < 3 || gh < 3 {
        return grad;
    }
    for y in 1..(gh - 1) {
        let r0 = (y - 1) * gw;
        let r1 = y * gw;
        let r2 = (y + 1) * gw;
        for x in 1..(gw - 1) {
            let mut max_mag = 0i32;
            let tl = rgb[r0 + x - 1];
            let tc = rgb[r0 + x];
            let tr = rgb[r0 + x + 1];
            let ml = rgb[r1 + x - 1];
            let mr = rgb[r1 + x + 1];
            let bl = rgb[r2 + x - 1];
            let bc = rgb[r2 + x];
            let br = rgb[r2 + x + 1];
            for c in 0..3 {
                let gx = -(tl[c] as i32)
                    - 2 * (ml[c] as i32)
                    - (bl[c] as i32)
                    + (tr[c] as i32)
                    + 2 * (mr[c] as i32)
                    + (br[c] as i32);
                let gy = -(tl[c] as i32)
                    - 2 * (tc[c] as i32)
                    - (tr[c] as i32)
                    + (bl[c] as i32)
                    + 2 * (bc[c] as i32)
                    + (br[c] as i32);
                let mag = gx.abs() + gy.abs();
                if mag > max_mag {
                    max_mag = mag;
                }
            }
            grad[r1 + x] = max_mag.min(u16::MAX as i32) as u16;
        }
    }
    grad
}

#[inline]
fn rgb_max_dist(a: [u8; 3], b: [u8; 3]) -> u8 {
    let dr = a[0].abs_diff(b[0]);
    let dg = a[1].abs_diff(b[1]);
    let db = a[2].abs_diff(b[2]);
    dr.max(dg).max(db)
}

/// Estimates dominant canvas background RGB inside `sub` via a 16×16×16 quantized histogram.
fn estimate_background_rgb(rgb: &[[u8; 3]], gw: usize, sub: GridBox) -> ([u8; 3], u8) {
    let mut bins = vec![0u32; 4096];
    let sw = sub.width();
    let sh = sub.height();
    let step_x = (sw / 64).max(1);
    let step_y = (sh / 64).max(1);

    let mut add_sample = |px: [u8; 3], weight: u32| {
        let key = (((px[0] >> 4) as usize) << 8)
            | (((px[1] >> 4) as usize) << 4)
            | ((px[2] >> 4) as usize);
        bins[key] = bins[key].saturating_add(weight);
    };

    // Border pixels carry extra weight since canvas surround sits near the selection perimeter.
    let mut x = sub.x0;
    while x <= sub.x1 {
        add_sample(rgb[sub.y0 * gw + x], 2);
        add_sample(rgb[sub.y1 * gw + x], 2);
        x += step_x;
    }
    let mut y = sub.y0;
    while y <= sub.y1 {
        add_sample(rgb[y * gw + sub.x0], 2);
        add_sample(rgb[y * gw + sub.x1], 2);
        y += step_y;
    }

    // Interior grid samples
    let mut iy = sub.y0;
    while iy <= sub.y1 {
        let mut ix = sub.x0;
        while ix <= sub.x1 {
            add_sample(rgb[iy * gw + ix], 1);
            ix += step_x * 2;
        }
        iy += step_y * 2;
    }

    let mut best_bin = 0usize;
    let mut best_cnt = 0u32;
    for (idx, &cnt) in bins.iter().enumerate() {
        if cnt > best_cnt {
            best_cnt = cnt;
            best_bin = idx;
        }
    }

    let br_q = ((best_bin >> 8) & 0xF) as i32;
    let bg_q = ((best_bin >> 4) & 0xF) as i32;
    let bb_q = (best_bin & 0xF) as i32;

    let mut sr = 0u64;
    let mut sg = 0u64;
    let mut sb = 0u64;
    let mut cnt = 0u64;

    let mut iy = sub.y0;
    while iy <= sub.y1 {
        let mut ix = sub.x0;
        while ix <= sub.x1 {
            let p = rgb[iy * gw + ix];
            let rq = (p[0] >> 4) as i32;
            let gq = (p[1] >> 4) as i32;
            let bq = (p[2] >> 4) as i32;
            if (rq - br_q).abs() <= 1 && (gq - bg_q).abs() <= 1 && (bq - bb_q).abs() <= 1 {
                sr += p[0] as u64;
                sg += p[1] as u64;
                sb += p[2] as u64;
                cnt += 1;
            }
            ix += step_x;
        }
        iy += step_y;
    }

    let bg = match (sr.checked_div(cnt), sg.checked_div(cnt), sb.checked_div(cnt)) {
        (Some(r), Some(g), Some(b)) => [r as u8, g as u8, b as u8],
        _ => [
            ((br_q << 4) + 8).min(255) as u8,
            ((bg_q << 4) + 8).min(255) as u8,
            ((bb_q << 4) + 8).min(255) as u8,
        ],
    };

    // Estimate background color noise floor for adaptive foreground threshold
    let mut dists = Vec::new();
    let mut iy = sub.y0;
    while iy <= sub.y1 {
        let mut ix = sub.x0;
        while ix <= sub.x1 {
            let d = rgb_max_dist(rgb[iy * gw + ix], bg);
            if d <= 24 {
                dists.push(d);
            }
            ix += step_x * 2;
        }
        iy += step_y * 2;
    }
    let noise_p75 = if dists.is_empty() {
        0u8
    } else {
        dists.sort_unstable();
        dists[(dists.len() * 3) / 4]
    };
    let fg_thresh = noise_p75.saturating_mul(2).saturating_add(14).clamp(14, 34);
    (bg, fg_thresh)
}

/// 4-connected outside flood-fill on `!barrier`.
/// Because an 8-connected curve is watertight to a 4-connected flood-fill, rounded corners
/// with 1px diagonal edges stay completely sealed.
fn fill_enclosed_mask(barrier: &[bool], sw: usize, sh: usize) -> Vec<bool> {
    let total = sw * sh;
    let mut outside = vec![false; total];
    let mut queue = VecDeque::with_capacity(sw * 2 + sh * 2);

    for x in 0..sw {
        let top = x;
        if !barrier[top] && !outside[top] {
            outside[top] = true;
            queue.push_back((x, 0usize));
        }
        let bot = (sh - 1) * sw + x;
        if !barrier[bot] && !outside[bot] {
            outside[bot] = true;
            queue.push_back((x, sh - 1));
        }
    }
    for y in 1..sh.saturating_sub(1) {
        let left = y * sw;
        if !barrier[left] && !outside[left] {
            outside[left] = true;
            queue.push_back((0usize, y));
        }
        let right = y * sw + (sw - 1);
        if !barrier[right] && !outside[right] {
            outside[right] = true;
            queue.push_back((sw - 1, y));
        }
    }

    while let Some((x, y)) = queue.pop_front() {
        if x > 0 {
            let ni = y * sw + (x - 1);
            if !barrier[ni] && !outside[ni] {
                outside[ni] = true;
                queue.push_back((x - 1, y));
            }
        }
        if x + 1 < sw {
            let ni = y * sw + (x + 1);
            if !barrier[ni] && !outside[ni] {
                outside[ni] = true;
                queue.push_back((x + 1, y));
            }
        }
        if y > 0 {
            let ni = (y - 1) * sw + x;
            if !barrier[ni] && !outside[ni] {
                outside[ni] = true;
                queue.push_back((x, y - 1));
            }
        }
        if y + 1 < sh {
            let ni = (y + 1) * sw + x;
            if !barrier[ni] && !outside[ni] {
                outside[ni] = true;
                queue.push_back((x, y + 1));
            }
        }
    }

    let mut enclosed = vec![false; total];
    for i in 0..total {
        enclosed[i] = !outside[i];
    }
    enclosed
}

/// Fast `O(sw * sh)` separable square box erosion of radius `r` (window `(2r+1) x (2r+1)`).
/// Eliminates thin connecting arrows (`<= 2r` px thick) without breaking solid card cores.
fn erode_box(mask: &[bool], sw: usize, sh: usize, r: usize) -> Vec<bool> {
    let mut out = vec![false; sw * sh];
    if r == 0 {
        out.copy_from_slice(mask);
        return out;
    }
    let diam = 2 * r + 1;
    if sw < diam || sh < diam {
        return out;
    }

    // Horizontal pass
    let mut horiz = vec![false; sw * sh];
    for y in 0..sh {
        let row = y * sw;
        let mut run = 0usize;
        for x in 0..sw {
            if mask[row + x] {
                run += 1;
            } else {
                run = 0;
            }
            if run >= diam {
                horiz[row + (x - r)] = true;
            }
        }
    }

    // Vertical pass
    for x in 0..sw {
        let mut run = 0usize;
        for y in 0..sh {
            if horiz[y * sw + x] {
                run += 1;
            } else {
                run = 0;
            }
            if run >= diam {
                out[(y - r) * sw + x] = true;
            }
        }
    }

    out
}

/// Measures mean Sobel edge strength along the 4 outer edges of `bx` (±1px tolerance).
fn measure_border_edge_score(grad: &[u16], gw: usize, gh: usize, bx: GridBox) -> f32 {
    let mut sum = 0u64;
    let mut cnt = 0u64;

    let sample_peak = |x: usize, y: usize| -> u16 {
        let x_lo = x.saturating_sub(1);
        let x_hi = (x + 1).min(gw - 1);
        let y_lo = y.saturating_sub(1);
        let y_hi = (y + 1).min(gh - 1);
        let mut best = 0u16;
        for yy in y_lo..=y_hi {
            for xx in x_lo..=x_hi {
                best = best.max(grad[yy * gw + xx]);
            }
        }
        best
    };

    for x in bx.x0..=bx.x1 {
        sum += sample_peak(x, bx.y0) as u64;
        sum += sample_peak(x, bx.y1) as u64;
        cnt += 2;
    }
    for y in (bx.y0 + 1)..bx.y1 {
        sum += sample_peak(bx.x0, y) as u64;
        sum += sample_peak(bx.x1, y) as u64;
        cnt += 2;
    }

    if cnt == 0 {
        0.0
    } else {
        sum as f32 / cnt as f32
    }
}

/// Trims faint low-gradient drop-shadow aprons around a `FillSolid` card rect so the final box
/// snaps cleanly onto the crisp card border.
fn trim_shadow_apron(
    mut bx: GridBox,
    rgb: &[[u8; 3]],
    grad: &[u16],
    gw: usize,
    bg_rgb: [u8; 3],
    max_trim: usize,
    min_size: (usize, usize),
) -> GridBox {
    let (min_w, min_h) = min_size;
    let strip_is_soft_shadow = |is_row: bool, coord: usize, start: usize, end: usize| -> bool {
        if end < start {
            return false;
        }
        let mut total = 0usize;
        let mut strong_edges = 0usize;
        let mut high_contrast = 0usize;
        for v in start..=end {
            let (x, y) = if is_row { (v, coord) } else { (coord, v) };
            let idx = y * gw + x;
            total += 1;
            if grad[idx] >= EDGE_GRAD_THRESH {
                strong_edges += 1;
            }
            if rgb_max_dist(rgb[idx], bg_rgb) >= 42 {
                high_contrast += 1;
            }
        }
        if total == 0 {
            return false;
        }
        let edge_frac = strong_edges as f32 / total as f32;
        let hi_frac = high_contrast as f32 / total as f32;
        edge_frac < 0.14 && hi_frac < 0.25
    };

    // Trim top
    for _ in 0..max_trim {
        if bx.height() <= min_h {
            break;
        }
        if strip_is_soft_shadow(true, bx.y0, bx.x0, bx.x1) {
            bx.y0 += 1;
        } else {
            break;
        }
    }
    // Trim bottom
    for _ in 0..max_trim {
        if bx.height() <= min_h {
            break;
        }
        if strip_is_soft_shadow(true, bx.y1, bx.x0, bx.x1) {
            bx.y1 = bx.y1.saturating_sub(1);
        } else {
            break;
        }
    }
    // Trim left
    for _ in 0..max_trim {
        if bx.width() <= min_w {
            break;
        }
        if strip_is_soft_shadow(false, bx.x0, bx.y0, bx.y1) {
            bx.x0 += 1;
        } else {
            break;
        }
    }
    // Trim right
    for _ in 0..max_trim {
        if bx.width() <= min_w {
            break;
        }
        if strip_is_soft_shadow(false, bx.x1, bx.y0, bx.y1) {
            bx.x1 = bx.x1.saturating_sub(1);
        } else {
            break;
        }
    }

    bx
}

/// Runs 4-connected CCL on `eroded`, expands each component by `erode_r`, validates fill ratio
/// against `un_eroded`, records small/backdrop rejections, and collects viable candidates plus
/// any large outer frames (`> 75%` of `sub`) eligible for interior frame peeling.
#[allow(clippy::too_many_arguments)]
fn extract_candidates_from_mask(
    un_eroded: &[bool],
    eroded: &[bool],
    sw: usize,
    sh: usize,
    sub: GridBox,
    origin: CandidateOrigin,
    erode_r: usize,
    rgb: &[[u8; 3]],
    grad: &[u16],
    gw: usize,
    gh: usize,
    bg_rgb: [u8; 3],
    px_per_dip: f32,
    min_w_grid: usize,
    min_h_grid: usize,
    full_grid_area: i64,
    out_candidates: &mut Vec<GridCandidate>,
    out_peel_frames: &mut Vec<GridBox>,
    stats: &mut FilterCounters,
) {
    let mut visited = vec![false; sw * sh];
    let mut stack: Vec<(usize, usize)> = Vec::new();
    let sub_area = sub.area().max(1);
    let max_shadow_trim = (10.0 * px_per_dip).round().clamp(3.0, 16.0) as usize;

    for sy in 0..sh {
        for sx in 0..sw {
            let start_idx = sy * sw + sx;
            if !eroded[start_idx] || visited[start_idx] {
                continue;
            }
            visited[start_idx] = true;
            stack.clear();
            stack.push((sx, sy));

            let mut min_x = sx;
            let mut max_x = sx;
            let mut min_y = sy;
            let mut max_y = sy;

            while let Some((cx, cy)) = stack.pop() {
                min_x = min_x.min(cx);
                max_x = max_x.max(cx);
                min_y = min_y.min(cy);
                max_y = max_y.max(cy);

                if cx > 0 {
                    let ni = cy * sw + (cx - 1);
                    if eroded[ni] && !visited[ni] {
                        visited[ni] = true;
                        stack.push((cx - 1, cy));
                    }
                }
                if cx + 1 < sw {
                    let ni = cy * sw + (cx + 1);
                    if eroded[ni] && !visited[ni] {
                        visited[ni] = true;
                        stack.push((cx + 1, cy));
                    }
                }
                if cy > 0 {
                    let ni = (cy - 1) * sw + cx;
                    if eroded[ni] && !visited[ni] {
                        visited[ni] = true;
                        stack.push((cx, cy - 1));
                    }
                }
                if cy + 1 < sh {
                    let ni = (cy + 1) * sw + cx;
                    if eroded[ni] && !visited[ni] {
                        visited[ni] = true;
                        stack.push((cx, cy + 1));
                    }
                }
            }

            // Expand back by erode_r to recover the exact pre-erosion card bounds.
            let lx0 = min_x.saturating_sub(erode_r);
            let ly0 = min_y.saturating_sub(erode_r);
            let lx1 = (max_x + erode_r).min(sw - 1);
            let ly1 = (max_y + erode_r).min(sh - 1);

            let mut gx_box = GridBox {
                x0: sub.x0 + lx0,
                y0: sub.y0 + ly0,
                x1: sub.x0 + lx1,
                y1: sub.y0 + ly1,
            };

            if origin == CandidateOrigin::FillSolid {
                gx_box = trim_shadow_apron(
                    gx_box,
                    rgb,
                    grad,
                    gw,
                    bg_rgb,
                    max_shadow_trim,
                    (min_w_grid, min_h_grid),
                );
            }

            let bw = gx_box.width();
            let bh = gx_box.height();
            let area = gx_box.area();

            // Check if this blob is a large enclosing slide/artboard frame (>75% of current subregion)
            if area * 100 > sub_area * 75 {
                out_peel_frames.push(gx_box);
            }

            // Enforce >85% full-region backdrop rejection
            if area * 100 > full_grid_area * MAX_BACKDROP_AREA_PCT {
                stats.backdrop += 1;
                continue;
            }

            // Enforce <24x18dip anti-speckle size gate
            if bw < min_w_grid || bh < min_h_grid {
                stats.small += 1;
                continue;
            }

            // Reject extreme needle-like aspect ratios (> 25:1)
            let long_side = bw.max(bh) as f32;
            let short_side = bw.min(bh).max(1) as f32;
            if long_side / short_side > 25.0 {
                continue;
            }

            // Measure fill ratio on the un-eroded mask inside the component bbox
            let mut filled_px = 0usize;
            let c_lx0 = gx_box.x0.saturating_sub(sub.x0);
            let c_ly0 = gx_box.y0.saturating_sub(sub.y0);
            let c_lx1 = gx_box.x1.saturating_sub(sub.x0).min(sw - 1);
            let c_ly1 = gx_box.y1.saturating_sub(sub.y0).min(sh - 1);
            for yy in c_ly0..=c_ly1 {
                let row = yy * sw;
                for xx in c_lx0..=c_lx1 {
                    if un_eroded[row + xx] {
                        filled_px += 1;
                    }
                }
            }
            let box_px = ((c_lx1 - c_lx0 + 1) * (c_ly1 - c_ly0 + 1)).max(1);
            let fill_ratio = filled_px as f32 / box_px as f32;
            if fill_ratio < 0.38 {
                continue;
            }

            let border_edge_score = measure_border_edge_score(grad, gw, gh, gx_box);
            out_candidates.push(GridCandidate {
                bx: gx_box,
                origin,
                border_edge_score,
                fill_ratio,
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn detect_in_subregion(
    rgb: &[[u8; 3]],
    grad: &[u16],
    gw: usize,
    gh: usize,
    sub: GridBox,
    erode_r: usize,
    px_per_dip: f32,
    min_w_grid: usize,
    min_h_grid: usize,
    full_grid_area: i64,
    depth: usize,
    out_candidates: &mut Vec<GridCandidate>,
    stats: &mut FilterCounters,
) {
    let sw = sub.width();
    let sh = sub.height();
    if sw < min_w_grid || sh < min_h_grid || sw <= erode_r * 2 + 2 || sh <= erode_r * 2 + 2 {
        return;
    }

    let (bg_rgb, fg_thresh) = estimate_background_rgb(rgb, gw, sub);

    // Pathway 1: Edge-gradient closed contours (detects both filled & hollow stroked cards)
    let mut edge_barrier = vec![false; sw * sh];
    let mut fill_barrier = vec![false; sw * sh];
    for ly in 0..sh {
        let gy = sub.y0 + ly;
        let g_row = gy * gw;
        let l_row = ly * sw;
        for lx in 0..sw {
            let gx = sub.x0 + lx;
            if grad[g_row + gx] >= EDGE_GRAD_THRESH {
                edge_barrier[l_row + lx] = true;
            }
            if rgb_max_dist(rgb[g_row + gx], bg_rgb) >= fg_thresh {
                fill_barrier[l_row + lx] = true;
            }
        }
    }

    let edge_enclosed = fill_enclosed_mask(&edge_barrier, sw, sh);
    let edge_eroded = erode_box(&edge_enclosed, sw, sh, erode_r);

    let fill_solid = fill_enclosed_mask(&fill_barrier, sw, sh);
    let fill_eroded = erode_box(&fill_solid, sw, sh, erode_r);

    let mut peel_frames: Vec<GridBox> = Vec::new();
    let before_count = out_candidates.len();

    extract_candidates_from_mask(
        &edge_enclosed,
        &edge_eroded,
        sw,
        sh,
        sub,
        CandidateOrigin::EdgeEnclosed,
        erode_r,
        rgb,
        grad,
        gw,
        gh,
        bg_rgb,
        px_per_dip,
        min_w_grid,
        min_h_grid,
        full_grid_area,
        out_candidates,
        &mut peel_frames,
        stats,
    );

    extract_candidates_from_mask(
        &fill_solid,
        &fill_eroded,
        sw,
        sh,
        sub,
        CandidateOrigin::FillSolid,
        erode_r,
        rgb,
        grad,
        gw,
        gh,
        bg_rgb,
        px_per_dip,
        min_w_grid,
        min_h_grid,
        full_grid_area,
        out_candidates,
        &mut peel_frames,
        stats,
    );

    // Count un-eroded tiny speckles (e.g. 12x10 dots that completely vanished under erosion)
    // so callers/tests have accurate anti-speckle telemetry when small dots are present.
    if depth == 0 {
        stats.small += count_eroded_away_speckles(
            &edge_enclosed,
            &edge_eroded,
            sw,
            sh,
            min_w_grid,
            min_h_grid,
        );
    }

    // Frame peeling: if an outer frame (>75% of `sub`, like a Figma Artboard or slide border)
    // enclosed the whole region, inset past its border stroke and inspect cards inside!
    if depth < 2 && !peel_frames.is_empty() && out_candidates.len() == before_count {
        // Deduplicate peel frames to the largest single outer frame
        peel_frames.sort_by_key(|b| std::cmp::Reverse(b.area()));
        let frame = peel_frames[0];
        let inset = (6.0 * px_per_dip).round().clamp(4.0, 14.0) as usize;
        if frame.width() > inset * 2 + min_w_grid && frame.height() > inset * 2 + min_h_grid {
            let inner = GridBox {
                x0: frame.x0 + inset,
                y0: frame.y0 + inset,
                x1: frame.x1 - inset,
                y1: frame.y1 - inset,
            };
            detect_in_subregion(
                rgb,
                grad,
                gw,
                gh,
                inner,
                erode_r,
                px_per_dip,
                min_w_grid,
                min_h_grid,
                full_grid_area,
                depth + 1,
                out_candidates,
                stats,
            );
        }
    }
}

/// Counts small isolated blobs present in `un_eroded` that vanished completely under erosion
/// and are strictly smaller than `min_w_grid x min_h_grid` (pure telemetry for `filtered_small_count`).
fn count_eroded_away_speckles(
    un_eroded: &[bool],
    eroded: &[bool],
    sw: usize,
    sh: usize,
    min_w_grid: usize,
    min_h_grid: usize,
) -> usize {
    let mut visited = vec![false; sw * sh];
    let mut stack = Vec::new();
    let mut speckles = 0usize;

    for sy in 0..sh {
        for sx in 0..sw {
            let idx = sy * sw + sx;
            if !un_eroded[idx] || visited[idx] {
                continue;
            }
            visited[idx] = true;
            stack.clear();
            stack.push((sx, sy));
            let mut min_x = sx;
            let mut max_x = sx;
            let mut min_y = sy;
            let mut max_y = sy;
            let mut has_eroded = false;
            let mut area = 0usize;

            while let Some((cx, cy)) = stack.pop() {
                area += 1;
                if eroded[cy * sw + cx] {
                    has_eroded = true;
                }
                min_x = min_x.min(cx);
                max_x = max_x.max(cx);
                min_y = min_y.min(cy);
                max_y = max_y.max(cy);

                if cx > 0 {
                    let ni = cy * sw + (cx - 1);
                    if un_eroded[ni] && !visited[ni] {
                        visited[ni] = true;
                        stack.push((cx - 1, cy));
                    }
                }
                if cx + 1 < sw {
                    let ni = cy * sw + (cx + 1);
                    if un_eroded[ni] && !visited[ni] {
                        visited[ni] = true;
                        stack.push((cx + 1, cy));
                    }
                }
                if cy > 0 {
                    let ni = (cy - 1) * sw + cx;
                    if un_eroded[ni] && !visited[ni] {
                        visited[ni] = true;
                        stack.push((cx, cy - 1));
                    }
                }
                if cy + 1 < sh {
                    let ni = (cy + 1) * sw + cx;
                    if un_eroded[ni] && !visited[ni] {
                        visited[ni] = true;
                        stack.push((cx, cy + 1));
                    }
                }
            }

            if !has_eroded && area >= 4 {
                let bw = max_x - min_x + 1;
                let bh = max_y - min_y + 1;
                if bw < min_w_grid || bh < min_h_grid {
                    speckles += 1;
                }
            }
        }
    }
    speckles
}

#[allow(clippy::too_many_arguments)]
fn merge_and_prune_candidates(
    mut raw: Vec<GridCandidate>,
    _rgb: &[[u8; 3]],
    _grad: &[u16],
    _gw: usize,
    _gh: usize,
    px_per_dip: f32,
    min_w_grid: usize,
    min_h_grid: usize,
    full_grid_area: i64,
) -> Vec<GridCandidate> {
    raw.retain(|c| {
        c.bx.width() >= min_w_grid
            && c.bx.height() >= min_h_grid
            && c.bx.area() * 100 <= full_grid_area * MAX_BACKDROP_AREA_PCT
    });
    if raw.len() <= 1 {
        return raw;
    }

    // 1. Prefer crisp EdgeEnclosed detections over shadow-prone FillSolid, then higher edge score & area.
    raw.sort_by(|a, b| {
        let prio_a = if a.origin == CandidateOrigin::EdgeEnclosed { 0 } else { 1 };
        let prio_b = if b.origin == CandidateOrigin::EdgeEnclosed { 0 } else { 1 };
        prio_a
            .cmp(&prio_b)
            .then_with(|| {
                b.border_edge_score
                    .partial_cmp(&a.border_edge_score)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| b.bx.area().cmp(&a.bx.area()))
    });

    // 2. Deduplicate overlapping detections of the same card (IoU >= 0.50 or high mutual overlap).
    let mut deduped: Vec<GridCandidate> = Vec::with_capacity(raw.len());
    for cand in raw {
        let duplicate = deduped.iter().any(|kept| {
            let iou = kept.bx.iou(cand.bx);
            if iou >= 0.50 {
                return true;
            }
            let inter = kept.bx.intersection_area(cand.bx);
            let min_area = kept.bx.area().min(cand.bx.area()).max(1);
            let max_area = kept.bx.area().max(cand.bx.area()).max(1);
            // Same card where FillSolid has a slight drop-shadow margin around EdgeEnclosed
            (inter as f32 / min_area as f32) >= 0.80 && (min_area as f32 / max_area as f32) >= 0.55
        });
        if !duplicate {
            deduped.push(cand);
        }
    }

    // 3. Absorb detached soft-shadow slivers sitting directly below/right of a crisp card.
    let shadow_gap = (6.0 * px_per_dip).round().max(2.0) as usize;
    let mut keep_after_shadow = vec![true; deduped.len()];
    for i in 0..deduped.len() {
        let s = deduped[i];
        if s.border_edge_score >= 22.0 && s.origin == CandidateOrigin::EdgeEnclosed {
            continue;
        }
        for (j, c) in deduped.iter().enumerate() {
            if i == j || !keep_after_shadow[j] {
                continue;
            }
            if c.border_edge_score < s.border_edge_score + 10.0 {
                continue;
            }
            if s.bx.area() * 2 >= c.bx.area() {
                continue;
            }
            // Check if `s` sits directly touching/overlapping bottom or right rim of `c`
            let horiz_overlap = s.bx.x1.min(c.bx.x1).saturating_sub(s.bx.x0.max(c.bx.x0));
            let vert_overlap = s.bx.y1.min(c.bx.y1).saturating_sub(s.bx.y0.max(c.bx.y0));
            let near_bottom = s.bx.y0 <= c.bx.y1 + shadow_gap
                && s.bx.y1 >= c.bx.y1.saturating_sub(shadow_gap)
                && horiz_overlap * 2 >= s.bx.width();
            let near_right = s.bx.x0 <= c.bx.x1 + shadow_gap
                && s.bx.x1 >= c.bx.x1.saturating_sub(shadow_gap)
                && vert_overlap * 2 >= s.bx.height();
            if near_bottom || near_right {
                keep_after_shadow[i] = false;
                break;
            }
        }
    }
    let after_shadow: Vec<GridCandidate> = deduped
        .into_iter()
        .enumerate()
        .filter_map(|(i, c)| keep_after_shadow[i].then_some(c))
        .collect();

    // 4. Containment resolution:
    //    - If a larger container `B` holds >= 2 mutually disjoint child cards -> drop container `B` (keep cards).
    //    - Otherwise (0 or 1 nested child inside a card `B`, e.g. inner icon/header/border) -> drop child, keep `B`.
    let n = after_shadow.len();
    let mut drop_flags = vec![false; n];
    for b_idx in 0..n {
        let b = after_shadow[b_idx].bx;
        let mut children: Vec<usize> = Vec::new();
        for (a_idx, a_cand) in after_shadow.iter().enumerate() {
            if a_idx == b_idx {
                continue;
            }
            let a = a_cand.bx;
            if a.area() * 100 >= b.area() * 88 {
                continue;
            }
            let inter = a.intersection_area(b);
            if inter * 100 >= a.area() * 80 {
                children.push(a_idx);
            }
        }
        if children.is_empty() {
            continue;
        }
        // Check whether `children` contains at least 2 mutually disjoint cards.
        let mut has_disjoint_pair = false;
        'pair: for x in 0..children.len() {
            for y in (x + 1)..children.len() {
                let ca = after_shadow[children[x]].bx;
                let cb = after_shadow[children[y]].bx;
                if ca.iou(cb) < 0.20 {
                    has_disjoint_pair = true;
                    break 'pair;
                }
            }
        }
        if has_disjoint_pair {
            // `b` is a swimlane/group box enclosing multiple cards -> keep the individual cards.
            drop_flags[b_idx] = true;
        } else {
            // Single nested sub-box inside a card (inner border/badge/header) -> absorb into card `b`.
            for c_idx in children {
                drop_flags[c_idx] = true;
            }
        }
    }

    let mut out: Vec<GridCandidate> = after_shadow
        .into_iter()
        .enumerate()
        .filter_map(|(i, c)| (!drop_flags[i]).then_some(c))
        .collect();

    // Tie-break sanity check: avoid tiny low-fill residual duplicates
    out.retain(|c| c.fill_ratio >= 0.38);
    out
}

/// Returns true only when `gesture_poly` forms a genuine 2D enclosed polygon (e.g. Lasso),
/// not a 2-point drag or a collinear diagonal Box stroke.
fn should_apply_polygon_filter(poly: &[(i32, i32)], region_rect: ScreenRect) -> bool {
    if poly.len() < 3 {
        return false;
    }
    let region_area = (region_rect.w.max(1) as f64) * (region_rect.h.max(1) as f64);
    let poly_area = polygon_area(poly);
    poly_area >= region_area * 0.15
}

fn polygon_area(poly: &[(i32, i32)]) -> f64 {
    if poly.len() < 3 {
        return 0.0;
    }
    let mut sum = 0.0f64;
    let n = poly.len();
    for i in 0..n {
        let (x1, y1) = poly[i];
        let (x2, y2) = poly[(i + 1) % n];
        sum += (x1 as f64) * (y2 as f64) - (x2 as f64) * (y1 as f64);
    }
    (sum * 0.5).abs()
}

fn point_in_polygon(px: f64, py: f64, poly: &[(i32, i32)]) -> bool {
    let mut inside = false;
    let n = poly.len();
    if n < 3 {
        return false;
    }
    let mut j = n - 1;
    for i in 0..n {
        let xi = poly[i].0 as f64;
        let yi = poly[i].1 as f64;
        let xj = poly[j].0 as f64;
        let yj = poly[j].1 as f64;
        let crosses = ((yi > py) != (yj > py))
            && (px < (xj - xi) * (py - yi) / ((yj - yi) + f64::EPSILON) + xi);
        if crosses {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn rect_matches_lasso_polygon(rect: ScreenRect, poly: &[(i32, i32)]) -> bool {
    let cx = rect.x as f64 + rect.w as f64 * 0.5;
    let cy = rect.y as f64 + rect.h as f64 * 0.5;
    if point_in_polygon(cx, cy, poly) {
        return true;
    }
    let inset_x = (rect.w as f64 * 0.2).max(1.0);
    let inset_y = (rect.h as f64 * 0.2).max(1.0);
    let probes = [
        (rect.x as f64 + inset_x, rect.y as f64 + inset_y),
        (rect.x as f64 + rect.w as f64 - inset_x, rect.y as f64 + inset_y),
        (rect.x as f64 + inset_x, rect.y as f64 + rect.h as f64 - inset_y),
        (
            rect.x as f64 + rect.w as f64 - inset_x,
            rect.y as f64 + rect.h as f64 - inset_y,
        ),
    ];
    let inside_cnt = probes
        .iter()
        .filter(|&&(x, y)| point_in_polygon(x, y, poly))
        .count();
    if inside_cnt >= 2 {
        return true;
    }
    poly.iter().any(|&(vx, vy)| {
        vx >= rect.x && vx <= rect.x + rect.w && vy >= rect.y && vy <= rect.y + rect.h
    })
}

/// Deterministic, strictly transitive topological spatial sort:
/// clusters nodes into horizontal visual row bands (tolerating slight vertical hand-placement
/// wobble in Figma/XMind/Excalidraw), sorts rows top->bottom, and sorts within each row left->right.
fn sort_rects_topologically(rects: &[ScreenRect]) -> Vec<OrderedRect> {
    if rects.is_empty() {
        return Vec::new();
    }
    let mut indexed: Vec<ScreenRect> = rects.to_vec();
    indexed.sort_by(|a, b| {
        let cy_a = a.y * 2 + a.h;
        let cy_b = b.y * 2 + b.h;
        cy_a.cmp(&cy_b).then_with(|| a.x.cmp(&b.x))
    });

    struct RowBand {
        min_y: i32,
        max_y: i32,
        sum_cy: i64,
        sum_h: i64,
        items: Vec<ScreenRect>,
    }

    impl RowBand {
        fn avg_cy(&self) -> f64 {
            self.sum_cy as f64 / self.items.len().max(1) as f64
        }

        fn avg_h(&self) -> f64 {
            self.sum_h as f64 / self.items.len().max(1) as f64
        }

        fn accepts(&self, r: ScreenRect) -> bool {
            let r_y1 = r.y + r.h;
            let overlap = self.max_y.min(r_y1) - self.min_y.max(r.y);
            let min_h = (r.h as f64).min(self.avg_h()).max(1.0);
            if (overlap as f64) >= min_h * 0.35 {
                return true;
            }
            let r_cy = r.y as f64 + r.h as f64 * 0.5;
            (r_cy - self.avg_cy()).abs() <= min_h * 0.45
        }

        fn push(&mut self, r: ScreenRect) {
            self.min_y = self.min_y.min(r.y);
            self.max_y = self.max_y.max(r.y + r.h);
            self.sum_cy += (r.y as i64) + (r.h as i64) / 2;
            self.sum_h += r.h as i64;
            self.items.push(r);
        }
    }

    let mut bands: Vec<RowBand> = Vec::new();
    for r in indexed {
        if let Some(last) = bands.last_mut().filter(|b| b.accepts(r)) {
            last.push(r);
        } else {
            bands.push(RowBand {
                min_y: r.y,
                max_y: r.y + r.h,
                sum_cy: (r.y as i64) + (r.h as i64) / 2,
                sum_h: r.h as i64,
                items: vec![r],
            });
        }
    }

    bands.sort_by(|a, b| {
        a.avg_cy()
            .partial_cmp(&b.avg_cy())
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let mut out = Vec::with_capacity(rects.len());
    for (row_idx, mut band) in bands.into_iter().enumerate() {
        band.items.sort_by(|a, b| a.x.cmp(&b.x).then_with(|| a.y.cmp(&b.y)));
        for (col_idx, rect) in band.items.into_iter().enumerate() {
            out.push(OrderedRect {
                row: row_idx,
                col: col_idx,
                rect,
            });
        }
    }
    out
}

fn normalize_inline_text(raw: &str) -> String {
    raw.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn compact_node_label(ocr_text: &str, index_1: usize) -> String {
    if let Some(first) = ocr_text.lines().map(str::trim).find(|l| !l.is_empty()) {
        truncate_chars(first, 24)
    } else {
        format!("节点{index_1}")
    }
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut it = s.chars();
    let taken: String = it.by_ref().take(max_chars).collect();
    if it.next().is_some() {
        format!("{taken}…")
    } else {
        taken
    }
}

fn escape_quotes(s: &str) -> String {
    s.replace('"', "'")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pure in-memory RGBA drawing helper for deterministic synthetic whiteboard tests
    /// (zero external PNG files required).
    struct SyntheticCanvas {
        w: u32,
        h: u32,
        rgba: Vec<u8>,
    }

    impl SyntheticCanvas {
        fn new(w: u32, h: u32, bg: [u8; 3]) -> Self {
            let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];
            for px in rgba.as_chunks_mut::<4>().0 {
                px[0] = bg[0];
                px[1] = bg[1];
                px[2] = bg[2];
                px[3] = 255;
            }
            Self { w, h, rgba }
        }

        fn set_px(&mut self, x: i32, y: i32, color: [u8; 3]) {
            if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
                return;
            }
            let idx = ((y as usize) * (self.w as usize) + (x as usize)) * 4;
            self.rgba[idx] = color[0];
            self.rgba[idx + 1] = color[1];
            self.rgba[idx + 2] = color[2];
            self.rgba[idx + 3] = 255;
        }

        fn blend_px(&mut self, x: i32, y: i32, color: [u8; 3], alpha: f32) {
            if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
                return;
            }
            let a = alpha.clamp(0.0, 1.0);
            let idx = ((y as usize) * (self.w as usize) + (x as usize)) * 4;
            for (c, &col) in color.iter().enumerate() {
                let dst = self.rgba[idx + c] as f32;
                let src = col as f32;
                self.rgba[idx + c] = (dst * (1.0 - a) + src * a).round().clamp(0.0, 255.0) as u8;
            }
        }

        fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: [u8; 3]) {
            for yy in y..(y + h) {
                for xx in x..(x + w) {
                    self.set_px(xx, yy, color);
                }
            }
        }

        fn stroke_rect(&mut self, x: i32, y: i32, w: i32, h: i32, thickness: i32, color: [u8; 3]) {
            for t in 0..thickness {
                for xx in (x + t)..(x + w - t) {
                    self.set_px(xx, y + t, color);
                    self.set_px(xx, y + h - 1 - t, color);
                }
                for yy in (y + t)..(y + h - t) {
                    self.set_px(x + t, yy, color);
                    self.set_px(x + w - 1 - t, yy, color);
                }
            }
        }

        /// Draws a rounded card with optional soft drop shadow, border, and fake internal text bars.
        #[allow(clippy::too_many_arguments)]
        fn draw_rounded_card(
            &mut self,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            radius: i32,
            fill: [u8; 3],
            border: [u8; 3],
            with_shadow: bool,
        ) {
            if with_shadow {
                for pad in (1..=6).rev() {
                    let alpha = 0.04 * (7 - pad) as f32;
                    for yy in (y + 3 - pad)..(y + h + 3 + pad) {
                        for xx in (x - pad)..(x + w + pad) {
                            if Self::inside_rounded(xx - x, yy - (y + 3), w, h, radius + pad) {
                                self.blend_px(xx, yy, [15, 23, 42], alpha);
                            }
                        }
                    }
                }
            }
            for yy in y..(y + h) {
                for xx in x..(x + w) {
                    let lx = xx - x;
                    let ly = yy - y;
                    if Self::inside_rounded(lx, ly, w, h, radius) {
                        let inner = Self::inside_rounded(lx - 2, ly - 2, w - 4, h - 4, (radius - 2).max(0));
                        self.set_px(xx, yy, if inner { fill } else { border });
                    }
                }
            }
            // Draw two crisp dark "text bars" inside the card to simulate node title/subtitle strokes.
            if w >= 50 && h >= 34 {
                self.fill_rect(x + 14, y + h / 2 - 9, (w - 28).max(12), 5, [30, 41, 59]);
                self.fill_rect(x + 14, y + h / 2 + 3, ((w - 28) * 2 / 3).max(8), 4, [100, 116, 139]);
            }
        }

        fn draw_horizontal_arrow(&mut self, x0: i32, x1: i32, cy: i32, color: [u8; 3]) {
            let (lo, hi) = if x0 <= x1 { (x0, x1) } else { (x1, x0) };
            for xx in lo..=hi {
                self.set_px(xx, cy - 1, color);
                self.set_px(xx, cy, color);
            }
            // Arrowhead
            for d in 1..=5 {
                self.set_px(hi - d, cy - d, color);
                self.set_px(hi - d, cy + d, color);
            }
        }

        fn draw_vertical_arrow(&mut self, cx: i32, y0: i32, y1: i32, color: [u8; 3]) {
            let (lo, hi) = if y0 <= y1 { (y0, y1) } else { (y1, y0) };
            for yy in lo..=hi {
                self.set_px(cx - 1, yy, color);
                self.set_px(cx, yy, color);
            }
            for d in 1..=5 {
                self.set_px(cx - d, hi - d, color);
                self.set_px(cx + d, hi - d, color);
            }
        }

        fn inside_rounded(lx: i32, ly: i32, w: i32, h: i32, r: i32) -> bool {
            if lx < 0 || ly < 0 || lx >= w || ly >= h {
                return false;
            }
            let rr = r.min(w / 2).min(h / 2).max(0);
            if rr == 0 {
                return true;
            }
            let cx = if lx < rr {
                rr
            } else if lx >= w - rr {
                w - rr - 1
            } else {
                lx
            };
            let cy = if ly < rr {
                rr
            } else if ly >= h - rr {
                h - rr - 1
            } else {
                ly
            };
            let dx = lx - cx;
            let dy = ly - cy;
            dx * dx + dy * dy <= rr * rr
        }
    }

    fn build_three_card_flowchart_canvas(include_backdrop_frame: bool) -> SyntheticCanvas {
        let mut c = SyntheticCanvas::new(720, 320, [245, 246, 248]);
        if include_backdrop_frame {
            // Outer slide/canvas frame covering ~96% (> 85%) of the region
            c.stroke_rect(6, 6, 708, 308, 2, [148, 163, 184]);
        }
        // Three rounded flowchart cards with slight vertical wobble (96, 90, 100) + drop shadows
        c.draw_rounded_card(40, 96, 160, 90, 10, [255, 255, 255], [59, 130, 246], true);
        c.draw_rounded_card(280, 90, 160, 90, 10, [239, 246, 255], [37, 99, 235], true);
        c.draw_rounded_card(520, 100, 160, 90, 10, [236, 253, 245], [16, 185, 129], true);

        // Connector arrows between cards (must NOT fuse cards together!)
        c.draw_horizontal_arrow(200, 279, 138, [100, 116, 139]);
        c.draw_horizontal_arrow(440, 519, 138, [100, 116, 139]);

        // Small noise specks strictly < 24x18dip (must be filtered out)
        c.fill_rect(120, 250, 14, 12, [71, 85, 105]);
        c.fill_rect(360, 255, 20, 14, [71, 85, 105]);
        c
    }

    #[test]
    fn detects_three_card_flowchart_in_topological_order_and_filters_specks_and_backdrop() {
        let canvas = build_three_card_flowchart_canvas(true);
        let region = ScreenRect {
            x: 0,
            y: 0,
            w: canvas.w as i32,
            h: canvas.h as i32,
        };
        let opts = CanvasDetectOptions {
            image_origin: Some((0, 0)),
            app_name: Some("Figma"),
            ocr_timeout_ms: 0,
        };

        let res = detect_canvas_nodes_in_region_with_options(
            &canvas.rgba,
            canvas.w,
            canvas.h,
            region,
            &[],
            1.0,
            &opts,
        );

        assert_eq!(
            res.nodes.len(),
            3,
            "expected exactly 3 clustered flowchart nodes, got {:?}",
            res.nodes
        );
        assert_eq!(res.display_name, "Figma·3个节点");
        assert!(
            res.filtered_backdrop_count >= 1,
            "expected >85% outer backdrop frame to be rejected"
        );
        assert!(
            res.filtered_small_count >= 1,
            "expected <24x18dip noise specks to be filtered"
        );

        // Verify MultiNode geometry matches sorted nodes
        let Some(CapturedGeometry::MultiNode { nodes: geom_nodes }) = &res.geometry else {
            panic!("expected CapturedGeometry::MultiNode, got {:?}", res.geometry);
        };
        assert_eq!(geom_nodes.len(), 3);

        // Verify strict left->right topological order despite vertical wobble (y=96, 90, 100)
        assert_eq!(res.nodes[0].index, 1);
        assert_eq!(res.nodes[1].index, 2);
        assert_eq!(res.nodes[2].index, 3);
        assert_eq!(res.nodes[0].row, 0);
        assert_eq!(res.nodes[1].row, 0);
        assert_eq!(res.nodes[2].row, 0);
        assert_eq!(res.nodes[0].col, 0);
        assert_eq!(res.nodes[1].col, 1);
        assert_eq!(res.nodes[2].col, 2);
        assert!(res.nodes[0].rect.x < res.nodes[1].rect.x);
        assert!(res.nodes[1].rect.x < res.nodes[2].rect.x);

        // Verify tight bounding boxes (shadow trimmed, arrows did not bloat width)
        let expected_xs = [40, 280, 520];
        let expected_ys = [96, 90, 100];
        for i in 0..3 {
            let r = res.nodes[i].rect;
            assert!(
                (r.x - expected_xs[i]).abs() <= 8,
                "node[{i}] x={} expected ~{}",
                r.x,
                expected_xs[i]
            );
            assert!(
                (r.y - expected_ys[i]).abs() <= 8,
                "node[{i}] y={} expected ~{}",
                r.y,
                expected_ys[i]
            );
            assert!(
                (r.w - 160).abs() <= 14,
                "node[{i}] w={} expected ~160",
                r.w
            );
            assert!(
                (r.h - 90).abs() <= 14,
                "node[{i}] h={} expected ~90",
                r.h
            );
        }
    }

    #[test]
    fn detects_multi_row_flowchart_top_to_bottom_then_left_to_right() {
        let mut c = SyntheticCanvas::new(560, 360, [250, 250, 252]);
        // Row 0
        c.draw_rounded_card(40, 36, 180, 90, 8, [255, 255, 255], [37, 99, 235], true);
        c.draw_rounded_card(320, 42, 180, 90, 8, [255, 255, 255], [37, 99, 235], true);
        // Row 1
        c.draw_rounded_card(45, 210, 180, 90, 8, [255, 255, 255], [16, 185, 129], true);
        c.draw_rounded_card(325, 205, 180, 90, 8, [255, 255, 255], [16, 185, 129], true);
        // Horizontal + vertical connectors
        c.draw_horizontal_arrow(220, 319, 82, [100, 116, 139]);
        c.draw_vertical_arrow(130, 126, 209, [100, 116, 139]);
        c.draw_vertical_arrow(410, 132, 204, [100, 116, 139]);

        let opts = CanvasDetectOptions {
            image_origin: Some((0, 0)),
            app_name: None,
            ocr_timeout_ms: 0,
        };
        let res = detect_canvas_nodes_in_region_with_options(
            &c.rgba,
            c.w,
            c.h,
            ScreenRect {
                x: 0,
                y: 0,
                w: c.w as i32,
                h: c.h as i32,
            },
            &[],
            1.0,
            &opts,
        );

        assert_eq!(res.nodes.len(), 4);
        assert_eq!(res.display_name, "画布·4个节点");
        assert_eq!((res.nodes[0].row, res.nodes[0].col), (0, 0));
        assert_eq!((res.nodes[1].row, res.nodes[1].col), (0, 1));
        assert_eq!((res.nodes[2].row, res.nodes[2].col), (1, 0));
        assert_eq!((res.nodes[3].row, res.nodes[3].col), (1, 1));
        assert!(res.nodes[0].rect.x < res.nodes[1].rect.x);
        assert!(res.nodes[2].rect.x < res.nodes[3].rect.x);
        assert!(res.nodes[0].rect.y < res.nodes[2].rect.y);
    }

    #[test]
    fn detects_hollow_stroked_cards_on_matching_white_canvas() {
        let mut c = SyntheticCanvas::new(660, 220, [255, 255, 255]);
        // Hollow cards (white interior == white canvas, only dark rounded border)
        c.draw_rounded_card(30, 60, 150, 80, 10, [255, 255, 255], [51, 65, 85], false);
        c.draw_rounded_card(250, 60, 150, 80, 10, [255, 255, 255], [51, 65, 85], false);
        c.draw_rounded_card(470, 60, 150, 80, 10, [255, 255, 255], [51, 65, 85], false);
        c.draw_horizontal_arrow(180, 249, 100, [51, 65, 85]);
        c.draw_horizontal_arrow(400, 469, 100, [51, 65, 85]);

        let opts = CanvasDetectOptions {
            image_origin: Some((0, 0)),
            app_name: Some("XMind"),
            ocr_timeout_ms: 0,
        };
        let res = detect_canvas_nodes_in_region_with_options(
            &c.rgba,
            c.w,
            c.h,
            ScreenRect {
                x: 0,
                y: 0,
                w: c.w as i32,
                h: c.h as i32,
            },
            &[],
            1.0,
            &opts,
        );

        assert_eq!(res.nodes.len(), 3, "expected 3 hollow cards, got {:?}", res.nodes);
        assert_eq!(res.display_name, "XMind·3个节点");
        assert!(res.nodes[0].rect.x < res.nodes[1].rect.x);
        assert!(res.nodes[1].rect.x < res.nodes[2].rect.x);
    }

    #[test]
    fn respects_dpi_scaled_anti_speckle_threshold() {
        let mut c = SyntheticCanvas::new(400, 220, [245, 245, 245]);
        // Small card: 36x28 px -> >= 24x18dip at 1.0x, but < 48x36px (24x18dip) at 2.0x!
        c.draw_rounded_card(30, 70, 36, 28, 4, [255, 255, 255], [37, 99, 235], false);
        // Large card: 160x90 px -> valid at both 1.0x and 2.0x
        c.draw_rounded_card(150, 60, 160, 90, 10, [255, 255, 255], [37, 99, 235], false);

        let region = ScreenRect {
            x: 0,
            y: 0,
            w: c.w as i32,
            h: c.h as i32,
        };
        let opts = CanvasDetectOptions {
            image_origin: Some((0, 0)),
            app_name: None,
            ocr_timeout_ms: 0,
        };

        let at_1x = detect_canvas_nodes_in_region_with_options(
            &c.rgba, c.w, c.h, region, &[], 1.0, &opts,
        );
        assert_eq!(at_1x.nodes.len(), 2);

        let at_2x = detect_canvas_nodes_in_region_with_options(
            &c.rgba, c.w, c.h, region, &[], 2.0, &opts,
        );
        assert_eq!(at_2x.nodes.len(), 1);
        assert!(at_2x.nodes[0].rect.w >= 140);
        assert!(at_2x.filtered_small_count >= 1);
    }

    #[test]
    fn lasso_polygon_filters_nodes_while_diagonal_box_stroke_keeps_all() {
        let canvas = build_three_card_flowchart_canvas(false);
        let region = ScreenRect {
            x: 500,
            y: 300,
            w: canvas.w as i32,
            h: canvas.h as i32,
        };
        let opts = CanvasDetectOptions {
            image_origin: None, // auto-resolves origin=(500, 300) since region matches img size
            app_name: Some("飞书演示"),
            ocr_timeout_ms: 0,
        };

        // Lasso enclosing only Card 1 (x=540..700) and Card 2 (x=780..940), excluding Card 3 (x=1020..1180)
        let lasso = [
            (515, 360),
            (960, 360),
            (960, 520),
            (515, 520),
        ];
        let lasso_res = detect_canvas_nodes_in_region_with_options(
            &canvas.rgba,
            canvas.w,
            canvas.h,
            region,
            &lasso,
            1.0,
            &opts,
        );
        assert_eq!(lasso_res.nodes.len(), 2);
        assert_eq!(lasso_res.display_name, "飞书演示·2个节点");
        assert!(lasso_res.nodes[0].rect.x >= 530 && lasso_res.nodes[0].rect.x <= 550);
        assert!(lasso_res.nodes[1].rect.x >= 770 && lasso_res.nodes[1].rect.x <= 790);

        // Diagonal Box drag polyline (near-zero polygon area) must NOT reject cards
        let diag_box = [(500, 300), (860, 460), (1220, 620)];
        let box_res = detect_canvas_nodes_in_region_with_options(
            &canvas.rgba,
            canvas.w,
            canvas.h,
            region,
            &diag_box,
            1.0,
            &opts,
        );
        assert_eq!(box_res.nodes.len(), 3);
    }

    #[test]
    fn infer_canvas_app_label_recognizes_major_whiteboards() {
        assert_eq!(infer_canvas_app_label("msedge.exe", "Flowchart – Figma"), Some("Figma"));
        assert_eq!(infer_canvas_app_label("XMind.exe", "产品架构.xmind"), Some("XMind"));
        assert_eq!(
            infer_canvas_app_label("chrome.exe", "Q3 复盘 - 飞书演示"),
            Some("飞书演示")
        );
        assert_eq!(
            infer_canvas_app_label("chrome.exe", "系统白板 - 飞书画板"),
            Some("飞书白板")
        );
        assert_eq!(
            infer_canvas_app_label("msedge.exe", "海报设计 - Canva 可画"),
            Some("Canva")
        );
        assert_eq!(infer_canvas_app_label("notepad.exe", "Untitled"), None);
    }

    #[test]
    fn public_detect_canvas_nodes_in_region_handles_empty_or_invalid_inputs_safely() {
        let res = detect_canvas_nodes_in_region(
            &[],
            0,
            0,
            ScreenRect {
                x: 0,
                y: 0,
                w: 100,
                h: 100,
            },
            &[],
            1.0,
        );
        assert!(res.nodes.is_empty());
        assert!(res.geometry.is_none());
    }
}
