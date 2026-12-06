//! Native Rust Win32 COM (`IDispatch`) read-only probe for SolidWorks 2024–2026.
//!
//! Architecture:
//! - Runs strictly inside the medium-integrity Broker (or in-process when non-elevated) on a
//!   dedicated STA COM thread with a spec-mandated hard timeout (`SPEC_HARD_TIMEOUT_MS = 1500ms`).
//! - Zero `powershell.exe`, zero `Add-Type` / `csc.exe`, zero UIA calls on `SLDWORKS.exe`.
//! - Mode A (primary, strictly read-only): reads `ISelectionMgr` (up to `SPEC_MAX_TARGETS = 30`)
//!   without ever modifying or clearing the user's native selection set.
//! - Mode B (secondary, only when `sel_count == 0` & cursor is inside the 3D graphics viewport):
//!   computes Per-Monitor DPI-Aware physical client coordinates in Rust, derives the 3D ray from
//!   `IModelView.Transform` + `IModelView.GetVisibleBox()`, converts a `6~8dip` logical-pixel
//!   tolerance via Per-Monitor DPI + viewport projection scale into a model-space ray radius, and
//!   probes `Extension.SelectByRay` in strict near-vertex/near-edge priority order
//!   (`Vertex(3) -> Edge(1) -> Face(2)`). When an `Edge` hits, samples `16~48` 3D points along
//!   `t in [0, 1]` via `IEdge::GetCurve` + `Evaluate2` and projects them through
//!   `IModelView::Transform` into `CapturedGeometry::EdgeChain3D`.
//! - 3-Layer full coverage:
//!   1. Universal Envelope (all 149+ `swSelectType_e`, `GetPersistReference3` Base64, `component_chain`)
//!   2. 8 mutually-exclusive Family Enrichers (`topology`, `sketch_entity`, `feature_or_ref`,
//!      `body`, `dimension`, `assembly`, `drawing_annotation`, `generic_object`)
//!   3. O(1) `doc_context` (`GetWhatsWrongCount`/`GetWhatsWrong`, active sketch/component edit
//!      state, units, bodies, bounding box, custom properties) guarded by `SwAdaptiveProfiler`.

use crate::pick::adapters::solidworks::{
    classify_semantic_direction, invert_model_view_transform_to_ray, parse_equation_entry,
    sw_select_type_meta, SwAdaptiveProfiler, SwDocContext, SwDocInfo, SwEditState,
    SwModelSummary, SwPickMode, SwProbeOutcome, SwTargetFamily, SwTargetV2Item, SwTargetV2Payload,
    SwUnits, SPEC_BUSY_MAX_RETRIES, SPEC_BUSY_RETRY_DELAY_MS, SPEC_HARD_TIMEOUT_MS,
    SPEC_INTERACTIVE_TIMEOUT_MS, SPEC_MAX_CONFIG_NAMES, SPEC_MAX_CUSTOM_PROPERTIES,
    SPEC_MAX_ERROR_FEATURES, SPEC_MAX_PARENTS_CHILDREN, SPEC_MAX_TARGETS, SPEC_TARGET_SLA_MS,
    SW_SCHEMA_V2,
};
use crate::pick::grounding::{dpi_scale_for_point, sanitize_dpi_scale};
use crate::pick::types::CapturedGeometry;
use base64::Engine;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::core::{BSTR, GUID, Interface, IUnknown, PCWSTR};
use windows::Win32::Foundation::{
    HWND, LPARAM, POINT, RECT, VARIANT_BOOL, VARIANT_FALSE, VARIANT_TRUE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
use windows::Win32::System::Com::{
    CLSIDFromProgID, CoInitializeEx, CoUninitialize, IDispatch, COINIT_APARTMENTTHREADED,
    DISPATCH_FLAGS, DISPATCH_METHOD, DISPATCH_PROPERTYGET, DISPPARAMS, EXCEPINFO, SAFEARRAY,
};
use windows::Win32::System::Ole::{
    GetActiveObject, SafeArrayAccessData, SafeArrayGetDim, SafeArrayGetLBound,
    SafeArrayGetUBound, SafeArrayGetVartype, SafeArrayUnaccessData,
};
use windows::Win32::System::Variant::{
    VariantClear, VARIANT, VARIANT_0, VARIANT_0_0, VARIANT_0_0_0, VARENUM, VT_ARRAY, VT_BOOL,
    VT_BSTR, VT_BYREF, VT_DISPATCH, VT_I2, VT_I4, VT_I8, VT_R4, VT_R8, VT_UI1,
    VT_UI2, VT_UI4, VT_UI8, VT_UNKNOWN, VT_VARIANT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetWindowRect, PostMessageW, WindowFromPoint, WM_LBUTTONDOWN, WM_LBUTTONUP,
};

const RPC_E_CALL_REJECTED_CODE: i32 = 0x8001_0001u32 as i32;
const RPC_E_SERVERCALL_RETRYLATER_CODE: i32 = 0x8001_010Au32 as i32;

// SolidWorks official `swUserPreferenceIntegerValue_e` constants
const SW_UNITS_LINEAR: i32 = 24;
const SW_UNITS_ANGULAR: i32 = 26;

/// SolidWorks `swSelectType_e` topology constants used by near-edge ray picking.
pub const SW_SEL_EDGE: i32 = 1;
pub const SW_SEL_FACE: i32 = 2;
pub const SW_SEL_VERTEX: i32 = 3;

/// Mandatory viewport ray probe priority: `Vertex(3) -> Edge(1) [6~8dip] -> Face(2)`.
pub const SW_RAY_PROBE_ORDER: [i32; 3] = [SW_SEL_VERTEX, SW_SEL_EDGE, SW_SEL_FACE];

/// Clamped logical-pixel (DIP) tolerance bounds for near-vertex / near-edge ray picking.
pub const SW_PICK_TOLERANCE_MIN_DIP: f64 = 6.0;
pub const SW_PICK_TOLERANCE_MAX_DIP: f64 = 8.0;
/// Vertex capture tolerance in logical DIP (within `6..=8dip`, tighter than edge so corners snap cleanly).
pub const SW_VERTEX_PICK_TOLERANCE_DIP: f64 = 6.5;
/// Edge capture tolerance in logical DIP (within `6..=8dip`).
pub const SW_EDGE_PICK_TOLERANCE_DIP: f64 = 7.5;
/// Pinpoint ray tolerance for face interior capture (only probed after vertex and edge miss).
pub const SW_FACE_PICK_TOLERANCE_DIP: f64 = 1.0;

/// Adaptive 3D curve sampling bounds for `IEdge::GetCurve` + `Evaluate2` (`t in [0, 1]`).
pub const SW_EDGE_SAMPLE_MIN: usize = 16;
pub const SW_EDGE_SAMPLE_MAX: usize = 48;

/// Computed model-space ray tolerances (meters) and screen-space equivalents for a viewport pick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SwRayTolerance {
    pub dpi_scale: f64,
    pub scale_px_per_m: f64,
    pub vertex_dip: f64,
    pub edge_dip: f64,
    pub face_dip: f64,
    pub vertex_px: f64,
    pub edge_px: f64,
    pub face_px: f64,
    pub vertex_radius_m: f64,
    pub edge_radius_m: f64,
    pub face_radius_m: f64,
}

impl SwRayTolerance {
    pub fn radius_for_select_type(&self, type_wanted: i32) -> f64 {
        match type_wanted {
            SW_SEL_VERTEX => self.vertex_radius_m,
            SW_SEL_EDGE => self.edge_radius_m,
            SW_SEL_FACE => self.face_radius_m,
            _ => self.edge_radius_m,
        }
    }
}

/// Priority resolution winner for `Vertex(3) -> Edge(1) [6~8dip] -> Face(2)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwRayPickPriorityHit {
    Vertex,
    Edge,
    Face,
}

impl SwRayPickPriorityHit {
    pub const fn select_type_id(self) -> i32 {
        match self {
            Self::Vertex => SW_SEL_VERTEX,
            Self::Edge => SW_SEL_EDGE,
            Self::Face => SW_SEL_FACE,
        }
    }
}

/// Snapshot of SolidWorks `IModelView` client geometry and `IModelView::Transform.ArrayData`
/// used for both DPI-calibrated `SelectByRay` tolerance conversion and 3D->2D curve projection.
#[derive(Debug, Clone, PartialEq)]
pub struct SwViewportProjection {
    pub client_origin_px: (f64, f64),
    pub client_size_px: (f64, f64),
    pub dpi_scale: f64,
    pub transform: [f64; 16],
    pub perspective_eye: Option<[f64; 3]>,
}

/// Extracts effective physical pixels-per-meter scale from SolidWorks `IMathTransform.ArrayData`.
pub fn extract_transform_scale_px_per_m(arr: &[f64]) -> Option<f64> {
    if arr.len() < 13 {
        return None;
    }
    let s = arr[12];
    if !s.is_finite() || s.abs() < 1e-9 {
        return None;
    }
    // Normally R in `arr[0..9]` is orthonormal (column norms == 1.0); account for any uniform scale
    // folded into the first two viewport-basis columns so non-unit transforms still scale accurately.
    let col0_len = (arr[0] * arr[0] + arr[3] * arr[3] + arr[6] * arr[6]).sqrt();
    let col1_len = (arr[1] * arr[1] + arr[4] * arr[4] + arr[7] * arr[7]).sqrt();
    if !col0_len.is_finite() || !col1_len.is_finite() {
        return None;
    }
    let basis_scale = 0.5 * (col0_len + col1_len);
    if basis_scale < 1e-9 {
        return None;
    }
    let effective = s.abs() * basis_scale;
    (effective.is_finite() && effective >= 1e-9).then_some(effective)
}

/// Converts a logical-pixel (`dip`) tolerance into a SolidWorks model-space ray radius (meters)
/// using Per-Monitor `dpi_scale` and viewport projection scale (`scale_px_per_m`).
pub fn dip_tolerance_to_model_radius_m(
    tolerance_dip: f64,
    dpi_scale: f64,
    scale_px_per_m: f64,
) -> Option<f64> {
    if !tolerance_dip.is_finite()
        || tolerance_dip <= 0.0
        || !scale_px_per_m.is_finite()
        || scale_px_per_m.abs() < 1e-9
    {
        return None;
    }
    let dpi = sanitize_dpi_scale(dpi_scale);
    let physical_px = tolerance_dip * dpi;
    let radius_m = physical_px / scale_px_per_m.abs();
    radius_m.is_finite().then_some(radius_m)
}

/// Computes DPI-aware `Vertex(3) / Edge(1) / Face(2)` model-space ray radii directly from
/// `IModelView::Transform.ArrayData`, clamping vertex/edge tolerances strictly within `6..=8dip`.
pub fn compute_ray_tolerance_from_transform(
    transform_arr: &[f64],
    dpi_scale: f64,
    edge_tolerance_dip: f64,
) -> Option<SwRayTolerance> {
    let scale_px_per_m = extract_transform_scale_px_per_m(transform_arr)?;
    let dpi = sanitize_dpi_scale(dpi_scale);
    let edge_dip = if edge_tolerance_dip.is_finite() {
        edge_tolerance_dip.clamp(SW_PICK_TOLERANCE_MIN_DIP, SW_PICK_TOLERANCE_MAX_DIP)
    } else {
        SW_EDGE_PICK_TOLERANCE_DIP
    };
    let vertex_dip = SW_VERTEX_PICK_TOLERANCE_DIP
        .min(edge_dip)
        .clamp(SW_PICK_TOLERANCE_MIN_DIP, SW_PICK_TOLERANCE_MAX_DIP);
    let face_dip = SW_FACE_PICK_TOLERANCE_DIP;
    let vertex_px = vertex_dip * dpi;
    let edge_px = edge_dip * dpi;
    let face_px = face_dip * dpi;
    Some(SwRayTolerance {
        dpi_scale: dpi,
        scale_px_per_m,
        vertex_dip,
        edge_dip,
        face_dip,
        vertex_px,
        edge_px,
        face_px,
        vertex_radius_m: vertex_px / scale_px_per_m,
        edge_radius_m: edge_px / scale_px_per_m,
        face_radius_m: face_px / scale_px_per_m,
    })
}

/// Resolves `Vertex(3) -> Edge(1) [6~8dip] -> Face(2)` priority from logical-DIP cursor distances.
/// Captures `Face` ONLY when cursor is strictly outside both vertex and edge tolerances.
pub fn resolve_ray_pick_priority(
    vertex_dist_dip: Option<f64>,
    edge_dist_dip: Option<f64>,
    face_hit: bool,
    tol: &SwRayTolerance,
) -> Option<SwRayPickPriorityHit> {
    if let Some(vd) = vertex_dist_dip {
        if vd.is_finite() && vd >= 0.0 && vd <= tol.vertex_dip {
            return Some(SwRayPickPriorityHit::Vertex);
        }
    }
    if let Some(ed) = edge_dist_dip {
        if ed.is_finite() && ed >= 0.0 && ed <= tol.edge_dip {
            return Some(SwRayPickPriorityHit::Edge);
        }
    }
    if face_hit {
        return Some(SwRayPickPriorityHit::Face);
    }
    None
}

/// Minimum Euclidean distance (in physical pixels) from screen point `pt` to a 2D polyline chain.
pub fn point_to_polyline_distance_px(pt: (f32, f32), chain: &[(f32, f32)]) -> Option<f64> {
    if chain.is_empty() || !pt.0.is_finite() || !pt.1.is_finite() {
        return None;
    }
    let px = f64::from(pt.0);
    let py = f64::from(pt.1);
    if chain.len() == 1 {
        let q = chain[0];
        if !q.0.is_finite() || !q.1.is_finite() {
            return None;
        }
        return Some((px - f64::from(q.0)).hypot(py - f64::from(q.1)));
    }
    let mut best = f64::INFINITY;
    for seg in chain.windows(2) {
        let (ax, ay) = (f64::from(seg[0].0), f64::from(seg[0].1));
        let (bx, by) = (f64::from(seg[1].0), f64::from(seg[1].1));
        if !ax.is_finite() || !ay.is_finite() || !bx.is_finite() || !by.is_finite() {
            continue;
        }
        let vx = bx - ax;
        let vy = by - ay;
        let len_sq = vx * vx + vy * vy;
        let t = if len_sq > 1e-12 {
            (((px - ax) * vx + (py - ay) * vy) / len_sq).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let cx = ax + t * vx;
        let cy = ay + t * vy;
        let d = (px - cx).hypot(py - cy);
        if d < best {
            best = d;
        }
    }
    best.is_finite().then_some(best)
}

/// Chooses the 3D edge curve sample count strictly within `16..=48` (`SW_EDGE_SAMPLE_MIN..=MAX`).
pub fn choose_edge_sample_count(curve_kind: &str, estimated_screen_len_px: Option<f64>) -> usize {
    let kind = curve_kind.trim().to_ascii_lowercase();
    if kind == "line" {
        return SW_EDGE_SAMPLE_MIN;
    }
    if kind == "circle" || kind == "arc" {
        let est = estimated_screen_len_px
            .filter(|v| v.is_finite() && *v > 0.0)
            .map(|px| (px / 8.0).round() as usize)
            .unwrap_or(32);
        return est.clamp(24, SW_EDGE_SAMPLE_MAX);
    }
    let est = estimated_screen_len_px
        .filter(|v| v.is_finite() && *v > 0.0)
        .map(|px| (px / 6.0).round() as usize)
        .unwrap_or(36);
    est.clamp(32, SW_EDGE_SAMPLE_MAX)
}

/// Rigid+scale transform inverse for SolidWorks `IMathTransform.ArrayData`:
///   v_out = s * (v_in * R) + t
/// => v_in = (1/s) * (v_out * R^T) - (1/s) * (t * R^T)
pub fn invert_rigid_math_transform(arr: &[f64; 16]) -> Option<[f64; 16]> {
    let s = if arr[12].is_finite() && arr[12].abs() >= 1e-9 {
        arr[12]
    } else {
        return None;
    };
    let inv_s = 1.0 / s;
    let r00 = arr[0];
    let r01 = arr[1];
    let r02 = arr[2];
    let r10 = arr[3];
    let r11 = arr[4];
    let r12 = arr[5];
    let r20 = arr[6];
    let r21 = arr[7];
    let r22 = arr[8];
    if ![r00, r01, r02, r10, r11, r12, r20, r21, r22, arr[9], arr[10], arr[11]]
        .iter()
        .all(|v| v.is_finite())
    {
        return None;
    }
    let mut out = [0.0f64; 16];
    out[0] = r00;
    out[1] = r10;
    out[2] = r20;
    out[3] = r01;
    out[4] = r11;
    out[5] = r21;
    out[6] = r02;
    out[7] = r12;
    out[8] = r22;
    out[9] = -(arr[9] * r00 + arr[10] * r01 + arr[11] * r02) * inv_s;
    out[10] = -(arr[9] * r10 + arr[10] * r11 + arr[11] * r12) * inv_s;
    out[11] = -(arr[9] * r20 + arr[10] * r21 + arr[11] * r22) * inv_s;
    out[12] = inv_s;
    Some(out)
}

pub fn sample_sketch_arc_points(
    center: [f64; 3],
    start: [f64; 3],
    end: [f64; 3],
    radius: f64,
    is_circle: bool,
    rot_dir: i32,
) -> Vec<[f64; 3]> {
    let r = if radius.is_finite() && radius > 1e-9 {
        radius
    } else {
        (start[0] - center[0]).hypot(start[1] - center[1])
    };
    if !r.is_finite() || r <= 1e-9 {
        return Vec::new();
    }
    let z = center[2];
    if is_circle {
        let count = 36usize;
        return (0..=count)
            .map(|i| {
                let th = std::f64::consts::TAU * (i as f64) / (count as f64);
                [center[0] + r * th.cos(), center[1] + r * th.sin(), z]
            })
            .collect();
    }
    let a0 = (start[1] - center[1]).atan2(start[0] - center[0]);
    let a1 = (end[1] - center[1]).atan2(end[0] - center[0]);
    let mut sweep = a1 - a0;
    if rot_dir >= 0 {
        if sweep <= 1e-6 {
            sweep += std::f64::consts::TAU;
        }
    } else if sweep >= -1e-6 {
        sweep -= std::f64::consts::TAU;
    }
    let count = 24usize;
    (0..count)
        .map(|i| {
            let t = (i as f64) / ((count - 1) as f64);
            let th = a0 + sweep * t;
            [center[0] + r * th.cos(), center[1] + r * th.sin(), z]
        })
        .collect()
}

pub fn point_in_screen_polygon(pt: (f32, f32), poly: &[(f32, f32)]) -> bool {
    if poly.len() < 3 || !pt.0.is_finite() || !pt.1.is_finite() {
        return false;
    }
    let (px, py) = (f64::from(pt.0), f64::from(pt.1));
    let mut inside = false;
    let n = poly.len();
    let mut j = n - 1;
    for i in 0..n {
        let (xi, yi) = (f64::from(poly[i].0), f64::from(poly[i].1));
        let (xj, yj) = (f64::from(poly[j].0), f64::from(poly[j].1));
        if ((yi > py) != (yj > py)) && (px < (xj - xi) * (py - yi) / ((yj - yi) + 1e-12) + xi)
        {
            inside = !inside;
        }
        j = i;
    }
    inside
}

pub fn is_point_inside_sketch_chains(pt: (f32, f32), chains: &[Vec<(f32, f32)>]) -> bool {
    if chains.is_empty() || !pt.0.is_finite() || !pt.1.is_finite() {
        return false;
    }
    let dist_sq = |a: (f32, f32), b: (f32, f32)| -> f32 {
        let dx = a.0 - b.0;
        let dy = a.1 - b.1;
        dx * dx + dy * dy
    };
    const SNAP_SQ: f32 = 36.0; // 6px endpoint stitch tolerance
    let mut inside_parity = false;
    let mut open_chains: Vec<Vec<(f32, f32)>> = Vec::new();
    for c in chains {
        if c.len() < 2 {
            continue;
        }
        let first = c[0];
        let last = *c.last().unwrap_or(&first);
        if c.len() >= 3 && dist_sq(first, last) <= SNAP_SQ {
            if point_in_screen_polygon(pt, c) {
                inside_parity = !inside_parity;
            }
        } else {
            open_chains.push(c.clone());
        }
    }

    // Stitch connected open segments (e.g., 4 lines of a rectangle) into closed loops.
    let mut used = vec![false; open_chains.len()];
    for start_idx in 0..open_chains.len() {
        if used[start_idx] {
            continue;
        }
        used[start_idx] = true;
        let mut poly = open_chains[start_idx].clone();
        let mut closed = false;
        for _ in 0..open_chains.len() {
            let start_pt = poly[0];
            let end_pt = *poly.last().unwrap_or(&start_pt);
            if poly.len() >= 3 && dist_sq(start_pt, end_pt) <= SNAP_SQ {
                closed = true;
                break;
            }
            let mut best: Option<(usize, bool, f32)> = None;
            for (cand_idx, cand) in open_chains.iter().enumerate() {
                if used[cand_idx] || cand.len() < 2 {
                    continue;
                }
                let c_start = cand[0];
                let c_end = *cand.last().unwrap_or(&c_start);
                let d_fwd = dist_sq(end_pt, c_start);
                if d_fwd <= SNAP_SQ && best.is_none_or(|(_, _, bd)| d_fwd < bd) {
                    best = Some((cand_idx, false, d_fwd));
                }
                let d_rev = dist_sq(end_pt, c_end);
                if d_rev <= SNAP_SQ && best.is_none_or(|(_, _, bd)| d_rev < bd) {
                    best = Some((cand_idx, true, d_rev));
                }
            }
            let Some((next_idx, reverse, _)) = best else {
                break;
            };
            used[next_idx] = true;
            if reverse {
                poly.extend(open_chains[next_idx].iter().rev().skip(1).copied());
            } else {
                poly.extend(open_chains[next_idx].iter().skip(1).copied());
            }
        }
        if !closed && poly.len() >= 3 && dist_sq(poly[0], *poly.last().unwrap_or(&poly[0])) <= SNAP_SQ {
            closed = true;
        }
        if closed && point_in_screen_polygon(pt, &poly) {
            inside_parity = !inside_parity;
        }
    }
    inside_parity
}

/// Applies a SolidWorks `IMathTransform.ArrayData` (row-vector convention `v_out = s * (v_in * R) + t`)
/// to a 3D model-space point in meters (used for assembly `IComponent2::Transform2`).
pub fn apply_math_transform_point(pt_m: [f64; 3], arr: &[f64; 16]) -> [f64; 3] {
    let s = if arr[12].is_finite() && arr[12].abs() >= 1e-9 {
        arr[12]
    } else {
        1.0
    };
    [
        s * (pt_m[0] * arr[0] + pt_m[1] * arr[3] + pt_m[2] * arr[6]) + arr[9],
        s * (pt_m[0] * arr[1] + pt_m[1] * arr[4] + pt_m[2] * arr[7]) + arr[10],
        s * (pt_m[0] * arr[2] + pt_m[1] * arr[5] + pt_m[2] * arr[8]) + arr[11],
    ]
}

fn is_identity_math_transform(arr: &[f64; 16]) -> bool {
    let expected = [
        1.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, //
        0.0, 0.0, 1.0, //
        0.0, 0.0, 0.0, //
        1.0,
    ];
    (0..13).all(|i| (arr[i] - expected[i]).abs() < 1e-9)
}

fn dist3_sq(a: [f64; 3], b: [f64; 3]) -> f64 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    let dz = a[2] - b[2];
    dx * dx + dy * dy + dz * dz
}

impl SwViewportProjection {
    pub fn effective_scale_px_per_m(&self) -> Option<f64> {
        extract_transform_scale_px_per_m(&self.transform)
    }

    pub fn ray_tolerance(&self, edge_tolerance_dip: f64) -> Option<SwRayTolerance> {
        compute_ray_tolerance_from_transform(&self.transform, self.dpi_scale, edge_tolerance_dip)
    }

    /// Projects a 3D model-space point (meters) through `IModelView::Transform` (and optional
    /// camera eye point in Perspective mode) into physical virtual-screen pixels `(sx, sy)`.
    pub fn project_model_point_to_screen(&self, pt_m: [f64; 3]) -> Option<(f32, f32)> {
        if !pt_m.iter().all(|v| v.is_finite()) {
            return None;
        }
        let arr = &self.transform;
        let s = arr[12];
        if !s.is_finite() || s.abs() < 1e-9 {
            return None;
        }

        let p = if let Some(eye) = self.perspective_eye {
            let c2 = [arr[2], arr[5], arr[8]];
            let tz_over_s = arr[11] / s;
            let d_eye = eye[0] * c2[0] + eye[1] * c2[1] + eye[2] * c2[2] + tz_over_s;
            if d_eye.abs() > 1e-9 {
                let d_pt = pt_m[0] * c2[0] + pt_m[1] * c2[1] + pt_m[2] * c2[2] + tz_over_s;
                let denom = d_eye - d_pt;
                if denom.abs() < 1e-9 {
                    return None;
                }
                let alpha = d_eye / denom;
                if !alpha.is_finite() || alpha <= 0.0 {
                    return None;
                }
                [
                    eye[0] + alpha * (pt_m[0] - eye[0]),
                    eye[1] + alpha * (pt_m[1] - eye[1]),
                    eye[2] + alpha * (pt_m[2] - eye[2]),
                ]
            } else {
                pt_m
            }
        } else {
            pt_m
        };

        // SolidWorks `IMathTransform.ArrayData` layout:
        //   v_view = s * (v_model * R) + t
        // where R is row-major in arr[0..9], t = arr[9..12] (viewport client px), s = arr[12].
        let cx = s * (p[0] * arr[0] + p[1] * arr[3] + p[2] * arr[6]) + arr[9];
        let cy = s * (p[0] * arr[1] + p[1] * arr[4] + p[2] * arr[7]) + arr[10];
        if !cx.is_finite() || !cy.is_finite() {
            return None;
        }
        let sx = self.client_origin_px.0 + cx;
        let sy = self.client_origin_px.1 + cy;
        if !sx.is_finite() || !sy.is_finite() {
            return None;
        }
        Some((sx as f32, sy as f32))
    }

    /// Projects a sequence of sampled 3D model-space points (meters) into `CapturedGeometry::EdgeChain3D`.
    pub fn project_curve_points_to_edge_chain(
        &self,
        model_points_m: &[[f64; 3]],
        click_screen_pt: Option<(f32, f32)>,
    ) -> Option<CapturedGeometry> {
        let mut projected: Vec<(f32, f32)> = Vec::with_capacity(model_points_m.len());
        for &pt in model_points_m {
            if let Some((sx, sy)) = self.project_model_point_to_screen(pt) {
                let keep = match projected.last() {
                    None => true,
                    Some(&(lx, ly)) => (sx - lx).hypot(sy - ly) >= 0.25,
                };
                if keep {
                    projected.push((sx, sy));
                }
            }
        }
        if let Some(&last_m) = model_points_m.last() {
            if let Some(last_s) = self.project_model_point_to_screen(last_m) {
                if projected.len() == 1
                    && (last_s.0 - projected[0].0).hypot(last_s.1 - projected[0].1) > 1e-3
                {
                    projected.push(last_s);
                } else if let Some(tail) = projected.last_mut() {
                    if (last_s.0 - tail.0).hypot(last_s.1 - tail.1) >= 0.05 {
                        *tail = last_s;
                    }
                }
            }
        }
        if projected.len() < 2 {
            return None;
        }
        let anchor = click_screen_pt
            .filter(|(x, y)| x.is_finite() && y.is_finite())
            .unwrap_or_else(|| projected[projected.len() / 2]);
        Some(CapturedGeometry::EdgeChain3D {
            chains: vec![projected],
            anchor,
        })
    }
}

/// Evaluates a parameterized 3D curve `eval_model_m(t)` for `t in [0.0, 1.0]` at `sample_count`
/// (clamped to `16..=48`) uniform steps and projects it into `CapturedGeometry::EdgeChain3D`.
pub fn sample_and_project_curve_to_edge_chain<F>(
    viewport: &SwViewportProjection,
    sample_count: usize,
    click_screen_pt: Option<(f32, f32)>,
    mut eval_model_m: F,
) -> Option<CapturedGeometry>
where
    F: FnMut(f64) -> Option<[f64; 3]>,
{
    let n = sample_count.clamp(SW_EDGE_SAMPLE_MIN, SW_EDGE_SAMPLE_MAX);
    let mut pts_m = Vec::with_capacity(n);
    for i in 0..n {
        let t = (i as f64) / ((n - 1) as f64);
        if let Some(p) = eval_model_m(t) {
            if p.iter().all(|v| v.is_finite()) {
                pts_m.push(p);
            }
        }
    }
    viewport.project_curve_points_to_edge_chain(&pts_m, click_screen_pt)
}

/// Formats millimeter values cleanly without trailing zeros (e.g. `4.0 -> "4mm"`, `4.5 -> "4.5mm"`).
pub fn format_compact_mm(val: f64) -> String {
    let rounded = round_dec(val, 2);
    if (rounded - rounded.round()).abs() < 1e-6 {
        format!("{}mm", rounded.round() as i64)
    } else {
        let s = format!("{rounded:.2}");
        let trimmed = s.trim_end_matches('0').trim_end_matches('.');
        format!("{trimmed}mm")
    }
}

fn is_fillet_feature(feature_type: &str, feature_name: &str) -> bool {
    let ft = feature_type.trim().to_ascii_lowercase();
    let fn_lower = feature_name.trim().to_ascii_lowercase();
    ft.contains("fillet")
        || ft.contains("round")
        || fn_lower.contains("fillet")
        || feature_name.contains("圆角")
}

fn is_chamfer_feature(feature_type: &str, feature_name: &str) -> bool {
    let ft = feature_type.trim().to_ascii_lowercase();
    let fn_lower = feature_name.trim().to_ascii_lowercase();
    ft.contains("chamfer") || fn_lower.contains("chamfer") || feature_name.contains("倒角")
}

fn is_generic_sw_entity_name(raw: &str) -> bool {
    let t = raw.trim();
    if t.is_empty() {
        return true;
    }
    let lower = t.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "edge" | "face" | "vertex" | "loop" | "unknown" | "silhouette"
    ) || lower.starts_with("swsel")
    {
        return true;
    }
    for prefix in ["face", "edge", "vertex", "loop"] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit() || c == '_' || c == '-')
            {
                return true;
            }
        }
    }
    false
}

/// Strips redundant SolidWorks / mechanical prefixes from a feature or target label
/// (e.g. `SolidWorks 圆角1` -> `圆角1`, `凸台-拉伸1` -> `拉伸1`) while preserving cut/feature identity.
pub fn clean_solidworks_feature_name(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    for _ in 0..3 {
        let before = s.clone();
        for prefix in [
            "SolidWorks · ",
            "SolidWorks·",
            "SolidWorks ",
            "SOLIDWORKS · ",
            "SOLIDWORKS ",
            "特征：",
            "特征:",
            "边：",
            "边:",
            "面：",
            "面:",
            "顶点：",
            "顶点:",
            "实体：",
            "实体:",
            "元素：",
            "元素:",
        ] {
            if let Some(rest) = s.strip_prefix(prefix) {
                s = rest.trim().to_string();
            }
        }
        if s == before {
            break;
        }
    }
    // Condense default Chinese SolidWorks Boss prefix (`凸台-拉伸1` -> `拉伸1`, `凸台-旋转1` -> `旋转1`)
    // while keeping `切除-拉伸1` intact so boss vs cut remains unambiguous.
    if let Some(rest) = s.strip_prefix("凸台-") {
        if rest.starts_with("拉伸")
            || rest.starts_with("旋转")
            || rest.starts_with("扫描")
            || rest.starts_with("放样")
            || rest.starts_with("边界")
        {
            s = rest.trim().to_string();
        }
    }
    s
}

/// Produces concise, human-authentic SolidWorks topology display names without redundant prefixes:
/// - Fillet edge/face with radius -> `圆角1 R4mm`
/// - Chamfer edge/face with distance -> `倒角1 C2mm`
/// - Extrusion straight edge -> `拉伸1·边`
/// - Extrusion circular edge -> `拉伸1·边 R5mm`
/// - Vertex / Face -> `拉伸1·顶点` / `拉伸1·面`
pub fn format_refined_topology_display_name(
    type_id: i32,
    entity_name: &str,
    owner_feature: &str,
    feature_type: &str,
    owner_body: &str,
    radius_mm: Option<f64>,
    chamfer_mm: Option<f64>,
) -> String {
    let valid_radius = radius_mm.filter(|r| r.is_finite() && *r > 0.0);
    let valid_chamfer = chamfer_mm.filter(|c| c.is_finite() && *c > 0.0);

    let clean_entity = clean_solidworks_feature_name(entity_name);
    if !is_generic_sw_entity_name(&clean_entity) {
        return clean_entity;
    }

    let clean_feat = clean_solidworks_feature_name(owner_feature);
    let clean_body = clean_solidworks_feature_name(owner_body);
    let base = if !clean_feat.is_empty() {
        clean_feat.as_str()
    } else if !clean_body.is_empty() {
        clean_body.as_str()
    } else {
        ""
    };

    let kind_zh = match type_id {
        SW_SEL_EDGE => "边",
        SW_SEL_FACE => "面",
        SW_SEL_VERTEX => "顶点",
        24 => "环",
        _ => "",
    };

    if !base.is_empty() {
        if is_fillet_feature(feature_type, base) {
            if let Some(r) = valid_radius {
                return format!("{base} R{}", format_compact_mm(r));
            }
        }
        if is_chamfer_feature(feature_type, base) {
            if let Some(c) = valid_chamfer {
                return format!("{base} C{}", format_compact_mm(c));
            }
        }
        if !kind_zh.is_empty() {
            if let Some(r) = valid_radius {
                if matches!(type_id, SW_SEL_EDGE | SW_SEL_FACE) {
                    return format!("{base}·{kind_zh} R{}", format_compact_mm(r));
                }
            }
            return format!("{base}·{kind_zh}");
        }
        return base.to_string();
    }

    if let Some(r) = valid_radius {
        return match type_id {
            SW_SEL_EDGE => format!("圆弧边 R{}", format_compact_mm(r)),
            SW_SEL_FACE => format!("圆柱面 R{}", format_compact_mm(r)),
            _ => format!("R{}", format_compact_mm(r)),
        };
    }

    match type_id {
        SW_SEL_EDGE => "3D边".to_string(),
        SW_SEL_FACE => "3D面".to_string(),
        SW_SEL_VERTEX => "3D顶点".to_string(),
        24 => "3D环".to_string(),
        _ => sw_select_type_meta(type_id).0.to_string(),
    }
}

fn first_positive_mm_dimension(details: &Value) -> Option<f64> {
    details.get("dimensions")?.as_array()?.iter().find_map(|dv| {
        let unit = dv.get("unit").and_then(Value::as_str).unwrap_or("mm");
        if !unit.eq_ignore_ascii_case("mm") {
            return None;
        }
        let val = dv.get("value").and_then(Value::as_f64)?;
        (val.is_finite() && val > 0.0).then_some(val)
    })
}

/// Derives a refined, prefix-free capsule `display_name` from any `SwTargetV2Item`.
pub fn refine_solidworks_target_display_name(item: &SwTargetV2Item) -> String {
    let d = &item.details;
    match item.family {
        SwTargetFamily::Topology => {
            let entity_name = d.get("entity_name").and_then(Value::as_str).unwrap_or("");
            let owner_feature = d.get("owner_feature").and_then(Value::as_str).unwrap_or("");
            let feature_type = d.get("feature_type").and_then(Value::as_str).unwrap_or("");
            let owner_body = d.get("owner_body").and_then(Value::as_str).unwrap_or("");
            let explicit_radius = d.get("radius_mm").and_then(Value::as_f64);
            let dim_mm = first_positive_mm_dimension(d);
            let radius_mm = explicit_radius.or_else(|| {
                is_fillet_feature(feature_type, owner_feature)
                    .then_some(dim_mm)
                    .flatten()
            });
            let chamfer_mm = is_chamfer_feature(feature_type, owner_feature)
                .then_some(dim_mm)
                .flatten();

            let has_structured_meta = !owner_feature.trim().is_empty()
                || !owner_body.trim().is_empty()
                || radius_mm.is_some()
                || chamfer_mm.is_some()
                || !is_generic_sw_entity_name(entity_name);
            if has_structured_meta {
                return format_refined_topology_display_name(
                    item.select_type_id,
                    entity_name,
                    owner_feature,
                    feature_type,
                    owner_body,
                    radius_mm,
                    chamfer_mm,
                );
            }
            let cleaned_existing = clean_solidworks_feature_name(&item.display_name);
            if !is_generic_sw_entity_name(&cleaned_existing) {
                return cleaned_existing;
            }
            format_refined_topology_display_name(
                item.select_type_id,
                entity_name,
                owner_feature,
                feature_type,
                owner_body,
                radius_mm,
                chamfer_mm,
            )
        }
        SwTargetFamily::FeatureOrRef => {
            let feat_name = d
                .get("feature_name")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&item.display_name);
            let feat_type = d.get("feature_type").and_then(Value::as_str).unwrap_or("");
            let clean = clean_solidworks_feature_name(feat_name);
            if !clean.is_empty() {
                if is_fillet_feature(feat_type, &clean) {
                    if let Some(r) = first_positive_mm_dimension(d) {
                        return format!("{clean} R{}", format_compact_mm(r));
                    }
                }
                if is_chamfer_feature(feat_type, &clean) {
                    if let Some(c) = first_positive_mm_dimension(d) {
                        return format!("{clean} C{}", format_compact_mm(c));
                    }
                }
                return clean;
            }
            item.select_type_name.clone()
        }
        SwTargetFamily::SketchEntity => {
            let sketch = d.get("sketch_name").and_then(Value::as_str).unwrap_or("");
            let seg_type = d.get("segment_type").and_then(Value::as_str).unwrap_or("");
            let is_constr = d
                .get("is_construction")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let kind_zh = match seg_type {
                "Line" if is_constr => "构造线",
                "Line" => "直线",
                "Circle" => "圆",
                "Arc" => "圆弧",
                "Ellipse" => "椭圆",
                "Spline" => "样条曲线",
                "Point" => "草图点",
                "Text" => "草图文字",
                "Region" | "Contour" => "草图轮廓",
                _ => "",
            };
            let radius_mm = d
                .get("radius_mm")
                .and_then(Value::as_f64)
                .filter(|r| r.is_finite() && *r > 0.0);
            let length_mm = d
                .get("length_mm")
                .and_then(Value::as_f64)
                .filter(|l| l.is_finite() && *l > 0.0);
            let suffix = if matches!(seg_type, "Circle" | "Arc") {
                if let Some(r) = radius_mm {
                    format!(" R{}", format_compact_mm(r))
                } else {
                    String::new()
                }
            } else if seg_type == "Line" {
                if let Some(l) = length_mm {
                    format!(" {}", format_compact_mm(l))
                } else {
                    String::new()
                }
            } else {
                String::new()
            };
            if !sketch.trim().is_empty() && !kind_zh.is_empty() {
                return format!("{}·{kind_zh}{suffix}", sketch.trim());
            }
            if !kind_zh.is_empty() {
                return format!("{kind_zh}{suffix}");
            }
            let cleaned = clean_solidworks_feature_name(&item.display_name);
            if !cleaned.is_empty() {
                cleaned
            } else {
                item.select_type_name.clone()
            }
        }
        _ => {
            let cleaned = clean_solidworks_feature_name(&item.display_name);
            if !cleaned.is_empty() {
                cleaned
            } else {
                item.select_type_name.clone()
            }
        }
    }
}

static ADAPTIVE_PROFILER: OnceLock<Mutex<SwAdaptiveProfiler>> = OnceLock::new();

fn adaptive_profiler() -> &'static Mutex<SwAdaptiveProfiler> {
    ADAPTIVE_PROFILER.get_or_init(|| Mutex::new(SwAdaptiveProfiler::new(SPEC_TARGET_SLA_MS)))
}

use crate::win32_util::to_wide as to_wide_null;

fn round_dec(v: f64, places: i32) -> f64 {
    if !v.is_finite() {
        return 0.0;
    }
    let f = 10f64.powi(places);
    (v * f).round() / f
}

fn is_com_busy_hresult(code: i32) -> bool {
    code == RPC_E_CALL_REJECTED_CODE || code == RPC_E_SERVERCALL_RETRYLATER_CODE
}

fn safearray_1d_len(dims: u32, lbound: i32, ubound: i32) -> Option<usize> {
    if dims != 1 {
        return None;
    }
    if ubound < lbound {
        return Some(0);
    }
    let span = i64::from(ubound) - i64::from(lbound) + 1;
    usize::try_from(span).ok()
}

unsafe fn checked_slice<'a, T>(data: *const std::ffi::c_void, len: usize) -> Option<&'a [T]> {
    if len == 0 {
        return Some(&[]);
    }
    if data.is_null() {
        return None;
    }
    let ptr = data as *const T;
    if !ptr.is_aligned() {
        return None;
    }
    len.checked_mul(std::mem::size_of::<T>())
        .filter(|&bytes| bytes <= isize::MAX as usize)?;
    Some(std::slice::from_raw_parts(ptr, len))
}

struct SafeArrayView {
    psa: *mut SAFEARRAY,
    elem_vt: VARENUM,
    data: *const std::ffi::c_void,
    len: usize,
    locked: bool,
}

impl SafeArrayView {
    unsafe fn lock_1d(psa: *mut SAFEARRAY) -> Option<Self> {
        if psa.is_null() {
            return None;
        }
        let dims = SafeArrayGetDim(psa);
        if dims != 1 {
            return None;
        }
        let lbound = SafeArrayGetLBound(psa, 1).ok()?;
        let ubound = SafeArrayGetUBound(psa, 1).ok()?;
        let len = safearray_1d_len(dims, lbound, ubound)?;
        if len == 0 {
            return Some(Self {
                psa,
                elem_vt: VARENUM(0),
                data: std::ptr::null(),
                len: 0,
                locked: false,
            });
        }
        let elem_vt = SafeArrayGetVartype(psa).ok()?;
        let mut data: *mut std::ffi::c_void = std::ptr::null_mut();
        SafeArrayAccessData(psa, &mut data).ok()?;
        let view = Self {
            psa,
            elem_vt,
            data: data as *const std::ffi::c_void,
            len,
            locked: true,
        };
        if view.data.is_null() {
            return None;
        }
        Some(view)
    }

    unsafe fn as_slice<T>(&self) -> Option<&[T]> {
        checked_slice::<T>(self.data, self.len)
    }
}

impl Drop for SafeArrayView {
    fn drop(&mut self) {
        if self.locked {
            unsafe {
                let _ = SafeArrayUnaccessData(self.psa);
            }
        }
    }
}

/// RAII wrapper ensuring Win32 `VARIANT` (including `BSTR`, `IDispatch`, `SAFEARRAY`) is always
/// cleared on drop.
struct VariantGuard(VARIANT);

impl VariantGuard {
    fn empty() -> Self {
        Self(VARIANT::default())
    }

    fn from_i32(v: i32) -> Self {
        Self(VARIANT {
            Anonymous: VARIANT_0 {
                Anonymous: ManuallyDrop::new(VARIANT_0_0 {
                    vt: VT_I4,
                    wReserved1: 0,
                    wReserved2: 0,
                    wReserved3: 0,
                    Anonymous: VARIANT_0_0_0 { lVal: v },
                }),
            },
        })
    }

    fn from_f64(v: f64) -> Self {
        Self(VARIANT {
            Anonymous: VARIANT_0 {
                Anonymous: ManuallyDrop::new(VARIANT_0_0 {
                    vt: VT_R8,
                    wReserved1: 0,
                    wReserved2: 0,
                    wReserved3: 0,
                    Anonymous: VARIANT_0_0_0 { dblVal: v },
                }),
            },
        })
    }

    fn from_bool(v: bool) -> Self {
        Self(VARIANT {
            Anonymous: VARIANT_0 {
                Anonymous: ManuallyDrop::new(VARIANT_0_0 {
                    vt: VT_BOOL,
                    wReserved1: 0,
                    wReserved2: 0,
                    wReserved3: 0,
                    Anonymous: VARIANT_0_0_0 {
                        boolVal: if v { VARIANT_TRUE } else { VARIANT_FALSE },
                    },
                }),
            },
        })
    }

    fn from_str(s: &str) -> Self {
        let bstr = BSTR::from(s);
        Self(VARIANT {
            Anonymous: VARIANT_0 {
                Anonymous: ManuallyDrop::new(VARIANT_0_0 {
                    vt: VT_BSTR,
                    wReserved1: 0,
                    wReserved2: 0,
                    wReserved3: 0,
                    Anonymous: VARIANT_0_0_0 {
                        bstrVal: ManuallyDrop::new(bstr),
                    },
                }),
            },
        })
    }

    fn from_dispatch(disp: &IDispatch) -> Self {
        Self(VARIANT {
            Anonymous: VARIANT_0 {
                Anonymous: ManuallyDrop::new(VARIANT_0_0 {
                    vt: VT_DISPATCH,
                    wReserved1: 0,
                    wReserved2: 0,
                    wReserved3: 0,
                    Anonymous: VARIANT_0_0_0 {
                        pdispVal: ManuallyDrop::new(Some(disp.clone())),
                    },
                }),
            },
        })
    }

    /// Creates a `VT_VARIANT | VT_BYREF` pointer pointing to a caller-owned `VARIANT` slot
    /// (used for COM `[out]` parameters such as `GetWhatsWrong` and `GetAll3`).
    /// Note: `VariantClear` is a no-op on `VT_BYREF`, so dropping this guard never frees the target.
    fn byref_variant(slot: &mut VARIANT) -> Self {
        Self(VARIANT {
            Anonymous: VARIANT_0 {
                Anonymous: ManuallyDrop::new(VARIANT_0_0 {
                    vt: VARENUM(VT_VARIANT.0 | VT_BYREF.0),
                    wReserved1: 0,
                    wReserved2: 0,
                    wReserved3: 0,
                    Anonymous: VARIANT_0_0_0 {
                        pvarVal: slot as *mut VARIANT,
                    },
                }),
            },
        })
    }

    fn byref_bool(slot: &mut VARIANT_BOOL) -> Self {
        Self(VARIANT {
            Anonymous: VARIANT_0 {
                Anonymous: ManuallyDrop::new(VARIANT_0_0 {
                    vt: VARENUM(VT_BOOL.0 | VT_BYREF.0),
                    wReserved1: 0,
                    wReserved2: 0,
                    wReserved3: 0,
                    Anonymous: VARIANT_0_0_0 {
                        pboolVal: slot as *mut VARIANT_BOOL,
                    },
                }),
            },
        })
    }

    fn as_string(&self) -> Option<String> {
        unsafe {
            let v = &*self.0.Anonymous.Anonymous;
            match v.vt {
                x if x == VT_BSTR => Some(v.Anonymous.bstrVal.to_string()),
                x if x.0 == (VT_BSTR.0 | VT_BYREF.0) && !v.Anonymous.pbstrVal.is_null() => {
                    Some((*v.Anonymous.pbstrVal).to_string())
                }
                x if x == VT_I4 => Some(v.Anonymous.lVal.to_string()),
                x if x == VT_I2 => Some(v.Anonymous.iVal.to_string()),
                x if x == VT_R8 => Some(v.Anonymous.dblVal.to_string()),
                x if x == VT_BOOL => Some((v.Anonymous.boolVal.0 != 0).to_string()),
                _ => None,
            }
        }
    }

    fn as_i32(&self) -> Option<i32> {
        unsafe {
            let v = &*self.0.Anonymous.Anonymous;
            match v.vt {
                x if x == VT_I4 => Some(v.Anonymous.lVal),
                x if x == VT_I2 => Some(v.Anonymous.iVal as i32),
                x if x == VT_I8 => Some(v.Anonymous.llVal as i32),
                x if x == VT_UI1 => Some(v.Anonymous.bVal as i32),
                x if x == VT_UI2 => Some(v.Anonymous.uiVal as i32),
                x if x == VT_UI4 => Some(v.Anonymous.ulVal as i32),
                x if x == VT_R8 => Some(v.Anonymous.dblVal as i32),
                x if x == VT_BOOL => Some(if v.Anonymous.boolVal.0 != 0 { 1 } else { 0 }),
                _ => None,
            }
        }
    }

    fn as_i64(&self) -> Option<i64> {
        unsafe {
            let v = &*self.0.Anonymous.Anonymous;
            match v.vt {
                x if x == VT_I8 => Some(v.Anonymous.llVal),
                x if x == VT_UI8 => Some(v.Anonymous.ullVal as i64),
                x if x == VT_I4 => Some((v.Anonymous.lVal as u32) as i64),
                x if x == VT_UI4 => Some(v.Anonymous.ulVal as i64),
                x if x == VT_I2 => Some(v.Anonymous.iVal as i64),
                x if x == VT_R8 => Some(v.Anonymous.dblVal as i64),
                _ => None,
            }
        }
    }

    fn as_f64(&self) -> Option<f64> {
        unsafe {
            let v = &*self.0.Anonymous.Anonymous;
            match v.vt {
                x if x == VT_R8 => Some(v.Anonymous.dblVal),
                x if x == VT_R4 => Some(v.Anonymous.fltVal as f64),
                x if x == VT_I4 => Some(v.Anonymous.lVal as f64),
                x if x == VT_I2 => Some(v.Anonymous.iVal as f64),
                x if x == VT_I8 => Some(v.Anonymous.llVal as f64),
                _ => None,
            }
        }
    }

    fn as_bool(&self) -> Option<bool> {
        unsafe {
            let v = &*self.0.Anonymous.Anonymous;
            match v.vt {
                x if x == VT_BOOL => Some(v.Anonymous.boolVal.0 != 0),
                x if x == VT_I4 => Some(v.Anonymous.lVal != 0),
                x if x == VT_I2 => Some(v.Anonymous.iVal != 0),
                _ => None,
            }
        }
    }

    fn as_dispatch(&self) -> Option<DispObj> {
        unsafe {
            let v = &*self.0.Anonymous.Anonymous;
            if v.vt == VT_DISPATCH {
                let d: Option<IDispatch> = (*v.Anonymous.pdispVal).clone();
                d.map(DispObj)
            } else if v.vt == VT_UNKNOWN {
                let unk: Option<IUnknown> = (*v.Anonymous.punkVal).clone();
                unk.and_then(|u| u.cast::<IDispatch>().ok()).map(DispObj)
            } else {
                None
            }
        }
    }

    fn safearray_ptr(&self) -> Option<*mut SAFEARRAY> {
        unsafe {
            let v = &*self.0.Anonymous.Anonymous;
            if (v.vt.0 & VT_ARRAY.0) == 0 {
                return None;
            }
            let psa = if (v.vt.0 & VT_BYREF.0) != 0 {
                if v.Anonymous.pparray.is_null() {
                    return None;
                }
                *v.Anonymous.pparray
            } else {
                v.Anonymous.parray
            };
            if psa.is_null() {
                None
            } else {
                Some(psa)
            }
        }
    }

    fn as_bytes(&self) -> Option<Vec<u8>> {
        let psa = self.safearray_ptr()?;
        unsafe {
            let view = SafeArrayView::lock_1d(psa)?;
            if view.len == 0 {
                return Some(Vec::new());
            }
            if view.elem_vt == VT_UI1 {
                Some(view.as_slice::<u8>()?.to_vec())
            } else if view.elem_vt == VT_VARIANT {
                let slice = view.as_slice::<VARIANT>()?;
                let mut bytes = Vec::with_capacity(view.len);
                for item in slice {
                    let iv = &*item.Anonymous.Anonymous;
                    if iv.vt == VT_UI1 {
                        bytes.push(iv.Anonymous.bVal);
                    } else if iv.vt == VT_I4 {
                        bytes.push((iv.Anonymous.lVal & 0xFF) as u8);
                    } else if iv.vt == VT_I2 {
                        bytes.push((iv.Anonymous.iVal & 0xFF) as u8);
                    }
                }
                Some(bytes)
            } else {
                None
            }
        }
    }

    fn as_f64_vec(&self) -> Option<Vec<f64>> {
        let psa = self.safearray_ptr()?;
        unsafe {
            let view = SafeArrayView::lock_1d(psa)?;
            if view.len == 0 {
                return Some(Vec::new());
            }
            if view.elem_vt == VT_R8 {
                Some(view.as_slice::<f64>()?.to_vec())
            } else if view.elem_vt == VT_R4 {
                Some(view.as_slice::<f32>()?.iter().map(|&x| x as f64).collect())
            } else if view.elem_vt == VT_VARIANT {
                let slice = view.as_slice::<VARIANT>()?;
                let mut vals = Vec::with_capacity(view.len);
                for item in slice {
                    let iv = &*item.Anonymous.Anonymous;
                    let v = match iv.vt {
                        x if x == VT_R8 => iv.Anonymous.dblVal,
                        x if x == VT_R4 => iv.Anonymous.fltVal as f64,
                        x if x == VT_I4 => iv.Anonymous.lVal as f64,
                        x if x == VT_I2 => iv.Anonymous.iVal as f64,
                        _ => continue,
                    };
                    vals.push(v);
                }
                Some(vals)
            } else {
                None
            }
        }
    }

    fn as_bool_vec(&self) -> Option<Vec<bool>> {
        let psa = self.safearray_ptr()?;
        unsafe {
            let view = SafeArrayView::lock_1d(psa)?;
            if view.len == 0 {
                return Some(Vec::new());
            }
            if view.elem_vt == VT_BOOL {
                Some(view.as_slice::<VARIANT_BOOL>()?.iter().map(|b| b.0 != 0).collect())
            } else if view.elem_vt == VT_VARIANT {
                let slice = view.as_slice::<VARIANT>()?;
                let mut vals = Vec::with_capacity(view.len);
                for item in slice {
                    let iv = &*item.Anonymous.Anonymous;
                    let b = match iv.vt {
                        x if x == VT_BOOL => iv.Anonymous.boolVal.0 != 0,
                        x if x == VT_I4 => iv.Anonymous.lVal != 0,
                        _ => false,
                    };
                    vals.push(b);
                }
                Some(vals)
            } else {
                None
            }
        }
    }

    fn as_string_vec(&self) -> Option<Vec<String>> {
        let psa = self.safearray_ptr()?;
        unsafe {
            let view = SafeArrayView::lock_1d(psa)?;
            if view.len == 0 {
                return Some(Vec::new());
            }
            if view.elem_vt == VT_BSTR {
                Some(view.as_slice::<BSTR>()?.iter().map(|b| b.to_string()).collect())
            } else if view.elem_vt == VT_VARIANT {
                let slice = view.as_slice::<VARIANT>()?;
                let mut vals = Vec::with_capacity(view.len);
                for item in slice {
                    let iv = &*item.Anonymous.Anonymous;
                    if iv.vt == VT_BSTR {
                        vals.push(iv.Anonymous.bstrVal.to_string());
                    } else if iv.vt == VT_I4 {
                        vals.push(iv.Anonymous.lVal.to_string());
                    } else if iv.vt == VT_R8 {
                        vals.push(iv.Anonymous.dblVal.to_string());
                    }
                }
                Some(vals)
            } else {
                None
            }
        }
    }

    fn as_dispatch_vec(&self) -> Option<Vec<DispObj>> {
        let psa = self.safearray_ptr()?;
        unsafe {
            let view = SafeArrayView::lock_1d(psa)?;
            if view.len == 0 {
                return Some(Vec::new());
            }
            if view.elem_vt == VT_DISPATCH {
                let slice = view.as_slice::<Option<IDispatch>>()?;
                Some(slice.iter().filter_map(|d| d.clone().map(DispObj)).collect())
            } else if view.elem_vt == VT_UNKNOWN {
                let slice = view.as_slice::<Option<IUnknown>>()?;
                Some(
                    slice
                        .iter()
                        .filter_map(|u| u.as_ref().and_then(|x| x.cast::<IDispatch>().ok()).map(DispObj))
                        .collect(),
                )
            } else if view.elem_vt == VT_VARIANT {
                let slice = view.as_slice::<VARIANT>()?;
                let mut vals = Vec::with_capacity(view.len);
                for item in slice {
                    let iv = &*item.Anonymous.Anonymous;
                    if iv.vt == VT_DISPATCH {
                        if let Some(d) = (*iv.Anonymous.pdispVal).clone() {
                            vals.push(DispObj(d));
                        }
                    } else if iv.vt == VT_UNKNOWN {
                        if let Some(u) = (*iv.Anonymous.punkVal).clone() {
                            if let Ok(d) = u.cast::<IDispatch>() {
                                vals.push(DispObj(d));
                            }
                        }
                    }
                }
                Some(vals)
            } else {
                None
            }
        }
    }
}

impl Drop for VariantGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = VariantClear(&mut self.0);
        }
    }
}

#[derive(Clone)]
struct DispObj(IDispatch);

enum ComCallErr {
    Busy,
    Failed,
}

impl DispObj {
    fn disp_id(&self, name: &str) -> Result<i32, ComCallErr> {
        let wide = to_wide_null(name);
        let names = [PCWSTR(wide.as_ptr())];
        let mut id = 0i32;
        unsafe {
            match self
                .0
                .GetIDsOfNames(&GUID::zeroed(), names.as_ptr(), 1, 0x0409, &mut id)
            {
                Ok(()) => Ok(id),
                Err(e) => {
                    if is_com_busy_hresult(e.code().0) {
                        Err(ComCallErr::Busy)
                    } else {
                        Err(ComCallErr::Failed)
                    }
                }
            }
        }
    }

    fn invoke_raw(
        &self,
        name: &str,
        flags: DISPATCH_FLAGS,
        mut args_in_natural_order: Vec<VariantGuard>,
    ) -> Result<VariantGuard, ComCallErr> {
        let id = self.disp_id(name)?;
        // COM IDispatch::Invoke requires arguments in REVERSE order (last arg at index 0).
        // Use `ManuallyDrop<VARIANT>` so the `Vec` heap allocation frees normally without
        // double-dropping the shallow-copied `VARIANT`s owned by `args_in_natural_order`!
        args_in_natural_order.reverse();
        let mut raw_args: Vec<std::mem::ManuallyDrop<VARIANT>> = args_in_natural_order
            .iter()
            .map(|g| std::mem::ManuallyDrop::new(unsafe { std::ptr::read(&g.0) }))
            .collect();
        let params = DISPPARAMS {
            rgvarg: if raw_args.is_empty() {
                std::ptr::null_mut()
            } else {
                raw_args.as_mut_ptr() as *mut VARIANT
            },
            rgdispidNamedArgs: std::ptr::null_mut(),
            cArgs: raw_args.len() as u32,
            cNamedArgs: 0,
        };
        let mut result = VariantGuard::empty();
        let mut excep = EXCEPINFO::default();
        let mut arg_err = 0u32;
        let hr = unsafe {
            self.0.Invoke(
                id,
                &GUID::zeroed(),
                0x0409,
                flags,
                &params,
                Some(&mut result.0),
                Some(&mut excep),
                Some(&mut arg_err),
            )
        };
        drop(raw_args);
        match hr {
            Ok(()) => Ok(result),
            Err(e) => {
                if is_com_busy_hresult(e.code().0) {
                    Err(ComCallErr::Busy)
                } else {
                    Err(ComCallErr::Failed)
                }
            }
        }
    }

    fn get(&self, prop: &str) -> Result<VariantGuard, ComCallErr> {
        self.invoke_raw(prop, DISPATCH_PROPERTYGET | DISPATCH_METHOD, Vec::new())
    }

    fn get_with(&self, prop: &str, args: Vec<VariantGuard>) -> Result<VariantGuard, ComCallErr> {
        self.invoke_raw(prop, DISPATCH_PROPERTYGET | DISPATCH_METHOD, args)
    }

    fn call(&self, method: &str, args: Vec<VariantGuard>) -> Result<VariantGuard, ComCallErr> {
        self.invoke_raw(method, DISPATCH_METHOD, args)
    }

    fn call_with_busy_retry(
        &self,
        method: &str,
        make_args: impl Fn() -> Vec<VariantGuard>,
        hard_deadline: Instant,
    ) -> Result<VariantGuard, ComCallErr> {
        let mut attempts = 0u32;
        loop {
            match self.call(method, make_args()) {
                Ok(v) => return Ok(v),
                Err(ComCallErr::Busy)
                    if attempts < SPEC_BUSY_MAX_RETRIES
                        && Instant::now() + Duration::from_millis(SPEC_BUSY_RETRY_DELAY_MS)
                            < hard_deadline =>
                {
                    attempts += 1;
                    std::thread::sleep(Duration::from_millis(SPEC_BUSY_RETRY_DELAY_MS));
                }
                Err(e) => return Err(e),
            }
        }
    }

    fn get_str(&self, prop: &str) -> String {
        self.get(prop)
            .ok()
            .and_then(|v| v.as_string())
            .unwrap_or_default()
    }

    fn get_i32(&self, prop: &str) -> Option<i32> {
        self.get(prop).ok().and_then(|v| v.as_i32())
    }

    fn get_f64(&self, prop: &str) -> Option<f64> {
        self.get(prop).ok().and_then(|v| v.as_f64())
    }

    fn get_bool(&self, prop: &str) -> Option<bool> {
        self.get(prop).ok().and_then(|v| v.as_bool())
    }

    fn get_disp(&self, prop: &str) -> Option<DispObj> {
        self.get(prop).ok().and_then(|v| v.as_dispatch())
    }

    fn com_type_name(&self) -> Option<String> {
        unsafe {
            let ti = self.0.GetTypeInfo(0, 0x0409).ok()?;
            let mut bstr_name = BSTR::new();
            ti.GetDocumentation(-1, Some(&mut bstr_name), None, std::ptr::null_mut(), None)
                .ok()?;
            let s = bstr_name.to_string();
            if s.trim().is_empty() {
                None
            } else {
                Some(s)
            }
        }
    }
}

fn connect_active_solidworks() -> Result<DispObj, ComCallErr> {
    let prog_id = to_wide_null("SldWorks.Application");
    let clsid = unsafe { CLSIDFromProgID(PCWSTR(prog_id.as_ptr())) }.map_err(|_| ComCallErr::Failed)?;
    let mut unk: Option<IUnknown> = None;
    unsafe {
        if let Err(e) = GetActiveObject(&clsid, None, &mut unk) {
            if is_com_busy_hresult(e.code().0) {
                return Err(ComCallErr::Busy);
            }
            return Err(ComCallErr::Failed);
        }
    }
    let unk = unk.ok_or(ComCallErr::Failed)?;
    let disp: IDispatch = unk.cast().map_err(|_| ComCallErr::Failed)?;
    Ok(DispObj(disp))
}

/// Serializes active SolidWorks COM STA threads so a slow/timed-out probe can NEVER overlap with
/// a newly spawned probe hammering SolidWorks's single-threaded STA message pump concurrently.
static SW_COM_INFLIGHT: AtomicBool = AtomicBool::new(false);

struct SwComInflightGuard;
impl Drop for SwComInflightGuard {
    fn drop(&mut self) {
        SW_COM_INFLIGHT.store(false, Ordering::Release);
    }
}

/// Runs the native SolidWorks COM probe on a dedicated STA thread with strict hard timeout
/// (`SPEC_HARD_TIMEOUT_MS = 1500ms` for read-only Mode A; `SPEC_INTERACTIVE_TIMEOUT_MS = 3500ms`
/// for interactive ray/tree picks) and FR-4 `RPC_E_CALL_REJECTED` 1-retry (150ms) guard.
pub fn probe_solidworks_in_medium(
    screen_pos: Option<(i32, i32)>,
    pick_mode: SwPickMode,
    timeout_ms: u64,
) -> SwProbeOutcome {
    let max_cap = match pick_mode {
        SwPickMode::CurrentSelectionOnly => SPEC_HARD_TIMEOUT_MS,
        SwPickMode::ViewportRayOnly | SwPickMode::FeatureTreeClick | SwPickMode::Auto => {
            SPEC_INTERACTIVE_TIMEOUT_MS
        }
    };
    let effective_timeout = if timeout_ms == 0 {
        max_cap
    } else {
        timeout_ms.min(max_cap)
    };

    // If a prior timed-out STA probe is still unwinding inside SolidWorks COM, wait briefly for it
    // to finish rather than launching a second competing STA thread onto the same COM apartment.
    let drain_deadline =
        Instant::now() + Duration::from_millis((effective_timeout / 4).clamp(150, 450));
    while SW_COM_INFLIGHT
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        if Instant::now() >= drain_deadline {
            log::warn!(
                "SolidWorks native COM probe skipped: prior STA probe still in flight; reporting Busy"
            );
            return SwProbeOutcome::Busy;
        }
        std::thread::sleep(Duration::from_millis(20));
    }

    let (tx, rx) = mpsc::channel::<SwProbeOutcome>();

    let spawn_res = std::thread::Builder::new()
        .name("atp-sw-com-sta".to_string())
        .spawn(move || {
            let _guard = SwComInflightGuard;
            let outcome = run_sta_probe_with_retry(screen_pos, pick_mode, effective_timeout);
            let _ = tx.send(outcome);
        });

    if spawn_res.is_err() {
        SW_COM_INFLIGHT.store(false, Ordering::Release);
        return SwProbeOutcome::Unavailable;
    }

    match rx.recv_timeout(Duration::from_millis(effective_timeout)) {
        Ok(outcome) => outcome,
        Err(_) => {
            log::warn!(
                "SolidWorks native COM probe exceeded hard timeout ({effective_timeout}ms); degrading safely"
            );
            SwProbeOutcome::TimedOut
        }
    }
}

fn run_sta_probe_with_retry(
    screen_pos: Option<(i32, i32)>,
    pick_mode: SwPickMode,
    timeout_ms: u64,
) -> SwProbeOutcome {
    let started = Instant::now();
    let hard_deadline = started + Duration::from_millis(timeout_ms);

    let com_inited = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() };

    let mut attempt = 0u32;
    let outcome = loop {
        match run_single_probe_attempt(screen_pos, pick_mode, started, hard_deadline) {
            Ok(Some(payload)) => break SwProbeOutcome::Ok(payload),
            Ok(None) => break SwProbeOutcome::Unavailable,
            Err(ComCallErr::Busy) => {
                if attempt < SPEC_BUSY_MAX_RETRIES
                    && Instant::now() + Duration::from_millis(SPEC_BUSY_RETRY_DELAY_MS) < hard_deadline
                {
                    attempt += 1;
                    std::thread::sleep(Duration::from_millis(SPEC_BUSY_RETRY_DELAY_MS));
                    continue;
                }
                break SwProbeOutcome::Busy;
            }
            Err(ComCallErr::Failed) => break SwProbeOutcome::Unavailable,
        }
    };

    if com_inited {
        unsafe {
            CoUninitialize();
        }
    }
    outcome
}

fn run_single_probe_attempt(
    screen_pos: Option<(i32, i32)>,
    requested_mode: SwPickMode,
    started: Instant,
    hard_deadline: Instant,
) -> Result<Option<SwTargetV2Payload>, ComCallErr> {
    let sw = connect_active_solidworks()?;
    let doc_var = sw.get("ActiveDoc")?;
    let Some(doc) = doc_var.as_dispatch() else {
        return Ok(None);
    };

    let doc_title = doc.get_str("GetTitle");
    let doc_path = doc.get_str("GetPathName");
    let doc_type_num = doc.get_i32("GetType").unwrap_or(0);
    let doc_type = match doc_type_num {
        1 => "Part",
        2 => "Assembly",
        3 => "Drawing",
        _ => "Unknown",
    }
    .to_string();

    let doc_key = if !doc_path.is_empty() {
        doc_path.clone()
    } else {
        doc_title.clone()
    };

    let skip_flags = adaptive_profiler()
        .lock()
        .ok()
        .map(|mut p| p.begin_doc(&doc_key))
        .unwrap_or_default();

    let sm_var = doc.get("SelectionManager")?;
    let sm = sm_var.as_dispatch().ok_or(ComCallErr::Failed)?;
    let ext = doc.get_disp("Extension");

    // Capture `IModelView` client geometry + `IModelView::Transform` once for both near-edge
    // `SelectByRay` tolerance calibration and 3D edge curve screen projection (`EdgeChain3D`).
    let active_viewport = if doc_type_num != 3 {
        capture_active_viewport_projection(&doc, screen_pos)
    } else {
        None
    };

    let mut sel_start = 1i32;
    let mut sel_end = 0i32;
    let mut pick_mode = String::new();
    let mut direct_targets: Vec<SwTargetV2Item> = Vec::new();

    // Keep a 450ms safety cushion before `hard_deadline` for optional metadata stages so a slow
    // `GetBox(0)` / `CustomPropertyManager` / `GetWhatsWrong` call can NEVER cause an already-picked
    // face or feature to blow the outer `recv_timeout` and degrade to `TimedOut`!
    let metadata_deadline = hard_deadline
        .checked_sub(Duration::from_millis(450))
        .unwrap_or(started);

    // -------------------------------------------------------------------------
    // Equation Manager (lazy: count is O(1); map scanned only if targets need it)
    // -------------------------------------------------------------------------
    let eq_mgr = if Instant::now() < metadata_deadline {
        doc.get_disp("GetEquationMgr")
    } else {
        None
    };
    let eq_count = eq_mgr
        .as_ref()
        .and_then(|em| em.get_i32("GetCount"))
        .unwrap_or(0)
        .max(0) as usize;

    let mut eq_map_cache: Option<HashMap<String, String>> = None;
    let mut eq_elapsed_ms = 0u64;

    let active_sketch_disp = if doc_type_num != 3 {
        doc.get_disp("SketchManager")
            .and_then(|sm_disp| sm_disp.get_disp("ActiveSketch"))
    } else {
        None
    };

    match requested_mode {
        SwPickMode::CurrentSelectionOnly => {
            sel_end = sm
                .call("GetSelectedObjectCount2", vec![VariantGuard::from_i32(-1)])?
                .as_i32()
                .unwrap_or(0);
            if sel_end > 0 {
                pick_mode = "current_selection".to_string();
            }
        }
        SwPickMode::ViewportRayOnly => {
            // Explicitly ray-pick the entity under cursor (px, py) without returning stale pre-selection.
            // When editing a sketch (`ActiveSketch != null`), `SelectByRay` ignores sketch entities by
            // SolidWorks API design — run read-only COM projection hit-testing on sketch Points /
            // Dimensions / Segments first, then underlying 3D `SelectByRay`, then closed SketchRegion!
            if doc_type_num != 3 {
                if let (Some((px, py)), Some(ref ext_disp), Some((ref view_disp, ref vp))) =
                    (screen_pos, &ext, &active_viewport)
                {
                    let mut sketch_chains: Vec<Vec<(f32, f32)>> = Vec::new();
                    if let Some(ref sk_disp) = active_sketch_disp {
                        let (sk_hit, chains) = try_pick_sketch_direct_entities(
                            &doc,
                            sk_disp,
                            vp,
                            ext_disp,
                            eq_mgr.as_ref(),
                            eq_count,
                            &mut eq_map_cache,
                            &mut eq_elapsed_ms,
                            px,
                            py,
                            metadata_deadline,
                        );
                        sketch_chains = chains;
                        if let Some(item) = sk_hit {
                            direct_targets.push(item);
                            pick_mode = "sketch_pick".to_string();
                        }
                    }

                    if direct_targets.is_empty() {
                        let prev_count = sm
                            .call("GetSelectedObjectCount2", vec![VariantGuard::from_i32(-1)])?
                            .as_i32()
                            .unwrap_or(0)
                            .max(0);
                        let mut prev_keys = std::collections::HashSet::new();
                        let mut prev_order = Vec::new();
                        for idx in 1..=prev_count.min(SPEC_MAX_TARGETS as i32) {
                            if let Some(k) = snapshot_selection_item_key(&sm, ext_disp, idx) {
                                prev_keys.insert(k.clone());
                                prev_order.push(k);
                            }
                        }

                        if try_viewport_ray_pick(
                            view_disp,
                            vp,
                            ext_disp,
                            &sm,
                            px,
                            py,
                            hard_deadline,
                        )? {
                            let new_count = sm
                                .call("GetSelectedObjectCount2", vec![VariantGuard::from_i32(-1)])?
                                .as_i32()
                                .unwrap_or(0)
                                .max(0);
                            let mut added_idx = None;
                            let mut after_keys = Vec::new();
                            for idx in 1..=new_count.min(SPEC_MAX_TARGETS as i32) {
                                if let Some(k) = snapshot_selection_item_key(&sm, ext_disp, idx) {
                                    if !prev_keys.contains(&k) && added_idx.is_none() {
                                        added_idx = Some(idx);
                                    }
                                    after_keys.push((idx, k));
                                }
                            }

                            if let Some(idx) = added_idx {
                                sel_start = idx;
                                sel_end = idx;
                                pick_mode = "viewport_ray".to_string();
                            } else if new_count > prev_count && new_count > 0 {
                                sel_start = new_count;
                                sel_end = new_count;
                                pick_mode = "viewport_ray".to_string();
                            } else if new_count == 1 && prev_count <= 1 {
                                sel_start = 1;
                                sel_end = 1;
                                pick_mode = "viewport_ray".to_string();
                            } else if new_count < prev_count {
                                // Physical Ctrl toggled off an already-selected entity in SolidWorks.
                                // Re-select nothing wrong; leave targets empty so we never mis-pick a leftover item.
                                log::info!(
                                    "SolidWorks ViewportRayOnly: clicked already-selected entity (toggled {prev_count} -> {new_count}); skipping leftover items"
                                );
                            } else if !after_keys.is_empty() && prev_order.is_empty() {
                                sel_start = 1;
                                sel_end = 1;
                                pick_mode = "viewport_ray".to_string();
                            }
                        }
                    }

                    if direct_targets.is_empty() && pick_mode.is_empty() {
                        if let Some(ref sk_disp) = active_sketch_disp {
                            if let Some(region_item) =
                                try_build_sketch_region_item(sk_disp, &sketch_chains, px, py)
                            {
                                direct_targets.push(region_item);
                                pick_mode = "sketch_pick".to_string();
                            }
                        }
                    }
                }
            }
        }
        SwPickMode::FeatureTreeClick => {
            // Forward click to FeatureManager Tree node so clicking a new feature during Pen mode
            // selects and appends THAT exact feature instead of repeating the old selection.
            if let Some((px, py)) = screen_pos {
                if try_feature_tree_click_pick(&doc, &sm, px, py)? {
                    sel_end = sm
                        .call("GetSelectedObjectCount2", vec![VariantGuard::from_i32(-1)])?
                        .as_i32()
                        .unwrap_or(0);
                    if sel_end > 0 {
                        pick_mode = "feature_tree_click".to_string();
                    }
                }
            }
        }
        SwPickMode::Auto => {
            sel_end = sm
                .call("GetSelectedObjectCount2", vec![VariantGuard::from_i32(-1)])?
                .as_i32()
                .unwrap_or(0);
            if sel_end > 0 {
                pick_mode = "current_selection".to_string();
            } else if doc_type_num != 3 {
                if let (Some((px, py)), Some(ref ext_disp), Some((ref view_disp, ref vp))) =
                    (screen_pos, &ext, &active_viewport)
                {
                    let mut sketch_chains: Vec<Vec<(f32, f32)>> = Vec::new();
                    if let Some(ref sk_disp) = active_sketch_disp {
                        let (sk_hit, chains) = try_pick_sketch_direct_entities(
                            &doc,
                            sk_disp,
                            vp,
                            ext_disp,
                            eq_mgr.as_ref(),
                            eq_count,
                            &mut eq_map_cache,
                            &mut eq_elapsed_ms,
                            px,
                            py,
                            metadata_deadline,
                        );
                        sketch_chains = chains;
                        if let Some(item) = sk_hit {
                            direct_targets.push(item);
                            pick_mode = "sketch_pick".to_string();
                        }
                    }

                    if direct_targets.is_empty()
                        && try_viewport_ray_pick(
                            view_disp,
                            vp,
                            ext_disp,
                            &sm,
                            px,
                            py,
                            hard_deadline,
                        )?
                    {
                        sel_end = sm
                            .call("GetSelectedObjectCount2", vec![VariantGuard::from_i32(-1)])?
                            .as_i32()
                            .unwrap_or(0);
                        if sel_end > 0 {
                            pick_mode = "viewport_ray".to_string();
                        }
                    }

                    if direct_targets.is_empty() && pick_mode.is_empty() {
                        if let Some(ref sk_disp) = active_sketch_disp {
                            if let Some(region_item) =
                                try_build_sketch_region_item(sk_disp, &sketch_chains, px, py)
                            {
                                direct_targets.push(region_item);
                                pick_mode = "sketch_pick".to_string();
                            }
                        }
                    }
                }
            }
        }
    }

    if pick_mode.is_empty() {
        pick_mode = "document_only".to_string();
    }

    // -------------------------------------------------------------------------
    // Layer 1 + Layer 2: Universal Envelope + 8 Family Enrichers (max 30 items)
    // -------------------------------------------------------------------------
    let raw_count = if !direct_targets.is_empty() {
        0
    } else if sel_end >= sel_start && sel_start >= 1 {
        (sel_end - sel_start + 1) as usize
    } else {
        0
    };
    let limit = raw_count.min(SPEC_MAX_TARGETS);
    let mut targets = if !direct_targets.is_empty() {
        direct_targets
    } else {
        Vec::with_capacity(limit)
    };

    for offset in 0..limit {
        if Instant::now() >= hard_deadline {
            break;
        }
        let i = sel_start + offset as i32;
        let type_id = sm
            .call(
                "GetSelectedObjectType3",
                vec![VariantGuard::from_i32(i), VariantGuard::from_i32(-1)],
            )
            .ok()
            .and_then(|v| v.as_i32())
            .unwrap_or(0);
        let obj = sm
            .call(
                "GetSelectedObject6",
                vec![VariantGuard::from_i32(i), VariantGuard::from_i32(-1)],
            )
            .ok()
            .and_then(|v| v.as_dispatch());
        let Some(obj) = obj else {
            continue;
        };

        let (select_type_name, family) = sw_select_type_meta(type_id);
        let mark = sm
            .call("GetSelectedObjectMark", vec![VariantGuard::from_i32(i)])
            .ok()
            .and_then(|v| v.as_i32())
            .unwrap_or(0);

        let selection_pt_m = sm
            .call(
                "GetSelectionPoint2",
                vec![VariantGuard::from_i32(i), VariantGuard::from_i32(-1)],
            )
            .ok()
            .and_then(|v| v.as_f64_vec())
            .filter(|pts| pts.len() >= 3 && pts[0..3].iter().all(|v| v.is_finite()))
            .map(|pts| [pts[0], pts[1], pts[2]]);
        let point_mm = selection_pt_m.map(|pts| {
            [
                round_dec(pts[0] * 1000.0, 3),
                round_dec(pts[1] * 1000.0, 3),
                round_dec(pts[2] * 1000.0, 3),
            ]
        });

        let persist_ref_b64 = ext.as_ref().and_then(|e| {
            let bytes = e
                .call("GetPersistReference3", vec![VariantGuard::from_dispatch(&obj.0)])
                .ok()?
                .as_bytes()?;
            if bytes.is_empty() {
                None
            } else {
                Some(base64::engine::general_purpose::STANDARD.encode(bytes))
            }
        });

        let component_chain = extract_component_chain(&sm, i);
        let comp_transform = if doc_type_num == 2 && matches!(family, SwTargetFamily::Topology) {
            extract_component_transform(&sm, i)
        } else {
            None
        };

        // Lazily populate equation map only when a target family can carry dimensions
        let needs_eq = matches!(
            family,
            SwTargetFamily::Topology | SwTargetFamily::FeatureOrRef | SwTargetFamily::Dimension
        );
        if needs_eq
            && eq_count > 0
            && eq_map_cache.is_none()
            && !skip_flags.skip_equations
            && Instant::now() < metadata_deadline
        {
            if let Some(ref em) = eq_mgr {
                let t0 = Instant::now();
                eq_map_cache = Some(read_equation_map(em, eq_count, metadata_deadline));
                eq_elapsed_ms = t0.elapsed().as_millis() as u64;
            }
        }
        let eq_ref = eq_map_cache.as_ref();

        let (display_name, details) = match family {
            SwTargetFamily::Topology => enrich_topology(
                &doc,
                &obj,
                type_id,
                &TopologyEnrichContext {
                    eq_map: eq_ref,
                    viewport: active_viewport.as_ref().map(|(_, vp)| vp),
                    comp_transform: comp_transform.as_ref(),
                    selection_pt_m,
                    click_screen_pt: screen_pos.map(|(x, y)| (x as f32, y as f32)),
                    hard_deadline: metadata_deadline,
                },
            ),
            SwTargetFamily::SketchEntity => enrich_sketch_entity(&obj, type_id),
            SwTargetFamily::FeatureOrRef => {
                enrich_feature_or_ref(&obj, eq_ref, metadata_deadline)
            }
            SwTargetFamily::Body => enrich_body(&obj),
            SwTargetFamily::Dimension => enrich_dimension(&obj, eq_ref),
            SwTargetFamily::Assembly => enrich_assembly(&obj, type_id),
            SwTargetFamily::DrawingAnnotation => enrich_drawing_annotation(&obj, type_id),
            SwTargetFamily::GenericObject => enrich_generic_object(&obj),
        };

        let resolved_point = if point_mm.is_some() {
            point_mm
        } else if type_id == 3 {
            // Vertex fallback: exact vertex coordinate in mm
            obj.call("GetPoint", Vec::new())
                .ok()
                .and_then(|v| v.as_f64_vec())
                .filter(|p| p.len() >= 3)
                .map(|p| {
                    [
                        round_dec(p[0] * 1000.0, 3),
                        round_dec(p[1] * 1000.0, 3),
                        round_dec(p[2] * 1000.0, 3),
                    ]
                })
        } else {
            None
        };

        targets.push(SwTargetV2Item {
            index: targets.len() + 1,
            select_type_id: type_id,
            select_type_name: select_type_name.to_string(),
            family,
            persist_ref_b64,
            mark,
            display_name,
            point_mm: resolved_point,
            component_chain,
            details,
        });
    }

    // -------------------------------------------------------------------------
    // Layer 3: O(1) Document-Level Context (with adaptive timing telemetry)
    // -------------------------------------------------------------------------
    let (doc_context, stage_timings) = collect_doc_context(
        &doc,
        ext.as_ref(),
        doc_title,
        doc_path,
        doc_type,
        doc_type_num,
        eq_count,
        skip_flags,
        metadata_deadline,
    );

    let total_ms = started.elapsed().as_millis() as u64;
    if let Ok(mut prof) = adaptive_profiler().lock() {
        prof.record_sample(
            &doc_key,
            total_ms,
            stage_timings.bbox_ms,
            stage_timings.custom_props_ms,
            eq_elapsed_ms,
            stage_timings.whats_wrong_ms,
        );
    }

    log::info!(
        "SolidWorks native COM pick: mode={} targets={} total={}ms (bbox={}ms props={}ms eq={}ms err={}ms)",
        pick_mode,
        targets.len(),
        total_ms,
        stage_timings.bbox_ms,
        stage_timings.custom_props_ms,
        eq_elapsed_ms,
        stage_timings.whats_wrong_ms
    );

    Ok(Some(SwTargetV2Payload {
        schema: SW_SCHEMA_V2.to_string(),
        pick_mode,
        doc_context,
        targets,
    }))
}

/// Captures the active SolidWorks 3D `IModelView` handle, physical client origin/size,
/// monitor DPI scale, `IModelView::Transform.ArrayData`, and optional perspective camera eye.
fn capture_active_viewport_projection(
    doc: &DispObj,
    screen_pos: Option<(i32, i32)>,
) -> Option<(DispObj, SwViewportProjection)> {
    let view = doc.get_disp("ActiveView")?;
    let raw_hwnd = view
        .get_with("GetViewHWnd2", Vec::new())
        .ok()
        .and_then(|v| v.as_i64())
        .filter(|&h| h != 0)
        .or_else(|| {
            view.get_with("GetViewHWnd", Vec::new())
                .ok()
                .and_then(|v| v.as_i64())
                .filter(|&h| h != 0)
        })?;
    let vhwnd = HWND(raw_hwnd as *mut std::ffi::c_void);

    // Exact physical client origin & size (zero border offset, Per-Monitor DPI Aware v2)
    let (left, top, width, height) = unsafe {
        let mut client = RECT::default();
        let mut origin = POINT { x: 0, y: 0 };
        if GetClientRect(vhwnd, &mut client).is_ok()
            && ClientToScreen(vhwnd, &mut origin).as_bool()
            && (client.right - client.left) > 0
            && (client.bottom - client.top) > 0
        {
            (
                origin.x,
                origin.y,
                client.right - client.left,
                client.bottom - client.top,
            )
        } else {
            let mut wr = RECT::default();
            if GetWindowRect(vhwnd, &mut wr).is_err() {
                return None;
            }
            (wr.left, wr.top, wr.right - wr.left, wr.bottom - wr.top)
        }
    };
    if width <= 0 || height <= 0 {
        return None;
    }

    let xf = view.get_disp("Transform")?;
    let arr_vec = xf.get("ArrayData").ok().and_then(|v| v.as_f64_vec())?;
    if arr_vec.len() < 13 {
        return None;
    }
    let mut transform = [0.0f64; 16];
    let copy_len = arr_vec.len().min(16);
    transform[..copy_len].copy_from_slice(&arr_vec[..copy_len]);

    let perspective_eye = if view.get_bool("Perspective") == Some(true) {
        view.call("GetEyePoint", Vec::new())
            .ok()
            .and_then(|v| v.as_f64_vec())
            .filter(|e| e.len() >= 3 && e[0..3].iter().all(|x| x.is_finite()))
            .map(|e| [e[0], e[1], e[2]])
    } else {
        None
    };

    let (dpi_x, dpi_y) = screen_pos.unwrap_or((left + width / 2, top + height / 2));
    let dpi_scale = dpi_scale_for_point(dpi_x, dpi_y);

    Some((
        view,
        SwViewportProjection {
            client_origin_px: (left as f64, top as f64),
            client_size_px: (width as f64, height as f64),
            dpi_scale,
            transform,
            perspective_eye,
        },
    ))
}

/// Mode B ray pick in Per-Monitor DPI-Aware physical pixels using `IModelView.Transform`,
/// `IModelView.GetVisibleBox()`, and `6~8dip` DPI-calibrated model-space ray tolerance.
/// Strictly probes in near-vertex/near-edge priority order
/// (`Vertex(3) -> Edge(1) [6~8dip] -> Face(2)`) so `Face` is captured only when the cursor
/// is away from vertices and edges (in the face interior).
fn try_viewport_ray_pick(
    view: &DispObj,
    viewport: &SwViewportProjection,
    ext: &DispObj,
    sm: &DispObj,
    screen_x: i32,
    screen_y: i32,
    hard_deadline: Instant,
) -> Result<bool, ComCallErr> {
    let left = viewport.client_origin_px.0;
    let top = viewport.client_origin_px.1;
    let width = viewport.client_size_px.0;
    let height = viewport.client_size_px.1;
    let sx = screen_x as f64;
    let sy = screen_y as f64;

    if width <= 0.0
        || height <= 0.0
        || sx < left
        || sx >= left + width
        || sy < top
        || sy >= top + height
    {
        return Ok(false);
    }

    let cx = sx - left;
    let cy = sy - top;
    let arr = &viewport.transform;

    // Visible model bounding box (in meters) eliminates any arbitrary ray-start Z magic constant
    let visible_box = view
        .call("GetVisibleBox", Vec::new())
        .ok()
        .and_then(|v| v.as_f64_vec())
        .filter(|b| b.len() >= 6)
        .map(|b| [b[0], b[1], b[2], b[3], b[4], b[5]]);

    let Some((mut orig, mut dir)) = invert_model_view_transform_to_ray(arr, cx, cy, visible_box)
    else {
        return Ok(false);
    };

    // If SolidWorks Perspective View is enabled, refine ray origin/direction using the camera eye point.
    if let Some(eye) = viewport.perspective_eye {
        let s = arr[12];
        let ux = (cx - arr[9]) / s;
        let uy = (cy - arr[10]) / s;
        let uz = -arr[11] / s;
        let focal_pt = [
            ux * arr[0] + uy * arr[1] + uz * arr[2],
            ux * arr[3] + uy * arr[4] + uz * arr[5],
            ux * arr[6] + uy * arr[7] + uz * arr[8],
        ];
        let vx = focal_pt[0] - eye[0];
        let vy = focal_pt[1] - eye[1];
        let vz = focal_pt[2] - eye[2];
        let vlen = (vx * vx + vy * vy + vz * vz).sqrt();
        if vlen > 1e-9 {
            let pdir = [vx / vlen, vy / vlen, vz / vlen];
            let dot = pdir[0] * dir[0] + pdir[1] * dir[1] + pdir[2] * dir[2];
            if dot > 0.2 {
                orig = eye;
                dir = pdir;
            }
        }
    }

    let Some(tol) = viewport.ray_tolerance(SW_EDGE_PICK_TOLERANCE_DIP) else {
        return Ok(false);
    };

    // Probe Vertex(3) -> Edge(1) [6~8dip tolerance] -> Face(2).
    // Strictly require `SelectByRay` to return `true` so clicking empty viewport background
    // NEVER falsely reports a hit from a pre-existing selection in `ISelectionMgr`.
    for type_wanted in SW_RAY_PROBE_ORDER {
        if Instant::now() >= hard_deadline {
            break;
        }
        let rad_m = tol.radius_for_select_type(type_wanted);
        let hit = ext
            .call_with_busy_retry(
                "SelectByRay",
                || {
                    vec![
                        VariantGuard::from_f64(orig[0]),
                        VariantGuard::from_f64(orig[1]),
                        VariantGuard::from_f64(orig[2]),
                        VariantGuard::from_f64(dir[0]),
                        VariantGuard::from_f64(dir[1]),
                        VariantGuard::from_f64(dir[2]),
                        VariantGuard::from_f64(rad_m),
                        VariantGuard::from_i32(type_wanted),
                        VariantGuard::from_bool(false),
                        VariantGuard::from_i32(0),
                        VariantGuard::from_i32(0),
                    ]
                },
                hard_deadline,
            )?
            .as_bool()
            .unwrap_or(false);
        if hit {
            let c = sm
                .call_with_busy_retry(
                    "GetSelectedObjectCount2",
                    || vec![VariantGuard::from_i32(-1)],
                    hard_deadline,
                )?
                .as_i32()
                .unwrap_or(0);
            if c > 0 {
                log::info!(
                    "SolidWorks SelectByRay hit type={type_wanted} rad_m={rad_m:.6} (dpi={:.2}, scale={:.1}) at client=({cx:.0},{cy:.0}) orig=({:.4},{:.4},{:.4}) dir=({:.3},{:.3},{:.3})",
                    tol.dpi_scale,
                    tol.scale_px_per_m,
                    orig[0],
                    orig[1],
                    orig[2],
                    dir[0],
                    dir[1],
                    dir[2]
                );
                return Ok(true);
            }
        }
    }

    log::info!(
        "SolidWorks SelectByRay miss at client=({cx:.0},{cy:.0}) dpi={:.2} scale={:.1} orig=({:.4},{:.4},{:.4}) dir=({:.3},{:.3},{:.3})",
        tol.dpi_scale,
        tol.scale_px_per_m,
        orig[0],
        orig[1],
        orig[2],
        dir[0],
        dir[1],
        dir[2]
    );
    Ok(false)
}

/// Fast per-item identity key (`type_id:persist_ref_b64`) used before/after `SelectByRay`
/// to isolate strictly the newly clicked entity even when physical `Ctrl` is held.
fn snapshot_selection_item_key(sm: &DispObj, ext: &DispObj, index_1based: i32) -> Option<String> {
    let type_id = sm
        .call(
            "GetSelectedObjectType3",
            vec![VariantGuard::from_i32(index_1based), VariantGuard::from_i32(-1)],
        )
        .ok()
        .and_then(|v| v.as_i32())
        .unwrap_or(0);
    let obj = sm
        .call(
            "GetSelectedObject6",
            vec![VariantGuard::from_i32(index_1based), VariantGuard::from_i32(-1)],
        )
        .ok()
        .and_then(|v| v.as_dispatch())?;
    if let Some(bytes) = ext
        .call("GetPersistReference3", vec![VariantGuard::from_dispatch(&obj.0)])
        .ok()
        .and_then(|v| v.as_bytes())
        .filter(|b| !b.is_empty())
    {
        let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
        return Some(format!("{type_id}:pid:{b64}"));
    }
    let ptr = obj.0.as_raw() as usize;
    Some(format!("{type_id}:ptr:{ptr:x}"))
}

/// Selects the FeatureManager Tree item under `(screen_x, screen_y)` by clearing the prior
/// selection (preventing accidental inline rename) and posting a single client-coordinate click
/// to the tree control, then reading back `ISelectionMgr`.
fn try_feature_tree_click_pick(
    doc: &DispObj,
    sm: &DispObj,
    screen_x: i32,
    screen_y: i32,
) -> Result<bool, ComCallErr> {
    let child = unsafe { WindowFromPoint(POINT { x: screen_x, y: screen_y }) };
    if child.0.is_null() {
        return Ok(false);
    }
    let mut pt = POINT {
        x: screen_x,
        y: screen_y,
    };
    if !unsafe { ScreenToClient(child, &mut pt) }.as_bool() {
        return Ok(false);
    }

    // Clear prior selection so clicking the tree item selects it cleanly and never triggers rename.
    let _ = doc.call("ClearSelection2", vec![VariantGuard::from_bool(true)]);

    let lparam = LPARAM((((pt.y as u32) & 0xFFFF) << 16 | ((pt.x as u32) & 0xFFFF)) as isize);
    unsafe {
        let _ = PostMessageW(Some(child), WM_LBUTTONDOWN, WPARAM(0x0001), lparam);
        let _ = PostMessageW(Some(child), WM_LBUTTONUP, WPARAM(0), lparam);
    }

    // Give SolidWorks UI thread a brief window to update `ISelectionMgr`
    for _ in 0..4 {
        std::thread::sleep(Duration::from_millis(25));
        let c = sm
            .call("GetSelectedObjectCount2", vec![VariantGuard::from_i32(-1)])?
            .as_i32()
            .unwrap_or(0);
        if c > 0 {
            return Ok(true);
        }
    }

    Ok(false)
}

fn identity_math_transform() -> [f64; 16] {
    let mut out = [0.0f64; 16];
    out[0] = 1.0;
    out[4] = 1.0;
    out[8] = 1.0;
    out[12] = 1.0;
    out
}

fn resolve_sketch_to_model_transform(sk: &DispObj) -> [f64; 16] {
    let Some(m2s) = sk.get_disp("ModelToSketchTransform") else {
        return identity_math_transform();
    };
    if let Ok(arr_v) = m2s.get("ArrayData") {
        if let Some(vec) = arr_v.as_f64_vec() {
            if vec.len() >= 13 {
                let mut arr = [0.0f64; 16];
                let n = vec.len().min(16);
                arr[..n].copy_from_slice(&vec[..n]);
                if let Some(inv) = invert_rigid_math_transform(&arr) {
                    return inv;
                }
            }
        }
    }
    if let Some(inv_disp) = m2s.get_disp("Inverse") {
        if let Ok(arr_v) = inv_disp.get("ArrayData") {
            if let Some(vec) = arr_v.as_f64_vec() {
                if vec.len() >= 13 {
                    let mut arr = [0.0f64; 16];
                    let n = vec.len().min(16);
                    arr[..n].copy_from_slice(&vec[..n]);
                    return arr;
                }
            }
        }
    }
    identity_math_transform()
}

fn extract_sketch_persist_ref_or_id(ext: &DispObj, obj: &DispObj, prefix: &str) -> Option<String> {
    if let Some(bytes) = ext
        .call("GetPersistReference3", vec![VariantGuard::from_dispatch(&obj.0)])
        .ok()
        .and_then(|v| v.as_bytes())
        .filter(|b| !b.is_empty())
    {
        return Some(base64::engine::general_purpose::STANDARD.encode(bytes));
    }
    if let Some(ids) = obj
        .call("GetID", Vec::new())
        .ok()
        .and_then(|v| v.as_f64_vec())
        .filter(|v| v.len() >= 2)
    {
        return Some(format!(
            "{prefix}:{}:{}",
            ids[0].round() as i64,
            ids[1].round() as i64
        ));
    }
    None
}

fn sample_sketch_segment_points(
    seg: &DispObj,
    sketch_to_model: &[f64; 16],
    hard_deadline: Instant,
) -> Vec<[f64; 3]> {
    let st = seg.get_i32("GetType").unwrap_or(-1);
    let read_pt = |method: &str| -> Option<[f64; 3]> {
        let p = seg.get_disp(method)?;
        Some([p.get_f64("X")?, p.get_f64("Y")?, p.get_f64("Z")?])
    };
    let start_sk = read_pt("GetStartPoint2");
    let end_sk = read_pt("GetEndPoint2");

    if st == 0 {
        if let (Some(sp), Some(ep)) = (start_sk, end_sk) {
            return vec![
                apply_math_transform_point(sp, sketch_to_model),
                apply_math_transform_point(ep, sketch_to_model),
            ];
        }
    } else if st == 1 {
        if let Some(cp) = read_pt("GetCenterPoint2") {
            let is_circle = seg.get_bool("IsCircle").unwrap_or(false);
            let radius = seg.get_f64("GetRadius").unwrap_or(0.0);
            let rot_dir = seg.get_i32("GetRotationDir").unwrap_or(1);
            let sp = start_sk.unwrap_or([cp[0] + radius, cp[1], cp[2]]);
            let ep = end_sk.unwrap_or(sp);
            let sk_pts = sample_sketch_arc_points(cp, sp, ep, radius, is_circle, rot_dir);
            if !sk_pts.is_empty() {
                return sk_pts
                    .into_iter()
                    .map(|p| apply_math_transform_point(p, sketch_to_model))
                    .collect();
            }
        }
    }

    if let Some(crv) = seg.get_disp("GetCurve") {
        let cp3 = seg.get_disp("GetCurveParams3");
        let param_bounds = cp3
            .as_ref()
            .and_then(|c| Some((c.get_f64("UMinValue")?, c.get_f64("UMaxValue")?)))
            .filter(|&(u0, u1)| u0.is_finite() && u1.is_finite() && (u1 - u0).abs() > 1e-12);
        if let Some((u0, u1)) = param_bounds {
            let mut use_seg_fallback = false;
            let count = 24usize;
            let span = u1 - u0;
            let mut raw_pts = Vec::with_capacity(count);
            for i in 0..count {
                if Instant::now() >= hard_deadline {
                    break;
                }
                let t = (i as f64) / ((count - 1) as f64);
                if let Some(pt) =
                    evaluate_curve_point_at_u(&crv, seg, u0 + t * span, &mut use_seg_fallback, hard_deadline)
                {
                    raw_pts.push(pt);
                }
            }
            if raw_pts.len() >= 2 {
                let first_raw = raw_pts[0];
                let need_sketch_xf = start_sk
                    .map(|sp| {
                        let sp_m = apply_math_transform_point(sp, sketch_to_model);
                        dist3_sq(first_raw, sp) < dist3_sq(first_raw, sp_m)
                    })
                    .unwrap_or(true);
                return if need_sketch_xf {
                    raw_pts
                        .into_iter()
                        .map(|p| apply_math_transform_point(p, sketch_to_model))
                        .collect()
                } else {
                    raw_pts
                };
            }
        }
    }

    if let (Some(sp), Some(ep)) = (start_sk, end_sk) {
        return vec![
            apply_math_transform_point(sp, sketch_to_model),
            apply_math_transform_point(ep, sketch_to_model),
        ];
    }
    Vec::new()
}

/// Resolves the `IFeature` owning an `ISketch` so `GetFirstDisplayDimension` can enumerate sketch
/// driving dimensions (`ISketch` itself does not expose `GetFeature` reliably via COM IDispatch).
fn resolve_sketch_feature_for_dimensions(
    doc: &DispObj,
    sk: &DispObj,
    deadline: Instant,
) -> Option<DispObj> {
    let sketch_name = sk.get_str("Name");
    if !sketch_name.is_empty() {
        if let Some(feat) = doc
            .call("FeatureByName", vec![VariantGuard::from_str(&sketch_name)])
            .ok()
            .and_then(|v| v.as_dispatch())
        {
            return Some(feat);
        }
    }
    if let Some(feat) = sk
        .call("GetFeature", Vec::new())
        .ok()
        .and_then(|v| v.as_dispatch())
        .or_else(|| sk.get_disp("GetFeature"))
    {
        return Some(feat);
    }
    if sk
        .call("GetFirstDisplayDimension", Vec::new())
        .ok()
        .and_then(|v| v.as_dispatch())
        .is_some()
    {
        return Some(sk.clone());
    }
    if !sketch_name.is_empty() {
        let mut feat_cur = doc
            .call("FirstFeature", Vec::new())
            .ok()
            .and_then(|v| v.as_dispatch());
        let mut feat_iters = 0usize;
        while let Some(feat) = feat_cur {
            if Instant::now() >= deadline || feat_iters >= 256 {
                break;
            }
            feat_iters += 1;
            if feat.get_str("Name").eq_ignore_ascii_case(&sketch_name) {
                return Some(feat);
            }
            let mut sub_cur = feat
                .call("GetFirstSubFeature", Vec::new())
                .ok()
                .and_then(|v| v.as_dispatch());
            let mut sub_iters = 0usize;
            while let Some(sub) = sub_cur {
                if Instant::now() >= deadline || sub_iters >= 32 {
                    break;
                }
                sub_iters += 1;
                if sub.get_str("Name").eq_ignore_ascii_case(&sketch_name) {
                    return Some(sub);
                }
                sub_cur = sub
                    .call("GetNextSubFeature", Vec::new())
                    .ok()
                    .and_then(|v| v.as_dispatch());
            }
            feat_cur = feat
                .call("GetNextFeature", Vec::new())
                .ok()
                .and_then(|v| v.as_dispatch());
        }
    }
    None
}

/// Checks whether the cursor is over a SolidWorks dimension annotation label.
/// `IAnnotation::GetPosition` frequently returns the upper-left corner or leader attach point of the
/// dimension text box (`Σ 12.75`), so the hit box extends further right than left around `anchor`.
fn is_cursor_hitting_dim_anchor(
    cursor: (f32, f32),
    anchor: (f32, f32),
    dpi: f64,
) -> Option<f64> {
    let dpi = dpi.max(0.5);
    let dx = f64::from(cursor.0) - f64::from(anchor.0);
    let dy = f64::from(cursor.1) - f64::from(anchor.1);
    if dx >= -44.0 * dpi && dx <= 92.0 * dpi && dy >= -28.0 * dpi && dy <= 30.0 * dpi {
        let center_dx = dx - 24.0 * dpi;
        let center_dy = dy - 1.0 * dpi;
        Some(center_dx.hypot(center_dy))
    } else {
        None
    }
}

/// Priorities 1–3 in SolidWorks Sketch Edit Mode (read-only COM projection, zero selection side effects):
/// 1. SketchPoint (`sk.GetSketchPoints2`) within `10dip`
/// 2. DisplayDimension (`FeatureByName(sketch).GetFirstDisplayDimension/GetNextDisplayDimension`)
/// 3. SketchSegment (`sk.GetSketchSegments`) within `10dip` (also retaining chains for Contour fallback)
#[allow(clippy::too_many_arguments)]
fn try_pick_sketch_direct_entities(
    doc: &DispObj,
    sk: &DispObj,
    viewport: &SwViewportProjection,
    ext: &DispObj,
    eq_mgr: Option<&DispObj>,
    eq_count: usize,
    eq_map_cache: &mut Option<HashMap<String, String>>,
    eq_elapsed_ms: &mut u64,
    px: i32,
    py: i32,
    deadline: Instant,
) -> (Option<SwTargetV2Item>, Vec<Vec<(f32, f32)>>) {
    let left = viewport.client_origin_px.0;
    let top = viewport.client_origin_px.1;
    let width = viewport.client_size_px.0;
    let height = viewport.client_size_px.1;
    if width <= 0.0
        || height <= 0.0
        || (px as f64) < left
        || (px as f64) >= left + width
        || (py as f64) < top
        || (py as f64) >= top + height
    {
        return (None, Vec::new());
    }

    let sketch_to_model = resolve_sketch_to_model_transform(sk);
    let dpi = viewport.dpi_scale.max(0.5);
    let pt_tol_px = 10.0 * dpi;
    let seg_tol_px = 10.0 * dpi;
    let cursor = (px as f32, py as f32);

    // Priority 1: Sketch Points
    if let Some(pts) = sk
        .call("GetSketchPoints2", Vec::new())
        .ok()
        .and_then(|v| v.as_dispatch_vec())
    {
        let mut best_pt: Option<(f64, DispObj, [f64; 3], (f32, f32))> = None;
        for pt_disp in pts.into_iter().take(512) {
            if Instant::now() >= deadline {
                break;
            }
            let (Some(x), Some(y), Some(z)) = (
                pt_disp.get_f64("X"),
                pt_disp.get_f64("Y"),
                pt_disp.get_f64("Z"),
            ) else {
                continue;
            };
            let m_pt = apply_math_transform_point([x, y, z], &sketch_to_model);
            let Some((sx, sy)) = viewport.project_model_point_to_screen(m_pt) else {
                continue;
            };
            let d = (f64::from(cursor.0) - f64::from(sx)).hypot(f64::from(cursor.1) - f64::from(sy));
            if d <= pt_tol_px && best_pt.as_ref().is_none_or(|(bd, ..)| d < *bd) {
                best_pt = Some((d, pt_disp, m_pt, (sx, sy)));
            }
        }
        if let Some((_, pt_disp, m_pt, screen_pt)) = best_pt {
            let (_, mut details) = enrich_sketch_entity(&pt_disp, 11);
            if let Some(obj) = details.as_object_mut() {
                if let Ok(gv) = serde_json::to_value(CapturedGeometry::EdgeChain3D {
                    chains: Vec::new(),
                    anchor: screen_pt,
                }) {
                    obj.insert("geometry".into(), gv);
                }
            }
            let point_mm = Some([
                round_dec(m_pt[0] * 1000.0, 3),
                round_dec(m_pt[1] * 1000.0, 3),
                round_dec(m_pt[2] * 1000.0, 3),
            ]);
            let persist_ref_b64 = extract_sketch_persist_ref_or_id(ext, &pt_disp, "skpt");
            let mut item = SwTargetV2Item {
                index: 1,
                select_type_id: 11,
                select_type_name: "SKETCHPOINT".to_string(),
                family: SwTargetFamily::SketchEntity,
                persist_ref_b64,
                mark: 0,
                display_name: String::new(),
                point_mm,
                component_chain: Vec::new(),
                details,
            };
            item.display_name = refine_solidworks_target_display_name(&item);
            return (Some(item), Vec::new());
        }
    }

    // Priority 2: Sketch DisplayDimensions
    let sketch_name_log = sk.get_str("Name");
    if let Some(sk_feat) = resolve_sketch_feature_for_dimensions(doc, sk, deadline) {
        let mut cur = sk_feat
            .call("GetFirstDisplayDimension", Vec::new())
            .ok()
            .and_then(|v| v.as_dispatch());
        let mut best_dim: Option<(f64, DispObj, (f32, f32))> = None;
        let mut iter_count = 0usize;
        while let Some(dd) = cur {
            if Instant::now() >= deadline || iter_count >= 128 {
                break;
            }
            iter_count += 1;
            let ann_opt = dd
                .call("GetAnnotation", Vec::new())
                .ok()
                .and_then(|v| v.as_dispatch())
                .or_else(|| dd.get_disp("GetAnnotation"));
            if let Some(ann) = ann_opt {
                if let Some(pos) = ann
                    .call("GetPosition", Vec::new())
                    .ok()
                    .and_then(|v| v.as_f64_vec())
                    .or_else(|| ann.get("GetPosition").ok().and_then(|v| v.as_f64_vec()))
                    .filter(|p| p.len() >= 3)
                {
                    let raw_pt = [pos[0], pos[1], pos[2]];
                    let model_hit = viewport
                        .project_model_point_to_screen(raw_pt)
                        .and_then(|pt| is_cursor_hitting_dim_anchor(cursor, pt, dpi).map(|d| (d, pt)));
                    let candidate = model_hit.or_else(|| {
                        let xf_pt = apply_math_transform_point(raw_pt, &sketch_to_model);
                        viewport
                            .project_model_point_to_screen(xf_pt)
                            .and_then(|pt| is_cursor_hitting_dim_anchor(cursor, pt, dpi).map(|d| (d, pt)))
                    });
                    if let Some((dist, screen_pt)) = candidate {
                        if best_dim.as_ref().is_none_or(|(bd, ..)| dist < *bd) {
                            best_dim = Some((dist, dd.clone(), screen_pt));
                        }
                    }
                }
            }
            cur = sk_feat
                .call("GetNextDisplayDimension", vec![VariantGuard::from_dispatch(&dd.0)])
                .ok()
                .and_then(|v| v.as_dispatch());
        }
        log::info!(
            "[SW-SKETCH-DIM] sketch={} feat_found=true checked={} hit={}",
            sketch_name_log,
            iter_count,
            best_dim.is_some()
        );
        if let Some((_, dd, screen_pt)) = best_dim {
            if eq_count > 0 && eq_map_cache.is_none() && Instant::now() < deadline {
                if let Some(em) = eq_mgr {
                    let t0 = Instant::now();
                    *eq_map_cache = Some(read_equation_map(em, eq_count, deadline));
                    *eq_elapsed_ms = t0.elapsed().as_millis() as u64;
                }
            }
            let (display_name, mut details) = enrich_dimension(&dd, eq_map_cache.as_ref());
            if let Some(obj) = details.as_object_mut() {
                if let Ok(gv) = serde_json::to_value(CapturedGeometry::EdgeChain3D {
                    chains: Vec::new(),
                    anchor: screen_pt,
                }) {
                    obj.insert("geometry".into(), gv);
                }
            }
            let full_name = details.get("full_name").and_then(Value::as_str).unwrap_or("");
            let persist_ref_b64 = extract_sketch_persist_ref_or_id(ext, &dd, "dim").or_else(|| {
                if full_name.is_empty() {
                    None
                } else {
                    Some(format!("dim:{full_name}"))
                }
            });
            return (
                Some(SwTargetV2Item {
                    index: 1,
                    select_type_id: 14,
                    select_type_name: "DIMENSION".to_string(),
                    family: SwTargetFamily::Dimension,
                    persist_ref_b64,
                    mark: 0,
                    display_name,
                    point_mm: None,
                    component_chain: Vec::new(),
                    details,
                }),
                Vec::new(),
            );
        }
    } else {
        log::info!(
            "[SW-SKETCH-DIM] sketch={} feat_found=false",
            sketch_name_log
        );
    }

    // Priority 3: Sketch Segments (also retains all projected chains for Priority 5 Contour fallback)
    let mut all_chains: Vec<Vec<(f32, f32)>> = Vec::new();
    let mut best_seg: Option<(f64, DispObj, Vec<(f32, f32)>, [f64; 3])> = None;
    if let Some(segs) = sk
        .call("GetSketchSegments", Vec::new())
        .ok()
        .and_then(|v| v.as_dispatch_vec())
    {
        for seg_disp in segs.into_iter().take(512) {
            if Instant::now() >= deadline {
                break;
            }
            let model_pts = sample_sketch_segment_points(&seg_disp, &sketch_to_model, deadline);
            if model_pts.len() < 2 {
                continue;
            }
            let screen_pts: Vec<(f32, f32)> = model_pts
                .iter()
                .filter_map(|&p| viewport.project_model_point_to_screen(p))
                .collect();
            if screen_pts.len() < 2 {
                continue;
            }
            if let Some(d) = point_to_polyline_distance_px(cursor, &screen_pts) {
                if d <= seg_tol_px && best_seg.as_ref().is_none_or(|(bd, ..)| d < *bd) {
                    let mid = model_pts[model_pts.len() / 2];
                    best_seg = Some((d, seg_disp, screen_pts.clone(), mid));
                }
            }
            all_chains.push(screen_pts);
        }
    }

    if let Some((_, seg_disp, chain, mid_m)) = best_seg {
        let (_, mut details) = enrich_sketch_entity(&seg_disp, 10);
        if let Some(obj) = details.as_object_mut() {
            if let Ok(gv) = serde_json::to_value(CapturedGeometry::EdgeChain3D {
                chains: vec![chain],
                anchor: cursor,
            }) {
                obj.insert("geometry".into(), gv);
            }
        }
        let persist_ref_b64 = extract_sketch_persist_ref_or_id(ext, &seg_disp, "skseg");
        let point_mm = Some([
            round_dec(mid_m[0] * 1000.0, 3),
            round_dec(mid_m[1] * 1000.0, 3),
            round_dec(mid_m[2] * 1000.0, 3),
        ]);
        let mut item = SwTargetV2Item {
            index: 1,
            select_type_id: 10,
            select_type_name: "SKETCHSEGMENT".to_string(),
            family: SwTargetFamily::SketchEntity,
            persist_ref_b64,
            mark: 0,
            display_name: String::new(),
            point_mm,
            component_chain: Vec::new(),
            details,
        };
        item.display_name = refine_solidworks_target_display_name(&item);
        return (Some(item), all_chains);
    }

    (None, all_chains)
}

/// Priority 5: Closed sketch contour/region fallback when cursor clicks inside a closed sketch area.
fn try_build_sketch_region_item(
    sk: &DispObj,
    sketch_chains: &[Vec<(f32, f32)>],
    px: i32,
    py: i32,
) -> Option<SwTargetV2Item> {
    let cursor = (px as f32, py as f32);
    if !is_point_inside_sketch_chains(cursor, sketch_chains) {
        return None;
    }
    let sketch_name = sk
        .get_str("Name")
        .or_if_empty(|| sk.get_disp("GetFeature").map(|f| f.get_str("Name")).unwrap_or_default());
    let constrained_status = sk.get_i32("GetConstrainedStatus").map(|cs| match cs {
        0 => "UnderConstrained",
        1 => "FullyConstrained",
        2 => "OverConstrained",
        3 => "NoSolution",
        4 => "InvalidSolution",
        _ => "Unknown",
    });
    let geom = CapturedGeometry::EdgeChain3D {
        chains: sketch_chains.to_vec(),
        anchor: cursor,
    };
    let mut details = json!({
        "sketch_name": sketch_name,
        "segment_type": "Region",
        "segment_count": sketch_chains.len(),
        "geometry": geom,
    });
    if let Some(status) = constrained_status {
        if let Some(obj) = details.as_object_mut() {
            obj.insert("constrained_status".into(), json!(status));
        }
    }
    let mut item = SwTargetV2Item {
        index: 1,
        select_type_id: 96,
        select_type_name: "SKETCHREGION".to_string(),
        family: SwTargetFamily::SketchEntity,
        persist_ref_b64: Some(format!("skregion:{sketch_name}")),
        mark: 0,
        display_name: if sketch_name.trim().is_empty() {
            "草图轮廓".to_string()
        } else {
            format!("{}·草图轮廓", sketch_name.trim())
        },
        point_mm: None,
        component_chain: Vec::new(),
        details,
    };
    item.display_name = refine_solidworks_target_display_name(&item);
    Some(item)
}

fn extract_component_transform(sm: &DispObj, sel_index: i32) -> Option<[f64; 16]> {
    let comp = sm
        .call(
            "GetSelectedObjectsComponent4",
            vec![VariantGuard::from_i32(sel_index), VariantGuard::from_i32(-1)],
        )
        .ok()
        .and_then(|v| v.as_dispatch())?;
    let xf = comp.get_disp("Transform2")?;
    let raw = xf.get("ArrayData").ok().and_then(|v| v.as_f64_vec())?;
    if raw.len() < 13 {
        return None;
    }
    let mut out = [0.0f64; 16];
    let n = raw.len().min(16);
    out[..n].copy_from_slice(&raw[..n]);
    Some(out)
}

fn extract_component_chain(sm: &DispObj, sel_index: i32) -> Vec<String> {
    let comp = sm
        .call(
            "GetSelectedObjectsComponent4",
            vec![VariantGuard::from_i32(sel_index), VariantGuard::from_i32(-1)],
        )
        .ok()
        .and_then(|v| v.as_dispatch());
    let Some(mut cur) = comp else {
        return Vec::new();
    };
    let mut chain = Vec::new();
    let mut visited = 0usize;
    // Walk parent pointers upward to root assembly; stops naturally when GetParent() is null
    while visited < 64 {
        visited += 1;
        let name = cur.get_str("Name2");
        if !name.is_empty() {
            // SolidWorks `Name2` often returns "sub_asm-1/housing-2"; take leaf segment per parent step
            let leaf = name.rsplit('/').next().unwrap_or(&name).to_string();
            chain.push(leaf);
        }
        match cur.call("GetParent", Vec::new()).ok().and_then(|v| v.as_dispatch()) {
            Some(parent) => cur = parent,
            None => break,
        }
    }
    chain.reverse();
    chain
}

fn read_equation_map(
    eq_mgr: &DispObj,
    eq_count: usize,
    hard_deadline: Instant,
) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for k in 0..eq_count {
        if Instant::now() >= hard_deadline {
            break;
        }
        let eq_str = eq_mgr
            .get_with("Equation", vec![VariantGuard::from_i32(k as i32)])
            .ok()
            .and_then(|v| v.as_string())
            .unwrap_or_default();
        if let Some((lhs, rhs)) = parse_equation_entry(&eq_str) {
            map.insert(lhs.to_lowercase(), rhs);
        }
    }
    map
}

fn lookup_equation_rhs(
    eq_map: Option<&HashMap<String, String>>,
    full_name: &str,
) -> Option<String> {
    let map = eq_map?;
    let key = full_name.trim().to_lowercase();
    if let Some(rhs) = map.get(&key) {
        return Some(rhs.clone());
    }
    // Some SolidWorks dimension FullNames append `@PartName.SLDPRT` — match prefix `D1@Feature` too
    let parts: Vec<&str> = key.split('@').collect();
    if parts.len() >= 2 {
        let short = format!("{}@{}", parts[0], parts[1]);
        if let Some(rhs) = map.get(&short) {
            return Some(rhs.clone());
        }
    }
    None
}

fn extract_feature_dimensions_json(
    feat: &DispObj,
    eq_map: Option<&HashMap<String, String>>,
    hard_deadline: Instant,
) -> Vec<Value> {
    let mut out = Vec::new();
    let mut cur = feat
        .call("GetFirstDisplayDimension", Vec::new())
        .ok()
        .and_then(|v| v.as_dispatch());
    let mut seen_names = std::collections::HashSet::new();

    while let Some(dd) = cur {
        if Instant::now() >= hard_deadline {
            break;
        }
        if let Some(d) = dd
            .call("GetDimension2", vec![VariantGuard::from_i32(0)])
            .ok()
            .and_then(|v| v.as_dispatch())
        {
            let full_name = d.get_str("FullName");
            if !full_name.is_empty() && !seen_names.insert(full_name.clone()) {
                break;
            }
            let name = d.get_str("Name");
            let sv = d.get_f64("SystemValue").unwrap_or(0.0);
            let dtype = d.get_i32("GetType").unwrap_or(0);
            let (value, unit) = if dtype == 1 {
                (round_dec(sv * 180.0 / std::f64::consts::PI, 3), "deg")
            } else {
                (round_dec(sv * 1000.0, 4), "mm")
            };
            let eq_rhs = lookup_equation_rhs(eq_map, &full_name);
            out.push(json!({
                "full_name": full_name,
                "name": name,
                "value": value,
                "unit": unit,
                "equation_rhs": eq_rhs,
            }));
        }
        cur = feat
            .call(
                "GetNextDisplayDimension",
                vec![VariantGuard::from_dispatch(&dd.0)],
            )
            .ok()
            .and_then(|v| v.as_dispatch());
    }
    out
}

struct FeatureSummary {
    name: String,
    feature_type: String,
    suppressed: bool,
    error_code: i32,
    is_warning: bool,
    face_count: i32,
    parents: Vec<String>,
    children: Vec<String>,
    dimensions: Vec<Value>,
}

fn inspect_feature(
    feat: &DispObj,
    eq_map: Option<&HashMap<String, String>>,
    hard_deadline: Instant,
) -> FeatureSummary {
    let name = feat.get_str("Name");
    let feature_type = feat.get_str("GetTypeName2");

    let suppressed = feat
        .call(
            "IsSuppressed2",
            vec![VariantGuard::from_i32(1), VariantGuard::empty()],
        )
        .ok()
        .and_then(|v| {
            v.as_bool_vec()
                .and_then(|bv| bv.first().copied())
                .or_else(|| v.as_bool())
        })
        .or_else(|| feat.get_bool("IsSuppressed"))
        .unwrap_or(false);

    let mut is_warn_raw = VARIANT_FALSE;
    let error_code = feat
        .call("GetErrorCode2", vec![VariantGuard::byref_bool(&mut is_warn_raw)])
        .ok()
        .and_then(|v| v.as_i32())
        .unwrap_or(0);
    let is_warning = is_warn_raw.0 != 0;

    let face_count = feat.get_i32("GetFaceCount").unwrap_or(0);

    let parents = feat
        .call("GetParents", Vec::new())
        .ok()
        .and_then(|v| v.as_dispatch_vec())
        .map(|vec| {
            vec.into_iter()
                .take(SPEC_MAX_PARENTS_CHILDREN)
                .map(|p| p.get_str("Name"))
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let children = feat
        .call("GetChildren", Vec::new())
        .ok()
        .and_then(|v| v.as_dispatch_vec())
        .map(|vec| {
            vec.into_iter()
                .take(SPEC_MAX_PARENTS_CHILDREN)
                .map(|c| c.get_str("Name"))
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let dimensions = extract_feature_dimensions_json(feat, eq_map, hard_deadline);

    FeatureSummary {
        name,
        feature_type,
        suppressed,
        error_code,
        is_warning,
        face_count,
        parents,
        children,
        dimensions,
    }
}

fn box_m_to_mm_json(raw: Option<Vec<f64>>) -> Option<Value> {
    let b = raw?;
    if b.len() < 6 {
        return None;
    }
    Some(json!([
        round_dec(b[0] * 1000.0, 3),
        round_dec(b[1] * 1000.0, 3),
        round_dec(b[2] * 1000.0, 3),
        round_dec(b[3] * 1000.0, 3),
        round_dec(b[4] * 1000.0, 3),
        round_dec(b[5] * 1000.0, 3),
    ]))
}

struct TopologyEnrichContext<'a> {
    eq_map: Option<&'a HashMap<String, String>>,
    viewport: Option<&'a SwViewportProjection>,
    comp_transform: Option<&'a [f64; 16]>,
    selection_pt_m: Option<[f64; 3]>,
    click_screen_pt: Option<(f32, f32)>,
    hard_deadline: Instant,
}

fn evaluate_curve_point_at_u(
    crv: &DispObj,
    edge: &DispObj,
    u: f64,
    use_edge_fallback: &mut bool,
    hard_deadline: Instant,
) -> Option<[f64; 3]> {
    let parse_eval = |raw: Vec<f64>| -> Option<[f64; 3]> {
        if raw.len() < 3 || !raw[0..3].iter().all(|v| v.is_finite()) {
            return None;
        }
        // SolidWorks `ICurve::Evaluate2(u, 0)` returns `[x, y, z, success_flag]` where `0.0` signals failure.
        if raw.len() == 4 && raw[3] == 0.0 {
            return None;
        }
        Some([raw[0], raw[1], raw[2]])
    };

    if !*use_edge_fallback {
        if let Ok(v) = crv.call_with_busy_retry(
            "Evaluate2",
            || vec![VariantGuard::from_f64(u), VariantGuard::from_i32(0)],
            hard_deadline,
        ) {
            if let Some(pt) = v.as_f64_vec().and_then(parse_eval) {
                return Some(pt);
            }
        }
        *use_edge_fallback = true;
    }

    edge.call_with_busy_retry(
        "Evaluate2",
        || vec![VariantGuard::from_f64(u), VariantGuard::from_i32(0)],
        hard_deadline,
    )
    .ok()
    .and_then(|v| v.as_f64_vec())
    .and_then(parse_eval)
}

fn align_points_with_component_transform(
    raw_points_m: Vec<[f64; 3]>,
    comp_transform: Option<&[f64; 16]>,
    selection_pt_m: Option<[f64; 3]>,
) -> Vec<[f64; 3]> {
    let Some(xf) = comp_transform else {
        return raw_points_m;
    };
    if raw_points_m.is_empty() || is_identity_math_transform(xf) {
        return raw_points_m;
    }
    let transformed: Vec<[f64; 3]> = raw_points_m
        .iter()
        .map(|&p| apply_math_transform_point(p, xf))
        .collect();
    if let Some(sel_pt) = selection_pt_m {
        let min_raw = raw_points_m
            .iter()
            .map(|&p| dist3_sq(p, sel_pt))
            .fold(f64::INFINITY, f64::min);
        let min_xf = transformed
            .iter()
            .map(|&p| dist3_sq(p, sel_pt))
            .fold(f64::INFINITY, f64::min);
        if min_xf < min_raw {
            transformed
        } else {
            raw_points_m
        }
    } else {
        transformed
    }
}

/// Samples `16~48` 3D points along `t in [0, 1]` via `IEdge::GetCurve` + `Evaluate2`
/// and projects them through `IModelView::Transform` into `CapturedGeometry::EdgeChain3D`.
fn sample_and_project_sw_edge_chain(
    edge: &DispObj,
    crv: &DispObj,
    cp3: Option<&DispObj>,
    curve_kind: &str,
    length_mm: Option<f64>,
    ctx: &TopologyEnrichContext<'_>,
) -> Option<(CapturedGeometry, usize)> {
    let viewport = ctx.viewport?;
    let param_bounds = cp3
        .and_then(|c| Some((c.get_f64("UMinValue")?, c.get_f64("UMaxValue")?)))
        .or_else(|| {
            edge.call("GetCurveParams2", Vec::new())
                .ok()
                .and_then(|v| v.as_f64_vec())
                .filter(|p| p.len() >= 8)
                .map(|p| (p[6], p[7]))
        })
        .filter(|&(u0, u1)| u0.is_finite() && u1.is_finite() && (u1 - u0).abs() > 1e-12);

    let est_screen_px = length_mm.zip(viewport.effective_scale_px_per_m()).map(|(l_mm, s)| (l_mm / 1000.0) * s);
    let sample_count = choose_edge_sample_count(curve_kind, est_screen_px);

    let mut raw_points_m: Vec<[f64; 3]> = Vec::with_capacity(sample_count);
    if let Some((u_min, u_max)) = param_bounds {
        let mut use_edge_fallback = false;
        let span = u_max - u_min;
        for idx in 0..sample_count {
            if Instant::now() >= ctx.hard_deadline {
                break;
            }
            let t = (idx as f64) / ((sample_count - 1) as f64);
            let u = u_min + t * span;
            if let Some(pt) = evaluate_curve_point_at_u(
                crv,
                edge,
                u,
                &mut use_edge_fallback,
                ctx.hard_deadline,
            ) {
                raw_points_m.push(pt);
            }
        }
    }

    // Fallback for curves whose parameter evaluator is unavailable: interpolate StartPoint -> EndPoint
    if raw_points_m.len() < 2 {
        let endpoints = cp3
            .and_then(|c| {
                let s = c.get("StartPoint").ok()?.as_f64_vec()?;
                let e = c.get("EndPoint").ok()?.as_f64_vec()?;
                if s.len() >= 3 && e.len() >= 3 {
                    Some(([s[0], s[1], s[2]], [e[0], e[1], e[2]]))
                } else {
                    None
                }
            })
            .or_else(|| {
                let sv = edge.call("GetStartVertex", Vec::new()).ok()?.as_dispatch()?;
                let ev = edge.call("GetEndVertex", Vec::new()).ok()?.as_dispatch()?;
                let s = sv.call("GetPoint", Vec::new()).ok()?.as_f64_vec()?;
                let e = ev.call("GetPoint", Vec::new()).ok()?.as_f64_vec()?;
                if s.len() >= 3 && e.len() >= 3 {
                    Some(([s[0], s[1], s[2]], [e[0], e[1], e[2]]))
                } else {
                    None
                }
            });
        if let Some((s, e)) = endpoints {
            raw_points_m.clear();
            for idx in 0..SW_EDGE_SAMPLE_MIN {
                let t = (idx as f64) / ((SW_EDGE_SAMPLE_MIN - 1) as f64);
                raw_points_m.push([
                    s[0] + t * (e[0] - s[0]),
                    s[1] + t * (e[1] - s[1]),
                    s[2] + t * (e[2] - s[2]),
                ]);
            }
        }
    }

    if raw_points_m.len() < 2 {
        return None;
    }

    let aligned_points = align_points_with_component_transform(
        raw_points_m,
        ctx.comp_transform,
        ctx.selection_pt_m,
    );
    let sampled_len = aligned_points.len();
    let geom = viewport.project_curve_points_to_edge_chain(&aligned_points, ctx.click_screen_pt)?;
    Some((geom, sampled_len))
}

fn extract_face_surface_radius_mm(face: &DispObj) -> Option<f64> {
    let surf = face.get_disp("GetSurface")?;
    if surf.get_bool("IsCylinder").unwrap_or(false) {
        let cp = surf.get("CylinderParams").ok()?.as_f64_vec()?;
        if cp.len() >= 7 {
            let r = round_dec(cp[6] * 1000.0, 3);
            if r > 0.0 {
                return Some(r);
            }
        }
    } else if surf.get_bool("IsTorus").unwrap_or(false) {
        let tp = surf.get("TorusParams").ok()?.as_f64_vec()?;
        if tp.len() >= 8 {
            let r = round_dec(tp[7] * 1000.0, 3);
            if r > 0.0 {
                return Some(r);
            }
        }
    } else if surf.get_bool("IsSphere").unwrap_or(false) {
        let sp = surf.get("SphereParams").ok()?.as_f64_vec()?;
        if sp.len() >= 4 {
            let r = round_dec(sp[3] * 1000.0, 3);
            if r > 0.0 {
                return Some(r);
            }
        }
    }
    None
}

// =============================================================================
// Family 1: Topology (FACE, EDGE, VERTEX, LOOP, SILHOUETTES)
// =============================================================================
fn enrich_topology(
    doc: &DispObj,
    obj: &DispObj,
    type_id: i32,
    ctx: &TopologyEnrichContext<'_>,
) -> (String, Value) {
    let mut map = Map::new();
    let entity_name = doc
        .call("GetEntityName", vec![VariantGuard::from_dispatch(&obj.0)])
        .ok()
        .and_then(|v| v.as_string())
        .unwrap_or_default();
    map.insert("entity_name".into(), json!(entity_name));

    let mut owner_feat: Option<DispObj> = None;
    let mut owner_body_name = String::new();
    let mut detected_radius_mm: Option<f64> = None;

    match type_id {
        2 => {
            // swSelFACES
            owner_feat = obj.get_disp("GetFeature");
            if let Some(body) = obj.get_disp("GetBody") {
                owner_body_name = body.get_str("Name");
            }
            if let Some(nrm) = obj.get("Normal").ok().and_then(|v| v.as_f64_vec()) {
                if nrm.len() >= 3 {
                    let nv = [round_dec(nrm[0], 4), round_dec(nrm[1], 4), round_dec(nrm[2], 4)];
                    map.insert("normal".into(), json!(nv));
                    if let Some(dir) = classify_semantic_direction(nv) {
                        map.insert("dir".into(), json!(dir));
                    }
                }
            }
            if let Some(surf) = obj.get_disp("GetSurface") {
                if surf.get_bool("IsPlane").unwrap_or(false) {
                    map.insert("surface".into(), json!("Plane"));
                } else if surf.get_bool("IsCylinder").unwrap_or(false) {
                    map.insert("surface".into(), json!("Cylinder"));
                    if let Some(cp) = surf.get("CylinderParams").ok().and_then(|v| v.as_f64_vec()) {
                        if cp.len() >= 7 {
                            let r = round_dec(cp[6] * 1000.0, 3);
                            detected_radius_mm = Some(r);
                            map.insert("radius_mm".into(), json!(r));
                        }
                    }
                } else if surf.get_bool("IsCone").unwrap_or(false) {
                    map.insert("surface".into(), json!("Cone"));
                } else if surf.get_bool("IsSphere").unwrap_or(false) {
                    map.insert("surface".into(), json!("Sphere"));
                    if let Some(sp) = surf.get("SphereParams").ok().and_then(|v| v.as_f64_vec()) {
                        if sp.len() >= 4 {
                            let r = round_dec(sp[3] * 1000.0, 3);
                            detected_radius_mm = Some(r);
                            map.insert("radius_mm".into(), json!(r));
                        }
                    }
                } else if surf.get_bool("IsTorus").unwrap_or(false) {
                    map.insert("surface".into(), json!("Torus"));
                    if let Some(tp) = surf.get("TorusParams").ok().and_then(|v| v.as_f64_vec()) {
                        if tp.len() >= 8 {
                            let r = round_dec(tp[7] * 1000.0, 3);
                            if r > 0.0 {
                                detected_radius_mm = Some(r);
                                map.insert("radius_mm".into(), json!(r));
                            }
                        }
                    }
                } else {
                    map.insert("surface".into(), json!("Surface"));
                }
            }
            if let Some(area) = obj.get_f64("GetArea") {
                let area_mm2 = round_dec(area * 1e6, 2);
                if area_mm2 > 0.0 {
                    map.insert("area_mm2".into(), json!(area_mm2));
                }
            }
            if let Some(bb) = box_m_to_mm_json(obj.call("GetBox", Vec::new()).ok().and_then(|v| v.as_f64_vec())) {
                map.insert("bbox_mm".into(), bb);
            }
        }
        1 => {
            // swSelEDGES
            let mut adj_fillet_radius_mm: Option<f64> = None;
            let mut owner_is_fillet_or_chamfer = false;
            if let Some(adj) = obj
                .call("GetTwoAdjacentFaces2", Vec::new())
                .ok()
                .and_then(|v| v.as_dispatch_vec())
            {
                for af in adj {
                    if owner_body_name.is_empty() {
                        if let Some(b) = af.get_disp("GetBody") {
                            owner_body_name = b.get_str("Name");
                        }
                    }
                    if let Some(f) = af.get_disp("GetFeature") {
                        let fname = f.get_str("Name");
                        let ftype = f.get_str("GetTypeName2");
                        let is_fc = is_fillet_feature(&ftype, &fname)
                            || is_chamfer_feature(&ftype, &fname);
                        if is_fc && !owner_is_fillet_or_chamfer {
                            if is_fillet_feature(&ftype, &fname) && adj_fillet_radius_mm.is_none() {
                                adj_fillet_radius_mm = extract_face_surface_radius_mm(&af);
                            }
                            owner_feat = Some(f);
                            owner_is_fillet_or_chamfer = true;
                        } else if owner_feat.is_none() {
                            owner_feat = Some(f);
                        }
                    }
                }
            }
            if let Some(crv) = obj.get_disp("GetCurve") {
                let curve_kind = if crv.get_bool("IsLine").unwrap_or(false) {
                    "Line"
                } else if crv.get_bool("IsCircle").unwrap_or(false) {
                    if let Some(cp) = crv.get("CircleParams").ok().and_then(|v| v.as_f64_vec()) {
                        if cp.len() >= 7 {
                            let r = round_dec(cp[6] * 1000.0, 3);
                            if r > 0.0 {
                                detected_radius_mm = Some(r);
                                map.insert("radius_mm".into(), json!(r));
                            }
                        }
                    }
                    "Circle"
                } else if crv.get_bool("IsEllipse").unwrap_or(false) {
                    "Ellipse"
                } else if crv.get_bool("IsBcurve").unwrap_or(false) {
                    "Spline"
                } else {
                    "Curve"
                };
                map.insert("curve".into(), json!(curve_kind));

                if detected_radius_mm.is_none() {
                    if let Some(r) = adj_fillet_radius_mm {
                        detected_radius_mm = Some(r);
                        map.insert("radius_mm".into(), json!(r));
                    }
                }

                let cp3 = obj.get_disp("GetCurveParams3");
                let mut length_mm: Option<f64> = None;
                if let Some(ref cp3_disp) = cp3 {
                    if let (Some(u0), Some(u1)) =
                        (cp3_disp.get_f64("UMinValue"), cp3_disp.get_f64("UMaxValue"))
                    {
                        if let Some(len_m) = crv
                            .call(
                                "GetLength3",
                                vec![VariantGuard::from_f64(u0), VariantGuard::from_f64(u1)],
                            )
                            .ok()
                            .and_then(|v| v.as_f64())
                        {
                            let len_mm = round_dec(len_m * 1000.0, 3);
                            if len_mm > 0.0 {
                                length_mm = Some(len_mm);
                                map.insert("length_mm".into(), json!(len_mm));
                            }
                        }
                    }
                }

                if let Some((geom, sampled_len)) = sample_and_project_sw_edge_chain(
                    obj,
                    &crv,
                    cp3.as_ref(),
                    curve_kind,
                    length_mm,
                    ctx,
                ) {
                    if let Ok(geom_val) = serde_json::to_value(&geom) {
                        map.insert("geometry".into(), geom_val);
                        map.insert("edge_sample_count".into(), json!(sampled_len));
                    }
                }
            }
        }
        3 => {
            // swSelVERTICES
            if let Some(faces) = obj
                .call("GetAdjacentFaces", Vec::new())
                .ok()
                .and_then(|v| v.as_dispatch_vec())
            {
                if let Some(first_face) = faces.first() {
                    if let Some(b) = first_face.get_disp("GetBody") {
                        owner_body_name = b.get_str("Name");
                    }
                    owner_feat = first_face.get_disp("GetFeature");
                }
            }
            if let Some(vp) = ctx.viewport {
                if let Some(raw_pt) = obj
                    .call("GetPoint", Vec::new())
                    .ok()
                    .and_then(|v| v.as_f64_vec())
                    .filter(|p| p.len() >= 3 && p[0..3].iter().all(|x| x.is_finite()))
                {
                    let aligned = align_points_with_component_transform(
                        vec![[raw_pt[0], raw_pt[1], raw_pt[2]]],
                        ctx.comp_transform,
                        ctx.selection_pt_m,
                    );
                    if let Some(anchor) = vp.project_model_point_to_screen(aligned[0]) {
                        let geom = CapturedGeometry::EdgeChain3D {
                            chains: Vec::new(),
                            anchor,
                        };
                        if let Ok(geom_val) = serde_json::to_value(&geom) {
                            map.insert("geometry".into(), geom_val);
                        }
                    }
                }
            }
        }
        24 => {
            // swSelLOOP
            if let Some(face) = obj.get_disp("GetFace") {
                owner_feat = face.get_disp("GetFeature");
                if let Some(b) = face.get_disp("GetBody") {
                    owner_body_name = b.get_str("Name");
                }
            }
            if let Some(is_outer) = obj.get_bool("IsOuter") {
                map.insert("is_outer_loop".into(), json!(is_outer));
            }
            if let Some(ec) = obj.get_i32("GetEdgeCount") {
                map.insert("edge_count".into(), json!(ec));
            }
        }
        _ => {}
    }

    let mut owner_feature_name = String::new();
    let mut owner_feature_type = String::new();
    let mut feature_first_mm_dim: Option<f64> = None;
    if let Some(ref feat) = owner_feat {
        let fs = inspect_feature(feat, ctx.eq_map, ctx.hard_deadline);
        owner_feature_name = fs.name.clone();
        owner_feature_type = fs.feature_type.clone();
        feature_first_mm_dim = fs.dimensions.iter().find_map(|dv| {
            let unit = dv.get("unit").and_then(Value::as_str).unwrap_or("mm");
            if !unit.eq_ignore_ascii_case("mm") {
                return None;
            }
            let val = dv.get("value").and_then(Value::as_f64)?;
            (val.is_finite() && val > 0.0).then_some(val)
        });
        map.insert("owner_feature".into(), json!(fs.name));
        if !fs.feature_type.is_empty() {
            map.insert("feature_type".into(), json!(fs.feature_type));
        }
        if !fs.dimensions.is_empty() {
            map.insert("dimensions".into(), Value::Array(fs.dimensions));
        }
        if !fs.parents.is_empty() {
            map.insert("parents".into(), json!(fs.parents));
        }
        if !fs.children.is_empty() {
            map.insert("children".into(), json!(fs.children));
        }
    } else {
        map.insert("owner_feature".into(), json!(""));
    }
    map.insert("owner_body".into(), json!(owner_body_name));

    if detected_radius_mm.is_none()
        && is_fillet_feature(&owner_feature_type, &owner_feature_name)
    {
        if let Some(r) = feature_first_mm_dim {
            detected_radius_mm = Some(r);
            map.insert("radius_mm".into(), json!(r));
        }
    }
    let chamfer_mm = if is_chamfer_feature(&owner_feature_type, &owner_feature_name) {
        feature_first_mm_dim
    } else {
        None
    };

    let display_name = format_refined_topology_display_name(
        type_id,
        &entity_name,
        &owner_feature_name,
        &owner_feature_type,
        &owner_body_name,
        detected_radius_mm,
        chamfer_mm,
    );
    (display_name, Value::Object(map))
}

// =============================================================================
// Family 2: Sketch Entity (SKETCHSEGMENT, SKETCHPOINT, SKETCHTEXT, REGION, CONTOUR)
// =============================================================================
fn enrich_sketch_entity(obj: &DispObj, type_id: i32) -> (String, Value) {
    let mut map = Map::new();

    let sketch = obj.get_disp("GetSketch").or_else(|| obj.get_disp("Sketch"));
    let mut sketch_name = String::new();
    if let Some(ref sk) = sketch {
        // ISketch is also an IFeature (or accessible via Feature)
        sketch_name = sk.get_str("Name");
        if sketch_name.is_empty() {
            if let Some(f) = sk.get_disp("GetFeature") {
                sketch_name = f.get_str("Name");
            }
        }
        if let Some(cs) = sk.get_i32("GetConstrainedStatus") {
            let status_str = match cs {
                0 => "UnderConstrained",
                1 => "FullyConstrained",
                2 => "OverConstrained",
                3 => "NoSolution",
                4 => "InvalidSolution",
                _ => "Unknown",
            };
            map.insert("constrained_status".into(), json!(status_str));
        }
    }
    map.insert("sketch_name".into(), json!(sketch_name));

    let mut seg_label = String::new();
    if matches!(type_id, 10 | 25) {
        // ISketchSegment
        let st = obj.get_i32("GetType").unwrap_or(-1);
        let seg_type = match st {
            0 => "Line",
            1 => "Arc",
            2 => "Ellipse",
            3 => "Spline",
            4 => "Text",
            5 => "Parabola",
            _ => "Segment",
        };
        seg_label = seg_type.to_string();
        map.insert("segment_type".into(), json!(seg_type));
        map.insert(
            "is_construction".into(),
            json!(obj.get_bool("ConstructionGeometry").unwrap_or(false)),
        );
        if let Some(len_m) = obj.get_f64("GetLength") {
            let len_mm = round_dec(len_m * 1000.0, 3);
            if len_mm > 0.0 {
                map.insert("length_mm".into(), json!(len_mm));
            }
        }
        // Line endpoints
        if st == 0 {
            if let Some(sp) = obj.get_disp("GetStartPoint2") {
                if let (Some(x), Some(y), Some(z)) = (sp.get_f64("X"), sp.get_f64("Y"), sp.get_f64("Z")) {
                    map.insert(
                        "start_mm".into(),
                        json!([round_dec(x * 1000.0, 3), round_dec(y * 1000.0, 3), round_dec(z * 1000.0, 3)]),
                    );
                }
            }
            if let Some(ep) = obj.get_disp("GetEndPoint2") {
                if let (Some(x), Some(y), Some(z)) = (ep.get_f64("X"), ep.get_f64("Y"), ep.get_f64("Z")) {
                    map.insert(
                        "end_mm".into(),
                        json!([round_dec(x * 1000.0, 3), round_dec(y * 1000.0, 3), round_dec(z * 1000.0, 3)]),
                    );
                }
            }
        } else if st == 1 {
            // Arc / Circle
            if let Some(is_c) = obj.get_bool("IsCircle") {
                if is_c {
                    seg_label = "Circle".to_string();
                    map.insert("segment_type".into(), json!("Circle"));
                }
            }
            if let Some(r_m) = obj.get_f64("GetRadius") {
                map.insert("radius_mm".into(), json!(round_dec(r_m * 1000.0, 3)));
            }
            if let Some(cp) = obj.get_disp("GetCenterPoint2") {
                if let (Some(x), Some(y), Some(z)) = (cp.get_f64("X"), cp.get_f64("Y"), cp.get_f64("Z")) {
                    map.insert(
                        "center_mm".into(),
                        json!([round_dec(x * 1000.0, 3), round_dec(y * 1000.0, 3), round_dec(z * 1000.0, 3)]),
                    );
                }
            }
        }
        // Existing geometric relations
        if let Some(rels) = obj
            .call("GetRelations", Vec::new())
            .ok()
            .and_then(|v| v.as_dispatch_vec())
        {
            let names: Vec<String> = rels
                .into_iter()
                .filter_map(|r| r.get_i32("GetRelationType").map(sketch_relation_type_name))
                .collect();
            if !names.is_empty() {
                map.insert("relations".into(), json!(names));
            }
        }
    } else if matches!(type_id, 11 | 26) {
        seg_label = "Point".to_string();
        map.insert("segment_type".into(), json!("Point"));
        if let (Some(x), Some(y), Some(z)) = (obj.get_f64("X"), obj.get_f64("Y"), obj.get_f64("Z")) {
            map.insert(
                "point_mm".into(),
                json!([round_dec(x * 1000.0, 3), round_dec(y * 1000.0, 3), round_dec(z * 1000.0, 3)]),
            );
        }
    } else if type_id == 38 {
        seg_label = "SketchText".to_string();
        map.insert("segment_type".into(), json!("Text"));
        let txt = obj.get_str("Text");
        if !txt.is_empty() {
            map.insert("text".into(), json!(txt));
        }
    } else if type_id == 96 {
        seg_label = "SketchRegion".to_string();
        map.insert("segment_type".into(), json!("Region"));
    } else if type_id == 97 {
        seg_label = "SketchContour".to_string();
        map.insert("segment_type".into(), json!("Contour"));
        if let Some(closed) = obj.get_bool("IsClosed") {
            map.insert("is_closed".into(), json!(closed));
        }
    }

    let display_name = if !sketch_name.is_empty() && !seg_label.is_empty() {
        format!("{sketch_name} · {seg_label}")
    } else if !sketch_name.is_empty() {
        sketch_name
    } else if !seg_label.is_empty() {
        seg_label
    } else {
        sw_select_type_meta(type_id).0.to_string()
    };
    (display_name, Value::Object(map))
}

fn sketch_relation_type_name(rel_id: i32) -> String {
    match rel_id {
        0 => "Horizontal",
        1 => "Vertical",
        2 => "Collinear",
        3 => "Coradial",
        4 => "Perpendicular",
        5 => "Parallel",
        6 => "Tangent",
        7 => "Concentric",
        8 => "Coincident",
        9 => "Symmetric",
        10 => "AtMiddle",
        11 => "AtIntersect",
        12 => "AtPierce",
        13 => "MergePoints",
        14 => "EqualLength",
        15 => "Fixed",
        16 => "EqualCurvature",
        _ => return format!("Relation({rel_id})"),
    }
    .to_string()
}

// =============================================================================
// Family 3: Feature or Reference Geometry
// =============================================================================
fn enrich_feature_or_ref(
    obj: &DispObj,
    eq_map: Option<&HashMap<String, String>>,
    hard_deadline: Instant,
) -> (String, Value) {
    let fs = inspect_feature(obj, eq_map, hard_deadline);
    let clean_name = clean_solidworks_feature_name(&fs.name);
    let first_mm = fs.dimensions.iter().find_map(|dv| {
        let unit = dv.get("unit").and_then(Value::as_str).unwrap_or("mm");
        if !unit.eq_ignore_ascii_case("mm") {
            return None;
        }
        let val = dv.get("value").and_then(Value::as_f64)?;
        (val.is_finite() && val > 0.0).then_some(val)
    });
    let display = if !clean_name.is_empty() {
        if is_fillet_feature(&fs.feature_type, &clean_name) {
            if let Some(r) = first_mm {
                format!("{clean_name} R{}", format_compact_mm(r))
            } else {
                clean_name
            }
        } else if is_chamfer_feature(&fs.feature_type, &clean_name) {
            if let Some(c) = first_mm {
                format!("{clean_name} C{}", format_compact_mm(c))
            } else {
                clean_name
            }
        } else {
            clean_name
        }
    } else {
        fs.feature_type.clone()
    };
    let details = json!({
        "feature_name": fs.name,
        "feature_type": fs.feature_type,
        "suppressed": fs.suppressed,
        "error_code": fs.error_code,
        "is_warning": fs.is_warning,
        "face_count": fs.face_count,
        "dimensions": fs.dimensions,
        "parents": fs.parents,
        "children": fs.children,
    });
    (display, details)
}

// =============================================================================
// Family 4: Solid / Surface Body
// =============================================================================
fn enrich_body(obj: &DispObj) -> (String, Value) {
    let name = obj.get_str("Name");
    let bt = obj.get_i32("GetType").unwrap_or(-1);
    let body_type = match bt {
        0 => "Solid",
        1 => "Sheet",
        2 => "Wire",
        3 => "Minimum",
        4 => "General",
        _ => "Body",
    };
    let is_sheet_metal = obj.get_bool("IsSheetMetal").unwrap_or(false);
    let face_count = obj.get_i32("GetFaceCount").unwrap_or(0);
    let edge_count = obj.get_i32("GetEdgeCount").unwrap_or(0);
    let bbox_mm = box_m_to_mm_json(obj.call("GetBodyBox", Vec::new()).ok().and_then(|v| v.as_f64_vec()));

    let mut db_slot = VARIANT::default();
    let material = obj
        .call(
            "GetMaterialPropertyName2",
            vec![VariantGuard::from_str(""), VariantGuard::byref_variant(&mut db_slot)],
        )
        .ok()
        .and_then(|v| v.as_string())
        .unwrap_or_default();
    unsafe {
        let _ = VariantClear(&mut db_slot);
    }

    let mut map = Map::new();
    map.insert("body_name".into(), json!(name));
    map.insert("body_type".into(), json!(body_type));
    map.insert("is_sheet_metal".into(), json!(is_sheet_metal));
    map.insert("face_count".into(), json!(face_count));
    map.insert("edge_count".into(), json!(edge_count));
    if let Some(bb) = bbox_mm {
        map.insert("bbox_mm".into(), bb);
    }
    if !material.is_empty() {
        map.insert("material".into(), json!(material));
    }

    let display = if !name.is_empty() {
        name
    } else {
        body_type.to_string()
    };
    (display, Value::Object(map))
}

// =============================================================================
// Family 5: Dimension (DisplayDimension -> IDimension + Tolerance + Equation)
// =============================================================================
fn enrich_dimension(obj: &DispObj, eq_map: Option<&HashMap<String, String>>) -> (String, Value) {
    let dim = obj
        .call("GetDimension2", vec![VariantGuard::from_i32(0)])
        .ok()
        .and_then(|v| v.as_dispatch())
        .unwrap_or_else(|| obj.clone());

    let full_name = dim.get_str("FullName");
    let name = dim.get_str("Name");
    let sv = dim.get_f64("SystemValue").unwrap_or(0.0);
    let dtype = dim.get_i32("GetType").unwrap_or(0);
    let (value, unit) = if dtype == 1 {
        (round_dec(sv * 180.0 / std::f64::consts::PI, 3), "deg")
    } else {
        (round_dec(sv * 1000.0, 4), "mm")
    };

    // swDimensionDrivenState_e: 1 = Driven (reference), 2 = Driving
    let driven_state = dim.get_i32("DrivenState").unwrap_or(2);
    let is_driven = driven_state == 1;

    let mut tol_val = Value::Null;
    if let Some(tol) = dim.get_disp("Tolerance") {
        let tol_type_id = tol.get_i32("Type").unwrap_or(0);
        if tol_type_id != 0 {
            let tol_type = match tol_type_id {
                1 => "Basic",
                2 => "Bilateral",
                3 => "Limit",
                4 => "Symmetric",
                5 => "Min",
                6 => "Max",
                7 => "Fit",
                8 => "FitWithTol",
                9 => "FitTolOnly",
                _ => "Other",
            };
            let mut upper_mm = 0.0;
            let mut lower_mm = 0.0;
            if let Ok(min_res) = tol.call("GetMinValue", Vec::new()) {
                if let Some(v) = min_res.as_f64() {
                    lower_mm = round_dec(v * 1000.0, 4);
                }
            }
            if let Ok(max_res) = tol.call("GetMaxValue", Vec::new()) {
                if let Some(v) = max_res.as_f64() {
                    upper_mm = round_dec(v * 1000.0, 4);
                }
            }
            tol_val = json!({
                "type": tol_type,
                "upper_mm": upper_mm,
                "lower_mm": lower_mm,
            });
        }
    }

    let eq_rhs = lookup_equation_rhs(eq_map, &full_name);
    let display = if !full_name.is_empty() {
        format!("{full_name} = {value} {unit}")
    } else {
        format!("{value} {unit}")
    };

    let details = json!({
        "full_name": full_name,
        "name": name,
        "value": value,
        "unit": unit,
        "is_driven": is_driven,
        "tolerance": tol_val,
        "equation_rhs": eq_rhs,
    });
    (display, details)
}

// =============================================================================
// Family 6: Assembly (COMPONENT, MATE, COMPPATTERN, MATEGROUP)
// =============================================================================
fn enrich_assembly(obj: &DispObj, type_id: i32) -> (String, Value) {
    if type_id == 20 {
        // swSelCOMPONENTS -> IComponent2
        let name = obj.get_str("Name2");
        let path = obj.get_str("GetPathName");
        let config = obj.get_str("ReferencedConfiguration");
        let suppressed = obj.get_bool("IsSuppressed").unwrap_or(false);
        let is_fixed = obj.get_bool("IsFixed").unwrap_or(false);
        let is_virtual = obj.get_bool("IsVirtual").unwrap_or(false);
        let child_count = obj
            .call("GetChildren", Vec::new())
            .ok()
            .and_then(|v| v.as_dispatch_vec())
            .map(|v| v.len())
            .unwrap_or(0);
        let display = name.rsplit('/').next().unwrap_or(&name).to_string();
        return (
            display,
            json!({
                "name": name,
                "path": path,
                "config": config,
                "suppressed": suppressed,
                "is_fixed": is_fixed,
                "is_virtual": is_virtual,
                "child_count": child_count,
            }),
        );
    }

    // Mates (21 / 34) & MateGroup / ComponentPattern
    let feat_name = obj.get_str("Name");
    let feat_type = obj.get_str("GetTypeName2");
    let mate_obj = obj.get_disp("GetSpecificFeature2").unwrap_or_else(|| obj.clone());
    let mate_type_id = mate_obj.get_i32("Type").unwrap_or(-1);
    let mate_type = match mate_type_id {
        0 => "Coincident",
        1 => "Concentric",
        2 => "Perpendicular",
        3 => "Parallel",
        4 => "Tangent",
        5 => "Distance",
        6 => "Angle",
        8 => "Symmetric",
        9 => "CamFollower",
        10 => "Gear",
        11 => "Width",
        12 => "LockToSketch",
        13 => "RackPinion",
        14 => "MaxMate",
        15 => "Path",
        16 => "Lock",
        17 => "Screw",
        18 => "LinearCoupler",
        19 => "UniversalJoint",
        20 => "Coordinate",
        21 => "Slot",
        22 => "Hinge",
        _ => feat_type.as_str(),
    };
    let align_id = mate_obj.get_i32("Alignment").unwrap_or(-1);
    let alignment = match align_id {
        0 => "Aligned",
        1 => "AntiAligned",
        2 => "Closest",
        _ => "Unknown",
    };

    let suppressed = obj
        .call(
            "IsSuppressed2",
            vec![VariantGuard::from_i32(1), VariantGuard::empty()],
        )
        .ok()
        .and_then(|v| v.as_bool_vec().and_then(|b| b.first().copied()).or_else(|| v.as_bool()))
        .unwrap_or(false);
    let mut is_warn = VARIANT_FALSE;
    let error_code = obj
        .call("GetErrorCode2", vec![VariantGuard::byref_bool(&mut is_warn)])
        .ok()
        .and_then(|v| v.as_i32())
        .unwrap_or(0);

    let mut mate_entities = Vec::new();
    let entity_count = mate_obj.get_i32("GetMateEntityCount").unwrap_or(0).max(0);
    for ei in 0..entity_count {
        if let Some(me) = mate_obj
            .call("MateEntity", vec![VariantGuard::from_i32(ei)])
            .ok()
            .and_then(|v| v.as_dispatch())
        {
            let comp_name = me
                .get_disp("ReferenceComponent")
                .map(|c| c.get_str("Name2"))
                .unwrap_or_default();
            let ent_type = me.get_i32("ReferenceType2").unwrap_or(-1);
            mate_entities.push(json!({
                "component": comp_name,
                "reference_type_id": ent_type,
            }));
        }
    }

    let display = if !feat_name.is_empty() {
        feat_name.clone()
    } else {
        mate_type.to_string()
    };
    (
        display,
        json!({
            "name": feat_name,
            "mate_type": mate_type,
            "alignment": alignment,
            "suppressed": suppressed,
            "error_code": error_code,
            "mate_entities": mate_entities,
        }),
    )
}

// =============================================================================
// Family 7: Drawing Views, Sheets & Annotations
// =============================================================================
fn enrich_drawing_annotation(obj: &DispObj, type_id: i32) -> (String, Value) {
    let mut map = Map::new();
    match type_id {
        12 => {
            // swSelDRAWINGVIEWS -> IView
            let view_name = obj.get_str("Name");
            let scale = obj
                .get("ScaleRatio")
                .ok()
                .and_then(|v| v.as_f64_vec())
                .filter(|s| s.len() >= 2)
                .map(|s| format!("{}:{}", round_dec(s[0], 3), round_dec(s[1], 3)))
                .unwrap_or_default();
            let ref_path = obj
                .get_disp("ReferencedDocument")
                .map(|d| d.get_str("GetPathName"))
                .unwrap_or_default();
            let ref_cfg = obj.get_str("ReferencedConfiguration");
            map.insert("view_name".into(), json!(view_name));
            if !scale.is_empty() {
                map.insert("scale".into(), json!(scale));
            }
            map.insert("referenced_model_path".into(), json!(ref_path));
            map.insert("referenced_config".into(), json!(ref_cfg));
            (view_name, Value::Object(map))
        }
        19 => {
            // swSelSHEETS -> ISheet
            let name = obj.get_str("GetName");
            map.insert("view_name".into(), json!(name));
            map.insert("symbol_type".into(), json!("Sheet"));
            (name, Value::Object(map))
        }
        13 => {
            // swSelGTOLS -> IGtol
            let frame_count = obj.get_i32("GetFrameCount").unwrap_or(0).max(0);
            let mut frames = Vec::new();
            for fi in 1..=frame_count {
                let sym = obj
                    .call("GetFrameSymbols3", vec![VariantGuard::from_i32(fi)])
                    .ok()
                    .and_then(|v| v.as_string())
                    .unwrap_or_default();
                let vals = obj
                    .call("GetFrameValues", vec![VariantGuard::from_i32(fi)])
                    .ok()
                    .and_then(|v| v.as_string_vec())
                    .unwrap_or_default();
                frames.push(json!({ "frame": fi, "symbol": sym, "values": vals }));
            }
            let text = obj.get_str("GetText");
            map.insert("symbol_type".into(), json!("GTol"));
            if !text.is_empty() {
                map.insert("text".into(), json!(text));
            }
            map.insert("gtol_frames".into(), Value::Array(frames));
            let display = if !text.is_empty() {
                text
            } else {
                "形位公差 (GTol)".to_string()
            };
            (display, Value::Object(map))
        }
        15 => {
            // swSelNOTES -> INote
            let text = obj.get_str("GetText");
            map.insert("symbol_type".into(), json!("Note"));
            map.insert("text".into(), json!(text));
            let display = if !text.is_empty() {
                text.lines().next().unwrap_or(&text).trim().to_string()
            } else {
                "注释 (Note)".to_string()
            };
            (display, Value::Object(map))
        }
        _ => {
            let sym_type = sw_select_type_meta(type_id).0;
            let text = obj
                .get_str("GetText")
                .or_if_empty(|| obj.get_str("GetLabel"))
                .or_if_empty(|| obj.get_str("Name"));
            map.insert("symbol_type".into(), json!(sym_type));
            if !text.is_empty() {
                map.insert("text".into(), json!(text));
            }
            let display = if !text.is_empty() {
                text
            } else {
                sym_type.to_string()
            };
            (display, Value::Object(map))
        }
    }
}

// =============================================================================
// Family 8: Generic Object Fallback (zero errors, zero dropped objects)
// =============================================================================
fn enrich_generic_object(obj: &DispObj) -> (String, Value) {
    let com_type_hint = obj.com_type_name().unwrap_or_default();
    let display_name = obj
        .get_str("Name")
        .or_if_empty(|| obj.get_str("Name2"))
        .or_if_empty(|| obj.get_str("FullName"))
        .or_if_empty(|| obj.get_str("GetName"))
        .or_if_empty(|| obj.get_str("GetText"))
        .or_if_empty(|| com_type_hint.clone());
    let details = json!({
        "com_type_hint": com_type_hint,
    });
    (display_name, details)
}

trait StrFallbackExt {
    fn or_if_empty<F: FnOnce() -> String>(self, f: F) -> String;
}

impl StrFallbackExt for String {
    fn or_if_empty<F: FnOnce() -> String>(self, f: F) -> String {
        if self.trim().is_empty() {
            f()
        } else {
            self
        }
    }
}

#[derive(Default)]
struct DocStageTimings {
    bbox_ms: u64,
    custom_props_ms: u64,
    whats_wrong_ms: u64,
}

// =============================================================================
// Layer 3: O(1) Document-Level Context (FR-3)
// =============================================================================
#[allow(clippy::too_many_arguments)]
fn collect_doc_context(
    doc: &DispObj,
    ext: Option<&DispObj>,
    doc_title: String,
    doc_path: String,
    doc_type: String,
    doc_type_num: i32,
    equation_count: usize,
    skip_flags: crate::pick::adapters::solidworks::AdaptiveSkipFlags,
    hard_deadline: Instant,
) -> (SwDocContext, DocStageTimings) {
    let mut timings = DocStageTimings::default();

    let active_config = doc
        .get_disp("ConfigurationManager")
        .and_then(|cm| cm.get_disp("ActiveConfiguration"))
        .map(|ac| ac.get_str("Name"))
        .unwrap_or_default();

    let config_names = doc
        .call("GetConfigurationNames", Vec::new())
        .ok()
        .and_then(|v| v.as_string_vec())
        .map(|list| list.into_iter().take(SPEC_MAX_CONFIG_NAMES).collect())
        .unwrap_or_default();

    let is_dirty = doc.get_bool("GetSaveFlag").unwrap_or(false);

    // Edit state: active sketch + assembly in-context component edit
    let active_sketch_name = doc
        .get_disp("SketchManager")
        .and_then(|sm| sm.get_disp("ActiveSketch"))
        .map(|sk| {
            sk.get_str("Name")
                .or_if_empty(|| sk.get_disp("GetFeature").map(|f| f.get_str("Name")).unwrap_or_default())
        })
        .unwrap_or_default();
    let in_sketch_edit = !active_sketch_name.is_empty();

    let editing_component = if doc_type_num == 2 {
        doc.call("GetEditTarget2", Vec::new())
            .ok()
            .and_then(|v| v.as_dispatch())
            .map(|c| c.get_str("Name2").or_if_empty(|| c.get_str("GetTitle")))
            .filter(|n| !n.eq_ignore_ascii_case(&doc_title))
            .unwrap_or_default()
    } else {
        String::new()
    };
    let in_component_edit = !editing_component.is_empty();

    // Document units
    let len_pref = doc
        .call(
            "GetUserPreferenceIntegerValue",
            vec![VariantGuard::from_i32(SW_UNITS_LINEAR)],
        )
        .ok()
        .and_then(|v| v.as_i32())
        .unwrap_or(0);
    let length_unit = match len_pref {
        0 => "mm",
        1 => "cm",
        2 => "m",
        3..=5 => "in",
        _ => "mm",
    }
    .to_string();
    let ang_pref = doc
        .call(
            "GetUserPreferenceIntegerValue",
            vec![VariantGuard::from_i32(SW_UNITS_ANGULAR)],
        )
        .ok()
        .and_then(|v| v.as_i32())
        .unwrap_or(0);
    let angle_unit = match ang_pref {
        2 => "rad",
        _ => "deg",
    }
    .to_string();

    // Solid / surface body counts (Part docs: O(1) GetBodies2)
    let (solid_body_count, surface_body_count) = if doc_type_num == 1 {
        let sc = doc
            .call(
                "GetBodies2",
                vec![VariantGuard::from_i32(0), VariantGuard::from_bool(false)],
            )
            .ok()
            .and_then(|v| v.as_dispatch_vec())
            .map(|v| v.len())
            .unwrap_or(0);
        let sfc = doc
            .call(
                "GetBodies2",
                vec![VariantGuard::from_i32(1), VariantGuard::from_bool(false)],
            )
            .ok()
            .and_then(|v| v.as_dispatch_vec())
            .map(|v| v.len())
            .unwrap_or(0);
        (sc, sfc)
    } else {
        (0, 0)
    };

    // Overall model bounding box (in mm), guarded by SwAdaptiveProfiler on huge assemblies
    let bbox_mm = if !skip_flags.skip_bbox && Instant::now() < hard_deadline {
        let t0 = Instant::now();
        let raw = match doc_type_num {
            1 => doc
                .call("GetPartBox", vec![VariantGuard::from_bool(true)])
                .ok()
                .and_then(|v| v.as_f64_vec()),
            2 => doc
                .call("GetBox", vec![VariantGuard::from_i32(0)])
                .ok()
                .and_then(|v| v.as_f64_vec()),
            _ => None,
        };
        timings.bbox_ms = t0.elapsed().as_millis() as u64;
        raw.filter(|b| b.len() >= 6).map(|b| {
            [
                round_dec(b[0] * 1000.0, 3),
                round_dec(b[1] * 1000.0, 3),
                round_dec(b[2] * 1000.0, 3),
                round_dec(b[3] * 1000.0, 3),
                round_dec(b[4] * 1000.0, 3),
                round_dec(b[5] * 1000.0, 3),
            ]
        })
    } else {
        None
    };

    // O(1) Error/Warning features via IModelDocExtension::GetWhatsWrongCount + GetWhatsWrong
    // Zero feature-tree iteration, zero magic cutoff!
    let (error_feature_count, error_features) =
        if !skip_flags.skip_whats_wrong && Instant::now() < hard_deadline {
            let t0 = Instant::now();
            let res = ext
                .map(collect_whats_wrong_o1)
                .unwrap_or((0, Vec::new()));
            timings.whats_wrong_ms = t0.elapsed().as_millis() as u64;
            res
        } else {
            (0, Vec::new())
        };

    // Custom properties (active configuration merged over document-level, up to 20 non-empty)
    let custom_properties =
        if !skip_flags.skip_custom_props && Instant::now() < hard_deadline {
            let t0 = Instant::now();
            let props = ext
                .map(|e| collect_custom_properties(e, &active_config))
                .unwrap_or_default();
            timings.custom_props_ms = t0.elapsed().as_millis() as u64;
            props
        } else {
            BTreeMap::new()
        };

    let ctx = SwDocContext {
        doc: SwDocInfo {
            title: doc_title,
            path: doc_path,
            doc_type,
            active_config,
            config_names,
            is_dirty,
        },
        edit_state: SwEditState {
            in_sketch_edit,
            active_sketch_name,
            in_component_edit,
            editing_component,
        },
        units: SwUnits {
            length: length_unit,
            angle: angle_unit,
        },
        model_summary: SwModelSummary {
            solid_body_count,
            surface_body_count,
            bbox_mm,
            equation_count,
            error_feature_count,
            error_features,
        },
        custom_properties,
    };

    (ctx, timings)
}

fn collect_whats_wrong_o1(ext: &DispObj) -> (usize, Vec<String>) {
    let count = ext.get_i32("GetWhatsWrongCount").unwrap_or(0).max(0) as usize;
    if count == 0 {
        return (0, Vec::new());
    }
    let mut features_var = VARIANT::default();
    let mut codes_var = VARIANT::default();
    let mut warns_var = VARIANT::default();
    let ok = ext
        .call(
            "GetWhatsWrong",
            vec![
                VariantGuard::byref_variant(&mut features_var),
                VariantGuard::byref_variant(&mut codes_var),
                VariantGuard::byref_variant(&mut warns_var),
            ],
        )
        .ok()
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let f_guard = VariantGuard(features_var);
    let _c_guard = VariantGuard(codes_var);
    let _w_guard = VariantGuard(warns_var);

    if !ok {
        return (count, Vec::new());
    }
    let names = f_guard
        .as_dispatch_vec()
        .map(|feats| {
            feats
                .into_iter()
                .take(SPEC_MAX_ERROR_FEATURES)
                .map(|f| f.get_str("Name"))
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    (count, names)
}

fn collect_custom_properties(ext: &DispObj, active_config: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    // Read document-level first, then active configuration overrides
    let scopes: Vec<&str> = if active_config.is_empty() {
        vec![""]
    } else {
        vec!["", active_config]
    };

    for scope in scopes {
        let Some(mgr) = ext
            .get_with("CustomPropertyManager", vec![VariantGuard::from_str(scope)])
            .ok()
            .and_then(|v| v.as_dispatch())
        else {
            continue;
        };
        let mut names_v = VARIANT::default();
        let mut types_v = VARIANT::default();
        let mut vals_v = VARIANT::default();
        let mut resolved_v = VARIANT::default();
        let mut linked_v = VARIANT::default();
        let _ = mgr.call(
            "GetAll3",
            vec![
                VariantGuard::byref_variant(&mut names_v),
                VariantGuard::byref_variant(&mut types_v),
                VariantGuard::byref_variant(&mut vals_v),
                VariantGuard::byref_variant(&mut resolved_v),
                VariantGuard::byref_variant(&mut linked_v),
            ],
        );
        let g_names = VariantGuard(names_v);
        let _g_types = VariantGuard(types_v);
        let g_vals = VariantGuard(vals_v);
        let g_resolved = VariantGuard(resolved_v);
        let _g_linked = VariantGuard(linked_v);

        let names = g_names.as_string_vec().unwrap_or_default();
        let vals = g_vals.as_string_vec().unwrap_or_default();
        let resolved = g_resolved.as_string_vec().unwrap_or_default();

        for (i, k) in names.into_iter().enumerate() {
            let key = k.trim().to_string();
            if key.is_empty() {
                continue;
            }
            let val = resolved
                .get(i)
                .filter(|s| !s.trim().is_empty())
                .or_else(|| vals.get(i))
                .map(|s| s.trim().to_string())
                .unwrap_or_default();
            if val.is_empty() {
                continue;
            }
            if out.contains_key(&key) || out.len() < SPEC_MAX_CUSTOM_PROPERTIES {
                out.insert(key, val);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::SAFEARRAYBOUND;
    use windows::Win32::System::Ole::{
        SafeArrayCreate, SafeArrayCreateVector, SafeArrayDestroy, SafeArrayPutElement,
    };

    struct OwnedSafeArray(*mut SAFEARRAY);

    impl Drop for OwnedSafeArray {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = SafeArrayDestroy(self.0);
                }
            }
        }
    }

    fn variant_from_safearray(elem_vt: VARENUM, psa: *mut SAFEARRAY) -> VariantGuard {
        VariantGuard(VARIANT {
            Anonymous: VARIANT_0 {
                Anonymous: ManuallyDrop::new(VARIANT_0_0 {
                    vt: VARENUM(VT_ARRAY.0 | elem_vt.0),
                    wReserved1: 0,
                    wReserved2: 0,
                    wReserved3: 0,
                    Anonymous: VARIANT_0_0_0 { parray: psa },
                }),
            },
        })
    }

    fn variant_from_byref_safearray(elem_vt: VARENUM, pparray: *mut *mut SAFEARRAY) -> VariantGuard {
        VariantGuard(VARIANT {
            Anonymous: VARIANT_0 {
                Anonymous: ManuallyDrop::new(VARIANT_0_0 {
                    vt: VARENUM(VT_ARRAY.0 | VT_BYREF.0 | elem_vt.0),
                    wReserved1: 0,
                    wReserved2: 0,
                    wReserved3: 0,
                    Anonymous: VARIANT_0_0_0 { pparray },
                }),
            },
        })
    }

    fn make_copy_safearray<T: Copy>(elem_vt: VARENUM, lbound: i32, items: &[T]) -> VariantGuard {
        unsafe {
            let psa = SafeArrayCreateVector(elem_vt, lbound, items.len() as u32);
            assert!(!psa.is_null(), "SafeArrayCreateVector returned null");
            if !items.is_empty() {
                let mut data: *mut std::ffi::c_void = std::ptr::null_mut();
                SafeArrayAccessData(psa, &mut data).expect("SafeArrayAccessData");
                assert!(!data.is_null());
                std::ptr::copy_nonoverlapping(items.as_ptr(), data as *mut T, items.len());
                SafeArrayUnaccessData(psa).expect("SafeArrayUnaccessData");
            }
            variant_from_safearray(elem_vt, psa)
        }
    }

    fn make_variant_safearray(items: &[VariantGuard]) -> VariantGuard {
        unsafe {
            let psa = SafeArrayCreateVector(VT_VARIANT, 0, items.len() as u32);
            assert!(!psa.is_null());
            for (i, item) in items.iter().enumerate() {
                let idx = i as i32;
                SafeArrayPutElement(psa, &idx, (&item.0 as *const VARIANT).cast())
                    .expect("SafeArrayPutElement(VT_VARIANT)");
            }
            variant_from_safearray(VT_VARIANT, psa)
        }
    }

    fn make_bstr_safearray(items: &[&str]) -> VariantGuard {
        unsafe {
            let psa = SafeArrayCreateVector(VT_BSTR, 0, items.len() as u32);
            assert!(!psa.is_null());
            for (i, s) in items.iter().enumerate() {
                let idx = i as i32;
                let bstr = BSTR::from(*s);
                SafeArrayPutElement(psa, &idx, bstr.as_ptr().cast())
                    .expect("SafeArrayPutElement(VT_BSTR)");
            }
            variant_from_safearray(VT_BSTR, psa)
        }
    }

    fn make_i16_variant(v: i16) -> VariantGuard {
        VariantGuard(VARIANT {
            Anonymous: VARIANT_0 {
                Anonymous: ManuallyDrop::new(VARIANT_0_0 {
                    vt: VT_I2,
                    wReserved1: 0,
                    wReserved2: 0,
                    wReserved3: 0,
                    Anonymous: VARIANT_0_0_0 { iVal: v },
                }),
            },
        })
    }

    fn make_u8_variant(v: u8) -> VariantGuard {
        VariantGuard(VARIANT {
            Anonymous: VARIANT_0 {
                Anonymous: ManuallyDrop::new(VARIANT_0_0 {
                    vt: VT_UI1,
                    wReserved1: 0,
                    wReserved2: 0,
                    wReserved3: 0,
                    Anonymous: VARIANT_0_0_0 { bVal: v },
                }),
            },
        })
    }

    fn make_f32_variant(v: f32) -> VariantGuard {
        VariantGuard(VARIANT {
            Anonymous: VARIANT_0 {
                Anonymous: ManuallyDrop::new(VARIANT_0_0 {
                    vt: VT_R4,
                    wReserved1: 0,
                    wReserved2: 0,
                    wReserved3: 0,
                    Anonymous: VARIANT_0_0_0 { fltVal: v },
                }),
            },
        })
    }

    #[test]
    fn round_dec_and_com_busy_hresult_contracts() {
        assert_eq!(round_dec(1.23456, 3), 1.235);
        assert_eq!(round_dec(-0.0049, 2), 0.0);
        assert_eq!(round_dec(f64::NAN, 2), 0.0);
        assert_eq!(round_dec(f64::INFINITY, 2), 0.0);

        assert!(is_com_busy_hresult(RPC_E_CALL_REJECTED_CODE));
        assert!(is_com_busy_hresult(RPC_E_SERVERCALL_RETRYLATER_CODE));
        assert!(!is_com_busy_hresult(0));
        assert!(!is_com_busy_hresult(-2147467259)); // E_FAIL
    }

    #[test]
    fn variant_guard_scalar_and_null_safearray_contracts() {
        let empty = VariantGuard::empty();
        assert_eq!(empty.as_string(), None);
        assert_eq!(empty.as_i32(), None);
        assert_eq!(empty.as_f64(), None);
        assert_eq!(empty.as_bool(), None);
        assert!(empty.as_dispatch().is_none());
        assert!(empty.safearray_ptr().is_none());
        assert_eq!(empty.as_bytes(), None);
        assert_eq!(empty.as_f64_vec(), None);
        assert_eq!(empty.as_bool_vec(), None);
        assert_eq!(empty.as_string_vec(), None);
        assert!(empty.as_dispatch_vec().is_none());

        assert_eq!(VariantGuard::from_i32(-7).as_i32(), Some(-7));
        assert_eq!(VariantGuard::from_i32(42).as_string().as_deref(), Some("42"));
        assert_eq!(VariantGuard::from_f64(2.5).as_f64(), Some(2.5));
        assert_eq!(VariantGuard::from_bool(true).as_bool(), Some(true));
        assert_eq!(VariantGuard::from_bool(false).as_i32(), Some(0));
        assert_eq!(VariantGuard::from_str("Face1").as_string().as_deref(), Some("Face1"));

        let null_parray = variant_from_safearray(VT_UI1, std::ptr::null_mut());
        assert!(null_parray.safearray_ptr().is_none());
        assert_eq!(null_parray.as_bytes(), None);

        let null_pparray = variant_from_byref_safearray(VT_UI1, std::ptr::null_mut());
        assert!(null_pparray.safearray_ptr().is_none());
        assert_eq!(null_pparray.as_bytes(), None);

        let mut null_slot: *mut SAFEARRAY = std::ptr::null_mut();
        let byref_null = variant_from_byref_safearray(VT_R8, &mut null_slot);
        assert!(byref_null.safearray_ptr().is_none());
        assert_eq!(byref_null.as_f64_vec(), None);
    }

    #[test]
    fn safearray_as_bytes_characterization() {
        let direct = make_copy_safearray(VT_UI1, 0, &[0x01u8, 0x7F, 0xFF]);
        assert_eq!(direct.as_bytes(), Some(vec![0x01, 0x7F, 0xFF]));

        let one_based = make_copy_safearray(VT_UI1, 1, &[0xAAu8, 0xBB]);
        assert_eq!(one_based.as_bytes(), Some(vec![0xAA, 0xBB]));

        let empty = make_copy_safearray::<u8>(VT_UI1, 0, &[]);
        assert_eq!(empty.as_bytes(), Some(Vec::new()));

        let items = [
            make_u8_variant(0x12),
            VariantGuard::from_i32(0x134),
            make_i16_variant(0x256),
            VariantGuard::from_str("ignored"),
        ];
        let boxed = make_variant_safearray(&items);
        assert_eq!(boxed.as_bytes(), Some(vec![0x12, 0x34, 0x56]));

        let wrong_vt = make_copy_safearray(VT_R8, 0, &[1.0f64]);
        assert_eq!(wrong_vt.as_bytes(), None);

        let owned = OwnedSafeArray(unsafe {
            let psa = SafeArrayCreateVector(VT_UI1, 0, 2);
            assert!(!psa.is_null());
            let mut data: *mut std::ffi::c_void = std::ptr::null_mut();
            SafeArrayAccessData(psa, &mut data).expect("SafeArrayAccessData");
            std::ptr::copy_nonoverlapping([9u8, 8u8].as_ptr(), data as *mut u8, 2);
            SafeArrayUnaccessData(psa).expect("SafeArrayUnaccessData");
            psa
        });
        let mut slot = owned.0;
        let byref = variant_from_byref_safearray(VT_UI1, &mut slot);
        assert_eq!(byref.as_bytes(), Some(vec![9, 8]));
    }

    #[test]
    fn safearray_as_f64_vec_characterization() {
        let r8 = make_copy_safearray(VT_R8, 0, &[1.25f64, -2.5, 3.0]);
        assert_eq!(r8.as_f64_vec(), Some(vec![1.25, -2.5, 3.0]));

        let r4 = make_copy_safearray(VT_R4, 0, &[1.5f32, -0.25]);
        assert_eq!(r4.as_f64_vec(), Some(vec![1.5, -0.25]));

        let empty = make_copy_safearray::<f64>(VT_R8, 0, &[]);
        assert_eq!(empty.as_f64_vec(), Some(Vec::new()));

        let items = [
            VariantGuard::from_f64(4.5),
            make_f32_variant(0.5),
            VariantGuard::from_i32(-3),
            make_i16_variant(7),
            VariantGuard::from_str("skip"),
        ];
        let boxed = make_variant_safearray(&items);
        assert_eq!(boxed.as_f64_vec(), Some(vec![4.5, 0.5, -3.0, 7.0]));

        let wrong_vt = make_bstr_safearray(&["abc"]);
        assert_eq!(wrong_vt.as_f64_vec(), None);
    }

    #[test]
    fn safearray_as_bool_vec_characterization() {
        let direct = make_copy_safearray(VT_BOOL, 0, &[VARIANT_TRUE, VARIANT_FALSE, VARIANT_TRUE]);
        assert_eq!(direct.as_bool_vec(), Some(vec![true, false, true]));

        let empty = make_copy_safearray::<VARIANT_BOOL>(VT_BOOL, 0, &[]);
        assert_eq!(empty.as_bool_vec(), Some(Vec::new()));

        let items = [
            VariantGuard::from_bool(true),
            VariantGuard::from_i32(5),
            VariantGuard::from_i32(0),
            VariantGuard::from_str("fallback_false"),
        ];
        let boxed = make_variant_safearray(&items);
        assert_eq!(boxed.as_bool_vec(), Some(vec![true, true, false, false]));

        let wrong_vt = make_copy_safearray(VT_R8, 0, &[1.0f64]);
        assert_eq!(wrong_vt.as_bool_vec(), None);
    }

    #[test]
    fn safearray_as_string_vec_characterization() {
        let direct = make_bstr_safearray(&["Sketch1", "凸台-拉伸1"]);
        assert_eq!(
            direct.as_string_vec(),
            Some(vec!["Sketch1".to_string(), "凸台-拉伸1".to_string()])
        );

        let empty = make_bstr_safearray(&[]);
        assert_eq!(empty.as_string_vec(), Some(Vec::new()));

        let items = [
            VariantGuard::from_str("Face"),
            VariantGuard::from_i32(42),
            VariantGuard::from_f64(3.5),
            VariantGuard::from_bool(true),
        ];
        let boxed = make_variant_safearray(&items);
        assert_eq!(
            boxed.as_string_vec(),
            Some(vec!["Face".to_string(), "42".to_string(), "3.5".to_string()])
        );

        let wrong_vt = make_copy_safearray(VT_UI1, 0, &[1u8]);
        assert_eq!(wrong_vt.as_string_vec(), None);
    }

    #[test]
    fn safearray_as_dispatch_vec_characterization() {
        let empty_disp = variant_from_safearray(VT_DISPATCH, unsafe {
            let psa = SafeArrayCreateVector(VT_DISPATCH, 0, 0);
            assert!(!psa.is_null());
            psa
        });
        assert_eq!(empty_disp.as_dispatch_vec().map(|v| v.len()), Some(0));

        let null_slots = variant_from_safearray(VT_DISPATCH, unsafe {
            let psa = SafeArrayCreateVector(VT_DISPATCH, 0, 2);
            assert!(!psa.is_null());
            psa
        });
        assert_eq!(null_slots.as_dispatch_vec().map(|v| v.len()), Some(0));

        let empty_var = make_variant_safearray(&[]);
        assert_eq!(empty_var.as_dispatch_vec().map(|v| v.len()), Some(0));

        let wrong_vt = make_copy_safearray(VT_I4, 0, &[1i32, 2]);
        assert!(wrong_vt.as_dispatch_vec().is_none());
    }

    #[test]
    fn safearray_1d_len_and_checked_slice_safety_guards() {
        assert_eq!(safearray_1d_len(0, 0, 2), None);
        assert_eq!(safearray_1d_len(2, 0, 2), None);
        assert_eq!(safearray_1d_len(1, 0, -1), Some(0));
        assert_eq!(safearray_1d_len(1, 5, 2), Some(0));
        assert_eq!(safearray_1d_len(1, i32::MAX, i32::MIN), Some(0));
        assert_eq!(safearray_1d_len(1, -5, -5), Some(1));
        assert_eq!(safearray_1d_len(1, 1, 3), Some(3));
        assert_eq!(
            safearray_1d_len(1, i32::MIN, i32::MAX),
            usize::try_from(i64::from(u32::MAX) + 1).ok()
        );

        unsafe {
            assert_eq!(checked_slice::<f64>(std::ptr::null(), 0), Some(&[][..]));
            assert_eq!(checked_slice::<f64>(std::ptr::null(), 2), None);

            let aligned = [1.5f64, 2.5f64];
            let base = aligned.as_ptr() as *const u8;
            assert_eq!(
                checked_slice::<f64>(base.cast(), 2),
                Some(&[1.5f64, 2.5f64][..])
            );
            assert_eq!(checked_slice::<f64>(base.add(1).cast(), 1), None);
            assert_eq!(checked_slice::<f64>(base.cast(), usize::MAX), None);
            assert!(SafeArrayView::lock_1d(std::ptr::null_mut()).is_none());
        }
    }

    #[test]
    fn safearray_rejects_multidimensional_arrays() {
        let make_2d = |vt: VARENUM| {
            let bounds = [
                SAFEARRAYBOUND {
                    cElements: 2,
                    lLbound: 0,
                },
                SAFEARRAYBOUND {
                    cElements: 3,
                    lLbound: 0,
                },
            ];
            let psa = unsafe { SafeArrayCreate(vt, 2, bounds.as_ptr()) };
            assert!(!psa.is_null());
            assert_eq!(unsafe { SafeArrayGetDim(psa) }, 2);
            variant_from_safearray(vt, psa)
        };

        assert_eq!(make_2d(VT_UI1).as_bytes(), None);
        assert_eq!(make_2d(VT_R8).as_f64_vec(), None);
        assert_eq!(make_2d(VT_BOOL).as_bool_vec(), None);
        assert_eq!(make_2d(VT_BSTR).as_string_vec(), None);
        assert!(make_2d(VT_DISPATCH).as_dispatch_vec().is_none());
    }

    fn make_ortho_transform(r: [f64; 9], t: [f64; 3], scale_px_per_m: f64) -> [f64; 16] {
        [
            r[0], r[1], r[2], //
            r[3], r[4], r[5], //
            r[6], r[7], r[8], //
            t[0], t[1], t[2], //
            scale_px_per_m, 0.0, 0.0, 0.0,
        ]
    }

    fn make_euler_rotation(yaw_rad: f64, pitch_rad: f64) -> [f64; 9] {
        // Right-handed rotation R = Ry(yaw) * Rx(pitch), stored row-major, with Y-down screen flip.
        let (sy, cy) = yaw_rad.sin_cos();
        let (sp, cp) = pitch_rad.sin_cos();
        // Basis rows after Y-down view reflection:
        //   row0 = [cy, sy*sp, -sy*cp]
        //   row1 = [0, -cp, -sp]
        //   row2 = [sy, -cy*sp, cy*cp]
        [
            cy, sy * sp, -sy * cp, //
            0.0, -cp, -sp, //
            sy, -cy * sp, cy * cp,
        ]
    }

    #[test]
    fn dip_tolerance_scales_with_dpi_and_viewport_scale_into_model_radius() {
        let xf_1000 = make_ortho_transform(
            [1.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, -1.0],
            [640.0, 360.0, 0.0],
            1000.0, // 1000 px/m => 1 px = 1 mm
        );
        let xf_2500 = make_ortho_transform(
            [1.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, -1.0],
            [640.0, 360.0, 0.0],
            2500.0, // 2.5x zoomed in
        );

        // 100% DPI, 7dip at 1000 px/m => 7px => 0.007 m (7 mm)
        let r_100 = dip_tolerance_to_model_radius_m(7.0, 1.0, 1000.0).unwrap();
        assert!((r_100 - 0.007).abs() < 1e-12);

        // 150% DPI, 7dip at 1000 px/m => 10.5px => 0.0105 m
        let r_150 = dip_tolerance_to_model_radius_m(7.0, 1.5, 1000.0).unwrap();
        assert!((r_150 - 0.0105).abs() < 1e-12);

        // 200% DPI, 7dip at 2500 px/m => 14px / 2500 => 0.0056 m
        let r_200_zoom = dip_tolerance_to_model_radius_m(7.0, 2.0, 2500.0).unwrap();
        assert!((r_200_zoom - 0.0056).abs() < 1e-12);

        // Clamping strictly enforces the 6..=8 dip window on compute_ray_tolerance_from_transform
        let tol_low = compute_ray_tolerance_from_transform(&xf_1000, 1.5, 2.0).unwrap();
        assert_eq!(tol_low.edge_dip, SW_PICK_TOLERANCE_MIN_DIP);
        assert!((tol_low.edge_px - 9.0).abs() < 1e-9);
        assert!((tol_low.edge_radius_m - 0.009).abs() < 1e-12);
        assert!((SW_PICK_TOLERANCE_MIN_DIP..=SW_PICK_TOLERANCE_MAX_DIP).contains(&tol_low.vertex_dip));

        let tol_high = compute_ray_tolerance_from_transform(&xf_2500, 2.0, 20.0).unwrap();
        assert_eq!(tol_high.edge_dip, SW_PICK_TOLERANCE_MAX_DIP);
        assert!((tol_high.edge_px - 16.0).abs() < 1e-9);
        assert!((tol_high.edge_radius_m - (16.0 / 2500.0)).abs() < 1e-12);
        assert!(tol_high.face_radius_m < tol_high.vertex_radius_m);
        assert!(tol_high.vertex_radius_m <= tol_high.edge_radius_m);

        // Degenerate inputs return None safely
        assert_eq!(dip_tolerance_to_model_radius_m(0.0, 1.0, 1000.0), None);
        assert_eq!(dip_tolerance_to_model_radius_m(7.0, 1.0, 0.0), None);
        assert_eq!(dip_tolerance_to_model_radius_m(f64::NAN, 1.0, 1000.0), None);
        assert!(compute_ray_tolerance_from_transform(&[0.0; 16], 1.0, 7.0).is_none());
    }

    #[test]
    fn ray_pick_priority_enforces_vertex_then_edge_6_to_8_dip_then_face() {
        assert_eq!(SW_RAY_PROBE_ORDER, [SW_SEL_VERTEX, SW_SEL_EDGE, SW_SEL_FACE]);
        let xf = make_ortho_transform(
            [1.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, -1.0],
            [500.0, 400.0, 0.0],
            1500.0,
        );
        let tol = compute_ray_tolerance_from_transform(&xf, 1.5, 7.5).unwrap();
        assert_eq!(tol.vertex_dip, 6.5);
        assert_eq!(tol.edge_dip, 7.5);
        assert_eq!(tol.radius_for_select_type(SW_SEL_VERTEX), tol.vertex_radius_m);
        assert_eq!(tol.radius_for_select_type(SW_SEL_EDGE), tol.edge_radius_m);
        assert_eq!(tol.radius_for_select_type(SW_SEL_FACE), tol.face_radius_m);

        // 1. Inside vertex tolerance (4.2dip <= 6.5dip): Vertex(3) beats both Edge(1) and Face(2)
        assert_eq!(
            resolve_ray_pick_priority(Some(4.2), Some(0.8), true, &tol),
            Some(SwRayPickPriorityHit::Vertex)
        );
        assert_eq!(SwRayPickPriorityHit::Vertex.select_type_id(), SW_SEL_VERTEX);

        // 2. Outside vertex tolerance (9.0dip > 6.5dip) but inside edge tolerance (6.8dip <= 7.5dip): Edge(1) beats Face(2)
        assert_eq!(
            resolve_ray_pick_priority(Some(9.0), Some(6.8), true, &tol),
            Some(SwRayPickPriorityHit::Edge)
        );
        assert_eq!(SwRayPickPriorityHit::Edge.select_type_id(), SW_SEL_EDGE);

        // 3. Exactly on edge tolerance boundary (7.5dip): Edge(1) still wins
        assert_eq!(
            resolve_ray_pick_priority(None, Some(7.5), true, &tol),
            Some(SwRayPickPriorityHit::Edge)
        );

        // 4. Cursor away from edges in face center (12.0dip > 7.5dip): Face(2) wins
        assert_eq!(
            resolve_ray_pick_priority(Some(22.0), Some(12.0), true, &tol),
            Some(SwRayPickPriorityHit::Face)
        );
        assert_eq!(SwRayPickPriorityHit::Face.select_type_id(), SW_SEL_FACE);

        // 5. Empty viewport background: None
        assert_eq!(resolve_ray_pick_priority(Some(25.0), Some(18.0), false, &tol), None);

        // 6. Screen-space polyline distance integration at 150% DPI:
        //    10.0 physical px / 1.5 DPI = 6.67 dip <= 7.5 dip => Edge wins;
        //    15.0 physical px / 1.5 DPI = 10.0 dip > 7.5 dip => Face wins.
        let edge_chain = vec![(100.0f32, 200.0f32), (300.0f32, 200.0f32)];
        let d_near_px = point_to_polyline_distance_px((200.0, 210.0), &edge_chain).unwrap();
        let d_far_px = point_to_polyline_distance_px((200.0, 215.0), &edge_chain).unwrap();
        assert_eq!(
            resolve_ray_pick_priority(None, Some(d_near_px / tol.dpi_scale), true, &tol),
            Some(SwRayPickPriorityHit::Edge)
        );
        assert_eq!(
            resolve_ray_pick_priority(None, Some(d_far_px / tol.dpi_scale), true, &tol),
            Some(SwRayPickPriorityHit::Face)
        );
    }

    #[test]
    fn projects_3d_fillet_arc_and_perspective_curve_with_sub_1_5_px_error() {
        // Simulate an isometric-like 3D rotated `IModelView::Transform` on a non-zero viewport origin
        let rot = make_euler_rotation(0.62, 0.44);
        let scale = 2000.0; // 2000 px/m (2 px/mm)
        let origin = (240.0, 110.0);
        let t_view = [520.0, 380.0, -40.0];
        let xf = make_ortho_transform(rot, t_view, scale);

        let vp = SwViewportProjection {
            client_origin_px: origin,
            client_size_px: (1280.0, 720.0),
            dpi_scale: 1.5,
            transform: xf,
            perspective_eye: None,
        };

        // 3D quarter-circle fillet arc (R = 4mm = 0.004m) centered at (0.025, 0.015, 0.010) m
        let r_m = 0.004;
        let center = [0.025, 0.015, 0.010];
        let arc_eval = |t: f64| -> [f64; 3] {
            let theta = t * std::f64::consts::FRAC_PI_2;
            [
                center[0] + r_m * theta.cos(),
                center[1] + r_m * theta.sin(),
                center[2] + 0.002 * t,
            ]
        };

        let sample_n = choose_edge_sample_count("Circle", Some(120.0));
        assert!((SW_EDGE_SAMPLE_MIN..=SW_EDGE_SAMPLE_MAX).contains(&sample_n));
        assert_eq!(choose_edge_sample_count("Line", Some(500.0)), SW_EDGE_SAMPLE_MIN);
        assert!((SW_EDGE_SAMPLE_MIN..=SW_EDGE_SAMPLE_MAX).contains(&choose_edge_sample_count("Spline", Some(900.0))));

        let geom = sample_and_project_curve_to_edge_chain(&vp, sample_n, None, |t| Some(arc_eval(t)))
            .expect("should project 3D fillet arc into EdgeChain3D");

        let CapturedGeometry::EdgeChain3D { chains, anchor } = geom else {
            panic!("expected EdgeChain3D");
        };
        assert_eq!(chains.len(), 1);
        let chain = &chains[0];
        assert!(chain.len() >= 2 && chain.len() <= SW_EDGE_SAMPLE_MAX);
        assert!(anchor.0.is_finite() && anchor.1.is_finite());

        // Verify every sampled 3D point projects within < 1.5px of independent reference matrix math
        // AND round-trips cleanly back onto the 3D ray from `invert_model_view_transform_to_ray`!
        let vis_box = Some([-0.1, -0.1, -0.1, 0.1, 0.1, 0.1]);
        let mut max_err_px = 0.0f64;
        for i in 0..sample_n {
            let t = (i as f64) / ((sample_n - 1) as f64);
            let p = arc_eval(t);
            let got = vp.project_model_point_to_screen(p).expect("finite projection");

            // Independent reference calculation: v_view = s * (v_model * R) + t
            let ref_cx = scale * (p[0] * rot[0] + p[1] * rot[3] + p[2] * rot[6]) + t_view[0];
            let ref_cy = scale * (p[0] * rot[1] + p[1] * rot[4] + p[2] * rot[7]) + t_view[1];
            let ref_sx = origin.0 + ref_cx;
            let ref_sy = origin.1 + ref_cy;

            let err_px = (f64::from(got.0) - ref_sx).hypot(f64::from(got.1) - ref_sy);
            max_err_px = max_err_px.max(err_px);
            assert!(
                err_px < 1.5,
                "3D->2D projection error {err_px:.4}px exceeded 1.5px budget at sample {i}"
            );

            // Round-trip inverse ray check: ray from (got - origin) must pass directly through `p`
            let (ray_o, ray_d) = invert_model_view_transform_to_ray(
                &xf,
                f64::from(got.0) - origin.0,
                f64::from(got.1) - origin.1,
                vis_box,
            )
            .expect("invert transform");
            let diff = [p[0] - ray_o[0], p[1] - ray_o[1], p[2] - ray_o[2]];
            let along = diff[0] * ray_d[0] + diff[1] * ray_d[1] + diff[2] * ray_d[2];
            let perp = [
                diff[0] - along * ray_d[0],
                diff[1] - along * ray_d[1],
                diff[2] - along * ray_d[2],
            ];
            let perp_px = (perp[0] * perp[0] + perp[1] * perp[1] + perp[2] * perp[2]).sqrt() * scale;
            assert!(
                perp_px < 1.5,
                "round-trip inverse ray offset {perp_px:.4}px exceeded 1.5px at sample {i}"
            );
        }
        assert!(max_err_px < 0.01, "expected sub-pixel accuracy, got {max_err_px}");

        // Perspective projection verification: point twice as far from eye as focal plane projects at half offset
        let xf_front = make_ortho_transform(
            [1.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, -1.0],
            [500.0, 400.0, 0.0],
            1000.0,
        );
        let vp_persp = SwViewportProjection {
            client_origin_px: (100.0, 50.0),
            client_size_px: (1000.0, 800.0),
            dpi_scale: 1.0,
            transform: xf_front,
            perspective_eye: Some([0.0, 0.0, 0.5]), // eye 0.5m in front of z=0 focal plane
        };
        // Point at (0.10m, 0, -0.5m) is 1.0m from eye => alpha = 0.5 / 1.0 = 0.5 => x_focal = 0.05m => cx = 550 => sx = 650
        let persp_pt = vp_persp
            .project_model_point_to_screen([0.10, 0.0, -0.5])
            .expect("perspective projection");
        let persp_err = (f64::from(persp_pt.0) - 650.0).hypot(f64::from(persp_pt.1) - 450.0);
        assert!(persp_err < 1.5, "perspective error {persp_err}px >= 1.5px");

        // Assembly component transform auto-alignment test
        let comp_xf = make_ortho_transform(
            [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            [0.10, 0.02, 0.0],
            1.0,
        );
        let local_pts = vec![[0.0, 0.0, 0.0], [0.05, 0.0, 0.0]];
        let aligned = align_points_with_component_transform(
            local_pts,
            Some(&comp_xf),
            Some([0.125, 0.02, 0.0]),
        );
        assert!((aligned[0][0] - 0.10).abs() < 1e-9);
        assert!((aligned[1][0] - 0.15).abs() < 1e-9);
    }

    #[test]
    fn refines_solidworks_display_names_and_enforces_zero_uia_and_clean_com_contracts() {
        // Fillet edge with explicit radius
        assert_eq!(
            format_refined_topology_display_name(
                SW_SEL_EDGE,
                "",
                "圆角1",
                "Fillet",
                "拉伸1",
                Some(4.0),
                None,
            ),
            "圆角1 R4mm"
        );
        // Decimal fillet radius without trailing zeros
        assert_eq!(
            format_refined_topology_display_name(
                SW_SEL_EDGE,
                "",
                "SolidWorks 圆角2",
                "ConstRadiusFillet",
                "",
                Some(2.50),
                None,
            ),
            "圆角2 R2.5mm"
        );
        // Extrusion straight edge strips verbose `凸台-` prefix cleanly
        assert_eq!(
            format_refined_topology_display_name(
                SW_SEL_EDGE,
                "",
                "凸台-拉伸1",
                "Extrusion",
                "凸台-拉伸1",
                None,
                None,
            ),
            "拉伸1·边"
        );
        // Cut extrusion keeps `切除-` semantics
        assert_eq!(
            format_refined_topology_display_name(
                SW_SEL_EDGE,
                "",
                "切除-拉伸1",
                "ICE",
                "",
                None,
                None,
            ),
            "切除-拉伸1·边"
        );
        // Vertex and Face
        assert_eq!(
            format_refined_topology_display_name(SW_SEL_VERTEX, "", "拉伸1", "Extrusion", "", None, None),
            "拉伸1·顶点"
        );
        assert_eq!(
            format_refined_topology_display_name(SW_SEL_FACE, "", "拉伸1", "Extrusion", "", None, None),
            "拉伸1·面"
        );
        // Chamfer with distance
        assert_eq!(
            format_refined_topology_display_name(
                SW_SEL_EDGE,
                "",
                "倒角1",
                "Chamfer",
                "",
                None,
                Some(2.0),
            ),
            "倒角1 C2mm"
        );

        // Straight tangency edge on a fillet recovers R4mm from feature dimensions
        let tangency_fillet_edge = SwTargetV2Item {
            index: 1,
            select_type_id: SW_SEL_EDGE,
            select_type_name: "EDGE".to_string(),
            family: SwTargetFamily::Topology,
            persist_ref_b64: None,
            mark: 0,
            display_name: "圆角1".to_string(),
            point_mm: Some([10.0, 20.0, 5.0]),
            component_chain: Vec::new(),
            details: json!({
                "entity_name": "",
                "owner_feature": "圆角1",
                "feature_type": "Fillet",
                "curve": "Line",
                "dimensions": [{ "full_name": "D1@圆角1", "value": 4.0, "unit": "mm" }]
            }),
        };
        assert_eq!(
            refine_solidworks_target_display_name(&tangency_fillet_edge),
            "圆角1 R4mm"
        );

        // Static architecture invariants on production code:
        // - Zero UIA (`uiautomation` / `UIAutomation`) on `sldworks.exe`
        // - Zero collection `.Select(` side effects
        // - Zero PowerShell `powershell.exe` invocation / `exit` script calls
        let prod_src = include_str!("solidworks_com.rs")
            .split("#[cfg(test)]")
            .next()
            .unwrap_or("");
        assert!(
            !prod_src.contains(concat!("ui", "automation")),
            "solidworks_com.rs must never touch UIA on sldworks.exe"
        );
        assert!(
            !prod_src.contains(concat!("UI", "Automation")),
            "solidworks_com.rs must never instantiate UIAutomation on sldworks.exe"
        );
        assert!(
            !prod_src.contains(concat!(".", "Select(")),
            "solidworks_com.rs must contain zero collection .Select() calls"
        );
        assert!(
            !prod_src.contains(concat!("Command::new(", "\"powershell")),
            "solidworks_com.rs must never spawn powershell.exe"
        );
    }

    #[test]
    fn sketch_math_transform_arc_sampling_contour_hit_and_display_name_work() {
        let th = std::f64::consts::FRAC_PI_4;
        let (s_th, c_th) = th.sin_cos();
        let m2s: [f64; 16] = [
            c_th, s_th, 0.0, //
            -s_th, c_th, 0.0, //
            0.0, 0.0, 1.0, //
            0.012, -0.008, 0.005, //
            2.0, 0.0, 0.0, 0.0,
        ];
        let s2m = invert_rigid_math_transform(&m2s).expect("should invert valid transform");
        let model_pt = [0.025, -0.013, 0.004];
        let sketch_pt = apply_math_transform_point(model_pt, &m2s);
        let recovered = apply_math_transform_point(sketch_pt, &s2m);
        for k in 0..3 {
            assert!(
                (recovered[k] - model_pt[k]).abs() < 1e-9,
                "axis {k}: recovered={} vs orig={}",
                recovered[k],
                model_pt[k]
            );
        }

        let circle_pts = sample_sketch_arc_points(
            [0.0, 0.0, 0.0],
            [0.01, 0.0, 0.0],
            [0.01, 0.0, 0.0],
            0.01,
            true,
            1,
        );
        assert_eq!(circle_pts.len(), 37);
        for p in &circle_pts {
            assert!((p[0].hypot(p[1]) - 0.01).abs() < 1e-9);
        }
        let arc_ccw = sample_sketch_arc_points(
            [0.0, 0.0, 0.0],
            [0.02, 0.0, 0.0],
            [0.0, 0.02, 0.0],
            0.02,
            false,
            1,
        );
        assert_eq!(arc_ccw.len(), 24);
        assert!(arc_ccw[12][0] > 0.0 && arc_ccw[12][1] > 0.0);

        let rect_chains = vec![
            vec![(100.0, 100.0), (300.0, 100.0)],
            vec![(300.0, 100.0), (300.0, 220.0)],
            vec![(300.0, 220.0), (100.0, 220.0)],
            vec![(100.0, 220.0), (100.0, 100.0)],
        ];
        assert!(is_point_inside_sketch_chains((200.0, 160.0), &rect_chains));
        assert!(!is_point_inside_sketch_chains((80.0, 160.0), &rect_chains));
        assert!(!is_point_inside_sketch_chains((200.0, 260.0), &rect_chains));
        let open_line = vec![vec![(100.0, 100.0), (300.0, 100.0)]];
        assert!(!is_point_inside_sketch_chains((200.0, 100.0), &open_line));

        let sk_line = SwTargetV2Item {
            index: 1,
            select_type_id: 10,
            select_type_name: "SKETCHSEGMENT".into(),
            family: SwTargetFamily::SketchEntity,
            persist_ref_b64: None,
            mark: 0,
            display_name: "草图4 · Line".into(),
            point_mm: None,
            component_chain: Vec::new(),
            details: json!({
                "sketch_name": "草图4",
                "segment_type": "Line",
                "is_construction": false,
                "length_mm": 12.75
            }),
        };
        assert_eq!(refine_solidworks_target_display_name(&sk_line), "草图4·直线 12.75mm");

        let sk_region = SwTargetV2Item {
            index: 1,
            select_type_id: 96,
            select_type_name: "SKETCHREGION".into(),
            family: SwTargetFamily::SketchEntity,
            persist_ref_b64: None,
            mark: 0,
            display_name: String::new(),
            point_mm: None,
            component_chain: Vec::new(),
            details: json!({
                "sketch_name": "草图4",
                "segment_type": "Region"
            }),
        };
        assert_eq!(refine_solidworks_target_display_name(&sk_region), "草图4·草图轮廓");

        // Dimension text box anchor hit testing (anchor is upper-left / leader point)
        assert!(is_cursor_hitting_dim_anchor((400.0, 300.0), (400.0, 300.0), 1.0).is_some());
        assert!(is_cursor_hitting_dim_anchor((475.0, 312.0), (400.0, 300.0), 1.0).is_some());
        assert!(is_cursor_hitting_dim_anchor((370.0, 285.0), (400.0, 300.0), 1.0).is_some());
        assert!(is_cursor_hitting_dim_anchor((510.0, 300.0), (400.0, 300.0), 1.0).is_none());
        assert!(is_cursor_hitting_dim_anchor((475.0, 312.0), (400.0, 300.0), 1.5).is_some());
    }
}
