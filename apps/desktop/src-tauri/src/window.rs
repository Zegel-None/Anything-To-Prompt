use crate::config::DockEdge;
use crate::pick::grounding::{dpi_scale_for_point, sanitize_dpi_scale, MonitorSpace};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};
use windows::core::{BOOL, PWSTR};
use windows::Win32::Foundation::{CloseHandle, COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmFlush, DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows::Win32::Graphics::Gdi::{
    CombineRgn, CreateRectRgn, CreateRoundRectRgn, DeleteObject, GetMonitorInfoW,
    MonitorFromPoint, MonitorFromWindow, RedrawWindow, SetWindowRgn, HRGN, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, RDW_ALLCHILDREN, RDW_FRAME, RDW_INVALIDATE, RGN_AND, RGN_OR,
};
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows::Win32::UI::Shell::{
    DefSubclassProc, RemoveWindowSubclass, SHAppBarMessage, SHQueryUserNotificationState,
    SetWindowSubclass, ABM_GETSTATE, ABS_AUTOHIDE, APPBARDATA, QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, EnumWindows, GetAncestor, GetClassNameW, GetClientRect, GetCursorPos,
    GetForegroundWindow, GetLayeredWindowAttributes, GetTopWindow, GetWindow, GetWindowLongPtrW,
    GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetForegroundWindow,
    SetLayeredWindowAttributes, SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, WindowFromPoint, GA_ROOT, GWL_EXSTYLE, GWL_STYLE, GW_HWNDNEXT, GW_HWNDPREV,
    HWND_NOTOPMOST, HWND_TOP, HWND_TOPMOST, LAYERED_WINDOW_ATTRIBUTES_FLAGS, LWA_ALPHA, SC_KEYMENU,
    SPI_SETWORKAREA, STYLESTRUCT, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOCOPYBITS, SWP_NOMOVE,
    SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_SHOW, SW_SHOWNOACTIVATE,
    WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WINDOWPOS, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_ERASEBKGND,
    WM_NCACTIVATE, WM_NCCALCSIZE, WM_NCDESTROY, WM_NCPAINT, WM_SETTINGCHANGE, WM_STYLECHANGING,
    WM_SYSCOMMAND, WM_WINDOWPOSCHANGING, WS_BORDER, WS_CAPTION, WS_CLIPCHILDREN, WS_CLIPSIBLINGS,
    WS_DLGFRAME, WS_EX_APPWINDOW, WS_EX_CLIENTEDGE, WS_EX_DLGMODALFRAME, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_STATICEDGE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    WS_EX_WINDOWEDGE, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_THICKFRAME,
    WS_VISIBLE,
};

pub const BOTTOM_MARGIN_DIP: i32 = 12;
pub const DEFAULT_LIP_HEIGHT_DIP: i32 = 56;
/// Constant backing stage height for Bar mode so opening/closing popups, menus, hover-peek,
/// unread toasts, and history sheets NEVER calls SetWindowPos / WM_SIZE on WebView2 (zero flash!).
/// Everything outside the active `SetWindowRgn` rounded-rect shapes is 100% transparent & click-through.
pub const BAR_STAGE_HEIGHT_DIP: i32 = 680;
/// Constant backing stage width (DIP) matching the maximum allowed bar/side width so switching
/// Horizontal <-> Vertical or dragging width (360..=960dip) NEVER resizes the WebView2 swapchain!
pub const BAR_STAGE_MAX_WIDTH_DIP: i32 = 960;
/// Unread wallet-card pop-out peek thickness in DIP for Left/Right/Top edges (~9px glowing card edge).
pub const DOCK_PEEK_DIP: i32 = 9;
/// Invisible edge-trigger hotzone width (physical px) for Left/Right/Top when idle (0px visible bleed).
pub const DOCK_INVISIBLE_HOTZONE_PX: i32 = 4;
/// Bottom dock handle-only hover zone height (DIP) right above the taskbar seam.
pub const DOCK_BOTTOM_HANDLE_ZONE_DIP: i32 = 20;
/// Width of the floating rounded Edge/Arc vertical side panel (both side-docked and free-floating vertical).
pub const SIDE_DOCK_WIDTH_DIP: i32 = 420;
/// Height ratio of the floating rounded vertical side panel relative to monitor work area height.
pub const SIDE_DOCK_HEIGHT_RATIO: f64 = 0.84;
/// Edge proximity threshold (physical px) for magnetic snap during handle drag.
pub const EDGE_SNAP_THRESHOLD_PX: i32 = 28;
/// Inward pull distance (physical px) from a docked edge to release dock back to free floating.
pub const UNDOCK_PULL_THRESHOLD_PX: i32 = 50;
/// Outer tolerance margin (DIP) around the union bounding box of active hit rects so fast mouse
/// sweeps toward the top drag handle never trigger premature `cursor-left` retraction.
pub const STAGE_UNION_LEAVE_MARGIN_DIP: i32 = 24;
/// Minimum continuous time (ms) the cursor must remain outside `union + margin` before the 60Hz
/// poller emits `cursor-left` to the WebView (matches acceptance criterion >= 250ms).
pub const STAGE_CURSOR_LEAVE_CONFIRM_MS: u64 = 260;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DockStateSnapshot {
    pub edge: DockEdge,
    pub collapsed: bool,
    pub vertical: bool,
    pub unread: bool,
    pub snap_preview: DockEdge,
}

#[derive(Debug, Clone, Copy)]
struct ActiveDockRuntime {
    edge: DockEdge,
    collapsed: bool,
    vertical_mode: bool,
    unread: bool,
    last_slid_edge: DockEdge,
    last_slid_collapsed: bool,
    work_bounds: (i32, i32, i32, i32), // (left, top, right, bottom) phys px of docked monitor
    composer_height_dip: i32,
    bar_width_dip: i32,
    side_width_dip: i32,
}

static ACTIVE_DOCK: Mutex<ActiveDockRuntime> = Mutex::new(ActiveDockRuntime {
    edge: DockEdge::None,
    collapsed: false,
    vertical_mode: false,
    unread: false,
    last_slid_edge: DockEdge::None,
    last_slid_collapsed: false,
    work_bounds: (0, 0, 1920, 1032),
    composer_height_dip: 92,
    bar_width_dip: 760,
    side_width_dip: SIDE_DOCK_WIDTH_DIP,
});
type ScaledShapeTuple = (i32, i32, i32, i32, i32);
static SLIDE_ANIM_GEN: AtomicU64 = AtomicU64::new(0);
static SLIDE_ANIM_ACTIVE: AtomicBool = AtomicBool::new(false);
static RGN_ANIM_LOCK: Mutex<()> = Mutex::new(());
static LAST_SCALED_SHAPES: Mutex<Vec<ScaledShapeTuple>> = Mutex::new(Vec::new());
static LAST_EXPANDED_SHAPES: Mutex<Vec<ScaledShapeTuple>> = Mutex::new(Vec::new());

pub fn is_slide_anim_active() -> bool {
    SLIDE_ANIM_ACTIVE.load(Ordering::Acquire)
}

pub fn cancel_slide_anim() {
    SLIDE_ANIM_GEN.fetch_add(1, Ordering::AcqRel);
    SLIDE_ANIM_ACTIVE.store(false, Ordering::Release);
}

pub fn is_bar_dragging() -> bool {
    BAR_DRAG_SESSION.lock().ok().and_then(|g| *g).is_some()
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct ShapeRectDip {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub r: i32,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HitRectDip {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MonitorMetricsDip {
    pub width_dip: i32,
    pub height_dip: i32,
    pub taskbar_height_dip: i32,
    #[serde(default)]
    pub taskbar_top_dip: i32,
    #[serde(default)]
    pub taskbar_left_dip: i32,
    #[serde(default)]
    pub taskbar_right_dip: i32,
    #[serde(default)]
    pub fullscreen_occluded: bool,
    pub scale_factor: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct StageMetricsSignature {
    width_dip: i32,
    height_dip: i32,
    taskbar_height_dip: i32,
    taskbar_top_dip: i32,
    taskbar_left_dip: i32,
    taskbar_right_dip: i32,
    fullscreen_occluded: bool,
}

impl From<&MonitorMetricsDip> for StageMetricsSignature {
    fn from(m: &MonitorMetricsDip) -> Self {
        Self {
            width_dip: m.width_dip,
            height_dip: m.height_dip,
            taskbar_height_dip: m.taskbar_height_dip,
            taskbar_top_dip: m.taskbar_top_dip,
            taskbar_left_dip: m.taskbar_left_dip,
            taskbar_right_dip: m.taskbar_right_dip,
            fullscreen_occluded: m.fullscreen_occluded,
        }
    }
}

static LAST_PUBLISHED_STAGE_METRICS: Mutex<Option<StageMetricsSignature>> = Mutex::new(None);

static FULL_STAGE_BAR_ACTIVE: AtomicBool = AtomicBool::new(false);
static STAGE_HIT_RECTS: Mutex<Vec<HitRectDip>> = Mutex::new(Vec::new());
static LAST_HIT_RECTS_LOG_SUMMARY: Mutex<(usize, Option<HitRectDip>)> =
    Mutex::new((usize::MAX, None));
static STAGE_POLLER: std::sync::OnceLock<std::thread::Thread> = std::sync::OnceLock::new();
static STAGE_WAKE_PENDING: AtomicBool = AtomicBool::new(false);

/// Called from WH_MOUSE_LL. Coalesce bursts without locks or window calls.
pub fn wake_stage_poller() {
    if !STAGE_WAKE_PENDING.load(Ordering::Relaxed)
        && !STAGE_WAKE_PENDING.swap(true, Ordering::AcqRel)
    {
        if let Some(thread) = STAGE_POLLER.get() {
            thread.unpark();
        }
    }
}

static STAGE_POLLER_STARTED: AtomicBool = AtomicBool::new(false);
/// Shared atomic click-through state across `init_full_stage_bar_window`, `focus_bar_window_foreground`,
/// and `start_stage_hit_poller` so OS `set_ignore_cursor_events` can never desync from the 60Hz poller.
static STAGE_IGNORING_CURSOR: AtomicBool = AtomicBool::new(true);
static STAGE_APP_HANDLE: std::sync::OnceLock<AppHandle> = std::sync::OnceLock::new();

pub fn is_full_stage_bar_active() -> bool {
    FULL_STAGE_BAR_ACTIVE.load(Ordering::Acquire)
}

pub fn compute_stage_ex_style_for_ignore(ex_style: u32, ignore: bool) -> u32 {
    if ignore {
        ex_style | WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0
    } else {
        ex_style & !WS_EX_TRANSPARENT.0
    }
}

/// Synchronously toggles `WS_EX_TRANSPARENT` on the top-level stage HWND without invoking
/// `bar_win.set_ignore_cursor_events(...)` (whose async `tao::WindowFlags::apply_diff` rewrote
/// `GWL_STYLE` from stale flags and stripped `WS_VISIBLE` ~100ms after `DoubleTapOpen`).
pub fn set_stage_ignore_cursor(bar_win: &WebviewWindow, ignore: bool) {
    STAGE_IGNORING_CURSOR.store(ignore, Ordering::Release);
    if let Some(hwnd) = hwnd_of(bar_win) {
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            let next_ex = compute_stage_ex_style_for_ignore(ex, ignore);
            if next_ex != ex {
                let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next_ex as usize as isize);
            }
            if is_full_stage_bar_active() && !IsWindowVisible(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
        }
    } else {
        let _ = bar_win.set_ignore_cursor_events(ignore);
    }
}

/// Computes the union bounding box (DIP) of all non-empty hit rects.
pub fn compute_hit_rects_union_dip(rects: &[HitRectDip]) -> Option<HitRectDip> {
    let mut min_x = i32::MAX;
    let mut min_y = i32::MAX;
    let mut max_r = i32::MIN;
    let mut max_b = i32::MIN;
    let mut any = false;
    for r in rects {
        if r.w <= 0 || r.h <= 0 {
            continue;
        }
        any = true;
        min_x = min_x.min(r.x);
        min_y = min_y.min(r.y);
        max_r = max_r.max(r.x.saturating_add(r.w));
        max_b = max_b.max(r.y.saturating_add(r.h));
    }
    if !any || max_r <= min_x || max_b <= min_y {
        return None;
    }
    Some(HitRectDip {
        x: min_x,
        y: min_y,
        w: max_r - min_x,
        h: max_b - min_y,
    })
}

/// Returns whether a DIP point lies within `rect` expanded by `margin` DIP on all sides.
pub fn is_dip_point_in_rect_with_margin(
    dip_x: i32,
    dip_y: i32,
    rect: HitRectDip,
    margin: i32,
) -> bool {
    let m = margin.max(0);
    dip_x >= rect.x.saturating_sub(m)
        && dip_x <= rect.x.saturating_add(rect.w).saturating_add(m)
        && dip_y >= rect.y.saturating_sub(m)
        && dip_y <= rect.y.saturating_add(rect.h).saturating_add(m)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StageLeaveEvent {
    None,
    CursorLeft { outside_ms: u64 },
    CursorEntered,
}

/// Debounced leave/re-entry tracker for the 60Hz stage cursor poller.
/// Prevents single-frame or fast-sweep exits from retracting hover-expanded sidebars by requiring
/// continuous time `>= confirm_ms` outside the union bounding box (+ margin).
#[derive(Debug, Clone, Copy)]
pub struct StagePollerLeaveTracker {
    was_inside_union: bool,
    outside_since_ms: Option<u64>,
    leave_notified: bool,
}

impl StagePollerLeaveTracker {
    pub fn new() -> Self {
        Self {
            was_inside_union: false,
            outside_since_ms: None,
            leave_notified: false,
        }
    }

    pub fn reset(&mut self) {
        self.was_inside_union = false;
        self.outside_since_ms = None;
        self.leave_notified = false;
    }

    pub fn step(
        &mut self,
        inside_union_margin: bool,
        dragging_capture: bool,
        now_ms: u64,
        confirm_ms: u64,
    ) -> StageLeaveEvent {
        if dragging_capture {
            self.outside_since_ms = None;
            return StageLeaveEvent::None;
        }
        if inside_union_margin {
            let was_notified = self.leave_notified;
            self.outside_since_ms = None;
            self.leave_notified = false;
            self.was_inside_union = true;
            return if was_notified {
                StageLeaveEvent::CursorEntered
            } else {
                StageLeaveEvent::None
            };
        }
        if !self.was_inside_union {
            return StageLeaveEvent::None;
        }
        let since = *self.outside_since_ms.get_or_insert(now_ms);
        let elapsed = now_ms.saturating_sub(since);
        if !self.leave_notified && elapsed >= confirm_ms {
            self.leave_notified = true;
            return StageLeaveEvent::CursorLeft { outside_ms: elapsed };
        }
        StageLeaveEvent::None
    }
}

pub fn set_stage_hit_rects(rects: Vec<HitRectDip>) {
    let count = rects.len();
    let union = compute_hit_rects_union_dip(&rects);
    if let Ok(mut guard) = STAGE_HIT_RECTS.lock() {
        *guard = rects;
    }
    wake_stage_poller();
    let summary = (count, union);
    let changed = LAST_HIT_RECTS_LOG_SUMMARY
        .lock()
        .map(|mut prev| {
            if *prev != summary {
                *prev = summary;
                true
            } else {
                false
            }
        })
        .unwrap_or(true);
    if changed {
        if let Some(u) = union {
            log::info!(
                "[HIT] bar_set_hit_rects count={} union=({},{} {}x{})",
                count,
                u.x,
                u.y,
                u.w,
                u.h
            );
        } else {
            log::info!("[HIT] bar_set_hit_rects count={} union=none", count);
        }
    }
}

/// Returns whether the frontend has established at least one interactive hit rect on the stage.
/// When `STAGE_HIT_RECTS` is empty (e.g. immediately after startup or `invalidate_stage_hit_rects`),
/// `WH_MOUSE_LL` avoids misclassifying clicks on the bar/handle as `OutsideClick`.
pub fn has_stage_hit_rects() -> bool {
    STAGE_HIT_RECTS
        .try_lock()
        .map(|g| !g.is_empty())
        .unwrap_or(true)
}

/// Drops the frontend-pushed hit rects so the window is click-through until the UI re-measures.
///
/// The rects are DIP coordinates measured against the viewport that existed when they were pushed.
/// The moment the stage is moved or resized (a display change, a summon onto another monitor) they
/// describe the old viewport, and the cursor poller would then keep the window interactive over the
/// wrong area. Clearing them fails safe: no rects means "click-through" until a fresh measurement
/// arrives.
pub fn invalidate_stage_hit_rects() {
    if let Ok(mut guard) = STAGE_HIT_RECTS.lock() {
        guard.clear();
    }
    wake_stage_poller();
    if let Ok(mut prev) = LAST_HIT_RECTS_LOG_SUMMARY.lock() {
        *prev = (0, None);
    }
}

/// Converts physical `TaskbarGeometry` into per-edge `(top, bottom, left, right)` DIP insets.
/// Ensures a Left/Right/Top taskbar never misreports its thickness as `taskbar_height_dip` (bottom).
pub fn compute_taskbar_insets_dip(taskbar: TaskbarGeometry, scale: f64) -> (i32, i32, i32, i32) {
    let safe_scale = scale.max(0.5);
    let dip = ((taskbar.thickness.max(0) as f64) / safe_scale).round() as i32;
    match taskbar.edge {
        TaskbarEdge::Top => (dip, 0, 0, 0),
        TaskbarEdge::Bottom => (0, dip, 0, 0),
        TaskbarEdge::Left => (0, 0, dip, 0),
        TaskbarEdge::Right => (0, 0, 0, dip),
        TaskbarEdge::Absent => (0, 0, 0, 0),
    }
}

fn record_published_stage_metrics(metrics: &MonitorMetricsDip) {
    if let Ok(mut guard) = LAST_PUBLISHED_STAGE_METRICS.lock() {
        *guard = Some(StageMetricsSignature::from(metrics));
    }
}

fn notify_full_stage_resynced() {
    if !is_full_stage_bar_active() {
        return;
    }
    if let Some(app) = STAGE_APP_HANDLE.get() {
        if let Some(bar_win) = app.get_webview_window("bar") {
            let metrics = query_stage_monitor_metrics(&bar_win);
            record_published_stage_metrics(&metrics);
            if let Ok(payload) = serde_json::to_value(metrics) {
                push_bar_lifecycle(&bar_win, "stage-resynced", payload);
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct StageHitSample {
    count: usize,
    hit_any: bool,
    hit_union_margin: bool,
    dip_x: i32,
    dip_y: i32,
    union: Option<HitRectDip>,
}

fn sample_stage_hit_rects(hwnd: HWND, pt: POINT, margin_dip: i32) -> StageHitSample {
    let empty = StageHitSample {
        count: 0,
        hit_any: false,
        hit_union_margin: false,
        dip_x: 0,
        dip_y: 0,
        union: None,
    };
    let Ok(guard) = STAGE_HIT_RECTS.try_lock() else {
        return empty;
    };
    let count = guard.len();
    let mut win_rect = RECT::default();
    let ok = unsafe { GetWindowRect(hwnd, &mut win_rect).is_ok() };
    if !ok {
        return StageHitSample { count, ..empty };
    }
    let scale = dpi_scale_for_hwnd(hwnd).max(0.5);
    let dip_x = ((pt.x - win_rect.left) as f64 / scale).round() as i32;
    let dip_y = ((pt.y - win_rect.top) as f64 / scale).round() as i32;
    if guard.is_empty() {
        return StageHitSample {
            count: 0,
            hit_any: false,
            hit_union_margin: false,
            dip_x,
            dip_y,
            union: None,
        };
    }
    let hit_any = guard.iter().any(|r| {
        dip_x >= r.x && dip_x <= r.x + r.w && dip_y >= r.y && dip_y <= r.y + r.h
    });
    let union = compute_hit_rects_union_dip(&guard);
    let hit_union_margin = hit_any
        || union
            .map(|u| is_dip_point_in_rect_with_margin(dip_x, dip_y, u, margin_dip))
            .unwrap_or(false);
    StageHitSample {
        count,
        hit_any,
        hit_union_margin,
        dip_x,
        dip_y,
        union,
    }
}

/// Non-blocking hit-test safe to call from `WH_MOUSE_LL` hook and 60Hz cursor poller.
pub fn is_point_in_stage_hit_rects(hwnd: HWND, pt: POINT) -> bool {
    sample_stage_hit_rects(hwnd, pt, 0).hit_any
}

/// Pure geometry helper converting the stage's visible DIP `hit_rects` union into a physical
/// screen-space capture rectangle expanded by `padding_px` (for shadows, rounded corners, and
/// outer badges) and clamped to `clamp_rc`.
///
/// When `ensure_point` falls inside `clamp_rc` (e.g. a click on a transient tooltip just outside
/// reported hit rects), the capture box is also expanded to cover `ensure_point ± padding_px`.
pub fn compute_stage_capture_rect_phys(
    win_rc: RECT,
    union_dip: HitRectDip,
    scale: f64,
    padding_px: i32,
    clamp_rc: RECT,
    ensure_point: Option<(i32, i32)>,
) -> Option<crate::captures::ScreenRect> {
    if union_dip.w <= 0 || union_dip.h <= 0 {
        return None;
    }
    let safe_scale = scale.max(0.5);
    let pad = padding_px.max(0);

    let mut left = win_rc
        .left
        .saturating_add(((union_dip.x as f64) * safe_scale).floor() as i32)
        .saturating_sub(pad);
    let mut top = win_rc
        .top
        .saturating_add(((union_dip.y as f64) * safe_scale).floor() as i32)
        .saturating_sub(pad);
    let mut right = win_rc
        .left
        .saturating_add((((union_dip.x.saturating_add(union_dip.w)) as f64) * safe_scale).ceil() as i32)
        .saturating_add(pad);
    let mut bottom = win_rc
        .top
        .saturating_add((((union_dip.y.saturating_add(union_dip.h)) as f64) * safe_scale).ceil() as i32)
        .saturating_add(pad);

    if let Some((px, py)) = ensure_point {
        if px >= clamp_rc.left && px < clamp_rc.right && py >= clamp_rc.top && py < clamp_rc.bottom {
            left = left.min(px.saturating_sub(pad));
            top = top.min(py.saturating_sub(pad));
            right = right.max(px.saturating_add(pad));
            bottom = bottom.max(py.saturating_add(pad));
        }
    }

    let clamped_l = left.max(clamp_rc.left);
    let clamped_t = top.max(clamp_rc.top);
    let clamped_r = right.min(clamp_rc.right);
    let clamped_b = bottom.min(clamp_rc.bottom);
    let w = clamped_r.saturating_sub(clamped_l);
    let h = clamped_b.saturating_sub(clamped_t);
    if w < 32 || h < 32 {
        return None;
    }
    Some(crate::captures::ScreenRect {
        x: clamped_l,
        y: clamped_t,
        w,
        h,
    })
}

/// Computes the tight physical capture bounds of the visible UI on ATP's full-stage bar window,
/// based on the frontend-reported `STAGE_HIT_RECTS` union plus DPI-scaled shadow padding.
pub fn stage_visible_capture_rect_phys(
    hwnd: HWND,
    padding_dip: i32,
    clamp_rc: RECT,
    ensure_point: Option<(i32, i32)>,
) -> Option<crate::captures::ScreenRect> {
    if hwnd.0.is_null() {
        return None;
    }
    let union = {
        let guard = STAGE_HIT_RECTS.try_lock().ok()?;
        compute_hit_rects_union_dip(&guard)?
    };
    let mut win_rc = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut win_rc).is_err() } {
        return None;
    }
    let scale = dpi_scale_for_hwnd(hwnd).max(0.5);
    let pad_px = ((padding_dip.max(0) as f64) * scale).round() as i32;
    compute_stage_capture_rect_phys(win_rc, union, scale, pad_px, clamp_rc, ensure_point)
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct MonitorGeometry {
    pub monitor_left: i32,
    pub monitor_top: i32,
    pub monitor_right: i32,
    pub monitor_bottom: i32,
    pub anchor_left: i32,
    pub anchor_top: i32,
    pub anchor_right: i32,
    pub anchor_bottom: i32,
}

pub fn hwnd_of(win: &WebviewWindow) -> Option<HWND> {
    win.hwnd().ok().map(|raw| HWND(raw.0))
}

pub fn dpi_scale_for_hwnd(hwnd: HWND) -> f64 {
    unsafe {
        let dpi = GetDpiForWindow(hwnd);
        if dpi == 0 {
            1.0
        } else {
            (dpi as f64) / 96.0
        }
    }
}

/// Which side of a monitor the real taskbar occupies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskbarEdge {
    Top,
    Bottom,
    Left,
    Right,
    /// No taskbar overlaps this monitor (common on secondary displays).
    Absent,
}

/// Geometry read from the live `Shell_TrayWnd` / `Shell_SecondaryTrayWnd` window.
///
/// The bar anchors to this instead of deriving a taskbar height from `rcMonitor - rcWork`. Those two
/// are only consistent while the display mode is stable: a resolution change (docking, or a remote
/// desktop session resizing the desktop) makes any cached difference describe a screen that no
/// longer exists, and the bar then floats where the taskbar used to be — mid-screen. A taskbar rect
/// is read fresh and describes the seam directly, so it stays correct across resolution changes.
#[derive(Debug, Clone, Copy)]
pub struct TaskbarGeometry {
    pub edge: TaskbarEdge,
    /// Physical rect `(left, top, right, bottom)`; all zero when `edge` is `Absent`.
    pub rect: (i32, i32, i32, i32),
    /// Physical thickness along the edge's perpendicular axis; 0 when absent.
    pub thickness: i32,
}

impl TaskbarGeometry {
    pub const fn absent() -> Self {
        Self {
            edge: TaskbarEdge::Absent,
            rect: (0, 0, 0, 0),
            thickness: 0,
        }
    }
}

unsafe extern "system" fn collect_taskbar_hwnds(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let out = &mut *(lparam.0 as *mut Vec<HWND>);
    let mut buf = [0u16; 96];
    let n = GetClassNameW(hwnd, &mut buf);
    if n > 0 {
        let class = String::from_utf16_lossy(&buf[..n as usize]);
        if class == "Shell_TrayWnd" || class == "Shell_SecondaryTrayWnd" {
            out.push(hwnd);
        }
    }
    BOOL(1)
}

/// Reads the taskbar that overlaps `monitor` (physical `(left, top, right, bottom)`).
///
/// Picks the taskbar with the largest overlap with the monitor, so a taskbar spanning several
/// displays is attributed to the one it actually covers most.
pub fn query_taskbar_geometry(monitor: (i32, i32, i32, i32)) -> TaskbarGeometry {
    let (ml, mt, mr, mb) = monitor;
    if mr <= ml || mb <= mt {
        return TaskbarGeometry::absent();
    }

    let mut hwnds: Vec<HWND> = Vec::new();
    let collected = unsafe {
        EnumWindows(
            Some(collect_taskbar_hwnds),
            LPARAM(&mut hwnds as *mut Vec<HWND> as isize),
        )
    };
    if collected.is_err() || hwnds.is_empty() {
        return TaskbarGeometry::absent();
    }

    let mut best: Option<((i32, i32, i32, i32), i64)> = None;
    for hwnd in hwnds {
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() {
                continue;
            }
            let mut rc = RECT::default();
            if GetWindowRect(hwnd, &mut rc).is_err() {
                continue;
            }
            let (w, h) = (rc.right - rc.left, rc.bottom - rc.top);
            if w <= 0 || h <= 0 {
                continue;
            }
            let overlap_w = (rc.right.min(mr) - rc.left.max(ml)).max(0);
            let overlap_h = (rc.bottom.min(mb) - rc.top.max(mt)).max(0);
            let overlap = overlap_w as i64 * overlap_h as i64;
            if overlap <= 0 {
                continue;
            }
            if best.map(|(_, o)| overlap > o).unwrap_or(true) {
                best = Some(((rc.left, rc.top, rc.right, rc.bottom), overlap));
            }
        }
    }

    let Some((rect, _)) = best else {
        return TaskbarGeometry::absent();
    };
    classify_taskbar_rect(monitor, rect)
}

/// Classifies one taskbar rect against one monitor.
///
/// Split out from window enumeration so the rejection rules can be tested directly: during a display
/// mode transition the monitor and the taskbar describe different desktops, and a bogus
/// classification there is what parked the docked handle inside an invisible sliver.
pub fn classify_taskbar_rect(
    monitor: (i32, i32, i32, i32),
    rect: (i32, i32, i32, i32),
) -> TaskbarGeometry {
    let (ml, mt, mr, mb) = monitor;
    let (l, t, r, b) = rect;
    let (thickness_v, thickness_h) = (b - t, r - l);
    if thickness_v <= 0 || thickness_h <= 0 {
        return TaskbarGeometry::absent();
    }
    let (mon_w, mon_h) = (mr - ml, mb - mt);

    // Classify by which edge the rect actually hugs, and reject anything implausible.
    //
    // A transition between display modes (a reboot settling, or a remote-desktop session
    // connecting) briefly leaves the queried monitor and the real taskbar describing different
    // desktops: a taskbar 1920px wide can be seen inside a monitor reported as 2560px wide. The
    // previous fallback chain then called that a *left* taskbar 1920px thick and derived a
    // 640x1440 "usable area", which parked the docked handle in a sliver nobody could see or click.
    // Requiring a tight hug plus a plausible thickness turns that state into `Absent`, which simply
    // means "no taskbar to subtract here" and leaves the geometry alone.
    let hug_tolerance = 4;
    let mut candidates: [(TaskbarEdge, i32, i32); 4] = [
        (TaskbarEdge::Bottom, thickness_v, (mb - b).abs()),
        (TaskbarEdge::Top, thickness_v, (t - mt).abs()),
        (TaskbarEdge::Left, thickness_h, (l - ml).abs()),
        (TaskbarEdge::Right, thickness_h, (r - mr).abs()),
    ];
    // Thinnest-hug first: the edge the rect is flush against is the one that describes it.
    candidates.sort_by_key(|(_, _, hug)| *hug);

    let (edge, thickness) = candidates
        .into_iter()
        .find(|(edge, thickness, hug)| {
            if *hug > hug_tolerance || *thickness <= 0 {
                return false;
            }
            // Thickness must be a thin band, never most of the screen.
            let limit = match edge {
                TaskbarEdge::Top | TaskbarEdge::Bottom => mon_h / 2,
                TaskbarEdge::Left | TaskbarEdge::Right => mon_w / 2,
                TaskbarEdge::Absent => 0,
            };
            *thickness < limit
        })
        .map(|(edge, thickness, _)| (edge, thickness))
        .unwrap_or((TaskbarEdge::Absent, 0));

    if edge == TaskbarEdge::Absent {
        return TaskbarGeometry::absent();
    }

    TaskbarGeometry {
        edge,
        rect,
        thickness: thickness.max(0),
    }
}

/// Z-order classification for windows checked on a monitor when determining whether a
/// fullscreen game or video occludes the Windows taskbar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZOrderWindowKind {
    Taskbar,
    FullscreenCandidate,
    Other,
}

/// Pure top-to-bottom Z-order occlusion classifier:
/// Returns `true` if a `FullscreenCandidate` appears before any `Taskbar` window on the same monitor,
/// or if neither is found and exclusive D3D fullscreen is active on that monitor.
/// If a `Taskbar` appears above the fullscreen window (e.g. Start Menu / Win key pressed over a game),
/// returns `false` so the Bar immediately restores taskbar clearance.
pub fn is_taskbar_occluded_in_zorder(
    zorder_top_to_bottom: &[ZOrderWindowKind],
    d3d_exclusive_fullscreen: bool,
) -> bool {
    for kind in zorder_top_to_bottom {
        match kind {
            ZOrderWindowKind::Taskbar => return false,
            ZOrderWindowKind::FullscreenCandidate => return true,
            ZOrderWindowKind::Other => {}
        }
    }
    d3d_exclusive_fullscreen
}

/// Resolves the effective taskbar geometry after factoring in Windows Auto-Hide (`ABS_AUTOHIDE`)
/// and fullscreen game/video occlusion on the target monitor.
pub fn resolve_effective_taskbar(
    raw_taskbar: TaskbarGeometry,
    auto_hide_enabled: bool,
    fullscreen_occluded: bool,
) -> TaskbarGeometry {
    if fullscreen_occluded || auto_hide_enabled {
        TaskbarGeometry::absent()
    } else {
        raw_taskbar
    }
}

/// Returns `true` when Windows taskbar auto-hide (`ABS_AUTOHIDE`) is enabled globally.
pub fn is_taskbar_auto_hide_enabled() -> bool {
    let mut abd = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        ..Default::default()
    };
    let state = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut abd) };
    (state & (ABS_AUTOHIDE as usize)) != 0
}

fn is_window_cloaked(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    let ok = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut std::ffi::c_void,
            std::mem::size_of::<u32>() as u32,
        )
        .is_ok()
    };
    ok && cloaked != 0
}

fn extended_or_window_rect(hwnd: HWND) -> Option<RECT> {
    let mut rc = RECT::default();
    let dwm_ok = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut rc as *mut RECT as *mut std::ffi::c_void,
            std::mem::size_of::<RECT>() as u32,
        )
        .is_ok()
    };
    if dwm_ok && rc.right > rc.left && rc.bottom > rc.top {
        return Some(rc);
    }
    if unsafe { GetWindowRect(hwnd, &mut rc).is_ok() } && rc.right > rc.left && rc.bottom > rc.top {
        Some(rc)
    } else {
        None
    }
}

fn is_non_app_shell_host_class(class_name: &str) -> bool {
    matches!(
        class_name,
        "Progman"
            | "WorkerW"
            | "Shell_InputSwitchTopLevelWindow"
            | "XamlExplorerHostIslandWindow"
            | "NotifyIconOverflowWindow"
            | "EdgeUiInputTopWndClass"
            | "NativeHWNDHost"
    )
}

fn query_monitor_fullscreen_occlusion(monitor: (i32, i32, i32, i32), own_pid: u32) -> bool {
    let (ml, mt, mr, mb) = monitor;
    if mr <= ml || mb <= mt {
        return false;
    }
    unsafe {
        let hmon = MonitorFromPoint(
            POINT {
                x: (ml + mr) / 2,
                y: (mt + mb) / 2,
            },
            MONITOR_DEFAULTTONEAREST,
        );

        let mut zorder: Vec<ZOrderWindowKind> = Vec::with_capacity(16);
        let mut cur = GetTopWindow(None).unwrap_or_default();
        let mut steps = 0usize;
        while !cur.0.is_null() && steps < 512 {
            steps += 1;
            let next = GetWindow(cur, GW_HWNDNEXT).unwrap_or_default();

            if IsWindowVisible(cur).as_bool()
                && !IsIconic(cur).as_bool()
                && !is_window_cloaked(cur)
            {
                let mut pid = 0u32;
                GetWindowThreadProcessId(cur, Some(&mut pid));
                // Skip our own Bar / Overlay windows so summoning or clicking the Bar over a
                // fullscreen game keeps fullscreen occlusion active.
                if pid != own_pid {
                    let cls = get_hwnd_class_name(cur);
                    if cls == "Shell_TrayWnd" || cls == "Shell_SecondaryTrayWnd" {
                        if let Some(rc) = extended_or_window_rect(cur) {
                            let overlap_w = (rc.right.min(mr) - rc.left.max(ml)).max(0);
                            let overlap_h = (rc.bottom.min(mb) - rc.top.max(mt)).max(0);
                            if overlap_w > 0 && overlap_h > 0 {
                                zorder.push(ZOrderWindowKind::Taskbar);
                                break;
                            }
                        }
                    } else if !is_non_app_shell_host_class(&cls) {
                        let ex = GetWindowLongPtrW(cur, GWL_EXSTYLE) as u32;
                        let is_tool = (ex & WS_EX_TOOLWINDOW.0) != 0;
                        let is_clickthrough_overlay = (ex & WS_EX_TRANSPARENT.0) != 0
                            && (ex & WS_EX_LAYERED.0) != 0;
                        if !is_tool && !is_clickthrough_overlay {
                            if let Some(rc) = extended_or_window_rect(cur) {
                                let covers_mon = rc.left <= ml + 2
                                    && rc.top <= mt + 2
                                    && rc.right >= mr - 2
                                    && rc.bottom >= mb - 2;
                                if covers_mon {
                                    let win_mon = MonitorFromWindow(cur, MONITOR_DEFAULTTONEAREST);
                                    if win_mon == hmon || (mr - ml > 0 && mb - mt > 0) {
                                        zorder.push(ZOrderWindowKind::FullscreenCandidate);
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }
            }

            cur = next;
        }

        let mut d3d_exclusive = false;
        if let Ok(quns) = SHQueryUserNotificationState() {
            if quns == QUNS_RUNNING_D3D_FULL_SCREEN {
                let fg = GetForegroundWindow();
                if !fg.0.is_null() {
                    let mut fg_pid = 0u32;
                    GetWindowThreadProcessId(fg, Some(&mut fg_pid));
                    if fg_pid == own_pid || MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST) == hmon
                    {
                        d3d_exclusive = true;
                    }
                }
            }
        }

        is_taskbar_occluded_in_zorder(&zorder, d3d_exclusive)
    }
}

fn query_effective_taskbar_state(monitor: (i32, i32, i32, i32)) -> (TaskbarGeometry, bool) {
    let raw = query_taskbar_geometry(monitor);
    let auto_hide = is_taskbar_auto_hide_enabled();
    let fullscreen_occluded = query_monitor_fullscreen_occlusion(monitor, std::process::id());
    let effective = resolve_effective_taskbar(raw, auto_hide, fullscreen_occluded);
    (effective, fullscreen_occluded)
}

/// Usable area of `monitor` once the real taskbar is removed from the side it occupies.
///
/// This is deliberately derived from the taskbar rect rather than `MONITORINFO::rcWork`: `rcWork` is
/// queried once and cached in `ACTIVE_DOCK`, so after a resolution change it describes the previous
/// desktop and places the bar against a seam that has moved.
pub fn work_bounds_from_taskbar(
    monitor: (i32, i32, i32, i32),
    taskbar: TaskbarGeometry,
) -> (i32, i32, i32, i32) {
    let (ml, mt, mr, mb) = monitor;
    let (tl, tt, tr, tb) = taskbar.rect;
    let bounds = match taskbar.edge {
        // The usable area stops at the taskbar's inner edge: the bar sits against the taskbar's
        // near side, not the monitor's outer border.
        TaskbarEdge::Bottom => (ml, mt, mr, tt.clamp(mt, mb)),
        TaskbarEdge::Top => (ml, tb.clamp(mt, mb), mr, mb),
        TaskbarEdge::Left => (tr.clamp(ml, mr), mt, mr, mb),
        TaskbarEdge::Right => (ml, mt, tl.clamp(ml, mr), mb),
        TaskbarEdge::Absent => (ml, mt, mr, mb),
    };

    // Last line of defence: a docked handle placed inside a sliver is invisible and unclickable, so
    // never return an area that is less than half the monitor on either axis. Better to ignore a
    // taskbar we could not make sense of than to shrink the desktop to nothing.
    let (bl, bt, br, bb) = bounds;
    let plausible = (br - bl) * 2 >= (mr - ml) && (bb - bt) * 2 >= (mb - mt);
    if plausible {
        bounds
    } else {
        (ml, mt, mr, mb)
    }
}

pub fn compute_bottom_anchored_rect(
    anchor: (i32, i32, i32, i32), // (left, top, right, bottom) in physical px
    width_dip: i32,
    height_dip: i32,
    margin_dip: i32,
    scale: f64,
) -> (i32, i32, i32, i32) {
    let (left, top, right, bottom) = anchor;
    let avail_w = (right - left).max(320);
    let avail_h = (bottom - top).max(120);

    let phys_w = ((width_dip as f64) * scale).round() as i32;
    let phys_h = ((height_dip as f64) * scale).round() as i32;
    let phys_margin = ((margin_dip as f64) * scale).round() as i32;

    let clamped_w = phys_w.clamp(320, avail_w);
    let clamped_h = phys_h.clamp(40, (avail_h - phys_margin).max(40));

    let x = left + (avail_w - clamped_w) / 2;
    let y = bottom - phys_margin - clamped_h;
    (x, y, clamped_w, clamped_h)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CustomBarAnchor {
    center_x: i32,
    bottom_y: i32,
}

#[derive(Debug, Clone, Copy)]
struct BarDragSession {
    start_cursor: POINT,
    start_rect: RECT,
    started_edge: DockEdge,
    snap_preview: DockEdge,
    undocked_in_drag: bool,
    moved_enough: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DragStepResult {
    pub moved: bool,
    pub snap_preview: DockEdge,
    pub undocked: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DragEndResult {
    pub snapped_edge: DockEdge,
    pub undocked: bool,
}

static CUSTOM_BAR_ANCHOR: Mutex<Option<CustomBarAnchor>> = Mutex::new(None);
static BAR_DRAG_SESSION: Mutex<Option<BarDragSession>> = Mutex::new(None);

pub fn get_dock_runtime_snapshot() -> DockStateSnapshot {
    let (edge, collapsed, vertical, unread) = ACTIVE_DOCK
        .lock()
        .map(|d| (d.edge, d.collapsed, d.vertical_mode, d.unread))
        .unwrap_or((DockEdge::None, false, false, false));
    let snap_preview = BAR_DRAG_SESSION
        .lock()
        .ok()
        .and_then(|g| g.map(|s| s.snap_preview))
        .unwrap_or(DockEdge::None);
    DockStateSnapshot {
        edge,
        collapsed,
        vertical,
        unread,
        snap_preview,
    }
}

pub fn set_dock_vertical_mode(vertical: bool) {
    if let Ok(mut guard) = ACTIVE_DOCK.lock() {
        guard.vertical_mode = vertical;
    }
}

pub fn set_dock_side_width_dip(width_dip: i32) {
    if let Ok(mut guard) = ACTIVE_DOCK.lock() {
        guard.side_width_dip = width_dip.clamp(360, 960);
    }
}

pub fn set_dock_bar_width_dip(width_dip: i32) {
    if let Ok(mut guard) = ACTIVE_DOCK.lock() {
        guard.bar_width_dip = width_dip.clamp(420, 960);
    }
}

pub fn compute_constant_stage_phys(work_bounds: (i32, i32, i32, i32), scale: f64) -> (i32, i32) {
    let (wl, wt, wr, wb) = work_bounds;
    let avail_w = (wr - wl).max(360);
    let avail_h = (wb - wt).max(420);
    let stage_w = (((BAR_STAGE_MAX_WIDTH_DIP as f64) * scale).round() as i32).clamp(360, avail_w);
    let side_h = ((avail_h as f64) * SIDE_DOCK_HEIGHT_RATIO).round() as i32;
    let min_stage_h = ((BAR_STAGE_HEIGHT_DIP as f64) * scale).round() as i32;
    let stage_h = side_h.max(min_stage_h).clamp(420, avail_h);
    (stage_w, stage_h)
}

pub fn get_dock_side_width_dip() -> i32 {
    ACTIVE_DOCK
        .lock()
        .map(|d| d.side_width_dip.clamp(360, 960))
        .unwrap_or(SIDE_DOCK_WIDTH_DIP)
}

pub fn set_dock_unread(unread: bool) {
    if let Ok(mut guard) = ACTIVE_DOCK.lock() {
        guard.unread = unread;
    }
}

pub fn set_active_dock_state(edge: DockEdge, collapsed: bool, monitor_pt: Option<POINT>) {
    let bounds = monitor_pt
        .map(query_monitor_work_bounds_at)
        .unwrap_or_else(|| {
            let mut pt = POINT::default();
            unsafe {
                let _ = GetCursorPos(&mut pt);
            }
            query_monitor_work_bounds_at(pt)
        });
    if let Ok(mut guard) = ACTIVE_DOCK.lock() {
        guard.edge = edge;
        guard.collapsed = collapsed;
        if !collapsed {
            guard.unread = false;
        }
        if edge.is_docked() {
            guard.work_bounds = bounds;
        } else {
            guard.last_slid_edge = DockEdge::None;
            guard.last_slid_collapsed = false;
        }
    }
    if edge.is_docked() {
        if let Ok(mut anchor) = CUSTOM_BAR_ANCHOR.lock() {
            *anchor = None;
        }
    }
}

pub fn update_dock_composer_height_dip(composer_h_dip: i32) {
    if composer_h_dip > 30 {
        if let Ok(mut guard) = ACTIVE_DOCK.lock() {
            guard.composer_height_dip = composer_h_dip.clamp(64, 280);
        }
    }
}

pub fn compute_docked_bar_rect(
    edge: DockEdge,
    _collapsed: bool,
    _unread: bool,
    _vertical_mode: bool,
    work_bounds: (i32, i32, i32, i32),
    _bar_width_dip: i32,
    _composer_h_dip: i32,
    scale: f64,
) -> (i32, i32, i32, i32) {
    let (wl, wt, wr, wb) = work_bounds;
    let avail_w = (wr - wl).max(360);
    let avail_h = (wb - wt).max(420);
    let (stage_w, stage_h) = compute_constant_stage_phys(work_bounds, scale);
    let phys_margin = ((BOTTOM_MARGIN_DIP as f64) * scale).round() as i32;

    // Constant-size backing stage (`960dip × max(680dip, 84% work_h)`) across ALL 4 dock edges
    // AND free-floating horizontal/vertical! Switching Horizontal <-> Vertical, switching edges,
    // or resizing width NEVER triggers WM_SIZE / WebView2 swapchain reallocation (zero half-width tear!).
    match edge {
        DockEdge::Bottom => {
            let x = wl + (avail_w - stage_w) / 2;
            let y = wb - stage_h;
            (x, y, stage_w, stage_h)
        }
        DockEdge::Top => {
            let x = wl + (avail_w - stage_w) / 2;
            (x, wt, stage_w, stage_h)
        }
        DockEdge::Left => {
            let y = wt + (avail_h - stage_h) / 2;
            (wl, y, stage_w, stage_h)
        }
        DockEdge::Right => {
            let y = wt + (avail_h - stage_h) / 2;
            (wr - stage_w, y, stage_w, stage_h)
        }
        DockEdge::None => {
            let x = wl + (avail_w - stage_w) / 2;
            let y = (wb - phys_margin - stage_h).max(wt);
            (x, y, stage_w, stage_h)
        }
    }
}

/// Computes the exact local physical `SetWindowRgn` shape for a collapsed docked Bar:
/// - Left/Right/Top idle -> `None` (1x1 transparent keepalive bezel pixel, 0px visible!)
/// - Left/Right/Top unread -> `Some((l, t, r, b, diam))` (~9dip glowing wallet-card edge)
/// - Bottom -> `Some((l, t, r, b, diam))` (centered minimal handle pill)
pub fn compute_dock_collapsed_shape_phys(
    edge: DockEdge,
    unread: bool,
    phys_w: i32,
    phys_h: i32,
    scale: f64,
) -> Option<(i32, i32, i32, i32, i32)> {
    let peek = ((DOCK_PEEK_DIP as f64) * scale).round().max(8.0) as i32;
    let r_edge = (16.0 * scale).round() as i32;
    let bar_w_dip = ACTIVE_DOCK
        .lock()
        .map(|d| d.bar_width_dip.clamp(420, 960))
        .unwrap_or(760);
    let bar_w_phys = (((bar_w_dip as f64) * scale).round() as i32).min(phys_w);
    match edge {
        DockEdge::Left => {
            if unread {
                Some((0, 0, peek.min(phys_w), phys_h, r_edge))
            } else {
                None
            }
        }
        DockEdge::Right => {
            if unread {
                Some(((phys_w - peek).max(0), 0, phys_w, phys_h, r_edge))
            } else {
                None
            }
        }
        DockEdge::Top => {
            if unread {
                let l = ((phys_w - bar_w_phys) / 2).max(0);
                // Inset downward slightly from y=0 so the top handle stays completely inside the
                // clickable safe area away from Windows Aero Snap / monitor bezel edge (#1).
                let top_inset = (10.0 * scale).round() as i32;
                let bottom = (top_inset + peek).min(phys_h);
                Some((l, top_inset, (l + bar_w_phys).min(phys_w), bottom, r_edge))
            } else {
                None
            }
        }
        DockEdge::Bottom => {
            let hw = (76.0 * scale).round() as i32;
            let hh = (20.0 * scale).round() as i32;
            let l = ((phys_w - hw) / 2).max(0);
            let t = (phys_h - hh).max(0);
            let diam = (16.0 * scale).round() as i32;
            Some((l, t, (l + hw).min(phys_w), phys_h, diam))
        }
        DockEdge::None => None,
    }
}

pub fn detect_snap_edge_for_cursor(
    cur: POINT,
    work_bounds: (i32, i32, i32, i32),
    moved_enough: bool,
) -> DockEdge {
    detect_snap_edge_for_cursor_oriented(cur, work_bounds, moved_enough, true)
}

/// Orientation-aware edge snap:
/// - Both Horizontal and Vertical bars can snap to ALL 4 edges (Top/Bottom/Left/Right) + None.
/// - Dragging a Horizontal bar to Left/Right snaps to that side edge, and `apply_dock_edge_inner`
///   enforces the invariant `Left|Right => vertical_mode = true` (auto-switching to Vertical),
///   while dragging a Vertical bar to Top/Bottom preserves `vertical_mode = true` (#2).
pub fn detect_snap_edge_for_cursor_oriented(
    cur: POINT,
    work_bounds: (i32, i32, i32, i32),
    moved_enough: bool,
    _vertical_mode: bool,
) -> DockEdge {
    if !moved_enough {
        return DockEdge::None;
    }
    let (wl, wt, wr, wb) = work_bounds;
    let d_left = (cur.x - wl).abs();
    let d_right = (wr - cur.x).abs();
    let d_top = (cur.y - wt).abs();
    let d_bottom = (wb - cur.y).abs();

    // Pick closest edge within magnetic snap zone (Bottom requires explicit pull to taskbar seam)
    let mut best = (DockEdge::None, i32::MAX);
    if cur.x <= wl + EDGE_SNAP_THRESHOLD_PX && d_left < best.1 {
        best = (DockEdge::Left, d_left);
    }
    if cur.x >= wr - EDGE_SNAP_THRESHOLD_PX && d_right < best.1 {
        best = (DockEdge::Right, d_right);
    }
    if cur.y <= wt + EDGE_SNAP_THRESHOLD_PX && d_top < best.1 {
        best = (DockEdge::Top, d_top);
    }
    if cur.y >= wb - (EDGE_SNAP_THRESHOLD_PX + 12) && d_bottom < best.1 {
        best = (DockEdge::Bottom, d_bottom);
    }
    best.0
}

pub fn should_undock_on_inward_pull(
    started_edge: DockEdge,
    start_cursor: POINT,
    cur: POINT,
) -> bool {
    match started_edge {
        DockEdge::Left => cur.x - start_cursor.x >= UNDOCK_PULL_THRESHOLD_PX,
        DockEdge::Right => start_cursor.x - cur.x >= UNDOCK_PULL_THRESHOLD_PX,
        DockEdge::Top => cur.y - start_cursor.y >= UNDOCK_PULL_THRESHOLD_PX,
        DockEdge::Bottom => start_cursor.y - cur.y >= UNDOCK_PULL_THRESHOLD_PX,
        DockEdge::None => false,
    }
}

/// Checks if the physical cursor point lies inside the dock wakeup trigger zone:
/// - Left / Right / Top: ultra-thin 4px invisible screen-edge hotzone when idle, or ~13dip wallet strip when unread
/// - Bottom: centered minimal handle pill zone right above the taskbar seam
pub fn is_cursor_in_dock_peek_zone(bar_win: &WebviewWindow) -> bool {
    let Some(hwnd) = hwnd_of(bar_win) else {
        return false;
    };
    let dock = ACTIVE_DOCK.lock().ok().map(|d| *d);
    let Some(dock) = dock else {
        return false;
    };
    if !dock.edge.is_docked() || !dock.collapsed {
        return false;
    }
    let scale = dpi_scale_for_hwnd(hwnd);
    let edge_zone = if dock.unread {
        (((DOCK_PEEK_DIP + 4) as f64) * scale).round() as i32
    } else {
        DOCK_INVISIBLE_HOTZONE_PX
    };
    let bottom_zone = ((DOCK_BOTTOM_HANDLE_ZONE_DIP as f64) * scale).round() as i32;
    let bottom_half_w = (72.0 * scale).round() as i32;
    unsafe {
        let mut pt = POINT::default();
        let mut rc = RECT::default();
        if GetCursorPos(&mut pt).is_err() || GetWindowRect(hwnd, &mut rc).is_err() {
            return false;
        }
        let (wl, wt, wr, wb) = dock.work_bounds;
        match dock.edge {
            DockEdge::Bottom => {
                let cx = wl + (wr - wl) / 2;
                pt.x >= cx - bottom_half_w
                    && pt.x <= cx + bottom_half_w
                    && pt.y >= wb - bottom_zone
                    && pt.y <= wb + 2
            }
            DockEdge::Top => {
                // Include the 10dip downward inset so hovering the inset top collapsed handle
                // reliably wakes the bar without fighting the y=0 screen bezel (#1).
                let top_inset = (10.0 * scale).round() as i32;
                let top_zone = (top_inset + edge_zone).max((24.0 * scale).round() as i32);
                pt.x >= rc.left && pt.x <= rc.right && pt.y >= wt - 2 && pt.y <= wt + top_zone
            }
            DockEdge::Left => {
                pt.y >= rc.top && pt.y <= rc.bottom && pt.x >= wl - 2 && pt.x <= wl + edge_zone
            }
            DockEdge::Right => {
                pt.y >= rc.top && pt.y <= rc.bottom && pt.x >= wr - edge_zone && pt.x <= wr + 2
            }
            DockEdge::None => false,
        }
    }
}

/// Checks if the cursor is currently inside the visible interactive shapes of the expanded Bar.
pub fn is_cursor_inside_bar_now(bar_win: &WebviewWindow) -> bool {
    let Some(hwnd) = hwnd_of(bar_win) else {
        return false;
    };
    unsafe {
        let mut pt = POINT::default();
        if GetCursorPos(&mut pt).is_err() {
            return false;
        }
        is_point_inside_bar_shapes(pt, hwnd)
    }
}

/// Returns `true` if a non-desktop, non-ATP foreground window currently covers the full monitor
/// where the docked Bar lives (used to auto-hide the 10px edge strip during fullscreen video/games).
pub fn is_fullscreen_on_dock_monitor(own_bar_hwnd: Option<HWND>) -> bool {
    let dock = ACTIVE_DOCK.lock().ok().map(|d| *d);
    let Some(dock) = dock else {
        return false;
    };
    if !dock.edge.is_docked() {
        return false;
    }
    let (wl, wt, wr, wb) = dock.work_bounds;
    let center = POINT {
        x: (wl + wr) / 2,
        y: (wt + wb) / 2,
    };
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() || Some(fg) == own_bar_hwnd {
            return false;
        }
        let mut fg_pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut fg_pid));
        if fg_pid == std::process::id() {
            return false;
        }
        let dock_mon = MonitorFromPoint(center, MONITOR_DEFAULTTONEAREST);
        let fg_mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        if fg_mon != dock_mon {
            return false;
        }
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(dock_mon, &mut mi).as_bool() {
            return false;
        }
        let mut fg_rc = RECT::default();
        if GetWindowRect(fg, &mut fg_rc).is_err() {
            return false;
        }
        let covers = fg_rc.left <= mi.rcMonitor.left
            && fg_rc.top <= mi.rcMonitor.top
            && fg_rc.right >= mi.rcMonitor.right
            && fg_rc.bottom >= mi.rcMonitor.bottom;
        if !covers {
            return false;
        }
        let cls = get_hwnd_class_name(fg);
        cls != "Progman" && cls != "WorkerW"
    }
}

pub fn compute_custom_anchored_rect(
    center_x: i32,
    bottom_y: i32,
    phys_w: i32,
    phys_h: i32,
    bounds: (i32, i32, i32, i32),
) -> (i32, i32) {
    let (left, top, right, bottom) = bounds;
    let min_x = left;
    let max_x = (right - phys_w).max(left);
    let x = (center_x - phys_w / 2).clamp(min_x, max_x);
    let min_y = top;
    let max_y = (bottom - phys_h).max(top);
    let y = (bottom_y - phys_h).clamp(min_y, max_y);
    (x, y)
}

fn query_monitor_work_bounds_at(pt: POINT) -> (i32, i32, i32, i32) {
    unsafe {
        let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            // Derive the usable area from the live taskbar rect rather than trusting `rcWork`.
            // `rcWork` is a snapshot the shell refreshes on its own schedule, so immediately after a
            // resolution change (docking, or a remote-desktop session resizing the desktop) it can
            // still describe the previous desktop and leave the bar floating where the taskbar used
            // to be. The taskbar window rect is read here and now.
            let monitor = (
                mi.rcMonitor.left,
                mi.rcMonitor.top,
                mi.rcMonitor.right,
                mi.rcMonitor.bottom,
            );
            work_bounds_from_taskbar(monitor, query_effective_taskbar_state(monitor).0)
        } else {
            (0, 0, 1920, 1032)
        }
    }
}

pub fn begin_bar_drag(bar_win: &WebviewWindow) -> bool {
    let Some(hwnd) = hwnd_of(bar_win) else {
        return false;
    };
    let started_edge = ACTIVE_DOCK
        .lock()
        .map(|d| d.edge)
        .unwrap_or(DockEdge::None);
    unsafe {
        let mut pt = POINT::default();
        let mut rc = RECT::default();
        if GetCursorPos(&mut pt).is_err() || GetWindowRect(hwnd, &mut rc).is_err() {
            return false;
        }
        if let Ok(mut guard) = BAR_DRAG_SESSION.lock() {
            *guard = Some(BarDragSession {
                start_cursor: pt,
                start_rect: rc,
                started_edge,
                snap_preview: DockEdge::None,
                undocked_in_drag: false,
                moved_enough: false,
            });
        }
        log::info!(
            "[DRAG] begin_bar_drag started_edge={:?} moved_enough=false snap_preview=None undocked_in_drag=false pt=({},{})",
            started_edge,
            pt.x,
            pt.y
        );
        true
    }
}

pub fn step_bar_drag(bar_win: &WebviewWindow) -> DragStepResult {
    let empty = DragStepResult {
        moved: false,
        snap_preview: DockEdge::None,
        undocked: false,
    };
    let Some(hwnd) = hwnd_of(bar_win) else {
        return empty;
    };
    let Some(mut sess) = BAR_DRAG_SESSION.lock().ok().and_then(|g| *g) else {
        return empty;
    };
    let prev_state = (sess.moved_enough, sess.snap_preview, sess.undocked_in_drag);
    unsafe {
        let mut cur = POINT::default();
        if GetCursorPos(&mut cur).is_err() {
            return empty;
        }
        let dx = cur.x - sess.start_cursor.x;
        let dy = cur.y - sess.start_cursor.y;
        if dx.abs() >= 14 || dy.abs() >= 14 {
            sess.moved_enough = true;
        }
        if sess.started_edge.is_docked()
            && should_undock_on_inward_pull(sess.started_edge, sess.start_cursor, cur)
        {
            sess.undocked_in_drag = true;
        }
        let w = (sess.start_rect.right - sess.start_rect.left).max(320);
        let h = (sess.start_rect.bottom - sess.start_rect.top).max(40);
        let scale = dpi_scale_for_hwnd(hwnd);
        let (comp_h_dip, is_vert, bar_w_dip, side_w_dip) = ACTIVE_DOCK
            .lock()
            .map(|d| {
                (
                    d.composer_height_dip,
                    d.vertical_mode || d.edge.is_side(),
                    d.bar_width_dip,
                    d.side_width_dip,
                )
            })
            .unwrap_or((92, false, 760, SIDE_DOCK_WIDTH_DIP));
        let comp_h = ((comp_h_dip.clamp(68, 260) as f64) * scale).round() as i32;
        let panel_w = (((if is_vert { side_w_dip } else { bar_w_dip } as f64) * scale).round() as i32)
            .clamp(320, w);
        // Horizontal offset of the visible panel inside the constant 960dip stage HWND
        let panel_off_x = match sess.started_edge {
            DockEdge::Left => 0,
            DockEdge::Right => (w - panel_w).max(0),
            _ => ((w - panel_w) / 2).max(0),
        };
        let work_bounds = query_monitor_work_bounds_at(cur);
        let (ml, mt, mr, mb) = work_bounds;
        // When sliding a side-docked vertical sidebar along its side edge (not yet pulled inward
        // to undock), exclude Top/Bottom magnetic snap so reaching for or dragging the top handle
        // never accidentally re-docks to the top edge.
        let allow_edge_snap = !sess.started_edge.is_side() || sess.undocked_in_drag;
        let mut snap_preview = if allow_edge_snap {
            detect_snap_edge_for_cursor_oriented(cur, work_bounds, sess.moved_enough, is_vert)
        } else {
            DockEdge::None
        };

        // Allow free movement of the visible panel across the entire monitor:
        let min_x = ml - panel_off_x - panel_w + 120.min(panel_w);
        let max_x = mr - panel_off_x - 120.min(panel_w);
        let (min_y, max_y) = if sess.started_edge == DockEdge::Top && !is_vert {
            (mt, (mb - comp_h.min(h)).max(mt))
        } else if is_vert {
            (mt - 32, (mb - 120.min(h)).max(mt - 32))
        } else {
            let top_allow = mt - (h - comp_h.min(h)).max(0);
            (top_allow, (mb - h).max(top_allow))
        };
        let raw_y = sess.start_rect.top + dy;
        let x = (sess.start_rect.left + dx).clamp(min_x, max_x.max(min_x));
        let y = raw_y.clamp(min_y, max_y);

        // When dragging a horizontal bar downward by its top handle, pushing the composer bottom
        // hard past the taskbar seam also snaps cleanly to Bottom dock (no need to push cursor 100px deeper).
        if sess.moved_enough && snap_preview == DockEdge::None && !is_vert {
            let composer_bottom_raw = if sess.started_edge == DockEdge::Top {
                raw_y + comp_h
            } else {
                raw_y + h
            };
            if composer_bottom_raw >= mb + 24 {
                snap_preview = DockEdge::Bottom;
            }
        }
        sess.snap_preview = snap_preview;

        let _ = SetWindowPos(
            hwnd,
            None,
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        // Save the panel's true visual center_x & bottom_y so undocking from Left/Right/Top -> Free
        // keeps the panel pixel-exact under the user's cursor!
        let visual_center_x = x + panel_off_x + panel_w / 2;
        let visual_bottom_y = if sess.started_edge == DockEdge::Top && !is_vert {
            (y + comp_h).clamp(mt + comp_h, mb)
        } else {
            y + h
        };
        if let Ok(mut anchor) = CUSTOM_BAR_ANCHOR.lock() {
            *anchor = Some(CustomBarAnchor {
                center_x: visual_center_x,
                bottom_y: visual_bottom_y,
            });
        }
        if let Ok(mut guard) = BAR_DRAG_SESSION.lock() {
            *guard = Some(sess);
        }
        let next_state = (sess.moved_enough, sess.snap_preview, sess.undocked_in_drag);
        if next_state != prev_state {
            log::info!(
                "[DRAG] step_bar_drag started_edge={:?} moved_enough={} snap_preview={:?} undocked_in_drag={} pt=({},{})",
                sess.started_edge,
                sess.moved_enough,
                sess.snap_preview,
                sess.undocked_in_drag,
                cur.x,
                cur.y
            );
        }
        DragStepResult {
            moved: true,
            snap_preview,
            undocked: sess.undocked_in_drag && !snap_preview.is_docked(),
        }
    }
}

pub fn end_bar_drag() -> DragEndResult {
    let sess = BAR_DRAG_SESSION
        .lock()
        .ok()
        .and_then(|mut g| g.take());
    let Some(s) = sess else {
        log::info!(
            "[DRAG] end_bar_drag started_edge=None moved_enough=false snap_preview=None undocked_in_drag=false (no active session)"
        );
        return DragEndResult {
            snapped_edge: DockEdge::None,
            undocked: false,
        };
    };
    log::info!(
        "[DRAG] end_bar_drag started_edge={:?} moved_enough={} snap_preview={:?} undocked_in_drag={}",
        s.started_edge,
        s.moved_enough,
        s.snap_preview,
        s.undocked_in_drag
    );
    DragEndResult {
        snapped_edge: s.snap_preview,
        undocked: s.undocked_in_drag && !s.snap_preview.is_docked(),
    }
}

pub fn reset_bar_anchor(
    bar_win: &WebviewWindow,
    width_dip: i32,
    height_dip: i32,
    shapes: &[ShapeRectDip],
) {
    if let Ok(mut anchor) = CUSTOM_BAR_ANCHOR.lock() {
        *anchor = None;
    }
    set_active_dock_state(DockEdge::None, false, None);
    let _ = end_bar_drag();
    apply_bar_layout(bar_win, width_dip, height_dip, shapes);
}

pub fn scale_shape_to_phys(shape: &ShapeRectDip, scale: f64) -> (i32, i32, i32, i32, i32) {
    let left = ((shape.x as f64) * scale).floor() as i32;
    let top = ((shape.y as f64) * scale).floor() as i32;
    let right = (((shape.x + shape.w) as f64) * scale).ceil() as i32;
    let bottom = (((shape.y + shape.h) as f64) * scale).ceil() as i32;
    let diameter = (((shape.r * 2) as f64) * scale).round() as i32;
    (left, top, right, bottom, diameter)
}

pub fn query_cursor_monitor_geometry(own_bar_hwnd: Option<HWND>) -> MonitorGeometry {
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    query_monitor_geometry_at(pt, own_bar_hwnd)
}

/// Same geometry as `query_cursor_monitor_geometry`, for an explicit point.
pub fn query_monitor_geometry_at(pt: POINT, own_bar_hwnd: Option<HWND>) -> MonitorGeometry {
    unsafe {
        let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);

        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(hmon, &mut mi).as_bool() {
            return MonitorGeometry {
                monitor_left: 0,
                monitor_top: 0,
                monitor_right: 1920,
                monitor_bottom: 1080,
                anchor_left: 0,
                anchor_top: 0,
                anchor_right: 1920,
                anchor_bottom: 1032,
            };
        }

        // Check if foreground window is a fullscreen app on this monitor
        let mut use_full_monitor = false;
        let fg = GetForegroundWindow();
        if !fg.0.is_null() && Some(fg) != own_bar_hwnd {
            let fg_mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
            if fg_mon == hmon {
                let mut fg_rc = RECT::default();
                if GetWindowRect(fg, &mut fg_rc).is_ok() {
                    let covers_mon = fg_rc.left <= mi.rcMonitor.left
                        && fg_rc.top <= mi.rcMonitor.top
                        && fg_rc.right >= mi.rcMonitor.right
                        && fg_rc.bottom >= mi.rcMonitor.bottom;
                    // Exclude desktop WorkerW/Progman from fullscreen check
                    let class_name = get_hwnd_class_name(fg);
                    if covers_mon && class_name != "Progman" && class_name != "WorkerW" {
                        use_full_monitor = true;
                    }
                }
            }
        }

        let anchor = if use_full_monitor {
            mi.rcMonitor
        } else {
            mi.rcWork
        };

        MonitorGeometry {
            monitor_left: mi.rcMonitor.left,
            monitor_top: mi.rcMonitor.top,
            monitor_right: mi.rcMonitor.right,
            monitor_bottom: mi.rcMonitor.bottom,
            anchor_left: anchor.left,
            anchor_top: anchor.top,
            anchor_right: anchor.right,
            anchor_bottom: anchor.bottom,
        }
    }
}

pub fn get_hwnd_class_name(hwnd: HWND) -> String {
    unsafe {
        let mut buf = [0u16; 128];
        let len = windows::Win32::UI::WindowsAndMessaging::GetClassNameW(hwnd, &mut buf);
        if len <= 0 {
            String::new()
        } else {
            String::from_utf16_lossy(&buf[..len as usize])
        }
    }
}

const BAR_SUBCLASS_ID: usize = 0xD5B0_0001;
static OVERLAY_HWND_RAW: AtomicU64 = AtomicU64::new(0);
static OVERLAY_ACTIVE: AtomicBool = AtomicBool::new(false);
static OVERLAY_LAYERED_READY: AtomicBool = AtomicBool::new(false);
const OVERLAY_SUBCLASS_ID: usize = 0xA790_0002;
static NATIVE_MODAL_SUPPRESS_TOPMOST: AtomicBool = AtomicBool::new(false);

pub fn is_native_modal_suppress_topmost() -> bool {
    NATIVE_MODAL_SUPPRESS_TOPMOST.load(Ordering::Acquire)
}

pub fn set_native_modal_suppress_topmost(active: bool) {
    NATIVE_MODAL_SUPPRESS_TOPMOST.store(active, Ordering::Release);
}

/// Drops Bar (and visible Overlay) out of `HWND_TOPMOST` and turns on `WS_EX_TRANSPARENT`
/// click-through so Windows `#32770` Explorer dialogs ("选择或新建工作区文件夹" / attachments)
/// always paint cleanly above ATP instead of having their bottom Confirm/Cancel buttons buried.
pub fn lower_bar_for_native_modal(bar_win: &WebviewWindow) {
    set_stage_ignore_cursor(bar_win, true);
    if let Some(hwnd) = hwnd_of(bar_win) {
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
        }
    }
    unsafe {
        if let Some(ov_hwnd) = visible_overlay_hwnd() {
            let _ = SetWindowPos(
                ov_hwnd,
                Some(HWND_NOTOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
}

unsafe fn visible_overlay_hwnd() -> Option<HWND> {
    if !OVERLAY_ACTIVE.load(Ordering::Acquire) {
        return None;
    }
    let raw = OVERLAY_HWND_RAW.load(Ordering::Acquire);
    if raw == 0 {
        return None;
    }
    let hwnd = HWND(raw as usize as *mut std::ffi::c_void);
    if IsWindowVisible(hwnd).as_bool() {
        Some(hwnd)
    } else {
        None
    }
}

/// Returns `HWND_NOTOPMOST` while a native Win32 modal picker is active, `overlay_hwnd` while
/// Selection Overlay is visible so Bar stays underneath highlights, otherwise `HWND_TOPMOST`.
unsafe fn bar_z_insert_after() -> HWND {
    if is_native_modal_suppress_topmost() {
        return HWND_NOTOPMOST;
    }
    visible_overlay_hwnd().unwrap_or(HWND_TOPMOST)
}

pub fn raise_overlay_topmost_if_visible() {
    unsafe {
        if let Some(ov_hwnd) = visible_overlay_hwnd() {
            let _ = SetWindowPos(
                ov_hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            );
            let _ = SetWindowPos(
                ov_hwnd,
                Some(HWND_TOP),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            );
        }
    }
}

const BAR_STYLE_STRIP_MASK: u32 = WS_CAPTION.0
    | WS_THICKFRAME.0
    | WS_SYSMENU.0
    | WS_MINIMIZEBOX.0
    | WS_MAXIMIZEBOX.0
    | WS_BORDER.0
    | WS_DLGFRAME.0;

const BAR_EXSTYLE_STRIP_MASK: u32 = WS_EX_APPWINDOW.0
    | WS_EX_WINDOWEDGE.0
    | WS_EX_DLGMODALFRAME.0
    | WS_EX_CLIENTEDGE.0
    | WS_EX_STATICEDGE.0;

fn clean_bar_style(style: u32) -> u32 {
    (style & !BAR_STYLE_STRIP_MASK) | WS_POPUP.0 | WS_CLIPCHILDREN.0 | WS_CLIPSIBLINGS.0
}

pub fn clean_full_stage_style_preserving_visible(
    style_old: u32,
    style_new: u32,
    full_stage_active: bool,
) -> u32 {
    let mut cleaned = clean_bar_style(style_new);
    if full_stage_active && (style_old & WS_VISIBLE.0) != 0 {
        cleaned |= WS_VISIBLE.0;
    }
    cleaned
}

fn clean_bar_ex_style(ex_style: u32, no_activate: bool) -> u32 {
    let base = (ex_style & !BAR_EXSTYLE_STRIP_MASK) | WS_EX_TOOLWINDOW.0;
    if no_activate {
        base | WS_EX_NOACTIVATE.0
    } else {
        base & !WS_EX_NOACTIVATE.0
    }
}

/// Subclass installed on the Bar HWND to guarantee zero Win32 non-client chrome forever:
/// - `WM_NCCALCSIZE` -> 0 (client rect ALWAYS equals full window rect, so WebView2 never shrinks)
/// - `WM_NCPAINT` -> 0 (GDI/uxtheme can NEVER draw a classic/Aero Basic titlebar or border)
/// - `WM_NCACTIVATE` -> 1 (allows activation/deactivation without ever calling DefWindowProc NC paint)
/// - `WM_STYLECHANGING` -> strips WS_CAPTION/WS_SYSMENU/WS_THICKFRAME if tao ever attempts to re-add them
unsafe extern "system" fn bar_borderless_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    uid_subclass: usize,
    _dw_ref_data: usize,
) -> LRESULT {
    match msg {
        WM_NCCALCSIZE => LRESULT(0),
        WM_NCPAINT => LRESULT(0),
        WM_ERASEBKGND => LRESULT(1),
        WM_NCACTIVATE => LRESULT(1),
        // Prevent pressing Alt / Ctrl+Alt while Bar is focused from entering Win32's modal menu loop
        WM_SYSCOMMAND if (wparam.0 & 0xFFF0) == (SC_KEYMENU as usize) => LRESULT(0),
        WM_WINDOWPOSCHANGING => {
            if lparam.0 != 0 {
                let wp = &mut *(lparam.0 as *mut WINDOWPOS);
                if is_native_modal_suppress_topmost() {
                    if (wp.flags.0 & SWP_NOZORDER.0) == 0 && wp.hwndInsertAfter != HWND_NOTOPMOST {
                        wp.hwndInsertAfter = HWND_NOTOPMOST;
                    }
                } else if let Some(ov_hwnd) = visible_overlay_hwnd() {
                    if (wp.flags.0 & SWP_NOZORDER.0) == 0 && wp.hwndInsertAfter != ov_hwnd {
                        wp.hwndInsertAfter = ov_hwnd;
                    }
                }
            }
            DefSubclassProc(hwnd, msg, wparam, lparam)
        }
        WM_STYLECHANGING => {
            if lparam.0 != 0 {
                let kind = wparam.0 as i32;
                let st = &mut *(lparam.0 as *mut STYLESTRUCT);
                if kind == GWL_STYLE.0 {
                    st.styleNew = clean_full_stage_style_preserving_visible(
                        st.styleOld,
                        st.styleNew,
                        is_full_stage_bar_active(),
                    );
                } else if kind == GWL_EXSTYLE.0 {
                    let keep_noact = (st.styleNew & WS_EX_NOACTIVATE.0) != 0;
                    st.styleNew = clean_bar_ex_style(st.styleNew, keep_noact);
                }
            }
            DefSubclassProc(hwnd, msg, wparam, lparam)
        }
        // The desktop mode changed under us: a monitor was added/removed/rearranged, or the
        // resolution or scale changed (docking, a remote-desktop session). Re-assert the stage from
        // the live layout instead of keeping the geometry captured at startup.
        WM_DISPLAYCHANGE | WM_DPICHANGED => {
            let raw = hwnd.0 as isize;
            std::thread::spawn(move || {
                // The message handler must return quickly; the re-sync talks to the window manager.
                std::thread::sleep(std::time::Duration::from_millis(120));
                sync_stage_geometry_hwnd(HWND(raw as *mut std::ffi::c_void));
            });
            DefSubclassProc(hwnd, msg, wparam, lparam)
        }
        WM_SETTINGCHANGE => {
            let action = wparam.0 as u32;
            if action == SPI_SETWORKAREA.0 || wparam.0 == 0 {
                let raw = hwnd.0 as isize;
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(120));
                    sync_stage_geometry_hwnd(HWND(raw as *mut std::ffi::c_void));
                });
            }
            DefSubclassProc(hwnd, msg, wparam, lparam)
        }
        WM_NCDESTROY => {
            let _ = RemoveWindowSubclass(hwnd, Some(bar_borderless_subclass_proc), uid_subclass);
            DefSubclassProc(hwnd, msg, wparam, lparam)
        }
        _ => DefSubclassProc(hwnd, msg, wparam, lparam),
    }
}

/// Strips Win32 caption/border/sysmenu styles (without disabling DWM so `transparent(true)`
/// and DirectComposition WebView2 rendering remain 100% intact).
unsafe fn enforce_borderless_popup_style(hwnd: HWND, no_activate: bool) -> bool {
    let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
    let next_style = clean_bar_style(style);
    let style_changed = next_style != style;
    if style_changed {
        let _ = SetWindowLongPtrW(hwnd, GWL_STYLE, next_style as usize as isize);
    }

    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
    let next_ex = clean_bar_ex_style(ex, no_activate);
    let ex_changed = next_ex != ex;
    if ex_changed {
        let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next_ex as usize as isize);
    }
    style_changed || ex_changed
}

pub fn init_bar_window(bar_win: &WebviewWindow, exclude_from_capture: bool, width_dip: i32) {
    let Some(hwnd) = hwnd_of(bar_win) else {
        return;
    };
    let scale = dpi_scale_for_hwnd(hwnd);
    let mon = query_cursor_monitor_geometry(Some(hwnd));
    let (stage_w, stage_h) = compute_constant_stage_phys(
        (mon.anchor_left, mon.anchor_top, mon.anchor_right, mon.anchor_bottom),
        scale,
    );
    // Sync Tauri / WebView2 ICoreWebView2Controller bounds ONCE to the constant 960dip stage size
    let _ = bar_win.set_size(tauri::PhysicalSize::new(stage_w as u32, stage_h as u32));
    unsafe {
        let _ = SetWindowSubclass(hwnd, Some(bar_borderless_subclass_proc), BAR_SUBCLASS_ID, 0);
        let _ = enforce_borderless_popup_style(hwnd, true);
        // Ensure ZERO legacy GDI SetWindowRgn is ever installed on the DirectComposition WebView2 window!
        let _ = SetWindowRgn(hwnd, None, false);
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
        apply_capture_affinity(hwnd, exclude_from_capture);
    }

    let default_shape = ShapeRectDip {
        x: ((BAR_STAGE_MAX_WIDTH_DIP - width_dip).max(0)) / 2,
        y: BAR_STAGE_HEIGHT_DIP - 90,
        w: width_dip,
        h: 90,
        r: 24,
    };
    apply_bar_layout(bar_win, width_dip, BAR_STAGE_HEIGHT_DIP, &[default_shape]);
    log_window_diagnostics(bar_win, "init");
}

/// Initializes `"bar"` as a full-monitor transparent DirectComposition stage with ZERO GDI `SetWindowRgn`
/// and 100% click-through outside frontend-reported hit rects (zero flash, zero WM_SIZE thrashing).
pub fn init_full_stage_bar_window(bar_win: &WebviewWindow, exclude_from_capture: bool) {
    FULL_STAGE_BAR_ACTIVE.store(true, Ordering::Release);
    let _ = STAGE_APP_HANDLE.set(bar_win.app_handle().clone());

    let Some(hwnd) = hwnd_of(bar_win) else {
        return;
    };
    // Sizing goes through the same live path that every summon uses, so startup cannot leave the
    // stage at the builder's default size while the real desktop is a different one.
    sync_stage_geometry_hwnd(hwnd);
    let mut stage_rc = RECT::default();
    let _ = unsafe { GetWindowRect(hwnd, &mut stage_rc) };
    let phys_w = (stage_rc.right - stage_rc.left).max(640);
    let phys_h = (stage_rc.bottom - stage_rc.top).max(480);
    unsafe {
        let _ = SetWindowSubclass(hwnd, Some(bar_borderless_subclass_proc), BAR_SUBCLASS_ID, 0);
        let _ = enforce_borderless_popup_style(hwnd, true);
        let _ = SetWindowRgn(hwnd, None, false);
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            stage_rc.left,
            stage_rc.top,
            phys_w as i32,
            phys_h as i32,
            SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
        apply_capture_affinity(hwnd, exclude_from_capture);
    }
    // Sync Tauri/tao `WindowFlags::VISIBLE` + WebView2 controller visibility ONCE so tao never
    // strips `WS_VISIBLE` behind our back, then immediately lock click-through (`WS_EX_TRANSPARENT`).
    let _ = bar_win.show();
    unsafe {
        let _ = enforce_borderless_popup_style(hwnd, true);
        let _ = SetWindowRgn(hwnd, None, false);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
    set_stage_ignore_cursor(bar_win, true);
    log_window_diagnostics(bar_win, "init_full_stage_bar");

    // A boot can report an interim display mode before the driver settles (that is how the stage
    // once came up 1600x900 on a 2560x1440 panel). Re-assert after the desktop has settled, then
    // leave the live path (`WM_DISPLAYCHANGE`, summon) in charge.
    for delay_ms in [1500u64, 5000u64] {
        let hwnd_raw = hwnd.0 as isize;
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(delay_ms));
            sync_stage_geometry_hwnd(HWND(hwnd_raw as *mut std::ffi::c_void));
        });
    }
}

/// Re-reads the live display layout and re-asserts the stage over the cursor's monitor.
///
/// Called before every summon and on `WM_DISPLAYCHANGE` / `WM_DPICHANGED`, because both the monitor
/// geometry captured at startup and the cached `ACTIVE_DOCK` work bounds go stale whenever the
/// desktop mode changes under us — a reboot that briefly reports an interim mode, or a remote
/// desktop session that resizes the screen while the app keeps running.
pub fn sync_stage_geometry_hwnd(hwnd: HWND) -> bool {
    let full_stage = is_full_stage_bar_active();
    let dock = ACTIVE_DOCK.lock().ok().map(|d| *d);

    // Legacy 960dip GDI-RGN dock mode (`!full_stage`) anchors to the display it was parked against;
    // Full-Stage DirectComposition mode (`full_stage`) always spans the active cursor monitor with
    // ZERO GDI `SetWindowRgn` because docking, edge handles, and animations live inside `bar-ui.html`.
    let anchor_pt = unsafe {
        let docked_work = if !full_stage {
            dock.filter(|d| d.edge.is_docked())
                .map(|d| d.work_bounds)
                .filter(|(l, t, r, b)| r > l && b > t)
        } else {
            None
        };
        match docked_work {
            Some((l, t, r, b)) => POINT {
                x: (l + r) / 2,
                y: (t + b) / 2,
            },
            None => {
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                pt
            }
        }
    };

    let mon = query_monitor_geometry_at(anchor_pt, Some(hwnd));
    let monitor_rect = (
        mon.monitor_left,
        mon.monitor_top,
        mon.monitor_right,
        mon.monitor_bottom,
    );
    let (taskbar, fullscreen_occluded) = query_effective_taskbar_state(monitor_rect);
    let work = work_bounds_from_taskbar(monitor_rect, taskbar);
    let scale = dpi_scale_for_hwnd(hwnd).max(0.5);

    // Legacy non-Full-Stage docked path ONLY: never shrink or install GDI `SetWindowRgn` on the
    // DirectComposition Full-Stage window (`bar-ui.html`), which caused collapsed handles above the
    // taskbar to be clipped invisible and broke full-screen React layout coordinates.
    if !full_stage {
        if let Some(d) = dock.filter(|d| d.edge.is_docked()) {
            if let Ok(mut guard) = ACTIVE_DOCK.lock() {
                guard.work_bounds = work;
            }
            let (x, y, w, h) = compute_docked_bar_rect(
                d.edge,
                d.collapsed,
                d.unread,
                d.vertical_mode,
                work,
                d.bar_width_dip,
                d.composer_height_dip,
                scale,
            );
            let mut before = RECT::default();
            let had_rect = unsafe { GetWindowRect(hwnd, &mut before).is_ok() };
            let changed = !had_rect
                || before.left != x
                || before.top != y
                || (before.right - before.left) != w
                || (before.bottom - before.top) != h;
            if changed {
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        x,
                        y,
                        w,
                        h,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                invalidate_stage_hit_rects();
            }
            if d.collapsed {
                let clip = Some((work.0 - x, work.1 - y, work.2 - x, work.3 - y));
                unsafe {
                    apply_collapsed_dock_rgn(hwnd, d.edge, d.unread, w, h, scale, clip);
                }
            }
            if changed {
                log::info!(
                    "[STAGE] docked {:?} re-laid out on monitor {:?} taskbar={:?} thickness={} work={:?} rect=({},{} {}x{})",
                    d.edge,
                    monitor_rect,
                    taskbar.edge,
                    taskbar.thickness,
                    work,
                    x,
                    y,
                    w,
                    h
                );
            }
            return changed;
        }
    }

    let phys_w = (monitor_rect.2 - monitor_rect.0).max(640);
    let phys_h = (monitor_rect.3 - monitor_rect.1).max(480);

    let mut before = RECT::default();
    let had_rect = unsafe { GetWindowRect(hwnd, &mut before).is_ok() };
    let changed = !had_rect
        || before.left != monitor_rect.0
        || before.top != monitor_rect.1
        || (before.right - before.left) != phys_w
        || (before.bottom - before.top) != phys_h;

    let prev_work = dock.map(|d| d.work_bounds).unwrap_or((0, 0, 0, 0));
    let work_changed = prev_work != work;

    if full_stage {
        // Guarantee zero residual GDI region can ever clip DirectComposition WebView2 content.
        unsafe {
            let _ = SetWindowRgn(hwnd, None, false);
        }
    }

    if changed {
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                None,
                monitor_rect.0,
                monitor_rect.1,
                phys_w,
                phys_h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            if full_stage {
                // Force full DirectComposition/WebView2 child-surface invalidation across
                // cross-DPI monitor moves (same physical size, different DPI) to eliminate
                // Chromium partial-swap ghost strips.
                let _ = RedrawWindow(
                    Some(hwnd),
                    None,
                    None,
                    RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_FRAME,
                );
            }
        }
        invalidate_stage_hit_rects();
    }

    if let Ok(mut guard) = ACTIVE_DOCK.lock() {
        guard.work_bounds = work;
    }

    let fs_changed = LAST_PUBLISHED_STAGE_METRICS
        .lock()
        .ok()
        .and_then(|g| *g)
        .map(|s| s.fullscreen_occluded != fullscreen_occluded)
        .unwrap_or(fullscreen_occluded);

    if changed || (full_stage && (work_changed || fs_changed)) {
        notify_full_stage_resynced();
    }

    if changed {
        log::info!(
            "[STAGE] re-synced to cursor monitor {:?} taskbar={:?} thickness={} work={:?} rect=({},{} {}x{})",
            monitor_rect,
            taskbar.edge,
            taskbar.thickness,
            work,
            monitor_rect.0,
            monitor_rect.1,
            phys_w,
            phys_h
        );
    }
    changed
}

/// Re-syncs the stage to the monitor under the cursor, so a summon lands on the display the user is
/// actually working on and against the taskbar that is really there.
pub fn refresh_display_geometry(bar_win: &WebviewWindow) -> bool {
    let Some(hwnd) = hwnd_of(bar_win) else {
        return false;
    };
    sync_stage_geometry_hwnd(hwnd)
}

pub fn query_stage_monitor_metrics(bar_win: &WebviewWindow) -> MonitorMetricsDip {
    let hwnd = hwnd_of(bar_win);
    let scale = hwnd.map(dpi_scale_for_hwnd).unwrap_or(1.0).max(0.5);
    // Measure the monitor the stage window actually occupies when valid, falling back to cursor monitor.
    let mon = if let Some(h) = hwnd {
        let mut rc = RECT::default();
        if unsafe { GetWindowRect(h, &mut rc).is_ok() } && (rc.right > rc.left) && (rc.bottom > rc.top) {
            query_monitor_geometry_at(
                POINT {
                    x: (rc.left + rc.right) / 2,
                    y: (rc.top + rc.bottom) / 2,
                },
                Some(h),
            )
        } else {
            query_cursor_monitor_geometry(Some(h))
        }
    } else {
        query_cursor_monitor_geometry(None)
    };
    let width_dip = (((mon.monitor_right - mon.monitor_left) as f64) / scale).round() as i32;
    let height_dip = (((mon.monitor_bottom - mon.monitor_top) as f64) / scale).round() as i32;
    let (taskbar, fullscreen_occluded) = query_effective_taskbar_state((
        mon.monitor_left,
        mon.monitor_top,
        mon.monitor_right,
        mon.monitor_bottom,
    ));
    let (taskbar_top_dip, taskbar_height_dip, taskbar_left_dip, taskbar_right_dip) =
        compute_taskbar_insets_dip(taskbar, scale);
    MonitorMetricsDip {
        width_dip: width_dip.max(640),
        height_dip: height_dip.max(480),
        taskbar_height_dip,
        taskbar_top_dip,
        taskbar_left_dip,
        taskbar_right_dip,
        fullscreen_occluded,
        scale_factor: scale,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopBackdropPayload {
    pub data_url: String,
    pub stage_width_dip: i32,
    pub stage_height_dip: i32,
}

#[derive(Debug, Default)]
struct BarAffinityState {
    user_hide: bool,
    temp_count: usize,
    print_relax_count: usize,
}

static BAR_AFFINITY_STATE: Mutex<BarAffinityState> = Mutex::new(BarAffinityState {
    user_hide: false,
    temp_count: 0,
    print_relax_count: 0,
});

static OVERLAY_AFFINITY_STATE: Mutex<BarAffinityState> = Mutex::new(BarAffinityState {
    user_hide: false,
    temp_count: 0,
    print_relax_count: 0,
});

#[inline]
fn resolve_effective_bar_capture_exclusion(
    user_hide: bool,
    temp_exclusion_count: usize,
    print_relax_count: usize,
) -> bool {
    print_relax_count == 0 && (user_hide || temp_exclusion_count > 0)
}

pub(crate) fn is_user_hide_from_capture() -> bool {
    BAR_AFFINITY_STATE
        .lock()
        .map(|st| st.user_hide)
        .unwrap_or(false)
}

#[inline]
fn apply_bar_affinity_if_needed(hwnd: HWND, exclude: bool) {
    let affinity = if exclude {
        WDA_EXCLUDEFROMCAPTURE
    } else {
        WDA_NONE
    };
    unsafe {
        let _ = SetWindowDisplayAffinity(hwnd, affinity);
    }
}

pub(crate) struct PrintWindowRelaxGuard {
    hwnd: HWND,
    is_bar: bool,
    did_relax: bool,
}

impl PrintWindowRelaxGuard {
    pub(crate) fn did_relax(&self) -> bool {
        self.did_relax
    }
}

impl Drop for PrintWindowRelaxGuard {
    fn drop(&mut self) {
        let state_mutex = if self.is_bar {
            &BAR_AFFINITY_STATE
        } else {
            &OVERLAY_AFFINITY_STATE
        };
        let Ok(mut st) = state_mutex.lock() else {
            return;
        };
        st.print_relax_count = st.print_relax_count.saturating_sub(1);
        let effective = resolve_effective_bar_capture_exclusion(
            st.user_hide,
            st.temp_count,
            st.print_relax_count,
        );
        apply_bar_affinity_if_needed(self.hwnd, effective);
    }
}

/// Temporarily relaxes display affinity (`WDA_NONE`) for ATP's own window during `PrintWindow` / self-BitBlt.
/// Releases `BAR_AFFINITY_STATE` / `OVERLAY_AFFINITY_STATE` immediately so `DwmFlush` / `PrintWindow` never run under a lock.
pub(crate) fn acquire_print_window_affinity_relax(
    target_hwnd: HWND,
) -> Option<PrintWindowRelaxGuard> {
    let mut target_pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(target_hwnd, Some(&mut target_pid));
    }
    if target_pid != std::process::id() {
        return None;
    }
    let overlay_raw = OVERLAY_HWND_RAW.load(Ordering::Acquire);
    let is_bar = overlay_raw == 0 || overlay_raw != (target_hwnd.0 as usize as u64);
    let state_mutex = if is_bar {
        &BAR_AFFINITY_STATE
    } else {
        &OVERLAY_AFFINITY_STATE
    };
    let Ok(mut st) = state_mutex.lock() else {
        return None;
    };
    let was_excluded = resolve_effective_bar_capture_exclusion(
        st.user_hide,
        st.temp_count,
        st.print_relax_count,
    );
    st.print_relax_count = st.print_relax_count.saturating_add(1);
    if was_excluded && unsafe { SetWindowDisplayAffinity(target_hwnd, WDA_NONE) }.is_err() {
        st.print_relax_count = st.print_relax_count.saturating_sub(1);
        return None;
    }
    Some(PrintWindowRelaxGuard {
        hwnd: target_hwnd,
        is_bar,
        did_relax: was_excluded,
    })
}

pub(crate) struct TemporaryExcludeFromCaptureGuard {
    hwnd: HWND,
}

impl Drop for TemporaryExcludeFromCaptureGuard {
    fn drop(&mut self) {
        let Ok(mut st) = BAR_AFFINITY_STATE.lock() else {
            return;
        };
        st.temp_count = st.temp_count.saturating_sub(1);
        let effective = resolve_effective_bar_capture_exclusion(
            st.user_hide,
            st.temp_count,
            st.print_relax_count,
        );
        apply_bar_affinity_if_needed(self.hwnd, effective);
    }
}

pub(crate) fn acquire_temporary_capture_exclusion(
    hwnd: HWND,
    flush_frames: u8,
) -> Option<TemporaryExcludeFromCaptureGuard> {
    let need_flush = {
        let Ok(mut st) = BAR_AFFINITY_STATE.lock() else {
            return None;
        };
        let was_eff = resolve_effective_bar_capture_exclusion(
            st.user_hide,
            st.temp_count,
            st.print_relax_count,
        );
        st.temp_count = st.temp_count.saturating_add(1);
        let new_eff = resolve_effective_bar_capture_exclusion(
            st.user_hide,
            st.temp_count,
            st.print_relax_count,
        );
        let need_set = !was_eff && new_eff;
        if need_set
            && unsafe { SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) }.is_err()
        {
            st.temp_count = st.temp_count.saturating_sub(1);
            return None;
        }
        need_set
    };
    if need_flush && flush_frames > 0 {
        let mut flushed = true;
        for _ in 0..flush_frames {
            if unsafe { DwmFlush() }.is_err() {
                flushed = false;
                break;
            }
        }
        if !flushed {
            std::thread::sleep(std::time::Duration::from_millis(16));
        }
    }
    Some(TemporaryExcludeFromCaptureGuard { hwnd })
}

pub(crate) struct TemporaryOverlayExcludeGuard {
    hwnd: HWND,
}

impl Drop for TemporaryOverlayExcludeGuard {
    fn drop(&mut self) {
        let Ok(mut st) = OVERLAY_AFFINITY_STATE.lock() else {
            return;
        };
        st.temp_count = st.temp_count.saturating_sub(1);
        let effective = resolve_effective_bar_capture_exclusion(
            st.user_hide,
            st.temp_count,
            st.print_relax_count,
        );
        apply_bar_affinity_if_needed(self.hwnd, effective);
    }
}

/// Temporarily applies `WDA_EXCLUDEFROMCAPTURE` on the active Selection Overlay ONLY for the
/// duration of an internal `BitBlt` screen capture so `-clean.png` and visual hit-maps stay
/// 100% free of hover boxes / red strokes while keeping `WDA_NONE` at all other times so
/// GameViewer / Parsec / OBS / remote-desktop users can see the live overlay clearly.
pub(crate) fn acquire_temporary_overlay_capture_exclusion(
    flush_frames: u8,
) -> Option<TemporaryOverlayExcludeGuard> {
    if !OVERLAY_ACTIVE.load(Ordering::Acquire) {
        return None;
    }
    let raw = OVERLAY_HWND_RAW.load(Ordering::Acquire);
    if raw == 0 {
        return None;
    }
    let hwnd = HWND(raw as usize as *mut std::ffi::c_void);
    let need_flush = {
        let Ok(mut st) = OVERLAY_AFFINITY_STATE.lock() else {
            return None;
        };
        let was_eff = resolve_effective_bar_capture_exclusion(
            st.user_hide,
            st.temp_count,
            st.print_relax_count,
        );
        st.temp_count = st.temp_count.saturating_add(1);
        let new_eff = resolve_effective_bar_capture_exclusion(
            st.user_hide,
            st.temp_count,
            st.print_relax_count,
        );
        let need_set = !was_eff && new_eff;
        if need_set
            && unsafe { SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) }.is_err()
        {
            st.temp_count = st.temp_count.saturating_sub(1);
            return None;
        }
        need_set
    };
    if need_flush && flush_frames > 0 {
        let mut flushed = true;
        for _ in 0..flush_frames {
            if unsafe { DwmFlush() }.is_err() {
                flushed = false;
                break;
            }
        }
        if !flushed {
            std::thread::sleep(std::time::Duration::from_millis(16));
        }
    }
    Some(TemporaryOverlayExcludeGuard { hwnd })
}

/// Captures the live desktop behind the full-stage Bar window (temporarily applying
/// `WDA_EXCLUDEFROMCAPTURE` when `hide_from_screen_capture` is `false` so the Bar never captures
/// itself into `--atp-backdrop-url`, while preserving screen-share visibility right afterwards),
/// downscales to <=1280px wide, and encodes as compact JPEG data URL for true screen-aligned
/// Liquid Glass refraction & blur inside the transparent WebView2 stage.
pub fn capture_stage_desktop_backdrop(
    bar_win: &WebviewWindow,
) -> Result<DesktopBackdropPayload, String> {
    let hwnd = hwnd_of(bar_win);
    let scale = hwnd.map(dpi_scale_for_hwnd).unwrap_or(1.0).max(0.5);
    let (left, top, phys_w, phys_h) = if let Some(h) = hwnd {
        let mut rc = RECT::default();
        if unsafe { GetWindowRect(h, &mut rc).is_ok() }
            && rc.right > rc.left
            && rc.bottom > rc.top
        {
            (rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top)
        } else {
            let mon = query_cursor_monitor_geometry(Some(h));
            (
                mon.monitor_left,
                mon.monitor_top,
                (mon.monitor_right - mon.monitor_left).max(640),
                (mon.monitor_bottom - mon.monitor_top).max(480),
            )
        }
    } else {
        let mon = query_cursor_monitor_geometry(None);
        (
            mon.monitor_left,
            mon.monitor_top,
            (mon.monitor_right - mon.monitor_left).max(640),
            (mon.monitor_bottom - mon.monitor_top).max(480),
        )
    };

    let stage_width_dip = ((phys_w as f64) / scale).round().max(640.0) as i32;
    let stage_height_dip = ((phys_h as f64) / scale).round().max(480.0) as i32;

    // When `hide_from_screen_capture` is `false` (default so OBS/GameViewer/remote desktop can see ATP),
    // the full-stage Bar HWND has `WDA_NONE`. Temporarily apply `WDA_EXCLUDEFROMCAPTURE` ONLY for the
    // BitBlt desktop capture window and flush two DWM composition frames so desktop pixels underneath
    // are clean without any visible flicker on the user's physical display.
    let capture_exclusion_guard = hwnd.and_then(|h| acquire_temporary_capture_exclusion(h, 2));

    let raw = crate::captures::capture_screen_rect_rgba(left, top, phys_w, phys_h)
        .map_err(|e| format!("桌面背景截图失败: {e}"))?;
    drop(capture_exclusion_guard);

    let dyn_img = image::DynamicImage::ImageRgba8(raw.image);
    let max_w = 1280u32;
    let resized = if dyn_img.width() > max_w {
        let target_h = ((dyn_img.height() as f64) * (max_w as f64) / (dyn_img.width() as f64))
            .round()
            .max(1.0) as u32;
        dyn_img.resize(max_w, target_h, image::imageops::FilterType::Triangle)
    } else {
        dyn_img
    };

    let rgb = resized.to_rgb8();
    let mut jpeg_buf: Vec<u8> = Vec::with_capacity(48 * 1024);
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg_buf, 74);
    enc.encode_image(&rgb)
        .map_err(|e| format!("桌面背景 JPEG 编码失败: {e}"))?;

    use base64::Engine as _;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&jpeg_buf);
    Ok(DesktopBackdropPayload {
        data_url: format!("data:image/jpeg;base64,{b64}"),
        stage_width_dip,
        stage_height_dip,
    })
}

static STAGE_BACKDROP_ACTIVE: AtomicBool = AtomicBool::new(false);
static STAGE_BACKDROP_REFRESH_STARTED: AtomicBool = AtomicBool::new(false);
static STAGE_BACKDROP_EPOCH: AtomicU64 = AtomicU64::new(0);

pub fn set_stage_backdrop_active(active: bool) {
    STAGE_BACKDROP_ACTIVE.store(active, Ordering::Release);
    if active {
        STAGE_BACKDROP_EPOCH.fetch_add(1, Ordering::Relaxed);
    }
}

pub(crate) fn is_stage_backdrop_active() -> bool {
    STAGE_BACKDROP_ACTIVE.load(Ordering::Acquire)
}

pub(crate) fn stage_backdrop_epoch() -> u64 {
    STAGE_BACKDROP_EPOCH.load(Ordering::Acquire)
}

pub(crate) fn is_pick_overlay_visible() -> bool {
    let overlay_raw = OVERLAY_HWND_RAW.load(Ordering::Acquire);
    overlay_raw != 0
        && unsafe { IsWindowVisible(HWND(overlay_raw as usize as *mut _)).as_bool() }
}

pub(crate) fn stage_hit_rects_union_dip() -> Option<HitRectDip> {
    STAGE_HIT_RECTS
        .lock()
        .ok()
        .and_then(|rects| compute_hit_rects_union_dip(&rects))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopBackgroundSignature {
    pub fg_hwnd: isize,
    pub fg_rect: (i32, i32, i32, i32),
    pub fg_title_hash: u64,
    pub behind_hwnd: isize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackdropRefreshAction {
    None,
    CaptureLive,
    CaptureSettle,
}

#[derive(Debug, Clone)]
pub struct StageBackdropRefreshTracker {
    last_sig: Option<DesktopBackgroundSignature>,
    live_until_ms: u64,
    last_motion_ms: u64,
    last_frame_ms: u64,
    pending_live_at_ms: Option<u64>,
    pending_settle_at_ms: Option<u64>,
    needs_settle_after_live: bool,
    prev_external_lbtn_down: bool,
}

impl StageBackdropRefreshTracker {
    const LIVE_FRAME_INTERVAL_MS: u64 = 28;
    const LIVE_HOLD_AFTER_MOTION_MS: u64 = 260;
    const LIVE_MAX_STATIC_HOLD_MS: u64 = 900;
    const DISCRETE_FAST_MS: u64 = 25;
    const DISCRETE_SETTLE_MS: u64 = 260;

    pub fn new() -> Self {
        Self {
            last_sig: None,
            live_until_ms: 0,
            last_motion_ms: 0,
            last_frame_ms: 0,
            pending_live_at_ms: None,
            pending_settle_at_ms: None,
            needs_settle_after_live: false,
            prev_external_lbtn_down: false,
        }
    }

    pub fn reset(&mut self) {
        self.last_sig = None;
        self.live_until_ms = 0;
        self.last_motion_ms = 0;
        self.pending_live_at_ms = None;
        self.pending_settle_at_ms = None;
        self.needs_settle_after_live = false;
        self.prev_external_lbtn_down = false;
    }

    pub fn is_live_motion(&self, now_ms: u64) -> bool {
        now_ms < self.live_until_ms
    }

    pub fn notify_pixels_changed(&mut self, now_ms: u64) {
        self.last_motion_ms = now_ms;
        if self.live_until_ms > 0 {
            self.live_until_ms = self.live_until_ms.max(now_ms + Self::LIVE_HOLD_AFTER_MOTION_MS);
            self.needs_settle_after_live = true;
        }
    }

    pub fn step(
        &mut self,
        now_ms: u64,
        active: bool,
        dragging_bar: bool,
        sig: DesktopBackgroundSignature,
        external_lbtn_down: bool,
    ) -> BackdropRefreshAction {
        if !active {
            self.reset();
            return BackdropRefreshAction::None;
        }
        if dragging_bar {
            self.live_until_ms = 0;
            self.pending_live_at_ms = None;
            self.pending_settle_at_ms = None;
            self.needs_settle_after_live = false;
            self.prev_external_lbtn_down = false;
            self.last_sig = Some(sig);
            return BackdropRefreshAction::None;
        }
        let Some(prev) = self.last_sig.clone() else {
            self.last_sig = Some(sig);
            self.last_frame_ms = now_ms;
            self.prev_external_lbtn_down = external_lbtn_down;
            return BackdropRefreshAction::None;
        };

        let fg_switched = sig.fg_hwnd != 0 && sig.fg_hwnd != prev.fg_hwnd;
        let behind_switched = sig.behind_hwnd != prev.behind_hwnd;
        let rect_changed =
            sig.fg_hwnd != 0 && sig.fg_hwnd == prev.fg_hwnd && sig.fg_rect != prev.fg_rect;
        let title_changed = sig.fg_hwnd != 0
            && sig.fg_hwnd == prev.fg_hwnd
            && sig.fg_title_hash != prev.fg_title_hash;
        let external_drag_started = !self.prev_external_lbtn_down && external_lbtn_down;
        let external_drag_ended = self.prev_external_lbtn_down && !external_lbtn_down;

        if rect_changed || external_drag_started {
            self.last_motion_ms = now_ms;
            self.live_until_ms = now_ms + Self::LIVE_HOLD_AFTER_MOTION_MS;
            self.needs_settle_after_live = true;
            self.pending_settle_at_ms = None;
        } else if external_lbtn_down
            && now_ms.saturating_sub(self.last_motion_ms) <= Self::LIVE_MAX_STATIC_HOLD_MS
        {
            self.live_until_ms = self.live_until_ms.max(now_ms + Self::LIVE_HOLD_AFTER_MOTION_MS);
        } else if external_drag_ended && self.live_until_ms > now_ms {
            self.live_until_ms = now_ms + 120;
        }

        if fg_switched || behind_switched || title_changed {
            self.pending_live_at_ms = Some(match self.pending_live_at_ms {
                Some(t) => t.min(now_ms + Self::DISCRETE_FAST_MS),
                None => now_ms + Self::DISCRETE_FAST_MS,
            });
            self.pending_settle_at_ms = Some(now_ms + Self::DISCRETE_SETTLE_MS);
        }

        let merged_sig = if sig.fg_hwnd == 0 {
            DesktopBackgroundSignature {
                fg_hwnd: prev.fg_hwnd,
                fg_rect: prev.fg_rect,
                fg_title_hash: prev.fg_title_hash,
                behind_hwnd: sig.behind_hwnd,
            }
        } else {
            sig
        };
        self.last_sig = Some(merged_sig);
        self.prev_external_lbtn_down = external_lbtn_down;

        if now_ms < self.live_until_ms {
            if now_ms.saturating_sub(self.last_frame_ms) >= Self::LIVE_FRAME_INTERVAL_MS {
                self.last_frame_ms = now_ms;
                self.pending_live_at_ms = None;
                return BackdropRefreshAction::CaptureLive;
            }
            return BackdropRefreshAction::None;
        }
        if self.needs_settle_after_live {
            self.needs_settle_after_live = false;
            self.pending_live_at_ms = None;
            self.pending_settle_at_ms = None;
            self.last_frame_ms = now_ms;
            return BackdropRefreshAction::CaptureSettle;
        }
        if let Some(due) = self.pending_live_at_ms {
            if now_ms >= due {
                self.pending_live_at_ms = None;
                self.last_frame_ms = now_ms;
                return BackdropRefreshAction::CaptureLive;
            }
        }
        if let Some(due) = self.pending_settle_at_ms {
            if now_ms >= due {
                self.pending_settle_at_ms = None;
                self.last_frame_ms = now_ms;
                return BackdropRefreshAction::CaptureSettle;
            }
        }
        BackdropRefreshAction::None
    }
}

pub fn compute_roi_pixel_bounds(
    union_dip: Option<HitRectDip>,
    stage_w_dip: i32,
    stage_h_dip: i32,
    dst_w: u32,
    dst_h: u32,
) -> (u32, u32, u32, u32) {
    let sw = stage_w_dip.max(1) as f64;
    let sh = stage_h_dip.max(1) as f64;
    let Some(u) = union_dip else {
        return (0, 0, dst_w, dst_h);
    };
    let margin = 24;
    let x0 = (((u.x - margin).max(0) as f64 / sw) * (dst_w as f64)).floor() as i64;
    let y0 = (((u.y - margin).max(0) as f64 / sh) * (dst_h as f64)).floor() as i64;
    let x1 = (((u.x + u.w + margin).min(stage_w_dip) as f64 / sw) * (dst_w as f64)).ceil() as i64;
    let y1 = (((u.y + u.h + margin).min(stage_h_dip) as f64 / sh) * (dst_h as f64)).ceil() as i64;
    let cx0 = x0.clamp(0, dst_w.saturating_sub(1) as i64) as u32;
    let cy0 = y0.clamp(0, dst_h.saturating_sub(1) as i64) as u32;
    let cx1 = x1.clamp((cx0 + 1) as i64, dst_w as i64) as u32;
    let cy1 = y1.clamp((cy0 + 1) as i64, dst_h as i64) as u32;
    (cx0, cy0, cx1, cy1)
}

pub fn push_stage_backdrop_to_webview(
    bar_win: &WebviewWindow,
    shot: &DesktopBackdropPayload,
) {
    let url_css = format!("url(\"{}\")", shot.data_url);
    if let Ok(url_json) = serde_json::to_string(&url_css) {
        let js = format!(
            "(function(){{ var r = document.documentElement; if (!r || r.getAttribute('data-atp-has-backdrop') !== '1') return; r.style.setProperty('--atp-backdrop-url', {url_json}); r.style.setProperty('--atp-stage-w', '{}px'); r.style.setProperty('--atp-stage-h', '{}px'); }})();",
            shot.stage_width_dip, shot.stage_height_dip
        );
        let _ = bar_win.eval(&js);
    }
}

pub fn start_stage_backdrop_refresher(app: AppHandle) {
    if STAGE_BACKDROP_REFRESH_STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    crate::backdrop_stream::start_realtime_backdrop_stream(app);
}

static BAR_LIFECYCLE_SEQ: AtomicU64 = AtomicU64::new(0);

/// Synchronous, zero-race lifecycle bridge into `bar-ui.html`.
/// Avoids async `window.__TAURI__.event.listen` subscription races or re-render teardowns,
/// and buffers early startup events in `window.__ATP_PENDING_LIFECYCLE__` until React mounts.
pub fn push_bar_lifecycle(bar_win: &WebviewWindow, action: &str, payload: serde_json::Value) {
    let seq = BAR_LIFECYCLE_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
    let msg = serde_json::json!({
        "seq": seq,
        "action": action,
        "payload": payload,
    });
    if let Ok(json_str) = serde_json::to_string(&msg) {
        let js = format!(
            "(function(){{ var m = {json_str}; if (typeof window.__ATP_LIFECYCLE__ === 'function') {{ window.__ATP_LIFECYCLE__(m); }} else {{ window.__ATP_PENDING_LIFECYCLE__ = window.__ATP_PENDING_LIFECYCLE__ || []; if (window.__ATP_PENDING_LIFECYCLE__.length < 32) window.__ATP_PENDING_LIFECYCLE__.push(m); }} }})();"
        );
        let _ = bar_win.eval(&js);
    }
}

/// Re-asserts `HWND_TOPMOST` on the full-stage Bar window without stealing foreground focus
/// (prevents topmost apps like `mstsc.exe` / Rail windows from burying a pinned Bar).
pub fn raise_bar_topmost_noactivate(bar_win: &WebviewWindow) {
    if is_native_modal_suppress_topmost() {
        return;
    }
    let Some(hwnd) = hwnd_of(bar_win) else {
        return;
    };
    unsafe {
        let insert_after = bar_z_insert_after();
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let _ = SetWindowPos(
            hwnd,
            Some(insert_after),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

pub fn focus_bar_window_foreground(bar_win: &WebviewWindow) {
    if is_native_modal_suppress_topmost() {
        return;
    }
    let Some(hwnd) = hwnd_of(bar_win) else {
        return;
    };
    // Only disable `WS_EX_TRANSPARENT` if the cursor is actually inside an interactive bar hit rect!
    // Keyboard foreground focus (`SetForegroundWindow` + clearing `WS_EX_NOACTIVATE`) works cleanly
    // while keeping empty desktop space 100% click-through (zero full-screen mouse-steal on summon).
    let cursor_inside = unsafe {
        let mut pt = POINT::default();
        GetCursorPos(&mut pt).is_ok() && is_point_in_stage_hit_rects(hwnd, pt)
    };
    set_stage_ignore_cursor(bar_win, !cursor_inside);
    unsafe {
        let changed = enforce_borderless_popup_style(hwnd, false);
        let mut flags = SWP_NOMOVE | SWP_NOSIZE;
        if changed {
            flags |= SWP_FRAMECHANGED;
        }
        let insert_after = bar_z_insert_after();
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetWindowPos(hwnd, Some(insert_after), 0, 0, 0, 0, flags);
    }
    focus_hwnd_without_sendinput(hwnd);
    let _ = bar_win.set_focus();
}

/// 60Hz lightweight cursor poller toggling DirectComposition-safe `WS_EX_TRANSPARENT`
/// so desktop apps remain 100% clickable outside active bar/menu/edge-hotzone rects while
/// dragging/resizing never drops pointer capture mid-drag.
pub fn start_stage_hit_poller(app: AppHandle) {
    let _ = STAGE_APP_HANDLE.set(app.clone());
    start_stage_backdrop_refresher(app.clone());
    if STAGE_POLLER_STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    std::thread::Builder::new()
        .name("atp-stage-hit-poller".into())
        .spawn(move || {
            let epoch = std::time::Instant::now();
            let mut was_inside = false;
            let mut leave_tracker = StagePollerLeaveTracker::new();
            let _ = STAGE_POLLER.set(std::thread::current());
            let mut last_metrics = epoch;
            let mut last_motion = epoch;
            let mut last_point = None;
            loop {
                if !was_inside && last_motion.elapsed().as_millis() >= 350 &&
                    (leave_tracker.outside_since_ms.is_none() || leave_tracker.leave_notified) {
                    if !STAGE_WAKE_PENDING.load(Ordering::Acquire) {
                        std::thread::park_timeout(std::time::Duration::from_millis(125));
                    }
                } else {
                    std::thread::sleep(std::time::Duration::from_millis(16));
                }
                // Clear before sampling, not before parking. unpark remembers an early wake.
                STAGE_WAKE_PENDING.store(false, Ordering::Release);
                let Some(bar_win) = app.get_webview_window("bar") else {
                    continue;
                };
                let Some(hwnd) = hwnd_of(&bar_win) else {
                    continue;
                };
                if is_native_modal_suppress_topmost() {
                    if !STAGE_IGNORING_CURSOR.load(Ordering::Acquire) {
                        set_stage_ignore_cursor(&bar_win, true);
                    }
                    leave_tracker.reset();
                    was_inside = false;
                    continue;
                }
                let mut pt = POINT::default();
                if unsafe { GetCursorPos(&mut pt).is_err() } {
                    continue;
                };
                if last_point != Some((pt.x, pt.y)) {
                    last_point = Some((pt.x, pt.y));
                    last_motion = std::time::Instant::now();
                }
                let lbtn_down = unsafe { (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16) & 0x8000 != 0 };
                let mut visible = unsafe { IsWindowVisible(hwnd).as_bool() };
                if !visible && is_full_stage_bar_active() {
                    unsafe {
                        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                        visible = IsWindowVisible(hwnd).as_bool();
                    }
                }
                let sample = if visible {
                    sample_stage_hit_rects(hwnd, pt, STAGE_UNION_LEAVE_MARGIN_DIP)
                } else {
                    StageHitSample {
                        count: 0,
                        hit_any: false,
                        hit_union_margin: false,
                        dip_x: 0,
                        dip_y: 0,
                        union: None,
                    }
                };
                let inside = visible && sample.hit_any;
                let currently_ignoring = STAGE_IGNORING_CURSOR.load(Ordering::Acquire);
                // Keep pointer capture alive ONLY while dragging/resizing an interactive bar element (`was_inside && lbtn_down`)!
                let dragging_capture = !currently_ignoring && was_inside && lbtn_down;
                let should_ignore = if dragging_capture { false } else { !inside };
                if should_ignore != currently_ignoring {
                    set_stage_ignore_cursor(&bar_win, should_ignore);
                }
                if !visible || sample.count == 0 {
                    leave_tracker.reset();
                } else {
                    let now_ms = epoch.elapsed().as_millis() as u64;
                    match leave_tracker.step(
                        sample.hit_union_margin,
                        dragging_capture,
                        now_ms,
                        STAGE_CURSOR_LEAVE_CONFIRM_MS,
                    ) {
                        StageLeaveEvent::CursorLeft { outside_ms } => {
                            let union_desc = sample
                                .union
                                .map(|u| format!("({},{} {}x{})", u.x, u.y, u.w, u.h))
                                .unwrap_or_else(|| "none".to_string());
                            log::info!(
                                "[STAGE] push cursor-left pt=({},{}) dip=({},{}) hit_rects={} hit_any={} union_hit={} union={} outside_ms={}",
                                pt.x,
                                pt.y,
                                sample.dip_x,
                                sample.dip_y,
                                sample.count,
                                sample.hit_any,
                                sample.hit_union_margin,
                                union_desc,
                                outside_ms
                            );
                            push_bar_lifecycle(
                                &bar_win,
                                "cursor-left",
                                serde_json::json!({
                                    "outsideMs": outside_ms,
                                    "hitRects": sample.count,
                                    "dipX": sample.dip_x,
                                    "dipY": sample.dip_y,
                                }),
                            );
                        }
                        StageLeaveEvent::CursorEntered => {
                            log::info!(
                                "[STAGE] push cursor-entered pt=({},{}) dip=({},{}) hit_rects={} hit_any={} union_hit={}",
                                pt.x,
                                pt.y,
                                sample.dip_x,
                                sample.dip_y,
                                sample.count,
                                sample.hit_any,
                                sample.hit_union_margin
                            );
                            push_bar_lifecycle(&bar_win, "cursor-entered", serde_json::Value::Null);
                        }
                        StageLeaveEvent::None => {}
                    }
                }
                if !lbtn_down || inside {
                    was_inside = inside;
                }
                if last_metrics.elapsed().as_millis() >= 250 && is_full_stage_bar_active() && !dragging_capture {
                    last_metrics = std::time::Instant::now();
                    let metrics = query_stage_monitor_metrics(&bar_win);
                    let sig = StageMetricsSignature::from(&metrics);
                    let changed = LAST_PUBLISHED_STAGE_METRICS
                        .lock()
                        .ok()
                        .and_then(|g| *g)
                        .map(|prev| prev != sig)
                        .unwrap_or(true);
                    if changed {
                        record_published_stage_metrics(&metrics);
                        if let Ok(payload) = serde_json::to_value(metrics) {
                            log::info!(
                                "[STAGE] taskbar/fullscreen metrics changed: top={} bottom={} left={} right={} fullscreen={}",
                                metrics.taskbar_top_dip,
                                metrics.taskbar_height_dip,
                                metrics.taskbar_left_dip,
                                metrics.taskbar_right_dip,
                                metrics.fullscreen_occluded
                            );
                            push_bar_lifecycle(&bar_win, "stage-resynced", payload);
                        }
                    }
                }
            }
        })
        .ok();
}

pub fn clean_overlay_ex_style_for_phase(ex_style: u32, layered_ready: bool) -> u32 {
    let base = clean_bar_ex_style(ex_style, true);
    if layered_ready {
        base | WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0
    } else {
        base & !WS_EX_LAYERED.0
    }
}

unsafe extern "system" fn overlay_borderless_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    uid_subclass: usize,
    _dw_ref_data: usize,
) -> LRESULT {
    match msg {
        WM_NCCALCSIZE => LRESULT(0),
        WM_NCPAINT => LRESULT(0),
        WM_ERASEBKGND => LRESULT(1),
        WM_NCACTIVATE => LRESULT(1),
        WM_STYLECHANGING => {
            if lparam.0 != 0 {
                let kind = wparam.0 as i32;
                let st = &mut *(lparam.0 as *mut STYLESTRUCT);
                if kind == GWL_STYLE.0 {
                    st.styleNew =
                        clean_full_stage_style_preserving_visible(st.styleOld, st.styleNew, true);
                } else if kind == GWL_EXSTYLE.0 {
                    let layered_ready = OVERLAY_LAYERED_READY.load(Ordering::Acquire);
                    st.styleNew = clean_overlay_ex_style_for_phase(st.styleNew, layered_ready);
                }
            }
            DefSubclassProc(hwnd, msg, wparam, lparam)
        }
        WM_NCDESTROY => {
            let _ = RemoveWindowSubclass(hwnd, Some(overlay_borderless_subclass_proc), uid_subclass);
            DefSubclassProc(hwnd, msg, wparam, lparam)
        }
        _ => DefSubclassProc(hwnd, msg, wparam, lparam),
    }
}

pub fn init_overlay_window(overlay_win: &WebviewWindow, exclude_from_capture: bool) {
    let Some(hwnd) = hwnd_of(overlay_win) else {
        return;
    };
    OVERLAY_HWND_RAW.store(hwnd.0 as usize as u64, Ordering::Release);
    OVERLAY_ACTIVE.store(false, Ordering::Release);
    OVERLAY_LAYERED_READY.store(false, Ordering::Release);

    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    let mon = query_monitor_geometry_at(pt, Some(hwnd));
    let w = (mon.monitor_right - mon.monitor_left).max(1) as u32;
    let h = (mon.monitor_bottom - mon.monitor_top).max(1) as u32;
    let _ = overlay_win.set_position(tauri::PhysicalPosition::new(
        mon.monitor_left,
        mon.monitor_top,
    ));
    let _ = overlay_win.set_size(tauri::PhysicalSize::new(w, h));

    unsafe {
        let _ = SetWindowSubclass(
            hwnd,
            Some(overlay_borderless_subclass_proc),
            OVERLAY_SUBCLASS_ID,
            0,
        );
        // CRITICAL: Mirror `init_full_stage_bar_window` 1:1 — do NOT add `WS_EX_LAYERED`
        // before `overlay_win.show()` + `ShowWindow(SW_SHOWNOACTIVATE)`! On Windows, adding
        // `WS_EX_LAYERED` to a hidden HWND without `SetLayeredWindowAttributes` leaves
        // `GetLayeredWindowAttributes == FALSE` and makes DWM composite the window at 0% opacity.
        let _ = enforce_borderless_popup_style(hwnd, true);
        let _ = SetWindowRgn(hwnd, None, false);
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            mon.monitor_left,
            mon.monitor_top,
            w as i32,
            h as i32,
            SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
    // Sync Tauri/tao `WindowFlags::VISIBLE` + WebView2 controller visibility ONCE while
    // non-layered so DWM initializes the DirectComposition surface cleanly, then lock
    // click-through (`WS_EX_LAYERED | WS_EX_TRANSPARENT`) AFTER the HWND is visible.
    let _ = overlay_win.show();
    unsafe {
        let _ = enforce_borderless_popup_style(hwnd, true);
        let _ = SetWindowRgn(hwnd, None, false);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
    OVERLAY_LAYERED_READY.store(true, Ordering::Release);
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let next_ex = compute_stage_ex_style_for_ignore(ex, true) | WS_EX_TOPMOST.0;
        if next_ex != ex {
            let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next_ex as usize as isize);
        }
        if !IsWindowVisible(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        let mut lwa_key = COLORREF(0);
        let mut lwa_alpha = 0u8;
        let mut lwa_flags = LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
        let mut lwa_ok = GetLayeredWindowAttributes(
            hwnd,
            Some(&mut lwa_key),
            Some(&mut lwa_alpha),
            Some(&mut lwa_flags),
        )
        .is_ok();
        if !lwa_ok {
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
            lwa_ok = GetLayeredWindowAttributes(
                hwnd,
                Some(&mut lwa_key),
                Some(&mut lwa_alpha),
                Some(&mut lwa_flags),
            )
            .is_ok();
        }
        apply_capture_affinity(hwnd, exclude_from_capture);
        log::info!(
            "[OVERLAY] init_overlay_window hwnd=0x{:x} vis={} ex=0x{:08x} exclude_capture={} lwa_ok={} lwa_alpha={} lwa_flags=0x{:x}",
            hwnd.0 as usize,
            IsWindowVisible(hwnd).as_bool(),
            GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32,
            exclude_from_capture,
            lwa_ok,
            lwa_alpha,
            lwa_flags.0,
        );
    }
}

pub fn apply_capture_affinity(hwnd: HWND, exclude: bool) {
    let overlay_raw = OVERLAY_HWND_RAW.load(Ordering::Acquire);
    let is_bar = overlay_raw == 0 || overlay_raw != (hwnd.0 as usize as u64);
    let state_mutex = if is_bar {
        &BAR_AFFINITY_STATE
    } else {
        &OVERLAY_AFFINITY_STATE
    };
    if let Ok(mut st) = state_mutex.lock() {
        st.user_hide = exclude;
        let effective = resolve_effective_bar_capture_exclusion(
            st.user_hide,
            st.temp_count,
            st.print_relax_count,
        );
        apply_bar_affinity_if_needed(hwnd, effective);
    }
}

type ScaledRgnKey = (i32, i32, Option<(i32, i32, i32, i32)>, Vec<(i32, i32, i32, i32, i32)>);
static LAST_BAR_RGN_KEY: Mutex<Option<ScaledRgnKey>> = Mutex::new(None);
static LAST_BAR_SHAPES_PHYS: Mutex<Vec<(i32, i32, i32, i32)>> = Mutex::new(Vec::new());

/// Temporarily removes `SetWindowRgn` (unclipped full DirectComposition surface!) during a
/// 240ms GPU animation so ZERO pixels are ever chopped half-way ("先出左边/先出右边") and DWM
/// performs ZERO GDI region validation per frame. Restored cleanly once the animation settles.
unsafe fn clear_window_rgn_for_anim(hwnd: HWND, keep_shapes_phys: Option<Vec<(i32, i32, i32, i32)>>) {
    if let Ok(mut slot) = LAST_BAR_RGN_KEY.lock() {
        *slot = None;
    }
    if let Some(boxes) = keep_shapes_phys {
        if let Ok(mut slot) = LAST_BAR_SHAPES_PHYS.lock() {
            *slot = boxes;
        }
    }
    let _ = SetWindowRgn(hwnd, None, false);
}

unsafe fn apply_shapes_region_clipped(
    hwnd: HWND,
    phys_w: i32,
    phys_h: i32,
    scale: f64,
    scaled_shapes: &[(i32, i32, i32, i32, i32)],
    work_clip_local: Option<(i32, i32, i32, i32)>,
    b_redraw: bool,
) {
    let rgn_key: ScaledRgnKey = (phys_w, phys_h, work_clip_local, scaled_shapes.to_vec());
    let rgn_changed = LAST_BAR_RGN_KEY
        .lock()
        .map(|mut slot| {
            if slot.as_ref() == Some(&rgn_key) {
                false
            } else {
                *slot = Some(rgn_key);
                true
            }
        })
        .unwrap_or(true);
    if !rgn_changed {
        return;
    }

    let mut phys_boxes: Vec<(i32, i32, i32, i32)> = if scaled_shapes.is_empty() {
        vec![(0, 0, phys_w, phys_h)]
    } else {
        scaled_shapes
            .iter()
            .map(|&(l, t, r, b, _)| (l, t, r, b))
            .collect()
    };
    if let Some((cl, ct, cr, cb)) = work_clip_local {
        phys_boxes = phys_boxes
            .into_iter()
            .filter_map(|(l, t, r, b)| {
                let nl = l.max(cl);
                let nt = t.max(ct);
                let nr = r.min(cr);
                let nb = b.min(cb);
                if nr > nl && nb > nt {
                    Some((nl, nt, nr, nb))
                } else {
                    None
                }
            })
            .collect();
    }
    if let Ok(mut slot) = LAST_BAR_SHAPES_PHYS.lock() {
        *slot = phys_boxes;
    }

    let master_rgn: HRGN = if scaled_shapes.is_empty() {
        let diam = (48.0 * scale).round() as i32;
        CreateRoundRectRgn(0, 0, phys_w + 1, phys_h + 1, diam, diam)
    } else {
        let mut acc: Option<HRGN> = None;
        for &(l, t, r, b, diam) in scaled_shapes {
            let part = CreateRoundRectRgn(l, t, r + 1, b + 1, diam, diam);
            if let Some(existing) = acc {
                let _ = CombineRgn(Some(existing), Some(existing), Some(part), RGN_OR);
                let _ = DeleteObject(part.into());
            } else {
                acc = Some(part);
            }
        }
        acc.unwrap_or_else(|| {
            let diam = (48.0 * scale).round() as i32;
            CreateRoundRectRgn(0, 0, phys_w + 1, phys_h + 1, diam, diam)
        })
    };

    if let Some((cl, ct, cr, cb)) = work_clip_local {
        let clip_rgn = CreateRectRgn(cl, ct, cr, cb);
        let _ = CombineRgn(Some(master_rgn), Some(master_rgn), Some(clip_rgn), RGN_AND);
        let _ = DeleteObject(clip_rgn.into());
    }

    if SetWindowRgn(hwnd, Some(master_rgn), b_redraw) == 0 {
        // On Win32 failure, caller retains HRGN ownership and MUST free it to avoid GDI leak.
        let _ = DeleteObject(master_rgn.into());
    }
}

unsafe fn apply_empty_window_rgn(hwnd: HWND, edge: DockEdge, phys_w: i32, phys_h: i32) {
    let keepalive = match edge {
        DockEdge::Right => ((phys_w - 1).max(0), 0, phys_w.max(1), 1),
        _ => (0, 0, 1, 1),
    };
    let empty_key: ScaledRgnKey = (phys_w, phys_h, Some(keepalive), Vec::new());
    let changed = LAST_BAR_RGN_KEY
        .lock()
        .map(|mut slot| {
            if slot.as_ref() == Some(&empty_key) {
                false
            } else {
                *slot = Some(empty_key);
                true
            }
        })
        .unwrap_or(true);
    if !changed {
        return;
    }
    if let Ok(mut slot) = LAST_BAR_SHAPES_PHYS.lock() {
        slot.clear();
    }
    // 1x1 transparent bezel pixel keeps DWM non-occluded (0 visible pixels since DOM is translated off-screen).
    let rgn = CreateRectRgn(keepalive.0, keepalive.1, keepalive.2, keepalive.3);
    if SetWindowRgn(hwnd, Some(rgn), false) == 0 {
        let _ = DeleteObject(rgn.into());
    }
}

unsafe fn apply_collapsed_dock_rgn(
    hwnd: HWND,
    edge: DockEdge,
    unread: bool,
    phys_w: i32,
    phys_h: i32,
    scale: f64,
    clip: Option<(i32, i32, i32, i32)>,
) {
    if let Some(shape) = compute_dock_collapsed_shape_phys(edge, unread, phys_w, phys_h, scale) {
        apply_shapes_region_clipped(hwnd, phys_w, phys_h, scale, &[shape], clip, false);
    } else {
        apply_empty_window_rgn(hwnd, edge, phys_w, phys_h);
    }
}

/// Computes the tight physical shape band for a docked panel inside the constant 960dip stage.
fn compute_dock_band_shape_phys(
    edge: DockEdge,
    phys_w: i32,
    phys_h: i32,
    bar_w_phys: i32,
    side_w_phys: i32,
    comp_h_phys: i32,
    scale: f64,
) -> (i32, i32, i32, i32, i32) {
    let diam = (36.0 * scale).round() as i32;
    let bw = bar_w_phys.min(phys_w);
    let sw = side_w_phys.min(phys_w);
    match edge {
        DockEdge::Bottom => {
            let l = ((phys_w - bw) / 2).max(0);
            (l, (phys_h - comp_h_phys - 24).max(0), (l + bw).min(phys_w), phys_h, diam)
        }
        DockEdge::Top => {
            let l = ((phys_w - bw) / 2).max(0);
            (l, 0, (l + bw).min(phys_w), (comp_h_phys + 24).min(phys_h), diam)
        }
        DockEdge::Left => (0, 0, sw, phys_h, diam),
        DockEdge::Right => ((phys_w - sw).max(0), 0, phys_w, phys_h, diam),
        DockEdge::None => {
            let l = ((phys_w - bw) / 2).max(0);
            (l, (phys_h - comp_h_phys - 24).max(0), (l + bw).min(phys_w), phys_h, diam)
        }
    }
}

/// Immediately opens `SetWindowRgn` to the union of the centered horizontal composer band AND
/// centered vertical panel band inside the constant 960dip stage so an in-place Horizontal <-> Vertical
/// GPU morph has 100% unclipped canvas on Frame 0 (with ZERO `SetWindowPos` / `WM_SIZE`!).
pub fn open_orientation_morph_rgn(bar_win: &WebviewWindow, _bar_width_dip: i32) {
    let Some(hwnd) = hwnd_of(bar_win) else {
        return;
    };
    // Clear SetWindowRgn completely during the 250ms GPU orientation morph so ZERO pixels are
    // ever clipped half-way ("先出左边/先出右边"); React restores tight RGN at t = 270ms!
    unsafe {
        clear_window_rgn_for_anim(hwnd, None);
    }
}

/// GPU-composited dock slide coordinator: keeps the docked HWND at a constant 960dip stage size
/// flush against its screen edge (ZERO `WM_SIZE` / swapchain resize stalls!).
pub fn slide_docked_bar(
    bar_win: &WebviewWindow,
    edge: DockEdge,
    collapsed: bool,
    bar_width_dip: i32,
    activate_and_focus: bool,
) {
    if !edge.is_docked() {
        return;
    }
    let Some(hwnd) = hwnd_of(bar_win) else {
        return;
    };
    let scale = dpi_scale_for_hwnd(hwnd);
    let (work_bounds, composer_h_dip, unread, vertical_mode, side_w_dip, prev_slid_edge, prev_slid_collapsed) = {
        let Ok(mut guard) = ACTIVE_DOCK.lock() else {
            return;
        };
        let prev_e = guard.last_slid_edge;
        let prev_c = guard.last_slid_collapsed;
        guard.edge = edge;
        guard.collapsed = collapsed;
        guard.bar_width_dip = bar_width_dip.clamp(420, 960);
        guard.last_slid_edge = edge;
        guard.last_slid_collapsed = collapsed;
        if !collapsed {
            guard.unread = false;
        }
        (
            guard.work_bounds,
            guard.composer_height_dip,
            guard.unread,
            guard.vertical_mode,
            guard.side_width_dip,
            prev_e,
            prev_c,
        )
    };
    let (target_x, target_y, phys_w, phys_h) = compute_docked_bar_rect(
        edge,
        collapsed,
        unread,
        vertical_mode,
        work_bounds,
        bar_width_dip,
        composer_h_dip,
        scale,
    );
    let (wl, wt, wr, wb) = work_bounds;
    let clip = Some((wl - target_x, wt - target_y, wr - target_x, wb - target_y));
    let comp_h_phys = ((composer_h_dip.clamp(68, 260) as f64) * scale).round() as i32;
    let bar_w_phys = ((bar_width_dip.clamp(420, 960) as f64) * scale).round() as i32;
    let side_w_phys = ((side_w_dip.clamp(360, 960) as f64) * scale).round() as i32;

    let mut start_rc = RECT::default();
    let was_visible = unsafe {
        IsWindowVisible(hwnd).as_bool() && GetWindowRect(hwnd, &mut start_rc).is_ok()
    };
    let same_size = was_visible
        && (start_rc.right - start_rc.left) == phys_w
        && (start_rc.bottom - start_rc.top) == phys_h;
    let same_rect = same_size && start_rc.left == target_x && start_rc.top == target_y;
    let edge_changed = prev_slid_edge != edge;

    let anim_gen = SLIDE_ANIM_GEN.fetch_add(1, Ordering::AcqRel) + 1;

    if edge_changed {
        if let Ok(mut slot) = LAST_SCALED_SHAPES.lock() {
            slot.clear();
        }
        if let Ok(mut slot) = LAST_EXPANDED_SHAPES.lock() {
            slot.clear();
        }
    }

    // Move-only (`SWP_NOSIZE`) whenever constant stage size already matches — ZERO WebView2 swapchain resize!
    unsafe {
        let _ = enforce_borderless_popup_style(hwnd, !activate_and_focus);
        if !same_rect {
            let insert_after = bar_z_insert_after();
            let mut flags = SWP_NOACTIVATE;
            if same_size {
                flags |= SWP_NOSIZE;
            }
            let _ = SetWindowPos(
                hwnd,
                Some(insert_after),
                target_x,
                target_y,
                phys_w,
                phys_h,
                flags,
            );
        }
        if !was_visible {
            let _ = ShowWindow(
                hwnd,
                if activate_and_focus {
                    SW_SHOW
                } else {
                    SW_SHOWNOACTIVATE
                },
            );
        }
    }

    if !collapsed {
        let band_shape = compute_dock_band_shape_phys(
            edge,
            phys_w,
            phys_h,
            bar_w_phys,
            side_w_phys,
            comp_h_phys,
            scale,
        );
        let final_shapes: Vec<(i32, i32, i32, i32, i32)> = if edge_changed || !same_rect {
            vec![band_shape]
        } else {
            let cached = LAST_EXPANDED_SHAPES
                .lock()
                .map(|g| g.clone())
                .unwrap_or_default();
            if !cached.is_empty() {
                cached
            } else {
                vec![band_shape]
            }
        };
        let final_boxes: Vec<(i32, i32, i32, i32)> = final_shapes
            .iter()
            .map(|&(l, t, r, b, _)| (l, t, r, b))
            .collect();
        // Clear GDI SetWindowRgn completely during the 260ms GPU slide/morph (unclipped DirectComposition!),
        // while keeping `LAST_BAR_SHAPES_PHYS` tight to `final_boxes` so OutsideClick works on click #1!
        unsafe {
            clear_window_rgn_for_anim(hwnd, Some(final_boxes));
        }

        // Restore tight resting SetWindowRgn once the 250ms GPU animation finishes!
        SLIDE_ANIM_ACTIVE.store(true, Ordering::Release);
        let hwnd_raw = hwnd.0 as isize;
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(260));
            let _rgn_guard = RGN_ANIM_LOCK.lock();
            if SLIDE_ANIM_GEN.load(Ordering::Acquire) != anim_gen {
                return;
            }
            let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
            if unsafe { !windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(hwnd)).as_bool() } {
                SLIDE_ANIM_ACTIVE.store(false, Ordering::Release);
                return;
            }
            let raw_live = LAST_EXPANDED_SHAPES
                .lock()
                .ok()
                .filter(|g| !g.is_empty())
                .map(|g| g.clone())
                .unwrap_or_default();
            let has_visible_shape = raw_live.iter().any(|&(l, t, r, b, _)| {
                let il = l.max(0);
                let it = t.max(0);
                let ir = r.min(phys_w);
                let ib = b.min(phys_h);
                (ir - il) >= 32 && (ib - it) >= 24
            });
            let live_shapes = if has_visible_shape {
                raw_live
            } else {
                final_shapes
            };
            unsafe {
                apply_shapes_region_clipped(hwnd, phys_w, phys_h, scale, &live_shapes, clip, false);
            }
            SLIDE_ANIM_ACTIVE.store(false, Ordering::Release);
        });

        if activate_and_focus {
            focus_hwnd_without_sendinput(hwnd);
            let _ = bar_win.set_focus();
            raise_overlay_topmost_if_visible();
            push_bar_lifecycle(bar_win, "focus-composer", serde_json::Value::Null);
        }
        return;
    }

    // COLLAPSING (or toggling unread while already collapsed):
    if edge_changed || !same_rect || (prev_slid_collapsed && unread) {
        SLIDE_ANIM_ACTIVE.store(false, Ordering::Release);
        unsafe {
            apply_collapsed_dock_rgn(hwnd, edge, unread, phys_w, phys_h, scale, clip);
        }
        return;
    }

    // Normal smooth collapse: clear GDI SetWindowRgn during the 260ms GPU glide (zero mid-air chop!),
    // THEN seal to 1x1 keepalive / 9dip unread / bottom handle pill!
    SLIDE_ANIM_ACTIVE.store(true, Ordering::Release);
    unsafe {
        clear_window_rgn_for_anim(hwnd, Some(Vec::new()));
    }
    let hwnd_raw = hwnd.0 as isize;
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(265));
        let _rgn_guard = RGN_ANIM_LOCK.lock();
        if SLIDE_ANIM_GEN.load(Ordering::Acquire) != anim_gen {
            return;
        }
        let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
        if unsafe { !windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(hwnd)).as_bool() } {
            SLIDE_ANIM_ACTIVE.store(false, Ordering::Release);
            return;
        }
        unsafe {
            apply_collapsed_dock_rgn(hwnd, edge, unread, phys_w, phys_h, scale, clip);
        }
        SLIDE_ANIM_ACTIVE.store(false, Ordering::Release);
    });
}

pub fn point_hits_any_phys_rect(rx: i32, ry: i32, rects: &[(i32, i32, i32, i32)]) -> bool {
    rects
        .iter()
        .any(|&(l, t, r, b)| rx >= l && rx <= r && ry >= t && ry <= b)
}

/// Fast, GDI-free hit-test for `WH_MOUSE_LL`: checks both the HWND bounding rect AND the exact
/// active `SetWindowRgn` physical shape rects so clicks in the transparent upper stage above the
/// composer accurately register as outside clicks (and pass through to windows underneath).
pub fn is_point_inside_bar_shapes(pt: POINT, hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    unsafe {
        let mut rc = RECT::default();
        if GetWindowRect(hwnd, &mut rc).is_err() {
            return false;
        }
        if pt.x < rc.left || pt.x > rc.right || pt.y < rc.top || pt.y > rc.bottom {
            return false;
        }
        let rx = pt.x - rc.left;
        let ry = pt.y - rc.top;
        if let Ok(guard) = LAST_BAR_SHAPES_PHYS.try_lock() {
            if !guard.is_empty() {
                return point_hits_any_phys_rect(rx, ry, &guard);
            }
            // When docked & collapsed with an empty shape list (invisible 1x1 keepalive on L/R/T),
            // NEVER treat the invisible 960x900 backing stage as "on the Bar"!
            if let Ok(dock) = ACTIVE_DOCK.try_lock() {
                if dock.edge.is_docked() && dock.collapsed {
                    return false;
                }
            }
        }
        true
    }
}

/// Positions Bar anchored to the bottom of the cursor's monitor work area and clips
/// its Win32 hit-test/paint region to the exact union of `shapes` (24px rounded slab + popups).
pub fn apply_bar_layout(
    bar_win: &WebviewWindow,
    width_dip: i32,
    _height_dip: i32,
    shapes: &[ShapeRectDip],
) {
    let Some(hwnd) = hwnd_of(bar_win) else {
        return;
    };
    // Never fight an active handle drag!
    if BAR_DRAG_SESSION.lock().ok().and_then(|g| *g).is_some() {
        return;
    }
    let scale = dpi_scale_for_hwnd(hwnd);
    let dock_rt = ACTIVE_DOCK.lock().ok().map(|d| *d);
    let (x, y, phys_w, phys_h, work_clip_local) = if let Some(d) = dock_rt.filter(|d| d.edge.is_docked()) {
        let (dx, dy, dw, dh) = compute_docked_bar_rect(
            d.edge,
            d.collapsed,
            d.unread,
            d.vertical_mode,
            d.work_bounds,
            width_dip,
            d.composer_height_dip,
            scale,
        );
        let (wl, wt, wr, wb) = d.work_bounds;
        (dx, dy, dw, dh, Some((wl - dx, wt - dy, wr - dx, wb - dy)))
    } else {
        // Free-floating (BOTH Horizontal and Vertical) ALWAYS shares the exact same constant
        // `960dip × stage_h` backing stage so toggling Horizontal <-> Vertical or resizing width
        // NEVER resizes the WebView2 HWND or triggers swapchain reallocation!
        let is_vert = dock_rt.map(|d| d.vertical_mode).unwrap_or(false);
        let custom_anchor = CUSTOM_BAR_ANCHOR.lock().ok().and_then(|g| *g);
        let bounds = if let Some(anchor) = custom_anchor {
            query_monitor_work_bounds_at(POINT {
                x: anchor.center_x,
                y: anchor.bottom_y - 24,
            })
        } else {
            let mon = query_cursor_monitor_geometry(Some(hwnd));
            work_bounds_from_taskbar(
                (
                    mon.monitor_left,
                    mon.monitor_top,
                    mon.monitor_right,
                    mon.monitor_bottom,
                ),
                query_effective_taskbar_state((
                    mon.monitor_left,
                    mon.monitor_top,
                    mon.monitor_right,
                    mon.monitor_bottom,
                ))
                .0,
            )
        };
        let (stage_w, stage_h) = compute_constant_stage_phys(bounds, scale);
        let (wl, wt, wr, wb) = bounds;
        let avail_w = (wr - wl).max(360);
        let avail_h = (wb - wt).max(420);
        let (cx, cy) = if let Some(anchor) = custom_anchor {
            let comp_h_dip = dock_rt.map(|d| d.composer_height_dip).unwrap_or(92);
            let comp_h_phys = ((comp_h_dip.clamp(68, 260) as f64) * scale).round() as i32;
            let bar_w_dip = dock_rt.map(|d| d.bar_width_dip).unwrap_or(width_dip);
            let side_w_dip = dock_rt.map(|d| d.side_width_dip).unwrap_or(SIDE_DOCK_WIDTH_DIP);
            let panel_w = (((if is_vert { side_w_dip } else { bar_w_dip } as f64) * scale).round() as i32)
                .clamp(320, stage_w);
            let pad_x = ((stage_w - panel_w) / 2).max(0);
            let top_pad = if is_vert {
                0
            } else {
                (stage_h - comp_h_phys.min(stage_h)).max(0)
            };
            let stage_bounds = (wl - pad_x, wt - top_pad, wr + pad_x, wb);
            compute_custom_anchored_rect(anchor.center_x, anchor.bottom_y, stage_w, stage_h, stage_bounds)
        } else if is_vert {
            (wl + (avail_w - stage_w) / 2, wt + (avail_h - stage_h) / 2)
        } else {
            let phys_margin = ((BOTTOM_MARGIN_DIP as f64) * scale).round() as i32;
            (wl + (avail_w - stage_w) / 2, (wb - phys_margin - stage_h).max(wt))
        };
        (cx, cy, stage_w, stage_h, None)
    };

    // Never overwrite SetWindowRgn while a GPU dock slide is in flight, or while any docked edge is collapsed
    // (Rust owns the collapsed RGN / centered bottom handle pill cleanly!).
    if SLIDE_ANIM_ACTIVE.load(Ordering::Acquire) {
        return;
    }
    if dock_rt.is_some_and(|d| d.edge.is_docked() && d.collapsed) {
        return;
    }

    let scaled_shapes: Vec<(i32, i32, i32, i32, i32)> = shapes
        .iter()
        .filter(|s| s.w > 2 && s.h > 2)
        .map(|s| scale_shape_to_phys(s, scale))
        .collect();
    if let Ok(mut slot) = LAST_SCALED_SHAPES.lock() {
        *slot = scaled_shapes.clone();
    }
    // Never poison LAST_EXPANDED_SHAPES with mid-slide or off-screen collapsed DOM rects!
    let has_onscreen_shape = scaled_shapes.iter().any(|&(l, t, r, b, _)| {
        let il = l.max(0);
        let it = t.max(0);
        let ir = r.min(phys_w);
        let ib = b.min(phys_h);
        (ir - il) >= 32 && (ib - it) >= 24
    });
    if has_onscreen_shape
        && !SLIDE_ANIM_ACTIVE.load(Ordering::Acquire)
        && !dock_rt.map(|d| d.collapsed).unwrap_or(false)
    {
        if let Ok(mut slot) = LAST_EXPANDED_SHAPES.lock() {
            *slot = scaled_shapes.clone();
        }
    }

    unsafe {
        let overlay_vis = visible_overlay_hwnd();
        let already_topmost = (GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0) != 0;
        let mut cur_rc = RECT::default();
        let got_rc = GetWindowRect(hwnd, &mut cur_rc).is_ok();
        let same_size = got_rc
            && (cur_rc.right - cur_rc.left) == phys_w
            && (cur_rc.bottom - cur_rc.top) == phys_h;
        let same_rect = same_size && cur_rc.left == x && cur_rc.top == y;
        let pos_changed = !same_rect;

        if overlay_vis.is_none() && already_topmost {
            if pos_changed {
                let mut flags = SWP_NOZORDER | SWP_NOACTIVATE;
                if same_size {
                    flags |= SWP_NOSIZE;
                }
                let _ = SetWindowPos(hwnd, None, x, y, phys_w, phys_h, flags);
            }
        } else {
            let insert_after = overlay_vis.unwrap_or(HWND_TOPMOST);
            let mut flags = SWP_NOACTIVATE;
            if same_size {
                flags |= SWP_NOSIZE;
            }
            if !pos_changed {
                flags |= SWP_NOMOVE;
            }
            let _ = SetWindowPos(hwnd, Some(insert_after), x, y, phys_w, phys_h, flags);
        }

        apply_shapes_region_clipped(
            hwnd,
            phys_w,
            phys_h,
            scale,
            &scaled_shapes,
            work_clip_local,
            !pos_changed,
        );
    }
}

pub fn show_bar_noactivate(bar_win: &WebviewWindow) {
    let Some(hwnd) = hwnd_of(bar_win) else {
        return;
    };
    unsafe {
        let changed = enforce_borderless_popup_style(hwnd, true);
        let mut flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        if changed {
            flags |= SWP_FRAMECHANGED;
        }
        let insert_after = bar_z_insert_after();
        let _ = SetWindowPos(hwnd, Some(insert_after), 0, 0, 0, 0, flags);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
}

/// Clean foreground activation with ZERO synthetic `SendInput` keystrokes so global hotkey
/// hooks (Chatterfly `Ctrl+Alt`, PowerToys, AutoHotkey, IMEs) are never polluted.
pub fn focus_hwnd_without_sendinput(hwnd: HWND) {
    unsafe {
        if GetForegroundWindow() == hwnd {
            return;
        }
        let _ = SetForegroundWindow(hwnd);
        if GetForegroundWindow() != hwnd {
            let fg = GetForegroundWindow();
            let fg_tid = if fg.0.is_null() {
                0
            } else {
                GetWindowThreadProcessId(fg, None)
            };
            let cur_tid = GetCurrentThreadId();
            if fg_tid != 0 && fg_tid != cur_tid {
                let attached = AttachThreadInput(fg_tid, cur_tid, true).as_bool();
                let _ = BringWindowToTop(hwnd);
                let _ = SetForegroundWindow(hwnd);
                if attached {
                    let _ = AttachThreadInput(fg_tid, cur_tid, false);
                }
            } else {
                let _ = BringWindowToTop(hwnd);
                let _ = SetForegroundWindow(hwnd);
            }
        }
    }
}

static LOGGED_FIRST_ACTIVATE: AtomicBool = AtomicBool::new(false);

pub fn activate_and_focus_bar(bar_win: &WebviewWindow) {
    if is_native_modal_suppress_topmost() {
        return;
    }
    let Some(hwnd) = hwnd_of(bar_win) else {
        return;
    };
    unsafe {
        let already_fg = GetForegroundWindow() == hwnd;
        let changed = enforce_borderless_popup_style(hwnd, false);
        let mut flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        if changed {
            flags |= SWP_FRAMECHANGED;
        }
        let overlay_vis = visible_overlay_hwnd();
        let already_topmost = (GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0) != 0;
        if overlay_vis.is_none() && already_topmost && already_fg {
            let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, flags | SWP_NOZORDER);
        } else {
            let insert_after = overlay_vis.unwrap_or(HWND_TOPMOST);
            let _ = SetWindowPos(hwnd, Some(insert_after), 0, 0, 0, 0, flags);
        }
        if !IsWindowVisible(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }
    }
    focus_hwnd_without_sendinput(hwnd);
    let _ = bar_win.set_focus();
    // If Selection Mode overlay is active, re-assert Overlay strictly above Bar after SetForegroundWindow/set_focus
    raise_overlay_topmost_if_visible();
    push_bar_lifecycle(bar_win, "focus-composer", serde_json::Value::Null);
    if !LOGGED_FIRST_ACTIVATE.swap(true, Ordering::AcqRel) {
        log_window_diagnostics(bar_win, "first-activate");
    }
}

pub fn hide_bar(bar_win: &WebviewWindow) {
    if let Some(hwnd) = hwnd_of(bar_win) {
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
    // Intentionally do NOT call `bar_win.hide()`: tao's WindowFlags::apply_diff resets
    // GWL_STYLE/GWL_EXSTYLE back to WS_CAPTION | WS_SYSMENU + SWP_FRAMECHANGED and can
    // desync WebView2's ICoreWebView2Controller visibility on subsequent ShowWindow calls.
}

static ACTIVE_OVERLAY_MONITOR: Mutex<Option<MonitorSpace>> = Mutex::new(None);

#[inline]
fn dpi_milli(scale: f64) -> u32 {
    (sanitize_dpi_scale(scale) * 1000.0).round() as u32
}

/// Pure decision helper: determines whether the Overlay window needs to relocate to `target`
/// given the cached active monitor space and the actual physical HWND rect (if known).
pub fn should_relocate_overlay(
    cached: Option<&MonitorSpace>,
    actual_hwnd_rect: Option<(i32, i32, i32, i32)>,
    target: &MonitorSpace,
) -> bool {
    let tw = target.width_px.max(1);
    let th = target.height_px.max(1);
    if let Some((l, t, r, b)) = actual_hwnd_rect {
        if l != target.origin_x || t != target.origin_y || (r - l) != tw || (b - t) != th {
            return true;
        }
    }
    match cached {
        Some(prev) => {
            prev.origin_x != target.origin_x
                || prev.origin_y != target.origin_y
                || prev.width_px.max(1) != tw
                || prev.height_px.max(1) != th
                || dpi_milli(prev.dpi_scale) != dpi_milli(target.dpi_scale)
        }
        None => true,
    }
}

/// Builds the canonical `pen:relocate` JSON payload carrying the authoritative monitor rect,
/// DPI scale, `effectiveScale`, and cursor coordinates for `overlay.js`.
pub fn build_overlay_relocate_payload(
    mon: &MonitorSpace,
    cursor: (i32, i32),
) -> serde_json::Value {
    let scale = sanitize_dpi_scale(mon.dpi_scale);
    serde_json::json!({
        "monitorRect": {
            "x": mon.origin_x,
            "y": mon.origin_y,
            "w": mon.width_px.max(1),
            "h": mon.height_px.max(1),
        },
        "scale": scale,
        "effectiveScale": scale,
        "monitorIndex": mon.index,
        "cursor": { "x": cursor.0, "y": cursor.1 },
    })
}

pub fn position_and_show_overlay(overlay_win: &WebviewWindow) -> (MonitorGeometry, f64) {
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    let mon = query_monitor_geometry_at(pt, None);
    let w = (mon.monitor_right - mon.monitor_left).max(1) as u32;
    let h = (mon.monitor_bottom - mon.monitor_top).max(1) as u32;

    let Some(hwnd) = hwnd_of(overlay_win) else {
        return (mon, 1.0);
    };
    OVERLAY_HWND_RAW.store(hwnd.0 as usize as u64, Ordering::Release);
    OVERLAY_ACTIVE.store(true, Ordering::Release);

    // Only invoke Tauri set_position/set_size when monitor geometry actually changed
    // (avoids async tao::WindowFlags::apply_diff races while keeping WebView2 bounds synced).
    let needs_resize = unsafe {
        let mut cur_rc = RECT::default();
        GetWindowRect(hwnd, &mut cur_rc)
            .map(|()| {
                cur_rc.left != mon.monitor_left
                    || cur_rc.top != mon.monitor_top
                    || cur_rc.right != mon.monitor_right
                    || cur_rc.bottom != mon.monitor_bottom
            })
            .unwrap_or(true)
    };
    if needs_resize {
        let _ = overlay_win.set_position(tauri::PhysicalPosition::new(
            mon.monitor_left,
            mon.monitor_top,
        ));
        let _ = overlay_win.set_size(tauri::PhysicalSize::new(w, h));
    }

    unsafe {
        let _ = enforce_borderless_popup_style(hwnd, true);
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let next_ex = clean_bar_ex_style(ex, true)
            | WS_EX_LAYERED.0
            | WS_EX_TRANSPARENT.0
            | WS_EX_TOPMOST.0;
        if next_ex != ex {
            let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next_ex as usize as isize);
        }
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            mon.monitor_left,
            mon.monitor_top,
            w as i32,
            h as i32,
            SWP_NOACTIVATE | SWP_NOCOPYBITS | SWP_FRAMECHANGED,
        );
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        // Re-assert topmost + top of topmost band AFTER ShowWindow so Overlay renders strictly above Bar & popups
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        );
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOP),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        );
    }
    let space = MonitorSpace::for_point(pt.x, pt.y, hwnd);
    let scale = sanitize_dpi_scale(space.dpi_scale);
    if let Ok(mut guard) = ACTIVE_OVERLAY_MONITOR.lock() {
        *guard = Some(space);
    }
    (mon, scale)
}

/// Detects when the cursor moves onto a different display (or its DPI changes) during Selection Mode,
/// flicker-free relocates the visible Overlay window to cover the target monitor, and emits
/// `pen:relocate` with the latest `monitorRect`, `scale`, and `effectiveScale`.
///
/// Returns `Some(MonitorSpace)` when a relocation occurred, or `None` on the fast same-monitor path
/// (or if the overlay window is missing/hidden). Safe to call on every `PenHover` tick.
pub fn relocate_overlay_to_point(app: &AppHandle, x: i32, y: i32) -> Option<MonitorSpace> {
    // Fast path: cursor remains inside the cached monitor bounds with unchanged DPI -> zero moves/IPC.
    let cached = ACTIVE_OVERLAY_MONITOR.lock().ok().and_then(|g| *g);
    if let Some(prev) = cached {
        if prev.contains_point(x, y) && dpi_milli(prev.dpi_scale) == dpi_milli(dpi_scale_for_point(x, y))
        {
            return None;
        }
    }

    if !OVERLAY_ACTIVE.load(Ordering::Acquire) {
        return None;
    }
    let overlay_win = app.get_webview_window("overlay")?;
    let hwnd = hwnd_of(&overlay_win)?;
    OVERLAY_HWND_RAW.store(hwnd.0 as usize as u64, Ordering::Release);
    if unsafe { !IsWindowVisible(hwnd).as_bool() } {
        return None;
    }

    let target = MonitorSpace::for_point(x, y, hwnd);
    let actual_rect = unsafe {
        let mut rc = RECT::default();
        GetWindowRect(hwnd, &mut rc)
            .ok()
            .map(|()| (rc.left, rc.top, rc.right, rc.bottom))
    };
    if !should_relocate_overlay(cached.as_ref(), actual_rect, &target) {
        if let Ok(mut guard) = ACTIVE_OVERLAY_MONITOR.lock() {
            *guard = Some(target);
        }
        return None;
    }

    let w = target.width_px.max(1) as u32;
    let h = target.height_px.max(1) as u32;
    // Update WebView2 controller bounds without hiding/re-showing or rewriting GWL_EXSTYLE (zero flicker).
    let _ = overlay_win.set_position(tauri::PhysicalPosition::new(
        target.origin_x,
        target.origin_y,
    ));
    let _ = overlay_win.set_size(tauri::PhysicalSize::new(w, h));
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            target.origin_x,
            target.origin_y,
            w as i32,
            h as i32,
            SWP_NOACTIVATE | SWP_NOCOPYBITS,
        );
    }

    if let Ok(mut guard) = ACTIVE_OVERLAY_MONITOR.lock() {
        *guard = Some(target);
    }
    let payload = build_overlay_relocate_payload(&target, (x, y));
    let _ = overlay_win.emit("pen:relocate", payload);
    log::info!(
        "[OVERLAY] relocated to monitor {} origin=({},{}) size={}x{} scale={:.2} cursor=({},{})",
        target.index,
        target.origin_x,
        target.origin_y,
        target.width_px,
        target.height_px,
        sanitize_dpi_scale(target.dpi_scale),
        x,
        y,
    );
    Some(target)
}

pub fn hide_overlay(_overlay_win: &WebviewWindow) {
    OVERLAY_ACTIVE.store(false, Ordering::Release);
    if let Ok(mut guard) = ACTIVE_OVERLAY_MONITOR.lock() {
        *guard = None;
    }
    // Keep the transparent click-through WebView2 stage warm & visible (canvas is already
    // cleared to 0-alpha by `pen:hide`), matching `bar`'s zero-suspend DirectComposition model.
}

/// Ensures our click-through `overlay` window sits above any newly created external topmost
/// popup windows (such as Win32 `#32768` dropdown menus or cascading submenus opened during
/// Pick Mode). Fast-paths with zero `SetWindowPos` calls whenever no external visible window
/// currently sits above `overlay` in Z-order.
pub fn ensure_overlay_above_topmost_popups(app: &AppHandle, own_pid: u32) -> bool {
    let Some(overlay_win) = app.get_webview_window("overlay") else {
        return false;
    };
    let Some(ov_hwnd) = hwnd_of(&overlay_win) else {
        return false;
    };
    unsafe {
        if !IsWindowVisible(ov_hwnd).as_bool() {
            return false;
        }
        let mut needs_promote = false;
        let mut cur = GetWindow(ov_hwnd, GW_HWNDPREV).unwrap_or_default();
        for _ in 0..256 {
            if cur.0.is_null() {
                break;
            }
            if IsWindowVisible(cur).as_bool() {
                let mut pid = 0u32;
                GetWindowThreadProcessId(cur, Some(&mut pid));
                if pid != 0 && (own_pid == 0 || pid != own_pid) {
                    let mut rc = RECT::default();
                    if GetWindowRect(cur, &mut rc).is_ok()
                        && (rc.right - rc.left) > 2
                        && (rc.bottom - rc.top) > 2
                    {
                        needs_promote = true;
                        break;
                    }
                }
            }
            cur = GetWindow(cur, GW_HWNDPREV).unwrap_or_default();
        }
        if !needs_promote {
            return false;
        }
        let _ = SetWindowPos(
            ov_hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        );
        let _ = SetWindowPos(
            ov_hwnd,
            Some(HWND_TOP),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        );
        true
    }
}

pub fn is_ime_or_voice_helper_identity(exe_name: &str, class_name: &str) -> bool {
    let exe = exe_name.trim().to_ascii_lowercase();
    let cls = class_name.trim().to_ascii_lowercase();
    if exe == "voiceinput.exe"
        || exe == "fytool.exe"
        || exe == "textinputhost.exe"
        || exe == "ctfmon.exe"
        || exe == "logioptionsplus_logivoice.exe"
        || exe.starts_with("chatterfly")
        || exe.starts_with("sogou")
        || exe.starts_with("baiduime")
        || exe.starts_with("ifly")
        || exe.starts_with("qqpinyin")
        || exe.starts_with("msime")
        || exe.starts_with("wechatime")
        || exe.starts_with("wetype")
    {
        return true;
    }
    cls.contains("chatterfly")
        || cls.contains("voiceinput")
        || cls.contains("logivoice")
        || cls.contains("candidate")
        || cls.contains("msctf")
        || cls.contains("inputapp")
        || cls.contains("sogou_ime")
        || cls.contains("ime_comp")
        || cls.contains("ime_status")
}

fn query_process_exe_basename(pid: u32) -> String {
    if pid == 0 {
        return String::new();
    }
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if !ok || len == 0 {
            return String::new();
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        full.rsplit(['\\', '/']).next().unwrap_or("").to_string()
    }
}

/// Returns `true` if `pt` lands on a floating voice-input capsule (Chatterfly, LogiVoice)
/// or an IME candidate/toolbar window so clicking it does not dismiss our floating Bar.
pub fn is_ime_or_voice_helper_at_point(pt: POINT) -> bool {
    unsafe {
        let hit = WindowFromPoint(pt);
        if hit.0.is_null() {
            return false;
        }
        let root = GetAncestor(hit, GA_ROOT);
        let target = if root.0.is_null() { hit } else { root };
        let class_name = get_hwnd_class_name(target);
        let hit_class = if target != hit {
            get_hwnd_class_name(hit)
        } else {
            String::new()
        };
        let mut pid = 0u32;
        GetWindowThreadProcessId(target, Some(&mut pid));
        let exe_name = query_process_exe_basename(pid);
        is_ime_or_voice_helper_identity(&exe_name, &class_name)
            || (!hit_class.is_empty() && is_ime_or_voice_helper_identity(&exe_name, &hit_class))
    }
}

pub fn is_point_on_bar_window(pt: POINT, bar_hwnd: HWND) -> bool {
    if bar_hwnd.0.is_null() {
        return false;
    }
    unsafe {
        if !IsWindowVisible(bar_hwnd).as_bool() {
            return false;
        }
        let hit = WindowFromPoint(pt);
        if hit.0.is_null() {
            return false;
        }
        if hit == bar_hwnd {
            return true;
        }
        let root = GetAncestor(hit, GA_ROOT);
        if root == bar_hwnd {
            return true;
        }
        let mut hit_pid = 0u32;
        GetWindowThreadProcessId(hit, Some(&mut hit_pid));
        hit_pid == std::process::id()
    }
}

pub fn log_window_diagnostics(bar_win: &WebviewWindow, tag: &str) {
    let Some(hwnd) = hwnd_of(bar_win) else {
        return;
    };
    unsafe {
        let vis = IsWindowVisible(hwnd).as_bool();
        let mut rc = RECT::default();
        let _ = GetWindowRect(hwnd, &mut rc);
        let mut crc = RECT::default();
        let _ = GetClientRect(hwnd, &mut crc);
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let scale = dpi_scale_for_hwnd(hwnd);

        let above_pt = POINT {
            x: (rc.left + rc.right) / 2,
            y: rc.top - 10,
        };
        let corner_out_pt = POINT {
            x: rc.left + 2,
            y: rc.top + 2,
        };
        let center_pt = POINT {
            x: (rc.left + rc.right) / 2,
            y: (rc.top + rc.bottom) / 2,
        };

        let above_own = is_point_on_bar_window(above_pt, hwnd);
        let corner_own = is_point_on_bar_window(corner_out_pt, hwnd);
        let center_own = is_point_on_bar_window(center_pt, hwnd);

        let own_pid = std::process::id();
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );

        log::info!(
            "[DEV-DUMP:{tag}] visible={vis} scale={scale:.2} style=0x{style:08x} ex=0x{ex_style:08x} rect=({},{})..({},{}) size={}x{} client={}x{} own_pid={own_pid} hit_above_own={above_own} hit_corner2_own={corner_own} hit_center_own={center_own}",
            rc.left,
            rc.top,
            rc.right,
            rc.bottom,
            rc.right - rc.left,
            rc.bottom - rc.top,
            crc.right - crc.left,
            crc.bottom - crc.top,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn taskbar(edge: TaskbarEdge, rect: (i32, i32, i32, i32)) -> TaskbarGeometry {
        let thickness = match edge {
            TaskbarEdge::Top | TaskbarEdge::Bottom => rect.3 - rect.1,
            TaskbarEdge::Left | TaskbarEdge::Right => rect.2 - rect.0,
            TaskbarEdge::Absent => 0,
        };
        TaskbarGeometry {
            edge,
            rect,
            thickness,
        }
    }

    #[test]
    fn classify_accepts_a_normal_bottom_taskbar() {
        let tb = classify_taskbar_rect((0, 0, 2560, 1440), (0, 1380, 2560, 1440));
        assert_eq!(tb.edge, TaskbarEdge::Bottom);
        assert_eq!(tb.thickness, 60);
    }

    #[test]
    fn classify_rejects_a_taskbar_describing_another_desktop() {
        // Taken from a live log line during a remote-desktop resolution transition: the monitor was
        // reported as 2560x1440 while the taskbar still spanned a 1920-wide desktop and sat 5px
        // above the reported bottom edge. The old fallback chain read that as a *left* taskbar
        // 1920px thick and produced work bounds of (1920,0,2560,1440) — a 640px sliver that made the
        // docked handle invisible and unclickable.
        let monitor = (0, 0, 2560, 1440);
        let bogus = (0, 1375, 1920, 1435);
        assert_eq!(classify_taskbar_rect(monitor, bogus).edge, TaskbarEdge::Absent);
        assert_eq!(
            work_bounds_from_taskbar(monitor, classify_taskbar_rect(monitor, bogus)),
            monitor,
            "an unusable taskbar must leave the full monitor usable, never a sliver"
        );
    }

    #[test]
    fn classify_rejects_a_band_thicker_than_half_the_screen() {
        let monitor = (0, 0, 1000, 800);
        // Flush to the bottom but 500px tall: not a taskbar, so it must not be subtracted.
        assert_eq!(
            classify_taskbar_rect(monitor, (0, 300, 1000, 800)).edge,
            TaskbarEdge::Absent
        );
    }

    #[test]
    fn work_bounds_exclude_the_real_taskbar_on_every_edge() {
        let monitor = (0, 0, 2560, 1440);

        // Bottom taskbar: usable area ends where the taskbar starts, not at monitor_bottom - a
        // constant. Same monitor, two different taskbar heights, no resolution involved.
        assert_eq!(
            work_bounds_from_taskbar(
                monitor,
                taskbar(TaskbarEdge::Bottom, (0, 1380, 2560, 1440))
            ),
            (0, 0, 2560, 1380)
        );
        assert_eq!(
            work_bounds_from_taskbar(
                monitor,
                taskbar(TaskbarEdge::Bottom, (0, 1320, 2560, 1440))
            ),
            (0, 0, 2560, 1320)
        );

        assert_eq!(
            work_bounds_from_taskbar(monitor, taskbar(TaskbarEdge::Top, (0, 0, 2560, 40))),
            (0, 40, 2560, 1440)
        );
        assert_eq!(
            work_bounds_from_taskbar(monitor, taskbar(TaskbarEdge::Left, (0, 0, 60, 1440))),
            (60, 0, 2560, 1440)
        );
        assert_eq!(
            work_bounds_from_taskbar(monitor, taskbar(TaskbarEdge::Right, (2500, 0, 2560, 1440))),
            (0, 0, 2500, 1440)
        );
    }

    #[test]
    fn work_bounds_ignore_taskbars_on_another_monitor() {
        // Taskbar lives on the primary display; the secondary one keeps its full height instead of
        // inheriting a seam that belongs to a different screen.
        let secondary = (-1920, 355, 0, 1435);
        assert_eq!(
            work_bounds_from_taskbar(secondary, TaskbarGeometry::absent()),
            secondary
        );
    }

    #[test]
    fn work_bounds_clamp_when_taskbar_rect_disagrees_with_monitor() {
        // A stale or bogus rect must never invert the usable area.
        let monitor = (0, 0, 1920, 1080);
        let below = work_bounds_from_taskbar(
            monitor,
            taskbar(TaskbarEdge::Bottom, (0, 5000, 1920, 5040)),
        );
        assert_eq!(below, (0, 0, 1920, 1080));
        let above = work_bounds_from_taskbar(
            monitor,
            taskbar(TaskbarEdge::Top, (0, -4000, 1920, -3960)),
        );
        assert_eq!(above, (0, 0, 1920, 1080));
    }

    #[test]
    fn bottom_anchor_math_centers_horizontally_and_respects_margin() {
        // 1920x1040 work area at 100% scale (1.0)
        let (x, y, w, h) = compute_bottom_anchored_rect((0, 0, 1920, 1040), 760, 56, 12, 1.0);
        assert_eq!(w, 760);
        assert_eq!(h, 56);
        assert_eq!(x, (1920 - 760) / 2);
        assert_eq!(y, 1040 - 12 - 56);

        // Growing upward keeps bottom edge fixed at 1028
        let (x2, y2, w2, h2) = compute_bottom_anchored_rect((0, 0, 1920, 1040), 760, 380, 12, 1.0);
        assert_eq!(x2, x);
        assert_eq!(w2, 760);
        assert_eq!(y2 + h2, y + h);
    }

    #[test]
    fn shape_scaling_at_125_percent_dpi() {
        let shape = ShapeRectDip {
            x: 0,
            y: 100,
            w: 760,
            h: 56,
            r: 24,
        };
        let (l, t, r, b, diam) = scale_shape_to_phys(&shape, 1.25);
        assert_eq!(l, 0);
        assert_eq!(t, 125);
        assert_eq!(r, 950);
        assert_eq!(b, 195);
        assert_eq!(diam, 60);
    }

    #[test]
    fn clean_bar_styles_strip_all_caption_and_border_bits() {
        let tao_default = WS_CAPTION.0 | WS_SYSMENU.0 | WS_THICKFRAME.0 | WS_CLIPSIBLINGS.0;
        let cleaned = clean_bar_style(tao_default);
        assert_eq!(cleaned & WS_CAPTION.0, 0);
        assert_eq!(cleaned & WS_SYSMENU.0, 0);
        assert_eq!(cleaned & WS_THICKFRAME.0, 0);
        assert_eq!(cleaned & WS_BORDER.0, 0);
        assert_eq!(cleaned & WS_DLGFRAME.0, 0);
        assert_ne!(cleaned & WS_POPUP.0, 0);

        let ex_cleaned = clean_bar_ex_style(
            WS_EX_APPWINDOW.0 | WS_EX_WINDOWEDGE.0 | WS_EX_DLGMODALFRAME.0,
            false,
        );
        assert_eq!(ex_cleaned & WS_EX_APPWINDOW.0, 0);
        assert_eq!(ex_cleaned & WS_EX_WINDOWEDGE.0, 0);
        assert_eq!(ex_cleaned & WS_EX_DLGMODALFRAME.0, 0);
        assert_eq!(ex_cleaned & WS_EX_NOACTIVATE.0, 0);
        assert_ne!(ex_cleaned & WS_EX_TOOLWINDOW.0, 0);
    }

    #[test]
    fn recognizes_chatterfly_and_ime_floating_helpers() {
        assert!(is_ime_or_voice_helper_identity("voiceinput.exe", "Chrome_WidgetWin_1"));
        assert!(is_ime_or_voice_helper_identity("ChatterflyCloud.exe", "SomeWnd"));
        assert!(is_ime_or_voice_helper_identity("TextInputHost.exe", "ApplicationFrameWindow"));
        assert!(is_ime_or_voice_helper_identity("unknown.exe", "MSCTFIME_Candidate"));
        assert!(!is_ime_or_voice_helper_identity("chrome.exe", "Chrome_WidgetWin_1"));
        assert!(!is_ime_or_voice_helper_identity("Antigravity.exe", "Chrome_WidgetWin_1"));
    }

    #[test]
    fn custom_anchor_keeps_bottom_edge_fixed_and_clamps_to_bounds() {
        let bounds = (0, 0, 1920, 1040);
        let (x1, y1) = compute_custom_anchored_rect(1200, 820, 760, 152, bounds);
        assert_eq!(x1, 1200 - 380);
        assert_eq!(y1 + 152, 820);

        // Expanding upward keeps bottom edge fixed at 820
        let (x2, y2) = compute_custom_anchored_rect(1200, 820, 760, 490, bounds);
        assert_eq!(x2, x1);
        assert_eq!(y2 + 490, 820);

        // Near top edge: clamps cleanly to y=0 without flying off-screen
        let (_x3, y3) = compute_custom_anchored_rect(1200, 300, 760, 490, bounds);
        assert_eq!(y3, 0);
    }

    #[test]
    fn shape_hit_test_rejects_transparent_upper_stage_and_accepts_composer_and_popup() {
        let shapes = vec![
            (0, 590, 812, 680), // bottom composer inside 680px stage
            (20, 260, 320, 582), // open popup above composer
        ];
        // Transparent click-through area above composer & outside popup -> outside!
        assert!(!point_hits_any_phys_rect(500, 120, &shapes));
        assert!(!point_hits_any_phys_rect(500, 400, &shapes));
        // Inside open popup -> inside!
        assert!(point_hits_any_phys_rect(150, 400, &shapes));
        // Inside bottom composer -> inside!
        assert!(point_hits_any_phys_rect(400, 640, &shapes));
    }

    #[test]
    fn docked_bar_rect_computes_all_four_edges_expanded_and_collapsed() {
        let work = (0, 0, 1920, 1040);
        let (stage_w, stage_h) = compute_constant_stage_phys(work, 1.0);
        assert_eq!(stage_w, BAR_STAGE_MAX_WIDTH_DIP);
        assert_eq!(stage_h, (1040.0 * SIDE_DOCK_HEIGHT_RATIO).round() as i32);

        // Bottom dock: constant 960dip stage flush at work_bottom
        let (bx, by, bw, bh) =
            compute_docked_bar_rect(DockEdge::Bottom, false, false, false, work, 760, 104, 1.0);
        assert_eq!((bw, bh), (stage_w, stage_h));
        assert_eq!(bx, (1920 - stage_w) / 2);
        assert_eq!(by + bh, 1040);

        let (bcx, bcy, bcw, bch) =
            compute_docked_bar_rect(DockEdge::Bottom, true, false, false, work, 760, 104, 1.0);
        assert_eq!((bcx, bcy, bcw, bch), (bx, by, bw, bh));

        // Top dock: constant stage flush at top; collapsed RGN is None idle / 9dip unread
        let (tx, ty, tw, th) =
            compute_docked_bar_rect(DockEdge::Top, false, false, false, work, 760, 104, 1.0);
        assert_eq!((tw, th), (stage_w, stage_h));
        assert_eq!(tx, (1920 - stage_w) / 2);
        assert_eq!(ty, 0);
        assert_eq!(compute_dock_collapsed_shape_phys(DockEdge::Top, false, tw, th, 1.0), None);
        assert_eq!(
            compute_dock_collapsed_shape_phys(DockEdge::Top, true, tw, th, 1.0).map(|s| (s.1, s.3)),
            Some((10, 10 + DOCK_PEEK_DIP))
        );

        // Left dock: constant stage flush at left; collapsed RGN is None idle / 9dip unread
        let (lx, ly, lw, lh) =
            compute_docked_bar_rect(DockEdge::Left, false, false, true, work, 760, 104, 1.0);
        assert_eq!((lw, lh), (stage_w, stage_h));
        assert_eq!(lx, 0);
        assert_eq!(ly, (1040 - stage_h) / 2);
        assert_eq!(compute_dock_collapsed_shape_phys(DockEdge::Left, false, lw, lh, 1.0), None);
        assert_eq!(
            compute_dock_collapsed_shape_phys(DockEdge::Left, true, lw, lh, 1.0).map(|s| s.2),
            Some(DOCK_PEEK_DIP)
        );

        // Right dock: constant stage flush at right; collapsed RGN is None idle / 9dip unread
        let (rx, ry, rw, rh) =
            compute_docked_bar_rect(DockEdge::Right, false, false, true, work, 760, 104, 1.0);
        assert_eq!((rw, rh), (stage_w, stage_h));
        assert_eq!(rx + rw, 1920);
        assert_eq!(ry, ly);
        assert_eq!(compute_dock_collapsed_shape_phys(DockEdge::Right, false, rw, rh, 1.0), None);
        assert_eq!(
            compute_dock_collapsed_shape_phys(DockEdge::Right, true, rw, rh, 1.0).map(|s| (s.0, s.2)),
            Some((rw - DOCK_PEEK_DIP, rw))
        );
        // Bottom collapsed RGN is centered handle pill
        assert!(compute_dock_collapsed_shape_phys(DockEdge::Bottom, false, bw, bh, 1.0).is_some());
    }

    #[test]
    fn edge_snap_detection_and_inward_pull_undock_thresholds() {
        let work = (0, 0, 1920, 1040);
        assert_eq!(detect_snap_edge_for_cursor(POINT { x: 10, y: 500 }, work, true), DockEdge::Left);
        assert_eq!(detect_snap_edge_for_cursor(POINT { x: 1910, y: 500 }, work, true), DockEdge::Right);
        assert_eq!(detect_snap_edge_for_cursor(POINT { x: 960, y: 12 }, work, true), DockEdge::Top);
        assert_eq!(detect_snap_edge_for_cursor(POINT { x: 960, y: 1030 }, work, true), DockEdge::Bottom);
        assert_eq!(detect_snap_edge_for_cursor(POINT { x: 960, y: 520 }, work, true), DockEdge::None);
        assert_eq!(detect_snap_edge_for_cursor(POINT { x: 10, y: 500 }, work, false), DockEdge::None);

        // Both Horizontal and Vertical bars can snap to ALL 4 edges; Left/Right auto-switches
        // horizontal bars to vertical in apply_dock_edge_inner (#2).
        assert_eq!(detect_snap_edge_for_cursor_oriented(POINT { x: 10, y: 500 }, work, true, false), DockEdge::Left);
        assert_eq!(detect_snap_edge_for_cursor_oriented(POINT { x: 1910, y: 500 }, work, true, false), DockEdge::Right);
        assert_eq!(detect_snap_edge_for_cursor_oriented(POINT { x: 960, y: 12 }, work, true, false), DockEdge::Top);
        assert_eq!(detect_snap_edge_for_cursor_oriented(POINT { x: 960, y: 1030 }, work, true, false), DockEdge::Bottom);
        assert_eq!(detect_snap_edge_for_cursor_oriented(POINT { x: 10, y: 500 }, work, true, true), DockEdge::Left);
        assert_eq!(detect_snap_edge_for_cursor_oriented(POINT { x: 1910, y: 500 }, work, true, true), DockEdge::Right);
        assert_eq!(detect_snap_edge_for_cursor_oriented(POINT { x: 960, y: 12 }, work, true, true), DockEdge::Top);
        assert_eq!(detect_snap_edge_for_cursor_oriented(POINT { x: 960, y: 1030 }, work, true, true), DockEdge::Bottom);

        // Inward pull >= 50px undocks; small jitter stays docked
        assert!(!should_undock_on_inward_pull(DockEdge::Left, POINT { x: 10, y: 500 }, POINT { x: 40, y: 500 }));
        assert!(should_undock_on_inward_pull(DockEdge::Left, POINT { x: 10, y: 500 }, POINT { x: 65, y: 500 }));
        assert!(!should_undock_on_inward_pull(DockEdge::Right, POINT { x: 1910, y: 500 }, POINT { x: 1880, y: 500 }));
        assert!(should_undock_on_inward_pull(DockEdge::Right, POINT { x: 1910, y: 500 }, POINT { x: 1850, y: 500 }));
        assert!(!should_undock_on_inward_pull(DockEdge::Top, POINT { x: 960, y: 10 }, POINT { x: 960, y: 40 }));
        assert!(should_undock_on_inward_pull(DockEdge::Top, POINT { x: 960, y: 10 }, POINT { x: 960, y: 70 }));
        assert!(!should_undock_on_inward_pull(DockEdge::Bottom, POINT { x: 960, y: 1030 }, POINT { x: 960, y: 1000 }));
        assert!(should_undock_on_inward_pull(DockEdge::Bottom, POINT { x: 960, y: 1030 }, POINT { x: 960, y: 960 }));
    }

    #[test]
    fn taskbar_insets_dip_maps_only_to_matching_edge() {
        let bottom = TaskbarGeometry {
            edge: TaskbarEdge::Bottom,
            rect: (0, 1380, 2560, 1440),
            thickness: 60,
        };
        assert_eq!(compute_taskbar_insets_dip(bottom, 1.25), (0, 48, 0, 0));

        // A Left/Right/Top taskbar must NEVER pollute `taskbar_height_dip` (bottom inset).
        let left = TaskbarGeometry {
            edge: TaskbarEdge::Left,
            rect: (0, 0, 72, 1440),
            thickness: 72,
        };
        assert_eq!(compute_taskbar_insets_dip(left, 1.5), (0, 0, 48, 0));

        let top = TaskbarGeometry {
            edge: TaskbarEdge::Top,
            rect: (0, 0, 1920, 48),
            thickness: 48,
        };
        assert_eq!(compute_taskbar_insets_dip(top, 1.0), (48, 0, 0, 0));

        assert_eq!(
            compute_taskbar_insets_dip(TaskbarGeometry::absent(), 1.25),
            (0, 0, 0, 0)
        );
    }

    #[test]
    fn zorder_fullscreen_occlusion_respects_taskbar_and_d3d_state() {
        assert!(is_taskbar_occluded_in_zorder(
            &[ZOrderWindowKind::FullscreenCandidate, ZOrderWindowKind::Taskbar],
            false,
        ));
        // Win key / Start menu brings Taskbar above fullscreen game -> must restore taskbar clearance
        assert!(!is_taskbar_occluded_in_zorder(
            &[ZOrderWindowKind::Taskbar, ZOrderWindowKind::FullscreenCandidate],
            true,
        ));
        assert!(!is_taskbar_occluded_in_zorder(
            &[ZOrderWindowKind::Other, ZOrderWindowKind::Taskbar],
            false,
        ));
        // Taskbar-less secondary monitor with fullscreen window or exclusive D3D fullscreen
        assert!(is_taskbar_occluded_in_zorder(
            &[ZOrderWindowKind::FullscreenCandidate],
            false,
        ));
        assert!(is_taskbar_occluded_in_zorder(&[], true));
        assert!(!is_taskbar_occluded_in_zorder(&[], false));
    }

    #[test]
    fn effective_taskbar_collapses_on_fullscreen_occlusion_or_auto_hide() {
        for raw in [
            TaskbarGeometry {
                edge: TaskbarEdge::Bottom,
                rect: (0, 1380, 2560, 1440),
                thickness: 60,
            },
            TaskbarGeometry {
                edge: TaskbarEdge::Top,
                rect: (0, 0, 1920, 48),
                thickness: 48,
            },
            TaskbarGeometry {
                edge: TaskbarEdge::Left,
                rect: (0, 0, 72, 1080),
                thickness: 72,
            },
            TaskbarGeometry {
                edge: TaskbarEdge::Right,
                rect: (1848, 0, 1920, 1080),
                thickness: 72,
            },
        ] {
            let normal = resolve_effective_taskbar(raw, false, false);
            assert_eq!(normal.edge, raw.edge);
            assert_eq!(normal.thickness, raw.thickness);

            let auto_hidden = resolve_effective_taskbar(raw, true, false);
            assert_eq!(auto_hidden.edge, TaskbarEdge::Absent);
            assert_eq!(compute_taskbar_insets_dip(auto_hidden, 1.0), (0, 0, 0, 0));

            let occluded = resolve_effective_taskbar(raw, false, true);
            assert_eq!(occluded.edge, TaskbarEdge::Absent);
            assert_eq!(compute_taskbar_insets_dip(occluded, 1.25), (0, 0, 0, 0));
        }
    }

    #[test]
    fn stage_ex_style_and_visible_guard_never_clobber_full_stage_visibility() {
        let base_ex = WS_EX_TOOLWINDOW.0 | WS_EX_TOPMOST.0;
        let ignored = compute_stage_ex_style_for_ignore(base_ex, true);
        assert_ne!(ignored & WS_EX_TRANSPARENT.0, 0);
        assert_ne!(ignored & WS_EX_LAYERED.0, 0);

        let interactive = compute_stage_ex_style_for_ignore(ignored, false);
        assert_eq!(interactive & WS_EX_TRANSPARENT.0, 0);
        assert_ne!(interactive & WS_EX_LAYERED.0, 0);
        assert_ne!(interactive & WS_EX_TOOLWINDOW.0, 0);

        // Regression guard for v0.12.6 108ms blink: if tao tries to write GWL_STYLE without WS_VISIBLE
        // while full-stage HWND was already visible, subclass preserves WS_VISIBLE.
        let old_style = WS_POPUP.0 | WS_VISIBLE.0;
        let tao_attempt = WS_CAPTION.0 | WS_SYSMENU.0; // missing WS_VISIBLE
        let preserved = clean_full_stage_style_preserving_visible(old_style, tao_attempt, true);
        assert_ne!(preserved & WS_VISIBLE.0, 0);
        assert_eq!(preserved & WS_CAPTION.0, 0);

        // Regression guard: overlay must NEVER add WS_EX_LAYERED before ShowWindow
        // (doing so leaves GetLayeredWindowAttributes == FALSE -> 0% opacity in DWM),
        // and MUST lock WS_EX_LAYERED | WS_EX_TRANSPARENT once layered_ready is true.
        let pre_show = clean_overlay_ex_style_for_phase(
            WS_EX_TOPMOST.0 | WS_EX_LAYERED.0,
            false,
        );
        assert_eq!(pre_show & WS_EX_LAYERED.0, 0);
        assert_ne!(pre_show & WS_EX_NOACTIVATE.0, 0);
        let post_show = clean_overlay_ex_style_for_phase(pre_show, true);
        assert_ne!(post_show & WS_EX_LAYERED.0, 0);
        assert_ne!(post_show & WS_EX_TRANSPARENT.0, 0);
    }

    #[test]
    fn hit_rects_union_and_margin_containment() {
        let rects = vec![
            HitRectDip { x: 1520, y: 120, w: 388, h: 720 },
            HitRectDip { x: 1520, y: 94, w: 388, h: 32 },
            HitRectDip { x: 1902, y: 360, w: 18, h: 280 },
        ];
        let union = compute_hit_rects_union_dip(&rects).expect("union bbox");
        assert_eq!(
            union,
            HitRectDip {
                x: 1520,
                y: 94,
                w: 400,
                h: 746,
            }
        );
        // Overshooting top drag handle by 18dip stays within 24dip margin
        assert!(is_dip_point_in_rect_with_margin(1700, 76, union, STAGE_UNION_LEAVE_MARGIN_DIP));
        // Moving far left onto desktop exits union + 24dip margin
        assert!(!is_dip_point_in_rect_with_margin(1480, 300, union, STAGE_UNION_LEAVE_MARGIN_DIP));
        assert_eq!(compute_hit_rects_union_dip(&[]), None);
    }

    #[test]
    fn stage_poller_leave_tracker_requires_continuous_outside_and_resets_on_reentry() {
        let mut tracker = StagePollerLeaveTracker::new();
        // Enter union
        assert_eq!(
            tracker.step(true, false, 1000, STAGE_CURSOR_LEAVE_CONFIRM_MS),
            StageLeaveEvent::None
        );
        // Brief 120ms exit (fast mouse sweep) must NOT emit CursorLeft
        assert_eq!(
            tracker.step(false, false, 1016, STAGE_CURSOR_LEAVE_CONFIRM_MS),
            StageLeaveEvent::None
        );
        assert_eq!(
            tracker.step(false, false, 1136, STAGE_CURSOR_LEAVE_CONFIRM_MS),
            StageLeaveEvent::None
        );
        // Re-entering resets the outside timer cleanly
        assert_eq!(
            tracker.step(true, false, 1152, STAGE_CURSOR_LEAVE_CONFIRM_MS),
            StageLeaveEvent::None
        );
        // Continuous outside >= 260ms emits CursorLeft once
        assert_eq!(
            tracker.step(false, false, 1200, STAGE_CURSOR_LEAVE_CONFIRM_MS),
            StageLeaveEvent::None
        );
        assert_eq!(
            tracker.step(false, false, 1440, STAGE_CURSOR_LEAVE_CONFIRM_MS),
            StageLeaveEvent::None
        );
        assert_eq!(
            tracker.step(false, false, 1460, STAGE_CURSOR_LEAVE_CONFIRM_MS),
            StageLeaveEvent::CursorLeft { outside_ms: 260 }
        );
        // Subsequent ticks while still outside do not spam CursorLeft
        assert_eq!(
            tracker.step(false, false, 1600, STAGE_CURSOR_LEAVE_CONFIRM_MS),
            StageLeaveEvent::None
        );
        // Re-entering after CursorLeft emits CursorEntered so frontend cancels any fallback timer
        assert_eq!(
            tracker.step(true, false, 1650, STAGE_CURSOR_LEAVE_CONFIRM_MS),
            StageLeaveEvent::CursorEntered
        );
    }

    #[test]
    fn temporary_capture_exclusion_only_toggles_when_not_already_excluded() {
        assert!(!resolve_effective_bar_capture_exclusion(false, 0, 0));
        assert!(resolve_effective_bar_capture_exclusion(true, 0, 0));
        assert!(resolve_effective_bar_capture_exclusion(false, 1, 0));
        assert!(resolve_effective_bar_capture_exclusion(true, 1, 0));
        assert!(!resolve_effective_bar_capture_exclusion(true, 1, 1));
    }

    #[test]
    fn native_modal_suppress_topmost_toggles_cleanly() {
        set_native_modal_suppress_topmost(false);
        assert!(!is_native_modal_suppress_topmost());
        set_native_modal_suppress_topmost(true);
        assert!(is_native_modal_suppress_topmost());
        set_native_modal_suppress_topmost(false);
        assert!(!is_native_modal_suppress_topmost());
    }

    #[test]
    fn stage_backdrop_refresh_tracker_streams_30fps_during_drag_and_settles_to_idle() {
        let mut t = StageBackdropRefreshTracker::new();
        let sig_a = DesktopBackgroundSignature { fg_hwnd: 100, fg_rect: (100, 100, 900, 700), fg_title_hash: 111, behind_hwnd: 100 };
        assert_eq!(t.step(1000, true, false, sig_a.clone(), false), BackdropRefreshAction::None);
        let sig_d1 = DesktopBackgroundSignature { fg_rect: (120, 100, 920, 700), ..sig_a.clone() };
        assert_eq!(t.step(1100, true, false, sig_d1.clone(), true), BackdropRefreshAction::CaptureLive);
        assert!(t.is_live_motion(1100));
        assert_eq!(t.step(1116, true, false, sig_d1.clone(), true), BackdropRefreshAction::None);
        let sig_d2 = DesktopBackgroundSignature { fg_rect: (145, 100, 945, 700), ..sig_a.clone() };
        assert_eq!(t.step(1134, true, false, sig_d2.clone(), true), BackdropRefreshAction::CaptureLive);
        assert_eq!(t.step(1170, true, false, sig_d2.clone(), false), BackdropRefreshAction::CaptureLive);
        assert_eq!(t.step(1450, true, false, sig_d2.clone(), false), BackdropRefreshAction::CaptureSettle);
        assert!(!t.is_live_motion(1450));
        assert_eq!(t.step(1600, true, false, sig_d2, false), BackdropRefreshAction::None);
        let sig_b = DesktopBackgroundSignature { fg_hwnd: 200, fg_rect: (0, 0, 1920, 1080), fg_title_hash: 222, behind_hwnd: 200 };
        assert_eq!(t.step(2000, true, false, sig_b.clone(), false), BackdropRefreshAction::None);
        assert_eq!(t.step(2030, true, false, sig_b.clone(), false), BackdropRefreshAction::CaptureLive);
        assert_eq!(t.step(2270, true, false, sig_b, false), BackdropRefreshAction::CaptureSettle);
    }

    #[test]
    fn compute_roi_pixel_bounds_maps_bar_union_into_downscaled_surface() {
        let u = Some(HitRectDip { x: 640, y: 980, w: 740, h: 168 });
        let (x0, y0, x1, y1) = compute_roi_pixel_bounds(u, 2048, 1152, 480, 270);
        assert!(x0 > 130 && x1 < 350 && x1 > x0);
        assert!(y0 > 210 && y1 <= 270 && y1 > y0);
        assert_eq!(compute_roi_pixel_bounds(None, 2048, 1152, 480, 270), (0, 0, 480, 270));
    }

    #[test]
    fn overlay_relocate_detects_cross_monitor_dpi_and_rect_drift() {
        let primary = MonitorSpace {
            index: 0,
            is_primary: true,
            origin_x: 0,
            origin_y: 0,
            width_px: 1920,
            height_px: 1080,
            dpi_scale: 1.0,
        };
        let left_hidpi = MonitorSpace {
            index: 1,
            is_primary: false,
            origin_x: -2560,
            origin_y: 0,
            width_px: 2560,
            height_px: 1440,
            dpi_scale: 1.5,
        };

        // Same monitor + matching physical HWND rect -> no relocation needed
        assert!(!should_relocate_overlay(
            Some(&primary),
            Some((0, 0, 1920, 1080)),
            &primary,
        ));
        // Crossing to left secondary HiDPI monitor -> must relocate
        assert!(should_relocate_overlay(
            Some(&primary),
            Some((0, 0, 1920, 1080)),
            &left_hidpi,
        ));
        // Same monitor origin/size but DPI changed dynamically (1.0 -> 1.5) -> must relocate/refresh
        let primary_scaled = MonitorSpace { dpi_scale: 1.5, ..primary };
        assert!(should_relocate_overlay(
            Some(&primary),
            Some((0, 0, 1920, 1080)),
            &primary_scaled,
        ));
        // Cached matches target, but OS HWND rect drifted -> must relocate
        assert!(should_relocate_overlay(
            Some(&left_hidpi),
            Some((0, 0, 1920, 1080)),
            &left_hidpi,
        ));
        // Uninitialized cache -> must relocate
        assert!(should_relocate_overlay(None, None, &primary));
    }

    #[test]
    fn overlay_relocate_payload_carries_monitor_rect_and_effective_scale() {
        let mon = MonitorSpace {
            index: 1,
            is_primary: false,
            origin_x: -3840,
            origin_y: -120,
            width_px: 3840,
            height_px: 2160,
            dpi_scale: 2.0,
        };
        let payload = build_overlay_relocate_payload(&mon, (-1920, 960));
        assert_eq!(payload["monitorRect"]["x"], -3840);
        assert_eq!(payload["monitorRect"]["y"], -120);
        assert_eq!(payload["monitorRect"]["w"], 3840);
        assert_eq!(payload["monitorRect"]["h"], 2160);
        assert_eq!(payload["scale"], 2.0);
        assert_eq!(payload["effectiveScale"], 2.0);
        assert_eq!(payload["monitorIndex"], 1);
        assert_eq!(payload["cursor"]["x"], -1920);
        assert_eq!(payload["cursor"]["y"], 960);
    }

    #[test]
    fn compute_stage_capture_rect_phys_crops_tightly_with_dpi_padding_and_clamping() {
        let win_rc = RECT {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1440,
        };
        // Bottom-center 7-column panel + floating bar in DIP on 2560x1440 @ 1.25x (2048x1152 DIP)
        let union = HitRectDip {
            x: 564,
            y: 650,
            w: 920,
            h: 460,
        };
        let crop = compute_stage_capture_rect_phys(
            win_rc,
            union,
            1.25,
            35,
            win_rc,
            Some((980, 841)),
        )
        .expect("visible stage union must produce tight physical crop");

        // 564*1.25 - 35 = 670, 650*1.25 - 35 = 777
        // (564+920)*1.25 + 35 = 1890, (650+460)*1.25 + 35 = 1423
        assert_eq!(crop.x, 670);
        assert_eq!(crop.y, 777);
        assert_eq!(crop.w, 1220);
        assert_eq!(crop.h, 646);
        assert!(crop.w < 2560 && crop.h < 1440);

        // Secondary left monitor with negative origin + edge clamping
        let left_mon = RECT {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1080,
        };
        let edge_union = HitRectDip {
            x: 0,
            y: 1000,
            w: 400,
            h: 80,
        };
        let clamped = compute_stage_capture_rect_phys(
            left_mon,
            edge_union,
            1.0,
            32,
            left_mon,
            Some((-1450, 1020)),
        )
        .expect("edge union should clamp cleanly inside monitor bounds");
        assert_eq!(clamped.x, -1920);
        assert_eq!(clamped.y, 968);
        assert_eq!(clamped.x + clamped.w, -1418); // expanded to cover ensure_point (-1450 + 32)
        assert_eq!(clamped.y + clamped.h, 1080);

        // Empty hit union must return None so caller falls back safely
        assert_eq!(
            compute_stage_capture_rect_phys(
                win_rc,
                HitRectDip {
                    x: 100,
                    y: 100,
                    w: 0,
                    h: 50,
                },
                1.25,
                28,
                win_rc,
                None,
            ),
            None
        );
    }

    #[test]
    fn bar_capture_exclusion_state_machine_respects_relax_temp_and_user_hide() {
        assert!(!resolve_effective_bar_capture_exclusion(false, 0, 0));
        assert!(resolve_effective_bar_capture_exclusion(true, 0, 0));
        assert!(resolve_effective_bar_capture_exclusion(false, 1, 0));
        assert!(!resolve_effective_bar_capture_exclusion(true, 1, 1));
        assert!(!resolve_effective_bar_capture_exclusion(true, 0, 1));
    }
}
