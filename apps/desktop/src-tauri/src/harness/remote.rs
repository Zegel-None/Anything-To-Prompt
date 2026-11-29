use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

use crate::config::HarnessConnectionProfile;

use super::{
    basename_of_path, env, format_claude_model_label, format_codex_model_display,
    parse_claude_code_transcript_lines, parse_codex_config_toml_top_level, sanitize_title,
    ExternalChatMessage, ExternalConversation, ExternalHarnessCatalog, ExternalWorkspaceGroup,
    HarnessComposerOptions, HarnessModelMeta, HarnessOptionItem,
};

static CODEX_PROBE_CACHE: OnceLock<Mutex<HashMap<String, (Instant, HarnessComposerOptions)>>> =
    OnceLock::new();

pub fn clear_remote_probe_caches() {
    if let Ok(mut g) = CODEX_PROBE_CACHE
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
    {
        g.clear();
    }
    crate::acp::clear_acp_caps_cache();
    super::dsh_api::clear_dsh_auth_cache();
}

pub(crate) fn profile_mode_badge(profile: &HarnessConnectionProfile) -> Option<String> {
    match profile.effective_mode() {
        "docker" => {
            let c = profile.docker_container.as_deref().unwrap_or("").trim();
            if c.is_empty() {
                Some("Docker（未指定容器）".to_string())
            } else {
                Some(format!("Docker · {c}"))
            }
        }
        "wsl" => {
            let d = profile.wsl_distro.as_deref().unwrap_or("").trim();
            if d.is_empty() {
                Some("WSL · 默认发行版".to_string())
            } else {
                Some(format!("WSL · {d}"))
            }
        }
        "ssh" => {
            let h = profile.ssh_host.as_deref().unwrap_or("").trim();
            if h.is_empty() {
                Some("SSH（未填主机）".to_string())
            } else {
                Some(format!("SSH · {h}"))
            }
        }
        "remote_http" => {
            let ep = profile.endpoint_url.as_deref().unwrap_or("").trim();
            if ep.is_empty() {
                Some("HTTP（未填地址）".to_string())
            } else {
                let host = url::Url::parse(ep)
                    .ok()
                    .and_then(|u| u.host_str().map(|s| s.to_string()))
                    .unwrap_or_else(|| ep.to_string());
                Some(format!("HTTP · {host}"))
            }
        }
        "local" => profile
            .config_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|dir| format!("自定义目录 · {}", basename_of_path(dir))),
        _ => None,
    }
}

pub(crate) fn is_profile_remotely_configured(profile: &HarnessConnectionProfile) -> bool {
    match profile.effective_mode() {
        "docker" => profile
            .docker_container
            .as_deref()
            .map(str::trim)
            .is_some_and(|s| !s.is_empty()),
        "wsl" => true,
        "ssh" => profile
            .ssh_host
            .as_deref()
            .map(str::trim)
            .is_some_and(|s| !s.is_empty()),
        "remote_http" => profile
            .endpoint_url
            .as_deref()
            .map(str::trim)
            .is_some_and(|s| !s.is_empty()),
        _ => false,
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

/// Probe Codex via `codex app-server` JSON-RPC 2.0 (`initialize` + `model/list` + `config/read`).
/// Works seamlessly across local custom `CODEX_HOME`, Docker (`docker exec -i`), WSL, and SSH VPS!
pub fn probe_codex_options_via_app_server(
    profile: &HarnessConnectionProfile,
    local_exe: Option<&str>,
) -> Option<HarnessComposerOptions> {
    let cache_key = format!(
        "{}|{:?}|{:?}|{:?}|{:?}",
        profile.effective_mode(),
        profile.docker_container,
        profile.wsl_distro,
        profile.ssh_host,
        profile.config_dir
    );
    if let Ok(cache) = CODEX_PROBE_CACHE
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
    {
        if let Some((ts, opts)) = cache.get(&cache_key) {
            if ts.elapsed() < Duration::from_secs(180) {
                return Some(opts.clone());
            }
        }
    }

    let (program, args, local_cwd, env_overrides) = env::build_transport_command(
        "codex",
        profile,
        local_exe.unwrap_or(""),
        "codex",
        &["app-server".to_string()],
        None,
    )
    .ok()?;

    let mut cmd = Command::new(&program);
    cmd.args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(dir) = local_cwd {
        cmd.current_dir(dir);
    }
    for (k, v) in env_overrides {
        cmd.env(k, v);
    }
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW.0);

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

    let opts = parse_codex_app_server_options(
        models_val.as_ref(),
        config_val.as_ref(),
        profile_mode_badge(profile).as_deref(),
    );
    if let Ok(mut cache) = CODEX_PROBE_CACHE
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
    {
        cache.insert(cache_key, (Instant::now(), opts.clone()));
    }
    Some(opts)
}

pub(crate) fn parse_codex_app_server_options(
    models_res: Option<&serde_json::Value>,
    config_res: Option<&serde_json::Value>,
    mode_badge: Option<&str>,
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

    let source_note = match mode_badge {
        Some(b) => format!("Codex app-server 实时探测 ({b}) · 支持双向写回"),
        None => "Codex app-server 实时探测 · 支持双向写回".to_string(),
    };

    HarnessComposerOptions {
        harness: "codex".to_string(),
        models,
        efforts: codex_standard_efforts(),
        modes: codex_standard_modes(),
        plugins: Vec::new(),
        actions: vec![
            HarnessOptionItem {
                id: "/plan".into(),
                label: "计划模式".into(),
                desc: "开启只读计划模式".into(),
            },
            HarnessOptionItem {
                id: "/goal".into(),
                label: "目标".into(),
                desc: "设置要持续追求的目标".into(),
            },
        ],
        default_model,
        default_effort,
        default_mode,
        model_meta,
        connected: true,
        source_note,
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

/// Probe remote Codex threads via `codex app-server` (`thread/list`) for Docker/WSL/SSH.
pub fn load_codex_remote_catalog(profile: &HarnessConnectionProfile) -> ExternalHarnessCatalog {
    let badge = profile_mode_badge(profile).unwrap_or_else(|| "远程 Codex".to_string());
    let Ok((program, args, local_cwd, env_overrides)) = env::build_transport_command(
        "codex",
        profile,
        "",
        "codex",
        &["app-server".to_string()],
        None,
    ) else {
        return ExternalHarnessCatalog {
            harness: "codex".to_string(),
            available: false,
            exe_path: Some(badge),
            groups: Vec::new(),
            error: Some("Codex 远程连接参数未完整配置".to_string()),
        };
    };

    let mut cmd = Command::new(&program);
    cmd.args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(dir) = local_cwd {
        cmd.current_dir(dir);
    }
    for (k, v) in env_overrides {
        cmd.env(k, v);
    }
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW.0);

    let Ok(mut child) = cmd.spawn() else {
        return ExternalHarnessCatalog {
            harness: "codex".to_string(),
            available: false,
            exe_path: Some(badge),
            groups: Vec::new(),
            error: Some(format!("无法启动远程 Codex app-server ({program})")),
        };
    };

    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        return ExternalHarnessCatalog {
            harness: "codex".to_string(),
            available: false,
            exe_path: Some(badge),
            groups: Vec::new(),
            error: Some("远程 Codex 管道初始化失败".to_string()),
        };
    };

    let send_line = |stdin: &mut std::process::ChildStdin, v: &serde_json::Value| -> bool {
        if let Ok(s) = serde_json::to_string(v) {
            writeln!(stdin, "{s}").is_ok() && stdin.flush().is_ok()
        } else {
            false
        }
    };

    let _ = send_line(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "clientInfo": { "name": "anything-to-prompt", "version": env!("CARGO_PKG_VERSION") },
                "capabilities": { "experimentalApi": true }
            }
        }),
    );

    let (tx, rx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });

    let mut threads_res: Option<serde_json::Value> = None;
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
                    &serde_json::json!({ "jsonrpc": "2.0", "id": 2, "method": "thread/list", "params": { "limit": 80 } }),
                );
            }
            Some(2) => {
                threads_res = v.get("result").cloned();
                break;
            }
            _ => {}
        }
    }

    drop(stdin);
    let _ = child.kill();
    let _ = child.wait();

    if !got_init {
        return ExternalHarnessCatalog {
            harness: "codex".to_string(),
            available: false,
            exe_path: Some(badge),
            groups: Vec::new(),
            error: Some("远程 Codex app-server 握手超时，请检查容器/SSH 内是否已安装 codex".to_string()),
        };
    }

    let mut by_cwd: BTreeMap<String, Vec<ExternalConversation>> = BTreeMap::new();
    if let Some(arr) = threads_res
        .as_ref()
        .and_then(|r| r.get("data").or_else(|| r.get("threads")).or_else(|| r.get("items")))
        .and_then(|v| v.as_array())
    {
        for item in arr {
            let id = item
                .get("id")
                .or_else(|| item.get("threadId"))
                .and_then(|s| s.as_str())
                .unwrap_or("")
                .trim();
            if id.is_empty() {
                continue;
            }
            let title = item
                .get("title")
                .or_else(|| item.get("preview"))
                .and_then(|s| s.as_str())
                .unwrap_or("Codex 对话");
            let cwd = item
                .get("cwd")
                .and_then(|s| s.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let updated_raw = item
                .get("updatedAt")
                .or_else(|| item.get("updated_at"))
                .and_then(|n| n.as_i64())
                .unwrap_or(0);
            let updated_at = if updated_raw > 0 && updated_raw < 10_000_000_000 {
                updated_raw * 1000
            } else {
                updated_raw
            };
            let key = if cwd.is_empty() {
                profile
                    .container_workdir
                    .clone()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| "~".to_string())
            } else {
                cwd.clone()
            };
            by_cwd.entry(key).or_default().push(ExternalConversation {
                id: id.to_string(),
                title: sanitize_title(title, "Codex 对话"),
                updated_at,
                source: "remote".to_string(),
                cwd,
                rollout_path: None,
            });
        }
    }

    let mut groups: Vec<ExternalWorkspaceGroup> = by_cwd
        .into_iter()
        .map(|(path, mut convs)| {
            convs.sort_by_key(|c| std::cmp::Reverse(c.updated_at));
            ExternalWorkspaceGroup {
                workspace_id: path.clone(),
                label: basename_of_path(&path),
                path,
                convs,
            }
        })
        .collect();
    groups.sort_by_key(|g| std::cmp::Reverse(g.convs.first().map(|c| c.updated_at).unwrap_or(0)));

    ExternalHarnessCatalog {
        harness: "codex".to_string(),
        available: true,
        exe_path: Some(badge),
        groups,
        error: None,
    }
}

/// Inspect Claude Code settings from local dir OR remote Docker/WSL/SSH target,
/// dynamically extracting `availableModels`, `model`, `effortLevel`, `permissions.defaultMode`,
/// and custom `env.ANTHROPIC_*` provider settings.
pub fn load_claude_code_options_dynamic(profile: &HarnessConnectionProfile) -> HarnessComposerOptions {
    let mode = profile.effective_mode();
    let is_remote = matches!(mode, "docker" | "wsl" | "ssh");
    let local_dir = env::resolve_claude_home(Some(profile));
    let has_local_dir = local_dir.as_ref().is_some_and(|d| d.is_dir());
    let local_exe = profile
        .binary_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_file())
        .or_else(super::resolve_claude_exe);

    let mut settings_docs: Vec<serde_json::Value> = Vec::new();
    let mut env_map: HashMap<String, String> = HashMap::new();
    let mut remote_ok = false;

    if is_remote && !has_local_dir {
        let cfg_hint = profile.config_dir.as_deref().unwrap_or("").trim();
        let dir_expr = if cfg_hint.is_empty() {
            r#"${CLAUDE_CONFIG_DIR:-$HOME/.claude}"#.to_string()
        } else {
            env::posix_shell_quote(cfg_hint)
        };
        let script = format!(
            r#"D={dir_expr}; echo "===ATPMARK_OK==="; for f in settings.local.json settings.json; do if [ -f "$D/$f" ]; then echo "===ATPMARK_FILE:$f==="; cat "$D/$f"; echo ""; fi; done; echo "===ATPMARK_ENV==="; env | grep -E '^(ANTHROPIC_|CLAUDE_)' || true"#
        );
        if let Some(raw) = env::run_remote_shell_snippet(profile, &script, 5500) {
            if raw.contains("===ATPMARK_OK===") {
                remote_ok = true;
            }
            let (docs, r_env) = parse_remote_claude_probe_output(&raw);
            settings_docs = docs;
            env_map = r_env;
        }
    } else if let Some(ref claude_dir) = local_dir {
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

    let connected = if is_remote {
        remote_ok || has_local_dir
    } else {
        local_exe.is_some() || has_local_dir || !settings_docs.is_empty()
    };

    build_claude_options_from_docs(&settings_docs, &env_map, connected, profile_mode_badge(profile).as_deref())
}

pub(crate) fn parse_remote_claude_probe_output(raw: &str) -> (Vec<serde_json::Value>, HashMap<String, String>) {
    let mut docs = Vec::new();
    let mut env_map = HashMap::new();
    let mut current_buf = String::new();
    let mut mode = 0u8; // 0=none, 1=file, 2=env

    let flush_doc = |buf: &mut String, docs: &mut Vec<serde_json::Value>| {
        let trimmed = buf.trim();
        if !trimmed.is_empty() {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) {
                docs.push(v);
            }
        }
        buf.clear();
    };

    for line in raw.lines() {
        if line.starts_with("===ATPMARK_FILE:") {
            if mode == 1 {
                flush_doc(&mut current_buf, &mut docs);
            }
            mode = 1;
            continue;
        }
        if line.trim() == "===ATPMARK_ENV===" {
            if mode == 1 {
                flush_doc(&mut current_buf, &mut docs);
            }
            mode = 2;
            continue;
        }
        if line.trim() == "===ATPMARK_OK===" {
            continue;
        }
        match mode {
            1 => {
                current_buf.push_str(line);
                current_buf.push('\n');
            }
            2 => {
                if let Some((k, v)) = line.split_once('=') {
                    let kt = k.trim();
                    let vt = v.trim();
                    if !kt.is_empty() && !vt.is_empty() {
                        env_map.insert(kt.to_string(), vt.to_string());
                    }
                }
            }
            _ => {}
        }
    }
    if mode == 1 {
        flush_doc(&mut current_buf, &mut docs);
    }

    (docs, env_map)
}

pub(crate) fn build_claude_options_from_docs(
    docs: &[serde_json::Value],
    process_env: &HashMap<String, String>,
    connected: bool,
    mode_badge: Option<&str>,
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
            // Official Claude Code model aliases (always respected by `claude --model <alias>`)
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
        match mode_badge {
            Some(b) => format!("未连接到 Claude Code ({b})，请检查连接设置"),
            None => "未检测到 Claude Code CLI 或配置目录，可在「连接/环境」指定本机目录/Docker/SSH".to_string(),
        }
    } else {
        match mode_badge {
            Some(b) => format!("已读取 Claude Code ({b}) · 写入 settings.json 双向生效"),
            None => "已读取 settings.json · 修改将实时写回 Claude Code 配置".to_string(),
        }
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

/// Atomically persist Claude Code preferences (`model`, `effortLevel`, `permissions.defaultMode`)
/// into local `{claude_home}/settings.json` OR remote Docker/WSL/SSH `$CLAUDE_CONFIG_DIR/settings.json`.
pub fn sync_claude_code_prefs(
    model: Option<&str>,
    effort: Option<&str>,
    mode: Option<&str>,
) -> Result<String, String> {
    if model.is_none() && effort.is_none() && mode.is_none() {
        return Ok("无需同步".to_string());
    }
    let profile = env::profile_for("claude_code");
    let eff_mode = profile.effective_mode();
    let local_dir = env::resolve_claude_home(Some(&profile));

    if matches!(eff_mode, "docker" | "wsl" | "ssh")
        && !local_dir.as_ref().is_some_and(|d| d.is_dir())
    {
        let patch = serde_json::json!({
            "model": model.map(str::trim).filter(|s| !s.is_empty()),
            "effort": effort.map(str::trim).filter(|s| !s.is_empty()),
            "mode": mode.map(str::trim).filter(|s| !s.is_empty()),
        });
        let patch_str = serde_json::to_string(&patch).map_err(|e| e.to_string())?;
        let cfg_hint = profile.config_dir.as_deref().unwrap_or("").trim();
        let dir_expr = if cfg_hint.is_empty() {
            r#"${CLAUDE_CONFIG_DIR:-$HOME/.claude}"#.to_string()
        } else {
            env::posix_shell_quote(cfg_hint)
        };
        let py = format!(
            r#"D={dir_expr}; mkdir -p "$D"; PATCH={patch_q}; if command -v python3 >/dev/null 2>&1; then python3 - "$D/settings.json" "$PATCH" <<'PY'
import json, os, sys
p, raw = sys.argv[1], sys.argv[2]
patch = json.loads(raw)
data = {{}}
if os.path.isfile(p):
    with open(p, 'r', encoding='utf-8') as f:
        data = json.load(f)
if not isinstance(data, dict):
    sys.exit(2)
if patch.get('model'): data['model'] = patch['model']
if patch.get('effort'): data['effortLevel'] = patch['effort']
if patch.get('mode'):
    perms = data.setdefault('permissions', {{}})
    if isinstance(perms, dict): perms['defaultMode'] = patch['mode']
tmp = p + '.atp.tmp'
with open(tmp, 'w', encoding='utf-8') as f:
    json.dump(data, f, ensure_ascii=False, indent=2)
os.replace(tmp, p)
print("OK")
PY
elif command -v node >/dev/null 2>&1; then node -e 'const fs=require("fs"),p=process.argv[1],patch=JSON.parse(process.argv[2]);let d={{}};if(fs.existsSync(p))d=JSON.parse(fs.readFileSync(p,"utf8"));if(patch.model)d.model=patch.model;if(patch.effort)d.effortLevel=patch.effort;if(patch.mode){{d.permissions=d.permissions||{{}};d.permissions.defaultMode=patch.mode;}}const t=p+".atp.tmp";fs.writeFileSync(t,JSON.stringify(d,null,2));fs.renameSync(t,p);console.log("OK");' "$D/settings.json" "$PATCH"; else echo "NO_RUNTIME"; exit 1; fi"#,
            patch_q = env::posix_shell_quote(&patch_str)
        );
        let out = env::run_remote_shell_snippet(&profile, &py, 6000)
            .ok_or_else(|| "远程写回 Claude settings.json 失败（请确认目标环境可用且有 python3 或 node）".to_string())?;
        if out.contains("OK") {
            return Ok(format!(
                "已同步写回远程 Claude settings.json ({})",
                profile_mode_badge(&profile).unwrap_or_default()
            ));
        }
        return Err("远程环境缺少 python3/node，无法写回 settings.json".to_string());
    }

    let claude_dir = local_dir.ok_or_else(|| "无法定位 Claude Code 配置目录".to_string())?;
    fs::create_dir_all(&claude_dir).map_err(|e| format!("创建 Claude 配置目录失败: {e}"))?;
    let settings_path = claude_dir.join("settings.json");
    let existing = fs::read_to_string(&settings_path).ok();
    let updated = merge_claude_settings_json(existing.as_deref(), model, effort, mode)?;
    let tmp_path = claude_dir.join("settings.json.atp.tmp");
    fs::write(&tmp_path, updated).map_err(|e| format!("写入临时配置文件失败: {e}"))?;
    fs::rename(&tmp_path, &settings_path).map_err(|e| format!("原子替换 settings.json 失败: {e}"))?;
    Ok("已实时同步至 Claude Code settings.json".to_string())
}

/// Load remote Claude Code sessions from Docker/WSL/SSH `$CLAUDE_CONFIG_DIR/projects/*/*.jsonl`.
pub fn load_claude_remote_catalog(profile: &HarnessConnectionProfile) -> ExternalHarnessCatalog {
    let badge = profile_mode_badge(profile).unwrap_or_else(|| "远程 Claude Code".to_string());
    let cfg_hint = profile.config_dir.as_deref().unwrap_or("").trim();
    let dir_expr = if cfg_hint.is_empty() {
        r#"${CLAUDE_CONFIG_DIR:-$HOME/.claude}"#.to_string()
    } else {
        env::posix_shell_quote(cfg_hint)
    };
    let script = format!(
        r#"D={dir_expr}; if command -v python3 >/dev/null 2>&1; then python3 - "$D/projects" <<'PY'
import glob, json, os, sys
root = sys.argv[1]
items = []
if os.path.isdir(root):
    files = []
    for dp, _, fns in os.walk(root):
        for fn in fns:
            if fn.endswith('.jsonl'):
                fp = os.path.join(dp, fn)
                try:
                    files.append((os.path.getmtime(fp), fp))
                except OSError:
                    pass
    files.sort(reverse=True)
    for mtime, fp in files[:80]:
        sid = os.path.splitext(os.path.basename(fp))[0]
        cwd, title = '', ''
        try:
            with open(fp, 'r', encoding='utf-8', errors='ignore') as f:
                for i, line in enumerate(f):
                    if i > 40: break
                    try:
                        obj = json.loads(line)
                    except Exception:
                        continue
                    if not cwd and isinstance(obj.get('cwd'), str):
                        cwd = obj['cwd']
                    if not title and obj.get('type') == 'user' and not obj.get('isMeta'):
                        msg = obj.get('message') or {{}}
                        c = msg.get('content')
                        if isinstance(c, str) and c.strip() and not c.strip().startswith('<'):
                            title = c.strip().splitlines()[0][:64]
                        elif isinstance(c, list):
                            for blk in c:
                                if isinstance(blk, dict) and blk.get('type') == 'text' and blk.get('text','').strip():
                                    title = blk['text'].strip().splitlines()[0][:64]
                                    break
        except Exception:
            pass
        if cwd or title:
            items.append({{"id": sid, "title": title or sid[:8], "cwd": cwd or "~", "updatedAt": int(mtime * 1000)}})
print(json.dumps(items, ensure_ascii=False))
PY
else echo "[]"; fi"#
    );

    let Some(raw) = env::run_remote_shell_snippet(profile, &script, 6500) else {
        return ExternalHarnessCatalog {
            harness: "claude_code".to_string(),
            available: false,
            exe_path: Some(badge),
            groups: Vec::new(),
            error: Some("无法连接远程 Claude Code 环境，请检查 Docker/WSL/SSH 状态".to_string()),
        };
    };

    let mut by_cwd: BTreeMap<String, Vec<ExternalConversation>> = BTreeMap::new();
    if let Ok(arr) = serde_json::from_str::<Vec<serde_json::Value>>(raw.trim()) {
        for item in arr {
            let id = item.get("id").and_then(|s| s.as_str()).unwrap_or("").trim();
            if id.is_empty() {
                continue;
            }
            let title = item.get("title").and_then(|s| s.as_str()).unwrap_or("Claude 对话");
            let cwd = item.get("cwd").and_then(|s| s.as_str()).unwrap_or("~").trim().to_string();
            let updated_at = item.get("updatedAt").and_then(|n| n.as_i64()).unwrap_or(0);
            by_cwd.entry(cwd.clone()).or_default().push(ExternalConversation {
                id: id.to_string(),
                title: sanitize_title(title, "Claude 对话"),
                updated_at,
                source: "remote".to_string(),
                cwd,
                rollout_path: None,
            });
        }
    }

    let mut groups: Vec<ExternalWorkspaceGroup> = by_cwd
        .into_iter()
        .map(|(path, mut convs)| {
            convs.sort_by_key(|c| std::cmp::Reverse(c.updated_at));
            ExternalWorkspaceGroup {
                workspace_id: path.clone(),
                label: basename_of_path(&path),
                path,
                convs,
            }
        })
        .collect();
    groups.sort_by_key(|g| std::cmp::Reverse(g.convs.first().map(|c| c.updated_at).unwrap_or(0)));

    ExternalHarnessCatalog {
        harness: "claude_code".to_string(),
        available: true,
        exe_path: Some(badge),
        groups,
        error: None,
    }
}

/// Load a remote Claude Code session JSONL transcript over Docker/WSL/SSH.
pub fn load_claude_remote_transcript(
    profile: &HarnessConnectionProfile,
    session_id: &str,
) -> Vec<ExternalChatMessage> {
    let sid = session_id.trim();
    if sid.is_empty() || !sid.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Vec::new();
    }
    let cfg_hint = profile.config_dir.as_deref().unwrap_or("").trim();
    let dir_expr = if cfg_hint.is_empty() {
        r#"${CLAUDE_CONFIG_DIR:-$HOME/.claude}"#.to_string()
    } else {
        env::posix_shell_quote(cfg_hint)
    };
    let script = format!(
        r#"D={dir_expr}; f="$(find "$D/projects" -maxdepth 2 -name {fname} 2>/dev/null | head -n 1)"; [ -n "$f" ] && tail -n 200 "$f""#,
        fname = env::posix_shell_quote(&format!("{sid}.jsonl"))
    );
    match env::run_remote_shell_snippet(profile, &script, 5500) {
        Some(raw) => parse_claude_code_transcript_lines(&raw),
        None => Vec::new(),
    }
}

/// Safely merge Antigravity CLI defaults into `{gemini_dir}/antigravity-cli/settings.json`.
pub fn sync_antigravity_prefs(
    model: Option<&str>,
    effort: Option<&str>,
    mode: Option<&str>,
) -> Result<String, String> {
    let profile = env::profile_for("antigravity");
    let Some(gemini_dir) = env::resolve_antigravity_gemini_dir(Some(&profile)) else {
        return Ok("发消息时生效（未定位到 .gemini 目录）".to_string());
    };
    if matches!(profile.effective_mode(), "docker" | "wsl" | "ssh" | "remote_http")
        && !gemini_dir.is_dir()
    {
        return Ok(format!(
            "远程模式（{}）：发消息时通过 ACP/HTTP 实时下发",
            profile_mode_badge(&profile).unwrap_or_default()
        ));
    }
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
    if let Some(obj) = root.as_object_mut() {
        if let Some(m) = model.map(str::trim).filter(|s| !s.is_empty()) {
            obj.insert("model".to_string(), serde_json::Value::String(m.to_string()));
        }
        if let Some(e) = effort.map(str::trim).filter(|s| !s.is_empty()) {
            obj.insert(
                "reasoningEffort".to_string(),
                serde_json::Value::String(e.to_ascii_lowercase()),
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
        if fs::write(&tmp, text).is_ok() {
            let _ = fs::rename(&tmp, &settings_path);
        }
    }
    Ok("已同步至 Antigravity CLI 配置；发消息时生效".to_string())
}

/// Probe Antigravity options dynamically:
/// - `docker`/`wsl`/`ssh`: runs `agy acp` inside container/WSL/SSH via `probe_acp_options_via_command`
/// - `remote_http`: checks remote ConversationService reachability
/// - `local`/`auto`: reads `{gemini_dir}/antigravity-cli/settings.json` + tries live `agy acp` probe
pub fn load_antigravity_options_dynamic(profile: &HarnessConnectionProfile) -> HarnessComposerOptions {
    let mode = profile.effective_mode();
    let badge = profile_mode_badge(profile);
    let local_exe = profile
        .binary_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_file())
        .or_else(super::resolve_agy_exe);

    let default_actions = vec![
        HarnessOptionItem { id: "/plan".into(), label: "/plan".into(), desc: "先制定分步执行计划".into() },
        HarnessOptionItem { id: "/goal".into(), label: "/goal".into(), desc: "开启长周期目标模式".into() },
        HarnessOptionItem { id: "/browser".into(), label: "/browser".into(), desc: "使用内置浏览器查验网页".into() },
        HarnessOptionItem { id: "/compact".into(), label: "/compact".into(), desc: "压缩上下文释放窗口".into() },
        HarnessOptionItem { id: "/boost".into(), label: "/boost".into(), desc: "深度多视角思考与验证".into() },
    ];
    let default_efforts = vec![
        HarnessOptionItem { id: "low".into(), label: "Low".into(), desc: "Fast low-latency".into() },
        HarnessOptionItem { id: "medium".into(), label: "Medium".into(), desc: "Balanced reasoning".into() },
        HarnessOptionItem { id: "high".into(), label: "High".into(), desc: "Deep complex reasoning".into() },
        HarnessOptionItem { id: "xhigh".into(), label: "XHigh".into(), desc: "Extended thinking budget".into() },
        HarnessOptionItem { id: "max".into(), label: "Max".into(), desc: "Maximum thinking budget".into() },
    ];
    let default_modes = vec![
        HarnessOptionItem { id: "turbo".into(), label: "Turbo".into(), desc: "--dangerously-skip-permissions · 无限制执行".into() },
        HarnessOptionItem { id: "auto".into(), label: "Auto".into(), desc: "--mode auto · 自动评估风险执行".into() },
        HarnessOptionItem { id: "default".into(), label: "Default".into(), desc: "--mode accept-edits · 敏感操作前询问".into() },
        HarnessOptionItem { id: "request-review".into(), label: "Request Review".into(), desc: "--sandbox --mode plan · 沙箱与规划审批".into() },
    ];

    if matches!(mode, "docker" | "wsl" | "ssh") {
        let remote_cwd = profile
            .container_workdir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("/");
        if let Ok((program, args, _, env_overrides)) = env::build_transport_command(
            "antigravity",
            profile,
            "",
            "agy",
            &["acp".to_string()],
            None,
        ) {
            let mut cmd = Command::new(&program);
            cmd.args(&args);
            for (k, v) in env_overrides {
                cmd.env(k, v);
            }
            let cache_key = format!(
                "agy:{mode}:{:?}:{:?}:{:?}",
                profile.docker_container, profile.wsl_distro, profile.ssh_host
            );
            let build_builtin_agy_models = |efforts: &[HarnessOptionItem]| {
                let models = vec![
                    HarnessOptionItem { id: "gemini-4-neon-high".into(), label: "Gemini 4 Neon".into(), desc: "High|New|info".into() },
                    HarnessOptionItem { id: "gemini-4-carbon-medium".into(), label: "Gemini 4 Carbon".into(), desc: "Medium|New|info".into() },
                    HarnessOptionItem { id: "gemini-4-argon-medium".into(), label: "Gemini 4 Argon".into(), desc: "Medium|Leaving Soon|info".into() },
                    HarnessOptionItem { id: "gemini-4-hydrogen-medium".into(), label: "Gemini 4 Hydrogen".into(), desc: "Medium|New|info".into() },
                    HarnessOptionItem { id: "gemini-pro-orchestrator-neon".into(), label: "Orchestrator".into(), desc: "Claude Opus 5.5 High|New|info".into() },
                    HarnessOptionItem { id: "gemini-3.8-flash-medium".into(), label: "Gemini 3.8 Flash".into(), desc: "Medium|Leaving Soon|info".into() },
                    HarnessOptionItem { id: "claude-opus-5-5-medium".into(), label: "Claude Opus 5.5".into(), desc: "Medium|New".into() },
                    HarnessOptionItem { id: "claude-sonnet-5-5-medium".into(), label: "Claude Sonnet 5.5".into(), desc: "Medium|New".into() },
                    HarnessOptionItem { id: "gpt-oss-120b-medium".into(), label: "GPT-OSS 120B (Medium)".into(), desc: "|Notice|info".into() },
                ];
                let mut meta = HashMap::new();
                let effort_ids: Vec<String> = efforts.iter().map(|e| e.id.clone()).collect();
                for m in &models {
                    let (pid, pname) = if m.id.starts_with("claude-") {
                        ("anthropic", "Claude on Antigravity")
                    } else if m.id.starts_with("gpt-") {
                        ("oss", "Open Source")
                    } else {
                        ("google", "Google Gemini")
                    };
                    meta.insert(
                        m.id.clone(),
                        HarnessModelMeta {
                            provider_id: Some(pid.to_string()),
                            provider_name: Some(pname.to_string()),
                            efforts: effort_ids.clone(),
                            default_effort: Some("high".to_string()),
                            badge: None,
                        },
                    );
                }
                (models, meta)
            };

            if let Some(mut probed) = crate::acp::probe_acp_options_via_command(
                &cache_key,
                "antigravity",
                cmd,
                remote_cwd,
                6000,
            ) {
                if probed.efforts.is_empty() {
                    probed.efforts = default_efforts;
                }
                if probed.modes.is_empty() {
                    probed.modes = default_modes;
                }
                if probed.models.is_empty() {
                    let (fallback_models, fallback_meta) = build_builtin_agy_models(&probed.efforts);
                    probed.models = fallback_models;
                    probed.model_meta.extend(fallback_meta);
                }
                if probed.default_model.is_empty() {
                    probed.default_model = "gemini-4-neon-high".to_string();
                }
                probed.actions = default_actions;
                for m in &probed.models {
                    probed.model_meta.entry(m.id.clone()).or_insert_with(|| HarnessModelMeta {
                        provider_id: Some("antigravity".to_string()),
                        provider_name: Some(
                            badge
                                .clone()
                                .unwrap_or_else(|| "Antigravity ACP".to_string()),
                        ),
                        efforts: probed.efforts.iter().map(|e| e.id.clone()).collect(),
                        default_effort: Some(probed.default_effort.clone()).filter(|s| !s.is_empty()),
                        badge: None,
                    });
                }
                probed.source_note = format!(
                    "Antigravity ACP 实时探测 ({})",
                    badge.unwrap_or_else(|| mode.to_string())
                );
                return probed;
            }
        }
        return HarnessComposerOptions {
            harness: "antigravity".to_string(),
            models: Vec::new(),
            efforts: default_efforts,
            modes: default_modes,
            plugins: Vec::new(),
            actions: default_actions,
            default_model: String::new(),
            default_effort: "high".to_string(),
            default_mode: "auto".to_string(),
            model_meta: HashMap::new(),
            connected: false,
            source_note: format!(
                "未能在 {} 中连上 agy acp，请确认容器/主机运行中且已安装 agy",
                badge.unwrap_or_else(|| mode.to_string())
            ),
        };
    }

    // Read local/mounted antigravity-cli/settings.json if present
    let gemini_dir = env::resolve_antigravity_gemini_dir(Some(profile));
    let mut cfg_model = String::new();
    let mut cfg_effort = String::new();
    let mut cfg_mode = String::new();
    if let Some(ref gd) = gemini_dir {
        if let Ok(raw) = fs::read_to_string(gd.join("antigravity-cli").join("settings.json")) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
                cfg_model = v.get("model").and_then(|s| s.as_str()).unwrap_or("").trim().to_string();
                cfg_effort = v
                    .get("reasoningEffort")
                    .or_else(|| v.get("effort"))
                    .and_then(|s| s.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase();
                cfg_mode = v
                    .get("approvalMode")
                    .or_else(|| v.get("mode"))
                    .and_then(|s| s.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
            }
        }
    }

    let build_builtin_models_and_meta = |efforts: &[HarnessOptionItem]| {
        let models = vec![
            HarnessOptionItem { id: "gemini-4-neon-high".into(), label: "Gemini 4 Neon".into(), desc: "High|New|info".into() },
            HarnessOptionItem { id: "gemini-4-carbon-medium".into(), label: "Gemini 4 Carbon".into(), desc: "Medium|New|info".into() },
            HarnessOptionItem { id: "gemini-4-argon-medium".into(), label: "Gemini 4 Argon".into(), desc: "Medium|Leaving Soon|info".into() },
            HarnessOptionItem { id: "gemini-4-hydrogen-medium".into(), label: "Gemini 4 Hydrogen".into(), desc: "Medium|New|info".into() },
            HarnessOptionItem { id: "gemini-pro-orchestrator-neon".into(), label: "Orchestrator".into(), desc: "Claude Opus 5.5 High|New|info".into() },
            HarnessOptionItem { id: "gemini-3.8-flash-medium".into(), label: "Gemini 3.8 Flash".into(), desc: "Medium|Leaving Soon|info".into() },
            HarnessOptionItem { id: "claude-opus-5-5-medium".into(), label: "Claude Opus 5.5".into(), desc: "Medium|New".into() },
            HarnessOptionItem { id: "claude-sonnet-5-5-medium".into(), label: "Claude Sonnet 5.5".into(), desc: "Medium|New".into() },
            HarnessOptionItem { id: "gpt-oss-120b-medium".into(), label: "GPT-OSS 120B (Medium)".into(), desc: "|Notice|info".into() },
        ];
        let mut model_meta = HashMap::new();
        let effort_ids: Vec<String> = efforts.iter().map(|e| e.id.clone()).collect();
        for m in &models {
            let (pid, pname) = if m.id.starts_with("claude-") {
                ("anthropic", "Claude on Antigravity")
            } else if m.id.starts_with("gpt-") {
                ("oss", "Open Source")
            } else {
                ("google", "Google Gemini")
            };
            model_meta.insert(
                m.id.clone(),
                HarnessModelMeta {
                    provider_id: Some(pid.to_string()),
                    provider_name: Some(pname.to_string()),
                    efforts: effort_ids.clone(),
                    default_effort: Some("high".to_string()),
                    badge: None,
                },
            );
        }
        (models, model_meta)
    };

    // If local `agy.exe` exists, try live `agy acp` probe (5-min cached)
    if let Some(ref exe) = local_exe {
        let mut cmd = Command::new(exe);
        cmd.arg("acp");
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
            if probed.modes.is_empty() {
                probed.modes = default_modes;
            }
            if probed.models.is_empty() {
                let (fallback_models, fallback_meta) =
                    build_builtin_models_and_meta(&probed.efforts);
                probed.models = fallback_models;
                probed.model_meta.extend(fallback_meta);
            }
            probed.actions = default_actions;
            if !cfg_model.is_empty() {
                probed.default_model = cfg_model;
            } else if probed.default_model.is_empty() {
                probed.default_model = "gemini-4-neon-high".to_string();
            }
            if !cfg_effort.is_empty() {
                probed.default_effort = cfg_effort;
            } else if probed.default_effort.is_empty() {
                probed.default_effort = "high".to_string();
            }
            if !cfg_mode.is_empty() {
                probed.default_mode = cfg_mode;
            } else if probed.default_mode.is_empty() {
                probed.default_mode = "turbo".to_string();
            }
            for m in &probed.models {
                probed.model_meta.entry(m.id.clone()).or_insert_with(|| HarnessModelMeta {
                    provider_id: Some("google".to_string()),
                    provider_name: Some("Antigravity".to_string()),
                    efforts: probed.efforts.iter().map(|e| e.id.clone()).collect(),
                    default_effort: Some(probed.default_effort.clone()).filter(|s| !s.is_empty()),
                    badge: None,
                });
            }
            return probed;
        }
    }

    let has_local_install = local_exe.is_some()
        || super::resolve_antigravity_desktop_exe().is_some()
        || gemini_dir.as_ref().is_some_and(|d| d.join("antigravity").is_dir())
        || (mode == "remote_http" && is_profile_remotely_configured(profile));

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
            source_note: "未检测到本机 Antigravity；若在 Docker/远程主机运行，请点击「连接/环境」配置".to_string(),
        };
    }

    let (models, model_meta) = build_builtin_models_and_meta(&default_efforts);

    HarnessComposerOptions {
        harness: "antigravity".to_string(),
        models,
        efforts: default_efforts,
        modes: default_modes,
        plugins: Vec::new(),
        actions: default_actions,
        default_model: if cfg_model.is_empty() {
            "gemini-4-neon-high".to_string()
        } else {
            cfg_model
        },
        default_effort: if cfg_effort.is_empty() {
            "high".to_string()
        } else {
            cfg_effort
        },
        default_mode: if cfg_mode.is_empty() {
            "turbo".to_string()
        } else {
            cfg_mode
        },
        model_meta,
        connected: true,
        source_note: match badge {
            Some(b) => format!("Antigravity ({b}) · 发消息时生效"),
            None => "已检测 Antigravity · 发消息时实时下发模型与权限".to_string(),
        },
    }
}

/// Load Antigravity conversations over official Connect HTTP+JSON `ConversationService/ListConversations`
/// when user configured `mode == "remote_http"`.
pub fn load_antigravity_remote_http_catalog(
    profile: &HarnessConnectionProfile,
) -> ExternalHarnessCatalog {
    let ep = profile
        .endpoint_url
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .trim_end_matches('/');
    let badge = profile_mode_badge(profile).unwrap_or_else(|| "Antigravity HTTP".to_string());
    if ep.is_empty() {
        return ExternalHarnessCatalog {
            harness: "antigravity".to_string(),
            available: false,
            exe_path: Some(badge),
            groups: Vec::new(),
            error: Some("请在「连接/环境」中填写 Antigravity HTTP 服务地址".to_string()),
        };
    }

    let url = format!("{ep}/product.v1.ConversationService/ListConversations");
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(4))
        .build();
    let mut req = agent
        .post(&url)
        .set("Content-Type", "application/json")
        .set("Connect-Protocol-Version", "1");
    if let Some(tok) = profile.auth_token.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        req = req.set("x-antigravity-csrf-token", tok);
    }

    let resp = match req.send_json(serde_json::json!({})) {
        Ok(r) => r,
        Err(e) => {
            return ExternalHarnessCatalog {
                harness: "antigravity".to_string(),
                available: false,
                exe_path: Some(badge),
                groups: Vec::new(),
                error: Some(format!("连接 Antigravity HTTP 接口失败: {e}")),
            };
        }
    };

    let val: serde_json::Value = match resp.into_json() {
        Ok(v) => v,
        Err(e) => {
            return ExternalHarnessCatalog {
                harness: "antigravity".to_string(),
                available: false,
                exe_path: Some(badge),
                groups: Vec::new(),
                error: Some(format!("解析 Antigravity HTTP 响应失败: {e}")),
            };
        }
    };

    let groups = parse_antigravity_http_conversations(&val);
    ExternalHarnessCatalog {
        harness: "antigravity".to_string(),
        available: true,
        exe_path: Some(badge),
        groups,
        error: None,
    }
}

pub(crate) fn parse_antigravity_http_conversations(
    val: &serde_json::Value,
) -> Vec<ExternalWorkspaceGroup> {
    let mut by_ws: BTreeMap<String, Vec<ExternalConversation>> = BTreeMap::new();
    let arr = val
        .get("conversations")
        .or_else(|| val.get("items"))
        .and_then(|v| v.as_array());
    if let Some(items) = arr {
        for item in items {
            let id = item
                .get("conversationId")
                .or_else(|| item.get("id"))
                .and_then(|s| s.as_str())
                .unwrap_or("")
                .trim();
            if id.is_empty() {
                continue;
            }
            let title = item
                .get("title")
                .and_then(|s| s.as_str())
                .unwrap_or("Antigravity 对话");
            let ws = item
                .get("workspaceUris")
                .and_then(|v| v.as_array())
                .and_then(|a| a.first())
                .and_then(|s| s.as_str())
                .map(super::clean_windows_path)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "remote-antigravity".to_string());
            let updated_at = item
                .get("lastModifiedTimeMs")
                .and_then(|n| n.as_i64())
                .unwrap_or(0);
            by_ws.entry(ws.clone()).or_default().push(ExternalConversation {
                id: id.to_string(),
                title: sanitize_title(title, "Antigravity 对话"),
                updated_at,
                source: "remote_http".to_string(),
                cwd: ws,
                rollout_path: None,
            });
        }
    }
    by_ws
        .into_iter()
        .map(|(path, mut convs)| {
            convs.sort_by_key(|c| std::cmp::Reverse(c.updated_at));
            let label = if path == "remote-antigravity" {
                "远程 Antigravity".to_string()
            } else {
                basename_of_path(&path)
            };
            ExternalWorkspaceGroup {
                workspace_id: path.clone(),
                label,
                path,
                convs,
            }
        })
        .collect()
}

/// Create a new Antigravity conversation when `mode == "remote_http"`.
pub fn create_antigravity_remote_http_session(
    profile: &HarnessConnectionProfile,
    cwd: Option<&str>,
) -> Result<String, String> {
    let ep = profile
        .endpoint_url
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .trim_end_matches('/');
    if ep.is_empty() {
        return Err("未配置 Antigravity HTTP 服务地址".to_string());
    }
    let url = format!("{ep}/product.v1.ConversationService/CreateConversation");
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(4))
        .build();
    let mut req = agent
        .post(&url)
        .set("Content-Type", "application/json")
        .set("Connect-Protocol-Version", "1");
    if let Some(tok) = profile.auth_token.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        req = req.set("x-antigravity-csrf-token", tok);
    }
    let mut body = serde_json::json!({});
    if let Some(dir) = cwd.map(str::trim).filter(|s| !s.is_empty()) {
        body["workspaceUri"] = serde_json::Value::String(dir.to_string());
    }
    let resp = req
        .send_json(body)
        .map_err(|e| format!("创建远程 Antigravity 对话失败: {e}"))?;
    let val: serde_json::Value = resp
        .into_json()
        .map_err(|e| format!("解析响应失败: {e}"))?;
    val.get("conversationId")
        .or_else(|| val.get("id"))
        .and_then(|s| s.as_str())
        .map(|s| s.to_string())
        .ok_or_else(|| "远程响应未返回 conversationId".to_string())
}

/// Merge user-registered custom workspaces from `AppConfig.custom_workspaces[harness]`
/// into any catalog so `+ 添加工作区` persists and always shows in Column 2.
pub fn merge_custom_workspaces(
    harness_key: &str,
    mut catalog: ExternalHarnessCatalog,
) -> ExternalHarnessCatalog {
    let cfg = crate::config::AppConfig::load_or_create();
    let norm_key = env::normalize_profile_key(harness_key);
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

/// Read Codex config values directly from a resolved `codex_dir` (e.g. `$CODEX_HOME` or custom dir).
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
        let opts = build_claude_options_from_docs(&[doc], &HashMap::new(), true, Some("SSH · us-vps"));
        assert!(opts.connected);
        assert_eq!(opts.models.len(), 2);
        assert_eq!(opts.default_model, "deepseek-chat");
        assert_eq!(opts.default_effort, "medium");
        assert_eq!(opts.default_mode, "acceptEdits");
        let meta = opts.model_meta.get("deepseek-chat").unwrap();
        assert_eq!(meta.provider_name.as_deref(), Some("自定义网关 (api.deepseek.com)"));
        assert!(opts.source_note.contains("SSH · us-vps"));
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
        let opts = parse_codex_app_server_options(Some(&models_res), Some(&cfg_res), Some("Docker · codex-box"));
        assert!(opts.connected);
        assert_eq!(opts.models.len(), 1);
        assert_eq!(opts.models[0].id, "gpt-5.3-codex");
        let meta = opts.model_meta.get("gpt-5.3-codex").unwrap();
        assert_eq!(meta.provider_name.as_deref(), Some("OpenAI"));
        assert_eq!(meta.efforts, vec!["low", "high"]);
    }

    #[test]
    fn parses_antigravity_connect_http_conversations() {
        let val = serde_json::json!({
            "conversations": [
                {
                    "conversationId": "conv-1",
                    "title": "Fix Docker routing",
                    "workspaceUris": ["file:///workspace/app"],
                    "lastModifiedTimeMs": 1730000000000_i64
                }
            ]
        });
        let groups = parse_antigravity_http_conversations(&val);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].convs[0].id, "conv-1");
        assert_eq!(groups[0].convs[0].title, "Fix Docker routing");
    }
}
