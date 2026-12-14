mod blue_selection;
mod office_flow;
mod red_flow;
mod solidworks_flow;

pub use blue_selection::*;
use office_flow::*;
pub use red_flow::*;
pub use solidworks_flow::*;

pub mod adapters;
pub mod annotation_store;
pub mod brush_scan;
pub mod enricher;
pub mod frozen_session;
pub mod fs_meta;
pub mod grounding;
pub mod hitmap;
pub mod hover_diff;
pub mod overlay_marks;
pub mod probe;
pub mod process;
pub mod profile;
pub mod rebrush;
pub mod redaction;
pub mod scout;
pub mod self_heal;
pub mod tree_snapshot;
pub mod types;
pub mod uia_fast;
pub mod uia_logic;
pub mod fusion;
pub mod win32_controls;
pub mod winrt_ocr;
pub mod canvas_nodes;
pub mod context_tree;
pub mod cua_bridge;

pub use types::*;

use crate::captures::{
    capture_target_window_bitblt, save_blue_dual_captures, save_dual_captures_with_geometry,
    save_red_dual_captures, CaptureAnnotationColor, RawScreenCapture, ScreenRect,
};
use crate::config::OutputTarget;
use crate::hooks::PenButton;
use crate::pick::adapters::office::{self, OfficeAppKind};
use crate::pick::adapters::{autocad_com, ppt_com, solidworks, visio_com, word_com};
use crate::pick::adapters::{collect_deep_adapter_outputs, AdapterContext};
use crate::pick::fs_meta::{format_human_bytes, inspect_path_metadata};
use crate::pick::grounding::{BboxCoords, MonitorSpace, UiaAffordance};
use crate::pick::process::inspect_process;
use crate::window::get_hwnd_class_name;
use crate::AppShared;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use tauri::{AppHandle, Emitter, Manager};
use uiautomation::patterns::UITextPattern;
use uiautomation::types::{
    ControlType, Handle as UiaHandle, Point as UiaPoint, TextPatternRangeEndpoint, TextUnit,
    UIProperty,
};
use uiautomation::{UIAutomation, UIElement, UITreeWalker};
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetForegroundWindow, GetLayeredWindowAttributes, GetTopWindow, GetWindow,
    GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, WindowFromPoint, GA_ROOT, GA_ROOTOWNER, GWL_EXSTYLE, GW_HWNDNEXT, GW_OWNER,
    LAYERED_WINDOW_ATTRIBUTES_FLAGS, LWA_ALPHA, WS_EX_LAYERED, WS_EX_TRANSPARENT,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiaElementInfo {
    pub name: String,
    pub control_type: String,
    pub control_type_id: i32,
    pub automation_id: String,
    pub class_name: String,
    pub value: String,
    pub help_text: String,
    pub text_snippet: String,
    pub rect: ScreenRect,
    pub sibling_index: usize,
    pub ancestors: Vec<String>,
    pub is_root_or_empty: bool,
    #[serde(default)]
    pub affordance: Option<UiaAffordance>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub legacy_default_action: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub shortcut_key: String,
    #[serde(default)]
    pub is_offscreen: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub chained_selector: String,
}

impl Default for UiaElementInfo {
    fn default() -> Self {
        Self {
            name: String::new(),
            control_type: String::new(),
            control_type_id: 0,
            automation_id: String::new(),
            class_name: String::new(),
            value: String::new(),
            help_text: String::new(),
            text_snippet: String::new(),
            rect: ScreenRect {
                x: 0,
                y: 0,
                w: 0,
                h: 0,
            },
            sibling_index: 0,
            ancestors: Vec::new(),
            is_root_or_empty: false,
            affordance: None,
            legacy_default_action: String::new(),
            shortcut_key: String::new(),
            is_offscreen: false,
            chained_selector: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapsuleQuoteSummary {
    pub label: String,
    pub title: String,
    pub detail: String,
    pub body: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapsulePayload {
    pub text: String,
    pub summary: CapsuleQuoteSummary,
}

pub fn clean_uia_variant_string(raw: &str) -> String {
    let trimmed = raw.trim();
    if matches!(trimmed, "" | "EMPTY" | "NULL" | "null" | "STRING()") {
        return String::new();
    }
    if let Some(inner) = trimmed
        .strip_prefix("STRING(")
        .and_then(|s| s.strip_suffix(')'))
    {
        return inner.trim().to_string();
    }
    trimmed.to_string()
}

pub fn circled_badge(n: usize) -> String {
    const CIRCLED: &[&str] = &[
        "①", "②", "③", "④", "⑤", "⑥", "⑦", "⑧", "⑨", "⑩", "⑪", "⑫", "⑬", "⑭", "⑮", "⑯", "⑰", "⑱",
        "⑲", "⑳",
    ];
    if (1..=CIRCLED.len()).contains(&n) {
        CIRCLED[n - 1].to_string()
    } else {
        format!("#{n}")
    }
}

pub use crate::win32_util::window_title_text as get_window_title;

pub fn should_skip_overlay_window(
    ex_style: isize,
    is_lwa_zero_alpha: bool,
    class_name: &str,
    is_foreground: bool,
) -> bool {
    // Any click-through overlay (NVIDIA GeForce Overlay, DeepSeek Bar Overlay, Game Bar, etc.)
    if (ex_style & (WS_EX_TRANSPARENT.0 as isize)) != 0 {
        return true;
    }
    // Invisible layered window (alpha == 0)
    if is_lwa_zero_alpha {
        return true;
    }
    // Known full-screen GPU / HUD overlay classes when passive (not foreground)
    if !is_foreground && class_name.eq_ignore_ascii_case("CEF-OSC-WIDGET") {
        return true;
    }
    false
}

unsafe fn is_window_passive_overlay(hwnd: HWND, fg_hwnd: HWND) -> bool {
    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
    let mut zero_alpha = false;
    if (ex & (WS_EX_LAYERED.0 as isize)) != 0 {
        let mut cr_key = COLORREF(0);
        let mut alpha = 255u8;
        let mut flags = LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
        if GetLayeredWindowAttributes(hwnd, Some(&mut cr_key), Some(&mut alpha), Some(&mut flags))
            .is_ok()
            && (flags.0 & LWA_ALPHA.0) != 0
            && alpha == 0
        {
            zero_alpha = true;
        }
    }
    let cls = get_hwnd_class_name(hwnd);
    should_skip_overlay_window(ex, zero_alpha, &cls, hwnd == fg_hwnd)
}

static OVERLAY_HWND_RAW: AtomicU64 = AtomicU64::new(0);
static BAR_HWND_RAW: AtomicU64 = AtomicU64::new(0);
static ALLOW_SELF_PICK: AtomicBool = AtomicBool::new(false);
static NEXT_PICK_OVERLAY_ID: AtomicU64 = AtomicU64::new(1);

/// Allocates a process-unique capsule/overlay pick identifier shared by `pen:picked` and `pick-captured`.
pub(super) fn next_pick_capsule_id(n: usize) -> String {
    let seq = NEXT_PICK_OVERLAY_ID.fetch_add(1, Ordering::Relaxed);
    format!("atp-pick-{seq}-{n}")
}

/// Resolves the top-level owning HWND (`GA_ROOTOWNER`) for cross-window overlay scoping.
pub fn resolve_root_owner_hwnd(hwnd: HWND) -> isize {
    if hwnd.0.is_null() {
        return 0;
    }
    let owner = unsafe { GetAncestor(hwnd, GA_ROOTOWNER) };
    if !owner.0.is_null() {
        owner.0 as isize
    } else {
        hwnd.0 as isize
    }
}

/// Pure classifier for Windows shell/taskbar surfaces whose hover must not wipe target highlights.
pub fn is_overlay_neutral_shell_class(class_name: &str) -> bool {
    let cls = class_name.trim().to_ascii_lowercase();
    matches!(
        cls.as_str(),
        "shell_traywnd"
            | "shell_secondarytraywnd"
            | "notifyiconoverflowwindow"
            | "tasklistthumbnailwnd"
            | "tasklistoverlaywnd"
            | "traynotifywnd"
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayWindowOwner {
    OwnApp,
    Neutral,
    External { owner_hwnd: isize, owner_pid: u32 },
}

/// Pure classifier deciding whether a hovered/foreground window switches the active overlay scope.
#[allow(clippy::too_many_arguments)]
pub fn classify_overlay_window_owner(
    owner_hwnd: isize,
    target_pid: u32,
    own_pid: u32,
    class_name: &str,
    title: &str,
    win_rect: ScreenRect,
    has_owner: bool,
    owner_rect: Option<ScreenRect>,
    last_external_owner: Option<(isize, u32)>,
) -> OverlayWindowOwner {
    if target_pid == 0 || owner_hwnd == 0 {
        return OverlayWindowOwner::Neutral;
    }
    if own_pid != 0 && target_pid == own_pid {
        return OverlayWindowOwner::OwnApp;
    }
    if is_overlay_neutral_shell_class(class_name) {
        return OverlayWindowOwner::Neutral;
    }
    let is_same_pid_popup = last_external_owner.map(|(_, pid)| pid) == Some(target_pid)
        && (is_popup_window_class(&class_name.to_ascii_lowercase())
            || is_transient_popup_window(class_name, title, win_rect, has_owner, owner_rect));
    if is_same_pid_popup {
        return OverlayWindowOwner::Neutral;
    }
    OverlayWindowOwner::External {
        owner_hwnd,
        owner_pid: target_pid,
    }
}

/// Returns true when physical `(x, y)` lies inside ATP's own visible floating Bar stage rects.
pub fn is_point_on_own_bar(x: i32, y: i32) -> bool {
    let bar_raw = BAR_HWND_RAW.load(Ordering::Acquire);
    if bar_raw == 0 || !crate::window::is_full_stage_bar_active() {
        return false;
    }
    let bar_hwnd = HWND(bar_raw as usize as *mut std::ffi::c_void);
    unsafe {
        IsWindowVisible(bar_hwnd).as_bool()
            && crate::window::is_point_in_stage_hit_rects(bar_hwnd, POINT { x, y })
    }
}

fn classify_hwnd_for_overlay_owner(
    hwnd: HWND,
    pid: u32,
    title: &str,
    class_name: &str,
    own_pid: u32,
    last_external_owner: Option<(isize, u32)>,
) -> OverlayWindowOwner {
    if hwnd.0.is_null() || pid == 0 {
        return OverlayWindowOwner::Neutral;
    }
    let win_rect = get_window_screen_rect(hwnd);
    let owner_hwnd_raw = resolve_root_owner_hwnd(hwnd);
    let has_owner = owner_hwnd_raw != 0 && owner_hwnd_raw != hwnd.0 as isize;
    let owner_rect = if has_owner {
        Some(get_window_screen_rect(HWND(
            owner_hwnd_raw as usize as *mut std::ffi::c_void,
        )))
    } else {
        None
    };
    classify_overlay_window_owner(
        owner_hwnd_raw,
        pid,
        own_pid,
        class_name,
        title,
        win_rect,
        has_owner,
        owner_rect,
        last_external_owner,
    )
}

/// Resolves the active external app owning screen highlights at `(x, y)`, ignoring ATP's Bar and taskbar chrome.
pub fn resolve_active_external_owner_at(
    x: i32,
    y: i32,
    own_pid: u32,
    last_external_owner: Option<(isize, u32)>,
    last_fg_hwnd: isize,
) -> (Option<(isize, u32)>, isize) {
    let current_fg = unsafe { GetForegroundWindow().0 as isize };
    if is_point_on_own_bar(x, y) {
        return (None, last_fg_hwnd);
    }
    let (root_hwnd, target_pid, win_title, win_class) = resolve_root_window_at(x, y);
    match classify_hwnd_for_overlay_owner(
        root_hwnd,
        target_pid,
        &win_title,
        &win_class,
        own_pid,
        last_external_owner,
    ) {
        OverlayWindowOwner::External {
            owner_hwnd,
            owner_pid,
        } => (Some((owner_hwnd, owner_pid)), current_fg),
        OverlayWindowOwner::Neutral
            if is_overlay_neutral_shell_class(&win_class)
                && current_fg != 0
                && current_fg != last_fg_hwnd =>
        {
            let fg_hwnd = HWND(current_fg as usize as *mut std::ffi::c_void);
            let mut fg_pid = 0u32;
            unsafe {
                GetWindowThreadProcessId(fg_hwnd, Some(&mut fg_pid));
            }
            let fg_title = get_window_title(fg_hwnd);
            let fg_class = get_hwnd_class_name(fg_hwnd);
            match classify_hwnd_for_overlay_owner(
                fg_hwnd,
                fg_pid,
                &fg_title,
                &fg_class,
                own_pid,
                last_external_owner,
            ) {
                OverlayWindowOwner::External {
                    owner_hwnd,
                    owner_pid,
                } => (Some((owner_hwnd, owner_pid)), current_fg),
                _ => (None, current_fg),
            }
        }
        _ => (None, current_fg),
    }
}

/// Attaches synchronized `id` and owner window metadata to a `pen:picked` event payload.
pub(crate) fn enrich_picked_event_payload(
    mut payload: serde_json::Value,
    capsule_id: &str,
    owner_hwnd: isize,
    owner_pid: u32,
    own_pid: u32,
) -> serde_json::Value {
    if let Some(map) = payload.as_object_mut() {
        map.insert("id".to_string(), serde_json::json!(capsule_id));
        map.insert("ownerHwnd".to_string(), serde_json::json!(owner_hwnd));
        map.insert("ownerPid".to_string(), serde_json::json!(owner_pid));
        map.insert(
            "ownerIsOwnApp".to_string(),
            serde_json::json!(own_pid != 0 && owner_pid == own_pid),
        );
    }
    payload
}

/// Enriches and emits `"pen:picked"` to the overlay webview with a shared capsule ID and root-owner HWND.
pub(super) fn emit_overlay_picked(
    app: &AppHandle,
    payload: serde_json::Value,
    capsule_id: &str,
    root_hwnd: HWND,
    target_pid: u32,
) {
    let Some(ov) = app.get_webview_window("overlay") else {
        return;
    };
    let mut owner_hwnd = resolve_root_owner_hwnd(root_hwnd);
    if !root_hwnd.0.is_null() && owner_hwnd == root_hwnd.0 as isize {
        let cls_low = get_hwnd_class_name(root_hwnd).to_ascii_lowercase();
        if is_popup_window_class(&cls_low) {
            let fg = unsafe { GetForegroundWindow() };
            if !fg.0.is_null() {
                let mut fg_pid = 0u32;
                unsafe {
                    GetWindowThreadProcessId(fg, Some(&mut fg_pid));
                }
                if fg_pid == target_pid {
                    let fg_cls = get_hwnd_class_name(fg).to_ascii_lowercase();
                    if !is_popup_window_class(&fg_cls) {
                        owner_hwnd = resolve_root_owner_hwnd(fg);
                    }
                }
            }
        }
    }
    let own_pid = std::process::id();
    let owner_is_own_app = own_pid != 0 && target_pid == own_pid;
    let enriched = enrich_picked_event_payload(payload, capsule_id, owner_hwnd, target_pid, own_pid);
    let _ = ov.emit("pen:picked", enriched.clone());
    overlay_marks::register_pick_mark(capsule_id, owner_hwnd, owner_is_own_app, &enriched);
}

pub fn set_overlay_hwnd(hwnd: HWND) {
    OVERLAY_HWND_RAW.store(hwnd.0 as usize as u64, Ordering::Release);
}

pub fn set_bar_hwnd(hwnd: HWND) {
    BAR_HWND_RAW.store(hwnd.0 as usize as u64, Ordering::Release);
}

pub fn set_allow_self_pick(allow: bool) {
    ALLOW_SELF_PICK.store(allow, Ordering::Release);
}

pub fn allow_self_pick() -> bool {
    ALLOW_SELF_PICK.load(Ordering::Acquire)
}

/// Pure gate deciding whether ATP's own floating-bar stage window must be skipped during pick.
/// Default (`allow_self_pick = false`) ALWAYS skips the bar stage so underlying apps are attributed accurately.
pub fn should_skip_bar_stage_for_pick(is_bar_stage: bool, allow_self_pick: bool) -> bool {
    is_bar_stage && !allow_self_pick
}

fn is_own_overlay_window(hwnd: HWND) -> bool {
    let raw = OVERLAY_HWND_RAW.load(Ordering::Acquire);
    if raw != 0 && hwnd.0 as usize as u64 == raw {
        return true;
    }
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid == std::process::id() {
        let title = get_window_title(hwnd);
        if title == "Anything-to-Prompt Overlay" {
            return true;
        }
    }
    false
}

pub(crate) fn is_own_bar_stage(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    let raw = BAR_HWND_RAW.load(Ordering::Acquire);
    if raw != 0 && hwnd.0 as usize as u64 == raw {
        return true;
    }
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid == std::process::id() {
        let title = get_window_title(hwnd);
        if title != "Anything-to-Prompt Overlay" {
            return true;
        }
    }
    false
}

/// Finds the topmost interactive (non-click-through, non-cloaked) root window at `(x, y)`
/// — automatically passes through Anything-to-Prompt Overlay, ATP's own full-stage Bar window
/// (unless `allow_self_pick` is explicitly enabled), NVIDIA GeForce Overlay (`CEF-OSC-WIDGET`),
/// Game Bar, and any other `WS_EX_TRANSPARENT` HUD.
pub fn resolve_root_window_at(x: i32, y: i32) -> (HWND, u32, String, String) {
    let allow_self = allow_self_pick();
    unsafe {
        let fg_hwnd = GetForegroundWindow();

        // 0. Explicit opt-in self-pick branch (`allow_self_pick == true` only):
        // Never intercept picks by default, otherwise any stale or padded stage hit rect
        // hijacks picks meant for underlying desktop apps (e.g. Edge/VS Code).
        let bar_raw = BAR_HWND_RAW.load(Ordering::Acquire);
        if allow_self && bar_raw != 0 && crate::window::is_full_stage_bar_active() {
            let bar_hwnd = HWND(bar_raw as usize as *mut std::ffi::c_void);
            if IsWindowVisible(bar_hwnd).as_bool()
                && crate::window::is_point_in_stage_hit_rects(bar_hwnd, POINT { x, y })
            {
                let mut pid = 0u32;
                GetWindowThreadProcessId(bar_hwnd, Some(&mut pid));
                if pid != 0 {
                    let title = get_window_title(bar_hwnd);
                    let class_name = get_hwnd_class_name(bar_hwnd);
                    log::info!(
                        "[PICK-ATTR] resolved=bar hwnd=0x{:x} pid={} title=\"{}\" source=step0 allow_self_pick={}",
                        bar_hwnd.0 as usize,
                        pid,
                        title,
                        allow_self
                    );
                    return (bar_hwnd, pid, title, class_name);
                }
            }
        }

        // 1. Fast path: Win32 WindowFromPoint natively skips WS_EX_TRANSPARENT / per-pixel transparent overlays
        let hit = WindowFromPoint(POINT { x, y });
        if !hit.0.is_null() {
            let root = GetAncestor(hit, GA_ROOT);
            let top = if root.0.is_null() { hit } else { root };
            let mut pid = 0u32;
            GetWindowThreadProcessId(top, Some(&mut pid));
            let is_bar = is_own_bar_stage(top);
            if pid != 0
                && !is_own_overlay_window(top)
                && !should_skip_bar_stage_for_pick(is_bar, allow_self)
                && !is_window_passive_overlay(top, fg_hwnd)
            {
                let title = get_window_title(top);
                let class_name = get_hwnd_class_name(top);
                log::debug!(
                    "[PICK-ATTR] resolved={} hwnd=0x{:x} pid={} title=\"{}\" source=step1 allow_self_pick={}",
                    if is_bar { "bar" } else { "external" },
                    top.0 as usize,
                    pid,
                    title,
                    allow_self
                );
                return (top, pid, title, class_name);
            }
        }

        // 2. Z-order fallback walk (skipping our overlay, our full-stage bar unless allow_self_pick,
        // cloaked windows, and all click-through/transparent overlays)
        let mut cur = GetTopWindow(None).unwrap_or_default();
        while !cur.0.is_null() {
            if IsWindowVisible(cur).as_bool() && !IsIconic(cur).as_bool() {
                let mut cloaked: u32 = 0;
                let _ = DwmGetWindowAttribute(
                    cur,
                    DWMWA_CLOAKED,
                    &mut cloaked as *mut _ as *mut _,
                    std::mem::size_of::<u32>() as u32,
                );
                let is_bar = is_own_bar_stage(cur);
                if cloaked == 0
                    && !is_own_overlay_window(cur)
                    && !should_skip_bar_stage_for_pick(is_bar, allow_self)
                    && !is_window_passive_overlay(cur, fg_hwnd)
                {
                    let mut rc = RECT::default();
                    if GetWindowRect(cur, &mut rc).is_ok()
                        && rc.right - rc.left > 4
                        && rc.bottom - rc.top > 4
                        && x >= rc.left
                        && x < rc.right
                        && y >= rc.top
                        && y < rc.bottom
                    {
                        let mut pid = 0u32;
                        GetWindowThreadProcessId(cur, Some(&mut pid));
                        if pid != 0 {
                            let title = get_window_title(cur);
                            let class_name = get_hwnd_class_name(cur);
                            log::debug!(
                                "[PICK-ATTR] resolved={} hwnd=0x{:x} pid={} title=\"{}\" source=step2 allow_self_pick={}",
                                if is_bar { "bar" } else { "external" },
                                cur.0 as usize,
                                pid,
                                title,
                                allow_self
                            );
                            return (cur, pid, title, class_name);
                        }
                    }
                }
            }
            cur = GetWindow(cur, GW_HWNDNEXT).unwrap_or_default();
        }
    }
    (HWND::default(), 0, String::new(), String::new())
}

/// Pure classifier distinguishing transient popup/dropdown/menu/tooltip windows
/// (e.g. `Qt5QWindowPopupSaveBits`, `#32768`, `Net UI Tool Window`, untitled 191x502 dropdowns)
/// from standalone main windows or titled dialogs.
/// Shared pure classifier for Win32/Qt/Office/CAD floating popup & menu window classes.
/// Reused by both `is_transient_popup_window` and `solidworks::is_popup_menu_hwnd` so Hover,
/// Scout, and Tap never disagree on whether a window is a transient popup.
pub fn is_popup_window_class(cls_lower: &str) -> bool {
    let cls = cls_lower.trim();
    cls == "#32768"
        || cls.contains("popup")
        || cls.contains("bcgppopup")
        || cls.contains("menu")
        || cls.contains("dropdown")
        || cls.contains("tooltip")
        || cls.contains("balloon")
        || cls == "net ui tool window"
        || cls.starts_with("qt5qwindowtool")
}

pub fn is_transient_popup_window(
    win_class: &str,
    win_title: &str,
    win_rect: ScreenRect,
    has_owner: bool,
    owner_rect: Option<ScreenRect>,
) -> bool {
    if !has_owner {
        return false;
    }
    let cls = win_class.trim().to_ascii_lowercase();
    let is_popup_class = is_popup_window_class(&cls);
    if is_popup_class {
        return true;
    }
    // Untitled compact popup owned by a significantly larger main document window (e.g. 191x502)
    if win_title.trim().is_empty() {
        if let Some(or) = owner_rect {
            let h_area = (win_rect.w.max(1) as i64) * (win_rect.h.max(1) as i64);
            let o_area = (or.w.max(1) as i64) * (or.h.max(1) as i64);
            if o_area > h_area * 2 {
                return true;
            }
        }
    }
    false
}

/// Resolves the owning main document window (`owner_root_hwnd`) when `hit_root_hwnd` is a
/// transient popup/dropdown menu, so `adapter[office]`, window title/class attribution, and
/// `win_rel` coordinates remain anchored to the main document while UIA hit-testing still
/// targets controls inside `hit_root_hwnd`.
fn resolve_owner_document_window(
    hit_root_hwnd: HWND,
    hit_pid: u32,
    hit_title: &str,
    hit_class: &str,
    hit_rect: ScreenRect,
) -> (HWND, String, String, ScreenRect) {
    if hit_root_hwnd.0.is_null() || hit_pid == 0 {
        return (hit_root_hwnd, hit_title.to_string(), hit_class.to_string(), hit_rect);
    }
    let mut best_owner = HWND::default();
    unsafe {
        let is_valid_owner = |cand: HWND| -> bool {
            if cand.0.is_null() || cand == hit_root_hwnd {
                return false;
            }
            if !IsWindowVisible(cand).as_bool() || IsIconic(cand).as_bool() {
                return false;
            }
            if is_own_overlay_window(cand) {
                return false;
            }
            let cls = get_hwnd_class_name(cand);
            !is_desktop_window_class(&cls)
        };
        let mut cur = hit_root_hwnd;
        for _ in 0..4 {
            let next = GetWindow(cur, GW_OWNER).unwrap_or_default();
            if next.0.is_null() || next == cur {
                break;
            }
            if is_valid_owner(next) {
                best_owner = next;
                cur = next;
            } else {
                break;
            }
        }
        if best_owner.0.is_null() {
            let root_owner = GetAncestor(hit_root_hwnd, GA_ROOTOWNER);
            if is_valid_owner(root_owner) {
                best_owner = root_owner;
            }
        }
    }
    if best_owner.0.is_null() {
        return (hit_root_hwnd, hit_title.to_string(), hit_class.to_string(), hit_rect);
    }
    let owner_rect = get_window_screen_rect(best_owner);
    if is_transient_popup_window(hit_class, hit_title, hit_rect, true, Some(owner_rect)) {
        let owner_title = get_window_title(best_owner);
        let owner_class = get_hwnd_class_name(best_owner);
        return (best_owner, owner_title, owner_class, owner_rect);
    }
    (hit_root_hwnd, hit_title.to_string(), hit_class.to_string(), hit_rect)
}

fn find_target_uia_element(
    automation: &UIAutomation,
    walker: &UITreeWalker,
    root_hwnd: HWND,
    target_pid: u32,
    x: i32,
    y: i32,
) -> Option<UIElement> {
    // R1 hard invariant: never touch Windows UIAutomation on SolidWorks or UiaPolicy::Forbidden.
    if uia_fast::is_uia_forbidden_for_pid(target_pid) {
        return None;
    }
    let is_own_bar = target_pid == std::process::id();
    if let Ok(direct) = automation.element_from_point(UiaPoint::new(x, y)) {
        let el_pid = direct.get_process_id().unwrap_or(0);
        let el_name = direct.get_name().unwrap_or_default();
        let el_ct = direct.get_control_type().ok();
        let direct_is_overlay = el_name == "Anything-to-Prompt Overlay"
            || direct
                .get_native_window_handle()
                .ok()
                .map(|h| {
                    let raw: isize = h.into();
                    if raw == 0 {
                        false
                    } else {
                        let hw = HWND(raw as *mut std::ffi::c_void);
                        let root = unsafe { GetAncestor(hw, GA_ROOT) };
                        let top = if root.0.is_null() { hw } else { root };
                        is_own_overlay_window(top)
                    }
                })
                .unwrap_or(false);
        let direct_is_coarse_shell = is_own_bar
            && matches!(el_ct, Some(ControlType::Window) | Some(ControlType::Document));
        if !direct_is_overlay && !direct_is_coarse_shell {
            if el_pid == target_pid {
                return Some(direct);
            }
            // WebView2 child DOM elements inside Anything-to-Prompt (or other WebView2 apps) run in
            // msedgewebview2.exe with a child PID; accept them when their rect lies inside root_hwnd.
            let win_rc = get_window_screen_rect(root_hwnd);
            if let Ok(el_rc) = direct.get_bounding_rectangle() {
                let cx = (el_rc.get_left() + el_rc.get_right()) / 2;
                let cy = (el_rc.get_top() + el_rc.get_bottom()) / 2;
                if cx >= win_rc.x
                    && cx <= win_rc.x + win_rc.w
                    && cy >= win_rc.y
                    && cy <= win_rc.y + win_rc.h
                {
                    return Some(direct);
                }
            }
        }
    }

    // Fallback: walk down target_hwnd's UIA ControlView tree using Stage 2 logical-depth budget & cycle guard
    let root_el = automation
        .element_from_handle(UiaHandle::from(root_hwnd.0 as isize))
        .ok()?;
    let mut guard = uia_fast::RuntimeIdCycleGuard::new(uia_logic::MAX_PHYSICAL_DEPTH + 16);
    let root_rid = root_el.get_runtime_id().unwrap_or_default();
    let _ = guard.visit(&root_rid);
    Some(drill_deepest_containing(
        &root_el,
        walker,
        x,
        y,
        uia_logic::DrillBudget::default(),
        &mut guard,
    ))
}

fn drill_deepest_containing(
    el: &UIElement,
    walker: &UITreeWalker,
    x: i32,
    y: i32,
    budget: uia_logic::DrillBudget,
    guard: &mut uia_fast::RuntimeIdCycleGuard,
) -> UIElement {
    if !budget.can_descend() {
        return el.clone();
    }
    let mut best_child: Option<(UIElement, i64, Vec<i32>)> = None;
    if let Ok(mut child) = walker.get_first_child(el) {
        let mut scanned = 0usize;
        let mut sib_guard = uia_fast::RuntimeIdCycleGuard::new(uia_logic::MAX_SIBLINGS_PER_LEVEL);
        loop {
            scanned += 1;
            if scanned > uia_logic::MAX_SIBLINGS_PER_LEVEL {
                break;
            }
            let rid = child.get_runtime_id().unwrap_or_default();
            if !sib_guard.visit(&rid) {
                break;
            }
            if let Ok(r) = child.get_bounding_rectangle() {
                let w = (r.get_right() - r.get_left()) as i64;
                let h = (r.get_bottom() - r.get_top()) as i64;
                if w > 0
                    && h > 0
                    && x >= r.get_left()
                    && x <= r.get_right()
                    && y >= r.get_top()
                    && y <= r.get_bottom()
                {
                    let area = w * h;
                    let replace = best_child
                        .as_ref()
                        .map(|(_, best_area, _)| area <= *best_area)
                        .unwrap_or(true);
                    if replace {
                        best_child = Some((child.clone(), area, rid));
                    }
                }
            }
            let Ok(next) = walker.get_next_sibling(&child) else {
                break;
            };
            child = next;
        }
    }

    if let Some((chosen, _, chosen_rid)) = best_child {
        if guard.visit(&chosen_rid) {
            let ct = chosen.get_control_type().unwrap_or(ControlType::Custom);
            let ct_name = format!("{ct:?}");
            let cname = chosen.get_name().unwrap_or_default();
            let caid = chosen.get_automation_id().unwrap_or_default();
            let transparent = uia_logic::is_transparent_wrapper(
                &ct_name,
                &cname,
                &caid,
                &uia_fast::CachedPatternFlags::default(),
                "",
            );
            let next_budget = budget.advance(transparent);
            return drill_deepest_containing(&chosen, walker, x, y, next_budget, guard);
        }
    }
    el.clone()
}

pub(crate) fn get_window_screen_rect_pub(hwnd: HWND) -> ScreenRect {
    get_window_screen_rect(hwnd)
}

pub(crate) fn inspect_uia_element_with_node_at(
    automation: &UIAutomation,
    walker: &UITreeWalker,
    root_hwnd: HWND,
    target_pid: u32,
    x: i32,
    y: i32,
) -> Option<(UIElement, UiaElementInfo)> {
    let el = find_target_uia_element(automation, walker, root_hwnd, target_pid, x, y)?;
    let info = extract_uia_element_info(&el, walker, false);
    Some((el, info))
}

fn get_window_screen_rect(hwnd: HWND) -> ScreenRect {
    if hwnd.0.is_null() {
        return ScreenRect {
            x: 0,
            y: 0,
            w: 0,
            h: 0,
        };
    }
    unsafe {
        let mut rc = RECT::default();
        if GetWindowRect(hwnd, &mut rc).is_ok() {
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
}

pub fn is_desktop_window_class(win_class: &str) -> bool {
    matches!(win_class, "Progman" | "WorkerW")
}

/// Returns true ONLY for SolidWorks and professional CAD apps where hovering/clicking the
/// empty 3D/2D model canvas must NEVER trigger the 1s background dwell ring or select the
/// entire window background. All other apps (Office/WPS, IDEs, browsers, editors, etc.) keep
/// normal background/canvas behavior.
pub fn should_ignore_background_for_app(exe_name: &str, _win_class: &str) -> bool {
    let exe = exe_name.trim().to_ascii_lowercase();
    matches!(
        exe.as_str(),
        "sldworks.exe"
            | "acad.exe"
            | "zwcad.exe"
            | "gstarcad.exe"
            | "bricscad.exe"
            | "ugraf.exe"
            | "xtop.exe"
            | "inventor.exe"
            | "fusion360.exe"
            | "rhino.exe"
            | "cnext.exe"
            | "freecad.exe"
            | "kicad.exe"
            | "pcbnew.exe"
            | "eeschema.exe"
            | "blender.exe"
    )
}

/// Classifies a hovered UIA target into an immediate foreground `Element` vs a
/// dwell-gated `Background` (desktop wallpaper, root window, or genuine full-window backdrop).
pub fn classify_hover_target(
    info: &UiaElementInfo,
    win_rect: ScreenRect,
    win_class: &str,
) -> HoverTargetKind {
    classify_hover_target_with_signals(
        info,
        win_rect,
        win_class,
        uia_logic::CursorInteractivitySignal::default(),
    )
}

/// Extended classifier that fuses OS cursor shape signals (`IDC_HAND` / `IDC_IBEAM` +
/// `WM_NCHITTEST`) so compact custom/unnamed controls under an interactive pointer promote
/// immediately to `HoverTargetKind::Element`, while large backdrop canvases stay `Background`.
pub fn classify_hover_target_with_signals(
    info: &UiaElementInfo,
    win_rect: ScreenRect,
    win_class: &str,
    signal: uia_logic::CursorInteractivitySignal,
) -> HoverTargetKind {
    let base = classify_hover_target_base(info, win_rect, win_class);
    if base == HoverTargetKind::Background
        && uia_logic::should_promote_background_by_cursor(info, win_rect, win_class, signal)
    {
        return HoverTargetKind::Element;
    }
    base
}

fn is_bounded_visual_border_probe_candidate(
    card: &UiaElementInfo,
    cursor_pt: (i32, i32),
    win_rect: ScreenRect,
    win_class: &str,
    dpi_scale: f64,
) -> bool {
    uia_logic::resolve_padded_card_whitespace_with_dpi(
        card,
        cursor_pt,
        win_rect,
        win_class,
        true,
        false,
        dpi_scale,
    ) == Some(HoverTargetKind::Element)
}

fn probe_card_visual_border_bitblt(card_rect: ScreenRect) -> bool {
    const PAD: i32 = 6;
    if card_rect.w < 24 || card_rect.h < 24 {
        return false;
    }
    let cap_x = card_rect.x.saturating_sub(PAD);
    let cap_y = card_rect.y.saturating_sub(PAD);
    let cap_w = card_rect.w.saturating_add(PAD * 2);
    let cap_h = card_rect.h.saturating_add(PAD * 2);
    match crate::captures::capture_screen_rect_rgba(cap_x, cap_y, cap_w, cap_h) {
        Ok(raw) => hitmap::has_visual_card_border_in_rgba(
            &raw.image,
            raw.origin_x,
            raw.origin_y,
            card_rect,
        ),
        Err(_) => false,
    }
}

/// Extended classifier that fuses OS cursor signals AND Component 4 padded-card whitespace locking
/// (`resolve_padded_card_whitespace` / `resolve_padded_card_from_ancestors`), optionally invoking
/// a read-only visual border probe ONLY for finite-sized anonymous containers (`<50%` area and
/// `<75%W × <60%H`). Returns `(kind, Some(ancestor_idx))` when locking an ancestor card.
#[allow(clippy::too_many_arguments)]
pub fn classify_hover_target_with_card_whitespace_probe<F>(
    info: &UiaElementInfo,
    card_ancestors: &[UiaElementInfo],
    cursor_pt: (i32, i32),
    win_rect: ScreenRect,
    win_class: &str,
    signal: uia_logic::CursorInteractivitySignal,
    has_deeper_foreground: bool,
    dpi_scale: f64,
    mut probe_border: F,
) -> (HoverTargetKind, Option<usize>)
where
    F: FnMut(ScreenRect) -> bool,
{
    let base = classify_hover_target_with_signals(info, win_rect, win_class, signal);
    if base != HoverTargetKind::Background {
        return (base, None);
    }
    if let Some((anc_idx, kind)) = uia_logic::resolve_padded_card_from_ancestors(
        info,
        card_ancestors,
        cursor_pt,
        win_rect,
        win_class,
        false,
        has_deeper_foreground,
        dpi_scale,
    ) {
        return (kind, anc_idx);
    }
    if has_deeper_foreground {
        return (HoverTargetKind::Background, None);
    }
    if is_bounded_visual_border_probe_candidate(info, cursor_pt, win_rect, win_class, dpi_scale)
        && probe_border(info.rect)
        && uia_logic::resolve_padded_card_whitespace_with_dpi(
            info,
            cursor_pt,
            win_rect,
            win_class,
            true,
            false,
            dpi_scale,
        ) == Some(HoverTargetKind::Element)
    {
        return (HoverTargetKind::Element, None);
    }
    if uia_logic::is_anonymous_layout_wrapper_info(info) {
        let mut probes = 0usize;
        for (idx, anc) in card_ancestors
            .iter()
            .take(uia_logic::MAX_PROMOTION_ANCESTOR_HOPS)
            .enumerate()
        {
            if anc.is_root_or_empty || matches!(anc.control_type.as_str(), "Window" | "Document") {
                break;
            }
            if !is_bounded_visual_border_probe_candidate(
                anc, cursor_pt, win_rect, win_class, dpi_scale,
            ) {
                continue;
            }
            probes += 1;
            if probe_border(anc.rect)
                && uia_logic::resolve_padded_card_whitespace_with_dpi(
                    anc,
                    cursor_pt,
                    win_rect,
                    win_class,
                    true,
                    false,
                    dpi_scale,
                ) == Some(HoverTargetKind::Element)
            {
                return (HoverTargetKind::Element, Some(idx));
            }
            if probes >= 2 {
                break;
            }
        }
    }
    (HoverTargetKind::Background, None)
}

fn classify_hover_target_base(
    info: &UiaElementInfo,
    win_rect: ScreenRect,
    win_class: &str,
) -> HoverTargetKind {
    // 1. Windows desktop: icons (ListItem) highlight immediately; desktop canvas requires 1s dwell
    if is_desktop_window_class(win_class) {
        if info.control_type == "ListItem"
            && !info.name.trim().is_empty()
            && info.rect.w > uia_logic::MIN_VISIBLE_RECT_PX
            && info.rect.h > uia_logic::MIN_VISIBLE_RECT_PX
        {
            return HoverTargetKind::Element;
        }
        return HoverTargetKind::Background;
    }

    // 2. Root window or full web Document canvas is always a background target
    if info.is_root_or_empty || matches!(info.control_type.as_str(), "Window" | "Document") {
        return HoverTargetKind::Background;
    }

    let valid_rect =
        info.rect.w > uia_logic::MIN_VISIBLE_RECT_PX && info.rect.h > uia_logic::MIN_VISIBLE_RECT_PX;

    // 3. Explicit foreground content & interactive controls (including unnamed <img alt=""> avatars)
    let is_foreground_control = matches!(
        info.control_type.as_str(),
        "Image"
            | "Button"
            | "Hyperlink"
            | "Text"
            | "Edit"
            | "MenuItem"
            | "TabItem"
            | "ListItem"
            | "TreeItem"
            | "CheckBox"
            | "RadioButton"
            | "ComboBox"
            | "DataItem"
            | "HeaderItem"
            | "Slider"
            | "Spinner"
            | "Thumb"
            | "SplitButton"
            | "ToolBar"
            | "TitleBar"
            | "StatusBar"
            | "MenuBar"
            | "Tab"
    );
    if is_foreground_control && valid_rect {
        return HoverTargetKind::Element;
    }

    let has_identity = !info.name.trim().is_empty()
        || (!info.value.trim().is_empty() && info.value != "[PASSWORD_REDACTED]")
        || !info.automation_id.trim().is_empty()
        || !info.class_name.trim().is_empty();

    // 4. Container types (Pane / Group / Custom / List / Table / Tree):
    //    Only genuine huge backdrop plates (>= 55% window area, or >= 75%W x >= 60%H, or blank nameless/classless spacer)
    //    require 1s dwell. Regular cards/components (e.g. feed items, avatars, small cards) highlight immediately!
    let is_container_type = matches!(
        info.control_type.as_str(),
        "Pane" | "Group" | "Custom" | "List" | "Table" | "Tree"
    );
    if is_container_type {
        if !valid_rect {
            return HoverTargetKind::Background;
        }
        let el_area = (info.rect.w as i64) * (info.rect.h as i64);
        let win_w = win_rect.w.max(1) as i64;
        let win_h = win_rect.h.max(1) as i64;
        let win_area = (win_w * win_h).max(1);
        let is_huge_backdrop = (el_area * 100 >= win_area * 55)
            || ((info.rect.w as i64) * 100 >= win_w * 75
                && (info.rect.h as i64) * 100 >= win_h * 60);
        if is_huge_backdrop || !has_identity {
            return HoverTargetKind::Background;
        }
        return HoverTargetKind::Element;
    }

    if has_identity && valid_rect {
        HoverTargetKind::Element
    } else if win_rect.w > 24 && win_rect.h > 24 {
        HoverTargetKind::Background
    } else {
        HoverTargetKind::None
    }
}

fn format_background_label(
    info: Option<&UiaElementInfo>,
    win_title: &str,
    win_class: &str,
) -> String {
    if is_desktop_window_class(win_class) {
        return "桌面 · Windows 桌面".to_string();
    }
    if let Some(el) = info {
        let n = el.name.trim();
        if !n.is_empty() && n != win_title.trim() {
            return format!("背景 · {}", truncate_chars(n, 26));
        }
    }
    let wt = win_title.trim();
    if !wt.is_empty() {
        format!("窗口背景 · {}", truncate_chars(wt, 26))
    } else if let Some(el) = info {
        format!("{} 背景", el.control_type)
    } else {
        "窗口背景".to_string()
    }
}

pub(crate) fn should_drill_coarse_uia_element_into_office_subband(
    info: &UiaElementInfo,
    subband: &office::OfficeChromeSubBand,
) -> bool {
    let is_coarse_container = matches!(
        info.control_type.as_str(),
        "ToolBar"
            | "StatusBar"
            | "Tab"
            | "Pane"
            | "Group"
            | "Custom"
            | "List"
            | "MenuBar"
            | "Window"
            | "Document"
    );
    if !is_coarse_container {
        return false;
    }
    if info.rect.w > 180 || info.rect.h > 120 {
        return true;
    }
    let el_area = (info.rect.w.max(1) as i64) * (info.rect.h.max(1) as i64);
    let band_area = (subband.rect.w.max(1) as i64) * (subband.rect.h.max(1) as i64);
    el_area * 100 >= band_area * 35
}

pub(crate) fn should_replace_coarse_uia_with_subband_entry(
    uia_rect: ScreenRect,
    sub_rect: ScreenRect,
) -> bool {
    let uia_area = (uia_rect.w.max(1) as i64) * (uia_rect.h.max(1) as i64);
    let sub_area = (sub_rect.w.max(1) as i64) * (sub_rect.h.max(1) as i64);
    if sub_area >= uia_area {
        return false;
    }
    uia_area >= sub_area * 2
        || sub_rect.w + 16 < uia_rect.w
        || sub_rect.h + 16 < uia_rect.h
}

/// Guards non-blocking MSAA/Win32 refinement for hollow non-interactive `Pane`/`ToolBar` wrappers
/// (`TrayNotifyWnd`, `MSTaskSwWClass`, legacy Win32 panels) without ever touching Web/IDE DOMs,
/// populated containers, or interactive button controls.
pub(crate) fn should_refine_hollow_pane_via_msaa(
    info: &UiaElementInfo,
    is_hollow_container: bool,
    prof: &profile::AppUiProfile,
    child_class: &str,
) -> bool {
    is_hollow_container
        && matches!(info.control_type.as_str(), "Pane" | "ToolBar")
        && !uia_logic::has_explicit_pattern_or_action_info(info)
        && prof
            .preferred_layers
            .contains(&profile::GroundingLayer::MsaaHitMap)
        && !should_block_non_uia_hitmap_on_child(prof, child_class, false)
        && (info.rect.w >= 80 || info.rect.h >= 80)
}

/// Accepts an MSAA child entry over a hollow `Pane` only when it is visibly sized (`>= 12x12`)
/// and strictly smaller than the enclosing `Pane` by at least 2x area.
pub(crate) fn should_replace_hollow_pane_with_msaa_entry(
    pane_rect: ScreenRect,
    entry_rect: ScreenRect,
) -> bool {
    if entry_rect.w < 12 || entry_rect.h < 12 {
        return false;
    }
    let pane_area = (pane_rect.w.max(0) as i64) * (pane_rect.h.max(0) as i64);
    let entry_area = (entry_rect.w as i64) * (entry_rect.h as i64);
    pane_area >= entry_area * 2
}

fn try_refine_hollow_pane_msaa(
    root_hwnd: HWND,
    x: i32,
    y: i32,
    info: &UiaElementInfo,
    is_hollow_container: bool,
    prof: &profile::AppUiProfile,
) -> Option<(hitmap::HitMapEntry, HWND, String)> {
    let (child_hwnd, child_class, child_rect) = resolve_child_hwnd_at(root_hwnd, x, y);
    if !should_refine_hollow_pane_via_msaa(info, is_hollow_container, prof, &child_class) {
        return None;
    }
    if let hitmap::MsaaLookup::Hit(entry) =
        hitmap::lookup_or_build_msaa(child_hwnd, child_rect, x, y)
    {
        if should_replace_hollow_pane_with_msaa_entry(info.rect, entry.rect) {
            return Some((entry, child_hwnd, child_class));
        }
    }
    None
}

fn inspect_office_subband_visual_at(
    root_hwnd: HWND,
    subband: office::OfficeChromeSubBand,
    x: i32,
    y: i32,
) -> Option<(hitmap::HitMapEntry, isize)> {
    let cache_key = ((root_hwnd.0 as isize).wrapping_shl(4) | (subband.cache_slot as isize))
        ^ isize::MIN;
    let mut entry = hitmap::lookup_or_build_static_visual_subband(
        root_hwnd,
        cache_key,
        subband.rect,
        subband.class_hint(),
        subband.layout,
        x,
        y,
    )?;
    if subband.zone == office::OfficeChromeZone::LeftThumbnailStrip {
        let win_rect = get_window_screen_rect(root_hwnd);
        let dpi_scale = crate::window::dpi_scale_for_hwnd(root_hwnd);
        let active_slide =
            ppt_com::cached_ppt_slide_snapshot(root_hwnd.0 as isize, win_rect, dpi_scale)
                .map(|s| (s.slide_index, s.slide_count));
        if let Some(resolved) =
            hitmap::resolve_slide_thumbnail_label(&entry.description, active_slide)
        {
            entry.label = resolved;
        }
    }
    Some((entry, cache_key))
}

const HOVER_MICRO_STATE_TTL_MS: u64 = 1800;

#[derive(Debug, Clone)]
struct HoverMicroStateEntry {
    hwnd_raw: isize,
    updated_at: std::time::Instant,
    inspection: HoverInspection,
}

static PPT_HOVER_MICRO_STATE: std::sync::OnceLock<std::sync::Mutex<Option<HoverMicroStateEntry>>> =
    std::sync::OnceLock::new();
static WORD_HOVER_MICRO_STATE: std::sync::OnceLock<std::sync::Mutex<Option<HoverMicroStateEntry>>> =
    std::sync::OnceLock::new();
static VISIO_HOVER_MICRO_STATE: std::sync::OnceLock<std::sync::Mutex<Option<HoverMicroStateEntry>>> =
    std::sync::OnceLock::new();
static AUTOCAD_HOVER_MICRO_STATE: std::sync::OnceLock<std::sync::Mutex<Option<HoverMicroStateEntry>>> =
    std::sync::OnceLock::new();

fn read_fresh_micro_state(
    slot: &std::sync::OnceLock<std::sync::Mutex<Option<HoverMicroStateEntry>>>,
    hwnd_raw: isize,
) -> Option<HoverInspection> {
    let guard = slot.get_or_init(|| std::sync::Mutex::new(None)).lock().ok()?;
    let entry = guard.as_ref()?;
    if entry.hwnd_raw == hwnd_raw
        && entry.updated_at.elapsed() <= std::time::Duration::from_millis(HOVER_MICRO_STATE_TTL_MS)
    {
        Some(entry.inspection.clone())
    } else {
        None
    }
}

fn write_micro_state(
    slot: &std::sync::OnceLock<std::sync::Mutex<Option<HoverMicroStateEntry>>>,
    hwnd_raw: isize,
    inspection: Option<HoverInspection>,
) {
    if let Ok(mut guard) = slot.get_or_init(|| std::sync::Mutex::new(None)).lock() {
        *guard = inspection.map(|insp| HoverMicroStateEntry {
            hwnd_raw,
            updated_at: std::time::Instant::now(),
            inspection: insp,
        });
    }
}

/// Invalidates all Office / Visio / AutoCAD hover caches and transient loading micro-states.
pub fn invalidate_office_and_visio_hover_caches() {
    write_micro_state(&PPT_HOVER_MICRO_STATE, 0, None);
    write_micro_state(&WORD_HOVER_MICRO_STATE, 0, None);
    write_micro_state(&VISIO_HOVER_MICRO_STATE, 0, None);
    write_micro_state(&AUTOCAD_HOVER_MICRO_STATE, 0, None);
    adapters::invalidate_ppt_hover_cache();
}

fn resolve_hover_broker(app: Option<&AppHandle>) -> std::sync::Arc<crate::broker::BrokerClient> {
    if let Some(a) = app {
        if let Some(shared) = a.try_state::<AppShared>() {
            return shared.broker.clone();
        }
    }
    static FALLBACK_BROKER: std::sync::OnceLock<std::sync::Arc<crate::broker::BrokerClient>> =
        std::sync::OnceLock::new();
    FALLBACK_BROKER
        .get_or_init(|| std::sync::Arc::new(crate::broker::BrokerClient::new()))
        .clone()
}

#[derive(Debug, Clone)]
pub(crate) enum PptHoverResolution {
    Return {
        inspection: Box<HoverInspection>,
        store_micro_state: Option<Box<HoverInspection>>,
    },
    OutsideSlideChrome(Option<ScreenRect>),
}

/// Pure resolver mapping `ppt_com::PptHoverLookup` into `HoverInspection` while preventing
/// `PptHoverLookup::Loading` from penetrating down to coarse UIA (preserves the last valid
/// micro-state for the same HWND or emits a quiet `None` frame).
pub(crate) fn resolve_ppt_hover_inspection(
    lookup: ppt_com::PptHoverLookup,
    target_pid: u32,
    cursor: serde_json::Value,
    prev_state: Option<&HoverInspection>,
) -> PptHoverResolution {
    match lookup {
        ppt_com::PptHoverLookup::Hit(ppt_hit) => {
            let insp = HoverInspection {
                ok: true,
                kind: if ppt_hit.is_background {
                    HoverTargetKind::Background
                } else {
                    HoverTargetKind::Element
                },
                target_key: ppt_hit.target_key,
                rect: Some(ppt_hit.rect),
                geometry: Some(ppt_hit.geometry),
                cursor,
                label: ppt_hit.label,
                dwell_allowed: ppt_hit.is_background,
                ..HoverInspection::default()
            };
            PptHoverResolution::Return {
                store_micro_state: Some(Box::new(insp.clone())),
                inspection: Box::new(insp),
            }
        }
        ppt_com::PptHoverLookup::InsideSlideEmpty {
            slide_index,
            slide_rect,
            display_name,
        } => {
            let label = if slide_index > 0 {
                format!("{display_name} · 幻灯片背景")
            } else {
                "幻灯片背景".to_string()
            };
            let insp = HoverInspection {
                ok: true,
                kind: HoverTargetKind::Background,
                target_key: format!(
                    "bg-ppt-slide:{}:{}:{}:{}:{}",
                    target_pid, slide_rect.x, slide_rect.y, slide_rect.w, slide_rect.h
                ),
                rect: Some(slide_rect),
                geometry: Some(CapturedGeometry::Rect { rect: slide_rect }),
                cursor,
                label,
                dwell_allowed: true,
                ..HoverInspection::default()
            };
            PptHoverResolution::Return {
                store_micro_state: Some(Box::new(insp.clone())),
                inspection: Box::new(insp),
            }
        }
        ppt_com::PptHoverLookup::Loading => {
            // Never fall through to coarse UIA during COM warmup/refresh: hold the previous valid
            // PPT hover micro-state for this window if available, else return a clean quiet frame.
            let insp = if let Some(prev) = prev_state {
                let mut held = prev.clone();
                held.cursor = cursor;
                held
            } else {
                HoverInspection {
                    ok: false,
                    kind: HoverTargetKind::None,
                    target_key: String::new(),
                    rect: None,
                    cursor,
                    label: String::new(),
                    ..HoverInspection::default()
                }
            };
            PptHoverResolution::Return {
                inspection: Box::new(insp),
                store_micro_state: None,
            }
        }
        ppt_com::PptHoverLookup::OutsideSlideChrome { slide_rect, .. } => {
            PptHoverResolution::OutsideSlideChrome(slide_rect)
        }
    }
}

/// Pure resolver mapping `word_com::WordHoverLookup` on Word / WPS Writer canvas into a
/// single-page `HoverTargetKind::Background` with `dwell_allowed: true` (lighting up the 1s blue
/// dwell ring on both blank and content pages instead of returning `None`).
pub(crate) fn resolve_word_hover_inspection(
    lookup: word_com::WordHoverLookup,
    hwnd_raw: isize,
    cursor: serde_json::Value,
    prev_state: Option<&HoverInspection>,
) -> (HoverInspection, Option<Option<HoverInspection>>) {
    match lookup {
        word_com::WordHoverLookup::Page(page) => {
            let insp = HoverInspection {
                ok: true,
                kind: HoverTargetKind::Background,
                target_key: format!("word-page:{}:{}", hwnd_raw, page.page_number),
                rect: Some(page.page_rect),
                geometry: Some(page.geometry),
                cursor,
                label: page.display_name,
                dwell_allowed: true,
                ..HoverInspection::default()
            };
            (insp.clone(), Some(Some(insp)))
        }
        word_com::WordHoverLookup::Loading => {
            let insp = if let Some(prev) = prev_state {
                let mut held = prev.clone();
                held.cursor = cursor;
                held
            } else {
                HoverInspection {
                    ok: false,
                    kind: HoverTargetKind::None,
                    target_key: String::new(),
                    rect: None,
                    cursor,
                    label: String::new(),
                    ..HoverInspection::default()
                }
            };
            (insp, None)
        }
        word_com::WordHoverLookup::Miss => (
            HoverInspection {
                ok: false,
                kind: HoverTargetKind::None,
                target_key: String::new(),
                rect: None,
                cursor,
                label: String::new(),
                ..HoverInspection::default()
            },
            Some(None),
        ),
    }
}

#[derive(Debug, Clone)]
pub(crate) enum VisioHoverResolution {
    Return {
        inspection: Box<HoverInspection>,
        store_micro_state: Option<Box<HoverInspection>>,
    },
    FallthroughToUia,
}

/// Pure resolver mapping `visio_com::VisioHoverLookup` into `HoverInspection` on Visio canvas
/// while allowing Ribbon / chrome controls outside the drawing pane to flow cleanly to UIA.
pub(crate) fn resolve_visio_hover_inspection(
    lookup: visio_com::VisioHoverLookup,
    hwnd_raw: isize,
    in_visio_canvas: bool,
    cursor: serde_json::Value,
    prev_state: Option<&HoverInspection>,
) -> VisioHoverResolution {
    match lookup {
        visio_com::VisioHoverLookup::Hit(vh) => {
            let insp = HoverInspection {
                ok: true,
                kind: HoverTargetKind::Element,
                target_key: vh.target_key,
                rect: Some(vh.rect),
                geometry: Some(vh.geometry),
                cursor,
                label: vh.label,
                dwell_allowed: false,
                ..HoverInspection::default()
            };
            VisioHoverResolution::Return {
                store_micro_state: Some(Box::new(insp.clone())),
                inspection: Box::new(insp),
            }
        }
        visio_com::VisioHoverLookup::InsideCanvasEmpty {
            page_name,
            page_index,
            viewport_rect,
        } => {
            let label = if page_name.trim().is_empty() {
                format!("Visio·第{}页", page_index.max(1))
            } else {
                format!("Visio·{}", truncate_chars(page_name.trim(), 22))
            };
            let insp = HoverInspection {
                ok: true,
                kind: HoverTargetKind::Background,
                target_key: format!(
                    "bg-visio:{}:{}:{}:{}:{}",
                    hwnd_raw, page_index, viewport_rect.x, viewport_rect.y, viewport_rect.w
                ),
                rect: Some(viewport_rect),
                geometry: Some(CapturedGeometry::Rect {
                    rect: viewport_rect,
                }),
                cursor,
                label,
                dwell_allowed: true,
                ..HoverInspection::default()
            };
            VisioHoverResolution::Return {
                store_micro_state: Some(Box::new(insp.clone())),
                inspection: Box::new(insp),
            }
        }
        visio_com::VisioHoverLookup::Loading if in_visio_canvas => {
            let insp = if let Some(prev) = prev_state {
                let mut held = prev.clone();
                held.cursor = cursor;
                held
            } else {
                HoverInspection {
                    ok: false,
                    kind: HoverTargetKind::None,
                    target_key: String::new(),
                    rect: None,
                    cursor,
                    label: String::new(),
                    ..HoverInspection::default()
                }
            };
            VisioHoverResolution::Return {
                inspection: Box::new(insp),
                store_micro_state: None,
            }
        }
        visio_com::VisioHoverLookup::Loading
        | visio_com::VisioHoverLookup::OutsideCanvas
        | visio_com::VisioHoverLookup::Unavailable => VisioHoverResolution::FallthroughToUia,
    }
}

fn is_autocad_toolbar_or_ribbon_class(child_cls: &str) -> bool {
    let lower = child_cls.trim().to_ascii_lowercase();
    lower.contains("toolbar")
        || lower.contains("afxcontrolbar")
        || lower.contains("netuihwnd")
        || lower.contains("ribbon")
        || lower.contains("statusbar")
        || lower.contains("bcgp")
}

fn is_autocad_canvas_class(child_cls: &str) -> bool {
    let lower = child_cls.trim().to_ascii_lowercase();
    lower.contains("afxmdiframe")
        || lower.contains("afxframeorview")
        || lower.contains("mdiclient")
        || lower.contains("acad")
}

#[derive(Debug, Clone)]
pub(crate) enum AutoCadHoverResolution {
    Return {
        inspection: Box<HoverInspection>,
        micro_update: Option<Option<Box<HoverInspection>>>,
    },
    FallthroughToHitmap,
}

/// Pure resolver mapping `autocad_com::AutoCadHoverLookup` into `HoverInspection` on AutoCAD
/// drawing canvas (with conformal `Polyline` geometry for wireframe curves and CAD zero-dwell
/// suppression on empty canvas), while allowing toolbar / ribbon regions to fall through to
/// Hit-Map.
pub(crate) fn resolve_autocad_hover_inspection(
    lookup: autocad_com::AutoCadHoverLookup,
    in_autocad_canvas: bool,
    cursor: serde_json::Value,
    prev_state: Option<&HoverInspection>,
) -> AutoCadHoverResolution {
    match lookup {
        autocad_com::AutoCadHoverLookup::Hit(ah) => {
            let insp = HoverInspection {
                ok: true,
                kind: HoverTargetKind::Element,
                target_key: ah.target_key,
                rect: Some(ah.rect),
                geometry: Some(ah.geometry),
                cursor,
                label: ah.label,
                dwell_allowed: false,
                ..HoverInspection::default()
            };
            AutoCadHoverResolution::Return {
                micro_update: Some(Some(Box::new(insp.clone()))),
                inspection: Box::new(insp),
            }
        }
        autocad_com::AutoCadHoverLookup::InsideCanvasEmpty { .. } => {
            // CAD UX invariant: hovering empty AutoCAD canvas NEVER triggers 1s background dwell.
            AutoCadHoverResolution::Return {
                inspection: Box::new(HoverInspection {
                    ok: false,
                    kind: HoverTargetKind::None,
                    target_key: String::new(),
                    rect: None,
                    cursor,
                    label: String::new(),
                    dwell_allowed: false,
                    ..HoverInspection::default()
                }),
                micro_update: Some(None),
            }
        }
        autocad_com::AutoCadHoverLookup::Loading if in_autocad_canvas => {
            let insp = if let Some(prev) = prev_state {
                let mut held = prev.clone();
                held.cursor = cursor;
                held
            } else {
                HoverInspection {
                    ok: false,
                    kind: HoverTargetKind::None,
                    target_key: String::new(),
                    rect: None,
                    cursor,
                    label: String::new(),
                    ..HoverInspection::default()
                }
            };
            AutoCadHoverResolution::Return {
                inspection: Box::new(insp),
                micro_update: None,
            }
        }
        autocad_com::AutoCadHoverLookup::Loading
        | autocad_com::AutoCadHoverLookup::OutsideCanvas
        | autocad_com::AutoCadHoverLookup::Unavailable => {
            AutoCadHoverResolution::FallthroughToHitmap
        }
    }
}

/// Shared Office/WPS chrome subband resolver used identically by BOTH Hover and Tap paths so
/// Ribbon, left slide thumbnails, bottom notes bar, status bar, and right sidebars behave
/// 100% symmetrically across hover preview and click capture.
pub(crate) fn derive_symmetric_office_subband(
    office_hit: Option<&office::OfficeCanvasHit>,
    win_rect: ScreenRect,
    explicit_ppt_slide_rect: Option<ScreenRect>,
    x: i32,
    y: i32,
) -> Option<office::OfficeChromeSubBand> {
    let oh = office_hit?;
    let cached_snap = if oh.kind == OfficeAppKind::PowerPoint {
        ppt_com::cached_ppt_slide_snapshot(oh.root_hwnd.0 as isize, win_rect, oh.dpi_scale)
    } else {
        None
    };
    let slide_rect_estimated = cached_snap
        .as_ref()
        .map(|s| s.slide_rect_estimated)
        .unwrap_or(false);
    let slide_rect = explicit_ppt_slide_rect
        .or_else(|| cached_snap.as_ref().map(|s| s.slide_rect));
    let subband = office::derive_office_chrome_subband(
        win_rect,
        oh.canvas_rect,
        oh.cef_rect,
        slide_rect,
        oh.dpi_scale,
        x,
        y,
    )?;
    if subband.zone == office::OfficeChromeZone::BottomNotesBar && slide_rect_estimated {
        return None;
    }
    Some(subband)
}

pub fn inspect_hover_at(x: i32, y: i32, own_pid: u32) -> HoverInspection {
    let uia_pair = UIAutomation::new()
        .ok()
        .and_then(|auto| auto.get_control_view_walker().ok().map(|w| (auto, w)));
    match uia_pair {
        Some((auto, walker)) => inspect_hover_at_with_uia(Some((&auto, &walker)), x, y, own_pid),
        None => inspect_hover_at_with_uia(None, x, y, own_pid),
    }
}

pub(crate) fn resolve_child_hwnd_at(root_hwnd: HWND, x: i32, y: i32) -> (HWND, String, ScreenRect) {
    use windows::Win32::Graphics::Gdi::ScreenToClient;
    use windows::Win32::UI::WindowsAndMessaging::{
        ChildWindowFromPointEx, GetAncestor, GetClassNameW, CWP_SKIPINVISIBLE,
        CWP_SKIPTRANSPARENT, GA_ROOT,
    };
    let mut target = unsafe { WindowFromPoint(POINT { x, y }) };
    if target.0.is_null() {
        target = root_hwnd;
    }
    for _ in 0..6 {
        let mut pt = POINT { x, y };
        if !unsafe { ScreenToClient(target, &mut pt) }.as_bool() {
            break;
        }
        let next = unsafe {
            ChildWindowFromPointEx(target, pt, CWP_SKIPINVISIBLE | CWP_SKIPTRANSPARENT)
        };
        if next.0.is_null() || next == target {
            break;
        }
        target = next;
    }
    if !root_hwnd.0.is_null() && unsafe { GetAncestor(target, GA_ROOT) } != root_hwnd {
        target = root_hwnd;
    }
    let mut cls_buf = [0u16; 128];
    let clen = unsafe { GetClassNameW(target, &mut cls_buf) }.max(0) as usize;
    let class_name = String::from_utf16_lossy(&cls_buf[..clen]);
    let rect = get_window_screen_rect(target);
    (target, class_name, rect)
}

pub(crate) fn should_block_non_uia_hitmap_on_child(
    prof: &profile::AppUiProfile,
    child_class: &str,
    is_popup: bool,
) -> bool {
    if is_popup {
        return false;
    }
    let cls_lower = child_class.to_ascii_lowercase();
    if prof
        .ignore_canvas_classes
        .iter()
        .any(|c| !c.is_empty() && cls_lower.contains(c))
    {
        return true;
    }
    if prof.semantic_adapter.as_deref() == Some("office")
        && office::is_direct_office_canvas_class(child_class)
    {
        return true;
    }
    // On healthy UIA-first Chromium/Electron IDEs & browsers (Antigravity, VS Code, Cursor,
    // Chrome, Edge), falling back to blind StaticVisualHitMap (edge/contour connected components)
    // slices rendered chat bubbles, code blocks, and buttons into random inaccurate boxes.
    // Keep non-UIA HitMap enabled if self-heal explicitly demoted UIA below layer 0 or for
    // Office CEF sub-sidebars (`semantic_adapter == "office"`).
    matches!(prof.semantic_adapter.as_deref(), Some("ide") | Some("browser"))
        && matches!(
            prof.preferred_layers.first(),
            Some(profile::GroundingLayer::Uia)
        )
        && uia_fast::is_chromium_render_class(child_class)
}

/// Universal non-UIA L2 (MSAA container Hit-Map) -> L3 (Static visual Hit-Map) lookup for ANY app.
fn inspect_non_uia_hitmap_at(
    root_hwnd: HWND,
    x: i32,
    y: i32,
    prof: &profile::AppUiProfile,
) -> Option<(hitmap::HitMapEntry, HWND, String)> {
    let (child_hwnd, child_class, child_rect) = resolve_child_hwnd_at(root_hwnd, x, y);
    if child_rect.w < 16 || child_rect.h < 14 {
        return None;
    }
    let cls_lower = child_class.to_ascii_lowercase();
    let is_popup = solidworks::is_popup_menu_hwnd(child_hwnd, root_hwnd, &cls_lower);
    if should_block_non_uia_hitmap_on_child(prof, &child_class, is_popup) {
        return None;
    }
    let forced_layout = prof
        .learned_regions
        .iter()
        .find(|r| r.class_name.eq_ignore_ascii_case(&cls_lower))
        .map(|r| hitmap::ContainerLayoutKind::parse(&r.layout_kind))
        .unwrap_or(hitmap::ContainerLayoutKind::Auto);
    // Always check woken ExternalBoxProvider (OmniParser / Hover-Diff) FIRST so Dose 1 results
    // are NEVER shadowed by coarse MsaaHitMap layers!
    if let Some(entry) = hitmap::lookup_cached_any_source(child_hwnd.0 as isize, x, y) {
        return Some((entry, child_hwnd, child_class));
    }
    for layer in &prof.preferred_layers {
        match layer {
            profile::GroundingLayer::MsaaHitMap => {
                if let hitmap::MsaaLookup::Hit(entry) =
                    hitmap::lookup_or_build_msaa(child_hwnd, child_rect, x, y)
                {
                    return Some((entry, child_hwnd, child_class));
                }
            }
            profile::GroundingLayer::StaticVisualHitMap => {
                if let Some(entry) = hitmap::lookup_or_build_static_visual_with_hint(
                    child_hwnd,
                    child_rect,
                    &child_class,
                    is_popup,
                    forced_layout,
                    x,
                    y,
                ) {
                    return Some((entry, child_hwnd, child_class));
                }
            }
            profile::GroundingLayer::Uia => {}
        }
    }
    None
}

pub fn inspect_hover_at_with_uia(
    uia: Option<(&UIAutomation, &UITreeWalker)>,
    x: i32,
    y: i32,
    own_pid: u32,
) -> HoverInspection {
    inspect_hover_at_with_context(None, uia, x, y, own_pid)
}

fn attach_hover_monitor_space(hov: &mut HoverInspection, mon: &MonitorSpace) {
    if hov.monitor_rect.w <= 0 || hov.monitor_rect.h <= 0 {
        hov.monitor_rect = mon.screen_rect();
    }
    if !hov.monitor_scale.is_finite() || hov.monitor_scale <= 0.0 {
        hov.monitor_scale = grounding::sanitize_dpi_scale(mon.dpi_scale) as f32;
    }
}

pub fn inspect_hover_at_with_context(
    app: Option<&AppHandle>,
    uia: Option<(&UIAutomation, &UITreeWalker)>,
    x: i32,
    y: i32,
    own_pid: u32,
) -> HoverInspection {
    let mut hov = inspect_hover_at_with_context_inner(app, uia, x, y, own_pid);
    let mon = MonitorSpace::for_point(x, y, HWND::default());
    attach_hover_monitor_space(&mut hov, &mon);
    hov
}

fn inspect_hover_at_with_context_inner(
    app: Option<&AppHandle>,
    uia: Option<(&UIAutomation, &UITreeWalker)>,
    x: i32,
    y: i32,
    own_pid: u32,
) -> HoverInspection {
    let cursor = serde_json::json!({ "x": x, "y": y });

    // Priority 0: If Dose 2 revealed an organic photo cutout or expanded submenu item at `(x, y)`,
    // highlight it directly with zero background dwell ring or overlapping rectangle collision!
    if let Some(rev) = brush_scan::find_revealed_item_at(x, y) {
        let lbl = if rev.label.trim().is_empty() {
            rev.role.clone()
        } else {
            truncate_chars(&rev.label, 32)
        };
        return HoverInspection {
            ok: true,
            kind: HoverTargetKind::Element,
            target_key: rev.key,
            // For organic photo polygons, overlay.js already renders the cyan silhouette — suppress
            // the redundant outer blue rectangle while keeping the crisp semantic label!
            rect: if rev.polygon.is_some() {
                None
            } else {
                Some(rev.rect)
            },
            cursor,
            label: lbl,
            ..HoverInspection::default()
        };
    }

    let (root_hwnd, target_pid, win_title, win_class) = resolve_root_window_at(x, y);
    if target_pid == 0 || (own_pid != 0 && target_pid == own_pid && !allow_self_pick()) {
        return HoverInspection {
            ok: false,
            kind: HoverTargetKind::None,
            target_key: String::new(),
            rect: None,
            cursor,
            label: String::new(),
            ..HoverInspection::default()
        };
    }

    let win_rect = get_window_screen_rect(root_hwnd);
    let target_exe = office::fast_exe_basename_for_pid(target_pid);
    let prof = profile::get_effective_profile(&target_exe);
    if let Some(a) = app {
        if !target_exe.is_empty() && !profile::is_known_profile(&target_exe) {
            self_heal::maybe_trigger_first_time_onboarding(a, root_hwnd, &target_exe, (x, y));
        }
    }
    let ignore_bg = should_ignore_background_for_app(&target_exe, &win_class);

    // P0-1 + CAD UX: Never run UIA hover traversal or 1s background dwell ring on SolidWorks.
    // Uses universal L2 MSAA Hit-Map -> L3 Static Visual Hit-Map + Win32 controls (<0.3ms cached)
    // + Stage B passive Tooltip Catcher / cached OCR enrichment!
    if solidworks::is_solidworks_exe(&target_exe) {
        if let Some(ctrl) = solidworks::inspect_win32_ui_control_at(root_hwnd, x, y, false) {
            self_heal::record_hover_stability(app, &target_exe, (x, y), ctrl.rect);
            let enriched = enricher::enrich_box_semantics(
                HWND(ctrl.hwnd_raw as *mut std::ffi::c_void),
                target_pid,
                &target_exe,
                ctrl.rect,
                &ctrl.text,
                &ctrl.description,
                &ctrl.role,
                None,
                false,
            );
            let display = if !enriched.label.is_empty() {
                enriched.label
            } else {
                ctrl.display_label()
            };
            let key = format!(
                "sw-ui:{}:{}:{}:{}:{}",
                ctrl.hwnd_raw, ctrl.rect.x, ctrl.rect.y, ctrl.rect.w, ctrl.rect.h
            );
            return HoverInspection {
                ok: true,
                kind: HoverTargetKind::Element,
                target_key: key,
                rect: Some(ctrl.rect),
                cursor,
                label: truncate_chars(&display, 32),
                ..HoverInspection::default()
            };
        }
        return HoverInspection {
            ok: false,
            kind: HoverTargetKind::None,
            target_key: String::new(),
            rect: None,
            cursor,
            label: String::new(),
            ..HoverInspection::default()
        };
    }

    let office_hit = office::detect_office_canvas_at(x, y);
    let mut office_ppt_slide_rect: Option<ScreenRect> = None;
    if let Some(ref hit) = office_hit {
        if hit.in_canvas {
            let hwnd_raw = hit.root_hwnd.0 as isize;
            match hit.kind {
                office::OfficeAppKind::PowerPoint => {
                    let broker = resolve_hover_broker(app);
                    let lookup = ppt_com::lookup_or_refresh_ppt_hover_at(
                        broker,
                        hit.root_hwnd,
                        hit.pid,
                        &hit.exe_name,
                        win_rect,
                        hit.canvas_rect,
                        hit.dpi_scale,
                        x,
                        y,
                    );
                    let prev_ppt = read_fresh_micro_state(&PPT_HOVER_MICRO_STATE, hwnd_raw);
                    match resolve_ppt_hover_inspection(
                        lookup,
                        target_pid,
                        cursor.clone(),
                        prev_ppt.as_ref(),
                    ) {
                        PptHoverResolution::Return {
                            inspection,
                            store_micro_state,
                        } => {
                            if let Some(micro) = store_micro_state {
                                write_micro_state(&PPT_HOVER_MICRO_STATE, hwnd_raw, Some(*micro));
                            }
                            return *inspection;
                        }
                        PptHoverResolution::OutsideSlideChrome(slide_rc) => {
                            write_micro_state(&PPT_HOVER_MICRO_STATE, hwnd_raw, None);
                            office_ppt_slide_rect = slide_rc;
                        }
                    }
                }
                office::OfficeAppKind::Word => {
                    // Unblock Word / WPS Writer canvas hover: probe single-page paper bounds via
                    // persistent STA COM and return `HoverTargetKind::Background` with
                    // `dwell_allowed: true` so the 1s blue dwell ring locks blank & content pages.
                    let broker = resolve_hover_broker(app);
                    let lookup = word_com::lookup_or_refresh_word_page_hover(
                        &broker,
                        hit.root_hwnd,
                        Some(hit.pid),
                        &hit.exe_name,
                        win_rect,
                        hit.canvas_rect,
                        hit.dpi_scale,
                        x,
                        y,
                    );
                    let prev_word = read_fresh_micro_state(&WORD_HOVER_MICRO_STATE, hwnd_raw);
                    let (inspection, micro_update) = resolve_word_hover_inspection(
                        lookup,
                        hwnd_raw,
                        cursor,
                        prev_word.as_ref(),
                    );
                    if let Some(next_micro) = micro_update {
                        write_micro_state(&WORD_HOVER_MICRO_STATE, hwnd_raw, next_micro);
                    }
                    return inspection;
                }
                office::OfficeAppKind::Excel => {
                    return HoverInspection {
                        ok: false,
                        kind: HoverTargetKind::None,
                        target_key: String::new(),
                        rect: None,
                        cursor,
                        label: String::new(),
                        ..HoverInspection::default()
                    };
                }
            }
        }
    }

    if visio_com::is_visio_window(&target_exe, &win_class, &win_title) {
        let (_child_hwnd, child_cls, _) = resolve_child_hwnd_at(root_hwnd, x, y);
        let in_visio_canvas = child_cls.eq_ignore_ascii_case("VISIOG");
        let on_visio_ribbon = child_cls.eq_ignore_ascii_case("NetUIHWND");
        if !on_visio_ribbon {
            let hwnd_raw = root_hwnd.0 as isize;
            let broker = resolve_hover_broker(app);
            let dpi_scale = crate::window::dpi_scale_for_hwnd(root_hwnd);
            let lookup = visio_com::lookup_or_refresh_visio_hover_at(
                broker,
                root_hwnd,
                target_pid,
                win_rect,
                dpi_scale,
                x,
                y,
            );
            let prev_visio = read_fresh_micro_state(&VISIO_HOVER_MICRO_STATE, hwnd_raw);
            match resolve_visio_hover_inspection(
                lookup,
                hwnd_raw,
                in_visio_canvas,
                cursor.clone(),
                prev_visio.as_ref(),
            ) {
                VisioHoverResolution::Return {
                    inspection,
                    store_micro_state,
                } => {
                    if let Some(micro) = store_micro_state {
                        write_micro_state(&VISIO_HOVER_MICRO_STATE, hwnd_raw, Some(*micro));
                    }
                    return *inspection;
                }
                VisioHoverResolution::FallthroughToUia => {
                    write_micro_state(&VISIO_HOVER_MICRO_STATE, hwnd_raw, None);
                }
            }
        }
    }

    if autocad_com::is_autocad_window(&target_exe, &win_class, &win_title) {
        let (_child_hwnd, child_cls, _) = resolve_child_hwnd_at(root_hwnd, x, y);
        let on_autocad_toolbar = is_autocad_toolbar_or_ribbon_class(&child_cls);
        if !on_autocad_toolbar {
            let in_autocad_canvas = is_autocad_canvas_class(&child_cls);
            let hwnd_raw = root_hwnd.0 as isize;
            let broker = resolve_hover_broker(app);
            let dpi_scale = grounding::dpi_scale_for_point(x, y);
            let lookup = autocad_com::lookup_or_refresh_autocad_hover_at(
                broker,
                root_hwnd,
                target_pid,
                win_rect,
                dpi_scale,
                x,
                y,
            );
            let prev_acad = read_fresh_micro_state(&AUTOCAD_HOVER_MICRO_STATE, hwnd_raw);
            match resolve_autocad_hover_inspection(
                lookup,
                in_autocad_canvas,
                cursor.clone(),
                prev_acad.as_ref(),
            ) {
                AutoCadHoverResolution::Return {
                    inspection,
                    micro_update,
                } => {
                    if let Some(next_micro) = micro_update {
                        write_micro_state(
                            &AUTOCAD_HOVER_MICRO_STATE,
                            hwnd_raw,
                            next_micro.map(|b| *b),
                        );
                    }
                    return *inspection;
                }
                AutoCadHoverResolution::FallthroughToHitmap => {
                    write_micro_state(&AUTOCAD_HOVER_MICRO_STATE, hwnd_raw, None);
                }
            }
        }
    }

    let office_subband =
        derive_symmetric_office_subband(office_hit.as_ref(), win_rect, office_ppt_slide_rect, x, y);

    // For UIA-forbidden or Hit-Map-first apps (Blender, RDP/ToDesk/Sunlogin, AutoCAD, Photoshop,
    // or auto-healed slow legacy apps), run universal L2 MSAA -> L3 Static Visual Hit-Map directly!
    let prefer_hitmap_first = prof.uia_policy == profile::UiaPolicy::Forbidden
        || !matches!(
            prof.preferred_layers.first(),
            Some(profile::GroundingLayer::Uia)
        );
    if prefer_hitmap_first {
        if let Some((entry, child_hwnd, _cls)) = inspect_non_uia_hitmap_at(root_hwnd, x, y, &prof) {
            self_heal::record_hover_stability(app, &target_exe, (x, y), entry.rect);
            let enriched = enricher::enrich_box_semantics(
                child_hwnd,
                target_pid,
                &target_exe,
                entry.rect,
                &entry.label,
                &entry.description,
                &entry.role,
                None,
                false,
            );
            let label = if enriched.label.is_empty() {
                enriched.role
            } else {
                truncate_chars(&enriched.label, 32)
            };
            let target_key = format!(
                "hm:{}:{}:{}:{}:{}",
                child_hwnd.0 as isize, entry.rect.x, entry.rect.y, entry.rect.w, entry.rect.h
            );
            return HoverInspection {
                ok: true,
                kind: HoverTargetKind::Element,
                target_key,
                rect: Some(entry.rect),
                cursor,
                label,
                ..HoverInspection::default()
            };
        }
        if prof.uia_policy == profile::UiaPolicy::Forbidden {
            if !ignore_bg && win_rect.w > 24 && win_rect.h > 24 {
                return HoverInspection {
                    ok: true,
                    kind: HoverTargetKind::Background,
                    target_key: format!(
                        "bg:{}:{}:{}:{}:{}",
                        target_pid, win_rect.x, win_rect.y, win_rect.w, win_rect.h
                    ),
                    rect: Some(win_rect),
                    cursor,
                    label: format_background_label(None, &win_title, &win_class),
                    dwell_allowed: true,
                    ..HoverInspection::default()
                };
            }
            return HoverInspection {
                ok: false,
                kind: HoverTargetKind::None,
                target_key: String::new(),
                rect: None,
                cursor,
                label: String::new(),
                ..HoverInspection::default()
            };
        }
    }

    let uia_t0 = std::time::Instant::now();
    let uia_outcome = uia_fast::inspect_point_hover_outcome(
        uia_fast::UiaBudget::Hover,
        root_hwnd,
        target_pid,
        x,
        y,
        false,
    );
    let ran_fast_uia = !uia_outcome.should_fallback_to_legacy();
    let uia_hover = match uia_outcome {
        uia_fast::FastUiaOutcome::Hit(hit) => Some(hit),
        uia_fast::FastUiaOutcome::EmptyOrFiltered => None,
        uia_fast::FastUiaOutcome::SessionUnavailable => uia.and_then(|(automation, walker)| {
            let el = find_target_uia_element(automation, walker, root_hwnd, target_pid, x, y)?;
            Some(uia_fast::FastUiaHoverResult {
                info: extract_uia_element_info(&el, walker, false),
                has_foreground_child_under_cursor: false,
                card_ancestors: Vec::new(),
                is_hollow_container: false,
            })
        }),
    };
    let uia_elapsed_ms = uia_t0.elapsed().as_millis() as u64;
    if ran_fast_uia || uia.is_some() {
        self_heal::record_uia_latency(app, &target_exe, uia_elapsed_ms, prof.uia_timeout_ms, (x, y));
    }

    if let Some(ref hit) = uia_hover {
        let cursor_signal = uia_fast::query_cursor_interactivity(root_hwnd, target_pid, x, y);
        let mon_scale = grounding::dpi_scale_for_point(x, y);
        let (hover_kind, locked_card_anc_idx) = classify_hover_target_with_card_whitespace_probe(
            &hit.info,
            &hit.card_ancestors,
            (x, y),
            win_rect,
            &win_class,
            cursor_signal,
            hit.has_foreground_child_under_cursor,
            mon_scale,
            probe_card_visual_border_bitblt,
        );
        let info = locked_card_anc_idx
            .and_then(|idx| hit.card_ancestors.get(idx))
            .unwrap_or(&hit.info);
        match hover_kind {
            HoverTargetKind::Element => {
                // If Dose 1 Shake-to-Wake found a much finer button (>= 4x smaller) inside a coarse
                // custom UIA Group/Pane/Custom container, prefer the finer woken button!
                if info.rect.w > 240 || info.rect.h > 140 {
                    let (child_hwnd, _, _) = resolve_child_hwnd_at(root_hwnd, x, y);
                    if let Some(ext) = hitmap::get_cached_entries(
                        child_hwnd.0 as isize,
                        hitmap::HitMapSource::ExternalBoxProvider,
                    )
                    .and_then(|v| hitmap::find_entry_at(&v, x, y))
                    {
                        let uia_area = (info.rect.w.max(1) as i64) * (info.rect.h.max(1) as i64);
                        let ext_area = (ext.rect.w.max(1) as i64) * (ext.rect.h.max(1) as i64);
                        if uia_area >= ext_area * 4 {
                            let enriched = enricher::enrich_box_semantics(
                                child_hwnd,
                                target_pid,
                                &target_exe,
                                ext.rect,
                                &ext.label,
                                &ext.description,
                                &ext.role,
                                None,
                                false,
                            );
                            let lbl = if enriched.label.is_empty() {
                                enriched.role
                            } else {
                                truncate_chars(&enriched.label, 32)
                            };
                            return HoverInspection {
                                ok: true,
                                kind: HoverTargetKind::Element,
                                target_key: format!(
                                    "hm:{}:{}:{}:{}:{}",
                                    child_hwnd.0 as isize,
                                    ext.rect.x,
                                    ext.rect.y,
                                    ext.rect.w,
                                    ext.rect.h
                                ),
                                rect: Some(ext.rect),
                                cursor,
                                label: lbl,
                                ..HoverInspection::default()
                            };
                        }
                    }
                }
                if let Some(subband) = office_subband {
                    if should_drill_coarse_uia_element_into_office_subband(info, &subband) {
                        if let Some((entry, sub_key)) =
                            inspect_office_subband_visual_at(root_hwnd, subband, x, y)
                        {
                            if should_replace_coarse_uia_with_subband_entry(info.rect, entry.rect) {
                                let (child_hwnd, _, _) = resolve_child_hwnd_at(root_hwnd, x, y);
                                let enriched = enricher::enrich_box_semantics(
                                    child_hwnd,
                                    target_pid,
                                    &target_exe,
                                    entry.rect,
                                    &entry.label,
                                    &entry.description,
                                    &entry.role,
                                    None,
                                    false,
                                );
                                let lbl = if enriched.label.is_empty() {
                                    enriched.role
                                } else {
                                    truncate_chars(&enriched.label, 32)
                                };
                                return HoverInspection {
                                    ok: true,
                                    kind: HoverTargetKind::Element,
                                    target_key: format!(
                                        "hm-sub:{}:{}:{}:{}:{}",
                                        sub_key,
                                        entry.rect.x,
                                        entry.rect.y,
                                        entry.rect.w,
                                        entry.rect.h
                                    ),
                                    rect: Some(entry.rect),
                                    cursor,
                                    label: lbl,
                                    ..HoverInspection::default()
                                };
                            }
                        }
                    }
                }
                if locked_card_anc_idx.is_none() {
                    if let Some((entry, child_hwnd, _child_class)) = try_refine_hollow_pane_msaa(
                        root_hwnd,
                        x,
                        y,
                        info,
                        hit.is_hollow_container,
                        &prof,
                    ) {
                        let enriched = enricher::enrich_box_semantics(
                            child_hwnd,
                            target_pid,
                            &target_exe,
                            entry.rect,
                            &entry.label,
                            &entry.description,
                            &entry.role,
                            None,
                            false,
                        );
                        let lbl = if enriched.label.is_empty() {
                            enriched.role
                        } else {
                            truncate_chars(&enriched.label, 32)
                        };
                        return HoverInspection {
                            ok: true,
                            kind: HoverTargetKind::Element,
                            target_key: format!(
                                "hm:{}:{}:{}:{}:{}",
                                child_hwnd.0 as isize,
                                entry.rect.x,
                                entry.rect.y,
                                entry.rect.w,
                                entry.rect.h
                            ),
                            rect: Some(entry.rect),
                            cursor,
                            label: lbl,
                            ..HoverInspection::default()
                        };
                    }
                }
                scout::record_uia_native_hit(&target_exe);
                self_heal::record_hover_box(app, &target_exe, info.rect, win_rect, false, (x, y));
                self_heal::record_hover_stability(app, &target_exe, (x, y), info.rect);
                let display = resolve_primary_element_label(info).unwrap_or_else(|| {
                    if !info.class_name.is_empty() {
                        truncate_chars(&info.class_name, 26)
                    } else {
                        String::new()
                    }
                });
                let label = if display.is_empty() {
                    info.control_type.clone()
                } else {
                    format!("{} · {}", info.control_type, display)
                };
                let target_key = format!(
                    "el:{}:{}:{}:{}:{}",
                    target_pid, info.control_type_id, info.rect.x, info.rect.y, info.rect.w
                );
                return HoverInspection {
                    ok: true,
                    kind: HoverTargetKind::Element,
                    target_key,
                    rect: Some(info.rect),
                    cursor,
                    label,
                    ..HoverInspection::default()
                };
            }
            HoverTargetKind::Background => {
                // Step down to cached Dose 1 / Scheme B OmniParser / MSAA / StaticVisual Hit-Map
                // when UIA only sees a monolithic pane or custom Canvas over a toolbar!
                let (child_hwnd, _, _) = resolve_child_hwnd_at(root_hwnd, x, y);
                if let Some(entry) = hitmap::lookup_cached_any_source(child_hwnd.0 as isize, x, y) {
                    let enriched = enricher::enrich_box_semantics(
                        child_hwnd,
                        target_pid,
                        &target_exe,
                        entry.rect,
                        &entry.label,
                        &entry.description,
                        &entry.role,
                        None,
                        false,
                    );
                    let label = if enriched.label.is_empty() {
                        enriched.role
                    } else {
                        truncate_chars(&enriched.label, 32)
                    };
                    return HoverInspection {
                        ok: true,
                        kind: HoverTargetKind::Element,
                        target_key: format!(
                            "hm:{}:{}:{}:{}:{}",
                            child_hwnd.0 as isize,
                            entry.rect.x,
                            entry.rect.y,
                            entry.rect.w,
                            entry.rect.h
                        ),
                        rect: Some(entry.rect),
                        cursor,
                        label,
                        ..HoverInspection::default()
                    };
                }
                if let Some(subband) = office_subband {
                    if let Some((entry, sub_key)) =
                        inspect_office_subband_visual_at(root_hwnd, subband, x, y)
                    {
                        let enriched = enricher::enrich_box_semantics(
                            child_hwnd,
                            target_pid,
                            &target_exe,
                            entry.rect,
                            &entry.label,
                            &entry.description,
                            &entry.role,
                            None,
                            false,
                        );
                        let label = if enriched.label.is_empty() {
                            enriched.role
                        } else {
                            truncate_chars(&enriched.label, 32)
                        };
                        return HoverInspection {
                            ok: true,
                            kind: HoverTargetKind::Element,
                            target_key: format!(
                                "hm-sub:{}:{}:{}:{}:{}",
                                sub_key, entry.rect.x, entry.rect.y, entry.rect.w, entry.rect.h
                            ),
                            rect: Some(entry.rect),
                            cursor,
                            label,
                            ..HoverInspection::default()
                        };
                    }
                }
                if let Some((entry, child_hwnd, _cls)) =
                    inspect_non_uia_hitmap_at(root_hwnd, x, y, &prof)
                {
                    let enriched = enricher::enrich_box_semantics(
                        child_hwnd,
                        target_pid,
                        &target_exe,
                        entry.rect,
                        &entry.label,
                        &entry.description,
                        &entry.role,
                        None,
                        false,
                    );
                    let label = if enriched.label.is_empty() {
                        enriched.role
                    } else {
                        truncate_chars(&enriched.label, 32)
                    };
                    return HoverInspection {
                        ok: true,
                        kind: HoverTargetKind::Element,
                        target_key: format!(
                            "hm:{}:{}:{}:{}:{}",
                            child_hwnd.0 as isize,
                            entry.rect.x,
                            entry.rect.y,
                            entry.rect.w,
                            entry.rect.h
                        ),
                        rect: Some(entry.rect),
                        cursor,
                        label,
                        ..HoverInspection::default()
                    };
                }
                if !ignore_bg {
                    let bg_rect = if is_desktop_window_class(&win_class) {
                        if win_rect.w > 24 && win_rect.h > 24 {
                            win_rect
                        } else {
                            info.rect
                        }
                    } else if info.rect.w > 24 && info.rect.h > 24 {
                        info.rect
                    } else {
                        win_rect
                    };
                    if bg_rect.w > 24 && bg_rect.h > 24 {
                        let target_key = format!(
                            "bg:{}:{}:{}:{}:{}",
                            target_pid, bg_rect.x, bg_rect.y, bg_rect.w, bg_rect.h
                        );
                        return HoverInspection {
                            ok: true,
                            kind: HoverTargetKind::Background,
                            target_key,
                            rect: Some(bg_rect),
                            cursor,
                            label: format_background_label(Some(info), &win_title, &win_class),
                            dwell_allowed: true,
                            ..HoverInspection::default()
                        };
                    }
                }
            }
            HoverTargetKind::None => {
                if let Some((entry, sub_key)) = office_subband
                    .and_then(|subband| inspect_office_subband_visual_at(root_hwnd, subband, x, y))
                {
                    let (child_hwnd, _, _) = resolve_child_hwnd_at(root_hwnd, x, y);
                    let enriched = enricher::enrich_box_semantics(
                        child_hwnd,
                        target_pid,
                        &target_exe,
                        entry.rect,
                        &entry.label,
                        &entry.description,
                        &entry.role,
                        None,
                        false,
                    );
                    let label = if enriched.label.is_empty() {
                        enriched.role
                    } else {
                        truncate_chars(&enriched.label, 32)
                    };
                    return HoverInspection {
                        ok: true,
                        kind: HoverTargetKind::Element,
                        target_key: format!(
                            "hm-sub:{}:{}:{}:{}:{}",
                            sub_key, entry.rect.x, entry.rect.y, entry.rect.w, entry.rect.h
                        ),
                        rect: Some(entry.rect),
                        cursor,
                        label,
                        ..HoverInspection::default()
                    };
                }
            }
        }
    } else if let Some((entry, sub_key)) = office_subband
        .and_then(|subband| inspect_office_subband_visual_at(root_hwnd, subband, x, y))
    {
        let (child_hwnd, _, _) = resolve_child_hwnd_at(root_hwnd, x, y);
        let enriched = enricher::enrich_box_semantics(
            child_hwnd,
            target_pid,
            &target_exe,
            entry.rect,
            &entry.label,
            &entry.description,
            &entry.role,
            None,
            false,
        );
        let label = if enriched.label.is_empty() {
            enriched.role
        } else {
            truncate_chars(&enriched.label, 32)
        };
        return HoverInspection {
            ok: true,
            kind: HoverTargetKind::Element,
            target_key: format!(
                "hm-sub:{}:{}:{}:{}:{}",
                sub_key, entry.rect.x, entry.rect.y, entry.rect.w, entry.rect.h
            ),
            rect: Some(entry.rect),
            cursor,
            label,
            ..HoverInspection::default()
        };
    } else if let Some((entry, child_hwnd, _cls)) =
        inspect_non_uia_hitmap_at(root_hwnd, x, y, &prof)
    {
        let enriched = enricher::enrich_box_semantics(
            child_hwnd,
            target_pid,
            &target_exe,
            entry.rect,
            &entry.label,
            &entry.description,
            &entry.role,
            None,
            false,
        );
        let label = if enriched.label.is_empty() {
            enriched.role
        } else {
            truncate_chars(&enriched.label, 32)
        };
        return HoverInspection {
            ok: true,
            kind: HoverTargetKind::Element,
            target_key: format!(
                "hm:{}:{}:{}:{}:{}",
                child_hwnd.0 as isize, entry.rect.x, entry.rect.y, entry.rect.w, entry.rect.h
            ),
            rect: Some(entry.rect),
            cursor,
            label,
            ..HoverInspection::default()
        };
    } else if !ignore_bg && win_rect.w > 24 && win_rect.h > 24 {
        let target_key = format!(
            "bg:{}:{}:{}:{}:{}",
            target_pid, win_rect.x, win_rect.y, win_rect.w, win_rect.h
        );
        return HoverInspection {
            ok: true,
            kind: HoverTargetKind::Background,
            target_key,
            rect: Some(win_rect),
            cursor,
            label: format_background_label(None, &win_title, &win_class),
            dwell_allowed: true,
            ..HoverInspection::default()
        };
    }

    HoverInspection {
        ok: false,
        kind: HoverTargetKind::None,
        target_key: String::new(),
        rect: None,
        cursor,
        label: String::new(),
        ..HoverInspection::default()
    }
}

pub fn is_valid_tap_element(info: &UiaElementInfo) -> bool {
    if info.is_root_or_empty {
        return false;
    }
    let has_identity = !info.name.trim().is_empty()
        || (!info.value.trim().is_empty() && info.value != "[PASSWORD_REDACTED]")
        || !info.automation_id.trim().is_empty();
    has_identity && info.rect.w > 2 && info.rect.h > 2
}

fn extract_uia_element_info(
    el: &UIElement,
    walker: &UITreeWalker,
    include_ancestors_and_text: bool,
) -> UiaElementInfo {
    let name = el.get_name().unwrap_or_default().trim().to_string();
    let ct = el.get_control_type().unwrap_or(ControlType::Custom);
    let ct_name = format!("{ct:?}");
    let ct_id = ct as i32;
    let automation_id = el
        .get_automation_id()
        .unwrap_or_default()
        .trim()
        .to_string();
    let class_name = el.get_classname().unwrap_or_default().trim().to_string();
    let help_text = el.get_help_text().unwrap_or_default().trim().to_string();

    let is_password = el
        .get_property_value(UIProperty::IsPassword)
        .ok()
        .and_then(|v| v.try_into().ok())
        .unwrap_or(false);

    let value = if is_password {
        "[PASSWORD_REDACTED]".to_string()
    } else {
        el.get_property_value(UIProperty::ValueValue)
            .ok()
            .map(|v| clean_uia_variant_string(&v.to_string()))
            .unwrap_or_default()
    };

    let rect = match el.get_bounding_rectangle() {
        Ok(r) => ScreenRect {
            x: r.get_left(),
            y: r.get_top(),
            w: (r.get_right() - r.get_left()).max(0),
            h: (r.get_bottom() - r.get_top()).max(0),
        },
        Err(_) => ScreenRect {
            x: 0,
            y: 0,
            w: 0,
            h: 0,
        },
    };

    // Check whether element is the root window itself
    let parent_opt = walker.get_parent(el).ok();
    let grand_parent_opt = parent_opt.as_ref().and_then(|p| walker.get_parent(p).ok());
    let is_top_window = ct == ControlType::Window || grand_parent_opt.is_none();

    let mut sibling_index = 0usize;
    let mut ancestors = Vec::new();
    let mut text_snippet = String::new();
    let mut affordance = None;

    if include_ancestors_and_text {
        affordance = Some(UiaAffordance::extract(el));
        // Count previous siblings (capped by shared uia_logic limit)
        let mut prev_cur = el.clone();
        for _ in 0..uia_logic::MAX_PREV_SIBLING_SCAN {
            if let Ok(prev) = walker.get_previous_sibling(&prev_cur) {
                sibling_index += 1;
                prev_cur = prev;
            } else {
                break;
            }
        }

        // Walk up ancestor levels
        let mut cur = el.clone();
        for _ in 0..uia_logic::MAX_ANCESTOR_WALK_DEPTH {
            let Ok(p) = walker.get_parent(&cur) else {
                break;
            };
            let p_ct = p.get_control_type().unwrap_or(ControlType::Custom);
            let p_name_raw = p.get_name().unwrap_or_default();
            let p_aid = p.get_automation_id().unwrap_or_default();
            let p_class = p.get_classname().unwrap_or_default();
            if p_name_raw.trim().is_empty() && p_aid.trim().is_empty() && p_ct == ControlType::Pane
            {
                // Likely desktop root; stop climbing if its parent doesn't exist
                if walker.get_parent(&p).is_err() {
                    break;
                }
            }
            let p_ct_str = format!("{p_ct:?}");
            ancestors.push(format_ancestor_entry_with_class(
                &p_ct_str,
                &p_name_raw,
                &p_aid,
                &p_class,
            ));
            cur = p;
        }

        if !is_password {
            if let Ok(tp) = el.get_pattern::<UITextPattern>() {
                if let Ok(dr) = tp.get_document_range() {
                    if let Ok(t) = dr.get_text(uia_logic::TEXT_PATTERN_MAX_CHARS) {
                        text_snippet = t.trim().to_string();
                    }
                }
            }
        }
    }

    UiaElementInfo {
        name,
        control_type: ct_name,
        control_type_id: ct_id,
        automation_id,
        class_name,
        value,
        help_text,
        text_snippet,
        rect,
        sibling_index,
        ancestors,
        is_root_or_empty: is_top_window,
        affordance,
        ..Default::default()
    }
}

pub fn capture_mousedown_snapshot(x: i32, y: i32) -> Option<RawScreenCapture> {
    let (root_hwnd, pid, _, _) = resolve_root_window_at(x, y);
    if pid == 0 {
        return None;
    }
    capture_target_window_bitblt(root_hwnd, x, y).ok()
}

pub fn execute_tap_pick(
    app: &AppHandle,
    x: i32,
    y: i32,
    pre_capture: Option<RawScreenCapture>,
    allow_background: bool,
) {
    let Some(shared) = app.try_state::<AppShared>() else {
        return;
    };

    // Priority 0: If the user clicked a Dose 2 revealed item (organic photo cutout, expanded submenu item,
    // or VLM-corrected control), pick it FIRST before Office/SolidWorks tap handlers can hijack it!
    if let Some(rev) = brush_scan::find_revealed_item_at(x, y) {
        let (root_hwnd, target_pid, win_title, _win_class) = resolve_root_window_at(x, y);
        let cfg = shared.config.lock().map(|c| c.clone()).unwrap_or_default();
        let n = shared.allocate_pick_number();
        let capsule_id = next_pick_capsule_id(n);
        let badge = circled_badge(n);
        emit_overlay_picked(
            app,
            serde_json::json!({ "n": n, "rect": rev.rect }),
            &capsule_id,
            root_hwnd,
            target_pid,
        );
        let owned_cap;
        let raw_ref = match pre_capture.as_ref() {
            Some(r) => Some(r),
            None => {
                owned_cap = capture_target_window_bitblt(root_hwnd, x, y).ok();
                owned_cap.as_ref()
            }
        };
        let screenshots = save_blue_dual_paths(app, raw_ref, Some(rev.rect), &[], &[], n, &cfg);
        let target_exe = office::fast_exe_basename_for_pid(target_pid);
        let lbl = if rev.label.trim().is_empty() {
            rev.role.clone()
        } else {
            rev.label.clone()
        };
        let (kind_tag, detail_tag) = match rev.semantic_kind.as_str() {
            "photo_object" => ("photo_semantic_cutout", "智能语义抠图"),
            "menu_item" => ("expanded_submenu_item", "展开子菜单项"),
            _ => ("vlm_corrected_ui", "视觉模型纠偏控件"),
        };
        let mut lines = vec![
            format!("[DSB-PICK #{n} | kind={kind_tag}]"),
            format!(
                "应用: {} | 主体: label=\"{}\" role={} rect=({},{},{}x{})",
                target_exe, lbl, rev.role, rev.rect.x, rev.rect.y, rev.rect.w, rev.rect.h
            ),
        ];
        if let Some(poly) = rev.polygon.as_ref() {
            lines.push(format!("polygon_vertices: {}", poly.len()));
        }
        if !win_title.trim().is_empty() {
            lines.push(format!("window: \"{}\"", win_title.trim()));
        }
        push_blue_dual_screenshot_lines(&mut lines, &screenshots);
        lines.push("[/DSB-PICK]".to_string());
        let mut cap = CapsulePayload {
            summary: CapsuleQuoteSummary {
                label: badge.clone(),
                title: truncate_chars(&format!("{badge} {lbl}"), 44),
                detail: truncate_chars(detail_tag, 44),
                body: truncate_chars(&format!("{lbl} ({}x{})", rev.rect.w, rev.rect.h), 110),
            },
            text: lines.join("\n"),
        };
        let win_rect = get_window_screen_rect(root_hwnd);
        let mon = MonitorSpace::for_point(x, y, root_hwnd);
        let base_hint = cua_bridge::build_cua_target_hint_for_region(
            target_pid,
            root_hwnd.0 as isize,
            rev.rect,
            Some((x, y)),
            Some(win_rect),
            &rev.role,
            &lbl,
        );
        let mut meta = serde_json::json!({
            "exe": target_exe,
        });
        attach_cua_target_to_capsule(&mut cap, base_hint, &[], mon.dpi_scale as f32, &mut meta);
        inject_capsule_into_bar_with_meta(app, &cap, Some(&capsule_id), Some(meta));
        return;
    }

    // Specialized Office / WPS tap handling:
    // - Excel / WPS Spreadsheets: single-click picks a single worksheet cell
    // - PowerPoint / WPS Presentation: single-click picks a single design element (text/shape/table/picture)
    if try_execute_office_tap_pick(
        app,
        &shared,
        x,
        y,
        pre_capture.as_ref(),
        allow_background,
    ) {
        return;
    }

    // Specialized SolidWorks tap handling:
    // - FeatureManager tree items -> exact feature COM readback (type, dims, parents/children)
    // - 3D graphics viewport -> ray-pick (SelectByRay) + owning feature + Zegel-SWE semantic selectors
    // - Pre-selected faces/edges/features/components/dims -> full ISelectionMgr readback into blue capsule
    if try_execute_solidworks_tap_pick(app, &shared, x, y, pre_capture.as_ref()) {
        return;
    }

    let (root_hwnd, target_pid, win_title, win_class) = resolve_root_window_at(x, y);
    if target_pid == 0 {
        return;
    }

    let win_rect = get_window_screen_rect(root_hwnd);
    let target_exe = office::fast_exe_basename_for_pid(target_pid);
    // P0-1 + CAD UX: Never fall through to UIA or background pick on SolidWorks.
    if solidworks::is_solidworks_exe(&target_exe) {
        return;
    }

    // Visio diagram single-node COM pick when clicking inside Visio drawing canvas (not Ribbon).
    if visio_com::is_visio_window(&target_exe, &win_class, &win_title) {
        let (_ch, child_cls, _) = resolve_child_hwnd_at(root_hwnd, x, y);
        if !child_cls.eq_ignore_ascii_case("NetUIHWND") {
            if let Some(visio_sel) = visio_com::pick_visio_node_at(
                &shared.broker,
                root_hwnd,
                Some(target_pid),
                x,
                y,
            ) {
                let cfg = shared.config.lock().map(|c| c.clone()).unwrap_or_default();
                let n = shared.allocate_pick_number();
                let capsule_id = next_pick_capsule_id(n);
                let proc_meta = inspect_process(target_pid, &cfg.app_source_map);
                let mon = MonitorSpace::for_point(x, y, root_hwnd);
                emit_overlay_picked(
                    app,
                    serde_json::json!({
                        "n": n,
                        "mode": "visio_node",
                        "rect": visio_sel.bounding_rect,
                        "geometry": serde_json::to_value(&visio_sel.geometry).unwrap_or(serde_json::Value::Null),
                    }),
                    &capsule_id,
                    root_hwnd,
                    target_pid,
                );
                let owned_cap;
                let raw_ref = match pre_capture.as_ref() {
                    Some(r) => Some(r),
                    None => {
                        owned_cap = capture_target_window_bitblt(root_hwnd, x, y).ok();
                        owned_cap.as_ref()
                    }
                };
                let screenshots = if is_conformal_geometry(&visio_sel.geometry) {
                    save_geometry_dual_paths(
                        app,
                        raw_ref,
                        &visio_sel.geometry,
                        n,
                        CaptureAnnotationColor::Blue,
                        &cfg,
                    )
                } else {
                    save_blue_dual_paths(
                        app,
                        raw_ref,
                        Some(visio_sel.bounding_rect),
                        &[],
                        &[],
                        n,
                        &cfg,
                    )
                };
                let grounding_lines = grounding::format_tap_grounding(
                    root_hwnd,
                    win_rect,
                    &mon,
                    (x, y),
                    visio_sel.bounding_rect,
                    "VisioShape",
                    None,
                );
                let (capsule, meta) = build_visio_selection_capsule(&VisioSelectionCapsuleInput {
                    n,
                    kind: "visio_node",
                    gesture_tag: "tap",
                    gesture_zh: "Visio 单点",
                    pid: target_pid,
                    hwnd: root_hwnd.0 as isize,
                    win_rect,
                    anchor_pt: (x, y),
                    dpi_scale: mon.dpi_scale as f32,
                    win_title: &win_title,
                    win_class: &win_class,
                    proc_meta: &proc_meta,
                    selection: &visio_sel,
                    grounding_lines: &grounding_lines,
                    screenshots: &screenshots,
                });
                log::info!(
                    "Committed Visio Tap Pick #{n}: displayName='{}' rect=({},{},{}x{}) screenshot={:?}",
                    visio_sel.display_name,
                    visio_sel.bounding_rect.x,
                    visio_sel.bounding_rect.y,
                    visio_sel.bounding_rect.w,
                    visio_sel.bounding_rect.h,
                    screenshots.annotated
                );
                inject_capsule_into_bar_with_meta(app, &capsule, Some(&capsule_id), Some(meta));
                return;
            }
        }
    }

    // AutoCAD single-entity COM pick when clicking inside AutoCAD drawing canvas (not toolbar/ribbon).
    if autocad_com::is_autocad_window(&target_exe, &win_class, &win_title) {
        let (_ch, child_cls, _) = resolve_child_hwnd_at(root_hwnd, x, y);
        if !is_autocad_toolbar_or_ribbon_class(&child_cls) {
            let mon = MonitorSpace::for_point(x, y, root_hwnd);
            if let Some(acad_sel) = autocad_com::pick_autocad_entity_at(
                &shared.broker,
                root_hwnd,
                Some(target_pid),
                mon.dpi_scale,
                x,
                y,
            ) {
                let cfg = shared.config.lock().map(|c| c.clone()).unwrap_or_default();
                let n = shared.allocate_pick_number();
                let capsule_id = next_pick_capsule_id(n);
                let proc_meta = inspect_process(target_pid, &cfg.app_source_map);
                let owned_cap;
                let raw_ref = match pre_capture.as_ref() {
                    Some(r) => Some(r),
                    None => {
                        owned_cap = capture_target_window_bitblt(root_hwnd, x, y).ok();
                        owned_cap.as_ref()
                    }
                };
                emit_overlay_picked(
                    app,
                    serde_json::json!({
                        "n": n,
                        "mode": "autocad_entity",
                        "rect": acad_sel.bounding_rect,
                        "geometry": serde_json::to_value(&acad_sel.geometry).unwrap_or(serde_json::Value::Null),
                    }),
                    &capsule_id,
                    root_hwnd,
                    target_pid,
                );
                let screenshots = if is_conformal_geometry(&acad_sel.geometry) {
                    save_geometry_dual_paths(
                        app,
                        raw_ref,
                        &acad_sel.geometry,
                        n,
                        CaptureAnnotationColor::Blue,
                        &cfg,
                    )
                } else {
                    save_blue_dual_paths(
                        app,
                        raw_ref,
                        Some(acad_sel.bounding_rect),
                        &[],
                        &[],
                        n,
                        &cfg,
                    )
                };
                let grounding_lines = grounding::format_tap_grounding(
                    root_hwnd,
                    win_rect,
                    &mon,
                    (x, y),
                    acad_sel.bounding_rect,
                    "AutoCadEntity",
                    None,
                );
                let (capsule, meta) =
                    build_autocad_selection_capsule(&AutoCadSelectionCapsuleInput {
                        n,
                        kind: "autocad_entity",
                        gesture_tag: "tap",
                        gesture_zh: "AutoCAD 单点",
                        pid: target_pid,
                        hwnd: root_hwnd.0 as isize,
                        win_rect,
                        anchor_pt: (x, y),
                        dpi_scale: mon.dpi_scale as f32,
                        win_title: &win_title,
                        win_class: &win_class,
                        proc_meta: &proc_meta,
                        selection: &acad_sel,
                        grounding_lines: &grounding_lines,
                        screenshots: &screenshots,
                    });
                log::info!(
                    "Committed AutoCAD Tap Pick #{n}: displayName='{}' rect=({},{},{}x{}) screenshot={:?}",
                    acad_sel.display_name,
                    acad_sel.bounding_rect.x,
                    acad_sel.bounding_rect.y,
                    acad_sel.bounding_rect.w,
                    acad_sel.bounding_rect.h,
                    screenshots.annotated
                );
                inject_capsule_into_bar_with_meta(app, &capsule, Some(&capsule_id), Some(meta));
                return;
            }
        }
    }

    let office_hit_tap = office::detect_office_canvas_at(x, y);
    let office_subband =
        derive_symmetric_office_subband(office_hit_tap.as_ref(), win_rect, None, x, y);

    let prof = profile::get_effective_profile(&target_exe);
    let ignore_bg = should_ignore_background_for_app(&target_exe, &win_class);

    // Universal L2/L3 Hit-Map tap pick for UIA-forbidden / Hit-Map-first apps (AutoCAD, Blender,
    // Photoshop, RDP/ToDesk/Sunlogin, or auto-healed legacy apps) with Stage B semantic enrichment
    // (Native MSAA/Win32 + Passive Tooltip Catcher + 10ms built-in Windows OCR)!
    let prefer_hitmap_first = prof.uia_policy == profile::UiaPolicy::Forbidden
        || !matches!(
            prof.preferred_layers.first(),
            Some(profile::GroundingLayer::Uia)
        );
    let mut picked_hitmap: Option<(hitmap::HitMapEntry, HWND, String)> = None;
    if prefer_hitmap_first {
        picked_hitmap = inspect_non_uia_hitmap_at(root_hwnd, x, y, &prof);
    }

    let mut uia_hover = if picked_hitmap.is_none() && prof.uia_policy != profile::UiaPolicy::Forbidden {
        match uia_fast::inspect_point_hover_outcome(
            uia_fast::UiaBudget::Tap,
            root_hwnd,
            target_pid,
            x,
            y,
            true,
        ) {
            uia_fast::FastUiaOutcome::Hit(hit) => Some(hit),
            uia_fast::FastUiaOutcome::EmptyOrFiltered => None,
            uia_fast::FastUiaOutcome::SessionUnavailable => UIAutomation::new().ok().and_then(|auto| {
                let walker = auto.get_control_view_walker().ok()?;
                let el = find_target_uia_element(&auto, &walker, root_hwnd, target_pid, x, y)?;
                Some(uia_fast::FastUiaHoverResult {
                    info: extract_uia_element_info(&el, &walker, true),
                    has_foreground_child_under_cursor: false,
                    card_ancestors: Vec::new(),
                    is_hollow_container: false,
                })
            }),
        }
    } else {
        None
    };

    if picked_hitmap.is_none() && uia_hover.is_none() {
        if let Some(sess) = frozen_session::current_frozen_session() {
            if let Some(ctrl) = frozen_session::hit_test_frozen_control(&sess, x, y) {
                uia_hover = Some(uia_fast::FastUiaHoverResult {
                    info: UiaElementInfo {
                        name: ctrl.name.clone(),
                        control_type: ctrl.role.clone(),
                        automation_id: ctrl.automation_id.clone(),
                        class_name: ctrl.class_name.clone(),
                        rect: ctrl.rect,
                        ..Default::default()
                    },
                    has_foreground_child_under_cursor: false,
                    card_ancestors: Vec::new(),
                    is_hollow_container: false,
                });
            }
        }
    }

    let cursor_signal = if prof.uia_policy != profile::UiaPolicy::Forbidden {
        uia_fast::query_cursor_interactivity(root_hwnd, target_pid, x, y)
    } else {
        uia_logic::CursorInteractivitySignal::default()
    };
    let tap_dpi_scale = grounding::dpi_scale_for_point(x, y);
    let tap_border_probe = |card_rect: ScreenRect| -> bool {
        if let Some(ref raw) = pre_capture {
            if hitmap::has_visual_card_border_in_rgba(
                &raw.image,
                raw.origin_x,
                raw.origin_y,
                card_rect,
            ) {
                return true;
            }
        }
        probe_card_visual_border_bitblt(card_rect)
    };
    let tap_classified = uia_hover.as_ref().map(|hit| {
        classify_hover_target_with_card_whitespace_probe(
            &hit.info,
            &hit.card_ancestors,
            (x, y),
            win_rect,
            &win_class,
            cursor_signal,
            hit.has_foreground_child_under_cursor,
            tap_dpi_scale,
            tap_border_probe,
        )
    });

    // Tap-path symmetry with Hover for Office / WPS chrome subbands (TopRibbon, LeftThumbnailStrip,
    // BottomNotesBar, RightSidebarHeader, RightCefSidebar, RightQtSidebar, RightIconRail, StatusBar)
    // and Dose 1 Shake-to-Wake cached buttons.
    if picked_hitmap.is_none() {
        if let (Some((HoverTargetKind::Element, anc_idx)), Some(ref hit)) =
            (tap_classified, &uia_hover)
        {
            let info = anc_idx
                .and_then(|idx| hit.card_ancestors.get(idx))
                .unwrap_or(&hit.info);
            if let Some(subband) = office_subband {
                if should_drill_coarse_uia_element_into_office_subband(info, &subband) {
                    if let Some((entry, _sub_key)) =
                        inspect_office_subband_visual_at(root_hwnd, subband, x, y)
                    {
                        if should_replace_coarse_uia_with_subband_entry(info.rect, entry.rect) {
                            let (child_hwnd, _, _) = resolve_child_hwnd_at(root_hwnd, x, y);
                            picked_hitmap =
                                Some((entry, child_hwnd, subband.class_hint().to_string()));
                        }
                    }
                }
            }
            if picked_hitmap.is_none() && anc_idx.is_none() {
                if let Some((entry, child_hwnd, child_class)) = try_refine_hollow_pane_msaa(
                    root_hwnd,
                    x,
                    y,
                    info,
                    hit.is_hollow_container,
                    &prof,
                ) {
                    picked_hitmap = Some((entry, child_hwnd, child_class));
                }
            }
        } else {
            let (child_hwnd, child_class, _) = resolve_child_hwnd_at(root_hwnd, x, y);
            if let Some(entry) = hitmap::lookup_cached_any_source(child_hwnd.0 as isize, x, y) {
                picked_hitmap = Some((entry, child_hwnd, child_class));
            } else if let Some(subband) = office_subband {
                if let Some((entry, _sub_key)) =
                    inspect_office_subband_visual_at(root_hwnd, subband, x, y)
                {
                    picked_hitmap = Some((entry, child_hwnd, subband.class_hint().to_string()));
                }
            }
        }
    }

    let (attr_hwnd, attr_title, attr_class, attr_rect) =
        resolve_owner_document_window(root_hwnd, target_pid, &win_title, &win_class, win_rect);

    if let Some((entry, child_hwnd, child_class)) = picked_hitmap {
        let cfg = shared.config.lock().map(|c| c.clone()).unwrap_or_default();
        let n = shared.allocate_pick_number();
        let badge = circled_badge(n);
        let owned_cap;
        let raw_ref = match pre_capture.as_ref() {
            Some(r) => Some(r),
            None => {
                owned_cap = capture_target_window_bitblt(root_hwnd, x, y).ok();
                owned_cap.as_ref()
            }
        };
        // Stage B synchronous enrichment (Native MSAA/Win32 + Passive Tooltip + ~10ms Windows OCR).
        // Running fast local OCR synchronously on Tap eliminates the stuck "按钮 · 识别中…" state
        // across Bar UI, clipboard, and external hosts without requiring frontend patch events.
        let enriched = enricher::enrich_box_semantics(
            child_hwnd,
            target_pid,
            &target_exe,
            entry.rect,
            &entry.label,
            &entry.description,
            &entry.role,
            raw_ref,
            true,
        );
        let cap_id = format!("cap-hm-{n}-{}", profile::now_unix_secs());
        let final_label = enricher::resolve_tap_label_cascade(
            &entry.label,
            "",
            &enriched.label,
            if enriched.role.trim().is_empty() {
                "图标按钮"
            } else {
                &enriched.role
            },
        );
        let app_label = if prof.display_name.is_empty() {
            target_exe.clone()
        } else {
            prof.display_name.clone()
        };
        let grounding_win_rect = if uia_logic::rect_contains_point(attr_rect, x, y) {
            attr_rect
        } else {
            win_rect
        };
        let mon = MonitorSpace::for_point(x, y, attr_hwnd);
        let proc_meta = inspect_process(target_pid, &cfg.app_source_map);
        let hitmap_el = build_hitmap_synthetic_element(
            &enriched.role,
            &final_label,
            &child_class,
            &enriched.description,
            entry.rect,
        );
        // Never skip deep adapters on Hit-Map hits (AutoCAD .dwg, Blender .blend, Photoshop .psd,
        // Office/WPS subbands, etc.). `collect_deep_adapter_outputs` strictly enforces zero-UIA
        // for `blender.exe` / `sldworks.exe` / any `UiaPolicy::Forbidden` app.
        let adapter_outputs = collect_hitmap_deep_adapter_outputs(
            attr_hwnd.0 as isize,
            &attr_title,
            &attr_class,
            &proc_meta,
            &hitmap_el,
            (x, y),
            shared.broker.clone(),
            1200,
        );
        let adapter_geometry = adapter_outputs.iter().find_map(|o| o.geometry.clone());

        let mut picked_payload = serde_json::json!({ "n": n });
        if let Some(ref geom) = adapter_geometry {
            picked_payload["geometry"] =
                serde_json::to_value(geom).unwrap_or(serde_json::Value::Null);
            if !matches!(geom, CapturedGeometry::EdgeChain3D { .. }) {
                picked_payload["rect"] =
                    serde_json::to_value(entry.rect).unwrap_or(serde_json::Value::Null);
            }
        } else {
            picked_payload["rect"] =
                serde_json::to_value(entry.rect).unwrap_or(serde_json::Value::Null);
        }
        emit_overlay_picked(app, picked_payload, &cap_id, attr_hwnd, target_pid);
        let screenshots = match adapter_geometry.as_ref().filter(|g| is_conformal_geometry(g)) {
            Some(geom) => save_geometry_dual_paths(
                app,
                raw_ref,
                geom,
                n,
                CaptureAnnotationColor::Blue,
                &cfg,
            ),
            None => save_blue_dual_paths(app, raw_ref, Some(entry.rect), &[], &[], n, &cfg),
        };

        let hitmap_target = grounding::SelectorSegment {
            role: enriched.role.clone(),
            name: final_label.clone(),
            automation_id: String::new(),
            class_name: child_class.clone(),
            index_in_siblings: None,
        };
        let hitmap_selector =
            grounding::build_chained_selector(&attr_title, &[], &hitmap_target);
        let grounding_lines = grounding::format_tap_grounding_with_selector(
            attr_hwnd,
            grounding_win_rect,
            &mon,
            (x, y),
            entry.rect,
            &enriched.role,
            None,
            &hitmap_selector,
        );
        let (cap, meta) = build_hitmap_capsule_with_adapters(
            HitmapCapsuleInput {
                n,
                badge: &badge,
                app_label: &app_label,
                target_exe: &target_exe,
                role: &enriched.role,
                final_label: &final_label,
                child_class: &child_class,
                description: &enriched.description,
                attr_title: &attr_title,
                attr_class: &attr_class,
                rect: entry.rect,
                grounding_lines: &grounding_lines,
                screenshots: &screenshots,
            },
            &proc_meta,
            target_pid,
            attr_hwnd.0 as isize,
            grounding_win_rect,
            (x, y),
            mon.dpi_scale as f32,
            &adapter_outputs,
        );
        inject_capsule_into_bar_with_meta(
            app,
            &cap,
            Some(&cap_id),
            Some(meta),
        );
        emit_pick_toast(app, &format!("已加入 {app_label} 控件"));
        return;
    }
    if prof.uia_policy == profile::UiaPolicy::Forbidden && ignore_bg {
        return;
    }

    let (mut kind, locked_card_anc_idx) = match tap_classified {
        Some((k, anc_idx)) => (k, anc_idx),
        None if win_rect.w > 24 && win_rect.h > 24 => (HoverTargetKind::Background, None),
        None => (HoverTargetKind::None, None),
    };
    if ignore_bg && kind == HoverTargetKind::Background {
        kind = HoverTargetKind::None;
    }

    if kind == HoverTargetKind::None {
        if !ignore_bg {
            emit_pick_toast(app, "无法抓取有效信息 · 仅可涂鸦");
        }
        return;
    }

    if kind == HoverTargetKind::Background && !allow_background {
        let uia_diag = uia_hover.as_ref().map_or_else(
            || "none".to_string(),
            |h| {
                format!(
                    "{} '{}' ({},{},{}x{})",
                    h.info.control_type,
                    truncate_chars(&h.info.name, 24),
                    h.info.rect.x,
                    h.info.rect.y,
                    h.info.rect.w,
                    h.info.rect.h
                )
            },
        );
        log::info!(
            "Tap pick on background ignored before 1s dwell at ({x},{y}) in '{}' ({}) [uia={}]",
            win_title,
            win_class,
            uia_diag
        );
        emit_pick_toast(app, "在背景停留 1 秒后可点选 · 或拖拽涂鸦");
        return;
    }

    let is_bg = kind == HoverTargetKind::Background;
    let el_info = match uia_hover {
        Some(hit) => {
            let mut info = if let Some(anc_idx) = locked_card_anc_idx {
                if let Some(mut card) = hit.card_ancestors.get(anc_idx).cloned() {
                    if card.ancestors.is_empty() && hit.info.ancestors.len() > anc_idx + 1 {
                        card.ancestors = hit.info.ancestors[anc_idx + 1..].to_vec();
                    }
                    card
                } else {
                    hit.info
                }
            } else {
                hit.info
            };
            if is_bg {
                if is_desktop_window_class(&win_class) {
                    if win_rect.w > 24 && win_rect.h > 24 {
                        info.rect = win_rect;
                    }
                    if info.name.is_empty() {
                        info.name = "Windows 桌面".to_string();
                    }
                } else if info.rect.w <= 24 || info.rect.h <= 24 {
                    info.rect = win_rect;
                }
                if info.name.is_empty() && !win_title.trim().is_empty() {
                    info.name = win_title.trim().to_string();
                }
            }
            info
        }
        None => UiaElementInfo {
            name: if is_desktop_window_class(&win_class) {
                "Windows 桌面".to_string()
            } else if !win_title.trim().is_empty() {
                win_title.trim().to_string()
            } else {
                "窗口背景".to_string()
            },
            control_type: "Window".to_string(),
            control_type_id: ControlType::Window as i32,
            automation_id: String::new(),
            class_name: win_class.clone(),
            value: String::new(),
            help_text: String::new(),
            text_snippet: String::new(),
            rect: win_rect,
            sibling_index: 0,
            ancestors: Vec::new(),
            is_root_or_empty: true,
            affordance: None,
            ..Default::default()
        },
    };

    let cfg = shared.config.lock().map(|c| c.clone()).unwrap_or_default();
    let n = shared.allocate_pick_number();

    let raw_cap = pre_capture.or_else(|| capture_target_window_bitblt(root_hwnd, x, y).ok());

    let mut el_info = el_info;
    if !is_bg {
        scout::record_uia_native_hit(&target_exe);
    }
    if !is_bg && el_info.name.trim().is_empty() {
        // First try zero-cost UIA text_snippet (TextPattern / direct CT_TEXT child readback)
        // before invoking Stage B Tooltip/OCR enrichment.
        if let Some(from_text) =
            enricher::resolve_tap_label_non_empty(&el_info.name, &el_info.text_snippet, "")
        {
            el_info.name = from_text;
        } else {
            let (child_hwnd, _, _) = resolve_child_hwnd_at(root_hwnd, x, y);
            let enriched = enricher::enrich_box_semantics(
                child_hwnd,
                target_pid,
                &target_exe,
                el_info.rect,
                "",
                &el_info.help_text,
                &el_info.control_type,
                raw_cap.as_ref(),
                true,
            );
            if let Some(resolved) = enricher::resolve_tap_label_non_empty(
                &el_info.name,
                &el_info.text_snippet,
                &enriched.label,
            ) {
                el_info.name = resolved;
            }
            if el_info.help_text.trim().is_empty() && !enriched.description.trim().is_empty() {
                el_info.help_text = enriched.description;
            }
        }
    }

    let proc_meta = inspect_process(target_pid, &cfg.app_source_map);
    // Use owner window rect for win_rel grounding when it contains the click (preventing negative
    // win_rel on transient 191x502 popups); fall back to hit window rect if popup overhangs outside.
    let grounding_win_rect = if uia_logic::rect_contains_point(attr_rect, x, y) {
        attr_rect
    } else {
        win_rect
    };
    let adapter_outputs = collect_deep_adapter_outputs(
        AdapterContext {
            hwnd: attr_hwnd.0 as isize,
            window_title: attr_title.clone(),
            window_class: attr_class.clone(),
            proc_meta: proc_meta.clone(),
            primary_element: Some(el_info.clone()),
            elements: vec![el_info.clone()],
            selection_bbox: Some(el_info.rect),
            gesture: if is_bg {
                PickGestureKind::DwellBackground
            } else {
                PickGestureKind::Tap
            },
            is_red_doodle: false,
            tap_point: Some((x, y)),
            broker: shared.broker.clone(),
        },
        1500,
    );
    let adapter_geometry = adapter_outputs.iter().find_map(|o| o.geometry.clone());
    let capsule_id = next_pick_capsule_id(n);

    let mut picked_payload = serde_json::json!({ "n": n });
    if let Some(ref geom) = adapter_geometry {
        picked_payload["geometry"] =
            serde_json::to_value(geom).unwrap_or(serde_json::Value::Null);
        if !matches!(geom, CapturedGeometry::EdgeChain3D { .. }) {
            picked_payload["rect"] =
                serde_json::to_value(el_info.rect).unwrap_or(serde_json::Value::Null);
        }
    } else {
        picked_payload["rect"] =
            serde_json::to_value(el_info.rect).unwrap_or(serde_json::Value::Null);
    }
    emit_overlay_picked(app, picked_payload, &capsule_id, attr_hwnd, target_pid);

    let screenshots = match adapter_geometry.as_ref().filter(|g| is_conformal_geometry(g)) {
        Some(geom) => save_geometry_dual_paths(
            app,
            raw_cap.as_ref(),
            geom,
            n,
            CaptureAnnotationColor::Blue,
            &cfg,
        ),
        None => save_blue_dual_paths(app, raw_cap.as_ref(), Some(el_info.rect), &[], &[], n, &cfg),
    };

    if !is_bg && el_info.chained_selector.is_empty() {
        let anc_segments = grounding::parse_ancestor_entries_top_down(&el_info.ancestors);
        let target_seg = grounding::SelectorSegment {
            role: el_info.control_type.clone(),
            name: el_info.name.clone(),
            automation_id: el_info.automation_id.clone(),
            class_name: el_info.class_name.clone(),
            index_in_siblings: Some(el_info.sibling_index),
        };
        el_info.chained_selector =
            grounding::build_chained_selector(&attr_title, &anc_segments, &target_seg);
    }

    let mon = MonitorSpace::for_point(x, y, attr_hwnd);
    let grounding_lines = grounding::format_tap_grounding_with_selector(
        attr_hwnd,
        grounding_win_rect,
        &mon,
        (x, y),
        el_info.rect,
        &el_info.control_type,
        el_info.affordance.as_ref(),
        &el_info.chained_selector,
    );

    let pick_kind = if is_bg { "background" } else { "tap" };
    let mut capsule = build_capsule_payload(
        n,
        pick_kind,
        &attr_title,
        &attr_class,
        &proc_meta,
        Some(&el_info),
        &[],
        &adapter_outputs,
        &grounding_lines,
        Some((&mon, grounding_win_rect)),
        Some(&screenshots),
    );

    let display_name = generate_refined_display_name(&DisplayNameInput {
        proc_meta: &proc_meta,
        win_title: &attr_title,
        win_class: &attr_class,
        primary_el: Some(&el_info),
        elements: std::slice::from_ref(&el_info),
        adapter_outputs: &adapter_outputs,
        fallback_title: &capsule.summary.title,
        ..Default::default()
    });
    let mut meta = serde_json::json!({
        "displayName": display_name,
        "subtitle": capsule.summary.detail,
    });
    if let Some(ref geom) = adapter_geometry {
        meta["geometry"] = serde_json::to_value(geom).unwrap_or(serde_json::Value::Null);
    }
    let base_hint = cua_bridge::build_cua_target_hint_from_element(
        target_pid,
        attr_hwnd.0 as isize,
        &el_info,
        Some((x, y)),
        Some(grounding_win_rect),
    );
    attach_cua_target_to_capsule(
        &mut capsule,
        base_hint,
        &adapter_outputs,
        mon.dpi_scale as f32,
        &mut meta,
    );

    log::info!(
        "Committed Tap Pick #{n}: title='{}' displayName='{}' detail='{}' kind={} screenshot={:?} clean_screenshot={:?}",
        capsule.summary.title,
        display_name,
        capsule.summary.detail,
        pick_kind,
        screenshots.annotated,
        screenshots.clean
    );
    inject_capsule_into_bar_with_meta(app, &capsule, Some(&capsule_id), Some(meta));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlueGestureKind {
    /// Monotonic diagonal drag (e.g. top-left to bottom-right) -> CAD-style Box Select
    Box,
    /// Curved, looping, or irregular freehand stroke -> Freehand Lasso Select
    Lasso,
}

impl BlueGestureKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            BlueGestureKind::Box => "box",
            BlueGestureKind::Lasso => "lasso",
        }
    }

    pub const fn to_pick_gesture_kind(self) -> PickGestureKind {
        match self {
            BlueGestureKind::Box => PickGestureKind::Box,
            BlueGestureKind::Lasso => PickGestureKind::Lasso,
        }
    }
}

pub fn execute_stroke_pick(
    app: &AppHandle,
    points: Vec<(i32, i32)>,
    button: PenButton,
    pre_capture: Option<RawScreenCapture>,
) {
    execute_stroke_pick_with_gesture(app, points, button, pre_capture, None);
}

pub fn execute_stroke_pick_with_gesture(
    app: &AppHandle,
    points: Vec<(i32, i32)>,
    button: PenButton,
    pre_capture: Option<RawScreenCapture>,
    locked_gesture: Option<BlueGestureKind>,
) {
    if points.len() < 2 {
        return;
    }
    let Some(shared) = app.try_state::<AppShared>() else {
        return;
    };

    if button == PenButton::Right {
        execute_red_screenshot_pick(app, &shared, points, pre_capture);
    } else {
        execute_blue_selection_pick(app, &shared, points, pre_capture, locked_gesture);
    }
}

pub fn maybe_auto_attach_explorer_selection(app: &AppHandle, fg_hwnd_raw: isize) {
    if fg_hwnd_raw == 0 {
        return;
    }
    let hwnd = HWND(fg_hwnd_raw as *mut std::ffi::c_void);
    let class_name = get_hwnd_class_name(hwnd);
    if !matches!(
        class_name.as_str(),
        "CabinetWClass" | "ExploreWClass" | "Progman" | "WorkerW"
    ) {
        return;
    }

    let Some(shared) = app.try_state::<AppShared>() else {
        return;
    };
    let resp = shared
        .broker
        .call(crate::broker::BrokerRequest::ShellSelection {
            hwnd: fg_hwnd_raw,
            class_name: class_name.clone(),
        });
    if !resp.ok || resp.paths.is_empty() {
        return;
    }

    let n = shared.allocate_pick_number();
    let badge = circled_badge(n);
    let first_name = Path::new(&resp.paths[0])
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| resp.paths[0].clone());

    let title = if resp.paths.len() == 1 {
        format!("{badge} {first_name}")
    } else {
        format!("{badge} {first_name} 等 {} 项", resp.paths.len())
    };

    let mut lines = Vec::new();
    lines.push(format!(
        "[DSB-PICK #{n} kind=explorer_selection count={}]",
        resp.paths.len()
    ));
    for p in resp.paths.iter().take(15) {
        lines.push(format!("- selected_path: {p}"));
        if let Some(meta) = inspect_path_metadata(Path::new(p), 800) {
            append_fs_meta_lines(&mut lines, &meta);
        }
    }
    lines.push("[/DSB-PICK]".to_string());

    let hidden_text = lines.join("\n");
    let capsule = CapsulePayload {
        summary: CapsuleQuoteSummary {
            label: badge,
            title,
            detail: "资源管理器已选文件".to_string(),
            body: resp.paths.join("\n"),
        },
        text: hidden_text,
    };

    let display_name = if is_desktop_window_class(&class_name) && resp.paths.len() > 1 {
        format!("桌面·{}项", resp.paths.len())
    } else if resp.paths.len() == 1 {
        truncate_chars(&strip_mechanical_display_prefixes(&first_name), 26)
    } else {
        format!("{}·{}项", truncate_chars(&first_name, 14), resp.paths.len())
    };
    let meta = serde_json::json!({
        "displayName": display_name,
        "subtitle": capsule.summary.detail,
    });

    log::info!(
        "Auto-attached Explorer selection #{n} ({} items, displayName='{}')",
        resp.paths.len(),
        display_name
    );
    inject_capsule_into_bar_with_meta(app, &capsule, None, Some(meta));
}

/// Extracts a meaningful control name from the nearest interactive UIA ancestor
/// (e.g. `Button(name="固定展开", id="")` when the user clicked an unnamed `<svg>`/`Image` inside it).
pub fn extract_interactive_ancestor_label(ancestors: &[String]) -> Option<String> {
    for entry in ancestors.iter().take(uia_logic::MAX_PROMOTION_ANCESTOR_HOPS) {
        let Some((ctrl_type, rest)) = entry.split_once('(') else {
            continue;
        };
        if !uia_logic::is_interactive_ancestor_role(ctrl_type) {
            continue;
        }
        if let Some(after_key) = rest.split("name=\"").nth(1) {
            if let Some((raw_name, _)) = after_key.split_once('"') {
                let cleaned = raw_name.trim();
                if !cleaned.is_empty() {
                    return Some(truncate_chars(cleaned, 28));
                }
            }
        }
    }
    None
}

/// Resolves the best short semantic label for a picked UIA element, promoting an immediate
/// named interactive ancestor (like `Button(name="固定展开")`) when the clicked leaf is an
/// unnamed icon/Image inside a button.
pub fn resolve_primary_element_label(e: &UiaElementInfo) -> Option<String> {
    if !e.name.trim().is_empty() {
        Some(truncate_chars(e.name.trim(), 28))
    } else if !e.value.trim().is_empty() && e.value != "[PASSWORD_REDACTED]" {
        Some(truncate_chars(e.value.trim(), 28))
    } else if let Some(anc) = extract_interactive_ancestor_label(&e.ancestors) {
        Some(anc)
    } else if !e.automation_id.trim().is_empty() {
        Some(truncate_chars(e.automation_id.trim(), 28))
    } else if !e.help_text.trim().is_empty() {
        Some(truncate_chars(e.help_text.trim(), 28))
    } else {
        None
    }
}

#[derive(Debug, Clone, Default)]
pub struct DualCapturePaths {
    pub annotated: Option<String>,
    pub clean: Option<String>,
}

pub(super) fn is_conformal_geometry(geom: &CapturedGeometry) -> bool {
    matches!(
        geom,
        CapturedGeometry::RotatedRect { .. }
            | CapturedGeometry::Polyline { .. }
            | CapturedGeometry::EdgeChain3D { .. }
            | CapturedGeometry::MultiNode { .. }
    )
}

pub(super) fn save_geometry_dual_paths(
    app: &AppHandle,
    raw: Option<&RawScreenCapture>,
    geometry: &CapturedGeometry,
    number: usize,
    color: CaptureAnnotationColor,
    cfg: &crate::config::AppConfig,
) -> DualCapturePaths {
    match raw {
        Some(r) => {
            let (annot, clean) =
                save_dual_captures_with_geometry(app, r, geometry, number, color, cfg);
            DualCapturePaths {
                annotated: annot.map(|p| p.to_string_lossy().to_string()),
                clean: clean.map(|p| p.to_string_lossy().to_string()),
            }
        }
        None => DualCapturePaths::default(),
    }
}

/// Merges any adapter-provided `CuaTargetHint` override into `base_hint`, injects the formatted
/// `[CUA-TARGET]` block before `[/DSB-PICK]` (idempotently), and marks `meta["cuaReady"] = true`.
pub(super) fn attach_cua_target_to_capsule(
    capsule: &mut CapsulePayload,
    base_hint: CuaTargetHint,
    adapter_outputs: &[adapters::AdapterOutput],
    dip_scale: f32,
    meta: &mut serde_json::Value,
) -> CuaTargetHint {
    let merged = cua_bridge::merge_cua_target_hint(
        base_hint,
        adapter_outputs.iter().find_map(|o| o.cua_hint.as_ref()),
    );
    cua_bridge::append_cua_target_block_to_capsule(&mut capsule.text, &merged, dip_scale);
    if let Some(obj) = meta.as_object_mut() {
        obj.insert("cuaReady".to_string(), serde_json::Value::Bool(true));
    }
    merged
}

pub(super) fn save_blue_dual_paths(
    app: &AppHandle,
    raw: Option<&RawScreenCapture>,
    rect: Option<ScreenRect>,
    item_rects: &[ScreenRect],
    strokes: &[(i32, i32)],
    number: usize,
    cfg: &crate::config::AppConfig,
) -> DualCapturePaths {
    match raw {
        Some(r) => {
            let (annot, clean) =
                save_blue_dual_captures(app, r, rect, item_rects, strokes, number, cfg);
            DualCapturePaths {
                annotated: annot.map(|p| p.to_string_lossy().to_string()),
                clean: clean.map(|p| p.to_string_lossy().to_string()),
            }
        }
        None => DualCapturePaths::default(),
    }
}

pub(super) fn push_blue_dual_screenshot_lines(
    lines: &mut Vec<String>,
    shots: &DualCapturePaths,
) {
    if let Some(ref sp) = shots.annotated {
        lines.push(format!("screenshot_annotated_path: {sp}"));
    }
    if let Some(ref cp) = shots.clean {
        lines.push(format!("screenshot_clean_path: {cp}"));
    }
    if shots.annotated.is_some() || shots.clean.is_some() {
        lines.push(
            "instruction: 本胶囊包含两张 1:1 对齐截图：screenshot_annotated_path 带蓝框标号用于定位选中元素；screenshot_clean_path 为无框线遮挡的原始高清参考图，请结合两张图一起阅读，避免框线遮挡圆角、阴影或小字细节。"
                .to_string(),
        );
    }
}

fn format_ancestor_entry_with_class(
    control_type: &str,
    name: &str,
    automation_id: &str,
    class_name: &str,
) -> String {
    let base = uia_logic::format_ancestor_entry(control_type, name, automation_id);
    let cls = class_name.trim();
    if cls.is_empty() {
        return base;
    }
    let trimmed_cls = truncate_chars(cls, 48);
    format!(
        "{}, class=\"{trimmed_cls}\")",
        base.strip_suffix(')').unwrap_or(&base)
    )
}

fn format_dsb_pick_header(n: usize, badge: &str, kind: &str, app_exe: &str) -> String {
    format!("[DSB-PICK #{n} badge={badge} kind={kind} app=\"{app_exe}\"]")
}

struct HitmapCapsuleInput<'a> {
    n: usize,
    badge: &'a str,
    app_label: &'a str,
    target_exe: &'a str,
    role: &'a str,
    final_label: &'a str,
    child_class: &'a str,
    description: &'a str,
    attr_title: &'a str,
    attr_class: &'a str,
    rect: ScreenRect,
    grounding_lines: &'a [String],
    screenshots: &'a DualCapturePaths,
}

fn build_hitmap_synthetic_element(
    role: &str,
    label: &str,
    child_class: &str,
    description: &str,
    rect: ScreenRect,
) -> UiaElementInfo {
    UiaElementInfo {
        name: label.trim().to_string(),
        control_type: if role.trim().is_empty() {
            "Button".to_string()
        } else {
            role.trim().to_string()
        },
        class_name: child_class.trim().to_string(),
        help_text: description.trim().to_string(),
        rect,
        ..Default::default()
    }
}

fn is_generic_hitmap_placeholder_label(label: &str) -> bool {
    let trimmed = label.trim();
    trimmed.is_empty()
        || trimmed == "图标按钮"
        || strip_mechanical_display_prefixes(trimmed).is_empty()
}

/// Runs deep app adapters for a Hit-Map hit without touching UIAutomation on forbidden apps
/// (`blender.exe`, `sldworks.exe`, or any `UiaPolicy::Forbidden` profile).
#[allow(clippy::too_many_arguments)]
pub(crate) fn collect_hitmap_deep_adapter_outputs(
    attr_hwnd: isize,
    attr_title: &str,
    attr_class: &str,
    proc_meta: &process::ProcessMetadata,
    hitmap_el: &UiaElementInfo,
    tap_point: (i32, i32),
    broker: std::sync::Arc<crate::broker::BrokerClient>,
    timeout_ms: u64,
) -> Vec<adapters::AdapterOutput> {
    collect_deep_adapter_outputs(
        AdapterContext {
            hwnd: attr_hwnd,
            window_title: attr_title.to_string(),
            window_class: attr_class.to_string(),
            proc_meta: proc_meta.clone(),
            primary_element: Some(hitmap_el.clone()),
            elements: vec![hitmap_el.clone()],
            selection_bbox: Some(hitmap_el.rect),
            gesture: PickGestureKind::Tap,
            is_red_doodle: false,
            tap_point: Some(tap_point),
            broker,
        },
        timeout_ms,
    )
}

fn build_hitmap_capsule_payload_inner(
    input: &HitmapCapsuleInput<'_>,
    adapter_outputs: &[adapters::AdapterOutput],
) -> CapsulePayload {
    let mut lines = vec![format_dsb_pick_header(
        input.n,
        input.badge,
        "ui_hitmap",
        input.target_exe,
    )];
    let safe_title = grounding::sanitize_prompt_inline(input.attr_title);
    let safe_label = grounding::sanitize_prompt_inline(input.final_label);
    let safe_desc = grounding::sanitize_prompt_inline(input.description);
    if !safe_title.is_empty() {
        lines.push(format!("window_title: {safe_title}"));
    }
    if !input.attr_class.trim().is_empty() {
        lines.push(format!("window_class: {}", input.attr_class.trim()));
    }
    if !input.grounding_lines.is_empty() {
        lines.extend(input.grounding_lines.iter().cloned());
    }
    lines.push(format!(
        "应用: {} ({}) | 控件: role={} label=\"{}\" class=\"{}\" rect=({},{},{}x{})",
        input.app_label,
        input.target_exe,
        input.role,
        safe_label,
        input.child_class,
        input.rect.x,
        input.rect.y,
        input.rect.w,
        input.rect.h
    ));
    if !safe_desc.is_empty() {
        lines.push(format!("description: \"{safe_desc}\""));
    }
    if !safe_title.is_empty() {
        lines.push(format!("window: \"{safe_title}\""));
    }

    let mut discovered_paths: Vec<String> = Vec::new();
    for ad in adapter_outputs {
        lines.push(format!("adapter[{}]:", ad.adapter));
        for l in &ad.lines {
            lines.push(format!("  {l}"));
        }
        for p in &ad.paths {
            if !discovered_paths.contains(p) {
                discovered_paths.push(p.clone());
            }
        }
    }
    for p in discovered_paths.iter().take(8) {
        if let Some(meta) = inspect_path_metadata(Path::new(p), 600) {
            append_fs_meta_lines(&mut lines, &meta);
        }
    }

    push_blue_dual_screenshot_lines(&mut lines, input.screenshots);
    lines.push("[/DSB-PICK]".to_string());

    let adapter_badge = adapter_outputs.iter().find_map(|o| {
        o.badge
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != input.final_label)
    });
    let detail = match adapter_badge {
        Some(ab) => truncate_chars(&format!("{} · {ab}", input.app_label), 44),
        None => truncate_chars(&format!("{} · {}", input.app_label, input.role), 44),
    };
    CapsulePayload {
        summary: CapsuleQuoteSummary {
            label: input.badge.to_string(),
            title: truncate_chars(&format!("{} {}", input.badge, input.final_label), 44),
            detail,
            body: truncate_chars(&format!("{} ({})", input.final_label, input.child_class), 110),
        },
        text: lines.join("\n"),
    }
}

#[cfg(test)]
fn build_hitmap_capsule_payload(input: HitmapCapsuleInput<'_>) -> CapsulePayload {
    build_hitmap_capsule_payload_inner(&input, &[])
}

#[allow(clippy::too_many_arguments)]
fn build_hitmap_capsule_with_adapters(
    input: HitmapCapsuleInput<'_>,
    proc_meta: &process::ProcessMetadata,
    pid: u32,
    hwnd: isize,
    win_rect: ScreenRect,
    tap_point: (i32, i32),
    dpi_scale: f32,
    adapter_outputs: &[adapters::AdapterOutput],
) -> (CapsulePayload, serde_json::Value) {
    let mut cap = build_hitmap_capsule_payload_inner(&input, adapter_outputs);
    let primary_for_name = if is_generic_hitmap_placeholder_label(input.final_label) {
        None
    } else {
        Some(build_hitmap_synthetic_element(
            input.role,
            input.final_label,
            input.child_class,
            input.description,
            input.rect,
        ))
    };
    let elements_for_name: Vec<UiaElementInfo> = primary_for_name.clone().into_iter().collect();
    let display_name = generate_refined_display_name(&DisplayNameInput {
        proc_meta,
        win_title: input.attr_title,
        win_class: input.attr_class,
        primary_el: primary_for_name.as_ref(),
        elements: &elements_for_name,
        adapter_outputs,
        fallback_title: if is_generic_hitmap_placeholder_label(input.final_label) {
            ""
        } else {
            input.final_label
        },
        ..Default::default()
    });
    let mut meta = serde_json::json!({
        "displayName": display_name,
        "subtitle": cap.summary.detail,
        "exe": input.target_exe,
        "containerClass": input.child_class,
    });
    if let Some(geom) = adapter_outputs.iter().find_map(|o| o.geometry.as_ref()) {
        meta["geometry"] = serde_json::to_value(geom).unwrap_or(serde_json::Value::Null);
    }
    let base_hint = cua_bridge::build_cua_target_hint_for_region(
        pid,
        hwnd,
        input.rect,
        Some(tap_point),
        Some(win_rect),
        input.role,
        input.final_label,
    );
    attach_cua_target_to_capsule(&mut cap, base_hint, adapter_outputs, dpi_scale, &mut meta);
    (cap, meta)
}

#[allow(clippy::too_many_arguments)]
fn build_capsule_payload(
    n: usize,
    kind: &str,
    win_title: &str,
    win_class: &str,
    proc_meta: &process::ProcessMetadata,
    primary_el: Option<&UiaElementInfo>,
    sampled_els: &[UiaElementInfo],
    adapter_outputs: &[adapters::AdapterOutput],
    grounding_lines: &[String],
    coord_ctx: Option<(&MonitorSpace, ScreenRect)>,
    screenshots: Option<&DualCapturePaths>,
) -> CapsulePayload {
    let badge = circled_badge(n);
    let app_display = if !proc_meta.product_name.is_empty() {
        proc_meta.product_name.as_str()
    } else if !proc_meta.exe_name.is_empty() {
        proc_meta.exe_name.as_str()
    } else {
        "App"
    };

    let adapter_badge = adapter_outputs.iter().find_map(|o| o.badge.clone());
    let primary_label = primary_el
        .and_then(resolve_primary_element_label)
        .or_else(|| adapter_badge.clone())
        .unwrap_or_else(|| truncate_chars(win_title, 28));

    let chip_title = format!("{badge} {primary_label}");
    let chip_detail = match &adapter_badge {
        Some(ab) if ab != &primary_label => format!("{app_display} · {ab}"),
        _ => app_display.to_string(),
    };

    let mut lines = Vec::new();
    lines.push(format_dsb_pick_header(
        n,
        &badge,
        kind,
        &proc_meta.exe_name,
    ));
    let safe_win_title = grounding::sanitize_prompt_inline(win_title);
    lines.push(format!("window_title: {safe_win_title}"));
    lines.push(format!("window_class: {win_class}"));
    lines.push(format!(
        "process: pid={} exe=\"{}\" framework=\"{}\"",
        proc_meta.pid, proc_meta.exe_path, proc_meta.framework_guess
    ));
    if !proc_meta.product_name.is_empty() || !proc_meta.file_version.is_empty() {
        lines.push(format!(
            "version_info: product=\"{}\" desc=\"{}\" ver=\"{}\" company=\"{}\"",
            proc_meta.product_name,
            proc_meta.file_description,
            proc_meta.file_version,
            proc_meta.company_name
        ));
    }
    if !proc_meta.install_dir.is_empty() {
        lines.push(format!("install_dir: {}", proc_meta.install_dir));
    }
    if !proc_meta.cmdline.is_empty() {
        let safe_cmd = redaction::redact_sensitive_text(&proc_meta.cmdline);
        lines.push(format!("cmdline: {safe_cmd}"));
    }
    if let Some(cwd) = &proc_meta.cwd {
        lines.push(format!("process_cwd: {cwd}"));
    }
    if let Some(src) = &proc_meta.mapped_source_dir {
        lines.push(format!("mapped_source_dir: {src}"));
    }

    if !grounding_lines.is_empty() {
        lines.extend(grounding_lines.iter().cloned());
    }

    if let Some(el) = primary_el {
        lines.push(format!(
            "picked_element: type={} sibling_index={} rect=({},{},{}x{})",
            el.control_type, el.sibling_index, el.rect.x, el.rect.y, el.rect.w, el.rect.h
        ));
        let safe_name = grounding::sanitize_prompt_inline(&el.name);
        if !safe_name.is_empty() {
            lines.push(format!("  name: {safe_name}"));
        }
        if !el.automation_id.is_empty() {
            lines.push(format!("  automation_id: {}", el.automation_id));
        }
        if !el.class_name.is_empty() {
            lines.push(format!("  class_name: {}", el.class_name));
        }
        let safe_value = grounding::sanitize_prompt_inline(&el.value);
        if !safe_value.is_empty() {
            lines.push(format!("  value: {safe_value}"));
        }
        let safe_help = grounding::sanitize_prompt_inline(&el.help_text);
        if !safe_help.is_empty() {
            lines.push(format!("  help_text: {safe_help}"));
        }
        if !el.legacy_default_action.is_empty() {
            lines.push(format!("  default_action: {}", el.legacy_default_action));
        }
        if !el.shortcut_key.is_empty() {
            lines.push(format!("  shortcut: {}", el.shortcut_key));
        }
        if !el.ancestors.is_empty() {
            let safe_ancestors: Vec<String> = el
                .ancestors
                .iter()
                .map(|a| grounding::sanitize_prompt_inline(a))
                .collect();
            lines.push(format!(
                "  uia_ancestors (inner->outer): {}",
                safe_ancestors.join(" -> ")
            ));
        }
        if !el.text_snippet.is_empty() {
            let safe_excerpt = redaction::redact_sensitive_text(&el.text_snippet);
            lines.push(format!(
                "  text_pattern_excerpt:\n{}",
                truncate_chars(&safe_excerpt, 1200)
            ));
        }
    }

    if sampled_els.len() > 1 {
        lines.push(format!("stroke_sampled_elements ({}):", sampled_els.len()));
        for (idx, s) in sampled_els.iter().enumerate() {
            let center_hint = if let Some((mon, win_rect)) = coord_ctx {
                let bb = BboxCoords::compute(s.rect, mon, win_rect);
                format!(
                    " center_px=({},{}) norm1000=({},{})",
                    bb.center.px.0, bb.center.px.1, bb.center.norm1000.0, bb.center.norm1000.1
                )
            } else {
                String::new()
            };
            lines.push(format!(
                "  [{}] {} name=\"{}\" value=\"{}\" id=\"{}\"{}",
                idx + 1,
                s.control_type,
                grounding::sanitize_prompt_inline(&truncate_chars(&s.name, 80)),
                grounding::sanitize_prompt_inline(&truncate_chars(&s.value, 80)),
                grounding::sanitize_prompt_inline(&truncate_chars(&s.automation_id, 40)),
                center_hint,
            ));
        }
        let tree_lines = tree_snapshot::build_compact_tree_from_elements(sampled_els, 16);
        if !tree_lines.is_empty() {
            lines.push("ui_context_tree:".to_string());
            lines.extend(tree_lines);
        }
    }

    let mut discovered_paths: Vec<String> = Vec::new();
    if let Some(src) = &proc_meta.mapped_source_dir {
        discovered_paths.push(src.clone());
    }

    for ad in adapter_outputs {
        lines.push(format!("adapter[{}]:", ad.adapter));
        for l in &ad.lines {
            lines.push(format!("  {l}"));
        }
        for p in &ad.paths {
            if !discovered_paths.contains(p) {
                discovered_paths.push(p.clone());
            }
        }
    }

    for p in discovered_paths.iter().take(8) {
        if let Some(meta) = inspect_path_metadata(Path::new(p), 1000) {
            append_fs_meta_lines(&mut lines, &meta);
        }
    }

    if let Some(shots) = screenshots {
        push_blue_dual_screenshot_lines(&mut lines, shots);
    }
    lines.push("[/DSB-PICK]".to_string());

    let preview_body = format!("{} — {}", app_display, truncate_chars(win_title, 120));

    CapsulePayload {
        summary: CapsuleQuoteSummary {
            label: badge,
            title: chip_title,
            detail: chip_detail,
            body: preview_body,
        },
        text: lines.join("\n"),
    }
}

fn append_fs_meta_lines(lines: &mut Vec<String>, meta: &fs_meta::FileEntryBrief) {
    let kind_str = if meta.is_dir { "directory" } else { "file" };
    let approx = if meta.size_complete { "" } else { "+" };
    lines.push(format!(
        "path_meta[{}]: path=\"{}\" size={}{}",
        kind_str,
        meta.path,
        format_human_bytes(meta.size_bytes),
        approx
    ));
    if meta.is_dir {
        lines.push(format!(
            "  counts: files={} dirs={}",
            meta.file_count, meta.dir_count
        ));
        if !meta.children_preview.is_empty() {
            lines.push(format!(
                "  children_first_30: {}",
                meta.children_preview.join(", ")
            ));
        }
    }
    if let Some(gr) = &meta.git_root {
        lines.push(format!(
            "  git: root=\"{gr}\" branch=\"{}\"",
            meta.git_branch.as_deref().unwrap_or("unknown")
        ));
    }
}

fn emit_pick_toast(app: &AppHandle, text: &str) {
    if let Some(ov) = app.get_webview_window("overlay") {
        let _ = ov.emit(
            "pen:toast",
            serde_json::json!({
                "text": text,
                "durationMs": 1600,
            }),
        );
    }
}

/// Classifies a captured pick capsule into a stable `(category, short_zh_label, compat_kind)`
/// triple so the floating bar can render concise `[分类 #序号]` pills by default and reveal the
/// untruncated `summary` on hover.
pub fn classify_capsule_category(
    label: &str,
    title: &str,
    detail: &str,
    prompt_text: &str,
) -> (&'static str, &'static str, &'static str) {
    let hay = format!("{} {} {}", label, title, detail).to_ascii_lowercase();
    let body_head: String = prompt_text.chars().take(600).collect();
    let body_low = body_head.to_ascii_lowercase();

    if hay.contains("表格")
        || hay.contains("单元格")
        || hay.contains("excel")
        || hay.contains("bom")
        || hay.contains("table")
        || hay.contains("datagrid")
        || body_low.contains("control_type=\"table\"")
        || body_low.contains("control_type=\"datagrid\"")
    {
        return ("table", "表格", "table");
    }
    if hay.contains("按钮")
        || hay.contains("开关")
        || hay.contains("下拉")
        || hay.contains("button")
        || hay.contains("checkbox")
        || hay.contains("radiobutton")
        || hay.contains("menuitem")
        || hay.contains("tabitem")
        || body_low.contains("control_type=\"button\"")
        || body_low.contains("control_type=\"menuitem\"")
        || body_low.contains("control_type=\"hyperlink\"")
    {
        return ("button", "按钮", "button");
    }
    if hay.contains("背景")
        || hay.contains("空白")
        || hay.contains("background")
        || body_low.contains("kind: background")
        || body_low.contains("target_kind=background")
    {
        return ("background", "背景", "region");
    }
    if hay.contains("日志")
        || hay.contains("堆栈")
        || hay.contains("报错")
        || hay.contains("console")
        || hay.contains("devtools")
        || hay.contains("powershell")
        || hay.contains("terminal")
    {
        return ("log", "日志", "region");
    }
    if hay.contains("代码")
        || hay.contains("源码")
        || hay.contains("code")
        || hay.contains("diff")
    {
        return ("code", "代码", "region");
    }
    if hay.contains("图标") || hay.contains("icon") || hay.contains("logo") {
        return ("icon", "图标", "button");
    }
    if hay.contains("图片")
        || hay.contains("图像")
        || hay.contains("image")
        || body_low.contains("control_type=\"image\"")
    {
        return ("image", "图片", "region");
    }
    if hay.contains("文字")
        || hay.contains("文本")
        || hay.contains("输入框")
        || hay.contains("text")
        || body_low.contains("control_type=\"text\"")
        || body_low.contains("control_type=\"edit\"")
        || body_low.contains("control_type=\"document\"")
    {
        return ("text", "文字", "region");
    }
    if hay.contains("窗口") || hay.contains("window") || hay.contains("dialog") {
        return ("window", "窗口", "region");
    }
    ("region", "区域", "region")
}

/// Strips leading circled numbers (`①`..`⑳`), `#N` badges, and mechanical category prefixes
/// (`表格:`, `表格：`, `文本:`, `文本：`, `文字:`, `区域:`, `选字 · `, `表格 #1`, `区域 #2`, etc.)
/// so `PickCapsulePayload.display_name` always carries a clean, domain-meaningful name while the
/// frontend prepends the circled index.
pub fn strip_mechanical_display_prefixes(raw: &str) -> String {
    const MECHANICAL_PREFIXES: &[&str] = &[
        "表格",
        "文本",
        "文字",
        "区域",
        "元素组",
        "选字",
        "按钮",
        "图片",
        "图标",
        "窗口",
        "日志",
        "代码",
        "背景",
        "table",
        "text",
        "region",
        "button",
        "image",
        "icon",
        "window",
        "log",
        "code",
        "background",
    ];

    let mut cur = raw.trim();

    // 1. Strip leading circled digits ①..⑳ and immediate separators.
    while let Some(first) = cur.chars().next() {
        if ('\u{2460}'..='\u{2473}').contains(&first) {
            cur = cur[first.len_utf8()..].trim_start();
            cur = cur.trim_start_matches(['·', '-', '—', ' ']);
        } else {
            break;
        }
    }

    // 2. Strip leading `#<digits>` followed by whitespace or separator.
    if let Some(after_hash) = cur.strip_prefix('#') {
        let digits_len = after_hash
            .bytes()
            .take_while(|b| b.is_ascii_digit())
            .count();
        if digits_len > 0 {
            let rest = &after_hash[digits_len..];
            if rest.is_empty()
                || rest.starts_with(' ')
                || rest.starts_with('·')
                || rest.starts_with(':')
                || rest.starts_with('：')
            {
                cur = rest.trim_start_matches([' ', '·', ':', '：', '-', '—']);
            }
        }
    }

    // 3. Reject pure generic placeholders like `表格 #1`, `区域 #2`, `文本#3`, `区域`.
    let is_generic_placeholder = |s: &str| -> bool {
        let trimmed = s.trim();
        let lower = trimmed.to_ascii_lowercase();
        for &pref in MECHANICAL_PREFIXES {
            if let Some(rem) = lower.strip_prefix(pref) {
                let rem = rem.trim();
                if rem.is_empty() {
                    return true;
                }
                if let Some(after_hash) = rem.strip_prefix('#') {
                    let after_hash = after_hash.trim();
                    if !after_hash.is_empty() && after_hash.bytes().all(|b| b.is_ascii_digit()) {
                        return true;
                    }
                }
            }
        }
        false
    };
    if is_generic_placeholder(cur) {
        return String::new();
    }

    // 4. Loop-strip mechanical category prefixes ONLY when followed by an explicit prefix delimiter.
    loop {
        let mut stripped = false;
        let cur_lower = cur.to_ascii_lowercase();
        for &pref in MECHANICAL_PREFIXES {
            if cur_lower.starts_with(pref) {
                let after = &cur[pref.len()..];
                let after_ws = after.trim_start();
                let delim_rest = after_ws
                    .strip_prefix(':')
                    .or_else(|| after_ws.strip_prefix('：'))
                    .or_else(|| after_ws.strip_prefix('·'))
                    .or_else(|| after_ws.strip_prefix('|'))
                    .or_else(|| {
                        if after.starts_with(" - ") || after.starts_with(" — ") {
                            Some(after_ws.trim_start_matches(['-', '—']))
                        } else {
                            None
                        }
                    });
                if let Some(rest) = delim_rest {
                    let next = rest.trim();
                    if !next.is_empty() {
                        cur = next;
                        stripped = true;
                        break;
                    }
                }
            }
        }
        if !stripped {
            break;
        }
    }

    if is_generic_placeholder(cur) {
        return String::new();
    }

    cur.trim().to_string()
}

fn is_source_filename_badge(s: &str) -> bool {
    let lower = s.trim().to_ascii_lowercase();
    if lower.is_empty() || lower.contains(' ') {
        return false;
    }
    const EXTS: &[&str] = &[
        ".tsx", ".jsx", ".ts", ".js", ".vue", ".svelte", ".html", ".htm", ".css", ".scss", ".rs",
        ".py", ".go", ".java", ".kt", ".cpp", ".cc", ".c", ".h", ".hpp", ".cs", ".md", ".json",
        ".toml", ".yaml", ".yml", ".sql",
    ];
    EXTS.iter().any(|ext| lower.ends_with(ext))
}

fn is_terminal_exe(exe_name: &str) -> bool {
    matches!(
        exe_name.trim().to_ascii_lowercase().as_str(),
        "windowsterminal.exe"
            | "wt.exe"
            | "pwsh.exe"
            | "powershell.exe"
            | "cmd.exe"
            | "conhost.exe"
            | "mintty.exe"
            | "wezterm-gui.exe"
            | "alacritty.exe"
    )
}

fn looks_like_error_stacktrace(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("error")
        || lower.contains("exception")
        || lower.contains("panic")
        || lower.contains("traceback")
        || lower.contains("fatal")
        || lower.contains("failed")
        || text.contains("报错")
        || text.contains("堆栈")
        || text.contains("异常")
}

fn parse_first_positive_i32(s: &str) -> Option<i32> {
    let digits: String = s
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse::<i32>().ok().filter(|&n| n > 0)
}

fn extract_office_display_from_adapters(outputs: &[adapters::AdapterOutput]) -> Option<String> {
    for out in outputs {
        if out.adapter != "office" && out.adapter != "ppt" && out.adapter != "excel" && out.adapter != "word" {
            continue;
        }
        for line in &out.lines {
            let trimmed = line.trim();
            if let Some(loc) = trimmed.strip_prefix("office_location:") {
                let loc = loc.trim();
                if let Some(rest) = loc.strip_prefix("Slide") {
                    if let Some(slide_idx) = parse_first_positive_i32(rest) {
                        return Some(format!("PPT·第{slide_idx}页"));
                    }
                }
                if let Some(after_sheet) = loc.strip_prefix("Sheet:") {
                    if let Some((sh, range_part)) = after_sheet.split_once("Range:") {
                        let bare = adapters::excel_com::format_excel_cell_display_name(
                            sh.trim(),
                            range_part.trim(),
                        );
                        if !bare.is_empty() {
                            return Some(bare);
                        }
                    }
                }
            }
        }
    }
    None
}

static EMPTY_PROC_META: std::sync::OnceLock<process::ProcessMetadata> = std::sync::OnceLock::new();

pub struct DisplayNameInput<'a> {
    pub proc_meta: &'a process::ProcessMetadata,
    pub win_title: &'a str,
    pub win_class: &'a str,
    pub primary_el: Option<&'a UiaElementInfo>,
    pub elements: &'a [UiaElementInfo],
    pub adapter_outputs: &'a [adapters::AdapterOutput],
    pub coalesced_parent: Option<&'a UiaElementInfo>,
    pub text_excerpt: Option<&'a str>,
    pub ppt_slide_index: Option<i32>,
    pub word_page_index: Option<i32>,
    pub word_is_blank_page: bool,
    pub excel_sheet: Option<&'a str>,
    pub excel_address: Option<&'a str>,
    pub is_red_doodle: bool,
    pub fallback_title: &'a str,
}

impl Default for DisplayNameInput<'_> {
    fn default() -> Self {
        Self {
            proc_meta: EMPTY_PROC_META.get_or_init(process::ProcessMetadata::default),
            win_title: "",
            win_class: "",
            primary_el: None,
            elements: &[],
            adapter_outputs: &[],
            coalesced_parent: None,
            text_excerpt: None,
            ppt_slide_index: None,
            word_page_index: None,
            word_is_blank_page: false,
            excel_sheet: None,
            excel_address: None,
            is_red_doodle: false,
            fallback_title: "",
        }
    }
}

/// Domain-priority refined `displayName` generator for `pick-captured`.
/// Produces clean, prefix-free domain names such as `E3:E8`, `PPT·第4页`,
/// `Word·第4页(空白页)`, `圆角1 R4mm`, `DeployCard.tsx`, `桌面·4项`, `Terminal·报错堆栈`.
/// Never prepends circled indices (`①`) or mechanical labels (`表格:`, `文本:`, `区域 #`).
pub fn generate_refined_display_name(input: &DisplayNameInput<'_>) -> String {
    // 1. Explicit adapter `display_name` (Checkpoint A canonical field).
    for out in input.adapter_outputs {
        if let Some(ref dn) = out.display_name {
            let cleaned = strip_mechanical_display_prefixes(dn);
            if !cleaned.is_empty() {
                return truncate_chars(&cleaned, 26);
            }
        }
    }

    // 2. Domain-specific structured fields (Excel / PPT / Word / Desktop / Terminal / Source / SolidWorks).
    if let Some(addr) = input.excel_address.map(str::trim).filter(|s| !s.is_empty()) {
        let clean_addr = addr.split(" (").next().unwrap_or(addr).trim();
        let sheet = input.excel_sheet.map(str::trim).unwrap_or("");
        let label = adapters::excel_com::format_excel_cell_display_name(sheet, clean_addr);
        if !label.is_empty() {
            return truncate_chars(&label, 26);
        }
    }

    if let Some(slide_idx) = input.ppt_slide_index.filter(|&i| i > 0) {
        return format!("PPT·第{slide_idx}页");
    }

    if let Some(page_idx) = input.word_page_index.filter(|&i| i > 0) {
        return if input.word_is_blank_page {
            format!("Word·第{page_idx}页(空白页)")
        } else {
            format!("Word·第{page_idx}页")
        };
    }

    if let Some(office_label) = extract_office_display_from_adapters(input.adapter_outputs) {
        return truncate_chars(&office_label, 26);
    }

    if is_desktop_window_class(input.win_class) && input.elements.len() > 1 {
        return format!("桌面·{}项", input.elements.len());
    }

    if input.proc_meta.exe_name.eq_ignore_ascii_case("explorer.exe") && input.elements.len() > 1 {
        let folder = input
            .adapter_outputs
            .iter()
            .find_map(|o| o.badge.as_deref())
            .map(strip_mechanical_display_prefixes)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                let wt = strip_mechanical_display_prefixes(input.win_title);
                if wt.is_empty() { None } else { Some(wt) }
            })
            .unwrap_or_else(|| "文件".to_string());
        return format!("{}·{}项", truncate_chars(&folder, 12), input.elements.len());
    }

    if is_terminal_exe(&input.proc_meta.exe_name) {
        let excerpt_or_fallback = input.text_excerpt.unwrap_or(input.fallback_title);
        if looks_like_error_stacktrace(excerpt_or_fallback) {
            return "Terminal·报错堆栈".to_string();
        }
    }

    // Source filename from IDE / browser source-locate adapter badge (e.g. DeployCard.tsx).
    for out in input.adapter_outputs {
        if let Some(ref b) = out.badge {
            let cleaned = strip_mechanical_display_prefixes(b);
            if is_source_filename_badge(&cleaned) {
                return truncate_chars(&cleaned, 26);
            }
        }
    }

    // SolidWorks feature/entity badge (e.g. `圆角1 R4mm`).
    if solidworks::is_solidworks_exe(&input.proc_meta.exe_name) {
        for out in input.adapter_outputs {
            if let Some(ref b) = out.badge {
                let cleaned = strip_mechanical_display_prefixes(b);
                if !cleaned.is_empty() {
                    return truncate_chars(&cleaned, 26);
                }
            }
        }
    }

    // 3. LCA-coalesced parent container.
    if let Some(parent) = input.coalesced_parent {
        if let Some(lbl) = resolve_primary_element_label(parent) {
            let cleaned = strip_mechanical_display_prefixes(&lbl);
            if !cleaned.is_empty() {
                return truncate_chars(&cleaned, 26);
            }
        }
        if !parent.control_type.trim().is_empty() {
            return format!(
                "{}·{}项",
                truncate_chars(parent.control_type.trim(), 14),
                input.elements.len().max(1)
            );
        }
    }

    // 4. Pure text excerpt.
    if let Some(excerpt) = input.text_excerpt {
        let all_text = input.elements.is_empty()
            || input
                .elements
                .iter()
                .all(|e| matches!(e.control_type.as_str(), "Text" | "Document"));
        if all_text {
            let first_line = excerpt
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or("");
            let cleaned = strip_mechanical_display_prefixes(first_line);
            if !cleaned.is_empty() {
                return truncate_chars(&cleaned, 22);
            }
        }
    }

    // 5. Multi-item structured group.
    if input.elements.len() > 1 {
        if let Some(first_lbl) = input
            .elements
            .iter()
            .find_map(resolve_primary_element_label)
            .map(|s| strip_mechanical_display_prefixes(&s))
            .filter(|s| !s.is_empty())
        {
            return format!("{} 等{}项", truncate_chars(&first_lbl, 12), input.elements.len());
        }
        let app_short = if !input.proc_meta.product_name.is_empty() {
            input.proc_meta.product_name.as_str()
        } else if !input.proc_meta.exe_name.is_empty() {
            input.proc_meta.exe_name.as_str()
        } else {
            "选区"
        };
        return format!("{}·{}项", truncate_chars(app_short, 12), input.elements.len());
    }

    // 6. Single picked element label.
    if let Some(el) = input.primary_el {
        if let Some(lbl) = resolve_primary_element_label(el) {
            let cleaned = strip_mechanical_display_prefixes(&lbl);
            if !cleaned.is_empty() {
                return truncate_chars(&cleaned, 26);
            }
        }
    }

    // 7. Generic adapter badge (browser domain, PDF filename, Obsidian note, etc.).
    for out in input.adapter_outputs {
        if let Some(ref b) = out.badge {
            let cleaned = strip_mechanical_display_prefixes(b);
            if !cleaned.is_empty() {
                return truncate_chars(&cleaned, 26);
            }
        }
    }

    // 8. Clean fallback (never empty, never mechanical `表格 #1`/`区域 #2`).
    if input.is_red_doodle {
        let wt = strip_mechanical_display_prefixes(input.win_title);
        if !wt.is_empty() {
            return truncate_chars(&wt, 22);
        }
    }
    let fb = strip_mechanical_display_prefixes(input.fallback_title);
    if !fb.is_empty() {
        return truncate_chars(&fb, 26);
    }
    let wt = strip_mechanical_display_prefixes(input.win_title);
    if !wt.is_empty() {
        return truncate_chars(&wt, 26);
    }
    if !input.proc_meta.product_name.trim().is_empty() {
        return truncate_chars(input.proc_meta.product_name.trim(), 22);
    }
    if !input.proc_meta.exe_name.trim().is_empty() {
        return truncate_chars(input.proc_meta.exe_name.trim(), 22);
    }
    "屏幕元素".to_string()
}

/// Derives a refined `displayName` from a `CapsulePayload` (used as an automatic bridge for
/// callers outside our M2 file lock such as `office_flow.rs` / `solidworks_flow.rs`).
pub fn derive_display_name_from_capsule(capsule: &CapsulePayload) -> String {
    let mut excel_sheet: Option<&str> = None;
    let mut excel_address: Option<&str> = None;
    let mut ppt_slide: Option<i32> = None;
    let mut word_page: Option<i32> = None;
    let mut win_class: &str = "";
    let mut win_title: &str = "";
    let mut group_count: Option<usize> = None;
    let mut is_element_group = false;

    for line in capsule.text.lines().take(48) {
        let trimmed = line.trim();
        if trimmed.starts_with("[DSB-PICK") {
            if trimmed.contains("kind=element_group") {
                is_element_group = true;
            }
            if let Some(after) = trimmed.split("count=").nth(1) {
                let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
                group_count = digits.parse::<usize>().ok();
            }
        } else if let Some(v) = trimmed.strip_prefix("excel_sheet:") {
            excel_sheet = Some(v.trim());
        } else if let Some(v) = trimmed.strip_prefix("excel_address:") {
            let clean = v.trim().split(" (").next().unwrap_or(v.trim()).trim();
            excel_address = Some(clean);
        } else if let Some(v) = trimmed.strip_prefix("ppt_slide:") {
            ppt_slide = parse_first_positive_i32(v);
        } else if let Some(v) = trimmed.strip_prefix("word_page:") {
            word_page = parse_first_positive_i32(v);
        } else if let Some(v) = trimmed.strip_prefix("window_class:") {
            win_class = v.trim();
        } else if let Some(v) = trimmed.strip_prefix("window_title:") {
            win_title = v.trim();
        }
    }

    if let Some(addr) = excel_address.filter(|s| !s.is_empty()) {
        let label = adapters::excel_com::format_excel_cell_display_name(
            excel_sheet.unwrap_or(""),
            addr,
        );
        return truncate_chars(&label, 26);
    }

    if let Some(slide_idx) = ppt_slide {
        return format!("PPT·第{slide_idx}页");
    }

    if is_element_group && is_desktop_window_class(win_class) {
        if let Some(cnt) = group_count.filter(|&c| c > 1) {
            return format!("桌面·{cnt}项");
        }
    }

    if let Some(page_idx) = word_page {
        if capsule.text.contains("空白页") {
            return format!("Word·第{page_idx}页(空白页)");
        }
        let cleaned_title = strip_mechanical_display_prefixes(&capsule.summary.title);
        let unquoted = cleaned_title
            .trim_start_matches('「')
            .trim_end_matches('」')
            .trim();
        if !unquoted.is_empty() && !unquoted.ends_with("选区") {
            return truncate_chars(unquoted, 22);
        }
        return format!("Word·第{page_idx}页");
    }

    let cleaned_title = strip_mechanical_display_prefixes(&capsule.summary.title);
    if !cleaned_title.is_empty() && cleaned_title != "红线截图" {
        return truncate_chars(&cleaned_title, 26);
    }
    let cleaned_wt = strip_mechanical_display_prefixes(win_title);
    if !cleaned_wt.is_empty() {
        return truncate_chars(&cleaned_wt, 26);
    }
    let cleaned_detail = strip_mechanical_display_prefixes(&capsule.summary.detail);
    if !cleaned_detail.is_empty() {
        return truncate_chars(&cleaned_detail, 26);
    }
    let cleaned_body = strip_mechanical_display_prefixes(&capsule.summary.body);
    if !cleaned_body.is_empty() {
        return truncate_chars(&cleaned_body, 26);
    }
    "屏幕元素".to_string()
}

/// Ensures `meta["displayName"]` is populated and free of mechanical prefixes before building the
/// live `pick-captured` payload, while preserving `build_pick_captured_payload(..., None, ...)`
/// legacy behavior for callers/tests that explicitly omit `meta`.
pub fn enrich_capsule_meta_with_display_name(
    capsule: &CapsulePayload,
    meta: Option<&serde_json::Value>,
) -> serde_json::Value {
    let mut obj = match meta {
        Some(serde_json::Value::Object(map)) => map.clone(),
        _ => serde_json::Map::new(),
    };
    let explicit_clean = obj
        .get("displayName")
        .and_then(|v| v.as_str())
        .map(strip_mechanical_display_prefixes)
        .filter(|s| !s.is_empty());
    let final_name = explicit_clean.unwrap_or_else(|| derive_display_name_from_capsule(capsule));
    obj.insert("displayName".to_string(), serde_json::Value::String(final_name));
    serde_json::Value::Object(obj)
}

fn inject_capsule_into_bar(app: &AppHandle, capsule: &CapsulePayload) {
    inject_capsule_into_bar_with_meta(app, capsule, None, None);
}

pub fn build_pick_captured_payload(
    capsule: &CapsulePayload,
    capsule_id: Option<&str>,
    meta: Option<&serde_json::Value>,
    image_paths: Vec<String>,
) -> PickCapsulePayload {
    let (category, category_label, compat_kind) = classify_capsule_category(
        &capsule.summary.label,
        &capsule.summary.title,
        &capsule.summary.detail,
        &capsule.text,
    );
    let full_summary = if !capsule.summary.title.trim().is_empty() {
        capsule.summary.title.trim().to_string()
    } else if !capsule.summary.body.trim().is_empty() {
        capsule.summary.body.trim().to_string()
    } else {
        category_label.to_string()
    };

    let display_name = meta
        .and_then(|m| m.get("displayName"))
        .and_then(|v| v.as_str())
        .map(strip_mechanical_display_prefixes)
        .filter(|s| !s.is_empty());
    let subtitle = meta
        .and_then(|m| m.get("subtitle"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let geometry = meta
        .and_then(|m| m.get("geometry"))
        .and_then(|v| serde_json::from_value::<CapturedGeometry>(v.clone()).ok());
    let cua_ready = meta.and_then(|m| m.get("cuaReady")).and_then(|v| v.as_bool());

    PickCapsulePayload {
        id: capsule_id.map(ToString::to_string),
        title: capsule.summary.title.clone(),
        display_name,
        subtitle,
        geometry,
        cua_ready,
        summary: Some(full_summary),
        category: Some(category.to_string()),
        category_label: Some(category_label.to_string()),
        app_name: Some(capsule.summary.label.clone()),
        kind: Some(compat_kind.to_string()),
        resolution: Some(capsule.summary.detail.clone()),
        image_paths,
        prompt_text: capsule.text.clone(),
    }
}

pub(super) fn inject_capsule_into_bar_with_meta(
    app: &AppHandle,
    capsule: &CapsulePayload,
    capsule_id: Option<&str>,
    meta: Option<serde_json::Value>,
) {
    let target = app
        .try_state::<AppShared>()
        .and_then(|s| s.config.lock().ok().map(|c| c.output_target))
        .unwrap_or(OutputTarget::Dsh);

    if matches!(
        target,
        OutputTarget::ClipboardOnly | OutputTarget::DshAndClipboard
    ) {
        let copied = grounding::copy_text_to_clipboard(&capsule.text);
        log::info!(
            "Copied structured capsule '{}' to clipboard (ok={copied}, target={:?})",
            capsule.summary.title,
            target
        );
        if target == OutputTarget::ClipboardOnly {
            emit_pick_toast(
                app,
                "已复制坐标胶囊 · 可直接 Ctrl+V 粘贴到目标窗口",
            );
            return;
        }
    }

    let image_paths = crate::captures::extract_existing_screenshot_paths(&capsule.text);

    // Full-Stage Bar UI direct injection: emit structured two-tier pick capsule straight into bar-ui.html!
    if crate::window::is_full_stage_bar_active() {
        let image_path_strings: Vec<String> = image_paths
            .into_iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        let effective_meta = enrich_capsule_meta_with_display_name(capsule, meta.as_ref());
        let payload = build_pick_captured_payload(
            capsule,
            capsule_id,
            Some(&effective_meta),
            image_path_strings,
        );
        log::info!(
            "[PICK-CAPSULE] category={} category_label={} display_name=\"{}\" summary=\"{}\" app=\"{}\" detail=\"{}\"",
            payload.category.as_deref().unwrap_or(""),
            payload.category_label.as_deref().unwrap_or(""),
            payload.display_name.as_deref().unwrap_or(""),
            payload.summary.as_deref().unwrap_or(""),
            capsule.summary.label,
            capsule.summary.detail
        );
        annotation_store::record_captured_annotation(&payload);
        if let Some(bar_win) = app.get_webview_window("bar") {
            if let Ok(payload_json) = serde_json::to_value(&payload) {
                crate::window::push_bar_lifecycle(&bar_win, "pick-captured", payload_json);
            }
        }
        let pen_active = app
            .try_state::<AppShared>()
            .and_then(|s| s.state_machine.lock().ok().map(|sm| sm.pen_active))
            .unwrap_or(false);
        if pen_active {
            emit_pick_toast(
                app,
                &format!("已拾取 {} · 松开 Ctrl 即可直接发送", capsule.summary.title),
            );
        }
        return;
    }
}

#[allow(dead_code)]
pub(super) fn patch_capsule_in_bar(app: &AppHandle, capsule_id: &str, patched: &CapsulePayload) {
    if !crate::window::is_full_stage_bar_active() {
        return;
    }
    let trimmed_id = capsule_id.trim();
    if !trimmed_id.is_empty() {
        let image_paths = crate::captures::extract_existing_screenshot_paths(&patched.text);
        let image_path_strings: Vec<String> = image_paths
            .into_iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        let effective_meta = enrich_capsule_meta_with_display_name(patched, None);
        let payload = build_pick_captured_payload(
            patched,
            Some(trimmed_id),
            Some(&effective_meta),
            image_path_strings,
        );
        if let Some(bar_win) = app.get_webview_window("bar") {
            if let Ok(payload_json) = serde_json::to_value(&payload) {
                crate::window::push_bar_lifecycle(&bar_win, "pick-updated", payload_json);
            }
        }
    }
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        s.to_string()
    } else {
        let head: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{head}…")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn circled_badges_cover_1_to_20_and_fallback_after() {
        assert_eq!(circled_badge(1), "①");
        assert_eq!(circled_badge(2), "②");
        assert_eq!(circled_badge(20), "⑳");
        assert_eq!(circled_badge(21), "#21");
    }

    #[test]
    fn skips_clickthrough_and_passive_nvidia_overlay_windows() {
        assert!(should_skip_overlay_window(
            WS_EX_TRANSPARENT.0 as isize,
            false,
            "Chrome_WidgetWin_1",
            false
        ));
        assert!(should_skip_overlay_window(0, true, "SomeHud", false));
        assert!(should_skip_overlay_window(
            0,
            false,
            "CEF-OSC-WIDGET",
            false
        ));
        // Interactive foreground window without WS_EX_TRANSPARENT is NOT skipped
        assert!(!should_skip_overlay_window(
            0,
            false,
            "Chrome_WidgetWin_1",
            true
        ));
    }

    #[test]
    fn tap_validity_rejects_root_or_nameless_panes() {
        let root_pane = UiaElementInfo {
            name: "Untitled - Notepad".into(),
            control_type: "Window".into(),
            control_type_id: 50032,
            automation_id: String::new(),
            class_name: "Notepad".into(),
            value: String::new(),
            help_text: String::new(),
            text_snippet: String::new(),
            rect: ScreenRect {
                x: 0,
                y: 0,
                w: 800,
                h: 600,
            },
            sibling_index: 0,
            ancestors: Vec::new(),
            is_root_or_empty: true,
            affordance: None,
            ..Default::default()
        };
        assert!(!is_valid_tap_element(&root_pane));

        let valid_btn = UiaElementInfo {
            name: "文件(F)".into(),
            control_type: "MenuItem".into(),
            control_type_id: 50011,
            automation_id: "File".into(),
            class_name: String::new(),
            value: String::new(),
            help_text: String::new(),
            text_snippet: String::new(),
            rect: ScreenRect {
                x: 100,
                y: 120,
                w: 48,
                h: 24,
            },
            sibling_index: 0,
            ancestors: vec!["MenuBar(name=\"应用程序\", id=\"MenuBar\")".into()],
            is_root_or_empty: false,
            affordance: None,
            ..Default::default()
        };
        assert!(is_valid_tap_element(&valid_btn));
    }

    #[test]
    fn classifies_foreground_elements_vs_desktop_and_large_background_panels() {
        let win_rect = ScreenRect {
            x: 0,
            y: 0,
            w: 1600,
            h: 1000,
        };
        let make = |ct: &str, name: &str, w: i32, h: i32, root: bool| UiaElementInfo {
            name: name.into(),
            control_type: ct.into(),
            control_type_id: 0,
            automation_id: String::new(),
            class_name: String::new(),
            value: String::new(),
            help_text: String::new(),
            text_snippet: String::new(),
            rect: ScreenRect { x: 20, y: 20, w, h },
            sibling_index: 0,
            ancestors: Vec::new(),
            is_root_or_empty: root,
            affordance: None,
            ..Default::default()
        };

        // Small button, unnamed 55x55 avatar Image, and Bilibili feed cards -> immediate Element
        assert_eq!(
            classify_hover_target(
                &make("Button", "发送", 80, 36, false),
                win_rect,
                "Chrome_WidgetWin_1"
            ),
            HoverTargetKind::Element
        );
        assert_eq!(
            classify_hover_target(
                &make("Image", "", 55, 55, false),
                win_rect,
                "Chrome_WidgetWin_1"
            ),
            HoverTargetKind::Element
        );
        let mut bili_summary = make("Group", "", 694, 277, false);
        bili_summary.class_name = "dyn-card-opus__summary".into();
        let edge_2k = ScreenRect {
            x: 0,
            y: 0,
            w: 2560,
            h: 1400,
        };
        assert_eq!(
            classify_hover_target(&bili_summary, edge_2k, "Chrome_WidgetWin_1"),
            HoverTargetKind::Element
        );
        let mut bili_card = make("Group", "", 816, 687, false);
        bili_card.class_name = "bili-dyn-item".into();
        assert_eq!(
            classify_hover_target(&bili_card, edge_2k, "Chrome_WidgetWin_1"),
            HoverTargetKind::Element
        );

        // Full-page Document or huge backdrop Pane (>= 55% area) -> Background (requires 0.5s dwell)
        assert_eq!(
            classify_hover_target(
                &make("Document", "Antigravity", 1200, 800, false),
                win_rect,
                "Chrome_WidgetWin_1"
            ),
            HoverTargetKind::Background
        );
        assert_eq!(
            classify_hover_target(
                &make("Pane", "主背景画布", 1400, 900, false),
                win_rect,
                "Chrome_WidgetWin_1"
            ),
            HoverTargetKind::Background
        );

        // Windows desktop wallpaper -> Background; desktop icon (ListItem) -> immediate Element
        assert_eq!(
            classify_hover_target(
                &make("List", "桌面", 2560, 1440, false),
                win_rect,
                "Progman"
            ),
            HoverTargetKind::Background
        );
        assert_eq!(
            classify_hover_target(
                &make("ListItem", "此电脑", 76, 86, false),
                win_rect,
                "WorkerW"
            ),
            HoverTargetKind::Element
        );
    }

    #[test]
    fn ignores_background_selection_only_in_solidworks_and_cad_apps() {
        // SolidWorks & CAD apps strictly ignore empty canvas background
        assert!(should_ignore_background_for_app(
            "SLDWORKS.exe",
            "Afx:0000000140000000:8:00010003:00000000:00000000"
        ));
        assert!(should_ignore_background_for_app("acad.exe", "AfxMDIFrame"));
        assert!(should_ignore_background_for_app("zwcad.exe", "AfxMDIFrame"));
        assert!(should_ignore_background_for_app("ugraf.exe", "AfxFrame"));
        assert!(should_ignore_background_for_app("inventor.exe", "AfxFrame"));
        assert!(should_ignore_background_for_app("rhino.exe", "Rhino"));
        assert!(should_ignore_background_for_app("cnext.exe", "AfxFrame"));
        assert!(should_ignore_background_for_app("kicad.exe", "wxWindowNR"));
        assert!(should_ignore_background_for_app("pcbnew.exe", "wxWindowNR"));
        assert!(should_ignore_background_for_app("eeschema.exe", "wxWindowNR"));
        assert!(should_ignore_background_for_app("blender.exe", "GHOST_WindowClass"));
        assert!(!should_ignore_background_for_app("mstsc.exe", "TscShellContainerClass"));

        // Office / WPS / IDEs / Design / Desktop / Browsers do NOT suppress background
        assert!(!should_ignore_background_for_app("winword.exe", "OpusApp"));
        assert!(!should_ignore_background_for_app("excel.exe", "XLMAIN"));
        assert!(!should_ignore_background_for_app(
            "powerpnt.exe",
            "PPTFrameClass"
        ));
        assert!(!should_ignore_background_for_app("wps.exe", "Qt5QWindow"));
        assert!(!should_ignore_background_for_app("et.exe", "XLMAIN"));
        assert!(!should_ignore_background_for_app("wpp.exe", "WPPMain"));
        assert!(!should_ignore_background_for_app(
            "Code.exe",
            "Chrome_WidgetWin_1"
        ));
        assert!(!should_ignore_background_for_app(
            "photoshop.exe",
            "Photoshop"
        ));
        assert!(!should_ignore_background_for_app(
            "figma.exe",
            "Chrome_WidgetWin_1"
        ));
        assert!(!should_ignore_background_for_app(
            "obsidian.exe",
            "Chrome_WidgetWin_1"
        ));
        assert!(!should_ignore_background_for_app("explorer.exe", "Progman"));
        assert!(!should_ignore_background_for_app(
            "msedge.exe",
            "Chrome_WidgetWin_1"
        ));
    }

    #[test]
    fn classifies_cad_box_vs_freehand_lasso_trajectories() {
        // Monotonic top-left to bottom-right diagonal -> Box
        let diag_box = vec![
            (100, 100),
            (140, 125),
            (185, 152),
            (230, 180),
            (280, 210),
        ];
        assert_eq!(classify_blue_gesture(&diag_box), BlueGestureKind::Box);

        // Straight horizontal text sweep -> Box
        let horiz_text = vec![(100, 200), (160, 202), (220, 201), (310, 203)];
        assert_eq!(classify_blue_gesture(&horiz_text), BlueGestureKind::Box);

        // Started top-left to bottom-right, then curved back upward into a loop -> Lasso
        let morph_lasso = vec![
            (100, 100),
            (160, 140),
            (240, 200),
            (260, 150),
            (220, 90),
            (140, 85),
        ];
        assert_eq!(classify_blue_gesture(&morph_lasso), BlueGestureKind::Lasso);

        // Closed circle -> Lasso
        let circle: Vec<(i32, i32)> = (0..=16)
            .map(|i| {
                let a = (i as f64) * std::f64::consts::TAU / 16.0;
                (200 + (80.0 * a.cos()) as i32, 200 + (80.0 * a.sin()) as i32)
            })
            .collect();
        assert_eq!(classify_blue_gesture(&circle), BlueGestureKind::Lasso);
    }

    #[test]
    fn lasso_selects_touched_and_enclosed_rects_while_dodging_outside() {
        // Square-ish lasso around (100..300, 100..300)
        let lasso = vec![
            (100, 100),
            (300, 100),
            (300, 300),
            (100, 300),
            (105, 105),
        ];
        let enclosed = ScreenRect {
            x: 160,
            y: 160,
            w: 60,
            h: 40,
        };
        let touched = ScreenRect {
            x: 285,
            y: 180,
            w: 50,
            h: 30,
        };
        let dodged = ScreenRect {
            x: 340,
            y: 180,
            w: 50,
            h: 30,
        };
        assert!(polyline_touches_or_encloses_rect(&lasso, enclosed));
        assert!(polyline_touches_or_encloses_rect(&lasso, touched));
        assert!(!polyline_touches_or_encloses_rect(&lasso, dodged));
    }

    #[test]
    fn blue_selection_strictly_excludes_desktop_and_large_background_panels() {
        let win_rect = ScreenRect {
            x: 0,
            y: 0,
            w: 1000,
            h: 800,
        };
        let desktop_pane = UiaElementInfo {
            name: "FolderView".into(),
            control_type: "List".into(),
            control_type_id: 50008,
            automation_id: "1".into(),
            class_name: "SysListView32".into(),
            value: String::new(),
            help_text: String::new(),
            text_snippet: String::new(),
            rect: win_rect,
            sibling_index: 0,
            ancestors: Vec::new(),
            is_root_or_empty: false,
            affordance: None,
            ..Default::default()
        };
        assert!(!is_strict_foreground_for_blue(
            &desktop_pane,
            win_rect,
            "WorkerW"
        ));

        let desktop_icon = UiaElementInfo {
            name: "项目文档.pdf".into(),
            control_type: "ListItem".into(),
            control_type_id: 50007,
            automation_id: String::new(),
            class_name: String::new(),
            value: String::new(),
            help_text: String::new(),
            text_snippet: String::new(),
            rect: ScreenRect {
                x: 40,
                y: 60,
                w: 72,
                h: 84,
            },
            sibling_index: 1,
            ancestors: Vec::new(),
            is_root_or_empty: false,
            affordance: None,
            ..Default::default()
        };
        assert!(is_strict_foreground_for_blue(
            &desktop_icon,
            win_rect,
            "WorkerW"
        ));

        let big_bg_pane = UiaElementInfo {
            name: "MainContent".into(),
            control_type: "Pane".into(),
            control_type_id: 50033,
            automation_id: "main".into(),
            class_name: "Chrome_RenderWidgetHostHWND".into(),
            value: String::new(),
            help_text: String::new(),
            text_snippet: String::new(),
            rect: ScreenRect {
                x: 0,
                y: 80,
                w: 1000,
                h: 720,
            },
            sibling_index: 0,
            ancestors: Vec::new(),
            is_root_or_empty: false,
            affordance: None,
            ..Default::default()
        };
        assert!(!is_strict_foreground_for_blue(
            &big_bg_pane,
            win_rect,
            "Chrome_WidgetWin_1"
        ));
    }

    #[test]
    fn builds_blue_element_group_capsule_with_expected_title() {
        let mk_btn = |name: &str, x: i32| UiaElementInfo {
            name: name.into(),
            control_type: "Button".into(),
            control_type_id: 50000,
            automation_id: format!("btn_{x}"),
            class_name: "Button".into(),
            value: String::new(),
            help_text: String::new(),
            text_snippet: String::new(),
            rect: ScreenRect {
                x,
                y: 120,
                w: 80,
                h: 32,
            },
            sibling_index: 0,
            ancestors: Vec::new(),
            is_root_or_empty: false,
            affordance: None,
            ..Default::default()
        };
        let proc_meta = process::ProcessMetadata {
            pid: 1234,
            exe_name: "explorer.exe".into(),
            exe_path: r"C:\Windows\explorer.exe".into(),
            install_dir: r"C:\Windows".into(),
            product_name: "文件资源管理器".into(),
            file_description: String::new(),
            file_version: String::new(),
            company_name: String::new(),
            cmdline: String::new(),
            cwd: None,
            framework_guess: "Win32".into(),
            mapped_source_dir: None,
        };
        let els = vec![mk_btn("新建", 40), mk_btn("删除", 140), mk_btn("重命名", 240)];
        let mock_shots = DualCapturePaths {
            annotated: Some(r"C:\tmp\pick-1-1.png".into()),
            clean: Some(r"C:\tmp\pick-1-1-clean.png".into()),
        };
        let cap = build_blue_element_group_capsule(
            1,
            BlueGestureKind::Lasso,
            "项目目录",
            "CabinetWClass",
            &proc_meta,
            &els,
            &[],
            &[],
            Some(&mock_shots),
        );
        assert_eq!(cap.summary.title, "① 元素组 (3项)");
        assert!(cap.summary.detail.contains("蓝线圈选"));
        assert!(cap.text.contains("kind=element_group"));
        assert!(cap.text.contains("count=3"));
        assert!(cap.text.contains(r"screenshot_annotated_path: C:\tmp\pick-1-1.png"));
        assert!(cap.text.contains(r"screenshot_clean_path: C:\tmp\pick-1-1-clean.png"));
        assert!(cap.text.contains("无框线遮挡的原始高清参考图"));
    }

    #[test]
    fn tap_pick_on_unnamed_icon_promotes_interactive_ancestor_button_name() {
        let el = UiaElementInfo {
            name: String::new(),
            control_type: "Image".into(),
            control_type_id: ControlType::Image as i32,
            automation_id: String::new(),
            class_name: String::new(),
            value: String::new(),
            help_text: String::new(),
            text_snippet: String::new(),
            rect: ScreenRect {
                x: 1720,
                y: 885,
                w: 25,
                h: 26,
            },
            sibling_index: 0,
            ancestors: vec![
                r#"Button(name="固定展开", id="")"#.into(),
                r#"Group(name="", id="")"#.into(),
            ],
            is_root_or_empty: false,
            affordance: None,
            ..Default::default()
        };
        assert_eq!(
            resolve_primary_element_label(&el).as_deref(),
            Some("固定展开")
        );
    }

    #[test]
    fn coalesces_streaming_inline_text_runs_without_merging_lines_or_buttons() {
        let mk_text = |name: &str, x: i32, y: i32, w: i32| UiaElementInfo {
            name: name.into(),
            control_type: "Text".into(),
            control_type_id: ControlType::Text as i32,
            automation_id: String::new(),
            class_name: String::new(),
            value: String::new(),
            help_text: String::new(),
            text_snippet: String::new(),
            rect: ScreenRect { x, y, w, h: 23 },
            sibling_index: 0,
            ancestors: Vec::new(),
            is_root_or_empty: false,
            affordance: None,
            ..Default::default()
        };
        let mk_btn = |name: &str, x: i32, y: i32, w: i32| UiaElementInfo {
            control_type: "Button".into(),
            control_type_id: ControlType::Button as i32,
            ..mk_text(name, x, y, w)
        };

        let items = vec![
            mk_text("现在", 970, 963, 36),
            mk_text("双击", 1005, 963, 41),
            mk_text("Ctrl", 1050, 965, 39),
            mk_text("点", 1097, 963, 19),
            mk_text("开", 1115, 963, 22),
            mk_text("！", 1137, 963, 18),
            // Same line but interactive button -> must stay separate
            mk_btn("刷新", 1160, 963, 44),
            // Same line far-apart column (> 20px gap) -> must stay separate
            mk_text("2分钟前", 1260, 963, 56),
            // Next line -> must stay separate
            mk_text("第二行", 970, 995, 54),
        ];

        let out = coalesce_inline_text_runs(items);
        assert_eq!(out.len(), 4);
        assert_eq!(out[0].name, "现在双击 Ctrl 点开！");
        assert_eq!(out[0].rect.x, 970);
        assert_eq!(out[0].rect.w, 1137 + 18 - 970);
        assert_eq!(out[1].control_type, "Button");
        assert_eq!(out[1].name, "刷新");
        assert_eq!(out[2].name, "2分钟前");
        assert_eq!(out[3].name, "第二行");
    }

    #[test]
    fn bar_stage_is_skipped_by_default_and_allowed_only_when_opted_in() {
        assert!(should_skip_bar_stage_for_pick(true, false));
        assert!(!should_skip_bar_stage_for_pick(true, true));
        assert!(!should_skip_bar_stage_for_pick(false, false));
        assert!(!should_skip_bar_stage_for_pick(false, true));
    }

    #[test]
    fn classifies_capsule_categories_cleanly() {
        assert_eq!(
            classify_capsule_category("Microsoft Edge", "完全权限按钮", "128x32", ""),
            ("button", "按钮", "button")
        );
        assert_eq!(
            classify_capsule_category("Microsoft Edge", "Microsoft Edge 背景", "1920x1080", ""),
            ("background", "背景", "region")
        );
        assert_eq!(
            classify_capsule_category("Excel", "L3-N5 表格区域", "400x120", ""),
            ("table", "表格", "table")
        );
        assert_eq!(
            classify_capsule_category("Edge", "摘要文字段落", "320x48", "control_type=\"Text\""),
            ("text", "文字", "region")
        );
    }

    #[test]
    fn transient_popup_window_detector_identifies_qt_popups_and_untitled_dropdowns() {
        let main_rc = ScreenRect { x: 0, y: 0, w: 1920, h: 1080 };
        let popup_rc = ScreenRect { x: 1000, y: 120, w: 191, h: 502 };
        // Qt5 popup class owned by main window -> transient popup
        assert!(is_transient_popup_window(
            "Qt5QWindowPopupSaveBits",
            "wps",
            popup_rc,
            true,
            Some(main_rc),
        ));
        // Standard Win32 context menu owned by main window -> transient popup
        assert!(is_transient_popup_window(
            "#32768",
            "",
            popup_rc,
            true,
            Some(main_rc),
        ));
        // Untitled compact dropdown owned by main window -> transient popup
        assert!(is_transient_popup_window(
            "Qt5QWindowIcon",
            "",
            popup_rc,
            true,
            Some(main_rc),
        ));
        // Regular titled modal dialog (not popup class) -> NOT collapsed as transient popup
        assert!(!is_transient_popup_window(
            "#32770",
            "另存为",
            ScreenRect { x: 400, y: 200, w: 720, h: 480 },
            true,
            Some(main_rc),
        ));
        // Standalone unowned window -> never transient popup
        assert!(!is_transient_popup_window(
            "Qt5QWindowPopupSaveBits",
            "",
            popup_rc,
            false,
            None,
        ));
    }

    #[test]
    fn drills_coarse_office_uia_containers_but_preserves_crisp_native_buttons() {
        let ribbon_band = office::OfficeChromeSubBand {
            zone: office::OfficeChromeZone::TopRibbon,
            rect: ScreenRect { x: 0, y: 70, w: 1920, h: 80 },
            layout: hitmap::ContainerLayoutKind::HorizontalRibbon,
            cache_slot: 1,
        };
        let mut coarse_toolbar = UiaElementInfo::default();
        coarse_toolbar.control_type = "ToolBar".to_string();
        coarse_toolbar.rect = ScreenRect { x: 0, y: 70, w: 1920, h: 80 };
        assert!(should_drill_coarse_uia_element_into_office_subband(&coarse_toolbar, &ribbon_band));

        let mut native_btn = UiaElementInfo::default();
        native_btn.control_type = "Button".to_string();
        native_btn.rect = ScreenRect { x: 24, y: 80, w: 56, h: 58 };
        assert!(!should_drill_coarse_uia_element_into_office_subband(&native_btn, &ribbon_band));

        assert!(!should_replace_coarse_uia_with_subband_entry(
            ScreenRect { x: 100, y: 80, w: 200, h: 24 },
            ScreenRect { x: 100, y: 70, w: 160, h: 60 }
        ));
        assert!(should_replace_coarse_uia_with_subband_entry(coarse_toolbar.rect, native_btn.rect));
    }

    #[test]
    fn ancestor_entry_with_class_roundtrips_through_grounding_and_label_extraction() {
        let with_cls = format_ancestor_entry_with_class("Group", "", "", "KRibbonBar");
        assert_eq!(with_cls, r#"Group(name="", id="", class="KRibbonBar")"#);
        let btn_with_cls =
            format_ancestor_entry_with_class("Button", "固定展开", "", "KToolButton");
        assert_eq!(
            extract_interactive_ancestor_label(&[btn_with_cls.clone(), with_cls.clone()])
                .as_deref(),
            Some("固定展开")
        );
        let no_cls = format_ancestor_entry_with_class("Pane", "Main", "p1", "  ");
        assert_eq!(no_cls, r#"Pane(name="Main", id="p1")"#);

        let parsed = grounding::parse_ancestor_entries_top_down(&[with_cls, no_cls]);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].class_name, "");
        assert_eq!(parsed[1].class_name, "KRibbonBar");
        let target = grounding::SelectorSegment {
            role: "Button".into(),
            name: "保存".into(),
            automation_id: String::new(),
            class_name: String::new(),
            index_in_siblings: None,
        };
        let sel = grounding::build_chained_selector("WPS Office", &parsed, &target);
        assert!(sel.contains(r#"role:Group && class:"KRibbonBar""#));
    }

    #[test]
    fn hitmap_capsule_uses_unified_dsb_pick_header_and_grounding_lines() {
        let shots = DualCapturePaths {
            annotated: Some(r"C:\tmp\hm-3.png".into()),
            clean: Some(r"C:\tmp\hm-3-clean.png".into()),
        };
        let grounding_lines = vec![
            "computer_use_grounding:".to_string(),
            r#"  selector: role:Window && name:"WPS Office" >> role:Button && name:"导出PDF""#
                .to_string(),
        ];
        let cap = build_hitmap_capsule_payload(HitmapCapsuleInput {
            n: 3,
            badge: "③",
            app_label: "WPS Office",
            target_exe: "wps.exe",
            role: "Button",
            final_label: "导出PDF",
            child_class: "KToolButton",
            description: "输出为 PDF",
            attr_title: "方案.docx - WPS Office",
            attr_class: "OpusApp",
            rect: ScreenRect { x: 120, y: 84, w: 48, h: 44 },
            grounding_lines: &grounding_lines,
            screenshots: &shots,
        });
        let first_line = cap.text.lines().next().unwrap_or("");
        assert_eq!(
            first_line,
            r#"[DSB-PICK #3 badge=③ kind=ui_hitmap app="wps.exe"]"#
        );
        assert!(cap.text.contains("window_title: 方案.docx - WPS Office"));
        assert!(cap.text.contains("window_class: OpusApp"));
        assert!(cap.text.contains("computer_use_grounding:"));
        assert!(cap.text.contains(r"screenshot_annotated_path: C:\tmp\hm-3.png"));
        assert!(cap.text.contains(r"screenshot_clean_path: C:\tmp\hm-3-clean.png"));
        assert!(cap.text.ends_with("[/DSB-PICK]"));
        assert_eq!(cap.summary.label, "③");
        assert_eq!(cap.summary.title, "③ 导出PDF");
    }

    #[test]
    fn attach_hover_monitor_space_populates_rect_and_scale_without_overwriting_explicit_values() {
        let mon = MonitorSpace {
            index: 1,
            is_primary: false,
            origin_x: -1920,
            origin_y: 0,
            width_px: 1920,
            height_px: 1080,
            dpi_scale: 1.5,
        };
        let mut hov = HoverInspection {
            ok: true,
            kind: HoverTargetKind::Background,
            target_key: "bg:1".to_string(),
            dwell_allowed: true,
            ..HoverInspection::default()
        };
        attach_hover_monitor_space(&mut hov, &mon);
        assert_eq!(
            hov.monitor_rect,
            ScreenRect {
                x: -1920,
                y: 0,
                w: 1920,
                h: 1080
            }
        );
        assert!((hov.monitor_scale - 1.5).abs() < 1e-5);
        assert!(hov.dwell_allowed);
    }

    #[test]
    fn build_pick_captured_payload_preserves_legacy_keys_and_forwards_checkpoint_a_meta() {
        let cap = CapsulePayload {
            summary: CapsuleQuoteSummary {
                label: "Microsoft Excel".to_string(),
                title: "① Sheet1!E3:E8".to_string(),
                detail: "320x96".to_string(),
                body: "6 cells".to_string(),
            },
            text: "[DSB-PICK #1]".to_string(),
        };
        let legacy = build_pick_captured_payload(&cap, None, None, Vec::new());
        let legacy_val = serde_json::to_value(&legacy).unwrap();
        assert_eq!(legacy_val["title"], "① Sheet1!E3:E8");
        assert_eq!(legacy_val["summary"], "① Sheet1!E3:E8");
        assert_eq!(legacy_val["category"], "table");
        assert!(legacy_val.get("displayName").is_none());
        assert!(legacy_val.get("geometry").is_none());
        assert!(legacy_val.get("cuaReady").is_none());

        let meta = serde_json::json!({
            "displayName": "Sheet1!E3:E8",
            "subtitle": "Excel · 6 单元格",
            "geometry": {
                "shape": "rect",
                "rect": { "x": 10, "y": 20, "w": 320, "h": 96 }
            },
            "cuaReady": true
        });
        let rich = build_pick_captured_payload(
            &cap,
            Some("cap-42"),
            Some(&meta),
            vec![r"C:\tmp\1.png".to_string()],
        );
        assert_eq!(rich.id.as_deref(), Some("cap-42"));
        assert_eq!(rich.display_name.as_deref(), Some("Sheet1!E3:E8"));
        assert_eq!(rich.subtitle.as_deref(), Some("Excel · 6 单元格"));
        assert_eq!(rich.cua_ready, Some(true));
        assert!(matches!(rich.geometry, Some(CapturedGeometry::Rect { .. })));
    }

    #[test]
    fn display_name_strips_mechanical_prefixes_and_generates_domain_names() {
        // Mechanical prefix stripping (circled index, Chinese/ASCII colon prefixes, placeholders)
        assert_eq!(strip_mechanical_display_prefixes("表格: Sheet1!E3:E8"), "Sheet1!E3:E8");
        assert_eq!(strip_mechanical_display_prefixes("表格：Sheet1!E3:E8"), "Sheet1!E3:E8");
        assert_eq!(strip_mechanical_display_prefixes("① 表格：Sheet1!E3:E8"), "Sheet1!E3:E8");
        assert_eq!(strip_mechanical_display_prefixes("② 文本: 核心架构说明"), "核心架构说明");
        assert_eq!(strip_mechanical_display_prefixes("文本：核心架构说明"), "核心架构说明");
        assert_eq!(strip_mechanical_display_prefixes("③ 选字 · 摘要正文"), "摘要正文");
        assert_eq!(strip_mechanical_display_prefixes("④ 圆角1 R4mm"), "圆角1 R4mm");
        assert_eq!(strip_mechanical_display_prefixes("区域 #2"), "");
        assert_eq!(strip_mechanical_display_prefixes("表格 #1"), "");
        assert_eq!(strip_mechanical_display_prefixes("① 区域 #3"), "");
        // Legitimate control names containing category words must NOT be mangled
        assert_eq!(strip_mechanical_display_prefixes("保存按钮"), "保存按钮");
        assert_eq!(strip_mechanical_display_prefixes("文本框设置"), "文本框设置");

        // Domain priority generation
        let excel_proc = process::ProcessMetadata {
            exe_name: "excel.exe".into(),
            product_name: "Microsoft Excel".into(),
            ..Default::default()
        };
        assert_eq!(
            generate_refined_display_name(&DisplayNameInput {
                proc_meta: &excel_proc,
                excel_sheet: Some("Sheet1"),
                excel_address: Some("E3:E8 (6 rows × 1 cols)"),
                ..Default::default()
            }),
            "E3:E8"
        );

        let ppt_proc = process::ProcessMetadata {
            exe_name: "powerpnt.exe".into(),
            product_name: "PowerPoint".into(),
            ..Default::default()
        };
        assert_eq!(
            generate_refined_display_name(&DisplayNameInput {
                proc_meta: &ppt_proc,
                ppt_slide_index: Some(4),
                ..Default::default()
            }),
            "PPT·第4页"
        );

        assert_eq!(
            generate_refined_display_name(&DisplayNameInput {
                word_page_index: Some(4),
                word_is_blank_page: true,
                ..Default::default()
            }),
            "Word·第4页(空白页)"
        );

        let sw_proc = process::ProcessMetadata {
            exe_name: "SLDWORKS.exe".into(),
            product_name: "SOLIDWORKS".into(),
            ..Default::default()
        };
        let mut sw_out = adapters::AdapterOutput::new("solidworks");
        sw_out.badge = Some("圆角1 R4mm".to_string());
        assert_eq!(
            generate_refined_display_name(&DisplayNameInput {
                proc_meta: &sw_proc,
                adapter_outputs: &[sw_out],
                ..Default::default()
            }),
            "圆角1 R4mm"
        );

        let desktop_items = vec![
            UiaElementInfo { name: "项目A".into(), control_type: "ListItem".into(), ..Default::default() },
            UiaElementInfo { name: "项目B".into(), control_type: "ListItem".into(), ..Default::default() },
            UiaElementInfo { name: "项目C".into(), control_type: "ListItem".into(), ..Default::default() },
            UiaElementInfo { name: "项目D".into(), control_type: "ListItem".into(), ..Default::default() },
        ];
        assert_eq!(
            generate_refined_display_name(&DisplayNameInput {
                win_class: "Progman",
                elements: &desktop_items,
                ..Default::default()
            }),
            "桌面·4项"
        );

        // Explicit AdapterOutput.display_name is sanitized and takes top priority
        let mut web_out = adapters::AdapterOutput::new("browser");
        web_out.display_name = Some("代码: DeployCard.tsx".to_string());
        assert_eq!(
            generate_refined_display_name(&DisplayNameInput {
                adapter_outputs: &[web_out],
                ..Default::default()
            }),
            "DeployCard.tsx"
        );

        // Terminal error stacktrace detection
        let term_proc = process::ProcessMetadata {
            exe_name: "WindowsTerminal.exe".into(),
            product_name: "Windows Terminal".into(),
            ..Default::default()
        };
        assert_eq!(
            generate_refined_display_name(&DisplayNameInput {
                proc_meta: &term_proc,
                text_excerpt: Some("thread 'main' panicked at src/lib.rs:42: Error"),
                ..Default::default()
            }),
            "Terminal·报错堆栈"
        );

        // Bridge for capsules emitted without explicit displayName meta (e.g. office_flow / solidworks_flow)
        let excel_cap = CapsulePayload {
            summary: CapsuleQuoteSummary {
                label: "①".into(),
                title: "① 表格: Sheet1!E3:E8 (6×1)".into(),
                detail: "Excel · 财报.xlsx".into(),
                body: "Sheet1!E3:E8".into(),
            },
            text: "[DSB-PICK #1 kind=office_excel_range]\nexcel_sheet: Sheet1\nexcel_address: E3:E8 (6 rows × 1 cols)\n[/DSB-PICK]".into(),
        };
        let enriched_meta = enrich_capsule_meta_with_display_name(&excel_cap, None);
        let payload = build_pick_captured_payload(&excel_cap, None, Some(&enriched_meta), Vec::new());
        assert_eq!(payload.display_name.as_deref(), Some("E3:E8"));

        // Sanitize explicit meta that accidentally passed a mechanical placeholder
        let bad_meta = serde_json::json!({ "displayName": "区域 #2" });
        let cleaned_meta = enrich_capsule_meta_with_display_name(&excel_cap, Some(&bad_meta));
        let cleaned_payload =
            build_pick_captured_payload(&excel_cap, None, Some(&cleaned_meta), Vec::new());
        assert_eq!(cleaned_payload.display_name.as_deref(), Some("E3:E8"));
    }

    #[test]
    fn cua_target_wiring_covers_tap_uia_tap_hitmap_and_adapter_override() {
        let win_rect = ScreenRect {
            x: 100,
            y: 80,
            w: 1440,
            h: 900,
        };
        let proc_meta = process::ProcessMetadata {
            pid: 5150,
            exe_name: "msedge.exe".into(),
            exe_path: r"C:\Program Files\Edge\msedge.exe".into(),
            product_name: "Microsoft Edge".into(),
            framework_guess: "Chromium".into(),
            ..Default::default()
        };
        let el = UiaElementInfo {
            name: "保存设置".into(),
            control_type: "Button".into(),
            control_type_id: ControlType::Button as i32,
            automation_id: "btn-save".into(),
            rect: ScreenRect {
                x: 260,
                y: 220,
                w: 120,
                h: 36,
            },
            ancestors: vec![
                r#"ToolBar(name="顶部操作栏", id="tb-top")"#.into(),
                r#"Window(name="Edge", id="")"#.into(),
            ],
            ..Default::default()
        };
        let mut adapter_out = adapters::AdapterOutput::new("browser");
        adapter_out.cua_hint = Some(CuaTargetHint {
            delivery_mode: "foreground".into(), // must remain locked to "background"
            pid: 0,
            hwnd: 0,
            window_rel_rect: empty_screen_rect(),
            window_rel_pt: (0, 0),
            control_type: "Button".into(),
            automation_id: "btn-save-override".into(),
            name: "保存".into(),
            menu_path: vec!["设置".into(), "常规".into()],
        });

        // 1. Tap (UIA) path with adapter override
        let mut tap_cap = build_capsule_payload(
            1,
            "tap",
            "系统设置 - Edge",
            "Chrome_WidgetWin_1",
            &proc_meta,
            Some(&el),
            &[],
            std::slice::from_ref(&adapter_out),
            &[],
            None,
            None,
        );
        let mut tap_meta = serde_json::json!({
            "displayName": "保存设置",
            "subtitle": tap_cap.summary.detail,
        });
        let tap_base =
            cua_bridge::build_cua_target_hint_from_element(5150, 0, &el, Some((320, 238)), Some(win_rect));
        let merged = attach_cua_target_to_capsule(
            &mut tap_cap,
            tap_base,
            std::slice::from_ref(&adapter_out),
            1.25,
            &mut tap_meta,
        );
        assert_eq!(merged.delivery_mode, "background");
        assert_eq!(merged.automation_id, "btn-save-override");
        assert_eq!(merged.menu_path, vec!["设置".to_string(), "常规".to_string()]);
        assert!(tap_cap.text.contains("[CUA-TARGET]"));
        assert!(tap_cap.text.contains("delivery_mode: background"));
        assert!(tap_cap.text.contains("automation_id: \"btn-save-override\""));
        assert!(tap_cap.text.ends_with("[/DSB-PICK]"));
        let tap_payload = build_pick_captured_payload(&tap_cap, None, Some(&tap_meta), Vec::new());
        assert_eq!(tap_payload.cua_ready, Some(true));

        // 2. Tap (Hitmap) path
        let shots = DualCapturePaths::default();
        let mut hm_cap = build_hitmap_capsule_payload(HitmapCapsuleInput {
            n: 2,
            badge: "②",
            app_label: "WPS Office",
            target_exe: "wps.exe",
            role: "Button",
            final_label: "导出PDF",
            child_class: "KToolButton",
            description: "",
            attr_title: "方案.docx",
            attr_class: "OpusApp",
            rect: ScreenRect {
                x: 200,
                y: 140,
                w: 44,
                h: 40,
            },
            grounding_lines: &[],
            screenshots: &shots,
        });
        let hm_base = cua_bridge::build_cua_target_hint_for_region(
            6200,
            0,
            ScreenRect {
                x: 200,
                y: 140,
                w: 44,
                h: 40,
            },
            Some((222, 160)),
            Some(win_rect),
            "Button",
            "导出PDF",
        );
        let mut hm_meta = serde_json::json!({ "exe": "wps.exe" });
        attach_cua_target_to_capsule(&mut hm_cap, hm_base, &[], 1.5, &mut hm_meta);
        assert!(hm_cap.text.contains("[CUA-TARGET]"));
        assert!(hm_cap.text.contains("delivery_mode: background"));
        assert!(hm_cap.text.contains("pid: 6200"));
        assert!(hm_cap.text.ends_with("[/DSB-PICK]"));
        let hm_payload = build_pick_captured_payload(&hm_cap, None, Some(&hm_meta), Vec::new());
        assert_eq!(hm_payload.cua_ready, Some(true));

        // 3. Conformal geometry classifier guard
        assert!(!is_conformal_geometry(&CapturedGeometry::Rect { rect: win_rect }));
        assert!(is_conformal_geometry(&CapturedGeometry::RotatedRect {
            cx: 50.0,
            cy: 50.0,
            w: 80.0,
            h: 40.0,
            angle_deg: 15.0
        }));
        assert!(is_conformal_geometry(&CapturedGeometry::Polyline {
            points: vec![(0.0, 0.0), (50.0, 20.0)],
            closed: false
        }));
        assert!(is_conformal_geometry(&CapturedGeometry::EdgeChain3D {
            chains: vec![],
            anchor: (10.0, 20.0)
        }));
        assert!(is_conformal_geometry(&CapturedGeometry::MultiNode {
            nodes: vec![el.rect]
        }));
    }

    #[test]
    fn padded_card_whitespace_wiring_locks_direct_and_ancestor_cards_without_hierarchy_stack() {
        let win_rect = ScreenRect {
            x: 0,
            y: 0,
            w: 1600,
            h: 1000,
        };
        let sig = uia_logic::CursorInteractivitySignal::default();

        // 1. Unnamed bounded Tailwind card with detected visual border -> locks directly
        let unnamed_card = UiaElementInfo {
            control_type: "Group".into(),
            rect: ScreenRect {
                x: 100,
                y: 120,
                w: 360,
                h: 220,
            },
            ..Default::default()
        };
        let mut probe_calls = 0usize;
        let (kind, anc_idx) = classify_hover_target_with_card_whitespace_probe(
            &unnamed_card,
            &[],
            (120, 140),
            win_rect,
            "Chrome_WidgetWin_1",
            sig,
            false,
            1.0,
            |_| {
                probe_calls += 1;
                true
            },
        );
        assert_eq!(kind, HoverTargetKind::Element);
        assert_eq!(anc_idx, None);
        assert_eq!(probe_calls, 1);

        // 2. Inner anonymous padding wrapper inside a named semantic card ancestor -> locks ancestor with 0 visual probes
        let inner_pad = UiaElementInfo {
            control_type: "Group".into(),
            rect: ScreenRect {
                x: 112,
                y: 132,
                w: 336,
                h: 196,
            },
            ..Default::default()
        };
        let semantic_card = UiaElementInfo {
            name: "定价方案卡片".into(),
            control_type: "Group".into(),
            rect: ScreenRect {
                x: 100,
                y: 120,
                w: 360,
                h: 220,
            },
            ..Default::default()
        };
        let mut semantic_probes = 0usize;
        let (kind2, anc_idx2) = classify_hover_target_with_card_whitespace_probe(
            &inner_pad,
            &[semantic_card],
            (120, 140),
            win_rect,
            "Chrome_WidgetWin_1",
            sig,
            false,
            1.0,
            |_| {
                semantic_probes += 1;
                true
            },
        );
        assert_eq!(kind2, HoverTargetKind::Element);
        assert_eq!(anc_idx2, Some(0));
        assert_eq!(semantic_probes, 0);

        // 3. Deeper foreground child under cursor -> yields (does NOT lock card, 0 visual probes)
        let mut fg_probes = 0usize;
        let (kind3, anc_idx3) = classify_hover_target_with_card_whitespace_probe(
            &unnamed_card,
            &[],
            (120, 140),
            win_rect,
            "Chrome_WidgetWin_1",
            sig,
            true,
            1.0,
            |_| {
                fg_probes += 1;
                true
            },
        );
        assert_eq!(kind3, HoverTargetKind::Background);
        assert_eq!(anc_idx3, None);
        assert_eq!(fg_probes, 0);

        // 4. Oversized full-window backdrop -> stays Background and never invokes visual probe
        let huge_backdrop = UiaElementInfo {
            control_type: "Pane".into(),
            rect: ScreenRect {
                x: 0,
                y: 0,
                w: 1500,
                h: 950,
            },
            ..Default::default()
        };
        let mut bg_probes = 0usize;
        let (kind4, anc_idx4) = classify_hover_target_with_card_whitespace_probe(
            &huge_backdrop,
            &[],
            (400, 400),
            win_rect,
            "Chrome_WidgetWin_1",
            sig,
            false,
            1.0,
            |_| {
                bg_probes += 1;
                true
            },
        );
        assert_eq!(kind4, HoverTargetKind::Background);
        assert_eq!(anc_idx4, None);
        assert_eq!(bg_probes, 0);

        // Conflict ruling invariant: hierarchy_depth / hierarchy_total remain None.
        let default_hov = HoverInspection::default();
        assert!(default_hov.hierarchy_depth.is_none());
        assert!(default_hov.hierarchy_total.is_none());
    }

    #[test]
    fn word_blank_page_hover_returns_background_with_dwell_allowed_and_exact_page_rect() {
        let page_rect = ScreenRect {
            x: 400,
            y: 200,
            w: 794,
            h: 1123,
        };
        let blank_page = word_com::WordPageProbeResult {
            prog_id: "Word.Application".into(),
            full_name: r"D:\docs\draft.docx".into(),
            doc_name: "draft.docx".into(),
            page_number: 4,
            page_count: 6,
            is_blank_page: true,
            page_text: String::new(),
            page_text_len: 0,
            inline_shapes_count: 0,
            shapes_count: 0,
            page_width_pt: 595.3,
            page_height_pt: 841.9,
            zoom_pct: 100.0,
            page_rect,
            display_name: "Word·第4页(空白页)".into(),
            geometry: CapturedGeometry::Rect { rect: page_rect },
            rect_method: "getpoint_single_dpi".into(),
        };
        let cursor = serde_json::json!({ "x": 620, "y": 540 });
        let (hov, micro) = resolve_word_hover_inspection(
            word_com::WordHoverLookup::Page(Box::new(blank_page)),
            9901,
            cursor.clone(),
            None,
        );
        assert!(hov.ok);
        assert_eq!(hov.kind, HoverTargetKind::Background);
        assert!(hov.dwell_allowed, "Word blank page hover MUST allow 1s dwell ring");
        assert_eq!(hov.target_key, "word-page:9901:4");
        assert_eq!(hov.rect, Some(page_rect));
        assert_eq!(hov.geometry, Some(CapturedGeometry::Rect { rect: page_rect }));
        assert_eq!(hov.label, "Word·第4页(空白页)");
        let saved = micro.flatten().expect("micro-state should be cached");

        // Subsequent brief `Loading` frame holds the valid Word page micro-state without blinking.
        let cursor2 = serde_json::json!({ "x": 625, "y": 545 });
        let (held, micro2) = resolve_word_hover_inspection(
            word_com::WordHoverLookup::Loading,
            9901,
            cursor2.clone(),
            Some(&saved),
        );
        assert!(held.ok);
        assert_eq!(held.kind, HoverTargetKind::Background);
        assert!(held.dwell_allowed);
        assert_eq!(held.rect, Some(page_rect));
        assert_eq!(held.cursor, cursor2);
        assert!(micro2.is_none());
    }

    #[test]
    fn ppt_loading_holds_micro_state_without_penetrating_to_coarse_uia_and_keeps_chrome_subband_symmetric() {
        let rotated = CapturedGeometry::RotatedRect {
            cx: 560.0,
            cy: 380.0,
            w: 240.0,
            h: 110.0,
            angle_deg: 15.0,
        };
        let hit_rect = ScreenRect {
            x: 440,
            y: 325,
            w: 240,
            h: 110,
        };
        let cursor1 = serde_json::json!({ "x": 560, "y": 380 });
        let hit_res = resolve_ppt_hover_inspection(
            ppt_com::PptHoverLookup::Hit(ppt_com::PptHoverHit {
                slide_index: 4,
                shape_id: 19,
                rect: hit_rect,
                geometry: rotated.clone(),
                label: "PPT·第4页 · 核心卡片".into(),
                display_name: "PPT·第4页".into(),
                target_key: "ppt:4:19".into(),
                is_background: false,
                table_cell: None,
            }),
            8801,
            cursor1,
            None,
        );
        let prev = match hit_res {
            PptHoverResolution::Return {
                inspection,
                store_micro_state,
            } => {
                assert!(inspection.ok);
                assert_eq!(inspection.kind, HoverTargetKind::Element);
                assert_eq!(inspection.geometry, Some(rotated.clone()));
                store_micro_state.map(|b| *b).expect("hit must populate micro-state")
            }
            other => panic!("expected Return, got {other:?}"),
        };

        // 1. Warm `Loading` MUST hold the previous micro-state and return directly (no UIA fallthrough!).
        let cursor2 = serde_json::json!({ "x": 565, "y": 384 });
        match resolve_ppt_hover_inspection(
            ppt_com::PptHoverLookup::Loading,
            8801,
            cursor2.clone(),
            Some(&prev),
        ) {
            PptHoverResolution::Return { inspection, .. } => {
                assert!(inspection.ok);
                assert_eq!(inspection.kind, HoverTargetKind::Element);
                assert_eq!(inspection.target_key, "ppt:4:19");
                assert_eq!(inspection.geometry, Some(rotated));
                assert_eq!(inspection.cursor, cursor2);
            }
            other => panic!("PPT Loading must NOT fall through to coarse UIA, got {other:?}"),
        }

        // 2. Cold `Loading` (no prior micro-state) STILL returns cleanly (None) rather than penetrating UIA.
        match resolve_ppt_hover_inspection(
            ppt_com::PptHoverLookup::Loading,
            8801,
            cursor2.clone(),
            None,
        ) {
            PptHoverResolution::Return { inspection, .. } => {
                assert!(!inspection.ok);
                assert_eq!(inspection.kind, HoverTargetKind::None);
            }
            other => panic!("cold PPT Loading must NOT penetrate to coarse UIA, got {other:?}"),
        }

        // 3. OutsideSlideChrome yields `slide_rect` for symmetric Hover/Tap `office_subband` derivation.
        let slide_rect = ScreenRect {
            x: 281,
            y: 219,
            w: 1221,
            h: 686,
        };
        let outside = resolve_ppt_hover_inspection(
            ppt_com::PptHoverLookup::OutsideSlideChrome {
                slide_rect: Some(slide_rect),
                slide_index: 4,
                notes_text: "演讲者备注".into(),
                thumbnail_slides: vec![4],
            },
            8801,
            cursor2,
            Some(&prev),
        );
        let returned_slide = match outside {
            PptHoverResolution::OutsideSlideChrome(rc) => rc,
            other => panic!("expected OutsideSlideChrome, got {other:?}"),
        };
        assert_eq!(returned_slide, Some(slide_rect));

        let fake_hit = office::OfficeCanvasHit {
            kind: OfficeAppKind::PowerPoint,
            root_hwnd: HWND::default(),
            pid: 8801,
            exe_name: "wpp.exe".into(),
            win_title: "方案.pptx - WPS 演示".into(),
            win_class: "WPPMain".into(),
            dpi_scale: 1.0,
            in_canvas: true,
            canvas_rect: Some(ScreenRect {
                x: 0,
                y: 150,
                w: 1543,
                h: 858,
            }),
            cef_rect: None,
        };
        let win_rect = ScreenRect {
            x: 0,
            y: 0,
            w: 1920,
            h: 1032,
        };
        let thumb_band =
            derive_symmetric_office_subband(Some(&fake_hit), win_rect, returned_slide, 120, 420)
                .expect("left thumbnail subband");
        assert_eq!(thumb_band.zone, office::OfficeChromeZone::LeftThumbnailStrip);
        let notes_band =
            derive_symmetric_office_subband(Some(&fake_hit), win_rect, returned_slide, 600, 950)
                .expect("bottom notes subband");
        assert_eq!(notes_band.zone, office::OfficeChromeZone::BottomNotesBar);
        let ribbon_band =
            derive_symmetric_office_subband(Some(&fake_hit), win_rect, returned_slide, 420, 110)
                .expect("top ribbon subband");
        assert_eq!(ribbon_band.zone, office::OfficeChromeZone::TopRibbon);
    }

    #[test]
    fn non_uia_hitmap_blocks_office_mdiclass_even_with_empty_persisted_ignore_list() {
        let mut prof = profile::default_unknown_profile("wps.exe");
        prof.semantic_adapter = Some("office".to_string());
        prof.ignore_canvas_classes.clear();

        assert!(should_block_non_uia_hitmap_on_child(&prof, "mdiClass", false));
        assert!(should_block_non_uia_hitmap_on_child(&prof, "paneClassDC", false));
        assert!(should_block_non_uia_hitmap_on_child(&prof, "_WwG", false));
        assert!(!should_block_non_uia_hitmap_on_child(&prof, "NetUIHWND", false));
        assert!(!should_block_non_uia_hitmap_on_child(&prof, "Chrome_RenderWidgetHostHWND", false));
        assert!(!should_block_non_uia_hitmap_on_child(&prof, "mdiClass", true));
    }

    #[test]
    fn non_uia_hitmap_blocks_chromium_render_surfaces_on_healthy_uia_first_ides_and_browsers() {
        let mut ag_prof = profile::default_unknown_profile("antigravity.exe");
        ag_prof.semantic_adapter = Some("ide".to_string());
        ag_prof.preferred_layers = vec![
            profile::GroundingLayer::Uia,
            profile::GroundingLayer::StaticVisualHitMap,
        ];
        assert!(should_block_non_uia_hitmap_on_child(&ag_prof, "Chrome_WidgetWin_1", false));
        assert!(should_block_non_uia_hitmap_on_child(&ag_prof, "Chrome_RenderWidgetHostHWND", false));
        assert!(!should_block_non_uia_hitmap_on_child(&ag_prof, "Chrome_WidgetWin_1", true));

        // If UIA was explicitly demoted away from first layer, visual hitmap remains available
        ag_prof.preferred_layers = vec![
            profile::GroundingLayer::StaticVisualHitMap,
            profile::GroundingLayer::Uia,
        ];
        assert!(!should_block_non_uia_hitmap_on_child(&ag_prof, "Chrome_RenderWidgetHostHWND", false));
    }

    #[test]
    fn visio_hover_maps_nodes_and_empty_canvas_while_allowing_ribbon_fallthrough() {
        let node_rect = ScreenRect {
            x: 320,
            y: 260,
            w: 160,
            h: 72,
        };
        let cursor = serde_json::json!({ "x": 400, "y": 296 });
        let hit = visio_com::VisioHoverLookup::Hit(visio_com::VisioHoverHit {
            shape_id: 7,
            shape_name: "Process.7".into(),
            master_name: "Process".into(),
            text: "审批节点".into(),
            is_connector: false,
            rect: node_rect,
            geometry: CapturedGeometry::Rect { rect: node_rect },
            label: "审批节点 · Process".into(),
            display_name: "Visio·审批节点".into(),
            target_key: "visio:101:1:7".into(),
            page_name: "主流程".into(),
            page_index: 1,
        });
        match resolve_visio_hover_inspection(hit, 101, true, cursor.clone(), None) {
            VisioHoverResolution::Return { inspection, .. } => {
                assert!(inspection.ok);
                assert_eq!(inspection.kind, HoverTargetKind::Element);
                assert_eq!(inspection.rect, Some(node_rect));
                assert!(!inspection.dwell_allowed);
            }
            other => panic!("expected Visio node Return, got {other:?}"),
        }

        let empty = visio_com::VisioHoverLookup::InsideCanvasEmpty {
            page_name: "主流程".into(),
            page_index: 1,
            viewport_rect: ScreenRect {
                x: 200,
                y: 160,
                w: 1200,
                h: 760,
            },
        };
        match resolve_visio_hover_inspection(empty, 101, true, cursor.clone(), None) {
            VisioHoverResolution::Return { inspection, .. } => {
                assert!(inspection.ok);
                assert_eq!(inspection.kind, HoverTargetKind::Background);
                assert!(inspection.dwell_allowed);
                assert_eq!(inspection.label, "Visio·主流程");
            }
            other => panic!("expected Visio empty canvas Background, got {other:?}"),
        }

        assert!(matches!(
            resolve_visio_hover_inspection(
                visio_com::VisioHoverLookup::OutsideCanvas,
                101,
                false,
                cursor,
                None
            ),
            VisioHoverResolution::FallthroughToUia
        ));
    }

    #[test]
    fn picked_hitmap_runs_deep_adapters_for_blender_photoshop_autocad_with_zero_uia_on_blender() {
        let broker = std::sync::Arc::new(crate::broker::BrokerClient::new());
        let win_rect = ScreenRect {
            x: 0,
            y: 0,
            w: 1920,
            h: 1080,
        };
        let btn_rect = ScreenRect {
            x: 120,
            y: 80,
            w: 44,
            h: 36,
        };
        let shots = DualCapturePaths::default();

        // 1. Blender Hit-Map hit: runs non-UIA `wave_b::try_engine_adapter` (zero UIA even if label
        //    mentions "Terminal"), attaches `.blend` context, and computes refined `displayName`.
        let blender_meta = process::ProcessMetadata {
            pid: 4100,
            exe_name: "blender.exe".into(),
            exe_path: r"C:\Program Files\Blender Foundation\Blender 4.2\blender.exe".into(),
            product_name: "Blender".into(),
            cmdline: r#""C:\Program Files\Blender Foundation\Blender 4.2\blender.exe" "D:\Scenes\robot.blend""#
                .into(),
            ..Default::default()
        };
        let blender_el =
            build_hitmap_synthetic_element("Button", "Terminal", "GHOST_WindowClass", "", btn_rect);
        let blender_outs = collect_hitmap_deep_adapter_outputs(
            0,
            "Blender [D:\\Scenes\\robot.blend]",
            "GHOST_WindowClass",
            &blender_meta,
            &blender_el,
            (142, 98),
            broker.clone(),
            1500,
        );
        assert!(
            blender_outs.iter().any(|o| o.adapter == "engine"),
            "picked_hitmap on blender.exe must collect wave_b engine output"
        );
        assert!(
            blender_outs.iter().all(|o| o.adapter != "terminal"),
            "picked_hitmap on blender.exe must remain strictly zero-UIA (never run terminal adapter)"
        );

        let (hm_cap_unnamed, hm_meta_unnamed) = build_hitmap_capsule_with_adapters(
            HitmapCapsuleInput {
                n: 1,
                badge: "①",
                app_label: "Blender",
                target_exe: "blender.exe",
                role: "Button",
                final_label: "图标按钮",
                child_class: "GHOST_WindowClass",
                description: "",
                attr_title: "Blender [D:\\Scenes\\robot.blend]",
                attr_class: "GHOST_WindowClass",
                rect: btn_rect,
                grounding_lines: &[],
                screenshots: &shots,
            },
            &blender_meta,
            4100,
            0,
            win_rect,
            (142, 98),
            1.0,
            &blender_outs,
        );
        assert!(hm_cap_unnamed.text.contains("adapter[engine]:"));
        assert!(hm_cap_unnamed
            .text
            .contains(r"blender_file: D:\Scenes\robot.blend"));
        assert!(hm_cap_unnamed.text.contains("[CUA-TARGET]"));
        assert_eq!(hm_meta_unnamed["displayName"], "robot.blend");
        assert_eq!(hm_meta_unnamed["cuaReady"], true);

        // Named button on Blender preserves button name while embedding `.blend` in subtitle & body.
        let (hm_cap_named, hm_meta_named) = build_hitmap_capsule_with_adapters(
            HitmapCapsuleInput {
                n: 2,
                badge: "②",
                app_label: "Blender",
                target_exe: "blender.exe",
                role: "Button",
                final_label: "渲染视图",
                child_class: "GHOST_WindowClass",
                description: "",
                attr_title: "Blender [D:\\Scenes\\robot.blend]",
                attr_class: "GHOST_WindowClass",
                rect: btn_rect,
                grounding_lines: &[],
                screenshots: &shots,
            },
            &blender_meta,
            4100,
            0,
            win_rect,
            (142, 98),
            1.0,
            &blender_outs,
        );
        assert_eq!(hm_meta_named["displayName"], "渲染视图");
        assert!(hm_cap_named.summary.detail.contains("robot.blend"));

        // 2. Photoshop Hit-Map hit attaches `.psd` context and `displayName`.
        let ps_meta = process::ProcessMetadata {
            pid: 4200,
            exe_name: "photoshop.exe".into(),
            product_name: "Adobe Photoshop".into(),
            cmdline: r#""C:\Program Files\Adobe\Photoshop\Photoshop.exe" "D:\Design\ui.psd""#.into(),
            ..Default::default()
        };
        let ps_el = build_hitmap_synthetic_element("Button", "图标按钮", "OWL.Dock", "", btn_rect);
        let ps_outs = collect_hitmap_deep_adapter_outputs(
            0,
            "ui.psd @ 100% (RGB/8) - Adobe Photoshop",
            "Photoshop",
            &ps_meta,
            &ps_el,
            (142, 98),
            broker.clone(),
            1500,
        );
        let (ps_cap, ps_meta_json) = build_hitmap_capsule_with_adapters(
            HitmapCapsuleInput {
                n: 3,
                badge: "③",
                app_label: "Adobe Photoshop",
                target_exe: "photoshop.exe",
                role: "Button",
                final_label: "图标按钮",
                child_class: "OWL.Dock",
                description: "",
                attr_title: "ui.psd @ 100% (RGB/8) - Adobe Photoshop",
                attr_class: "Photoshop",
                rect: btn_rect,
                grounding_lines: &[],
                screenshots: &shots,
            },
            &ps_meta,
            4200,
            0,
            win_rect,
            (142, 98),
            1.0,
            &ps_outs,
        );
        assert!(ps_cap.text.contains("adapter[devtools]:"));
        assert!(ps_cap.text.contains(r"photoshop_file: D:\Design\ui.psd"));
        assert_eq!(ps_meta_json["displayName"], "ui.psd");

        // 3. AutoCAD Hit-Map hit attaches `.dwg` context via `autocad_com` exactly once.
        let acad_meta = process::ProcessMetadata {
            pid: 4300,
            exe_name: "acad.exe".into(),
            product_name: "AutoCAD".into(),
            cmdline: r#""C:\Program Files\Autodesk\AutoCAD 2024\acad.exe" "D:\CAD\plan.dwg""#.into(),
            ..Default::default()
        };
        let acad_el = build_hitmap_synthetic_element("Button", "直线", "Afx:ToolBar", "", btn_rect);
        let acad_outs = collect_hitmap_deep_adapter_outputs(
            0,
            "Autodesk AutoCAD 2024 - [D:\\CAD\\plan.dwg]",
            "AfxMDIFrame140u",
            &acad_meta,
            &acad_el,
            (142, 98),
            broker,
            3500,
        );
        assert_eq!(
            acad_outs
                .iter()
                .filter(|o| o.adapter == "autocad" || o.adapter == "cad")
                .count(),
            1
        );
        let (acad_cap, acad_meta_json) = build_hitmap_capsule_with_adapters(
            HitmapCapsuleInput {
                n: 4,
                badge: "④",
                app_label: "AutoCAD",
                target_exe: "acad.exe",
                role: "Button",
                final_label: "直线",
                child_class: "Afx:ToolBar",
                description: "",
                attr_title: "Autodesk AutoCAD 2024 - [D:\\CAD\\plan.dwg]",
                attr_class: "AfxMDIFrame140u",
                rect: btn_rect,
                grounding_lines: &[],
                screenshots: &shots,
            },
            &acad_meta,
            4300,
            0,
            win_rect,
            (142, 98),
            1.0,
            &acad_outs,
        );
        assert!(acad_cap.text.contains("adapter[autocad]:"));
        assert!(acad_cap.text.contains(r"autocad_dwg_path: D:\CAD\plan.dwg"));
        assert_eq!(acad_meta_json["displayName"], "AutoCAD·plan.dwg");
    }

    #[test]
    fn autocad_hover_resolver_maps_polyline_suppresses_empty_canvas_dwell_and_clears_cache() {
        let line_rect = ScreenRect {
            x: 200,
            y: 300,
            w: 180,
            h: 4,
        };
        let poly = CapturedGeometry::Polyline {
            points: vec![(200.0, 302.0), (380.0, 302.0)],
            closed: false,
        };
        let cursor1 = serde_json::json!({ "x": 290, "y": 302 });
        let hit = autocad_com::AutoCadHoverLookup::Hit(autocad_com::AutoCadHoverHit {
            handle: "2A1".into(),
            object_name: "AcDbLine".into(),
            kind_zh: "直线".into(),
            layer: "墙体层".into(),
            color_desc: "ByLayer".into(),
            rect: line_rect,
            geometry: poly.clone(),
            label: "墙体层 · 直线".into(),
            display_name: "AutoCAD·墙体层 直线".into(),
            target_key: "autocad:555:2A1".into(),
            world_point: [1200.0, 450.0, 0.0],
        });
        let cached = match resolve_autocad_hover_inspection(hit, true, cursor1, None) {
            AutoCadHoverResolution::Return {
                inspection,
                micro_update,
            } => {
                assert!(inspection.ok);
                assert_eq!(inspection.kind, HoverTargetKind::Element);
                assert!(!inspection.dwell_allowed);
                assert_eq!(inspection.geometry, Some(poly.clone()));
                assert_eq!(inspection.label, "墙体层 · 直线");
                micro_update
                    .flatten()
                    .map(|b| *b)
                    .expect("hit must store micro-state")
            }
            other => panic!("expected AutoCAD Hit Return, got {other:?}"),
        };

        // Brief Loading inside canvas holds previous valid entity micro-state without blinking.
        let cursor2 = serde_json::json!({ "x": 292, "y": 303 });
        match resolve_autocad_hover_inspection(
            autocad_com::AutoCadHoverLookup::Loading,
            true,
            cursor2.clone(),
            Some(&cached),
        ) {
            AutoCadHoverResolution::Return {
                inspection,
                micro_update,
            } => {
                assert!(inspection.ok);
                assert_eq!(inspection.target_key, "autocad:555:2A1");
                assert_eq!(inspection.geometry, Some(poly));
                assert_eq!(inspection.cursor, cursor2);
                assert!(micro_update.is_none());
            }
            other => panic!("AutoCAD canvas Loading must hold micro-state, got {other:?}"),
        }

        // Empty AutoCAD canvas MUST return None with dwell_allowed=false and clear micro-state.
        let empty = autocad_com::AutoCadHoverLookup::InsideCanvasEmpty {
            doc_name: "plan.dwg".into(),
            layout_name: "Model".into(),
            viewport_rect: ScreenRect {
                x: 0,
                y: 120,
                w: 1600,
                h: 880,
            },
            world_point: [0.0, 0.0, 0.0],
        };
        match resolve_autocad_hover_inspection(empty, true, cursor2.clone(), Some(&cached)) {
            AutoCadHoverResolution::Return {
                inspection,
                micro_update,
            } => {
                assert!(!inspection.ok);
                assert_eq!(inspection.kind, HoverTargetKind::None);
                assert!(!inspection.dwell_allowed);
                assert!(matches!(micro_update, Some(None)));
            }
            other => panic!("AutoCAD empty canvas must return quiet None, got {other:?}"),
        }

        // OutsideCanvas / Unavailable fall through cleanly to Hit-Map (toolbars/ribbons).
        assert!(matches!(
            resolve_autocad_hover_inspection(
                autocad_com::AutoCadHoverLookup::OutsideCanvas,
                false,
                cursor2,
                None
            ),
            AutoCadHoverResolution::FallthroughToHitmap
        ));

        // Unified invalidation entrypoint clears AutoCAD micro-state alongside Office/Visio.
        write_micro_state(&AUTOCAD_HOVER_MICRO_STATE, 555, Some(cached));
        assert!(read_fresh_micro_state(&AUTOCAD_HOVER_MICRO_STATE, 555).is_some());
        invalidate_office_and_visio_hover_caches();
        assert!(read_fresh_micro_state(&AUTOCAD_HOVER_MICRO_STATE, 555).is_none());
    }

    #[test]
    fn overlay_pick_id_and_owner_window_helpers_work_across_apps() {
        let id1 = next_pick_capsule_id(1);
        let id2 = next_pick_capsule_id(1);
        assert_ne!(id1, id2, "pick capsule IDs must be strictly unique even when n resets");
        assert!(id1.starts_with("atp-pick-"));

        let enriched = enrich_picked_event_payload(
            serde_json::json!({ "n": 2, "mode": "sw_edge_chain" }),
            &id1,
            0x1234,
            777,
            999,
        );
        assert_eq!(enriched["id"], id1);
        assert_eq!(enriched["ownerHwnd"], 0x1234);
        assert_eq!(enriched["ownerPid"], 777);
        assert_eq!(enriched["ownerIsOwnApp"], false);

        let own_enriched =
            enrich_picked_event_payload(serde_json::json!({ "n": 3 }), &id2, 0x5678, 999, 999);
        assert_eq!(own_enriched["ownerIsOwnApp"], true);

        let full_rc = ScreenRect {
            x: 0,
            y: 0,
            w: 1920,
            h: 1080,
        };
        assert_eq!(
            classify_overlay_window_owner(100, 999, 999, "Win32", "ATP", full_rc, false, None, Some((1001, 777))),
            OverlayWindowOwner::OwnApp
        );
        assert_eq!(
            classify_overlay_window_owner(
                200,
                444,
                999,
                "Shell_TrayWnd",
                "",
                full_rc,
                false,
                None,
                Some((1001, 777))
            ),
            OverlayWindowOwner::Neutral
        );
        // Same-PID popup dropdown/menu stays Neutral (even with has_owner=false for #32768 menus)
        // so parent app highlights remain visible when dropdown menus open.
        assert_eq!(
            classify_overlay_window_owner(
                300,
                777,
                999,
                "#32768",
                "",
                ScreenRect {
                    x: 100,
                    y: 100,
                    w: 180,
                    h: 240,
                },
                false,
                None,
                Some((1001, 777)),
            ),
            OverlayWindowOwner::Neutral
        );
        // Switching to a different external app returns External with its root owner HWND.
        assert_eq!(
            classify_overlay_window_owner(
                2002,
                888,
                999,
                "Chrome_WidgetWin_1",
                "Antigravity",
                full_rc,
                false,
                None,
                Some((1001, 777)),
            ),
            OverlayWindowOwner::External {
                owner_hwnd: 2002,
                owner_pid: 888,
            }
        );
    }

    #[test]
    fn hollow_non_interactive_pane_msaa_refinement_guard_protects_cards_browsers_and_populated_panes() {
        let explorer_prof = profile::get_effective_profile("explorer.exe");
        let browser_prof = profile::get_effective_profile("msedge.exe");
        let pane_rc = ScreenRect { x: 2165, y: 1380, w: 395, h: 60 };
        let hollow_pane = UiaElementInfo {
            name: "11：24中2026/12/12".into(),
            control_type: "Pane".into(),
            class_name: "TrayNotifyWnd".into(),
            rect: pane_rc,
            ..Default::default()
        };

        // Allowed for hollow non-interactive explorer Pane
        assert!(should_refine_hollow_pane_via_msaa(
            &hollow_pane,
            true,
            &explorer_prof,
            "TrayNotifyWnd",
        ));

        // Allowed for hollow non-interactive explorer Pane even when Win32 reports focusable=true
        let focusable_hollow_pane = UiaElementInfo {
            affordance: Some(UiaAffordance {
                enabled: true,
                focusable: true,
                offscreen: false,
                patterns: vec![],
                state_summary: String::new(),
                default_action: String::new(),
                shortcut: String::new(),
                runtime_id: vec![42, 66268],
            }),
            ..hollow_pane.clone()
        };
        assert!(should_refine_hollow_pane_via_msaa(
            &focusable_hollow_pane,
            true,
            &explorer_prof,
            "TrayNotifyWnd",
        ));

        // Never touches populated containers (is_hollow_container=false)
        assert!(!should_refine_hollow_pane_via_msaa(
            &hollow_pane,
            false,
            &explorer_prof,
            "TrayNotifyWnd",
        ));

        // Never touches interactive buttons/controls or Group/Custom cards
        let interactive_pane = UiaElementInfo {
            legacy_default_action: "按".into(),
            ..hollow_pane.clone()
        };
        assert!(!should_refine_hollow_pane_via_msaa(
            &interactive_pane,
            true,
            &explorer_prof,
            "TrayNotifyWnd",
        ));
        let group_card = UiaElementInfo {
            control_type: "Group".into(),
            ..hollow_pane.clone()
        };
        assert!(!should_refine_hollow_pane_via_msaa(
            &group_card,
            true,
            &explorer_prof,
            "Card",
        ));

        // Never touches Chromium/Electron/browser render children
        assert!(!should_refine_hollow_pane_via_msaa(
            &hollow_pane,
            true,
            &browser_prof,
            "Chrome_RenderWidgetHostHWND",
        ));

        // Area guard: rejects giant full-pane match and tiny 8x8 noise, accepts real 40x60 button
        assert!(should_replace_hollow_pane_with_msaa_entry(
            pane_rc,
            ScreenRect { x: 2204, y: 1380, w: 40, h: 60 },
        ));
        assert!(!should_replace_hollow_pane_with_msaa_entry(pane_rc, pane_rc));
        assert!(!should_replace_hollow_pane_with_msaa_entry(
            pane_rc,
            ScreenRect { x: 2204, y: 1380, w: 8, h: 8 },
        ));
    }
}
