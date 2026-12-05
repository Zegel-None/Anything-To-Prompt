use super::*;
use crate::captures::{save_dual_captures_with_geometry, CaptureAnnotationColor};
use crate::pick::adapters::solidworks_com;
use crate::pick::types::CapturedGeometry;

fn parse_point_2d(val: &serde_json::Value) -> Option<(f32, f32)> {
    if let Some(arr) = val.as_array() {
        if arr.len() >= 2 {
            let x = arr[0].as_f64()? as f32;
            let y = arr[1].as_f64()? as f32;
            if x.is_finite() && y.is_finite() {
                return Some((x, y));
            }
        }
        return None;
    }
    if let Some(obj) = val.as_object() {
        let x = obj.get("x")?.as_f64()? as f32;
        let y = obj.get("y")?.as_f64()? as f32;
        if x.is_finite() && y.is_finite() {
            return Some((x, y));
        }
    }
    None
}

fn parse_edge_chains(val: &serde_json::Value) -> Vec<Vec<(f32, f32)>> {
    let Some(arr) = val.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for chain_val in arr {
        let Some(pts_arr) = chain_val.as_array() else {
            continue;
        };
        let pts: Vec<(f32, f32)> = pts_arr.iter().filter_map(parse_point_2d).collect();
        if pts.len() >= 2 {
            out.push(pts);
        }
    }
    out
}

/// Resolves the conforming visual geometry for a SolidWorks 3D viewport / FeatureTree pick.
///
/// - When `sw.targets` carries projected 3D edge chains (`EdgeChain3D`), emits conforming edge glow.
/// - When no edge chains are present and a click point is known, emits an empty-chain `EdgeChain3D`
///   lightweight point-anchor badge (NEVER a 32x32 2D square reticle).
/// - When neither chains nor click point exist (e.g. background auto-attach), returns `None`.
pub(crate) fn extract_solidworks_pick_geometry(
    sw: &solidworks::SwTargetV2Payload,
    click_pt: Option<(i32, i32)>,
) -> Option<CapturedGeometry> {
    let mut chains: Vec<Vec<(f32, f32)>> = Vec::new();
    let mut payload_anchor: Option<(f32, f32)> = None;

    for target in &sw.targets {
        if let Some(geom_val) = target.details.get("geometry") {
            if let Ok(geom) = serde_json::from_value::<CapturedGeometry>(geom_val.clone()) {
                match geom {
                    CapturedGeometry::EdgeChain3D {
                        chains: item_chains,
                        anchor,
                    } => {
                        for chain in item_chains {
                            let clean: Vec<(f32, f32)> = chain
                                .into_iter()
                                .filter(|(x, y)| x.is_finite() && y.is_finite())
                                .collect();
                            if clean.len() >= 2 {
                                chains.push(clean);
                            }
                        }
                        if payload_anchor.is_none() && anchor.0.is_finite() && anchor.1.is_finite()
                        {
                            payload_anchor = Some(anchor);
                        }
                    }
                    CapturedGeometry::Polyline { .. }
                    | CapturedGeometry::RotatedRect { .. }
                    | CapturedGeometry::MultiNode { .. } => {
                        return Some(geom);
                    }
                    CapturedGeometry::Rect { .. } => {
                        // Never emit a fallback 2D bounding box for 3D SolidWorks picks.
                    }
                }
            }
        }
        for key in [
            "edge_chain_3d",
            "edge_chains_screen",
            "screen_edge_chains",
            "edge_chains",
        ] {
            if let Some(val) = target.details.get(key) {
                chains.extend(parse_edge_chains(val));
            }
        }
    }

    if !chains.is_empty() {
        let anchor = click_pt
            .map(|(x, y)| (x as f32, y as f32))
            .or(payload_anchor)
            .unwrap_or_else(|| {
                let first = &chains[0];
                first[first.len() / 2]
            });
        return Some(CapturedGeometry::EdgeChain3D { chains, anchor });
    }

    payload_anchor
        .or_else(|| click_pt.map(|(x, y)| (x as f32, y as f32)))
        .map(|anchor| CapturedGeometry::EdgeChain3D {
            chains: Vec::new(),
            anchor,
        })
}

/// Resolves a concise, prefix-free capsule `displayName` for a SolidWorks v2 payload
/// (e.g. `圆角1 R4mm`, `拉伸1·边`, `拉伸1·顶点`), appending ` 等N项` for multi-entity picks.
pub fn resolve_solidworks_display_name(sw: &solidworks::SwTargetV2Payload) -> String {
    if let Some(first) = sw.targets.first() {
        let core = solidworks_com::refine_solidworks_target_display_name(first);
        if sw.targets.len() > 1 {
            return format!("{core} 等{}项", sw.targets.len());
        }
        return core;
    }
    let doc = &sw.doc_context.doc;
    let doc_badge = if !doc.path.is_empty() {
        std::path::Path::new(&doc.path)
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| doc.title.clone())
    } else {
        doc.title.clone()
    };
    if doc_badge.trim().is_empty() {
        "SolidWorks 文档".to_string()
    } else {
        doc_badge.trim().to_string()
    }
}

/// Builds the `pen:picked` event payload for SolidWorks 3D picks.
/// Strictly omits any 2D `rect` field so the overlay renders either conforming 3D edge glow
/// (`mode: "sw_edge_chain"`) or a lightweight tiny point-anchor badge (`mode: "sw_anchor"`).
pub fn build_solidworks_picked_event_payload(
    n: usize,
    geometry: Option<&CapturedGeometry>,
) -> Option<serde_json::Value> {
    build_solidworks_picked_event_payload_with_label(n, geometry, None)
}

/// Builds the `pen:picked` event payload carrying optional refined `displayName`/`label`
/// alongside `CapturedGeometry::EdgeChain3D`, strictly omitting any 2D `rect`.
pub fn build_solidworks_picked_event_payload_with_label(
    n: usize,
    geometry: Option<&CapturedGeometry>,
    display_name: Option<&str>,
) -> Option<serde_json::Value> {
    let geom = geometry?;
    let clean_label = display_name.map(str::trim).filter(|s| !s.is_empty());
    let mut obj = match geom {
        CapturedGeometry::EdgeChain3D { chains, anchor } => {
            let has_chains = chains.iter().any(|c| c.len() >= 2);
            let mut m = serde_json::Map::new();
            m.insert("n".to_string(), serde_json::json!(n));
            m.insert(
                "mode".to_string(),
                serde_json::json!(if has_chains { "sw_edge_chain" } else { "sw_anchor" }),
            );
            m.insert("geometry".to_string(), serde_json::to_value(geom).ok()?);
            m.insert(
                "anchor".to_string(),
                serde_json::json!({ "x": anchor.0, "y": anchor.1 }),
            );
            m
        }
        other => {
            let mut m = serde_json::Map::new();
            m.insert("n".to_string(), serde_json::json!(n));
            m.insert("geometry".to_string(), serde_json::to_value(other).ok()?);
            m
        }
    };
    if let Some(lbl) = clean_label {
        obj.insert("displayName".to_string(), serde_json::json!(lbl));
        obj.insert("label".to_string(), serde_json::json!(lbl));
    }
    Some(serde_json::Value::Object(obj))
}

/// Builds structured metadata passed to `inject_capsule_into_bar_with_meta` for SolidWorks v2 picks.
pub fn build_solidworks_capsule_meta(
    sw: &solidworks::SwTargetV2Payload,
    pick_geometry: Option<&CapturedGeometry>,
    display_name: &str,
    subtitle: &str,
) -> serde_json::Value {
    let mut obj = serde_json::Map::new();
    obj.insert("exe".to_string(), serde_json::json!("sldworks.exe"));
    if !display_name.trim().is_empty() {
        obj.insert(
            "displayName".to_string(),
            serde_json::json!(display_name.trim()),
        );
    }
    if !subtitle.trim().is_empty() {
        obj.insert("subtitle".to_string(), serde_json::json!(subtitle.trim()));
    }
    if let Some(geom) = pick_geometry {
        if let Ok(geom_val) = serde_json::to_value(geom) {
            obj.insert("geometry".to_string(), geom_val);
        }
    }
    if !sw.targets.is_empty() {
        obj.insert(
            "targetCount".to_string(),
            serde_json::json!(sw.targets.len()),
        );
    }
    serde_json::Value::Object(obj)
}

fn save_solidworks_dual_paths(
    app: &AppHandle,
    raw_cap: Option<&RawScreenCapture>,
    geometry: Option<&CapturedGeometry>,
    number: usize,
    cfg: &crate::config::AppConfig,
) -> DualCapturePaths {
    match (raw_cap, geometry) {
        (Some(raw), Some(geom)) => {
            let (annot, clean) = save_dual_captures_with_geometry(
                app,
                raw,
                geom,
                number,
                CaptureAnnotationColor::Blue,
                cfg,
            );
            DualCapturePaths {
                annotated: annot.map(|p| p.to_string_lossy().to_string()),
                clean: clean.map(|p| p.to_string_lossy().to_string()),
            }
        }
        _ => save_blue_dual_paths(app, raw_cap, None, &[], &[], number, cfg),
    }
}

pub(super) fn commit_solidworks_v2_capsule(
    app: &AppHandle,
    shared: &AppShared,
    sw: &solidworks::SwTargetV2Payload,
    click_pt: Option<(i32, i32)>,
    raw_cap: Option<&RawScreenCapture>,
) {
    let cfg = shared.config.lock().map(|c| c.clone()).unwrap_or_default();
    let n = shared.allocate_pick_number();
    let badge = circled_badge(n);

    let refined_name = resolve_solidworks_display_name(sw);
    let pick_geometry = extract_solidworks_pick_geometry(sw, click_pt);
    if let Some(ev_payload) =
        build_solidworks_picked_event_payload_with_label(n, pick_geometry.as_ref(), Some(&refined_name))
    {
        if let Some(ov) = app.get_webview_window("overlay") {
            let _ = ov.emit("pen:picked", ev_payload);
        }
    }

    let screenshots =
        save_solidworks_dual_paths(app, raw_cap, pick_geometry.as_ref(), n, &cfg);

    let (_, chip_detail) = solidworks::build_solidworks_chip_title(&badge, sw);
    let chip_title = format!("{badge} {refined_name}");

    let mut lines = vec![format!("[DSB-PICK #{n} | kind=solidworks_target]")];
    lines.extend(solidworks::format_solidworks_capsule_lines(sw));
    push_blue_dual_screenshot_lines(&mut lines, &screenshots);
    lines.push("[/DSB-PICK]".to_string());

    let body_preview = sw
        .targets
        .first()
        .map(|it| {
            let d = &it.details;
            if let Some(en) = d
                .get("entity_name")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty() && *s != refined_name)
            {
                format!("{refined_name} · {en}")
            } else {
                refined_name.clone()
            }
        })
        .unwrap_or_else(|| format!("SolidWorks · {}", sw.doc_context.doc.title));

    let capsule = CapsulePayload {
        summary: CapsuleQuoteSummary {
            label: badge,
            title: truncate_chars(&chip_title, 44),
            detail: truncate_chars(&chip_detail, 44),
            body: truncate_chars(&body_preview, 110),
        },
        text: lines.join("\n"),
    };
    log::info!(
        "Committed SolidWorks v2 Pick #{n}: mode={} targets={} displayName='{}' screenshot={:?} clean_screenshot={:?}",
        sw.pick_mode,
        sw.targets.len(),
        refined_name,
        screenshots.annotated,
        screenshots.clean
    );
    let meta = Some(build_solidworks_capsule_meta(
        sw,
        pick_geometry.as_ref(),
        &refined_name,
        &chip_detail,
    ));
    inject_capsule_into_bar_with_meta(app, &capsule, None, meta);
}

/// Auto-attaches SolidWorks pre-selected entities (features, faces, edges, components, etc.)
/// immediately when the user summons the Bar (`DoubleCtrlOpen`) or enters Pen Hold (`PenStart`),
/// strictly deduplicated per-entity against `attached_sw_entities` so individually picked items
/// are NEVER re-dumped as `等N项` when reopening the Bar.
pub fn maybe_auto_attach_solidworks_selection(app: &AppHandle, fg_hwnd_raw: isize) {
    if fg_hwnd_raw == 0 {
        return;
    }
    let hwnd = HWND(fg_hwnd_raw as *mut std::ffi::c_void);
    let Some(hit) = solidworks::detect_solidworks_hwnd(hwnd) else {
        return;
    };
    let Some(shared) = app.try_state::<AppShared>() else {
        return;
    };

    let outcome = solidworks::pick_solidworks_v2(
        &shared.broker,
        None,
        solidworks::SwPickMode::CurrentSelectionOnly,
    );
    let solidworks::SwProbeOutcome::Ok(mut sw) = outcome else {
        return;
    };
    if sw.targets.is_empty() {
        return;
    }

    let doc_key = solidworks::payload_doc_key(&sw).to_string();
    let new_targets: Vec<solidworks::SwTargetV2Item> = {
        let Ok(mut attached) = shared.attached_sw_entities.lock() else {
            return;
        };
        let mut kept = Vec::new();
        for mut item in sw.targets.into_iter() {
            let ek = solidworks::target_entity_key(&doc_key, &item);
            if attached.insert(ek) {
                item.index = kept.len() + 1;
                kept.push(item);
            }
        }
        kept
    };
    if new_targets.is_empty() {
        return;
    }
    sw.targets = new_targets;

    let win_rc = get_window_screen_rect(hit.root_hwnd);
    let center_x = win_rc.x + win_rc.w / 2;
    let center_y = win_rc.y + win_rc.h / 2;
    let raw_cap = capture_target_window_bitblt(hit.root_hwnd, center_x, center_y).ok();
    commit_solidworks_v2_capsule(app, &shared, &sw, None, raw_cap.as_ref());
    emit_pick_toast(
        app,
        &format!("已加入 SolidWorks 当前选中的 {} 项", sw.targets.len()),
    );
}

pub(super) fn try_execute_solidworks_tap_pick(
    app: &AppHandle,
    shared: &AppShared,
    x: i32,
    y: i32,
    pre_capture: Option<&RawScreenCapture>,
) -> bool {
    let Some(hit) = solidworks::detect_solidworks_at(x, y) else {
        return false;
    };

    // P0-1: Zero UIA on SLDWORKS.exe — classify region strictly via Win32 WindowFromPoint + GetClassNameW.
    let region = solidworks::classify_solidworks_region_at(hit.root_hwnd, x, y);

    // For SolidWorks buttons, options, checkboxes, PropertyManager fields, CommandManager toolbars,
    // menus, and dialogs, pick via zero-UIA Win32 HWND metadata + annotated screenshot!
    if matches!(
        region,
        solidworks::SwWindowRegion::ToolbarOrMenu | solidworks::SwWindowRegion::Other
    ) {
        if let Some(mut ctrl) = solidworks::inspect_win32_ui_control_at(hit.root_hwnd, x, y, true) {
            // Do NOT invalidate HITMAP_CACHE on swallowed Selection Mode tap picks — clicks never reach
            // SolidWorks during Selection Mode, so keeping woken OmniParser boxes alive makes multi-pick instant!
            let enriched_fast = crate::pick::enricher::enrich_box_semantics(
                HWND(ctrl.hwnd_raw as *mut std::ffi::c_void),
                hit.pid,
                "sldworks.exe",
                ctrl.rect,
                &ctrl.text,
                &ctrl.description,
                &ctrl.role,
                None,
                false,
            );
            if !enriched_fast.label.is_empty() {
                ctrl.text = enriched_fast.label;
            }
            ctrl.description = enriched_fast.description;

            let cfg = shared.config.lock().map(|c| c.clone()).unwrap_or_default();
            let n = shared.allocate_pick_number();
            let badge = circled_badge(n);

            if let Some(ov) = app.get_webview_window("overlay") {
                let _ = ov.emit(
                    "pen:picked",
                    serde_json::json!({ "n": n, "rect": ctrl.rect }),
                );
            }

            let owned_cap;
            let raw_ref = match pre_capture {
                Some(r) => Some(r),
                None => {
                    owned_cap = capture_target_window_bitblt(hit.root_hwnd, x, y).ok();
                    owned_cap.as_ref()
                }
            };

            let screenshots =
                save_blue_dual_paths(app, raw_ref, Some(ctrl.rect), &[], &[], n, &cfg);

            let needs_progressive_ocr =
                solidworks::is_generic_sw_container_label(&ctrl.text) && raw_ref.is_some();
            let capsule_id = format!(
                "cap-sw-ui-{n}-{}",
                crate::pick::profile::now_unix_secs()
            );

            let initial_label = if needs_progressive_ocr {
                "按钮 · 识别中…".to_string()
            } else {
                ctrl.display_label()
            };
            let mut lines = vec![
                format!("[DSB-PICK #{n} | kind=solidworks_ui]"),
                format!(
                    "SolidWorks 界面控件: role={} label=\"{}\" class=\"{}\" ctrl_id={} rect=({},{},{}x{})",
                    ctrl.role,
                    initial_label,
                    ctrl.class_name,
                    ctrl.ctrl_id,
                    ctrl.rect.x,
                    ctrl.rect.y,
                    ctrl.rect.w,
                    ctrl.rect.h
                ),
            ];
            if !ctrl.description.is_empty() {
                lines.push(format!("description: \"{}\"", ctrl.description));
            }
            if let Some(chk) = ctrl.checked {
                lines.push(format!("checked: {chk}"));
            }
            if !ctrl.parent_chain.is_empty() {
                lines.push(format!("panel_chain: {}", ctrl.parent_chain.join(" > ")));
            }
            if !hit.win_title.trim().is_empty() {
                lines.push(format!("window: \"{}\"", hit.win_title.trim()));
            }
            if ctrl.is_composite {
                lines.push(format!(
                    "cursor_screen_px: ({x}, {y}) (复合工具栏/菜单区域，请结合截图确认具体图标或菜单项)"
                ));
            }
            push_blue_dual_screenshot_lines(&mut lines, &screenshots);
            lines.push("[/DSB-PICK]".to_string());

            let detail = ctrl
                .parent_chain
                .first()
                .map(|p| format!("SolidWorks · {p}"))
                .unwrap_or_else(|| format!("SolidWorks · {}", ctrl.role_zh()));
            let capsule = CapsulePayload {
                summary: CapsuleQuoteSummary {
                    label: badge.clone(),
                    title: truncate_chars(&format!("{badge} {initial_label}"), 44),
                    detail: truncate_chars(&detail, 44),
                    body: truncate_chars(&format!("{} ({})", initial_label, ctrl.class_name), 110),
                },
                text: lines.join("\n"),
            };
            log::info!(
                "Committed SolidWorks Win32 UI Pick #{n}: role={} class={} label='{}' progressive={} screenshot={:?} clean_screenshot={:?}",
                ctrl.role,
                ctrl.class_name,
                initial_label,
                needs_progressive_ocr,
                screenshots.annotated,
                screenshots.clean
            );
            inject_capsule_into_bar_with_meta(
                app,
                &capsule,
                Some(&capsule_id),
                Some(serde_json::json!({
                    "exe": "sldworks.exe",
                    "containerClass": ctrl.class_name,
                })),
            );
            if needs_progressive_ocr {
                emit_pick_toast(app, "已抓取按钮 · 后台补全名称…");
                if let Some(raw_cloned) = raw_ref.cloned() {
                    let app_bg = app.clone();
                    let cap_id_bg = capsule_id.clone();
                    let ctrl_rect = ctrl.rect;
                    let is_exact = !ctrl.is_composite;
                    let badge_bg = badge.clone();
                    let ctrl_role = ctrl.role.clone();
                    let ctrl_class = ctrl.class_name.clone();
                    let ctrl_id = ctrl.ctrl_id;
                    let ctrl_checked = ctrl.checked;
                    let ctrl_parents = ctrl.parent_chain.clone();
                    let ctrl_role_zh = ctrl.role_zh().to_string();
                    let ctrl_desc = ctrl.description.clone();
                    let win_title_bg = hit.win_title.clone();
                    let shots_bg = screenshots.clone();
                    let root_raw = hit.root_hwnd.0 as isize;
                    let ctrl_hwnd_raw = ctrl.hwnd_raw;
                    let sw_pid = hit.pid;
                    let _ = std::thread::Builder::new()
                        .name(format!("atp-sw-ocr-{n}"))
                        .spawn(move || {
                            let enriched_bg = crate::pick::enricher::enrich_box_semantics(
                                windows::Win32::Foundation::HWND(
                                    ctrl_hwnd_raw as *mut std::ffi::c_void,
                                ),
                                sw_pid,
                                "sldworks.exe",
                                ctrl_rect,
                                "",
                                &ctrl_desc,
                                &ctrl_role,
                                Some(&raw_cloned),
                                true,
                            );
                            let ocr_opt = if !enriched_bg.label.is_empty() {
                                Some(enriched_bg.label)
                            } else {
                                solidworks::ocr_crop_from_raw_capture(
                                    &raw_cloned,
                                    ctrl_rect,
                                    (x, y),
                                    is_exact,
                                )
                            };
                            let desc = if enriched_bg.description.is_empty() {
                                solidworks::read_solidworks_status_bar_text(
                                    windows::Win32::Foundation::HWND(
                                        root_raw as *mut std::ffi::c_void,
                                    ),
                                )
                            } else {
                                enriched_bg.description
                            };
                            let final_label = ocr_opt
                                .filter(|s| !s.trim().is_empty())
                                .unwrap_or_else(|| format!("SolidWorks {ctrl_role_zh}"));

                            let mut plines = vec![
                                format!("[DSB-PICK #{n} | kind=solidworks_ui]"),
                                format!(
                                    "SolidWorks 界面控件: role={} label=\"{}\" class=\"{}\" ctrl_id={} rect=({},{},{}x{})",
                                    ctrl_role,
                                    final_label,
                                    ctrl_class,
                                    ctrl_id,
                                    ctrl_rect.x,
                                    ctrl_rect.y,
                                    ctrl_rect.w,
                                    ctrl_rect.h
                                ),
                            ];
                            if !desc.is_empty() {
                                plines.push(format!("description: \"{desc}\""));
                            }
                            if let Some(chk) = ctrl_checked {
                                plines.push(format!("checked: {chk}"));
                            }
                            if !ctrl_parents.is_empty() {
                                plines.push(format!("panel_chain: {}", ctrl_parents.join(" > ")));
                            }
                            if !win_title_bg.trim().is_empty() {
                                plines.push(format!("window: \"{}\"", win_title_bg.trim()));
                            }
                            push_blue_dual_screenshot_lines(&mut plines, &shots_bg);
                            plines.push("[/DSB-PICK]".to_string());

                            let pdetail = ctrl_parents
                                .first()
                                .map(|p| format!("SolidWorks · {p}"))
                                .unwrap_or_else(|| format!("SolidWorks · {ctrl_role_zh}"));
                            let patched = CapsulePayload {
                                summary: CapsuleQuoteSummary {
                                    label: badge_bg.clone(),
                                    title: truncate_chars(
                                        &format!("{badge_bg} {final_label}"),
                                        44,
                                    ),
                                    detail: truncate_chars(&pdetail, 44),
                                    body: truncate_chars(
                                        &format!("{} ({})", final_label, ctrl_class),
                                        110,
                                    ),
                                },
                                text: plines.join("\n"),
                            };
                            patch_capsule_in_bar(&app_bg, &cap_id_bg, &patched);
                        });
                }
            }
            return true;
        }
        return true;
    }

    // Because pre-existing selections are already auto-attached on DoubleCtrl / PenStart,
    // an explicit mouse click during Pen mode MUST pick what is actually under `(x, y)`:
    // - 3D viewport -> `ViewportRayOnly` (hits front face under cursor; ignores empty background)
    // - FeatureManager tree -> `FeatureTreeClick` (selects & reads the clicked tree node)
    let pick_mode = match region {
        solidworks::SwWindowRegion::Viewport3D => solidworks::SwPickMode::ViewportRayOnly,
        solidworks::SwWindowRegion::FeatureTree => solidworks::SwPickMode::FeatureTreeClick,
        solidworks::SwWindowRegion::Other | solidworks::SwWindowRegion::ToolbarOrMenu => {
            solidworks::SwPickMode::CurrentSelectionOnly
        }
    };
    let t_sw = std::time::Instant::now();
    let outcome = solidworks::pick_solidworks_v2(&shared.broker, Some((x, y)), pick_mode);
    let sw_elapsed_ms = t_sw.elapsed().as_millis();

    let cfg = shared.config.lock().map(|c| c.clone()).unwrap_or_default();

    let sw = match outcome {
        solidworks::SwProbeOutcome::Ok(payload) => payload,
        solidworks::SwProbeOutcome::Busy => {
            log::warn!(
                "SolidWorks v2 Pick Busy: region={:?} mode={} pos=({},{}) elapsed={}ms",
                region,
                pick_mode.as_str(),
                x,
                y,
                sw_elapsed_ms
            );
            emit_pick_toast(app, "SolidWorks 正忙，请稍候再抓");
            return true;
        }
        solidworks::SwProbeOutcome::TimedOut => {
            log::warn!(
                "SolidWorks v2 Pick TimedOut: region={:?} mode={} pos=({},{}) elapsed={}ms",
                region,
                pick_mode.as_str(),
                x,
                y,
                sw_elapsed_ms
            );
            // FR-4: Hard timeout degrades gracefully to lightweight window screenshot capsule (zero UIA).
            // Never draw a 32x32 2D reticle box; use a lightweight point-anchor badge instead.
            let n = shared.allocate_pick_number();
            let badge = circled_badge(n);
            let owned_cap;
            let raw_ref = match pre_capture {
                Some(r) => Some(r),
                None => {
                    owned_cap = capture_target_window_bitblt(hit.root_hwnd, x, y).ok();
                    owned_cap.as_ref()
                }
            };
            let anchor_geom = CapturedGeometry::EdgeChain3D {
                chains: Vec::new(),
                anchor: (x as f32, y as f32),
            };
            let screenshots =
                save_solidworks_dual_paths(app, raw_ref, Some(&anchor_geom), n, &cfg);
            let mut lines = vec![
                format!("[DSB-PICK #{n} | kind=solidworks_target]"),
                format!(
                    "SolidWorks 探针超时降级截图: window=\"{}\"",
                    hit.win_title.trim()
                ),
            ];
            push_blue_dual_screenshot_lines(&mut lines, &screenshots);
            lines.push("[/DSB-PICK]".to_string());
            let capsule = CapsulePayload {
                summary: CapsuleQuoteSummary {
                    label: badge.clone(),
                    title: format!("{badge} SolidWorks 视图截图"),
                    detail: "SolidWorks · 响应超时已降级".to_string(),
                    body: hit.win_title.trim().to_string(),
                },
                text: lines.join("\n"),
            };
            emit_pick_toast(app, "SolidWorks 响应超时，已降级为截图胶囊");
            inject_capsule_into_bar(app, &capsule);
            return true;
        }
        solidworks::SwProbeOutcome::Unavailable => {
            emit_pick_toast(app, "未检测到 SolidWorks 活动文档");
            return true;
        }
    };

    // Ignore empty background clicks in 3D viewport / FeatureTree (never re-add stale selections)
    if sw.targets.is_empty() {
        return true;
    }

    // Per-entity deduplication: never duplicate a face/edge/feature already in the Bar composer,
    // even if clicked at a slightly shifted 3D point on the same face!
    let mut sw = sw;
    let doc_key = solidworks::payload_doc_key(&sw).to_string();
    let new_targets: Vec<solidworks::SwTargetV2Item> = {
        let Ok(mut attached) = shared.attached_sw_entities.lock() else {
            return true;
        };
        let mut kept = Vec::new();
        for mut item in sw.targets.into_iter() {
            let ek = solidworks::target_entity_key(&doc_key, &item);
            if attached.insert(ek) {
                item.index = kept.len() + 1;
                kept.push(item);
            }
        }
        kept
    };
    if new_targets.is_empty() {
        emit_pick_toast(app, "该 SolidWorks 对象已在引用栏中");
        return true;
    }
    sw.targets = new_targets;

    let owned_cap;
    let raw_ref = match pre_capture {
        Some(r) => Some(r),
        None => {
            owned_cap = capture_target_window_bitblt(hit.root_hwnd, x, y).ok();
            owned_cap.as_ref()
        }
    };
    commit_solidworks_v2_capsule(app, shared, &sw, Some((x, y)), raw_ref);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::captures::{draw_geometry_annotation, CaptureAnnotationColor};
    use image::{Rgba, RgbaImage};

    fn sample_sw_payload(details: serde_json::Value) -> solidworks::SwTargetV2Payload {
        solidworks::SwTargetV2Payload {
            schema: solidworks::SW_SCHEMA_V2.to_string(),
            pick_mode: "viewport_ray_only".to_string(),
            doc_context: solidworks::SwDocContext::default(),
            targets: vec![solidworks::SwTargetV2Item {
                index: 1,
                select_type_id: 1,
                select_type_name: "swSelEDGES".to_string(),
                family: solidworks::SwTargetFamily::Topology,
                persist_ref_b64: None,
                mark: 0,
                display_name: "圆角1 R4mm".to_string(),
                point_mm: Some([10.0, 20.0, 0.0]),
                component_chain: Vec::new(),
                details,
            }],
        }
    }

    #[test]
    fn solidworks_pick_without_edge_chains_emits_lightweight_anchor_and_zero_32x32_box() {
        let sw = sample_sw_payload(serde_json::json!({ "entity_name": "Face1" }));
        let geom = extract_solidworks_pick_geometry(&sw, Some((320, 240)))
            .expect("should emit lightweight anchor geometry");

        assert_eq!(
            geom,
            CapturedGeometry::EdgeChain3D {
                chains: Vec::new(),
                anchor: (320.0, 240.0),
            }
        );

        let ev = build_solidworks_picked_event_payload(1, Some(&geom))
            .expect("should produce pen:picked payload");
        assert!(
            ev.get("rect").is_none(),
            "SolidWorks 3D pick MUST NOT emit a 32x32 rect field: {ev}"
        );
        assert_eq!(ev["mode"], "sw_anchor");
        assert_eq!(ev["geometry"]["shape"], "edge_chain_3d");
        assert_eq!(ev["geometry"]["chains"].as_array().unwrap().len(), 0);
        assert_eq!(ev["anchor"]["x"], 320.0);
        assert_eq!(ev["anchor"]["y"], 240.0);

        // Rendering the emitted geometry must NOT draw a 32x32 square box at (320+/-16, 240+/-16)
        let bg = Rgba([18, 20, 24, 255]);
        let mut img = RgbaImage::from_pixel(120, 120, bg);
        draw_geometry_annotation(&mut img, &geom, 260, 180, CaptureAnnotationColor::Blue);
        // Anchor is at local (60, 60); old 32x32 box perimeter (44..76) must stay untouched bg!
        assert_ne!(*img.get_pixel(60, 60), bg);
        for (px, py) in [(44, 44), (76, 44), (76, 76), (44, 76), (60, 44), (60, 76)] {
            assert_eq!(
                *img.get_pixel(px, py),
                bg,
                "32x32 box perimeter pixel ({px},{py}) must remain untouched"
            );
        }
    }

    #[test]
    fn solidworks_pick_with_edge_chain_3d_emits_conforming_edge_glow_without_rect() {
        let sw = sample_sw_payload(serde_json::json!({
            "geometry": {
                "shape": "edge_chain_3d",
                "chains": [[[100.0, 100.0], [140.0, 120.0], [180.0, 170.0]]],
                "anchor": [140.0, 120.0]
            }
        }));
        let geom = extract_solidworks_pick_geometry(&sw, Some((140, 120)))
            .expect("should preserve EdgeChain3D geometry");

        match &geom {
            CapturedGeometry::EdgeChain3D { chains, anchor } => {
                assert_eq!(chains.len(), 1);
                assert_eq!(chains[0].len(), 3);
                assert_eq!(*anchor, (140.0, 120.0));
            }
            other => panic!("expected EdgeChain3D, got {other:?}"),
        }

        let ev = build_solidworks_picked_event_payload(2, Some(&geom))
            .expect("should produce pen:picked payload");
        assert!(ev.get("rect").is_none());
        assert_eq!(ev["mode"], "sw_edge_chain");
        assert_eq!(ev["geometry"]["shape"], "edge_chain_3d");
        assert_eq!(ev["geometry"]["chains"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn solidworks_pick_extracts_screen_edge_chains_from_details_and_skips_auto_attach_without_click() {
        let sw_chains = sample_sw_payload(serde_json::json!({
            "edge_chains_screen": [[[10.0, 20.0], [50.0, 60.0]]]
        }));
        let geom = extract_solidworks_pick_geometry(&sw_chains, None)
            .expect("should extract chains even when click_pt is None");
        assert_eq!(
            geom,
            CapturedGeometry::EdgeChain3D {
                chains: vec![vec![(10.0, 20.0), (50.0, 60.0)]],
                anchor: (50.0, 60.0),
            }
        );

        let sw_plain = sample_sw_payload(serde_json::json!({}));
        assert!(extract_solidworks_pick_geometry(&sw_plain, None).is_none());
    }

    #[test]
    fn solidworks_flow_wires_refined_display_name_and_edge_chain_into_capsule_and_pen_picked() {
        let mut sw = sample_sw_payload(serde_json::json!({
            "entity_name": "",
            "owner_feature": "圆角1",
            "feature_type": "Fillet",
            "curve": "Circle",
            "radius_mm": 4.0,
            "geometry": {
                "shape": "edge_chain_3d",
                "chains": [[[200.0, 180.0], [218.0, 174.0], [236.0, 162.0]]],
                "anchor": [218.0, 174.0]
            }
        }));
        sw.doc_context.doc.title = "bracket.SLDPRT".to_string();
        sw.targets[0].display_name = "圆角1 R4mm".to_string();

        let refined = resolve_solidworks_display_name(&sw);
        assert_eq!(refined, "圆角1 R4mm");

        let geom = extract_solidworks_pick_geometry(&sw, Some((218, 174)))
            .expect("should emit EdgeChain3D");
        let ev = build_solidworks_picked_event_payload_with_label(4, Some(&geom), Some(&refined))
            .expect("should produce pen:picked payload");
        assert!(ev.get("rect").is_none(), "must emit zero 2D rect box");
        assert_eq!(ev["mode"], "sw_edge_chain");
        assert_eq!(ev["displayName"], "圆角1 R4mm");
        assert_eq!(ev["label"], "圆角1 R4mm");
        assert_eq!(ev["geometry"]["shape"], "edge_chain_3d");
        assert_eq!(ev["geometry"]["chains"][0].as_array().unwrap().len(), 3);

        let meta = build_solidworks_capsule_meta(&sw, Some(&geom), &refined, "SolidWorks · bracket.SLDPRT");
        assert_eq!(meta["exe"], "sldworks.exe");
        assert_eq!(meta["displayName"], "圆角1 R4mm");
        assert_eq!(meta["subtitle"], "SolidWorks · bracket.SLDPRT");
        assert_eq!(meta["geometry"]["shape"], "edge_chain_3d");
        assert_eq!(meta["targetCount"], 1);

        // Straight extrusion edge refines `凸台-拉伸1` -> `拉伸1·边`
        let sw_extrude_edge = sample_sw_payload(serde_json::json!({
            "entity_name": "",
            "owner_feature": "凸台-拉伸1",
            "feature_type": "Extrusion",
            "curve": "Line"
        }));
        assert_eq!(resolve_solidworks_display_name(&sw_extrude_edge), "拉伸1·边");

        // Projected 3D vertex anchor snaps cleanly without any 2D box
        let sw_vertex = sample_sw_payload(serde_json::json!({
            "entity_name": "",
            "owner_feature": "拉伸1",
            "geometry": {
                "shape": "edge_chain_3d",
                "chains": [],
                "anchor": [512.5, 384.25]
            }
        }));
        assert_eq!(
            extract_solidworks_pick_geometry(&sw_vertex, Some((515, 386))),
            Some(CapturedGeometry::EdgeChain3D {
                chains: Vec::new(),
                anchor: (512.5, 384.25),
            })
        );
    }

    #[test]
    fn solidworks_flow_preserves_zero_uia_invariant_for_sldworks_exe() {
        assert!(solidworks::is_solidworks_exe("sldworks.exe"));
        assert!(solidworks::is_solidworks_exe("SLDWORKS.EXE"));
        let prod_src = include_str!("solidworks_flow.rs")
            .split("#[cfg(test)]")
            .next()
            .unwrap_or("");
        assert!(
            !prod_src.contains(concat!("ui", "automation")),
            "solidworks_flow.rs must maintain zero UIA on sldworks.exe"
        );
        assert!(
            !prod_src.contains(concat!("UI", "Automation")),
            "solidworks_flow.rs must never invoke UIAutomation on sldworks.exe"
        );
    }
}

