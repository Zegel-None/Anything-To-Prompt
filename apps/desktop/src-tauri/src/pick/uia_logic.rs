//! Pure-logic UIA precision refinement algorithms (Stage 2 + Wave M3, zero Win32/COM deps
//! in core logic; DPI convenience wrappers reuse M1 `grounding::dpi_scale_for_point` / `dip_to_px`).
//!
//! Covers deterministic, unit-tested algorithms:
//! - Algorithm A: Logical depth drill budget & anonymous layout wrapper stripping
//!   (`is_transparent_wrapper`, `is_anonymous_layout_wrapper_info`, `strip_anonymous_layout_wrappers`,
//!   `classify_functional_atom`, `DrillBudget`) inspired by `cua-driver` so deeply nested
//!   Electron/React anonymous `Group`/`Pane`/`Custom`/`Generic` wrappers are stripped cleanly.
//! - Algorithm B (Iron Law 1): Interactive Promotion (`evaluate_interactive_promotion` &
//!   `evaluate_interactive_promotion_with_dpi`) with 8-hop depth and DIP-scaled `600x200dip` bounds
//!   so deep icons + text + badges inside `Button`/`MenuItem`/`TabItem`/`SplitButton` always
//!   cluster into one interactive atom, while Iron Law 2 keeps canvas work atoms granular.
//! - Algorithm C: Viewport/monitor intersection clipping (`clip_element_rect`) and
//!   Chromium/Electron `IsOffscreen` false-positive exemption (`is_effectively_offscreen`).
//! - Algorithm D: Cursor shape interactivity signal (`CursorInteractivitySignal` &
//!   `should_promote_background_by_cursor`) + Padded-Card Whitespace Locking
//!   (`resolve_padded_card_whitespace` & `resolve_padded_card_from_ancestors`) so hovering
//!   inside bounded card margins locks the whole card without penetrating to window background.
//! - Algorithm E (Iron Law 3): Reading-flow inline `Text`/`span` natural paragraph & whole-`Image`
//!   card coalescing (`merge_reading_flow_atoms`, `merge_same_line_text_snapshots`).

use crate::captures::ScreenRect;
use crate::pick::grounding::{
    dip_to_px, dpi_scale_for_point, is_likely_dynamic_id, sanitize_dpi_scale,
    select_stable_class_token,
};
use crate::pick::types::HoverTargetKind;
use crate::pick::uia_fast::{CachedPatternFlags, CachedUiaSnapshot};
use crate::pick::{is_desktop_window_class, truncate_chars, UiaElementInfo};

/// Hard physical tree drill ceiling (prevents pathological recursion on deep DOMs).
pub const MAX_PHYSICAL_DEPTH: usize = 48;
/// Semantic (non-transparent) tree drill ceiling.
pub const MAX_LOGICAL_DEPTH: usize = 16;
/// Maximum siblings scanned per level during containment drill.
pub const MAX_SIBLINGS_PER_LEVEL: usize = 120;

/// Maximum upward parent hops checked for Interactive Promotion (Iron Law 1: 3 -> 8 hops).
pub const MAX_PROMOTION_ANCESTOR_HOPS: usize = 8;
/// Maximum promoted parent width in logical DIPs (blocks full-width cards/lists).
pub const MAX_PROMOTION_PARENT_W: i32 = 600;
/// Alias clarifying `MAX_PROMOTION_PARENT_W` is expressed in logical DIPs.
pub const MAX_PROMOTION_PARENT_W_DIP: i32 = MAX_PROMOTION_PARENT_W;
/// Maximum promoted parent height in logical DIPs (blocks tall cards/forms).
pub const MAX_PROMOTION_PARENT_H: i32 = 200;
/// Alias clarifying `MAX_PROMOTION_PARENT_H` is expressed in logical DIPs.
pub const MAX_PROMOTION_PARENT_H_DIP: i32 = MAX_PROMOTION_PARENT_H;
/// Maximum parent-to-leaf area ratio for non-button containers unless compact icon button.
pub const MAX_PROMOTION_AREA_RATIO: i64 = 12;
/// Compact icon-button width exemption in logical DIPs for small icons centered inside buttons.
pub const COMPACT_ICON_BUTTON_MAX_W: i32 = 180;
/// Compact icon-button height exemption in logical DIPs for small icons centered inside buttons.
pub const COMPACT_ICON_BUTTON_MAX_H: i32 = 64;

/// Maximum percentage of target window area eligible for padded-card whitespace locking (< 50%).
pub const MAX_CARD_WHITESPACE_AREA_PCT: i64 = 50;
/// Maximum percentage of target window width eligible for padded-card whitespace locking (< 75%).
pub const MAX_CARD_WHITESPACE_WIDTH_PCT: i64 = 75;
/// Maximum percentage of target window height eligible for padded-card whitespace locking (< 60%).
pub const MAX_CARD_WHITESPACE_HEIGHT_PCT: i64 = 60;
/// Minimum card width/height in logical DIPs for padded-card whitespace locking.
pub const MIN_CARD_WHITESPACE_DIM_DIP: i32 = 24;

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
    "ToggleButton",
    "ComboBox",
    "ListItem",
    "TreeItem",
    "Slider",
    "Spinner",
];

/// Core atomic action controls whose deep icons, labels, and badges ALWAYS cluster into one atom
/// whenever the control fits within `MAX_PROMOTION_PARENT_W_DIP x MAX_PROMOTION_PARENT_H_DIP`.
const CORE_BUTTON_CLUSTER_ROLES: &[&str] = &[
    "Button",
    "MenuItem",
    "TabItem",
    "SplitButton",
    "ToggleButton",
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

/// Identifies anonymous layout-only wrappers (`Group`/`Pane`/`Custom`/`Generic` with empty `name`,
/// empty or dynamic `automation_id`, no interactive patterns, and empty `legacy_default_action`).
/// Such wrappers consume `physical_depth` but NOT `logical_depth`.
pub fn is_transparent_wrapper(
    control_type: &str,
    name: &str,
    automation_id: &str,
    flags: &CachedPatternFlags,
    legacy_default_action: &str,
) -> bool {
    let aid = automation_id.trim();
    matches!(
        control_type.trim(),
        "Group" | "Pane" | "Custom" | "Generic" | ""
    ) && name.trim().is_empty()
        && (aid.is_empty() || is_likely_dynamic_id(aid))
        && !has_interactive_pattern(flags)
        && legacy_default_action.trim().is_empty()
}

/// Core functional atom taxonomy aligned with Component 4's 4 Iron Laws and `cua-driver`
/// anonymous wrapper pruning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FunctionalAtomKind {
    /// Iron Law 1: Actionable UI controls (`Button`, `MenuItem`, `TabItem`, `SplitButton`, etc.)
    /// whose inner icons/labels/badges promote into a single whole atom.
    InteractiveControl,
    /// Iron Law 2: Granular canvas / document / spreadsheet work items (`DataItem`, `HeaderItem`,
    /// independent shapes, diagram nodes, canvas text boxes) that stay distinct and never merge
    /// into the enclosing canvas.
    CanvasObject,
    /// Iron Law 3: Display / reading-flow content (`Text`, `Image`) that coalesces same-line
    /// spans into natural paragraphs or consolidates whole `Image` cards.
    ReadingContent,
    /// Bounded semantic card / panel container eligible for padded-whitespace card locking.
    SemanticCard,
    /// Anonymous pure-layout `Group`/`Pane`/`Custom`/`Generic` nesting wrapper — stripped.
    AnonymousWrapper,
    /// Top-level `Window`/`Document` root or oversized window backdrop plate.
    Backdrop,
}

fn has_interactive_affordance_info(info: &UiaElementInfo) -> bool {
    if has_explicit_pattern_or_action_info(info) {
        return true;
    }
    info.affordance.as_ref().is_some_and(|aff| aff.focusable)
}

/// Checks only explicit interactive patterns (`Invoke`/`Toggle`/`SelectionItem`/`ExpandCollapse`/
/// `Value`/`RangeValue`) or default actions, excluding bare `focusable` flags commonly set on
/// Win32 wrapper `Pane`s such as `TrayNotifyWnd` and `MSTaskSwWClass`.
pub(crate) fn has_explicit_pattern_or_action_info(info: &UiaElementInfo) -> bool {
    if !info.legacy_default_action.trim().is_empty() {
        return true;
    }
    let Some(aff) = info.affordance.as_ref() else {
        return false;
    };
    if !aff.default_action.trim().is_empty() {
        return true;
    }
    aff.patterns.iter().any(|p| {
        matches!(
            p.as_str(),
            "Invoke" | "Toggle" | "SelectionItem" | "ExpandCollapse" | "Value" | "RangeValue"
        )
    })
}

fn is_compact_button_class_hint(class_name: &str, rect: ScreenRect) -> bool {
    let compact = rect.w > 0 && rect.h > 0 && rect.w <= 180 && rect.h <= 90;
    if !compact {
        return false;
    }
    let cls = class_name.trim().to_ascii_lowercase();
    cls.contains("button")
        || cls.contains("toolbtn")
        || cls.contains("tab")
        || cls.contains("menuitem")
}

/// Returns `true` when `info` is an anonymous, non-interactive pure-layout wrapper
/// (`Group`/`Pane`/`Custom`/`Generic`) with no semantic label, no stable `automation_id`,
/// no stable control class token, and no interactive affordance (`cua-driver` wrapper pruning).
pub fn is_anonymous_layout_wrapper_info(info: &UiaElementInfo) -> bool {
    if !matches!(
        info.control_type.trim(),
        "Group" | "Pane" | "Custom" | "Generic" | ""
    ) {
        return false;
    }
    if info.is_root_or_empty {
        return false;
    }
    if !info.name.trim().is_empty()
        || !info.help_text.trim().is_empty()
        || !info.text_snippet.trim().is_empty()
        || (!info.value.trim().is_empty() && info.value != "[PASSWORD_REDACTED]")
    {
        return false;
    }
    let aid = info.automation_id.trim();
    if !aid.is_empty() && !is_likely_dynamic_id(aid) {
        return false;
    }
    if has_interactive_affordance_info(info) {
        return false;
    }
    if is_compact_button_class_hint(&info.class_name, info.rect)
        || select_stable_class_token(&info.class_name).is_some()
    {
        return false;
    }
    true
}

/// Snapshot-level counterpart to `is_anonymous_layout_wrapper_info` for cached UIA walks.
pub fn is_anonymous_layout_wrapper_snapshot(snap: &CachedUiaSnapshot) -> bool {
    if !matches!(
        snap.control_type.trim(),
        "Group" | "Pane" | "Custom" | "Generic" | ""
    ) {
        return false;
    }
    let (resolved_name, resolved_help) = snap.resolved_name_and_help();
    if !resolved_name.is_empty()
        || !resolved_help.is_empty()
        || !snap.raw_value.trim().is_empty()
    {
        return false;
    }
    let aid = snap.automation_id.trim();
    if !aid.is_empty() && !is_likely_dynamic_id(aid) {
        return false;
    }
    if has_interactive_pattern(&snap.pattern_flags)
        || snap.is_keyboard_focusable
        || !snap.legacy_default_action.trim().is_empty()
    {
        return false;
    }
    if is_compact_button_class_hint(&snap.class_name, snap.rect)
        || select_stable_class_token(&snap.class_name).is_some()
    {
        return false;
    }
    true
}

/// Strips anonymous pure-layout `Group`/`Pane`/`Custom`/`Generic` wrappers from a UIA element list,
/// preserving all interactive controls, canvas objects, reading-flow atoms, and semantic cards.
pub fn strip_anonymous_layout_wrappers(elements: &[UiaElementInfo]) -> Vec<UiaElementInfo> {
    elements
        .iter()
        .filter(|el| !is_anonymous_layout_wrapper_info(el))
        .cloned()
        .collect()
}

/// Strips anonymous pure-layout wrapper snapshots from a cached UIA node sequence.
pub fn strip_anonymous_wrapper_snapshots(nodes: &[CachedUiaSnapshot]) -> Vec<CachedUiaSnapshot> {
    nodes
        .iter()
        .filter(|n| !is_anonymous_layout_wrapper_snapshot(n))
        .cloned()
        .collect()
}

fn contains_canvas_container_keyword(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    const KEYWORDS: &[&str] = &[
        "canvas",
        "artboard",
        "whiteboard",
        "diagram",
        "slide",
        "stage",
        "figma",
        "canva",
        "xmind",
        "miro",
        "excalidraw",
        "visio",
        "drawing",
        "worksheet",
        "spreadsheet",
    ];
    KEYWORDS.iter().any(|kw| lower.contains(kw))
}

fn contains_canvas_object_keyword(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    const KEYWORDS: &[&str] = &[
        "shape",
        "diagram-node",
        "canvas-node",
        "canvas-item",
        "slide-item",
        "artboard-item",
        "connector",
        "vector",
        "svg",
        "textbox",
        "chart",
        "cell",
    ];
    KEYWORDS.iter().any(|kw| lower.contains(kw))
}

/// Returns `true` when an ancestor snapshot represents a design/document/spreadsheet canvas
/// container that must NOT absorb inner granular work items during Interactive Promotion (Iron Law 2).
pub fn is_canvas_container_snapshot(snap: &CachedUiaSnapshot, win_rect: ScreenRect) -> bool {
    if CORE_BUTTON_CLUSTER_ROLES.contains(&snap.control_type.as_str())
        || matches!(
            snap.control_type.as_str(),
            "Hyperlink" | "CheckBox" | "RadioButton" | "ComboBox" | "Edit" | "Slider" | "Spinner"
        )
    {
        return false;
    }
    let has_canvas_hint = contains_canvas_container_keyword(&snap.class_name)
        || contains_canvas_container_keyword(&snap.automation_id)
        || contains_canvas_container_keyword(&snap.name);
    if !has_canvas_hint {
        return false;
    }
    if win_rect.w <= 0 || win_rect.h <= 0 {
        return true;
    }
    let el_area = (snap.rect.w.max(0) as i64) * (snap.rect.h.max(0) as i64);
    let win_area = (win_rect.w as i64) * (win_rect.h as i64);
    el_area * 100 >= win_area * 10 || snap.rect.w >= 240 || snap.rect.h >= 160
}

/// Iron Law 2 detector: returns `true` when `info` represents a granular work atom inside a
/// design, diagram, slide, or spreadsheet canvas (independent text box, vector shape, or cell)
/// that must remain separate rather than merging into the enclosing canvas or reading stream.
pub fn is_canvas_work_atom(info: &UiaElementInfo, win_rect: ScreenRect) -> bool {
    if info.is_root_or_empty || matches!(info.control_type.as_str(), "Window" | "Document") {
        return false;
    }
    if matches!(info.control_type.as_str(), "DataItem" | "HeaderItem") {
        return true;
    }
    if win_rect.w > 0 && win_rect.h > 0 {
        let el_area = (info.rect.w.max(0) as i64) * (info.rect.h.max(0) as i64);
        let win_area = (win_rect.w as i64) * (win_rect.h as i64);
        if el_area * 100 >= win_area * MAX_CARD_WHITESPACE_AREA_PCT {
            return false;
        }
    }
    let self_is_canvas_obj = contains_canvas_object_keyword(&info.class_name)
        || contains_canvas_object_keyword(&info.automation_id)
        || contains_canvas_object_keyword(&info.name);
    if self_is_canvas_obj {
        return true;
    }
    let in_canvas_ancestor = info
        .ancestors
        .iter()
        .any(|anc| contains_canvas_container_keyword(anc));
    in_canvas_ancestor
        && matches!(
            info.control_type.as_str(),
            "Text" | "Image" | "Custom" | "Group" | "Generic"
        )
        && !is_anonymous_layout_wrapper_info(info)
}

fn is_rect_within_card_bounds(rect: ScreenRect, win_rect: ScreenRect) -> bool {
    if rect.w <= MIN_VISIBLE_RECT_PX
        || rect.h <= MIN_VISIBLE_RECT_PX
        || win_rect.w <= MIN_VISIBLE_RECT_PX
        || win_rect.h <= MIN_VISIBLE_RECT_PX
    {
        return false;
    }
    let win_w = win_rect.w as i64;
    let win_h = win_rect.h as i64;
    let win_area = win_w * win_h;
    let el_w = rect.w as i64;
    let el_h = rect.h as i64;
    let el_area = el_w * el_h;
    el_area * 100 < win_area * MAX_CARD_WHITESPACE_AREA_PCT
        && el_w * 100 < win_w * MAX_CARD_WHITESPACE_WIDTH_PCT
        && el_h * 100 < win_h * MAX_CARD_WHITESPACE_HEIGHT_PCT
}

/// Classifies a `UiaElementInfo` into one of the core `FunctionalAtomKind` categories.
pub fn classify_functional_atom(info: &UiaElementInfo, win_rect: ScreenRect) -> FunctionalAtomKind {
    if info.is_root_or_empty || matches!(info.control_type.as_str(), "Window" | "Document") {
        return FunctionalAtomKind::Backdrop;
    }
    if is_anonymous_layout_wrapper_info(info) {
        return FunctionalAtomKind::AnonymousWrapper;
    }
    if is_canvas_work_atom(info, win_rect) {
        return FunctionalAtomKind::CanvasObject;
    }
    let ct = info.control_type.as_str();
    let is_atomic_interactive_role = matches!(
        ct,
        "Button"
            | "Hyperlink"
            | "MenuItem"
            | "TabItem"
            | "SplitButton"
            | "ToggleButton"
            | "CheckBox"
            | "RadioButton"
            | "ComboBox"
            | "Edit"
            | "Slider"
            | "Spinner"
            | "Thumb"
            | "ListItem"
            | "TreeItem"
    );
    if is_atomic_interactive_role {
        return FunctionalAtomKind::InteractiveControl;
    }
    if matches!(ct, "Text" | "Image") {
        return FunctionalAtomKind::ReadingContent;
    }
    if has_interactive_affordance_info(info) && is_rect_within_card_bounds(info.rect, win_rect) {
        return FunctionalAtomKind::InteractiveControl;
    }
    if is_rect_within_card_bounds(info.rect, win_rect) {
        FunctionalAtomKind::SemanticCard
    } else {
        FunctionalAtomKind::Backdrop
    }
}

/// Snapshot-level counterpart to `classify_functional_atom`.
pub fn classify_snapshot_atom(snap: &CachedUiaSnapshot, win_rect: ScreenRect) -> FunctionalAtomKind {
    if matches!(snap.control_type.as_str(), "Window" | "Document") {
        return FunctionalAtomKind::Backdrop;
    }
    if is_anonymous_layout_wrapper_snapshot(snap) {
        return FunctionalAtomKind::AnonymousWrapper;
    }
    if matches!(snap.control_type.as_str(), "DataItem" | "HeaderItem")
        || (!is_canvas_container_snapshot(snap, win_rect)
            && (contains_canvas_object_keyword(&snap.class_name)
                || contains_canvas_object_keyword(&snap.automation_id)))
    {
        return FunctionalAtomKind::CanvasObject;
    }
    let ct = snap.control_type.as_str();
    if is_interactive_promotion_role(ct) || matches!(ct, "Edit" | "Thumb") {
        return FunctionalAtomKind::InteractiveControl;
    }
    if matches!(ct, "Text" | "Image") {
        return FunctionalAtomKind::ReadingContent;
    }
    if (has_interactive_pattern(&snap.pattern_flags) || !snap.legacy_default_action.trim().is_empty())
        && is_rect_within_card_bounds(snap.rect, win_rect)
    {
        return FunctionalAtomKind::InteractiveControl;
    }
    if is_rect_within_card_bounds(snap.rect, win_rect) {
        FunctionalAtomKind::SemanticCard
    } else {
        FunctionalAtomKind::Backdrop
    }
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

/// Hard-bounded node + depth + deadline budget for deep UIA tree walks (P0-2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WalkStopReason {
    MaxDepth,
    MaxNodes,
    Deadline,
}

#[derive(Debug, Clone)]
pub struct UiaWalkBudget {
    max_depth: usize,
    max_nodes: usize,
    visited_nodes: usize,
    deadline: Option<std::time::Instant>,
}

impl UiaWalkBudget {
    pub fn new(
        max_depth: usize,
        max_nodes: usize,
        deadline: Option<std::time::Instant>,
    ) -> Self {
        Self {
            max_depth,
            max_nodes,
            visited_nodes: 0,
            deadline,
        }
    }

    pub fn try_visit(
        &mut self,
        depth: usize,
        now: std::time::Instant,
    ) -> Result<(), WalkStopReason> {
        if depth > self.max_depth {
            return Err(WalkStopReason::MaxDepth);
        }
        if self.deadline.is_some_and(|dl| now >= dl) {
            return Err(WalkStopReason::Deadline);
        }
        if self.visited_nodes >= self.max_nodes {
            return Err(WalkStopReason::MaxNodes);
        }
        self.visited_nodes += 1;
        Ok(())
    }

    pub fn visited_nodes(&self) -> usize {
        self.visited_nodes
    }
}

/* ==================== Algorithm B: Interactive Parent Promotion ==================== */

/// Leaf/presentation control types eligible to be promoted to a compact interactive parent.
pub fn is_promotable_leaf(snap: &CachedUiaSnapshot) -> bool {
    matches!(
        snap.control_type.as_str(),
        "Text" | "Image" | "Group" | "Custom" | "Generic"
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

/// Evaluates whether a non-interactive leaf node (`Text`/`Image`/`Group`/`Custom`/`Generic`)
/// should be promoted to a compact interactive ancestor within `MAX_PROMOTION_ANCESTOR_HOPS` (8)
/// levels, using the live per-monitor DPI scale at `cursor_pt` to convert `600x200dip` bounds
/// into physical pixels (Iron Law 1 + Iron Law 2 canvas-granularity guard).
pub fn evaluate_interactive_promotion(
    leaf: &CachedUiaSnapshot,
    ancestors_inner_to_outer: &[CachedUiaSnapshot],
    cursor_pt: (i32, i32),
    win_rect: ScreenRect,
    monitor_rect: Option<ScreenRect>,
) -> Option<PromotionDecision> {
    let dpi_scale = dpi_scale_for_point(cursor_pt.0, cursor_pt.1);
    evaluate_interactive_promotion_with_dpi(
        leaf,
        ancestors_inner_to_outer,
        cursor_pt,
        win_rect,
        monitor_rect,
        dpi_scale,
    )
}

/// Deterministic DPI-parameterized implementation of `evaluate_interactive_promotion`.
/// Converts `MAX_PROMOTION_PARENT_W` (600dip), `MAX_PROMOTION_PARENT_H` (200dip), and
/// `COMPACT_ICON_BUTTON_MAX_W/H` (180x64dip) via `grounding::dip_to_px`.
pub fn evaluate_interactive_promotion_with_dpi(
    leaf: &CachedUiaSnapshot,
    ancestors_inner_to_outer: &[CachedUiaSnapshot],
    cursor_pt: (i32, i32),
    win_rect: ScreenRect,
    monitor_rect: Option<ScreenRect>,
    dpi_scale: f64,
) -> Option<PromotionDecision> {
    if !is_promotable_leaf(leaf) {
        return None;
    }

    let scale = sanitize_dpi_scale(dpi_scale);
    let max_parent_w_px = dip_to_px(MAX_PROMOTION_PARENT_W, scale);
    let max_parent_h_px = dip_to_px(MAX_PROMOTION_PARENT_H, scale);
    let compact_icon_w_px = dip_to_px(COMPACT_ICON_BUTTON_MAX_W, scale);
    let compact_icon_h_px = dip_to_px(COMPACT_ICON_BUTTON_MAX_H, scale);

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
        // Iron Law 2: never swallow independent canvas text/shape/image atoms into a canvas container.
        if is_canvas_container_snapshot(anc, win_rect) {
            break;
        }

        let is_core_button = CORE_BUTTON_CLUSTER_ROLES.contains(&anc.control_type.as_str());
        let is_interactive = is_core_button
            || is_interactive_promotion_role(&anc.control_type)
            || has_promotion_pattern(&anc.pattern_flags)
            || !anc.legacy_default_action.trim().is_empty();
        if !is_interactive {
            continue;
        }

        let Some(clipped) = clip_element_rect(anc.rect, win_rect, monitor_rect) else {
            continue;
        };
        if clipped.w > max_parent_w_px || clipped.h > max_parent_h_px {
            continue;
        }

        let parent_area = (clipped.w as i64) * (clipped.h as i64);
        let is_compact_icon_btn =
            clipped.w <= compact_icon_w_px && clipped.h <= compact_icon_h_px;
        // Core button/menu/tab/split-button roles always cluster their deep icons + text + tiny
        // badges as one atom (Iron Law 1); non-button interactive containers still enforce area ratio.
        if !is_core_button
            && leaf_area > 0
            && !is_compact_icon_btn
            && parent_area > leaf_area * MAX_PROMOTION_AREA_RATIO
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
/// Expanded branch ceiling for top-level shells (`physical_depth <= 1`) where multiple overlapping
/// Win32 legacy wrappers, XAML Islands (`InputSite`), or multi-Document hosts coexist.
pub const MAX_ROOT_BACKTRACK_BRANCHES: usize = 6;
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
    if !matches!(
        control_type.trim(),
        "Pane" | "Custom" | "Group" | "Generic" | ""
    ) {
        return false;
    }
    let aid = automation_id.trim();
    if !name.trim().is_empty() || (!aid.is_empty() && !is_likely_dynamic_id(aid)) {
        return false;
    }
    if is_compact_button_class_hint(class_name, rect) {
        return false;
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

/// Returns `true` for generic Chromium accessibility root IDs that every `Document`
/// carries even when empty (such as `"RootWebArea"`), so an unnamed `data:text/html` splash
/// Document does not masquerade as a concrete named semantic target over the real Document.
pub fn is_generic_document_automation_id(aid: &str) -> bool {
    aid.trim().eq_ignore_ascii_case("RootWebArea")
}

/// Identifies Win11 XAML Island / Composition host window classes that may host real child UIA
/// controls underneath a multi-tree desktop window (such as `Shell_TrayWnd`), while still remaining
/// ineligible as final leaf pick targets when empty.
pub fn is_xaml_island_host_class(class_name: &str) -> bool {
    let cls = class_name.trim();
    cls.eq_ignore_ascii_case("Windows.UI.Input.InputSite.WindowClass")
        || cls.eq_ignore_ascii_case("Windows.UI.Composition.DesktopWindowContentBridge")
}

/// Identifies container control types that can act as empty legacy Win32/DOM wrappers when they
/// contain zero visible semantic children. Strictly excludes `CT_GROUP` / `CT_CUSTOM` so compact
/// custom buttons (e.g. Qt `KToolButton`/`KPromeTab`) and padded Web cards are never downgraded.
pub fn is_hollow_container_control_type(control_type_id: i32) -> bool {
    use crate::pick::uia_fast::{CT_DOCUMENT, CT_PANE, CT_TOOL_BAR, CT_WINDOW};
    matches!(
        control_type_id,
        CT_PANE | CT_WINDOW | CT_DOCUMENT | CT_TOOL_BAR
    )
}

/// Returns `true` when at least one child is visibly rendered on screen and is not a dead-end GPU/input shell.
/// Used to distinguish real populated containers (such as floating dialogs whose padding the cursor rests on)
/// from empty legacy Win32 shell wrappers (`TrayNotifyWnd`, `MSTaskSwWClass`, splash `Document`).
pub fn has_any_visible_semantic_child(children: &[DrillCandidateMeta]) -> bool {
    children.iter().any(|c| {
        !c.is_offscreen
            && c.rect.w > MIN_VISIBLE_RECT_PX
            && c.rect.h > MIN_VISIBLE_RECT_PX
            && !is_dead_end_render_shell(&c.control_type, &c.class_name, &c.name, &c.automation_id)
    })
}

/// Evaluates whether a drilled child hit represents a concrete, meaningful element rather than
/// an undrilled container shell (`Window`, `Document`, or unnamed/generic `Pane`/`Group`/`Custom`).
pub fn is_meaningful_drill_hit(
    control_type_id: i32,
    name: &str,
    automation_id: &str,
    is_dead: bool,
    descended_deeper: bool,
) -> bool {
    use crate::pick::uia_fast::{CT_CUSTOM, CT_DOCUMENT, CT_GROUP, CT_PANE, CT_WINDOW};

    if is_dead {
        return false;
    }
    if matches!(control_type_id, CT_WINDOW | CT_DOCUMENT) {
        return descended_deeper;
    }
    if matches!(control_type_id, CT_PANE | CT_GROUP | CT_CUSTOM) {
        let aid = automation_id.trim();
        return descended_deeper
            || !name.trim().is_empty()
            || (!aid.is_empty()
                && !is_likely_dynamic_id(aid)
                && !is_generic_document_automation_id(aid));
    }
    true
}

/// Hollow-aware variant of [`is_meaningful_drill_hit`]: refuses to let an empty legacy wrapper
/// (`Pane`/`Window`/`Document`/`ToolBar` with zero visible semantic children) short-circuit sibling
/// backtracking merely because it carries a window/caption string, while strictly preserving
/// populated containers (`is_hollow_container == false`) so modal/popover whitespace never penetrates.
pub fn is_meaningful_drill_hit_with_hollow(
    control_type_id: i32,
    name: &str,
    automation_id: &str,
    is_dead: bool,
    descended_deeper: bool,
    is_hollow_container: bool,
) -> bool {
    if is_dead {
        return false;
    }
    if is_hollow_container && is_hollow_container_control_type(control_type_id) {
        return false;
    }
    is_meaningful_drill_hit(control_type_id, name, automation_id, is_dead, descended_deeper)
}

/// Returns `true` if a candidate child is likely a concrete interactive/content node rather than
/// an anonymous container wrapper.
pub fn is_semantic_leaf_or_control(meta: &DrillCandidateMeta) -> bool {
    if is_dead_end_render_shell(&meta.control_type, &meta.class_name, &meta.name, &meta.automation_id) {
        return false;
    }
    let aid = meta.automation_id.trim();
    !matches!(
        meta.control_type.as_str(),
        "Pane" | "Group" | "Custom" | "Generic" | "Window" | "Document" | ""
    ) || !meta.name.trim().is_empty()
        || (!aid.is_empty()
            && !is_likely_dynamic_id(aid)
            && !is_generic_document_automation_id(aid))
        || is_compact_button_class_hint(&meta.class_name, meta.rect)
        || select_stable_class_token(&meta.class_name).is_some()
}

/// Ranks children containing `(x, y)` for bounded-backtracking drill.
/// Prefers exact hit over 1px DPI-padded hit, non-dead-end render shells, tighter bounding area,
/// concrete semantic controls on tie, and later z-order siblings (front-most overlay).
pub fn rank_drill_candidates(candidates: &[DrillCandidateMeta], x: i32, y: i32) -> Vec<usize> {
    rank_drill_candidates_for_depth(candidates, x, y, false)
}

/// Depth-aware sibling ranking: when `allow_xaml_host_probe` is `true` (shallow root shells),
/// Win11 XAML Island hosts (`InputSite` / `DesktopWindowContentBridge`) are tiered (`1`) ahead of
/// pure GPU dead-ends (`Intermediate D3D Window` / empty `Chrome_WidgetWin_0`, tier `2`) so shallow
/// backtracking can still probe them for hosted XAML controls while keeping `is_dead_end_render_shell`
/// active to reject empty shells as final leaf targets.
pub fn rank_drill_candidates_for_depth(
    candidates: &[DrillCandidateMeta],
    x: i32,
    y: i32,
    allow_xaml_host_probe: bool,
) -> Vec<usize> {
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
    let dead_tier = |c: &DrillCandidateMeta| -> u8 {
        if !is_dead_end_render_shell(&c.control_type, &c.class_name, &c.name, &c.automation_id) {
            0
        } else if allow_xaml_host_probe && is_xaml_island_host_class(&c.class_name) {
            1
        } else {
            2
        }
    };
    chosen.sort_by(|a, b| {
        let a_tier = dead_tier(a);
        let b_tier = dead_tier(b);
        let a_area = (a.rect.w as i64) * (a.rect.h as i64);
        let b_area = (b.rect.w as i64) * (b.rect.h as i64);
        let a_sem = is_semantic_leaf_or_control(a);
        let b_sem = is_semantic_leaf_or_control(b);
        a_tier
            .cmp(&b_tier)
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

/// Identifies Chromium/Electron/BaseUI/Radix floating popovers and overlay surfaces even when they
/// do not expose `role="menu"` (e.g., Antigravity 2.39 "This Conversation" permission popover).
pub fn is_floating_portal_hint(
    control_type: &str,
    class_name: &str,
    automation_id: &str,
    name: &str,
) -> bool {
    if matches!(control_type.trim(), "Menu" | "Window" | "ToolTip" | "List") {
        return true;
    }
    let hay = format!(
        "{} {} {}",
        class_name.to_ascii_lowercase(),
        automation_id.to_ascii_lowercase(),
        name.to_ascii_lowercase()
    );
    [
        "popover",
        "popup",
        "overlay",
        "floating",
        "dialog",
        "dropdown",
        "surface-glass",
        "base-ui",
        "radix",
        "portal",
        "this conversation",
    ]
    .iter()
    .any(|kw| hay.contains(kw))
}

/// Selects the tightest compact floating portal candidate containing `(x, y)` from trailing
/// Chromium/Electron portal siblings (never matching the main app `#root` shell or >65% backdrops).
pub fn pick_best_floating_portal_candidate(
    candidates: &[DrillCandidateMeta],
    x: i32,
    y: i32,
    win_rect: ScreenRect,
    via_portal_wrapper: bool,
    from_document_tail: bool,
) -> Option<usize> {
    let win_area = (win_rect.w.max(1) as i64) * (win_rect.h.max(1) as i64);
    candidates
        .iter()
        .filter(|c| {
            c.rect.w > 20
                && c.rect.h > 20
                && c.name != "Anything-to-Prompt Overlay"
                && !c.automation_id.trim().eq_ignore_ascii_case("root")
                && !is_dead_end_render_shell(&c.control_type, &c.class_name, &c.name, &c.automation_id)
                && rect_contains_point(c.rect, x, y)
                && ((c.rect.w as i64) * (c.rect.h as i64)) * 100 < win_area * 65
                && (via_portal_wrapper
                    || (from_document_tail && c.index > 0)
                    || is_floating_portal_hint(
                        &c.control_type,
                        &c.class_name,
                        &c.automation_id,
                        &c.name,
                    ))
        })
        .min_by_key(|c| {
            let area = (c.rect.w as i64) * (c.rect.h as i64);
            let is_popup_role =
                matches!(c.control_type.as_str(), "Menu" | "Window" | "ToolTip" | "List");
            (if is_popup_role { 0u8 } else { 1u8 }, area, usize::MAX - c.index)
        })
        .map(|c| c.index)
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

/* ==================== Card Padded-Whitespace Locking (Component 4) ==================== */

fn is_foreground_atom_role(control_type: &str) -> bool {
    matches!(
        control_type.trim(),
        "Text"
            | "Image"
            | "Button"
            | "Hyperlink"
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
            | "ToggleButton"
    )
}

fn is_card_container_role(control_type: &str) -> bool {
    matches!(
        control_type.trim(),
        "Group" | "Pane" | "Custom" | "Generic" | "ListItem" | "TreeItem" | "List" | "Table" | "Tree" | "Tab"
    )
}

/// Returns `true` when `card` carries genuine semantic identity (name, stable automation ID,
/// stable class token, help text, non-redacted value, or default action).
pub fn has_card_semantic_identity(card: &UiaElementInfo) -> bool {
    let aid = card.automation_id.trim();
    !card.name.trim().is_empty()
        || (!aid.is_empty() && !is_likely_dynamic_id(aid))
        || select_stable_class_token(&card.class_name).is_some()
        || !card.help_text.trim().is_empty()
        || (!card.value.trim().is_empty() && card.value != "[PASSWORD_REDACTED]")
        || !card.legacy_default_action.trim().is_empty()
}

/// Returns `true` when any child descriptor in `children` is a concrete foreground text/button/
/// interactive atom directly covering `cursor_pt` (so card-whitespace locking MUST yield to it).
pub fn has_foreground_child_at(children: &[DrillCandidateMeta], cursor_pt: (i32, i32)) -> bool {
    children.iter().any(|c| {
        if c.rect.w <= MIN_VISIBLE_RECT_PX || c.rect.h <= MIN_VISIBLE_RECT_PX {
            return false;
        }
        if !rect_contains_point(c.rect, cursor_pt.0, cursor_pt.1) {
            return false;
        }
        if is_dead_end_render_shell(&c.control_type, &c.class_name, &c.name, &c.automation_id) {
            return false;
        }
        is_foreground_atom_role(&c.control_type)
            || is_compact_button_class_hint(&c.class_name, c.rect)
    })
}

/// `UiaElementInfo` counterpart to `has_foreground_child_at`.
pub fn has_foreground_element_at(children: &[UiaElementInfo], cursor_pt: (i32, i32)) -> bool {
    children.iter().any(|c| {
        if c.rect.w <= MIN_VISIBLE_RECT_PX || c.rect.h <= MIN_VISIBLE_RECT_PX {
            return false;
        }
        if !rect_contains_point(c.rect, cursor_pt.0, cursor_pt.1) {
            return false;
        }
        if is_dead_end_render_shell(&c.control_type, &c.class_name, &c.name, &c.automation_id) {
            return false;
        }
        is_foreground_atom_role(&c.control_type) || has_interactive_affordance_info(c)
    })
}

/// Card padded-whitespace locking rule (Component 4: "指零件锁零件、指留白锁整卡"):
/// When the cursor lands on the interior padded whitespace of a finite-sized UI card container
/// that carries semantic identity OR a detected visual border:
/// - card area strictly `< 50%` of `win_rect` area,
/// - card width strictly `< 75%` of `win_rect.w` AND height strictly `< 60%` of `win_rect.h`,
/// - card is at least `24x24dip`, non-root, non-desktop, and not a dead-end GPU shell,
/// - AND `has_deeper_foreground_under_cursor == false`.
///
/// Promotes the hover target to `Some(HoverTargetKind::Element)` so the entire card locks
/// instead of penetrating through to the full-window background.
pub fn resolve_padded_card_whitespace(
    card: &UiaElementInfo,
    cursor_pt: (i32, i32),
    win_rect: ScreenRect,
    win_class: &str,
    has_visual_border: bool,
    has_deeper_foreground_under_cursor: bool,
) -> Option<HoverTargetKind> {
    let dpi_scale = dpi_scale_for_point(cursor_pt.0, cursor_pt.1);
    resolve_padded_card_whitespace_with_dpi(
        card,
        cursor_pt,
        win_rect,
        win_class,
        has_visual_border,
        has_deeper_foreground_under_cursor,
        dpi_scale,
    )
}

/// Deterministic DPI-parameterized implementation of `resolve_padded_card_whitespace`.
pub fn resolve_padded_card_whitespace_with_dpi(
    card: &UiaElementInfo,
    cursor_pt: (i32, i32),
    win_rect: ScreenRect,
    win_class: &str,
    has_visual_border: bool,
    has_deeper_foreground_under_cursor: bool,
    dpi_scale: f64,
) -> Option<HoverTargetKind> {
    if has_deeper_foreground_under_cursor {
        return None;
    }
    if is_desktop_window_class(win_class) {
        return None;
    }
    if card.is_root_or_empty || matches!(card.control_type.as_str(), "Window" | "Document") {
        return None;
    }
    if !is_card_container_role(&card.control_type) {
        return None;
    }
    if is_dead_end_render_shell(
        &card.control_type,
        &card.class_name,
        &card.name,
        &card.automation_id,
    ) {
        return None;
    }
    if !rect_contains_point(card.rect, cursor_pt.0, cursor_pt.1) {
        return None;
    }
    let scale = sanitize_dpi_scale(dpi_scale);
    let min_card_px = dip_to_px(MIN_CARD_WHITESPACE_DIM_DIP, scale).max(MIN_VISIBLE_RECT_PX + 1);
    if card.rect.w < min_card_px || card.rect.h < min_card_px {
        return None;
    }
    if !is_rect_within_card_bounds(card.rect, win_rect) {
        return None;
    }
    if !(has_visual_border || has_card_semantic_identity(card)) {
        return None;
    }
    Some(HoverTargetKind::Element)
}

/// Resolves padded-card locking when the direct UIA hit landed either on the card itself (`None`)
/// or on an inner anonymous padding wrapper whose bounded card ancestor (`Some(idx)`) should lock.
/// Stops upward walk immediately at `Window` / `Document` barriers.
#[allow(clippy::too_many_arguments)]
pub fn resolve_padded_card_from_ancestors(
    leaf: &UiaElementInfo,
    ancestors_inner_to_outer: &[UiaElementInfo],
    cursor_pt: (i32, i32),
    win_rect: ScreenRect,
    win_class: &str,
    has_visual_border: bool,
    has_deeper_foreground_under_cursor: bool,
    dpi_scale: f64,
) -> Option<(Option<usize>, HoverTargetKind)> {
    if let Some(kind) = resolve_padded_card_whitespace_with_dpi(
        leaf,
        cursor_pt,
        win_rect,
        win_class,
        has_visual_border,
        has_deeper_foreground_under_cursor,
        dpi_scale,
    ) {
        return Some((None, kind));
    }
    if has_deeper_foreground_under_cursor || !is_anonymous_layout_wrapper_info(leaf) {
        return None;
    }
    for (idx, anc) in ancestors_inner_to_outer
        .iter()
        .take(MAX_PROMOTION_ANCESTOR_HOPS)
        .enumerate()
    {
        if anc.is_root_or_empty || matches!(anc.control_type.as_str(), "Window" | "Document") {
            break;
        }
        if let Some(kind) = resolve_padded_card_whitespace_with_dpi(
            anc,
            cursor_pt,
            win_rect,
            win_class,
            has_visual_border,
            false,
            dpi_scale,
        ) {
            return Some((Some(idx), kind));
        }
    }
    None
}

/* ==================== Algorithm E (Iron Law 3): Reading-Flow Paragraph & Image Card Merge ==================== */

fn is_cjk_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0x3000..=0x303F
            | 0xFF00..=0xFFEF
    )
}

fn reading_text_of(el: &UiaElementInfo) -> &str {
    let t = el.text_snippet.trim();
    if !t.is_empty() {
        t
    } else {
        el.name.trim()
    }
}

fn is_mergeable_reading_span(el: &UiaElementInfo) -> bool {
    if el.control_type != "Text" {
        return false;
    }
    if has_interactive_affordance_info(el) {
        return false;
    }
    let aid = el.automation_id.trim();
    if !aid.is_empty() && !is_likely_dynamic_id(aid) {
        return false;
    }
    if reading_text_of(el).is_empty() {
        return false;
    }
    // Iron Law 2 guard: never merge independent canvas/diagram/spreadsheet text boxes.
    let self_canvas = contains_canvas_object_keyword(&el.class_name)
        || contains_canvas_object_keyword(&el.automation_id)
        || el.ancestors.iter().any(|a| contains_canvas_container_keyword(a));
    !self_canvas
}

fn reading_spans_share_paragraph_scope(a: &UiaElementInfo, b: &UiaElementInfo) -> bool {
    if a.ancestors.is_empty() || b.ancestors.is_empty() {
        return true;
    }
    // Compare nearest non-empty ancestor string so distinct cards/list rows never bleed together.
    a.ancestors.first() == b.ancestors.first()
}

fn needs_inline_space(prev: &str, next: &str, gap_px: i32, dpi_scale: f64) -> bool {
    let Some(last_ch) = prev.chars().last() else {
        return false;
    };
    let Some(first_ch) = next.chars().next() else {
        return false;
    };
    if last_ch.is_whitespace() || first_ch.is_whitespace() {
        return false;
    }
    if matches!(last_ch, '（' | '(' | '「' | '『' | '【' | '[')
        || matches!(
            first_ch,
            '）' | ')'
                | '，'
                | '。'
                | '！'
                | '？'
                | '、'
                | '：'
                | '；'
                | '」'
                | '』'
                | '】'
                | ']'
                | ','
                | '.'
                | '!'
                | '?'
                | ':'
                | ';'
        )
    {
        return false;
    }
    let subword_tol = dip_to_px(1, dpi_scale);
    if gap_px <= subword_tol {
        // Zero/1dip gap between sub-word splits (e.g. highlighted "Depl" + "oy" or CJK spans):
        // join directly without injecting a spurious space.
        return false;
    }
    let cjk_gap_tol = dip_to_px(2, dpi_scale);
    if is_cjk_char(last_ch) && is_cjk_char(first_ch) && gap_px <= cjk_gap_tol {
        return false;
    }
    let word_gap = dip_to_px(3, dpi_scale);
    gap_px >= word_gap || (last_ch.is_ascii_alphanumeric() && first_ch.is_ascii_alphanumeric())
}

fn union_screen_rects(a: ScreenRect, b: ScreenRect) -> ScreenRect {
    let min_x = a.x.min(b.x);
    let min_y = a.y.min(b.y);
    let max_r = (a.x + a.w).max(b.x + b.w);
    let max_b = (a.y + a.h).max(b.y + b.h);
    ScreenRect {
        x: min_x,
        y: min_y,
        w: (max_r - min_x).max(0),
        h: (max_b - min_y).max(0),
    }
}

fn rect_overlap_ratio_inner(inner: ScreenRect, outer: ScreenRect) -> f64 {
    if inner.w <= 0 || inner.h <= 0 || outer.w <= 0 || outer.h <= 0 {
        return 0.0;
    }
    let ix1 = inner.x.max(outer.x) as i64;
    let iy1 = inner.y.max(outer.y) as i64;
    let ix2 = (inner.x + inner.w).min(outer.x + outer.w) as i64;
    let iy2 = (inner.y + inner.h).min(outer.y + outer.h) as i64;
    if ix2 <= ix1 || iy2 <= iy1 {
        return 0.0;
    }
    let inter = (ix2 - ix1) * (iy2 - iy1);
    let inner_area = ((inner.w as i64) * (inner.h as i64)).max(1);
    (inter as f64) / (inner_area as f64)
}

/// Iron Law 3: Coalesces fragmented reading-flow `Text`/`span` atoms into natural lines &
/// paragraphs and consolidates fragmented overlays/tiles inside whole `Image` cards.
/// Leaves interactive controls (`Button`, `Edit`, etc.) and Iron Law 2 canvas work items untouched.
pub fn merge_reading_flow_atoms(
    mut elements: Vec<UiaElementInfo>,
    dpi_scale: f64,
) -> Vec<UiaElementInfo> {
    if elements.len() <= 1 {
        return elements;
    }
    let scale = sanitize_dpi_scale(dpi_scale);
    let line_sort_min_tol = dip_to_px(6, scale).max(2);
    let line_sort_max_tol = dip_to_px(14, scale).max(line_sort_min_tol);
    let min_line_h = dip_to_px(12, scale).max(4);

    // Reading-order sort (same visual line left-to-right, then top-to-bottom).
    crate::pick::types::sort_by_reading_row_band(
        &mut elements,
        |el| el.rect,
        line_sort_min_tol,
        line_sort_max_tol,
        min_line_h,
    );

    // Pass 1: Merge adjacent inline `Text`/`span` runs on the same visual line.
    let same_line_y_tol = dip_to_px(8, scale).max(2);
    let inline_gap_min = -dip_to_px(6, scale);
    let inline_gap_max = dip_to_px(24, scale);
    let mut line_merged: Vec<UiaElementInfo> = Vec::with_capacity(elements.len());
    for el in elements {
        if let Some(prev) = line_merged.last_mut() {
            if is_mergeable_reading_span(prev)
                && is_mergeable_reading_span(&el)
                && reading_spans_share_paragraph_scope(prev, &el)
            {
                let prev_cy = prev.rect.y + prev.rect.h / 2;
                let cur_cy = el.rect.y + el.rect.h / 2;
                let max_h = prev.rect.h.max(el.rect.h).max(dip_to_px(16, scale));
                let same_line = (prev.rect.y - el.rect.y).abs() <= same_line_y_tol
                    && (prev_cy - cur_cy).abs() <= max_h / 2;
                let gap = el.rect.x - (prev.rect.x + prev.rect.w);
                if same_line && (inline_gap_min..=inline_gap_max).contains(&gap) {
                    let prev_txt = reading_text_of(prev).to_string();
                    let cur_txt = reading_text_of(&el).to_string();
                    let mut combined = prev_txt;
                    if needs_inline_space(&combined, &cur_txt, gap, scale) {
                        combined.push(' ');
                    }
                    combined.push_str(&cur_txt);
                    prev.name = combined.clone();
                    if !prev.text_snippet.is_empty() || !el.text_snippet.is_empty() {
                        prev.text_snippet = combined;
                    }
                    prev.rect = union_screen_rects(prev.rect, el.rect);
                    continue;
                }
            }
        }
        line_merged.push(el);
    }

    // Pass 2: Merge tightly-spaced wrapped lines belonging to the same natural paragraph.
    // Scan recent merged text lines (not only `last_mut`) so an inline right-side button
    // on line 1 (e.g. a Copy button) does not break merging line 1 with wrapped line 2.
    let para_vgap_min = -dip_to_px(4, scale);
    let para_vgap_max_cap = dip_to_px(16, scale).max(6);
    let para_vgap_min_cap = dip_to_px(10, scale).max(4);
    let para_indent_tol = dip_to_px(48, scale);
    let mut para_merged: Vec<UiaElementInfo> = Vec::with_capacity(line_merged.len());
    for el in line_merged {
        let mut merged_into_idx: Option<usize> = None;
        if is_mergeable_reading_span(&el) {
            for (idx, prev) in para_merged.iter().enumerate().rev().take(8) {
                if !is_mergeable_reading_span(prev)
                    || !reading_spans_share_paragraph_scope(prev, &el)
                {
                    continue;
                }
                let v_gap = el.rect.y - (prev.rect.y + prev.rect.h);
                let line_h = prev.rect.h.min(el.rect.h).max(min_line_h);
                let max_line_gap = line_h.clamp(para_vgap_min_cap, para_vgap_max_cap);
                let horiz_overlap = (prev.rect.x + prev.rect.w).min(el.rect.x + el.rect.w)
                    - prev.rect.x.max(el.rect.x);
                let left_aligned = (prev.rect.x - el.rect.x).abs() <= para_indent_tol;
                if (para_vgap_min..=max_line_gap).contains(&v_gap)
                    && horiz_overlap > 0
                    && left_aligned
                {
                    merged_into_idx = Some(idx);
                    break;
                }
            }
        }
        if let Some(idx) = merged_into_idx {
            let prev = &mut para_merged[idx];
            let prev_txt = reading_text_of(prev).to_string();
            let cur_txt = reading_text_of(&el).to_string();
            let combined = format!("{prev_txt}\n{cur_txt}");
            prev.name = combined.clone();
            if !prev.text_snippet.is_empty() || !el.text_snippet.is_empty() {
                prev.text_snippet = combined;
            }
            prev.rect = union_screen_rects(prev.rect, el.rect);
            continue;
        }
        para_merged.push(el);
    }

    // Pass 3: Whole `Image` card consolidation — absorb tiny decorative text badges/overlays
    // contained inside an `Image` card and deduplicate overlapping `Image` tiles.
    let mut images: Vec<usize> = Vec::new();
    for (idx, el) in para_merged.iter().enumerate() {
        if el.control_type == "Image" && el.rect.w > MIN_VISIBLE_RECT_PX && el.rect.h > MIN_VISIBLE_RECT_PX {
            images.push(idx);
        }
    }
    if images.is_empty() {
        return para_merged;
    }

    let mut absorbed = vec![false; para_merged.len()];
    let mut extra_captions: Vec<(usize, String)> = Vec::new();
    for (idx, el) in para_merged.iter().enumerate() {
        if absorbed[idx] {
            continue;
        }
        let el_area = (el.rect.w.max(0) as i64) * (el.rect.h.max(0) as i64);
        if el_area <= 0 {
            continue;
        }
        for &img_idx in &images {
            if img_idx == idx || absorbed[img_idx] {
                continue;
            }
            let img = &para_merged[img_idx];
            let img_area = (img.rect.w.max(0) as i64) * (img.rect.h.max(0) as i64);
            if img_area <= 0 {
                continue;
            }
            let contained = rect_overlap_ratio_inner(el.rect, img.rect);
            if el.control_type == "Text"
                && !has_interactive_affordance_info(el)
                && contained >= 0.80
                && el_area * 4 <= img_area
            {
                absorbed[idx] = true;
                let txt = reading_text_of(el);
                if !txt.is_empty() {
                    extra_captions.push((img_idx, txt.to_string()));
                }
                break;
            }
            if el.control_type == "Image" && contained >= 0.85 && el_area <= img_area {
                // Keep the larger enclosing whole Image card; tie-break by lower index.
                if el_area < img_area || idx > img_idx {
                    absorbed[idx] = true;
                    let txt = reading_text_of(el);
                    if !txt.is_empty() {
                        extra_captions.push((img_idx, txt.to_string()));
                    }
                    break;
                }
            }
        }
    }
    for (img_idx, cap) in extra_captions {
        let img = &mut para_merged[img_idx];
        if img.text_snippet.trim().is_empty() {
            img.text_snippet = cap;
        } else if !img.text_snippet.contains(&cap) {
            img.text_snippet.push(' ');
            img.text_snippet.push_str(&cap);
        }
    }

    para_merged
        .into_iter()
        .enumerate()
        .filter_map(|(i, el)| if absorbed[i] { None } else { Some(el) })
        .collect()
}

/// Convenience wrapper for `merge_reading_flow_atoms` that queries per-monitor DPI scale
/// from the first element's center via `grounding::dpi_scale_for_point`.
pub fn merge_reading_flow_atoms_auto_dpi(elements: Vec<UiaElementInfo>) -> Vec<UiaElementInfo> {
    let dpi_scale = elements
        .first()
        .map(|el| dpi_scale_for_point(el.rect.x + el.rect.w / 2, el.rect.y + el.rect.h / 2))
        .unwrap_or(1.0);
    merge_reading_flow_atoms(elements, dpi_scale)
}

/// Single-hover / tap helper (Iron Law 3): merges `target` (`Text` span) with adjacent sibling
/// `Text` spans on the same visual line so hovering/clicking a split word or inline span selects
/// the coherent line/run instead of half a word.
pub fn merge_same_line_text_snapshots(
    target: &CachedUiaSnapshot,
    siblings: &[CachedUiaSnapshot],
    dpi_scale: f64,
) -> Option<CachedUiaSnapshot> {
    if target.control_type != "Text"
        || has_interactive_pattern(&target.pattern_flags)
        || !target.legacy_default_action.trim().is_empty()
    {
        return None;
    }
    let scale = sanitize_dpi_scale(dpi_scale);
    let same_line_y_tol = dip_to_px(8, scale).max(2);
    let inline_gap_min = -dip_to_px(6, scale);
    let inline_gap_max = dip_to_px(24, scale);
    let min_h = dip_to_px(16, scale);

    let mut line_spans: Vec<&CachedUiaSnapshot> = siblings
        .iter()
        .filter(|s| {
            s.control_type == "Text"
                && !has_interactive_pattern(&s.pattern_flags)
                && s.legacy_default_action.trim().is_empty()
                && s.rect.w > MIN_VISIBLE_RECT_PX
                && s.rect.h > MIN_VISIBLE_RECT_PX
                && !s.resolved_name_and_help().0.is_empty()
        })
        .collect();
    // Ensure target itself is included once.
    let target_present = line_spans.iter().any(|s| {
        is_same_uia_element(
            &s.runtime_id,
            s.control_type_id,
            s.rect,
            s.native_window_handle,
            &s.name,
            &s.automation_id,
            &target.runtime_id,
            target.control_type_id,
            target.rect,
            target.native_window_handle,
            &target.name,
            &target.automation_id,
        )
    });
    if !target_present {
        line_spans.push(target);
    }

    let t_cy = target.rect.y + target.rect.h / 2;
    line_spans.retain(|s| {
        let s_cy = s.rect.y + s.rect.h / 2;
        let max_h = target.rect.h.max(s.rect.h).max(min_h);
        (target.rect.y - s.rect.y).abs() <= same_line_y_tol && (t_cy - s_cy).abs() <= max_h / 2
    });
    if line_spans.len() <= 1 {
        return None;
    }
    line_spans.sort_by_key(|s| s.rect.x);

    let target_idx = line_spans.iter().position(|s| {
        is_same_uia_element(
            &s.runtime_id,
            s.control_type_id,
            s.rect,
            s.native_window_handle,
            &s.name,
            &s.automation_id,
            &target.runtime_id,
            target.control_type_id,
            target.rect,
            target.native_window_handle,
            &target.name,
            &target.automation_id,
        )
    })?;

    // Expand left and right contiguously from `target_idx` within inline gap tolerance.
    let mut left = target_idx;
    while left > 0 {
        let prev = line_spans[left - 1];
        let cur = line_spans[left];
        let gap = cur.rect.x - (prev.rect.x + prev.rect.w);
        if (inline_gap_min..=inline_gap_max).contains(&gap) {
            left -= 1;
        } else {
            break;
        }
    }
    let mut right = target_idx;
    while right + 1 < line_spans.len() {
        let cur = line_spans[right];
        let next = line_spans[right + 1];
        let gap = next.rect.x - (cur.rect.x + cur.rect.w);
        if (inline_gap_min..=inline_gap_max).contains(&gap) {
            right += 1;
        } else {
            break;
        }
    }
    if left == right {
        return None;
    }

    let mut merged = target.clone();
    let mut combined_name = line_spans[left].resolved_name_and_help().0;
    let mut union_rect = line_spans[left].rect;
    for pair in line_spans[left..=right].windows(2) {
        let prev = pair[0];
        let cur = pair[1];
        let gap = cur.rect.x - (prev.rect.x + prev.rect.w);
        let cur_txt = cur.resolved_name_and_help().0;
        if needs_inline_space(&combined_name, &cur_txt, gap, scale) {
            combined_name.push(' ');
        }
        combined_name.push_str(&cur_txt);
        union_rect = union_screen_rects(union_rect, cur.rect);
    }
    merged.name = combined_name;
    merged.rect = union_rect;
    Some(merged)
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
    fn floating_portal_candidate_catches_non_menu_popover_and_skips_main_root() {
        let win = ScreenRect { x: 0, y: 0, w: 2560, h: 1400 };
        let doc_children = vec![
            DrillCandidateMeta {
                index: 0,
                control_type: "Group".into(),
                name: String::new(),
                automation_id: "root".into(),
                class_name: String::new(),
                rect: ScreenRect { x: 0, y: 0, w: 2560, h: 1400 },
                is_offscreen: false,
            },
            DrillCandidateMeta {
                index: 1,
                control_type: "Group".into(),
                name: "This Conversation".into(),
                automation_id: String::new(),
                class_name: "surface-glass bg-card rounded-xl".into(),
                rect: ScreenRect { x: 805, y: 1044, w: 594, h: 253 },
                is_offscreen: false,
            },
        ];
        // Clicking inside "This Conversation" popover hits trailing portal (index 1)
        assert_eq!(
            pick_best_floating_portal_candidate(&doc_children, 1053, 1217, win, false, true),
            Some(1)
        );
        // Clicking outside popover NEVER matches #root (index 0)
        assert_eq!(
            pick_best_floating_portal_candidate(&doc_children, 500, 500, win, false, true),
            None
        );
        // Inside a 0x0 portal wrapper, plain unnamed Group popover still matches
        let wrapped = vec![DrillCandidateMeta {
            index: 0,
            control_type: "Group".into(),
            name: String::new(),
            automation_id: String::new(),
            class_name: String::new(),
            rect: ScreenRect { x: 805, y: 1044, w: 594, h: 253 },
            is_offscreen: false,
        }];
        assert_eq!(
            pick_best_floating_portal_candidate(&wrapped, 1053, 1217, win, true, false),
            Some(0)
        );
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
        assert!(is_light_transparent_wrapper("Generic", "", ":r1:", "", btn_rc));
    }

    #[test]
    fn iron_law1_eight_layer_nested_button_promotes_icon_text_and_badge_with_dip_scaling() {
        assert_eq!(MAX_PROMOTION_ANCESTOR_HOPS, 8);

        let win_1x = ScreenRect { x: 0, y: 0, w: 1920, h: 1080 };
        // Deep 10x10 notification badge inside 7 anonymous wrappers inside a 260x44 Button (hop index 7 = 8th ancestor).
        let badge_leaf = mk_snap("Text", "3", 380, 106, 10, 10);
        let mut wrappers: Vec<CachedUiaSnapshot> = (0..7)
            .map(|i| {
                let role = match i % 3 {
                    0 => "Generic",
                    1 => "Group",
                    _ => "Custom",
                };
                mk_snap(role, "", 160, 100, 260, 44)
            })
            .collect();
        let mut outer_btn = mk_snap("Button", "保存并发布", 160, 100, 260, 44);
        outer_btn.pattern_flags.invoke = true;
        outer_btn.automation_id = "save-publish-btn".into();
        wrappers.push(outer_btn.clone());

        let decision = evaluate_interactive_promotion_with_dpi(
            &badge_leaf,
            &wrappers,
            (384, 110),
            win_1x,
            Some(win_1x),
            1.0,
        )
        .expect("8-layer nested badge inside Button must promote as one whole atom");
        assert_eq!(decision.ancestor_index, 7);
        assert_eq!(decision.promoted_snapshot.control_type, "Button");
        assert_eq!(decision.promoted_snapshot.name, "保存并发布");
        assert_eq!(decision.promoted_snapshot.rect, outer_btn.rect);

        // 9th hop (8 wrappers before Button) exceeds MAX_PROMOTION_ANCESTOR_HOPS (8) -> not promoted.
        let mut too_deep = vec![mk_snap("Group", "", 160, 100, 260, 44); 8];
        too_deep.push(outer_btn.clone());
        assert!(
            evaluate_interactive_promotion_with_dpi(
                &badge_leaf,
                &too_deep,
                (384, 110),
                win_1x,
                Some(win_1x),
                1.0
            )
            .is_none()
        );

        // MenuItem / TabItem / SplitButton also cluster small icons/badges cleanly even when area ratio > 12x.
        for role in ["MenuItem", "TabItem", "SplitButton"] {
            let icon = mk_snap("Image", "", 212, 114, 14, 14);
            let mut target = mk_snap(role, "导出", 200, 100, 320, 44);
            target.pattern_flags.invoke = true;
            let dec = evaluate_interactive_promotion_with_dpi(
                &icon,
                &[mk_snap("Generic", "", 200, 100, 320, 44), target.clone()],
                (218, 120),
                win_1x,
                Some(win_1x),
                1.0,
            )
            .unwrap_or_else(|| panic!("{role} should cluster inner 14x14 icon"));
            assert_eq!(dec.promoted_snapshot.control_type, role);
            assert_eq!(dec.promoted_snapshot.rect, target.rect);
        }

        // High-DPI (200% / 4K): 900x280px = 450x140dip (within 600x200dip) promotes at 2.0x, rejected at 1.0x.
        let win_4k = ScreenRect { x: 0, y: 0, w: 3840, h: 2160 };
        let hidpi_leaf = mk_snap("Text", "运行构建", 300, 200, 180, 40);
        let mut hidpi_btn = mk_snap("Button", "运行构建", 200, 140, 900, 280);
        hidpi_btn.pattern_flags.invoke = true;
        assert!(
            evaluate_interactive_promotion_with_dpi(
                &hidpi_leaf,
                std::slice::from_ref(&hidpi_btn),
                (350, 220),
                win_4k,
                Some(win_4k),
                1.0
            )
            .is_none(),
            "900x280 exceeds 600x200dip at 1.0x DPI"
        );
        let promoted_2x = evaluate_interactive_promotion_with_dpi(
            &hidpi_leaf,
            &[hidpi_btn],
            (350, 220),
            win_4k,
            Some(win_4k),
            2.0,
        )
        .expect("900x280px == 450x140dip must promote at 2.0x DPI");
        assert_eq!(promoted_2x.promoted_snapshot.rect.w, 900);
        assert_eq!(promoted_2x.promoted_snapshot.rect.h, 280);

        // Even at 2.0x DPI, 1300x420px (650x210dip > 600x200dip) MUST be rejected.
        let mut oversized_2x = mk_snap("Button", "超大卡片", 200, 140, 1300, 420);
        oversized_2x.pattern_flags.invoke = true;
        assert!(
            evaluate_interactive_promotion_with_dpi(
                &hidpi_leaf,
                &[oversized_2x],
                (350, 220),
                win_4k,
                Some(win_4k),
                2.0
            )
            .is_none()
        );
    }

    #[test]
    fn resolve_padded_card_whitespace_locks_bounded_cards_and_rejects_oversized_or_occupied() {
        let win = ScreenRect { x: 0, y: 0, w: 1920, h: 1080 };

        // Positive 1: Bounded card with semantic identity (area ~5.3% < 50%, 21.8%W < 75%, 24.1%H < 60%)
        let named_card = UiaElementInfo {
            control_type: "Group".into(),
            name: "部署状态卡片".into(),
            class_name: "deploy-card".into(),
            rect: ScreenRect { x: 100, y: 120, w: 420, h: 260 },
            ..Default::default()
        };
        assert_eq!(
            resolve_padded_card_whitespace_with_dpi(
                &named_card,
                (112, 132),
                win,
                "Chrome_WidgetWin_1",
                false,
                false,
                1.0
            ),
            Some(HoverTargetKind::Element)
        );
        // Live convenience wrapper also locks the same bounded card.
        assert_eq!(
            resolve_padded_card_whitespace(
                &named_card,
                (112, 132),
                win,
                "Chrome_WidgetWin_1",
                false,
                false
            ),
            Some(HoverTargetKind::Element)
        );

        // Positive 2: Unnamed Tailwind card with dynamic ID locks when visual border is present.
        let visual_border_card = UiaElementInfo {
            control_type: "Generic".into(),
            automation_id: ":r4:".into(),
            class_name: "flex flex-col p-4 rounded-xl border".into(),
            rect: ScreenRect { x: 600, y: 120, w: 360, h: 220 },
            ..Default::default()
        };
        assert_eq!(
            resolve_padded_card_whitespace_with_dpi(
                &visual_border_card,
                (612, 132),
                win,
                "Chrome_WidgetWin_1",
                true,
                false,
                1.0
            ),
            Some(HoverTargetKind::Element)
        );

        // Negative 1: Same anonymous spacer WITHOUT visual border MUST NOT lock.
        assert_eq!(
            resolve_padded_card_whitespace_with_dpi(
                &visual_border_card,
                (612, 132),
                win,
                "Chrome_WidgetWin_1",
                false,
                false,
                1.0
            ),
            None
        );

        // Negative 2: Deeper foreground button under cursor -> MUST yield (not lock whole card).
        let child_btn = DrillCandidateMeta {
            index: 0,
            control_type: "Button".into(),
            name: "立即部署".into(),
            automation_id: "deploy-now".into(),
            class_name: String::new(),
            rect: ScreenRect { x: 140, y: 310, w: 96, h: 36 },
            is_offscreen: false,
        };
        let has_fg_on_btn = has_foreground_child_at(std::slice::from_ref(&child_btn), (180, 328));
        assert!(has_fg_on_btn);
        assert_eq!(
            resolve_padded_card_whitespace_with_dpi(
                &named_card,
                (180, 328),
                win,
                "Chrome_WidgetWin_1",
                true,
                has_fg_on_btn,
                1.0
            ),
            None
        );
        // In card's top-left padding away from the button -> no deeper foreground -> locks!
        let has_fg_in_margin = has_foreground_child_at(&[child_btn], (112, 132));
        assert!(!has_fg_in_margin);
        assert_eq!(
            resolve_padded_card_whitespace_with_dpi(
                &named_card,
                (112, 132),
                win,
                "Chrome_WidgetWin_1",
                false,
                has_fg_in_margin,
                1.0
            ),
            Some(HoverTargetKind::Element)
        );

        // Negative 3: Area >= 50% of window -> MUST NOT lock.
        let huge_area_card = UiaElementInfo {
            control_type: "Group".into(),
            name: "超大容器".into(),
            rect: ScreenRect { x: 50, y: 50, w: 1400, h: 800 },
            ..Default::default()
        };
        assert_eq!(
            resolve_padded_card_whitespace_with_dpi(
                &huge_area_card,
                (200, 200),
                win,
                "Chrome_WidgetWin_1",
                true,
                false,
                1.0
            ),
            None
        );

        // Negative 4: Width >= 75%W (even when area < 50%) -> MUST NOT lock.
        let wide_strip = UiaElementInfo {
            control_type: "Group".into(),
            name: "整行横幅".into(),
            rect: ScreenRect { x: 20, y: 80, w: 1500, h: 200 },
            ..Default::default()
        };
        assert_eq!(
            resolve_padded_card_whitespace_with_dpi(
                &wide_strip,
                (100, 120),
                win,
                "Chrome_WidgetWin_1",
                true,
                false,
                1.0
            ),
            None
        );

        // Negative 5: Height >= 60%H tall sidebar (even when area < 50%) -> MUST NOT lock.
        let tall_sidebar = UiaElementInfo {
            control_type: "Pane".into(),
            name: "长侧边栏".into(),
            rect: ScreenRect { x: 0, y: 40, w: 300, h: 700 },
            ..Default::default()
        };
        assert_eq!(
            resolve_padded_card_whitespace_with_dpi(
                &tall_sidebar,
                (40, 120),
                win,
                "Chrome_WidgetWin_1",
                true,
                false,
                1.0
            ),
            None
        );

        // Negative 6: Desktop wallpaper & Document root never lock.
        assert_eq!(
            resolve_padded_card_whitespace_with_dpi(
                &named_card,
                (112, 132),
                win,
                "Progman",
                true,
                false,
                1.0
            ),
            None
        );
        let doc = UiaElementInfo {
            control_type: "Document".into(),
            name: "Page".into(),
            rect: ScreenRect { x: 100, y: 120, w: 420, h: 260 },
            ..Default::default()
        };
        assert_eq!(
            resolve_padded_card_whitespace_with_dpi(
                &doc,
                (112, 132),
                win,
                "Chrome_WidgetWin_1",
                true,
                false,
                1.0
            ),
            None
        );

        // Positive 3: Inner anonymous padding wrapper resolves upward to bounded card ancestor.
        let inner_pad = UiaElementInfo {
            control_type: "Group".into(),
            class_name: "p-4 flex".into(),
            rect: ScreenRect { x: 100, y: 120, w: 420, h: 260 },
            ..Default::default()
        };
        assert_eq!(
            resolve_padded_card_from_ancestors(
                &inner_pad,
                &[named_card],
                (112, 132),
                win,
                "Chrome_WidgetWin_1",
                false,
                false,
                1.0
            ),
            Some((Some(0), HoverTargetKind::Element))
        );
    }

    #[test]
    fn anonymous_wrapper_stripping_and_functional_atom_classification() {
        let win = ScreenRect { x: 0, y: 0, w: 1920, h: 1080 };
        let anon_group = UiaElementInfo {
            control_type: "Group".into(),
            class_name: "flex items-center gap-2".into(),
            rect: ScreenRect { x: 10, y: 10, w: 200, h: 40 },
            ..Default::default()
        };
        let anon_generic_uuid = UiaElementInfo {
            control_type: "Generic".into(),
            automation_id: "550e8400-e29b-41d4-a716-446655440000".into(),
            rect: ScreenRect { x: 10, y: 10, w: 200, h: 40 },
            ..Default::default()
        };
        let anon_pane = UiaElementInfo {
            control_type: "Pane".into(),
            automation_id: "react-id-99".into(),
            rect: ScreenRect { x: 10, y: 10, w: 200, h: 40 },
            ..Default::default()
        };
        let stable_card = UiaElementInfo {
            control_type: "Group".into(),
            class_name: "bili-dyn-item".into(),
            rect: ScreenRect { x: 100, y: 100, w: 500, h: 320 },
            ..Default::default()
        };
        let btn = UiaElementInfo {
            control_type: "Button".into(),
            name: "提交".into(),
            rect: ScreenRect { x: 120, y: 360, w: 80, h: 32 },
            ..Default::default()
        };
        let text = UiaElementInfo {
            control_type: "Text".into(),
            name: "正文段落".into(),
            rect: ScreenRect { x: 120, y: 140, w: 300, h: 22 },
            ..Default::default()
        };
        let cell = UiaElementInfo {
            control_type: "DataItem".into(),
            name: "E3".into(),
            rect: ScreenRect { x: 400, y: 200, w: 80, h: 24 },
            ..Default::default()
        };
        let root_doc = UiaElementInfo {
            control_type: "Document".into(),
            name: "App".into(),
            rect: win,
            ..Default::default()
        };

        let all = vec![
            anon_group.clone(),
            anon_generic_uuid.clone(),
            anon_pane.clone(),
            stable_card.clone(),
            btn.clone(),
            text.clone(),
            cell.clone(),
            root_doc.clone(),
        ];
        let stripped = strip_anonymous_layout_wrappers(&all);
        assert_eq!(stripped.len(), 5);
        assert!(stripped.iter().all(|e| !is_anonymous_layout_wrapper_info(e)));

        assert_eq!(classify_functional_atom(&anon_group, win), FunctionalAtomKind::AnonymousWrapper);
        assert_eq!(
            classify_functional_atom(&anon_generic_uuid, win),
            FunctionalAtomKind::AnonymousWrapper
        );
        assert_eq!(classify_functional_atom(&btn, win), FunctionalAtomKind::InteractiveControl);
        assert_eq!(classify_functional_atom(&cell, win), FunctionalAtomKind::CanvasObject);
        assert_eq!(classify_functional_atom(&text, win), FunctionalAtomKind::ReadingContent);
        assert_eq!(classify_functional_atom(&stable_card, win), FunctionalAtomKind::SemanticCard);
        assert_eq!(classify_functional_atom(&root_doc, win), FunctionalAtomKind::Backdrop);
    }

    #[test]
    fn iron_law2_canvas_work_atoms_stay_granular_and_never_merge_into_canvas() {
        let win = ScreenRect { x: 0, y: 0, w: 1920, h: 1080 };
        let canvas_shape = mk_snap("Text", "节点A", 300, 220, 120, 36);
        let mut figma_canvas = mk_snap("Group", "Figma Canvas", 100, 80, 560, 180);
        figma_canvas.class_name = "figma-canvas-stage".into();
        figma_canvas.pattern_flags.selection_item = true;

        // Even though figma_canvas has selection_item and fits within 600x200dip,
        // Iron Law 2 forbids swallowing inner canvas work items into the canvas container!
        assert!(
            evaluate_interactive_promotion_with_dpi(
                &canvas_shape,
                &[figma_canvas],
                (340, 235),
                win,
                Some(win),
                1.0
            )
            .is_none()
        );

        // Two adjacent text boxes inside a design canvas MUST remain separate atoms (no paragraph merge).
        let node_a = UiaElementInfo {
            control_type: "Text".into(),
            name: "开始".into(),
            rect: ScreenRect { x: 200, y: 200, w: 60, h: 24 },
            ancestors: vec!["Custom(name=\"Design Artboard\", id=\"artboard-1\")".into()],
            ..Default::default()
        };
        let node_b = UiaElementInfo {
            control_type: "Text".into(),
            name: "审批".into(),
            rect: ScreenRect { x: 272, y: 200, w: 60, h: 24 },
            ancestors: vec!["Custom(name=\"Design Artboard\", id=\"artboard-1\")".into()],
            ..Default::default()
        };
        assert!(is_canvas_work_atom(&node_a, win));
        assert!(is_canvas_work_atom(&node_b, win));
        let merged = merge_reading_flow_atoms(vec![node_a, node_b], 1.0);
        assert_eq!(merged.len(), 2, "canvas nodes must stay granular, not merge");
    }

    #[test]
    fn iron_law3_reading_flow_merges_inline_spans_paragraphs_and_image_cards() {
        // 1. Same-line sub-word split + inline code + CJK spans + wrapped 2nd line merge into 1 paragraph,
        //    while a 2nd paragraph separated by a 32dip blank gap and an inline Button remain distinct.
        let spans = vec![
            UiaElementInfo {
                control_type: "Text".into(),
                name: "Depl".into(),
                rect: ScreenRect { x: 100, y: 200, w: 32, h: 20 },
                ..Default::default()
            },
            UiaElementInfo {
                control_type: "Text".into(),
                name: "oyCard".into(),
                rect: ScreenRect { x: 132, y: 200, w: 48, h: 20 },
                ..Default::default()
            },
            UiaElementInfo {
                control_type: "Text".into(),
                name: "组件".into(),
                rect: ScreenRect { x: 184, y: 201, w: 30, h: 20 },
                ..Default::default()
            },
            UiaElementInfo {
                control_type: "Text".into(),
                name: "已就绪。".into(),
                rect: ScreenRect { x: 214, y: 200, w: 52, h: 20 },
                ..Default::default()
            },
            // Wrapped second line of same paragraph (v_gap = 6px <= 16px)
            UiaElementInfo {
                control_type: "Text".into(),
                name: "支持跨屏无缝定位。".into(),
                rect: ScreenRect { x: 100, y: 226, w: 140, h: 20 },
                ..Default::default()
            },
            // Separate second paragraph (v_gap = 34px > 16px)
            UiaElementInfo {
                control_type: "Text".into(),
                name: "第二自然段内容。".into(),
                rect: ScreenRect { x: 100, y: 280, w: 120, h: 20 },
                ..Default::default()
            },
            // Interactive Button on same visual line MUST NOT merge into Text
            UiaElementInfo {
                control_type: "Button".into(),
                name: "复制".into(),
                rect: ScreenRect { x: 274, y: 196, w: 52, h: 28 },
                ..Default::default()
            },
        ];

        let merged = merge_reading_flow_atoms(spans, 1.0);
        assert_eq!(merged.len(), 3, "expected 1st paragraph + Button + 2nd paragraph");
        assert_eq!(merged[0].control_type, "Text");
        assert_eq!(merged[0].name, "DeployCard 组件已就绪。\n支持跨屏无缝定位。");
        assert_eq!(
            merged[0].rect,
            ScreenRect { x: 100, y: 200, w: 166, h: 46 }
        );
        assert_eq!(merged[1].control_type, "Button");
        assert_eq!(merged[1].name, "复制");
        assert_eq!(merged[2].control_type, "Text");
        assert_eq!(merged[2].name, "第二自然段内容。");

        // 2. Whole Image card absorbs small contained duration badge overlay without shrinking.
        let media = vec![
            UiaElementInfo {
                control_type: "Image".into(),
                name: "演示封面".into(),
                rect: ScreenRect { x: 100, y: 400, w: 280, h: 160 },
                ..Default::default()
            },
            UiaElementInfo {
                control_type: "Text".into(),
                name: "04:12".into(),
                rect: ScreenRect { x: 332, y: 534, w: 40, h: 18 },
                ..Default::default()
            },
        ];
        let media_merged = merge_reading_flow_atoms(media, 1.0);
        assert_eq!(media_merged.len(), 1);
        assert_eq!(media_merged[0].control_type, "Image");
        assert_eq!(media_merged[0].rect, ScreenRect { x: 100, y: 400, w: 280, h: 160 });
        assert_eq!(media_merged[0].text_snippet, "04:12");

        // 3. Single-hover snapshot sibling merge avoids selecting half a word.
        let s1 = mk_snap("Text", "Anti", 100, 50, 32, 18);
        let s2 = mk_snap("Text", "gravity", 132, 50, 48, 18);
        let s3 = mk_snap("Text", "Engine", 185, 50, 46, 18);
        let s_far = mk_snap("Text", "右侧栏", 420, 50, 48, 18);
        let merged_snap = merge_same_line_text_snapshots(&s1, &[s1.clone(), s2, s3, s_far], 1.0)
            .expect("adjacent inline spans should coalesce");
        assert_eq!(merged_snap.name, "Antigravity Engine");
        assert_eq!(merged_snap.rect, ScreenRect { x: 100, y: 50, w: 131, h: 18 });
    }

    #[test]
    fn electron_multi_document_ranks_named_doc_first_and_rejects_undrilled_empty_shell() {
        use crate::pick::uia_fast::{CT_BUTTON, CT_DOCUMENT, CT_TEXT};

        let empty_splash_doc = DrillCandidateMeta {
            index: 0,
            control_type: "Document".into(),
            name: String::new(),
            automation_id: "RootWebArea".into(),
            class_name: String::new(),
            rect: ScreenRect { x: 0, y: 0, w: 2560, h: 1440 },
            is_offscreen: false,
        };
        let named_app_doc = DrillCandidateMeta {
            index: 1,
            control_type: "Document".into(),
            name: "Debug V0.13.0 Issue - Deepseek Bar - Antigravity".into(),
            automation_id: "RootWebArea".into(),
            class_name: String::new(),
            rect: ScreenRect { x: 0, y: 0, w: 2560, h: 1440 },
            is_offscreen: false,
        };

        // Even when the named Document is placed BEFORE an unnamed empty Document, semantic ranking wins
        let ranked_a = rank_drill_candidates(
            &[empty_splash_doc.clone(), named_app_doc.clone()],
            690,
            458,
        );
        assert_eq!(ranked_a[0], 1, "named Document must outrank unnamed empty Document");

        let ranked_b = rank_drill_candidates(
            &[
                DrillCandidateMeta { index: 0, ..named_app_doc },
                DrillCandidateMeta { index: 1, ..empty_splash_doc },
            ],
            690,
            458,
        );
        assert_eq!(ranked_b[0], 0, "named Document stays #1 even when index=0");

        // An undrilled Document or generic Pane shell must NOT short-circuit backtracking
        assert!(!is_meaningful_drill_hit(CT_DOCUMENT, "", "RootWebArea", false, false));
        assert!(!is_meaningful_drill_hit(CT_DOCUMENT, "Antigravity", "RootWebArea", false, false));
        assert!(is_meaningful_drill_hit(CT_TEXT, "效果变差了", "", false, false));
        assert!(is_meaningful_drill_hit(CT_BUTTON, "发送", "", false, false));
        assert!(is_meaningful_drill_hit(CT_DOCUMENT, "Antigravity", "RootWebArea", false, true));
    }

    #[test]
    fn uia_walk_budget_enforces_depth_node_count_and_deadline() {
        let now = std::time::Instant::now();
        let dl = now + std::time::Duration::from_millis(50);
        let mut budget = UiaWalkBudget::new(3, 2, Some(dl));

        assert_eq!(budget.try_visit(0, now), Ok(()));
        assert_eq!(budget.try_visit(3, now), Ok(()));
        assert_eq!(budget.visited_nodes(), 2);

        // MaxDepth fires before incrementing visited_nodes
        assert_eq!(budget.try_visit(4, now), Err(WalkStopReason::MaxDepth));
        // Deadline fires when clock reaches deadline
        assert_eq!(budget.try_visit(1, dl), Err(WalkStopReason::Deadline));
        // MaxNodes fires once visited_nodes == max_nodes
        assert_eq!(budget.try_visit(1, now), Err(WalkStopReason::MaxNodes));
        assert_eq!(budget.visited_nodes(), 2);
    }

    #[test]
    fn hollow_win32_pane_with_name_allows_backtrack_while_populated_modal_pane_never_penetrates() {
        use crate::pick::uia_fast::{CT_CUSTOM, CT_GROUP, CT_PANE};

        // 1. Hollow named Win32 wrapper Pane (TrayNotifyWnd / MSTaskSwWClass with 0 visible children)
        // must NOT short-circuit sibling backtracking.
        assert!(!is_meaningful_drill_hit_with_hollow(
            CT_PANE,
            "11：24中2026/12/12",
            "",
            false,
            false,
            true,
        ));
        assert!(!is_meaningful_drill_hit_with_hollow(
            CT_PANE,
            "运行中的应用程序",
            "",
            false,
            false,
            true,
        ));

        // 2. Populated floating dialog / card Pane whose visible children exist (cursor rests on
        // interior padding -> descended_deeper=false, is_hollow_container=false) MUST keep returning
        // true so we never penetrate behind the dialog/card.
        assert!(is_meaningful_drill_hit_with_hollow(
            CT_PANE,
            "This Conversation",
            "",
            false,
            false,
            false,
        ));

        // 3. Compact Group/Custom buttons (Qt KToolButton / KPromeTab) are NEVER hollow wrappers.
        assert!(!is_hollow_container_control_type(CT_GROUP));
        assert!(!is_hollow_container_control_type(CT_CUSTOM));
        assert!(is_meaningful_drill_hit_with_hollow(
            CT_GROUP,
            "保存",
            "",
            false,
            false,
            true,
        ));

        // 4. Child semantic check rejects offscreen/dead-end-only children and accepts real visible buttons.
        let dead_only = vec![DrillCandidateMeta {
            index: 0,
            control_type: "Pane".into(),
            name: String::new(),
            automation_id: String::new(),
            class_name: "Windows.UI.Input.InputSite.WindowClass".into(),
            rect: ScreenRect { x: 0, y: 1380, w: 2560, h: 60 },
            is_offscreen: false,
        }];
        assert!(!has_any_visible_semantic_child(&dead_only));

        let with_button = vec![DrillCandidateMeta {
            index: 0,
            control_type: "Button".into(),
            name: "通知".into(),
            automation_id: String::new(),
            class_name: String::new(),
            rect: ScreenRect { x: 2500, y: 1380, w: 40, h: 60 },
            is_offscreen: false,
        }];
        assert!(has_any_visible_semantic_child(&with_button));
    }

    #[test]
    fn shallow_root_ranking_probes_xaml_island_host_before_gpu_sink_while_rejecting_empty_leaf() {
        let gpu_sink = DrillCandidateMeta {
            index: 0,
            control_type: "Pane".into(),
            name: String::new(),
            automation_id: String::new(),
            class_name: "Intermediate D3D Window".into(),
            rect: ScreenRect { x: 2100, y: 1380, w: 400, h: 60 },
            is_offscreen: false,
        };
        let xaml_host = DrillCandidateMeta {
            index: 1,
            control_type: "Pane".into(),
            name: String::new(),
            automation_id: String::new(),
            class_name: "Windows.UI.Input.InputSite.WindowClass".into(),
            rect: ScreenRect { x: 0, y: 1380, w: 2560, h: 60 },
            is_offscreen: false,
        };
        let legacy_pane = DrillCandidateMeta {
            index: 2,
            control_type: "Pane".into(),
            name: "11：24中2026/12/12".into(),
            automation_id: String::new(),
            class_name: "TrayNotifyWnd".into(),
            rect: ScreenRect { x: 2165, y: 1380, w: 395, h: 60 },
            is_offscreen: false,
        };
        let cands = vec![gpu_sink, xaml_host, legacy_pane];
        // Shallow root probe: legacy_pane (tier 0) -> xaml_host (tier 1) -> gpu_sink (tier 2)
        assert_eq!(rank_drill_candidates_for_depth(&cands, 2383, 1407, true), vec![2, 1, 0]);
        // Non-shallow ranking preserves original tie-breaking where smaller gpu_sink precedes larger xaml_host
        assert_eq!(rank_drill_candidates_for_depth(&cands, 2383, 1407, false), vec![2, 0, 1]);
        // Dead-end guard remains intact so an empty InputSite can never be returned as final leaf
        assert!(is_dead_end_render_shell(
            "Pane",
            "Windows.UI.Input.InputSite.WindowClass",
            "",
            "",
        ));
    }
}
