//! Microsoft Visio COM semantic adapter (Wave M4 slice `m4-visio`).
//!
//! Connects read-only to a running `Visio.Application` instance through the medium-integrity
//! persistent PowerShell STA channel (`BrokerClient::call_visio_com`), with built-in
//! `RPC_E_CALL_REJECTED` retries and **zero `.Select(`** side effects.
//!
//! Capabilities:
//! 1. Maps Visio internal page units (inches, Y-up) to physical virtual-screen `ScreenRect`
//!    via `ActiveWindow.GetViewRect` + `ActiveWindow.WindowHandle32` / `GetWindowRect`.
//! 2. Reads active page `Shapes` (`ID`, `Name`, `Text`, `Master`, `PinX/PinY/Width/Height`,
//!    `BoundingBox`, `OneD`, arrows) and `Connects` (`FromSheet -> ToSheet` with `BeginX`/`EndX`
//!    connector resolution and direct 2D-to-2D glue support) to build an upstream/downstream
//!    flowchart topology graph.
//! 3. Supports cached non-blocking hover single-node queries, left-click single-node picks
//!    (`CapturedGeometry::Rect` + refined display name), and Box/Lasso multi-node selections
//!    (`CapturedGeometry::MultiNode` + `Visio·N个节点` + upstream/downstream flow topology).

use crate::broker::{BrokerClient, ComScriptReq};
use crate::captures::ScreenRect;
use crate::pick::adapters::{AdapterContext, AdapterOutput};
use crate::pick::cua_bridge::{self, CuaTargetInput};
use crate::pick::types::{CapturedGeometry, PickGestureKind};
use crate::window::get_hwnd_class_name;
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::ffi::c_void;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, GetClientRect, GetWindowRect, IsWindowVisible,
};

/// Canonical COM ProgID for Microsoft Visio.
pub const VISIO_PROG_ID: &str = "Visio.Application";
/// Default timeout budget (ms) for interactive Visio COM snapshot queries.
pub const DEFAULT_VISIO_COM_TIMEOUT_MS: u64 = 1200;
/// Bounded timeout budget (ms) when invoked silently during Red Doodle capture.
pub const RED_DOODLE_VISIO_TIMEOUT_MS: u64 = 450;
/// Timeout budget (ms) for background hover snapshot refreshes.
const HOVER_VISIO_COM_TIMEOUT_MS: u64 = 950;
/// Fresh TTL (ms) for hover snapshots before triggering a background refresh.
const VISIO_HOVER_FRESH_MS: u64 = 1200;
/// Maximum age (ms) a hover snapshot can still be served while refreshing asynchronously.
const VISIO_HOVER_STALE_SERVE_MS: u64 = 5000;
/// Cooldown (ms) after a failed hover COM probe to avoid hammering a busy/closed Visio.
const VISIO_HOVER_FAIL_COOLDOWN_MS: u64 = 1800;
/// Minimum hit-band thickness (px) for thin 1D connector lines.
const MIN_CONNECTOR_HIT_THICKNESS_PX: i32 = 8;

const VISIO_EXES: &[&str] = &["visio.exe"];
const VISIO_FILE_EXTS: &[&str] = &[".vsdx", ".vsdm", ".vsd", ".vssx", ".vstx", ".vdx"];

// ============================================================================
// Process & Window Detection
// ============================================================================

/// Returns `true` if `exe_name` belongs to Microsoft Visio.
pub fn is_visio_exe(exe_name: &str) -> bool {
    let lower = exe_name.trim().to_ascii_lowercase();
    VISIO_EXES.iter().any(|candidate| *candidate == lower)
}

/// Returns `true` if the executable, window class, or window title identifies Microsoft Visio.
pub fn is_visio_window(exe_name: &str, window_class: &str, window_title: &str) -> bool {
    if is_visio_exe(exe_name) {
        return true;
    }
    let cls_lower = window_class.trim().to_ascii_lowercase();
    if cls_lower == "visioa" || cls_lower == "visiog" || cls_lower == "visiom" {
        return true;
    }
    let title_lower = window_title.trim().to_ascii_lowercase();
    if exe_name.trim().is_empty()
        && (title_lower.contains("visio")
            || VISIO_FILE_EXTS.iter().any(|ext| title_lower.contains(ext)))
    {
        return true;
    }
    false
}

/// Standard adapter matcher for `collect_deep_adapter_outputs`.
pub fn matches(ctx: &AdapterContext) -> bool {
    is_visio_window(&ctx.proc_meta.exe_name, &ctx.window_class, &ctx.window_title)
}

// ============================================================================
// Serde Helpers & Raw COM Snapshot Types
// ============================================================================

/// Deserializes a JSON field that PowerShell 5.1 `ConvertTo-Json` may emit as `null`,
/// a single JSON object `{...}`, or an array `[...]`.
fn deserialize_vec_or_single<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: for<'a> Deserialize<'a>,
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

/// Visible drawing area returned by `ActiveWindow.GetViewRect(left, top, width, height)`
/// in Visio internal page units (inches, with +X rightward and +Y upward).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VisioViewRect {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

impl VisioViewRect {
    pub fn is_valid(&self) -> bool {
        self.left.is_finite()
            && self.top.is_finite()
            && self.width.is_finite()
            && self.height.is_finite()
            && self.width > 1e-6
            && self.height > 1e-6
    }
}

/// Drawing viewport rectangle returned by `ActiveWindow.GetWindowRect(left, top, width, height)`
/// in pixels (client/parent-relative coordinates).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VisioWindowRect {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

impl VisioWindowRect {
    pub fn is_valid(&self) -> bool {
        self.width >= 20 && self.height >= 20
    }

    pub fn to_screen_rect(&self, parent_origin_screen: Option<(i32, i32)>) -> ScreenRect {
        let (ox, oy) = parent_origin_screen.unwrap_or((0, 0));
        ScreenRect {
            x: ox.saturating_add(self.left),
            y: oy.saturating_add(self.top),
            w: self.width,
            h: self.height,
        }
    }
}

/// Raw shape record serialized by the read-only Visio COM PowerShell script.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VisioRawShape {
    pub id: i32,
    pub name: String,
    pub name_u: String,
    pub text: String,
    pub master_name: String,
    pub one_d: bool,
    pub shape_type: i32,
    pub pin_x: f64,
    pub pin_y: f64,
    pub width: f64,
    pub height: f64,
    pub loc_pin_x: Option<f64>,
    pub loc_pin_y: Option<f64>,
    pub angle_rad: f64,
    pub begin_x: Option<f64>,
    pub begin_y: Option<f64>,
    pub end_x: Option<f64>,
    pub end_y: Option<f64>,
    pub begin_arrow: i32,
    pub end_arrow: i32,
    pub bbox_left: Option<f64>,
    pub bbox_bottom: Option<f64>,
    pub bbox_right: Option<f64>,
    pub bbox_top: Option<f64>,
    pub z_order: i32,
}

/// Raw `Page.Connects` entry serialized by the read-only Visio COM PowerShell script.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VisioRawConnect {
    pub from_sheet_id: i32,
    pub from_sheet_name: String,
    pub to_sheet_id: i32,
    pub to_sheet_name: String,
    pub from_part: i32,
    pub to_part: i32,
    pub from_cell: String,
    pub to_cell: String,
}

/// Complete raw page snapshot JSON returned by the read-only Visio COM script.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VisioRawSnapshot {
    pub doc_full_name: String,
    pub doc_name: String,
    pub page_index: i32,
    pub page_name: String,
    pub page_width: f64,
    pub page_height: f64,
    pub zoom: f64,
    pub show_rulers: bool,
    pub window_hwnd: isize,
    pub view_rect: Option<VisioViewRect>,
    pub window_rect: Option<VisioWindowRect>,
    #[serde(default, deserialize_with = "deserialize_vec_or_single")]
    pub shapes: Vec<VisioRawShape>,
    #[serde(default, deserialize_with = "deserialize_vec_or_single")]
    pub connects: Vec<VisioRawConnect>,
}

// ============================================================================
// Coordinate Mapping (`GetViewRect` + `WindowRect` / `VISIOG` -> ScreenRect)
// ============================================================================

/// Affine coordinate mapper between Visio internal page space (inches, +X right, +Y up)
/// and physical virtual-screen pixels (+X right, +Y down).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VisioViewportTransform {
    pub view_rect: VisioViewRect,
    pub screen_rect: ScreenRect,
}

impl VisioViewportTransform {
    /// Creates a validated transform directly from `GetViewRect` and a resolved physical
    /// viewport `ScreenRect` (e.g. from `VISIOG` `GetClientRect` + `ClientToScreen`).
    pub fn new(view_rect: VisioViewRect, screen_rect: ScreenRect) -> Option<Self> {
        if !view_rect.is_valid() || screen_rect.w < 20 || screen_rect.h < 20 {
            return None;
        }
        Some(Self {
            view_rect,
            screen_rect,
        })
    }

    /// Creates a transform from `GetViewRect` and `GetWindowRect` (with optional parent
    /// screen origin offset when `GetWindowRect` is relative to an MDI/frame parent).
    pub fn from_window_rect(
        view_rect: VisioViewRect,
        window_rect: VisioWindowRect,
        parent_origin_screen: Option<(i32, i32)>,
    ) -> Option<Self> {
        if !window_rect.is_valid() {
            return None;
        }
        Self::new(view_rect, window_rect.to_screen_rect(parent_origin_screen))
    }

    /// Maps a Visio page coordinate `(page_x, page_y)` (inches, Y-up) to physical screen pixels.
    #[inline]
    pub fn page_point_to_screen(&self, page_x: f64, page_y: f64) -> (f64, f64) {
        let u = (page_x - self.view_rect.left) / self.view_rect.width;
        let v = (self.view_rect.top - page_y) / self.view_rect.height;
        let sx = self.screen_rect.x as f64 + u * self.screen_rect.w as f64;
        let sy = self.screen_rect.y as f64 + v * self.screen_rect.h as f64;
        (sx, sy)
    }

    /// Inverse maps a physical screen coordinate `(screen_x, screen_y)` back to Visio page inches.
    #[inline]
    pub fn screen_point_to_page(&self, screen_x: f64, screen_y: f64) -> (f64, f64) {
        let u = (screen_x - self.screen_rect.x as f64) / self.screen_rect.w as f64;
        let v = (screen_y - self.screen_rect.y as f64) / self.screen_rect.h as f64;
        let px = self.view_rect.left + u * self.view_rect.width;
        let py = self.view_rect.top - v * self.view_rect.height;
        (px, py)
    }

    /// Maps an axis-aligned Visio page box `(left, bottom, right, top)` (in inches, `top >= bottom`)
    /// to a physical `ScreenRect`.
    pub fn page_box_to_screen_rect(
        &self,
        left: f64,
        bottom: f64,
        right: f64,
        top: f64,
    ) -> Option<ScreenRect> {
        if !left.is_finite() || !bottom.is_finite() || !right.is_finite() || !top.is_finite() {
            return None;
        }
        let (x1, y1) = self.page_point_to_screen(left, top);
        let (x2, y2) = self.page_point_to_screen(right, bottom);
        if !x1.is_finite() || !y1.is_finite() || !x2.is_finite() || !y2.is_finite() {
            return None;
        }
        let sx1 = x1.min(x2).round() as i32;
        let sy1 = y1.min(y2).round() as i32;
        let sx2 = x1.max(x2).round() as i32;
        let sy2 = y1.max(y2).round() as i32;
        Some(ScreenRect {
            x: sx1,
            y: sy1,
            w: (sx2 - sx1).max(1),
            h: (sy2 - sy1).max(1),
        })
    }

    /// Projects a `VisioRawShape` from Visio page units to its physical screen `ScreenRect`.
    ///
    /// Prefers `Shape.BoundingBox` when valid; otherwise computes exact upright bounds from
    /// `PinX/PinY/Width/Height/LocPinX/LocPinY/Angle` (or `BeginX/BeginY/EndX/EndY` for 1D lines).
    pub fn project_shape_to_screen(&self, shape: &VisioRawShape) -> Option<ScreenRect> {
        let (l, b, r, t) = resolve_shape_page_bounds(shape)?;
        self.page_box_to_screen_rect(l, b, r, t)
    }

    /// Projects a 1D connector's `(BeginX, BeginY) -> (EndX, EndY)` endpoints to screen pixels.
    pub fn project_connector_endpoints(&self, shape: &VisioRawShape) -> Option<[(f32, f32); 2]> {
        let (bx, by, ex, ey) = (shape.begin_x?, shape.begin_y?, shape.end_x?, shape.end_y?);
        if !bx.is_finite() || !by.is_finite() || !ex.is_finite() || !ey.is_finite() {
            return None;
        }
        let (sx1, sy1) = self.page_point_to_screen(bx, by);
        let (sx2, sy2) = self.page_point_to_screen(ex, ey);
        if !sx1.is_finite() || !sy1.is_finite() || !sx2.is_finite() || !sy2.is_finite() {
            return None;
        }
        Some([(sx1 as f32, sy1 as f32), (sx2 as f32, sy2 as f32)])
    }
}

/// Computes a shape's upright page-space bounding box `(left, bottom, right, top)` in inches.
fn resolve_shape_page_bounds(shape: &VisioRawShape) -> Option<(f64, f64, f64, f64)> {
    // 1. Prefer COM `Shape.BoundingBox(visBBoxUprightWH | visBBoxDrawingCoords)` when provided.
    if let (Some(bl), Some(bb), Some(br), Some(bt)) = (
        shape.bbox_left,
        shape.bbox_bottom,
        shape.bbox_right,
        shape.bbox_top,
    ) {
        if bl.is_finite()
            && bb.is_finite()
            && br.is_finite()
            && bt.is_finite()
            && (br >= bl)
            && (bt >= bb)
            && ((br - bl) > 1e-5 || (bt - bb) > 1e-5)
        {
            return Some((bl, bb, br, bt));
        }
    }

    // 2. For 1D connectors, `BeginX/Y` and `EndX/Y` define exact geometry even when Height == 0.
    if shape.one_d {
        if let (Some(bx), Some(by), Some(ex), Some(ey)) =
            (shape.begin_x, shape.begin_y, shape.end_x, shape.end_y)
        {
            if bx.is_finite() && by.is_finite() && ex.is_finite() && ey.is_finite() {
                return Some((bx.min(ex), by.min(ey), bx.max(ex), by.max(ey)));
            }
        }
    }

    // 3. Exact 2D PinX/PinY/Width/Height/LocPinX/LocPinY + Angle rotation projection.
    if !shape.pin_x.is_finite()
        || !shape.pin_y.is_finite()
        || !shape.width.is_finite()
        || !shape.height.is_finite()
    {
        return None;
    }
    let w = shape.width.abs();
    let h = shape.height.abs();
    if w <= 1e-6 && h <= 1e-6 {
        return None;
    }
    let loc_x = shape
        .loc_pin_x
        .filter(|v| v.is_finite())
        .unwrap_or(w * 0.5);
    let loc_y = shape
        .loc_pin_y
        .filter(|v| v.is_finite())
        .unwrap_or(h * 0.5);

    if !shape.angle_rad.is_finite() || shape.angle_rad.abs() < 1e-4 {
        let left = shape.pin_x - loc_x;
        let bottom = shape.pin_y - loc_y;
        return Some((left, bottom, left + w, bottom + h));
    }

    let (sin_a, cos_a) = shape.angle_rad.sin_cos();
    let corners = [
        (-loc_x, -loc_y),
        (w - loc_x, -loc_y),
        (w - loc_x, h - loc_y),
        (-loc_x, h - loc_y),
    ];
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for (dx, dy) in corners {
        let px = shape.pin_x + dx * cos_a - dy * sin_a;
        let py = shape.pin_y + dx * sin_a + dy * cos_a;
        min_x = min_x.min(px);
        min_y = min_y.min(py);
        max_x = max_x.max(px);
        max_y = max_y.max(py);
    }
    Some((min_x, min_y, max_x, max_y))
}

fn query_hwnd_client_screen_rect(hwnd: HWND) -> Option<ScreenRect> {
    if hwnd.0.is_null() {
        return None;
    }
    let mut crc = RECT::default();
    if unsafe { GetClientRect(hwnd, &mut crc) }.is_err() {
        return None;
    }
    let w = crc.right - crc.left;
    let h = crc.bottom - crc.top;
    if w < 20 || h < 20 {
        return None;
    }
    let mut origin = POINT { x: 0, y: 0 };
    if !unsafe { ClientToScreen(hwnd, &mut origin) }.as_bool() {
        return None;
    }
    Some(ScreenRect {
        x: origin.x,
        y: origin.y,
        w,
        h,
    })
}

fn find_visio_canvas_child_screen_rect(root_hwnd: HWND) -> Option<ScreenRect> {
    if root_hwnd.0.is_null() {
        return None;
    }
    struct Ctx {
        best_visiog: Option<(i64, ScreenRect)>,
    }
    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut Ctx);
        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        let cls = get_hwnd_class_name(hwnd);
        if cls.eq_ignore_ascii_case("VISIOG") {
            if let Some(rc) = query_hwnd_client_screen_rect(hwnd) {
                let area = (rc.w as i64) * (rc.h as i64);
                if ctx.best_visiog.map(|(a, _)| area > a).unwrap_or(true) {
                    ctx.best_visiog = Some((area, rc));
                }
            }
        }
        BOOL(1)
    }
    let mut ctx = Ctx { best_visiog: None };
    unsafe {
        let _ = EnumChildWindows(
            Some(root_hwnd),
            Some(enum_cb),
            LPARAM(&mut ctx as *mut Ctx as isize),
        );
    }
    ctx.best_visiog.map(|(_, r)| r)
}

fn resolve_live_viewport_screen_rect(
    root_hwnd: HWND,
    view_hwnd_raw: isize,
    com_window_rect: Option<VisioWindowRect>,
) -> Option<ScreenRect> {
    if view_hwnd_raw != 0 {
        let view_hwnd = HWND(view_hwnd_raw as *mut c_void);
        if let Some(rc) = query_hwnd_client_screen_rect(view_hwnd) {
            return Some(rc);
        }
    }
    if let Some(rc) = find_visio_canvas_child_screen_rect(root_hwnd) {
        return Some(rc);
    }
    if let Some(wr) = com_window_rect.filter(VisioWindowRect::is_valid) {
        let parent_origin = if !root_hwnd.0.is_null() {
            let mut origin = POINT { x: 0, y: 0 };
            if unsafe { ClientToScreen(root_hwnd, &mut origin) }.as_bool() {
                Some((origin.x, origin.y))
            } else {
                let mut rc = RECT::default();
                if unsafe { GetWindowRect(root_hwnd, &mut rc) }.is_ok() {
                    Some((rc.left, rc.top))
                } else {
                    None
                }
            }
        } else {
            None
        };
        return Some(wr.to_screen_rect(parent_origin));
    }
    None
}

// ============================================================================
// Projected Shape Nodes & Upstream/Downstream Topology Graph
// ============================================================================

/// Projected Visio shape with physical screen bounds and semantic labels.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VisioShapeNode {
    pub id: i32,
    pub name: String,
    pub name_u: String,
    pub text: String,
    pub master_name: String,
    pub is_connector: bool,
    pub shape_type: i32,
    pub pin_x: f64,
    pub pin_y: f64,
    pub width: f64,
    pub height: f64,
    pub angle_deg: f32,
    pub begin_arrow: i32,
    pub end_arrow: i32,
    pub z_order: i32,
    pub screen_rect: ScreenRect,
    pub hit_rect: ScreenRect,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connector_endpoints: Option<[(f32, f32); 2]>,
    pub display_label: String,
}

impl VisioShapeNode {
    /// Concise single-line label prioritizing shape text, then master name, then shape name.
    pub fn short_label(&self, max_chars: usize) -> String {
        truncate_chars(&self.display_label, max_chars)
    }

    /// Geometry for single-element highlight: `Rect` for 2D nodes, `Polyline` (or `Rect`) for 1D connectors.
    pub fn single_geometry(&self) -> CapturedGeometry {
        if self.is_connector {
            if let Some([p1, p2]) = self.connector_endpoints {
                return CapturedGeometry::Polyline {
                    points: vec![p1, p2],
                    closed: false,
                };
            }
        }
        CapturedGeometry::Rect {
            rect: self.screen_rect,
        }
    }
}

/// Directed flowchart edge resolved from Visio `Page.Connects` (`FromSheet -> ToSheet`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VisioFlowEdge {
    pub from_id: i32,
    pub from_label: String,
    pub to_id: i32,
    pub to_label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connector_id: Option<i32>,
    #[serde(default)]
    pub connector_name: String,
    #[serde(default)]
    pub connector_label: String,
    pub raw_from_sheet_id: i32,
    pub raw_to_sheet_id: i32,
}

impl VisioFlowEdge {
    /// Formats an explicit upstream -> downstream edge line for structured capsule output.
    pub fn format_directed(&self) -> String {
        let lbl = self.connector_label.trim();
        if lbl.is_empty() {
            format!(
                "[{}] {} --> [{}] {}",
                self.from_id, self.from_label, self.to_id, self.to_label
            )
        } else {
            format!(
                "[{}] {} --({})--> [{}] {}",
                self.from_id, self.from_label, lbl, self.to_id, self.to_label
            )
        }
    }
}

/// Result of selecting nodes & edges within a Box or Lasso region on a Visio page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VisioRegionSelection {
    pub nodes: Vec<VisioShapeNode>,
    pub connectors: Vec<VisioShapeNode>,
    pub internal_edges: Vec<VisioFlowEdge>,
    pub boundary_upstream: Vec<VisioFlowEdge>,
    pub boundary_downstream: Vec<VisioFlowEdge>,
    pub flow_chains: Vec<String>,
}

/// Complete projected & topology-resolved Visio active page snapshot.
#[derive(Debug, Clone, PartialEq)]
pub struct VisioPageModel {
    pub doc_full_name: String,
    pub doc_name: String,
    pub page_index: i32,
    pub page_name: String,
    pub page_width: f64,
    pub page_height: f64,
    pub zoom: f64,
    pub show_rulers: bool,
    pub window_hwnd: isize,
    pub viewport: VisioViewportTransform,
    pub shapes: Vec<VisioShapeNode>,
    pub edges: Vec<VisioFlowEdge>,
    pub raw_connects: Vec<VisioRawConnect>,
}

impl VisioPageModel {
    /// Builds a projected `VisioPageModel` from a parsed `VisioRawSnapshot`.
    ///
    /// Pass `viewport_screen_override` when live Win32 `VISIOG` client screen bounds are known;
    /// otherwise falls back to `raw.window_rect` (+ optional `parent_origin_screen`).
    pub fn from_raw_snapshot(
        raw: VisioRawSnapshot,
        viewport_screen_override: Option<ScreenRect>,
        parent_origin_screen: Option<(i32, i32)>,
    ) -> Option<Self> {
        let view_rect = raw.view_rect.filter(VisioViewRect::is_valid)?;
        let viewport = match viewport_screen_override {
            Some(sr) => VisioViewportTransform::new(view_rect, sr)?,
            None => VisioViewportTransform::from_window_rect(
                view_rect,
                raw.window_rect?,
                parent_origin_screen,
            )?,
        };

        let mut shapes = Vec::with_capacity(raw.shapes.len());
        for (idx, s) in raw.shapes.into_iter().enumerate() {
            if s.id <= 0 || s.shape_type == 5 {
                // Skip invalid IDs and Visio Guide shapes (visTypeGuide = 5).
                continue;
            }
            let Some(screen_rect) = viewport.project_shape_to_screen(&s) else {
                continue;
            };
            let is_connector = is_raw_shape_connector(&s);
            let hit_rect = if is_connector {
                pad_thin_rect(screen_rect, MIN_CONNECTOR_HIT_THICKNESS_PX)
            } else {
                screen_rect
            };
            let connector_endpoints = if is_connector {
                viewport.project_connector_endpoints(&s)
            } else {
                None
            };
            let clean_text = normalize_multiline_text(&s.text);
            let display_label = derive_shape_display_label(&clean_text, &s.master_name, &s.name, s.id);
            let angle_deg = if s.angle_rad.is_finite() {
                (s.angle_rad.to_degrees()) as f32
            } else {
                0.0
            };
            let z_order = if s.z_order > 0 {
                s.z_order
            } else {
                (idx + 1) as i32
            };
            shapes.push(VisioShapeNode {
                id: s.id,
                name: s.name,
                name_u: s.name_u,
                text: clean_text,
                master_name: s.master_name,
                is_connector,
                shape_type: s.shape_type,
                pin_x: s.pin_x,
                pin_y: s.pin_y,
                width: s.width,
                height: s.height,
                angle_deg,
                begin_arrow: s.begin_arrow,
                end_arrow: s.end_arrow,
                z_order,
                screen_rect,
                hit_rect,
                connector_endpoints,
                display_label,
            });
        }

        let edges = build_visio_flow_edges(&shapes, &raw.connects);

        Some(Self {
            doc_full_name: raw.doc_full_name,
            doc_name: raw.doc_name,
            page_index: raw.page_index.max(1),
            page_name: raw.page_name,
            page_width: raw.page_width,
            page_height: raw.page_height,
            zoom: raw.zoom,
            show_rulers: raw.show_rulers,
            window_hwnd: raw.window_hwnd,
            viewport,
            shapes,
            edges,
            raw_connects: raw.connects,
        })
    }

    pub fn find_shape(&self, id: i32) -> Option<&VisioShapeNode> {
        self.shapes.iter().find(|s| s.id == id)
    }

    pub fn node_shapes(&self) -> Vec<&VisioShapeNode> {
        self.shapes.iter().filter(|s| !s.is_connector).collect()
    }

    /// Returns all directed edges whose destination (`to_id`) is `shape_id`.
    pub fn upstream_edges_for(&self, shape_id: i32) -> Vec<&VisioFlowEdge> {
        self.edges
            .iter()
            .filter(|e| e.to_id == shape_id)
            .collect()
    }

    /// Returns all directed edges whose source (`from_id`) is `shape_id`.
    pub fn downstream_edges_for(&self, shape_id: i32) -> Vec<&VisioFlowEdge> {
        self.edges
            .iter()
            .filter(|e| e.from_id == shape_id)
            .collect()
    }

    /// Splits edges touching `selected_ids` into `(internal_edges, boundary_edges)`.
    pub fn edges_for_selection(
        &self,
        selected_ids: &[i32],
    ) -> (Vec<&VisioFlowEdge>, Vec<&VisioFlowEdge>) {
        let set: HashSet<i32> = selected_ids.iter().copied().collect();
        let mut internal = Vec::new();
        let mut boundary = Vec::new();
        for edge in &self.edges {
            let from_in = set.contains(&edge.from_id);
            let to_in = set.contains(&edge.to_id);
            if from_in && to_in {
                internal.push(edge);
            } else if from_in || to_in {
                boundary.push(edge);
            }
        }
        (internal, boundary)
    }

    /// Hit-tests a physical screen point `(x, y)` against visible shapes inside the viewport.
    ///
    /// Priority:
    /// 1. 2D process/diagram nodes are preferred over 1D connectors.
    /// 2. Among overlapping 2D nodes (e.g. a Process box inside a Swimlane container), prefers
    ///    the smallest enclosing area, breaking ties by highest `z_order`.
    pub fn hit_test_point(&self, x: i32, y: i32) -> Option<&VisioShapeNode> {
        if !rect_contains_point(self.viewport.screen_rect, x, y) {
            return None;
        }

        let best_2d = self
            .shapes
            .iter()
            .filter(|s| !s.is_connector && rect_contains_point(s.hit_rect, x, y))
            .min_by(|a, b| {
                let area_a = rect_area(a.screen_rect);
                let area_b = rect_area(b.screen_rect);
                area_a
                    .cmp(&area_b)
                    .then_with(|| b.z_order.cmp(&a.z_order))
                    .then_with(|| a.id.cmp(&b.id))
            });
        if best_2d.is_some() {
            return best_2d;
        }

        // Fall back to 1D connectors using distance-to-segment / padded hit rect.
        self.shapes
            .iter()
            .filter(|s| s.is_connector && connector_hits_point(s, x, y))
            .min_by(|a, b| {
                let da = connector_distance_sq(a, x, y);
                let db = connector_distance_sq(b, x, y);
                da.total_cmp(&db)
                    .then_with(|| b.z_order.cmp(&a.z_order))
                    .then_with(|| a.id.cmp(&b.id))
            })
    }

    /// Selects flowchart nodes and their attached connectors inside a Box `bbox` (and optional
    /// Lasso polygon), resolves internal & boundary topology, and orders nodes topologically.
    pub fn select_in_region(
        &self,
        bbox: ScreenRect,
        lasso_polygon: Option<&[(i32, i32)]>,
    ) -> VisioRegionSelection {
        let mut matched_nodes: Vec<VisioShapeNode> = self
            .shapes
            .iter()
            .filter(|s| {
                !s.is_connector
                    && rects_intersect(s.screen_rect, self.viewport.screen_rect)
                    && shape_matches_region(s.screen_rect, bbox, lasso_polygon)
            })
            .cloned()
            .collect();

        // Filter out giant outer swimlane/container backdrops when >= 2 inner nodes are selected.
        matched_nodes = filter_enclosing_container_backdrops(matched_nodes, bbox);

        let selected_id_set: HashSet<i32> = matched_nodes.iter().map(|n| n.id).collect();
        let mut internal_edges = Vec::new();
        let mut boundary_upstream = Vec::new();
        let mut boundary_downstream = Vec::new();
        let mut attached_connector_ids: HashSet<i32> = HashSet::new();

        for edge in &self.edges {
            let from_in = selected_id_set.contains(&edge.from_id);
            let to_in = selected_id_set.contains(&edge.to_id);
            if from_in && to_in {
                internal_edges.push(edge.clone());
                if let Some(cid) = edge.connector_id {
                    attached_connector_ids.insert(cid);
                }
            } else if to_in {
                boundary_upstream.push(edge.clone());
                if let Some(cid) = edge.connector_id {
                    attached_connector_ids.insert(cid);
                }
            } else if from_in {
                boundary_downstream.push(edge.clone());
                if let Some(cid) = edge.connector_id {
                    attached_connector_ids.insert(cid);
                }
            }
        }

        // Order selected nodes topologically along internal edges, breaking ties visually.
        let ordered_nodes = topological_sort_nodes(matched_nodes, &internal_edges);

        // Include connectors that either link selected nodes or lie inside the region directly.
        let mut connectors: Vec<VisioShapeNode> = self
            .shapes
            .iter()
            .filter(|s| {
                s.is_connector
                    && (attached_connector_ids.contains(&s.id)
                        || (rects_intersect(s.hit_rect, self.viewport.screen_rect)
                            && shape_matches_region(s.hit_rect, bbox, lasso_polygon)))
            })
            .cloned()
            .collect();
        connectors.sort_by_key(|c| c.id);

        let flow_chains = build_flow_chains(&ordered_nodes, &internal_edges);

        VisioRegionSelection {
            nodes: ordered_nodes,
            connectors,
            internal_edges,
            boundary_upstream,
            boundary_downstream,
            flow_chains,
        }
    }
}

/// Resolves Visio `Page.Connects` into directed flowchart upstream -> downstream edges.
///
/// Handles both:
/// 1. Standard Visio 1D connector gluing (`FromSheet = connector`, `BeginX/FromPart 7..9` ->
///    upstream node, `EndX/FromPart 10..12` -> downstream node, honoring reversed `BeginArrow`),
/// 2. Direct 2D-to-2D shape gluing (`FromSheet = upstream 2D node`, `ToSheet = downstream 2D node`).
pub fn build_visio_flow_edges(
    shapes: &[VisioShapeNode],
    connects: &[VisioRawConnect],
) -> Vec<VisioFlowEdge> {
    let shape_map: HashMap<i32, &VisioShapeNode> = shapes.iter().map(|s| (s.id, s)).collect();

    // Group connector-originating entries by `from_sheet_id` in deterministic order.
    let mut by_connector: BTreeMap<i32, Vec<&VisioRawConnect>> = BTreeMap::new();
    let mut direct_connects: Vec<&VisioRawConnect> = Vec::new();

    for c in connects {
        if c.from_sheet_id <= 0 || c.to_sheet_id <= 0 {
            continue;
        }
        let from_is_connector = shape_map
            .get(&c.from_sheet_id)
            .map(|s| s.is_connector)
            .unwrap_or(false)
            || is_begin_connect(c)
            || is_end_connect(c);
        if from_is_connector {
            by_connector.entry(c.from_sheet_id).or_default().push(c);
        } else {
            direct_connects.push(c);
        }
    }

    let mut edges: Vec<VisioFlowEdge> = Vec::new();
    let mut seen: HashSet<(i32, i32, Option<i32>)> = HashSet::new();

    let label_for = |id: i32, fallback_name: &str| -> String {
        if let Some(sh) = shape_map.get(&id) {
            sh.display_label.clone()
        } else if !fallback_name.trim().is_empty() {
            fallback_name.trim().to_string()
        } else {
            format!("Shape#{id}")
        }
    };

    for (cid, entries) in by_connector {
        let mut begin_target: Option<(i32, &str)> = None;
        let mut end_target: Option<(i32, &str)> = None;
        let mut untagged_targets: Vec<(i32, &str)> = Vec::new();

        for c in &entries {
            if is_begin_connect(c) && begin_target.is_none() {
                begin_target = Some((c.to_sheet_id, c.to_sheet_name.as_str()));
            } else if is_end_connect(c) && end_target.is_none() {
                end_target = Some((c.to_sheet_id, c.to_sheet_name.as_str()));
            } else if !untagged_targets.iter().any(|(tid, _)| *tid == c.to_sheet_id) {
                untagged_targets.push((c.to_sheet_id, c.to_sheet_name.as_str()));
            }
        }

        // Fallback if a simplified fixture omitted `fromPart`/`fromCell` on a 1D connector.
        if begin_target.is_none() {
            if let Some(first) = untagged_targets.first().copied() {
                begin_target = Some(first);
            }
        }
        if end_target.is_none() {
            if let Some(second) = untagged_targets
                .iter()
                .copied()
                .find(|(tid, _)| Some(*tid) != begin_target.map(|(b, _)| b))
            {
                end_target = Some(second);
            }
        }

        if let (Some((mut src_id, mut src_name)), Some((mut dst_id, mut dst_name))) =
            (begin_target, end_target)
        {
            if src_id == dst_id {
                continue;
            }
            let conn_shape = shape_map.get(&cid).copied();
            // If connector arrow explicitly points solely at BeginArrow (and EndArrow == 0),
            // reverse logical flow direction so upstream -> downstream matches visual arrow.
            if let Some(cs) = conn_shape {
                if cs.begin_arrow > 0 && cs.end_arrow == 0 {
                    std::mem::swap(&mut src_id, &mut dst_id);
                    std::mem::swap(&mut src_name, &mut dst_name);
                }
            }
            if seen.insert((src_id, dst_id, Some(cid))) {
                let connector_name = conn_shape
                    .map(|s| s.name.clone())
                    .or_else(|| entries.first().map(|c| c.from_sheet_name.clone()))
                    .unwrap_or_default();
                let connector_label = conn_shape
                    .map(|s| single_line_excerpt(&s.text, 40))
                    .unwrap_or_default();
                edges.push(VisioFlowEdge {
                    from_id: src_id,
                    from_label: label_for(src_id, src_name),
                    to_id: dst_id,
                    to_label: label_for(dst_id, dst_name),
                    connector_id: Some(cid),
                    connector_name,
                    connector_label,
                    raw_from_sheet_id: cid,
                    raw_to_sheet_id: dst_id,
                });
            }
        }
    }

    for c in direct_connects {
        if c.from_sheet_id == c.to_sheet_id {
            continue;
        }
        if seen.insert((c.from_sheet_id, c.to_sheet_id, None)) {
            edges.push(VisioFlowEdge {
                from_id: c.from_sheet_id,
                from_label: label_for(c.from_sheet_id, &c.from_sheet_name),
                to_id: c.to_sheet_id,
                to_label: label_for(c.to_sheet_id, &c.to_sheet_name),
                connector_id: None,
                connector_name: String::new(),
                connector_label: String::new(),
                raw_from_sheet_id: c.from_sheet_id,
                raw_to_sheet_id: c.to_sheet_id,
            });
        }
    }

    edges
}

fn is_begin_connect(c: &VisioRawConnect) -> bool {
    matches!(c.from_part, 7..=9)
        || c.from_cell
            .trim()
            .to_ascii_lowercase()
            .starts_with("begin")
}

fn is_end_connect(c: &VisioRawConnect) -> bool {
    matches!(c.from_part, 10..=12)
        || c.from_cell.trim().to_ascii_lowercase().starts_with("end")
}

fn is_raw_shape_connector(s: &VisioRawShape) -> bool {
    if s.one_d {
        return true;
    }
    let master_lower = s.master_name.to_ascii_lowercase();
    let name_lower = s.name.to_ascii_lowercase();
    master_lower.contains("connector")
        || master_lower.contains("连接线")
        || name_lower.starts_with("dynamic connector")
}

// ============================================================================
// Read-Only Visio COM Script (Zero `.Select(`, `RPC_E_CALL_REJECTED` Retry)
// ============================================================================

/// Builds the strictly read-only PowerShell 5.1 STA script that queries `Visio.Application`
/// for active document/page metadata, `GetViewRect` / `GetWindowRect` / `WindowHandle32`,
/// `ActivePage.Shapes`, and `ActivePage.Connects`.
///
/// Guarantees:
/// - **Zero `.Select(`** calls or selection/document mutations.
/// - Built-in `RPC_E_CALL_REJECTED` (`0x80010001`) & `RPC_E_SERVERCALL_RETRYLATER` retry loop.
/// - Reuses persistent `$global:ATP_COM_CACHE['Visio.Application']` inside the Broker STA host.
/// - Never calls `exit` (uses `return`) so the persistent STA host stays warm across calls.
pub fn build_visio_snapshot_script() -> String {
    r#"
$ErrorActionPreference = 'Stop'

function Invoke-VisioRetry([scriptblock]$Action) {
  $delays = @(120, 150, 200)
  for ($attempt = 0; $attempt -le $delays.Length; $attempt++) {
    try {
      return (& $Action)
    } catch {
      $ex = $_.Exception
      $hr = 0
      try {
        if ($null -ne $ex -and $null -ne $ex.InnerException) {
          $hr = [int]$ex.InnerException.HResult
        } elseif ($null -ne $ex) {
          $hr = [int]$ex.HResult
        }
      } catch {}
      $msg = if ($null -ne $ex) { [string]$ex.Message } else { [string]$_ }
      $isBusy = ($hr -eq -2147418111) -or ($hr -eq -2147417846) -or ($msg -match '0x80010001|0x8001010A|RPC_E_CALL_REJECTED|CALL_REJECTED|RETRYLATER')
      if ($isBusy -and $attempt -lt $delays.Length) {
        Start-Sleep -Milliseconds $delays[$attempt]
        continue
      }
      throw
    }
  }
}

function Invoke-VisioByRef($Target, [string]$Method, [object[]]$ArgsArr, [bool[]]$ByRefMask) {
  $pm = New-Object System.Reflection.ParameterModifier($ArgsArr.Length)
  for ($mi = 0; $mi -lt $ByRefMask.Length; $mi++) {
    $pm[$mi] = $ByRefMask[$mi]
  }
  $mods = New-Object 'System.Reflection.ParameterModifier[]' 1
  $mods[0] = $pm
  [void]$Target.GetType().InvokeMember(
    $Method,
    [System.Reflection.BindingFlags]::InvokeMethod,
    $null,
    $Target,
    $ArgsArr,
    $mods,
    $null,
    $null
  )
  return $ArgsArr
}

function Safe-VisioNum($Val) {
  if ($null -eq $Val) { return $null }
  try {
    $d = [double]$Val
    if ([double]::IsNaN($d) -or [double]::IsInfinity($d)) { return $null }
    return [Math]::Round($d, 5)
  } catch {
    return $null
  }
}

function Get-VisioCellIU($Shape, [string]$CellName) {
  try {
    if ([int]$Shape.CellExistsU($CellName, 0) -ne 0) {
      return (Safe-VisioNum $Shape.CellsU($CellName).ResultIU)
    }
  } catch {}
  return $null
}

$progId = if (-not [string]::IsNullOrWhiteSpace([string]$global:ATP_PROG_ID)) {
  [string]$global:ATP_PROG_ID
} else {
  'Visio.Application'
}
if ($null -eq $global:ATP_COM_CACHE) { $global:ATP_COM_CACHE = @{} }

$app = $null
if ($global:ATP_COM_CACHE.ContainsKey($progId)) {
  $cached = $global:ATP_COM_CACHE[$progId]
  if ($null -ne $cached) {
    try {
      $null = Invoke-VisioRetry { $cached.ActiveDocument }
      $app = $cached
    } catch {
      $global:ATP_COM_CACHE.Remove($progId)
    }
  }
}

if ($null -eq $app) {
  try {
    $app = Invoke-VisioRetry { [Runtime.InteropServices.Marshal]::GetActiveObject($progId) }
    if ($null -ne $app) {
      $global:ATP_COM_CACHE[$progId] = $app
    }
  } catch {
    return
  }
}
if ($null -eq $app) { return }

$doc = $null
try { $doc = Invoke-VisioRetry { $app.ActiveDocument } } catch { return }
if ($null -eq $doc) { return }

$page = $null
try { $page = Invoke-VisioRetry { $app.ActivePage } } catch {}
if ($null -eq $page) {
  try {
    if ([int]$doc.Pages.Count -ge 1) {
      $page = Invoke-VisioRetry { $doc.Pages.Item(1) }
    }
  } catch {}
}
if ($null -eq $page) { return }

$win = $null
try { $win = Invoke-VisioRetry { $app.ActiveWindow } } catch {}
$winType = 0
if ($null -ne $win) {
  try { $winType = [int]$win.Type } catch { $winType = 0 }
}
if ($null -eq $win -or $winType -ne 1) {
  $win = $null
  try {
    $docNameCheck = [string]$doc.Name
    $wCount = [int]$app.Windows.Count
    for ($wi = 1; $wi -le $wCount; $wi++) {
      $cand = $app.Windows.Item($wi)
      if ([int]$cand.Type -eq 1) {
        $win = $cand
        try {
          if ([string]$cand.Document.Name -eq $docNameCheck) { break }
        } catch {}
      }
    }
  } catch {}
}
if ($null -eq $win) { return }

$viewRectObj = $null
try {
  [double]$vl = 0.0; [double]$vt = 0.0; [double]$vw = 0.0; [double]$vh = 0.0
  try {
    Invoke-VisioRetry { $win.GetViewRect([ref]$vl, [ref]$vt, [ref]$vw, [ref]$vh) } | Out-Null
  } catch {
    $vArr = Invoke-VisioRetry {
      Invoke-VisioByRef $win 'GetViewRect' @([double]0.0, [double]0.0, [double]0.0, [double]0.0) @($true, $true, $true, $true)
    }
    $vl = [double]$vArr[0]; $vt = [double]$vArr[1]; $vw = [double]$vArr[2]; $vh = [double]$vArr[3]
  }
  if ($vw -gt 0.0001 -and $vh -gt 0.0001) {
    $viewRectObj = [ordered]@{
      left = (Safe-VisioNum $vl)
      top = (Safe-VisioNum $vt)
      width = (Safe-VisioNum $vw)
      height = (Safe-VisioNum $vh)
    }
  }
} catch {}

$windowRectObj = $null
try {
  [int]$wl = 0; [int]$wt = 0; [int]$ww = 0; [int]$wh = 0
  try {
    Invoke-VisioRetry { $win.GetWindowRect([ref]$wl, [ref]$wt, [ref]$ww, [ref]$wh) } | Out-Null
  } catch {
    $wArr = Invoke-VisioRetry {
      Invoke-VisioByRef $win 'GetWindowRect' @([int]0, [int]0, [int]0, [int]0) @($true, $true, $true, $true)
    }
    $wl = [int]$wArr[0]; $wt = [int]$wArr[1]; $ww = [int]$wArr[2]; $wh = [int]$wArr[3]
  }
  if ($ww -gt 0 -and $wh -gt 0) {
    $windowRectObj = [ordered]@{
      left = $wl
      top = $wt
      width = $ww
      height = $wh
    }
  }
} catch {}

$winHwnd = [int64]0
try { $winHwnd = [int64]$win.WindowHandle32 } catch {
  try { $winHwnd = [int64]$win.WindowHandle } catch {}
}

$zoom = 1.0
try { $zoom = [double]$win.Zoom } catch {}
$showRulers = $false
try { $showRulers = ([int]$win.ShowRulers -ne 0) } catch {}

$pageWidth = 0.0; $pageHeight = 0.0
try {
  $ps = $page.PageSheet
  $pwVal = Get-VisioCellIU $ps 'PageWidth'
  $phVal = Get-VisioCellIU $ps 'PageHeight'
  if ($null -ne $pwVal) { $pageWidth = $pwVal }
  if ($null -ne $phVal) { $pageHeight = $phVal }
} catch {}

$shapesOut = New-Object System.Collections.ArrayList
$shapeColl = $null
try { $shapeColl = Invoke-VisioRetry { $page.Shapes } } catch {}
$shapeCount = if ($null -ne $shapeColl) { [int]$shapeColl.Count } else { 0 }
$shapeLimit = [Math]::Min($shapeCount, 240)

for ($i = 1; $i -le $shapeLimit; $i++) {
  try {
    $sh = $shapeColl.Item($i)
    $sType = 0; try { $sType = [int]$sh.Type } catch {}
    if ($sType -eq 5) { continue }
    $sid = [int]$sh.ID
    $sname = ''; try { $sname = [string]$sh.Name } catch {}
    $snameU = ''; try { $snameU = [string]$sh.NameU } catch {}
    $masterName = ''
    try {
      if ($null -ne $sh.Master) {
        $masterName = [string]$sh.Master.Name
        if ([string]::IsNullOrWhiteSpace($masterName)) { $masterName = [string]$sh.Master.NameU }
      }
    } catch {}
    $txt = ''
    try { $txt = [string]$sh.Text } catch {}
    $txt = ($txt -replace "`r`n", "`n" -replace "`r", "`n").Trim()
    if ([string]::IsNullOrWhiteSpace($txt) -and $sType -eq 2) {
      try {
        $subParts = New-Object System.Collections.Generic.List[string]
        $subCnt = [Math]::Min([int]$sh.Shapes.Count, 8)
        for ($si = 1; $si -le $subCnt; $si++) {
          $st = ([string]$sh.Shapes.Item($si).Text -replace "`r`n", " " -replace "`r|`n", " ").Trim()
          if (-not [string]::IsNullOrWhiteSpace($st)) {
            $subParts.Add($st)
            if ($subParts.Count -ge 4) { break }
          }
        }
        if ($subParts.Count -gt 0) { $txt = ($subParts.ToArray() -join ' / ') }
      } catch {}
    }
    if ($txt.Length -gt 240) { $txt = $txt.Substring(0, 240) }

    $oneD = $false; try { $oneD = ([int]$sh.OneD -ne 0) } catch {}
    $pinX = Get-VisioCellIU $sh 'PinX'
    $pinY = Get-VisioCellIU $sh 'PinY'
    $wVal = Get-VisioCellIU $sh 'Width'
    $hVal = Get-VisioCellIU $sh 'Height'
    $locPinX = Get-VisioCellIU $sh 'LocPinX'
    $locPinY = Get-VisioCellIU $sh 'LocPinY'
    $angleRad = Get-VisioCellIU $sh 'Angle'
    $beginX = $null; $beginY = $null; $endX = $null; $endY = $null
    $beginArrow = 0; $endArrow = 0
    if ($oneD) {
      $beginX = Get-VisioCellIU $sh 'BeginX'
      $beginY = Get-VisioCellIU $sh 'BeginY'
      $endX = Get-VisioCellIU $sh 'EndX'
      $endY = Get-VisioCellIU $sh 'EndY'
      $ba = Get-VisioCellIU $sh 'BeginArrow'
      $ea = Get-VisioCellIU $sh 'EndArrow'
      if ($null -ne $ba) { $beginArrow = [int][Math]::Round($ba) }
      if ($null -ne $ea) { $endArrow = [int][Math]::Round($ea) }
    }

    $bL = $null; $bB = $null; $bR = $null; $bT = $null
    try {
      [double]$rl = 0.0; [double]$rb = 0.0; [double]$rr = 0.0; [double]$rt = 0.0
      try {
        $sh.BoundingBox([int16]8193, [ref]$rl, [ref]$rb, [ref]$rr, [ref]$rt)
      } catch {
        $bArr = Invoke-VisioByRef $sh 'BoundingBox' @([int16]8193, [double]0.0, [double]0.0, [double]0.0, [double]0.0) @($false, $true, $true, $true, $true)
        $rl = [double]$bArr[1]; $rb = [double]$bArr[2]; $rr = [double]$bArr[3]; $rt = [double]$bArr[4]
      }
      $bL = Safe-VisioNum $rl; $bB = Safe-VisioNum $rb; $bR = Safe-VisioNum $rr; $bT = Safe-VisioNum $rt
    } catch {}

    [void]$shapesOut.Add([ordered]@{
      id = $sid
      name = $sname
      nameU = $snameU
      text = $txt
      masterName = $masterName
      oneD = $oneD
      shapeType = $sType
      pinX = if ($null -ne $pinX) { $pinX } else { 0.0 }
      pinY = if ($null -ne $pinY) { $pinY } else { 0.0 }
      width = if ($null -ne $wVal) { $wVal } else { 0.0 }
      height = if ($null -ne $hVal) { $hVal } else { 0.0 }
      locPinX = $locPinX
      locPinY = $locPinY
      angleRad = if ($null -ne $angleRad) { $angleRad } else { 0.0 }
      beginX = $beginX
      beginY = $beginY
      endX = $endX
      endY = $endY
      beginArrow = $beginArrow
      endArrow = $endArrow
      bboxLeft = $bL
      bboxBottom = $bB
      bboxRight = $bR
      bboxTop = $bT
      zOrder = $i
    })
  } catch {}
}

$connectsOut = New-Object System.Collections.ArrayList
$connColl = $null
try { $connColl = Invoke-VisioRetry { $page.Connects } } catch {}
$connCount = if ($null -ne $connColl) { [int]$connColl.Count } else { 0 }
$connLimit = [Math]::Min($connCount, 600)

for ($ci = 1; $ci -le $connLimit; $ci++) {
  try {
    $c = $connColl.Item($ci)
    $fs = $c.FromSheet
    $ts = $c.ToSheet
    if ($null -eq $fs -or $null -eq $ts) { continue }
    $fCell = ''; try { $fCell = [string]$c.FromCell.Name } catch {}
    $tCell = ''; try { $tCell = [string]$c.ToCell.Name } catch {}
    [void]$connectsOut.Add([ordered]@{
      fromSheetId = [int]$fs.ID
      fromSheetName = [string]$fs.Name
      toSheetId = [int]$ts.ID
      toSheetName = [string]$ts.Name
      fromPart = [int]$c.FromPart
      toPart = [int]$c.ToPart
      fromCell = $fCell
      toCell = $tCell
    })
  } catch {}
}

$docFull = ''; try { $docFull = [string]$doc.FullName } catch {}
$docName = ''; try { $docName = [string]$doc.Name } catch {}
$pageIdx = 1; try { $pageIdx = [int]$page.Index } catch {}
$pageName = ''; try { $pageName = [string]$page.Name } catch {}

$payload = [ordered]@{
  docFullName = $docFull
  docName = $docName
  pageIndex = $pageIdx
  pageName = $pageName
  pageWidth = (Safe-VisioNum $pageWidth)
  pageHeight = (Safe-VisioNum $pageHeight)
  zoom = (Safe-VisioNum $zoom)
  showRulers = $showRulers
  windowHwnd = $winHwnd
  viewRect = $viewRectObj
  windowRect = $windowRectObj
  shapes = @($shapesOut.ToArray())
  connects = @($connectsOut.ToArray())
}

Write-Output ($payload | ConvertTo-Json -Compress -Depth 6)
"#
    .trim()
    .to_string()
}

/// Constructs a frozen Checkpoint-B `ComScriptReq` targeting `Visio.Application`.
pub fn build_visio_com_request(
    target_pid: Option<u32>,
    timeout_ms: u64,
    cache_key: Option<String>,
) -> ComScriptReq {
    ComScriptReq {
        prog_id: VISIO_PROG_ID.to_string(),
        target_pid,
        script: build_visio_snapshot_script(),
        timeout_ms: timeout_ms.max(200),
        cache_key,
    }
}

/// Parses raw JSON returned by the Visio COM snapshot script.
pub fn parse_visio_snapshot_json(raw_json: &str) -> Result<VisioRawSnapshot, serde_json::Error> {
    let trimmed = raw_json.trim_start_matches('\u{feff}').trim();
    serde_json::from_str::<VisioRawSnapshot>(trimmed)
}

/// Fetches and projects a live `VisioPageModel` via the medium-integrity broker `VisioCom` channel.
pub fn fetch_visio_page_model(
    broker: &BrokerClient,
    root_hwnd: HWND,
    target_pid: Option<u32>,
    timeout_ms: u64,
) -> Option<VisioPageModel> {
    let cache_key = target_pid.map(|p| format!("visio:{p}"));
    let req = build_visio_com_request(target_pid, timeout_ms, cache_key);
    let resp = broker.call_visio_com(req);
    if !resp.ok || resp.text.trim().is_empty() {
        return None;
    }
    let raw = parse_visio_snapshot_json(&resp.text).ok()?;
    let live_viewport = resolve_live_viewport_screen_rect(root_hwnd, raw.window_hwnd, raw.window_rect);
    VisioPageModel::from_raw_snapshot(raw, live_viewport, None)
}

// ============================================================================
// Hover Cache & Single-Node Hover Lookup
// ============================================================================

/// Single-node hover hit returned to `pick/mod.rs` for real-time Visio highlight.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VisioHoverHit {
    pub shape_id: i32,
    pub shape_name: String,
    pub master_name: String,
    pub text: String,
    pub is_connector: bool,
    pub rect: ScreenRect,
    pub geometry: CapturedGeometry,
    pub label: String,
    pub display_name: String,
    pub target_key: String,
    pub page_name: String,
    pub page_index: i32,
}

/// Outcome of a cached Visio hover lookup at `(x, y)`.
#[derive(Debug, Clone, PartialEq)]
pub enum VisioHoverLookup {
    Hit(VisioHoverHit),
    InsideCanvasEmpty {
        page_name: String,
        page_index: i32,
        viewport_rect: ScreenRect,
    },
    OutsideCanvas,
    Loading,
    Unavailable,
}

struct VisioHoverCacheEntry {
    hwnd_raw: isize,
    win_rect: (i32, i32, i32, i32),
    dpi_milli: i32,
    model: VisioPageModel,
    fetched_at: Instant,
}

static VISIO_HOVER_CACHE: OnceLock<Mutex<Option<VisioHoverCacheEntry>>> = OnceLock::new();
static VISIO_HOVER_FAIL_AT: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();
static VISIO_HOVER_INFLIGHT: AtomicBool = AtomicBool::new(false);

fn visio_hover_cache() -> &'static Mutex<Option<VisioHoverCacheEntry>> {
    VISIO_HOVER_CACHE.get_or_init(|| Mutex::new(None))
}

fn visio_hover_fail_at() -> &'static Mutex<Option<Instant>> {
    VISIO_HOVER_FAIL_AT.get_or_init(|| Mutex::new(None))
}

/// Clears the cached Visio hover page snapshot (call on scroll/zoom/window move).
pub fn invalidate_visio_hover_cache() {
    if let Ok(mut guard) = visio_hover_cache().lock() {
        *guard = None;
    }
}

/// Pure hit-test helper converting a `VisioPageModel` + screen point `(x, y)` into `VisioHoverLookup`.
pub fn hover_hit_test_in_model(
    model: &VisioPageModel,
    hwnd_raw: isize,
    x: i32,
    y: i32,
) -> VisioHoverLookup {
    if !rect_contains_point(model.viewport.screen_rect, x, y) {
        return VisioHoverLookup::OutsideCanvas;
    }
    if let Some(node) = model.hit_test_point(x, y) {
        let display_name = format_single_node_display_name(node);
        let label = if !node.master_name.trim().is_empty() && !node.text.trim().is_empty() {
            format!(
                "{} · {}",
                node.short_label(22),
                truncate_chars(node.master_name.trim(), 14)
            )
        } else {
            node.short_label(28)
        };
        return VisioHoverLookup::Hit(VisioHoverHit {
            shape_id: node.id,
            shape_name: node.name.clone(),
            master_name: node.master_name.clone(),
            text: node.text.clone(),
            is_connector: node.is_connector,
            rect: node.screen_rect,
            geometry: node.single_geometry(),
            label,
            display_name,
            target_key: format!("visio:{}:{}:{}", hwnd_raw, model.page_index, node.id),
            page_name: model.page_name.clone(),
            page_index: model.page_index,
        });
    }
    VisioHoverLookup::InsideCanvasEmpty {
        page_name: model.page_name.clone(),
        page_index: model.page_index,
        viewport_rect: model.viewport.screen_rect,
    }
}

fn spawn_visio_hover_refresh(
    broker: Arc<BrokerClient>,
    hwnd_raw: isize,
    pid: u32,
    win_rect: ScreenRect,
    dpi_scale: f64,
) {
    if let Ok(guard) = visio_hover_fail_at().lock() {
        if let Some(fail_at) = *guard {
            if fail_at.elapsed() < Duration::from_millis(VISIO_HOVER_FAIL_COOLDOWN_MS) {
                return;
            }
        }
    }
    if VISIO_HOVER_INFLIGHT
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let win_tuple = (win_rect.x, win_rect.y, win_rect.w, win_rect.h);
    let dpi_milli = (dpi_scale.max(0.5) * 1000.0).round() as i32;
    let target_pid = (pid != 0).then_some(pid);

    std::thread::spawn(move || {
        struct InflightReset;
        impl Drop for InflightReset {
            fn drop(&mut self) {
                VISIO_HOVER_INFLIGHT.store(false, Ordering::Release);
            }
        }
        let _reset = InflightReset;

        let root_hwnd = HWND(hwnd_raw as *mut c_void);
        if let Some(model) =
            fetch_visio_page_model(&broker, root_hwnd, target_pid, HOVER_VISIO_COM_TIMEOUT_MS)
        {
            if let Ok(mut guard) = visio_hover_cache().lock() {
                *guard = Some(VisioHoverCacheEntry {
                    hwnd_raw,
                    win_rect: win_tuple,
                    dpi_milli,
                    model,
                    fetched_at: Instant::now(),
                });
            }
            if let Ok(mut guard) = visio_hover_fail_at().lock() {
                *guard = None;
            }
        } else if let Ok(mut guard) = visio_hover_fail_at().lock() {
            *guard = Some(Instant::now());
        }
    });
}

/// Non-blocking hover lookup for Visio diagram nodes.
///
/// Serves fresh/stale snapshots in `< 0.2ms` on the hover thread while refreshing asynchronously
/// via the medium-integrity `BrokerClient::call_visio_com` STA channel.
pub fn lookup_or_refresh_visio_hover_at(
    broker: Arc<BrokerClient>,
    root_hwnd: HWND,
    pid: u32,
    win_rect: ScreenRect,
    dpi_scale: f64,
    x: i32,
    y: i32,
) -> VisioHoverLookup {
    let hwnd_raw = root_hwnd.0 as isize;
    let win_tuple = (win_rect.x, win_rect.y, win_rect.w, win_rect.h);
    let dpi_milli = (dpi_scale.max(0.5) * 1000.0).round() as i32;

    let cached = if let Ok(guard) = visio_hover_cache().lock() {
        if let Some(entry) = guard.as_ref() {
            if entry.hwnd_raw == hwnd_raw
                && entry.win_rect == win_tuple
                && entry.dpi_milli == dpi_milli
            {
                let age = entry.fetched_at.elapsed();
                if age <= Duration::from_millis(VISIO_HOVER_FRESH_MS) {
                    Some((hover_hit_test_in_model(&entry.model, hwnd_raw, x, y), false))
                } else if age <= Duration::from_millis(VISIO_HOVER_STALE_SERVE_MS) {
                    Some((hover_hit_test_in_model(&entry.model, hwnd_raw, x, y), true))
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    };

    match cached {
        Some((outcome, needs_refresh)) => {
            if needs_refresh {
                spawn_visio_hover_refresh(broker, hwnd_raw, pid, win_rect, dpi_scale);
            }
            outcome
        }
        None => {
            let cooling_down = visio_hover_fail_at()
                .lock()
                .ok()
                .and_then(|g| *g)
                .is_some_and(|t| t.elapsed() < Duration::from_millis(VISIO_HOVER_FAIL_COOLDOWN_MS));
            if cooling_down {
                return VisioHoverLookup::Unavailable;
            }
            spawn_visio_hover_refresh(broker, hwnd_raw, pid, win_rect, dpi_scale);
            VisioHoverLookup::Loading
        }
    }
}

// ============================================================================
// Tap & Box/Lasso Pick Flows + AdapterOutput Construction
// ============================================================================

/// Structured result of a Visio single-node Tap or Box/Lasso multi-node pick.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VisioSelectionResult {
    pub display_name: String,
    pub badge: String,
    pub geometry: CapturedGeometry,
    pub bounding_rect: ScreenRect,
    pub selected_nodes: Vec<VisioShapeNode>,
    pub selected_connectors: Vec<VisioShapeNode>,
    pub internal_edges: Vec<VisioFlowEdge>,
    pub boundary_upstream: Vec<VisioFlowEdge>,
    pub boundary_downstream: Vec<VisioFlowEdge>,
    pub flow_chains: Vec<String>,
    pub lines: Vec<String>,
    pub paths: Vec<String>,
}

/// Live left-click single-node pick at physical screen point `(x, y)`.
pub fn pick_visio_node_at(
    broker: &BrokerClient,
    root_hwnd: HWND,
    target_pid: Option<u32>,
    x: i32,
    y: i32,
) -> Option<VisioSelectionResult> {
    let model = fetch_visio_page_model(broker, root_hwnd, target_pid, DEFAULT_VISIO_COM_TIMEOUT_MS)?;
    let node = model.hit_test_point(x, y)?.clone();
    Some(build_single_node_selection_result(&model, &node))
}

/// Live Box / Lasso multi-node pick inside `region_rect` (and optional `lasso_polygon`).
pub fn pick_visio_nodes_in_region(
    broker: &BrokerClient,
    root_hwnd: HWND,
    target_pid: Option<u32>,
    region_rect: ScreenRect,
    lasso_polygon: Option<&[(i32, i32)]>,
) -> Option<VisioSelectionResult> {
    let model = fetch_visio_page_model(broker, root_hwnd, target_pid, DEFAULT_VISIO_COM_TIMEOUT_MS)?;
    build_region_selection_result(&model, region_rect, lasso_polygon)
}

/// Pure builder converting a single matched `VisioShapeNode` into `VisioSelectionResult`.
pub fn build_single_node_selection_result(
    model: &VisioPageModel,
    node: &VisioShapeNode,
) -> VisioSelectionResult {
    let display_name = format_single_node_display_name(node);
    let badge = derive_visio_badge(model);
    let upstream: Vec<VisioFlowEdge> = model
        .upstream_edges_for(node.id)
        .into_iter()
        .cloned()
        .collect();
    let downstream: Vec<VisioFlowEdge> = model
        .downstream_edges_for(node.id)
        .into_iter()
        .cloned()
        .collect();

    let mut lines = Vec::new();
    let mut paths = Vec::new();
    push_common_doc_page_lines(model, &mut lines, &mut paths);

    let role_tag = if node.is_connector {
        "visio_connector"
    } else {
        "visio_node"
    };
    lines.push(format!(
        "{role_tag}: id={} name=\"{}\" master=\"{}\" text=\"{}\" page_in=({:.2},{:.2},{:.2}x{:.2}) screen_rect=({},{},{},{})",
        node.id,
        escape_inline(&node.name),
        escape_inline(&node.master_name),
        escape_inline(&single_line_excerpt(&node.text, 160)),
        node.pin_x,
        node.pin_y,
        node.width,
        node.height,
        node.screen_rect.x,
        node.screen_rect.y,
        node.screen_rect.w,
        node.screen_rect.h,
    ));

    if node.is_connector {
        let linked: Vec<&VisioFlowEdge> = model
            .edges
            .iter()
            .filter(|e| e.connector_id == Some(node.id))
            .collect();
        if !linked.is_empty() {
            lines.push("visio_connector_links:".to_string());
            for e in linked {
                lines.push(format!("  {}", e.format_directed()));
            }
        }
    } else {
        if !upstream.is_empty() {
            lines.push("visio_upstream:".to_string());
            for e in &upstream {
                lines.push(format!("  {}", e.format_directed()));
            }
        }
        if !downstream.is_empty() {
            lines.push("visio_downstream:".to_string());
            for e in &downstream {
                lines.push(format!("  {}", e.format_directed()));
            }
        }
    }

    let (selected_nodes, selected_connectors) = if node.is_connector {
        (Vec::new(), vec![node.clone()])
    } else {
        (vec![node.clone()], Vec::new())
    };

    VisioSelectionResult {
        display_name,
        badge,
        geometry: node.single_geometry(),
        bounding_rect: node.screen_rect,
        selected_nodes,
        selected_connectors,
        internal_edges: Vec::new(),
        boundary_upstream: upstream,
        boundary_downstream: downstream,
        flow_chains: Vec::new(),
        lines,
        paths,
    }
}

/// Pure builder converting a Box/Lasso region query on `VisioPageModel` into `VisioSelectionResult`.
pub fn build_region_selection_result(
    model: &VisioPageModel,
    region_rect: ScreenRect,
    lasso_polygon: Option<&[(i32, i32)]>,
) -> Option<VisioSelectionResult> {
    let sel = model.select_in_region(region_rect, lasso_polygon);

    if sel.nodes.is_empty() {
        // If only connectors fell inside the box/lasso, report them cleanly.
        if sel.connectors.len() == 1 {
            return Some(build_single_node_selection_result(model, &sel.connectors[0]));
        }
        if sel.connectors.len() > 1 {
            let rects: Vec<ScreenRect> = sel.connectors.iter().map(|c| c.screen_rect).collect();
            let bbox = union_rects(&rects).unwrap_or(region_rect);
            let mut lines = Vec::new();
            let mut paths = Vec::new();
            push_common_doc_page_lines(model, &mut lines, &mut paths);
            lines.push(format!("visio_selection: {} connectors", sel.connectors.len()));
            for (idx, c) in sel.connectors.iter().enumerate() {
                lines.push(format!(
                    "  {}. [id={}] {} (name=\"{}\")",
                    idx + 1,
                    c.id,
                    c.display_label,
                    escape_inline(&c.name)
                ));
            }
            return Some(VisioSelectionResult {
                display_name: format!("Visio·{}条连线", sel.connectors.len()),
                badge: derive_visio_badge(model),
                geometry: CapturedGeometry::MultiNode { nodes: rects },
                bounding_rect: bbox,
                selected_nodes: Vec::new(),
                selected_connectors: sel.connectors,
                internal_edges: Vec::new(),
                boundary_upstream: Vec::new(),
                boundary_downstream: Vec::new(),
                flow_chains: Vec::new(),
                lines,
                paths,
            });
        }
        return None;
    }

    if sel.nodes.len() == 1 {
        return Some(build_single_node_selection_result(model, &sel.nodes[0]));
    }

    // Multi-node output (N >= 2): `CapturedGeometry::MultiNode` + `Visio·N个节点` + topology.
    let node_count = sel.nodes.len();
    let display_name = format!("Visio·{node_count}个节点");
    let badge = derive_visio_badge(model);
    let node_rects: Vec<ScreenRect> = sel.nodes.iter().map(|n| n.screen_rect).collect();
    let bounding_rect = union_rects(&node_rects).unwrap_or(region_rect);

    let mut lines = Vec::new();
    let mut paths = Vec::new();
    push_common_doc_page_lines(model, &mut lines, &mut paths);
    lines.push(format!(
        "visio_selection: {node_count} nodes, {} internal connections, {} attached connectors",
        sel.internal_edges.len(),
        sel.connectors.len()
    ));
    lines.push("visio_nodes:".to_string());
    for (idx, n) in sel.nodes.iter().enumerate() {
        lines.push(format!(
            "  {}. [id={}] {} (master=\"{}\", name=\"{}\") rect=({},{},{},{})",
            idx + 1,
            n.id,
            escape_inline(&n.display_label),
            escape_inline(&n.master_name),
            escape_inline(&n.name),
            n.screen_rect.x,
            n.screen_rect.y,
            n.screen_rect.w,
            n.screen_rect.h,
        ));
    }

    if !sel.internal_edges.is_empty() {
        lines.push("visio_topology:".to_string());
        for e in &sel.internal_edges {
            lines.push(format!("  {}", e.format_directed()));
        }
    }

    if !sel.flow_chains.is_empty() {
        lines.push("visio_flow_chains:".to_string());
        for chain in &sel.flow_chains {
            lines.push(format!("  {chain}"));
        }
    }

    if !sel.boundary_upstream.is_empty() {
        lines.push("visio_upstream_external:".to_string());
        for e in &sel.boundary_upstream {
            lines.push(format!("  {}", e.format_directed()));
        }
    }

    if !sel.boundary_downstream.is_empty() {
        lines.push("visio_downstream_external:".to_string());
        for e in &sel.boundary_downstream {
            lines.push(format!("  {}", e.format_directed()));
        }
    }

    Some(VisioSelectionResult {
        display_name,
        badge,
        geometry: CapturedGeometry::MultiNode { nodes: node_rects },
        bounding_rect,
        selected_nodes: sel.nodes,
        selected_connectors: sel.connectors,
        internal_edges: sel.internal_edges,
        boundary_upstream: sel.boundary_upstream,
        boundary_downstream: sel.boundary_downstream,
        flow_chains: sel.flow_chains,
        lines,
        paths,
    })
}

/// Converts a single-node pick on `VisioPageModel` into `AdapterOutput` (pure, testable).
pub fn build_single_node_adapter_output(
    model: &VisioPageModel,
    node: &VisioShapeNode,
    hwnd: isize,
    pid: u32,
    tap_point: Option<(i32, i32)>,
) -> AdapterOutput {
    let res = build_single_node_selection_result(model, node);
    let cua_hint = if hwnd != 0 {
        Some(cua_bridge::build_cua_target_hint(&CuaTargetInput {
            pid,
            hwnd,
            target_rect: res.bounding_rect,
            target_pt: tap_point,
            fallback_win_rect: Some(model.viewport.screen_rect),
            control_type: if node.is_connector {
                "VisioConnector"
            } else {
                "VisioShape"
            },
            automation_id: &format!("visio-shape-{}", node.id),
            name: &res.display_name,
            menu_path: vec!["Visio".to_string(), model.page_name.clone()],
            ancestors_inner_to_outer: &[],
        }))
    } else {
        None
    };

    AdapterOutput {
        adapter: "visio".to_string(),
        badge: Some(res.badge),
        display_name: Some(res.display_name),
        geometry: Some(res.geometry),
        cua_hint,
        lines: res.lines,
        paths: res.paths,
    }
}

/// Converts a Box/Lasso region selection on `VisioPageModel` into `AdapterOutput` (pure, testable).
pub fn build_region_adapter_output(
    model: &VisioPageModel,
    region_rect: ScreenRect,
    lasso_polygon: Option<&[(i32, i32)]>,
    hwnd: isize,
    pid: u32,
) -> Option<AdapterOutput> {
    let res = build_region_selection_result(model, region_rect, lasso_polygon)?;
    let cua_hint = if hwnd != 0 {
        Some(cua_bridge::build_cua_target_hint(&CuaTargetInput {
            pid,
            hwnd,
            target_rect: res.bounding_rect,
            target_pt: None,
            fallback_win_rect: Some(model.viewport.screen_rect),
            control_type: if res.selected_nodes.len() > 1 {
                "VisioMultiNode"
            } else {
                "VisioShape"
            },
            automation_id: "visio-selection",
            name: &res.display_name,
            menu_path: vec!["Visio".to_string(), model.page_name.clone()],
            ancestors_inner_to_outer: &[],
        }))
    } else {
        None
    };

    Some(AdapterOutput {
        adapter: "visio".to_string(),
        badge: Some(res.badge),
        display_name: Some(res.display_name),
        geometry: Some(res.geometry),
        cua_hint,
        lines: res.lines,
        paths: res.paths,
    })
}

/// Builds a page-level summary `AdapterOutput` when the user picks the page background or
/// triggers a red doodle over an area without specific shapes.
pub fn build_page_overview_adapter_output(
    model: &VisioPageModel,
    hwnd: isize,
    pid: u32,
) -> AdapterOutput {
    let page_title = if model.page_name.trim().is_empty() {
        format!("第{}页", model.page_index)
    } else {
        truncate_chars(model.page_name.trim(), 18)
    };
    let display_name = format!("Visio·{page_title}");
    let badge = derive_visio_badge(model);

    let mut lines = Vec::new();
    let mut paths = Vec::new();
    push_common_doc_page_lines(model, &mut lines, &mut paths);

    let nodes = model.node_shapes();
    lines.push(format!(
        "visio_page_overview: {} nodes, {} flow edges",
        nodes.len(),
        model.edges.len()
    ));

    let owned_nodes: Vec<VisioShapeNode> = nodes.into_iter().cloned().collect();
    let ordered = topological_sort_nodes(owned_nodes, &model.edges);
    if !ordered.is_empty() {
        lines.push("visio_nodes:".to_string());
        for (idx, n) in ordered.iter().take(16).enumerate() {
            lines.push(format!(
                "  {}. [id={}] {} (master=\"{}\")",
                idx + 1,
                n.id,
                escape_inline(&n.display_label),
                escape_inline(&n.master_name)
            ));
        }
        if ordered.len() > 16 {
            lines.push(format!("  ... ({} more nodes)", ordered.len() - 16));
        }
    }
    if !model.edges.is_empty() {
        lines.push("visio_topology:".to_string());
        for e in model.edges.iter().take(20) {
            lines.push(format!("  {}", e.format_directed()));
        }
        if model.edges.len() > 20 {
            lines.push(format!("  ... ({} more edges)", model.edges.len() - 20));
        }
    }
    let chains = build_flow_chains(&ordered, &model.edges);
    if !chains.is_empty() {
        lines.push("visio_flow_chains:".to_string());
        for ch in chains.iter().take(6) {
            lines.push(format!("  {ch}"));
        }
    }

    let cua_hint = if hwnd != 0 {
        Some(cua_bridge::build_cua_target_hint(&CuaTargetInput {
            pid,
            hwnd,
            target_rect: model.viewport.screen_rect,
            target_pt: None,
            fallback_win_rect: Some(model.viewport.screen_rect),
            control_type: "VisioPage",
            automation_id: &format!("visio-page-{}", model.page_index),
            name: &display_name,
            menu_path: vec!["Visio".to_string(), page_title],
            ancestors_inner_to_outer: &[],
        }))
    } else {
        None
    };

    AdapterOutput {
        adapter: "visio".to_string(),
        badge: Some(badge),
        display_name: Some(display_name),
        geometry: Some(CapturedGeometry::Rect {
            rect: model.viewport.screen_rect,
        }),
        cua_hint,
        lines,
        paths,
    }
}

/// Standard deep-app adapter entrypoint called from `adapters/mod.rs` (wired in M4 Stage-2).
pub fn try_visio_adapter(ctx: &AdapterContext) -> Option<AdapterOutput> {
    if !matches(ctx) {
        return None;
    }
    let root_hwnd = HWND(ctx.hwnd as *mut c_void);
    let target_pid = (ctx.proc_meta.pid != 0).then_some(ctx.proc_meta.pid);
    let timeout_ms = if ctx.is_red_doodle {
        RED_DOODLE_VISIO_TIMEOUT_MS
    } else {
        DEFAULT_VISIO_COM_TIMEOUT_MS
    };

    if let Some(model) = fetch_visio_page_model(&ctx.broker, root_hwnd, target_pid, timeout_ms) {
        if let Some(bbox) = ctx.selection_bbox {
            if matches!(
                ctx.gesture,
                PickGestureKind::Box | PickGestureKind::Lasso | PickGestureKind::RedDoodle
            ) {
                if let Some(out) =
                    build_region_adapter_output(&model, bbox, None, ctx.hwnd, ctx.proc_meta.pid)
                {
                    return Some(out);
                }
            }
        }
        if let Some((tx, ty)) = ctx.tap_point {
            if ctx.gesture != PickGestureKind::DwellBackground {
                if let Some(node) = model.hit_test_point(tx, ty) {
                    return Some(build_single_node_adapter_output(
                        &model,
                        node,
                        ctx.hwnd,
                        ctx.proc_meta.pid,
                        Some((tx, ty)),
                    ));
                }
            }
        }
        return Some(build_page_overview_adapter_output(
            &model,
            ctx.hwnd,
            ctx.proc_meta.pid,
        ));
    }

    // Graceful offline/COM-unavailable fallback using command line & window title metadata.
    build_visio_cmdline_fallback(ctx)
}

/// Canonical `run(&ctx)` alias matching `office::run`, `explorer::run`, `browser::run`.
pub fn run(ctx: &AdapterContext) -> Option<AdapterOutput> {
    try_visio_adapter(ctx)
}

fn find_visio_path_in_cmdline(cmdline: &str) -> Option<String> {
    let trimmed = cmdline.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Split respecting quoted Windows arguments (`"C:\My Docs\flow.vsdx"`).
    let mut tokens: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    for ch in trimmed.chars() {
        match ch {
            '"' => {
                in_quotes = !in_quotes;
            }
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

    for tok in tokens.into_iter().skip(1) {
        let cleaned = tok.trim_matches(|c| c == '"' || c == '\'' || c == ',');
        let lower = cleaned.to_ascii_lowercase();
        if VISIO_FILE_EXTS.iter().any(|ext| lower.ends_with(ext)) {
            return Some(cleaned.to_string());
        }
    }
    None
}

fn build_visio_cmdline_fallback(ctx: &AdapterContext) -> Option<AdapterOutput> {
    let mut out = AdapterOutput::new("visio");
    let file_path = find_visio_path_in_cmdline(&ctx.proc_meta.cmdline);
    if let Some(ref p) = file_path {
        out.lines.push(format!("visio_document_path: {p}"));
        if Path::new(p).exists() {
            out.paths.push(p.clone());
        }
        if let Some(fname) = Path::new(p).file_name().map(|s| s.to_string_lossy().to_string()) {
            out.badge = Some(fname.clone());
            out.display_name = Some(format!("Visio·{}", truncate_chars(&fname, 18)));
        }
    } else if !ctx.window_title.trim().is_empty() {
        let title = ctx.window_title.trim();
        out.lines.push(format!("visio_window: {title}"));
        out.badge = Some("Visio".to_string());
        out.display_name = Some(format!("Visio·{}", truncate_chars(title, 18)));
    }
    if let Some(bbox) = ctx.selection_bbox {
        out.geometry = Some(CapturedGeometry::Rect { rect: bbox });
    }
    if out.lines.is_empty() {
        None
    } else {
        Some(out)
    }
}

// ============================================================================
// Pure Geometry, Topology Sorting & Text Helpers
// ============================================================================

fn push_common_doc_page_lines(
    model: &VisioPageModel,
    lines: &mut Vec<String>,
    paths: &mut Vec<String>,
) {
    if !model.doc_full_name.trim().is_empty() {
        let full = model.doc_full_name.trim().to_string();
        lines.push(format!("visio_document_path: {full}"));
        if Path::new(&full).exists() {
            paths.push(full);
        }
    } else if !model.doc_name.trim().is_empty() {
        lines.push(format!("visio_document: {}", model.doc_name.trim()));
    }
    let page_desc = if model.page_name.trim().is_empty() {
        format!("#{}", model.page_index)
    } else {
        format!("{} (#{})", model.page_name.trim(), model.page_index)
    };
    lines.push(format!("visio_page: {page_desc}"));
}

fn derive_visio_badge(model: &VisioPageModel) -> String {
    if !model.doc_name.trim().is_empty() {
        return model.doc_name.trim().to_string();
    }
    if !model.doc_full_name.trim().is_empty() {
        if let Some(fname) = Path::new(&model.doc_full_name)
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
        {
            if !fname.is_empty() {
                return fname;
            }
        }
    }
    "Visio".to_string()
}

fn format_single_node_display_name(node: &VisioShapeNode) -> String {
    format!("Visio·{}", node.short_label(18))
}

fn derive_shape_display_label(text: &str, master_name: &str, name: &str, id: i32) -> String {
    let first_line = single_line_excerpt(text, 48);
    if !first_line.is_empty() {
        return first_line;
    }
    let m = master_name.trim();
    if !m.is_empty() {
        return truncate_chars(m, 40);
    }
    let n = name.trim();
    if !n.is_empty() {
        return truncate_chars(n, 40);
    }
    format!("Shape#{id}")
}

fn normalize_multiline_text(raw: &str) -> String {
    raw.replace("\r\n", "\n")
        .replace('\r', "\n")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn single_line_excerpt(raw: &str, max_chars: usize) -> String {
    let collapsed = raw
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    truncate_chars(collapsed.trim(), max_chars)
}

fn truncate_chars(raw: &str, max_chars: usize) -> String {
    let trimmed = raw.trim();
    if max_chars == 0 {
        return String::new();
    }
    let count = trimmed.chars().count();
    if count <= max_chars {
        return trimmed.to_string();
    }
    let take = max_chars.saturating_sub(1);
    let mut out: String = trimmed.chars().take(take).collect();
    out.push('…');
    out
}

fn escape_inline(raw: &str) -> String {
    raw.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace(['\r', '\n'], " ")
}

#[inline]
fn rect_area(r: ScreenRect) -> i64 {
    (r.w.max(0) as i64) * (r.h.max(0) as i64)
}

#[inline]
fn rect_contains_point(r: ScreenRect, x: i32, y: i32) -> bool {
    r.w > 0 && r.h > 0 && x >= r.x && x <= r.x + r.w && y >= r.y && y <= r.y + r.h
}

#[inline]
fn rects_intersect(a: ScreenRect, b: ScreenRect) -> bool {
    a.w > 0
        && a.h > 0
        && b.w > 0
        && b.h > 0
        && a.x < b.x + b.w
        && a.x + a.w > b.x
        && a.y < b.y + b.h
        && a.y + a.h > b.y
}

fn rect_intersection_area(a: ScreenRect, b: ScreenRect) -> i64 {
    let ix1 = a.x.max(b.x);
    let iy1 = a.y.max(b.y);
    let ix2 = (a.x + a.w).min(b.x + b.w);
    let iy2 = (a.y + a.h).min(b.y + b.h);
    if ix2 <= ix1 || iy2 <= iy1 {
        0
    } else {
        (ix2 - ix1) as i64 * (iy2 - iy1) as i64
    }
}

fn union_rects(rects: &[ScreenRect]) -> Option<ScreenRect> {
    let first = *rects.first()?;
    let mut x1 = first.x;
    let mut y1 = first.y;
    let mut x2 = first.x + first.w.max(1);
    let mut y2 = first.y + first.h.max(1);
    for r in &rects[1..] {
        x1 = x1.min(r.x);
        y1 = y1.min(r.y);
        x2 = x2.max(r.x + r.w.max(1));
        y2 = y2.max(r.y + r.h.max(1));
    }
    Some(ScreenRect {
        x: x1,
        y: y1,
        w: (x2 - x1).max(1),
        h: (y2 - y1).max(1),
    })
}

fn pad_thin_rect(rect: ScreenRect, min_thickness: i32) -> ScreenRect {
    let mut out = rect;
    if out.w < min_thickness {
        let pad = (min_thickness - out.w + 1) / 2;
        out.x -= pad;
        out.w += pad * 2;
    }
    if out.h < min_thickness {
        let pad = (min_thickness - out.h + 1) / 2;
        out.y -= pad;
        out.h += pad * 2;
    }
    out
}

fn connector_distance_sq(node: &VisioShapeNode, x: i32, y: i32) -> f64 {
    if let Some([(x1, y1), (x2, y2)]) = node.connector_endpoints {
        point_to_segment_dist_sq(x as f64, y as f64, x1 as f64, y1 as f64, x2 as f64, y2 as f64)
    } else {
        let cx = node.screen_rect.x as f64 + node.screen_rect.w as f64 * 0.5;
        let cy = node.screen_rect.y as f64 + node.screen_rect.h as f64 * 0.5;
        let dx = x as f64 - cx;
        let dy = y as f64 - cy;
        dx * dx + dy * dy
    }
}

fn connector_hits_point(node: &VisioShapeNode, x: i32, y: i32) -> bool {
    if let Some([(x1, y1), (x2, y2)]) = node.connector_endpoints {
        let thresh = (MIN_CONNECTOR_HIT_THICKNESS_PX as f64) * 0.75;
        point_to_segment_dist_sq(x as f64, y as f64, x1 as f64, y1 as f64, x2 as f64, y2 as f64)
            <= thresh * thresh
    } else {
        rect_contains_point(node.hit_rect, x, y)
    }
}

fn point_to_segment_dist_sq(px: f64, py: f64, x1: f64, y1: f64, x2: f64, y2: f64) -> f64 {
    let dx = x2 - x1;
    let dy = y2 - y1;
    let len_sq = dx * dx + dy * dy;
    if len_sq <= 1e-6 {
        let ex = px - x1;
        let ey = py - y1;
        return ex * ex + ey * ey;
    }
    let t = (((px - x1) * dx + (py - y1) * dy) / len_sq).clamp(0.0, 1.0);
    let proj_x = x1 + t * dx;
    let proj_y = y1 + t * dy;
    let ex = px - proj_x;
    let ey = py - proj_y;
    ex * ex + ey * ey
}

fn point_in_polygon(px: f64, py: f64, poly: &[(i32, i32)]) -> bool {
    if poly.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let xi = poly[i].0 as f64;
        let yi = poly[i].1 as f64;
        let xj = poly[j].0 as f64;
        let yj = poly[j].1 as f64;
        let intersects = ((yi > py) != (yj > py))
            && (px < (xj - xi) * (py - yi) / ((yj - yi) + 1e-12) + xi);
        if intersects {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn shape_matches_region(
    rect: ScreenRect,
    bbox: ScreenRect,
    lasso_polygon: Option<&[(i32, i32)]>,
) -> bool {
    if !rects_intersect(rect, bbox) {
        return false;
    }
    let cx = rect.x + rect.w / 2;
    let cy = rect.y + rect.h / 2;

    if let Some(poly) = lasso_polygon.filter(|p| p.len() >= 3) {
        if point_in_polygon(cx as f64, cy as f64, poly) {
            return true;
        }
        let inset_x = (rect.w as f64 * 0.15).max(1.0);
        let inset_y = (rect.h as f64 * 0.15).max(1.0);
        let probes = [
            (rect.x as f64 + inset_x, rect.y as f64 + inset_y),
            ((rect.x + rect.w) as f64 - inset_x, rect.y as f64 + inset_y),
            (
                (rect.x + rect.w) as f64 - inset_x,
                (rect.y + rect.h) as f64 - inset_y,
            ),
            (rect.x as f64 + inset_x, (rect.y + rect.h) as f64 - inset_y),
        ];
        let hits = probes
            .iter()
            .filter(|&&(px, py)| point_in_polygon(px, py, poly))
            .count();
        return hits >= 2;
    }

    if rect_contains_point(bbox, cx, cy) {
        return true;
    }
    let inter = rect_intersection_area(rect, bbox);
    let area = rect_area(rect).max(1);
    inter * 100 >= area * 35
}

fn filter_enclosing_container_backdrops(
    nodes: Vec<VisioShapeNode>,
    bbox: ScreenRect,
) -> Vec<VisioShapeNode> {
    if nodes.len() < 3 {
        return nodes;
    }
    let bbox_area = rect_area(bbox).max(1);
    let mut areas: Vec<i64> = nodes.iter().map(|n| rect_area(n.screen_rect)).collect();
    areas.sort_unstable();
    let median_area = areas[areas.len() / 2].max(1);

    let filtered: Vec<VisioShapeNode> = nodes
        .iter()
        .filter(|cand| {
            let cand_area = rect_area(cand.screen_rect);
            if cand_area < median_area.saturating_mul(4) || cand_area * 100 < bbox_area * 70 {
                return true;
            }
            let enclosed_others = nodes
                .iter()
                .filter(|other| {
                    other.id != cand.id && rect_encloses_with_tol(cand.screen_rect, other.screen_rect, 4)
                })
                .count();
            enclosed_others < 2
        })
        .cloned()
        .collect();

    if filtered.is_empty() {
        nodes
    } else {
        filtered
    }
}

fn rect_encloses_with_tol(outer: ScreenRect, inner: ScreenRect, tol: i32) -> bool {
    inner.x >= outer.x - tol
        && inner.y >= outer.y - tol
        && inner.x + inner.w <= outer.x + outer.w + tol
        && inner.y + inner.h <= outer.y + outer.h + tol
}

fn visual_reading_cmp(a: &VisioShapeNode, b: &VisioShapeNode) -> std::cmp::Ordering {
    let row_band = ((a.screen_rect.h.min(b.screen_rect.h)) / 2).max(18);
    let dy = a.screen_rect.y - b.screen_rect.y;
    if dy.abs() > row_band {
        a.screen_rect.y.cmp(&b.screen_rect.y)
    } else {
        a.screen_rect
            .x
            .cmp(&b.screen_rect.x)
            .then_with(|| a.screen_rect.y.cmp(&b.screen_rect.y))
            .then_with(|| a.id.cmp(&b.id))
    }
}

/// Orders nodes topologically along directed `edges` using Kahn's algorithm,
/// breaking ties by visual reading order (row bands top->bottom, left->right).
/// Any cyclic nodes are appended deterministically in visual order.
fn topological_sort_nodes(
    mut nodes: Vec<VisioShapeNode>,
    edges: &[VisioFlowEdge],
) -> Vec<VisioShapeNode> {
    if nodes.len() <= 1 {
        return nodes;
    }
    nodes.sort_by(visual_reading_cmp);

    let rank_by_id: HashMap<i32, usize> = nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id, i))
        .collect();
    let mut indegree: HashMap<i32, usize> = nodes.iter().map(|n| (n.id, 0usize)).collect();
    let mut adj: HashMap<i32, Vec<i32>> = HashMap::new();

    let mut unique_pairs: BTreeSet<(i32, i32)> = BTreeSet::new();
    for e in edges {
        if e.from_id != e.to_id
            && rank_by_id.contains_key(&e.from_id)
            && rank_by_id.contains_key(&e.to_id)
            && unique_pairs.insert((e.from_id, e.to_id))
        {
            adj.entry(e.from_id).or_default().push(e.to_id);
            if let Some(d) = indegree.get_mut(&e.to_id) {
                *d += 1;
            }
        }
    }

    let mut ready: BTreeSet<(usize, i32)> = BTreeSet::new();
    for (id, &deg) in &indegree {
        if deg == 0 {
            if let Some(&rk) = rank_by_id.get(id) {
                ready.insert((rk, *id));
            }
        }
    }

    let mut order_ids = Vec::with_capacity(nodes.len());
    let mut placed: HashSet<i32> = HashSet::with_capacity(nodes.len());

    while let Some((_, u)) = ready.pop_first() {
        order_ids.push(u);
        placed.insert(u);
        if let Some(neighbors) = adj.get(&u) {
            for &v in neighbors {
                if let Some(deg) = indegree.get_mut(&v) {
                    *deg = deg.saturating_sub(1);
                    if *deg == 0 {
                        if let Some(&rk) = rank_by_id.get(&v) {
                            ready.insert((rk, v));
                        }
                    }
                }
            }
        }
    }

    // Append any nodes participating in cycles in their deterministic visual order.
    for n in &nodes {
        if !placed.contains(&n.id) {
            order_ids.push(n.id);
        }
    }

    let mut by_id: HashMap<i32, VisioShapeNode> = nodes.into_iter().map(|n| (n.id, n)).collect();
    order_ids
        .into_iter()
        .filter_map(|id| by_id.remove(&id))
        .collect()
}

/// Builds human-readable linear flow chains (e.g. `提交申请 -> 部门审批 -> 归档结束`)
/// from ordered nodes and internal directed edges.
fn build_flow_chains(nodes: &[VisioShapeNode], edges: &[VisioFlowEdge]) -> Vec<String> {
    if nodes.is_empty() || edges.is_empty() {
        return Vec::new();
    }
    let label_by_id: HashMap<i32, &str> = nodes
        .iter()
        .map(|n| (n.id, n.display_label.as_str()))
        .collect();
    let mut adj: HashMap<i32, Vec<i32>> = HashMap::new();
    let mut indeg: HashMap<i32, usize> = nodes.iter().map(|n| (n.id, 0usize)).collect();

    for e in edges {
        if label_by_id.contains_key(&e.from_id) && label_by_id.contains_key(&e.to_id) {
            let list = adj.entry(e.from_id).or_default();
            if !list.contains(&e.to_id) {
                list.push(e.to_id);
                if let Some(d) = indeg.get_mut(&e.to_id) {
                    *d += 1;
                }
            }
        }
    }

    let mut roots: Vec<i32> = nodes
        .iter()
        .filter(|n| indeg.get(&n.id).copied().unwrap_or(0) == 0 && adj.contains_key(&n.id))
        .map(|n| n.id)
        .collect();
    if roots.is_empty() {
        // Cyclic graph: seed from first node that has outgoing edges.
        if let Some(first) = nodes.iter().find(|n| adj.contains_key(&n.id)) {
            roots.push(first.id);
        }
    }

    const MAX_VISIO_CHAIN_QUEUE: usize = 2048;
    const MAX_VISIO_CHAIN_STEPS: usize = 4096;

    let mut chains: Vec<String> = Vec::new();
    let mut queue: VecDeque<Vec<i32>> = roots.into_iter().map(|r| vec![r]).collect();
    let mut steps = 0usize;

    while let Some(path) = queue.pop_front() {
        if chains.len() >= 8 || steps >= MAX_VISIO_CHAIN_STEPS {
            break;
        }
        steps += 1;
        let Some(&last) = path.last() else {
            continue;
        };
        let nexts = adj.get(&last).cloned().unwrap_or_default();
        let unvisited_nexts: Vec<i32> = nexts
            .into_iter()
            .filter(|nid| !path.contains(nid))
            .collect();
        if unvisited_nexts.is_empty() {
            if path.len() >= 2 {
                let text = path
                    .iter()
                    .filter_map(|id| label_by_id.get(id).copied())
                    .collect::<Vec<_>>()
                    .join(" -> ");
                if !chains.contains(&text) {
                    chains.push(text);
                }
            }
        } else {
            for nid in unvisited_nexts {
                if path.len() < 16 && queue.len() < MAX_VISIO_CHAIN_QUEUE {
                    let mut next_path = path.clone();
                    next_path.push(nid);
                    queue.push_back(next_path);
                }
            }
        }
    }

    chains
}

// ============================================================================
// Unit Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_three_node_flowchart_json() -> &'static str {
        r#"{
            "docFullName": "C:\\Work\\审批流程.vsdx",
            "docName": "审批流程.vsdx",
            "pageIndex": 1,
            "pageName": "采购主流程",
            "pageWidth": 11.0,
            "pageHeight": 8.5,
            "zoom": 1.0,
            "showRulers": true,
            "windowHwnd": 0,
            "viewRect": { "left": 0.0, "top": 8.0, "width": 10.0, "height": 8.0 },
            "windowRect": { "left": 100, "top": 50, "width": 1000, "height": 800 },
            "shapes": [
                {
                    "id": 1,
                    "name": "Start/End.1",
                    "nameU": "Start/End.1",
                    "text": "提交申请",
                    "masterName": "Start/End",
                    "oneD": false,
                    "shapeType": 3,
                    "pinX": 2.0,
                    "pinY": 6.0,
                    "width": 1.6,
                    "height": 0.8,
                    "zOrder": 1
                },
                {
                    "id": 2,
                    "name": "Process.2",
                    "nameU": "Process.2",
                    "text": "部门审批",
                    "masterName": "Process",
                    "oneD": false,
                    "shapeType": 3,
                    "pinX": 5.0,
                    "pinY": 6.0,
                    "width": 1.6,
                    "height": 0.8,
                    "zOrder": 2
                },
                {
                    "id": 3,
                    "name": "Process.3",
                    "nameU": "Process.3",
                    "text": "财务打款",
                    "masterName": "Process",
                    "oneD": false,
                    "shapeType": 3,
                    "pinX": 8.0,
                    "pinY": 6.0,
                    "width": 1.6,
                    "height": 0.8,
                    "zOrder": 3
                },
                {
                    "id": 4,
                    "name": "End.4",
                    "nameU": "End.4",
                    "text": "归档完成",
                    "masterName": "Start/End",
                    "oneD": false,
                    "shapeType": 3,
                    "pinX": 8.0,
                    "pinY": 2.0,
                    "width": 1.6,
                    "height": 0.8,
                    "zOrder": 4
                },
                {
                    "id": 10,
                    "name": "Dynamic connector.10",
                    "nameU": "Dynamic connector.10",
                    "text": "发起",
                    "masterName": "Dynamic connector",
                    "oneD": true,
                    "shapeType": 3,
                    "beginX": 2.8,
                    "beginY": 6.0,
                    "endX": 4.2,
                    "endY": 6.0,
                    "beginArrow": 0,
                    "endArrow": 4,
                    "zOrder": 5
                },
                {
                    "id": 11,
                    "name": "Dynamic connector.11",
                    "nameU": "Dynamic connector.11",
                    "text": "审批通过",
                    "masterName": "Dynamic connector",
                    "oneD": true,
                    "shapeType": 3,
                    "beginX": 5.8,
                    "beginY": 6.0,
                    "endX": 7.2,
                    "endY": 6.0,
                    "beginArrow": 0,
                    "endArrow": 4,
                    "zOrder": 6
                },
                {
                    "id": 12,
                    "name": "Dynamic connector.12",
                    "nameU": "Dynamic connector.12",
                    "text": "完成",
                    "masterName": "Dynamic connector",
                    "oneD": true,
                    "shapeType": 3,
                    "beginX": 8.0,
                    "beginY": 5.6,
                    "endX": 8.0,
                    "endY": 2.4,
                    "beginArrow": 0,
                    "endArrow": 4,
                    "zOrder": 7
                }
            ],
            "connects": [
                { "fromSheetId": 10, "fromSheetName": "Dynamic connector.10", "toSheetId": 1, "toSheetName": "Start/End.1", "fromPart": 9, "toPart": 3, "fromCell": "BeginX", "toCell": "PinX" },
                { "fromSheetId": 10, "fromSheetName": "Dynamic connector.10", "toSheetId": 2, "toSheetName": "Process.2", "fromPart": 12, "toPart": 1, "fromCell": "EndX", "toCell": "PinX" },
                { "fromSheetId": 11, "fromSheetName": "Dynamic connector.11", "toSheetId": 2, "toSheetName": "Process.2", "fromPart": 9, "toPart": 3, "fromCell": "BeginX", "toCell": "PinX" },
                { "fromSheetId": 11, "fromSheetName": "Dynamic connector.11", "toSheetId": 3, "toSheetName": "Process.3", "fromPart": 12, "toPart": 1, "fromCell": "EndX", "toCell": "PinX" },
                { "fromSheetId": 12, "fromSheetName": "Dynamic connector.12", "toSheetId": 3, "toSheetName": "Process.3", "fromPart": 9, "toPart": 4, "fromCell": "BeginX", "toCell": "PinX" },
                { "fromSheetId": 12, "fromSheetName": "Dynamic connector.12", "toSheetId": 4, "toSheetName": "End.4", "fromPart": 12, "toPart": 6, "fromCell": "EndX", "toCell": "PinX" }
            ]
        }"#
    }

    #[test]
    fn visio_script_is_strictly_read_only_with_zero_select_and_retry_guard() {
        let script = build_visio_snapshot_script();
        let lower = script.to_ascii_lowercase();
        assert!(
            !lower.contains(".select("),
            "Visio COM script must NEVER call .Select("
        );
        assert!(
            !lower.contains(".selectall(") && !lower.contains(".deselectall("),
            "Visio COM script must NEVER mutate ActiveWindow selection"
        );
        assert!(
            !lower.contains("exit 0"),
            "Persistent STA script must use `return`, never `exit 0`"
        );
        assert!(
            script.contains("RPC_E_CALL_REJECTED") && script.contains("-2147418111"),
            "Visio COM script must include RPC_E_CALL_REJECTED retry guard"
        );
        assert!(
            script.contains("GetViewRect") && script.contains("GetWindowRect"),
            "Visio COM script must query GetViewRect and GetWindowRect"
        );
        assert!(
            script.contains("FromSheet") && script.contains("ToSheet"),
            "Visio COM script must read Connects FromSheet/ToSheet"
        );

        let req = build_visio_com_request(Some(4242), 900, Some("visio:4242".to_string()));
        assert_eq!(req.prog_id, VISIO_PROG_ID);
        assert_eq!(req.target_pid, Some(4242));
        assert_eq!(req.timeout_ms, 900);
    }

    #[test]
    fn parses_shapes_and_connects_json_including_ps51_single_object_quirk() {
        let raw = parse_visio_snapshot_json(sample_three_node_flowchart_json())
            .expect("parse full flowchart json");
        assert_eq!(raw.doc_name, "审批流程.vsdx");
        assert_eq!(raw.page_name, "采购主流程");
        assert_eq!(raw.shapes.len(), 7);
        assert_eq!(raw.connects.len(), 6);

        // PowerShell 5.1 ConvertTo-Json serializes 1-item arrays as bare objects `{...}`.
        let single_obj_json = r#"{
            "docName": "single.vsdx",
            "pageIndex": 1,
            "pageName": "页-1",
            "viewRect": { "left": 0.0, "top": 10.0, "width": 10.0, "height": 10.0 },
            "windowRect": { "left": 0, "top": 0, "width": 1000, "height": 1000 },
            "shapes": { "id": 7, "name": "Process.7", "text": "唯一节点", "pinX": 5.0, "pinY": 5.0, "width": 2.0, "height": 1.0 },
            "connects": null
        }"#;
        let parsed_single = parse_visio_snapshot_json(single_obj_json)
            .expect("parse single-object shapes json");
        assert_eq!(parsed_single.shapes.len(), 1);
        assert_eq!(parsed_single.shapes[0].id, 7);
        assert_eq!(parsed_single.shapes[0].text, "唯一节点");
        assert!(parsed_single.connects.is_empty());
    }

    #[test]
    fn maps_get_view_rect_and_window_rect_coordinates_with_subpixel_precision() {
        // 100 px per inch along both axes; viewport anchored at (-1920 + 120, 80) (negative multi-monitor!).
        let view = VisioViewRect {
            left: -1.0,
            top: 9.0,
            width: 10.0,
            height: 8.0,
        };
        let win = VisioWindowRect {
            left: 120,
            top: 80,
            width: 1000,
            height: 800,
        };
        let xform = VisioViewportTransform::from_window_rect(view, win, Some((-1920, 0)))
            .expect("valid viewport transform");
        assert_eq!(
            xform.screen_rect,
            ScreenRect {
                x: -1800,
                y: 80,
                w: 1000,
                h: 800
            }
        );

        // Shape at PinX=2.0, PinY=6.0, Width=2.0, Height=1.0 -> page box [1.0..3.0] x [5.5..6.5].
        // u_left = (1.0 - (-1.0))/10 = 0.2 -> sx = -1800 + 200 = -1600
        // u_right = (3.0 - (-1.0))/10 = 0.4 -> sx2 = -1800 + 400 = -1400 (w=200)
        // v_top = (9.0 - 6.5)/8 = 2.5/8 = 0.3125 -> sy = 80 + 250 = 330
        // v_bottom = (9.0 - 5.5)/8 = 3.5/8 = 0.4375 -> sy2 = 80 + 350 = 430 (h=100)
        let shape = VisioRawShape {
            id: 1,
            name: "Process.1".to_string(),
            pin_x: 2.0,
            pin_y: 6.0,
            width: 2.0,
            height: 1.0,
            ..Default::default()
        };
        let rect = xform
            .project_shape_to_screen(&shape)
            .expect("project 2D shape");
        assert_eq!(
            rect,
            ScreenRect {
                x: -1600,
                y: 330,
                w: 200,
                h: 100
            }
        );

        // Inverse roundtrip accuracy check (< 1e-4 inch error).
        let (sx, sy) = xform.page_point_to_screen(2.345, 5.678);
        let (px, py) = xform.screen_point_to_page(sx, sy);
        assert!((px - 2.345).abs() < 1e-6);
        assert!((py - 5.678).abs() < 1e-6);

        // Rotated 90-degree shape swaps width and height cleanly.
        let rotated = VisioRawShape {
            id: 2,
            name: "Rotated.2".to_string(),
            pin_x: 4.0,
            pin_y: 5.0,
            width: 2.0,
            height: 1.0,
            angle_rad: std::f64::consts::FRAC_PI_2,
            ..Default::default()
        };
        let rot_rect = xform
            .project_shape_to_screen(&rotated)
            .expect("project rotated shape");
        assert_eq!(rot_rect.w, 100);
        assert_eq!(rot_rect.h, 200);
    }

    #[test]
    fn builds_from_sheet_to_sheet_topology_for_1d_connectors_reversed_arrows_and_direct_glue() {
        let raw = parse_visio_snapshot_json(sample_three_node_flowchart_json()).unwrap();
        let model = VisioPageModel::from_raw_snapshot(raw, None, None).expect("build model");

        assert_eq!(model.edges.len(), 3);
        assert_eq!(model.edges[0].from_id, 1);
        assert_eq!(model.edges[0].to_id, 2);
        assert_eq!(model.edges[0].connector_id, Some(10));
        assert_eq!(model.edges[0].connector_label, "发起");

        assert_eq!(model.edges[1].from_id, 2);
        assert_eq!(model.edges[1].to_id, 3);
        assert_eq!(model.edges[1].connector_id, Some(11));
        assert_eq!(model.edges[1].connector_label, "审批通过");

        assert_eq!(model.edges[2].from_id, 3);
        assert_eq!(model.edges[2].to_id, 4);
        assert_eq!(model.edges[2].connector_id, Some(12));

        // Verify upstream/downstream queries on middle node #2 ("部门审批").
        let up = model.upstream_edges_for(2);
        let down = model.downstream_edges_for(2);
        assert_eq!(up.len(), 1);
        assert_eq!(up[0].from_label, "提交申请");
        assert_eq!(down.len(), 1);
        assert_eq!(down[0].to_label, "财务打款");

        // Test reversed BeginArrow connector + direct 2D-to-2D FromSheet -> ToSheet glue.
        let mut shapes = model.shapes.clone();
        // Flip connector 10 so BeginArrow=4, EndArrow=0 => flow reverses to 2 -> 1!
        shapes
            .iter_mut()
            .find(|s| s.id == 10)
            .unwrap()
            .begin_arrow = 4;
        shapes
            .iter_mut()
            .find(|s| s.id == 10)
            .unwrap()
            .end_arrow = 0;

        let mut custom_connects = model.raw_connects.clone();
        custom_connects.push(VisioRawConnect {
            from_sheet_id: 4,
            from_sheet_name: "End.4".to_string(),
            to_sheet_id: 1,
            to_sheet_name: "Start/End.1".to_string(),
            from_part: 3,
            to_part: 1,
            from_cell: "PinX".to_string(),
            to_cell: "PinX".to_string(),
        });

        let edges = build_visio_flow_edges(&shapes, &custom_connects);
        assert!(
            edges.iter().any(|e| e.connector_id == Some(10) && e.from_id == 2 && e.to_id == 1),
            "BeginArrow-only connector must reverse flow to 2 -> 1"
        );
        assert!(
            edges.iter().any(|e| e.connector_id.is_none() && e.from_id == 4 && e.to_id == 1),
            "Direct 2D FromSheet -> ToSheet glue must emit directed edge 4 -> 1"
        );
    }

    #[test]
    fn hover_and_single_tap_output_exact_rect_display_name_and_topology() {
        let raw = parse_visio_snapshot_json(sample_three_node_flowchart_json()).unwrap();
        let model = VisioPageModel::from_raw_snapshot(raw, None, None).expect("build model");

        // Node 2 ("部门审批"): PinX=5.0, PinY=6.0, W=1.6, H=0.8
        // In windowRect (100, 50, 1000, 800) with view (0, 8, 10, 8): 100px/in
        // Center = (100 + 500, 50 + 200) = (600, 250); Rect = (520, 210, 160, 80).
        let hov = hover_hit_test_in_model(&model, 999, 600, 250);
        match hov {
            VisioHoverLookup::Hit(hit) => {
                assert_eq!(hit.shape_id, 2);
                assert_eq!(hit.rect, ScreenRect { x: 520, y: 210, w: 160, h: 80 });
                assert_eq!(hit.display_name, "Visio·部门审批");
                assert_eq!(
                    hit.geometry,
                    CapturedGeometry::Rect {
                        rect: ScreenRect { x: 520, y: 210, w: 160, h: 80 }
                    }
                );
            }
            other => panic!("expected Hit for node 2, got {other:?}"),
        }

        // Empty canvas inside viewport -> InsideCanvasEmpty
        assert!(matches!(
            hover_hit_test_in_model(&model, 999, 200, 600),
            VisioHoverLookup::InsideCanvasEmpty { page_index: 1, .. }
        ));
        // Outside viewport -> OutsideCanvas
        assert_eq!(
            hover_hit_test_in_model(&model, 999, 10, 10),
            VisioHoverLookup::OutsideCanvas
        );

        // Single-node AdapterOutput via tap on node 2
        let node2 = model.hit_test_point(600, 250).expect("hit node 2");
        let out = build_single_node_adapter_output(&model, node2, 0, 0, Some((600, 250)));
        assert_eq!(out.adapter, "visio");
        assert_eq!(out.display_name.as_deref(), Some("Visio·部门审批"));
        assert_eq!(
            out.geometry,
            Some(CapturedGeometry::Rect {
                rect: ScreenRect { x: 520, y: 210, w: 160, h: 80 }
            })
        );
        let joined = out.lines.join("\n");
        assert!(joined.contains("visio_upstream:"));
        assert!(joined.contains("[1] 提交申请 --(发起)--> [2] 部门审批"));
        assert!(joined.contains("visio_downstream:"));
        assert!(joined.contains("[2] 部门审批 --(审批通过)--> [3] 财务打款"));
    }

    #[test]
    fn box_and_lasso_multi_node_selection_emits_multinode_geometry_and_topology() {
        let raw = parse_visio_snapshot_json(sample_three_node_flowchart_json()).unwrap();
        let model = VisioPageModel::from_raw_snapshot(raw, None, None).expect("build model");

        // Box covering the top row (nodes 1, 2, 3 at y=[210..290], x=[220..980]), excluding node 4 (y=610).
        let top_row_box = ScreenRect {
            x: 180,
            y: 180,
            w: 840,
            h: 150,
        };
        let out = build_region_adapter_output(&model, top_row_box, None, 0, 0)
            .expect("build multi-node output");

        assert_eq!(out.adapter, "visio");
        assert_eq!(out.display_name.as_deref(), Some("Visio·3个节点"));
        assert_eq!(out.badge.as_deref(), Some("审批流程.vsdx"));
        match out.geometry {
            Some(CapturedGeometry::MultiNode { ref nodes }) => {
                assert_eq!(nodes.len(), 3);
                assert_eq!(nodes[0], ScreenRect { x: 220, y: 210, w: 160, h: 80 });
                assert_eq!(nodes[1], ScreenRect { x: 520, y: 210, w: 160, h: 80 });
                assert_eq!(nodes[2], ScreenRect { x: 820, y: 210, w: 160, h: 80 });
            }
            other => panic!("expected MultiNode with 3 rects, got {other:?}"),
        }

        let joined = out.lines.join("\n");
        assert!(joined.contains("visio_selection: 3 nodes, 2 internal connections"));
        assert!(joined.contains("[1] 提交申请 --(发起)--> [2] 部门审批"));
        assert!(joined.contains("[2] 部门审批 --(审批通过)--> [3] 财务打款"));
        assert!(joined.contains("提交申请 -> 部门审批 -> 财务打款"));
        // External downstream connection from node 3 -> off-box node 4 ("归档完成") must also surface!
        assert!(joined.contains("visio_downstream_external:"));
        assert!(joined.contains("[3] 财务打款 --(完成)--> [4] 归档完成"));

        // Lasso polygon circling only node 1 (center 300,250) and node 2 (center 600,250), skipping node 3 (900,250).
        let lasso_poly = vec![
            (190, 190),
            (720, 190),
            (720, 320),
            (190, 320),
        ];
        let lasso_bbox = ScreenRect {
            x: 190,
            y: 190,
            w: 530,
            h: 130,
        };
        let lasso_out =
            build_region_adapter_output(&model, lasso_bbox, Some(&lasso_poly), 0, 0)
                .expect("build lasso 2-node output");
        assert_eq!(lasso_out.display_name.as_deref(), Some("Visio·2个节点"));
        match lasso_out.geometry {
            Some(CapturedGeometry::MultiNode { ref nodes }) => assert_eq!(nodes.len(), 2),
            other => panic!("expected 2-node MultiNode, got {other:?}"),
        }
    }

    #[test]
    fn visio_window_matcher_recognizes_exe_class_and_title() {
        assert!(is_visio_exe("VISIO.EXE"));
        assert!(!is_visio_exe("powerpnt.exe"));
        assert!(is_visio_window("visio.exe", "", ""));
        assert!(is_visio_window("", "VISIOA", ""));
        assert!(is_visio_window("", "VISIOG", ""));
        assert!(is_visio_window("", "", "Architecture.vsdx - Microsoft Visio"));
        assert!(!is_visio_window("msedge.exe", "Chrome_WidgetWin_1", "Visio docs"));
    }

    #[test]
    fn hover_prefers_inner_process_node_over_enclosing_swimlane_container() {
        let json = r#"{
            "docName": "swimlane.vsdx",
            "pageIndex": 1,
            "pageName": "跨职能流程",
            "viewRect": { "left": 0.0, "top": 8.0, "width": 10.0, "height": 8.0 },
            "windowRect": { "left": 0, "top": 0, "width": 1000, "height": 800 },
            "shapes": [
                {
                    "id": 100,
                    "name": "Swimlane.100",
                    "text": "研发部泳道",
                    "masterName": "Swimlane",
                    "oneD": false,
                    "shapeType": 2,
                    "pinX": 5.0,
                    "pinY": 5.0,
                    "width": 8.0,
                    "height": 4.0,
                    "zOrder": 10
                },
                {
                    "id": 101,
                    "name": "Process.101",
                    "text": "代码评审",
                    "masterName": "Process",
                    "oneD": false,
                    "shapeType": 3,
                    "pinX": 3.0,
                    "pinY": 5.0,
                    "width": 1.6,
                    "height": 0.8,
                    "zOrder": 2
                },
                {
                    "id": 102,
                    "name": "Process.102",
                    "text": "合并主干",
                    "masterName": "Process",
                    "oneD": false,
                    "shapeType": 3,
                    "pinX": 6.5,
                    "pinY": 5.0,
                    "width": 1.6,
                    "height": 0.8,
                    "zOrder": 3
                }
            ],
            "connects": []
        }"#;
        let raw = parse_visio_snapshot_json(json).unwrap();
        let model = VisioPageModel::from_raw_snapshot(raw, None, None).unwrap();

        // Point inside inner Process.101 (center 300,300) must pick Process.101 despite Swimlane having higher zOrder!
        let hit = model.hit_test_point(300, 300).expect("hit inner node");
        assert_eq!(hit.id, 101);
        assert_eq!(hit.text, "代码评审");

        // Box around both inner nodes (and overlapping Swimlane) must filter out the Swimlane backdrop!
        let box_rect = ScreenRect {
            x: 150,
            y: 180,
            w: 680,
            h: 240,
        };
        let sel = model.select_in_region(box_rect, None);
        assert_eq!(sel.nodes.len(), 2);
        assert_eq!(sel.nodes[0].id, 101);
        assert_eq!(sel.nodes[1].id, 102);
    }

    #[test]
    fn cyclic_flowchart_terminates_cleanly_and_connector_hit_emits_polyline() {
        let raw = parse_visio_snapshot_json(sample_three_node_flowchart_json()).unwrap();
        let mut model = VisioPageModel::from_raw_snapshot(raw, None, None).unwrap();

        // Hit the 1D horizontal connector #10 between node 1 (right=380) and node 2 (left=520) at y=250.
        let conn = model.hit_test_point(450, 250).expect("hit 1D connector");
        assert_eq!(conn.id, 10);
        assert!(conn.is_connector);
        assert!(matches!(
            conn.single_geometry(),
            CapturedGeometry::Polyline { closed: false, .. }
        ));

        // Add a reject cycle edge 2 -> 1 and verify topological sort & chain generation terminate.
        model.edges.push(VisioFlowEdge {
            from_id: 2,
            from_label: "部门审批".to_string(),
            to_id: 1,
            to_label: "提交申请".to_string(),
            connector_id: Some(99),
            connector_name: "Dynamic connector.99".to_string(),
            connector_label: "驳回".to_string(),
            raw_from_sheet_id: 99,
            raw_to_sheet_id: 1,
        });
        let full_box = ScreenRect {
            x: 100,
            y: 50,
            w: 1000,
            h: 800,
        };
        let sel = model.select_in_region(full_box, None);
        assert_eq!(sel.nodes.len(), 4);
        assert!(!sel.flow_chains.is_empty());

        let page_out = build_page_overview_adapter_output(&model, 0, 0);
        assert_eq!(page_out.display_name.as_deref(), Some("Visio·采购主流程"));
        assert!(matches!(page_out.geometry, Some(CapturedGeometry::Rect { .. })));
    }

    #[test]
    fn extracts_quoted_visio_document_path_from_cmdline() {
        assert_eq!(
            find_visio_path_in_cmdline(
                r#""C:\Program Files\Microsoft Office\root\Office16\VISIO.EXE" "D:\Work Docs\系统架构.vsdx""#
            ).as_deref(),
            Some(r#"D:\Work Docs\系统架构.vsdx"#)
        );
        assert_eq!(
            find_visio_path_in_cmdline(r#"visio.exe /n C:\tmp\flow.vsdm"#).as_deref(),
            Some(r#"C:\tmp\flow.vsdm"#)
        );
        assert!(find_visio_path_in_cmdline(r#""C:\Office\VISIO.EXE" /automation"#).is_none());
    }
}
