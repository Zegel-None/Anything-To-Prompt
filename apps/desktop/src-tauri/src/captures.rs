use crate::config::AppConfig;
use crate::pick::types::CapturedGeometry;
use crate::AppShared;
use anyhow::{anyhow, Context, Result};
use base64::Engine;
use image::{ImageFormat, Rgba, RgbaImage};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::{
    DwmFlush, DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    GetMonitorInfoW, MonitorFromPoint, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, DIB_RGB_COLORS, HDC, MONITORINFO, MONITOR_DEFAULTTONEAREST, SRCCOPY,
};
use windows::Win32::Storage::FileSystem::{
    MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
};
use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, GetWindowThreadProcessId};

#[link(name = "user32")]
extern "system" {
    fn PrintWindow(hwnd: HWND, hdc_blt: HDC, n_flags: u32) -> i32;
}

const PW_RENDERFULLCONTENT: u32 = 0x0000_0002;
const SELF_BAR_CAPTURE_PADDING_DIP: i32 = 28;
static CAPTURE_INDEX_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Debug, Clone)]
pub struct RawScreenCapture {
    pub origin_x: i32,
    pub origin_y: i32,
    pub image: RgbaImage,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureRecord {
    pub path: String,
    pub created_at_secs: u64,
    pub attached_at_msg_seq: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CaptureIndex {
    pub total_sent_messages: u64,
    pub items: Vec<CaptureRecord>,
}

impl CaptureIndex {
    pub fn index_path(dir: &Path) -> PathBuf {
        dir.join("index.json")
    }

    pub fn load(dir: &Path) -> Self {
        let p = Self::index_path(dir);
        if let Ok(raw) = fs::read_to_string(p) {
            if let Ok(idx) = serde_json::from_str::<Self>(&raw) {
                return idx;
            }
        }
        Self::default()
    }

    pub fn save(&self, dir: &Path) -> Result<()> {
        static TMP_SEQ: AtomicU64 = AtomicU64::new(1);
        fs::create_dir_all(dir)?;
        let raw = serde_json::to_string_pretty(self)?;
        let target_path = Self::index_path(dir);
        let tmp_path = dir.join(format!(
            "index.json.tmp.{}.{}",
            std::process::id(),
            TMP_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let write_res = (|| -> Result<()> {
            let mut file = fs::File::create(&tmp_path).context("create temp index.json")?;
            file.write_all(raw.as_bytes()).context("write temp index.json")?;
            file.sync_all().context("sync temp index.json")
        })();
        if let Err(e) = write_res {
            let _ = fs::remove_file(&tmp_path);
            return Err(e);
        }
        let src_w = crate::win32_util::to_wide(&tmp_path.to_string_lossy());
        let dst_w = crate::win32_util::to_wide(&target_path.to_string_lossy());
        let mut replace_res = Ok(());
        for attempt in 0..8u64 {
            replace_res = unsafe {
                MoveFileExW(
                    PCWSTR(src_w.as_ptr()),
                    PCWSTR(dst_w.as_ptr()),
                    MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
                )
                .context("MoveFileExW failed for capture index.json")
            };
            if replace_res.is_ok() {
                break;
            }
            // Windows AV/indexer minifilters can briefly hold a handle on the target file during rapid saves.
            std::thread::sleep(Duration::from_millis(5 * (attempt + 1)));
        }
        if let Err(e) = replace_res {
            let _ = fs::remove_file(&tmp_path);
            return Err(e);
        }
        Ok(())
    }

    pub fn record_new_capture(
        &mut self,
        path: String,
        now_secs: u64,
        keep_messages: usize,
        orphan_ttl_minutes: u64,
    ) -> Vec<String> {
        self.items.push(CaptureRecord {
            path,
            created_at_secs: now_secs,
            attached_at_msg_seq: None,
        });
        self.purge_expired(now_secs, keep_messages, orphan_ttl_minutes)
    }

    pub fn on_message_sent(
        &mut self,
        now_secs: u64,
        keep_messages: usize,
        orphan_ttl_minutes: u64,
    ) -> Vec<String> {
        self.total_sent_messages = self.total_sent_messages.saturating_add(1);
        let current_seq = self.total_sent_messages;
        for item in &mut self.items {
            if item.attached_at_msg_seq.is_none() {
                item.attached_at_msg_seq = Some(current_seq);
            }
        }
        self.purge_expired(now_secs, keep_messages, orphan_ttl_minutes)
    }

    pub fn purge_expired(
        &mut self,
        now_secs: u64,
        keep_messages: usize,
        orphan_ttl_minutes: u64,
    ) -> Vec<String> {
        let keep = (keep_messages.max(1)) as u64;
        let orphan_ttl_secs = orphan_ttl_minutes.max(1).saturating_mul(60);
        let current_seq = self.total_sent_messages;

        let mut removed = Vec::new();
        self.items.retain(|item| {
            let expired = match item.attached_at_msg_seq {
                Some(seq) => current_seq.saturating_sub(seq) >= keep,
                None => now_secs.saturating_sub(item.created_at_secs) >= orphan_ttl_secs,
            };
            if expired {
                removed.push(item.path.clone());
                false
            } else {
                true
            }
        });
        removed
    }
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn now_unix_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

fn update_capture_index_locked(
    dir: &Path,
    mutate: impl FnOnce(&mut CaptureIndex) -> Vec<String>,
) -> Vec<String> {
    let _guard = CAPTURE_INDEX_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut idx = CaptureIndex::load(dir);
    let evicted = mutate(&mut idx);
    if let Err(e) = idx.save(dir) {
        log::warn!("failed to persist capture index.json: {e:#}");
    }
    evicted
}

pub fn register_saved_capture(path: &Path, cfg: &AppConfig) {
    let dir = AppConfig::captures_dir();
    let evicted = update_capture_index_locked(&dir, |idx| {
        idx.record_new_capture(
            path.to_string_lossy().to_string(),
            now_unix_secs(),
            cfg.capture_keep_messages,
            cfg.capture_orphan_ttl_minutes,
        )
    });
    for old in evicted {
        let p = Path::new(&old);
        if p.is_dir() {
            let _ = fs::remove_dir_all(p);
        } else {
            let _ = fs::remove_file(p);
        }
    }
}

pub fn rotate_captures_on_send(cfg: &AppConfig) {
    let dir = AppConfig::captures_dir();
    let evicted = update_capture_index_locked(&dir, |idx| {
        idx.on_message_sent(
            now_unix_secs(),
            cfg.capture_keep_messages,
            cfg.capture_orphan_ttl_minutes,
        )
    });
    for old in evicted {
        let p = Path::new(&old);
        if p.is_dir() {
            let _ = fs::remove_dir_all(p);
        } else {
            let _ = fs::remove_file(p);
        }
    }
}

/// Strict allowlist of external executable basenames permitted to receive synchronous
/// `PrintWindow(PW_RENDERFULLCONTENT)` (`WM_PRINT`) in capture paths.
///
/// Empty by default: ALL external applications default to lock-free, read-only DWM screen
/// `BitBlt` (our overlay already sets `WDA_EXCLUDEFROMCAPTURE`), guaranteeing we never stall
/// CAD/DCC/Office/WPS STA UI or OpenGL/DirectX render pumps (SolidWorks, AutoCAD, UG/NX, CATIA,
/// Photoshop, Blender, WPS, Microsoft Office, etc.). Only ATP's own process (`pid == own_pid`)
/// is permitted to call `PrintWindow` so self-pick can temporarily relax `WDA_EXCLUDEFROMCAPTURE`.
pub const PRINT_WINDOW_SAFE_ALLOWLIST: &[&str] = &[];

/// High-risk CAD / DCC / Office / WPS executables that MUST NEVER enter
/// `PRINT_WINDOW_SAFE_ALLOWLIST` (enforced both at compile time and in unit tests).
pub const PRINT_WINDOW_FORBIDDEN_EXES: &[&str] = &[
    "sldworks.exe",
    "acad.exe",
    "acadlt.exe",
    "ugraf.exe",
    "cnext.exe",
    "catstart.exe",
    "photoshop.exe",
    "blender.exe",
    "wps.exe",
    "wpp.exe",
    "et.exe",
    "wpsoffice.exe",
    "winword.exe",
    "excel.exe",
    "powerpnt.exe",
    "visio.exe",
    "outlook.exe",
    "mspub.exe",
    "onenote.exe",
    "acrobat.exe",
    "acrord32.exe",
    "illustrator.exe",
    "afterfx.exe",
    "premiere.exe",
    "maya.exe",
    "3dsmax.exe",
    "rhino.exe",
    "inventor.exe",
    "creo.exe",
    "xtop.exe",
];

// Compile-time static assertion: no forbidden CAD/DCC/Office/WPS exe may ever be allowlisted.
const _: () = {
    const fn str_eq_ascii_ignore_case(a: &[u8], b: &[u8]) -> bool {
        if a.len() != b.len() {
            return false;
        }
        let mut i = 0;
        while i < a.len() {
            if !a[i].eq_ignore_ascii_case(&b[i]) {
                return false;
            }
            i += 1;
        }
        true
    }
    let mut i = 0;
    while i < PRINT_WINDOW_SAFE_ALLOWLIST.len() {
        let mut j = 0;
        while j < PRINT_WINDOW_FORBIDDEN_EXES.len() {
            assert!(
                !str_eq_ascii_ignore_case(
                    PRINT_WINDOW_SAFE_ALLOWLIST[i].as_bytes(),
                    PRINT_WINDOW_FORBIDDEN_EXES[j].as_bytes(),
                ),
                "Forbidden CAD/DCC/Office/WPS executable must never be in PRINT_WINDOW_SAFE_ALLOWLIST"
            );
            j += 1;
        }
        i += 1;
    }
};

/// Returns `true` ONLY when an external executable basename is explicitly in
/// `PRINT_WINDOW_SAFE_ALLOWLIST` and not forbidden. Strict default-deny -> read-only `BitBlt`.
pub fn is_print_window_safe_exe(exe_basename: &str) -> bool {
    let lower = exe_basename.trim().to_ascii_lowercase();
    if lower.is_empty() || crate::pick::adapters::solidworks::is_solidworks_exe(&lower) {
        return false;
    }
    if PRINT_WINDOW_FORBIDDEN_EXES.iter().any(|&f| f == lower) {
        return false;
    }
    PRINT_WINDOW_SAFE_ALLOWLIST.iter().any(|&a| a == lower)
}

/// Pure policy decision for whether synchronous `PrintWindow` (`WM_PRINT`) is disallowed for a
/// target process. Strict allowlist / default read-only `BitBlt` policy:
/// - `target_pid == 0` -> unsafe (`true`)
/// - Own ATP process (`own_pid != 0 && target_pid == own_pid`) -> allowed (`false`) for self-pick
/// - Any external process -> unsafe (`true`) unless explicitly in `PRINT_WINDOW_SAFE_ALLOWLIST`
pub fn is_print_window_unsafe_process(target_pid: u32, own_pid: u32, exe_basename: &str) -> bool {
    if target_pid == 0 {
        return true;
    }
    if own_pid != 0 && target_pid == own_pid {
        return false;
    }
    !is_print_window_safe_exe(exe_basename)
}

/// Returns `true` for any HWND where synchronous `PrintWindow(PW_RENDERFULLCONTENT)` (`WM_PRINT`)
/// MUST NOT be invoked. Defaults to `true` (read-only DWM `BitBlt`) for all external processes
/// outside `PRINT_WINDOW_SAFE_ALLOWLIST` (blocking AutoCAD, UG/NX, CATIA, Photoshop, Blender,
/// WPS, Microsoft Office, SolidWorks, and unknown external apps).
pub fn is_print_window_unsafe_hwnd(target_hwnd: HWND) -> bool {
    if target_hwnd.0.is_null() {
        return true;
    }
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(target_hwnd, Some(&mut pid));
    }
    if pid == 0 {
        return true;
    }
    let own_pid = std::process::id();
    if pid == own_pid {
        return false;
    }
    let exe = crate::pick::adapters::office::fast_exe_basename_for_pid(pid);
    is_print_window_unsafe_process(pid, own_pid, &exe)
}

fn resolve_monitor_rect_at(cursor_x: i32, cursor_y: i32) -> RECT {
    unsafe {
        let pt = windows::Win32::Foundation::POINT {
            x: cursor_x,
            y: cursor_y,
        };
        let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            mi.rcMonitor
        } else {
            RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            }
        }
    }
}

/// Captures ATP's own full-stage transparent Bar window via live DWM desktop `BitBlt`, tightly
/// cropped to the visible UI `hit_rects` union (+ shadow padding), preserving the real desktop /
/// liquid-glass backdrop instead of full-monitor black-backed `PrintWindow`.
fn capture_own_bar_stage_bitblt(
    target_hwnd: HWND,
    cursor_x: i32,
    cursor_y: i32,
) -> Result<RawScreenCapture> {
    let mon_rc = resolve_monitor_rect_at(cursor_x, cursor_y);
    let crop = crate::window::stage_visible_capture_rect_phys(
        target_hwnd,
        SELF_BAR_CAPTURE_PADDING_DIP,
        mon_rc,
        Some((cursor_x, cursor_y)),
    )
    .ok_or_else(|| anyhow!("stage visible hit_rects union unavailable"))?;

    // If `hideFromScreenCapture` is enabled on the bar window, temporarily relax affinity to
    // `WDA_NONE` and flush two DWM composition frames so the bar composites into the screen DC
    // before BitBlt; the pick overlay keeps `WDA_EXCLUDEFROMCAPTURE` and stays invisible.
    let affinity_guard = crate::window::acquire_print_window_affinity_relax(target_hwnd);
    if affinity_guard.as_ref().is_some_and(|g| g.did_relax()) {
        unsafe {
            let _ = DwmFlush();
            let _ = DwmFlush();
        }
    }
    let res = capture_screen_rect_rgba(crop.x, crop.y, crop.w, crop.h);
    drop(affinity_guard);
    res
}

pub fn capture_target_window_bitblt(
    target_hwnd: HWND,
    cursor_x: i32,
    cursor_y: i32,
) -> Result<RawScreenCapture> {
    // 0. For ATP's own full-stage transparent Bar window (self-pick), capture the live DWM desktop
    // composite tightly cropped to the visible UI bounds (real backdrop, zero black stage waste).
    if crate::window::is_full_stage_bar_active() && crate::pick::is_own_bar_stage(target_hwnd) {
        if let Ok(cap) = capture_own_bar_stage_bitblt(target_hwnd, cursor_x, cursor_y) {
            return Ok(cap);
        }
    }

    // 1. Default to lock-free, read-only DWM screen BitBlt for all external applications (overlay
    // already carries WDA_EXCLUDEFROMCAPTURE). Only permit synchronous PrintWindow for explicitly
    // allowlisted / own-process self-pick windows.
    if !is_print_window_unsafe_hwnd(target_hwnd) {
        if let Ok(cap) = capture_hwnd_via_print_window(target_hwnd) {
            return Ok(cap);
        }
    }

    unsafe {
        let mon_rc = resolve_monitor_rect_at(cursor_x, cursor_y);

        let mut win_rc = RECT::default();
        let got_dwm = !target_hwnd.0.is_null()
            && DwmGetWindowAttribute(
                target_hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                &mut win_rc as *mut _ as *mut _,
                std::mem::size_of::<RECT>() as u32,
            )
            .is_ok();

        if !got_dwm && (target_hwnd.0.is_null() || GetWindowRect(target_hwnd, &mut win_rc).is_err())
        {
            win_rc = mon_rc;
        }

        let left = win_rc.left.max(mon_rc.left);
        let top = win_rc.top.max(mon_rc.top);
        let right = win_rc.right.min(mon_rc.right);
        let bottom = win_rc.bottom.min(mon_rc.bottom);

        let (cap_l, cap_t, cap_w, cap_h) = if right - left >= 32 && bottom - top >= 32 {
            (left, top, right - left, bottom - top)
        } else {
            (
                mon_rc.left,
                mon_rc.top,
                (mon_rc.right - mon_rc.left).max(64),
                (mon_rc.bottom - mon_rc.top).max(64),
            )
        };

        capture_screen_rect_rgba(cap_l, cap_t, cap_w, cap_h)
    }
}

pub fn capture_hwnd_via_print_window(target_hwnd: HWND) -> Result<RawScreenCapture> {
    if is_print_window_unsafe_hwnd(target_hwnd) {
        return Err(anyhow!(
            "PrintWindow blocked by strict allowlist (default read-only BitBlt policy)"
        ));
    }
    unsafe {
        let mut win_rc = RECT::default();
        GetWindowRect(target_hwnd, &mut win_rc).context("GetWindowRect failed")?;
        let width = (win_rc.right - win_rc.left).clamp(1, 7680);
        let height = (win_rc.bottom - win_rc.top).clamp(1, 4320);

        let screen_dc = GetDC(Some(target_hwnd));
        let fallback_dc = if screen_dc.0.is_null() {
            GetDC(None)
        } else {
            screen_dc
        };
        if fallback_dc.0.is_null() {
            return Err(anyhow!("GetDC failed for PrintWindow"));
        }
        let dc_owner = if screen_dc.0.is_null() {
            None
        } else {
            Some(target_hwnd)
        };

        let mem_dc = CreateCompatibleDC(Some(fallback_dc));
        if mem_dc.0.is_null() {
            let _ = ReleaseDC(dc_owner, fallback_dc);
            return Err(anyhow!("CreateCompatibleDC failed"));
        }

        let bmp = CreateCompatibleBitmap(fallback_dc, width, height);
        if bmp.0.is_null() {
            let _ = DeleteDC(mem_dc);
            let _ = ReleaseDC(dc_owner, fallback_dc);
            return Err(anyhow!("CreateCompatibleBitmap failed"));
        }

        // If capturing Anything-to-Prompt's own window while WDA_EXCLUDEFROMCAPTURE is active,
        // briefly relax display affinity for the ~5ms PrintWindow call under a serialized RAII guard.
        let affinity_guard = crate::window::acquire_print_window_affinity_relax(target_hwnd);

        let old_obj = SelectObject(mem_dc, bmp.into());
        let mut pw_ok = PrintWindow(target_hwnd, mem_dc, PW_RENDERFULLCONTENT) != 0;
        if !pw_ok {
            pw_ok = PrintWindow(target_hwnd, mem_dc, 0) != 0;
        }
        let _ = SelectObject(mem_dc, old_obj);
        drop(affinity_guard);

        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                biSizeImage: (width as u32) * (height as u32) * 4,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bgra = vec![0u8; (width as usize) * (height as usize) * 4];
        let lines = if pw_ok {
            GetDIBits(
                fallback_dc,
                bmp,
                0,
                height as u32,
                Some(bgra.as_mut_ptr() as *mut _),
                &mut bmi,
                DIB_RGB_COLORS,
            )
        } else {
            0
        };

        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(dc_owner, fallback_dc);

        if !pw_ok || lines == 0 {
            return Err(anyhow!("PrintWindow failed (pw_ok={pw_ok}, lines={lines})"));
        }

        for px in bgra.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
            px[3] = 255;
        }

        let img = RgbaImage::from_raw(width as u32, height as u32, bgra)
            .ok_or_else(|| anyhow!("failed to build RgbaImage"))?;

        Ok(RawScreenCapture {
            origin_x: win_rc.left,
            origin_y: win_rc.top,
            image: img,
        })
    }
}

pub fn capture_screen_rect_rgba(x: i32, y: i32, w: i32, h: i32) -> Result<RawScreenCapture> {
    let width = w.clamp(1, 7680);
    let height = h.clamp(1, 4320);

    // When `hideFromScreenCapture` is `false` (default so GameViewer/OBS/remote desktop see the
    // live overlay), temporarily exclude the active overlay ONLY around `BitBlt` so `-clean.png`
    // and visual hit-maps stay 100% free of hover boxes / red strokes without losing visibility.
    let overlay_excl_guard = crate::window::acquire_temporary_overlay_capture_exclusion(2);

    unsafe {
        let screen_dc = GetDC(None);
        if screen_dc.0.is_null() {
            return Err(anyhow!("GetDC(None) returned null"));
        }

        let mem_dc = CreateCompatibleDC(Some(screen_dc));
        if mem_dc.0.is_null() {
            let _ = ReleaseDC(None, screen_dc);
            return Err(anyhow!("CreateCompatibleDC failed"));
        }

        let bmp = CreateCompatibleBitmap(screen_dc, width, height);
        if bmp.0.is_null() {
            let _ = DeleteDC(mem_dc);
            let _ = ReleaseDC(None, screen_dc);
            return Err(anyhow!("CreateCompatibleBitmap failed"));
        }

        let old_obj = SelectObject(mem_dc, bmp.into());
        let blt_ok = BitBlt(mem_dc, 0, 0, width, height, Some(screen_dc), x, y, SRCCOPY).is_ok();
        // Restore overlay WDA_NONE immediately after BitBlt (before GetDIBits/RGBA conversion)
        drop(overlay_excl_guard);
        // Deselect bitmap from mem_dc BEFORE calling GetDIBits (required by Win32 GDI contract)
        let _ = SelectObject(mem_dc, old_obj);

        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                biSizeImage: (width as u32) * (height as u32) * 4,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bgra = vec![0u8; (width as usize) * (height as usize) * 4];
        let lines = if blt_ok {
            GetDIBits(
                screen_dc,
                bmp,
                0,
                height as u32,
                Some(bgra.as_mut_ptr() as *mut _),
                &mut bmi,
                DIB_RGB_COLORS,
            )
        } else {
            0
        };

        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(None, screen_dc);

        if !blt_ok || lines == 0 {
            log::warn!(
                "capture_screen_rect_rgba failed: blt_ok={blt_ok} lines={lines} rect=({x},{y},{width}x{height})"
            );
            return Err(anyhow!("BitBlt / GetDIBits failed"));
        }

        // Convert BGRA -> RGBA
        for px in bgra.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
            px[3] = 255;
        }

        let img = RgbaImage::from_raw(width as u32, height as u32, bgra)
            .ok_or_else(|| anyhow!("failed to construct RgbaImage"))?;

        Ok(RawScreenCapture {
            origin_x: x,
            origin_y: y,
            image: img,
        })
    }
}

const DIGIT_5X7: [[u8; 7]; 10] = [
    [
        0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110,
    ], // 0
    [
        0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
    ], // 1
    [
        0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111,
    ], // 2
    [
        0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110,
    ], // 3
    [
        0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
    ], // 4
    [
        0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
    ], // 5
    [
        0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110,
    ], // 6
    [
        0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
    ], // 7
    [
        0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
    ], // 8
    [
        0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100,
    ], // 9
];

fn put_thick_pixel(img: &mut RgbaImage, x: i32, y: i32, radius: i32, color: Rgba<u8>) {
    let w = img.width() as i32;
    let h = img.height() as i32;
    for dy in -radius..=radius {
        for dx in -radius..=radius {
            if dx * dx + dy * dy <= radius * radius + 1 {
                let px = x + dx;
                let py = y + dy;
                if px >= 0 && px < w && py >= 0 && py < h {
                    img.put_pixel(px as u32, py as u32, color);
                }
            }
        }
    }
}

fn draw_line_thick(
    img: &mut RgbaImage,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    radius: i32,
    color: Rgba<u8>,
) {
    let dx = (x1 - x0).abs();
    let dy = -(y1 - y0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    let mut cx = x0;
    let mut cy = y0;
    loop {
        put_thick_pixel(img, cx, cy, radius, color);
        if cx == x1 && cy == y1 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            cx += sx;
        }
        if e2 <= dx {
            err += dx;
            cy += sy;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureAnnotationColor {
    Red,
    Blue,
}

impl CaptureAnnotationColor {
    pub fn rgba(self) -> Rgba<u8> {
        match self {
            Self::Red => Rgba([239, 68, 68, 255]),  // #EF4444
            Self::Blue => Rgba([0, 132, 255, 255]), // #0084FF
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Red => "red",
            Self::Blue => "blue",
        }
    }
}

/// Selects high-contrast foreground text RGBA (dark slate vs white) for a badge background using
/// BT.601 perceptual luminance.
pub fn contrast_text_rgba_for_bg(bg: Rgba<u8>) -> Rgba<u8> {
    let luma = (0.299 * f32::from(bg[0]) + 0.587 * f32::from(bg[1]) + 0.114 * f32::from(bg[2]))
        / 255.0;
    if luma > 0.55 {
        Rgba([15, 23, 42, 255])
    } else {
        Rgba([255, 255, 255, 255])
    }
}

/// Evaluates 6 corner/edge badge placements around `target` (already in image/viewport pixels),
/// clamps inside `[radius + 2, dim - radius - 2]`, and picks the candidate minimizing both
/// overlap with already-`placed` badges and viewport-edge clipping displacement.
pub fn choose_optimal_badge_pos(
    target: ScreenRect,
    img_w: i32,
    img_h: i32,
    radius: i32,
    placed: &[(i32, i32)],
) -> (i32, i32) {
    let min_x = radius + 2;
    let min_y = radius + 2;
    let max_x = (img_w - radius - 2).max(min_x);
    let max_y = (img_h - radius - 2).max(min_y);

    let x0 = target.x;
    let y0 = target.y;
    let x1 = target.x + target.w.max(2);
    let y1 = target.y + target.h.max(2);
    let off = (radius - 3).max(4);

    let raw_candidates = [
        (x1 + off, y0 - off + 2), // top-right outer (preferred)
        (x0 - off, y0 - off + 2), // top-left outer
        (x1 + off, y1 + off - 2), // bottom-right outer
        (x0 - off, y1 + off - 2), // bottom-left outer
        (x1 - off - 2, y0 + off), // top-right inner
        (x0 + off + 2, y0 + off), // top-left inner
    ];

    let min_sep = i64::from(radius * 2 + 4);
    let min_sep_sq = min_sep * min_sep;

    let mut best = (x1.clamp(min_x, max_x), y0.clamp(min_y, max_y));
    let mut best_score = i64::MAX;

    for (rank_idx, &(rx, ry)) in raw_candidates.iter().enumerate() {
        let cx = rx.clamp(min_x, max_x);
        let cy = ry.clamp(min_y, max_y);
        let mut score = (rank_idx as i64) * 5;
        let clamp_dist = i64::from((cx - rx).abs() + (cy - ry).abs());
        score += clamp_dist * 10;

        for &(px, py) in placed {
            let dx = i64::from(cx - px);
            let dy = i64::from(cy - py);
            let d2 = dx * dx + dy * dy;
            if d2 < min_sep_sq {
                score += 10_000 + (min_sep_sq - d2);
            }
        }
        if score < best_score {
            best_score = score;
            best = (cx, cy);
        }
    }
    best
}

fn draw_badge_with_radius(
    img: &mut RgbaImage,
    cx: i32,
    cy: i32,
    number: usize,
    badge_color: Rgba<u8>,
    radius: i32,
    forced_scale: Option<i32>,
) {
    let text_rgba = contrast_text_rgba_for_bg(badge_color);
    put_thick_pixel(img, cx, cy, radius, badge_color);

    let digits: Vec<usize> = number
        .to_string()
        .chars()
        .filter_map(|c| c.to_digit(10).map(|d| d as usize))
        .collect();
    if digits.is_empty() {
        return;
    }

    let scale = forced_scale.unwrap_or_else(|| if digits.len() == 1 { 2 } else { 1 });
    let glyph_w = 5 * scale;
    let glyph_h = 7 * scale;
    let gap = if scale > 1 { 2 } else { 1 };
    let total_w = (digits.len() as i32) * glyph_w + ((digits.len() as i32 - 1).max(0)) * gap;
    let start_x = cx - total_w / 2;
    let start_y = cy - glyph_h / 2;

    for (idx, &d) in digits.iter().enumerate() {
        let gx = start_x + (idx as i32) * (glyph_w + gap);
        let bitmap = DIGIT_5X7[d.min(9)];
        for (row_idx, &row_bits) in bitmap.iter().enumerate() {
            for col_idx in 0..5 {
                if (row_bits >> (4 - col_idx)) & 1 == 1 {
                    for sy in 0..scale {
                        for sx in 0..scale {
                            let px = gx + col_idx * scale + sx;
                            let py = start_y + (row_idx as i32) * scale + sy;
                            if px >= 0
                                && px < img.width() as i32
                                && py >= 0
                                && py < img.height() as i32
                            {
                                img.put_pixel(px as u32, py as u32, text_rgba);
                            }
                        }
                    }
                }
            }
        }
    }
}

fn draw_badge_in_rust(img: &mut RgbaImage, cx: i32, cy: i32, number: usize, badge_color: Rgba<u8>) {
    draw_badge_with_radius(img, cx, cy, number, badge_color, 13, None);
}

/// Compact Auto-SoM micro badge (`radius = 8`) for per-item numbering inside multi-element groups (P1-2).
pub fn draw_micro_som_badge_in_rust(
    img: &mut RgbaImage,
    cx: i32,
    cy: i32,
    index: usize,
    bg_color: Rgba<u8>,
) {
    draw_badge_with_radius(img, cx, cy, index, bg_color, 8, Some(1));
}

fn draw_rect_in_rust(img: &mut RgbaImage, r: ScreenRect, ox: i32, oy: i32, radius: i32, color: Rgba<u8>) {
    let x0 = r.x - ox;
    let y0 = r.y - oy;
    let x1 = x0 + r.w.max(2);
    let y1 = y0 + r.h.max(2);
    draw_line_thick(img, x0, y0, x1, y0, radius, color);
    draw_line_thick(img, x1, y0, x1, y1, radius, color);
    draw_line_thick(img, x1, y1, x0, y1, radius, color);
    draw_line_thick(img, x0, y1, x0, y0, radius, color);
}

fn blend_pixel_rgb(img: &mut RgbaImage, x: i32, y: i32, rgb: [u8; 3], alpha: f32) {
    let a = alpha.clamp(0.0, 1.0);
    if a <= 0.001 || x < 0 || y < 0 || x >= img.width() as i32 || y >= img.height() as i32 {
        return;
    }
    let dst = img.get_pixel_mut(x as u32, y as u32);
    let inv = 1.0 - a;
    dst[0] = (f32::from(rgb[0]) * a + f32::from(dst[0]) * inv)
        .round()
        .clamp(0.0, 255.0) as u8;
    dst[1] = (f32::from(rgb[1]) * a + f32::from(dst[1]) * inv)
        .round()
        .clamp(0.0, 255.0) as u8;
    dst[2] = (f32::from(rgb[2]) * a + f32::from(dst[2]) * inv)
        .round()
        .clamp(0.0, 255.0) as u8;
    dst[3] = 255;
}

fn point_to_segment_dist_sq(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let vx = bx - ax;
    let vy = by - ay;
    let len_sq = vx * vx + vy * vy;
    if len_sq <= 1e-6 {
        let dx = px - ax;
        let dy = py - ay;
        return dx * dx + dy * dy;
    }
    let t = (((px - ax) * vx + (py - ay) * vy) / len_sq).clamp(0.0, 1.0);
    let cx = ax + t * vx;
    let cy = ay + t * vy;
    let dx = px - cx;
    let dy = py - cy;
    dx * dx + dy * dy
}

fn apply_edge_glow_sample(img: &mut RgbaImage, px: i32, py: i32, dist_sq: f32, color: CaptureAnnotationColor) {
    const OUTER_RADIUS_SQ: f32 = 36.0; // 6px double-layer Gaussian reach
    if dist_sq > OUTER_RADIUS_SQ {
        return;
    }
    let dist = dist_sq.sqrt();
    let outer_g = (-dist_sq / (2.0 * 3.0 * 3.0)).exp();
    let inner_g = (-dist_sq / (2.0 * 1.35 * 1.35)).exp();
    let core = ((1.25 - dist) / 1.25).clamp(0.0, 1.0);

    match color {
        CaptureAnnotationColor::Blue => {
            blend_pixel_rgb(img, px, py, [0, 136, 255], outer_g * 0.62);
            blend_pixel_rgb(img, px, py, [56, 189, 248], inner_g * 0.86);
            blend_pixel_rgb(img, px, py, [224, 248, 255], core * 0.96);
        }
        CaptureAnnotationColor::Red => {
            blend_pixel_rgb(img, px, py, [239, 68, 68], outer_g * 0.60);
            blend_pixel_rgb(img, px, py, [248, 113, 113], inner_g * 0.84);
            blend_pixel_rgb(img, px, py, [255, 236, 236], core * 0.92);
        }
    }
}

fn draw_glow_chains_in_rust(
    img: &mut RgbaImage,
    chains: &[Vec<(f32, f32)>],
    ox: i32,
    oy: i32,
    color: CaptureAnnotationColor,
) {
    const GLOW_PAD: i32 = 6;
    const MAX_CHUNK_LEN: f32 = 48.0;
    const MAX_DENSE_PIXELS: usize = 512 * 512;

    let img_w = img.width() as i32;
    let img_h = img.height() as i32;
    if img_w <= 0 || img_h <= 0 {
        return;
    }

    let mut chunks: Vec<(f32, f32, f32, f32)> = Vec::new();
    let mut min_x = img_w;
    let mut min_y = img_h;
    let mut max_x = -1i32;
    let mut max_y = -1i32;

    for chain in chains {
        let pts: Vec<(f32, f32)> = chain
            .iter()
            .copied()
            .filter(|(x, y)| x.is_finite() && y.is_finite())
            .map(|(x, y)| (x - ox as f32, y - oy as f32))
            .collect();
        if pts.len() < 2 {
            continue;
        }
        for seg in pts.windows(2) {
            let (ax, ay) = seg[0];
            let (bx, by) = seg[1];
            let seg_len = (bx - ax).hypot(by - ay);
            let steps = ((seg_len / MAX_CHUNK_LEN).ceil() as usize).max(1);
            for s in 0..steps {
                let t0 = (s as f32) / (steps as f32);
                let t1 = ((s + 1) as f32) / (steps as f32);
                let x0 = ax + (bx - ax) * t0;
                let y0 = ay + (by - ay) * t0;
                let x1 = ax + (bx - ax) * t1;
                let y1 = ay + (by - ay) * t1;
                let c_min_x = (x0.min(x1).floor() as i32 - GLOW_PAD).clamp(0, img_w - 1);
                let c_min_y = (y0.min(y1).floor() as i32 - GLOW_PAD).clamp(0, img_h - 1);
                let c_max_x = (x0.max(x1).ceil() as i32 + GLOW_PAD).clamp(0, img_w - 1);
                let c_max_y = (y0.max(y1).ceil() as i32 + GLOW_PAD).clamp(0, img_h - 1);
                if c_max_x < c_min_x || c_max_y < c_min_y {
                    continue;
                }
                min_x = min_x.min(c_min_x);
                min_y = min_y.min(c_min_y);
                max_x = max_x.max(c_max_x);
                max_y = max_y.max(c_max_y);
                chunks.push((x0, y0, x1, y1));
            }
        }
    }

    if chunks.is_empty() || max_x < min_x || max_y < min_y {
        return;
    }

    let bw = (max_x - min_x + 1) as usize;
    let bh = (max_y - min_y + 1) as usize;
    let r_sq = (GLOW_PAD * GLOW_PAD) as f32;

    if bw.saturating_mul(bh) <= MAX_DENSE_PIXELS {
        let mut dist_grid = vec![f32::INFINITY; bw * bh];
        for (ax, ay, bx, by) in chunks {
            let x0 = (ax.min(bx).floor() as i32 - GLOW_PAD).clamp(min_x, max_x);
            let y0 = (ay.min(by).floor() as i32 - GLOW_PAD).clamp(min_y, max_y);
            let x1 = (ax.max(bx).ceil() as i32 + GLOW_PAD).clamp(min_x, max_x);
            let y1 = (ay.max(by).ceil() as i32 + GLOW_PAD).clamp(min_y, max_y);
            for py in y0..=y1 {
                let row = ((py - min_y) as usize) * bw;
                let fy = py as f32;
                for px in x0..=x1 {
                    let d2 = point_to_segment_dist_sq(px as f32, fy, ax, ay, bx, by);
                    if d2 <= r_sq {
                        let idx = row + (px - min_x) as usize;
                        if d2 < dist_grid[idx] {
                            dist_grid[idx] = d2;
                        }
                    }
                }
            }
        }
        for (idx, d2) in dist_grid.into_iter().enumerate() {
            if d2 <= r_sq {
                let px = min_x + (idx % bw) as i32;
                let py = min_y + (idx / bw) as i32;
                apply_edge_glow_sample(img, px, py, d2, color);
            }
        }
    } else {
        let mut sparse: std::collections::HashMap<(i32, i32), f32> =
            std::collections::HashMap::new();
        for (ax, ay, bx, by) in chunks {
            let x0 = (ax.min(bx).floor() as i32 - GLOW_PAD).clamp(0, img_w - 1);
            let y0 = (ay.min(by).floor() as i32 - GLOW_PAD).clamp(0, img_h - 1);
            let x1 = (ax.max(bx).ceil() as i32 + GLOW_PAD).clamp(0, img_w - 1);
            let y1 = (ay.max(by).ceil() as i32 + GLOW_PAD).clamp(0, img_h - 1);
            for py in y0..=y1 {
                let fy = py as f32;
                for px in x0..=x1 {
                    let d2 = point_to_segment_dist_sq(px as f32, fy, ax, ay, bx, by);
                    if d2 <= r_sq {
                        sparse
                            .entry((px, py))
                            .and_modify(|prev| {
                                if d2 < *prev {
                                    *prev = d2;
                                }
                            })
                            .or_insert(d2);
                    }
                }
            }
        }
        for ((px, py), d2) in sparse {
            apply_edge_glow_sample(img, px, py, d2, color);
        }
    }
}

fn draw_point_anchor_in_rust(
    img: &mut RgbaImage,
    ax: f32,
    ay: f32,
    ox: i32,
    oy: i32,
    color: CaptureAnnotationColor,
) {
    if !ax.is_finite() || !ay.is_finite() {
        return;
    }
    let lx = ax - ox as f32;
    let ly = ay - oy as f32;
    let r = 6i32;
    let x0 = (lx.floor() as i32 - r).max(0);
    let y0 = (ly.floor() as i32 - r).max(0);
    let x1 = (lx.ceil() as i32 + r).min(img.width() as i32 - 1);
    let y1 = (ly.ceil() as i32 + r).min(img.height() as i32 - 1);
    for py in y0..=y1 {
        for px in x0..=x1 {
            let dx = px as f32 - lx;
            let dy = py as f32 - ly;
            let d2 = dx * dx + dy * dy;
            if d2 <= (r * r) as f32 {
                apply_edge_glow_sample(img, px, py, d2, color);
            }
        }
    }
}

fn draw_checkmark_badge_in_rust(img: &mut RgbaImage, cx: i32, cy: i32, accent: Rgba<u8>) {
    let white = Rgba([255, 255, 255, 255]);
    put_thick_pixel(img, cx, cy, 5, accent);
    draw_line_thick(img, cx - 3, cy, cx - 1, cy + 2, 0, white);
    draw_line_thick(img, cx - 1, cy + 2, cx + 3, cy - 2, 0, white);
}

/// Draws a conforming `CapturedGeometry` highlight directly onto `img` (shifted by `(-ox, -oy)`),
/// strictly honoring the geometry's true shape without drawing fallback axis-aligned 2D boxes for
/// `RotatedRect`, `Polyline`, `EdgeChain3D`, or `MultiNode`.
///
/// Returns a suggested `(badge_x, badge_y)` anchor in image pixel coordinates.
pub fn draw_geometry_annotation(
    img: &mut RgbaImage,
    geometry: &CapturedGeometry,
    ox: i32,
    oy: i32,
    color: CaptureAnnotationColor,
) -> Option<(i32, i32)> {
    let accent = color.rgba();
    match geometry {
        CapturedGeometry::Rect { rect } => {
            if rect.w <= 0 || rect.h <= 0 {
                return None;
            }
            draw_rect_in_rust(img, *rect, ox, oy, 2, accent);
            let x1 = (rect.x - ox) + rect.w.max(2);
            let y0 = rect.y - oy;
            Some((x1 + 10, y0 - 8))
        }
        CapturedGeometry::RotatedRect {
            cx,
            cy,
            w,
            h,
            angle_deg,
        } => {
            if !cx.is_finite()
                || !cy.is_finite()
                || !w.is_finite()
                || !h.is_finite()
                || !angle_deg.is_finite()
                || *w <= 0.0
                || *h <= 0.0
            {
                return None;
            }
            let rad = angle_deg.to_radians();
            let cos_a = rad.cos();
            let sin_a = rad.sin();
            let hw = w.max(2.0) * 0.5;
            let hh = h.max(2.0) * 0.5;
            let local = [(-hw, -hh), (hw, -hh), (hw, hh), (-hw, hh)];
            let corners: [(i32, i32); 4] = local.map(|(lx, ly)| {
                let sx = cx + lx * cos_a - ly * sin_a;
                let sy = cy + lx * sin_a + ly * cos_a;
                ((sx - ox as f32).round() as i32, (sy - oy as f32).round() as i32)
            });
            for i in 0..4 {
                let (x0, y0) = corners[i];
                let (x1, y1) = corners[(i + 1) % 4];
                draw_line_thick(img, x0, y0, x1, y1, 2, accent);
            }
            let badge_corner = corners
                .iter()
                .copied()
                .max_by_key(|&(x, y)| x - y)
                .unwrap_or(corners[1]);
            Some((badge_corner.0 + 10, badge_corner.1 - 8))
        }
        CapturedGeometry::Polyline { points, closed } => {
            let valid: Vec<(f32, f32)> = points
                .iter()
                .copied()
                .filter(|(x, y)| x.is_finite() && y.is_finite())
                .collect();
            if valid.is_empty() {
                return None;
            }
            if valid.len() == 1 {
                let (ax, ay) = valid[0];
                draw_point_anchor_in_rust(img, ax, ay, ox, oy, color);
                return Some((
                    (ax - ox as f32).round() as i32 + 14,
                    (ay - oy as f32).round() as i32 - 14,
                ));
            }
            let img_pts: Vec<(i32, i32)> = valid
                .iter()
                .map(|&(sx, sy)| ((sx - ox as f32).round() as i32, (sy - oy as f32).round() as i32))
                .collect();
            for pair in img_pts.windows(2) {
                draw_line_thick(img, pair[0].0, pair[0].1, pair[1].0, pair[1].1, 2, accent);
            }
            if *closed && img_pts.len() >= 3 {
                let first = img_pts[0];
                let last = *img_pts.last().unwrap_or(&first);
                draw_line_thick(img, last.0, last.1, first.0, first.1, 2, accent);
            }
            Some((img_pts[0].0 + 14, img_pts[0].1 - 14))
        }
        CapturedGeometry::EdgeChain3D { chains, anchor } => {
            let has_drawable_chain = chains
                .iter()
                .any(|c| c.iter().filter(|(x, y)| x.is_finite() && y.is_finite()).count() >= 2);
            if has_drawable_chain {
                draw_glow_chains_in_rust(img, chains, ox, oy, color);
            } else if anchor.0.is_finite() && anchor.1.is_finite() {
                draw_point_anchor_in_rust(img, anchor.0, anchor.1, ox, oy, color);
            } else {
                return None;
            }
            let (ax, ay) = if anchor.0.is_finite() && anchor.1.is_finite() {
                *anchor
            } else {
                chains
                    .iter()
                    .find_map(|c| c.first().copied().filter(|(x, y)| x.is_finite() && y.is_finite()))
                    .unwrap_or((ox as f32 + 24.0, oy as f32 + 24.0))
            };
            Some((
                (ax - ox as f32).round() as i32 + 16,
                (ay - oy as f32).round() as i32 - 14,
            ))
        }
        CapturedGeometry::MultiNode { nodes } => {
            let mut first_valid: Option<ScreenRect> = None;
            for &nr in nodes {
                if nr.w <= 2 || nr.h <= 2 {
                    continue;
                }
                if first_valid.is_none() {
                    first_valid = Some(nr);
                }
                draw_rect_in_rust(img, nr, ox, oy, 2, accent);
                if nr.w >= 16 && nr.h >= 16 {
                    let cx = (nr.x - ox) + nr.w - 8;
                    let cy = (nr.y - oy) + 8;
                    draw_checkmark_badge_in_rust(img, cx, cy, accent);
                }
            }
            first_valid.map(|r| ((r.x - ox) + r.w.max(2) + 10, (r.y - oy) - 8))
        }
    }
}

/// Renders a numbered annotation image in pure Rust using `CapturedGeometry` (preserving `raw.image`
/// untouched). Used as both a standalone headless renderer and overlay-compose fallback.
pub fn annotate_geometry_rgba_in_rust(
    raw: &RawScreenCapture,
    geometry: &CapturedGeometry,
    number: usize,
    color: CaptureAnnotationColor,
) -> RgbaImage {
    let mut img = raw.image.clone();
    let accent = color.rgba();
    let ox = raw.origin_x;
    let oy = raw.origin_y;
    let img_w = img.width() as i32;
    let img_h = img.height() as i32;
    let anchor = draw_geometry_annotation(&mut img, geometry, ox, oy, color);
    let (badge_x, badge_y) = match geometry {
        CapturedGeometry::Rect { rect } if rect.w > 0 && rect.h > 0 => choose_optimal_badge_pos(
            ScreenRect {
                x: rect.x - ox,
                y: rect.y - oy,
                w: rect.w,
                h: rect.h,
            },
            img_w,
            img_h,
            13,
            &[],
        ),
        _ => {
            let max_x = (img_w - 16).max(16);
            let max_y = (img_h - 16).max(16);
            let (bx, by) = anchor.unwrap_or((24, 24));
            (bx.clamp(16, max_x), by.clamp(16, max_y))
        }
    };
    draw_badge_in_rust(&mut img, badge_x, badge_y, number, accent);
    img
}

pub fn annotate_rgba_in_rust_with_color(
    raw: &RawScreenCapture,
    rect: Option<ScreenRect>,
    item_rects: &[ScreenRect],
    strokes: &[(i32, i32)],
    number: usize,
    color: CaptureAnnotationColor,
) -> RgbaImage {
    let mut img = raw.image.clone();
    let accent = color.rgba();
    let ox = raw.origin_x;
    let oy = raw.origin_y;
    let img_w = img.width() as i32;
    let img_h = img.height() as i32;
    let mut badge_x = 24;
    let mut badge_y = 24;

    // Draw individual foreground element boxes first (e.g. blue box/lasso element group)
    for &ir in item_rects {
        if ir.w > 2 && ir.h > 2 {
            draw_rect_in_rust(&mut img, ir, ox, oy, 1, accent);
        }
    }

    if strokes.len() > 1 {
        for pair in strokes.windows(2) {
            let (x0, y0) = (pair[0].0 - ox, pair[0].1 - oy);
            let (x1, y1) = (pair[1].0 - ox, pair[1].1 - oy);
            draw_line_thick(&mut img, x0, y0, x1, y1, 2, accent);
        }
        badge_x = (strokes[0].0 - ox + 14).clamp(16, (img_w - 16).max(16));
        badge_y = (strokes[0].1 - oy - 14).clamp(16, (img_h - 16).max(16));
    } else if let Some(r) = rect {
        draw_rect_in_rust(&mut img, r, ox, oy, 2, accent);
        (badge_x, badge_y) = choose_optimal_badge_pos(
            ScreenRect {
                x: r.x - ox,
                y: r.y - oy,
                w: r.w,
                h: r.h,
            },
            img_w,
            img_h,
            13,
            &[],
        );
    }

    if item_rects.len() >= 2 {
        let som_bg = Rgba([2, 132, 199, 255]); // #0284C7 Auto-SoM cyan-blue
        let mut placed = vec![(badge_x, badge_y)];
        for (idx, &ir) in item_rects.iter().take(24).enumerate() {
            if ir.w <= 8 || ir.h <= 8 {
                continue;
            }
            let local_ir = ScreenRect {
                x: ir.x - ox,
                y: ir.y - oy,
                w: ir.w,
                h: ir.h,
            };
            let (mx, my) = choose_optimal_badge_pos(local_ir, img_w, img_h, 8, &placed);
            draw_micro_som_badge_in_rust(&mut img, mx, my, idx + 1, som_bg);
            placed.push((mx, my));
        }
    }

    draw_badge_in_rust(&mut img, badge_x, badge_y, number, accent);
    img
}

pub fn annotate_rgba_in_rust(
    raw: &RawScreenCapture,
    rect: Option<ScreenRect>,
    strokes: &[(i32, i32)],
    number: usize,
) -> RgbaImage {
    annotate_rgba_in_rust_with_color(raw, rect, &[], strokes, number, CaptureAnnotationColor::Red)
}

#[allow(dead_code)]
pub fn save_annotated_capture(
    app: &AppHandle,
    raw: &RawScreenCapture,
    rect: Option<ScreenRect>,
    strokes: &[(i32, i32)],
    number: usize,
    cfg: &AppConfig,
) -> Result<PathBuf> {
    let captures_dir = AppConfig::captures_dir();
    fs::create_dir_all(&captures_dir).context("failed to create captures dir")?;
    let filename = format!("pick-{}-{}.png", now_unix_millis(), number);
    let out_path = captures_dir.join(filename);

    // Attempt crisp HTML5 canvas composition via overlay webview first (400ms budget)
    let mut composed_bytes: Option<Vec<u8>> = None;
    if let (Some(ov), Some(shared)) = (
        app.get_webview_window("overlay"),
        app.try_state::<AppShared>(),
    ) {
        let mut png_buf = Vec::new();
        if raw
            .image
            .write_to(&mut Cursor::new(&mut png_buf), ImageFormat::Png)
            .is_ok()
        {
            let b64 = base64::engine::general_purpose::STANDARD.encode(&png_buf);
            let req_id = format!("cmp-{}-{}", now_unix_millis(), number);
            let (tx, rx) = mpsc::channel::<String>();
            if let Ok(mut map) = shared.compose_waiters.lock() {
                map.insert(req_id.clone(), tx);
            }

            let stroke_json: Vec<serde_json::Value> = strokes
                .iter()
                .map(|&(x, y)| serde_json::json!({ "x": x, "y": y }))
                .collect();

            let _ = ov.emit(
                "pen:compose",
                serde_json::json!({
                    "id": req_id,
                    "pngBase64": b64,
                    "originX": raw.origin_x,
                    "originY": raw.origin_y,
                    "rect": rect,
                    "strokes": stroke_json,
                    "n": number,
                }),
            );

            if let Ok(data_url) = rx.recv_timeout(Duration::from_millis(400)) {
                if let Some(stripped) = data_url.strip_prefix("data:image/png;base64,") {
                    if let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(stripped)
                    {
                        if !decoded.is_empty() {
                            composed_bytes = Some(decoded);
                        }
                    }
                }
            } else if let Ok(mut map) = shared.compose_waiters.lock() {
                map.remove(&req_id);
            }
        }
    }

    if let Some(bytes) = composed_bytes {
        fs::write(&out_path, bytes).context("failed to write overlay-composed PNG")?;
    } else {
        let fallback_img = annotate_rgba_in_rust(raw, rect, strokes, number);
        fallback_img
            .save_with_format(&out_path, ImageFormat::Png)
            .context("failed to save rust-annotated PNG")?;
    }

    register_saved_capture(&out_path, cfg);
    Ok(out_path)
}

/// Saves BOTH the annotated PNG (blue or red box/strokes + numbered badge) and the 1:1 aligned
/// unoccluded clean reference PNG in a single PNG-encode pass, writing the clean PNG while the
/// overlay canvas composites the annotation in parallel.
#[allow(clippy::too_many_arguments)]
pub fn save_dual_captures_ex(
    app: &AppHandle,
    raw: &RawScreenCapture,
    rect: Option<ScreenRect>,
    item_rects: &[ScreenRect],
    strokes: &[(i32, i32)],
    number: usize,
    color: CaptureAnnotationColor,
    cfg: &AppConfig,
) -> (Option<PathBuf>, Option<PathBuf>) {
    let captures_dir = AppConfig::captures_dir();
    if fs::create_dir_all(&captures_dir).is_err() {
        return (None, None);
    }
    let ts = now_unix_millis();
    let annot_path = captures_dir.join(format!("pick-{ts}-{number}.png"));
    let clean_path = captures_dir.join(format!("pick-{ts}-{number}-clean.png"));

    let mut png_buf = Vec::new();
    let encoded_ok = raw
        .image
        .write_to(&mut Cursor::new(&mut png_buf), ImageFormat::Png)
        .is_ok();

    // Kick off overlay canvas composition first so it overlaps disk write of the clean PNG!
    let mut compose_rx: Option<(String, mpsc::Receiver<String>)> = None;
    if encoded_ok {
        if let (Some(ov), Some(shared)) = (
            app.get_webview_window("overlay"),
            app.try_state::<AppShared>(),
        ) {
            let b64 = base64::engine::general_purpose::STANDARD.encode(&png_buf);
            let req_id = format!("cmp-{ts}-{number}");
            let (tx, rx) = mpsc::channel::<String>();
            if let Ok(mut map) = shared.compose_waiters.lock() {
                map.insert(req_id.clone(), tx);
            }
            let stroke_json: Vec<serde_json::Value> = strokes
                .iter()
                .map(|&(x, y)| serde_json::json!({ "x": x, "y": y }))
                .collect();
            let _ = ov.emit(
                "pen:compose",
                serde_json::json!({
                    "id": req_id,
                    "pngBase64": b64,
                    "originX": raw.origin_x,
                    "originY": raw.origin_y,
                    "rect": rect,
                    "itemRects": item_rects,
                    "strokes": stroke_json,
                    "color": color.as_str(),
                    "n": number,
                }),
            );
            compose_rx = Some((req_id, rx));
        }
    }

    // Write clean reference PNG directly from the already-encoded bytes (zero second PNG encode!)
    let clean_written = (encoded_ok && fs::write(&clean_path, &png_buf).is_ok())
        || raw.image.save_with_format(&clean_path, ImageFormat::Png).is_ok();
    let saved_clean = if clean_written {
        register_saved_capture(&clean_path, cfg);
        Some(clean_path)
    } else {
        None
    };

    let mut composed_bytes: Option<Vec<u8>> = None;
    if let Some((req_id, rx)) = compose_rx {
        if let Ok(data_url) = rx.recv_timeout(Duration::from_millis(400)) {
            if let Some(stripped) = data_url.strip_prefix("data:image/png;base64,") {
                if let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(stripped) {
                    if !decoded.is_empty() {
                        composed_bytes = Some(decoded);
                    }
                }
            }
        } else if let Some(shared) = app.try_state::<AppShared>() {
            if let Ok(mut map) = shared.compose_waiters.lock() {
                map.remove(&req_id);
            }
        }
    }

    let saved_annot = if let Some(bytes) = composed_bytes {
        if fs::write(&annot_path, bytes).is_ok() {
            register_saved_capture(&annot_path, cfg);
            Some(annot_path)
        } else {
            None
        }
    } else {
        let fallback_img =
            annotate_rgba_in_rust_with_color(raw, rect, item_rects, strokes, number, color);
        if fallback_img
            .save_with_format(&annot_path, ImageFormat::Png)
            .is_ok()
        {
            register_saved_capture(&annot_path, cfg);
            Some(annot_path)
        } else {
            None
        }
    };

    (saved_annot, saved_clean)
}

/// Saves BOTH the annotated red-doodle PNG and the unoccluded clean reference PNG in a single pass.
pub fn save_red_dual_captures(
    app: &AppHandle,
    raw: &RawScreenCapture,
    rect: Option<ScreenRect>,
    strokes: &[(i32, i32)],
    number: usize,
    cfg: &AppConfig,
) -> (Option<PathBuf>, Option<PathBuf>) {
    save_dual_captures_ex(
        app,
        raw,
        rect,
        &[],
        strokes,
        number,
        CaptureAnnotationColor::Red,
        cfg,
    )
}

/// Saves BOTH the blue-bordered/blue-badged annotated PNG and the 1:1 unoccluded clean reference PNG.
pub fn save_blue_dual_captures(
    app: &AppHandle,
    raw: &RawScreenCapture,
    rect: Option<ScreenRect>,
    item_rects: &[ScreenRect],
    strokes: &[(i32, i32)],
    number: usize,
    cfg: &AppConfig,
) -> (Option<PathBuf>, Option<PathBuf>) {
    save_dual_captures_ex(
        app,
        raw,
        rect,
        item_rects,
        strokes,
        number,
        CaptureAnnotationColor::Blue,
        cfg,
    )
}

/// Saves BOTH a geometry-conforming annotated PNG (`CapturedGeometry`) and the 1:1 unoccluded
/// clean reference PNG, delegating first to the overlay HTML5 canvas (`pen:compose` with
/// `geometry`) and falling back to `annotate_geometry_rgba_in_rust` on timeout.
pub fn save_dual_captures_with_geometry(
    app: &AppHandle,
    raw: &RawScreenCapture,
    geometry: &CapturedGeometry,
    number: usize,
    color: CaptureAnnotationColor,
    cfg: &AppConfig,
) -> (Option<PathBuf>, Option<PathBuf>) {
    let captures_dir = AppConfig::captures_dir();
    if fs::create_dir_all(&captures_dir).is_err() {
        return (None, None);
    }
    let ts = now_unix_millis();
    let annot_path = captures_dir.join(format!("pick-{ts}-{number}.png"));
    let clean_path = captures_dir.join(format!("pick-{ts}-{number}-clean.png"));

    let mut png_buf = Vec::new();
    let encoded_ok = raw
        .image
        .write_to(&mut Cursor::new(&mut png_buf), ImageFormat::Png)
        .is_ok();

    let mut compose_rx: Option<(String, mpsc::Receiver<String>)> = None;
    if encoded_ok {
        if let (Some(ov), Some(shared)) = (
            app.get_webview_window("overlay"),
            app.try_state::<AppShared>(),
        ) {
            let b64 = base64::engine::general_purpose::STANDARD.encode(&png_buf);
            let req_id = format!("cmp-{ts}-{number}");
            let (tx, rx) = mpsc::channel::<String>();
            if let Ok(mut map) = shared.compose_waiters.lock() {
                map.insert(req_id.clone(), tx);
            }
            let _ = ov.emit(
                "pen:compose",
                serde_json::json!({
                    "id": req_id,
                    "pngBase64": b64,
                    "originX": raw.origin_x,
                    "originY": raw.origin_y,
                    "geometry": geometry,
                    "color": color.as_str(),
                    "n": number,
                }),
            );
            compose_rx = Some((req_id, rx));
        }
    }

    let clean_written = (encoded_ok && fs::write(&clean_path, &png_buf).is_ok())
        || raw.image.save_with_format(&clean_path, ImageFormat::Png).is_ok();
    let saved_clean = if clean_written {
        register_saved_capture(&clean_path, cfg);
        Some(clean_path)
    } else {
        None
    };

    let mut composed_bytes: Option<Vec<u8>> = None;
    if let Some((req_id, rx)) = compose_rx {
        if let Ok(data_url) = rx.recv_timeout(Duration::from_millis(400)) {
            if let Some(stripped) = data_url.strip_prefix("data:image/png;base64,") {
                if let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(stripped) {
                    if !decoded.is_empty() {
                        composed_bytes = Some(decoded);
                    }
                }
            }
        } else if let Some(shared) = app.try_state::<AppShared>() {
            if let Ok(mut map) = shared.compose_waiters.lock() {
                map.remove(&req_id);
            }
        }
    }

    let saved_annot = if let Some(bytes) = composed_bytes {
        if fs::write(&annot_path, bytes).is_ok() {
            register_saved_capture(&annot_path, cfg);
            Some(annot_path)
        } else {
            None
        }
    } else {
        let fallback_img = annotate_geometry_rgba_in_rust(raw, geometry, number, color);
        if fallback_img
            .save_with_format(&annot_path, ImageFormat::Png)
            .is_ok()
        {
            register_saved_capture(&annot_path, cfg);
            Some(annot_path)
        } else {
            None
        }
    };

    (saved_annot, saved_clean)
}

fn percent_decode_utf8_uri_path(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Pure parser extracting annotated + clean screenshot paths from a structured `[DSB-PICK]` capsule
/// or an `atp.ctx/1` `router.json` file link.
pub fn parse_screenshot_paths_from_text(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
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

    let mut rest = text;
    while let Some(idx) = rest.find("file:///") {
        let after = &rest[idx + 8..];
        let end = after
            .find(|c: char| c.is_whitespace() || c == ')' || c == ']' || c == '"')
            .unwrap_or(after.len());
        let encoded = &after[..end];
        if encoded.to_ascii_lowercase().ends_with("router.json") {
            let decoded = percent_decode_utf8_uri_path(encoded);
            let router_path = Path::new(&decoded);
            if crate::win32_util::is_safe_local_non_unc_path(router_path) {
                if let (Ok(canon_dir), Ok(canon_router)) = (
                    fs::canonicalize(AppConfig::captures_dir()),
                    fs::canonicalize(router_path),
                ) {
                    if canon_router.is_file() && canon_router.starts_with(&canon_dir) {
                        for img in crate::pick::context_tree::extract_visual_paths_from_router_file(
                            &canon_router,
                        ) {
                            if seen.insert(img.to_ascii_lowercase()) {
                                out.push(img);
                            }
                        }
                    }
                }
            }
        }
        rest = &after[end..];
    }

    out
}

fn is_allowed_capture_image_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "webp"
            )
        })
        .unwrap_or(false)
}

/// Extracts existing screenshot image paths strictly confined within `AppConfig::captures_dir()`.
pub fn extract_existing_screenshot_paths(text: &str) -> Vec<PathBuf> {
    let Ok(canon_captures_dir) = fs::canonicalize(AppConfig::captures_dir()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for raw in parse_screenshot_paths_from_text(text) {
        let p = PathBuf::from(&raw);
        if !crate::win32_util::is_safe_local_non_unc_path(&p) || !is_allowed_capture_image_ext(&p) {
            continue;
        }
        let Ok(canon_file) = fs::canonicalize(&p) else {
            continue;
        };
        if canon_file.is_file()
            && canon_file.starts_with(&canon_captures_dir)
            && seen.insert(canon_file.to_string_lossy().to_ascii_lowercase())
        {
            out.push(p);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn purges_after_20_subsequent_sent_messages() {
        let mut idx = CaptureIndex::default();
        idx.record_new_capture("cap1.png".into(), 1000, 20, 60);
        assert_eq!(idx.items.len(), 1);

        // First send attaches cap1 at seq=1
        let evicted = idx.on_message_sent(1010, 20, 60);
        assert!(evicted.is_empty());
        assert_eq!(idx.items[0].attached_at_msg_seq, Some(1));

        // Next 19 sends (seq 2..=20): diff is 19 < 20, still kept
        for step in 0..19 {
            let ev = idx.on_message_sent(1020 + step, 20, 60);
            assert!(ev.is_empty());
        }
        assert_eq!(idx.items.len(), 1);

        // 20th subsequent send (seq=21, 21 - 1 == 20): evicted!
        let ev = idx.on_message_sent(1100, 20, 60);
        assert_eq!(ev, vec!["cap1.png".to_string()]);
        assert!(idx.items.is_empty());
    }

    #[test]
    fn purges_unsent_orphans_after_60_minutes() {
        let mut idx = CaptureIndex::default();
        idx.record_new_capture("orphan.png".into(), 1000, 20, 60);

        // At +59 minutes (3540s), still alive
        let ev1 = idx.purge_expired(1000 + 3540, 20, 60);
        assert!(ev1.is_empty());
        assert_eq!(idx.items.len(), 1);

        // At +60 minutes (3600s), purged!
        let ev2 = idx.purge_expired(1000 + 3600, 20, 60);
        assert_eq!(ev2, vec!["orphan.png".to_string()]);
        assert!(idx.items.is_empty());
    }

    #[test]
    fn blue_vs_red_rust_annotation_draws_distinct_colors_and_preserves_clean_source() {
        let base = RgbaImage::from_pixel(200, 120, Rgba([24, 24, 27, 255]));
        let raw = RawScreenCapture {
            image: base.clone(),
            origin_x: 0,
            origin_y: 0,
        };
        let rect = ScreenRect {
            x: 30,
            y: 25,
            w: 80,
            h: 40,
        };
        let item_rects = [ScreenRect {
            x: 40,
            y: 35,
            w: 24,
            h: 18,
        }];

        let blue_img = annotate_rgba_in_rust_with_color(
            &raw,
            Some(rect),
            &item_rects,
            &[],
            3,
            CaptureAnnotationColor::Blue,
        );
        let red_img = annotate_rgba_in_rust_with_color(
            &raw,
            Some(rect),
            &[],
            &[],
            3,
            CaptureAnnotationColor::Red,
        );

        // Border pixel on top edge of rect is crisp blue for blue-box picks, red for red picks
        assert_eq!(*blue_img.get_pixel(50, 25), CaptureAnnotationColor::Blue.rgba());
        assert_eq!(*red_img.get_pixel(50, 25), CaptureAnnotationColor::Red.rgba());
        // Item sub-box pixel is also drawn in blue on the blue element group image
        assert_eq!(*blue_img.get_pixel(50, 35), CaptureAnnotationColor::Blue.rgba());
        // Original clean image buffer remains 100% unmutated / unoccluded
        assert_eq!(*raw.image.get_pixel(50, 25), Rgba([24, 24, 27, 255]));
    }

    #[test]
    fn capture_index_save_is_atomic_and_concurrent_updates_preserve_all_entries() {
        let dir = std::env::temp_dir().join(format!("atp-cap-idx-{}-{}", std::process::id(), now_unix_millis()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let handles: Vec<_> = (0..8usize)
            .map(|t| {
                let d = dir.clone();
                std::thread::spawn(move || {
                    for i in 0..4usize {
                        let ev = update_capture_index_locked(&d, |idx| {
                            idx.record_new_capture(format!("cap-t{t}-{i}.png"), 1_000_000, 100, 60)
                        });
                        assert!(ev.is_empty());
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
        assert_eq!(CaptureIndex::load(&dir).items.len(), 32);
        let has_tmp = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .any(|e| e.file_name().to_string_lossy().contains(".tmp."));
        assert!(!has_tmp, "temp capture index files leaked");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn strict_print_window_allowlist_blocks_cad_dcc_office_wps_and_unknown_external_apps() {
        let own_pid = 4242u32;
        let external_pid = 9001u32;

        // Null HWND and zero PID must never invoke PrintWindow
        assert!(is_print_window_unsafe_hwnd(HWND::default()));
        assert!(capture_hwnd_via_print_window(HWND::default()).is_err());
        assert!(is_print_window_unsafe_process(0, own_pid, "notepad.exe"));

        // All CAD / DCC / Office / WPS processes MUST be blocked from PrintWindow -> BitBlt only
        let blocked_exes = [
            "sldworks.exe",
            "SLDWORKS.EXE",
            "acad.exe",
            "acadlt.exe",
            "ugraf.exe",
            "cnext.exe",
            "catstart.exe",
            "photoshop.exe",
            "blender.exe",
            "wps.exe",
            "wpp.exe",
            "et.exe",
            "wpsoffice.exe",
            "winword.exe",
            "excel.exe",
            "powerpnt.exe",
            "visio.exe",
            "acrobat.exe",
            // Default-deny: general external apps also default to read-only BitBlt
            "msedge.exe",
            "chrome.exe",
            "code.exe",
            "explorer.exe",
            "unknown_cad.exe",
            "",
        ];
        for exe in blocked_exes {
            assert!(
                !is_print_window_safe_exe(exe),
                "exe `{exe}` must NOT be in PrintWindow safe allowlist"
            );
            assert!(
                is_print_window_unsafe_process(external_pid, own_pid, exe),
                "hotpath PrintWindow must be blocked for external exe `{exe}`"
            );
        }

        // Own ATP process remains permitted for WDA_EXCLUDEFROMCAPTURE self-pick via RAII guard
        assert!(!is_print_window_unsafe_process(
            own_pid,
            own_pid,
            "anything-to-prompt.exe"
        ));
    }

    #[test]
    fn draw_geometry_annotation_rotated_rect_draws_rotated_edges_and_no_aabb_corners() {
        let bg = Rgba([20, 20, 24, 255]);
        let mut img = RgbaImage::from_pixel(220, 220, bg);
        // 45-degree rotated rectangle centered at (110, 110), w=80, h=40
        // Rotated corners approx: (96, 68), (152, 124), (124, 152), (68, 96)
        // AABB is approx [68..152, 68..152]; its 4 corners (68,68), (152,68), (152,152), (68,152) must stay bg!
        let geom = CapturedGeometry::RotatedRect {
            cx: 110.0,
            cy: 110.0,
            w: 80.0,
            h: 40.0,
            angle_deg: 45.0,
        };
        let anchor = draw_geometry_annotation(&mut img, &geom, 0, 0, CaptureAnnotationColor::Blue);
        assert!(anchor.is_some());

        let blue = CaptureAnnotationColor::Blue.rgba();
        // Midpoint of top-right rotated edge: between (96, 68) and (152, 124) -> (124, 96)
        assert_eq!(*img.get_pixel(124, 96), blue);
        // Midpoint of bottom-left rotated edge: between (124, 152) and (68, 96) -> (96, 124)
        assert_eq!(*img.get_pixel(96, 124), blue);
        // Center remains untouched background (hollow outline)
        assert_eq!(*img.get_pixel(110, 110), bg);
        // All 4 axis-aligned bounding-box corners MUST remain background (no AABB drawn)
        for (x, y) in [(68, 68), (152, 68), (152, 152), (68, 152)] {
            assert_eq!(
                *img.get_pixel(x, y),
                bg,
                "axis-aligned bbox corner ({x},{y}) must not be drawn for RotatedRect"
            );
        }
    }

    #[test]
    fn draw_geometry_annotation_polyline_draws_segments_and_closing_edge_without_aabb() {
        let bg = Rgba([18, 20, 26, 255]);
        let mut open_img = RgbaImage::from_pixel(220, 180, bg);
        let open_poly = CapturedGeometry::Polyline {
            points: vec![(30.0, 30.0), (110.0, 30.0), (170.0, 130.0)],
            closed: false,
        };
        assert!(draw_geometry_annotation(&mut open_img, &open_poly, 0, 0, CaptureAnnotationColor::Blue).is_some());

        let blue = CaptureAnnotationColor::Blue.rgba();
        // Segment 1 midpoint (70, 30) and segment 2 midpoint (140, 80) are drawn
        assert_eq!(*open_img.get_pixel(70, 30), blue);
        assert_eq!(*open_img.get_pixel(140, 80), blue);
        // Unused AABB corners (30, 130) and (170, 30) remain background
        assert_eq!(*open_img.get_pixel(30, 130), bg);
        assert_eq!(*open_img.get_pixel(170, 30), bg);
        // Closing chord midpoint (100, 80) is NOT drawn when closed=false
        assert_eq!(*open_img.get_pixel(100, 80), bg);

        let mut closed_img = RgbaImage::from_pixel(220, 180, bg);
        let closed_poly = CapturedGeometry::Polyline {
            points: vec![(30.0, 30.0), (110.0, 30.0), (170.0, 130.0)],
            closed: true,
        };
        assert!(draw_geometry_annotation(&mut closed_img, &closed_poly, 0, 0, CaptureAnnotationColor::Blue).is_some());
        // Closing edge from (170, 130) back to (30, 30) passes through (100, 80)
        assert_eq!(*closed_img.get_pixel(100, 80), blue);
        // AABB corners still untouched
        assert_eq!(*closed_img.get_pixel(30, 130), bg);
        assert_eq!(*closed_img.get_pixel(170, 30), bg);
    }

    #[test]
    fn draw_geometry_annotation_edge_chain_3d_draws_glow_curve_with_zero_2d_bbox() {
        let bg = Rgba([16, 18, 22, 255]);
        let mut img = RgbaImage::from_pixel(220, 180, bg);
        let geom = CapturedGeometry::EdgeChain3D {
            chains: vec![vec![(30.0, 30.0), (90.0, 50.0), (160.0, 130.0)]],
            anchor: (90.0, 50.0),
        };
        let badge_pos = draw_geometry_annotation(&mut img, &geom, 0, 0, CaptureAnnotationColor::Blue);
        assert!(badge_pos.is_some());

        // Midpoint along first segment (60, 40) and second segment (125, 90) glow bright blue-cyan
        for (px, py) in [(60, 40), (125, 90)] {
            let p = *img.get_pixel(px, py);
            assert_ne!(p, bg, "3D edge pixel ({px},{py}) should be lit");
            assert!(
                p[2] > 200,
                "3D edge core pixel ({px},{py}) should carry strong electric-blue channel, got {p:?}"
            );
        }
        // Soft Gaussian halo 3px perpendicular to the curve is tinted blue yet dimmer than core
        let halo = *img.get_pixel(60, 43);
        assert_ne!(halo, bg, "Gaussian halo near 3D edge should be visible");
        assert!(halo[2] > halo[0], "halo should be electric-blue biased, got {halo:?}");

        // AABB of chain is [30..160, 30..130]; unused AABB corners (30, 130) & (160, 30) MUST stay untouched!
        assert_eq!(*img.get_pixel(30, 130), bg, "EdgeChain3D must NOT draw a 2D bounding box");
        assert_eq!(*img.get_pixel(160, 30), bg, "EdgeChain3D must NOT draw a 2D bounding box");
    }

    #[test]
    fn draw_geometry_annotation_edge_chain_3d_empty_chains_draws_tiny_anchor_not_32x32_box() {
        let bg = Rgba([16, 18, 22, 255]);
        let mut img = RgbaImage::from_pixel(160, 160, bg);
        let geom = CapturedGeometry::EdgeChain3D {
            chains: vec![],
            anchor: (80.0, 80.0),
        };
        let badge_pos = draw_geometry_annotation(&mut img, &geom, 0, 0, CaptureAnnotationColor::Blue);
        assert!(badge_pos.is_some());

        // Anchor center glows
        let center = *img.get_pixel(80, 80);
        assert_ne!(center, bg);
        assert!(center[2] > 200);
        // Perimeter of the old 32x32 reticle box (80 +/- 16 = 64..96) MUST be completely untouched!
        for (px, py) in [(64, 64), (96, 64), (96, 96), (64, 96), (80, 64), (80, 96)] {
            assert_eq!(
                *img.get_pixel(px, py),
                bg,
                "empty EdgeChain3D anchor must not draw 32x32 box at ({px},{py})"
            );
        }
    }

    #[test]
    fn draw_geometry_annotation_multi_node_draws_each_node_individually_without_union_box() {
        let bg = Rgba([22, 24, 28, 255]);
        let raw = RawScreenCapture {
            image: RgbaImage::from_pixel(260, 200, bg),
            origin_x: 10,
            origin_y: 10,
        };
        let geom = CapturedGeometry::MultiNode {
            nodes: vec![
                ScreenRect { x: 30, y: 30, w: 50, h: 40 },
                ScreenRect { x: 160, y: 120, w: 60, h: 40 },
            ],
        };
        let out = annotate_geometry_rgba_in_rust(&raw, &geom, 2, CaptureAnnotationColor::Blue);
        let blue = CaptureAnnotationColor::Blue.rgba();

        // Node 1 top edge (image coords x=20..70, y=20) and Node 2 top edge (image coords x=150..210, y=110)
        assert_eq!(*out.get_pixel(40, 20), blue);
        assert_eq!(*out.get_pixel(180, 110), blue);
        // Union bbox unused corners (image coords (20, 150) and (210, 20)) MUST stay untouched bg!
        assert_eq!(*out.get_pixel(20, 150), bg);
        assert_eq!(*out.get_pixel(210, 20), bg);
        // Source clean capture remains completely unmutated
        assert_eq!(*raw.image.get_pixel(40, 20), bg);
    }

    #[test]
    fn som_contrast_text_and_6corner_anti_overlap_badge_placement() {
        // Bright yellow badge gets dark slate text; saturated red/blue get crisp white text
        assert_eq!(
            contrast_text_rgba_for_bg(Rgba([250, 204, 21, 255])),
            Rgba([15, 23, 42, 255])
        );
        assert_eq!(
            contrast_text_rgba_for_bg(Rgba([239, 68, 68, 255])),
            Rgba([255, 255, 255, 255])
        );
        assert_eq!(
            contrast_text_rgba_for_bg(Rgba([0, 132, 255, 255])),
            Rgba([255, 255, 255, 255])
        );

        let target = ScreenRect {
            x: 100,
            y: 100,
            w: 120,
            h: 40,
        };
        let p1 = choose_optimal_badge_pos(target, 800, 600, 13, &[]);
        // Top-right outer candidate is preferred when free
        assert!(p1.0 >= 220 && p1.1 <= 100);

        // When top-right outer is occupied by a prior badge, it pivots cleanly to another corner
        let p2 = choose_optimal_badge_pos(target, 800, 600, 13, &[p1]);
        let dx = p2.0 - p1.0;
        let dy = p2.1 - p1.1;
        assert!(
            dx * dx + dy * dy >= 28 * 28,
            "second badge {p2:?} must avoid overlapping first badge {p1:?}"
        );

        // Target flush with top-right viewport corner stays strictly clamped inside viewport
        let edge_target = ScreenRect {
            x: 760,
            y: 2,
            w: 38,
            h: 30,
        };
        let pe = choose_optimal_badge_pos(edge_target, 800, 600, 13, &[]);
        assert!(pe.0 >= 15 && pe.0 <= 785);
        assert!(pe.1 >= 15 && pe.1 <= 585);
    }

    #[test]
    fn auto_som_renders_non_overlapping_micro_badges_on_multi_item_groups() {
        let bg = Rgba([18, 20, 26, 255]);
        let raw = RawScreenCapture {
            image: RgbaImage::from_pixel(320, 200, bg),
            origin_x: 0,
            origin_y: 0,
        };
        let group_rect = ScreenRect {
            x: 20,
            y: 30,
            w: 240,
            h: 120,
        };
        let items = vec![
            ScreenRect { x: 30, y: 50, w: 60, h: 30 },
            ScreenRect { x: 120, y: 50, w: 60, h: 30 },
            ScreenRect { x: 200, y: 50, w: 50, h: 30 },
        ];
        let out = annotate_rgba_in_rust_with_color(
            &raw,
            Some(group_rect),
            &items,
            &[],
            1,
            CaptureAnnotationColor::Blue,
        );
        // Micro badges are drawn onto `out` near item corners while `raw.image` remains untouched
        assert_ne!(out, raw.image);
        assert_eq!(*raw.image.get_pixel(95, 45), bg);
    }

    #[test]
    fn cropped_self_bar_capture_origin_aligns_blue_box_1_to_1() {
        let bg = Rgba([28, 32, 44, 255]);
        let raw = RawScreenCapture {
            image: RgbaImage::from_pixel(1220, 646, bg),
            origin_x: 670,
            origin_y: 777,
        };
        let picked = ScreenRect {
            x: 967,
            y: 831,
            w: 24,
            h: 15,
        };
        let annotated = annotate_rgba_in_rust_with_color(
            &raw,
            Some(picked),
            &[],
            &[],
            1,
            CaptureAnnotationColor::Blue,
        );
        // Screen (967..991, 831) maps to cropped image (297..321, 54)
        let blue = CaptureAnnotationColor::Blue.rgba();
        assert_eq!(*annotated.get_pixel(305, 54), blue);
        assert_eq!(*raw.image.get_pixel(305, 54), bg);
    }
}
