//! Deep Inspection Primitives shared by the Shake-to-Wake Dose Engine:
//! - Revealed organic photo cutouts (`photo_object`) & expanded submenu items (`menu_item`)
//! - Deep UIA sibling/descendant sampling & paragraph coalescing (`Dose 1` on modern UIA apps)
//! - Safe multi-level popup drawer crawler (`Dose 2`, max depth 4, Esc/release instant abort,
//!   with `hooks::set_suppress_synthetic_esc` guard so synthetic Esc NEVER exits Selection Mode!)

use crate::captures::ScreenRect;
use crate::pick::hitmap::{HitMapEntry, HitMapSource};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;

/// True geometric overlap deduplication.
pub fn rects_overlap_significantly(a: ScreenRect, b: ScreenRect) -> bool {
    let ix0 = a.x.max(b.x);
    let iy0 = a.y.max(b.y);
    let ix1 = (a.x + a.w).min(b.x + b.w);
    let iy1 = (a.y + a.h).min(b.y + b.h);
    let iw = (ix1 - ix0).max(0) as i64;
    let ih = (iy1 - iy0).max(0) as i64;
    if iw == 0 || ih == 0 {
        return false;
    }
    let inter = iw * ih;
    let area_a = ((a.w.max(1) as i64) * (a.h.max(1) as i64)).max(1);
    let area_b = ((b.w.max(1) as i64) * (b.h.max(1) as i64)).max(1);
    let min_area = area_a.min(area_b);
    if inter * 100 >= min_area * 38 {
        return true;
    }
    let acx = a.x + a.w / 2;
    let acy = a.y + a.h / 2;
    let bcx = b.x + b.w / 2;
    let bcy = b.y + b.h / 2;
    (acx - bcx).abs() <= 10 && (acy - bcy).abs() <= 10
}

#[derive(Debug, Clone)]
pub struct RevealedEntry {
    pub key: String,
    pub rect: ScreenRect,
    pub role: String,
    pub label: String,
    pub semantic_kind: String, // "photo_object" | "menu_item" | "ui_vlm_fixed"
    pub polygon: Option<Vec<(i32, i32)>>,
}

#[derive(Default)]
struct RevealSessionState {
    active: bool,
    revealed: Vec<RevealedEntry>,
}

struct RevealController {
    state: Mutex<RevealSessionState>,
    abort_flag: Arc<AtomicBool>,
}

static CONTROLLER: OnceLock<RevealController> = OnceLock::new();

fn ctrl() -> &'static RevealController {
    CONTROLLER.get_or_init(|| RevealController {
        state: Mutex::new(RevealSessionState::default()),
        abort_flag: Arc::new(AtomicBool::new(false)),
    })
}

/// Ray-casting point-in-polygon test so hovering/clicking an organic photo cutout hits exact silhouettes.
pub fn point_in_polygon(px: i32, py: i32, poly: &[(i32, i32)]) -> bool {
    if poly.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let (xi, yi) = (poly[i].0 as f64, poly[i].1 as f64);
        let (xj, yj) = (poly[j].0 as f64, poly[j].1 as f64);
        let intersect = ((yi > py as f64) != (yj > py as f64))
            && ((px as f64) < (xj - xi) * (py as f64 - yi) / ((yj - yi) + 1e-9) + xi);
        if intersect {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Returns the best matching Dose-2 revealed item (organic photo polygon, expanded submenu item,
/// or VLM-corrected control) at screen pixel `(x, y)` during an active Selection Mode session.
pub fn find_revealed_item_at(x: i32, y: i32) -> Option<RevealedEntry> {
    let st = ctrl().state.lock().ok()?;
    if !st.active || st.revealed.is_empty() {
        return None;
    }
    // 1. Exact organic polygon hit (SAM 2.1 natural photo cutouts)
    let mut best_poly: Option<(i64, RevealedEntry)> = None;
    for item in &st.revealed {
        if let Some(poly) = item.polygon.as_deref() {
            if point_in_polygon(x, y, poly) {
                let area = (item.rect.w.max(1) as i64) * (item.rect.h.max(1) as i64);
                if best_poly.as_ref().is_none_or(|(a, _)| area < *a) {
                    best_poly = Some((area, item.clone()));
                }
            }
        }
    }
    if let Some((_, hit)) = best_poly {
        return Some(hit);
    }
    // 2. Expanded submenu items (`menu_item`) or VLM-corrected controls (`ui_vlm_fixed`)
    let mut best_box: Option<(i64, RevealedEntry)> = None;
    for item in &st.revealed {
        if matches!(item.semantic_kind.as_str(), "menu_item" | "ui_vlm_fixed")
            && x >= item.rect.x
            && x <= item.rect.x + item.rect.w
            && y >= item.rect.y
            && y <= item.rect.y + item.rect.h
        {
            let area = (item.rect.w.max(1) as i64) * (item.rect.h.max(1) as i64);
            if best_box.as_ref().is_none_or(|(a, _)| area < *a) {
                best_box = Some((area, item.clone()));
            }
        }
    }
    best_box.map(|(_, h)| h)
}

pub fn is_abort_flagged() -> bool {
    ctrl().abort_flag.load(Ordering::Acquire)
}

pub fn trigger_abort() {
    ctrl().abort_flag.store(true, Ordering::Release);
}

pub fn reset_abort_flag() {
    ctrl().abort_flag.store(false, Ordering::Release);
}

fn emit_overlay(app: &AppHandle, event: &str, payload: serde_json::Value) {
    if let Some(ov) = app.get_webview_window("overlay") {
        let _ = ov.emit(event, payload);
    }
}

/// Clears Dose 2 revealed photo cutouts & menu items (e.g. after mouse wheel scroll).
pub fn clear_revealed_cutouts(app: &AppHandle) {
    let had_any = if let Ok(mut st) = ctrl().state.lock() {
        let had = !st.revealed.is_empty();
        st.revealed.clear();
        st.active = false;
        had
    } else {
        false
    };
    if had_any {
        emit_overlay(app, "pen:scan_clear", serde_json::json!({}));
    }
}

/// Immediately aborts any in-flight drawer crawl and clears revealed session items on `PenEnd`.
pub fn on_selection_session_end() {
    let c = ctrl();
    c.abort_flag.store(true, Ordering::Release);
    if let Ok(mut st) = c.state.lock() {
        st.active = false;
        st.revealed.clear();
    }
}

// =============================================================================
// Deep UIA Sibling/Descendant Sampling & Paragraph Coalescing (Dose 1)
// =============================================================================

fn union_rect(a: ScreenRect, b: ScreenRect) -> ScreenRect {
    let x0 = a.x.min(b.x);
    let y0 = a.y.min(b.y);
    let x1 = (a.x + a.w).max(b.x + b.w);
    let y1 = (a.y + a.h).max(b.y + b.h);
    ScreenRect {
        x: x0,
        y: y0,
        w: (x1 - x0).max(0),
        h: (y1 - y0).max(0),
    }
}

pub fn should_merge_text_paragraph_rects(a: ScreenRect, b: ScreenRect) -> bool {
    let (top, bot) = if a.y <= b.y { (a, b) } else { (b, a) };
    let u = union_rect(top, bot);
    if u.h > 320 || u.w > 1280 {
        return false;
    }
    let top_cy = top.y + top.h / 2;
    let bot_cy = bot.y + bot.h / 2;
    let max_h = top.h.max(bot.h).max(16);
    if (top.y - bot.y).abs() <= 8 && (top_cy - bot_cy).abs() <= max_h / 2 {
        let (left, right) = if top.x <= bot.x { (top, bot) } else { (bot, top) };
        let hgap = right.x - (left.x + left.w);
        if (-8..=24).contains(&hgap) {
            return true;
        }
    }
    let vgap = bot.y - (top.y + top.h);
    if !(-2..=7).contains(&vgap) || top.w.max(bot.w) < 200 {
        return false;
    }
    let left_aligned = (top.x - bot.x).abs() <= 18;
    let ov_x0 = top.x.max(bot.x);
    let ov_x1 = (top.x + top.w).min(bot.x + bot.w);
    let ov_w = (ov_x1 - ov_x0).max(0);
    let min_w = top.w.min(bot.w).max(1);
    left_aligned && ov_w * 100 >= min_w * 55
}

pub fn coalesce_text_paragraphs(mut entries: Vec<HitMapEntry>) -> Vec<HitMapEntry> {
    if entries.len() <= 1 {
        return entries;
    }
    let mut non_text: Vec<HitMapEntry> = Vec::new();
    let mut text_items: Vec<HitMapEntry> = Vec::new();
    for e in entries.drain(..) {
        if e.role == "Text" {
            text_items.push(e);
        } else {
            non_text.push(e);
        }
    }
    if text_items.len() <= 1 {
        non_text.extend(text_items);
        return non_text;
    }

    crate::pick::types::sort_by_reading_row_band(&mut text_items, |it| it.rect, 6, 14, 12);

    let mut merged: Vec<HitMapEntry> = Vec::new();
    for item in text_items {
        if let Some(target) = merged
            .iter_mut()
            .find(|ex| should_merge_text_paragraph_rects(ex.rect, item.rect))
        {
            target.rect = union_rect(target.rect, item.rect);
            if !item.label.trim().is_empty() {
                if target.label.trim().is_empty() {
                    target.label = item.label;
                } else if !target.label.contains(item.label.trim()) {
                    target.label.push(' ');
                    target.label.push_str(item.label.trim());
                }
            }
        } else {
            merged.push(item);
        }
    }
    let mut changed = true;
    while changed {
        changed = false;
        let mut i = 0;
        while i < merged.len() {
            let mut j = i + 1;
            while j < merged.len() {
                if should_merge_text_paragraph_rects(merged[i].rect, merged[j].rect) {
                    let other = merged.remove(j);
                    merged[i].rect = union_rect(merged[i].rect, other.rect);
                    changed = true;
                } else {
                    j += 1;
                }
            }
            i += 1;
        }
    }
    non_text.extend(merged);
    non_text
}

fn resolve_brush_uia_pid(target_pid: u32, root_hwnd: HWND) -> u32 {
    if target_pid != 0 {
        return target_pid;
    }
    if root_hwnd.0.is_null() {
        return 0;
    }
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(root_hwnd, Some(&mut pid));
    }
    pid
}

fn should_allow_brush_uia<F: Fn(u32) -> bool>(pid: u32, is_forbidden: F) -> bool {
    pid != 0 && !is_forbidden(pid)
}

/// Dose 1 Deep UIA sampler: probes a dense halo around `(x, y)` via the timeout-guarded
/// `uia_fast` (`IUIAutomation6`) channel plus bounded sibling sweep (NEVER called on SolidWorks
/// or any `UiaPolicy::Forbidden` app!).
pub fn sample_deep_uia_around_point(
    root_hwnd: HWND,
    target_pid: u32,
    win_rect: ScreenRect,
    win_class: &str,
    x: i32,
    y: i32,
) -> Vec<HitMapEntry> {
    let effective_pid = resolve_brush_uia_pid(target_pid, root_hwnd);
    if !should_allow_brush_uia(effective_pid, crate::pick::uia_fast::is_uia_forbidden_for_pid) {
        return Vec::new();
    }

    let mut raw_uia: Vec<crate::pick::UiaElementInfo> = Vec::new();
    let offsets = [
        (0, 0),
        (-36, 0),
        (36, 0),
        (0, -28),
        (0, 28),
        (-48, -28),
        (48, 28),
    ];
    for (dx, dy) in offsets {
        if is_abort_flagged() {
            break;
        }
        let info = match crate::pick::uia_fast::inspect_point_cached_outcome(
            crate::pick::uia_fast::UiaBudget::Hover,
            root_hwnd,
            effective_pid,
            x + dx,
            y + dy,
            false,
        ) {
            crate::pick::uia_fast::FastUiaOutcome::Hit(info) => info,
            crate::pick::uia_fast::FastUiaOutcome::EmptyOrFiltered => continue,
            crate::pick::uia_fast::FastUiaOutcome::SessionUnavailable => break,
        };
        if crate::pick::classify_hover_target(&info, win_rect, win_class)
            != crate::pick::HoverTargetKind::Element
        {
            continue;
        }
        if (12..=1280).contains(&info.rect.w)
            && (12..=360).contains(&info.rect.h)
            && !raw_uia
                .iter()
                .any(|e| e.rect == info.rect && e.control_type == info.control_type)
        {
            raw_uia.push(info);
        }
    }

    // Collect immediate siblings in a 192x192 neighborhood via timeout-guarded IUIAutomation6
    if !is_abort_flagged() {
        if let Some(budgeted) =
            crate::pick::blue_selection::create_budgeted_uia(crate::pick::uia_fast::UiaBudget::Hover)
        {
            if let Ok(walker) = budgeted.auto.get_control_view_walker() {
                let bounds = ScreenRect {
                    x: x - 96,
                    y: y - 96,
                    w: 192,
                    h: 192,
                };
                collect_uia_nearby_siblings(
                    &budgeted.auto,
                    &walker,
                    root_hwnd,
                    effective_pid,
                    win_rect,
                    win_class,
                    (x, y),
                    bounds,
                    &mut raw_uia,
                );
            }
        }
    }

    let coalesced = crate::pick::coalesce_inline_text_runs(raw_uia);
    let entries: Vec<HitMapEntry> = coalesced
        .into_iter()
        .map(|info| {
            let label = crate::pick::resolve_primary_element_label(&info).unwrap_or_default();
            let is_top_menu_item =
                info.control_type == "MenuItem" && (info.rect.y - win_rect.y).abs() <= 60;
            let is_expandable = is_top_menu_item
                || matches!(info.control_type.as_str(), "SplitButton" | "ComboBox");
            let trigger_pt = if is_expandable {
                Some((info.rect.x + info.rect.w / 2, info.rect.y + info.rect.h / 2))
            } else {
                None
            };
            HitMapEntry {
                rect: info.rect,
                label,
                description: info.help_text,
                role: info.control_type,
                source: HitMapSource::MsaaSnapshot,
                is_expandable,
                trigger_pt,
                default_action: info.legacy_default_action,
            }
        })
        .collect();
    coalesce_text_paragraphs(entries)
}

#[allow(clippy::too_many_arguments)]
fn collect_uia_nearby_siblings(
    auto: &uiautomation::UIAutomation,
    walker: &uiautomation::UITreeWalker,
    root_hwnd: HWND,
    target_pid: u32,
    win_rect: ScreenRect,
    win_class: &str,
    anchor: (i32, i32),
    bounds: ScreenRect,
    out: &mut Vec<crate::pick::UiaElementInfo>,
) {
    let Some((anchor_el, _)) = crate::pick::inspect_uia_element_with_node_at(
        auto, walker, root_hwnd, target_pid, anchor.0, anchor.1,
    ) else {
        return;
    };
    let Ok(parent) = walker.get_parent(&anchor_el) else {
        return;
    };
    let container = walker.get_parent(&parent).unwrap_or(parent);
    let mut stack = vec![(container, 0u8)];
    let mut visited = 0usize;
    let deadline = Instant::now() + Duration::from_millis(140);

    while let Some((node, depth)) = stack.pop() {
        if visited >= 140 || Instant::now() >= deadline || is_abort_flagged() {
            break;
        }
        let mut child = walker.get_first_child(&node).ok();
        while let Some(c) = child {
            visited += 1;
            if visited >= 140 || Instant::now() >= deadline || is_abort_flagged() {
                break;
            }
            if let Ok(br) = c.get_bounding_rectangle() {
                let r = ScreenRect {
                    x: br.get_left(),
                    y: br.get_top(),
                    w: br.get_width(),
                    h: br.get_height(),
                };
                let intersects = r.x < bounds.x + bounds.w
                    && r.x + r.w > bounds.x
                    && r.y < bounds.y + bounds.h
                    && r.y + r.h > bounds.y;
                if intersects && r.w >= 12 && r.h >= 12 {
                    let ct = c
                        .get_control_type()
                        .map(|k| format!("{k:?}"))
                        .unwrap_or_default();
                    let name = c.get_name().unwrap_or_default();
                    let info = crate::pick::UiaElementInfo {
                        name,
                        control_type: ct.clone(),
                        control_type_id: 0,
                        automation_id: c.get_automation_id().unwrap_or_default(),
                        class_name: c.get_classname().unwrap_or_default(),
                        value: String::new(),
                        help_text: String::new(),
                        text_snippet: String::new(),
                        rect: r,
                        sibling_index: 0,
                        ancestors: Vec::new(),
                        is_root_or_empty: false,
                        affordance: None,
                        ..Default::default()
                    };
                    if r.w <= 1280
                        && r.h <= 320
                        && matches!(
                            ct.as_str(),
                            "Button"
                                | "Text"
                                | "Hyperlink"
                                | "MenuItem"
                                | "ListItem"
                                | "TreeItem"
                                | "TabItem"
                                | "Edit"
                                | "ComboBox"
                                | "CheckBox"
                                | "RadioButton"
                        )
                        && crate::pick::classify_hover_target(&info, win_rect, win_class)
                            == crate::pick::HoverTargetKind::Element
                        && !out.iter().any(|e| e.rect == r && e.control_type == ct)
                    {
                        out.push(info);
                    }
                    if depth < 3 {
                        stack.push((c.clone(), depth + 1));
                    }
                }
            }
            child = walker.get_next_sibling(&c).ok();
        }
    }
}

// =============================================================================
// Safe Multi-Level Expandable Drawer Crawler (Dose 2A)
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn geometric_overlap_dedup_prevents_offset_duplicate_boxes() {
        let a = ScreenRect { x: 100, y: 50, w: 120, h: 28 };
        let b_shifted = ScreenRect { x: 106, y: 52, w: 118, h: 28 };
        let c_next_row = ScreenRect { x: 100, y: 82, w: 120, h: 28 };
        assert!(rects_overlap_significantly(a, b_shifted));
        assert!(!rects_overlap_significantly(a, c_next_row));
    }

    #[test]
    fn continuous_text_coalesces_multiline_paragraph_and_preserves_single_line_and_paragraph_gap() {
        let mk_txt = |x, y, w, h, s: &str| HitMapEntry {
            rect: ScreenRect { x, y, w, h },
            label: s.to_string(),
            description: String::new(),
            role: "Text".to_string(),
            source: HitMapSource::MsaaSnapshot,
            is_expandable: false,
            trigger_pt: None,
            default_action: String::new(),
        };
        let items = vec![
            mk_txt(100, 100, 180, 22, "校验与部署"),
            mk_txt(100, 146, 120, 20, "对 Electron"),
            mk_txt(224, 146, 260, 20, "/ 浏览器原生支持 UIA 的软件，"),
            mk_txt(100, 170, 380, 20, "刷扫直接读取零偏移精确控件矩形"),
            mk_txt(100, 194, 90, 20, "不会偏移。"),
        ];
        let out = coalesce_text_paragraphs(items);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].rect, ScreenRect { x: 100, y: 100, w: 180, h: 22 });
        assert_eq!(out[1].rect, ScreenRect { x: 100, y: 146, w: 384, h: 68 });
    }

    #[test]
    fn abort_flag_trips_immediately_and_clears_on_new_session() {
        reset_abort_flag();
        assert!(!is_abort_flagged());
        trigger_abort();
        assert!(is_abort_flagged());
        reset_abort_flag();
    }

    #[test]
    fn point_in_polygon_accurately_hits_organic_silhouette() {
        let poly = vec![(100, 100), (200, 100), (220, 180), (150, 220), (80, 170)];
        assert!(point_in_polygon(150, 150, &poly));
        assert!(!point_in_polygon(50, 50, &poly));
        assert!(!point_in_polygon(240, 150, &poly));
    }

    #[test]
    fn rs03_brush_uia_forbids_zero_and_solidworks_pids() {
        assert!(!should_allow_brush_uia(0, |_| false));
        assert!(!should_allow_brush_uia(4242, |pid| pid == 4242));
        assert!(should_allow_brush_uia(1337, |pid| pid == 4242));
        assert!(sample_deep_uia_around_point(
            HWND::default(),
            0,
            ScreenRect { x: 0, y: 0, w: 800, h: 600 },
            "Win",
            100,
            100
        )
        .is_empty());
    }
}
