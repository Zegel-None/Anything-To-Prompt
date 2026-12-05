//! Shared Win32 utility helpers — single canonical owner for UTF-16 conversion,
//! NUL-safe window title reads, and current-user SID lookup.

use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, HWND, LocalFree};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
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
