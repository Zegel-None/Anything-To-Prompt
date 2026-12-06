use super::*;
use crate::pick::adapters::{excel_com, ppt_com, word_com};

/// Single-source gesture resolver for Office / WPS blue drags:
/// strictly reuses the backend `locked_gesture` from live `pen:stroke` emissions when provided.
pub(super) fn resolve_office_drag_gesture(
    points: &[(i32, i32)],
    locked_gesture: Option<BlueGestureKind>,
) -> BlueGestureKind {
    locked_gesture.unwrap_or_else(|| classify_blue_gesture(points))
}

/// Computes Excel drag start/end sample points and fallback bounding rect honoring `gesture`.
/// Touch-inclusive for both gestures: `Lasso` spans exact `full_bbox` corners without inward inset,
/// and `Box` normalizes `(start, end)` to top-left / bottom-right corners.
pub(super) fn resolve_excel_drag_endpoints(
    start: (i32, i32),
    end: (i32, i32),
    full_bbox: ScreenRect,
    bbox: ScreenRect,
    gesture: BlueGestureKind,
) -> ((i32, i32), (i32, i32), ScreenRect) {
    if gesture == BlueGestureKind::Lasso {
        (
            (full_bbox.x, full_bbox.y),
            (full_bbox.x + full_bbox.w, full_bbox.y + full_bbox.h),
            full_bbox,
        )
    } else {
        (
            (start.0.min(end.0), start.1.min(end.1)),
            (start.0.max(end.0), start.1.max(end.1)),
            bbox,
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_picked_with_geometry(
    app: &AppHandle,
    n: usize,
    capsule_id: &str,
    root_hwnd: HWND,
    target_pid: u32,
    mode: &str,
    rect: ScreenRect,
    geometry: Option<&CapturedGeometry>,
) {
    let mut payload = serde_json::json!({
        "n": n,
        "mode": mode,
        "rect": rect,
    });
    if let Some(geom) = geometry {
        payload["geometry"] = serde_json::to_value(geom).unwrap_or(serde_json::Value::Null);
    }
    emit_overlay_picked(app, payload, capsule_id, root_hwnd, target_pid);
}

#[allow(clippy::too_many_arguments)]
fn build_excel_floating_capsule(
    n: usize,
    f: &excel_com::ExcelFloatingObjectPick,
    proc_meta: &process::ProcessMetadata,
    root_hwnd: HWND,
    win_rect: ScreenRect,
    win_title: &str,
    mon: &MonitorSpace,
    anchor_pt: (i32, i32),
    drag_span: Option<((i32, i32), (i32, i32))>,
    screenshots: &DualCapturePaths,
) -> (CapsulePayload, serde_json::Value) {
    let badge = circled_badge(n);
    let app_label = office_app_display_name(&proc_meta.exe_name, OfficeAppKind::Excel);
    let kind_str = match f.kind {
        excel_com::ExcelFloatingKind::Chart => "chart",
        excel_com::ExcelFloatingKind::Shape => "shape",
    };
    let wb_badge = if !f.workbook_name.is_empty() {
        f.workbook_name.as_str()
    } else {
        win_title.trim()
    };
    let kind_zh = match f.kind {
        excel_com::ExcelFloatingKind::Chart => {
            if !f.chart_type_name.is_empty() {
                f.chart_type_name.as_str()
            } else {
                "图表"
            }
        }
        excel_com::ExcelFloatingKind::Shape => {
            if !f.shape_type.is_empty() {
                f.shape_type.as_str()
            } else {
                "浮动图形"
            }
        }
    };
    let chip_title = format!("{badge} {}", truncate_chars(&f.display_name, 26));
    let chip_detail = format!(
        "{app_label} · {} ({})",
        truncate_chars(wb_badge, 22),
        truncate_chars(kind_zh, 18)
    );
    let body = if !f.source_ranges.is_empty() {
        format!(
            "{} · 数据源 {}",
            f.display_name,
            truncate_chars(&f.source_ranges.join(", "), 80)
        )
    } else if !f.text.trim().is_empty() {
        truncate_chars(f.text.trim(), 120)
    } else {
        format!("{} ({kind_zh})", f.display_name)
    };

    let mut lines = Vec::new();
    lines.push(format!(
        "[DSB-PICK #{n} badge={badge} kind=office_excel_floating app=\"{}\"]",
        proc_meta.exe_name
    ));
    lines.push(format!("office_app: {app_label}"));
    if !f.prog_id.is_empty() {
        lines.push(format!("office_prog_id: {}", f.prog_id));
    }
    lines.push(format!("window_hwnd: {}", root_hwnd.0 as isize));
    if !f.full_name.is_empty() {
        lines.push(format!("office_document_path: {}", f.full_name));
    }
    if !f.workbook_name.is_empty() {
        lines.push(format!("office_workbook: {}", f.workbook_name));
    }
    if !f.sheet.is_empty() {
        lines.push(format!("excel_sheet: {}", f.sheet));
    }
    lines.push(format!("excel_floating_kind: {kind_str}"));
    lines.push(format!(
        "excel_floating_object: id={} name=\"{}\" type={}",
        f.shape_id, f.object_name, f.shape_type
    ));
    if !f.chart_title.is_empty() {
        lines.push(format!("excel_chart_title: {}", f.chart_title));
    }
    if !f.chart_type_name.is_empty() {
        lines.push(format!("excel_chart_type: {}", f.chart_type_name));
    }
    if !f.source_ranges.is_empty() {
        lines.push(format!(
            "excel_chart_source_ranges: {}",
            f.source_ranges.join(", ")
        ));
    }
    if !f.series.is_empty() {
        lines.push(format!("excel_chart_series ({}):", f.series.len()));
        for (idx, s) in f.series.iter().take(12).enumerate() {
            lines.push(format!(
                "  [{}] name=\"{}\" formula={}",
                idx + 1,
                truncate_chars(&s.name, 48),
                truncate_chars(&s.formula, 160)
            ));
        }
    }
    if !f.text.trim().is_empty() {
        lines.push(format!("excel_shape_text:\n{}", truncate_chars(f.text.trim(), 1200)));
    }
    if !f.top_left_cell.is_empty() || !f.bottom_right_cell.is_empty() {
        lines.push(format!(
            "excel_anchor_cells: {}..{}",
            f.top_left_cell, f.bottom_right_cell
        ));
    }
    let doc_id = if f.full_name.is_empty() {
        f.workbook_name.as_str()
    } else {
        f.full_name.as_str()
    };
    let target_locator = format!("{doc_id} | {}!{}", f.sheet, f.object_name);
    lines.extend(office::format_live_edit_guidance(
        "excel",
        is_wps_exe(&proc_meta.exe_name),
        &target_locator,
    ));
    if let Some((start, end)) = drag_span {
        lines.extend(grounding::format_drag_grounding(
            root_hwnd,
            win_rect,
            mon,
            start,
            end,
            f.screen_rect,
        ));
    } else {
        lines.extend(grounding::format_tap_grounding(
            root_hwnd,
            win_rect,
            mon,
            anchor_pt,
            f.screen_rect,
            if f.kind == excel_com::ExcelFloatingKind::Chart {
                "ExcelChart"
            } else {
                "ExcelShape"
            },
            None,
        ));
    }
    push_blue_dual_screenshot_lines(&mut lines, screenshots);
    lines.push("[/DSB-PICK]".to_string());

    let mut capsule = CapsulePayload {
        summary: CapsuleQuoteSummary {
            label: badge,
            title: chip_title,
            detail: chip_detail.clone(),
            body,
        },
        text: lines.join("\n"),
    };
    let mut meta = serde_json::json!({
        "displayName": f.display_name,
        "subtitle": chip_detail,
        "geometry": serde_json::to_value(&f.geometry).unwrap_or(serde_json::Value::Null),
    });
    let base_hint = cua_bridge::build_cua_target_hint_for_region(
        proc_meta.pid,
        root_hwnd.0 as isize,
        f.screen_rect,
        Some(anchor_pt),
        Some(win_rect),
        if f.kind == excel_com::ExcelFloatingKind::Chart {
            "ExcelChart"
        } else {
            "ExcelShape"
        },
        &f.display_name,
    );
    attach_cua_target_to_capsule(&mut capsule, base_hint, &[], mon.dpi_scale as f32, &mut meta);
    (capsule, meta)
}

#[allow(clippy::too_many_arguments)]
fn emit_excel_floating_pick(
    app: &AppHandle,
    shared: &AppShared,
    hit: &office::OfficeCanvasHit,
    f: &excel_com::ExcelFloatingObjectPick,
    pre_capture: Option<&RawScreenCapture>,
    anchor_pt: (i32, i32),
    drag_span: Option<((i32, i32), (i32, i32))>,
) {
    let cfg = shared.config.lock().map(|c| c.clone()).unwrap_or_default();
    let n = shared.allocate_pick_number();
    let capsule_id = next_pick_capsule_id(n);
    emit_picked_with_geometry(
        app,
        n,
        &capsule_id,
        hit.root_hwnd,
        hit.pid,
        "excel_floating",
        f.screen_rect,
        Some(&f.geometry),
    );
    let owned_cap;
    let raw_ref = match pre_capture {
        Some(r) => Some(r),
        None => {
            owned_cap = capture_target_window_bitblt(hit.root_hwnd, anchor_pt.0, anchor_pt.1).ok();
            owned_cap.as_ref()
        }
    };
    let screenshots = save_blue_dual_paths(app, raw_ref, Some(f.screen_rect), &[], &[], n, &cfg);
    let proc_meta = inspect_process(hit.pid, &cfg.app_source_map);
    let win_rect = get_window_screen_rect(hit.root_hwnd);
    let mon = MonitorSpace::for_point(anchor_pt.0, anchor_pt.1, hit.root_hwnd);
    let (capsule, meta) = build_excel_floating_capsule(
        n,
        f,
        &proc_meta,
        hit.root_hwnd,
        win_rect,
        &hit.win_title,
        &mon,
        anchor_pt,
        drag_span,
        &screenshots,
    );
    log::info!(
        "Committed Excel Floating Pick #{n}: kind={:?} displayName='{}' rect=({},{},{}x{}) screenshot={:?}",
        f.kind,
        f.display_name,
        f.screen_rect.x,
        f.screen_rect.y,
        f.screen_rect.w,
        f.screen_rect.h,
        screenshots.annotated
    );
    inject_capsule_into_bar_with_meta(app, &capsule, Some(&capsule_id), Some(meta));
}

#[allow(clippy::too_many_arguments)]
pub(super) fn build_word_page_capsule(
    n: usize,
    page: &word_com::WordPageProbeResult,
    proc_meta: &process::ProcessMetadata,
    root_hwnd: HWND,
    win_rect: ScreenRect,
    win_title: &str,
    mon: &MonitorSpace,
    tap_pt: (i32, i32),
    screenshots: &DualCapturePaths,
) -> (CapsulePayload, serde_json::Value) {
    let badge = circled_badge(n);
    let app_label = office_app_display_name(&proc_meta.exe_name, OfficeAppKind::Word);
    let adapter_out = word_com::page_probe_to_adapter_output(page, &proc_meta.exe_name);
    let doc_badge = if !page.doc_name.is_empty() {
        page.doc_name.as_str()
    } else {
        win_title.trim()
    };
    let chip_detail = if page.page_count > 0 {
        format!(
            "{app_label} · {} ({}/{})",
            truncate_chars(doc_badge, 20),
            page.page_number,
            page.page_count
        )
    } else {
        format!("{app_label} · {}", truncate_chars(doc_badge, 24))
    };
    let body = if page.is_blank_page {
        format!("{} ({}×{})", page.display_name, page.page_rect.w, page.page_rect.h)
    } else {
        let preview = page
            .page_text
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("");
        if preview.is_empty() {
            format!("{} ({}×{})", page.display_name, page.page_rect.w, page.page_rect.h)
        } else {
            truncate_chars(preview, 110)
        }
    };

    let mut lines = Vec::new();
    lines.push(format!(
        "[DSB-PICK #{n} badge={badge} kind=office_word_page app=\"{}\"]",
        proc_meta.exe_name
    ));
    lines.push(format!("office_app: {app_label}"));
    if !page.prog_id.is_empty() {
        lines.push(format!("office_prog_id: {}", page.prog_id));
    }
    lines.push(format!("window_hwnd: {}", root_hwnd.0 as isize));
    for line in &adapter_out.lines {
        lines.push(line.clone());
    }
    lines.extend(grounding::format_tap_grounding(
        root_hwnd,
        win_rect,
        mon,
        tap_pt,
        page.page_rect,
        if page.is_blank_page {
            "WordBlankPage"
        } else {
            "WordPage"
        },
        None,
    ));
    push_blue_dual_screenshot_lines(&mut lines, screenshots);
    lines.push("[/DSB-PICK]".to_string());

    let mut capsule = CapsulePayload {
        summary: CapsuleQuoteSummary {
            label: badge.clone(),
            title: format!("{badge} {}", page.display_name),
            detail: chip_detail.clone(),
            body,
        },
        text: lines.join("\n"),
    };
    let mut meta = serde_json::json!({
        "displayName": page.display_name,
        "subtitle": chip_detail,
        "geometry": serde_json::to_value(&page.geometry).unwrap_or(serde_json::Value::Null),
    });
    let base_hint = cua_bridge::build_cua_target_hint_for_region(
        proc_meta.pid,
        root_hwnd.0 as isize,
        page.page_rect,
        Some(tap_pt),
        Some(win_rect),
        "WordPage",
        &page.display_name,
    );
    attach_cua_target_to_capsule(
        &mut capsule,
        base_hint,
        std::slice::from_ref(&adapter_out),
        mon.dpi_scale as f32,
        &mut meta,
    );
    (capsule, meta)
}

fn push_ppt_shape_rich_details(
    lines: &mut Vec<String>,
    shape: &ppt_com::PptShapeNode,
    hit_table_cell: Option<&ppt_com::PptTableCell>,
) {
    if let Some(gid) = shape.parent_group_id {
        lines.push(format!(
            "ppt_parent_group: id={gid} name=\"{}\"",
            shape.parent_group_name
        ));
    }
    if !shape.group_path.is_empty() {
        lines.push(format!(
            "ppt_group_path (depth={}): {}",
            shape.group_depth,
            shape.group_path.join(" > ")
        ));
    }
    if let Some(cell) = hit_table_cell {
        lines.push(format!(
            "ppt_table_cell: row={} col={} rect=({},{},{}x{}) text=\"{}\"",
            cell.row,
            cell.col,
            cell.rect.x,
            cell.rect.y,
            cell.rect.w,
            cell.rect.h,
            truncate_chars(cell.text.trim(), 200)
        ));
    }
    if !shape.smart_art_nodes.is_empty() {
        lines.push(format!(
            "ppt_smart_art_nodes ({}):",
            shape.smart_art_nodes.len()
        ));
        for node in shape.smart_art_nodes.iter().take(24) {
            lines.push(format!(
                "  [L{}] {}",
                node.level,
                truncate_chars(node.text.trim(), 120)
            ));
        }
    }
    if let Some(ref ch) = shape.chart_info {
        lines.push(format!(
            "ppt_chart: title=\"{}\" type=\"{}\" series={}",
            ch.title,
            ch.chart_type,
            ch.series.len()
        ));
        for (idx, s) in ch.series.iter().take(12).enumerate() {
            lines.push(format!(
                "  [{}] name=\"{}\" formula={}",
                idx + 1,
                truncate_chars(&s.name, 48),
                truncate_chars(&s.formula, 160)
            ));
        }
    }
    if !shape.geometry_desc.is_empty() {
        lines.push(format!("ppt_geometry: {}", shape.geometry_desc));
    }
    if !shape.style.is_empty() {
        lines.push(format!("ppt_style: {}", shape.style));
    }
    if !shape.text.is_empty() {
        lines.push(format!("ppt_shape_text:\n{}", shape.text));
    }
}

fn push_ppt_slide_notes_and_thumbs(
    lines: &mut Vec<String>,
    notes_text: &str,
    thumbnail_slides: &[i32],
) {
    if !notes_text.trim().is_empty() {
        lines.push(format!(
            "ppt_speaker_notes:\n{}",
            truncate_chars(notes_text.trim(), 1200)
        ));
    }
    if !thumbnail_slides.is_empty() {
        let nums: Vec<String> = thumbnail_slides.iter().map(|i| i.to_string()).collect();
        lines.push(format!("ppt_thumbnail_slides: [{}]", nums.join(", ")));
    }
}

pub(super) fn try_execute_office_tap_pick(
    app: &AppHandle,
    shared: &AppShared,
    x: i32,
    y: i32,
    pre_capture: Option<&RawScreenCapture>,
    allow_background: bool,
) -> bool {
    let Some(hit) = office::detect_office_canvas_at(x, y) else {
        return false;
    };
    if !hit.in_canvas {
        return false;
    }

    match hit.kind {
        OfficeAppKind::Excel => {
            let Some(outcome) = excel_com::pick_excel_at(
                &shared.broker,
                hit.root_hwnd,
                Some(hit.pid),
                &hit.exe_name,
                x,
                y,
                hit.dpi_scale,
            ) else {
                return false;
            };
            match outcome {
                excel_com::ExcelPickOutcome::Floating(f) => {
                    emit_excel_floating_pick(app, shared, &hit, &f, pre_capture, (x, y), None);
                    true
                }
                excel_com::ExcelPickOutcome::CellOrRange(ex) => {
                    let cfg = shared.config.lock().map(|c| c.clone()).unwrap_or_default();
                    let n = shared.allocate_pick_number();
                    let capsule_id = next_pick_capsule_id(n);
                    let badge = circled_badge(n);
                    let rect = ex.screen_rect.unwrap_or(ScreenRect {
                        x: x - 42,
                        y: y - 13,
                        w: 84,
                        h: 26,
                    });
                    let geometry = ex
                        .geometry
                        .clone()
                        .unwrap_or(CapturedGeometry::Rect { rect });
                    emit_picked_with_geometry(
                        app,
                        n,
                        &capsule_id,
                        hit.root_hwnd,
                        hit.pid,
                        "excel_cell",
                        rect,
                        Some(&geometry),
                    );
                    let owned_cap;
                    let raw_ref = match pre_capture {
                        Some(r) => Some(r),
                        None => {
                            owned_cap = capture_target_window_bitblt(hit.root_hwnd, x, y).ok();
                            owned_cap.as_ref()
                        }
                    };
                    let screenshots =
                        save_blue_dual_paths(app, raw_ref, Some(rect), &[], &[], n, &cfg);
                    let proc_meta = inspect_process(hit.pid, &cfg.app_source_map);
                    let app_label =
                        office_app_display_name(&proc_meta.exe_name, OfficeAppKind::Excel);
                    let cell_ref = if !ex.display_name.is_empty() {
                        ex.display_name.clone()
                    } else {
                        excel_com::format_excel_cell_display_name(&ex.sheet, &ex.address)
                    };
                    let full_target_ref = if ex.sheet.is_empty() {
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
                        format!("{} | {full_target_ref}", ex.workbook_name)
                    } else {
                        format!("{} | {full_target_ref}", ex.full_name)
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

                    let mut capsule = CapsulePayload {
                        summary: CapsuleQuoteSummary {
                            label: badge,
                            title: chip_title,
                            detail: chip_detail.clone(),
                            body: format!("{cell_ref} = {}", ex.display_text),
                        },
                        text: lines.join("\n"),
                    };
                    let mut meta = serde_json::json!({
                        "displayName": cell_ref,
                        "subtitle": chip_detail,
                        "geometry": serde_json::to_value(&geometry).unwrap_or(serde_json::Value::Null),
                    });
                    let base_hint = cua_bridge::build_cua_target_hint_for_region(
                        proc_meta.pid,
                        hit.root_hwnd.0 as isize,
                        rect,
                        Some((x, y)),
                        Some(win_rect),
                        "ExcelCell",
                        &cell_ref,
                    );
                    attach_cua_target_to_capsule(
                        &mut capsule,
                        base_hint,
                        &[],
                        mon.dpi_scale as f32,
                        &mut meta,
                    );
                    log::info!(
                        "Committed Excel Cell Pick #{n}: ref='{cell_ref}' val='{}' screenshot={:?}",
                        truncate_chars(&ex.display_text, 40),
                        screenshots.annotated
                    );
                    inject_capsule_into_bar_with_meta(app, &capsule, Some(&capsule_id), Some(meta));
                    true
                }
            }
        }
        OfficeAppKind::PowerPoint => {
            let win_rect = get_window_screen_rect(hit.root_hwnd);
            // Outside cached slide bounds (thumbnails / notes bar / chrome): do NOT self-destruct
            // the valid PPT cache; yield immediately to `pick/mod.rs` symmetric `office_subband`!
            if ppt_com::is_point_outside_cached_ppt_slide(
                hit.root_hwnd,
                win_rect,
                hit.dpi_scale,
                x,
                y,
            ) {
                return false;
            }

            let Some(outcome) = ppt_com::probe_ppt_at(
                &shared.broker,
                hit.root_hwnd,
                hit.pid,
                &hit.exe_name,
                win_rect,
                hit.canvas_rect,
                hit.dpi_scale,
                x,
                y,
            ) else {
                if let Some((slide_index, slide_rect, display_name)) =
                    ppt_com::cached_ppt_slide_at(hit.root_hwnd, win_rect, hit.dpi_scale, x, y)
                {
                    if !allow_background {
                        log::info!(
                            "Tap pick on PPT slide background ignored before 1s dwell at ({x},{y}): slide={slide_index}"
                        );
                        emit_pick_toast(app, "在背景停留 1 秒后可点选 · 或拖拽涂鸦");
                        return true;
                    }
                    let cfg = shared.config.lock().map(|c| c.clone()).unwrap_or_default();
                    let n = shared.allocate_pick_number();
                    let capsule_id = next_pick_capsule_id(n);
                    let badge = circled_badge(n);
                    let geom = CapturedGeometry::Rect { rect: slide_rect };
                    emit_picked_with_geometry(
                        app,
                        n,
                        &capsule_id,
                        hit.root_hwnd,
                        hit.pid,
                        "ppt_slide_bg",
                        slide_rect,
                        Some(&geom),
                    );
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
                        format!("{display_name} · 幻灯片背景")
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
                    let detail =
                        format!("{app_label} · {}", truncate_chars(hit.win_title.trim(), 26));
                    let mut capsule = CapsulePayload {
                        summary: CapsuleQuoteSummary {
                            label: badge.clone(),
                            title: truncate_chars(&format!("{badge} {slide_tag}"), 44),
                            detail: detail.clone(),
                            body: format!("{slide_tag} ({}x{})", slide_rect.w, slide_rect.h),
                        },
                        text: lines.join("\n"),
                    };
                    let mut meta = serde_json::json!({
                        "displayName": display_name,
                        "subtitle": detail,
                        "geometry": serde_json::to_value(&geom).unwrap_or(serde_json::Value::Null),
                    });
                    let base_hint = cua_bridge::build_cua_target_hint_for_region(
                        proc_meta.pid,
                        hit.root_hwnd.0 as isize,
                        slide_rect,
                        Some((x, y)),
                        Some(win_rect),
                        "SlideBackground",
                        &display_name,
                    );
                    attach_cua_target_to_capsule(
                        &mut capsule,
                        base_hint,
                        &[],
                        mon.dpi_scale as f32,
                        &mut meta,
                    );
                    inject_capsule_into_bar_with_meta(app, &capsule, Some(&capsule_id), Some(meta));
                    return true;
                }
                return false;
            };

            if outcome.is_background && !allow_background {
                log::info!(
                    "Tap pick on PPT slide background/backdrop ignored before 1s dwell at ({x},{y}): slide={}",
                    outcome.slide_index
                );
                emit_pick_toast(app, "在背景停留 1 秒后可点选 · 或拖拽涂鸦");
                return true;
            }

            let cfg = shared.config.lock().map(|c| c.clone()).unwrap_or_default();
            let n = shared.allocate_pick_number();
            let capsule_id = next_pick_capsule_id(n);
            let badge = circled_badge(n);
            let rect = outcome.rect;
            let mode = if outcome.hit_shape.is_none() {
                "ppt_slide_bg"
            } else {
                "ppt_element"
            };
            emit_picked_with_geometry(
                app,
                n,
                &capsule_id,
                hit.root_hwnd,
                hit.pid,
                mode,
                rect,
                Some(&outcome.geometry),
            );

            let owned_cap;
            let raw_ref = match pre_capture {
                Some(r) => Some(r),
                None => {
                    owned_cap = capture_target_window_bitblt(hit.root_hwnd, x, y).ok();
                    owned_cap.as_ref()
                }
            };
            let screenshots = if is_conformal_geometry(&outcome.geometry) {
                save_geometry_dual_paths(
                    app,
                    raw_ref,
                    &outcome.geometry,
                    n,
                    CaptureAnnotationColor::Blue,
                    &cfg,
                )
            } else {
                save_blue_dual_paths(app, raw_ref, Some(rect), &[], &[], n, &cfg)
            };
            let proc_meta = inspect_process(hit.pid, &cfg.app_source_map);
            let app_label =
                office_app_display_name(&proc_meta.exe_name, OfficeAppKind::PowerPoint);
            let pres_badge = if !outcome.pres_name.is_empty() {
                outcome.pres_name.as_str()
            } else {
                hit.win_title.trim()
            };
            let doc_id = if outcome.full_name.is_empty() {
                outcome.pres_name.as_str()
            } else {
                outcome.full_name.as_str()
            };
            let mon = MonitorSpace::for_point(x, y, hit.root_hwnd);

            let mut lines = Vec::new();
            let (chip_title, chip_detail, chip_body, role_for_grounding, target_locator) =
                if let Some(ref shape) = outcome.hit_shape {
                    let first_line = outcome
                        .hit_table_cell
                        .as_ref()
                        .map(|c| c.text.trim())
                        .filter(|s| !s.is_empty())
                        .or_else(|| {
                            shape
                                .text
                                .lines()
                                .map(str::trim)
                                .find(|l| !l.is_empty())
                        })
                        .unwrap_or("");
                    let elem_label = if !first_line.is_empty() {
                        truncate_chars(first_line, 20)
                    } else if !shape.shape_name.is_empty() {
                        truncate_chars(&shape.shape_name, 22)
                    } else {
                        shape.shape_type.clone()
                    };
                    lines.push(format!(
                        "[DSB-PICK #{n} badge={badge} kind=office_ppt_element app=\"{}\"]",
                        proc_meta.exe_name
                    ));
                    lines.push(format!("office_app: {app_label}"));
                    if !outcome.prog_id.is_empty() {
                        lines.push(format!("office_prog_id: {}", outcome.prog_id));
                    }
                    lines.push(format!("window_hwnd: {}", hit.root_hwnd.0 as isize));
                    if !outcome.full_name.is_empty() {
                        lines.push(format!("office_document_path: {}", outcome.full_name));
                    }
                    lines.push(format!("ppt_presentation: {}", outcome.pres_name));
                    lines.push(format!(
                        "ppt_slide: {} / {}",
                        outcome.slide_index, outcome.slide_count
                    ));
                    lines.push(format!(
                        "ppt_shape: id={} name=\"{}\" type={}",
                        shape.shape_id, shape.shape_name, shape.shape_type
                    ));
                    push_ppt_shape_rich_details(
                        &mut lines,
                        shape,
                        outcome.hit_table_cell.as_ref(),
                    );
                    push_ppt_slide_notes_and_thumbs(
                        &mut lines,
                        &outcome.notes_text,
                        &outcome.thumbnail_slides,
                    );
                    let mut loc = format!(
                        "{doc_id} | slide={} shape_id={} shape_name=\"{}\"",
                        outcome.slide_index, shape.shape_id, shape.shape_name
                    );
                    if let Some(ref cell) = outcome.hit_table_cell {
                        loc.push_str(&format!(" cell=({},{})", cell.row, cell.col));
                    }
                    if let Some(gid) = shape.parent_group_id {
                        loc.push_str(&format!(" parent_group_id={gid}"));
                    }
                    let body = if let Some(ref cell) = outcome.hit_table_cell {
                        format!(
                            "表格({},{}) {}",
                            cell.row,
                            cell.col,
                            truncate_chars(cell.text.trim(), 96)
                        )
                    } else if shape.text.is_empty() {
                        format!("{} ({})", shape.shape_name, shape.shape_type)
                    } else {
                        truncate_chars(&shape.text, 120)
                    };
                    (
                        format!("{badge} {} · {elem_label}", outcome.display_name),
                        format!(
                            "{app_label} · {} ({})",
                            truncate_chars(pres_badge, 22),
                            shape.shape_type
                        ),
                        body,
                        shape.shape_type.as_str(),
                        loc,
                    )
                } else {
                    let slide_tag = format!("{} · 幻灯片背景", outcome.display_name);
                    lines.push(format!(
                        "[DSB-PICK #{n} badge={badge} kind=office_ppt_slide_background app=\"{}\"]",
                        proc_meta.exe_name
                    ));
                    lines.push(format!("office_app: {app_label}"));
                    if !outcome.prog_id.is_empty() {
                        lines.push(format!("office_prog_id: {}", outcome.prog_id));
                    }
                    lines.push(format!("window_hwnd: {}", hit.root_hwnd.0 as isize));
                    if !outcome.full_name.is_empty() {
                        lines.push(format!("office_document_path: {}", outcome.full_name));
                    }
                    lines.push(format!("ppt_presentation: {}", outcome.pres_name));
                    lines.push(format!(
                        "ppt_slide: {} / {}",
                        outcome.slide_index, outcome.slide_count
                    ));
                    push_ppt_slide_notes_and_thumbs(
                        &mut lines,
                        &outcome.notes_text,
                        &outcome.thumbnail_slides,
                    );
                    (
                        truncate_chars(&format!("{badge} {slide_tag}"), 44),
                        format!("{app_label} · {}", truncate_chars(pres_badge, 26)),
                        format!("{slide_tag} ({}x{})", rect.w, rect.h),
                        "SlideBackground",
                        format!("{doc_id} | slide={}", outcome.slide_index),
                    )
                };

            lines.extend(office::format_live_edit_guidance(
                "ppt",
                is_wps_exe(&proc_meta.exe_name),
                &target_locator,
            ));
            lines.extend(grounding::format_tap_grounding(
                hit.root_hwnd,
                win_rect,
                &mon,
                (x, y),
                rect,
                role_for_grounding,
                None,
            ));
            push_blue_dual_screenshot_lines(&mut lines, &screenshots);
            lines.push("[/DSB-PICK]".to_string());

            let mut capsule = CapsulePayload {
                summary: CapsuleQuoteSummary {
                    label: badge,
                    title: chip_title,
                    detail: chip_detail.clone(),
                    body: chip_body,
                },
                text: lines.join("\n"),
            };
            let mut meta = serde_json::json!({
                "displayName": outcome.display_name,
                "subtitle": chip_detail,
                "geometry": serde_json::to_value(&outcome.geometry).unwrap_or(serde_json::Value::Null),
            });
            let base_hint = cua_bridge::build_cua_target_hint_for_region(
                proc_meta.pid,
                hit.root_hwnd.0 as isize,
                rect,
                Some((x, y)),
                Some(win_rect),
                role_for_grounding,
                &outcome.display_name,
            );
            attach_cua_target_to_capsule(
                &mut capsule,
                base_hint,
                &[],
                mon.dpi_scale as f32,
                &mut meta,
            );
            log::info!(
                "Committed PPT Tap Pick #{n}: slide={} displayName='{}' bg={} screenshot={:?}",
                outcome.slide_index,
                outcome.display_name,
                outcome.is_background,
                screenshots.annotated
            );
            inject_capsule_into_bar_with_meta(app, &capsule, Some(&capsule_id), Some(meta));
            true
        }
        OfficeAppKind::Word => {
            if !allow_background {
                log::info!(
                    "Tap pick on Word/WPS page canvas ignored before 1s dwell at ({x},{y})"
                );
                emit_pick_toast(app, "在背景停留 1 秒后可点选 · 或拖拽涂鸦");
                return true;
            }
            let Some(page) = word_com::probe_word_page_at(
                &shared.broker,
                hit.root_hwnd,
                Some(hit.pid),
                &hit.exe_name,
                x,
                y,
                hit.canvas_rect,
                hit.dpi_scale,
            ) else {
                return false;
            };
            let cfg = shared.config.lock().map(|c| c.clone()).unwrap_or_default();
            let n = shared.allocate_pick_number();
            let capsule_id = next_pick_capsule_id(n);
            let mode = if page.is_blank_page {
                "word_blank_page"
            } else {
                "word_page"
            };
            emit_picked_with_geometry(
                app,
                n,
                &capsule_id,
                hit.root_hwnd,
                hit.pid,
                mode,
                page.page_rect,
                Some(&page.geometry),
            );
            let owned_cap;
            let raw_ref = match pre_capture {
                Some(r) => Some(r),
                None => {
                    owned_cap = capture_target_window_bitblt(hit.root_hwnd, x, y).ok();
                    owned_cap.as_ref()
                }
            };
            let screenshots =
                save_blue_dual_paths(app, raw_ref, Some(page.page_rect), &[], &[], n, &cfg);
            let proc_meta = inspect_process(hit.pid, &cfg.app_source_map);
            let win_rect = get_window_screen_rect(hit.root_hwnd);
            let mon = MonitorSpace::for_point(x, y, hit.root_hwnd);
            let (capsule, meta) = build_word_page_capsule(
                n,
                &page,
                &proc_meta,
                hit.root_hwnd,
                win_rect,
                &hit.win_title,
                &mon,
                (x, y),
                &screenshots,
            );
            log::info!(
                "Committed Word Page Pick #{n}: displayName='{}' page={}/{} blank={} rect=({},{},{}x{}) screenshot={:?}",
                page.display_name,
                page.page_number,
                page.page_count,
                page.is_blank_page,
                page.page_rect.x,
                page.page_rect.y,
                page.page_rect.w,
                page.page_rect.h,
                screenshots.annotated
            );
            inject_capsule_into_bar_with_meta(app, &capsule, Some(&capsule_id), Some(meta));
            true
        }
    }
}

pub(super) fn try_execute_office_drag_pick(
    app: &AppHandle,
    shared: &AppShared,
    points: &[(i32, i32)],
    pre_capture: Option<&RawScreenCapture>,
    locked_gesture: Option<BlueGestureKind>,
) -> bool {
    if points.len() < 2 {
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
    let full_center = (
        full_bbox.x + full_bbox.w / 2,
        full_bbox.y + full_bbox.h / 2,
    );
    let gesture = resolve_office_drag_gesture(points, locked_gesture);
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
            // Do NOT self-destruct valid PPT cache before drag; `ppt_com::pick_ppt_elements_in_rect`
            // verifies the 7-tuple view token in ~2ms via persistent STA and filters full-slide backdrops.
            let win_rect = get_window_screen_rect(hit.root_hwnd);
            let is_lasso = gesture == BlueGestureKind::Lasso;
            let Some(multi) = ppt_com::pick_ppt_elements_in_rect(
                &shared.broker,
                hit.root_hwnd,
                hit.pid,
                &hit.exe_name,
                win_rect,
                hit.canvas_rect,
                full_bbox,
                points,
                is_lasso,
                hit.dpi_scale,
            ) else {
                return false;
            };
            let cfg = shared.config.lock().map(|c| c.clone()).unwrap_or_default();
            let n = shared.allocate_pick_number();
            let capsule_id = next_pick_capsule_id(n);
            let badge = circled_badge(n);
            let item_rects: Vec<ScreenRect> = multi.shapes.iter().map(|s| s.rect).collect();
            let union_rect = multi.union_rect;

            if multi.shapes.len() == 1 {
                emit_overlay_picked(
                    app,
                    serde_json::json!({
                        "n": n,
                        "rect": union_rect,
                        "mode": "ppt_element",
                        "geometry": serde_json::to_value(&multi.geometry).unwrap_or(serde_json::Value::Null),
                    }),
                    &capsule_id,
                    hit.root_hwnd,
                    hit.pid,
                );
            } else {
                let pts_json: Vec<serde_json::Value> = points
                    .iter()
                    .map(|&(px, py)| serde_json::json!({ "x": px, "y": py }))
                    .collect();
                emit_overlay_picked(
                    app,
                    serde_json::json!({
                        "n": n,
                        "mode": if is_lasso { "blue_lasso" } else { "blue_box" },
                        "color": "blue",
                        "strokes": pts_json,
                        "rect": union_rect,
                        "itemRects": item_rects,
                        "geometry": serde_json::to_value(&multi.geometry).unwrap_or(serde_json::Value::Null),
                    }),
                    &capsule_id,
                    hit.root_hwnd,
                    hit.pid,
                );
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
            let capture_items: &[ScreenRect] = if multi.shapes.len() > 1 {
                &item_rects
            } else {
                &[]
            };
            let screenshots = if is_conformal_geometry(&multi.geometry) {
                save_geometry_dual_paths(
                    app,
                    raw_ref,
                    &multi.geometry,
                    n,
                    CaptureAnnotationColor::Blue,
                    &cfg,
                )
            } else {
                save_blue_dual_paths(
                    app,
                    raw_ref,
                    Some(union_rect),
                    capture_items,
                    stroke_slice,
                    n,
                    &cfg,
                )
            };
            let proc_meta = inspect_process(hit.pid, &cfg.app_source_map);
            let app_label =
                office_app_display_name(&proc_meta.exe_name, OfficeAppKind::PowerPoint);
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
                let first_line = s
                    .text
                    .lines()
                    .map(str::trim)
                    .find(|l| !l.is_empty())
                    .unwrap_or("");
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
                lines.push(format!(
                    "ppt_slide: {} / {}",
                    multi.slide_index, multi.slide_count
                ));
                lines.push(format!(
                    "ppt_shape: id={} name=\"{}\" type={}",
                    s.shape_id, s.shape_name, s.shape_type
                ));
                push_ppt_shape_rich_details(&mut lines, s, None);
                let loc = format!(
                    "{doc_id} | slide={} shape_id={} shape_name=\"{}\"",
                    multi.slide_index, s.shape_id, s.shape_name
                );
                (
                    format!("{badge} {} · {elem_label}", multi.display_name),
                    format!(
                        "{app_label} · {} ({})",
                        truncate_chars(pres_badge, 22),
                        s.shape_type
                    ),
                    if s.text.is_empty() {
                        format!("{} ({})", s.shape_name, s.shape_type)
                    } else {
                        truncate_chars(&s.text, 120)
                    },
                    loc,
                )
            } else {
                let gesture_label = gesture.as_str();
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
                lines.push(format!(
                    "ppt_slide: {} / {}",
                    multi.slide_index, multi.slide_count
                ));
                lines.push(format!("ppt_selected_count: {count}"));
                lines.push("ppt_selected_shapes:".to_string());
                let mut id_list = Vec::with_capacity(count);
                let mut previews = Vec::new();
                for (idx, s) in multi.shapes.iter().enumerate() {
                    id_list.push(s.shape_id.to_string());
                    let one_line = s
                        .text
                        .replace(['\r', '\n'], " ")
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ");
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
                    let r = s.rect;
                    let mut entry = format!(
                        "  [{}] id={} name=\"{}\" type={} rect=({},{},{}x{})",
                        idx + 1,
                        s.shape_id,
                        s.shape_name,
                        s.shape_type,
                        r.x,
                        r.y,
                        r.w,
                        r.h
                    );
                    if !s.geometry_desc.is_empty() {
                        entry.push_str(&format!(" | {}", s.geometry_desc));
                    }
                    if !s.style.is_empty() {
                        entry.push_str(&format!(" | {}", s.style));
                    }
                    if !one_line.is_empty() {
                        entry.push_str(&format!(
                            " | text=\"{}\"",
                            truncate_chars(&one_line, 160)
                        ));
                    }
                    lines.push(entry);
                }
                let loc = format!(
                    "{doc_id} | slide={} shape_ids=[{}]",
                    multi.slide_index,
                    id_list.join(",")
                );
                (
                    format!("{badge} {} · {count} 个图形", multi.display_name),
                    format!("{app_label} · {} (多选)", truncate_chars(pres_badge, 22)),
                    if previews.is_empty() {
                        format!("{count} 个幻灯片图形")
                    } else {
                        previews.join(" · ")
                    },
                    loc,
                )
            };

            if !multi.matched_cells.is_empty() {
                lines.push(format!(
                    "ppt_selected_table_cells ({}):",
                    multi.matched_cells.len()
                ));
                for (sid, sname, cell) in multi.matched_cells.iter().take(24) {
                    lines.push(format!(
                        "  shape_id={sid} name=\"{sname}\" ({},{}) = \"{}\"",
                        cell.row,
                        cell.col,
                        truncate_chars(cell.text.trim(), 100)
                    ));
                }
            }
            push_ppt_slide_notes_and_thumbs(
                &mut lines,
                &multi.notes_text,
                &multi.thumbnail_slides,
            );
            lines.extend(office::format_live_edit_guidance(
                "ppt",
                is_wps_exe(&proc_meta.exe_name),
                &target_locator,
            ));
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

            let mut capsule = CapsulePayload {
                summary: CapsuleQuoteSummary {
                    label: badge,
                    title: chip_title,
                    detail: chip_detail.clone(),
                    body: chip_body,
                },
                text: lines.join("\n"),
            };
            let mut meta = serde_json::json!({
                "displayName": multi.display_name,
                "subtitle": chip_detail,
                "geometry": serde_json::to_value(&multi.geometry).unwrap_or(serde_json::Value::Null),
            });
            let base_hint = cua_bridge::build_cua_target_hint_for_region(
                proc_meta.pid,
                hit.root_hwnd.0 as isize,
                union_rect,
                Some(full_center),
                Some(win_rect),
                if count == 1 { "PptShape" } else { "PptGroup" },
                &multi.display_name,
            );
            attach_cua_target_to_capsule(
                &mut capsule,
                base_hint,
                &[],
                mon.dpi_scale as f32,
                &mut meta,
            );
            log::info!(
                "Committed PPT Drag Pick #{n}: slide={} count={} gesture={:?} screenshot={:?}",
                multi.slide_index,
                count,
                gesture,
                screenshots.annotated
            );
            inject_capsule_into_bar_with_meta(app, &capsule, Some(&capsule_id), Some(meta));
            true
        }
        OfficeAppKind::Word => {
            // Strictly read-only UIA text extraction (`do_select = false`) + read-only STA COM!
            let uia_text = office::select_word_text_uia(hit.root_hwnd, start, end, false);
            let com_res = word_com::pick_word_text_readonly_com(
                &shared.broker,
                hit.root_hwnd,
                Some(hit.pid),
                &hit.exe_name,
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
            let capsule_id = next_pick_capsule_id(n);
            let badge = circled_badge(n);
            let target_rect = com_res
                .as_ref()
                .and_then(|r| r.screen_rect)
                .unwrap_or(bbox);
            let geometry = com_res
                .as_ref()
                .and_then(|r| r.geometry.clone())
                .unwrap_or(CapturedGeometry::Rect { rect: target_rect });
            emit_picked_with_geometry(
                app,
                n,
                &capsule_id,
                hit.root_hwnd,
                hit.pid,
                "word_text",
                target_rect,
                Some(&geometry),
            );

            let owned_cap;
            let raw_ref = match pre_capture {
                Some(r) => Some(r),
                None => {
                    owned_cap = capture_target_window_bitblt(
                        hit.root_hwnd,
                        target_rect.x + target_rect.w / 2,
                        target_rect.y + target_rect.h / 2,
                    )
                    .ok();
                    owned_cap.as_ref()
                }
            };
            let screenshots =
                save_blue_dual_paths(app, raw_ref, Some(target_rect), &[], &[], n, &cfg);
            let proc_meta = inspect_process(hit.pid, &cfg.app_source_map);
            let app_label = office_app_display_name(&proc_meta.exe_name, OfficeAppKind::Word);

            let (
                prog_id,
                full_name,
                doc_name,
                page_num,
                is_blank_page,
                para_text,
                range_start,
                range_end,
                com_display_name,
            ) = match com_res {
                Some(r) => (
                    r.prog_id,
                    r.full_name,
                    r.doc_name,
                    if r.page_number > 0 {
                        r.page_number.to_string()
                    } else {
                        String::new()
                    },
                    r.is_blank_page,
                    r.paragraph_text,
                    r.range_start,
                    r.range_end,
                    r.display_name,
                ),
                None => (
                    String::new(),
                    String::new(),
                    hit.win_title.trim().to_string(),
                    String::new(),
                    false,
                    String::new(),
                    None,
                    None,
                    String::new(),
                ),
            };

            let single_line = selected_text
                .replace(['\r', '\n'], " ")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            let display_name = if !single_line.is_empty() {
                truncate_chars(&single_line, 22)
            } else if !com_display_name.is_empty() {
                com_display_name
            } else {
                truncate_chars(&doc_name, 22)
            };
            let chip_title = if !single_line.is_empty() {
                format!("{badge} 「{}」", truncate_chars(&single_line, 20))
            } else {
                format!("{badge} {display_name}")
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
                "[DSB-PICK #{n} badge={badge} kind=office_word_text gesture={} app=\"{}\"]",
                gesture.as_str(),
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
            if is_blank_page {
                lines.push("word_is_blank_page: true".to_string());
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
                target_rect,
            ));
            push_blue_dual_screenshot_lines(&mut lines, &screenshots);
            lines.push("[/DSB-PICK]".to_string());

            let mut capsule = CapsulePayload {
                summary: CapsuleQuoteSummary {
                    label: badge,
                    title: chip_title,
                    detail: chip_detail.clone(),
                    body: if !single_line.is_empty() {
                        truncate_chars(&single_line, 120)
                    } else {
                        format!("{app_label} — {}", truncate_chars(doc_badge, 80))
                    },
                },
                text: lines.join("\n"),
            };
            let mut meta = serde_json::json!({
                "displayName": display_name,
                "subtitle": chip_detail,
                "geometry": serde_json::to_value(&geometry).unwrap_or(serde_json::Value::Null),
            });
            let base_hint = cua_bridge::build_cua_target_hint_for_region(
                proc_meta.pid,
                hit.root_hwnd.0 as isize,
                target_rect,
                Some(full_center),
                Some(win_rect),
                "WordText",
                &display_name,
            );
            attach_cua_target_to_capsule(
                &mut capsule,
                base_hint,
                &[],
                mon.dpi_scale as f32,
                &mut meta,
            );
            log::info!(
                "Committed Word Text Pick #{n}: chars={} range={:?}..{:?} gesture={:?} screenshot={:?}",
                selected_text.chars().count(),
                range_start,
                range_end,
                gesture,
                screenshots.annotated
            );
            inject_capsule_into_bar_with_meta(app, &capsule, Some(&capsule_id), Some(meta));
            true
        }
        OfficeAppKind::Excel => {
            let (ex_p1, ex_p2, ex_fallback_rect) =
                resolve_excel_drag_endpoints(start, end, full_bbox, bbox, gesture);
            let Some(outcome) = excel_com::pick_excel_range(
                &shared.broker,
                hit.root_hwnd,
                Some(hit.pid),
                &hit.exe_name,
                ex_p1.0,
                ex_p1.1,
                ex_p2.0,
                ex_p2.1,
                hit.dpi_scale,
            ) else {
                return false;
            };
            match outcome {
                excel_com::ExcelPickOutcome::Floating(f) => {
                    emit_excel_floating_pick(
                        app,
                        shared,
                        &hit,
                        &f,
                        pre_capture,
                        full_center,
                        Some((start, end)),
                    );
                    true
                }
                excel_com::ExcelPickOutcome::CellOrRange(ex) => {
                    let cfg = shared.config.lock().map(|c| c.clone()).unwrap_or_default();
                    let n = shared.allocate_pick_number();
                    let capsule_id = next_pick_capsule_id(n);
                    let badge = circled_badge(n);
                    let rect = ex.screen_rect.unwrap_or(ex_fallback_rect);
                    let geometry = ex
                        .geometry
                        .clone()
                        .unwrap_or(CapturedGeometry::Rect { rect });
                    emit_picked_with_geometry(
                        app,
                        n,
                        &capsule_id,
                        hit.root_hwnd,
                        hit.pid,
                        "excel_box",
                        rect,
                        Some(&geometry),
                    );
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
                    let screenshots =
                        save_blue_dual_paths(app, raw_ref, Some(rect), &[], &[], n, &cfg);
                    let proc_meta = inspect_process(hit.pid, &cfg.app_source_map);
                    let app_label =
                        office_app_display_name(&proc_meta.exe_name, OfficeAppKind::Excel);
                    let range_ref = if !ex.display_name.is_empty() {
                        ex.display_name.clone()
                    } else {
                        excel_com::format_excel_cell_display_name(&ex.sheet, &ex.address)
                    };
                    let full_target_ref = if ex.sheet.is_empty() {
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
                        "[DSB-PICK #{n} badge={badge} kind=office_excel_range gesture={} app=\"{}\"]",
                        gesture.as_str(),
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
                        format!("{} | {full_target_ref}", ex.workbook_name)
                    } else {
                        format!("{} | {full_target_ref}", ex.full_name)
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

                    let mut capsule = CapsulePayload {
                        summary: CapsuleQuoteSummary {
                            label: badge,
                            title: chip_title,
                            detail: chip_detail.clone(),
                            body: format!("{range_ref} ({}×{})", ex.rows, ex.cols),
                        },
                        text: lines.join("\n"),
                    };
                    let mut meta = serde_json::json!({
                        "displayName": range_ref,
                        "subtitle": chip_detail,
                        "geometry": serde_json::to_value(&geometry).unwrap_or(serde_json::Value::Null),
                    });
                    let base_hint = cua_bridge::build_cua_target_hint_for_region(
                        proc_meta.pid,
                        hit.root_hwnd.0 as isize,
                        rect,
                        Some(full_center),
                        Some(win_rect),
                        "ExcelRange",
                        &range_ref,
                    );
                    attach_cua_target_to_capsule(
                        &mut capsule,
                        base_hint,
                        &[],
                        mon.dpi_scale as f32,
                        &mut meta,
                    );
                    log::info!(
                        "Committed Excel Range Pick #{n}: ref='{range_ref}' ({}x{}) gesture={:?} screenshot={:?}",
                        ex.rows,
                        ex.cols,
                        gesture,
                        screenshots.annotated
                    );
                    inject_capsule_into_bar_with_meta(app, &capsule, Some(&capsule_id), Some(meta));
                    true
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn office_drag_gesture_strictly_reuses_backend_locked_gesture_and_excel_endpoints() {
        // Straight diagonal points would normally classify as Box,
        // but an explicit locked_gesture = Some(Lasso) MUST win (single source of truth).
        let straight_pts = [(100, 100), (160, 140), (220, 180)];
        assert_eq!(
            resolve_office_drag_gesture(&straight_pts, None),
            BlueGestureKind::Box
        );
        assert_eq!(
            resolve_office_drag_gesture(&straight_pts, Some(BlueGestureKind::Lasso)),
            BlueGestureKind::Lasso
        );

        // Curved loop points would normally classify as Lasso,
        // but locked_gesture = Some(Box) MUST be honored identically.
        let loop_pts = [(100, 100), (200, 100), (200, 200), (100, 200), (105, 105)];
        assert_eq!(
            resolve_office_drag_gesture(&loop_pts, None),
            BlueGestureKind::Lasso
        );
        assert_eq!(
            resolve_office_drag_gesture(&loop_pts, Some(BlueGestureKind::Box)),
            BlueGestureKind::Box
        );

        // Excel endpoints expand to full_bbox when locked to Lasso so closed loops span all enclosed cells.
        let full_bbox = ScreenRect {
            x: 100,
            y: 100,
            w: 120,
            h: 100,
        };
        let start_end_bbox = ScreenRect {
            x: 100,
            y: 100,
            w: 24,
            h: 18,
        };
        let (p1_l, p2_l, fb_l) = resolve_excel_drag_endpoints(
            (100, 100),
            (105, 105),
            full_bbox,
            start_end_bbox,
            BlueGestureKind::Lasso,
        );
        assert_eq!(p1_l, (100, 100));
        assert_eq!(p2_l, (220, 200));
        assert_eq!(fb_l, full_bbox);

        let (p1_b, p2_b, fb_b) = resolve_excel_drag_endpoints(
            (220, 180),
            (100, 100),
            full_bbox,
            start_end_bbox,
            BlueGestureKind::Box,
        );
        assert_eq!(p1_b, (100, 100));
        assert_eq!(p2_b, (220, 180));
        assert_eq!(fb_b, start_end_bbox);
    }

    #[test]
    fn word_page_capsule_outputs_blank_page_display_name_geometry_and_cua_target() {
        let page_rect = ScreenRect {
            x: 400,
            y: 200,
            w: 794,
            h: 1123,
        };
        let probe = word_com::WordPageProbeResult {
            prog_id: "Word.Application".to_string(),
            full_name: r"D:\docs\contract.docx".to_string(),
            doc_name: "contract.docx".to_string(),
            page_number: 4,
            page_count: 6,
            is_blank_page: true,
            page_text: String::new(),
            page_text_len: 0,
            inline_shapes_count: 0,
            shapes_count: 0,
            page_width_pt: 595.3,
            page_height_pt: 841.9,
            zoom_pct: 100.0,
            page_rect,
            display_name: "Word·第4页(空白页)".to_string(),
            geometry: CapturedGeometry::Rect { rect: page_rect },
            rect_method: "getpoint_single_dpi".to_string(),
        };
        let proc_meta = process::ProcessMetadata {
            pid: 7777,
            exe_name: "winword.exe".to_string(),
            product_name: "Microsoft Word".to_string(),
            ..Default::default()
        };
        let win_rect = ScreenRect {
            x: 0,
            y: 0,
            w: 1920,
            h: 1080,
        };
        let mon = MonitorSpace {
            index: 0,
            is_primary: true,
            origin_x: 0,
            origin_y: 0,
            width_px: 1920,
            height_px: 1080,
            dpi_scale: 1.0,
        };
        let (cap, meta) = build_word_page_capsule(
            2,
            &probe,
            &proc_meta,
            HWND::default(),
            win_rect,
            "contract.docx - Word",
            &mon,
            (600, 500),
            &DualCapturePaths::default(),
        );
        assert_eq!(meta["displayName"], "Word·第4页(空白页)");
        assert_eq!(meta["cuaReady"], true);
        assert_eq!(meta["geometry"]["shape"], "rect");
        assert!(cap.text.contains("word_is_blank_page: true"));
        assert!(cap.text.contains("[CUA-TARGET]"));
        assert!(cap.text.ends_with("[/DSB-PICK]"));
    }
}
