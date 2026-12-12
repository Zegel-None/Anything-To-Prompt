use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

use super::{
    basename_of_path, format_claude_model_label, format_codex_model_display,
    parse_codex_config_toml_top_level, ExternalHarnessCatalog, ExternalWorkspaceGroup,
    HarnessComposerOptions, HarnessModelMeta, HarnessOptionItem,
};

static CODEX_PROBE_CACHE: OnceLock<Mutex<Option<(Instant, HarnessComposerOptions)>>> =
    OnceLock::new();

fn env_non_empty(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Resolve Codex local home directory (`$CODEX_HOME` -> `~/.codex`).
pub fn resolve_codex_home() -> Option<PathBuf> {
    if let Some(dir) = env_non_empty("CODEX_HOME") {
        return Some(PathBuf::from(dir));
    }
    dirs::home_dir().map(|h| h.join(".codex"))
}

/// Resolve Claude Code local config directory (`$CLAUDE_CONFIG_DIR` -> `~/.claude`).
pub fn resolve_claude_home() -> Option<PathBuf> {
    if let Some(dir) = env_non_empty("CLAUDE_CONFIG_DIR") {
        return Some(PathBuf::from(dir));
    }
    dirs::home_dir().map(|h| h.join(".claude"))
}

/// Resolve Antigravity `.gemini` root directory:
/// `$ANTIGRAVITY_HOME` / `$GEMINI_HOME` / `$GEMINI_CLI_HOME` -> `~/.gemini`.
/// If pointed directly at `.../.gemini/antigravity` or `.../.gemini/antigravity-cli`,
/// normalizes to the parent `.gemini` root automatically.
pub fn resolve_antigravity_gemini_dir() -> Option<PathBuf> {
    let raw = env_non_empty("ANTIGRAVITY_HOME")
        .or_else(|| env_non_empty("GEMINI_HOME"))
        .or_else(|| env_non_empty("GEMINI_CLI_HOME"));

    if let Some(dir) = raw {
        let p = PathBuf::from(&dir);
        if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
            let low = name.to_ascii_lowercase();
            if low == "antigravity" || low == "antigravity-cli" {
                if let Some(parent) = p.parent() {
                    return Some(parent.to_path_buf());
                }
            }
        }
        return Some(p);
    }
    dirs::home_dir().map(|h| h.join(".gemini"))
}

/// Build a local Windows `Command`, automatically wrapping `.cmd`/`.bat` shims via `cmd.exe /C`.
pub fn build_local_command(exe: &Path, args: &[String]) -> Command {
    let lower = exe.to_string_lossy().to_ascii_lowercase();
    let mut cmd = if lower.ends_with(".cmd") || lower.ends_with(".bat") {
        let mut c = Command::new("cmd.exe");
        c.arg("/C").arg(exe);
        c.args(args);
        c
    } else {
        let mut c = Command::new(exe);
        c.args(args);
        c
    };
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW.0);
    cmd
}

fn normalize_workspace_key(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "antigravity" | "agy" => "antigravity".to_string(),
        "codex" => "codex".to_string(),
        "claude_code" | "claude-code" | "claudecode" | "claude" => "claude_code".to_string(),
        "dsh" => "dsh".to_string(),
        other => other.to_string(),
    }
}

/// Parse `[model_providers.<id>]` sections + active `model_provider` from Codex `config.toml`.
pub(crate) fn parse_codex_providers_from_toml(text: &str) -> (Option<String>, HashMap<String, String>) {
    let mut active_provider: Option<String> = None;
    let mut providers: HashMap<String, String> = HashMap::new();
    let mut cur_provider: Option<String> = None;
    let mut in_top = true;

    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_top = false;
            cur_provider = None;
            let inner = &trimmed[1..trimmed.len() - 1];
            if let Some(rest) = inner.strip_prefix("model_providers.") {
                let id = rest.trim().trim_matches('"').trim_matches('\'').to_string();
                if !id.is_empty() {
                    providers.entry(id.clone()).or_insert_with(|| id.clone());
                    cur_provider = Some(id);
                }
            }
            continue;
        }
        let Some((k, v)) = trimmed.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = strip_toml_scalar(v);
        if val.is_empty() {
            continue;
        }
        if in_top && key == "model_provider" {
            active_provider = Some(val);
        } else if let Some(ref pid) = cur_provider {
            if key == "name" {
                providers.insert(pid.clone(), val);
            }
        }
    }

    (active_provider, providers)
}

fn strip_toml_scalar(raw: &str) -> String {
    let raw_v = raw.trim();
    if raw_v.starts_with('"') {
        raw_v
            .strip_prefix('"')
            .and_then(|rest| rest.split('"').next())
            .unwrap_or("")
            .trim()
            .to_string()
    } else if raw_v.starts_with('\'') {
        raw_v
            .strip_prefix('\'')
            .and_then(|rest| rest.split('\'').next())
            .unwrap_or("")
            .trim()
            .to_string()
    } else {
        raw_v
            .split('#')
            .next()
            .unwrap_or("")
            .trim()
            .to_string()
    }
}

/// Probe local Codex via `codex app-server` JSON-RPC 2.0 (`initialize` + `model/list` + `config/read`).
pub fn probe_codex_options_via_app_server(codex_exe: &Path) -> Option<HarnessComposerOptions> {
    if let Ok(cache) = CODEX_PROBE_CACHE.get_or_init(|| Mutex::new(None)).lock() {
        if let Some((ts, opts)) = cache.as_ref() {
            if ts.elapsed() < Duration::from_secs(180) {
                return Some(opts.clone());
            }
        }
    }

    let args = vec!["app-server".to_string()];
    let mut cmd = build_local_command(codex_exe, &args);
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    let mut child = cmd.spawn().ok()?;
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        return None;
    };

    let send_line = |stdin: &mut std::process::ChildStdin, v: &serde_json::Value| -> bool {
        if let Ok(s) = serde_json::to_string(v) {
            writeln!(stdin, "{s}").is_ok() && stdin.flush().is_ok()
        } else {
            false
        }
    };

    if !send_line(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "clientInfo": {
                    "name": "anything-to-prompt",
                    "title": "Anything-to-Prompt",
                    "version": env!("CARGO_PKG_VERSION")
                },
                "capabilities": { "experimentalApi": true }
            }
        }),
    ) {
        let _ = child.kill();
        return None;
    }

    let (tx, rx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });

    let mut models_val: Option<serde_json::Value> = None;
    let mut config_val: Option<serde_json::Value> = None;
    let mut got_init = false;
    let deadline = Instant::now() + Duration::from_millis(6500);

    while Instant::now() < deadline {
        let remain = deadline.saturating_duration_since(Instant::now());
        let Ok(line) = rx.recv_timeout(remain.min(Duration::from_millis(400))) else {
            break;
        };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line.trim()) else {
            continue;
        };
        match v.get("id").and_then(|i| i.as_i64()) {
            Some(1) if !got_init => {
                got_init = true;
                let _ = send_line(
                    &mut stdin,
                    &serde_json::json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
                );
                let _ = send_line(
                    &mut stdin,
                    &serde_json::json!({ "jsonrpc": "2.0", "id": 2, "method": "model/list", "params": {} }),
                );
                let _ = send_line(
                    &mut stdin,
                    &serde_json::json!({ "jsonrpc": "2.0", "id": 3, "method": "config/read", "params": {} }),
                );
            }
            Some(2) => {
                models_val = v.get("result").cloned();
                if config_val.is_some() {
                    break;
                }
            }
            Some(3) => {
                config_val = v.get("result").cloned();
                if models_val.is_some() {
                    break;
                }
            }
            _ => {}
        }
    }

    drop(stdin);
    let _ = child.kill();
    let _ = child.wait();

    if !got_init {
        return None;
    }

    let opts = parse_codex_app_server_options(models_val.as_ref(), config_val.as_ref());
    if let Ok(mut cache) = CODEX_PROBE_CACHE.get_or_init(|| Mutex::new(None)).lock() {
        *cache = Some((Instant::now(), opts.clone()));
    }
    Some(opts)
}

pub(crate) fn parse_codex_app_server_options(
    models_res: Option<&serde_json::Value>,
    config_res: Option<&serde_json::Value>,
) -> HarnessComposerOptions {
    let mut models = Vec::new();
    let mut model_meta: HashMap<String, HarnessModelMeta> = HashMap::new();
    let mut seen_models = HashSet::new();

    let cfg_obj = config_res.and_then(|v| v.get("config").or(Some(v)));
    let default_provider = cfg_obj
        .and_then(|c| c.get("model_provider").or_else(|| c.get("modelProvider")))
        .and_then(|s| s.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("openai")
        .to_string();
    let provider_label = if default_provider.eq_ignore_ascii_case("openai") {
        "OpenAI".to_string()
    } else {
        default_provider.clone()
    };

    if let Some(arr) = models_res
        .and_then(|v| v.get("data").or_else(|| v.get("models")).or_else(|| v.get("items")))
        .and_then(|v| v.as_array())
    {
        for item in arr {
            let slug = item
                .get("id")
                .or_else(|| item.get("model"))
                .or_else(|| item.get("slug"))
                .and_then(|s| s.as_str())
                .unwrap_or("")
                .trim();
            if slug.is_empty() || !seen_models.insert(slug.to_string()) {
                continue;
            }
            let disp = item
                .get("displayName")
                .or_else(|| item.get("display_name"))
                .or_else(|| item.get("name"))
                .and_then(|s| s.as_str());
            let label = format_codex_model_display(slug, disp);
            let desc = item
                .get("description")
                .and_then(|s| s.as_str())
                .map(str::trim)
                .unwrap_or("");
            let efforts: Vec<String> = item
                .get("supportedReasoningEfforts")
                .or_else(|| item.get("supported_reasoning_levels"))
                .or_else(|| item.get("supported_reasoning_efforts"))
                .and_then(|v| v.as_array())
                .map(|list| {
                    list.iter()
                        .filter_map(|e| {
                            e.get("reasoningEffort")
                                .or_else(|| e.get("effort"))
                                .and_then(|s| s.as_str())
                                .or_else(|| e.as_str())
                                .map(|s| s.trim().to_ascii_lowercase())
                                .filter(|s| !s.is_empty())
                        })
                        .collect()
                })
                .unwrap_or_default();
            let def_eff = item
                .get("defaultReasoningEffort")
                .or_else(|| item.get("default_reasoning_effort"))
                .and_then(|s| s.as_str())
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty());

            models.push(HarnessOptionItem {
                id: slug.to_string(),
                label,
                desc: if desc.is_empty() {
                    if efforts.is_empty() {
                        provider_label.clone()
                    } else {
                        format!("efforts:{}", efforts.join(","))
                    }
                } else {
                    desc.to_string()
                },
            });
            model_meta.insert(
                slug.to_string(),
                HarnessModelMeta {
                    provider_id: Some(default_provider.clone()),
                    provider_name: Some(provider_label.clone()),
                    efforts,
                    default_effort: def_eff,
                    badge: None,
                },
            );
        }
    }

    let default_model = cfg_obj
        .and_then(|c| c.get("model"))
        .and_then(|s| s.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .or_else(|| models.first().map(|m| m.id.clone()))
        .unwrap_or_default();

    let default_effort = cfg_obj
        .and_then(|c| {
            c.get("model_reasoning_effort")
                .or_else(|| c.get("modelReasoningEffort"))
                .or_else(|| c.get("reasoningEffort"))
        })
        .and_then(|s| s.as_str())
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "high".to_string());

    let default_mode = super::transcript::map_codex_permission_mode(
        cfg_obj
            .and_then(|c| c.get("approval_policy").or_else(|| c.get("approvalPolicy")))
            .and_then(|s| s.as_str()),
        cfg_obj
            .and_then(|c| c.get("sandbox_mode").or_else(|| c.get("sandboxMode")))
            .and_then(|s| s.as_str()),
        cfg_obj
            .and_then(|c| {
                c.get("approvals_reviewer")
                    .or_else(|| c.get("approvalsReviewer"))
            })
            .and_then(|s| s.as_str()),
    )
    .unwrap_or_else(|| "danger-full-access".to_string());

    HarnessComposerOptions {
        harness: "codex".to_string(),
        models,
        efforts: codex_standard_efforts(),
        modes: codex_standard_modes(),
        plugins: Vec::new(),
        actions: vec![
            HarnessOptionItem { id: "/plan".into(), label: "计划模式".into(), desc: "开启只读计划模式".into() },
            HarnessOptionItem { id: "/goal".into(), label: "目标".into(), desc: "设置要持续追求的目标".into() },
        ],
        default_model,
        default_effort,
        default_mode,
        model_meta,
        connected: true,
        source_note: "Codex app-server 实时探测 · 支持双向写回".to_string(),
    }
}

pub(crate) fn codex_standard_efforts() -> Vec<HarnessOptionItem> {
    vec![
        HarnessOptionItem { id: "low".into(), label: "轻度".into(), desc: "快速轻量推理".into() },
        HarnessOptionItem { id: "medium".into(), label: "中".into(), desc: "均衡工程推理".into() },
        HarnessOptionItem { id: "high".into(), label: "高".into(), desc: "深度工程推理".into() },
        HarnessOptionItem { id: "xhigh".into(), label: "极高".into(), desc: "超深度思考预算".into() },
        HarnessOptionItem { id: "max".into(), label: "Max".into(), desc: "最大思考预算".into() },
        HarnessOptionItem { id: "ultra".into(), label: "Ultra".into(), desc: "旗舰多代理深度推理".into() },
    ]
}

pub(crate) fn codex_standard_modes() -> Vec<HarnessOptionItem> {
    vec![
        HarnessOptionItem {
            id: "request-approval".into(),
            label: "请求批准".into(),
            desc: "编辑外部文件和使用互联网时始终询问".into(),
        },
        HarnessOptionItem {
            id: "help-approve".into(),
            label: "帮我批准".into(),
            desc: "仅对检测到的风险操作请求批准".into(),
        },
        HarnessOptionItem {
            id: "danger-full-access".into(),
            label: "完全访问权限".into(),
            desc: "可不受限制地访问互联网和你电脑上的任何文件".into(),
        },
    ]
}

/// Inspect local Claude Code settings from `~/.claude/settings{,.local}.json` and environment.
pub fn load_claude_code_options_dynamic() -> HarnessComposerOptions {
    let local_dir = resolve_claude_home();
    let has_local_dir = local_dir.as_ref().is_some_and(|d| d.is_dir());
    let local_exe = super::resolve_claude_exe();

    let mut settings_docs: Vec<serde_json::Value> = Vec::new();
    let mut env_map: HashMap<String, String> = HashMap::new();

    if let Some(ref claude_dir) = local_dir {
        for file_name in ["settings.local.json", "settings.json"] {
            let path = claude_dir.join(file_name);
            if let Ok(text) = fs::read_to_string(&path) {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                    settings_docs.push(v);
                }
            }
        }
        for key in [
            "ANTHROPIC_BASE_URL",
            "ANTHROPIC_MODEL",
            "ANTHROPIC_DEFAULT_OPUS_MODEL",
            "ANTHROPIC_DEFAULT_SONNET_MODEL",
            "ANTHROPIC_DEFAULT_HAIKU_MODEL",
        ] {
            if let Ok(v) = std::env::var(key) {
                let t = v.trim();
                if !t.is_empty() {
                    env_map.insert(key.to_string(), t.to_string());
                }
            }
        }
    }

    let connected = local_exe.is_some() || has_local_dir || !settings_docs.is_empty();
    build_claude_options_from_docs(&settings_docs, &env_map, connected)
}

pub(crate) fn build_claude_options_from_docs(
    docs: &[serde_json::Value],
    process_env: &HashMap<String, String>,
    connected: bool,
) -> HarnessComposerOptions {
    let mut merged_env = process_env.clone();
    // settings.json first, then settings.local.json overrides (docs is [local, main])
    for doc in docs.iter().rev() {
        if let Some(obj) = doc.get("env").and_then(|v| v.as_object()) {
            for (k, v) in obj {
                if let Some(s) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    merged_env.insert(k.clone(), s.to_string());
                }
            }
        }
    }

    let base_url = merged_env.get("ANTHROPIC_BASE_URL").map(String::as_str).unwrap_or("");
    let (provider_id, provider_name) = if base_url.is_empty() || base_url.contains("anthropic.com") {
        ("anthropic".to_string(), "Anthropic".to_string())
    } else {
        let host = url::Url::parse(base_url)
            .ok()
            .and_then(|u| u.host_str().map(|s| s.to_string()))
            .unwrap_or_else(|| "custom".to_string());
        (host.clone(), format!("自定义网关 ({host})"))
    };

    let mut default_model = String::new();
    let mut default_effort = String::new();
    let mut default_mode = String::new();
    let mut available_models_restricted: Vec<String> = Vec::new();

    for doc in docs {
        if default_model.is_empty() {
            if let Some(m) = doc.get("model").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()) {
                default_model = m.to_string();
            }
        }
        if default_effort.is_empty() {
            if let Some(e) = doc
                .get("effortLevel")
                .or_else(|| doc.get("effort"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                default_effort = e.to_ascii_lowercase();
            }
        }
        if default_mode.is_empty() {
            if let Some(p) = doc
                .pointer("/permissions/defaultMode")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                default_mode = p.to_string();
            }
        }
        if available_models_restricted.is_empty() {
            if let Some(arr) = doc.get("availableModels").and_then(|v| v.as_array()) {
                for item in arr {
                    if let Some(s) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        available_models_restricted.push(s.to_string());
                    }
                }
            }
        }
    }

    if default_model.is_empty() {
        if let Some(m) = merged_env.get("ANTHROPIC_MODEL") {
            default_model = m.clone();
        }
    }
    if default_effort.is_empty() {
        default_effort = "high".to_string();
    }
    if default_mode.is_empty() {
        default_mode = "auto".to_string();
    }

    let effort_ids: Vec<String> = vec![
        "low".into(),
        "medium".into(),
        "high".into(),
        "xhigh".into(),
        "max".into(),
    ];

    let mut models: Vec<HarnessOptionItem> = Vec::new();
    let mut model_meta: HashMap<String, HarnessModelMeta> = HashMap::new();
    let mut seen = HashSet::new();

    let mut push_model = |id: &str, label: Option<&str>, desc: &str, badge: Option<&str>| {
        let trimmed = id.trim();
        if trimmed.is_empty() || !seen.insert(trimmed.to_string()) {
            return;
        }
        let disp = label
            .map(|s| s.to_string())
            .unwrap_or_else(|| format_claude_model_label(trimmed));
        models.push(HarnessOptionItem {
            id: trimmed.to_string(),
            label: disp,
            desc: desc.to_string(),
        });
        model_meta.insert(
            trimmed.to_string(),
            HarnessModelMeta {
                provider_id: Some(provider_id.clone()),
                provider_name: Some(provider_name.clone()),
                efforts: effort_ids.clone(),
                default_effort: Some(default_effort.clone()),
                badge: badge.map(|s| s.to_string()),
            },
        );
    };

    if connected {
        if !available_models_restricted.is_empty() {
            for m in &available_models_restricted {
                push_model(m, None, "来自 settings.json availableModels", None);
            }
        } else {
            if !default_model.is_empty() {
                push_model(&default_model, None, "当前配置默认模型", Some("当前"));
            }
            for (env_key, hint) in [
                ("ANTHROPIC_MODEL", "来自 ANTHROPIC_MODEL"),
                ("ANTHROPIC_DEFAULT_OPUS_MODEL", "Opus 槽位自定义模型"),
                ("ANTHROPIC_DEFAULT_SONNET_MODEL", "Sonnet 槽位自定义模型"),
                ("ANTHROPIC_DEFAULT_HAIKU_MODEL", "Haiku 槽位自定义模型"),
            ] {
                if let Some(m) = merged_env.get(env_key) {
                    push_model(m, None, hint, Some("自定义"));
                }
            }
            push_model("opus", Some("Claude Opus (Alias)"), "最新旗舰 Opus（随账号自动解析）", None);
            push_model("sonnet", Some("Claude Sonnet (Alias)"), "最新均衡 Sonnet（随账号自动解析）", None);
            push_model("haiku", Some("Claude Haiku (Alias)"), "最新极速 Haiku（随账号自动解析）", None);
            push_model("default", Some("Default (自动)"), "跟随 Claude Code 账号默认模型", None);
        }
    }

    if default_model.is_empty() {
        default_model = models.first().map(|m| m.id.clone()).unwrap_or_default();
    }

    let source_note = if !connected {
        "未检测到本机 Claude Code CLI 或配置目录".to_string()
    } else {
        "已读取 settings.json · 修改将实时写回 Claude Code 配置".to_string()
    };

    HarnessComposerOptions {
        harness: "claude_code".to_string(),
        models,
        efforts: vec![
            HarnessOptionItem { id: "low".into(), label: "Low".into(), desc: "快速响应".into() },
            HarnessOptionItem { id: "medium".into(), label: "Medium".into(), desc: "常规推理".into() },
            HarnessOptionItem { id: "high".into(), label: "High".into(), desc: "深度推理".into() },
            HarnessOptionItem { id: "xhigh".into(), label: "XHigh".into(), desc: "超高深度推理".into() },
            HarnessOptionItem { id: "max".into(), label: "Max".into(), desc: "最大思考深度".into() },
        ],
        modes: vec![
            HarnessOptionItem { id: "auto".into(), label: "Auto".into(), desc: "--permission-mode auto · 智能自动执行并拦截高危".into() },
            HarnessOptionItem { id: "acceptEdits".into(), label: "Accept Edits".into(), desc: "--permission-mode acceptEdits · 自动写入文件".into() },
            HarnessOptionItem { id: "plan".into(), label: "Plan".into(), desc: "--permission-mode plan · 只读分析与规划".into() },
            HarnessOptionItem { id: "default".into(), label: "Default".into(), desc: "--permission-mode default · 默认询问确认".into() },
            HarnessOptionItem { id: "manual".into(), label: "Manual".into(), desc: "--permission-mode manual · 每步手动审批".into() },
            HarnessOptionItem { id: "dontAsk".into(), label: "Don't Ask".into(), desc: "--permission-mode dontAsk · 仅允许预授权工具".into() },
            HarnessOptionItem { id: "bypassPermissions".into(), label: "Bypass All".into(), desc: "--permission-mode bypassPermissions · 跳过全部权限检查".into() },
        ],
        plugins: Vec::new(),
        actions: vec![
            HarnessOptionItem { id: "/plan".into(), label: "/plan".into(), desc: "切换到只读规划模式".into() },
            HarnessOptionItem { id: "/compact".into(), label: "/compact".into(), desc: "立即压缩当前会话上下文".into() },
            HarnessOptionItem { id: "/review".into(), label: "/review".into(), desc: "审查当前代码变更".into() },
            HarnessOptionItem { id: "/cost".into(), label: "/cost".into(), desc: "查看当前会话真实 Token 用量".into() },
            HarnessOptionItem { id: "/clear".into(), label: "/clear".into(), desc: "清空会话并开启新对话".into() },
        ],
        default_model,
        default_effort,
        default_mode,
        model_meta,
        connected,
        source_note,
    }
}

/// Safely merge `model`, `effortLevel`, and `permissions.defaultMode` into a Claude `settings.json`
/// JSON object while preserving ALL existing unknown keys (`env`, `hooks`, `mcpServers`, `allow`, `deny`).
pub(crate) fn merge_claude_settings_json(
    existing_raw: Option<&str>,
    model: Option<&str>,
    effort: Option<&str>,
    mode: Option<&str>,
) -> Result<String, String> {
    let mut root: serde_json::Value = match existing_raw.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => serde_json::from_str(raw)
            .map_err(|e| format!("现有 Claude settings.json 格式损坏，已中止写回以防覆盖: {e}"))?,
        None => serde_json::json!({}),
    };
    let Some(obj) = root.as_object_mut() else {
        return Err("Claude settings.json 根节点不是 JSON 对象".to_string());
    };
    if let Some(m) = model.map(str::trim).filter(|s| !s.is_empty()) {
        obj.insert("model".to_string(), serde_json::Value::String(m.to_string()));
    }
    if let Some(e) = effort.map(str::trim).filter(|s| !s.is_empty()) {
        obj.insert(
            "effortLevel".to_string(),
            serde_json::Value::String(e.to_ascii_lowercase()),
        );
    }
    if let Some(p) = mode.map(str::trim).filter(|s| !s.is_empty()) {
        let perms = obj
            .entry("permissions".to_string())
            .or_insert_with(|| serde_json::json!({}));
        if let Some(p_obj) = perms.as_object_mut() {
            p_obj.insert(
                "defaultMode".to_string(),
                serde_json::Value::String(p.to_string()),
            );
        }
    }
    serde_json::to_string_pretty(&root).map_err(|e| format!("序列化 settings.json 失败: {e}"))
}

/// Atomically persist Claude Code preferences into local `~/.claude/settings.json`.
pub fn sync_claude_code_prefs(
    model: Option<&str>,
    effort: Option<&str>,
    mode: Option<&str>,
) -> Result<String, String> {
    if model.is_none() && effort.is_none() && mode.is_none() {
        return Ok("无需同步".to_string());
    }
    let claude_dir = resolve_claude_home().ok_or_else(|| "无法定位 Claude Code 配置目录".to_string())?;
    fs::create_dir_all(&claude_dir).map_err(|e| format!("创建 Claude 配置目录失败: {e}"))?;
    let settings_path = claude_dir.join("settings.json");
    let existing = fs::read_to_string(&settings_path).ok();
    let updated = merge_claude_settings_json(existing.as_deref(), model, effort, mode)?;
    let tmp_path = claude_dir.join("settings.json.atp.tmp");
    fs::write(&tmp_path, updated).map_err(|e| format!("写入临时配置文件失败: {e}"))?;
    fs::rename(&tmp_path, &settings_path).map_err(|e| format!("原子替换 settings.json 失败: {e}"))?;
    Ok("已实时同步至 Claude Code settings.json".to_string())
}

pub(crate) fn antigravity_standard_efforts() -> Vec<HarnessOptionItem> {
    vec![
        HarnessOptionItem { id: "low".into(), label: "Low".into(), desc: "Fast low-latency".into() },
        HarnessOptionItem { id: "medium".into(), label: "Medium".into(), desc: "Balanced reasoning".into() },
        HarnessOptionItem { id: "high".into(), label: "High".into(), desc: "Deep complex reasoning".into() },
        HarnessOptionItem { id: "xhigh".into(), label: "XHigh".into(), desc: "Extended thinking budget".into() },
    ]
}

pub(crate) fn antigravity_standard_modes() -> Vec<HarnessOptionItem> {
    vec![
        HarnessOptionItem {
            id: "turbo".into(),
            label: "极速 (Turbo)".into(),
            desc: "无限制运行所有命令".into(),
        },
        HarnessOptionItem {
            id: "auto".into(),
            label: "自动 (Auto)".into(),
            desc: "自动决定是否运行命令".into(),
        },
        HarnessOptionItem {
            id: "request-review".into(),
            label: "请求审查".into(),
            desc: "在沙盒中运行命令，执行敏感操作前先询问".into(),
        },
    ]
}

fn merge_antigravity_modes(acp_modes: &[HarnessOptionItem]) -> Vec<HarnessOptionItem> {
    // Antigravity 2.39+ desktop conversations expose exactly 3 real permission presets
    // (Turbo / Auto / Request Review). Never append legacy ACP modes like `plan` or
    // `accept-edits`, which do not exist in `AgentPermissionPreset`.
    let mut out = antigravity_standard_modes();
    for am in acp_modes {
        if let Some(existing) = out.iter_mut().find(|m| m.id == am.id) {
            if !am.desc.trim().is_empty() {
                existing.desc = am.desc.clone();
            }
        }
    }
    out
}

pub(crate) fn read_antigravity_cli_defaults() -> (Option<String>, Option<String>, Option<String>) {
    let Some(gd) = resolve_antigravity_gemini_dir() else {
        return (None, None, None);
    };
    let path = gd.join("antigravity-cli").join("settings.json");
    let Ok(raw) = fs::read_to_string(&path) else {
        return (None, None, None);
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return (None, None, None);
    };
    let raw_model = v
        .get("model")
        .and_then(|s| s.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let (parsed_model, parsed_eff) = raw_model
        .map(super::parse_antigravity_model_and_effort)
        .unwrap_or((None, None));
    let effort = v
        .get("reasoningEffort")
        .or_else(|| v.get("effort"))
        .and_then(|s| s.as_str())
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .or(parsed_eff);
    let mode = v
        .get("approvalMode")
        .or_else(|| v.get("mode"))
        .and_then(|s| s.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| match s.to_ascii_lowercase().as_str() {
            "turbo" => "turbo".to_string(),
            "auto" | "accept-edits" | "acceptedits" => "auto".to_string(),
            "request-review" | "request_review" | "review" | "plan" | "default" | "manual"
            | "ask" => "request-review".to_string(),
            other => other.to_string(),
        });
    (parsed_model, effort, mode)
}

/// Atomically persist Antigravity CLI defaults into `{gemini_dir}/antigravity-cli/settings.json`
/// and mark local writeback timestamp so `antigravity_watch` suppresses self-triggered echoes.
pub fn sync_antigravity_prefs(
    session_id: Option<&str>,
    model: Option<&str>,
    effort: Option<&str>,
    mode: Option<&str>,
) -> Result<String, String> {
    let Some(gemini_dir) = resolve_antigravity_gemini_dir() else {
        return Ok("发消息时生效（未定位到 .gemini 目录）".to_string());
    };
    let cli_dir = gemini_dir.join("antigravity-cli");
    if !cli_dir.is_dir() && !gemini_dir.is_dir() {
        return Ok("发消息时通过 agy acp 实时下发".to_string());
    }
    let _ = fs::create_dir_all(&cli_dir);
    let settings_path = cli_dir.join("settings.json");
    let mut root: serde_json::Value = fs::read_to_string(&settings_path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| serde_json::json!({}));

    let eff_clean = effort
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase());
    let existing_model = root
        .get("model")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let base_model_opt = model
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .or(existing_model);

    if let Some(obj) = root.as_object_mut() {
        if let Some(m) = base_model_opt.as_deref() {
            let resolved = super::resolve_antigravity_model_for_effort(m, eff_clean.as_deref());
            if !resolved.is_empty() {
                obj.insert("model".to_string(), serde_json::Value::String(resolved));
            }
        }
        if let Some(ref e) = eff_clean {
            obj.insert(
                "reasoningEffort".to_string(),
                serde_json::Value::String(e.clone()),
            );
        }
        if let Some(p) = mode.map(str::trim).filter(|s| !s.is_empty()) {
            obj.insert(
                "approvalMode".to_string(),
                serde_json::Value::String(p.to_string()),
            );
        }
    }

    if let Ok(text) = serde_json::to_string_pretty(&root) {
        let tmp = cli_dir.join("settings.json.atp.tmp");
        super::mark_antigravity_writeback_now();
        if fs::write(&tmp, text).is_ok() {
            let _ = fs::rename(&tmp, &settings_path);
        }
    }

    let sid = session_id.map(str::trim).unwrap_or("");
    let is_cli = sid.is_empty() || sid == "__new__" || super::is_antigravity_cli_conversation(sid);
    let bridge_enabled = crate::config::AppConfig::load_or_create().antigravity_bridge_enabled;
    if bridge_enabled {
        let sidecar_req = crate::harness_sync::AntigravitySidecarRequest {
            action: "sync_conversation_settings".to_string(),
            conversation_id: (!is_cli).then(|| sid.to_string()),
            model: base_model_opt.clone(),
            effort: eff_clean.clone(),
            permission_mode: mode.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
            ..Default::default()
        };
        if let Ok(resp) = crate::harness_sync::call_antigravity_sidecar_fast(&sidecar_req) {
            let jetbox_ok = resp
                .data
                .as_ref()
                .and_then(|d| d.get("jetboxApplied"))
                .and_then(|b| b.as_bool())
                .unwrap_or(false);
            let ann_ok = resp
                .data
                .as_ref()
                .and_then(|d| d.get("annotationsApplied"))
                .and_then(|b| b.as_bool())
                .unwrap_or(false);
            if resp.ok && (jetbox_ok || ann_ok) && !is_cli {
                return Ok("已通过 Antigravity Sidecar 双向同步对话参数（模型/等级/授权）".to_string());
            }
        }
    }
    if is_cli {
        Ok("已同步至 Antigravity（新建对话 / CLI 实时生效）".to_string())
    } else {
        Ok("已同步 Antigravity 全局配置（新建对话立即生效；已有桌面对话以主窗口为准）".to_string())
    }
}

/// Probe local Antigravity options (`agy acp` 5-min cached + local `antigravity-cli/settings.json`).
/// Uses unified canonical base family model IDs (`gemini-4-neon`, `claude-opus-5-5`, etc.)
/// matching `agy acp configOptions` and `parse_antigravity_model_and_effort`.
pub fn load_antigravity_options_local() -> HarnessComposerOptions {
    let local_exe = super::resolve_agy_exe();
    let default_actions = vec![
        HarnessOptionItem { id: "/plan".into(), label: "/plan".into(), desc: "先制定分步执行计划".into() },
        HarnessOptionItem { id: "/goal".into(), label: "/goal".into(), desc: "开启长周期目标模式".into() },
        HarnessOptionItem { id: "/browser".into(), label: "/browser".into(), desc: "使用内置浏览器查验网页".into() },
        HarnessOptionItem { id: "/compact".into(), label: "/compact".into(), desc: "压缩上下文释放窗口".into() },
        HarnessOptionItem { id: "/boost".into(), label: "/boost".into(), desc: "深度多视角思考与验证".into() },
    ];
    let default_efforts = antigravity_standard_efforts();
    let default_modes = antigravity_standard_modes();

    let gemini_dir = resolve_antigravity_gemini_dir();
    let (desk_model, desk_effort) = super::transcript::read_antigravity_desktop_selected_model();
    let (cli_model, cli_effort, cfg_mode) = read_antigravity_cli_defaults();
    if crate::config::AppConfig::load_or_create().antigravity_bridge_enabled {
        if let Some(live_opts) = super::antigravity_bridge::fetch_live_antigravity_options_via_sidecar() {
            return live_opts;
        }
    }
    let (cfg_model, cfg_effort) = if desk_model.is_some() {
        (desk_model, desk_effort)
    } else {
        (cli_model, cli_effort)
    };

    let build_builtin_models_and_meta = || {
        let models = vec![
            HarnessOptionItem { id: "gemini-4-neon".into(), label: "Gemini 4 Neon".into(), desc: "Google Gemini".into() },
            HarnessOptionItem { id: "gemini-4-carbon".into(), label: "Gemini 4 Carbon".into(), desc: "Google Gemini".into() },
            HarnessOptionItem { id: "gemini-4-hydrogen".into(), label: "Gemini 4 Hydrogen".into(), desc: "Google Gemini".into() },
            HarnessOptionItem { id: "gemini-pro-orchestrator-neon".into(), label: "Orchestrator (Neon)".into(), desc: "Google Gemini".into() },
            HarnessOptionItem { id: "gemini-pro-orchestrator".into(), label: "Orchestrator (Carbon)".into(), desc: "Google Gemini".into() },
            HarnessOptionItem { id: "gemini-pro-orchestrator-argon".into(), label: "Orchestrator (Argon)".into(), desc: "Google Gemini".into() },
            HarnessOptionItem { id: "claude-opus-5-5".into(), label: "Claude Opus 5.5".into(), desc: "Claude on Antigravity".into() },
            HarnessOptionItem { id: "claude-sonnet-5-5".into(), label: "Claude Sonnet 5.5".into(), desc: "Claude on Antigravity".into() },
        ];
        let mut model_meta = HashMap::new();
        for m in &models {
            let (pid, pname) = if m.id.starts_with("claude-") {
                ("anthropic", "Claude on Antigravity")
            } else {
                ("google", "Google Gemini")
            };
            let efforts = if m.id.starts_with("gemini-pro-orchestrator") {
                Vec::new()
            } else if matches!(m.id.as_str(), "gemini-4-neon" | "gemini-4-hydrogen") {
                vec!["low".into(), "medium".into(), "high".into(), "xhigh".into()]
            } else {
                vec!["low".into(), "medium".into(), "high".into()]
            };
            let def_eff = if efforts.is_empty() {
                None
            } else if m.id.starts_with("gemini-4-carbon") || m.id.starts_with("claude-") {
                Some("medium".to_string())
            } else {
                Some("high".to_string())
            };
            model_meta.insert(
                m.id.clone(),
                HarnessModelMeta {
                    provider_id: Some(pid.to_string()),
                    provider_name: Some(pname.to_string()),
                    efforts,
                    default_effort: def_eff,
                    badge: None,
                },
            );
        }
        (models, model_meta)
    };

    if let Some(ref exe) = local_exe {
        let cmd = build_local_command(exe, &["acp".to_string()]);
        let cwd = super::ensure_default_workspace_dir()
            .to_string_lossy()
            .to_string();
        if let Some(mut probed) = crate::acp::probe_acp_options_via_command(
            &format!("agy:local:{}", exe.to_string_lossy()),
            "antigravity",
            cmd,
            &cwd,
            4500,
        ) {
            if probed.efforts.is_empty() {
                probed.efforts = default_efforts;
            }
            probed.modes = merge_antigravity_modes(&probed.modes);
            if probed.models.is_empty() {
                let (fallback_models, fallback_meta) = build_builtin_models_and_meta();
                probed.models = fallback_models;
                for (k, v) in fallback_meta {
                    probed.model_meta.entry(k).or_insert(v);
                }
            } else {
                for m in &probed.models {
                    let (pid, pname) = if m.id.starts_with("claude-") {
                        ("anthropic", "Claude on Antigravity")
                    } else if m.id.starts_with("gpt-") {
                        ("oss", "Open Source")
                    } else {
                        ("google", "Google Gemini")
                    };
                    probed
                        .model_meta
                        .entry(m.id.clone())
                        .and_modify(|meta| {
                            if meta.provider_id.is_none() {
                                meta.provider_id = Some(pid.to_string());
                            }
                            if meta.provider_name.is_none() {
                                meta.provider_name = Some(pname.to_string());
                            }
                        })
                        .or_insert_with(|| HarnessModelMeta {
                            provider_id: Some(pid.to_string()),
                            provider_name: Some(pname.to_string()),
                            efforts: if m.id.starts_with("gemini-pro-orchestrator") {
                                Vec::new()
                            } else {
                                probed.efforts.iter().map(|e| e.id.clone()).collect()
                            },
                            default_effort: if m.id.starts_with("gemini-pro-orchestrator") {
                                None
                            } else {
                                Some(probed.default_effort.clone())
                                    .filter(|s| !s.is_empty())
                            },
                            badge: None,
                        });
                }
            }
            probed.actions = default_actions;
            if let Some(ref cm) = cfg_model {
                if probed.models.iter().any(|m| m.id == *cm) {
                    probed.default_model = cm.clone();
                }
            }
            if probed.default_model.is_empty() {
                probed.default_model = probed
                    .models
                    .first()
                    .map(|m| m.id.clone())
                    .unwrap_or_else(|| "gemini-4-neon".to_string());
            }
            if let Some(ref ce) = cfg_effort {
                if probed.efforts.iter().any(|e| e.id == *ce) {
                    probed.default_effort = ce.clone();
                }
            }
            if probed.default_effort.is_empty() {
                probed.default_effort = "high".to_string();
            }
            if let Some(ref cmo) = cfg_mode {
                if probed.modes.iter().any(|m| m.id == *cmo) {
                    probed.default_mode = cmo.clone();
                }
            }
            if probed.default_mode.is_empty() {
                probed.default_mode = "turbo".to_string();
            }
            probed.source_note =
                "已连接本机 Antigravity · 工作区/对话双向（已有对话参数桌面只读）".to_string();
            return probed;
        }
    }

    let has_local_install = local_exe.is_some()
        || super::resolve_antigravity_desktop_exe().is_some()
        || gemini_dir
            .as_ref()
            .is_some_and(|d| d.join("antigravity").is_dir());

    if !has_local_install {
        return HarnessComposerOptions {
            harness: "antigravity".to_string(),
            models: Vec::new(),
            efforts: default_efforts,
            modes: default_modes,
            plugins: Vec::new(),
            actions: default_actions,
            default_model: String::new(),
            default_effort: "high".to_string(),
            default_mode: "turbo".to_string(),
            model_meta: HashMap::new(),
            connected: false,
            source_note: "未检测到本机 Antigravity 安装".to_string(),
        };
    }

    let (models, model_meta) = build_builtin_models_and_meta();
    let default_model = cfg_model
        .filter(|cm| models.iter().any(|m| m.id == *cm))
        .unwrap_or_else(|| "gemini-4-neon".to_string());
    let default_effort = cfg_effort.unwrap_or_else(|| "high".to_string());
    let default_mode = cfg_mode.unwrap_or_else(|| "turbo".to_string());

    HarnessComposerOptions {
        harness: "antigravity".to_string(),
        models,
        efforts: default_efforts,
        modes: default_modes,
        plugins: Vec::new(),
        actions: default_actions,
        default_model,
        default_effort,
        default_mode,
        model_meta,
        connected: true,
        source_note: "已检测本机 Antigravity · 工作区/对话双向（已有对话参数桌面只读）"
            .to_string(),
    }
}

/// Merge user-registered custom workspaces from `AppConfig.custom_workspaces[harness]`
/// into any catalog so `+ 添加工作区` persists and always shows in Column 2.
pub fn merge_custom_workspaces(
    harness_key: &str,
    mut catalog: ExternalHarnessCatalog,
) -> ExternalHarnessCatalog {
    let cfg = crate::config::AppConfig::load_or_create();
    let norm_key = normalize_workspace_key(harness_key);
    let Some(extra) = cfg.custom_workspaces.get(&norm_key) else {
        return catalog;
    };
    let existing: HashSet<String> = catalog
        .groups
        .iter()
        .map(|g| g.path.trim().replace('\\', "/").to_ascii_lowercase())
        .collect();
    for raw_path in extra {
        let p = super::clean_windows_path(raw_path);
        if p.is_empty() {
            continue;
        }
        let key = p.replace('\\', "/").to_ascii_lowercase();
        if !existing.contains(&key) {
            catalog.groups.push(ExternalWorkspaceGroup {
                workspace_id: p.clone(),
                label: basename_of_path(&p),
                path: p,
                convs: Vec::new(),
            });
        }
    }
    catalog
}

/// Read Codex config values directly from a resolved `codex_dir` (`$CODEX_HOME` or `~/.codex`).
pub(crate) fn read_codex_config_values_in_dir(codex_dir: &Path) -> super::CodexConfigValues {
    let cfg = codex_dir.join("config.toml");
    let Ok(text) = fs::read_to_string(cfg) else {
        return super::CodexConfigValues::default();
    };
    parse_codex_config_toml_top_level(&text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_claude_settings_preserving_unknown_fields() {
        let existing = r#"{
            "env": { "ANTHROPIC_BASE_URL": "https://relay.example.com" },
            "hooks": { "Stop": [{ "command": "echo hi" }] },
            "permissions": { "allow": ["Read(*)"], "defaultMode": "plan" }
        }"#;
        let out = merge_claude_settings_json(
            Some(existing),
            Some("claude-sonnet-4-6"),
            Some("xhigh"),
            Some("acceptEdits"),
        )
        .expect("merge must succeed");
        let parsed: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(parsed["model"], "claude-sonnet-4-6");
        assert_eq!(parsed["effortLevel"], "xhigh");
        assert_eq!(parsed["permissions"]["defaultMode"], "acceptEdits");
        assert_eq!(parsed["permissions"]["allow"][0], "Read(*)");
        assert_eq!(parsed["env"]["ANTHROPIC_BASE_URL"], "https://relay.example.com");
        assert!(parsed["hooks"]["Stop"].is_array());
    }

    #[test]
    fn parses_claude_custom_gateway_and_available_models() {
        let doc = serde_json::json!({
            "model": "deepseek-chat",
            "effortLevel": "medium",
            "availableModels": ["deepseek-chat", "deepseek-reasoner"],
            "permissions": { "defaultMode": "acceptEdits" },
            "env": { "ANTHROPIC_BASE_URL": "https://api.deepseek.com/anthropic" }
        });
        let opts = build_claude_options_from_docs(&[doc], &HashMap::new(), true);
        assert!(opts.connected);
        assert_eq!(opts.models.len(), 2);
        assert_eq!(opts.default_model, "deepseek-chat");
        assert_eq!(opts.default_effort, "medium");
        assert_eq!(opts.default_mode, "acceptEdits");
        let meta = opts.model_meta.get("deepseek-chat").unwrap();
        assert_eq!(meta.provider_name.as_deref(), Some("自定义网关 (api.deepseek.com)"));
    }

    #[test]
    fn parses_codex_multi_provider_toml_and_app_server_models() {
        let toml = r#"
model = "o4-mini"
model_provider = "my_relay"
[model_providers.my_relay]
name = "My Relay Gateway"
base_url = "https://relay.dev/v1"
"#;
        let (active, map) = parse_codex_providers_from_toml(toml);
        assert_eq!(active.as_deref(), Some("my_relay"));
        assert_eq!(map.get("my_relay").map(String::as_str), Some("My Relay Gateway"));

        let models_res = serde_json::json!({
            "data": [{
                "id": "gpt-5.3-codex",
                "displayName": "GPT-5.3 Codex",
                "supportedReasoningEfforts": [
                    { "reasoningEffort": "low" },
                    { "reasoningEffort": "high" }
                ],
                "defaultReasoningEffort": "high"
            }]
        });
        let cfg_res = serde_json::json!({
            "config": {
                "model": "gpt-5.3-codex",
                "model_reasoning_effort": "high",
                "model_provider": "openai",
                "sandbox_mode": "danger-full-access"
            }
        });
        let opts = parse_codex_app_server_options(Some(&models_res), Some(&cfg_res));
        assert!(opts.connected);
        assert_eq!(opts.models.len(), 1);
        assert_eq!(opts.models[0].id, "gpt-5.3-codex");
        let meta = opts.model_meta.get("gpt-5.3-codex").unwrap();
        assert_eq!(meta.provider_name.as_deref(), Some("OpenAI"));
        assert_eq!(meta.efforts, vec!["low", "high"]);
    }

    #[test]
    fn antigravity_standard_modes_always_include_turbo_and_acp_modes() {
        let acp_modes = vec![
            HarnessOptionItem { id: "default".into(), label: "Default".into(), desc: "ACP default".into() },
            HarnessOptionItem { id: "accept-edits".into(), label: "Accept edits".into(), desc: "ACP accept".into() },
            HarnessOptionItem { id: "auto".into(), label: "Auto".into(), desc: "ACP auto".into() },
            HarnessOptionItem { id: "plan".into(), label: "Plan".into(), desc: "ACP plan".into() },
        ];
        let merged = merge_antigravity_modes(&acp_modes);
        let ids: Vec<&str> = merged.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, vec!["turbo", "auto", "request-review"]);
        assert_eq!(merged[1].desc, "ACP auto");
    }
}
