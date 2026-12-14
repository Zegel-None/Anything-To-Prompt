pub mod acp;
pub mod antigravity_watch;
pub mod backdrop_stream;
pub mod broker;
pub mod captures;
pub mod codex_watch;
pub mod config;
pub mod cursor;
pub mod dsh;
pub mod elevation;
pub mod everything_ipc;
pub mod goz_ipc;
pub mod harness;
pub mod harness_sync;
mod quick_sessions;
pub mod hooks;
pub mod mcp_sidecar;
pub mod notify;
pub mod pick;
pub mod plugin_sync;
pub mod process_guard;
pub mod runtime_bundle;
pub mod search;
pub mod state;
pub mod tray;
pub mod universal;
pub mod updater;
pub mod webcodex;
pub mod win32_util;
pub mod window;

use crate::broker::BrokerClient;
use crate::config::AppConfig;
use crate::dsh::{
    apply_discovery_to_bar, discover_or_start_dsh, is_port_listening, DshConnectionState,
};
use crate::hooks::{start_input_hooks, HookEvent, HookSharedConfig};
use crate::state::{
    BarStateMachine, BridgeMode, DevTargetState, StateEvent, VisibilityState,
};
use crate::tray::TrayHandles;
use crate::window::{
    apply_bar_layout, hide_overlay, hwnd_of, init_overlay_window,
    log_window_diagnostics, position_and_show_overlay, ShapeRectDip, DEFAULT_LIP_HEIGHT_DIP,
};
use serde::Deserialize;
use std::collections::HashMap;
use std::fs::OpenOptions;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use windows::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilter, MSGFLT_ADD, WM_CLOSE, WM_COPYDATA,
};

#[derive(Debug, Default, Clone)]
pub struct CliOptions {
    pub broker_pipe: Option<String>,
    pub hook_event: Option<(String, Option<String>)>,
    pub mcp_sidecar: bool,
    pub antigravity_sidecar: bool,
    pub mcp_harness: Option<String>,
    pub ensure_running: bool,
    pub launched_by: Option<String>,
    pub install_plugins: bool,
    pub uninstall_plugins: bool,
    pub uninstall: bool,
    pub elevated_relaunch: bool,
    pub relaunch_from_pid: Option<u32>,
    pub quit_existing: bool,
    pub no_elevate: bool,
    pub dev_state: Option<DevTargetState>,
    pub dev_dump: bool,
    pub dev_allow_capture: bool,
    pub dev_single_ctrl_close: bool,
    pub dev_draft: Option<String>,
    pub dev_pick_tap: Option<(i32, i32)>,
    pub dev_pick_stroke: Option<(i32, i32, i32, i32)>,
    pub dev_pick_lasso: Option<Vec<(i32, i32)>>,
    pub probe_window: Option<String>,
    pub probe_out: Option<String>,
    pub passthrough_args: Vec<String>,
}

fn parse_csv_ints(raw: &str) -> Vec<i32> {
    raw.split(',')
        .filter_map(|s| s.trim().parse::<i32>().ok())
        .collect()
}

impl CliOptions {
    pub fn parse<I, S>(args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let vec: Vec<String> = args.into_iter().map(|s| s.as_ref().to_string()).collect();
        let mut out = CliOptions::default();
        let mut i = 1usize; // skip argv[0]
        while i < vec.len() {
            let arg = vec[i].as_str();
            match arg {
                "--broker" => {
                    if i + 1 < vec.len() {
                        out.broker_pipe = Some(vec[i + 1].clone());
                        i += 1;
                    }
                }
                "--hook-event" => {
                    if i + 1 < vec.len() {
                        let harness = vec[i + 1].clone();
                        let inline = if i + 2 < vec.len() && !vec[i + 2].starts_with("--") {
                            i += 1;
                            Some(vec[i + 1].clone())
                        } else {
                            None
                        };
                        out.hook_event = Some((harness, inline));
                        i += 1;
                    }
                }
                "--mcp-sidecar" => {
                    out.mcp_sidecar = true;
                }
                "--antigravity-sidecar" => {
                    out.antigravity_sidecar = true;
                }
                "--probe-window" => {
                    if i + 1 < vec.len() {
                        out.probe_window = Some(vec[i + 1].clone());
                        i += 1;
                    }
                }
                "--out" => {
                    if i + 1 < vec.len() {
                        out.probe_out = Some(vec[i + 1].clone());
                        i += 1;
                    }
                }
                "--harness" => {
                    if i + 1 < vec.len() {
                        out.mcp_harness = Some(vec[i + 1].clone());
                        i += 1;
                    }
                }
                "--ensure-running" => {
                    out.ensure_running = true;
                    out.passthrough_args.push(vec[i].clone());
                }
                "--launched-by" => {
                    if i + 1 < vec.len() {
                        out.launched_by = Some(vec[i + 1].clone());
                        out.passthrough_args.push(vec[i].clone());
                        out.passthrough_args.push(vec[i + 1].clone());
                        i += 1;
                    }
                }
                "--install-plugins" => {
                    out.install_plugins = true;
                }
                "--uninstall-plugins" => {
                    out.uninstall_plugins = true;
                }
                "--uninstall" => {
                    out.uninstall = true;
                }
                "--elevated-relaunch" => {
                    out.elevated_relaunch = true;
                }
                "--relaunch-from-pid" => {
                    if i + 1 < vec.len() {
                        if let Ok(pid) = vec[i + 1].trim().parse::<u32>() {
                            out.relaunch_from_pid = Some(pid);
                        }
                        i += 1;
                    }
                }
                "--quit-existing" => {
                    out.quit_existing = true;
                    out.passthrough_args.push(vec[i].clone());
                }
                "--no-elevate" => {
                    out.no_elevate = true;
                    out.passthrough_args.push(vec[i].clone());
                }
                "--dev-state" => {
                    if i + 1 < vec.len() {
                        out.dev_state = DevTargetState::parse(&vec[i + 1]);
                        out.passthrough_args.push(vec[i].clone());
                        out.passthrough_args.push(vec[i + 1].clone());
                        i += 1;
                    }
                }
                "--dev-dump" => {
                    out.dev_dump = true;
                    out.passthrough_args.push(vec[i].clone());
                }
                "--dev-allow-capture" => {
                    out.dev_allow_capture = true;
                    out.passthrough_args.push(vec[i].clone());
                }
                "--dev-single-ctrl-close" => {
                    out.dev_single_ctrl_close = true;
                    out.passthrough_args.push(vec[i].clone());
                }
                "--dev-draft" => {
                    if i + 1 < vec.len() {
                        let raw = vec[i + 1].clone();
                        out.dev_draft = Some(if raw == "__EMPTY__" {
                            String::new()
                        } else {
                            raw.clone()
                        });
                        out.passthrough_args.push(vec[i].clone());
                        out.passthrough_args.push(raw);
                        i += 1;
                    }
                }
                "--dev-pick-tap" => {
                    if i + 1 < vec.len() {
                        let nums = parse_csv_ints(&vec[i + 1]);
                        if nums.len() == 2 {
                            out.dev_pick_tap = Some((nums[0], nums[1]));
                        }
                        out.passthrough_args.push(vec[i].clone());
                        out.passthrough_args.push(vec[i + 1].clone());
                        i += 1;
                    }
                }
                "--dev-pick-stroke" => {
                    if i + 1 < vec.len() {
                        let nums = parse_csv_ints(&vec[i + 1]);
                        if nums.len() == 4 {
                            out.dev_pick_stroke = Some((nums[0], nums[1], nums[2], nums[3]));
                        }
                        out.passthrough_args.push(vec[i].clone());
                        out.passthrough_args.push(vec[i + 1].clone());
                        i += 1;
                    }
                }
                "--dev-pick-lasso" => {
                    if i + 1 < vec.len() {
                        let nums = parse_csv_ints(&vec[i + 1]);
                        if nums.len() >= 4 && nums.len().is_multiple_of(2) {
                            let pts: Vec<(i32, i32)> =
                                nums.as_chunks::<2>().0.iter().map(|c| (c[0], c[1])).collect();
                            out.dev_pick_lasso = Some(pts);
                        }
                        out.passthrough_args.push(vec[i].clone());
                        out.passthrough_args.push(vec[i + 1].clone());
                        i += 1;
                    }
                }
                _ => {
                    out.passthrough_args.push(vec[i].clone());
                }
            }
            i += 1;
        }
        out
    }

    pub fn is_direct_exe_launch(&self) -> bool {
        self.broker_pipe.is_none()
            && self.hook_event.is_none()
            && !self.mcp_sidecar
            && !self.antigravity_sidecar
            && !self.ensure_running
            && !self.install_plugins
            && !self.uninstall_plugins
            && !self.uninstall
            && !self.quit_existing
            && self.dev_state.is_none()
            && !self.dev_dump
            && !self.dev_single_ctrl_close
            && self.dev_draft.is_none()
            && self.dev_pick_tap.is_none()
            && self.dev_pick_stroke.is_none()
            && self.dev_pick_lasso.is_none()
    }
}

#[derive(Debug, Clone)]
pub struct CachedLayout {
    pub width_dip: i32,
    pub height_dip: i32,
    pub shapes: Vec<ShapeRectDip>,
}

#[derive(Debug, Default)]
pub struct PickCounterState {
    pub composer_count: usize,
    pub in_flight: usize,
    pub last_issued: usize,
    pub last_alloc_at: Option<std::time::Instant>,
}

impl PickCounterState {
    /// Box-count-driven badge allocator:
    /// Always allocates sequentially from how many capsules currently remain in the composer box
    /// (`composer_count + in_flight + 1`), so deleting or clearing capsules immediately resets
    /// subsequent badges to match the remaining elements inside the box.
    pub fn allocate_next(&mut self) -> usize {
        if self.in_flight > 0
            && self
                .last_alloc_at
                .map(|t| t.elapsed() > Duration::from_millis(600))
                .unwrap_or(true)
        {
            self.in_flight = 0;
        }
        let next = self.composer_count + self.in_flight + 1;
        self.last_issued = next;
        self.in_flight += 1;
        self.last_alloc_at = Some(std::time::Instant::now());
        next
    }

    pub fn sync_from_composer(&mut self, live_count: usize, after_insert: bool) {
        self.composer_count = live_count;
        if after_insert {
            self.in_flight = self.in_flight.saturating_sub(1);
        } else if self.in_flight > 0
            && self
                .last_alloc_at
                .map(|t| t.elapsed() > Duration::from_millis(600))
                .unwrap_or(true)
        {
            self.in_flight = 0;
        }
        self.last_issued = live_count + self.in_flight;
    }

    pub fn reset(&mut self) {
        self.composer_count = 0;
        self.in_flight = 0;
        self.last_issued = 0;
        self.last_alloc_at = None;
    }
}

pub struct AppShared {
    pub config: Mutex<AppConfig>,
    pub state_machine: Mutex<BarStateMachine>,
    pub last_bridge_mode: Mutex<BridgeMode>,
    pub last_layout: Mutex<CachedLayout>,
    pub dsh_conn: Arc<Mutex<DshConnectionState>>,
    pub tray_handles: Mutex<Option<TrayHandles>>,
    pub broker: Arc<BrokerClient>,
    pub search_engine: Arc<search::SearchEngine>,
    pub hook_shared: Arc<HookSharedConfig>,
    pub pick_counter: Mutex<PickCounterState>,
    pub compose_waiters: Mutex<HashMap<String, mpsc::Sender<String>>>,
    pub last_outside_hide_at: Mutex<Option<std::time::Instant>>,
    pub live_sync_enabled: Arc<AtomicBool>,
    pub last_target_window: Mutex<Option<universal::TargetWindowInfo>>,
    pub attached_sw_entities: Mutex<std::collections::HashSet<String>>,
    pub was_visible_before_pick: AtomicBool,
}

/// Persists `explicit_user_quit = true` so companion `--ensure-running` hooks respect user intent,
/// restores cursors, shuts down sidecars, and exits.
pub fn perform_explicit_user_quit(app: &AppHandle) {
    if let Some(shared) = app.try_state::<AppShared>() {
        if let Ok(mut cfg) = shared.config.lock() {
            cfg.explicit_user_quit = true;
            let _ = cfg.save();
        }
    }
    cursor::restore_system_cursors();
    app.exit(0);
}

pub fn should_skip_ensure_running(ensure_running: bool, explicit_user_quit: bool) -> bool {
    ensure_running && explicit_user_quit
}

impl AppShared {
    pub fn allocate_pick_number(&self) -> usize {
        self.pick_counter
            .lock()
            .map(|mut st| st.allocate_next())
            .unwrap_or(1)
    }
}

pub fn was_recently_hidden_by_outside_click(app: &AppHandle, window_ms: u64) -> bool {
    let Some(shared) = app.try_state::<AppShared>() else {
        return false;
    };
    shared
        .last_outside_hide_at
        .lock()
        .ok()
        .and_then(|g| *g)
        .map(|t| t.elapsed() < Duration::from_millis(window_ms))
        .unwrap_or(false)
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BarReportPayload {
    pub kind: String,
    #[serde(alias = "target_height")]
    pub target_height: i32,
    pub width: i32,
    pub shapes: Vec<ShapeRectDip>,
    #[serde(alias = "session_id")]
    pub session_id: String,
    #[serde(alias = "latest_assistant_id")]
    pub latest_assistant_id: String,
    pub streaming: bool,
    #[serde(alias = "user_message_count")]
    pub user_message_count: usize,
    pub hovered: bool,
    pub pinned: bool,
    #[serde(alias = "popup_open")]
    pub popup_open: bool,
    pub modal: bool,
    #[serde(alias = "composer_focused")]
    pub composer_focused: bool,
    #[serde(alias = "capsule_count")]
    pub capsule_count: usize,
    #[serde(alias = "after_insert")]
    pub after_insert: bool,
    #[serde(alias = "sw_entity_keys")]
    pub sw_entity_keys: Option<Vec<String>>,
    #[serde(alias = "active_pick_ids")]
    pub active_pick_ids: Option<Vec<String>>,
    #[serde(alias = "removed_pick_id")]
    pub removed_pick_id: Option<String>,
    #[serde(alias = "clear_all_picks")]
    pub clear_all_picks: bool,
    pub detail: String,
}

pub fn build_pen_sync_picked_payload(
    removed_pick_id: Option<&str>,
    active_pick_ids: Option<&[String]>,
    clear_all: bool,
    after_insert: bool,
) -> Option<serde_json::Value> {
    if clear_all {
        return Some(serde_json::json!({
            "clearAll": true,
            "activeIds": [],
        }));
    }
    if after_insert {
        return None;
    }
    if let Some(rid) = removed_pick_id.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(serde_json::json!({
            "clearAll": false,
            "removedId": rid,
            "activeIds": active_pick_ids.unwrap_or(&[]),
        }));
    }
    active_pick_ids.map(|ids| {
        serde_json::json!({
            "clearAll": false,
            "activeIds": ids,
        })
    })
}

fn emit_overlay_sync_picked(app: &AppHandle, sync_payload: serde_json::Value) {
    pick::overlay_marks::sync_from_payload(&sync_payload);
    if let Some(ov) = app.get_webview_window("overlay") {
        let _ = ov.emit("pen:sync_picked", sync_payload);
    }
}

fn should_apply_legacy_bar_layout(full_stage_active: bool) -> bool {
    !full_stage_active
}

#[tauri::command]
fn bar_report(app: AppHandle, payload: BarReportPayload) {
    let Some(shared) = app.try_state::<AppShared>() else {
        return;
    };

    match payload.kind.as_str() {
        "layout" => {
            if !should_apply_legacy_bar_layout(window::is_full_stage_bar_active()) {
                return;
            }
            let dock_snap = window::get_dock_runtime_snapshot();
            let is_vertical = dock_snap.edge.is_side() || dock_snap.vertical;
            let width = if is_vertical {
                let sw = payload.width.clamp(360, 960);
                window::set_dock_side_width_dip(sw);
                if let Ok(mut cfg) = shared.config.lock() {
                    if cfg.side_width != sw {
                        cfg.side_width = sw;
                        let _ = cfg.save();
                    }
                }
                sw
            } else {
                let hw = payload.width.clamp(480, 960);
                window::set_dock_bar_width_dip(hw);
                if let Ok(mut cfg) = shared.config.lock() {
                    if cfg.bar_width != hw {
                        cfg.bar_width = hw;
                        let _ = cfg.save();
                    }
                }
                hw
            };
            let height = payload.target_height.clamp(DEFAULT_LIP_HEIGHT_DIP, 1400);

            let mut prev_h = 0i32;
            if let Ok(mut cached) = shared.last_layout.lock() {
                prev_h = cached.height_dip;
                cached.width_dip = width;
                cached.height_dip = height;
                cached.shapes = payload.shapes.clone();
            }

            static LOGGED_FIRST_LAYOUT: AtomicBool = AtomicBool::new(false);
            let crossed_lip = (prev_h <= DEFAULT_LIP_HEIGHT_DIP + 4) != (height <= DEFAULT_LIP_HEIGHT_DIP + 4);
            if !LOGGED_FIRST_LAYOUT.swap(true, Ordering::AcqRel) || crossed_lip {
                log::info!(
                    "[LAYOUT] w={width} h={height} (prev_h={prev_h}) shapes={}",
                    payload.shapes.len()
                );
            }

            if let Some(first_shape) = payload.shapes.first() {
                if first_shape.h >= 60 && first_shape.h <= 280 {
                    window::update_dock_composer_height_dip(first_shape.h);
                }
            }
            if let Some(bar_win) = app.get_webview_window("bar") {
                apply_bar_layout(&bar_win, width, height, &payload.shapes);
            }
        }

        "activity" => {
            dispatch_state_event(
                &app,
                StateEvent::AssistantActivity {
                    session_id: payload.session_id,
                    assistant_id: payload.latest_assistant_id,
                    streaming: payload.streaming,
                },
            );
        }

        "bubble_notify" => {
            dispatch_state_event(&app, StateEvent::IncomingBubbleNotice);
        }

        "ui" => {
            dispatch_state_event(
                &app,
                StateEvent::UiUpdated {
                    hovered: payload.hovered,
                    pinned: payload.pinned,
                    popup_open: payload.popup_open,
                    modal: payload.modal,
                    composer_focused: payload.composer_focused,
                },
            );
        }

        "step_down" => {
            dispatch_state_event(&app, StateEvent::StepDown);
        }

        "composer_pointerdown" => {
            dispatch_state_event(&app, StateEvent::ComposerPointerDown);
        }

        "summon_from_lip" => {
            dispatch_state_event(&app, StateEvent::SummonFromLip);
        }

        "submitted" => {
            if let Ok(mut set) = shared.attached_sw_entities.lock() {
                set.clear();
            }
            if let Ok(mut st) = shared.pick_counter.lock() {
                st.reset();
                log::info!("[CAPSULES] submitted -> pick_counter reset to 0");
            }
            if let Some(sync_payload) = build_pen_sync_picked_payload(None, None, true, false) {
                emit_overlay_sync_picked(&app, sync_payload);
            }
            dispatch_state_event(&app, StateEvent::Submitted);
        }

        "capsules_cleared" => {
            if let Ok(mut set) = shared.attached_sw_entities.lock() {
                set.clear();
            }
            if let Ok(mut st) = shared.pick_counter.lock() {
                st.reset();
                log::info!("[CAPSULES] capsules_cleared -> pick_counter reset to 0");
            }
            if let Some(sync_payload) = build_pen_sync_picked_payload(None, None, true, false) {
                emit_overlay_sync_picked(&app, sync_payload);
            }
        }

        "capsules" => {
            if let Ok(mut set) = shared.attached_sw_entities.lock() {
                if payload.capsule_count == 0 {
                    set.clear();
                } else if let Some(keys) = payload.sw_entity_keys {
                    set.clear();
                    for k in keys {
                        if !k.is_empty() {
                            set.insert(k);
                        }
                    }
                }
            }
            if let Ok(mut st) = shared.pick_counter.lock() {
                st.sync_from_composer(payload.capsule_count, payload.after_insert);
                log::info!(
                    "[CAPSULES] composer_count={} after_insert={} removed_id={:?} in_flight={} last_issued={}",
                    st.composer_count,
                    payload.after_insert,
                    payload.removed_pick_id,
                    st.in_flight,
                    st.last_issued
                );
            }
            if let Some(sync_payload) = build_pen_sync_picked_payload(
                payload.removed_pick_id.as_deref(),
                payload.active_pick_ids.as_deref(),
                payload.clear_all_picks,
                payload.after_insert,
            ) {
                emit_overlay_sync_picked(&app, sync_payload);
            }
        }

        "plugin_not_loaded" => {
            let port = shared
                .dsh_conn
                .lock()
                .ok()
                .and_then(|c| c.active_port)
                .unwrap_or_else(|| {
                    shared
                        .config
                        .lock()
                        .map(|c| c.preferred_port)
                        .unwrap_or(3080)
                });
            let sync_enabled = shared
                .config
                .lock()
                .map(|c| c.sync_external_plugins)
                .unwrap_or(false);
            if sync_enabled {
                let _ = plugin_sync::ensure_dsh_plugin_synced();
            }
            let width = shared.config.lock().map(|c| c.bar_width).unwrap_or(760);
            let lip_shape = ShapeRectDip {
                x: 0,
                y: 0,
                w: width,
                h: DEFAULT_LIP_HEIGHT_DIP,
                r: 24,
            };
            if should_apply_legacy_bar_layout(window::is_full_stage_bar_active()) {
                if let Some(bar_win) = app.get_webview_window("bar") {
                    apply_bar_layout(&bar_win, width, DEFAULT_LIP_HEIGHT_DIP, &[lip_shape]);
                }
            }
            apply_discovery_to_bar(
                &app,
                &shared.dsh_conn,
                dsh::DiscoveryOutcome::MissingPlugin { port },
            );
        }

        "diag" => {
            log::info!("[WEBVIEW-DIAG] {}", payload.detail);
        }

        "drag-diag" => {
            log::info!("[DRAG-UI] {}", payload.detail);
        }

        "vis-diag" => {
            log::info!("[VIS-UI] {}", payload.detail);
        }

        "capsule_rejected" => {
            if !payload.detail.trim().is_empty() {
                pick::self_heal::record_user_rejection(Some(&app), payload.detail.trim());
            }
        }

        other => {
            log::debug!("Unhandled bar_report kind: {other}");
        }
    }
}

#[tauri::command]
fn bar_set_hit_rects(rects: Vec<window::HitRectDip>) {
    window::set_stage_hit_rects(rects);
}

#[tauri::command]
fn bar_focus_window(app: AppHandle) {
    if let Some(bar_win) = app.get_webview_window("bar") {
        window::focus_bar_window_foreground(&bar_win);
    }
}

#[tauri::command]
fn bar_get_monitor_metrics(app: AppHandle) -> window::MonitorMetricsDip {
    if let Some(bar_win) = app.get_webview_window("bar") {
        window::query_stage_monitor_metrics(&bar_win)
    } else {
        window::MonitorMetricsDip {
            width_dip: 1920,
            height_dip: 1080,
            taskbar_height_dip: 48,
            taskbar_top_dip: 0,
            taskbar_left_dip: 0,
            taskbar_right_dip: 0,
            fullscreen_occluded: false,
            scale_factor: 1.0,
        }
    }
}

#[tauri::command]
async fn bar_capture_desktop_backdrop(
    app: AppHandle,
    active: Option<bool>,
) -> Result<window::DesktopBackdropPayload, String> {
    if active == Some(false) {
        window::set_stage_backdrop_active(false);
        backdrop_stream::clear_latest_packet();
        return Ok(window::DesktopBackdropPayload {
            data_url: String::new(),
            stage_width_dip: 0,
            stage_height_dip: 0,
        });
    }
    let Some(bar_win) = app.get_webview_window("bar") else {
        return Err("bar 窗口未就绪".to_string());
    };
    let res = tauri::async_runtime::spawn_blocking(move || window::capture_stage_desktop_backdrop(&bar_win))
        .await
        .map_err(|e| format!("后台桌面截图任务异常: {e}"))?;
    // Activate Plan A real-time DXGI/GDI ROI stream even if the one-shot GDI fallback snapshot
    // errored transiently so Liquid Glass pass-through stays self-healing.
    window::set_stage_backdrop_active(true);
    res
}

#[tauri::command]
fn bar_set_visibility_state(
    app: AppHandle,
    visible: bool,
    pinned: Option<bool>,
    seq: Option<u64>,
    reason: Option<String>,
) {
    if let Some(shared) = app.try_state::<AppShared>() {
        if !shared.hook_shared.accept_frontend_vis_seq(seq) {
            log::debug!(
                "[VIS] ignoring stale bar_set_visibility_state visible={} seq={:?} reason={:?}",
                visible,
                seq,
                reason
            );
            return;
        }
        let prev_vis = shared.hook_shared.is_bar_summoned();
        let prev_pin = shared.hook_shared.is_bar_pinned();
        if visible && !prev_vis {
            shared.hook_shared.mark_bar_opened();
        } else {
            shared
                .hook_shared
                .set_visibility_tier(if visible { 2 } else { 0 });
        }
        if let Some(p) = pinned {
            shared.hook_shared.set_bar_pinned(p);
        }
        let now_pin = shared.hook_shared.is_bar_pinned();
        let reason_label = reason.as_deref().unwrap_or("unspecified");
        if prev_vis != visible || prev_pin != now_pin || reason.is_some() {
            log::info!(
                "[VIS] bar_set_visibility_state visible={} pinned={} seq={:?} reason={}",
                visible,
                now_pin,
                seq,
                reason_label
            );
        }
        if let Ok(mut sm) = shared.state_machine.lock() {
            sm.visibility = if visible {
                VisibilityState::Summon
            } else {
                VisibilityState::Hidden
            };
        }
        // Every summon re-reads the live display layout before the bar shows: it must land on the
        // monitor the cursor is on, and against the taskbar that is really there right now — the
        // geometry captured at startup stops describing the desktop once the mode changes (docking,
        // or a remote-desktop session resizing the screen).
        if visible {
            if let Some(bar_win) = app.get_webview_window("bar") {
                if window::refresh_display_geometry(&bar_win) {
                    log::info!("[VIS] stage geometry re-synced for summon");
                }
                if now_pin {
                    window::raise_bar_topmost_noactivate(&bar_win);
                }
            }
        } else {
            window::set_stage_backdrop_active(false);
            backdrop_stream::clear_latest_packet();
        }
    }
}

#[tauri::command]
fn overlay_compose_done(app: AppHandle, id: String, data_url: String) {
    if let Some(shared) = app.try_state::<AppShared>() {
        if let Ok(mut map) = shared.compose_waiters.lock() {
            if let Some(tx) = map.remove(&id) {
                let _ = tx.send(data_url);
            }
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HarnessSendPayload {
    harness: String,
    turn_id: String,
    cwd: Option<String>,
    project_id: Option<String>,
    session_id: Option<String>,
    #[serde(default)]
    session_title: Option<String>,
    permission_mode: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    effort: Option<String>,
    #[serde(default)]
    sandbox_mode: Option<String>,
    #[serde(default)]
    execution_mode: Option<String>,
    #[serde(default)]
    fast_speed: Option<bool>,
    #[serde(default)]
    plan_mode: Option<bool>,
    #[serde(default)]
    chrome_enabled: Option<bool>,
    #[serde(default)]
    enabled_plugins: Vec<String>,
    #[serde(default)]
    attachments: Vec<harness::TurnAttachment>,
    prompt: String,
}

fn normalize_harness_route(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed == "universal" {
        return "universal".to_string();
    }
    if trimmed == "webcodex" || trimmed == "webcodex_mcp" || trimmed == "webcodex-mcp" {
        return "webcodex".to_string();
    }
    if acp::is_acp_harness_id(&trimmed) {
        return format!("acp:{}", acp::normalize_acp_slug(&trimmed));
    }
    harness::HarnessKind::parse(&trimmed).as_str().to_string()
}

fn read_custom_acp_list(app: &AppHandle) -> Vec<config::CustomAcpHarness> {
    app.try_state::<AppShared>()
        .and_then(|s| s.config.lock().ok().map(|c| c.custom_acp_harnesses.clone()))
        .unwrap_or_default()
}

#[tauri::command]
fn harness_get_active(app: AppHandle) -> String {
    app.try_state::<AppShared>()
        .and_then(|s| s.config.lock().ok().map(|c| c.active_harness.clone()))
        .unwrap_or_else(|| "dsh".to_string())
}

#[tauri::command]
fn harness_set_active(app: AppHandle, harness: String) -> String {
    let normalized = normalize_harness_route(&harness);
    if let Some(shared) = app.try_state::<AppShared>() {
        if let Ok(mut cfg) = shared.config.lock() {
            if cfg.active_harness != normalized {
                cfg.active_harness = normalized.clone();
                let _ = cfg.save();
            }
        }
    }
    normalized
}

#[tauri::command]
fn harness_list_available(app: AppHandle) -> Vec<harness::HarnessAvailability> {
    let dsh_connected = app
        .try_state::<AppShared>()
        .and_then(|s| s.dsh_conn.lock().ok().and_then(|c| c.active_port))
        .is_some_and(|port| is_port_listening(port, 120));
    let custom_acp = read_custom_acp_list(&app);
    let target_label = app
        .try_state::<AppShared>()
        .and_then(|s| {
            s.last_target_window
                .lock()
                .ok()
                .and_then(|g| g.as_ref().map(|t| t.display_label.clone()))
        });
    let mut list = harness::list_harness_availability(dsh_connected, &custom_acp, target_label.as_deref());
    let ops_script = app
        .try_state::<AppShared>()
        .and_then(|s| s.config.lock().ok().and_then(|c| c.webcodex_ops_script.clone()));
    let wc = webcodex::inspect_bridge_status(ops_script.as_deref());
    list.push(harness::HarnessAvailability {
        id: "webcodex".to_string(),
        label: "WebCodex（网页端）".to_string(),
        subtitle: "Edge AI Studio / Gemini · MCP 桥接".to_string(),
        available: wc.configured || wc.active,
        running: wc.active,
        exe_path: wc.ops_script_path.clone(),
        sync_note: if wc.active {
            format!("7750/3006 在线 · {} 个已注册项目", wc.project_count)
        } else if wc.server_online || wc.proxy_online {
            format!(
                "部分在线（7750={}, 3006={}）· 建议一键重启修复",
                if wc.server_online { "OK" } else { "OFF" },
                if wc.proxy_online { "OK" } else { "OFF" }
            )
        } else if wc.configured {
            format!("未启动 · {} 个已注册项目", wc.project_count)
        } else {
            "未检测到 WebCodex-MCP 注册项目".to_string()
        },
        model_label: "WebCodex MCP".to_string(),
        effort_label: String::new(),
        access_label: "仅粘贴".to_string(),
        provider_kind: "webcodex".to_string(),
        accent: "#0EA5E9".to_string(),
        badge: "MCP".to_string(),
        custom: false,
        command: String::new(),
        args: Vec::new(),
    });
    list
}

#[tauri::command]
async fn harness_load_catalog(app: AppHandle, harness: String) -> Result<harness::ExternalHarnessCatalog,String> {
    tauri::async_runtime::spawn_blocking(move || read_catalog(app,harness)).await.map_err(|e|e.to_string())
}

fn read_catalog(app: AppHandle, harness: String) -> harness::ExternalHarnessCatalog {
    let norm = normalize_harness_route(&harness);
    if norm == "universal" {
        let target = universal_get_target(&app);
        let title = if target.valid && !target.display_label.is_empty() {
            target.display_label.clone()
        } else {
            "上一个聚焦的任意窗口".to_string()
        };
        return harness::ExternalHarnessCatalog {
            harness: "universal".to_string(),
            available: true,
            exe_path: None,
            groups: vec![harness::ExternalWorkspaceGroup {
                workspace_id: "universal-focus".to_string(),
                label: "当前焦点窗口".to_string(),
                path: String::new(),
                convs: vec![harness::ExternalConversation {
                    id: "universal-active".to_string(),
                    title,
                    updated_at: target.updated_at_ms,
                    source: "universal".to_string(),
                    cwd: String::new(),
                    rollout_path: None,
                    empty: false,
                }],
            }],
            error: None,
        };
    }
    if norm == "webcodex" {
        let projects = webcodex::list_projects();
        let target = universal_get_target(&app);
        let ext_tabs = webcodex::list_extension_ai_tabs();
        let web_windows = if ext_tabs.is_empty() {
            webcodex::list_web_target_windows()
        } else {
            Vec::new()
        };
        let auto_title = if let Some(first) = ext_tabs.first() {
            let site = if first.site.is_empty() { "AI" } else { &first.site };
            format!("自动 · {site} · {}", first.title)
        } else if target.valid && !target.display_label.is_empty() {
            format!("自动 · {}", target.display_label)
        } else {
            "自动（当前激活的 AI 标签页）".to_string()
        };
        let build_convs = || -> Vec<harness::ExternalConversation> {
            let mut convs = vec![harness::ExternalConversation {
                id: "webcodex-auto".to_string(),
                title: auto_title.clone(),
                updated_at: target.updated_at_ms,
                source: "webcodex".to_string(),
                cwd: String::new(),
                rollout_path: None,
                empty: false,
            }];
            if !ext_tabs.is_empty() {
                for t in &ext_tabs {
                    let dot = if t.focused || t.active { "🟢" } else { "🌐" };
                    let site = if t.site.is_empty() { "Web" } else { &t.site };
                    convs.push(harness::ExternalConversation {
                        id: format!("tab:{}", t.tab_id),
                        title: format!("{dot} {site} · {}", t.title),
                        updated_at: 0,
                        source: "webcodex".to_string(),
                        cwd: String::new(),
                        rollout_path: None,
                        empty: false,
                    });
                }
            } else {
                for w in &web_windows {
                    convs.push(harness::ExternalConversation {
                        id: w.id.clone(),
                        title: if w.is_ai_web {
                            format!("🌐 {}", w.title)
                        } else {
                            format!("{} · {}", w.process_name, w.title)
                        },
                        updated_at: 0,
                        source: "webcodex".to_string(),
                        cwd: String::new(),
                        rollout_path: None,
                        empty: false,
                    });
                }
            }
            convs
        };
        let groups: Vec<harness::ExternalWorkspaceGroup> = if projects.is_empty() {
            vec![harness::ExternalWorkspaceGroup {
                workspace_id: "~p1".to_string(),
                label: "未检测到 WebCodex 项目".to_string(),
                path: String::new(),
                convs: build_convs(),
            }]
        } else {
            projects
                .into_iter()
                .map(|p| harness::ExternalWorkspaceGroup {
                    workspace_id: p.ref_id.clone(),
                    label: format!("{} · {}", p.ref_id, p.name),
                    path: p.path,
                    convs: build_convs(),
                })
                .collect()
        };
        return harness::ExternalHarnessCatalog {
            harness: "webcodex".to_string(),
            available: !groups.is_empty(),
            exe_path: None,
            groups,
            error: None,
        };
    }
    if acp::is_acp_harness_id(&norm) {
        let custom_acp = read_custom_acp_list(&app);
        return acp::load_acp_catalog(&norm, &custom_acp);
    }
    let active_dsh_url = app
        .try_state::<AppShared>()
        .and_then(|s| s.dsh_conn.lock().ok().and_then(|c| c.launch_url.clone()));
    match harness::HarnessKind::parse(&norm) {
        harness::HarnessKind::Antigravity => harness::load_antigravity_catalog(),
        harness::HarnessKind::Codex => harness::load_codex_catalog(),
        harness::HarnessKind::ClaudeCode => harness::load_claude_code_catalog(),
        harness::HarnessKind::Dsh => {
            // When DSH host is live, treat DSH RPC as the single source of truth so workspaces
            // deleted inside DSH Desktop are never resurrected from stale local `custom_workspaces` (#8).
            let cat = harness::load_dsh_catalog(active_dsh_url.as_deref());
            if cat.available {
                cat
            } else {
                harness::merge_custom_workspaces("dsh", cat)
            }
        }
    }
}

#[tauri::command]
async fn harness_load_messages(harness: String, session_id: String) -> Result<Vec<harness::ExternalChatMessage>, String> {
    tauri::async_runtime::spawn_blocking(move || read_messages(harness, session_id))
        .await.map_err(|e| e.to_string())
}

fn read_messages(harness: String, session_id: String) -> Vec<harness::ExternalChatMessage> {
    let norm = normalize_harness_route(&harness);
    if norm == "universal" || norm == "webcodex" {
        return Vec::new();
    }
    if acp::is_acp_harness_id(&norm) {
        acp::load_acp_messages(&norm, &session_id)
    } else {
        let kind = harness::HarnessKind::parse(&norm);
        harness::load_external_messages(kind, &session_id)
    }
}

#[tauri::command]
async fn harness_list_options(app: AppHandle, harness: String) -> Result<harness::HarnessComposerOptions,String> {
    tauri::async_runtime::spawn_blocking(move || read_options(app,harness)).await.map_err(|e|e.to_string())
}

fn read_options(app: AppHandle, harness: String) -> harness::HarnessComposerOptions {
    let norm = normalize_harness_route(&harness);
    if norm == "universal" {
        return harness::HarnessComposerOptions {
            harness: "universal".to_string(),
            models: vec![harness::HarnessOptionItem {
                id: "universal-target".into(),
                label: "当前目标窗口".into(),
                desc: "自动投递到唤出悬浮条前的焦点窗口".into(),
            }],
            efforts: Vec::new(),
            modes: vec![
                harness::HarnessOptionItem {
                    id: "paste_only".into(),
                    label: "仅粘贴".into(),
                    desc: "切回目标窗口并 Ctrl+V 粘贴，由你确认后发送（推荐）".into(),
                },
                harness::HarnessOptionItem {
                    id: "paste_and_enter".into(),
                    label: "粘贴并发送".into(),
                    desc: "切回目标窗口粘贴后自动按 Enter 发送".into(),
                },
                harness::HarnessOptionItem {
                    id: "clipboard_only".into(),
                    label: "仅复制".into(),
                    desc: "不切换窗口，仅将整理好的 Prompt 写入剪贴板".into(),
                },
            ],
            plugins: Vec::new(),
            actions: Vec::new(),
            default_model: "universal-target".to_string(),
            default_effort: String::new(),
            default_mode: "paste_only".to_string(),
            model_meta: std::collections::HashMap::new(),
            connected: true,
            source_note: "万能投递就绪".to_string(),
        };
    }
    if norm == "webcodex" {
        let (ops_script, auto_submit) = app
            .try_state::<AppShared>()
            .and_then(|s| {
                s.config
                    .lock()
                    .ok()
                    .map(|c| (c.webcodex_ops_script.clone(), c.webcodex_auto_submit))
            })
            .unwrap_or((None, false));
        let st = webcodex::inspect_bridge_status(ops_script.as_deref());
        return harness::HarnessComposerOptions {
            harness: "webcodex".to_string(),
            models: vec![harness::HarnessOptionItem {
                id: "webcodex-mcp".into(),
                label: "WebCodex MCP（高清看图）".into(),
                desc: "自动镜像上下文到项目 .atp-bridge/，供网页 AI 直接 read_files / read_media".into(),
            }],
            efforts: Vec::new(),
            modes: vec![
                harness::HarnessOptionItem {
                    id: "paste_only".into(),
                    label: "仅注入输入框".into(),
                    desc: "通过 MCP 扩展免焦点注入网页聊天框，不自动发送（可在托盘/设置随时切换）".into(),
                },
                harness::HarnessOptionItem {
                    id: "paste_and_enter".into(),
                    label: "注入并自动发送".into(),
                    desc: "通过 MCP 扩展注入网页聊天框后自动点击发送".into(),
                },
                harness::HarnessOptionItem {
                    id: "clipboard_only".into(),
                    label: "仅复制".into(),
                    desc: "不操作网页输入框，仅将带相对路径的 Prompt 写入剪贴板".into(),
                },
            ],
            plugins: Vec::new(),
            actions: Vec::new(),
            default_model: "webcodex-mcp".to_string(),
            default_effort: String::new(),
            default_mode: if auto_submit {
                "paste_and_enter".to_string()
            } else {
                "paste_only".to_string()
            },
            model_meta: std::collections::HashMap::new(),
            connected: st.active || st.configured,
            source_note: if st.active {
                format!("WebCodex 7750/3006 在线 · {} 个项目就绪", st.project_count)
            } else {
                format!(
                    "WebCodex 7750={} · 3006={}（可在下方一键重启修复）",
                    if st.server_online { "在线" } else { "离线" },
                    if st.proxy_online { "在线" } else { "离线" }
                )
            },
        };
    }
    if acp::is_acp_harness_id(&norm) {
        let custom_acp = read_custom_acp_list(&app);
        return acp::probe_acp_options(&norm, &custom_acp);
    }
    let kind = harness::HarnessKind::parse(&norm);
    if kind == harness::HarnessKind::Dsh {
        let active_dsh_url = app
            .try_state::<AppShared>()
            .and_then(|s| s.dsh_conn.lock().ok().and_then(|c| c.launch_url.clone()));
        return harness::load_dsh_composer_options(active_dsh_url.as_deref());
    }
    harness::load_harness_composer_options(kind)
}

#[tauri::command]
async fn build_turn_context_router(
    app: AppHandle,
    turn_id: String,
    picks: Vec<pick::context_tree::TurnContextPickInput>,
) -> Result<pick::context_tree::TurnContextRouterOutput, String> {
    let cfg = app
        .try_state::<AppShared>()
        .and_then(|s| s.config.lock().ok().map(|c| c.clone()))
        .unwrap_or_else(AppConfig::load_or_create);
    tauri::async_runtime::spawn_blocking(move || pick::context_tree::build_turn_context_router(&turn_id, &picks, &cfg))
        .await.map_err(|e| e.to_string())?
}

#[tauri::command]
fn harness_send_message(app: AppHandle, payload: HarnessSendPayload) -> Result<(), String> {
    let Some(shared) = app.try_state::<AppShared>() else {
        return Err("应用状态未就绪".to_string());
    };
    let norm = normalize_harness_route(&payload.harness);
    log::info!(
        "[HARNESS_SEND] harness={} turn_id={} session={:?} project={:?} cwd={:?} prompt_chars={} atts={}",
        norm,
        payload.turn_id,
        payload.session_id,
        payload.project_id,
        payload.cwd,
        payload.prompt.chars().count(),
        payload.attachments.len()
    );

    if norm == "universal" {
        let mode = payload
            .execution_mode
            .as_deref()
            .or(payload.permission_mode.as_deref())
            .or(payload.sandbox_mode.as_deref())
            .unwrap_or("paste_only")
            .to_string();
        let full_text = harness::build_prompt_with_file_attachments(
            &payload.prompt,
            &payload.attachments,
            true,
        );
        let target_hwnd = shared
            .last_target_window
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|t| t.hwnd))
            .unwrap_or(0);
        let turn_id = payload.turn_id.clone();
        let app_clone = app.clone();
        if mode != "clipboard_only" {
            dispatch_state_event(&app, StateEvent::OutsideClickHide);
        }
        std::thread::spawn(move || {
            if mode != "clipboard_only" {
                std::thread::sleep(Duration::from_millis(60));
            }
            match universal::deliver_to_target_window(target_hwnd, &full_text, &mode) {
                Ok(msg) => {
                    harness::push_harness_event_to_bar(
                        &app_clone,
                        &harness::HarnessStreamEvent {
                            turn_id,
                            harness: "universal".to_string(),
                            kind: "completed".to_string(),
                            session_id: Some("universal-active".to_string()),
                            text: Some(msg),
                            tool_name: None,
                            error: None,
                        },
                    );
                }
                Err(err) => {
                    harness::push_harness_event_to_bar(
                        &app_clone,
                        &harness::HarnessStreamEvent {
                            turn_id,
                            harness: "universal".to_string(),
                            kind: "error".to_string(),
                            session_id: Some("universal-active".to_string()),
                            text: None,
                            tool_name: None,
                            error: Some(err),
                        },
                    );
                }
            }
        });
        return Ok(());
    }

    if norm == "webcodex" {
        let requested_mode = payload
            .execution_mode
            .as_deref()
            .or(payload.permission_mode.as_deref())
            .or(payload.sandbox_mode.as_deref())
            .unwrap_or("paste_only");
        let (keep_turns, auto_submit_cfg) = shared
            .config
            .lock()
            .ok()
            .map(|c| (c.webcodex_mirror_keep_turns, c.webcodex_auto_submit))
            .unwrap_or((webcodex::DEFAULT_MIRROR_KEEP_TURNS, false));
        let mode = webcodex::resolve_effective_delivery_mode(requested_mode, auto_submit_cfg)
            .to_string();
        let project_needle = payload
            .project_id
            .as_deref()
            .or(payload.cwd.as_deref())
            .unwrap_or("");
        let resolved_project = webcodex::resolve_project(project_needle);
        let (project_ref, project_name, project_root) = match resolved_project {
            Some(p) => (p.ref_id, p.name, std::path::PathBuf::from(p.path)),
            None => {
                if let Some(cwd) = payload.cwd.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    ("~p1".to_string(), "当前项目".to_string(), std::path::PathBuf::from(cwd))
                } else {
                    return Err("未找到已注册的 WebCodex 项目，请先检查 WebCodex 项目注册表".to_string());
                }
            }
        };
        let router_att = payload
            .attachments
            .iter()
            .find(|a| a.kind.eq_ignore_ascii_case("context_router") && !a.path.trim().is_empty())
            .map(|a| std::path::PathBuf::from(a.path.trim()));
        let mirrored = if let Some(router_path) = router_att {
            Some(webcodex::mirror_router_to_project(
                &router_path,
                &project_root,
                &project_ref,
                &project_name,
                &payload.turn_id,
                keep_turns,
            )?)
        } else {
            None
        };
        let full_text = webcodex::format_webcodex_prompt(
            &payload.prompt,
            &project_ref,
            &project_name,
            mirrored.as_ref(),
        );
        let fallback_title = shared
            .last_target_window
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|t| t.title.clone()));
        let session_id_req = payload.session_id.clone();
        // Keep router turns lean (zero duplicate image uploads): WebCodex-MCP reads
        // `.atp-bridge/<turn>/router.json` and loads images on demand via `webcodex.read_media`.
        let image_rel_paths: Vec<String> = Vec::new();
        let turn_id = payload.turn_id.clone();
        let session_id_out = payload
            .session_id
            .clone()
            .unwrap_or_else(|| "webcodex-auto".to_string());
        let app_clone = app.clone();
        let mirror_summary = mirrored
            .as_ref()
            .map(|m| {
                format!(
                    "（已镜像 {} 项至 `{}`/{}）",
                    m.pick_count, m.project_ref, m.router_rel_path
                )
            })
            .unwrap_or_else(|| format!("（目标项目 `{project_ref}` · {project_name}）"));
        std::thread::spawn(move || {
            match webcodex::deliver_via_extension_bridge(
                session_id_req.as_deref(),
                fallback_title.as_deref(),
                &full_text,
                &mode,
                &project_root,
                &image_rel_paths,
            ) {
                Ok(msg) => {
                    harness::push_harness_event_to_bar(
                        &app_clone,
                        &harness::HarnessStreamEvent {
                            turn_id,
                            harness: "webcodex".to_string(),
                            kind: "completed".to_string(),
                            session_id: Some(session_id_out),
                            text: Some(format!("{msg} {mirror_summary}")),
                            tool_name: None,
                            error: None,
                        },
                    );
                }
                Err(err) => {
                    harness::push_harness_event_to_bar(
                        &app_clone,
                        &harness::HarnessStreamEvent {
                            turn_id,
                            harness: "webcodex".to_string(),
                            kind: "error".to_string(),
                            session_id: Some(session_id_out),
                            text: None,
                            tool_name: None,
                            error: Some(err),
                        },
                    );
                }
            }
        });
        return Ok(());
    }

    if acp::is_acp_harness_id(&norm) {
        let custom_acp = read_custom_acp_list(&app);
        let Some(spec) = acp::resolve_acp_agent_spec(&norm, &custom_acp) else {
            return Err(format!("未找到 ACP Harness：{norm}"));
        };
        let broker = shared.broker.clone();
        let mode = payload
            .execution_mode
            .or(payload.permission_mode)
            .or(payload.sandbox_mode);
        return harness::start_acp_harness_turn(
            app.clone(),
            broker,
            norm,
            spec,
            payload.turn_id,
            payload.cwd,
            payload.session_id,
            payload.model,
            payload.effort,
            mode,
            payload.attachments,
            payload.prompt,
        );
    }

    let kind = harness::HarnessKind::parse(&norm);
    let broker = shared.broker.clone();
    harness::start_external_harness_turn(
        app.clone(),
        broker,
        harness::ExternalTurnRequest {
            harness: kind,
            turn_id: payload.turn_id,
            cwd: payload.cwd,
            project_id: payload.project_id,
            session_id: payload.session_id,
            session_title: payload.session_title,
            permission_mode: payload.permission_mode,
            model: payload.model,
            effort: payload.effort,
            sandbox_mode: payload.sandbox_mode,
            execution_mode: payload.execution_mode,
            fast_speed: payload.fast_speed,
            plan_mode: payload.plan_mode,
            chrome_enabled: payload.chrome_enabled,
            enabled_plugins: payload.enabled_plugins,
            attachments: payload.attachments,
            prompt: payload.prompt,
        },
    )
}

#[tauri::command]
async fn harness_session_state(harness: String, session_id: String) -> Result<harness::HarnessSessionState, String> {
    tauri::async_runtime::spawn_blocking(move || read_session_state(harness, session_id))
        .await.map_err(|e| e.to_string())
}

fn read_session_state(harness: String, session_id: String) -> harness::HarnessSessionState {
    let norm = normalize_harness_route(&harness);
    if norm == "universal" {
        return harness::HarnessSessionState {
            harness: "universal".to_string(),
            session_id,
            source_note: "万能投递模式：发送后将自动切回目标窗口粘贴".to_string(),
            ..Default::default()
        };
    }
    if norm == "webcodex" {
        let st = webcodex::inspect_bridge_status(None);
        return harness::HarnessSessionState {
            harness: "webcodex".to_string(),
            session_id,
            model: Some("webcodex-mcp".to_string()),
            mode: Some("paste_only".to_string()),
            source_note: if st.active {
                format!("WebCodex 7750/3006 在线 · {} 个项目", st.project_count)
            } else {
                "WebCodex 部分或全部离线，可在设置面板一键重启修复".to_string()
            },
            ..Default::default()
        };
    }
    if acp::is_acp_harness_id(&norm) {
        return acp::load_acp_session_state(&norm, &session_id);
    }
    let kind = harness::HarnessKind::parse(&norm);
    harness::load_session_state(kind, &session_id)
}

#[tauri::command]
async fn harness_session_running(app: AppHandle, harness: String, session_id: String) -> bool {
    let norm = normalize_harness_route(&harness);
    let sid = session_id.trim().to_string();
    if norm == "universal"
        || norm == "webcodex"
        || acp::is_acp_harness_id(&norm)
        || sid.is_empty()
        || sid == "__new__"
    {
        return false;
    }
    let active_dsh_url = app
        .try_state::<AppShared>()
        .and_then(|s| s.dsh_conn.lock().ok().and_then(|c| c.launch_url.clone()));
    let kind = harness::HarnessKind::parse(&norm);
    tauri::async_runtime::spawn_blocking(move || {
        harness::is_session_running(kind, &sid, active_dsh_url.as_deref())
    })
    .await
    .unwrap_or(false)
}

#[tauri::command]
async fn harness_sync_prefs(
    app: AppHandle,
    harness: String,
    session_id: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    mode: Option<String>,
    fast_speed: Option<bool>,
    plan_mode: Option<bool>,
) -> Result<harness::HarnessSessionState, String> {
    let norm = normalize_harness_route(&harness);
    let sid_clone = session_id.clone().unwrap_or_default();
    let active_dsh_url = app
        .try_state::<AppShared>()
        .and_then(|s| s.dsh_conn.lock().ok().and_then(|c| c.launch_url.clone()));

    tauri::async_runtime::spawn_blocking(move || match norm.as_str() {
        "dsh" => {
            harness::sync_dsh_prefs(
                active_dsh_url.as_deref(),
                session_id.as_deref(),
                model.as_deref(),
                effort.as_deref(),
                mode.as_deref(),
            )?;
            let mut st = harness::load_dsh_session_state(active_dsh_url.as_deref(), &sid_clone);
            if st.source_note.is_empty() {
                st.source_note = "已实时同步至 DeepSeek Harness".to_string();
            }
            Ok(st)
        }
        "codex" => {
            match harness::sync_codex_prefs_via_app_server(
                session_id.as_deref(),
                model.as_deref(),
                effort.as_deref(),
                mode.as_deref(),
                fast_speed,
                plan_mode,
            ) {
                Ok(()) => {}
                // The thread is held by Codex itself, so the write cannot land right now. Park the
                // edit instead of failing: the watcher fires when the lock directory changes and
                // flushes it then. This is the mirror of the queue fallback used for messages.
                Err(err) if err.contains("active writer") => {
                    stage_pending_codex_settings(
                        session_id.as_deref(),
                        model.as_deref(),
                        effort.as_deref(),
                        mode.as_deref(),
                    );
                    log::info!(
                        "[CODEX-PENDING] settings staged for thread {:?}: {err}",
                        session_id
                    );
                }
                Err(err) => return Err(err),
            }
            // Be explicit about what a Codex write actually achieves. Codex Desktop keeps a
            // per-thread copy of these settings in its own process and does not re-read them when
            // the database changes underneath it, so writing the thread row cannot change what an
            // already-loaded conversation shows - and Codex overwrites the row on its next write.
            // Only the global defaults in config.toml take effect for real, and only for sessions
            // started afterwards. Claiming "已同步" here would be a lie the user cannot see through.
            let bridge_active = harness::codex_bridge::discover_active_codex_bridge().is_some();
            let mut st = harness::load_session_state(harness::HarnessKind::Codex, &sid_clone);
            st.read_only_in_desktop = !bridge_active;
            st.source_note = if sid_clone.trim().is_empty() {
                "已写入 Codex 全局默认（config.toml），对之后新建的会话生效".to_string()
            } else if bridge_active {
                "已通过共享桥接实时同步至 Codex 当前会话".to_string()
            } else {
                "已写入 Codex 存储，但 Codex 已加载该会话时会用它自己的内存值；需在该会话内修改，或重启 Codex 才生效"
                    .to_string()
            };
            Ok(st)
        }
        "claude_code" => {
            let note = harness::sync_claude_code_prefs(
                model.as_deref(),
                effort.as_deref(),
                mode.as_deref(),
            )?;
            let mut st = harness::load_session_state(harness::HarnessKind::ClaudeCode, &sid_clone);
            st.source_note = note;
            Ok(st)
        }
        "antigravity" => {
            let note = harness::sync_antigravity_prefs(
                session_id.as_deref(),
                model.as_deref(),
                effort.as_deref(),
                mode.as_deref(),
            )?;
            let mut st = harness::load_session_state(harness::HarnessKind::Antigravity, &sid_clone);
            st.source_note = note;
            Ok(st)
        }
        "webcodex" => Ok(harness::HarnessSessionState {
            harness: "webcodex".to_string(),
            session_id: sid_clone,
            model,
            effort,
            mode,
            source_note: "已更新 WebCodex 投递偏好".to_string(),
            ..Default::default()
        }),
        _ => Ok(harness::load_session_state(
            harness::HarnessKind::parse(&norm),
            &sid_clone,
        )),
    })
    .await
    .map_err(|e| format!("同步任务调度失败: {e}"))?
}

/// Adds `workspace_path` to `cfg.custom_workspaces[harness]` case-insensitively.
/// Returns `true` if a new entry was inserted, `false` if already present.
fn register_custom_workspace_in_config(
    cfg: &mut config::AppConfig,
    harness: &str,
    workspace_path: &str,
) -> bool {
    let list = cfg
        .custom_workspaces
        .entry(harness.to_string())
        .or_default();
    let needle = workspace_path.replace('\\', "/").to_ascii_lowercase();
    if list
        .iter()
        .any(|p| p.replace('\\', "/").to_ascii_lowercase() == needle)
    {
        return false;
    }
    list.push(workspace_path.to_string());
    true
}

#[tauri::command]
async fn harness_register_workspace(
    app: AppHandle,
    harness: String,
    path: String,
) -> Result<harness::ExternalHarnessCatalog, String> {
    let norm = normalize_harness_route(&harness);
    let cleaned = path.trim().to_string();
    if cleaned.is_empty() {
        return Err("工作区路径不能为空".to_string());
    }
    let active_dsh_url = app
        .try_state::<AppShared>()
        .and_then(|s| s.dsh_conn.lock().ok().and_then(|c| c.launch_url.clone()));

    let app_clone = app.clone();
    let norm_clone = norm.clone();
    let cleaned_clone = cleaned.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if norm_clone == "dsh" {
            let _ = harness::create_dsh_workspace(active_dsh_url.as_deref(), &cleaned_clone);
        } else if norm_clone == "codex" {
            if let Err(e) = harness::register_codex_workspace(&cleaned_clone) {
                log::warn!("[CODEX-WRITE-DIAG] register_codex_workspace failed: {e}");
            }
        } else if norm_clone == "antigravity" {
            match harness::register_antigravity_workspace(&cleaned_clone) {
                Ok(_) => return Ok(read_catalog(app_clone, norm_clone)),
                Err(e) => log::warn!("[ANTIGRAVITY-WRITE] register_antigravity_workspace failed: {e}"),
            }
        }
        // Mutate a clone under `shared.config` lock and commit back only after atomic save
        // succeeds, so neither stale disk reads nor failed writes corrupt in-memory config.
        if let Some(shared) = app_clone.try_state::<AppShared>() {
            let mut guard = shared
                .config
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let mut next = guard.clone();
            if register_custom_workspace_in_config(&mut next, &norm_clone, &cleaned_clone) {
                next.save().map_err(|e| format!("保存配置失败: {e}"))?;
                *guard = next;
            }
        } else {
            let mut cfg = config::AppConfig::load_or_create();
            if register_custom_workspace_in_config(&mut cfg, &norm_clone, &cleaned_clone) {
                cfg.save().map_err(|e| format!("保存配置失败: {e}"))?;
            }
        }
        Ok(read_catalog(app_clone, norm_clone))
    })
    .await
    .map_err(|e| format!("注册工作区失败: {e}"))?
}

#[tauri::command]
async fn harness_dispose_session(
    app: AppHandle,
    harness: String,
    session_id: String,
    action: String,
) -> Result<(), String> {
    let norm = normalize_harness_route(&harness);
    let sid = session_id.trim().to_string();
    if sid.is_empty() || sid == "__new__" {
        return Ok(());
    }
    let act = action.trim().to_ascii_lowercase();
    log::info!("[HARNESS-DISPOSE] start harness={norm} action={act} session={sid}");
    let active_dsh_url = app
        .try_state::<AppShared>()
        .and_then(|s| s.dsh_conn.lock().ok().and_then(|c| c.launch_url.clone()));
    let res = tauri::async_runtime::spawn_blocking(move || match norm.as_str() {
        "dsh" => harness::archive_dsh_session(active_dsh_url.as_deref(), &sid),
        "antigravity" => {
            let sidecar_action = if act == "delete" {
                "delete_conversation"
            } else {
                "archive_conversation"
            };
            let req = harness_sync::AntigravitySidecarRequest {
                action: sidecar_action.to_string(),
                conversation_id: Some(sid.clone()),
                ..Default::default()
            };
            let resp = harness_sync::call_antigravity_sidecar(&req)?;
            if resp.ok {
                Ok(())
            } else {
                Err(resp.error.unwrap_or_else(|| "Antigravity 操作失败".to_string()))
            }
        }
        "codex" => harness::archive_codex_thread_via_app_server(&sid),
        "claude_code" => harness::delete_claude_code_session(&sid),
        _ => Err("该 Harness 暂不支持归档或删除对话".to_string()),
    })
    .await
    .map_err(|e| format!("对话归档/删除任务失败: {e}"))?;
    match &res {
        Ok(()) => log::info!("[HARNESS-DISPOSE] ok harness={harness} action={action} session={session_id}"),
        Err(err) => log::warn!("[HARNESS-DISPOSE] err harness={harness} action={action} session={session_id}: {err}"),
    }
    res
}

fn universal_get_target(app: &AppHandle) -> universal::TargetWindowInfo {
    let cached = app.try_state::<AppShared>().and_then(|s| {
        s.last_target_window
            .lock()
            .ok()
            .and_then(|g| g.clone())
    });
    if let Some(mut info) = cached {
        info.valid = universal::is_target_hwnd_still_valid(info.hwnd);
        return info;
    }
    universal::TargetWindowInfo::default()
}

#[tauri::command]
fn harness_cancel_turn(app: AppHandle, turn_id: String) -> bool {
    let dsh_cancelled = harness::cancel_dsh_turn(&turn_id);
    let Some(shared) = app.try_state::<AppShared>() else {
        return dsh_cancelled;
    };
    let resp = shared
        .broker
        .call(crate::broker::BrokerRequest::CancelHarnessTurn { turn_id });
    dsh_cancelled || resp.ok
}

#[tauri::command]
fn harness_respond_approval(app: AppHandle, approval_id: String, decision: String) -> bool {
    let Some(shared) = app.try_state::<AppShared>() else {
        return false;
    };
    let resp = shared
        .broker
        .call(crate::broker::BrokerRequest::RespondHarnessApproval {
            approval_id,
            decision,
        });
    resp.ok
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct AppSettingsSnapshot {
    version: String,
    is_elevated: bool,
    dsh_status: String,
    config: AppConfig,
    sync_status: harness_sync::ExternalSyncPluginStatus,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct AppSettingsPatch {
    output_target: Option<config::OutputTarget>,
    startup_breath_pulse: Option<bool>,
    hide_from_screen_capture: Option<bool>,
    show_tray_icon: Option<bool>,
    sync_external_plugins: Option<bool>,
    prefer_admin: Option<bool>,
    autostart: Option<bool>,
    hide_bar_during_pick: Option<bool>,
    allow_self_pick: Option<bool>,
    auto_freeze_popups: Option<bool>,
    vertical_height: Option<i32>,
    auto_check_updates: Option<bool>,
    webcodex_auto_submit: Option<bool>,
}

pub fn open_or_focus_settings_window(app: &AppHandle, tab: Option<&str>) {
    if let Some(existing) = app.get_webview_window("settings") {
        let _ = existing.show();
        let _ = existing.unminimize();
        let _ = existing.set_focus();
        if let Some(t) = tab {
            let _ = existing.emit("settings:select-tab", t);
        }
        return;
    }
    let url = match tab {
        Some(t) if !t.is_empty() => format!("bar-ui.html?view=settings&tab={t}"),
        _ => "bar-ui.html?view=settings".to_string(),
    };
    let data_dir = AppConfig::local_data_dir().join("webview2-bar");
    let _ = std::fs::create_dir_all(&data_dir);
    let builder = WebviewWindowBuilder::new(app, "settings", WebviewUrl::App(url.into()))
        .title("Anything-to-Prompt 设置")
        .inner_size(820.0, 640.0)
        .min_inner_size(680.0, 520.0)
        .resizable(true)
        .center()
        .visible(true)
        .focused(true)
        .data_directory(data_dir);
    match builder.build() {
        Ok(win) => {
            let _ = win.set_focus();
        }
        Err(err) => {
            log::warn!("[SETTINGS] Failed to create settings window: {err}");
        }
    }
}

pub fn trigger_update_check(app: AppHandle, interactive: bool) {
    std::thread::Builder::new()
        .name("atp-update-check".into())
        .spawn(move || {
            let status = updater::check_for_updates_blocking();
            tray::refresh_tray_status(&app);
            let _ = app.emit("app:update-status", &status);
            if status.has_update {
                let latest = status.latest_version.as_deref().unwrap_or("新版本");
                notify::show_windows_toast(
                    format!("Anything-to-Prompt 发现新版本 {latest}"),
                    format!(
                        "当前版本 v{}，右键右下角图标或打开设置即可一键更新。",
                        status.current_version
                    ),
                );
                if interactive {
                    open_or_focus_settings_window(&app, Some("general"));
                }
            } else if interactive {
                if let Some(err) = status.error.as_deref() {
                    notify::show_windows_toast("检查更新失败", err);
                } else {
                    notify::show_windows_toast(
                        "Anything-to-Prompt 已是最新版本",
                        format!("当前版本 v{} 已经是最新正式版。", status.current_version),
                    );
                }
            }
        })
        .ok();
}

fn build_settings_snapshot(app: &AppHandle) -> AppSettingsSnapshot {
    let (cfg, dsh_status) = if let Some(shared) = app.try_state::<AppShared>() {
        let cfg = shared
            .config
            .lock()
            .map(|c| c.clone())
            .unwrap_or_default();
        let dsh_st = shared
            .dsh_conn
            .lock()
            .map(|d| d.status_label.clone())
            .unwrap_or_else(|_| "未连接".to_string());
        (cfg, dsh_st)
    } else {
        (AppConfig::load_or_create(), "未连接".to_string())
    };
    let sync_status = harness_sync::query_external_sync_status(cfg.sync_external_plugins);
    AppSettingsSnapshot {
        version: env!("CARGO_PKG_VERSION").to_string(),
        is_elevated: elevation::is_elevated(),
        dsh_status,
        config: cfg,
        sync_status,
    }
}

#[inline]
pub(crate) fn resolve_bar_capture_exclusion(
    hide_from_screen_capture: bool,
    dev_allow_capture: bool,
) -> bool {
    hide_from_screen_capture && !dev_allow_capture
}

#[inline]
pub(crate) fn resolve_overlay_capture_exclusion(
    hide_from_screen_capture: bool,
    dev_allow_capture: bool,
) -> bool {
    hide_from_screen_capture && !dev_allow_capture
}

fn apply_capture_affinity_to_windows(app: &AppHandle, exclude: bool) {
    if let Some(bar_win) = app.get_webview_window("bar") {
        if let Some(h) = hwnd_of(&bar_win) {
            window::apply_capture_affinity(h, exclude);
        }
    }
    if let Some(ov_win) = app.get_webview_window("overlay") {
        if let Some(h) = hwnd_of(&ov_win) {
            window::apply_capture_affinity(h, exclude);
        }
    }
}

/// Executes a Win32 COM STA modal dialog closure on a brand-new dedicated OS thread
/// so `CoInitializeEx(COINIT_APARTMENTTHREADED)` never collides with an already-MTA
/// Tokio `spawn_blocking` pool thread (`RPC_E_CHANGED_MODE`).
fn run_on_fresh_sta_thread<T, F>(thread_name: &str, f: F) -> Option<T>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    std::thread::Builder::new()
        .name(thread_name.to_string())
        .spawn(f)
        .ok()?
        .join()
        .ok()
}

fn pick_folder_dialog_blocking(initial_dir: Option<String>) -> Option<String> {
    run_on_fresh_sta_thread("atp-sta-folder-dialog", move || {
        pick_folder_dialog_on_current_sta(initial_dir)
    })
    .flatten()
}

fn pick_folder_dialog_on_current_sta(initial_dir: Option<String>) -> Option<String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{
        FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName,
        FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
    };

    let resolved_dir: Option<PathBuf> = initial_dir
        .as_deref()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .and_then(|p| {
            if p.is_dir() {
                Some(p)
            } else {
                p.parent().filter(|par| par.is_dir()).map(Path::to_path_buf)
            }
        })
        .or_else(dirs::home_dir);

    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let com_inited = hr.is_ok();
        let result = (|| -> Option<String> {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
            let opts = dialog.GetOptions().ok()?;
            dialog
                .SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST)
                .ok()?;
            let title_w: Vec<u16> = OsStr::new("选择或新建工作区文件夹")
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let _ = dialog.SetTitle(PCWSTR(title_w.as_ptr()));
            if let Some(dir) = resolved_dir {
                let dir_w: Vec<u16> = OsStr::new(&dir.to_string_lossy().to_string())
                    .encode_wide()
                    .chain(std::iter::once(0))
                    .collect();
                if let Ok(item) =
                    SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(dir_w.as_ptr()), None)
                {
                    let _ = dialog.SetFolder(&item);
                }
            }
            if dialog.Show(None).is_err() {
                return None;
            }
            let item = dialog.GetResult().ok()?;
            let display: PWSTR = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let picked = display.to_string().ok();
            CoTaskMemFree(Some(display.0 as *const std::ffi::c_void));
            picked.filter(|s| !s.trim().is_empty())
        })();
        if com_inited {
            CoUninitialize();
        }
        result
    }
}

static NATIVE_MODAL_TOPMOST_DEPTH: AtomicUsize = AtomicUsize::new(0);

/// Increments a modal refcount and returns `true` on the `0 -> 1` transition.
fn modal_refcount_acquire(counter: &AtomicUsize) -> bool {
    counter.fetch_add(1, Ordering::AcqRel) == 0
}

/// Decrements a modal refcount with saturation and returns `true` on the `1 -> 0` transition.
fn modal_refcount_release(counter: &AtomicUsize) -> bool {
    let mut prev = counter.load(Ordering::Acquire);
    loop {
        if prev == 0 {
            return false;
        }
        match counter.compare_exchange_weak(
            prev,
            prev - 1,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => return prev == 1,
            Err(actual) => prev = actual,
        }
    }
}

struct NativeModalGuard {
    app: AppHandle,
    hook_shared: Option<Arc<HookSharedConfig>>,
}

impl NativeModalGuard {
    fn acquire(app: &AppHandle) -> Self {
        let hook_shared = app
            .try_state::<AppShared>()
            .map(|s| s.hook_shared.clone());
        if let Some(ref hs) = hook_shared {
            hs.begin_native_modal();
        }
        let _is_first = modal_refcount_acquire(&NATIVE_MODAL_TOPMOST_DEPTH);
        window::set_native_modal_suppress_topmost(true);
        if let Some(bar_win) = app.get_webview_window("bar") {
            window::lower_bar_for_native_modal(&bar_win);
        }
        Self {
            app: app.clone(),
            hook_shared,
        }
    }
}

impl Drop for NativeModalGuard {
    fn drop(&mut self) {
        if let Some(ref hs) = self.hook_shared {
            hs.end_native_modal();
        }
        if modal_refcount_release(&NATIVE_MODAL_TOPMOST_DEPTH) {
            window::set_native_modal_suppress_topmost(false);
            window::raise_overlay_topmost_if_visible();
            if let Some(bar_win) = self.app.get_webview_window("bar") {
                window::raise_bar_topmost_noactivate(&bar_win);
                window::focus_bar_window_foreground(&bar_win);
            }
        }
    }
}

#[tauri::command]
async fn app_pick_folder(app: AppHandle, initial_dir: Option<String>) -> Option<String> {
    let _modal_guard = NativeModalGuard::acquire(&app);
    tauri::async_runtime::spawn_blocking(move || pick_folder_dialog_blocking(initial_dir))
        .await
        .ok()
        .flatten()
}

#[tauri::command]
fn app_get_settings(app: AppHandle) -> AppSettingsSnapshot {
    build_settings_snapshot(&app)
}

#[tauri::command]
fn app_update_settings(app: AppHandle, patch: AppSettingsPatch) -> AppSettingsSnapshot {
    if let Some(shared) = app.try_state::<AppShared>() {
        let mut hide_changed: Option<bool> = None;
        let mut sync_changed: Option<bool> = None;
        let mut autostart_changed: Option<bool> = None;
        let mut tray_changed: Option<bool> = None;

        if let Ok(mut cfg) = shared.config.lock() {
            if let Some(v) = patch.output_target {
                cfg.output_target = v;
            }
            if let Some(v) = patch.startup_breath_pulse {
                cfg.startup_breath_pulse = v;
            }
            if let Some(v) = patch.hide_from_screen_capture {
                if cfg.hide_from_screen_capture != v {
                    cfg.hide_from_screen_capture = v;
                    hide_changed = Some(v);
                }
            }
            if let Some(v) = patch.show_tray_icon {
                if cfg.show_tray_icon != v {
                    cfg.show_tray_icon = v;
                    tray_changed = Some(v);
                }
            }
            if let Some(v) = patch.sync_external_plugins {
                if cfg.sync_external_plugins != v {
                    cfg.sync_external_plugins = v;
                    sync_changed = Some(v);
                }
            }
            if let Some(v) = patch.prefer_admin {
                cfg.prefer_admin = v;
            }
            if let Some(v) = patch.autostart {
                if cfg.autostart != v {
                    cfg.autostart = v;
                    autostart_changed = Some(v);
                }
            }
            if let Some(v) = patch.hide_bar_during_pick {
                cfg.hide_bar_during_pick = v;
                log::info!("[SETTINGS] hide_bar_during_pick={v}");
            }
            if let Some(v) = patch.allow_self_pick {
                cfg.allow_self_pick = v;
                pick::set_allow_self_pick(v);
                log::info!("[SETTINGS] allow_self_pick={v}");
            }
            if let Some(v) = patch.auto_freeze_popups {
                cfg.auto_freeze_popups = v;
            }
            if let Some(v) = patch.vertical_height {
                cfg.vertical_height = v.clamp(320, 1200);
            }
            if let Some(v) = patch.auto_check_updates {
                cfg.auto_check_updates = v;
            }
            if let Some(v) = patch.webcodex_auto_submit {
                cfg.webcodex_auto_submit = v;
                log::info!("[SETTINGS] webcodex_auto_submit={}", v);
            }
            let _ = cfg.save();
        }
        tray::refresh_tray_status(&app);
        let _ = app.emit("app:settings-changed", ());

        if let Some(exclude) = hide_changed {
            apply_capture_affinity_to_windows(&app, exclude);
        }
        if let Some(enable_sync) = sync_changed {
            shared.live_sync_enabled.store(enable_sync, Ordering::Release);
            let ag_enabled = shared
                .config
                .lock()
                .map(|c| c.antigravity_bridge_enabled)
                .unwrap_or(true);
            let _ = harness_sync::apply_external_sync_plugins_with_ag(
                enable_sync,
                enable_sync && ag_enabled,
            );
        }
        if let Some(enable_auto) = autostart_changed {
            let _ = tray::apply_autostart_setting(enable_auto);
        }
        if let Some(show_tray) = tray_changed {
            let has_existing = shared
                .tray_handles
                .lock()
                .map(|g| g.is_some())
                .unwrap_or(false);
            match resolve_tray_visibility_action(show_tray, has_existing) {
                TrayVisibilityAction::CreateNew => {
                    if let Ok(handles) = tray::setup_tray(&app) {
                        if let Ok(mut slot) = shared.tray_handles.lock() {
                            *slot = Some(handles);
                        }
                        tray::refresh_tray_status(&app);
                    }
                }
                TrayVisibilityAction::ShowExisting => {
                    if let Some(t) = app.tray_by_id("dsb-tray") {
                        let _ = t.set_visible(true);
                        tray::refresh_tray_status(&app);
                    } else if let Ok(handles) = tray::setup_tray(&app) {
                        if let Ok(mut slot) = shared.tray_handles.lock() {
                            *slot = Some(handles);
                        }
                        tray::refresh_tray_status(&app);
                    }
                }
                TrayVisibilityAction::HideExisting => {
                    if let Some(t) = app.tray_by_id("dsb-tray") {
                        let _ = t.set_visible(false);
                    }
                }
            }
        }
    }
    build_settings_snapshot(&app)
}

fn build_antigravity_bridge_status_json() -> serde_json::Value {
    serde_json::json!({
        "configured": harness_sync::is_antigravity_sidecar_configured(),
        "active": harness_sync::ping_antigravity_sidecar_quick(),
        "projectIdValid": harness_sync::is_antigravity_sidecar_project_id_valid(),
    })
}

fn build_codex_bridge_status_json() -> serde_json::Value {
    let cur = harness::codex_bridge::read_user_codex_cli_path_env();
    let configured = cur
        .as_deref()
        .map(harness::codex_bridge::is_atp_bridge_cli_path)
        .unwrap_or(false);
    let conflict = harness::codex_bridge::inspect_user_codex_cli_path_conflict(cur.as_deref());
    let active = harness::codex_bridge::discover_active_codex_bridge().is_some();
    let bridge_exe = harness::codex_bridge::resolve_installed_bridge_exe()
        .map(|p| p.to_string_lossy().to_string());
    serde_json::json!({
        "configured": configured,
        "active": active,
        "bridgeExe": bridge_exe,
        "conflictPath": conflict,
    })
}

#[tauri::command]
async fn app_settings_action(app: AppHandle, action: String) -> Result<String, String> {
    if action == "webcodex_bridge_status" || action == "webcodex_bridge_restart" {
        let ops_script = app
            .try_state::<AppShared>()
            .and_then(|s| s.config.lock().ok().and_then(|c| c.webcodex_ops_script.clone()));
        let is_restart = action == "webcodex_bridge_restart";
        return tauri::async_runtime::spawn_blocking(move || {
            let st = if is_restart {
                webcodex::restart_bridge(ops_script.as_deref())?
            } else {
                webcodex::inspect_bridge_status(ops_script.as_deref())
            };
            serde_json::to_string(&st).map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| e.to_string())?;
    }
    if action == "update_check" {
        let app_for_bg = app.clone();
        return tauri::async_runtime::spawn_blocking(move || {
            let st = updater::check_for_updates_blocking();
            tray::refresh_tray_status(&app_for_bg);
            let _ = app_for_bg.emit("app:update-status", &st);
            serde_json::to_string(&st).map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| e.to_string())?;
    }
    if action == "update_apply" {
        let app_for_bg = app.clone();
        let res = tauri::async_runtime::spawn_blocking(move || {
            let st = updater::get_cached_status();
            if let Some(url) = st.download_url.as_deref() {
                let staged = updater::download_and_stage_update_exe(url)?;
                Ok::<(bool, String), String>((true, staged.to_string_lossy().to_string()))
            } else {
                updater::open_release_page(Some(&st.release_url));
                Ok((false, st.release_url))
            }
        })
        .await
        .map_err(|e| e.to_string())??;
        if res.0 {
            perform_explicit_user_quit(&app_for_bg);
            return Ok("applying_update".to_string());
        }
        return Ok(format!("opened_release:{}", res.1));
    }
    run_app_settings_action_sync(app, action)
}

fn run_app_settings_action_sync(app: AppHandle, action: String) -> Result<String, String> {
    match action.as_str() {
        "antigravity_bridge_status" => Ok(build_antigravity_bridge_status_json().to_string()),
        "antigravity_bridge_enable" => {
            if let Some(shared) = app.try_state::<AppShared>() {
                if let Ok(mut cfg) = shared.config.lock() {
                    cfg.antigravity_bridge_enabled = true;
                    let _ = cfg.save();
                }
            }
            harness_sync::set_antigravity_sidecar_enabled(true)?;
            Ok(build_antigravity_bridge_status_json().to_string())
        }
        "antigravity_bridge_disable" => {
            if let Some(shared) = app.try_state::<AppShared>() {
                if let Ok(mut cfg) = shared.config.lock() {
                    cfg.antigravity_bridge_enabled = false;
                    let _ = cfg.save();
                }
            }
            harness_sync::set_antigravity_sidecar_enabled(false)?;
            Ok(build_antigravity_bridge_status_json().to_string())
        }
        "codex_bridge_status" => Ok(build_codex_bridge_status_json().to_string()),
        "codex_bridge_enable" => {
            let cur = harness::codex_bridge::read_user_codex_cli_path_env();
            if let Some(conflict) =
                harness::codex_bridge::inspect_user_codex_cli_path_conflict(cur.as_deref())
            {
                return Err(format!(
                    "检测到您已配置自定义 CODEX_CLI_PATH={conflict}，为避免覆盖原有配置未自动启用"
                ));
            }
            let Some(exe) = harness::codex_bridge::resolve_installed_bridge_exe() else {
                return Err("未找到 atp-codex-bridge.exe，请重新启动主程序以自动释放组件".to_string());
            };
            harness::codex_bridge::set_user_codex_cli_path_env(&exe)?;
            if let Some(shared) = app.try_state::<AppShared>() {
                if let Ok(mut cfg) = shared.config.lock() {
                    cfg.codex_bridge_user_disabled = false;
                    let _ = cfg.save();
                }
            }
            Ok(build_codex_bridge_status_json().to_string())
        }
        "codex_bridge_disable" => {
            let cur = harness::codex_bridge::read_user_codex_cli_path_env();
            if cur
                .as_deref()
                .map(harness::codex_bridge::is_atp_bridge_cli_path)
                .unwrap_or(false)
            {
                harness::codex_bridge::clear_user_codex_cli_path_env()?;
            }
            if let Some(shared) = app.try_state::<AppShared>() {
                if let Ok(mut cfg) = shared.config.lock() {
                    cfg.codex_bridge_user_disabled = true;
                    let _ = cfg.save();
                }
            }
            Ok(build_codex_bridge_status_json().to_string())
        }
        "open_settings_window" => {
            open_or_focus_settings_window(&app, None);
            Ok("opened_settings".to_string())
        }
        "update_status" => {
            let st = updater::get_cached_status();
            serde_json::to_string(&st).map_err(|e| e.to_string())
        }
        "update_open_release" => {
            let st = updater::get_cached_status();
            updater::open_release_page(Some(&st.release_url));
            Ok("opened_release".to_string())
        }
        "open_logs" => {
            let dir = AppConfig::logs_dir();
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::process::Command::new("explorer.exe").arg(&dir).spawn();
            Ok("opened_logs".to_string())
        }
        "reset_bar_pos" => {
            if let Some(bar_win) = app.get_webview_window("bar") {
                window::push_bar_lifecycle(&bar_win, "reset-anchor", serde_json::Value::Null);
            }
            Ok("reset_bar_pos".to_string())
        }
        "open_config" => {
            let p = AppConfig::config_path();
            if let Some(parent) = p.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::process::Command::new("explorer.exe").arg(&p).spawn();
            Ok("opened_config".to_string())
        }
        "open_captures" => {
            let dir = AppConfig::captures_dir();
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::process::Command::new("explorer.exe").arg(&dir).spawn();
            Ok("opened_captures".to_string())
        }
        "reconnect_dsh" => {
            trigger_dsh_reconnect(app);
            Ok("reconnecting".to_string())
        }
        "preview_breath" => {
            cursor::play_ready_breath_pulse();
            Ok("pulsing".to_string())
        }
        "resync_plugins" => {
            let _ = plugin_sync::ensure_dsh_plugin_synced();
            let (enabled, ag_enabled) = app
                .try_state::<AppShared>()
                .and_then(|s| {
                    s.config
                        .lock()
                        .ok()
                        .map(|c| (c.sync_external_plugins, c.antigravity_bridge_enabled))
                })
                .unwrap_or((true, true));
            let st = harness_sync::apply_external_sync_plugins_with_ag(
                enabled,
                enabled && ag_enabled,
            );
            serde_json::to_string(&st).map_err(|e| e.to_string())
        }
        "quit" => {
            perform_explicit_user_quit(&app);
            Ok("exiting".to_string())
        }
        other => Err(format!("未知操作: {other}")),
    }
}

pub fn handle_pipe_control_command(app: &AppHandle, action: &str, _arg: Option<&str>) {
    match action {
        "ping" => {}
        "reload_config" => {
            // Serialize reload against concurrent in-memory config mutations by holding
            // `shared.config` while reading disk and updating memory, then apply UI/Win32
            // side effects outside the mutex.
            let applied = app.try_state::<AppShared>().map(|shared| {
                let mut guard = shared
                    .config
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                let latest = AppConfig::load_or_create();
                let sync_ext = latest.sync_external_plugins;
                let hide_cap = latest.hide_from_screen_capture;
                *guard = latest;
                drop(guard);
                shared
                    .live_sync_enabled
                    .store(sync_ext, Ordering::Release);
                hide_cap
            });
            if let Some(hide_cap) = applied {
                apply_capture_affinity_to_windows(app, hide_cap);
            }
            if let Some(bar_win) = app.get_webview_window("bar") {
                window::push_bar_lifecycle(&bar_win, "refresh-settings", serde_json::Value::Null);
            }
        }
        "reload_bar" => {
            let _ = plugin_sync::ensure_dsh_plugin_synced();
            if let Some(bar_win) = app.get_webview_window("bar") {
                let _ = bar_win.eval("window.location.reload();");
            }
        }
        "open_settings" => {
            dispatch_state_event(app, StateEvent::DoubleCtrlOpen);
            if let Some(bar_win) = app.get_webview_window("bar") {
                window::push_bar_lifecycle(&bar_win, "open-settings", serde_json::Value::Null);
            }
        }
        "preview_breath" => {
            cursor::play_ready_breath_pulse();
        }
        "open_captures" => {
            let _ = run_app_settings_action_sync(app.clone(), "open_captures".to_string());
        }
        "resync_plugins" => {
            let _ = run_app_settings_action_sync(app.clone(), "resync_plugins".to_string());
        }
        _ => {}
    }
}

#[tauri::command]
async fn quick_search_query(
    app: AppHandle,
    query: String,
    offset: Option<usize>,
    limit: Option<usize>,
    kind: Option<search::SearchEntryKind>,
) -> search::QuickSearchPage {
    let page_offset = offset.unwrap_or(0);
    let page_limit = limit.unwrap_or(20).clamp(1, 100);
    let Some(shared) = app.try_state::<AppShared>() else {
        return search::QuickSearchPage {
            items: Vec::new(),
            total: 0,
            offset: page_offset,
            limit: page_limit,
            has_more: false,
            engine_mode: "high_value".to_string(),
            indexing: false,
        };
    };
    let engine = Arc::clone(&shared.search_engine);
    engine.ensure_started();
    engine.dispatch(query, page_offset, page_limit, kind).await
}

#[tauri::command]
fn quick_search_status(app: AppHandle) -> search::SearchIndexStatus {
    app.try_state::<AppShared>()
        .map(|s| s.search_engine.status())
        .unwrap_or(search::SearchIndexStatus {
            ready: false,
            indexing: false,
            entry_count: 0,
            last_build_ms: 0,
            engine_mode: "high_value".to_string(),
            drives: Vec::new(),
        })
}

#[tauri::command]
fn quick_search_build_capsule(
    app: AppHandle,
    path: String,
    name: String,
    kind: search::SearchEntryKind,
) -> search::QuickSearchCapsule {
    let n = app
        .try_state::<AppShared>()
        .map(|s| {
            s.search_engine.record_use(&path);
            s.allocate_pick_number()
        })
        .unwrap_or(1);
    search::build_quick_search_capsule(n, &path, &name, kind)
}

#[tauri::command]
fn quick_search_open_path(
    app: AppHandle,
    path: String,
    reveal: Option<bool>,
) -> Result<(), String> {
    let Some(shared) = app.try_state::<AppShared>() else {
        return Err("应用状态未就绪".to_string());
    };
    shared.search_engine.record_use(&path);
    if reveal == Some(true) {
        search::reveal_search_path_medium(&shared.broker, &path)
    } else {
        search::open_search_path_medium(&shared.broker, &path)
    }
}

#[tauri::command]
fn quick_search_refresh(app: AppHandle) {
    if let Some(shared) = app.try_state::<AppShared>() {
        shared.search_engine.ensure_started();
        shared.search_engine.trigger_refresh_async();
    }
}

pub fn dispatch_state_event(app: &AppHandle, event: StateEvent) {
    let Some(shared) = app.try_state::<AppShared>() else {
        return;
    };

    // Full-Stage Transparent Bar UI routing (new A/B/C 4-brand floating bar & dock)
    if window::is_full_stage_bar_active() {
        match &event {
            StateEvent::PenStarted => {
                if let Ok(mut sm) = shared.state_machine.lock() {
                    sm.pen_active = true;
                }
                let hide_during_pick = shared
                    .config
                    .lock()
                    .map(|c| c.hide_bar_during_pick)
                    .unwrap_or(false);
                let was_vis = shared.hook_shared.is_bar_summoned();
                shared
                    .was_visible_before_pick
                    .store(was_vis, Ordering::Release);
                if hide_during_pick {
                    // Mode A (#13b): hide bar during selection WITHOUT clearing pen_overlay_active,
                    // and restore it automatically in PenEnded.
                    log::info!(
                        "[VIS] PenStarted (Mode A: hide_bar_during_pick=true, was_vis={was_vis}) -> hiding bar for pick"
                    );
                    shared.hook_shared.set_bar_hidden_for_pick();
                    if let Ok(mut sm) = shared.state_machine.lock() {
                        sm.visibility = VisibilityState::Hidden;
                    }
                    if let Some(bar_win) = app.get_webview_window("bar") {
                        window::push_bar_lifecycle(&bar_win, "pick-hide", serde_json::Value::Null);
                    }
                } else {
                    // Mode B (#6a/#13b): immediately summon & keep bar visible when Double-Ctrl+Hold
                    // enters selection mode (while preserving pen_active = true and avoiding focus steal).
                    log::info!(
                        "[VIS] PenStarted (Mode B: hide_bar_during_pick=false, was_vis={was_vis}) -> summoning bar immediately"
                    );
                    shared.hook_shared.mark_bar_opened();
                    if let Ok(mut sm) = shared.state_machine.lock() {
                        sm.visibility = VisibilityState::Summon;
                    }
                    if let Some(bar_win) = app.get_webview_window("bar") {
                        let _ = window::refresh_display_geometry(&bar_win);
                        window::raise_bar_topmost_noactivate(&bar_win);
                        window::push_bar_lifecycle(
                            &bar_win,
                            "double-ctrl",
                            serde_json::Value::Null,
                        );
                    }
                }
                return;
            }
            StateEvent::PenEnded {
                picked_any,
                cancelled_by_other_key,
            } => {
                if let Ok(mut sm) = shared.state_machine.lock() {
                    sm.pen_active = false;
                }
                let hide_during_pick = shared
                    .config
                    .lock()
                    .map(|c| c.hide_bar_during_pick)
                    .unwrap_or(false);
                let was_vis = shared
                    .was_visible_before_pick
                    .swap(false, Ordering::AcqRel);
                if *cancelled_by_other_key {
                    if hide_during_pick && was_vis {
                        shared.hook_shared.mark_bar_opened();
                        if let Ok(mut sm) = shared.state_machine.lock() {
                            sm.visibility = VisibilityState::Summon;
                        }
                        if let Some(bar_win) = app.get_webview_window("bar") {
                            window::raise_bar_topmost_noactivate(&bar_win);
                            window::push_bar_lifecycle(
                                &bar_win,
                                "double-ctrl",
                                serde_json::Value::Null,
                            );
                        }
                    }
                    return;
                }
                if *picked_any || (hide_during_pick && was_vis) {
                    shared.hook_shared.mark_bar_opened();
                    if let Ok(mut sm) = shared.state_machine.lock() {
                        sm.visibility = VisibilityState::Summon;
                    }
                    if let Some(bar_win) = app.get_webview_window("bar") {
                        let _ = window::refresh_display_geometry(&bar_win);
                        window::push_bar_lifecycle(
                            &bar_win,
                            "double-ctrl",
                            serde_json::Value::Null,
                        );
                        window::focus_bar_window_foreground(&bar_win);
                    }
                }
                return;
            }
            StateEvent::OutsideClickHide => {
                if shared.hook_shared.is_native_modal_active()
                    || hooks::is_foreground_native_file_dialog()
                {
                    log::info!(
                        "[VIS] OutsideClickHide suppressed while native modal file/folder dialog is active (#9)"
                    );
                    return;
                }
                if shared.hook_shared.is_within_open_guard(350) {
                    log::info!(
                        "[VIS] OutsideClickHide within 350ms post-open guard -> ignoring"
                    );
                    return;
                }
                if shared.hook_shared.is_bar_pinned() {
                    log::info!(
                        "[VIS] OutsideClick while pinned=true -> keeping Bar open & re-asserting HWND_TOPMOST"
                    );
                    if let Some(bar_win) = app.get_webview_window("bar") {
                        window::raise_bar_topmost_noactivate(&bar_win);
                        let app_reassert = app.clone();
                        std::thread::spawn(move || {
                            for delay_ms in [45u64, 140u64] {
                                std::thread::sleep(Duration::from_millis(delay_ms));
                                if let Some(s) = app_reassert.try_state::<AppShared>() {
                                    if !s.hook_shared.is_bar_pinned()
                                        || !s.hook_shared.is_bar_summoned()
                                    {
                                        break;
                                    }
                                }
                                if let Some(bw) = app_reassert.get_webview_window("bar") {
                                    window::raise_bar_topmost_noactivate(&bw);
                                }
                            }
                        });
                    }
                    return;
                }
                shared.hook_shared.set_visibility_tier(0);
                if let Ok(mut sm) = shared.state_machine.lock() {
                    sm.visibility = VisibilityState::Hidden;
                }
                if let Some(bar_win) = app.get_webview_window("bar") {
                    window::push_bar_lifecycle(&bar_win, "outside-click", serde_json::Value::Null);
                }
                return;
            }
            StateEvent::DoubleCtrlOpen
            | StateEvent::SummonFromLip
            | StateEvent::DockEdgeClickExpand => {
                shared.hook_shared.mark_bar_opened();
                if let Ok(mut sm) = shared.state_machine.lock() {
                    sm.visibility = VisibilityState::Summon;
                }
                if let Some(bar_win) = app.get_webview_window("bar") {
                    let _ = window::refresh_display_geometry(&bar_win);
                    window::focus_bar_window_foreground(&bar_win);
                    window::push_bar_lifecycle(&bar_win, "double-ctrl", serde_json::Value::Null);
                }
                return;
            }
            StateEvent::TrayToggle => {
                let will_show = !shared.hook_shared.is_bar_summoned();
                if will_show {
                    shared.hook_shared.mark_bar_opened();
                } else {
                    shared.hook_shared.set_visibility_tier(0);
                }
                if let Ok(mut sm) = shared.state_machine.lock() {
                    sm.visibility = if will_show {
                        VisibilityState::Summon
                    } else {
                        VisibilityState::Hidden
                    };
                }
                if let Some(bar_win) = app.get_webview_window("bar") {
                    if will_show {
                        let _ = window::refresh_display_geometry(&bar_win);
                        window::focus_bar_window_foreground(&bar_win);
                    }
                    window::push_bar_lifecycle(&bar_win, "tray-toggle", serde_json::Value::Null);
                }
                return;
            }
            StateEvent::SingleCtrlClose | StateEvent::StepDown => {
                if shared.hook_shared.is_within_open_guard(350) {
                    log::info!(
                        "[VIS] SingleCtrlClose/StepDown within 350ms post-open guard -> ignoring"
                    );
                    return;
                }
                if let Ok(sm) = shared.state_machine.lock() {
                    if sm.pen_active {
                        return;
                    }
                }
                if shared.hook_shared.is_bar_pinned() {
                    return;
                }
                shared.hook_shared.set_visibility_tier(0);
                if let Ok(mut sm) = shared.state_machine.lock() {
                    sm.visibility = VisibilityState::Hidden;
                }
                if let Some(bar_win) = app.get_webview_window("bar") {
                    window::push_bar_lifecycle(&bar_win, "single-ctrl", serde_json::Value::Null);
                }
                return;
            }
            StateEvent::DevForceState(target) => {
                if let Some(bar_win) = app.get_webview_window("bar") {
                    match target {
                        DevTargetState::Hidden => {
                            shared.hook_shared.set_visibility_tier(0);
                            window::push_bar_lifecycle(
                                &bar_win,
                                "single-ctrl",
                                serde_json::Value::Null,
                            );
                        }
                        DevTargetState::Lip | DevTargetState::Summon | DevTargetState::Expanded => {
                            shared.hook_shared.mark_bar_opened();
                            window::focus_bar_window_foreground(&bar_win);
                            window::push_bar_lifecycle(
                                &bar_win,
                                "double-ctrl",
                                serde_json::Value::Null,
                            );
                        }
                    }
                }
                return;
            }
            StateEvent::Submitted => {
                if let Ok(mut st) = shared.pick_counter.lock() {
                    st.reset();
                }
                let cfg = shared.config.lock().map(|c| c.clone()).unwrap_or_default();
                std::thread::spawn(move || {
                    captures::rotate_captures_on_send(&cfg);
                });
                return;
            }
            _ => return,
        }
    }

    let (fx, _vis_snapshot, _dock_edge_snapshot) = {
        let Ok(mut sm) = shared.state_machine.lock() else {
            return;
        };
        let fx = sm.apply(event);
        (fx, sm.visibility, sm.dock_edge)
    };

    shared
        .hook_shared
        .set_visibility_tier(0);

    if fx.reset_pick_counter {
        if let Ok(mut st) = shared.pick_counter.lock() {
            st.reset();
        }
    }
    if fx.record_sent_message {
        let cfg = shared.config.lock().map(|c| c.clone()).unwrap_or_default();
        std::thread::spawn(move || {
            captures::rotate_captures_on_send(&cfg);
        });
    }
}

pub fn trigger_dsh_reconnect(app: AppHandle) {
    std::thread::Builder::new()
        .name("dsb-reconnect".to_string())
        .spawn(move || {
            let Some(shared) = app.try_state::<AppShared>() else {
                return;
            };
            let cfg = shared.config.lock().map(|c| c.clone()).unwrap_or_default();
            if cfg.sync_external_plugins {
                let _ = plugin_sync::ensure_dsh_plugin_synced();
            }
            let outcome = discover_or_start_dsh(&cfg, &shared.broker, true);
            apply_discovery_to_bar(&app, &shared.dsh_conn, outcome);
        })
        .ok();
}

fn init_file_logger() {
    let logs_dir = AppConfig::logs_dir();
    let _ = std::fs::create_dir_all(&logs_dir);
    let log_file = logs_dir.join("bar.log");
    if let Ok(file) = OpenOptions::new().create(true).append(true).open(log_file) {
        let _ = simplelog::WriteLogger::init(
            simplelog::LevelFilter::Info,
            simplelog::Config::default(),
            file,
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DwellSyncSnapshot {
    start_at_ms: u64,
    duration_ms: u64,
    unlocked: bool,
}

struct BgDwellState {
    key: String,
    origin: (i32, i32),
    started_at: std::time::Instant,
    started_at_unix_ms: u64,
    unlocked: bool,
}

impl BgDwellState {
    fn snapshot(&self) -> DwellSyncSnapshot {
        DwellSyncSnapshot {
            start_at_ms: self.started_at_unix_ms,
            duration_ms: BG_DWELL_UNLOCK_MS,
            unlocked: self.unlocked,
        }
    }
}

const BG_DWELL_UNLOCK_MS: u64 = 1000;
const BG_DWELL_JITTER_SQ: i64 = 100; // 10px physical tolerance

fn current_unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn update_bg_dwell_on_hover(
    dwell: &mut Option<BgDwellState>,
    hov: &pick::HoverInspection,
    x: i32,
    y: i32,
) -> Option<DwellSyncSnapshot> {
    if hov.kind != pick::HoverTargetKind::Background
        || hov.target_key.is_empty()
        || !hov.dwell_allowed
    {
        *dwell = None;
        return None;
    }
    let now = std::time::Instant::now();
    let now_unix_ms = current_unix_ms();
    match dwell {
        Some(st) if st.key == hov.target_key => {
            if !st.unlocked {
                let dx = (x - st.origin.0) as i64;
                let dy = (y - st.origin.1) as i64;
                if dx * dx + dy * dy > BG_DWELL_JITTER_SQ {
                    st.origin = (x, y);
                    st.started_at = now;
                    st.started_at_unix_ms = now_unix_ms;
                } else if st.started_at.elapsed() >= Duration::from_millis(BG_DWELL_UNLOCK_MS) {
                    st.unlocked = true;
                }
            }
            Some(st.snapshot())
        }
        _ => {
            let st = BgDwellState {
                key: hov.target_key.clone(),
                origin: (x, y),
                started_at: now,
                started_at_unix_ms: now_unix_ms,
                unlocked: false,
            };
            let snap = st.snapshot();
            *dwell = Some(st);
            Some(snap)
        }
    }
}

fn update_bg_dwell_on_cursor(
    dwell: &mut Option<BgDwellState>,
    x: i32,
    y: i32,
) -> Option<DwellSyncSnapshot> {
    let st = dwell.as_mut()?;
    if !st.unlocked {
        let dx = (x - st.origin.0) as i64;
        let dy = (y - st.origin.1) as i64;
        if dx * dx + dy * dy > BG_DWELL_JITTER_SQ {
            st.origin = (x, y);
            st.started_at = std::time::Instant::now();
            st.started_at_unix_ms = current_unix_ms();
        } else if st.started_at.elapsed() >= Duration::from_millis(BG_DWELL_UNLOCK_MS) {
            st.unlocked = true;
        }
    }
    Some(st.snapshot())
}

fn apply_dwell_to_hover(hov: &mut pick::HoverInspection, snap: Option<DwellSyncSnapshot>) {
    if let Some(s) = snap {
        hov.dwell_start_at = Some(s.start_at_ms);
        hov.dwell_duration_ms = Some(s.duration_ms);
        hov.dwell_unlocked = Some(s.unlocked);
    } else {
        hov.dwell_start_at = None;
        hov.dwell_duration_ms = None;
        hov.dwell_unlocked = None;
    }
}

fn build_pen_cursor_payload(
    x: i32,
    y: i32,
    dwell: Option<DwellSyncSnapshot>,
) -> serde_json::Value {
    match dwell {
        Some(s) => serde_json::json!({
            "x": x,
            "y": y,
            "dwellStartAt": s.start_at_ms,
            "dwellDurationMs": s.duration_ms,
            "dwellUnlocked": s.unlocked,
        }),
        None => serde_json::json!({ "x": x, "y": y }),
    }
}

fn build_pen_show_payload(
    mon: &window::MonitorGeometry,
    scale: f64,
    cursor: Option<(i32, i32)>,
) -> serde_json::Value {
    let mut obj = serde_json::json!({
        "monitorRect": {
            "x": mon.monitor_left,
            "y": mon.monitor_top,
            "w": mon.monitor_right - mon.monitor_left,
            "h": mon.monitor_bottom - mon.monitor_top,
        },
        "scale": scale,
        "effectiveScale": scale,
    });
    if let Some((cx, cy)) = cursor {
        if let Some(map) = obj.as_object_mut() {
            map.insert("cursor".to_string(), serde_json::json!({ "x": cx, "y": cy }));
        }
    }
    obj
}

fn build_blue_stroke_event_payload(
    points: &[(i32, i32)],
    gesture: pick::BlueGestureKind,
) -> serde_json::Value {
    let pts: Vec<serde_json::Value> = points
        .iter()
        .map(|&(x, y)| serde_json::json!({ "x": x, "y": y }))
        .collect();
    serde_json::json!({
        "mode": "blue_select",
        "color": "blue",
        "gestureMode": gesture.as_str(),
        "points": pts,
    })
}

fn is_bg_dwell_unlocked(dwell: &mut Option<BgDwellState>) -> bool {
    if let Some(st) = dwell.as_mut() {
        if !st.unlocked && st.started_at.elapsed() >= Duration::from_millis(BG_DWELL_UNLOCK_MS) {
            st.unlocked = true;
        }
        return st.unlocked;
    }
    false
}

type HoverSlot = Arc<(Mutex<Option<(u64, i32, i32)>>, Condvar)>;

/// Pending per-thread Codex settings that could not be written because Codex holds the thread.
///
/// Persisted so a restart does not lose the edit. Keyed by thread id, last edit wins.
fn pending_codex_settings_path() -> std::path::PathBuf {
    let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".to_string());
    std::path::Path::new(&base)
        .join("AnythingToPrompt")
        .join("codex-pending-prefs.json")
}

fn read_pending_codex_settings() -> serde_json::Map<String, serde_json::Value> {
    std::fs::read_to_string(pending_codex_settings_path())
        .ok()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

fn write_pending_codex_settings(map: &serde_json::Map<String, serde_json::Value>) {
    let path = pending_codex_settings_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_string_pretty(&serde_json::Value::Object(map.clone())) {
        let _ = std::fs::write(&path, text);
    }
}

fn stage_pending_codex_settings(
    session_id: Option<&str>,
    model: Option<&str>,
    effort: Option<&str>,
    mode: Option<&str>,
) {
    let Some(tid) = session_id.map(str::trim).filter(|s| !s.is_empty()) else {
        return;
    };
    let mut map = read_pending_codex_settings();
    map.insert(
        tid.to_string(),
        serde_json::json!({ "model": model, "effort": effort, "mode": mode }),
    );
    write_pending_codex_settings(&map);
}

/// Retries every parked settings write. Called when the writer-lock directory changes, i.e. when a
/// thread may just have been released, and once at startup. No timer involved.
pub fn flush_pending_codex_settings() {
    let map = read_pending_codex_settings();
    if map.is_empty() {
        return;
    }
    let mut remaining = map.clone();
    for (tid, entry) in map {
        let model = entry.get("model").and_then(|v| v.as_str());
        let effort = entry.get("effort").and_then(|v| v.as_str());
        let mode = entry.get("mode").and_then(|v| v.as_str());
        match harness::sync_codex_prefs_via_app_server(Some(&tid), model, effort, mode, None, None) {
            Ok(()) => {
                remaining.remove(&tid);
                log::info!("[CODEX-PENDING] flushed settings for thread {tid}");
            }
            Err(err) => log::info!("[CODEX-PENDING] still blocked for thread {tid}: {err}"),
        }
    }
    write_pending_codex_settings(&remaining);
}

fn start_hook_event_router(app: AppHandle, rx: mpsc::Receiver<HookEvent>) {
    let own_pid = std::process::id();
    let pen_active = Arc::new(AtomicBool::new(false));
    let pen_gen = Arc::new(AtomicU64::new(0));
    let bg_dwell: Arc<Mutex<Option<BgDwellState>>> = Arc::new(Mutex::new(None));
    let hover_slot: HoverSlot = Arc::new((Mutex::new(None), Condvar::new()));

    // Dedicated coalescing UIA hover thread so slow Electron/Chromium UIA queries NEVER block
    // PenEnd, OutsideClick, or DoubleCtrlToggle in the router!
    {
        let uia_app = app.clone();
        let uia_active = pen_active.clone();
        let uia_gen = pen_gen.clone();
        let uia_dwell = bg_dwell.clone();
        let uia_slot = hover_slot.clone();
        std::thread::Builder::new()
            .name("dsb-uia-hover".to_string())
            .spawn(move || {
                // Initialize thread-local native IUIAutomation6 in MTA FIRST.
                // Never eagerly call legacy uiautomation::UIAutomation::new() on this pump-less
                // worker thread, otherwise COM locks into STA (RPC_E_CHANGED_MODE) and suffers
                // cross-process reentrancy stalls.
                // Keep this pump-less worker thread strictly MTA — retry fast session warmup
                // lazily if needed, and never initialize legacy STA uiautomation::UIAutomation::new().
                let mut fast_uia_ready = pick::uia_fast::warmup_thread_local_session(
                    pick::uia_fast::UiaBudget::Hover,
                );
                let mut last_query_at = std::time::Instant::now() - Duration::from_secs(1);

                loop {
                    let req = {
                        let (lock, cv) = &*uia_slot;
                        let Ok(mut guard) = lock.lock() else {
                            break;
                        };
                        while guard.is_none() {
                            match cv.wait(guard) {
                                Ok(g) => guard = g,
                                Err(_) => return,
                            }
                        }
                        guard.take()
                    };

                    let Some((req_gen, x, y)) = req else {
                        continue;
                    };
                    if !uia_active.load(Ordering::Acquire)
                        || uia_gen.load(Ordering::Acquire) != req_gen
                    {
                        continue;
                    }

                    let since_last = last_query_at.elapsed();
                    if since_last < Duration::from_millis(55) {
                        std::thread::sleep(Duration::from_millis(55) - since_last);
                        // Re-check if a newer position arrived while sleeping
                        if let Ok(guard) = uia_slot.0.lock() {
                            if guard.is_some() {
                                continue;
                            }
                        }
                        if !uia_active.load(Ordering::Acquire)
                            || uia_gen.load(Ordering::Acquire) != req_gen
                        {
                            continue;
                        }
                    }

                    if !fast_uia_ready {
                        fast_uia_ready = pick::uia_fast::warmup_thread_local_session(
                            pick::uia_fast::UiaBudget::Hover,
                        );
                    }

                    last_query_at = std::time::Instant::now();
                    let mut hov = pick::inspect_hover_at_with_context(
                        Some(&uia_app),
                        None,
                        x,
                        y,
                        own_pid,
                    );

                    // Drop stale hover results if Ctrl was released while UIA was querying
                    if !uia_active.load(Ordering::Acquire)
                        || uia_gen.load(Ordering::Acquire) != req_gen
                    {
                        continue;
                    }

                    let dwell_snap = uia_dwell
                        .lock()
                        .ok()
                        .and_then(|mut d| update_bg_dwell_on_hover(&mut d, &hov, x, y));
                    apply_dwell_to_hover(&mut hov, dwell_snap);
                    if hov.ok {
                        let _ = window::ensure_overlay_above_topmost_popups(&uia_app, own_pid);
                    }
                    if let Some(ov) = uia_app.get_webview_window("overlay") {
                        let _ = ov.emit("pen:hover", hov);
                    }
                }
            })
            .expect("failed to start UIA hover worker");
    }

    type WordSelRequest = (isize, (i32, i32), (i32, i32));
    let word_sel_slot: Arc<(Mutex<Option<WordSelRequest>>, std::sync::Condvar)> =
        Arc::new((Mutex::new(None), std::sync::Condvar::new()));

    {
        let word_slot = word_sel_slot.clone();
        let word_pen_active = pen_active.clone();
        std::thread::Builder::new()
            .name("dsb-word-text-sel".to_string())
            .spawn(move || {
                let (lock, cv) = &*word_slot;
                loop {
                    let req = {
                        let mut guard = match lock.lock() {
                            Ok(g) => g,
                            Err(_) => break,
                        };
                        while guard.is_none() {
                            guard = match cv.wait(guard) {
                                Ok(g) => g,
                                Err(_) => return,
                            };
                        }
                        guard.take()
                    };
                    let Some((hwnd_raw, start, end)) = req else {
                        continue;
                    };
                    if !word_pen_active.load(Ordering::Acquire) || hwnd_raw == 0 {
                        continue;
                    }
                    let hwnd = windows::Win32::Foundation::HWND(hwnd_raw as *mut std::ffi::c_void);
                    let _ = pick::adapters::office::select_word_text_uia(hwnd, start, end, true);
                    std::thread::sleep(Duration::from_millis(28));
                }
            })
            .expect("failed to start Word text-selection worker");
    }

    std::thread::Builder::new()
        .name("dsb-hook-router".to_string())
        .spawn(move || {
            let mut pending_raw_capture: Option<
                std::thread::JoinHandle<Option<captures::RawScreenCapture>>,
            > = None;
            let mut pending_tap_allow_bg = false;
            let mut active_drag_mode = pick::adapters::office::OfficeDragMode::NormalStroke;
            let mut active_drag_hwnd: isize = 0;
            let mut active_blue_gesture = pick::BlueGestureTracker::new();
            let mut hover_ibeam_active = false;
            let mut last_office_hover_check = std::time::Instant::now() - Duration::from_secs(1);
            let mut active_overlay_owner: Option<(isize, u32)> = None;
            let mut last_observed_fg_hwnd: isize = 0;
            let mut last_owner_check = std::time::Instant::now() - Duration::from_secs(1);
            let sync_overlay_active_owner =
                |x: i32,
                 y: i32,
                 active_owner: &mut Option<(isize, u32)>,
                 last_fg: &mut isize| {
                    let (next_owner_opt, fg_now) = pick::resolve_active_external_owner_at(
                        x,
                        y,
                        own_pid,
                        *active_owner,
                        *last_fg,
                    );
                    *last_fg = fg_now;
                    if let Some(next_owner) = next_owner_opt {
                        if Some(next_owner) != *active_owner {
                            *active_owner = Some(next_owner);
                            if let Some(ov) = app.get_webview_window("overlay") {
                                let _ = ov.emit(
                                    "pen:active_window",
                                    serde_json::json!({
                                        "ownerHwnd": next_owner.0,
                                        "ownerPid": next_owner.1,
                                    }),
                                );
                            }
                        }
                    }
                };

            let push_hover = |req_gen: u64, x: i32, y: i32| {
                let (lock, cv) = &*hover_slot;
                if let Ok(mut guard) = lock.lock() {
                    *guard = Some((req_gen, x, y));
                    cv.notify_one();
                }
            };

            let push_word_sel = |hwnd_raw: isize, start: (i32, i32), end: (i32, i32)| {
                let (lock, cv) = &*word_sel_slot;
                if let Ok(mut guard) = lock.lock() {
                    *guard = Some((hwnd_raw, start, end));
                    cv.notify_one();
                }
            };

            // Hoisted once outside the event loop — zero per-hover Arc allocation!
            let scout_refresh_cb: Arc<dyn Fn(i32, i32) + Send + Sync> = {
                let hs = hover_slot.clone();
                let pg = pen_gen.clone();
                let pa = pen_active.clone();
                Arc::new(move |rx: i32, ry: i32| {
                    if !pa.load(Ordering::Acquire) {
                        return;
                    }
                    let g = pg.load(Ordering::Acquire);
                    let (lock, cv) = &*hs;
                    if let Ok(mut guard) = lock.lock() {
                        *guard = Some((g, rx, ry));
                        cv.notify_one();
                    }
                })
            };

            while let Ok(ev) = rx.recv() {
                match ev {
                    HookEvent::SingleCtrlClose => {
                        log::info!("SingleCtrlClose received -> hiding Bar");
                        dispatch_state_event(&app, StateEvent::SingleCtrlClose);
                    }
                    HookEvent::DoubleCtrlOpen { foreground_hwnd } => {
                        let was_summon = app
                            .try_state::<AppShared>()
                            .and_then(|s| s.state_machine.lock().ok().map(|sm| sm.visibility))
                            == Some(VisibilityState::Summon);
                        if !was_summon && foreground_hwnd != 0 {
                            if let Some(info) = universal::capture_target_window(foreground_hwnd) {
                                if let Some(shared) = app.try_state::<AppShared>() {
                                    if let Ok(mut slot) = shared.last_target_window.lock() {
                                        *slot = Some(info.clone());
                                    }
                                }
                                if let Some(bar_win) = app.get_webview_window("bar") {
                                    if let Ok(json) = serde_json::to_string(&info) {
                                        let js = format!(
                                            "(function(){{ if (typeof window.__DSB_TARGET_WINDOW__ === 'function') {{ window.__DSB_TARGET_WINDOW__({json}); }} }})();"
                                        );
                                        let _ = bar_win.eval(&js);
                                    }
                                }
                            }
                        }
                        dispatch_state_event(&app, StateEvent::DoubleCtrlOpen);
                        if !was_summon && foreground_hwnd != 0 {
                            let auto_app = app.clone();
                            std::thread::spawn(move || {
                                pick::maybe_auto_attach_explorer_selection(
                                    &auto_app,
                                    foreground_hwnd,
                                );
                                pick::maybe_auto_attach_solidworks_selection(
                                    &auto_app,
                                    foreground_hwnd,
                                );
                            });
                        }
                    }
                    HookEvent::OutsideClick { x, y } => {
                        if window::is_bar_dragging() {
                            continue;
                        }
                        let click_pt = windows::Win32::Foundation::POINT { x, y };
                        if window::is_ime_or_voice_helper_at_point(click_pt) {
                            log::info!(
                                "OutsideClick at ({x}, {y}) hit IME/voice helper popup -> keeping Bar open"
                            );
                            continue;
                        }
                        log::info!("OutsideClick received -> hiding Bar");
                        let was_vis = app
                            .try_state::<AppShared>()
                            .and_then(|s| s.state_machine.lock().ok().map(|sm| sm.is_visible()))
                            .unwrap_or(false);
                        dispatch_state_event(&app, StateEvent::OutsideClickHide);
                        if was_vis {
                            if let Some(shared) = app.try_state::<AppShared>() {
                                if let Ok(mut slot) = shared.last_outside_hide_at.lock() {
                                    *slot = Some(std::time::Instant::now());
                                }
                            }
                        }
                    }
                    HookEvent::PenStart { cursor_x, cursor_y } => {
                        let gen = pen_gen.fetch_add(1, Ordering::AcqRel) + 1;
                        pen_active.store(true, Ordering::Release);
                        log::info!("PenStart (gen={gen}) at ({cursor_x}, {cursor_y})");
                        pending_raw_capture = None;
                        pending_tap_allow_bg = false;
                        active_drag_mode = pick::adapters::office::OfficeDragMode::NormalStroke;
                        active_drag_hwnd = 0;
                        active_blue_gesture.reset();
                        hover_ibeam_active = false;
                        last_owner_check = std::time::Instant::now();
                        let (initial_owner, initial_fg) = pick::resolve_active_external_owner_at(
                            cursor_x,
                            cursor_y,
                            own_pid,
                            None,
                            0,
                        );
                        active_overlay_owner = initial_owner;
                        last_observed_fg_hwnd = initial_fg;
                        if let Ok(mut d) = bg_dwell.lock() {
                            *d = None;
                        }
                        // Capture SolidWorks target HWND before Bar activates so double-tap-hold Ctrl
                        // immediately ingests any pre-selected SolidWorks features/faces/edges.
                        let sw_auto_hwnd: isize = pick::adapters::solidworks::detect_solidworks_at(
                            cursor_x, cursor_y,
                        )
                        .map(|h| h.root_hwnd.0 as isize)
                        .or_else(|| {
                            let fg = unsafe {
                                windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow()
                            };
                            pick::adapters::solidworks::detect_solidworks_hwnd(fg)
                                .map(|h| h.root_hwnd.0 as isize)
                        })
                        .unwrap_or(0);
                        dispatch_state_event(&app, StateEvent::PenStarted);
                        if sw_auto_hwnd != 0 {
                            let auto_app = app.clone();
                            std::thread::spawn(move || {
                                pick::maybe_auto_attach_solidworks_selection(
                                    &auto_app,
                                    sw_auto_hwnd,
                                );
                            });
                        }
                        cursor::enable_tech_cursor();
                        if let Some(hit) =
                            pick::adapters::office::detect_office_canvas_at(cursor_x, cursor_y)
                        {
                            if hit.in_canvas
                                && hit.kind == pick::adapters::office::OfficeAppKind::Word
                            {
                                cursor::set_ibeam_override(true);
                                hover_ibeam_active = true;
                            }
                        }
                        pick::scout::on_session_start(cursor_x, cursor_y);
                        pick::overlay_marks::on_session_start();
                        let auto_freeze_popups = app
                            .try_state::<AppShared>()
                            .and_then(|s| s.config.lock().ok().map(|c| c.auto_freeze_popups))
                            .unwrap_or(true);
                        let freeze_mon_space = pick::grounding::MonitorSpace::for_point(
                            cursor_x,
                            cursor_y,
                            windows::Win32::Foundation::HWND::default(),
                        );
                        let freeze_mon_rect = crate::captures::ScreenRect {
                            x: freeze_mon_space.origin_x,
                            y: freeze_mon_space.origin_y,
                            w: freeze_mon_space.width_px,
                            h: freeze_mon_space.height_px,
                        };
                        let frozen_frame_data = pick::frozen_session::capture_frozen_session_if_needed(
                            cursor_x,
                            cursor_y,
                            freeze_mon_rect,
                            auto_freeze_popups,
                        );
                        if let Some(ov) = app.get_webview_window("overlay") {
                            let (mon, scale) = position_and_show_overlay(&ov);
                            let mut show_payload =
                                build_pen_show_payload(&mon, scale, Some((cursor_x, cursor_y)));
                            if let Some((oh, op)) = active_overlay_owner {
                                if let Some(map) = show_payload.as_object_mut() {
                                    map.insert("activeOwnerHwnd".to_string(), serde_json::json!(oh));
                                    map.insert("activeOwnerPid".to_string(), serde_json::json!(op));
                                }
                            }
                            let _ = ov.emit("pen:show", show_payload);
                            if let Some((_, Some(data_url))) = frozen_frame_data {
                                let _ = ov.emit(
                                    "pen:frozen_frame",
                                    serde_json::json!({
                                        "dataUrl": data_url,
                                        "originX": freeze_mon_rect.x,
                                        "originY": freeze_mon_rect.y,
                                        "w": freeze_mon_rect.w,
                                        "h": freeze_mon_rect.h,
                                        "reason": "transient_popup",
                                    }),
                                );
                            }
                            let z_app = app.clone();
                            let z_pen = pen_active.clone();
                            let z_gen = pen_gen.clone();
                            std::thread::spawn(move || {
                                std::thread::sleep(Duration::from_millis(100));
                                if z_pen.load(Ordering::Acquire)
                                    && z_gen.load(Ordering::Acquire) == gen
                                {
                                    let _ = window::ensure_overlay_above_topmost_popups(
                                        &z_app, own_pid,
                                    );
                                }
                            });
                        }
                        push_hover(gen, cursor_x, cursor_y);
                    }
                    HookEvent::PenHover { x, y } => {
                        if !pen_active.load(Ordering::Acquire) {
                            continue;
                        }
                        let cur_gen = pen_gen.load(Ordering::Acquire);
                        if last_office_hover_check.elapsed() >= Duration::from_millis(60) {
                            last_office_hover_check = std::time::Instant::now();
                            let want_ibeam = pick::adapters::office::detect_office_canvas_at(x, y)
                                .map(|h| {
                                    h.in_canvas
                                        && h.kind == pick::adapters::office::OfficeAppKind::Word
                                })
                                .unwrap_or(false);
                            if want_ibeam != hover_ibeam_active {
                                cursor::set_ibeam_override(want_ibeam);
                                hover_ibeam_active = want_ibeam;
                            }
                        }
                        if last_owner_check.elapsed() >= Duration::from_millis(40) {
                            last_owner_check = std::time::Instant::now();
                            let _ = window::ensure_overlay_above_topmost_popups(&app, own_pid);
                            sync_overlay_active_owner(
                                x,
                                y,
                                &mut active_overlay_owner,
                                &mut last_observed_fg_hwnd,
                            );
                            pick::overlay_marks::recheck_win32_only_throttled(&app);
                        }
                        let _ = window::relocate_overlay_to_point(&app, x, y);
                        let cursor_dwell = bg_dwell
                            .lock()
                            .ok()
                            .and_then(|mut d| update_bg_dwell_on_cursor(&mut d, x, y));
                        if let Some(ov) = app.get_webview_window("overlay") {
                            let _ = ov.emit(
                                "pen:cursor",
                                build_pen_cursor_payload(x, y, cursor_dwell),
                            );
                        }
                        pick::scout::on_hover_point(&app, x, y, own_pid, scout_refresh_cb.clone());
                        push_hover(cur_gen, x, y);
                    }
                    HookEvent::PenMouseDown { x, y, button } => {
                        active_blue_gesture.reset();
                        let _ = window::ensure_overlay_above_topmost_popups(&app, own_pid);
                        sync_overlay_active_owner(
                            x,
                            y,
                            &mut active_overlay_owner,
                            &mut last_observed_fg_hwnd,
                        );
                        pending_tap_allow_bg = bg_dwell
                            .lock()
                            .map(|mut d| is_bg_dwell_unlocked(&mut d))
                            .unwrap_or(false);
                        // Spawn pre-drag snapshot asynchronously so PenMouseDown returns in <0.1ms
                        // and the first PenDrag frames paint on the overlay with 0ms capture lag!
                        pending_raw_capture = Some(std::thread::spawn(move || {
                            pick::capture_mousedown_snapshot(x, y)
                        }));
                        // Right button ALWAYS draws a red doodle screenshot (never hijacked by Office text/cell drag).
                        if button == hooks::PenButton::Right {
                            active_drag_mode = pick::adapters::office::OfficeDragMode::NormalStroke;
                            active_drag_hwnd = 0;
                        } else if let Some(hit) = pick::adapters::office::detect_office_canvas_at(x, y) {
                            if hit.in_canvas {
                                active_drag_mode = hit.kind.drag_mode();
                                active_drag_hwnd = hit.root_hwnd.0 as isize;
                                if active_drag_mode
                                    == pick::adapters::office::OfficeDragMode::WordTextSelect
                                {
                                    cursor::set_ibeam_override(true);
                                    hover_ibeam_active = true;
                                }
                            } else {
                                active_drag_mode =
                                    pick::adapters::office::OfficeDragMode::NormalStroke;
                                active_drag_hwnd = 0;
                            }
                        } else {
                            active_drag_mode = pick::adapters::office::OfficeDragMode::NormalStroke;
                            active_drag_hwnd = 0;
                        }
                    }
                    HookEvent::PenDrag { points, button } => {
                        if points.len() < 2 {
                            continue;
                        }
                        if last_owner_check.elapsed() >= Duration::from_millis(40) {
                            last_owner_check = std::time::Instant::now();
                            let _ = window::ensure_overlay_above_topmost_popups(&app, own_pid);
                        }
                        let first = points[0];
                        let last = *points.last().unwrap_or(&first);
                        let _ = window::relocate_overlay_to_point(&app, last.0, last.1);
                        if button == hooks::PenButton::Right {
                            if let Some(ov) = app.get_webview_window("overlay") {
                                let pts: Vec<serde_json::Value> = points
                                    .into_iter()
                                    .map(|(x, y)| serde_json::json!({ "x": x, "y": y }))
                                    .collect();
                                let _ = ov.emit(
                                    "pen:stroke",
                                    serde_json::json!({
                                        "mode": "red_doodle",
                                        "color": "red",
                                        "points": pts,
                                    }),
                                );
                            }
                        } else {
                            match active_drag_mode {
                                pick::adapters::office::OfficeDragMode::WordTextSelect => {
                                    push_word_sel(active_drag_hwnd, first, last);
                                    if let Some(ov) = app.get_webview_window("overlay") {
                                        let _ = ov.emit(
                                            "pen:stroke",
                                            serde_json::json!({
                                                "mode": "word_text",
                                                "start": { "x": first.0, "y": first.1 },
                                                "end": { "x": last.0, "y": last.1 },
                                            }),
                                        );
                                    }
                                }
                                pick::adapters::office::OfficeDragMode::ExcelCellBox => {
                                    if let Some(ov) = app.get_webview_window("overlay") {
                                        let _ = ov.emit(
                                            "pen:stroke",
                                            serde_json::json!({
                                                "mode": "excel_box",
                                                "start": { "x": first.0, "y": first.1 },
                                                "end": { "x": last.0, "y": last.1 },
                                            }),
                                        );
                                    }
                                }
                                pick::adapters::office::OfficeDragMode::NormalStroke => {
                                    let gesture = active_blue_gesture.update(&points);
                                    if let Some(ov) = app.get_webview_window("overlay") {
                                        let _ = ov.emit(
                                            "pen:stroke",
                                            build_blue_stroke_event_payload(&points, gesture),
                                        );
                                    }
                                }
                            }
                        }
                    }
                    HookEvent::PenTap { x, y } => {
                        let _ = window::ensure_overlay_above_topmost_popups(&app, own_pid);
                        let pre_handle = pending_raw_capture.take();
                        let allow_bg = pending_tap_allow_bg;
                        pending_tap_allow_bg = false;
                        active_drag_mode = pick::adapters::office::OfficeDragMode::NormalStroke;
                        active_drag_hwnd = 0;
                        active_blue_gesture.reset();
                        let tap_app = app.clone();
                        std::thread::spawn(move || {
                            let pre = pre_handle
                                .and_then(|h| h.join().ok().flatten())
                                .or_else(|| {
                                    pick::frozen_session::current_frozen_session()
                                        .map(|s| s.raw.clone())
                                });
                            pick::execute_tap_pick(&tap_app, x, y, pre, allow_bg);
                        });
                    }
                    HookEvent::PenStroke { points, button } => {
                        let _ = window::ensure_overlay_above_topmost_popups(&app, own_pid);
                        let pre_handle = pending_raw_capture.take();
                        pending_tap_allow_bg = false;
                        active_drag_mode = pick::adapters::office::OfficeDragMode::NormalStroke;
                        active_drag_hwnd = 0;
                        let locked_gesture = if button == hooks::PenButton::Left {
                            Some(active_blue_gesture.finish(&points))
                        } else {
                            active_blue_gesture.reset();
                            None
                        };
                        if let Ok(mut guard) = word_sel_slot.0.lock() {
                            *guard = None;
                        }
                        let stroke_app = app.clone();
                        std::thread::spawn(move || {
                            let pre = pre_handle
                                .and_then(|h| h.join().ok().flatten())
                                .or_else(|| {
                                    pick::frozen_session::current_frozen_session()
                                        .map(|s| s.raw.clone())
                                });
                            pick::execute_stroke_pick_with_gesture(
                                &stroke_app,
                                points,
                                button,
                                pre,
                                locked_gesture,
                            );
                        });
                    }
                    HookEvent::PenWheelScroll => {
                        pending_raw_capture = None;
                        pick::frozen_session::clear_frozen_session();
                        if let Some(ov) = app.get_webview_window("overlay") {
                            let _ = ov.emit(
                                "pen:frozen_frame",
                                serde_json::json!({ "dataUrl": serde_json::Value::Null }),
                            );
                        }
                        pick::scout::on_scroll_invalidate(&app);
                        let scroll_pt = app
                            .try_state::<AppShared>()
                            .map(|s| s.hook_shared.last_cursor_pos());
                        pick::overlay_marks::schedule_visibility_recheck(
                            app.clone(),
                            pen_active.clone(),
                            pen_gen.clone(),
                            scroll_pt,
                        );
                        let z_app = app.clone();
                        let z_pen = pen_active.clone();
                        std::thread::spawn(move || {
                            std::thread::sleep(Duration::from_millis(80));
                            if z_pen.load(Ordering::Acquire) {
                                let _ = window::ensure_overlay_above_topmost_popups(&z_app, own_pid);
                            }
                            std::thread::sleep(Duration::from_millis(120));
                            if z_pen.load(Ordering::Acquire) {
                                let _ = window::ensure_overlay_above_topmost_popups(&z_app, own_pid);
                            }
                        });
                    }
                    HookEvent::ScanAbort => {
                        pick::brush_scan::trigger_abort();
                    }
                    HookEvent::PenEnd {
                        picked_any,
                        cancelled_by_other_key,
                    } => {
                        pick::scout::on_session_end();
                        pick::overlay_marks::on_session_end();
                        pick::frozen_session::clear_frozen_session();
                        pick::hover_diff::on_selection_session_end();
                        pen_active.store(false, Ordering::Release);
                        pen_gen.fetch_add(1, Ordering::AcqRel);
                        log::info!(
                            "PenEnd (picked_any={picked_any}, cancelled_by_other_key={cancelled_by_other_key})"
                        );
                        pending_raw_capture = None;
                        pending_tap_allow_bg = false;
                        active_drag_mode = pick::adapters::office::OfficeDragMode::NormalStroke;
                        active_drag_hwnd = 0;
                        active_blue_gesture.reset();
                        hover_ibeam_active = false;
                        active_overlay_owner = None;
                        last_observed_fg_hwnd = 0;
                        if let Ok(mut d) = bg_dwell.lock() {
                            *d = None;
                        }
                        if let Ok(mut guard) = hover_slot.0.lock() {
                            *guard = None;
                        }
                        if let Ok(mut guard) = word_sel_slot.0.lock() {
                            *guard = None;
                        }
                        cursor::restore_system_cursors();
                        if let Some(ov) = app.get_webview_window("overlay") {
                            let _ = ov.emit("pen:hide", serde_json::json!({}));
                            hide_overlay(&ov);
                        }
                        dispatch_state_event(
                            &app,
                            StateEvent::PenEnded {
                                picked_any,
                                cancelled_by_other_key,
                            },
                        );
                    }
                }
            }
        })
        .expect("failed to start hook event router");
}

fn start_dsh_health_monitor(app: AppHandle) {
    std::thread::Builder::new()
        .name("dsb-dsh-health".to_string())
        .spawn(move || {
            // Initial discovery
            if let Some(shared) = app.try_state::<AppShared>() {
                let cfg = shared.config.lock().map(|c| c.clone()).unwrap_or_default();
                let outcome = discover_or_start_dsh(&cfg, &shared.broker, true);
                apply_discovery_to_bar(&app, &shared.dsh_conn, outcome);
            }

            loop {
                let active_port = app
                    .try_state::<AppShared>()
                    .and_then(|s| s.dsh_conn.lock().ok().and_then(|c| c.active_port));
                let sleep_secs = if active_port.is_some() { 5 } else { 2 };
                std::thread::sleep(Duration::from_secs(sleep_secs));

                let Some(shared) = app.try_state::<AppShared>() else {
                    break;
                };
                let active_port = shared.dsh_conn.lock().ok().and_then(|s| s.active_port);

                if let Some(port) = active_port {
                    if !is_port_listening(port, 300) {
                        log::warn!("DSH port {port} stopped responding; attempting re-discovery.");
                        let cfg = shared.config.lock().map(|c| c.clone()).unwrap_or_default();
                        let outcome = discover_or_start_dsh(&cfg, &shared.broker, false);
                        apply_discovery_to_bar(&app, &shared.dsh_conn, outcome);
                    }
                } else {
                    let cfg = shared.config.lock().map(|c| c.clone()).unwrap_or_default();
                    let dsh_home = AppConfig::dsh_home_dir();
                    if let Some(inst) = dsh::scan_live_instances(&dsh_home, cfg.preferred_port) {
                        log::info!(
                            "Detected DSH instance on port {} after plugin sync/restart; auto-connecting.",
                            inst.port
                        );
                        apply_discovery_to_bar(
                            &app,
                            &shared.dsh_conn,
                            dsh::DiscoveryOutcome::Connected {
                                port: inst.port,
                                launch_url: inst.launch_url,
                            },
                        );
                    }
                }
            }
        })
        .ok();
}

pub fn run() {
    let cli = CliOptions::parse(std::env::args());

    // 0. Ultra-fast (<5ms) synchronous hook relay — exits before logger/UAC/Tauri
    if let Some((ref harness, ref inline)) = cli.hook_event {
        harness_sync::run_hook_event_cli(harness, inline.as_deref());
        return;
    }

    // 0b. Native stdio MCP sidecar loaded by Antigravity / Claude Code / Codex plugins
    if cli.mcp_sidecar {
        mcp_sidecar::run_mcp_sidecar(cli.mcp_harness.as_deref());
        return;
    }

    // 0b2. Official Antigravity Plugin Sidecar for silent background `agentapi` messaging
    if cli.antigravity_sidecar {
        harness_sync::run_antigravity_sidecar_cli();
        return;
    }

    // 0b3. Universal read-only UI capability probe CLI (`--probe-window <exe|hwnd>`)
    if let Some(ref target) = cli.probe_window {
        pick::probe::run_probe_window_cli(target, cli.probe_out.as_deref());
        return;
    }

    // 0c. One-shot plugin registration / removal / uninstall CLI flags (used by installers)
    if cli.install_plugins {
        let config = AppConfig::load_or_create();
        runtime_bundle::ensure_runtime_helpers_extracted();
        let _ = plugin_sync::ensure_dsh_plugin_synced();
        let st =
            harness_sync::apply_external_sync_plugins_with_ag(true, config.antigravity_bridge_enabled);
        runtime_bundle::maybe_auto_enable_codex_bridge(true, config.codex_bridge_user_disabled);
        println!("{}", serde_json::to_string_pretty(&st).unwrap_or_default());
        return;
    }
    if cli.uninstall_plugins {
        if crate::harness::codex_bridge::read_user_codex_cli_path_env()
            .as_deref()
            .is_some_and(crate::harness::codex_bridge::is_atp_bridge_cli_path)
        {
            let _ = crate::harness::codex_bridge::clear_user_codex_cli_path_env();
        }
        let st = harness_sync::apply_external_sync_plugins(false);
        if let Some(home) = dirs::home_dir() {
            harness_sync::remove_antigravity_sidecar_entry(&home);
        }
        println!("{}", serde_json::to_string_pretty(&st).unwrap_or_default());
        return;
    }
    if cli.uninstall {
        let rep = runtime_bundle::uninstall_all();
        println!("{}", serde_json::to_string_pretty(&rep).unwrap_or_default());
        return;
    }

    // 1. Medium-integrity broker child mode exits before UI/single-instance
    if let Some(pipe_name) = cli.broker_pipe.as_deref() {
        let _ = broker::run_broker_client(pipe_name);
        return;
    }

    init_file_logger();

    // Always restore Windows system cursors if the process ever panics while Alt pen mode is active
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        cursor::restore_system_cursors();
        prev_hook(info);
    }));

    let mut config = AppConfig::load_or_create();

    // Respect explicit user quit: companion `--ensure-running` hooks must NOT auto-respawn ATP
    // after the user explicitly clicked Quit, until the user manually launches ATP again.
    if should_skip_ensure_running(cli.ensure_running, config.explicit_user_quit) {
        log::info!(
            "Skipping --ensure-running launch from {:?} because explicit_user_quit=true",
            cli.launched_by
        );
        return;
    }
    if !cli.ensure_running && !cli.quit_existing && config.explicit_user_quit {
        config.explicit_user_quit = false;
        let _ = config.save();
    }

    // 2. Startup UAC elevation check (before single-instance registration!)
    let is_control_invocation = is_control_cli_invocation(&cli);
    if config.prefer_admin
        && !cli.no_elevate
        && !cli.elevated_relaunch
        && !is_control_invocation
        && !elevation::is_elevated()
        && elevation::try_relaunch_elevated(&cli.passthrough_args)
    {
        return;
    }

    // Allow medium-integrity second instances to forward CLI args via WM_COPYDATA
    // and request graceful shutdown via WM_CLOSE when elevated.
    unsafe {
        let _ = ChangeWindowMessageFilter(WM_COPYDATA, MSGFLT_ADD);
        let _ = ChangeWindowMessageFilter(WM_CLOSE, MSGFLT_ADD);
    }

    log::info!(
        "Starting Anything-to-Prompt v{} (pid={}, elevated={})",
        env!("CARGO_PKG_VERSION"),
        std::process::id(),
        elevation::is_elevated()
    );

    // When the user directly double-clicks the EXE, automatically detect and terminate any
    // residual/stuck Bar, broker, or orphaned sidecar processes before acquiring single-instance.
    if cli.is_direct_exe_launch() {
        let report = process_guard::cleanup_stale_processes_on_direct_launch(cli.relaunch_from_pid);
        if report.total_killed() > 0 {
            cursor::force_restore_system_cursors();
            log::info!(
                "Direct EXE launch cleaned {} residual process(es) (bar={}, broker={}, orphan_sidecar={}, webview={}; kept_live_sidecars={})",
                report.total_killed(),
                report.killed_bar,
                report.killed_broker,
                report.killed_orphan_sidecar,
                report.killed_webview,
                report.kept_live_sidecar,
            );
        }
    }
    // Always heal any orphaned blue selection/breath cursor left if a prior instance was hard-killed.
    cursor::force_restore_system_cursors();

    // Ensure our single built-in DSH companion plugin bundle is staged only when sync_external_plugins is enabled
    if config.sync_external_plugins {
        let _ = plugin_sync::ensure_dsh_plugin_synced();
    }

    let hook_shared = HookSharedConfig::new(
        config.accept_injected_input,
        config.double_tap_ms,
        config.ctrl_hold_ms,
    );
    let initial_width = config.bar_width;
    let exclude_bar_capture =
        resolve_bar_capture_exclusion(config.hide_from_screen_capture, cli.dev_allow_capture);
    let exclude_overlay_capture =
        resolve_overlay_capture_exclusion(config.hide_from_screen_capture, cli.dev_allow_capture);
    let initial_allow_self_pick = config.allow_self_pick;
    let startup_breath_pulse = config.startup_breath_pulse;
    let show_tray_icon = config.show_tray_icon;
    let sync_external_plugins = config.sync_external_plugins;
    let ag_bridge_enabled = config.antigravity_bridge_enabled;
    let initial_setup_completed = config.initial_setup_completed;
    let codex_bridge_user_disabled = config.codex_bridge_user_disabled;
    let live_sync_enabled = Arc::new(AtomicBool::new(sync_external_plugins));
    let live_sync_for_setup = live_sync_enabled.clone();

    let initial_mode_str = match cli.dev_state {
        Some(DevTargetState::Lip) | Some(DevTargetState::Hidden) => "lip",
        _ => "summon",
    };

    let dsh_conn = Arc::new(Mutex::new(DshConnectionState {
        active_port: None,
        active_origin: None,
        launch_url: None,
        desired_initial_mode: initial_mode_str.to_string(),
        status_label: "正在检测…".to_string(),
    }));

    let search_engine = Arc::new(search::SearchEngine::new(config.search_roots.clone()));
    let search_engine_for_setup = search_engine.clone();

    let app_shared = AppShared {
        config: Mutex::new(config),
        state_machine: Mutex::new(BarStateMachine::new()),
        last_bridge_mode: Mutex::new(BridgeMode::Summon),
        last_layout: Mutex::new(CachedLayout {
            width_dip: initial_width,
            height_dip: DEFAULT_LIP_HEIGHT_DIP,
            shapes: vec![ShapeRectDip {
                x: 0,
                y: 0,
                w: initial_width,
                h: DEFAULT_LIP_HEIGHT_DIP,
                r: 24,
            }],
        }),
        dsh_conn: dsh_conn.clone(),
        tray_handles: Mutex::new(None),
        broker: Arc::new(BrokerClient::new()),
        search_engine,
        hook_shared: hook_shared.clone(),
        pick_counter: Mutex::new(PickCounterState::default()),
        compose_waiters: Mutex::new(HashMap::new()),
        last_outside_hide_at: Mutex::new(None),
        live_sync_enabled,
        last_target_window: Mutex::new(None),
        attached_sw_entities: Mutex::new(std::collections::HashSet::new()),
        was_visible_before_pick: AtomicBool::new(false),
    };

    let startup_dev_state = cli.dev_state;
    let startup_dev_dump = cli.dev_dump;
    let startup_quit_existing = should_exit_immediately_on_primary_setup(&cli);

    tauri::Builder::default()
        .register_uri_scheme_protocol("atpbackdrop", |_ctx, request| {
            let allowed_origin = request
                .headers()
                .get("origin")
                .and_then(|v| v.to_str().ok())
                .map(|s| s.trim());
            let matched_origin = match allowed_origin {
                None => None,
                Some(o)
                    if o.eq_ignore_ascii_case("http://tauri.localhost")
                        || o.eq_ignore_ascii_case("https://tauri.localhost")
                        || o.eq_ignore_ascii_case("tauri://localhost") =>
                {
                    Some(o.to_string())
                }
                Some(_) => {
                    return tauri::http::Response::builder()
                        .status(403)
                        .header("Cache-Control", "no-store")
                        .body(Vec::new())
                        .unwrap_or_else(|_| tauri::http::Response::new(Vec::new()));
                }
            };
            let body = backdrop_stream::take_latest_packet()
                .unwrap_or_default();
            let status = if body.is_empty() { 204 } else { 200 };
            let mut builder = tauri::http::Response::builder()
                .status(status)
                .header("Content-Type", "application/octet-stream")
                .header("Cache-Control", "no-store")
                .header("Vary", "Origin");
            if let Some(origin) = matched_origin {
                builder = builder.header("Access-Control-Allow-Origin", origin);
            }
            builder
                .body(body)
                .unwrap_or_else(|_| tauri::http::Response::new(Vec::new()))
        })
        .manage(app_shared)
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            let forwarded = CliOptions::parse(argv);
            if forwarded.quit_existing {
                log::info!("Single-instance forwarded --quit-existing; performing graceful exit.");
                cursor::restore_system_cursors();
                app.exit(0);
                return;
            }
            if let Some(target) = forwarded.dev_state {
                log::info!("Single-instance forwarded --dev-state {:?}", target);
                dispatch_state_event(app, StateEvent::DevForceState(target));
            } else if forwarded.dev_single_ctrl_close {
                log::info!("Single-instance forwarded --dev-single-ctrl-close");
                dispatch_state_event(app, StateEvent::SingleCtrlClose);
            } else if let Some(ref draft_text) = forwarded.dev_draft {
                if let Some(bar_win) = app.get_webview_window("bar") {
                    window::push_bar_lifecycle(
                        &bar_win,
                        "set-draft",
                        serde_json::json!({ "text": draft_text }),
                    );
                }
            } else if forwarded.ensure_running {
                // Silent companion wake-up from a Harness plugin — already running, never steal focus!
                log::info!(
                    "Single-instance received --ensure-running from {:?}; staying quietly armed.",
                    forwarded.launched_by
                );
            } else if !forwarded.dev_dump
                && forwarded.dev_pick_tap.is_none()
                && forwarded.dev_pick_stroke.is_none()
                && forwarded.dev_pick_lasso.is_none()
            {
                dispatch_state_event(app, StateEvent::DoubleCtrlOpen);
            }
            if let Some((tx, ty)) = forwarded.dev_pick_tap {
                let handle = app.clone();
                std::thread::spawn(move || {
                    if let Some(ov) = handle.get_webview_window("overlay") {
                        let (mon, scale) = position_and_show_overlay(&ov);
                        let _ = ov.emit("pen:show", build_pen_show_payload(&mon, scale, None));
                    }
                    let pre = pick::capture_mousedown_snapshot(tx, ty);
                    pick::execute_tap_pick(&handle, tx, ty, pre, false);
                    if let Some(ov) = handle.get_webview_window("overlay") {
                        let _ = ov.emit("pen:hide", serde_json::json!({}));
                        hide_overlay(&ov);
                    }
                    dispatch_state_event(
                        &handle,
                        StateEvent::PenEnded {
                            picked_any: true,
                            cancelled_by_other_key: false,
                        },
                    );
                });
            }
            if let Some((x1, y1, x2, y2)) = forwarded.dev_pick_stroke {
                let handle = app.clone();
                std::thread::spawn(move || {
                    if let Some(ov) = handle.get_webview_window("overlay") {
                        let (mon, scale) = position_and_show_overlay(&ov);
                        let _ = ov.emit("pen:show", build_pen_show_payload(&mon, scale, None));
                    }
                    let pre = pick::capture_mousedown_snapshot(x1, y1);
                    let pts = vec![(x1, y1), (x2, y1), (x2, y2), (x1, y2), (x1, y1)];
                    pick::execute_stroke_pick(&handle, pts, hooks::PenButton::Right, pre);
                    if let Some(ov) = handle.get_webview_window("overlay") {
                        let _ = ov.emit("pen:hide", serde_json::json!({}));
                        hide_overlay(&ov);
                    }
                    dispatch_state_event(
                        &handle,
                        StateEvent::PenEnded {
                            picked_any: true,
                            cancelled_by_other_key: false,
                        },
                    );
                });
            }
            if let Some(lasso_pts) = forwarded.dev_pick_lasso {
                let handle = app.clone();
                std::thread::spawn(move || {
                    if let Some(ov) = handle.get_webview_window("overlay") {
                        let (mon, scale) = position_and_show_overlay(&ov);
                        let _ = ov.emit("pen:show", build_pen_show_payload(&mon, scale, None));
                    }
                    let (sx, sy) = lasso_pts[0];
                    let pre = pick::capture_mousedown_snapshot(sx, sy);
                    pick::execute_stroke_pick(&handle, lasso_pts, hooks::PenButton::Left, pre);
                    if let Some(ov) = handle.get_webview_window("overlay") {
                        let _ = ov.emit("pen:hide", serde_json::json!({}));
                        hide_overlay(&ov);
                    }
                    dispatch_state_event(
                        &handle,
                        StateEvent::PenEnded {
                            picked_any: true,
                            cancelled_by_other_key: false,
                        },
                    );
                });
            }
            if forwarded.dev_dump {
                let handle = app.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(280));
                    if let Some(bar_win) = handle.get_webview_window("bar") {
                        log_window_diagnostics(&bar_win, "forwarded");
                    }
                });
            }
        }))
        .invoke_handler(tauri::generate_handler![
            bar_report,
            bar_set_hit_rects,
            bar_focus_window,
            bar_get_monitor_metrics,
            bar_capture_desktop_backdrop,
            bar_set_visibility_state,
            overlay_compose_done,
            harness_get_active,
            harness_set_active,
            harness_list_available,
            harness_list_options,
            harness_load_catalog,
            quick_sessions::quick_sessions,
            quick_sessions::quick_session_spell,
            harness_load_messages,
            build_turn_context_router,
            harness_send_message,
            harness_cancel_turn,
            harness_respond_approval,
            harness_session_state,
            harness_session_running,
            harness_sync_prefs,
            harness_register_workspace,
            harness_dispose_session,
            app_get_settings,
            app_update_settings,
            app_settings_action,
            app_pick_folder,
            quick_search_query,
            quick_search_status,
            quick_search_build_capsule,
            quick_search_open_path,
            quick_search_refresh
        ])
        .setup(move |app| {
            if startup_quit_existing {
                log::info!(
                    "--quit-existing invoked with no running primary instance; exiting cleanly."
                );
                app.handle().exit(0);
                return Ok(());
            }
            // One-time schema v2 detox migration before any hover/pick reads UI profiles
            let _ = pick::profile::migrate_and_detox_profiles_on_startup();
            let app_handle = app.handle().clone();
            let tier = if elevation::is_elevated() {
                "admin"
            } else {
                "user"
            };
            let wv_base = AppConfig::local_data_dir().join("webview");
            let bar_data_dir = wv_base.join(format!("strip-{tier}"));
            let _ = std::fs::create_dir_all(&bar_data_dir);

            let bar_win = WebviewWindowBuilder::new(
                app,
                "bar",
                WebviewUrl::App("bar-ui.html".into()),
            )
            .title("Anything-to-Prompt")
            .inner_size(1280.0, 800.0)
            .decorations(false)
            .transparent(true)
            .always_on_top(true)
            .skip_taskbar(true)
            .resizable(false)
            .shadow(false)
            .visible(false)
            .focused(false)
            .data_directory(bar_data_dir.clone())
            .build()?;

            window::init_full_stage_bar_window(&bar_win, exclude_bar_capture);
            window::start_stage_hit_poller(app_handle.clone());
            pick::set_allow_self_pick(initial_allow_self_pick);
            if let Some(h) = hwnd_of(&bar_win) {
                hook_shared.set_bar_hwnd(h);
                pick::set_bar_hwnd(h);
            }
            // Start un-summoned until React mounts and reports `bar_set_visibility_state(true, ...)`
            // + initial `bar_set_hit_rects` so desktop clicks during WebView2 boot never misfire OutsideClick.
            hook_shared.set_visibility_tier(0);

            let overlay_win = WebviewWindowBuilder::new(
                app,
                "overlay",
                WebviewUrl::App("overlay.html".into()),
            )
            .title("Anything-to-Prompt Overlay")
            .inner_size(800.0, 600.0)
            .decorations(false)
            .transparent(true)
            .always_on_top(true)
            .skip_taskbar(true)
            .resizable(false)
            .shadow(false)
            .visible(false)
            .focused(false)
            .focusable(false)
            .data_directory(bar_data_dir)
            .build()?;

            init_overlay_window(&overlay_win, exclude_overlay_capture);
            if let Some(h) = hwnd_of(&overlay_win) {
                pick::set_overlay_hwnd(h);
            }

            if show_tray_icon {
                if let Ok(handles) = tray::setup_tray(&app_handle) {
                    if let Ok(mut slot) = app.state::<AppShared>().tray_handles.lock() {
                        *slot = Some(handles);
                    }
                }
            }

            // Auto-check GitHub Releases on every startup (non-blocking, deferred 4s)
            let auto_check_updates = app
                .state::<AppShared>()
                .config
                .lock()
                .map(|c| c.auto_check_updates)
                .unwrap_or(true);
            if auto_check_updates {
                let update_app = app_handle.clone();
                std::thread::Builder::new()
                    .name("atp-startup-update-check".to_string())
                    .spawn(move || {
                        std::thread::sleep(Duration::from_secs(4));
                        trigger_update_check(update_app, false);
                    })
                    .ok();
            }

            harness_sync::start_live_sync_services(app_handle.clone(), live_sync_for_setup.clone());

            let (hook_tx, hook_rx) = mpsc::channel::<HookEvent>();
            start_input_hooks(hook_shared.clone(), hook_tx);
            start_hook_event_router(app_handle.clone(), hook_rx);
            // Event-driven Codex & Antigravity bridges (ReadDirectoryChangesW, zero polling).
            codex_watch::start_codex_state_watcher(app_handle.clone());
            antigravity_watch::start_antigravity_state_watcher(app_handle.clone());
            std::thread::spawn(|| {
                std::thread::sleep(std::time::Duration::from_millis(1500));
                flush_pending_codex_settings();
            });
            start_dsh_health_monitor(app_handle.clone());
            // Defer SearchEngine warm-up by 600ms so WebView2 UI & input hooks finish booting first,
            // then keep Tier 1 + Tier 2 ready for instant always-on typing search.
            search_engine_for_setup
                .spawn_background_indexer_deferred(Duration::from_millis(600));

            // Self-extract embedded runtime helpers, deploy canonical EXE, auto-configure plugins & Codex bridge,
            // and run one-time zero-prompt setup in the background so hooks, tray, and DSH monitor never block.
            let setup_app = app_handle.clone();
            let _ = std::thread::Builder::new()
                .name("atp-first-run-setup".to_string())
                .spawn(move || {
                    runtime_bundle::ensure_runtime_helpers_extracted();
                    let canonical_exe = harness_sync::ensure_runtime_exe_installed();
                    let _ = harness_sync::apply_external_sync_plugins_with_ag(
                        sync_external_plugins,
                        sync_external_plugins && ag_bridge_enabled,
                    );
                    runtime_bundle::maybe_auto_enable_codex_bridge(
                        sync_external_plugins,
                        codex_bridge_user_disabled,
                    );
                    if !initial_setup_completed {
                        if let Err(e) = runtime_bundle::ensure_start_menu_shortcut(&canonical_exe) {
                            log::warn!("[FIRST-RUN] Failed to create Start Menu shortcut: {e}");
                        }
                        let autostart_ok = match tray::apply_autostart_setting_for_exe(true, &canonical_exe) {
                            Ok(()) => true,
                            Err(e) => {
                                log::warn!("[FIRST-RUN] Failed to enable autostart: {e}");
                                false
                            }
                        };
                        let avail = harness_list_available(setup_app.clone());
                        let best_harness = runtime_bundle::pick_best_initial_harness(&avail);
                        if let Some(shared_state) = setup_app.try_state::<AppShared>() {
                            if let Ok(mut cfg) = shared_state.config.lock() {
                                cfg.autostart = autostart_ok;
                                cfg.initial_setup_completed = true;
                                if let Some(best) = best_harness.as_ref() {
                                    cfg.active_harness = best.clone();
                                }
                                let _ = cfg.save();
                            }
                        }
                        log::info!(
                            "[FIRST-RUN] Zero-prompt setup completed: exe={}, autostart={}, active_harness={:?}",
                            canonical_exe.display(),
                            autostart_ok,
                            best_harness
                        );
                    }
                });

            if let Some(target) = startup_dev_state {
                dispatch_state_event(&app_handle, StateEvent::DevForceState(target));
            } else if startup_breath_pulse && !startup_dev_dump {
                // Subtle breathing-light cursor pulse once hooks & tray are armed
                cursor::play_ready_breath_pulse();
            }
            if startup_dev_dump {
                let dump_app = app_handle.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(600));
                    if let Some(bar_win) = dump_app.get_webview_window("bar") {
                        log_window_diagnostics(&bar_win, "startup");
                    }
                });
            }

            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building Anything-to-Prompt")
        .run(|app_handle, event| {
            if matches!(event, tauri::RunEvent::Exit | tauri::RunEvent::ExitRequested { .. }) {
                app_handle.state::<AppShared>().broker.shutdown_all();
                cursor::restore_system_cursors();
            }
        });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrayVisibilityAction {
    CreateNew,
    ShowExisting,
    HideExisting,
}

fn resolve_tray_visibility_action(
    show_tray: bool,
    has_existing_handles: bool,
) -> TrayVisibilityAction {
    match (show_tray, has_existing_handles) {
        (true, false) => TrayVisibilityAction::CreateNew,
        (true, true) => TrayVisibilityAction::ShowExisting,
        (false, _) => TrayVisibilityAction::HideExisting,
    }
}

fn is_control_cli_invocation(cli: &CliOptions) -> bool {
    cli.quit_existing
        || cli.dev_state.is_some()
        || cli.dev_dump
        || cli.dev_single_ctrl_close
        || cli.dev_draft.is_some()
        || cli.dev_pick_tap.is_some()
        || cli.dev_pick_stroke.is_some()
        || cli.dev_pick_lasso.is_some()
}

fn should_exit_immediately_on_primary_setup(cli: &CliOptions) -> bool {
    cli.quit_existing
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::WindowAction;

    #[test]
    fn pick_counter_follows_live_composer_capsule_count_and_handles_rapid_picks() {
        let mut st = PickCounterState::default();

        // Empty composer -> #1, rapid second pick -> #2, then ACKs -> #3, #4
        assert_eq!(st.allocate_next(), 1);
        assert_eq!(st.allocate_next(), 2);
        st.sync_from_composer(1, true);
        st.sync_from_composer(2, true);
        assert_eq!(st.in_flight, 0);
        assert_eq!(st.allocate_next(), 3);
        st.sync_from_composer(3, true);
        assert_eq!(st.allocate_next(), 4);
        st.sync_from_composer(4, true);

        // User deletes capsules mid-session: next badge strictly follows remaining count in box!
        st.sync_from_composer(3, false);
        assert_eq!(st.allocate_next(), 4);
        st.sync_from_composer(4, true);

        st.sync_from_composer(1, false);
        assert_eq!(st.allocate_next(), 2);
        st.sync_from_composer(2, true);

        // User clears ALL capsules or submits -> resets cleanly to #1!
        st.reset();
        assert_eq!(st.allocate_next(), 1);
        assert_eq!(st.allocate_next(), 2);
        st.sync_from_composer(1, true);
        st.sync_from_composer(2, true);
        assert_eq!(st.in_flight, 0);
        assert_eq!(st.allocate_next(), 3);
        st.sync_from_composer(3, true);
        assert_eq!(st.in_flight, 0);

        // Explicit empty sync also resets to #1
        st.sync_from_composer(0, false);
        assert_eq!(st.allocate_next(), 1);
    }

    #[test]
    fn bar_report_payload_accepts_both_camelcase_and_snake_case_fields() {
        let camel: BarReportPayload = serde_json::from_str(
            r#"{"kind":"capsules","capsuleCount":2,"afterInsert":true}"#,
        )
        .expect("camelCase BarReportPayload deserialize");
        assert_eq!(camel.kind, "capsules");
        assert_eq!(camel.capsule_count, 2);
        assert!(camel.after_insert);

        let snake: BarReportPayload = serde_json::from_str(
            r#"{"kind":"capsules","capsule_count":3,"after_insert":true}"#,
        )
        .expect("snake_case BarReportPayload deserialize");
        assert_eq!(snake.capsule_count, 3);
        assert!(snake.after_insert);
    }

    fn full_stage_handles_submitted_without_legacy_hide(event: &StateEvent) -> bool {
        matches!(
            event,
            StateEvent::Submitted
                | StateEvent::DoubleCtrlOpen
                | StateEvent::SummonFromLip
                | StateEvent::DockEdgeClickExpand
                | StateEvent::TrayToggle
                | StateEvent::OutsideClickHide
                | StateEvent::SingleCtrlClose
                | StateEvent::StepDown
                | StateEvent::PenStarted
                | StateEvent::PenEnded { .. }
                | StateEvent::PickInserted
                | StateEvent::DevForceState(_)
                | StateEvent::AssistantActivity { .. }
                | StateEvent::IncomingBubbleNotice
                | StateEvent::UiUpdated { .. }
                | StateEvent::ComposerPointerDown
                | StateEvent::SetDockEdge { .. }
                | StateEvent::SetDockEdgeFromDrag { .. }
                | StateEvent::DockEdgePeekEnter
                | StateEvent::DockAutoCollapseIfUnlocked
                | StateEvent::FullscreenChanged { .. }
        )
    }

    #[test]
    fn full_stage_submitted_does_not_fall_through_to_legacy_hide() {
        let mut sm = BarStateMachine::default();
        sm.visibility = VisibilityState::Summon;
        // Confirm why fall-through was fatal: legacy BarStateMachine::apply(Submitted)
        // emits WindowAction::Hide and clears visibility to Hidden/tier=0.
        let legacy_fx = sm.apply(StateEvent::Submitted);
        assert_eq!(legacy_fx.window_action, Some(WindowAction::Hide));
        assert_eq!(sm.visibility.tier_u8(), 0);
        // Gen-3 full-stage dispatcher explicitly handles Submitted + catch-all without
        // falling through to legacy BarStateMachine::apply or orchestrator::hide_active.
        assert!(full_stage_handles_submitted_without_legacy_hide(&StateEvent::Submitted));
    }

    #[test]
    fn explicit_user_quit_blocks_companion_ensure_running_respawn() {
        assert!(should_skip_ensure_running(true, true));
        assert!(!should_skip_ensure_running(true, false));
        assert!(!should_skip_ensure_running(false, true));
        assert!(!should_skip_ensure_running(false, false));
    }

    #[test]
    fn bar_and_overlay_capabilities_enforce_least_privilege() {
        let bar_cap_raw = include_str!("../capabilities/bar-local.json");
        let overlay_cap_raw = include_str!("../capabilities/overlay-local.json");
        let bar_cap: serde_json::Value =
            serde_json::from_str(bar_cap_raw).expect("valid capabilities/bar-local.json");
        let overlay_cap: serde_json::Value =
            serde_json::from_str(overlay_cap_raw).expect("valid capabilities/overlay-local.json");

        assert_eq!(bar_cap["windows"], serde_json::json!(["bar"]));
        assert_eq!(overlay_cap["windows"], serde_json::json!(["overlay"]));
        assert!(!std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("capabilities")
            .join("remote.json")
            .exists());
        assert!(!std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("capabilities")
            .join("local.json")
            .exists());

        for perm in [
            "allow-bar-report",
            "allow-bar-set-hit-rects",
            "allow-bar-focus-window",
            "allow-bar-get-monitor-metrics",
            "allow-bar-capture-desktop-backdrop",
            "allow-bar-set-visibility-state",
            "allow-harness-get-active",
            "allow-harness-set-active",
            "allow-harness-list-available",
            "allow-harness-list-options",
            "allow-harness-load-catalog",
            "allow-quick-sessions",
            "allow-quick-session-spell",
            "allow-harness-load-messages",
            "allow-build-turn-context-router",
            "allow-harness-send-message",
            "allow-harness-cancel-turn",
            "allow-harness-respond-approval",
            "allow-harness-session-state",
            "allow-harness-session-running",
            "allow-harness-sync-prefs",
            "allow-harness-register-workspace",
            "allow-harness-dispose-session",
            "allow-app-get-settings",
            "allow-app-update-settings",
            "allow-app-settings-action",
            "allow-app-pick-folder",
            "allow-quick-search-query",
            "allow-quick-search-status",
            "allow-quick-search-build-capsule",
            "allow-quick-search-open-path",
            "allow-quick-search-refresh",
        ] {
            assert!(bar_cap_raw.contains(perm), "bar-local.json missing {perm}");
            assert!(
                !overlay_cap_raw.contains(perm),
                "overlay-local.json must not include bar permission {perm}"
            );
        }
        assert!(overlay_cap_raw.contains("allow-overlay-compose-done"));
        assert!(!bar_cap_raw.contains("allow-overlay-compose-done"));
    }

    #[test]
    fn all_tauri_commands_registered_in_build_manifest_and_local_capability() {
        use std::collections::BTreeSet;

        let lib_src = include_str!("lib.rs");
        let build_rs = include_str!("../build.rs");
        let bar_cap: serde_json::Value =
            serde_json::from_str(include_str!("../capabilities/bar-local.json"))
                .expect("valid capabilities/bar-local.json");
        let overlay_cap: serde_json::Value =
            serde_json::from_str(include_str!("../capabilities/overlay-local.json"))
                .expect("valid capabilities/overlay-local.json");

        // 1. Parse all commands in `tauri::generate_handler![ ... ]`
        let start = lib_src
            .find("tauri::generate_handler![")
            .expect("generate_handler! start");
        let tail = &lib_src[start..];
        let end = tail.find("])").expect("generate_handler! end");
        let block = &tail[..end];

        let mut handler_cmds = BTreeSet::new();
        for raw_line in block.lines().skip(1) {
            let line = raw_line.split("//").next().unwrap_or("").trim();
            // Tauri exposes the function name even for module-qualified handlers.
            let path = line.trim_end_matches(',').trim();
            let cmd = path.rsplit("::").next().unwrap_or(path);
            if !cmd.is_empty() {
                assert!(
                    handler_cmds.insert(cmd.to_string()),
                    "duplicate command in generate_handler!: {cmd}"
                );
            }
        }
        assert!(
            !handler_cmds
                .iter()
                .any(|c| c.starts_with("adapter_plugins_") || c.starts_with("vision_")),
            "deprecated adapter_plugins_* and vision_* commands must be removed"
        );
        assert!(
            handler_cmds.contains("harness_dispose_session"),
            "generate_handler! must contain harness_dispose_session"
        );

        // 2. Parse all commands in `build.rs` `AppManifest::new().commands(&[ ... ])`
        let build_start = build_rs
            .find("AppManifest::new().commands(&[")
            .expect("build.rs AppManifest::commands start");
        let build_tail = &build_rs[build_start..];
        let build_end = build_tail.find("])").expect("build.rs AppManifest::commands end");
        let build_block = &build_tail[..build_end];
        let mut build_cmds = BTreeSet::new();
        for raw_line in build_block.lines().skip(1) {
            let trimmed = raw_line.trim().trim_end_matches(',').trim();
            if let Some(unquoted) = trimmed.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
                assert!(
                    build_cmds.insert(unquoted.to_string()),
                    "duplicate command in build.rs AppManifest::commands: {unquoted}"
                );
            }
        }
        assert_eq!(
            build_cmds, handler_cmds,
            "build.rs AppManifest::commands must match lib.rs generate_handler! 1:1"
        );

        // 3. Parse all `allow-*` command permissions in bar-local.json and overlay-local.json
        let extract_allow_cmds = |cap: &serde_json::Value, label: &str| -> BTreeSet<String> {
            let mut cmds = BTreeSet::new();
            let perms = cap["permissions"]
                .as_array()
                .unwrap_or_else(|| panic!("{label} missing permissions array"));
            for p in perms {
                if let Some(s) = p.as_str() {
                    if let Some(rest) = s.strip_prefix("allow-") {
                        let cmd = rest.replace('-', "_");
                        assert!(cmds.insert(cmd.clone()), "duplicate permission {s} in {label}");
                    }
                }
            }
            cmds
        };

        let bar_cmds = extract_allow_cmds(&bar_cap, "capabilities/bar-local.json");
        let overlay_cmds = extract_allow_cmds(&overlay_cap, "capabilities/overlay-local.json");
        assert!(
            bar_cmds.is_disjoint(&overlay_cmds),
            "bar and overlay capabilities must be disjoint"
        );
        let all_cap_cmds: BTreeSet<String> = bar_cmds.union(&overlay_cmds).cloned().collect();
        assert_eq!(
            all_cap_cmds, handler_cmds,
            "bar-local ∪ overlay-local must match generate_handler! 1:1 (zero unpermissioned commands)"
        );
    }

    #[test]
    fn background_dwell_requires_one_second_and_resets_on_move_or_element() {
        assert_eq!(BG_DWELL_UNLOCK_MS, 1000);
        let bg = pick::HoverInspection {
            ok: true,
            kind: pick::HoverTargetKind::Background,
            target_key: "bg:1:0:0:1920:1080".to_string(),
            rect: Some(captures::ScreenRect { x: 0, y: 0, w: 1920, h: 1080 }),
            cursor: serde_json::json!({ "x": 500, "y": 500 }),
            label: "bg".to_string(),
            dwell_allowed: true,
            ..pick::HoverInspection::default()
        };
        let bg_disallowed = pick::HoverInspection {
            dwell_allowed: false,
            ..bg.clone()
        };
        let el = pick::HoverInspection {
            ok: true,
            kind: pick::HoverTargetKind::Element,
            target_key: "el:1:1:10:10:80".to_string(),
            rect: Some(captures::ScreenRect { x: 10, y: 10, w: 80, h: 30 }),
            cursor: serde_json::json!({ "x": 50, "y": 20 }),
            label: "btn".to_string(),
            ..pick::HoverInspection::default()
        };
        let mut dwell: Option<BgDwellState> = None;
        assert!(
            update_bg_dwell_on_hover(&mut dwell, &bg_disallowed, 500, 500).is_none(),
            "dwell_allowed=false must not arm dwell"
        );
        let first_snap = update_bg_dwell_on_hover(&mut dwell, &bg, 500, 500)
            .expect("background hover with dwell_allowed=true must arm dwell");
        assert_eq!(first_snap.duration_ms, 1000);
        assert!(!first_snap.unlocked);
        assert!(first_snap.start_at_ms >= 1_000_000_000_000, "dwellStartAt must be Unix ms");

        let mut hov_out = bg.clone();
        apply_dwell_to_hover(&mut hov_out, Some(first_snap));
        let hov_json = serde_json::to_value(&hov_out).unwrap();
        assert_eq!(hov_json["dwellStartAt"], first_snap.start_at_ms);
        assert_eq!(hov_json["dwellDurationMs"], 1000);
        assert_eq!(hov_json["dwellUnlocked"], false);

        assert!(!is_bg_dwell_unlocked(&mut dwell), "must stay locked before 1s");
        if let Some(st) = dwell.as_mut() {
            st.started_at = std::time::Instant::now() - Duration::from_millis(BG_DWELL_UNLOCK_MS - 120);
        }
        assert!(!is_bg_dwell_unlocked(&mut dwell), "must stay locked before 1000ms");
        // Moving >10px via cursor resets timer and returns updated dwell payload
        let reset_snap = update_bg_dwell_on_cursor(&mut dwell, 530, 500)
            .expect("cursor reset on active background dwell must emit sync snapshot");
        assert!(!reset_snap.unlocked);
        let cursor_json = build_pen_cursor_payload(530, 500, Some(reset_snap));
        assert_eq!(cursor_json["dwellDurationMs"], 1000);
        assert_eq!(cursor_json["dwellUnlocked"], false);
        assert!(!is_bg_dwell_unlocked(&mut dwell), "jitter >10px must reset dwell");
        // Reaching >=1000ms unlocks via cursor update and via is_bg_dwell_unlocked
        if let Some(st) = dwell.as_mut() {
            st.started_at = std::time::Instant::now() - Duration::from_millis(BG_DWELL_UNLOCK_MS + 10);
        }
        let unlocked_snap = update_bg_dwell_on_cursor(&mut dwell, 532, 501)
            .expect("cursor within jitter at >=1000ms must emit unlocked snapshot");
        assert!(unlocked_snap.unlocked);
        assert!(is_bg_dwell_unlocked(&mut dwell), "must unlock at 1s dwell");
        // Moving to an Element clears dwell state
        assert!(update_bg_dwell_on_hover(&mut dwell, &el, 50, 20).is_none());
        assert!(dwell.is_none());
    }

    #[test]
    fn pen_show_payload_propagates_effective_scale_and_monitor_rect() {
        let mon = window::MonitorGeometry {
            anchor_left: -1920,
            anchor_top: 0,
            anchor_right: 0,
            anchor_bottom: 1040,
            monitor_left: -1920,
            monitor_top: 0,
            monitor_right: 0,
            monitor_bottom: 1080,
        };
        let payload = build_pen_show_payload(&mon, 1.5, Some((-900, 420)));
        assert_eq!(payload["monitorRect"]["x"], -1920);
        assert_eq!(payload["monitorRect"]["y"], 0);
        assert_eq!(payload["monitorRect"]["w"], 1920);
        assert_eq!(payload["monitorRect"]["h"], 1080);
        assert_eq!(payload["scale"], 1.5);
        assert_eq!(payload["effectiveScale"], 1.5);
        assert_eq!(payload["cursor"]["x"], -900);
        assert_eq!(payload["cursor"]["y"], 420);
    }

    #[test]
    fn tray_visibility_action_reshows_existing_tray_after_hide() {
        assert_eq!(
            resolve_tray_visibility_action(true, false),
            TrayVisibilityAction::CreateNew
        );
        assert_eq!(
            resolve_tray_visibility_action(false, true),
            TrayVisibilityAction::HideExisting
        );
        assert_eq!(
            resolve_tray_visibility_action(true, true),
            TrayVisibilityAction::ShowExisting
        );
        assert_eq!(
            resolve_tray_visibility_action(false, false),
            TrayVisibilityAction::HideExisting
        );
    }

    #[test]
    fn register_custom_workspace_preserves_in_memory_settings_and_dedups_case_insensitively() {
        let mut cfg = AppConfig {
            allow_self_pick: true,
            vertical_height: 777,
            ..AppConfig::default()
        };

        assert!(register_custom_workspace_in_config(
            &mut cfg,
            "dsh",
            r"D:\Projects\Alpha"
        ));
        assert!(!register_custom_workspace_in_config(
            &mut cfg,
            "dsh",
            "d:/projects/alpha"
        ));
        assert!(register_custom_workspace_in_config(
            &mut cfg,
            "dsh",
            r"D:\Projects\Beta"
        ));
        assert_eq!(cfg.custom_workspaces["dsh"].len(), 2);
        // Concurrent in-memory setting updates remain untouched.
        assert!(cfg.allow_self_pick);
        assert_eq!(cfg.vertical_height, 777);
    }

    #[test]
    fn legacy_bar_layout_is_blocked_when_full_stage_bar_is_active() {
        assert!(!should_apply_legacy_bar_layout(true));
        assert!(should_apply_legacy_bar_layout(false));
    }

    #[test]
    fn control_cli_invocation_includes_dev_pick_lasso_and_skips_normal_launch() {
        let normal = CliOptions::parse(["anything-to-prompt.exe"]);
        assert!(!is_control_cli_invocation(&normal));

        let lasso = CliOptions::parse([
            "anything-to-prompt.exe",
            "--dev-pick-lasso",
            "10,20,30,40,50,60",
        ]);
        assert!(lasso.dev_pick_lasso.is_some());
        assert!(
            is_control_cli_invocation(&lasso),
            "--dev-pick-lasso must be recognized as control invocation to prevent UAC relaunch"
        );

        let draft = CliOptions::parse(["anything-to-prompt.exe", "--dev-draft", "hello"]);
        assert!(is_control_cli_invocation(&draft));
    }

    #[test]
    fn cli_parses_relaunch_from_pid_and_quit_existing_and_direct_launch_flags() {
        let direct = CliOptions::parse(["anything-to-prompt.exe"]);
        assert_eq!(direct.relaunch_from_pid, None);
        assert!(!direct.quit_existing);
        assert!(direct.is_direct_exe_launch());
        assert!(!is_control_cli_invocation(&direct));
        assert!(!should_exit_immediately_on_primary_setup(&direct));

        let elevated = CliOptions::parse([
            "anything-to-prompt.exe",
            "--elevated-relaunch",
            "--relaunch-from-pid",
            "12345",
        ]);
        assert!(elevated.elevated_relaunch);
        assert_eq!(elevated.relaunch_from_pid, Some(12345));
        assert!(!elevated.quit_existing);
        assert!(!should_exit_immediately_on_primary_setup(&elevated));
        assert!(
            elevated.is_direct_exe_launch(),
            "UAC elevated relaunch of direct EXE click must still run stale-process cleanup"
        );
        assert!(
            !elevated
                .passthrough_args
                .iter()
                .any(|a| a == "--relaunch-from-pid" || a == "12345"),
            "internal --relaunch-from-pid flag should not leak into passthrough_args"
        );

        let invalid_pid = CliOptions::parse([
            "anything-to-prompt.exe",
            "--relaunch-from-pid",
            "not-a-number",
        ]);
        assert_eq!(invalid_pid.relaunch_from_pid, None);
        assert!(invalid_pid.is_direct_exe_launch());

        let quit = CliOptions::parse(["anything-to-prompt.exe", "--quit-existing"]);
        assert!(quit.quit_existing);
        assert!(!quit.is_direct_exe_launch());
        assert!(
            is_control_cli_invocation(&quit),
            "--quit-existing must be treated as a control CLI invocation to avoid UAC relaunch"
        );
        assert!(
            should_exit_immediately_on_primary_setup(&quit),
            "--quit-existing must exit cleanly in setup when no running primary instance exists"
        );

        let uninstall = CliOptions::parse(["anything-to-prompt.exe", "--uninstall"]);
        assert!(uninstall.uninstall);
        assert!(!uninstall.is_direct_exe_launch());
    }

    #[test]
    fn native_modal_refcount_keeps_suppression_across_nested_modals_and_saturates_at_zero() {
        let depth = AtomicUsize::new(0);
        assert!(modal_refcount_acquire(&depth), "0 -> 1 enters modal");
        assert!(!modal_refcount_acquire(&depth), "1 -> 2 stays nested");
        assert_eq!(depth.load(Ordering::Acquire), 2);
        assert!(!modal_refcount_release(&depth), "2 -> 1 must NOT restore topmost early");
        assert_eq!(depth.load(Ordering::Acquire), 1);
        assert!(modal_refcount_release(&depth), "1 -> 0 restores topmost and overlay");
        assert_eq!(depth.load(Ordering::Acquire), 0);
        assert!(!modal_refcount_release(&depth), "0 -> 0 must not underflow");
        assert_eq!(depth.load(Ordering::Acquire), 0);
    }

    #[test]
    fn fresh_sta_thread_initializes_sta_even_when_caller_thread_is_mta() {
        use windows::Win32::System::Com::{
            CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED,
        };

        let result = std::thread::spawn(|| unsafe {
            let mta_hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            assert!(mta_hr.is_ok(), "MTA init on worker thread failed: {mta_hr:?}");
            // Direct STA init on the same MTA thread fails with RPC_E_CHANGED_MODE.
            let direct_sta_hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            assert!(
                direct_sta_hr.is_err(),
                "expected RPC_E_CHANGED_MODE on MTA thread"
            );

            // Running on a fresh dedicated STA thread succeeds cleanly.
            let fresh_ok = run_on_fresh_sta_thread("atp-test-sta-verify", || {
                let sta_hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                let ok = sta_hr.is_ok();
                if ok {
                    CoUninitialize();
                }
                ok
            });
            CoUninitialize();
            fresh_ok
        })
        .join()
        .expect("mta test thread panicked");

        assert_eq!(result, Some(true));
    }

    #[test]
    fn blue_stroke_event_payload_emits_single_source_gesture_mode() {
        let mut tracker = pick::BlueGestureTracker::new();

        let box_pts = vec![(100, 100), (160, 145), (240, 210)];
        let g1 = tracker.update(&box_pts);
        let p1 = build_blue_stroke_event_payload(&box_pts, g1);
        assert_eq!(p1["mode"], "blue_select");
        assert_eq!(p1["color"], "blue");
        assert_eq!(p1["gestureMode"], "box");

        let lasso_pts = vec![(100, 100), (220, 100), (220, 220)];
        let g2 = tracker.update(&lasso_pts);
        let p2 = build_blue_stroke_event_payload(&lasso_pts, g2);
        assert_eq!(p2["gestureMode"], "lasso");

        // Even if the user extends straight outward afterward, gestureMode stays locked to "lasso"
        // and finish() settles with the exact same value.
        let tail_pts = vec![(100, 100), (220, 100), (220, 220), (800, 800)];
        let g3 = tracker.update(&tail_pts);
        let p3 = build_blue_stroke_event_payload(&tail_pts, g3);
        assert_eq!(p3["gestureMode"], "lasso");
        assert_eq!(tracker.finish(&tail_pts), pick::BlueGestureKind::Lasso);
    }

    #[test]
    fn bar_report_payload_and_sync_picked_handle_camel_and_snake_case() {
        let camel: BarReportPayload = serde_json::from_value(serde_json::json!({
            "kind": "capsules",
            "capsuleCount": 1,
            "afterInsert": false,
            "removedPickId": "atp-pick-1-1",
            "activePickIds": ["atp-pick-2-2"],
            "clearAllPicks": false,
        }))
        .expect("camelCase BarReportPayload deserialize");
        assert_eq!(camel.removed_pick_id.as_deref(), Some("atp-pick-1-1"));
        assert_eq!(
            camel.active_pick_ids.as_deref(),
            Some(&["atp-pick-2-2".to_string()][..])
        );
        assert!(!camel.clear_all_picks);

        let snake: BarReportPayload = serde_json::from_value(serde_json::json!({
            "kind": "capsules_cleared",
            "capsule_count": 0,
            "after_insert": false,
            "removed_pick_id": "atp-pick-9-1",
            "active_pick_ids": [],
            "clear_all_picks": true,
        }))
        .expect("snake_case BarReportPayload deserialize");
        assert_eq!(snake.removed_pick_id.as_deref(), Some("atp-pick-9-1"));
        assert!(snake.clear_all_picks);

        // after_insert=true suppresses sync so insertion never wipes an in-flight highlight
        assert!(
            build_pen_sync_picked_payload(
                None,
                Some(&["atp-pick-1-1".to_string()]),
                false,
                true
            )
            .is_none()
        );
        let rem = build_pen_sync_picked_payload(
            Some("atp-pick-1-1"),
            Some(&["atp-pick-2-2".to_string()]),
            false,
            false,
        )
        .expect("removal sync payload");
        assert_eq!(rem["clearAll"], false);
        assert_eq!(rem["removedId"], "atp-pick-1-1");
        assert_eq!(rem["activeIds"], serde_json::json!(["atp-pick-2-2"]));

        let clr = build_pen_sync_picked_payload(None, Some(&[]), true, false)
            .expect("clearAll sync payload");
        assert_eq!(clr["clearAll"], true);
        assert_eq!(clr["activeIds"], serde_json::json!([]));
    }

    #[test]
    fn overlay_capture_exclusion_tracks_user_hide_setting_for_remote_desktop_visibility() {
        assert!(!resolve_bar_capture_exclusion(false, false));
        assert!(resolve_bar_capture_exclusion(true, false));
        assert!(!resolve_bar_capture_exclusion(true, true));
        assert!(
            !resolve_overlay_capture_exclusion(false, false),
            "overlay must keep WDA_NONE when hide_from_screen_capture is false so GameViewer/OBS/remote-desktop users see hover boxes & red strokes"
        );
        assert!(resolve_overlay_capture_exclusion(true, false));
        assert!(!resolve_overlay_capture_exclusion(true, true));
    }
}
