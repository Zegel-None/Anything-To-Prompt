use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use tauri::AppHandle;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, GetWindowRect, IsIconic, IsWindow, IsWindowVisible,
    SetWindowPos, TranslateMessage, EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE,
    EVENT_OBJECT_LOCATIONCHANGE, EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MOVESIZEEND,
    HWND_TOPMOST, MSG, OBJID_WINDOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, WINEVENT_OUTOFCONTEXT,
    WINEVENT_SKIPOWNPROCESS,
};

pub const STRIP_BASE_HEIGHT_DIP: i32 = 38;
pub const STRIP_BASE_WIDTH_DIP: i32 = 640;
pub const STRIP_GAP_DIP: i32 = 4;

static TRACKER_STARTED: OnceLock<()> = OnceLock::new();
static TRACKER_APP: OnceLock<Mutex<Option<AppHandle>>> = OnceLock::new();
static TRACKED_HOST_HWND: AtomicU64 = AtomicU64::new(0);
static STRIP_HWND_RAW: AtomicU64 = AtomicU64::new(0);
static TRACKING_ACTIVE: AtomicBool = AtomicBool::new(false);
static STRIP_EXPANDED: AtomicBool = AtomicBool::new(false);
static STRIP_EXPANDED_HEIGHT_DIP: AtomicI32 = AtomicI32::new(420);
static STRIP_DRAGGING: AtomicBool = AtomicBool::new(false);

pub fn set_strip_dragging(dragging: bool) {
    STRIP_DRAGGING.store(dragging, Ordering::Release);
}

pub fn set_strip_expanded(expanded: bool, height_dip: i32) {
    STRIP_EXPANDED.store(expanded, Ordering::Release);
    STRIP_EXPANDED_HEIGHT_DIP.store(height_dip.clamp(160, 620), Ordering::Release);
}

pub fn get_strip_dimensions_dip() -> (i32, i32) {
    if STRIP_EXPANDED.load(Ordering::Acquire) {
        (
            STRIP_BASE_WIDTH_DIP,
            STRIP_EXPANDED_HEIGHT_DIP.load(Ordering::Acquire),
        )
    } else {
        (STRIP_BASE_WIDTH_DIP, STRIP_BASE_HEIGHT_DIP)
    }
}

pub fn start_tracker(app: AppHandle, strip_hwnd: HWND) {
    STRIP_HWND_RAW.store(strip_hwnd.0 as usize as u64, Ordering::Release);
    let slot = TRACKER_APP.get_or_init(|| Mutex::new(None));
    if let Ok(mut g) = slot.lock() {
        *g = Some(app);
    }
    TRACKER_STARTED.get_or_init(|| {
        std::thread::Builder::new()
            .name("atp-win-tracker".to_string())
            .spawn(move || unsafe {
                let hook_loc: HWINEVENTHOOK = SetWinEventHook(
                    EVENT_OBJECT_LOCATIONCHANGE,
                    EVENT_OBJECT_LOCATIONCHANGE,
                    None,
                    Some(win_event_proc),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                );
                let hook_move_end: HWINEVENTHOOK = SetWinEventHook(
                    EVENT_SYSTEM_MOVESIZEEND,
                    EVENT_SYSTEM_MOVESIZEEND,
                    None,
                    Some(win_event_proc),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                );
                let hook_min: HWINEVENTHOOK = SetWinEventHook(
                    EVENT_SYSTEM_MINIMIZESTART,
                    EVENT_SYSTEM_MINIMIZESTART,
                    None,
                    Some(win_event_proc),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                );
                let hook_life: HWINEVENTHOOK = SetWinEventHook(
                    EVENT_OBJECT_DESTROY,
                    EVENT_OBJECT_HIDE,
                    None,
                    Some(win_event_proc),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                );
                // Also track our own process (for dsh-native window movement!)
                let own_pid = std::process::id();
                let hook_own_loc: HWINEVENTHOOK = SetWinEventHook(
                    EVENT_OBJECT_LOCATIONCHANGE,
                    EVENT_OBJECT_LOCATIONCHANGE,
                    None,
                    Some(win_event_proc),
                    own_pid,
                    0,
                    WINEVENT_OUTOFCONTEXT,
                );
                let hook_own_move: HWINEVENTHOOK = SetWinEventHook(
                    EVENT_SYSTEM_MOVESIZEEND,
                    EVENT_SYSTEM_MOVESIZEEND,
                    None,
                    Some(win_event_proc),
                    own_pid,
                    0,
                    WINEVENT_OUTOFCONTEXT,
                );

                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }

                for h in [
                    hook_loc,
                    hook_move_end,
                    hook_min,
                    hook_life,
                    hook_own_loc,
                    hook_own_move,
                ] {
                    if !h.is_invalid() {
                        let _ = UnhookWinEvent(h);
                    }
                }
            })
            .ok();
    });
}

pub fn set_tracked_host(host_hwnd: Option<HWND>) {
    match host_hwnd {
        Some(h) if !h.0.is_null() => {
            TRACKED_HOST_HWND.store(h.0 as usize as u64, Ordering::Release);
            TRACKING_ACTIVE.store(true, Ordering::Release);
        }
        _ => {
            TRACKING_ACTIVE.store(false, Ordering::Release);
            TRACKED_HOST_HWND.store(0, Ordering::Release);
        }
    }
}

/// Reads the visual frame rectangle of `hwnd` (preferring DWM extended frame bounds so the strip
/// aligns cleanly with Windows 11's shadowless border).
pub fn query_visual_window_rect(hwnd: HWND) -> Option<RECT> {
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            return None;
        }
        let mut rc = RECT::default();
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut rc as *mut RECT as *mut _,
            std::mem::size_of::<RECT>() as u32,
        )
        .is_ok()
            && rc.right > rc.left
            && rc.bottom > rc.top
        {
            return Some(rc);
        }
        if GetWindowRect(hwnd, &mut rc).is_ok() && rc.right > rc.left && rc.bottom > rc.top {
            return Some(rc);
        }
        None
    }
}

/// Repositions the transparent Control Strip directly above `host_hwnd`'s top edge.
pub fn sync_strip_to_host(strip_hwnd: HWND, host_hwnd: HWND) {
    if strip_hwnd.0.is_null() || host_hwnd.0.is_null() {
        return;
    }
    let Some(host_rc) = query_visual_window_rect(host_hwnd) else {
        return;
    };
    let scale = crate::window::dpi_scale_for_hwnd(strip_hwnd);
    let (w_dip, h_dip) = get_strip_dimensions_dip();
    let base_h_phys = ((STRIP_BASE_HEIGHT_DIP as f64) * scale).round() as i32;
    let gap_phys = ((STRIP_GAP_DIP as f64) * scale).round() as i32;
    let strip_w_phys = (((w_dip as f64) * scale).round() as i32).min((host_rc.right - host_rc.left).max(460));
    let strip_h_phys = ((h_dip as f64) * scale).round() as i32;

    let work = unsafe {
        let hmon = MonitorFromWindow(host_hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            mi.rcWork
        } else {
            RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1032,
            }
        }
    };

    let host_w = (host_rc.right - host_rc.left).max(1);
    let desired_x = host_rc.left + (host_w - strip_w_phys) / 2;
    let x = desired_x.clamp(work.left + 4, (work.right - strip_w_phys - 4).max(work.left + 4));
    let y = (host_rc.top - base_h_phys - gap_phys).clamp(work.top + 2, (work.bottom - base_h_phys).max(work.top + 2));

    unsafe {
        let _ = SetWindowPos(
            strip_hwnd,
            Some(HWND_TOPMOST),
            x,
            y,
            strip_w_phys,
            strip_h_phys,
            SWP_NOACTIVATE,
        );
    }
}

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    _id_child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    if !TRACKING_ACTIVE.load(Ordering::Acquire) || id_object != OBJID_WINDOW.0 {
        return;
    }
    let tracked = TRACKED_HOST_HWND.load(Ordering::Acquire);
    if tracked == 0 || (hwnd.0 as usize as u64) != tracked {
        return;
    }
    if STRIP_DRAGGING.load(Ordering::Acquire) {
        return;
    }

    let strip_raw = STRIP_HWND_RAW.load(Ordering::Acquire);
    if strip_raw == 0 {
        return;
    }
    let strip_hwnd = HWND(strip_raw as usize as *mut std::ffi::c_void);

    match event {
        EVENT_OBJECT_LOCATIONCHANGE => {
            if IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() {
                sync_strip_to_host(strip_hwnd, hwnd);
            }
        }
        EVENT_SYSTEM_MOVESIZEEND => {
            if IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() {
                sync_strip_to_host(strip_hwnd, hwnd);
                if let Some(app) = TRACKER_APP
                    .get()
                    .and_then(|m| m.lock().ok().and_then(|g| g.clone()))
                {
                    let hwnd_raw = hwnd.0 as isize;
                    std::thread::spawn(move || {
                        crate::orchestrator::on_hosted_window_user_moved(&app, hwnd_raw);
                    });
                }
            }
        }
        EVENT_OBJECT_DESTROY | EVENT_OBJECT_HIDE | EVENT_SYSTEM_MINIMIZESTART => {
            // Re-check outside lock via orchestrator thread so intentional hide/switch doesn't race
            if let Some(app) = TRACKER_APP
                .get()
                .and_then(|m| m.lock().ok().and_then(|g| g.clone()))
            {
                let hwnd_raw = hwnd.0 as isize;
                let destroyed = event == EVENT_OBJECT_DESTROY;
                std::thread::spawn(move || {
                    crate::orchestrator::on_tracked_host_vanished(&app, hwnd_raw, destroyed);
                });
            }
        }
        _ => {}
    }
}

pub fn raise_strip_topmost(strip_hwnd: HWND) {
    if strip_hwnd.0.is_null() {
        return;
    }
    unsafe {
        let _ = SetWindowPos(
            strip_hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}
