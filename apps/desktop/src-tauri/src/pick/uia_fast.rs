//! Native Windows `IUIAutomation6` batch-cached UIA fast path (Stage 1).
//!
//! Key improvements over uncached `uiautomation::UIAutomation::new()`:
//! 1. Uses `CUIAutomation8` -> `IUIAutomation6` with `ConnectionRecoveryBehaviorOptions_Enabled`
//!    and tiered `TransactionTimeout` (150ms Hover / 1200ms Tap) so hung providers never stall ATP.
//! 2. Pre-fetches standard UIA attributes, `LegacyIAccessible*` fallback fields (name, description,
//!    role, state, default action, shortcut), and Pattern availability flags in ONE single
//!    cross-process RPC via `IUIAutomationCacheRequest` (`ElementFromPointBuildCache` /
//!    `BuildUpdatedCache`).
//! 3. Guards all tree walks (child drill, ancestor walk, previous-sibling count) with a
//!    `RuntimeIdCycleGuard` + hard step cap to eliminate infinite loops on malformed UIA trees.
//! 4. Enforces the SolidWorks zero-UIA hard invariant (R1) at every entrypoint.

use crate::captures::ScreenRect;
use crate::pick::adapters::{office, solidworks};
use crate::pick::grounding::{MonitorSpace, UiaAffordance};
use crate::pick::uia_logic::{self, CursorInteractivitySignal, DrillBudget};
use crate::pick::{
    clean_uia_variant_string, get_window_screen_rect_pub, is_own_overlay_window, UiaElementInfo,
};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::core::{Interface, BOOL};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
    SAFEARRAY,
};
use windows::Win32::System::Ole::{
    SafeArrayAccessData, SafeArrayGetDim, SafeArrayGetLBound, SafeArrayGetUBound,
    SafeArrayGetVartype, SafeArrayUnaccessData,
};
use windows::Win32::System::Variant::{
    VARIANT, VT_ARRAY, VT_BOOL, VT_BSTR, VT_BYREF, VT_I2, VT_I4, VT_I8, VT_R8, VT_UI1, VT_UI2,
    VT_UI4, VT_VARIANT,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, CUIAutomation8, ConnectionRecoveryBehaviorOptions_Enabled, IUIAutomation,
    IUIAutomation6, IUIAutomationCacheRequest, IUIAutomationCondition, IUIAutomationElement,
    IUIAutomationTextPattern, IUIAutomationTreeWalker, TreeScope_Children, TreeScope_Descendants,
    TreeScope_Element, UIA_AcceleratorKeyPropertyId,
    UIA_AccessKeyPropertyId, UIA_AutomationIdPropertyId, UIA_BoundingRectanglePropertyId,
    UIA_ClassNamePropertyId, UIA_ControlTypePropertyId,
    UIA_ExpandCollapseExpandCollapseStatePropertyId, UIA_HelpTextPropertyId,
    UIA_IsEnabledPropertyId, UIA_IsExpandCollapsePatternAvailablePropertyId,
    UIA_IsInvokePatternAvailablePropertyId, UIA_IsKeyboardFocusablePropertyId,
    UIA_IsLegacyIAccessiblePatternAvailablePropertyId, UIA_IsOffscreenPropertyId,
    UIA_IsPasswordPropertyId, UIA_IsRangeValuePatternAvailablePropertyId,
    UIA_IsScrollPatternAvailablePropertyId, UIA_IsSelectionItemPatternAvailablePropertyId,
    UIA_IsTextPatternAvailablePropertyId, UIA_IsTogglePatternAvailablePropertyId,
    UIA_IsValuePatternAvailablePropertyId, UIA_LegacyIAccessibleDefaultActionPropertyId,
    UIA_LegacyIAccessibleDescriptionPropertyId, UIA_LegacyIAccessibleKeyboardShortcutPropertyId,
    UIA_LegacyIAccessibleNamePropertyId, UIA_LegacyIAccessibleRolePropertyId,
    UIA_LegacyIAccessibleStatePropertyId, UIA_NamePropertyId, UIA_NativeWindowHandlePropertyId,
    UIA_ProcessIdPropertyId, UIA_RuntimeIdPropertyId, UIA_SelectionItemIsSelectedPropertyId,
    UIA_TextPatternId, UIA_ToggleToggleStatePropertyId, UIA_ValueIsReadOnlyPropertyId,
    UIA_ValueValuePropertyId, UIA_PROPERTY_ID,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, GetAncestor, GetClassNameW, GetClientRect, GetCursorInfo,
    GetWindowThreadProcessId, IsChild, LoadCursorW, SendMessageTimeoutW, CURSORINFO,
    CURSOR_SHOWING, GA_ROOT, GA_ROOTOWNER, IDC_HAND, IDC_IBEAM, OBJID_CLIENT, SMTO_ABORTIFHUNG,
    SMTO_BLOCK, WM_GETOBJECT,
};

/// SLA timeouts for native `IUIAutomation6` transactions & non-blocking Win32 probes (ms).
pub const HOVER_TRANSACTION_TIMEOUT_MS: u32 = 150;
pub const TAP_TRANSACTION_TIMEOUT_MS: u32 = 1200;
pub const HOVER_CONNECTION_TIMEOUT_MS: u32 = 150;
pub const TAP_CONNECTION_TIMEOUT_MS: u32 = 800;
/// Client-area hit check now uses lock-free `GetClientRect` + `ClientToScreen` (0ms, zero
/// cross-process `WM_NCHITTEST` messages) instead of synchronous 50ms `SendMessageTimeoutW`.
pub const NCHITTEST_TIMEOUT_MS: u32 = 0;
pub const CHROMIUM_WAKE_TIMEOUT_MS: u32 = 80;
/// Hard overall wall-clock budget (ms) for a single Hover UIA lookup so fallbacks/drills never
/// cascade multiple serial timeouts on `dsb-uia-hover`.
pub const HOVER_WALL_BUDGET_MS: u64 = 200;
pub const CHROMIUM_WAKE_COOLDOWN_SECS: u64 = 10;
pub const CHROMIUM_WAKE_CACHE_MAX_ENTRIES: usize = 64;
pub const CHROMIUM_MONOLITH_AREA_PCT: i64 = 60;
const MAX_CONCURRENT_CHROMIUM_WAKES: usize = 2;

/// Internal tree-walk / buffer guard ceilings.
const CYCLE_GUARD_PREALLOC_CAP: usize = 64;
const MAX_RUNTIME_ID_LEN: usize = 32;
const DRILL_CYCLE_GUARD_SLACK: usize = 16;
const PROMOTION_CYCLE_GUARD_SLACK: usize = 2;
const ANCESTOR_WALK_GUARD_SLACK: usize = 2;
const MAX_DESKTOP_ROOT_SCAN: usize = 80;
const MAX_APP_FRAME_CHILDREN_SCAN: usize = 24;

/// Microsoft UIA ControlType IDs (pure `i32` spec constants, zero Win32 FFI coupling).
pub const CT_BUTTON: i32 = 50000;
pub const CT_CALENDAR: i32 = 50001;
pub const CT_CHECK_BOX: i32 = 50002;
pub const CT_COMBO_BOX: i32 = 50003;
pub const CT_EDIT: i32 = 50004;
pub const CT_HYPERLINK: i32 = 50005;
pub const CT_IMAGE: i32 = 50006;
pub const CT_LIST_ITEM: i32 = 50007;
pub const CT_LIST: i32 = 50008;
pub const CT_MENU: i32 = 50009;
pub const CT_MENU_BAR: i32 = 50010;
pub const CT_MENU_ITEM: i32 = 50011;
pub const CT_PROGRESS_BAR: i32 = 50012;
pub const CT_RADIO_BUTTON: i32 = 50013;
pub const CT_SCROLL_BAR: i32 = 50014;
pub const CT_SLIDER: i32 = 50015;
pub const CT_SPINNER: i32 = 50016;
pub const CT_STATUS_BAR: i32 = 50017;
pub const CT_TAB: i32 = 50018;
pub const CT_TAB_ITEM: i32 = 50019;
pub const CT_TEXT: i32 = 50020;
pub const CT_TOOL_BAR: i32 = 50021;
pub const CT_TOOL_TIP: i32 = 50022;
pub const CT_TREE: i32 = 50023;
pub const CT_TREE_ITEM: i32 = 50024;
pub const CT_CUSTOM: i32 = 50025;
pub const CT_GROUP: i32 = 50026;
pub const CT_THUMB: i32 = 50027;
pub const CT_DATA_GRID: i32 = 50028;
pub const CT_DATA_ITEM: i32 = 50029;
pub const CT_DOCUMENT: i32 = 50030;
pub const CT_SPLIT_BUTTON: i32 = 50031;
pub const CT_WINDOW: i32 = 50032;
pub const CT_PANE: i32 = 50033;
pub const CT_HEADER: i32 = 50034;
pub const CT_HEADER_ITEM: i32 = 50035;
pub const CT_TABLE: i32 = 50036;
pub const CT_TITLE_BAR: i32 = 50037;
pub const CT_SEPARATOR: i32 = 50038;
pub const CT_SEMANTIC_ZOOM: i32 = 50039;
pub const CT_APP_BAR: i32 = 50040;

/// Microsoft UIA `ToggleState` & `ExpandCollapseState` spec integers.
pub const TOGGLE_STATE_OFF: i32 = 0;
pub const TOGGLE_STATE_ON: i32 = 1;
pub const TOGGLE_STATE_INDETERMINATE: i32 = 2;

pub const EXPAND_STATE_COLLAPSED: i32 = 0;
pub const EXPAND_STATE_EXPANDED: i32 = 1;
pub const EXPAND_STATE_PARTIALLY_EXPANDED: i32 = 2;
pub const EXPAND_STATE_LEAF_NODE: i32 = 3;

/// Tiered latency budget for UIA transactions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiaBudget {
    /// Interactive hover highlight path: strict 150ms transaction cap.
    Hover,
    /// User-committed click/tap pick path: generous 1200ms cap for deep metadata.
    Tap,
}

impl UiaBudget {
    pub const fn transaction_timeout_ms(self) -> u32 {
        match self {
            UiaBudget::Hover => HOVER_TRANSACTION_TIMEOUT_MS,
            UiaBudget::Tap => TAP_TRANSACTION_TIMEOUT_MS,
        }
    }

    pub const fn connection_timeout_ms(self) -> u32 {
        match self {
            UiaBudget::Hover => HOVER_CONNECTION_TIMEOUT_MS,
            UiaBudget::Tap => TAP_CONNECTION_TIMEOUT_MS,
        }
    }

    /// Whether full-subtree `TreeScope_Descendants` popup search is permitted under this budget.
    /// Strictly `false` on `UiaBudget::Hover` (shallow `TreeScope_Children` only).
    pub const fn allow_descendant_popup_scan(self) -> bool {
        matches!(self, UiaBudget::Tap)
    }

    /// Whether synchronous `WM_GETOBJECT` Chromium wake + retry RPC is permitted under this budget.
    /// Strictly `false` on `UiaBudget::Hover` (uses async fire-and-forget wake instead so hover
    /// never stacks 80ms + 150ms serial timeouts).
    pub const fn allow_sync_chromium_wake(self) -> bool {
        matches!(self, UiaBudget::Tap)
    }

    /// Optional hard wall-clock budget (ms) for a single UIA inspection pass.
    pub const fn wall_budget_ms(self) -> Option<u64> {
        match self {
            UiaBudget::Hover => Some(HOVER_WALL_BUDGET_MS),
            UiaBudget::Tap => None,
        }
    }
}

/// Rich UIA point-inspection result carrying zero-extra-RPC hover metadata computed inside
/// `drill_deepest_light` for padded-card whitespace locking (`resolve_padded_card_whitespace` /
/// `resolve_padded_card_from_ancestors`).
#[derive(Debug, Clone)]
pub struct FastUiaHoverResult {
    pub info: UiaElementInfo,
    /// Computed via `uia_logic::has_foreground_child_at(&metas, (x, y))` during
    /// `drill_deepest_light` without any extra UIA RPC.
    pub has_foreground_child_under_cursor: bool,
    /// Bounded inner->outer ancestor snapshots collected during drill (or bounded parent walk
    /// when a direct hit lands on an anonymous layout wrapper). Used exclusively for
    /// `resolve_padded_card_from_ancestors` — never exposed as a scroll/hierarchy stack.
    pub card_ancestors: Vec<UiaElementInfo>,
    /// True when the drilled hit ended on a hollow container wrapper (`Pane`/`Window`/`Document`/
    /// `ToolBar`) with zero visible semantic children beneath it.
    pub is_hollow_container: bool,
}

struct LightDrillHit {
    el: IUIAutomationElement,
    snap: CachedUiaSnapshot,
    has_foreground_child: bool,
    ancestors_inner_to_outer: Vec<CachedUiaSnapshot>,
    is_hollow_container: bool,
}

impl LightDrillHit {
    fn leaf(
        el: IUIAutomationElement,
        snap: CachedUiaSnapshot,
        has_foreground_child: bool,
    ) -> Self {
        Self::leaf_with_hollow(el, snap, has_foreground_child, false)
    }

    fn leaf_with_hollow(
        el: IUIAutomationElement,
        snap: CachedUiaSnapshot,
        has_foreground_child: bool,
        is_hollow_container: bool,
    ) -> Self {
        Self {
            el,
            snap,
            has_foreground_child,
            ancestors_inner_to_outer: Vec::new(),
            is_hollow_container,
        }
    }
}

/// Distinguishes a genuine fast-path result or intentional stop (timeout / offscreen filter /
/// R1 forbidden policy) from COM session initialization failure.
/// Callers MUST ONLY fall back to the legacy `uiautomation` crate on `SessionUnavailable` —
/// never on `EmptyOrFiltered`, otherwise 150ms/1200ms timeouts, offscreen filtering, and R1
/// guards would be bypassed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FastUiaOutcome<T> {
    Hit(T),
    EmptyOrFiltered,
    SessionUnavailable,
}

impl<T> FastUiaOutcome<T> {
    pub fn into_option(self) -> Option<T> {
        match self {
            FastUiaOutcome::Hit(v) => Some(v),
            FastUiaOutcome::EmptyOrFiltered | FastUiaOutcome::SessionUnavailable => None,
        }
    }

    pub fn should_fallback_to_legacy(&self) -> bool {
        matches!(self, FastUiaOutcome::SessionUnavailable)
    }
}

/// Unified R1 guard: returns `true` for SolidWorks (`SLDWORKS.exe`) OR any application whose
/// effective `AppUiProfile` sets `UiaPolicy::Forbidden`.
pub(crate) fn is_uia_forbidden_for_pid(target_pid: u32) -> bool {
    if target_pid == 0 {
        return false;
    }
    let exe = office::fast_exe_basename_for_pid(target_pid);
    if solidworks::is_solidworks_exe(&exe) {
        return true;
    }
    crate::pick::profile::get_effective_profile(&exe).uia_policy
        == crate::pick::profile::UiaPolicy::Forbidden
}

/// Pre-UIA Win32-only HWND policy gate: resolves PID via `GetWindowThreadProcessId` without
/// touching COM or UIA interfaces so forbidden apps (`sldworks.exe` / `blender.exe`) stay zero-UIA.
pub fn is_uia_forbidden_for_hwnd(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    is_uia_forbidden_for_pid(pid)
}

const UIA_WATCHDOG_CONSECUTIVE_LIMIT: u32 = 2;
const UIA_WATCHDOG_SINGLE_STALL_MS: u128 = 2000;
const UIA_WATCHDOG_SUPPRESS_SECS: u64 = 30;

#[derive(Debug, Clone, Default)]
pub struct ExeUiaWatchdogState {
    pub consecutive_timeouts: u32,
    pub suppressed_until: Option<Instant>,
    pub total_suppressions: u64,
}

/// Clean-room per-EXE UIA stall watchdog: suppresses UIA calls for 30s when a process hangs
/// (`>= 2` consecutive timeout stalls or any single call `>= 2000ms`), and resets on healthy hits.
#[derive(Debug, Default)]
pub struct UiaDeadlineWatchdog {
    per_exe: HashMap<String, ExeUiaWatchdogState>,
}

impl UiaDeadlineWatchdog {
    pub fn is_suppressed_at(&mut self, exe: &str, now: Instant) -> bool {
        let key = exe.trim().to_ascii_lowercase();
        if key.is_empty() {
            return false;
        }
        let Some(state) = self.per_exe.get_mut(&key) else {
            return false;
        };
        if let Some(until) = state.suppressed_until {
            if now < until {
                return true;
            }
            state.suppressed_until = None;
            state.consecutive_timeouts = 0;
        }
        false
    }

    pub fn record_outcome_at(
        &mut self,
        exe: &str,
        is_timeout_stall: bool,
        elapsed_ms: u128,
        now: Instant,
    ) {
        let key = exe.trim().to_ascii_lowercase();
        if key.is_empty() {
            return;
        }
        let state = self.per_exe.entry(key).or_default();
        if elapsed_ms >= UIA_WATCHDOG_SINGLE_STALL_MS {
            state.consecutive_timeouts = UIA_WATCHDOG_CONSECUTIVE_LIMIT;
            state.suppressed_until = Some(now + Duration::from_secs(UIA_WATCHDOG_SUPPRESS_SECS));
            state.total_suppressions += 1;
            return;
        }
        if is_timeout_stall {
            state.consecutive_timeouts = state.consecutive_timeouts.saturating_add(1);
            if state.consecutive_timeouts >= UIA_WATCHDOG_CONSECUTIVE_LIMIT {
                state.suppressed_until = Some(now + Duration::from_secs(UIA_WATCHDOG_SUPPRESS_SECS));
                state.total_suppressions += 1;
            }
        } else {
            state.consecutive_timeouts = 0;
        }
    }

    pub fn state_for(&self, exe: &str) -> Option<&ExeUiaWatchdogState> {
        self.per_exe.get(&exe.trim().to_ascii_lowercase())
    }
}

static GLOBAL_UIA_WATCHDOG: OnceLock<Mutex<UiaDeadlineWatchdog>> = OnceLock::new();

fn uia_watchdog() -> &'static Mutex<UiaDeadlineWatchdog> {
    GLOBAL_UIA_WATCHDOG.get_or_init(|| Mutex::new(UiaDeadlineWatchdog::default()))
}

fn is_exe_uia_suppressed(exe: &str) -> bool {
    if exe.is_empty() {
        return false;
    }
    uia_watchdog()
        .lock()
        .map(|mut w| w.is_suppressed_at(exe, Instant::now()))
        .unwrap_or(false)
}

fn record_exe_uia_outcome(exe: &str, is_timeout_stall: bool, elapsed_ms: u128) {
    if exe.is_empty() {
        return;
    }
    if let Ok(mut w) = uia_watchdog().lock() {
        w.record_outcome_at(exe, is_timeout_stall, elapsed_ms, Instant::now());
    }
}

/// Pre-fetched UIA Pattern availability flags (fetched in the same CacheRequest RPC).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CachedPatternFlags {
    pub invoke: bool,
    pub value: bool,
    pub toggle: bool,
    pub selection_item: bool,
    pub expand_collapse: bool,
    pub scroll: bool,
    pub range_value: bool,
    pub text: bool,
    pub legacy_iaccessible: bool,
}

/// Pre-fetched high-frequency pattern state values (Tap mode CacheRequest).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CachedStateValues {
    pub value_is_readonly: Option<bool>,
    pub toggle_state: Option<i32>,
    pub selection_item_is_selected: Option<bool>,
    pub expand_collapse_state: Option<i32>,
}

/// Pure-Rust snapshot decoded from a single cached `IUIAutomationElement` (zero COM handles).
#[derive(Debug, Clone)]
pub struct CachedUiaSnapshot {
    pub name: String,
    pub control_type_id: i32,
    pub control_type: String,
    pub automation_id: String,
    pub class_name: String,
    pub help_text: String,
    pub raw_value: String,
    pub rect: ScreenRect,
    pub process_id: u32,
    pub native_window_handle: isize,
    pub runtime_id: Vec<i32>,
    pub is_enabled: bool,
    pub is_keyboard_focusable: bool,
    pub is_offscreen: bool,
    pub is_password: bool,
    pub accelerator_key: String,
    pub access_key: String,
    pub legacy_name: String,
    pub legacy_description: String,
    pub legacy_role: i32,
    pub legacy_state: i32,
    pub legacy_default_action: String,
    pub legacy_keyboard_shortcut: String,
    pub pattern_flags: CachedPatternFlags,
    pub state_values: CachedStateValues,
}

impl CachedUiaSnapshot {
    pub fn resolved_name_and_help(&self) -> (String, String) {
        merge_legacy_fallback_strings(
            &self.name,
            &self.legacy_name,
            &self.help_text,
            &self.legacy_description,
        )
    }

    pub fn resolved_value(&self) -> String {
        resolve_safe_value(self.is_password, &self.raw_value)
    }

    pub fn resolved_shortcut(&self) -> String {
        resolve_shortcut_string(
            &self.accelerator_key,
            &self.access_key,
            &self.legacy_keyboard_shortcut,
        )
    }

    pub fn to_affordance(&self) -> UiaAffordance {
        let patterns = extract_patterns_from_flags(&self.pattern_flags);
        let state_summary = format_cached_state_summary(&self.pattern_flags, &self.state_values);
        let shortcut = self.resolved_shortcut();
        UiaAffordance::from_cached_fields(
            self.is_enabled,
            self.is_keyboard_focusable,
            self.is_offscreen,
            self.runtime_id.clone(),
            patterns,
            state_summary,
            self.legacy_default_action.trim().to_string(),
            shortcut,
        )
    }

    pub fn to_uia_element_info(
        &self,
        sibling_index: usize,
        ancestors: Vec<String>,
        text_snippet: String,
        is_root_or_empty: bool,
        include_affordance: bool,
    ) -> UiaElementInfo {
        let (name, help_text) = self.resolved_name_and_help();
        let value = self.resolved_value();
        let shortcut_key = self.resolved_shortcut();
        let affordance = if include_affordance {
            Some(self.to_affordance())
        } else {
            None
        };
        UiaElementInfo {
            name,
            control_type: self.control_type.clone(),
            control_type_id: self.control_type_id,
            automation_id: self.automation_id.clone(),
            class_name: self.class_name.clone(),
            value,
            help_text,
            text_snippet,
            rect: self.rect,
            sibling_index,
            ancestors,
            is_root_or_empty,
            affordance,
            legacy_default_action: self.legacy_default_action.trim().to_string(),
            shortcut_key,
            is_offscreen: self.is_offscreen,
            chained_selector: String::new(),
        }
    }
}

/* ==================== Pure Logic Helpers (Zero Win32 Dependencies) ==================== */

/// Maps Windows UIA `UIA_CONTROLTYPE_ID` (`CT_BUTTON..=CT_APP_BAR`) to the exact PascalCase
/// name used across ATP's classifiers and prompt capsules.
pub fn control_type_id_to_name(id: i32) -> &'static str {
    match id {
        CT_BUTTON => "Button",
        CT_CALENDAR => "Calendar",
        CT_CHECK_BOX => "CheckBox",
        CT_COMBO_BOX => "ComboBox",
        CT_EDIT => "Edit",
        CT_HYPERLINK => "Hyperlink",
        CT_IMAGE => "Image",
        CT_LIST_ITEM => "ListItem",
        CT_LIST => "List",
        CT_MENU => "Menu",
        CT_MENU_BAR => "MenuBar",
        CT_MENU_ITEM => "MenuItem",
        CT_PROGRESS_BAR => "ProgressBar",
        CT_RADIO_BUTTON => "RadioButton",
        CT_SCROLL_BAR => "ScrollBar",
        CT_SLIDER => "Slider",
        CT_SPINNER => "Spinner",
        CT_STATUS_BAR => "StatusBar",
        CT_TAB => "Tab",
        CT_TAB_ITEM => "TabItem",
        CT_TEXT => "Text",
        CT_TOOL_BAR => "ToolBar",
        CT_TOOL_TIP => "ToolTip",
        CT_TREE => "Tree",
        CT_TREE_ITEM => "TreeItem",
        CT_CUSTOM => "Custom",
        CT_GROUP => "Group",
        CT_THUMB => "Thumb",
        CT_DATA_GRID => "DataGrid",
        CT_DATA_ITEM => "DataItem",
        CT_DOCUMENT => "Document",
        CT_SPLIT_BUTTON => "SplitButton",
        CT_WINDOW => "Window",
        CT_PANE => "Pane",
        CT_HEADER => "Header",
        CT_HEADER_ITEM => "HeaderItem",
        CT_TABLE => "Table",
        CT_TITLE_BAR => "TitleBar",
        CT_SEPARATOR => "Separator",
        CT_SEMANTIC_ZOOM => "SemanticZoom",
        CT_APP_BAR => "AppBar",
        _ => "Custom",
    }
}

/// Fills empty UIA `Name` / `HelpText` from `LegacyIAccessibleName` / `LegacyIAccessibleDescription`
/// without ever overwriting populated native UIA strings.
pub fn merge_legacy_fallback_strings(
    uia_name: &str,
    legacy_name: &str,
    uia_help: &str,
    legacy_desc: &str,
) -> (String, String) {
    let n_uia = uia_name.trim();
    let n_leg = legacy_name.trim();
    let name = if !n_uia.is_empty() {
        n_uia.to_string()
    } else {
        n_leg.to_string()
    };

    let h_uia = uia_help.trim();
    let h_leg = legacy_desc.trim();
    let help = if !h_uia.is_empty() {
        h_uia.to_string()
    } else if !h_leg.is_empty() && h_leg != name {
        h_leg.to_string()
    } else {
        String::new()
    };

    (name, help)
}

/// Picks the best available keyboard shortcut string in priority order:
/// `AcceleratorKey` > `AccessKey` > `LegacyIAccessibleKeyboardShortcut`.
pub fn resolve_shortcut_string(
    accelerator_key: &str,
    access_key: &str,
    legacy_shortcut: &str,
) -> String {
    for cand in [accelerator_key, access_key, legacy_shortcut] {
        let cleaned = cand.trim();
        if !cleaned.is_empty() {
            return cleaned.to_string();
        }
    }
    String::new()
}

/// Always redacts password values regardless of raw UIA/Legacy strings.
pub fn resolve_safe_value(is_password: bool, raw_value: &str) -> String {
    if is_password {
        "[PASSWORD_REDACTED]".to_string()
    } else {
        clean_uia_variant_string(raw_value)
    }
}

/// Deterministic mapping from cached `Is*PatternAvailable` flags to canonical pattern names.
pub fn extract_patterns_from_flags(flags: &CachedPatternFlags) -> Vec<String> {
    let mut out = Vec::with_capacity(8);
    if flags.invoke {
        out.push("Invoke".to_string());
    }
    if flags.value {
        out.push("Value".to_string());
    }
    if flags.toggle {
        out.push("Toggle".to_string());
    }
    if flags.selection_item {
        out.push("SelectionItem".to_string());
    }
    if flags.expand_collapse {
        out.push("ExpandCollapse".to_string());
    }
    if flags.scroll {
        out.push("Scroll".to_string());
    }
    if flags.range_value {
        out.push("RangeValue".to_string());
    }
    if flags.text {
        out.push("Text".to_string());
    }
    out
}

/// Formats cached pattern state summary using the exact tokens emitted by `UiaAffordance::extract`.
pub fn format_cached_state_summary(
    flags: &CachedPatternFlags,
    states: &CachedStateValues,
) -> String {
    let mut parts = Vec::new();
    if flags.value && states.value_is_readonly == Some(true) {
        parts.push("readonly=true".to_string());
    }
    if flags.toggle {
        if let Some(st) = states.toggle_state {
            let label = match st {
                TOGGLE_STATE_OFF => "Off",
                TOGGLE_STATE_ON => "On",
                TOGGLE_STATE_INDETERMINATE => "Indeterminate",
                _ => "Unknown",
            };
            parts.push(format!("toggle={label}"));
        }
    }
    if flags.selection_item {
        if let Some(sel) = states.selection_item_is_selected {
            parts.push(format!("selected={sel}"));
        }
    }
    if flags.expand_collapse {
        if let Some(st) = states.expand_collapse_state {
            let label = match st {
                EXPAND_STATE_COLLAPSED => "Collapsed",
                EXPAND_STATE_EXPANDED => "Expanded",
                EXPAND_STATE_PARTIALLY_EXPANDED => "PartiallyExpanded",
                EXPAND_STATE_LEAF_NODE => "LeafNode",
                _ => "Unknown",
            };
            parts.push(format!("expand={label}"));
        }
    }
    parts.join(" ")
}

/// Returns `true` when a direct `ElementFromPointBuildCache` hit is a coarse shell
/// (UWP `ApplicationFrameWindow`, top-level `Window`, or own-bar `Document`) that should
/// fall through to tree drilling / `walk_root_by_pid` instead of returning immediately.
pub fn should_bypass_direct_hit_for_drill(
    is_own_bar: bool,
    control_type_id: i32,
    class_name: &str,
) -> bool {
    if class_name.eq_ignore_ascii_case("ApplicationFrameWindow") {
        return true;
    }
    if control_type_id == CT_WINDOW {
        return true;
    }
    is_own_bar && control_type_id == CT_DOCUMENT
}

/// Returns `true` only for UIA control types that can plausibly be a top-level desktop window
/// (avoiding 2 wasted cross-process `GetParent` RPCs on Hover for concrete leaf controls).
pub fn may_be_top_level_window_control_type(control_type_id: i32) -> bool {
    matches!(control_type_id, CT_WINDOW | CT_PANE | CT_CUSTOM | CT_GROUP)
}

/// Pure detector matching Chromium / Edge / Electron / CEF / WebView2 renderer window classes
/// eligible for lightweight `WM_GETOBJECT(OBJID_CLIENT)` accessibility wakeup (Stage 3).
pub fn is_chromium_render_class(class_name: &str) -> bool {
    let cls = class_name.trim();
    cls.eq_ignore_ascii_case("Chrome_RenderWidgetHostHWND")
        || cls.eq_ignore_ascii_case("Chrome_WidgetWin_1")
        || cls.eq_ignore_ascii_case("CefBrowserWindow")
        || cls.eq_ignore_ascii_case("WebViewHost")
}

/// Returns `true` when an initial hit on a Chromium/Electron window is a monolithic `Document`
/// or `Pane` covering >= 60% of the window area (indicating dormant web accessibility tree).
pub fn is_chromium_monolith_shell(snap: &CachedUiaSnapshot, win_rect: ScreenRect) -> bool {
    if !matches!(snap.control_type_id, CT_DOCUMENT | CT_PANE) {
        return false;
    }
    if win_rect.w <= 0 || win_rect.h <= 0 || snap.rect.w <= 0 || snap.rect.h <= 0 {
        return false;
    }
    let win_area = (win_rect.w as i64) * (win_rect.h as i64);
    let snap_area = (snap.rect.w as i64) * (snap.rect.h as i64);
    snap_area * 100 >= win_area * CHROMIUM_MONOLITH_AREA_PCT
}

/// Cycle guard for UIA tree traversals (parent walk, sibling scan, child drill).
/// Breaks immediately if a non-empty `RuntimeId` repeats or when `max_steps` is exhausted.
#[derive(Debug, Clone)]
pub struct RuntimeIdCycleGuard {
    seen: HashSet<Vec<i32>>,
    steps: usize,
    max_steps: usize,
}

impl RuntimeIdCycleGuard {
    pub fn new(max_steps: usize) -> Self {
        Self {
            seen: HashSet::with_capacity(max_steps.min(CYCLE_GUARD_PREALLOC_CAP)),
            steps: 0,
            max_steps: max_steps.max(1),
        }
    }

    /// Returns `true` if traversal may proceed to this node, `false` if a cycle or step cap is hit.
    pub fn visit(&mut self, runtime_id: &[i32]) -> bool {
        if self.steps >= self.max_steps {
            return false;
        }
        self.steps += 1;
        if runtime_id.is_empty() {
            return true;
        }
        self.seen.insert(runtime_id.to_vec())
    }

    pub fn steps(&self) -> usize {
        self.steps
    }
}

/* ==================== Win32 COM / IUIAutomation6 Layer ==================== */

struct ComThreadGuard {
    need_uninit: bool,
}

impl ComThreadGuard {
    fn init_mta() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        // Pair CoUninitialize ONLY when CoInitializeEx succeeded (S_OK / S_FALSE).
        // RPC_E_CHANGED_MODE means this thread is already STA-initialized and COM is usable.
        Self {
            need_uninit: hr.is_ok(),
        }
    }
}

impl Drop for ComThreadGuard {
    fn drop(&mut self) {
        if self.need_uninit {
            unsafe { CoUninitialize() };
        }
    }
}

const HOVER_CACHE_PROPERTIES: &[UIA_PROPERTY_ID] = &[
    UIA_NamePropertyId,
    UIA_ControlTypePropertyId,
    UIA_AutomationIdPropertyId,
    UIA_ClassNamePropertyId,
    UIA_BoundingRectanglePropertyId,
    UIA_ProcessIdPropertyId,
    UIA_NativeWindowHandlePropertyId,
    UIA_RuntimeIdPropertyId,
    UIA_IsEnabledPropertyId,
    UIA_IsKeyboardFocusablePropertyId,
    UIA_IsOffscreenPropertyId,
    UIA_IsPasswordPropertyId,
    UIA_HelpTextPropertyId,
    UIA_ValueValuePropertyId,
    UIA_LegacyIAccessibleNamePropertyId,
    UIA_LegacyIAccessibleDescriptionPropertyId,
    UIA_LegacyIAccessibleRolePropertyId,
    UIA_LegacyIAccessibleStatePropertyId,
    UIA_LegacyIAccessibleDefaultActionPropertyId,
    UIA_LegacyIAccessibleKeyboardShortcutPropertyId,
    UIA_IsInvokePatternAvailablePropertyId,
    UIA_IsValuePatternAvailablePropertyId,
    UIA_IsTogglePatternAvailablePropertyId,
    UIA_IsSelectionItemPatternAvailablePropertyId,
    UIA_IsExpandCollapsePatternAvailablePropertyId,
    UIA_IsScrollPatternAvailablePropertyId,
    UIA_IsRangeValuePatternAvailablePropertyId,
    UIA_IsTextPatternAvailablePropertyId,
    UIA_IsLegacyIAccessiblePatternAvailablePropertyId,
];

const TAP_EXTRA_PROPERTIES: &[UIA_PROPERTY_ID] = &[
    UIA_ValueIsReadOnlyPropertyId,
    UIA_ToggleToggleStatePropertyId,
    UIA_SelectionItemIsSelectedPropertyId,
    UIA_ExpandCollapseExpandCollapseStatePropertyId,
    UIA_AcceleratorKeyPropertyId,
    UIA_AccessKeyPropertyId,
];

const ANCESTOR_WALK_PROPERTIES: &[UIA_PROPERTY_ID] = &[
    UIA_NamePropertyId,
    UIA_ControlTypePropertyId,
    UIA_AutomationIdPropertyId,
    UIA_ClassNamePropertyId,
    UIA_BoundingRectanglePropertyId,
    UIA_ProcessIdPropertyId,
    UIA_RuntimeIdPropertyId,
];

const DRILL_LIGHT_PROPERTIES: &[UIA_PROPERTY_ID] = &[
    UIA_NamePropertyId,
    UIA_ControlTypePropertyId,
    UIA_AutomationIdPropertyId,
    UIA_ClassNamePropertyId,
    UIA_BoundingRectanglePropertyId,
    UIA_ProcessIdPropertyId,
    UIA_NativeWindowHandlePropertyId,
    UIA_RuntimeIdPropertyId,
    UIA_IsOffscreenPropertyId,
];

fn build_text_condition(automation: &IUIAutomation) -> Option<IUIAutomationCondition> {
    unsafe {
        automation
            .CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(CT_TEXT))
            .ok()
    }
}

fn build_popup_condition(automation: &IUIAutomation) -> Option<IUIAutomationCondition> {
    // Only rare genuine overlay/popup roles may be queried with TreeScope_Descendants!
    // Never include CT_PANE or CT_LIST here — on large Chromium/Electron trees that forces
    // cross-process enumeration of thousands of DOM nodes before Rust can truncate.
    let types = [CT_MENU, CT_WINDOW, CT_TOOL_TIP];
    let mut acc: Option<IUIAutomationCondition> = None;
    for ct in types {
        let cond = unsafe {
            automation
                .CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(ct))
                .ok()?
        };
        acc = Some(match acc {
            None => cond,
            Some(prev) => unsafe { automation.CreateOrCondition(&prev, &cond).ok()? },
        });
    }
    acc
}

type WindowTreePidsCache = OnceLock<Mutex<HashMap<isize, (Instant, Vec<u32>)>>>;
static WINDOW_TREE_PIDS_CACHE: WindowTreePidsCache = OnceLock::new();

fn collect_window_tree_pids_cached(root_hwnd: HWND, target_pid: u32) -> Vec<u32> {
    let key = root_hwnd.0 as isize;
    if key != 0 {
        let lock = WINDOW_TREE_PIDS_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        if let Ok(g) = lock.lock() {
            if let Some((ts, cached)) = g.get(&key) {
                if ts.elapsed() <= Duration::from_secs(2) {
                    let mut out = cached.clone();
                    if target_pid != 0 && !out.contains(&target_pid) {
                        out.push(target_pid);
                    }
                    return out;
                }
            }
        }
        let fresh = collect_window_tree_pids(root_hwnd, target_pid);
        if let Ok(mut g) = lock.lock() {
            if g.len() > 64 {
                g.clear();
            }
            g.insert(key, (Instant::now(), fresh.clone()));
        }
        return fresh;
    }
    collect_window_tree_pids(root_hwnd, target_pid)
}

fn collect_window_tree_pids(root_hwnd: HWND, target_pid: u32) -> Vec<u32> {
    let mut pids = Vec::with_capacity(4);
    if target_pid != 0 {
        pids.push(target_pid);
    }
    if root_hwnd.0.is_null() {
        return pids;
    }
    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let out = &mut *(lparam.0 as *mut Vec<u32>);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid != 0 && !out.contains(&pid) && out.len() < 16 {
            out.push(pid);
        }
        BOOL(1)
    }
    unsafe {
        let _ = EnumChildWindows(
            Some(root_hwnd),
            Some(enum_cb),
            LPARAM(&mut pids as *mut Vec<u32> as isize),
        );
    }
    pids
}

fn hwnd_belongs_to_root(root_hwnd: HWND, el_hwnd_raw: isize) -> bool {
    if root_hwnd.0.is_null() || el_hwnd_raw == 0 {
        return false;
    }
    let el_hwnd = HWND(el_hwnd_raw as *mut std::ffi::c_void);
    if el_hwnd == root_hwnd {
        return true;
    }
    unsafe {
        if IsChild(root_hwnd, el_hwnd).as_bool() {
            return true;
        }
        let root = GetAncestor(el_hwnd, GA_ROOT);
        if !root.0.is_null() && root == root_hwnd {
            return true;
        }
        let owner = GetAncestor(el_hwnd, GA_ROOTOWNER);
        !owner.0.is_null() && owner == root_hwnd
    }
}

fn build_cache_request(
    automation: &IUIAutomation,
    base_props: &[UIA_PROPERTY_ID],
    extra_props: &[UIA_PROPERTY_ID],
) -> Option<IUIAutomationCacheRequest> {
    unsafe {
        let req = automation.CreateCacheRequest().ok()?;
        let _ = req.SetTreeScope(TreeScope_Element);
        for &pid in base_props {
            let _ = req.AddProperty(pid);
        }
        for &pid in extra_props {
            let _ = req.AddProperty(pid);
        }
        Some(req)
    }
}

fn variant_as_bool(var: &VARIANT) -> Option<bool> {
    unsafe {
        let v = &*var.Anonymous.Anonymous;
        match v.vt {
            x if x == VT_BOOL => Some(v.Anonymous.boolVal.0 != 0),
            x if x == VT_I4 => Some(v.Anonymous.lVal != 0),
            x if x == VT_I2 => Some(v.Anonymous.iVal != 0),
            _ => None,
        }
    }
}

fn variant_as_i32(var: &VARIANT) -> Option<i32> {
    unsafe {
        let v = &*var.Anonymous.Anonymous;
        match v.vt {
            x if x == VT_I4 => Some(v.Anonymous.lVal),
            x if x == VT_I2 => Some(v.Anonymous.iVal as i32),
            x if x == VT_I8 => Some(v.Anonymous.llVal as i32),
            x if x == VT_UI1 => Some(v.Anonymous.bVal as i32),
            x if x == VT_UI2 => Some(v.Anonymous.uiVal as i32),
            x if x == VT_UI4 => Some(v.Anonymous.ulVal as i32),
            x if x == VT_R8 => Some(v.Anonymous.dblVal as i32),
            x if x == VT_BOOL => Some(if v.Anonymous.boolVal.0 != 0 { 1 } else { 0 }),
            _ => None,
        }
    }
}

fn variant_as_string(var: &VARIANT) -> String {
    unsafe {
        let v = &*var.Anonymous.Anonymous;
        let raw = match v.vt {
            x if x == VT_BSTR => v.Anonymous.bstrVal.to_string(),
            x if x.0 == (VT_BSTR.0 | VT_BYREF.0) && !v.Anonymous.pbstrVal.is_null() => {
                (*v.Anonymous.pbstrVal).to_string()
            }
            _ => return String::new(),
        };
        clean_uia_variant_string(&raw)
    }
}

fn variant_as_i32_vec(var: &VARIANT) -> Vec<i32> {
    unsafe {
        let v = &*var.Anonymous.Anonymous;
        if (v.vt.0 & VT_ARRAY.0) == 0 {
            return Vec::new();
        }
        let psa: *mut SAFEARRAY = if (v.vt.0 & VT_BYREF.0) != 0 {
            if v.Anonymous.pparray.is_null() {
                return Vec::new();
            }
            *v.Anonymous.pparray
        } else {
            v.Anonymous.parray
        };
        if psa.is_null() {
            return Vec::new();
        }
        if SafeArrayGetDim(psa) != 1 {
            return Vec::new();
        }
        let Ok(lbound) = SafeArrayGetLBound(psa, 1) else {
            return Vec::new();
        };
        let Ok(ubound) = SafeArrayGetUBound(psa, 1) else {
            return Vec::new();
        };
        let count = (ubound as i64)
            .saturating_sub(lbound as i64)
            .saturating_add(1);
        if count <= 0 || count > 65536 {
            return Vec::new();
        }
        let len = (count as usize).min(MAX_RUNTIME_ID_LEN);
        let Ok(elem_vt) = SafeArrayGetVartype(psa) else {
            return Vec::new();
        };
        let mut data: *mut std::ffi::c_void = std::ptr::null_mut();
        if SafeArrayAccessData(psa, &mut data).is_err() || data.is_null() {
            return Vec::new();
        }
        let out = if elem_vt == VT_I4 {
            if (data as usize) % std::mem::align_of::<i32>() == 0 {
                std::slice::from_raw_parts(data as *const i32, len).to_vec()
            } else {
                Vec::new()
            }
        } else if elem_vt == VT_VARIANT {
            if (data as usize) % std::mem::align_of::<VARIANT>() == 0 {
                let slice = std::slice::from_raw_parts(data as *const VARIANT, len);
                slice.iter().filter_map(variant_as_i32).collect()
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };
        let _ = SafeArrayUnaccessData(psa);
        out
    }
}

fn cached_prop_bool(el: &IUIAutomationElement, pid: UIA_PROPERTY_ID) -> Option<bool> {
    unsafe { el.GetCachedPropertyValue(pid).ok() }.and_then(|v| variant_as_bool(&v))
}

fn cached_prop_i32(el: &IUIAutomationElement, pid: UIA_PROPERTY_ID) -> Option<i32> {
    unsafe { el.GetCachedPropertyValue(pid).ok() }.and_then(|v| variant_as_i32(&v))
}

fn cached_prop_string(el: &IUIAutomationElement, pid: UIA_PROPERTY_ID) -> String {
    unsafe { el.GetCachedPropertyValue(pid).ok() }
        .map(|v| variant_as_string(&v))
        .unwrap_or_default()
}

fn cached_runtime_id(el: &IUIAutomationElement) -> Vec<i32> {
    unsafe { el.GetCachedPropertyValue(UIA_RuntimeIdPropertyId).ok() }
        .map(|v| variant_as_i32_vec(&v))
        .unwrap_or_default()
}

fn rect_to_screen_rect(r: RECT) -> ScreenRect {
    ScreenRect {
        x: r.left,
        y: r.top,
        w: (r.right - r.left).max(0),
        h: (r.bottom - r.top).max(0),
    }
}

/// Reusable thread-local `IUIAutomation6` session with pre-built `IUIAutomationCacheRequest`s.
/// Field drop order is critical: COM interfaces drop BEFORE `_com` calls `CoUninitialize()`.
pub struct FastUiaSession {
    automation: IUIAutomation,
    walker: IUIAutomationTreeWalker,
    drill_light_cache_req: IUIAutomationCacheRequest,
    hover_cache_req: IUIAutomationCacheRequest,
    tap_cache_req: IUIAutomationCacheRequest,
    ancestor_cache_req: IUIAutomationCacheRequest,
    true_condition: IUIAutomationCondition,
    popup_condition: Option<IUIAutomationCondition>,
    text_condition: Option<IUIAutomationCondition>,
    budget: UiaBudget,
    _com: ComThreadGuard,
}

impl FastUiaSession {
    pub fn new(budget: UiaBudget) -> Option<Self> {
        let com = ComThreadGuard::init_mta();
        let automation: IUIAutomation = unsafe {
            CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
                .or_else(|_| CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER))
                .ok()?
        };
        apply_automation_timeouts(&automation, budget);

        let walker = unsafe { automation.ControlViewWalker().ok()? };
        let drill_light_cache_req = build_cache_request(&automation, DRILL_LIGHT_PROPERTIES, &[])?;
        let hover_cache_req = build_cache_request(&automation, HOVER_CACHE_PROPERTIES, &[])?;
        let tap_cache_req =
            build_cache_request(&automation, HOVER_CACHE_PROPERTIES, TAP_EXTRA_PROPERTIES)?;
        let ancestor_cache_req = build_cache_request(&automation, ANCESTOR_WALK_PROPERTIES, &[])?;
        let true_condition = unsafe { automation.CreateTrueCondition().ok()? };
        let popup_condition = build_popup_condition(&automation);
        let text_condition = build_text_condition(&automation);

        Some(Self {
            automation,
            walker,
            drill_light_cache_req,
            hover_cache_req,
            tap_cache_req,
            ancestor_cache_req,
            true_condition,
            popup_condition,
            text_condition,
            budget,
            _com: com,
        })
    }

    pub fn ensure_budget(&mut self, budget: UiaBudget) {
        if self.budget != budget {
            apply_automation_timeouts(&self.automation, budget);
            self.budget = budget;
        }
    }

    fn cache_req_for(&self, include_tap_states: bool) -> &IUIAutomationCacheRequest {
        if include_tap_states {
            &self.tap_cache_req
        } else {
            &self.hover_cache_req
        }
    }

    /// Reads the 9 core cached properties shared by both light drill and full hydration snapshots.
    pub fn read_light_snapshot(el: &IUIAutomationElement) -> CachedUiaSnapshot {
        let name = unsafe { el.CachedName() }
            .map(|b| b.to_string().trim().to_string())
            .unwrap_or_default();
        let control_type_id = unsafe { el.CachedControlType() }
            .map(|c| c.0)
            .unwrap_or(CT_CUSTOM);
        let control_type = control_type_id_to_name(control_type_id).to_string();
        let automation_id = unsafe { el.CachedAutomationId() }
            .map(|b| b.to_string().trim().to_string())
            .unwrap_or_default();
        let class_name = unsafe { el.CachedClassName() }
            .map(|b| b.to_string().trim().to_string())
            .unwrap_or_default();
        let rect = unsafe { el.CachedBoundingRectangle() }
            .map(rect_to_screen_rect)
            .unwrap_or(ScreenRect { x: 0, y: 0, w: 0, h: 0 });
        let process_id = unsafe { el.CachedProcessId() }
            .map(|p| p.max(0) as u32)
            .unwrap_or(0);
        let native_window_handle = unsafe { el.CachedNativeWindowHandle() }
            .map(|h| h.0 as isize)
            .unwrap_or(0);
        let is_offscreen = unsafe { el.CachedIsOffscreen() }
            .map(|b| b.as_bool())
            .unwrap_or(false);
        let runtime_id = cached_runtime_id(el);
        CachedUiaSnapshot {
            name, control_type_id, control_type, automation_id, class_name,
            help_text: String::new(), raw_value: String::new(), rect,
            process_id, native_window_handle, runtime_id,
            is_enabled: true, is_keyboard_focusable: false, is_offscreen, is_password: false,
            accelerator_key: String::new(), access_key: String::new(),
            legacy_name: String::new(), legacy_description: String::new(),
            legacy_role: 0, legacy_state: 0,
            legacy_default_action: String::new(), legacy_keyboard_shortcut: String::new(),
            pattern_flags: CachedPatternFlags::default(),
            state_values: CachedStateValues::default(),
        }
    }

    /// Reads all pre-fetched properties from `el` with ZERO additional cross-process RPCs.
    pub fn read_cached_snapshot(
        el: &IUIAutomationElement,
        include_tap_states: bool,
    ) -> CachedUiaSnapshot {
        let mut base = Self::read_light_snapshot(el);
        let help_text = unsafe { el.CachedHelpText() }
            .map(|b| b.to_string().trim().to_string())
            .unwrap_or_default();
        let is_enabled = unsafe { el.CachedIsEnabled() }
            .map(|b| b.as_bool())
            .unwrap_or(true);
        let is_keyboard_focusable = unsafe { el.CachedIsKeyboardFocusable() }
            .map(|b| b.as_bool())
            .unwrap_or(false);
        let is_password = unsafe { el.CachedIsPassword() }
            .map(|b| b.as_bool())
            .unwrap_or(false);
        let raw_value = if is_password {
            String::new()
        } else {
            cached_prop_string(el, UIA_ValueValuePropertyId)
        };

        let legacy_name = cached_prop_string(el, UIA_LegacyIAccessibleNamePropertyId);
        let legacy_description = cached_prop_string(el, UIA_LegacyIAccessibleDescriptionPropertyId);
        let legacy_role = cached_prop_i32(el, UIA_LegacyIAccessibleRolePropertyId).unwrap_or(0);
        let legacy_state = cached_prop_i32(el, UIA_LegacyIAccessibleStatePropertyId).unwrap_or(0);
        let legacy_default_action =
            cached_prop_string(el, UIA_LegacyIAccessibleDefaultActionPropertyId);
        let legacy_keyboard_shortcut =
            cached_prop_string(el, UIA_LegacyIAccessibleKeyboardShortcutPropertyId);

        let pattern_flags = CachedPatternFlags {
            invoke: cached_prop_bool(el, UIA_IsInvokePatternAvailablePropertyId).unwrap_or(false),
            value: cached_prop_bool(el, UIA_IsValuePatternAvailablePropertyId).unwrap_or(false),
            toggle: cached_prop_bool(el, UIA_IsTogglePatternAvailablePropertyId).unwrap_or(false),
            selection_item: cached_prop_bool(el, UIA_IsSelectionItemPatternAvailablePropertyId)
                .unwrap_or(false),
            expand_collapse: cached_prop_bool(el, UIA_IsExpandCollapsePatternAvailablePropertyId)
                .unwrap_or(false),
            scroll: cached_prop_bool(el, UIA_IsScrollPatternAvailablePropertyId).unwrap_or(false),
            range_value: cached_prop_bool(el, UIA_IsRangeValuePatternAvailablePropertyId)
                .unwrap_or(false),
            text: cached_prop_bool(el, UIA_IsTextPatternAvailablePropertyId).unwrap_or(false),
            legacy_iaccessible: cached_prop_bool(
                el,
                UIA_IsLegacyIAccessiblePatternAvailablePropertyId,
            )
            .unwrap_or(false),
        };

        let (accelerator_key, access_key, state_values) = if include_tap_states {
            let acc_key = unsafe { el.CachedAcceleratorKey() }
                .map(|b| b.to_string().trim().to_string())
                .unwrap_or_default();
            let acs_key = unsafe { el.CachedAccessKey() }
                .map(|b| b.to_string().trim().to_string())
                .unwrap_or_default();
            let states = CachedStateValues {
                value_is_readonly: cached_prop_bool(el, UIA_ValueIsReadOnlyPropertyId),
                toggle_state: cached_prop_i32(el, UIA_ToggleToggleStatePropertyId),
                selection_item_is_selected: cached_prop_bool(
                    el,
                    UIA_SelectionItemIsSelectedPropertyId,
                ),
                expand_collapse_state: cached_prop_i32(
                    el,
                    UIA_ExpandCollapseExpandCollapseStatePropertyId,
                ),
            };
            (acc_key, acs_key, states)
        } else {
            (String::new(), String::new(), CachedStateValues::default())
        };

        base.help_text = help_text;
        base.raw_value = raw_value;
        base.is_enabled = is_enabled;
        base.is_keyboard_focusable = is_keyboard_focusable;
        base.is_password = is_password;
        base.accelerator_key = accelerator_key;
        base.access_key = access_key;
        base.legacy_name = legacy_name;
        base.legacy_description = legacy_description;
        base.legacy_role = legacy_role;
        base.legacy_state = legacy_state;
        base.legacy_default_action = legacy_default_action;
        base.legacy_keyboard_shortcut = legacy_keyboard_shortcut;
        base.pattern_flags = pattern_flags;
        base.state_values = state_values;
        base
    }

    fn snapshots_same_element(a: &CachedUiaSnapshot, b: &CachedUiaSnapshot) -> bool {
        uia_logic::is_same_uia_element(
            &a.runtime_id, a.control_type_id, a.rect, a.native_window_handle, &a.name, &a.automation_id,
            &b.runtime_id, b.control_type_id, b.rect, b.native_window_handle, &b.name, &b.automation_id,
        )
    }

    /// Single-point cached lookup for `probe.rs` (1 RPC, timeout-guarded via `IUIAutomation6`).
    pub fn probe_point_single(&self, x: i32, y: i32) -> Option<(String, String, ScreenRect)> {
        let el = unsafe {
            self.automation
                .ElementFromPointBuildCache(POINT { x, y }, &self.hover_cache_req)
                .ok()?
        };
        let snap = Self::read_cached_snapshot(&el, false);
        let (name, _) = snap.resolved_name_and_help();
        Some((snap.control_type, name, snap.rect))
    }

    fn is_overlay_snapshot(snap: &CachedUiaSnapshot) -> bool {
        snap.name == "Anything-to-Prompt Overlay"
            || if snap.native_window_handle == 0 {
                false
            } else {
                let hw = HWND(snap.native_window_handle as *mut std::ffi::c_void);
                let root = unsafe { GetAncestor(hw, GA_ROOT) };
                let top = if root.0.is_null() { hw } else { root };
                is_own_overlay_window(top)
            }
    }

    fn find_target_light(
        &self,
        root_hwnd: HWND,
        target_pid: u32,
        x: i32,
        y: i32,
    ) -> Option<LightDrillHit> {
        if is_uia_forbidden_for_pid(target_pid) {
            return None;
        }
        let is_own_bar = target_pid == std::process::id();
        let win_rc = get_window_screen_rect_pub(root_hwnd);
        let root_cls_cached = crate::window::get_hwnd_class_name(root_hwnd);
        let is_chromium_window = !is_own_bar && is_chromium_render_class(&root_cls_cached);
        let mut allowed_pids_cache: Option<Vec<u32>> = None;
        let mut belongs = |s: &CachedUiaSnapshot| -> bool {
            let in_tree = hwnd_belongs_to_root(root_hwnd, s.native_window_handle);
            if s.native_window_handle != 0 {
                return uia_logic::element_belongs_to_target(
                    s.process_id, s.native_window_handle, root_hwnd.0 as isize, in_tree, &[],
                );
            }
            if target_pid != 0 && s.process_id == target_pid {
                return true;
            }
            let pids = allowed_pids_cache
                .get_or_insert_with(|| collect_window_tree_pids_cached(root_hwnd, target_pid));
            uia_logic::element_belongs_to_target(
                s.process_id, s.native_window_handle, root_hwnd.0 as isize, in_tree, pids,
            )
        };
        let light_req = &self.drill_light_cache_req;
        let deadline = self
            .budget
            .wall_budget_ms()
            .map(|ms| Instant::now() + Duration::from_millis(ms));
        let budget_expired = |d: Option<Instant>| d.is_some_and(|dl| Instant::now() >= dl);
        let mut direct_window_fallback: Option<LightDrillHit> = None;
        let mut failed_direct_rid: Option<Vec<i32>> = None;

        if let Ok(direct) = unsafe {
            self.automation
                .ElementFromPointBuildCache(POINT { x, y }, light_req)
        } {
            let mut cur_el = direct;
            let mut snap = Self::read_light_snapshot(&cur_el);
            if !Self::is_overlay_snapshot(&snap) && belongs(&snap) {
                if is_chromium_monolith_shell(&snap, win_rc) {
                    let root_cls = crate::window::get_hwnd_class_name(root_hwnd);
                    if is_chromium_render_class(&root_cls)
                        || is_chromium_render_class(&snap.class_name)
                    {
                        if self.budget.allow_sync_chromium_wake() {
                            if try_wake_chromium_accessibility(root_hwnd, target_pid, &root_cls) {
                                if let Ok(retry_el) = unsafe {
                                    self.automation
                                        .ElementFromPointBuildCache(POINT { x, y }, light_req)
                                } {
                                    let retry_snap = Self::read_light_snapshot(&retry_el);
                                    if !Self::is_overlay_snapshot(&retry_snap)
                                        && belongs(&retry_snap)
                                    {
                                        cur_el = retry_el;
                                        snap = retry_snap;
                                    }
                                }
                            }
                        } else {
                            // Hover hotpath: dispatch WM_GETOBJECT asynchronously (0ms wait, no
                            // stacked retry RPC); subsequent hover frames pick up the woken DOM.
                            try_wake_chromium_accessibility_async(
                                root_hwnd,
                                target_pid,
                                &root_cls,
                            );
                        }
                    }
                }

                let bypass_shell = should_bypass_direct_hit_for_drill(
                    is_own_bar,
                    snap.control_type_id,
                    &snap.class_name,
                );
                if bypass_shell {
                    if !snap.class_name.eq_ignore_ascii_case("ApplicationFrameWindow")
                        && !budget_expired(deadline)
                    {
                        let drilled =
                            self.drill_from_root_light(cur_el.clone(), snap.clone(), x, y, deadline);
                        if !Self::snapshots_same_element(&drilled.snap, &snap)
                            && !matches!(drilled.snap.control_type_id, CT_WINDOW | CT_DOCUMENT)
                        {
                            return Some(drilled);
                        }
                    }
                    if !(is_own_bar && matches!(snap.control_type_id, CT_WINDOW | CT_DOCUMENT)) {
                        direct_window_fallback = Some(LightDrillHit::leaf(cur_el, snap, false));
                    }
                } else if uia_logic::should_drill_from_direct_hit(
                    snap.control_type_id,
                    snap.rect,
                    win_rc,
                    &snap.name,
                    &snap.automation_id,
                ) {
                    if budget_expired(deadline) {
                        return Some(LightDrillHit::leaf(cur_el, snap, true));
                    }
                    let drilled =
                        self.drill_from_root_light(cur_el.clone(), snap.clone(), x, y, deadline);
                    if !drilled.is_hollow_container
                        && (!Self::snapshots_same_element(&drilled.snap, &snap)
                            || !matches!(
                                drilled.snap.control_type_id,
                                CT_WINDOW | CT_DOCUMENT | CT_PANE
                            ))
                    {
                        if is_chromium_window
                            && !matches!(
                                drilled.snap.control_type_id,
                                CT_MENU | CT_MENU_ITEM | CT_TOOL_TIP
                            )
                            && !budget_expired(deadline)
                        {
                            if let Some(portal_hit) = self.probe_chromium_tail_portal_light(
                                root_hwnd,
                                x,
                                y,
                                win_rc,
                                deadline,
                            ) {
                                return Some(portal_hit);
                            }
                        }
                        return Some(drilled);
                    }
                    if !budget_expired(deadline) {
                        if let Some(rescued) =
                            self.rescue_out_of_flow_popup_light(&cur_el, x, y, win_rc, deadline)
                        {
                            if !rescued.is_hollow_container
                                && (!Self::snapshots_same_element(&rescued.snap, &snap)
                                    || !matches!(
                                        rescued.snap.control_type_id,
                                        CT_WINDOW | CT_DOCUMENT | CT_PANE
                                    ))
                            {
                                return Some(rescued);
                            }
                        }
                    }
                    // Direct hit landed on an undrilled/hollow shell (such as Electron's
                    // `data:text/html` splash Document or Win11 legacy taskbar wrapper `Pane`s) —
                    // remember its RuntimeId to skip it during root_hwnd top-down drill so sibling
                    // branches (such as `[1] Document` or XAML Island hosts) can be reached!
                    if !snap.runtime_id.is_empty() {
                        failed_direct_rid = Some(snap.runtime_id.clone());
                    }
                    direct_window_fallback = Some(drilled);
                } else {
                    if is_chromium_window
                        && !matches!(snap.control_type_id, CT_MENU | CT_MENU_ITEM | CT_TOOL_TIP)
                        && !budget_expired(deadline)
                    {
                        if let Some(portal_hit) =
                            self.probe_chromium_tail_portal_light(root_hwnd, x, y, win_rc, deadline)
                        {
                            return Some(portal_hit);
                        }
                    }
                    return Some(LightDrillHit::leaf(cur_el, snap, false));
                }
            }
        }

        if budget_expired(deadline) {
            return direct_window_fallback;
        }

        let handle_drill = unsafe {
            self.automation
                .ElementFromHandleBuildCache(root_hwnd, light_req)
                .ok()
        }
        .map(|root_el| {
            let root_snap = Self::read_light_snapshot(&root_el);
            let root_class = root_snap.class_name.clone();
            let mut drilled = self.drill_from_root_light_with_skip(
                root_el.clone(),
                root_snap.clone(),
                x,
                y,
                deadline,
                failed_direct_rid.as_deref(),
            );
            if (drilled.is_hollow_container
                || matches!(
                    drilled.snap.control_type_id,
                    CT_WINDOW | CT_DOCUMENT | CT_PANE
                ))
                && !budget_expired(deadline)
            {
                if let Some(pop_hit) =
                    self.rescue_out_of_flow_popup_light(&root_el, x, y, win_rc, deadline)
                {
                    if !pop_hit.is_hollow_container
                        || !Self::snapshots_same_element(&pop_hit.snap, &root_snap)
                    {
                        drilled = pop_hit;
                    }
                }
            }
            let stuck_at_root = drilled.snap.control_type_id == CT_WINDOW
                && (Self::snapshots_same_element(&drilled.snap, &root_snap)
                    || root_class.eq_ignore_ascii_case("ApplicationFrameWindow"));
            let fallback_is_tighter = (drilled.is_hollow_container
                || Self::snapshots_same_element(&drilled.snap, &root_snap))
                && direct_window_fallback.as_ref().is_some_and(|fb| {
                    !Self::snapshots_same_element(&fb.snap, &root_snap)
                        && fb.snap.rect.w > 0
                        && fb.snap.rect.h > 0
                        && (fb.snap.rect.w as i64) * (fb.snap.rect.h as i64)
                            < (drilled.snap.rect.w.max(1) as i64)
                                * (drilled.snap.rect.h.max(1) as i64)
                });
            (drilled, stuck_at_root, fallback_is_tighter)
        });

        if let Some((drilled, stuck_at_root, fallback_is_tighter)) = handle_drill {
            if fallback_is_tighter {
                if let Some(fb) = direct_window_fallback {
                    return Some(fb);
                }
            }
            if !stuck_at_root || budget_expired(deadline) {
                return Some(drilled);
            }
            if let Some((uwp_root, uwp_snap)) = self.walk_root_by_pid_light(target_pid, x, y) {
                return Some(self.drill_from_root_light(uwp_root, uwp_snap, x, y, deadline));
            }
            return Some(drilled);
        }

        if budget_expired(deadline) {
            return direct_window_fallback;
        }

        if let Some((uwp_root, uwp_snap)) = self.walk_root_by_pid_light(target_pid, x, y) {
            return Some(self.drill_from_root_light(uwp_root, uwp_snap, x, y, deadline));
        }
        direct_window_fallback
    }

    fn drill_from_root_light(
        &self,
        root_el: IUIAutomationElement,
        root_snap: CachedUiaSnapshot,
        x: i32,
        y: i32,
        deadline: Option<Instant>,
    ) -> LightDrillHit {
        self.drill_from_root_light_with_skip(root_el, root_snap, x, y, deadline, None)
    }

    fn drill_from_root_light_with_skip(
        &self,
        root_el: IUIAutomationElement,
        root_snap: CachedUiaSnapshot,
        x: i32,
        y: i32,
        deadline: Option<Instant>,
        skip_runtime_id: Option<&[i32]>,
    ) -> LightDrillHit {
        let mut guard =
            RuntimeIdCycleGuard::new(uia_logic::MAX_PHYSICAL_DEPTH + DRILL_CYCLE_GUARD_SLACK);
        let _ = guard.visit(&root_snap.runtime_id);
        let mut walk_budget = uia_logic::UiaWalkBudget::new(
            uia_logic::MAX_PHYSICAL_DEPTH,
            uia_logic::MAX_BATCH_CHILDREN_SCAN * 2,
            deadline,
        );
        self.drill_deepest_light(
            root_el,
            root_snap,
            x,
            y,
            DrillBudget::default(),
            &mut guard,
            deadline,
            &mut walk_budget,
            skip_runtime_id,
        )
    }

    fn rescue_out_of_flow_popup_light(
        &self,
        container_el: &IUIAutomationElement,
        x: i32,
        y: i32,
        win_rect: ScreenRect,
        deadline: Option<Instant>,
    ) -> Option<LightDrillHit> {
        if deadline.is_some_and(|dl| Instant::now() >= dl) {
            return None;
        }
        // Stage 1 (O(children), safe on huge DOMs): check shallow direct children (and 1 hop under
        // a full-window root Pane) for Pane/List/Menu/Window/ToolTip portals.
        let direct = self.fetch_children_light(container_el);
        let mut shallow_items: Vec<(IUIAutomationElement, CachedUiaSnapshot)> = Vec::new();
        let mut shallow_metas: Vec<uia_logic::DrillCandidateMeta> = Vec::new();
        let mut push_if_portal = |el: IUIAutomationElement, cs: CachedUiaSnapshot| {
            if matches!(cs.control_type_id, CT_MENU | CT_WINDOW | CT_TOOL_TIP | CT_PANE | CT_LIST) {
                let idx = shallow_items.len();
                shallow_metas.push(uia_logic::DrillCandidateMeta {
                    index: idx,
                    control_type: cs.control_type.clone(),
                    name: cs.name.clone(),
                    automation_id: cs.automation_id.clone(),
                    class_name: cs.class_name.clone(),
                    rect: cs.rect,
                    is_offscreen: cs.is_offscreen,
                });
                shallow_items.push((el, cs));
            }
        };
        for (el, cs) in direct {
            if deadline.is_some_and(|dl| Instant::now() >= dl) {
                break;
            }
            let is_shell_pane = cs.control_type_id == CT_PANE && uia_logic::rect_contains_point(cs.rect, x, y);
            let is_zero_portal_anchor = matches!(cs.control_type_id, CT_GROUP | CT_PANE)
                && (cs.rect.w <= 1 || cs.rect.h <= 1);
            if is_shell_pane || is_zero_portal_anchor {
                for (sub_el, sub_cs) in self.fetch_children_light(&el) {
                    push_if_portal(sub_el, sub_cs);
                }
            }
            push_if_portal(el, cs);
        }
        if let Some(chosen_idx) = uia_logic::pick_best_out_of_flow_popup(&shallow_metas, x, y, win_rect) {
            let (pop_el, pop_snap) = shallow_items.swap_remove(chosen_idx);
            return Some(self.drill_from_root_light(pop_el, pop_snap, x, y, deadline));
        }

        // Stage 2: TreeScope_Descendants is STRICTLY FORBIDDEN on the Hover hotpath!
        // Only run on Tap commit (`UiaBudget::Tap`) where deep popup search is budgeted.
        if !self.budget.allow_descendant_popup_scan() {
            return None;
        }
        let popup_cond = self.popup_condition.as_ref()?;
        let arr = unsafe {
            container_el
                .FindAllBuildCache(TreeScope_Descendants, popup_cond, &self.drill_light_cache_req)
                .ok()?
        };
        let len = (unsafe { arr.Length().ok()? }.max(0) as usize)
            .min(uia_logic::MAX_POPUP_DESCENDANT_SCAN);
        if len == 0 {
            return None;
        }
        let mut items: Vec<(IUIAutomationElement, CachedUiaSnapshot)> = Vec::with_capacity(len);
        let mut metas: Vec<uia_logic::DrillCandidateMeta> = Vec::with_capacity(len);
        for i in 0..len {
            let Ok(child) = (unsafe { arr.GetElement(i as i32) }) else { continue; };
            let csnap = Self::read_light_snapshot(&child);
            let idx = items.len();
            metas.push(uia_logic::DrillCandidateMeta {
                index: idx,
                control_type: csnap.control_type.clone(),
                name: csnap.name.clone(),
                automation_id: csnap.automation_id.clone(),
                class_name: csnap.class_name.clone(),
                rect: csnap.rect,
                is_offscreen: csnap.is_offscreen,
            });
            items.push((child, csnap));
        }
        let chosen_idx = uia_logic::pick_best_out_of_flow_popup(&metas, x, y, win_rect)?;
        let (pop_el, pop_snap) = items.swap_remove(chosen_idx);
        Some(self.drill_from_root_light(pop_el, pop_snap, x, y, deadline))
    }

    /// Lightweight O(tail-children) rescue for Chromium/Electron React/BaseUI/Radix floating
    /// portals (such as Antigravity 2.39's "This Conversation" popover) when `ElementFromPoint`
    /// penetrates to the background chat log or composer underneath.
    fn probe_chromium_tail_portal_light(
        &self,
        root_hwnd: HWND,
        x: i32,
        y: i32,
        win_rect: ScreenRect,
        deadline: Option<Instant>,
    ) -> Option<LightDrillHit> {
        if deadline.is_some_and(|dl| Instant::now() >= dl) {
            return None;
        }
        let root_el = unsafe {
            self.automation
                .ElementFromHandleBuildCache(root_hwnd, &self.drill_light_cache_req)
                .ok()?
        };
        let mut cur = root_el;
        let mut cur_snap = Self::read_light_snapshot(&cur);
        // Walk down at most 6 shallow container hops to reach the active Chromium `Document`.
        for _ in 0..6 {
            if cur_snap.control_type_id == CT_DOCUMENT
                || deadline.is_some_and(|dl| Instant::now() >= dl)
            {
                break;
            }
            let children = self.fetch_children_light(&cur);
            let next_doc = children.iter().position(|(_, cs)| {
                cs.control_type_id == CT_DOCUMENT && uia_logic::rect_contains_point(cs.rect, x, y)
            });
            let next_idx = next_doc.or_else(|| {
                children.iter().position(|(_, cs)| {
                    matches!(cs.control_type_id, CT_PANE | CT_WINDOW | CT_GROUP)
                        && !uia_logic::is_dead_end_render_shell(
                            &cs.control_type,
                            &cs.class_name,
                            &cs.name,
                            &cs.automation_id,
                        )
                        && uia_logic::rect_contains_point(cs.rect, x, y)
                })
            });
            let Some(idx) = next_idx else {
                break;
            };
            let (next_el, next_snap) = children.into_iter().nth(idx)?;
            cur = next_el;
            cur_snap = next_snap;
        }
        if cur_snap.control_type_id != CT_DOCUMENT || deadline.is_some_and(|dl| Instant::now() >= dl)
        {
            return None;
        }

        let win_area = (win_rect.w.max(1) as i64) * (win_rect.h.max(1) as i64);
        let to_meta = |index: usize, cs: &CachedUiaSnapshot| uia_logic::DrillCandidateMeta {
            index,
            control_type: cs.control_type.clone(),
            name: cs.name.clone(),
            automation_id: cs.automation_id.clone(),
            class_name: cs.class_name.clone(),
            rect: cs.rect,
            is_offscreen: cs.is_offscreen,
        };

        let scan_tail_portals = |parent: &IUIAutomationElement,
                                 from_document_tail: bool|
         -> Option<LightDrillHit> {
            let children = self.fetch_children_light(parent);
            if children.len() <= 1 {
                return None;
            }
            let start = children.len().saturating_sub(8);
            let mut direct_items: Vec<(IUIAutomationElement, CachedUiaSnapshot)> = Vec::new();
            let mut direct_metas: Vec<uia_logic::DrillCandidateMeta> = Vec::new();
            let mut wrapped_items: Vec<(IUIAutomationElement, CachedUiaSnapshot)> = Vec::new();
            let mut wrapped_metas: Vec<uia_logic::DrillCandidateMeta> = Vec::new();

            for (orig_idx, (el, cs)) in children.into_iter().enumerate().skip(start) {
                if deadline.is_some_and(|dl| Instant::now() >= dl) {
                    break;
                }
                if orig_idx == 0 && from_document_tail {
                    continue;
                }
                if cs.automation_id.trim().eq_ignore_ascii_case("root") {
                    continue;
                }
                let area = (cs.rect.w.max(0) as i64) * (cs.rect.h.max(0) as i64);
                let is_zero_rect = cs.rect.w <= 1 || cs.rect.h <= 1;
                let is_backdrop_wrapper =
                    area * 100 >= win_area * 65 && uia_logic::rect_contains_point(cs.rect, x, y);
                if is_zero_rect || is_backdrop_wrapper {
                    let sub_children = self.fetch_children_light(&el);
                    for (sub_el, sub_cs) in sub_children.into_iter().take(16) {
                        if deadline.is_some_and(|dl| Instant::now() >= dl) {
                            break;
                        }
                        let sub_area =
                            (sub_cs.rect.w.max(0) as i64) * (sub_cs.rect.h.max(0) as i64);
                        if (sub_cs.rect.w <= 1 || sub_cs.rect.h <= 1)
                            || (sub_area * 100 >= win_area * 65
                                && uia_logic::rect_contains_point(sub_cs.rect, x, y))
                        {
                            for (g_el, g_cs) in self.fetch_children_light(&sub_el).into_iter().take(16) {
                                let widx = wrapped_items.len();
                                wrapped_metas.push(to_meta(widx, &g_cs));
                                wrapped_items.push((g_el, g_cs));
                            }
                        } else {
                            let widx = wrapped_items.len();
                            wrapped_metas.push(to_meta(widx, &sub_cs));
                            wrapped_items.push((sub_el, sub_cs));
                        }
                    }
                } else {
                    let mut meta = to_meta(orig_idx, &cs);
                    // Preserve original sibling index (unique per child; >0 for document-tail portals).
                    meta.index = orig_idx;
                    direct_metas.push(meta);
                    direct_items.push((el, cs));
                }
            }

            if !wrapped_metas.is_empty() {
                if let Some(chosen) = uia_logic::pick_best_floating_portal_candidate(
                    &wrapped_metas,
                    x,
                    y,
                    win_rect,
                    true,
                    from_document_tail,
                ) {
                    let (pop_el, pop_snap) = wrapped_items.swap_remove(chosen);
                    return Some(self.drill_from_root_light(pop_el, pop_snap, x, y, deadline));
                }
            }
            if !direct_metas.is_empty() {
                if let Some(chosen_orig) = uia_logic::pick_best_floating_portal_candidate(
                    &direct_metas,
                    x,
                    y,
                    win_rect,
                    false,
                    from_document_tail,
                ) {
                    if let Some(pos) = direct_metas.iter().position(|m| m.index == chosen_orig) {
                        let (pop_el, pop_snap) = direct_items.swap_remove(pos);
                        return Some(self.drill_from_root_light(pop_el, pop_snap, x, y, deadline));
                    }
                }
            }
            None
        };

        // 1. Check trailing portals mounted directly under `RootWebArea` (standard createPortal).
        if let Some(hit) = scan_tail_portals(&cur, true) {
            return Some(hit);
        }
        // 2. Fallback: check trailing portals mounted at the end of `#root` container.
        if !deadline.is_some_and(|dl| Instant::now() >= dl) {
            let doc_children = self.fetch_children_light(&cur);
            if let Some((root_div, _)) = doc_children
                .into_iter()
                .find(|(_, cs)| cs.automation_id.trim().eq_ignore_ascii_case("root"))
            {
                if let Some(hit) = scan_tail_portals(&root_div, false) {
                    return Some(hit);
                }
            }
        }
        None
    }

    fn walk_root_by_pid_light(
        &self,
        target_pid: u32,
        x: i32,
        y: i32,
    ) -> Option<(IUIAutomationElement, CachedUiaSnapshot)> {
        if is_uia_forbidden_for_pid(target_pid) {
            return None;
        }
        let desktop = unsafe { self.automation.GetRootElement().ok()? };
        let Ok(mut child) = (unsafe {
            self.walker
                .GetFirstChildElementBuildCache(&desktop, &self.ancestor_cache_req)
        }) else {
            return None;
        };
        let mut best_core: Option<IUIAutomationElement> = None;
        let mut best_pid: Option<IUIAutomationElement> = None;
        let mut guard = RuntimeIdCycleGuard::new(MAX_DESKTOP_ROOT_SCAN);
        for _ in 0..MAX_DESKTOP_ROOT_SCAN {
            let rid = cached_runtime_id(&child);
            if !guard.visit(&rid) { break; }
            let c_name = unsafe { child.CachedName() }.map(|b| b.to_string()).unwrap_or_default();
            if c_name != "Anything-to-Prompt Overlay" {
                let c_rect = unsafe { child.CachedBoundingRectangle() }
                    .map(rect_to_screen_rect)
                    .unwrap_or(ScreenRect { x: 0, y: 0, w: 0, h: 0 });
                if uia_logic::rect_contains_point(c_rect, x, y) {
                    let c_pid = unsafe { child.CachedProcessId() }.map(|p| p.max(0) as u32).unwrap_or(0);
                    let c_cls = unsafe { child.CachedClassName() }.map(|b| b.to_string()).unwrap_or_default();
                    if c_cls.eq_ignore_ascii_case("Windows.UI.Core.CoreWindow") {
                        best_core = Some(child.clone());
                        break;
                    }
                    if c_cls.eq_ignore_ascii_case("ApplicationFrameWindow") {
                        if let Ok(mut sub) = unsafe {
                            self.walker.GetFirstChildElementBuildCache(&child, &self.ancestor_cache_req)
                        } {
                            let mut sub_guard = RuntimeIdCycleGuard::new(MAX_APP_FRAME_CHILDREN_SCAN);
                            for _ in 0..MAX_APP_FRAME_CHILDREN_SCAN {
                                let srid = cached_runtime_id(&sub);
                                if !sub_guard.visit(&srid) { break; }
                                let s_cls = unsafe { sub.CachedClassName() }.map(|b| b.to_string()).unwrap_or_default();
                                let s_rect = unsafe { sub.CachedBoundingRectangle() }
                                    .map(rect_to_screen_rect)
                                    .unwrap_or(ScreenRect { x: 0, y: 0, w: 0, h: 0 });
                                if s_cls.eq_ignore_ascii_case("Windows.UI.Core.CoreWindow")
                                    && uia_logic::rect_contains_point(s_rect, x, y)
                                {
                                    best_core = Some(sub);
                                    break;
                                }
                                let Ok(next_sub) = (unsafe {
                                    self.walker.GetNextSiblingElementBuildCache(&sub, &self.ancestor_cache_req)
                                }) else { break; };
                                sub = next_sub;
                            }
                            if best_core.is_some() { break; }
                        }
                    }
                    if target_pid != 0 && c_pid == target_pid && best_pid.is_none() {
                        best_pid = Some(child.clone());
                    }
                }
            }
            let Ok(next) = (unsafe {
                self.walker.GetNextSiblingElementBuildCache(&child, &self.ancestor_cache_req)
            }) else { break; };
            child = next;
        }
        let chosen = best_core.or(best_pid)?;
        let refreshed = unsafe { chosen.BuildUpdatedCache(&self.drill_light_cache_req).ok()? };
        let snap = Self::read_light_snapshot(&refreshed);
        Some((refreshed, snap))
    }

    fn fetch_children_light(
        &self,
        el: &IUIAutomationElement,
    ) -> Vec<(IUIAutomationElement, CachedUiaSnapshot)> {
        if let Ok(arr) = unsafe {
            el.FindAllBuildCache(
                TreeScope_Children,
                &self.true_condition,
                &self.drill_light_cache_req,
            )
        } {
            let len = (unsafe { arr.Length().unwrap_or(0) }.max(0) as usize)
                .min(uia_logic::MAX_BATCH_CHILDREN_SCAN);
            let mut out = Vec::with_capacity(len);
            for i in 0..len {
                if let Ok(child) = unsafe { arr.GetElement(i as i32) } {
                    let csnap = Self::read_light_snapshot(&child);
                    out.push((child, csnap));
                }
            }
            return out;
        }
        let mut out = Vec::new();
        if let Ok(mut child) = unsafe {
            self.walker
                .GetFirstChildElementBuildCache(el, &self.drill_light_cache_req)
        } {
            let mut sib_guard = RuntimeIdCycleGuard::new(uia_logic::MAX_SIBLINGS_PER_LEVEL);
            for _ in 0..uia_logic::MAX_SIBLINGS_PER_LEVEL {
                let csnap = Self::read_light_snapshot(&child);
                if !sib_guard.visit(&csnap.runtime_id) { break; }
                out.push((child.clone(), csnap));
                let Ok(next) = (unsafe {
                    self.walker
                        .GetNextSiblingElementBuildCache(&child, &self.drill_light_cache_req)
                }) else { break; };
                child = next;
            }
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn drill_deepest_light(
        &self,
        el: IUIAutomationElement,
        snap: CachedUiaSnapshot,
        x: i32,
        y: i32,
        budget: DrillBudget,
        guard: &mut RuntimeIdCycleGuard,
        deadline: Option<Instant>,
        walk_budget: &mut uia_logic::UiaWalkBudget,
        skip_runtime_id: Option<&[i32]>,
    ) -> LightDrillHit {
        if !budget.can_descend()
            || walk_budget
                .try_visit(budget.physical_depth, Instant::now())
                .is_err()
        {
            return LightDrillHit::leaf(el, snap, false);
        }
        if deadline.is_some_and(|dl| Instant::now() >= dl) {
            return LightDrillHit::leaf(el, snap, true);
        }
        let snap_ct_id = snap.control_type_id;
        let children = self.fetch_children_light(&el);
        if children.is_empty() {
            return LightDrillHit::leaf_with_hollow(
                el,
                snap,
                false,
                uia_logic::is_hollow_container_control_type(snap_ct_id),
            );
        }
        let metas: Vec<uia_logic::DrillCandidateMeta> = children
            .iter()
            .enumerate()
            .map(|(idx, (_, cs))| uia_logic::DrillCandidateMeta {
                index: idx,
                control_type: cs.control_type.clone(),
                name: cs.name.clone(),
                automation_id: cs.automation_id.clone(),
                class_name: cs.class_name.clone(),
                rect: cs.rect,
                is_offscreen: cs.is_offscreen,
            })
            .collect();
        // Zero-extra-RPC checks: evaluate directly over already-fetched child `metas`.
        let has_fg_child = uia_logic::has_foreground_child_at(&metas, (x, y));
        let has_vis_children = uia_logic::has_any_visible_semantic_child(&metas);
        let allow_xaml_probe = budget.physical_depth <= 1;
        let ranked =
            uia_logic::rank_drill_candidates_for_depth(&metas, x, y, allow_xaml_probe);
        if ranked.is_empty() {
            return LightDrillHit::leaf_with_hollow(
                el,
                snap,
                has_fg_child,
                !has_vis_children && uia_logic::is_hollow_container_control_type(snap_ct_id),
            );
        }
        let push_ancestor_if_eligible = |hit: &mut LightDrillHit, parent: &CachedUiaSnapshot| {
            if hit.ancestors_inner_to_outer.len() < uia_logic::MAX_PROMOTION_ANCESTOR_HOPS
                && !matches!(parent.control_type_id, CT_WINDOW | CT_DOCUMENT)
                && !Self::snapshots_same_element(&hit.snap, parent)
            {
                hit.ancestors_inner_to_outer.push(parent.clone());
            }
        };
        let branch_limit = if budget.physical_depth <= 1 {
            uia_logic::MAX_ROOT_BACKTRACK_BRANCHES
        } else {
            uia_logic::MAX_BACKTRACK_BRANCHES
        };
        let mut fallback: Option<LightDrillHit> = None;
        for &cand_idx in ranked.iter().take(branch_limit) {
            if deadline.is_some_and(|dl| Instant::now() >= dl) {
                break;
            }
            let (ref chosen, ref chosen_snap) = children[cand_idx];
            if budget.physical_depth == 0
                && skip_runtime_id.is_some_and(|skip| {
                    !skip.is_empty() && skip == chosen_snap.runtime_id.as_slice()
                })
            {
                continue;
            }
            if !guard.visit(&chosen_snap.runtime_id) {
                continue;
            }
            let transparent = uia_logic::is_light_transparent_wrapper(
                &chosen_snap.control_type,
                &chosen_snap.name,
                &chosen_snap.automation_id,
                &chosen_snap.class_name,
                chosen_snap.rect,
            );
            let next_budget = budget.advance(transparent);
            let mut child_hit = self.drill_deepest_light(
                chosen.clone(),
                chosen_snap.clone(),
                x,
                y,
                next_budget,
                guard,
                deadline,
                walk_budget,
                skip_runtime_id,
            );
            let is_dead = uia_logic::is_dead_end_render_shell(
                &child_hit.snap.control_type,
                &child_hit.snap.class_name,
                &child_hit.snap.name,
                &child_hit.snap.automation_id,
            );
            let descended = !Self::snapshots_same_element(&child_hit.snap, chosen_snap);
            let is_meaningful = uia_logic::is_meaningful_drill_hit_with_hollow(
                child_hit.snap.control_type_id,
                &child_hit.snap.name,
                &child_hit.snap.automation_id,
                is_dead,
                descended,
                child_hit.is_hollow_container,
            );
            if is_meaningful {
                push_ancestor_if_eligible(&mut child_hit, &snap);
                return child_hit;
            }
            if !is_dead {
                let replace_fallback = match &fallback {
                    None => true,
                    Some(prev) => prev.is_hollow_container && !child_hit.is_hollow_container,
                };
                if replace_fallback {
                    push_ancestor_if_eligible(&mut child_hit, &snap);
                    fallback = Some(child_hit);
                }
            }
        }
        fallback.unwrap_or_else(|| {
            LightDrillHit::leaf_with_hollow(
                el,
                snap,
                has_fg_child,
                !has_vis_children && uia_logic::is_hollow_container_control_type(snap_ct_id),
            )
        })
    }

    fn hydrate_winner(
        &self,
        el: IUIAutomationElement,
        light_snap: CachedUiaSnapshot,
        include_tap_states: bool,
    ) -> (IUIAutomationElement, CachedUiaSnapshot) {
        let full_req = self.cache_req_for(include_tap_states);
        match unsafe { el.BuildUpdatedCache(full_req) } {
            Ok(hydrated) => {
                let full_snap = Self::read_cached_snapshot(&hydrated, include_tap_states);
                (hydrated, full_snap)
            }
            Err(_) => (el, light_snap),
        }
    }

    pub fn inspect_point_for_window(
        &self,
        root_hwnd: HWND,
        target_pid: u32,
        x: i32,
        y: i32,
        include_ancestors_and_text: bool,
    ) -> Option<UiaElementInfo> {
        self.inspect_point_for_window_with_hover_meta(
            root_hwnd,
            target_pid,
            x,
            y,
            include_ancestors_and_text,
        )
        .map(|r| r.info)
    }

    pub fn inspect_point_for_window_with_hover_meta(
        &self,
        root_hwnd: HWND,
        target_pid: u32,
        x: i32,
        y: i32,
        include_ancestors_and_text: bool,
    ) -> Option<FastUiaHoverResult> {
        let wall_deadline = self
            .budget
            .wall_budget_ms()
            .map(|ms| Instant::now() + Duration::from_millis(ms));
        let LightDrillHit {
            el: light_el,
            snap: light_snap,
            mut has_foreground_child,
            mut ancestors_inner_to_outer,
            mut is_hollow_container,
        } = self.find_target_light(root_hwnd, target_pid, x, y)?;
        let (mut el, mut snap) =
            self.hydrate_winner(light_el, light_snap, include_ancestors_and_text);
        let cache_req = self.cache_req_for(include_ancestors_and_text);

        let win_rect = get_window_screen_rect_pub(root_hwnd);
        let mon = MonitorSpace::for_point(x, y, root_hwnd);
        let monitor_rect = ScreenRect {
            x: mon.origin_x,
            y: mon.origin_y,
            w: mon.width_px,
            h: mon.height_px,
        };
        let effective_clip_win = if uia_logic::rect_contains_point(win_rect, x, y) {
            win_rect
        } else {
            monitor_rect
        };

        if uia_logic::is_promotable_leaf(&snap) {
            let mut anc_els: Vec<IUIAutomationElement> =
                Vec::with_capacity(uia_logic::MAX_PROMOTION_ANCESTOR_HOPS);
            let mut anc_snaps: Vec<CachedUiaSnapshot> =
                Vec::with_capacity(uia_logic::MAX_PROMOTION_ANCESTOR_HOPS);
            let mut promo_guard = RuntimeIdCycleGuard::new(
                uia_logic::MAX_PROMOTION_ANCESTOR_HOPS + PROMOTION_CYCLE_GUARD_SLACK,
            );
            let _ = promo_guard.visit(&snap.runtime_id);
            let mut cur = el.clone();
            for _ in 0..uia_logic::MAX_PROMOTION_ANCESTOR_HOPS {
                let Ok(parent) =
                    (unsafe { self.walker.GetParentElementBuildCache(&cur, cache_req) })
                else { break; };
                let psnap = Self::read_cached_snapshot(&parent, include_ancestors_and_text);
                if !promo_guard.visit(&psnap.runtime_id) { break; }
                let is_barrier = uia_logic::is_promotion_barrier(&psnap.control_type);
                anc_els.push(parent.clone());
                anc_snaps.push(psnap);
                if is_barrier { break; }
                cur = parent;
            }
            if let Some(decision) = uia_logic::evaluate_interactive_promotion(
                &snap,
                &anc_snaps,
                (x, y),
                effective_clip_win,
                Some(monitor_rect),
            ) {
                el = anc_els[decision.ancestor_index].clone();
                snap = decision.promoted_snapshot;
                has_foreground_child = false;
                ancestors_inner_to_outer.clear();
                is_hollow_container = false;
            }
        }

        // If the direct hit landed on an anonymous layout wrapper without descending from its
        // enclosing card, collect a bounded parent chain (stopping immediately at Window/Document)
        // so `resolve_padded_card_from_ancestors` can lock the enclosing card whitespace.
        if ancestors_inner_to_outer.is_empty()
            && !has_foreground_child
            && uia_logic::is_anonymous_layout_wrapper_snapshot(&snap)
        {
            let mut card_guard = RuntimeIdCycleGuard::new(
                uia_logic::MAX_PROMOTION_ANCESTOR_HOPS + PROMOTION_CYCLE_GUARD_SLACK,
            );
            let _ = card_guard.visit(&snap.runtime_id);
            let mut cur = el.clone();
            for _ in 0..uia_logic::MAX_PROMOTION_ANCESTOR_HOPS {
                if wall_deadline.is_some_and(|dl| Instant::now() >= dl) {
                    break;
                }
                let Ok(parent) = (unsafe {
                    self.walker
                        .GetParentElementBuildCache(&cur, &self.drill_light_cache_req)
                }) else {
                    break;
                };
                let psnap = Self::read_light_snapshot(&parent);
                if !card_guard.visit(&psnap.runtime_id) {
                    break;
                }
                if matches!(psnap.control_type_id, CT_WINDOW | CT_DOCUMENT) {
                    break;
                }
                ancestors_inner_to_outer.push(psnap);
                cur = parent;
            }
        }

        let need_parent_check = include_ancestors_and_text
            || may_be_top_level_window_control_type(snap.control_type_id);
        let parent_opt = if need_parent_check {
            unsafe {
                self.walker
                    .GetParentElementBuildCache(&el, &self.ancestor_cache_req)
                    .ok()
            }
        } else {
            None
        };
        let has_grandparent = if may_be_top_level_window_control_type(snap.control_type_id) {
            parent_opt
                .as_ref()
                .and_then(|p| unsafe {
                    self.walker
                        .GetParentElementBuildCache(p, &self.ancestor_cache_req)
                        .ok()
                })
                .is_some()
        } else {
            true
        };
        let is_top_window = uia_logic::is_desktop_top_window(
            snap.control_type_id,
            snap.rect,
            win_rect,
            snap.native_window_handle,
            root_hwnd.0 as isize,
            has_grandparent,
        );

        if !is_top_window {
            let clipped =
                uia_logic::clip_element_rect(snap.rect, effective_clip_win, Some(monitor_rect));
            let exe_lower = if target_pid != 0 {
                office::fast_exe_basename_for_pid(target_pid).to_ascii_lowercase()
            } else {
                String::new()
            };
            let eff_offscreen = uia_logic::is_effectively_offscreen(
                &snap.control_type,
                snap.is_offscreen,
                clipped,
                (x, y),
                &exe_lower,
            );
            snap.is_offscreen = eff_offscreen;
            if let Some(c) = clipped {
                snap.rect = c;
            }
            if eff_offscreen && !include_ancestors_and_text {
                return None;
            }
        }

        let mut sibling_index = 0usize;
        let mut ancestors = Vec::new();
        let mut text_snippet = String::new();

        if include_ancestors_and_text {
            let mut prev_cur = el.clone();
            let mut prev_guard = RuntimeIdCycleGuard::new(uia_logic::MAX_PREV_SIBLING_SCAN);
            let _ = prev_guard.visit(&snap.runtime_id);
            for _ in 0..uia_logic::MAX_PREV_SIBLING_SCAN {
                let Ok(prev) = (unsafe {
                    self.walker
                        .GetPreviousSiblingElementBuildCache(&prev_cur, &self.ancestor_cache_req)
                }) else { break; };
                let prev_rid = cached_runtime_id(&prev);
                if !prev_guard.visit(&prev_rid) { break; }
                sibling_index += 1;
                prev_cur = prev;
            }

            let mut anc_guard = RuntimeIdCycleGuard::new(
                uia_logic::MAX_ANCESTOR_WALK_DEPTH + ANCESTOR_WALK_GUARD_SLACK,
            );
            let _ = anc_guard.visit(&snap.runtime_id);
            let mut next_parent = parent_opt;
            for _ in 0..uia_logic::MAX_ANCESTOR_WALK_DEPTH {
                let Some(p) = next_parent else { break; };
                let p_rid = cached_runtime_id(&p);
                if !anc_guard.visit(&p_rid) { break; }
                let p_ct_id = unsafe { p.CachedControlType() }.map(|c| c.0).unwrap_or(CT_CUSTOM);
                let p_ct = control_type_id_to_name(p_ct_id);
                let p_name_raw = unsafe { p.CachedName() }.map(|b| b.to_string()).unwrap_or_default();
                let p_aid = unsafe { p.CachedAutomationId() }.map(|b| b.to_string()).unwrap_or_default();
                let upper = unsafe {
                    self.walker
                        .GetParentElementBuildCache(&p, &self.ancestor_cache_req)
                        .ok()
                };
                if p_name_raw.trim().is_empty()
                    && p_aid.trim().is_empty()
                    && p_ct_id == CT_PANE
                    && upper.is_none()
                {
                    break;
                }
                ancestors.push(uia_logic::format_ancestor_entry(p_ct, &p_name_raw, &p_aid));
                next_parent = upper;
            }

            if !snap.is_password && snap.pattern_flags.text {
                if let Ok(tp) =
                    unsafe { el.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) }
                {
                    if let Ok(dr) = unsafe { tp.DocumentRange() } {
                        if let Ok(t) = unsafe { dr.GetText(uia_logic::TEXT_PATTERN_MAX_CHARS) } {
                            text_snippet = t.to_string().trim().to_string();
                        }
                    }
                }
            }
            // Phase 3 cascade step 2: 1-RPC direct CT_TEXT child Name readback for unnamed controls
            // (e.g. Button/Group/TreeItem wrapping a Text label) before falling back to Tooltip/OCR.
            if !snap.is_password && snap.name.trim().is_empty() && text_snippet.is_empty() {
                if let Some(text_cond) = self.text_condition.as_ref() {
                    if let Ok(arr) = unsafe {
                        el.FindAllBuildCache(
                            TreeScope_Children,
                            text_cond,
                            &self.drill_light_cache_req,
                        )
                    } {
                        let len = (unsafe { arr.Length().unwrap_or(0) }.max(0) as usize).min(4);
                        let mut parts = Vec::with_capacity(len);
                        for i in 0..len {
                            if let Ok(child) = unsafe { arr.GetElement(i as i32) } {
                                if let Ok(b) = unsafe { child.CachedName() } {
                                    let t = b.to_string().trim().to_string();
                                    if !t.is_empty() && !parts.contains(&t) {
                                        parts.push(t);
                                    }
                                }
                            }
                        }
                        if !parts.is_empty() {
                            text_snippet = parts.join(" ");
                        }
                    }
                }
            }
        }

        let card_ancestors: Vec<UiaElementInfo> = ancestors_inner_to_outer
            .into_iter()
            .filter_map(|mut asnap| {
                if let Some(clipped) =
                    uia_logic::clip_element_rect(asnap.rect, effective_clip_win, Some(monitor_rect))
                {
                    asnap.rect = clipped;
                }
                let is_anc_root = matches!(asnap.control_type_id, CT_WINDOW | CT_DOCUMENT);
                if is_anc_root {
                    return None;
                }
                Some(asnap.to_uia_element_info(0, Vec::new(), String::new(), false, false))
            })
            .collect();

        Some(FastUiaHoverResult {
            info: snap.to_uia_element_info(
                sibling_index,
                ancestors,
                text_snippet,
                is_top_window,
                include_ancestors_and_text,
            ),
            has_foreground_child_under_cursor: has_foreground_child,
            card_ancestors,
            is_hollow_container,
        })
    }
}

pub fn warmup_thread_local_session(budget: UiaBudget) -> bool {
    THREAD_FAST_UIA.with(|slot| {
        let mut borrow = slot.borrow_mut();
        if borrow.is_none() {
            *borrow = FastUiaSession::new(budget);
        }
        if let Some(session) = borrow.as_mut() {
            session.ensure_budget(budget);
            true
        } else {
            false
        }
    })
}

fn apply_automation_timeouts(automation: &IUIAutomation, budget: UiaBudget) {
    if let Ok(auto6) = automation.cast::<IUIAutomation6>() {
        unsafe {
            let _ = auto6.SetConnectionRecoveryBehavior(ConnectionRecoveryBehaviorOptions_Enabled);
            let _ = auto6.SetConnectionTimeout(budget.connection_timeout_ms());
            let _ = auto6.SetTransactionTimeout(budget.transaction_timeout_ms());
        }
    }
}

thread_local! {
    static THREAD_FAST_UIA: RefCell<Option<FastUiaSession>> = const { RefCell::new(None) };
}

/// Executes `f` against a reusable thread-local `FastUiaSession` configured for `budget`,
/// preserving the distinction between `SessionUnavailable` (COM init failed) and
/// `EmptyOrFiltered` (session ran cleanly but returned `None`).
pub fn with_thread_local_session_outcome<T>(
    budget: UiaBudget,
    f: impl FnOnce(&FastUiaSession) -> Option<T>,
) -> FastUiaOutcome<T> {
    THREAD_FAST_UIA.with(|slot| {
        let mut borrow = slot.borrow_mut();
        if borrow.is_none() {
            *borrow = FastUiaSession::new(budget);
        }
        let Some(session) = borrow.as_mut() else {
            return FastUiaOutcome::SessionUnavailable;
        };
        session.ensure_budget(budget);
        match f(session) {
            Some(v) => FastUiaOutcome::Hit(v),
            None => FastUiaOutcome::EmptyOrFiltered,
        }
    })
}

/// Backward-compatible wrapper returning `Option<T>`.
pub fn with_thread_local_session<T>(
    budget: UiaBudget,
    f: impl FnOnce(&FastUiaSession) -> Option<T>,
) -> Option<T> {
    with_thread_local_session_outcome(budget, f).into_option()
}

/// Outcome-aware entry point returning [`FastUiaHoverResult`] with zero-extra-RPC
/// `has_foreground_child_under_cursor` and bounded `card_ancestors` for padded-card whitespace locking.
pub fn inspect_point_hover_outcome(
    budget: UiaBudget,
    root_hwnd: HWND,
    target_pid: u32,
    x: i32,
    y: i32,
    include_ancestors_and_text: bool,
) -> FastUiaOutcome<FastUiaHoverResult> {
    // R1 hard invariant: never initialize or invoke UIA for SolidWorks or UiaPolicy::Forbidden.
    if is_uia_forbidden_for_pid(target_pid) || is_uia_forbidden_for_hwnd(root_hwnd) {
        return FastUiaOutcome::EmptyOrFiltered;
    }
    let exe_lower = if target_pid != 0 {
        office::fast_exe_basename_for_pid(target_pid).to_ascii_lowercase()
    } else {
        String::new()
    };
    if is_exe_uia_suppressed(&exe_lower) {
        return FastUiaOutcome::EmptyOrFiltered;
    }
    let started = Instant::now();
    let outcome = with_thread_local_session_outcome(budget, |sess| {
        sess.inspect_point_for_window_with_hover_meta(
            root_hwnd,
            target_pid,
            x,
            y,
            include_ancestors_and_text,
        )
    });
    let elapsed_ms = started.elapsed().as_millis();
    let is_stall = !matches!(outcome, FastUiaOutcome::Hit(_))
        && elapsed_ms >= u128::from(budget.transaction_timeout_ms());
    record_exe_uia_outcome(&exe_lower, is_stall, elapsed_ms);
    outcome
}

/// Outcome-aware entry point for Hover & Tap UIA lookup via the native `IUIAutomation6` fast path.
/// Returns `EmptyOrFiltered` on R1 forbidden apps, 150ms/1200ms timeout, or offscreen rejection
/// so callers NEVER fall through to timeout-less legacy `uiautomation`.
pub fn inspect_point_cached_outcome(
    budget: UiaBudget,
    root_hwnd: HWND,
    target_pid: u32,
    x: i32,
    y: i32,
    include_ancestors_and_text: bool,
) -> FastUiaOutcome<UiaElementInfo> {
    // R1 hard invariant: never initialize or invoke UIA for SolidWorks or UiaPolicy::Forbidden.
    if is_uia_forbidden_for_pid(target_pid) || is_uia_forbidden_for_hwnd(root_hwnd) {
        return FastUiaOutcome::EmptyOrFiltered;
    }
    let exe_lower = if target_pid != 0 {
        office::fast_exe_basename_for_pid(target_pid).to_ascii_lowercase()
    } else {
        String::new()
    };
    if is_exe_uia_suppressed(&exe_lower) {
        return FastUiaOutcome::EmptyOrFiltered;
    }
    let started = Instant::now();
    let outcome = with_thread_local_session_outcome(budget, |sess| {
        sess.inspect_point_for_window(root_hwnd, target_pid, x, y, include_ancestors_and_text)
    });
    let elapsed_ms = started.elapsed().as_millis();
    let is_stall = !matches!(outcome, FastUiaOutcome::Hit(_))
        && elapsed_ms >= u128::from(budget.transaction_timeout_ms());
    record_exe_uia_outcome(&exe_lower, is_stall, elapsed_ms);
    outcome
}

/// Backward-compatible entry point returning `Option<UiaElementInfo>`.
pub fn inspect_point_cached(
    budget: UiaBudget,
    root_hwnd: HWND,
    target_pid: u32,
    x: i32,
    y: i32,
    include_ancestors_and_text: bool,
) -> Option<UiaElementInfo> {
    inspect_point_cached_outcome(
        budget,
        root_hwnd,
        target_pid,
        x,
        y,
        include_ancestors_and_text,
    )
    .into_option()
}

/// Outcome-aware 1-RPC cached point probe for `probe.rs:probe_uia_with_watchdog`.
/// Enforces the R1 SolidWorks + `UiaPolicy::Forbidden` guard on line 1 before touching COM/UIA.
pub fn probe_point_fast_outcome(x: i32, y: i32) -> FastUiaOutcome<(String, String, ScreenRect)> {
    let (_, pid, _, _) = crate::pick::resolve_root_window_at(x, y);
    if is_uia_forbidden_for_pid(pid) {
        return FastUiaOutcome::EmptyOrFiltered;
    }
    let Some(sess) = FastUiaSession::new(UiaBudget::Hover) else {
        return FastUiaOutcome::SessionUnavailable;
    };
    match sess.probe_point_single(x, y) {
        Some(v) => FastUiaOutcome::Hit(v),
        None => FastUiaOutcome::EmptyOrFiltered,
    }
}

/// Backward-compatible lightweight 1-RPC cached point probe.
pub fn probe_point_fast(x: i32, y: i32) -> Option<(String, String, ScreenRect)> {
    probe_point_fast_outcome(x, y).into_option()
}

static WAKE_COOLDOWN: OnceLock<Mutex<HashMap<isize, Instant>>> = OnceLock::new();

fn try_acquire_chromium_wake_slot(hwnd_key: isize) -> bool {
    if hwnd_key == 0 {
        return false;
    }
    let cache = WAKE_COOLDOWN.get_or_init(|| Mutex::new(HashMap::new()));
    let Ok(mut map) = cache.lock() else {
        return false;
    };
    let now = Instant::now();
    let cooldown = Duration::from_secs(CHROMIUM_WAKE_COOLDOWN_SECS);
    if let Some(&last) = map.get(&hwnd_key) {
        if now.saturating_duration_since(last) < cooldown {
            return false;
        }
    }
    if map.len() >= CHROMIUM_WAKE_CACHE_MAX_ENTRIES {
        map.retain(|_, ts| now.saturating_duration_since(*ts) < cooldown);
        if map.len() >= CHROMIUM_WAKE_CACHE_MAX_ENTRIES {
            if let Some(oldest_k) = map.iter().min_by_key(|(_, ts)| **ts).map(|(k, _)| *k) {
                map.remove(&oldest_k);
            }
        }
    }
    map.insert(hwnd_key, now);
    true
}

fn find_chromium_render_child_hwnd(root_hwnd: HWND) -> Option<HWND> {
    if root_hwnd.0.is_null() {
        return None;
    }
    struct FindCtx {
        found: Option<HWND>,
    }
    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut FindCtx);
        let mut buf = [0u16; 128];
        let n = GetClassNameW(hwnd, &mut buf);
        if n > 0 {
            let cls = String::from_utf16_lossy(&buf[..n as usize]);
            if cls.eq_ignore_ascii_case("Chrome_RenderWidgetHostHWND")
                || cls.eq_ignore_ascii_case("WebViewHost")
                || cls.eq_ignore_ascii_case("CefBrowserWindow")
            {
                ctx.found = Some(hwnd);
                return BOOL(0);
            }
        }
        BOOL(1)
    }
    let mut ctx = FindCtx { found: None };
    unsafe {
        let _ = EnumChildWindows(
            Some(root_hwnd),
            Some(enum_cb),
            LPARAM(&mut ctx as *mut FindCtx as isize),
        );
    }
    ctx.found
}

static ACTIVE_CHROMIUM_WAKES: AtomicUsize = AtomicUsize::new(0);

/// Sends a throttled (10s cooldown), non-blocking (80ms) `WM_GETOBJECT(OBJID_CLIENT)` ping to
/// wake dormant Chromium/Electron DOM accessibility trees (Tap-only synchronous path).
/// Enforces R1 on line 1.
fn try_wake_chromium_accessibility(root_hwnd: HWND, target_pid: u32, root_class: &str) -> bool {
    // R1 hard invariant: NEVER send WM_GETOBJECT to SolidWorks or UiaPolicy::Forbidden.
    if is_uia_forbidden_for_pid(target_pid) {
        return false;
    }
    let target_hwnd = find_chromium_render_child_hwnd(root_hwnd).unwrap_or(root_hwnd);
    if target_hwnd.0.is_null() {
        return false;
    }
    if !is_chromium_render_class(root_class) && target_hwnd == root_hwnd {
        return false;
    }
    if !try_acquire_chromium_wake_slot(target_hwnd.0 as isize) {
        return false;
    }
    let mut result: usize = 0;
    let ok = unsafe {
        SendMessageTimeoutW(
            target_hwnd,
            WM_GETOBJECT,
            WPARAM(0),
            LPARAM(OBJID_CLIENT.0 as isize),
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            CHROMIUM_WAKE_TIMEOUT_MS,
            Some(&mut result),
        )
    };
    ok.0 != 0
}

/// Fire-and-forget asynchronous Chromium `WM_GETOBJECT` wake for the Hover hotpath:
/// 0ms wait on `dsb-uia-hover`, strictly throttled by the 10s per-HWND cooldown and a
/// bounded concurrent worker cap (`MAX_CONCURRENT_CHROMIUM_WAKES`). Enforces R1 on line 1.
fn try_wake_chromium_accessibility_async(root_hwnd: HWND, target_pid: u32, root_class: &str) {
    if is_uia_forbidden_for_pid(target_pid) {
        return;
    }
    let target_hwnd = find_chromium_render_child_hwnd(root_hwnd).unwrap_or(root_hwnd);
    if target_hwnd.0.is_null() {
        return;
    }
    if !is_chromium_render_class(root_class) && target_hwnd == root_hwnd {
        return;
    }
    if !try_acquire_chromium_wake_slot(target_hwnd.0 as isize) {
        return;
    }
    if ACTIVE_CHROMIUM_WAKES.fetch_add(1, Ordering::AcqRel) >= MAX_CONCURRENT_CHROMIUM_WAKES {
        ACTIVE_CHROMIUM_WAKES.fetch_sub(1, Ordering::AcqRel);
        return;
    }
    let hwnd_raw = target_hwnd.0 as isize;
    let spawn_res = std::thread::Builder::new()
        .name("atp-chrome-wake".to_string())
        .spawn(move || {
            struct WakeGuard;
            impl Drop for WakeGuard {
                fn drop(&mut self) {
                    ACTIVE_CHROMIUM_WAKES.fetch_sub(1, Ordering::AcqRel);
                }
            }
            let _guard = WakeGuard;
            let hw = HWND(hwnd_raw as *mut std::ffi::c_void);
            let mut result: usize = 0;
            unsafe {
                let _ = SendMessageTimeoutW(
                    hw,
                    WM_GETOBJECT,
                    WPARAM(0),
                    LPARAM(OBJID_CLIENT.0 as isize),
                    SMTO_ABORTIFHUNG | SMTO_BLOCK,
                    CHROMIUM_WAKE_TIMEOUT_MS,
                    Some(&mut result),
                );
            }
        });
    if spawn_res.is_err() {
        ACTIVE_CHROMIUM_WAKES.fetch_sub(1, Ordering::AcqRel);
    }
}

static SYSTEM_INTERACTIVE_CURSORS: OnceLock<(isize, isize)> = OnceLock::new();

fn system_interactive_cursors() -> (isize, isize) {
    *SYSTEM_INTERACTIVE_CURSORS.get_or_init(|| unsafe {
        let hand = LoadCursorW(None, IDC_HAND)
            .map(|h| h.0 as isize)
            .unwrap_or(0);
        let ibeam = LoadCursorW(None, IDC_IBEAM)
            .map(|h| h.0 as isize)
            .unwrap_or(0);
        (hand, ibeam)
    })
}

/// Pure helper testing whether screen point `(x, y)` lies inside half-open client bounds
/// `[left, right) x [top, bottom)`.
pub fn point_in_screen_rect_bounds(
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    x: i32,
    y: i32,
) -> bool {
    right > left && bottom > top && x >= left && x < right && y >= top && y < bottom
}

/// Lock-free, zero-message Win32 kernel check for whether `(x, y)` falls inside `hwnd`'s client
/// area (`GetClientRect` + `ClientToScreen`, `< 0.01ms`, ZERO synchronous `WM_NCHITTEST`).
fn is_point_in_client_area_nonblocking(hwnd: HWND, x: i32, y: i32) -> bool {
    let mut rc = RECT::default();
    if unsafe { GetClientRect(hwnd, &mut rc) }.is_err() {
        return false;
    }
    let mut tl = POINT {
        x: rc.left,
        y: rc.top,
    };
    let mut br = POINT {
        x: rc.right,
        y: rc.bottom,
    };
    unsafe {
        if !ClientToScreen(hwnd, &mut tl).as_bool() || !ClientToScreen(hwnd, &mut br).as_bool() {
            return false;
        }
    }
    point_in_screen_rect_bounds(tl.x, tl.y, br.x, br.y, x, y)
}

/// Zero-latency OS cursor shape check (`GetCursorInfo` vs `IDC_HAND` / `IDC_IBEAM`, `< 0.05ms`)
/// paired with a lock-free `GetClientRect` + `ClientToScreen` client-area check (ZERO
/// cross-process `WM_NCHITTEST` `SendMessageTimeoutW` stalls on the hover hotpath).
/// Enforces R1 on line 1: never probes client area for SolidWorks or `UiaPolicy::Forbidden`.
pub fn query_cursor_interactivity(
    hwnd: HWND,
    target_pid: u32,
    x: i32,
    y: i32,
) -> CursorInteractivitySignal {
    let forbidden = is_uia_forbidden_for_pid(target_pid);
    let (hand_raw, ibeam_raw) = system_interactive_cursors();
    let mut is_hand = false;
    let mut is_ibeam = false;
    unsafe {
        let mut ci = CURSORINFO {
            cbSize: std::mem::size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        if GetCursorInfo(&mut ci).is_ok() && (ci.flags.0 & CURSOR_SHOWING.0) != 0 {
            let cur_raw = ci.hCursor.0 as isize;
            is_hand = hand_raw != 0 && cur_raw == hand_raw;
            is_ibeam = ibeam_raw != 0 && cur_raw == ibeam_raw;
        }
    }

    if forbidden {
        return CursorInteractivitySignal {
            is_hand,
            is_ibeam,
            nchittest_client: false,
        };
    }

    let nchittest_client = if (is_hand || is_ibeam) && !hwnd.0.is_null() {
        is_point_in_client_area_nonblocking(hwnd, x, y)
    } else {
        true
    };

    CursorInteractivitySignal {
        is_hand,
        is_ibeam,
        nchittest_client,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_id_cycle_guard_breaks_on_repeated_id_and_allows_empty() {
        let mut guard = RuntimeIdCycleGuard::new(5);
        assert!(guard.visit(&[42, 100, 1]));
        assert!(guard.visit(&[42, 100, 2]));
        // Repeated non-empty runtime id must immediately break cycle
        assert!(!guard.visit(&[42, 100, 1]));

        // Empty runtime ids do not falsely collide, but still respect max_steps
        let mut empty_guard = RuntimeIdCycleGuard::new(3);
        assert!(empty_guard.visit(&[]));
        assert!(empty_guard.visit(&[]));
        assert!(empty_guard.visit(&[]));
        assert!(!empty_guard.visit(&[]));
        assert_eq!(empty_guard.steps(), 3);
    }

    #[test]
    fn legacy_fallback_fills_empty_name_and_help_text_without_overwriting_uia() {
        // UIA present -> never overwritten by LegacyIAccessible
        let (name, help) = merge_legacy_fallback_strings(
            "保存",
            "Legacy Save",
            "保存当前文档",
            "Legacy description",
        );
        assert_eq!(name, "保存");
        assert_eq!(help, "保存当前文档");

        // UIA empty -> filled cleanly by LegacyIAccessible (Qt/WPS/MFC custom buttons)
        let (name2, help2) =
            merge_legacy_fallback_strings("  ", "导出 PDF", "", "将当前工作表导出为 PDF");
        assert_eq!(name2, "导出 PDF");
        assert_eq!(help2, "将当前工作表导出为 PDF");

        // Avoid echoing identical name into help_text
        let (name3, help3) = merge_legacy_fallback_strings("", "新建", "", "新建");
        assert_eq!(name3, "新建");
        assert!(help3.is_empty());
    }

    #[test]
    fn pattern_flags_map_to_canonical_affordance_names() {
        let flags = CachedPatternFlags {
            invoke: true,
            value: true,
            toggle: true,
            selection_item: true,
            expand_collapse: true,
            scroll: true,
            range_value: true,
            text: true,
            legacy_iaccessible: true,
        };
        assert_eq!(
            extract_patterns_from_flags(&flags),
            vec![
                "Invoke",
                "Value",
                "Toggle",
                "SelectionItem",
                "ExpandCollapse",
                "Scroll",
                "RangeValue",
                "Text",
            ]
        );

        let states = CachedStateValues {
            value_is_readonly: Some(true),
            toggle_state: Some(1),
            selection_item_is_selected: Some(true),
            expand_collapse_state: Some(0),
        };
        assert_eq!(
            format_cached_state_summary(&flags, &states),
            "readonly=true toggle=On selected=true expand=Collapsed"
        );
    }

    #[test]
    fn password_element_always_redacts_value_even_with_legacy_fields() {
        assert_eq!(resolve_safe_value(true, "SuperSecret123"), "[PASSWORD_REDACTED]");
        assert_eq!(resolve_safe_value(false, "STRING(hello)"), "hello");
        assert_eq!(resolve_safe_value(false, "EMPTY"), "");
    }

    #[test]
    fn shortcut_resolution_follows_accelerator_access_legacy_priority() {
        assert_eq!(
            resolve_shortcut_string("Ctrl+S", "Alt+F,S", "Ctrl+Shift+S"),
            "Ctrl+S"
        );
        assert_eq!(resolve_shortcut_string("", "Alt+N", "Ctrl+N"), "Alt+N");
        assert_eq!(resolve_shortcut_string(" ", "", "Ctrl+P"), "Ctrl+P");
        assert_eq!(resolve_shortcut_string("", "", ""), "");
    }

    #[test]
    fn control_type_id_mapping_matches_standard_uia_names() {
        assert_eq!(control_type_id_to_name(CT_BUTTON), "Button");
        assert_eq!(control_type_id_to_name(CT_EDIT), "Edit");
        assert_eq!(control_type_id_to_name(CT_MENU_ITEM), "MenuItem");
        assert_eq!(control_type_id_to_name(CT_TAB_ITEM), "TabItem");
        assert_eq!(control_type_id_to_name(CT_SPLIT_BUTTON), "SplitButton");
        assert_eq!(control_type_id_to_name(CT_WINDOW), "Window");
        assert_eq!(control_type_id_to_name(99999), "Custom");
    }

    #[test]
    fn cached_snapshot_converts_to_uia_element_info_and_affordance() {
        let snap = CachedUiaSnapshot {
            name: String::new(),
            control_type_id: CT_BUTTON,
            control_type: "Button".into(),
            automation_id: "btnExport".into(),
            class_name: "Qt5QWindow".into(),
            help_text: String::new(),
            raw_value: String::new(),
            rect: ScreenRect {
                x: 10,
                y: 20,
                w: 88,
                h: 32,
            },
            process_id: 4321,
            native_window_handle: 0,
            runtime_id: vec![42, 7, 9],
            is_enabled: true,
            is_keyboard_focusable: true,
            is_offscreen: false,
            is_password: false,
            accelerator_key: String::new(),
            access_key: String::new(),
            legacy_name: "导出".into(),
            legacy_description: "导出为 PDF 文档".into(),
            legacy_role: 0x2B,
            legacy_state: 0,
            legacy_default_action: "Press".into(),
            legacy_keyboard_shortcut: "Ctrl+E".into(),
            pattern_flags: CachedPatternFlags {
                invoke: true,
                ..Default::default()
            },
            state_values: CachedStateValues::default(),
        };

        let info = snap.to_uia_element_info(2, vec![], String::new(), false, true);
        assert_eq!(info.name, "导出");
        assert_eq!(info.help_text, "导出为 PDF 文档");
        assert_eq!(info.legacy_default_action, "Press");
        assert_eq!(info.shortcut_key, "Ctrl+E");
        let aff = info.affordance.expect("affordance");
        assert_eq!(aff.patterns, vec!["Invoke"]);
        assert_eq!(aff.default_action, "Press");
        assert_eq!(aff.shortcut, "Ctrl+E");
        let line = aff.format_line(&info.control_type);
        assert!(line.contains("action=\"Press\""));
        assert!(line.contains("shortcut=\"Ctrl+E\""));
    }

    #[test]
    fn budget_timeouts_respect_hover_and_tap_sla() {
        assert_eq!(
            UiaBudget::Hover.transaction_timeout_ms(),
            HOVER_TRANSACTION_TIMEOUT_MS
        );
        assert_eq!(
            UiaBudget::Tap.transaction_timeout_ms(),
            TAP_TRANSACTION_TIMEOUT_MS
        );
        assert!(UiaBudget::Hover.transaction_timeout_ms() < UiaBudget::Tap.transaction_timeout_ms());
    }

    #[test]
    fn fast_uia_outcome_blocks_fallback_on_empty_or_filtered_and_allows_only_unavailable() {
        let hit: FastUiaOutcome<i32> = FastUiaOutcome::Hit(42);
        assert!(!hit.should_fallback_to_legacy());
        assert_eq!(hit.into_option(), Some(42));

        let empty: FastUiaOutcome<i32> = FastUiaOutcome::EmptyOrFiltered;
        assert!(!empty.should_fallback_to_legacy());
        assert_eq!(empty.into_option(), None);

        let unavail: FastUiaOutcome<i32> = FastUiaOutcome::SessionUnavailable;
        assert!(unavail.should_fallback_to_legacy());
        assert_eq!(unavail.into_option(), None);
    }

    #[test]
    fn direct_hit_bypasses_uwp_application_frame_and_top_window_for_drill() {
        assert!(should_bypass_direct_hit_for_drill(false, CT_WINDOW, "ApplicationFrameWindow"));
        assert!(should_bypass_direct_hit_for_drill(false, CT_PANE, "ApplicationFrameWindow"));
        assert!(should_bypass_direct_hit_for_drill(false, CT_WINDOW, "Chrome_WidgetWin_1"));
        assert!(should_bypass_direct_hit_for_drill(true, CT_DOCUMENT, "Chrome_RenderWidgetHostHWND"));
        assert!(!should_bypass_direct_hit_for_drill(false, CT_DOCUMENT, "Chrome_RenderWidgetHostHWND"));
        assert!(!should_bypass_direct_hit_for_drill(false, CT_BUTTON, "Button"));
    }

    #[test]
    fn top_level_window_control_type_gate_skips_leaf_controls() {
        assert!(may_be_top_level_window_control_type(CT_WINDOW));
        assert!(may_be_top_level_window_control_type(CT_PANE));
        assert!(may_be_top_level_window_control_type(CT_CUSTOM));
        assert!(may_be_top_level_window_control_type(CT_GROUP));
        assert!(!may_be_top_level_window_control_type(CT_BUTTON));
        assert!(!may_be_top_level_window_control_type(CT_TAB_ITEM));
        assert!(!may_be_top_level_window_control_type(CT_TEXT));
        assert!(!may_be_top_level_window_control_type(CT_EDIT));
    }

    #[test]
    fn chromium_class_detector_matches_electron_and_browser_hosts() {
        assert!(is_chromium_render_class("Chrome_RenderWidgetHostHWND"));
        assert!(is_chromium_render_class("Chrome_WidgetWin_1"));
        assert!(is_chromium_render_class("CefBrowserWindow"));
        assert!(is_chromium_render_class("WebViewHost"));
        assert!(is_chromium_render_class("  chrome_widgetwin_1  "));
        assert!(!is_chromium_render_class("CabinetWClass"));
        assert!(!is_chromium_render_class("Notepad"));
        assert!(!is_chromium_render_class("AfxFrameOrView140u"));
        assert!(!is_chromium_render_class(""));
    }

    #[test]
    fn hover_budget_disables_descendant_scan_sync_wm_getobject_and_nchittest_stalls() {
        // Hover hotpath MUST disable full-tree TreeScope_Descendants and sync WM_GETOBJECT
        assert!(!UiaBudget::Hover.allow_descendant_popup_scan());
        assert!(!UiaBudget::Hover.allow_sync_chromium_wake());
        assert_eq!(UiaBudget::Hover.wall_budget_ms(), Some(HOVER_WALL_BUDGET_MS));
        const { assert!(HOVER_WALL_BUDGET_MS <= 200) };
        // Synchronous WM_NCHITTEST is completely replaced by 0ms GetClientRect+ClientToScreen
        assert_eq!(NCHITTEST_TIMEOUT_MS, 0);

        // Tap path retains deeper budgeted capabilities
        assert!(UiaBudget::Tap.allow_descendant_popup_scan());
        assert!(UiaBudget::Tap.allow_sync_chromium_wake());
        assert_eq!(UiaBudget::Tap.wall_budget_ms(), None);

        // Lock-free client bounds check handles primary & negative secondary monitor coordinates
        assert!(point_in_screen_rect_bounds(100, 50, 900, 650, 100, 50));
        assert!(point_in_screen_rect_bounds(100, 50, 900, 650, 899, 649));
        assert!(!point_in_screen_rect_bounds(100, 50, 900, 650, 900, 650));
        assert!(!point_in_screen_rect_bounds(100, 50, 900, 650, 100, 20)); // titlebar above client
        assert!(point_in_screen_rect_bounds(-1920, 40, -100, 1080, -500, 200));
        assert!(!point_in_screen_rect_bounds(100, 50, 100, 50, 100, 50)); // empty rect
    }

    #[test]
    fn uia_deadline_watchdog_suppresses_after_consecutive_timeouts_or_2s_stall_and_expires() {
        let mut wd = UiaDeadlineWatchdog::default();
        let t0 = Instant::now();

        // Null HWND pre-gate is safe
        assert!(!is_uia_forbidden_for_hwnd(HWND(std::ptr::null_mut())));

        // 1 stall does not suppress yet
        wd.record_outcome_at("BrokenApp.exe", true, 160, t0);
        assert!(!wd.is_suppressed_at("brokenapp.exe", t0));

        // 2nd consecutive stall triggers 30s suppression
        wd.record_outcome_at("BrokenApp.exe", true, 160, t0 + Duration::from_secs(1));
        assert!(wd.is_suppressed_at("brokenapp.exe", t0 + Duration::from_secs(10)));
        assert!(!wd.is_suppressed_at("brokenapp.exe", t0 + Duration::from_secs(32)));

        // Single >= 2000ms COM wedge immediately triggers 30s suppression
        wd.record_outcome_at("HungApp.exe", true, 2150, t0);
        assert!(wd.is_suppressed_at("hungapp.exe", t0 + Duration::from_secs(5)));
        assert_eq!(wd.state_for("hungapp.exe").unwrap().total_suppressions, 1);

        // Healthy fast hit resets consecutive failure count
        wd.record_outcome_at("SlowThenOk.exe", true, 160, t0);
        wd.record_outcome_at("SlowThenOk.exe", false, 18, t0 + Duration::from_millis(50));
        assert_eq!(wd.state_for("SlowThenOk.exe").unwrap().consecutive_timeouts, 0);
        assert!(!wd.is_suppressed_at("SlowThenOk.exe", t0 + Duration::from_millis(60)));
    }
}
