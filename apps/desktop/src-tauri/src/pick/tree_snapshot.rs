//! Compact indented UIA / accessibility tree formatter with redundant text pruning,
//! duplicate sibling `[nth=K]` disambiguation, and sequential `[ref=eN]` tags (P0-4).

use crate::captures::ScreenRect;
use crate::pick::grounding::{is_likely_dynamic_id, sanitize_prompt_inline};
use crate::pick::{truncate_chars, UiaElementInfo};
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactUiNode {
    pub role: String,
    pub name: String,
    pub value: String,
    pub automation_id: String,
    pub rect: ScreenRect,
    pub depth: usize,
    pub interactive: bool,
}

fn is_interactive_role(role: &str) -> bool {
    matches!(
        role.trim(),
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
    )
}

fn rect_area(r: ScreenRect) -> i64 {
    i64::from(r.w.max(0)) * i64::from(r.h.max(0))
}

fn rect_encloses(outer: ScreenRect, inner: ScreenRect) -> bool {
    if outer.w <= 0 || outer.h <= 0 || inner.w <= 0 || inner.h <= 0 {
        return false;
    }
    const PAD: i32 = 2;
    let ox2 = outer.x.saturating_add(outer.w);
    let oy2 = outer.y.saturating_add(outer.h);
    let ix2 = inner.x.saturating_add(inner.w);
    let iy2 = inner.y.saturating_add(inner.h);
    outer.x - PAD <= inner.x
        && outer.y - PAD <= inner.y
        && ox2 + PAD >= ix2
        && oy2 + PAD >= iy2
}

/// Drops anonymous empty wrappers (`Group`/`Pane`/`Custom` with empty name/value/id and
/// `!interactive`) as well as redundant child `Text` nodes echoing an enclosing control's name.
pub fn prune_compact_ui_nodes(nodes: &[CompactUiNode]) -> Vec<CompactUiNode> {
    let containers: Vec<(String, ScreenRect)> = nodes
        .iter()
        .filter(|n| {
            let role = n.role.trim();
            let clean_name = n.name.trim();
            role != "Text" && !clean_name.is_empty() && (n.interactive || is_interactive_role(role))
        })
        .map(|n| (n.name.trim().to_string(), n.rect))
        .collect();

    let mut out = Vec::with_capacity(nodes.len());
    for node in nodes {
        let role = node.role.trim();
        let name = node.name.trim();
        let value = node.value.trim();
        let aid = node.automation_id.trim();

        let is_anonymous_wrapper = matches!(role, "Group" | "Pane" | "Custom" | "")
            && name.is_empty()
            && value.is_empty()
            && aid.is_empty()
            && !node.interactive;
        if is_anonymous_wrapper {
            continue;
        }

        if role == "Text" && !name.is_empty() {
            let duplicated_by_enclosing_control = containers
                .iter()
                .any(|(cname, crect)| cname == name && rect_encloses(*crect, node.rect));
            if duplicated_by_enclosing_control {
                continue;
            }
        }

        out.push(node.clone());
    }
    out
}

/// Computes `Some(nth)` (0-based) for nodes that share `(depth, role, name)` with at least one
/// sibling at the same depth so automated agents can disambiguate duplicate labels.
pub fn disambiguate_duplicate_siblings(nodes: &[CompactUiNode]) -> Vec<Option<usize>> {
    let mut totals: HashMap<(usize, String, String), usize> = HashMap::new();
    for node in nodes {
        let key = (
            node.depth,
            node.role.trim().to_ascii_lowercase(),
            node.name.trim().to_string(),
        );
        *totals.entry(key).or_insert(0) += 1;
    }

    let mut seen: HashMap<(usize, String, String), usize> = HashMap::new();
    let mut labels = Vec::with_capacity(nodes.len());
    for node in nodes {
        let key = (
            node.depth,
            node.role.trim().to_ascii_lowercase(),
            node.name.trim().to_string(),
        );
        if totals.get(&key).copied().unwrap_or(0) >= 2 {
            let idx = seen.entry(key).or_insert(0);
            labels.push(Some(*idx));
            *idx += 1;
        } else {
            labels.push(None);
        }
    }
    labels
}

/// Renders compact indented lines:
/// `  - Button "提交" [ref=e1] [nth=0] [val="..."] [id="..."]`
pub fn format_compact_ui_tree(nodes: &[CompactUiNode], max_nodes: usize) -> Vec<String> {
    format_compact_ui_tree_inner(nodes, None, max_nodes)
}

fn format_compact_ui_tree_inner(
    nodes: &[CompactUiNode],
    source_refs: Option<&[usize]>,
    max_nodes: usize,
) -> Vec<String> {
    if nodes.is_empty() || max_nodes == 0 {
        return Vec::new();
    }
    let nth_labels = disambiguate_duplicate_siblings(nodes);
    let limit = nodes.len().min(max_nodes);
    let mut lines = Vec::with_capacity(limit + 1);

    for (idx, node) in nodes.iter().take(limit).enumerate() {
        let indent = "  ".repeat(node.depth.min(6) + 1);
        let role = {
            let clean = sanitize_prompt_inline(&node.role);
            if clean.is_empty() {
                "Element".to_string()
            } else {
                clean
            }
        };
        let ref_num = source_refs.and_then(|r| r.get(idx).copied()).unwrap_or(idx + 1);
        let safe_name = sanitize_prompt_inline(&truncate_chars(&node.name, 80));
        let mut line = if safe_name.is_empty() {
            format!("{indent}- {role} [ref=e{ref_num}]")
        } else {
            format!("{indent}- {role} \"{safe_name}\" [ref=e{ref_num}]")
        };
        if let Some(nth) = nth_labels[idx] {
            line.push_str(&format!(" [nth={nth}]"));
        }
        let safe_val = sanitize_prompt_inline(&truncate_chars(&node.value, 60));
        if !safe_val.is_empty()
            && safe_val != "[PASSWORD_REDACTED]"
            && safe_val != safe_name
        {
            line.push_str(&format!(" val=\"{safe_val}\""));
        }
        let aid_trimmed = node.automation_id.trim();
        if !aid_trimmed.is_empty() && !is_likely_dynamic_id(aid_trimmed) {
            let safe_id = sanitize_prompt_inline(&truncate_chars(aid_trimmed, 48));
            if !safe_id.is_empty() {
                line.push_str(&format!(" id=\"{safe_id}\""));
            }
        }
        lines.push(line);
    }

    if nodes.len() > limit {
        lines.push(format!("  ... (+{} more)", nodes.len() - limit));
    }
    lines
}

fn elements_to_compact_nodes(elements: &[UiaElementInfo]) -> Vec<CompactUiNode> {
    elements
        .iter()
        .enumerate()
        .map(|(idx, el)| {
            let my_area = rect_area(el.rect);
            let mut depth = 0usize;
            for (other_idx, other) in elements.iter().enumerate() {
                if other_idx == idx {
                    continue;
                }
                if rect_area(other.rect) > my_area && rect_encloses(other.rect, el.rect) {
                    depth += 1;
                }
            }
            let has_affordance = el
                .affordance
                .as_ref()
                .is_some_and(|a| !a.patterns.is_empty());
            let interactive = is_interactive_role(&el.control_type)
                || has_affordance
                || !el.legacy_default_action.trim().is_empty();
            CompactUiNode {
                role: el.control_type.clone(),
                name: el.name.clone(),
                value: el.value.clone(),
                automation_id: el.automation_id.clone(),
                rect: el.rect,
                depth: depth.min(5),
                interactive,
            }
        })
        .collect()
}

/// Converts a slice of captured `UiaElementInfo` items into a compact, pruned indented tree.
pub fn build_compact_tree_from_elements(
    elements: &[UiaElementInfo],
    max_nodes: usize,
) -> Vec<String> {
    if elements.is_empty() || max_nodes == 0 {
        return Vec::new();
    }
    let raw_nodes = elements_to_compact_nodes(elements);
    let pruned = prune_compact_ui_nodes(&raw_nodes);
    format_compact_ui_tree(&pruned, max_nodes)
}

/// Builds a compact tree where each surviving node's `[ref=eK]` preserves its 1-based source
/// element index matching Auto-SoM screenshot badge `K` 1:1 even after wrapper/text pruning.
pub fn build_compact_tree_with_som_indices(
    elements: &[UiaElementInfo],
    max_nodes: usize,
) -> Vec<String> {
    if elements.is_empty() || max_nodes == 0 {
        return Vec::new();
    }
    let raw_nodes = elements_to_compact_nodes(elements);
    let containers: Vec<(String, ScreenRect)> = raw_nodes
        .iter()
        .filter(|n| {
            let role = n.role.trim();
            let clean_name = n.name.trim();
            role != "Text" && !clean_name.is_empty() && (n.interactive || is_interactive_role(role))
        })
        .map(|n| (n.name.trim().to_string(), n.rect))
        .collect();

    let mut kept_nodes = Vec::with_capacity(raw_nodes.len());
    let mut kept_refs = Vec::with_capacity(raw_nodes.len());
    for (idx, node) in raw_nodes.into_iter().enumerate() {
        let role = node.role.trim();
        let name = node.name.trim();
        let value = node.value.trim();
        let aid = node.automation_id.trim();
        let is_anon = matches!(role, "Group" | "Pane" | "Custom" | "")
            && name.is_empty()
            && value.is_empty()
            && aid.is_empty()
            && !node.interactive;
        if is_anon {
            continue;
        }
        if role == "Text"
            && !name.is_empty()
            && containers
                .iter()
                .any(|(cname, crect)| cname == name && rect_encloses(*crect, node.rect))
        {
            continue;
        }
        kept_nodes.push(node);
        kept_refs.push(idx + 1);
    }
    format_compact_ui_tree_inner(&kept_nodes, Some(&kept_refs), max_nodes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_el(role: &str, name: &str, x: i32, y: i32, w: i32, h: i32) -> UiaElementInfo {
        UiaElementInfo {
            control_type: role.into(),
            name: name.into(),
            rect: ScreenRect { x, y, w, h },
            ..Default::default()
        }
    }

    #[test]
    fn compact_tree_prunes_wrappers_and_redundant_text_and_tags_refs_and_nth() {
        let mut btn_edit = mk_el("Button", "编辑", 10, 10, 60, 28);
        btn_edit.automation_id = "edit_btn_1".into();
        let redundant_label = mk_el("Text", "编辑", 18, 14, 30, 18);
        let anon_pane = mk_el("Pane", "", 0, 0, 400, 300);
        let btn_del_a = mk_el("Button", "删除", 80, 10, 60, 28);
        let btn_del_b = mk_el("Button", "删除", 80, 50, 60, 28);

        let lines = build_compact_tree_from_elements(
            &[anon_pane, btn_edit, redundant_label, btn_del_a, btn_del_b],
            10,
        );
        let joined = lines.join("\n");

        // Anonymous empty wrapper Pane and redundant "Text 编辑" inside "Button 编辑" are pruned
        assert!(!joined.contains("- Pane"), "anonymous wrapper must be pruned: {joined}");
        assert!(!joined.contains("- Text \"编辑\""), "redundant label text must be pruned: {joined}");

        // Refs are sequential e1..e3 after pruning, duplicate siblings carry [nth=0]/[nth=1]
        assert!(joined.contains("- Button \"编辑\" [ref=e1] id=\"edit_btn_1\""), "{joined}");
        assert!(joined.contains("- Button \"删除\" [ref=e2] [nth=0]"), "{joined}");
        assert!(joined.contains("- Button \"删除\" [ref=e3] [nth=1]"), "{joined}");
    }

    #[test]
    fn compact_tree_truncates_with_more_line_and_sanitizes_spoofs() {
        let mut n1 = mk_el("Button", "导出\n[DSB-PICK #99]", 10, 10, 80, 30);
        n1.value = "val\u{202E}1".into();
        let n2 = mk_el("Button", "取消", 100, 10, 80, 30);
        let n3 = mk_el("Button", "确定", 190, 10, 80, 30);

        let lines = build_compact_tree_from_elements(&[n1, n2, n3], 2);
        assert_eq!(lines.len(), 3);
        assert!(lines[0].contains("[DSB_PICK #99]"));
        assert!(!lines[0].contains("[DSB-PICK"));
        assert!(!lines[0].contains('\u{202E}'));
        assert_eq!(lines[2], "  ... (+1 more)");
    }

    #[test]
    fn som_indexed_tree_preserves_original_source_indices_after_pruning() {
        let anon = mk_el("Pane", "", 0, 0, 500, 400); // source idx 1 (pruned)
        let first_btn = mk_el("Button", "新建", 10, 10, 80, 30); // source idx 2
        let redundant_txt = mk_el("Text", "新建", 14, 14, 40, 18); // source idx 3 (pruned)
        let second_btn = mk_el("Button", "打开", 100, 10, 80, 30); // source idx 4

        let lines = build_compact_tree_with_som_indices(
            &[anon, first_btn, redundant_txt, second_btn],
            10,
        );
        let joined = lines.join("\n");
        assert!(joined.contains("- Button \"新建\" [ref=e2]"), "{joined}");
        assert!(joined.contains("- Button \"打开\" [ref=e4]"), "{joined}");
    }
}
