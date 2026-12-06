use crate::captures::ScreenRect;
use crate::pick::hitmap;
use crate::pick::probe;
use crate::pick::profile::{
    self, enforce_hard_invariants, get_persisted_profile, is_builtin_uia_preferred,
    is_known_profile, normalize_exe_key, save_learned_profile, GroundingLayer, UiaPolicy,
};
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use windows::Win32::Foundation::HWND;

const HEAL_COOLDOWN: Duration = Duration::from_secs(30);
const JITTER_WINDOW: Duration = Duration::from_millis(450);
const REJECT_WINDOW: Duration = Duration::from_secs(20);

/// Consecutive slow UIA queries required before activating session backoff (relaxed from 2 -> 5).
pub const UIA_SLOW_TRIGGER_COUNT: u32 = 5;
/// Exponential session backoff schedule in seconds: 15s -> 30s -> 60s (capped).
pub const BACKOFF_SCHEDULE_SECS: [u64; 3] = [15, 30, 60];
/// Consecutive healthy UIA probe responses required to fully clear session backoff.
pub const RECOVERY_HEALTHY_STREAK: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BackoffPhase {
    /// Normal operation with no active session-level step-down.
    #[default]
    Active,
    /// Temporary in-memory cooldown (15s -> 30s -> 60s); never persisted to disk.
    CoolingDown,
    /// Cooldown elapsed; allowing an automatic UIA probe to verify recovery.
    Probing,
}

#[derive(Debug, Clone, Default)]
pub struct SessionBackoffState {
    pub phase: BackoffPhase,
    /// 0 = none, 1 = 15s, 2 = 30s, 3 = 60s (capped).
    pub backoff_level: u8,
    pub backoff_until: Option<Instant>,
    pub consecutive_healthy: u32,
    pub last_trigger: Option<HealTrigger>,
    pub override_uia_policy: Option<UiaPolicy>,
    pub override_preferred_layers: Option<Vec<GroundingLayer>>,
    pub notes: String,
    pub probe_started_at: Option<Instant>,
}

pub fn backoff_duration_for_level(level: u8) -> Duration {
    match level {
        0 => Duration::ZERO,
        1 => Duration::from_secs(BACKOFF_SCHEDULE_SECS[0]),
        2 => Duration::from_secs(BACKOFF_SCHEDULE_SECS[1]),
        _ => Duration::from_secs(BACKOFF_SCHEDULE_SECS[2]),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HealTrigger {
    UiaSlowOrStall,
    GiantBoxMonolith,
    HoverRectFlicker,
    UserRejection,
}

impl HealTrigger {
    pub fn reason_code(self) -> &'static str {
        match self {
            HealTrigger::UiaSlowOrStall => "uia_slow_or_stall",
            HealTrigger::GiantBoxMonolith => "giant_box_monolith",
            HealTrigger::HoverRectFlicker => "hover_rect_flicker",
            HealTrigger::UserRejection => "user_rejection",
        }
    }
}

#[derive(Debug, Default)]
struct AppRuntimeHealth {
    consecutive_slow_uia: u32,
    consecutive_giant_box: u32,
    last_cursor: Option<(i32, i32)>,
    last_rect: Option<ScreenRect>,
    last_hover_at: Option<Instant>,
    jitter_hits: u32,
    rejection_times: Vec<Instant>,
    last_healed_at: Option<Instant>,
    backoff: SessionBackoffState,
}

#[derive(Default)]
struct SelfHealState {
    health: HashMap<String, AppRuntimeHealth>,
    onboarding_in_flight: HashSet<String>,
}

static SELF_HEAL: OnceLock<Mutex<SelfHealState>> = OnceLock::new();

fn state_lock() -> &'static Mutex<SelfHealState> {
    SELF_HEAL.get_or_init(|| Mutex::new(SelfHealState::default()))
}

pub fn emit_status_hint(
    app: &AppHandle,
    text: &str,
    cursor: Option<(i32, i32)>,
    phase: &str,
    duration_ms: u64,
) {
    if let Some(ov) = app.get_webview_window("overlay") {
        let cur = cursor.map(|(x, y)| serde_json::json!({ "x": x, "y": y }));
        let _ = ov.emit(
            "pen:status_hint",
            serde_json::json!({
                "text": text,
                "cursor": cur,
                "phase": phase,
                "durationMs": duration_ms,
            }),
        );
    }
}

/// First-time onboarding for an unknown application:
/// Shows a lightweight cursor-adjacent pill ("正在熟悉此软件界面…") while probing Win32/MSAA/watchdog-UIA
/// on a background thread and persisting the learned `AppUiProfile`. Never blocks the hover loop.
pub fn maybe_trigger_first_time_onboarding(
    app: &AppHandle,
    root_hwnd: HWND,
    exe_name: &str,
    cursor: (i32, i32),
) {
    let key = normalize_exe_key(exe_name);
    if key.is_empty() || is_known_profile(&key) {
        return;
    }

    let should_start = {
        let Ok(mut st) = state_lock().lock() else {
            return;
        };
        if st.onboarding_in_flight.contains(&key) {
            false
        } else {
            st.onboarding_in_flight.insert(key.clone());
            true
        }
    };
    if !should_start {
        return;
    }

    emit_status_hint(app, "正在熟悉此软件界面…", Some(cursor), "working", 2600);

    let app_clone = app.clone();
    let hwnd_raw = root_hwnd.0 as isize;
    let key_clone = key.clone();
    let _ = std::thread::Builder::new()
        .name(format!("atp-onboard-{key_clone}"))
        .spawn(move || {
            let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
            let report = probe::probe_window(hwnd, &key_clone, Some(cursor));
            let _ = save_learned_profile(report.synthesized_profile);
            hitmap::invalidate_all_hitmaps();
            emit_status_hint(&app_clone, "已熟悉此软件界面", Some(cursor), "done", 900);
            if let Ok(mut st) = state_lock().lock() {
                st.onboarding_in_flight.remove(&key_clone);
            }
        });
}

/// Returns a snapshot of the current in-memory `SessionBackoffState` for `exe_name`.
pub fn get_session_backoff_state(exe_name: &str) -> SessionBackoffState {
    let key = normalize_exe_key(exe_name);
    if key.is_empty() {
        return SessionBackoffState::default();
    }
    state_lock()
        .lock()
        .ok()
        .and_then(|st| st.health.get(&key).map(|h| h.backoff.clone()))
        .unwrap_or_default()
}

/// Applies any active in-memory session backoff overlay onto `prof` at timestamp `now`.
/// Automatically advances an expired `CoolingDown` window into `Probing` so UIA is re-enabled
/// for recovery verification. Never writes to disk.
pub fn apply_session_backoff_overlay(
    exe_key: &str,
    prof: &mut profile::AppUiProfile,
    now: Instant,
) {
    if exe_key.is_empty() {
        return;
    }
    let Ok(mut st) = state_lock().lock() else {
        return;
    };
    let Some(h) = st.health.get_mut(exe_key) else {
        return;
    };
    let b = &mut h.backoff;
    if b.phase == BackoffPhase::CoolingDown {
        if let Some(until) = b.backoff_until {
            if now >= until {
                b.phase = BackoffPhase::Probing;
                b.probe_started_at = Some(now);
            }
        }
    }
    if b.phase != BackoffPhase::CoolingDown {
        return;
    }
    if let Some(policy) = b.override_uia_policy {
        if !(is_builtin_uia_preferred(exe_key) && policy == UiaPolicy::Forbidden) {
            prof.uia_policy = policy;
        }
    }
    if let Some(ref layers) = b.override_preferred_layers {
        prof.preferred_layers = layers.clone();
    }
    if !b.notes.is_empty() {
        prof.notes = b.notes.clone();
    }
}

/// Applies an in-memory exponential session step-down at timestamp `now`.
/// NEVER persists `UiaPolicy::Forbidden` or any degraded profile to disk, and NEVER downgrades
/// builtin `UiaPolicy::Preferred` applications to `UiaPolicy::Forbidden`.
pub fn apply_heal_step_down_at(
    exe_name: &str,
    trigger: HealTrigger,
    now: Instant,
) -> Option<profile::AppUiProfile> {
    let key = normalize_exe_key(exe_name);
    if key.is_empty() {
        return None;
    }
    let base = get_persisted_profile(&key);
    let builtin_preferred = is_builtin_uia_preferred(&key);

    if base.uia_policy == UiaPolicy::Forbidden && trigger == HealTrigger::UiaSlowOrStall {
        return None;
    }
    if trigger == HealTrigger::HoverRectFlicker && base.uia_policy == UiaPolicy::Preferred {
        // Never downgrade native UIA-preferred modern apps (Electron / IDE / Browser / Office)
        // off UIA because moving between adjacent DOM text/chips naturally changes rect sizes!
        return None;
    }

    let updated_prof = {
        let Ok(mut st) = state_lock().lock() else {
            return None;
        };
        let h = st.health.entry(key.clone()).or_default();
        let next_level = h
            .backoff
            .backoff_level
            .saturating_add(1)
            .min(BACKOFF_SCHEDULE_SECS.len() as u8);
        let cooldown = backoff_duration_for_level(next_level);

        let current_first_layer = h
            .backoff
            .override_preferred_layers
            .as_ref()
            .and_then(|v| v.first().copied())
            .or_else(|| base.preferred_layers.first().copied());

        let (override_policy, override_layers, notes) = match trigger {
            HealTrigger::UiaSlowOrStall => {
                if builtin_preferred {
                    // Builtin Preferred apps are shielded from `Forbidden`: fall back to Hit-Map
                    // first with WatchdogOnly UIA during session cooldown, then probe to recover.
                    (
                        Some(UiaPolicy::WatchdogOnly),
                        vec![
                            GroundingLayer::MsaaHitMap,
                            GroundingLayer::StaticVisualHitMap,
                            GroundingLayer::Uia,
                        ],
                        format!(
                            "session-backoff (L{}, {}s, {}): builtin preferred temporary watchdog cooldown",
                            next_level,
                            cooldown.as_secs(),
                            trigger.reason_code()
                        ),
                    )
                } else {
                    (
                        Some(UiaPolicy::Forbidden),
                        vec![
                            GroundingLayer::MsaaHitMap,
                            GroundingLayer::StaticVisualHitMap,
                        ],
                        format!(
                            "session-backoff (L{}, {}s, {}): temporary in-memory UIA cooldown",
                            next_level,
                            cooldown.as_secs(),
                            trigger.reason_code()
                        ),
                    )
                }
            }
            HealTrigger::GiantBoxMonolith => {
                let policy = if base.uia_policy == UiaPolicy::Preferred {
                    Some(UiaPolicy::WatchdogOnly)
                } else {
                    None
                };
                let layers = if builtin_preferred {
                    vec![
                        GroundingLayer::MsaaHitMap,
                        GroundingLayer::StaticVisualHitMap,
                        GroundingLayer::Uia,
                    ]
                } else {
                    vec![
                        GroundingLayer::MsaaHitMap,
                        GroundingLayer::StaticVisualHitMap,
                    ]
                };
                (
                    policy,
                    layers,
                    format!(
                        "session-backoff (L{}, {}s, {}): bypassed monolithic UIA pane in memory",
                        next_level,
                        cooldown.as_secs(),
                        trigger.reason_code()
                    ),
                )
            }
            HealTrigger::HoverRectFlicker => (
                None,
                vec![
                    GroundingLayer::StaticVisualHitMap,
                    GroundingLayer::MsaaHitMap,
                ],
                format!(
                    "session-backoff (L{}, {}s, {}): temporary static visual Hit-Map lock",
                    next_level,
                    cooldown.as_secs(),
                    trigger.reason_code()
                ),
            ),
            HealTrigger::UserRejection => {
                // Rotate strategy in memory: Uia -> MsaaHitMap -> StaticVisualHitMap
                let mut layers = match current_first_layer {
                    Some(GroundingLayer::Uia) => vec![
                        GroundingLayer::MsaaHitMap,
                        GroundingLayer::StaticVisualHitMap,
                    ],
                    Some(GroundingLayer::MsaaHitMap) => vec![
                        GroundingLayer::StaticVisualHitMap,
                        GroundingLayer::MsaaHitMap,
                    ],
                    _ => vec![
                        GroundingLayer::StaticVisualHitMap,
                        GroundingLayer::MsaaHitMap,
                    ],
                };
                if builtin_preferred && !layers.contains(&GroundingLayer::Uia) {
                    layers.push(GroundingLayer::Uia);
                }
                (
                    None,
                    layers,
                    format!(
                        "session-backoff (L{}, {}s, {}): switched layer in memory after user rejection",
                        next_level,
                        cooldown.as_secs(),
                        trigger.reason_code()
                    ),
                )
            }
        };

        h.backoff = SessionBackoffState {
            phase: BackoffPhase::CoolingDown,
            backoff_level: next_level,
            backoff_until: Some(now + cooldown),
            consecutive_healthy: 0,
            last_trigger: Some(trigger),
            override_uia_policy: override_policy,
            override_preferred_layers: Some(override_layers.clone()),
            notes: notes.clone(),
            probe_started_at: None,
        };
        h.last_healed_at = Some(now);
        h.consecutive_slow_uia = 0;
        h.consecutive_giant_box = 0;
        h.jitter_hits = 0;
        h.rejection_times.clear();

        let mut prof = base;
        if let Some(p) = override_policy {
            if !(builtin_preferred && p == UiaPolicy::Forbidden) {
                prof.uia_policy = p;
            }
        }
        prof.preferred_layers = override_layers;
        prof.notes = notes;
        enforce_hard_invariants(&mut prof);
        prof
    };

    hitmap::invalidate_all_hitmaps();
    Some(updated_prof)
}

/// Applies an in-memory deterministic step-down optimization to `exe_name` when an anomaly fires.
/// Never writes `Forbidden` or temporary degradations to disk.
pub fn apply_heal_step_down(exe_name: &str, trigger: HealTrigger) -> Option<profile::AppUiProfile> {
    apply_heal_step_down_at(exe_name, trigger, Instant::now())
}

fn try_fire_heal_core(exe_key: &str, trigger: HealTrigger) -> bool {
    let now = Instant::now();
    let allowed = {
        let Ok(mut st) = state_lock().lock() else {
            return false;
        };
        let h = st.health.entry(exe_key.to_string()).or_default();
        if let Some(prev) = h.last_healed_at {
            if now.saturating_duration_since(prev) < HEAL_COOLDOWN {
                return false;
            }
        }
        h.consecutive_slow_uia = 0;
        h.consecutive_giant_box = 0;
        h.jitter_hits = 0;
        h.rejection_times.clear();
        true
    };
    if !allowed {
        return false;
    }

    let updated = apply_heal_step_down_at(exe_key, trigger, now);
    if updated.is_some() {
        log::info!(
            "Applied in-memory session backoff for '{}' due to {:?}",
            exe_key,
            trigger
        );
        true
    } else {
        false
    }
}

fn maybe_emit_heal_hint(app: Option<&AppHandle>, fired: bool, cursor: Option<(i32, i32)>) {
    if fired {
        if let Some(a) = app {
            emit_status_hint(a, "正在深度优化此软件的识别", cursor, "working", 1800);
        }
    }
}

/// Detector 1 (pure, deterministic time): Watchdog latency / stall guard on L1 UIA queries
/// with 5-strike trigger and 15s -> 30s -> 60s exponential session backoff + 2-hit recovery.
pub fn record_uia_latency_at(
    exe_name: &str,
    elapsed_ms: u64,
    timeout_ms: u64,
    now: Instant,
) -> bool {
    let key = normalize_exe_key(exe_name);
    if key.is_empty() {
        return false;
    }
    let is_slow = elapsed_ms > timeout_ms;
    enum Action {
        None,
        StepDown,
        FullyRecovered,
    }

    let action = {
        let Ok(mut st) = state_lock().lock() else {
            return false;
        };
        let h = st.health.entry(key.clone()).or_default();

        // Advance expired cooldown to Probing before evaluating this observation.
        if h.backoff.phase == BackoffPhase::CoolingDown {
            if let Some(until) = h.backoff.backoff_until {
                if now >= until {
                    h.backoff.phase = BackoffPhase::Probing;
                    h.backoff.probe_started_at = Some(now);
                }
            }
        }

        match h.backoff.phase {
            BackoffPhase::Active => {
                if is_slow {
                    h.consecutive_slow_uia += 1;
                    if h.consecutive_slow_uia >= UIA_SLOW_TRIGGER_COUNT {
                        h.consecutive_slow_uia = 0;
                        Action::StepDown
                    } else {
                        Action::None
                    }
                } else {
                    h.consecutive_slow_uia = 0;
                    Action::None
                }
            }
            BackoffPhase::CoolingDown => {
                // Still within active cooldown window; do not double-escalate or prematurely clear.
                if !is_slow {
                    h.consecutive_slow_uia = 0;
                }
                Action::None
            }
            BackoffPhase::Probing => {
                if is_slow {
                    // Single failed probe after cooldown immediately escalates backoff (15s->30s->60s).
                    h.consecutive_slow_uia = 0;
                    h.backoff.consecutive_healthy = 0;
                    Action::StepDown
                } else {
                    h.consecutive_slow_uia = 0;
                    h.backoff.consecutive_healthy += 1;
                    if h.backoff.consecutive_healthy >= RECOVERY_HEALTHY_STREAK {
                        h.backoff = SessionBackoffState::default();
                        Action::FullyRecovered
                    } else {
                        Action::None
                    }
                }
            }
        }
    };

    match action {
        Action::None => false,
        Action::FullyRecovered => {
            hitmap::invalidate_all_hitmaps();
            log::info!(
                "Session backoff fully recovered for '{}' after {} consecutive healthy UIA probes",
                key,
                RECOVERY_HEALTHY_STREAK
            );
            false
        }
        Action::StepDown => {
            let updated = apply_heal_step_down_at(&key, HealTrigger::UiaSlowOrStall, now);
            if updated.is_some() {
                log::info!(
                    "Activated/escalated in-memory UIA backoff for '{}' (elapsed={}ms > timeout={}ms)",
                    key,
                    elapsed_ms,
                    timeout_ms
                );
                true
            } else {
                false
            }
        }
    }
}

/// Detector 1 (pure): Watchdog latency / stall guard on L1 UIA queries.
pub fn record_uia_latency_core(exe_name: &str, elapsed_ms: u64, timeout_ms: u64) -> bool {
    record_uia_latency_at(exe_name, elapsed_ms, timeout_ms, Instant::now())
}

/// Detector 1: Watchdog latency / stall guard on L1 UIA queries.
pub fn record_uia_latency(
    app: Option<&AppHandle>,
    exe_name: &str,
    elapsed_ms: u64,
    timeout_ms: u64,
    cursor: (i32, i32),
) -> bool {
    let fired = record_uia_latency_core(exe_name, elapsed_ms, timeout_ms);
    maybe_emit_heal_hint(app, fired, Some(cursor));
    fired
}

/// Detector 2 (pure): Monolithic giant-box detector.
pub fn record_hover_box_core(
    exe_name: &str,
    rect: ScreenRect,
    win_rect: ScreenRect,
    is_background: bool,
) -> bool {
    if is_background {
        return false;
    }
    let key = normalize_exe_key(exe_name);
    if key.is_empty() {
        return false;
    }
    let prof = get_persisted_profile(&key);
    if matches!(
        prof.semantic_adapter.as_deref(),
        Some("terminal") | Some("ide") | Some("browser") | Some("office")
    ) {
        return false;
    }
    let win_area = ((win_rect.w.max(1) as i64) * (win_rect.h.max(1) as i64)).max(1);
    let box_area = (rect.w.max(0) as i64) * (rect.h.max(0) as i64);
    let is_giant = rect.w > 500 && rect.h > 220 && box_area * 100 >= win_area * 45;

    let fire = {
        let Ok(mut st) = state_lock().lock() else {
            return false;
        };
        let h = st.health.entry(key.clone()).or_default();
        if is_giant {
            h.consecutive_giant_box += 1;
        } else {
            h.consecutive_giant_box = 0;
        }
        h.consecutive_giant_box >= 3
    };
    if fire {
        try_fire_heal_core(&key, HealTrigger::GiantBoxMonolith)
    } else {
        false
    }
}

/// Detector 2: Monolithic giant-box detector (non-background UIA box swallowing an entire toolbar/pane).
pub fn record_hover_box(
    app: Option<&AppHandle>,
    exe_name: &str,
    rect: ScreenRect,
    win_rect: ScreenRect,
    is_background: bool,
    cursor: (i32, i32),
) -> bool {
    let fired = record_hover_box_core(exe_name, rect, win_rect, is_background);
    maybe_emit_heal_hint(app, fired, Some(cursor));
    fired
}

/// Detector 3 (pure): Hover flicker / jitter detector.
pub fn record_hover_stability_core(exe_name: &str, cursor: (i32, i32), rect: ScreenRect) -> bool {
    let key = normalize_exe_key(exe_name);
    if key.is_empty() {
        return false;
    }
    let now = Instant::now();
    let fire = {
        let Ok(mut st) = state_lock().lock() else {
            return false;
        };
        let h = st.health.entry(key.clone()).or_default();
        if let (Some(prev_c), Some(prev_r), Some(prev_t)) =
            (h.last_cursor, h.last_rect, h.last_hover_at)
        {
            if now.duration_since(prev_t) <= JITTER_WINDOW {
                let move_dist = (cursor.0 - prev_c.0).abs() + (cursor.1 - prev_c.1).abs();
                if move_dist <= 8 {
                    let prev_area = ((prev_r.w.max(1) as i64) * (prev_r.h.max(1) as i64)).max(1);
                    let cur_area = ((rect.w.max(1) as i64) * (rect.h.max(1) as i64)).max(1);
                    let area_diff_pct = ((cur_area - prev_area).abs() * 100) / prev_area;
                    let origin_jump = (rect.x - prev_r.x).abs() + (rect.y - prev_r.y).abs();
                    if area_diff_pct >= 35 || origin_jump >= 14 {
                        h.jitter_hits += 1;
                    } else {
                        h.jitter_hits = h.jitter_hits.saturating_sub(1);
                    }
                } else {
                    h.jitter_hits = 0;
                }
            } else {
                h.jitter_hits = 0;
            }
        }
        h.last_cursor = Some(cursor);
        h.last_rect = Some(rect);
        h.last_hover_at = Some(now);
        h.jitter_hits >= 3
    };
    if fire {
        try_fire_heal_core(&key, HealTrigger::HoverRectFlicker)
    } else {
        false
    }
}

/// Detector 3: Hover flicker / jitter detector (tiny cursor movement causing wild rect size/origin jumps).
pub fn record_hover_stability(
    app: Option<&AppHandle>,
    exe_name: &str,
    cursor: (i32, i32),
    rect: ScreenRect,
) -> bool {
    let fired = record_hover_stability_core(exe_name, cursor, rect);
    maybe_emit_heal_hint(app, fired, Some(cursor));
    fired
}

/// Detector 4 (pure): User rejection signal.
pub fn record_user_rejection_core(exe_name: &str) -> bool {
    let key = normalize_exe_key(exe_name);
    if key.is_empty() {
        return false;
    }
    let now = Instant::now();
    let fire = {
        let Ok(mut st) = state_lock().lock() else {
            return false;
        };
        let h = st.health.entry(key.clone()).or_default();
        h.rejection_times
            .retain(|t| now.duration_since(*t) <= REJECT_WINDOW);
        h.rejection_times.push(now);
        h.rejection_times.len() >= 2
    };
    if fire {
        try_fire_heal_core(&key, HealTrigger::UserRejection)
    } else {
        false
    }
}

/// Detector 4: User rejection signal (deleting a freshly picked capsule within 5s or switching to drag-lasso).
pub fn record_user_rejection(app: Option<&AppHandle>, exe_name: &str) -> bool {
    let fired = record_user_rejection_core(exe_name);
    maybe_emit_heal_hint(app, fired, None);
    fired
}

pub fn clear_runtime_health(exe_name: &str) {
    let key = normalize_exe_key(exe_name);
    if let Ok(mut st) = state_lock().lock() {
        st.health.remove(&key);
        st.onboarding_in_flight.remove(&key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pick::profile::{get_effective_profile, get_effective_profile_at};

    #[test]
    fn detector_uia_stall_triggers_after_five_slow_hits_in_memory_only() {
        let exe = "unit_test_stall_app.exe";
        clear_runtime_health(exe);
        let t0 = Instant::now();
        // First 4 slow hits must NOT trigger step-down.
        for _ in 0..4 {
            assert!(!record_uia_latency_at(exe, 400, 320, t0));
            assert_eq!(get_session_backoff_state(exe).phase, BackoffPhase::Active);
        }
        // 5th consecutive slow hit activates level-1 (15s) in-memory backoff.
        assert!(record_uia_latency_at(exe, 400, 320, t0));

        let st = get_session_backoff_state(exe);
        assert_eq!(st.phase, BackoffPhase::CoolingDown);
        assert_eq!(st.backoff_level, 1);
        assert_eq!(st.backoff_until, Some(t0 + Duration::from_secs(15)));

        // Effective runtime profile is stepped down in memory during cooldown...
        let runtime_prof = get_effective_profile_at(exe, t0 + Duration::from_secs(5));
        assert_eq!(runtime_prof.uia_policy, UiaPolicy::Forbidden);

        // ...while persisted profile is NEVER poisoned to Forbidden or marked known on disk!
        let persisted_prof = get_persisted_profile(exe);
        assert_ne!(persisted_prof.uia_policy, UiaPolicy::Forbidden);
        assert!(!profile::is_known_profile(exe));

        clear_runtime_health(exe);
    }

    #[test]
    fn session_backoff_exponential_schedule_and_two_hit_recovery() {
        let exe = "unit_test_backoff_recovery.exe";
        clear_runtime_health(exe);
        let t0 = Instant::now();

        // Trigger level 1 (15s cooldown) after 5 slow queries.
        for _ in 0..4 {
            assert!(!record_uia_latency_at(exe, 450, 320, t0));
        }
        assert!(record_uia_latency_at(exe, 450, 320, t0));
        assert_eq!(get_session_backoff_state(exe).backoff_level, 1);

        // Still cooling down at +14s.
        let p_14s = get_effective_profile_at(exe, t0 + Duration::from_secs(14));
        assert_eq!(p_14s.uia_policy, UiaPolicy::Forbidden);

        // At +15s cooldown expires -> automatically enters Probing and allows 1 UIA probe.
        let t1 = t0 + Duration::from_secs(15);
        let p_15s = get_effective_profile_at(exe, t1);
        assert_ne!(p_15s.uia_policy, UiaPolicy::Forbidden);
        assert_eq!(p_15s.preferred_layers.first(), Some(&GroundingLayer::Uia));
        assert_eq!(get_session_backoff_state(exe).phase, BackoffPhase::Probing);

        // Probe #1 fails (slow) -> immediately escalates to level 2 (30s cooldown).
        assert!(record_uia_latency_at(exe, 500, 320, t1));
        let st2 = get_session_backoff_state(exe);
        assert_eq!(st2.phase, BackoffPhase::CoolingDown);
        assert_eq!(st2.backoff_level, 2);
        assert_eq!(st2.backoff_until, Some(t1 + Duration::from_secs(30)));

        // Still cooling down at t1 + 29s.
        assert_eq!(
            get_effective_profile_at(exe, t1 + Duration::from_secs(29)).uia_policy,
            UiaPolicy::Forbidden
        );

        // At t1 + 30s -> probe #2 fails -> escalates to level 3 (60s cooldown, capped).
        let t2 = t1 + Duration::from_secs(30);
        assert_ne!(get_effective_profile_at(exe, t2).uia_policy, UiaPolicy::Forbidden);
        assert!(record_uia_latency_at(exe, 500, 320, t2));
        let st3 = get_session_backoff_state(exe);
        assert_eq!(st3.phase, BackoffPhase::CoolingDown);
        assert_eq!(st3.backoff_level, 3);
        assert_eq!(st3.backoff_until, Some(t2 + Duration::from_secs(60)));

        // At t2 + 60s -> probe succeeds (healthy #1), stays in Probing until 2nd healthy hit.
        let t3 = t2 + Duration::from_secs(60);
        assert_ne!(get_effective_profile_at(exe, t3).uia_policy, UiaPolicy::Forbidden);
        assert!(!record_uia_latency_at(exe, 24, 320, t3));
        let st_half = get_session_backoff_state(exe);
        assert_eq!(st_half.phase, BackoffPhase::Probing);
        assert_eq!(st_half.consecutive_healthy, 1);

        // Second consecutive healthy hit -> fully recovered to Active!
        assert!(!record_uia_latency_at(exe, 18, 320, t3 + Duration::from_millis(50)));
        let st_done = get_session_backoff_state(exe);
        assert_eq!(st_done.phase, BackoffPhase::Active);
        assert_eq!(st_done.backoff_level, 0);
        assert_eq!(st_done.backoff_until, None);
        assert_eq!(st_done.consecutive_healthy, 0);
        assert!(st_done.override_uia_policy.is_none());

        let recovered = get_effective_profile_at(exe, t3 + Duration::from_secs(1));
        assert_eq!(recovered.uia_policy, UiaPolicy::WatchdogOnly);
        assert_eq!(recovered.preferred_layers.first(), Some(&GroundingLayer::Uia));

        clear_runtime_health(exe);
    }

    #[test]
    fn builtin_preferred_apps_never_downgrade_to_forbidden_on_slow_uia() {
        let t0 = Instant::now();
        for exe in [
            "msedge.exe",
            "chrome.exe",
            "explorer.exe",
            "code.exe",
            "winword.exe",
            "wpp.exe",
            "visio.exe",
            "windowsterminal.exe",
        ] {
            clear_runtime_health(exe);
            for _ in 0..4 {
                assert!(!record_uia_latency_at(exe, 500, 320, t0));
            }
            assert!(record_uia_latency_at(exe, 500, 320, t0));

            let cooled = get_effective_profile_at(exe, t0 + Duration::from_secs(5));
            assert_ne!(
                cooled.uia_policy,
                UiaPolicy::Forbidden,
                "{exe} must never become Forbidden during session backoff"
            );
            assert_eq!(cooled.uia_policy, UiaPolicy::WatchdogOnly);
            assert!(cooled.preferred_layers.contains(&GroundingLayer::Uia));

            // Persisted builtin profile remains untouched Preferred.
            assert_eq!(get_persisted_profile(exe).uia_policy, UiaPolicy::Preferred);

            // After 15s cooldown + 2 healthy hits, fully recovers to Preferred + Uia first.
            let t1 = t0 + Duration::from_secs(15);
            let _ = get_effective_profile_at(exe, t1);
            assert!(!record_uia_latency_at(exe, 20, 320, t1));
            assert!(!record_uia_latency_at(exe, 22, 320, t1 + Duration::from_millis(50)));
            let restored = get_effective_profile_at(exe, t1 + Duration::from_secs(1));
            assert_eq!(restored.uia_policy, UiaPolicy::Preferred);
            assert_eq!(restored.preferred_layers.first(), Some(&GroundingLayer::Uia));

            clear_runtime_health(exe);
        }
    }

    #[test]
    fn detector_giant_box_triggers_after_three_monoliths() {
        let exe = "unit_test_giant_app.exe";
        clear_runtime_health(exe);
        let win = ScreenRect { x: 0, y: 0, w: 1200, h: 800 };
        let big = ScreenRect { x: 10, y: 10, w: 1000, h: 600 };
        assert!(!record_hover_box_core(exe, big, win, false));
        assert!(!record_hover_box_core(exe, big, win, false));
        assert!(record_hover_box_core(exe, big, win, false));
        let prof = get_effective_profile(exe);
        assert_eq!(prof.preferred_layers[0], GroundingLayer::MsaaHitMap);
        assert!(!profile::is_known_profile(exe));
        clear_runtime_health(exe);
    }

    #[test]
    fn detector_giant_box_exempts_office_semantic_adapter() {
        let win = ScreenRect { x: 0, y: 0, w: 2560, h: 1380 };
        let kxwpp = ScreenRect { x: 364, y: 185, w: 1705, h: 1124 };
        for exe in [
            "wps.exe",
            "wpp.exe",
            "powerpnt.exe",
            "winword.exe",
            "excel.exe",
            "et.exe",
        ] {
            clear_runtime_health(exe);
            for _ in 0..5 {
                assert!(
                    !record_hover_box_core(exe, kxwpp, win, false),
                    "{exe} with semantic_adapter=office must not fire GiantBoxMonolith"
                );
            }
            let prof = get_effective_profile(exe);
            assert_eq!(prof.preferred_layers.first(), Some(&GroundingLayer::Uia));
            clear_runtime_health(exe);
        }
    }

    #[test]
    fn detector_flicker_triggers_on_wild_rect_jumps_with_tiny_cursor_move() {
        let exe = "unit_test_flicker_app.exe";
        clear_runtime_health(exe);
        let r1 = ScreenRect { x: 100, y: 40, w: 80, h: 70 };
        let r2 = ScreenRect { x: 125, y: 50, w: 28, h: 24 };
        assert!(!record_hover_stability_core(exe, (130, 60), r1));
        assert!(!record_hover_stability_core(exe, (132, 60), r2));
        assert!(!record_hover_stability_core(exe, (134, 61), r1));
        assert!(record_hover_stability_core(exe, (135, 61), r2));
        let prof = get_effective_profile(exe);
        assert_eq!(prof.preferred_layers[0], GroundingLayer::StaticVisualHitMap);
        assert!(!profile::is_known_profile(exe));
        clear_runtime_health(exe);
    }

    #[test]
    fn detector_user_rejection_triggers_after_two_rejections() {
        let exe = "unit_test_reject_app.exe";
        clear_runtime_health(exe);
        assert!(!record_user_rejection_core(exe));
        assert!(record_user_rejection_core(exe));
        let prof = get_effective_profile(exe);
        assert_ne!(prof.preferred_layers[0], GroundingLayer::Uia);
        assert!(!profile::is_known_profile(exe));
        clear_runtime_health(exe);
    }
}
