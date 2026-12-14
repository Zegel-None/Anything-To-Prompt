use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
    KEYBD_EVENT_FLAGS, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, MOUSEEVENTF_HWHEEL,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP,
    MOUSEEVENTF_WHEEL, MOUSEINPUT, MOUSE_EVENT_FLAGS, VIRTUAL_KEY, VK_CONTROL, VK_LCONTROL,
    VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::Input::{
    GetRawInputData, RegisterRawInputDevices, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER,
    RIDEV_INPUTSINK, RID_INPUT, RIM_TYPEKEYBOARD,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetClassNameW, GetCursorPos, GetForegroundWindow, GetMessageW, PostThreadMessageW,
    RegisterClassW, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, HHOOK, HWND_MESSAGE,
    MSG, MSLLHOOKSTRUCT, WH_MOUSE_LL, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_INPUT,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_RBUTTONUP, WNDCLASSW,
};

pub const DUMMY_EXTRA_INFO: usize = 0xD5B0_00E8;
const WM_APP_REINSTALL_HOOKS: u32 = WM_APP + 1;
const RI_KEY_BREAK_FLAG: u16 = 0x0001;
const CHORD_GRACE_MS: u64 = 80;
const PRUNE_MIN_AGE_MS: u64 = 120;
const CTRL_MASK_LEFT: u8 = 0x01;
const CTRL_MASK_RIGHT: u8 = 0x02;
const WHEEL_CTRL_RESTORE_MS: u64 = 220;
const CLICK_CTRL_RESTORE_MS: u64 = 180;
const SYNTHETIC_CTRL_UP_WINDOW_MS: u64 = 45;

const VK_CONTROL_U32: u32 = 0x11;
const VK_LCONTROL_U32: u32 = 0xA2;
const VK_RCONTROL_U32: u32 = 0xA3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CtrlEvent {
    /// Clean single-tap Ctrl while Bar is active & unpinned -> close Bar immediately.
    SingleTapClose,
    /// Clean double-tap Ctrl from ANY state (Hidden, Lip, Covered, or Pinned) -> wake & focus Bar.
    DoubleTapOpen,
    /// Selection mode entered ONLY via double-Ctrl-and-hold ("双击Ctrl不撒手") from any state.
    HoldStart,
    /// Selection mode exited on Ctrl release or cancellation by another key.
    HoldEnd { cancelled_by_other_key: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CtrlPhase {
    Idle,
    FirstDown {
        down_at: u64,
        tainted: bool,
        pen_open: bool,
    },
    WaitingSecond {
        first_up_at: u64,
        pending_single_close: bool,
    },
    SecondDown {
        down_at: u64,
        tainted: bool,
        pen_open: bool,
    },
}

/// Pure, deterministic unified Ctrl detector (zero Alt key usage):
/// - Single Ctrl hold -> ALWAYS ignored in every state (never enters selection mode on single-Ctrl hold!).
/// - Clean single Ctrl tap (`< max_first_tap_ms`, no other key):
///   - Always arms `WaitingSecond` so a follow-up second tap/hold within `double_tap_ms` is NEVER lost!
///   - If `can_single_tap_close` (`bar_summoned && !bar_pinned`), also emits `SingleTapClose` immediately.
/// - Quick double-tap Ctrl -> ALWAYS emits `DoubleTapOpen` (wakes & brings Bar to foreground even if covered or pinned).
/// - Double-tap Ctrl & hold ("双击Ctrl不撒手") -> `HoldStart` (enters selection mode; release exits via `HoldEnd`).
/// - Any chord (`Ctrl+C/V/A/Z/Backspace`, `Ctrl+Click`, `Ctrl+Alt` Chatterfly) taints Ctrl and passes through untouched.
#[derive(Debug, Clone)]
pub struct DoubleCtrlDetector {
    pub max_first_tap_ms: u64,
    pub double_tap_ms: u64,
    pub hold_ms: u64,
    pub post_open_close_guard_ms: u64,
    phase: CtrlPhase,
    /// Map of non-Ctrl virtual-key -> timestamp when pressed (ms).
    held_non_ctrl_keys: HashMap<u32, u64>,
    /// Most recent timestamp (ms) of any non-Ctrl key down or up event.
    last_non_ctrl_event_ms: Option<u64>,
    /// Timestamp (ms) of the most recent `DoubleTapOpen`, suppressing bounce/3rd-tap `SingleTapClose`.
    last_double_open_ms: Option<u64>,
}

impl DoubleCtrlDetector {
    pub fn new(double_tap_ms: u64, hold_ms: u64) -> Self {
        Self {
            max_first_tap_ms: 300,
            double_tap_ms: double_tap_ms.clamp(150, 1000),
            hold_ms: hold_ms.clamp(150, 600),
            post_open_close_guard_ms: 350,
            phase: CtrlPhase::Idle,
            held_non_ctrl_keys: HashMap::new(),
            last_non_ctrl_event_ms: None,
            last_double_open_ms: None,
        }
    }

    pub fn is_ctrl_vk(vk: u32) -> bool {
        matches!(vk, VK_CONTROL_U32 | VK_LCONTROL_U32 | VK_RCONTROL_U32)
    }

    fn had_recent_non_ctrl_event(&self, now_ms: u64) -> bool {
        self.last_non_ctrl_event_ms
            .map(|t| now_ms.saturating_sub(t) <= CHORD_GRACE_MS)
            .unwrap_or(false)
    }

    /// Prunes any stale non-Ctrl keys whose KeyUp may have been dropped by UAC/desktop switch.
    /// Never prunes keys pressed within the last `PRUNE_MIN_AGE_MS` so simultaneous chords
    /// (e.g. Chatterfly `Ctrl+Alt`) are never wiped before `GetAsyncKeyState` catches up.
    pub fn prune_released_keys<F>(&mut self, now_ms: u64, is_down: F)
    where
        F: Fn(u32) -> bool,
    {
        self.held_non_ctrl_keys
            .retain(|&vk, &mut down_at| now_ms.saturating_sub(down_at) < PRUNE_MIN_AGE_MS || is_down(vk));
    }

    pub fn on_key_down(
        &mut self,
        vk: u32,
        now_ms: u64,
        os_other_modifier_held: bool,
    ) -> Option<CtrlEvent> {
        if Self::is_ctrl_vk(vk) {
            let clean = self.held_non_ctrl_keys.is_empty()
                && !os_other_modifier_held
                && !self.had_recent_non_ctrl_event(now_ms);
            match self.phase {
                CtrlPhase::Idle => {
                    self.phase = CtrlPhase::FirstDown {
                        down_at: now_ms,
                        tainted: !clean,
                        pen_open: false,
                    };
                }
                CtrlPhase::FirstDown { .. } | CtrlPhase::SecondDown { .. } => {
                    // Ignore Windows auto-repeat WM_KEYDOWN while Ctrl is held down
                }
                CtrlPhase::WaitingSecond { first_up_at, .. } => {
                    if clean && now_ms.saturating_sub(first_up_at) <= self.double_tap_ms {
                        self.phase = CtrlPhase::SecondDown {
                            down_at: now_ms,
                            tainted: false,
                            pen_open: false,
                        };
                    } else {
                        self.phase = CtrlPhase::FirstDown {
                            down_at: now_ms,
                            tainted: !clean,
                            pen_open: false,
                        };
                    }
                }
            }
            None
        } else {
            self.held_non_ctrl_keys.insert(vk, now_ms);
            self.last_non_ctrl_event_ms = Some(now_ms);
            match &mut self.phase {
                CtrlPhase::Idle => None,
                CtrlPhase::WaitingSecond { .. } => {
                    self.phase = CtrlPhase::Idle;
                    None
                }
                CtrlPhase::FirstDown {
                    tainted, pen_open, ..
                }
                | CtrlPhase::SecondDown {
                    tainted, pen_open, ..
                } => {
                    *tainted = true;
                    if *pen_open {
                        *pen_open = false;
                        Some(CtrlEvent::HoldEnd {
                            cancelled_by_other_key: true,
                        })
                    } else {
                        None
                    }
                }
            }
        }
    }

    pub fn on_key_up(
        &mut self,
        vk: u32,
        now_ms: u64,
        can_single_tap_close: bool,
    ) -> Option<CtrlEvent> {
        if Self::is_ctrl_vk(vk) {
            let chord_contaminated =
                !self.held_non_ctrl_keys.is_empty() || self.had_recent_non_ctrl_event(now_ms);
            let prev = std::mem::replace(&mut self.phase, CtrlPhase::Idle);
            match prev {
                CtrlPhase::FirstDown {
                    down_at,
                    tainted,
                    pen_open,
                } => {
                    if pen_open {
                        // Exiting selection mode on Ctrl release: stay in Summon (do NOT close!)
                        Some(CtrlEvent::HoldEnd {
                            cancelled_by_other_key: false,
                        })
                    } else if !(tainted || chord_contaminated) {
                        let dur = now_ms.saturating_sub(down_at);
                        if dur < self.max_first_tap_ms {
                            let within_open_guard = self
                                .last_double_open_ms
                                .map(|t| now_ms.saturating_sub(t) < self.post_open_close_guard_ms)
                                .unwrap_or(false);
                            // ALWAYS arm WaitingSecond without immediately closing the bar (#6a/#13b):
                            // if the user is performing Double-Ctrl+Hold while the bar is already open,
                            // the 2nd Ctrl press cancels `pending_single_close` with zero bar flicker;
                            // if no 2nd Ctrl arrives within `min(double_tap_ms, 260)ms`, `poll_hold`
                            // fires `SingleTapClose` cleanly!
                            self.phase = CtrlPhase::WaitingSecond {
                                first_up_at: now_ms,
                                pending_single_close: can_single_tap_close && !within_open_guard,
                            };
                            None
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                }
                CtrlPhase::SecondDown {
                    down_at,
                    tainted,
                    pen_open,
                } => {
                    if pen_open {
                        Some(CtrlEvent::HoldEnd {
                            cancelled_by_other_key: false,
                        })
                    } else if !(tainted || chord_contaminated)
                        && now_ms.saturating_sub(down_at) < 500
                    {
                        // Clean double-tap Ctrl ALWAYS wakes & brings Bar to foreground!
                        self.last_double_open_ms = Some(now_ms);
                        Some(CtrlEvent::DoubleTapOpen)
                    } else {
                        None
                    }
                }
                CtrlPhase::Idle | CtrlPhase::WaitingSecond { .. } => None,
            }
        } else {
            self.held_non_ctrl_keys.remove(&vk);
            self.last_non_ctrl_event_ms = Some(now_ms);
            match &mut self.phase {
                CtrlPhase::FirstDown { tainted, .. } | CtrlPhase::SecondDown { tainted, .. } => {
                    *tainted = true;
                }
                CtrlPhase::WaitingSecond { .. } => {
                    self.phase = CtrlPhase::Idle;
                }
                CtrlPhase::Idle => {}
            }
            None
        }
    }

    pub fn poll_hold(
        &mut self,
        now_ms: u64,
        _bar_summoned: bool,
        os_other_modifier_held: bool,
    ) -> Option<CtrlEvent> {
        let chord_active = os_other_modifier_held
            || !self.held_non_ctrl_keys.is_empty()
            || self.had_recent_non_ctrl_event(now_ms);
        match &mut self.phase {
            CtrlPhase::FirstDown {
                tainted,
                pen_open,
                ..
            } => {
                if chord_active {
                    *tainted = true;
                    if *pen_open {
                        *pen_open = false;
                        return Some(CtrlEvent::HoldEnd {
                            cancelled_by_other_key: true,
                        });
                    }
                }
                // Single-Ctrl hold NEVER enters Selection Mode! Only SecondDown (Double-Ctrl-Hold) does.
                None
            }
            CtrlPhase::SecondDown {
                down_at,
                tainted,
                pen_open,
            } => {
                if chord_active {
                    *tainted = true;
                    if *pen_open {
                        *pen_open = false;
                        return Some(CtrlEvent::HoldEnd {
                            cancelled_by_other_key: true,
                        });
                    }
                    return None;
                }
                if !*tainted && !*pen_open && now_ms.saturating_sub(*down_at) >= self.hold_ms {
                    *pen_open = true;
                    return Some(CtrlEvent::HoldStart);
                }
                None
            }
            CtrlPhase::WaitingSecond {
                first_up_at,
                pending_single_close,
            } => {
                let elapsed = now_ms.saturating_sub(*first_up_at);
                let single_close_delay = self.double_tap_ms.min(260);
                if *pending_single_close && elapsed > single_close_delay {
                    *pending_single_close = false;
                    if elapsed > self.double_tap_ms {
                        self.phase = CtrlPhase::Idle;
                    }
                    return Some(CtrlEvent::SingleTapClose);
                }
                if elapsed > self.double_tap_ms {
                    self.phase = CtrlPhase::Idle;
                }
                None
            }
            CtrlPhase::Idle => None,
        }
    }

    /// Forces pen session open immediately when user clicks outside Bar while cleanly holding
    /// the second Ctrl of a Double-Ctrl-Hold ("双击Ctrl不撒手"). Single-Ctrl never opens pen.
    pub fn force_open_on_click(&mut self, _bar_summoned: bool) -> bool {
        match &mut self.phase {
            CtrlPhase::SecondDown {
                tainted, pen_open, ..
            } if !*tainted && !*pen_open => {
                *pen_open = true;
                true
            }
            _ => false,
        }
    }

    /// Non-pen mouse button click taints single-Ctrl holds (e.g. Ctrl+Click link) and breaks pending double-tap.
    pub fn on_non_pen_mouse_button(&mut self) {
        match &mut self.phase {
            CtrlPhase::FirstDown {
                tainted, pen_open, ..
            }
            | CtrlPhase::SecondDown {
                tainted, pen_open, ..
            } => {
                if !*pen_open {
                    *tainted = true;
                }
            }
            CtrlPhase::WaitingSecond { .. } => {
                self.phase = CtrlPhase::Idle;
            }
            CtrlPhase::Idle => {}
        }
    }

    pub fn is_pen_open(&self) -> bool {
        matches!(
            self.phase,
            CtrlPhase::FirstDown { pen_open: true, .. }
                | CtrlPhase::SecondDown { pen_open: true, .. }
        )
    }

    pub fn is_ctrl_held(&self) -> bool {
        matches!(
            self.phase,
            CtrlPhase::FirstDown { .. } | CtrlPhase::SecondDown { .. }
        )
    }

    pub fn is_second_down_clean(&self) -> bool {
        matches!(self.phase, CtrlPhase::SecondDown { tainted: false, .. })
    }

    pub fn held_info(&self, now_ms: u64) -> (u64, bool) {
        match self.phase {
            CtrlPhase::FirstDown {
                down_at, tainted, ..
            }
            | CtrlPhase::SecondDown {
                down_at, tainted, ..
            } => (now_ms.saturating_sub(down_at), tainted),
            _ => (0, false),
        }
    }

    pub fn phase_tag(&self) -> &'static str {
        match self.phase {
            CtrlPhase::Idle => "Idle",
            CtrlPhase::FirstDown {
                tainted: true,
                pen_open: false,
                ..
            } => "FirstDown(tainted)",
            CtrlPhase::FirstDown { pen_open: true, .. } => "FirstDown(pen)",
            CtrlPhase::FirstDown { .. } => "FirstDown",
            CtrlPhase::WaitingSecond { .. } => "WaitingSecond",
            CtrlPhase::SecondDown {
                tainted: true,
                pen_open: false,
                ..
            } => "SecondDown(tainted)",
            CtrlPhase::SecondDown { pen_open: true, .. } => "SecondDown(pen)",
            CtrlPhase::SecondDown { .. } => "SecondDown",
        }
    }

    /// Safety net: if OS reports Ctrl is no longer physically pressed (e.g. KeyUp dropped by UAC/other hook),
    /// immediately exit selection mode and reset phase to Idle.
    pub fn force_release_ctrl(&mut self) -> Option<CtrlEvent> {
        let was_pen = self.is_pen_open();
        self.phase = CtrlPhase::Idle;
        if was_pen {
            Some(CtrlEvent::HoldEnd {
                cancelled_by_other_key: false,
            })
        } else {
            None
        }
    }
}

fn is_vk_down_os(vk: u32) -> bool {
    unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 }
}

fn is_ctrl_down_os() -> bool {
    let vks = [
        VK_CONTROL.0 as u32,
        VK_LCONTROL.0 as u32,
        VK_RCONTROL.0 as u32,
    ];
    vks.iter().any(|&vk| is_vk_down_os(vk))
}

fn is_any_non_ctrl_modifier_down_os() -> bool {
    let vks = [
        VK_MENU.0 as u32,
        VK_LMENU.0 as u32,
        VK_RMENU.0 as u32,
        VK_SHIFT.0 as u32,
        VK_LSHIFT.0 as u32,
        VK_RSHIFT.0 as u32,
        VK_LWIN.0 as u32,
        VK_RWIN.0 as u32,
    ];
    vks.iter().any(|&vk| is_vk_down_os(vk))
}

fn is_ignored_pseudo_vk(vk: u32) -> bool {
    matches!(vk, 0x00 | 0xE5 | 0xE7 | 0xE8 | 0xFF)
}

/// Checks OS physical state of common chord keys (modifiers, A-Z, 0-9, F1-F12,
/// editing/navigation keys, OEM punctuation like Ctrl+.) so Ctrl+C/V/A/Z/Alt/Space/.
/// never falsely fires Close or Pen even if WH_KEYBOARD_LL misses a key event.
fn is_any_chord_key_down_os() -> bool {
    if is_any_non_ctrl_modifier_down_os() {
        return true;
    }
    for vk in 0x41u32..=0x5Au32 {
        if is_vk_down_os(vk) {
            return true;
        }
    }
    for vk in 0x30u32..=0x39u32 {
        if is_vk_down_os(vk) {
            return true;
        }
    }
    for vk in 0x70u32..=0x7Bu32 {
        // F1-F12
        if is_vk_down_os(vk) {
            return true;
        }
    }
    for vk in 0x21u32..=0x28u32 {
        // PageUp/Down, End, Home, Left/Up/Right/Down
        if is_vk_down_os(vk) {
            return true;
        }
    }
    for vk in 0xBAu32..=0xC0u32 {
        // OEM punctuation (;, =, ,, -, ., /, `) — protects Ctrl+. IME punctuation toggle
        if is_vk_down_os(vk) {
            return true;
        }
    }
    for vk in 0xDBu32..=0xDFu32 {
        // OEM brackets / backslash / quotes
        if is_vk_down_os(vk) {
            return true;
        }
    }
    const EXTRA: &[u32] = &[0x08, 0x09, 0x0D, 0x1B, 0x20, 0x2D, 0x2E]; // Backspace, Tab, Enter, Esc, Space, Insert, Delete
    EXTRA.iter().any(|&vk| is_vk_down_os(vk))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PenButton {
    /// Left button in selection mode: tap picks single element; drag draws BLUE freehand lasso.
    Left,
    /// Right button in selection mode: drag draws RED doodle screenshot capsule.
    Right,
}

static SUPPRESS_SYNTHETIC_ESC: AtomicBool = AtomicBool::new(false);

/// Temporarily masks synthetic `VK_ESCAPE` injected by our own menu-dismiss helper so Raw Input
/// never mistakes it for a user cancel and prematurely aborts Selection Mode.
pub fn set_suppress_synthetic_esc(suppress: bool) {
    SUPPRESS_SYNTHETIC_ESC.store(suppress, Ordering::Release);
}

const SWALLOW_NONE: u8 = 0;
const SWALLOW_LEFT: u8 = 1;
const SWALLOW_RIGHT: u8 = 2;
const SWALLOW_MIDDLE: u8 = 3;

/// Pure helper resolving effective Ctrl state while a Ctrl-stripped mouse proxy (MMB / Wheel / RMB short-click)
/// temporarily holds OS Ctrl UP via synthetic `SendInput`. Real hardware Ctrl release observed by
/// Raw Input (`hDevice != NULL`) immediately breaks the latch so Pick Mode exits cleanly.
pub fn resolve_effective_ctrl_down(
    os_ctrl_down: bool,
    proxy_ctrl_suppressed: bool,
    physical_ctrl_released_in_proxy: bool,
) -> bool {
    if proxy_ctrl_suppressed {
        !physical_ctrl_released_in_proxy
    } else {
        os_ctrl_down
    }
}

pub fn resolve_ctrl_mask_for_suppression(lctrl: bool, rctrl: bool, generic_ctrl: bool) -> u8 {
    let mut mask = 0u8;
    if lctrl {
        mask |= CTRL_MASK_LEFT;
    }
    if rctrl {
        mask |= CTRL_MASK_RIGHT;
    }
    // Virtual / remote-desktop keyboards (e.g. GameViewer / RDP) may report generic VK_CONTROL
    // without setting the left/right side bit; release LCONTROL so OS MK_CONTROL clears cleanly.
    if mask == 0 && generic_ctrl {
        mask |= CTRL_MASK_LEFT;
    }
    mask
}

/// Decides whether `WM_MOUSEWHEEL` / `WM_MOUSEHWHEEL` should be intercepted and re-injected
/// without `Ctrl` so scrolling inside Selection Mode never triggers browser/document zoom,
/// while preserving native single-`Ctrl + Wheel` zoom outside Selection Mode.
pub fn should_intercept_wheel_in_pick_mode(
    pen_on: bool,
    os_ctrl: bool,
    fast_second_hold: bool,
) -> bool {
    os_ctrl && (pen_on || fast_second_hold)
}

fn current_ctrl_mask_os() -> u8 {
    resolve_ctrl_mask_for_suppression(
        is_vk_down_os(VK_LCONTROL.0 as u32),
        is_vk_down_os(VK_RCONTROL.0 as u32),
        is_vk_down_os(VK_CONTROL.0 as u32),
    )
}

#[derive(Default)]
pub(crate) struct SyntheticCtrlUpTracker {
    pending_count: AtomicU32,
    expires_at_ms: AtomicU64,
}

impl SyntheticCtrlUpTracker {
    pub(crate) fn record(&self, count: u32, now_ms: u64) {
        if count == 0 {
            return;
        }
        self.expires_at_ms
            .store(now_ms.saturating_add(SYNTHETIC_CTRL_UP_WINDOW_MS), Ordering::Release);
        self.pending_count.fetch_add(count, Ordering::AcqRel);
    }

    /// Returns `true` if a synthetic (`hDevice == 0`) Ctrl KEYUP in Raw Input matches one we
    /// ourselves just injected; returns `false` for genuine remote-desktop Ctrl releases.
    pub(crate) fn consume_if_expected(&self, now_ms: u64) -> bool {
        let exp = self.expires_at_ms.load(Ordering::Acquire);
        if now_ms > exp {
            self.pending_count.store(0, Ordering::Release);
            return false;
        }
        loop {
            let cur = self.pending_count.load(Ordering::Acquire);
            if cur == 0 {
                return false;
            }
            if self
                .pending_count
                .compare_exchange_weak(cur, cur - 1, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                return true;
            }
        }
    }
}

fn make_ctrl_key_input(vk: VIRTUAL_KEY, key_up: bool) -> INPUT {
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if vk == VK_RCONTROL {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if key_up {
        flags |= KEYEVENTF_KEYUP;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0x1D,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: DUMMY_EXTRA_INFO,
            },
        },
    }
}

fn push_ctrl_mask_inputs(buf: &mut Vec<INPUT>, mask: u8, key_up: bool) {
    if (mask & CTRL_MASK_LEFT) != 0 {
        buf.push(make_ctrl_key_input(VK_LCONTROL, key_up));
    }
    if (mask & CTRL_MASK_RIGHT) != 0 {
        buf.push(make_ctrl_key_input(VK_RCONTROL, key_up));
    }
}

fn make_mouse_input(flags: MOUSE_EVENT_FLAGS, mouse_data: u32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: mouse_data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: DUMMY_EXTRA_INFO,
            },
        },
    }
}

fn send_inputs_slice(inputs: &[INPUT]) {
    if inputs.is_empty() {
        return;
    }
    unsafe {
        let _ = SendInput(inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

#[derive(Debug, Clone)]
pub enum HookEvent {
    SingleCtrlClose,
    DoubleCtrlOpen { foreground_hwnd: isize },
    OutsideClick { x: i32, y: i32 },
    PenStart { cursor_x: i32, cursor_y: i32 },
    PenHover { x: i32, y: i32 },
    PenMouseDown { x: i32, y: i32, button: PenButton },
    PenDrag { points: Vec<(i32, i32)>, button: PenButton },
    PenTap { x: i32, y: i32 },
    PenStroke { points: Vec<(i32, i32)>, button: PenButton },
    PenEnd { picked_any: bool, cancelled_by_other_key: bool },
    PenWheelScroll,
    ScanAbort,
}

fn monotonic_now_ms() -> u64 {
    static MONO_EPOCH: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    MONO_EPOCH.get_or_init(Instant::now).elapsed().as_millis() as u64
}

pub struct HookSharedConfig {
    pub bar_visible: AtomicBool,
    pub bar_pinned: AtomicBool,
    pub vis_tier: AtomicU8,
    pub accept_injected: AtomicBool,
    pub double_tap_ms: AtomicU64,
    pub ctrl_hold_ms: AtomicU64,
    pub bar_hwnd_raw: AtomicU64,
    pub hosted_hwnd_raw: AtomicU64,
    last_open_mono_ms: AtomicU64,
    frontend_vis_seq: AtomicU64,
    pen_overlay_active: AtomicBool,
    native_modal_depth: AtomicUsize,
    last_cursor_x: AtomicI32,
    last_cursor_y: AtomicI32,
}

impl HookSharedConfig {
    pub fn new(accept_injected: bool, double_tap_ms: u64, ctrl_hold_ms: u64) -> Arc<Self> {
        Arc::new(Self {
            bar_visible: AtomicBool::new(false),
            bar_pinned: AtomicBool::new(false),
            vis_tier: AtomicU8::new(0),
            accept_injected: AtomicBool::new(accept_injected),
            double_tap_ms: AtomicU64::new(double_tap_ms),
            ctrl_hold_ms: AtomicU64::new(ctrl_hold_ms),
            bar_hwnd_raw: AtomicU64::new(0),
            hosted_hwnd_raw: AtomicU64::new(0),
            last_open_mono_ms: AtomicU64::new(0),
            frontend_vis_seq: AtomicU64::new(0),
            pen_overlay_active: AtomicBool::new(false),
            native_modal_depth: AtomicUsize::new(0),
            last_cursor_x: AtomicI32::new(0),
            last_cursor_y: AtomicI32::new(0),
        })
    }

    pub fn begin_native_modal(&self) {
        self.native_modal_depth.fetch_add(1, Ordering::AcqRel);
    }

    pub fn end_native_modal(&self) {
        let _ = self
            .native_modal_depth
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |cur| {
                Some(cur.saturating_sub(1))
            });
    }

    pub fn is_native_modal_active(&self) -> bool {
        self.native_modal_depth.load(Ordering::Acquire) > 0
    }

    pub fn set_bar_hwnd(&self, hwnd: HWND) {
        self.bar_hwnd_raw
            .store(hwnd.0 as usize as u64, Ordering::Relaxed);
    }

    pub fn set_hosted_hwnd(&self, hwnd: Option<HWND>) {
        let raw = hwnd.map(|h| h.0 as usize as u64).unwrap_or(0);
        self.hosted_hwnd_raw.store(raw, Ordering::Relaxed);
    }

    pub fn set_visibility_tier(&self, tier: u8) {
        let visible = tier > 0;
        self.vis_tier.store(tier, Ordering::Release);
        self.bar_visible.store(visible, Ordering::Release);
        if !visible {
            self.pen_overlay_active.store(false, Ordering::Release);
        }
    }

    /// Hides the floating bar during Selection Mode (Mode A: `hide_bar_during_pick == true`)
    /// WITHOUT clearing `pen_overlay_active`, so mouse clicks continue to be swallowed for picking (#13b).
    pub fn set_bar_hidden_for_pick(&self) {
        self.vis_tier.store(0, Ordering::Release);
        self.bar_visible.store(false, Ordering::Release);
    }

    /// Marks the bar as freshly opened/summoned and starts the millisecond race guard window.
    pub fn mark_bar_opened(&self) {
        self.last_open_mono_ms
            .store(monotonic_now_ms().max(1), Ordering::Release);
        self.set_visibility_tier(2);
    }

    pub fn is_within_open_guard(&self, guard_ms: u64) -> bool {
        let opened = self.last_open_mono_ms.load(Ordering::Acquire);
        opened != 0 && monotonic_now_ms().saturating_sub(opened) < guard_ms
    }

    /// Rejects stale out-of-order async IPC `bar_set_visibility_state` updates from the frontend.
    pub fn accept_frontend_vis_seq(&self, seq: Option<u64>) -> bool {
        let Some(s) = seq.filter(|&v| v > 0) else {
            return true;
        };
        let mut prev = self.frontend_vis_seq.load(Ordering::Acquire);
        loop {
            if s < prev {
                return false;
            }
            match self.frontend_vis_seq.compare_exchange_weak(
                prev,
                s,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return true,
                Err(actual) => prev = actual,
            }
        }
    }

    fn verify_hwnd_actually_visible(&self) -> bool {
        let raw = self.bar_hwnd_raw.load(Ordering::Relaxed);
        if raw == 0 {
            return true;
        }
        let hwnd = HWND(raw as usize as *mut std::ffi::c_void);
        let os_vis =
            unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(hwnd).as_bool() };
        if !os_vis {
            // Self-heal stale cached visibility if the OS window itself is hidden.
            self.set_visibility_tier(0);
        }
        os_vis
    }

    pub fn is_bar_visible_effective(&self) -> bool {
        self.bar_visible.load(Ordering::Acquire) && self.verify_hwnd_actually_visible()
    }

    pub fn set_bar_pinned(&self, pinned: bool) {
        self.bar_pinned.store(pinned, Ordering::Release);
    }

    pub fn is_bar_pinned(&self) -> bool {
        self.bar_pinned.load(Ordering::Acquire)
    }

    pub fn is_bar_summoned(&self) -> bool {
        self.vis_tier.load(Ordering::Acquire) == 2 && self.verify_hwnd_actually_visible()
    }

    pub fn last_cursor_pos(&self) -> (i32, i32) {
        (
            self.last_cursor_x.load(Ordering::Relaxed),
            self.last_cursor_y.load(Ordering::Relaxed),
        )
    }
}

#[derive(Debug)]
enum RawSignal {
    KeyDown {
        vk: u32,
        now_ms: u64,
    },
    KeyUp {
        vk: u32,
        now_ms: u64,
    },
    MouseDown {
        x: i32,
        y: i32,
        now_ms: u64,
        swallowed: bool,
        button: PenButton,
    },
    OutsideClick {
        x: i32,
        y: i32,
    },
    MouseMove {
        x: i32,
        y: i32,
    },
    MouseUp {
        x: i32,
        y: i32,
        now_ms: u64,
        swallowed: bool,
        button: PenButton,
    },
    /// Middle button down in Pick Mode -> Ctrl-stripped pure left-mouse down proxy.
    ProxyLeftDown,
    /// Middle button up in Pick Mode -> pure left-mouse up + deferred Ctrl restore + Scout refresh.
    ProxyLeftUp {
        x: i32,
        y: i32,
        now_ms: u64,
    },
    /// Wheel scroll in Pick Mode -> Ctrl-stripped vertical/horizontal scroll (no page zoom!).
    ProxyWheel {
        delta: i32,
        horizontal: bool,
        now_ms: u64,
    },
}

struct GlobalHookBridge {
    shared: Arc<HookSharedConfig>,
    raw_tx: mpsc::Sender<RawSignal>,
    epoch: Instant,
    swallowing_button: AtomicU8,
    ctrl_down_fast: AtomicBool,
    first_ctrl_tainted: AtomicBool,
    second_ctrl_fast: AtomicBool,
    proxy_ctrl_suppressed: AtomicBool,
    physical_ctrl_released_in_proxy: AtomicBool,
    synthetic_ctrl_ups: SyntheticCtrlUpTracker,
    last_move_sent_ms: AtomicU64,
    hook_thread_id: AtomicU32,
    mouse_hook_events: AtomicU64,
    kb_hook_events: AtomicU64,
}

impl GlobalHookBridge {
    fn is_ctrl_down_effective(&self) -> bool {
        resolve_effective_ctrl_down(
            is_ctrl_down_os(),
            self.proxy_ctrl_suppressed.load(Ordering::Acquire),
            self.physical_ctrl_released_in_proxy.load(Ordering::Acquire),
        )
    }
}

static HOOK_BRIDGE: std::sync::OnceLock<GlobalHookBridge> = std::sync::OnceLock::new();

fn is_pt_inside_hwnd_rect(pt: POINT, hwnd_raw: u64) -> bool {
    if hwnd_raw == 0 {
        return false;
    }
    let hwnd = HWND(hwnd_raw as usize as *mut std::ffi::c_void);
    let mut rc = windows::Win32::Foundation::RECT::default();
    unsafe {
        if windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(hwnd).as_bool()
            && windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut rc).is_ok()
        {
            return pt.x >= rc.left && pt.x <= rc.right && pt.y >= rc.top && pt.y <= rc.bottom;
        }
    }
    false
}

fn is_pt_inside_bar_or_hosted(pt: POINT, bar_raw: u64, hosted_raw: u64) -> bool {
    let on_bar = if bar_raw != 0 && crate::window::is_full_stage_bar_active() {
        crate::window::is_point_in_stage_hit_rects(
            HWND(bar_raw as usize as *mut std::ffi::c_void),
            pt,
        )
    } else {
        is_pt_inside_hwnd_rect(pt, bar_raw)
    };
    on_bar || is_pt_inside_hwnd_rect(pt, hosted_raw)
}

/// Returns true if the current foreground window is a Win32 native modal dialog (`#32770`),
/// such as `IFileOpenDialog` opened by "添加工作区" or file attachment pickers (#9).
pub fn is_foreground_native_file_dialog() -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return false;
        }
        let mut buf = [0u16; 64];
        let len = GetClassNameW(fg, &mut buf);
        if len <= 0 {
            return false;
        }
        let cls = String::from_utf16_lossy(&buf[..len as usize]);
        cls == "#32770"
    }
}

fn should_emit_outside_click(shared: &HookSharedConfig, bar_vis: bool, on_bar: bool) -> bool {
    if !bar_vis || on_bar {
        return false;
    }
    if shared.is_native_modal_active() || is_foreground_native_file_dialog() {
        return false;
    }
    if shared.is_within_open_guard(350) {
        return false;
    }
    if crate::window::is_full_stage_bar_active() && !crate::window::has_stage_hit_rects() {
        return false;
    }
    true
}

/// Passive read-only Raw Input keyboard window procedure (`RIDEV_INPUTSINK`).
/// Receives hardware HID keyboard events with ZERO `WH_KEYBOARD_LL` hook installed —
/// mathematically impossible to block, delay, reorder, or conflict with Chatterfly (`Ctrl+Alt`),
/// PowerToys, AutoHotkey, LogiVoice, IMEs, or games — while still observing physical `Alt`
/// even if a third-party `WH_KEYBOARD_LL` hook swallows it!
unsafe extern "system" fn raw_input_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_INPUT {
        if let Some(bridge) = HOOK_BRIDGE.get() {
            let mut raw = RAWINPUT::default();
            let mut size = std::mem::size_of::<RAWINPUT>() as u32;
            let hdr_size = std::mem::size_of::<RAWINPUTHEADER>() as u32;
            let written = GetRawInputData(
                HRAWINPUT(lparam.0 as *mut std::ffi::c_void),
                RID_INPUT,
                Some(&mut raw as *mut RAWINPUT as *mut std::ffi::c_void),
                &mut size,
                hdr_size,
            );
            if written != u32::MAX && raw.header.dwType == RIM_TYPEKEYBOARD.0 {
                bridge.kb_hook_events.fetch_add(1, Ordering::Relaxed);
                let kb = raw.data.keyboard;
                let vk = kb.VKey as u32;
                let is_up = (kb.Flags & RI_KEY_BREAK_FLAG) != 0;
                // Ctrl down/up transitions are driven by 8ms OS physical state polling (GetAsyncKeyState).
                // Here we only passively observe physical non-Ctrl keys so fast chords (Ctrl+Alt, Ctrl+C/V/A)
                // taint Ctrl immediately without ever touching the OS keyboard hook chain.
                if vk == 0x1B && SUPPRESS_SYNTHETIC_ESC.load(Ordering::Acquire) {
                    return LRESULT(0);
                }
                if DoubleCtrlDetector::is_ctrl_vk(vk) {
                    if is_up && bridge.proxy_ctrl_suppressed.load(Ordering::Acquire) {
                        let now_ms = bridge.epoch.elapsed().as_millis() as u64;
                        let is_own_synthetic = raw.header.hDevice.is_invalid()
                            && bridge.synthetic_ctrl_ups.consume_if_expected(now_ms);
                        if !is_own_synthetic {
                            bridge
                                .physical_ctrl_released_in_proxy
                                .store(true, Ordering::Release);
                        }
                    }
                    return LRESULT(0);
                }
                if !is_ignored_pseudo_vk(vk) {
                    let now_ms = bridge.epoch.elapsed().as_millis() as u64;
                    if !is_up {
                        bridge.first_ctrl_tainted.store(true, Ordering::Release);
                        bridge.second_ctrl_fast.store(false, Ordering::Release);
                        if bridge.ctrl_down_fast.load(Ordering::Acquire) {
                            bridge
                                .shared
                                .pen_overlay_active
                                .store(false, Ordering::Release);
                        }
                        let _ = bridge.raw_tx.send(RawSignal::KeyDown { vk, now_ms });
                    } else {
                        let _ = bridge.raw_tx.send(RawSignal::KeyUp { vk, now_ms });
                    }
                }
            }
        }
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe fn create_raw_input_keyboard_sink(hmod: Option<HINSTANCE>) -> Option<HWND> {
    let class_name: Vec<u16> = "ATP_RawInputKeyboardSink\0".encode_utf16().collect();
    let wc = WNDCLASSW {
        lpfnWndProc: Some(raw_input_wnd_proc),
        hInstance: hmod.unwrap_or_default(),
        lpszClassName: PCWSTR::from_raw(class_name.as_ptr()),
        ..Default::default()
    };
    let _ = RegisterClassW(&wc);
    let hwnd = match CreateWindowExW(
        WINDOW_EX_STYLE(0),
        PCWSTR::from_raw(class_name.as_ptr()),
        PCWSTR::null(),
        WINDOW_STYLE(0),
        0,
        0,
        0,
        0,
        Some(HWND_MESSAGE),
        None,
        hmod,
        None,
    ) {
        Ok(h) => h,
        Err(e) => {
            log::error!("CreateWindowExW(HWND_MESSAGE) for Raw Input failed: {e}");
            return None;
        }
    };

    let rid = RAWINPUTDEVICE {
        usUsagePage: 0x01, // HID_USAGE_PAGE_GENERIC
        usUsage: 0x06,     // HID_USAGE_GENERIC_KEYBOARD
        dwFlags: RIDEV_INPUTSINK,
        hwndTarget: hwnd,
    };
    if let Err(e) = RegisterRawInputDevices(&[rid], std::mem::size_of::<RAWINPUTDEVICE>() as u32) {
        log::error!("RegisterRawInputDevices(keyboard, RIDEV_INPUTSINK) failed: {e}");
        let _ = DestroyWindow(hwnd);
        return None;
    }
    Some(hwnd)
}

unsafe extern "system" fn low_level_mouse_proc(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if code >= 0 {
        if let Some(bridge) = HOOK_BRIDGE.get() {
            bridge.mouse_hook_events.fetch_add(1, Ordering::Relaxed);
            let ms = &*(lparam.0 as *const MSLLHOOKSTRUCT);
            // Only skip our own synthetic events (DUMMY_EXTRA_INFO). Do NOT block LLMHF_INJECTED:
            // Logitech Options+, Windows Precision Touchpads/Styluses, remote desktop tools, and
            // Computer-Use agents legitimately set LLMHF_INJECTED on real pointer moves/clicks.
            if ms.dwExtraInfo != DUMMY_EXTRA_INFO {
                crate::window::wake_stage_poller();
                let msg = wparam.0 as u32;
                let now_ms = bridge.epoch.elapsed().as_millis() as u64;
                let x = ms.pt.x;
                let y = ms.pt.y;
                bridge.shared.last_cursor_x.store(x, Ordering::Relaxed);
                bridge.shared.last_cursor_y.store(y, Ordering::Relaxed);

                match msg {
                    WM_LBUTTONDOWN => {
                        let bar_vis = bridge.shared.is_bar_visible_effective();
                        let on_bar = bar_vis
                            && is_pt_inside_bar_or_hosted(
                                ms.pt,
                                bridge.shared.bar_hwnd_raw.load(Ordering::Relaxed),
                                bridge.shared.hosted_hwnd_raw.load(Ordering::Relaxed),
                            );
                        let os_ctrl = bridge.is_ctrl_down_effective();
                        let pen_on = bridge.shared.pen_overlay_active.load(Ordering::Acquire);
                        let other_mod = is_any_non_ctrl_modifier_down_os();
                        let fast_second_hold = os_ctrl
                            && bridge.second_ctrl_fast.load(Ordering::Acquire)
                            && !other_mod;

                        // Once Selection Mode (pen_on) is active, clicks anywhere — including on Anything-to-Prompt
                        // itself — are swallowed so users can pick elements inside the floating bar too!
                        // Before pen_on, ONLY Double-Ctrl-Hold (fast_second_hold) can start a pick click;
                        // Single-Ctrl + click ALWAYS passes through to the OS (e.g. Ctrl+Click multi-select / open link).
                        let swallow = os_ctrl && (pen_on || (!on_bar && fast_second_hold));
                        if swallow {
                            let active_sw = bridge.swallowing_button.load(Ordering::Acquire);
                            if active_sw == SWALLOW_RIGHT || active_sw == SWALLOW_MIDDLE {
                                // Ignore stray left-down while right-button doodle or MMB proxy drag is active
                                return LRESULT(1);
                            }
                            bridge
                                .shared
                                .pen_overlay_active
                                .store(true, Ordering::Release);
                            bridge
                                .swallowing_button
                                .store(SWALLOW_LEFT, Ordering::Release);
                        } else {
                            bridge
                                .swallowing_button
                                .store(SWALLOW_NONE, Ordering::Release);
                            bridge.first_ctrl_tainted.store(true, Ordering::Release);
                            if should_emit_outside_click(&bridge.shared, bar_vis, on_bar) {
                                let _ = bridge.raw_tx.send(RawSignal::OutsideClick { x, y });
                            }
                        }

                        let _ = bridge.raw_tx.send(RawSignal::MouseDown {
                            x,
                            y,
                            now_ms,
                            swallowed: swallow,
                            button: PenButton::Left,
                        });
                        if swallow {
                            return LRESULT(1);
                        }
                    }
                    WM_RBUTTONDOWN => {
                        let bar_vis = bridge.shared.is_bar_visible_effective();
                        let on_bar = bar_vis
                            && is_pt_inside_bar_or_hosted(
                                ms.pt,
                                bridge.shared.bar_hwnd_raw.load(Ordering::Relaxed),
                                bridge.shared.hosted_hwnd_raw.load(Ordering::Relaxed),
                            );
                        let os_ctrl = bridge.is_ctrl_down_effective();
                        let pen_on = bridge.shared.pen_overlay_active.load(Ordering::Acquire);
                        let other_mod = is_any_non_ctrl_modifier_down_os();
                        let fast_second_hold = os_ctrl
                            && bridge.second_ctrl_fast.load(Ordering::Acquire)
                            && !other_mod;

                        let swallow = os_ctrl && (pen_on || (!on_bar && fast_second_hold));
                        if swallow {
                            let active_sw = bridge.swallowing_button.load(Ordering::Acquire);
                            if active_sw == SWALLOW_LEFT || active_sw == SWALLOW_MIDDLE {
                                // Suppress context menu while left-button blue lasso or MMB proxy drag is active
                                return LRESULT(1);
                            }
                            bridge
                                .shared
                                .pen_overlay_active
                                .store(true, Ordering::Release);
                            bridge
                                .swallowing_button
                                .store(SWALLOW_RIGHT, Ordering::Release);
                            let _ = bridge.raw_tx.send(RawSignal::MouseDown {
                                x,
                                y,
                                now_ms,
                                swallowed: true,
                                button: PenButton::Right,
                            });
                            return LRESULT(1);
                        }

                        bridge
                            .swallowing_button
                            .store(SWALLOW_NONE, Ordering::Release);
                        bridge.first_ctrl_tainted.store(true, Ordering::Release);
                        if should_emit_outside_click(&bridge.shared, bar_vis, on_bar) {
                            let _ = bridge.raw_tx.send(RawSignal::OutsideClick { x, y });
                        }
                    }
                    WM_MBUTTONDOWN => {
                        let pen_on = bridge.shared.pen_overlay_active.load(Ordering::Acquire);
                        let os_ctrl = bridge.is_ctrl_down_effective();
                        let other_mod = is_any_non_ctrl_modifier_down_os();
                        let fast_second_hold =
                            os_ctrl && bridge.second_ctrl_fast.load(Ordering::Acquire) && !other_mod;
                        // Inside active Pick Mode (`pen_on`) or immediate double-Ctrl hold:
                        // MMB acts as a full Ctrl-stripped pure left-mouse proxy (click links/tabs/menus,
                        // double-click tree nodes, drag sliders/scrollbars without Ctrl+Click new-tab or
                        // native MMB auto-scroll). Outside Pick Mode: 100% untouched (SolidWorks orbit/pan!).
                        if should_intercept_wheel_in_pick_mode(pen_on, os_ctrl, fast_second_hold) {
                            if bridge
                                .swallowing_button
                                .compare_exchange(
                                    SWALLOW_NONE,
                                    SWALLOW_MIDDLE,
                                    Ordering::AcqRel,
                                    Ordering::Acquire,
                                )
                                .is_ok()
                            {
                                let _ = bridge.raw_tx.send(RawSignal::ProxyLeftDown);
                            }
                            return LRESULT(1);
                        }
                        let bar_vis = bridge.shared.is_bar_visible_effective();
                        let on_bar = bar_vis
                            && is_pt_inside_bar_or_hosted(
                                ms.pt,
                                bridge.shared.bar_hwnd_raw.load(Ordering::Relaxed),
                                bridge.shared.hosted_hwnd_raw.load(Ordering::Relaxed),
                            );
                        bridge.first_ctrl_tainted.store(true, Ordering::Release);
                        if !pen_on && should_emit_outside_click(&bridge.shared, bar_vis, on_bar) {
                            let _ = bridge.raw_tx.send(RawSignal::OutsideClick { x, y });
                        }
                    }
                    WM_MBUTTONUP => {
                        let was_middle = bridge
                            .swallowing_button
                            .compare_exchange(
                                SWALLOW_MIDDLE,
                                SWALLOW_NONE,
                                Ordering::AcqRel,
                                Ordering::Acquire,
                            )
                            .is_ok();
                        let pen_still_on = bridge.shared.pen_overlay_active.load(Ordering::Acquire);
                        if was_middle {
                            let _ = bridge.raw_tx.send(RawSignal::ProxyLeftUp { x, y, now_ms });
                            return LRESULT(1);
                        }
                        // Never leak a stray WM_MBUTTONUP inside Pick Mode (browsers treat native MMB as open-in-new-tab).
                        if pen_still_on {
                            return LRESULT(1);
                        }
                    }
                    WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                        // Inside active Pick Mode (`pen_on`) or immediate double-Ctrl hold:
                        // intercept wheel and re-inject as Ctrl-stripped pure scroll so scrolling
                        // webpages/menus NEVER triggers Ctrl+Wheel page zoom.
                        // Outside Pick Mode: 100% untouched (native Ctrl+Wheel zoom preserved!).
                        let pen_on = bridge.shared.pen_overlay_active.load(Ordering::Acquire);
                        let os_ctrl = bridge.is_ctrl_down_effective();
                        let other_mod = is_any_non_ctrl_modifier_down_os();
                        let fast_second_hold =
                            os_ctrl && bridge.second_ctrl_fast.load(Ordering::Acquire) && !other_mod;
                        if should_intercept_wheel_in_pick_mode(pen_on, os_ctrl, fast_second_hold) {
                            let delta = ((ms.mouseData >> 16) as u16) as i16 as i32;
                            let _ = bridge.raw_tx.send(RawSignal::ProxyWheel {
                                delta,
                                horizontal: msg == WM_MOUSEHWHEEL,
                                now_ms,
                            });
                            return LRESULT(1);
                        }
                    }
                    WM_MOUSEMOVE => {
                        let active_sw = bridge.swallowing_button.load(Ordering::Acquire);
                        // While MMB is proxying a left-mouse drag, let native WM_MOUSEMOVE flow to
                        // the target app uninterrupted without jittering our hover box.
                        if active_sw == SWALLOW_MIDDLE {
                            return CallNextHookEx(None, code, wparam, lparam);
                        }
                        let dragging = active_sw != SWALLOW_NONE;
                        let pen_on = bridge.shared.pen_overlay_active.load(Ordering::Acquire);
                        if dragging || pen_on {
                            let min_gap = if dragging { 12 } else { 14 };
                            let prev = bridge.last_move_sent_ms.load(Ordering::Relaxed);
                            if now_ms.saturating_sub(prev) >= min_gap {
                                bridge.last_move_sent_ms.store(now_ms, Ordering::Relaxed);
                                let _ = bridge.raw_tx.send(RawSignal::MouseMove { x, y });
                            }
                        }
                    }
                    WM_LBUTTONUP => {
                        let was_left = bridge
                            .swallowing_button
                            .compare_exchange(
                                SWALLOW_LEFT,
                                SWALLOW_NONE,
                                Ordering::AcqRel,
                                Ordering::Acquire,
                            )
                            .is_ok();
                        let _ = bridge.raw_tx.send(RawSignal::MouseUp {
                            x,
                            y,
                            now_ms,
                            swallowed: was_left,
                            button: PenButton::Left,
                        });
                        if was_left {
                            return LRESULT(1);
                        }
                    }
                    WM_RBUTTONUP => {
                        let was_right = bridge
                            .swallowing_button
                            .compare_exchange(
                                SWALLOW_RIGHT,
                                SWALLOW_NONE,
                                Ordering::AcqRel,
                                Ordering::Acquire,
                            )
                            .is_ok();
                        let pen_still_on = bridge.shared.pen_overlay_active.load(Ordering::Acquire);
                        if was_right {
                            let _ = bridge.raw_tx.send(RawSignal::MouseUp {
                                x,
                                y,
                                now_ms,
                                swallowed: true,
                                button: PenButton::Right,
                            });
                            return LRESULT(1);
                        }
                        // Even if a stray WM_RBUTTONUP arrives while selection mode is active,
                        // swallow it so DefWindowProc never synthesizes WM_CONTEXTMENU.
                        if pen_still_on {
                            return LRESULT(1);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

pub fn start_input_hooks(shared: Arc<HookSharedConfig>, event_tx: mpsc::Sender<HookEvent>) {
    let (raw_tx, raw_rx) = mpsc::channel::<RawSignal>();
    let epoch = Instant::now();

    let mut cur_pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut cur_pt);
    }
    shared.last_cursor_x.store(cur_pt.x, Ordering::Relaxed);
    shared.last_cursor_y.store(cur_pt.y, Ordering::Relaxed);

    let _ = HOOK_BRIDGE.set(GlobalHookBridge {
        shared: shared.clone(),
        raw_tx,
        epoch,
        swallowing_button: AtomicU8::new(SWALLOW_NONE),
        ctrl_down_fast: AtomicBool::new(false),
        first_ctrl_tainted: AtomicBool::new(false),
        second_ctrl_fast: AtomicBool::new(false),
        proxy_ctrl_suppressed: AtomicBool::new(false),
        physical_ctrl_released_in_proxy: AtomicBool::new(false),
        synthetic_ctrl_ups: SyntheticCtrlUpTracker::default(),
        last_move_sent_ms: AtomicU64::new(0),
        hook_thread_id: AtomicU32::new(0),
        mouse_hook_events: AtomicU64::new(0),
        kb_hook_events: AtomicU64::new(0),
    });

    std::thread::Builder::new()
        .name("dsb-win32-hooks".to_string())
        .spawn(move || unsafe {
            let tid = GetCurrentThreadId();
            if let Some(b) = HOOK_BRIDGE.get() {
                b.hook_thread_id.store(tid, Ordering::Release);
            }
            // Keep the Win32 Raw Input + WH_MOUSE_LL message pump above background NTFS/index threads so
            // startup CPU spikes can never stall pointer callbacks.
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
            let hmod: Option<HINSTANCE> = GetModuleHandleW(None).ok().map(HINSTANCE::from);

            let raw_hwnd = create_raw_input_keyboard_sink(hmod);
            if raw_hwnd.is_none() {
                log::warn!("Raw Input keyboard sink unavailable; falling back to GetAsyncKeyState polling only.");
            }

            let install_mouse_hook = || -> Option<HHOOK> {
                match SetWindowsHookExW(WH_MOUSE_LL, Some(low_level_mouse_proc), hmod, 0) {
                    Ok(h) => Some(h),
                    Err(e) => {
                        log::error!("SetWindowsHookExW(WH_MOUSE_LL) failed: {e}");
                        None
                    }
                }
            };

            let Some(mut ms_hook) = install_mouse_hook() else {
                if let Some(h) = raw_hwnd {
                    let _ = DestroyWindow(h);
                }
                return;
            };

            log::info!(
                "Registered passive Raw Input keyboard listener (zero WH_KEYBOARD_LL, sink={}) and WH_MOUSE_LL hook successfully (tid={tid}).",
                raw_hwnd.is_some()
            );
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, Some(HWND::default()), 0, 0).0 > 0 {
                if msg.message == WM_APP_REINSTALL_HOOKS {
                    let _ = UnhookWindowsHookEx(ms_hook);
                    if let Some(new_ms) = install_mouse_hook() {
                        ms_hook = new_ms;
                        log::info!("[HOOK-WATCHDOG] Reinstalled WH_MOUSE_LL successfully (tid={tid}).");
                    } else {
                        log::error!("[HOOK-WATCHDOG] Failed to reinstall WH_MOUSE_LL!");
                        if let Some(h) = raw_hwnd {
                            let _ = DestroyWindow(h);
                        }
                        return;
                    }
                    continue;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            log::warn!("dsb-win32-hooks message loop exited unexpectedly; cleaning up.");
            let _ = UnhookWindowsHookEx(ms_hook);
            if let Some(h) = raw_hwnd {
                let _ = DestroyWindow(h);
            }
        })
        .expect("failed to spawn hook thread");

    std::thread::Builder::new()
        .name("dsb-hook-worker".to_string())
        .spawn(move || {
            let mut ctrl = DoubleCtrlDetector::new(
                shared.double_tap_ms.load(Ordering::Relaxed),
                shared.ctrl_hold_ms.load(Ordering::Relaxed),
            );
            let mut last_double_fg: isize = 0;
            let mut picked_in_session = false;

            let mut stroke_points: Vec<(i32, i32)> = Vec::new();
            let mut active_button: Option<PenButton> = None;
            let mut down_at_ms: Option<u64> = None;
            let mut max_drag_dist_sq: i64 = 0;
            let mut active_drag_dpi_scale: f64 = 1.0;
            let mut ctrl_physically_down = false;

            // Pick Mode Ctrl-stripped mouse proxy state (MMB -> LMB, Wheel -> scroll, RMB < 8dip -> RMB)
            let mut mmb_proxy_held = false;
            let mut suppressed_ctrl_mask: u8 = 0;
            let mut ctrl_restore_deadline_ms: Option<u64> = None;

            // Releases any live OS Ctrl key before injecting a proxied wheel/click event.
            // Re-checks `current_ctrl_mask_os()` even when `proxy_ctrl_suppressed` is already true
            // so Windows keyboard auto-repeat (every ~33ms while holding Ctrl) can NEVER bounce
            // OS Ctrl back DOWN mid-scroll and trigger browser Ctrl+Wheel zoom!
            let suppress_ctrl_now = |suppressed_mask: &mut u8, now_ms: u64| -> bool {
                let Some(b) = HOOK_BRIDGE.get() else {
                    return false;
                };
                if !b.proxy_ctrl_suppressed.load(Ordering::Acquire) {
                    b.physical_ctrl_released_in_proxy
                        .store(false, Ordering::Release);
                    b.proxy_ctrl_suppressed.store(true, Ordering::Release);
                }
                let live_mask = current_ctrl_mask_os();
                if live_mask == 0 {
                    return false;
                }
                *suppressed_mask |= live_mask;
                let mut key_up_buf = Vec::with_capacity(2);
                push_ctrl_mask_inputs(&mut key_up_buf, live_mask, true);
                b.synthetic_ctrl_ups
                    .record(key_up_buf.len() as u32, now_ms);
                send_inputs_slice(&key_up_buf);
                true
            };

            // Unified Ctrl-stripped mouse injector for EVERY Pick-Mode proxy action (MMB->LMB down,
            // MMB->LMB up, Wheel scroll, RMB short-click):
            // 1. Releases any live OS Ctrl (including auto-repeated Ctrl) and yields 3ms so the
            //    target app's input queue observes Ctrl == UP.
            // 2. Re-checks `current_ctrl_mask_os()` immediately before SendInput so even an
            //    auto-repeat arriving inside that 3ms window is stripped atomically before the
            //    mouse event (zero Ctrl+Click open-in-new-tab, zero Ctrl+Wheel zoom!).
            let inject_ctrl_stripped_mouse =
                |mouse_inputs: &[INPUT], suppressed_mask: &mut u8, now_ms: u64| {
                    if suppress_ctrl_now(suppressed_mask, now_ms) {
                        std::thread::sleep(Duration::from_millis(3));
                    }
                    let tail_mask = current_ctrl_mask_os();
                    if tail_mask != 0 {
                        *suppressed_mask |= tail_mask;
                        let mut batch = Vec::with_capacity(2 + mouse_inputs.len());
                        push_ctrl_mask_inputs(&mut batch, tail_mask, true);
                        if let Some(b) = HOOK_BRIDGE.get() {
                            b.synthetic_ctrl_ups
                                .record(batch.len() as u32, epoch.elapsed().as_millis() as u64);
                        }
                        batch.extend_from_slice(mouse_inputs);
                        send_inputs_slice(&batch);
                    } else {
                        send_inputs_slice(mouse_inputs);
                    }
                };

            let restore_ctrl_now = |suppressed_mask: &mut u8, deadline: &mut Option<u64>| {
                if let Some(b) = HOOK_BRIDGE.get() {
                    if b.proxy_ctrl_suppressed.load(Ordering::Acquire) {
                        let phys_released = b
                            .physical_ctrl_released_in_proxy
                            .load(Ordering::Acquire);
                        if !phys_released && *suppressed_mask != 0 {
                            let mut restore_buf = Vec::with_capacity(2);
                            push_ctrl_mask_inputs(&mut restore_buf, *suppressed_mask, false);
                            send_inputs_slice(&restore_buf);
                        }
                        *suppressed_mask = 0;
                        *deadline = None;
                        b.proxy_ctrl_suppressed.store(false, Ordering::Release);
                        b.physical_ctrl_released_in_proxy
                            .store(false, Ordering::Release);
                    }
                }
            };

            // Watchdog state: detects if Windows silently evicted WH_MOUSE_LL (e.g. after UAC/desktop switch)
            let mut wd_last_check_ms: u64 = 0;
            let mut wd_last_reinstall_ms: u64 = 0;
            let mut wd_prev_os_pt: (i32, i32) = (cur_pt.x, cur_pt.y);
            let mut wd_prev_mouse_events: u64 = 0;

            let handle_ctrl_event = |ev: CtrlEvent,
                                     picked: &mut bool,
                                     strokes: &mut Vec<(i32, i32)>,
                                     act_btn: &mut Option<PenButton>,
                                     down_ms: &mut Option<u64>,
                                     drag_dist_sq: &mut i64,
                                     drag_dpi_scale: &mut f64,
                                     mmb_held: &mut bool,
                                     sup_mask: &mut u8,
                                     restore_dl: &mut Option<u64>,
                                     fg_hwnd: isize| {
                match ev {
                    CtrlEvent::SingleTapClose => {
                        let _ = event_tx.send(HookEvent::SingleCtrlClose);
                    }
                    CtrlEvent::DoubleTapOpen => {
                        let _ = event_tx.send(HookEvent::DoubleCtrlOpen {
                            foreground_hwnd: fg_hwnd,
                        });
                    }
                    CtrlEvent::HoldStart => {
                        shared.pen_overlay_active.store(true, Ordering::Release);
                        *picked = false;
                        // Query OS cursor position fresh so PenStart never uses a stale startup coord
                        let mut live_pt = POINT::default();
                        let (cx, cy) = unsafe {
                            if GetCursorPos(&mut live_pt).is_ok() {
                                shared.last_cursor_x.store(live_pt.x, Ordering::Relaxed);
                                shared.last_cursor_y.store(live_pt.y, Ordering::Relaxed);
                                (live_pt.x, live_pt.y)
                            } else {
                                (
                                    shared.last_cursor_x.load(Ordering::Relaxed),
                                    shared.last_cursor_y.load(Ordering::Relaxed),
                                )
                            }
                        };
                        let _ = event_tx.send(HookEvent::PenStart {
                            cursor_x: cx,
                            cursor_y: cy,
                        });
                    }
                    CtrlEvent::HoldEnd {
                        cancelled_by_other_key,
                    } => {
                        shared.pen_overlay_active.store(false, Ordering::Release);
                        // If user released Ctrl (or pressed Esc) while holding an MMB-proxied left drag,
                        // cleanly release synthetic LMB UP without re-pressing Ctrl so neither key ever sticks!
                        if *mmb_held {
                            *mmb_held = false;
                            let up_buf = [make_mouse_input(MOUSEEVENTF_LEFTUP, 0)];
                            send_inputs_slice(&up_buf);
                        }
                        *sup_mask = 0;
                        *restore_dl = None;
                        if let Some(b) = HOOK_BRIDGE.get() {
                            b.proxy_ctrl_suppressed.store(false, Ordering::Release);
                            b.physical_ctrl_released_in_proxy
                                .store(false, Ordering::Release);
                            let _ = b.swallowing_button.compare_exchange(
                                SWALLOW_MIDDLE,
                                SWALLOW_NONE,
                                Ordering::AcqRel,
                                Ordering::Acquire,
                            );
                        }
                        // If user released Ctrl slightly before releasing mouse button during a click-pick/drag,
                        // commit the in-progress tap/stroke instead of silently discarding it!
                        if !cancelled_by_other_key && !strokes.is_empty() {
                            let btn = act_btn.unwrap_or(PenButton::Left);
                            if btn == PenButton::Left {
                                let is_tap =
                                    classify_tap_or_stroke_scaled(*drag_dist_sq, 0, *drag_dpi_scale);
                                if is_tap {
                                    *picked = true;
                                    if let Some(&(sx, sy)) = strokes.first() {
                                        let _ = event_tx.send(HookEvent::PenTap { x: sx, y: sy });
                                    }
                                } else {
                                    *picked = true;
                                    let pts = std::mem::take(strokes);
                                    let _ = event_tx.send(HookEvent::PenStroke {
                                        points: pts,
                                        button: btn,
                                    });
                                }
                            } else if !classify_right_click_or_stroke_scaled(
                                *drag_dist_sq,
                                *drag_dpi_scale,
                            ) {
                                *picked = true;
                                let pts = std::mem::take(strokes);
                                let _ = event_tx.send(HookEvent::PenStroke {
                                    points: pts,
                                    button: btn,
                                });
                            }
                        }
                        strokes.clear();
                        *act_btn = None;
                        *down_ms = None;
                        *drag_dist_sq = 0;
                        *drag_dpi_scale = 1.0;
                        let _ = event_tx.send(HookEvent::PenEnd {
                            picked_any: *picked,
                            cancelled_by_other_key,
                        });
                        *picked = false;
                    }
                }
            };

            loop {
                ctrl.double_tap_ms = shared.double_tap_ms.load(Ordering::Relaxed);
                ctrl.hold_ms = shared.ctrl_hold_ms.load(Ordering::Relaxed).clamp(150, 600);

                // Wait up to 8ms (125 Hz) for non-Ctrl/mouse signals, drain all queued signals,
                // then read OS physical Ctrl state (single source of truth — zero LL-vs-OS races).
                let first_sig = match raw_rx.recv_timeout(Duration::from_millis(8)) {
                    Ok(sig) => Some(sig),
                    Err(mpsc::RecvTimeoutError::Timeout) => None,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                };

                let mut batch = Vec::new();
                if let Some(s) = first_sig {
                    batch.push(s);
                    while let Ok(more) = raw_rx.try_recv() {
                        batch.push(more);
                    }
                }

                for sig in batch {
                    match sig {
                        RawSignal::KeyDown { vk, now_ms } => {
                            if vk == 0x1B && ctrl.is_pen_open() {
                                let _ = event_tx.send(HookEvent::ScanAbort);
                            }
                            if DoubleCtrlDetector::is_ctrl_vk(vk) || is_ignored_pseudo_vk(vk) {
                                continue;
                            }
                            let was_ctrl_held = ctrl.is_ctrl_held();
                            let was_tainted = ctrl.held_info(now_ms).1;
                            let chord_down = is_any_chord_key_down_os();
                            let ev = ctrl.on_key_down(vk, now_ms, chord_down);
                            if was_ctrl_held && !was_tainted {
                                log::info!(
                                    "[CTRL] tainted by non-ctrl vk=0x{vk:X} -> phase={} ev={:?}",
                                    ctrl.phase_tag(),
                                    ev
                                );
                            }
                            if let Some(ctrl_ev) = ev {
                                handle_ctrl_event(
                                    ctrl_ev,
                                    &mut picked_in_session,
                                    &mut stroke_points,
                                    &mut active_button,
                                    &mut down_at_ms,
                                    &mut max_drag_dist_sq,
                                    &mut active_drag_dpi_scale,
                                    &mut mmb_proxy_held,
                                    &mut suppressed_ctrl_mask,
                                    &mut ctrl_restore_deadline_ms,
                                    last_double_fg,
                                );
                            }
                        }

                        RawSignal::KeyUp { vk, now_ms } => {
                            if DoubleCtrlDetector::is_ctrl_vk(vk) || is_ignored_pseudo_vk(vk) {
                                continue;
                            }
                            let can_close = shared.is_bar_summoned() && !shared.is_bar_pinned();
                            if let Some(ctrl_ev) = ctrl.on_key_up(vk, now_ms, can_close) {
                                handle_ctrl_event(
                                    ctrl_ev,
                                    &mut picked_in_session,
                                    &mut stroke_points,
                                    &mut active_button,
                                    &mut down_at_ms,
                                    &mut max_drag_dist_sq,
                                    &mut active_drag_dpi_scale,
                                    &mut mmb_proxy_held,
                                    &mut suppressed_ctrl_mask,
                                    &mut ctrl_restore_deadline_ms,
                                    last_double_fg,
                                );
                            }
                        }

                        RawSignal::OutsideClick { x, y } => {
                            ctrl.on_non_pen_mouse_button();
                            if !ctrl.is_pen_open() {
                                let _ = event_tx.send(HookEvent::OutsideClick { x, y });
                            }
                        }

                        RawSignal::MouseDown {
                            x,
                            y,
                            now_ms,
                            swallowed,
                            button,
                        } => {
                            if swallowed {
                                let bar_summoned = shared.is_bar_summoned();
                                if !ctrl.is_pen_open() && ctrl.force_open_on_click(bar_summoned) {
                                    picked_in_session = false;
                                    let _ = event_tx.send(HookEvent::PenStart {
                                        cursor_x: x,
                                        cursor_y: y,
                                    });
                                }
                                if ctrl.is_pen_open() {
                                    active_button = Some(button);
                                    down_at_ms = Some(now_ms);
                                    stroke_points.clear();
                                    stroke_points.push((x, y));
                                    max_drag_dist_sq = 0;
                                    active_drag_dpi_scale =
                                        crate::pick::grounding::dpi_scale_for_point(x, y);
                                    let _ = event_tx.send(HookEvent::PenMouseDown { x, y, button });
                                }
                            } else {
                                ctrl.on_non_pen_mouse_button();
                            }
                        }

                        RawSignal::MouseMove { x, y } => {
                            if !ctrl.is_pen_open() {
                                continue;
                            }
                            if let Some((sx, sy)) = stroke_points.first().copied() {
                                let dx = (x - sx) as i64;
                                let dy = (y - sy) as i64;
                                max_drag_dist_sq = max_drag_dist_sq.max(dx * dx + dy * dy);
                                stroke_points.push((x, y));
                                let btn = active_button.unwrap_or(PenButton::Left);
                                if should_emit_pen_drag(max_drag_dist_sq, active_drag_dpi_scale) {
                                    let _ = event_tx.send(HookEvent::PenDrag {
                                        points: stroke_points.clone(),
                                        button: btn,
                                    });
                                }
                            } else {
                                let _ = event_tx.send(HookEvent::PenHover { x, y });
                            }
                        }

                        RawSignal::MouseUp {
                            x,
                            y,
                            now_ms,
                            swallowed,
                            button,
                        } => {
                            if swallowed && !stroke_points.is_empty() {
                                if let Some((sx, sy)) = stroke_points.first().copied() {
                                    let dx = (x - sx) as i64;
                                    let dy = (y - sy) as i64;
                                    max_drag_dist_sq = max_drag_dist_sq.max(dx * dx + dy * dy);
                                }
                                let btn = active_button.unwrap_or(button);
                                let dur =
                                    down_at_ms.map(|t0| now_ms.saturating_sub(t0)).unwrap_or(0);
                                if btn == PenButton::Left {
                                    let is_tap = classify_tap_or_stroke_scaled(
                                        max_drag_dist_sq,
                                        dur,
                                        active_drag_dpi_scale,
                                    );
                                    if is_tap {
                                        picked_in_session = true;
                                        let _ = event_tx.send(HookEvent::PenTap { x, y });
                                    } else {
                                        picked_in_session = true;
                                        let mut pts = std::mem::take(&mut stroke_points);
                                        pts.push((x, y));
                                        let _ = event_tx.send(HookEvent::PenStroke {
                                            points: pts,
                                            button: btn,
                                        });
                                    }
                                } else if classify_right_click_or_stroke_scaled(
                                    max_drag_dist_sq,
                                    active_drag_dpi_scale,
                                ) {
                                    // RMB short-click (< 8dip) in Pick Mode -> Ctrl-stripped pure Right-Click
                                    // so the user can open native context menus without leaving Pick Mode!
                                    let click_inputs = [
                                        make_mouse_input(MOUSEEVENTF_RIGHTDOWN, 0),
                                        make_mouse_input(MOUSEEVENTF_RIGHTUP, 0),
                                    ];
                                    inject_ctrl_stripped_mouse(
                                        &click_inputs,
                                        &mut suppressed_ctrl_mask,
                                        now_ms,
                                    );
                                    if !mmb_proxy_held {
                                        ctrl_restore_deadline_ms =
                                            Some(now_ms.saturating_add(CLICK_CTRL_RESTORE_MS));
                                    }
                                    let _ = event_tx.send(HookEvent::PenWheelScroll);
                                    let _ = event_tx.send(HookEvent::PenHover { x, y });
                                } else {
                                    picked_in_session = true;
                                    let mut pts = std::mem::take(&mut stroke_points);
                                    pts.push((x, y));
                                    let _ = event_tx.send(HookEvent::PenStroke {
                                        points: pts,
                                        button: btn,
                                    });
                                }
                            }
                            stroke_points.clear();
                            active_button = None;
                            down_at_ms = None;
                            max_drag_dist_sq = 0;
                            active_drag_dpi_scale = 1.0;
                        }

                        RawSignal::ProxyLeftDown => {
                            if !ctrl.is_pen_open() && !ctrl.is_second_down_clean() {
                                continue;
                            }
                            ctrl_restore_deadline_ms = None;
                            let now_ms = epoch.elapsed().as_millis() as u64;
                            let down_buf = [make_mouse_input(MOUSEEVENTF_LEFTDOWN, 0)];
                            inject_ctrl_stripped_mouse(
                                &down_buf,
                                &mut suppressed_ctrl_mask,
                                now_ms,
                            );
                            mmb_proxy_held = true;
                        }

                        RawSignal::ProxyLeftUp { x, y, now_ms } => {
                            if mmb_proxy_held {
                                mmb_proxy_held = false;
                                // MUST strip Ctrl before MOUSEEVENTF_LEFTUP too: browsers fire link
                                // clicks on WM_LBUTTONUP, so an auto-repeated Ctrl at release time
                                // would turn MMB->LMB into Ctrl+Click (open in new tab)!
                                let up_buf = [make_mouse_input(MOUSEEVENTF_LEFTUP, 0)];
                                inject_ctrl_stripped_mouse(
                                    &up_buf,
                                    &mut suppressed_ctrl_mask,
                                    now_ms,
                                );
                                // Defer Ctrl restoration so Chromium/Edge finish async click handling
                                // with ctrlKey == false before Ctrl returns to OS state.
                                ctrl_restore_deadline_ms =
                                    Some(now_ms.saturating_add(CLICK_CTRL_RESTORE_MS));
                                if ctrl.is_pen_open() {
                                    let _ = event_tx.send(HookEvent::PenWheelScroll);
                                    let _ = event_tx.send(HookEvent::PenHover { x, y });
                                }
                            }
                        }

                        RawSignal::ProxyWheel {
                            delta,
                            horizontal,
                            now_ms,
                        } => {
                            if !ctrl.is_pen_open() && !ctrl.is_second_down_clean() {
                                continue;
                            }
                            let flag = if horizontal {
                                MOUSEEVENTF_HWHEEL
                            } else {
                                MOUSEEVENTF_WHEEL
                            };
                            let wheel_buf = [make_mouse_input(flag, delta as u32)];
                            inject_ctrl_stripped_mouse(
                                &wheel_buf,
                                &mut suppressed_ctrl_mask,
                                now_ms,
                            );
                            if !mmb_proxy_held {
                                ctrl_restore_deadline_ms =
                                    Some(now_ms.saturating_add(WHEEL_CTRL_RESTORE_MS));
                            }
                            if ctrl.is_pen_open() {
                                let _ = event_tx.send(HookEvent::PenWheelScroll);
                            }
                        }
                    }
                }

                let now_ms = epoch.elapsed().as_millis() as u64;
                // Keep keyboard auto-repeat from bouncing OS Ctrl back DOWN during active wheel/MMB proxy
                if let Some(b) = HOOK_BRIDGE.get() {
                    if b.proxy_ctrl_suppressed.load(Ordering::Acquire)
                        && !b.physical_ctrl_released_in_proxy.load(Ordering::Acquire)
                    {
                        let still_active = mmb_proxy_held
                            || ctrl_restore_deadline_ms
                                .map(|dl| now_ms < dl)
                                .unwrap_or(false);
                        if still_active {
                            let _ = suppress_ctrl_now(&mut suppressed_ctrl_mask, now_ms);
                        }
                    }
                }
                // Flush deferred Ctrl restoration once click / wheel burst settles
                if !mmb_proxy_held {
                    if let Some(deadline) = ctrl_restore_deadline_ms {
                        if now_ms >= deadline {
                            restore_ctrl_now(
                                &mut suppressed_ctrl_mask,
                                &mut ctrl_restore_deadline_ms,
                            );
                        }
                    }
                }
                let bar_summoned = shared.is_bar_summoned();
                let bar_pinned = shared.is_bar_pinned();
                let can_single_tap_close =
                    bar_summoned && !bar_pinned && !shared.is_within_open_guard(350);
                let os_ctrl = HOOK_BRIDGE
                    .get()
                    .map(|b| b.is_ctrl_down_effective())
                    .unwrap_or_else(is_ctrl_down_os);
                let chord_down = is_any_chord_key_down_os();

                // Single source of truth for Ctrl edges via 8ms OS physical key-state polling:
                // Never blocked by WebView2/UIPI/IME, and never races with WH_KEYBOARD_LL.
                if os_ctrl && !ctrl_physically_down {
                    ctrl_physically_down = true;
                    last_double_fg = unsafe { GetForegroundWindow().0 as isize };
                    ctrl.prune_released_keys(now_ms, is_vk_down_os);
                    let ev = ctrl.on_key_down(VK_LCONTROL_U32, now_ms, chord_down);
                    if let Some(b) = HOOK_BRIDGE.get() {
                        b.ctrl_down_fast.store(true, Ordering::Release);
                        b.first_ctrl_tainted
                            .store(chord_down || ctrl.held_info(now_ms).1, Ordering::Release);
                        b.second_ctrl_fast
                            .store(ctrl.is_second_down_clean(), Ordering::Release);
                    }
                    log::info!(
                        "[CTRL] down summoned={} pinned={} chord={} phase={}",
                        bar_summoned,
                        bar_pinned,
                        chord_down,
                        ctrl.phase_tag()
                    );
                    if let Some(ctrl_ev) = ev {
                        handle_ctrl_event(
                            ctrl_ev,
                            &mut picked_in_session,
                            &mut stroke_points,
                            &mut active_button,
                            &mut down_at_ms,
                            &mut max_drag_dist_sq,
                            &mut active_drag_dpi_scale,
                            &mut mmb_proxy_held,
                            &mut suppressed_ctrl_mask,
                            &mut ctrl_restore_deadline_ms,
                            last_double_fg,
                        );
                    }
                } else if !os_ctrl && (ctrl_physically_down || ctrl.is_ctrl_held()) {
                    ctrl_physically_down = false;
                    if let Some(b) = HOOK_BRIDGE.get() {
                        b.ctrl_down_fast.store(false, Ordering::Release);
                        b.second_ctrl_fast.store(false, Ordering::Release);
                        b.first_ctrl_tainted.store(false, Ordering::Release);
                    }
                    shared.pen_overlay_active.store(false, Ordering::Release);
                    let (dur_ms, was_tainted) = ctrl.held_info(now_ms);
                    let ev = ctrl.on_key_up(VK_LCONTROL_U32, now_ms, can_single_tap_close);
                    log::info!(
                        "[CTRL] up summoned={} pinned={} dur={}ms tainted={} -> {:?} (next={})",
                        bar_summoned,
                        bar_pinned,
                        dur_ms,
                        was_tainted,
                        ev,
                        ctrl.phase_tag()
                    );
                    if let Some(ctrl_ev) = ev {
                        handle_ctrl_event(
                            ctrl_ev,
                            &mut picked_in_session,
                            &mut stroke_points,
                            &mut active_button,
                            &mut down_at_ms,
                            &mut max_drag_dist_sq,
                            &mut active_drag_dpi_scale,
                            &mut mmb_proxy_held,
                            &mut suppressed_ctrl_mask,
                            &mut ctrl_restore_deadline_ms,
                            last_double_fg,
                        );
                    }
                }

                if ctrl.is_ctrl_held() {
                    ctrl.prune_released_keys(now_ms, is_vk_down_os);
                }

                if let Some(ctrl_ev) = ctrl.poll_hold(now_ms, bar_summoned, chord_down) {
                    log::info!(
                        "[CTRL] poll_hold summoned={} pinned={} chord={} -> {:?}",
                        bar_summoned,
                        bar_pinned,
                        chord_down,
                        ctrl_ev
                    );
                    handle_ctrl_event(
                        ctrl_ev,
                        &mut picked_in_session,
                        &mut stroke_points,
                        &mut active_button,
                        &mut down_at_ms,
                        &mut max_drag_dist_sq,
                        &mut active_drag_dpi_scale,
                        &mut mmb_proxy_held,
                        &mut suppressed_ctrl_mask,
                        &mut ctrl_restore_deadline_ms,
                        last_double_fg,
                    );
                }
                if let Some(b) = HOOK_BRIDGE.get() {
                    if !ctrl.is_second_down_clean() {
                        b.second_ctrl_fast.store(false, Ordering::Release);
                    }
                    if ctrl.is_ctrl_held() && ctrl.held_info(now_ms).1 {
                        b.first_ctrl_tainted.store(true, Ordering::Release);
                    }
                    if now_ms.saturating_sub(wd_last_check_ms) >= 500 {
                        wd_last_check_ms = now_ms;
                        let mut os_pt = POINT::default();
                        if unsafe { GetCursorPos(&mut os_pt).is_ok() } {
                            let cur_events = b.mouse_hook_events.load(Ordering::Relaxed);
                            if should_trigger_hook_watchdog(
                                wd_prev_os_pt,
                                (os_pt.x, os_pt.y),
                                wd_prev_mouse_events,
                                cur_events,
                                now_ms,
                                wd_last_reinstall_ms,
                            ) {
                                let tid = b.hook_thread_id.load(Ordering::Acquire);
                                if tid != 0 {
                                    wd_last_reinstall_ms = now_ms;
                                    log::warn!(
                                        "[HOOK-WATCHDOG] OS cursor moved {:?} -> ({},{}) with 0 WH_MOUSE_LL events (total={cur_events}); requesting hook reinstall on tid={tid}",
                                        wd_prev_os_pt,
                                        os_pt.x,
                                        os_pt.y
                                    );
                                    unsafe {
                                        let _ = PostThreadMessageW(
                                            tid,
                                            WM_APP_REINSTALL_HOOKS,
                                            WPARAM(0),
                                            LPARAM(0),
                                        );
                                    }
                                }
                            }
                            wd_prev_os_pt = (os_pt.x, os_pt.y);
                            wd_prev_mouse_events = cur_events;
                        }
                    }
                }
            }
        })
        .expect("failed to spawn hook worker thread");
}

/// Pure helper deciding whether the hook watchdog should reinstall WH_KEYBOARD_LL/WH_MOUSE_LL:
/// fires when OS cursor physically moved >= 20px Manhattan distance while WH_MOUSE_LL delivered
/// zero callbacks, throttled by a 3-second cooldown so it can never spam.
pub fn should_trigger_hook_watchdog(
    prev_os_pt: (i32, i32),
    cur_os_pt: (i32, i32),
    prev_mouse_events: u64,
    cur_mouse_events: u64,
    now_ms: u64,
    last_reinstall_ms: u64,
) -> bool {
    let manhattan =
        (cur_os_pt.0 - prev_os_pt.0).abs() + (cur_os_pt.1 - prev_os_pt.1).abs();
    manhattan >= 20
        && cur_mouse_events == prev_mouse_events
        && (last_reinstall_ms == 0 || now_ms.saturating_sub(last_reinstall_ms) >= 3000)
}

/// Unified Click/Drag displacement threshold in logical DIPs for both Left (Tap vs Box/Lasso)
/// and Right (short-click context menu vs Red Doodle) gestures.
pub const PEN_DRAG_THRESHOLD_DIP: i32 = 8;

/// Converts the unified `8dip` gesture threshold to squared physical pixels at `dpi_scale`.
/// - 100% (1.0x):  8px  -> dist² = 64
/// - 125% (1.25x): 10px -> dist² = 100
/// - 150% (1.5x):  12px -> dist² = 144
/// - 200% (2.0x):  16px -> dist² = 256
pub fn pen_drag_threshold_px_sq(dpi_scale: f64) -> i64 {
    let thresh_px = crate::pick::grounding::dip_to_px(PEN_DRAG_THRESHOLD_DIP, dpi_scale).max(1) as i64;
    thresh_px * thresh_px
}

/// Returns `true` once pointer displacement reaches or exceeds `8dip` at `dpi_scale` (live drag preview).
pub fn should_emit_pen_drag(max_drag_dist_sq: i64, dpi_scale: f64) -> bool {
    max_drag_dist_sq >= pen_drag_threshold_px_sq(dpi_scale)
}

/// Returns `true` if a left-button pen gesture is a tap (`< 8dip` at `dpi_scale`), `false` if stroke (`>= 8dip`).
/// Strictly complementary to `should_emit_pen_drag` so drag preview and release classification never tear.
pub fn classify_tap_or_stroke_scaled(
    max_drag_dist_sq: i64,
    _duration_ms: u64,
    dpi_scale: f64,
) -> bool {
    !should_emit_pen_drag(max_drag_dist_sq, dpi_scale)
}

/// Returns `true` if a left-button pen gesture is a tap at 100% DPI (`< 8px`, i.e. dist² < 64).
/// Any click with < 8dip movement is always treated as a tap, even if held deliberately (>250ms).
pub fn classify_tap_or_stroke(max_drag_dist_sq: i64, duration_ms: u64) -> bool {
    classify_tap_or_stroke_scaled(max_drag_dist_sq, duration_ms, 1.0)
}

/// Returns `true` if a right-button pen gesture is a short-click (`< 8dip` at `dpi_scale`)
/// which triggers a Ctrl-stripped native right-click context menu; `false` if `>= 8dip` (red doodle).
pub fn classify_right_click_or_stroke_scaled(max_drag_dist_sq: i64, dpi_scale: f64) -> bool {
    !should_emit_pen_drag(max_drag_dist_sq, dpi_scale)
}

/// Returns `true` if a right-button pen gesture is a short-click at 100% DPI (`< 8px`, i.e. dist² < 64).
pub fn classify_right_click_or_stroke(max_drag_dist_sq: i64) -> bool {
    classify_right_click_or_stroke_scaled(max_drag_dist_sq, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scenario_unlaunched_vs_launched_ctrl_matrix() {
        let mut d = DoubleCtrlDetector::new(400, 220);

        // 1. Unlaunched (Hidden): single tap & single hold are ignored
        assert_eq!(d.on_key_down(VK_LCONTROL_U32, 100, false), None);
        assert_eq!(d.on_key_up(VK_LCONTROL_U32, 180, false), None);
        assert_eq!(d.poll_hold(700, false, false), None);
        assert_eq!(d.on_key_down(VK_LCONTROL_U32, 800, false), None);
        assert_eq!(d.poll_hold(1200, false, false), None);
        assert!(!d.is_pen_open());
        assert_eq!(d.on_key_up(VK_LCONTROL_U32, 1300, false), None);

        // 2. Unlaunched -> double-tap Ctrl opens Summon
        assert_eq!(d.on_key_down(VK_LCONTROL_U32, 2000, false), None);
        assert_eq!(d.on_key_up(VK_LCONTROL_U32, 2070, false), None);
        assert_eq!(d.on_key_down(VK_LCONTROL_U32, 2180, false), None);
        assert_eq!(
            d.on_key_up(VK_LCONTROL_U32, 2260, false),
            Some(CtrlEvent::DoubleTapOpen)
        );

        // 3. Launched (Summon) -> single tap Ctrl closes cleanly once double-tap grace elapses
        assert_eq!(d.on_key_down(VK_LCONTROL_U32, 3000, false), None);
        assert_eq!(d.on_key_up(VK_LCONTROL_U32, 3110, true), None);
        assert_eq!(
            d.poll_hold(3380, true, false),
            Some(CtrlEvent::SingleTapClose)
        );
    }

    #[test]
    fn scenario_double_tap_hold_pick_capsule_then_single_ctrl_exits_first_try() {
        let mut d = DoubleCtrlDetector::new(400, 220);

        // From Hidden: short tap + long hold enters selection mode
        assert_eq!(d.on_key_down(VK_LCONTROL_U32, 100, false), None);
        assert_eq!(d.on_key_up(VK_LCONTROL_U32, 170, false), None);
        assert_eq!(d.on_key_down(VK_LCONTROL_U32, 280, false), None);
        assert_eq!(d.poll_hold(500, false, false), Some(CtrlEvent::HoldStart));
        assert!(d.is_pen_open());

        // Windows auto-repeat while holding Ctrl does NOT cancel pen
        assert_eq!(d.on_key_down(VK_LCONTROL_U32, 800, false), None);
        assert!(d.is_pen_open());

        // User picked capsule and releases Ctrl (Bar is now Summon = true):
        // Release exits selection mode cleanly (HoldEnd) and stays in Summon!
        assert_eq!(
            d.on_key_up(VK_LCONTROL_U32, 1200, true),
            Some(CtrlEvent::HoldEnd {
                cancelled_by_other_key: false
            })
        );
        assert!(!d.is_pen_open());

        // User immediately single-taps Ctrl to exit -> closes cleanly after double-tap debounce!
        assert_eq!(d.on_key_down(VK_LCONTROL_U32, 1500, false), None);
        assert_eq!(d.on_key_up(VK_LCONTROL_U32, 1590, true), None);
        assert_eq!(
            d.poll_hold(1860, true, false),
            Some(CtrlEvent::SingleTapClose)
        );
    }

    #[test]
    fn scenario_typing_unsent_and_deleting_text_with_chords_then_single_ctrl_close_or_hold() {
        let mut d = DoubleCtrlDetector::new(400, 220);

        // Bar is Summon: user types "hi", uses Ctrl+A / Ctrl+C / Ctrl+V / Backspace / Delete
        for (idx, vk) in [0x48u32, 0x49u32, 0x08u32, 0x2Eu32].iter().enumerate() {
            let t = 100 + (idx as u64) * 50;
            assert_eq!(d.on_key_down(*vk, t, false), None);
            assert_eq!(d.on_key_up(*vk, t + 20, true), None);
        }

        // Ctrl+A (select all) + Delete -> MUST NOT close Bar or enter Pen!
        assert_eq!(d.on_key_down(VK_LCONTROL_U32, 500, false), None);
        assert_eq!(d.on_key_down(0x41, 530, false), None); // 'A'
        assert_eq!(d.on_key_up(0x41, 560, true), None);
        assert_eq!(d.on_key_up(VK_LCONTROL_U32, 600, true), None);
        assert_eq!(d.on_key_down(0x2E, 650, false), None); // Delete
        assert_eq!(d.on_key_up(0x2E, 670, true), None);

        // Now after deleting all text: single-Ctrl hold MUST NOT enter selection mode!
        assert_eq!(d.on_key_down(VK_LCONTROL_U32, 1000, false), None);
        assert_eq!(d.poll_hold(1300, true, false), None);
        assert!(!d.is_pen_open());
        assert_eq!(d.on_key_up(VK_LCONTROL_U32, 1350, true), None);

        // Double-Ctrl-Hold ("双击Ctrl不撒手") while Bar is ALREADY OPEN enters selection mode
        // WITHOUT prematurely emitting SingleTapClose on the 1st Ctrl tap (#6a/#13b)!
        assert_eq!(d.on_key_down(VK_LCONTROL_U32, 1500, false), None);
        assert_eq!(d.on_key_up(VK_LCONTROL_U32, 1570, true), None);
        assert_eq!(d.on_key_down(VK_LCONTROL_U32, 1680, false), None);
        assert_eq!(d.poll_hold(1910, true, false), Some(CtrlEvent::HoldStart));
        assert!(d.is_pen_open());
        assert_eq!(
            d.on_key_up(VK_LCONTROL_U32, 2200, true),
            Some(CtrlEvent::HoldEnd {
                cancelled_by_other_key: false
            })
        );

        // And single-tap Ctrl closes cleanly once no 2nd Ctrl arrives!
        assert_eq!(d.on_key_down(VK_LCONTROL_U32, 2600, false), None);
        assert_eq!(d.on_key_up(VK_LCONTROL_U32, 2690, true), None);
        assert_eq!(
            d.poll_hold(2960, true, false),
            Some(CtrlEvent::SingleTapClose)
        );
    }

    #[test]
    fn double_ctrl_never_deadlocks_when_bar_is_pinned_or_already_summoned() {
        let mut d = DoubleCtrlDetector::new(400, 220);

        // Case A: Bar is Pinned (can_single_tap_close == false):
        // Single Ctrl tap does NOT close, and 2nd Ctrl tap within double_tap_ms fires DoubleTapOpen!
        assert_eq!(d.on_key_down(VK_LCONTROL_U32, 100, false), None);
        assert_eq!(d.on_key_up(VK_LCONTROL_U32, 170, false), None);
        assert_eq!(d.on_key_down(VK_LCONTROL_U32, 260, false), None);
        assert_eq!(
            d.on_key_up(VK_LCONTROL_U32, 330, false),
            Some(CtrlEvent::DoubleTapOpen)
        );

        // Case B: Bar is marked summoned & unpinned (can_single_tap_close == true), e.g. covered behind
        // another window: 1st tap defers SingleTapClose and 2nd tap cancels it & fires DoubleTapOpen cleanly!
        assert_eq!(d.on_key_down(VK_LCONTROL_U32, 1000, false), None);
        assert_eq!(d.on_key_up(VK_LCONTROL_U32, 1080, true), None);
        assert_eq!(d.on_key_down(VK_LCONTROL_U32, 1170, false), None);
        assert_eq!(
            d.on_key_up(VK_LCONTROL_U32, 1250, true),
            Some(CtrlEvent::DoubleTapOpen)
        );
    }

    #[test]
    fn scenario_chatterfly_ctrl_alt_and_ctrl_click_never_trigger_close_or_pen() {
        let mut d = DoubleCtrlDetector::new(400, 220);

        // Chatterfly Ctrl+Alt while Bar is Summon -> NEVER closes Bar and NEVER enters Pen!
        assert_eq!(d.on_key_down(VK_LCONTROL_U32, 1000, false), None);
        assert_eq!(d.on_key_down(VK_LMENU.0 as u32, 1020, true), None);
        assert_eq!(d.poll_hold(1500, true, true), None);
        assert!(!d.is_pen_open());
        assert_eq!(d.on_key_up(VK_LMENU.0 as u32, 1600, true), None);
        assert_eq!(d.on_key_up(VK_LCONTROL_U32, 1620, true), None);

        // Lone Alt held forever -> completely ignored
        assert_eq!(d.on_key_down(VK_LMENU.0 as u32, 2000, true), None);
        assert_eq!(d.poll_hold(2600, true, true), None);
        assert!(!d.is_pen_open());
        assert_eq!(d.on_key_up(VK_LMENU.0 as u32, 2700, true), None);

        // Ctrl+Click when Bar is Hidden does not arm double-tap
        d.on_key_down(VK_LCONTROL_U32, 4000, false);
        d.on_non_pen_mouse_button();
        assert_eq!(d.on_key_up(VK_LCONTROL_U32, 4120, false), None);
        d.on_key_down(VK_LCONTROL_U32, 4200, false);
        assert_eq!(d.on_key_up(VK_LCONTROL_U32, 4260, false), None);
    }

    #[test]
    fn fast_click_outside_opens_pen_only_on_second_ctrl_never_first_ctrl() {
        let mut d = DoubleCtrlDetector::new(400, 220);
        // Second Ctrl fast click (Double-Ctrl-Hold) -> opens pen
        d.on_key_down(VK_LCONTROL_U32, 100, false);
        d.on_key_up(VK_LCONTROL_U32, 160, false);
        d.on_key_down(VK_LCONTROL_U32, 260, false);
        assert!(d.force_open_on_click(false));
        assert!(d.is_pen_open());
        assert_eq!(
            d.on_key_up(VK_LCONTROL_U32, 500, true),
            Some(CtrlEvent::HoldEnd {
                cancelled_by_other_key: false
            })
        );

        // First Ctrl fast click MUST NEVER open pen even when Bar is Summon!
        d.on_key_down(VK_LCONTROL_U32, 1000, false);
        assert!(!d.force_open_on_click(true));
        assert!(!d.is_pen_open());
        d.on_non_pen_mouse_button();
        assert_eq!(d.on_key_up(VK_LCONTROL_U32, 1200, true), None);
    }

    #[test]
    fn force_release_ctrl_exits_pen_mode_if_keyup_was_dropped() {
        let mut d = DoubleCtrlDetector::new(400, 220);
        d.on_key_down(VK_LCONTROL_U32, 100, false);
        d.on_key_up(VK_LCONTROL_U32, 160, false);
        d.on_key_down(VK_LCONTROL_U32, 260, false);
        assert_eq!(d.poll_hold(500, false, false), Some(CtrlEvent::HoldStart));
        assert!(d.is_pen_open());

        assert_eq!(
            d.force_release_ctrl(),
            Some(CtrlEvent::HoldEnd {
                cancelled_by_other_key: false
            })
        );
        assert!(!d.is_pen_open());
    }

    #[test]
    fn classifies_pen_tap_vs_freehand_stroke() {
        assert!(classify_tap_or_stroke(16, 120));
        assert!(classify_tap_or_stroke(16, 350)); // deliberate slow click without dragging stays Tap
        assert!(!classify_tap_or_stroke(144, 120));
        assert!(!classify_tap_or_stroke(144, 300));
    }

    #[test]
    fn hook_watchdog_triggers_only_when_cursor_moves_with_zero_hook_events() {
        // Cursor stationary -> no reinstall
        assert!(!should_trigger_hook_watchdog((500, 500), (505, 504), 10, 10, 1000, 0));
        // Cursor moved AND WH_MOUSE_LL events incremented -> healthy, no reinstall
        assert!(!should_trigger_hook_watchdog((500, 500), (620, 540), 10, 14, 1000, 0));
        // Cursor moved >= 20px with 0 new WH_MOUSE_LL events -> trigger self-heal!
        assert!(should_trigger_hook_watchdog((500, 500), (620, 540), 10, 10, 1000, 0));
        // Inside 3000ms cooldown -> throttled
        assert!(!should_trigger_hook_watchdog((620, 540), (800, 600), 10, 10, 2500, 1000));
        // After 3000ms cooldown -> allowed again
        assert!(should_trigger_hook_watchdog((620, 540), (800, 600), 10, 10, 4000, 1000));
    }

    #[test]
    fn simultaneous_ctrl_alt_with_os_lag_and_fast_release_never_closes_or_opens_pen() {
        let mut d = DoubleCtrlDetector::new(400, 220);

        // Case 1: Alt lands 2ms before Ctrl, and GetAsyncKeyState(Alt) lags (returns false!)
        assert_eq!(d.on_key_down(VK_MENU.0 as u32, 1000, false), None);
        d.prune_released_keys(1002, |_| false); // Must NOT wipe freshly-pressed Alt (< 120ms)!
        assert_eq!(d.on_key_down(VK_LCONTROL_U32, 1002, false), None);
        assert_eq!(d.poll_hold(1300, true, false), None); // Never opens Pen!
        assert!(!d.is_pen_open());
        assert_eq!(d.on_key_up(VK_MENU.0 as u32, 1320, true), None);
        assert_eq!(d.on_key_up(VK_LCONTROL_U32, 1325, true), None); // Never closes Bar!

        // Case 2: Quick Ctrl+Alt tap (< 120ms) while Bar is Summon where Alt releases 5ms before Ctrl
        assert_eq!(d.on_key_down(VK_LCONTROL_U32, 2000, false), None);
        assert_eq!(d.on_key_down(VK_MENU.0 as u32, 2015, false), None);
        assert_eq!(d.on_key_up(VK_MENU.0 as u32, 2090, true), None);
        assert_eq!(d.on_key_up(VK_LCONTROL_U32, 2095, true), None); // Never fires SingleTapClose!

        // Case 3: Double-Ctrl-Hold enters Pen, then pressing Alt cancels silently
        assert_eq!(d.on_key_down(VK_LCONTROL_U32, 3000, false), None);
        assert_eq!(d.on_key_up(VK_LCONTROL_U32, 3060, false), None);
        assert_eq!(d.on_key_down(VK_LCONTROL_U32, 3150, false), None);
        assert_eq!(d.poll_hold(3390, false, false), Some(CtrlEvent::HoldStart));
        assert!(d.is_pen_open());
        assert_eq!(
            d.on_key_down(VK_MENU.0 as u32, 3410, true),
            Some(CtrlEvent::HoldEnd {
                cancelled_by_other_key: true
            })
        );
        assert!(!d.is_pen_open());
        assert_eq!(d.on_key_up(VK_MENU.0 as u32, 4000, true), None);
        assert_eq!(d.on_key_up(VK_LCONTROL_U32, 4010, true), None);
    }

    #[test]
    fn right_click_vs_red_scribble_threshold_is_strictly_8dip() {
        // 100% DPI (1.0x): 8dip = 8px (dist² = 64)
        assert!(classify_right_click_or_stroke(0));
        assert!(classify_right_click_or_stroke(36)); // 6px stays short-click
        assert!(classify_right_click_or_stroke(63)); // < 8px
        assert!(!classify_right_click_or_stroke(64)); // 8px exact -> red doodle
        assert!(!classify_right_click_or_stroke(100)); // 10px

        // 4K 200% DPI (2.0x): 8dip = 16px (dist² = 256) — 6px hand tremor never mis-triggers red doodle!
        assert!(classify_right_click_or_stroke_scaled(36, 2.0)); // 6px (3dip)
        assert!(classify_right_click_or_stroke_scaled(255, 2.0)); // < 16px
        assert!(!classify_right_click_or_stroke_scaled(256, 2.0)); // 16px exact -> red doodle
    }

    #[test]
    fn left_and_right_8dip_click_drag_boundaries_never_tear_across_dpis() {
        let cases: &[(f64, i64)] = &[
            (1.0, 64),   // 8px
            (1.25, 100), // 10px
            (1.5, 144),  // 12px
            (2.0, 256),  // 16px
        ];
        for &(scale, exact_sq) in cases {
            assert_eq!(pen_drag_threshold_px_sq(scale), exact_sq);
            // Strictly below 8dip: no drag preview, Left is Tap, Right is Short-Click
            let below = exact_sq - 1;
            assert!(!should_emit_pen_drag(below, scale));
            assert!(classify_tap_or_stroke_scaled(below, 120, scale));
            assert!(classify_tap_or_stroke_scaled(below, 500, scale));
            assert!(classify_right_click_or_stroke_scaled(below, scale));

            // At or above 8dip: live drag preview fires AND Left/Right both commit as Stroke (0 tear!)
            for d2 in [exact_sq, exact_sq + 1, exact_sq * 2] {
                assert!(should_emit_pen_drag(d2, scale));
                assert!(!classify_tap_or_stroke_scaled(d2, 120, scale));
                assert!(!classify_right_click_or_stroke_scaled(d2, scale));
            }
        }
    }

    #[test]
    fn effective_ctrl_survives_synthetic_strip_and_exits_on_physical_release() {
        // Normal mode (no proxy suppression): mirrors OS GetAsyncKeyState directly
        assert!(resolve_effective_ctrl_down(true, false, false));
        assert!(!resolve_effective_ctrl_down(false, false, false));

        // While MMB/Wheel/RMB proxy stripped OS Ctrl UP: OS reports false, effective stays true!
        assert!(resolve_effective_ctrl_down(false, true, false));

        // If hardware keyboard Raw Input reports physical Ctrl released during proxy: immediately false!
        assert!(!resolve_effective_ctrl_down(false, true, true));
        assert!(!resolve_effective_ctrl_down(true, true, true));
    }

    #[test]
    fn double_tap_open_suppresses_immediate_bounce_single_tap_close_but_allows_later_close() {
        let mut d = DoubleCtrlDetector::new(400, 220);

        // Double-tap Ctrl opens the bar at t = 1180ms
        assert_eq!(d.on_key_down(VK_LCONTROL_U32, 1000, false), None);
        assert_eq!(d.on_key_up(VK_LCONTROL_U32, 1050, false), None);
        assert_eq!(d.on_key_down(VK_LCONTROL_U32, 1130, false), None);
        assert_eq!(
            d.on_key_up(VK_LCONTROL_U32, 1180, false),
            Some(CtrlEvent::DoubleTapOpen)
        );

        // Mechanical switch bounce / 3rd tap 120ms later (< 350ms guard) MUST NOT close the bar!
        assert_eq!(d.on_key_down(VK_LCONTROL_U32, 1260, false), None);
        assert_eq!(d.on_key_up(VK_LCONTROL_U32, 1300, true), None);
        assert_eq!(d.poll_hold(1650, true, false), None);

        // Deliberate single tap after guard expires (> 350ms, and outside double_tap_ms) cleanly closes!
        assert_eq!(d.on_key_down(VK_LCONTROL_U32, 1800, false), None);
        assert_eq!(d.on_key_up(VK_LCONTROL_U32, 1860, true), None);
        assert_eq!(
            d.poll_hold(2130, true, false),
            Some(CtrlEvent::SingleTapClose)
        );
    }

    #[test]
    fn wheel_zoom_interception_triggers_in_pick_mode_and_preserves_single_ctrl_zoom() {
        // Active Selection Mode -> always intercept Ctrl+Wheel
        assert!(should_intercept_wheel_in_pick_mode(true, true, false));
        // Immediate double-Ctrl hold (before hold_ms completes) -> also intercept
        assert!(should_intercept_wheel_in_pick_mode(false, true, true));
        // Normal single-Ctrl + Wheel outside Pick Mode -> untouched (native browser zoom!)
        assert!(!should_intercept_wheel_in_pick_mode(false, true, false));
        // No Ctrl held -> untouched
        assert!(!should_intercept_wheel_in_pick_mode(true, false, false));

        // Remote desktop generic VK_CONTROL fallback
        assert_eq!(resolve_ctrl_mask_for_suppression(true, false, true), CTRL_MASK_LEFT);
        assert_eq!(resolve_ctrl_mask_for_suppression(false, true, true), CTRL_MASK_RIGHT);
        assert_eq!(resolve_ctrl_mask_for_suppression(false, false, true), CTRL_MASK_LEFT);
        assert_eq!(resolve_ctrl_mask_for_suppression(false, false, false), 0);

        // Synthetic Ctrl UP tracker distinguishes own SendInput from remote-desktop release
        let tracker = SyntheticCtrlUpTracker::default();
        tracker.record(1, 1000);
        assert!(tracker.consume_if_expected(1010));
        assert!(!tracker.consume_if_expected(1015)); // second UP is genuine remote release!
        tracker.record(1, 2000);
        assert!(!tracker.consume_if_expected(2100)); // expired -> genuine release!
    }
}
