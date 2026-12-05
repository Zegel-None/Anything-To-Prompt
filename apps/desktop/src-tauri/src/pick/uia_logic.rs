//! Pure-logic UIA precision refinement algorithms (Stage 2, zero Win32/COM dependencies).
//!
//! Covers 4 deterministic, unit-tested algorithms:
//! - Algorithm A: Logical depth drill budget (`is_transparent_wrapper` & `DrillBudget`)
//!   so deeply nested Electron/React anonymous `Group`/`Pane`/`Custom` wrappers do not
//!   exhaust the 16-level logical cap (hard physical cap = 48).
//! - Algorithm B: Interactive Promotion (`evaluate_interactive_promotion`)
//!   promoting leaf `Text`/`Image`/`Group`/`Custom` nodes inside compact interactive
//!   ancestors (`Button`, `Hyperlink`, `MenuItem`, etc.) while rejecting large cards
//!   and preserving leaf labels when the parent button is unnamed.
//! - Algorithm C: Viewport/monitor intersection clipping (`clip_element_rect`) and
//!   Chromium/Electron `IsOffscreen` false-positive exemption (`is_effectively_offscreen`).
//! - Algorithm D: Cursor shape interactivity signal (`CursorInteractivitySignal` &
//!   `should_promote_background_by_cursor`) promoting compact custom controls under
//!   `IDC_HAND` / `IDC_IBEAM` without turning full-canvas drag surfaces into elements.

use crate::captures::ScreenRect;
use crate::pick::uia_fast::{CachedPatternFlags, CachedUiaSnapshot};
use crate::pick::{is_desktop_window_class, truncate_chars, UiaElementInfo};

/// Hard physical tree drill ceiling (prevents pathological recursion on deep DOMs).
pub const MAX_PHYSICAL_DEPTH: usize = 48;
/// Semantic (non-transparent) tree drill ceiling.
pub const MAX_LOGICAL_DEPTH: usize = 16;
/// Maximum siblings scanned per level during containment drill.
pub const MAX_SIBLINGS_PER_LEVEL: usize = 120;

/// Maximum upward parent hops checked for Interactive Promotion.
pub const MAX_PROMOTION_ANCESTOR_HOPS: usize = 3;
/// Maximum promoted parent width in physical pixels (blocks full-width cards/lists).
pub const MAX_PROMOTION_PARENT_W: i32 = 600;
/// Maximum promoted parent height in physical pixels (blocks tall cards/forms).
pub const MAX_PROMOTION_PARENT_H: i32 = 200;
/// Maximum parent-to-leaf area ratio unless the parent is a compact icon button.
pub const MAX_PROMOTION_AREA_RATIO: i64 = 12;
/// Compact icon-button width exemption for small icons centered inside standard buttons.
pub const COMPACT_ICON_BUTTON_MAX_W: i32 = 180;
/// Compact icon-button height exemption for small icons centered inside standard buttons.
pub const COMPACT_ICON_BUTTON_MAX_H: i32 = 64;

/// Minimum visible width/height (in physical pixels) for a non-degenerate UI element rectangle.
pub const MIN_VISIBLE_RECT_PX: i32 = 2;

/// Maximum percentage of target window area eligible for cursor-shape promotion.
pub const MAX_CURSOR_PROMOTION_AREA_PCT: i64 = 35;

/// Shared Tap ancestor/text truncation & traversal limits used by both native UIA6 and legacy fallback.
pub const MAX_PREV_SIBLING_SCAN: usize = 64;
pub const MAX_ANCESTOR_WALK_DEPTH: usize = 8;
pub const ANCESTOR_NAME_MAX_CHARS: usize = 48;
pub const ANCESTOR_ID_MAX_CHARS: usize = 32;
pub const TEXT_PATTERN_MAX_CHARS: i32 = 2400;

/// Canonical compact interactive UIA control roles eligible as Interactive Promotion targets.
pub const INTERACTIVE_PROMOTION_ROLES: &[&str] = &[
    "Button",
    "Hyperlink",
    "MenuItem",
    "TabItem",
    "CheckBox",
    "RadioButton",
    "SplitButton",
    "ComboBox",
    "ListItem",
    "TreeItem",
    "Slider",
    "Spinner",
];

/// Additional interactive roles considered when recovering a semantic label from ancestor strings.
const EXTRA_INTERACTIVE_ANCESTOR_ROLES: &[&str] = &[
    "Edit",
    "ToggleButton",
    "HeaderItem",
    "DataItem",
];

/// Formats a UIA ancestor summary entry consistently across native UIA6 and legacy fallback paths.
pub fn format_ancestor_entry(control_type: &str, name: &str, automation_id: &str) -> String {
    let trimmed_name = truncate_chars(name.trim(), ANCESTOR_NAME_MAX_CHARS);
    let trimmed_id = truncate_chars(automation_id.trim(), ANCESTOR_ID_MAX_CHARS);
    format!("{control_type}(name=\"{trimmed_name}\", id=\"{trimmed_id}\")")
}

/* ==================== Algorithm A: Logical Depth Drill Budget ==================== */

/// Returns true if the node advertises any interactive UIA control pattern.
pub fn has_interactive_pattern(flags: &CachedPatternFlags) -> bool {
    flags.invoke
        || flags.toggle
        || flags.selection_item
        || flags.expand_collapse
        || flags.value
        || flags.range_value
}

/// Returns true if the node advertises an action pattern suitable as an Interactive Promotion target.
pub fn has_promotion_pattern(flags: &CachedPatternFlags) -> bool {
    flags.invoke || flags.toggle || flags.expand_collapse || flags.selection_item
}

/// Identifies anonymous layout-only wrappers (`Group`/`Pane`/`Custom` with empty `name`,
/// empty `automation_id`, no interactive patterns, and empty `legacy_default_action`).
/// Such wrappers consume `physical_depth` but NOT `logical_depth`.
pub fn is_transparent_wrapper(
    control_type: &str,
    name: &str,
    automation_id: &str,
    flags: &CachedPatternFlags,
    legacy_default_action: &str,
) -> bool {
    matches!(control_type, "Group" | "Pane" | "Custom")
        && name.trim().is_empty()
        && automation_id.trim().is_empty()
        && !has_interactive_pattern(flags)
        && legacy_default_action.trim().is_empty()
}

/// Tracks both physical and logical drill depths for `drill_deepest_cached`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrillBudget {
    pub physical_depth: usize,
    pub logical_depth: usize,
    pub max_physical: usize,
    pub max_logical: usize,
}

impl Default for DrillBudget {
    fn default() -> Self {
        Self {
            physical_depth: 0,
            logical_depth: 0,
            max_physical: MAX_PHYSICAL_DEPTH,
            max_logical: MAX_LOGICAL_DEPTH,
        }
    }
}

impl DrillBudget {
    pub const fn new(max_physical: usize, max_logical: usize) -> Self {
        Self {
            physical_depth: 0,
            logical_depth: 0,
            max_physical,
            max_logical,
        }
    }

    /// Returns `true` while both physical and logical depth budgets remain strictly below caps.
    pub const fn can_descend(&self) -> bool {
        self.physical_depth < self.max_physical && self.logical_depth < self.max_logical
    }

    /// Produces the next budget after stepping into a child node.
    pub const fn advance(&self, child_is_transparent: bool) -> Self {
        Self {
            physical_depth: self.physical_depth + 1,
            logical_depth: if child_is_transparent {
                self.logical_depth
            } else {
                self.logical_depth + 1
            },
            max_physical: self.max_physical,
            max_logical: self.max_logical,
        }
    }
}

/* ==================== Algorithm B: Interactive Parent Promotion ==================== */

/// Leaf/presentation control types eligible to be promoted to a compact interactive parent.
pub fn is_promotable_leaf(snap: &CachedUiaSnapshot) -> bool {
    matches!(
        snap.control_type.as_str(),
        "Text" | "Image" | "Group" | "Custom"
    ) && !has_interactive_pattern(&snap.pattern_flags)
        && snap.legacy_default_action.trim().is_empty()
}

/// Ancestor barriers where upward promotion MUST stop immediately.
pub fn is_promotion_barrier(control_type: &str) -> bool {
    matches!(control_type, "Window" | "Document" | "Pane")
}

/// Interactive UIA control types that qualify as promotion targets.
pub fn is_interactive_promotion_role(control_type: &str) -> bool {
    INTERACTIVE_PROMOTION_ROLES.contains(&control_type)
}

/// Interactive UIA control types considered when extracting a fallback label from ancestor strings.
pub fn is_interactive_ancestor_role(control_type: &str) -> bool {
    let ct = control_type.trim();
    INTERACTIVE_PROMOTION_ROLES.contains(&ct) || EXTRA_INTERACTIVE_ANCESTOR_ROLES.contains(&ct)
}

/// Output of a successful Interactive Promotion decision.
#[derive(Debug, Clone)]
pub struct PromotionDecision {
    /// 0-based index into the `ancestors_inner_to_outer` slice that was selected.
    pub ancestor_index: usize,
    /// Cloned ancestor snapshot with clipped rect and inherited leaf label (if parent was unnamed).
    pub promoted_snapshot: CachedUiaSnapshot,
}

/// Evaluates whether a non-interactive leaf node (`Text`/`Image`/`Group`/`Custom`) should be
/// promoted to a compact interactive ancestor within `MAX_PROMOTION_ANCESTOR_HOPS` (3) levels.
pub fn evaluate_interactive_promotion(
    leaf: &CachedUiaSnapshot,
    ancestors_inner_to_outer: &[CachedUiaSnapshot],
    cursor_pt: (i32, i32),
    win_rect: ScreenRect,
    monitor_rect: Option<ScreenRect>,
) -> Option<PromotionDecision> {
    if !is_promotable_leaf(leaf) {
        return None;
    }

    let leaf_area = (leaf.rect.w.max(0) as i64) * (leaf.rect.h.max(0) as i64);
    let (leaf_name, leaf_help) = leaf.resolved_name_and_help();

    for (idx, anc) in ancestors_inner_to_outer
        .iter()
        .take(MAX_PROMOTION_ANCESTOR_HOPS)
        .enumerate()
    {
        if is_promotion_barrier(&anc.control_type) {
            break;
        }

        let is_interactive = is_interactive_promotion_role(&anc.control_type)
            || has_promotion_pattern(&anc.pattern_flags)
            || !anc.legacy_default_action.trim().is_empty();
        if !is_interactive {
            continue;
        }

        let Some(clipped) = clip_element_rect(anc.rect, win_rect, monitor_rect) else {
            continue;
        };
        if clipped.w > MAX_PROMOTION_PARENT_W || clipped.h > MAX_PROMOTION_PARENT_H {
            continue;
        }

        let parent_area = (clipped.w as i64) * (clipped.h as i64);
        let is_compact_icon_btn =
            clipped.w <= COMPACT_ICON_BUTTON_MAX_W && clipped.h <= COMPACT_ICON_BUTTON_MAX_H;
        if leaf_area > 0 && !is_compact_icon_btn && parent_area > leaf_area * MAX_PROMOTION_AREA_RATIO
        {
            continue;
        }

        if !rect_contains_point(clipped, cursor_pt.0, cursor_pt.1) {
            continue;
        }

        let mut promoted = anc.clone();
        promoted.rect = clipped;
        let (anc_name, anc_help) = promoted.resolved_name_and_help();
        if anc_name.is_empty() && !leaf_name.is_empty() {
            promoted.name = leaf_name;
        }
        if anc_help.is_empty() && !leaf_help.is_empty() && leaf_help != promoted.name {
            promoted.help_text = leaf_help;
        }

        return Some(PromotionDecision {
            ancestor_index: idx,
            promoted_snapshot: promoted,
        });
    }

    None
}

/* ==================== Algorithm C: Viewport Clipping & Offscreen Exemption ==================== */

/// Inclusive point-in-rect containment check with optional symmetric pixel padding.
pub fn rect_contains_point_padded(r: ScreenRect, x: i32, y: i32, pad: i32) -> bool {
    if r.w <= 0 || r.h <= 0 {
        return false;
    }
    let rx = r.x as i64;
    let ry = r.y as i64;
    let rw = r.w as i64;
    let rh = r.h as i64;
    let p = pad as i64;
    let px = x as i64;
    let py = y as i64;
    px >= rx - p && px <= rx + rw + p && py >= ry - p && py <= ry + rh + p
}

/// Exact point-in-rect containment check (inclusive edges to match UIA hit geometry).
pub fn rect_contains_point(r: ScreenRect, x: i32, y: i32) -> bool {
    rect_contains_point_padded(r, x, y, 0)
}

/// Computes the rectangle intersection of `a` and `b` using `i64` arithmetic to avoid overflow.
/// Returns `None` if the resulting intersection is at or below `MIN_VISIBLE_RECT_PX`.
pub fn intersect_rects(a: ScreenRect, b: ScreenRect) -> Option<ScreenRect> {
    if a.w <= 0 || a.h <= 0 || b.w <= 0 || b.h <= 0 {
        return None;
    }
    let ax1 = a.x as i64;
    let ay1 = a.y as i64;
    let ax2 = ax1 + a.w as i64;
    let ay2 = ay1 + a.h as i64;

    let bx1 = b.x as i64;
    let by1 = b.y as i64;
    let bx2 = bx1 + b.w as i64;
    let by2 = by1 + b.h as i64;

    let left = ax1.max(bx1);
    let top = ay1.max(by1);
    let right = ax2.min(bx2);
    let bottom = ay2.min(by2);

    let w = right - left;
    let h = bottom - top;
    let min_px = MIN_VISIBLE_RECT_PX as i64;
    if w <= min_px || h <= min_px {
        return None;
    }

    Some(ScreenRect {
        x: left as i32,
        y: top as i32,
        w: w as i32,
        h: h as i32,
    })
}

/// Clips `el_rect` against `win_rect` (when valid) and then `monitor_rect` (when provided & valid).
/// Returns `None` when the visible intersection is empty or `<= MIN_VISIBLE_RECT_PX`.
pub fn clip_element_rect(
    el_rect: ScreenRect,
    win_rect: ScreenRect,
    monitor_rect: Option<ScreenRect>,
) -> Option<ScreenRect> {
    if el_rect.w <= MIN_VISIBLE_RECT_PX || el_rect.h <= MIN_VISIBLE_RECT_PX {
        return None;
    }
    let mut cur = if win_rect.w > MIN_VISIBLE_RECT_PX && win_rect.h > MIN_VISIBLE_RECT_PX {
        intersect_rects(el_rect, win_rect)?
    } else {
        el_rect
    };
    if let Some(mon) = monitor_rect {
        if mon.w > MIN_VISIBLE_RECT_PX && mon.h > MIN_VISIBLE_RECT_PX {
            cur = intersect_rects(cur, mon)?;
        }
    }
    if cur.w <= MIN_VISIBLE_RECT_PX || cur.h <= MIN_VISIBLE_RECT_PX {
        None
    } else {
        Some(cur)
    }
}

/// Retained for R3 backward-compatibility (legacy helper; `is_effectively_offscreen` now uses
/// the universal geometry-first rule without per-exe allowlists).
pub fn is_chromium_or_electron_exe(exe_lower: &str) -> bool {
    matches!(
        exe_lower.trim(),
        "chrome.exe"
            | "msedge.exe"
            | "code.exe"
            | "cursor.exe"
            | "antigravity.exe"
            | "brave.exe"
            | "electron.exe"
    )
}

/// Evaluates whether a UIA element is truly offscreen using a universal geometry-first rule.
///
/// Across Qt5 (WPS), WinUI3 (Explorer), WebView2/Tauri, Chromium/Edge, and Electron, UIA
/// providers frequently leave stale `IsOffscreen=true` on visibly rendered controls. Rather than
/// maintaining brittle per-exe/per-role allowlists, an element is considered physically visible
/// whenever its clipped intersection with the visible target window & monitor is non-degenerate
/// and directly contains the live cursor point. Both Hover and Tap MUST apply this same predicate.
pub fn is_effectively_offscreen(
    _control_type: &str,
    raw_offscreen: bool,
    clipped_rect: Option<ScreenRect>,
    cursor_pt: (i32, i32),
    _exe_lower: &str,
) -> bool {
    let Some(clipped) = clipped_rect else {
        return true;
    };
    if !raw_offscreen {
        return false;
    }
    !rect_contains_point(clipped, cursor_pt.0, cursor_pt.1)
}

/* ==================== Universal Target Ownership, Top-Window & Drill Logic ==================== */

/// Maximum number of top-ranked child branches attempted with bounded backtracking per level.
pub const MAX_BACKTRACK_BRANCHES: usize = 3;
/// Maximum children inspected locally from a single 1-RPC `FindAllBuildCache(TreeScope_Children)`.
pub const MAX_BATCH_CHILDREN_SCAN: usize = 512;
/// Maximum popup candidates scanned during 1-RPC out-of-flow popup rescue.
pub const MAX_POPUP_DESCENDANT_SCAN: usize = 128;

/// Pure target ownership gate preventing background/underlying windows from hijacking hits on
/// floating, transparent, or multi-process (WebView2/UWP) windows.
pub fn element_belongs_to_target(
    el_pid: u32,
    el_hwnd: isize,
    target_root_hwnd: isize,
    el_hwnd_in_target_tree: bool,
    allowed_pids: &[u32],
) -> bool {
    if el_hwnd != 0 && target_root_hwnd != 0 {
        if el_hwnd == target_root_hwnd || el_hwnd_in_target_tree {
            return true;
        }
        // Element exposes a concrete native HWND outside the target window's hierarchy:
        // reject even if its screen rect happens to overlap the target window rect.
        return false;
    }
    el_pid != 0 && allowed_pids.contains(&el_pid)
}

/// Distinguishes a genuine top-level desktop window frame from an inner ARIA `role="dialog"`
/// or floating modal container (which Chromium also exposes as `ControlType::Window`).
pub fn is_desktop_top_window(
    control_type_id: i32,
    el_rect: ScreenRect,
    win_rect: ScreenRect,
    el_hwnd: isize,
    root_hwnd: isize,
    has_grandparent: bool,
) -> bool {
    use crate::pick::uia_fast::{CT_CUSTOM, CT_GROUP, CT_PANE, CT_WINDOW};

    if !matches!(control_type_id, CT_WINDOW | CT_PANE | CT_CUSTOM | CT_GROUP) {
        return false;
    }
    if root_hwnd != 0 && el_hwnd == root_hwnd && control_type_id == CT_WINDOW {
        return true;
    }
    if !has_grandparent {
        return true;
    }
    if control_type_id == CT_WINDOW && win_rect.w > 0 && win_rect.h > 0 && el_rect.w > 0 && el_rect.h > 0 {
        let win_area = (win_rect.w as i64) * (win_rect.h as i64);
        let el_area = (el_rect.w as i64) * (el_rect.h as i64);
        // Only treat a nested Window as top-level root when it essentially IS the whole window.
        return el_area * 100 >= win_area * 85;
    }
    false
}

/// Returns `true` when a direct `ElementFromPoint` hit landed on a coarse container
/// (`Window`/`Document`/`Pane`/`Menu`/`List`/`Table`/`DataGrid`/`ToolBar`/`Tab`, or large
/// container `Group`/`Custom`) and should attempt fast 1-RPC child drilling before returning.
pub fn should_drill_from_direct_hit(
    control_type_id: i32,
    el_rect: ScreenRect,
    win_rect: ScreenRect,
    name: &str,
    automation_id: &str,
) -> bool {
    use crate::pick::uia_fast::{
        CT_CUSTOM, CT_DATA_GRID, CT_DOCUMENT, CT_GROUP, CT_LIST, CT_MENU, CT_MENU_BAR, CT_PANE,
        CT_TAB, CT_TABLE, CT_TOOL_BAR, CT_TREE, CT_WINDOW,
    };
    match control_type_id {
        CT_WINDOW | CT_DOCUMENT | CT_PANE | CT_MENU | CT_MENU_BAR | CT_LIST | CT_TABLE
        | CT_DATA_GRID | CT_TOOL_BAR | CT_TAB | CT_TREE => true,
        CT_GROUP | CT_CUSTOM => {
            // Compact named/id groups (e.g. Qt KToolButton/KMenuButton 24x24..180x64) are often
            // themselves the clickable control, whereas larger or unnamed groups wrap real buttons.
            let compact = el_rect.w > 0 && el_rect.h > 0 && el_rect.w <= 180 && el_rect.h <= 64;
            if compact && (!name.trim().is_empty() || !automation_id.trim().is_empty()) {
                return false;
            }
            let win_area = (win_rect.w.max(1) as i64) * (win_rect.h.max(1) as i64);
            let el_area = (el_rect.w.max(0) as i64) * (el_rect.h.max(0) as i64);
            !compact || el_area * 100 >= win_area * 8 || name.trim().is_empty()
        }
        _ => false,
    }
}

/// Identifies known non-semantic GPU/input render host shells that should be deprioritized
/// during child drilling and skipped when backtracking.
pub fn is_dead_end_render_shell(control_type: &str, class_name: &str, name: &str, automation_id: &str) -> bool {
    let cls = class_name.trim();
    if cls.eq_ignore_ascii_case("Intermediate D3D Window")
        || cls.eq_ignore_ascii_case("Windows.UI.Input.InputSite.WindowClass")
    {
        return true;
    }
    matches!(control_type, "Pane" | "Custom")
        && name.trim().is_empty()
        && automation_id.trim().is_empty()
        && cls.eq_ignore_ascii_case("Chrome_WidgetWin_0")
}

/// Compares two UIA snapshots safely even when a provider returns empty `runtime_id` (`[]`).
/// When both `runtime_id` slices are non-empty, exact `runtime_id` equality is authoritative;
/// otherwise falls back to `(control_type_id, rect, native_window_handle, name, automation_id)`.
#[allow(clippy::too_many_arguments)]
pub fn is_same_uia_element(
    a_rid: &[i32],
    a_ct: i32,
    a_rect: ScreenRect,
    a_hwnd: isize,
    a_name: &str,
    a_aid: &str,
    b_rid: &[i32],
    b_ct: i32,
    b_rect: ScreenRect,
    b_hwnd: isize,
    b_name: &str,
    b_aid: &str,
) -> bool {
    if !a_rid.is_empty() && !b_rid.is_empty() {
        return a_rid == b_rid;
    }
    a_ct == b_ct
        && a_rect == b_rect
        && a_hwnd == b_hwnd
        && a_name.trim() == b_name.trim()
        && a_aid.trim() == b_aid.trim()
}

/// Lightweight drill-phase transparent wrapper check (operates solely on the 9-property
/// `DRILL_LIGHT_PROPERTIES` subset without relying on omitted pattern/legacy flags).
/// Prevents compact button-like custom controls (e.g. Qt `KToolButton`, `KMenuButton`, `Tab`)
/// from being treated as zero-cost transparent wrappers during drill.
pub fn is_light_transparent_wrapper(
    control_type: &str,
    name: &str,
    automation_id: &str,
    class_name: &str,
    rect: ScreenRect,
) -> bool {
    if !matches!(control_type, "Pane" | "Custom" | "Group") {
        return false;
    }
    if !name.trim().is_empty() || !automation_id.trim().is_empty() {
        return false;
    }
    let compact = rect.w > 0 && rect.h > 0 && rect.w <= 180 && rect.h <= 90;
    if compact {
        let cls = class_name.trim().to_ascii_lowercase();
        if cls.contains("button")
            || cls.contains("toolbtn")
            || cls.contains("tab")
            || cls.contains("menuitem")
        {
            return false;
        }
    }
    true
}

/// Pure descriptor for a candidate child returned from 1-RPC `FindAllBuildCache(TreeScope_Children)`.
#[derive(Debug, Clone)]
pub struct DrillCandidateMeta {
    pub index: usize,
    pub control_type: String,
    pub name: String,
    pub automation_id: String,
    pub class_name: String,
    pub rect: ScreenRect,
    pub is_offscreen: bool,
}

/// Returns `true` if a candidate child is likely a concrete interactive/content node rather than
/// an anonymous container wrapper.
pub fn is_semantic_leaf_or_control(meta: &DrillCandidateMeta) -> bool {
    if is_dead_end_render_shell(&meta.control_type, &meta.class_name, &meta.name, &meta.automation_id) {
        return false;
    }
    !matches!(meta.control_type.as_str(), "Pane" | "Group" | "Custom" | "Window" | "Document")
        || !meta.name.trim().is_empty()
        || !meta.automation_id.trim().is_empty()
}

/// Ranks children containing `(x, y)` for bounded-backtracking drill.
/// Prefers exact hit over 1px DPI-padded hit, non-dead-end render shells, tighter bounding area,
/// concrete semantic controls on tie, and later z-order siblings (front-most overlay).
pub fn rank_drill_candidates(candidates: &[DrillCandidateMeta], x: i32, y: i32) -> Vec<usize> {
    let mut exact: Vec<&DrillCandidateMeta> = Vec::new();
    let mut padded: Vec<&DrillCandidateMeta> = Vec::new();
    for c in candidates {
        if c.rect.w <= MIN_VISIBLE_RECT_PX || c.rect.h <= MIN_VISIBLE_RECT_PX {
            continue;
        }
        if rect_contains_point(c.rect, x, y) {
            exact.push(c);
        } else if rect_contains_point_padded(c.rect, x, y, 1) {
            padded.push(c);
        }
    }
    let mut chosen = if !exact.is_empty() { exact } else { padded };
    chosen.sort_by(|a, b| {
        let a_dead = is_dead_end_render_shell(&a.control_type, &a.class_name, &a.name, &a.automation_id);
        let b_dead = is_dead_end_render_shell(&b.control_type, &b.class_name, &b.name, &b.automation_id);
        let a_area = (a.rect.w as i64) * (a.rect.h as i64);
        let b_area = (b.rect.w as i64) * (b.rect.h as i64);
        let a_sem = is_semantic_leaf_or_control(a);
        let b_sem = is_semantic_leaf_or_control(b);
        a_dead
            .cmp(&b_dead)
            .then_with(|| a_area.cmp(&b_area))
            .then_with(|| b_sem.cmp(&a_sem))
            .then_with(|| b.index.cmp(&a.index))
    });
    chosen.into_iter().map(|c| c.index).collect()
}

/// Picks the tightest out-of-flow popup/overlay container (`Window`/`Menu`/`Pane`/`List`/`ToolTip`)
/// that contains `(x, y)` and is strictly smaller than the full window backdrop.
pub fn pick_best_out_of_flow_popup(
    popups: &[DrillCandidateMeta],
    x: i32,
    y: i32,
    win_rect: ScreenRect,
) -> Option<usize> {
    let win_area = (win_rect.w.max(1) as i64) * (win_rect.h.max(1) as i64);
    popups
        .iter()
        .filter(|p| {
            p.rect.w > MIN_VISIBLE_RECT_PX
                && p.rect.h > MIN_VISIBLE_RECT_PX
                && p.name != "Anything-to-Prompt Overlay"
                && !is_dead_end_render_shell(&p.control_type, &p.class_name, &p.name, &p.automation_id)
                && rect_contains_point(p.rect, x, y)
                && ((p.rect.w as i64) * (p.rect.h as i64)) * 100 < win_area * 90
        })
        .min_by_key(|p| {
            let area = (p.rect.w as i64) * (p.rect.h as i64);
            let is_menu_or_dialog = matches!(p.control_type.as_str(), "Menu" | "Window" | "ToolTip" | "List");
            (if is_menu_or_dialog { 0u8 } else { 1u8 }, area, usize::MAX - p.index)
        })
        .map(|p| p.index)
}

/* ==================== Algorithm D: Cursor Shape Interactivity Signal ==================== */

/// Zero-latency pointer interactivity signal queried via `GetCursorInfo` + optional 50ms `WM_NCHITTEST`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CursorInteractivitySignal {
    pub is_hand: bool,
    pub is_ibeam: bool,
    pub nchittest_client: bool,
}

/// Returns `true` if a UIA element that would otherwise classify as `Background` should be
/// promoted to `HoverTargetKind::Element` because the OS cursor is an interactive pointer
/// (`IDC_HAND` or `IDC_IBEAM`) inside the window client area (`nchittest_client == true`)
/// over a compact non-backdrop element (< 35% of window area).
pub fn should_promote_background_by_cursor(
    info: &UiaElementInfo,
    win_rect: ScreenRect,
    win_class: &str,
    signal: CursorInteractivitySignal,
) -> bool {
    if !(signal.is_hand || signal.is_ibeam) || !signal.nchittest_client {
        return false;
    }
    if is_desktop_window_class(win_class) {
        return false;
    }
    if info.is_root_or_empty || matches!(info.control_type.as_str(), "Window" | "Document") {
        return false;
    }
    if info.rect.w <= MIN_VISIBLE_RECT_PX || info.rect.h <= MIN_VISIBLE_RECT_PX {
        return false;
    }
    let win_w = win_rect.w.max(1) as i64;
    let win_h = win_rect.h.max(1) as i64;
    let win_area = (win_w * win_h).max(1);
    let el_area = (info.rect.w as i64) * (info.rect.h as i64);
    el_area * 100 < win_area * MAX_CURSOR_PROMOTION_AREA_PCT
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pick::uia_fast::CachedStateValues;
    use crate::pick::{classify_hover_target, classify_hover_target_with_signals, HoverTargetKind};

    fn mk_snap(ct: &str, name: &str, x: i32, y: i32, w: i32, h: i32) -> CachedUiaSnapshot {
        CachedUiaSnapshot {
            name: name.into(),
            control_type_id: 0,
            control_type: ct.into(),
            automation_id: String::new(),
            class_name: String::new(),
            help_text: String::new(),
            raw_value: String::new(),
            rect: ScreenRect { x, y, w, h },
            process_id: 1000,
            native_window_handle: 0,
            runtime_id: Vec::new(),
            is_enabled: true,
            is_keyboard_focusable: false,
            is_offscreen: false,
            is_password: false,
            accelerator_key: String::new(),
            access_key: String::new(),
            legacy_name: String::new(),
            legacy_description: String::new(),
            legacy_role: 0,
            legacy_state: 0,
            legacy_default_action: String::new(),
            legacy_keyboard_shortcut: String::new(),
            pattern_flags: CachedPatternFlags::default(),
            state_values: CachedStateValues::default(),
        }
    }

    #[test]
    fn transparent_div_wrappers_do_not_consume_logical_depth() {
        // Simulate 24 nested anonymous <div> (Group) wrappers around a real Button
        let mut budget = DrillBudget::default();
        let no_flags = CachedPatternFlags::default();

        for _ in 0..24 {
            assert!(budget.can_descend());
            let transparent = is_transparent_wrapper("Group", "", "", &no_flags, "");
            assert!(transparent);
            budget = budget.advance(transparent);
        }

        // Physical depth reached 24 (> old hardcoded 16 limit), yet logical depth is still 0!
        assert_eq!(budget.physical_depth, 24);
        assert_eq!(budget.logical_depth, 0);
        assert!(budget.can_descend());

        // Reaching the semantic Button consumes logical depth
        let btn_flags = CachedPatternFlags {
            invoke: true,
            ..Default::default()
        };
        let btn_transparent = is_transparent_wrapper("Button", "提交", "", &btn_flags, "");
        assert!(!btn_transparent);
        let after_btn = budget.advance(btn_transparent);
        assert_eq!(after_btn.physical_depth, 25);
        assert_eq!(after_btn.logical_depth, 1);

        // Named or automation_id-bearing Group is NOT transparent
        assert!(!is_transparent_wrapper("Group", "Toolbar", "", &no_flags, ""));
        assert!(!is_transparent_wrapper("Group", "", "nav-root", &no_flags, ""));
        assert!(!is_transparent_wrapper("Custom", "", "", &no_flags, "Press"));

        // Hard physical ceiling (48) stops even all-transparent trees
        let mut deep = DrillBudget::default();
        for _ in 0..MAX_PHYSICAL_DEPTH {
            assert!(deep.can_descend());
            deep = deep.advance(true);
        }
        assert!(!deep.can_descend());
    }

    #[test]
    fn interactive_promotion_promotes_span_text_inside_compact_button() {
        let win = ScreenRect {
            x: 0,
            y: 0,
            w: 1920,
            h: 1080,
        };
        let leaf = mk_snap("Text", "提交", 212, 108, 44, 18);
        let mut btn = mk_snap("Button", "提交", 200, 100, 88, 34);
        btn.pattern_flags.invoke = true;
        btn.automation_id = "submit-btn".into();

        let decision = evaluate_interactive_promotion(&leaf, &[btn], (225, 115), win, Some(win))
            .expect("Text inside compact Button should promote");

        assert_eq!(decision.ancestor_index, 0);
        assert_eq!(decision.promoted_snapshot.control_type, "Button");
        assert_eq!(decision.promoted_snapshot.name, "提交");
        assert_eq!(decision.promoted_snapshot.automation_id, "submit-btn");
        assert!(decision.promoted_snapshot.pattern_flags.invoke);
        assert_eq!(
            decision.promoted_snapshot.rect,
            ScreenRect {
                x: 200,
                y: 100,
                w: 88,
                h: 34
            }
        );
    }

    #[test]
    fn interactive_promotion_rejects_oversized_card_container() {
        let win = ScreenRect {
            x: 0,
            y: 0,
            w: 1920,
            h: 1080,
        };
        let leaf = mk_snap("Text", "文章标题", 140, 140, 120, 24);
        let mut big_card = mk_snap("ListItem", "整条动态卡片", 100, 100, 800, 400);
        big_card.pattern_flags.invoke = true;

        assert!(
            evaluate_interactive_promotion(&leaf, &[big_card], (180, 150), win, Some(win))
                .is_none()
        );

        // Also reject when Pane/Document barrier sits between leaf and interactive ancestor
        let pane_barrier = mk_snap("Pane", "", 100, 100, 300, 120);
        let small_btn = mk_snap("Button", "外层按钮", 100, 100, 160, 40);
        assert!(evaluate_interactive_promotion(
            &leaf,
            &[pane_barrier, small_btn],
            (150, 120),
            win,
            Some(win)
        )
        .is_none());
    }

    #[test]
    fn interactive_promotion_preserves_leaf_label_for_unnamed_icon_button() {
        let win = ScreenRect {
            x: 0,
            y: 0,
            w: 1920,
            h: 1080,
        };
        // Small 16x16 icon inside a 48x36 unnamed Button (area ratio ~6.75, also compact icon button)
        let leaf = mk_snap("Image", "关闭", 516, 48, 16, 16);
        let mut btn = mk_snap("Button", "", 500, 38, 48, 36);
        btn.pattern_flags.invoke = true;

        let decision = evaluate_interactive_promotion(&leaf, &[btn], (520, 52), win, Some(win))
            .expect("Image inside unnamed compact Button should promote");

        assert_eq!(decision.promoted_snapshot.control_type, "Button");
        assert_eq!(decision.promoted_snapshot.name, "关闭");
        assert_eq!(decision.promoted_snapshot.rect.w, 48);
        assert_eq!(decision.promoted_snapshot.rect.h, 36);
    }

    #[test]
    fn interactive_promotion_skips_degenerate_rect_ancestor_and_promotes_outer_button() {
        let win = ScreenRect {
            x: 0,
            y: 0,
            w: 1920,
            h: 1080,
        };
        let leaf = mk_snap("Text", "保存", 210, 108, 40, 18);
        // Hop 0: broken 0x0 interactive wrapper (must NOT abort loop!)
        let mut broken_hop = mk_snap("Button", "", 0, 0, 0, 0);
        broken_hop.pattern_flags.invoke = true;
        // Hop 1: valid compact Button enclosing cursor
        let mut outer_btn = mk_snap("Button", "保存文档", 200, 100, 96, 36);
        outer_btn.pattern_flags.invoke = true;

        let decision = evaluate_interactive_promotion(
            &leaf,
            &[broken_hop, outer_btn],
            (225, 115),
            win,
            Some(win),
        )
        .expect("should skip 0x0 ancestor and promote to hop 1 Button");

        assert_eq!(decision.ancestor_index, 1);
        assert_eq!(decision.promoted_snapshot.name, "保存文档");
        assert_eq!(decision.promoted_snapshot.rect.w, 96);
    }

    #[test]
    fn viewport_clip_intersects_window_and_monitor_and_drops_empty() {
        let win = ScreenRect {
            x: 100,
            y: 100,
            w: 800,
            h: 600,
        };
        let mon = ScreenRect {
            x: 0,
            y: 0,
            w: 1920,
            h: 1080,
        };

        // Partially scrolled off the left edge of the window -> clipped cleanly
        let partial = ScreenRect {
            x: 60,
            y: 150,
            w: 100,
            h: 40,
        };
        assert_eq!(
            clip_element_rect(partial, win, Some(mon)),
            Some(ScreenRect {
                x: 100,
                y: 150,
                w: 60,
                h: 40,
            })
        );

        // Completely outside window -> None
        let outside_win = ScreenRect {
            x: 950,
            y: 200,
            w: 80,
            h: 32,
        };
        assert_eq!(clip_element_rect(outside_win, win, Some(mon)), None);

        // Window extending off right side of monitor -> clipped to monitor edge
        let wide_win = ScreenRect {
            x: 1500,
            y: 100,
            w: 800,
            h: 600,
        };
        let edge_btn = ScreenRect {
            x: 1880,
            y: 140,
            w: 100,
            h: 30,
        };
        assert_eq!(
            clip_element_rect(edge_btn, wide_win, Some(mon)),
            Some(ScreenRect {
                x: 1880,
                y: 140,
                w: 40,
                h: 30,
            })
        );
    }

    #[test]
    fn browser_offscreen_exemption_rescues_chrome_edit_under_cursor() {
        let visible = Some(ScreenRect {
            x: 300,
            y: 200,
            w: 240,
            h: 34,
        });

        // Chrome Edit reporting raw IsOffscreen=true while cursor is inside visible rect -> rescued!
        assert!(!is_effectively_offscreen(
            "Edit",
            true,
            visible,
            (360, 215),
            "chrome.exe"
        ));
        assert!(!is_effectively_offscreen(
            "ListItem",
            true,
            visible,
            (360, 215),
            "msedge.exe"
        ));
        assert!(!is_effectively_offscreen(
            "TreeItem",
            true,
            visible,
            (360, 215),
            "code.exe"
        ));

        // Cursor outside visible rect -> still offscreen
        assert!(is_effectively_offscreen(
            "Edit",
            true,
            visible,
            (100, 100),
            "chrome.exe"
        ));

        // Universal geometry-first rule: ANY visible clipped control containing the live cursor
        // is NOT offscreen even when Qt5/WinUI3/WebView2/Win32 reports stale IsOffscreen=true!
        assert!(!is_effectively_offscreen(
            "Button",
            true,
            visible,
            (360, 215),
            "wps.exe"
        ));
        assert!(!is_effectively_offscreen(
            "Button",
            true,
            visible,
            (360, 215),
            "anything-to-prompt.exe"
        ));
        assert!(!is_effectively_offscreen(
            "Edit",
            true,
            visible,
            (360, 215),
            "explorer.exe"
        ));

        // Clipped rect is None -> always offscreen regardless of raw flag
        assert!(is_effectively_offscreen(
            "Button",
            false,
            None,
            (360, 215),
            "chrome.exe"
        ));
    }

    #[test]
    fn cursor_hand_promotes_compact_unnamed_custom_control_to_element() {
        let win = ScreenRect {
            x: 0,
            y: 0,
            w: 1600,
            h: 1000,
        };
        let unnamed_custom = UiaElementInfo {
            control_type: "Custom".into(),
            rect: ScreenRect {
                x: 200,
                y: 150,
                w: 80,
                h: 32,
            },
            ..Default::default()
        };

        // Without cursor signal, unnamed/classless Custom defaults to Background
        assert_eq!(
            classify_hover_target(&unnamed_custom, win, "Chrome_WidgetWin_1"),
            HoverTargetKind::Background
        );

        // With IDC_HAND cursor signal, compact Custom promotes to immediate Element!
        let hand = CursorInteractivitySignal {
            is_hand: true,
            is_ibeam: false,
            nchittest_client: true,
        };
        assert_eq!(
            classify_hover_target_with_signals(&unnamed_custom, win, "Chrome_WidgetWin_1", hand),
            HoverTargetKind::Element
        );

        // Huge 70%-area map/whiteboard drag canvas with hand cursor MUST remain Background!
        let huge_canvas = UiaElementInfo {
            control_type: "Custom".into(),
            rect: ScreenRect {
                x: 50,
                y: 80,
                w: 1400,
                h: 800,
            },
            ..Default::default()
        };
        assert_eq!(
            classify_hover_target_with_signals(&huge_canvas, win, "Chrome_WidgetWin_1", hand),
            HoverTargetKind::Background
        );

        // Non-client hit (e.g. window caption/resize border or R1 forbidden process) MUST block promotion
        let hand_non_client = CursorInteractivitySignal {
            is_hand: true,
            is_ibeam: false,
            nchittest_client: false,
        };
        assert_eq!(
            classify_hover_target_with_signals(
                &unnamed_custom,
                win,
                "Chrome_WidgetWin_1",
                hand_non_client
            ),
            HoverTargetKind::Background
        );

        // Desktop wallpaper with hand cursor MUST remain Background
        assert_eq!(
            classify_hover_target_with_signals(&unnamed_custom, win, "Progman", hand),
            HoverTargetKind::Background
        );
    }


    #[test]
    fn target_ownership_allows_hosted_webview_pids_and_rejects_foreign_hwnd() {
        // Same PID -> allowed
        assert!(element_belongs_to_target(100, 0, 0x1000, false, &[100, 200]));
        // Hosted WebView2 child PID (no native HWND on DOM node) -> allowed
        assert!(element_belongs_to_target(200, 0, 0x1000, false, &[100, 200]));
        // Child HWND inside target tree -> allowed
        assert!(element_belongs_to_target(200, 0x2000, 0x1000, true, &[100, 200]));
        // Foreign window behind transparent floating window -> rejected even if PID unknown
        assert!(!element_belongs_to_target(999, 0x9999, 0x1000, false, &[100, 200]));
        assert!(!element_belongs_to_target(999, 0, 0x1000, false, &[100, 200]));
    }

    #[test]
    fn inner_aria_dialog_is_not_classified_as_desktop_top_window() {
        let win = ScreenRect { x: 0, y: 0, w: 1920, h: 1080 };
        let dialog = ScreenRect { x: 600, y: 200, w: 420, h: 320 };
        // Inner ARIA role="dialog" (CT_WINDOW=50032) with grandparent & smaller than window -> NOT top window
        assert!(!is_desktop_top_window(50032, dialog, win, 0, 0x1000, true));
        // Actual top-level window matching root_hwnd -> IS top window
        assert!(is_desktop_top_window(50032, win, win, 0x1000, 0x1000, true));
        // Full-size nested Window covering >=85% -> IS top window
        assert!(is_desktop_top_window(50032, win, win, 0, 0x1000, true));
        // Concrete Button is never a top window
        assert!(!is_desktop_top_window(50000, dialog, win, 0, 0x1000, false));
    }

    #[test]
    fn drill_candidate_ranking_skips_dead_end_d3d_and_prefers_tighter_semantic_control() {
        let cands = vec![
            DrillCandidateMeta {
                index: 0,
                control_type: "Pane".into(),
                name: String::new(),
                automation_id: String::new(),
                class_name: "Intermediate D3D Window".into(),
                rect: ScreenRect { x: 100, y: 100, w: 40, h: 40 },
                is_offscreen: false,
            },
            DrillCandidateMeta {
                index: 1,
                control_type: "Group".into(),
                name: String::new(),
                automation_id: String::new(),
                class_name: String::new(),
                rect: ScreenRect { x: 100, y: 100, w: 80, h: 40 },
                is_offscreen: false,
            },
            DrillCandidateMeta {
                index: 2,
                control_type: "Button".into(),
                name: "设置".into(),
                automation_id: "btn-settings".into(),
                class_name: String::new(),
                rect: ScreenRect { x: 100, y: 100, w: 80, h: 40 },
                is_offscreen: false,
            },
        ];
        let ranked = rank_drill_candidates(&cands, 120, 120);
        // Button (idx 2) beats anonymous Group (idx 1) of equal area, and BOTH beat dead-end D3D shell (idx 0)
        assert_eq!(ranked, vec![2, 1, 0]);
    }

    #[test]
    fn out_of_flow_popup_rescue_prefers_compact_menu_over_window_backdrop() {
        let win = ScreenRect { x: 0, y: 0, w: 1920, h: 1080 };
        let popups = vec![
            DrillCandidateMeta {
                index: 0,
                control_type: "Pane".into(),
                name: "AppRoot".into(),
                automation_id: String::new(),
                class_name: String::new(),
                rect: ScreenRect { x: 0, y: 0, w: 1900, h: 1050 },
                is_offscreen: false,
            },
            DrillCandidateMeta {
                index: 1,
                control_type: "Menu".into(),
                name: "下拉菜单".into(),
                automation_id: String::new(),
                class_name: String::new(),
                rect: ScreenRect { x: 400, y: 200, w: 220, h: 300 },
                is_offscreen: false,
            },
        ];
        assert_eq!(pick_best_out_of_flow_popup(&popups, 450, 250, win), Some(1));
        assert_eq!(pick_best_out_of_flow_popup(&popups, 50, 50, win), None);
    }

    #[test]
    fn empty_runtime_id_does_not_falsely_equate_distinct_elements() {
        let win = ScreenRect { x: 0, y: 0, w: 1200, h: 800 };
        let btn = ScreenRect { x: 100, y: 40, w: 32, h: 32 };
        assert!(!is_same_uia_element(&[], 50032, win, 10, "App", "", &[], 50000, btn, 0, "Save", ""));
        assert!(is_same_uia_element(&[], 50000, btn, 0, "Save", "", &[], 50000, btn, 0, "Save", ""));
        assert!(!is_same_uia_element(&[42, 1], 50000, btn, 0, "Save", "", &[42, 2], 50000, btn, 0, "Save", ""));
        assert!(is_same_uia_element(&[42, 1], 50000, btn, 0, "Save", "", &[42, 1], 50000, win, 99, "Diff", "x"));
    }

    #[test]
    fn light_transparent_wrapper_preserves_compact_button_classes() {
        let btn_rc = ScreenRect { x: 10, y: 10, w: 28, h: 28 };
        let panel_rc = ScreenRect { x: 0, y: 0, w: 800, h: 600 };
        assert!(!is_light_transparent_wrapper("Group", "", "", "KToolButton", btn_rc));
        assert!(!is_light_transparent_wrapper("Custom", "", "", "KPromeTab", btn_rc));
        assert!(is_light_transparent_wrapper("Pane", "", "", "Qt5QWindowIcon", panel_rc));
        assert!(is_light_transparent_wrapper("Group", "", "", "", btn_rc));
    }
}
