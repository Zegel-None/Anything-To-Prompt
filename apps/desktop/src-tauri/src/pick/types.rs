use crate::captures::ScreenRect;
use serde::{Deserialize, Serialize};

/// Canonical zero-sized `ScreenRect` used as a serde/default fallback without mutating `captures.rs`.
pub const fn empty_screen_rect() -> ScreenRect {
    ScreenRect {
        x: 0,
        y: 0,
        w: 0,
        h: 0,
    }
}

fn default_cua_delivery_mode() -> String {
    "background".to_string()
}

/// 随形高光统一几何表达（Wave M2 overlay.js + captures.rs 共同消费）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "shape", rename_all = "snake_case")]
pub enum CapturedGeometry {
    Rect {
        rect: ScreenRect,
    },
    RotatedRect {
        cx: f32,
        cy: f32,
        w: f32,
        h: f32,
        angle_deg: f32,
    },
    Polyline {
        points: Vec<(f32, f32)>,
        closed: bool,
    },
    #[serde(rename = "edge_chain_3d")]
    EdgeChain3D {
        chains: Vec<Vec<(f32, f32)>>,
        anchor: (f32, f32),
    },
    MultiNode {
        nodes: Vec<ScreenRect>,
    },
}

/// 与 cua-driver Windows background 模式完全同构的控制句柄块
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CuaTargetHint {
    #[serde(default = "default_cua_delivery_mode")]
    pub delivery_mode: String, // 固定 "background"
    pub pid: u32,
    pub hwnd: isize,
    #[serde(default = "empty_screen_rect")]
    pub window_rel_rect: ScreenRect,
    #[serde(default)]
    pub window_rel_pt: (i32, i32),
    #[serde(default)]
    pub control_type: String,
    #[serde(default)]
    pub automation_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub menu_path: Vec<String>,
}

impl Default for CuaTargetHint {
    fn default() -> Self {
        Self {
            delivery_mode: default_cua_delivery_mode(),
            pid: 0,
            hwnd: 0,
            window_rel_rect: empty_screen_rect(),
            window_rel_pt: (0, 0),
            control_type: String::new(),
            automation_id: String::new(),
            name: String::new(),
            menu_path: Vec::new(),
        }
    }
}

/// 极简化拾取手势（砍掉独立 SwipeText，避免与 Box 框选冲突）
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PickGestureKind {
    #[default]
    Tap,
    Box,
    Lasso,
    RedDoodle,
    DwellBackground,
    AutoAttach,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HoverTargetKind {
    #[default]
    None,
    Element,
    Background,
}

/// 悬停探测结果（检查点 A 冻结协议，由 `pick/mod.rs` re-export）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HoverInspection {
    pub ok: bool,
    pub kind: HoverTargetKind,
    pub target_key: String,
    pub rect: Option<ScreenRect>,
    pub cursor: serde_json::Value,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub geometry: Option<CapturedGeometry>,
    #[serde(default)]
    pub dwell_allowed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hierarchy_depth: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hierarchy_total: Option<u8>,
    #[serde(default)]
    pub monitor_scale: f32,
    #[serde(default = "empty_screen_rect")]
    pub monitor_rect: ScreenRect,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dwell_start_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dwell_duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dwell_unlocked: Option<bool>,
}

impl Default for HoverInspection {
    fn default() -> Self {
        Self {
            ok: false,
            kind: HoverTargetKind::None,
            target_key: String::new(),
            rect: None,
            cursor: serde_json::Value::Null,
            label: String::new(),
            geometry: None,
            dwell_allowed: false,
            hierarchy_depth: None,
            hierarchy_total: None,
            monitor_scale: 0.0,
            monitor_rect: empty_screen_rect(),
            dwell_start_at: None,
            dwell_duration_ms: None,
            dwell_unlocked: None,
        }
    }
}

/// Rust `pick-captured` 推送给前端 Bar UI 的结构化胶囊载荷（检查点 A 冻结协议）。
/// 保留旧 `title/summary/category/categoryLabel/appName/kind/resolution/imagePaths/promptText` 向后兼容，
/// 同步冻结 `displayName/subtitle/geometry/cuaReady` 可选字段。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PickCapsulePayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub geometry: Option<CapturedGeometry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cua_ready: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution: Option<String>,
    #[serde(default)]
    pub image_paths: Vec<String>,
    pub prompt_text: String,
}

/// Strict two-stage visual row-band reading-order sort (`driftsort`-safe, transitive).
/// Stage 1 establishes a strict total order by vertical center `(cy, x, y)`, and Stage 2
/// partitions consecutive items into row bands within `tol` and sorts each band by `(x, y)`.
pub(crate) fn sort_by_reading_row_band<T>(
    items: &mut [T],
    get_rect: impl Fn(&T) -> ScreenRect,
    min_tol: i32,
    max_tol: i32,
    min_line_h: i32,
) {
    if items.len() <= 1 {
        return;
    }
    items.sort_by(|a, b| {
        let ra = get_rect(a);
        let rb = get_rect(b);
        let a_cy = ra.y.saturating_add(ra.h / 2);
        let b_cy = rb.y.saturating_add(rb.h / 2);
        a_cy.cmp(&b_cy)
            .then_with(|| ra.x.cmp(&rb.x))
            .then_with(|| ra.y.cmp(&rb.y))
    });

    let mut band_start = 0usize;
    while band_start < items.len() {
        let first_r = get_rect(&items[band_start]);
        let anchor_cy = first_r.y.saturating_add(first_r.h / 2);
        let mut band_min_h = first_r.h;
        let mut band_end = band_start + 1;
        while band_end < items.len() {
            let r = get_rect(&items[band_end]);
            let cy = r.y.saturating_add(r.h / 2);
            let cand_min_h = band_min_h.min(r.h).max(min_line_h);
            let tol = (cand_min_h / 2).clamp(min_tol, max_tol);
            if cy.saturating_sub(anchor_cy) <= tol {
                band_min_h = band_min_h.min(r.h);
                band_end += 1;
            } else {
                break;
            }
        }
        if band_end - band_start > 1 {
            items[band_start..band_end].sort_by(|a, b| {
                let ra = get_rect(a);
                let rb = get_rect(b);
                ra.x.cmp(&rb.x).then_with(|| ra.y.cmp(&rb.y))
            });
        }
        band_start = band_end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captured_geometry_serializes_with_canonical_shape_tags() {
        let cases = vec![
            (
                CapturedGeometry::Rect {
                    rect: ScreenRect {
                        x: 10,
                        y: 20,
                        w: 100,
                        h: 50,
                    },
                },
                "rect",
            ),
            (
                CapturedGeometry::RotatedRect {
                    cx: 50.0,
                    cy: 60.0,
                    w: 120.0,
                    h: 40.0,
                    angle_deg: 15.0,
                },
                "rotated_rect",
            ),
            (
                CapturedGeometry::Polyline {
                    points: vec![(0.0, 0.0), (10.0, 20.0)],
                    closed: false,
                },
                "polyline",
            ),
            (
                CapturedGeometry::EdgeChain3D {
                    chains: vec![vec![(1.0, 2.0), (3.0, 4.0)]],
                    anchor: (2.0, 3.0),
                },
                "edge_chain_3d",
            ),
            (
                CapturedGeometry::MultiNode {
                    nodes: vec![ScreenRect {
                        x: 1,
                        y: 2,
                        w: 30,
                        h: 40,
                    }],
                },
                "multi_node",
            ),
        ];

        for (geom, expected_shape) in cases {
            let val = serde_json::to_value(&geom).expect("serialize CapturedGeometry");
            assert_eq!(val["shape"], expected_shape);
            let roundtrip: CapturedGeometry =
                serde_json::from_value(val).expect("deserialize CapturedGeometry");
            assert_eq!(roundtrip, geom);
        }
    }

    #[test]
    fn cua_target_hint_defaults_to_background_mode_and_roundtrips() {
        let def = CuaTargetHint::default();
        assert_eq!(def.delivery_mode, "background");
        assert!(def.menu_path.is_empty());

        let raw = serde_json::json!({
            "pid": 4242,
            "hwnd": 131072,
            "window_rel_rect": { "x": 12, "y": 24, "w": 80, "h": 30 },
            "window_rel_pt": [52, 39],
            "control_type": "Button",
            "automation_id": "save_btn",
            "name": "保存"
        });
        let parsed: CuaTargetHint = serde_json::from_value(raw).expect("parse CuaTargetHint");
        assert_eq!(parsed.delivery_mode, "background");
        assert_eq!(parsed.pid, 4242);
        assert!(parsed.menu_path.is_empty());
    }

    #[test]
    fn pick_gesture_kind_excludes_swipe_text_and_uses_snake_case() {
        let all = [
            (PickGestureKind::Tap, "\"tap\""),
            (PickGestureKind::Box, "\"box\""),
            (PickGestureKind::Lasso, "\"lasso\""),
            (PickGestureKind::RedDoodle, "\"red_doodle\""),
            (PickGestureKind::DwellBackground, "\"dwell_background\""),
            (PickGestureKind::AutoAttach, "\"auto_attach\""),
        ];
        for (kind, expected) in all {
            assert_eq!(serde_json::to_string(&kind).unwrap(), expected);
        }
        assert!(serde_json::from_str::<PickGestureKind>("\"swipe_text\"").is_err());
    }

    #[test]
    fn hover_inspection_omits_none_optional_fields_and_deserializes_legacy_json() {
        let legacy = serde_json::json!({
            "ok": true,
            "kind": "element",
            "targetKey": "el:1:50000:10:20:80",
            "rect": { "x": 10, "y": 20, "w": 80, "h": 30 },
            "cursor": { "x": 40, "y": 35 },
            "label": "Button · 保存"
        });
        let parsed: HoverInspection = serde_json::from_value(legacy).expect("parse legacy hover");
        assert!(parsed.ok);
        assert_eq!(parsed.kind, HoverTargetKind::Element);
        assert!(!parsed.dwell_allowed);
        assert!(parsed.geometry.is_none());
        assert!(parsed.hierarchy_depth.is_none());
        assert!(parsed.hierarchy_total.is_none());
        assert_eq!(parsed.monitor_scale, 0.0);
        assert_eq!(parsed.monitor_rect, empty_screen_rect());

        let out = serde_json::to_value(&parsed).expect("serialize hover");
        assert!(out.get("geometry").is_none());
        assert!(out.get("hierarchyDepth").is_none());
        assert!(out.get("hierarchyTotal").is_none());
        assert!(out.get("dwellStartAt").is_none());
        assert!(out.get("dwellDurationMs").is_none());
        assert!(out.get("dwellUnlocked").is_none());
        assert_eq!(out["dwellAllowed"], false);
        assert_eq!(out["monitorScale"], 0.0);
        assert_eq!(out["monitorRect"]["w"], 0);
    }

    #[test]
    fn pick_capsule_payload_preserves_legacy_fields_and_optional_checkpoint_a_fields() {
        let legacy = PickCapsulePayload {
            title: "① 导出PDF".to_string(),
            summary: Some("① 导出PDF".to_string()),
            category: Some("button".to_string()),
            prompt_text: "[DSB-PICK #1]".to_string(),
            ..Default::default()
        };
        let legacy_json = serde_json::to_value(&legacy).unwrap();
        assert_eq!(legacy_json["title"], "① 导出PDF");
        assert_eq!(legacy_json["summary"], "① 导出PDF");
        assert_eq!(legacy_json["category"], "button");
        assert!(legacy_json.get("displayName").is_none());
        assert!(legacy_json.get("subtitle").is_none());
        assert!(legacy_json.get("geometry").is_none());
        assert!(legacy_json.get("cuaReady").is_none());

        let rich = PickCapsulePayload {
            id: Some("cap-1".to_string()),
            title: "① Sheet1!E3:E8".to_string(),
            display_name: Some("Sheet1!E3:E8".to_string()),
            subtitle: Some("Excel · 6 单元格".to_string()),
            geometry: Some(CapturedGeometry::Rect {
                rect: ScreenRect {
                    x: 100,
                    y: 200,
                    w: 300,
                    h: 120,
                },
            }),
            cua_ready: Some(true),
            summary: Some("Sheet1!E3:E8".to_string()),
            category: Some("table".to_string()),
            category_label: Some("表格".to_string()),
            app_name: Some("Excel".to_string()),
            kind: Some("table".to_string()),
            resolution: Some("300x120".to_string()),
            image_paths: vec![r"C:\tmp\pick-1.png".to_string()],
            prompt_text: "[DSB-PICK #1]".to_string(),
        };
        let rich_json = serde_json::to_value(&rich).unwrap();
        assert_eq!(rich_json["displayName"], "Sheet1!E3:E8");
        assert_eq!(rich_json["subtitle"], "Excel · 6 单元格");
        assert_eq!(rich_json["geometry"]["shape"], "rect");
        assert_eq!(rich_json["cuaReady"], true);
        let back: PickCapsulePayload = serde_json::from_value(rich_json).unwrap();
        assert_eq!(back, rich);
    }

    #[test]
    fn sort_by_reading_row_band_handles_staircase_y_without_driftsort_panic() {
        // Staircase vertical centers (step = 4px within tol=10px) used to break naive
        // intransitive epsilon comparators under driftsort on >= 32 elements.
        let mut rects: Vec<ScreenRect> = (0..64)
            .map(|i| ScreenRect {
                x: ((63 - i) * 17) % 300,
                y: i * 4,
                w: 24,
                h: 20,
            })
            .collect();
        sort_by_reading_row_band(&mut rects, |r| *r, 6, 14, 12);
        assert_eq!(rects.len(), 64);
        // Items in the first row band (y=0, 4, 8 -> cy=10, 14, 18 within tol=10) are ordered by x.
        let first_band_x: Vec<i32> = rects
            .iter()
            .take_while(|r| r.y <= 8)
            .map(|r| r.x)
            .collect();
        assert!(first_band_x.windows(2).all(|w| w[0] <= w[1]));
    }
}
