use crate::hooks::DUMMY_EXTRA_INFO;
use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;
use uiautomation::types::{ControlType, Handle as UiaHandle};
use uiautomation::UIAutomation;
use windows::Win32::Foundation::{GlobalFree, HANDLE, HWND, RECT};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP,
    MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE,
    MOUSEEVENTF_VIRTUALDESK, MOUSEINPUT, VIRTUAL_KEY, VK_CONTROL, VK_V,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, GetSystemMetrics, GetWindowRect, IsIconic, IsWindow, SetForegroundWindow,
    ShowWindow, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
    SW_RESTORE, SW_SHOW,
};

const CF_HDROP_U32: u32 = 15;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativePickItem {
    pub title: String,
    pub image_paths: Vec<PathBuf>,
    pub prompt_text: String,
}

/// Pure parser extracting annotated + clean screenshot paths from a structured `[DSB-PICK]` capsule
/// or an `atp.ctx/1` `router.json` file link.
pub fn parse_screenshot_paths_from_text(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for line in text.lines() {
        let trimmed = line.trim();
        for prefix in [
            "screenshot_annotated_path:",
            "screenshot_clean_path:",
            "screenshot_path:",
        ] {
            if let Some(rest) = trimmed.strip_prefix(prefix) {
                let candidate = rest.trim().trim_matches('"').trim();
                if !candidate.is_empty() && seen.insert(candidate.to_ascii_lowercase()) {
                    out.push(candidate.to_string());
                }
            }
        }
    }

    // Also parse `[📎 atp-context](file:///.../router.json)` or raw `router.json` paths
    let mut rest = text;
    while let Some(idx) = rest.find("file:///") {
        let after = &rest[idx + 8..];
        let end = after
            .find(|c: char| c.is_whitespace() || c == ')' || c == ']' || c == '"')
            .unwrap_or(after.len());
        let encoded = &after[..end];
        if encoded.to_ascii_lowercase().ends_with("router.json") {
            let decoded = encoded
                .replace("%20", " ")
                .replace("%23", "#")
                .replace("%28", "(")
                .replace("%29", ")")
                .replace("%25", "%");
            for img in crate::pick::context_tree::extract_visual_paths_from_router_file(Path::new(&decoded)) {
                if seen.insert(img.to_ascii_lowercase()) {
                    out.push(img);
                }
            }
        }
        rest = &after[end..];
    }

    out
}

pub fn extract_existing_screenshot_paths(text: &str) -> Vec<PathBuf> {
    parse_screenshot_paths_from_text(text)
        .into_iter()
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .collect()
}

/// Builds a binary Win32 `DROPFILES` (`CF_HDROP`, `fWide = 1`) buffer containing UTF-16LE file paths
/// separated by NUL and terminated by a double NUL.
pub fn build_hdrop_payload(paths: &[PathBuf]) -> Vec<u8> {
    // DROPFILES header (20 bytes):
    //   DWORD pFiles (4) = 20
    //   POINT pt     (8) = (0, 0)
    //   BOOL  fNC    (4) = 0
    //   BOOL  fWide  (4) = 1
    let mut buf = Vec::with_capacity(20 + paths.len() * 128);
    buf.extend_from_slice(&20u32.to_le_bytes()); // pFiles
    buf.extend_from_slice(&0i32.to_le_bytes()); // pt.x
    buf.extend_from_slice(&0i32.to_le_bytes()); // pt.y
    buf.extend_from_slice(&0u32.to_le_bytes()); // fNC
    buf.extend_from_slice(&1u32.to_le_bytes()); // fWide = TRUE

    for path in paths {
        for unit in path.as_os_str().encode_wide() {
            buf.extend_from_slice(&unit.to_le_bytes());
        }
        buf.extend_from_slice(&0u16.to_le_bytes());
    }
    // Final double-NUL terminator
    buf.extend_from_slice(&0u16.to_le_bytes());
    buf
}

pub fn write_clipboard_file_drop(paths: &[PathBuf]) -> Result<(), String> {
    if paths.is_empty() {
        return Ok(());
    }
    let payload = build_hdrop_payload(paths);
    unsafe {
        let mut opened = false;
        for _ in 0..8 {
            if OpenClipboard(None).is_ok() {
                opened = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        if !opened {
            return Err("无法打开 Windows 剪贴板以写入图片文件".to_string());
        }
        let _ = EmptyClipboard();
        let hglobal = match GlobalAlloc(GMEM_MOVEABLE, payload.len()) {
            Ok(h) => h,
            Err(e) => {
                let _ = CloseClipboard();
                return Err(format!("分配 CF_HDROP 剪贴板内存失败: {e}"));
            }
        };
        let dst = GlobalLock(hglobal) as *mut u8;
        if dst.is_null() {
            let _ = GlobalFree(Some(hglobal));
            let _ = CloseClipboard();
            return Err("锁定 CF_HDROP 剪贴板内存失败".to_string());
        }
        std::ptr::copy_nonoverlapping(payload.as_ptr(), dst, payload.len());
        let _ = GlobalUnlock(hglobal);
        if SetClipboardData(CF_HDROP_U32, Some(HANDLE(hglobal.0))).is_err() {
            let _ = GlobalFree(Some(hglobal));
            let _ = CloseClipboard();
            return Err("写入 CF_HDROP 图片附件到剪贴板失败".to_string());
        }
        let _ = CloseClipboard();
    }
    Ok(())
}

fn make_tagged_key_input(vk: VIRTUAL_KEY, key_up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if key_up {
                    KEYEVENTF_KEYUP
                } else {
                    Default::default()
                },
                time: 0,
                dwExtraInfo: DUMMY_EXTRA_INFO,
            },
        },
    }
}

fn send_ctrl_v_tagged() {
    let inputs = [
        make_tagged_key_input(VK_CONTROL, false),
        make_tagged_key_input(VK_V, false),
        make_tagged_key_input(VK_V, true),
        make_tagged_key_input(VK_CONTROL, true),
    ];
    unsafe {
        let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

fn send_tagged_left_click_at(screen_x: i32, screen_y: i32) {
    unsafe {
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1);
        let norm_x = (((screen_x - vx) as i64 * 65535) / (vw - 1).max(1) as i64).clamp(0, 65535) as i32;
        let norm_y = (((screen_y - vy) as i64 * 65535) / (vh - 1).max(1) as i64).clamp(0, 65535) as i32;
        let base_flags = MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
        let inputs = [
            INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dx: norm_x,
                        dy: norm_y,
                        mouseData: 0,
                        dwFlags: base_flags | MOUSEEVENTF_MOVE,
                        time: 0,
                        dwExtraInfo: DUMMY_EXTRA_INFO,
                    },
                },
            },
            INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dx: norm_x,
                        dy: norm_y,
                        mouseData: 0,
                        dwFlags: base_flags | MOUSEEVENTF_LEFTDOWN,
                        time: 0,
                        dwExtraInfo: DUMMY_EXTRA_INFO,
                    },
                },
            },
            INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dx: norm_x,
                        dy: norm_y,
                        mouseData: 0,
                        dwFlags: base_flags | MOUSEEVENTF_LEFTUP,
                        time: 0,
                        dwExtraInfo: DUMMY_EXTRA_INFO,
                    },
                },
            },
        ];
        let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

fn score_composer_candidate(
    ct: ControlType,
    name_lower: &str,
    el_rect: (i32, i32, i32, i32), // (l, t, r, b)
    win_rc: RECT,
) -> i32 {
    let (l, t, r, b) = el_rect;
    let w = r - l;
    let h = b - t;
    let win_w = (win_rc.right - win_rc.left).max(1);
    let win_h = (win_rc.bottom - win_rc.top).max(1);
    if w < 120 || h < 18 || h > (win_h * 55) / 100 {
        return 0;
    }
    let cy = (t + b) / 2;
    // Composer inputs always live in the lower half of chat apps (DSH, Codex, Claude, Antigravity)
    if cy < win_rc.top + (win_h * 45) / 100 {
        return 0;
    }
    let mut score = match ct {
        ControlType::Edit => 100,
        ControlType::Document => 45,
        _ => 0,
    };
    if score == 0 {
        return 0;
    }
    // Prefer wide composer inputs over small search/filter boxes
    if w >= (win_w * 35) / 100 {
        score += 35;
    }
    if cy >= win_rc.top + (win_h * 68) / 100 {
        score += 30;
    }
    for kw in [
        "codex",
        "claude",
        "deepseek",
        "antigravity",
        "ask",
        "message",
        "prompt",
        "chat",
        "工作",
        "输入",
        "提问",
        "消息",
        "发送",
        "对话",
    ] {
        if name_lower.contains(kw) {
            score += 45;
            break;
        }
    }
    // Penalize sidebar search inputs
    for bad in ["search", "搜索", "filter", "筛选", "find"] {
        if name_lower.contains(bad) {
            score -= 80;
        }
    }
    score
}

/// Focuses the native composer input inside `hwnd` via UIA (`ControlType::Edit` in lower half)
/// plus a safe tagged click so Electron/WebView2 `contenteditable` reliably acquires caret focus.
pub fn focus_native_composer_input(hwnd: HWND) -> bool {
    let mut win_rc = RECT::default();
    unsafe {
        if GetWindowRect(hwnd, &mut win_rc).is_err() {
            return false;
        }
    }

    if let Ok(auto) = UIAutomation::new() {
        if let (Ok(walker), Ok(root)) = (
            auto.get_control_view_walker(),
            auto.element_from_handle(UiaHandle::from(hwnd.0 as isize)),
        ) {
            let mut queue: VecDeque<(uiautomation::UIElement, usize)> = VecDeque::new();
            queue.push_back((root, 0));
            let mut visited = 0usize;
            let mut best: Option<(i32, (i32, i32, i32, i32), uiautomation::UIElement)> = None;

            while let Some((el, depth)) = queue.pop_front() {
                visited += 1;
                if visited > 2200 {
                    break;
                }
                if let (Ok(ct), Ok(rc)) = (el.get_control_type(), el.get_bounding_rectangle()) {
                    if matches!(ct, ControlType::Edit | ControlType::Document) {
                        let name_low = el.get_name().unwrap_or_default().to_ascii_lowercase();
                        let tuple = (rc.get_left(), rc.get_top(), rc.get_right(), rc.get_bottom());
                        let sc = score_composer_candidate(ct, &name_low, tuple, win_rc);
                        if sc > 0 {
                            let replace = best.as_ref().map(|(bs, _, _)| sc > *bs).unwrap_or(true);
                            if replace {
                                best = Some((sc, tuple, el.clone()));
                            }
                        }
                    }
                }
                if depth < 20 {
                    if let Ok(mut child) = walker.get_first_child(&el) {
                        let mut sibs = 0usize;
                        loop {
                            sibs += 1;
                            if sibs > 160 {
                                break;
                            }
                            queue.push_back((child.clone(), depth + 1));
                            match walker.get_next_sibling(&child) {
                                Ok(next) => child = next,
                                Err(_) => break,
                            }
                        }
                    }
                }
            }

            if let Some((score, (l, t, r, b), el)) = best {
                log::info!(
                    "[NATIVE_INJECT] UIA matched composer (score={score}, rect=({l},{t},{r},{b}), visited={visited})"
                );
                let _ = el.set_focus();
                let w = (r - l).max(1);
                let h = (b - t).max(1);
                let click_x = l + (w / 3).min(72).max(12);
                let click_y = t + (h / 2).clamp(8, 36);
                send_tagged_left_click_at(click_x, click_y);
                return true;
            }
        }
    }

    // Fallback: click bottom-center composer zone inside the native window
    let win_w = (win_rc.right - win_rc.left).max(1);
    let win_h = (win_rc.bottom - win_rc.top).max(1);
    let fx = win_rc.left + win_w / 2;
    let fy = win_rc.bottom - (win_h / 7).clamp(56, 110);
    log::info!("[NATIVE_INJECT] UIA Edit not found; fallback composer click at ({fx}, {fy})");
    send_tagged_left_click_at(fx, fy);
    false
}

/// Immediately injects picked screenshots (`CF_HDROP` + `Ctrl+V` -> native app renders its own image cards!)
/// and structured prompt text (`CF_UNICODETEXT` + `Ctrl+V` -> native app renders its own text/pasted cards!)
/// into `hwnd`, then restores the user's prior clipboard text cleanly.
pub fn inject_picks_into_native_host(
    hwnd: HWND,
    host_label: &str,
    items: Vec<NativePickItem>,
) -> Result<String, String> {
    if items.is_empty() {
        return Ok("无待注入选区".to_string());
    }
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return Err(format!("目标原生窗口 ({host_label}) 未就绪"));
    }

    // Collect unique existing images in pick order (annotated + clean)
    let mut all_images: Vec<PathBuf> = Vec::new();
    let mut seen_imgs: HashSet<String> = HashSet::new();
    let mut prompt_chunks: Vec<String> = Vec::new();

    for item in &items {
        for p in &item.image_paths {
            if p.is_file() {
                let key = p.to_string_lossy().to_ascii_lowercase();
                if seen_imgs.insert(key) {
                    all_images.push(p.clone());
                }
            }
        }
        let trimmed = item.prompt_text.trim();
        if !trimmed.is_empty() {
            prompt_chunks.push(trimmed.to_string());
        }
    }

    let previous_clipboard = crate::universal::read_clipboard_unicode_text();

    // Bring target native window to foreground & focus its real composer
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        } else {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }
        crate::window::focus_hwnd_without_sendinput(hwnd);
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
    }
    std::thread::sleep(Duration::from_millis(90));
    focus_native_composer_input(hwnd);
    std::thread::sleep(Duration::from_millis(75));

    // Phase 1: Native file-drop paste for all picked screenshots -> each app renders its own native thumbnail card!
    if !all_images.is_empty() {
        write_clipboard_file_drop(&all_images)?;
        send_ctrl_v_tagged();
        // Allow Chromium/Electron/WebView2 to finish reading CF_HDROP files into native attachment chips
        std::thread::sleep(Duration::from_millis(260));
    }

    // Phase 2: Native Unicode text paste for structured coordinates/context -> each app renders its own native text/card!
    if !prompt_chunks.is_empty() {
        let joined = prompt_chunks.join("\n\n");
        crate::universal::write_clipboard_unicode_text(&joined)?;
        send_ctrl_v_tagged();
    }

    // Restore user's previous clipboard text after the target app finishes reading
    if let Some(prev) = previous_clipboard {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(480));
            let _ = crate::universal::write_clipboard_unicode_text(&prev);
        });
    }

    log::info!(
        "[NATIVE_INJECT] Delivered {} pick item(s) ({} image(s)) into {} (hwnd=0x{:X})",
        items.len(),
        all_images.len(),
        host_label,
        hwnd.0 as usize
    );

    if all_images.is_empty() {
        Ok(format!("已注入 {} 项选区到 {}", items.len(), host_label))
    } else {
        Ok(format!(
            "已注入 {} 项选区（含 {} 张原图）到 {}",
            items.len(),
            all_images.len(),
            host_label
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_valid_utf16_hdrop_payload_with_double_null() {
        let paths = vec![
            PathBuf::from(r"C:\tmp\a.png"),
            PathBuf::from(r"C:\tmp\b-clean.png"),
        ];
        let buf = build_hdrop_payload(&paths);
        // Header is 20 bytes: pFiles=20, fWide=1
        assert_eq!(u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]), 20);
        assert_eq!(u32::from_le_bytes([buf[16], buf[17], buf[18], buf[19]]), 1);
        // Decode UTF-16 body
        let words: Vec<u16> = buf[20..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        // Must end with two NULs (end of last path + end of list)
        assert_eq!(words[words.len() - 2], 0);
        assert_eq!(words[words.len() - 1], 0);
        let parts: Vec<String> = words[..words.len() - 1]
            .split(|&w| w == 0)
            .filter(|s| !s.is_empty())
            .map(String::from_utf16_lossy)
            .collect();
        assert_eq!(parts, vec![r"C:\tmp\a.png", r"C:\tmp\b-clean.png"]);
    }

    #[test]
    fn extracts_annotated_and_clean_screenshot_paths_in_order() {
        let capsule = r#"[DSB-PICK ①]
app: explorer.exe
screenshot_annotated_path: C:\Users\Test\pick-1.png
screenshot_clean_path: C:\Users\Test\pick-1-clean.png
[/DSB-PICK]"#;
        let found = parse_screenshot_paths_from_text(capsule);
        assert_eq!(
            found,
            vec![
                r"C:\Users\Test\pick-1.png".to_string(),
                r"C:\Users\Test\pick-1-clean.png".to_string()
            ]
        );
    }
}
