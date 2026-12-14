use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DockEdge {
    #[default]
    None,
    Top,
    Bottom,
    Left,
    Right,
}

impl DockEdge {
    pub fn as_str(self) -> &'static str {
        match self {
            DockEdge::None => "none",
            DockEdge::Top => "top",
            DockEdge::Bottom => "bottom",
            DockEdge::Left => "left",
            DockEdge::Right => "right",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "top" => DockEdge::Top,
            "bottom" => DockEdge::Bottom,
            "left" => DockEdge::Left,
            "right" => DockEdge::Right,
            _ => DockEdge::None,
        }
    }

    pub fn is_docked(self) -> bool {
        !matches!(self, DockEdge::None)
    }

    pub fn is_side(self) -> bool {
        matches!(self, DockEdge::Left | DockEdge::Right)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputTarget {
    /// Inject capsule into Anything-to-Prompt / DSH floating composer (default)
    #[default]
    Dsh,
    /// Inject into DSH floating composer AND copy structured capsule to clipboard
    DshAndClipboard,
    /// Copy structured capsule to clipboard only (ideal for Codex / Claude Code / Antigravity)
    ClipboardOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutOrientation {
    #[default]
    Horizontal,
    Vertical,
}

impl LayoutOrientation {
    pub fn as_str(self) -> &'static str {
        match self {
            LayoutOrientation::Horizontal => "horizontal",
            LayoutOrientation::Vertical => "vertical",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "vertical" | "v" | "side" => LayoutOrientation::Vertical,
            _ => LayoutOrientation::Horizontal,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrchestratorDockSide {
    Left,
    #[default]
    Right,
}

impl OrchestratorDockSide {
    pub fn as_str(self) -> &'static str {
        match self {
            OrchestratorDockSide::Left => "left",
            OrchestratorDockSide::Right => "right",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "left" | "l" => OrchestratorDockSide::Left,
            _ => OrchestratorDockSide::Right,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedWindowRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomNativeHostProfile {
    pub id: String,
    pub label: String,
    pub exe_name: String,
    #[serde(default)]
    pub title_contains: String,
    #[serde(default)]
    pub launch_cmd: String,
    #[serde(default = "default_custom_host_accent")]
    pub accent: String,
}

fn default_custom_host_accent() -> String {
    "#38bdf8".to_string()
}

fn default_orchestrator_topmost() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomAcpHarness {
    pub id: String,
    pub label: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub accent: String,
    #[serde(default)]
    pub default_cwd: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppConfig {
    pub preferred_port: u16,
    pub dsh_url: Option<String>,
    pub prefer_admin: bool,
    pub autostart: bool,
    pub bar_width: i32,
    pub double_tap_ms: u64,
    pub ctrl_hold_ms: u64,
    pub capture_keep_messages: usize,
    pub capture_orphan_ttl_minutes: u64,
    /// Opt-in privacy flag: when true, applies `WDA_EXCLUDEFROMCAPTURE` to the floating **Bar**.
    /// Defaults to `false` so remote desktop / virtual display / screen-streaming users
    /// (GameViewer, Parsec, Moonlight, ToDesk, RustDesk, OBS) can see the Bar.
    /// Note: the pick **Overlay** always keeps `WDA_EXCLUDEFROMCAPTURE` (unless `--dev-allow-capture`)
    /// so hover boxes and numbered badges never pollute `BitBlt` visual hit-maps or `-clean.png`.
    pub hide_from_screen_capture: bool,
    /// Play a gentle ~1.5s electric-blue cursor breathing pulse when the app starts ready.
    pub startup_breath_pulse: bool,
    /// Show Windows notification-area tray icon (defaults to `true`; can be toggled at runtime via Settings).
    pub show_tray_icon: bool,
    /// Register lightweight sync/sidecar plugins for Antigravity, Claude Code, and Codex and stream live workspace conversations.
    pub sync_external_plugins: bool,
    /// Independently enable or disable the Antigravity Desktop Sidecar entry in `~/.gemini/config/config.json`.
    #[serde(default = "default_antigravity_bridge_enabled")]
    pub antigravity_bridge_enabled: bool,
    pub accept_injected_input: bool,
    pub output_target: OutputTarget,
    pub active_harness: String,
    pub search_roots: Vec<String>,
    pub app_source_map: HashMap<String, String>,
    /// User-registered custom ACP harnesses persisted across restarts.
    #[serde(default)]
    pub custom_acp_harnesses: Vec<CustomAcpHarness>,
    /// Persisted QQ-style screen edge dock (`none` | `top` | `bottom` | `left` | `right`).
    #[serde(default)]
    pub dock_edge: DockEdge,
    /// Independent vertical side-panel layout flag (works both free-floating and docked).
    #[serde(default)]
    pub vertical_mode: bool,
    /// User-resized width (DIP) of the vertical side panel (360..=960, independent of horizontal `bar_width`).
    #[serde(default = "default_side_width")]
    pub side_width: i32,
    /// User-resized height (DIP) of the vertical side panel (320..=1200).
    #[serde(default = "default_vertical_height")]
    pub vertical_height: i32,
    /// When true, hide the floating bar during Double-Ctrl+Hold pick mode and auto-restore after pick completes.
    /// Defaults to false so users can see the bar immediately while picking underlying applications.
    #[serde(default)]
    pub hide_bar_during_pick: bool,
    /// Opt-in flag allowing picks to target ATP's own floating bar UI.
    /// Defaults to `false` so picks always pass through the full-stage bar window to underlying apps.
    #[serde(default)]
    pub allow_self_pick: bool,
    /// Native Window Orchestrator orientation (`horizontal` | `vertical`).
    #[serde(default)]
    pub orchestrator_orientation: LayoutOrientation,
    /// Native Window Orchestrator side dock (`left` | `right`) when in Vertical mode.
    #[serde(default)]
    pub orchestrator_dock_side: OrchestratorDockSide,
    /// Remembered physical window geometry for Horizontal mode (native natural height).
    #[serde(default)]
    pub orchestrator_horizontal_rect: Option<SavedWindowRect>,
    /// Remembered physical window geometry for Vertical mode (side-docked full height).
    #[serde(default)]
    pub orchestrator_vertical_rect: Option<SavedWindowRect>,
    /// Keep active orchestrated native AI window pinned above regular desktop windows.
    #[serde(default = "default_orchestrator_topmost")]
    pub orchestrator_topmost: bool,
    /// Extensible user-added native desktop AI app profiles (Cursor / Trae / Windsurf / etc.).
    #[serde(default)]
    pub custom_native_hosts: Vec<CustomNativeHostProfile>,
    /// Set to `true` when user explicitly quits via Tray / Settings so companion `--ensure-running`
    /// hooks will NOT resurrect ATP until the user manually launches ATP again.
    #[serde(default)]
    pub explicit_user_quit: bool,
    /// User-added workspace directories per harness (`dsh` / `codex` / `claude_code` / `antigravity`).
    #[serde(default)]
    pub custom_workspaces: HashMap<String, Vec<String>>,
    /// Automatically capture a frozen monitor frame before showing the pick overlay on transient popups/menus.
    #[serde(default = "default_auto_freeze_popups")]
    pub auto_freeze_popups: bool,
    /// Marks whether first-run zero-prompt auto-configuration (shortcut, autostart, initial harness) ran.
    #[serde(default)]
    pub initial_setup_completed: bool,
    /// Set to `true` when the user manually turns off Codex bridge so startup won't re-enable it.
    #[serde(default)]
    pub codex_bridge_user_disabled: bool,
    /// Optional custom path to WebCodex-MCP `mcp-ops.ps1` maintenance script.
    #[serde(default)]
    pub webcodex_ops_script: Option<String>,
    /// Number of `.atp-bridge/turn-*` mirrored turn directories retained inside a WebCodex project.
    #[serde(default = "default_webcodex_mirror_keep_turns")]
    pub webcodex_mirror_keep_turns: usize,
    /// Automatically check GitHub Releases for a newer version on every startup (default `true`).
    #[serde(default = "default_true_flag")]
    pub auto_check_updates: bool,
    /// When `true`, WebCodex-MCP extension bridge automatically submits after injecting into the
    /// webpage chat input; when `false` (default), it only injects into the input box without sending.
    #[serde(default)]
    pub webcodex_auto_submit: bool,
}

fn default_true_flag() -> bool {
    true
}

fn default_webcodex_mirror_keep_turns() -> usize {
    crate::webcodex::DEFAULT_MIRROR_KEEP_TURNS
}

fn default_auto_freeze_popups() -> bool {
    true
}

fn default_side_width() -> i32 {
    420
}

fn default_vertical_height() -> i32 {
    540
}

fn default_antigravity_bridge_enabled() -> bool {
    true
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            preferred_port: 3080,
            dsh_url: None,
            prefer_admin: true,
            autostart: false,
            bar_width: 760,
            double_tap_ms: 400,
            ctrl_hold_ms: 220,
            capture_keep_messages: 20,
            capture_orphan_ttl_minutes: 60,
            hide_from_screen_capture: false,
            startup_breath_pulse: true,
            show_tray_icon: true,
            sync_external_plugins: true,
            antigravity_bridge_enabled: true,
            accept_injected_input: false,
            output_target: OutputTarget::Dsh,
            active_harness: "dsh".to_string(),
            search_roots: Vec::new(),
            app_source_map: HashMap::new(),
            custom_acp_harnesses: Vec::new(),
            dock_edge: DockEdge::None,
            vertical_mode: false,
            side_width: 420,
            vertical_height: 540,
            hide_bar_during_pick: false,
            allow_self_pick: false,
            orchestrator_orientation: LayoutOrientation::Horizontal,
            orchestrator_dock_side: OrchestratorDockSide::Right,
            orchestrator_horizontal_rect: None,
            orchestrator_vertical_rect: None,
            orchestrator_topmost: true,
            custom_native_hosts: Vec::new(),
            explicit_user_quit: false,
            custom_workspaces: HashMap::new(),
            auto_freeze_popups: true,
            initial_setup_completed: false,
            codex_bridge_user_disabled: false,
            webcodex_ops_script: None,
            webcodex_mirror_keep_turns: crate::webcodex::DEFAULT_MIRROR_KEEP_TURNS,
            auto_check_updates: true,
            webcodex_auto_submit: false,
        }
    }
}

impl AppConfig {
    pub fn config_dir() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("AnythingToPrompt")
    }

    pub fn config_path() -> PathBuf {
        Self::config_dir().join("config.json")
    }

    pub fn local_data_dir() -> PathBuf {
        dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("AnythingToPrompt")
    }

    pub fn logs_dir() -> PathBuf {
        Self::local_data_dir().join("logs")
    }

    pub fn captures_dir() -> PathBuf {
        Self::local_data_dir().join("captures")
    }

    /// Canonical stable runtime binary path shared by all 4 Harness plugins
    /// (`%LOCALAPPDATA%\AnythingToPrompt\bin\anything-to-prompt.exe`).
    pub fn runtime_exe_path() -> PathBuf {
        Self::local_data_dir()
            .join("bin")
            .join("anything-to-prompt.exe")
    }

    pub fn dsh_home_dir() -> PathBuf {
        if let Ok(env_home) = std::env::var("DSH_HOME") {
            let trimmed = env_home.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed);
            }
        }
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".dsh")
    }

    pub fn load_or_create() -> Self {
        let path = Self::config_path();
        if path.exists() {
            if let Ok(raw) = fs::read_to_string(&path) {
                let clean = raw.trim_start_matches('\u{feff}');
                match serde_json::from_str::<AppConfig>(clean) {
                    Ok(mut cfg) => {
                        cfg.clamp();
                        return cfg;
                    }
                    Err(e) => {
                        log::warn!("Invalid config.json ({e}); using defaults in memory without overwriting user file.");
                        return Self::default();
                    }
                }
            }
        }
        let cfg = Self::default();
        let _ = cfg.save();
        cfg
    }

    pub fn save(&self) -> Result<()> {
        self.save_to_path(&Self::config_path())
    }

    /// Writes `AppConfig` atomically to `target_path` using a same-directory temp file
    /// flushed with `sync_all()` and replaced via `MoveFileExW(MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)`.
    pub(crate) fn save_to_path(&self, target_path: &Path) -> Result<()> {
        static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

        let dir = target_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(dir).context("failed to create config dir")?;
        let raw = serde_json::to_string_pretty(self).context("failed to serialize config")?;

        let file_name = target_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("config.json");
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp_path = dir.join(format!("{file_name}.tmp.{}.{seq}", std::process::id()));

        let write_res = (|| -> Result<()> {
            let mut file = fs::File::create(&tmp_path).context("failed to create temp config file")?;
            file.write_all(raw.as_bytes())
                .context("failed to write temp config file")?;
            file.sync_all().context("failed to sync temp config file")?;
            Ok(())
        })();
        if let Err(e) = write_res {
            let _ = fs::remove_file(&tmp_path);
            return Err(e);
        }

        let replace_res = atomic_replace_file(&tmp_path, target_path);
        if let Err(e) = replace_res {
            let _ = fs::remove_file(&tmp_path);
            return Err(e).context("failed to atomically replace config.json");
        }
        Ok(())
    }

    pub fn clamp(&mut self) {
        self.bar_width = self.bar_width.clamp(480, 1200);
        self.side_width = self.side_width.clamp(360, 960);
        self.vertical_height = self.vertical_height.clamp(320, 1200);
        self.double_tap_ms = self.double_tap_ms.clamp(150, 1000);
        self.ctrl_hold_ms = self.ctrl_hold_ms.clamp(150, 600);
        if self.capture_keep_messages == 0 {
            self.capture_keep_messages = 20;
        }
        if self.capture_orphan_ttl_minutes == 0 {
            self.capture_orphan_ttl_minutes = 60;
        }
    }
}

pub(crate) fn atomic_replace_file(src: &Path, dst: &Path) -> Result<()> {
    #[cfg(windows)]
    {
        use crate::win32_util::to_wide;
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::{
            MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
        };
        let src_w = to_wide(&src.to_string_lossy());
        let dst_w = to_wide(&dst.to_string_lossy());
        unsafe {
            MoveFileExW(
                PCWSTR(src_w.as_ptr()),
                PCWSTR(dst_w.as_ptr()),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
            .context("MoveFileExW failed")?;
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        fs::rename(src, dst).context("rename failed")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_matches_documented_invariants() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.preferred_port, 3080);
        assert!(cfg.show_tray_icon, "show_tray_icon defaults to true");
        assert!(!cfg.hide_from_screen_capture);
        assert!(!cfg.allow_self_pick);
        assert!(!cfg.hide_bar_during_pick);
        assert_eq!(cfg.bar_width, 760);
        assert_eq!(cfg.side_width, 420);
        assert_eq!(cfg.vertical_height, 540);
        assert_eq!(cfg.active_harness, "dsh");
        assert!(!cfg.explicit_user_quit);
    }

    #[test]
    fn deserialize_empty_and_legacy_json_applies_defaults_and_clamps() {
        let from_empty: AppConfig = serde_json::from_str("{}").expect("empty object must parse");
        assert!(from_empty.show_tray_icon);
        assert_eq!(from_empty.side_width, 420);
        assert_eq!(from_empty.vertical_height, 540);

        let bom_raw = "\u{feff}{\"barWidth\":9999,\"sideWidth\":10,\"verticalHeight\":50,\"captureKeepMessages\":0,\"captureOrphanTtlMinutes\":0}";
        let mut cfg: AppConfig =
            serde_json::from_str(bom_raw.trim_start_matches('\u{feff}')).expect("legacy json must parse");
        cfg.clamp();
        assert_eq!(cfg.bar_width, 1200);
        assert_eq!(cfg.side_width, 360);
        assert_eq!(cfg.vertical_height, 320);
        assert_eq!(cfg.capture_keep_messages, 20);
        assert_eq!(cfg.capture_orphan_ttl_minutes, 60);
    }

    #[test]
    fn save_to_path_atomically_replaces_existing_file_without_tmp_leftovers() {
        let dir = std::env::temp_dir().join(format!("atp-config-atomic-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let target = dir.join("config.json");

        let first = AppConfig {
            bar_width: 800,
            ..AppConfig::default()
        };
        first.save_to_path(&target).expect("initial save must succeed");

        let mut second = first.clone();
        second.bar_width = 920;
        second.show_tray_icon = false;
        second.save_to_path(&target).expect("atomic overwrite must succeed");

        let raw = fs::read_to_string(&target).expect("read config back");
        let parsed: AppConfig = serde_json::from_str(&raw).expect("parse written config");
        assert_eq!(parsed.bar_width, 920);
        assert!(!parsed.show_tray_icon);

        let leftover_tmps: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
            .collect();
        assert!(leftover_tmps.is_empty(), "temp config files leaked: {leftover_tmps:?}");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn deserialize_ignores_legacy_vision_field_for_backward_compatibility() {
        let legacy_json = r#"{
            "barWidth": 820,
            "activeHarness": "codex",
            "vision": {
                "preset": "pro_ai_workstation",
                "segmentationBackend": "gpu_sam2_small",
                "vlmBackend": "local_ollama",
                "autoPhotoMatting": true,
                "rebrushVlmAudit": true,
                "sidecarPort": 18765,
                "ollamaBaseUrl": "http://127.0.0.1:11434"
            },
            "allowSelfPick": true
        }"#;
        let mut cfg: AppConfig = serde_json::from_str(legacy_json)
            .expect("legacy config containing removed vision block must deserialize cleanly");
        cfg.clamp();
        assert_eq!(cfg.bar_width, 820);
        assert_eq!(cfg.active_harness, "codex");
        assert!(cfg.allow_self_pick);
        assert!(cfg.show_tray_icon);
        let serialized = serde_json::to_value(&cfg).expect("serialize cleaned config");
        assert!(
            serialized.get("vision").is_none(),
            "re-serialized config must no longer emit removed vision field"
        );
    }
}
