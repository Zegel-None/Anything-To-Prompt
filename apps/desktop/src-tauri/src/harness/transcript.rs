use super::*;

pub(super) fn sanitize_safe_session_id(raw: &str) -> Option<&str> {
    let sid = raw.trim();
    if sid.is_empty() || sid.len() > 128 {
        return None;
    }
    if sid
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        Some(sid)
    } else {
        None
    }
}

pub fn load_external_messages(harness: HarnessKind, session_id: &str) -> Vec<ExternalChatMessage> {
    if session_id.trim().is_empty() {
        return Vec::new();
    }
    match harness {
        HarnessKind::Dsh => dsh_api::load_dsh_messages(None, session_id),
        HarnessKind::Antigravity => load_antigravity_transcript(session_id),
        HarnessKind::Codex => load_codex_transcript(session_id),
        HarnessKind::ClaudeCode => load_claude_code_transcript(session_id),
    }
}

pub(super) fn strip_antigravity_user_wrappers(raw: &str) -> String {
    let text = raw.trim();
    if let (Some(start), Some(end)) = (text.find("<USER_REQUEST>"), text.find("</USER_REQUEST>")) {
        let inner = &text[start + "<USER_REQUEST>".len()..end];
        return inner.trim().to_string();
    }
    text.to_string()
}

fn looks_like_uuid(token: &str) -> bool {
    let b = token.as_bytes();
    if b.len() != 36 {
        return false;
    }
    b.iter().enumerate().all(|(i, &ch)| match i {
        8 | 13 | 18 | 23 => ch == b'-',
        _ => ch.is_ascii_hexdigit(),
    })
}

/// Returns `true` when a `[Message]` envelope comes from an internal subagent UUID or background task
/// (e.g. `sender=3f1aec64-2931-4972-a124-3869cfd2a01e` or `sender=<id>/task-123`) so internal
/// agent-to-agent completions are NEVER misrendered as right-side user bubbles.
pub(super) fn is_internal_subagent_or_task_sender(content: &str) -> bool {
    let Some(idx) = content.find("sender=") else {
        return false;
    };
    let rest = &content[idx + "sender=".len()..];
    let sender = rest
        .split(|c: char| c.is_whitespace() || c == ']' || c == '<')
        .next()
        .unwrap_or("")
        .trim();
    if sender.is_empty() {
        return false;
    }
    if sender.contains("/task-") || sender.contains("/timer-") {
        return true;
    }
    looks_like_uuid(sender)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AntigravityReplySnapshot {
    pub assistant_reply_count: usize,
    pub latest_step_index: Option<u64>,
    pub latest_reply_text: String,
    pub latest_reply_done: bool,
}

/// Scans every line of an Antigravity `transcript.jsonl` string WITHOUT the 40-message UI cap,
/// returning the true assistant text reply count, latest step index, latest text, and whether
/// that latest `PLANNER_RESPONSE` already reached `status == "DONE"` without pending `tool_calls`.
pub fn inspect_antigravity_reply_snapshot(raw: &str) -> AntigravityReplySnapshot {
    let mut snap = AntigravityReplySnapshot::default();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            continue;
        };
        if v.get("type").and_then(|t| t.as_str()) != Some("PLANNER_RESPONSE") {
            continue;
        }
        let content = v
            .get("content")
            .and_then(|c| c.as_str())
            .unwrap_or("")
            .trim();
        if content.is_empty() {
            continue;
        }
        snap.assistant_reply_count += 1;
        if let Some(step_idx) = v.get("step_index").and_then(|s| s.as_u64()) {
            snap.latest_step_index = Some(step_idx);
        }
        snap.latest_reply_text = content.to_string();
        let status = v.get("status").and_then(|s| s.as_str()).unwrap_or("");
        let has_tool_calls = v
            .get("tool_calls")
            .and_then(|a| a.as_array())
            .map(|arr| !arr.is_empty())
            .unwrap_or(false);
        snap.latest_reply_done = status.eq_ignore_ascii_case("DONE") && !has_tool_calls;
    }
    snap
}

pub fn parse_antigravity_transcript_lines(raw: &str) -> Vec<ExternalChatMessage> {
    let mut out = Vec::new();
    for (idx, line) in raw.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            continue;
        };
        let step_type = v.get("type").and_then(|t| t.as_str()).unwrap_or("");
        let content = v
            .get("content")
            .and_then(|c| c.as_str())
            .unwrap_or("")
            .trim();
        if content.is_empty() {
            continue;
        }
        match step_type {
            "USER_INPUT" => {
                let cleaned = strip_antigravity_user_wrappers(content);
                if !cleaned.is_empty() {
                    out.push(ExternalChatMessage {
                        id: format!("ag-u-{idx}"),
                        role: "user".to_string(),
                        text: cleaned,
                        streaming: false,
                    });
                }
            }
            "SYSTEM_MESSAGE" => {
                // Surface silent messages delivered by Anything-to-Prompt via official agentapi,
                // while filtering out internal subagent UUID / background task completion envelopes.
                if (content.contains("Anything-to-Prompt") || content.contains("[Message]"))
                    && !is_internal_subagent_or_task_sender(content)
                {
                    if let Some(idx_content) = content.find("content=") {
                        let body = content[idx_content + "content=".len()..]
                            .trim()
                            .trim_end_matches("</SYSTEM_MESSAGE>")
                            .trim();
                        if !body.is_empty()
                            && !body.starts_with("[BROWSER_HOST_FACTS")
                            && !body.starts_with("Task id ")
                        {
                            out.push(ExternalChatMessage {
                                id: format!("ag-su-{idx}"),
                                role: "user".to_string(),
                                text: body.to_string(),
                                streaming: false,
                            });
                        }
                    }
                }
            }
            "PLANNER_RESPONSE" => {
                out.push(ExternalChatMessage {
                    id: format!("ag-a-{idx}"),
                    role: "assistant".to_string(),
                    text: content.to_string(),
                    streaming: false,
                });
            }
            _ => {}
        }
    }
    if out.len() > 40 {
        out.drain(0..out.len() - 40);
    }
    out
}

pub(super) fn load_antigravity_transcript(session_id: &str) -> Vec<ExternalChatMessage> {
    let Some(sid) = sanitize_safe_session_id(session_id) else {
        return Vec::new();
    };
    let Some(gemini_dir) = resolve_antigravity_gemini_dir() else {
        return Vec::new();
    };
    let candidates = [
        gemini_dir
            .join("antigravity")
            .join("brain")
            .join(sid)
            .join(".system_generated")
            .join("logs")
            .join("transcript.jsonl"),
        gemini_dir
            .join("antigravity-cli")
            .join("brain")
            .join(sid)
            .join(".system_generated")
            .join("logs")
            .join("transcript.jsonl"),
    ];
    for path in candidates {
        if let Ok(raw) = fs::read_to_string(&path) {
            return parse_antigravity_transcript_lines(&raw);
        }
    }
    Vec::new()
}

pub fn parse_codex_rollout_lines(raw: &str) -> Vec<ExternalChatMessage> {
    let mut out = Vec::new();
    for (idx, line) in raw.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            continue;
        };
        if v.get("type").and_then(|t| t.as_str()) != Some("response_item") {
            continue;
        }
        let Some(payload) = v.get("payload") else {
            continue;
        };
        if payload.get("type").and_then(|t| t.as_str()) != Some("message") {
            continue;
        }
        let role = payload.get("role").and_then(|r| r.as_str()).unwrap_or("");
        if role != "user" && role != "assistant" {
            continue;
        }
        let mut text_parts = Vec::new();
        if let Some(arr) = payload.get("content").and_then(|c| c.as_array()) {
            for item in arr {
                if let Some(t) = item.get("text").and_then(|s| s.as_str()) {
                    if !t.trim().is_empty() {
                        text_parts.push(t.trim());
                    }
                }
            }
        }
        let text = text_parts.join("\n").trim().to_string();
        if text.is_empty() {
            continue;
        }
        let id = payload
            .get("id")
            .and_then(|s| s.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("cx-{role}-{idx}"));
        out.push(ExternalChatMessage {
            id,
            role: role.to_string(),
            text,
            streaming: false,
        });
    }
    if out.len() > 40 {
        out.drain(0..out.len() - 40);
    }
    out
}

pub(super) fn load_codex_transcript(session_id: &str) -> Vec<ExternalChatMessage> {
    let Some(codex_dir) = resolve_codex_home() else {
        return Vec::new();
    };
    let db_path = codex_dir.join("state_5.sqlite");
    let Some(conn) = open_sqlite_readonly(&db_path) else {
        return Vec::new();
    };
    let rollout_path: Option<String> = conn
        .query_row(
            "SELECT rollout_path FROM threads WHERE id = ?1 LIMIT 1",
            [session_id],
            |row| row.get(0),
        )
        .ok();
    let Some(path_str) = rollout_path else {
        return Vec::new();
    };
    let cleaned = clean_windows_path(&path_str);
    if let Ok(raw) = fs::read_to_string(&cleaned) {
        return parse_codex_rollout_lines(&raw);
    }
    Vec::new()
}

pub fn parse_claude_code_transcript_lines(raw: &str) -> Vec<ExternalChatMessage> {
    let mut out: Vec<ExternalChatMessage> = Vec::new();
    for (idx, line) in raw.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            continue;
        };
        if v.get("isSidechain").and_then(|b| b.as_bool()) == Some(true)
            || v.get("isMeta").and_then(|b| b.as_bool()) == Some(true)
            || v.get("isApiErrorMessage").and_then(|b| b.as_bool()) == Some(true)
        {
            continue;
        }
        let kind = v.get("type").and_then(|t| t.as_str()).unwrap_or("");
        if kind != "user" && kind != "assistant" {
            continue;
        }
        let Some(msg) = v.get("message") else {
            continue;
        };
        let Some(content) = msg.get("content") else {
            continue;
        };
        let text = extract_claude_content_text(content);
        if text.is_empty() {
            continue;
        }
        if kind == "user" && is_claude_internal_user_text(&text) {
            continue;
        }
        // Merge consecutive assistant text blocks from the same assistant message id
        if kind == "assistant" {
            if let Some(last) = out.last_mut() {
                if last.role == "assistant" {
                    if let Some(msg_id) = msg.get("id").and_then(|s| s.as_str()) {
                        if !msg_id.is_empty() && last.id == format!("cc-{msg_id}") {
                            if !last.text.ends_with(&text) {
                                last.text.push_str("\n\n");
                                last.text.push_str(&text);
                            }
                            continue;
                        }
                    }
                }
            }
        }
        let id = msg
            .get("id")
            .and_then(|s| s.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| format!("cc-{s}"))
            .or_else(|| {
                v.get("uuid")
                    .and_then(|s| s.as_str())
                    .filter(|s| !s.is_empty())
                    .map(|s| format!("cc-{s}"))
            })
            .unwrap_or_else(|| format!("cc-{kind}-{idx}"));
        out.push(ExternalChatMessage {
            id,
            role: kind.to_string(),
            text,
            streaming: false,
        });
    }
    if out.len() > 40 {
        out.drain(0..out.len() - 40);
    }
    out
}

pub(super) fn load_claude_code_transcript(session_id: &str) -> Vec<ExternalChatMessage> {
    let Some(sid) = sanitize_safe_session_id(session_id) else {
        return Vec::new();
    };
    let Some(claude_dir) = resolve_claude_home() else {
        return Vec::new();
    };
    let projects_root = claude_dir.join("projects");
    let target_name = format!("{sid}.jsonl");
    let Ok(proj_dirs) = fs::read_dir(&projects_root) else {
        return Vec::new();
    };
    for proj in proj_dirs.flatten() {
        let candidate = proj.path().join(&target_name);
        if candidate.is_file() {
            if let Ok(raw) = fs::read_to_string(&candidate) {
                return parse_claude_code_transcript_lines(&raw);
            }
        }
    }
    Vec::new()
}

pub(super) fn emit_stream_event(writer: &mut (impl Write + ?Sized), evt: &HarnessStreamEvent) {
    if let Ok(line) = serde_json::to_string(evt) {
        let _ = writeln!(writer, "{line}");
        let _ = writer.flush();
    }
}

pub fn parse_claude_session_stats_lines(session_id: &str, raw: &str) -> HarnessSessionStats {
    let mut model = String::new();
    let mut turns = 0usize;
    let mut input_tokens = 0u64;
    let mut output_tokens = 0u64;
    let mut cache_read_tokens = 0u64;
    let mut cache_creation_tokens = 0u64;
    let mut seen_msg_ids = HashSet::new();

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            continue;
        };
        if v.get("type").and_then(|t| t.as_str()) != Some("assistant") {
            continue;
        }
        let Some(msg) = v.get("message") else {
            continue;
        };
        if let Some(m) = msg.get("model").and_then(|s| s.as_str()) {
            if !m.trim().is_empty() {
                model = m.trim().to_string();
            }
        }
        if let Some(mid) = msg.get("id").and_then(|s| s.as_str()) {
            if !mid.is_empty() && !seen_msg_ids.insert(mid.to_string()) {
                continue;
            }
        }
        turns += 1;
        if let Some(usage) = msg.get("usage") {
            input_tokens += usage.get("input_tokens").and_then(|n| n.as_u64()).unwrap_or(0);
            output_tokens += usage.get("output_tokens").and_then(|n| n.as_u64()).unwrap_or(0);
            cache_read_tokens += usage
                .get("cache_read_input_tokens")
                .and_then(|n| n.as_u64())
                .unwrap_or(0);
            cache_creation_tokens += usage
                .get("cache_creation_input_tokens")
                .and_then(|n| n.as_u64())
                .unwrap_or(0);
        }
    }

    let total_tokens = input_tokens + output_tokens + cache_read_tokens + cache_creation_tokens;
    let model_disp = if model.is_empty() {
        "Claude Code".to_string()
    } else {
        format_claude_model_label(&model)
    };
    let summary_markdown = format!(
        "### 📊 Claude Code 会话用量（`/cost`）\n\n\
        - **模型**：`{model_disp}`\n\
        - **对话轮次**：`{turns}` 轮\n\
        - **输入 / 输出 Tokens**：`{input_tokens}` in / `{output_tokens}` out\n\
        - **缓存读取 / 写入**：`{cache_read_tokens}` read / `{cache_creation_tokens}` write\n\
        - **合计 Tokens**：**`{total_tokens}`**"
    );

    HarnessSessionStats {
        harness: "claude_code".to_string(),
        session_id: session_id.to_string(),
        model: model_disp,
        turns,
        input_tokens,
        output_tokens,
        cache_read_tokens,
        cache_creation_tokens,
        total_tokens,
        summary_markdown,
    }
}

pub fn load_session_stats(kind: HarnessKind, session_id: &str) -> HarnessSessionStats {
    let sid = session_id.trim();
    let empty = |h: &str, msg: &str| HarnessSessionStats {
        harness: h.to_string(),
        session_id: sid.to_string(),
        model: String::new(),
        turns: 0,
        input_tokens: 0,
        output_tokens: 0,
        cache_read_tokens: 0,
        cache_creation_tokens: 0,
        total_tokens: 0,
        summary_markdown: msg.to_string(),
    };
    if sid.is_empty() {
        return empty(
            kind.as_str(),
            "当前为全新对话，尚未产生会话 Token 消耗记录。",
        );
    }
    match kind {
        HarnessKind::ClaudeCode => {
            if let Some(safe_sid) = sanitize_safe_session_id(sid) {
                if let Some(claude_dir) = resolve_claude_home() {
                    let projects_root = claude_dir.join("projects");
                    let target_name = format!("{safe_sid}.jsonl");
                    if let Ok(proj_dirs) = fs::read_dir(&projects_root) {
                        for proj in proj_dirs.flatten() {
                            let candidate = proj.path().join(&target_name);
                            if candidate.is_file() {
                                if let Ok(raw) = fs::read_to_string(&candidate) {
                                    return parse_claude_session_stats_lines(safe_sid, &raw);
                                }
                            }
                        }
                    }
                }
            }
            empty("claude_code", "未找到该 Claude Code 会话的本地 JSONL 用量日志。")
        }
        HarnessKind::Codex => {
            if let Some(codex_dir) = resolve_codex_home() {
                let db_path = codex_dir.join("state_5.sqlite");
                if let Some(conn) = open_sqlite_readonly(&db_path) {
                if let Ok((tokens, provider)) = conn.query_row(
                    "SELECT COALESCE(tokens_used, 0), COALESCE(model_provider, 'openai') FROM threads WHERE id = ?1 LIMIT 1",
                    [sid],
                    |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
                ) {
                    let total = tokens.max(0) as u64;
                    let turns = load_codex_transcript(sid)
                        .into_iter()
                        .filter(|m| m.role == "assistant")
                        .count();
                    return HarnessSessionStats {
                        harness: "codex".to_string(),
                        session_id: sid.to_string(),
                        model: provider.clone(),
                        turns,
                        input_tokens: 0,
                        output_tokens: 0,
                        cache_read_tokens: 0,
                        cache_creation_tokens: 0,
                        total_tokens: total,
                        summary_markdown: format!(
                            "### 📊 Codex 会话用量\n\n- **Provider**：`{provider}`\n- **回复轮次**：`{turns}` 轮\n- **累计 Tokens**：**`{total}`**"
                        ),
                    };
                }
            }
            }
            empty("codex", "未找到该 Codex 会话的本地统计记录。")
        }
        HarnessKind::Antigravity => {
            let msgs = load_antigravity_transcript(sid);
            let turns = msgs.iter().filter(|m| m.role == "assistant").count();
            HarnessSessionStats {
                harness: "antigravity".to_string(),
                session_id: sid.to_string(),
                model: "Antigravity".to_string(),
                turns,
                input_tokens: 0,
                output_tokens: 0,
                cache_read_tokens: 0,
                cache_creation_tokens: 0,
                total_tokens: 0,
                summary_markdown: format!(
                    "### 📊 Antigravity 会话统计\n\n- **会话 ID**：`{sid}`\n- **回复轮次**：`{turns}` 轮"
                ),
            }
        }
        HarnessKind::Dsh => empty("dsh", "DeepSeek Harness 请直接在原对话界面查看统计。"),
    }
}

pub(super) fn read_file_tail_utf8(path: &Path, max_bytes: usize) -> Option<String> {
    use std::io::{Read as _, Seek as _, SeekFrom};
    let mut file = fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let take = (len as usize).min(max_bytes);
    if len > take as u64 {
        file.seek(SeekFrom::End(-(take as i64))).ok()?;
    }
    let mut buf = Vec::with_capacity(take);
    file.read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf).into_owned();
    if len > take as u64 {
        if let Some(pos) = text.find('\n') {
            return Some(text[pos + 1..].to_string());
        }
    }
    Some(text)
}

pub fn parse_antigravity_model_and_effort(raw_model: &str) -> (Option<String>, Option<String>) {
    let trimmed = raw_model.trim();
    if trimmed.is_empty() {
        return (None, None);
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("gemini-pro-orchestrator") {
        return (Some(lower), None);
    }
    if lower.starts_with("gpt-oss-") {
        let effort = if lower.ends_with("-low") {
            Some("low".to_string())
        } else if lower.ends_with("-high") {
            Some("high".to_string())
        } else {
            Some("medium".to_string())
        };
        return (Some(trimmed.to_string()), effort);
    }

    let tiered_stripped = lower.replace("-tiered-", "-");
    let normalized = tiered_stripped
        .strip_suffix("-tiered")
        .unwrap_or(&tiered_stripped);

    let (base, effort) = if let Some(b) = normalized.strip_suffix("-xhigh") {
        (b, Some("xhigh".to_string()))
    } else if let Some(b) = normalized.strip_suffix("-high") {
        (b, Some("high".to_string()))
    } else if let Some(b) = normalized.strip_suffix("-medium") {
        (b, Some("medium".to_string()))
    } else if let Some(b) = normalized.strip_suffix("-low") {
        (b, Some("low".to_string()))
    } else {
        (normalized, None)
    };

    (Some(base.to_string()), effort)
}

pub fn map_antigravity_model_placeholder(raw: &str) -> (Option<String>, Option<String>) {
    let trimmed = raw.trim().trim_matches('"');
    if trimmed.is_empty() {
        return (None, None);
    }
    let upper = trimmed.to_ascii_uppercase();
    if upper.starts_with("MODEL_PLACEHOLDER_") {
        if let Some((m, eff)) = super::antigravity_bridge::resolve_placeholder_dynamic(&upper) {
            return (Some(m), eff);
        }
    }
    match upper.as_str() {
        "MODEL_PLACEHOLDER_M532" => (Some("gemini-4-neon".to_string()), Some("high".to_string())),
        "MODEL_PLACEHOLDER_M533" => (Some("gemini-4-neon".to_string()), Some("medium".to_string())),
        "MODEL_PLACEHOLDER_M534" => (Some("gemini-4-neon".to_string()), Some("low".to_string())),
        "MODEL_PLACEHOLDER_M535" => (Some("gemini-4-neon".to_string()), Some("xhigh".to_string())),
        "MODEL_PLACEHOLDER_M427" => (Some("gemini-4-carbon".to_string()), Some("high".to_string())),
        "MODEL_PLACEHOLDER_M437" => (Some("gemini-4-carbon".to_string()), Some("medium".to_string())),
        "MODEL_PLACEHOLDER_M438" => (Some("gemini-4-carbon".to_string()), Some("low".to_string())),
        "MODEL_PLACEHOLDER_M525" | "MODEL_PLACEHOLDER_M530" => {
            (Some("gemini-4-hydrogen".to_string()), Some("high".to_string()))
        }
        "MODEL_PLACEHOLDER_M526" => {
            (Some("gemini-4-hydrogen".to_string()), Some("medium".to_string()))
        }
        "MODEL_PLACEHOLDER_M527" => (Some("gemini-4-hydrogen".to_string()), Some("low".to_string())),
        "MODEL_PLACEHOLDER_M528" | "MODEL_PLACEHOLDER_M531" => {
            (Some("gemini-4-hydrogen".to_string()), Some("xhigh".to_string()))
        }
        "MODEL_PLACEHOLDER_M537" => (Some("gemini-pro-orchestrator-neon".to_string()), None),
        "MODEL_PLACEHOLDER_M667" => (Some("gemini-pro-orchestrator".to_string()), None),
        "MODEL_PLACEHOLDER_M681" => (Some("gemini-pro-orchestrator-argon".to_string()), None),
        "MODEL_PLACEHOLDER_M400" => (Some("claude-opus-5-5".to_string()), Some("low".to_string())),
        "MODEL_PLACEHOLDER_M401" => (Some("claude-opus-5-5".to_string()), Some("medium".to_string())),
        "MODEL_PLACEHOLDER_M402" => (Some("claude-opus-5-5".to_string()), Some("high".to_string())),
        "MODEL_PLACEHOLDER_M403" => (Some("claude-sonnet-5-5".to_string()), Some("low".to_string())),
        "MODEL_PLACEHOLDER_M404" => {
            (Some("claude-sonnet-5-5".to_string()), Some("medium".to_string()))
        }
        "MODEL_PLACEHOLDER_M405" => (Some("claude-sonnet-5-5".to_string()), Some("high".to_string())),
        _ if upper.starts_with("MODEL_PLACEHOLDER_") => (None, None),
        _ => parse_antigravity_model_and_effort(trimmed),
    }
}

pub fn parse_antigravity_state_last_model(pbtxt: &str) -> (Option<String>, Option<String>) {
    let Some(pos) = pbtxt.find("last_selected_agent_model:") else {
        return (None, None);
    };
    let rest = pbtxt[pos + "last_selected_agent_model:".len()..].trim_start();
    let rest = rest.strip_prefix('"').unwrap_or(rest);
    let token: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    if token.is_empty() {
        return (None, None);
    }
    map_antigravity_model_placeholder(&token)
}

pub(crate) fn read_antigravity_desktop_selected_model_with_mtime(
) -> Option<(String, Option<String>, std::time::SystemTime)> {
    let gemini_dir = resolve_antigravity_gemini_dir()?;
    let state_path = gemini_dir
        .join("antigravity")
        .join("antigravity_state.pbtxt");
    let mtime = fs::metadata(&state_path).ok()?.modified().ok()?;
    let pbtxt = fs::read_to_string(&state_path).ok()?;
    let (model_opt, effort_opt) = parse_antigravity_state_last_model(&pbtxt);
    let model = model_opt?;
    Some((model, effort_opt, mtime))
}

pub(crate) fn read_antigravity_desktop_selected_model() -> (Option<String>, Option<String>) {
    match read_antigravity_desktop_selected_model_with_mtime() {
        Some((m, e, _)) => (Some(m), e),
        None => (None, None),
    }
}

pub fn parse_antigravity_last_user_view_seconds(pbtxt: &str) -> Option<i64> {
    let pos = pbtxt.find("last_user_view_time:")?;
    let rest = &pbtxt[pos + "last_user_view_time:".len()..];
    let sec_pos = rest.find("seconds:")?;
    let num_rest = rest[sec_pos + "seconds:".len()..].trim_start();
    let digits: String = num_rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '-')
        .collect();
    digits.parse::<i64>().ok()
}

pub(crate) fn should_prefer_antigravity_desktop_state_model(
    has_transcript_model: bool,
    is_most_recently_viewed: bool,
    state_mtime: std::time::SystemTime,
    transcript_mtime: Option<std::time::SystemTime>,
) -> bool {
    if !has_transcript_model {
        return true;
    }
    if !is_most_recently_viewed {
        return false;
    }
    transcript_mtime.map_or(true, |tm| state_mtime > tm)
}

fn is_antigravity_most_recently_viewed_session(gemini_dir: &Path, safe_sid: &str) -> bool {
    let anno_dir = gemini_dir.join("antigravity").join("annotations");
    let Ok(entries) = fs::read_dir(&anno_dir) else {
        return false;
    };
    let mut target_ts: Option<i64> = None;
    let mut max_ts: Option<i64> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            continue;
        };
        if !ext.eq_ignore_ascii_case("pbtxt") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let Ok(pbtxt) = fs::read_to_string(&path) else {
            continue;
        };
        let Some(ts) = parse_antigravity_last_user_view_seconds(&pbtxt) else {
            continue;
        };
        if max_ts.map_or(true, |m| ts > m) {
            max_ts = Some(ts);
        }
        if stem == safe_sid {
            target_ts = Some(ts);
        }
    }
    match (target_ts, max_ts) {
        (Some(t), Some(m)) => t >= m,
        _ => false,
    }
}

pub fn parse_antigravity_permission_preset(pbtxt: &str) -> Option<String> {
    let pos = pbtxt.find("permission_preset:")?;
    let rest = pbtxt[pos + "permission_preset:".len()..].trim_start();
    let token: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    let upper = token.to_ascii_uppercase();
    if upper.is_empty() {
        return None;
    }
    if upper.contains("TURBO") {
        Some("turbo".to_string())
    } else if upper.contains("AUTO") || upper.contains("ACCEPT_EDIT") {
        Some("auto".to_string())
    } else if upper.contains("REVIEW")
        || upper.contains("DEFAULT")
        || upper.contains("ASK")
        || upper.contains("PLAN")
        || upper.contains("VETTED")
    {
        Some("request-review".to_string())
    } else {
        None
    }
}

pub fn parse_antigravity_plan_execute(pbtxt: &str) -> Option<bool> {
    if pbtxt.contains("plan_execute:true") || pbtxt.contains("plan_execute: true") {
        Some(true)
    } else if pbtxt.contains("plan_execute:false") || pbtxt.contains("plan_execute: false") {
        Some(false)
    } else {
        None
    }
}

pub fn parse_antigravity_latest_model_from_transcript(raw_tail: &str) -> Option<String> {
    for line in raw_tail.lines().rev() {
        let trimmed = line.trim();
        if trimmed.is_empty() || !trimmed.contains("\"model\"") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            continue;
        };
        if let Some(m) = v.get("model").and_then(|s| s.as_str()) {
            let clean = m.trim();
            if !clean.is_empty() && clean != "<synthetic>" {
                return Some(clean.to_string());
            }
        }
    }
    None
}

pub(super) fn map_codex_permission_mode(
    approval: Option<&str>,
    sandbox: Option<&str>,
    reviewer: Option<&str>,
) -> Option<String> {
    let sb = sandbox.unwrap_or("").to_ascii_lowercase();
    let ap = approval.unwrap_or("").trim().to_ascii_lowercase();
    let rv = reviewer.unwrap_or("").trim().to_ascii_lowercase();
    if sb.contains("read-only") || sb.contains("readonly") {
        return Some("read-only".to_string());
    }
    if ap == "never"
        || sb.contains("danger-full-access")
        || sb.contains("dangerfullaccess")
        || sb.contains("\"disabled\"")
        || sb == "disabled"
    {
        return Some("danger-full-access".to_string());
    }
    if rv == "auto_review" || rv == "auto-review" {
        return Some("help-approve".to_string());
    }
    if ap == "on-request" || sb.contains("workspace-write") || sb.contains("workspacewrite") {
        return Some("request-approval".to_string());
    }
    None
}

pub(super) fn map_codex_agent_mode_str(raw: &str) -> Option<String> {
    let s = raw.trim().to_ascii_lowercase();
    match s.as_str() {
        "full-access" | "danger-full-access" | "dangerfullaccess" => {
            Some("danger-full-access".to_string())
        }
        "auto" | "auto-approve" | "help-approve" | "auto_review" | "auto-review" => {
            Some("help-approve".to_string())
        }
        "ask" | "request-approval" | "workspace-write" | "workspacewrite" | "default" => {
            Some("request-approval".to_string())
        }
        "read-only" | "readonly" => Some("read-only".to_string()),
        _ => None,
    }
}

/// Strictly read-only lookup of Codex Desktop 26.1120's live permission selection from
/// `~/.codex/.codex-global-state.sqlite` (`heartbeat-thread-permissions-by-id` ->
/// `permission-selection-by-host-id:local` -> `agent-mode-by-host-id`).
pub(super) fn read_codex_global_state_permission_mode_in_dir(
    codex_dir: &Path,
    sid: &str,
) -> Option<String> {
    let gs_db = codex_dir.join(".codex-global-state.sqlite");
    let conn = open_sqlite_readonly(&gs_db)?;

    if !sid.is_empty() {
        if let Ok(raw) = conn.query_row(
            "SELECT value FROM settings WHERE key = 'heartbeat-thread-permissions-by-id' LIMIT 1",
            [],
            |r| r.get::<_, String>(0),
        ) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
                if let Some(entry) = v.get(sid) {
                    let ap = entry.get("approvalPolicy").and_then(|x| x.as_str());
                    let rv = entry.get("approvalsReviewer").and_then(|x| x.as_str());
                    let sb = entry
                        .pointer("/sandboxPolicy/type")
                        .and_then(|x| x.as_str())
                        .or_else(|| entry.get("sandboxPolicy").and_then(|x| x.as_str()));
                    if let Some(mapped) = map_codex_permission_mode(ap, sb, rv) {
                        return Some(mapped);
                    }
                }
            }
        }
    }

    if let Ok(raw) = conn.query_row(
        "SELECT value FROM settings WHERE key = 'permission-selection-by-host-id:local' LIMIT 1",
        [],
        |r| r.get::<_, String>(0),
    ) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
            if let Some(am) = v.get("agentMode").and_then(|x| x.as_str()) {
                if let Some(mapped) = map_codex_agent_mode_str(am) {
                    return Some(mapped);
                }
            }
        }
    }

    if let Ok(raw) = conn.query_row(
        "SELECT value FROM settings WHERE key = 'agent-mode-by-host-id' LIMIT 1",
        [],
        |r| r.get::<_, String>(0),
    ) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
            if let Some(am) = v.get("local").and_then(|x| x.as_str()) {
                if let Some(mapped) = map_codex_agent_mode_str(am) {
                    return Some(mapped);
                }
            }
        }
    }

    None
}

pub fn parse_codex_session_state_from_turn_context(
    raw_tail: &str,
    db_model: Option<&str>,
    db_effort: Option<&str>,
    db_approval: Option<&str>,
    db_sandbox: Option<&str>,
) -> (Option<String>, Option<String>, Option<String>, Option<bool>) {
    // Live `state_5.sqlite` fields (updated immediately by Codex Desktop `thread/settings/update`
    // even before the user sends the next turn) MUST take precedence over stale rollout `turn_context`.
    let mut model = db_model
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let mut effort = db_effort
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    let mut approval = db_approval
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let mut sandbox = db_sandbox
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let mut reviewer: Option<String> = None;
    let mut plan_mode: Option<bool> = None;

    for line in raw_tail.lines().rev() {
        let trimmed = line.trim();
        if trimmed.is_empty() || !trimmed.contains("\"turn_context\"") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            continue;
        };
        if v.get("type").and_then(|t| t.as_str()) != Some("turn_context") {
            continue;
        }
        let Some(p) = v.get("payload") else {
            continue;
        };
        if model.is_none() {
            if let Some(m) = p.get("model").and_then(|s| s.as_str()).filter(|s| !s.trim().is_empty()) {
                model = Some(m.trim().to_string());
            }
        }
        if effort.is_none() {
            if let Some(e) = p
                .get("effort")
                .or_else(|| p.pointer("/collaboration_mode/settings/reasoning_effort"))
                .and_then(|s| s.as_str())
                .filter(|s| !s.trim().is_empty())
            {
                effort = Some(e.trim().to_ascii_lowercase());
            }
        }
        if approval.is_none() {
            if let Some(ap) = p.get("approval_policy").and_then(|s| s.as_str()).filter(|s| !s.trim().is_empty()) {
                approval = Some(ap.trim().to_string());
            }
        }
        if let Some(rv) = p.get("approvals_reviewer").and_then(|s| s.as_str()).filter(|s| !s.trim().is_empty()) {
            reviewer = Some(rv.trim().to_string());
        }
        if sandbox.is_none() {
            if let Some(sb_val) = p.get("sandbox_policy") {
                if let Some(s) = sb_val.as_str() {
                    sandbox = Some(s.to_string());
                } else if let Some(t) = sb_val.get("type").and_then(|x| x.as_str()) {
                    sandbox = Some(t.to_string());
                } else {
                    sandbox = Some(sb_val.to_string());
                }
            }
        }
        if let Some(cm) = p.pointer("/collaboration_mode/mode").and_then(|s| s.as_str()) {
            plan_mode = Some(cm.eq_ignore_ascii_case("plan"));
        }
        break;
    }

    let mode = map_codex_permission_mode(approval.as_deref(), sandbox.as_deref(), reviewer.as_deref());
    (model, effort, mode, plan_mode)
}

pub(super) fn normalize_claude_model_id(raw: &str) -> Option<String> {
    let clean = raw.split('[').next().unwrap_or(raw).trim();
    if clean.is_empty() || clean == "<synthetic>" {
        return None;
    }
    let parts: Vec<&str> = clean.split('-').filter(|p| !p.is_empty()).collect();
    if parts.len() >= 2 {
        if let Some(last) = parts.last() {
            if last.len() == 8 && last.chars().all(|c| c.is_ascii_digit()) {
                return Some(parts[..parts.len() - 1].join("-"));
            }
        }
    }
    Some(clean.to_string())
}

pub fn parse_claude_session_state_from_jsonl(raw_tail: &str) -> (Option<String>, Option<String>) {
    let mut model: Option<String> = None;
    let mut mode: Option<String> = None;
    for line in raw_tail.lines().rev() {
        if model.is_some() && mode.is_some() {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            continue;
        };
        if v.get("isSidechain").and_then(|b| b.as_bool()) == Some(true) {
            continue;
        }
        let kind = v.get("type").and_then(|t| t.as_str()).unwrap_or("");
        if mode.is_none() && kind == "user" {
            if let Some(pm) = v.get("permissionMode").and_then(|s| s.as_str()) {
                let mapped = match pm.trim() {
                    "default" | "manual" => Some("manual"),
                    "auto" => Some("auto"),
                    "acceptEdits" => Some("acceptEdits"),
                    "plan" => Some("plan"),
                    "dontAsk" => Some("dontAsk"),
                    "bypassPermissions" => Some("bypassPermissions"),
                    _ => None,
                };
                if let Some(m) = mapped {
                    mode = Some(m.to_string());
                }
            }
        }
        if model.is_none() && kind == "assistant" {
            if let Some(raw_m) = v.pointer("/message/model").and_then(|s| s.as_str()) {
                model = normalize_claude_model_id(raw_m);
            }
        }
    }
    (model, mode)
}

/// Strictly read-only inference of whether a Codex rollout is currently mid-turn.
/// Tracks the latest `event_msg` lifecycle marker (`task_started` vs `task_complete`/`turn_aborted`)
/// and bounds stale crashed sessions via `mtime_age_secs`.
pub fn infer_codex_rollout_running(raw_tail: &str, mtime_age_secs: u64) -> bool {
    if mtime_age_secs > 900 {
        return false;
    }
    let mut in_flight: Option<bool> = None;
    for line in raw_tail.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            continue;
        };
        if v.get("type").and_then(|t| t.as_str()) != Some("event_msg") {
            continue;
        }
        let ev_type = v
            .pointer("/payload/type")
            .and_then(|t| t.as_str())
            .unwrap_or("");
        match ev_type {
            "task_started" | "turn_started" => in_flight = Some(true),
            "task_complete" | "turn_complete" | "turn_aborted" | "task_aborted" | "task_failed" => {
                in_flight = Some(false);
            }
            _ => {}
        }
    }
    in_flight == Some(true)
}

/// Strictly read-only inference of whether a Claude Code JSONL transcript is mid-turn.
pub fn infer_claude_jsonl_running(raw_tail: &str, mtime_age_secs: u64) -> bool {
    if mtime_age_secs > 900 {
        return false;
    }
    let mut in_flight: Option<bool> = None;
    for line in raw_tail.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            continue;
        };
        if v.get("isSidechain").and_then(|b| b.as_bool()) == Some(true)
            || v.get("isMeta").and_then(|b| b.as_bool()) == Some(true)
        {
            continue;
        }
        let kind = v.get("type").and_then(|t| t.as_str()).unwrap_or("");
        match kind {
            "user" | "progress" => in_flight = Some(true),
            "assistant" => {
                let stop_reason = v
                    .pointer("/message/stop_reason")
                    .and_then(|s| s.as_str())
                    .map(|s| s.trim());
                if matches!(
                    stop_reason,
                    Some("end_turn" | "stop_sequence" | "max_tokens" | "refusal")
                ) {
                    in_flight = Some(false);
                } else {
                    in_flight = Some(true);
                }
            }
            "system" => {
                if v.get("subtype").and_then(|s| s.as_str()) == Some("turn_duration") {
                    in_flight = Some(false);
                }
            }
            "last-prompt" => in_flight = Some(false),
            _ => {}
        }
    }
    in_flight == Some(true)
}

/// Strictly read-only inference of whether an Antigravity `transcript.jsonl` is mid-turn.
pub fn infer_antigravity_transcript_running(raw_tail: &str, mtime_age_secs: u64) -> bool {
    if mtime_age_secs > 180 {
        return false;
    }
    let mut in_flight: Option<bool> = None;
    for line in raw_tail.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            continue;
        };
        let status = v.get("status").and_then(|s| s.as_str()).unwrap_or("");
        let step_type = v.get("type").and_then(|s| s.as_str()).unwrap_or("");
        if status.eq_ignore_ascii_case("RUNNING") {
            in_flight = Some(true);
            continue;
        }
        match step_type {
            "PLANNER_RESPONSE" => {
                let has_tool_calls = v
                    .get("tool_calls")
                    .and_then(|a| a.as_array())
                    .map(|arr| !arr.is_empty())
                    .unwrap_or(false);
                in_flight = Some(has_tool_calls);
            }
            "USER_INPUT" | "GENERIC" => {
                in_flight = Some(true);
            }
            _ => {}
        }
    }
    in_flight == Some(true)
}

fn file_mtime_age_secs(path: &Path) -> u64 {
    let Ok(meta) = fs::metadata(path) else {
        return u64::MAX;
    };
    let Ok(modified) = meta.modified() else {
        return u64::MAX;
    };
    std::time::SystemTime::now()
        .duration_since(modified)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn find_claude_session_jsonl(claude_dir: &Path, safe_sid: &str) -> Option<PathBuf> {
    let projects_root = claude_dir.join("projects");
    let target_name = format!("{safe_sid}.jsonl");
    let proj_dirs = fs::read_dir(&projects_root).ok()?;
    for proj in proj_dirs.flatten() {
        let candidate = proj.path().join(&target_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn find_antigravity_transcript_path(gemini_dir: &Path, safe_sid: &str) -> Option<PathBuf> {
    let candidates = [
        gemini_dir
            .join("antigravity")
            .join("brain")
            .join(safe_sid)
            .join(".system_generated")
            .join("logs")
            .join("transcript.jsonl"),
        gemini_dir
            .join("antigravity-cli")
            .join("brain")
            .join(safe_sid)
            .join(".system_generated")
            .join("logs")
            .join("transcript.jsonl"),
    ];
    candidates.into_iter().find(|p| p.is_file())
}

fn check_antigravity_transcript_running_on_disk(sid: &str) -> bool {
    let Some(safe_sid) = sanitize_safe_session_id(sid) else {
        return false;
    };
    let Some(gemini_dir) = resolve_antigravity_gemini_dir() else {
        return false;
    };
    let Some(path) = find_antigravity_transcript_path(&gemini_dir, safe_sid) else {
        return false;
    };
    let age_secs = file_mtime_age_secs(&path);
    read_file_tail_utf8(&path, 65_536)
        .map(|tail| infer_antigravity_transcript_running(&tail, age_secs))
        .unwrap_or(false)
}

/// Authoritative read-only probe returning whether the bound conversation is currently
/// working / thinking / generating across all four Harnesses.
pub fn is_session_running(
    kind: HarnessKind,
    session_id: &str,
    preferred_dsh_url: Option<&str>,
) -> bool {
    let sid = session_id.trim();
    if sid.is_empty() || sid == "__new__" {
        return false;
    }
    match kind {
        HarnessKind::Dsh => dsh_api::is_dsh_session_running(preferred_dsh_url, sid),
        HarnessKind::Antigravity => {
            crate::harness_sync::query_antigravity_conversation_running(sid)
                .unwrap_or_else(|| check_antigravity_transcript_running_on_disk(sid))
        }
        HarnessKind::Codex => {
            let Some(codex_dir) = resolve_codex_home() else {
                return false;
            };
            let db_path = codex_dir.join("state_5.sqlite");
            let Some(conn) = open_sqlite_readonly(&db_path) else {
                return false;
            };
            let rollout_path: Option<String> = conn
                .query_row(
                    "SELECT COALESCE(rollout_path, '') FROM threads WHERE id = ?1 LIMIT 1",
                    [sid],
                    |r| r.get::<_, String>(0),
                )
                .ok()
                .map(|s| clean_windows_path(&s))
                .filter(|s| !s.is_empty());
            let Some(rp) = rollout_path else {
                return false;
            };
            let path = PathBuf::from(rp);
            let age_secs = file_mtime_age_secs(&path);
            read_file_tail_utf8(&path, 65_536)
                .map(|tail| infer_codex_rollout_running(&tail, age_secs))
                .unwrap_or(false)
        }
        HarnessKind::ClaudeCode => {
            let Some(safe_sid) = sanitize_safe_session_id(sid) else {
                return false;
            };
            let Some(claude_dir) = resolve_claude_home() else {
                return false;
            };
            let Some(path) = find_claude_session_jsonl(&claude_dir, safe_sid) else {
                return false;
            };
            let age_secs = file_mtime_age_secs(&path);
            read_file_tail_utf8(&path, 65_536)
                .map(|tail| infer_claude_jsonl_running(&tail, age_secs))
                .unwrap_or(false)
        }
    }
}

/// Strictly read-only per-conversation & live-config state lookup for the bound external Harness session.
/// Never writes to any Harness config, SQLite DB, or client state.
pub fn load_session_state(kind: HarnessKind, session_id: &str) -> HarnessSessionState {
    let sid = session_id.trim();
    let mut out = HarnessSessionState {
        harness: kind.as_str().to_string(),
        session_id: sid.to_string(),
        ..Default::default()
    };
    if kind == HarnessKind::Dsh {
        return dsh_api::load_dsh_session_state(None, sid);
    }

    match kind {
        HarnessKind::Codex => {
            let Some(codex_dir) = resolve_codex_home() else {
                return out;
            };
            let cfg = read_codex_config_values_in_dir(&codex_dir);
            let mut db_model = None;
            let mut db_effort = None;
            let mut db_approval = None;
            let mut db_sandbox = None;
            let mut rollout_path = None;
            if !sid.is_empty() {
                let db_path = codex_dir.join("state_5.sqlite");
                if let Some(conn) = open_sqlite_readonly(&db_path) {
                    if let Ok((m, e, ap, sb, rp)) = conn.query_row(
                        "SELECT COALESCE(model, ''), COALESCE(reasoning_effort, ''), \
                         COALESCE(approval_mode, ''), COALESCE(sandbox_policy, ''), COALESCE(rollout_path, '') \
                         FROM threads WHERE id = ?1 LIMIT 1",
                        [sid],
                        |r| {
                            Ok((
                                r.get::<_, String>(0)?,
                                r.get::<_, String>(1)?,
                                r.get::<_, String>(2)?,
                                r.get::<_, String>(3)?,
                                r.get::<_, String>(4)?,
                            ))
                        },
                    ) {
                        if !m.trim().is_empty() {
                            db_model = Some(m);
                        }
                        if !e.trim().is_empty() {
                            db_effort = Some(e);
                        }
                        if !ap.trim().is_empty() {
                            db_approval = Some(ap);
                        }
                        if !sb.trim().is_empty() {
                            db_sandbox = Some(sb);
                        }
                        if !rp.trim().is_empty() {
                            rollout_path = Some(clean_windows_path(&rp));
                        }
                    }
                }
            }
            let raw_tail = rollout_path
                .as_deref()
                .and_then(|p| read_file_tail_utf8(Path::new(p), 131_072))
                .unwrap_or_default();
            if let Some(ref rp) = rollout_path {
                out.running = infer_codex_rollout_running(&raw_tail, file_mtime_age_secs(Path::new(rp)));
            }
            let (thread_model, thread_effort, thread_mode, plan_mode) =
                parse_codex_session_state_from_turn_context(
                    &raw_tail,
                    db_model.as_deref(),
                    db_effort.as_deref(),
                    db_approval.as_deref(),
                    db_sandbox.as_deref(),
                );
            let gs_mode = read_codex_global_state_permission_mode_in_dir(&codex_dir, sid);
            let cfg_mode = map_codex_permission_mode(
                cfg.approval_policy.as_deref(),
                cfg.sandbox_mode.as_deref(),
                cfg.approvals_reviewer.as_deref(),
            );
            out.model = thread_model.or(cfg.model);
            out.effort = thread_effort.or(cfg.effort);
            out.mode = if sid.is_empty() {
                gs_mode.or(cfg_mode)
            } else {
                thread_mode.or(gs_mode).or(cfg_mode)
            };
            let bridge_active = super::codex_bridge::discover_active_codex_bridge().is_some();
            out.read_only_in_desktop = !bridge_active;
            out.fast_speed = Some(
                parse_codex_service_tier_fast(cfg.service_tier.as_deref()).unwrap_or(false),
            );
            out.plan_mode = plan_mode;
            if out.model.is_some() || out.effort.is_some() || out.mode.is_some() {
                out.source_note = if sid.is_empty() {
                    "Codex 新对话参数写回 config.toml；工作区由 Codex 客户端管理".to_string()
                } else if bridge_active {
                    "已连接 Codex 共享桥接：当前对话模型/等级/授权实时双向同步".to_string()
                } else {
                    "已有 Codex 对话：桌面→ATP 单向同步（模型/等级/授权只读）；切「+ 新建对话」可写默认".to_string()
                };
            }
        }
        HarnessKind::ClaudeCode => {
            let Some(claude_dir) = resolve_claude_home() else {
                return out;
            };
            if let Some(safe_sid) = sanitize_safe_session_id(sid) {
                if let Some(candidate) = find_claude_session_jsonl(&claude_dir, safe_sid) {
                    if let Some(raw_tail) = read_file_tail_utf8(&candidate, 131_072) {
                        out.running = infer_claude_jsonl_running(&raw_tail, file_mtime_age_secs(&candidate));
                        let (model, mode) = parse_claude_session_state_from_jsonl(&raw_tail);
                        out.model = model;
                        out.mode = mode;
                    }
                }
            }
            for file_name in ["settings.local.json", "settings.json"] {
                let Ok(text) = fs::read_to_string(claude_dir.join(file_name)) else {
                    continue;
                };
                let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
                    continue;
                };
                if out.effort.is_none() {
                    if let Some(e) = v
                        .get("effortLevel")
                        .or_else(|| v.get("effort"))
                        .and_then(|s| s.as_str())
                        .filter(|s| !s.trim().is_empty())
                    {
                        out.effort = Some(e.trim().to_ascii_lowercase());
                    }
                }
                if out.model.is_none() {
                    if let Some(m) = v.get("model").and_then(|s| s.as_str()) {
                        out.model = normalize_claude_model_id(m);
                    }
                }
                if out.mode.is_none() {
                    if let Some(p) = v.pointer("/permissions/defaultMode").and_then(|s| s.as_str()) {
                        out.mode = match p.trim() {
                            "default" | "manual" => Some("manual".to_string()),
                            "auto" | "acceptEdits" | "plan" | "dontAsk" | "bypassPermissions" => {
                                Some(p.trim().to_string())
                            }
                            _ => None,
                        };
                    }
                }
            }
            if out.model.is_some() || out.effort.is_some() || out.mode.is_some() {
                out.source_note = "已实时同步 Claude Code settings.json 与当前对话".to_string();
            }
        }
        HarnessKind::Antigravity => {
            let is_cli_session = !sid.is_empty() && super::is_antigravity_cli_conversation(sid);
            let sidecar_active = if is_cli_session || sid.is_empty() {
                false
            } else {
                crate::harness_sync::ping_antigravity_sidecar_quick()
            };
            out.read_only_in_desktop = !is_cli_session && !sid.is_empty() && !sidecar_active;
            let mut transcript_mtime: Option<std::time::SystemTime> = None;
            let mut is_active_desktop_session = false;
            if let Some(safe_sid) = sanitize_safe_session_id(sid) {
                if let Some(gemini_dir) = resolve_antigravity_gemini_dir() {
                    let anno_path = gemini_dir
                        .join("antigravity")
                        .join("annotations")
                        .join(format!("{safe_sid}.pbtxt"));
                    if let Ok(pbtxt) = fs::read_to_string(&anno_path) {
                        out.mode = parse_antigravity_permission_preset(&pbtxt);
                        out.plan_mode = parse_antigravity_plan_execute(&pbtxt);
                    }
                    is_active_desktop_session =
                        is_antigravity_most_recently_viewed_session(&gemini_dir, safe_sid);
                    let transcript_candidates = [
                        gemini_dir
                            .join("antigravity")
                            .join("brain")
                            .join(safe_sid)
                            .join(".system_generated")
                            .join("logs")
                            .join("transcript.jsonl"),
                        gemini_dir
                            .join("antigravity-cli")
                            .join("brain")
                            .join(safe_sid)
                            .join(".system_generated")
                            .join("logs")
                            .join("transcript.jsonl"),
                    ];
                    for tp in transcript_candidates {
                        if let Some(raw_tail) = read_file_tail_utf8(&tp, 262_144) {
                            if let Some(raw_model) =
                                parse_antigravity_latest_model_from_transcript(&raw_tail)
                            {
                                let (canon_model, eff) =
                                    parse_antigravity_model_and_effort(&raw_model);
                                out.model = canon_model;
                                out.effort = eff;
                                transcript_mtime = fs::metadata(&tp).ok().and_then(|m| m.modified().ok());
                                break;
                            }
                        }
                    }
                }
            }
            if !is_cli_session {
                if let Some((desk_model, desk_effort, state_mtime)) =
                    read_antigravity_desktop_selected_model_with_mtime()
                {
                    if should_prefer_antigravity_desktop_state_model(
                        out.model.is_some(),
                        is_active_desktop_session,
                        state_mtime,
                        transcript_mtime,
                    ) {
                        out.model = Some(desk_model);
                        out.effort = desk_effort;
                    }
                }
            }
            let (cfg_model, cfg_effort, cfg_mode) = super::local_options::read_antigravity_cli_defaults();
            if out.model.is_none() {
                out.model = cfg_model;
                if out.effort.is_none() {
                    out.effort = cfg_effort;
                }
            }
            if out.mode.is_none() {
                out.mode = cfg_mode;
            }
            if !sid.is_empty() && sid != "__new__" {
                out.running = is_session_running(HarnessKind::Antigravity, sid, None);
            }
            out.source_note = if is_cli_session || sid.is_empty() {
                "Antigravity 新对话与工作区支持配置写入（CLI / ConversationService）".to_string()
            } else if sidecar_active {
                "已连接 Antigravity Sidecar：全部 6 列实时双向同步（流式收发与审批镜像）"
                    .to_string()
            } else {
                "已有 Antigravity 对话：桌面→ATP 实时单向同步（模型/等级/授权只读）；切「+ 新建对话」可写默认"
                    .to_string()
            };
        }
        HarnessKind::Dsh => {}
    }
    out
}

#[derive(Debug, Clone)]
pub struct MediumTurnParams {
    pub turn_id: String,
    pub harness: String,
    pub exe: String,
    pub acp_args: Vec<String>,
    pub cwd: Option<String>,
    pub project_id: Option<String>,
    pub session_id: Option<String>,
    pub session_title: Option<String>,
    pub permission_mode: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub sandbox_mode: Option<String>,
    pub execution_mode: Option<String>,
    pub fast_speed: Option<bool>,
    pub plan_mode: Option<bool>,
    pub chrome_enabled: Option<bool>,
    pub enabled_plugins: Vec<String>,
    pub attachments: Vec<TurnAttachment>,
    pub prompt: String,
    pub out_pipe: String,
}

/// Splits `context_router` attachments out from regular file/folder/image attachments.
pub(crate) fn split_context_router_attachments(
    attachments: &[TurnAttachment],
) -> (Vec<String>, Vec<TurnAttachment>) {
    let mut router_paths = Vec::new();
    let mut regular = Vec::with_capacity(attachments.len());
    for att in attachments {
        if att.kind == "context_router" {
            let trimmed = att.path.trim();
            if !trimmed.is_empty() {
                router_paths.push(trimmed.to_string());
            }
        } else {
            regular.push(att.clone());
        }
    }
    (router_paths, regular)
}

pub(crate) fn build_prompt_with_file_attachments(
    prompt: &str,
    attachments: &[TurnAttachment],
    include_images_as_paths: bool,
) -> String {
    let (router_paths, regular_atts) = split_context_router_attachments(attachments);
    let mut lines = Vec::new();
    for att in &regular_atts {
        if att.path.trim().is_empty() {
            continue;
        }
        if att.kind == "image" && !include_images_as_paths {
            continue;
        }
        let label = match att.kind.as_str() {
            "image" => "附加图片",
            "folder" => "附加文件夹",
            _ => "附加文件",
        };
        lines.push(format!("[{label}: {}]", att.path.trim()));
    }
    let mut base = if lines.is_empty() {
        prompt.to_string()
    } else if prompt.trim().is_empty() {
        lines.join("\n")
    } else {
        format!("{}\n\n{}", lines.join("\n"), prompt)
    };
    if !router_paths.is_empty() {
        let link = crate::pick::context_tree::format_compact_router_link(&router_paths);
        if !link.is_empty() {
            if base.trim().is_empty() {
                base = link;
            } else {
                base = format!("{base}\n\n{link}");
            }
        }
    }
    base
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_claude_transcript_stats_and_state_contracts() {
        let claude_raw = concat!(
            "{\"type\":\"user\",\"permissionMode\":\"acceptEdits\",\"message\":{\"content\":\"hello\"}}\n",
            "{\"type\":\"assistant\",\"message\":{\"model\":\"claude-sonnet-4-6\",\"content\":[{\"type\":\"text\",\"text\":\"world\"}],\"usage\":{\"input_tokens\":100,\"output_tokens\":25,\"cache_read_input_tokens\":10,\"cache_creation_input_tokens\":5}}}\n"
        );
        let msgs = parse_claude_code_transcript_lines(claude_raw);
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0].role, "user");
        assert_eq!(msgs[0].text, "hello");
        assert_eq!(msgs[1].role, "assistant");
        assert_eq!(msgs[1].text, "world");

        let stats = parse_claude_session_stats_lines("sess-valid-1", claude_raw);
        assert_eq!(stats.session_id, "sess-valid-1");
        assert_eq!(stats.turns, 1);
        assert_eq!(stats.input_tokens, 100);
        assert_eq!(stats.output_tokens, 25);
        assert_eq!(stats.total_tokens, 140);

        let (model, mode) = parse_claude_session_state_from_jsonl(claude_raw);
        assert_eq!(model.as_deref(), Some("claude-sonnet-4-6"));
        assert_eq!(mode.as_deref(), Some("acceptEdits"));
    }

    #[test]
    fn read_file_tail_utf8_and_load_session_stats_baseline_contracts() {
        let tmp = std::env::temp_dir().join(format!("atp-transcript-tail-{}.txt", std::process::id()));
        fs::write(&tmp, "line1\nline2\n中文结尾").expect("write temp file");
        let tail = read_file_tail_utf8(&tmp, 128).expect("read tail");
        assert!(tail.contains("中文结尾"));
        let _ = fs::remove_file(&tmp);

        let empty = load_session_stats(HarnessKind::ClaudeCode, "   ");
        assert_eq!(empty.turns, 0);
        assert_eq!(empty.session_id, "");

        let dsh = load_session_stats(HarnessKind::Dsh, "dsh-123");
        assert_eq!(dsh.harness, "dsh");
        assert_eq!(dsh.turns, 0);
    }

    #[test]
    fn sanitize_safe_session_id_blocks_path_traversal_and_special_chars() {
        assert_eq!(
            sanitize_safe_session_id("  e24053d6-71df-41af-99e1-98c7ff7f6a10  "),
            Some("e24053d6-71df-41af-99e1-98c7ff7f6a10")
        );
        assert_eq!(sanitize_safe_session_id("sess_01"), Some("sess_01"));
        for bad in [
            "",
            "   ",
            "..",
            "../secret",
            "..\\secret",
            "a/b",
            "a\\b",
            "C:evil",
            "id\0null",
            "a.b",
            &"x".repeat(129),
        ] {
            assert_eq!(sanitize_safe_session_id(bad), None, "must reject {bad:?}");
        }
        assert!(load_antigravity_transcript("../outside").is_empty());
        assert!(load_claude_code_transcript("..\\outside").is_empty());
    }

    #[test]
    fn infers_live_running_state_for_codex_claude_and_antigravity_transcripts() {
        let cx_busy = concat!(
            "{\"type\":\"event_msg\",\"payload\":{\"type\":\"task_started\"}}\n",
            "{\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":[]}}\n"
        );
        let cx_done = concat!(
            "{\"type\":\"event_msg\",\"payload\":{\"type\":\"task_started\"}}\n",
            "{\"type\":\"event_msg\",\"payload\":{\"type\":\"task_complete\"}}\n"
        );
        assert!(infer_codex_rollout_running(cx_busy, 5));
        assert!(!infer_codex_rollout_running(cx_busy, 901));
        assert!(!infer_codex_rollout_running(cx_done, 5));

        let cc_busy = "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"hi\"}}\n";
        let cc_tool = "{\"type\":\"assistant\",\"message\":{\"stop_reason\":\"tool_use\",\"content\":[]}}\n";
        let cc_done = "{\"type\":\"assistant\",\"message\":{\"stop_reason\":\"end_turn\",\"content\":[]}}\n";
        assert!(infer_claude_jsonl_running(cc_busy, 5));
        assert!(infer_claude_jsonl_running(cc_tool, 5));
        assert!(!infer_claude_jsonl_running(cc_done, 5));
        assert!(!infer_claude_jsonl_running(cc_busy, 901));

        let ag_busy = "{\"type\":\"PLANNER_RESPONSE\",\"status\":\"DONE\",\"tool_calls\":[{\"name\":\"read_file\"}]}\n{\"type\":\"GENERIC\",\"status\":\"DONE\",\"content\":\"tool output\"}\n";
        let ag_done = "{\"type\":\"PLANNER_RESPONSE\",\"status\":\"DONE\",\"content\":\"final answer\"}\n";
        let ag_streaming = "{\"type\":\"PLANNER_RESPONSE\",\"status\":\"RUNNING\",\"content\":\"thinking\"}\n";
        assert!(infer_antigravity_transcript_running(ag_busy, 5));
        assert!(infer_antigravity_transcript_running(ag_streaming, 5));
        assert!(!infer_antigravity_transcript_running(ag_done, 5));
        assert!(!infer_antigravity_transcript_running(ag_busy, 181));
    }

    #[test]
    fn inspect_antigravity_reply_snapshot_handles_over_40_messages_and_done_flag() {
        let mut lines = String::new();
        for i in 0..35 {
            lines.push_str(&format!(
                "{{\"step_index\":{},\"type\":\"USER_INPUT\",\"status\":\"DONE\",\"content\":\"question {i}\"}}\n",
                i * 2
            ));
            lines.push_str(&format!(
                "{{\"step_index\":{},\"type\":\"PLANNER_RESPONSE\",\"status\":\"DONE\",\"content\":\"answer {i}\"}}\n",
                i * 2 + 1
            ));
        }
        assert_eq!(parse_antigravity_transcript_lines(&lines).len(), 40);
        let base = inspect_antigravity_reply_snapshot(&lines);
        assert_eq!(base.assistant_reply_count, 35);
        assert_eq!(base.latest_reply_text, "answer 34");
        assert!(base.latest_reply_done);

        // Intermediate tool-call step (no text content) should not trigger text completion
        lines.push_str("{\"step_index\":70,\"type\":\"PLANNER_RESPONSE\",\"status\":\"DONE\",\"tool_calls\":[{\"name\":\"run_command\"}]}\n");
        let after_tool = inspect_antigravity_reply_snapshot(&lines);
        assert_eq!(after_tool.assistant_reply_count, 35);

        // Final reply (#36 assistant / >70 total lines) must be detected cleanly without 40-msg cap
        lines.push_str("{\"step_index\":71,\"type\":\"PLANNER_RESPONSE\",\"status\":\"DONE\",\"content\":\"answer 35\"}\n");
        let after_reply = inspect_antigravity_reply_snapshot(&lines);
        assert_eq!(after_reply.assistant_reply_count, 36);
        assert_eq!(after_reply.latest_step_index, Some(71));
        assert_eq!(after_reply.latest_reply_text, "answer 35");
        assert!(after_reply.latest_reply_done);
    }

    #[test]
    fn parse_antigravity_model_and_effort_strips_tiered_suffix() {
        assert_eq!(
            parse_antigravity_model_and_effort("gemini-4-hydrogen-tiered-high"),
            (Some("gemini-4-hydrogen".to_string()), Some("high".to_string()))
        );
        assert_eq!(
            parse_antigravity_model_and_effort("gemini-4-hydrogen-tiered-xhigh"),
            (Some("gemini-4-hydrogen".to_string()), Some("xhigh".to_string()))
        );
        assert_eq!(
            parse_antigravity_model_and_effort("gemini-4-neon-low"),
            (Some("gemini-4-neon".to_string()), Some("low".to_string()))
        );
    }

    #[test]
    fn build_prompt_with_file_attachments_places_compact_router_link_after_user_prompt() {
        let atts = vec![TurnAttachment {
            kind: "context_router".to_string(),
            path: r"C:\Users\tester\AppData\Local\AnythingToPrompt\captures\turn-1\router.json".to_string(),
            name: "router.json".to_string(),
        }];
        let out = build_prompt_with_file_attachments("① 这个不需要，删了", &atts, true);
        assert!(out.starts_with("① 这个不需要，删了\n\n"));
        assert!(out.contains("[📎 atp-context](file:///C:/Users/tester/AppData/Local/AnythingToPrompt/captures/turn-1/router.json)"));
    }

    #[test]
    fn antigravity_transcript_hides_internal_subagent_wakeup_envelope() {
        let lines = concat!(
            r#"{"step_index":1,"type":"USER_INPUT","status":"DONE","content":"<USER_REQUEST>\n回复OK就好\n</USER_REQUEST>"}"#, "\n",
            r#"{"step_index":2,"type":"PLANNER_RESPONSE","status":"DONE","content":"正在处理。"}"#, "\n",
            r#"{"step_index":3,"type":"SYSTEM_MESSAGE","status":"DONE","content":"[Message] timestamp=2026-12-14T05:01:14Z sender=3f1aec64-2931-4972-a124-3869cfd2a01e priority=MESSAGE_PRIORITY_HIGH content=OK"}"#, "\n",
            r#"{"step_index":4,"type":"PLANNER_RESPONSE","status":"DONE","content":"OK"}"#, "\n"
        );
        let msgs = parse_antigravity_transcript_lines(lines);
        assert_eq!(msgs.len(), 3);
        assert_eq!(msgs[0].role, "user");
        assert_eq!(msgs[0].text, "回复OK就好");
        assert_eq!(msgs[1].role, "assistant");
        assert_eq!(msgs[1].text, "正在处理。");
        assert_eq!(msgs[2].role, "assistant");
        assert_eq!(msgs[2].text, "OK");
    }
}

