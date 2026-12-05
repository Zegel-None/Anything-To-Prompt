//! Pure-logic UIA + Visual multimodal fusion & Set-of-Mark ordering (Stage 4, zero Win32 deps).
//!
//! Combines native accessibility candidates (UIA / MSAA) with visual detections
//! (OmniParser / StaticVisual) under a strict UIA-first contract:
//! - Same-source visual NMS (`IoU >= 0.65`) collapses high-DPI offset duplicates.
//! - Semantic label borrowing (`IoU >= 0.50`) enriches unnamed native controls WITHOUT
//!   ever altering native geometry.
//! - Visual blind-spot supplementation only keeps visual boxes whose `IoU < 0.30`
//!   against all native controls and are not heavily contained (`>= 0.85`) inside a
//!   compact native button (`<= 1.5x` area).
//! - Deterministic reading-order row clustering (`12px` Y tolerance) assigns 1-based `som_id`.

use crate::captures::ScreenRect;
use crate::pick::grounding::{dip_to_px, dpi_scale_for_point, sanitize_dpi_scale};
use serde::{Deserialize, Serialize};

/// Suppress visual supplement boxes when their IoU with any native UIA/MSAA box reaches this level.
pub const VISUAL_IOU_SUPPRESS_THRESHOLD: f64 = 0.30;
/// Non-maximum suppression / deduplication IoU threshold for overlapping visual or hit-map boxes.
pub const VISUAL_NMS_IOU_THRESHOLD: f64 = 0.65;
/// Containment ratio threshold above which a visual box inside a compact native button is suppressed.
pub const VISUAL_CONTAINMENT_SUPPRESS_THRESHOLD: f64 = 0.85;
/// Maximum native-to-visual area ratio for compact native containment suppression.
pub const COMPACT_NATIVE_AREA_RATIO_MAX: f64 = 1.5;
/// Minimum IoU required for an unnamed native box to borrow a semantic label from a visual/OCR box.
pub const LABEL_BORROW_IOU_THRESHOLD: f64 = 0.50;
/// Row clustering Y-axis tolerance (in logical DIPs) for reading-order sorting.
pub const READING_ORDER_ROW_TOLERANCE_PX: i32 = 12;

/// Iron Law 4 (anti-speckle): minimum visual control width & height in logical DIPs (`14x14dip`).
pub const MIN_VISUAL_ATOM_DIM_DIP: i32 = 14;
/// Vertical scrollbar/splitter sliver width ceiling in logical DIPs.
pub const MAX_VERTICAL_SLIVER_W_DIP: i32 = 36;
/// Vertical scrollbar/splitter sliver height floor in logical DIPs (keeps compact `28x64dip` buttons).
pub const MIN_VERTICAL_SLIVER_H_DIP: i32 = 72;
/// Horizontal divider/underline sliver height ceiling in logical DIPs.
pub const MAX_HORIZONTAL_SLIVER_H_DIP: i32 = 16;
/// Thin strip thickness ceiling (in logical DIPs) for extreme aspect ratio (`> 16:1`) noise rejection.
pub const MAX_EXTREME_SLIVER_THICKNESS_DIP: i32 = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CandidateSource {
    Native,
    VisualSupplement,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FusionCandidate {
    pub rect: ScreenRect,
    pub role: String,
    pub label: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub default_action: String,
    pub source: CandidateSource,
    /// Optional detection confidence (`0.0..=1.0`) used to break ties in visual NMS.
    #[serde(default)]
    pub confidence: f32,
    /// Caller's original index for `Native` items (`None` for visual supplements).
    #[serde(default)]
    pub native_index: Option<usize>,
    /// 1-based Set-of-Mark reading-order ID assigned by `fuse_uia_and_visual_candidates`.
    #[serde(default)]
    pub som_id: usize,
}

/// Safe `i64` area calculation; returns `0` for non-positive width or height.
pub fn rect_area_i64(r: ScreenRect) -> i64 {
    if r.w <= 0 || r.h <= 0 {
        return 0;
    }
    (r.w as i64).saturating_mul(r.h as i64)
}

/// Iron Law 4 (anti-speckle & sliver noise gate): returns `true` when `rect` meets the
/// `>= 14x14dip` minimum size floor and is NOT a degenerate scrollbar/splitter/divider sliver
/// under `dpi_scale` (converted via M1 `grounding::dip_to_px`).
pub fn is_valid_visual_atom_rect(rect: ScreenRect, dpi_scale: f64) -> bool {
    let scale = sanitize_dpi_scale(dpi_scale);
    let min_px = dip_to_px(MIN_VISUAL_ATOM_DIM_DIP, scale).max(1);
    if rect.w < min_px || rect.h < min_px {
        return false;
    }
    let max_vsliver_w = dip_to_px(MAX_VERTICAL_SLIVER_W_DIP, scale);
    let min_vsliver_h = dip_to_px(MIN_VERTICAL_SLIVER_H_DIP, scale);
    // Reject narrow vertical scrollbars / splitters / grid borders (e.g. 20x83, 26x83, 33x83 at 1x)
    // while preserving legitimate compact vertical buttons (e.g. 28x64dip).
    if rect.w <= max_vsliver_w
        && rect.h >= min_vsliver_h
        && (rect.h as i64) * 10 > (rect.w as i64) * 25
    {
        return false;
    }
    let max_hsliver_h = dip_to_px(MAX_HORIZONTAL_SLIVER_H_DIP, scale);
    // Reject razor-thin horizontal dividers / tab underlines (e.g. 200x14, 400x16 at 1x).
    if rect.h <= max_hsliver_h && (rect.w as i64) > (rect.h as i64) * 10 {
        return false;
    }
    let short_side = rect.w.min(rect.h);
    let long_side = rect.w.max(rect.h);
    let extreme_thick_px = dip_to_px(MAX_EXTREME_SLIVER_THICKNESS_DIP, scale);
    if short_side <= extreme_thick_px && (long_side as i64) > (short_side as i64) * 16 {
        return false;
    }
    true
}

/// Safe `i64` intersection area; returns `0` when disjoint or either rectangle is invalid.
pub fn rect_intersection_area_i64(a: ScreenRect, b: ScreenRect) -> i64 {
    if a.w <= 0 || a.h <= 0 || b.w <= 0 || b.h <= 0 {
        return 0;
    }
    let ax1 = a.x as i64;
    let ay1 = a.y as i64;
    let ax2 = ax1 + a.w as i64;
    let ay2 = ay1 + a.h as i64;

    let bx1 = b.x as i64;
    let by1 = b.y as i64;
    let bx2 = bx1 + b.w as i64;
    let by2 = by1 + b.h as i64;

    let iw = (ax2.min(bx2) - ax1.max(bx1)).max(0);
    let ih = (ay2.min(by2) - ay1.max(by1)).max(0);
    iw.saturating_mul(ih)
}

/// Exact Intersection-over-Union (IoU) in `0.0..=1.0`. Returns `0.0` on disjoint or invalid rects.
pub fn rect_iou(a: ScreenRect, b: ScreenRect) -> f64 {
    let area_a = rect_area_i64(a);
    let area_b = rect_area_i64(b);
    if area_a <= 0 || area_b <= 0 {
        return 0.0;
    }
    let inter = rect_intersection_area_i64(a, b);
    if inter <= 0 {
        return 0.0;
    }
    let union = area_a + area_b - inter;
    if union <= 0 {
        return 0.0;
    }
    (inter as f64) / (union as f64)
}

/// Fraction of `inner` covered by `outer` (`intersection / area(inner)`), in `0.0..=1.0`.
pub fn rect_containment_ratio(inner: ScreenRect, outer: ScreenRect) -> f64 {
    let area_inner = rect_area_i64(inner);
    if area_inner <= 0 {
        return 0.0;
    }
    let inter = rect_intersection_area_i64(inner, outer);
    (inter as f64) / (area_inner as f64)
}

/// Semantic-borrowing geometry guard used by both multimodal fusion and Hit-Map lookup:
/// allows borrowing label/metadata only when the two boxes strongly overlap (`IoU >= 0.50`)
/// or when `target_rect` is tightly matched inside a compact donor (`containment >= 0.85`
/// and `donor_area <= 1.5 * target_area`).
pub fn should_borrow_semantic_label(target_rect: ScreenRect, donor_rect: ScreenRect) -> bool {
    if rect_iou(target_rect, donor_rect) >= LABEL_BORROW_IOU_THRESHOLD {
        return true;
    }
    let target_area = rect_area_i64(target_rect);
    let donor_area = rect_area_i64(donor_rect);
    if target_area <= 0 || donor_area <= 0 {
        return false;
    }
    let contained = rect_containment_ratio(target_rect, donor_rect);
    contained >= VISUAL_CONTAINMENT_SUPPRESS_THRESHOLD
        && (donor_area as f64) <= (target_area as f64) * COMPACT_NATIVE_AREA_RATIO_MAX
}

/// Same-source visual Non-Maximum Suppression (NMS) with Iron Law 4 `>= 14x14dip` & sliver
/// filtering under `dpi_scale`: keeps higher-confidence (or more compact) boxes when
/// `IoU >= iou_threshold`, borrowing any missing label from suppressed duplicates without shifting
/// geometry.
pub fn nms_visual_candidates_with_dpi(
    visuals: &[FusionCandidate],
    iou_threshold: f64,
    dpi_scale: f64,
) -> Vec<FusionCandidate> {
    let mut ordered: Vec<FusionCandidate> = visuals
        .iter()
        .filter(|c| is_valid_visual_atom_rect(c.rect, dpi_scale))
        .cloned()
        .collect();

    ordered.sort_by(|a, b| {
        b.confidence
            .total_cmp(&a.confidence)
            .then_with(|| (!b.label.trim().is_empty()).cmp(&(!a.label.trim().is_empty())))
            .then_with(|| rect_area_i64(a.rect).cmp(&rect_area_i64(b.rect)))
            .then_with(|| a.rect.y.cmp(&b.rect.y))
            .then_with(|| a.rect.x.cmp(&b.rect.x))
    });

    let mut kept: Vec<FusionCandidate> = Vec::with_capacity(ordered.len());
    for cand in ordered {
        if let Some(existing) = kept
            .iter_mut()
            .find(|k| rect_iou(k.rect, cand.rect) >= iou_threshold)
        {
            if existing.label.trim().is_empty() && !cand.label.trim().is_empty() {
                existing.label = cand.label;
            }
            if existing.description.trim().is_empty() && !cand.description.trim().is_empty() {
                existing.description = cand.description;
            }
            if existing.default_action.trim().is_empty() && !cand.default_action.trim().is_empty() {
                existing.default_action = cand.default_action;
            }
            continue;
        }
        kept.push(cand);
    }
    kept
}

/// Same-source visual Non-Maximum Suppression (NMS) at `1.0x` DPI scale (`>= 14x14px` floor).
pub fn nms_visual_candidates(
    visuals: &[FusionCandidate],
    iou_threshold: f64,
) -> Vec<FusionCandidate> {
    nms_visual_candidates_with_dpi(visuals, iou_threshold, 1.0)
}

/// Sorts candidates into deterministic visual reading order by clustering rows within
/// `READING_ORDER_ROW_TOLERANCE_PX` (`12dip`, scaled by `dpi_scale`) along Y and sorting each row
/// left-to-right by X, then assigns 1-based `som_id` values (`1, 2, ...`).
pub fn sort_reading_order_and_assign_som_ids_with_dpi(
    items: &mut [FusionCandidate],
    dpi_scale: f64,
) {
    if items.is_empty() {
        return;
    }
    let row_tol_px = dip_to_px(READING_ORDER_ROW_TOLERANCE_PX, sanitize_dpi_scale(dpi_scale)).max(1);
    items.sort_by(|a, b| {
        a.rect
            .y
            .cmp(&b.rect.y)
            .then_with(|| a.rect.x.cmp(&b.rect.x))
            .then_with(|| a.rect.w.cmp(&b.rect.w))
    });

    let mut row_start = 0usize;
    while row_start < items.len() {
        let anchor_y = items[row_start].rect.y;
        let mut row_end = row_start + 1;
        while row_end < items.len()
            && items[row_end].rect.y.saturating_sub(anchor_y) <= row_tol_px
        {
            row_end += 1;
        }
        items[row_start..row_end].sort_by(|a, b| {
            a.rect
                .x
                .cmp(&b.rect.x)
                .then_with(|| a.rect.y.cmp(&b.rect.y))
                .then_with(|| a.rect.w.cmp(&b.rect.w))
        });
        row_start = row_end;
    }

    for (idx, item) in items.iter_mut().enumerate() {
        item.som_id = idx + 1;
    }
}

/// Sorts candidates into deterministic visual reading order at `1.0x` DPI scale.
pub fn sort_reading_order_and_assign_som_ids(items: &mut [FusionCandidate]) {
    sort_reading_order_and_assign_som_ids_with_dpi(items, 1.0);
}

/// Fuses native UIA/MSAA candidates with visual detections under explicit `dpi_scale`:
/// 1. Preserves all valid `Native` boxes unchanged in geometry.
/// 2. Drops `< 14x14dip` visual speckles & extreme slivers (Iron Law 4) and deduplicates via NMS (`IoU >= 0.65`).
/// 3. For unnamed native boxes with a high-overlap (`IoU >= 0.50`) labeled visual match,
///    borrows ONLY the label/description without altering the native `rect`.
/// 4. Appends visual blind-spot boxes (`VisualSupplement`) ONLY when `IoU < 0.30` against
///    every native box AND not contained (`>= 0.85`) inside a compact (`<= 1.5x`) native box.
/// 5. Sorts deterministically in reading order (`12dip` row tolerance) and assigns 1-based `som_id`.
pub fn fuse_uia_and_visual_candidates_with_dpi(
    native: &[FusionCandidate],
    visual: &[FusionCandidate],
    dpi_scale: f64,
) -> Vec<FusionCandidate> {
    let scale = sanitize_dpi_scale(dpi_scale);
    let mut fused_native: Vec<FusionCandidate> = native
        .iter()
        .enumerate()
        .filter(|(_, c)| rect_area_i64(c.rect) > 0)
        .map(|(i, c)| {
            let mut item = c.clone();
            item.source = CandidateSource::Native;
            if item.native_index.is_none() {
                item.native_index = Some(i);
            }
            item
        })
        .collect();

    let dedup_visual = nms_visual_candidates_with_dpi(visual, VISUAL_NMS_IOU_THRESHOLD, scale);

    let mut supplements: Vec<FusionCandidate> = Vec::new();
    for mut v in dedup_visual {
        let v_area = rect_area_i64(v.rect);
        if v_area <= 0 {
            continue;
        }

        // Step 4: Semantic label borrowing for unnamed native boxes (geometry strictly immutable)
        if !v.label.trim().is_empty() {
            let mut best_borrow: Option<(usize, f64)> = None;
            for (idx, n) in fused_native.iter().enumerate() {
                if !n.label.trim().is_empty() {
                    continue;
                }
                let iou = rect_iou(n.rect, v.rect);
                if iou >= LABEL_BORROW_IOU_THRESHOLD
                    && best_borrow.is_none_or(|(_, best_iou)| iou > best_iou)
                {
                    best_borrow = Some((idx, iou));
                }
            }
            if let Some((idx, _)) = best_borrow {
                fused_native[idx].label = v.label.clone();
                if fused_native[idx].description.trim().is_empty()
                    && !v.description.trim().is_empty()
                {
                    fused_native[idx].description = v.description.clone();
                }
            }
        }

        // Step 3: Suppress visual box if it overlaps any native control (>= 0.30 IoU)
        // or is heavily contained (>= 0.85) inside a compact native button (<= 1.5x area).
        let suppressed = fused_native.iter().any(|n| {
            let iou = rect_iou(v.rect, n.rect);
            if iou >= VISUAL_IOU_SUPPRESS_THRESHOLD {
                return true;
            }
            let n_area = rect_area_i64(n.rect);
            let containment = rect_containment_ratio(v.rect, n.rect);
            containment >= VISUAL_CONTAINMENT_SUPPRESS_THRESHOLD
                && (n_area as f64) <= (v_area as f64) * COMPACT_NATIVE_AREA_RATIO_MAX
        });

        if !suppressed {
            v.source = CandidateSource::VisualSupplement;
            v.native_index = None;
            supplements.push(v);
        }
    }

    fused_native.extend(supplements);
    sort_reading_order_and_assign_som_ids_with_dpi(&mut fused_native, scale);
    fused_native
}

/// Pure `1.0x`-DPI fusion entry point (deterministic across host monitor DPI settings).
pub fn fuse_uia_and_visual_candidates(
    native: &[FusionCandidate],
    visual: &[FusionCandidate],
) -> Vec<FusionCandidate> {
    fuse_uia_and_visual_candidates_with_dpi(native, visual, 1.0)
}

/// Live-screen convenience wrapper querying per-monitor DPI via `grounding::dpi_scale_for_point`.
pub fn fuse_uia_and_visual_candidates_auto_dpi(
    native: &[FusionCandidate],
    visual: &[FusionCandidate],
) -> Vec<FusionCandidate> {
    let dpi_scale = native
        .first()
        .or_else(|| visual.first())
        .map(|c| dpi_scale_for_point(c.rect.x + c.rect.w / 2, c.rect.y + c.rect.h / 2))
        .unwrap_or(1.0);
    fuse_uia_and_visual_candidates_with_dpi(native, visual, dpi_scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_cand(
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        label: &str,
        source: CandidateSource,
        confidence: f32,
    ) -> FusionCandidate {
        FusionCandidate {
            rect: ScreenRect { x, y, w, h },
            role: "Button".to_string(),
            label: label.to_string(),
            description: String::new(),
            default_action: String::new(),
            source,
            confidence,
            native_index: None,
            som_id: 0,
        }
    }

    #[test]
    fn rect_iou_exact_disjoint_and_partial_overlap() {
        let a = ScreenRect { x: 100, y: 100, w: 100, h: 100 };
        let disjoint = ScreenRect { x: 250, y: 100, w: 100, h: 100 };
        let half = ScreenRect { x: 150, y: 100, w: 100, h: 100 };
        let zero = ScreenRect { x: 100, y: 100, w: 0, h: 50 };
        let neg = ScreenRect { x: 100, y: 100, w: -10, h: 50 };

        assert_eq!(rect_iou(a, disjoint), 0.0);
        assert!((rect_iou(a, a) - 1.0).abs() < 1e-9);
        assert!((rect_iou(a, half) - (1.0 / 3.0)).abs() < 1e-9);
        assert_eq!(rect_iou(a, zero), 0.0);
        assert_eq!(rect_iou(zero, neg), 0.0);
        assert!((rect_containment_ratio(half, a) - 0.5).abs() < 1e-9);
    }

    #[test]
    fn fusion_keeps_all_native_and_suppresses_overlapping_visual_above_030() {
        let native = vec![
            mk_cand(100, 100, 100, 40, "Save", CandidateSource::Native, 1.0),
            mk_cand(220, 100, 100, 40, "Cancel", CandidateSource::Native, 1.0),
        ];
        let overlap_vis = mk_cand(120, 100, 100, 40, "Save Icon", CandidateSource::VisualSupplement, 0.92);
        let blindspot_vis = mk_cand(400, 100, 32, 32, "Brush", CandidateSource::VisualSupplement, 0.88);

        let fused = fuse_uia_and_visual_candidates(&native, &[overlap_vis, blindspot_vis]);
        assert_eq!(fused.len(), 3);
        assert_eq!(fused.iter().filter(|c| c.source == CandidateSource::Native).count(), 2);
        let supps: Vec<&FusionCandidate> = fused
            .iter()
            .filter(|c| c.source == CandidateSource::VisualSupplement)
            .collect();
        assert_eq!(supps.len(), 1);
        assert_eq!(supps[0].label, "Brush");
        assert_eq!(supps[0].rect, ScreenRect { x: 400, y: 100, w: 32, h: 32 });
    }

    #[test]
    fn fusion_borrows_visual_label_for_unnamed_native_without_shifting_geometry() {
        let native_rect = ScreenRect { x: 50, y: 60, w: 48, h: 36 };
        let native = vec![mk_cand(
            native_rect.x,
            native_rect.y,
            native_rect.w,
            native_rect.h,
            "",
            CandidateSource::Native,
            1.0,
        )];
        let visual = vec![mk_cand(
            52,
            61,
            46,
            35,
            "Export PDF",
            CandidateSource::VisualSupplement,
            0.91,
        )];

        let fused = fuse_uia_and_visual_candidates(&native, &visual);
        assert_eq!(fused.len(), 1);
        assert_eq!(fused[0].source, CandidateSource::Native);
        assert_eq!(fused[0].label, "Export PDF");
        assert_eq!(fused[0].rect, native_rect);
    }

    #[test]
    fn fusion_sorts_in_deterministic_reading_order_and_assigns_som_ids() {
        let native = vec![
            mk_cand(300, 160, 60, 28, "R2-Right", CandidateSource::Native, 1.0),
            mk_cand(250, 98, 60, 28, "R1-Right", CandidateSource::Native, 1.0),
            mk_cand(40, 104, 60, 28, "R1-Left", CandidateSource::Native, 1.0),
            mk_cand(140, 102, 60, 28, "R1-Mid", CandidateSource::Native, 1.0),
            mk_cand(50, 156, 60, 28, "R2-Left", CandidateSource::Native, 1.0),
        ];

        let fused = fuse_uia_and_visual_candidates(&native, &[]);
        let labels: Vec<&str> = fused.iter().map(|c| c.label.as_str()).collect();
        let som_ids: Vec<usize> = fused.iter().map(|c| c.som_id).collect();

        assert_eq!(
            labels,
            vec!["R1-Left", "R1-Mid", "R1-Right", "R2-Left", "R2-Right"]
        );
        assert_eq!(som_ids, vec![1, 2, 3, 4, 5]);
    }

    #[test]
    fn visual_nms_deduplicates_high_dpi_overlapping_boxes() {
        let v_high = mk_cand(200, 300, 64, 36, "", CandidateSource::VisualSupplement, 0.95);
        let v_low_labeled = mk_cand(203, 301, 63, 35, "Zoom In", CandidateSource::VisualSupplement, 0.80);
        let v_separate = mk_cand(310, 300, 64, 36, "Zoom Out", CandidateSource::VisualSupplement, 0.90);

        let kept = nms_visual_candidates(&[v_low_labeled, v_high, v_separate], VISUAL_NMS_IOU_THRESHOLD);
        assert_eq!(kept.len(), 2);
        let zoom_in = kept.iter().find(|c| c.rect.x == 200).expect("kept high-conf box");
        assert_eq!(zoom_in.label, "Zoom In");
        assert!((zoom_in.confidence - 0.95).abs() < 1e-6);
    }

    #[test]
    fn anti_speckle_filter_drops_sub_14dip_fragments_and_extreme_slivers_across_dpi() {
        // 1.0x DPI: < 14x14px speckles dropped, 14x14px survives.
        assert!(!is_valid_visual_atom_rect(ScreenRect { x: 10, y: 10, w: 13, h: 13 }, 1.0));
        assert!(!is_valid_visual_atom_rect(ScreenRect { x: 10, y: 10, w: 13, h: 24 }, 1.0));
        assert!(!is_valid_visual_atom_rect(ScreenRect { x: 10, y: 10, w: 24, h: 12 }, 1.0));
        assert!(is_valid_visual_atom_rect(ScreenRect { x: 10, y: 10, w: 14, h: 14 }, 1.0));

        // 2.0x DPI (4K): 14dip == 28px -> 24x24px (12x12dip) speckle dropped, 28x28px survives.
        assert!(!is_valid_visual_atom_rect(ScreenRect { x: 10, y: 10, w: 24, h: 24 }, 2.0));
        assert!(!is_valid_visual_atom_rect(ScreenRect { x: 10, y: 10, w: 27, h: 40 }, 2.0));
        assert!(is_valid_visual_atom_rect(ScreenRect { x: 10, y: 10, w: 28, h: 28 }, 2.0));

        // Extreme thin slivers rejected (vertical scrollbar & horizontal divider)
        assert!(!is_valid_visual_atom_rect(ScreenRect { x: 50, y: 50, w: 18, h: 180 }, 1.0));
        assert!(!is_valid_visual_atom_rect(ScreenRect { x: 50, y: 50, w: 240, h: 14 }, 1.0));
        assert!(!is_valid_visual_atom_rect(ScreenRect { x: 50, y: 50, w: 400, h: 18 }, 1.0));
        // Legitimate toolbar button & compact vertical button survive
        assert!(is_valid_visual_atom_rect(ScreenRect { x: 50, y: 50, w: 28, h: 64 }, 1.0));
        assert!(is_valid_visual_atom_rect(ScreenRect { x: 50, y: 50, w: 120, h: 32 }, 1.0));
    }

    #[test]
    fn fusion_with_dpi_drops_speckle_visual_supplements_and_keeps_valid_atoms() {
        let native = vec![mk_cand(100, 100, 120, 44, "Run", CandidateSource::Native, 1.0)];
        let visuals = vec![
            // 10x10px micro-speckle -> dropped at 1x and 2x
            mk_cand(300, 100, 10, 10, "Dot", CandidateSource::VisualSupplement, 0.99),
            // 24x24px -> 12x12dip at 2.0x -> dropped at 2x, kept at 1x
            mk_cand(350, 100, 24, 24, "SmallIcon", CandidateSource::VisualSupplement, 0.90),
            // 32x32px -> 16x16dip at 2.0x -> kept at both 1x and 2x
            mk_cand(420, 100, 32, 32, "Brush", CandidateSource::VisualSupplement, 0.88),
            // Thin horizontal hairline divider (300x14 at 1x) -> dropped
            mk_cand(100, 200, 300, 14, "Divider", CandidateSource::VisualSupplement, 0.85),
        ];

        let fused_1x = fuse_uia_and_visual_candidates_with_dpi(&native, &visuals, 1.0);
        let labels_1x: Vec<&str> = fused_1x.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels_1x, vec!["Run", "SmallIcon", "Brush"]);

        let fused_2x = fuse_uia_and_visual_candidates_with_dpi(&native, &visuals, 2.0);
        let labels_2x: Vec<&str> = fused_2x.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels_2x, vec!["Run", "Brush"]);
    }
}
