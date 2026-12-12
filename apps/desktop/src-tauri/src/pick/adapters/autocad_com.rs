//! Autodesk AutoCAD COM semantic adapter (Wave M5 slice `m5-autocad`).
//!
//! Connects read-only to a running `AutoCAD.Application` instance through the medium-integrity
//! persistent PowerShell STA channel (`BrokerClient::call_autocad_com` -> `BrokerChannel::CadSta`),
//! reusing `$global:ATP_COM_CACHE`, with built-in `RPC_E_CALL_REJECTED` retries, **zero `.Select(`**
//! calls, and **zero `exit`** statements so the persistent STA host stays alive across calls.
//!
//! Capabilities:
//! 1. Reads active `.dwg` full path, layout/space (`TILEMODE`/`CVPORT`/`CTAB`), `INSUNITS`,
//!    active viewport (`VIEWCTR`/`VIEWSIZE`/`SCREENSIZE`/`VIEWDIR`/`VIEWTWIST`), and current UCS
//!    (`UCSORG`/`UCSXDIR`/`UCSYDIR`/`UCSNAME`).
//! 2. Performs single-pass Rust-side Per-Monitor DPI viewport conversion to inverse-map physical
//!    screen click / selection points to model-space `(wx, wy, wz)` and UCS `(ux, uy, uz)`, and
//!    projects WCS/OCS entity geometry back to physical screen coordinates.
//! 3. Picks nearby entities (nearest wireframe/entity for Tap/Hover; multi-entity for Box/Lasso),
//!    extracting `ObjectName`, `Layer`, `Handle`, `Color` (ACI + TrueColor), endpoints / center &
//!    radius / polyline vertices & bulges, and `Length` / `Area`.
//! 4. Projects lines, polylines (including curved bulge arcs), arcs, circles, ellipses, and splines
//!    into `CapturedGeometry::Polyline` (and multi-entity selections into `CapturedGeometry::MultiNode`
//!    or merged contour), outputting concise `display_name` (e.g. `AutoCAD·墙体层 直线`) and
//!    background-ready `CuaTargetHint`.
//!
//! WIRE-TODO (for `m5-wire` Stage-2 integration):
//! 1. `adapters/mod.rs`: Register `if autocad_com::matches(&ctx) { if let Some(o) = autocad_com::try_autocad_adapter(&ctx) { list.push(o); } }`
//!    inside `collect_deep_adapter_outputs`.
//! 2. `adapters/wave_b.rs`: Remove or forward the legacy `try_cad_adapter` AutoCAD placeholder so
//!    `autocad_com` is not duplicated during `collect_deep_adapter_outputs`.
//! 3. `pick/mod.rs`:
//!    - Ensure `picked_hitmap` branches do NOT short-circuit before `collect_deep_adapter_outputs`
//!      so AutoCAD picks always attach DWG path, entity metadata, geometry, and `cua_hint`.
//!    - Optional hover live highlight: call `autocad_com::lookup_or_refresh_autocad_hover_at(...)`
//!      when hovering `acad.exe` canvas and call `autocad_com::invalidate_autocad_hover_cache()`
//!      on scroll/zoom invalidation (`scout::on_scroll_invalidate`).
//! 4. `pick/blue_selection.rs`: When Box/Lasso completes on AutoCAD, pass `selection_bbox` (and
//!    optional lasso polygon via `autocad_com::pick_autocad_entities_in_region`) into deep adapters.
//! 5. `pick/profile.rs`: Update `acad.exe` builtin profile `adapter` from `None` to `Some("autocad")`.

use crate::broker::{BrokerClient, ComScriptReq};
use crate::captures::ScreenRect;
use crate::pick::adapters::{AdapterContext, AdapterOutput};
use crate::pick::cua_bridge::{self, CuaTargetInput};
use crate::pick::grounding::{dip_to_px, dpi_scale_for_point, sanitize_dpi_scale};
use crate::pick::types::{CapturedGeometry, PickGestureKind};
use crate::window::{dpi_scale_for_hwnd, get_hwnd_class_name};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::{BTreeSet, HashSet};
use std::f64::consts::{PI, TAU};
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

/// Canonical COM ProgID for Autodesk AutoCAD.
pub const AUTOCAD_PROG_ID: &str = "AutoCAD.Application";
/// Default timeout budget (ms) for interactive AutoCAD COM queries.
pub const DEFAULT_AUTOCAD_COM_TIMEOUT_MS: u64 = 1300;
/// Bounded timeout budget (ms) when invoked silently during Red Doodle capture.
pub const RED_DOODLE_AUTOCAD_TIMEOUT_MS: u64 = 450;
/// Timeout budget (ms) for background hover snapshot refreshes.
const HOVER_AUTOCAD_COM_TIMEOUT_MS: u64 = 1000;
/// Fresh TTL (ms) for hover snapshots before triggering an async refresh.
const AUTOCAD_HOVER_FRESH_MS: u64 = 1200;
/// Maximum age (ms) a cached hover snapshot may still be served while refreshing asynchronously.
const AUTOCAD_HOVER_STALE_SERVE_MS: u64 = 4500;
/// Cooldown (ms) after a failed hover COM probe to avoid hammering a busy/closed AutoCAD.
const AUTOCAD_HOVER_FAIL_COOLDOWN_MS: u64 = 1800;
/// Default entity edge/wireframe hit tolerance in logical DIPs (scaled once by Per-Monitor DPI).
pub const ENTITY_HIT_TOLERANCE_DIP: i32 = 10;
/// Minimum screen bounding box thickness (px) for thin horizontal/vertical lines.
const MIN_ENTITY_RECT_PX: i32 = 4;

const AUTOCAD_EXES: &[&str] = &["acad.exe", "acadlt.exe"];
const AUTOCAD_FILE_EXTS: &[&str] = &[".dwg", ".dxf", ".dwt", ".dws"];

// ============================================================================
// Process & Window Detection
// ============================================================================

/// Returns `true` if `exe_name` belongs to Autodesk AutoCAD / AutoCAD LT.
pub fn is_autocad_exe(exe_name: &str) -> bool {
    let trimmed = exe_name.trim();
    if trimmed.is_empty() {
        return false;
    }
    let base = Path::new(trimmed)
        .file_name()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_else(|| trimmed.to_ascii_lowercase());
    AUTOCAD_EXES.iter().any(|candidate| *candidate == base)
}

/// Returns `true` if the process name, AutoCAD-specific window class, or (when exe is absent)
/// window title identifies an AutoCAD drawing window.
pub fn is_autocad_window(exe_name: &str, window_class: &str, window_title: &str) -> bool {
    if is_autocad_exe(exe_name) {
        return true;
    }
    let cls_lower = window_class.trim().to_ascii_lowercase();
    if cls_lower.contains("autocad") || cls_lower.contains("acad") {
        return true;
    }
    if exe_name.trim().is_empty() {
        let title_lower = window_title.trim().to_ascii_lowercase();
        if title_lower.contains("autocad")
            || AUTOCAD_FILE_EXTS
                .iter()
                .any(|ext| title_lower.contains(ext))
        {
            return true;
        }
    }
    false
}

/// Standard adapter matcher for `collect_deep_adapter_outputs`.
pub fn matches(ctx: &AdapterContext) -> bool {
    is_autocad_window(&ctx.proc_meta.exe_name, &ctx.window_class, &ctx.window_title)
}

// ============================================================================
// Serde Helpers & Raw AutoCAD COM Snapshot Types
// ============================================================================

/// Deserializes a JSON array that PowerShell 5.1 `ConvertTo-Json` may emit as `null`,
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

/// Deserializes an optional 3D coordinate `[x, y, z]` (accepting 2D `[x, y]` with `z = 0.0`).
fn deserialize_opt_point3<'de, D>(deserializer: D) -> Result<Option<[f64; 3]>, D::Error>
where
    D: Deserializer<'de>,
{
    let val = serde_json::Value::deserialize(deserializer)?;
    match val {
        serde_json::Value::Array(arr) if arr.len() >= 2 => {
            let x = arr[0].as_f64();
            let y = arr[1].as_f64();
            let z = arr.get(2).and_then(|v| v.as_f64()).unwrap_or(0.0);
            match (x, y) {
                (Some(x), Some(y)) if x.is_finite() && y.is_finite() && z.is_finite() => {
                    Ok(Some([x, y, z]))
                }
                _ => Ok(None),
            }
        }
        _ => Ok(None),
    }
}

/// Deserializes an optional 2D coordinate/size `[x, y]`.
fn deserialize_opt_point2<'de, D>(deserializer: D) -> Result<Option<[f64; 2]>, D::Error>
where
    D: Deserializer<'de>,
{
    let val = serde_json::Value::deserialize(deserializer)?;
    match val {
        serde_json::Value::Array(arr) if arr.len() >= 2 => {
            let x = arr[0].as_f64();
            let y = arr[1].as_f64();
            match (x, y) {
                (Some(x), Some(y)) if x.is_finite() && y.is_finite() => Ok(Some([x, y])),
                _ => Ok(None),
            }
        }
        _ => Ok(None),
    }
}

/// Deserializes a numeric vector that PowerShell 5.1 may emit as `null`, a single number, or array.
fn deserialize_f64_vec<'de, D>(deserializer: D) -> Result<Vec<f64>, D::Error>
where
    D: Deserializer<'de>,
{
    let val = serde_json::Value::deserialize(deserializer)?;
    match val {
        serde_json::Value::Null => Ok(Vec::new()),
        serde_json::Value::Number(n) => Ok(n
            .as_f64()
            .filter(|v| v.is_finite())
            .into_iter()
            .collect()),
        serde_json::Value::Array(arr) => Ok(arr
            .into_iter()
            .filter_map(|v| v.as_f64().filter(|f| f.is_finite()))
            .collect()),
        _ => Ok(Vec::new()),
    }
}

/// Deserializes an optional `[r, g, b]` TrueColor triplet.
fn deserialize_opt_rgb<'de, D>(deserializer: D) -> Result<Option<[u8; 3]>, D::Error>
where
    D: Deserializer<'de>,
{
    let val = serde_json::Value::deserialize(deserializer)?;
    match val {
        serde_json::Value::Array(arr) if arr.len() >= 3 => {
            let r = arr[0].as_u64().and_then(|v| u8::try_from(v).ok());
            let g = arr[1].as_u64().and_then(|v| u8::try_from(v).ok());
            let b = arr[2].as_u64().and_then(|v| u8::try_from(v).ok());
            match (r, g, b) {
                (Some(r), Some(g), Some(b)) => Ok(Some([r, g, b])),
                _ => Ok(None),
            }
        }
        _ => Ok(None),
    }
}

/// Raw AutoCAD active viewport & UCS parameters queried from system variables.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AutoCadRawViewport {
    #[serde(default, deserialize_with = "deserialize_opt_point3")]
    pub view_ctr: Option<[f64; 3]>,
    pub view_size: f64,
    #[serde(default, deserialize_with = "deserialize_opt_point2")]
    pub screen_size: Option<[f64; 2]>,
    #[serde(default, deserialize_with = "deserialize_opt_point3")]
    pub view_dir: Option<[f64; 3]>,
    pub view_twist: f64,
    #[serde(default, deserialize_with = "deserialize_opt_point3")]
    pub ucs_org: Option<[f64; 3]>,
    #[serde(default, deserialize_with = "deserialize_opt_point3")]
    pub ucs_x_dir: Option<[f64; 3]>,
    #[serde(default, deserialize_with = "deserialize_opt_point3")]
    pub ucs_y_dir: Option<[f64; 3]>,
    pub ucs_name: String,
    pub tile_mode: i32,
    pub cvport: i32,
}

/// Optional viewport/window rect hint serialized from AutoCAD COM (`WindowLeft/Top/Width/Height`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoCadWindowRect {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

impl AutoCadWindowRect {
    pub fn is_valid(&self) -> bool {
        self.width >= 40 && self.height >= 40
    }

    pub fn to_screen_rect(&self) -> ScreenRect {
        ScreenRect {
            x: self.left,
            y: self.top,
            w: self.width,
            h: self.height,
        }
    }
}

/// Raw AutoCAD drawing entity record serialized by the read-only COM STA script.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AutoCadRawEntity {
    pub object_name: String,
    pub entity_name: String,
    pub layer: String,
    pub handle: String,
    pub color: i32,
    #[serde(default, deserialize_with = "deserialize_opt_rgb")]
    pub color_rgb: Option<[u8; 3]>,
    pub linetype: String,
    #[serde(default, deserialize_with = "deserialize_opt_point3")]
    pub start_point: Option<[f64; 3]>,
    #[serde(default, deserialize_with = "deserialize_opt_point3")]
    pub end_point: Option<[f64; 3]>,
    #[serde(default, deserialize_with = "deserialize_opt_point3")]
    pub center: Option<[f64; 3]>,
    pub radius: Option<f64>,
    pub start_angle: Option<f64>,
    pub end_angle: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_point3")]
    pub major_axis: Option<[f64; 3]>,
    pub radius_ratio: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_point3")]
    pub normal: Option<[f64; 3]>,
    pub elevation: f64,
    pub closed: bool,
    pub is_3d: bool,
    #[serde(default, deserialize_with = "deserialize_f64_vec")]
    pub coordinates: Vec<f64>,
    #[serde(default, deserialize_with = "deserialize_f64_vec")]
    pub bulges: Vec<f64>,
    #[serde(default, deserialize_with = "deserialize_f64_vec")]
    pub control_points: Vec<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_point3")]
    pub insertion_point: Option<[f64; 3]>,
    pub text_string: String,
    pub text_height: Option<f64>,
    pub rotation: Option<f64>,
    pub block_name: String,
    pub pattern_name: String,
    pub length: Option<f64>,
    pub area: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_point3")]
    pub bbox_min: Option<[f64; 3]>,
    #[serde(default, deserialize_with = "deserialize_opt_point3")]
    pub bbox_max: Option<[f64; 3]>,
}

impl AutoCadRawEntity {
    pub fn canonical_object_name(&self) -> &str {
        if !self.object_name.trim().is_empty() {
            self.object_name.trim()
        } else {
            self.entity_name.trim()
        }
    }
}

/// Complete raw AutoCAD active-document snapshot returned by the COM STA script.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AutoCadRawSnapshot {
    pub doc_full_name: String,
    pub doc_name: String,
    pub doc_path: String,
    pub layout_name: String,
    pub space_kind: String,
    pub active_layer: String,
    pub ins_units: i32,
    pub doc_hwnd: isize,
    pub app_hwnd: isize,
    pub total_space_entities: usize,
    pub app_window_rect: Option<AutoCadWindowRect>,
    pub viewport_rect: Option<AutoCadWindowRect>,
    pub viewport: Option<AutoCadRawViewport>,
    #[serde(default, deserialize_with = "deserialize_vec_or_single")]
    pub entities: Vec<AutoCadRawEntity>,
}

// ============================================================================
// 3D Vector Math, UCS/OCS Transforms & Viewport Projection
// ============================================================================

#[inline]
fn vec3_add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

#[inline]
fn vec3_sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[inline]
fn vec3_scale(a: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

#[inline]
fn vec3_dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline]
fn vec3_cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[inline]
fn vec3_len(a: [f64; 3]) -> f64 {
    vec3_dot(a, a).sqrt()
}

fn vec3_normalize(a: [f64; 3]) -> Option<[f64; 3]> {
    let len = vec3_len(a);
    if !len.is_finite() || len <= 1e-12 {
        None
    } else {
        Some([a[0] / len, a[1] / len, a[2] / len])
    }
}

/// AutoCAD's official Arbitrary Axis Algorithm: derives orthonormal OCS basis `(ax, ay, az)`
/// from a 3D extrusion normal vector.
fn arbitrary_axis_basis(normal: [f64; 3]) -> ([f64; 3], [f64; 3], [f64; 3]) {
    let az = vec3_normalize(normal).unwrap_or([0.0, 0.0, 1.0]);
    const THRESHOLD: f64 = 1.0 / 64.0;
    let ref_axis = if az[0].abs() < THRESHOLD && az[1].abs() < THRESHOLD {
        [0.0, 1.0, 0.0]
    } else {
        [0.0, 0.0, 1.0]
    };
    let ax = vec3_normalize(vec3_cross(ref_axis, az)).unwrap_or([1.0, 0.0, 0.0]);
    let ay = vec3_normalize(vec3_cross(az, ax)).unwrap_or([0.0, 1.0, 0.0]);
    (ax, ay, az)
}

/// Converts a 2D OCS point `(x, y)` at scalar `elevation` into WCS using `normal`.
#[inline]
fn ocs_to_wcs(x: f64, y: f64, elevation: f64, normal: [f64; 3]) -> [f64; 3] {
    if (normal[0].abs() < 1e-9) && (normal[1].abs() < 1e-9) && (normal[2] - 1.0).abs() < 1e-9 {
        return [x, y, elevation];
    }
    let (ax, ay, az) = arbitrary_axis_basis(normal);
    vec3_add(
        vec3_add(vec3_scale(ax, x), vec3_scale(ay, y)),
        vec3_scale(az, elevation),
    )
}

/// Orthonormal coordinate transform between AutoCAD's current UCS, WCS, DCS (camera space),
/// and physical virtual-screen pixels (with single-pass Per-Monitor DPI scaling).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AutoCadViewportTransform {
    /// Physical virtual-screen rectangle of the active AutoCAD graphics viewport.
    pub screen_rect: ScreenRect,
    /// Per-Monitor effective DPI scale factor (`>= 0.5`).
    pub dpi_scale: f64,
    /// Viewport height in drawing units (`VIEWSIZE`).
    pub view_size: f64,
    /// Raw `SCREENSIZE` `[w, h]` reported by AutoCAD COM (or physical fallback).
    pub screen_size: [f64; 2],
    /// View center in WCS (converted from UCS `VIEWCTR`).
    pub view_ctr_wcs: [f64; 3],
    /// Raw `VIEWCTR` in current UCS.
    pub view_ctr_ucs: [f64; 3],
    /// Raw `VIEWDIR` in current UCS.
    pub view_dir_ucs: [f64; 3],
    /// `VIEWTWIST` angle in radians.
    pub view_twist_rad: f64,
    /// UCS origin in WCS (`UCSORG`).
    pub ucs_org: [f64; 3],
    /// UCS orthonormal X-axis in WCS (`UCSXDIR`).
    pub ucs_x: [f64; 3],
    /// UCS orthonormal Y-axis in WCS (`UCSYDIR`).
    pub ucs_y: [f64; 3],
    /// UCS orthonormal Z-axis in WCS (`UCSXDIR × UCSYDIR`).
    pub ucs_z: [f64; 3],
    /// DCS +X (screen right) unit vector in WCS.
    pub dcs_x_wcs: [f64; 3],
    /// DCS +Y (screen up) unit vector in WCS.
    pub dcs_y_wcs: [f64; 3],
    /// DCS +Z (towards camera/eye) unit vector in WCS.
    pub dcs_z_wcs: [f64; 3],
    /// Drawing units per single physical screen pixel (`VIEWSIZE / screen_rect.h`).
    pub units_per_phys_px: f64,
}

impl AutoCadViewportTransform {
    /// Builds a validated transform from AutoCAD viewport system variables, a resolved
    /// physical virtual-screen `screen_rect`, and Per-Monitor `dpi_scale`.
    pub fn from_physical_viewport(
        vp: &AutoCadRawViewport,
        screen_rect: ScreenRect,
        dpi_scale: f64,
    ) -> Option<Self> {
        if !vp.view_size.is_finite() || vp.view_size <= 1e-9 {
            return None;
        }
        if screen_rect.w < 20 || screen_rect.h < 20 {
            return None;
        }
        let scale = sanitize_dpi_scale(dpi_scale);
        let ucs_org = vp.ucs_org.unwrap_or([0.0, 0.0, 0.0]);
        let ucs_x = vp
            .ucs_x_dir
            .and_then(vec3_normalize)
            .unwrap_or([1.0, 0.0, 0.0]);
        let raw_y = vp
            .ucs_y_dir
            .and_then(vec3_normalize)
            .unwrap_or([0.0, 1.0, 0.0]);
        let ucs_z = vec3_normalize(vec3_cross(ucs_x, raw_y)).unwrap_or([0.0, 0.0, 1.0]);
        let ucs_y = vec3_normalize(vec3_cross(ucs_z, ucs_x)).unwrap_or([0.0, 1.0, 0.0]);

        let view_ctr_ucs = vp.view_ctr.unwrap_or([0.0, 0.0, 0.0]);
        let view_dir_ucs = vp
            .view_dir
            .and_then(vec3_normalize)
            .unwrap_or([0.0, 0.0, 1.0]);
        let view_twist_rad = if vp.view_twist.is_finite() {
            vp.view_twist
        } else {
            0.0
        };

        let ucs_vec_to_wcs = |v: [f64; 3]| -> [f64; 3] {
            vec3_add(
                vec3_add(vec3_scale(ucs_x, v[0]), vec3_scale(ucs_y, v[1])),
                vec3_scale(ucs_z, v[2]),
            )
        };
        let view_ctr_wcs = vec3_add(ucs_org, ucs_vec_to_wcs(view_ctr_ucs));

        // Build untwisted DCS basis in UCS space first so rotated UCS plan views align with UCS X/Y.
        let (x0_u, y0_u) = if view_dir_ucs[0].abs() < 1e-6 && view_dir_ucs[1].abs() < 1e-6 {
            if view_dir_ucs[2] >= 0.0 {
                ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0])
            } else {
                ([-1.0, 0.0, 0.0], [0.0, 1.0, 0.0])
            }
        } else {
            let x0 = vec3_normalize(vec3_cross([0.0, 0.0, 1.0], view_dir_ucs))
                .unwrap_or([1.0, 0.0, 0.0]);
            let y0 = vec3_normalize(vec3_cross(view_dir_ucs, x0)).unwrap_or([0.0, 1.0, 0.0]);
            (x0, y0)
        };

        // Apply VIEWTWIST: positive twist rotates the displayed view CCW around view_dir.
        let (sin_t, cos_t) = view_twist_rad.sin_cos();
        let vx_u = vec3_sub(vec3_scale(x0_u, cos_t), vec3_scale(y0_u, sin_t));
        let vy_u = vec3_add(vec3_scale(x0_u, sin_t), vec3_scale(y0_u, cos_t));

        let dcs_x_wcs = vec3_normalize(ucs_vec_to_wcs(vx_u)).unwrap_or([1.0, 0.0, 0.0]);
        let dcs_y_wcs = vec3_normalize(ucs_vec_to_wcs(vy_u)).unwrap_or([0.0, 1.0, 0.0]);
        let dcs_z_wcs = vec3_normalize(ucs_vec_to_wcs(view_dir_ucs)).unwrap_or([0.0, 0.0, 1.0]);

        let screen_size = vp
            .screen_size
            .filter(|s| s[0] >= 1.0 && s[1] >= 1.0)
            .unwrap_or([screen_rect.w as f64, screen_rect.h as f64]);
        let units_per_phys_px = vp.view_size / (screen_rect.h as f64);

        Some(Self {
            screen_rect,
            dpi_scale: scale,
            view_size: vp.view_size,
            screen_size,
            view_ctr_wcs,
            view_ctr_ucs,
            view_dir_ucs,
            view_twist_rad,
            ucs_org,
            ucs_x,
            ucs_y,
            ucs_z,
            dcs_x_wcs,
            dcs_y_wcs,
            dcs_z_wcs,
            units_per_phys_px,
        })
    }

    /// Builds a validated transform from **logical DIP** viewport bounds (anchored at
    /// `monitor_origin_px` with Per-Monitor `dpi_scale`), applying **single-pass** DPI
    /// conversion from logical DIPs to physical virtual-screen pixels.
    pub fn from_logical_viewport(
        vp: &AutoCadRawViewport,
        logical_origin_dip: (i32, i32),
        monitor_origin_px: (i32, i32),
        dpi_scale: f64,
    ) -> Option<Self> {
        let scale = sanitize_dpi_scale(dpi_scale);
        let ss = vp.screen_size.filter(|s| s[0] >= 20.0 && s[1] >= 20.0)?;
        let phys_rect = ScreenRect {
            x: monitor_origin_px
                .0
                .saturating_add(dip_to_px(logical_origin_dip.0, scale)),
            y: monitor_origin_px
                .1
                .saturating_add(dip_to_px(logical_origin_dip.1, scale)),
            w: (ss[0] * scale).round().max(20.0) as i32,
            h: (ss[1] * scale).round().max(20.0) as i32,
        };
        Self::from_physical_viewport(vp, phys_rect, scale)
    }

    /// Returns `true` when the active UCS differs from World Coordinate System (WCS).
    pub fn is_custom_ucs(&self) -> bool {
        vec3_len(self.ucs_org) > 1e-6
            || (self.ucs_x[0] - 1.0).abs() > 1e-6
            || self.ucs_x[1].abs() > 1e-6
            || self.ucs_x[2].abs() > 1e-6
            || self.ucs_y[0].abs() > 1e-6
            || (self.ucs_y[1] - 1.0).abs() > 1e-6
            || self.ucs_y[2].abs() > 1e-6
    }

    /// Converts a WCS point `(wx, wy, wz)` into current UCS coordinates `(ux, uy, uz)`.
    #[inline]
    pub fn world_to_ucs(&self, wcs: [f64; 3]) -> [f64; 3] {
        let d = vec3_sub(wcs, self.ucs_org);
        [
            vec3_dot(d, self.ucs_x),
            vec3_dot(d, self.ucs_y),
            vec3_dot(d, self.ucs_z),
        ]
    }

    /// Converts a UCS point `(ux, uy, uz)` into WCS coordinates `(wx, wy, wz)`.
    #[inline]
    pub fn ucs_to_world(&self, ucs: [f64; 3]) -> [f64; 3] {
        vec3_add(
            self.ucs_org,
            vec3_add(
                vec3_add(vec3_scale(self.ucs_x, ucs[0]), vec3_scale(self.ucs_y, ucs[1])),
                vec3_scale(self.ucs_z, ucs[2]),
            ),
        )
    }

    /// Projects a model-space WCS point `(wx, wy, wz)` into physical virtual-screen pixels `(sx, sy)`.
    #[inline]
    pub fn world_to_screen(&self, wcs: [f64; 3]) -> (f64, f64) {
        let scx = self.screen_rect.x as f64 + self.screen_rect.w as f64 * 0.5;
        let scy = self.screen_rect.y as f64 + self.screen_rect.h as f64 * 0.5;
        let rel = vec3_sub(wcs, self.view_ctr_wcs);
        let dcs_x = vec3_dot(rel, self.dcs_x_wcs);
        let dcs_y = vec3_dot(rel, self.dcs_y_wcs);
        let sx = scx + dcs_x / self.units_per_phys_px;
        let sy = scy - dcs_y / self.units_per_phys_px;
        (sx, sy)
    }

    /// Inverse-maps a physical screen point `(sx, sy)` to the model-space WCS coordinate
    /// `(wx, wy, wz)` lying on the active view plane passing through `VIEWCTR`.
    #[inline]
    pub fn screen_to_world(&self, sx: f64, sy: f64) -> [f64; 3] {
        let scx = self.screen_rect.x as f64 + self.screen_rect.w as f64 * 0.5;
        let scy = self.screen_rect.y as f64 + self.screen_rect.h as f64 * 0.5;
        let dcs_x = (sx - scx) * self.units_per_phys_px;
        let dcs_y = (scy - sy) * self.units_per_phys_px;
        vec3_add(
            self.view_ctr_wcs,
            vec3_add(
                vec3_scale(self.dcs_x_wcs, dcs_x),
                vec3_scale(self.dcs_y_wcs, dcs_y),
            ),
        )
    }

    /// Inverse-maps a physical screen point `(sx, sy)` onto the current UCS XY construction plane
    /// (`z_ucs == 0`) along the orthographic viewing ray `VIEWDIR`. Returns `None` if viewing
    /// edge-on to the UCS XY plane (`|VIEWDIR · UCS_Z| <= 1e-4`).
    pub fn screen_to_ucs_xy_plane_world(&self, sx: f64, sy: f64) -> Option<[f64; 3]> {
        let p_plane = self.screen_to_world(sx, sy);
        let denom = vec3_dot(self.dcs_z_wcs, self.ucs_z);
        if denom.abs() <= 1e-4 {
            return None;
        }
        let t = -vec3_dot(vec3_sub(p_plane, self.ucs_org), self.ucs_z) / denom;
        Some(vec3_add(p_plane, vec3_scale(self.dcs_z_wcs, t)))
    }

    /// Inverse-maps a physical screen point `(sx, sy)` to current UCS coordinates `(ux, uy, uz)`.
    #[inline]
    pub fn screen_to_ucs(&self, sx: f64, sy: f64) -> [f64; 3] {
        self.world_to_ucs(self.screen_to_world(sx, sy))
    }

    /// Inverse-maps a physical screen `ScreenRect` selection box into world-space `(min, max)`
    /// corner coordinates across its 4 corners.
    pub fn screen_rect_to_world_bounds(&self, rect: ScreenRect) -> ([f64; 3], [f64; 3]) {
        let corners = [
            self.screen_to_world(rect.x as f64, rect.y as f64),
            self.screen_to_world((rect.x + rect.w) as f64, rect.y as f64),
            self.screen_to_world((rect.x + rect.w) as f64, (rect.y + rect.h) as f64),
            self.screen_to_world(rect.x as f64, (rect.y + rect.h) as f64),
        ];
        let mut min_p = [f64::INFINITY; 3];
        let mut max_p = [f64::NEG_INFINITY; 3];
        for c in corners {
            for k in 0..3 {
                min_p[k] = min_p[k].min(c[k]);
                max_p[k] = max_p[k].max(c[k]);
            }
        }
        (min_p, max_p)
    }

    /// Projects a 3D world-space axis-aligned bounding box `[min..max]` (all 8 corners) into a
    /// physical screen `ScreenRect`.
    pub fn project_world_bbox_to_screen(
        &self,
        bbox_min: [f64; 3],
        bbox_max: [f64; 3],
    ) -> Option<ScreenRect> {
        let xs = [bbox_min[0], bbox_max[0]];
        let ys = [bbox_min[1], bbox_max[1]];
        let zs = [bbox_min[2], bbox_max[2]];
        let mut min_sx = f64::INFINITY;
        let mut min_sy = f64::INFINITY;
        let mut max_sx = f64::NEG_INFINITY;
        let mut max_sy = f64::NEG_INFINITY;
        for &x in &xs {
            for &y in &ys {
                for &z in &zs {
                    let (sx, sy) = self.world_to_screen([x, y, z]);
                    if !sx.is_finite() || !sy.is_finite() {
                        return None;
                    }
                    min_sx = min_sx.min(sx);
                    min_sy = min_sy.min(sy);
                    max_sx = max_sx.max(sx);
                    max_sy = max_sy.max(sy);
                }
            }
        }
        if !min_sx.is_finite() || !min_sy.is_finite() {
            return None;
        }
        Some(rect_from_f64_extents(min_sx, min_sy, max_sx, max_sy))
    }

    /// Physical pixel hit tolerance scaled once from `ENTITY_HIT_TOLERANCE_DIP`.
    #[inline]
    pub fn hit_tolerance_px(&self) -> f64 {
        dip_to_px(ENTITY_HIT_TOLERANCE_DIP, self.dpi_scale).max(6) as f64
    }
}

fn rect_from_f64_extents(min_x: f64, min_y: f64, max_x: f64, max_y: f64) -> ScreenRect {
    let x1 = min_x.floor() as i32;
    let y1 = min_y.floor() as i32;
    let x2 = max_x.ceil() as i32;
    let y2 = max_y.ceil() as i32;
    let w = (x2 - x1).max(MIN_ENTITY_RECT_PX);
    let h = (y2 - y1).max(MIN_ENTITY_RECT_PX);
    ScreenRect { x: x1, y: y1, w, h }
}

fn rect_from_screen_points(points: &[(f32, f32)]) -> Option<ScreenRect> {
    if points.is_empty() {
        return None;
    }
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for &(px, py) in points {
        let fx = f64::from(px);
        let fy = f64::from(py);
        if !fx.is_finite() || !fy.is_finite() {
            continue;
        }
        min_x = min_x.min(fx);
        min_y = min_y.min(fy);
        max_x = max_x.max(fx);
        max_y = max_y.max(fy);
    }
    if !min_x.is_finite() || !min_y.is_finite() {
        return None;
    }
    Some(rect_from_f64_extents(min_x, min_y, max_x, max_y))
}

// ============================================================================
// Entity Polyline Sampling (Line, Arc, Circle, LWPolyline + Bulge, Ellipse, Spline)
// ============================================================================

/// Samples an AutoCAD entity into world-space 3D polyline points and a `closed` flag.
/// Returns `None` for non-curve entities (e.g. Text, BlockReference, Hatch, Dimension).
pub fn sample_entity_world_polyline(entity: &AutoCadRawEntity) -> Option<(Vec<[f64; 3]>, bool)> {
    let kind = entity.canonical_object_name().to_ascii_lowercase();
    let normal = entity.normal.unwrap_or([0.0, 0.0, 1.0]);

    if kind == "acdbline" {
        let s = entity.start_point?;
        let e = entity.end_point?;
        return Some((vec![s, e], false));
    }

    if kind == "acdbcircle" {
        let center = entity.center?;
        let radius = entity.radius.filter(|r| r.is_finite() && *r > 1e-9)?;
        let (ax, ay, _) = arbitrary_axis_basis(normal);
        let segs = 36usize;
        let mut pts = Vec::with_capacity(segs);
        for k in 0..segs {
            let theta = TAU * (k as f64) / (segs as f64);
            let (st, ct) = theta.sin_cos();
            let offset = vec3_add(vec3_scale(ax, radius * ct), vec3_scale(ay, radius * st));
            pts.push(vec3_add(center, offset));
        }
        return Some((pts, true));
    }

    if kind == "acdbarc" {
        let center = entity.center?;
        let radius = entity.radius.filter(|r| r.is_finite() && *r > 1e-9)?;
        let start_ang = entity.start_angle.filter(|a| a.is_finite())?;
        let end_ang = entity.end_angle.filter(|a| a.is_finite())?;
        let mut sweep = end_ang - start_ang;
        while sweep <= 1e-9 {
            sweep += TAU;
        }
        if sweep > TAU {
            sweep %= TAU;
            if sweep <= 1e-9 {
                sweep = TAU;
            }
        }
        let segs = ((sweep / (PI / 18.0)).ceil() as usize).clamp(8, 48);
        let (ax, ay, _) = arbitrary_axis_basis(normal);
        let mut pts = Vec::with_capacity(segs + 1);
        for k in 0..=segs {
            let theta = start_ang + sweep * (k as f64) / (segs as f64);
            let (st, ct) = theta.sin_cos();
            let offset = vec3_add(vec3_scale(ax, radius * ct), vec3_scale(ay, radius * st));
            pts.push(vec3_add(center, offset));
        }
        return Some((pts, false));
    }

    if kind == "acdbpolyline" {
        if entity.coordinates.len() < 4 {
            return None;
        }
        let vert_count = entity.coordinates.len() / 2;
        let elev = if entity.elevation.is_finite() {
            entity.elevation
        } else {
            0.0
        };
        let mut pts_2d: Vec<(f64, f64)> = Vec::with_capacity(vert_count);
        for i in 0..vert_count {
            pts_2d.push((entity.coordinates[i * 2], entity.coordinates[i * 2 + 1]));
        }

        let seg_count = if entity.closed {
            vert_count
        } else {
            vert_count.saturating_sub(1)
        };
        let mut sampled_wcs: Vec<[f64; 3]> = Vec::with_capacity(vert_count * 2);
        for i in 0..seg_count {
            let p0 = pts_2d[i];
            let p1 = pts_2d[(i + 1) % vert_count];
            if i == 0 {
                sampled_wcs.push(ocs_to_wcs(p0.0, p0.1, elev, normal));
            }
            let bulge = entity.bulges.get(i).copied().unwrap_or(0.0);
            if bulge.is_finite() && bulge.abs() > 1e-4 {
                let arc_pts = sample_bulge_arc_2d(p0, p1, bulge);
                for (ax_p, ay_p) in arc_pts {
                    sampled_wcs.push(ocs_to_wcs(ax_p, ay_p, elev, normal));
                }
            }
            // For closed polylines, avoid duplicating the starting vertex at the very end.
            if !(entity.closed && i + 1 == seg_count) {
                sampled_wcs.push(ocs_to_wcs(p1.0, p1.1, elev, normal));
            }
        }
        if sampled_wcs.len() >= 2 {
            return Some((sampled_wcs, entity.closed));
        }
        return None;
    }

    if kind == "acdb2dpolyline" || kind == "acdb3dpolyline" {
        let is_triples =
            entity.is_3d || (entity.coordinates.len() >= 6 && entity.coordinates.len().is_multiple_of(3));
        let mut pts = Vec::new();
        if is_triples {
            let count = entity.coordinates.len() / 3;
            for i in 0..count {
                let x = entity.coordinates[i * 3];
                let y = entity.coordinates[i * 3 + 1];
                let z = entity.coordinates[i * 3 + 2];
                if kind == "acdb2dpolyline" && !entity.is_3d {
                    pts.push(ocs_to_wcs(x, y, z, normal));
                } else {
                    pts.push([x, y, z]);
                }
            }
        } else if entity.coordinates.len() >= 4 {
            let count = entity.coordinates.len() / 2;
            let elev = if entity.elevation.is_finite() {
                entity.elevation
            } else {
                0.0
            };
            for i in 0..count {
                pts.push(ocs_to_wcs(
                    entity.coordinates[i * 2],
                    entity.coordinates[i * 2 + 1],
                    elev,
                    normal,
                ));
            }
        }
        if pts.len() >= 2 {
            return Some((pts, entity.closed));
        }
        return None;
    }

    if kind == "acdbellipse" {
        let center = entity.center?;
        let major = entity.major_axis?;
        let major_len = vec3_len(major);
        let ratio = entity.radius_ratio.filter(|r| r.is_finite() && *r > 1e-6)?;
        if major_len <= 1e-9 {
            return None;
        }
        let minor_dir = vec3_normalize(vec3_cross(normal, major))
            .or_else(|| vec3_normalize(vec3_cross([0.0, 0.0, 1.0], major)))?;
        let minor = vec3_scale(minor_dir, major_len * ratio);
        let start_ang = entity.start_angle.filter(|a| a.is_finite()).unwrap_or(0.0);
        let end_ang = entity.end_angle.filter(|a| a.is_finite()).unwrap_or(TAU);
        let mut sweep = end_ang - start_ang;
        while sweep <= 1e-9 {
            sweep += TAU;
        }
        let is_full = (sweep - TAU).abs() < 1e-3 || sweep >= TAU - 1e-3;
        let segs = if is_full {
            36usize
        } else {
            ((sweep / (PI / 18.0)).ceil() as usize).clamp(8, 48)
        };
        let mut pts = Vec::with_capacity(segs + 1);
        let upper = if is_full { segs } else { segs + 1 };
        for k in 0..upper {
            let t = start_ang + sweep * (k as f64) / (segs as f64);
            let (st, ct) = t.sin_cos();
            pts.push(vec3_add(
                center,
                vec3_add(vec3_scale(major, ct), vec3_scale(minor, st)),
            ));
        }
        return Some((pts, is_full));
    }

    if kind == "acdbspline" {
        let raw_pts = if entity.control_points.len() >= 6 {
            &entity.control_points
        } else {
            &entity.coordinates
        };
        if raw_pts.len() >= 6 && raw_pts.len().is_multiple_of(3) {
            let count = raw_pts.len() / 3;
            let mut pts = Vec::with_capacity(count);
            for i in 0..count {
                pts.push([raw_pts[i * 3], raw_pts[i * 3 + 1], raw_pts[i * 3 + 2]]);
            }
            if pts.len() >= 2 {
                return Some((pts, entity.closed));
            }
        }
        return None;
    }

    None
}

/// Samples intermediate interior points along an AutoCAD 2D polyline bulge arc from `p0` to `p1`
/// (excluding `p0` and `p1`, which are emitted by the caller).
fn sample_bulge_arc_2d(p0: (f64, f64), p1: (f64, f64), bulge: f64) -> Vec<(f64, f64)> {
    let dx = p1.0 - p0.0;
    let dy = p1.1 - p0.1;
    let chord = (dx * dx + dy * dy).sqrt();
    if !chord.is_finite() || chord <= 1e-9 {
        return Vec::new();
    }
    let theta = 4.0 * bulge.atan();
    let half_sin = (theta * 0.5).sin().abs();
    if half_sin <= 1e-9 {
        return Vec::new();
    }
    let radius = chord / (2.0 * half_sin);
    let mid_x = (p0.0 + p1.0) * 0.5;
    let mid_y = (p0.1 + p1.1) * 0.5;
    let signed_dist = (chord * 0.5) * (1.0 - bulge * bulge) / (2.0 * bulge);
    let nx = -dy / chord;
    let ny = dx / chord;
    let cx = mid_x + signed_dist * nx;
    let cy = mid_y + signed_dist * ny;
    let start_ang = (p0.1 - cy).atan2(p0.0 - cx);

    let segs = ((theta.abs() / (PI / 16.0)).ceil() as usize).clamp(4, 24);
    let mut out = Vec::with_capacity(segs.saturating_sub(1));
    for k in 1..segs {
        let ang = start_ang + theta * (k as f64) / (segs as f64);
        let (sa, ca) = ang.sin_cos();
        out.push((cx + radius * ca, cy + radius * sa));
    }
    out
}

/// Projects a raw AutoCAD entity into `CapturedGeometry::Polyline` when it is a curve/wireframe
/// entity (Line, Polyline, 2D/3D Polyline, Arc, Circle, Ellipse, Spline).
pub fn project_entity_to_polyline(
    entity: &AutoCadRawEntity,
    viewport: &AutoCadViewportTransform,
) -> Option<CapturedGeometry> {
    let (world_pts, closed) = sample_entity_world_polyline(entity)?;
    let mut screen_pts = Vec::with_capacity(world_pts.len());
    for wp in world_pts {
        let (sx, sy) = viewport.world_to_screen(wp);
        if sx.is_finite() && sy.is_finite() {
            screen_pts.push((sx as f32, sy as f32));
        }
    }
    if screen_pts.len() < 2 {
        return None;
    }
    Some(CapturedGeometry::Polyline {
        points: screen_pts,
        closed,
    })
}

// ============================================================================
// Projected AutoCAD Drawing Model & Entity Nodes
// ============================================================================

/// Projected AutoCAD entity with screen geometry, wireframe polyline, and CAD metadata.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoCadEntityNode {
    pub object_name: String,
    pub kind_zh: String,
    pub layer: String,
    pub handle: String,
    pub color: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_rgb: Option<[u8; 3]>,
    pub color_desc: String,
    pub linetype: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_point: Option<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_point: Option<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center: Option<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_angle_deg: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_angle_deg: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub insertion_point: Option<[f64; 3]>,
    pub vertex_count: usize,
    pub closed: bool,
    pub text_string: String,
    pub block_name: String,
    pub pattern_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bbox_min: Option<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bbox_max: Option<[f64; 3]>,
    pub screen_rect: ScreenRect,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub screen_polyline: Vec<(f32, f32)>,
    pub display_name: String,
}

impl AutoCadEntityNode {
    /// Returns `CapturedGeometry::Polyline` for sampled wireframe/curve entities, or `Rect`
    /// for bounded entities (Text, BlockReference, Dimension, Hatch).
    pub fn single_geometry(&self) -> CapturedGeometry {
        if self.screen_polyline.len() >= 2 {
            CapturedGeometry::Polyline {
                points: self.screen_polyline.clone(),
                closed: self.closed,
            }
        } else {
            CapturedGeometry::Rect {
                rect: self.screen_rect,
            }
        }
    }

    /// Formats a concise single-line geometric summary for structured capsule output.
    pub fn geometry_summary(&self) -> String {
        let kind_lower = self.object_name.to_ascii_lowercase();
        if kind_lower == "acdbline" {
            if let (Some(s), Some(e)) = (self.start_point, self.end_point) {
                return format!(
                    "start=({:.2},{:.2},{:.2}) end=({:.2},{:.2},{:.2})",
                    s[0], s[1], s[2], e[0], e[1], e[2]
                );
            }
        }
        if kind_lower == "acdbcircle" {
            if let (Some(c), Some(r)) = (self.center, self.radius) {
                return format!(
                    "center=({:.2},{:.2},{:.2}) radius={:.2}",
                    c[0], c[1], c[2], r
                );
            }
        }
        if kind_lower == "acdbarc" {
            if let (Some(c), Some(r)) = (self.center, self.radius) {
                let sa = self.start_angle_deg.unwrap_or(0.0);
                let ea = self.end_angle_deg.unwrap_or(0.0);
                return format!(
                    "center=({:.2},{:.2},{:.2}) radius={:.2} angles=({:.1}°..{:.1}°)",
                    c[0], c[1], c[2], r, sa, ea
                );
            }
        }
        if kind_lower.contains("polyline") && self.vertex_count >= 2 {
            return format!(
                "vertices={} closed={}",
                self.vertex_count, self.closed
            );
        }
        if !self.text_string.trim().is_empty() {
            return format!(
                "text=\"{}\"",
                escape_inline(&truncate_chars(self.text_string.trim(), 60))
            );
        }
        if !self.block_name.trim().is_empty() {
            if let Some(p) = self.insertion_point {
                return format!(
                    "block=\"{}\" pos=({:.2},{:.2},{:.2})",
                    escape_inline(self.block_name.trim()),
                    p[0],
                    p[1],
                    p[2]
                );
            }
            return format!("block=\"{}\"", escape_inline(self.block_name.trim()));
        }
        if let (Some(mn), Some(mx)) = (self.bbox_min, self.bbox_max) {
            return format!(
                "bbox=({:.2},{:.2})..({:.2},{:.2})",
                mn[0], mn[1], mx[0], mx[1]
            );
        }
        String::new()
    }
}

/// Complete projected AutoCAD drawing snapshot ready for hit testing and capsule generation.
#[derive(Debug, Clone, PartialEq)]
pub struct AutoCadDrawingModel {
    pub doc_full_name: String,
    pub doc_name: String,
    pub doc_path: String,
    pub layout_name: String,
    pub space_kind: String,
    pub active_layer: String,
    pub ins_units: i32,
    pub ucs_name: String,
    pub doc_hwnd: isize,
    pub app_hwnd: isize,
    pub total_space_entities: usize,
    pub viewport: AutoCadViewportTransform,
    pub entities: Vec<AutoCadEntityNode>,
}

impl AutoCadDrawingModel {
    /// Builds a projected `AutoCadDrawingModel` from a parsed `AutoCadRawSnapshot`.
    ///
    /// Pass `viewport_screen_override` when live Win32 viewport child bounds are resolved;
    /// otherwise falls back to `raw.viewport_rect` / `raw.app_window_rect` / `SCREENSIZE`.
    pub fn from_raw_snapshot(
        raw: AutoCadRawSnapshot,
        viewport_screen_override: Option<ScreenRect>,
        dpi_scale: f64,
    ) -> Option<Self> {
        let vp_raw = raw.viewport.as_ref()?;
        let screen_rect = viewport_screen_override
            .filter(|r| r.w >= 20 && r.h >= 20)
            .or_else(|| {
                raw.viewport_rect
                    .filter(AutoCadWindowRect::is_valid)
                    .map(|w| w.to_screen_rect())
            })
            .or_else(|| {
                raw.app_window_rect
                    .filter(AutoCadWindowRect::is_valid)
                    .map(|w| w.to_screen_rect())
            })
            .or_else(|| {
                let ss = vp_raw.screen_size.filter(|s| s[0] >= 20.0 && s[1] >= 20.0)?;
                let scale = sanitize_dpi_scale(dpi_scale);
                Some(ScreenRect {
                    x: 0,
                    y: 0,
                    w: (ss[0] * scale).round() as i32,
                    h: (ss[1] * scale).round() as i32,
                })
            })?;

        let viewport =
            AutoCadViewportTransform::from_physical_viewport(vp_raw, screen_rect, dpi_scale)?;

        let mut entities = Vec::with_capacity(raw.entities.len());
        for ent in raw.entities {
            let obj_name = ent.canonical_object_name().to_string();
            if obj_name.is_empty() && ent.handle.trim().is_empty() {
                continue;
            }
            let (screen_polyline, closed, vertex_count) =
                match sample_entity_world_polyline(&ent) {
                    Some((world_pts, is_closed)) => {
                        let vcount = world_pts.len();
                        let mut spts = Vec::with_capacity(vcount);
                        for wp in world_pts {
                            let (sx, sy) = viewport.world_to_screen(wp);
                            if sx.is_finite() && sy.is_finite() {
                                spts.push((sx as f32, sy as f32));
                            }
                        }
                        if spts.len() >= 2 {
                            (spts, is_closed, vcount)
                        } else {
                            (Vec::new(), ent.closed, 0)
                        }
                    }
                    None => (Vec::new(), ent.closed, 0),
                };

            let screen_rect_ent = rect_from_screen_points(&screen_polyline)
                .or_else(|| {
                    ent.bbox_min
                        .zip(ent.bbox_max)
                        .and_then(|(mn, mx)| viewport.project_world_bbox_to_screen(mn, mx))
                })
                .or_else(|| {
                    ent.insertion_point.or(ent.center).map(|pt| {
                        let (sx, sy) = viewport.world_to_screen(pt);
                        ScreenRect {
                            x: sx.round() as i32 - 8,
                            y: sy.round() as i32 - 8,
                            w: 16,
                            h: 16,
                        }
                    })
                });
            let Some(ent_rect) = screen_rect_ent else {
                continue;
            };

            let kind_zh = autocad_entity_kind_zh(&obj_name);
            let layer = ent.layer.trim().to_string();
            let display_name = format_autocad_entity_display_name(&layer, &obj_name);
            let color_desc = format_autocad_color(ent.color, ent.color_rgb);

            let derived_length = ent.length.filter(|v| v.is_finite() && *v > 0.0).or_else(|| {
                if let (Some(s), Some(e)) = (ent.start_point, ent.end_point) {
                    if obj_name.eq_ignore_ascii_case("AcDbLine") {
                        return Some(vec3_len(vec3_sub(e, s)));
                    }
                }
                if obj_name.eq_ignore_ascii_case("AcDbCircle") {
                    return ent.radius.filter(|r| r.is_finite() && *r > 0.0).map(|r| TAU * r);
                }
                None
            });

            let derived_area = ent.area.filter(|v| v.is_finite() && *v > 0.0).or_else(|| {
                if obj_name.eq_ignore_ascii_case("AcDbCircle") {
                    return ent
                        .radius
                        .filter(|r| r.is_finite() && *r > 0.0)
                        .map(|r| PI * r * r);
                }
                None
            });

            entities.push(AutoCadEntityNode {
                object_name: obj_name,
                kind_zh,
                layer,
                handle: ent.handle.trim().to_string(),
                color: ent.color,
                color_rgb: ent.color_rgb,
                color_desc,
                linetype: ent.linetype.trim().to_string(),
                start_point: ent.start_point,
                end_point: ent.end_point,
                center: ent.center,
                radius: ent.radius.filter(|r| r.is_finite()),
                start_angle_deg: ent
                    .start_angle
                    .filter(|a| a.is_finite())
                    .map(|a| a.to_degrees()),
                end_angle_deg: ent
                    .end_angle
                    .filter(|a| a.is_finite())
                    .map(|a| a.to_degrees()),
                insertion_point: ent.insertion_point,
                vertex_count,
                closed,
                text_string: ent.text_string.trim().to_string(),
                block_name: ent.block_name.trim().to_string(),
                pattern_name: ent.pattern_name.trim().to_string(),
                length: derived_length,
                area: derived_area,
                bbox_min: ent.bbox_min,
                bbox_max: ent.bbox_max,
                screen_rect: ent_rect,
                screen_polyline,
                display_name,
            });
        }

        let layout_name = if raw.layout_name.trim().is_empty() {
            if vp_raw.tile_mode == 0 {
                "Layout".to_string()
            } else {
                "Model".to_string()
            }
        } else {
            raw.layout_name.trim().to_string()
        };

        let space_kind = if !raw.space_kind.trim().is_empty() {
            raw.space_kind.trim().to_string()
        } else if vp_raw.tile_mode == 0 && vp_raw.cvport == 1 {
            "paper".to_string()
        } else {
            "model".to_string()
        };

        Some(Self {
            doc_full_name: raw.doc_full_name.trim().to_string(),
            doc_name: raw.doc_name.trim().to_string(),
            doc_path: raw.doc_path.trim().to_string(),
            layout_name,
            space_kind,
            active_layer: raw.active_layer.trim().to_string(),
            ins_units: raw.ins_units,
            ucs_name: vp_raw.ucs_name.trim().to_string(),
            doc_hwnd: raw.doc_hwnd,
            app_hwnd: raw.app_hwnd,
            total_space_entities: raw.total_space_entities.max(entities.len()),
            viewport,
            entities,
        })
    }

    /// Hit-tests a physical screen point `(x, y)` against visible entities in the active viewport.
    ///
    /// Priority:
    /// 1. Nearest wireframe/curve edge within `viewport.hit_tolerance_px()` (Per-Monitor DPI scaled).
    /// 2. Bounded non-wireframe entity (Text / Block / Dimension / Hatch) containing `(x, y)`
    ///    (smallest area wins).
    /// 3. Interior of a closed curve (Circle / closed Polyline) containing `(x, y)` (smallest area).
    pub fn hit_test_point(&self, x: i32, y: i32) -> Option<&AutoCadEntityNode> {
        if !rect_contains_point(self.viewport.screen_rect, x, y) {
            return None;
        }
        let tol_px = self.viewport.hit_tolerance_px();
        let px = f64::from(x);
        let py = f64::from(y);

        // Priority 1: Direct wireframe/curve edge distance hit.
        let mut best_wire: Option<(f64, i64, usize, &AutoCadEntityNode)> = None;
        for (idx, ent) in self.entities.iter().enumerate() {
            if ent.screen_polyline.len() < 2 {
                continue;
            }
            let dist = point_to_polyline_distance(px, py, &ent.screen_polyline, ent.closed);
            if dist <= tol_px {
                let area = rect_area(ent.screen_rect);
                let better = match best_wire {
                    None => true,
                    Some((bd, ba, _, _)) => {
                        if (dist - bd).abs() > 0.75 {
                            dist < bd
                        } else {
                            area < ba
                        }
                    }
                };
                if better {
                    best_wire = Some((dist, area, idx, ent));
                }
            }
        }
        if let Some((_, _, _, ent)) = best_wire {
            return Some(ent);
        }

        // Priority 2: Bounded non-wireframe entity (Text, BlockReference, Dimension, Hatch).
        let best_bounded = self
            .entities
            .iter()
            .enumerate()
            .filter(|(_, ent)| {
                ent.screen_polyline.len() < 2
                    && rect_contains_point(pad_rect(ent.screen_rect, 4), x, y)
            })
            .min_by(|(ia, a), (ib, b)| {
                let is_hatch_a = a.object_name.eq_ignore_ascii_case("AcDbHatch");
                let is_hatch_b = b.object_name.eq_ignore_ascii_case("AcDbHatch");
                is_hatch_a
                    .cmp(&is_hatch_b)
                    .then_with(|| rect_area(a.screen_rect).cmp(&rect_area(b.screen_rect)))
                    .then_with(|| ia.cmp(ib))
            })
            .map(|(_, e)| e);
        if best_bounded.is_some() {
            return best_bounded;
        }

        // Priority 3: Interior of closed curve (Circle / closed Polyline / Ellipse).
        self.entities
            .iter()
            .enumerate()
            .filter(|(_, ent)| {
                ent.closed
                    && ent.screen_polyline.len() >= 3
                    && point_in_f32_polygon(px, py, &ent.screen_polyline)
            })
            .min_by(|(ia, a), (ib, b)| {
                rect_area(a.screen_rect)
                    .cmp(&rect_area(b.screen_rect))
                    .then_with(|| ia.cmp(ib))
            })
            .map(|(_, e)| e)
    }

    /// Selects all visible entities intersecting a Box `bbox` (and optional Lasso polygon).
    pub fn select_in_region(
        &self,
        bbox: ScreenRect,
        lasso_polygon: Option<&[(i32, i32)]>,
    ) -> Vec<AutoCadEntityNode> {
        let mut seen_handles: HashSet<String> = HashSet::new();
        let mut matched: Vec<AutoCadEntityNode> = Vec::new();

        for ent in &self.entities {
            if !rects_intersect(ent.screen_rect, self.viewport.screen_rect) {
                continue;
            }
            if !entity_matches_region(ent, bbox, lasso_polygon) {
                continue;
            }
            if !ent.handle.is_empty() && !seen_handles.insert(ent.handle.clone()) {
                continue;
            }
            matched.push(ent.clone());
        }

        // Sort deterministically by visual reading order (top-to-bottom band, left-to-right).
        matched.sort_by(|a, b| {
            let ay = a.screen_rect.y + a.screen_rect.h / 2;
            let by = b.screen_rect.y + b.screen_rect.h / 2;
            let ax = a.screen_rect.x + a.screen_rect.w / 2;
            let bx = b.screen_rect.x + b.screen_rect.w / 2;
            (ay / 32)
                .cmp(&(by / 32))
                .then_with(|| ax.cmp(&bx))
                .then_with(|| a.handle.cmp(&b.handle))
        });

        matched
    }
}

// ============================================================================
// Read-Only AutoCAD COM STA Script (Zero `.Select(`, Zero `exit`, Retry Guard)
// ============================================================================

/// Builds the strictly read-only PowerShell 5.1 STA script that queries `AutoCAD.Application`
/// for active `.dwg` path, viewport/UCS system variables (`VIEWCTR`, `VIEWSIZE`, `SCREENSIZE`,
/// `VIEWDIR`, `VIEWTWIST`, `UCSORG`, `UCSXDIR`, `UCSYDIR`, `UCSNAME`), and visible entities in
/// the active ModelSpace / PaperSpace.
///
/// Guarantees:
/// - **Zero `.Select(`** (no selection-set mutation, no `SendCommand`, no document dirtiness).
/// - **Zero `exit`** (uses `return` so the persistent Broker `CadSta` PowerShell host stays warm).
/// - Built-in `RPC_E_CALL_REJECTED` (`0x80010001`) & `RPC_E_SERVERCALL_RETRYLATER` (`0x8001010A`) retry.
/// - Reuses persistent `$global:ATP_COM_CACHE` across calls.
/// - Zero `$dpiScale` scaling inside PowerShell (all DPI scaling runs once in Rust).
pub fn build_autocad_snapshot_script() -> String {
    r#"
$ErrorActionPreference = 'Stop'

function Invoke-AcadRetry([scriptblock]$Action) {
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

function Invoke-AcadByRef($Target, [string]$Method, [object[]]$ArgsArr, [bool[]]$ByRefMask) {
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

function Safe-AcadNum($Val) {
  if ($null -eq $Val) { return $null }
  try {
    $d = [double]$Val
    if ([double]::IsNaN($d) -or [double]::IsInfinity($d)) { return $null }
    return [Math]::Round($d, 6)
  } catch {
    return $null
  }
}

function Safe-AcadPoint3($Val) {
  if ($null -eq $Val) { return $null }
  try {
    $arr = @($Val)
    if ($arr.Length -lt 2) { return $null }
    $x = Safe-AcadNum $arr[0]
    $y = Safe-AcadNum $arr[1]
    $z = if ($arr.Length -ge 3) { Safe-AcadNum $arr[2] } else { 0.0 }
    if ($null -eq $x -or $null -eq $y) { return $null }
    if ($null -eq $z) { $z = 0.0 }
    return @($x, $y, $z)
  } catch {
    return $null
  }
}

function Safe-AcadPoint2($Val) {
  if ($null -eq $Val) { return $null }
  try {
    $arr = @($Val)
    if ($arr.Length -lt 2) { return $null }
    $x = Safe-AcadNum $arr[0]
    $y = Safe-AcadNum $arr[1]
    if ($null -eq $x -or $null -eq $y) { return $null }
    return @($x, $y)
  } catch {
    return $null
  }
}

function Safe-AcadCoordArray($Val, [int]$MaxVals) {
  $list = New-Object System.Collections.ArrayList
  if ($null -eq $Val) { return @() }
  try {
    $arr = @($Val)
    $lim = [Math]::Min($arr.Length, $MaxVals)
    for ($ci = 0; $ci -lt $lim; $ci++) {
      $n = Safe-AcadNum $arr[$ci]
      if ($null -eq $n) { return @() }
      [void]$list.Add($n)
    }
  } catch {}
  return @($list.ToArray())
}

function Get-AcadVar($Doc, [string]$VarName) {
  try {
    return (Invoke-AcadRetry { $Doc.GetVariable($VarName) })
  } catch {
    return $null
  }
}

$progId = if (-not [string]::IsNullOrWhiteSpace([string]$global:ATP_PROG_ID)) {
  [string]$global:ATP_PROG_ID
} else {
  'AutoCAD.Application'
}
$cacheKey = if (-not [string]::IsNullOrWhiteSpace([string]$global:ATP_CACHE_KEY)) {
  [string]$global:ATP_CACHE_KEY
} else {
  $progId
}
if ($null -eq $global:ATP_COM_CACHE) { $global:ATP_COM_CACHE = @{} }

$app = $null
if ($global:ATP_COM_CACHE.ContainsKey($cacheKey)) {
  $cached = $global:ATP_COM_CACHE[$cacheKey]
  if ($null -ne $cached) {
    try {
      $null = Invoke-AcadRetry { $cached.ActiveDocument }
      $app = $cached
    } catch {
      $global:ATP_COM_CACHE.Remove($cacheKey)
    }
  }
}

if ($null -eq $app) {
  $candidates = @(
    $progId,
    'AutoCAD.Application',
    'AutoCAD.Application.25',
    'AutoCAD.Application.24.3',
    'AutoCAD.Application.24.2',
    'AutoCAD.Application.24.1',
    'AutoCAD.Application.24',
    'AutoCAD.Application.23.1',
    'AutoCAD.Application.23',
    'AutoCAD.Application.22'
  )
  $tried = @{}
  foreach ($cand in $candidates) {
    if ([string]::IsNullOrWhiteSpace($cand) -or $tried.ContainsKey($cand)) { continue }
    $tried[$cand] = $true
    try {
      $app = Invoke-AcadRetry { [Runtime.InteropServices.Marshal]::GetActiveObject($cand) }
      if ($null -ne $app) {
        $global:ATP_COM_CACHE[$cacheKey] = $app
        break
      }
    } catch {}
  }
}
if ($null -eq $app) { return }

$doc = $null
try { $doc = Invoke-AcadRetry { $app.ActiveDocument } } catch { return }
if ($null -eq $doc) { return }

$docFull = ''; try { $docFull = [string]$doc.FullName } catch {}
$docName = ''; try { $docName = [string]$doc.Name } catch {}
$docPath = ''; try { $docPath = [string]$doc.Path } catch {}
$docHwnd = [int64]0; try { $docHwnd = [int64]$doc.HWND } catch {}
$appHwnd = [int64]0; try { $appHwnd = [int64]$app.HWND } catch {}
$activeLayer = ''; try { $activeLayer = [string]$doc.ActiveLayer.Name } catch {}

$appWinRect = $null
try {
  $al = [int]$app.WindowLeft
  $at = [int]$app.WindowTop
  $aw = [int]$app.WindowWidth
  $ah = [int]$app.WindowHeight
  if ($aw -gt 40 -and $ah -gt 40) {
    $appWinRect = [ordered]@{ left = $al; top = $at; width = $aw; height = $ah }
  }
} catch {}

$viewCtr = Safe-AcadPoint3 (Get-AcadVar $doc 'VIEWCTR')
$viewSize = Safe-AcadNum (Get-AcadVar $doc 'VIEWSIZE')
$screenSize = Safe-AcadPoint2 (Get-AcadVar $doc 'SCREENSIZE')
$viewDir = Safe-AcadPoint3 (Get-AcadVar $doc 'VIEWDIR')
$viewTwist = Safe-AcadNum (Get-AcadVar $doc 'VIEWTWIST')
$ucsOrg = Safe-AcadPoint3 (Get-AcadVar $doc 'UCSORG')
$ucsXDir = Safe-AcadPoint3 (Get-AcadVar $doc 'UCSXDIR')
$ucsYDir = Safe-AcadPoint3 (Get-AcadVar $doc 'UCSYDIR')
$ucsName = ''; $rawUcsName = Get-AcadVar $doc 'UCSNAME'; if ($null -ne $rawUcsName) { $ucsName = [string]$rawUcsName }
$tileMode = 1; $rawTm = Get-AcadVar $doc 'TILEMODE'; if ($null -ne $rawTm) { try { $tileMode = [int]$rawTm } catch {} }
$cvport = 2; $rawCv = Get-AcadVar $doc 'CVPORT'; if ($null -ne $rawCv) { try { $cvport = [int]$rawCv } catch {} }
$layoutName = ''; $rawCtab = Get-AcadVar $doc 'CTAB'; if ($null -ne $rawCtab) { $layoutName = [string]$rawCtab }
$insUnits = 0; $rawIns = Get-AcadVar $doc 'INSUNITS'; if ($null -ne $rawIns) { try { $insUnits = [int]$rawIns } catch {} }

$hiddenLayers = @{}
try {
  $layersColl = Invoke-AcadRetry { $doc.Layers }
  $layerCount = [Math]::Min([int]$layersColl.Count, 400)
  for ($li = 0; $li -lt $layerCount; $li++) {
    try {
      $ly = $layersColl.Item($li)
      $lyName = [string]$ly.Name
      $isOff = $false; try { $isOff = (-not [bool]$ly.LayerOn) } catch {}
      $isFrozen = $false; try { $isFrozen = [bool]$ly.Freeze } catch {}
      if ($isOff -or $isFrozen) { $hiddenLayers[$lyName] = $true }
    } catch {}
  }
} catch {}

$spaceKind = 'model'
$space = $null
if ($tileMode -eq 0 -and $cvport -eq 1) {
  $spaceKind = 'paper'
  try { $space = Invoke-AcadRetry { $doc.PaperSpace } } catch {}
} else {
  try { $space = Invoke-AcadRetry { $doc.ModelSpace } } catch {}
}

$entitiesOut = New-Object System.Collections.ArrayList
$totalCount = if ($null -ne $space) { [int]$space.Count } else { 0 }
$maxScan = 1200
$maxEmit = 300
$startIdx = [Math]::Max(0, $totalCount - $maxScan)

$useCoarseCull = ($totalCount -gt 350) -and ($null -ne $viewCtr) -and ($null -ne $viewSize) -and ($viewSize -gt 0.0)
$cullRadius = 0.0
$cullCx = 0.0; $cullCy = 0.0; $cullCz = 0.0
if ($useCoarseCull) {
  $aspect = 1.6
  if ($null -ne $screenSize -and $screenSize[1] -gt 1.0) { $aspect = [double]$screenSize[0] / [double]$screenSize[1] }
  $cullRadius = [double]$viewSize * [Math]::Max(1.0, $aspect) * 2.5
  $ox = if ($null -ne $ucsOrg) { [double]$ucsOrg[0] } else { 0.0 }
  $oy = if ($null -ne $ucsOrg) { [double]$ucsOrg[1] } else { 0.0 }
  $oz = if ($null -ne $ucsOrg) { [double]$ucsOrg[2] } else { 0.0 }
  $ux = if ($null -ne $ucsXDir) { $ucsXDir } else { @(1.0, 0.0, 0.0) }
  $uy = if ($null -ne $ucsYDir) { $ucsYDir } else { @(0.0, 1.0, 0.0) }
  $cullCx = $ox + [double]$viewCtr[0] * [double]$ux[0] + [double]$viewCtr[1] * [double]$uy[0]
  $cullCy = $oy + [double]$viewCtr[0] * [double]$ux[1] + [double]$viewCtr[1] * [double]$uy[1]
  $cullCz = $oz + [double]$viewCtr[0] * [double]$ux[2] + [double]$viewCtr[1] * [double]$uy[2]
}

for ($ei = $totalCount - 1; $ei -ge $startIdx; $ei--) {
  if ($entitiesOut.Count -ge $maxEmit) { break }
  try {
    $ent = $space.Item($ei)
    if ($null -eq $ent) { continue }
    $vis = $true; try { $vis = [bool]$ent.Visible } catch {}
    if (-not $vis) { continue }

    $layer = ''; try { $layer = [string]$ent.Layer } catch {}
    if (-not [string]::IsNullOrEmpty($layer) -and $hiddenLayers.ContainsKey($layer)) { continue }

    $objName = ''; try { $objName = [string]$ent.ObjectName } catch {}
    $entName = ''; try { $entName = [string]$ent.EntityName } catch {}
    if ([string]::IsNullOrWhiteSpace($objName)) { $objName = $entName }
    $handle = ''; try { $handle = [string]$ent.Handle } catch {}
    $color = 256; try { $color = [int]$ent.Color } catch {}
    $linetype = ''; try { $linetype = [string]$ent.Linetype } catch {}

    $colorRgb = $null
    try {
      $tc = $ent.TrueColor
      if ($null -ne $tc -and [int]$tc.ColorMethod -eq 194) {
        $colorRgb = @([int]$tc.Red, [int]$tc.Green, [int]$tc.Blue)
      }
    } catch {}

    $bMin = $null; $bMax = $null
    try {
      $pMin = $null; $pMax = $null
      try {
        $ent.GetBoundingBox([ref]$pMin, [ref]$pMax)
      } catch {
        $bArr = Invoke-AcadByRef $ent 'GetBoundingBox' @($null, $null) @($true, $true)
        $pMin = $bArr[0]; $pMax = $bArr[1]
      }
      $bMin = Safe-AcadPoint3 $pMin
      $bMax = Safe-AcadPoint3 $pMax
    } catch {}

    if ($useCoarseCull -and $null -ne $bMin -and $null -ne $bMax) {
      if ($bMax[0] -lt ($cullCx - $cullRadius) -or $bMin[0] -gt ($cullCx + $cullRadius) -or $bMax[1] -lt ($cullCy - $cullRadius) -or $bMin[1] -gt ($cullCy + $cullRadius)) {
        continue
      }
    }

    $sp = $null; $ep = $null; $ctr = $null; $rad = $null
    $sa = $null; $ea = $null; $maj = $null; $rr = $null
    $norm = $null; $elev = 0.0; $closed = $false; $is3d = $false
    $coords = @(); $bulges = @(); $ctrlPts = @()
    $insPt = $null; $txt = ''; $txtH = $null; $rot = $null
    $blkName = ''; $patName = ''; $lenVal = $null; $areaVal = $null

    $low = $objName.ToLowerInvariant()
    if ($low -eq 'acdbline') {
      try { $sp = Safe-AcadPoint3 $ent.StartPoint } catch {}
      try { $ep = Safe-AcadPoint3 $ent.EndPoint } catch {}
      try { $lenVal = Safe-AcadNum $ent.Length } catch {}
    } elseif ($low -eq 'acdbcircle') {
      try { $ctr = Safe-AcadPoint3 $ent.Center } catch {}
      try { $rad = Safe-AcadNum $ent.Radius } catch {}
      try { $norm = Safe-AcadPoint3 $ent.Normal } catch {}
      try { $lenVal = Safe-AcadNum $ent.Circumference } catch {}
      try { $areaVal = Safe-AcadNum $ent.Area } catch {}
      $closed = $true
    } elseif ($low -eq 'acdbarc') {
      try { $ctr = Safe-AcadPoint3 $ent.Center } catch {}
      try { $rad = Safe-AcadNum $ent.Radius } catch {}
      try { $sa = Safe-AcadNum $ent.StartAngle } catch {}
      try { $ea = Safe-AcadNum $ent.EndAngle } catch {}
      try { $sp = Safe-AcadPoint3 $ent.StartPoint } catch {}
      try { $ep = Safe-AcadPoint3 $ent.EndPoint } catch {}
      try { $norm = Safe-AcadPoint3 $ent.Normal } catch {}
      try { $lenVal = Safe-AcadNum $ent.ArcLength } catch {}
      try { $areaVal = Safe-AcadNum $ent.Area } catch {}
    } elseif ($low -eq 'acdbpolyline') {
      try { $coords = Safe-AcadCoordArray $ent.Coordinates 256 } catch {}
      try { $ev = Safe-AcadNum $ent.Elevation; if ($null -ne $ev) { $elev = $ev } } catch {}
      try { $norm = Safe-AcadPoint3 $ent.Normal } catch {}
      try { $closed = [bool]$ent.Closed } catch {}
      try { $lenVal = Safe-AcadNum $ent.Length } catch {}
      try { $areaVal = Safe-AcadNum $ent.Area } catch {}
      $vc = [int]([Math]::Floor($coords.Length / 2))
      if ($vc -ge 2) {
        $bList = New-Object System.Collections.ArrayList
        $bLim = [Math]::Min($vc, 128)
        for ($vi = 0; $vi -lt $bLim; $vi++) {
          $bv = 0.0
          try { $tmpB = Safe-AcadNum ($ent.GetBulge($vi)); if ($null -ne $tmpB) { $bv = $tmpB } } catch {}
          [void]$bList.Add($bv)
        }
        $bulges = @($bList.ToArray())
      }
    } elseif ($low -eq 'acdb2dpolyline' -or $low -eq 'acdb3dpolyline') {
      $is3d = ($low -eq 'acdb3dpolyline')
      try { $coords = Safe-AcadCoordArray $ent.Coordinates 384 } catch {}
      try { $closed = [bool]$ent.Closed } catch {}
      try { $lenVal = Safe-AcadNum $ent.Length } catch {}
      try { $areaVal = Safe-AcadNum $ent.Area } catch {}
      if (-not $is3d) {
        try { $norm = Safe-AcadPoint3 $ent.Normal } catch {}
        try { $ev = Safe-AcadNum $ent.Elevation; if ($null -ne $ev) { $elev = $ev } } catch {}
      }
    } elseif ($low -eq 'acdbellipse') {
      try { $ctr = Safe-AcadPoint3 $ent.Center } catch {}
      try { $maj = Safe-AcadPoint3 $ent.MajorAxis } catch {}
      try { $rr = Safe-AcadNum $ent.RadiusRatio } catch {}
      try { $sa = Safe-AcadNum $ent.StartAngle } catch {}
      try { $ea = Safe-AcadNum $ent.EndAngle } catch {}
      try { $norm = Safe-AcadPoint3 $ent.Normal } catch {}
      try { $areaVal = Safe-AcadNum $ent.Area } catch {}
    } elseif ($low -eq 'acdbspline') {
      try { $ctrlPts = Safe-AcadCoordArray $ent.FitPoints 240 } catch {}
      if ($ctrlPts.Length -lt 6) {
        try { $ctrlPts = Safe-AcadCoordArray $ent.ControlPoints 240 } catch {}
      }
      try { $closed = [bool]$ent.Closed } catch {}
      try { $areaVal = Safe-AcadNum $ent.Area } catch {}
    } elseif ($low -eq 'acdbtext' -or $low -eq 'acdbmtext') {
      try { $txt = ([string]$ent.TextString).Trim() } catch {}
      if ($txt.Length -gt 240) { $txt = $txt.Substring(0, 240) }
      try { $insPt = Safe-AcadPoint3 $ent.InsertionPoint } catch {}
      try { $txtH = Safe-AcadNum $ent.Height } catch {}
      try { $rot = Safe-AcadNum $ent.Rotation } catch {}
    } elseif ($low -eq 'acdbblockreference' -or $low -eq 'acdbminsertblock') {
      try { $blkName = [string]$ent.EffectiveName } catch {}
      if ([string]::IsNullOrWhiteSpace($blkName)) { try { $blkName = [string]$ent.Name } catch {} }
      try { $insPt = Safe-AcadPoint3 $ent.InsertionPoint } catch {}
      try { $rot = Safe-AcadNum $ent.Rotation } catch {}
    } elseif ($low -eq 'acdbhatch') {
      try { $patName = [string]$ent.PatternName } catch {}
      try { $areaVal = Safe-AcadNum $ent.Area } catch {}
    } elseif ($low.Contains('dimension')) {
      try { $txt = ([string]$ent.TextOverride).Trim() } catch {}
      try { $lenVal = Safe-AcadNum $ent.Measurement } catch {}
    }

    [void]$entitiesOut.Add([ordered]@{
      objectName = $objName
      entityName = $entName
      layer = $layer
      handle = $handle
      color = $color
      colorRgb = $colorRgb
      linetype = $linetype
      startPoint = $sp
      endPoint = $ep
      center = $ctr
      radius = $rad
      startAngle = $sa
      endAngle = $ea
      majorAxis = $maj
      radiusRatio = $rr
      normal = $norm
      elevation = $elev
      closed = $closed
      is3d = $is3d
      coordinates = $coords
      bulges = $bulges
      controlPoints = $ctrlPts
      insertionPoint = $insPt
      textString = $txt
      textHeight = $txtH
      rotation = $rot
      blockName = $blkName
      patternName = $patName
      length = $lenVal
      area = $areaVal
      bboxMin = $bMin
      bboxMax = $bMax
    })
  } catch {}
}

$vpObj = [ordered]@{
  viewCtr = $viewCtr
  viewSize = if ($null -ne $viewSize) { $viewSize } else { 0.0 }
  screenSize = $screenSize
  viewDir = $viewDir
  viewTwist = if ($null -ne $viewTwist) { $viewTwist } else { 0.0 }
  ucsOrg = $ucsOrg
  ucsXDir = $ucsXDir
  ucsYDir = $ucsYDir
  ucsName = $ucsName
  tileMode = $tileMode
  cvport = $cvport
}

$payload = [ordered]@{
  docFullName = $docFull
  docName = $docName
  docPath = $docPath
  layoutName = $layoutName
  spaceKind = $spaceKind
  activeLayer = $activeLayer
  insUnits = $insUnits
  docHwnd = $docHwnd
  appHwnd = $appHwnd
  totalSpaceEntities = $totalCount
  appWindowRect = $appWinRect
  viewport = $vpObj
  entities = @($entitiesOut.ToArray())
}

Write-Output ($payload | ConvertTo-Json -Compress -Depth 6)
"#
    .trim()
    .to_string()
}

/// Constructs a frozen Checkpoint-B `ComScriptReq` targeting `AutoCAD.Application`
/// (routed through `BrokerClient::call_autocad_com` -> `BrokerChannel::CadSta`).
pub fn build_autocad_com_request(
    target_pid: Option<u32>,
    timeout_ms: u64,
    cache_key: Option<String>,
) -> ComScriptReq {
    ComScriptReq {
        prog_id: AUTOCAD_PROG_ID.to_string(),
        target_pid,
        script: build_autocad_snapshot_script(),
        timeout_ms: timeout_ms.max(250),
        cache_key,
    }
}

/// Parses raw JSON returned by the AutoCAD COM STA snapshot script.
pub fn parse_autocad_snapshot_json(
    raw_json: &str,
) -> Result<AutoCadRawSnapshot, serde_json::Error> {
    let trimmed = raw_json.trim_start_matches('\u{feff}').trim();
    serde_json::from_str::<AutoCadRawSnapshot>(trimmed)
}

// ============================================================================
// Live Win32 Viewport Resolution & Broker Fetch
// ============================================================================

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

fn find_autocad_viewport_child_rect(
    parent_hwnd: HWND,
    expected_screen_size: Option<[f64; 2]>,
    dpi_scale: f64,
) -> Option<ScreenRect> {
    if parent_hwnd.0.is_null() {
        return None;
    }
    struct EnumCtx {
        expected: Option<[f64; 2]>,
        dpi_scale: f64,
        best_exact: Option<(f64, ScreenRect)>,
        best_canvas: Option<(i64, ScreenRect)>,
    }

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut EnumCtx);
        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        let Some(rc) = query_hwnd_client_screen_rect(hwnd) else {
            return BOOL(1);
        };
        if rc.w < 100 || rc.h < 100 {
            return BOOL(1);
        }
        // Check exact match against AutoCAD SCREENSIZE (either 1:1 physical or single-pass DPI scaled).
        if let Some([sw, sh]) = ctx.expected {
            let err_phys = (rc.w as f64 - sw).abs() + (rc.h as f64 - sh).abs();
            let err_dpi =
                (rc.w as f64 - sw * ctx.dpi_scale).abs() + (rc.h as f64 - sh * ctx.dpi_scale).abs();
            let best_err = err_phys.min(err_dpi);
            if best_err <= 8.0
                && ctx
                    .best_exact
                    .map(|(prev, _)| best_err < prev)
                    .unwrap_or(true)
            {
                ctx.best_exact = Some((best_err, rc));
            }
        }
        let cls = get_hwnd_class_name(hwnd).to_ascii_lowercase();
        let is_likely_canvas = cls.contains("afx") || cls.contains("acad") || cls.contains("view");
        if is_likely_canvas {
            let area = (rc.w as i64) * (rc.h as i64);
            if ctx.best_canvas.map(|(a, _)| area > a).unwrap_or(true) {
                ctx.best_canvas = Some((area, rc));
            }
        }
        BOOL(1)
    }

    let mut ctx = EnumCtx {
        expected: expected_screen_size,
        dpi_scale: sanitize_dpi_scale(dpi_scale),
        best_exact: None,
        best_canvas: None,
    };
    unsafe {
        let _ = EnumChildWindows(
            Some(parent_hwnd),
            Some(enum_cb),
            LPARAM(&mut ctx as *mut EnumCtx as isize),
        );
    }
    ctx.best_exact
        .map(|(_, r)| r)
        .or_else(|| ctx.best_canvas.map(|(_, r)| r))
}

fn resolve_live_viewport_screen_rect(
    root_hwnd: HWND,
    raw: &AutoCadRawSnapshot,
    dpi_scale: f64,
) -> Option<ScreenRect> {
    let expected_ss = raw.viewport.as_ref().and_then(|v| v.screen_size);
    if raw.doc_hwnd != 0 {
        let doc_h = HWND(raw.doc_hwnd as *mut c_void);
        if let Some(rc) = find_autocad_viewport_child_rect(doc_h, expected_ss, dpi_scale) {
            return Some(rc);
        }
        if let Some(rc) = query_hwnd_client_screen_rect(doc_h) {
            return Some(rc);
        }
    }
    if !root_hwnd.0.is_null() {
        if let Some(rc) = find_autocad_viewport_child_rect(root_hwnd, expected_ss, dpi_scale) {
            return Some(rc);
        }
        if let Some(rc) = query_hwnd_client_screen_rect(root_hwnd) {
            return Some(rc);
        }
        let mut wr = RECT::default();
        if unsafe { GetWindowRect(root_hwnd, &mut wr) }.is_ok() {
            let w = wr.right - wr.left;
            let h = wr.bottom - wr.top;
            if w >= 40 && h >= 40 {
                return Some(ScreenRect {
                    x: wr.left,
                    y: wr.top,
                    w,
                    h,
                });
            }
        }
    }
    raw.viewport_rect
        .filter(AutoCadWindowRect::is_valid)
        .map(|r| r.to_screen_rect())
        .or_else(|| {
            raw.app_window_rect
                .filter(AutoCadWindowRect::is_valid)
                .map(|r| r.to_screen_rect())
        })
}

/// Fetches and projects a live `AutoCadDrawingModel` via the medium-integrity broker
/// `BrokerClient::call_autocad_com` (`BrokerChannel::CadSta`) persistent STA channel.
pub fn fetch_autocad_drawing_model(
    broker: &BrokerClient,
    root_hwnd: HWND,
    target_pid: Option<u32>,
    dpi_scale: f64,
    timeout_ms: u64,
) -> Option<AutoCadDrawingModel> {
    let cache_key = Some(match target_pid {
        Some(p) if p != 0 => format!("autocad:{p}"),
        _ => "autocad:default".to_string(),
    });
    let req = build_autocad_com_request(target_pid, timeout_ms, cache_key);
    let resp = broker.call_autocad_com(req);
    if !resp.ok || resp.text.trim().is_empty() {
        return None;
    }
    let raw = parse_autocad_snapshot_json(&resp.text).ok()?;
    let live_viewport = resolve_live_viewport_screen_rect(root_hwnd, &raw, dpi_scale);
    AutoCadDrawingModel::from_raw_snapshot(raw, live_viewport, dpi_scale)
}

// ============================================================================
// Hover Cache & Non-Blocking Entity Hover Lookup
// ============================================================================

/// Single-entity hover hit returned for real-time AutoCAD wireframe/entity highlight.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoCadHoverHit {
    pub handle: String,
    pub object_name: String,
    pub kind_zh: String,
    pub layer: String,
    pub color_desc: String,
    pub rect: ScreenRect,
    pub geometry: CapturedGeometry,
    pub label: String,
    pub display_name: String,
    pub target_key: String,
    pub world_point: [f64; 3],
}

/// Outcome of a cached AutoCAD hover lookup at `(x, y)`.
#[derive(Debug, Clone, PartialEq)]
pub enum AutoCadHoverLookup {
    Hit(AutoCadHoverHit),
    InsideCanvasEmpty {
        doc_name: String,
        layout_name: String,
        viewport_rect: ScreenRect,
        world_point: [f64; 3],
    },
    OutsideCanvas,
    Loading,
    Unavailable,
}

struct AutoCadHoverCacheEntry {
    hwnd_raw: isize,
    win_rect: (i32, i32, i32, i32),
    dpi_milli: i32,
    model: AutoCadDrawingModel,
    fetched_at: Instant,
}

static AUTOCAD_HOVER_CACHE: OnceLock<Mutex<Option<AutoCadHoverCacheEntry>>> = OnceLock::new();
static AUTOCAD_HOVER_FAIL_AT: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();
static AUTOCAD_HOVER_INFLIGHT: AtomicBool = AtomicBool::new(false);

fn autocad_hover_cache() -> &'static Mutex<Option<AutoCadHoverCacheEntry>> {
    AUTOCAD_HOVER_CACHE.get_or_init(|| Mutex::new(None))
}

fn autocad_hover_fail_at() -> &'static Mutex<Option<Instant>> {
    AUTOCAD_HOVER_FAIL_AT.get_or_init(|| Mutex::new(None))
}

/// Clears the cached AutoCAD hover snapshot (call on pan/zoom/scroll/window move).
pub fn invalidate_autocad_hover_cache() {
    if let Ok(mut guard) = autocad_hover_cache().lock() {
        *guard = None;
    }
}

/// Pure hit-test helper converting an `AutoCadDrawingModel` + screen point `(x, y)` into
/// `AutoCadHoverLookup`.
pub fn hover_hit_test_in_model(
    model: &AutoCadDrawingModel,
    hwnd_raw: isize,
    x: i32,
    y: i32,
) -> AutoCadHoverLookup {
    if !rect_contains_point(model.viewport.screen_rect, x, y) {
        return AutoCadHoverLookup::OutsideCanvas;
    }
    let world_point = model.viewport.screen_to_world(f64::from(x), f64::from(y));
    if let Some(ent) = model.hit_test_point(x, y) {
        let label = if !ent.layer.is_empty() {
            format!("{} · {}", truncate_chars(&ent.layer, 14), ent.kind_zh)
        } else {
            ent.kind_zh.clone()
        };
        let key_id = if !ent.handle.is_empty() {
            ent.handle.as_str()
        } else {
            ent.object_name.as_str()
        };
        return AutoCadHoverLookup::Hit(AutoCadHoverHit {
            handle: ent.handle.clone(),
            object_name: ent.object_name.clone(),
            kind_zh: ent.kind_zh.clone(),
            layer: ent.layer.clone(),
            color_desc: ent.color_desc.clone(),
            rect: ent.screen_rect,
            geometry: ent.single_geometry(),
            label,
            display_name: ent.display_name.clone(),
            target_key: format!("autocad:{hwnd_raw}:{key_id}"),
            world_point,
        });
    }
    AutoCadHoverLookup::InsideCanvasEmpty {
        doc_name: model.doc_name.clone(),
        layout_name: model.layout_name.clone(),
        viewport_rect: model.viewport.screen_rect,
        world_point,
    }
}

fn spawn_autocad_hover_refresh(
    broker: Arc<BrokerClient>,
    hwnd_raw: isize,
    pid: u32,
    win_rect: ScreenRect,
    dpi_scale: f64,
) {
    if let Ok(guard) = autocad_hover_fail_at().lock() {
        if let Some(fail_at) = *guard {
            if fail_at.elapsed() < Duration::from_millis(AUTOCAD_HOVER_FAIL_COOLDOWN_MS) {
                return;
            }
        }
    }
    if AUTOCAD_HOVER_INFLIGHT
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let win_tuple = (win_rect.x, win_rect.y, win_rect.w, win_rect.h);
    let dpi_milli = (sanitize_dpi_scale(dpi_scale) * 1000.0).round() as i32;
    let target_pid = (pid != 0).then_some(pid);

    std::thread::spawn(move || {
        struct InflightReset;
        impl Drop for InflightReset {
            fn drop(&mut self) {
                AUTOCAD_HOVER_INFLIGHT.store(false, Ordering::Release);
            }
        }
        let _reset = InflightReset;

        let root_hwnd = HWND(hwnd_raw as *mut c_void);
        if let Some(model) = fetch_autocad_drawing_model(
            &broker,
            root_hwnd,
            target_pid,
            dpi_scale,
            HOVER_AUTOCAD_COM_TIMEOUT_MS,
        ) {
            if let Ok(mut guard) = autocad_hover_cache().lock() {
                *guard = Some(AutoCadHoverCacheEntry {
                    hwnd_raw,
                    win_rect: win_tuple,
                    dpi_milli,
                    model,
                    fetched_at: Instant::now(),
                });
            }
            if let Ok(mut guard) = autocad_hover_fail_at().lock() {
                *guard = None;
            }
        } else if let Ok(mut guard) = autocad_hover_fail_at().lock() {
            *guard = Some(Instant::now());
        }
    });
}

/// Non-blocking hover lookup for AutoCAD drawing entities.
///
/// Serves fresh/stale snapshots in `< 0.2ms` on the hover thread while refreshing asynchronously
/// via the medium-integrity `BrokerClient::call_autocad_com` (`CadSta`) channel.
pub fn lookup_or_refresh_autocad_hover_at(
    broker: Arc<BrokerClient>,
    root_hwnd: HWND,
    pid: u32,
    win_rect: ScreenRect,
    dpi_scale: f64,
    x: i32,
    y: i32,
) -> AutoCadHoverLookup {
    let hwnd_raw = root_hwnd.0 as isize;
    let win_tuple = (win_rect.x, win_rect.y, win_rect.w, win_rect.h);
    let dpi_milli = (sanitize_dpi_scale(dpi_scale) * 1000.0).round() as i32;

    let cached = if let Ok(guard) = autocad_hover_cache().lock() {
        if let Some(entry) = guard.as_ref() {
            if entry.hwnd_raw == hwnd_raw
                && entry.win_rect == win_tuple
                && entry.dpi_milli == dpi_milli
            {
                let age = entry.fetched_at.elapsed();
                if age <= Duration::from_millis(AUTOCAD_HOVER_FRESH_MS) {
                    Some((hover_hit_test_in_model(&entry.model, hwnd_raw, x, y), false))
                } else if age <= Duration::from_millis(AUTOCAD_HOVER_STALE_SERVE_MS) {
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
                spawn_autocad_hover_refresh(broker, hwnd_raw, pid, win_rect, dpi_scale);
            }
            outcome
        }
        None => {
            let cooling_down = autocad_hover_fail_at()
                .lock()
                .ok()
                .and_then(|g| *g)
                .is_some_and(|t| {
                    t.elapsed() < Duration::from_millis(AUTOCAD_HOVER_FAIL_COOLDOWN_MS)
                });
            if cooling_down {
                return AutoCadHoverLookup::Unavailable;
            }
            spawn_autocad_hover_refresh(broker, hwnd_raw, pid, win_rect, dpi_scale);
            AutoCadHoverLookup::Loading
        }
    }
}

// ============================================================================
// Tap & Box/Lasso Pick Flows + AdapterOutput Construction
// ============================================================================

/// Structured result of an AutoCAD single-entity Tap or Box/Lasso multi-entity pick.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoCadSelectionResult {
    pub display_name: String,
    pub badge: String,
    pub geometry: CapturedGeometry,
    pub bounding_rect: ScreenRect,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor_world: Option<[f64; 3]>,
    pub selected_entities: Vec<AutoCadEntityNode>,
    pub lines: Vec<String>,
    pub paths: Vec<String>,
}

/// Live single-entity pick at physical screen point `(x, y)`.
pub fn pick_autocad_entity_at(
    broker: &BrokerClient,
    root_hwnd: HWND,
    target_pid: Option<u32>,
    dpi_scale: f64,
    x: i32,
    y: i32,
) -> Option<AutoCadSelectionResult> {
    let model = fetch_autocad_drawing_model(
        broker,
        root_hwnd,
        target_pid,
        dpi_scale,
        DEFAULT_AUTOCAD_COM_TIMEOUT_MS,
    )?;
    let entity = model.hit_test_point(x, y)?;
    Some(build_single_entity_selection_result(
        &model,
        entity,
        Some((x, y)),
    ))
}

/// Live Box / Lasso multi-entity pick inside `region_rect` (and optional `lasso_polygon`).
pub fn pick_autocad_entities_in_region(
    broker: &BrokerClient,
    root_hwnd: HWND,
    target_pid: Option<u32>,
    dpi_scale: f64,
    region_rect: ScreenRect,
    lasso_polygon: Option<&[(i32, i32)]>,
) -> Option<AutoCadSelectionResult> {
    let model = fetch_autocad_drawing_model(
        broker,
        root_hwnd,
        target_pid,
        dpi_scale,
        DEFAULT_AUTOCAD_COM_TIMEOUT_MS,
    )?;
    build_region_selection_result(&model, region_rect, lasso_polygon)
}

/// Pure builder converting a single matched `AutoCadEntityNode` into `AutoCadSelectionResult`.
pub fn build_single_entity_selection_result(
    model: &AutoCadDrawingModel,
    entity: &AutoCadEntityNode,
    tap_point: Option<(i32, i32)>,
) -> AutoCadSelectionResult {
    let display_name = entity.display_name.clone();
    let badge = derive_autocad_badge(model);
    let cursor_world = tap_point.map(|(tx, ty)| {
        model
            .viewport
            .screen_to_world(f64::from(tx), f64::from(ty))
    });

    let mut lines = Vec::new();
    let mut paths = Vec::new();
    push_common_drawing_lines(model, cursor_world, None, &mut lines, &mut paths);

    lines.push(format!(
        "autocad_entity: type={} ({}) layer=\"{}\" handle={} color={}",
        entity.object_name,
        entity.kind_zh,
        escape_inline(&entity.layer),
        entity.handle,
        entity.color_desc
    ));
    if !entity.linetype.is_empty() {
        lines.push(format!("autocad_linetype: {}", entity.linetype));
    }
    let summary = entity.geometry_summary();
    if !summary.is_empty() {
        lines.push(format!("autocad_geometry: {summary}"));
    }
    let mut metrics = Vec::new();
    if let Some(len) = entity.length {
        metrics.push(format!("length={len:.3}"));
    }
    if let Some(area) = entity.area {
        metrics.push(format!("area={area:.3}"));
    }
    if !metrics.is_empty() {
        lines.push(format!("autocad_metrics: {}", metrics.join(" ")));
    }
    if let (Some(mn), Some(mx)) = (entity.bbox_min, entity.bbox_max) {
        lines.push(format!(
            "autocad_entity_bounds: min=({:.3},{:.3},{:.3}) max=({:.3},{:.3},{:.3})",
            mn[0], mn[1], mn[2], mx[0], mx[1], mx[2]
        ));
    }

    AutoCadSelectionResult {
        display_name,
        badge,
        geometry: entity.single_geometry(),
        bounding_rect: entity.screen_rect,
        cursor_world,
        selected_entities: vec![entity.clone()],
        lines,
        paths,
    }
}

/// Pure builder converting a Box/Lasso region query on `AutoCadDrawingModel` into
/// `AutoCadSelectionResult`.
pub fn build_region_selection_result(
    model: &AutoCadDrawingModel,
    region_rect: ScreenRect,
    lasso_polygon: Option<&[(i32, i32)]>,
) -> Option<AutoCadSelectionResult> {
    let matched = model.select_in_region(region_rect, lasso_polygon);
    if matched.is_empty() {
        return None;
    }
    if matched.len() == 1 {
        let center_pt = (
            region_rect.x + region_rect.w / 2,
            region_rect.y + region_rect.h / 2,
        );
        return Some(build_single_entity_selection_result(
            model,
            &matched[0],
            Some(center_pt),
        ));
    }

    let count = matched.len();
    let display_name = format_autocad_multi_display_name(&matched);
    let badge = derive_autocad_badge(model);
    let rects: Vec<ScreenRect> = matched.iter().map(|e| e.screen_rect).collect();
    let bounding_rect = union_rects(&rects).unwrap_or(region_rect);
    let world_bounds = model.viewport.screen_rect_to_world_bounds(region_rect);

    let layers: BTreeSet<&str> = matched
        .iter()
        .map(|e| e.layer.as_str())
        .filter(|l| !l.is_empty())
        .collect();
    let layers_vec: Vec<&str> = layers.into_iter().collect();

    let mut lines = Vec::new();
    let mut paths = Vec::new();
    push_common_drawing_lines(model, None, Some(world_bounds), &mut lines, &mut paths);
    lines.push(format!(
        "autocad_selection: {count} entities (layers: {})",
        if layers_vec.is_empty() {
            "0".to_string()
        } else {
            layers_vec.join(", ")
        }
    ));
    lines.push("autocad_entities:".to_string());
    for (idx, ent) in matched.iter().take(30).enumerate() {
        let mut extras = Vec::new();
        let geom = ent.geometry_summary();
        if !geom.is_empty() {
            extras.push(geom);
        }
        if let Some(len) = ent.length {
            extras.push(format!("length={len:.2}"));
        }
        if let Some(area) = ent.area {
            extras.push(format!("area={area:.2}"));
        }
        let extra_str = if extras.is_empty() {
            String::new()
        } else {
            format!(" {}", extras.join(" "))
        };
        lines.push(format!(
            "  {}. [handle={}] {} ({}) layer=\"{}\" color={}{}",
            idx + 1,
            ent.handle,
            ent.object_name,
            ent.kind_zh,
            escape_inline(&ent.layer),
            ent.color_desc,
            extra_str
        ));
    }
    if count > 30 {
        lines.push(format!("  ... ({} more entities)", count - 30));
    }

    Some(AutoCadSelectionResult {
        display_name,
        badge,
        geometry: CapturedGeometry::MultiNode { nodes: rects },
        bounding_rect,
        cursor_world: None,
        selected_entities: matched,
        lines,
        paths,
    })
}

/// Converts a single-entity pick on `AutoCadDrawingModel` into `AdapterOutput` (pure, testable).
pub fn build_single_entity_adapter_output(
    model: &AutoCadDrawingModel,
    entity: &AutoCadEntityNode,
    hwnd: isize,
    pid: u32,
    tap_point: Option<(i32, i32)>,
) -> AdapterOutput {
    let res = build_single_entity_selection_result(model, entity, tap_point);
    let mut menu_path = vec!["AutoCAD".to_string(), model.layout_name.clone()];
    if !entity.layer.is_empty() {
        menu_path.push(entity.layer.clone());
    }
    let auto_id = if !entity.handle.is_empty() {
        format!("acad-handle-{}", entity.handle)
    } else {
        format!("acad-{}", entity.object_name)
    };
    let cua_hint = if hwnd != 0 {
        Some(cua_bridge::build_cua_target_hint(&CuaTargetInput {
            pid,
            hwnd,
            target_rect: res.bounding_rect,
            target_pt: tap_point,
            fallback_win_rect: Some(model.viewport.screen_rect),
            control_type: "AutoCadEntity",
            automation_id: &auto_id,
            name: &res.display_name,
            menu_path,
            ancestors_inner_to_outer: &[],
        }))
    } else {
        None
    };

    AdapterOutput {
        adapter: "autocad".to_string(),
        badge: Some(res.badge),
        display_name: Some(res.display_name),
        geometry: Some(res.geometry),
        cua_hint,
        lines: res.lines,
        paths: res.paths,
    }
}

/// Converts a Box/Lasso region selection on `AutoCadDrawingModel` into `AdapterOutput` (pure, testable).
pub fn build_region_adapter_output(
    model: &AutoCadDrawingModel,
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
            control_type: if res.selected_entities.len() > 1 {
                "AutoCadMultiEntity"
            } else {
                "AutoCadEntity"
            },
            automation_id: "acad-selection",
            name: &res.display_name,
            menu_path: vec!["AutoCAD".to_string(), model.layout_name.clone()],
            ancestors_inner_to_outer: &[],
        }))
    } else {
        None
    };

    Some(AdapterOutput {
        adapter: "autocad".to_string(),
        badge: Some(res.badge),
        display_name: Some(res.display_name),
        geometry: Some(res.geometry),
        cua_hint,
        lines: res.lines,
        paths: res.paths,
    })
}

/// Builds a drawing-level overview `AdapterOutput` when clicking empty canvas or red-doodling
/// without hitting a specific entity.
pub fn build_drawing_overview_adapter_output(
    model: &AutoCadDrawingModel,
    hwnd: isize,
    pid: u32,
    tap_point: Option<(i32, i32)>,
    selection_bbox: Option<ScreenRect>,
) -> AdapterOutput {
    let badge = derive_autocad_badge(model);
    let display_name = if !model.doc_name.is_empty() {
        format!("AutoCAD·{}", truncate_chars(&model.doc_name, 18))
    } else if !model.layout_name.is_empty() {
        format!("AutoCAD·{}", truncate_chars(&model.layout_name, 18))
    } else {
        "AutoCAD".to_string()
    };

    let cursor_world = tap_point.map(|(tx, ty)| {
        model
            .viewport
            .screen_to_world(f64::from(tx), f64::from(ty))
    });
    let world_bounds = selection_bbox.map(|b| model.viewport.screen_rect_to_world_bounds(b));

    let mut lines = Vec::new();
    let mut paths = Vec::new();
    push_common_drawing_lines(model, cursor_world, world_bounds, &mut lines, &mut paths);
    lines.push(format!(
        "autocad_overview: total_entities={} sampled={}",
        model.total_space_entities,
        model.entities.len()
    ));

    let target_rect = selection_bbox.unwrap_or(model.viewport.screen_rect);
    let cua_hint = if hwnd != 0 {
        Some(cua_bridge::build_cua_target_hint(&CuaTargetInput {
            pid,
            hwnd,
            target_rect,
            target_pt: tap_point,
            fallback_win_rect: Some(model.viewport.screen_rect),
            control_type: "AutoCadViewport",
            automation_id: "acad-viewport",
            name: &display_name,
            menu_path: vec!["AutoCAD".to_string(), model.layout_name.clone()],
            ancestors_inner_to_outer: &[],
        }))
    } else {
        None
    };

    AdapterOutput {
        adapter: "autocad".to_string(),
        badge: Some(badge),
        display_name: Some(display_name),
        geometry: Some(CapturedGeometry::Rect { rect: target_rect }),
        cua_hint,
        lines,
        paths,
    }
}

/// Standard deep-app adapter entrypoint (to be wired in `adapters/mod.rs` by `m5-wire`).
pub fn try_autocad_adapter(ctx: &AdapterContext) -> Option<AdapterOutput> {
    if !matches(ctx) {
        return None;
    }
    if ctx.hwnd == 0 {
        return build_autocad_cmdline_fallback(ctx);
    }
    let root_hwnd = HWND(ctx.hwnd as *mut c_void);
    let target_pid = (ctx.proc_meta.pid != 0).then_some(ctx.proc_meta.pid);
    let dpi_scale = if let Some((tx, ty)) = ctx.tap_point {
        dpi_scale_for_point(tx, ty)
    } else if let Some(b) = ctx.selection_bbox {
        dpi_scale_for_point(b.x + b.w / 2, b.y + b.h / 2)
    } else if !root_hwnd.0.is_null() {
        dpi_scale_for_hwnd(root_hwnd)
    } else {
        1.0
    };
    let timeout_ms = if ctx.is_red_doodle {
        RED_DOODLE_AUTOCAD_TIMEOUT_MS
    } else {
        DEFAULT_AUTOCAD_COM_TIMEOUT_MS
    };

    if let Some(model) =
        fetch_autocad_drawing_model(&ctx.broker, root_hwnd, target_pid, dpi_scale, timeout_ms)
    {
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
                if let Some(ent) = model.hit_test_point(tx, ty) {
                    return Some(build_single_entity_adapter_output(
                        &model,
                        ent,
                        ctx.hwnd,
                        ctx.proc_meta.pid,
                        Some((tx, ty)),
                    ));
                }
            }
        }
        return Some(build_drawing_overview_adapter_output(
            &model,
            ctx.hwnd,
            ctx.proc_meta.pid,
            ctx.tap_point,
            ctx.selection_bbox,
        ));
    }

    build_autocad_cmdline_fallback(ctx)
}

/// Canonical `run(&ctx)` alias matching `office::run`, `explorer::run`, `visio_com::run`.
pub fn run(ctx: &AdapterContext) -> Option<AdapterOutput> {
    try_autocad_adapter(ctx)
}

// ============================================================================
// Offline / Cmdline / Title Fallback
// ============================================================================

/// Extracts a `.dwg`/`.dxf`/`.dwt`/`.dws` path from AutoCAD command line or window title.
pub fn find_autocad_path_in_cmdline_or_title(cmdline: &str, window_title: &str) -> Option<String> {
    if let Some(p) = find_autocad_path_in_cmdline(cmdline) {
        return Some(p);
    }
    extract_dwg_from_window_title(window_title)
}

fn find_autocad_path_in_cmdline(cmdline: &str) -> Option<String> {
    let trimmed = cmdline.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut tokens: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    for ch in trimmed.chars() {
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
    for tok in tokens.into_iter().skip(1) {
        let cleaned = tok.trim_matches(|c| c == '"' || c == '\'' || c == ',');
        let lower = cleaned.to_ascii_lowercase();
        if AUTOCAD_FILE_EXTS.iter().any(|ext| lower.ends_with(ext)) {
            return Some(cleaned.to_string());
        }
    }
    None
}

fn extract_dwg_from_window_title(title: &str) -> Option<String> {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Common AutoCAD title: "Autodesk AutoCAD 2024 - [D:\Projects\平面图.dwg]"
    if let (Some(open), Some(close)) = (trimmed.find('['), trimmed.rfind(']')) {
        if close > open + 1 {
            let inside = trimmed[open + 1..close].trim();
            let lower = inside.to_ascii_lowercase();
            if AUTOCAD_FILE_EXTS.iter().any(|ext| lower.ends_with(ext)) {
                return Some(inside.to_string());
            }
        }
    }
    for part in trimmed.split(" - ") {
        let cand = part.trim().trim_matches(|c| c == '[' || c == ']');
        let lower = cand.to_ascii_lowercase();
        if AUTOCAD_FILE_EXTS.iter().any(|ext| lower.ends_with(ext)) {
            return Some(cand.to_string());
        }
    }
    None
}

fn build_autocad_cmdline_fallback(ctx: &AdapterContext) -> Option<AdapterOutput> {
    let mut out = AdapterOutput::new("autocad");
    let dwg_hint = find_autocad_path_in_cmdline_or_title(&ctx.proc_meta.cmdline, &ctx.window_title);
    if let Some(ref p) = dwg_hint {
        out.lines.push(format!("autocad_dwg_path: {p}"));
        if Path::new(p).exists() {
            out.paths.push(p.clone());
        }
        let fname = Path::new(p)
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| p.clone());
        out.badge = Some(fname.clone());
        out.display_name = Some(format!("AutoCAD·{}", truncate_chars(&fname, 18)));
    } else if !ctx.window_title.trim().is_empty() {
        let title = ctx.window_title.trim();
        out.lines.push(format!("autocad_window: {title}"));
        out.badge = Some("AutoCAD".to_string());
        out.display_name = Some(format!("AutoCAD·{}", truncate_chars(title, 18)));
    }
    if let Some(bbox) = ctx.selection_bbox {
        out.geometry = Some(CapturedGeometry::Rect { rect: bbox });
    }
    if ctx.hwnd != 0 {
        let fallback_rect = ctx.selection_bbox.unwrap_or(ScreenRect {
            x: 0,
            y: 0,
            w: 0,
            h: 0,
        });
        out.cua_hint = Some(cua_bridge::build_cua_target_hint(&CuaTargetInput {
            pid: ctx.proc_meta.pid,
            hwnd: ctx.hwnd,
            target_rect: fallback_rect,
            target_pt: ctx.tap_point,
            fallback_win_rect: None,
            control_type: "AutoCadViewport",
            automation_id: "acad-viewport",
            name: out.display_name.as_deref().unwrap_or("AutoCAD"),
            menu_path: vec!["AutoCAD".to_string()],
            ancestors_inner_to_outer: &[],
        }));
    }
    if out.lines.is_empty() {
        None
    } else {
        Some(out)
    }
}

// ============================================================================
// Formatting, Localization & Pure Geometry Helpers
// ============================================================================

/// Maps AutoCAD `ObjectName` (e.g. `AcDbLine`) to a concise Chinese entity name.
pub fn autocad_entity_kind_zh(object_name: &str) -> String {
    let trimmed = object_name.trim();
    let lower = trimmed.to_ascii_lowercase();
    match lower.as_str() {
        "acdbline" => "直线".to_string(),
        "acdbpolyline" | "acdb2dpolyline" => "多段线".to_string(),
        "acdb3dpolyline" => "三维多段线".to_string(),
        "acdbarc" => "圆弧".to_string(),
        "acdbcircle" => "圆".to_string(),
        "acdbellipse" => "椭圆".to_string(),
        "acdbspline" => "样条曲线".to_string(),
        "acdbtext" | "acdbmtext" => "文字".to_string(),
        "acdbblockreference" | "acdbminsertblock" => "块参照".to_string(),
        "acdbhatch" => "填充".to_string(),
        "acdbpoint" => "点".to_string(),
        "acdbregion" => "面域".to_string(),
        "acdb3dsolid" => "三维实体".to_string(),
        "acdbray" => "射线".to_string(),
        "acdbxline" => "构造线".to_string(),
        "acdbleader" | "acdbmleader" => "引线".to_string(),
        "acdbwipeout" => "区域覆盖".to_string(),
        _ if lower.contains("dimension") => "标注".to_string(),
        _ => {
            let stripped = trimmed
                .strip_prefix("AcDb")
                .or_else(|| trimmed.strip_prefix("acdb"))
                .unwrap_or(trimmed)
                .trim();
            if stripped.is_empty() {
                "图元".to_string()
            } else {
                truncate_chars(stripped, 12)
            }
        }
    }
}

/// Formats the canonical concise capsule `display_name` for an AutoCAD entity, e.g.
/// `AutoCAD·墙体层 直线`, `AutoCAD·轴网 圆弧`, `AutoCAD·0层 圆`.
pub fn format_autocad_entity_display_name(layer: &str, object_name: &str) -> String {
    let kind_zh = autocad_entity_kind_zh(object_name);
    let clean_layer = layer.trim();
    if clean_layer.is_empty() {
        format!("AutoCAD·{kind_zh}")
    } else if clean_layer == "0" {
        format!("AutoCAD·0层 {kind_zh}")
    } else {
        format!("AutoCAD·{} {kind_zh}", truncate_chars(clean_layer, 14))
    }
}

/// Formats the canonical `display_name` for a Box/Lasso multi-entity selection.
pub fn format_autocad_multi_display_name(entities: &[AutoCadEntityNode]) -> String {
    let n = entities.len();
    if n == 0 {
        return "AutoCAD".to_string();
    }
    if n == 1 {
        return entities[0].display_name.clone();
    }
    let first_layer = entities[0].layer.trim();
    let same_named_layer = !first_layer.is_empty()
        && first_layer != "0"
        && entities.iter().all(|e| e.layer.trim() == first_layer);
    if same_named_layer {
        format!("AutoCAD·{} {n}项", truncate_chars(first_layer, 12))
    } else {
        format!("AutoCAD·{n}个图元")
    }
}

/// Formats an AutoCAD ACI color index (and optional TrueColor RGB) into human-readable text.
pub fn format_autocad_color(color_aci: i32, rgb: Option<[u8; 3]>) -> String {
    if let Some([r, g, b]) = rgb {
        return format!("RGB({r},{g},{b})");
    }
    match color_aci {
        256 => "ByLayer".to_string(),
        0 => "ByBlock".to_string(),
        1 => "红(ACI 1)".to_string(),
        2 => "黄(ACI 2)".to_string(),
        3 => "绿(ACI 3)".to_string(),
        4 => "青(ACI 4)".to_string(),
        5 => "蓝(ACI 5)".to_string(),
        6 => "洋红(ACI 6)".to_string(),
        7 => "白/黑(ACI 7)".to_string(),
        8 => "深灰(ACI 8)".to_string(),
        9 => "浅灰(ACI 9)".to_string(),
        idx if (1..=255).contains(&idx) => format!("ACI {idx}"),
        _ => "ByLayer".to_string(),
    }
}

fn autocad_units_label(ins_units: i32) -> &'static str {
    match ins_units {
        1 => "in",
        2 => "ft",
        4 => "mm",
        5 => "cm",
        6 => "m",
        7 => "km",
        _ => "unitless",
    }
}

fn derive_autocad_badge(model: &AutoCadDrawingModel) -> String {
    if !model.doc_name.is_empty() {
        return model.doc_name.clone();
    }
    if !model.doc_full_name.is_empty() {
        if let Some(fname) = Path::new(&model.doc_full_name)
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
        {
            if !fname.is_empty() {
                return fname;
            }
        }
    }
    "AutoCAD".to_string()
}

fn push_common_drawing_lines(
    model: &AutoCadDrawingModel,
    cursor_world: Option<[f64; 3]>,
    selection_world_bounds: Option<([f64; 3], [f64; 3])>,
    lines: &mut Vec<String>,
    paths: &mut Vec<String>,
) {
    if !model.doc_full_name.is_empty() {
        lines.push(format!("autocad_dwg_path: {}", model.doc_full_name));
        if Path::new(&model.doc_full_name).exists() {
            paths.push(model.doc_full_name.clone());
        }
    } else if !model.doc_name.is_empty() {
        lines.push(format!("autocad_document: {}", model.doc_name));
    }

    let ucs_label = if !model.ucs_name.is_empty() {
        model.ucs_name.as_str()
    } else if model.viewport.is_custom_ucs() {
        "CustomUCS"
    } else {
        "WCS"
    };
    lines.push(format!(
        "autocad_context: layout=\"{}\" space={} active_layer=\"{}\" units={} ucs={}",
        escape_inline(&model.layout_name),
        model.space_kind,
        escape_inline(&model.active_layer),
        autocad_units_label(model.ins_units),
        ucs_label
    ));
    lines.push(format!(
        "autocad_viewport: viewctr=({:.2},{:.2},{:.2}) viewsize={:.2} screensize={:.0}x{:.0} viewdir=({:.3},{:.3},{:.3})",
        model.viewport.view_ctr_wcs[0],
        model.viewport.view_ctr_wcs[1],
        model.viewport.view_ctr_wcs[2],
        model.viewport.view_size,
        model.viewport.screen_size[0],
        model.viewport.screen_size[1],
        model.viewport.dcs_z_wcs[0],
        model.viewport.dcs_z_wcs[1],
        model.viewport.dcs_z_wcs[2],
    ));

    if let Some(w) = cursor_world {
        lines.push(format!(
            "autocad_cursor_world: ({:.3}, {:.3}, {:.3})",
            w[0], w[1], w[2]
        ));
        if model.viewport.is_custom_ucs() {
            let u = model.viewport.world_to_ucs(w);
            lines.push(format!(
                "autocad_cursor_ucs: ({:.3}, {:.3}, {:.3})",
                u[0], u[1], u[2]
            ));
        }
    }
    if let Some((mn, mx)) = selection_world_bounds {
        lines.push(format!(
            "autocad_selection_world_bounds: min=({:.3},{:.3},{:.3}) max=({:.3},{:.3},{:.3})",
            mn[0], mn[1], mn[2], mx[0], mx[1], mx[2]
        ));
    }
}

fn rect_contains_point(r: ScreenRect, x: i32, y: i32) -> bool {
    x >= r.x && x <= r.x.saturating_add(r.w) && y >= r.y && y <= r.y.saturating_add(r.h)
}

fn pad_rect(r: ScreenRect, pad: i32) -> ScreenRect {
    ScreenRect {
        x: r.x.saturating_sub(pad),
        y: r.y.saturating_sub(pad),
        w: r.w.saturating_add(pad * 2),
        h: r.h.saturating_add(pad * 2),
    }
}

fn rect_area(r: ScreenRect) -> i64 {
    i64::from(r.w.max(0)) * i64::from(r.h.max(0))
}

fn rects_intersect(a: ScreenRect, b: ScreenRect) -> bool {
    let ax2 = a.x.saturating_add(a.w);
    let ay2 = a.y.saturating_add(a.h);
    let bx2 = b.x.saturating_add(b.w);
    let by2 = b.y.saturating_add(b.h);
    a.x <= bx2 && ax2 >= b.x && a.y <= by2 && ay2 >= b.y
}

fn union_rects(rects: &[ScreenRect]) -> Option<ScreenRect> {
    let first = *rects.first()?;
    let mut min_x = first.x;
    let mut min_y = first.y;
    let mut max_x = first.x.saturating_add(first.w);
    let mut max_y = first.y.saturating_add(first.h);
    for r in rects.iter().skip(1) {
        min_x = min_x.min(r.x);
        min_y = min_y.min(r.y);
        max_x = max_x.max(r.x.saturating_add(r.w));
        max_y = max_y.max(r.y.saturating_add(r.h));
    }
    Some(ScreenRect {
        x: min_x,
        y: min_y,
        w: (max_x - min_x).max(1),
        h: (max_y - min_y).max(1),
    })
}

fn point_to_segment_distance(px: f64, py: f64, x1: f64, y1: f64, x2: f64, y2: f64) -> f64 {
    let dx = x2 - x1;
    let dy = y2 - y1;
    let len_sq = dx * dx + dy * dy;
    if len_sq <= 1e-12 {
        return ((px - x1).powi(2) + (py - y1).powi(2)).sqrt();
    }
    let t = (((px - x1) * dx + (py - y1) * dy) / len_sq).clamp(0.0, 1.0);
    let proj_x = x1 + t * dx;
    let proj_y = y1 + t * dy;
    ((px - proj_x).powi(2) + (py - proj_y).powi(2)).sqrt()
}

fn point_to_polyline_distance(px: f64, py: f64, pts: &[(f32, f32)], closed: bool) -> f64 {
    let mut best = f64::INFINITY;
    for pair in pts.windows(2) {
        let d = point_to_segment_distance(
            px,
            py,
            f64::from(pair[0].0),
            f64::from(pair[0].1),
            f64::from(pair[1].0),
            f64::from(pair[1].1),
        );
        if d < best {
            best = d;
        }
    }
    if closed && pts.len() >= 3 {
        let first = pts[0];
        let last = pts[pts.len() - 1];
        let d = point_to_segment_distance(
            px,
            py,
            f64::from(last.0),
            f64::from(last.1),
            f64::from(first.0),
            f64::from(first.1),
        );
        if d < best {
            best = d;
        }
    }
    best
}

fn point_in_f32_polygon(px: f64, py: f64, poly: &[(f32, f32)]) -> bool {
    if poly.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let xi = f64::from(poly[i].0);
        let yi = f64::from(poly[i].1);
        let xj = f64::from(poly[j].0);
        let yj = f64::from(poly[j].1);
        let intersects = ((yi > py) != (yj > py))
            && (px < (xj - xi) * (py - yi) / ((yj - yi) + 1e-12) + xi);
        if intersects {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn point_in_i32_polygon(px: f64, py: f64, poly: &[(i32, i32)]) -> bool {
    if poly.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let xi = f64::from(poly[i].0);
        let yi = f64::from(poly[i].1);
        let xj = f64::from(poly[j].0);
        let yj = f64::from(poly[j].1);
        let intersects = ((yi > py) != (yj > py))
            && (px < (xj - xi) * (py - yi) / ((yj - yi) + 1e-12) + xi);
        if intersects {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn segments_intersect(
    a1: (f64, f64),
    a2: (f64, f64),
    b1: (f64, f64),
    b2: (f64, f64),
) -> bool {
    let orient = |p: (f64, f64), q: (f64, f64), r: (f64, f64)| -> f64 {
        (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0)
    };
    let on_seg = |p: (f64, f64), q: (f64, f64), r: (f64, f64)| -> bool {
        q.0 <= p.0.max(r.0) + 1e-6
            && q.0 >= p.0.min(r.0) - 1e-6
            && q.1 <= p.1.max(r.1) + 1e-6
            && q.1 >= p.1.min(r.1) - 1e-6
    };
    let o1 = orient(a1, a2, b1);
    let o2 = orient(a1, a2, b2);
    let o3 = orient(b1, b2, a1);
    let o4 = orient(b1, b2, a2);
    if ((o1 > 0.0 && o2 < 0.0) || (o1 < 0.0 && o2 > 0.0))
        && ((o3 > 0.0 && o4 < 0.0) || (o3 < 0.0 && o4 > 0.0))
    {
        return true;
    }
    (o1.abs() < 1e-6 && on_seg(a1, b1, a2))
        || (o2.abs() < 1e-6 && on_seg(a1, b2, a2))
        || (o3.abs() < 1e-6 && on_seg(b1, a1, b2))
        || (o4.abs() < 1e-6 && on_seg(b1, a2, b2))
}

fn segment_intersects_rect(p1: (f64, f64), p2: (f64, f64), rect: ScreenRect) -> bool {
    let x1 = f64::from(rect.x);
    let y1 = f64::from(rect.y);
    let x2 = f64::from(rect.x.saturating_add(rect.w));
    let y2 = f64::from(rect.y.saturating_add(rect.h));
    if (p1.0 >= x1 && p1.0 <= x2 && p1.1 >= y1 && p1.1 <= y2)
        || (p2.0 >= x1 && p2.0 <= x2 && p2.1 >= y1 && p2.1 <= y2)
    {
        return true;
    }
    let edges = [
        ((x1, y1), (x2, y1)),
        ((x2, y1), (x2, y2)),
        ((x2, y2), (x1, y2)),
        ((x1, y2), (x1, y1)),
    ];
    edges
        .iter()
        .any(|&(e1, e2)| segments_intersect(p1, p2, e1, e2))
}

fn segment_intersects_polygon(p1: (f64, f64), p2: (f64, f64), poly: &[(i32, i32)]) -> bool {
    if poly.len() < 3 {
        return false;
    }
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[(i + 1) % poly.len()];
        if segments_intersect(
            p1,
            p2,
            (f64::from(a.0), f64::from(a.1)),
            (f64::from(b.0), f64::from(b.1)),
        ) {
            return true;
        }
    }
    false
}

fn entity_matches_region(
    ent: &AutoCadEntityNode,
    bbox: ScreenRect,
    lasso_polygon: Option<&[(i32, i32)]>,
) -> bool {
    if !rects_intersect(ent.screen_rect, bbox) {
        return false;
    }
    if let Some(poly) = lasso_polygon.filter(|p| p.len() >= 3) {
        if ent.screen_polyline.len() >= 2 {
            for &(px, py) in &ent.screen_polyline {
                if point_in_i32_polygon(f64::from(px), f64::from(py), poly) {
                    return true;
                }
            }
            for pair in ent.screen_polyline.windows(2) {
                if segment_intersects_polygon(
                    (f64::from(pair[0].0), f64::from(pair[0].1)),
                    (f64::from(pair[1].0), f64::from(pair[1].1)),
                    poly,
                ) {
                    return true;
                }
            }
            if ent.closed && ent.screen_polyline.len() >= 3 {
                let first = ent.screen_polyline[0];
                let last = ent.screen_polyline[ent.screen_polyline.len() - 1];
                if segment_intersects_polygon(
                    (f64::from(last.0), f64::from(last.1)),
                    (f64::from(first.0), f64::from(first.1)),
                    poly,
                ) {
                    return true;
                }
            }
            return false;
        }
        let cx = f64::from(ent.screen_rect.x) + f64::from(ent.screen_rect.w) * 0.5;
        let cy = f64::from(ent.screen_rect.y) + f64::from(ent.screen_rect.h) * 0.5;
        if point_in_i32_polygon(cx, cy, poly) {
            return true;
        }
        let corners = [
            (f64::from(ent.screen_rect.x), f64::from(ent.screen_rect.y)),
            (
                f64::from(ent.screen_rect.x + ent.screen_rect.w),
                f64::from(ent.screen_rect.y),
            ),
            (
                f64::from(ent.screen_rect.x + ent.screen_rect.w),
                f64::from(ent.screen_rect.y + ent.screen_rect.h),
            ),
            (
                f64::from(ent.screen_rect.x),
                f64::from(ent.screen_rect.y + ent.screen_rect.h),
            ),
        ];
        return corners
            .iter()
            .any(|&(cx, cy)| point_in_i32_polygon(cx, cy, poly));
    }

    // Box selection: require actual segment/bbox touch for wireframes so a diagonal line's
    // huge AABB doesn't falsely match a box in its empty corner!
    if ent.screen_polyline.len() >= 2 {
        for pair in ent.screen_polyline.windows(2) {
            if segment_intersects_rect(
                (f64::from(pair[0].0), f64::from(pair[0].1)),
                (f64::from(pair[1].0), f64::from(pair[1].1)),
                bbox,
            ) {
                return true;
            }
        }
        if ent.closed && ent.screen_polyline.len() >= 3 {
            let first = ent.screen_polyline[0];
            let last = ent.screen_polyline[ent.screen_polyline.len() - 1];
            if segment_intersects_rect(
                (f64::from(last.0), f64::from(last.1)),
                (f64::from(first.0), f64::from(first.1)),
                bbox,
            ) {
                return true;
            }
        }
        return false;
    }

    true
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let trimmed = s.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let prefix: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{prefix}…")
}

fn escape_inline(s: &str) -> String {
    s.replace(['\r', '\n'], " ")
        .replace('"', "'")
        .trim()
        .to_string()
}

// ============================================================================
// Unit Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pick::process::ProcessMetadata;

    fn sample_floorplan_json() -> &'static str {
        // Viewport: screen_rect (100, 50, 1000, 800), VIEWCTR=(500, 400, 0), VIEWSIZE=800
        // => units_per_phys_px = 800 / 800 = 1.0 drawing unit per px!
        // Screen center = (600, 450) -> World (500, 400, 0).
        // World (x, y) -> Screen (600 + (x - 500), 450 - (y - 400)) = (x + 100, 850 - y).
        r#"{
            "docFullName": "D:\\CAD\\办公楼一层平面图.dwg",
            "docName": "办公楼一层平面图.dwg",
            "docPath": "D:\\CAD",
            "layoutName": "Model",
            "spaceKind": "model",
            "activeLayer": "墙体层",
            "insUnits": 4,
            "docHwnd": 0,
            "appHwnd": 0,
            "totalSpaceEntities": 4,
            "viewportRect": { "left": 100, "top": 50, "width": 1000, "height": 800 },
            "viewport": {
                "viewCtr": [500.0, 400.0, 0.0],
                "viewSize": 800.0,
                "screenSize": [1000.0, 800.0],
                "viewDir": [0.0, 0.0, 1.0],
                "viewTwist": 0.0,
                "ucsOrg": [0.0, 0.0, 0.0],
                "ucsXDir": [1.0, 0.0, 0.0],
                "ucsYDir": [0.0, 1.0, 0.0],
                "ucsName": "",
                "tileMode": 1,
                "cvport": 2
            },
            "entities": [
                {
                    "objectName": "AcDbLine",
                    "layer": "墙体层",
                    "handle": "1A01",
                    "color": 256,
                    "linetype": "ByLayer",
                    "startPoint": [200.0, 600.0, 0.0],
                    "endPoint": [600.0, 600.0, 0.0],
                    "length": 400.0,
                    "bboxMin": [200.0, 600.0, 0.0],
                    "bboxMax": [600.0, 600.0, 0.0]
                },
                {
                    "objectName": "AcDbArc",
                    "layer": "门窗层",
                    "handle": "1A02",
                    "color": 1,
                    "center": [300.0, 350.0, 0.0],
                    "radius": 100.0,
                    "startAngle": 0.0,
                    "endAngle": 1.5707963267948966,
                    "startPoint": [400.0, 350.0, 0.0],
                    "endPoint": [300.0, 450.0, 0.0],
                    "normal": [0.0, 0.0, 1.0],
                    "length": 157.079633
                },
                {
                    "objectName": "AcDbPolyline",
                    "layer": "墙体层",
                    "handle": "1A03",
                    "color": 3,
                    "closed": true,
                    "elevation": 0.0,
                    "normal": [0.0, 0.0, 1.0],
                    "coordinates": [650.0, 200.0, 850.0, 200.0, 850.0, 400.0, 650.0, 400.0],
                    "bulges": [0.0, 0.0, 0.0, 0.0],
                    "length": 800.0,
                    "area": 40000.0
                },
                {
                    "objectName": "AcDbCircle",
                    "layer": "轴网",
                    "handle": "1A04",
                    "color": 5,
                    "center": [150.0, 200.0, 0.0],
                    "radius": 50.0,
                    "normal": [0.0, 0.0, 1.0],
                    "length": 314.159265,
                    "area": 7853.981634
                }
            ]
        }"#
    }

    #[test]
    fn autocad_com_script_has_zero_select_zero_exit_and_retry_guard() {
        let script = build_autocad_snapshot_script();
        let lower = script.to_ascii_lowercase();

        // Strictly zero `.Select(` or selection-mutating COM calls.
        assert!(
            !lower.contains(".select("),
            "AutoCAD COM script must NEVER call .Select("
        );
        assert!(
            !lower.contains(".selectall(")
                && !lower.contains("selectatpoint")
                && !lower.contains("selectbypolygon")
                && !lower.contains("sendcommand"),
            "AutoCAD COM script must NEVER mutate selection or invoke SendCommand"
        );

        // Strictly zero `exit` anywhere as a keyword/token (keep persistent STA host alive!).
        let has_exit_token = lower
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .any(|tok| tok == "exit");
        assert!(
            !has_exit_token,
            "Persistent STA script must use `return`, NEVER `exit`"
        );
        assert!(
            !lower.contains("exit 0") && !lower.contains("exit 1"),
            "Persistent STA script must contain zero exit statements"
        );
        assert!(
            script.contains("return"),
            "Persistent STA script must use `return` for early bailout"
        );

        // Required STA cache, RPC retry, and viewport/UCS variables.
        assert!(
            script.contains("$global:ATP_COM_CACHE"),
            "AutoCAD COM script must reuse $global:ATP_COM_CACHE"
        );
        assert!(
            script.contains("RPC_E_CALL_REJECTED") && script.contains("-2147418111"),
            "AutoCAD COM script must include RPC_E_CALL_REJECTED retry guard"
        );
        for var in [
            "VIEWCTR",
            "VIEWSIZE",
            "SCREENSIZE",
            "VIEWDIR",
            "VIEWTWIST",
            "UCSORG",
            "UCSXDIR",
            "UCSYDIR",
        ] {
            assert!(
                script.contains(var),
                "AutoCAD COM script must read system variable {var}"
            );
        }
        assert!(
            !lower.contains("$dpiscale"),
            "AutoCAD COM script must NOT double-scale DPI in PowerShell"
        );

        let req = build_autocad_com_request(Some(8848), 1100, Some("autocad:8848".to_string()));
        assert_eq!(req.prog_id, AUTOCAD_PROG_ID);
        assert_eq!(req.target_pid, Some(8848));
        assert_eq!(req.timeout_ms, 1100);
        assert_eq!(req.cache_key.as_deref(), Some("autocad:8848"));
    }

    #[test]
    fn parses_ps_json_with_dwg_path_single_and_multi_entities_and_ps51_quirk() {
        // 1. Full multi-entity JSON with UTF-8 BOM prefix.
        let with_bom = format!("\u{feff}{}", sample_floorplan_json());
        let raw = parse_autocad_snapshot_json(&with_bom).expect("parse multi-entity snapshot");
        assert_eq!(raw.doc_full_name, r"D:\CAD\办公楼一层平面图.dwg");
        assert_eq!(raw.doc_name, "办公楼一层平面图.dwg");
        assert_eq!(raw.ins_units, 4);
        assert_eq!(raw.entities.len(), 4);
        assert_eq!(raw.entities[0].object_name, "AcDbLine");
        assert_eq!(raw.entities[0].layer, "墙体层");
        assert_eq!(raw.entities[0].handle, "1A01");
        assert_eq!(raw.entities[0].length, Some(400.0));
        assert_eq!(raw.entities[2].area, Some(40000.0));

        // 2. PowerShell 5.1 ConvertTo-Json quirk: 1-element array emitted as bare JSON object `{...}`.
        let single_entity_json = r#"{
            "docFullName": "C:\\Drawings\\构件大样.dwg",
            "docName": "构件大样.dwg",
            "layoutName": "Model",
            "viewport": {
                "viewCtr": [100.0, 200.0, 0.0],
                "viewSize": 500.0,
                "screenSize": [1000.0, 500.0],
                "viewDir": [0.0, 0.0, 1.0],
                "tileMode": 1,
                "cvport": 2
            },
            "entities": {
                "objectName": "AcDbLine",
                "layer": "墙体层",
                "handle": "9F01",
                "color": 1,
                "startPoint": [0.0, 0.0, 0.0],
                "endPoint": [250.0, 0.0, 0.0],
                "length": 250.0
            }
        }"#;
        let single =
            parse_autocad_snapshot_json(single_entity_json).expect("parse single-entity object");
        assert_eq!(single.doc_full_name, r"C:\Drawings\构件大样.dwg");
        assert_eq!(single.entities.len(), 1);
        assert_eq!(single.entities[0].handle, "9F01");
        assert_eq!(single.entities[0].color, 1);

        // 3. Empty `entities: null` parses cleanly to empty Vec.
        let empty_json = r#"{
            "docFullName": "C:\\Drawings\\空图.dwg",
            "docName": "空图.dwg",
            "viewport": { "viewCtr": [0, 0, 0], "viewSize": 100.0, "screenSize": [800, 600] },
            "entities": null
        }"#;
        let empty = parse_autocad_snapshot_json(empty_json).expect("parse null entities");
        assert!(empty.entities.is_empty());
    }

    #[test]
    fn inverse_projects_screen_to_model_space_with_dpi_negative_monitor_ucs_and_viewdir() {
        // Case 1: Logical viewport on a left secondary 150% DPI monitor (negative origin -2560, 0).
        // Logical SCREENSIZE = 800x600 at logical offset (100, 40) dip ->
        // Single-pass physical rect: x = -2560 + 150 = -2410, y = 0 + 60 = 60, w = 1200, h = 900.
        // Center = (-1810, 510). VIEWSIZE = 450 => units_per_phys_px = 450 / 900 = 0.5 units/px!
        let vp_plan = AutoCadRawViewport {
            view_ctr: Some([1000.0, 2000.0, 0.0]),
            view_size: 450.0,
            screen_size: Some([800.0, 600.0]),
            view_dir: Some([0.0, 0.0, 1.0]),
            view_twist: 0.0,
            ucs_org: Some([0.0, 0.0, 0.0]),
            ucs_x_dir: Some([1.0, 0.0, 0.0]),
            ucs_y_dir: Some([0.0, 1.0, 0.0]),
            ucs_name: String::new(),
            tile_mode: 1,
            cvport: 2,
        };
        let xform = AutoCadViewportTransform::from_logical_viewport(
            &vp_plan,
            (100, 40),
            (-2560, 0),
            1.5,
        )
        .expect("build 150% logical viewport");
        assert_eq!(
            xform.screen_rect,
            ScreenRect {
                x: -2410,
                y: 60,
                w: 1200,
                h: 900
            }
        );
        assert!((xform.units_per_phys_px - 0.5).abs() < 1e-9);
        // Hit tolerance at 150% DPI = dip_to_px(10, 1.5) = 15px (single-pass DPI scaling!).
        assert!((xform.hit_tolerance_px() - 15.0).abs() < 1e-6);

        // Screen center (-1810, 510) -> exact VIEWCTR (1000, 2000, 0).
        let ctr_w = xform.screen_to_world(-1810.0, 510.0);
        assert!((ctr_w[0] - 1000.0).abs() < 1e-6);
        assert!((ctr_w[1] - 2000.0).abs() < 1e-6);
        assert!(ctr_w[2].abs() < 1e-6);

        // +200px right, -100px up (smaller screen Y) -> (+100, +50) drawing units = (1100, 2050, 0).
        let pt_w = xform.screen_to_world(-1610.0, 410.0);
        assert!((pt_w[0] - 1100.0).abs() < 1e-6);
        assert!((pt_w[1] - 2050.0).abs() < 1e-6);
        assert!(pt_w[2].abs() < 1e-6);

        // Forward roundtrip back to physical pixels.
        let (sx, sy) = xform.world_to_screen(pt_w);
        assert!((sx - (-1610.0)).abs() < 1e-6);
        assert!((sy - 410.0).abs() < 1e-6);

        // Case 2: Rotated UCS (90 deg CCW: UCS_X=(0,1,0), UCS_Y=(-1,0,0), origin=(100, 50, 10)).
        let vp_ucs = AutoCadRawViewport {
            view_ctr: Some([20.0, 10.0, 0.0]), // UCS(20, 10, 0) -> WCS = (100 - 10, 50 + 20, 10) = (90, 70, 10)
            view_size: 200.0,
            screen_size: Some([400.0, 200.0]),
            view_dir: Some([0.0, 0.0, 1.0]),
            view_twist: 0.0,
            ucs_org: Some([100.0, 50.0, 10.0]),
            ucs_x_dir: Some([0.0, 1.0, 0.0]),
            ucs_y_dir: Some([-1.0, 0.0, 0.0]),
            ucs_name: "ROT90".to_string(),
            tile_mode: 1,
            cvport: 2,
        };
        let ucs_xform = AutoCadViewportTransform::from_physical_viewport(
            &vp_ucs,
            ScreenRect {
                x: 0,
                y: 0,
                w: 400,
                h: 200,
            },
            1.0,
        )
        .expect("build rotated UCS transform");
        assert!(ucs_xform.is_custom_ucs());
        // Screen center (200, 100) -> WCS (90, 70, 10), UCS (20, 10, 0).
        let w_ctr = ucs_xform.screen_to_world(200.0, 100.0);
        assert!((w_ctr[0] - 90.0).abs() < 1e-6);
        assert!((w_ctr[1] - 70.0).abs() < 1e-6);
        assert!((w_ctr[2] - 10.0).abs() < 1e-6);
        let u_ctr = ucs_xform.screen_to_ucs(200.0, 100.0);
        assert!((u_ctr[0] - 20.0).abs() < 1e-6);
        assert!((u_ctr[1] - 10.0).abs() < 1e-6);
        assert!(u_ctr[2].abs() < 1e-6);

        // Moving +30px right on screen (+30 along UCS_X = +30 along WCS_Y) -> WCS (90, 100, 10).
        let w_right = ucs_xform.screen_to_world(230.0, 100.0);
        assert!((w_right[0] - 90.0).abs() < 1e-6);
        assert!((w_right[1] - 100.0).abs() < 1e-6);
        assert!((w_right[2] - 10.0).abs() < 1e-6);

        // Case 3: 3D SE Isometric VIEWDIR=(1, -1, 1) ray intersection onto UCS XY plane (z = 0).
        let vp_iso = AutoCadRawViewport {
            view_ctr: Some([0.0, 0.0, 0.0]),
            view_size: 400.0,
            screen_size: Some([800.0, 400.0]),
            view_dir: Some([1.0, -1.0, 1.0]),
            view_twist: 0.0,
            ucs_org: Some([0.0, 0.0, 0.0]),
            ucs_x_dir: Some([1.0, 0.0, 0.0]),
            ucs_y_dir: Some([0.0, 1.0, 0.0]),
            ucs_name: String::new(),
            tile_mode: 1,
            cvport: 2,
        };
        let iso_xform = AutoCadViewportTransform::from_physical_viewport(
            &vp_iso,
            ScreenRect {
                x: 0,
                y: 0,
                w: 800,
                h: 400,
            },
            1.0,
        )
        .expect("build 3D iso transform");
        let target_xy = [120.0, 45.0, 0.0];
        let (iso_sx, iso_sy) = iso_xform.world_to_screen(target_xy);
        let recovered = iso_xform
            .screen_to_ucs_xy_plane_world(iso_sx, iso_sy)
            .expect("intersect viewing ray with UCS XY plane");
        assert!((recovered[0] - target_xy[0]).abs() < 1e-6);
        assert!((recovered[1] - target_xy[1]).abs() < 1e-6);
        assert!(recovered[2].abs() < 1e-6);
    }

    #[test]
    fn projects_line_arc_circle_and_bulged_polyline_into_captured_geometry_polyline() {
        let raw = parse_autocad_snapshot_json(sample_floorplan_json()).unwrap();
        let model = AutoCadDrawingModel::from_raw_snapshot(raw, None, 1.0).expect("build model");
        assert_eq!(model.entities.len(), 4);

        // 1. Line (handle 1A01): world (200,600) -> (600,600) => screen (300,250) -> (700,250).
        let line = &model.entities[0];
        assert_eq!(line.handle, "1A01");
        assert_eq!(line.display_name, "AutoCAD·墙体层 直线");
        match line.single_geometry() {
            CapturedGeometry::Polyline { points, closed } => {
                assert!(!closed);
                assert_eq!(points.len(), 2);
                assert!((points[0].0 - 300.0).abs() < 1e-3 && (points[0].1 - 250.0).abs() < 1e-3);
                assert!((points[1].0 - 700.0).abs() < 1e-3 && (points[1].1 - 250.0).abs() < 1e-3);
            }
            other => panic!("expected Line Polyline, got {other:?}"),
        }

        // 2. Arc (handle 1A02): center (300,350), r=100, 0..90deg =>
        // screen center (400,500), r=100px; start (500,500), end (400,400).
        let arc = &model.entities[1];
        assert_eq!(arc.handle, "1A02");
        assert_eq!(arc.display_name, "AutoCAD·门窗层 圆弧");
        match arc.single_geometry() {
            CapturedGeometry::Polyline { points, closed } => {
                assert!(!closed);
                assert!(points.len() >= 9, "90 deg arc should sample >= 9 points");
                let first = points[0];
                let last = points[points.len() - 1];
                assert!((first.0 - 500.0).abs() < 0.5 && (first.1 - 500.0).abs() < 0.5);
                assert!((last.0 - 400.0).abs() < 0.5 && (last.1 - 400.0).abs() < 0.5);
                let segs = points.len() - 1;
                for (k, &(px, py)) in points.iter().enumerate() {
                    let theta = (PI / 2.0) * (k as f64) / (segs as f64);
                    let exp_x = 400.0 + (100.0 * theta.cos()) as f32;
                    let exp_y = 500.0 - (100.0 * theta.sin()) as f32;
                    assert!(
                        (px - exp_x).abs() < 0.25 && (py - exp_y).abs() < 0.25,
                        "arc sample {k}/{segs} drift: got ({px},{py}), expected ({exp_x},{exp_y})"
                    );
                }
            }
            other => panic!("expected Arc Polyline, got {other:?}"),
        }

        // 3. Closed Polyline (handle 1A03): 4 corners, closed=true.
        let pline = &model.entities[2];
        assert_eq!(pline.handle, "1A03");
        assert_eq!(pline.display_name, "AutoCAD·墙体层 多段线");
        match pline.single_geometry() {
            CapturedGeometry::Polyline { points, closed } => {
                assert!(closed);
                assert_eq!(points.len(), 4);
                assert!((points[0].0 - 750.0).abs() < 1e-3 && (points[0].1 - 650.0).abs() < 1e-3);
                assert!((points[2].0 - 950.0).abs() < 1e-3 && (points[2].1 - 450.0).abs() < 1e-3);
            }
            other => panic!("expected closed Polyline, got {other:?}"),
        }

        // 4. Circle (handle 1A04): closed 36-vertex Polyline around screen (250, 650) with r=50px.
        let circle = &model.entities[3];
        assert_eq!(circle.display_name, "AutoCAD·轴网 圆");
        match circle.single_geometry() {
            CapturedGeometry::Polyline { points, closed } => {
                assert!(closed);
                assert_eq!(points.len(), 36);
                for (px, py) in points {
                    let dist = ((px - 250.0).powi(2) + (py - 650.0).powi(2)).sqrt();
                    assert!((dist - 50.0).abs() < 0.5, "circle sample radius drift: {dist}");
                }
            }
            other => panic!("expected Circle Polyline, got {other:?}"),
        }

        // 5. LWPolyline with semicircle bulge (b = 1.0) between (0,0) and (100,0) arcs downward to (50,-50).
        let bulged = AutoCadRawEntity {
            object_name: "AcDbPolyline".to_string(),
            layer: "轮廓".to_string(),
            handle: "B1".to_string(),
            coordinates: vec![0.0, 0.0, 100.0, 0.0],
            bulges: vec![1.0, 0.0],
            closed: false,
            ..Default::default()
        };
        let geom = project_entity_to_polyline(&bulged, &model.viewport)
            .expect("project bulged polyline");
        match geom {
            CapturedGeometry::Polyline { points, closed } => {
                assert!(!closed);
                assert!(points.len() >= 10, "semicircle bulge must subdivide arc");
                // World (50, -50) -> Screen (150, 900).
                let apex = points[points.len() / 2];
                assert!((apex.0 - 150.0).abs() < 1.0);
                assert!((apex.1 - 900.0).abs() < 1.0);
            }
            other => panic!("expected bulged Polyline, got {other:?}"),
        }
    }

    #[test]
    fn formats_display_name_and_supports_tap_hover_box_lasso_and_cua_hint() {
        assert_eq!(
            format_autocad_entity_display_name("墙体层", "AcDbLine"),
            "AutoCAD·墙体层 直线"
        );
        assert_eq!(
            format_autocad_entity_display_name("0", "AcDbCircle"),
            "AutoCAD·0层 圆"
        );
        assert_eq!(
            format_autocad_entity_display_name("", "AcDbAlignedDimension"),
            "AutoCAD·标注"
        );

        let raw = parse_autocad_snapshot_json(sample_floorplan_json()).unwrap();
        let model = AutoCadDrawingModel::from_raw_snapshot(raw, None, 1.0).unwrap();

        // Tap near Line 1A01 (screen y=250, x=300..700) at (500, 255) -> within 10px tolerance.
        let hit = model.hit_test_point(500, 255).expect("hit line 1A01");
        assert_eq!(hit.handle, "1A01");
        let single_out =
            build_single_entity_adapter_output(&model, hit, 0x1234, 9001, Some((500, 255)));
        assert_eq!(single_out.adapter, "autocad");
        assert_eq!(
            single_out.display_name.as_deref(),
            Some("AutoCAD·墙体层 直线")
        );
        assert_eq!(single_out.badge.as_deref(), Some("办公楼一层平面图.dwg"));
        assert!(matches!(
            single_out.geometry,
            Some(CapturedGeometry::Polyline { closed: false, .. })
        ));
        let cua = single_out.cua_hint.as_ref().expect("cua_hint populated");
        assert_eq!(cua.delivery_mode, "background");
        assert_eq!(cua.pid, 9001);
        assert_eq!(cua.control_type, "AutoCadEntity");
        assert_eq!(cua.automation_id, "acad-handle-1A01");
        let joined = single_out.lines.join("\n");
        assert!(joined.contains(r"autocad_dwg_path: D:\CAD\办公楼一层平面图.dwg"));
        assert!(joined.contains("handle=1A01"));
        assert!(joined.contains("length=400.000"));
        assert!(joined.contains("autocad_cursor_world: (400.000, 595.000, 0.000)"));

        // Hover hit vs empty canvas vs outside viewport.
        match hover_hit_test_in_model(&model, 0x1234, 500, 255) {
            AutoCadHoverLookup::Hit(h) => {
                assert_eq!(h.handle, "1A01");
                assert_eq!(h.display_name, "AutoCAD·墙体层 直线");
            }
            other => panic!("expected Hover Hit, got {other:?}"),
        }
        assert!(matches!(
            hover_hit_test_in_model(&model, 0x1234, 600, 750),
            AutoCadHoverLookup::InsideCanvasEmpty { .. }
        ));
        assert_eq!(
            hover_hit_test_in_model(&model, 0x1234, 10, 10),
            AutoCadHoverLookup::OutsideCanvas
        );

        // Box selection covering Line 1A01 (y=250) and Arc 1A02 (x=400..500, y=400..500) -> 2 entities, MultiNode.
        let box_rect = ScreenRect {
            x: 280,
            y: 220,
            w: 440,
            h: 300,
        };
        let multi_out = build_region_adapter_output(&model, box_rect, None, 0x1234, 9001)
            .expect("multi-entity box selection");
        assert_eq!(multi_out.display_name.as_deref(), Some("AutoCAD·2个图元"));
        match multi_out.geometry {
            Some(CapturedGeometry::MultiNode { ref nodes }) => assert_eq!(nodes.len(), 2),
            other => panic!("expected MultiNode for 2 entities, got {other:?}"),
        }
        let multi_joined = multi_out.lines.join("\n");
        assert!(multi_joined.contains("autocad_selection: 2 entities"));
        assert!(multi_joined.contains("[handle=1A01]"));
        assert!(multi_joined.contains("[handle=1A02]"));

        // Lasso polygon circling ONLY the Polyline 1A03 (x=750..950, y=450..650).
        let lasso_poly = vec![(730, 430), (970, 430), (970, 670), (730, 670)];
        let lasso_bbox = ScreenRect {
            x: 730,
            y: 430,
            w: 240,
            h: 240,
        };
        let lasso_out =
            build_region_adapter_output(&model, lasso_bbox, Some(&lasso_poly), 0x1234, 9001)
                .expect("lasso single polyline");
        assert_eq!(
            lasso_out.display_name.as_deref(),
            Some("AutoCAD·墙体层 多段线")
        );
        assert!(matches!(
            lasso_out.geometry,
            Some(CapturedGeometry::Polyline { closed: true, .. })
        ));
    }

    #[test]
    fn matches_autocad_window_and_extracts_cmdline_or_title_dwg_path() {
        assert!(is_autocad_exe("acad.exe"));
        assert!(is_autocad_exe(r"C:\Program Files\Autodesk\AutoCAD 2024\ACAD.EXE"));
        assert!(is_autocad_exe("acadlt.exe"));
        assert!(!is_autocad_exe("sldworks.exe"));

        let acad_ctx = AdapterContext {
            proc_meta: ProcessMetadata {
                exe_name: "acad.exe".to_string(),
                cmdline: r#""C:\Program Files\Autodesk\AutoCAD 2024\acad.exe" "D:\Work\总平面图.dwg""#
                    .to_string(),
                ..Default::default()
            },
            window_title: "Autodesk AutoCAD 2024 - [D:\\Work\\总平面图.dwg]".to_string(),
            ..Default::default()
        };
        assert!(matches(&acad_ctx));

        let edge_ctx = AdapterContext {
            proc_meta: ProcessMetadata {
                exe_name: "msedge.exe".to_string(),
                ..Default::default()
            },
            window_class: "Chrome_WidgetWin_1".to_string(),
            window_title: "AutoCAD API Reference - Edge".to_string(),
            ..Default::default()
        };
        assert!(!matches(&edge_ctx));

        assert_eq!(
            find_autocad_path_in_cmdline_or_title(
                &acad_ctx.proc_meta.cmdline,
                &acad_ctx.window_title
            )
            .as_deref(),
            Some(r"D:\Work\总平面图.dwg")
        );
        assert_eq!(
            find_autocad_path_in_cmdline_or_title(
                "",
                "Autodesk AutoCAD 2025 - [E:\\BIM\\结构梁配筋.dwg]"
            )
            .as_deref(),
            Some(r"E:\BIM\结构梁配筋.dwg")
        );

        let fallback = build_autocad_cmdline_fallback(&acad_ctx).expect("cmdline fallback");
        assert_eq!(fallback.adapter, "autocad");
        assert_eq!(fallback.display_name.as_deref(), Some("AutoCAD·总平面图.dwg"));
        assert_eq!(fallback.badge.as_deref(), Some("总平面图.dwg"));
    }

    #[test]
    fn supports_viewtwist_same_layer_multi_name_truecolor_and_drawing_overview() {
        // 90 deg CCW VIEWTWIST in World UCS: world (100, 0) appears rotated CCW to screen top (+Y_dcs).
        let vp_twist = AutoCadRawViewport {
            view_ctr: Some([0.0, 0.0, 0.0]),
            view_size: 400.0,
            screen_size: Some([400.0, 400.0]),
            view_dir: Some([0.0, 0.0, 1.0]),
            view_twist: PI / 2.0,
            ucs_org: Some([0.0, 0.0, 0.0]),
            ucs_x_dir: Some([1.0, 0.0, 0.0]),
            ucs_y_dir: Some([0.0, 1.0, 0.0]),
            ucs_name: String::new(),
            tile_mode: 1,
            cvport: 2,
        };
        let xform = AutoCadViewportTransform::from_physical_viewport(
            &vp_twist,
            ScreenRect {
                x: 0,
                y: 0,
                w: 400,
                h: 400,
            },
            1.0,
        )
        .expect("build twisted transform");
        let (sx, sy) = xform.world_to_screen([100.0, 0.0, 0.0]);
        assert!((sx - 200.0).abs() < 1e-4, "expected sx=200, got {sx}");
        assert!((sy - 100.0).abs() < 1e-4, "expected sy=100, got {sy}");
        let back = xform.screen_to_world(sx, sy);
        assert!((back[0] - 100.0).abs() < 1e-4 && back[1].abs() < 1e-4);

        // TrueColor + same-layer multi-entity display_name + overview output.
        assert_eq!(format_autocad_color(256, None), "ByLayer");
        assert_eq!(format_autocad_color(1, None), "红(ACI 1)");
        assert_eq!(format_autocad_color(7, Some([18, 128, 255])), "RGB(18,128,255)");

        let json = r#"{
            "docFullName": "D:\\CAD\\结构大样.dwg",
            "docName": "结构大样.dwg",
            "layoutName": "Model",
            "activeLayer": "墙体层",
            "insUnits": 4,
            "viewportRect": { "left": 0, "top": 0, "width": 800, "height": 600 },
            "viewport": {
                "viewCtr": [400.0, 300.0, 0.0],
                "viewSize": 600.0,
                "screenSize": [800.0, 600.0],
                "viewDir": [0.0, 0.0, 1.0],
                "tileMode": 1,
                "cvport": 2
            },
            "entities": [
                {
                    "objectName": "AcDbLine",
                    "layer": "墙体层",
                    "handle": "E1",
                    "color": 1,
                    "startPoint": [100.0, 300.0, 0.0],
                    "endPoint": [300.0, 300.0, 0.0]
                },
                {
                    "objectName": "AcDbLine",
                    "layer": "墙体层",
                    "handle": "E2",
                    "color": 2,
                    "startPoint": [100.0, 360.0, 0.0],
                    "endPoint": [300.0, 360.0, 0.0]
                },
                {
                    "objectName": "AcDbText",
                    "layer": "注释",
                    "handle": "E3",
                    "color": 7,
                    "colorRgb": [255, 200, 0],
                    "textString": "剪力墙 Q1",
                    "insertionPoint": [500.0, 300.0, 0.0],
                    "bboxMin": [490.0, 290.0, 0.0],
                    "bboxMax": [580.0, 320.0, 0.0]
                }
            ]
        }"#;
        let raw = parse_autocad_snapshot_json(json).unwrap();
        let model = AutoCadDrawingModel::from_raw_snapshot(raw, None, 1.0).unwrap();

        // Box covering only the two lines on "墙体层" -> "AutoCAD·墙体层 2项"
        let same_layer_box = ScreenRect {
            x: 80,
            y: 220,
            w: 250,
            h: 100,
        };
        let multi = build_region_adapter_output(&model, same_layer_box, None, 0x777, 1234)
            .expect("same-layer multi selection");
        assert_eq!(multi.display_name.as_deref(), Some("AutoCAD·墙体层 2项"));

        // Tap on AcDbText bounded entity at screen (530, 295) -> world (530, 305).
        let txt_hit = model.hit_test_point(530, 295).expect("hit text entity");
        assert_eq!(txt_hit.handle, "E3");
        assert_eq!(txt_hit.display_name, "AutoCAD·注释 文字");
        assert_eq!(txt_hit.color_desc, "RGB(255,200,0)");
        assert!(matches!(txt_hit.single_geometry(), CapturedGeometry::Rect { .. }));

        // Drawing overview fallback when tapping empty canvas.
        let overview =
            build_drawing_overview_adapter_output(&model, 0x777, 1234, Some((700, 500)), None);
        assert_eq!(overview.display_name.as_deref(), Some("AutoCAD·结构大样.dwg"));
        assert!(overview
            .lines
            .iter()
            .any(|l| l.contains("autocad_cursor_world: (700.000, 100.000, 0.000)")));
        assert_eq!(
            overview.cua_hint.as_ref().map(|h| h.control_type.as_str()),
            Some("AutoCadViewport")
        );
    }
}
