use super::*;
use base64::Engine as _;
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

pub const LS_SERVICE: &str = "exa.language_server_pb.LanguageServerService";
pub const CONV_SERVICE: &str = "product.v1.ConversationService";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AntigravityInteractionMeta {
    pub cascade_id: String,
    pub trajectory_id: String,
    pub step_index: u32,
    pub interaction_kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposed_command_line: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub absolute_path_uri: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_uri: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AntigravitySidecarStreamFrame {
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<HarnessApprovalRequest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interaction_meta: Option<AntigravityInteractionMeta>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub fn normalize_ls_base_url(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    let with_scheme = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("http://{trimmed}")
    };
    if let Some(rest) = with_scheme.strip_prefix("http://localhost:") {
        format!("http://127.0.0.1:{rest}")
    } else if let Some(rest) = with_scheme.strip_prefix("https://localhost:") {
        format!("https://127.0.0.1:{rest}")
    } else {
        with_scheme
    }
}

pub fn ls_credentials_from_env() -> Result<(String, String), String> {
    let addr = std::env::var("ANTIGRAVITY_LS_ADDRESS")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "未检测到 ANTIGRAVITY_LS_ADDRESS".to_string())?;
    let csrf = std::env::var("ANTIGRAVITY_CSRF_TOKEN")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "未检测到 ANTIGRAVITY_CSRF_TOKEN".to_string())?;
    Ok((normalize_ls_base_url(&addr), csrf))
}

pub fn encode_connect_envelope(json_bytes: &[u8]) -> Vec<u8> {
    let len = json_bytes.len() as u32;
    let mut out = Vec::with_capacity(5 + json_bytes.len());
    out.push(0u8);
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(json_bytes);
    out
}

pub fn read_next_connect_frame(reader: &mut impl Read) -> std::io::Result<Option<(u8, Vec<u8>)>> {
    let mut hdr = [0u8; 5];
    let mut got = 0usize;
    while got < 5 {
        match reader.read(&mut hdr[got..]) {
            Ok(0) if got == 0 => return Ok(None),
            Ok(0) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "truncated connect frame header",
                ));
            }
            Ok(n) => got += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    let flags = hdr[0];
    let len = u32::from_be_bytes([hdr[1], hdr[2], hdr[3], hdr[4]]) as usize;
    if len > 16 * 1024 * 1024 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("connect frame exceeds 16MB cap: {len}"),
        ));
    }
    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload)?;
    Ok(Some((flags, payload)))
}

pub fn call_ls_unary_json(
    service: &str,
    method: &str,
    body: &serde_json::Value,
    timeout: Duration,
) -> Result<serde_json::Value, String> {
    let (base, csrf) = ls_credentials_from_env()?;
    let url = format!("{base}/{service}/{method}");
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(2))
        .timeout(timeout)
        .build();
    let resp = match agent
        .post(&url)
        .set("Content-Type", "application/json")
        .set("Connect-Protocol-Version", "1")
        .set("x-antigravity-csrf-token", &csrf)
        .send_json(body.clone())
    {
        Ok(r) => r,
        Err(ureq::Error::Status(code, r)) => {
            let txt = r.into_string().unwrap_or_default();
            return Err(format!("{method} HTTP {code}: {}", txt.trim()));
        }
        Err(e) => return Err(format!("{method} 请求失败: {e}")),
    };
    let raw = resp
        .into_string()
        .map_err(|e| format!("读取 {method} 响应失败: {e}"))?;
    if raw.trim().is_empty() {
        return Ok(serde_json::json!({}));
    }
    serde_json::from_str(&raw).map_err(|e| format!("解析 {method} JSON 失败: {e}"))
}

#[derive(Debug, Clone)]
struct DynamicAntigravityCatalog {
    placeholder_to_canonical: HashMap<String, (String, Option<String>)>,
    concrete_to_placeholder: HashMap<String, String>,
    cached_options: Option<(Instant, HarnessComposerOptions)>,
    last_failed_fetch: Option<Instant>,
    sidecar_loaded: bool,
}

impl Default for DynamicAntigravityCatalog {
    fn default() -> Self {
        let (p2c, c2p) = build_static_placeholder_maps();
        Self {
            placeholder_to_canonical: p2c,
            concrete_to_placeholder: c2p,
            cached_options: None,
            last_failed_fetch: None,
            sidecar_loaded: false,
        }
    }
}

fn catalog_cache() -> &'static RwLock<DynamicAntigravityCatalog> {
    static CACHE: OnceLock<RwLock<DynamicAntigravityCatalog>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(DynamicAntigravityCatalog::default()))
}

fn build_static_placeholder_maps() -> (
    HashMap<String, (String, Option<String>)>,
    HashMap<String, String>,
) {
    let entries: &[(&str, &str, Option<&str>, &str)] = &[
        ("MODEL_PLACEHOLDER_M534", "gemini-4-neon", Some("low"), "gemini-4-neon-low"),
        ("MODEL_PLACEHOLDER_M533", "gemini-4-neon", Some("medium"), "gemini-4-neon-medium"),
        ("MODEL_PLACEHOLDER_M532", "gemini-4-neon", Some("high"), "gemini-4-neon-high"),
        ("MODEL_PLACEHOLDER_M535", "gemini-4-neon", Some("xhigh"), "gemini-4-neon-xhigh"),
        ("MODEL_PLACEHOLDER_M438", "gemini-4-carbon", Some("low"), "gemini-4-carbon-low"),
        ("MODEL_PLACEHOLDER_M437", "gemini-4-carbon", Some("medium"), "gemini-4-carbon-medium"),
        ("MODEL_PLACEHOLDER_M427", "gemini-4-carbon", Some("high"), "gemini-4-carbon-high"),
        ("MODEL_PLACEHOLDER_M527", "gemini-4-hydrogen", Some("low"), "gemini-4-hydrogen-low"),
        ("MODEL_PLACEHOLDER_M526", "gemini-4-hydrogen", Some("medium"), "gemini-4-hydrogen-medium"),
        ("MODEL_PLACEHOLDER_M525", "gemini-4-hydrogen", Some("high"), "gemini-4-hydrogen-high"),
        ("MODEL_PLACEHOLDER_M530", "gemini-4-hydrogen", Some("high"), "gemini-4-hydrogen-high"),
        ("MODEL_PLACEHOLDER_M528", "gemini-4-hydrogen", Some("xhigh"), "gemini-4-hydrogen-xhigh"),
        ("MODEL_PLACEHOLDER_M531", "gemini-4-hydrogen", Some("xhigh"), "gemini-4-hydrogen-xhigh"),
        ("MODEL_PLACEHOLDER_M537", "gemini-pro-orchestrator-neon", None, "gemini-pro-orchestrator-neon"),
        ("MODEL_PLACEHOLDER_M667", "gemini-pro-orchestrator", None, "gemini-pro-orchestrator"),
        ("MODEL_PLACEHOLDER_M681", "gemini-pro-orchestrator-argon", None, "gemini-pro-orchestrator-argon"),
        ("MODEL_PLACEHOLDER_M400", "claude-opus-5-5", Some("low"), "claude-opus-5-5-low"),
        ("MODEL_PLACEHOLDER_M401", "claude-opus-5-5", Some("medium"), "claude-opus-5-5-medium"),
        ("MODEL_PLACEHOLDER_M402", "claude-opus-5-5", Some("high"), "claude-opus-5-5-high"),
        ("MODEL_PLACEHOLDER_M403", "claude-sonnet-5-5", Some("low"), "claude-sonnet-5-5-low"),
        ("MODEL_PLACEHOLDER_M404", "claude-sonnet-5-5", Some("medium"), "claude-sonnet-5-5-medium"),
        ("MODEL_PLACEHOLDER_M405", "claude-sonnet-5-5", Some("high"), "claude-sonnet-5-5-high"),
    ];
    let mut p2c = HashMap::new();
    let mut c2p = HashMap::new();
    for (ph, base, eff, concrete) in entries {
        p2c.insert((*ph).to_string(), ((*base).to_string(), eff.map(|s| s.to_string())));
        c2p.entry((*concrete).to_string()).or_insert_with(|| (*ph).to_string());
    }
    (p2c, c2p)
}

pub fn parse_display_label_to_canonical(label: &str) -> Option<(String, Option<String>)> {
    let trimmed = label.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("orchestrator") {
        if lower.contains("neon") {
            return Some(("gemini-pro-orchestrator-neon".to_string(), None));
        }
        if lower.contains("argon") {
            return Some(("gemini-pro-orchestrator-argon".to_string(), None));
        }
        return Some(("gemini-pro-orchestrator".to_string(), None));
    }
    let (head, eff) = if let Some(idx) = trimmed.rfind('(') {
        let paren = trimmed[idx..]
            .trim_matches(|c| c == '(' || c == ')' || char::is_whitespace(c))
            .to_ascii_lowercase();
        let e = match paren.as_str() {
            "low" => Some("low".to_string()),
            "medium" | "med" => Some("medium".to_string()),
            "high" => Some("high".to_string()),
            "extra high" | "xhigh" | "max" | "ultra" => Some("xhigh".to_string()),
            _ => None,
        };
        if e.is_some() {
            (trimmed[..idx].trim(), e)
        } else {
            (trimmed, None)
        }
    } else {
        (trimmed, None)
    };
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in head.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
    }
    let slug = slug.trim_matches('-').to_string();
    if slug.is_empty() {
        None
    } else {
        Some((slug, eff))
    }
}

fn clean_family_display_label(label: &str, has_effort: bool) -> String {
    let t = label.trim();
    if has_effort {
        if let Some(idx) = t.rfind('(') {
            let head = t[..idx].trim();
            if !head.is_empty() {
                return head.to_string();
            }
        }
    }
    t.to_string()
}

pub fn sidecar_fetch_model_catalog_data() -> Result<serde_json::Value, String> {
    let avail = call_ls_unary_json(
        LS_SERVICE,
        "GetAvailableModels",
        &serde_json::json!({}),
        Duration::from_secs(3),
    )
    .unwrap_or_else(|_| serde_json::json!({}));
    let cascade = call_ls_unary_json(
        LS_SERVICE,
        "GetCascadeModelConfigData",
        &serde_json::json!({}),
        Duration::from_secs(3),
    )?;
    let combined = serde_json::json!({
        "availableModels": avail,
        "cascadeModelConfig": cascade,
    });
    let _ = ingest_antigravity_model_catalog_data(&combined);
    if let Ok(mut guard) = catalog_cache().write() {
        guard.sidecar_loaded = true;
    }
    Ok(combined)
}

fn ensure_sidecar_catalog_loaded() {
    let loaded = catalog_cache()
        .read()
        .map(|g| g.sidecar_loaded)
        .unwrap_or(false);
    if !loaded {
        let _ = sidecar_fetch_model_catalog_data();
    }
}

pub fn ingest_antigravity_model_catalog_data(
    data: &serde_json::Value,
) -> Option<HarnessComposerOptions> {
    let mut display_to_slug: HashMap<String, String> = HashMap::new();
    if let Some(models_obj) = data
        .pointer("/availableModels/response/models")
        .or_else(|| data.pointer("/availableModels/models"))
        .and_then(|v| v.as_object())
    {
        for (slug, info) in models_obj {
            let slug_clean = slug.trim();
            if slug_clean.to_ascii_lowercase().contains("-tiered") {
                continue;
            }
            if let Some(dn) = info.get("displayName").and_then(|s| s.as_str()) {
                let norm = dn.split_whitespace().collect::<Vec<_>>().join(" ").to_ascii_lowercase();
                if !norm.is_empty() {
                    let replace = display_to_slug
                        .get(&norm)
                        .map(|prev| slug_clean.len() < prev.len())
                        .unwrap_or(true);
                    if replace {
                        display_to_slug.insert(norm, slug_clean.to_string());
                    }
                }
            }
        }
    }

    let configs = data
        .pointer("/cascadeModelConfig/clientModelConfigs")
        .or_else(|| data.get("clientModelConfigs"))
        .and_then(|v| v.as_array())?;
    if configs.is_empty() {
        return None;
    }

    let (mut p2c, mut c2p) = build_static_placeholder_maps();
    let mut family_order: Vec<String> = Vec::new();
    let mut family_labels: HashMap<String, String> = HashMap::new();
    let mut family_providers: HashMap<String, (String, String)> = HashMap::new();
    let mut family_efforts: HashMap<String, Vec<String>> = HashMap::new();

    for item in configs {
        if item.get("disabled").and_then(|b| b.as_bool()) == Some(true) {
            continue;
        }
        let ph = item
            .pointer("/modelOrAlias/model")
            .or_else(|| item.pointer("/modelOrAlias/alias"))
            .and_then(|s| s.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let label = item
            .get("label")
            .and_then(|s| s.as_str())
            .map(str::trim)
            .unwrap_or("");
        let norm_label = label
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_ascii_lowercase();

        let matched_concrete = display_to_slug.get(&norm_label).cloned();
        let (base_family, eff_opt, concrete_slug) = if let Some((b, e)) = ph
            .and_then(|p| p2c.get(&p.to_ascii_uppercase()).cloned())
        {
            let c = match e.as_deref() {
                Some(ef) => format!("{b}-{ef}"),
                None => b.clone(),
            };
            (b, e, c)
        } else if let Some(ref cslug) = matched_concrete {
            let (b_opt, e_opt) = super::transcript::parse_antigravity_model_and_effort(cslug);
            let b = b_opt.unwrap_or_else(|| cslug.clone());
            (b, e_opt, cslug.clone())
        } else if ph.is_some() {
            if let Some((b, e)) = parse_display_label_to_canonical(label) {
                let c = match e.as_deref() {
                    Some(ef) => format!("{b}-{ef}"),
                    None => b.clone(),
                };
                (b, e, c)
            } else {
                continue;
            }
        } else {
            continue;
        };

        if let Some(ph_str) = ph {
            let upper_ph = ph_str.to_ascii_uppercase();
            p2c.insert(upper_ph.clone(), (base_family.clone(), eff_opt.clone()));
            c2p.insert(concrete_slug.to_ascii_lowercase(), upper_ph.clone());
            if eff_opt.is_none() {
                c2p.insert(base_family.to_ascii_lowercase(), upper_ph);
            }
        }

        if !family_order.contains(&base_family) {
            family_order.push(base_family.clone());
        }
        family_labels.entry(base_family.clone()).or_insert_with(|| {
            let cleaned = clean_family_display_label(label, eff_opt.is_some());
            if cleaned.is_empty() { base_family.clone() } else { cleaned }
        });

        let provider_raw = item
            .get("provider")
            .and_then(|s| s.as_str())
            .unwrap_or("")
            .to_ascii_uppercase();
        let (pid, pname) = if provider_raw.contains("ANTHROPIC") || base_family.starts_with("claude-") {
            ("anthropic".to_string(), "Claude on Antigravity".to_string())
        } else if provider_raw.contains("OPENAI") || base_family.starts_with("gpt-") {
            ("oss".to_string(), "Open Source".to_string())
        } else {
            ("google".to_string(), "Google Gemini".to_string())
        };
        family_providers.entry(base_family.clone()).or_insert((pid, pname));

        let list = family_efforts.entry(base_family).or_default();
        if let Some(ef) = eff_opt {
            if !list.contains(&ef) {
                list.push(ef);
            }
        }
    }

    if family_order.is_empty() {
        return None;
    }

    let effort_rank = |e: &str| match e {
        "low" => 0,
        "medium" => 1,
        "high" => 2,
        "xhigh" => 3,
        _ => 4,
    };

    let mut models = Vec::new();
    let mut model_meta = HashMap::new();
    for fam in &family_order {
        let label = family_labels.get(fam).cloned().unwrap_or_else(|| fam.clone());
        let (pid, pname) = family_providers
            .get(fam)
            .cloned()
            .unwrap_or_else(|| ("google".to_string(), "Google Gemini".to_string()));
        let mut efforts = family_efforts.remove(fam).unwrap_or_default();
        if fam.starts_with("gemini-pro-orchestrator") {
            efforts.clear();
        } else {
            efforts.sort_by_key(|e| effort_rank(e));
        }
        let default_effort = if efforts.is_empty() {
            None
        } else if (fam.starts_with("gemini-4-neon") || fam.starts_with("gemini-4-hydrogen"))
            && efforts.iter().any(|e| e == "high")
        {
            Some("high".to_string())
        } else if efforts.iter().any(|e| e == "medium") {
            Some("medium".to_string())
        } else {
            efforts.last().cloned()
        };
        models.push(HarnessOptionItem {
            id: fam.clone(),
            label,
            desc: pname.clone(),
        });
        model_meta.insert(
            fam.clone(),
            HarnessModelMeta {
                provider_id: Some(pid),
                provider_name: Some(pname),
                efforts,
                default_effort,
                badge: None,
            },
        );
    }

    let (desk_model, desk_effort) = super::transcript::read_antigravity_desktop_selected_model();
    let (cli_model, cli_effort, cfg_mode) = super::local_options::read_antigravity_cli_defaults();
    let default_model = desk_model
        .or(cli_model)
        .filter(|cm| models.iter().any(|m| m.id == *cm))
        .or_else(|| models.first().map(|m| m.id.clone()))
        .unwrap_or_else(|| "gemini-4-neon".to_string());
    let default_effort = desk_effort.or(cli_effort).unwrap_or_else(|| "high".to_string());
    let default_mode = cfg_mode.unwrap_or_else(|| "turbo".to_string());

    let opts = HarnessComposerOptions {
        harness: "antigravity".to_string(),
        models,
        efforts: super::local_options::antigravity_standard_efforts(),
        modes: super::local_options::antigravity_standard_modes(),
        plugins: Vec::new(),
        actions: vec![
            HarnessOptionItem { id: "/plan".into(), label: "/plan".into(), desc: "先制定分步执行计划".into() },
            HarnessOptionItem { id: "/goal".into(), label: "/goal".into(), desc: "开启长周期目标模式".into() },
            HarnessOptionItem { id: "/browser".into(), label: "/browser".into(), desc: "使用内置浏览器查验网页".into() },
            HarnessOptionItem { id: "/compact".into(), label: "/compact".into(), desc: "压缩上下文释放窗口".into() },
            HarnessOptionItem { id: "/boost".into(), label: "/boost".into(), desc: "深度多视角思考与验证".into() },
        ],
        default_model,
        default_effort,
        default_mode,
        model_meta,
        connected: true,
        source_note: "已连接 Antigravity Sidecar 实时模型目录（Connect-RPC 流式路径）".to_string(),
    };

    if let Ok(mut guard) = catalog_cache().write() {
        guard.placeholder_to_canonical = p2c;
        guard.concrete_to_placeholder = c2p;
        guard.cached_options = Some((Instant::now(), opts.clone()));
        guard.last_failed_fetch = None;
    }
    Some(opts)
}

fn mark_catalog_fetch_failed() {
    if let Ok(mut guard) = catalog_cache().write() {
        guard.last_failed_fetch = Some(Instant::now());
    }
}

pub fn fetch_live_antigravity_options_via_sidecar() -> Option<HarnessComposerOptions> {
    if !crate::config::AppConfig::load_or_create().antigravity_bridge_enabled {
        return None;
    }
    if let Ok(guard) = catalog_cache().read() {
        if let Some((ts, ref opts)) = guard.cached_options {
            if ts.elapsed() < Duration::from_secs(90) {
                return Some(opts.clone());
            }
        }
        if let Some(failed_ts) = guard.last_failed_fetch {
            if failed_ts.elapsed() < Duration::from_secs(20) {
                return None;
            }
        }
    }
    // 防自连接闭环：若当前已在 Sidecar 进程内（已注入 LS 地址与 CSRF），直接调本地 LS，不回拨自身命名管道。
    if ls_credentials_from_env().is_ok() {
        return match sidecar_fetch_model_catalog_data() {
            Ok(data) => {
                let parsed = ingest_antigravity_model_catalog_data(&data);
                if parsed.is_none() {
                    mark_catalog_fetch_failed();
                }
                parsed
            }
            Err(_) => {
                mark_catalog_fetch_failed();
                None
            }
        };
    }
    let req = crate::harness_sync::AntigravitySidecarRequest {
        action: "get_model_catalog".to_string(),
        ..Default::default()
    };
    let resp = match crate::harness_sync::call_antigravity_sidecar_fast(&req) {
        Ok(r) if r.ok => r,
        _ => {
            mark_catalog_fetch_failed();
            return None;
        }
    };
    let Some(data) = resp.data else {
        mark_catalog_fetch_failed();
        return None;
    };
    let parsed = ingest_antigravity_model_catalog_data(&data);
    if parsed.is_none() {
        mark_catalog_fetch_failed();
    }
    parsed
}

pub fn resolve_placeholder_dynamic(raw: &str) -> Option<(String, Option<String>)> {
    let upper = raw.trim().trim_matches('"').to_ascii_uppercase();
    if !upper.starts_with("MODEL_PLACEHOLDER_") {
        return None;
    }
    if let Ok(guard) = catalog_cache().read() {
        if let Some(found) = guard.placeholder_to_canonical.get(&upper) {
            return Some(found.clone());
        }
        if let Some(failed_ts) = guard.last_failed_fetch {
            if failed_ts.elapsed() < Duration::from_secs(20) {
                return None;
            }
        }
    }
    if !crate::config::AppConfig::load_or_create().antigravity_bridge_enabled {
        return None;
    }
    static REFRESHING: AtomicBool = AtomicBool::new(false);
    if !REFRESHING.swap(true, Ordering::AcqRel) {
        let _ = fetch_live_antigravity_options_via_sidecar();
        REFRESHING.store(false, Ordering::Release);
        if let Ok(guard) = catalog_cache().read() {
            if let Some(found) = guard.placeholder_to_canonical.get(&upper) {
                return Some(found.clone());
            }
        }
    }
    None
}

pub fn resolve_model_effort_to_placeholder(
    model_id: Option<&str>,
    effort: Option<&str>,
) -> Option<String> {
    let (desk_model, desk_effort) = super::transcript::read_antigravity_desktop_selected_model();
    resolve_model_effort_to_placeholder_with_desktop(
        model_id,
        effort,
        desk_model.as_deref(),
        desk_effort.as_deref(),
    )
}

pub(crate) fn resolve_model_effort_to_placeholder_with_desktop(
    model_id: Option<&str>,
    effort: Option<&str>,
    desk_model: Option<&str>,
    desk_effort: Option<&str>,
) -> Option<String> {
    let explicit_model = model_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    let effective_model = explicit_model
        .clone()
        .or_else(|| desk_model.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string))?;
    let trimmed_upper = effective_model.to_ascii_uppercase();
    if trimmed_upper.starts_with("MODEL_PLACEHOLDER_") {
        return Some(trimmed_upper);
    }
    let explicit_effort = effort.map(str::trim).filter(|s| !s.is_empty());
    let eff_ref = explicit_effort.or_else(|| {
        let same_family = desk_model
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|dm| dm.eq_ignore_ascii_case(&effective_model))
            == Some(true);
        if explicit_model.is_none() || same_family {
            desk_effort.map(str::trim).filter(|s| !s.is_empty())
        } else {
            None
        }
    });
    let concrete = super::resolve_antigravity_model_for_effort(&effective_model, eff_ref)
        .to_ascii_lowercase();
    if let Ok(guard) = catalog_cache().read() {
        if let Some(ph) = guard.concrete_to_placeholder.get(&concrete) {
            return Some(ph.clone());
        }
        if let Some(ph) = guard
            .concrete_to_placeholder
            .get(&effective_model.to_ascii_lowercase())
        {
            return Some(ph.clone());
        }
    }
    // Fallback for dynamic families discovered at runtime (e.g. gemini-5-future-xhigh)
    let dynamic_concrete = match eff_ref {
        Some(e) if !effective_model.starts_with("gemini-pro-orchestrator") => {
            format!("{}-{}", effective_model.to_ascii_lowercase(), e.to_ascii_lowercase())
        }
        _ => effective_model.to_ascii_lowercase(),
    };
    if let Ok(guard) = catalog_cache().read() {
        if let Some(ph) = guard.concrete_to_placeholder.get(&dynamic_concrete) {
            return Some(ph.clone());
        }
    }
    None
}

pub fn map_mode_to_permission_preset_enum(mode: &str) -> Option<&'static str> {
    // Exact `.exa.codeium_common_pb.AgentPermissionPreset` protobuf JSON enum values
    // verified against Antigravity 2.39.0 `language_server.exe`.
    match mode.trim().to_ascii_lowercase().as_str() {
        "turbo" => Some("AGENT_PERMISSION_PRESET_TURBO"),
        "auto" => Some("AGENT_PERMISSION_PRESET_AUTO"),
        "request-review" | "request_review" | "review" | "plan" | "default" | "manual" | "ask"
        | "accept-edits" | "acceptedits" => Some("AGENT_PERMISSION_PRESET_REQUEST_REVIEW"),
        _ => None,
    }
}

pub fn sidecar_sync_conversation_settings(
    conversation_id: Option<&str>,
    model: Option<&str>,
    effort: Option<&str>,
    permission_mode: Option<&str>,
    plan_mode: Option<bool>,
) -> Result<serde_json::Value, String> {
    ensure_sidecar_catalog_loaded();
    let mut jetbox_applied = false;
    let mut resolved_ph: Option<String> = None;

    if model.is_some() || effort.is_some() {
        if let Some(ph) = resolve_model_effort_to_placeholder(model, effort) {
            let body = serde_json::json!({
                "appState": {
                    "lastSelectedAgentModel": ph,
                }
            });
            call_ls_unary_json(LS_SERVICE, "JetboxWriteState", &body, Duration::from_secs(3))?;
            jetbox_applied = true;
            resolved_ph = Some(ph);
        }
    }

    let mut annotations_applied = false;
    let cid = conversation_id.map(str::trim).unwrap_or("");
    if !cid.is_empty() && cid != "__new__" && (permission_mode.is_some() || plan_mode.is_some()) {
        let mut ann = serde_json::Map::new();
        if let Some(m) = permission_mode.and_then(map_mode_to_permission_preset_enum) {
            ann.insert(
                "permissionPreset".to_string(),
                serde_json::Value::String(m.to_string()),
            );
        }
        if let Some(pm) = plan_mode {
            ann.insert("planExecute".to_string(), serde_json::Value::Bool(pm));
        }
        if !ann.is_empty() {
            let body = serde_json::json!({
                "cascadeId": cid,
                "annotations": ann,
                "mergeAnnotations": true,
            });
            if call_ls_unary_json(
                LS_SERVICE,
                "UpdateConversationAnnotations",
                &body,
                Duration::from_secs(3),
            )
            .is_ok()
            {
                annotations_applied = true;
            }
        }
    }

    Ok(serde_json::json!({
        "placeholder": resolved_ph,
        "jetboxApplied": jetbox_applied,
        "annotationsApplied": annotations_applied,
    }))
}

pub fn sidecar_cancel_conversation(conversation_id: &str) -> Result<serde_json::Value, String> {
    let cid = conversation_id.trim();
    if cid.is_empty() {
        return Err("缺少 conversationId".to_string());
    }
    let body = serde_json::json!({ "cascadeId": cid });
    let r1 = call_ls_unary_json(
        LS_SERVICE,
        "CancelCascadeInvocation",
        &body,
        Duration::from_secs(3),
    );
    let r2 = call_ls_unary_json(
        LS_SERVICE,
        "ForceStopCascadeTree",
        &body,
        Duration::from_secs(3),
    );
    if r1.is_err() && r2.is_err() {
        return Err(format!("取消失败: {:?} / {:?}", r1.err(), r2.err()));
    }
    Ok(serde_json::json!({
        "cancelled": true,
        "cascadeId": cid,
    }))
}

pub fn sidecar_respond_interaction(
    meta: &AntigravityInteractionMeta,
    allow: bool,
) -> Result<serde_json::Value, String> {
    if meta.cascade_id.trim().is_empty() {
        return Err("缺少 cascadeId".to_string());
    }
    if meta.interaction_kind == "code_edit" {
        let mut body = serde_json::json!({
            "cascadeId": meta.cascade_id,
            "accept": allow,
        });
        if let Some(uri) = meta
            .target_uri
            .as_deref()
            .or(meta.absolute_path_uri.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            body["absoluteUri"] = serde_json::Value::String(uri.to_string());
        }
        return call_ls_unary_json(
            LS_SERVICE,
            "AcknowledgeCascadeCodeEdit",
            &body,
            Duration::from_secs(4),
        );
    }

    let mut interaction = serde_json::Map::new();
    if !meta.trajectory_id.is_empty() {
        interaction.insert(
            "trajectoryId".to_string(),
            serde_json::Value::String(meta.trajectory_id.clone()),
        );
    }
    interaction.insert(
        "stepIndex".to_string(),
        serde_json::Value::Number(serde_json::Number::from(meta.step_index)),
    );

    match meta.interaction_kind.as_str() {
        "file_permission" => {
            let mut fp = serde_json::Map::new();
            fp.insert("allow".to_string(), serde_json::Value::Bool(allow));
            if let Some(ref scope) = meta.scope {
                if !scope.is_empty() {
                    fp.insert("scope".to_string(), serde_json::Value::String(scope.clone()));
                }
            }
            if let Some(ref uri) = meta.absolute_path_uri {
                if !uri.is_empty() {
                    fp.insert(
                        "absolutePathUri".to_string(),
                        serde_json::Value::String(uri.clone()),
                    );
                }
            }
            interaction.insert("filePermission".to_string(), serde_json::Value::Object(fp));
        }
        "mcp" => {
            interaction.insert("mcp".to_string(), serde_json::json!({ "confirm": allow }));
        }
        "browser_action" => {
            interaction.insert(
                "browserAction".to_string(),
                serde_json::json!({ "confirm": allow }),
            );
        }
        "run_command" => {
            let cmd_line = meta.proposed_command_line.clone().unwrap_or_default();
            interaction.insert(
                "runCommand".to_string(),
                serde_json::json!({
                    "confirm": allow,
                    "proposedCommandLine": cmd_line,
                    "submittedCommandLine": cmd_line,
                }),
            );
        }
        other => {
            return Err(format!("不支持的交互审批类型: {other}"));
        }
    }

    let body = serde_json::json!({
        "cascadeId": meta.cascade_id,
        "interaction": interaction,
    });
    call_ls_unary_json(
        LS_SERVICE,
        "HandleCascadeUserInteraction",
        &body,
        Duration::from_secs(4),
    )
}

pub fn detect_image_mime(path: &str) -> Option<&'static str> {
    let ext = Path::new(path.trim())
        .extension()
        .and_then(|e| e.to_str())?
        .to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        "bmp" => Some("image/bmp"),
        _ => None,
    }
}

pub fn is_image_attachment(att: &TurnAttachment) -> bool {
    att.kind.eq_ignore_ascii_case("image") || detect_image_mime(&att.path).is_some()
}

pub fn build_antigravity_sidecar_prompt(
    prompt: &str,
    attachments: &[TurnAttachment],
) -> (String, Vec<TurnAttachment>) {
    let mut image_atts = Vec::new();
    let mut non_image_atts = Vec::new();
    for att in attachments {
        if is_image_attachment(att) && Path::new(att.path.trim()).is_file() {
            image_atts.push(att.clone());
        } else {
            non_image_atts.push(att.clone());
        }
    }
    let base_prompt = if non_image_atts.is_empty() {
        prompt.replace('\0', "")
    } else {
        super::transcript::build_prompt_with_file_attachments(prompt, &non_image_atts, false)
            .replace('\0', "")
    };
    let final_prompt = if base_prompt.trim().is_empty() && !image_atts.is_empty() {
        "请查看附加图片并回答。".to_string()
    } else {
        base_prompt
    };
    (final_prompt, image_atts)
}

fn upload_media_attachments_in_sidecar(
    attachments: &[TurnAttachment],
) -> (Vec<serde_json::Value>, Vec<String>) {
    let mut media = Vec::new();
    let mut warnings = Vec::new();
    const MAX_IMAGE_BYTES: u64 = 20 * 1024 * 1024;

    for att in attachments {
        let p = Path::new(att.path.trim());
        let mime = detect_image_mime(&att.path).unwrap_or("image/png");
        let Ok(meta) = std::fs::metadata(p) else {
            warnings.push(format!("无法读取图片: {}", att.path));
            continue;
        };
        if meta.len() > MAX_IMAGE_BYTES {
            warnings.push(format!("图片超过 20MB 上限已跳过: {}", att.name));
            continue;
        }
        let Ok(bytes) = std::fs::read(p) else {
            warnings.push(format!("读取图片字节失败: {}", att.path));
            continue;
        };
        let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
        let save_body = serde_json::json!({
            "mimeType": mime,
            "inlineData": b64,
        });
        match call_ls_unary_json(
            LS_SERVICE,
            "SaveMediaAsArtifact",
            &save_body,
            Duration::from_secs(10),
        ) {
            Ok(val) => {
                let uri = val
                    .get("uri")
                    .and_then(|s| s.as_str())
                    .unwrap_or("")
                    .to_string();
                let mut item = serde_json::json!({
                    "mimeType": mime,
                    "inlineData": b64,
                });
                if !uri.is_empty() {
                    item["uri"] = serde_json::Value::String(uri);
                }
                media.push(item);
            }
            Err(err) => {
                warnings.push(format!("上传图片 {} 失败: {err}", att.name));
            }
        }
    }
    (media, warnings)
}

pub fn extract_planner_response_text(step: &serde_json::Value) -> Option<String> {
    let pr = step.get("plannerResponse")?;
    for key in ["modifiedResponse", "response", "text", "content"] {
        if let Some(s) = pr.get(key).and_then(|v| v.as_str()) {
            let t = s.trim();
            if !t.is_empty() {
                return Some(t.to_string());
            }
        }
    }
    None
}

pub fn summarize_antigravity_tool_step(step: &serde_json::Value) -> Option<String> {
    let stype = step.get("type").and_then(|s| s.as_str()).unwrap_or("");
    if stype.contains("PLANNER_RESPONSE") || stype.contains("USER_INPUT") || stype.contains("SYSTEM") {
        return None;
    }
    if stype.contains("RUN_COMMAND") {
        let cmd = step
            .pointer("/runCommand/proposedCommandLine")
            .or_else(|| step.pointer("/runCommand/commandLine"))
            .and_then(|s| s.as_str())
            .unwrap_or("终端命令");
        let short: String = cmd.chars().take(60).collect();
        return Some(format!("执行命令: {short}"));
    }
    if stype.contains("CODE_ACTION") || stype.contains("EDIT") || stype.contains("WRITE") {
        return Some("正在编辑代码文件…".to_string());
    }
    if stype.contains("VIEW_FILE") || stype.contains("READ") {
        return Some("正在读取文件…".to_string());
    }
    if stype.contains("GREP") || stype.contains("FIND") || stype.contains("SEARCH") {
        return Some("正在检索工程代码…".to_string());
    }
    if stype.contains("MCP") {
        return Some("正在调用 MCP 工具…".to_string());
    }
    if stype.contains("BROWSER") {
        return Some("正在执行浏览器操作…".to_string());
    }
    None
}

pub fn extract_waiting_interaction_from_step(
    cascade_id: &str,
    trajectory_id: &str,
    step_index: u32,
    step: &serde_json::Value,
) -> Option<(HarnessApprovalRequest, AntigravityInteractionMeta)> {
    let status = step.get("status").and_then(|s| s.as_str()).unwrap_or("");
    if status != "CORTEX_STEP_STATUS_WAITING" {
        return None;
    }
    let stype = step.get("type").and_then(|s| s.as_str()).unwrap_or("");
    let approval_id = format!("ag-apr-{cascade_id}-{step_index}");

    let fp_req = step
        .get("filePermissionRequest")
        .or_else(|| step.pointer("/codeAction/filePermissionRequest"))
        .or_else(|| step.pointer("/viewFile/filePermissionRequest"));
    if let Some(fp) = fp_req {
        let uri = fp.get("absolutePathUri").and_then(|s| s.as_str()).map(|s| s.to_string());
        let scope = fp.get("scope").and_then(|s| s.as_str()).map(|s| s.to_string());
        let req = HarnessApprovalRequest {
            approval_id,
            harness: "antigravity".to_string(),
            method: "antigravity/filePermission".to_string(),
            title: "Antigravity 请求文件访问授权".to_string(),
            command: uri.clone(),
            cwd: None,
            reason: scope.clone(),
            diff: None,
        };
        let meta = AntigravityInteractionMeta {
            cascade_id: cascade_id.to_string(),
            trajectory_id: trajectory_id.to_string(),
            step_index,
            interaction_kind: "file_permission".to_string(),
            proposed_command_line: None,
            absolute_path_uri: uri,
            target_uri: None,
            scope,
        };
        return Some((req, meta));
    }

    if stype.contains("RUN_COMMAND") || step.get("runCommand").is_some() {
        let cmd = step
            .pointer("/runCommand/proposedCommandLine")
            .or_else(|| step.pointer("/runCommand/commandLine"))
            .and_then(|s| s.as_str())
            .unwrap_or("")
            .to_string();
        let cwd = step
            .pointer("/runCommand/cwd")
            .or_else(|| step.pointer("/runCommand/workingDirectory"))
            .and_then(|s| s.as_str())
            .map(|s| s.to_string());
        let req = HarnessApprovalRequest {
            approval_id,
            harness: "antigravity".to_string(),
            method: "antigravity/runCommand".to_string(),
            title: "Antigravity 请求执行终端命令".to_string(),
            command: (!cmd.is_empty()).then_some(cmd.clone()),
            cwd,
            reason: None,
            diff: None,
        };
        let meta = AntigravityInteractionMeta {
            cascade_id: cascade_id.to_string(),
            trajectory_id: trajectory_id.to_string(),
            step_index,
            interaction_kind: "run_command".to_string(),
            proposed_command_line: Some(cmd),
            absolute_path_uri: None,
            target_uri: None,
            scope: None,
        };
        return Some((req, meta));
    }

    if stype.contains("CODE_ACTION") || step.get("codeAction").is_some() {
        let desc = step
            .pointer("/codeAction/description")
            .or_else(|| step.pointer("/codeAction/markdown"))
            .and_then(|s| s.as_str())
            .map(|s| s.to_string());
        let target_uri = step
            .pointer("/codeAction/absoluteUri")
            .or_else(|| step.pointer("/codeAction/targetFile"))
            .or_else(|| step.pointer("/codeAction/uri"))
            .or_else(|| step.pointer("/codeAction/filePath"))
            .and_then(|s| s.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string());
        let req = HarnessApprovalRequest {
            approval_id,
            harness: "antigravity".to_string(),
            method: "antigravity/codeEdit".to_string(),
            title: "Antigravity 请求确认代码变更".to_string(),
            command: target_uri.clone(),
            cwd: None,
            reason: desc.clone(),
            diff: desc,
        };
        let meta = AntigravityInteractionMeta {
            cascade_id: cascade_id.to_string(),
            trajectory_id: trajectory_id.to_string(),
            step_index,
            interaction_kind: "code_edit".to_string(),
            proposed_command_line: None,
            absolute_path_uri: None,
            target_uri,
            scope: None,
        };
        return Some((req, meta));
    }

    if stype.contains("MCP") {
        let server_name = step
            .pointer("/mcp/serverName")
            .or_else(|| step.pointer("/mcp/server"))
            .and_then(|s| s.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let tool_name = step
            .pointer("/mcp/toolName")
            .or_else(|| step.pointer("/mcp/tool/name"))
            .or_else(|| step.pointer("/mcp/name"))
            .and_then(|s| s.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let display_cmd = match (server_name, tool_name) {
            (Some(s), Some(t)) => format!("{s}/{t}"),
            (None, Some(t)) => t.to_string(),
            (Some(s), None) => s.to_string(),
            (None, None) => stype.to_string(),
        };
        let args_reason = step
            .pointer("/mcp/arguments")
            .or_else(|| step.pointer("/mcp/tool/arguments"))
            .map(|v| {
                let raw = v.to_string();
                raw.chars().take(240).collect::<String>()
            })
            .filter(|s| !s.is_empty() && s != "null");
        let req = HarnessApprovalRequest {
            approval_id,
            harness: "antigravity".to_string(),
            method: "antigravity/mcp".to_string(),
            title: "Antigravity 请求调用外部 MCP 工具".to_string(),
            command: Some(display_cmd.clone()),
            cwd: None,
            reason: args_reason,
            diff: None,
        };
        let meta = AntigravityInteractionMeta {
            cascade_id: cascade_id.to_string(),
            trajectory_id: trajectory_id.to_string(),
            step_index,
            interaction_kind: "mcp".to_string(),
            proposed_command_line: Some(display_cmd),
            absolute_path_uri: None,
            target_uri: None,
            scope: None,
        };
        return Some((req, meta));
    }

    if stype.contains("BROWSER") {
        let action_name = step
            .pointer("/browserAction/action")
            .or_else(|| step.pointer("/browserAction/type"))
            .or_else(|| step.pointer("/browser/action"))
            .and_then(|s| s.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let url = step
            .pointer("/browserAction/url")
            .or_else(|| step.pointer("/browser/url"))
            .and_then(|s| s.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let display_cmd = match (action_name, url) {
            (Some(act), Some(u)) => format!("{act}: {u}"),
            (None, Some(u)) => u.to_string(),
            (Some(act), None) => act.to_string(),
            (None, None) => stype.to_string(),
        };
        let req = HarnessApprovalRequest {
            approval_id,
            harness: "antigravity".to_string(),
            method: "antigravity/browserAction".to_string(),
            title: "Antigravity 请求执行浏览器操作".to_string(),
            command: Some(display_cmd.clone()),
            cwd: None,
            reason: url.map(|u| u.to_string()),
            diff: None,
        };
        let meta = AntigravityInteractionMeta {
            cascade_id: cascade_id.to_string(),
            trajectory_id: trajectory_id.to_string(),
            step_index,
            interaction_kind: "browser_action".to_string(),
            proposed_command_line: Some(display_cmd),
            absolute_path_uri: None,
            target_uri: None,
            scope: None,
        };
        return Some((req, meta));
    }

    None
}

fn read_antigravity_db_step_count(cid: &str) -> Option<u32> {
    let gemini_dir = super::resolve_antigravity_gemini_dir()?;
    let db_path = gemini_dir
        .join("antigravity")
        .join("conversation_summaries.db");
    let conn = rusqlite::Connection::open_with_flags(
        &db_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()?;
    let _ = conn.busy_timeout(Duration::from_millis(500));
    let count: i64 = conn
        .query_row(
            "SELECT COALESCE(step_count, 0) FROM conversation_summaries WHERE conversation_id = ?1 LIMIT 1",
            [cid],
            |row| row.get(0),
        )
        .ok()?;
    u32::try_from(count.max(0)).ok()
}

fn is_protocol_unsupported_error(err: &str) -> bool {
    let upper = err.to_ascii_uppercase();
    upper.contains("HTTP 401")
        || upper.contains("HTTP 403")
        || upper.contains("HTTP 404")
        || upper.contains("HTTP 415")
        || upper.contains("HTTP 501")
        || upper.contains("UNIMPLEMENTED")
        || upper.contains("CONNECT TRAILER ERROR")
}

struct StreamShutdownGuard {
    stop: Arc<AtomicBool>,
    socket: Arc<Mutex<Option<TcpStream>>>,
}

impl Drop for StreamShutdownGuard {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Ok(mut g) = self.socket.lock() {
            if let Some(sock) = g.take() {
                let _ = sock.shutdown(Shutdown::Both);
            }
        }
    }
}

struct CooperativeTcpReader {
    stream: TcpStream,
    stop: Arc<AtomicBool>,
    deadline: Option<Instant>,
}

impl Read for CooperativeTcpReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        loop {
            if self.stop.load(Ordering::Acquire) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::ConnectionAborted,
                    "connect stream stopped",
                ));
            }
            match self.stream.read(buf) {
                Ok(n) => return Ok(n),
                Err(e) if matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) => {
                    if self.stop.load(Ordering::Acquire) {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::ConnectionAborted,
                            "connect stream stopped",
                        ));
                    }
                    if let Some(dl) = self.deadline {
                        if Instant::now() >= dl {
                            return Err(e);
                        }
                    }
                    continue;
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
    }
}

struct ChunkedBodyReader<R: BufRead> {
    reader: R,
    chunk_remaining: usize,
    eof: bool,
}

impl<R: BufRead> ChunkedBodyReader<R> {
    fn new(reader: R) -> Self {
        Self {
            reader,
            chunk_remaining: 0,
            eof: false,
        }
    }
}

impl<R: BufRead> Read for ChunkedBodyReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.eof || buf.is_empty() {
            return Ok(0);
        }
        if self.chunk_remaining == 0 {
            let mut size_line = String::new();
            let read_n = self.reader.read_line(&mut size_line)?;
            if read_n == 0 {
                self.eof = true;
                return Ok(0);
            }
            let hex_part = size_line
                .trim_end_matches(&['\r', '\n'][..])
                .split(';')
                .next()
                .unwrap_or("")
                .trim();
            let size = usize::from_str_radix(hex_part, 16).map_err(|e| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("invalid HTTP chunk size '{hex_part}': {e}"),
                )
            })?;
            if size == 0 {
                loop {
                    let mut trailer = String::new();
                    let tn = self.reader.read_line(&mut trailer)?;
                    if tn == 0 || trailer.trim().is_empty() {
                        break;
                    }
                }
                self.eof = true;
                return Ok(0);
            }
            self.chunk_remaining = size;
        }
        let want = buf.len().min(self.chunk_remaining);
        let n = self.reader.read(&mut buf[..want])?;
        if n == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "unexpected EOF inside HTTP chunk",
            ));
        }
        self.chunk_remaining -= n;
        if self.chunk_remaining == 0 {
            let mut crlf = String::new();
            let _ = self.reader.read_line(&mut crlf)?;
        }
        Ok(n)
    }
}

struct ContentLengthReader<R: Read> {
    reader: R,
    remaining: usize,
}

impl<R: Read> Read for ContentLengthReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.remaining == 0 {
            return Ok(0);
        }
        let want = buf.len().min(self.remaining);
        let n = self.reader.read(&mut buf[..want])?;
        self.remaining -= n;
        Ok(n)
    }
}

enum HttpStreamBody<R: BufRead> {
    Chunked(ChunkedBodyReader<R>),
    Sized(ContentLengthReader<R>),
    UntilEof(R),
}

impl<R: BufRead> Read for HttpStreamBody<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            HttpStreamBody::Chunked(r) => r.read(buf),
            HttpStreamBody::Sized(r) => r.read(buf),
            HttpStreamBody::UntilEof(r) => r.read(buf),
        }
    }
}

fn is_valid_loopback_http_host(host_port: &str) -> bool {
    let trimmed = host_port.trim();
    if trimmed.is_empty() || trimmed.bytes().any(|b| matches!(b, b'\r' | b'\n' | b'\0' | b' ' | b'\t' | b'@')) {
        return false;
    }
    let host = if trimmed.starts_with('[') {
        let Some(end) = trimmed.find(']') else {
            return false;
        };
        &trimmed[1..end]
    } else if let Some((h, _port)) = trimmed.split_once(':') {
        h
    } else {
        trimmed
    };
    matches!(host.to_ascii_lowercase().as_str(), "127.0.0.1" | "localhost" | "::1")
}

fn parse_http_host_port_path(url: &str) -> Option<(String, String)> {
    let trimmed = url.trim();
    if trimmed.bytes().any(|b| matches!(b, b'\r' | b'\n' | b'\0')) {
        return None;
    }
    let rest = trimmed.strip_prefix("http://")?;
    let (hp, path) = if let Some((hp, tail)) = rest.split_once('/') {
        (hp, format!("/{tail}"))
    } else {
        (rest, "/".to_string())
    };
    if !is_valid_loopback_http_host(hp) {
        return None;
    }
    Some((hp.to_string(), path))
}

fn open_connect_stream_reader(
    stream_url: &str,
    csrf: &str,
    framed_req: &[u8],
    stop: &Arc<AtomicBool>,
    active_sock: &Arc<Mutex<Option<TcpStream>>>,
) -> Result<Box<dyn Read + Send>, String> {
    if csrf.bytes().any(|b| matches!(b, b'\r' | b'\n' | b'\0')) {
        return Err("StreamAgentStateUpdates CSRF token 含非法换行符".to_string());
    }
    if let Some((host_port, path)) = parse_http_host_port_path(stream_url) {
        let addr = host_port
            .to_socket_addrs()
            .ok()
            .and_then(|mut it| it.next())
            .ok_or_else(|| format!("StreamAgentStateUpdates 无法解析回环地址: {host_port}"))?;
        let mut sock = TcpStream::connect_timeout(&addr, Duration::from_secs(3))
            .map_err(|e| format!("StreamAgentStateUpdates 连接失败: {e}"))?;
        let _ = sock.set_read_timeout(Some(Duration::from_millis(400)));
        let _ = sock.set_write_timeout(Some(Duration::from_secs(3)));
        if let Ok(cloned) = sock.try_clone() {
            if let Ok(mut g) = active_sock.lock() {
                *g = Some(cloned);
            }
        }
        let header = format!(
            "POST {path} HTTP/1.1\r\nHost: {host_port}\r\nContent-Type: application/connect+json\r\nConnect-Protocol-Version: 1\r\nConnect-Accept-Encoding: identity\r\nx-antigravity-csrf-token: {csrf}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            framed_req.len()
        );
        let mut wire_req = Vec::with_capacity(header.len() + framed_req.len());
        wire_req.extend_from_slice(header.as_bytes());
        wire_req.extend_from_slice(framed_req);
        sock.write_all(&wire_req)
            .and_then(|_| sock.flush())
            .map_err(|e| format!("StreamAgentStateUpdates 发送握手失败: {e}"))?;

        let coop = CooperativeTcpReader {
            stream: sock,
            stop: stop.clone(),
            deadline: Some(Instant::now() + Duration::from_secs(3)),
        };
        let mut buf_reader = BufReader::new(coop);
        let mut status_line = String::new();
        buf_reader
            .read_line(&mut status_line)
            .map_err(|e| format!("StreamAgentStateUpdates 读取状态行失败: {e}"))?;
        let status_code: u16 = status_line
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);

        let mut is_chunked = false;
        let mut content_length: Option<usize> = None;
        loop {
            let mut hline = String::new();
            let hn = buf_reader
                .read_line(&mut hline)
                .map_err(|e| format!("StreamAgentStateUpdates 读取响应头失败: {e}"))?;
            if hn == 0 || hline.trim().is_empty() {
                break;
            }
            if let Some((k, v)) = hline.split_once(':') {
                let kl = k.trim().to_ascii_lowercase();
                let vl = v.trim().to_ascii_lowercase();
                if kl == "transfer-encoding" && vl.contains("chunked") {
                    is_chunked = true;
                } else if kl == "content-length" {
                    content_length = vl.parse::<usize>().ok();
                }
            }
        }
        buf_reader.get_mut().deadline = None;

        let mut body = if is_chunked {
            HttpStreamBody::Chunked(ChunkedBodyReader::new(buf_reader))
        } else if let Some(len) = content_length {
            HttpStreamBody::Sized(ContentLengthReader {
                reader: buf_reader,
                remaining: len,
            })
        } else {
            HttpStreamBody::UntilEof(buf_reader)
        };

        if status_code < 200 || status_code >= 300 {
            let mut err_buf = vec![0u8; 4096];
            let n = body.read(&mut err_buf).unwrap_or(0);
            let err_text = String::from_utf8_lossy(&err_buf[..n]).trim().to_string();
            return Err(format!("StreamAgentStateUpdates HTTP {status_code}: {err_text}"));
        }
        return Ok(Box::new(body));
    }

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(3))
        .timeout(Duration::from_secs(600))
        .build();
    let resp = match agent
        .post(stream_url)
        .set("Content-Type", "application/connect+json")
        .set("Connect-Protocol-Version", "1")
        .set("Connect-Accept-Encoding", "identity")
        .set("x-antigravity-csrf-token", csrf)
        .send_bytes(framed_req)
    {
        Ok(r) => r,
        Err(ureq::Error::Status(code, r)) => {
            let err_body = r.into_string().unwrap_or_default();
            return Err(format!(
                "StreamAgentStateUpdates HTTP {code}: {}",
                err_body.trim()
            ));
        }
        Err(e) => return Err(format!("StreamAgentStateUpdates 连接失败: {e}")),
    };
    Ok(Box::new(resp.into_reader()))
}

pub fn sidecar_stream_turn(
    req: &crate::harness_sync::AntigravitySidecarRequest,
    emit: &mut dyn FnMut(&AntigravitySidecarStreamFrame) -> bool,
) {
    ensure_sidecar_catalog_loaded();
    let Ok((base, csrf)) = ls_credentials_from_env() else {
        let _ = emit(&AntigravitySidecarStreamFrame {
            kind: "error".to_string(),
            error: Some("Sidecar 未注入 ANTIGRAVITY_LS_ADDRESS / CSRF_TOKEN".to_string()),
            ..Default::default()
        });
        return;
    };

    let prompt = req.prompt.as_deref().unwrap_or("").replace('\0', "");
    if prompt.trim().is_empty() && req.attachments.is_empty() {
        let _ = emit(&AntigravitySidecarStreamFrame {
            kind: "error".to_string(),
            error: Some("发送内容为空".to_string()),
            ..Default::default()
        });
        return;
    }

    let cid = match req
        .conversation_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "__new__")
    {
        Some(existing) => existing.to_string(),
        None => {
            match crate::harness_sync::call_conversation_service_create(
                req.project_id.as_deref(),
                req.title.as_deref(),
                req.model.as_deref(),
                None,
            ) {
                Some(Ok(new_cid)) => new_cid,
                Some(Err(e)) => {
                    let _ = emit(&AntigravitySidecarStreamFrame {
                        kind: "error".to_string(),
                        error: Some(format!("创建 Antigravity 对话失败: {e}")),
                        ..Default::default()
                    });
                    return;
                }
                None => {
                    let _ = emit(&AntigravitySidecarStreamFrame {
                        kind: "error".to_string(),
                        error: Some("Sidecar 环境变量缺失，无法创建对话".to_string()),
                        ..Default::default()
                    });
                    return;
                }
            }
        }
    };

    if !emit(&AntigravitySidecarStreamFrame {
        kind: "started".to_string(),
        conversation_id: Some(cid.clone()),
        ..Default::default()
    }) {
        return;
    }

    let (media_items, media_warnings) = upload_media_attachments_in_sidecar(&req.attachments);
    for w in media_warnings {
        let _ = emit(&AntigravitySidecarStreamFrame {
            kind: "tool".to_string(),
            conversation_id: Some(cid.clone()),
            tool_name: Some(w),
            ..Default::default()
        });
    }

    let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
    let (frame_tx, frame_rx) = mpsc::channel::<Result<serde_json::Value, String>>();
    let stream_stop = Arc::new(AtomicBool::new(false));
    let active_sock = Arc::new(Mutex::new(None::<TcpStream>));
    let _stream_guard = StreamShutdownGuard {
        stop: stream_stop.clone(),
        socket: active_sock.clone(),
    };
    let stream_stop_bg = stream_stop.clone();
    let active_sock_bg = active_sock.clone();
    let stream_url = format!("{base}/{LS_SERVICE}/StreamAgentStateUpdates");
    let stream_csrf = csrf.clone();
    let stream_cid = cid.clone();

    std::thread::Builder::new()
        .name("atp-ag-connect-stream".to_string())
        .spawn(move || {
            let req_json = serde_json::to_vec(&serde_json::json!({
                "conversationId": stream_cid,
            }))
            .unwrap_or_default();
            let framed = encode_connect_envelope(&req_json);
            let mut reader = match open_connect_stream_reader(
                &stream_url,
                &stream_csrf,
                &framed,
                &stream_stop_bg,
                &active_sock_bg,
            ) {
                Ok(r) => r,
                Err(err) => {
                    let _ = ready_tx.send(Err(err));
                    return;
                }
            };
            let _ = ready_tx.send(Ok(()));
            while !stream_stop_bg.load(Ordering::Acquire) {
                match read_next_connect_frame(&mut reader) {
                    Ok(Some((flags, payload))) => {
                        if flags & 0x02 != 0 {
                            if let Ok(trailer) = serde_json::from_slice::<serde_json::Value>(&payload) {
                                if let Some(err_obj) = trailer.get("error") {
                                    let _ = frame_tx.send(Err(format!("Connect trailer error: {err_obj}")));
                                }
                            }
                            break;
                        }
                        if flags & 0x01 != 0 {
                            let _ = frame_tx.send(Err("Connect stream 返回不支持的压缩帧 (flags & 0x01)".to_string()));
                            break;
                        }
                        if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&payload) {
                            if frame_tx.send(Ok(val)).is_err() {
                                break;
                            }
                        }
                    }
                    Ok(None) => break,
                    Err(e) => {
                        if !stream_stop_bg.load(Ordering::Acquire) {
                            let _ = frame_tx.send(Err(format!("读取流帧断开: {e}")));
                        }
                        break;
                    }
                }
            }
            if let Ok(mut g) = active_sock_bg.lock() {
                if let Some(sock) = g.take() {
                    let _ = sock.shutdown(Shutdown::Both);
                }
            }
        })
        .ok();

    let mut stream_handshake_err: Option<String> = None;
    match ready_rx.recv_timeout(Duration::from_millis(800)) {
        Ok(Err(stream_err)) => {
            log::warn!("[AG-BRIDGE] StreamAgentStateUpdates unavailable: {stream_err}");
            stream_handshake_err = Some(stream_err);
        }
        Err(mpsc::RecvTimeoutError::Timeout) => {
            stream_handshake_err = Some("StreamAgentStateUpdates 握手超时".to_string());
        }
        _ => {}
    }

    let mut initial_baseline_idx: u32 = read_antigravity_db_step_count(&cid).unwrap_or(0);
    if stream_handshake_err.is_none() {
        let snap_deadline = Instant::now() + Duration::from_millis(400);
        let mut got_snapshot = false;
        while let Some(rem) = snap_deadline.checked_duration_since(Instant::now()) {
            let wait_for = if got_snapshot {
                rem.min(Duration::from_millis(20))
            } else {
                rem
            };
            match frame_rx.recv_timeout(wait_for) {
                Ok(Ok(init_val)) => {
                    got_snapshot = true;
                    if let Some(indices) = init_val
                        .pointer("/update/mainTrajectoryUpdate/stepsUpdate/indices")
                        .and_then(|v| v.as_array())
                    {
                        for idx_v in indices {
                            if let Some(idx) = idx_v.as_u64() {
                                initial_baseline_idx = initial_baseline_idx.max((idx as u32).saturating_add(1));
                            }
                        }
                    }
                    if let Some(total) = init_val
                        .pointer("/update/mainTrajectoryUpdate/stepsUpdate/totalLength")
                        .and_then(|v| v.as_u64())
                    {
                        initial_baseline_idx = initial_baseline_idx.max(total as u32);
                    }
                }
                Ok(Err(err)) => {
                    stream_handshake_err = Some(err);
                    break;
                }
                Err(_) => break,
            }
        }
    }
    let mut min_turn_step_idx: u32 = initial_baseline_idx;

    let tp_path = super::transcript::sanitize_safe_session_id(&cid).and_then(|safe_cid| {
        super::resolve_antigravity_gemini_dir().map(|g| {
            g.join("antigravity")
                .join("brain")
                .join(safe_cid)
                .join(".system_generated")
                .join("logs")
                .join("transcript.jsonl")
        })
    });
    let baseline_reply_count = tp_path
        .as_ref()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|raw| super::transcript::inspect_antigravity_reply_snapshot(&raw).assistant_reply_count)
        .unwrap_or(0);

    let placeholder = resolve_model_effort_to_placeholder(req.model.as_deref(), req.effort.as_deref());

    // Keep Antigravity Desktop's composer model indicator aligned with the model ATP is
    // actually dispatching for this turn (best-effort, never blocks sending on failure).
    if let Some(ref ph) = placeholder {
        let jb_body = serde_json::json!({
            "appState": {
                "lastSelectedAgentModel": ph,
            }
        });
        let _ = call_ls_unary_json(
            LS_SERVICE,
            "JetboxWriteState",
            &jb_body,
            Duration::from_millis(1200),
        );
    }

    let mut send_body = serde_json::json!({
        "cascadeId": cid,
        "items": [{ "text": prompt }],
    });
    if !media_items.is_empty() {
        send_body["media"] = serde_json::Value::Array(media_items);
    }
    if let Some(ref ph) = placeholder {
        send_body["cascadeConfig"] = serde_json::json!({
            "plannerConfig": {
                "conversational": {},
                "requestedModel": { "model": ph },
            }
        });
    }

    if let Err(err) = call_ls_unary_json(
        LS_SERVICE,
        "SendUserCascadeMessage",
        &send_body,
        Duration::from_secs(20),
    ) {
        let is_proto_err = is_protocol_unsupported_error(&err)
            || stream_handshake_err
                .as_deref()
                .map(is_protocol_unsupported_error)
                .unwrap_or(false);
        let msg = if is_proto_err {
            format!("PROTOCOL_UNSUPPORTED: {err}")
        } else {
            format!("发送消息失败: {err}")
        };
        let _ = emit(&AntigravitySidecarStreamFrame {
            kind: "error".to_string(),
            conversation_id: Some(cid),
            error: Some(msg),
            ..Default::default()
        });
        return;
    }

    let start = Instant::now();
    let mut saw_activity = false;
    let mut locked_user_step = false;
    let mut planner_texts: BTreeMap<u32, String> = BTreeMap::new();
    let mut last_emitted_text = String::new();
    let mut last_tool_summary = String::new();
    let mut active_waiting: HashMap<u32, String> = HashMap::new();
    let mut last_heartbeat = Instant::now();
    let mut last_conv_poll = Instant::now();

    while start.elapsed() < Duration::from_secs(600) {
        match frame_rx.recv_timeout(Duration::from_millis(350)) {
            Ok(Ok(frame_val)) => {
                let Some(upd) = frame_val.get("update") else {
                    continue;
                };
                let traj_id = upd
                    .get("trajectoryId")
                    .and_then(|s| s.as_str())
                    .unwrap_or("")
                    .to_string();
                let status = upd.get("status").and_then(|s| s.as_str()).unwrap_or("");
                let fully_idle = upd.get("fullyIdle").and_then(|b| b.as_bool()).unwrap_or(false);

                if status.contains("RUNNING") {
                    saw_activity = true;
                }

                if let Some(steps_upd) = upd.pointer("/mainTrajectoryUpdate/stepsUpdate") {
                    let indices = steps_upd
                        .get("indices")
                        .and_then(|v| v.as_array())
                        .cloned()
                        .unwrap_or_default();
                    let steps = steps_upd
                        .get("steps")
                        .and_then(|v| v.as_array())
                        .cloned()
                        .unwrap_or_default();
                    let total_len = steps_upd
                        .get("totalLength")
                        .and_then(|v| v.as_u64())
                        .map(|u| u as u32);
                    let step_len = steps.len() as u32;
                    let inferred_base = total_len.map(|t| t.saturating_sub(step_len)).unwrap_or(0);

                    for (pos, step) in steps.iter().enumerate() {
                        let step_idx = indices
                            .get(pos)
                            .and_then(|v| v.as_u64())
                            .map(|u| u as u32)
                            .unwrap_or_else(|| inferred_base.saturating_add(pos as u32));
                        if step_idx < min_turn_step_idx {
                            continue;
                        }
                        let stype = step.get("type").and_then(|s| s.as_str()).unwrap_or("");
                        let sstatus = step.get("status").and_then(|s| s.as_str()).unwrap_or("");
                        saw_activity = true;

                        if !locked_user_step && stype.contains("USER_INPUT") && step_idx >= initial_baseline_idx {
                            min_turn_step_idx = step_idx;
                            locked_user_step = true;
                            planner_texts.retain(|k, _| *k >= min_turn_step_idx);
                        }

                        if sstatus != "CORTEX_STEP_STATUS_WAITING" {
                            if let Some(prev_apr_id) = active_waiting.remove(&step_idx) {
                                if !emit(&AntigravitySidecarStreamFrame {
                                    kind: "interaction_resolved".to_string(),
                                    conversation_id: Some(cid.clone()),
                                    approval_id: Some(prev_apr_id),
                                    ..Default::default()
                                }) {
                                    return;
                                }
                            }
                        }

                        if sstatus == "CORTEX_STEP_STATUS_WAITING" && !active_waiting.contains_key(&step_idx) {
                            if let Some((apr_req, meta)) = extract_waiting_interaction_from_step(
                                &cid,
                                &traj_id,
                                step_idx,
                                step,
                            ) {
                                active_waiting.insert(step_idx, apr_req.approval_id.clone());
                                if !emit(&AntigravitySidecarStreamFrame {
                                    kind: "waiting_interaction".to_string(),
                                    conversation_id: Some(cid.clone()),
                                    approval: Some(apr_req),
                                    interaction_meta: Some(meta),
                                    ..Default::default()
                                }) {
                                    return;
                                }
                            }
                        }

                        if stype.contains("PLANNER_RESPONSE") {
                            if let Some(txt) = extract_planner_response_text(step) {
                                planner_texts.insert(step_idx, txt);
                                if let Some((_, latest)) = planner_texts.iter().next_back() {
                                    if *latest != last_emitted_text {
                                        last_emitted_text = latest.clone();
                                        if !emit(&AntigravitySidecarStreamFrame {
                                            kind: "replace".to_string(),
                                            conversation_id: Some(cid.clone()),
                                            text: Some(last_emitted_text.clone()),
                                            ..Default::default()
                                        }) {
                                            return;
                                        }
                                    }
                                }
                            }
                        } else if sstatus.contains("RUNNING") {
                            if let Some(summary) = summarize_antigravity_tool_step(step) {
                                if summary != last_tool_summary {
                                    last_tool_summary = summary.clone();
                                    let _ = emit(&AntigravitySidecarStreamFrame {
                                        kind: "tool".to_string(),
                                        conversation_id: Some(cid.clone()),
                                        tool_name: Some(summary),
                                        ..Default::default()
                                    });
                                }
                            }
                        }
                    }
                }

                let is_idle = fully_idle
                    || status == "CASCADE_RUN_STATUS_IDLE"
                    || status == "CASCADE_RUN_STATUS_CANCELED";
                if saw_activity && is_idle && active_waiting.is_empty() {
                    break;
                }
            }
            Ok(Err(stream_err)) => {
                if !saw_activity
                    && last_emitted_text.trim().is_empty()
                    && is_protocol_unsupported_error(&stream_err)
                {
                    let _ = emit(&AntigravitySidecarStreamFrame {
                        kind: "error".to_string(),
                        conversation_id: Some(cid),
                        error: Some(format!("PROTOCOL_UNSUPPORTED: {stream_err}")),
                        ..Default::default()
                    });
                    return;
                }
                break;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if last_heartbeat.elapsed() >= Duration::from_millis(1200) {
                    last_heartbeat = Instant::now();
                    if !emit(&AntigravitySidecarStreamFrame {
                        kind: "heartbeat".to_string(),
                        conversation_id: Some(cid.clone()),
                        ..Default::default()
                    }) {
                        return;
                    }
                }
                if start.elapsed() >= Duration::from_secs(2)
                    && active_waiting.is_empty()
                    && last_conv_poll.elapsed() >= Duration::from_millis(1800)
                {
                    last_conv_poll = Instant::now();
                    if let Ok(conv_val) = call_ls_unary_json(
                        CONV_SERVICE,
                        "GetConversation",
                        &serde_json::json!({ "conversationId": cid }),
                        Duration::from_secs(2),
                    ) {
                        let running = crate::harness_sync::parse_antigravity_run_state_value(&conv_val);
                        if running == Some(true) {
                            saw_activity = true;
                        } else if running == Some(false) && saw_activity {
                            break;
                        }
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }

    drop(_stream_guard);

    for (_, apr_id) in active_waiting.drain() {
        let _ = emit(&AntigravitySidecarStreamFrame {
            kind: "interaction_resolved".to_string(),
            conversation_id: Some(cid.clone()),
            approval_id: Some(apr_id),
            ..Default::default()
        });
    }

    if last_emitted_text.trim().is_empty() {
        if let Some(ref tp) = tp_path {
            if let Ok(raw) = std::fs::read_to_string(tp) {
                let snap = super::transcript::inspect_antigravity_reply_snapshot(&raw);
                if snap.assistant_reply_count > baseline_reply_count
                    && !snap.latest_reply_text.trim().is_empty()
                {
                    last_emitted_text = snap.latest_reply_text;
                }
            }
        }
    }

    let _ = emit(&AntigravitySidecarStreamFrame {
        kind: "completed".to_string(),
        conversation_id: Some(cid),
        text: (!last_emitted_text.trim().is_empty()).then_some(last_emitted_text),
        ..Default::default()
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn connect_envelope_roundtrip_handles_multiple_frames_and_trailer() {
        let f1 = encode_connect_envelope(br#"{"update":{"status":"CASCADE_RUN_STATUS_RUNNING"}}"#);
        let mut f2 = encode_connect_envelope(br#"{"error":{"code":"canceled"}}"#);
        f2[0] = 0x02;
        let mut combined = Vec::new();
        combined.extend_from_slice(&f1);
        combined.extend_from_slice(&f2);

        let mut cur = Cursor::new(combined);
        let (fl1, p1) = read_next_connect_frame(&mut cur).unwrap().unwrap();
        assert_eq!(fl1, 0x00);
        let v1: serde_json::Value = serde_json::from_slice(&p1).unwrap();
        assert_eq!(v1["update"]["status"], "CASCADE_RUN_STATUS_RUNNING");

        let (fl2, p2) = read_next_connect_frame(&mut cur).unwrap().unwrap();
        assert_eq!(fl2, 0x02);
        let v2: serde_json::Value = serde_json::from_slice(&p2).unwrap();
        assert_eq!(v2["error"]["code"], "canceled");

        assert!(read_next_connect_frame(&mut cur).unwrap().is_none());
    }

    #[test]
    fn ingests_live_model_catalog_and_maps_placeholders_bidirectionally() {
        let sample = serde_json::json!({
            "availableModels": {
                "response": {
                    "models": {
                        "gemini-4-neon-low": { "displayName": "Gemini 4 Neon (Low)" },
                        "gemini-4-neon-high": { "displayName": "Gemini 4 Neon (High)" },
                        "gemini-4-hydrogen-high": { "displayName": "Gemini 4 Hydrogen (High)" },
                        "gemini-4-hydrogen-tiered-high": { "displayName": "Gemini 4 Hydrogen (High)" },
                        "gemini-4-hydrogen-tiered-xhigh": { "displayName": "Gemini 4 Hydrogen (XHigh)" },
                        "gemini-4-hydrogen-xhigh": { "displayName": "Gemini 4 Hydrogen (XHigh)" },
                        "gemini-4-hydrogen-medium": { "displayName": "Gemini 4 Hydrogen (Medium)" },
                        "gemini-4-hydrogen-low": { "displayName": "Gemini 4 Hydrogen (Low)" },
                        "gemini-pro-orchestrator-neon": { "displayName": "Gemini Pro Orchestrator (Neon)" },
                        "gemini-5-future-xhigh": { "displayName": "Gemini 5 Future (Extra High)" }
                    }
                }
            },
            "cascadeModelConfig": {
                "clientModelConfigs": [
                    {
                        "label": "Gemini 4 Neon (Low)",
                        "modelOrAlias": { "model": "MODEL_PLACEHOLDER_M534" },
                        "disabled": false,
                        "provider": "MODEL_PROVIDER_GOOGLE"
                    },
                    {
                        "label": "Gemini 4 Neon (High)",
                        "modelOrAlias": { "model": "MODEL_PLACEHOLDER_M532" },
                        "disabled": false,
                        "provider": "MODEL_PROVIDER_GOOGLE"
                    },
                    {
                        "label": "Gemini 4 Hydrogen (High)",
                        "modelOrAlias": { "model": "MODEL_PLACEHOLDER_M525" },
                        "disabled": false,
                        "provider": "MODEL_PROVIDER_GOOGLE"
                    },
                    {
                        "label": "Gemini 4 Hydrogen (XHigh)",
                        "modelOrAlias": { "model": "MODEL_PLACEHOLDER_M528" },
                        "disabled": false,
                        "provider": "MODEL_PROVIDER_GOOGLE"
                    },
                    {
                        "label": "Gemini 4 Hydrogen (Medium)",
                        "modelOrAlias": { "model": "MODEL_PLACEHOLDER_M526" },
                        "disabled": false,
                        "provider": "MODEL_PROVIDER_GOOGLE"
                    },
                    {
                        "label": "Gemini 4 Hydrogen (Low)",
                        "modelOrAlias": { "model": "MODEL_PLACEHOLDER_M527" },
                        "disabled": false,
                        "provider": "MODEL_PROVIDER_GOOGLE"
                    },
                    {
                        "label": "Gemini Pro Orchestrator (Neon)",
                        "modelOrAlias": { "model": "MODEL_PLACEHOLDER_M537" },
                        "disabled": false,
                        "provider": "MODEL_PROVIDER_GOOGLE"
                    },
                    {
                        "label": "Gemini 5 Future (Extra High)",
                        "modelOrAlias": { "model": "MODEL_PLACEHOLDER_M999" },
                        "disabled": false,
                        "provider": "MODEL_PROVIDER_GOOGLE"
                    }
                ]
            }
        });

        let opts = ingest_antigravity_model_catalog_data(&sample).expect("must ingest catalog");
        assert!(opts.models.iter().any(|m| m.id == "gemini-4-neon"));
        assert_eq!(
            opts.models.iter().filter(|m| m.label == "Gemini 4 Hydrogen").count(),
            1,
            "must never duplicate Gemini 4 Hydrogen across -tiered slugs"
        );
        let hydro_meta = opts.model_meta.get("gemini-4-hydrogen").expect("hydrogen family must exist");
        assert_eq!(hydro_meta.efforts, vec!["low", "medium", "high", "xhigh"]);
        assert!(opts.models.iter().any(|m| m.id == "gemini-pro-orchestrator-neon"));
        assert!(opts.models.iter().any(|m| m.id == "gemini-5-future"));
        let orch_meta = opts.model_meta.get("gemini-pro-orchestrator-neon").unwrap();
        assert!(orch_meta.efforts.is_empty(), "orchestrator must have zero efforts");
        assert!(orch_meta.default_effort.is_none());

        assert_eq!(
            resolve_placeholder_dynamic("MODEL_PLACEHOLDER_M999"),
            Some(("gemini-5-future".to_string(), Some("xhigh".to_string())))
        );
        assert_eq!(
            resolve_model_effort_to_placeholder(Some("gemini-4-neon"), Some("high")),
            Some("MODEL_PLACEHOLDER_M532".to_string())
        );
        assert_eq!(
            resolve_model_effort_to_placeholder(Some("gemini-pro-orchestrator-neon"), None),
            Some("MODEL_PLACEHOLDER_M537".to_string())
        );
    }

    #[test]
    fn extracts_waiting_interactions_for_command_file_and_code_edit() {
        let cmd_step = serde_json::json!({
            "type": "CORTEX_STEP_TYPE_RUN_COMMAND",
            "status": "CORTEX_STEP_STATUS_WAITING",
            "runCommand": {
                "proposedCommandLine": "cargo test --lib",
                "cwd": "D:\\Repo"
            }
        });
        let (req, meta) =
            extract_waiting_interaction_from_step("cid-1", "traj-9", 7, &cmd_step).unwrap();
        assert_eq!(req.harness, "antigravity");
        assert_eq!(req.command.as_deref(), Some("cargo test --lib"));
        assert_eq!(meta.interaction_kind, "run_command");
        assert_eq!(meta.step_index, 7);

        let fp_step = serde_json::json!({
            "type": "CORTEX_STEP_TYPE_VIEW_FILE",
            "status": "CORTEX_STEP_STATUS_WAITING",
            "filePermissionRequest": {
                "absolutePathUri": "file:///D:/secret.txt",
                "scope": "PERMISSION_SCOPE_ONCE"
            }
        });
        let (req2, meta2) =
            extract_waiting_interaction_from_step("cid-1", "traj-9", 8, &fp_step).unwrap();
        assert_eq!(meta2.interaction_kind, "file_permission");
        assert_eq!(req2.command.as_deref(), Some("file:///D:/secret.txt"));

        let edit_step = serde_json::json!({
            "type": "CORTEX_STEP_TYPE_CODE_ACTION",
            "status": "CORTEX_STEP_STATUS_WAITING",
            "codeAction": {
                "absoluteUri": "file:///D:/repo/main.rs",
                "description": "Update main.rs"
            }
        });
        let (req3, meta3) =
            extract_waiting_interaction_from_step("cid-1", "traj-9", 9, &edit_step).unwrap();
        assert_eq!(meta3.interaction_kind, "code_edit");
        assert_eq!(meta3.target_uri.as_deref(), Some("file:///D:/repo/main.rs"));
        assert_eq!(req3.command.as_deref(), Some("file:///D:/repo/main.rs"));

        let mcp_step = serde_json::json!({
            "type": "CORTEX_STEP_TYPE_MCP_TOOL",
            "status": "CORTEX_STEP_STATUS_WAITING",
            "mcp": {
                "serverName": "context7",
                "toolName": "query-docs",
                "arguments": { "topic": "tokio" }
            }
        });
        let (req4, meta4) =
            extract_waiting_interaction_from_step("cid-1", "traj-9", 10, &mcp_step).unwrap();
        assert_eq!(meta4.interaction_kind, "mcp");
        assert_eq!(req4.command.as_deref(), Some("context7/query-docs"));
    }

    #[test]
    fn loopback_connect_stream_handles_chunked_frames_and_shuts_down_cleanly() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let active_sock = Arc::new(Mutex::new(None::<TcpStream>));
        let framed_req = encode_connect_envelope(br#"{"conversationId":"cid-1"}"#);
        let expected_body_len = framed_req.len();

        let (done_tx, done_rx) = mpsc::channel::<()>();
        let srv = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().expect("accept");
            let mut req_buf = Vec::new();
            let mut tmp = [0u8; 512];
            while let Some(hdr_end) = req_buf.windows(4).position(|w| w == b"\r\n\r\n").map(|p| p + 4) {
                if req_buf.len() >= hdr_end + expected_body_len {
                    break;
                }
                let n = sock.read(&mut tmp).unwrap_or(0);
                if n == 0 {
                    break;
                }
                req_buf.extend_from_slice(&tmp[..n]);
            }
            while req_buf.windows(4).position(|w| w == b"\r\n\r\n").is_none() {
                let n = sock.read(&mut tmp).unwrap_or(0);
                if n == 0 {
                    break;
                }
                req_buf.extend_from_slice(&tmp[..n]);
            }
            if let Some(hdr_end) = req_buf.windows(4).position(|w| w == b"\r\n\r\n").map(|p| p + 4) {
                while req_buf.len() < hdr_end + expected_body_len {
                    let n = sock.read(&mut tmp).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    req_buf.extend_from_slice(&tmp[..n]);
                }
            }

            let f1 = encode_connect_envelope(br#"{"update":{"status":"CASCADE_RUN_STATUS_RUNNING"}}"#);
            let mut trailer_payload = vec![0x02u8];
            let trailer_json = br#"{"metadata":{}}"#;
            trailer_payload.extend_from_slice(&(trailer_json.len() as u32).to_be_bytes());
            trailer_payload.extend_from_slice(trailer_json);

            let resp_head = "HTTP/1.1 200 OK\r\nContent-Type: application/connect+json\r\nTransfer-Encoding: chunked\r\n\r\n";
            sock.write_all(resp_head.as_bytes()).unwrap();
            let c1_hdr = format!("{:X}\r\n", f1.len());
            sock.write_all(c1_hdr.as_bytes()).unwrap();
            sock.write_all(&f1).unwrap();
            sock.write_all(b"\r\n").unwrap();
            let c2_hdr = format!("{:X}\r\n", trailer_payload.len());
            sock.write_all(c2_hdr.as_bytes()).unwrap();
            sock.write_all(&trailer_payload).unwrap();
            sock.write_all(b"\r\n0\r\n\r\n").unwrap();
            sock.flush().unwrap();
            let _ = sock.shutdown(Shutdown::Write);
            let _ = done_rx.recv_timeout(Duration::from_secs(2));
        });

        let url = format!("http://{addr}/{LS_SERVICE}/StreamAgentStateUpdates");
        let mut reader = open_connect_stream_reader(
            &url,
            "csrf-test",
            &framed_req,
            &stop,
            &active_sock,
        )
        .expect("open chunked connect stream");

        let (flags1, body1) = read_next_connect_frame(&mut reader).unwrap().unwrap();
        assert_eq!(flags1, 0);
        let v1: serde_json::Value = serde_json::from_slice(&body1).unwrap();
        assert_eq!(
            v1.pointer("/update/status").and_then(|v| v.as_str()),
            Some("CASCADE_RUN_STATUS_RUNNING")
        );

        let (flags2, _body2) = read_next_connect_frame(&mut reader).unwrap().unwrap();
        assert_eq!(flags2 & 0x02, 0x02);
        assert!(read_next_connect_frame(&mut reader).unwrap().is_none());
        let _ = done_tx.send(());
        srv.join().unwrap();
    }

    #[test]
    fn resolve_model_effort_does_not_bleed_effort_across_model_families() {
        let ph = resolve_model_effort_to_placeholder_with_desktop(
            Some("gemini-4-hydrogen"),
            None,
            Some("gemini-4-neon"),
            Some("low"),
        );
        // 目标为 gemini-4-hydrogen 且未指定思考等级，绝不应继承桌面端 gemini-4-neon 的 low (M527)，而应走默认 high。
        assert_ne!(ph.as_deref(), Some("MODEL_PLACEHOLDER_M527"));
        assert!(
            matches!(
                ph.as_deref(),
                Some("MODEL_PLACEHOLDER_M525") | Some("MODEL_PLACEHOLDER_M530")
            ),
            "unexpected placeholder: {ph:?}"
        );

        let ph_same = resolve_model_effort_to_placeholder_with_desktop(
            Some("gemini-4-neon"),
            None,
            Some("gemini-4-neon"),
            Some("low"),
        );
        assert_eq!(ph_same.as_deref(), Some("MODEL_PLACEHOLDER_M534"));
    }

    #[test]
    fn sidecar_respond_interaction_rejects_unknown_kind() {
        let meta = AntigravityInteractionMeta {
            cascade_id: "cid-1".to_string(),
            interaction_kind: "unknown_future_kind".to_string(),
            ..Default::default()
        };
        let err = sidecar_respond_interaction(&meta, true).expect_err("must reject unknown kind");
        assert!(err.contains("不支持的交互审批类型"));
    }

    #[test]
    fn cancel_turn_approvals_drops_waiter_without_sending_decline() {
        let rx = super::register_approval_waiter("turn-ag-cancel-test", "apr-ag-cancel-test");
        super::cancel_turn_approvals_in_medium("turn-ag-cancel-test");
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(50)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
    }

    #[test]
    fn maps_antigravity_permission_modes_to_exact_agent_permission_preset_enums() {
        assert_eq!(
            map_mode_to_permission_preset_enum("turbo"),
            Some("AGENT_PERMISSION_PRESET_TURBO")
        );
        assert_eq!(
            map_mode_to_permission_preset_enum("auto"),
            Some("AGENT_PERMISSION_PRESET_AUTO")
        );
        assert_eq!(
            map_mode_to_permission_preset_enum("request-review"),
            Some("AGENT_PERMISSION_PRESET_REQUEST_REVIEW")
        );
        assert_eq!(
            map_mode_to_permission_preset_enum("plan"),
            Some("AGENT_PERMISSION_PRESET_REQUEST_REVIEW")
        );
        assert_eq!(map_mode_to_permission_preset_enum("unknown-mode"), None);
    }
}

