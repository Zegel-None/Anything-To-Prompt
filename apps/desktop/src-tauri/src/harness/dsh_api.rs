use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tauri::AppHandle;
use url::Url;

use crate::config::AppConfig;
use crate::dsh;

use super::{
    basename_of_path, build_prompt_with_file_attachments, clean_windows_path,
    push_harness_event_to_bar, sanitize_title, short_id, ExternalChatMessage, ExternalConversation,
    ExternalHarnessCatalog, ExternalWorkspaceGroup, HarnessComposerOptions, HarnessModelMeta,
    HarnessOptionItem, HarnessSessionState, HarnessStreamEvent, TurnAttachment,
};

#[derive(Debug, Clone)]
struct CachedDshAuth {
    origin: String,
    cookie_header: String,
}

static DSH_AUTH_CACHE: OnceLock<Mutex<Option<CachedDshAuth>>> = OnceLock::new();
static DSH_VERIFIED_LAUNCH_URL: OnceLock<Mutex<Option<(u16, String)>>> = OnceLock::new();
static DSH_RPC_SEQ: AtomicU64 = AtomicU64::new(1);

struct ActiveDshTurn {
    session_id: Mutex<String>,
    launch_url: Mutex<String>,
    cancelled: Arc<AtomicBool>,
}

static DSH_ACTIVE_TURNS: OnceLock<Mutex<HashMap<String, Arc<ActiveDshTurn>>>> = OnceLock::new();

fn active_dsh_turns() -> &'static Mutex<HashMap<String, Arc<ActiveDshTurn>>> {
    DSH_ACTIVE_TURNS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn next_rpc_id() -> String {
    let seq = DSH_RPC_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    format!("atp-{pid:04x}-{:012x}-{seq:06x}", (nanos & 0xffff_ffff_ffff) as u64)
}

pub fn clear_dsh_auth_cache() {
    if let Ok(mut guard) = DSH_AUTH_CACHE.get_or_init(|| Mutex::new(None)).lock() {
        *guard = None;
    }
    if let Ok(mut guard) = DSH_VERIFIED_LAUNCH_URL
        .get_or_init(|| Mutex::new(None))
        .lock()
    {
        *guard = None;
    }
}

/// File-backed DSH cookie cache.
///
/// The `?token=` a `dsh web` process prints is minted per process (`randomBytes` inside
/// `host-authentication-token`), so it dies on every restart and cannot be recovered from a process
/// that is already running. The browser-session cookie it exchanges for is different: it is signed
/// with the harness's durable secret (`$DSH_HOME/.credentials.yaml`) and is authority-scoped, so it
/// keeps working for its full 30-day lifetime across any number of host restarts. Persisting it once
/// is therefore what lets the bar reconnect every time it is opened, with no token at all.
const DSH_COOKIE_CACHE_FILE: &str = "dsh-auth-cache.json";
const DSH_COOKIE_MAX_AGE_SECS: u64 = 30 * 24 * 60 * 60;
/// Once a cached cookie is this old, a freshly discovered launch token re-mints it instead of being
/// ignored, so the 30-day authority-scoped window keeps sliding forward while tokens are visible.
const DSH_COOKIE_REFRESH_AFTER_SECS: u64 = 20 * 24 * 60 * 60;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct PersistedDshCookie {
    cookie_header: String,
    saved_at: u64,
    #[serde(default)]
    launch_url: String,
}

fn dsh_cookie_cache_path() -> Option<std::path::PathBuf> {
    let dir = AppConfig::local_data_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return None;
    }
    Some(dir.join(DSH_COOKIE_CACHE_FILE))
}

fn load_persisted_dsh_cookies() -> HashMap<String, PersistedDshCookie> {
    let Some(path) = dsh_cookie_cache_path() else {
        return HashMap::new();
    };
    let Ok(raw) = std::fs::read_to_string(path) else {
        return HashMap::new();
    };
    serde_json::from_str::<HashMap<String, PersistedDshCookie>>(raw.trim_start_matches('\u{feff}'))
        .unwrap_or_default()
}

fn write_persisted_dsh_cookies(all: &HashMap<String, PersistedDshCookie>) {
    let Some(path) = dsh_cookie_cache_path() else {
        return;
    };
    let Ok(json) = serde_json::to_string_pretty(all) else {
        return;
    };
    let tmp = path.with_file_name(format!(
        "dsh_cookies.json.tmp.{}.{}",
        std::process::id(),
        DSH_RPC_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    if std::fs::write(&tmp, json).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

fn persist_dsh_cookie(origin: &str, cookie_header: &str, launch_url: &str) {
    let cookie_header = cookie_header.trim();
    if cookie_header.is_empty() {
        return;
    }
    let mut all = load_persisted_dsh_cookies();
    all.insert(
        origin.to_string(),
        PersistedDshCookie {
            cookie_header: cookie_header.to_string(),
            saved_at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0),
            launch_url: launch_url.to_string(),
        },
    );
    write_persisted_dsh_cookies(&all);
}

fn persisted_dsh_cookie(origin: &str) -> Option<(String, u64)> {
    let entry = load_persisted_dsh_cookies().get(origin).cloned()?;
    let age = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
        .saturating_sub(entry.saved_at);
    if age > DSH_COOKIE_MAX_AGE_SECS {
        return None;
    }
    let cookie = entry.cookie_header.trim();
    if cookie.is_empty() {
        None
    } else {
        Some((cookie.to_string(), age))
    }
}

/// Forgets the in-memory cookie for one origin, keeping the persisted one.
///
/// A rejected cookie is not proof that it is dead: the host answers 401 for a window during startup,
/// before its auth plugin is ready, and during an in-flight restart. Deleting the 30-day durable
/// credential on the first 401 therefore trades a transient failure for a permanent one — the bar
/// then has no credential left and cannot reconnect even after the host recovers. The cached cookie
/// is only ever replaced by a freshly minted one, never dropped on a single rejection.
fn forget_in_memory_cookie(origin: &str) {
    if let Ok(mut guard) = DSH_AUTH_CACHE.get_or_init(|| Mutex::new(None)).lock() {
        if guard
            .as_ref()
            .map(|cached| cached.origin == origin)
            .unwrap_or(false)
        {
            *guard = None;
        }
    }
}

fn is_loopback_host(host: &str) -> bool {
    matches!(
        host.trim().to_ascii_lowercase().as_str(),
        "127.0.0.1" | "localhost" | "::1" | "[::1]"
    )
}

/// Collects ALL live, listening DSH launch URL candidates in priority order so that if a cached
/// or older discovery file has a stale `?token=...` (returning HTTP 401/403), RPC calls seamlessly
/// fall through to newer tokens (`instances/*.json`, `web.stdout.log`, `LAST-WEB-URL.txt`, `config.dsh_url`).
pub fn collect_live_dsh_launch_candidates(preferred_url: Option<&str>) -> Vec<(u16, String)> {
    let cfg = AppConfig::load_or_create();
    let dsh_home = AppConfig::dsh_home_dir();
    let mut out: Vec<(u16, String)> = Vec::new();

    let mut push_if_reachable = |raw: &str, timeout_ms: u64| {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return;
        }
        if let Ok(parsed) = Url::parse(trimmed) {
            let port = parsed.port_or_known_default().unwrap_or(3080);
            let host = parsed.host_str().unwrap_or("127.0.0.1");
            let scheme = parsed.scheme();
            let scheme_allowed = scheme.eq_ignore_ascii_case("https")
                || (scheme.eq_ignore_ascii_case("http") && is_loopback_host(host));
            if scheme_allowed
                && (!is_loopback_host(host) || dsh::is_port_listening(port, timeout_ms))
                && !out.iter().any(|(_, u)| u == trimmed)
            {
                out.push((port, trimmed.to_string()));
            }
        }
    };

    // 0. Previously verified working URL in this session
    if let Ok(guard) = DSH_VERIFIED_LAUNCH_URL
        .get_or_init(|| Mutex::new(None))
        .lock()
    {
        if let Some((_, ref verified_url)) = *guard {
            push_if_reachable(verified_url, 180);
        }
    }

    // 0b. Origins we already hold a durable browser-session cookie for.
    for origin in load_persisted_dsh_cookies().keys() {
        let Ok(parsed) = Url::parse(origin) else {
            continue;
        };
        if parsed.host_str().is_none() {
            continue;
        }
        let bare = format!("{}/", origin.trim_end_matches('/'));
        push_if_reachable(&bare, 180);
    }

    // 1. Live instance JSON records where PID is verified alive (newest mtime first)
    let all_records = dsh::scan_listening_instance_records(&dsh_home, cfg.preferred_port);
    for (alive, rec) in &all_records {
        if *alive {
            push_if_reachable(&rec.launch_url, 180);
        }
    }

    // 2. Caller-provided preferred URL IF it carries an explicit `?token=...`
    if let Some(raw) = preferred_url.map(str::trim).filter(|s| s.contains("token=")) {
        push_if_reachable(raw, 180);
    }

    // 3. Latest `dsh web: http://.../?token=...` from `<dsh_home>/web.stdout.log`
    if let Ok(raw) = std::fs::read_to_string(dsh_home.join("web.stdout.log")) {
        if let Some(url_str) = dsh::extract_latest_url_from_web_stdout_log(&raw) {
            push_if_reachable(&url_str, 200);
        }
    }

    // 4. Instance JSON records whose wrapper PID exited while child node kept port listening
    for (alive, rec) in &all_records {
        if !*alive {
            push_if_reachable(&rec.launch_url, 180);
        }
    }

    // 5. Explicit `config.dsh_url`
    if let Some(ref custom) = cfg.dsh_url {
        push_if_reachable(custom, 200);
    }

    // 6. `<dsh_home>/LAST-WEB-URL.txt`
    if let Ok(raw) = std::fs::read_to_string(dsh_home.join("LAST-WEB-URL.txt")) {
        if let Some(url_str) = dsh::extract_url_from_last_web_txt(&raw) {
            push_if_reachable(&url_str, 200);
        }
    }

    // 7. Caller-provided preferred URL without token / bare preferred port (for auth-disabled local dev)
    if let Some(raw) = preferred_url.map(str::trim).filter(|s| !s.is_empty()) {
        push_if_reachable(raw, 180);
    }
    if out.is_empty() && dsh::is_port_listening(cfg.preferred_port, 200) {
        out.push((
            cfg.preferred_port,
            format!("http://127.0.0.1:{}/", cfg.preferred_port),
        ));
    }

    out
}

pub fn resolve_live_dsh_launch_url(preferred_url: Option<&str>) -> Option<(u16, String)> {
    collect_live_dsh_launch_candidates(preferred_url)
        .into_iter()
        .next()
}

fn parse_origin_and_token(launch_url: &str) -> Result<(String, String), String> {
    let parsed = Url::parse(launch_url).map_err(|e| format!("无效的 DSH 地址: {e}"))?;
    let host = parsed.host_str().unwrap_or("127.0.0.1");
    let scheme = parsed.scheme();
    let origin = match parsed.port() {
        Some(p) => format!("{scheme}://{host}:{p}"),
        None => format!("{scheme}://{host}"),
    };
    let token = parsed
        .query_pairs()
        .find(|(k, _)| k == "token")
        .map(|(_, v)| v.into_owned())
        .unwrap_or_default();
    Ok((origin, token))
}

pub(crate) fn extract_cookie_header_from_set_cookies(set_cookies: &[String]) -> String {
    let mut pairs = Vec::new();
    for raw in set_cookies {
        let first = raw.split(';').next().unwrap_or("").trim();
        if let Some((name, value)) = first.split_once('=') {
            let n = name.trim();
            let v = value.trim();
            if !n.is_empty() && !v.is_empty() {
                pairs.push(format!("{n}={v}"));
            }
        }
    }
    pairs.join("; ")
}

pub(crate) fn build_token_exchange_endpoints(origin: &str, token: &str) -> [String; 2] {
    let encoded_token: String = url::form_urlencoded::byte_serialize(token.as_bytes()).collect();
    // CRITICAL: `GET /?token=...` MUST come FIRST!
    // In `@deepseek-ai/dsh-host-authentication-token` (`BrowserAuth`), `GET /?token=...` mints a
    // durable `version: 1` browser-session cookie accepted by `auth.isAuthenticated()` on all HTTP
    // `/api/*` RPC routes, whereas `/connect` mints a `version: 2` WebSocket-peer cookie rejected on HTTP `/api/*`.
    [
        format!("{origin}/?token={encoded_token}"),
        format!("{origin}/connect?token={encoded_token}&interactions=none"),
    ]
}

fn exchange_token_for_cookie(origin: &str, token: &str) -> Result<String, String> {
    if token.is_empty() {
        return Ok(String::new());
    }
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout(Duration::from_secs(4))
        .build();

    let candidates = build_token_exchange_endpoints(origin, token);

    let mut last_err = String::new();
    for endpoint in candidates {
        let resp = match agent
            .get(&endpoint)
            .set("Origin", origin)
            .call()
        {
            Ok(r) => r,
            Err(ureq::Error::Status(_, r)) => r,
            Err(e) => {
                last_err = format!("连接 DSH 鉴权接口失败: {e}");
                continue;
            }
        };
        let status = resp.status();
        let set_cookies: Vec<String> = resp
            .all("set-cookie")
            .into_iter()
            .map(|s| s.to_string())
            .collect();
        let cookie = extract_cookie_header_from_set_cookies(&set_cookies);
        if !cookie.is_empty() {
            return Ok(cookie);
        }
        if status == 401 || status == 403 {
            last_err = format!("DSH Token 鉴权被拒 (HTTP {status})");
        } else {
            last_err = format!("DSH 鉴权响应缺少 Set-Cookie (HTTP {status})");
        }
    }

    Err(if last_err.is_empty() {
        "DSH 鉴权失败".to_string()
    } else {
        last_err
    })
}

fn cache_cookie_in_memory(origin: &str, cookie: &str) {
    if let Ok(mut guard) = DSH_AUTH_CACHE.get_or_init(|| Mutex::new(None)).lock() {
        *guard = Some(CachedDshAuth {
            origin: origin.to_string(),
            cookie_header: cookie.to_string(),
        });
    }
}

fn cached_cookie_in_memory(origin: &str) -> Option<String> {
    let guard = DSH_AUTH_CACHE.get_or_init(|| Mutex::new(None)).lock().ok()?;
    guard
        .as_ref()
        .filter(|cached| cached.origin == origin)
        .map(|cached| cached.cookie_header.clone())
}

/// Resolves the `Cookie` header to present to `origin`.
///
/// The cache is consulted first on purpose: a browser-session cookie outlives the per-process launch
/// token that minted it, so a bar reopened hours later still reconnects to a host it never watched
/// start. Exchanging a token is the second resort (no cached cookie yet, or a forced refresh after the
/// host rejected the cached one), and its result is persisted for the next launch.
fn resolve_cookie(
    origin: &str,
    token: &str,
    prefer_cache: bool,
    launch_url: &str,
) -> Result<String, String> {
    if prefer_cache {
        if let Some(cookie) = cached_cookie_in_memory(origin) {
            return Ok(cookie);
        }
        if let Some((cookie, age)) = persisted_dsh_cookie(origin) {
            let token_available = !token.trim().is_empty();
            if age < DSH_COOKIE_REFRESH_AFTER_SECS || !token_available {
                cache_cookie_in_memory(origin, &cookie);
                return Ok(cookie);
            }
            // Near the end of its life: mint a fresh cookie from the token now that one is visible,
            // and keep the still-valid cached one as the fallback if the exchange fails.
            if let Ok(fresh) = exchange_token_for_cookie(origin, token) {
                persist_dsh_cookie(origin, &fresh, launch_url);
                cache_cookie_in_memory(origin, &fresh);
                return Ok(fresh);
            }
            cache_cookie_in_memory(origin, &cookie);
            return Ok(cookie);
        }
    }
    if token.trim().is_empty() {
        return Err("DSH 鉴权失败: 未持有可用令牌".to_string());
    }
    let cookie = exchange_token_for_cookie(origin, token)?;
    persist_dsh_cookie(origin, &cookie, launch_url);
    cache_cookie_in_memory(origin, &cookie);
    Ok(cookie)
}

fn call_dsh_rpc_with_timeout(
    launch_url: &str,
    endpoint: &str,
    args: serde_json::Value,
    timeout: Duration,
) -> Result<serde_json::Value, String> {
    let (origin, token) = parse_origin_and_token(launch_url)?;
    let url = format!("{origin}/api/{endpoint}");
    let agent = ureq::AgentBuilder::new().timeout(timeout).build();

    for attempt in 0..2 {
        let cookie = match resolve_cookie(&origin, &token, attempt == 0, launch_url) {
            Ok(cookie) => cookie,
            Err(err) if attempt == 0 => {
                // No usable credential on the cached path: fall through to the token exchange.
                let _ = err;
                continue;
            }
            Err(err) => return Err(err),
        };
        let rpc_id = next_rpc_id();
        let body = serde_json::json!({
            "type": "client-request",
            "rpcId": rpc_id,
            "method": endpoint,
            "payload": { "args": args },
        });

        let mut req = agent
            .post(&url)
            .set("Content-Type", "application/json")
            .set("Origin", &origin);
        if !cookie.is_empty() {
            req = req.set("Cookie", &cookie);
        }

        let resp = match req.send_json(body) {
            Ok(r) => r,
            Err(ureq::Error::Status(code, r)) => {
                if (code == 401 || code == 403) && attempt == 0 {
                    // Rejected on the cached path: retry once through a fresh token exchange. The
                    // durable cookie stays on disk — see `forget_in_memory_cookie`.
                    forget_in_memory_cookie(&origin);
                    continue;
                }
                let text = r.into_string().unwrap_or_default();
                return Err(format!("DSH RPC `{endpoint}` HTTP {code}: {text}"));
            }
            Err(e) => return Err(format!("DSH RPC `{endpoint}` 网络错误: {e}")),
        };

        let parsed: serde_json::Value = resp
            .into_json()
            .map_err(|e| format!("解析 DSH RPC `{endpoint}` 响应失败: {e}"))?;

        let result = parsed
            .get("result")
            .ok_or_else(|| format!("DSH RPC `{endpoint}` 缺少 result 字段"))?;
        if result.get("ok").and_then(|v| v.as_bool()) == Some(true) {
            return Ok(result
                .get("value")
                .cloned()
                .unwrap_or(serde_json::Value::Null));
        }
        let code = result
            .pointer("/error/code")
            .and_then(|v| v.as_str())
            .unwrap_or("dsh/error");
        let msg = result
            .pointer("/error/message")
            .and_then(|v| v.as_str())
            .unwrap_or("未知错误");
        return Err(format!("DSH `{endpoint}` 返回错误 ({code}): {msg}"));
    }

    Err(format!("DSH RPC `{endpoint}` 重试后仍失败"))
}

fn is_dsh_auth_error(err: &str) -> bool {
    err.contains("HTTP 401")
        || err.contains("HTTP 403")
        || err.contains("鉴权被拒")
        || err.contains("鉴权失败")
        || err.contains("未持有可用令牌")
        || err.contains("缺少 Set-Cookie")
}

fn call_dsh_rpc(
    launch_url: &str,
    endpoint: &str,
    args: serde_json::Value,
) -> Result<serde_json::Value, String> {
    call_dsh_rpc_with_timeout(launch_url, endpoint, args, Duration::from_secs(8))
}

/// Tries all discovered DSH launch URLs in priority order, automatically failing over when an
/// older discovery file/cache entry returns HTTP 401/403, and caches the working URL once verified.
fn call_dsh_rpc_smart(
    preferred_url: Option<&str>,
    endpoint: &str,
    args: serde_json::Value,
) -> Result<(u16, String, serde_json::Value), String> {
    let candidates = collect_live_dsh_launch_candidates(preferred_url);
    if candidates.is_empty() {
        return Err("未检测到运行中的 DeepSeek Harness，请先启动 dsh web".to_string());
    }

    let mut saw_auth_err = false;
    let mut last_err = String::new();
    for (port, candidate_url) in candidates {
        match call_dsh_rpc_with_timeout(
            &candidate_url,
            endpoint,
            args.clone(),
            Duration::from_secs(8),
        ) {
            Ok(val) => {
                if let Ok(mut guard) = DSH_VERIFIED_LAUNCH_URL
                    .get_or_init(|| Mutex::new(None))
                    .lock()
                {
                    *guard = Some((port, candidate_url.clone()));
                }
                return Ok((port, candidate_url, val));
            }
            Err(err) => {
                if is_dsh_auth_error(&err) {
                    saw_auth_err = true;
                    last_err = err;
                    continue;
                }
                return Err(err);
            }
        }
    }

    if saw_auth_err {
        if let Ok(mut guard) = DSH_VERIFIED_LAUNCH_URL
            .get_or_init(|| Mutex::new(None))
            .lock()
        {
            *guard = None;
        }
        return Err(
            "DSH 登录令牌已失效 (HTTP 401)：已用本地保存的会话凭据自动重试仍被拒绝。请重启一次 dsh web（新的入口链接会写入 ~/.dsh/web.stdout.log）"
                .to_string(),
        );
    }

    Err(last_err)
}

fn read_projection_value<'a>(proj: &'a serde_json::Value, key: &str) -> Option<&'a serde_json::Value> {
    proj.get(key).or_else(|| proj.get("values").and_then(|v| v.get(key)))
}

fn is_truthy_archived_or_deleted_obj(obj: &serde_json::Value) -> bool {
    for key in [
        "archived",
        "isArchived",
        "deleted",
        "isDeleted",
        "hidden",
        "isHidden",
        "trashed",
        "isTrashed",
        "removed",
    ] {
        if obj.get(key).and_then(|v| v.as_bool()) == Some(true) {
            return true;
        }
    }
    for ts_key in ["archivedAt", "deletedAt", "trashedAt", "removedAt"] {
        if let Some(v) = obj.get(ts_key) {
            if v.as_i64().map(|n| n > 0).unwrap_or(false)
                || v.as_str().map(|s| !s.trim().is_empty()).unwrap_or(false)
            {
                return true;
            }
        }
    }
    for st_key in ["status", "state", "lifecycle", "visibility"] {
        if let Some(s) = obj.get(st_key).and_then(|v| v.as_str()) {
            let low = s.trim().to_ascii_lowercase();
            if matches!(
                low.as_str(),
                "archived" | "deleted" | "trashed" | "removed" | "hidden"
            ) {
                return true;
            }
        }
    }
    false
}

pub(crate) fn is_dsh_item_archived_or_deleted(item: &serde_json::Value) -> bool {
    if is_truthy_archived_or_deleted_obj(item) {
        return true;
    }
    if let Some(proj) = item.get("projections") {
        if is_truthy_archived_or_deleted_obj(proj) {
            return true;
        }
        if let Some(vals) = proj.get("values") {
            if is_truthy_archived_or_deleted_obj(vals) {
                return true;
            }
        }
        if let Some(arch) = read_projection_value(proj, "archived") {
            if arch.as_bool() == Some(true)
                || arch.get("archived").and_then(|v| v.as_bool()) == Some(true)
                || arch.get("currentValue").and_then(|v| v.as_bool()) == Some(true)
            {
                return true;
            }
        }
        if let Some(del) = read_projection_value(proj, "deleted") {
            if del.as_bool() == Some(true)
                || del.get("deleted").and_then(|v| v.as_bool()) == Some(true)
            {
                return true;
            }
        }
    }
    false
}

/// Authoritative workspace entry read from `<dsh_home>/storages/workspace.json`.
#[derive(Debug, Clone, Default)]
pub(crate) struct DshWorkspaceEntry {
    #[allow(dead_code)]
    pub workspace_id: String,
    pub path: String,
    pub title: String,
    pub session_ids: Vec<String>,
}

/// Authoritative DSH workspace order, membership, archive set, and pin set.
#[derive(Debug, Clone, Default)]
pub(crate) struct DshWorkspaceRegistry {
    pub workspaces: Vec<DshWorkspaceEntry>,
    pub archived_session_ids: HashSet<String>,
    pub pinned_session_ids: Vec<String>,
}

fn read_string_array(val: Option<&serde_json::Value>) -> Vec<String> {
    val.and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn parse_dsh_workspace_registry_json(
    val: &serde_json::Value,
) -> Option<DshWorkspaceRegistry> {
    let tables_ws = val.pointer("/tables/workspaces")?.as_object()?;
    let archived_session_ids: HashSet<String> =
        read_string_array(val.pointer("/global/archivedSessionIds"))
            .into_iter()
            .collect();
    let pinned_session_ids = read_string_array(val.pointer("/global/pinnedSessionIds"));

    let ordered_ids: Vec<String> = match val.pointer("/global/workspaceIds").and_then(|v| v.as_array()) {
        Some(_) => read_string_array(val.pointer("/global/workspaceIds")),
        None => tables_ws.keys().cloned().collect(),
    };

    let mut workspaces = Vec::new();
    for wid in ordered_ids {
        let Some(ws_obj) = tables_ws.get(&wid) else {
            continue;
        };
        let raw_path = ws_obj
            .get("path")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or("");
        if raw_path.is_empty() {
            continue;
        }
        let cleaned = clean_windows_path(raw_path);
        let title = ws_obj
            .get("title")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| basename_of_path(&cleaned));
        let session_ids = read_string_array(ws_obj.get("sessionIds"));
        workspaces.push(DshWorkspaceEntry {
            workspace_id: wid,
            path: cleaned,
            title,
            session_ids,
        });
    }

    Some(DshWorkspaceRegistry {
        workspaces,
        archived_session_ids,
        pinned_session_ids,
    })
}

fn load_dsh_workspace_registry_from_disk(
    dsh_home: &std::path::Path,
) -> Option<DshWorkspaceRegistry> {
    let path = dsh_home.join("storages").join("workspace.json");
    let raw = std::fs::read_to_string(path).ok()?;
    let val: serde_json::Value = serde_json::from_str(raw.trim_start_matches('\u{feff}')).ok()?;
    parse_dsh_workspace_registry_json(&val)
}

fn is_dsh_session_subagent_or_side(item: &serde_json::Value) -> bool {
    if item
        .get("parentSessionId")
        .and_then(|v| v.as_str())
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false)
    {
        return true;
    }
    if let Some(origin) = item.get("origin") {
        let kind = origin
            .as_str()
            .or_else(|| origin.get("kind").and_then(|v| v.as_str()))
            .or_else(|| origin.get("type").and_then(|v| v.as_str()))
            .map(str::trim)
            .unwrap_or("");
        if kind.eq_ignore_ascii_case("subagent") || kind.eq_ignore_ascii_case("side") {
            return true;
        }
    }
    false
}

fn is_dsh_session_blank(item: &serde_json::Value) -> bool {
    item.get("blank").and_then(|v| v.as_bool()) == Some(true)
        || item
            .pointer("/projections/sessionListMetadata/values/blank")
            .and_then(|v| v.as_bool())
            .or_else(|| {
                item.pointer("/projections/values/sessionListMetadata/blank")
                    .and_then(|v| v.as_bool())
            })
            == Some(true)
}

fn build_dsh_conversation(
    item: &serde_json::Value,
    sid: &str,
    fallback_cwd: &str,
) -> ExternalConversation {
    let proj = item.get("projections").unwrap_or(&serde_json::Value::Null);
    let raw_cwd = read_projection_value(proj, "workingDirectory")
        .and_then(|v| v.as_str())
        .or_else(|| item.get("cwd").and_then(|v| v.as_str()))
        .unwrap_or("")
        .trim();
    let cwd = if raw_cwd.is_empty() {
        fallback_cwd.to_string()
    } else {
        clean_windows_path(raw_cwd)
    };
    let raw_title = read_projection_value(proj, "title")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| sanitize_title(s, "新对话"))
        .unwrap_or_else(|| {
            if is_dsh_session_blank(item) {
                "新对话".to_string()
            } else {
                format!("会话 {}", short_id(sid, 8))
            }
        });
    let updated_at = item.get("updatedAt").and_then(|v| v.as_i64()).unwrap_or(0);
    let blank = is_dsh_session_blank(item);
    ExternalConversation {
        id: sid.to_string(),
        title: raw_title,
        updated_at,
        source: "dsh".to_string(),
        cwd,
        rollout_path: None,
        empty: blank,
    }
}

fn sort_dsh_convs(convs: &mut [ExternalConversation], pin_rank: &HashMap<&str, usize>) {
    convs.sort_by(|a, b| {
        let ap = pin_rank.get(a.id.as_str()).copied();
        let bp = pin_rank.get(b.id.as_str()).copied();
        match (ap, bp) {
            (Some(ai), Some(bi)) => ai.cmp(&bi),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => b
                .updated_at
                .cmp(&a.updated_at)
                .then_with(|| a.id.cmp(&b.id)),
        }
    });
}

/// Parses active (non-archived, non-deleted) workspace paths returned by DSH `workspace/list`.
pub(crate) fn parse_dsh_active_workspaces(
    ws_val: &serde_json::Value,
) -> Option<Vec<(String, String)>> {
    let arr = ws_val
        .get("items")
        .or_else(|| ws_val.get("workspaces"))
        .and_then(|v| v.as_array())
        .or_else(|| ws_val.as_array())?;
    let mut active = Vec::new();
    for entry in arr {
        if is_truthy_archived_or_deleted_obj(entry) {
            continue;
        }
        let raw_path = entry
            .get("path")
            .or_else(|| entry.get("rootPath"))
            .or_else(|| entry.get("workingDirectory"))
            .or_else(|| entry.get("cwd"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or("");
        if raw_path.is_empty() {
            continue;
        }
        let cleaned = clean_windows_path(raw_path);
        let label = entry
            .get("name")
            .or_else(|| entry.get("label"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| basename_of_path(&cleaned));
        active.push((cleaned, label));
    }
    Some(active)
}

#[cfg(test)]
pub(crate) fn parse_dsh_catalog_from_session_list(
    list_val: &serde_json::Value,
) -> Vec<ExternalWorkspaceGroup> {
    parse_dsh_catalog_from_session_list_with_registry(list_val, None, None)
}

#[cfg(test)]
pub(crate) fn parse_dsh_catalog_from_session_list_with_workspaces(
    list_val: &serde_json::Value,
    active_workspaces: Option<&[(String, String)]>,
) -> Vec<ExternalWorkspaceGroup> {
    parse_dsh_catalog_from_session_list_with_registry(list_val, None, active_workspaces)
}

pub(crate) fn parse_dsh_catalog_from_session_list_with_registry(
    list_val: &serde_json::Value,
    registry: Option<&DshWorkspaceRegistry>,
    active_workspaces: Option<&[(String, String)]>,
) -> Vec<ExternalWorkspaceGroup> {
    let items = list_val
        .get("items")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    for (idx, item) in items.iter().take(2).enumerate() {
        let top_keys: Vec<&str> = item
            .as_object()
            .map(|m| m.keys().map(|k| k.as_str()).collect())
            .unwrap_or_default();
        let proj_keys: Vec<&str> = item
            .get("projections")
            .and_then(|p| p.get("values").or(Some(p)))
            .and_then(|v| v.as_object())
            .map(|m| m.keys().map(|k| k.as_str()).collect())
            .unwrap_or_default();
        log::info!(
            "[DSH-CATALOG-DIAG] sample[{idx}] keys={top_keys:?} proj_keys={proj_keys:?} archived={:?} deleted={:?} status={:?}",
            item.get("archived"),
            item.get("deleted"),
            item.get("status")
        );
    }

    // IMPORTANT: Do NOT drop `agentAvailable == false` sessions!
    // In DSH (`@deepseek-ai/dsh-api-session-controller`), `agentAvailable` only tracks whether a
    // session currently has an attached in-memory Agent instance; persisted historical sessions stay
    // `agentAvailable: false` until lazily resumed when opened/prompted.

    if let Some(reg) = registry {
        let mut items_by_id: HashMap<&str, &serde_json::Value> = HashMap::new();
        for item in &items {
            if let Some(sid) = item
                .get("sessionId")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                items_by_id.insert(sid, item);
            }
        }

        let pin_rank: HashMap<&str, usize> = reg
            .pinned_session_ids
            .iter()
            .enumerate()
            .map(|(i, id)| (id.as_str(), i))
            .collect();
        let mut accounted: HashSet<&str> = HashSet::new();
        let mut groups: Vec<ExternalWorkspaceGroup> = Vec::with_capacity(reg.workspaces.len() + 1);
        let mut skipped_subagent = 0usize;
        let mut skipped_blank = 0usize;
        let mut skipped_archived = 0usize;

        for ws in &reg.workspaces {
            let mut convs = Vec::new();
            for sid in &ws.session_ids {
                let Some(item) = items_by_id.get(sid.as_str()) else {
                    continue;
                };
                // Claim workspace membership before visibility checks so archived or blank
                // workspace sessions never leak into `未分组`.
                accounted.insert(sid.as_str());
                if is_dsh_session_subagent_or_side(item) {
                    skipped_subagent += 1;
                    continue;
                }
                if is_dsh_session_blank(item) {
                    skipped_blank += 1;
                    continue;
                }
                if reg.archived_session_ids.contains(sid) || is_dsh_item_archived_or_deleted(item) {
                    skipped_archived += 1;
                    continue;
                }
                convs.push(build_dsh_conversation(item, sid, &ws.path));
            }
            sort_dsh_convs(&mut convs, &pin_rank);
            groups.push(ExternalWorkspaceGroup {
                workspace_id: ws.path.clone(),
                label: ws.title.clone(),
                path: ws.path.clone(),
                convs,
            });
        }

        let mut ungrouped_convs = Vec::new();
        for item in &items {
            let sid = item
                .get("sessionId")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            if sid.is_empty() || accounted.contains(sid) {
                continue;
            }
            if is_dsh_session_subagent_or_side(item) {
                skipped_subagent += 1;
                continue;
            }
            if is_dsh_session_blank(item) {
                skipped_blank += 1;
                continue;
            }
            if reg.archived_session_ids.contains(sid) || is_dsh_item_archived_or_deleted(item) {
                skipped_archived += 1;
                continue;
            }
            ungrouped_convs.push(build_dsh_conversation(item, sid, ""));
        }
        let ungrouped_count = ungrouped_convs.len();
        if !ungrouped_convs.is_empty() {
            sort_dsh_convs(&mut ungrouped_convs, &pin_rank);
            groups.push(ExternalWorkspaceGroup {
                workspace_id: "dsh-ungrouped".to_string(),
                label: "未分组".to_string(),
                path: String::new(),
                convs: ungrouped_convs,
            });
        }

        log::info!(
            "[DSH-CATALOG-DIAG] raw_items={} skipped_subagent={} skipped_blank={} skipped_archived={} registry_ws={} registry_archived={} ungrouped={} final_groups={}",
            items.len(),
            skipped_subagent,
            skipped_blank,
            skipped_archived,
            reg.workspaces.len(),
            reg.archived_session_ids.len(),
            ungrouped_count,
            groups.len()
        );
        return groups;
    }

    let active_ws_keys: Option<HashSet<String>> = active_workspaces.map(|list| {
        list.iter()
            .map(|(p, _)| p.to_ascii_lowercase())
            .collect()
    });

    let mut groups_map: HashMap<String, ExternalWorkspaceGroup> = HashMap::new();
    if let Some(ws_list) = active_workspaces {
        for (path, label) in ws_list {
            let key = path.to_ascii_lowercase();
            groups_map.entry(key).or_insert_with(|| ExternalWorkspaceGroup {
                workspace_id: path.clone(),
                label: label.clone(),
                path: path.clone(),
                convs: Vec::new(),
            });
        }
    }

    let mut skipped_subagent = 0usize;
    let mut skipped_blank = 0usize;
    let mut skipped_archived = 0usize;
    let mut skipped_deleted_ws = 0usize;

    for item in &items {
        if is_dsh_session_subagent_or_side(item) {
            skipped_subagent += 1;
            continue;
        }
        if is_dsh_session_blank(item) {
            skipped_blank += 1;
            continue;
        }
        if is_dsh_item_archived_or_deleted(item) {
            skipped_archived += 1;
            continue;
        }
        let sid = item
            .get("sessionId")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        if sid.is_empty() {
            continue;
        }
        let conv = build_dsh_conversation(item, sid, "");
        let cwd = conv.cwd.clone();
        let ws_key = if cwd.is_empty() {
            "dsh-default-workspace".to_string()
        } else {
            cwd.to_ascii_lowercase()
        };
        if let Some(ref active_keys) = active_ws_keys {
            if !active_keys.is_empty() && !cwd.is_empty() && !active_keys.contains(&ws_key) {
                skipped_deleted_ws += 1;
                continue;
            }
        }
        let ws_label = if cwd.is_empty() {
            "默认工作区".to_string()
        } else {
            basename_of_path(&cwd)
        };
        let entry = groups_map
            .entry(ws_key.clone())
            .or_insert_with(|| ExternalWorkspaceGroup {
                workspace_id: if cwd.is_empty() {
                    ws_key.clone()
                } else {
                    cwd.clone()
                },
                label: ws_label,
                path: cwd,
                convs: Vec::new(),
            });
        entry.convs.push(conv);
    }

    log::info!(
        "[DSH-CATALOG-DIAG] raw_items={} skipped_subagent={} skipped_blank={} skipped_archived={} skipped_deleted_ws={} active_ws_list={} final_groups={}",
        items.len(),
        skipped_subagent,
        skipped_blank,
        skipped_archived,
        skipped_deleted_ws,
        active_workspaces.map(|w| w.len()).unwrap_or(0),
        groups_map.len()
    );

    let mut groups: Vec<ExternalWorkspaceGroup> = groups_map.into_values().collect();
    for g in &mut groups {
        g.convs.sort_by_key(|c| std::cmp::Reverse(c.updated_at));
    }
    groups.sort_by(|a, b| {
        let a_ts = a.convs.first().map(|c| c.updated_at).unwrap_or(0);
        let b_ts = b.convs.first().map(|c| c.updated_at).unwrap_or(0);
        b_ts.cmp(&a_ts)
    });
    groups
}

pub fn load_dsh_catalog(preferred_url: Option<&str>) -> ExternalHarnessCatalog {
    let fallback_port = collect_live_dsh_launch_candidates(preferred_url)
        .first()
        .map(|(p, _)| *p);

    match call_dsh_rpc_smart(
        preferred_url,
        "session/list",
        serde_json::json!({ "_request": {} }),
    ) {
        Ok((port, url, val)) => {
            let registry = load_dsh_workspace_registry_from_disk(&AppConfig::dsh_home_dir());
            let active_ws = if registry.is_none() {
                call_dsh_rpc_smart(
                    Some(&url),
                    "workspace/list",
                    serde_json::json!({ "_request": {} }),
                )
                .ok()
                .and_then(|(_, _, ws_val)| parse_dsh_active_workspaces(&ws_val))
            } else {
                None
            };

            let groups = parse_dsh_catalog_from_session_list_with_registry(
                &val,
                registry.as_ref(),
                active_ws.as_deref(),
            );
            // Logged without the token: this is the line that tells a future reader whether the bar
            // actually reached the host, which the port-only health thread cannot.
            log::info!(
                "DSH catalog loaded: {} workspace(s) from port {port} via {}",
                groups.len(),
                parse_origin_and_token(&url)
                    .map(|(origin, _)| origin)
                    .unwrap_or_default()
            );
            ExternalHarnessCatalog {
                harness: "dsh".to_string(),
                available: true,
                exe_path: Some(format!("http://127.0.0.1:{port}")),
                groups,
                error: None,
            }
        }
        Err(err) => {
            log::warn!("DSH catalog unavailable: {err}");
            ExternalHarnessCatalog {
                harness: "dsh".to_string(),
                available: false,
                exe_path: fallback_port.map(|p| format!("http://127.0.0.1:{p}")),
                groups: Vec::new(),
                error: Some(err),
            }
        }
    }
}

fn friendly_dsh_permission_label(value: &str, raw_name: &str) -> String {
    let trimmed = raw_name.trim();
    if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case(value) {
        return trimmed.to_string();
    }
    match value {
        "read-only" => "只读模式".to_string(),
        "workspace-write" => "工作区可写".to_string(),
        "full-access" | "danger-full-access" => "完全访问".to_string(),
        "auto" | "auto-review" => "智能审查".to_string(),
        _ if !trimmed.is_empty() => trimmed.to_string(),
        _ => value.to_string(),
    }
}

pub(crate) fn parse_dsh_options_from_catalogs(
    model_catalog: Option<&serde_json::Value>,
    perm_catalog: Option<&serde_json::Value>,
) -> HarnessComposerOptions {
    let mut models = Vec::new();
    let mut model_meta: HashMap<String, HarnessModelMeta> = HashMap::new();
    let mut efforts_order: Vec<HarnessOptionItem> = Vec::new();
    let mut seen_efforts: HashSet<String> = HashSet::new();
    let mut default_model = String::new();
    let mut default_effort = String::new();
    let mut provider_count = 0usize;

    if let Some(mc) = model_catalog {
        if let Some(def) = mc.get("default") {
            let dp = def.get("provider").and_then(|v| v.as_str()).unwrap_or("").trim();
            let dm = def.get("model").and_then(|v| v.as_str()).unwrap_or("").trim();
            if !dp.is_empty() && !dm.is_empty() {
                default_model = format!("{dp}::{dm}");
            }
            if let Some(de) = def
                .get("reasoningEffort")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                default_effort = de.to_string();
            }
        }

        if let Some(groups) = mc.get("groups").and_then(|v| v.as_array()) {
            for group in groups {
                let provider_id = group
                    .get("id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim();
                if provider_id.is_empty() {
                    continue;
                }
                let provider_name = group
                    .get("name")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(provider_id);
                let Some(group_models) = group.get("models").and_then(|v| v.as_array()) else {
                    continue;
                };
                if group_models.is_empty() {
                    continue;
                }
                provider_count += 1;

                for m in group_models {
                    let mid = m.get("id").and_then(|v| v.as_str()).unwrap_or("").trim();
                    if mid.is_empty() {
                        continue;
                    }
                    let composite_id = format!("{provider_id}::{mid}");
                    let mname = m
                        .get("name")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(mid);
                    let mdesc = m
                        .get("description")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .unwrap_or("");
                    let badge = m
                        .pointer("/badge/label")
                        .and_then(|v| v.as_str())
                        .or_else(|| m.get("badge").and_then(|v| v.as_str()))
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty());

                    let mut model_efforts = Vec::new();
                    let mut model_default_effort = None;
                    if let Some(reasoning) = m.get("reasoning") {
                        if let Some(de) = reasoning
                            .get("defaultEffort")
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            model_default_effort = Some(de.to_string());
                        }
                        if let Some(eff_arr) = reasoning.get("efforts").and_then(|v| v.as_array()) {
                            for eff in eff_arr {
                                let eid = eff
                                    .get("id")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .trim();
                                if eid.is_empty() {
                                    continue;
                                }
                                let ename = eff
                                    .get("name")
                                    .and_then(|v| v.as_str())
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or(eid);
                                let edesc = eff
                                    .get("description")
                                    .and_then(|v| v.as_str())
                                    .map(str::trim)
                                    .unwrap_or("");
                                model_efforts.push(eid.to_string());
                                if seen_efforts.insert(eid.to_string()) {
                                    efforts_order.push(HarnessOptionItem {
                                        id: eid.to_string(),
                                        label: ename.to_string(),
                                        desc: edesc.to_string(),
                                    });
                                }
                            }
                        }
                    }

                    models.push(HarnessOptionItem {
                        id: composite_id.clone(),
                        label: mname.to_string(),
                        desc: if mdesc.is_empty() {
                            provider_name.to_string()
                        } else {
                            mdesc.to_string()
                        },
                    });
                    model_meta.insert(
                        composite_id,
                        HarnessModelMeta {
                            provider_id: Some(provider_id.to_string()),
                            provider_name: Some(provider_name.to_string()),
                            efforts: model_efforts,
                            default_effort: model_default_effort,
                            badge,
                        },
                    );
                }
            }
        }
    }

    if default_model.is_empty() {
        if let Some(first) = models.first() {
            default_model = first.id.clone();
        }
    }
    if default_effort.is_empty() {
        if let Some(meta) = model_meta.get(&default_model) {
            if let Some(ref de) = meta.default_effort {
                default_effort = de.clone();
            } else if let Some(first) = meta.efforts.first() {
                default_effort = first.clone();
            }
        }
    }

    let mut modes = Vec::new();
    let mut default_mode = String::new();
    if let Some(pc) = perm_catalog {
        if let Some(dp) = pc
            .get("defaultPreset")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            default_mode = dp.to_string();
        }
        if let Some(opts) = pc.get("options").and_then(|v| v.as_array()) {
            for opt in opts {
                let val = opt
                    .get("value")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim();
                if val.is_empty() || val == "custom" {
                    continue;
                }
                let raw_name = opt.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let desc = opt
                    .get("description")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .unwrap_or("");
                modes.push(HarnessOptionItem {
                    id: val.to_string(),
                    label: friendly_dsh_permission_label(val, raw_name),
                    desc: desc.to_string(),
                });
            }
        }
    }
    if default_mode.is_empty() {
        if let Some(first) = modes.first() {
            default_mode = first.id.clone();
        }
    }

    let source_note = if !models.is_empty() {
        format!(
            "已从运行中的 DeepSeek Harness 读取 {} 个 Provider · {} 个模型（实时双向同步）",
            provider_count,
            models.len()
        )
    } else {
        "未获取到 DeepSeek Harness 模型目录，请检查 DSH Provider 配置".to_string()
    };

    HarnessComposerOptions {
        harness: "dsh".to_string(),
        models,
        efforts: efforts_order,
        modes,
        plugins: Vec::new(),
        actions: Vec::new(),
        default_model,
        default_effort,
        default_mode,
        model_meta,
        connected: model_catalog.is_some(),
        source_note,
    }
}

pub fn load_dsh_composer_options(preferred_url: Option<&str>) -> HarnessComposerOptions {
    let mut last_err = String::new();
    let (verified_url, model_catalog) = match call_dsh_rpc_smart(
        preferred_url,
        "session/modelCatalog",
        serde_json::json!({}),
    ) {
        Ok((_p, url, val)) => (Some(url), Some(val)),
        Err(e) => {
            last_err = e;
            (None, None)
        }
    };

    let perm_catalog = match verified_url.as_deref() {
        Some(url) => call_dsh_rpc(url, "permissionPresets/catalog", serde_json::json!({})).ok(),
        None => call_dsh_rpc_smart(
            preferred_url,
            "permissionPresets/catalog",
            serde_json::json!({}),
        )
        .map(|(_, _, v)| v)
        .ok(),
    };

    if model_catalog.is_none() && perm_catalog.is_none() {
        return HarnessComposerOptions {
            harness: "dsh".to_string(),
            models: Vec::new(),
            efforts: Vec::new(),
            modes: Vec::new(),
            plugins: Vec::new(),
            actions: Vec::new(),
            default_model: String::new(),
            default_effort: String::new(),
            default_mode: String::new(),
            model_meta: HashMap::new(),
            connected: false,
            source_note: if last_err.is_empty() {
                "已发现 DSH 端口，但鉴权或读取目录失败，请重启 dsh web 或重新刷新".to_string()
            } else {
                last_err
            },
        };
    }

    parse_dsh_options_from_catalogs(model_catalog.as_ref(), perm_catalog.as_ref())
}

fn extract_content_blocks_text(val: &serde_json::Value) -> String {
    if let Some(s) = val.as_str() {
        return s.trim().to_string();
    }
    if let Some(arr) = val.as_array() {
        let mut parts = Vec::new();
        for item in arr {
            if let Some(s) = item.as_str() {
                if !s.trim().is_empty() {
                    parts.push(s.trim().to_string());
                }
                continue;
            }
            let kind = item.get("type").and_then(|v| v.as_str()).unwrap_or("");
            if kind == "thinking" || kind == "reasoning" {
                continue;
            }
            if let Some(t) = item.get("text").and_then(|v| v.as_str()) {
                if !t.trim().is_empty() {
                    parts.push(t.trim().to_string());
                }
            }
        }
        return parts.join("\n");
    }
    String::new()
}

pub(crate) fn parse_dsh_messages_from_records(
    records: &[serde_json::Value],
) -> Vec<ExternalChatMessage> {
    let mut out = Vec::new();
    for rec in records {
        let ev = rec.get("event").unwrap_or(rec);
        let ev_type = ev.get("type").and_then(|v| v.as_str()).unwrap_or("");
        let seq = ev.get("seq").and_then(|v| v.as_i64()).unwrap_or(out.len() as i64);
        let data = ev.get("data").unwrap_or(&serde_json::Value::Null);
        match ev_type {
            "user/message" => {
                // Skip synthetic injected system contexts when source.kind != "user"
                let src_kind = data
                    .pointer("/source/kind")
                    .and_then(|v| v.as_str())
                    .unwrap_or("user");
                if src_kind == "context" || src_kind == "system" {
                    continue;
                }
                let text = data
                    .get("content")
                    .map(extract_content_blocks_text)
                    .unwrap_or_default();
                if !text.is_empty() {
                    out.push(ExternalChatMessage {
                        id: format!("dsh-u-{seq}"),
                        role: "user".to_string(),
                        text,
                        streaming: false,
                    });
                }
            }
            "assistant/message" => {
                let text = data
                    .pointer("/message/content")
                    .or_else(|| data.get("content"))
                    .map(extract_content_blocks_text)
                    .unwrap_or_default();
                if !text.is_empty() {
                    out.push(ExternalChatMessage {
                        id: format!("dsh-a-{seq}"),
                        role: "assistant".to_string(),
                        text,
                        streaming: false,
                    });
                }
            }
            _ => {}
        }
    }
    out
}

pub fn load_dsh_messages(preferred_url: Option<&str>, session_id: &str) -> Vec<ExternalChatMessage> {
    let sid = session_id.trim();
    if sid.is_empty() || sid == "__new__" {
        return Vec::new();
    }
    let Ok((_port, _url, val)) = call_dsh_rpc_smart(
        preferred_url,
        "session/events",
        serde_json::json!({
            "request": {
                "address": { "kind": "session", "sessionId": sid },
                "maxMessages": 60,
            }
        }),
    ) else {
        return Vec::new();
    };
    let records = val
        .get("records")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    parse_dsh_messages_from_records(&records)
}

fn extract_str_from_keys<'a>(obj: &'a serde_json::Value, keys: &[&str]) -> Option<&'a str> {
    for k in keys {
        if let Some(s) = obj
            .get(*k)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(s);
        }
    }
    None
}

pub(crate) fn parse_dsh_session_state_from_projections(
    session_id: &str,
    proj_val: &serde_json::Value,
) -> HarnessSessionState {
    let mut state = HarnessSessionState {
        harness: "dsh".to_string(),
        session_id: session_id.to_string(),
        read_only_in_desktop: false,
        source_note: "已与 DeepSeek Harness 当前对话实时双向同步".to_string(),
        ..Default::default()
    };

    if let Some(ms) = read_projection_value(proj_val, "modelSelection")
        .or_else(|| read_projection_value(proj_val, "model"))
        .or_else(|| proj_val.get("modelSelection"))
    {
        // Support both flat (`{ provider, model, reasoningEffort }`) and wrapped DSH projection
        // shapes (`{ next, lastUsed }`, `{ currentValue }`, `{ selected }`, `{ effective }`).
        let candidates: Vec<&serde_json::Value> = [
            ms.get("next"),
            ms.get("lastUsed"),
            ms.get("currentValue"),
            ms.get("effective"),
            ms.get("selected"),
            ms.get("active"),
            ms.get("value"),
            Some(ms),
        ]
        .into_iter()
        .flatten()
        .collect();

        for node in &candidates {
            if state.model.is_none() {
                if let Some(raw_str) = node.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    state.model = Some(raw_str.to_string());
                } else {
                    let provider = extract_str_from_keys(node, &["provider", "providerId", "vendor"])
                        .unwrap_or("");
                    let model =
                        extract_str_from_keys(node, &["model", "modelId", "id", "name"])
                            .unwrap_or("");
                    if !model.is_empty() {
                        if model.contains("::") || provider.is_empty() {
                            state.model = Some(model.to_string());
                        } else {
                            state.model = Some(format!("{provider}::{model}"));
                        }
                    }
                }
            }
            if state.effort.is_none() {
                if let Some(eff) = extract_str_from_keys(
                    node,
                    &[
                        "reasoningEffort",
                        "reasoning_effort",
                        "effort",
                        "thinkingEffort",
                        "thinkingLevel",
                    ],
                ) {
                    state.effort = Some(eff.to_string());
                }
            }
        }
    }

    if state.effort.is_none() {
        if let Some(eff_proj) = read_projection_value(proj_val, "reasoningEffort")
            .or_else(|| read_projection_value(proj_val, "effort"))
        {
            let eff = eff_proj
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    extract_str_from_keys(eff_proj, &["currentValue", "value", "effort", "reasoningEffort"])
                });
            if let Some(e) = eff {
                state.effort = Some(e.to_string());
            }
        }
    }

    if let Some(perm) = read_projection_value(proj_val, "permissions") {
        let cur = perm
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| extract_str_from_keys(perm, &["currentValue", "value", "mode"]));
        if let Some(c) = cur {
            state.mode = Some(c.to_string());
        }
    }

    state
}

pub(crate) fn parse_dsh_running_from_state(val: &serde_json::Value) -> Option<bool> {
    for ptr in ["/running", "/state/running", "/isRunning", "/state/isRunning"] {
        if let Some(b) = val.pointer(ptr).and_then(|v| v.as_bool()) {
            return Some(b);
        }
    }
    for ptr in ["/status", "/state/status", "/runState", "/state/runState"] {
        if let Some(s) = val.pointer(ptr).and_then(|v| v.as_str()) {
            match s.trim().to_ascii_lowercase().as_str() {
                "running" | "in_progress" | "thinking" | "streaming" | "working" | "busy" => {
                    return Some(true);
                }
                "idle" | "completed" | "done" | "input-required" | "stopped" | "error" => {
                    return Some(false);
                }
                _ => {}
            }
        }
    }
    None
}

pub(crate) fn parse_dsh_running_from_session_list(
    list_val: &serde_json::Value,
    session_id: &str,
) -> Option<bool> {
    let target = session_id.trim();
    if target.is_empty() {
        return None;
    }
    let items = list_val.get("items").and_then(|v| v.as_array())?;
    for item in items {
        let sid = item
            .get("sessionId")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or("");
        if sid == target {
            if let Some(b) = parse_dsh_running_from_state(item) {
                return Some(b);
            }
            return Some(false);
        }
    }
    None
}

fn has_active_dsh_turn_for_session(session_id: &str) -> bool {
    let target = session_id.trim();
    if target.is_empty() {
        return false;
    }
    let Ok(map) = active_dsh_turns().lock() else {
        return false;
    };
    map.values().any(|turn| {
        if turn.cancelled.load(Ordering::Acquire) {
            return false;
        }
        turn.session_id
            .lock()
            .map(|sid| sid.trim() == target)
            .unwrap_or(false)
    })
}

pub fn is_dsh_session_running(preferred_url: Option<&str>, session_id: &str) -> bool {
    let sid = session_id.trim();
    if sid.is_empty() || sid == "__new__" {
        return false;
    }
    if has_active_dsh_turn_for_session(sid) {
        return true;
    }
    if collect_live_dsh_launch_candidates(preferred_url).is_empty() {
        return false;
    }
    if let Ok((_, url, val)) = call_dsh_rpc_smart(
        preferred_url,
        "session/state",
        serde_json::json!({ "request": { "sessionId": sid } }),
    ) {
        if let Some(running) = parse_dsh_running_from_state(&val) {
            return running;
        }
        if let Ok((_, _, list_val)) = call_dsh_rpc_smart(
            Some(&url),
            "session/list",
            serde_json::json!({ "_request": {} }),
        ) {
            if let Some(running) = parse_dsh_running_from_session_list(&list_val, sid) {
                return running;
            }
        }
    }
    false
}

pub fn load_dsh_session_state(preferred_url: Option<&str>, session_id: &str) -> HarnessSessionState {
    let sid = session_id.trim();
    if sid.is_empty() || sid == "__new__" {
        return HarnessSessionState {
            harness: "dsh".to_string(),
            session_id: String::new(),
            read_only_in_desktop: false,
            source_note: "新建对话：模型与权限将在建会话及发送时实时同步至 DSH".to_string(),
            ..Default::default()
        };
    }
    if collect_live_dsh_launch_candidates(preferred_url).is_empty() {
        return HarnessSessionState {
            harness: "dsh".to_string(),
            session_id: sid.to_string(),
            read_only_in_desktop: false,
            source_note: "未连接到 DeepSeek Harness".to_string(),
            ..Default::default()
        };
    }

    match call_dsh_rpc_smart(
        preferred_url,
        "session/projections",
        serde_json::json!({ "request": { "sessionId": sid } }),
    ) {
        Ok((_p, url, val)) if !val.is_null() => {
            let mut st = parse_dsh_session_state_from_projections(sid, &val);
            let ms_raw = read_projection_value(&val, "modelSelection")
                .map(|v| v.to_string())
                .unwrap_or_else(|| "<missing>".to_string());
            log::info!(
                "[DSH-SESSION-DIAG] session/projections sid={sid} raw_modelSelection={ms_raw} parsed_model={:?} parsed_effort={:?} parsed_mode={:?}",
                st.model,
                st.effort,
                st.mode
            );
            // Fallback: if session/projections did not populate modelSelection, inspect session/state (#11)
            let mut parsed_running: Option<bool> = None;
            if st.model.is_none() || st.effort.is_none() {
                if let Ok((_, _, state_val)) = call_dsh_rpc_smart(
                    Some(&url),
                    "session/state",
                    serde_json::json!({ "request": { "sessionId": sid } }),
                ) {
                    if !state_val.is_null() {
                        parsed_running = parse_dsh_running_from_state(&state_val);
                        let fallback = parse_dsh_session_state_from_projections(sid, &state_val);
                        log::info!(
                            "[DSH-SESSION-DIAG] session/state fallback sid={sid} model={:?} effort={:?} mode={:?}",
                            fallback.model,
                            fallback.effort,
                            fallback.mode
                        );
                        if st.model.is_none() {
                            st.model = fallback.model;
                        }
                        if st.effort.is_none() {
                            st.effort = fallback.effort;
                        }
                        if st.mode.is_none() {
                            st.mode = fallback.mode;
                        }
                    }
                }
            }
            st.running = parsed_running
                .unwrap_or_else(|| is_dsh_session_running(Some(&url), sid));
            st
        }
        _ => HarnessSessionState {
            harness: "dsh".to_string(),
            session_id: sid.to_string(),
            read_only_in_desktop: false,
            source_note: "已连接 DeepSeek Harness（实时双向同步）".to_string(),
            ..Default::default()
        },
    }
}

fn split_dsh_model_route(raw: &str) -> Option<(String, String)> {
    let trimmed = raw.trim();
    let (p, m) = trimmed.split_once("::")?;
    let p = p.trim();
    let m = m.trim();
    if p.is_empty() || m.is_empty() {
        return None;
    }
    Some((p.to_string(), m.to_string()))
}

pub fn sync_dsh_prefs(
    preferred_url: Option<&str>,
    session_id: Option<&str>,
    model: Option<&str>,
    effort: Option<&str>,
    mode: Option<&str>,
) -> Result<HarnessSessionState, String> {
    if collect_live_dsh_launch_candidates(preferred_url).is_empty() {
        return Err("未检测到运行中的 DeepSeek Harness，无法同步设置".to_string());
    }
    let sid = session_id
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "__new__");

    let Some(sid) = sid else {
        return Ok(HarnessSessionState {
            harness: "dsh".to_string(),
            session_id: String::new(),
            model: model.map(|s| s.to_string()),
            effort: effort.map(|s| s.to_string()),
            mode: mode.map(|s| s.to_string()),
            read_only_in_desktop: false,
            source_note: "已暂存，新建对话并发送时将实时同步至 DeepSeek Harness".to_string(),
            ..Default::default()
        });
    };

    let mut synced_parts = Vec::new();
    if let Some(raw_model) = model {
        if let Some((provider, model_id)) = split_dsh_model_route(raw_model) {
            let mut req = serde_json::json!({
                "sessionId": sid,
                "provider": provider,
                "model": model_id,
            });
            if let Some(eff) = effort.map(str::trim).filter(|s| !s.is_empty()) {
                req["reasoningEffort"] = serde_json::json!(eff);
            }
            call_dsh_rpc_smart(preferred_url, "session/selectModel", serde_json::json!({ "request": req }))?;
            synced_parts.push("模型/思考等级");
        }
    }

    if let Some(preset) = mode.map(str::trim).filter(|s| !s.is_empty()) {
        call_dsh_rpc_smart(
            preferred_url,
            "permissionPresets/set",
            serde_json::json!({
                "request": {
                    "sessionId": sid,
                    "preset": preset,
                }
            }),
        )?;
        synced_parts.push("权限预设");
    }

    let mut state = load_dsh_session_state(preferred_url, sid);
    if !synced_parts.is_empty() {
        state.source_note = format!("已实时同步至 DeepSeek Harness（{}）", synced_parts.join(" + "));
    }
    Ok(state)
}

pub fn create_dsh_workspace(preferred_url: Option<&str>, path: &str) -> Result<String, String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("工作区路径不能为空".to_string());
    }
    let (_port, _url, val) = call_dsh_rpc_smart(
        preferred_url,
        "workspace/create",
        serde_json::json!({ "request": { "path": trimmed } }),
    )?;
    let ws_id = val
        .pointer("/workspace/workspaceId")
        .and_then(|v| v.as_str())
        .unwrap_or(trimmed)
        .to_string();
    Ok(ws_id)
}

/// Registers `path` as a Workspace and returns its id.
///
/// `workspace/create` is idempotent: an existing Workspace over the same directory is returned with
/// `created: false`, so calling it before every session creation costs one round trip and no state.
fn ensure_dsh_workspace(preferred_url: Option<&str>, path: &str) -> Result<String, String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("工作区路径不能为空".to_string());
    }
    let (_port, _url, val) = call_dsh_rpc_smart(
        preferred_url,
        "workspace/create",
        serde_json::json!({ "request": { "path": trimmed } }),
    )?;
    val.pointer("/workspace/workspaceId")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .ok_or_else(|| "DSH workspace/create 未返回 workspaceId".to_string())
}

/// Creates a Session that belongs to the Workspace covering `cwd`.
///
/// `session/create` accepts either `cwd` or `workspaceId`, and they are NOT equivalent: a Session
/// created with `cwd` owns that directory but joins no Workspace, so the harness sidebar files it
/// under "未分组" instead of the project folder. Naming the Workspace is what makes a session created
/// from the bar appear next to the ones the GUI created itself.
pub fn create_dsh_session(
    preferred_url: Option<&str>,
    cwd: Option<&str>,
    title: Option<&str>,
) -> Result<String, String> {
    let map = match cwd.map(str::trim).filter(|s| !s.is_empty()) {
        Some(dir) => match ensure_dsh_workspace(preferred_url, dir) {
            Ok(workspace_id) => {
                let mut m = serde_json::Map::new();
                m.insert("workspaceId".to_string(), serde_json::json!(workspace_id));
                m
            }
            // A Workspace cannot be resolved (missing directory, older host): fall back to the
            // directory so the session is still created, just ungrouped.
            Err(err) => {
                log::warn!("DSH workspace resolve failed for {dir}: {err}; creating by cwd");
                let mut m = serde_json::Map::new();
                m.insert("cwd".to_string(), serde_json::json!(dir));
                m
            }
        },
        None => serde_json::Map::new(),
    };
    let req = serde_json::Value::Object(map);
    let (_port, launch_url, val) = call_dsh_rpc_smart(
        preferred_url,
        "session/create",
        serde_json::json!({ "request": req }),
    )?;
    let sid = val
        .get("sessionId")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .ok_or_else(|| "DSH session/create 未返回 sessionId".to_string())?;
    if let Some(t) = title.map(str::trim).filter(|s| !s.is_empty()) {
        if let Err(err) = call_dsh_rpc_smart(
            Some(&launch_url),
            "session/rename",
            serde_json::json!({ "request": { "sessionId": sid, "title": t } }),
        ) {
            log::warn!("DSH session/rename failed for {sid}: {err}");
        }
    }
    Ok(sid)
}

/// Archives an existing DSH session via `workspace/archiveSession`.
pub fn archive_dsh_session(preferred_url: Option<&str>, session_id: &str) -> Result<(), String> {
    let sid = session_id.trim();
    if sid.is_empty() || sid == "__new__" {
        return Ok(());
    }
    call_dsh_rpc_smart(
        preferred_url,
        "workspace/archiveSession",
        serde_json::json!({ "request": { "sessionId": sid, "stopActivity": true } }),
    )?;
    Ok(())
}

pub fn cancel_dsh_turn(turn_id: &str) -> bool {
    let entry = active_dsh_turns()
        .lock()
        .ok()
        .and_then(|m| m.get(turn_id).cloned());
    let Some(active) = entry else {
        return false;
    };
    active.cancelled.store(true, Ordering::Release);
    let sid = active
        .session_id
        .lock()
        .ok()
        .map(|s| s.clone())
        .unwrap_or_default();
    if !sid.is_empty() {
        let launch_url = active
            .launch_url
            .lock()
            .ok()
            .map(|u| u.clone())
            .unwrap_or_default();
        std::thread::spawn(move || {
            let _ = call_dsh_rpc_smart(
                (!launch_url.trim().is_empty()).then_some(launch_url.as_str()),
                "session/cancel",
                serde_json::json!({ "request": { "sessionId": sid } }),
            );
        });
    }
    true
}

/// Where a DSH turn is addressed.
///
/// These two fields are both `Option<String>` and mean very different things — one selects an
/// existing conversation, the other names the directory a new conversation should be created in —
/// so they travel as a named struct. Positional arguments of the same type previously let a caller
/// swap them, which addressed prompts to a path and left the real session untouched.
#[derive(Debug, Clone, Default)]
pub struct DshTurnTarget {
    pub session_id: Option<String>,
    pub cwd: Option<String>,
    pub title: Option<String>,
}

#[allow(clippy::too_many_arguments)]
pub fn start_dsh_turn(
    app: AppHandle,
    preferred_url: Option<String>,
    turn_id: String,
    target: DshTurnTarget,
    model: Option<String>,
    effort: Option<String>,
    mode: Option<String>,
    attachments: Vec<TurnAttachment>,
    prompt: String,
) -> Result<(), String> {
    let cancelled = Arc::new(AtomicBool::new(false));
    let active = Arc::new(ActiveDshTurn {
        session_id: Mutex::new(target.session_id.clone().unwrap_or_default()),
        launch_url: Mutex::new(preferred_url.clone().unwrap_or_default()),
        cancelled: cancelled.clone(),
    });
    if let Ok(mut map) = active_dsh_turns().lock() {
        map.insert(turn_id.clone(), active.clone());
    }

    std::thread::spawn(move || {
        let res = (|| -> Result<(), String> {
            // Verify/failover across all candidate tokens in worker thread so UI invoke never stalls!
            let (_port, launch_url, _) = call_dsh_rpc_smart(
                preferred_url.as_deref(),
                "session/list",
                serde_json::json!({ "_request": {} }),
            )?;
            if let Ok(mut guard) = active.launch_url.lock() {
                *guard = launch_url.clone();
            }

            // 1. Resolve or create session
            let sid = match target
                .session_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty() && *s != "__new__")
            {
                Some(existing) => existing.to_string(),
                None => {
                    let created = create_dsh_session(
                        Some(&launch_url),
                        target.cwd.as_deref(),
                        target.title.as_deref(),
                    )?;
                    push_harness_event_to_bar(
                        &app,
                        &HarnessStreamEvent {
                            turn_id: turn_id.clone(),
                            harness: "dsh".to_string(),
                            kind: "session".to_string(),
                            session_id: Some(created.clone()),
                            text: None,
                            tool_name: None,
                            error: None,
                        },
                    );
                    created
                }
            };
            if let Ok(mut guard) = active.session_id.lock() {
                *guard = sid.clone();
            }

            // 2. Apply model + reasoning effort + permission preset before prompting
            if let Some(raw_model) = model.as_deref() {
                if let Some((provider, model_id)) = split_dsh_model_route(raw_model) {
                    let mut req = serde_json::json!({
                        "sessionId": sid,
                        "provider": provider,
                        "model": model_id,
                    });
                    if let Some(eff) = effort.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                        req["reasoningEffort"] = serde_json::json!(eff);
                    }
                    let _ = call_dsh_rpc(
                        &launch_url,
                        "session/selectModel",
                        serde_json::json!({ "request": req }),
                    );
                }
            }
            if let Some(preset) = mode.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                let _ = call_dsh_rpc(
                    &launch_url,
                    "permissionPresets/set",
                    serde_json::json!({
                        "request": {
                            "sessionId": sid,
                            "preset": preset,
                        }
                    }),
                );
            }

            // 3. Read current cursor so wait() captures only this turn's new records
            let mut cursor = call_dsh_rpc(
                &launch_url,
                "session/state",
                serde_json::json!({ "request": { "sessionId": sid } }),
            )
            .ok()
            .and_then(|v| v.get("cursor").and_then(|c| c.as_i64()))
            .unwrap_or(0);

            // 4. Submit prompt (respect early cancel before network RPC)
            if cancelled.load(Ordering::Acquire) {
                push_harness_event_to_bar(
                    &app,
                    &HarnessStreamEvent {
                        turn_id: turn_id.clone(),
                        harness: "dsh".to_string(),
                        kind: "completed".to_string(),
                        session_id: Some(sid.clone()),
                        text: Some("已取消当前轮次".to_string()),
                        tool_name: None,
                        error: None,
                    },
                );
                return Ok(());
            }
            let full_prompt = build_prompt_with_file_attachments(&prompt, &attachments, true);
            let request_id = next_rpc_id();
            call_dsh_rpc(
                &launch_url,
                "session/prompt",
                serde_json::json!({
                    "request": {
                        "requestId": request_id,
                        "sessionId": sid,
                        "mode": "queue",
                        "content": [{ "type": "text", "text": full_prompt }],
                    }
                }),
            )?;

            // 5. Wait & stream assistant output chunks until idle / input-required / cancelled
            let started = Instant::now();
            let mut accumulated = String::new();
            let mut seen_seqs: HashSet<i64> = HashSet::new();

            loop {
                if cancelled.load(Ordering::Acquire) {
                    push_harness_event_to_bar(
                        &app,
                        &HarnessStreamEvent {
                            turn_id: turn_id.clone(),
                            harness: "dsh".to_string(),
                            kind: "completed".to_string(),
                            session_id: Some(sid.clone()),
                            text: Some(if accumulated.is_empty() {
                                "已取消当前轮次".to_string()
                            } else {
                                accumulated.clone()
                            }),
                            tool_name: None,
                            error: None,
                        },
                    );
                    return Ok(());
                }
                if started.elapsed() > Duration::from_secs(600) {
                    return Err("DeepSeek Harness 响应超时（超过 10 分钟）".to_string());
                }

                let wait_val = call_dsh_rpc_with_timeout(
                    &launch_url,
                    "session/wait",
                    serde_json::json!({
                        "request": {
                            "sessionId": sid,
                            "timeoutMs": 6000,
                            "afterSeq": cursor,
                            "maxMessages": 20,
                        }
                    }),
                    Duration::from_secs(12),
                )?;

                if let Some(new_cursor) = wait_val
                    .pointer("/state/cursor")
                    .and_then(|v| v.as_i64())
                {
                    if new_cursor > cursor {
                        cursor = new_cursor;
                    }
                }

                // `output.records` is newest-first per DSH SessionWaitOutput contract
                if let Some(records) = wait_val
                    .pointer("/output/records")
                    .and_then(|v| v.as_array())
                {
                    for rec in records.iter().rev() {
                        let ev = rec.get("event").unwrap_or(rec);
                        let seq = ev.get("seq").and_then(|v| v.as_i64()).unwrap_or(-1);
                        if seq >= 0 && !seen_seqs.insert(seq) {
                            continue;
                        }
                        if ev.get("type").and_then(|v| v.as_str()) == Some("assistant/message") {
                            let text = ev
                                .pointer("/data/message/content")
                                .or_else(|| ev.pointer("/data/content"))
                                .map(extract_content_blocks_text)
                                .unwrap_or_default();
                            if !text.is_empty() {
                                if !accumulated.is_empty() {
                                    accumulated.push_str("\n\n");
                                }
                                accumulated.push_str(&text);
                                push_harness_event_to_bar(
                                    &app,
                                    &HarnessStreamEvent {
                                        turn_id: turn_id.clone(),
                                        harness: "dsh".to_string(),
                                        kind: "replace".to_string(),
                                        session_id: Some(sid.clone()),
                                        text: Some(accumulated.clone()),
                                        tool_name: None,
                                        error: None,
                                    },
                                );
                            }
                        }
                    }
                }

                let reason = wait_val
                    .get("reason")
                    .and_then(|v| v.as_str())
                    .unwrap_or("timeout");
                match reason {
                    "idle" => {
                        push_harness_event_to_bar(
                            &app,
                            &HarnessStreamEvent {
                                turn_id: turn_id.clone(),
                                harness: "dsh".to_string(),
                                kind: "completed".to_string(),
                                session_id: Some(sid.clone()),
                                text: Some(accumulated),
                                tool_name: None,
                                error: None,
                            },
                        );
                        return Ok(());
                    }
                    "input-required" => {
                        let note = if accumulated.is_empty() {
                            "DeepSeek Harness 正在等待审批或提问确认，请在 DSH 界面处理。".to_string()
                        } else {
                            format!("{accumulated}\n\n> DeepSeek Harness 正在等待审批或提问确认，请在 DSH 界面处理。")
                        };
                        push_harness_event_to_bar(
                            &app,
                            &HarnessStreamEvent {
                                turn_id: turn_id.clone(),
                                harness: "dsh".to_string(),
                                kind: "completed".to_string(),
                                session_id: Some(sid.clone()),
                                text: Some(note),
                                tool_name: None,
                                error: None,
                            },
                        );
                        return Ok(());
                    }
                    _ => {
                        // Still running, keep waiting
                    }
                }
            }
        })();

        if let Err(err) = res {
            // The bar only renders this in the UI; recording it here is what makes a failed send
            // diagnosable after the fact, since the host never logs a prompt it did not accept.
            log::warn!("DSH turn {turn_id} failed: {err}");
            push_harness_event_to_bar(
                &app,
                &HarnessStreamEvent {
                    turn_id: turn_id.clone(),
                    harness: "dsh".to_string(),
                    kind: "error".to_string(),
                    session_id: None,
                    text: None,
                    tool_name: None,
                    error: Some(err),
                },
            );
        }

        if let Ok(mut map) = active_dsh_turns().lock() {
            map.remove(&turn_id);
        }
    });

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_cookie_pairs_from_set_cookie_headers_and_prioritizes_v1_root_token_exchange() {
        let headers = vec![
            "dsh_sess_abc=token123.sig; Path=/; HttpOnly; SameSite=Lax".to_string(),
            "dsh_old=; Max-Age=0; Path=/".to_string(),
        ];
        assert_eq!(
            extract_cookie_header_from_set_cookies(&headers),
            "dsh_sess_abc=token123.sig"
        );

        let endpoints = build_token_exchange_endpoints("http://127.0.0.1:3080", "SAN_gAsn+1");
        assert_eq!(
            endpoints[0],
            "http://127.0.0.1:3080/?token=SAN_gAsn%2B1"
        );
        assert_eq!(
            endpoints[1],
            "http://127.0.0.1:3080/connect?token=SAN_gAsn%2B1&interactions=none"
        );
    }

    #[test]
    fn parses_multi_provider_dsh_model_catalog_and_permission_presets() {
        let mc = serde_json::json!({
            "default": {
                "provider": "deepseek",
                "model": "deepseek-reasoner",
                "reasoningEffort": "high"
            },
            "groups": [
                {
                    "id": "deepseek",
                    "name": "DeepSeek 官方",
                    "models": [
                        {
                            "id": "deepseek-reasoner",
                            "name": "DeepSeek R1",
                            "description": "深度推理模型",
                            "reasoning": {
                                "defaultEffort": "high",
                                "efforts": [
                                    { "id": "low", "name": "低", "description": "轻量推理" },
                                    { "id": "high", "name": "高", "description": "深度推理" }
                                ]
                            }
                        },
                        {
                            "id": "deepseek-chat",
                            "name": "DeepSeek V3",
                            "description": "日常对话"
                        }
                    ]
                },
                {
                    "id": "openrouter",
                    "name": "OpenRouter 聚合",
                    "models": [
                        {
                            "id": "anthropic/claude-opus-4",
                            "name": "Claude Opus 4",
                            "reasoning": {
                                "defaultEffort": "medium",
                                "efforts": [
                                    { "id": "medium", "name": "中" },
                                    { "id": "max", "name": "最大" }
                                ]
                            }
                        }
                    ]
                }
            ],
            "failures": []
        });
        let pc = serde_json::json!({
            "defaultPreset": "workspace-write",
            "options": [
                { "value": "read-only", "name": "read-only", "description": "仅读不写" },
                { "value": "workspace-write", "name": "工作区可写", "description": "工作区内可写" },
                { "value": "full-access", "name": "full-access", "description": "完全访问" }
            ]
        });

        let opts = parse_dsh_options_from_catalogs(Some(&mc), Some(&pc));
        assert!(opts.connected);
        assert_eq!(opts.models.len(), 3);
        assert_eq!(opts.default_model, "deepseek::deepseek-reasoner");
        assert_eq!(opts.default_effort, "high");
        assert_eq!(opts.default_mode, "workspace-write");
        assert_eq!(opts.modes.len(), 3);
        assert_eq!(opts.modes[0].label, "只读模式");
        assert_eq!(opts.modes[2].label, "完全访问");

        let r1_meta = opts.model_meta.get("deepseek::deepseek-reasoner").unwrap();
        assert_eq!(r1_meta.provider_name.as_deref(), Some("DeepSeek 官方"));
        assert_eq!(r1_meta.efforts, vec!["low", "high"]);

        let or_meta = opts
            .model_meta
            .get("openrouter::anthropic/claude-opus-4")
            .unwrap();
        assert_eq!(or_meta.provider_name.as_deref(), Some("OpenRouter 聚合"));
        assert_eq!(or_meta.efforts, vec!["medium", "max"]);
    }

    #[test]
    fn parses_dsh_session_list_and_projections_and_messages() {
        let list = serde_json::json!({
            "items": [
                {
                    "sessionId": "sess-1",
                    "updatedAt": 1700000002000i64,
                    "running": false,
                    "blank": false,
                    "cwd": "D:\\Projects\\ATP",
                    "projections": {
                        "title": "重构 DSH 接入",
                        "workingDirectory": "D:\\Projects\\ATP"
                    }
                },
                {
                    "sessionId": "sess-sub",
                    "parentSessionId": "sess-1",
                    "updatedAt": 1700000003000i64,
                    "running": false,
                    "blank": false
                }
            ]
        });
        let groups = parse_dsh_catalog_from_session_list(&list);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].label, "ATP");
        assert_eq!(groups[0].convs.len(), 1);
        assert_eq!(groups[0].convs[0].title, "重构 DSH 接入");

        let proj = serde_json::json!({
            "kind": "sequenced",
            "values": {
                "modelSelection": {
                    "provider": "openrouter",
                    "model": "deepseek/r1",
                    "reasoningEffort": "max"
                },
                "permissions": {
                    "currentValue": "workspace-write"
                }
            }
        });
        let st = parse_dsh_session_state_from_projections("sess-1", &proj);
        assert_eq!(st.model.as_deref(), Some("openrouter::deepseek/r1"));
        assert_eq!(st.effort.as_deref(), Some("max"));
        assert_eq!(st.mode.as_deref(), Some("workspace-write"));

        let records = vec![
            serde_json::json!({
                "type": "event",
                "event": {
                    "type": "user/message",
                    "seq": 1,
                    "data": { "content": [{ "type": "text", "text": "你好 DSH" }] }
                }
            }),
            serde_json::json!({
                "type": "event",
                "event": {
                    "type": "assistant/message",
                    "seq": 2,
                    "data": { "message": { "content": [{ "type": "thinking", "text": "思考..." }, { "type": "text", "text": "你好！我可以帮你。" }] } }
                }
            }),
        ];
        let msgs = parse_dsh_messages_from_records(&records);
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0].role, "user");
        assert_eq!(msgs[0].text, "你好 DSH");
        assert_eq!(msgs[1].role, "assistant");
        assert_eq!(msgs[1].text, "你好！我可以帮你。");
    }

    #[test]
    fn filters_archived_deleted_dsh_sessions_and_deleted_workspaces() {
        let list = serde_json::json!({
            "items": [
                {
                    "sessionId": "active-1",
                    "updatedAt": 1700000005000i64,
                    "cwd": "D:\\Projects\\Live",
                    "projections": { "title": "正常对话", "workingDirectory": "D:\\Projects\\Live" }
                },
                {
                    "sessionId": "arch-1",
                    "updatedAt": 1700000004000i64,
                    "archived": true,
                    "cwd": "D:\\Projects\\Live",
                    "projections": { "title": "已归档对话", "workingDirectory": "D:\\Projects\\Live" }
                },
                {
                    "sessionId": "del-1",
                    "updatedAt": 1700000003000i64,
                    "deletedAt": 1700000003500i64,
                    "cwd": "D:\\Projects\\Live",
                    "projections": { "title": "已删除对话", "workingDirectory": "D:\\Projects\\Live" }
                },
                {
                    "sessionId": "dead-ws-1",
                    "updatedAt": 1700000002000i64,
                    "cwd": "D:\\Projects\\DeletedWs",
                    "projections": { "title": "旧工作区对话", "workingDirectory": "D:\\Projects\\DeletedWs" }
                }
            ]
        });
        let active_ws = vec![("D:\\Projects\\Live".to_string(), "Live".to_string())];
        let groups =
            parse_dsh_catalog_from_session_list_with_workspaces(&list, Some(&active_ws));
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].label, "Live");
        assert_eq!(groups[0].convs.len(), 1);
        assert_eq!(groups[0].convs[0].id, "active-1");
    }

    #[test]
    fn parses_nested_dsh_model_selection_current_value_shape() {
        let proj = serde_json::json!({
            "values": {
                "modelSelection": {
                    "currentValue": {
                        "providerId": "deepseek",
                        "modelId": "deepseek-reasoner",
                        "effort": "high"
                    }
                },
                "permissions": {
                    "currentValue": "full-access"
                }
            }
        });
        let st = parse_dsh_session_state_from_projections("sess-nested", &proj);
        assert_eq!(st.model.as_deref(), Some("deepseek::deepseek-reasoner"));
        assert_eq!(st.effort.as_deref(), Some("high"));
        assert_eq!(st.mode.as_deref(), Some("full-access"));
    }

    #[test]
    fn parses_dsh_running_flags_from_state_and_session_list() {
        assert_eq!(
            parse_dsh_running_from_state(&serde_json::json!({ "running": true })),
            Some(true)
        );
        assert_eq!(
            parse_dsh_running_from_state(&serde_json::json!({ "state": { "running": false } })),
            Some(false)
        );
        assert_eq!(
            parse_dsh_running_from_state(&serde_json::json!({ "state": { "status": "thinking" } })),
            Some(true)
        );
        assert_eq!(
            parse_dsh_running_from_state(&serde_json::json!({ "status": "idle" })),
            Some(false)
        );
        assert_eq!(parse_dsh_running_from_state(&serde_json::json!({})), None);

        let list = serde_json::json!({
            "items": [
                { "sessionId": "s-busy", "running": true },
                { "sessionId": "s-idle", "running": false }
            ]
        });
        assert_eq!(parse_dsh_running_from_session_list(&list, "s-busy"), Some(true));
        assert_eq!(parse_dsh_running_from_session_list(&list, "s-idle"), Some(false));
        assert_eq!(parse_dsh_running_from_session_list(&list, "s-missing"), None);
    }

    #[test]
    fn keeps_persisted_dsh_sessions_with_agent_available_false_and_groups_by_workspace_registry() {
        let workspace_json = serde_json::json!({
            "unit": { "name": "workspace", "version": 2 },
            "global": {
                "initialized": true,
                "workspaceIds": ["ws-1", "ws-2", "ws-empty"],
                "archivedSessionIds": ["sess-arch-1", "sess-ungrouped-arch"],
                "pinnedSessionIds": ["sess-a-pinned"]
            },
            "tables": {
                "workspaces": {
                    "ws-1": {
                        "path": "D:\\Projects\\Deepseek-Harness\\DSH-Oss-Research-and-Deployments",
                        "title": "开源项目调研部署",
                        "sessionIds": ["sess-a-pinned", "sess-a-newer", "sess-arch-1", "sess-blank-1"]
                    },
                    "ws-2": {
                        "path": "D:\\Projects\\DSH-Workspace\\Solidworks",
                        "title": "Solidworks",
                        "sessionIds": ["sess-b-live", "sess-sub-1", "sess-side-1"]
                    },
                    "ws-empty": {
                        "path": "D:\\Projects\\DSH-Workspace\\EmptyProj",
                        "title": "EmptyProj",
                        "sessionIds": ["sess-gone-from-disk"]
                    }
                }
            }
        });

        let reg = parse_dsh_workspace_registry_json(&workspace_json).expect("valid registry");
        let list = serde_json::json!({
            "items": [
                {
                    "sessionId": "sess-a-pinned",
                    "updatedAt": 1000i64,
                    "agentAvailable": false,
                    "blank": false,
                    "cwd": "D:\\Projects\\Deepseek-Harness\\DSH-Oss-Research-and-Deployments",
                    "projections": { "title": "置顶历史会话" }
                },
                {
                    "sessionId": "sess-a-newer",
                    "updatedAt": 9000i64,
                    "agentAvailable": false,
                    "blank": false,
                    "cwd": "D:\\Projects\\Deepseek-Harness\\DSH-Oss-Research-and-Deployments",
                    "projections": { "title": "较新历史会话" }
                },
                {
                    "sessionId": "sess-arch-1",
                    "updatedAt": 9500i64,
                    "agentAvailable": false,
                    "blank": false,
                    "cwd": "D:\\Projects\\Deepseek-Harness\\DSH-Oss-Research-and-Deployments",
                    "projections": { "title": "已归档工作区会话" }
                },
                {
                    "sessionId": "sess-blank-1",
                    "updatedAt": 9600i64,
                    "agentAvailable": false,
                    "blank": true,
                    "cwd": "D:\\Projects\\Deepseek-Harness\\DSH-Oss-Research-and-Deployments"
                },
                {
                    "sessionId": "sess-b-live",
                    "updatedAt": 5000i64,
                    "agentAvailable": true,
                    "blank": false,
                    "cwd": "D:\\Projects\\DSH-Workspace\\Solidworks",
                    "projections": { "title": "当前活跃会话" }
                },
                {
                    "sessionId": "sess-sub-1",
                    "parentSessionId": "sess-b-live",
                    "updatedAt": 8000i64,
                    "agentAvailable": false,
                    "blank": false
                },
                {
                    "sessionId": "sess-side-1",
                    "origin": "side",
                    "updatedAt": 8100i64,
                    "agentAvailable": false,
                    "blank": false
                },
                {
                    "sessionId": "sess-ungrouped-vis",
                    "updatedAt": 3000i64,
                    "agentAvailable": false,
                    "blank": false,
                    "cwd": "C:\\AI\\eval\\wt-maxun",
                    "projections": { "title": "未归属工作区的孤立会话" }
                },
                {
                    "sessionId": "sess-ungrouped-arch",
                    "updatedAt": 9999i64,
                    "agentAvailable": false,
                    "blank": false,
                    "cwd": "C:\\AI\\eval\\wt-maxun",
                    "projections": { "title": "未归属且已归档" }
                }
            ]
        });

        let groups = parse_dsh_catalog_from_session_list_with_registry(&list, Some(&reg), None);
        assert_eq!(groups.len(), 4);

        // Order and custom title preserved from workspace.json
        assert_eq!(groups[0].label, "开源项目调研部署");
        assert_eq!(groups[0].convs.len(), 2);
        // Pinned leads ahead of newer updatedAt
        assert_eq!(groups[0].convs[0].id, "sess-a-pinned");
        assert_eq!(groups[0].convs[1].id, "sess-a-newer");

        assert_eq!(groups[1].label, "Solidworks");
        assert_eq!(groups[1].convs.len(), 1);
        assert_eq!(groups[1].convs[0].id, "sess-b-live");

        // Empty registered workspace preserved
        assert_eq!(groups[2].label, "EmptyProj");
        assert!(groups[2].convs.is_empty());

        // Trailing ungrouped group carries only unowned non-archived visible sessions
        assert_eq!(groups[3].workspace_id, "dsh-ungrouped");
        assert_eq!(groups[3].label, "未分组");
        assert_eq!(groups[3].path, "");
        assert_eq!(groups[3].convs.len(), 1);
        assert_eq!(groups[3].convs[0].id, "sess-ungrouped-vis");
    }

    #[test]
    fn parses_dsh_model_selection_next_and_last_used_shapes() {
        let proj_next = serde_json::json!({
            "values": {
                "modelSelection": {
                    "lastUsed": {
                        "provider": "commandcode",
                        "model": "deepseek/old-model",
                        "reasoningEffort": "low"
                    },
                    "next": {
                        "provider": "commandcode",
                        "model": "deepseek/deepseek-v4.1-flash",
                        "reasoningEffort": "high"
                    }
                }
            }
        });
        let st_next = parse_dsh_session_state_from_projections("sess-next", &proj_next);
        assert_eq!(
            st_next.model.as_deref(),
            Some("commandcode::deepseek/deepseek-v4.1-flash")
        );
        assert_eq!(st_next.effort.as_deref(), Some("high"));

        let proj_last_only = serde_json::json!({
            "values": {
                "modelSelection": {
                    "lastUsed": {
                        "provider": "commandcode",
                        "model": "deepseek/deepseek-v4.1-flash",
                        "reasoningEffort": "medium"
                    }
                }
            }
        });
        let st_last = parse_dsh_session_state_from_projections("sess-last", &proj_last_only);
        assert_eq!(
            st_last.model.as_deref(),
            Some("commandcode::deepseek/deepseek-v4.1-flash")
        );
        assert_eq!(st_last.effort.as_deref(), Some("medium"));
    }
}
