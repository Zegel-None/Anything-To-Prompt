use crate::config::AppConfig;
use crate::pick::adapters::{autocad_com, solidworks};
use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

pub const PROFILE_SCHEMA_VERSION: u32 = 2;
pub const DEFAULT_UIA_TIMEOUT_MS: u64 = 320;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiaPolicy {
    Preferred,
    WatchdogOnly,
    Forbidden,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroundingLayer {
    Uia,
    MsaaHitMap,
    StaticVisualHitMap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileSource {
    Builtin,
    Learned,
    Imported,
}

fn is_false(v: &bool) -> bool {
    !*v
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LearnedRegionRule {
    pub class_name: String,
    pub layout_kind: String, // "horizontal_ribbon" | "vertical_icon_strip" | "tree_or_menu_rows" | "icon_card_grid" | "auto"
    #[serde(default)]
    pub is_popup_menu: bool,
    #[serde(default)]
    pub discovered_count: usize,
    /// Legacy Scheme B flag; kept for deserialization backwards compatibility and stripped on v2 migration.
    #[serde(default, skip_serializing_if = "is_false")]
    pub auto_wake_omniparser: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUiProfile {
    pub schema_version: u32,
    pub exe_name: String,
    pub display_name: String,
    pub source: ProfileSource,
    pub uia_policy: UiaPolicy,
    pub preferred_layers: Vec<GroundingLayer>,
    pub ignore_background: bool,
    #[serde(default)]
    pub status_bar_classes: Vec<String>,
    #[serde(default)]
    pub toolbar_classes: Vec<String>,
    #[serde(default)]
    pub ignore_canvas_classes: Vec<String>,
    #[serde(default)]
    pub learned_regions: Vec<LearnedRegionRule>,
    #[serde(default)]
    pub semantic_adapter: Option<String>,
    #[serde(default = "default_uia_timeout_ms")]
    pub uia_timeout_ms: u64,
    #[serde(default)]
    pub learned_at_unix: i64,
    #[serde(default)]
    pub notes: String,
}

fn default_uia_timeout_ms() -> u64 {
    DEFAULT_UIA_TIMEOUT_MS
}

pub fn normalize_exe_key(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('"');
    let base = trimmed
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(trimmed)
        .trim()
        .to_ascii_lowercase();
    if base.is_empty() {
        return String::new();
    }
    if base.ends_with(".exe") {
        base
    } else {
        format!("{base}.exe")
    }
}

pub fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Hard safety invariants that no learned or imported profile may ever violate.
pub fn enforce_hard_invariants(profile: &mut AppUiProfile) {
    profile.schema_version = PROFILE_SCHEMA_VERSION;
    profile.exe_name = normalize_exe_key(&profile.exe_name);
    // Avoid threshold inversion against `HOVER_TRANSACTION_TIMEOUT_MS` (150ms):
    // promote legacy <= 150ms budgets to `DEFAULT_UIA_TIMEOUT_MS` (320ms).
    if profile.uia_timeout_ms <= 150 {
        profile.uia_timeout_ms = DEFAULT_UIA_TIMEOUT_MS;
    } else {
        profile.uia_timeout_ms = profile.uia_timeout_ms.clamp(160, 800);
    }

    // Hard rule: NEVER touch UIAutomation on SLDWORKS.exe.
    if solidworks::is_solidworks_exe(&profile.exe_name) {
        profile.uia_policy = UiaPolicy::Forbidden;
        profile.preferred_layers.retain(|l| *l != GroundingLayer::Uia);
        if profile.preferred_layers.is_empty() {
            profile.preferred_layers = vec![
                GroundingLayer::MsaaHitMap,
                GroundingLayer::StaticVisualHitMap,
            ];
        }
        profile.ignore_background = true;
        profile.semantic_adapter = Some("solidworks".to_string());
    }

    // Hard rule: NEVER touch UIAutomation on blender.exe, and never ignore `ghost_windowclass`
    // (which is Blender's main window class and must remain eligible for StaticVisualHitMap).
    if profile.exe_name == "blender.exe" {
        profile.uia_policy = UiaPolicy::Forbidden;
        profile.preferred_layers.retain(|l| *l != GroundingLayer::Uia);
        if profile.preferred_layers.is_empty() {
            profile.preferred_layers = vec![GroundingLayer::StaticVisualHitMap];
        }
        profile
            .ignore_canvas_classes
            .retain(|c| !c.eq_ignore_ascii_case("ghost_windowclass"));
    }

    // Bind AutoCAD semantic adapter when missing on builtin or legacy persisted profiles.
    if autocad_com::is_autocad_exe(&profile.exe_name) && profile.semantic_adapter.is_none() {
        profile.semantic_adapter = Some("autocad".to_string());
    }

    // Hard rule: Builtin `UiaPolicy::Preferred` apps (Edge/Chrome/Explorer/IDE/Office/WPS/Visio/Terminal)
    // must NEVER be downgraded to `UiaPolicy::Forbidden`.
    if is_builtin_uia_preferred(&profile.exe_name) && profile.uia_policy == UiaPolicy::Forbidden {
        profile.uia_policy = UiaPolicy::Preferred;
        if !profile.preferred_layers.contains(&GroundingLayer::Uia) {
            profile.preferred_layers.insert(0, GroundingLayer::Uia);
        }
    }

    if profile.uia_policy == UiaPolicy::Forbidden {
        profile.preferred_layers.retain(|l| *l != GroundingLayer::Uia);
    }
    if profile.preferred_layers.is_empty() {
        profile.preferred_layers = vec![
            GroundingLayer::MsaaHitMap,
            GroundingLayer::StaticVisualHitMap,
        ];
    }
    profile.ignore_background =
        crate::pick::should_ignore_background_for_app(&profile.exe_name, "");
}

pub fn default_unknown_profile(exe_name: &str) -> AppUiProfile {
    let key = normalize_exe_key(exe_name);
    let display = key
        .strip_suffix(".exe")
        .unwrap_or(&key)
        .to_string();
    let mut p = AppUiProfile {
        schema_version: PROFILE_SCHEMA_VERSION,
        exe_name: key,
        display_name: if display.is_empty() {
            "Unknown App".to_string()
        } else {
            display
        },
        source: ProfileSource::Builtin,
        uia_policy: UiaPolicy::WatchdogOnly,
        preferred_layers: vec![
            GroundingLayer::Uia,
            GroundingLayer::MsaaHitMap,
            GroundingLayer::StaticVisualHitMap,
        ],
        ignore_background: false,
        status_bar_classes: vec![
            "msctls_statusbar32".to_string(),
            "afx:statusbar".to_string(),
            "statusbar".to_string(),
        ],
        toolbar_classes: vec![
            "afx:toolbar".to_string(),
            "toolbarwindow32".to_string(),
            "afxcontrolbar".to_string(),
            "bcgptoolbar".to_string(),
        ],
        ignore_canvas_classes: Vec::new(),
        learned_regions: Vec::new(),
        semantic_adapter: None,
        uia_timeout_ms: DEFAULT_UIA_TIMEOUT_MS,
        learned_at_unix: 0,
        notes: "Default fallback profile".to_string(),
    };
    enforce_hard_invariants(&mut p);
    p
}

#[allow(clippy::too_many_arguments)]
fn builtin_entry_raw(
    exe: &str,
    display: &str,
    uia_policy: UiaPolicy,
    layers: &[GroundingLayer],
    ignore_bg: bool,
    semantic: Option<&str>,
    toolbars: &[&str],
    canvases: &[&str],
    notes: &str,
) -> AppUiProfile {
    AppUiProfile {
        schema_version: PROFILE_SCHEMA_VERSION,
        exe_name: normalize_exe_key(exe),
        display_name: display.to_string(),
        source: ProfileSource::Builtin,
        uia_policy,
        preferred_layers: layers.to_vec(),
        ignore_background: ignore_bg,
        status_bar_classes: vec![
            "msctls_statusbar32".to_string(),
            "afx:statusbar".to_string(),
            "statusbar".to_string(),
        ],
        toolbar_classes: toolbars.iter().map(|s| s.to_ascii_lowercase()).collect(),
        ignore_canvas_classes: canvases.iter().map(|s| s.to_ascii_lowercase()).collect(),
        learned_regions: Vec::new(),
        semantic_adapter: semantic.map(|s| s.to_string()),
        uia_timeout_ms: DEFAULT_UIA_TIMEOUT_MS,
        learned_at_unix: 0,
        notes: notes.to_string(),
    }
}

fn builtin_entries_raw() -> Vec<AppUiProfile> {
    use GroundingLayer::*;
    use UiaPolicy::*;
    vec![
        builtin_entry_raw(
            "sldworks.exe",
            "SOLIDWORKS",
            Forbidden,
            &[StaticVisualHitMap, MsaaHitMap],
            true,
            Some("solidworks"),
            &["afx:toolbar", "afxcontrolbar", "toolbarwindow32", "bcgp"],
            &["afxframeorview", "mdiclient", "opengl", "swgraphics"],
            "Zero-UIA CAD profile: Static Visual Hit-Map v2 + MSAA for CommandManager + COM L4 for 3D entities.",
        ),
        builtin_entry_raw(
            "chrome.exe",
            "Google Chrome",
            Preferred,
            &[Uia, StaticVisualHitMap],
            false,
            Some("browser"),
            &[],
            &[],
            "Chromium accessibility tree fast path.",
        ),
        builtin_entry_raw(
            "msedge.exe",
            "Microsoft Edge",
            Preferred,
            &[Uia, StaticVisualHitMap],
            false,
            Some("browser"),
            &[],
            &[],
            "Chromium accessibility tree fast path.",
        ),
        builtin_entry_raw(
            "code.exe",
            "VS Code",
            Preferred,
            &[Uia, StaticVisualHitMap],
            false,
            Some("ide"),
            &[],
            &[],
            "Electron IDE accessibility fast path.",
        ),
        builtin_entry_raw(
            "antigravity.exe",
            "Antigravity",
            Preferred,
            &[Uia, StaticVisualHitMap],
            false,
            Some("ide"),
            &[],
            &[],
            "Antigravity desktop accessibility fast path.",
        ),
        builtin_entry_raw(
            "cursor.exe",
            "Cursor",
            Preferred,
            &[Uia, StaticVisualHitMap],
            false,
            Some("ide"),
            &[],
            &[],
            "Electron IDE accessibility fast path.",
        ),
        builtin_entry_raw(
            "excel.exe",
            "Microsoft Excel",
            Preferred,
            &[Uia, MsaaHitMap, StaticVisualHitMap],
            false,
            Some("office"),
            &["netuihwnd"],
            &["excel7"],
            "Office Ribbon via UIA + worksheet grid via Office semantic adapter.",
        ),
        builtin_entry_raw(
            "winword.exe",
            "Microsoft Word",
            Preferred,
            &[Uia, MsaaHitMap, StaticVisualHitMap],
            false,
            Some("office"),
            &["netuihwnd"],
            &["_wwg"],
            "Office Ribbon via UIA + document canvas via Office semantic adapter.",
        ),
        builtin_entry_raw(
            "powerpnt.exe",
            "Microsoft PowerPoint",
            Preferred,
            &[Uia, MsaaHitMap, StaticVisualHitMap],
            false,
            Some("office"),
            &["netuihwnd"],
            &["mdiclient"],
            "Office Ribbon via UIA + slide canvas via Office semantic adapter.",
        ),
        builtin_entry_raw(
            "wps.exe",
            "WPS Office",
            Preferred,
            &[Uia, MsaaHitMap, StaticVisualHitMap],
            false,
            Some("office"),
            &[],
            &["mdiclass", "paneclassdc"],
            "WPS Ribbon + canvas semantic adapter.",
        ),
        builtin_entry_raw(
            "et.exe",
            "WPS Spreadsheets",
            Preferred,
            &[Uia, MsaaHitMap, StaticVisualHitMap],
            false,
            Some("office"),
            &[],
            &["mdiclass", "excel7", "xldesk"],
            "WPS Spreadsheets semantic adapter.",
        ),
        builtin_entry_raw(
            "wpp.exe",
            "WPS Presentation",
            Preferred,
            &[Uia, MsaaHitMap, StaticVisualHitMap],
            false,
            Some("office"),
            &[],
            &["mdiclass", "paneclassdc"],
            "WPS Presentation Ribbon via UIA + slide canvas via Office semantic adapter.",
        ),
        builtin_entry_raw(
            "visio.exe",
            "Microsoft Visio",
            Preferred,
            &[Uia, MsaaHitMap, StaticVisualHitMap],
            false,
            Some("visio"),
            &["netuihwnd"],
            &[],
            "Visio Ribbon via UIA + diagram canvas via Visio COM semantic adapter.",
        ),
        builtin_entry_raw(
            "acrobat.exe",
            "Adobe Acrobat",
            WatchdogOnly,
            &[Uia, MsaaHitMap, StaticVisualHitMap],
            false,
            Some("pdf"),
            &[],
            &[],
            "PDF reader via PDF semantic adapter + local WinRT OCR fallback.",
        ),
        builtin_entry_raw(
            "acrord32.exe",
            "Adobe Acrobat Reader",
            WatchdogOnly,
            &[Uia, MsaaHitMap, StaticVisualHitMap],
            false,
            Some("pdf"),
            &[],
            &[],
            "PDF reader via PDF semantic adapter + local WinRT OCR fallback.",
        ),
        builtin_entry_raw(
            "sumatrapdf.exe",
            "SumatraPDF",
            WatchdogOnly,
            &[Uia, StaticVisualHitMap],
            false,
            Some("pdf"),
            &[],
            &[],
            "Lightweight MuPDF reader via PDF semantic adapter + local WinRT OCR fallback.",
        ),
        builtin_entry_raw(
            "foxitpdfreader.exe",
            "Foxit PDF Reader",
            WatchdogOnly,
            &[Uia, MsaaHitMap, StaticVisualHitMap],
            false,
            Some("pdf"),
            &[],
            &[],
            "Foxit PDF reader via PDF semantic adapter + local WinRT OCR fallback.",
        ),
        builtin_entry_raw(
            "foxitreader.exe",
            "Foxit Reader",
            WatchdogOnly,
            &[Uia, MsaaHitMap, StaticVisualHitMap],
            false,
            Some("pdf"),
            &[],
            &[],
            "Foxit Reader via PDF semantic adapter + local WinRT OCR fallback.",
        ),
        builtin_entry_raw(
            "pdfxedit.exe",
            "PDF-XChange Editor",
            WatchdogOnly,
            &[Uia, MsaaHitMap, StaticVisualHitMap],
            false,
            Some("pdf"),
            &[],
            &[],
            "PDF-XChange Editor via PDF semantic adapter + local WinRT OCR fallback.",
        ),
        builtin_entry_raw(
            "explorer.exe",
            "File Explorer",
            Preferred,
            &[Uia, MsaaHitMap],
            false,
            Some("explorer"),
            &[],
            &[],
            "Windows Explorer shell + file metadata enrichment.",
        ),
        builtin_entry_raw(
            "windowsterminal.exe",
            "Windows Terminal",
            Preferred,
            &[Uia],
            false,
            Some("terminal"),
            &[],
            &[],
            "Terminal console UIA text surface.",
        ),
        builtin_entry_raw(
            "pwsh.exe",
            "PowerShell",
            Preferred,
            &[Uia],
            false,
            Some("terminal"),
            &[],
            &[],
            "Terminal console UIA text surface.",
        ),
        builtin_entry_raw(
            "cmd.exe",
            "Command Prompt",
            Preferred,
            &[Uia],
            false,
            Some("terminal"),
            &[],
            &[],
            "Terminal console UIA text surface.",
        ),
        builtin_entry_raw(
            "acad.exe",
            "AutoCAD",
            WatchdogOnly,
            &[MsaaHitMap, StaticVisualHitMap, Uia],
            true,
            Some("autocad"),
            &["afx:toolbar", "afxcontrolbar", "toolbarwindow32"],
            &["afxmdiframe", "afxframeorview"],
            "CAD canvas background ignored; toolbar buttons via Hit-Map + drawing entities via AutoCAD COM adapter.",
        ),
        builtin_entry_raw(
            "blender.exe",
            "Blender",
            Forbidden,
            &[StaticVisualHitMap],
            true,
            None,
            &["ghost_windowclass"],
            &[],
            "Pure OpenGL/Vulkan owner-drawn UI; static visual Hit-Map.",
        ),
        builtin_entry_raw(
            "photoshop.exe",
            "Adobe Photoshop",
            WatchdogOnly,
            &[StaticVisualHitMap, Uia, MsaaHitMap],
            false,
            None,
            &["owl.dock", "owl.tabpane", "owl.controlbar"],
            &["psviewc"],
            "Owner-drawn creative toolbar via Hit-Map.",
        ),
        builtin_entry_raw(
            "mstsc.exe",
            "Remote Desktop",
            Forbidden,
            &[StaticVisualHitMap],
            false,
            None,
            &["ihwindowclass", "opwindowclass"],
            &[],
            "Remote bitmap stream; pure static visual Hit-Map.",
        ),
        builtin_entry_raw(
            "todesk.exe",
            "ToDesk",
            Forbidden,
            &[StaticVisualHitMap],
            false,
            None,
            &[],
            &[],
            "Remote desktop bitmap stream; pure static visual Hit-Map.",
        ),
        builtin_entry_raw(
            "sunloginclient.exe",
            "Sunlogin",
            Forbidden,
            &[StaticVisualHitMap],
            false,
            None,
            &[],
            &[],
            "Remote desktop bitmap stream; pure static visual Hit-Map.",
        ),
    ]
}

static BUILTIN_MAP: OnceLock<HashMap<String, AppUiProfile>> = OnceLock::new();

fn builtin_map() -> &'static HashMap<String, AppUiProfile> {
    BUILTIN_MAP.get_or_init(|| {
        let mut map = HashMap::new();
        for p in builtin_entries_raw() {
            map.insert(p.exe_name.clone(), p);
        }
        map
    })
}

/// Returns `true` when `exe_name` is a builtin `UiaPolicy::Preferred` application
/// (browsers, File Explorer, IDEs, Office/WPS/Visio, terminals) that must never be
/// downgraded to `UiaPolicy::Forbidden`.
pub fn is_builtin_uia_preferred(exe_name: &str) -> bool {
    let key = normalize_exe_key(exe_name);
    if key.is_empty() {
        return false;
    }
    builtin_map()
        .get(&key)
        .is_some_and(|p| p.uia_policy == UiaPolicy::Preferred)
}

/// Returns a copy of the builtin profile for `exe_name`, if one exists.
pub fn builtin_profile_for(exe_name: &str) -> Option<AppUiProfile> {
    let key = normalize_exe_key(exe_name);
    if key.is_empty() {
        return None;
    }
    builtin_map().get(&key).cloned().map(|mut p| {
        enforce_hard_invariants(&mut p);
        p
    })
}

pub fn builtin_app_profiles() -> Vec<AppUiProfile> {
    builtin_entries_raw()
        .into_iter()
        .map(|mut p| {
            enforce_hard_invariants(&mut p);
            p
        })
        .collect()
}

pub fn profiles_dir() -> PathBuf {
    AppConfig::local_data_dir().join("ui-profiles")
}

#[cfg(not(test))]
fn profile_file_path(exe_key: &str) -> PathBuf {
    let stem = exe_key
        .strip_suffix(".exe")
        .unwrap_or(exe_key)
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect::<String>();
    profiles_dir().join(format!("{stem}.atp-profile.json"))
}

struct ProfileStore {
    builtins: HashMap<String, AppUiProfile>,
    overrides: HashMap<String, AppUiProfile>,
    loaded_disk: bool,
}

static PROFILE_STORE: OnceLock<Mutex<ProfileStore>> = OnceLock::new();

fn store() -> &'static Mutex<ProfileStore> {
    PROFILE_STORE.get_or_init(|| {
        let mut builtins = HashMap::new();
        for p in builtin_app_profiles() {
            builtins.insert(p.exe_name.clone(), p);
        }
        Mutex::new(ProfileStore {
            builtins,
            overrides: HashMap::new(),
            loaded_disk: false,
        })
    })
}

fn ensure_disk_loaded(st: &mut ProfileStore) {
    if st.loaded_disk {
        return;
    }
    st.loaded_disk = true;
    #[cfg(test)]
    {
        // Unit tests must never read or write the host's real `%LOCALAPPDATA%`.
    }
    #[cfg(not(test))]
    {
        let dir = profiles_dir();
        let Ok(entries) = fs::read_dir(&dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if !name.ends_with(".atp-profile.json") {
                continue;
            }
            if let Ok(raw) = fs::read_to_string(&path) {
                let cleaned = raw.trim_start_matches('\u{feff}');
                if let Ok(mut prof) = serde_json::from_str::<AppUiProfile>(cleaned) {
                    enforce_hard_invariants(&mut prof);
                    if !prof.exe_name.is_empty() {
                        st.overrides.insert(prof.exe_name.clone(), prof);
                    }
                }
            }
        }
    }
}

/// Returns `true` if the exe already has either a builtin factory profile or a learned/imported disk profile.
pub fn is_known_profile(exe_name: &str) -> bool {
    let key = normalize_exe_key(exe_name);
    if key.is_empty() {
        return true;
    }
    let Ok(mut st) = store().lock() else {
        return false;
    };
    ensure_disk_loaded(&mut st);
    st.overrides.contains_key(&key) || st.builtins.contains_key(&key)
}

/// Returns the persisted/base profile (`Imported/Learned > Builtin > DefaultUnknown`)
/// WITHOUT ephemeral in-memory session backoff overlays.
pub fn get_persisted_profile(exe_name: &str) -> AppUiProfile {
    let key = normalize_exe_key(exe_name);
    if key.is_empty() {
        return default_unknown_profile("");
    }
    let mut prof = if let Ok(mut st) = store().lock() {
        ensure_disk_loaded(&mut st);
        if let Some(p) = st.overrides.get(&key) {
            p.clone()
        } else if let Some(p) = st.builtins.get(&key) {
            p.clone()
        } else {
            default_unknown_profile(&key)
        }
    } else {
        default_unknown_profile(&key)
    };
    enforce_hard_invariants(&mut prof);
    prof
}

/// Returns the effective runtime profile at an explicit timestamp `now`, layering any active
/// in-memory `SessionBackoffState` on top of the persisted/builtin profile.
pub fn get_effective_profile_at(exe_name: &str, now: Instant) -> AppUiProfile {
    let key = normalize_exe_key(exe_name);
    if key.is_empty() {
        return default_unknown_profile("");
    }
    let mut prof = get_persisted_profile(&key);
    crate::pick::self_heal::apply_session_backoff_overlay(&key, &mut prof, now);
    enforce_hard_invariants(&mut prof);
    prof
}

/// Returns the effective profile for `exe_name` (`SessionBackoff > Imported/Learned > Builtin > DefaultUnknown`),
/// always re-enforcing hard safety invariants (e.g. `SLDWORKS.exe` / `blender.exe` zero-UIA and
/// Builtin `Preferred` never downgraded to `Forbidden`).
pub fn get_effective_profile(exe_name: &str) -> AppUiProfile {
    get_effective_profile_at(exe_name, Instant::now())
}

pub fn save_learned_profile(mut profile: AppUiProfile) -> Result<AppUiProfile> {
    enforce_hard_invariants(&mut profile);
    if profile.exe_name.is_empty() {
        return Err(anyhow!("profile exe_name cannot be empty"));
    }
    if profile.learned_at_unix == 0 {
        profile.learned_at_unix = now_unix_secs();
    }
    #[cfg(not(test))]
    {
        let dir = profiles_dir();
        fs::create_dir_all(&dir)?;
        let path = profile_file_path(&profile.exe_name);
        let json = serde_json::to_string_pretty(&profile)?;
        fs::write(&path, json.as_bytes())?;
    }

    if let Ok(mut st) = store().lock() {
        ensure_disk_loaded(&mut st);
        st.overrides.insert(profile.exe_name.clone(), profile.clone());
    }
    Ok(profile)
}

pub fn reset_learned_profile(exe_name: &str) -> Result<bool> {
    let key = normalize_exe_key(exe_name);
    if key.is_empty() {
        return Ok(false);
    }
    #[cfg(not(test))]
    let existed = {
        let path = profile_file_path(&key);
        let ex = path.exists();
        if ex {
            let _ = fs::remove_file(&path);
        }
        ex
    };
    #[cfg(test)]
    let mut existed = false;
    if let Ok(mut st) = store().lock() {
        ensure_disk_loaded(&mut st);
        let removed = st.overrides.remove(&key).is_some();
        #[cfg(test)]
        {
            existed = removed;
        }
        #[cfg(not(test))]
        let _ = removed;
    }
    Ok(existed)
}

pub fn list_all_profiles() -> Vec<AppUiProfile> {
    let Ok(mut st) = store().lock() else {
        return builtin_app_profiles();
    };
    ensure_disk_loaded(&mut st);
    let mut merged: HashMap<String, AppUiProfile> = st.builtins.clone();
    for (k, v) in &st.overrides {
        merged.insert(k.clone(), v.clone());
    }
    let mut out: Vec<AppUiProfile> = merged.into_values().collect();
    out.sort_by(|a, b| {
        let rank = |s: ProfileSource| match s {
            ProfileSource::Imported => 0,
            ProfileSource::Learned => 1,
            ProfileSource::Builtin => 2,
        };
        rank(a.source)
            .cmp(&rank(b.source))
            .then_with(|| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()))
    });
    out
}

pub fn export_profile_json(exe_name: &str) -> Result<String> {
    let prof = get_persisted_profile(exe_name);
    Ok(serde_json::to_string_pretty(&prof)?)
}

pub fn import_profile_json(raw_json: &str) -> Result<AppUiProfile> {
    let mut prof: AppUiProfile = serde_json::from_str(raw_json)
        .map_err(|e| anyhow!("软件适配卡 JSON 格式无效: {e}"))?;
    prof.source = ProfileSource::Imported;
    prof.learned_at_unix = now_unix_secs();
    save_learned_profile(prof)
}

pub fn upsert_learned_region(exe_name: &str, rule: LearnedRegionRule) -> Result<AppUiProfile> {
    let mut prof = get_persisted_profile(exe_name);
    let cls_norm = rule.class_name.to_ascii_lowercase();
    if let Some(existing) = prof
        .learned_regions
        .iter_mut()
        .find(|r| r.class_name.eq_ignore_ascii_case(&cls_norm))
    {
        if !rule.layout_kind.eq_ignore_ascii_case("auto") || existing.layout_kind.is_empty() {
            existing.layout_kind = rule.layout_kind;
        }
        existing.is_popup_menu = existing.is_popup_menu || rule.is_popup_menu;
        existing.discovered_count = existing.discovered_count.max(rule.discovered_count);
        existing.auto_wake_omniparser = existing.auto_wake_omniparser || rule.auto_wake_omniparser;
    } else {
        let mut r = rule;
        r.class_name = cls_norm;
        prof.learned_regions.push(r);
    }
    if prof.source == ProfileSource::Builtin {
        prof.source = ProfileSource::Learned;
    }
    prof.learned_at_unix = now_unix_secs();
    save_learned_profile(prof)
}

/// Scheme B lookup: returns `true` when this `(exe_name, container_class)` previously proved
/// that waking OmniParser v2 discovers significantly more controls than static segmentation.
pub fn should_auto_wake_omniparser(exe_name: &str, class_name: &str) -> bool {
    let cls_norm = class_name.trim().to_ascii_lowercase();
    if exe_name.trim().is_empty() || cls_norm.is_empty() {
        return false;
    }
    let prof = get_effective_profile(exe_name);
    prof.learned_regions
        .iter()
        .any(|r| r.auto_wake_omniparser && r.class_name.eq_ignore_ascii_case(&cls_norm))
}

/// Scheme B persistence: remembers strategy preference (`auto_wake_omniparser = true`) for this
/// `(exe_name, container_class)` — never stores pixel coordinates.
pub fn record_auto_wake_omniparser(
    exe_name: &str,
    class_name: &str,
    discovered_count: usize,
) -> Result<AppUiProfile> {
    upsert_learned_region(
        exe_name,
        LearnedRegionRule {
            class_name: class_name.to_ascii_lowercase(),
            layout_kind: "auto".to_string(),
            is_popup_menu: false,
            discovered_count,
            auto_wake_omniparser: true,
        },
    )
}

/// Self-heals stale on-disk Scheme B `auto_wake_omniparser = true` flags when a `UiaPolicy::Preferred`
/// application proves healthy native UIA hits, preventing OmniParser from hijacking native apps on restart.
pub fn clear_auto_wake_omniparser(exe_name: &str) -> bool {
    let key = normalize_exe_key(exe_name);
    if key.is_empty() {
        return false;
    }
    let mut prof = get_persisted_profile(&key);
    if prof.uia_policy != UiaPolicy::Preferred {
        return false;
    }
    let mut changed = false;
    for r in &mut prof.learned_regions {
        if r.auto_wake_omniparser {
            r.auto_wake_omniparser = false;
            changed = true;
        }
    }
    if changed {
        let _ = save_learned_profile(prof);
    }
    changed
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetoxReport {
    pub scanned_files: usize,
    pub migrated_files: usize,
    pub skipped_already_v2: usize,
    pub restored_uia_profiles: Vec<String>,
    pub cleared_auto_wake_flags: usize,
    pub failed_files: Vec<String>,
}

fn ensure_uia_first_layers(layers: &mut Vec<GroundingLayer>) {
    let had_msaa = layers.contains(&GroundingLayer::MsaaHitMap);
    let mut next = Vec::with_capacity(3);
    next.push(GroundingLayer::Uia);
    if had_msaa {
        next.push(GroundingLayer::MsaaHitMap);
    }
    next.push(GroundingLayer::StaticVisualHitMap);
    *layers = next;
}

/// Applies schema v2 migration and detox transformations to a single profile in-place.
/// Returns `(needs_rewrite, restored_uia, cleared_auto_wake_count)`.
fn detox_profile_record(prof: &mut AppUiProfile) -> (bool, bool, usize) {
    let was_older_schema = prof.schema_version < PROFILE_SCHEMA_VERSION;
    let orig_policy = prof.uia_policy;
    let orig_layers = prof.preferred_layers.clone();
    let orig_timeout = prof.uia_timeout_ms;
    let orig_notes = prof.notes.clone();
    let orig_display = prof.display_name.clone();
    let orig_adapter = prof.semantic_adapter.clone();
    let orig_canvases = prof.ignore_canvas_classes.clone();

    prof.exe_name = normalize_exe_key(&prof.exe_name);

    // Always scrub legacy `autoWakeOmniparser: true` dead flags from learned regions.
    let mut cleared_auto_wake = 0usize;
    for r in &mut prof.learned_regions {
        if r.auto_wake_omniparser {
            r.auto_wake_omniparser = false;
            cleared_auto_wake += 1;
        }
    }

    let notes_healed = prof.notes.starts_with("auto-healed");
    let notes_probed_uia_ok = prof.notes.starts_with("auto-probed:")
        && prof.notes.contains("uia_ok=true")
        && prof.notes.contains("timeout=false");

    if let Some(builtin) = builtin_profile_for(&prof.exe_name) {
        if builtin.uia_policy == UiaPolicy::Preferred
            && (prof.source == ProfileSource::Learned || prof.uia_policy == UiaPolicy::Forbidden)
        {
            let needs_restore = was_older_schema
                || prof.uia_policy != UiaPolicy::Preferred
                || prof.preferred_layers.first() != Some(&GroundingLayer::Uia)
                || notes_healed
                || notes_probed_uia_ok;
            if needs_restore {
                prof.uia_policy = UiaPolicy::Preferred;
                prof.preferred_layers = builtin.preferred_layers.clone();
                if prof.semantic_adapter.is_none() {
                    prof.semantic_adapter = builtin.semantic_adapter.clone();
                }
                let bare_stem = prof.exe_name.strip_suffix(".exe").unwrap_or(&prof.exe_name);
                if prof.display_name.is_empty()
                    || prof.display_name.eq_ignore_ascii_case(bare_stem)
                {
                    prof.display_name = builtin.display_name.clone();
                }
                if notes_healed || notes_probed_uia_ok {
                    prof.notes = builtin.notes.clone();
                }
            }
        } else if builtin.uia_policy == UiaPolicy::WatchdogOnly
            && prof.source == ProfileSource::Learned
            && was_older_schema
            && notes_healed
            && prof.uia_policy == UiaPolicy::Forbidden
        {
            prof.uia_policy = builtin.uia_policy;
            prof.preferred_layers = builtin.preferred_layers.clone();
            prof.notes = builtin.notes.clone();
        }
    } else if prof.source == ProfileSource::Learned
        && (was_older_schema || notes_healed || notes_probed_uia_ok)
    {
        let is_atp_self = prof.exe_name == "anything-to-prompt.exe";
        let poisoned_watchdog_or_layer = notes_probed_uia_ok
            && (prof.uia_policy != UiaPolicy::Preferred
                || prof.preferred_layers.first() != Some(&GroundingLayer::Uia));
        if poisoned_watchdog_or_layer
            || (is_atp_self
                && (prof.uia_policy != UiaPolicy::Preferred
                    || prof.preferred_layers.first() != Some(&GroundingLayer::Uia)))
        {
            prof.uia_policy = UiaPolicy::Preferred;
            ensure_uia_first_layers(&mut prof.preferred_layers);
            if notes_healed {
                prof.notes = "migrated-v2: restored healthy UIA profile".to_string();
            }
        } else if notes_healed {
            if prof.uia_policy == UiaPolicy::Forbidden {
                prof.uia_policy = UiaPolicy::WatchdogOnly;
            }
            ensure_uia_first_layers(&mut prof.preferred_layers);
            prof.notes = "migrated-v2: lifted legacy self-heal blacklist".to_string();
        }
    }

    if prof.uia_timeout_ms <= 150 {
        prof.uia_timeout_ms = DEFAULT_UIA_TIMEOUT_MS;
    }
    prof.schema_version = PROFILE_SCHEMA_VERSION;
    enforce_hard_invariants(prof);

    let restored_uia = (orig_policy != prof.uia_policy && prof.uia_policy != UiaPolicy::Forbidden)
        || (orig_layers.first() != Some(&GroundingLayer::Uia)
            && prof.preferred_layers.first() == Some(&GroundingLayer::Uia));
    let changed = was_older_schema
        || cleared_auto_wake > 0
        || orig_policy != prof.uia_policy
        || orig_layers != prof.preferred_layers
        || orig_timeout != prof.uia_timeout_ms
        || orig_notes != prof.notes
        || orig_display != prof.display_name
        || orig_adapter != prof.semantic_adapter
        || orig_canvases != prof.ignore_canvas_classes;

    (changed, restored_uia, cleared_auto_wake)
}

/// Idempotent schema v2 migration and detox pass over all `*.atp-profile.json` files in `dir`.
/// Always writes UTF-8 without BOM and leaves valid v2 files untouched on subsequent runs.
pub fn migrate_and_detox_profiles_in(dir: &Path) -> DetoxReport {
    let mut report = DetoxReport::default();
    let Ok(entries) = fs::read_dir(dir) else {
        return report;
    };

    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|n| n.ends_with(".atp-profile.json"))
        })
        .collect();
    paths.sort();

    for path in paths {
        report.scanned_files += 1;
        let file_label = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("unknown")
            .to_string();
        let Ok(raw) = fs::read_to_string(&path) else {
            report.failed_files.push(file_label);
            continue;
        };
        let had_bom = raw.starts_with('\u{feff}');
        let cleaned = raw.trim_start_matches('\u{feff}');
        let Ok(mut prof) = serde_json::from_str::<AppUiProfile>(cleaned) else {
            report.failed_files.push(file_label);
            continue;
        };

        let (changed, restored_uia, cleared_auto_wake) = detox_profile_record(&mut prof);
        let has_dead_auto_wake_key = cleaned.contains("\"autoWakeOmniparser\"");
        if !changed && !had_bom && !has_dead_auto_wake_key {
            report.skipped_already_v2 += 1;
            continue;
        }

        report.cleared_auto_wake_flags += cleared_auto_wake;
        if restored_uia && !prof.exe_name.is_empty() {
            report.restored_uia_profiles.push(prof.exe_name.clone());
        }

        match serde_json::to_string_pretty(&prof) {
            Ok(json) => {
                if fs::write(&path, json.as_bytes()).is_ok() {
                    report.migrated_files += 1;
                } else {
                    report.failed_files.push(file_label);
                }
            }
            Err(_) => {
                report.failed_files.push(file_label);
            }
        }
    }

    report
}

/// One-time startup self-healing migration (`schema_version = 2`):
/// detoxes legacy poisoned `*.atp-profile.json` files in `profiles_dir()` and refreshes the
/// in-memory profile store so subsequent lookups observe the cleaned profiles immediately.
pub fn migrate_and_detox_profiles_on_startup() -> DetoxReport {
    let dir = profiles_dir();
    let report = migrate_and_detox_profiles_in(&dir);
    if report.migrated_files > 0 {
        if let Ok(mut st) = store().lock() {
            st.overrides.clear();
            st.loaded_disk = false;
        }
        log::info!(
            "[PROFILE-DETOX] schema v{}: scanned={}, migrated={}, restored_uia={:?}, cleared_auto_wake={}",
            PROFILE_SCHEMA_VERSION,
            report.scanned_files,
            report.migrated_files,
            report.restored_uia_profiles,
            report.cleared_auto_wake_flags
        );
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solidworks_hard_invariant_always_forbids_uia() {
        let mut p = AppUiProfile {
            schema_version: 1,
            exe_name: "SLDWORKS.EXE".to_string(),
            display_name: "SW".to_string(),
            source: ProfileSource::Imported,
            uia_policy: UiaPolicy::Preferred,
            preferred_layers: vec![GroundingLayer::Uia],
            ignore_background: false,
            status_bar_classes: vec![],
            toolbar_classes: vec![],
            ignore_canvas_classes: vec![],
            learned_regions: vec![],
            semantic_adapter: None,
            uia_timeout_ms: 5000,
            learned_at_unix: 0,
            notes: String::new(),
        };
        enforce_hard_invariants(&mut p);
        assert_eq!(p.exe_name, "sldworks.exe");
        assert_eq!(p.uia_policy, UiaPolicy::Forbidden);
        assert!(!p.preferred_layers.contains(&GroundingLayer::Uia));
        assert!(p.ignore_background);
        assert_eq!(p.semantic_adapter.as_deref(), Some("solidworks"));
        assert!(p.uia_timeout_ms <= 800);
    }

    #[test]
    fn builtin_catalog_covers_core_apps_and_normalizes_keys() {
        assert_eq!(normalize_exe_key(r"C:\Program Files\SOLIDWORKS\SLDWORKS.exe"), "sldworks.exe");
        assert_eq!(normalize_exe_key("Chrome"), "chrome.exe");

        let sw = get_effective_profile("SLDWORKS.exe");
        assert_eq!(sw.uia_policy, UiaPolicy::Forbidden);
        assert!(sw.ignore_background);

        let rdp = get_effective_profile("mstsc.exe");
        assert_eq!(rdp.uia_policy, UiaPolicy::Forbidden);
        assert_eq!(rdp.preferred_layers, vec![GroundingLayer::StaticVisualHitMap]);

        let chrome = get_effective_profile("chrome.exe");
        assert_eq!(chrome.uia_policy, UiaPolicy::Preferred);
    }

    #[test]
    fn profile_json_roundtrip_preserves_fields() {
        let orig = get_effective_profile("acad.exe");
        let json = serde_json::to_string_pretty(&orig).expect("serialize");
        let mut back: AppUiProfile = serde_json::from_str(&json).expect("deserialize");
        enforce_hard_invariants(&mut back);
        assert_eq!(back.exe_name, "acad.exe");
        assert_eq!(back.uia_policy, UiaPolicy::WatchdogOnly);
        assert!(back.ignore_background);
        assert_eq!(back.semantic_adapter.as_deref(), Some("autocad"));

        // Legacy persisted AutoCAD profile with `semantic_adapter: None` auto-binds `Some("autocad")`.
        back.semantic_adapter = None;
        enforce_hard_invariants(&mut back);
        assert_eq!(back.semantic_adapter.as_deref(), Some("autocad"));
    }

    #[test]
    fn learned_region_auto_wake_defaults_false_and_roundtrips() {
        let legacy_json = r#"{"className":"afx:toolbar","layoutKind":"horizontal_ribbon","isPopupMenu":false,"discoveredCount":12}"#;
        let parsed: LearnedRegionRule = serde_json::from_str(legacy_json).expect("legacy parse");
        assert!(!parsed.auto_wake_omniparser);

        let awakened = LearnedRegionRule {
            class_name: "afx:toolbar".to_string(),
            layout_kind: "auto".to_string(),
            is_popup_menu: false,
            discovered_count: 72,
            auto_wake_omniparser: true,
        };
        let encoded = serde_json::to_string(&awakened).expect("encode");
        let back: LearnedRegionRule = serde_json::from_str(&encoded).expect("decode");
        assert!(back.auto_wake_omniparser);
        assert_eq!(back.discovered_count, 72);
    }

    #[test]
    fn scheme_b_auto_wake_preserves_existing_non_auto_layout_kind() {
        let mut existing = LearnedRegionRule {
            class_name: "afx:toolbar".to_string(),
            layout_kind: "horizontal_ribbon".to_string(),
            is_popup_menu: false,
            discovered_count: 30,
            auto_wake_omniparser: false,
        };
        let incoming = LearnedRegionRule {
            class_name: "afx:toolbar".to_string(),
            layout_kind: "auto".to_string(),
            is_popup_menu: false,
            discovered_count: 72,
            auto_wake_omniparser: true,
        };
        if !incoming.layout_kind.eq_ignore_ascii_case("auto") || existing.layout_kind.is_empty() {
            existing.layout_kind = incoming.layout_kind;
        }
        existing.discovered_count = existing.discovered_count.max(incoming.discovered_count);
        existing.auto_wake_omniparser = existing.auto_wake_omniparser || incoming.auto_wake_omniparser;
        assert_eq!(existing.layout_kind, "horizontal_ribbon");
        assert!(existing.auto_wake_omniparser);
        assert_eq!(existing.discovered_count, 72);
    }

    #[test]
    fn builtin_profiles_include_wpp_visio_and_fix_blender_ghost_conflict() {
        let wpp = get_persisted_profile("wpp.exe");
        assert_eq!(wpp.uia_policy, UiaPolicy::Preferred);
        assert_eq!(wpp.semantic_adapter.as_deref(), Some("office"));
        assert_eq!(wpp.preferred_layers.first(), Some(&GroundingLayer::Uia));
        assert_eq!(wpp.uia_timeout_ms, DEFAULT_UIA_TIMEOUT_MS);

        let visio = get_persisted_profile("visio.exe");
        assert_eq!(visio.uia_policy, UiaPolicy::Preferred);
        assert_eq!(visio.semantic_adapter.as_deref(), Some("visio"));
        assert_eq!(visio.preferred_layers.first(), Some(&GroundingLayer::Uia));
        assert_eq!(visio.uia_timeout_ms, DEFAULT_UIA_TIMEOUT_MS);

        for pdf_exe in [
            "acrobat.exe",
            "acrord32.exe",
            "sumatrapdf.exe",
            "foxitpdfreader.exe",
            "foxitreader.exe",
            "pdfxedit.exe",
        ] {
            let pdf_prof = get_persisted_profile(pdf_exe);
            assert_eq!(
                pdf_prof.semantic_adapter.as_deref(),
                Some("pdf"),
                "{pdf_exe} must bind semantic_adapter=pdf"
            );
            assert!(
                !pdf_prof.ignore_background,
                "{pdf_exe} must keep ignore_background=false"
            );
            assert_eq!(pdf_prof.uia_policy, UiaPolicy::WatchdogOnly);
        }

        let blender = get_persisted_profile("blender.exe");
        assert_eq!(blender.uia_policy, UiaPolicy::Forbidden);
        assert!(!blender.preferred_layers.contains(&GroundingLayer::Uia));
        assert!(blender
            .toolbar_classes
            .iter()
            .any(|c| c.eq_ignore_ascii_case("ghost_windowclass")));
        assert!(!blender
            .ignore_canvas_classes
            .iter()
            .any(|c| c.eq_ignore_ascii_case("ghost_windowclass")));
    }

    #[test]
    fn default_uia_timeout_exceeds_hover_transaction_timeout() {
        assert_eq!(DEFAULT_UIA_TIMEOUT_MS, 320);
        assert!(
            DEFAULT_UIA_TIMEOUT_MS > crate::pick::uia_fast::HOVER_TRANSACTION_TIMEOUT_MS as u64
        );
        let mut legacy = default_unknown_profile("legacy_timeout_app.exe");
        legacy.uia_timeout_ms = 120;
        enforce_hard_invariants(&mut legacy);
        assert_eq!(legacy.uia_timeout_ms, 320);
        assert_eq!(legacy.schema_version, 2);
    }

    #[test]
    fn builtin_preferred_apps_cannot_be_downgraded_to_forbidden() {
        for exe in [
            "msedge.exe",
            "chrome.exe",
            "explorer.exe",
            "code.exe",
            "winword.exe",
            "excel.exe",
            "powerpnt.exe",
            "wps.exe",
            "et.exe",
            "wpp.exe",
            "visio.exe",
            "windowsterminal.exe",
            "pwsh.exe",
            "cmd.exe",
        ] {
            assert!(
                is_builtin_uia_preferred(exe),
                "{exe} should be builtin Preferred"
            );
            let mut p = get_persisted_profile(exe);
            p.uia_policy = UiaPolicy::Forbidden;
            p.preferred_layers = vec![GroundingLayer::StaticVisualHitMap];
            enforce_hard_invariants(&mut p);
            assert_eq!(
                p.uia_policy,
                UiaPolicy::Preferred,
                "{exe} must never downgrade to Forbidden"
            );
            assert!(
                p.preferred_layers.contains(&GroundingLayer::Uia),
                "{exe} must keep Uia layer"
            );
        }
    }

    #[test]
    fn blender_hard_invariant_always_forbids_uia_and_clears_ghost_ignore() {
        let mut p = AppUiProfile {
            schema_version: 1,
            exe_name: "BLENDER.EXE".to_string(),
            display_name: "Blender".to_string(),
            source: ProfileSource::Imported,
            uia_policy: UiaPolicy::Preferred,
            preferred_layers: vec![GroundingLayer::Uia],
            ignore_background: false,
            status_bar_classes: vec![],
            toolbar_classes: vec!["ghost_windowclass".to_string()],
            ignore_canvas_classes: vec!["ghost_windowclass".to_string()],
            learned_regions: vec![],
            semantic_adapter: None,
            uia_timeout_ms: 120,
            learned_at_unix: 0,
            notes: String::new(),
        };
        enforce_hard_invariants(&mut p);
        assert_eq!(p.exe_name, "blender.exe");
        assert_eq!(p.uia_policy, UiaPolicy::Forbidden);
        assert!(!p.preferred_layers.contains(&GroundingLayer::Uia));
        assert!(p.ignore_canvas_classes.is_empty());
        assert_eq!(p.uia_timeout_ms, DEFAULT_UIA_TIMEOUT_MS);
    }

    #[test]
    fn migrate_and_detox_profiles_in_cleans_poisoned_v1_json_idempotently() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let temp_dir = std::env::temp_dir().join(format!(
            "atp-profile-detox-test-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&temp_dir).expect("create temp dir");

        let msedge_v1 = r#"{
  "schemaVersion": 1,
  "exeName": "msedge.exe",
  "displayName": "Microsoft Edge",
  "source": "learned",
  "uiaPolicy": "forbidden",
  "preferredLayers": ["msaa_hit_map", "static_visual_hit_map"],
  "ignoreBackground": false,
  "statusBarClasses": [],
  "toolbarClasses": [],
  "ignoreCanvasClasses": [],
  "learnedRegions": [
    {"className": "chrome_widgetwin_1", "layoutKind": "auto", "isPopupMenu": false, "discoveredCount": 28, "autoWakeOmniparser": true}
  ],
  "semanticAdapter": "browser",
  "uiaTimeoutMs": 120,
  "learnedAtUnix": 1796303852,
  "notes": "auto-healed (uia_slow_or_stall): stepped off slow UIA"
}"#;
        let explorer_v1 = r#"{
  "schemaVersion": 1,
  "exeName": "explorer.exe",
  "displayName": "File Explorer",
  "source": "learned",
  "uiaPolicy": "forbidden",
  "preferredLayers": ["msaa_hit_map", "static_visual_hit_map"],
  "ignoreBackground": false,
  "statusBarClasses": [],
  "toolbarClasses": [],
  "ignoreCanvasClasses": [],
  "learnedRegions": [
    {"className": "systreeview32", "layoutKind": "auto", "isPopupMenu": false, "discoveredCount": 29, "autoWakeOmniparser": true}
  ],
  "semanticAdapter": "explorer",
  "uiaTimeoutMs": 120,
  "learnedAtUnix": 1796228457,
  "notes": "auto-healed (uia_slow_or_stall): stepped off slow UIA"
}"#;
        let wpp_v1 = r#"{
  "schemaVersion": 1,
  "exeName": "wpp.exe",
  "displayName": "wpp",
  "source": "learned",
  "uiaPolicy": "watchdog_only",
  "preferredLayers": ["static_visual_hit_map", "uia"],
  "ignoreBackground": false,
  "statusBarClasses": [],
  "toolbarClasses": [],
  "ignoreCanvasClasses": [],
  "learnedRegions": [],
  "semanticAdapter": null,
  "uiaTimeoutMs": 120,
  "learnedAtUnix": 1796259968,
  "notes": "auto-probed: win32_children=0, toolbars=0, msaa_items=0 (max 0ms), uia_ok=true (4ms, timeout=false)"
}"#;
        let atp_v1 = r#"{
  "schemaVersion": 1,
  "exeName": "anything-to-prompt.exe",
  "displayName": "anything-to-prompt",
  "source": "learned",
  "uiaPolicy": "watchdog_only",
  "preferredLayers": ["static_visual_hit_map", "uia"],
  "ignoreBackground": false,
  "statusBarClasses": [],
  "toolbarClasses": [],
  "ignoreCanvasClasses": [],
  "learnedRegions": [],
  "semanticAdapter": null,
  "uiaTimeoutMs": 120,
  "learnedAtUnix": 1796303890,
  "notes": "auto-probed: win32_children=5, toolbars=0, msaa_items=0 (max 0ms), uia_ok=true (5ms, timeout=false)"
}"#;
        let sldworks_v1 = r#"{
  "schemaVersion": 1,
  "exeName": "sldworks.exe",
  "displayName": "SOLIDWORKS",
  "source": "learned",
  "uiaPolicy": "forbidden",
  "preferredLayers": ["static_visual_hit_map", "msaa_hit_map"],
  "ignoreBackground": true,
  "statusBarClasses": [],
  "toolbarClasses": [],
  "ignoreCanvasClasses": ["afxframeorview"],
  "learnedRegions": [
    {"className": "systreeview32", "layoutKind": "auto", "isPopupMenu": false, "discoveredCount": 38, "autoWakeOmniparser": true}
  ],
  "semanticAdapter": "solidworks",
  "uiaTimeoutMs": 120,
  "learnedAtUnix": 1795740173,
  "notes": "Zero-UIA CAD profile."
}"#;
        let mstsc_v1 = r#"{
  "schemaVersion": 1,
  "exeName": "mstsc.exe",
  "displayName": "Remote Desktop",
  "source": "learned",
  "uiaPolicy": "forbidden",
  "preferredLayers": ["static_visual_hit_map"],
  "ignoreBackground": false,
  "statusBarClasses": [],
  "toolbarClasses": [],
  "ignoreCanvasClasses": [],
  "learnedRegions": [
    {"className": "rail_window", "layoutKind": "auto", "isPopupMenu": false, "discoveredCount": 17, "autoWakeOmniparser": true}
  ],
  "semanticAdapter": null,
  "uiaTimeoutMs": 120,
  "learnedAtUnix": 1795948489,
  "notes": "Remote bitmap stream."
}"#;

        fs::write(temp_dir.join("msedge.atp-profile.json"), msedge_v1).expect("write msedge");
        fs::write(temp_dir.join("explorer.atp-profile.json"), explorer_v1).expect("write explorer");
        fs::write(temp_dir.join("wpp.atp-profile.json"), wpp_v1).expect("write wpp");
        fs::write(temp_dir.join("anything-to-prompt.atp-profile.json"), atp_v1).expect("write atp");
        fs::write(temp_dir.join("sldworks.atp-profile.json"), sldworks_v1).expect("write sw");
        // Prefix mstsc with UTF-8 BOM to prove migration strips BOM and writes clean UTF-8.
        let mut mstsc_with_bom = vec![0xEF, 0xBB, 0xBF];
        mstsc_with_bom.extend_from_slice(mstsc_v1.as_bytes());
        fs::write(temp_dir.join("mstsc.atp-profile.json"), mstsc_with_bom).expect("write mstsc");

        let report1 = migrate_and_detox_profiles_in(&temp_dir);
        assert_eq!(report1.scanned_files, 6);
        assert_eq!(report1.migrated_files, 6);
        assert_eq!(report1.skipped_already_v2, 0);
        assert_eq!(report1.cleared_auto_wake_flags, 4);
        assert!(report1.failed_files.is_empty());
        assert!(report1.restored_uia_profiles.contains(&"msedge.exe".to_string()));
        assert!(report1.restored_uia_profiles.contains(&"explorer.exe".to_string()));
        assert!(report1.restored_uia_profiles.contains(&"wpp.exe".to_string()));
        assert!(report1
            .restored_uia_profiles
            .contains(&"anything-to-prompt.exe".to_string()));

        for fname in [
            "msedge.atp-profile.json",
            "explorer.atp-profile.json",
            "wpp.atp-profile.json",
            "anything-to-prompt.atp-profile.json",
            "sldworks.atp-profile.json",
            "mstsc.atp-profile.json",
        ] {
            let bytes = fs::read(temp_dir.join(fname)).expect("read migrated bytes");
            assert!(
                !bytes.starts_with(&[0xEF, 0xBB, 0xBF]),
                "{fname} must be UTF-8 without BOM"
            );
            let raw = String::from_utf8(bytes).expect("valid utf8");
            assert!(
                !raw.contains("autoWakeOmniparser"),
                "{fname} must strip dead autoWakeOmniparser field"
            );
            let prof: AppUiProfile = serde_json::from_str(&raw).expect("parse migrated json");
            assert_eq!(prof.schema_version, 2, "{fname} must be schema_version=2");
            assert_eq!(prof.uia_timeout_ms, 320, "{fname} timeout must upgrade to 320");
            assert!(prof.learned_regions.iter().all(|r| !r.auto_wake_omniparser));
        }

        let msedge_after: AppUiProfile =
            serde_json::from_str(&fs::read_to_string(temp_dir.join("msedge.atp-profile.json")).unwrap())
                .unwrap();
        assert_eq!(msedge_after.uia_policy, UiaPolicy::Preferred);
        assert_eq!(msedge_after.preferred_layers.first(), Some(&GroundingLayer::Uia));

        let explorer_after: AppUiProfile =
            serde_json::from_str(&fs::read_to_string(temp_dir.join("explorer.atp-profile.json")).unwrap())
                .unwrap();
        assert_eq!(explorer_after.uia_policy, UiaPolicy::Preferred);
        assert_eq!(explorer_after.preferred_layers.first(), Some(&GroundingLayer::Uia));

        let wpp_after: AppUiProfile =
            serde_json::from_str(&fs::read_to_string(temp_dir.join("wpp.atp-profile.json")).unwrap())
                .unwrap();
        assert_eq!(wpp_after.uia_policy, UiaPolicy::Preferred);
        assert_eq!(wpp_after.preferred_layers.first(), Some(&GroundingLayer::Uia));
        assert_eq!(wpp_after.semantic_adapter.as_deref(), Some("office"));

        let atp_after: AppUiProfile = serde_json::from_str(
            &fs::read_to_string(temp_dir.join("anything-to-prompt.atp-profile.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(atp_after.uia_policy, UiaPolicy::Preferred);
        assert_eq!(atp_after.preferred_layers.first(), Some(&GroundingLayer::Uia));

        let sw_after: AppUiProfile = serde_json::from_str(
            &fs::read_to_string(temp_dir.join("sldworks.atp-profile.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(sw_after.uia_policy, UiaPolicy::Forbidden);
        assert_eq!(sw_after.learned_regions.len(), 1);

        let mstsc_after: AppUiProfile =
            serde_json::from_str(&fs::read_to_string(temp_dir.join("mstsc.atp-profile.json")).unwrap())
                .unwrap();
        assert_eq!(mstsc_after.uia_policy, UiaPolicy::Forbidden);

        // Second pass must be completely idempotent (0 rewrites).
        let report2 = migrate_and_detox_profiles_in(&temp_dir);
        assert_eq!(report2.scanned_files, 6);
        assert_eq!(report2.migrated_files, 0);
        assert_eq!(report2.skipped_already_v2, 6);
        assert_eq!(report2.cleared_auto_wake_flags, 0);
        assert!(report2.restored_uia_profiles.is_empty());

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    #[ignore = "Manual/verifier detox test: set ATP_DETOX_DIR to a backup copy of ui-profiles"]
    fn detox_dir_from_env_for_verifier() {
        let dir = std::env::var("ATP_DETOX_DIR")
            .expect("ATP_DETOX_DIR environment variable must be set to a temporary backup directory");
        let path = PathBuf::from(&dir);
        assert!(
            path.is_dir(),
            "ATP_DETOX_DIR must point to an existing directory: {dir}"
        );
        let report = migrate_and_detox_profiles_in(&path);
        assert!(
            report.failed_files.is_empty(),
            "detox had failed files: {:?}",
            report.failed_files
        );
        assert!(
            report.scanned_files > 0,
            "expected at least one *.atp-profile.json in {dir}"
        );
        // Verify idempotency on second pass as well.
        let second = migrate_and_detox_profiles_in(&path);
        assert_eq!(second.migrated_files, 0);
        assert_eq!(second.skipped_already_v2, report.scanned_files);
    }
}
