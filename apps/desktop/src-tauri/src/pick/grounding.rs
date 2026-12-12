use crate::captures::ScreenRect;
use crate::window::dpi_scale_for_hwnd;
use serde::{Deserialize, Serialize};
use uiautomation::patterns::{
    UIExpandCollapsePattern, UIInvokePattern, UIRangeValuePattern, UIScrollPattern,
    UISelectionItemPattern, UITextPattern, UITogglePattern, UIValuePattern,
};
use uiautomation::UIElement;
use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, EnumDisplayMonitors, GetMonitorInfoW, MonitorFromPoint, ScreenToClient, HDC,
    HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;

const CF_UNICODETEXT: u32 = 13;

/// Sanitizes a DPI scale factor to a safe finite multiplier (minimum `0.5`, defaulting to `1.0`).
#[inline]
pub fn sanitize_dpi_scale(dpi_scale: f64) -> f64 {
    if dpi_scale.is_finite() && dpi_scale > 0.0 {
        dpi_scale.max(0.5)
    } else {
        1.0
    }
}

/// Converts a physical pixel length or monitor-relative offset into logical DIPs.
#[inline]
pub fn px_to_dip(px: i32, dpi_scale: f64) -> i32 {
    let scale = sanitize_dpi_scale(dpi_scale);
    ((px as f64) / scale).round() as i32
}

/// Converts a logical DIP length or monitor-relative offset into physical pixels.
#[inline]
pub fn dip_to_px(dip: i32, dpi_scale: f64) -> i32 {
    let scale = sanitize_dpi_scale(dpi_scale);
    ((dip as f64) * scale).round() as i32
}

/// Fast Per-Monitor effective DPI scale query at physical screen point `(x, y)`
/// without enumerating all display monitors.
pub fn dpi_scale_for_point(x: i32, y: i32) -> f64 {
    unsafe {
        let hmon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let mut dpi_x: u32 = 0;
        let mut dpi_y: u32 = 0;
        if GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_ok()
            && dpi_x >= 48
        {
            sanitize_dpi_scale((dpi_x as f64) / 96.0)
        } else {
            1.0
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct MonitorSpace {
    pub index: usize,
    pub is_primary: bool,
    pub origin_x: i32,
    pub origin_y: i32,
    pub width_px: i32,
    pub height_px: i32,
    pub dpi_scale: f64,
}

impl MonitorSpace {
    pub fn logical_size(&self) -> (i32, i32) {
        (
            px_to_dip(self.width_px, self.dpi_scale),
            px_to_dip(self.height_px, self.dpi_scale),
        )
    }

    /// Converts a physical virtual-screen point `(x, y)` into Per-Monitor logical DIP coordinates
    /// relative to this monitor's physical origin `(origin_x, origin_y)`.
    #[inline]
    pub fn point_to_dip(&self, x: i32, y: i32) -> (i32, i32) {
        (
            px_to_dip(x.saturating_sub(self.origin_x), self.dpi_scale),
            px_to_dip(y.saturating_sub(self.origin_y), self.dpi_scale),
        )
    }

    /// Converts Per-Monitor logical DIP coordinates `(dip_x, dip_y)` back into physical
    /// virtual-screen coordinates anchored at `(origin_x, origin_y)`.
    #[inline]
    pub fn dip_to_point(&self, dip_x: i32, dip_y: i32) -> (i32, i32) {
        (
            self.origin_x.saturating_add(dip_to_px(dip_x, self.dpi_scale)),
            self.origin_y.saturating_add(dip_to_px(dip_y, self.dpi_scale)),
        )
    }

    /// Returns whether physical screen point `(x, y)` lies inside this monitor's bounds.
    #[inline]
    pub fn contains_point(&self, x: i32, y: i32) -> bool {
        x >= self.origin_x
            && x < self.origin_x.saturating_add(self.width_px.max(1))
            && y >= self.origin_y
            && y < self.origin_y.saturating_add(self.height_px.max(1))
    }

    /// Physical screen rectangle of this monitor.
    #[inline]
    pub fn screen_rect(&self) -> ScreenRect {
        ScreenRect {
            x: self.origin_x,
            y: self.origin_y,
            w: self.width_px.max(1),
            h: self.height_px.max(1),
        }
    }

    /// Queries the exact monitor geometry, deterministic 0-based index (primary = 0),
    /// and effective DPI scale at screen point `(x, y)`.
    pub fn for_point(x: i32, y: i32, fallback_hwnd: HWND) -> Self {
        unsafe {
            let hmon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !GetMonitorInfoW(hmon, &mut mi).as_bool() {
                let scale = if !fallback_hwnd.0.is_null() {
                    dpi_scale_for_hwnd(fallback_hwnd)
                } else {
                    1.0
                };
                return Self {
                    index: 0,
                    is_primary: true,
                    origin_x: 0,
                    origin_y: 0,
                    width_px: 1920,
                    height_px: 1080,
                    dpi_scale: scale,
                };
            }

            let is_primary = (mi.dwFlags & MONITORINFOF_PRIMARY) != 0;
            let mut dpi_x: u32 = 0;
            let mut dpi_y: u32 = 0;
            let dpi_scale = if GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y)
                .is_ok()
                && dpi_x >= 48
            {
                (dpi_x as f64) / 96.0
            } else if !fallback_hwnd.0.is_null() {
                dpi_scale_for_hwnd(fallback_hwnd)
            } else {
                1.0
            };

            let index = if is_primary {
                0
            } else {
                resolve_monitor_index(hmon)
            };

            Self {
                index,
                is_primary,
                origin_x: mi.rcMonitor.left,
                origin_y: mi.rcMonitor.top,
                width_px: (mi.rcMonitor.right - mi.rcMonitor.left).max(1),
                height_px: (mi.rcMonitor.bottom - mi.rcMonitor.top).max(1),
                dpi_scale,
            }
        }
    }
}

unsafe extern "system" fn enum_monitors_proc(
    hmon: HMONITOR,
    _hdc: HDC,
    _rc: *mut RECT,
    lparam: LPARAM,
) -> windows::core::BOOL {
    let list = &mut *(lparam.0 as *mut Vec<(isize, bool, i32, i32)>);
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if GetMonitorInfoW(hmon, &mut mi).as_bool() {
        let is_primary = (mi.dwFlags & MONITORINFOF_PRIMARY) != 0;
        list.push((
            hmon.0 as isize,
            is_primary,
            mi.rcMonitor.left,
            mi.rcMonitor.top,
        ));
    }
    true.into()
}

fn resolve_monitor_index(target: HMONITOR) -> usize {
    let mut list: Vec<(isize, bool, i32, i32)> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(enum_monitors_proc),
            LPARAM(&mut list as *mut _ as isize),
        );
    }
    // Primary monitor always gets index 0; remaining monitors sorted left-to-right, top-to-bottom.
    list.sort_by_key(|&(_, is_primary, left, top)| (!is_primary, left, top));
    list.iter()
        .position(|&(raw, _, _, _)| raw == target.0 as isize)
        .unwrap_or(0)
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct MultiCoord {
    pub px: (i32, i32),
    pub dip: (i32, i32),
    pub norm1000: (i32, i32),
    pub win_rel_px: (i32, i32),
    pub win_rel_ratio: (f64, f64),
}

impl MultiCoord {
    /// Deterministically projects a physical screen coordinate `(x, y)` into all 4 coordinate
    /// systems used across mainstream Computer Use harnesses:
    /// - `px`: raw physical screen pixels (Win32 `SendInput` / DXGI / Windows-MCP)
    /// - `dip`: Per-Monitor logical DIP coordinates relative to `mon`'s origin `((x - mon.origin_x) / mon.dpi_scale)`
    /// - `norm1000`: 0..=1000 monitor-normalized integers (Gemini / Antigravity / canvas scaling)
    /// - `win_rel`: offset & ratio relative to target window top-left (survives window moves)
    pub fn compute(x: i32, y: i32, mon: &MonitorSpace, win_rect: ScreenRect) -> Self {
        let (dip_x, dip_y) = mon.point_to_dip(x, y);

        let nx = (((x - mon.origin_x) as f64) * 1000.0 / (mon.width_px.max(1) as f64))
            .round()
            .clamp(0.0, 1000.0) as i32;
        let ny = (((y - mon.origin_y) as f64) * 1000.0 / (mon.height_px.max(1) as f64))
            .round()
            .clamp(0.0, 1000.0) as i32;

        let rel_x = x - win_rect.x;
        let rel_y = y - win_rect.y;
        let rx = if win_rect.w > 0 {
            ((rel_x as f64) / (win_rect.w as f64)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let ry = if win_rect.h > 0 {
            ((rel_y as f64) / (win_rect.h as f64)).clamp(0.0, 1.0)
        } else {
            0.0
        };

        Self {
            px: (x, y),
            dip: (dip_x, dip_y),
            norm1000: (nx, ny),
            win_rel_px: (rel_x, rel_y),
            win_rel_ratio: (rx, ry),
        }
    }

    pub fn format_inline(&self) -> String {
        format!(
            "px=({},{}) dip=({},{}) norm1000=({},{}) win_rel=({},{}) win_ratio=({:.3},{:.3})",
            self.px.0,
            self.px.1,
            self.dip.0,
            self.dip.1,
            self.norm1000.0,
            self.norm1000.1,
            self.win_rel_px.0,
            self.win_rel_px.1,
            self.win_rel_ratio.0,
            self.win_rel_ratio.1,
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BboxCoords {
    pub px: [i32; 4],
    pub dip: [i32; 4],
    pub norm1000: [i32; 4],
    pub center: MultiCoord,
}

impl BboxCoords {
    pub fn compute(rect: ScreenRect, mon: &MonitorSpace, win_rect: ScreenRect) -> Self {
        let x1 = rect.x;
        let y1 = rect.y;
        let x2 = rect.x + rect.w.max(0);
        let y2 = rect.y + rect.h.max(0);
        let tl = MultiCoord::compute(x1, y1, mon, win_rect);
        let br = MultiCoord::compute(x2, y2, mon, win_rect);
        let cx = x1 + rect.w.max(0) / 2;
        let cy = y1 + rect.h.max(0) / 2;
        let center = MultiCoord::compute(cx, cy, mon, win_rect);
        Self {
            px: [x1, y1, x2, y2],
            dip: [tl.dip.0, tl.dip.1, br.dip.0, br.dip.1],
            norm1000: [tl.norm1000.0, tl.norm1000.1, br.norm1000.0, br.norm1000.1],
            center,
        }
    }

    pub fn format_inline(&self) -> String {
        format!(
            "px=[{},{},{},{}] dip=[{},{},{},{}] norm1000=[{},{},{},{}]",
            self.px[0],
            self.px[1],
            self.px[2],
            self.px[3],
            self.dip[0],
            self.dip[1],
            self.dip[2],
            self.dip[3],
            self.norm1000[0],
            self.norm1000[1],
            self.norm1000[2],
            self.norm1000[3],
        )
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UiaAffordance {
    pub enabled: bool,
    pub focusable: bool,
    pub offscreen: bool,
    pub runtime_id: Vec<i32>,
    pub patterns: Vec<String>,
    pub state_summary: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub default_action: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub shortcut: String,
}

impl UiaAffordance {
    pub fn extract(el: &UIElement) -> Self {
        let enabled = el.is_enabled().unwrap_or(true);
        let focusable = el.is_keyboard_focusable().unwrap_or(false);
        let offscreen = el.is_offscreen().unwrap_or(false);
        let runtime_id = el.get_runtime_id().unwrap_or_default();

        let mut patterns = Vec::new();
        let mut states = Vec::new();

        if el.get_pattern::<UIInvokePattern>().is_ok() {
            patterns.push("Invoke".to_string());
        }
        if let Ok(vp) = el.get_pattern::<UIValuePattern>() {
            patterns.push("Value".to_string());
            if vp.is_readonly().unwrap_or(false) {
                states.push("readonly=true".to_string());
            }
        }
        if let Ok(tp) = el.get_pattern::<UITogglePattern>() {
            patterns.push("Toggle".to_string());
            if let Ok(st) = tp.get_toggle_state() {
                states.push(format!("toggle={st:?}"));
            }
        }
        if let Ok(sp) = el.get_pattern::<UISelectionItemPattern>() {
            patterns.push("SelectionItem".to_string());
            if let Ok(sel) = sp.is_selected() {
                states.push(format!("selected={sel}"));
            }
        }
        if let Ok(ep) = el.get_pattern::<UIExpandCollapsePattern>() {
            patterns.push("ExpandCollapse".to_string());
            if let Ok(st) = ep.get_state() {
                states.push(format!("expand={st:?}"));
            }
        }
        if el.get_pattern::<UIScrollPattern>().is_ok() {
            patterns.push("Scroll".to_string());
        }
        if el.get_pattern::<UIRangeValuePattern>().is_ok() {
            patterns.push("RangeValue".to_string());
        }
        if el.get_pattern::<UITextPattern>().is_ok() {
            patterns.push("Text".to_string());
        }

        Self {
            enabled,
            focusable,
            offscreen,
            runtime_id,
            patterns,
            state_summary: states.join(" "),
            default_action: String::new(),
            shortcut: String::new(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn from_cached_fields(
        enabled: bool,
        focusable: bool,
        offscreen: bool,
        runtime_id: Vec<i32>,
        patterns: Vec<String>,
        state_summary: String,
        default_action: String,
        shortcut: String,
    ) -> Self {
        Self {
            enabled,
            focusable,
            offscreen,
            runtime_id,
            patterns,
            state_summary,
            default_action,
            shortcut,
        }
    }

    pub fn format_line(&self, control_type: &str) -> String {
        let rid = if self.runtime_id.is_empty() {
            String::new()
        } else {
            let joined = self
                .runtime_id
                .iter()
                .map(|v| v.to_string())
                .collect::<Vec<_>>()
                .join(",");
            format!(" runtime_id=[{joined}]")
        };
        let state = if self.state_summary.is_empty() {
            String::new()
        } else {
            format!(" state=\"{}\"", self.state_summary)
        };
        let action = if self.default_action.is_empty() {
            String::new()
        } else {
            format!(" action=\"{}\"", self.default_action.replace('"', "'"))
        };
        let shortcut = if self.shortcut.is_empty() {
            String::new()
        } else {
            format!(" shortcut=\"{}\"", self.shortcut.replace('"', "'"))
        };
        format!(
            "  uia_affordance: type={} enabled={} focusable={} offscreen={} patterns=[{}]{}{}{}{}",
            control_type,
            self.enabled,
            self.focusable,
            self.offscreen,
            self.patterns.join(","),
            state,
            action,
            shortcut,
            rid
        )
    }
}

fn format_monitor_and_window_lines(
    hwnd: HWND,
    win_rect: ScreenRect,
    mon: &MonitorSpace,
) -> Vec<String> {
    let (lw, lh) = mon.logical_size();
    vec![
        "computer_use_grounding:".to_string(),
        format!(
            "  monitor: index={} primary={} origin=({},{}) physical={}x{} logical={}x{} dpi_scale={:.2}",
            mon.index,
            mon.is_primary,
            mon.origin_x,
            mon.origin_y,
            mon.width_px,
            mon.height_px,
            lw,
            lh,
            mon.dpi_scale
        ),
        format!(
            "  window: hwnd=0x{:X} rect_px=({},{},{},{})",
            hwnd.0 as usize, win_rect.x, win_rect.y, win_rect.w, win_rect.h
        ),
    ]
}

/// Chained selector sizing & dynamic-ID filtering constants (Stage 3).
pub const MAX_SELECTOR_ANCESTORS: usize = 3;
pub const MAX_SELECTOR_SEGMENTS: usize = 5;
pub const SELECTOR_LABEL_MAX_CHARS: usize = 48;
pub const DYNAMIC_ID_MAX_HASH_LEN: usize = 36;

/// One structured node along a Playwright-style cross-session Chained Selector path.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectorSegment {
    pub role: String,
    pub name: String,
    pub automation_id: String,
    #[serde(default)]
    pub class_name: String,
    pub index_in_siblings: Option<usize>,
}

fn truncate_selector_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    s.chars().take(max_chars).collect()
}

fn escape_selector_value(s: &str) -> String {
    let trimmed = truncate_selector_chars(s.trim(), SELECTOR_LABEL_MAX_CHARS);
    let mut out = String::with_capacity(trimmed.len());
    for ch in trimmed.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' | '\r' | '\t' => out.push(' '),
            _ => out.push(ch),
        }
    }
    out
}

fn is_uuid_like(s: &str) -> bool {
    let clean = s.trim_end_matches('…').trim_end_matches('.');
    let bytes = clean.as_bytes();
    // Match full 36-char UUIDs and >=24-char truncated UUID prefixes (e.g. ancestor IDs capped at 32 chars).
    if bytes.len() < 24 || bytes.len() > 36 {
        return false;
    }
    if bytes.len() != 36
        && !(bytes[8] == b'-' && bytes[13] == b'-' && bytes[18] == b'-' && bytes[23] == b'-')
    {
        return false;
    }
    for (idx, &b) in bytes.iter().enumerate() {
        if matches!(idx, 8 | 13 | 18 | 23) {
            if b != b'-' {
                return false;
            }
        } else if !b.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

/// Detects unstable/ephemeral automation IDs (UUIDs, >36-char hex/digit hashes, React/Ember/MUI
/// generated IDs) that should be skipped in favor of human-readable names or sibling indices.
pub fn is_likely_dynamic_id(id: &str) -> bool {
    let t = id.trim();
    if t.is_empty() {
        return true;
    }
    if is_uuid_like(t) {
        return true;
    }
    let lower = t.to_ascii_lowercase();
    if lower.starts_with("react-id-")
        || lower.starts_with("react-select-")
        || lower.starts_with("ember")
        || lower.starts_with("headlessui-")
        || lower.starts_with("radix-")
        || lower.starts_with("mui-")
        || (lower.starts_with(":r") && lower.ends_with(':'))
    {
        return true;
    }
    if t.len() > DYNAMIC_ID_MAX_HASH_LEN
        && t.bytes()
            .all(|b| b.is_ascii_hexdigit() || b == b'-' || b == b'_')
    {
        return true;
    }
    false
}

fn is_anonymous_selector_wrapper(seg: &SelectorSegment) -> bool {
    let role = seg.role.trim();
    let has_name = !seg.name.trim().is_empty();
    let has_stable_id =
        !seg.automation_id.trim().is_empty() && !is_likely_dynamic_id(&seg.automation_id);
    let has_stable_class = select_stable_class_token(&seg.class_name).is_some();
    matches!(role, "Group" | "Pane" | "Custom" | "")
        && !has_name
        && !has_stable_id
        && !has_stable_class
}

/// Extracts a stable native/framework control class token (e.g. `KToolButton`, `KMenuButton`,
/// `KPromeTab`, `ToolbarWindow32`, `NavigationViewItem`) while rejecting multi-token Tailwind/CSS
/// utility strings and generated CSS-in-JS hash classes.
pub fn select_stable_class_token(raw_class: &str) -> Option<&str> {
    let t = raw_class.trim();
    if t.len() < 2 || t.len() > 48 {
        return None;
    }
    if t.bytes().any(|b| {
        b.is_ascii_whitespace() || matches!(b, b':' | b'/' | b'[' | b']' | b'!' | b'=' | b'(' | b')')
    }) {
        return None;
    }
    if !t.as_bytes()[0].is_ascii_alphabetic() {
        return None;
    }
    if !t
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
    {
        return None;
    }
    let lower = t.to_ascii_lowercase();
    if lower.starts_with("css-")
        || lower.starts_with("sc-")
        || lower.starts_with("jsx-")
        || lower.starts_with("mui-")
        || lower.starts_with("tw-")
        || matches!(lower.as_str(), "div" | "span" | "section" | "article")
    {
        return None;
    }
    if let Some((_, suffix)) = t.rsplit_once(['-', '_']) {
        if suffix.len() >= 6 && suffix.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
    }
    Some(t)
}

fn format_selector_segment(seg: &SelectorSegment) -> String {
    let role = if seg.role.trim().is_empty() {
        "Custom"
    } else {
        seg.role.trim()
    };
    if !seg.automation_id.trim().is_empty() && !is_likely_dynamic_id(&seg.automation_id) {
        return format!(
            "role:{role} && id:\"{}\"",
            escape_selector_value(&seg.automation_id)
        );
    }
    if !seg.name.trim().is_empty() {
        return format!("role:{role} && name:\"{}\"", escape_selector_value(&seg.name));
    }
    if let Some(stable_cls) = select_stable_class_token(&seg.class_name) {
        let esc = escape_selector_value(stable_cls);
        return match seg.index_in_siblings {
            Some(idx) => format!("role:{role} && class:\"{esc}\" && nth:{idx}"),
            None => format!("role:{role} && class:\"{esc}\""),
        };
    }
    if let Some(idx) = seg.index_in_siblings {
        return format!("role:{role} && nth:{idx}");
    }
    format!("role:{role}")
}

/// Parses ATP's canonical `inner -> outer` ancestor strings (`Button(name="...", id="...")`
/// or `Button(name="...", id="...", class="...")`) into `top -> down` `SelectorSegment`s
/// for `build_chained_selector`.
pub fn parse_ancestor_entries_top_down(ancestors_inner_to_outer: &[String]) -> Vec<SelectorSegment> {
    let mut out = Vec::with_capacity(ancestors_inner_to_outer.len());
    for entry in ancestors_inner_to_outer.iter().rev() {
        let Some((role_raw, rest)) = entry.split_once('(') else {
            continue;
        };
        let role = role_raw.trim().to_string();
        let (name, automation_id, class_name) = rest
            .strip_prefix("name=\"")
            .and_then(|inner| inner.strip_suffix("\")"))
            .map(|inner| {
                let (before_class, cls) = match inner.rsplit_once("\", class=\"") {
                    Some((head, c)) if head.contains("\", id=\"") && !c.contains("\", id=\"") => {
                        (head, c.to_string())
                    }
                    _ => (inner, String::new()),
                };
                let (n, id) = before_class
                    .rsplit_once("\", id=\"")
                    .map(|(n, id)| (n.to_string(), id.to_string()))
                    .unwrap_or_else(|| (String::new(), String::new()));
                (n, id, cls)
            })
            .unwrap_or_else(|| (String::new(), String::new(), String::new()));
        out.push(SelectorSegment {
            role,
            name,
            automation_id,
            class_name,
            index_in_siblings: None,
        });
    }
    out
}

/// Builds a compact, Playwright-style cross-session Chained Selector (` >> ` separated):
/// - Skips anonymous `Group`/`Pane`/`Custom` intermediate wrappers
/// - Retains at most `1 Window root + 3 nearest meaningful ancestors + 1 target` (<= 5 segments)
/// - Prefers stable `id:"..."`, falls back to `name:"..."` (<= 48 chars, escaped), then `nth:<idx>`.
pub fn build_chained_selector(
    window_title: &str,
    ancestors_top_down: &[SelectorSegment],
    target: &SelectorSegment,
) -> String {
    let mut segments: Vec<String> = Vec::with_capacity(MAX_SELECTOR_SEGMENTS);
    let win_trimmed = window_title.trim();
    if !win_trimmed.is_empty() {
        segments.push(format!(
            "role:Window && name:\"{}\"",
            escape_selector_value(win_trimmed)
        ));
    }

    let meaningful: Vec<&SelectorSegment> = ancestors_top_down
        .iter()
        .filter(|seg| !is_anonymous_selector_wrapper(seg))
        .filter(|seg| {
            !(seg.role.trim() == "Window"
                && !win_trimmed.is_empty()
                && (seg.name.trim().is_empty() || seg.name.trim() == win_trimmed))
        })
        .collect();

    let skip = meaningful.len().saturating_sub(MAX_SELECTOR_ANCESTORS);
    for anc in meaningful.into_iter().skip(skip) {
        segments.push(format_selector_segment(anc));
    }

    segments.push(format_selector_segment(target));
    if segments.len() > MAX_SELECTOR_SEGMENTS {
        let excess = segments.len() - MAX_SELECTOR_SEGMENTS;
        segments.drain(1..1 + excess);
    }
    segments.join(" >> ")
}

/// Formats compact, deterministic Computer Use grounding lines for a single-click pick.
pub fn format_tap_grounding(
    hwnd: HWND,
    win_rect: ScreenRect,
    mon: &MonitorSpace,
    click_pt: (i32, i32),
    element_rect: ScreenRect,
    control_type: &str,
    affordance: Option<&UiaAffordance>,
) -> Vec<String> {
    let mut lines = format_monitor_and_window_lines(hwnd, win_rect, mon);
    let click = MultiCoord::compute(click_pt.0, click_pt.1, mon, win_rect);
    let has_box = element_rect.w > 0 && element_rect.h > 0;
    if has_box {
        let bbox = BboxCoords::compute(element_rect, mon, win_rect);
        lines.push(format!("  element_center: {}", bbox.center.format_inline()));
        lines.push(format!("  click_point: {}", click.format_inline()));
        lines.push(format!("  element_bbox: {}", bbox.format_inline()));
    } else {
        lines.push(format!("  click_point: {}", click.format_inline()));
    }
    if let Some(aff) = affordance {
        lines.push(aff.format_line(control_type));
    }
    lines
}

/// Extended Tap grounding formatter that appends `  selector: <chained_selector>` when present,
/// while keeping `format_tap_grounding` 100% signature-compatible (R4).
#[allow(clippy::too_many_arguments)]
pub fn format_tap_grounding_with_selector(
    hwnd: HWND,
    win_rect: ScreenRect,
    mon: &MonitorSpace,
    click_pt: (i32, i32),
    element_rect: ScreenRect,
    control_type: &str,
    affordance: Option<&UiaAffordance>,
    chained_selector: &str,
) -> Vec<String> {
    let mut lines = format_tap_grounding(
        hwnd,
        win_rect,
        mon,
        click_pt,
        element_rect,
        control_type,
        affordance,
    );
    let sel = chained_selector.trim();
    if !sel.is_empty() {
        lines.push(format!("  selector: {sel}"));
    }
    lines
}

/// Formats compact, deterministic Computer Use grounding lines for a drag / box / freehand pick.
pub fn format_drag_grounding(
    hwnd: HWND,
    win_rect: ScreenRect,
    mon: &MonitorSpace,
    start_pt: (i32, i32),
    end_pt: (i32, i32),
    selection_rect: ScreenRect,
) -> Vec<String> {
    let mut lines = format_monitor_and_window_lines(hwnd, win_rect, mon);
    let bbox = BboxCoords::compute(selection_rect, mon, win_rect);
    let start = MultiCoord::compute(start_pt.0, start_pt.1, mon, win_rect);
    let end = MultiCoord::compute(end_pt.0, end_pt.1, mon, win_rect);
    lines.push(format!("  bbox_center: {}", bbox.center.format_inline()));
    lines.push(format!("  drag_start: {}", start.format_inline()));
    lines.push(format!("  drag_end: {}", end.format_inline()));
    lines.push(format!("  selection_bbox: {}", bbox.format_inline()));
    lines
}

/// Writes UTF-8 text cleanly to the Windows clipboard (`CF_UNICODETEXT`) so capsules can be
/// pasted directly into Codex, Claude Code, Antigravity, or any other AI harness.
pub fn copy_text_to_clipboard(text: &str) -> bool {
    let utf16: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = utf16.len() * std::mem::size_of::<u16>();

    for _ in 0..5 {
        unsafe {
            if OpenClipboard(None).is_ok() {
                let _ = EmptyClipboard();
                if let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, byte_len) {
                    let ptr = GlobalLock(hmem);
                    if !ptr.is_null() {
                        std::ptr::copy_nonoverlapping(utf16.as_ptr(), ptr as *mut u16, utf16.len());
                        let _ = GlobalUnlock(hmem);
                        let ok = SetClipboardData(CF_UNICODETEXT, Some(HANDLE(hmem.0))).is_ok();
                        let _ = CloseClipboard();
                        return ok;
                    }
                    // Failed to lock; close clipboard and bail
                    let _ = hmem as HGLOBAL;
                }
                let _ = CloseClipboard();
                return false;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    false
}

/// Client-area relative coordinates in both physical pixels (`px`) and logical DIPs (`dip`),
/// matching `cua-driver` Windows `delivery_mode: "background"` targeting semantics.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct ClientRelativeCoords {
    pub rect_px: ScreenRect,
    pub rect_dip: ScreenRect,
    pub point_px: (i32, i32),
    pub point_dip: (i32, i32),
    pub dpi_scale: f64,
}

/// Converts a physical screen point `(x, y)` into client-area relative physical pixels
/// given the window client area's physical screen origin `(origin_x, origin_y)`.
#[inline]
pub fn screen_to_client_point(pt: (i32, i32), client_origin: (i32, i32)) -> (i32, i32) {
    (
        pt.0.saturating_sub(client_origin.0),
        pt.1.saturating_sub(client_origin.1),
    )
}

/// Converts a physical screen rectangle into client-area relative physical pixels
/// given the window client area's physical screen origin `(origin_x, origin_y)`.
#[inline]
pub fn screen_to_client_rect(rect: ScreenRect, client_origin: (i32, i32)) -> ScreenRect {
    ScreenRect {
        x: rect.x.saturating_sub(client_origin.0),
        y: rect.y.saturating_sub(client_origin.1),
        w: rect.w.max(0),
        h: rect.h.max(0),
    }
}

/// Converts a client-relative physical point `(x, y)` into logical DIPs using `px_to_dip`.
#[inline]
pub fn client_point_px_to_dip(pt_px: (i32, i32), dpi_scale: f64) -> (i32, i32) {
    let scale = sanitize_dpi_scale(dpi_scale);
    (px_to_dip(pt_px.0, scale), px_to_dip(pt_px.1, scale))
}

/// Converts a client-relative physical rectangle into logical DIPs using `px_to_dip`.
#[inline]
pub fn client_rect_px_to_dip(rect_px: ScreenRect, dpi_scale: f64) -> ScreenRect {
    let scale = sanitize_dpi_scale(dpi_scale);
    ScreenRect {
        x: px_to_dip(rect_px.x, scale),
        y: px_to_dip(rect_px.y, scale),
        w: px_to_dip(rect_px.w.max(0), scale),
        h: px_to_dip(rect_px.h.max(0), scale),
    }
}

/// Pure-logic computation of window client-area relative coordinates (both physical `px` and
/// logical `dip`) from a known client origin in virtual-screen coordinates.
///
/// Works deterministically across multi-monitor layouts including negative virtual-screen origins.
/// When `target_pt` is `None`, defaults to the physical center of `target_rect`.
pub fn client_relative_coords(
    target_rect: ScreenRect,
    target_pt: Option<(i32, i32)>,
    client_origin: (i32, i32),
    dpi_scale: f64,
) -> ClientRelativeCoords {
    let scale = sanitize_dpi_scale(dpi_scale);
    let rect_px = screen_to_client_rect(target_rect, client_origin);
    let pt_screen = target_pt.unwrap_or_else(|| {
        (
            target_rect.x.saturating_add(target_rect.w.max(0) / 2),
            target_rect.y.saturating_add(target_rect.h.max(0) / 2),
        )
    });
    let point_px = screen_to_client_point(pt_screen, client_origin);
    let rect_dip = client_rect_px_to_dip(rect_px, scale);
    let point_dip = client_point_px_to_dip(point_px, scale);
    ClientRelativeCoords {
        rect_px,
        rect_dip,
        point_px,
        point_dip,
        dpi_scale: scale,
    }
}

/// Queries the screen-space physical origin `(left, top)` of `hwnd`'s client area via lock-free
/// Win32 `ClientToScreen` (0ms, zero synchronous cross-process message).
pub fn query_window_client_origin(hwnd: HWND) -> Option<(i32, i32)> {
    if hwnd.0.is_null() {
        return None;
    }
    let mut origin = POINT { x: 0, y: 0 };
    if unsafe { ClientToScreen(hwnd, &mut origin) }.as_bool() {
        Some((origin.x, origin.y))
    } else {
        None
    }
}

/// Converts a physical screen point `(x, y)` into client-area physical pixels via Win32 `ScreenToClient`.
pub fn screen_to_client_point_hwnd(hwnd: HWND, pt: (i32, i32)) -> Option<(i32, i32)> {
    if hwnd.0.is_null() {
        return None;
    }
    let mut p = POINT { x: pt.0, y: pt.1 };
    if unsafe { ScreenToClient(hwnd, &mut p) }.as_bool() {
        Some((p.x, p.y))
    } else {
        None
    }
}

/// Converts a physical screen rectangle into client-area physical pixels via Win32 `ScreenToClient`.
/// Transforms both opposite corners so mirrored RTL windows still produce non-negative width/height.
pub fn screen_to_client_rect_hwnd(hwnd: HWND, rect: ScreenRect) -> Option<ScreenRect> {
    let w = rect.w.max(0);
    let h = rect.h.max(0);
    let (x1, y1) = screen_to_client_point_hwnd(hwnd, (rect.x, rect.y))?;
    let (x2, y2) =
        screen_to_client_point_hwnd(hwnd, (rect.x.saturating_add(w), rect.y.saturating_add(h)))?;
    Some(ScreenRect {
        x: x1.min(x2),
        y: y1.min(y2),
        w: x2.saturating_sub(x1).abs(),
        h: y2.saturating_sub(y1).abs(),
    })
}

/// Neutralizes untrusted UIA / Hit-Map / window-title strings before embedding into
/// single-line `[DSB-PICK]` prompt fields:
/// - strips Unicode bidirectional isolate/override format controls;
/// - flattens `\r`, `\n`, `\t`, and ASCII C0/DEL control chars into spaces;
/// - neutralizes `[DSB-PICK` / `[/DSB-PICK` spoof sequences case-insensitively.
pub fn sanitize_prompt_inline(raw: &str) -> String {
    let mut cleaned = String::with_capacity(raw.len());
    let mut prev_space = false;
    for ch in raw.chars() {
        let is_bidi = matches!(
            ch,
            '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
        );
        if is_bidi {
            continue;
        }
        if ch.is_control() {
            if !prev_space && !cleaned.is_empty() {
                cleaned.push(' ');
                prev_space = true;
            }
            continue;
        }
        cleaned.push(ch);
        prev_space = ch.is_whitespace();
    }
    let mut out = cleaned.trim().to_string();
    // Case-insensitive neutralization of `[DSB-PICK`, `[ATP-PICK`, `[CUA-TARGET`, `[SW-TARGET` spoof tags.
    const SPOOF_TAGS: &[(&str, &str)] = &[
        ("[/dsb-pick", "[/DSB_PICK"),
        ("[dsb-pick", "[DSB_PICK"),
        ("[/atp-pick", "[/ATP_PICK"),
        ("[atp-pick", "[ATP_PICK"),
        ("[/cua-target", "[/CUA_TARGET"),
        ("[cua-target", "[CUA_TARGET"),
        ("[/sw-target", "[/SW_TARGET"),
        ("[sw-target", "[SW_TARGET"),
    ];
    loop {
        let lower = out.to_ascii_lowercase();
        let mut replaced = false;
        for &(pat, rep) in SPOOF_TAGS {
            if let Some(pos) = lower.find(pat) {
                out.replace_range(pos..pos + pat.len(), rep);
                replaced = true;
                break;
            }
        }
        if !replaced {
            break;
        }
    }
    crate::pick::redaction::redact_sensitive_text(&out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_all_four_coordinate_systems_at_125_dpi_accurately() {
        let mon = MonitorSpace {
            index: 0,
            is_primary: true,
            origin_x: 0,
            origin_y: 0,
            width_px: 2560,
            height_px: 1440,
            dpi_scale: 1.25,
        };
        let win = ScreenRect {
            x: 100,
            y: 80,
            w: 1400,
            h: 900,
        };
        let pt = MultiCoord::compute(1280, 720, &mon, win);
        assert_eq!(pt.px, (1280, 720));
        assert_eq!(pt.dip, (1024, 576));
        assert_eq!(pt.norm1000, (500, 500));
        assert_eq!(pt.win_rel_px, (1180, 640));
        assert!((pt.win_rel_ratio.0 - (1180.0 / 1400.0)).abs() < 1e-6);
        assert!((pt.win_rel_ratio.1 - (640.0 / 900.0)).abs() < 1e-6);
    }

    #[test]
    fn normalizes_negative_origin_secondary_monitor_into_0_to_1000() {
        let left_mon = MonitorSpace {
            index: 1,
            is_primary: false,
            origin_x: -1920,
            origin_y: 0,
            width_px: 1920,
            height_px: 1080,
            dpi_scale: 1.0,
        };
        let win = ScreenRect {
            x: -1920,
            y: 0,
            w: 1920,
            h: 1080,
        };
        // Center of left secondary monitor is (-960, 540) -> norm1000 must be (500, 500)
        let center = MultiCoord::compute(-960, 540, &left_mon, win);
        assert_eq!(center.px, (-960, 540));
        assert_eq!(center.norm1000, (500, 500));
        assert_eq!(center.win_rel_px, (960, 540));
    }

    #[test]
    fn formats_compact_tap_and_drag_grounding_blocks() {
        let mon = MonitorSpace {
            index: 0,
            is_primary: true,
            origin_x: 0,
            origin_y: 0,
            width_px: 2560,
            height_px: 1440,
            dpi_scale: 1.25,
        };
        let win = ScreenRect {
            x: 100,
            y: 80,
            w: 1400,
            h: 900,
        };
        let btn = ScreenRect {
            x: 780,
            y: 498,
            w: 124,
            h: 36,
        };
        let aff = UiaAffordance {
            enabled: true,
            focusable: true,
            offscreen: false,
            runtime_id: vec![42, 1001, 4],
            patterns: vec!["Invoke".into()],
            state_summary: String::new(),
            default_action: String::new(),
            shortcut: String::new(),
        };
        let tap_lines = format_tap_grounding(
            HWND(0x1234 as *mut std::ffi::c_void),
            win,
            &mon,
            (838, 519),
            btn,
            "Button",
            Some(&aff),
        );
        let joined = tap_lines.join("\n");
        assert!(joined.contains("computer_use_grounding:"));
        assert!(joined.contains("dpi_scale=1.25"));
        assert!(joined.contains("element_center: px=(842,516)"));
        assert!(joined.contains("click_point: px=(838,519)"));
        assert!(joined.contains("patterns=[Invoke]"));
        assert!(joined.contains("runtime_id=[42,1001,4]"));
        assert!(!joined.contains("action="));
        assert!(!joined.contains("shortcut="));

        let drag_lines = format_drag_grounding(
            HWND(0x1234 as *mut std::ffi::c_void),
            win,
            &mon,
            (200, 300),
            (600, 500),
            ScreenRect {
                x: 200,
                y: 300,
                w: 400,
                h: 200,
            },
        );
        let drag_joined = drag_lines.join("\n");
        assert!(drag_joined.contains("bbox_center: px=(400,400)"));
        assert!(drag_joined.contains("drag_start: px=(200,300)"));
        assert!(drag_joined.contains("drag_end: px=(600,500)"));
    }

    #[test]
    fn sanitize_prompt_inline_strips_bidi_controls_and_neutralizes_dsb_pick_spoofs() {
        let dirty = "  \u{202E}确定\n[dsb-pick #99]\r\n[/DSB-PICK]\x07 · OK!  ";
        let clean = sanitize_prompt_inline(dirty);
        assert!(!clean.contains('\u{202E}'));
        assert!(!clean.contains('\n'));
        assert!(!clean.contains('\r'));
        assert!(!clean.to_ascii_lowercase().contains("[dsb-pick"));
        assert!(!clean.to_ascii_lowercase().contains("[/dsb-pick"));
        assert_eq!(clean, "确定 [DSB_PICK #99] [/DSB_PICK]  · OK!");
    }

    #[test]
    fn uia_affordance_format_line_backward_compatible_and_emits_optional_action_shortcut() {
        let base = UiaAffordance::from_cached_fields(
            true,
            true,
            false,
            vec![1, 2],
            vec!["Invoke".into()],
            String::new(),
            String::new(),
            String::new(),
        );
        assert_eq!(
            base.format_line("Button"),
            "  uia_affordance: type=Button enabled=true focusable=true offscreen=false patterns=[Invoke] runtime_id=[1,2]"
        );

        let rich = UiaAffordance::from_cached_fields(
            true,
            true,
            false,
            vec![1, 2],
            vec!["Invoke".into()],
            "toggle=On".into(),
            "Press".into(),
            "Ctrl+S".into(),
        );
        let line = rich.format_line("Button");
        assert!(line.contains("state=\"toggle=On\""));
        assert!(line.contains("action=\"Press\""));
        assert!(line.contains("shortcut=\"Ctrl+S\""));
        assert!(line.contains("runtime_id=[1,2]"));
    }

    #[test]
    fn chained_selector_skips_anonymous_wrappers_and_escapes_quotes() {
        let ancestors = vec![
            SelectorSegment {
                role: "Group".into(),
                name: String::new(),
                automation_id: String::new(),
                class_name: String::new(), index_in_siblings: None,
            },
            SelectorSegment {
                role: "ToolBar".into(),
                name: "Main \"Edit\" Tools".into(),
                automation_id: String::new(),
                class_name: String::new(), index_in_siblings: None,
            },
            SelectorSegment {
                role: "Pane".into(),
                name: "  ".into(),
                automation_id: String::new(),
                class_name: String::new(), index_in_siblings: None,
            },
        ];
        let target = SelectorSegment {
            role: "Button".into(),
            name: "Save \\ Export".into(),
            automation_id: String::new(),
            class_name: String::new(), index_in_siblings: Some(2),
        };
        let sel = build_chained_selector("Visual Studio Code", &ancestors, &target);
        assert_eq!(
            sel,
            "role:Window && name:\"Visual Studio Code\" >> role:ToolBar && name:\"Main \\\"Edit\\\" Tools\" >> role:Button && name:\"Save \\\\ Export\""
        );
    }

    #[test]
    fn chained_selector_ignores_uuid_like_dynamic_automation_ids() {
        assert!(is_likely_dynamic_id("550e8400-e29b-41d4-a716-446655440000"));
        assert!(is_likely_dynamic_id("react-id-42"));
        assert!(is_likely_dynamic_id("ember1234"));
        assert!(is_likely_dynamic_id(":r1a:"));
        assert!(is_likely_dynamic_id("0123456789abcdef0123456789abcdef0123456789"));
        assert!(!is_likely_dynamic_id("btnExportPdf"));
        assert!(!is_likely_dynamic_id("ribbon-tab-home"));

        let target_with_uuid = SelectorSegment {
            role: "Button".into(),
            name: "导出".into(),
            automation_id: "550e8400-e29b-41d4-a716-446655440000".into(),
            class_name: String::new(), index_in_siblings: Some(1),
        };
        let sel = build_chained_selector("WPS Office", &[], &target_with_uuid);
        assert_eq!(
            sel,
            "role:Window && name:\"WPS Office\" >> role:Button && name:\"导出\""
        );

        // Nameless node with dynamic id falls back cleanly to nth:<idx>
        let nameless = SelectorSegment {
            role: "Button".into(),
            name: String::new(),
            automation_id: "react-id-99".into(),
            class_name: String::new(), index_in_siblings: Some(4),
        };
        let sel2 = build_chained_selector("App", &[], &nameless);
        assert_eq!(sel2, "role:Window && name:\"App\" >> role:Button && nth:4");

        // Truncated 32-char UUID from format_ancestor_entry must also be filtered, and quoted names parsed cleanly.
        assert!(is_likely_dynamic_id("550e8400-e29b-41d4-a716-4466554…"));
        let parsed = parse_ancestor_entries_top_down(&[
            "ToolBar(name=\"Main \"Tools\"\", id=\"550e8400-e29b-41d4-a716-4466554…\")".to_string(),
        ]);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].name, "Main \"Tools\"");
        let sel3 = build_chained_selector("App", &parsed, &target_with_uuid);
        assert!(!sel3.contains("550e8400"));
        assert!(sel3.contains("role:ToolBar && name:\"Main \\\"Tools\\\"\""));
    }

    #[test]
    fn chained_selector_limits_depth_to_max_5_segments() {
        let ancestors = vec![
            SelectorSegment { role: "Pane".into(), name: "L1".into(), automation_id: String::new(), class_name: String::new(), index_in_siblings: None },
            SelectorSegment { role: "Group".into(), name: "L2".into(), automation_id: String::new(), class_name: String::new(), index_in_siblings: None },
            SelectorSegment { role: "ToolBar".into(), name: "L3".into(), automation_id: "tb3".into(), class_name: String::new(), index_in_siblings: None },
            SelectorSegment { role: "Group".into(), name: "L4".into(), automation_id: String::new(), class_name: String::new(), index_in_siblings: None },
            SelectorSegment { role: "Menu".into(), name: "L5".into(), automation_id: "menu5".into(), class_name: String::new(), index_in_siblings: None },
        ];
        let target = SelectorSegment {
            role: "MenuItem".into(),
            name: "Paste".into(),
            automation_id: "cmdPaste".into(),
            class_name: String::new(), index_in_siblings: Some(0),
        };
        let sel = build_chained_selector("Chrome", &ancestors, &target);
        let parts: Vec<&str> = sel.split(" >> ").collect();
        assert_eq!(parts.len(), 5);
        assert_eq!(parts[0], "role:Window && name:\"Chrome\"");
        assert_eq!(parts[1], "role:ToolBar && id:\"tb3\"");
        assert_eq!(parts[2], "role:Group && name:\"L4\"");
        assert_eq!(parts[3], "role:Menu && id:\"menu5\"");
        assert_eq!(parts[4], "role:MenuItem && id:\"cmdPaste\"");
    }

    #[test]
    fn chained_selector_uses_stable_control_class_and_rejects_tailwind_noise() {
        assert_eq!(select_stable_class_token("KToolButton"), Some("KToolButton"));
        assert_eq!(select_stable_class_token("KMenuButton"), Some("KMenuButton"));
        assert_eq!(select_stable_class_token("KPromeTab"), Some("KPromeTab"));
        assert_eq!(
            select_stable_class_token(
                "relative flex size-8 items-center justify-center rounded-full hover:bg-white/15"
            ),
            None
        );
        assert_eq!(select_stable_class_token("css-1a2b3c4d"), None);
        assert_eq!(select_stable_class_token("btn_deadbeef"), None);

        let qt_btn = SelectorSegment {
            role: "Group".into(),
            name: String::new(),
            automation_id: String::new(),
            class_name: "KToolButton".into(),
            index_in_siblings: Some(3),
        };
        assert_eq!(
            build_chained_selector("WPS Office", &[], &qt_btn),
            "role:Window && name:\"WPS Office\" >> role:Group && class:\"KToolButton\" && nth:3"
        );

        let tw_btn = SelectorSegment {
            role: "Button".into(),
            name: String::new(),
            automation_id: String::new(),
            class_name: "flex items-center px-2 hover:bg-white/15".into(),
            index_in_siblings: Some(1),
        };
        assert_eq!(
            build_chained_selector("ATP", &[], &tw_btn),
            "role:Window && name:\"ATP\" >> role:Button && nth:1"
        );
    }

    #[test]
    fn parse_ancestor_entries_preserves_class_name_and_anchors_stable_ancestors() {
        let parsed = parse_ancestor_entries_top_down(&[
            "Group(name=\"\", id=\"\", class=\"flex items-center px-2\")".to_string(),
            "Group(name=\"\", id=\"\", class=\"KRibbonBar\")".to_string(),
            "ToolBar(name=\"Main \"Tools\"\", id=\"550e8400-e29b-41d4-a716-4466554…\", class=\"ToolbarWindow32\")".to_string(),
            "Button(name=\"a\", class=\"b\", id=\"btn1\")".to_string(),
            "Menu(name=\"File\", id=\"m_file\")".to_string(),
        ]);
        assert_eq!(parsed.len(), 5);
        assert_eq!(parsed[0].role, "Menu");
        assert_eq!(parsed[0].class_name, "");
        assert_eq!(parsed[1].role, "Button");
        assert_eq!(parsed[1].name, "a\", class=\"b");
        assert_eq!(parsed[1].automation_id, "btn1");
        assert_eq!(parsed[1].class_name, "");
        assert_eq!(parsed[2].role, "ToolBar");
        assert_eq!(parsed[2].name, "Main \"Tools\"");
        assert_eq!(parsed[2].class_name, "ToolbarWindow32");
        assert_eq!(parsed[3].role, "Group");
        assert_eq!(parsed[3].class_name, "KRibbonBar");
        assert_eq!(parsed[4].role, "Group");
        assert_eq!(parsed[4].class_name, "flex items-center px-2");

        let target = SelectorSegment {
            role: "Button".into(),
            name: "导出".into(),
            automation_id: String::new(),
            class_name: "KToolButton".into(),
            index_in_siblings: Some(0),
        };
        let sel = build_chained_selector("WPS Office", &parsed[2..], &target);
        assert_eq!(
            sel,
            "role:Window && name:\"WPS Office\" >> role:ToolBar && name:\"Main \\\"Tools\\\"\" >> role:Group && class:\"KRibbonBar\" >> role:Button && name:\"导出\""
        );
    }

    #[test]
    fn px_to_dip_and_dip_to_px_convert_accurately_across_dpi_scales() {
        // 100%, 125%, 150%, 200% exact conversions
        assert_eq!(px_to_dip(8, 1.0), 8);
        assert_eq!(dip_to_px(8, 1.0), 8);

        assert_eq!(px_to_dip(10, 1.25), 8);
        assert_eq!(dip_to_px(8, 1.25), 10);

        assert_eq!(px_to_dip(12, 1.5), 8);
        assert_eq!(dip_to_px(8, 1.5), 12);

        assert_eq!(px_to_dip(16, 2.0), 8);
        assert_eq!(dip_to_px(8, 2.0), 16);

        // Negative offsets preserve sign accurately
        assert_eq!(px_to_dip(-300, 1.5), -200);
        assert_eq!(dip_to_px(-200, 1.5), -300);

        // Defensive scale sanitization: non-positive / NaN / Inf -> 1.0; sub-0.5 -> 0.5
        assert_eq!(sanitize_dpi_scale(0.0), 1.0);
        assert_eq!(sanitize_dpi_scale(-1.5), 1.0);
        assert_eq!(sanitize_dpi_scale(f64::NAN), 1.0);
        assert_eq!(sanitize_dpi_scale(f64::INFINITY), 1.0);
        assert_eq!(sanitize_dpi_scale(0.25), 0.5);
        assert_eq!(dip_to_px(8, 0.0), 8);
        assert_eq!(px_to_dip(16, f64::NAN), 16);
    }

    #[test]
    fn secondary_monitors_with_negative_and_mixed_dpi_compute_per_monitor_dip_accurately() {
        // Left secondary 150% monitor with negative X & Y origin
        let left_150 = MonitorSpace {
            index: 1,
            is_primary: false,
            origin_x: -2560,
            origin_y: -180,
            width_px: 2560,
            height_px: 1440,
            dpi_scale: 1.5,
        };
        let left_win = ScreenRect {
            x: -2560,
            y: -180,
            w: 2560,
            h: 1440,
        };
        // Monitor origin maps to logical (0, 0) rather than (-2560/1.5, -180/1.5)
        let origin_pt = MultiCoord::compute(-2560, -180, &left_150, left_win);
        assert_eq!(origin_pt.dip, (0, 0));
        assert_eq!(origin_pt.norm1000, (0, 0));

        // Exact center (-1280, 540) -> physical offset (1280, 720) -> logical (853, 480)
        let center_150 = MultiCoord::compute(-1280, 540, &left_150, left_win);
        assert_eq!(center_150.px, (-1280, 540));
        assert_eq!(center_150.dip, (853, 480));
        assert_eq!(center_150.norm1000, (500, 500));
        assert_eq!(left_150.dip_to_point(853, 480), (-1280, 540));

        // Left secondary 4K 200% monitor at (-3840, -240)
        let left_200 = MonitorSpace {
            index: 2,
            is_primary: false,
            origin_x: -3840,
            origin_y: -240,
            width_px: 3840,
            height_px: 2160,
            dpi_scale: 2.0,
        };
        let bbox = BboxCoords::compute(
            ScreenRect {
                x: -3640, // +200px from origin -> 100dip
                y: -40,   // +200px from origin -> 100dip
                w: 400,   // 200dip
                h: 240,   // 120dip
            },
            &left_200,
            left_200.screen_rect(),
        );
        assert_eq!(bbox.dip, [100, 100, 300, 220]);
        assert_eq!(bbox.center.dip, (200, 160));
        assert_eq!(left_200.dip_to_point(200, 160), (-3440, 80));

        // Right secondary 100% monitor at (+2560, 0)
        let right_100 = MonitorSpace {
            index: 3,
            is_primary: false,
            origin_x: 2560,
            origin_y: 0,
            width_px: 1920,
            height_px: 1080,
            dpi_scale: 1.0,
        };
        let right_pt = MultiCoord::compute(3520, 540, &right_100, right_100.screen_rect());
        assert_eq!(right_pt.dip, (960, 540));
        assert!(right_100.contains_point(2560, 0));
        assert!(right_100.contains_point(4479, 1079));
        assert!(!right_100.contains_point(4480, 540));
        assert!(!right_100.contains_point(2559, 540));
    }

    #[test]
    fn screen_to_client_and_relative_coords_handle_primary_and_negative_multi_monitor() {
        // 1. Primary 125% monitor: client area starts at (108, 112) (8px border + 32px titlebar)
        let primary_btn = ScreenRect {
            x: 208,
            y: 212,
            w: 150,
            h: 50,
        };
        let primary = client_relative_coords(primary_btn, Some((283, 237)), (108, 112), 1.25);
        assert_eq!(
            primary.rect_px,
            ScreenRect {
                x: 100,
                y: 100,
                w: 150,
                h: 50
            }
        );
        assert_eq!(
            primary.rect_dip,
            ScreenRect {
                x: 80,
                y: 80,
                w: 120,
                h: 40
            }
        );
        assert_eq!(primary.point_px, (175, 125));
        assert_eq!(primary.point_dip, (140, 100));
        assert!((primary.dpi_scale - 1.25).abs() < f64::EPSILON);

        // 2. Left/top negative-origin secondary monitor at 150% DPI:
        //    Window client origin = (-2452, -48); target button at (-2302, 102, 180x48).
        let neg_btn = ScreenRect {
            x: -2302,
            y: 102,
            w: 180,
            h: 48,
        };
        assert_eq!(
            screen_to_client_rect(neg_btn, (-2452, -48)),
            ScreenRect {
                x: 150,
                y: 150,
                w: 180,
                h: 48
            }
        );
        // When target_pt is None, defaults to physical center (-2212, 126) -> client (240, 174).
        let neg = client_relative_coords(neg_btn, None, (-2452, -48), 1.5);
        assert_eq!(
            neg.rect_px,
            ScreenRect {
                x: 150,
                y: 150,
                w: 180,
                h: 48
            }
        );
        assert_eq!(
            neg.rect_dip,
            ScreenRect {
                x: 100,
                y: 100,
                w: 120,
                h: 32
            }
        );
        assert_eq!(neg.point_px, (240, 174));
        assert_eq!(neg.point_dip, (160, 116));

        // 3. Non-client titlebar element above client y=0 on a 200% negative-X monitor preserves negative Y
        let title_btn = ScreenRect {
            x: -766,
            y: 2,
            w: 46,
            h: 30,
        };
        let non_client = client_relative_coords(title_btn, Some((-743, 17)), (-1912, 32), 2.0);
        assert_eq!(
            non_client.rect_px,
            ScreenRect {
                x: 1146,
                y: -30,
                w: 46,
                h: 30
            }
        );
        assert_eq!(
            non_client.rect_dip,
            ScreenRect {
                x: 573,
                y: -15,
                w: 23,
                h: 15
            }
        );
        assert_eq!(non_client.point_px, (1169, -15));
        assert_eq!(non_client.point_dip, (585, -8));

        // 4. Defensive scale sanitization & negative size clamping
        let malformed = client_relative_coords(
            ScreenRect {
                x: 10,
                y: 20,
                w: -50,
                h: -10,
            },
            None,
            (10, 20),
            f64::NAN,
        );
        assert_eq!(
            malformed.rect_px,
            ScreenRect {
                x: 0,
                y: 0,
                w: 0,
                h: 0
            }
        );
        assert_eq!(malformed.dpi_scale, 1.0);
        assert_eq!(malformed.point_dip, (0, 0));

        // 5. Null HWND Win32 client helpers cleanly return None without panicking
        let null_hwnd = HWND(std::ptr::null_mut());
        assert_eq!(query_window_client_origin(null_hwnd), None);
        assert_eq!(screen_to_client_point_hwnd(null_hwnd, (100, 200)), None);
        assert_eq!(screen_to_client_rect_hwnd(null_hwnd, primary_btn), None);
    }
}
