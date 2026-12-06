//! Frozen-frame popup capture & cached control hit-test session (P1-3).
//!
//! When pressing the pick shortcut over a transient menu/dropdown/tooltip (`#32768`,
//! `tooltips_class32`, `ComboLBox`, `PopupHost`, owned floating Electron/Chrome popups, etc.),
//! captures the monitor pixels IMMEDIATELY before showing the pick overlay so clicking the popup
//! still picks & screenshots it faithfully even if Windows auto-dismisses the transient popup.
//!
//! Strictly honors the `AGENTS.md` R1 zero-UIA invariant (`is_uia_forbidden_for_hwnd` /
//! `is_uia_forbidden_for_pid`) before touching any UIA/COM API.

use crate::captures::{self, RawScreenCapture, ScreenRect};
use crate::pick::uia_fast::{self, UiaBudget};
use crate::win32_util::window_title_text;
use base64::Engine as _;
use image::codecs::jpeg::JpegEncoder;
use image::ColorType;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetClassNameW, GetWindow, GetWindowLongPtrW, GetWindowRect,
    GetWindowThreadProcessId, WindowFromPoint, GA_ROOT, GWL_EXSTYLE, GWL_STYLE, GW_OWNER,
    WS_EX_TOPMOST, WS_POPUP,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedFrozenControl {
    pub rect: ScreenRect,
    pub role: String,
    pub name: String,
    pub automation_id: String,
    pub class_name: String,
    pub hwnd: isize,
    pub pid: u32,
}

#[derive(Debug, Clone)]
pub struct FrozenPickSession {
    pub monitor_rect: ScreenRect,
    pub raw: RawScreenCapture,
    pub captured_at: Instant,
    pub is_transient_popup: bool,
    pub cached_controls: Vec<CachedFrozenControl>,
}

static FROZEN_SESSION: OnceLock<Mutex<Option<Arc<FrozenPickSession>>>> = OnceLock::new();

fn session_slot() -> &'static Mutex<Option<Arc<FrozenPickSession>>> {
    FROZEN_SESSION.get_or_init(|| Mutex::new(None))
}

pub fn begin_frozen_session(session: FrozenPickSession) -> Arc<FrozenPickSession> {
    let arc = Arc::new(session);
    if let Ok(mut slot) = session_slot().lock() {
        *slot = Some(Arc::clone(&arc));
    }
    arc
}

pub fn current_frozen_session() -> Option<Arc<FrozenPickSession>> {
    session_slot().lock().ok().and_then(|s| s.clone())
}

pub fn clear_frozen_session() {
    if let Ok(mut slot) = session_slot().lock() {
        *slot = None;
    }
}

/// Returns `true` when the window under cursor is a transient menu, tooltip, dropdown, or small
/// owned floating popup that would disappear as soon as focus changes or mouse clicks.
pub fn should_auto_freeze_window(
    class_name: &str,
    title: &str,
    win_rect: ScreenRect,
    monitor_rect: ScreenRect,
    has_owner: bool,
) -> bool {
    should_auto_freeze_window_with_style(
        class_name,
        title,
        win_rect,
        monitor_rect,
        has_owner,
        false,
    )
}

pub fn should_auto_freeze_window_with_style(
    class_name: &str,
    title: &str,
    win_rect: ScreenRect,
    monitor_rect: ScreenRect,
    has_owner: bool,
    is_topmost_popup: bool,
) -> bool {
    if win_rect.w <= 4 || win_rect.h <= 4 || monitor_rect.w <= 0 || monitor_rect.h <= 0 {
        return false;
    }
    let cls = class_name.trim().to_ascii_lowercase();
    if matches!(
        cls.as_str(),
        "#32768"
            | "tooltips_class32"
            | "combolbox"
            | "syslist"
            | "popuphost"
            | "xaml_windowedpopupclass"
            | "dropdown"
    ) {
        return true;
    }
    let win_area = i64::from(win_rect.w) * i64::from(win_rect.h);
    let mon_area = i64::from(monitor_rect.w) * i64::from(monitor_rect.h);
    let is_compact = win_area > 0 && win_area * 100 <= mon_area * 45;
    if !is_compact {
        return false;
    }
    if crate::pick::is_popup_window_class(&cls) {
        return true;
    }
    if has_owner || is_topmost_popup {
        let trimmed_title = title.trim();
        let generic_popup_title = matches!(
            trimmed_title.to_ascii_lowercase().as_str(),
            "panel" | "popup" | "dropdown" | "menu" | "contextmenu"
        );
        if trimmed_title.is_empty()
            || generic_popup_title
            || cls.starts_with("chrome_widgetwin")
            || cls.contains("netuihwnd")
            || ((cls.starts_with("wxwindow")
                || cls.starts_with("qt5qwindow")
                || cls.starts_with("qt6qwindow"))
                && win_area * 100 <= mon_area * 20)
        {
            return true;
        }
    }
    false
}

/// Finds the tightest positive-area cached control containing `(x, y)` (skipping huge backdrops).
pub fn hit_test_frozen_control(
    session: &FrozenPickSession,
    x: i32,
    y: i32,
) -> Option<&CachedFrozenControl> {
    let mon_area =
        i64::from(session.monitor_rect.w.max(1)) * i64::from(session.monitor_rect.h.max(1));
    let mut best: Option<(&CachedFrozenControl, i64)> = None;
    for ctrl in &session.cached_controls {
        if ctrl.rect.w <= 0 || ctrl.rect.h <= 0 {
            continue;
        }
        if x < ctrl.rect.x
            || y < ctrl.rect.y
            || x >= ctrl.rect.x.saturating_add(ctrl.rect.w)
            || y >= ctrl.rect.y.saturating_add(ctrl.rect.h)
        {
            continue;
        }
        let area = i64::from(ctrl.rect.w) * i64::from(ctrl.rect.h);
        if area * 100 > mon_area * 80 {
            continue;
        }
        if best.is_none_or(|(_, best_area)| area < best_area) {
            best = Some((ctrl, area));
        }
    }
    best.map(|(c, _)| c)
}

/// Encodes `raw.image` as a base64 JPEG data URL for overlay backdrop display.
pub fn encode_frozen_jpeg_data_url(raw: &RawScreenCapture, quality: u8) -> Option<String> {
    let w = raw.image.width();
    let h = raw.image.height();
    if w == 0 || h == 0 {
        return None;
    }
    let rgb = image::DynamicImage::ImageRgba8(raw.image.clone()).to_rgb8();
    let mut buf: Vec<u8> = Vec::with_capacity(((w * h) / 4).max(16 * 1024) as usize);
    let mut enc = JpegEncoder::new_with_quality(&mut buf, quality.clamp(35, 95));
    enc.encode(rgb.as_raw(), w, h, ColorType::Rgb8.into()).ok()?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&buf);
    Some(format!("data:image/jpeg;base64,{b64}"))
}

fn read_hwnd_class(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len > 0 {
        let slice = &buf[..(len as usize).min(buf.len())];
        let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
        String::from_utf16_lossy(&slice[..end])
    } else {
        String::new()
    }
}

fn read_hwnd_title(hwnd: HWND) -> String {
    window_title_text(hwnd)
}

fn read_hwnd_rect(hwnd: HWND) -> ScreenRect {
    let mut rc = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rc) }.is_ok() {
        ScreenRect {
            x: rc.left,
            y: rc.top,
            w: (rc.right - rc.left).max(0),
            h: (rc.bottom - rc.top).max(0),
        }
    } else {
        ScreenRect {
            x: 0,
            y: 0,
            w: 0,
            h: 0,
        }
    }
}

/// Inspects the window under `(cursor_x, cursor_y)` BEFORE the overlay appears and, when a
/// transient popup/menu is detected, captures a frozen monitor frame + optional UIA control seed.
pub fn capture_frozen_session_if_needed(
    cursor_x: i32,
    cursor_y: i32,
    monitor_rect: ScreenRect,
    auto_freeze_enabled: bool,
) -> Option<(Arc<FrozenPickSession>, Option<String>)> {
    clear_frozen_session();
    if !auto_freeze_enabled || monitor_rect.w <= 0 || monitor_rect.h <= 0 {
        return None;
    }

    let pt_hwnd = unsafe { WindowFromPoint(POINT { x: cursor_x, y: cursor_y }) };
    if pt_hwnd.0.is_null() {
        return None;
    }
    let root_hwnd = {
        let r = unsafe { GetAncestor(pt_hwnd, GA_ROOT) };
        if r.0.is_null() {
            pt_hwnd
        } else {
            r
        }
    };

    let pt_cls = read_hwnd_class(pt_hwnd);
    let root_cls = read_hwnd_class(root_hwnd);
    let title = read_hwnd_title(root_hwnd);
    let win_rect = read_hwnd_rect(root_hwnd);
    let has_owner = unsafe { GetWindow(root_hwnd, GW_OWNER) }
        .map(|h| !h.0.is_null())
        .unwrap_or(false);
    let is_topmost_popup = |hwnd: HWND| -> bool {
        let ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
        let st = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
        (ex & WS_EX_TOPMOST.0) != 0 && (st & WS_POPUP.0) != 0
    };

    let is_popup = should_auto_freeze_window_with_style(
        &pt_cls,
        &title,
        read_hwnd_rect(pt_hwnd),
        monitor_rect,
        has_owner,
        is_topmost_popup(pt_hwnd),
    ) || should_auto_freeze_window_with_style(
        &root_cls,
        &title,
        win_rect,
        monitor_rect,
        has_owner,
        is_topmost_popup(root_hwnd),
    );
    if !is_popup {
        return None;
    }

    let raw = captures::capture_screen_rect_rgba(
        monitor_rect.x,
        monitor_rect.y,
        monitor_rect.w,
        monitor_rect.h,
    )
    .ok()?;

    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(root_hwnd, Some(&mut pid));
    }

    let mut cached_controls = Vec::new();
    // Strictly preserve AGENTS.md R1 zero-UIA invariant for SolidWorks / Blender / Forbidden apps.
    if pid != 0
        && !uia_fast::is_uia_forbidden_for_hwnd(root_hwnd)
        && !uia_fast::is_uia_forbidden_for_pid(pid)
    {
        if let uia_fast::FastUiaOutcome::Hit(info) = uia_fast::inspect_point_cached_outcome(
            UiaBudget::Hover,
            root_hwnd,
            pid,
            cursor_x,
            cursor_y,
            false,
        ) {
            if info.rect.w > 0 && info.rect.h > 0 {
                cached_controls.push(CachedFrozenControl {
                    rect: info.rect,
                    role: info.control_type,
                    name: info.name,
                    automation_id: info.automation_id,
                    class_name: info.class_name,
                    hwnd: root_hwnd.0 as isize,
                    pid,
                });
            }
        }
    }

    let data_url = encode_frozen_jpeg_data_url(&raw, 82);
    let session = begin_frozen_session(FrozenPickSession {
        monitor_rect,
        raw,
        captured_at: Instant::now(),
        is_transient_popup: true,
        cached_controls,
    });
    Some((session, data_url))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    #[test]
    fn should_auto_freeze_detects_menus_tooltips_and_compact_owned_popups_only() {
        let mon = ScreenRect {
            x: 0,
            y: 0,
            w: 1920,
            h: 1080,
        };
        assert!(should_auto_freeze_window(
            "#32768",
            "",
            ScreenRect { x: 200, y: 200, w: 240, h: 320 },
            mon,
            false
        ));
        assert!(should_auto_freeze_window(
            "tooltips_class32",
            "",
            ScreenRect { x: 100, y: 100, w: 180, h: 36 },
            mon,
            false
        ));
        assert!(should_auto_freeze_window(
            "Chrome_WidgetWin_1",
            "",
            ScreenRect { x: 300, y: 300, w: 320, h: 400 },
            mon,
            true
        ));
        // Normal full-screen Chromium window must NOT auto-freeze
        assert!(!should_auto_freeze_window(
            "Chrome_WidgetWin_1",
            "Main Browser",
            mon,
            mon,
            false
        ));
        // BambuStudio compact dropdown popup (`wxWindowNR` "panel", 185x93) MUST freeze,
        // whereas BambuStudio main window must NOT freeze.
        let mon_2k = ScreenRect {
            x: 0,
            y: 0,
            w: 2560,
            h: 1440,
        };
        assert!(should_auto_freeze_window_with_style(
            "wxWindowNR",
            "panel",
            ScreenRect { x: 299, y: 1108, w: 185, h: 93 },
            mon_2k,
            true,
            false
        ));
        assert!(!should_auto_freeze_window_with_style(
            "wxWindowNR",
            "* 未命名 - BambuStudio",
            ScreenRect { x: -8, y: -8, w: 2576, h: 1396 },
            mon_2k,
            false,
            false
        ));
    }

    #[test]
    fn frozen_session_hit_test_prefers_smallest_control_and_encodes_jpeg_data_url() {
        let mon = ScreenRect {
            x: 0,
            y: 0,
            w: 400,
            h: 300,
        };
        let raw = RawScreenCapture {
            origin_x: 0,
            origin_y: 0,
            image: RgbaImage::from_pixel(64, 48, Rgba([24, 96, 180, 255])),
        };
        let url = encode_frozen_jpeg_data_url(&raw, 80).expect("jpeg data url");
        assert!(url.starts_with("data:image/jpeg;base64,"));

        let session = begin_frozen_session(FrozenPickSession {
            monitor_rect: mon,
            raw,
            captured_at: Instant::now(),
            is_transient_popup: true,
            cached_controls: vec![
                CachedFrozenControl {
                    rect: ScreenRect { x: 10, y: 10, w: 200, h: 180 },
                    role: "Menu".into(),
                    name: "ContextMenu".into(),
                    automation_id: String::new(),
                    class_name: "#32768".into(),
                    hwnd: 1,
                    pid: 10,
                },
                CachedFrozenControl {
                    rect: ScreenRect { x: 20, y: 40, w: 160, h: 28 },
                    role: "MenuItem".into(),
                    name: "复制链接".into(),
                    automation_id: "copy_link".into(),
                    class_name: "MenuItem".into(),
                    hwnd: 1,
                    pid: 10,
                },
            ],
        });

        let hit = hit_test_frozen_control(&session, 50, 50).expect("must hit inner MenuItem");
        assert_eq!(hit.name, "复制链接");
        assert!(current_frozen_session().is_some());
        clear_frozen_session();
        assert!(current_frozen_session().is_none());
    }
}
