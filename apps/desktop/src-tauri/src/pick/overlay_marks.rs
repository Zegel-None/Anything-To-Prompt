//! Lightweight Selection-Mode visibility guard for committed blue boxes & red strokes.
//!
//! Tracks ONLY marks picked during the current Selection Mode (`PenStart` .. `PenEnd`) session.
//! When the user middle-clicks to switch browser tabs / windows / links, scrolls the page,
//! minimizes or resizes a window, or opens another window/modal over a previously picked item,
//! marks whose underlying target is no longer visually present are hidden on the overlay canvas
//! (while keeping the user's capsules intact in the floating bar). Zero timers or background
//! work run outside Selection Mode.

use crate::captures::{capture_screen_rect_rgba, RawScreenCapture, ScreenRect};
use crate::pick::{resolve_root_owner_hwnd, resolve_root_window_at};
use crate::win32_util::window_title_text;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsIconic, IsWindowVisible};

const LUMA_GRID: usize = 16;
const LUMA_LEN: usize = LUMA_GRID * LUMA_GRID;
const OWNER_RECT_TOLERANCE_PX: i32 = 3;
const PIXEL_MEAN_DIFF_HIDE_THRESHOLD: f32 = 10.0;
const PIXEL_CHANGED_DELTA_THRESHOLD: u8 = 20;
const PIXEL_CHANGED_RATIO_HIDE_THRESHOLD: f32 = 0.22;

#[derive(Debug, Clone)]
struct SessionPickMark {
    id: String,
    owner_hwnd: isize,
    owner_is_own_app: bool,
    origin_owner_rect: ScreenRect,
    origin_owner_title: String,
    screen_rect: ScreenRect,
    baseline_luma: Option<[u8; LUMA_LEN]>,
    scrolled_without_luma: bool,
}

#[derive(Default)]
struct OverlayMarksState {
    marks: Vec<SessionPickMark>,
    pixel_hidden: HashSet<String>,
    last_emitted_hidden: Vec<String>,
    last_hover_check: Option<Instant>,
}

struct OverlayMarksController {
    state: Mutex<OverlayMarksState>,
    session_gen: AtomicU64,
    recheck_seq: AtomicU64,
}

fn ctrl() -> &'static OverlayMarksController {
    static CTRL: OnceLock<OverlayMarksController> = OnceLock::new();
    CTRL.get_or_init(|| OverlayMarksController {
        state: Mutex::new(OverlayMarksState::default()),
        session_gen: AtomicU64::new(0),
        recheck_seq: AtomicU64::new(0),
    })
}

#[derive(Debug, Clone)]
pub(crate) struct MarkVisibilityCheckInput<'a> {
    pub owner_is_own_app: bool,
    pub win_visible: bool,
    pub win_iconic: bool,
    pub origin_owner_rect: ScreenRect,
    pub current_owner_rect: Option<ScreenRect>,
    pub origin_owner_title: &'a str,
    pub current_owner_title: &'a str,
    pub center_occluded: bool,
    pub visible_sample_points: usize,
    pub baseline_luma: Option<&'a [u8; LUMA_LEN]>,
    pub current_luma: Option<&'a [u8; LUMA_LEN]>,
    pub scrolled_without_luma: bool,
}

pub(crate) fn owner_rect_drifted(origin: ScreenRect, current: ScreenRect, tol_px: i32) -> bool {
    (origin.x - current.x).abs() > tol_px
        || (origin.y - current.y).abs() > tol_px
        || (origin.w - current.w).abs() > tol_px
        || (origin.h - current.h).abs() > tol_px
}

pub(crate) fn compute_luma_diff(a: &[u8; LUMA_LEN], b: &[u8; LUMA_LEN]) -> (f32, f32) {
    let mut sum_abs: u32 = 0;
    let mut changed: usize = 0;
    for i in 0..LUMA_LEN {
        let d = a[i].abs_diff(b[i]);
        sum_abs += d as u32;
        if d >= PIXEL_CHANGED_DELTA_THRESHOLD {
            changed += 1;
        }
    }
    (sum_abs as f32 / LUMA_LEN as f32, changed as f32 / LUMA_LEN as f32)
}

/// Pure decision function: returns `true` when the picked mark's original target is still visually
/// present on screen, or `false` when it was minimized, moved/resized, switched to another tab/page,
/// occluded by another window, or scrolled/replaced visually.
pub(crate) fn evaluate_mark_visibility(input: &MarkVisibilityCheckInput<'_>) -> bool {
    if input.owner_is_own_app {
        return true;
    }
    if !input.win_visible || input.win_iconic {
        return false;
    }
    let Some(cur_rect) = input.current_owner_rect else {
        return false;
    };
    if input.origin_owner_rect.w > 0
        && input.origin_owner_rect.h > 0
        && owner_rect_drifted(input.origin_owner_rect, cur_rect, OWNER_RECT_TOLERANCE_PX)
    {
        return false;
    }
    if !input.origin_owner_title.is_empty() && input.current_owner_title != input.origin_owner_title
    {
        return false;
    }
    if input.center_occluded || input.visible_sample_points < 3 {
        return false;
    }
    if let (Some(base), Some(curr)) = (input.baseline_luma, input.current_luma) {
        let (mean_diff, changed_ratio) = compute_luma_diff(base, curr);
        if mean_diff > PIXEL_MEAN_DIFF_HIDE_THRESHOLD
            || changed_ratio > PIXEL_CHANGED_RATIO_HIDE_THRESHOLD
        {
            return false;
        }
    } else if input.baseline_luma.is_none() && input.scrolled_without_luma {
        return false;
    }
    true
}

fn parse_rect_value(v: &serde_json::Value) -> Option<ScreenRect> {
    let obj = v.as_object()?;
    let x = obj.get("x")?.as_f64()?.round() as i32;
    let y = obj.get("y")?.as_f64()?.round() as i32;
    let w = obj.get("w")?.as_f64()?.round() as i32;
    let h = obj.get("h")?.as_f64()?.round() as i32;
    if w > 0 && h > 0 {
        Some(ScreenRect { x, y, w, h })
    } else {
        None
    }
}

fn union_rect(acc: Option<ScreenRect>, next: ScreenRect) -> ScreenRect {
    match acc {
        None => next,
        Some(a) => {
            let x0 = a.x.min(next.x);
            let y0 = a.y.min(next.y);
            let x1 = (a.x + a.w).max(next.x + next.w);
            let y1 = (a.y + a.h).max(next.y + next.h);
            ScreenRect {
                x: x0,
                y: y0,
                w: (x1 - x0).max(1),
                h: (y1 - y0).max(1),
            }
        }
    }
}

fn extract_points_bbox(arr: &[serde_json::Value]) -> Option<ScreenRect> {
    let mut min_x = i32::MAX;
    let mut min_y = i32::MAX;
    let mut max_x = i32::MIN;
    let mut max_y = i32::MIN;
    let mut count = 0usize;
    for pt in arr {
        let parsed = if let Some(pair) = pt.as_array() {
            if pair.len() >= 2 {
                pair[0]
                    .as_f64()
                    .zip(pair[1].as_f64())
                    .map(|(x, y)| (x.round() as i32, y.round() as i32))
            } else {
                None
            }
        } else if let Some(obj) = pt.as_object() {
            obj.get("x")
                .and_then(|v| v.as_f64())
                .zip(obj.get("y").and_then(|v| v.as_f64()))
                .map(|(x, y)| (x.round() as i32, y.round() as i32))
        } else {
            None
        };
        if let Some((px, py)) = parsed {
            min_x = min_x.min(px);
            min_y = min_y.min(py);
            max_x = max_x.max(px);
            max_y = max_y.max(py);
            count += 1;
        }
    }
    if count == 0 {
        return None;
    }
    Some(ScreenRect {
        x: min_x,
        y: min_y,
        w: (max_x - min_x).max(8),
        h: (max_y - min_y).max(8),
    })
}

/// Extracts the bounding `ScreenRect` of any `pen:picked` payload (element box, blue multi-rect
/// group, red freehand stroke, or conformal geometry).
pub(crate) fn extract_picked_screen_rect(payload: &serde_json::Value) -> Option<ScreenRect> {
    if let Some(r) = payload.get("rect").and_then(parse_rect_value) {
        return Some(r);
    }
    if let Some(arr) = payload.get("itemRects").and_then(|v| v.as_array()) {
        let mut u: Option<ScreenRect> = None;
        for item in arr {
            if let Some(r) = parse_rect_value(item) {
                u = Some(union_rect(u, r));
            }
        }
        if u.is_some() {
            return u;
        }
    }
    if let Some(arr) = payload.get("strokes").and_then(|v| v.as_array()) {
        if let Some(r) = extract_points_bbox(arr) {
            return Some(r);
        }
    }
    if let Some(geom) = payload.get("geometry").and_then(|v| v.as_object()) {
        if let Some(r) = geom.get("rect").and_then(parse_rect_value) {
            return Some(r);
        }
        if let Some(nodes) = geom.get("nodes").and_then(|v| v.as_array()) {
            let mut u: Option<ScreenRect> = None;
            for node in nodes {
                if let Some(r) = parse_rect_value(node) {
                    u = Some(union_rect(u, r));
                }
            }
            if u.is_some() {
                return u;
            }
        }
        if let Some(pts) = geom.get("points").and_then(|v| v.as_array()) {
            if let Some(r) = extract_points_bbox(pts) {
                return Some(r);
            }
        }
        if let (Some(cx), Some(cy), Some(w), Some(h)) = (
            geom.get("cx").and_then(|v| v.as_f64()),
            geom.get("cy").and_then(|v| v.as_f64()),
            geom.get("w").and_then(|v| v.as_f64()),
            geom.get("h").and_then(|v| v.as_f64()),
        ) {
            if w > 0.0 && h > 0.0 {
                return Some(ScreenRect {
                    x: (cx - w * 0.5).round() as i32,
                    y: (cy - h * 0.5).round() as i32,
                    w: w.round().max(8.0) as i32,
                    h: h.round().max(8.0) as i32,
                });
            }
        }
        if let Some(chains) = geom.get("chains").and_then(|v| v.as_array()) {
            let mut u: Option<ScreenRect> = None;
            for ch in chains {
                if let Some(pts) = ch.as_array() {
                    if let Some(r) = extract_points_bbox(pts) {
                        u = Some(union_rect(u, r));
                    }
                }
            }
            if u.is_some() {
                return u;
            }
        }
    }
    None
}

/// Samples a 16x16 grayscale luma fingerprint from the inner 80% of `rect` inside `raw`.
pub(crate) fn sample_luma_16x16(raw: &RawScreenCapture, rect: ScreenRect) -> Option<[u8; LUMA_LEN]> {
    let img_w = raw.image.width() as i32;
    let img_h = raw.image.height() as i32;
    if img_w <= 0 || img_h <= 0 || rect.w <= 0 || rect.h <= 0 {
        return None;
    }
    let inset_x = (rect.w / 10).min(12);
    let inset_y = (rect.h / 10).min(12);
    let x0 = (rect.x + inset_x).max(raw.origin_x);
    let y0 = (rect.y + inset_y).max(raw.origin_y);
    let x1 = (rect.x + rect.w - inset_x).min(raw.origin_x + img_w);
    let y1 = (rect.y + rect.h - inset_y).min(raw.origin_y + img_h);
    let sw = x1 - x0;
    let sh = y1 - y0;
    if sw < 2 || sh < 2 {
        return None;
    }
    let mut out = [0u8; LUMA_LEN];
    for gy in 0..LUMA_GRID {
        let py = (y0 - raw.origin_y + ((gy * 2 + 1) as i32 * sh) / (LUMA_GRID as i32 * 2))
            .clamp(0, img_h - 1) as u32;
        for gx in 0..LUMA_GRID {
            let px = (x0 - raw.origin_x + ((gx * 2 + 1) as i32 * sw) / (LUMA_GRID as i32 * 2))
                .clamp(0, img_w - 1) as u32;
            let p = raw.image.get_pixel(px, py).0;
            // BT.601 luma
            let luma = ((p[0] as u32 * 77 + p[1] as u32 * 150 + p[2] as u32 * 29) >> 8) as u8;
            out[gy * LUMA_GRID + gx] = luma;
        }
    }
    Some(out)
}

fn query_window_rect(hwnd: HWND) -> Option<ScreenRect> {
    if hwnd.0.is_null() {
        return None;
    }
    let mut rc = RECT::default();
    unsafe {
        if GetWindowRect(hwnd, &mut rc).is_ok() {
            let w = rc.right - rc.left;
            let h = rc.bottom - rc.top;
            if w > 0 && h > 0 {
                return Some(ScreenRect {
                    x: rc.left,
                    y: rc.top,
                    w,
                    h,
                });
            }
        }
    }
    None
}

fn sample_points_for_occlusion(rect: ScreenRect) -> [(i32, i32); 5] {
    let cx = rect.x + rect.w / 2;
    let cy = rect.y + rect.h / 2;
    let dx = (rect.w / 5).max(1);
    let dy = (rect.h / 5).max(1);
    [
        (cx, cy),
        (rect.x + dx, rect.y + dy),
        (rect.x + rect.w - dx, rect.y + dy),
        (rect.x + dx, rect.y + rect.h - dy),
        (rect.x + rect.w - dx, rect.y + rect.h - dy),
    ]
}

fn check_rect_occlusion(owner_hwnd: isize, rect: ScreenRect) -> (bool, usize) {
    let pts = sample_points_for_occlusion(rect);
    let mut visible_count = 0usize;
    let mut center_occluded = false;
    for (idx, &(px, py)) in pts.iter().enumerate() {
        let (hit_root, _, _, _) = resolve_root_window_at(px, py);
        let hit_owner = resolve_root_owner_hwnd(hit_root);
        if hit_owner == owner_hwnd {
            visible_count += 1;
        } else if idx == 0 {
            center_occluded = true;
        }
    }
    (center_occluded, visible_count)
}

pub fn on_session_start() {
    let c = ctrl();
    c.session_gen.fetch_add(1, Ordering::AcqRel);
    c.recheck_seq.fetch_add(1, Ordering::AcqRel);
    if let Ok(mut st) = c.state.lock() {
        st.marks.clear();
        st.pixel_hidden.clear();
        st.last_emitted_hidden.clear();
        st.last_hover_check = None;
    }
}

pub fn on_session_end() {
    let c = ctrl();
    c.session_gen.fetch_add(1, Ordering::AcqRel);
    c.recheck_seq.fetch_add(1, Ordering::AcqRel);
    if let Ok(mut st) = c.state.lock() {
        st.marks.clear();
        st.pixel_hidden.clear();
        st.last_emitted_hidden.clear();
        st.last_hover_check = None;
    }
}

/// Prunes deleted or cleared capsule marks when the floating bar syncs removals.
pub fn sync_from_payload(sync_payload: &serde_json::Value) {
    let clear_all = sync_payload
        .get("clearAll")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let removed_id = sync_payload
        .get("removedId")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty());
    let active_ids: Option<HashSet<&str>> = sync_payload
        .get("activeIds")
        .and_then(|v| v.as_array())
        .map(|arr| arr.iter().filter_map(|v| v.as_str()).collect());
    if let Ok(mut st) = ctrl().state.lock() {
        if clear_all {
            st.marks.clear();
            st.pixel_hidden.clear();
            st.last_emitted_hidden.clear();
            return;
        }
        if let Some(rid) = removed_id {
            st.marks.retain(|m| m.id != rid);
            st.pixel_hidden.remove(rid);
            st.last_emitted_hidden.retain(|id| id != rid);
        } else if let Some(active) = active_ids {
            st.marks.retain(|m| active.contains(m.id.as_str()));
            st.pixel_hidden.retain(|id| active.contains(id.as_str()));
            st.last_emitted_hidden
                .retain(|id| active.contains(id.as_str()));
        }
    }
}

/// Registers a newly committed pick mark for Selection-Mode visibility tracking.
/// Called on the pick background worker right after `"pen:picked"` is emitted.
pub fn register_pick_mark(
    capsule_id: &str,
    owner_hwnd: isize,
    owner_is_own_app: bool,
    payload: &serde_json::Value,
) {
    if capsule_id.is_empty() || owner_hwnd == 0 {
        return;
    }
    let Some(screen_rect) = extract_picked_screen_rect(payload) else {
        return;
    };
    let hwnd = HWND(owner_hwnd as usize as *mut std::ffi::c_void);
    let origin_owner_rect = query_window_rect(hwnd).unwrap_or(screen_rect);
    let origin_owner_title = if owner_is_own_app {
        String::new()
    } else {
        window_title_text(hwnd)
    };
    // Always sample live clean pixels at exact pick time so rapid tab-switch + pick never
    // compares against a stale session fallback frame.
    let baseline_luma = if owner_is_own_app {
        None
    } else {
        capture_screen_rect_rgba(
            screen_rect.x,
            screen_rect.y,
            screen_rect.w,
            screen_rect.h,
        )
        .ok()
        .and_then(|raw| sample_luma_16x16(&raw, screen_rect))
        .or_else(|| {
            crate::pick::scout::current_fallback_snapshot()
                .and_then(|snap| sample_luma_16x16(&snap, screen_rect))
        })
    };

    if let Ok(mut st) = ctrl().state.lock() {
        let mark = SessionPickMark {
            id: capsule_id.to_string(),
            owner_hwnd,
            owner_is_own_app,
            origin_owner_rect,
            origin_owner_title,
            screen_rect,
            baseline_luma,
            scrolled_without_luma: false,
        };
        if let Some(existing) = st.marks.iter_mut().find(|m| m.id == capsule_id) {
            *existing = mark;
        } else {
            st.marks.push(mark);
        }
        st.pixel_hidden.remove(capsule_id);
        st.last_emitted_hidden.retain(|id| id != capsule_id);
    }
}

fn evaluate_and_emit(app: &AppHandle, include_pixels: bool, scroll_pt: Option<(i32, i32)>) {
    let mut marks_snapshot = {
        let Ok(mut st) = ctrl().state.lock() else {
            return;
        };
        if st.marks.is_empty() {
            return;
        }
        if let Some((sx, sy)) = scroll_pt {
            let (hit_root, _, _, _) = resolve_root_window_at(sx, sy);
            let scroll_owner = resolve_root_owner_hwnd(hit_root);
            if scroll_owner != 0 {
                for m in &mut st.marks {
                    if m.owner_hwnd == scroll_owner && m.baseline_luma.is_none() {
                        m.scrolled_without_luma = true;
                    }
                }
            }
        }
        st.marks.clone()
    };

    // Pass 1: Fast Win32 checks (<0.15ms total) — visible, !iconic, rect, title, occlusion
    let mut win_cache: HashMap<isize, (bool, bool, Option<ScreenRect>, String)> = HashMap::new();
    let mut hidden: HashSet<String> = HashSet::new();
    let mut pixel_candidates_by_owner: HashMap<isize, Vec<usize>> = HashMap::new();

    for (idx, m) in marks_snapshot.iter().enumerate() {
        if m.owner_is_own_app {
            continue;
        }
        let (win_visible, win_iconic, cur_rect, cur_title) =
            win_cache.entry(m.owner_hwnd).or_insert_with(|| {
                let hwnd = HWND(m.owner_hwnd as usize as *mut std::ffi::c_void);
                let vis = unsafe { IsWindowVisible(hwnd).as_bool() };
                let iconic = unsafe { IsIconic(hwnd).as_bool() };
                let rc = if vis && !iconic {
                    query_window_rect(hwnd)
                } else {
                    None
                };
                let title = if vis && !iconic {
                    window_title_text(hwnd)
                } else {
                    String::new()
                };
                (vis, iconic, rc, title)
            });

        let (center_occluded, visible_pts) = if *win_visible && !*win_iconic {
            check_rect_occlusion(m.owner_hwnd, m.screen_rect)
        } else {
            (true, 0)
        };

        let win32_ok = evaluate_mark_visibility(&MarkVisibilityCheckInput {
            owner_is_own_app: m.owner_is_own_app,
            win_visible: *win_visible,
            win_iconic: *win_iconic,
            origin_owner_rect: m.origin_owner_rect,
            current_owner_rect: *cur_rect,
            origin_owner_title: &m.origin_owner_title,
            current_owner_title: cur_title,
            center_occluded,
            visible_sample_points: visible_pts,
            baseline_luma: m.baseline_luma.as_ref(),
            current_luma: None,
            scrolled_without_luma: m.scrolled_without_luma,
        });

        if !win32_ok {
            hidden.insert(m.id.clone());
        } else if include_pixels && m.baseline_luma.is_some() {
            pixel_candidates_by_owner
                .entry(m.owner_hwnd)
                .or_default()
                .push(idx);
        }
    }

    // Pass 2: Clean pixel check (ONLY after wheel scroll / middle-click / right-short-click,
    // and ONLY for marks that survived Pass 1, batched into 1 tight BitBlt per unique window).
    let mut next_pixel_hidden: HashSet<String> = HashSet::new();
    if include_pixels && !pixel_candidates_by_owner.is_empty() {
        for (_owner_hwnd, indices) in pixel_candidates_by_owner {
            let mut union: Option<ScreenRect> = None;
            for &idx in &indices {
                union = Some(union_rect(union, marks_snapshot[idx].screen_rect));
            }
            let Some(u) = union else { continue };
            let Ok(raw) = capture_screen_rect_rgba(u.x, u.y, u.w, u.h) else {
                continue;
            };
            for &idx in &indices {
                let m = &marks_snapshot[idx];
                let Some(base) = m.baseline_luma.as_ref() else {
                    continue;
                };
                if let Some(curr) = sample_luma_16x16(&raw, m.screen_rect) {
                    let (mean_diff, changed_ratio) = compute_luma_diff(base, &curr);
                    if mean_diff > PIXEL_MEAN_DIFF_HIDE_THRESHOLD
                        || changed_ratio > PIXEL_CHANGED_RATIO_HIDE_THRESHOLD
                    {
                        next_pixel_hidden.insert(m.id.clone());
                        hidden.insert(m.id.clone());
                    }
                }
            }
        }
    }

    let mut next_hidden: Vec<String> = if include_pixels {
        if let Ok(mut st) = ctrl().state.lock() {
            st.pixel_hidden = next_pixel_hidden;
        }
        hidden.into_iter().collect()
    } else {
        // Keep previously pixel-hidden marks hidden during Win32-only hover checks, while allowing
        // marks hidden only by title/occlusion/minimize to reappear immediately when uncovered.
        let prev_pixel_hidden: HashSet<String> = ctrl()
            .state
            .lock()
            .map(|st| st.pixel_hidden.clone())
            .unwrap_or_default();
        let active_ids: HashSet<&str> = marks_snapshot.iter().map(|m| m.id.as_str()).collect();
        let mut merged: HashSet<String> = hidden;
        for id in prev_pixel_hidden {
            if active_ids.contains(id.as_str()) {
                merged.insert(id);
            }
        }
        merged.into_iter().collect()
    };
    next_hidden.sort();

    let should_emit = if let Ok(mut st) = ctrl().state.lock() {
        if st.last_emitted_hidden != next_hidden {
            st.last_emitted_hidden = next_hidden.clone();
            true
        } else {
            false
        }
    } else {
        false
    };
    marks_snapshot.clear();

    if should_emit {
        if let Some(ov) = app.get_webview_window("overlay") {
            let _ = ov.emit(
                "pen:picked_visibility",
                serde_json::json!({ "hiddenIds": next_hidden }),
            );
        }
    }
}

/// Schedules debounced visibility re-checks after middle-click / scroll / right-short-click
/// inside Selection Mode (`70ms` fast Win32, `220ms` & `520ms` Win32 + clean pixel check).
pub fn schedule_visibility_recheck(
    app: AppHandle,
    pen_active: Arc<AtomicBool>,
    pen_gen: Arc<AtomicU64>,
    scroll_pt: Option<(i32, i32)>,
) {
    let has_marks = ctrl()
        .state
        .lock()
        .map(|st| !st.marks.is_empty())
        .unwrap_or(false);
    if !has_marks {
        return;
    }
    let session = ctrl().session_gen.load(Ordering::Acquire);
    let expected_pen_gen = pen_gen.load(Ordering::Acquire);
    let seq = ctrl().recheck_seq.fetch_add(1, Ordering::AcqRel) + 1;

    let _ = std::thread::Builder::new()
        .name("atp-mark-vis".to_string())
        .spawn(move || {
            let stages: &[(u64, bool)] = &[(70, false), (150, true), (300, true)];
            for (idx, &(delay_ms, with_pixels)) in stages.iter().enumerate() {
                std::thread::sleep(Duration::from_millis(delay_ms));
                if !pen_active.load(Ordering::Acquire)
                    || pen_gen.load(Ordering::Acquire) != expected_pen_gen
                    || ctrl().session_gen.load(Ordering::Acquire) != session
                    || ctrl().recheck_seq.load(Ordering::Acquire) != seq
                {
                    return;
                }
                evaluate_and_emit(&app, with_pixels, if idx == 0 { scroll_pt } else { None });
            }
        });
}

/// Throttled (<0.15ms Win32-only, zero BitBlt) check called on `PenHover` while marks exist.
pub fn recheck_win32_only_throttled(app: &AppHandle) {
    let should_run = if let Ok(mut st) = ctrl().state.lock() {
        if st.marks.is_empty() {
            false
        } else {
            let due = st
                .last_hover_check
                .map(|t| t.elapsed() >= Duration::from_millis(220))
                .unwrap_or(true);
            if due {
                st.last_hover_check = Some(Instant::now());
            }
            due
        }
    } else {
        false
    };
    if should_run {
        evaluate_and_emit(app, false, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_rect() -> ScreenRect {
        ScreenRect {
            x: 100,
            y: 100,
            w: 1200,
            h: 800,
        }
    }

    fn base_input<'a>() -> MarkVisibilityCheckInput<'a> {
        MarkVisibilityCheckInput {
            owner_is_own_app: false,
            win_visible: true,
            win_iconic: false,
            origin_owner_rect: base_rect(),
            current_owner_rect: Some(base_rect()),
            origin_owner_title: "Page A - Microsoft Edge",
            current_owner_title: "Page A - Microsoft Edge",
            center_occluded: false,
            visible_sample_points: 5,
            baseline_luma: None,
            current_luma: None,
            scrolled_without_luma: false,
        }
    }

    #[test]
    fn hides_marks_on_tab_switch_minimize_resize_occlusion_and_scroll_pixel_change() {
        // Baseline: same page, visible, unoccluded -> visible
        assert!(evaluate_mark_visibility(&base_input()));

        // 1. Switched browser tab in same HWND (title changed) -> HIDDEN
        let mut tab_sw = base_input();
        tab_sw.current_owner_title = "Page B - Microsoft Edge";
        assert!(!evaluate_mark_visibility(&tab_sw));

        // 2. Minimized -> HIDDEN
        let mut min_in = base_input();
        min_in.win_iconic = true;
        assert!(!evaluate_mark_visibility(&min_in));

        // 3. Window shrunk / resized -> HIDDEN
        let mut shrunk = base_input();
        shrunk.current_owner_rect = Some(ScreenRect {
            x: 100,
            y: 100,
            w: 800,
            h: 600,
        });
        assert!(!evaluate_mark_visibility(&shrunk));

        // 4. Occluded by another window covering center -> HIDDEN
        let mut occ = base_input();
        occ.center_occluded = true;
        occ.visible_sample_points = 4;
        assert!(!evaluate_mark_visibility(&occ));

        // 5. Same window & same title, but scrolled/visual pixels changed -> HIDDEN; matching pixels -> VISIBLE
        let base_px = [40u8; LUMA_LEN];
        let same_px = [42u8; LUMA_LEN];
        let diff_px = [200u8; LUMA_LEN];
        let mut px_same = base_input();
        px_same.baseline_luma = Some(&base_px);
        px_same.current_luma = Some(&same_px);
        assert!(evaluate_mark_visibility(&px_same));

        let mut px_diff = base_input();
        px_diff.baseline_luma = Some(&base_px);
        px_diff.current_luma = Some(&diff_px);
        assert!(!evaluate_mark_visibility(&px_diff));

        // 6. Own-app picks stay visible
        let mut own = tab_sw;
        own.owner_is_own_app = true;
        assert!(evaluate_mark_visibility(&own));
    }

    #[test]
    fn extracts_screen_rect_from_blue_box_group_and_red_doodle_payloads() {
        let box_payload = serde_json::json!({
            "rect": { "x": 10, "y": 20, "w": 120, "h": 44 }
        });
        assert_eq!(
            extract_picked_screen_rect(&box_payload),
            Some(ScreenRect {
                x: 10,
                y: 20,
                w: 120,
                h: 44
            })
        );

        let red_stroke_payload = serde_json::json!({
            "color": "red",
            "strokes": [
                { "x": 300, "y": 200 },
                { "x": 450, "y": 260 },
                { "x": 320, "y": 310 }
            ]
        });
        assert_eq!(
            extract_picked_screen_rect(&red_stroke_payload),
            Some(ScreenRect {
                x: 300,
                y: 200,
                w: 150,
                h: 110
            })
        );
    }
}
