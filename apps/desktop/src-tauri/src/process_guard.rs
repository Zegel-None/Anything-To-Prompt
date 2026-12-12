use std::collections::HashSet;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, PostMessageW, WM_CLOSE,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CleanupAction {
    Ignore,
    KeepSelfOrAncestor,
    KeepLiveSidecar,
    KeepTransientCli,
    KillResidualBar,
    KillResidualBroker,
    KillOrphanSidecar,
}

impl CleanupAction {
    pub fn should_kill(self) -> bool {
        matches!(
            self,
            Self::KillResidualBar | Self::KillResidualBroker | Self::KillOrphanSidecar
        )
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CleanupReport {
    pub killed_bar: usize,
    pub killed_broker: usize,
    pub killed_orphan_sidecar: usize,
    pub killed_webview: usize,
    pub kept_live_sidecar: usize,
}

impl CleanupReport {
    pub fn total_killed(&self) -> usize {
        self.killed_bar + self.killed_broker + self.killed_orphan_sidecar + self.killed_webview
    }
}

/// Matches both the canonical binary name (`anything-to-prompt.exe`) and NTFS-renamed
/// atomic-update backups (`anything-to-prompt.exe.old.<ts>`, `anything-to-prompt.old.<ts>.exe`)
/// whose live process image name changes on Windows immediately after atomic hot-replace.
pub fn is_our_exe_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    lower == "anything-to-prompt.exe"
        || lower.starts_with("anything-to-prompt.exe.old")
        || (lower.starts_with("anything-to-prompt.old") && lower.ends_with(".exe"))
}

/// Pure classifier deciding whether another process should be terminated when the user
/// directly double-clicks `anything-to-prompt.exe` to start a fresh instance.
///
/// Rules:
/// - Never kill self or our immediate launcher ancestor chain (e.g., UAC relaunch parent).
/// - Preserve live `--mcp-sidecar` / `--antigravity-sidecar` whose parent IDE is still alive,
///   so active Antigravity / Claude Code / Codex MCP sessions are not disrupted; kill orphaned
///   sidecars whose parent IDE has already exited.
/// - Preserve transient one-shot CLI relays (`--hook-event`, `--install-plugins`, `--uninstall-plugins`).
/// - Kill all residual Bar instances (including atomic-update `.exe.old.*` instances) and residual
///   `--broker` helpers so stuck/old/trapped instances release the single-instance mutex, named pipe,
///   and WebView2 profile cleanly.
pub fn classify_candidate_process(
    pid: u32,
    self_pid: u32,
    ancestor_pids: &[u32],
    exe_name: &str,
    cmd_args: &[String],
    parent_alive: bool,
) -> CleanupAction {
    if pid == self_pid || ancestor_pids.contains(&pid) {
        return CleanupAction::KeepSelfOrAncestor;
    }
    if !is_our_exe_name(exe_name) {
        return CleanupAction::Ignore;
    }

    let flags: Vec<String> = cmd_args
        .iter()
        .skip(1)
        .map(|s| s.trim().to_ascii_lowercase())
        .collect();

    if flags
        .iter()
        .any(|f| f == "--mcp-sidecar" || f == "--antigravity-sidecar")
    {
        return if parent_alive {
            CleanupAction::KeepLiveSidecar
        } else {
            CleanupAction::KillOrphanSidecar
        };
    }

    if flags.iter().any(|f| {
        f == "--hook-event"
            || f == "--install-plugins"
            || f == "--uninstall-plugins"
            || f == "--quit-existing"
    }) {
        return CleanupAction::KeepTransientCli;
    }

    if flags.iter().any(|f| f == "--broker") {
        return CleanupAction::KillResidualBroker;
    }

    CleanupAction::KillResidualBar
}

/// Pure classifier deciding whether a `msedgewebview2.exe` process belongs to an old or
/// crashed Anything-to-Prompt instance and should be terminated to release profile locks.
///
/// Rules:
/// - Only targets `msedgewebview2.exe`; unrelated browsers/apps are never touched.
/// - Never targets any WebView2 whose parent PID is in `protected_bar_pids`.
/// - Targets WebView2 children of a Bar PID that was just terminated (`killed_bar_pids`),
///   OR orphaned WebView2 processes whose normalized command line contains
///   `anythingtoprompt\webview` (e.g., left behind after a prior Bar crash).
pub fn should_kill_webview_process(
    proc_name: &str,
    cmd_args: &[String],
    parent_pid: Option<u32>,
    killed_bar_pids: &HashSet<u32>,
    protected_bar_pids: &HashSet<u32>,
) -> bool {
    if !proc_name.trim().eq_ignore_ascii_case("msedgewebview2.exe") {
        return false;
    }
    if let Some(ppid) = parent_pid {
        if protected_bar_pids.contains(&ppid) {
            return false;
        }
        if killed_bar_pids.contains(&ppid) {
            return true;
        }
    }
    let normalized_cmd = cmd_args
        .join(" ")
        .replace('/', "\\")
        .to_ascii_lowercase();
    normalized_cmd.contains(r"anythingtoprompt\webview")
}

struct EnumCloseContext<'a> {
    target_pids: &'a HashSet<u32>,
    hwnds: Vec<HWND>,
}

unsafe extern "system" fn collect_hwnds_for_pids(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam.0 as *mut EnumCloseContext<'_>);
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid != 0 && ctx.target_pids.contains(&pid) {
        ctx.hwnds.push(hwnd);
    }
    BOOL(1)
}

fn post_wm_close_to_pids(target_pids: &HashSet<u32>) -> usize {
    if target_pids.is_empty() {
        return 0;
    }
    let mut ctx = EnumCloseContext {
        target_pids,
        hwnds: Vec::new(),
    };
    let _ = unsafe {
        EnumWindows(
            Some(collect_hwnds_for_pids),
            LPARAM(&mut ctx as *mut EnumCloseContext<'_> as isize),
        )
    };
    let mut posted = 0usize;
    for hwnd in ctx.hwnds {
        if unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) }.is_ok() {
            posted += 1;
        }
    }
    posted
}

fn run_taskkill(pid: u32, kill_tree: bool) -> bool {
    let pid_str = pid.to_string();
    let mut cmd = Command::new("taskkill.exe");
    if kill_tree {
        cmd.args(["/F", "/T", "/PID", &pid_str]);
    } else {
        cmd.args(["/F", "/PID", &pid_str]);
    }
    cmd.creation_flags(CREATE_NO_WINDOW.0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn record_killed_action(report: &mut CleanupReport, action: CleanupAction) {
    match action {
        CleanupAction::KillResidualBar => report.killed_bar += 1,
        CleanupAction::KillResidualBroker => report.killed_broker += 1,
        CleanupAction::KillOrphanSidecar => report.killed_orphan_sidecar += 1,
        _ => {}
    }
}

/// Enumerates and cleanly terminates residual `anything-to-prompt.exe` Bar/broker/orphan-sidecar
/// processes in three stages before the fresh instance initializes:
/// 1. Politely posts `WM_CLOSE` to residual Bar windows (waiting up to 350ms) so responsive
///    instances exit via `RunEvent::Exit`, cleanly removing tray icons and releasing WebView2.
/// 2. Force-kills remaining stuck Bar/broker/orphan-sidecar processes with `proc_.kill()` and
///    `taskkill.exe /F /T /PID` fallback (waiting up to 2000ms total).
/// 3. Unconditionally sweeps orphaned `msedgewebview2.exe` processes holding
///    `AnythingToPrompt\webview` locks (waiting up to 1000ms) and removes stale `.old.*` binaries.
pub fn cleanup_stale_processes_on_direct_launch(extra_protected_pid: Option<u32>) -> CleanupReport {
    let mut report = CleanupReport::default();
    let self_pid_u32 = std::process::id();
    let self_pid = Pid::from_u32(self_pid_u32);

    let Ok(mut sys) = System::new() else {
        return report;
    };
    let refresh_kind = ProcessRefreshKind::nothing()
        .with_cmd(UpdateKind::Always)
        .with_exe(UpdateKind::Always);
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, refresh_kind);

    // Collect self, up to 4 ancestor PIDs, and optional UAC relaunch parent PID so a relaunched
    // elevated child never kills its exiting medium-integrity bootstrap parent.
    let mut protected_pids: HashSet<u32> = HashSet::new();
    protected_pids.insert(self_pid_u32);
    let mut ancestor_pids = Vec::new();
    let mut cursor = sys.process(self_pid).and_then(|p| p.parent());
    for _ in 0..4 {
        let Some(anc) = cursor else {
            break;
        };
        let anc_u32 = anc.as_u32();
        protected_pids.insert(anc_u32);
        ancestor_pids.push(anc_u32);
        cursor = sys.process(anc).and_then(|p| p.parent());
    }
    if let Some(extra) = extra_protected_pid {
        if extra != 0 {
            protected_pids.insert(extra);
            if !ancestor_pids.contains(&extra) {
                ancestor_pids.push(extra);
            }
        }
    }

    let mut targets: Vec<(Pid, CleanupAction)> = Vec::new();
    for (&pid, proc_) in sys.processes() {
        let proc_name = proc_.name().to_string_lossy().to_string();
        let exe_file_name = proc_
            .exe()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let effective_name = if is_our_exe_name(&proc_name) {
            proc_name
        } else if !exe_file_name.is_empty() {
            exe_file_name
        } else {
            proc_name
        };

        let cmd_args: Vec<String> = proc_
            .cmd()
            .iter()
            .map(|s| s.to_string_lossy().to_string())
            .collect();

        let parent_alive = proc_
            .parent()
            .map(|ppid| sys.process(ppid).is_some())
            .unwrap_or(false);

        let action = classify_candidate_process(
            pid.as_u32(),
            self_pid_u32,
            &ancestor_pids,
            &effective_name,
            &cmd_args,
            parent_alive,
        );

        match action {
            CleanupAction::KeepLiveSidecar => {
                report.kept_live_sidecar += 1;
            }
            a if a.should_kill() => {
                targets.push((pid, a));
            }
            _ => {}
        }
    }

    let mut killed_bar_pids: HashSet<u32> = HashSet::new();

    if !targets.is_empty() {
        // Stage 1: Polite WM_CLOSE to residual Bar windows so responsive instances remove
        // their system tray icon cleanly (preventing ghost tray icons) and close WebView2.
        let bar_targets: Vec<Pid> = targets
            .iter()
            .filter_map(|(pid, action)| {
                (*action == CleanupAction::KillResidualBar).then_some(*pid)
            })
            .collect();
        let bar_target_u32s: HashSet<u32> = bar_targets.iter().map(|p| p.as_u32()).collect();

        let mut remaining_targets = targets;
        if !bar_targets.is_empty() {
            let posted = post_wm_close_to_pids(&bar_target_u32s);
            if posted > 0 {
                let graceful_deadline = Instant::now() + Duration::from_millis(350);
                while Instant::now() < graceful_deadline {
                    std::thread::sleep(Duration::from_millis(35));
                    sys.refresh_processes_specifics(
                        ProcessesToUpdate::Some(&bar_targets),
                        true,
                        ProcessRefreshKind::nothing(),
                    );
                    if bar_targets.iter().all(|pid| sys.process(*pid).is_none()) {
                        break;
                    }
                }
                let all_target_pids: Vec<Pid> =
                    remaining_targets.iter().map(|(pid, _)| *pid).collect();
                sys.refresh_processes_specifics(
                    ProcessesToUpdate::Some(&all_target_pids),
                    true,
                    ProcessRefreshKind::nothing(),
                );
                let mut still_alive = Vec::with_capacity(remaining_targets.len());
                for (pid, action) in remaining_targets {
                    if sys.process(pid).is_none() {
                        if action == CleanupAction::KillResidualBar {
                            killed_bar_pids.insert(pid.as_u32());
                        }
                        record_killed_action(&mut report, action);
                    } else {
                        still_alive.push((pid, action));
                    }
                }
                remaining_targets = still_alive;
            }
        }

        // Stage 2: Force-kill still-alive residual targets with `proc_.kill()` and
        // `taskkill.exe /F /T /PID` fallback if immediate kill fails or process survives >250ms.
        if !remaining_targets.is_empty() {
            let stage2_start = Instant::now();
            let total_deadline = stage2_start + Duration::from_millis(2000);
            let stage2_pids: Vec<Pid> = remaining_targets.iter().map(|(pid, _)| *pid).collect();
            let mut taskkilled: HashSet<Pid> = HashSet::new();

            for &(pid, action) in &remaining_targets {
                if action == CleanupAction::KillResidualBar {
                    killed_bar_pids.insert(pid.as_u32());
                }
                let killed_ok = sys.process(pid).map(|p| p.kill()).unwrap_or(false);
                if !killed_ok && taskkilled.insert(pid) {
                    run_taskkill(pid.as_u32(), true);
                }
            }

            let fast_deadline = (Instant::now() + Duration::from_millis(250)).min(total_deadline);
            while Instant::now() < fast_deadline {
                sys.refresh_processes_specifics(
                    ProcessesToUpdate::Some(&stage2_pids),
                    true,
                    ProcessRefreshKind::nothing(),
                );
                if stage2_pids.iter().all(|pid| sys.process(*pid).is_none()) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(35));
            }

            sys.refresh_processes_specifics(
                ProcessesToUpdate::Some(&stage2_pids),
                true,
                ProcessRefreshKind::nothing(),
            );
            for &pid in &stage2_pids {
                if sys.process(pid).is_some() && taskkilled.insert(pid) {
                    run_taskkill(pid.as_u32(), true);
                }
            }

            while Instant::now() < total_deadline {
                sys.refresh_processes_specifics(
                    ProcessesToUpdate::Some(&stage2_pids),
                    true,
                    ProcessRefreshKind::nothing(),
                );
                if stage2_pids.iter().all(|pid| sys.process(*pid).is_none()) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(40));
            }

            sys.refresh_processes_specifics(
                ProcessesToUpdate::Some(&stage2_pids),
                true,
                ProcessRefreshKind::nothing(),
            );
            for &(pid, action) in &remaining_targets {
                if sys.process(pid).is_none() {
                    record_killed_action(&mut report, action);
                }
            }
        }
    }

    // Stage 3: Unconditionally sweep orphaned `msedgewebview2.exe` processes holding locks on
    // `%LOCALAPPDATA%\AnythingToPrompt\webview\strip-*` (even when `targets` was empty because
    // a previous Bar instance crashed without cleaning up its WebView2 browser tree).
    if !killed_bar_pids.is_empty() {
        std::thread::sleep(Duration::from_millis(150));
    }
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_cmd(UpdateKind::Always),
    );
    let mut wv_targets: Vec<Pid> = Vec::new();
    for (&pid, proc_) in sys.processes() {
        let proc_name = proc_.name().to_string_lossy().to_string();
        let cmd_args: Vec<String> = proc_
            .cmd()
            .iter()
            .map(|s| s.to_string_lossy().to_string())
            .collect();
        let parent_pid = proc_.parent().map(|p| p.as_u32());
        if should_kill_webview_process(
            &proc_name,
            &cmd_args,
            parent_pid,
            &killed_bar_pids,
            &protected_pids,
        ) {
            wv_targets.push(pid);
        }
    }

    if !wv_targets.is_empty() {
        let wv_deadline = Instant::now() + Duration::from_millis(1000);
        let mut wv_taskkilled: HashSet<Pid> = HashSet::new();

        for &pid in &wv_targets {
            let killed_ok = sys.process(pid).map(|p| p.kill()).unwrap_or(false);
            if !killed_ok && wv_taskkilled.insert(pid) {
                run_taskkill(pid.as_u32(), false);
            }
        }

        let wv_fast_deadline = (Instant::now() + Duration::from_millis(250)).min(wv_deadline);
        while Instant::now() < wv_fast_deadline {
            sys.refresh_processes_specifics(
                ProcessesToUpdate::Some(&wv_targets),
                true,
                ProcessRefreshKind::nothing(),
            );
            if wv_targets.iter().all(|pid| sys.process(*pid).is_none()) {
                break;
            }
            std::thread::sleep(Duration::from_millis(30));
        }

        sys.refresh_processes_specifics(
            ProcessesToUpdate::Some(&wv_targets),
            true,
            ProcessRefreshKind::nothing(),
        );
        for &pid in &wv_targets {
            if sys.process(pid).is_some() && wv_taskkilled.insert(pid) {
                run_taskkill(pid.as_u32(), false);
            }
        }

        while Instant::now() < wv_deadline {
            sys.refresh_processes_specifics(
                ProcessesToUpdate::Some(&wv_targets),
                true,
                ProcessRefreshKind::nothing(),
            );
            if wv_targets.iter().all(|pid| sys.process(*pid).is_none()) {
                break;
            }
            std::thread::sleep(Duration::from_millis(30));
        }

        sys.refresh_processes_specifics(
            ProcessesToUpdate::Some(&wv_targets),
            true,
            ProcessRefreshKind::nothing(),
        );
        report.killed_webview = wv_targets
            .iter()
            .filter(|pid| sys.process(**pid).is_none())
            .count();
    }

    // Best-effort cleanup of stale atomic-replace `.old.*` binaries (runs unconditionally even
    // when no live residual processes were found).
    for dir in [
        crate::config::AppConfig::local_data_dir(),
        crate::config::AppConfig::local_data_dir().join("bin"),
    ] {
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for ent in entries.flatten() {
                let name = ent.file_name().to_string_lossy().to_ascii_lowercase();
                if name.starts_with("anything-to-prompt.exe.old")
                    || (name.starts_with("anything-to-prompt.old") && name.ends_with(".exe"))
                {
                    let _ = std::fs::remove_file(ent.path());
                }
            }
        }
    }

    report
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|v| (*v).to_string()).collect()
    }

    #[test]
    fn classifies_bar_broker_live_sidecar_and_orphan_sidecar_accurately() {
        // Self & ancestor are always protected
        assert_eq!(
            classify_candidate_process(100, 100, &[90], "anything-to-prompt.exe", &s(&["a.exe"]), true),
            CleanupAction::KeepSelfOrAncestor
        );
        assert_eq!(
            classify_candidate_process(90, 100, &[90], "anything-to-prompt.exe", &s(&["a.exe"]), true),
            CleanupAction::KeepSelfOrAncestor
        );

        // Unrelated processes are ignored
        assert_eq!(
            classify_candidate_process(200, 100, &[90], "explorer.exe", &s(&["explorer.exe"]), true),
            CleanupAction::Ignore
        );

        // Previous Bar instances (plain, elevated-relaunch, or ensure-running) are killed
        assert_eq!(
            classify_candidate_process(301, 100, &[90], "anything-to-prompt.exe", &s(&["anything-to-prompt.exe"]), true),
            CleanupAction::KillResidualBar
        );
        assert_eq!(
            classify_candidate_process(
                302,
                100,
                &[90],
                "Anything-To-Prompt.EXE",
                &s(&["anything-to-prompt.exe", "--ensure-running", "--launched-by", "antigravity"]),
                true
            ),
            CleanupAction::KillResidualBar
        );

        // Atomic-update renamed `.exe.old.*` Bar instances MUST also be detected and killed!
        assert_eq!(
            classify_candidate_process(
                304,
                100,
                &[90],
                "anything-to-prompt.exe.old.1795656760682",
                &s(&["anything-to-prompt.exe"]),
                true
            ),
            CleanupAction::KillResidualBar
        );
        assert_eq!(
            classify_candidate_process(
                305,
                100,
                &[90],
                "anything-to-prompt.old.1795606382.exe",
                &s(&["anything-to-prompt.exe"]),
                true
            ),
            CleanupAction::KillResidualBar
        );

        // Residual broker children are killed
        assert_eq!(
            classify_candidate_process(
                303,
                100,
                &[90],
                "anything-to-prompt.exe",
                &s(&["anything-to-prompt.exe", "--broker", r"\\.\pipe\atp-broker-1"]),
                false
            ),
            CleanupAction::KillResidualBroker
        );

        // Live sidecars owned by a running IDE are preserved; orphaned sidecars are killed
        assert_eq!(
            classify_candidate_process(
                401,
                100,
                &[90],
                "anything-to-prompt.exe",
                &s(&["anything-to-prompt.exe", "--mcp-sidecar", "--harness", "antigravity"]),
                true
            ),
            CleanupAction::KeepLiveSidecar
        );
        assert_eq!(
            classify_candidate_process(
                402,
                100,
                &[90],
                "anything-to-prompt.exe",
                &s(&["anything-to-prompt.exe", "--antigravity-sidecar"]),
                false
            ),
            CleanupAction::KillOrphanSidecar
        );

        // Transient hook relays & quit-existing CLI invocations are untouched
        assert_eq!(
            classify_candidate_process(
                501,
                100,
                &[90],
                "anything-to-prompt.exe",
                &s(&["anything-to-prompt.exe", "--hook-event", "antigravity"]),
                true
            ),
            CleanupAction::KeepTransientCli
        );
        assert_eq!(
            classify_candidate_process(
                502,
                100,
                &[90],
                "anything-to-prompt.exe",
                &s(&["anything-to-prompt.exe", "--quit-existing"]),
                true
            ),
            CleanupAction::KeepTransientCli
        );
    }

    #[test]
    fn should_kill_webview_process_covers_killed_bar_orphan_unrelated_and_protected() {
        let killed: HashSet<u32> = [301].into_iter().collect();
        let protected: HashSet<u32> = [100, 90].into_iter().collect();

        // 1. Direct child of a Bar process that was just killed -> kill even without path arg
        assert!(should_kill_webview_process(
            "msedgewebview2.exe",
            &s(&["msedgewebview2.exe", "--type=renderer"]),
            Some(301),
            &killed,
            &protected,
        ));

        // 2. Crashed-Bar orphan holding AnythingToPrompt\webview\strip-admin (empty killed set)
        let empty_killed: HashSet<u32> = HashSet::new();
        assert!(should_kill_webview_process(
            "MSEdgeWebView2.EXE",
            &s(&[
                "msedgewebview2.exe",
                r"--user-data-dir=C:\Users\tester\AppData\Local\AnythingToPrompt\webview\strip-admin",
            ]),
            Some(9999),
            &empty_killed,
            &protected,
        ));
        // Forward slashes and missing parent PID also match after normalization
        assert!(should_kill_webview_process(
            "msedgewebview2.exe",
            &s(&[
                "msedgewebview2.exe",
                "--user-data-dir",
                "C:/Users/tester/AppData/Local/AnythingToPrompt/webview/strip-user",
            ]),
            None,
            &empty_killed,
            &protected,
        ));

        // 3. Unrelated Edge WebView2 & non-WebView2 processes must NEVER be killed
        assert!(!should_kill_webview_process(
            "msedgewebview2.exe",
            &s(&[
                "msedgewebview2.exe",
                r"--user-data-dir=C:\Users\tester\AppData\Local\Microsoft\Teams\EBWebView",
            ]),
            Some(8888),
            &killed,
            &protected,
        ));
        assert!(!should_kill_webview_process(
            "msedge.exe",
            &s(&[
                "msedge.exe",
                r"--user-data-dir=C:\Users\tester\AppData\Local\AnythingToPrompt\webview\strip-admin",
            ]),
            Some(301),
            &killed,
            &protected,
        ));

        // 4. WebView2 owned by a currently protected parent PID is preserved
        assert!(!should_kill_webview_process(
            "msedgewebview2.exe",
            &s(&[
                "msedgewebview2.exe",
                r"--user-data-dir=C:\Users\tester\AppData\Local\AnythingToPrompt\webview\strip-admin",
            ]),
            Some(100),
            &killed,
            &protected,
        ));
        assert!(!should_kill_webview_process(
            "msedgewebview2.exe",
            &s(&[
                "msedgewebview2.exe",
                r"--user-data-dir=C:\Users\tester\AppData\Local\AnythingToPrompt\webview\strip-user",
            ]),
            Some(90),
            &killed,
            &protected,
        ));
    }
}
