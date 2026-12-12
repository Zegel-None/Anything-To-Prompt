use crate::captures::ScreenRect;
use crate::pick::grounding::{self, ClientRelativeCoords};
use crate::pick::types::{empty_screen_rect, CuaTargetHint};
use crate::pick::UiaElementInfo;
use std::ffi::c_void;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetWindowRect, GetWindowThreadProcessId, GA_ROOT,
};

/// Canonical delivery mode locked for `cua-driver` Windows background automation.
pub const CUA_DELIVERY_MODE_BACKGROUND: &str = "background";
/// Maximum number of navigation/menu breadcrumb segments emitted in `menu_path`.
pub const MAX_MENU_PATH_SEGMENTS: usize = 6;
/// Maximum character length for individual text fields inside `[CUA-TARGET]`.
pub const MAX_CUA_FIELD_CHARS: usize = 128;
/// Maximum character length for each `menu_path` breadcrumb item.
const MAX_MENU_SEGMENT_CHARS: usize = 48;

/// Input descriptor for building a `cua-driver` background-mode [`CuaTargetHint`].
#[derive(Debug, Clone)]
pub struct CuaTargetInput<'a> {
    /// Target process ID. If `0` and `hwnd != 0`, [`build_cua_target_hint`] queries Win32 PID.
    pub pid: u32,
    /// Target window handle (child or top-level). [`build_cua_target_hint`] normalizes this to
    /// its top-level root window via `GetAncestor(GA_ROOT)`.
    pub hwnd: isize,
    /// Target element or selection bounding box in physical virtual-screen coordinates.
    pub target_rect: ScreenRect,
    /// Optional click/anchor point in physical virtual-screen coordinates.
    /// Defaults to the physical center of `target_rect` when `None`.
    pub target_pt: Option<(i32, i32)>,
    /// Fallback window rectangle in physical screen coordinates, used if Win32 `ScreenToClient`
    /// fails (e.g. closed window or headless/synthetic handle).
    pub fallback_win_rect: Option<ScreenRect>,
    /// UIA or domain control type (e.g. `"Button"`, `"Edit"`, `"MenuItem"`, `"Region"`).
    pub control_type: &'a str,
    /// Control automation ID (preserved as-is for same-session `cua-driver` lookup).
    pub automation_id: &'a str,
    /// Human-readable control/target label.
    pub name: &'a str,
    /// Explicit menu/navigation breadcrumb path (`top -> down`). If empty and
    /// `ancestors_inner_to_outer` is non-empty, [`extract_menu_path_from_ancestors`] derives it.
    pub menu_path: Vec<String>,
    /// Optional ATP `inner -> outer` UIA ancestor strings (`UiaElementInfo.ancestors`).
    pub ancestors_inner_to_outer: &'a [String],
}

impl Default for CuaTargetInput<'_> {
    fn default() -> Self {
        Self {
            pid: 0,
            hwnd: 0,
            target_rect: empty_screen_rect(),
            target_pt: None,
            fallback_win_rect: None,
            control_type: "",
            automation_id: "",
            name: "",
            menu_path: Vec::new(),
            ancestors_inner_to_outer: &[],
        }
    }
}

#[inline]
fn rect_center(rect: ScreenRect) -> (i32, i32) {
    (
        rect.x.saturating_add(rect.w.max(0) / 2),
        rect.y.saturating_add(rect.h.max(0) / 2),
    )
}

fn sanitize_inline_text(raw: &str, max_chars: usize) -> String {
    let mut cleaned = String::with_capacity(raw.len().min(max_chars));
    let mut prev_space = false;
    let mut count = 0usize;
    for ch in raw.trim().chars() {
        let mapped = match ch {
            '\r' | '\n' | '\t' => ' ',
            c if c.is_control() => continue,
            c => c,
        };
        if mapped == ' ' {
            if prev_space {
                continue;
            }
            prev_space = true;
        } else {
            prev_space = false;
        }
        if count >= max_chars {
            break;
        }
        cleaned.push(mapped);
        count += 1;
    }
    cleaned.trim().to_string()
}

fn escape_cua_quoted(raw: &str, max_chars: usize) -> String {
    let cleaned = sanitize_inline_text(raw, max_chars);
    let mut out = String::with_capacity(cleaned.len());
    for ch in cleaned.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            _ => out.push(ch),
        }
    }
    out
}

fn sanitize_menu_segments(raw_segments: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for seg in raw_segments {
        let cleaned = sanitize_inline_text(seg, MAX_MENU_SEGMENT_CHARS);
        if cleaned.is_empty() {
            continue;
        }
        if out.last().is_some_and(|prev| prev.as_str() == cleaned) {
            continue;
        }
        out.push(cleaned);
    }
    if out.len() > MAX_MENU_PATH_SEGMENTS {
        let skip = out.len() - MAX_MENU_PATH_SEGMENTS;
        out.drain(0..skip);
    }
    out
}

/// Extracts a concise `top -> down` menu/navigation breadcrumb path from ATP's `inner -> outer`
/// UIA ancestor strings (`UiaElementInfo.ancestors`), skipping root `Window` and unnamed wrappers.
pub fn extract_menu_path_from_ancestors(ancestors_inner_to_outer: &[String]) -> Vec<String> {
    if ancestors_inner_to_outer.is_empty() {
        return Vec::new();
    }
    let parsed = grounding::parse_ancestor_entries_top_down(ancestors_inner_to_outer);
    let names: Vec<String> = parsed
        .into_iter()
        .filter(|seg| !seg.role.trim().eq_ignore_ascii_case("Window"))
        .map(|seg| seg.name)
        .filter(|name| !name.trim().is_empty())
        .collect();
    sanitize_menu_segments(&names)
}

/// Normalizes any child or control `HWND` to its top-level root window via Win32
/// `GetAncestor(GA_ROOT)`. Returns `hwnd` unchanged if null or if `GetAncestor` returns null.
pub fn resolve_top_level_hwnd(hwnd: HWND) -> HWND {
    if hwnd.0.is_null() {
        return hwnd;
    }
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    if root.0.is_null() {
        hwnd
    } else {
        root
    }
}

fn query_window_origin_fallback(hwnd: HWND) -> Option<(i32, i32)> {
    if hwnd.0.is_null() {
        return None;
    }
    let mut rc = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rc) }.is_ok() {
        Some((rc.left, rc.top))
    } else {
        None
    }
}

fn assemble_cua_target_hint(
    input: &CuaTargetInput<'_>,
    pid: u32,
    top_level_hwnd: isize,
    window_rel_rect: ScreenRect,
    window_rel_pt: (i32, i32),
) -> CuaTargetHint {
    let menu_path = if !input.menu_path.is_empty() {
        sanitize_menu_segments(&input.menu_path)
    } else {
        extract_menu_path_from_ancestors(input.ancestors_inner_to_outer)
    };

    CuaTargetHint {
        delivery_mode: CUA_DELIVERY_MODE_BACKGROUND.to_string(),
        pid,
        hwnd: top_level_hwnd,
        window_rel_rect: ScreenRect {
            x: window_rel_rect.x,
            y: window_rel_rect.y,
            w: window_rel_rect.w.max(0),
            h: window_rel_rect.h.max(0),
        },
        window_rel_pt,
        control_type: sanitize_inline_text(input.control_type, MAX_CUA_FIELD_CHARS),
        automation_id: sanitize_inline_text(input.automation_id, MAX_CUA_FIELD_CHARS),
        name: sanitize_inline_text(input.name, MAX_CUA_FIELD_CHARS),
        menu_path,
    }
}

/// Pure-logic builder for [`CuaTargetHint`] using an explicitly supplied top-level `hwnd`
/// and screen-space client rectangle (`client_rect_screen`).
///
/// Performs zero Win32 API calls so unit tests can deterministically exercise client-area
/// coordinate conversion including negative multi-monitor virtual-screen origins.
pub fn build_cua_target_hint_from_client_rect(
    input: &CuaTargetInput<'_>,
    top_level_hwnd: isize,
    client_rect_screen: ScreenRect,
) -> CuaTargetHint {
    let coords = grounding::client_relative_coords(
        input.target_rect,
        input.target_pt,
        (client_rect_screen.x, client_rect_screen.y),
        1.0,
    );
    assemble_cua_target_hint(
        input,
        input.pid,
        top_level_hwnd,
        coords.rect_px,
        coords.point_px,
    )
}

/// Builds a frozen [`CuaTargetHint`] ready for `cua-driver` `delivery_mode: "background"`.
///
/// - Normalizes `input.hwnd` to top-level root via `GetAncestor(GA_ROOT)`.
/// - Converts `target_rect` and `target_pt` into window client-area physical pixels via lock-free
///   Win32 `ScreenToClient` (falling back gracefully to `fallback_win_rect` / `GetWindowRect`
///   if the window handle is null or already gone).
/// - Always locks `delivery_mode` to `"background"`.
pub fn build_cua_target_hint(input: &CuaTargetInput<'_>) -> CuaTargetHint {
    let raw_hwnd = HWND(input.hwnd as *mut c_void);
    let top_hwnd = resolve_top_level_hwnd(raw_hwnd);

    let pid = if input.pid != 0 {
        input.pid
    } else if !top_hwnd.0.is_null() {
        let mut queried_pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(top_hwnd, Some(&mut queried_pid));
        }
        queried_pid
    } else {
        0
    };

    let target_pt_screen = input
        .target_pt
        .unwrap_or_else(|| rect_center(input.target_rect));

    let live_client = if !top_hwnd.0.is_null() {
        grounding::screen_to_client_rect_hwnd(top_hwnd, input.target_rect)
            .zip(grounding::screen_to_client_point_hwnd(top_hwnd, target_pt_screen))
    } else {
        None
    };

    let (window_rel_rect, window_rel_pt) = live_client.unwrap_or_else(|| {
        let fallback_origin = input
            .fallback_win_rect
            .map(|r| (r.x, r.y))
            .or_else(|| query_window_origin_fallback(top_hwnd))
            .unwrap_or((0, 0));
        let coords = grounding::client_relative_coords(
            input.target_rect,
            Some(target_pt_screen),
            fallback_origin,
            1.0,
        );
        (coords.rect_px, coords.point_px)
    });

    assemble_cua_target_hint(
        input,
        pid,
        top_hwnd.0 as isize,
        window_rel_rect,
        window_rel_pt,
    )
}

/// Convenience builder for UIA-backed Tap / Box / Lasso picks carrying a [`UiaElementInfo`].
pub fn build_cua_target_hint_from_element(
    pid: u32,
    hwnd: isize,
    element: &UiaElementInfo,
    tap_pt: Option<(i32, i32)>,
    fallback_win_rect: Option<ScreenRect>,
) -> CuaTargetHint {
    let input = CuaTargetInput {
        pid,
        hwnd,
        target_rect: element.rect,
        target_pt: tap_pt,
        fallback_win_rect,
        control_type: &element.control_type,
        automation_id: &element.automation_id,
        name: &element.name,
        menu_path: Vec::new(),
        ancestors_inner_to_outer: &element.ancestors,
    };
    build_cua_target_hint(&input)
}

/// Convenience builder for Hitmap / Box / Lasso / Red Doodle picks that target a screen region
/// without a full [`UiaElementInfo`].
pub fn build_cua_target_hint_for_region(
    pid: u32,
    hwnd: isize,
    region_rect: ScreenRect,
    anchor_pt: Option<(i32, i32)>,
    fallback_win_rect: Option<ScreenRect>,
    role: &str,
    name: &str,
) -> CuaTargetHint {
    let resolved_role = if role.trim().is_empty() {
        "Region"
    } else {
        role
    };
    let input = CuaTargetInput {
        pid,
        hwnd,
        target_rect: region_rect,
        target_pt: anchor_pt,
        fallback_win_rect,
        control_type: resolved_role,
        automation_id: "",
        name,
        menu_path: Vec::new(),
        ancestors_inner_to_outer: &[],
    };
    build_cua_target_hint(&input)
}

/// Computes both physical `px` and monitor-scaled logical `dip` client-relative coordinates
/// from a frozen [`CuaTargetHint`], reusing M1's `sanitize_dpi_scale` / `px_to_dip`.
pub fn compute_hint_dip_coords(hint: &CuaTargetHint, dip_scale: f32) -> ClientRelativeCoords {
    let scale = grounding::sanitize_dpi_scale(f64::from(dip_scale));
    let rect_px = ScreenRect {
        x: hint.window_rel_rect.x,
        y: hint.window_rel_rect.y,
        w: hint.window_rel_rect.w.max(0),
        h: hint.window_rel_rect.h.max(0),
    };
    let point_px = hint.window_rel_pt;
    ClientRelativeCoords {
        rect_px,
        rect_dip: grounding::client_rect_px_to_dip(rect_px, scale),
        point_px,
        point_dip: grounding::client_point_px_to_dip(point_px, scale),
        dpi_scale: scale,
    }
}

/// Merges an optional adapter-supplied [`CuaTargetHint`] override onto a base hint,
/// always preserving `"background"` delivery mode and filling missing fields from `base`.
pub fn merge_cua_target_hint(
    base: CuaTargetHint,
    override_hint: Option<&CuaTargetHint>,
) -> CuaTargetHint {
    let Some(ov) = override_hint else {
        return CuaTargetHint {
            delivery_mode: CUA_DELIVERY_MODE_BACKGROUND.to_string(),
            ..base
        };
    };

    let has_ov_rect = ov.window_rel_rect.w > 0 && ov.window_rel_rect.h > 0;
    let has_ov_pt = ov.window_rel_pt != (0, 0) || has_ov_rect;

    CuaTargetHint {
        delivery_mode: CUA_DELIVERY_MODE_BACKGROUND.to_string(),
        pid: if ov.pid != 0 { ov.pid } else { base.pid },
        hwnd: if ov.hwnd != 0 { ov.hwnd } else { base.hwnd },
        window_rel_rect: if has_ov_rect {
            ov.window_rel_rect
        } else {
            base.window_rel_rect
        },
        window_rel_pt: if has_ov_pt {
            ov.window_rel_pt
        } else {
            base.window_rel_pt
        },
        control_type: if !ov.control_type.trim().is_empty() {
            sanitize_inline_text(&ov.control_type, MAX_CUA_FIELD_CHARS)
        } else {
            base.control_type
        },
        automation_id: if !ov.automation_id.trim().is_empty() {
            sanitize_inline_text(&ov.automation_id, MAX_CUA_FIELD_CHARS)
        } else {
            base.automation_id
        },
        name: if !ov.name.trim().is_empty() {
            sanitize_inline_text(&ov.name, MAX_CUA_FIELD_CHARS)
        } else {
            base.name
        },
        menu_path: if !ov.menu_path.is_empty() {
            sanitize_menu_segments(&ov.menu_path)
        } else {
            base.menu_path
        },
    }
}

/// Formats a compact `[CUA-TARGET]` block suitable for direct inclusion inside `[DSB-PICK]`
/// capsules so downstream `cua-driver` agents can invoke background operations immediately
/// without full-screen screenshots or blind UIA scans.
pub fn format_cua_target_block(hint: &CuaTargetHint, dip_scale: f32) -> String {
    let coords = compute_hint_dip_coords(hint, dip_scale);
    let hwnd_u = hint.hwnd as usize;
    let control_type = sanitize_inline_text(&hint.control_type, MAX_CUA_FIELD_CHARS);
    let automation_id = escape_cua_quoted(&hint.automation_id, MAX_CUA_FIELD_CHARS);
    let name = escape_cua_quoted(&hint.name, MAX_CUA_FIELD_CHARS);
    let menu_items: Vec<String> = sanitize_menu_segments(&hint.menu_path)
        .into_iter()
        .map(|seg| format!("\"{}\"", escape_cua_quoted(&seg, MAX_MENU_SEGMENT_CHARS)))
        .collect();
    let menu_json = format!("[{}]", menu_items.join(", "));

    [
        "[CUA-TARGET]".to_string(),
        format!("  delivery_mode: {CUA_DELIVERY_MODE_BACKGROUND}"),
        format!("  pid: {}", hint.pid),
        format!("  hwnd: 0x{hwnd_u:X} (dec={hwnd_u})"),
        format!(
            "  rel_pt: px=({},{}) dip=({},{}) scale={:.2}",
            coords.point_px.0,
            coords.point_px.1,
            coords.point_dip.0,
            coords.point_dip.1,
            coords.dpi_scale
        ),
        format!(
            "  rel_rect: px=(x={},y={},w={},h={}) dip=(x={},y={},w={},h={})",
            coords.rect_px.x,
            coords.rect_px.y,
            coords.rect_px.w,
            coords.rect_px.h,
            coords.rect_dip.x,
            coords.rect_dip.y,
            coords.rect_dip.w,
            coords.rect_dip.h
        ),
        format!("  control_type: {control_type}"),
        format!("  automation_id: \"{automation_id}\""),
        format!("  name: \"{name}\""),
        format!("  menu_path: {menu_json}"),
        "[/CUA-TARGET]".to_string(),
    ]
    .join("\n")
}

/// Inserts a formatted `[CUA-TARGET]` block into a `[DSB-PICK]` capsule string immediately
/// before the closing `[/DSB-PICK]` tag (or appends it if the tag is absent).
/// Idempotent: does nothing if `[CUA-TARGET]` is already present.
pub fn append_cua_target_block_to_capsule(
    capsule_text: &mut String,
    hint: &CuaTargetHint,
    dip_scale: f32,
) {
    // Only consider an actual structured `[CUA-TARGET]\n  delivery_mode:` block at line start,
    // never spoofed inline `[CUA-TARGET]` text inside untrusted element names.
    if capsule_text
        .lines()
        .any(|line| line.trim() == "[CUA-TARGET]")
        && capsule_text.contains("\n  delivery_mode: ")
        && capsule_text.contains("\n  hwnd: ")
    {
        return;
    }
    let block = format_cua_target_block(hint, dip_scale);
    if let Some(pos) = capsule_text.rfind("[/DSB-PICK]") {
        capsule_text.insert_str(pos, &format!("{block}\n"));
    } else {
        if !capsule_text.is_empty() && !capsule_text.ends_with('\n') {
            capsule_text.push('\n');
        }
        capsule_text.push_str(&block);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_cua_target_hint_sets_background_mode_and_required_fields() {
        let input = CuaTargetInput {
            pid: 4242,
            hwnd: 0x001A_0B2C,
            target_rect: ScreenRect {
                x: 260,
                y: 220,
                w: 120,
                h: 40,
            },
            target_pt: Some((320, 240)),
            fallback_win_rect: None,
            control_type: "Button",
            automation_id: "btnSave",
            name: "保存",
            menu_path: vec!["文件".to_string(), "导出".to_string()],
            ancestors_inner_to_outer: &[],
        };
        let client_rect = ScreenRect {
            x: 100,
            y: 120,
            w: 1400,
            h: 900,
        };

        let hint = build_cua_target_hint_from_client_rect(&input, 0x001A_0B2C, client_rect);

        assert_eq!(hint.delivery_mode, "background");
        assert_eq!(hint.pid, 4242);
        assert_eq!(hint.hwnd, 0x001A_0B2C);
        assert_eq!(
            hint.window_rel_rect,
            ScreenRect {
                x: 160,
                y: 100,
                w: 120,
                h: 40
            }
        );
        assert_eq!(hint.window_rel_pt, (220, 120));
        assert_eq!(hint.control_type, "Button");
        assert_eq!(hint.automation_id, "btnSave");
        assert_eq!(hint.name, "保存");
        assert_eq!(hint.menu_path, vec!["文件".to_string(), "导出".to_string()]);
    }

    #[test]
    fn build_cua_target_hint_handles_negative_multi_monitor_and_dip_scaling() {
        // Left/top secondary 150% monitor with negative virtual-screen origin (-2560, -180).
        let client_rect_neg = ScreenRect {
            x: -2452,
            y: -48,
            w: 1584,
            h: 960,
        };
        let input = CuaTargetInput {
            pid: 8888,
            hwnd: 0x0003_0400,
            target_rect: ScreenRect {
                x: -2302,
                y: 102,
                w: 180,
                h: 48,
            },
            target_pt: None, // defaults to physical center (-2212, 126)
            fallback_win_rect: None,
            control_type: "MenuItem",
            automation_id: "cmdExportPdf",
            name: "导出为 PDF",
            menu_path: vec!["文件".to_string(), "导出".to_string()],
            ancestors_inner_to_outer: &[],
        };

        let hint = build_cua_target_hint_from_client_rect(&input, 0x0003_0400, client_rect_neg);
        assert_eq!(hint.delivery_mode, "background");
        assert_eq!(
            hint.window_rel_rect,
            ScreenRect {
                x: 150,
                y: 150,
                w: 180,
                h: 48
            }
        );
        assert_eq!(hint.window_rel_pt, (240, 174));

        let coords = compute_hint_dip_coords(&hint, 1.5);
        assert_eq!(
            coords.rect_dip,
            ScreenRect {
                x: 100,
                y: 100,
                w: 120,
                h: 32
            }
        );
        assert_eq!(coords.point_dip, (160, 116));

        // Non-client titlebar control above client y=0 on a 200% negative-X monitor preserves negative Y.
        let titlebar_input = CuaTargetInput {
            pid: 8888,
            hwnd: 0x0003_0400,
            target_rect: ScreenRect {
                x: -766,
                y: 2,
                w: 46,
                h: 30,
            },
            target_pt: Some((-743, 17)),
            control_type: "Button",
            name: "关闭",
            ..Default::default()
        };
        let title_hint = build_cua_target_hint_from_client_rect(
            &titlebar_input,
            0x0003_0400,
            ScreenRect {
                x: -1912,
                y: 32,
                w: 1184,
                h: 760,
            },
        );
        assert_eq!(title_hint.window_rel_rect.x, 1146);
        assert_eq!(title_hint.window_rel_rect.y, -30);
        let title_dip = compute_hint_dip_coords(&title_hint, 2.0);
        assert_eq!(title_dip.rect_dip.x, 573);
        assert_eq!(title_dip.rect_dip.y, -15);
    }

    #[test]
    fn build_cua_target_hint_derives_menu_path_from_ancestors_in_top_down_order() {
        let ancestors_inner_to_outer = vec![
            "Menu(name=\"导出\", id=\"m_export\")".to_string(),
            "Group(name=\"\", id=\"\", class=\"flex\")".to_string(),
            "MenuItem(name=\"文件\", id=\"m_file\")".to_string(),
            "MenuItem(name=\"文件\", id=\"m_file_dup\")".to_string(),
            "MenuBar(name=\"应用程序\", id=\"mb_app\")".to_string(),
            "Window(name=\"WPS Office\", id=\"\")".to_string(),
        ];
        let input = CuaTargetInput {
            pid: 1001,
            hwnd: 0x4444,
            target_rect: ScreenRect {
                x: 40,
                y: 80,
                w: 100,
                h: 28,
            },
            control_type: "MenuItem",
            name: "输出为 PDF",
            ancestors_inner_to_outer: &ancestors_inner_to_outer,
            ..Default::default()
        };

        let hint = build_cua_target_hint_from_client_rect(
            &input,
            0x4444,
            ScreenRect {
                x: 0,
                y: 0,
                w: 1280,
                h: 720,
            },
        );
        assert_eq!(
            hint.menu_path,
            vec![
                "应用程序".to_string(),
                "文件".to_string(),
                "导出".to_string()
            ]
        );
    }

    #[test]
    fn build_cua_target_hint_falls_back_cleanly_for_null_and_synthetic_handles() {
        let el = UiaElementInfo {
            name: "提交".to_string(),
            control_type: "Button".to_string(),
            automation_id: "submit-btn".to_string(),
            rect: ScreenRect {
                x: -1620,
                y: 300,
                w: 120,
                h: 40,
            },
            ancestors: vec!["ToolBar(name=\"操作栏\", id=\"tb1\")".to_string()],
            ..Default::default()
        };
        let fallback_win = ScreenRect {
            x: -1920,
            y: 0,
            w: 1920,
            h: 1080,
        };

        // Null HWND degrades cleanly via fallback_win_rect without panicking.
        assert!(resolve_top_level_hwnd(HWND(std::ptr::null_mut())).0.is_null());
        let null_hint = build_cua_target_hint_from_element(777, 0, &el, None, Some(fallback_win));
        assert_eq!(null_hint.delivery_mode, "background");
        assert_eq!(null_hint.pid, 777);
        assert_eq!(null_hint.hwnd, 0);
        assert_eq!(
            null_hint.window_rel_rect,
            ScreenRect {
                x: 300,
                y: 300,
                w: 120,
                h: 40
            }
        );
        assert_eq!(null_hint.window_rel_pt, (360, 320));
        assert_eq!(null_hint.menu_path, vec!["操作栏".to_string()]);

        // Region convenience builder fills default role when empty.
        let region_hint = build_cua_target_hint_for_region(
            777,
            0,
            ScreenRect {
                x: -1800,
                y: 120,
                w: 400,
                h: 200,
            },
            Some((-1600, 220)),
            Some(fallback_win),
            "",
            "红笔标注区域",
        );
        assert_eq!(region_hint.delivery_mode, "background");
        assert_eq!(region_hint.control_type, "Region");
        assert_eq!(region_hint.name, "红笔标注区域");
        assert_eq!(region_hint.window_rel_pt, (320, 220));
    }

    #[test]
    fn format_cua_target_block_contains_all_required_keys_hex_dec_and_px_dip() {
        let hint = CuaTargetHint {
            delivery_mode: "foreground".to_string(), // must still format as locked "background"
            pid: 4242,
            hwnd: 0x001A_0B2C,
            window_rel_rect: ScreenRect {
                x: 150,
                y: 150,
                w: 180,
                h: 48,
            },
            window_rel_pt: (240, 174),
            control_type: "Button".to_string(),
            automation_id: "btnSave".to_string(),
            name: "保存 \"全部\"".to_string(),
            menu_path: vec!["文件".to_string(), "导出".to_string()],
        };

        let block = format_cua_target_block(&hint, 1.5);
        assert!(block.starts_with("[CUA-TARGET]\n"));
        assert!(block.ends_with("\n[/CUA-TARGET]"));
        assert!(block.contains("delivery_mode: background"));
        assert!(!block.contains("delivery_mode: foreground"));
        assert!(block.contains("pid: 4242"));
        assert!(block.contains("hwnd: 0x1A0B2C (dec=1706796)"));
        assert!(block.contains("rel_pt: px=(240,174) dip=(160,116) scale=1.50"));
        assert!(
            block.contains("rel_rect: px=(x=150,y=150,w=180,h=48) dip=(x=100,y=100,w=120,h=32)")
        );
        assert!(block.contains("control_type: Button"));
        assert!(block.contains("automation_id: \"btnSave\""));
        assert!(block.contains("name: \"保存 \\\"全部\\\"\""));
        assert!(block.contains("menu_path: [\"文件\", \"导出\"]"));

        // Invalid scale falls back safely to 1.00.
        let nan_block = format_cua_target_block(&hint, f32::NAN);
        assert!(nan_block.contains("rel_pt: px=(240,174) dip=(240,174) scale=1.00"));
    }

    #[test]
    fn merge_and_append_cua_target_block_preserve_background_and_are_idempotent() {
        let base = CuaTargetHint {
            delivery_mode: "background".to_string(),
            pid: 5150,
            hwnd: 0x2000,
            window_rel_rect: ScreenRect {
                x: 20,
                y: 30,
                w: 100,
                h: 40,
            },
            window_rel_pt: (70, 50),
            control_type: "Pane".to_string(),
            automation_id: String::new(),
            name: "工具栏".to_string(),
            menu_path: Vec::new(),
        };
        let adapter_override = CuaTargetHint {
            delivery_mode: "foreground".to_string(),
            pid: 0,
            hwnd: 0,
            window_rel_rect: empty_screen_rect(),
            window_rel_pt: (0, 0),
            control_type: "Button".to_string(),
            automation_id: "cmdBold".to_string(),
            name: "加粗".to_string(),
            menu_path: vec!["开始".to_string(), "字体".to_string()],
        };

        let merged = merge_cua_target_hint(base, Some(&adapter_override));
        assert_eq!(merged.delivery_mode, "background");
        assert_eq!(merged.pid, 5150);
        assert_eq!(merged.hwnd, 0x2000);
        assert_eq!(merged.window_rel_pt, (70, 50));
        assert_eq!(merged.control_type, "Button");
        assert_eq!(merged.automation_id, "cmdBold");
        assert_eq!(merged.name, "加粗");
        assert_eq!(
            merged.menu_path,
            vec!["开始".to_string(), "字体".to_string()]
        );

        let mut capsule = "[DSB-PICK #1 badge=① kind=tap app=\"winword.exe\"]\nwindow_title: Demo\n[/DSB-PICK]".to_string();
        append_cua_target_block_to_capsule(&mut capsule, &merged, 1.0);
        assert!(capsule.contains("[CUA-TARGET]"));
        assert!(capsule.ends_with("[/CUA-TARGET]\n[/DSB-PICK]"));

        let once = capsule.clone();
        append_cua_target_block_to_capsule(&mut capsule, &merged, 1.0);
        assert_eq!(capsule, once);
    }
}
