//! Stage B — Decoupled Semantic Enricher (`Geometry Box -> Rich Semantics`).
//!
//! Any Stage A geometry locator (UIA, Win32 Native, MSAA, 0ms StaticVisual, Hover-Diff)
//! only needs to find the exact button/region bounding box.
//! Stage B enriches that box with semantic metadata WITHOUT ever deleting or shifting its rect:
//!   1. Preserve existing high-confidence label/description
//!   2. Cached Native Win32 / MSAA metadata lookup inside the box (<0.01ms, safe on Hover)
//!   3. Tap-only Native Tooltip Catcher (`tooltips_class32` / `BCGPToolTip` / `AfxTooltip`, <=20ms cap;
//!      NEVER runs full-desktop `EnumWindows` on the Hover hotpath!)
//!   4. Built-in Windows `OcrEngine` (`Windows.Media.Ocr`, Tap-only) with per-rect session cache.

use crate::captures::{RawScreenCapture, ScreenRect};
use crate::pick::adapters::solidworks;
use crate::pick::hitmap::{self, HitMapSource};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible,
    SendMessageTimeoutW, SMTO_ABORTIFHUNG, SMTO_BLOCK, WM_GETTEXT,
};

#[derive(Debug, Clone, Default)]
pub struct EnrichedBoxInfo {
    pub label: String,
    pub description: String,
    pub role: String,
    pub source_note: &'static str,
}

type EnrichCacheKey = (isize, i32, i32, i32, i32);

const ENRICH_CACHE_TTL: Duration = Duration::from_secs(12);

/// Strict wall-clock budget (ms) for optional Tap-time native tooltip enumeration (`EnumWindows`
/// + `WM_GETTEXT`). Hover hotpaths (`allow_ocr == false`) MUST NOT run `EnumWindows` at all.
pub const TOOLTIP_TAP_BUDGET_MS: u32 = 20;

#[derive(Default)]
struct EnrichCache {
    /// `(hwnd_raw, x.div_euclid(4), y.div_euclid(4), w/4, h/4) -> (label, description, stored_at)`
    entries: HashMap<EnrichCacheKey, (String, String, Instant)>,
}

static ENRICH_CACHE: OnceLock<Mutex<EnrichCache>> = OnceLock::new();

fn cache() -> &'static Mutex<EnrichCache> {
    ENRICH_CACHE.get_or_init(|| Mutex::new(EnrichCache::default()))
}

pub fn clear_session_cache() {
    if let Ok(mut g) = cache().lock() {
        g.entries.clear();
    }
}

fn rect_cache_key(hwnd_raw: isize, r: ScreenRect) -> EnrichCacheKey {
    (
        hwnd_raw,
        r.x.div_euclid(4),
        r.y.div_euclid(4),
        r.w.div_euclid(4),
        r.h.div_euclid(4),
    )
}

/// Pure guard ensuring synchronous Tap OCR only runs on compact control-sized boxes
/// (preventing slow half-screen OCR stalls and garbage labels on giant unnamed containers).
pub fn is_ocr_eligible_control_rect(rect: ScreenRect) -> bool {
    if !(10..=480).contains(&rect.w) || !(10..=160).contains(&rect.h) {
        return false;
    }
    (rect.w as i64) * (rect.h as i64) <= 60_000
}

fn is_internal_detector_tag(s: &str) -> bool {
    matches!(
        s.trim(),
        "omniparser_v2" | "hover_diff" | "hover_diff_verified"
    )
}

/// Returns `true` if a Win32 window class looks like a native desktop tooltip popup.
pub fn is_tooltip_window_class(class_lower: &str) -> bool {
    class_lower == "tooltips_class32"
        || class_lower.contains("tooltip")
        || class_lower.contains("cmfctooltip")
        || class_lower.contains("bcgptooltip")
        || class_lower.contains("afxtooltip")
        || class_lower.contains("netuitooltip")
}

fn read_hwnd_text_fast(hwnd: HWND, timeout_ms: u32) -> String {
    let mut buf = [0u16; 384];
    let mut out_len = 0usize;
    let ok = unsafe {
        SendMessageTimeoutW(
            hwnd,
            WM_GETTEXT,
            WPARAM(buf.len()),
            LPARAM(buf.as_mut_ptr() as isize),
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            timeout_ms,
            Some(&mut out_len),
        )
    };
    if ok.0 == 0 || out_len == 0 {
        return String::new();
    }
    let n = out_len.min(buf.len().saturating_sub(1));
    String::from_utf16_lossy(&buf[..n])
        .replace(['\r', '\n'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Pure hotpath guard deciding whether `enrich_box_semantics` may perform a live desktop
/// `EnumWindows` + `WM_GETTEXT` tooltip scan.
/// - Hover hotpath (`is_tap_commit == false`): ALWAYS `false` (zero `EnumWindows` per hover frame).
/// - Tap commit (`is_tap_commit == true`): allowed ONLY when label or real description is missing.
pub fn should_probe_live_tooltip_on_enrich(
    is_tap_commit: bool,
    label: &str,
    description: &str,
) -> bool {
    if !is_tap_commit {
        return false;
    }
    label.trim().is_empty()
        || description.trim().is_empty()
        || is_internal_detector_tag(description)
}

/// Passively reads any visible native tooltip popup belonging to `target_pid` near `near_pt`
/// within a strict wall-clock cap (`budget_ms`, clamped to `<= TOOLTIP_TAP_BUDGET_MS`).
/// Tap-only helper — MUST NOT be invoked on the Hover hotpath.
pub fn capture_visible_tooltip_for_pid_budgeted(
    target_pid: u32,
    near_pt: (i32, i32),
    budget_ms: u32,
) -> Option<String> {
    if target_pid == 0 || budget_ms == 0 {
        return None;
    }
    let effective_budget_ms = budget_ms.min(TOOLTIP_TAP_BUDGET_MS);
    struct Ctx {
        pid: u32,
        near_pt: (i32, i32),
        deadline: Instant,
        best: Option<(i64, String)>,
    }
    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut Ctx);
        if Instant::now() >= ctx.deadline {
            return BOOL(0);
        }
        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        let mut p = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut p));
        if p != ctx.pid {
            return BOOL(1);
        }
        let mut cls_buf = [0u16; 96];
        let clen = GetClassNameW(hwnd, &mut cls_buf).max(0) as usize;
        let cls_lower = String::from_utf16_lossy(&cls_buf[..clen]).to_ascii_lowercase();
        if !is_tooltip_window_class(&cls_lower) {
            return BOOL(1);
        }
        let mut rc = RECT::default();
        if GetWindowRect(hwnd, &mut rc).is_err() {
            return BOOL(1);
        }
        let w = rc.right - rc.left;
        let h = rc.bottom - rc.top;
        if !(12..=720).contains(&w) || !(10..=360).contains(&h) {
            return BOOL(1);
        }
        let cx = (rc.left + rc.right) / 2;
        let cy = (rc.top + rc.bottom) / 2;
        let d2 = ((cx - ctx.near_pt.0) as i64).pow(2) + ((cy - ctx.near_pt.1) as i64).pow(2);
        // Must sit reasonably close to the hovered button (<= 380px)
        if d2 > 380 * 380 {
            return BOOL(1);
        }
        let rem_ms = ctx
            .deadline
            .saturating_duration_since(Instant::now())
            .as_millis() as u32;
        if rem_ms == 0 {
            return BOOL(0);
        }
        let text = read_hwnd_text_fast(hwnd, rem_ms.min(TOOLTIP_TAP_BUDGET_MS));
        if !text.trim().is_empty() && ctx.best.as_ref().is_none_or(|(bd, _)| d2 < *bd) {
            ctx.best = Some((d2, text));
        }
        BOOL(1)
    }

    let mut ctx = Ctx {
        pid: target_pid,
        near_pt,
        deadline: Instant::now() + Duration::from_millis(effective_budget_ms as u64),
        best: None,
    };
    unsafe {
        let _ = EnumWindows(Some(enum_cb), LPARAM(&mut ctx as *mut Ctx as isize));
    }
    ctx.best.map(|(_, t)| t)
}

/// Tap-only passive tooltip lookup capped strictly to `TOOLTIP_TAP_BUDGET_MS` (20ms).
pub fn capture_visible_tooltip_for_pid(target_pid: u32, near_pt: (i32, i32)) -> Option<String> {
    capture_visible_tooltip_for_pid_budgeted(target_pid, near_pt, TOOLTIP_TAP_BUDGET_MS)
}

/// Enriches a Stage A geometry box with underlying semantic metadata without ever modifying `rect`.
#[allow(clippy::too_many_arguments)]
pub fn enrich_box_semantics(
    child_hwnd: HWND,
    target_pid: u32,
    target_exe: &str,
    rect: ScreenRect,
    existing_label: &str,
    existing_desc: &str,
    existing_role: &str,
    clean_cap: Option<&RawScreenCapture>,
    allow_ocr: bool,
) -> EnrichedBoxInfo {
    let mut out = EnrichedBoxInfo {
        label: existing_label.trim().to_string(),
        description: existing_desc.trim().to_string(),
        role: if existing_role.trim().is_empty() {
            "Button".to_string()
        } else {
            existing_role.trim().to_string()
        },
        source_note: "existing",
    };

    let hwnd_raw = child_hwnd.0 as isize;
    let ck = rect_cache_key(hwnd_raw, rect);
    let cx = rect.x + rect.w / 2;
    let cy = rect.y + rect.h / 2;

    // 0. Check session enrichment cache first (<0.01ms, expires after 12s to avoid stale labels after scroll/tab switch)
    if let Ok(g) = cache().lock() {
        if let Some((clbl, cdesc, stored_at)) = g.entries.get(&ck) {
            if stored_at.elapsed() <= ENRICH_CACHE_TTL {
                if out.label.is_empty() && !clbl.is_empty() {
                    out.label = clbl.clone();
                    out.source_note = "cache";
                }
                if out.description.is_empty() && !cdesc.is_empty() {
                    out.description = cdesc.clone();
                }
            }
        }
    }

    // 1. Cross-check cached MSAA / Win32 native entries for this container at box center
    if out.label.is_empty() && hwnd_raw != 0 {
        if let Some(msaa_entries) = hitmap::get_cached_entries(hwnd_raw, HitMapSource::MsaaSnapshot)
        {
            if let Some(hit) = hitmap::find_entry_at(&msaa_entries, cx, cy) {
                if !hit.label.trim().is_empty() {
                    out.label = hit.label.trim().to_string();
                    out.source_note = "msaa_native";
                }
                if out.description.is_empty() && !hit.description.trim().is_empty() {
                    out.description = hit.description.trim().to_string();
                }
                if !hit.role.trim().is_empty() && out.role == "Button" {
                    out.role = hit.role;
                }
            }
        }
    }

    // 2. Tap-only Native Tooltip Catcher (<= 20ms total wall-clock cap).
    //    STRICTLY DISABLED on Hover (`allow_ocr == false`) so hover frames never run full-desktop
    //    `EnumWindows` or send `WM_GETTEXT` across processes.
    if should_probe_live_tooltip_on_enrich(allow_ocr, &out.label, &out.description) {
        if let Some(tip) =
            capture_visible_tooltip_for_pid_budgeted(target_pid, (cx, cy), TOOLTIP_TAP_BUDGET_MS)
        {
            if out.label.is_empty() {
                // Split "Title — Description" or take concise leading segment as label, full text as description
                let first = tip
                    .split(['—', '–', '\t'])
                    .next()
                    .map(str::trim)
                    .unwrap_or(&tip);
                let lbl = if first.chars().count() <= 28 {
                    first.to_string()
                } else {
                    first.chars().take(28).collect::<String>()
                };
                out.label = lbl;
                out.source_note = "native_tooltip";
            }
            if out.description.is_empty() || is_internal_detector_tag(&out.description) {
                out.description = tip;
            }
        }
    }

    // 3. Built-in Windows OcrEngine (~10ms, 0 VRAM) when label is still empty, box is control-sized, and clean capture is available
    if allow_ocr && out.label.is_empty() && is_ocr_eligible_control_rect(rect) {
        if let Some(raw) = clean_cap {
            if let Some(ocr_lbl) = solidworks::ocr_crop_from_raw_capture(raw, rect, (cx, cy), true) {
                if !ocr_lbl.trim().is_empty() {
                    out.label = ocr_lbl;
                    out.source_note = "windows_ocr";
                }
            }
        }
    }

    // Never leak internal detector tag names as user-visible description
    if is_internal_detector_tag(&out.description) {
        out.description.clear();
    }

    // Persist any newly discovered semantic metadata in session cache
    if (!out.label.is_empty() || !out.description.is_empty())
        && !target_exe.is_empty()
    {
        if let Ok(mut g) = cache().lock() {
            if g.entries.len() > 1024 {
                g.entries.clear();
            }
            g.entries
                .insert(ck, (out.label.clone(), out.description.clone(), Instant::now()));
        }
    }

    out
}

/// Pure deterministic cascade for resolving a Tap pick's final label without ever emitting
/// a stuck async placeholder (`"按钮 · 识别中…"`).
/// Pure deterministic cascade returning `Some(label)` when any real semantic label
/// (`existing_name` > `text_snippet` > `enriched_label`) is found, or `None` when empty.
pub fn resolve_tap_label_non_empty(
    existing_name: &str,
    text_snippet: &str,
    enriched_label: &str,
) -> Option<String> {
    let n = existing_name.trim();
    if !n.is_empty() {
        return Some(n.to_string());
    }
    if let Some(first_line) = text_snippet
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
    {
        let compact: String = first_line.chars().take(32).collect();
        if !compact.is_empty() {
            return Some(compact);
        }
    }
    let en = enriched_label.trim();
    if !en.is_empty() {
        return Some(en.to_string());
    }
    None
}

pub fn resolve_tap_label_cascade(
    existing_name: &str,
    text_snippet: &str,
    enriched_label: &str,
    fallback_role: &str,
) -> String {
    if let Some(found) = resolve_tap_label_non_empty(existing_name, text_snippet, enriched_label) {
        return found;
    }
    let role = fallback_role.trim();
    if !role.is_empty() {
        role.to_string()
    } else {
        "图标按钮".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tooltip_class_classifier_matches_native_and_cad_tooltips() {
        assert!(is_tooltip_window_class("tooltips_class32"));
        assert!(is_tooltip_window_class("bcgptooltipctrl"));
        assert!(is_tooltip_window_class("afxtooltip42"));
        assert!(is_tooltip_window_class("netuitooltip"));
        assert!(!is_tooltip_window_class("button"));
        assert!(!is_tooltip_window_class("afx:toolbar:400000:8"));
    }

    #[test]
    fn enricher_preserves_existing_label_and_strips_internal_tags() {
        clear_session_cache();
        let rc = ScreenRect {
            x: 100,
            y: 50,
            w: 64,
            h: 48,
        };
        let res = enrich_box_semantics(
            HWND::default(),
            0,
            "sldworks.exe",
            rc,
            "拉伸凸台/基体",
            "omniparser_v2",
            "Button",
            None,
            false,
        );
        assert_eq!(res.label, "拉伸凸台/基体");
        assert!(res.description.is_empty());
        assert_eq!(res.role, "Button");
    }

    #[test]
    fn tap_label_cascade_prefers_name_then_snippet_then_ocr_never_placeholder() {
        assert_eq!(
            resolve_tap_label_cascade("导出", "ignored", "ocr", "Button"),
            "导出"
        );
        assert_eq!(
            resolve_tap_label_cascade("", "  合并居中\n更多说明", "ocr", "Group"),
            "合并居中"
        );
        assert_eq!(
            resolve_tap_label_cascade("", "", "自动换行", "Group"),
            "自动换行"
        );
        assert_eq!(
            resolve_tap_label_cascade("", "", "", "图标按钮"),
            "图标按钮"
        );
    }

    #[test]
    fn ocr_size_guard_blocks_giant_containers_and_allows_controls() {
        assert!(is_ocr_eligible_control_rect(ScreenRect { x: 10, y: 10, w: 68, h: 32 }));
        assert!(is_ocr_eligible_control_rect(ScreenRect { x: 10, y: 10, w: 320, h: 120 }));
        assert!(!is_ocr_eligible_control_rect(ScreenRect { x: 0, y: 0, w: 1200, h: 700 }));
        assert!(!is_ocr_eligible_control_rect(ScreenRect { x: 0, y: 0, w: 480, h: 160 })); // area 76800 > 60000
        assert!(!is_ocr_eligible_control_rect(ScreenRect { x: 0, y: 0, w: 6, h: 20 }));
    }

    #[test]
    fn rect_cache_key_avoids_negative_zero_collision_and_non_empty_cascade_avoids_sentinel() {
        let k_neg = rect_cache_key(1, ScreenRect { x: -3, y: 0, w: 24, h: 24 });
        let k_pos = rect_cache_key(1, ScreenRect { x: 3, y: 0, w: 24, h: 24 });
        assert_ne!(k_neg, k_pos);
        assert_eq!(resolve_tap_label_non_empty("", "", ""), None);
        assert_eq!(resolve_tap_label_non_empty("", "合并居中", "ocr"), Some("合并居中".to_string()));
    }

    #[test]
    fn hover_enrich_never_runs_enum_windows_and_tap_tooltip_budget_capped_at_20ms() {
        const _: () = assert!(TOOLTIP_TAP_BUDGET_MS <= 20);
        // Hover hotpath (`is_tap_commit = false`) must NEVER probe live desktop tooltips,
        // even when label and description are completely empty.
        assert!(!should_probe_live_tooltip_on_enrich(false, "", ""));
        assert!(!should_probe_live_tooltip_on_enrich(false, "", "omniparser_v2"));
        assert!(!should_probe_live_tooltip_on_enrich(false, "保存", ""));

        // Tap commit (`is_tap_commit = true`) may probe only when missing real metadata.
        assert!(should_probe_live_tooltip_on_enrich(true, "", ""));
        assert!(should_probe_live_tooltip_on_enrich(true, "保存", ""));
        assert!(should_probe_live_tooltip_on_enrich(true, "保存", "hover_diff"));
        assert!(!should_probe_live_tooltip_on_enrich(true, "保存", "保存当前文档"));

        // Zero budget / zero pid short-circuits immediately without EnumWindows
        assert!(capture_visible_tooltip_for_pid_budgeted(0, (100, 100), TOOLTIP_TAP_BUDGET_MS).is_none());
        assert!(capture_visible_tooltip_for_pid_budgeted(1234, (100, 100), 0).is_none());

        clear_session_cache();
        let rc = ScreenRect { x: 10, y: 10, w: 32, h: 32 };
        let hover_res = enrich_box_semantics(
            HWND::default(),
            std::process::id(),
            "test.exe",
            rc,
            "",
            "",
            "Button",
            None,
            false,
        );
        assert_ne!(hover_res.source_note, "native_tooltip");
    }
}
