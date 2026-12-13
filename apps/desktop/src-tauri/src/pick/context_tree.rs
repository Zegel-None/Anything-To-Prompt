use crate::config::AppConfig;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

pub const ATP_CONTEXT_SCHEMA_VERSION: &str = "atp.ctx/1";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnContextPickInput {
    pub seq: usize,
    #[serde(default)]
    pub intent: Option<String>,
    #[serde(default)]
    pub badge: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub prompt_text: String,
    #[serde(default)]
    pub image_paths: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnContextRouterOutput {
    pub turn_dir: String,
    pub router_path: String,
    pub pick_count: usize,
}

#[derive(Debug, Clone, Serialize)]
struct RouterDoc {
    v: &'static str,
    policy: RouterPolicy,
    picks: Vec<RouterPickEntry>,
}

#[derive(Debug, Clone, Serialize)]
struct RouterPolicy {
    read: &'static str,
    coord: &'static str,
    img: &'static str,
}

#[derive(Debug, Clone, Serialize)]
struct RouterPickEntry {
    #[serde(skip_serializing_if = "Option::is_none")]
    read_first: Option<&'static str>,
    id: usize,
    badge: String,
    domain: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    layer: Option<String>,
    head: RouterPickHead,
    nodes: RouterPickNodes,
}

#[derive(Debug, Clone, Serialize)]
struct RouterPickHead {
    #[serde(skip_serializing_if = "Option::is_none")]
    app: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    win: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    role: Option<String>,
    label: String,
    #[serde(skip_serializing_if = "Map::is_empty")]
    facts: Map<String, Value>,
}

#[derive(Debug, Clone, Default, Serialize)]
struct RouterPickNodes {
    #[serde(skip_serializing_if = "Option::is_none")]
    visual: Option<VisualNode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file: Option<FileNode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    semantic: Option<LeafFileRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cua: Option<LeafFileRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    env: Option<LeafFileRef>,
}

#[derive(Debug, Clone, Serialize)]
struct VisualNode {
    #[serde(skip_serializing_if = "Option::is_none")]
    annotated: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    clean: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    size: Option<[u32; 2]>,
    #[serde(rename = "use")]
    use_for: Vec<&'static str>,
}

#[derive(Debug, Clone, Serialize)]
struct FileNode {
    p: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    b: Option<u64>,
    #[serde(rename = "use")]
    use_for: Vec<&'static str>,
}

#[derive(Debug, Clone, Serialize)]
struct LeafFileRef {
    p: String,
    b: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    keys: Vec<String>,
    #[serde(rename = "use")]
    use_for: Vec<&'static str>,
}

#[derive(Debug, Default)]
struct ParsedCapsule {
    header_kind: Option<String>,
    header_badge: Option<String>,
    header_app: Option<String>,
    header_gesture: Option<String>,
    header_count: Option<u64>,

    window_title: Option<String>,
    window_class: Option<String>,
    pid: Option<u64>,
    exe: Option<String>,
    framework: Option<String>,
    version_info: Map<String, Value>,
    install_dir: Option<String>,
    cmdline: Option<String>,
    process_cwd: Option<String>,

    monitor: Map<String, Value>,
    win_hwnd_hex: Option<String>,
    win_hwnd_dec: Option<i64>,
    win_rect_px: Option<[i32; 4]>,
    element_center: Map<String, Value>,
    click_point: Map<String, Value>,
    element_bbox: Map<String, Value>,
    selection_bbox: Map<String, Value>,
    drag_start: Map<String, Value>,
    drag_end: Map<String, Value>,

    uia_role: Option<String>,
    uia_patterns: Vec<String>,
    uia_runtime_id: Vec<i64>,
    selector: Option<String>,
    picked_name: Option<String>,
    picked_class: Option<String>,
    picked_automation_id: Option<String>,
    picked_rect_px: Option<[i32; 4]>,
    picked_sibling_idx: Option<i64>,
    ancestors: Vec<String>,
    text_excerpt: Option<String>,

    adapters: Map<String, Value>,
    cua: Map<String, Value>,
    sw_target_v2: Option<Value>,
    sw_summary_lines: Vec<String>,

    file_path: Option<String>,
    file_size_bytes: Option<u64>,
    file_extra: Map<String, Value>,

    annotated_path: Option<String>,
    clean_path: Option<String>,
    extra_lines: Vec<String>,
}

/// Normalizes Windows paths into forward-slash clean paths without `\\?\` UNC prefix for Agent tools.
pub fn normalize_agent_path(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('"').trim();
    let no_unc = trimmed
        .strip_prefix(r"\\?\UNC\")
        .map(|rest| format!("//{rest}"))
        .or_else(|| trimmed.strip_prefix(r"\\?\").map(|s| s.to_string()))
        .unwrap_or_else(|| trimmed.to_string());
    no_unc.replace('\\', "/")
}

/// Formats a normalized local path into a `file:///` URI safe for markdown links.
pub fn path_to_file_uri(raw: &str) -> String {
    let norm = normalize_agent_path(raw);
    let encoded = norm
        .replace('%', "%25")
        .replace(' ', "%20")
        .replace('#', "%23")
        .replace('(', "%28")
        .replace(')', "%29");
    if encoded.starts_with('/') {
        format!("file://{encoded}")
    } else {
        format!("file:///{encoded}")
    }
}

/// Formats the hidden system/additionalContext instruction for Codex (`additionalContext`) and
/// Claude Code (`--append-system-prompt`).
pub fn format_hidden_router_instruction(router_paths: &[String]) -> String {
    let norm: Vec<String> = router_paths
        .iter()
        .map(|p| normalize_agent_path(p))
        .filter(|p| !p.is_empty())
        .collect();
    if norm.is_empty() {
        return String::new();
    }
    if norm.len() == 1 {
        format!(
            "ATP pick context router ({ATP_CONTEXT_SCHEMA_VERSION}): {} — Read this JSON router first, check head first, then use read_first when relevant and read ONLY the leaf files (visual/semantic/cua/env/file) needed for the user's request.",
            norm[0]
        )
    } else {
        format!(
            "ATP pick context routers ({ATP_CONTEXT_SCHEMA_VERSION}): [{}] — Read these JSON routers first, check head first, then use read_first when relevant and read ONLY the leaf files needed for the user's request.",
            norm.join(", ")
        )
    }
}

/// Formats a single ultra-compact Markdown pointer link for Harnesses without a hidden context
/// channel (Antigravity / DSH / ACP / Universal).
pub fn format_compact_router_link(router_paths: &[String]) -> String {
    let links: Vec<String> = router_paths
        .iter()
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
        .enumerate()
        .map(|(idx, p)| {
            let uri = path_to_file_uri(p);
            if router_paths.len() == 1 {
                format!("[📎 atp-context]({uri})")
            } else {
                format!("[📎 atp-context-{}]({uri})", idx + 1)
            }
        })
        .collect();
    links.join(" ")
}

/// Extracts `annotated` & `clean` screenshot paths from an `atp.ctx/1` `router.json` file.
pub fn extract_visual_paths_from_router_file(router_path: &Path) -> Vec<String> {
    let Ok(raw) = fs::read_to_string(router_path) else {
        return Vec::new();
    };
    let Ok(val) = serde_json::from_str::<Value>(&raw) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    if let Some(picks) = val.get("picks").and_then(Value::as_array) {
        for pick in picks {
            if let Some(vis) = pick.pointer("/nodes/visual") {
                for key in ["annotated", "clean"] {
                    if let Some(p) = vis.get(key).and_then(Value::as_str) {
                        let t = p.trim();
                        if !t.is_empty() && seen.insert(t.to_ascii_lowercase()) {
                            out.push(t.to_string());
                        }
                    }
                }
            }
        }
    }
    out
}

/// Materializes an `atp.ctx/1` turn context tree under `%LOCALAPPDATA%\AnythingToPrompt\captures\turn-<id>\`
/// and registers the turn directory with `CaptureIndex` for automatic TTL cleanup.
pub fn build_turn_context_router(
    turn_id: &str,
    picks: &[TurnContextPickInput],
    cfg: &AppConfig,
) -> Result<TurnContextRouterOutput, String> {
    let base_dir = AppConfig::captures_dir();
    let out = build_turn_context_router_in_dir(&base_dir, turn_id, picks)?;
    crate::captures::register_saved_capture(Path::new(&out.turn_dir), cfg);
    Ok(out)
}

/// Pure testable core: writes `turn-<sanitized>/router.json` and per-pick leaf files inside `base_dir`.
pub fn build_turn_context_router_in_dir(
    base_dir: &Path,
    turn_id: &str,
    picks: &[TurnContextPickInput],
) -> Result<TurnContextRouterOutput, String> {
    if picks.is_empty() {
        return Err("没有可打包的拾取上下文".to_string());
    }
    let safe_id: String = turn_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let folder_name = if safe_id.starts_with("turn-") {
        safe_id
    } else if safe_id.is_empty() {
        "turn-ctx".to_string()
    } else {
        format!("turn-{safe_id}")
    };

    let turn_dir = base_dir.join(&folder_name);
    fs::create_dir_all(&turn_dir).map_err(|e| format!("创建路由目录失败: {e}"))?;

    let mut router_picks = Vec::with_capacity(picks.len());
    for (idx, pick) in picks.iter().enumerate() {
        let id = if pick.seq > 0 { pick.seq } else { idx + 1 };
        let parsed = parse_raw_capsule_text(&pick.prompt_text);
        let entry = materialize_single_pick(&turn_dir, id, pick, &parsed)?;
        router_picks.push(entry);
    }

    let mut doc = RouterDoc {
        v: ATP_CONTEXT_SCHEMA_VERSION,
        policy: RouterPolicy {
            read: "lazy_by_intent",
            coord: "rect=[x,y,w,h],pt=[x,y],unit=virtual_screen_px",
            img: "annotated=marked target;clean=unoccluded 1:1 original",
        },
        picks: router_picks,
    };
    for pick in &mut doc.picks {
        if let Some(ref mut win) = pick.head.win {
            *win = crate::pick::redaction::redact_sensitive_text(win);
        }
        pick.head.label = crate::pick::redaction::redact_sensitive_text(&pick.head.label);
        for v in pick.head.facts.values_mut() {
            redact_leaf_value(v);
        }
    }

    let router_path = turn_dir.join("router.json");
    let serialized =
        serde_json::to_string(&doc).map_err(|e| format!("序列化 router.json 失败: {e}"))?;
    fs::write(&router_path, serialized.as_bytes())
        .map_err(|e| format!("写入 router.json 失败: {e}"))?;

    Ok(TurnContextRouterOutput {
        turn_dir: normalize_agent_path(&turn_dir.to_string_lossy()),
        router_path: normalize_agent_path(&router_path.to_string_lossy()),
        pick_count: picks.len(),
    })
}

fn materialize_single_pick(
    turn_dir: &Path,
    id: usize,
    input: &TurnContextPickInput,
    parsed: &ParsedCapsule,
) -> Result<RouterPickEntry, String> {
    let badge = if !input.badge.trim().is_empty() {
        input.badge.trim().to_string()
    } else if let Some(b) = parsed.header_badge.as_deref() {
        b.to_string()
    } else {
        circled_badge(id)
    };

    let domain = infer_domain(input, parsed);
    let layer = infer_layer(&domain, parsed);
    let pick_dir = turn_dir.join(id.to_string());

    // 1. Visual node (deduplicated annotated + clean screenshots, zero file copies)
    let visual = build_visual_node(input, parsed);

    // 2. Direct local source file node (for file / image / video / audio / CAD / Office doc paths)
    let file_node = build_file_node(&domain, parsed);

    // 3. Semantic leaf (`<id>/semantic.json`)
    let semantic_obj = build_semantic_leaf(&domain, layer.as_deref(), input, parsed);
    let semantic_ref = write_leaf_json(
        &pick_dir,
        "semantic.json",
        &semantic_obj,
        semantic_use_tags(&domain),
    )?;

    // 4. CUA leaf (`<id>/cua.json`, only when GUI window/coords present)
    let cua_obj = build_cua_leaf(parsed);
    let cua_ref = if cua_obj.is_empty() {
        None
    } else {
        write_leaf_json(
            &pick_dir,
            "cua.json",
            &cua_obj,
            vec!["desktop_click", "desktop_type", "desktop_drag", "cua_driver"],
        )?
    };

    // 5. Env diagnostic leaf (`<id>/env.json`, only when process/monitor/runtime info present)
    let env_obj = build_env_leaf(parsed);
    let env_ref = if env_obj.is_empty() {
        None
    } else {
        write_leaf_json(
            &pick_dir,
            "env.json",
            &env_obj,
            vec!["process_debug", "install_path", "cmdline", "dpi_debug"],
        )?
    };

    let mut head = build_pick_head(&domain, input, parsed);
    // Only emit hints for available evidence. Never promote arbitrary user text to instructions.
    let read_first = match input.intent.as_deref() {
        Some("visual") if visual.is_some() => Some("visual"),
        Some("file") if file_node.is_some() => Some("file"),
        Some("semantic") if semantic_ref.is_some() => Some("semantic"),
        Some("env") if env_ref.is_some() => Some("env"),
        Some("cua") if cua_ref.is_some() => Some("cua"),
        _ => None,
    };
    // A locator plus a bounded element supports a stronger identity than coordinates alone.
    if cua_ref.is_some() {
        let locator = parsed.selector.as_ref().is_some_and(|s| !s.trim().is_empty())
            || !parsed.uia_runtime_id.is_empty();
        let bounded = parsed.picked_rect_px.is_some() || !parsed.element_bbox.is_empty();
        let evidence = match (locator, bounded) {
            (true, true) => "locator_and_bounds",
            (true, false) => "locator_only",
            (false, true) => "bounds_only",
            _ => "unverified",
        };
        head.facts.insert("grounding".into(), json!(evidence));
    }
    Ok(RouterPickEntry {
        read_first,
        id,
        badge,
        domain,
        layer,
        head,
        nodes: RouterPickNodes {
            visual,
            file: file_node,
            semantic: semantic_ref,
            cua: cua_ref,
            env: env_ref,
        },
    })
}

fn redact_leaf_value(val: &mut Value) {
    match val {
        Value::String(s) => {
            *s = crate::pick::redaction::redact_sensitive_text(s);
        }
        Value::Array(arr) => {
            for item in arr {
                redact_leaf_value(item);
            }
        }
        Value::Object(map) => {
            for v in map.values_mut() {
                redact_leaf_value(v);
            }
        }
        _ => {}
    }
}

fn write_leaf_json(
    pick_dir: &Path,
    filename: &str,
    obj: &Map<String, Value>,
    use_for: Vec<&'static str>,
) -> Result<Option<LeafFileRef>, String> {
    if obj.is_empty() {
        return Ok(None);
    }
    let mut redacted_obj = obj.clone();
    for v in redacted_obj.values_mut() {
        redact_leaf_value(v);
    }
    fs::create_dir_all(pick_dir).map_err(|e| format!("创建节点目录失败: {e}"))?;
    let path = pick_dir.join(filename);
    let raw = serde_json::to_string(&redacted_obj)
        .map_err(|e| format!("序列化 {filename} 失败: {e}"))?;
    let bytes = raw.len();
    fs::write(&path, raw.as_bytes()).map_err(|e| format!("写入 {filename} 失败: {e}"))?;
    let keys = redacted_obj.keys().cloned().collect();
    Ok(Some(LeafFileRef {
        p: normalize_agent_path(&path.to_string_lossy()),
        b: bytes,
        keys,
        use_for,
    }))
}

fn circled_badge(seq: usize) -> String {
    const CIRCLED: &[&str] = &[
        "", "①", "②", "③", "④", "⑤", "⑥", "⑦", "⑧", "⑨", "⑩", "⑪", "⑫", "⑬", "⑭", "⑮", "⑯",
        "⑰", "⑱", "⑲", "⑳",
    ];
    if seq > 0 && seq < CIRCLED.len() {
        CIRCLED[seq].to_string()
    } else {
        format!("#{seq}")
    }
}

fn infer_domain(input: &TurnContextPickInput, parsed: &ParsedCapsule) -> String {
    let raw_kind = parsed
        .header_kind
        .as_deref()
        .or_else(|| (!input.kind.trim().is_empty()).then_some(input.kind.as_str()))
        .unwrap_or("")
        .to_ascii_lowercase();

    if parsed.sw_target_v2.is_some() || raw_kind.contains("solidworks") {
        return "cad.solidworks".to_string();
    }
    if parsed.adapters.contains_key("autocad") || raw_kind.contains("autocad") {
        return "cad.autocad".to_string();
    }
    if raw_kind.contains("excel") {
        return "office.excel".to_string();
    }
    if raw_kind.contains("word") {
        return "office.word".to_string();
    }
    if raw_kind.contains("ppt") || raw_kind.contains("powerpoint") {
        return "office.ppt".to_string();
    }
    if raw_kind.contains("visio") || parsed.adapters.contains_key("visio") {
        return "office.visio".to_string();
    }
    if raw_kind.contains("pdf") || parsed.adapters.contains_key("pdf") {
        return "pdf".to_string();
    }
    if raw_kind.contains("quick_search") || raw_kind.contains("explorer") {
        if let Some(fp) = parsed.file_path.as_deref() {
            let ext = Path::new(fp)
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if matches!(
                ext.as_str(),
                "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "svg" | "ico" | "tif" | "tiff"
            ) {
                return "media.image".to_string();
            }
            if matches!(
                ext.as_str(),
                "mp4" | "mov" | "mkv" | "webm" | "avi" | "flv" | "wmv" | "m4v"
            ) {
                return "media.video".to_string();
            }
            if matches!(ext.as_str(), "mp3" | "wav" | "flac" | "aac" | "ogg" | "m4a") {
                return "media.audio".to_string();
            }
            if matches!(ext.as_str(), "sldprt" | "sldasm" | "slddrw") {
                return "cad.solidworks".to_string();
            }
        }
        return if raw_kind.contains("folder") {
            "folder".to_string()
        } else {
            "file".to_string()
        };
    }
    if raw_kind.contains("red") {
        return "region.red".to_string();
    }
    if raw_kind.contains("element_group") || raw_kind.contains("group") {
        return "ui.group".to_string();
    }
    if parsed.adapters.contains_key("browser") {
        return "web".to_string();
    }
    if parsed.adapters.contains_key("ide") {
        return "ide".to_string();
    }
    if parsed.adapters.contains_key("terminal") {
        return "terminal".to_string();
    }
    "ui.tap".to_string()
}

fn infer_layer(domain: &str, parsed: &ParsedCapsule) -> Option<String> {
    if parsed.sw_target_v2.is_some()
        || domain.starts_with("office.")
        || domain == "cad.autocad"
    {
        return Some("com".to_string());
    }
    if matches!(
        domain,
        "file" | "folder" | "media.image" | "media.video" | "media.audio"
    ) {
        return Some("fs".to_string());
    }
    if domain == "region.red" {
        return Some("vision".to_string());
    }
    if domain == "pdf" {
        return Some("ocr".to_string());
    }
    if parsed.selector.is_some() || parsed.uia_role.is_some() {
        return Some("uia".to_string());
    }
    None
}

fn semantic_use_tags(domain: &str) -> Vec<&'static str> {
    match domain {
        "cad.solidworks" => vec!["cad_api", "geometry", "feature_tree", "persist_id"],
        "cad.autocad" => vec!["cad_api", "dwg_entities", "layers"],
        d if d.starts_with("office.") => vec!["doc_edit", "formula_or_text", "com_object"],
        "pdf" => vec!["read_text", "ocr_blocks", "page_context"],
        "media.video" | "media.image" | "media.audio" => {
            vec!["media_meta", "process_media", "file_info"]
        }
        "file" | "folder" => vec!["file_info", "dir_preview", "git_context"],
        "web" => vec!["dom_inspect", "web_url", "code_edit"],
        "ide" => vec!["code_edit", "workspace_context", "locate_source"],
        "region.red" => vec!["region_context", "adapter_meta", "code_edit"],
        _ => vec!["code_edit", "locate_source", "uia_tree", "full_text"],
    }
}

fn build_visual_node(input: &TurnContextPickInput, parsed: &ParsedCapsule) -> Option<VisualNode> {
    let mut annotated = parsed
        .annotated_path
        .as_deref()
        .map(normalize_agent_path)
        .filter(|s| !s.is_empty());
    let mut clean = parsed
        .clean_path
        .as_deref()
        .map(normalize_agent_path)
        .filter(|s| !s.is_empty());

    for img in &input.image_paths {
        let norm = normalize_agent_path(img);
        if norm.is_empty() {
            continue;
        }
        if norm.to_ascii_lowercase().contains("-clean.") {
            if clean.is_none() {
                clean = Some(norm);
            }
        } else if annotated.is_none() {
            annotated = Some(norm);
        } else if clean.is_none() && annotated.as_deref() != Some(norm.as_str()) {
            clean = Some(norm);
        }
    }

    if annotated.is_none() && clean.is_none() {
        return None;
    }
    let size = annotated
        .as_deref()
        .or(clean.as_deref())
        .and_then(|p| image::image_dimensions(Path::new(p)).ok())
        .map(|(w, h)| [w, h]);

    Some(VisualNode {
        annotated,
        clean,
        size,
        use_for: vec!["ui_style", "layout", "visual_verify", "unseen_text"],
    })
}

fn build_file_node(domain: &str, parsed: &ParsedCapsule) -> Option<FileNode> {
    let raw = parsed.file_path.as_deref().or_else(|| {
        parsed
            .sw_target_v2
            .as_ref()
            .and_then(|v| v.pointer("/doc_context/doc/path"))
            .and_then(Value::as_str)
    })?;
    let p = normalize_agent_path(raw);
    if p.is_empty() {
        return None;
    }
    let b = parsed
        .file_size_bytes
        .or_else(|| fs::metadata(Path::new(&p)).ok().map(|m| m.len()));
    let use_for = match domain {
        "media.video" | "media.image" | "media.audio" => vec!["process_media", "read_source"],
        "cad.solidworks" | "cad.autocad" => vec!["cad_file", "read_source"],
        "folder" => vec!["list_dir", "search_files"],
        _ => vec!["read_source", "edit_file"],
    };
    Some(FileNode { p, b, use_for })
}

fn build_pick_head(
    domain: &str,
    input: &TurnContextPickInput,
    parsed: &ParsedCapsule,
) -> RouterPickHead {
    let app = parsed.header_app.clone().or_else(|| {
        parsed
            .exe
            .as_deref()
            .and_then(|e| Path::new(e).file_name())
            .and_then(|n| n.to_str())
            .map(|s| s.to_string())
    });
    let win = parsed
        .window_title
        .clone()
        .filter(|s| !s.trim().is_empty());
    let role = parsed
        .uia_role
        .clone()
        .or_else(|| {
            parsed
                .cua
                .get("control_type")
                .and_then(Value::as_str)
                .map(|s| s.to_string())
        })
        .filter(|s| !s.trim().is_empty());

    let label = parsed
        .picked_name
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            let d = input.display_name.trim();
            (!d.is_empty()).then_some(d)
        })
        .or_else(|| {
            let t = input.title.trim();
            (!t.is_empty()).then_some(t)
        })
        .unwrap_or(domain)
        .to_string();

    let mut facts = Map::new();

    if let Some(sw) = &parsed.sw_target_v2 {
        if let Some(title) = sw.pointer("/doc_context/doc/title").and_then(Value::as_str) {
            if !title.is_empty() {
                facts.insert("doc".into(), json!(title));
            }
        }
        if let Some(cfg) = sw
            .pointer("/doc_context/doc/active_config")
            .and_then(Value::as_str)
        {
            if !cfg.is_empty() {
                facts.insert("config".into(), json!(cfg));
            }
        }
        if let Some(arr) = sw.get("targets").and_then(Value::as_array) {
            facts.insert("target_count".into(), json!(arr.len()));
            if let Some(first) = arr.first() {
                if let Some(st) = first.get("select_type_name").and_then(Value::as_str) {
                    facts.insert("entity".into(), json!(st));
                }
                if let Some(of) = first
                    .pointer("/details/owner_feature")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    facts.insert("owner_feature".into(), json!(of));
                }
            }
        }
    }
    if let Some(ide) = parsed.adapters.get("ide").and_then(Value::as_object) {
        if let Some(ws) = ide.get("workspace_name") {
            facts.insert("ws".into(), ws.clone());
        }
        if let Some(tab) = ide.get("active_editor_tab") {
            facts.insert("tab".into(), tab.clone());
        }
    }
    if let Some(web) = parsed.adapters.get("browser").and_then(Value::as_object) {
        if let Some(url) = web.get("url") {
            facts.insert("url".into(), url.clone());
        }
    }
    if let Some(count) = parsed.header_count {
        facts.insert("count".into(), json!(count));
    }
    if let Some(g) = &parsed.header_gesture {
        facts.insert("gesture".into(), json!(g));
    }
    if let Some(first_meaningful_ancestor) = parsed.ancestors.first() {
        facts.insert("container".into(), json!(first_meaningful_ancestor));
    }
    if let Some(sb) = parsed.file_size_bytes {
        facts.insert("bytes".into(), json!(sb));
    }
    if let Some(branch) = parsed.file_extra.get("git_branch") {
        facts.insert("git_branch".into(), branch.clone());
    }

    RouterPickHead {
        app,
        win,
        role,
        label: truncate_chars(&label, 140),
        facts,
    }
}

fn build_semantic_leaf(
    domain: &str,
    layer: Option<&str>,
    input: &TurnContextPickInput,
    parsed: &ParsedCapsule,
) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("domain".into(), json!(domain));
    if let Some(l) = layer {
        m.insert("layer".into(), json!(l));
    }
    if let Some(sel) = &parsed.selector {
        m.insert("selector".into(), json!(sel));
    }

    let mut elem = Map::new();
    if let Some(r) = &parsed.uia_role {
        elem.insert("role".into(), json!(r));
    }
    if let Some(n) = &parsed.picked_name {
        elem.insert("name".into(), json!(n));
    }
    if let Some(cls) = &parsed.picked_class {
        elem.insert("class".into(), json!(cls));
    }
    if let Some(aid) = &parsed.picked_automation_id {
        if !aid.is_empty() {
            elem.insert("automation_id".into(), json!(aid));
        }
    }
    if let Some(rect) = parsed.picked_rect_px {
        elem.insert("rect_px".into(), json!(rect));
    }
    if let Some(idx) = parsed.picked_sibling_idx {
        elem.insert("sibling_idx".into(), json!(idx));
    }
    if !parsed.uia_patterns.is_empty() {
        elem.insert("patterns".into(), json!(parsed.uia_patterns));
    }
    if !elem.is_empty() {
        m.insert("element".into(), Value::Object(elem));
    }

    if !parsed.ancestors.is_empty() {
        m.insert("ancestors".into(), json!(parsed.ancestors));
    }
    if let Some(txt) = &parsed.text_excerpt {
        if parsed.picked_name.as_deref() != Some(txt.as_str()) {
            m.insert("text".into(), json!(txt));
        }
    }
    if !parsed.adapters.is_empty() {
        m.insert("adapter".into(), Value::Object(parsed.adapters.clone()));
    }
    if let Some(sw) = &parsed.sw_target_v2 {
        m.insert("sw_target_v2".into(), sw.clone());
    }
    if !parsed.sw_summary_lines.is_empty() {
        m.insert("sw_summary".into(), json!(parsed.sw_summary_lines));
    }
    if let Some(fp) = &parsed.file_path {
        let mut fm = parsed.file_extra.clone();
        fm.insert("path".into(), json!(normalize_agent_path(fp)));
        if let Some(sz) = parsed.file_size_bytes {
            fm.insert("size_bytes".into(), json!(sz));
        }
        m.insert("file".into(), Value::Object(fm));
    }
    if !parsed.extra_lines.is_empty() {
        m.insert("extra".into(), json!(parsed.extra_lines));
    }

    if m.len() <= 2 && !input.prompt_text.trim().is_empty() {
        m.insert("raw".into(), json!(input.prompt_text.trim()));
    }
    m
}

fn build_cua_leaf(parsed: &ParsedCapsule) -> Map<String, Value> {
    let mut m = Map::new();

    if let Some(dm) = parsed.cua.get("delivery_mode") {
        m.insert("delivery_mode".into(), dm.clone());
    }
    if let Some(pid) = parsed.cua.get("pid").cloned().or_else(|| parsed.pid.map(|p| json!(p))) {
        m.insert("pid".into(), pid);
    }
    if let Some(hex) = parsed
        .cua
        .get("hwnd_hex")
        .cloned()
        .or_else(|| parsed.win_hwnd_hex.as_ref().map(|h| json!(h)))
    {
        m.insert("hwnd_hex".into(), hex);
    }
    if let Some(dec) = parsed
        .cua
        .get("hwnd_dec")
        .cloned()
        .or_else(|| parsed.win_hwnd_dec.map(|d| json!(d)))
    {
        m.insert("hwnd_dec".into(), dec);
    }
    if let Some(sc) = parsed
        .cua
        .get("scale")
        .cloned()
        .or_else(|| parsed.monitor.get("dpi_scale").cloned())
    {
        m.insert("scale".into(), sc);
    }
    if let Some(wr) = parsed.win_rect_px {
        m.insert("win_rect_px".into(), json!(wr));
    }

    let mut target = Map::new();
    for (src, dst) in [
        ("control_type", "control_type"),
        ("automation_id", "automation_id"),
        ("name", "name"),
        ("rel_pt_px", "rel_pt_px"),
        ("rel_pt_dip", "rel_pt_dip"),
        ("rel_rect_px", "rel_rect_px"),
        ("rel_rect_dip", "rel_rect_dip"),
    ] {
        if let Some(v) = parsed.cua.get(src) {
            if v.as_str().map(|s| !s.is_empty()).unwrap_or(true) {
                target.insert(dst.into(), v.clone());
            }
        }
    }
    if let Some(v) = parsed.click_point.get("px") {
        target.insert("click_px".into(), v.clone());
    }
    if let Some(v) = parsed.element_center.get("px") {
        target.insert("center_px".into(), v.clone());
    }
    if let Some(v) = parsed
        .element_bbox
        .get("px")
        .or_else(|| parsed.selection_bbox.get("px"))
    {
        target.insert("bbox_px".into(), v.clone());
    }
    if let Some(v) = parsed
        .click_point
        .get("norm1000")
        .or_else(|| parsed.element_center.get("norm1000"))
    {
        target.insert("norm1000".into(), v.clone());
    }
    if let Some(v) = parsed
        .click_point
        .get("win_ratio")
        .or_else(|| parsed.element_center.get("win_ratio"))
    {
        target.insert("win_ratio".into(), v.clone());
    }
    if let Some(v) = parsed.drag_start.get("px") {
        target.insert("drag_start_px".into(), v.clone());
    }
    if let Some(v) = parsed.drag_end.get("px") {
        target.insert("drag_end_px".into(), v.clone());
    }
    if !target.is_empty() {
        m.insert("target".into(), Value::Object(target));
    }
    if let Some(mp) = parsed.cua.get("menu_path") {
        if mp.as_array().map(|a| !a.is_empty()).unwrap_or(false) {
            m.insert("menu_path".into(), mp.clone());
        }
    }
    m
}

fn build_env_leaf(parsed: &ParsedCapsule) -> Map<String, Value> {
    let mut m = Map::new();
    if let Some(exe) = &parsed.exe {
        m.insert("exe".into(), json!(normalize_agent_path(exe)));
    }
    if let Some(fw) = &parsed.framework {
        m.insert("framework".into(), json!(fw));
    }
    if let Some(wc) = &parsed.window_class {
        m.insert("window_class".into(), json!(wc));
    }
    if !parsed.version_info.is_empty() {
        m.insert("version".into(), Value::Object(parsed.version_info.clone()));
    }
    if let Some(dir) = &parsed.install_dir {
        m.insert("install_dir".into(), json!(normalize_agent_path(dir)));
    }
    if let Some(cwd) = &parsed.process_cwd {
        m.insert("cwd".into(), json!(normalize_agent_path(cwd)));
    }
    if let Some(cmd) = &parsed.cmdline {
        m.insert("cmdline".into(), json!(cmd));
    }
    if !parsed.monitor.is_empty() {
        m.insert("monitor".into(), Value::Object(parsed.monitor.clone()));
    }
    if !parsed.uia_runtime_id.is_empty() {
        m.insert("runtime_id".into(), json!(parsed.uia_runtime_id));
    }
    m
}

fn parse_raw_capsule_text(raw: &str) -> ParsedCapsule {
    let mut out = ParsedCapsule::default();
    let lines: Vec<&str> = raw.lines().collect();
    let mut i = 0;

    enum Section {
        Root,
        Grounding,
        PickedElement,
        TextExcerpt,
        CuaTarget,
        Adapter(String),
    }
    let mut section = Section::Root;
    let mut text_buf: Vec<String> = Vec::new();

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();
        i += 1;

        if trimmed.is_empty() {
            continue;
        }
        if trimmed == "[/DSB-PICK]" || trimmed == "[/ATP-PICK]" {
            break;
        }
        if trimmed == "[CUA-TARGET]" {
            flush_text_excerpt(&mut text_buf, &mut out);
            section = Section::CuaTarget;
            continue;
        }
        if trimmed == "[/CUA-TARGET]" {
            section = Section::Root;
            continue;
        }
        if trimmed.starts_with("[DSB-PICK") || trimmed.starts_with("[ATP-PICK") {
            parse_header_line(trimmed, &mut out);
            section = Section::Root;
            continue;
        }
        if let Some(sw_json) = trimmed.strip_prefix("[SW-TARGET v2]") {
            if let Ok(v) = serde_json::from_str::<Value>(sw_json.trim()) {
                out.sw_target_v2 = Some(v);
            }
            continue;
        }

        let is_indented = line.starts_with("  ") || line.starts_with('\t');
        if !is_indented && !matches!(section, Section::CuaTarget) {
            if matches!(section, Section::TextExcerpt) {
                if is_known_root_key(trimmed) {
                    flush_text_excerpt(&mut text_buf, &mut out);
                    section = Section::Root;
                } else {
                    text_buf.push(line.to_string());
                    continue;
                }
            } else {
                section = Section::Root;
            }
        }

        match &mut section {
            Section::CuaTarget => parse_cua_line(trimmed, &mut out.cua),
            Section::Grounding => parse_grounding_line(trimmed, &mut out),
            Section::PickedElement => {
                if let Some(rest) = trimmed.strip_prefix("name:") {
                    let v = rest.trim();
                    if !v.is_empty() {
                        out.picked_name = Some(v.to_string());
                    }
                } else if let Some(rest) = trimmed.strip_prefix("class_name:") {
                    let v = rest.trim();
                    if !v.is_empty() {
                        out.picked_class = Some(v.to_string());
                    }
                } else if let Some(rest) = trimmed.strip_prefix("automation_id:") {
                    let v = rest.trim().trim_matches('"');
                    if !v.is_empty() {
                        out.picked_automation_id = Some(v.to_string());
                    }
                } else if let Some(rest) = trimmed.strip_prefix("uia_ancestors (inner->outer):") {
                    out.ancestors = parse_clean_ancestors(rest.trim());
                } else if trimmed == "text_pattern_excerpt:" {
                    section = Section::TextExcerpt;
                } else if let Some(rest) = trimmed.strip_prefix("text_pattern_excerpt:") {
                    let v = rest.trim();
                    if !v.is_empty() {
                        text_buf.push(v.to_string());
                    }
                    section = Section::TextExcerpt;
                } else {
                    out.extra_lines.push(trimmed.to_string());
                }
            }
            Section::TextExcerpt => {
                text_buf.push(line.to_string());
            }
            Section::Adapter(ad_name) => {
                let entry = out
                    .adapters
                    .entry(ad_name.clone())
                    .or_insert_with(|| Value::Object(Map::new()));
                if let Some(obj) = entry.as_object_mut() {
                    if let Some((k, v)) = trimmed.split_once(':') {
                        let key = k.trim();
                        let val = v.trim();
                        if !key.is_empty() && !val.is_empty() {
                            obj.insert(key.to_string(), json!(val));
                        }
                    } else {
                        let arr = obj
                            .entry("lines".to_string())
                            .or_insert_with(|| Value::Array(Vec::new()));
                        if let Some(list) = arr.as_array_mut() {
                            list.push(json!(trimmed));
                        }
                    }
                }
            }
            Section::Root => {
                if trimmed == "computer_use_grounding:" {
                    section = Section::Grounding;
                } else if let Some(rest) = trimmed.strip_prefix("picked_element:") {
                    parse_picked_element_header(rest.trim(), &mut out);
                    section = Section::PickedElement;
                } else if let Some(rest) = trimmed.strip_prefix("adapter[") {
                    if let Some(ad_name) = rest.strip_suffix("]:") {
                        section = Section::Adapter(ad_name.trim().to_string());
                    }
                } else if let Some(rest) = trimmed.strip_prefix("window_title:") {
                    out.window_title = non_empty(rest);
                } else if let Some(rest) = trimmed.strip_prefix("window_class:") {
                    out.window_class = non_empty(rest);
                } else if let Some(rest) = trimmed.strip_prefix("process:") {
                    parse_process_line(rest.trim(), &mut out);
                } else if let Some(rest) = trimmed.strip_prefix("version_info:") {
                    parse_kv_pairs_into(rest.trim(), &mut out.version_info);
                } else if let Some(rest) = trimmed.strip_prefix("install_dir:") {
                    out.install_dir = non_empty(rest);
                } else if let Some(rest) = trimmed.strip_prefix("cmdline:") {
                    out.cmdline = non_empty(rest);
                } else if let Some(rest) = trimmed.strip_prefix("process_cwd:") {
                    out.process_cwd = non_empty(rest);
                } else if let Some(rest) = trimmed.strip_prefix("screenshot_annotated_path:") {
                    out.annotated_path = non_empty(rest);
                } else if let Some(rest) = trimmed.strip_prefix("screenshot_clean_path:") {
                    out.clean_path = non_empty(rest);
                } else if let Some(rest) = trimmed.strip_prefix("screenshot_path:") {
                    if out.annotated_path.is_none() {
                        out.annotated_path = non_empty(rest);
                    }
                } else if trimmed.starts_with("instruction:") {
                    // Omitted: global `policy.img` encodes dual-image rules once at root.
                } else if let Some(rest) = trimmed.strip_prefix("path:") {
                    out.file_path = non_empty(rest);
                } else if let Some(rest) = trimmed.strip_prefix("office_document_path:") {
                    out.file_path = non_empty(rest);
                } else if let Some(rest) = trimmed.strip_prefix("size_bytes:") {
                    out.file_size_bytes = rest.trim().parse::<u64>().ok();
                } else if let Some(rest) = trimmed.strip_prefix("git_branch:") {
                    if let Some(v) = non_empty(rest) {
                        out.file_extra.insert("git_branch".into(), json!(v));
                    }
                } else if let Some(rest) = trimmed.strip_prefix("folder_summary:") {
                    parse_kv_pairs_into(rest.trim(), &mut out.file_extra);
                } else if let Some(rest) = trimmed.strip_prefix("children_preview:") {
                    let items: Vec<String> = rest
                        .split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                    if !items.is_empty() {
                        out.file_extra.insert("children_preview".into(), json!(items));
                    }
                } else if trimmed.starts_with("SolidWorks 目标:") || trimmed.starts_with("- #") {
                    out.sw_summary_lines.push(trimmed.to_string());
                } else if trimmed.starts_with("text_pattern_excerpt:") {
                    let rest = trimmed.trim_start_matches("text_pattern_excerpt:").trim();
                    if !rest.is_empty() {
                        text_buf.push(rest.to_string());
                    }
                    section = Section::TextExcerpt;
                } else {
                    out.extra_lines.push(trimmed.to_string());
                }
            }
        }
    }

    flush_text_excerpt(&mut text_buf, &mut out);
    out
}

fn is_known_root_key(trimmed: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "screenshot_annotated_path:",
        "screenshot_clean_path:",
        "screenshot_path:",
        "instruction:",
        "adapter[",
        "[CUA-TARGET]",
        "[/DSB-PICK]",
        "[/ATP-PICK]",
        "computer_use_grounding:",
        "picked_element:",
        "window_title:",
        "process:",
    ];
    PREFIXES.iter().any(|p| trimmed.starts_with(p))
}

fn flush_text_excerpt(buf: &mut Vec<String>, out: &mut ParsedCapsule) {
    if !buf.is_empty() {
        let joined = buf.join("\n").trim().to_string();
        if !joined.is_empty() {
            out.text_excerpt = Some(joined);
        }
        buf.clear();
    }
}

fn non_empty(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.is_empty() {
        None
    } else {
        Some(t.to_string())
    }
}

fn parse_header_line(trimmed: &str, out: &mut ParsedCapsule) {
    let inner = trimmed
        .trim_start_matches('[')
        .trim_end_matches(']')
        .replace('|', " ");
    let mut kv = Map::new();
    parse_kv_pairs_into(&inner, &mut kv);
    if let Some(v) = kv.get("kind").and_then(Value::as_str) {
        out.header_kind = Some(v.to_string());
    }
    if let Some(v) = kv.get("badge").and_then(Value::as_str) {
        out.header_badge = Some(v.to_string());
    }
    if let Some(v) = kv.get("app").and_then(Value::as_str) {
        out.header_app = Some(v.to_string());
    }
    if let Some(v) = kv.get("gesture").and_then(Value::as_str) {
        out.header_gesture = Some(v.to_string());
    }
    if let Some(v) = kv.get("count").and_then(Value::as_u64) {
        out.header_count = Some(v);
    }
}

fn parse_process_line(raw: &str, out: &mut ParsedCapsule) {
    let mut kv = Map::new();
    parse_kv_pairs_into(raw, &mut kv);
    if let Some(pid) = kv.get("pid").and_then(Value::as_u64) {
        out.pid = Some(pid);
    }
    if let Some(exe) = kv.get("exe").and_then(Value::as_str) {
        out.exe = Some(exe.to_string());
    }
    if let Some(fw) = kv.get("framework").and_then(Value::as_str) {
        out.framework = Some(fw.to_string());
    }
}

fn parse_picked_element_header(raw: &str, out: &mut ParsedCapsule) {
    let mut kv = Map::new();
    parse_kv_pairs_into(raw, &mut kv);
    if let Some(t) = kv.get("type").and_then(Value::as_str) {
        if out.uia_role.is_none() {
            out.uia_role = Some(t.to_string());
        }
    }
    if let Some(idx) = kv.get("sibling_index").and_then(Value::as_i64) {
        out.picked_sibling_idx = Some(idx);
    }
    if let Some(rect_str) = kv.get("rect").and_then(Value::as_str) {
        out.picked_rect_px = parse_rect_token(rect_str);
    }
}

fn parse_grounding_line(trimmed: &str, out: &mut ParsedCapsule) {
    if let Some(rest) = trimmed.strip_prefix("monitor:") {
        let mut kv = Map::new();
        parse_kv_pairs_into(rest.trim(), &mut kv);
        if let Some(v) = kv.get("index").and_then(Value::as_i64) {
            out.monitor.insert("idx".into(), json!(v));
        }
        if let Some(v) = kv.get("primary").and_then(Value::as_bool) {
            out.monitor.insert("primary".into(), json!(v));
        }
        if let Some(s) = kv.get("origin").and_then(Value::as_str) {
            if let Some(pt) = parse_pair_i32(s) {
                out.monitor.insert("origin".into(), json!(pt));
            }
        }
        if let Some(s) = kv.get("physical").and_then(Value::as_str) {
            if let Some(wh) = parse_wh_i32(s) {
                out.monitor.insert("phys".into(), json!(wh));
            }
        }
        if let Some(s) = kv.get("logical").and_then(Value::as_str) {
            if let Some(wh) = parse_wh_i32(s) {
                out.monitor.insert("dip".into(), json!(wh));
            }
        }
        if let Some(v) = kv.get("dpi_scale") {
            out.monitor.insert("dpi_scale".into(), v.clone());
        }
    } else if let Some(rest) = trimmed.strip_prefix("window:") {
        let mut kv = Map::new();
        parse_kv_pairs_into(rest.trim(), &mut kv);
        if let Some(h) = kv.get("hwnd").and_then(Value::as_str) {
            out.win_hwnd_hex = Some(h.to_string());
        }
        if let Some(r) = kv.get("rect_px").and_then(Value::as_str) {
            if let Some(xywh) = parse_quad_i32(r) {
                out.win_rect_px = Some(xywh);
            }
        }
    } else if let Some(rest) = trimmed.strip_prefix("element_center:") {
        parse_coord_tokens(rest.trim(), &mut out.element_center, false);
    } else if let Some(rest) = trimmed.strip_prefix("bbox_center:") {
        parse_coord_tokens(rest.trim(), &mut out.element_center, false);
    } else if let Some(rest) = trimmed.strip_prefix("click_point:") {
        parse_coord_tokens(rest.trim(), &mut out.click_point, false);
    } else if let Some(rest) = trimmed.strip_prefix("element_bbox:") {
        parse_coord_tokens(rest.trim(), &mut out.element_bbox, true);
    } else if let Some(rest) = trimmed.strip_prefix("selection_bbox:") {
        parse_coord_tokens(rest.trim(), &mut out.selection_bbox, true);
    } else if let Some(rest) = trimmed.strip_prefix("drag_start:") {
        parse_coord_tokens(rest.trim(), &mut out.drag_start, false);
    } else if let Some(rest) = trimmed.strip_prefix("drag_end:") {
        parse_coord_tokens(rest.trim(), &mut out.drag_end, false);
    } else if let Some(rest) = trimmed.strip_prefix("uia_affordance:") {
        let mut kv = Map::new();
        parse_kv_pairs_into(rest.trim(), &mut kv);
        if let Some(t) = kv.get("type").and_then(Value::as_str) {
            out.uia_role = Some(t.to_string());
        }
        if let Some(pats) = kv.get("patterns").and_then(Value::as_str) {
            out.uia_patterns = pats
                .trim_matches(|c| c == '[' || c == ']')
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
        }
        if let Some(rid) = kv.get("runtime_id").and_then(Value::as_str) {
            out.uia_runtime_id = rid
                .trim_matches(|c| c == '[' || c == ']')
                .split(',')
                .filter_map(|s| s.trim().parse::<i64>().ok())
                .collect();
        }
    } else if let Some(rest) = trimmed.strip_prefix("selector:") {
        out.selector = non_empty(rest);
    }
}

fn parse_cua_line(trimmed: &str, cua: &mut Map<String, Value>) {
    let Some((k, v)) = trimmed.split_once(':') else {
        return;
    };
    let key = k.trim();
    let val = v.trim();
    match key {
        "delivery_mode" => {
            if !val.is_empty() {
                cua.insert("delivery_mode".into(), json!(val));
            }
        }
        "pid" => {
            if let Ok(n) = val.parse::<u64>() {
                cua.insert("pid".into(), json!(n));
            }
        }
        "hwnd" => {
            let hex = val.split_whitespace().next().unwrap_or("");
            if !hex.is_empty() {
                cua.insert("hwnd_hex".into(), json!(hex));
            }
            if let Some(dec_start) = val.find("dec=") {
                let dec_str = &val[dec_start + 4..];
                let dec_num: String = dec_str
                    .chars()
                    .take_while(|c| c.is_ascii_digit() || *c == '-')
                    .collect();
                if let Ok(d) = dec_num.parse::<i64>() {
                    cua.insert("hwnd_dec".into(), json!(d));
                }
            }
        }
        "rel_pt" => {
            let mut kv = Map::new();
            parse_kv_pairs_into(val, &mut kv);
            if let Some(px) = kv.get("px").and_then(Value::as_str).and_then(parse_pair_i32) {
                cua.insert("rel_pt_px".into(), json!(px));
            }
            if let Some(dip) = kv
                .get("dip")
                .and_then(Value::as_str)
                .and_then(parse_pair_i32)
            {
                cua.insert("rel_pt_dip".into(), json!(dip));
            }
            if let Some(sc) = kv.get("scale") {
                cua.insert("scale".into(), sc.clone());
            }
        }
        "rel_rect" => {
            let mut kv = Map::new();
            parse_kv_pairs_into(val, &mut kv);
            if let Some(px) = kv
                .get("px")
                .and_then(Value::as_str)
                .and_then(parse_xywh_named)
            {
                cua.insert("rel_rect_px".into(), json!(px));
            }
            if let Some(dip) = kv
                .get("dip")
                .and_then(Value::as_str)
                .and_then(parse_xywh_named)
            {
                cua.insert("rel_rect_dip".into(), json!(dip));
            }
        }
        "control_type" => {
            if !val.is_empty() {
                cua.insert("control_type".into(), json!(val));
            }
        }
        "automation_id" => {
            let clean = val.trim_matches('"');
            if !clean.is_empty() {
                cua.insert("automation_id".into(), json!(clean));
            }
        }
        "name" => {
            let clean = val.trim_matches('"');
            if !clean.is_empty() {
                cua.insert("name".into(), json!(clean));
            }
        }
        "menu_path" => {
            if let Ok(v) = serde_json::from_str::<Value>(val) {
                cua.insert("menu_path".into(), v);
            }
        }
        _ => {}
    }
}

fn parse_coord_tokens(raw: &str, dest: &mut Map<String, Value>, is_bbox: bool) {
    let mut kv = Map::new();
    parse_kv_pairs_into(raw, &mut kv);
    for key in ["px", "dip", "norm1000", "win_rel"] {
        if let Some(s) = kv.get(key).and_then(Value::as_str) {
            if is_bbox {
                if let Some(q) = parse_quad_i32(s) {
                    dest.insert(key.into(), json!([q[0], q[1], q[2] - q[0], q[3] - q[1]]));
                }
            } else if let Some(p) = parse_pair_i32(s) {
                dest.insert(key.into(), json!(p));
            }
        }
    }
    if let Some(s) = kv.get("win_ratio").and_then(Value::as_str) {
        if let Some(p) = parse_pair_f64(s) {
            dest.insert("win_ratio".into(), json!(p));
        }
    }
}

/// Filters out noisy unnamed UIA wrapper shells like `Group(name="", id="")` or `Pane(name="", id="")`.
fn parse_clean_ancestors(raw: &str) -> Vec<String> {
    raw.split("->")
        .filter_map(|seg| {
            let s = seg.trim();
            if s.is_empty() {
                return None;
            }
            if s.contains("name=\"\"") && s.contains("id=\"\"") {
                return None;
            }
            let role = s.split('(').next().unwrap_or(s).trim();
            let inner = s
                .find('(')
                .and_then(|st| s.rfind(')').filter(|&en| en > st).map(|en| &s[st + 1..en]))
                .unwrap_or("");
            let mut kv = Map::new();
            parse_kv_pairs_into(&inner.replace(',', " "), &mut kv);
            let name = kv.get("name").and_then(Value::as_str).unwrap_or("").trim();
            let id = kv.get("id").and_then(Value::as_str).unwrap_or("").trim();
            if name.is_empty() && id.is_empty() {
                return None;
            }
            let formatted = match (id.is_empty(), name.is_empty()) {
                (false, false) => format!("{role}#{id}:{name}"),
                (false, true) => format!("{role}#{id}"),
                (true, false) => format!("{role}:{name}"),
                (true, true) => return None,
            };
            Some(formatted)
        })
        .collect()
}

/// Parses `key=value`, `key="quoted value"`, `key=(...)`, `key=[...]` pairs from a single line.
fn parse_kv_pairs_into(raw: &str, out: &mut Map<String, Value>) {
    let bytes = raw.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    while i < len {
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len {
            break;
        }
        let key_start = i;
        while i < len && bytes[i] != b'=' && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len || bytes[i] != b'=' {
            continue;
        }
        let key = raw[key_start..i].trim();
        i += 1;
        if i >= len {
            break;
        }
        let val_str = if bytes[i] == b'"' {
            i += 1;
            let start = i;
            while i < len && bytes[i] != b'"' {
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                } else {
                    i += 1;
                }
            }
            let slice = &raw[start..i];
            if i < len {
                i += 1;
            }
            out.insert(key.to_string(), json!(slice));
            continue;
        } else if bytes[i] == b'(' || bytes[i] == b'[' {
            let close = if bytes[i] == b'(' { b')' } else { b']' };
            let start = i;
            i += 1;
            while i < len && bytes[i] != close {
                i += 1;
            }
            if i < len {
                i += 1;
            }
            &raw[start..i]
        } else {
            let start = i;
            while i < len && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            &raw[start..i]
        };

        if !key.is_empty() {
            let val = if val_str == "true" {
                Value::Bool(true)
            } else if val_str == "false" {
                Value::Bool(false)
            } else if let Ok(n) = val_str.parse::<i64>() {
                json!(n)
            } else if let Ok(f) = val_str.parse::<f64>() {
                json!(f)
            } else {
                json!(val_str)
            };
            out.insert(key.to_string(), val);
        }
    }
}

fn parse_pair_i32(raw: &str) -> Option<[i32; 2]> {
    let nums: Vec<i32> = raw
        .trim_matches(|c| c == '(' || c == ')' || c == '[' || c == ']')
        .split(',')
        .filter_map(|s| s.trim().parse::<i32>().ok())
        .collect();
    if nums.len() == 2 {
        Some([nums[0], nums[1]])
    } else {
        None
    }
}

fn parse_pair_f64(raw: &str) -> Option<[f64; 2]> {
    let nums: Vec<f64> = raw
        .trim_matches(|c| c == '(' || c == ')' || c == '[' || c == ']')
        .split(',')
        .filter_map(|s| s.trim().parse::<f64>().ok())
        .collect();
    if nums.len() == 2 {
        Some([nums[0], nums[1]])
    } else {
        None
    }
}

fn parse_quad_i32(raw: &str) -> Option<[i32; 4]> {
    let nums: Vec<i32> = raw
        .trim_matches(|c| c == '(' || c == ')' || c == '[' || c == ']')
        .split(',')
        .filter_map(|s| s.trim().parse::<i32>().ok())
        .collect();
    if nums.len() == 4 {
        Some([nums[0], nums[1], nums[2], nums[3]])
    } else {
        None
    }
}

fn parse_wh_i32(raw: &str) -> Option<[i32; 2]> {
    let (a, b) = raw.split_once('x').or_else(|| raw.split_once('X'))?;
    Some([a.trim().parse().ok()?, b.trim().parse().ok()?])
}

fn parse_rect_token(raw: &str) -> Option<[i32; 4]> {
    let inner = raw.trim_matches(|c| c == '(' || c == ')');
    let parts: Vec<&str> = inner.split(',').collect();
    if parts.len() == 3 {
        let x = parts[0].trim().parse::<i32>().ok()?;
        let y = parts[1].trim().parse::<i32>().ok()?;
        let [w, h] = parse_wh_i32(parts[2].trim())?;
        return Some([x, y, w, h]);
    }
    None
}

fn parse_xywh_named(raw: &str) -> Option<[i32; 4]> {
    let inner = raw.trim_matches(|c| c == '(' || c == ')').replace(',', " ");
    let mut kv = Map::new();
    parse_kv_pairs_into(&inner, &mut kv);
    Some([
        kv.get("x")?.as_i64()? as i32,
        kv.get("y")?.as_i64()? as i32,
        kv.get("w")?.as_i64()? as i32,
        kv.get("h")?.as_i64()? as i32,
    ])
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_compact_agent_first_router_tree_for_ui_solidworks_and_video() {
        let tmp = std::env::temp_dir().join(format!(
            "atp-ctx-tree-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        let ui_capsule = r#"[DSB-PICK #1 badge=① kind=tap app="anything-to-prompt.exe"]
window_title: Anything-to-Prompt
window_class: Tauri Window
process: pid=28696 exe="C:\Users\tester\AppData\Local\AnythingToPrompt\bin\anything-to-prompt.exe" framework="Win32 / Native"
version_info: product="Anything-to-Prompt" ver="0.14.0"
install_dir: C:\Users\tester\AppData\Local\AnythingToPrompt\bin
computer_use_grounding:
  monitor: index=0 primary=true origin=(0,0) physical=2560x1440 logical=2048x1152 dpi_scale=1.25
  window: hwnd=0x20B04 rect_px=(0,0,2560,1440)
  element_center: px=(1628,1249) dip=(1302,999) norm1000=(636,867) win_rel=(1628,1249) win_ratio=(0.636,0.867)
  click_point: px=(1692,1248) dip=(1354,998) norm1000=(661,867) win_rel=(1692,1248) win_ratio=(0.661,0.867)
  element_bbox: px=[1498,1241,1758,1258] dip=[1198,993,1406,1006]
  uia_affordance: type=Text enabled=true patterns=[Text] runtime_id=[42,199286,4,5,1,1936]
  selector: role:Window && name:"Anything-to-Prompt" >> role:Text && name:"已连接 Antigravity"
picked_element: type=Text sibling_index=63 rect=(1498,1241,260x17)
  name: 已连接 Antigravity
  uia_ancestors (inner->outer): Group(name="", id="") -> Window(name="横向 7 列级联配置面板", id="") -> Group(name="", id="root") -> Pane(name="", id="")
  text_pattern_excerpt:
已连接 Antigravity
screenshot_annotated_path: C:\Users\tester\AppData\Local\AnythingToPrompt\captures\pick-1.png
screenshot_clean_path: C:\Users\tester\AppData\Local\AnythingToPrompt\captures\pick-1-clean.png
instruction: 本胶囊包含两张 1:1 对齐截图
[CUA-TARGET]
  delivery_mode: background
  pid: 28696
  hwnd: 0x20B04 (dec=133892)
  rel_pt: px=(1692,1248) dip=(1354,998) scale=1.25
  rel_rect: px=(x=1498,y=1241,w=260,h=17) dip=(x=1198,y=993,w=208,h=14)
  control_type: Text
  automation_id: ""
  name: "已连接 Antigravity"
  menu_path: ["Anything-to-Prompt"]
[/CUA-TARGET]
[/DSB-PICK]"#;

        let sw_capsule = r#"[DSB-PICK #2 | kind=solidworks_target]
SolidWorks 目标: 支架.SLDPRT (Part, 配置="默认", 模式=face, 选中=1项)
- #1 圆柱面 所属特征="拉伸-切除1"(ICE)
[SW-TARGET v2] {"doc_context":{"doc":{"title":"支架.SLDPRT","path":"D:\\CAD\\支架.SLDPRT","active_config":"默认"}},"targets":[{"index":1,"select_type_name":"圆柱面","details":{"owner_feature":"拉伸-切除1","radius_mm":3.0}}]}
screenshot_annotated_path: C:\Users\tester\captures\sw-2.png
screenshot_clean_path: C:\Users\tester\captures\sw-2-clean.png
[/DSB-PICK]"#;

        let video_capsule = r#"[DSB-PICK #3 | kind=quick_search_file]
path: D:\Videos\demo.mp4
name: demo.mp4
size_bytes: 44879052
[/DSB-PICK]"#;

        let out = build_turn_context_router_in_dir(
            &tmp,
            "turn-test-001",
            &[
                TurnContextPickInput {
                    seq: 1,
                    intent: Some("cua".into()),
                    badge: "①".into(),
                    title: "① 已连接 Antigravity".into(),
                    display_name: "已连接 Antigravity".into(),
                    kind: "tap".into(),
                    prompt_text: ui_capsule.into(),
                    image_paths: vec![],
                },
                TurnContextPickInput {
                    seq: 2,
                    intent: None,
                    badge: "②".into(),
                    title: "② 圆柱面".into(),
                    display_name: "圆柱面".into(),
                    kind: "solidworks_target".into(),
                    prompt_text: sw_capsule.into(),
                    image_paths: vec![],
                },
                TurnContextPickInput {
                    seq: 3,
                    intent: None,
                    badge: "③".into(),
                    title: "③ demo.mp4".into(),
                    display_name: "demo.mp4".into(),
                    kind: "quick_search_file".into(),
                    prompt_text: video_capsule.into(),
                    image_paths: vec![],
                },
            ],
        )
        .expect("router build must succeed");

        assert_eq!(out.pick_count, 3);
        let raw_router = fs::read_to_string(&out.router_path).unwrap();
        assert!(
            !raw_router.contains('\n'),
            "router.json should be compact single-line JSON"
        );
        assert!(
            !raw_router.contains("DSB-PICK"),
            "router.json must never leak legacy DSB-PICK tag"
        );

        let router: Value = serde_json::from_str(&raw_router).unwrap();
        assert_eq!(router["v"], "atp.ctx/1");
        assert_eq!(router["picks"].as_array().unwrap().len(), 3);

        let p1 = &router["picks"][0];
        assert_eq!(p1["domain"], "ui.tap");
        assert_eq!(p1["read_first"], "cua");
        assert_eq!(p1["head"]["facts"]["grounding"], "locator_and_bounds");
        assert!(router["picks"][1].get("read_first").is_none());
        assert_eq!(
            p1["head"]["facts"]["container"],
            "Window:横向 7 列级联配置面板"
        );
        let sem1_path = p1["nodes"]["semantic"]["p"].as_str().unwrap();
        let sem1: Value = serde_json::from_str(&fs::read_to_string(sem1_path).unwrap()).unwrap();
        assert_eq!(
            sem1["ancestors"],
            json!(["Window:横向 7 列级联配置面板", "Group#root"])
        );
        let cua1_path = p1["nodes"]["cua"]["p"].as_str().unwrap();
        let cua1: Value = serde_json::from_str(&fs::read_to_string(cua1_path).unwrap()).unwrap();
        assert_eq!(cua1["delivery_mode"], "background");
        assert_eq!(cua1["hwnd_hex"], "0x20B04");
        assert_eq!(cua1["win_rect_px"], json!([0, 0, 2560, 1440]));
        assert_eq!(cua1["target"]["rel_pt_px"], json!([1692, 1248]));

        let mut parsed_taskbar = ParsedCapsule::default();
        parse_grounding_line("window: hwnd=0x102D4 rect_px=(0,1380,2560,60)", &mut parsed_taskbar);
        assert_eq!(parsed_taskbar.win_rect_px, Some([0, 1380, 2560, 60]));
        assert!(
            cua1["target"].get("automation_id").is_none(),
            "empty automation_id omitted"
        );

        let p2 = &router["picks"][1];
        assert_eq!(p2["domain"], "cad.solidworks");
        assert_eq!(p2["head"]["facts"]["doc"], "支架.SLDPRT");
        assert_eq!(p2["head"]["facts"]["owner_feature"], "拉伸-切除1");
        assert_eq!(p2["nodes"]["file"]["p"], "D:/CAD/支架.SLDPRT");
        let sem2_path = p2["nodes"]["semantic"]["p"].as_str().unwrap();
        let sem2: Value = serde_json::from_str(&fs::read_to_string(sem2_path).unwrap()).unwrap();
        assert_eq!(
            sem2["sw_target_v2"]["targets"][0]["details"]["radius_mm"],
            3.0
        );

        let p3 = &router["picks"][2];
        assert_eq!(p3["domain"], "media.video");
        assert_eq!(p3["nodes"]["file"]["p"], "D:/Videos/demo.mp4");
        assert!(p3["nodes"].get("cua").is_none());
        assert!(p3["nodes"].get("env").is_none());
        assert!(p3["nodes"].get("visual").is_none());

        let visuals = extract_visual_paths_from_router_file(Path::new(&out.router_path));
        assert_eq!(visuals.len(), 4);

        let _ = fs::remove_dir_all(&tmp);
    }
}
