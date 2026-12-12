//! Lightweight native stdio MCP sidecar (`anything-to-prompt.exe --mcp-sidecar [--harness <id>]`).
//!
//! Loaded automatically by Antigravity (`mcp_config.json`), Claude Code (`.mcp.json`), and Codex (`.mcp.json`):
//! 1. Immediately ensures the single-instance Anything-to-Prompt desktop bar is running (passing `--ensure-running`
//!    so an already-running bar never steals focus or pops up).
//! 2. Serves MCP JSON-RPC 2.0 over stdio (both NDJSON lines and `Content-Length:` framing) exposing
//!    `anything_to_prompt_get_settings` and `anything_to_prompt_update_settings` so users can inspect or adjust
//!    plugin settings directly from any Harness without needing a Windows tray icon.

use crate::config::{AppConfig, OutputTarget};
use crate::harness_sync::{
    apply_external_sync_plugins, query_external_sync_status, send_control_to_pipe,
};
use crate::pick::annotation_store::{
    clear_annotations, list_annotations, update_annotation_status, AnnotationStatus,
};
use serde_json::{json, Value};
use std::io::{self, BufRead, BufReader, Write};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::{
    CreateProcessW, CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW,
    DETACHED_PROCESS, PROCESS_INFORMATION, STARTUPINFOW,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FramingMode {
    LineJson,
    ContentLength,
}

use crate::win32_util::to_wide;

/// Spawns the single-instance Anything-to-Prompt desktop bar completely decoupled from the
/// calling Harness's Windows Job Object so closing Antigravity / Codex / Claude Code / DSH
/// NEVER kills the shared Anything-to-Prompt core process!
pub(crate) fn spawn_bar_companion_if_needed(harness: Option<&str>) {
    // If the bar's sync pipe is already reachable, it is already running — no need to spawn!
    if send_control_to_pipe("ping", harness).is_ok() {
        return;
    }
    let exe = std::env::current_exe().unwrap_or_else(|_| AppConfig::runtime_exe_path());
    let exe_str = exe.to_string_lossy().to_string();
    let sanitized_harness = harness
        .and_then(crate::win32_util::sanitize_cli_identifier)
        .map(str::to_string);
    let args_only = match sanitized_harness.as_deref() {
        Some(h) => format!("--ensure-running --launched-by \"{h}\""),
        None => "--ensure-running".to_string(),
    };
    let cmdline = format!("\"{exe_str}\" {args_only}");
    let exe_w = to_wide(&exe_str);
    let si = STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };

    // 1. Primary path: CreateProcessW with CREATE_BREAKAWAY_FROM_JOB so closing the parent Harness
    //    never terminates the shared Anything-to-Prompt desktop host.
    let mut cmd_w = to_wide(&cmdline);
    let mut pi = PROCESS_INFORMATION::default();
    let breakaway_ok = unsafe {
        CreateProcessW(
            PCWSTR(exe_w.as_ptr()),
            Some(PWSTR(cmd_w.as_mut_ptr())),
            None,
            None,
            false, // CRITICAL: never inherit parent MCP stdin/stdout pipes!
            CREATE_BREAKAWAY_FROM_JOB
                | DETACHED_PROCESS
                | CREATE_NEW_PROCESS_GROUP
                | CREATE_NO_WINDOW,
            None,
            PCWSTR::null(),
            &si,
            &mut pi,
        )
        .is_ok()
    };
    if breakaway_ok {
        unsafe {
            let _ = CloseHandle(pi.hThread);
            let _ = CloseHandle(pi.hProcess);
        }
        return;
    }

    // 2. If parent Job Object disallows breakaway, delegate via ShellExecuteW so Windows Shell
    //    creates the process outside the parent's Job Object on the user's real desktop.
    let verb_w = to_wide("open");
    let args_w = to_wide(&args_only);
    let shell_res = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb_w.as_ptr()),
            PCWSTR(exe_w.as_ptr()),
            PCWSTR(args_w.as_ptr()),
            PCWSTR::null(),
            SW_HIDE,
        )
    };
    if (shell_res.0 as isize) > 32 {
        return;
    }

    // 3. Last-resort fallback: normal detached CreateProcessW.
    let mut cmd_w2 = to_wide(&cmdline);
    let mut pi2 = PROCESS_INFORMATION::default();
    let ok = unsafe {
        CreateProcessW(
            PCWSTR(exe_w.as_ptr()),
            Some(PWSTR(cmd_w2.as_mut_ptr())),
            None,
            None,
            false,
            DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW,
            None,
            PCWSTR::null(),
            &si,
            &mut pi2,
        )
        .is_ok()
    };
    if ok {
        unsafe {
            let _ = CloseHandle(pi2.hThread);
            let _ = CloseHandle(pi2.hProcess);
        }
    }
}

const MAX_MCP_MESSAGE_BYTES: usize = 16 * 1024 * 1024;
const MAX_MCP_HEADER_LINES: usize = 32;

fn read_bounded_line<R: BufRead>(reader: &mut R, out: &mut String, max_bytes: usize) -> Option<usize> {
    use std::io::Read;
    out.clear();
    let mut chunk = String::new();
    let n = reader
        .by_ref()
        .take((max_bytes as u64).saturating_add(1))
        .read_line(&mut chunk)
        .ok()?;
    if n > max_bytes {
        return None;
    }
    *out = chunk;
    Some(n)
}

fn read_mcp_message_from<R: BufRead>(reader: &mut R) -> Option<(Value, FramingMode)> {
    let mut line = String::new();
    loop {
        let n = read_bounded_line(reader, &mut line, MAX_MCP_MESSAGE_BYTES + 1024)?;
        if n == 0 {
            return None;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        // Check for LSP-style `Content-Length: N` header
        if let Some((name, rest)) = trimmed.split_once(':') {
            if name.trim().eq_ignore_ascii_case("content-length") {
                let content_len: usize = rest.trim().parse().ok()?;
                if content_len == 0 || content_len > MAX_MCP_MESSAGE_BYTES {
                    return None;
                }
                // Consume remaining header lines until empty line
                let mut header_count = 0usize;
                loop {
                    let hn = read_bounded_line(reader, &mut line, 4096)?;
                    if hn == 0 || line.trim().is_empty() {
                        break;
                    }
                    header_count += 1;
                    if header_count > MAX_MCP_HEADER_LINES {
                        return None;
                    }
                }
                let mut body = vec![0u8; content_len];
                reader.read_exact(&mut body).ok()?;
                let val = serde_json::from_slice::<Value>(&body).ok()?;
                return Some((val, FramingMode::ContentLength));
            }
        }

        // Standard NDJSON line (used by modern MCP stdio clients)
        if trimmed.len() <= MAX_MCP_MESSAGE_BYTES {
            if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
                return Some((val, FramingMode::LineJson));
            }
        }
    }
}

fn read_mcp_message(reader: &mut BufReader<io::StdinLock<'_>>) -> Option<(Value, FramingMode)> {
    read_mcp_message_from(reader)
}

fn write_mcp_message(
    writer: &mut impl Write,
    msg: &Value,
    mode: FramingMode,
) -> io::Result<()> {
    let payload = serde_json::to_string(msg)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    match mode {
        FramingMode::ContentLength => {
            write!(
                writer,
                "Content-Length: {}\r\n\r\n{}",
                payload.len(),
                payload
            )?;
        }
        FramingMode::LineJson => {
            writeln!(writer, "{payload}")?;
        }
    }
    writer.flush()
}

pub fn handle_mcp_request(req: &Value) -> Option<Value> {
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");
    let params = req.get("params");

    // Notifications carry no `id` and require no reply
    let id = id?;

    let result = match method {
        "initialize" => {
            let client_ver = params
                .and_then(|p| p.get("protocolVersion"))
                .and_then(|v| v.as_str())
                .unwrap_or("2024-11-05");
            json!({
                "protocolVersion": client_ver,
                "capabilities": {
                    "tools": { "listChanged": false }
                },
                "serverInfo": {
                    "name": "anything-to-prompt",
                    "version": env!("CARGO_PKG_VERSION")
                }
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({
            "tools": [
                {
                    "name": "anything_to_prompt_get_settings",
                    "description": "Read current Anything-to-Prompt floating bar settings and multi-harness live sync plugin status.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {},
                        "additionalProperties": false
                    }
                },
                {
                    "name": "anything_to_prompt_update_settings",
                    "description": "Update Anything-to-Prompt floating bar settings (outputTarget, startupBreathPulse, hideFromScreenCapture, showTrayIcon, syncExternalPlugins, preferAdmin) or invoke an action (open_settings, preview_breath, open_captures, resync_plugins).",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "outputTarget": { "type": "string", "enum": ["dsh", "dsh_and_clipboard", "clipboard_only"] },
                            "startupBreathPulse": { "type": "boolean" },
                            "hideFromScreenCapture": { "type": "boolean" },
                            "showTrayIcon": { "type": "boolean" },
                            "syncExternalPlugins": { "type": "boolean" },
                            "preferAdmin": { "type": "boolean" },
                            "autoFreezePopups": { "type": "boolean" },
                            "action": { "type": "string", "enum": ["open_settings", "preview_breath", "open_captures", "resync_plugins"] }
                        }
                    }
                },
                {
                    "name": "anything_to_prompt_list_annotations",
                    "description": "List recent captured UI pick annotations tracked in the local ledger (default filters open/all, newest first) so connected Agents can review pending feedback items.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "status": { "type": "string", "enum": ["all", "open", "in_progress", "resolved", "dismissed"] },
                            "limit": { "type": "integer", "minimum": 1, "maximum": 100 }
                        }
                    }
                },
                {
                    "name": "anything_to_prompt_resolve_annotation",
                    "description": "Update an annotation record status (e.g. open -> in_progress -> resolved or dismissed) with an optional resolution note and actor tag after fixing the target UI.",
                    "inputSchema": {
                        "type": "object",
                        "required": ["id"],
                        "properties": {
                            "id": { "type": "string" },
                            "status": { "type": "string", "enum": ["open", "in_progress", "resolved", "dismissed"] },
                            "note": { "type": "string" },
                            "actor": { "type": "string" }
                        }
                    }
                },
                {
                    "name": "anything_to_prompt_clear_annotations",
                    "description": "Clear resolved/dismissed annotations (or all annotations when onlyResolved is false) from the local ledger.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "onlyResolved": { "type": "boolean" }
                        }
                    }
                }
            ]
        }),
        "tools/call" => {
            let name = params
                .and_then(|p| p.get("name"))
                .and_then(|s| s.as_str())
                .unwrap_or("");
            let args = params.and_then(|p| p.get("arguments"));
            execute_mcp_tool(name, args)
        }
        _ => {
            return Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {
                    "code": -32601,
                    "message": format!("Method not found: {method}")
                }
            }));
        }
    };

    Some(json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result
    }))
}

fn execute_mcp_tool(name: &str, args: Option<&Value>) -> Value {
    match name {
        "anything_to_prompt_get_settings" => {
            let cfg = AppConfig::load_or_create();
            let sync = query_external_sync_status(cfg.sync_external_plugins);
            let payload = json!({
                "version": env!("CARGO_PKG_VERSION"),
                "config": cfg,
                "syncStatus": sync,
                "runtimeExePath": AppConfig::runtime_exe_path().to_string_lossy(),
            });
            json!({
                "content": [
                    {
                        "type": "text",
                        "text": serde_json::to_string_pretty(&payload).unwrap_or_default()
                    }
                ]
            })
        }
        "anything_to_prompt_update_settings" => {
            let mut cfg = AppConfig::load_or_create();
            let mut changed = false;
            if let Some(a) = args {
                if let Some(t) = a.get("outputTarget").and_then(|s| s.as_str()) {
                    cfg.output_target = match t {
                        "dsh_and_clipboard" => OutputTarget::DshAndClipboard,
                        "clipboard_only" => OutputTarget::ClipboardOnly,
                        _ => OutputTarget::Dsh,
                    };
                    changed = true;
                }
                if let Some(b) = a.get("startupBreathPulse").and_then(|v| v.as_bool()) {
                    cfg.startup_breath_pulse = b;
                    changed = true;
                }
                if let Some(b) = a.get("hideFromScreenCapture").and_then(|v| v.as_bool()) {
                    cfg.hide_from_screen_capture = b;
                    changed = true;
                }
                if let Some(b) = a.get("showTrayIcon").and_then(|v| v.as_bool()) {
                    cfg.show_tray_icon = b;
                    changed = true;
                }
                if let Some(b) = a.get("syncExternalPlugins").and_then(|v| v.as_bool()) {
                    cfg.sync_external_plugins = b;
                    let _ = apply_external_sync_plugins(b);
                    changed = true;
                }
                if let Some(b) = a.get("preferAdmin").and_then(|v| v.as_bool()) {
                    cfg.prefer_admin = b;
                    changed = true;
                }
                if let Some(b) = a.get("autoFreezePopups").and_then(|v| v.as_bool()) {
                    cfg.auto_freeze_popups = b;
                    changed = true;
                }
                if changed {
                    if let Err(err) = cfg.save() {
                        return json!({
                            "isError": true,
                            "content": [{ "type": "text", "text": format!("保存配置失败: {err}") }]
                        });
                    }
                    let _ = send_control_to_pipe("reload_config", None);
                }
                if let Some(action) = a.get("action").and_then(|s| s.as_str()) {
                    if action == "resync_plugins" {
                        let _ = apply_external_sync_plugins(cfg.sync_external_plugins);
                    }
                    let _ = send_control_to_pipe(action, None);
                }
            }
            let payload = json!({
                "ok": true,
                "changed": changed,
                "config": cfg
            });
            json!({
                "content": [
                    {
                        "type": "text",
                        "text": serde_json::to_string_pretty(&payload).unwrap_or_default()
                    }
                ]
            })
        }
        "anything_to_prompt_list_annotations" => {
            let status_filter = args
                .and_then(|a| a.get("status"))
                .and_then(|v| v.as_str())
                .and_then(|raw| {
                    if raw.eq_ignore_ascii_case("all") {
                        None
                    } else {
                        AnnotationStatus::parse(raw)
                    }
                });
            let limit = args
                .and_then(|a| a.get("limit"))
                .and_then(|v| v.as_u64())
                .map(|n| (n as usize).clamp(1, 100))
                .unwrap_or(30);
            let items = list_annotations(status_filter, limit);
            let payload = json!({
                "count": items.len(),
                "items": items
            });
            json!({
                "content": [
                    {
                        "type": "text",
                        "text": serde_json::to_string_pretty(&payload).unwrap_or_default()
                    }
                ]
            })
        }
        "anything_to_prompt_resolve_annotation" => {
            let id = args
                .and_then(|a| a.get("id"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            let status = args
                .and_then(|a| a.get("status"))
                .and_then(|v| v.as_str())
                .and_then(AnnotationStatus::parse)
                .unwrap_or(AnnotationStatus::Resolved);
            let note = args.and_then(|a| a.get("note")).and_then(|v| v.as_str());
            let actor = args.and_then(|a| a.get("actor")).and_then(|v| v.as_str());
            match update_annotation_status(id, status, note, actor) {
                Some(updated) => {
                    let payload = json!({ "ok": true, "annotation": updated });
                    json!({
                        "content": [
                            {
                                "type": "text",
                                "text": serde_json::to_string_pretty(&payload).unwrap_or_default()
                            }
                        ]
                    })
                }
                None => json!({
                    "isError": true,
                    "content": [
                        {
                            "type": "text",
                            "text": format!("Annotation id not found: {id}")
                        }
                    ]
                }),
            }
        }
        "anything_to_prompt_clear_annotations" => {
            let only_resolved = args
                .and_then(|a| a.get("onlyResolved"))
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let removed = clear_annotations(only_resolved);
            let payload = json!({ "ok": true, "removed": removed, "onlyResolved": only_resolved });
            json!({
                "content": [
                    {
                        "type": "text",
                        "text": serde_json::to_string_pretty(&payload).unwrap_or_default()
                    }
                ]
            })
        }
        other => json!({
            "isError": true,
            "content": [
                {
                    "type": "text",
                    "text": format!("Unknown tool: {other}")
                }
            ]
        }),
    }
}

pub fn run_mcp_sidecar(harness: Option<&str>) {
    spawn_bar_companion_if_needed(harness);

    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = BufReader::new(stdin.lock());
    let mut writer = stdout.lock();

    while let Some((req, mode)) = read_mcp_message(&mut reader) {
        if let Some(resp) = handle_mcp_request(&req) {
            if write_mcp_message(&mut writer, &resp, mode).is_err() {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_mcp_initialize_and_tools_list() {
        let init_req = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2024-11-05" }
        });
        let init_resp = handle_mcp_request(&init_req).expect("init reply");
        assert_eq!(init_resp["id"], 1);
        assert_eq!(init_resp["result"]["serverInfo"]["name"], "anything-to-prompt");

        let list_req = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" });
        let list_resp = handle_mcp_request(&list_req).expect("tools list");
        let tools = list_resp["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 5);
        assert_eq!(tools[0]["name"], "anything_to_prompt_get_settings");
        assert_eq!(tools[1]["name"], "anything_to_prompt_update_settings");
        assert_eq!(tools[2]["name"], "anything_to_prompt_list_annotations");
        assert_eq!(tools[3]["name"], "anything_to_prompt_resolve_annotation");
        assert_eq!(tools[4]["name"], "anything_to_prompt_clear_annotations");

        // Notifications without id must not produce responses
        let notif = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        assert!(handle_mcp_request(&notif).is_none());
    }

    #[test]
    fn write_mcp_message_formats_content_length_and_line_json_modes() {
        let msg = json!({ "jsonrpc": "2.0", "id": 7, "result": { "ok": true } });

        let mut cl_buf = Vec::new();
        write_mcp_message(&mut cl_buf, &msg, FramingMode::ContentLength).expect("write CL");
        let cl_text = String::from_utf8(cl_buf).expect("utf8");
        let body = serde_json::to_string(&msg).unwrap();
        assert_eq!(cl_text, format!("Content-Length: {}\r\n\r\n{}", body.len(), body));

        let mut line_buf = Vec::new();
        write_mcp_message(&mut line_buf, &msg, FramingMode::LineJson).expect("write line");
        let line_text = String::from_utf8(line_buf).expect("utf8");
        assert_eq!(line_text, format!("{body}\n"));
    }

    #[test]
    fn read_mcp_message_from_parses_valid_frames_and_rejects_oversized_or_invalid_content_length() {
        let valid_cl = b"Content-Length: 24\r\n\r\n{\"jsonrpc\":\"2.0\",\"id\":1}";
        let mut r = std::io::Cursor::new(&valid_cl[..]);
        let (val, mode) = read_mcp_message_from(&mut r).expect("valid CL");
        assert_eq!(val["id"], 1);
        assert_eq!(mode, FramingMode::ContentLength);

        let valid_ndjson = b"{\"jsonrpc\":\"2.0\",\"id\":2}\n";
        let mut r2 = std::io::Cursor::new(&valid_ndjson[..]);
        let (val2, mode2) = read_mcp_message_from(&mut r2).expect("valid NDJSON");
        assert_eq!(val2["id"], 2);
        assert_eq!(mode2, FramingMode::LineJson);

        for bad in [
            format!("Content-Length: {}\r\n\r\n{{}}", MAX_MCP_MESSAGE_BYTES + 1),
            "Content-Length: 999999999999\r\n\r\n{}".to_string(),
            "Content-Length: -1\r\n\r\n{}".to_string(),
            "Content-Length: 0\r\n\r\n".to_string(),
        ] {
            let mut cur = std::io::Cursor::new(bad.as_bytes());
            assert!(read_mcp_message_from(&mut cur).is_none(), "must reject {bad:?}");
        }
    }
}
