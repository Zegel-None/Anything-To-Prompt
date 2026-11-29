pub mod adapters;
pub mod native_inject;
pub mod win_tracker;

use crate::config::{
    CustomNativeHostProfile, LayoutOrientation, OrchestratorDockSide, SavedWindowRect,
};
use crate::window::{dpi_scale_for_hwnd, hwnd_of, query_cursor_monitor_geometry};
use crate::AppShared;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, GetCursorPos, GetWindowLongPtrW, GetWindowRect, IsIconic, IsWindow,
    IsZoomed, SetForegroundWindow, SetWindowPos, ShowWindow, GWL_EXSTYLE, HWND_NOTOPMOST,
    HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_MAXIMIZE,
    SW_RESTORE, SW_SHOW, SW_SHOWMINNOACTIVE, SW_SHOWNOACTIVATE, WS_EX_TOPMOST,
};

pub const STRIP_HEADROOM_DIP: i32 = 44;

#[derive(Debug, Clone)]
struct SavedOriginalWindow {
    hwnd_raw: isize,
    host_id: String,
    original_rect: SavedWindowRect,
    was_topmost: bool,
    was_maximized: bool,
}

#[derive(Debug, Clone, Copy)]
struct OrchDragSession {
    host_hwnd_raw: isize,
    start_cursor: POINT,
    start_host_rect: RECT,
}

#[derive(Debug, Default)]
struct OrchestratorState {
    visible: bool,
    active_host_id: String,
    orientation: LayoutOrientation,
    dock_side: OrchestratorDockSide,
    topmost: bool,
    bound_hwnds: HashMap<String, isize>,
    saved_originals: HashMap<isize, SavedOriginalWindow>,
    hidden_external_hwnds: HashSet<isize>,
    drag_session: Option<OrchDragSession>,
    last_intentional_change_at: Option<Instant>,
}

static ORCH: OnceLock<Mutex<OrchestratorState>> = OnceLock::new();

fn orch_lock() -> &'static Mutex<OrchestratorState> {
    ORCH.get_or_init(|| {
        Mutex::new(OrchestratorState {
            visible: false,
            active_host_id: "dsh".to_string(),
            orientation: LayoutOrientation::Horizontal,
            dock_side: OrchestratorDockSide::Right,
            topmost: true,
            ..Default::default()
        })
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeHostSummary {
    pub id: String,
    pub label: String,
    pub short_label: String,
    pub accent: String,
    pub is_custom: bool,
    pub is_active: bool,
    pub running: bool,
    pub window_count: usize,
    pub bound_hwnd: isize,
    pub bound_title: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorSnapshot {
    pub visible: bool,
    pub active_host_id: String,
    pub orientation: LayoutOrientation,
    pub dock_side: OrchestratorDockSide,
    pub topmost: bool,
    pub pending_pick_count: usize,
    pub hosts: Vec<NativeHostSummary>,
}

pub fn init_from_config(app: &AppHandle) {
    let Some(shared) = app.try_state::<AppShared>() else {
        return;
    };
    let (active_host, orientation, dock_side, topmost) = shared
        .config
        .lock()
        .map(|c| {
            (
                adapters::normalize_host_id(&c.active_harness),
                c.orchestrator_orientation,
                c.orchestrator_dock_side,
                c.orchestrator_topmost,
            )
        })
        .unwrap_or((
            "dsh".to_string(),
            LayoutOrientation::Horizontal,
            OrchestratorDockSide::Right,
            true,
        ));
    if let Ok(mut st) = orch_lock().lock() {
        st.active_host_id = active_host;
        st.orientation = orientation;
        st.dock_side = dock_side;
        st.topmost = topmost;
    }
    if !crate::window::is_full_stage_bar_active() {
        if let Some(strip_win) = app.get_webview_window("bar") {
            if let Some(h) = hwnd_of(&strip_win) {
                win_tracker::start_tracker(app.clone(), h);
            }
        }
    }
}

pub fn is_visible() -> bool {
    orch_lock().lock().map(|s| s.visible).unwrap_or(false)
}

/// Pure slot geometry calculation for Horizontal (native natural height) vs Vertical (side-docked full height).
pub fn compute_host_slot_rect(
    work: (i32, i32, i32, i32), // (left, top, right, bottom) physical px
    orientation: LayoutOrientation,
    dock_side: OrchestratorDockSide,
    saved_rect: Option<SavedWindowRect>,
    strip_headroom_px: i32,
    scale: f64,
) -> SavedWindowRect {
    let (wl, wt, wr, wb) = work;
    let work_w = (wr - wl).max(600);
    let top_min = wt + strip_headroom_px.max(36);
    let avail_h = (wb - top_min - 8).max(460);

    match orientation {
        LayoutOrientation::Horizontal => {
            let default_w = ((1080.0 * scale).round() as i32).clamp(600, (work_w - 32).max(600));
            let default_h = ((760.0 * scale).round() as i32).clamp(540, avail_h);
            let (w, h, raw_x, raw_y) = if let Some(s) = saved_rect {
                let cw = s.w.clamp(600.min(work_w), work_w);
                let ch = s.h.clamp(520.min(avail_h), avail_h);
                (cw, ch, s.x, s.y)
            } else {
                let cx = wl + (work_w - default_w) / 2;
                let cy = (wb - default_h - 14).max(top_min);
                (default_w, default_h, cx, cy)
            };
            let x = raw_x.clamp(wl, (wr - w).max(wl));
            let y = raw_y.clamp(top_min, (wb - h).max(top_min));
            SavedWindowRect { x, y, w, h }
        }
        LayoutOrientation::Vertical => {
            // Minimum 600px width when display allows (matches Codex Electron native min-width)
            let min_side_w = 600.min((work_w * 70) / 100).max(420);
            let max_side_w = ((work_w * 72) / 100).max(min_side_w);
            let default_w = ((620.0 * scale).round() as i32).clamp(min_side_w, max_side_w);
            let w = saved_rect
                .map(|s| s.w.clamp(min_side_w, max_side_w))
                .unwrap_or(default_w);
            let h = avail_h;
            let x = match dock_side {
                OrchestratorDockSide::Left => wl + 4,
                OrchestratorDockSide::Right => (wr - w - 4).max(wl),
            };
            let y = top_min;
            SavedWindowRect { x, y, w, h }
        }
    }
}

fn read_custom_hosts(app: &AppHandle) -> Vec<CustomNativeHostProfile> {
    app.try_state::<AppShared>()
        .and_then(|s| s.config.lock().ok().map(|c| c.custom_native_hosts.clone()))
        .unwrap_or_default()
}

pub fn get_snapshot(app: &AppHandle) -> OrchestratorSnapshot {
    let custom = read_custom_hosts(app);
    let (visible, active_host_id, orientation, dock_side, topmost, bound_map) = orch_lock()
        .lock()
        .map(|st| {
            (
                st.visible,
                st.active_host_id.clone(),
                st.orientation,
                st.dock_side,
                st.topmost,
                st.bound_hwnds.clone(),
            )
        })
        .unwrap_or((
            false,
            "dsh".to_string(),
            LayoutOrientation::Horizontal,
            OrchestratorDockSide::Right,
            true,
            HashMap::new(),
        ));

    let pending_pick_count = app
        .try_state::<AppShared>()
        .and_then(|s| s.pending_native_picks.lock().ok().map(|v| v.len()))
        .unwrap_or(0);

    let descriptors = adapters::all_host_descriptors(&custom);
    let mut hosts = Vec::with_capacity(descriptors.len());
    for d in descriptors {
        let wins = adapters::enumerate_windows_for_host(app, &d.id, &custom);
        let pref = bound_map.get(&d.id).copied();
        let chosen = adapters::select_preferred_window(&d.id, &wins, pref);
        let (bound_hwnd, bound_title) = chosen
            .map(|c| (c.hwnd_raw, c.title))
            .unwrap_or((0, String::new()));
        hosts.push(NativeHostSummary {
            is_active: d.id == active_host_id,
            running: !wins.is_empty(),
            window_count: wins.len(),
            bound_hwnd,
            bound_title,
            id: d.id,
            label: d.label,
            short_label: d.short_label,
            accent: d.accent,
            is_custom: d.is_custom,
        });
    }

    OrchestratorSnapshot {
        visible,
        active_host_id,
        orientation,
        dock_side,
        topmost,
        pending_pick_count,
        hosts,
    }
}

pub fn push_snapshot_to_strip(app: &AppHandle) {
    let snap = get_snapshot(app);
    if let Some(strip_win) = app.get_webview_window("bar") {
        let _ = strip_win.emit("orch:state", &snap);
    }
}

fn record_original_if_first_bind(host_id: &str, hwnd: HWND) {
    let raw = hwnd.0 as isize;
    if raw == 0 || host_id == "dsh" {
        return;
    }
    if let Ok(mut st) = orch_lock().lock() {
        if st.saved_originals.contains_key(&raw) {
            return;
        }
        let mut rc = RECT::default();
        let (was_topmost, was_maximized) = unsafe {
            let _ = GetWindowRect(hwnd, &mut rc);
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            (
                (ex & WS_EX_TOPMOST.0) != 0,
                IsZoomed(hwnd).as_bool(),
            )
        };
        st.saved_originals.insert(
            raw,
            SavedOriginalWindow {
                hwnd_raw: raw,
                host_id: host_id.to_string(),
                original_rect: SavedWindowRect {
                    x: rc.left,
                    y: rc.top,
                    w: (rc.right - rc.left).max(600),
                    h: (rc.bottom - rc.top).max(480),
                },
                was_topmost,
                was_maximized,
            },
        );
    }
}

fn resolve_or_launch_host_hwnd(
    app: &AppHandle,
    host_id: &str,
    preferred_hwnd: Option<isize>,
    allow_launch: bool,
) -> Result<HWND, String> {
    let norm = adapters::normalize_host_id(host_id);
    if norm == "dsh" {
        return adapters::ensure_dsh_native_window(app);
    }
    let custom = read_custom_hosts(app);
    let wins = adapters::enumerate_windows_for_host(app, &norm, &custom);
    if let Some(chosen) = adapters::select_preferred_window(&norm, &wins, preferred_hwnd) {
        return Ok(HWND(chosen.hwnd_raw as *mut std::ffi::c_void));
    }
    if !allow_launch {
        return Err(format!(
            "{} 当前未运行",
            adapters::host_display_label(&norm, &custom)
        ));
    }
    adapters::launch_external_host(app, &norm, &custom)?;
    let deadline = Instant::now() + Duration::from_secs(12);
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(250));
        let wins = adapters::enumerate_windows_for_host(app, &norm, &custom);
        if let Some(chosen) = adapters::select_preferred_window(&norm, &wins, preferred_hwnd) {
            return Ok(HWND(chosen.hwnd_raw as *mut std::ffi::c_void));
        }
    }
    Err(format!(
        "等待 {} 原生窗口启动超时，请确认已登录并手动打开一次",
        adapters::host_display_label(&norm, &custom)
    ))
}

fn place_and_show_host_window(hwnd: HWND, rect: SavedWindowRect, topmost: bool, activate: bool) {
    unsafe {
        if IsIconic(hwnd).as_bool() || IsZoomed(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        } else {
            let _ = ShowWindow(
                hwnd,
                if activate { SW_SHOW } else { SW_SHOWNOACTIVATE },
            );
        }
        let z = if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
        let flags = if activate {
            windows::Win32::UI::WindowsAndMessaging::SET_WINDOW_POS_FLAGS(0)
        } else {
            SWP_NOACTIVATE
        };
        let _ = SetWindowPos(hwnd, Some(z), rect.x, rect.y, rect.w, rect.h, flags);
        if activate {
            crate::window::focus_hwnd_without_sendinput(hwnd);
            let _ = BringWindowToTop(hwnd);
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

fn show_strip_aligned(app: &AppHandle, host_hwnd: HWND) {
    if crate::window::is_full_stage_bar_active() {
        return;
    }
    if let Some(strip_win) = app.get_webview_window("bar") {
        if let Some(strip_hwnd) = hwnd_of(&strip_win) {
            win_tracker::sync_strip_to_host(strip_hwnd, host_hwnd);
            unsafe {
                let _ = ShowWindow(strip_hwnd, SW_SHOWNOACTIVATE);
            }
            win_tracker::set_tracked_host(Some(host_hwnd));
        }
    }
}

fn hide_strip(app: &AppHandle) {
    if crate::window::is_full_stage_bar_active() {
        return;
    }
    win_tracker::set_tracked_host(None);
    win_tracker::set_strip_expanded(false, win_tracker::STRIP_BASE_HEIGHT_DIP);
    if let Some(strip_win) = app.get_webview_window("bar") {
        if let Some(strip_hwnd) = hwnd_of(&strip_win) {
            unsafe {
                let _ = ShowWindow(strip_hwnd, SW_HIDE);
            }
        }
    }
}

fn hide_host_hwnd(app: &AppHandle, host_id: &str, hwnd: HWND) {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return;
    }
    if host_id == "dsh" {
        if let Some(win) = app.get_webview_window(adapters::DSH_NATIVE_WINDOW_LABEL) {
            let _ = win.hide();
        } else {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
    } else {
        unsafe {
            // Remove TOPMOST before minimizing so taskbar/other apps stay clean
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_NOTOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            let _ = ShowWindow(hwnd, SW_SHOWMINNOACTIVE);
        }
        if let Ok(mut st) = orch_lock().lock() {
            st.hidden_external_hwnds.insert(hwnd.0 as isize);
        }
    }
}

fn save_rect_for_orientation(app: &AppHandle, orientation: LayoutOrientation, rect: SavedWindowRect) {
    if let Some(shared) = app.try_state::<AppShared>() {
        if let Ok(mut cfg) = shared.config.lock() {
            match orientation {
                LayoutOrientation::Horizontal => cfg.orchestrator_horizontal_rect = Some(rect),
                LayoutOrientation::Vertical => cfg.orchestrator_vertical_rect = Some(rect),
            }
            let _ = cfg.save();
        }
    }
}

fn read_saved_rect_for_orientation(
    app: &AppHandle,
    orientation: LayoutOrientation,
) -> Option<SavedWindowRect> {
    app.try_state::<AppShared>().and_then(|s| {
        s.config.lock().ok().and_then(|c| match orientation {
            LayoutOrientation::Horizontal => c.orchestrator_horizontal_rect,
            LayoutOrientation::Vertical => c.orchestrator_vertical_rect,
        })
    })
}

fn update_hook_visibility(app: &AppHandle, visible: bool, hosted_hwnd: Option<HWND>) {
    if let Some(shared) = app.try_state::<AppShared>() {
        shared.hook_shared.set_hosted_hwnd(if visible { hosted_hwnd } else { None });
        shared.hook_shared.set_visibility_tier(if visible { 2 } else { 0 });
    }
}

/// Summons the active (or specified) native AI window into its remembered Horizontal/Vertical slot
/// and attaches the transparent Control Strip directly above it.
pub fn summon_host(
    app: &AppHandle,
    target_host_id: Option<&str>,
    activate: bool,
) -> Result<OrchestratorSnapshot, String> {
    let (host_id, orientation, dock_side, topmost, preferred_hwnd) = {
        let mut st = orch_lock().lock().map_err(|_| "orchestrator lock poisoned")?;
        if let Some(req) = target_host_id {
            let norm = adapters::normalize_host_id(req);
            st.active_host_id = norm;
        }
        if st.active_host_id.is_empty() {
            st.active_host_id = "dsh".to_string();
        }
        st.last_intentional_change_at = Some(Instant::now());
        let hid = st.active_host_id.clone();
        let pref = st.bound_hwnds.get(&hid).copied();
        (hid, st.orientation, st.dock_side, st.topmost, pref)
    };

    if let Some(shared) = app.try_state::<AppShared>() {
        if let Ok(mut cfg) = shared.config.lock() {
            if cfg.active_harness != host_id {
                cfg.active_harness = host_id.clone();
                let _ = cfg.save();
            }
        }
    }

    let hwnd = resolve_or_launch_host_hwnd(app, &host_id, preferred_hwnd, true)?;
    record_original_if_first_bind(&host_id, hwnd);

    let mon = query_cursor_monitor_geometry(None);
    let scale = dpi_scale_for_hwnd(hwnd);
    let strip_headroom_px = ((STRIP_HEADROOM_DIP as f64) * scale).round() as i32;
    let saved_rect = read_saved_rect_for_orientation(app, orientation);
    let target_rect = compute_host_slot_rect(
        (mon.anchor_left, mon.anchor_top, mon.anchor_right, mon.anchor_bottom),
        orientation,
        dock_side,
        saved_rect,
        strip_headroom_px,
        scale,
    );

    if let Ok(mut st) = orch_lock().lock() {
        st.visible = true;
        st.bound_hwnds.insert(host_id.clone(), hwnd.0 as isize);
        st.hidden_external_hwnds.remove(&(hwnd.0 as isize));
        st.last_intentional_change_at = Some(Instant::now());
    }

    place_and_show_host_window(hwnd, target_rect, topmost, activate);
    show_strip_aligned(app, hwnd);
    update_hook_visibility(app, true, Some(hwnd));
    push_snapshot_to_strip(app);

    log::info!(
        "[ORCH] Summoned host={} hwnd=0x{:X} orient={:?} rect=({},{},{}x{}) topmost={}",
        host_id,
        hwnd.0 as usize,
        orientation,
        target_rect.x,
        target_rect.y,
        target_rect.w,
        target_rect.h,
        topmost
    );
    Ok(get_snapshot(app))
}

/// Hides the active hosted native window + Control Strip, remembering its exact geometry.
pub fn hide_active(app: &AppHandle) -> OrchestratorSnapshot {
    let (active_host, orientation, hwnd_raw) = {
        let Ok(mut st) = orch_lock().lock() else {
            return get_snapshot(app);
        };
        st.last_intentional_change_at = Some(Instant::now());
        st.visible = false;
        let hid = st.active_host_id.clone();
        let raw = st.bound_hwnds.get(&hid).copied().unwrap_or(0);
        (hid, st.orientation, raw)
    };

    hide_strip(app);
    if hwnd_raw != 0 {
        let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
        if unsafe { IsWindow(Some(hwnd)).as_bool() && !IsIconic(hwnd).as_bool() } {
            let mut rc = RECT::default();
            if unsafe { GetWindowRect(hwnd, &mut rc).is_ok() } {
                let w = rc.right - rc.left;
                let h = rc.bottom - rc.top;
                if w >= 400 && h >= 400 {
                    save_rect_for_orientation(
                        app,
                        orientation,
                        SavedWindowRect {
                            x: rc.left,
                            y: rc.top,
                            w,
                            h,
                        },
                    );
                }
            }
        }
        hide_host_hwnd(app, &active_host, hwnd);
    }

    update_hook_visibility(app, false, None);
    push_snapshot_to_strip(app);
    log::info!("[ORCH] Hid active host={active_host}");
    get_snapshot(app)
}

pub fn toggle_summon(app: &AppHandle) -> Result<OrchestratorSnapshot, String> {
    if is_visible() {
        Ok(hide_active(app))
    } else {
        summon_host(app, None, true)
    }
}

/// Switches from the currently active native host to `target_host_id` in the exact same slot.
pub fn switch_host(app: &AppHandle, target_host_id: &str) -> Result<OrchestratorSnapshot, String> {
    let norm = adapters::normalize_host_id(target_host_id);
    let prev = {
        let Ok(mut st) = orch_lock().lock() else {
            return Err("orchestrator lock poisoned".to_string());
        };
        st.last_intentional_change_at = Some(Instant::now());
        let prev_id = st.active_host_id.clone();
        let prev_hwnd = st.bound_hwnds.get(&prev_id).copied().unwrap_or(0);
        let prev_orient = st.orientation;
        (prev_id, prev_hwnd, prev_orient, st.visible)
    };

    if prev.0 != norm && prev.3 && prev.1 != 0 {
        let prev_hwnd = HWND(prev.1 as *mut std::ffi::c_void);
        if unsafe { IsWindow(Some(prev_hwnd)).as_bool() && !IsIconic(prev_hwnd).as_bool() } {
            let mut rc = RECT::default();
            if unsafe { GetWindowRect(prev_hwnd, &mut rc).is_ok() } {
                let w = rc.right - rc.left;
                let h = rc.bottom - rc.top;
                if w >= 400 && h >= 400 {
                    save_rect_for_orientation(
                        app,
                        prev.2,
                        SavedWindowRect {
                            x: rc.left,
                            y: rc.top,
                            w,
                            h,
                        },
                    );
                }
            }
        }
        win_tracker::set_tracked_host(None);
        hide_host_hwnd(app, &prev.0, prev_hwnd);
    }

    summon_host(app, Some(&norm), true)
}

/// Switches Horizontal (`横版` native natural height) ↔ Vertical (`竖版` side-docked full height).
pub fn set_orientation(
    app: &AppHandle,
    next_opt: Option<LayoutOrientation>,
) -> Result<OrchestratorSnapshot, String> {
    let (old_orient, new_orient, dock_side, topmost, active_host, hwnd_raw, visible) = {
        let mut st = orch_lock().lock().map_err(|_| "orchestrator lock poisoned")?;
        let old = st.orientation;
        let next = next_opt.unwrap_or(match old {
            LayoutOrientation::Horizontal => LayoutOrientation::Vertical,
            LayoutOrientation::Vertical => LayoutOrientation::Horizontal,
        });
        st.orientation = next;
        st.last_intentional_change_at = Some(Instant::now());
        let raw = st.bound_hwnds.get(&st.active_host_id).copied().unwrap_or(0);
        (
            old,
            next,
            st.dock_side,
            st.topmost,
            st.active_host_id.clone(),
            raw,
            st.visible,
        )
    };

    // Remember the old orientation's current rect before moving
    if old_orient != new_orient && hwnd_raw != 0 {
        let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
        if unsafe { IsWindow(Some(hwnd)).as_bool() && !IsIconic(hwnd).as_bool() } {
            let mut rc = RECT::default();
            if unsafe { GetWindowRect(hwnd, &mut rc).is_ok() } {
                let w = rc.right - rc.left;
                let h = rc.bottom - rc.top;
                if w >= 400 && h >= 400 {
                    save_rect_for_orientation(
                        app,
                        old_orient,
                        SavedWindowRect {
                            x: rc.left,
                            y: rc.top,
                            w,
                            h,
                        },
                    );
                }
            }
        }
    }

    if let Some(shared) = app.try_state::<AppShared>() {
        if let Ok(mut cfg) = shared.config.lock() {
            cfg.orchestrator_orientation = new_orient;
            let _ = cfg.save();
        }
    }

    if visible && hwnd_raw != 0 {
        let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
        if unsafe { IsWindow(Some(hwnd)).as_bool() } {
            let mon = query_cursor_monitor_geometry(None);
            let scale = dpi_scale_for_hwnd(hwnd);
            let headroom = ((STRIP_HEADROOM_DIP as f64) * scale).round() as i32;
            let saved = read_saved_rect_for_orientation(app, new_orient);
            let rect = compute_host_slot_rect(
                (mon.anchor_left, mon.anchor_top, mon.anchor_right, mon.anchor_bottom),
                new_orient,
                dock_side,
                saved,
                headroom,
                scale,
            );
            place_and_show_host_window(hwnd, rect, topmost, true);
            show_strip_aligned(app, hwnd);
            log::info!(
                "[ORCH] Switched orientation {old_orient:?} -> {new_orient:?} for {active_host} rect=({},{},{}x{})",
                rect.x,
                rect.y,
                rect.w,
                rect.h
            );
        }
    }

    push_snapshot_to_strip(app);
    Ok(get_snapshot(app))
}

pub fn set_dock_side(app: &AppHandle, side: OrchestratorDockSide) -> Result<OrchestratorSnapshot, String> {
    if let Ok(mut st) = orch_lock().lock() {
        st.dock_side = side;
        st.orientation = LayoutOrientation::Vertical;
    }
    if let Some(shared) = app.try_state::<AppShared>() {
        if let Ok(mut cfg) = shared.config.lock() {
            cfg.orchestrator_dock_side = side;
            cfg.orchestrator_orientation = LayoutOrientation::Vertical;
            let _ = cfg.save();
        }
    }
    set_orientation(app, Some(LayoutOrientation::Vertical))
}

pub fn set_topmost(app: &AppHandle, topmost_opt: Option<bool>) -> OrchestratorSnapshot {
    let (next_topmost, hwnd_raw, visible) = {
        let Ok(mut st) = orch_lock().lock() else {
            return get_snapshot(app);
        };
        let next = topmost_opt.unwrap_or(!st.topmost);
        st.topmost = next;
        let raw = st.bound_hwnds.get(&st.active_host_id).copied().unwrap_or(0);
        (next, raw, st.visible)
    };
    if let Some(shared) = app.try_state::<AppShared>() {
        if let Ok(mut cfg) = shared.config.lock() {
            cfg.orchestrator_topmost = next_topmost;
            let _ = cfg.save();
        }
    }
    if visible && hwnd_raw != 0 {
        let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
        if unsafe { IsWindow(Some(hwnd)).as_bool() } {
            unsafe {
                let z = if next_topmost {
                    HWND_TOPMOST
                } else {
                    HWND_NOTOPMOST
                };
                let _ = SetWindowPos(
                    hwnd,
                    Some(z),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
            if let Some(strip_win) = app.get_webview_window("bar") {
                if let Some(sh) = hwnd_of(&strip_win) {
                    win_tracker::raise_strip_topmost(sh);
                }
            }
        }
    }
    push_snapshot_to_strip(app);
    get_snapshot(app)
}

/// Losslessly restores a hosted native window to its exact pre-ATP rectangle, topmost flag, and maximized state.
pub fn restore_host(app: &AppHandle, host_id_opt: Option<&str>) -> OrchestratorSnapshot {
    let target_id = host_id_opt
        .map(adapters::normalize_host_id)
        .unwrap_or_else(|| {
            orch_lock()
                .lock()
                .map(|s| s.active_host_id.clone())
                .unwrap_or_else(|_| "dsh".to_string())
        });

    let (hwnd_raw, saved_orig, was_active) = {
        let Ok(mut st) = orch_lock().lock() else {
            return get_snapshot(app);
        };
        st.last_intentional_change_at = Some(Instant::now());
        let raw = st.bound_hwnds.remove(&target_id).unwrap_or(0);
        let orig = if raw != 0 {
            st.saved_originals.remove(&raw)
        } else {
            None
        };
        st.hidden_external_hwnds.remove(&raw);
        let is_act = st.active_host_id == target_id;
        if is_act {
            st.visible = false;
        }
        (raw, orig, is_act)
    };

    if was_active {
        hide_strip(app);
        update_hook_visibility(app, false, None);
    }

    if hwnd_raw != 0 {
        let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
        if unsafe { IsWindow(Some(hwnd)).as_bool() } {
            if let Some(orig) = saved_orig {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                    let z = if orig.was_topmost {
                        HWND_TOPMOST
                    } else {
                        HWND_NOTOPMOST
                    };
                    let _ = SetWindowPos(
                        hwnd,
                        Some(z),
                        orig.original_rect.x,
                        orig.original_rect.y,
                        orig.original_rect.w,
                        orig.original_rect.h,
                        SWP_NOACTIVATE,
                    );
                    if orig.was_maximized {
                        let _ = ShowWindow(hwnd, SW_MAXIMIZE);
                    }
                }
            } else {
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        Some(HWND_NOTOPMOST),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                }
            }
        }
    }

    push_snapshot_to_strip(app);
    get_snapshot(app)
}

/// Cycles binding to the next open native window for `host_id` (e.g. switch between Codex Window 1 & Window 2).
pub fn rebind_next_window(app: &AppHandle, host_id: &str) -> Result<OrchestratorSnapshot, String> {
    let norm = adapters::normalize_host_id(host_id);
    let custom = read_custom_hosts(app);
    let wins = adapters::enumerate_windows_for_host(app, &norm, &custom);
    if wins.len() <= 1 {
        return summon_host(app, Some(&norm), true);
    }
    let current = orch_lock()
        .lock()
        .ok()
        .and_then(|s| s.bound_hwnds.get(&norm).copied())
        .unwrap_or(0);
    let next_idx = wins
        .iter()
        .position(|w| w.hwnd_raw == current)
        .map(|i| (i + 1) % wins.len())
        .unwrap_or(0);
    let next_hwnd = wins[next_idx].hwnd_raw;

    // Restore previously bound window cleanly before binding the sibling window
    if current != 0 && current != next_hwnd {
        let _ = restore_host(app, Some(&norm));
    }
    if let Ok(mut st) = orch_lock().lock() {
        st.bound_hwnds.insert(norm.clone(), next_hwnd);
    }
    summon_host(app, Some(&norm), true)
}

/// Restores all orchestrated external windows cleanly on ATP exit so zero windows remain topmost or minimized.
pub fn restore_all_on_exit(app: &AppHandle) {
    hide_strip(app);
    let originals: Vec<SavedOriginalWindow> = {
        let Ok(mut st) = orch_lock().lock() else {
            return;
        };
        st.visible = false;
        st.hidden_external_hwnds.clear();
        st.bound_hwnds.clear();
        st.saved_originals.drain().map(|(_, v)| v).collect()
    };

    for orig in originals {
        let hwnd = HWND(orig.hwnd_raw as *mut std::ffi::c_void);
        if unsafe { IsWindow(Some(hwnd)).as_bool() } {
            unsafe {
                let _ = ShowWindow(hwnd, SW_RESTORE);
                let z = if orig.was_topmost {
                    HWND_TOPMOST
                } else {
                    HWND_NOTOPMOST
                };
                let _ = SetWindowPos(
                    hwnd,
                    Some(z),
                    orig.original_rect.x,
                    orig.original_rect.y,
                    orig.original_rect.w,
                    orig.original_rect.h,
                    SWP_NOACTIVATE,
                );
                if orig.was_maximized {
                    let _ = ShowWindow(hwnd, SW_MAXIMIZE);
                }
            }
            log::info!(
                "[ORCH] Restored {} (hwnd=0x{:X}) on exit",
                orig.host_id,
                orig.hwnd_raw as usize
            );
        }
    }
    update_hook_visibility(app, false, None);
}

pub fn drag_begin() -> bool {
    let hwnd_raw = orch_lock()
        .lock()
        .ok()
        .and_then(|st| {
            if st.visible {
                st.bound_hwnds.get(&st.active_host_id).copied()
            } else {
                None
            }
        })
        .unwrap_or(0);
    if hwnd_raw == 0 {
        return false;
    }
    let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
    let mut pt = POINT::default();
    let mut rc = RECT::default();
    unsafe {
        if GetCursorPos(&mut pt).is_err() || GetWindowRect(hwnd, &mut rc).is_err() {
            return false;
        }
    }
    if let Ok(mut st) = orch_lock().lock() {
        st.drag_session = Some(OrchDragSession {
            host_hwnd_raw: hwnd_raw,
            start_cursor: pt,
            start_host_rect: rc,
        });
    }
    win_tracker::set_strip_dragging(true);
    true
}

pub fn drag_step(app: &AppHandle) -> bool {
    let sess = orch_lock().lock().ok().and_then(|st| st.drag_session);
    let Some(s) = sess else {
        return false;
    };
    let mut pt = POINT::default();
    unsafe {
        if GetCursorPos(&mut pt).is_err() {
            return false;
        }
    }
    let dx = pt.x - s.start_cursor.x;
    let dy = pt.y - s.start_cursor.y;
    let host_hwnd = HWND(s.host_hwnd_raw as *mut std::ffi::c_void);
    let next_x = s.start_host_rect.left + dx;
    let next_y = (s.start_host_rect.top + dy).max(40);
    let w = (s.start_host_rect.right - s.start_host_rect.left).max(480);
    let h = (s.start_host_rect.bottom - s.start_host_rect.top).max(400);
    unsafe {
        let _ = SetWindowPos(host_hwnd, None, next_x, next_y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
    }
    if let Some(strip_win) = app.get_webview_window("bar") {
        if let Some(strip_hwnd) = hwnd_of(&strip_win) {
            win_tracker::sync_strip_to_host(strip_hwnd, host_hwnd);
        }
    }
    true
}

pub fn drag_end(app: &AppHandle) -> bool {
    win_tracker::set_strip_dragging(false);
    let (sess, orientation) = {
        let Ok(mut st) = orch_lock().lock() else {
            return false;
        };
        (st.drag_session.take(), st.orientation)
    };
    let Some(s) = sess else {
        return false;
    };
    let host_hwnd = HWND(s.host_hwnd_raw as *mut std::ffi::c_void);
    let mut rc = RECT::default();
    if unsafe { GetWindowRect(host_hwnd, &mut rc).is_ok() } {
        save_rect_for_orientation(
            app,
            orientation,
            SavedWindowRect {
                x: rc.left,
                y: rc.top,
                w: (rc.right - rc.left).max(480),
                h: (rc.bottom - rc.top).max(400),
            },
        );
    }
    if let Some(strip_win) = app.get_webview_window("bar") {
        if let Some(strip_hwnd) = hwnd_of(&strip_win) {
            win_tracker::sync_strip_to_host(strip_hwnd, host_hwnd);
        }
    }
    true
}

pub fn set_strip_expanded(app: &AppHandle, expanded: bool, height_dip: Option<i32>) {
    win_tracker::set_strip_expanded(expanded, height_dip.unwrap_or(420));
    let hwnd_raw = orch_lock()
        .lock()
        .ok()
        .and_then(|st| st.bound_hwnds.get(&st.active_host_id).copied())
        .unwrap_or(0);
    if hwnd_raw != 0 {
        if let Some(strip_win) = app.get_webview_window("bar") {
            if let Some(strip_hwnd) = hwnd_of(&strip_win) {
                let host_hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
                win_tracker::sync_strip_to_host(strip_hwnd, host_hwnd);
                if expanded {
                    unsafe {
                        let _ = SetForegroundWindow(strip_hwnd);
                    }
                }
            }
        }
    }
}

pub fn on_hosted_window_user_moved(app: &AppHandle, hwnd_raw: isize) {
    let (matches_active, orientation) = orch_lock()
        .lock()
        .map(|st| {
            let cur = st.bound_hwnds.get(&st.active_host_id).copied().unwrap_or(0);
            (st.visible && cur == hwnd_raw, st.orientation)
        })
        .unwrap_or((false, LayoutOrientation::Horizontal));
    if !matches_active {
        return;
    }
    let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
    let mut rc = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rc).is_ok() } {
        let w = rc.right - rc.left;
        let h = rc.bottom - rc.top;
        if w >= 420 && h >= 400 {
            save_rect_for_orientation(
                app,
                orientation,
                SavedWindowRect {
                    x: rc.left,
                    y: rc.top,
                    w,
                    h,
                },
            );
        }
    }
}

pub fn on_hosted_window_closed_or_hidden(app: &AppHandle, host_id: &str) {
    let was_active = orch_lock()
        .lock()
        .map(|mut st| {
            if st.active_host_id == host_id && st.visible {
                st.visible = false;
                true
            } else {
                false
            }
        })
        .unwrap_or(false);
    if was_active {
        hide_strip(app);
        update_hook_visibility(app, false, None);
        push_snapshot_to_strip(app);
    }
}

pub fn on_tracked_host_vanished(app: &AppHandle, hwnd_raw: isize, destroyed: bool) {
    let should_hide = orch_lock()
        .lock()
        .map(|mut st| {
            // Ignore events fired immediately after our own intentional hide/switch
            if let Some(t) = st.last_intentional_change_at {
                if t.elapsed() < Duration::from_millis(450) {
                    return false;
                }
            }
            let cur = st.bound_hwnds.get(&st.active_host_id).copied().unwrap_or(0);
            if !st.visible || cur != hwnd_raw {
                return false;
            }
            if destroyed {
                let hid = st.active_host_id.clone();
                st.bound_hwnds.remove(&hid);
                st.saved_originals.remove(&hwnd_raw);
            }
            st.visible = false;
            true
        })
        .unwrap_or(false);
    if should_hide {
        hide_strip(app);
        update_hook_visibility(app, false, None);
        push_snapshot_to_strip(app);
    }
}

/// Immediately flushes all queued Ctrl-picked items into the active native host window
/// using native `CF_HDROP` + `CF_UNICODETEXT` paste so every app renders its OWN native cards!
pub fn flush_pending_native_picks(app: AppHandle) {
    std::thread::Builder::new()
        .name("atp-native-inject".to_string())
        .spawn(move || {
            let Some(shared) = app.try_state::<AppShared>() else {
                return;
            };
            let items = shared
                .pending_native_picks
                .lock()
                .map(|mut q| std::mem::take(&mut *q))
                .unwrap_or_default();
            if items.is_empty() {
                return;
            }

            // Ensure the active native host is summoned & visible
            if let Err(err) = summon_host(&app, None, true) {
                log::warn!("[NATIVE_INJECT] Failed to summon active host: {err}");
                // Fallback: copy prompt text to clipboard so user never loses their pick
                let joined: String = items
                    .iter()
                    .map(|i| i.prompt_text.trim())
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n\n");
                if !joined.is_empty() {
                    let _ = crate::universal::write_clipboard_unicode_text(&joined);
                }
                return;
            }

            let (host_id, hwnd_raw) = orch_lock()
                .lock()
                .map(|st| {
                    let hid = st.active_host_id.clone();
                    let raw = st.bound_hwnds.get(&hid).copied().unwrap_or(0);
                    (hid, raw)
                })
                .unwrap_or(("dsh".to_string(), 0));
            let custom = read_custom_hosts(&app);
            let label = adapters::host_display_label(&host_id, &custom);

            if hwnd_raw == 0 {
                log::warn!("[NATIVE_INJECT] Active host {host_id} has no bound HWND");
                return;
            }

            let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
            match native_inject::inject_picks_into_native_host(hwnd, &label, items) {
                Ok(msg) => {
                    if let Some(strip_win) = app.get_webview_window("bar") {
                        let _ = strip_win.emit("orch:toast", serde_json::json!({ "text": msg }));
                    }
                }
                Err(err) => {
                    log::warn!("[NATIVE_INJECT] Injection failed for {label}: {err}");
                    if let Some(strip_win) = app.get_webview_window("bar") {
                        let _ = strip_win.emit("orch:toast", serde_json::json!({ "text": err, "error": true }));
                    }
                }
            }
            push_snapshot_to_strip(&app);
        })
        .ok();
}

pub fn active_host_display_label(app: &AppHandle) -> String {
    let hid = orch_lock()
        .lock()
        .map(|s| s.active_host_id.clone())
        .unwrap_or_else(|_| "dsh".to_string());
    let custom = read_custom_hosts(app);
    adapters::host_display_label(&hid, &custom)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn horizontal_mode_preserves_native_natural_height_never_squashed() {
        let work = (0, 0, 2560, 1392);
        let rect = compute_host_slot_rect(
            work,
            LayoutOrientation::Horizontal,
            OrchestratorDockSide::Right,
            None,
            44,
            1.0,
        );
        assert_eq!(rect.w, 1080);
        assert_eq!(rect.h, 760);
        assert!(rect.y >= 44, "must leave headroom for top Control Strip");
        assert!(rect.x > 0 && rect.x + rect.w < 2560);
    }

    #[test]
    fn vertical_mode_docks_left_or_right_with_full_work_height_and_codex_min_width() {
        let work = (0, 0, 2560, 1392);
        let right = compute_host_slot_rect(
            work,
            LayoutOrientation::Vertical,
            OrchestratorDockSide::Right,
            None,
            44,
            1.0,
        );
        assert!(right.w >= 600, "must satisfy Codex 600px native min-width");
        assert_eq!(right.y, 44);
        assert_eq!(right.h, 1392 - 44 - 8);
        assert_eq!(right.x + right.w, 2560 - 4);

        let left = compute_host_slot_rect(
            work,
            LayoutOrientation::Vertical,
            OrchestratorDockSide::Left,
            None,
            44,
            1.0,
        );
        assert_eq!(left.x, 4);
        assert_eq!(left.w, right.w);
        assert_eq!(left.h, right.h);
    }

    #[test]
    fn horizontal_mode_remembers_and_clamps_user_resized_rect() {
        let work = (0, 0, 1920, 1032);
        let saved = SavedWindowRect {
            x: 320,
            y: 120,
            w: 1120,
            h: 820,
        };
        let rect = compute_host_slot_rect(
            work,
            LayoutOrientation::Horizontal,
            OrchestratorDockSide::Right,
            Some(saved),
            44,
            1.0,
        );
        assert_eq!(rect, saved);
    }
}
