use super::*;

/// Single-source-of-truth backend Box/Lasso monotonic state tracker for an active blue drag.
/// Once `classify_blue_gesture` enters `Lasso` mid-drag, it locks to `Lasso` for all subsequent
/// `pen:stroke` emissions and final mouse-up settlement until `reset()` is called.
#[derive(Debug, Default, Clone)]
pub struct BlueGestureTracker {
    locked_lasso: bool,
}

impl BlueGestureTracker {
    pub fn new() -> Self {
        Self {
            locked_lasso: false,
        }
    }

    pub fn reset(&mut self) {
        self.locked_lasso = false;
    }

    pub fn current(&self) -> BlueGestureKind {
        if self.locked_lasso {
            BlueGestureKind::Lasso
        } else {
            BlueGestureKind::Box
        }
    }

    pub fn update(&mut self, points: &[(i32, i32)]) -> BlueGestureKind {
        if self.locked_lasso {
            return BlueGestureKind::Lasso;
        }
        let kind = classify_blue_gesture(points);
        if kind == BlueGestureKind::Lasso {
            self.locked_lasso = true;
        }
        kind
    }

    pub fn finish(&mut self, points: &[(i32, i32)]) -> BlueGestureKind {
        let kind = self.update(points);
        self.reset();
        kind
    }
}

/// Outcome of Lowest Common Ancestor (LCA) same-parent container coalescing.
#[derive(Debug, Clone)]
pub enum CoalesceOutcome {
    /// All sampled elements belong to one coherent parent container meeting coverage (>= 75%)
    /// and area (< 55% of window) thresholds; collapsed into the parent with child details retained.
    CoalescedToParent {
        parent: Box<UiaElementInfo>,
        children: Vec<UiaElementInfo>,
        coverage_ratio: f64,
    },
    /// Keep individual sampled elements separate (independent siblings, low coverage, huge backdrop, etc.).
    KeepSeparate(Vec<UiaElementInfo>),
}

fn rect_contained_in_parent_with_tol(child: ScreenRect, parent: ScreenRect, tol_px: i32) -> bool {
    if child.w <= 0 || child.h <= 0 || parent.w <= 0 || parent.h <= 0 {
        return false;
    }
    let px1 = parent.x - tol_px;
    let py1 = parent.y - tol_px;
    let px2 = parent.x + parent.w + tol_px;
    let py2 = parent.y + parent.h + tol_px;

    let cx = child.x + child.w / 2;
    let cy = child.y + child.h / 2;
    if cx < px1 || cx > px2 || cy < py1 || cy > py2 {
        return false;
    }

    let ix1 = child.x.max(px1);
    let iy1 = child.y.max(py1);
    let ix2 = (child.x + child.w).min(px2);
    let iy2 = (child.y + child.h).min(py2);
    if ix2 <= ix1 || iy2 <= iy1 {
        return false;
    }
    let inter_area = (ix2 - ix1) as i64 * (iy2 - iy1) as i64;
    let child_area = (child.w as i64 * child.h as i64).max(1);
    inter_area * 100 >= child_area * 80
}

fn parse_ancestor_entry_fields(entry: &str) -> Option<(&str, &str, &str, &str)> {
    let (role, rest) = entry.split_once('(')?;
    let role = role.trim();
    let extract = |key: &str| -> &str {
        let needle = format!("{key}=\"");
        rest.split(&needle)
            .nth(1)
            .and_then(|s| s.split_once('"'))
            .map(|(v, _)| v.trim())
            .unwrap_or("")
    };
    let name = extract("name");
    let id = extract("id");
    let cls = extract("class");
    Some((role, name, id, cls))
}

fn ancestor_entry_matches_parent(entry: &str, parent: &UiaElementInfo) -> bool {
    let Some((role, name, id, cls)) = parse_ancestor_entry_fields(entry) else {
        return false;
    };
    if !parent.control_type.trim().is_empty() && role != parent.control_type.trim() {
        return false;
    }
    if !parent.automation_id.trim().is_empty() && id != parent.automation_id.trim() {
        return false;
    }
    if !parent.name.trim().is_empty() && name != parent.name.trim() {
        return false;
    }
    if !parent.class_name.trim().is_empty() && !cls.is_empty() && cls != parent.class_name.trim() {
        return false;
    }
    true
}

/// 当 Box / Lasso 圈选到的全部要素属于同一父容器（如同一 PPT 组合、同一张表、同一张卡片）
/// 且未圈入外部无关兄弟控件、覆盖该父容器子项 >= 75% 且父容器面积 < 55% 窗口面积时，
/// 自动收拢为该父容器单对象，并把内部子要素附加到结构化明细中。
pub fn coalesce_same_parent_group(
    sampled: &[UiaElementInfo],
    parent_info: Option<&UiaElementInfo>,
    total_children_in_parent: usize,
    win_rect: ScreenRect,
) -> CoalesceOutcome {
    if sampled.len() < 2 || total_children_in_parent == 0 {
        return CoalesceOutcome::KeepSeparate(sampled.to_vec());
    }
    let Some(parent) = parent_info else {
        return CoalesceOutcome::KeepSeparate(sampled.to_vec());
    };
    if parent.is_root_or_empty
        || matches!(parent.control_type.as_str(), "Window" | "Document")
        || parent.rect.w <= 4
        || parent.rect.h <= 4
        || win_rect.w <= 0
        || win_rect.h <= 0
    {
        return CoalesceOutcome::KeepSeparate(sampled.to_vec());
    }

    // Parent container area must be strictly < 55% of window area.
    let win_area = (win_rect.w as i64) * (win_rect.h as i64);
    let parent_area = (parent.rect.w as i64) * (parent.rect.h as i64);
    if parent_area <= 0 || parent_area * 100 >= win_area * 55 {
        return CoalesceOutcome::KeepSeparate(sampled.to_vec());
    }

    // Coverage of parent's children must be >= 75% (exact integer check: sampled * 4 >= total * 3).
    if sampled.len() * 4 < total_children_in_parent * 3 {
        return CoalesceOutcome::KeepSeparate(sampled.to_vec());
    }

    // Every sampled element must belong inside `parent.rect` (rejects any outside sibling controls).
    if !sampled
        .iter()
        .all(|el| rect_contained_in_parent_with_tol(el.rect, parent.rect, 4))
    {
        return CoalesceOutcome::KeepSeparate(sampled.to_vec());
    }

    // If elements carry UIA ancestor chains, verify every one descends from `parent` (not another sibling container).
    let any_has_ancestors = sampled.iter().any(|el| !el.ancestors.is_empty());
    if any_has_ancestors {
        for el in sampled {
            if !el.ancestors.is_empty()
                && !el
                    .ancestors
                    .iter()
                    .any(|anc| ancestor_entry_matches_parent(anc, parent))
            {
                return CoalesceOutcome::KeepSeparate(sampled.to_vec());
            }
        }
        // When parent itself is anonymous (no name/id), ensure elements with populated ancestors
        // actually share a common matching ancestor entry string instead of belonging to distinct
        // named sibling containers of the same control type.
        if parent.name.trim().is_empty() && parent.automation_id.trim().is_empty() {
            let mut ancestor_lists = sampled
                .iter()
                .filter(|el| !el.ancestors.is_empty())
                .map(|el| {
                    el.ancestors
                        .iter()
                        .filter(|anc| ancestor_entry_matches_parent(anc, parent))
                        .collect::<Vec<_>>()
                });
            if let Some(first) = ancestor_lists.next() {
                let has_shared = first.iter().any(|cand| {
                    sampled
                        .iter()
                        .filter(|el| !el.ancestors.is_empty())
                        .all(|el| el.ancestors.iter().any(|a| a == *cand))
                });
                if !has_shared {
                    return CoalesceOutcome::KeepSeparate(sampled.to_vec());
                }
            }
        }
    }

    let coverage_ratio = (sampled.len() as f64 / total_children_in_parent as f64).min(1.0);
    CoalesceOutcome::CoalescedToParent {
        parent: Box::new(parent.clone()),
        children: sampled.to_vec(),
        coverage_ratio,
    }
}

/// Multi-semantics classification for unified Box / Lasso blue selections
/// (replaces the old pre-emptive Priority 1 diagonal swipe-text hijack).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlueSelectionSemantics {
    /// Box drag over pure text stream -> prioritize text excerpt output (still runs deep adapters).
    PureTextStream { excerpt: String },
    /// Single element (or single LCA-coalesced container).
    SingleElement,
    /// Mixed controls / multi-item selection (buttons, cells, icons, mixed text + controls).
    StructuredGroup { inline_text_excerpt: Option<String> },
}

fn is_pure_text_stream_element(el: &UiaElementInfo) -> bool {
    matches!(el.control_type.as_str(), "Text" | "Document")
}

pub fn collect_inline_text_from_elements(elements: &[UiaElementInfo]) -> Option<String> {
    let parts: Vec<String> = elements
        .iter()
        .filter(|e| is_pure_text_stream_element(e))
        .filter_map(|e| {
            let txt = if !e.text_snippet.trim().is_empty() {
                e.text_snippet.trim()
            } else {
                e.name.trim()
            };
            if txt.is_empty() {
                None
            } else {
                Some(txt.to_string())
            }
        })
        .collect();
    if parts.is_empty() {
        None
    } else {
        let joined = parts.join("\n");
        if joined.chars().count() >= 2 {
            Some(joined)
        } else {
            None
        }
    }
}

/// Classifies the final semantic representation of a Blue Box / Lasso selection.
/// - `Lasso` never hijacks into `PureTextStream`.
/// - `Box` outputs `PureTextStream` ONLY when all captured items are text-stream elements (or
///   foreground sampling returned empty inside a text document/editor with valid `extracted_text`).
/// - Mixed controls (e.g. `Text` + `Button`, `ListItem`s, `DataItem`s) ALWAYS stay structured
///   groups and preserve any inline text excerpt alongside structured items.
pub fn classify_blue_selection_semantics(
    gesture: BlueGestureKind,
    elements: &[UiaElementInfo],
    extracted_text: Option<&str>,
) -> BlueSelectionSemantics {
    let cleaned_extracted = extracted_text
        .map(str::trim)
        .filter(|s| s.chars().count() >= 2)
        .map(ToString::to_string);

    if gesture == BlueGestureKind::Lasso {
        if elements.len() <= 1 {
            return BlueSelectionSemantics::SingleElement;
        }
        return BlueSelectionSemantics::StructuredGroup {
            inline_text_excerpt: collect_inline_text_from_elements(elements),
        };
    }

    // BlueGestureKind::Box multi-semantics:
    if elements.is_empty() {
        if let Some(excerpt) = cleaned_extracted {
            return BlueSelectionSemantics::PureTextStream { excerpt };
        }
        return BlueSelectionSemantics::SingleElement;
    }

    let all_text_stream = elements.iter().all(is_pure_text_stream_element);
    if all_text_stream {
        if let Some(excerpt) = cleaned_extracted.or_else(|| collect_inline_text_from_elements(elements))
        {
            return BlueSelectionSemantics::PureTextStream { excerpt };
        }
    }

    if elements.len() == 1 {
        BlueSelectionSemantics::SingleElement
    } else {
        BlueSelectionSemantics::StructuredGroup {
            inline_text_excerpt: collect_inline_text_from_elements(elements),
        }
    }
}

/// Best-effort budgeted UIA LCA discovery for `coalesce_same_parent_group`.
/// Returns `(parent_info, total_visible_children)` when all sampled items share a non-root
/// common ancestor smaller than 55% of `win_rect`.
fn resolve_common_parent_for_sampled(
    root_hwnd: HWND,
    expected_pid: u32,
    sampled: &[UiaElementInfo],
    win_rect: ScreenRect,
    win_class: &str,
) -> Option<(UiaElementInfo, usize)> {
    if sampled.len() < 2
        || is_desktop_window_class(win_class)
        || win_rect.w <= 0
        || win_rect.h <= 0
        || (expected_pid != 0 && crate::pick::uia_fast::is_uia_forbidden_for_pid(expected_pid))
    {
        return None;
    }

    let started = std::time::Instant::now();
    let budgeted = create_budgeted_uia(crate::pick::uia_fast::UiaBudget::Hover)?;
    let auto = &budgeted.auto;
    let walker = auto.get_control_view_walker().ok()?;

    // Probe up to 10 sampled items; for each, collect up to 4 ancestor (runtime_id, UIElement) pairs.
    let mut chains: Vec<Vec<(Vec<i32>, UIElement)>> = Vec::new();
    for el_info in sampled.iter().take(10) {
        if started.elapsed().as_millis() > 110 {
            return None;
        }
        let cx = el_info.rect.x + el_info.rect.w / 2;
        let cy = el_info.rect.y + el_info.rect.h / 2;
        let node = find_target_uia_element(auto, &walker, root_hwnd, expected_pid, cx, cy)?;
        let mut cur = node;
        let mut chain = Vec::with_capacity(4);
        for _ in 0..4 {
            let Ok(p) = walker.get_parent(&cur) else {
                break;
            };
            let ct = p.get_control_type().unwrap_or(ControlType::Custom);
            if matches!(ct, ControlType::Window | ControlType::Document) {
                break;
            }
            let rid = p.get_runtime_id().unwrap_or_default();
            if !rid.is_empty() {
                chain.push((rid, p.clone()));
            }
            cur = p;
        }
        if chain.is_empty() {
            return None;
        }
        chains.push(chain);
    }

    let first_chain = chains.first()?;
    let lca_el = first_chain.iter().find_map(|(rid, el)| {
        let shared_by_all = chains[1..]
            .iter()
            .all(|other| other.iter().any(|(orid, _)| orid == rid));
        if shared_by_all {
            Some(el.clone())
        } else {
            None
        }
    })?;

    // Fast reject if LCA area >= 55% of window area before counting children.
    let lca_rc = lca_el.get_bounding_rectangle().ok()?;
    let lca_w = (lca_rc.get_right() - lca_rc.get_left()).max(0) as i64;
    let lca_h = (lca_rc.get_bottom() - lca_rc.get_top()).max(0) as i64;
    let win_area = (win_rect.w as i64) * (win_rect.h as i64);
    if lca_w <= 4 || lca_h <= 4 || lca_w * lca_h * 100 >= win_area * 55 {
        return None;
    }

    // Count visible direct children of the LCA (capped at 64).
    let mut total_children = 0usize;
    if let Ok(mut child) = walker.get_first_child(&lca_el) {
        let mut guard = crate::pick::uia_fast::RuntimeIdCycleGuard::new(64);
        for _ in 0..64 {
            if started.elapsed().as_millis() > 140 {
                break;
            }
            let rid = child.get_runtime_id().unwrap_or_default();
            if !guard.visit(&rid) {
                break;
            }
            if let Ok(rc) = child.get_bounding_rectangle() {
                let cw = rc.get_right() - rc.get_left();
                let ch = rc.get_bottom() - rc.get_top();
                if cw > 2 && ch > 2 {
                    total_children += 1;
                }
            }
            match walker.get_next_sibling(&child) {
                Ok(next) => child = next,
                Err(_) => break,
            }
        }
    }
    if total_children == 0 {
        return None;
    }

    let parent_info = extract_uia_element_info(&lca_el, &walker, false);
    Some((parent_info, total_children))
}

/// CAD-style automatic Box vs Lasso trajectory classifier.
/// Straight/monotonic diagonal drags classify as `Box`; curving, hooking, reversing,
/// or looping trajectories seamlessly switch to `Lasso`.
pub fn classify_blue_gesture(points: &[(i32, i32)]) -> BlueGestureKind {
    if points.len() < 3 {
        return BlueGestureKind::Box;
    }
    let start = points[0];
    let end = *points.last().unwrap_or(&start);
    let dx_total = (end.0 - start.0) as f64;
    let dy_total = (end.1 - start.1) as f64;
    let chord = dx_total.hypot(dy_total);

    let mut arc_len = 0.0_f64;
    let (mut min_x, mut max_x) = (start.0, start.0);
    let (mut min_y, mut max_y) = (start.1, start.1);
    for w in points.windows(2) {
        let seg_dx = (w[1].0 - w[0].0) as f64;
        let seg_dy = (w[1].1 - w[0].1) as f64;
        arc_len += seg_dx.hypot(seg_dy);
        min_x = min_x.min(w[1].0);
        max_x = max_x.max(w[1].0);
        min_y = min_y.min(w[1].1);
        max_y = max_y.max(w[1].1);
    }

    if arc_len < 36.0 {
        return BlueGestureKind::Box;
    }
    if chord < 24.0 {
        // Closed loop returning near start point
        return BlueGestureKind::Lasso;
    }

    let overshoot_x_pos = max_x - start.0.max(end.0);
    let overshoot_x_neg = start.0.min(end.0) - min_x;
    let overshoot_y_pos = max_y - start.1.max(end.1);
    let overshoot_y_neg = start.1.min(end.1) - min_y;
    let max_overshoot = overshoot_x_pos
        .max(overshoot_x_neg)
        .max(overshoot_y_pos)
        .max(overshoot_y_neg);
    if max_overshoot > 26 {
        return BlueGestureKind::Lasso;
    }

    let straightness = chord / arc_len.max(1.0);
    if straightness < 0.80 {
        return BlueGestureKind::Lasso;
    }

    let mut max_perp_dev = 0.0_f64;
    for &(px, py) in &points[1..points.len() - 1] {
        let cross = ((px - start.0) as f64 * dy_total - (py - start.1) as f64 * dx_total).abs();
        let perp = cross / chord;
        if perp > max_perp_dev {
            max_perp_dev = perp;
        }
    }
    if max_perp_dev > 34.0 && (max_perp_dev / chord) > 0.24 {
        return BlueGestureKind::Lasso;
    }

    BlueGestureKind::Box
}

pub fn point_in_polygon(pt: (i32, i32), poly: &[(i32, i32)]) -> bool {
    if poly.len() < 3 {
        return false;
    }
    let (px, py) = (pt.0 as f64, pt.1 as f64);
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let (xi, yi) = (poly[i].0 as f64, poly[i].1 as f64);
        let (xj, yj) = (poly[j].0 as f64, poly[j].1 as f64);
        let intersects = ((yi > py) != (yj > py))
            && (px < (xj - xi) * (py - yi) / ((yj - yi) + 1e-12) + xi);
        if intersects {
            inside = !inside;
        }
        j = i;
    }
    inside
}

pub(super) fn rect_contains_pt(r: ScreenRect, pt: (i32, i32)) -> bool {
    pt.0 >= r.x && pt.0 <= r.x + r.w && pt.1 >= r.y && pt.1 <= r.y + r.h
}

pub fn rects_intersect(a: ScreenRect, b: ScreenRect) -> bool {
    a.x < b.x + b.w && a.x + a.w > b.x && a.y < b.y + b.h && a.y + a.h > b.y
}

pub(super) fn segments_intersect(a: (i32, i32), b: (i32, i32), c: (i32, i32), d: (i32, i32)) -> bool {
    fn orient(p: (i32, i32), q: (i32, i32), r: (i32, i32)) -> i64 {
        (q.0 - p.0) as i64 * (r.1 - p.1) as i64 - (q.1 - p.1) as i64 * (r.0 - p.0) as i64
    }
    fn on_seg(p: (i32, i32), q: (i32, i32), r: (i32, i32)) -> bool {
        q.0 >= p.0.min(r.0) && q.0 <= p.0.max(r.0) && q.1 >= p.1.min(r.1) && q.1 <= p.1.max(r.1)
    }
    let o1 = orient(a, b, c);
    let o2 = orient(a, b, d);
    let o3 = orient(c, d, a);
    let o4 = orient(c, d, b);

    if (o1 > 0 && o2 < 0 || o1 < 0 && o2 > 0) && (o3 > 0 && o4 < 0 || o3 < 0 && o4 > 0) {
        return true;
    }
    (o1 == 0 && on_seg(a, c, b))
        || (o2 == 0 && on_seg(a, d, b))
        || (o3 == 0 && on_seg(c, a, d))
        || (o4 == 0 && on_seg(c, b, d))
}

pub fn segment_intersects_rect(a: (i32, i32), b: (i32, i32), r: ScreenRect) -> bool {
    if rect_contains_pt(r, a) || rect_contains_pt(r, b) {
        return true;
    }
    let seg_min_x = a.0.min(b.0);
    let seg_max_x = a.0.max(b.0);
    let seg_min_y = a.1.min(b.1);
    let seg_max_y = a.1.max(b.1);
    if seg_max_x < r.x || seg_min_x > r.x + r.w || seg_max_y < r.y || seg_min_y > r.y + r.h {
        return false;
    }
    let tl = (r.x, r.y);
    let tr = (r.x + r.w, r.y);
    let br = (r.x + r.w, r.y + r.h);
    let bl = (r.x, r.y + r.h);
    segments_intersect(a, b, tl, tr)
        || segments_intersect(a, b, tr, br)
        || segments_intersect(a, b, br, bl)
        || segments_intersect(a, b, bl, tl)
}

/// True if the freehand blue polyline touches/crosses `r` OR encloses `r` (center or any corner inside polygon).
pub fn polyline_touches_or_encloses_rect(points: &[(i32, i32)], r: ScreenRect) -> bool {
    if points.is_empty() || r.w <= 0 || r.h <= 0 {
        return false;
    }
    for w in points.windows(2) {
        if segment_intersects_rect(w[0], w[1], r) {
            return true;
        }
    }
    if points.len() >= 3 {
        let cx = r.x + r.w / 2;
        let cy = r.y + r.h / 2;
        let probe_pts = [
            (cx, cy),
            (r.x + 2, r.y + 2),
            (r.x + r.w - 2, r.y + 2),
            (r.x + r.w - 2, r.y + r.h - 2),
            (r.x + 2, r.y + r.h - 2),
        ];
        if probe_pts.iter().any(|&p| point_in_polygon(p, points)) {
            return true;
        }
    }
    false
}

pub(super) fn is_strict_foreground_for_blue(
    info: &UiaElementInfo,
    win_rect: ScreenRect,
    win_class: &str,
) -> bool {
    if !is_valid_tap_element(info) {
        return false;
    }
    // Desktop: ONLY allow actual desktop icons (ListItem), never wallpaper/shell list/pane
    if is_desktop_window_class(win_class) {
        return info.control_type == "ListItem";
    }
    if classify_hover_target(info, win_rect, win_class) != HoverTargetKind::Element {
        return false;
    }
    // Never treat giant window-filling container panels as selected foreground items
    let win_area = (win_rect.w.max(1) as i64) * (win_rect.h.max(1) as i64);
    let el_area = (info.rect.w.max(0) as i64) * (info.rect.h.max(0) as i64);
    let is_container = matches!(
        info.control_type.as_str(),
        "Pane" | "Group" | "Window" | "Document" | "Custom" | "List" | "Table" | "Tree"
    );
    if is_container && el_area * 100 >= win_area * 55 {
        return false;
    }
    true
}

pub(super) struct BlueTextRangeHit {
    text: String,
    start_pt: (i32, i32),
    end_pt: (i32, i32),
    bbox: ScreenRect,
    container_info: UiaElementInfo,
}

pub(super) fn point_distance_to_rect(pt: (i32, i32), r: ScreenRect) -> i32 {
    let dx = if pt.0 < r.x {
        r.x - pt.0
    } else if pt.0 > r.x + r.w {
        pt.0 - (r.x + r.w)
    } else {
        0
    };
    let dy = if pt.1 < r.y {
        r.y - pt.1
    } else if pt.1 > r.y + r.h {
        pt.1 - (r.y + r.h)
    } else {
        0
    };
    ((dx as f64).hypot(dy as f64)) as i32
}

pub(super) fn find_text_pattern_ancestor(
    el: &UIElement,
    walker: &UITreeWalker,
) -> Option<(UIElement, UITextPattern)> {
    let mut cur = el.clone();
    for _ in 0..5 {
        if let Ok(tp) = cur.get_pattern::<UITextPattern>() {
            return Some((cur, tp));
        }
        match walker.get_parent(&cur) {
            Ok(p) => cur = p,
            Err(_) => break,
        }
    }
    None
}

pub(super) fn range_char_distance_to_pt(
    tp: &UITextPattern,
    pt: (i32, i32),
) -> Option<i32> {
    let probe = tp.get_range_from_point(UiaPoint::new(pt.0, pt.1)).ok()?;
    let enclosing = probe.get_enclosing_element().ok()?;
    let r = enclosing.get_bounding_rectangle().ok()?;
    let sr = ScreenRect {
        x: r.get_left(),
        y: r.get_top(),
        w: (r.get_right() - r.get_left()).max(1),
        h: (r.get_bottom() - r.get_top()).max(1),
    };
    Some(point_distance_to_rect(pt, sr))
}

pub(super) fn try_extract_win32_edit_char_range(
    el: &UIElement,
    tp: Option<&UITextPattern>,
    start_pt: (i32, i32),
    end_pt: (i32, i32),
) -> Option<String> {
    use uiautomation::patterns::UIValuePattern;
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::Graphics::Gdi::ScreenToClient;

    const EM_CHARFROMPOS: u32 = 0x00D7;
    // Standard Win32 Edit / WinForms TextBox passes packed MAKELPARAM(x, y) by value (safe cross-process).
    // RichEdit expects a pointer in LPARAM which is NOT marshaled cross-process, so skip it here.
    let class_lower = el
        .get_classname()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if class_lower.contains("richedit") || !class_lower.contains("edit") {
        return None;
    }
    let raw_hwnd: isize = el.get_native_window_handle().ok()?.into();
    if raw_hwnd == 0 {
        return None;
    }
    let hwnd = HWND(raw_hwnd as *mut std::ffi::c_void);
    let mut c1 = POINT {
        x: start_pt.0,
        y: start_pt.1,
    };
    let mut c2 = POINT {
        x: end_pt.0,
        y: end_pt.1,
    };
    unsafe {
        if !ScreenToClient(hwnd, &mut c1).as_bool() || !ScreenToClient(hwnd, &mut c2).as_bool() {
            return None;
        }
    }

    let char_index_at = |pt: &POINT| -> Option<usize> {
        let lparam = ((pt.x & 0xFFFF) | ((pt.y & 0xFFFF) << 16)) as isize;
        let mut res = 0usize;
        let ok = unsafe {
            windows::Win32::UI::WindowsAndMessaging::SendMessageTimeoutW(
                hwnd,
                EM_CHARFROMPOS,
                WPARAM(0),
                LPARAM(lparam),
                windows::Win32::UI::WindowsAndMessaging::SMTO_ABORTIFHUNG
                    | windows::Win32::UI::WindowsAndMessaging::SMTO_NORMAL,
                100,
                Some(&mut res),
            )
        };
        if ok.0 == 0 {
            None
        } else {
            Some(res & 0xFFFF)
        }
    };

    let idx1 = char_index_at(&c1)?;
    let idx2 = char_index_at(&c2)?;
    let lo = idx1.min(idx2);
    let hi = idx1.max(idx2);
    if hi <= lo {
        return None;
    }

    let full = tp
        .and_then(|p| p.get_document_range().ok())
        .and_then(|d| d.get_text(32_000).ok())
        .or_else(|| {
            el.get_pattern::<UIValuePattern>()
                .ok()
                .and_then(|vp| vp.get_value().ok())
        })?;
    let utf16: Vec<u16> = full.encode_utf16().collect();
    if lo >= utf16.len() {
        return None;
    }
    let end_excl = (hi + 1).min(utf16.len());
    let sliced = String::from_utf16_lossy(&utf16[lo..end_excl])
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .trim()
        .to_string();
    if sliced.chars().count() >= 2 {
        Some(sliced)
    } else {
        None
    }
}

struct ComMtaGuard(bool);

impl Drop for ComMtaGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                windows::Win32::System::Com::CoUninitialize();
            }
        }
    }
}

pub(super) struct BudgetedUia {
    pub(super) auto: UIAutomation,
    _com: ComMtaGuard,
}

pub(super) fn create_budgeted_uia(budget: crate::pick::uia_fast::UiaBudget) -> Option<BudgetedUia> {
    use windows::core::Interface;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, CUIAutomation8, ConnectionRecoveryBehaviorOptions_Enabled, IUIAutomation,
        IUIAutomation6,
    };
    let com_hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let com = ComMtaGuard(com_hr.is_ok());
    let automation: IUIAutomation = unsafe {
        CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
            .or_else(|_| CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER))
            .ok()?
    };
    if let Ok(auto6) = automation.cast::<IUIAutomation6>() {
        unsafe {
            let _ = auto6.SetConnectionRecoveryBehavior(ConnectionRecoveryBehaviorOptions_Enabled);
            let _ = auto6.SetConnectionTimeout(budget.connection_timeout_ms());
            let _ = auto6.SetTransactionTimeout(budget.transaction_timeout_ms());
        }
    }
    Some(BudgetedUia {
        auto: UIAutomation::from(automation),
        _com: com,
    })
}

fn should_allow_blue_text_pids<F: Fn(u32) -> bool>(
    expected_pid: u32,
    start_pid: u32,
    end_pid: u32,
    is_forbidden: F,
) -> bool {
    if expected_pid != 0 && is_forbidden(expected_pid) {
        return false;
    }
    if (start_pid != 0 && is_forbidden(start_pid)) || (end_pid != 0 && is_forbidden(end_pid)) {
        return false;
    }
    expected_pid != 0 || start_pid != 0 || end_pid != 0
}

fn should_probe_blue_point_pid<F: Fn(u32) -> bool>(
    pid: u32,
    expected_pid: u32,
    wclass: &str,
    is_forbidden: F,
) -> bool {
    if pid == 0 || is_forbidden(pid) {
        return false;
    }
    expected_pid == 0 || pid == expected_pid || is_desktop_window_class(wclass)
}

/// Optimized diagonal/horizontal blue text sweep:
/// 1) Uses UIA `UITextPattern::get_range_from_point(start..end)` to capture exact characters
///    from the first character touched to the last character touched across multiple lines.
/// 2) Falls back to reading-order sibling `Text` sweep when both endpoints hit sibling text rows.
pub(super) fn try_extract_blue_text_range(
    points: &[(i32, i32)],
    bbox: ScreenRect,
    root_hwnd: HWND,
    expected_pid: u32,
    win_class: &str,
) -> Option<BlueTextRangeHit> {
    if points.len() < 2 || is_desktop_window_class(win_class) {
        return None;
    }
    let start_pt = points[0];
    let end_pt = *points.last()?;
    let chord = ((end_pt.0 - start_pt.0) as f64).hypot((end_pt.1 - start_pt.1) as f64);
    if chord < 18.0 {
        return None;
    }
    // Skip closed lasso loops around icons/controls; diagonal/horizontal text sweeps are open strokes
    let mut arc_len = 0.0_f64;
    for w in points.windows(2) {
        arc_len += ((w[1].0 - w[0].0) as f64).hypot((w[1].1 - w[0].1) as f64);
    }
    if chord / arc_len.max(1.0) < 0.65 {
        return None;
    }
    let (_, start_pid, _, _) = resolve_root_window_at(start_pt.0, start_pt.1);
    let (_, end_pid, _, _) = resolve_root_window_at(end_pt.0, end_pt.1);
    if !should_allow_blue_text_pids(
        expected_pid,
        start_pid,
        end_pid,
        crate::pick::uia_fast::is_uia_forbidden_for_pid,
    ) {
        return None;
    }

    let budgeted = create_budgeted_uia(crate::pick::uia_fast::UiaBudget::Tap)?;
    let auto = &budgeted.auto;
    let walker = auto.get_control_view_walker().ok()?;
    let el_start = find_target_uia_element(auto, &walker, root_hwnd, expected_pid, start_pt.0, start_pt.1)?;
    let el_end = find_target_uia_element(auto, &walker, root_hwnd, expected_pid, end_pt.0, end_pt.1)?;

    // Reject if user clearly started/ended on an interactive non-text widget (button, checkbox, icon, etc.)
    let start_ct = format!("{:?}", el_start.get_control_type().unwrap_or(ControlType::Custom));
    let end_ct = format!("{:?}", el_end.get_control_type().unwrap_or(ControlType::Custom));
    let is_widget = |ct: &str| {
        matches!(
            ct,
            "Button"
                | "CheckBox"
                | "RadioButton"
                | "ComboBox"
                | "MenuItem"
                | "TabItem"
                | "ListItem"
                | "TreeItem"
                | "Slider"
                | "ScrollBar"
                | "Image"
        )
    };
    if is_widget(&start_ct) || is_widget(&end_ct) {
        return None;
    }

    // Tier 1: Exact character-level UIA TextPattern RangeFromPoint
    if let Some((tp_el, tp)) = find_text_pattern_ancestor(&el_start, &walker) {
        let start_near = range_char_distance_to_pt(&tp, start_pt)
            .map(|d| d <= 52)
            .unwrap_or(true);
        let end_near = range_char_distance_to_pt(&tp, end_pt)
            .map(|d| d <= 52)
            .unwrap_or(true);

        if start_near && end_near {
            let r_start_res = tp.get_range_from_point(UiaPoint::new(start_pt.0, start_pt.1));
            let r_end_res = tp.get_range_from_point(UiaPoint::new(end_pt.0, end_pt.1));
            match (r_start_res, r_end_res) {
                (Ok(r_start), Ok(r_end)) => {
                    let cmp = r_start
                        .compare_endpoints(
                            TextPatternRangeEndpoint::Start,
                            &r_end,
                            TextPatternRangeEndpoint::Start,
                        )
                        .unwrap_or(0);
                    let (first_r, last_r) = if cmp <= 0 {
                        (r_start, r_end)
                    } else {
                        (r_end, r_start)
                    };

                    let _ = first_r.move_endpoint_by_range(
                        TextPatternRangeEndpoint::End,
                        &last_r,
                        TextPatternRangeEndpoint::End,
                    );
                    // Include the final character under the end cursor tip
                    let _ = first_r.move_endpoint_by_unit(
                        TextPatternRangeEndpoint::End,
                        TextUnit::Character,
                        1,
                    );
                    if let Ok(raw_text) = first_r.get_text(8000) {
                        let cleaned = raw_text.replace("\r\n", "\n").trim().to_string();
                        if cleaned.chars().count() >= 2 {
                            let container_info = extract_uia_element_info(&tp_el, &walker, false);
                            return Some(BlueTextRangeHit {
                                text: cleaned,
                                start_pt,
                                end_pt,
                                bbox,
                                container_info,
                            });
                        }
                    }
                }
                (e1, e2) => {
                    log::debug!(
                        "[BLUE-TEXT] RangeFromPoint failed: start={:?} end={:?}",
                        e1.err(),
                        e2.err()
                    );
                }
            }
        }

        // Tier 1b (inside TextPattern provider): Win32 Edit fallback
        if let Some(text) = try_extract_win32_edit_char_range(&tp_el, Some(&tp), start_pt, end_pt) {
            let container_info = extract_uia_element_info(&tp_el, &walker, false);
            return Some(BlueTextRangeHit {
                text,
                start_pt,
                end_pt,
                bbox,
                container_info,
            });
        }
    }

    // Tier 1c: Classic Win32 Edit / WinForms TextBox (exposes ValuePattern instead of TextPattern)
    if let Some(text) = try_extract_win32_edit_char_range(&el_start, None, start_pt, end_pt) {
        let container_info = extract_uia_element_info(&el_start, &walker, false);
        return Some(BlueTextRangeHit {
            text,
            start_pt,
            end_pt,
            bbox,
            container_info,
        });
    }

    // Tier 2: Multi-line sibling `Text` sweep (for WinForms/WPF/Qt/chat UIs without TextPattern)
    if start_ct == "Text" && end_ct == "Text" {
        if let Ok(parent) = walker.get_parent(&el_start) {
            let y_min = start_pt.1.min(end_pt.1) - 6;
            let y_max = start_pt.1.max(end_pt.1) + 6;
            let mut rows: Vec<(i32, i32, String)> = Vec::new();
            if let Ok(mut child) = walker.get_first_child(&parent) {
                for _ in 0..100 {
                    let ct = format!("{:?}", child.get_control_type().unwrap_or(ControlType::Custom));
                    if ct == "Text" {
                        if let Ok(rc) = child.get_bounding_rectangle() {
                            let cy = (rc.get_top() + rc.get_bottom()) / 2;
                            if cy >= y_min && cy <= y_max {
                                let name = child.get_name().unwrap_or_default().trim().to_string();
                                if !name.is_empty() {
                                    rows.push((rc.get_top(), rc.get_left(), name));
                                }
                            }
                        }
                    }
                    match walker.get_next_sibling(&child) {
                        Ok(next) => child = next,
                        Err(_) => break,
                    }
                }
            }
            if rows.len() >= 2 {
                rows.sort_by_key(|(y, x, _)| (*y / 14, *x));
                let joined = rows
                    .into_iter()
                    .map(|(_, _, s)| s)
                    .collect::<Vec<_>>()
                    .join("\n");
                if joined.chars().count() >= 2 {
                    let container_info = extract_uia_element_info(&el_start, &walker, false);
                    return Some(BlueTextRangeHit {
                        text: joined,
                        start_pt,
                        end_pt,
                        bbox,
                        container_info,
                    });
                }
            }
        }
    }

    None
}

pub(super) fn sample_blue_foreground_elements(
    points: &[(i32, i32)],
    bbox: ScreenRect,
    gesture: BlueGestureKind,
    expected_pid: u32,
    cap: usize,
) -> Vec<UiaElementInfo> {
    let mut out: Vec<UiaElementInfo> = Vec::new();
    if expected_pid != 0 && crate::pick::uia_fast::is_uia_forbidden_for_pid(expected_pid) {
        return out;
    }

    let mut probe_points: Vec<(i32, i32)> = Vec::with_capacity(64);
    match gesture {
        BlueGestureKind::Box => {
            let cols = 6usize;
            let rows = 6usize;
            for r in 0..rows {
                for c in 0..cols {
                    let px = bbox.x + ((bbox.w as usize) * (2 * c + 1) / (2 * cols)) as i32;
                    let py = bbox.y + ((bbox.h as usize) * (2 * r + 1) / (2 * rows)) as i32;
                    probe_points.push((px, py));
                }
            }
            probe_points.push((bbox.x + 4, bbox.y + 4));
            probe_points.push((bbox.x + bbox.w - 4, bbox.y + bbox.h - 4));
        }
        BlueGestureKind::Lasso => {
            // 1. Sample along the blue stroke polyline (every ~20px, up to 34 pts) -> elements TOUCHED
            let mut accum = 0.0_f64;
            let step = 20.0_f64;
            if let Some(&first) = points.first() {
                probe_points.push(first);
            }
            for w in points.windows(2) {
                let d = ((w[1].0 - w[0].0) as f64).hypot((w[1].1 - w[0].1) as f64);
                accum += d;
                if accum >= step {
                    probe_points.push(w[1]);
                    accum = 0.0;
                    if probe_points.len() >= 34 {
                        break;
                    }
                }
            }
            if let Some(&last) = points.last() {
                probe_points.push(last);
            }

            // 2. Sample interior points enclosed inside the blue polygon -> elements ENCLOSED
            let grid = 8usize;
            let mut interior_added = 0usize;
            for r in 0..grid {
                for c in 0..grid {
                    if interior_added >= 24 {
                        break;
                    }
                    let px = bbox.x + ((bbox.w as usize) * (2 * c + 1) / (2 * grid)) as i32;
                    let py = bbox.y + ((bbox.h as usize) * (2 * r + 1) / (2 * grid)) as i32;
                    if point_in_polygon((px, py), points) {
                        probe_points.push((px, py));
                        interior_added += 1;
                    }
                }
            }
        }
    }

    let mut seen_els: HashSet<String> = HashSet::new();
    let started = std::time::Instant::now();

    let geom_matches = |rect: ScreenRect| -> bool {
        match gesture {
            BlueGestureKind::Box => rects_intersect(bbox, rect),
            BlueGestureKind::Lasso => polyline_touches_or_encloses_rect(points, rect),
        }
    };

    for (px, py) in probe_points {
        if out.len() >= cap || started.elapsed().as_millis() > 480 {
            break;
        }
        let (rhwnd, pid, _, wclass) = resolve_root_window_at(px, py);
        if !should_probe_blue_point_pid(
            pid,
            expected_pid,
            &wclass,
            crate::pick::uia_fast::is_uia_forbidden_for_pid,
        ) {
            continue;
        }
        let win_rect = get_window_screen_rect(rhwnd);
        let info = match crate::pick::uia_fast::inspect_point_cached_outcome(
            crate::pick::uia_fast::UiaBudget::Hover,
            rhwnd,
            pid,
            px,
            py,
            false,
        ) {
            crate::pick::uia_fast::FastUiaOutcome::Hit(info) => info,
            crate::pick::uia_fast::FastUiaOutcome::EmptyOrFiltered => continue,
            crate::pick::uia_fast::FastUiaOutcome::SessionUnavailable => break,
        };
        if is_strict_foreground_for_blue(&info, win_rect, &wclass) && geom_matches(info.rect) {
            let key = format!(
                "{}:{}:{}:{}:{}",
                info.control_type_id, info.rect.x, info.rect.y, info.name, info.automation_id
            );
            if seen_els.insert(key) {
                out.push(info);
            }
        }
    }

    // Natural top-to-bottom, left-to-right reading order
    out.sort_by_key(|e| (e.rect.y / 18, e.rect.x));
    out.truncate(cap);
    out
}


/// Left-button BLUE drag:
/// 1) Word / Excel / PPT smart selection if inside Office canvas
/// 2) Unified Box / Lasso foreground sampling with Box internal multi-semantics
///    (pure text stream -> text excerpt; mixed/multi controls -> structured group + inline text;
///    same-parent >=75% coverage & <55% window area -> LCA coalesced single parent container),
///    always forwarding full `elements`, `selection_bbox`, and `gesture` to deep adapters.
pub(super) fn execute_blue_selection_pick(
    app: &AppHandle,
    shared: &AppShared,
    points: Vec<(i32, i32)>,
    pre_capture: Option<RawScreenCapture>,
    locked_gesture: Option<BlueGestureKind>,
) {
    // Keep Word text drag, Excel cell range/floating box, and PPT multi-shape selection inside Office canvas,
    // strictly forwarding the backend locked Box/Lasso gesture.
    if try_execute_office_drag_pick(app, shared, &points, pre_capture.as_ref(), locked_gesture) {
        return;
    }

    let (mut min_x, mut min_y) = points[0];
    let (mut max_x, mut max_y) = points[0];
    for &(px, py) in &points[1..] {
        min_x = min_x.min(px);
        min_y = min_y.min(py);
        max_x = max_x.max(px);
        max_y = max_y.max(py);
    }
    let bbox = ScreenRect {
        x: min_x,
        y: min_y,
        w: (max_x - min_x).max(12),
        h: (max_y - min_y).max(12),
    };
    // Single source of truth: strictly reuse the locked gesture from drag emissions when provided.
    let gesture = locked_gesture.unwrap_or_else(|| classify_blue_gesture(&points));
    let pick_gesture = gesture.to_pick_gesture_kind();
    let start_pt = points[0];
    let end_pt = *points.last().unwrap_or(&start_pt);
    let center_x = bbox.x + bbox.w / 2;
    let center_y = bbox.y + bbox.h / 2;

    let (root_hwnd, target_pid, win_title, win_class) = resolve_root_window_at(start_pt.0, start_pt.1);
    if target_pid == 0 {
        if let Some(ov) = app.get_webview_window("overlay") {
            let _ = ov.emit("pen:clear_stroke", serde_json::json!({}));
        }
        return;
    }

    let cfg = shared.config.lock().map(|c| c.clone()).unwrap_or_default();
    let proc_meta = inspect_process(target_pid, &cfg.app_source_map);
    let app_display = if !proc_meta.product_name.is_empty() {
        proc_meta.product_name.as_str()
    } else if !proc_meta.exe_name.is_empty() {
        proc_meta.exe_name.as_str()
    } else {
        "App"
    };
    let win_rect = get_window_screen_rect(root_hwnd);
    let mon = MonitorSpace::for_point(center_x, center_y, root_hwnd);

    // Visio diagram Box / Lasso priority: resolve multi-node flow topology directly via Visio COM
    // before UIA sampling or generic canvas fallback.
    if adapters::visio_com::is_visio_window(&proc_meta.exe_name, &win_class, &win_title) {
        let lasso_poly = (gesture == BlueGestureKind::Lasso).then_some(points.as_slice());
        if let Some(visio_sel) = adapters::visio_com::pick_visio_nodes_in_region(
            &shared.broker,
            root_hwnd,
            Some(target_pid),
            bbox,
            lasso_poly,
        ) {
            let n = shared.allocate_pick_number();
            let capsule_id = next_pick_capsule_id(n);
            let item_rects: Vec<ScreenRect> = match &visio_sel.geometry {
                CapturedGeometry::MultiNode { nodes } => nodes.clone(),
                _ => vec![visio_sel.bounding_rect],
            };
            let pts_json: Vec<serde_json::Value> = points
                .iter()
                .map(|&(px, py)| serde_json::json!({ "x": px, "y": py }))
                .collect();
            let picked_payload = serde_json::json!({
                "n": n,
                "mode": if gesture == BlueGestureKind::Lasso { "blue_lasso" } else { "blue_box" },
                "color": "blue",
                "strokes": pts_json,
                "rect": visio_sel.bounding_rect,
                "itemRects": item_rects,
                "geometry": serde_json::to_value(&visio_sel.geometry).unwrap_or(serde_json::Value::Null),
            });
            emit_overlay_picked(app, picked_payload, &capsule_id, root_hwnd, target_pid);
            let raw_cap = pre_capture
                .or_else(|| capture_target_window_bitblt(root_hwnd, center_x, center_y).ok());
            let stroke_slice: &[(i32, i32)] =
                if gesture == BlueGestureKind::Lasso { &points } else { &[] };
            let screenshots = if is_conformal_geometry(&visio_sel.geometry) {
                save_geometry_dual_paths(
                    app,
                    raw_cap.as_ref(),
                    &visio_sel.geometry,
                    n,
                    CaptureAnnotationColor::Blue,
                    &cfg,
                )
            } else {
                save_blue_dual_paths(
                    app,
                    raw_cap.as_ref(),
                    Some(visio_sel.bounding_rect),
                    &item_rects,
                    stroke_slice,
                    n,
                    &cfg,
                )
            };
            let grounding_lines = grounding::format_drag_grounding(
                root_hwnd,
                win_rect,
                &mon,
                start_pt,
                end_pt,
                visio_sel.bounding_rect,
            );
            let (capsule, meta) = build_visio_selection_capsule(&VisioSelectionCapsuleInput {
                n,
                kind: "visio_selection",
                gesture_tag: gesture.as_str(),
                gesture_zh: if gesture == BlueGestureKind::Lasso {
                    "Visio 套索"
                } else {
                    "Visio 框选"
                },
                pid: target_pid,
                hwnd: root_hwnd.0 as isize,
                win_rect,
                anchor_pt: (center_x, center_y),
                dpi_scale: mon.dpi_scale as f32,
                win_title: &win_title,
                win_class: &win_class,
                proc_meta: &proc_meta,
                selection: &visio_sel,
                grounding_lines: &grounding_lines,
                screenshots: &screenshots,
            });
            log::info!(
                "Committed Visio Region Pick #{n}: mode={} displayName='{}' nodes={} bbox=({},{},{}x{}) screenshot={:?}",
                if gesture == BlueGestureKind::Lasso {
                    "blue_lasso_visio"
                } else {
                    "blue_box_visio"
                },
                visio_sel.display_name,
                visio_sel.selected_nodes.len(),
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

    // AutoCAD drawing Box / Lasso priority: resolve single/multi entities directly via AutoCAD COM
    // (`Polyline` for a single curve entity, `MultiNode` for multi-entity regions) before UIA sampling.
    if adapters::autocad_com::is_autocad_window(&proc_meta.exe_name, &win_class, &win_title) {
        let lasso_poly = (gesture == BlueGestureKind::Lasso).then_some(points.as_slice());
        if let Some(acad_sel) = adapters::autocad_com::pick_autocad_entities_in_region(
            &shared.broker,
            root_hwnd,
            Some(target_pid),
            mon.dpi_scale,
            bbox,
            lasso_poly,
        ) {
            let n = shared.allocate_pick_number();
            let capsule_id = next_pick_capsule_id(n);
            let item_rects: Vec<ScreenRect> = match &acad_sel.geometry {
                CapturedGeometry::MultiNode { nodes } => nodes.clone(),
                _ => vec![acad_sel.bounding_rect],
            };
            let raw_cap = pre_capture
                .or_else(|| capture_target_window_bitblt(root_hwnd, center_x, center_y).ok());
            let pts_json: Vec<serde_json::Value> = points
                .iter()
                .map(|&(px, py)| serde_json::json!({ "x": px, "y": py }))
                .collect();
            let picked_payload = serde_json::json!({
                "n": n,
                "mode": if gesture == BlueGestureKind::Lasso { "blue_lasso" } else { "blue_box" },
                "color": "blue",
                "strokes": pts_json,
                "rect": acad_sel.bounding_rect,
                "itemRects": item_rects,
                "geometry": serde_json::to_value(&acad_sel.geometry).unwrap_or(serde_json::Value::Null),
            });
            emit_overlay_picked(app, picked_payload, &capsule_id, root_hwnd, target_pid);
            let stroke_slice: &[(i32, i32)] =
                if gesture == BlueGestureKind::Lasso { &points } else { &[] };
            let screenshots = if is_conformal_geometry(&acad_sel.geometry) {
                save_geometry_dual_paths(
                    app,
                    raw_cap.as_ref(),
                    &acad_sel.geometry,
                    n,
                    CaptureAnnotationColor::Blue,
                    &cfg,
                )
            } else {
                save_blue_dual_paths(
                    app,
                    raw_cap.as_ref(),
                    Some(acad_sel.bounding_rect),
                    &item_rects,
                    stroke_slice,
                    n,
                    &cfg,
                )
            };
            let grounding_lines = grounding::format_drag_grounding(
                root_hwnd,
                win_rect,
                &mon,
                start_pt,
                end_pt,
                acad_sel.bounding_rect,
            );
            let (capsule, meta) =
                build_autocad_selection_capsule(&AutoCadSelectionCapsuleInput {
                    n,
                    kind: "autocad_selection",
                    gesture_tag: gesture.as_str(),
                    gesture_zh: if gesture == BlueGestureKind::Lasso {
                        "AutoCAD 套索"
                    } else {
                        "AutoCAD 框选"
                    },
                    pid: target_pid,
                    hwnd: root_hwnd.0 as isize,
                    win_rect,
                    anchor_pt: (center_x, center_y),
                    dpi_scale: mon.dpi_scale as f32,
                    win_title: &win_title,
                    win_class: &win_class,
                    proc_meta: &proc_meta,
                    selection: &acad_sel,
                    grounding_lines: &grounding_lines,
                    screenshots: &screenshots,
                });
            log::info!(
                "Committed AutoCAD Region Pick #{n}: mode={} displayName='{}' entities={} bbox=({},{},{}x{}) screenshot={:?}",
                if gesture == BlueGestureKind::Lasso {
                    "blue_lasso_autocad"
                } else {
                    "blue_box_autocad"
                },
                acad_sel.display_name,
                acad_sel.selected_entities.len(),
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

    // Unified foreground sampling FIRST (no pre-emptive Priority 1 diagonal swipe-text hijack!).
    let raw_sampled = sample_blue_foreground_elements(&points, bbox, gesture, target_pid, 80);
    let coalesced_native = normalize_blue_native_elements(&raw_sampled, mon.dpi_scale);
    let in_office_canvas = office::detect_office_canvas_at(center_x, center_y)
        .map(|h| h.in_canvas)
        .unwrap_or(false);
    let cached_visuals: Vec<hitmap::HitMapEntry> = if in_office_canvas {
        Vec::new()
    } else {
        hitmap::collect_cached_visual_entries_in_rect(root_hwnd.0 as isize, win_rect, bbox)
    }
    .into_iter()
    .filter(|e| match gesture {
        BlueGestureKind::Box => rects_intersect(bbox, e.rect),
        BlueGestureKind::Lasso => polyline_touches_or_encloses_rect(&points, e.rect),
    })
    .collect();
    let sampled =
        fuse_blue_selection_with_visual_cache(coalesced_native, cached_visuals, mon.dpi_scale);

    // Box internal multi-semantics: only probe character-level text range when Box lands on
    // pure-text stream or a text Document/Edit whose outer container was excluded as background.
    let box_text_hit = if gesture == BlueGestureKind::Box
        && (sampled.is_empty() || sampled.iter().all(is_pure_text_stream_element))
    {
        try_extract_blue_text_range(&points, bbox, root_hwnd, target_pid, &win_class)
    } else {
        None
    };

    if sampled.is_empty() && box_text_hit.is_none() {
        let raw_cap =
            pre_capture.or_else(|| capture_target_window_bitblt(root_hwnd, center_x, center_y).ok());

        // PDF local high-precision WinRT OCR fallback (scanned PDFs, SumatraPDF, dual-column PDFium)
        // placed BEFORE generic canvas visual nodes fallback so PDFs never report "未检测到前景元素".
        let pdf_ctx = AdapterContext {
            hwnd: root_hwnd.0 as isize,
            window_title: win_title.clone(),
            window_class: win_class.clone(),
            proc_meta: proc_meta.clone(),
            primary_element: None,
            elements: Vec::new(),
            selection_bbox: Some(bbox),
            gesture: pick_gesture,
            is_red_doodle: false,
            tap_point: Some((center_x, center_y)),
            broker: shared.broker.clone(),
        };
        if adapters::pdf::matches(&pdf_ctx) {
            let pdf_res = raw_cap
                .as_ref()
                .and_then(|raw| {
                    adapters::pdf::extract_pdf_region_from_capture(
                        &pdf_ctx,
                        raw,
                        bbox,
                        adapters::pdf::DEFAULT_PDF_OCR_TIMEOUT_MS,
                    )
                })
                .or_else(|| {
                    adapters::pdf::extract_pdf_region_with_safe_bitblt(
                        &pdf_ctx,
                        bbox,
                        adapters::pdf::DEFAULT_PDF_OCR_TIMEOUT_MS,
                    )
                });
            if let Some(res) = pdf_res {
                let n = shared.allocate_pick_number();
                let capsule_id = next_pick_capsule_id(n);
                let pts_json: Vec<serde_json::Value> = points
                    .iter()
                    .map(|&(px, py)| serde_json::json!({ "x": px, "y": py }))
                    .collect();
                let picked_payload = serde_json::json!({
                    "n": n,
                    "mode": if gesture == BlueGestureKind::Lasso { "blue_lasso" } else { "blue_box" },
                    "color": "blue",
                    "strokes": pts_json,
                    "rect": res.region_rect,
                    "geometry": serde_json::to_value(&res.geometry).unwrap_or(serde_json::Value::Null),
                });
                emit_overlay_picked(app, picked_payload, &capsule_id, root_hwnd, target_pid);
                let stroke_slice: &[(i32, i32)] =
                    if gesture == BlueGestureKind::Lasso { &points } else { &[] };
                let screenshots = save_blue_dual_paths(
                    app,
                    raw_cap.as_ref(),
                    Some(res.region_rect),
                    &[],
                    stroke_slice,
                    n,
                    &cfg,
                );
                let grounding_lines = grounding::format_drag_grounding(
                    root_hwnd,
                    win_rect,
                    &mon,
                    start_pt,
                    end_pt,
                    res.region_rect,
                );
                let (capsule, meta) = build_pdf_region_capsule(&PdfRegionCapsuleInput {
                    n,
                    gesture,
                    pid: target_pid,
                    hwnd: root_hwnd.0 as isize,
                    win_rect,
                    anchor_pt: (center_x, center_y),
                    dpi_scale: mon.dpi_scale as f32,
                    win_title: &win_title,
                    win_class: &win_class,
                    proc_meta: &proc_meta,
                    pdf: &res,
                    grounding_lines: &grounding_lines,
                    screenshots: &screenshots,
                });
                log::info!(
                    "Committed PDF OCR Fallback Pick #{n}: displayName='{}' ocr_status={} chars={} bbox=({},{},{}x{}) screenshot={:?}",
                    res.display_name,
                    res.ocr_status.as_str(),
                    res.text.chars().count(),
                    res.region_rect.x,
                    res.region_rect.y,
                    res.region_rect.w,
                    res.region_rect.h,
                    screenshots.annotated
                );
                inject_capsule_into_bar_with_meta(app, &capsule, Some(&capsule_id), Some(meta));
                return;
            }
        }

        // Black-box canvas visual node fallback (Figma / XMind / 飞书演示 / Canva / whiteboards
        // where UIA exposes zero foreground child controls inside the viewport).
        let app_hint = canvas_nodes::infer_canvas_app_label(&proc_meta.exe_name, &win_title);
        let canvas_res = raw_cap.as_ref().map(|raw| {
            canvas_nodes::detect_canvas_nodes_in_capture(
                raw,
                bbox,
                &points,
                mon.dpi_scale as f32,
                app_hint,
            )
        });
        if let Some(res) = canvas_res.filter(|r| !r.nodes.is_empty()) {
            let n = shared.allocate_pick_number();
            let node_rects: Vec<ScreenRect> = res.nodes.iter().map(|node| node.rect).collect();
            let geometry = res
                .geometry
                .clone()
                .unwrap_or_else(|| CapturedGeometry::MultiNode {
                    nodes: node_rects.clone(),
                });
            let canvas_elements = build_canvas_node_uia_elements(&res.nodes);
            let adapter_outputs = collect_deep_adapter_outputs(
                AdapterContext {
                    hwnd: root_hwnd.0 as isize,
                    window_title: win_title.clone(),
                    window_class: win_class.clone(),
                    proc_meta: proc_meta.clone(),
                    primary_element: canvas_elements.first().cloned(),
                    elements: canvas_elements,
                    selection_bbox: Some(bbox),
                    gesture: pick_gesture,
                    is_red_doodle: false,
                    tap_point: Some((center_x, center_y)),
                    broker: shared.broker.clone(),
                },
                900,
            );
            let capsule_id = next_pick_capsule_id(n);
            let pts_json: Vec<serde_json::Value> = points
                .iter()
                .map(|&(px, py)| serde_json::json!({ "x": px, "y": py }))
                .collect();
            let picked_payload = serde_json::json!({
                "n": n,
                "mode": if gesture == BlueGestureKind::Lasso { "blue_lasso" } else { "blue_box" },
                "color": "blue",
                "strokes": pts_json,
                "rect": bbox,
                "itemRects": node_rects,
                "geometry": serde_json::to_value(&geometry).unwrap_or(serde_json::Value::Null),
            });
            emit_overlay_picked(app, picked_payload, &capsule_id, root_hwnd, target_pid);
            let screenshots = save_geometry_dual_paths(
                app,
                raw_cap.as_ref(),
                &geometry,
                n,
                CaptureAnnotationColor::Blue,
                &cfg,
            );
            let grounding_lines =
                grounding::format_drag_grounding(root_hwnd, win_rect, &mon, start_pt, end_pt, bbox);
            let (capsule, meta) = build_canvas_nodes_capsule(&CanvasNodesCapsuleInput {
                n,
                gesture,
                pid: target_pid,
                hwnd: root_hwnd.0 as isize,
                win_rect,
                bbox,
                anchor_pt: (center_x, center_y),
                dpi_scale: mon.dpi_scale as f32,
                win_title: &win_title,
                win_class: &win_class,
                proc_meta: &proc_meta,
                canvas: &res,
                geometry: &geometry,
                adapter_outputs: &adapter_outputs,
                grounding_lines: &grounding_lines,
                screenshots: &screenshots,
            });
            log::info!(
                "Committed Canvas Visual Nodes Pick #{n}: mode={} displayName='{}' nodes={} bbox=({},{},{}x{}) screenshot={:?} clean_screenshot={:?}",
                if gesture == BlueGestureKind::Lasso {
                    "blue_lasso_canvas"
                } else {
                    "blue_box_canvas"
                },
                res.display_name,
                res.nodes.len(),
                bbox.x,
                bbox.y,
                bbox.w,
                bbox.h,
                screenshots.annotated,
                screenshots.clean
            );
            inject_capsule_into_bar_with_meta(app, &capsule, Some(&capsule_id), Some(meta));
            return;
        }

        log::info!(
            "Blue {:?} found 0 foreground elements and 0 canvas nodes (background excluded) in bbox=({},{},{}x{})",
            gesture,
            bbox.x,
            bbox.y,
            bbox.w,
            bbox.h
        );
        if let Some(ov) = app.get_webview_window("overlay") {
            let _ = ov.emit("pen:clear_stroke", serde_json::json!({}));
        }
        emit_pick_toast(app, "蓝线范围内未检测到前景元素（已自动排除背景）");
        return;
    }

    let semantics = classify_blue_selection_semantics(
        gesture,
        &sampled,
        box_text_hit.as_ref().map(|h| h.text.as_str()),
    );

    // Pure text stream inside Box -> text excerpt capsule, STILL calling deep adapters with full context!
    if let BlueSelectionSemantics::PureTextStream { excerpt } = semantics {
        let n = shared.allocate_pick_number();
        let badge = circled_badge(n);
        let text_bbox = box_text_hit.as_ref().map(|h| h.bbox).unwrap_or(bbox);
        let raw_container_info = box_text_hit
            .as_ref()
            .map(|h| h.container_info.clone())
            .or_else(|| sampled.first().cloned());
        let (adapter_ctx, container_info, adapter_elements) =
            build_pure_text_stream_adapter_context(
                root_hwnd.0 as isize,
                &win_title,
                &win_class,
                &proc_meta,
                raw_container_info,
                &sampled,
                &excerpt,
                text_bbox,
                pick_gesture,
                (center_x, center_y),
                shared.broker.clone(),
            );

        let adapter_outputs = collect_deep_adapter_outputs(adapter_ctx, 1200);
        let adapter_geometry = adapter_outputs.iter().find_map(|o| o.geometry.clone());
        let capsule_id = next_pick_capsule_id(n);

        let pts_json: Vec<serde_json::Value> = points
            .iter()
            .map(|&(px, py)| serde_json::json!({ "x": px, "y": py }))
            .collect();
        let mut picked_payload = serde_json::json!({
            "n": n,
            "mode": "blue_box",
            "color": "blue",
            "strokes": pts_json,
        });
        if let Some(ref geom) = adapter_geometry {
            picked_payload["geometry"] =
                serde_json::to_value(geom).unwrap_or(serde_json::Value::Null);
            if !matches!(geom, CapturedGeometry::EdgeChain3D { .. }) {
                picked_payload["rect"] =
                    serde_json::to_value(text_bbox).unwrap_or(serde_json::Value::Null);
            }
        } else {
            picked_payload["rect"] =
                serde_json::to_value(text_bbox).unwrap_or(serde_json::Value::Null);
        }
        emit_overlay_picked(app, picked_payload, &capsule_id, root_hwnd, target_pid);

        let raw_cap =
            pre_capture.or_else(|| capture_target_window_bitblt(root_hwnd, center_x, center_y).ok());
        let screenshots = match adapter_geometry.as_ref().filter(|g| is_conformal_geometry(g)) {
            Some(geom) => save_geometry_dual_paths(
                app,
                raw_cap.as_ref(),
                geom,
                n,
                CaptureAnnotationColor::Blue,
                &cfg,
            ),
            None => save_blue_dual_paths(
                app,
                raw_cap.as_ref(),
                Some(text_bbox),
                &[],
                &[],
                n,
                &cfg,
            ),
        };

        let grounding_lines = grounding::format_drag_grounding(
            root_hwnd,
            win_rect,
            &mon,
            box_text_hit.as_ref().map(|h| h.start_pt).unwrap_or(start_pt),
            box_text_hit.as_ref().map(|h| h.end_pt).unwrap_or(end_pt),
            text_bbox,
        );
        let one_line_preview = excerpt
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        let short_preview = truncate_chars(&one_line_preview, 22);
        let char_count = excerpt.chars().count();

        let mut lines = Vec::new();
        lines.push(format!(
            "[DSB-PICK #{n} badge={badge} kind=blue_text_select gesture=box chars={char_count} app=\"{}\"]",
            proc_meta.exe_name
        ));
        lines.push(format!("window_title: {}", win_title.trim()));
        lines.push(format!("window_class: {win_class}"));
        lines.push(format!(
            "process: pid={} exe=\"{}\" framework=\"{}\"",
            proc_meta.pid, proc_meta.exe_path, proc_meta.framework_guess
        ));
        lines.extend(grounding_lines);
        if let Some(ref ci) = container_info {
            lines.push(format!(
                "source_control: type={} name=\"{}\"",
                ci.control_type,
                truncate_chars(&ci.name, 60)
            ));
        }
        lines.push("selected_text:".to_string());
        lines.push(truncate_chars(&super::redaction::redact_sensitive_text(&excerpt), 6000));
        for ad in &adapter_outputs {
            lines.push(format!("adapter[{}]:", ad.adapter));
            for l in &ad.lines {
                lines.push(format!("  {l}"));
            }
            for p in ad.paths.iter().take(8) {
                if let Some(meta) = inspect_path_metadata(Path::new(p), 600) {
                    append_fs_meta_lines(&mut lines, &meta);
                }
            }
        }
        push_blue_dual_screenshot_lines(&mut lines, &screenshots);
        lines.push("[/DSB-PICK]".to_string());

        let mut capsule = CapsulePayload {
            summary: CapsuleQuoteSummary {
                label: badge.clone(),
                title: format!("{badge} {short_preview}"),
                detail: format!("{app_display} · {char_count} 字"),
                body: truncate_chars(&one_line_preview, 120),
            },
            text: lines.join("\n"),
        };

        let display_name = generate_refined_display_name(&DisplayNameInput {
            proc_meta: &proc_meta,
            win_title: &win_title,
            win_class: &win_class,
            primary_el: container_info.as_ref(),
            elements: &adapter_elements,
            adapter_outputs: &adapter_outputs,
            text_excerpt: Some(&excerpt),
            fallback_title: &short_preview,
            ..Default::default()
        });
        let mut meta = serde_json::json!({
            "displayName": display_name,
            "subtitle": capsule.summary.detail,
        });
        if let Some(ref geom) = adapter_geometry {
            meta["geometry"] = serde_json::to_value(geom).unwrap_or(serde_json::Value::Null);
        }
        let base_hint = match container_info.as_ref() {
            Some(ci) => {
                let mut text_el = ci.clone();
                text_el.rect = text_bbox;
                cua_bridge::build_cua_target_hint_from_element(
                    target_pid,
                    root_hwnd.0 as isize,
                    &text_el,
                    Some((center_x, center_y)),
                    Some(win_rect),
                )
            }
            None => cua_bridge::build_cua_target_hint_for_region(
                target_pid,
                root_hwnd.0 as isize,
                text_bbox,
                Some((center_x, center_y)),
                Some(win_rect),
                "Text",
                &short_preview,
            ),
        };
        attach_cua_target_to_capsule(
            &mut capsule,
            base_hint,
            &adapter_outputs,
            mon.dpi_scale as f32,
            &mut meta,
        );

        log::info!(
            "Committed Stroke Pick #{n}: mode=blue_box_text chars={char_count} bbox=({},{},{}x{})",
            text_bbox.x,
            text_bbox.y,
            text_bbox.w,
            text_bbox.h
        );
        inject_capsule_into_bar_with_meta(app, &capsule, Some(&capsule_id), Some(meta));
        return;
    }

    // Attempt LCA same-parent container coalescing when multiple foreground elements were sampled.
    let coalesce_outcome = if sampled.len() >= 2 {
        let lca = resolve_common_parent_for_sampled(
            root_hwnd,
            target_pid,
            &sampled,
            win_rect,
            &win_class,
        );
        coalesce_same_parent_group(
            &sampled,
            lca.as_ref().map(|(p, _)| p),
            lca.as_ref().map(|(_, count)| *count).unwrap_or(0),
            win_rect,
        )
    } else {
        CoalesceOutcome::KeepSeparate(sampled.clone())
    };

    let n = shared.allocate_pick_number();
    let (capture_rect, item_rects, primary_for_adapter, elements_for_adapter, lca_parent_cov) =
        match &coalesce_outcome {
            CoalesceOutcome::CoalescedToParent {
                parent,
                children,
                coverage_ratio,
            } => (
                Some(parent.rect),
                vec![parent.rect],
                Some((**parent).clone()),
                children.clone(),
                Some(((**parent).clone(), children.clone(), *coverage_ratio)),
            ),
            CoalesceOutcome::KeepSeparate(els) => {
                let rects: Vec<ScreenRect> = els.iter().map(|e| e.rect).collect();
                let cap_rc = if els.len() == 1 {
                    Some(els[0].rect)
                } else {
                    Some(bbox)
                };
                (cap_rc, rects, els.first().cloned(), els.clone(), None)
            }
        };

    let inline_text_excerpt = match &semantics {
        BlueSelectionSemantics::StructuredGroup {
            inline_text_excerpt,
        } => inline_text_excerpt.as_deref(),
        _ => None,
    };

    let group_adapter_ctx = build_blue_group_adapter_context(
        root_hwnd.0 as isize,
        &win_title,
        &win_class,
        &proc_meta,
        primary_for_adapter.clone(),
        &elements_for_adapter,
        inline_text_excerpt,
        capture_rect.unwrap_or(bbox),
        pick_gesture,
        (center_x, center_y),
        shared.broker.clone(),
    );
    let adapter_outputs = collect_deep_adapter_outputs(group_adapter_ctx, 1200);
    let adapter_geometry = adapter_outputs.iter().find_map(|o| o.geometry.clone());
    let capsule_id = next_pick_capsule_id(n);

    let pts_json: Vec<serde_json::Value> = points
        .iter()
        .map(|&(px, py)| serde_json::json!({ "x": px, "y": py }))
        .collect();
    let mut picked_payload = serde_json::json!({
        "n": n,
        "mode": if gesture == BlueGestureKind::Lasso { "blue_lasso" } else { "blue_box" },
        "color": "blue",
        "strokes": pts_json,
        "itemRects": item_rects,
    });
    if let Some(ref geom) = adapter_geometry {
        picked_payload["geometry"] =
            serde_json::to_value(geom).unwrap_or(serde_json::Value::Null);
        if !matches!(geom, CapturedGeometry::EdgeChain3D { .. }) {
            picked_payload["rect"] =
                serde_json::to_value(capture_rect.unwrap_or(bbox)).unwrap_or(serde_json::Value::Null);
        }
    } else {
        picked_payload["rect"] =
            serde_json::to_value(capture_rect.unwrap_or(bbox)).unwrap_or(serde_json::Value::Null);
    }
    emit_overlay_picked(app, picked_payload, &capsule_id, root_hwnd, target_pid);

    let raw_cap =
        pre_capture.or_else(|| capture_target_window_bitblt(root_hwnd, center_x, center_y).ok());
    let stroke_slice: &[(i32, i32)] = if gesture == BlueGestureKind::Lasso && lca_parent_cov.is_none() {
        &points
    } else {
        &[]
    };
    let capture_items: &[ScreenRect] = if lca_parent_cov.is_none() && item_rects.len() > 1 {
        &item_rects
    } else {
        &[]
    };
    let screenshots = match adapter_geometry.as_ref().filter(|g| is_conformal_geometry(g)) {
        Some(geom) => save_geometry_dual_paths(
            app,
            raw_cap.as_ref(),
            geom,
            n,
            CaptureAnnotationColor::Blue,
            &cfg,
        ),
        None => save_blue_dual_paths(
            app,
            raw_cap.as_ref(),
            capture_rect,
            capture_items,
            stroke_slice,
            n,
            &cfg,
        ),
    };

    let grounding_lines =
        grounding::format_drag_grounding(root_hwnd, win_rect, &mon, start_pt, end_pt, capture_rect.unwrap_or(bbox));

    let (mut capsule, display_name, cua_base_hint) =
        if let Some((parent, children, cov)) = lca_parent_cov {
            let mut cap = build_capsule_payload(
                n,
                "blue_coalesced_group",
                &win_title,
                &win_class,
                &proc_meta,
                Some(&parent),
                &children,
                &adapter_outputs,
                &grounding_lines,
                Some((&mon, win_rect)),
                Some(&screenshots),
            );
            // Append structured LCA coalescing notice before [/DSB-PICK].
            let lca_note = format!(
                "coalesced_parent_group: role={} children_count={} coverage={:.0}%",
                parent.control_type,
                children.len(),
                cov * 100.0
            );
            if let Some(pos) = cap.text.rfind("[/DSB-PICK]") {
                cap.text.insert_str(pos, &format!("{lca_note}\n"));
            }
            let dn = generate_refined_display_name(&DisplayNameInput {
                proc_meta: &proc_meta,
                win_title: &win_title,
                win_class: &win_class,
                primary_el: Some(&parent),
                elements: &children,
                adapter_outputs: &adapter_outputs,
                text_excerpt: inline_text_excerpt,
                coalesced_parent: Some(&parent),
                fallback_title: &cap.summary.title,
                ..Default::default()
            });
            let hint = cua_bridge::build_cua_target_hint_from_element(
                target_pid,
                root_hwnd.0 as isize,
                &parent,
                Some((center_x, center_y)),
                Some(win_rect),
            );
            (cap, dn, hint)
        } else if elements_for_adapter.len() == 1 {
            let cap = build_capsule_payload(
                n,
                "blue_select",
                &win_title,
                &win_class,
                &proc_meta,
                elements_for_adapter.first(),
                &elements_for_adapter,
                &adapter_outputs,
                &grounding_lines,
                Some((&mon, win_rect)),
                Some(&screenshots),
            );
            let dn = generate_refined_display_name(&DisplayNameInput {
                proc_meta: &proc_meta,
                win_title: &win_title,
                win_class: &win_class,
                primary_el: elements_for_adapter.first(),
                elements: &elements_for_adapter,
                adapter_outputs: &adapter_outputs,
                text_excerpt: inline_text_excerpt,
                fallback_title: &cap.summary.title,
                ..Default::default()
            });
            let hint = cua_bridge::build_cua_target_hint_from_element(
                target_pid,
                root_hwnd.0 as isize,
                &elements_for_adapter[0],
                Some((center_x, center_y)),
                Some(win_rect),
            );
            (cap, dn, hint)
        } else {
            let cap = build_blue_element_group_capsule_with_text(
                n,
                gesture,
                &win_title,
                &win_class,
                &proc_meta,
                &elements_for_adapter,
                &adapter_outputs,
                &grounding_lines,
                Some(&screenshots),
                inline_text_excerpt,
            );
            let dn = generate_refined_display_name(&DisplayNameInput {
                proc_meta: &proc_meta,
                win_title: &win_title,
                win_class: &win_class,
                primary_el: elements_for_adapter.first(),
                elements: &elements_for_adapter,
                adapter_outputs: &adapter_outputs,
                text_excerpt: inline_text_excerpt,
                fallback_title: &cap.summary.title,
                ..Default::default()
            });
            let group_role = if gesture == BlueGestureKind::Lasso {
                "LassoGroup"
            } else {
                "BoxGroup"
            };
            let hint = cua_bridge::build_cua_target_hint_for_region(
                target_pid,
                root_hwnd.0 as isize,
                capture_rect.unwrap_or(bbox),
                Some((center_x, center_y)),
                Some(win_rect),
                group_role,
                &dn,
            );
            (cap, dn, hint)
        };

    let mut meta = serde_json::json!({
        "displayName": display_name,
        "subtitle": capsule.summary.detail,
    });
    if let Some(ref geom) = adapter_geometry {
        meta["geometry"] = serde_json::to_value(geom).unwrap_or(serde_json::Value::Null);
    }
    attach_cua_target_to_capsule(
        &mut capsule,
        cua_base_hint,
        &adapter_outputs,
        mon.dpi_scale as f32,
        &mut meta,
    );

    log::info!(
        "Committed Stroke Pick #{n}: mode={} bbox=({},{},{}x{}) sampled={} screenshot={:?} clean_screenshot={:?}",
        if gesture == BlueGestureKind::Lasso {
            "blue_lasso"
        } else {
            "blue_box"
        },
        bbox.x,
        bbox.y,
        bbox.w,
        bbox.h,
        elements_for_adapter.len(),
        screenshots.annotated,
        screenshots.clean
    );
    inject_capsule_into_bar_with_meta(app, &capsule, Some(&capsule_id), Some(meta));
}

pub(super) struct CanvasNodesCapsuleInput<'a> {
    pub n: usize,
    pub gesture: BlueGestureKind,
    pub pid: u32,
    pub hwnd: isize,
    pub win_rect: ScreenRect,
    pub bbox: ScreenRect,
    pub anchor_pt: (i32, i32),
    pub dpi_scale: f32,
    pub win_title: &'a str,
    pub win_class: &'a str,
    pub proc_meta: &'a process::ProcessMetadata,
    pub canvas: &'a canvas_nodes::CanvasNodesResult,
    pub geometry: &'a CapturedGeometry,
    pub adapter_outputs: &'a [adapters::AdapterOutput],
    pub grounding_lines: &'a [String],
    pub screenshots: &'a DualCapturePaths,
}

fn union_canvas_node_rects(nodes: &[canvas_nodes::CanvasNode], fallback: ScreenRect) -> ScreenRect {
    let Some(first) = nodes.first() else {
        return fallback;
    };
    let mut min_x = first.rect.x;
    let mut min_y = first.rect.y;
    let mut max_r = first.rect.x.saturating_add(first.rect.w.max(0));
    let mut max_b = first.rect.y.saturating_add(first.rect.h.max(0));
    for node in &nodes[1..] {
        min_x = min_x.min(node.rect.x);
        min_y = min_y.min(node.rect.y);
        max_r = max_r.max(node.rect.x.saturating_add(node.rect.w.max(0)));
        max_b = max_b.max(node.rect.y.saturating_add(node.rect.h.max(0)));
    }
    ScreenRect {
        x: min_x,
        y: min_y,
        w: (max_r - min_x).max(1),
        h: (max_b - min_y).max(1),
    }
}

pub(super) fn build_canvas_nodes_capsule(
    input: &CanvasNodesCapsuleInput<'_>,
) -> (CapsulePayload, serde_json::Value) {
    let badge = circled_badge(input.n);
    let count = input.canvas.nodes.len();
    let gesture_tag = match input.gesture {
        BlueGestureKind::Box => "box",
        BlueGestureKind::Lasso => "lasso",
    };
    let gesture_zh = match input.gesture {
        BlueGestureKind::Box => "画布框选",
        BlueGestureKind::Lasso => "画布套索",
    };
    let app_display = if !input.proc_meta.product_name.is_empty() {
        input.proc_meta.product_name.as_str()
    } else if !input.proc_meta.exe_name.is_empty() {
        input.proc_meta.exe_name.as_str()
    } else {
        "Canvas"
    };

    let mut lines = Vec::new();
    lines.push(format!(
        "[DSB-PICK #{} badge={badge} kind=canvas_nodes gesture={gesture_tag} count={count} app=\"{}\"]",
        input.n, input.proc_meta.exe_name
    ));
    lines.push(format!("window_title: {}", input.win_title.trim()));
    lines.push(format!("window_class: {}", input.win_class));
    lines.push(format!(
        "process: pid={} exe=\"{}\" framework=\"{}\"",
        input.proc_meta.pid, input.proc_meta.exe_path, input.proc_meta.framework_guess
    ));
    lines.extend(input.grounding_lines.iter().cloned());
    lines.extend(input.canvas.summary_lines.iter().cloned());
    for out in input.adapter_outputs {
        lines.push(format!("adapter[{}]:", out.adapter));
        for detail in &out.lines {
            lines.push(format!("  {detail}"));
        }
        for p in out.paths.iter().take(8) {
            if let Some(meta) = inspect_path_metadata(Path::new(p), 600) {
                append_fs_meta_lines(&mut lines, &meta);
            }
        }
    }
    push_blue_dual_screenshot_lines(&mut lines, input.screenshots);
    lines.push("[/DSB-PICK]".to_string());

    let display_name = input.canvas.display_name.clone();
    let subtitle = format!("{app_display} · {gesture_zh}");
    let body = if !input.canvas.flow_summary.trim().is_empty() {
        truncate_chars(&input.canvas.flow_summary, 140)
    } else {
        display_name.clone()
    };

    let mut capsule = CapsulePayload {
        summary: CapsuleQuoteSummary {
            label: badge.clone(),
            title: format!("{badge} {display_name}"),
            detail: subtitle.clone(),
            body,
        },
        text: lines.join("\n"),
    };

    let mut meta = serde_json::json!({
        "displayName": display_name,
        "subtitle": subtitle,
        "geometry": serde_json::to_value(input.geometry).unwrap_or(serde_json::Value::Null),
    });
    let target_rect = union_canvas_node_rects(&input.canvas.nodes, input.bbox);
    let base_hint = cua_bridge::build_cua_target_hint_for_region(
        input.pid,
        input.hwnd,
        target_rect,
        Some(input.anchor_pt),
        Some(input.win_rect),
        "CanvasNodes",
        &input.canvas.display_name,
    );
    attach_cua_target_to_capsule(
        &mut capsule,
        base_hint,
        input.adapter_outputs,
        input.dpi_scale,
        &mut meta,
    );

    (capsule, meta)
}

pub(super) struct VisioSelectionCapsuleInput<'a> {
    pub n: usize,
    pub kind: &'a str,
    pub gesture_tag: &'a str,
    pub gesture_zh: &'a str,
    pub pid: u32,
    pub hwnd: isize,
    pub win_rect: ScreenRect,
    pub anchor_pt: (i32, i32),
    pub dpi_scale: f32,
    pub win_title: &'a str,
    pub win_class: &'a str,
    pub proc_meta: &'a process::ProcessMetadata,
    pub selection: &'a adapters::visio_com::VisioSelectionResult,
    pub grounding_lines: &'a [String],
    pub screenshots: &'a DualCapturePaths,
}

pub(super) fn build_visio_selection_capsule(
    input: &VisioSelectionCapsuleInput<'_>,
) -> (CapsulePayload, serde_json::Value) {
    let badge = circled_badge(input.n);
    let sel = input.selection;
    let node_count = sel.selected_nodes.len();
    let app_display = if !input.proc_meta.product_name.is_empty() {
        input.proc_meta.product_name.as_str()
    } else {
        "Microsoft Visio"
    };

    let mut lines = Vec::new();
    lines.push(format!(
        "[DSB-PICK #{} badge={badge} kind={} gesture={} count={} app=\"{}\"]",
        input.n,
        input.kind,
        input.gesture_tag,
        node_count.max(sel.selected_connectors.len()).max(1),
        input.proc_meta.exe_name
    ));
    lines.push(format!("window_title: {}", input.win_title.trim()));
    lines.push(format!("window_class: {}", input.win_class));
    lines.push(format!(
        "process: pid={} exe=\"{}\" framework=\"{}\"",
        input.proc_meta.pid, input.proc_meta.exe_path, input.proc_meta.framework_guess
    ));
    lines.extend(input.grounding_lines.iter().cloned());
    lines.push("adapter[visio]:".to_string());
    for l in &sel.lines {
        lines.push(format!("  {l}"));
    }
    for p in sel.paths.iter().take(6) {
        if let Some(meta) = inspect_path_metadata(Path::new(p), 600) {
            append_fs_meta_lines(&mut lines, &meta);
        }
    }
    push_blue_dual_screenshot_lines(&mut lines, input.screenshots);
    lines.push("[/DSB-PICK]".to_string());

    let display_name = sel.display_name.clone();
    let subtitle = format!("{app_display} · {}", input.gesture_zh);
    let body = if let Some(chain) = sel.flow_chains.first() {
        truncate_chars(chain, 140)
    } else if !sel.selected_nodes.is_empty() {
        let joined = sel
            .selected_nodes
            .iter()
            .take(4)
            .map(|n| n.short_label(18))
            .collect::<Vec<_>>()
            .join(" → ");
        truncate_chars(&joined, 140)
    } else {
        display_name.clone()
    };

    let mut capsule = CapsulePayload {
        summary: CapsuleQuoteSummary {
            label: badge.clone(),
            title: format!("{badge} {display_name}"),
            detail: subtitle.clone(),
            body,
        },
        text: lines.join("\n"),
    };
    let mut meta = serde_json::json!({
        "displayName": display_name,
        "subtitle": subtitle,
        "geometry": serde_json::to_value(&sel.geometry).unwrap_or(serde_json::Value::Null),
    });
    let base_hint = cua_bridge::build_cua_target_hint_for_region(
        input.pid,
        input.hwnd,
        sel.bounding_rect,
        Some(input.anchor_pt),
        Some(input.win_rect),
        if node_count > 1 {
            "VisioFlowGroup"
        } else {
            "VisioShape"
        },
        &sel.display_name,
    );
    attach_cua_target_to_capsule(&mut capsule, base_hint, &[], input.dpi_scale, &mut meta);
    (capsule, meta)
}

/// Converts detected black-box canvas visual nodes into lightweight `UiaElementInfo` descriptors
/// so deep adapters (e.g. `browser::web_source_locate`, `terminal`, `ide`) receive OCR text and
/// bounding boxes without touching UIAutomation.
pub(super) fn build_canvas_node_uia_elements(
    nodes: &[canvas_nodes::CanvasNode],
) -> Vec<UiaElementInfo> {
    nodes
        .iter()
        .map(|node| {
            let trimmed = node.text.trim().to_string();
            UiaElementInfo {
                name: trimmed.clone(),
                control_type: "CanvasNode".to_string(),
                text_snippet: trimmed,
                rect: node.rect,
                ..UiaElementInfo::default()
            }
        })
        .collect()
}

/// Builds the `AdapterContext` for a `BlueSelectionSemantics::PureTextStream { excerpt }` pick:
/// - Ensures `primary_element.text_snippet` carries `excerpt` whenever `container_info.text_snippet`
///   is empty (or synthesizes a `Text` primary element if `container_info` is absent), so
///   `terminal::run` detects error stacktraces (`Terminal·报错堆栈`) and `ide::run` can use the
///   selected code excerpt for duplicate-filename disambiguation even without UIA Document access.
/// - Preserves full `sampled` elements (or `[primary_element]` when `sampled` is empty).
#[allow(clippy::too_many_arguments)]
pub(super) fn build_pure_text_stream_adapter_context(
    hwnd: isize,
    win_title: &str,
    win_class: &str,
    proc_meta: &process::ProcessMetadata,
    container_info: Option<UiaElementInfo>,
    sampled: &[UiaElementInfo],
    excerpt: &str,
    text_bbox: ScreenRect,
    gesture: PickGestureKind,
    tap_point: (i32, i32),
    broker: std::sync::Arc<crate::broker::BrokerClient>,
) -> (AdapterContext, Option<UiaElementInfo>, Vec<UiaElementInfo>) {
    let trimmed_excerpt = excerpt.trim();
    let primary_element = match container_info.or_else(|| sampled.first().cloned()) {
        Some(mut ci) => {
            if ci.text_snippet.trim().is_empty() && !trimmed_excerpt.is_empty() {
                ci.text_snippet = excerpt.to_string();
            }
            Some(ci)
        }
        None if !trimmed_excerpt.is_empty() => Some(UiaElementInfo {
            control_type: "Text".to_string(),
            text_snippet: excerpt.to_string(),
            rect: text_bbox,
            ..UiaElementInfo::default()
        }),
        None => None,
    };

    let mut elements = if sampled.is_empty() {
        primary_element.clone().into_iter().collect::<Vec<_>>()
    } else {
        sampled.to_vec()
    };
    if !trimmed_excerpt.is_empty() && elements.iter().all(|e| e.text_snippet.trim().is_empty()) {
        if let Some(first) = elements.first_mut() {
            first.text_snippet = excerpt.to_string();
        }
    }

    let ctx = AdapterContext {
        hwnd,
        window_title: win_title.to_string(),
        window_class: win_class.to_string(),
        proc_meta: proc_meta.clone(),
        primary_element: primary_element.clone(),
        elements: elements.clone(),
        selection_bbox: Some(text_bbox),
        gesture,
        is_red_doodle: false,
        tap_point: Some(tap_point),
        broker,
    };
    (ctx, primary_element, elements)
}

/// Builds the `AdapterContext` for Box / Lasso `SingleElement`, `CoalescedToParent`, and
/// `StructuredGroup` branches, forwarding the full `elements` list and any inline text excerpt.
#[allow(clippy::too_many_arguments)]
pub(super) fn build_blue_group_adapter_context(
    hwnd: isize,
    win_title: &str,
    win_class: &str,
    proc_meta: &process::ProcessMetadata,
    mut primary_element: Option<UiaElementInfo>,
    elements: &[UiaElementInfo],
    inline_text_excerpt: Option<&str>,
    selection_bbox: ScreenRect,
    gesture: PickGestureKind,
    tap_point: (i32, i32),
    broker: std::sync::Arc<crate::broker::BrokerClient>,
) -> AdapterContext {
    let cleaned_inline = inline_text_excerpt.map(str::trim).filter(|s| !s.is_empty());
    if let (Some(ref mut primary), Some(excerpt)) = (&mut primary_element, cleaned_inline) {
        if primary.text_snippet.trim().is_empty() {
            primary.text_snippet = excerpt.to_string();
        }
    }
    AdapterContext {
        hwnd,
        window_title: win_title.to_string(),
        window_class: win_class.to_string(),
        proc_meta: proc_meta.clone(),
        primary_element,
        elements: elements.to_vec(),
        selection_bbox: Some(selection_bbox),
        gesture,
        is_red_doodle: false,
        tap_point: Some(tap_point),
        broker,
    }
}

pub(super) struct AutoCadSelectionCapsuleInput<'a> {
    pub n: usize,
    pub kind: &'a str,
    pub gesture_tag: &'a str,
    pub gesture_zh: &'a str,
    pub pid: u32,
    pub hwnd: isize,
    pub win_rect: ScreenRect,
    pub anchor_pt: (i32, i32),
    pub dpi_scale: f32,
    pub win_title: &'a str,
    pub win_class: &'a str,
    pub proc_meta: &'a process::ProcessMetadata,
    pub selection: &'a adapters::autocad_com::AutoCadSelectionResult,
    pub grounding_lines: &'a [String],
    pub screenshots: &'a DualCapturePaths,
}

pub(super) fn build_autocad_selection_capsule(
    input: &AutoCadSelectionCapsuleInput<'_>,
) -> (CapsulePayload, serde_json::Value) {
    let badge = circled_badge(input.n);
    let sel = input.selection;
    let entity_count = sel.selected_entities.len();
    let app_display = if !input.proc_meta.product_name.is_empty() {
        input.proc_meta.product_name.as_str()
    } else {
        "AutoCAD"
    };

    let mut lines = Vec::new();
    lines.push(format!(
        "[DSB-PICK #{} badge={badge} kind={} gesture={} count={} app=\"{}\"]",
        input.n,
        input.kind,
        input.gesture_tag,
        entity_count.max(1),
        input.proc_meta.exe_name
    ));
    lines.push(format!("window_title: {}", input.win_title.trim()));
    lines.push(format!("window_class: {}", input.win_class));
    lines.push(format!(
        "process: pid={} exe=\"{}\" framework=\"{}\"",
        input.proc_meta.pid, input.proc_meta.exe_path, input.proc_meta.framework_guess
    ));
    lines.extend(input.grounding_lines.iter().cloned());
    lines.push("adapter[autocad]:".to_string());
    for l in &sel.lines {
        lines.push(format!("  {l}"));
    }
    for p in sel.paths.iter().take(6) {
        if let Some(meta) = inspect_path_metadata(Path::new(p), 600) {
            append_fs_meta_lines(&mut lines, &meta);
        }
    }
    push_blue_dual_screenshot_lines(&mut lines, input.screenshots);
    lines.push("[/DSB-PICK]".to_string());

    let display_name = sel.display_name.clone();
    let subtitle = format!("{app_display} · {}", input.gesture_zh);
    let body = if !sel.selected_entities.is_empty() {
        let joined = sel
            .selected_entities
            .iter()
            .take(4)
            .map(|e| e.display_name.as_str())
            .collect::<Vec<_>>()
            .join("、");
        truncate_chars(&joined, 140)
    } else {
        display_name.clone()
    };

    let mut capsule = CapsulePayload {
        summary: CapsuleQuoteSummary {
            label: badge.clone(),
            title: format!("{badge} {display_name}"),
            detail: subtitle.clone(),
            body,
        },
        text: lines.join("\n"),
    };
    let mut meta = serde_json::json!({
        "displayName": display_name,
        "subtitle": subtitle,
        "geometry": serde_json::to_value(&sel.geometry).unwrap_or(serde_json::Value::Null),
    });
    let base_hint = cua_bridge::build_cua_target_hint_for_region(
        input.pid,
        input.hwnd,
        sel.bounding_rect,
        Some(input.anchor_pt),
        Some(input.win_rect),
        if entity_count > 1 {
            "AutoCadMultiEntity"
        } else {
            "AutoCadEntity"
        },
        &sel.display_name,
    );
    attach_cua_target_to_capsule(&mut capsule, base_hint, &[], input.dpi_scale, &mut meta);
    (capsule, meta)
}

pub(super) struct PdfRegionCapsuleInput<'a> {
    pub n: usize,
    pub gesture: BlueGestureKind,
    pub pid: u32,
    pub hwnd: isize,
    pub win_rect: ScreenRect,
    pub anchor_pt: (i32, i32),
    pub dpi_scale: f32,
    pub win_title: &'a str,
    pub win_class: &'a str,
    pub proc_meta: &'a process::ProcessMetadata,
    pub pdf: &'a adapters::pdf::PdfRegionFallbackResult,
    pub grounding_lines: &'a [String],
    pub screenshots: &'a DualCapturePaths,
}

pub(super) fn build_pdf_region_capsule(
    input: &PdfRegionCapsuleInput<'_>,
) -> (CapsulePayload, serde_json::Value) {
    let badge = circled_badge(input.n);
    let pdf = input.pdf;
    let gesture_tag = input.gesture.as_str();
    let gesture_zh = match input.gesture {
        BlueGestureKind::Box => "PDF 框选 OCR",
        BlueGestureKind::Lasso => "PDF 套索 OCR",
    };

    let mut lines = Vec::new();
    lines.push(format!(
        "[DSB-PICK #{} badge={badge} kind=pdf_region_ocr gesture={gesture_tag} ocr_status={} app=\"{}\"]",
        input.n,
        pdf.ocr_status.as_str(),
        input.proc_meta.exe_name
    ));
    lines.push(format!("window_title: {}", input.win_title.trim()));
    lines.push(format!("window_class: {}", input.win_class));
    lines.push(format!(
        "process: pid={} exe=\"{}\" framework=\"{}\"",
        input.proc_meta.pid, input.proc_meta.exe_path, input.proc_meta.framework_guess
    ));
    lines.extend(input.grounding_lines.iter().cloned());
    if !pdf.text.trim().is_empty() {
        lines.push("selected_text:".to_string());
        lines.push(truncate_chars(&super::redaction::redact_sensitive_text(pdf.text.trim()), 6000));
    }
    lines.push(format!("adapter[{}]:", pdf.adapter_output.adapter));
    for detail in &pdf.adapter_output.lines {
        lines.push(format!("  {detail}"));
    }
    for p in pdf.adapter_output.paths.iter().take(6) {
        if let Some(meta) = inspect_path_metadata(Path::new(p), 600) {
            append_fs_meta_lines(&mut lines, &meta);
        }
    }
    push_blue_dual_screenshot_lines(&mut lines, input.screenshots);
    lines.push("[/DSB-PICK]".to_string());

    let display_name = pdf.display_name.clone();
    let subtitle = format!("{} · {gesture_zh}", pdf.reader.display_label());
    let body = if !pdf.text.trim().is_empty() {
        let preview = pdf
            .text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        truncate_chars(&preview, 140)
    } else {
        display_name.clone()
    };

    let mut capsule = CapsulePayload {
        summary: CapsuleQuoteSummary {
            label: badge.clone(),
            title: format!("{badge} {display_name}"),
            detail: subtitle.clone(),
            body,
        },
        text: lines.join("\n"),
    };
    let mut meta = serde_json::json!({
        "displayName": display_name,
        "subtitle": subtitle,
        "geometry": serde_json::to_value(&pdf.geometry).unwrap_or(serde_json::Value::Null),
    });
    let base_hint = cua_bridge::build_cua_target_hint_for_region(
        input.pid,
        input.hwnd,
        pdf.region_rect,
        Some(input.anchor_pt),
        Some(input.win_rect),
        "PdfRegion",
        &pdf.display_name,
    );
    attach_cua_target_to_capsule(
        &mut capsule,
        base_hint,
        std::slice::from_ref(&pdf.adapter_output),
        input.dpi_scale,
        &mut meta,
    );
    (capsule, meta)
}

/// Strips anonymous pure-layout wrapper divs/panes and merges reading-flow text spans,
/// natural paragraphs, and whole image cards using monitor-scaled `dip` thresholds.
pub(super) fn normalize_blue_native_elements(
    raw_sampled: &[UiaElementInfo],
    dpi_scale: f64,
) -> Vec<UiaElementInfo> {
    let stripped = uia_logic::strip_anonymous_layout_wrappers(raw_sampled);
    uia_logic::merge_reading_flow_atoms(stripped, dpi_scale)
}

/// Merges native UIA elements with cached OmniParser/StaticVisual blind-spot detections via
/// `fusion::fuse_uia_and_visual_candidates_with_dpi` (UIA-first, `IoU < 0.30` visual
/// supplementation, `>= 14×14dip` anti-speckle guard across DPI scales, semantic label borrowing
/// without shifting native rects, and deterministic reading order).
pub(super) fn fuse_blue_selection_with_visual_cache(
    native_elements: Vec<UiaElementInfo>,
    visual_entries: Vec<hitmap::HitMapEntry>,
    dpi_scale: f64,
) -> Vec<UiaElementInfo> {
    if native_elements.is_empty() && visual_entries.is_empty() {
        return Vec::new();
    }
    let native_cands: Vec<fusion::FusionCandidate> = native_elements
        .iter()
        .enumerate()
        .map(|(idx, el)| fusion::FusionCandidate {
            rect: el.rect,
            role: el.control_type.clone(),
            label: el.name.clone(),
            description: el.help_text.clone(),
            default_action: el.legacy_default_action.clone(),
            source: fusion::CandidateSource::Native,
            confidence: 1.0,
            native_index: Some(idx),
            som_id: 0,
        })
        .collect();
    let visual_cands: Vec<fusion::FusionCandidate> = visual_entries
        .into_iter()
        .map(|e| {
            let conf = match e.source {
                hitmap::HitMapSource::ExternalBoxProvider => 0.90,
                hitmap::HitMapSource::StaticVisual => 0.60,
                hitmap::HitMapSource::MsaaSnapshot => 0.95,
            };
            fusion::FusionCandidate {
                rect: e.rect,
                role: if e.role.trim().is_empty() {
                    "Button".to_string()
                } else {
                    e.role
                },
                label: e.label,
                description: e.description,
                default_action: e.default_action,
                source: fusion::CandidateSource::VisualSupplement,
                confidence: conf,
                native_index: None,
                som_id: 0,
            }
        })
        .collect();

    let fused =
        fusion::fuse_uia_and_visual_candidates_with_dpi(&native_cands, &visual_cands, dpi_scale);
    let mut out = Vec::with_capacity(fused.len());
    for cand in fused {
        if let Some(orig_idx) = cand.native_index {
            if let Some(orig) = native_elements.get(orig_idx) {
                let mut el = orig.clone();
                if el.name.trim().is_empty() && !cand.label.trim().is_empty() {
                    el.name = cand.label;
                }
                if el.help_text.trim().is_empty() && !cand.description.trim().is_empty() {
                    el.help_text = cand.description;
                }
                out.push(el);
                continue;
            }
        }
        out.push(UiaElementInfo {
            name: cand.label,
            control_type: cand.role,
            help_text: cand.description,
            rect: cand.rect,
            legacy_default_action: cand.default_action,
            ..UiaElementInfo::default()
        });
    }
    out
}

pub(super) fn coalesce_inline_text_runs(mut elements: Vec<UiaElementInfo>) -> Vec<UiaElementInfo> {
    if elements.len() <= 1 {
        return elements;
    }

    // Sort in natural reading order (same visual line left-to-right, then top-to-bottom)
    // so adjacent streaming text fragments are contiguous before merging.
    elements.sort_by(|a, b| {
        let a_cy = a.rect.y + a.rect.h / 2;
        let b_cy = b.rect.y + b.rect.h / 2;
        let line_tol = (a.rect.h.min(b.rect.h).max(12) / 2).clamp(6, 14);
        if (a_cy - b_cy).abs() <= line_tol {
            a.rect.x.cmp(&b.rect.x)
        } else {
            a.rect.y.cmp(&b.rect.y)
        }
    });

    fn is_mergeable_text(el: &UiaElementInfo) -> bool {
        el.control_type == "Text"
            && el.automation_id.trim().is_empty()
            && !el.name.trim().is_empty()
    }

    fn needs_space_between(prev: &str, next: &str, gap_px: i32) -> bool {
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
                '）' | ')' | '，' | '。' | '！' | '？' | '、' | '：' | '；' | '」' | '』' | '】' | ']' | ',' | '.' | '!' | '?' | ':' | ';'
            )
        {
            return false;
        }
        // Inline code pills / spaced runs have >=3px visual gap; also keep space between two ASCII word tokens.
        gap_px >= 3 || (last_ch.is_ascii_alphanumeric() && first_ch.is_ascii_alphanumeric())
    }

    let mut merged: Vec<UiaElementInfo> = Vec::with_capacity(elements.len());
    for el in elements {
        if let Some(prev) = merged.last_mut() {
            if is_mergeable_text(prev) && is_mergeable_text(&el) {
                let prev_cy = prev.rect.y + prev.rect.h / 2;
                let cur_cy = el.rect.y + el.rect.h / 2;
                let max_h = prev.rect.h.max(el.rect.h).max(16);
                let same_line =
                    (prev.rect.y - el.rect.y).abs() <= 8 && (prev_cy - cur_cy).abs() <= max_h / 2;
                let gap = el.rect.x - (prev.rect.x + prev.rect.w);
                if same_line && (-6..=20).contains(&gap) {
                    if needs_space_between(&prev.name, &el.name, gap) {
                        prev.name.push(' ');
                    }
                    prev.name.push_str(&el.name);
                    let min_x = prev.rect.x.min(el.rect.x);
                    let min_y = prev.rect.y.min(el.rect.y);
                    let max_r = (prev.rect.x + prev.rect.w).max(el.rect.x + el.rect.w);
                    let max_b = (prev.rect.y + prev.rect.h).max(el.rect.y + el.rect.h);
                    prev.rect = ScreenRect {
                        x: min_x,
                        y: min_y,
                        w: (max_r - min_x).max(0),
                        h: (max_b - min_y).max(0),
                    };
                    if !el.text_snippet.is_empty() && prev.text_snippet != prev.name {
                        prev.text_snippet = prev.name.clone();
                    }
                    continue;
                }
            }
        }
        merged.push(el);
    }
    merged
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(super) fn build_blue_element_group_capsule(
    n: usize,
    gesture: BlueGestureKind,
    win_title: &str,
    win_class: &str,
    proc_meta: &process::ProcessMetadata,
    elements: &[UiaElementInfo],
    adapter_outputs: &[adapters::AdapterOutput],
    grounding_lines: &[String],
    screenshots: Option<&DualCapturePaths>,
) -> CapsulePayload {
    build_blue_element_group_capsule_with_text(
        n,
        gesture,
        win_title,
        win_class,
        proc_meta,
        elements,
        adapter_outputs,
        grounding_lines,
        screenshots,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn build_blue_element_group_capsule_with_text(
    n: usize,
    gesture: BlueGestureKind,
    win_title: &str,
    win_class: &str,
    proc_meta: &process::ProcessMetadata,
    elements: &[UiaElementInfo],
    adapter_outputs: &[adapters::AdapterOutput],
    grounding_lines: &[String],
    screenshots: Option<&DualCapturePaths>,
    inline_text_excerpt: Option<&str>,
) -> CapsulePayload {
    let badge = circled_badge(n);
    let count = elements.len();
    let gesture_tag = match gesture {
        BlueGestureKind::Box => "box",
        BlueGestureKind::Lasso => "lasso",
    };
    let gesture_zh = match gesture {
        BlueGestureKind::Box => "蓝线框选",
        BlueGestureKind::Lasso => "蓝线圈选",
    };
    let app_display = if !proc_meta.product_name.is_empty() {
        proc_meta.product_name.as_str()
    } else if !proc_meta.exe_name.is_empty() {
        proc_meta.exe_name.as_str()
    } else {
        "App"
    };

    let preview_names: Vec<String> = elements
        .iter()
        .take(4)
        .map(|e| {
            if !e.name.is_empty() {
                truncate_chars(&e.name, 16)
            } else if !e.value.is_empty() && e.value != "[PASSWORD_REDACTED]" {
                truncate_chars(&e.value, 16)
            } else {
                e.control_type.clone()
            }
        })
        .collect();
    let body_preview = if count > 4 {
        format!("{} 等 {} 项前景元素", preview_names.join("、"), count)
    } else {
        preview_names.join("、")
    };

    let mut lines = Vec::new();
    lines.push(format!(
        "[DSB-PICK #{n} badge={badge} kind=element_group gesture={gesture_tag} count={count} app=\"{}\"]",
        proc_meta.exe_name
    ));
    lines.push(format!("window_title: {}", win_title.trim()));
    lines.push(format!("window_class: {win_class}"));
    lines.push(format!(
        "process: pid={} exe=\"{}\" framework=\"{}\"",
        proc_meta.pid, proc_meta.exe_path, proc_meta.framework_guess
    ));
    lines.extend(grounding_lines.iter().cloned());
    lines.push(format!("element_group ({count} foreground items):"));
    for (idx, el) in elements.iter().enumerate() {
        let mut desc = format!(
            "  [{}] type={} rect=({},{},{}x{})",
            idx + 1,
            el.control_type,
            el.rect.x,
            el.rect.y,
            el.rect.w,
            el.rect.h
        );
        if !el.name.is_empty() {
            desc.push_str(&format!(" name=\"{}\"", truncate_chars(&el.name, 80)));
        }
        if !el.value.is_empty() && el.value != "[PASSWORD_REDACTED]" && el.value != el.name {
            desc.push_str(&format!(" value=\"{}\"", truncate_chars(&el.value, 80)));
        }
        if !el.automation_id.is_empty() {
            desc.push_str(&format!(" id=\"{}\"", el.automation_id));
        }
        lines.push(desc);
    }
    if elements.len() >= 2 {
        let som_shown = elements.len().min(24);
        lines.push(format!(
            "som_index_legend: 截图蓝框内已自动标注青色角标 1..{som_shown}，与下方 [1]..[{som_shown}] / [ref=e1]..[ref=e{som_shown}] 一一对应"
        ));
        let tree_lines = super::tree_snapshot::build_compact_tree_with_som_indices(elements, 24);
        if !tree_lines.is_empty() {
            lines.push("ui_tree_snapshot:".to_string());
            lines.extend(tree_lines);
        }
    }
    if let Some(txt) = inline_text_excerpt.map(str::trim).filter(|s| !s.is_empty()) {
        lines.push("box_text_excerpt:".to_string());
        lines.push(truncate_chars(&super::redaction::redact_sensitive_text(txt), 2400));
    }

    for out in adapter_outputs {
        for detail in &out.lines {
            lines.push(detail.clone());
        }
        for p in out.paths.iter().take(12) {
            if let Some(meta) = inspect_path_metadata(Path::new(p), 600) {
                append_fs_meta_lines(&mut lines, &meta);
            }
        }
    }
    if let Some(shots) = screenshots {
        push_blue_dual_screenshot_lines(&mut lines, shots);
    }
    lines.push("[/DSB-PICK]".to_string());

    CapsulePayload {
        summary: CapsuleQuoteSummary {
            label: badge.clone(),
            title: format!("{badge} 元素组 ({count}项)"),
            detail: format!("{app_display} · {gesture_zh}"),
            body: body_preview,
        },
        text: lines.join("\n"),
    }
}

pub(super) fn is_wps_exe(exe_name: &str) -> bool {
    matches!(exe_name, "wps.exe" | "wpsoffice.exe" | "et.exe" | "wpp.exe")
}

pub(super) fn office_app_display_name(exe_name: &str, kind: OfficeAppKind) -> &'static str {
    let is_wps = is_wps_exe(exe_name);
    match (is_wps, kind) {
        (true, OfficeAppKind::Word) => "WPS 文字",
        (true, OfficeAppKind::Excel) => "WPS 表格",
        (true, OfficeAppKind::PowerPoint) => "WPS 演示",
        (false, OfficeAppKind::Word) => "Word",
        (false, OfficeAppKind::Excel) => "Excel",
        (false, OfficeAppKind::PowerPoint) => "PowerPoint",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_el(ct: &str, name: &str, rect: ScreenRect) -> UiaElementInfo {
        UiaElementInfo {
            name: name.to_string(),
            control_type: ct.to_string(),
            rect,
            ..UiaElementInfo::default()
        }
    }

    #[test]
    fn classify_blue_gesture_box_and_lasso_contracts() {
        assert_eq!(classify_blue_gesture(&[(0, 0), (100, 100)]), BlueGestureKind::Box);
        assert_eq!(
            classify_blue_gesture(&[(0, 0), (10, 10), (20, 15)]),
            BlueGestureKind::Box
        );
        assert_eq!(
            classify_blue_gesture(&[(0, 0), (50, 50), (100, 100)]),
            BlueGestureKind::Box
        );

        // Closed loop returning near start (chord < 24)
        assert_eq!(
            classify_blue_gesture(&[(0, 0), (80, 0), (80, 80), (0, 80), (5, 5)]),
            BlueGestureKind::Lasso
        );
        // Overshoot > 26px beyond start/end bounding range
        assert_eq!(
            classify_blue_gesture(&[(0, 0), (160, 0), (100, 100)]),
            BlueGestureKind::Lasso
        );
        // High perpendicular bow (max_perp_dev > 34 and ratio > 0.24)
        assert_eq!(
            classify_blue_gesture(&[(0, 0), (100, 0), (100, 100)]),
            BlueGestureKind::Lasso
        );
    }

    #[test]
    fn geometry_predicates_characterization() {
        let square = [(0, 0), (100, 0), (100, 100), (0, 100)];
        assert!(point_in_polygon((50, 50), &square));
        assert!(!point_in_polygon((120, 50), &square));
        assert!(!point_in_polygon((50, 50), &[(0, 0), (100, 100)]));

        let a = ScreenRect { x: 10, y: 10, w: 40, h: 40 };
        let b = ScreenRect { x: 30, y: 30, w: 40, h: 40 };
        let c = ScreenRect { x: 50, y: 10, w: 20, h: 20 };
        assert!(rects_intersect(a, b));
        assert!(!rects_intersect(a, c));

        assert!(segment_intersects_rect((0, 25), (60, 25), a));
        assert!(!segment_intersects_rect((0, 0), (5, 5), a));
        assert!(polyline_touches_or_encloses_rect(&square, a));
        assert!(!polyline_touches_or_encloses_rect(
            &square,
            ScreenRect { x: 200, y: 200, w: 20, h: 20 }
        ));
        assert!(!polyline_touches_or_encloses_rect(&[], a));
        assert!(!polyline_touches_or_encloses_rect(
            &square,
            ScreenRect { x: 10, y: 10, w: 0, h: 10 }
        ));

        assert_eq!(point_distance_to_rect((20, 20), a), 0);
        assert_eq!(point_distance_to_rect((0, 20), a), 10);
        assert_eq!(point_distance_to_rect((53, 54), a), 5);
    }

    #[test]
    fn foreground_filtering_text_coalescing_and_early_exit_contracts() {
        let win_rect = ScreenRect { x: 0, y: 0, w: 1000, h: 800 };
        let desktop_icon = make_el(
            "ListItem",
            "README.md",
            ScreenRect { x: 20, y: 20, w: 64, h: 64 },
        );
        let desktop_pane = make_el(
            "Pane",
            "FolderView",
            ScreenRect { x: 0, y: 0, w: 1000, h: 800 },
        );
        assert!(is_strict_foreground_for_blue(&desktop_icon, win_rect, "Progman"));
        assert!(!is_strict_foreground_for_blue(&desktop_pane, win_rect, "Progman"));

        let small_btn = make_el(
            "Button",
            "Save",
            ScreenRect { x: 40, y: 40, w: 80, h: 32 },
        );
        let huge_pane = make_el(
            "Pane",
            "Canvas",
            ScreenRect { x: 10, y: 10, w: 900, h: 700 },
        );
        assert!(is_strict_foreground_for_blue(&small_btn, win_rect, "Chrome_WidgetWin_1"));
        assert!(!is_strict_foreground_for_blue(&huge_pane, win_rect, "Chrome_WidgetWin_1"));

        let runs = vec![
            make_el("Text", "Hello", ScreenRect { x: 10, y: 10, w: 30, h: 18 }),
            make_el("Text", "World", ScreenRect { x: 42, y: 10, w: 34, h: 18 }),
            make_el("Button", "OK", ScreenRect { x: 80, y: 10, w: 40, h: 24 }),
        ];
        let coalesced = coalesce_inline_text_runs(runs);
        assert_eq!(coalesced.len(), 2);
        assert_eq!(coalesced[0].name, "Hello World");
        assert_eq!(coalesced[0].rect.w, 66);
        assert_eq!(coalesced[1].control_type, "Button");

        assert!(is_wps_exe("wps.exe"));
        assert!(!is_wps_exe("winword.exe"));
        assert_eq!(office_app_display_name("et.exe", OfficeAppKind::Excel), "WPS 表格");
        assert_eq!(office_app_display_name("excel.exe", OfficeAppKind::Excel), "Excel");

        // Early exits in try_extract_blue_text_range (zero UIA calls)
        let bbox = ScreenRect { x: 0, y: 0, w: 100, h: 100 };
        assert!(try_extract_blue_text_range(&[(0, 0)], bbox, HWND::default(), 0, "Win").is_none());
        assert!(
            try_extract_blue_text_range(&[(0, 0), (100, 0)], bbox, HWND::default(), 0, "Progman")
                .is_none()
        );
        assert!(
            try_extract_blue_text_range(&[(0, 0), (10, 0)], bbox, HWND::default(), 0, "Win")
                .is_none()
        );
        assert!(try_extract_blue_text_range(
            &[(0, 0), (80, 0), (80, 80), (0, 80), (20, 0)],
            bbox,
            HWND::default(),
            0,
            "Win"
        )
        .is_none());
    }

    #[test]
    fn rs03_per_point_and_text_range_r1_uia_forbidden_guards() {
        let sw_pid = 9001u32;
        let ok_pid = 1001u32;
        let is_sw = |pid: u32| pid == sw_pid;

        // Per-point foreground sampling blocks SolidWorks even when expected_pid == 0 or desktop class
        assert!(!should_probe_blue_point_pid(0, ok_pid, "Win", is_sw));
        assert!(!should_probe_blue_point_pid(sw_pid, 0, "Win", is_sw));
        assert!(!should_probe_blue_point_pid(sw_pid, ok_pid, "Progman", is_sw));
        assert!(!should_probe_blue_point_pid(2002, ok_pid, "Win", is_sw));
        assert!(should_probe_blue_point_pid(ok_pid, ok_pid, "Win", is_sw));
        assert!(should_probe_blue_point_pid(ok_pid, 0, "Win", is_sw));
        assert!(should_probe_blue_point_pid(2002, ok_pid, "Progman", is_sw));

        // Blue text sweep blocks if expected_pid OR either endpoint PID is forbidden
        assert!(!should_allow_blue_text_pids(sw_pid, ok_pid, ok_pid, is_sw));
        assert!(!should_allow_blue_text_pids(0, sw_pid, ok_pid, is_sw));
        assert!(!should_allow_blue_text_pids(ok_pid, ok_pid, sw_pid, is_sw));
        assert!(!should_allow_blue_text_pids(0, 0, 0, is_sw));
        assert!(should_allow_blue_text_pids(ok_pid, ok_pid, ok_pid, is_sw));
        assert!(should_allow_blue_text_pids(0, ok_pid, ok_pid, is_sw));
    }

    #[test]
    fn blue_gesture_tracker_keeps_single_source_state_across_box_and_locked_lasso() {
        let mut tracker = BlueGestureTracker::new();
        assert_eq!(tracker.current(), BlueGestureKind::Box);

        // Pure diagonal box drag stays Box through every drag update and final settlement.
        let mut box_pts = vec![(100, 100), (140, 130)];
        assert_eq!(tracker.update(&box_pts), BlueGestureKind::Box);
        box_pts.push((190, 170));
        assert_eq!(tracker.update(&box_pts), BlueGestureKind::Box);
        box_pts.push((260, 220));
        assert_eq!(tracker.update(&box_pts), BlueGestureKind::Box);
        assert_eq!(tracker.finish(&box_pts), BlueGestureKind::Box);

        // Curved mid-drag switches to Lasso and STAYS locked to Lasso even if user later pulls
        // far away so raw `classify_blue_gesture` would revert to Box!
        let mid_lasso = vec![(0, 0), (100, 0), (100, 100)];
        assert_eq!(classify_blue_gesture(&mid_lasso), BlueGestureKind::Lasso);
        assert_eq!(tracker.update(&mid_lasso), BlueGestureKind::Lasso);

        let straightened = vec![(0, 0), (100, 0), (100, 100), (600, 600), (900, 900)];
        assert_eq!(
            classify_blue_gesture(&straightened),
            BlueGestureKind::Box,
            "raw classifier alone would flip back to Box on extended tail"
        );
        assert_eq!(
            tracker.update(&straightened),
            BlueGestureKind::Lasso,
            "backend tracker must stay locked to Lasso during drag"
        );
        assert_eq!(
            tracker.finish(&straightened),
            BlueGestureKind::Lasso,
            "settlement must use the exact same locked Lasso state"
        );

        // After finish(), next drag starts cleanly as Box.
        assert_eq!(tracker.current(), BlueGestureKind::Box);
        assert_eq!(
            tracker.update(&[(10, 10), (50, 50), (120, 120)]),
            BlueGestureKind::Box
        );
    }

    #[test]
    fn box_multi_semantics_separates_pure_text_mixed_controls_and_lasso() {
        let t1 = make_el("Text", "第一行正文", ScreenRect { x: 10, y: 10, w: 120, h: 20 });
        let t2 = make_el("Text", "第二行正文", ScreenRect { x: 10, y: 36, w: 120, h: 20 });
        let btn = make_el("Button", "确认提交", ScreenRect { x: 10, y: 70, w: 90, h: 32 });
        let icon1 = make_el("ListItem", "项目A", ScreenRect { x: 20, y: 20, w: 72, h: 80 });
        let icon2 = make_el("ListItem", "项目B", ScreenRect { x: 110, y: 20, w: 72, h: 80 });

        // 1. Pure text stream in Box -> PureTextStream
        assert_eq!(
            classify_blue_selection_semantics(
                BlueGestureKind::Box,
                &[t1.clone(), t2.clone()],
                Some("第一行正文\n第二行正文")
            ),
            BlueSelectionSemantics::PureTextStream {
                excerpt: "第一行正文\n第二行正文".to_string()
            }
        );

        // 2. Empty sampled elements in Box + valid TextPattern hit -> PureTextStream
        assert_eq!(
            classify_blue_selection_semantics(
                BlueGestureKind::Box,
                &[],
                Some("Notepad paragraph text")
            ),
            BlueSelectionSemantics::PureTextStream {
                excerpt: "Notepad paragraph text".to_string()
            }
        );

        // 3. Mixed Box (Text + Button) -> StructuredGroup + preserved inline text (NEVER hijacked as pure text!)
        assert_eq!(
            classify_blue_selection_semantics(
                BlueGestureKind::Box,
                &[t1.clone(), btn.clone()],
                Some("第一行正文")
            ),
            BlueSelectionSemantics::StructuredGroup {
                inline_text_excerpt: Some("第一行正文".to_string())
            }
        );

        // 4. Multi-control Box (Desktop/Explorer icons) -> StructuredGroup
        assert_eq!(
            classify_blue_selection_semantics(
                BlueGestureKind::Box,
                &[icon1, icon2],
                None
            ),
            BlueSelectionSemantics::StructuredGroup {
                inline_text_excerpt: None
            }
        );

        // 5. Single control Box -> SingleElement
        assert_eq!(
            classify_blue_selection_semantics(BlueGestureKind::Box, &[btn], None),
            BlueSelectionSemantics::SingleElement
        );

        // 6. Lasso over Text elements -> StructuredGroup (never hijacked to PureTextStream)
        assert_eq!(
            classify_blue_selection_semantics(
                BlueGestureKind::Lasso,
                &[t1, t2],
                Some("ignored for lasso")
            ),
            BlueSelectionSemantics::StructuredGroup {
                inline_text_excerpt: Some("第一行正文\n第二行正文".to_string())
            }
        );
    }

    #[test]
    fn coalesce_same_parent_group_positive_and_negative_cases() {
        let win_rect = ScreenRect {
            x: 0,
            y: 0,
            w: 1600,
            h: 1000,
        };
        let mut card_parent = make_el(
            "Group",
            "部署卡片",
            ScreenRect {
                x: 100,
                y: 100,
                w: 400,
                h: 300,
            },
        );
        card_parent.automation_id = "deploy-card".to_string();

        let mk_child = |ct: &str, name: &str, x: i32, y: i32, anc: &str| {
            let mut el = make_el(ct, name, ScreenRect { x, y, w: 120, h: 40 });
            if !anc.is_empty() {
                el.ancestors = vec![anc.to_string()];
            }
            el
        };
        let card_anc = r#"Group(name="部署卡片", id="deploy-card")"#;
        let c1 = mk_child("Text", "标题", 120, 120, card_anc);
        let c2 = mk_child("Text", "状态", 120, 170, card_anc);
        let c3 = mk_child("Button", "重新部署", 120, 230, card_anc);

        // Positive 1: Exact 75% coverage (3 of 4 children), parent area 120_000 / 1_600_000 = 7.5% < 55%
        match coalesce_same_parent_group(&[c1.clone(), c2.clone(), c3.clone()], Some(&card_parent), 4, win_rect) {
            CoalesceOutcome::CoalescedToParent {
                parent,
                children,
                coverage_ratio,
            } => {
                assert_eq!(parent.name, "部署卡片");
                assert_eq!(children.len(), 3);
                assert!((coverage_ratio - 0.75).abs() < 1e-6);
            }
            CoalesceOutcome::KeepSeparate(_) => panic!("expected 75% coverage inside small card to coalesce"),
        }

        // Positive 2: 100% coverage (2 of 2) with empty ancestors (geometric containment inside parent)
        let g1 = mk_child("Text", "单元格A", 120, 120, "");
        let g2 = mk_child("Text", "单元格B", 260, 120, "");
        assert!(matches!(
            coalesce_same_parent_group(&[g1, g2], Some(&card_parent), 2, win_rect),
            CoalesceOutcome::CoalescedToParent { .. }
        ));

        // Negative 1: Coverage < 75% (2 of 4 = 50%, 2 of 3 = 66.7%) -> KeepSeparate
        assert!(matches!(
            coalesce_same_parent_group(&[c1.clone(), c2.clone()], Some(&card_parent), 4, win_rect),
            CoalesceOutcome::KeepSeparate(v) if v.len() == 2
        ));
        assert!(matches!(
            coalesce_same_parent_group(&[c1.clone(), c2.clone()], Some(&card_parent), 3, win_rect),
            CoalesceOutcome::KeepSeparate(v) if v.len() == 2
        ));

        // Negative 2: Parent area >= 55% of window area (880_000 / 1_600_000 == 55%) -> KeepSeparate
        let huge_parent = make_el(
            "Group",
            "整页容器",
            ScreenRect {
                x: 0,
                y: 0,
                w: 1100,
                h: 800,
            },
        );
        let h1 = mk_child("Button", "A", 100, 100, "");
        let h2 = mk_child("Button", "B", 260, 100, "");
        assert!(matches!(
            coalesce_same_parent_group(&[h1, h2], Some(&huge_parent), 2, win_rect),
            CoalesceOutcome::KeepSeparate(v) if v.len() == 2
        ));

        // Negative 3: External sibling outside parent rect included -> KeepSeparate
        let outside_sibling = mk_child(
            "Button",
            "外部按钮",
            700,
            200,
            r#"Group(name="其它卡片", id="other-card")"#,
        );
        assert!(matches!(
            coalesce_same_parent_group(
                &[c1.clone(), c2.clone(), c3.clone(), outside_sibling],
                Some(&card_parent),
                4,
                win_rect
            ),
            CoalesceOutcome::KeepSeparate(v) if v.len() == 4
        ));

        // Negative 4: Same rect overlap but different ancestor container -> KeepSeparate
        let foreign_child = mk_child(
            "Button",
            "异宗按钮",
            120,
            240,
            r#"Group(name="另一个容器", id="other-id")"#,
        );
        assert!(matches!(
            coalesce_same_parent_group(
                &[c1.clone(), c2.clone(), foreign_child],
                Some(&card_parent),
                3,
                win_rect
            ),
            CoalesceOutcome::KeepSeparate(v) if v.len() == 3
        ));

        // Negative 5: Root/Window/Document parent or single element or total_children=0 -> KeepSeparate
        let win_parent = make_el("Window", "Main", ScreenRect { x: 100, y: 100, w: 300, h: 200 });
        assert!(matches!(
            coalesce_same_parent_group(&[c1.clone(), c2.clone()], Some(&win_parent), 2, win_rect),
            CoalesceOutcome::KeepSeparate(_)
        ));
        assert!(matches!(
            coalesce_same_parent_group(std::slice::from_ref(&c1), Some(&card_parent), 1, win_rect),
            CoalesceOutcome::KeepSeparate(_)
        ));
        assert!(matches!(
            coalesce_same_parent_group(&[c1, c2], Some(&card_parent), 0, win_rect),
            CoalesceOutcome::KeepSeparate(_)
        ));
    }

    #[test]
    fn canvas_nodes_fallback_emits_multinode_geometry_display_name_summary_and_cua_target() {
        // Synthesize a 640x240 Figma-like canvas with 3 distinct bordered cards + 1 tiny speckle.
        let (img_w, img_h) = (640u32, 240u32);
        let mut rgba = vec![0u8; (img_w * img_h * 4) as usize];
        for px in rgba.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&[242, 244, 248, 255]);
        }
        let mut draw_card = |x0: u32, y0: u32, w: u32, h: u32| {
            for y in y0..(y0 + h).min(img_h) {
                for x in x0..(x0 + w).min(img_w) {
                    let is_border = x <= x0 + 1 || x + 2 >= x0 + w || y <= y0 + 1 || y + 2 >= y0 + h;
                    let idx = ((y * img_w + x) * 4) as usize;
                    if is_border {
                        rgba[idx..idx + 4].copy_from_slice(&[55, 85, 160, 255]);
                    } else {
                        rgba[idx..idx + 4].copy_from_slice(&[255, 255, 255, 255]);
                    }
                }
            }
        };
        draw_card(40, 60, 140, 100);
        draw_card(240, 60, 140, 100);
        draw_card(440, 60, 140, 100);
        // Sub-24x18dip speckle that must be filtered out
        draw_card(15, 15, 10, 10);

        let region = ScreenRect {
            x: 100,
            y: 200,
            w: 640,
            h: 240,
        };
        let opts = canvas_nodes::CanvasDetectOptions {
            image_origin: Some((region.x, region.y)),
            app_name: Some("Figma"),
            ocr_timeout_ms: 0,
        };
        let res = canvas_nodes::detect_canvas_nodes_in_region_with_options(
            &rgba,
            img_w,
            img_h,
            region,
            &[(110, 210), (730, 430)],
            1.0,
            &opts,
        );
        assert_eq!(res.nodes.len(), 3, "expected 3 visual flowchart cards");
        assert_eq!(res.display_name, "Figma·3个节点");
        let geom = res.geometry.clone().expect("MultiNode geometry expected");
        assert!(matches!(geom, CapturedGeometry::MultiNode { ref nodes } if nodes.len() == 3));

        let proc_meta = process::ProcessMetadata {
            pid: 9100,
            exe_name: "chrome.exe".into(),
            product_name: "Google Chrome".into(),
            framework_guess: "Chromium".into(),
            ..Default::default()
        };
        let shots = DualCapturePaths {
            annotated: Some(r"C:\tmp\canvas-1.png".into()),
            clean: Some(r"C:\tmp\canvas-1-clean.png".into()),
        };

        for gesture in [BlueGestureKind::Box, BlueGestureKind::Lasso] {
            let (capsule, meta) = build_canvas_nodes_capsule(&CanvasNodesCapsuleInput {
                n: 1,
                gesture,
                pid: 9100,
                hwnd: 0,
                win_rect: ScreenRect {
                    x: 0,
                    y: 0,
                    w: 1920,
                    h: 1080,
                },
                bbox: region,
                anchor_pt: (420, 320),
                dpi_scale: 1.5,
                win_title: "核心架构流程图 - Figma",
                win_class: "Chrome_WidgetWin_1",
                proc_meta: &proc_meta,
                canvas: &res,
                geometry: &geom,
                adapter_outputs: &[],
                grounding_lines: &[],
                screenshots: &shots,
            });
            for line in &res.summary_lines {
                assert!(
                    capsule.text.contains(line),
                    "canvas summary line `{line}` must be embedded in [DSB-PICK]"
                );
            }
            assert!(capsule.text.contains("[CUA-TARGET]"));
            assert!(capsule.text.contains("delivery_mode: background"));
            assert!(capsule.text.ends_with("[/DSB-PICK]"));

            let payload = build_pick_captured_payload(&capsule, None, Some(&meta), Vec::new());
            assert_eq!(payload.display_name.as_deref(), Some("Figma·3个节点"));
            assert_eq!(payload.cua_ready, Some(true));
            assert!(matches!(
                payload.geometry,
                Some(CapturedGeometry::MultiNode { ref nodes }) if nodes.len() == 3
            ));
        }
    }

    #[test]
    fn blue_box_and_lasso_paths_attach_cua_target_and_cua_ready() {
        let proc_meta = process::ProcessMetadata {
            pid: 3300,
            exe_name: "explorer.exe".into(),
            product_name: "文件资源管理器".into(),
            framework_guess: "Win32".into(),
            ..Default::default()
        };
        let win_rect = ScreenRect {
            x: 0,
            y: 0,
            w: 1920,
            h: 1080,
        };
        let els = vec![
            make_el("ListItem", "需求文档", ScreenRect { x: 40, y: 40, w: 80, h: 90 }),
            make_el("ListItem", "设计稿", ScreenRect { x: 140, y: 40, w: 80, h: 90 }),
        ];
        let mut ad = adapters::AdapterOutput::new("explorer");
        ad.cua_hint = Some(CuaTargetHint {
            delivery_mode: "background".into(),
            pid: 3300,
            hwnd: 0,
            window_rel_rect: empty_screen_rect(),
            window_rel_pt: (0, 0),
            control_type: "List".into(),
            automation_id: "DesktopList".into(),
            name: "桌面·2项".into(),
            menu_path: vec!["桌面".into()],
        });

        for (gesture, role) in [
            (BlueGestureKind::Box, "BoxGroup"),
            (BlueGestureKind::Lasso, "LassoGroup"),
        ] {
            let mut cap = build_blue_element_group_capsule_with_text(
                2,
                gesture,
                "Program Manager",
                "Progman",
                &proc_meta,
                &els,
                std::slice::from_ref(&ad),
                &[],
                None,
                None,
            );
            let mut meta = serde_json::json!({
                "displayName": "桌面·2项",
                "subtitle": cap.summary.detail,
            });
            let base = cua_bridge::build_cua_target_hint_for_region(
                3300,
                0,
                ScreenRect {
                    x: 40,
                    y: 40,
                    w: 180,
                    h: 90,
                },
                Some((130, 85)),
                Some(win_rect),
                role,
                "桌面·2项",
            );
            attach_cua_target_to_capsule(&mut cap, base, std::slice::from_ref(&ad), 1.0, &mut meta);
            assert!(cap.text.contains("[CUA-TARGET]"));
            assert!(cap.text.contains("delivery_mode: background"));
            assert!(cap.text.contains("automation_id: \"DesktopList\""));
            assert!(cap.text.ends_with("[/DSB-PICK]"));

            let payload = build_pick_captured_payload(&cap, None, Some(&meta), Vec::new());
            assert_eq!(payload.cua_ready, Some(true));
        }
    }

    #[test]
    fn normalize_blue_native_elements_and_dpi_fusion_wire_m3_atom_rules() {
        let anon_wrapper = UiaElementInfo {
            control_type: "Group".into(),
            rect: ScreenRect {
                x: 0,
                y: 0,
                w: 500,
                h: 200,
            },
            ..Default::default()
        };
        let span1 = make_el("Text", "Hello", ScreenRect { x: 20, y: 20, w: 60, h: 32 });
        let span2 = make_el("Text", "World", ScreenRect { x: 84, y: 20, w: 68, h: 32 });
        let line2 = make_el("Text", "NextLine", ScreenRect { x: 20, y: 60, w: 96, h: 32 });

        let normalized =
            normalize_blue_native_elements(&[anon_wrapper, span1, span2, line2], 2.0);
        assert_eq!(
            normalized.len(),
            1,
            "anonymous wrapper must be stripped and wrapped reading lines merged at 200% DPI"
        );
        assert_eq!(normalized[0].name, "Hello World\nNextLine");

        // At 200% DPI (2.0), 14x14dip = 28x28px. A 20x20px visual speckle must be dropped,
        // while a 40x40px valid visual button survives fusion!
        let speckle = hitmap::HitMapEntry {
            rect: ScreenRect {
                x: 400,
                y: 400,
                w: 20,
                h: 20,
            },
            role: "Button".into(),
            label: "TinySpeckle".into(),
            description: String::new(),
            default_action: String::new(),
            source: hitmap::HitMapSource::StaticVisual,
            is_expandable: false,
            trigger_pt: None,
        };
        let valid_visual = hitmap::HitMapEntry {
            rect: ScreenRect {
                x: 500,
                y: 400,
                w: 40,
                h: 40,
            },
            role: "Button".into(),
            label: "ValidIcon".into(),
            description: String::new(),
            default_action: String::new(),
            source: hitmap::HitMapSource::StaticVisual,
            is_expandable: false,
            trigger_pt: None,
        };
        let fused =
            fuse_blue_selection_with_visual_cache(normalized, vec![speckle, valid_visual], 2.0);
        assert!(fused.iter().all(|e| e.name != "TinySpeckle"));
        assert!(fused.iter().any(|e| e.name == "ValidIcon"));
    }

    #[test]
    fn visio_and_pdf_region_capsule_builders_emit_refined_names_geometry_and_cua_target() {
        let win_rect = ScreenRect {
            x: 0,
            y: 0,
            w: 1920,
            h: 1080,
        };
        let n1 = ScreenRect { x: 200, y: 200, w: 120, h: 60 };
        let n2 = ScreenRect { x: 380, y: 200, w: 120, h: 60 };
        let n3 = ScreenRect { x: 560, y: 200, w: 120, h: 60 };
        let visio_sel = adapters::visio_com::VisioSelectionResult {
            display_name: "Visio·3个节点".into(),
            badge: "flow.vsdx".into(),
            geometry: CapturedGeometry::MultiNode {
                nodes: vec![n1, n2, n3],
            },
            bounding_rect: ScreenRect { x: 200, y: 200, w: 480, h: 60 },
            selected_nodes: Vec::new(),
            selected_connectors: Vec::new(),
            internal_edges: Vec::new(),
            boundary_upstream: Vec::new(),
            boundary_downstream: Vec::new(),
            flow_chains: vec!["需求 -> 评审 -> 发布".into()],
            lines: vec![
                "visio_page: 主流程 (#1)".into(),
                "visio_selection: 3 nodes, 2 internal connections, 2 attached connectors".into(),
            ],
            paths: Vec::new(),
        };
        let visio_proc = process::ProcessMetadata {
            pid: 3100,
            exe_name: "visio.exe".into(),
            product_name: "Microsoft Visio".into(),
            ..Default::default()
        };
        let (v_cap, v_meta) = build_visio_selection_capsule(&VisioSelectionCapsuleInput {
            n: 1,
            kind: "visio_selection",
            gesture_tag: "box",
            gesture_zh: "Visio 框选",
            pid: 3100,
            hwnd: 9001,
            win_rect,
            anchor_pt: (440, 230),
            dpi_scale: 1.0,
            win_title: "flow.vsdx - Visio",
            win_class: "VISIOA",
            proc_meta: &visio_proc,
            selection: &visio_sel,
            grounding_lines: &[],
            screenshots: &DualCapturePaths::default(),
        });
        assert_eq!(v_meta["displayName"], "Visio·3个节点");
        assert_eq!(v_meta["geometry"]["shape"], "multi_node");
        assert_eq!(v_meta["cuaReady"], true);
        assert!(v_cap.text.contains("adapter[visio]:"));
        assert!(v_cap.text.contains("[CUA-TARGET]"));

        let pdf_rect = ScreenRect { x: 180, y: 240, w: 420, h: 180 };
        let mut pdf_ad = adapters::AdapterOutput::new("pdf");
        pdf_ad.display_name = Some("论文.pdf·第3页".into());
        pdf_ad.lines.push("pdf_page: 3 / 24".into());
        let pdf_res = adapters::pdf::PdfRegionFallbackResult {
            reader: adapters::pdf::PdfReaderKind::SumatraPdf,
            document: adapters::pdf::PdfDocumentInfo {
                file_name: Some("论文.pdf".into()),
                path_source: "cmdline_single".into(),
                ..Default::default()
            },
            page: Some(adapters::pdf::PdfPageInfo {
                current_page: 3,
                spread_end_page: None,
                total_pages: Some(24),
                page_label: None,
                source: "cmdline".into(),
            }),
            region_rect: pdf_rect,
            text: "双栏摘要正文内容".into(),
            column_count: 2,
            ocr_lines: Vec::new(),
            ocr_status: adapters::pdf::PdfOcrFallbackStatus::Ok,
            ocr_error: None,
            geometry: CapturedGeometry::Rect { rect: pdf_rect },
            display_name: "论文.pdf·第3页".into(),
            badge: "论文.pdf".into(),
            adapter_output: pdf_ad,
            summary_lines: Vec::new(),
        };
        let pdf_proc = process::ProcessMetadata {
            pid: 3200,
            exe_name: "sumatrapdf.exe".into(),
            product_name: "SumatraPDF".into(),
            ..Default::default()
        };
        let (p_cap, p_meta) = build_pdf_region_capsule(&PdfRegionCapsuleInput {
            n: 2,
            gesture: BlueGestureKind::Box,
            pid: 3200,
            hwnd: 9002,
            win_rect,
            anchor_pt: (390, 330),
            dpi_scale: 1.0,
            win_title: "论文.pdf - SumatraPDF",
            win_class: "SUMATRA_PDF_FRAME",
            proc_meta: &pdf_proc,
            pdf: &pdf_res,
            grounding_lines: &[],
            screenshots: &DualCapturePaths::default(),
        });
        assert_eq!(p_meta["displayName"], "论文.pdf·第3页");
        assert_eq!(p_meta["geometry"]["shape"], "rect");
        assert_eq!(p_meta["cuaReady"], true);
        assert!(p_cap.text.contains("双栏摘要正文内容"));
        assert!(p_cap.text.contains("adapter[pdf]:"));
        assert!(p_cap.text.contains("[CUA-TARGET]"));
    }

    #[test]
    fn blue_pure_text_stream_and_group_branches_wire_terminal_browser_explorer_and_autocad() {
        let broker = std::sync::Arc::new(crate::broker::BrokerClient::new());
        let bbox = ScreenRect {
            x: 100,
            y: 120,
            w: 460,
            h: 220,
        };
        let win_rect = ScreenRect {
            x: 0,
            y: 0,
            w: 1920,
            h: 1080,
        };

        // 1. `PureTextStream { excerpt }` with empty `container_info.text_snippet` fills `excerpt`
        //    into `primary_element.text_snippet` so `terminal` adapter immediately recognizes
        //    `Terminal·报错堆栈` and preserves `terminal_cwd` even without live UIA Document.
        let term_container = UiaElementInfo {
            name: "PowerShell".into(),
            control_type: "Document".into(),
            rect: bbox,
            text_snippet: String::new(), // Simulates `extract_uia_element_info(..., false)`
            ..Default::default()
        };
        let term_proc = process::ProcessMetadata {
            pid: 0,
            exe_name: "windowsterminal.exe".into(),
            product_name: "Windows Terminal".into(),
            cwd: Some(r"D:\work\atp-repo".into()),
            cmdline: "pwsh.exe -NoLogo".into(),
            ..Default::default()
        };
        let err_excerpt = "error[E0382]: borrow of moved value: `ctx`\nthread 'main' panicked at src/main.rs:42";
        let (term_ctx, term_primary, term_els) = build_pure_text_stream_adapter_context(
            0,
            "Windows PowerShell",
            "CASCADIA_HOSTING_WINDOW_CLASS",
            &term_proc,
            Some(term_container),
            &[],
            err_excerpt,
            bbox,
            PickGestureKind::Box,
            (330, 230),
            broker.clone(),
        );
        assert_eq!(
            term_primary.as_ref().map(|e| e.text_snippet.as_str()),
            Some(err_excerpt)
        );
        assert_eq!(term_els.len(), 1);
        assert_eq!(term_ctx.elements.len(), 1);

        let term_outputs = collect_deep_adapter_outputs(term_ctx, 1500);
        let term_out = term_outputs
            .iter()
            .find(|o| o.adapter == "terminal")
            .expect("PureTextStream on Windows Terminal must produce terminal adapter output");
        assert_eq!(term_out.display_name.as_deref(), Some("Terminal·报错堆栈"));
        assert!(term_out
            .lines
            .iter()
            .any(|l| l.contains(r"terminal_cwd: D:\work\atp-repo")));

        // 2. Box / StructuredGroup branch forwards ALL sampled elements + inline text to `browser`
        //    localhost component reverse search -> locates `DeployCard.tsx`.
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let temp_root = std::env::temp_dir().join(format!(
            "atp-m5-wire-blue-test-{}-{nanos}",
            std::process::id()
        ));
        let web_proj = temp_root.join("web-app");
        let comp_dir = web_proj.join("src").join("components");
        std::fs::create_dir_all(&comp_dir).expect("create temp react dir");
        std::fs::write(
            comp_dir.join("DeployCard.tsx"),
            "export function DeployCard() {\n  return (\n    <div className=\"deploy-card-panel\">\n      <h3>生产发布面板</h3>\n      <button id=\"deploy-now-btn\">立即部署上线</button>\n    </div>\n  );\n}\n",
        )
        .expect("write DeployCard.tsx");

        let mut web_btn = make_el(
            "Button",
            "立即部署上线",
            ScreenRect {
                x: 140,
                y: 220,
                w: 120,
                h: 36,
            },
        );
        web_btn.automation_id = "deploy-now-btn".into();
        let web_txt = make_el(
            "Text",
            "生产发布面板",
            ScreenRect {
                x: 140,
                y: 160,
                w: 180,
                h: 28,
            },
        );
        let web_sampled = vec![web_txt.clone(), web_btn.clone()];
        let web_proc = process::ProcessMetadata {
            pid: 0,
            exe_name: "chrome.exe".into(),
            product_name: "Google Chrome".into(),
            ..Default::default()
        };
        let web_ctx = build_blue_group_adapter_context(
            0,
            "Deploy Console - Google Chrome",
            "Chrome_WidgetWin_1",
            &web_proc,
            web_sampled.first().cloned(),
            &web_sampled,
            Some("生产发布面板"),
            bbox,
            PickGestureKind::Box,
            (230, 200),
            broker.clone(),
        );
        assert_eq!(web_ctx.elements.len(), 2);
        let web_out = adapters::browser::run_for_url(
            &web_ctx,
            "http://localhost:3000/deploy",
            Some(&web_proj),
        );
        assert_eq!(web_out.display_name.as_deref(), Some("DeployCard.tsx"));
        assert!(web_out
            .lines
            .iter()
            .any(|l| l.contains("DeployCard.tsx")));

        // 3. Lasso / StructuredGroup branch forwards ALL 4 desktop `ListItem` elements to
        //    `explorer` batch resolver -> resolves all 4 paths & `桌面·4项`.
        let fake_desktop = temp_root.join("Desktop");
        std::fs::create_dir_all(fake_desktop.join("架构资料")).expect("dir1");
        std::fs::create_dir_all(fake_desktop.join("合同归档")).expect("dir2");
        std::fs::create_dir_all(fake_desktop.join("测试数据")).expect("dir3");
        std::fs::write(fake_desktop.join("发布清单.txt"), "ok").expect("hidden ext file");

        let desktop_sampled = vec![
            make_el("ListItem", "架构资料", ScreenRect { x: 20, y: 20, w: 72, h: 80 }),
            make_el("ListItem", "合同归档", ScreenRect { x: 110, y: 20, w: 72, h: 80 }),
            make_el("ListItem", "测试数据", ScreenRect { x: 200, y: 20, w: 72, h: 80 }),
            make_el("ListItem", "发布清单", ScreenRect { x: 290, y: 20, w: 72, h: 80 }),
        ];
        let exp_proc = process::ProcessMetadata {
            pid: 0,
            exe_name: "explorer.exe".into(),
            product_name: "File Explorer".into(),
            ..Default::default()
        };
        let exp_ctx = build_blue_group_adapter_context(
            0,
            "Program Manager",
            "Progman",
            &exp_proc,
            desktop_sampled.first().cloned(),
            &desktop_sampled,
            None,
            bbox,
            PickGestureKind::Lasso,
            (180, 60),
            broker,
        );
        assert_eq!(exp_ctx.elements.len(), 4);
        let roots = vec![adapters::explorer::SearchRoot {
            path: fake_desktop.clone(),
            kind: adapters::explorer::SearchRootKind::UserDesktop,
        }];
        let batch = adapters::explorer::resolve_elements_in_roots(
            &exp_ctx.elements,
            exp_ctx.primary_element.as_ref(),
            &roots,
            &[],
            std::time::Duration::from_millis(200),
        );
        assert_eq!(batch.items.len(), 4);
        let exp_out = adapters::explorer::build_explorer_adapter_output(
            &exp_ctx,
            true,
            Some(&fake_desktop.to_string_lossy()),
            None,
            &adapters::explorer::ExplorerTabSignals::default(),
            &batch,
            &[],
            0,
        )
        .expect("explorer batch output");
        assert_eq!(exp_out.display_name.as_deref(), Some("桌面·4项"));
        assert_eq!(exp_out.paths.len(), 4);
        assert!(exp_out
            .paths
            .iter()
            .any(|p| p.ends_with("发布清单.txt")));

        // 4. AutoCAD region capsule builder supports both single `Polyline` and multi-entity `MultiNode`.
        let acad_proc = process::ProcessMetadata {
            pid: 5100,
            exe_name: "acad.exe".into(),
            product_name: "AutoCAD".into(),
            ..Default::default()
        };
        let single_poly_sel = adapters::autocad_com::AutoCadSelectionResult {
            display_name: "AutoCAD·墙体层 直线".into(),
            badge: "平面图.dwg".into(),
            geometry: CapturedGeometry::Polyline {
                points: vec![(120.0, 240.0), (420.0, 240.0)],
                closed: false,
            },
            bounding_rect: ScreenRect {
                x: 120,
                y: 238,
                w: 300,
                h: 4,
            },
            cursor_world: Some([100.0, 200.0, 0.0]),
            selected_entities: Vec::new(),
            lines: vec![
                r"autocad_dwg_path: D:\CAD\平面图.dwg".into(),
                r#"autocad_entity: type=AcDbLine (直线) layer="墙体层" handle=1A color=ByLayer"#
                    .into(),
            ],
            paths: Vec::new(),
        };
        let (ac_cap1, ac_meta1) = build_autocad_selection_capsule(&AutoCadSelectionCapsuleInput {
            n: 1,
            kind: "autocad_selection",
            gesture_tag: "box",
            gesture_zh: "AutoCAD 框选",
            pid: 5100,
            hwnd: 9101,
            win_rect,
            anchor_pt: (270, 240),
            dpi_scale: 1.0,
            win_title: "Autodesk AutoCAD 2024 - [平面图.dwg]",
            win_class: "AfxMDIFrame140u",
            proc_meta: &acad_proc,
            selection: &single_poly_sel,
            grounding_lines: &[],
            screenshots: &DualCapturePaths::default(),
        });
        assert_eq!(ac_meta1["displayName"], "AutoCAD·墙体层 直线");
        assert_eq!(ac_meta1["geometry"]["shape"], "polyline");
        assert_eq!(ac_meta1["cuaReady"], true);
        assert!(ac_cap1.text.contains("adapter[autocad]:"));
        assert!(ac_cap1.text.contains("[CUA-TARGET]"));

        let multi_sel = adapters::autocad_com::AutoCadSelectionResult {
            display_name: "AutoCAD·墙体层 2项".into(),
            badge: "平面图.dwg".into(),
            geometry: CapturedGeometry::MultiNode {
                nodes: vec![
                    ScreenRect { x: 100, y: 200, w: 120, h: 4 },
                    ScreenRect { x: 100, y: 260, w: 120, h: 4 },
                ],
            },
            bounding_rect: ScreenRect {
                x: 100,
                y: 200,
                w: 120,
                h: 64,
            },
            cursor_world: None,
            selected_entities: Vec::new(),
            lines: vec![
                r"autocad_dwg_path: D:\CAD\平面图.dwg".into(),
                "autocad_selection: 2 entities (layers: 墙体层)".into(),
            ],
            paths: Vec::new(),
        };
        let (ac_cap2, ac_meta2) = build_autocad_selection_capsule(&AutoCadSelectionCapsuleInput {
            n: 2,
            kind: "autocad_selection",
            gesture_tag: "lasso",
            gesture_zh: "AutoCAD 套索",
            pid: 5100,
            hwnd: 9101,
            win_rect,
            anchor_pt: (160, 232),
            dpi_scale: 1.0,
            win_title: "Autodesk AutoCAD 2024 - [平面图.dwg]",
            win_class: "AfxMDIFrame140u",
            proc_meta: &acad_proc,
            selection: &multi_sel,
            grounding_lines: &[],
            screenshots: &DualCapturePaths::default(),
        });
        assert_eq!(ac_meta2["displayName"], "AutoCAD·墙体层 2项");
        assert_eq!(ac_meta2["geometry"]["shape"], "multi_node");
        assert_eq!(ac_meta2["cuaReady"], true);
        assert!(ac_cap2.text.contains("autocad_selection: 2 entities"));

        let _ = std::fs::remove_dir_all(&temp_root);
    }
}

