//! Shared Win32 utility helpers — single canonical owner for UTF-16 conversion,
//! NUL-safe window title reads, and current-user SID lookup.

use std::os::windows::io::AsRawHandle;
use std::path::{Component, Path, PathBuf};
use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, HWND, LocalFree};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, CREATE_NO_WINDOW,
    PROCESS_SET_QUOTA, PROCESS_TERMINATE,
};
use windows::Win32::UI::WindowsAndMessaging::{GetWindowTextLengthW, GetWindowTextW};

/// Encodes a Rust `&str` as a NUL-terminated UTF-16 `Vec<u16>` (stripping any embedded NULs).
pub fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16()
        .filter(|&u| u != 0)
        .chain(std::iter::once(0))
        .collect()
}

/// Reads a Win32 window's title text safely, truncating at the first embedded NUL.
pub fn window_title_text(hwnd: HWND) -> String {
    if hwnd.0.is_null() {
        return String::new();
    }
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return String::new();
    }
    let cap = (len as usize).min(512) + 1;
    let mut buf = vec![0u16; cap];
    let got = unsafe { GetWindowTextW(hwnd, &mut buf) }.max(0) as usize;
    let slice = &buf[..got.min(buf.len())];
    let nul_pos = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    String::from_utf16_lossy(&slice[..nul_pos])
}

/// Returns the number of `usize`-aligned words needed to hold `byte_len` bytes.
fn aligned_usize_words_for_bytes(byte_len: usize) -> usize {
    byte_len.div_ceil(std::mem::size_of::<usize>())
}

/// Returns the current Windows user's SID string (e.g. `S-1-5-21-...`) for per-user pipe ACLs.
pub fn current_user_sid_string() -> Option<String> {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return None;
        }
        let mut needed = 0u32;
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut needed);
        if (needed as usize) < std::mem::size_of::<TOKEN_USER>() {
            let _ = CloseHandle(token);
            return None;
        }
        // Allocate `usize`-aligned storage so casting to `*const TOKEN_USER` never violates alignment.
        let word_count = aligned_usize_words_for_bytes(needed as usize);
        let mut buf = vec![0usize; word_count];
        let buf_bytes = (buf.len() * std::mem::size_of::<usize>()) as u32;
        let ok = GetTokenInformation(
            token,
            TokenUser,
            Some(buf.as_mut_ptr() as *mut _),
            buf_bytes,
            &mut needed,
        )
        .is_ok();
        let _ = CloseHandle(token);
        if !ok || (needed as usize) < std::mem::size_of::<TOKEN_USER>() {
            return None;
        }
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut sid_ptr = PWSTR::null();
        if ConvertSidToStringSidW(user.User.Sid, &mut sid_ptr).is_err() || sid_ptr.0.is_null() {
            return None;
        }
        let mut len = 0usize;
        while *sid_ptr.0.add(len) != 0 {
            len += 1;
        }
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(sid_ptr.0, len));
        let _ = LocalFree(Some(HLOCAL(sid_ptr.0 as *mut _)));
        Some(s)
    }
}

/// Returns `true` if `p` is a safe local path without UNC (`\\` / `//`), Win32 device (`\\.\`, `\\?\`),
/// embedded NUL bytes, or `..` parent traversal segments.
pub fn is_safe_local_non_unc_path(p: &Path) -> bool {
    let raw = p.to_string_lossy();
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return false;
    }
    if trimmed.starts_with(r"\\") || trimmed.starts_with("//") {
        return false;
    }
    for comp in p.components() {
        if matches!(comp, Component::ParentDir) {
            return false;
        }
        if let Component::Prefix(prefix) = comp {
            if matches!(
                prefix.kind(),
                std::path::Prefix::UNC(_, _)
                    | std::path::Prefix::VerbatimUNC(_, _)
                    | std::path::Prefix::DeviceNS(_)
                    | std::path::Prefix::Verbatim(_)
            ) {
                return false;
            }
        }
    }
    true
}

/// Validates a CLI model/effort/identifier string against safe ASCII characters.
pub fn sanitize_cli_identifier(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 128 {
        return None;
    }
    if trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b':' | b'/'))
    {
        Some(trimmed)
    } else {
        None
    }
}

fn has_cmd_metachars(s: &str) -> bool {
    s.bytes()
        .any(|b| matches!(b, b'&' | b'|' | b'^' | b'%' | b'<' | b'>' | b'\r' | b'\n' | b'\0'))
}

/// Attempts to unwrap an npm/pnpm `.cmd` shim into `(node_exe, entry_js)` so it can be launched
/// directly via `CreateProcess` without `cmd.exe /C` metacharacter interpretation.
pub fn resolve_npm_cmd_shim(exe: &Path) -> Option<(PathBuf, PathBuf)> {
    let lower = exe.to_string_lossy().to_ascii_lowercase();
    if !lower.ends_with(".cmd") {
        return None;
    }
    let dir = exe.parent()?;
    let raw = std::fs::read_to_string(exe).ok()?;
    let mut entry_rel: Option<String> = None;
    for token in raw.split('"') {
        let norm = token.trim();
        let norm_lower = norm.to_ascii_lowercase();
        if (norm_lower.contains("node_modules\\") || norm_lower.contains("node_modules/"))
            && (norm_lower.ends_with(".js")
                || norm_lower.ends_with(".mjs")
                || norm_lower.ends_with(".cjs"))
        {
            let cleaned = norm
                .trim_start_matches("%dp0%\\")
                .trim_start_matches("%dp0%/")
                .trim_start_matches("%~dp0\\")
                .trim_start_matches("%~dp0/");
            entry_rel = Some(cleaned.to_string());
            break;
        }
    }
    let rel = entry_rel?;
    let entry_js = dir.join(rel.replace('/', "\\"));
    if !entry_js.is_file() {
        return None;
    }
    let sibling_node = dir.join("node.exe");
    let node_exe = if sibling_node.is_file() {
        sibling_node
    } else {
        PathBuf::from("node.exe")
    };
    Some((node_exe, entry_js))
}

/// Builds a Windows `std::process::Command` safely without shell metacharacter injection:
/// - npm `.cmd` shims are unwrapped to `node.exe <entry.js> <args...>` directly
/// - non-shim `.cmd`/`.bat` fallbacks reject shell metacharacters (`& | ^ % < > \r \n \0`)
pub fn build_safe_command(exe: &Path, args: &[String]) -> std::io::Result<std::process::Command> {
    let lower = exe.to_string_lossy().to_ascii_lowercase();
    let mut cmd = if lower.ends_with(".cmd") || lower.ends_with(".bat") {
        if let Some((node_exe, entry_js)) = resolve_npm_cmd_shim(exe) {
            let mut c = std::process::Command::new(node_exe);
            c.arg(entry_js);
            c.args(args);
            c
        } else {
            let exe_str = exe.to_string_lossy();
            if has_cmd_metachars(&exe_str) || args.iter().any(|a| has_cmd_metachars(a)) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "refusing cmd.exe launch with shell metacharacters in arguments",
                ));
            }
            let mut c = std::process::Command::new("cmd.exe");
            c.args(["/D", "/C"]).arg(exe);
            c.args(args);
            c
        }
    } else if lower.ends_with(".ps1") {
        let mut c = std::process::Command::new("powershell.exe");
        c.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(exe);
        c.args(args);
        c
    } else {
        let mut c = std::process::Command::new(exe);
        c.args(args);
        c
    };
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW.0);
    }
    Ok(cmd)
}

/// Win32 Job Object configured with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` so assigned child
/// processes terminate cleanly when ATP drops the handle or exits unexpectedly.
pub struct KillOnDropJob(HANDLE);

unsafe impl Send for KillOnDropJob {}
unsafe impl Sync for KillOnDropJob {}

impl KillOnDropJob {
    pub fn create_kill_on_close() -> Option<Self> {
        unsafe {
            let job = CreateJobObjectW(None, None).ok()?;
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
            .is_ok();
            if !ok {
                let _ = CloseHandle(job);
                return None;
            }
            Some(Self(job))
        }
    }

    pub fn assign(&self, child: &std::process::Child) -> bool {
        let raw = child.as_raw_handle();
        unsafe { AssignProcessToJobObject(self.0, HANDLE(raw as _)).is_ok() }
    }

    pub fn assign_pid(&self, pid: u32) -> bool {
        if pid == 0 {
            return false;
        }
        unsafe {
            let Ok(proc_h) = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, false, pid) else {
                return false;
            };
            let ok = AssignProcessToJobObject(self.0, proc_h).is_ok();
            let _ = CloseHandle(proc_h);
            ok
        }
    }
}

impl Drop for KillOnDropJob {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn to_wide_strips_embedded_nuls_and_appends_terminator() {
        let w = to_wide("abc\0中");
        assert_eq!(w.last().copied(), Some(0));
        assert_eq!(w.iter().filter(|&&u| u == 0).count(), 1);
        assert_eq!(String::from_utf16_lossy(&w[..w.len() - 1]), "abc中");
    }

    #[test]
    fn window_title_text_handles_null_hwnd_safely() {
        assert_eq!(window_title_text(HWND(std::ptr::null_mut())), "");
    }

    #[test]
    fn token_user_buffer_alignment_and_word_rounding_are_sound() {
        assert!(std::mem::align_of::<usize>() >= std::mem::align_of::<TOKEN_USER>());
        let ws = std::mem::size_of::<usize>();
        assert_eq!(aligned_usize_words_for_bytes(0), 0);
        assert_eq!(aligned_usize_words_for_bytes(1), 1);
        assert_eq!(aligned_usize_words_for_bytes(ws), 1);
        assert_eq!(aligned_usize_words_for_bytes(ws + 1), 2);
    }

    #[test]
    fn current_user_sid_string_returns_valid_windows_sid() {
        let sid = current_user_sid_string().expect("current user SID must resolve on Windows");
        assert!(
            sid.starts_with("S-1-"),
            "unexpected Windows SID format: {sid}"
        );
    }
}
