use super::*;
use crate::broker::{BrokerClient, ComScriptReq};
use crate::pick::adapters::{excel_com, ppt_com, word_com};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

/// Hard latency budget for parallel silent enrichment on Right-button Red Doodle.
/// Dual screenshots are saved BEFORE enrichment and are always returned even on timeout.
pub const RED_ENRICHMENT_BUDGET_MS: u64 = 600;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RedOfficeShapeSummary {
    #[serde(default)]
    pub shape_id: i32,
    #[serde(default)]
    pub shape_name: String,
    #[serde(default)]
    pub shape_type: String,
    #[serde(default)]
    pub geometry: String,
    #[serde(default)]
    pub text_preview: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RedOfficeSnapshot {
    #[serde(default)]
    pub app_kind: String, // "ppt" | "word" | "excel"
    #[serde(default)]
    pub doc_path: String,
    #[serde(default)]
    pub doc_name: String,
    #[serde(default)]
    pub page_index: Option<i32>,
    #[serde(default)]
    pub page_count: Option<i32>,
    #[serde(default)]
    pub sheet_name: String,
    #[serde(default)]
    pub cell_address: String,
    #[serde(default)]
    pub location: String,
    #[serde(default)]
    pub shapes: Vec<RedOfficeShapeSummary>,
}

#[derive(Debug, Clone, Default)]
pub struct RedEnrichmentResult {
    pub adapter_outputs: Vec<adapters::AdapterOutput>,
    pub office_snapshot: Option<RedOfficeSnapshot>,
    pub timed_out: bool,
    pub elapsed_ms: u64,
}

pub struct RedDoodlePipelineInput<'a> {
    pub n: usize,
    pub bbox: ScreenRect,
    pub hwnd: isize,
    pub win_rect: Option<ScreenRect>,
    pub dpi_scale: f32,
    pub win_title: &'a str,
    pub win_class: &'a str,
    pub proc_meta: &'a process::ProcessMetadata,
    pub grounding_lines: &'a [String],
}

#[derive(Debug, Clone)]
pub struct RedDoodlePipelineOutput {
    pub screenshots: DualCapturePaths,
    pub enrichment: RedEnrichmentResult,
    pub capsule: CapsulePayload,
    pub display_name: String,
    pub subtitle: String,
    pub geometry: Option<CapturedGeometry>,
    pub cua_hint: CuaTargetHint,
    pub cua_ready: bool,
}

/// Builds the canonical `AdapterContext` for Red Doodle silent enrichment
/// (`is_red_doodle = true`, `gesture = PickGestureKind::RedDoodle`).
pub fn build_red_adapter_context(
    root_hwnd: HWND,
    win_title: String,
    win_class: String,
    proc_meta: process::ProcessMetadata,
    bbox: ScreenRect,
    center: (i32, i32),
    broker: Arc<BrokerClient>,
) -> AdapterContext {
    AdapterContext {
        hwnd: root_hwnd.0 as isize,
        window_title: win_title,
        window_class: win_class,
        proc_meta,
        primary_element: None,
        elements: Vec::new(),
        selection_bbox: Some(bbox),
        gesture: PickGestureKind::RedDoodle,
        is_red_doodle: true,
        tap_point: Some(center),
        broker,
    }
}

enum RedEnrichmentMsg {
    Adapters(Vec<adapters::AdapterOutput>),
    Office(Option<RedOfficeSnapshot>),
}

/// Runs deep adapters (`is_red_doodle = true`) and the read-only Office snapshot in parallel
/// under a hard `budget` circuit breaker. Whichever worker finishes before the deadline is
/// preserved; slow/hung workers are abandoned cleanly without blocking screenshot return.
pub fn collect_red_enrichment_with_budget<FA, FO>(
    budget: Duration,
    run_adapters: FA,
    run_office: FO,
) -> RedEnrichmentResult
where
    FA: FnOnce() -> Vec<adapters::AdapterOutput> + Send + 'static,
    FO: FnOnce() -> Option<RedOfficeSnapshot> + Send + 'static,
{
    let started = Instant::now();
    let deadline = started + budget;
    let (tx, rx) = mpsc::channel::<RedEnrichmentMsg>();

    let mut expected_msgs = 0usize;

    let tx_a = tx.clone();
    if std::thread::Builder::new()
        .name("dsb-red-adapters".to_string())
        .spawn(move || {
            let outputs = run_adapters();
            let _ = tx_a.send(RedEnrichmentMsg::Adapters(outputs));
        })
        .is_ok()
    {
        expected_msgs += 1;
    }

    let tx_o = tx;
    if std::thread::Builder::new()
        .name("dsb-red-office".to_string())
        .spawn(move || {
            let snap = run_office();
            let _ = tx_o.send(RedEnrichmentMsg::Office(snap));
        })
        .is_ok()
    {
        expected_msgs += 1;
    }

    let mut result = RedEnrichmentResult::default();
    let mut received = 0usize;

    while received < expected_msgs {
        let now = Instant::now();
        if now >= deadline {
            result.timed_out = true;
            break;
        }
        let rem = deadline.saturating_duration_since(now);
        match rx.recv_timeout(rem) {
            Ok(RedEnrichmentMsg::Adapters(outs)) => {
                result.adapter_outputs = outs;
                received += 1;
            }
            Ok(RedEnrichmentMsg::Office(snap)) => {
                result.office_snapshot = snap;
                received += 1;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                result.timed_out = true;
                break;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                break;
            }
        }
    }

    result.elapsed_ms = started.elapsed().as_millis() as u64;
    result
}

fn format_ps_prog_array(progs: &[&str]) -> String {
    let quoted: Vec<String> = progs
        .iter()
        .map(|p| format!("'{}'", p.replace('\'', "''")))
        .collect();
    format!("@({})", quoted.join(", "))
}

fn red_office_prog_candidates(kind: OfficeAppKind, exe_name: &str) -> &'static [&'static str] {
    match kind {
        OfficeAppKind::PowerPoint => {
            let strict = ppt_com::strict_prog_id_candidates_for_exe(exe_name);
            if !strict.is_empty() {
                strict
            } else if is_wps_exe(exe_name) {
                &["KWPP.Application", "Kwpp.Application"]
            } else {
                &["PowerPoint.Application"]
            }
        }
        OfficeAppKind::Word => word_com::word_com_prog_ids_for_exe(exe_name),
        OfficeAppKind::Excel => excel_com::excel_com_prog_ids_for_exe(exe_name),
    }
}

/// Strictly READ-ONLY PowerShell 5.1 persistent STA COM snapshot script for Office / WPS apps
/// (ZERO `.Select(` calls, ZERO `exit` statements so the shared STA worker stays alive, and
/// reuses `$global:ATP_COM_CACHE`).
fn build_readonly_office_snapshot_script(kind: OfficeAppKind, exe_name: &str) -> String {
    let progs = red_office_prog_candidates(kind, exe_name);
    let prog_arr = format_ps_prog_array(progs);
    match kind {
        OfficeAppKind::PowerPoint => {
            format!(
                r#"
& {{
$app = $null
$cacheKey = if ($global:ATP_CACHE_KEY) {{ [string]$global:ATP_CACHE_KEY }} else {{ '' }}
if ($cacheKey -and $null -ne $global:ATP_COM_CACHE -and $global:ATP_COM_CACHE.ContainsKey($cacheKey)) {{
  try {{ $cand = $global:ATP_COM_CACHE[$cacheKey]; if ($null -ne $cand -and $null -ne $cand.ActivePresentation) {{ $app = $cand }} }} catch {{ $global:ATP_COM_CACHE.Remove($cacheKey) }}
}}
if ($null -eq $app) {{
  foreach ($prog in {prog_arr}) {{
    try {{ $app = [Runtime.InteropServices.Marshal]::GetActiveObject($prog); if ($null -ne $app) {{ break }} }} catch {{}}
  }}
  if ($null -ne $app -and $cacheKey -and $null -ne $global:ATP_COM_CACHE) {{ $global:ATP_COM_CACHE[$cacheKey] = $app }}
}}
if ($null -eq $app -or $null -eq $app.ActivePresentation) {{ return }}
$pres = $app.ActivePresentation
$slide = $null
try {{ $slide = $app.ActiveWindow.View.Slide }} catch {{}}
if ($null -eq $slide) {{ try {{ $slide = $app.ActiveWindow.Selection.SlideRange.Item(1) }} catch {{}} }}
if ($null -eq $slide) {{ try {{ $slide = $app.SlideShowWindows.Item(1).View.Slide }} catch {{}} }}
if ($null -eq $slide) {{ return }}
$tMap = @{{ 1='AutoShape';2='Callout';3='Chart';4='Comment';5='Freeform';6='Group';7='EmbeddedOLE';9='Line';13='Picture';14='Placeholder';17='TextBox';19='Table';24='SmartArt';28='Graphic' }}
$shapes = @()
$total = 0; try {{ $total = [int]$slide.Shapes.Count }} catch {{}}
$minIdx = [Math]::Max(1, $total - 39)
for ($i = $total; $i -ge $minIdx; $i--) {{
  try {{
    $sh = $slide.Shapes.Item($i)
    if (-not $sh.Visible) {{ continue }}
    $tc = 0; try {{ $tc = [int]$sh.Type }} catch {{}}
    $tn = if ($tMap.ContainsKey($tc)) {{ $tMap[$tc] }} else {{ 'Shape(' + $tc + ')' }}
    $txt = ''
    try {{ if ($sh.HasTextFrame -and $sh.TextFrame.HasText) {{ $txt = ([string]$sh.TextFrame.TextRange.Text -replace '[\r\n]+', ' ').Trim() }} }} catch {{}}
    if ([string]::IsNullOrWhiteSpace($txt)) {{ try {{ if ($sh.HasTextFrame2 -and $sh.TextFrame2.HasText) {{ $txt = ([string]$sh.TextFrame2.TextRange.Text -replace '[\r\n]+', ' ').Trim() }} }} catch {{}} }}
    if ($txt.Length -gt 80) {{ $txt = $txt.Substring(0, 80) }}
    $geom = ''
    try {{ $geom = ('left={{0}}pt top={{1}}pt size={{2}}x{{3}}pt rot={{4}}deg' -f [Math]::Round([double]$sh.Left,1),[Math]::Round([double]$sh.Top,1),[Math]::Round([double]$sh.Width,1),[Math]::Round([double]$sh.Height,1),[Math]::Round([double]$sh.Rotation,1)) }} catch {{}}
    $shapes += @{{ shapeId=[int]$sh.Id; shapeName=[string]$sh.Name; shapeType=$tn; geometry=$geom; textPreview=$txt }}
  }} catch {{}}
}}
@{{
  appKind='ppt';
  docPath=[string]$pres.FullName;
  docName=[string]$pres.Name;
  pageIndex=[int]$slide.SlideIndex;
  pageCount=[int]$pres.Slides.Count;
  location="Slide $([int]$slide.SlideIndex) / $([int]$pres.Slides.Count)";
  shapes=@($shapes)
}} | ConvertTo-Json -Compress -Depth 4
}}
"#
            )
        }
        OfficeAppKind::Word => {
            format!(
                r#"
& {{
$app = $null
$cacheKey = if ($global:ATP_CACHE_KEY) {{ [string]$global:ATP_CACHE_KEY }} else {{ '' }}
if ($cacheKey -and $null -ne $global:ATP_COM_CACHE -and $global:ATP_COM_CACHE.ContainsKey($cacheKey)) {{
  try {{ $cand = $global:ATP_COM_CACHE[$cacheKey]; if ($null -ne $cand -and $null -ne $cand.ActiveDocument) {{ $app = $cand }} }} catch {{ $global:ATP_COM_CACHE.Remove($cacheKey) }}
}}
if ($null -eq $app) {{
  foreach ($prog in {prog_arr}) {{
    try {{ $app = [Runtime.InteropServices.Marshal]::GetActiveObject($prog); if ($null -ne $app) {{ break }} }} catch {{}}
  }}
  if ($null -ne $app -and $cacheKey -and $null -ne $global:ATP_COM_CACHE) {{ $global:ATP_COM_CACHE[$cacheKey] = $app }}
}}
if ($null -eq $app -or $null -eq $app.ActiveDocument) {{ return }}
$doc = $app.ActiveDocument
$pageIdx = $null; $pageCnt = $null
try {{ $pageIdx = [int]$app.Selection.Information(3) }} catch {{}}
try {{ $pageCnt = [int]$app.Selection.Information(4) }} catch {{}}
@{{
  appKind='word';
  docPath=[string]$doc.FullName;
  docName=[string]$doc.Name;
  pageIndex=$pageIdx;
  pageCount=$pageCnt;
  location=if ($null -ne $pageIdx) {{ "Page $pageIdx / $pageCnt" }} else {{ [string]$doc.Name }};
  shapes=@()
}} | ConvertTo-Json -Compress -Depth 3
}}
"#
            )
        }
        OfficeAppKind::Excel => {
            format!(
                r#"
& {{
$app = $null
$cacheKey = if ($global:ATP_CACHE_KEY) {{ [string]$global:ATP_CACHE_KEY }} else {{ '' }}
if ($cacheKey -and $null -ne $global:ATP_COM_CACHE -and $global:ATP_COM_CACHE.ContainsKey($cacheKey)) {{
  try {{ $cand = $global:ATP_COM_CACHE[$cacheKey]; if ($null -ne $cand -and $null -ne $cand.ActiveWorkbook) {{ $app = $cand }} }} catch {{ $global:ATP_COM_CACHE.Remove($cacheKey) }}
}}
if ($null -eq $app) {{
  foreach ($prog in {prog_arr}) {{
    try {{ $app = [Runtime.InteropServices.Marshal]::GetActiveObject($prog); if ($null -ne $app) {{ break }} }} catch {{}}
  }}
  if ($null -ne $app -and $cacheKey -and $null -ne $global:ATP_COM_CACHE) {{ $global:ATP_COM_CACHE[$cacheKey] = $app }}
}}
if ($null -eq $app -or $null -eq $app.ActiveWorkbook) {{ return }}
$wb = $app.ActiveWorkbook
$shName = ''; $addr = ''
try {{ $shName = [string]$app.ActiveSheet.Name }} catch {{}}
try {{ $addr = [string]$app.Selection.Address($false, $false) }} catch {{}}
$shapes = @()
try {{
  $cnt = [Math]::Min([int]$app.ActiveSheet.Shapes.Count, 24)
  for ($i = 1; $i -le $cnt; $i++) {{
    $sh = $app.ActiveSheet.Shapes.Item($i)
    $shapes += @{{ shapeId=[int]$sh.ID; shapeName=[string]$sh.Name; shapeType='ExcelShape'; geometry=''; textPreview='' }}
  }}
}} catch {{}}
$loc = if ($shName -and $addr) {{ "$shName!$addr" }} elseif ($shName) {{ $shName }} else {{ $addr }}
@{{
  appKind='excel';
  docPath=[string]$wb.FullName;
  docName=[string]$wb.Name;
  sheetName=$shName;
  cellAddress=$addr;
  location=$loc;
  shapes=@($shapes)
}} | ConvertTo-Json -Compress -Depth 4
}}
"#
            )
        }
    }
}

/// Builds the frozen Checkpoint-B `ComScriptReq` executed via `BrokerClient::call_office_com`
/// on the persistent `BrokerChannel::OfficeSta` thread.
pub fn build_readonly_office_snapshot_request(
    kind: OfficeAppKind,
    exe_name: &str,
    target_pid: Option<u32>,
    timeout_ms: u64,
) -> ComScriptReq {
    let progs = red_office_prog_candidates(kind, exe_name);
    let prog_id = progs.first().copied().unwrap_or("Word.Application").to_string();
    let app_tag = match kind {
        OfficeAppKind::PowerPoint => "ppt",
        OfficeAppKind::Word => "word",
        OfficeAppKind::Excel => "excel",
    };
    let cache_key = format!("red:{app_tag}:{prog_id}:{}", target_pid.unwrap_or(0));
    ComScriptReq {
        prog_id,
        target_pid,
        script: build_readonly_office_snapshot_script(kind, exe_name),
        timeout_ms,
        cache_key: Some(cache_key),
    }
}

pub fn parse_red_office_snapshot_json(raw: &str) -> Option<RedOfficeSnapshot> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut v: serde_json::Value = serde_json::from_str(trimmed).ok()?;
    // PowerShell ConvertTo-Json serializes a single-item array as an object unless forced; normalize.
    if let Some(shapes_val) = v.get_mut("shapes") {
        if shapes_val.is_object() {
            let single = shapes_val.take();
            *shapes_val = serde_json::Value::Array(vec![single]);
        } else if shapes_val.is_null() {
            *shapes_val = serde_json::Value::Array(Vec::new());
        }
    }
    serde_json::from_value::<RedOfficeSnapshot>(v).ok()
}

struct ReadonlyOfficeSnapshotReq<'a> {
    broker: &'a BrokerClient,
    root_hwnd: HWND,
    target_pid: Option<u32>,
    win_rect: ScreenRect,
    dpi_scale: f64,
    center: (i32, i32),
    exe_name: &'a str,
    win_title: &'a str,
    win_class: &'a str,
    timeout_ms: u64,
}

fn fetch_readonly_office_snapshot(req: &ReadonlyOfficeSnapshotReq<'_>) -> Option<RedOfficeSnapshot> {
    let canvas_class = office::find_office_layout_rects_detailed(req.root_hwnd)
        .0
        .map(|(_, cls)| cls)
        .unwrap_or_default();
    let kind = office::detect_office_app(req.exe_name, req.win_title, req.win_class, &canvas_class)?;

    // Zero-cost cached PPT slide fallback in case COM exceeds the 600ms red-doodle budget.
    let cached_ppt_fallback = if kind == OfficeAppKind::PowerPoint {
        ppt_com::cached_ppt_slide_at(
            req.root_hwnd,
            req.win_rect,
            req.dpi_scale,
            req.center.0,
            req.center.1,
        )
        .map(|(slide_idx, _, _)| slide_idx)
        .or_else(|| {
            office::cached_ppt_slide_at(
                req.root_hwnd,
                req.win_rect,
                req.dpi_scale,
                req.center.0,
                req.center.1,
            )
            .map(|(slide_idx, _)| slide_idx)
        })
        .map(|slide_idx| RedOfficeSnapshot {
            app_kind: "ppt".to_string(),
            doc_name: req.win_title.trim().to_string(),
            page_index: (slide_idx > 0).then_some(slide_idx),
            location: if slide_idx > 0 {
                format!("Slide {slide_idx}")
            } else {
                String::new()
            },
            ..RedOfficeSnapshot::default()
        })
    } else {
        None
    };

    let com_req =
        build_readonly_office_snapshot_request(kind, req.exe_name, req.target_pid, req.timeout_ms);
    let resp = req.broker.call_office_com(com_req);
    if resp.ok && !resp.text.trim().is_empty() {
        if let Some(parsed) = parse_red_office_snapshot_json(&resp.text) {
            return Some(parsed);
        }
    }
    cached_ppt_fallback
}

/// Builds the enriched Red Doodle capsule payload, refined `displayName`, optional conformal
/// `geometry`, and merged `[CUA-TARGET]` hint from already-saved dual screenshots and whatever
/// enrichment finished within the 600ms budget.
pub fn build_red_doodle_capsule(
    input: &RedDoodlePipelineInput<'_>,
    screenshots: &DualCapturePaths,
    enrichment: &RedEnrichmentResult,
) -> (
    CapsulePayload,
    String,
    String,
    Option<CapturedGeometry>,
    CuaTargetHint,
) {
    let badge = circled_badge(input.n);
    let app_display = if !input.proc_meta.product_name.is_empty() {
        input.proc_meta.product_name.as_str()
    } else if !input.proc_meta.exe_name.is_empty() {
        input.proc_meta.exe_name.as_str()
    } else {
        "Screen"
    };

    let mut lines = Vec::new();
    lines.push(format!(
        "[DSB-PICK #{} badge={badge} kind=red_screenshot app=\"{}\"]",
        input.n, input.proc_meta.exe_name
    ));
    if let Some(ref sp) = screenshots.annotated {
        lines.push(format!("screenshot_annotated_path: {sp}"));
    }
    if let Some(ref cp) = screenshots.clean {
        lines.push(format!("screenshot_clean_path: {cp}"));
    }
    if screenshots.annotated.is_some() || screenshots.clean.is_some() {
        lines.push(
            "instruction: 本胶囊包含两张对应同一画面的截图：screenshot_annotated_path 带用户红线涂鸦用于定位关注区域；screenshot_clean_path 为无红线遮挡的原始高清参考图，请结合两张图一起阅读，避免红线遮挡小字或图标细节。"
                .to_string(),
        );
    }
    lines.push(format!("window_title: {}", input.win_title.trim()));
    lines.push(format!("window_class: {}", input.win_class));
    lines.push(format!(
        "process: pid={} exe=\"{}\" framework=\"{}\"",
        input.proc_meta.pid, input.proc_meta.exe_path, input.proc_meta.framework_guess
    ));
    lines.extend(input.grounding_lines.iter().cloned());

    let mut discovered_paths: Vec<String> = Vec::new();

    if let Some(ref snap) = enrichment.office_snapshot {
        if !snap.doc_path.trim().is_empty() {
            lines.push(format!("office_document_path: {}", snap.doc_path.trim()));
            if !discovered_paths.contains(&snap.doc_path) {
                discovered_paths.push(snap.doc_path.clone());
            }
        }
        match snap.app_kind.as_str() {
            "ppt" => {
                if let Some(idx) = snap.page_index.filter(|&i| i > 0) {
                    if let Some(cnt) = snap.page_count.filter(|&c| c > 0) {
                        lines.push(format!("ppt_slide: {idx} / {cnt}"));
                    } else {
                        lines.push(format!("ppt_slide: {idx}"));
                    }
                }
            }
            "word" => {
                if let Some(idx) = snap.page_index.filter(|&i| i > 0) {
                    if let Some(cnt) = snap.page_count.filter(|&c| c > 0) {
                        lines.push(format!("word_page: {idx} / {cnt}"));
                    } else {
                        lines.push(format!("word_page: {idx}"));
                    }
                }
            }
            "excel" => {
                if !snap.sheet_name.trim().is_empty() {
                    lines.push(format!("excel_sheet: {}", snap.sheet_name.trim()));
                }
                if !snap.cell_address.trim().is_empty() {
                    lines.push(format!("excel_address: {}", snap.cell_address.trim()));
                }
            }
            _ => {}
        }
        if !snap.location.trim().is_empty() {
            lines.push(format!("office_location: {}", snap.location.trim()));
        }
        if !snap.shapes.is_empty() {
            lines.push(format!("office_shapes_snapshot ({}):", snap.shapes.len()));
            for (idx, sh) in snap.shapes.iter().take(24).enumerate() {
                let mut entry = format!(
                    "  [{}] id={} name=\"{}\" type={}",
                    idx + 1,
                    sh.shape_id,
                    truncate_chars(&sh.shape_name, 48),
                    sh.shape_type
                );
                if !sh.geometry.is_empty() {
                    entry.push_str(&format!(" | {}", sh.geometry));
                }
                if !sh.text_preview.is_empty() {
                    entry.push_str(&format!(" | text=\"{}\"", truncate_chars(&sh.text_preview, 80)));
                }
                lines.push(entry);
            }
        }
    }

    for ad in &enrichment.adapter_outputs {
        lines.push(format!("adapter[{}]:", ad.adapter));
        for l in &ad.lines {
            lines.push(format!("  {l}"));
        }
        for p in &ad.paths {
            if !discovered_paths.contains(p) {
                discovered_paths.push(p.clone());
            }
        }
    }

    for p in discovered_paths.iter().take(6) {
        if let Some(meta) = inspect_path_metadata(Path::new(p), 300) {
            append_fs_meta_lines(&mut lines, &meta);
        }
    }

    if enrichment.timed_out {
        lines.push(format!(
            "red_enrichment_status: timeout_fallback ({}ms budget)",
            RED_ENRICHMENT_BUDGET_MS
        ));
    }
    lines.push("[/DSB-PICK]".to_string());

    let ppt_slide_index = enrichment
        .office_snapshot
        .as_ref()
        .filter(|s| s.app_kind == "ppt")
        .and_then(|s| s.page_index.filter(|&i| i > 0));
    let word_page_index = enrichment
        .office_snapshot
        .as_ref()
        .filter(|s| s.app_kind == "word")
        .and_then(|s| s.page_index.filter(|&i| i > 0));
    let excel_sheet = enrichment
        .office_snapshot
        .as_ref()
        .filter(|s| s.app_kind == "excel")
        .map(|s| s.sheet_name.as_str())
        .filter(|s| !s.trim().is_empty());
    let excel_address = enrichment
        .office_snapshot
        .as_ref()
        .filter(|s| s.app_kind == "excel")
        .map(|s| s.cell_address.as_str())
        .filter(|s| !s.trim().is_empty());

    let display_name = generate_refined_display_name(&DisplayNameInput {
        proc_meta: input.proc_meta,
        win_title: input.win_title,
        win_class: input.win_class,
        primary_el: None,
        elements: &[],
        adapter_outputs: &enrichment.adapter_outputs,
        ppt_slide_index,
        word_page_index,
        excel_sheet,
        excel_address,
        is_red_doodle: true,
        fallback_title: "红笔标注",
        ..Default::default()
    });

    let subtitle = format!(
        "{app_display} · {}×{} 双图涂鸦截图",
        input.bbox.w, input.bbox.h
    );
    let body = if let Some(ref snap) = enrichment.office_snapshot {
        if !snap.shapes.is_empty() && !snap.location.is_empty() {
            format!("{} · {} 个图形 — 红线标注图 + 原图", snap.location, snap.shapes.len())
        } else if !snap.location.is_empty() {
            format!("{} — 红线标注图 + 原图", snap.location)
        } else {
            format!(
                "红线标注图 + 无遮挡原图参考 — {}",
                truncate_chars(input.win_title, 88)
            )
        }
    } else {
        format!(
            "红线标注图 + 无遮挡原图参考 — {}",
            truncate_chars(input.win_title, 88)
        )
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
    let geometry = enrichment
        .adapter_outputs
        .iter()
        .find_map(|o| o.geometry.clone());

    let center_pt = (
        input.bbox.x.saturating_add(input.bbox.w.max(0) / 2),
        input.bbox.y.saturating_add(input.bbox.h.max(0) / 2),
    );
    let base_hint = cua_bridge::build_cua_target_hint_for_region(
        input.proc_meta.pid,
        input.hwnd,
        input.bbox,
        Some(center_pt),
        input.win_rect,
        "RedDoodleRegion",
        &display_name,
    );
    let cua_hint = cua_bridge::merge_cua_target_hint(
        base_hint,
        enrichment
            .adapter_outputs
            .iter()
            .find_map(|o| o.cua_hint.as_ref()),
    );
    cua_bridge::append_cua_target_block_to_capsule(
        &mut capsule.text,
        &cua_hint,
        if input.dpi_scale.is_finite() && input.dpi_scale > 0.0 {
            input.dpi_scale
        } else {
            1.0
        },
    );

    (capsule, display_name, subtitle, geometry, cua_hint)
}

/// Testable full Red Doodle pipeline:
/// 1. Saves dual screenshots FIRST (guaranteed even when enrichment times out)
/// 2. Runs parallel deep adapters + Office read-only snapshot within `budget`
/// 3. Optionally upgrades dual screenshots via `save_geometry_dual` when an adapter returns
///    conformal geometry (`RotatedRect`/`Polyline`/`EdgeChain3D`/`MultiNode`)
/// 4. Builds the enriched capsule + refined `displayName` + `[CUA-TARGET]` block
pub fn run_red_doodle_pipeline_with_geometry_capture<FS, FG, FA, FO>(
    input: RedDoodlePipelineInput<'_>,
    budget: Duration,
    save_dual: FS,
    save_geometry_dual: FG,
    run_adapters: FA,
    run_office: FO,
) -> RedDoodlePipelineOutput
where
    FS: FnOnce() -> DualCapturePaths,
    FG: FnOnce(&CapturedGeometry) -> Option<DualCapturePaths>,
    FA: FnOnce() -> Vec<adapters::AdapterOutput> + Send + 'static,
    FO: FnOnce() -> Option<RedOfficeSnapshot> + Send + 'static,
{
    let mut screenshots = save_dual();
    let enrichment = collect_red_enrichment_with_budget(budget, run_adapters, run_office);
    if let Some(geom) = enrichment
        .adapter_outputs
        .iter()
        .find_map(|o| o.geometry.as_ref())
        .filter(|g| is_conformal_geometry(g))
    {
        if let Some(upgraded) = save_geometry_dual(geom) {
            if upgraded.annotated.is_some() || upgraded.clean.is_some() {
                screenshots = upgraded;
            }
        }
    }
    let (capsule, display_name, subtitle, geometry, cua_hint) =
        build_red_doodle_capsule(&input, &screenshots, &enrichment);

    RedDoodlePipelineOutput {
        screenshots,
        enrichment,
        capsule,
        display_name,
        subtitle,
        geometry,
        cua_hint,
        cua_ready: true,
    }
}

/// Testable Red Doodle pipeline wrapper without secondary geometry-capture upgrade.
pub fn run_red_doodle_pipeline<FS, FA, FO>(
    input: RedDoodlePipelineInput<'_>,
    budget: Duration,
    save_dual: FS,
    run_adapters: FA,
    run_office: FO,
) -> RedDoodlePipelineOutput
where
    FS: FnOnce() -> DualCapturePaths,
    FA: FnOnce() -> Vec<adapters::AdapterOutput> + Send + 'static,
    FO: FnOnce() -> Option<RedOfficeSnapshot> + Send + 'static,
{
    run_red_doodle_pipeline_with_geometry_capture(
        input,
        budget,
        save_dual,
        |_| None,
        run_adapters,
        run_office,
    )
}

/// Right-button RED freehand doodle -> saves annotated + clean dual screenshots first, then
/// silently enriches within 600ms via deep adapters (`is_red_doodle = true`) + read-only Office
/// snapshot (page/slide number, shape list, document path, URL). Never blocks screenshot delivery.
pub(super) fn execute_red_screenshot_pick(
    app: &AppHandle,
    shared: &AppShared,
    points: Vec<(i32, i32)>,
    pre_capture: Option<RawScreenCapture>,
) {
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
        w: (max_x - min_x).max(24),
        h: (max_y - min_y).max(24),
    };
    let center_x = bbox.x + bbox.w / 2;
    let center_y = bbox.y + bbox.h / 2;

    let (root_hwnd, target_pid, win_title, win_class) = resolve_root_window_at(center_x, center_y);
    if target_pid == 0 {
        if let Some(ov) = app.get_webview_window("overlay") {
            let _ = ov.emit("pen:clear_stroke", serde_json::json!({}));
        }
        return;
    }

    let cfg = shared.config.lock().map(|c| c.clone()).unwrap_or_default();
    let n = shared.allocate_pick_number();

    let proc_meta = inspect_process(target_pid, &cfg.app_source_map);
    let win_rect = get_window_screen_rect(root_hwnd);
    let mon = MonitorSpace::for_point(center_x, center_y, root_hwnd);
    let start_pt = points[0];
    let end_pt = *points.last().unwrap_or(&start_pt);
    let grounding_lines =
        grounding::format_drag_grounding(root_hwnd, win_rect, &mon, start_pt, end_pt, bbox);

    let raw_cap =
        pre_capture.or_else(|| capture_target_window_bitblt(root_hwnd, center_x, center_y).ok());

    let adapter_ctx = build_red_adapter_context(
        root_hwnd,
        win_title.clone(),
        win_class.clone(),
        proc_meta.clone(),
        bbox,
        (center_x, center_y),
        shared.broker.clone(),
    );
    let office_broker = shared.broker.clone();
    let office_hwnd_raw = root_hwnd.0 as isize;
    let office_exe = proc_meta.exe_name.clone();
    let office_title = win_title.clone();
    let office_class = win_class.clone();
    let office_dpi = mon.dpi_scale;

    let output = run_red_doodle_pipeline_with_geometry_capture(
        RedDoodlePipelineInput {
            n,
            bbox,
            hwnd: root_hwnd.0 as isize,
            win_rect: Some(win_rect),
            dpi_scale: mon.dpi_scale as f32,
            win_title: &win_title,
            win_class: &win_class,
            proc_meta: &proc_meta,
            grounding_lines: &grounding_lines,
        },
        Duration::from_millis(RED_ENRICHMENT_BUDGET_MS),
        || match raw_cap.as_ref() {
            Some(raw) => {
                let (annot_p, clean_p) =
                    save_red_dual_captures(app, raw, Some(bbox), &points, n, &cfg);
                DualCapturePaths {
                    annotated: annot_p.map(|p| p.to_string_lossy().to_string()),
                    clean: clean_p.map(|p| p.to_string_lossy().to_string()),
                }
            }
            None => DualCapturePaths::default(),
        },
        |geom| {
            Some(save_geometry_dual_paths(
                app,
                raw_cap.as_ref(),
                geom,
                n,
                CaptureAnnotationColor::Red,
                &cfg,
            ))
        },
        move || collect_deep_adapter_outputs(adapter_ctx, RED_ENRICHMENT_BUDGET_MS),
        move || {
            let hwnd = HWND(office_hwnd_raw as *mut std::ffi::c_void);
            fetch_readonly_office_snapshot(&ReadonlyOfficeSnapshotReq {
                broker: &office_broker,
                root_hwnd: hwnd,
                target_pid: (target_pid != 0).then_some(target_pid),
                win_rect,
                dpi_scale: office_dpi,
                center: (center_x, center_y),
                exe_name: &office_exe,
                win_title: &office_title,
                win_class: &office_class,
                timeout_ms: RED_ENRICHMENT_BUDGET_MS,
            })
        },
    );

    let capsule_id = next_pick_capsule_id(n);
    let pts_json: Vec<serde_json::Value> = points
        .iter()
        .map(|&(px, py)| serde_json::json!({ "x": px, "y": py }))
        .collect();
    let mut picked_payload = serde_json::json!({
        "n": n,
        "mode": "red_doodle",
        "color": "red",
        "strokes": pts_json,
    });
    if let Some(ref geom) = output.geometry {
        picked_payload["geometry"] =
            serde_json::to_value(geom).unwrap_or(serde_json::Value::Null);
        if !matches!(geom, CapturedGeometry::EdgeChain3D { .. }) {
            picked_payload["rect"] =
                serde_json::to_value(bbox).unwrap_or(serde_json::Value::Null);
        }
    } else {
        picked_payload["rect"] = serde_json::to_value(bbox).unwrap_or(serde_json::Value::Null);
    }
    emit_overlay_picked(app, picked_payload, &capsule_id, root_hwnd, target_pid);

    let mut meta = serde_json::json!({
        "displayName": output.display_name,
        "subtitle": output.subtitle,
        "cuaReady": output.cua_ready,
    });
    if let Some(ref geom) = output.geometry {
        meta["geometry"] = serde_json::to_value(geom).unwrap_or(serde_json::Value::Null);
    }

    log::info!(
        "Committed Stroke Pick #{n}: mode=red_screenshot displayName='{}' bbox=({},{},{}x{}) enrich_ms={} timed_out={} adapters={} office={} screenshot={:?} clean_screenshot={:?}",
        output.display_name,
        bbox.x,
        bbox.y,
        bbox.w,
        bbox.h,
        output.enrichment.elapsed_ms,
        output.enrichment.timed_out,
        output.enrichment.adapter_outputs.len(),
        output.enrichment.office_snapshot.is_some(),
        output.screenshots.annotated,
        output.screenshots.clean
    );
    inject_capsule_into_bar_with_meta(app, &output.capsule, Some(&capsule_id), Some(meta));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    fn sample_proc(exe: &str, product: &str) -> process::ProcessMetadata {
        process::ProcessMetadata {
            pid: 4242,
            exe_name: exe.to_string(),
            exe_path: format!(r"C:\Apps\{exe}"),
            install_dir: r"C:\Apps".to_string(),
            product_name: product.to_string(),
            framework_guess: "Win32".to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn red_flow_circuit_breaks_at_600ms_and_still_returns_dual_screenshots() {
        let dual_saved_before_enrichment = Arc::new(AtomicBool::new(false));
        let flag_for_adapter = dual_saved_before_enrichment.clone();

        let proc_meta = sample_proc("powerpnt.exe", "Microsoft PowerPoint");
        let bbox = ScreenRect {
            x: 120,
            y: 160,
            w: 360,
            h: 220,
        };
        let t0 = Instant::now();

        let out = run_red_doodle_pipeline(
            RedDoodlePipelineInput {
                n: 1,
                bbox,
                hwnd: 0,
                win_rect: Some(ScreenRect {
                    x: 0,
                    y: 0,
                    w: 1920,
                    h: 1080,
                }),
                dpi_scale: 1.0,
                win_title: "季度汇报.pptx - PowerPoint",
                win_class: "PPTFrameClass",
                proc_meta: &proc_meta,
                grounding_lines: &[],
            },
            Duration::from_millis(RED_ENRICHMENT_BUDGET_MS),
            || {
                dual_saved_before_enrichment.store(true, Ordering::SeqCst);
                DualCapturePaths {
                    annotated: Some(r"C:\tmp\red-1-annotated.png".to_string()),
                    clean: Some(r"C:\tmp\red-1-clean.png".to_string()),
                }
            },
            move || {
                // Verify dual capture already completed before enrichment started.
                assert!(flag_for_adapter.load(Ordering::SeqCst));
                // Slow mock exceeding 600ms budget by a wide margin.
                std::thread::sleep(Duration::from_millis(2200));
                vec![adapters::AdapterOutput::new("slow-mock")]
            },
            || {
                std::thread::sleep(Duration::from_millis(2200));
                Some(RedOfficeSnapshot {
                    app_kind: "ppt".to_string(),
                    page_index: Some(4),
                    ..Default::default()
                })
            },
        );

        let wall_ms = t0.elapsed().as_millis();
        assert!(out.enrichment.timed_out, "slow mocks must trigger 600ms circuit breaker");
        assert!(
            wall_ms < 1400,
            "red_flow must circuit-break near 600ms without blocking on 2200ms mocks (got {wall_ms}ms)"
        );
        assert_eq!(
            out.screenshots.annotated.as_deref(),
            Some(r"C:\tmp\red-1-annotated.png")
        );
        assert_eq!(
            out.screenshots.clean.as_deref(),
            Some(r"C:\tmp\red-1-clean.png")
        );
        assert!(out.capsule.text.contains(r"screenshot_annotated_path: C:\tmp\red-1-annotated.png"));
        assert!(out.capsule.text.contains(r"screenshot_clean_path: C:\tmp\red-1-clean.png"));
        assert!(out.capsule.text.contains("timeout_fallback"));
        assert!(!out.display_name.is_empty());
        assert!(!out.display_name.starts_with('①'));
    }

    #[test]
    fn red_flow_mounts_ppt_slide_shapes_doc_path_and_browser_url_into_capsule() {
        let proc_meta = sample_proc("powerpnt.exe", "PowerPoint");
        let bbox = ScreenRect {
            x: 200,
            y: 180,
            w: 420,
            h: 260,
        };

        let out = run_red_doodle_pipeline(
            RedDoodlePipelineInput {
                n: 2,
                bbox,
                hwnd: 0,
                win_rect: Some(ScreenRect {
                    x: 0,
                    y: 0,
                    w: 1920,
                    h: 1080,
                }),
                dpi_scale: 1.25,
                win_title: "产品发布会.pptx - PowerPoint",
                win_class: "PPTFrameClass",
                proc_meta: &proc_meta,
                grounding_lines: &["grounding_bbox: (200,180,420x260)".to_string()],
            },
            Duration::from_millis(RED_ENRICHMENT_BUDGET_MS),
            || DualCapturePaths {
                annotated: Some(r"C:\tmp\red-2-annot.png".to_string()),
                clean: Some(r"C:\tmp\red-2-clean.png".to_string()),
            },
            || {
                let mut web_out = adapters::AdapterOutput::new("browser");
                web_out.lines.push("browser_url: https://docs.example.com/deck".to_string());
                vec![web_out]
            },
            || {
                Some(RedOfficeSnapshot {
                    app_kind: "ppt".to_string(),
                    doc_path: r"D:\Decks\产品发布会.pptx".to_string(),
                    doc_name: "产品发布会.pptx".to_string(),
                    page_index: Some(4),
                    page_count: Some(15),
                    location: "Slide 4 / 15".to_string(),
                    shapes: vec![
                        RedOfficeShapeSummary {
                            shape_id: 11,
                            shape_name: "Card_Hero".to_string(),
                            shape_type: "AutoShape".to_string(),
                            geometry: "left=40pt top=80pt size=260x140pt rot=12deg".to_string(),
                            text_preview: "核心架构".to_string(),
                        },
                        RedOfficeShapeSummary {
                            shape_id: 12,
                            shape_name: "Caption_1".to_string(),
                            shape_type: "TextBox".to_string(),
                            geometry: "left=40pt top=240pt size=260x40pt rot=0deg".to_string(),
                            text_preview: "端云协同".to_string(),
                        },
                    ],
                    ..Default::default()
                })
            },
        );

        assert!(!out.enrichment.timed_out);
        assert_eq!(out.display_name, "PPT·第4页");
        assert!(out.capsule.text.contains("ppt_slide: 4 / 15"));
        assert!(out.capsule.text.contains(r"office_document_path: D:\Decks\产品发布会.pptx"));
        assert!(out.capsule.text.contains("office_shapes_snapshot (2):"));
        assert!(out.capsule.text.contains("Card_Hero"));
        assert!(out.capsule.text.contains("https://docs.example.com/deck"));
        assert!(out.capsule.text.contains(r"screenshot_annotated_path: C:\tmp\red-2-annot.png"));
        assert!(out.capsule.text.contains(r"screenshot_clean_path: C:\tmp\red-2-clean.png"));
    }

    #[test]
    fn red_flow_preserves_fast_office_snapshot_when_adapter_times_out() {
        let proc_meta = sample_proc("wpp.exe", "WPS 演示");
        let bbox = ScreenRect {
            x: 100,
            y: 100,
            w: 300,
            h: 200,
        };

        let out = run_red_doodle_pipeline(
            RedDoodlePipelineInput {
                n: 3,
                bbox,
                hwnd: 0,
                win_rect: Some(ScreenRect {
                    x: 0,
                    y: 0,
                    w: 1920,
                    h: 1080,
                }),
                dpi_scale: 1.5,
                win_title: "方案.pptx - WPS 演示",
                win_class: "WPPMain",
                proc_meta: &proc_meta,
                grounding_lines: &[],
            },
            Duration::from_millis(200),
            || DualCapturePaths {
                annotated: Some(r"C:\tmp\red-3-annot.png".to_string()),
                clean: Some(r"C:\tmp\red-3-clean.png".to_string()),
            },
            || {
                std::thread::sleep(Duration::from_millis(1200));
                Vec::new()
            },
            || {
                Some(RedOfficeSnapshot {
                    app_kind: "ppt".to_string(),
                    doc_path: r"D:\Work\方案.pptx".to_string(),
                    page_index: Some(7),
                    page_count: Some(10),
                    location: "Slide 7 / 10".to_string(),
                    ..Default::default()
                })
            },
        );

        assert!(out.enrichment.timed_out);
        assert_eq!(out.display_name, "PPT·第7页");
        assert!(out.capsule.text.contains("ppt_slide: 7 / 10"));
        assert!(out.capsule.text.contains(r"screenshot_clean_path: C:\tmp\red-3-clean.png"));
    }

    #[test]
    fn red_adapter_context_marks_is_red_doodle_and_red_doodle_gesture() {
        let bbox = ScreenRect {
            x: 50,
            y: 60,
            w: 200,
            h: 120,
        };
        let ctx = build_red_adapter_context(
            HWND::default(),
            "Deck.pptx".to_string(),
            "PPTFrameClass".to_string(),
            sample_proc("powerpnt.exe", "PowerPoint"),
            bbox,
            (150, 120),
            Arc::new(BrokerClient::new()),
        );
        assert!(ctx.is_red_doodle);
        assert_eq!(ctx.gesture, PickGestureKind::RedDoodle);
        assert_eq!(ctx.selection_bbox, Some(bbox));
        assert_eq!(ctx.tap_point, Some((150, 120)));
    }

    #[test]
    fn readonly_office_scripts_never_invoke_destructive_select() {
        for (kind, exe) in [
            (OfficeAppKind::PowerPoint, "powerpnt.exe"),
            (OfficeAppKind::PowerPoint, "wpp.exe"),
            (OfficeAppKind::Word, "winword.exe"),
            (OfficeAppKind::Excel, "excel.exe"),
        ] {
            let script = build_readonly_office_snapshot_script(kind, exe);
            assert!(
                !script.to_ascii_lowercase().contains(".select("),
                "read-only Office snapshot script for {kind:?}/{exe} must never call .Select()"
            );
        }
    }

    #[test]
    fn parses_single_object_and_array_shapes_from_ps_json() {
        let single_json = r#"{"appKind":"ppt","docPath":"D:\\a.pptx","pageIndex":4,"pageCount":9,"location":"Slide 4 / 9","shapes":{"shapeId":5,"shapeName":"Rect 1","shapeType":"AutoShape","geometry":"left=10pt","textPreview":"Hi"}}"#;
        let parsed = parse_red_office_snapshot_json(single_json).expect("single shape object");
        assert_eq!(parsed.page_index, Some(4));
        assert_eq!(parsed.shapes.len(), 1);
        assert_eq!(parsed.shapes[0].shape_name, "Rect 1");
    }

    #[test]
    fn red_flow_injects_cua_target_merges_adapter_hint_and_upgrades_conformal_geometry_capture() {
        let proc_meta = sample_proc("powerpnt.exe", "PowerPoint");
        let bbox = ScreenRect {
            x: 160,
            y: 140,
            w: 300,
            h: 180,
        };
        let win_rect = ScreenRect {
            x: 100,
            y: 100,
            w: 1600,
            h: 900,
        };
        let rotated = CapturedGeometry::RotatedRect {
            cx: 310.0,
            cy: 230.0,
            w: 280.0,
            h: 140.0,
            angle_deg: 18.0,
        };
        let rotated_for_adapter = rotated.clone();
        let geometry_capture_invoked = Arc::new(AtomicBool::new(false));
        let geom_flag = geometry_capture_invoked.clone();

        let out = run_red_doodle_pipeline_with_geometry_capture(
            RedDoodlePipelineInput {
                n: 5,
                bbox,
                hwnd: 0,
                win_rect: Some(win_rect),
                dpi_scale: 1.5,
                win_title: "方案.pptx - PowerPoint",
                win_class: "PPTFrameClass",
                proc_meta: &proc_meta,
                grounding_lines: &[],
            },
            Duration::from_millis(RED_ENRICHMENT_BUDGET_MS),
            || DualCapturePaths {
                annotated: Some(r"C:\tmp\red-5-initial.png".into()),
                clean: Some(r"C:\tmp\red-5-initial-clean.png".into()),
            },
            move |geom| {
                geom_flag.store(true, Ordering::SeqCst);
                assert_eq!(geom, &rotated);
                Some(DualCapturePaths {
                    annotated: Some(r"C:\tmp\red-5-conformal.png".into()),
                    clean: Some(r"C:\tmp\red-5-conformal-clean.png".into()),
                })
            },
            move || {
                let mut ad = adapters::AdapterOutput::new("office");
                ad.geometry = Some(rotated_for_adapter);
                ad.cua_hint = Some(CuaTargetHint {
                    delivery_mode: "foreground".into(),
                    pid: 0,
                    hwnd: 0,
                    window_rel_rect: empty_screen_rect(),
                    window_rel_pt: (0, 0),
                    control_type: "Shape".into(),
                    automation_id: "Shape_11".into(),
                    name: "倾斜卡片".into(),
                    menu_path: vec!["Slide 4".into(), "Card_Hero".into()],
                });
                vec![ad]
            },
            || None,
        );

        assert!(geometry_capture_invoked.load(Ordering::SeqCst));
        assert!(out.cua_ready);
        assert_eq!(out.cua_hint.delivery_mode, "background");
        assert_eq!(out.cua_hint.pid, 4242);
        assert_eq!(out.cua_hint.automation_id, "Shape_11");
        assert_eq!(
            out.cua_hint.menu_path,
            vec!["Slide 4".to_string(), "Card_Hero".to_string()]
        );
        assert_eq!(
            out.screenshots.annotated.as_deref(),
            Some(r"C:\tmp\red-5-conformal.png")
        );
        assert!(out.capsule.text.contains(r"screenshot_annotated_path: C:\tmp\red-5-conformal.png"));
        assert!(out.capsule.text.contains("[CUA-TARGET]"));
        assert!(out.capsule.text.contains("delivery_mode: background"));
        assert!(out.capsule.text.contains("automation_id: \"Shape_11\""));
        assert!(out.capsule.text.ends_with("[/DSB-PICK]"));

        let mut meta = serde_json::json!({
            "displayName": out.display_name,
            "subtitle": out.subtitle,
            "cuaReady": out.cua_ready,
        });
        if let Some(ref g) = out.geometry {
            meta["geometry"] = serde_json::to_value(g).unwrap();
        }
        let payload = build_pick_captured_payload(&out.capsule, None, Some(&meta), Vec::new());
        assert_eq!(payload.cua_ready, Some(true));
        assert!(matches!(
            payload.geometry,
            Some(CapturedGeometry::RotatedRect { .. })
        ));
    }

    #[test]
    fn red_flow_office_snapshot_routes_via_office_com_sta_without_run_ps51_select_or_exit() {
        use crate::broker::{BrokerChannel, BrokerRequest};

        for (kind, exe, expected_prog) in [
            (OfficeAppKind::PowerPoint, "powerpnt.exe", "PowerPoint.Application"),
            (OfficeAppKind::PowerPoint, "wpp.exe", "KWPP.Application"),
            (OfficeAppKind::Word, "winword.exe", "Word.Application"),
            (OfficeAppKind::Word, "wps.exe", "KWPS.Application"),
            (OfficeAppKind::Excel, "excel.exe", "Excel.Application"),
            (OfficeAppKind::Excel, "et.exe", "KET.Application"),
        ] {
            let com_req = build_readonly_office_snapshot_request(kind, exe, Some(4242), 550);
            assert_eq!(com_req.prog_id, expected_prog);
            assert_eq!(com_req.target_pid, Some(4242));
            assert_eq!(com_req.timeout_ms, 550);
            assert!(com_req.cache_key.as_deref().is_some_and(|k| k.contains("4242")));

            let script_lower = com_req.script.to_ascii_lowercase();
            assert!(!script_lower.contains(".select("), "must never call .Select(");
            assert!(
                !script_lower.contains("exit 0"),
                "persistent STA script must use return instead of exit 0"
            );
            assert!(com_req.script.contains("ATP_COM_CACHE"));

            let broker_req = BrokerRequest::OfficeCom(com_req);
            assert_eq!(broker_req.channel(), Some(BrokerChannel::OfficeSta));
        }

        // Verify production code in `red_flow.rs` exclusively uses `call_office_com` (no `RunPs51`).
        let src = include_str!("red_flow.rs");
        let prod_code = src.split("#[cfg(test)]").next().unwrap_or(src);
        assert!(prod_code.contains("call_office_com"));
        assert!(!prod_code.contains("RunPs51"));
    }
}
