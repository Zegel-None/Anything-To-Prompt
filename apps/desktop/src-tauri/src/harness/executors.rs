use super::*;

/// Runs strictly inside the medium-integrity broker process (or directly when app is already medium).
pub fn execute_harness_turn_in_medium(params: MediumTurnParams) {
    let full_pipe = if params.out_pipe.starts_with(r"\\.\pipe\") {
        params.out_pipe.clone()
    } else {
        format!(r"\\.\pipe\{}", params.out_pipe)
    };

    let Ok(mut pipe_writer) = fs::OpenOptions::new().write(true).open(&full_pipe) else {
        log::warn!("Medium harness worker failed to open stream pipe {full_pipe}");
        return;
    };

    if crate::acp::is_acp_harness_id(&params.harness) {
        let mode_choice = params
            .execution_mode
            .as_deref()
            .or(params.permission_mode.as_deref())
            .or(params.sandbox_mode.as_deref());
        let _ = crate::acp::run_acp_turn_in_medium(
            &params.turn_id,
            &params.harness,
            &params.exe,
            &params.acp_args,
            params.cwd.as_deref(),
            params.session_id.as_deref(),
            params.model.as_deref(),
            params.effort.as_deref(),
            mode_choice,
            &params.attachments,
            &params.prompt,
            &mut pipe_writer,
            true,
        );
        unregister_turn_pid(&params.turn_id);
        return;
    }

    match HarnessKind::parse(&params.harness) {
        HarnessKind::Antigravity => {
            run_antigravity_turn_in_medium(
                &params.turn_id,
                &params.exe,
                params.cwd.as_deref(),
                params.project_id.as_deref(),
                params.session_id.as_deref(),
                params.session_title.as_deref(),
                params.model.as_deref(),
                params.effort.as_deref(),
                params.execution_mode.as_deref(),
                params.plan_mode,
                &params.attachments,
                &params.prompt,
                &mut pipe_writer,
            );
        }
        HarnessKind::Codex => {
            run_codex_app_server_turn_in_medium(
                &params.turn_id,
                &params.exe,
                params.cwd.as_deref(),
                params.session_id.as_deref(),
                params.model.as_deref(),
                params.effort.as_deref(),
                params.sandbox_mode.as_deref(),
                params.fast_speed,
                params.plan_mode,
                &params.enabled_plugins,
                &params.attachments,
                &params.prompt,
                &mut pipe_writer,
            );
        }
        HarnessKind::ClaudeCode => {
            run_claude_code_turn_in_medium(
                &params.turn_id,
                &params.exe,
                params.cwd.as_deref(),
                params.session_id.as_deref(),
                params.permission_mode.as_deref(),
                params.model.as_deref(),
                params.effort.as_deref(),
                params.plan_mode,
                params.chrome_enabled,
                &params.attachments,
                &params.prompt,
                &mut pipe_writer,
            );
        }
        HarnessKind::Dsh => {
            emit_stream_event(
                &mut pipe_writer,
                &HarnessStreamEvent {
                    turn_id: params.turn_id.clone(),
                    harness: "dsh".to_string(),
                    kind: "error".to_string(),
                    session_id: None,
                    text: None,
                    tool_name: None,
                    error: Some("DSH 使用原生 WebView 发送通道".to_string()),
                },
            );
        }
    }
    unregister_turn_pid(&params.turn_id);
}

fn process_antigravity_stream_frame(
    turn_id: &str,
    cancel_flag: &std::sync::Arc<AtomicBool>,
    stream_active_sid: &mut Option<String>,
    stream_terminal_emitted: &mut bool,
    frame: AntigravitySidecarStreamFrame,
    pipe_writer: &mut impl Write,
) -> bool {
    if cancel_flag.load(Ordering::Acquire) {
        *stream_terminal_emitted = true;
        emit_stream_event(
            pipe_writer,
            &HarnessStreamEvent {
                turn_id: turn_id.to_string(),
                harness: "antigravity".to_string(),
                kind: "error".to_string(),
                session_id: frame.conversation_id.or_else(|| stream_active_sid.clone()),
                text: None,
                tool_name: None,
                error: Some("已取消本次发送".to_string()),
            },
        );
        return false;
    }
    if let Some(ref cid) = frame.conversation_id {
        if !cid.trim().is_empty() {
            bind_sidecar_cancel_conversation(turn_id, cid);
            *stream_active_sid = Some(cid.clone());
        }
    }
    match frame.kind.as_str() {
        "heartbeat" => true,
        "started" => {
            if let Some(ref sid) = *stream_active_sid {
                emit_stream_event(
                    pipe_writer,
                    &HarnessStreamEvent {
                        turn_id: turn_id.to_string(),
                        harness: "antigravity".to_string(),
                        kind: "session".to_string(),
                        session_id: Some(sid.to_string()),
                        text: None,
                        tool_name: None,
                        error: None,
                    },
                );
            }
            emit_stream_event(
                pipe_writer,
                &HarnessStreamEvent {
                    turn_id: turn_id.to_string(),
                    harness: "antigravity".to_string(),
                    kind: "tool".to_string(),
                    session_id: stream_active_sid.clone(),
                    text: None,
                    tool_name: Some("已通过协议流投递至 Antigravity，实时接收回复…".to_string()),
                    error: None,
                },
            );
            true
        }
        "tool" => {
            if frame.tool_name.is_some() {
                emit_stream_event(
                    pipe_writer,
                    &HarnessStreamEvent {
                        turn_id: turn_id.to_string(),
                        harness: "antigravity".to_string(),
                        kind: "tool".to_string(),
                        session_id: stream_active_sid.clone(),
                        text: None,
                        tool_name: frame.tool_name,
                        error: None,
                    },
                );
            }
            true
        }
        "replace" => {
            if frame.text.is_some() {
                emit_stream_event(
                    pipe_writer,
                    &HarnessStreamEvent {
                        turn_id: turn_id.to_string(),
                        harness: "antigravity".to_string(),
                        kind: "replace".to_string(),
                        session_id: stream_active_sid.clone(),
                        text: frame.text,
                        tool_name: None,
                        error: None,
                    },
                );
            }
            true
        }
        "waiting_interaction" => {
            if let (Some(apr), Some(meta)) = (frame.approval, frame.interaction_meta) {
                let apr_id = apr.approval_id.clone();
                let title = apr.title.clone();
                let Ok(json_payload) = serde_json::to_string(&apr) else {
                    return true;
                };
                let rx = register_approval_waiter(turn_id, &apr_id);
                emit_stream_event(
                    pipe_writer,
                    &HarnessStreamEvent {
                        turn_id: turn_id.to_string(),
                        harness: "antigravity".to_string(),
                        kind: "approval_request".to_string(),
                        session_id: stream_active_sid.clone(),
                        text: Some(json_payload),
                        tool_name: Some(title),
                        error: None,
                    },
                );
                let cancel_for_waiter = cancel_flag.clone();
                let apr_id_cleanup = apr_id.clone();
                let _ = std::thread::Builder::new()
                    .name("atp-ag-apr-waiter".to_string())
                    .spawn(move || {
                        let decision = match rx.recv_timeout(Duration::from_secs(180)) {
                            Ok(d) => d,
                            Err(_) => {
                                unregister_approval_waiter(&apr_id_cleanup);
                                return;
                            }
                        };
                        if cancel_for_waiter.load(Ordering::Acquire) {
                            unregister_approval_waiter(&apr_id_cleanup);
                            return;
                        }
                        let lower = decision.trim().to_ascii_lowercase();
                        let allow = matches!(lower.as_str(), "accept" | "acceptforsession");
                        let reply_req = crate::harness_sync::AntigravitySidecarRequest {
                            action: "respond_interaction".to_string(),
                            conversation_id: Some(meta.cascade_id.clone()),
                            interaction_meta: Some(meta),
                            allow: Some(allow),
                            ..Default::default()
                        };
                        if let Err(err) = crate::harness_sync::call_antigravity_sidecar_fast(&reply_req) {
                            log::warn!("[AG-BRIDGE] respond_interaction failed ({apr_id_cleanup}): {err}");
                        }
                    });
            }
            true
        }
        "interaction_resolved" => {
            if let Some(apr_id) = frame.approval_id {
                unregister_approval_waiter(&apr_id);
                emit_stream_event(
                    pipe_writer,
                    &HarnessStreamEvent {
                        turn_id: turn_id.to_string(),
                        harness: "antigravity".to_string(),
                        kind: "approval_resolved".to_string(),
                        session_id: stream_active_sid.clone(),
                        text: Some(apr_id),
                        tool_name: Some("Antigravity 审批已处理".to_string()),
                        error: None,
                    },
                );
            }
            true
        }
        "completed" => {
            *stream_terminal_emitted = true;
            emit_stream_event(
                pipe_writer,
                &HarnessStreamEvent {
                    turn_id: turn_id.to_string(),
                    harness: "antigravity".to_string(),
                    kind: "completed".to_string(),
                    session_id: stream_active_sid.clone(),
                    text: frame.text,
                    tool_name: None,
                    error: None,
                },
            );
            false
        }
        "error" => {
            *stream_terminal_emitted = true;
            emit_stream_event(
                pipe_writer,
                &HarnessStreamEvent {
                    turn_id: turn_id.to_string(),
                    harness: "antigravity".to_string(),
                    kind: "error".to_string(),
                    session_id: stream_active_sid.clone(),
                    text: None,
                    tool_name: None,
                    error: Some(
                        frame
                            .error
                            .unwrap_or_else(|| "Antigravity 流式回合失败".to_string()),
                    ),
                },
            );
            false
        }
        _ => true,
    }
}

pub(super) fn try_run_antigravity_via_desktop_sidecar(
    turn_id: &str,
    project_id: Option<&str>,
    session_id: Option<&str>,
    session_title: Option<&str>,
    model: Option<&str>,
    effort: Option<&str>,
    execution_mode: Option<&str>,
    plan_mode: Option<bool>,
    attachments: &[TurnAttachment],
    raw_prompt: &str,
    legacy_full_prompt: &str,
    pipe_writer: &mut impl Write,
) -> bool {
    let target_sid = session_id
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && *s != "__new__");
    let cancel_flag = register_sidecar_cancel(turn_id, target_sid);
    let resolved_model_clean = model
        .map(|s| s.trim().replace('\0', ""))
        .filter(|s| !s.is_empty());
    let clean_project_id = project_id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let clean_title = session_title
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());

    // Primary protocol path: Connect-RPC StreamAgentStateUpdates + SaveMediaAsArtifact + SendUserCascadeMessage
    let (sidecar_prompt, image_attachments) =
        build_antigravity_sidecar_prompt(raw_prompt, attachments);
    let stream_req = crate::harness_sync::AntigravitySidecarRequest {
        action: "stream_turn".to_string(),
        conversation_id: target_sid.map(|s| s.replace('\0', "")),
        project_id: clean_project_id.clone(),
        prompt: Some(sidecar_prompt),
        title: clean_title.clone(),
        model: resolved_model_clean.clone(),
        effort: effort.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        permission_mode: execution_mode.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        plan_mode,
        attachments: image_attachments,
        ..Default::default()
    };

    let mut stream_active_sid: Option<String> = target_sid.map(|s| s.to_string());
    let mut stream_terminal_emitted = false;
    let first_stream_res = crate::harness_sync::stream_antigravity_sidecar(
        &stream_req,
        &mut |frame| {
            process_antigravity_stream_frame(
                turn_id,
                &cancel_flag,
                &mut stream_active_sid,
                &mut stream_terminal_emitted,
                frame,
                pipe_writer,
            )
        },
    );
    match first_stream_res {
        Ok(()) => {
            if !stream_terminal_emitted {
                emit_stream_event(
                    pipe_writer,
                    &HarnessStreamEvent {
                        turn_id: turn_id.to_string(),
                        harness: "antigravity".to_string(),
                        kind: "completed".to_string(),
                        session_id: stream_active_sid,
                        text: None,
                        tool_name: None,
                        error: None,
                    },
                );
            }
            return true;
        }
        Err(e) if e.starts_with("LEGACY_SIDECAR:") || e.starts_with("PROTOCOL_UNSUPPORTED:") => {}
        Err(e) if e.starts_with("SIDE_OFFLINE:") => {
            let mut use_legacy_fallback = false;
            if let Some(exe) = resolve_antigravity_desktop_exe() {
                emit_stream_event(
                    pipe_writer,
                    &HarnessStreamEvent {
                        turn_id: turn_id.to_string(),
                        harness: "antigravity".to_string(),
                        kind: "tool".to_string(),
                        session_id: target_sid.map(|s| s.to_string()),
                        text: None,
                        tool_name: Some("正在后台静默启动 Antigravity…".to_string()),
                        error: None,
                    },
                );
                if !is_process_name_running("antigravity.exe") {
                    let _ = launch_desktop_app_silently(&exe, "antigravity.exe");
                }
                let deadline = Instant::now() + Duration::from_secs(25);
                let mut woken_ok = false;
                while Instant::now() < deadline && !cancel_flag.load(Ordering::Acquire) {
                    std::thread::sleep(Duration::from_millis(600));
                    match crate::harness_sync::stream_antigravity_sidecar(
                        &stream_req,
                        &mut |frame| {
                            process_antigravity_stream_frame(
                                turn_id,
                                &cancel_flag,
                                &mut stream_active_sid,
                                &mut stream_terminal_emitted,
                                frame,
                                pipe_writer,
                            )
                        },
                    ) {
                        Ok(()) => {
                            woken_ok = true;
                            break;
                        }
                        Err(err2) if err2.starts_with("SIDE_OFFLINE:") => continue,
                        Err(err2)
                            if err2.starts_with("LEGACY_SIDECAR:")
                                || err2.starts_with("PROTOCOL_UNSUPPORTED:") =>
                        {
                            use_legacy_fallback = true;
                            break;
                        }
                        Err(err2) => {
                            emit_stream_event(
                                pipe_writer,
                                &HarnessStreamEvent {
                                    turn_id: turn_id.to_string(),
                                    harness: "antigravity".to_string(),
                                    kind: "error".to_string(),
                                    session_id: stream_active_sid,
                                    text: None,
                                    tool_name: None,
                                    error: Some(format!("Antigravity Sidecar 通信失败: {err2}")),
                                },
                            );
                            return true;
                        }
                    }
                }
                if woken_ok {
                    if !stream_terminal_emitted {
                        emit_stream_event(
                            pipe_writer,
                            &HarnessStreamEvent {
                                turn_id: turn_id.to_string(),
                                harness: "antigravity".to_string(),
                                kind: "completed".to_string(),
                                session_id: stream_active_sid,
                                text: None,
                                tool_name: None,
                                error: None,
                            },
                        );
                    }
                    return true;
                }
            }
            if cancel_flag.load(Ordering::Acquire) {
                emit_stream_event(
                    pipe_writer,
                    &HarnessStreamEvent {
                        turn_id: turn_id.to_string(),
                        harness: "antigravity".to_string(),
                        kind: "error".to_string(),
                        session_id: target_sid.map(|s| s.to_string()),
                        text: None,
                        tool_name: None,
                        error: Some("已取消本次发送".to_string()),
                    },
                );
                return true;
            }
            if !use_legacy_fallback {
                emit_stream_event(
                    pipe_writer,
                    &HarnessStreamEvent {
                        turn_id: turn_id.to_string(),
                        harness: "antigravity".to_string(),
                        kind: "error".to_string(),
                        session_id: target_sid.map(|s| s.to_string()),
                        text: None,
                        tool_name: None,
                        error: Some(
                            "Antigravity 后台启动超时，Sidecar 尚未就绪：可点击抽屉右上角按钮拉起 Antigravity 桌面端后重试。"
                                .to_string(),
                        ),
                    },
                );
                return true;
            }
        }
        Err(e) => {
            emit_stream_event(
                pipe_writer,
                &HarnessStreamEvent {
                    turn_id: turn_id.to_string(),
                    harness: "antigravity".to_string(),
                    kind: "error".to_string(),
                    session_id: stream_active_sid,
                    text: None,
                    tool_name: None,
                    error: Some(format!("Antigravity Sidecar 流通信失败: {e}")),
                },
            );
            return true;
        }
    }
    let prompt = legacy_full_prompt;
    let gemini_dir = super::local_options::resolve_antigravity_gemini_dir();
    let (baseline_byte_offset, baseline_reply_count) =
        match (&gemini_dir, target_sid.and_then(super::transcript::sanitize_safe_session_id)) {
            (Some(g), Some(sid)) => {
                let tp = g
                    .join("antigravity")
                    .join("brain")
                    .join(sid)
                    .join(".system_generated")
                    .join("logs")
                    .join("transcript.jsonl");
            let len = fs::metadata(&tp).map(|m| m.len()).unwrap_or(0);
            let cnt = fs::read_to_string(&tp)
                .ok()
                .map(|raw| inspect_antigravity_reply_snapshot(&raw).assistant_reply_count)
                .unwrap_or(0);
            (len, cnt)
        }
        _ => (0, 0),
    };

    let clean_prompt = prompt.replace('\0', "");
    let req = if let Some(sid) = target_sid {
        crate::harness_sync::AntigravitySidecarRequest {
            action: "send_message".to_string(),
            conversation_id: Some(sid.replace('\0', "")),
            project_id: clean_project_id,
            prompt: Some(clean_prompt),
            title: Some("Anything-to-Prompt".to_string()),
            model: None,
            ..Default::default()
        }
    } else {
        crate::harness_sync::AntigravitySidecarRequest {
            action: "new_conversation".to_string(),
            conversation_id: None,
            project_id: clean_project_id,
            prompt: Some(clean_prompt),
            title: clean_title,
            model: resolved_model_clean,
            ..Default::default()
        }
    };

    let resp = match crate::harness_sync::call_antigravity_sidecar(&req) {
        Ok(r) => r,
        Err(e) if e.starts_with("SIDE_OFFLINE:") => {
            // Antigravity Desktop is closed or sidecar is still booting: silently launch it in the
            // background (minimized without activating!) and wait for the sidecar pipe to connect.
            let mut woken: Option<crate::harness_sync::AntigravitySidecarResponse> = None;
            if let Some(exe) = resolve_antigravity_desktop_exe() {
                emit_stream_event(
                    pipe_writer,
                    &HarnessStreamEvent {
                        turn_id: turn_id.to_string(),
                        harness: "antigravity".to_string(),
                        kind: "tool".to_string(),
                        session_id: target_sid.map(|s| s.to_string()),
                        text: None,
                        tool_name: Some("正在后台静默启动 Antigravity…".to_string()),
                        error: None,
                    },
                );
                if !is_process_name_running("antigravity.exe") {
                    let _ = launch_desktop_app_silently(&exe, "antigravity.exe");
                }
                let deadline = Instant::now() + Duration::from_secs(25);
                while Instant::now() < deadline && !cancel_flag.load(Ordering::Acquire) {
                    std::thread::sleep(Duration::from_millis(600));
                    match crate::harness_sync::call_antigravity_sidecar(&req) {
                        Ok(r) => {
                            woken = Some(r);
                            break;
                        }
                        Err(err2) if err2.starts_with("SIDE_OFFLINE:") => continue,
                        Err(err2) => {
                            emit_stream_event(
                                pipe_writer,
                                &HarnessStreamEvent {
                                    turn_id: turn_id.to_string(),
                                    harness: "antigravity".to_string(),
                                    kind: "error".to_string(),
                                    session_id: target_sid.map(|s| s.to_string()),
                                    text: None,
                                    tool_name: None,
                                    error: Some(format!("Antigravity Sidecar 通信失败: {err2}")),
                                },
                            );
                            return true;
                        }
                    }
                }
            }
            if let Some(r) = woken {
                r
            } else {
                emit_stream_event(
                    pipe_writer,
                    &HarnessStreamEvent {
                        turn_id: turn_id.to_string(),
                        harness: "antigravity".to_string(),
                        kind: "error".to_string(),
                        session_id: target_sid.map(|s| s.to_string()),
                        text: None,
                        tool_name: None,
                        error: Some(
                            "Antigravity 后台启动超时，Sidecar 尚未就绪：可点击抽屉右上角按钮拉起 Antigravity 桌面端后重试。"
                                .to_string(),
                        ),
                    },
                );
                return true;
            }
        }
        Err(e) => {
            emit_stream_event(
                pipe_writer,
                &HarnessStreamEvent {
                    turn_id: turn_id.to_string(),
                    harness: "antigravity".to_string(),
                    kind: "error".to_string(),
                    session_id: target_sid.map(|s| s.to_string()),
                    text: None,
                    tool_name: None,
                    error: Some(format!("Antigravity Sidecar 通信失败: {e}")),
                },
            );
            return true;
        }
    };

    if !resp.ok {
        emit_stream_event(
            pipe_writer,
            &HarnessStreamEvent {
                turn_id: turn_id.to_string(),
                harness: "antigravity".to_string(),
                kind: "error".to_string(),
                session_id: resp.conversation_id.or_else(|| target_sid.map(|s| s.to_string())),
                text: None,
                tool_name: None,
                error: Some(
                    resp.error
                        .unwrap_or_else(|| "Antigravity 桌面端投递失败".to_string()),
                ),
            },
        );
        return true;
    }

    let resolved_sid = resp
        .conversation_id
        .or_else(|| target_sid.map(|s| s.to_string()));
    if let Some(ref sid) = resolved_sid {
        emit_stream_event(
            pipe_writer,
            &HarnessStreamEvent {
                turn_id: turn_id.to_string(),
                harness: "antigravity".to_string(),
                kind: "session".to_string(),
                session_id: Some(sid.clone()),
                text: None,
                tool_name: None,
                error: None,
            },
        );
    }
    emit_stream_event(
        pipe_writer,
        &HarnessStreamEvent {
            turn_id: turn_id.to_string(),
            harness: "antigravity".to_string(),
            kind: "tool".to_string(),
            session_id: resolved_sid.clone(),
            text: None,
            tool_name: Some("已静默投递至 Antigravity 桌面端，等待回复".to_string()),
            error: None,
        },
    );

    // Tail transcript.jsonl silently in the background until Antigravity finishes the turn
    if let (Some(g), Some(sid)) = (
        gemini_dir,
        resolved_sid
            .as_deref()
            .and_then(super::transcript::sanitize_safe_session_id),
    ) {
        use std::io::{Read, Seek, SeekFrom};

        let tp = g
            .join("antigravity")
            .join("brain")
            .join(sid)
            .join(".system_generated")
            .join("logs")
            .join("transcript.jsonl");
        let start = std::time::Instant::now();
        let mut last_reply = String::new();
        let mut last_reply_done = false;
        let mut last_change_at: Option<std::time::Instant> = None;
        let mut offset_reset = false;
        let mut saw_running = false;
        let mut idle_streak: u8 = 0;
        let mut last_ag_running: Option<bool> = None;
        let mut tick: u32 = 0;

        let read_turn_snapshot = |reset_flag: &mut bool| -> Option<AntigravityReplySnapshot> {
            let file_len = fs::metadata(&tp).map(|m| m.len()).unwrap_or(0);
            if !*reset_flag && file_len < baseline_byte_offset {
                *reset_flag = true;
            }
            if !*reset_flag {
                if file_len <= baseline_byte_offset {
                    return None;
                }
                let mut f = fs::File::open(&tp).ok()?;
                f.seek(SeekFrom::Start(baseline_byte_offset)).ok()?;
                let mut buf = Vec::new();
                f.read_to_end(&mut buf).ok()?;
                let delta = String::from_utf8_lossy(&buf);
                Some(inspect_antigravity_reply_snapshot(&delta))
            } else {
                let raw = fs::read_to_string(&tp).ok()?;
                let snap = inspect_antigravity_reply_snapshot(&raw);
                if snap.assistant_reply_count > baseline_reply_count {
                    Some(snap)
                } else {
                    None
                }
            }
        };

        while start.elapsed() < std::time::Duration::from_secs(600)
            && (saw_running
                || last_ag_running == Some(true)
                || start.elapsed() < std::time::Duration::from_secs(180))
        {
            if cancel_flag.load(Ordering::Acquire) {
                emit_stream_event(
                    pipe_writer,
                    &HarnessStreamEvent {
                        turn_id: turn_id.to_string(),
                        harness: "antigravity".to_string(),
                        kind: "error".to_string(),
                        session_id: Some(sid.to_string()),
                        text: None,
                        tool_name: None,
                        error: Some("已取消本次发送".to_string()),
                    },
                );
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
            tick = tick.wrapping_add(1);

            if let Some(snap) = read_turn_snapshot(&mut offset_reset) {
                saw_running = true;
                if !snap.latest_reply_text.is_empty() {
                    if snap.latest_reply_text != last_reply {
                        last_reply = snap.latest_reply_text;
                        last_reply_done = snap.latest_reply_done;
                        last_change_at = Some(std::time::Instant::now());
                        emit_stream_event(
                            pipe_writer,
                            &HarnessStreamEvent {
                                turn_id: turn_id.to_string(),
                                harness: "antigravity".to_string(),
                                kind: "replace".to_string(),
                                session_id: Some(sid.to_string()),
                                text: Some(last_reply.clone()),
                                tool_name: None,
                                error: None,
                            },
                        );
                    } else {
                        last_reply_done = snap.latest_reply_done;
                    }
                }
            }

            if last_change_at.is_some() || tick % 2 == 0 {
                let ag_running = crate::harness_sync::query_antigravity_conversation_running(sid);
                last_ag_running = ag_running;
                if ag_running == Some(true) {
                    saw_running = true;
                    idle_streak = 0;
                }
            }

            if let Some(changed) = last_change_at {
                let ready = (last_reply_done && last_ag_running == Some(false))
                    || (last_reply_done
                        && last_ag_running.is_none()
                        && changed.elapsed() >= std::time::Duration::from_millis(500))
                    || (last_ag_running != Some(true)
                        && changed.elapsed() >= std::time::Duration::from_millis(1200));
                if ready {
                    emit_stream_event(
                        pipe_writer,
                        &HarnessStreamEvent {
                            turn_id: turn_id.to_string(),
                            harness: "antigravity".to_string(),
                            kind: "completed".to_string(),
                            session_id: Some(sid.to_string()),
                            text: Some(last_reply),
                            tool_name: None,
                            error: None,
                        },
                    );
                    return true;
                }
            } else if saw_running
                && start.elapsed() >= std::time::Duration::from_secs(2)
                && last_ag_running == Some(false)
            {
                idle_streak = idle_streak.saturating_add(1);
                if idle_streak >= 2 {
                    let final_text = read_turn_snapshot(&mut offset_reset)
                        .map(|s| s.latest_reply_text)
                        .filter(|s| !s.trim().is_empty());
                    emit_stream_event(
                        pipe_writer,
                        &HarnessStreamEvent {
                            turn_id: turn_id.to_string(),
                            harness: "antigravity".to_string(),
                            kind: "completed".to_string(),
                            session_id: Some(sid.to_string()),
                            text: final_text,
                            tool_name: None,
                            error: None,
                        },
                    );
                    return true;
                }
            } else {
                idle_streak = 0;
            }
        }

        // Timed out waiting for transcript update — surface explicit error instead of silent success
        if last_reply.is_empty() {
            emit_stream_event(
                pipe_writer,
                &HarnessStreamEvent {
                    turn_id: turn_id.to_string(),
                    harness: "antigravity".to_string(),
                    kind: "error".to_string(),
                    session_id: Some(sid.to_string()),
                    text: None,
                    tool_name: None,
                    error: Some("等待 Antigravity 回复超时，请切换到 Antigravity 窗口确认".to_string()),
                },
            );
            return true;
        }
    }

    emit_stream_event(
        pipe_writer,
        &HarnessStreamEvent {
            turn_id: turn_id.to_string(),
            harness: "antigravity".to_string(),
            kind: "completed".to_string(),
            session_id: resolved_sid,
            text: None,
            tool_name: None,
            error: None,
        },
    );
    true
}

pub(super) fn run_antigravity_turn_in_medium(
    turn_id: &str,
    exe: &str,
    cwd: Option<&str>,
    project_id: Option<&str>,
    session_id: Option<&str>,
    session_title: Option<&str>,
    model: Option<&str>,
    effort: Option<&str>,
    execution_mode: Option<&str>,
    plan_mode: Option<bool>,
    attachments: &[TurnAttachment],
    prompt: &str,
    pipe_writer: &mut impl Write,
) {
    let full_prompt = build_prompt_with_file_attachments(prompt, attachments, true).replace('\0', "");
    let resolved_model = model
        .map(|m| resolve_antigravity_model_for_effort(m, effort))
        .filter(|s| !s.is_empty());
    // Determine whether target is an Antigravity CLI conversation vs Antigravity Desktop conversation.
    // CRITICAL: Desktop conversations live in `~/.gemini/antigravity` and are unknown to `agy acp`
    // (`Session not found` after ~12s, which would otherwise fall back to `session/new` and hijack the
    // message into an orphan CLI session!). Always route Desktop conversations directly to the official
    // `agentapi` Desktop sidecar FIRST (~0.3s silent delivery into the live Desktop conversation).
    let is_cli_target = match (session_id, project_id) {
        (Some(sid), _) if !sid.trim().is_empty() => is_antigravity_cli_conversation(sid),
        (_, Some("default-cli-project")) => true,
        _ => false,
    };
    let effective_mode = if plan_mode == Some(true) {
        Some("plan")
    } else {
        execution_mode
    };

    let bridge_enabled = crate::config::AppConfig::load_or_create().antigravity_bridge_enabled;
    if !is_cli_target
        && bridge_enabled
        && try_run_antigravity_via_desktop_sidecar(
            turn_id,
            project_id,
            session_id,
            session_title,
            resolved_model.as_deref(),
            effort,
            execution_mode,
            plan_mode,
            attachments,
            prompt,
            &full_prompt,
            pipe_writer,
        )
    {
        return;
    }
    // Primary path for Antigravity CLI conversations (or fallback when Desktop sidecar is unavailable):
    // official `agy acp` (Antigravity built-in ACP v1 server).
    if exe.trim().is_empty() || !Path::new(exe).is_file() {
        emit_stream_event(
            pipe_writer,
            &HarnessStreamEvent {
                turn_id: turn_id.to_string(),
                harness: "antigravity".to_string(),
                kind: "error".to_string(),
                session_id: None,
                text: None,
                tool_name: None,
                error: Some("未找到本机 Antigravity CLI (agy.exe)，请确认已安装".to_string()),
            },
        );
        return;
    }
    let acp_args = vec!["acp".to_string()];
    if crate::acp::run_acp_turn_in_medium(
        turn_id,
        "antigravity",
        exe,
        &acp_args,
        cwd,
        session_id,
        resolved_model.as_deref(),
        effort,
        effective_mode,
        attachments,
        prompt,
        pipe_writer,
        false,
    ) {
        return;
    }

    let mut cmd = Command::new(exe);
    cmd.args(["--output-format", "stream-json"]);
    if let Some(ref m) = resolved_model {
        cmd.args(["--model", m]);
    }
    if let Some(e) = effort.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        cmd.args(["--effort", e]);
    }
    if plan_mode == Some(true) {
        cmd.args(["--mode", "plan"]);
    } else if let Some(mode) = execution_mode.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        match mode {
            "turbo" => {
                cmd.arg("--dangerously-skip-permissions");
                cmd.args(["--mode", "auto"]);
            }
            "auto" => {
                cmd.args(["--mode", "auto"]);
            }
            "default" | "accept-edits" => {
                cmd.args(["--mode", "accept-edits"]);
            }
            "request-review" => {
                cmd.args(["--mode", "default"]);
            }
            "plan" => {
                cmd.args(["--mode", "plan"]);
            }
            _ => {}
        }
    }
    for att in attachments {
        if att.kind == "folder" && !att.path.trim().is_empty() && Path::new(att.path.trim()).is_dir() {
            cmd.args(["--add-dir", att.path.trim()]);
        }
    }
    if let Some(sid) = session_id.filter(|s| !s.trim().is_empty()) {
        cmd.args(["--conversation", sid.trim()]);
    } else if let Some(pid) =
        project_id.filter(|s| !s.trim().is_empty() && *s != "outside-of-project")
    {
        if pid != "default-cli-project" {
            cmd.args(["--project", pid.trim()]);
        }
    }
    let bounded_print = crate::harness_sync::bound_cli_prompt_arg(&full_prompt);
    cmd.arg(format!("--print={bounded_print}"));
    if let Some(dir) = resolve_effective_workspace_dir(cwd) {
        cmd.current_dir(&dir);
    }
    cmd.creation_flags(CREATE_NO_WINDOW.0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            emit_stream_event(
                pipe_writer,
                &HarnessStreamEvent {
                    turn_id: turn_id.to_string(),
                    harness: "antigravity".to_string(),
                    kind: "error".to_string(),
                    session_id: None,
                    text: None,
                    tool_name: None,
                    error: Some(format!("启动 agy.exe 失败: {e}")),
                },
            );
            return;
        }
    };

    register_turn_pid(turn_id, child.id());

    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return;
    };
    let stderr_handle = child.stderr.take().map(|mut se| {
        std::thread::spawn(move || {
            let mut buf = String::new();
            let mut limited = std::io::Read::take(&mut se, 64 * 1024);
            let _ = std::io::Read::read_to_string(&mut limited, &mut buf);
            buf
        })
    });

    let reader = BufReader::new(stdout);
    let mut resolved_session_id = session_id.map(|s| s.to_string());
    let mut emitted_any_delta = false;
    let mut completed = false;

    for line in reader.lines().map_while(Result::ok) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            continue;
        };
        let event_name = v
            .get("event")
            .or_else(|| v.get("type"))
            .and_then(|s| s.as_str())
            .unwrap_or("");

        match event_name {
            "init" => {
                if let Some(cid) = v.get("conversation_id").and_then(|s| s.as_str()) {
                    if !cid.trim().is_empty() {
                        resolved_session_id = Some(cid.to_string());
                        emit_stream_event(
                            pipe_writer,
                            &HarnessStreamEvent {
                                turn_id: turn_id.to_string(),
                                harness: "antigravity".to_string(),
                                kind: "session".to_string(),
                                session_id: Some(cid.to_string()),
                                text: None,
                                tool_name: None,
                                error: None,
                            },
                        );
                    }
                }
            }
            "step_update" => {
                let step_type = v.get("step_type").and_then(|s| s.as_str()).unwrap_or("");
                if let Some(delta) = v.get("text_delta").and_then(|s| s.as_str()) {
                    if !delta.is_empty() {
                        emitted_any_delta = true;
                        emit_stream_event(
                            pipe_writer,
                            &HarnessStreamEvent {
                                turn_id: turn_id.to_string(),
                                harness: "antigravity".to_string(),
                                kind: "delta".to_string(),
                                session_id: resolved_session_id.clone(),
                                text: Some(delta.to_string()),
                                tool_name: None,
                                error: None,
                            },
                        );
                    }
                } else if step_type == "tool" {
                    if let Some(tool) = v.get("tool_name").and_then(|s| s.as_str()) {
                        emit_stream_event(
                            pipe_writer,
                            &HarnessStreamEvent {
                                turn_id: turn_id.to_string(),
                                harness: "antigravity".to_string(),
                                kind: "tool".to_string(),
                                session_id: resolved_session_id.clone(),
                                text: None,
                                tool_name: Some(tool.to_string()),
                                error: None,
                            },
                        );
                    }
                }
            }
            "result" => {
                completed = true;
                let res_obj = v.get("result").unwrap_or(&v);
                let status = res_obj
                    .get("status")
                    .and_then(|s| s.as_str())
                    .unwrap_or("SUCCESS");
                if status.eq_ignore_ascii_case("ERROR") || status.eq_ignore_ascii_case("FAILURE") {
                    let err_msg = res_obj
                        .get("error")
                        .and_then(|s| s.as_str())
                        .unwrap_or("Antigravity 执行失败")
                        .to_string();
                    emit_stream_event(
                        pipe_writer,
                        &HarnessStreamEvent {
                            turn_id: turn_id.to_string(),
                            harness: "antigravity".to_string(),
                            kind: "error".to_string(),
                            session_id: resolved_session_id.clone(),
                            text: None,
                            tool_name: None,
                            error: Some(err_msg),
                        },
                    );
                } else {
                    let final_text = res_obj
                        .get("response")
                        .and_then(|s| s.as_str())
                        .map(|s| s.to_string());
                    if !emitted_any_delta {
                        if let Some(ref text) = final_text {
                            if !text.is_empty() {
                                emit_stream_event(
                                    pipe_writer,
                                    &HarnessStreamEvent {
                                        turn_id: turn_id.to_string(),
                                        harness: "antigravity".to_string(),
                                        kind: "replace".to_string(),
                                        session_id: resolved_session_id.clone(),
                                        text: Some(text.clone()),
                                        tool_name: None,
                                        error: None,
                                    },
                                );
                            }
                        }
                    }
                    emit_stream_event(
                        pipe_writer,
                        &HarnessStreamEvent {
                            turn_id: turn_id.to_string(),
                            harness: "antigravity".to_string(),
                            kind: "completed".to_string(),
                            session_id: resolved_session_id.clone(),
                            text: final_text,
                            tool_name: None,
                            error: None,
                        },
                    );
                }
            }
            _ => {}
        }
    }

    let status = child.wait();
    let stderr_text = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    if !completed {
        let ok = status.map(|s| s.success()).unwrap_or(false);
        if ok {
            emit_stream_event(
                pipe_writer,
                &HarnessStreamEvent {
                    turn_id: turn_id.to_string(),
                    harness: "antigravity".to_string(),
                    kind: "completed".to_string(),
                    session_id: resolved_session_id,
                    text: None,
                    tool_name: None,
                    error: None,
                },
            );
        } else {
            let err = if stderr_text.trim().is_empty() {
                "Antigravity 进程异常退出".to_string()
            } else {
                stderr_text.trim().chars().take(280).collect()
            };
            emit_stream_event(
                pipe_writer,
                &HarnessStreamEvent {
                    turn_id: turn_id.to_string(),
                    harness: "antigravity".to_string(),
                    kind: "error".to_string(),
                    session_id: resolved_session_id,
                    text: None,
                    tool_name: None,
                    error: Some(err),
                },
            );
        }
    }
}

pub(super) fn send_jsonrpc_line(stdin: &mut impl Write, val: &serde_json::Value) -> std::io::Result<()> {
    let line = serde_json::to_string(val)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    writeln!(stdin, "{line}")?;
    stdin.flush()
}

pub fn build_codex_config_batch_write_edits(
    model: Option<&str>,
    effort: Option<&str>,
    sandbox_mode: Option<&str>,
    fast_speed: Option<bool>,
) -> Vec<serde_json::Value> {
    let mut edits: Vec<serde_json::Value> = Vec::new();
    if let Some(m) = model.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        if m == "default" {
            edits.push(serde_json::json!({
                "keyPath": "model",
                "mergeStrategy": "replace",
                "value": serde_json::Value::Null
            }));
        } else {
            edits.push(serde_json::json!({
                "keyPath": "model",
                "mergeStrategy": "replace",
                "value": m
            }));
        }
    }
    if let Some(e) = effort.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        let lower = e.to_ascii_lowercase();
        let mapped = if lower == "minimal" { "low" } else { lower.as_str() };
        edits.push(serde_json::json!({
            "keyPath": "model_reasoning_effort",
            "mergeStrategy": "replace",
            "value": mapped
        }));
    }
    if let Some(fast) = fast_speed {
        edits.push(serde_json::json!({
            "keyPath": "service_tier",
            "mergeStrategy": "replace",
            "value": if fast { serde_json::json!("priority") } else { serde_json::Value::Null }
        }));
    }
    if let Some(sb) = sandbox_mode.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        match sb {
            "danger-full-access" => {
                edits.push(serde_json::json!({
                    "keyPath": "sandbox_mode",
                    "mergeStrategy": "replace",
                    "value": "danger-full-access"
                }));
                edits.push(serde_json::json!({
                    "keyPath": "approval_policy",
                    "mergeStrategy": "replace",
                    "value": "never"
                }));
                edits.push(serde_json::json!({
                    "keyPath": "approvals_reviewer",
                    "mergeStrategy": "replace",
                    "value": "user"
                }));
            }
            "help-approve" => {
                edits.push(serde_json::json!({
                    "keyPath": "sandbox_mode",
                    "mergeStrategy": "replace",
                    "value": "workspace-write"
                }));
                edits.push(serde_json::json!({
                    "keyPath": "approval_policy",
                    "mergeStrategy": "replace",
                    "value": "on-request"
                }));
                edits.push(serde_json::json!({
                    "keyPath": "approvals_reviewer",
                    "mergeStrategy": "replace",
                    "value": "auto_review"
                }));
            }
            "request-approval" | "workspace-write" => {
                edits.push(serde_json::json!({
                    "keyPath": "sandbox_mode",
                    "mergeStrategy": "replace",
                    "value": "workspace-write"
                }));
                edits.push(serde_json::json!({
                    "keyPath": "approval_policy",
                    "mergeStrategy": "replace",
                    "value": "on-request"
                }));
                edits.push(serde_json::json!({
                    "keyPath": "approvals_reviewer",
                    "mergeStrategy": "replace",
                    "value": "user"
                }));
            }
            "read-only" => {
                edits.push(serde_json::json!({
                    "keyPath": "sandbox_mode",
                    "mergeStrategy": "replace",
                    "value": "read-only"
                }));
                edits.push(serde_json::json!({
                    "keyPath": "approval_policy",
                    "mergeStrategy": "replace",
                    "value": "on-request"
                }));
                edits.push(serde_json::json!({
                    "keyPath": "approvals_reviewer",
                    "mergeStrategy": "replace",
                    "value": "user"
                }));
            }
            _ => {}
        }
    }
    edits
}

pub fn build_codex_thread_settings_update_params(
    tid: &str,
    model: Option<&str>,
    effort: Option<&str>,
    sandbox_mode: Option<&str>,
    fast_speed: Option<bool>,
    plan_mode: Option<bool>,
) -> serde_json::Map<String, serde_json::Value> {
    let mut params = serde_json::Map::new();
    params.insert("threadId".to_string(), serde_json::json!(tid));
    if let Some(m) = model.map(|s| s.trim()).filter(|s| !s.is_empty() && *s != "default") {
        params.insert("model".to_string(), serde_json::json!(m));
    }
    if let Some(e) = effort.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        let lower = e.to_ascii_lowercase();
        let mapped = if lower == "minimal" { "low" } else { lower.as_str() };
        params.insert("effort".to_string(), serde_json::json!(mapped));
    }
    if let Some(fast) = fast_speed {
        params.insert(
            "serviceTier".to_string(),
            if fast {
                serde_json::json!("priority")
            } else {
                serde_json::Value::Null
            },
        );
    }
    if plan_mode == Some(true) {
        params.insert("approvalPolicy".to_string(), serde_json::json!("on-request"));
        params.insert(
            "sandboxPolicy".to_string(),
            serde_json::json!({ "type": "readOnly" }),
        );
    } else if let Some(sb) = sandbox_mode.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        match sb {
            "danger-full-access" => {
                params.insert("approvalPolicy".to_string(), serde_json::json!("never"));
                params.insert("approvalsReviewer".to_string(), serde_json::json!("user"));
                params.insert(
                    "sandboxPolicy".to_string(),
                    serde_json::json!({ "type": "dangerFullAccess" }),
                );
            }
            "help-approve" => {
                params.insert("approvalPolicy".to_string(), serde_json::json!("on-request"));
                params.insert("approvalsReviewer".to_string(), serde_json::json!("auto_review"));
                params.insert(
                    "sandboxPolicy".to_string(),
                    serde_json::json!({ "type": "workspaceWrite" }),
                );
            }
            "request-approval" | "workspace-write" => {
                params.insert("approvalPolicy".to_string(), serde_json::json!("on-request"));
                params.insert("approvalsReviewer".to_string(), serde_json::json!("user"));
                params.insert(
                    "sandboxPolicy".to_string(),
                    serde_json::json!({ "type": "workspaceWrite" }),
                );
            }
            "read-only" => {
                params.insert("approvalPolicy".to_string(), serde_json::json!("on-request"));
                params.insert("approvalsReviewer".to_string(), serde_json::json!("user"));
                params.insert(
                    "sandboxPolicy".to_string(),
                    serde_json::json!({ "type": "readOnly" }),
                );
            }
            _ => {}
        }
    }
    params
}

static CODEX_PREFS_SYNC_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

/// Persists Codex preferences back through the official `codex.exe app-server` JSON-RPC 2.0
/// protocol (`config/batchWrite` -> `~/.codex/config.toml` + `thread/settings/update` ->
/// `~/.codex/state_5.sqlite` for the bound thread). Zero binary patching, zero raw SQLite writes.
pub fn sync_codex_prefs_via_app_server(
    session_id: Option<&str>,
    model: Option<&str>,
    effort: Option<&str>,
    sandbox_mode: Option<&str>,
    fast_speed: Option<bool>,
    plan_mode: Option<bool>,
) -> Result<(), String> {
    let _guard = CODEX_PREFS_SYNC_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .map_err(|_| "Codex 同步锁不可用".to_string())?;

    let edits = build_codex_config_batch_write_edits(model, effort, sandbox_mode, fast_speed);
    let sid = session_id.map(|s| s.trim()).filter(|s| !s.is_empty());
    let thread_params = sid.map(|tid| {
        build_codex_thread_settings_update_params(
            tid,
            model,
            effort,
            sandbox_mode,
            fast_speed,
            plan_mode,
        )
    });
    let has_thread_update = thread_params
        .as_ref()
        .map(|m| m.len() > 1)
        .unwrap_or(false);
    if edits.is_empty() && !has_thread_update {
        return Ok(());
    }

    let local_exe = resolve_codex_exe()
        .ok_or_else(|| "未检测到本机 Codex 可执行文件".to_string())?;

    mark_codex_writeback_now();

    if let Some((mut ws, _bridge_state)) = super::codex_bridge::connect_active_codex_bridge() {
        if let Ok(()) = sync_codex_prefs_over_bridge_ws(
            &mut ws,
            &edits,
            sid,
            thread_params.as_ref().filter(|tp| tp.len() > 1),
        ) {
            ws.send_close();
            mark_codex_writeback_now();
            return Ok(());
        }
        ws.send_close();
    }

    let mut cmd = build_local_command(&local_exe, &["app-server".to_string()])
        .map_err(|e| format!("构造 codex app-server 启动命令失败: {e}"))?;
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("启动 codex app-server 失败: {e}"))?;
    let pid = child.id();
    let done_flag = Arc::new(AtomicBool::new(false));
    let wd_flag = done_flag.clone();
    std::thread::spawn(move || {
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(5500) {
            if wd_flag.load(Ordering::Acquire) {
                return;
            }
            std::thread::sleep(Duration::from_millis(80));
        }
        if !wd_flag.load(Ordering::Acquire) {
            let _ = Command::new("taskkill.exe")
                .args(["/PID", &pid.to_string(), "/T", "/F"])
                .creation_flags(CREATE_NO_WINDOW.0)
                .status();
        }
    });

    let result = (|| -> Result<(), String> {
        let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err("codex app-server 管道初始化失败".to_string());
        };
        let mut reader = BufReader::new(stdout);

        let wait_rpc_resp = |reader: &mut BufReader<std::process::ChildStdout>,
                             want_id: i64|
         -> Result<serde_json::Value, String> {
            let mut line = String::new();
            loop {
                line.clear();
                let n = reader
                    .read_line(&mut line)
                    .map_err(|e| format!("读取 codex app-server 响应失败: {e}"))?;
                if n == 0 {
                    return Err(format!("codex app-server 在响应 id={want_id} 前退出"));
                }
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) else {
                    continue;
                };
                if v.get("id").and_then(|i| i.as_i64()) == Some(want_id) {
                    if let Some(err) = v.get("error") {
                        let msg = err
                            .get("message")
                            .and_then(|m| m.as_str())
                            .unwrap_or("JSON-RPC error");
                        return Err(format!("RPC id={want_id} 失败: {msg}"));
                    }
                    return Ok(v);
                }
            }
        };

        // 1. initialize (experimentalApi=true enables official thread/settings/update)
        send_jsonrpc_line(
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
                    "capabilities": {
                        "experimentalApi": true
                    }
                }
            }),
        )
        .map_err(|e| format!("发送 initialize 失败: {e}"))?;
        let _ = wait_rpc_resp(&mut reader, 1)?;
        let _ = send_jsonrpc_line(
            &mut stdin,
            &serde_json::json!({ "jsonrpc": "2.0", "method": "initialized" }),
        );

        let mut last_err: Option<String> = None;

        // 2. Persist global defaults into ~/.codex/config.toml via official config/batchWrite
        if !edits.is_empty() {
            let req = serde_json::json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "config/batchWrite",
                "params": {
                    "edits": edits,
                    "reloadUserConfig": true
                }
            });
            if send_jsonrpc_line(&mut stdin, &req).is_ok() {
                if let Err(e) = wait_rpc_resp(&mut reader, 2) {
                    last_err = Some(e);
                }
            }
        }

        // 3. Persist per-thread live settings into ~/.codex/state_5.sqlite via thread/resume + thread/settings/update
        if let (Some(tid), Some(tp)) = (sid, thread_params) {
            if tp.len() > 1 {
                let resume_req = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": 3,
                    "method": "thread/resume",
                    "params": { "threadId": tid }
                });
                if send_jsonrpc_line(&mut stdin, &resume_req).is_ok()
                    && wait_rpc_resp(&mut reader, 3).is_ok()
                {
                    let upd_req = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": 4,
                        "method": "thread/settings/update",
                        "params": serde_json::Value::Object(tp)
                    });
                    if send_jsonrpc_line(&mut stdin, &upd_req).is_ok() {
                        if let Err(e) = wait_rpc_resp(&mut reader, 4) {
                            if last_err.is_none() {
                                last_err = Some(e);
                            }
                        }
                    }
                }
            }
        }

        drop(stdin);
        if let Some(err) = last_err {
            Err(err)
        } else {
            Ok(())
        }
    })();

    done_flag.store(true, Ordering::Release);
    let _ = child.kill();
    let _ = child.wait();
    mark_codex_writeback_now();
    result
}

/// Archives an existing Codex conversation thread via official `codex app-server` (`thread/archive`).
pub fn archive_codex_thread_via_app_server(thread_id: &str) -> Result<(), String> {
    let tid = thread_id.trim();
    if tid.is_empty() || tid == "__new__" {
        return Ok(());
    }
    let _guard = CODEX_PREFS_SYNC_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .map_err(|_| "Codex 同步锁不可用".to_string())?;
    let local_exe = resolve_codex_exe()
        .ok_or_else(|| "未检测到本机 Codex 可执行文件".to_string())?;

    mark_codex_writeback_now();

    if let Some((mut ws, _bridge_state)) = super::codex_bridge::connect_active_codex_bridge() {
        if let Ok(()) = archive_codex_thread_over_bridge_ws(&mut ws, tid) {
            ws.send_close();
            mark_codex_writeback_now();
            return Ok(());
        }
        ws.send_close();
    }

    let mut cmd = build_local_command(&local_exe, &["app-server".to_string()])
        .map_err(|e| format!("构造 codex app-server 启动命令失败: {e}"))?;
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("启动 codex app-server 失败: {e}"))?;
    let pid = child.id();
    let done_flag = Arc::new(AtomicBool::new(false));
    let wd_flag = done_flag.clone();
    std::thread::spawn(move || {
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(5500) {
            if wd_flag.load(Ordering::Acquire) {
                return;
            }
            std::thread::sleep(Duration::from_millis(80));
        }
        if !wd_flag.load(Ordering::Acquire) {
            let _ = Command::new("taskkill.exe")
                .args(["/PID", &pid.to_string(), "/T", "/F"])
                .creation_flags(CREATE_NO_WINDOW.0)
                .status();
        }
    });

    let result = (|| -> Result<(), String> {
        let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err("codex app-server 管道初始化失败".to_string());
        };
        let mut reader = BufReader::new(stdout);
        let wait_rpc_resp = |reader: &mut BufReader<std::process::ChildStdout>,
                             want_id: i64|
         -> Result<(), String> {
            let mut line = String::new();
            loop {
                line.clear();
                let n = reader
                    .read_line(&mut line)
                    .map_err(|e| format!("读取 codex app-server 响应失败: {e}"))?;
                if n == 0 {
                    return Err(format!("codex app-server 在响应 id={want_id} 前退出"));
                }
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) else {
                    continue;
                };
                if v.get("id").and_then(|i| i.as_i64()) == Some(want_id) {
                    if let Some(err) = v.get("error") {
                        let msg = err
                            .get("message")
                            .and_then(|m| m.as_str())
                            .unwrap_or("JSON-RPC error");
                        return Err(format!("RPC id={want_id} 失败: {msg}"));
                    }
                    return Ok(());
                }
            }
        };

        send_jsonrpc_line(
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
        )
        .map_err(|e| format!("发送 initialize 失败: {e}"))?;
        wait_rpc_resp(&mut reader, 1)?;
        send_jsonrpc_line(
            &mut stdin,
            &serde_json::json!({
                "jsonrpc": "2.0",
                "method": "initialized",
                "params": {}
            }),
        )
        .map_err(|e| format!("发送 initialized 失败: {e}"))?;

        send_jsonrpc_line(
            &mut stdin,
            &serde_json::json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "thread/archive",
                "params": { "threadId": tid }
            }),
        )
        .map_err(|e| format!("发送 thread/archive 失败: {e}"))?;
        wait_rpc_resp(&mut reader, 2)?;
        drop(stdin);
        Ok(())
    })();

    done_flag.store(true, Ordering::Release);
    let _ = child.kill();
    let _ = child.wait();
    mark_codex_writeback_now();
    result
}

pub fn build_codex_turn_start_params(
    tid: &str,
    model: Option<&str>,
    effort: Option<&str>,
    sandbox_mode: Option<&str>,
    fast_speed: Option<bool>,
    plan_mode: Option<bool>,
    enabled_plugins: &[String],
    attachments: &[TurnAttachment],
    prompt: &str,
) -> serde_json::Map<String, serde_json::Value> {
    let (router_paths, non_router_atts) =
        super::transcript::split_context_router_attachments(attachments);
    let mut input_items: Vec<serde_json::Value> = Vec::new();
    for att in &non_router_atts {
        if att.kind == "image" && !att.path.trim().is_empty() {
            input_items.push(serde_json::json!({
                "type": "localImage",
                "path": att.path.trim()
            }));
        }
    }
    for raw_plg in enabled_plugins {
        let plg_id = raw_plg.trim();
        if plg_id.is_empty() {
            continue;
        }
        let short_name = plg_id.split('@').next().unwrap_or(plg_id).trim();
        let uri = if plg_id.starts_with("plugin://") {
            plg_id.to_string()
        } else {
            format!("plugin://{plg_id}")
        };
        input_items.push(serde_json::json!({
            "type": "mention",
            "name": short_name,
            "path": uri
        }));
    }
    let mut final_text = build_prompt_with_file_attachments(prompt, &non_router_atts, false);
    if plan_mode == Some(true) && !final_text.trim_start().starts_with("/plan") {
        final_text = format!("[Plan Mode: 只读分析与制定分步执行计划，不要直接修改代码或执行写入操作]\n\n{final_text}");
    }
    if !final_text.trim().is_empty() || input_items.is_empty() {
        input_items.push(serde_json::json!({
            "type": "text",
            "text": final_text
        }));
    }
    let mut turn_params = serde_json::Map::new();
    turn_params.insert("threadId".to_string(), serde_json::json!(tid));
    turn_params.insert("input".to_string(), serde_json::Value::Array(input_items));
    if !router_paths.is_empty() {
        let hidden_ctx = crate::pick::context_tree::format_hidden_router_instruction(&router_paths);
        if !hidden_ctx.is_empty() {
            turn_params.insert(
                "additionalContext".to_string(),
                serde_json::json!({
                    "atp.context.router": {
                        "kind": "application",
                        "value": hidden_ctx
                    }
                }),
            );
        }
    }
    if let Some(m) = model.map(|s| s.trim()).filter(|s| !s.is_empty() && *s != "default") {
        turn_params.insert("model".to_string(), serde_json::json!(m));
    }
    if let Some(e) = effort.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        let lower = e.to_ascii_lowercase();
        let mapped_effort = if lower == "minimal" { "low" } else { lower.as_str() };
        turn_params.insert("effort".to_string(), serde_json::json!(mapped_effort));
    }
    if let Some(fast) = fast_speed {
        turn_params.insert(
            "serviceTier".to_string(),
            serde_json::json!(if fast { "priority" } else { "default" }),
        );
    }
    if plan_mode == Some(true) {
        turn_params.insert("approvalPolicy".to_string(), serde_json::json!("on-request"));
        turn_params.insert("sandboxPolicy".to_string(), serde_json::json!({ "type": "readOnly" }));
    } else if let Some(sb) = sandbox_mode.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        match sb {
            "danger-full-access" => {
                turn_params.insert("approvalPolicy".to_string(), serde_json::json!("never"));
                turn_params.insert("sandboxPolicy".to_string(), serde_json::json!({ "type": "dangerFullAccess" }));
            }
            "help-approve" => {
                // Valid Codex AskForApproval + ApprovalsReviewer per TurnStartParams.json schema
                turn_params.insert("approvalPolicy".to_string(), serde_json::json!("on-request"));
                turn_params.insert("approvalsReviewer".to_string(), serde_json::json!("auto_review"));
                turn_params.insert("sandboxPolicy".to_string(), serde_json::json!({ "type": "workspaceWrite" }));
            }
            "request-approval" | "workspace-write" => {
                turn_params.insert("approvalPolicy".to_string(), serde_json::json!("on-request"));
                turn_params.insert("approvalsReviewer".to_string(), serde_json::json!("user"));
                turn_params.insert("sandboxPolicy".to_string(), serde_json::json!({ "type": "workspaceWrite" }));
            }
            "read-only" => {
                turn_params.insert("approvalPolicy".to_string(), serde_json::json!("on-request"));
                turn_params.insert("sandboxPolicy".to_string(), serde_json::json!({ "type": "readOnly" }));
            }
            _ => {}
        }
    }
    turn_params
}

/// Delivers a message through `codex queue`, Codex's own entry point for an external process.
///
/// Codex allows a single writer per thread, so a thread that the Desktop app has open cannot be
/// resumed by a second app-server. `codex queue` writes the message into the thread's store
/// (rollout JSONL + `thread_history` tables) without taking the writer, which is what makes sends
/// succeed while that app holds the conversation. Returns whether the CLI reported success.
fn queue_codex_message(exe: &str, thread_id: &str, prompt: &str) -> bool {
    let mut cmd = Command::new(exe);
    cmd.arg("queue")
        .arg("--thread")
        .arg(thread_id)
        .arg("--message")
        .arg(prompt)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW.0);
    match cmd.output() {
        Ok(out) => {
            if out.status.success() {
                true
            } else {
                let stderr = String::from_utf8_lossy(&out.stderr);
                log::warn!(
                    "[CODEX-QUEUE] codex queue exited {} for thread {}: {}",
                    out.status.code().unwrap_or(-1),
                    thread_id,
                    stderr.trim().chars().take(240).collect::<String>()
                );
                false
            }
        }
        Err(e) => {
            log::warn!("[CODEX-QUEUE] failed to spawn codex queue: {e}");
            false
        }
    }
}

pub(super) fn run_codex_app_server_turn_in_medium(
    turn_id: &str,
    exe: &str,
    cwd: Option<&str>,
    session_id: Option<&str>,
    model: Option<&str>,
    effort: Option<&str>,
    sandbox_mode: Option<&str>,
    fast_speed: Option<bool>,
    plan_mode: Option<bool>,
    enabled_plugins: &[String],
    attachments: &[TurnAttachment],
    prompt: &str,
    pipe_writer: &mut impl Write,
) {
    let cleaned_cwd = resolve_effective_workspace_dir(cwd);

    if let Some((ws, bridge_state)) = super::codex_bridge::connect_active_codex_bridge() {
        log::info!(
            "[CODEX-BRIDGE] routing turn {turn_id} over shared WS {}",
            bridge_state.ws_url
        );
        run_codex_turn_over_bridge_ws(
            ws,
            turn_id,
            cleaned_cwd.as_deref(),
            session_id,
            model,
            effort,
            sandbox_mode,
            fast_speed,
            plan_mode,
            enabled_plugins,
            attachments,
            prompt,
            pipe_writer,
        );
        return;
    }

    let exe_path = Path::new(exe);
    if !exe_path.is_file() {
        emit_stream_event(
            pipe_writer,
            &HarnessStreamEvent {
                turn_id: turn_id.to_string(),
                harness: "codex".to_string(),
                kind: "error".to_string(),
                session_id: None,
                text: None,
                tool_name: None,
                error: Some(format!("未找到 Codex 可执行文件: {exe}")),
            },
        );
        return;
    }

    let mut cmd = match build_local_command(exe_path, &["app-server".to_string()]) {
        Ok(c) => c,
        Err(e) => {
            emit_stream_event(
                pipe_writer,
                &HarnessStreamEvent {
                    turn_id: turn_id.to_string(),
                    harness: "codex".to_string(),
                    kind: "error".to_string(),
                    session_id: None,
                    text: None,
                    tool_name: None,
                    error: Some(format!("构造 Codex 启动命令失败: {e}")),
                },
            );
            return;
        }
    };
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(ref dir) = cleaned_cwd {
        cmd.current_dir(dir);
    }

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            emit_stream_event(
                pipe_writer,
                &HarnessStreamEvent {
                    turn_id: turn_id.to_string(),
                    harness: "codex".to_string(),
                    kind: "error".to_string(),
                    session_id: None,
                    text: None,
                    tool_name: None,
                    error: Some(format!("启动 codex app-server 失败: {e}")),
                },
            );
            return;
        }
    };

    register_turn_pid(turn_id, child.id());

    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        return;
    };

    // Step 1: initialize
    let init_req = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "clientInfo": {
                "name": "anything-to-prompt",
                "title": "Anything-to-Prompt",
                "version": env!("CARGO_PKG_VERSION")
            },
            "capabilities": {
                "experimentalApi": true
            }
        }
    });
    if let Err(e) = send_jsonrpc_line(&mut stdin, &init_req) {
        emit_stream_event(
            pipe_writer,
            &HarnessStreamEvent {
                turn_id: turn_id.to_string(),
                harness: "codex".to_string(),
                kind: "error".to_string(),
                session_id: None,
                text: None,
                tool_name: None,
                error: Some(format!("Codex initialize 写入失败: {e}")),
            },
        );
        let _ = child.kill();
        return;
    }

    let reader = BufReader::new(stdout);
    let mut stage = 1u8; // 1=wait init, 2=wait thread/start|resume, 3=streaming turn
    let mut resolved_thread_id = session_id
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.trim().to_string());
    // Register the thread->workspace binding as soon as the id is known, instead of waiting for the
    // `thread/resume` reply. Codex Desktop lists a thread without a binding under "最近" as an
    // unnamed new conversation, and that reply never arrives when resume is rejected because the
    // desktop app already holds the thread's writer lock - which is exactly the case this product
    // hits when a conversation is open in Codex. The call is idempotent, so also running it on the
    // success path costs nothing.
    if let (Some(tid), Some(cwd_str)) = (resolved_thread_id.as_deref(), cleaned_cwd.as_deref()) {
        super::catalog::sync_codex_thread_to_global_state(tid, cwd_str);
    }
    let mut emitted_delta = false;
    let mut finished = false;

    for line in reader.lines().map_while(Result::ok) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            continue;
        };

        // Handle JSON-RPC responses by id
        if let Some(id_num) = v.get("id").and_then(|i| i.as_i64()) {
            if let Some(err) = v.get("error") {
                let msg = err
                    .get("message")
                    .and_then(|m| m.as_str())
                    .unwrap_or("Codex app-server 返回错误")
                    .to_string();
                // Codex enforces one writer per thread. When the Desktop app already has the
                // conversation open, a second app-server cannot resume it and the turn dies with
                // "already has an active writer". Its CLI exposes `queue`, which writes the message
                // into the thread's own store (rollout + thread history) instead of taking the
                // writer, so the message is still delivered and Codex processes it when the thread
                // is free. Fall back to that rather than failing the turn outright.
                if msg.contains("active writer") {
                    if let Some(ref tid) = resolved_thread_id {
                        let queued_prompt =
                            build_prompt_with_file_attachments(prompt, attachments, false);
                        if queue_codex_message(exe, tid, &queued_prompt) {
                            log::info!(
                                "[CODEX-QUEUE] thread {tid} is held by another writer; message queued via codex queue"
                            );
                            emit_stream_event(
                                pipe_writer,
                                &HarnessStreamEvent {
                                    turn_id: turn_id.to_string(),
                                    harness: "codex".to_string(),
                                    kind: "session".to_string(),
                                    session_id: Some(tid.to_string()),
                                    text: None,
                                    tool_name: None,
                                    error: None,
                                },
                            );
                            emit_stream_event(
                                pipe_writer,
                                &HarnessStreamEvent {
                                    turn_id: turn_id.to_string(),
                                    harness: "codex".to_string(),
                                    kind: "delta".to_string(),
                                    session_id: Some(tid.to_string()),
                                    text: Some(
                                        "消息已排入 Codex 队列（不会丢）。该会话正被 Codex 占用，Codex 会在其就绪时处理并回复；Codex 客户端界面需切换会话或重启后才会显示这条消息。"
                                            .to_string(),
                                    ),
                                    tool_name: None,
                                    error: None,
                                },
                            );
                            finished = true;
                            break;
                        }
                        log::warn!("[CODEX-QUEUE] fallback for thread {tid} failed; surfacing the original error");
                    }
                }
                emit_stream_event(
                    pipe_writer,
                    &HarnessStreamEvent {
                        turn_id: turn_id.to_string(),
                        harness: "codex".to_string(),
                        kind: "error".to_string(),
                        session_id: resolved_thread_id.clone(),
                        text: None,
                        tool_name: None,
                        error: Some(msg),
                    },
                );
                finished = true;
                break;
            }

            if id_num == 1 && stage == 1 {
                // Send initialized notification + thread/resume or thread/start
                let _ = send_jsonrpc_line(
                    &mut stdin,
                    &serde_json::json!({ "jsonrpc": "2.0", "method": "initialized" }),
                );
                let thread_req = if let Some(ref tid) = resolved_thread_id {
                    serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": 2,
                        "method": "thread/resume",
                        "params": { "threadId": tid }
                    })
                } else {
                    let mut start_params = serde_json::Map::new();
                    let start_cwd = cleaned_cwd.clone().unwrap_or_default();
                    start_params.insert("cwd".to_string(), serde_json::json!(start_cwd));
                    start_params.insert("persistExtendedHistory".to_string(), serde_json::json!(true));
                    if let Some(fast) = fast_speed {
                        start_params.insert(
                            "serviceTier".to_string(),
                            serde_json::json!(if fast { "priority" } else { "default" }),
                        );
                    }
                    log::info!(
                        "[CODEX-TURN-DIAG] thread/start cwd={start_cwd} model={:?} effort={:?}",
                        model,
                        effort
                    );
                    serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": 2,
                        "method": "thread/start",
                        "params": serde_json::Value::Object(start_params)
                    })
                };
                if let Err(e) = send_jsonrpc_line(&mut stdin, &thread_req) {
                    emit_stream_event(
                        pipe_writer,
                        &HarnessStreamEvent {
                            turn_id: turn_id.to_string(),
                            harness: "codex".to_string(),
                            kind: "error".to_string(),
                            session_id: None,
                            text: None,
                            tool_name: None,
                            error: Some(format!("Codex 创建/恢复会话失败: {e}")),
                        },
                    );
                    finished = true;
                    break;
                }
                stage = 2;
                continue;
            }

            if id_num == 2 && stage == 2 {
                if let Some(tid) = v
                    .get("result")
                    .and_then(|r| r.get("thread"))
                    .and_then(|t| t.get("id"))
                    .and_then(|s| s.as_str())
                {
                    resolved_thread_id = Some(tid.to_string());
                    log::info!(
                        "[CODEX-TURN-DIAG] thread resolved tid={tid} cwd={:?}",
                        cleaned_cwd
                    );
                    if let Some(ref cwd_str) = cleaned_cwd {
                        super::catalog::sync_codex_thread_to_global_state(tid, cwd_str);
                    }
                    emit_stream_event(
                        pipe_writer,
                        &HarnessStreamEvent {
                            turn_id: turn_id.to_string(),
                            harness: "codex".to_string(),
                            kind: "session".to_string(),
                            session_id: Some(tid.to_string()),
                            text: None,
                            tool_name: None,
                            error: None,
                        },
                    );
                }
                let Some(ref tid) = resolved_thread_id else {
                    emit_stream_event(
                        pipe_writer,
                        &HarnessStreamEvent {
                            turn_id: turn_id.to_string(),
                            harness: "codex".to_string(),
                            kind: "error".to_string(),
                            session_id: None,
                            text: None,
                            tool_name: None,
                            error: Some("Codex 未返回有效 threadId".to_string()),
                        },
                    );
                    finished = true;
                    break;
                };
                let turn_params = build_codex_turn_start_params(
                    tid,
                    model,
                    effort,
                    sandbox_mode,
                    fast_speed,
                    plan_mode,
                    enabled_plugins,
                    attachments,
                    prompt,
                );
                let turn_req = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": 3,
                    "method": "turn/start",
                    "params": serde_json::Value::Object(turn_params)
                });
                if let Err(e) = send_jsonrpc_line(&mut stdin, &turn_req) {
                    emit_stream_event(
                        pipe_writer,
                        &HarnessStreamEvent {
                            turn_id: turn_id.to_string(),
                            harness: "codex".to_string(),
                            kind: "error".to_string(),
                            session_id: resolved_thread_id.clone(),
                            text: None,
                            tool_name: None,
                            error: Some(format!("Codex 发送消息失败: {e}")),
                        },
                    );
                    finished = true;
                    break;
                }
                stage = 3;
                continue;
            }

            // Server-initiated request (e.g., requestApproval) — surface interactive Approval & Diff Card
            // right inside the floating bar so the user can Allow Once / Always Allow / Deny without leaving their app!
            if let Some(method) = v.get("method").and_then(|m| m.as_str()) {
                if method.contains("requestApproval") {
                    let req_id_val = v.get("id").cloned().unwrap_or(serde_json::json!(0));
                    let p = v.get("params");
                    let approval_id = format!("cx-apr-{turn_id}-{id_num}");
                    let req_payload =
                        build_codex_approval_request(turn_id, &approval_id, method, p);
                    let title = req_payload.title.clone();
                    let rx = register_approval_waiter(turn_id, &approval_id);
                    if let Ok(json_payload) = serde_json::to_string(&req_payload) {
                        emit_stream_event(
                            pipe_writer,
                            &HarnessStreamEvent {
                                turn_id: turn_id.to_string(),
                                harness: "codex".to_string(),
                                kind: "approval_request".to_string(),
                                session_id: resolved_thread_id.clone(),
                                text: Some(json_payload),
                                tool_name: Some(title),
                                error: None,
                            },
                        );
                    }
                    match rx.recv_timeout(Duration::from_secs(180)) {
                        Ok(decision) => {
                            unregister_approval_waiter(&approval_id);
                            let (clean_decision, result_val) =
                                build_codex_approval_response(method, p, &decision);
                            let reply = serde_json::json!({
                                "jsonrpc": "2.0",
                                "id": req_id_val,
                                "result": result_val
                            });
                            let _ = send_jsonrpc_line(&mut stdin, &reply);
                            emit_stream_event(
                                pipe_writer,
                                &HarnessStreamEvent {
                                    turn_id: turn_id.to_string(),
                                    harness: "codex".to_string(),
                                    kind: "tool".to_string(),
                                    session_id: resolved_thread_id.clone(),
                                    text: None,
                                    tool_name: Some(if clean_decision == "decline" {
                                        "已拒绝敏感操作".to_string()
                                    } else {
                                        "已放行操作，继续执行".to_string()
                                    }),
                                    error: None,
                                },
                            );
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                            unregister_approval_waiter(&approval_id);
                            let (clean_decision, result_val) =
                                build_codex_approval_response(method, p, "decline");
                            let reply = serde_json::json!({
                                "jsonrpc": "2.0",
                                "id": req_id_val,
                                "result": result_val
                            });
                            let _ = send_jsonrpc_line(&mut stdin, &reply);
                            emit_stream_event(
                                pipe_writer,
                                &HarnessStreamEvent {
                                    turn_id: turn_id.to_string(),
                                    harness: "codex".to_string(),
                                    kind: "tool".to_string(),
                                    session_id: resolved_thread_id.clone(),
                                    text: None,
                                    tool_name: Some(if clean_decision == "decline" {
                                        "审批超时，已自动拒绝敏感操作".to_string()
                                    } else {
                                        "已放行操作，继续执行".to_string()
                                    }),
                                    error: None,
                                },
                            );
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                            unregister_approval_waiter(&approval_id);
                            break;
                        }
                    }
                }
            }
            continue;
        }

        // Handle JSON-RPC notifications
        let Some(method) = v.get("method").and_then(|m| m.as_str()) else {
            continue;
        };
        if let Some(ref tid) = resolved_thread_id {
            if !event_matches_thread(v.get("params"), tid) {
                continue;
            }
        }
        if emit_codex_notification(
            turn_id,
            method,
            v.get("params"),
            &resolved_thread_id,
            &mut emitted_delta,
            pipe_writer,
        ) {
            finished = true;
            break;
        }
    }

    drop(stdin);
    let _ = child.kill();
    let _ = child.wait();

    if !finished {
        emit_stream_event(
            pipe_writer,
            &HarnessStreamEvent {
                turn_id: turn_id.to_string(),
                harness: "codex".to_string(),
                kind: "error".to_string(),
                session_id: resolved_thread_id,
                text: None,
                tool_name: None,
                error: Some("Codex app-server 连接提前结束".to_string()),
            },
        );
    }
}

fn build_codex_approval_request(
    _turn_id: &str,
    approval_id: &str,
    method: &str,
    p: Option<&serde_json::Value>,
) -> HarnessApprovalRequest {
    let command_str = p
        .and_then(|o| {
            o.get("command")
                .and_then(|c| {
                    c.as_str().map(|s| s.to_string()).or_else(|| {
                        c.as_array().map(|arr| {
                            arr.iter()
                                .filter_map(|x| x.as_str())
                                .collect::<Vec<_>>()
                                .join(" ")
                        })
                    })
                })
                .or_else(|| {
                    o.get("parsedCmd")
                        .and_then(|c| c.as_str())
                        .map(|s| s.to_string())
                })
        })
        .filter(|s| !s.trim().is_empty());
    let cwd_str = p
        .and_then(|o| o.get("cwd").and_then(|c| c.as_str()))
        .map(|s| s.to_string());
    let reason_str = p
        .and_then(|o| o.get("reason").and_then(|c| c.as_str()))
        .map(|s| s.to_string());
    let diff_str = p
        .and_then(|o| {
            o.get("diff")
                .or_else(|| o.get("patch"))
                .or_else(|| o.get("unifiedDiff"))
                .and_then(|c| c.as_str())
        })
        .map(|s| s.to_string())
        .filter(|s| !s.trim().is_empty());
    let title = if method.contains("commandExecution") {
        "Codex 请求执行终端命令".to_string()
    } else if method.contains("fileChange") {
        "Codex 请求修改工作区文件".to_string()
    } else if method.contains("permissions") {
        "Codex 请求扩展沙箱权限".to_string()
    } else {
        format!("Codex 权限审批 ({method})")
    };
    HarnessApprovalRequest {
        approval_id: approval_id.to_string(),
        harness: "codex".to_string(),
        method: method.to_string(),
        title,
        command: command_str,
        cwd: cwd_str,
        reason: reason_str,
        diff: diff_str,
    }
}

fn build_codex_approval_response(
    method: &str,
    p: Option<&serde_json::Value>,
    decision: &str,
) -> (&'static str, serde_json::Value) {
    let clean_decision = match decision {
        "accept" | "allow_once" => "accept",
        "acceptForSession" | "always_allow" => "acceptForSession",
        _ => "decline",
    };
    let result_val = if method.contains("permissions") {
        if clean_decision == "decline" {
            serde_json::json!({ "permissions": {}, "scope": "turn" })
        } else {
            let perms = p
                .and_then(|o| o.get("permissions"))
                .cloned()
                .unwrap_or_else(|| serde_json::json!({}));
            serde_json::json!({
                "permissions": perms,
                "scope": if clean_decision == "acceptForSession" { "session" } else { "turn" }
            })
        }
    } else {
        serde_json::json!({ "decision": clean_decision })
    };
    (clean_decision, result_val)
}

fn emit_codex_notification(
    turn_id: &str,
    method: &str,
    params: Option<&serde_json::Value>,
    resolved_thread_id: &Option<String>,
    emitted_delta: &mut bool,
    pipe_writer: &mut impl Write,
) -> bool {
    match method {
        "item/agentMessage/delta" => {
            if let Some(delta) = params.and_then(|p| p.get("delta")).and_then(|d| d.as_str()) {
                if !delta.is_empty() {
                    *emitted_delta = true;
                    emit_stream_event(
                        pipe_writer,
                        &HarnessStreamEvent {
                            turn_id: turn_id.to_string(),
                            harness: "codex".to_string(),
                            kind: "delta".to_string(),
                            session_id: resolved_thread_id.clone(),
                            text: Some(delta.to_string()),
                            tool_name: None,
                            error: None,
                        },
                    );
                }
            }
        }
        "item/started" => {
            if let Some(item_type) = params
                .and_then(|p| p.get("item"))
                .and_then(|i| i.get("type"))
                .and_then(|t| t.as_str())
            {
                if item_type != "agentMessage" && item_type != "userMessage" {
                    emit_stream_event(
                        pipe_writer,
                        &HarnessStreamEvent {
                            turn_id: turn_id.to_string(),
                            harness: "codex".to_string(),
                            kind: "tool".to_string(),
                            session_id: resolved_thread_id.clone(),
                            text: None,
                            tool_name: Some(item_type.to_string()),
                            error: None,
                        },
                    );
                }
            }
        }
        "item/completed" => {
            if !*emitted_delta {
                if let Some(item) = params.and_then(|p| p.get("item")) {
                    let ty = item.get("type").and_then(|t| t.as_str()).unwrap_or("");
                    if ty.eq_ignore_ascii_case("agentMessage") {
                        if let Some(txt) = item.get("text").and_then(|t| t.as_str()) {
                            if !txt.is_empty() {
                                *emitted_delta = true;
                                emit_stream_event(
                                    pipe_writer,
                                    &HarnessStreamEvent {
                                        turn_id: turn_id.to_string(),
                                        harness: "codex".to_string(),
                                        kind: "replace".to_string(),
                                        session_id: resolved_thread_id.clone(),
                                        text: Some(txt.to_string()),
                                        tool_name: None,
                                        error: None,
                                    },
                                );
                            }
                        }
                    }
                }
            }
        }
        "turn/completed" => {
            let turn_err = params
                .and_then(|p| p.get("turn"))
                .and_then(|t| t.get("error"))
                .and_then(|e| {
                    e.get("message")
                        .and_then(|m| m.as_str())
                        .or_else(|| e.as_str())
                })
                .map(|s| s.to_string());
            if let Some(err_msg) = turn_err {
                emit_stream_event(
                    pipe_writer,
                    &HarnessStreamEvent {
                        turn_id: turn_id.to_string(),
                        harness: "codex".to_string(),
                        kind: "error".to_string(),
                        session_id: resolved_thread_id.clone(),
                        text: None,
                        tool_name: None,
                        error: Some(err_msg),
                    },
                );
            } else {
                emit_stream_event(
                    pipe_writer,
                    &HarnessStreamEvent {
                        turn_id: turn_id.to_string(),
                        harness: "codex".to_string(),
                        kind: "completed".to_string(),
                        session_id: resolved_thread_id.clone(),
                        text: None,
                        tool_name: None,
                        error: None,
                    },
                );
            }
            return true;
        }
        _ => {}
    }
    false
}

fn ws_wait_rpc_resp(
    ws: &mut super::codex_bridge::LoopbackWsClient,
    want_id: i64,
    buffered: &mut std::collections::VecDeque<String>,
    timeout: Duration,
) -> Result<serde_json::Value, String> {
    let deadline = Instant::now() + timeout;
    loop {
        let now = Instant::now();
        if now >= deadline {
            return Err(format!("WebSocket RPC id={want_id} 响应超时"));
        }
        let step = (deadline - now).min(Duration::from_millis(250));
        let Some(raw) = ws.try_recv_text(step)? else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) else {
            continue;
        };
        if v.get("id").and_then(|i| i.as_i64()) == Some(want_id) {
            if let Some(err) = v.get("error") {
                let msg = err
                    .get("message")
                    .and_then(|m| m.as_str())
                    .unwrap_or("JSON-RPC error");
                return Err(format!("RPC id={want_id} 失败: {msg}"));
            }
            return Ok(v);
        }
        buffered.push_back(raw);
    }
}

fn ws_initialize(
    ws: &mut super::codex_bridge::LoopbackWsClient,
    buffered: &mut std::collections::VecDeque<String>,
) -> Result<(), String> {
    ws.send_json(&serde_json::json!({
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
    }))?;
    ws_wait_rpc_resp(ws, 1, buffered, Duration::from_secs(6))?;
    ws.send_json(&serde_json::json!({
        "jsonrpc": "2.0",
        "method": "initialized"
    }))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_turn_start_puts_context_router_into_hidden_additional_context() {
        let params = build_codex_turn_start_params(
            "thread-1",
            None,
            None,
            None,
            None,
            None,
            &[],
            &[TurnAttachment {
                kind: "context_router".to_string(),
                path: "C:/Users/tester/AppData/Local/AnythingToPrompt/captures/turn-1/router.json".to_string(),
                name: "router.json".to_string(),
            }],
            "① 这个不需要，删了",
        );
        assert_eq!(params["input"][0]["text"], "① 这个不需要，删了");
        assert_eq!(
            params["additionalContext"]["atp.context.router"]["kind"],
            "application"
        );
        let val = params["additionalContext"]["atp.context.router"]["value"]
            .as_str()
            .unwrap();
        assert!(val.contains("router.json"));
        assert!(val.contains("atp.ctx/1"));
    }

    #[test]
    fn claude_context_router_cli_args_injects_system_prompt_and_captures_dir() {
        let tmp = std::env::temp_dir().join(format!("atp-claude-ctx-{}", std::process::id()));
        let turn_dir = tmp.join("turn-1");
        std::fs::create_dir_all(&turn_dir).unwrap();
        let router_file = turn_dir.join("router.json");
        std::fs::write(&router_file, "{}").unwrap();

        let args = build_claude_context_router_cli_args(&[router_file.to_string_lossy().to_string()]);
        assert_eq!(args[0], "--append-system-prompt");
        assert!(args[1].contains("router.json"));
        assert_eq!(args[2], "--add-dir");
        assert_eq!(
            args[3],
            crate::pick::context_tree::normalize_agent_path(&tmp.to_string_lossy())
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }
}

fn ws_resume_or_check_loaded(
    ws: &mut super::codex_bridge::LoopbackWsClient,
    req_id: i64,
    tid: &str,
    buffered: &mut std::collections::VecDeque<String>,
) -> Result<(), String> {
    let loaded_id = req_id + 1000;
    ws.send_json(&serde_json::json!({
        "jsonrpc": "2.0",
        "id": loaded_id,
        "method": "thread/loaded/list",
        "params": {}
    }))?;
    if let Ok(resp) = ws_wait_rpc_resp(ws, loaded_id, buffered, Duration::from_secs(4)) {
        let is_loaded = resp
            .get("result")
            .and_then(|r| r.get("data"))
            .and_then(|d| d.as_array())
            .map(|arr| arr.iter().any(|x| x.as_str() == Some(tid)))
            .unwrap_or(false);
        if is_loaded {
            return Ok(());
        }
    }

    ws.send_json(&serde_json::json!({
        "jsonrpc": "2.0",
        "id": req_id,
        "method": "thread/resume",
        "params": { "threadId": tid }
    }))?;
    ws_wait_rpc_resp(ws, req_id, buffered, Duration::from_secs(8)).map(|_| ())
}

fn sync_codex_prefs_over_bridge_ws(
    ws: &mut super::codex_bridge::LoopbackWsClient,
    edits: &[serde_json::Value],
    sid: Option<&str>,
    thread_params: Option<&serde_json::Map<String, serde_json::Value>>,
) -> Result<(), String> {
    let mut buffered = std::collections::VecDeque::new();
    ws_initialize(ws, &mut buffered)?;
    let mut last_err: Option<String> = None;

    if !edits.is_empty() {
        ws.send_json(&serde_json::json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "config/batchWrite",
            "params": {
                "edits": edits,
                "reloadUserConfig": true
            }
        }))?;
        if let Err(e) = ws_wait_rpc_resp(ws, 2, &mut buffered, Duration::from_secs(6)) {
            last_err = Some(e);
        }
    }

    if let (Some(tid), Some(tp)) = (sid, thread_params) {
        if ws_resume_or_check_loaded(ws, 3, tid, &mut buffered).is_ok() {
            ws.send_json(&serde_json::json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "thread/settings/update",
                "params": serde_json::Value::Object(tp.clone())
            }))?;
            if let Err(e) = ws_wait_rpc_resp(ws, 4, &mut buffered, Duration::from_secs(6)) {
                if last_err.is_none() {
                    last_err = Some(e);
                }
            }
        }
    }

    if let Some(err) = last_err {
        Err(err)
    } else {
        Ok(())
    }
}

fn archive_codex_thread_over_bridge_ws(
    ws: &mut super::codex_bridge::LoopbackWsClient,
    tid: &str,
) -> Result<(), String> {
    let mut buffered = std::collections::VecDeque::new();
    ws_initialize(ws, &mut buffered)?;
    ws.send_json(&serde_json::json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "thread/archive",
        "params": { "threadId": tid }
    }))?;
    ws_wait_rpc_resp(ws, 2, &mut buffered, Duration::from_secs(6))?;
    Ok(())
}

fn event_matches_thread(params: Option<&serde_json::Value>, target_tid: &str) -> bool {
    match params.and_then(|p| p.get("threadId")).and_then(|t| t.as_str()) {
        Some(ev_tid) => ev_tid == target_tid,
        None => true,
    }
}

#[allow(clippy::too_many_arguments)]
fn run_codex_turn_over_bridge_ws(
    mut ws: super::codex_bridge::LoopbackWsClient,
    turn_id: &str,
    cleaned_cwd: Option<&str>,
    session_id: Option<&str>,
    model: Option<&str>,
    effort: Option<&str>,
    sandbox_mode: Option<&str>,
    fast_speed: Option<bool>,
    plan_mode: Option<bool>,
    enabled_plugins: &[String],
    attachments: &[TurnAttachment],
    prompt: &str,
    pipe_writer: &mut impl Write,
) {
    let cancel_flag = register_sidecar_cancel(turn_id, None);
    let mut buffered = std::collections::VecDeque::new();

    let emit_err = |pw: &mut dyn Write, sid: Option<String>, msg: String| {
        emit_stream_event(
            pw,
            &HarnessStreamEvent {
                turn_id: turn_id.to_string(),
                harness: "codex".to_string(),
                kind: "error".to_string(),
                session_id: sid,
                text: None,
                tool_name: None,
                error: Some(msg),
            },
        );
    };

    if let Err(e) = ws_initialize(&mut ws, &mut buffered) {
        ws.send_close();
        emit_err(pipe_writer, None, format!("Codex Bridge initialize 失败: {e}"));
        return;
    }

    let mut resolved_thread_id = session_id
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.trim().to_string());
    if let (Some(tid), Some(cwd_str)) = (resolved_thread_id.as_deref(), cleaned_cwd) {
        super::catalog::sync_codex_thread_to_global_state(tid, cwd_str);
    }

    if let Some(ref tid) = resolved_thread_id {
        if let Err(e) = ws_resume_or_check_loaded(&mut ws, 2, tid, &mut buffered) {
            ws.send_close();
            emit_err(pipe_writer, Some(tid.clone()), format!("Codex Bridge 恢复会话失败: {e}"));
            return;
        }
    } else {
        let mut start_params = serde_json::Map::new();
        start_params.insert(
            "cwd".to_string(),
            serde_json::json!(cleaned_cwd.unwrap_or_default()),
        );
        start_params.insert("persistExtendedHistory".to_string(), serde_json::json!(true));
        if let Some(fast) = fast_speed {
            start_params.insert(
                "serviceTier".to_string(),
                serde_json::json!(if fast { "priority" } else { "default" }),
            );
        }
        if let Err(e) = ws.send_json(&serde_json::json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "thread/start",
            "params": serde_json::Value::Object(start_params)
        })) {
            ws.send_close();
            emit_err(pipe_writer, None, format!("Codex Bridge 发送 thread/start 失败: {e}"));
            return;
        }
        match ws_wait_rpc_resp(&mut ws, 2, &mut buffered, Duration::from_secs(8)) {
            Ok(resp) => {
                if let Some(tid) = resp
                    .get("result")
                    .and_then(|r| r.get("thread"))
                    .and_then(|t| t.get("id"))
                    .and_then(|s| s.as_str())
                {
                    resolved_thread_id = Some(tid.to_string());
                    if let Some(cwd_str) = cleaned_cwd {
                        super::catalog::sync_codex_thread_to_global_state(tid, cwd_str);
                    }
                    emit_stream_event(
                        pipe_writer,
                        &HarnessStreamEvent {
                            turn_id: turn_id.to_string(),
                            harness: "codex".to_string(),
                            kind: "session".to_string(),
                            session_id: Some(tid.to_string()),
                            text: None,
                            tool_name: None,
                            error: None,
                        },
                    );
                }
            }
            Err(e) => {
                ws.send_close();
                emit_err(pipe_writer, None, format!("Codex Bridge 创建会话失败: {e}"));
                return;
            }
        }
    }

    let Some(ref tid) = resolved_thread_id else {
        ws.send_close();
        emit_err(pipe_writer, None, "Codex 未返回有效 threadId".to_string());
        return;
    };

    let turn_params = build_codex_turn_start_params(
        tid,
        model,
        effort,
        sandbox_mode,
        fast_speed,
        plan_mode,
        enabled_plugins,
        attachments,
        prompt,
    );
    if let Err(e) = ws.send_json(&serde_json::json!({
        "jsonrpc": "2.0",
        "id": 3,
        "method": "turn/start",
        "params": serde_json::Value::Object(turn_params)
    })) {
        ws.send_close();
        emit_err(pipe_writer, resolved_thread_id, format!("Codex Bridge 发送消息失败: {e}"));
        return;
    }

    let mut active_turn_id: Option<String> = None;
    let mut emitted_delta = false;
    let mut finished = false;
    let mut req_seq = 100i64;

    loop {
        if cancel_flag.load(Ordering::Acquire) {
            if let Some(ref atid) = active_turn_id {
                let _ = ws.send_json(&serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": 99,
                    "method": "turn/interrupt",
                    "params": { "threadId": tid, "turnId": atid }
                }));
            }
            emit_stream_event(
                pipe_writer,
                &HarnessStreamEvent {
                    turn_id: turn_id.to_string(),
                    harness: "codex".to_string(),
                    kind: "completed".to_string(),
                    session_id: Some(tid.clone()),
                    text: None,
                    tool_name: None,
                    error: None,
                },
            );
            finished = true;
            break;
        }

        let next_raw = if let Some(msg) = buffered.pop_front() {
            msg
        } else {
            match ws.try_recv_text(Duration::from_millis(200)) {
                Ok(Some(msg)) => msg,
                Ok(None) => continue,
                Err(e) => {
                    log::debug!("[CODEX-BRIDGE] stream read ended: {e}");
                    break;
                }
            }
        };

        let Ok(v) = serde_json::from_str::<serde_json::Value>(&next_raw) else {
            continue;
        };

        // Handle RPC response vs Server-initiated request (both carry "id")
        if v.get("id").is_some() && v.get("method").and_then(|m| m.as_str()).is_none() {
            if v.get("id").and_then(|i| i.as_i64()) == Some(3) {
                if let Some(err) = v.get("error") {
                    let msg = err
                        .get("message")
                        .and_then(|m| m.as_str())
                        .unwrap_or("Codex turn/start 返回错误")
                        .to_string();
                    emit_err(pipe_writer, Some(tid.clone()), msg);
                    finished = true;
                    break;
                }
                if let Some(atid) = v
                    .get("result")
                    .and_then(|r| r.get("turn"))
                    .and_then(|t| t.get("id"))
                    .and_then(|s| s.as_str())
                {
                    active_turn_id = Some(atid.to_string());
                }
            }
            continue;
        }

        let Some(method) = v.get("method").and_then(|m| m.as_str()) else {
            continue;
        };
        let params = v.get("params");

        if !event_matches_thread(params, tid) {
            continue;
        }

        if let Some(req_id_val) = v.get("id").cloned() {
            if method.contains("requestApproval") {
                req_seq += 1;
                let approval_id = format!("cx-apr-{turn_id}-{req_seq}");
                let req_payload = build_codex_approval_request(turn_id, &approval_id, method, params);
                let title = req_payload.title.clone();
                let rx = register_approval_waiter(turn_id, &approval_id);
                if let Ok(json_payload) = serde_json::to_string(&req_payload) {
                    emit_stream_event(
                        pipe_writer,
                        &HarnessStreamEvent {
                            turn_id: turn_id.to_string(),
                            harness: "codex".to_string(),
                            kind: "approval_request".to_string(),
                            session_id: Some(tid.clone()),
                            text: Some(json_payload),
                            tool_name: Some(title),
                            error: None,
                        },
                    );
                }

                let wait_start = Instant::now();
                let mut handled_by_desktop = false;
                let mut approval_aborted = false;
                let mut resolved_decision: Option<String> = None;

                while wait_start.elapsed() < Duration::from_secs(180) {
                    match rx.try_recv() {
                        Ok(d) => {
                            resolved_decision = Some(d);
                            break;
                        }
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                            approval_aborted = true;
                            break;
                        }
                        Err(std::sync::mpsc::TryRecvError::Empty) => {}
                    }
                    if cancel_flag.load(Ordering::Acquire) {
                        resolved_decision = Some("decline".to_string());
                        break;
                    }
                    match ws.try_recv_text(Duration::from_millis(200)) {
                        Ok(Some(extra)) => {
                            if let Ok(ev) = serde_json::from_str::<serde_json::Value>(&extra) {
                                if ev.get("method").and_then(|m| m.as_str())
                                    == Some("serverRequest/resolved")
                                    && ev
                                        .get("params")
                                        .and_then(|p| p.get("requestId"))
                                        == Some(&req_id_val)
                                {
                                    handled_by_desktop = true;
                                    break;
                                }
                            }
                            buffered.push_back(extra);
                        }
                        Ok(None) => {}
                        Err(_) => {
                            approval_aborted = true;
                            break;
                        }
                    }
                }

                unregister_approval_waiter(&approval_id);

                if handled_by_desktop {
                    emit_stream_event(
                        pipe_writer,
                        &HarnessStreamEvent {
                            turn_id: turn_id.to_string(),
                            harness: "codex".to_string(),
                            kind: "approval_resolved".to_string(),
                            session_id: Some(tid.clone()),
                            text: Some(approval_id),
                            tool_name: Some("Codex 桌面端已处理审批".to_string()),
                            error: None,
                        },
                    );
                } else if approval_aborted {
                    break;
                } else {
                    let decision = resolved_decision.unwrap_or_else(|| "decline".to_string());
                    let (clean_decision, result_val) =
                        build_codex_approval_response(method, params, &decision);
                    let _ = ws.send_json(&serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": req_id_val,
                        "result": result_val
                    }));
                    emit_stream_event(
                        pipe_writer,
                        &HarnessStreamEvent {
                            turn_id: turn_id.to_string(),
                            harness: "codex".to_string(),
                            kind: "approval_resolved".to_string(),
                            session_id: Some(tid.clone()),
                            text: Some(approval_id),
                            tool_name: Some(if clean_decision == "decline" {
                                "已拒绝敏感操作".to_string()
                            } else {
                                "已放行操作，继续执行".to_string()
                            }),
                            error: None,
                        },
                    );
                }
            }
            continue;
        }

        if method == "turn/started" {
            if let Some(atid) = params
                .and_then(|p| p.get("turn"))
                .and_then(|t| t.get("id"))
                .and_then(|s| s.as_str())
            {
                active_turn_id = Some(atid.to_string());
            }
            continue;
        }

        if emit_codex_notification(
            turn_id,
            method,
            params,
            &resolved_thread_id,
            &mut emitted_delta,
            pipe_writer,
        ) {
            finished = true;
            break;
        }
    }

    ws.send_close();
    if !finished {
        emit_err(
            pipe_writer,
            resolved_thread_id,
            "Codex Bridge WebSocket 连接提前结束".to_string(),
        );
    }
}

pub(super) fn sanitize_claude_permission_mode(raw: Option<&str>) -> &'static str {
    match raw.map(|s| s.trim()).unwrap_or("manual") {
        "auto" => "auto",
        "acceptEdits" => "acceptEdits",
        "plan" => "plan",
        "dontAsk" => "dontAsk",
        "bypassPermissions" => "bypassPermissions",
        "manual" | "default" | "" => "manual",
        _ => "manual",
    }
}

#[derive(Default)]
pub(super) struct ClaudeStreamParseState {
    session_id: Option<String>,
    emitted_any_delta: bool,
    emitted_text_in_current_msg: bool,
    completed: bool,
}

pub(super) fn parse_claude_stream_json_line(
    turn_id: &str,
    line: &str,
    state: &mut ClaudeStreamParseState,
) -> Vec<HarnessStreamEvent> {
    let mut events = Vec::new();
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return events;
    }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) else {
        return events;
    };

    if let Some(sid) = v.get("session_id").and_then(|s| s.as_str()) {
        let clean_sid = sid.trim();
        if !clean_sid.is_empty() && state.session_id.as_deref() != Some(clean_sid) {
            state.session_id = Some(clean_sid.to_string());
            events.push(HarnessStreamEvent {
                turn_id: turn_id.to_string(),
                harness: "claude_code".to_string(),
                kind: "session".to_string(),
                session_id: state.session_id.clone(),
                text: None,
                tool_name: None,
                error: None,
            });
        }
    }

    let event_type = v.get("type").and_then(|s| s.as_str()).unwrap_or("");
    match event_type {
        "stream_event" => {
            let Some(ev) = v.get("event") else {
                return events;
            };
            let ev_type = ev.get("type").and_then(|s| s.as_str()).unwrap_or("");
            match ev_type {
                "message_start" => {
                    if state.emitted_text_in_current_msg {
                        // Separate multi-step assistant turns cleanly
                        events.push(HarnessStreamEvent {
                            turn_id: turn_id.to_string(),
                            harness: "claude_code".to_string(),
                            kind: "delta".to_string(),
                            session_id: state.session_id.clone(),
                            text: Some("\n\n".to_string()),
                            tool_name: None,
                            error: None,
                        });
                    }
                    state.emitted_text_in_current_msg = false;
                }
                "content_block_start" => {
                    if let Some(cb) = ev.get("content_block") {
                        if cb.get("type").and_then(|s| s.as_str()) == Some("tool_use") {
                            if let Some(name) = cb.get("name").and_then(|s| s.as_str()) {
                                events.push(HarnessStreamEvent {
                                    turn_id: turn_id.to_string(),
                                    harness: "claude_code".to_string(),
                                    kind: "tool".to_string(),
                                    session_id: state.session_id.clone(),
                                    text: None,
                                    tool_name: Some(name.to_string()),
                                    error: None,
                                });
                            }
                        }
                    }
                }
                "content_block_delta" => {
                    if let Some(delta) = ev.get("delta") {
                        if delta.get("type").and_then(|s| s.as_str()) == Some("text_delta") {
                            if let Some(txt) = delta.get("text").and_then(|s| s.as_str()) {
                                if !txt.is_empty() {
                                    state.emitted_any_delta = true;
                                    state.emitted_text_in_current_msg = true;
                                    events.push(HarnessStreamEvent {
                                        turn_id: turn_id.to_string(),
                                        harness: "claude_code".to_string(),
                                        kind: "delta".to_string(),
                                        session_id: state.session_id.clone(),
                                        text: Some(txt.to_string()),
                                        tool_name: None,
                                        error: None,
                                    });
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        "assistant" => {
            if v.get("is_api_error_message").and_then(|b| b.as_bool()) == Some(true) {
                return events;
            }
            if let Some(arr) = v
                .get("message")
                .and_then(|m| m.get("content"))
                .and_then(|c| c.as_array())
            {
                for item in arr {
                    if item.get("type").and_then(|s| s.as_str()) == Some("tool_use") {
                        if let Some(name) = item.get("name").and_then(|s| s.as_str()) {
                            events.push(HarnessStreamEvent {
                                turn_id: turn_id.to_string(),
                                harness: "claude_code".to_string(),
                                kind: "tool".to_string(),
                                session_id: state.session_id.clone(),
                                text: None,
                                tool_name: Some(name.to_string()),
                                error: None,
                            });
                        }
                    }
                }
                if !state.emitted_any_delta {
                    if let Some(content) = v.get("message").and_then(|m| m.get("content")) {
                        let txt = extract_claude_content_text(content);
                        if !txt.is_empty() {
                            state.emitted_any_delta = true;
                            state.emitted_text_in_current_msg = true;
                            events.push(HarnessStreamEvent {
                                turn_id: turn_id.to_string(),
                                harness: "claude_code".to_string(),
                                kind: "replace".to_string(),
                                session_id: state.session_id.clone(),
                                text: Some(txt),
                                tool_name: None,
                                error: None,
                            });
                        }
                    }
                }
            }
        }
        "result" => {
            state.completed = true;
            let is_err = v.get("is_error").and_then(|b| b.as_bool()).unwrap_or(false)
                || v.get("subtype")
                    .and_then(|s| s.as_str())
                    .map(|s| s.starts_with("error"))
                    .unwrap_or(false);
            let result_text = v
                .get("result")
                .and_then(|s| s.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            if is_err {
                let err_msg = result_text.unwrap_or_else(|| "Claude Code 执行失败".to_string());
                events.push(HarnessStreamEvent {
                    turn_id: turn_id.to_string(),
                    harness: "claude_code".to_string(),
                    kind: "error".to_string(),
                    session_id: state.session_id.clone(),
                    text: None,
                    tool_name: None,
                    error: Some(err_msg),
                });
            } else {
                if !state.emitted_any_delta {
                    if let Some(ref txt) = result_text {
                        events.push(HarnessStreamEvent {
                            turn_id: turn_id.to_string(),
                            harness: "claude_code".to_string(),
                            kind: "replace".to_string(),
                            session_id: state.session_id.clone(),
                            text: Some(txt.clone()),
                            tool_name: None,
                            error: None,
                        });
                    }
                }
                events.push(HarnessStreamEvent {
                    turn_id: turn_id.to_string(),
                    harness: "claude_code".to_string(),
                    kind: "completed".to_string(),
                    session_id: state.session_id.clone(),
                    text: result_text,
                    tool_name: None,
                    error: None,
                });
            }
        }
        _ => {}
    }
    events
}

pub fn build_claude_context_router_cli_args(router_paths: &[String]) -> Vec<String> {
    if router_paths.is_empty() {
        return Vec::new();
    }
    let mut args = Vec::new();
    let hidden_ctx = crate::pick::context_tree::format_hidden_router_instruction(router_paths);
    if !hidden_ctx.is_empty() {
        args.push("--append-system-prompt".to_string());
        args.push(hidden_ctx);
    }
    let mut seen_dirs = std::collections::HashSet::new();
    for rp in router_paths {
        let p = Path::new(rp.trim());
        // Grant Claude Code read access to the parent `captures/` folder (covers both `turn-*/`
        // leaf JSONs and sibling `pick-*.png` screenshots) when present on disk.
        let dir_cand = p
            .parent()
            .and_then(|turn_dir| {
                let captures = turn_dir.parent();
                captures.filter(|c| c.is_dir()).or(Some(turn_dir))
            })
            .filter(|d| d.is_dir());
        if let Some(dir) = dir_cand {
            let s = crate::pick::context_tree::normalize_agent_path(&dir.to_string_lossy());
            if !s.is_empty() && seen_dirs.insert(s.to_ascii_lowercase()) {
                args.push("--add-dir".to_string());
                args.push(s);
            }
        }
    }
    args
}

pub(super) fn run_claude_code_turn_in_medium(
    turn_id: &str,
    exe: &str,
    cwd: Option<&str>,
    session_id: Option<&str>,
    permission_mode: Option<&str>,
    model: Option<&str>,
    effort: Option<&str>,
    plan_mode: Option<bool>,
    chrome_enabled: Option<bool>,
    attachments: &[TurnAttachment],
    prompt: &str,
    pipe_writer: &mut impl Write,
) {
    let perm = if plan_mode == Some(true) {
        "plan"
    } else {
        sanitize_claude_permission_mode(permission_mode)
    };
    let (router_paths, non_router_atts) =
        super::transcript::split_context_router_attachments(attachments);
    let full_prompt =
        build_prompt_with_file_attachments(prompt, &non_router_atts, true).replace('\0', "");
    let mut cli_args: Vec<String> = vec![
        "-p".to_string(),
        "--output-format".to_string(),
        "stream-json".to_string(),
        "--verbose".to_string(),
        "--include-partial-messages".to_string(),
        "--permission-mode".to_string(),
        perm.to_string(),
    ];
    if chrome_enabled == Some(true) {
        cli_args.push("--chrome".to_string());
    }
    if let Some(m) = model.and_then(crate::win32_util::sanitize_cli_identifier) {
        cli_args.push("--model".to_string());
        cli_args.push(m.to_string());
    }
    if let Some(e) = effort.and_then(crate::win32_util::sanitize_cli_identifier) {
        cli_args.push("--effort".to_string());
        cli_args.push(e.to_string());
    }
    for att in &non_router_atts {
        if att.kind == "folder"
            && !att.path.trim().is_empty()
            && Path::new(att.path.trim()).is_dir()
        {
            cli_args.push("--add-dir".to_string());
            cli_args.push(att.path.trim().to_string());
        }
    }
    cli_args.extend(build_claude_context_router_cli_args(&router_paths));
    if let Some(sid) = session_id.and_then(super::sanitize_safe_session_id) {
        cli_args.push("--resume".to_string());
        cli_args.push(sid.to_string());
    }

    let cleaned_cwd = resolve_effective_workspace_dir(cwd);
    let exe_path = Path::new(exe);
    if !exe_path.is_file() {
        emit_stream_event(
            pipe_writer,
            &HarnessStreamEvent {
                turn_id: turn_id.to_string(),
                harness: "claude_code".to_string(),
                kind: "error".to_string(),
                session_id: None,
                text: None,
                tool_name: None,
                error: Some(format!("未找到 Claude Code 可执行文件: {exe}")),
            },
        );
        return;
    }

    let mut cmd = match build_local_command(exe_path, &cli_args) {
        Ok(c) => c,
        Err(e) => {
            emit_stream_event(
                pipe_writer,
                &HarnessStreamEvent {
                    turn_id: turn_id.to_string(),
                    harness: "claude_code".to_string(),
                    kind: "error".to_string(),
                    session_id: None,
                    text: None,
                    tool_name: None,
                    error: Some(format!("拒绝存在命令元字符的参数: {e}")),
                },
            );
            return;
        }
    };
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(ref dir) = cleaned_cwd {
        cmd.current_dir(dir);
    }

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            emit_stream_event(
                pipe_writer,
                &HarnessStreamEvent {
                    turn_id: turn_id.to_string(),
                    harness: "claude_code".to_string(),
                    kind: "error".to_string(),
                    session_id: None,
                    text: None,
                    tool_name: None,
                    error: Some(format!("启动 claude.exe 失败: {e}")),
                },
            );
            return;
        }
    };

    register_turn_pid(turn_id, child.id());

    // Write prompt to stdin and drain stderr on dedicated threads so neither pipe can ever deadlock
    // on large prompts or verbose stderr output!
    let stdin_writer = child.stdin.take().map(|mut stdin| {
        let prompt_bytes = full_prompt.into_bytes();
        std::thread::spawn(move || {
            let _ = stdin.write_all(&prompt_bytes);
            let _ = stdin.flush();
            drop(stdin);
        })
    });
    let stderr_reader = child.stderr.take().map(|mut se| {
        std::thread::spawn(move || {
            let mut s = String::new();
            let _ = std::io::Read::read_to_string(&mut se, &mut s);
            s
        })
    });

    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        if let Some(t) = stdin_writer {
            let _ = t.join();
        }
        if let Some(t) = stderr_reader {
            let _ = t.join();
        }
        return;
    };

    let reader = BufReader::new(stdout);
    let mut state = ClaudeStreamParseState {
        session_id: session_id
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.trim().to_string()),
        ..Default::default()
    };

    for line in reader.lines().map_while(Result::ok) {
        let evts = parse_claude_stream_json_line(turn_id, &line, &mut state);
        for evt in evts {
            emit_stream_event(pipe_writer, &evt);
        }
    }

    if let Some(t) = stdin_writer {
        let _ = t.join();
    }
    let status = child.wait();
    let stderr_text = stderr_reader
        .and_then(|t| t.join().ok())
        .unwrap_or_default();
    if !state.completed {
        let ok = status.map(|s| s.success()).unwrap_or(false);
        if ok {
            emit_stream_event(
                pipe_writer,
                &HarnessStreamEvent {
                    turn_id: turn_id.to_string(),
                    harness: "claude_code".to_string(),
                    kind: "completed".to_string(),
                    session_id: state.session_id,
                    text: None,
                    tool_name: None,
                    error: None,
                },
            );
        } else {
            let err = if stderr_text.trim().is_empty() {
                "Claude Code 进程异常退出".to_string()
            } else {
                stderr_text.trim().chars().take(280).collect()
            };
            emit_stream_event(
                pipe_writer,
                &HarnessStreamEvent {
                    turn_id: turn_id.to_string(),
                    harness: "claude_code".to_string(),
                    kind: "error".to_string(),
                    session_id: state.session_id,
                    text: None,
                    tool_name: None,
                    error: Some(err),
                },
            );
        }
    }
}

#[derive(Debug, Clone)]
pub struct ExternalTurnRequest {
    pub harness: HarnessKind,
    pub turn_id: String,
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
}

/// Dispatches an external harness turn via the medium-integrity broker and streams NDJSON events
/// straight into the Tauri `bar` WebView via `window.__DSB_HARNESS_EVENT__(evt)`.
pub fn start_external_harness_turn(
    app: AppHandle,
    broker: std::sync::Arc<BrokerClient>,
    req_in: ExternalTurnRequest,
) -> Result<(), String> {
    let harness = req_in.harness;
    let turn_id = req_in.turn_id;
    if harness == HarnessKind::Dsh {
        let perm = req_in
            .permission_mode
            .as_deref()
            .or(req_in.execution_mode.as_deref())
            .or(req_in.sandbox_mode.as_deref());
        return dsh_api::start_dsh_turn(
            app,
            None,
            turn_id,
            dsh_api::DshTurnTarget {
                session_id: req_in.session_id,
                cwd: req_in.cwd,
                title: req_in.session_title,
            },
            req_in.model,
            req_in.effort,
            perm.map(|s| s.to_string()),
            req_in.attachments,
            req_in.prompt,
        );
    }

    let exe = match harness {
        HarnessKind::Antigravity => {
            // Desktop conversations deliver via official `agentapi` sidecar even if `agy.exe` CLI is absent.
            match resolve_agy_exe() {
                Some(p) => p,
                None if resolve_antigravity_desktop_exe().is_some() => PathBuf::new(),
                None => return Err("未检测到本机 Antigravity 安装".to_string()),
            }
        }
        HarnessKind::Codex => {
            resolve_codex_exe().ok_or_else(|| "未检测到本机 Codex 安装".to_string())?
        }
        HarnessKind::ClaudeCode => {
            resolve_claude_exe().ok_or_else(|| "未检测到本机 Claude Code CLI 安装".to_string())?
        }
        HarnessKind::Dsh => unreachable!(),
    };

    let (pipe_short, server_pipe) = broker
        .create_oneshot_read_pipe(&turn_id)
        .map_err(|e| format!("创建流式管道失败: {e}"))?;

    let req = BrokerRequest::StartHarnessTurn {
        turn_id: turn_id.clone(),
        harness: harness.as_str().to_string(),
        exe: exe.to_string_lossy().to_string(),
        acp_args: Vec::new(),
        cwd: req_in.cwd,
        project_id: req_in.project_id,
        session_id: req_in.session_id,
        session_title: req_in.session_title,
        permission_mode: req_in.permission_mode,
        model: req_in.model,
        effort: req_in.effort,
        sandbox_mode: req_in.sandbox_mode,
        execution_mode: req_in.execution_mode,
        fast_speed: req_in.fast_speed,
        plan_mode: req_in.plan_mode,
        chrome_enabled: req_in.chrome_enabled,
        enabled_plugins: req_in.enabled_plugins,
        attachments: req_in.attachments,
        prompt: req_in.prompt,
        out_pipe: pipe_short,
    };

    let resp = broker.call(req);
    if !resp.ok {
        return Err(resp
            .error
            .unwrap_or_else(|| "启动普通权限 Harness 子进程失败".to_string()));
    }

    std::thread::Builder::new()
        .name(format!("harness-stream-{}", harness.as_str()))
        .spawn(move || {
            let Ok(reader) = server_pipe.accept_and_read() else {
                let err_evt = HarnessStreamEvent {
                    turn_id: turn_id.clone(),
                    harness: harness.as_str().to_string(),
                    kind: "error".to_string(),
                    session_id: None,
                    text: None,
                    tool_name: None,
                    error: Some("流式管道未能连接".to_string()),
                };
                push_harness_event_to_bar(&app, &err_evt);
                return;
            };
            for line in reader.lines().map_while(Result::ok) {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Ok(evt) = serde_json::from_str::<HarnessStreamEvent>(trimmed) {
                    if matches!(evt.kind.as_str(), "error" | "completed" | "tool" | "session") {
                        log::info!(
                            "[HARNESS_EVT] harness={} turn={} kind={} session={:?} tool={:?} err={:?}",
                            evt.harness,
                            evt.turn_id,
                            evt.kind,
                            evt.session_id,
                            evt.tool_name,
                            evt.error
                        );
                    }
                    push_harness_event_to_bar(&app, &evt);
                }
            }
        })
        .map_err(|e| format!("启动流式读取线程失败: {e}"))?;

    Ok(())
}

pub fn start_acp_harness_turn(
    app: AppHandle,
    broker: std::sync::Arc<BrokerClient>,
    harness_id: String,
    spec: crate::acp::AcpAgentSpec,
    turn_id: String,
    cwd: Option<String>,
    session_id: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    mode: Option<String>,
    attachments: Vec<TurnAttachment>,
    prompt: String,
) -> Result<(), String> {
    if !spec.available {
        return Err(format!("未找到 ACP 命令：{}", spec.command));
    }
    let (pipe_short, server_pipe) = broker
        .create_oneshot_read_pipe(&turn_id)
        .map_err(|e| format!("创建流式管道失败: {e}"))?;

    let req = BrokerRequest::StartHarnessTurn {
        turn_id: turn_id.clone(),
        harness: harness_id.clone(),
        exe: spec.command,
        acp_args: spec.args,
        cwd: cwd.or(spec.default_cwd),
        project_id: None,
        session_id,
        session_title: None,
        permission_mode: mode.clone(),
        model,
        effort,
        sandbox_mode: None,
        execution_mode: mode,
        fast_speed: None,
        plan_mode: None,
        chrome_enabled: None,
        enabled_plugins: Vec::new(),
        attachments,
        prompt,
        out_pipe: pipe_short,
    };

    let resp = broker.call(req);
    if !resp.ok {
        return Err(resp
            .error
            .unwrap_or_else(|| "启动 ACP Agent 进程失败".to_string()));
    }

    std::thread::Builder::new()
        .name(format!("acp-stream-{}", crate::acp::normalize_acp_slug(&harness_id)))
        .spawn(move || {
            let Ok(reader) = server_pipe.accept_and_read() else {
                let err_evt = HarnessStreamEvent {
                    turn_id: turn_id.clone(),
                    harness: harness_id.clone(),
                    kind: "error".to_string(),
                    session_id: None,
                    text: None,
                    tool_name: None,
                    error: Some("ACP 流式管道未能连接".to_string()),
                };
                push_harness_event_to_bar(&app, &err_evt);
                return;
            };
            for line in reader.lines().map_while(Result::ok) {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Ok(evt) = serde_json::from_str::<HarnessStreamEvent>(trimmed) {
                    if matches!(evt.kind.as_str(), "error" | "completed" | "tool" | "session") {
                        log::info!(
                            "[HARNESS_EVT] harness={} turn={} kind={} session={:?} tool={:?} err={:?}",
                            evt.harness,
                            evt.turn_id,
                            evt.kind,
                            evt.session_id,
                            evt.tool_name,
                            evt.error
                        );
                    }
                    push_harness_event_to_bar(&app, &evt);
                }
            }
        })
        .map_err(|e| format!("启动 ACP 流式读取线程失败: {e}"))?;

    Ok(())
}
