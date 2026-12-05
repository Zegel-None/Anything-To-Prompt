use super::*;

pub(super) fn try_execute_office_tap_pick(
    app: &AppHandle,
    shared: &AppShared,
    x: i32,
    y: i32,
    pre_capture: Option<&RawScreenCapture>,
    allow_background: bool,
) -> bool {
    if !adapter_plugins::is_builtin_adapter_enabled("office") {
        return false;
    }
    let Some(hit) = office::detect_office_canvas_at(x, y) else {
        return false;
    };
    if !hit.in_canvas {
        return false;
    }

    match hit.kind {
        OfficeAppKind::Excel => {
            let Some(ex) = office::pick_excel_cell_com(
                &shared.broker,
                hit.root_hwnd,
                x,
                y,
                hit.dpi_scale,
            ) else {
                return false;
            };
            let cfg = shared.config.lock().map(|c| c.clone()).unwrap_or_default();
            let n = shared.allocate_pick_number();
            let badge = circled_badge(n);
            let rect = ex.screen_rect.unwrap_or(ScreenRect {
                x: x - 42,
                y: y - 13,
                w: 84,
                h: 26,
            });
            if let Some(ov) = app.get_webview_window("overlay") {
                let _ = ov.emit(
                    "pen:picked",
                    serde_json::json!({ "n": n, "rect": rect, "mode": "excel_cell" }),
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
            let screenshots = save_blue_dual_paths(app, raw_ref, Some(rect), &[], &[], n, &cfg);
            let proc_meta = inspect_process(hit.pid, &cfg.app_source_map);
            let app_label = office_app_display_name(&proc_meta.exe_name, OfficeAppKind::Excel);
            let cell_ref = if ex.sheet.is_empty() {
                ex.address.clone()
            } else {
                format!("{}!{}", ex.sheet, ex.address)
            };
            let disp_short = truncate_chars(ex.display_text.trim(), 16);
            let chip_title = if disp_short.is_empty() {
                format!("{badge} {cell_ref}")
            } else {
                format!("{badge} {cell_ref} · {disp_short}")
            };
            let wb_badge = if !ex.workbook_name.is_empty() {
                ex.workbook_name.as_str()
            } else {
                hit.win_title.trim()
            };
            let chip_detail = format!("{app_label} · {}", truncate_chars(wb_badge, 26));

            let mut lines = Vec::new();
            lines.push(format!(
                "[DSB-PICK #{n} badge={badge} kind=office_excel_cell app=\"{}\"]",
                proc_meta.exe_name
            ));
            lines.push(format!("office_app: {app_label}"));
            if !ex.prog_id.is_empty() {
                lines.push(format!("office_prog_id: {}", ex.prog_id));
            }
            lines.push(format!("window_hwnd: {}", hit.root_hwnd.0 as isize));
            if !ex.full_name.is_empty() {
                lines.push(format!("office_document_path: {}", ex.full_name));
            }
            lines.push(format!("office_workbook: {}", ex.workbook_name));
            lines.push(format!("excel_sheet: {}", ex.sheet));
            lines.push(format!("excel_address: {}", ex.address));
            if !ex.col_header.is_empty() {
                lines.push(format!("excel_col_header: {}", ex.col_header));
            }
            if !ex.row_header.is_empty() {
                lines.push(format!("excel_row_header: {}", ex.row_header));
            }
            if !ex.display_text.is_empty() {
                lines.push(format!("excel_display_text: {}", ex.display_text));
            }
            if !ex.value.is_empty() && ex.value != ex.display_text {
                lines.push(format!("excel_raw_value: {}", ex.value));
            }
            if !ex.formula.is_empty() {
                lines.push(format!("excel_formula: {}", ex.formula));
            }
            let target_locator = if ex.full_name.is_empty() {
                format!("{} | {cell_ref}", ex.workbook_name)
            } else {
                format!("{} | {cell_ref}", ex.full_name)
            };
            lines.extend(office::format_live_edit_guidance(
                "excel",
                is_wps_exe(&proc_meta.exe_name),
                &target_locator,
            ));
            let win_rect = get_window_screen_rect(hit.root_hwnd);
            let mon = MonitorSpace::for_point(x, y, hit.root_hwnd);
            lines.extend(grounding::format_tap_grounding(
                hit.root_hwnd,
                win_rect,
                &mon,
                (x, y),
                rect,
                "ExcelCell",
                None,
            ));
            push_blue_dual_screenshot_lines(&mut lines, &screenshots);
            lines.push("[/DSB-PICK]".to_string());

            let capsule = CapsulePayload {
                summary: CapsuleQuoteSummary {
                    label: badge,
                    title: chip_title,
                    detail: chip_detail,
                    body: format!("{cell_ref} = {}", ex.display_text),
                },
                text: lines.join("\n"),
            };
            log::info!(
                "Committed Excel Cell Pick #{n}: ref='{cell_ref}' val='{}' screenshot={:?}",
                truncate_chars(&ex.display_text, 40),
                screenshots.annotated
            );
            inject_capsule_into_bar(app, &capsule);
            true
        }
        OfficeAppKind::PowerPoint => {
            let win_rect = get_window_screen_rect(hit.root_hwnd);
            if office::is_point_outside_cached_ppt_slide(
                hit.root_hwnd,
                win_rect,
                hit.dpi_scale,
                x,
                y,
            ) {
                office::invalidate_ppt_hover_cache();
                return false;
            }
            let cached_slide =
                office::cached_ppt_slide_at(hit.root_hwnd, win_rect, hit.dpi_scale, x, y);
            office::invalidate_ppt_hover_cache();
            let Some(ppt) = office::pick_ppt_element_com(
                &shared.broker,
                hit.root_hwnd,
                &hit.exe_name,
                x,
                y,
                hit.dpi_scale,
            ) else {
                if let Some((slide_index, slide_rect)) = cached_slide {
                    if !allow_background {
                        log::info!(
                            "Tap pick on PPT slide background ignored before 1s dwell at ({x},{y}): slide={slide_index}"
                        );
                        emit_pick_toast(app, "在背景停留 1 秒后可点选 · 或拖拽涂鸦");
                        return true;
                    }
                    let cfg = shared.config.lock().map(|c| c.clone()).unwrap_or_default();
                    let n = shared.allocate_pick_number();
                    let badge = circled_badge(n);
                    if let Some(ov) = app.get_webview_window("overlay") {
                        let _ = ov.emit(
                            "pen:picked",
                            serde_json::json!({ "n": n, "rect": slide_rect, "mode": "ppt_slide_bg" }),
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
                        save_blue_dual_paths(app, raw_ref, Some(slide_rect), &[], &[], n, &cfg);
                    let proc_meta = inspect_process(hit.pid, &cfg.app_source_map);
                    let app_label =
                        office_app_display_name(&proc_meta.exe_name, OfficeAppKind::PowerPoint);
                    let slide_tag = if slide_index > 0 {
                        format!("Slide {slide_index} · 幻灯片背景")
                    } else {
                        "幻灯片背景".to_string()
                    };
                    let mut lines = Vec::new();
                    lines.push(format!(
                        "[DSB-PICK #{n} badge={badge} kind=office_ppt_slide_background app=\"{}\"]",
                        proc_meta.exe_name
                    ));
                    lines.push(format!("office_app: {app_label}"));
                    lines.push(format!("window_hwnd: {}", hit.root_hwnd.0 as isize));
                    if !hit.win_title.trim().is_empty() {
                        lines.push(format!("window_title: {}", hit.win_title.trim()));
                    }
                    if slide_index > 0 {
                        lines.push(format!("ppt_slide: {slide_index}"));
                    }
                    let mon = MonitorSpace::for_point(x, y, hit.root_hwnd);
                    lines.extend(grounding::format_tap_grounding(
                        hit.root_hwnd,
                        win_rect,
                        &mon,
                        (x, y),
                        slide_rect,
                        "SlideBackground",
                        None,
                    ));
                    push_blue_dual_screenshot_lines(&mut lines, &screenshots);
                    lines.push("[/DSB-PICK]".to_string());
                    let capsule = CapsulePayload {
                        summary: CapsuleQuoteSummary {
                            label: badge.clone(),
                            title: truncate_chars(&format!("{badge} {slide_tag}"), 44),
                            detail: format!("{app_label} · {}", truncate_chars(hit.win_title.trim(), 26)),
                            body: format!("{slide_tag} ({}x{})", slide_rect.w, slide_rect.h),
                        },
                        text: lines.join("
"),
                    };
                    inject_capsule_into_bar(app, &capsule);
                    return true;
                }
                return false;
            };
            if office::is_ppt_full_slide_backdrop(&ppt.shape_type, &ppt.text, ppt.slide_area_ratio)
                && !allow_background
            {
                log::info!(
                    "Tap pick on PPT full-slide backdrop ignored before 1s dwell at ({x},{y}): slide={} shape='{}'",
                    ppt.slide_index,
                    ppt.shape_name
                );
                emit_pick_toast(app, "在背景停留 1 秒后可点选 · 或拖拽涂鸦");
                return true;
            }
            let cfg = shared.config.lock().map(|c| c.clone()).unwrap_or_default();
            let n = shared.allocate_pick_number();
            let badge = circled_badge(n);
            let rect = ppt.screen_rect.unwrap_or(ScreenRect {
                x: x - 48,
                y: y - 24,
                w: 96,
                h: 48,
            });
            if let Some(ov) = app.get_webview_window("overlay") {
                let _ = ov.emit(
                    "pen:picked",
                    serde_json::json!({ "n": n, "rect": rect, "mode": "ppt_element" }),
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
            let screenshots = save_blue_dual_paths(app, raw_ref, Some(rect), &[], &[], n, &cfg);
            let proc_meta = inspect_process(hit.pid, &cfg.app_source_map);
            let app_label = office_app_display_name(&proc_meta.exe_name, OfficeAppKind::PowerPoint);
            let first_line = ppt
                .text
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or("");
            let elem_label = if !first_line.is_empty() {
                truncate_chars(first_line, 20)
            } else if !ppt.shape_name.is_empty() {
                truncate_chars(&ppt.shape_name, 22)
            } else {
                ppt.shape_type.clone()
            };
            let chip_title = format!("{badge} Slide {} · {elem_label}", ppt.slide_index);
            let pres_badge = if !ppt.pres_name.is_empty() {
                ppt.pres_name.as_str()
            } else {
                hit.win_title.trim()
            };
            let chip_detail = format!(
                "{app_label} · {} ({})",
                truncate_chars(pres_badge, 22),
                ppt.shape_type
            );

            let mut lines = Vec::new();
            lines.push(format!(
                "[DSB-PICK #{n} badge={badge} kind=office_ppt_element app=\"{}\"]",
                proc_meta.exe_name
            ));
            lines.push(format!("office_app: {app_label}"));
            if !ppt.prog_id.is_empty() {
                lines.push(format!("office_prog_id: {}", ppt.prog_id));
            }
            lines.push(format!("window_hwnd: {}", hit.root_hwnd.0 as isize));
            if !ppt.full_name.is_empty() {
                lines.push(format!("office_document_path: {}", ppt.full_name));
            }
            lines.push(format!("ppt_presentation: {}", ppt.pres_name));
            lines.push(format!(
                "ppt_slide: {} / {}",
                ppt.slide_index, ppt.slide_count
            ));
            lines.push(format!(
                "ppt_shape: id={} name=\"{}\" type={}",
                ppt.shape_id, ppt.shape_name, ppt.shape_type
            ));
            if let Some(gid) = ppt.parent_group_id {
                lines.push(format!(
                    "ppt_parent_group: id={gid} name=\"{}\"",
                    ppt.parent_group_name
                ));
            }
            if !ppt.geometry.is_empty() {
                lines.push(format!("ppt_geometry: {}", ppt.geometry));
            }
            if !ppt.style.is_empty() {
                lines.push(format!("ppt_style: {}", ppt.style));
            }
            if !ppt.text.is_empty() {
                lines.push(format!("ppt_shape_text:\n{}", ppt.text));
            }
            let mut target_locator = format!(
                "{} | slide={} shape_id={} shape_name=\"{}\"",
                if ppt.full_name.is_empty() {
                    ppt.pres_name.as_str()
                } else {
                    ppt.full_name.as_str()
                },
                ppt.slide_index,
                ppt.shape_id,
                ppt.shape_name
            );
            if let Some(gid) = ppt.parent_group_id {
                target_locator.push_str(&format!(" parent_group_id={gid}"));
            }
            lines.extend(office::format_live_edit_guidance(
                "ppt",
                is_wps_exe(&proc_meta.exe_name),
                &target_locator,
            ));
            let win_rect = get_window_screen_rect(hit.root_hwnd);
            let mon = MonitorSpace::for_point(x, y, hit.root_hwnd);
            lines.extend(grounding::format_tap_grounding(
                hit.root_hwnd,
                win_rect,
                &mon,
                (x, y),
                rect,
                &ppt.shape_type,
                None,
            ));
            push_blue_dual_screenshot_lines(&mut lines, &screenshots);
            lines.push("[/DSB-PICK]".to_string());

            let capsule = CapsulePayload {
                summary: CapsuleQuoteSummary {
                    label: badge,
                    title: chip_title,
                    detail: chip_detail,
                    body: if ppt.text.is_empty() {
                        format!("{} ({})", ppt.shape_name, ppt.shape_type)
                    } else {
                        truncate_chars(&ppt.text, 120)
                    },
                },
                text: lines.join("\n"),
            };
            log::info!(
                "Committed PPT Element Pick #{n}: slide={} shape='{}' (id={}) screenshot={:?}",
                ppt.slide_index,
                ppt.shape_name,
                ppt.shape_id,
                screenshots.annotated
            );
            inject_capsule_into_bar(app, &capsule);
            true
        }
        OfficeAppKind::Word => false,
    }
}

pub(super) fn try_execute_office_drag_pick(
    app: &AppHandle,
    shared: &AppShared,
    points: &[(i32, i32)],
    pre_capture: Option<&RawScreenCapture>,
) -> bool {
    if points.len() < 2 {
        return false;
    }
    if !adapter_plugins::is_builtin_adapter_enabled("office") {
        return false;
    }
    let start = points[0];
    let end = *points.last().unwrap_or(&start);
    let mut min_x = start.0;
    let mut max_x = start.0;
    let mut min_y = start.1;
    let mut max_y = start.1;
    for &(px, py) in points {
        min_x = min_x.min(px);
        max_x = max_x.max(px);
        min_y = min_y.min(py);
        max_y = max_y.max(py);
    }
    let full_bbox = ScreenRect {
        x: min_x,
        y: min_y,
        w: (max_x - min_x).max(24),
        h: (max_y - min_y).max(18),
    };
    let full_center = (full_bbox.x + full_bbox.w / 2, full_bbox.y + full_bbox.h / 2);
    let gesture = classify_blue_gesture(points);
    let hit = [start, full_center, end]
        .into_iter()
        .find_map(|(px, py)| office::detect_office_canvas_at(px, py).filter(|h| h.in_canvas));
    let Some(hit) = hit else {
        return false;
    };

    let bbox = ScreenRect {
        x: start.0.min(end.0),
        y: start.1.min(end.1),
        w: (start.0 - end.0).abs().max(24),
        h: (start.1 - end.1).abs().max(18),
    };

    match hit.kind {
        OfficeAppKind::PowerPoint => {
            office::invalidate_ppt_hover_cache();
            // Left-button blue Box/Lasso multi-shape pick on PowerPoint / WPS Presentation
            // (Right-button red freehand doodle uses execute_red_screenshot_pick and stays untouched.)
            let is_lasso = gesture == BlueGestureKind::Lasso;
            let Some(multi) = office::pick_ppt_elements_in_rect_com(
                &shared.broker,
                hit.root_hwnd,
                full_bbox,
                points,
                is_lasso,
                hit.dpi_scale,
            ) else {
                return false;
            };
            let cfg = shared.config.lock().map(|c| c.clone()).unwrap_or_default();
            let n = shared.allocate_pick_number();
            let badge = circled_badge(n);
            let item_rects: Vec<ScreenRect> = multi
                .shapes
                .iter()
                .filter_map(|s| s.screen_rect)
                .collect();
            let union_rect = if item_rects.is_empty() {
                full_bbox
            } else {
                let ux1 = item_rects.iter().map(|r| r.x).min().unwrap_or(full_bbox.x);
                let uy1 = item_rects.iter().map(|r| r.y).min().unwrap_or(full_bbox.y);
                let ux2 = item_rects.iter().map(|r| r.x + r.w).max().unwrap_or(full_bbox.x + full_bbox.w);
                let uy2 = item_rects.iter().map(|r| r.y + r.h).max().unwrap_or(full_bbox.y + full_bbox.h);
                ScreenRect { x: ux1, y: uy1, w: (ux2 - ux1).max(12), h: (uy2 - uy1).max(12) }
            };

            if let Some(ov) = app.get_webview_window("overlay") {
                if multi.shapes.len() == 1 {
                    let _ = ov.emit(
                        "pen:picked",
                        serde_json::json!({ "n": n, "rect": union_rect, "mode": "ppt_element" }),
                    );
                } else {
                    let pts_json: Vec<serde_json::Value> = points
                        .iter()
                        .map(|&(px, py)| serde_json::json!({ "x": px, "y": py }))
                        .collect();
                    let _ = ov.emit(
                        "pen:picked",
                        serde_json::json!({
                            "n": n,
                            "mode": if is_lasso { "blue_lasso" } else { "blue_box" },
                            "color": "blue",
                            "strokes": pts_json,
                            "rect": union_rect,
                            "itemRects": item_rects,
                        }),
                    );
                }
            }

            let owned_cap;
            let raw_ref = match pre_capture {
                Some(r) => Some(r),
                None => {
                    owned_cap = capture_target_window_bitblt(
                        hit.root_hwnd,
                        union_rect.x + union_rect.w / 2,
                        union_rect.y + union_rect.h / 2,
                    )
                    .ok();
                    owned_cap.as_ref()
                }
            };
            let stroke_slice: &[(i32, i32)] = if is_lasso { points } else { &[] };
            let capture_items: &[ScreenRect] = if multi.shapes.len() > 1 { &item_rects } else { &[] };
            let screenshots = save_blue_dual_paths(
                app,
                raw_ref,
                Some(union_rect),
                capture_items,
                stroke_slice,
                n,
                &cfg,
            );
            let proc_meta = inspect_process(hit.pid, &cfg.app_source_map);
            let app_label = office_app_display_name(&proc_meta.exe_name, OfficeAppKind::PowerPoint);
            let pres_badge = if !multi.pres_name.is_empty() {
                multi.pres_name.as_str()
            } else {
                hit.win_title.trim()
            };
            let doc_id = if multi.full_name.is_empty() {
                multi.pres_name.as_str()
            } else {
                multi.full_name.as_str()
            };

            let mut lines = Vec::new();
            let count = multi.shapes.len();
            let (chip_title, chip_detail, chip_body, target_locator) = if count == 1 {
                let s = &multi.shapes[0];
                let first_line = s.text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
                let elem_label = if !first_line.is_empty() {
                    truncate_chars(first_line, 20)
                } else if !s.shape_name.is_empty() {
                    truncate_chars(&s.shape_name, 22)
                } else {
                    s.shape_type.clone()
                };
                lines.push(format!(
                    "[DSB-PICK #{n} badge={badge} kind=office_ppt_element app=\"{}\"]",
                    proc_meta.exe_name
                ));
                lines.push(format!("office_app: {app_label}"));
                if !multi.prog_id.is_empty() {
                    lines.push(format!("office_prog_id: {}", multi.prog_id));
                }
                lines.push(format!("window_hwnd: {}", hit.root_hwnd.0 as isize));
                if !multi.full_name.is_empty() {
                    lines.push(format!("office_document_path: {}", multi.full_name));
                }
                lines.push(format!("ppt_presentation: {}", multi.pres_name));
                lines.push(format!("ppt_slide: {} / {}", multi.slide_index, multi.slide_count));
                lines.push(format!(
                    "ppt_shape: id={} name=\"{}\" type={}",
                    s.shape_id, s.shape_name, s.shape_type
                ));
                if let Some(gid) = s.parent_group_id {
                    lines.push(format!("ppt_parent_group: id={gid} name=\"{}\"", s.parent_group_name));
                }
                if !s.geometry.is_empty() {
                    lines.push(format!("ppt_geometry: {}", s.geometry));
                }
                if !s.style.is_empty() {
                    lines.push(format!("ppt_style: {}", s.style));
                }
                if !s.text.is_empty() {
                    lines.push(format!("ppt_shape_text:
{}", s.text));
                }
                let loc = format!(
                    "{doc_id} | slide={} shape_id={} shape_name=\"{}\"",
                    multi.slide_index, s.shape_id, s.shape_name
                );
                (
                    format!("{badge} Slide {} · {elem_label}", multi.slide_index),
                    format!("{app_label} · {} ({})", truncate_chars(pres_badge, 22), s.shape_type),
                    if s.text.is_empty() { format!("{} ({})", s.shape_name, s.shape_type) } else { truncate_chars(&s.text, 120) },
                    loc,
                )
            } else {
                let gesture_label = if is_lasso { "lasso" } else { "box" };
                lines.push(format!(
                    "[DSB-PICK #{n} badge={badge} kind=office_ppt_group count={count} gesture={gesture_label} app=\"{}\"]",
                    proc_meta.exe_name
                ));
                lines.push(format!("office_app: {app_label}"));
                if !multi.prog_id.is_empty() {
                    lines.push(format!("office_prog_id: {}", multi.prog_id));
                }
                lines.push(format!("window_hwnd: {}", hit.root_hwnd.0 as isize));
                if !multi.full_name.is_empty() {
                    lines.push(format!("office_document_path: {}", multi.full_name));
                }
                lines.push(format!("ppt_presentation: {}", multi.pres_name));
                lines.push(format!("ppt_slide: {} / {}", multi.slide_index, multi.slide_count));
                lines.push(format!("ppt_selected_count: {count}"));
                lines.push("ppt_selected_shapes:".to_string());
                let mut id_list = Vec::with_capacity(count);
                let mut previews = Vec::new();
                for (idx, s) in multi.shapes.iter().enumerate() {
                    id_list.push(s.shape_id.to_string());
                    let one_line = s.text.replace(['\r', '\n'], " ").split_whitespace().collect::<Vec<_>>().join(" ");
                    if previews.len() < 3 {
                        let lbl = if !one_line.is_empty() {
                            truncate_chars(&one_line, 16)
                        } else {
                            truncate_chars(&s.shape_name, 16)
                        };
                        if !lbl.is_empty() {
                            previews.push(lbl);
                        }
                    }
                    let rc_str = s
                        .screen_rect
                        .map(|r| format!(" rect=({},{},{}x{})", r.x, r.y, r.w, r.h))
                        .unwrap_or_default();
                    let mut entry = format!(
                        "  [{}] id={} name=\"{}\" type={}{}",
                        idx + 1, s.shape_id, s.shape_name, s.shape_type, rc_str
                    );
                    if !s.geometry.is_empty() {
                        entry.push_str(&format!(" | {}", s.geometry));
                    }
                    if !s.style.is_empty() {
                        entry.push_str(&format!(" | {}", s.style));
                    }
                    if !one_line.is_empty() {
                        entry.push_str(&format!(" | text=\"{}\"", truncate_chars(&one_line, 160)));
                    }
                    lines.push(entry);
                }
                let loc = format!(
                    "{doc_id} | slide={} shape_ids=[{}]",
                    multi.slide_index,
                    id_list.join(",")
                );
                (
                    format!("{badge} Slide {} · {count} 个图形", multi.slide_index),
                    format!("{app_label} · {} (多选)", truncate_chars(pres_badge, 22)),
                    if previews.is_empty() { format!("{count} 个幻灯片图形") } else { previews.join(" · ") },
                    loc,
                )
            };

            lines.extend(office::format_live_edit_guidance(
                "ppt",
                is_wps_exe(&proc_meta.exe_name),
                &target_locator,
            ));
            let win_rect = get_window_screen_rect(hit.root_hwnd);
            let mon = MonitorSpace::for_point(full_center.0, full_center.1, hit.root_hwnd);
            lines.extend(grounding::format_drag_grounding(
                hit.root_hwnd,
                win_rect,
                &mon,
                start,
                end,
                union_rect,
            ));
            push_blue_dual_screenshot_lines(&mut lines, &screenshots);
            lines.push("[/DSB-PICK]".to_string());

            let capsule = CapsulePayload {
                summary: CapsuleQuoteSummary {
                    label: badge,
                    title: chip_title,
                    detail: chip_detail,
                    body: chip_body,
                },
                text: lines.join("
"),
            };
            log::info!(
                "Committed PPT Drag Pick #{n}: slide={} count={} gesture={:?} screenshot={:?}",
                multi.slide_index,
                count,
                gesture,
                screenshots.annotated
            );
            inject_capsule_into_bar(app, &capsule);
            true
        }
        OfficeAppKind::Word => {
            let uia_text = office::select_word_text_uia(hit.root_hwnd, start, end, true);
            let com_res = office::pick_word_text_com(
                &shared.broker,
                start.0,
                start.1,
                end.0,
                end.1,
                hit.dpi_scale,
            );
            let selected_text = com_res
                .as_ref()
                .map(|r| r.selected_text.trim())
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or(uia_text)
                .unwrap_or_default();

            let cfg = shared.config.lock().map(|c| c.clone()).unwrap_or_default();
            let n = shared.allocate_pick_number();
            let badge = circled_badge(n);
            if let Some(ov) = app.get_webview_window("overlay") {
                let _ = ov.emit(
                    "pen:picked",
                    serde_json::json!({ "n": n, "rect": bbox, "mode": "word_text" }),
                );
            }
            let owned_cap;
            let raw_ref = match pre_capture {
                Some(r) => Some(r),
                None => {
                    owned_cap = capture_target_window_bitblt(
                        hit.root_hwnd,
                        bbox.x + bbox.w / 2,
                        bbox.y + bbox.h / 2,
                    )
                    .ok();
                    owned_cap.as_ref()
                }
            };
            // Save clean rectangular box screenshot (NO red freehand squiggle!)
            let screenshots = save_blue_dual_paths(app, raw_ref, Some(bbox), &[], &[], n, &cfg);
            let proc_meta = inspect_process(hit.pid, &cfg.app_source_map);
            let app_label = office_app_display_name(&proc_meta.exe_name, OfficeAppKind::Word);

            let (prog_id, full_name, doc_name, page_num, para_text, range_start, range_end) =
                match com_res {
                    Some(r) => (
                        r.prog_id,
                        r.full_name,
                        r.doc_name,
                        r.page_number,
                        r.paragraph_text,
                        r.range_start,
                        r.range_end,
                    ),
                    None => (
                        String::new(),
                        String::new(),
                        hit.win_title.trim().to_string(),
                        String::new(),
                        String::new(),
                        None,
                        None,
                    ),
                };

            let single_line = selected_text
                .replace(['\r', '\n'], " ")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            let chip_title = if !single_line.is_empty() {
                format!("{badge} 「{}」", truncate_chars(&single_line, 20))
            } else {
                format!("{badge} {} 选区", truncate_chars(&doc_name, 18))
            };
            let doc_badge = if !doc_name.is_empty() {
                doc_name.as_str()
            } else {
                hit.win_title.trim()
            };
            let chip_detail = if !page_num.is_empty() {
                format!(
                    "{app_label} · {} · P{page_num}",
                    truncate_chars(doc_badge, 20)
                )
            } else {
                format!("{app_label} · {}", truncate_chars(doc_badge, 24))
            };

            let mut lines = Vec::new();
            lines.push(format!(
                "[DSB-PICK #{n} badge={badge} kind=office_word_text app=\"{}\"]",
                proc_meta.exe_name
            ));
            lines.push(format!("office_app: {app_label}"));
            if !prog_id.is_empty() {
                lines.push(format!("office_prog_id: {prog_id}"));
            }
            lines.push(format!("window_hwnd: {}", hit.root_hwnd.0 as isize));
            if !full_name.is_empty() {
                lines.push(format!("office_document_path: {full_name}"));
            }
            lines.push(format!("word_document: {doc_name}"));
            if !page_num.is_empty() {
                lines.push(format!("word_page: {page_num}"));
            }
            if let (Some(rs), Some(re)) = (range_start, range_end) {
                lines.push(format!("word_range_offsets: {rs}..{re}"));
            }
            if !selected_text.is_empty() {
                lines.push(format!("word_selected_text:\n{selected_text}"));
            } else {
                lines.push(
                    "word_selected_text: (未读取到文本字符，可能划选在空白/图片区域，请参考截图)"
                        .to_string(),
                );
            }
            if !para_text.is_empty() && para_text != selected_text {
                lines.push(format!("word_paragraph_context:\n{para_text}"));
            }
            let doc_id = if full_name.is_empty() {
                doc_name.as_str()
            } else {
                full_name.as_str()
            };
            let target_locator = match (range_start, range_end) {
                (Some(rs), Some(re)) => format!("{doc_id} | range={rs}..{re}"),
                _ => doc_id.to_string(),
            };
            lines.extend(office::format_live_edit_guidance(
                "word",
                is_wps_exe(&proc_meta.exe_name),
                &target_locator,
            ));
            let win_rect = get_window_screen_rect(hit.root_hwnd);
            let mon = MonitorSpace::for_point(start.0, start.1, hit.root_hwnd);
            lines.extend(grounding::format_drag_grounding(
                hit.root_hwnd,
                win_rect,
                &mon,
                start,
                end,
                bbox,
            ));
            push_blue_dual_screenshot_lines(&mut lines, &screenshots);
            lines.push("[/DSB-PICK]".to_string());

            let capsule = CapsulePayload {
                summary: CapsuleQuoteSummary {
                    label: badge,
                    title: chip_title,
                    detail: chip_detail,
                    body: if !single_line.is_empty() {
                        truncate_chars(&single_line, 120)
                    } else {
                        format!("{app_label} — {}", truncate_chars(doc_badge, 80))
                    },
                },
                text: lines.join("\n"),
            };
            log::info!(
                "Committed Word Text Pick #{n}: chars={} range={:?}..{:?} screenshot={:?}",
                selected_text.chars().count(),
                range_start,
                range_end,
                screenshots.annotated
            );
            inject_capsule_into_bar(app, &capsule);
            true
        }
        OfficeAppKind::Excel => {
            // For freehand Lasso circles, start and end may be adjacent; span the full stroke bbox.
            let (ex_p1, ex_p2, ex_fallback_rect) = if gesture == BlueGestureKind::Lasso {
                (
                    (full_bbox.x + 2, full_bbox.y + 2),
                    (full_bbox.x + full_bbox.w - 2, full_bbox.y + full_bbox.h - 2),
                    full_bbox,
                )
            } else {
                (start, end, bbox)
            };
            let Some(ex) = office::pick_excel_range_com(
                &shared.broker,
                hit.root_hwnd,
                ex_p1.0,
                ex_p1.1,
                ex_p2.0,
                ex_p2.1,
                hit.dpi_scale,
            ) else {
                return false;
            };
            let cfg = shared.config.lock().map(|c| c.clone()).unwrap_or_default();
            let n = shared.allocate_pick_number();
            let badge = circled_badge(n);
            let rect = ex.screen_rect.unwrap_or(ex_fallback_rect);
            if let Some(ov) = app.get_webview_window("overlay") {
                let _ = ov.emit(
                    "pen:picked",
                    serde_json::json!({ "n": n, "rect": rect, "mode": "excel_box" }),
                );
            }
            let owned_cap;
            let raw_ref = match pre_capture {
                Some(r) => Some(r),
                None => {
                    owned_cap = capture_target_window_bitblt(
                        hit.root_hwnd,
                        rect.x + rect.w / 2,
                        rect.y + rect.h / 2,
                    )
                    .ok();
                    owned_cap.as_ref()
                }
            };
            // Save clean rectangular box screenshot (NO red freehand squiggle!)
            let screenshots = save_blue_dual_paths(app, raw_ref, Some(rect), &[], &[], n, &cfg);
            let proc_meta = inspect_process(hit.pid, &cfg.app_source_map);
            let app_label = office_app_display_name(&proc_meta.exe_name, OfficeAppKind::Excel);
            let range_ref = if ex.sheet.is_empty() {
                ex.address.clone()
            } else {
                format!("{}!{}", ex.sheet, ex.address)
            };
            let chip_title = if ex.is_range {
                format!("{badge} {range_ref} ({}×{})", ex.rows, ex.cols)
            } else {
                format!("{badge} {range_ref}")
            };
            let wb_badge = if !ex.workbook_name.is_empty() {
                ex.workbook_name.as_str()
            } else {
                hit.win_title.trim()
            };
            let chip_detail = format!("{app_label} · {}", truncate_chars(wb_badge, 26));

            let mut lines = Vec::new();
            lines.push(format!(
                "[DSB-PICK #{n} badge={badge} kind=office_excel_range app=\"{}\"]",
                proc_meta.exe_name
            ));
            lines.push(format!("office_app: {app_label}"));
            if !ex.prog_id.is_empty() {
                lines.push(format!("office_prog_id: {}", ex.prog_id));
            }
            lines.push(format!("window_hwnd: {}", hit.root_hwnd.0 as isize));
            if !ex.full_name.is_empty() {
                lines.push(format!("office_document_path: {}", ex.full_name));
            }
            lines.push(format!("office_workbook: {}", ex.workbook_name));
            lines.push(format!("excel_sheet: {}", ex.sheet));
            lines.push(format!(
                "excel_address: {} ({} rows × {} cols)",
                ex.address, ex.rows, ex.cols
            ));
            if !ex.table_preview.is_empty() {
                lines.push(format!("excel_table_preview:\n{}", ex.table_preview));
            }
            if !ex.formulas_preview.is_empty() {
                lines.push(format!("excel_formulas: {}", ex.formulas_preview));
            }
            let target_locator = if ex.full_name.is_empty() {
                format!("{} | {range_ref}", ex.workbook_name)
            } else {
                format!("{} | {range_ref}", ex.full_name)
            };
            lines.extend(office::format_live_edit_guidance(
                "excel",
                is_wps_exe(&proc_meta.exe_name),
                &target_locator,
            ));
            let win_rect = get_window_screen_rect(hit.root_hwnd);
            let mon = MonitorSpace::for_point(start.0, start.1, hit.root_hwnd);
            lines.extend(grounding::format_drag_grounding(
                hit.root_hwnd,
                win_rect,
                &mon,
                start,
                end,
                rect,
            ));
            push_blue_dual_screenshot_lines(&mut lines, &screenshots);
            lines.push("[/DSB-PICK]".to_string());

            let capsule = CapsulePayload {
                summary: CapsuleQuoteSummary {
                    label: badge,
                    title: chip_title,
                    detail: chip_detail,
                    body: format!("{range_ref} ({}×{})", ex.rows, ex.cols),
                },
                text: lines.join("\n"),
            };
            log::info!(
                "Committed Excel Range Pick #{n}: ref='{range_ref}' ({}x{}) screenshot={:?}",
                ex.rows,
                ex.cols,
                screenshots.annotated
            );
            inject_capsule_into_bar(app, &capsule);
            true
        }
    }
}

