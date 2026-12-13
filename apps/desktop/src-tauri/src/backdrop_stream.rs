use crate::window::{self, HitRectDip};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{OnceLock, Mutex};

pub const BACKDROP_FRAME_MAGIC: [u8; 4] = *b"ATPB";
pub const BACKDROP_FRAME_VERSION: u16 = 1;
pub const BACKDROP_FRAME_HEADER_BYTES: usize = 36;
pub const BACKDROP_FLAG_DXGI: u16 = 1;
pub const ROI_BLEED_DIP: i32 = 48;
pub const MAX_STREAM_PIXELS: u32 = 120_000;
pub const MIN_STREAM_FRAME_INTERVAL_MS: u64 = 16;
pub const DXGI_IDLE_TIMEOUT_MS: u32 = 250;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhysRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackdropFrameMeta {
    pub version: u16,
    pub flags: u16,
    pub seq: u64,
    pub roi_x_dip: i32,
    pub roi_y_dip: i32,
    pub roi_w_dip: i32,
    pub roi_h_dip: i32,
    pub pixel_w: u16,
    pub pixel_h: u16,
}

pub fn compute_padded_roi_dip(
    union_dip: HitRectDip,
    stage_w_dip: i32,
    stage_h_dip: i32,
    bleed_dip: i32,
) -> Option<HitRectDip> {
    if union_dip.w <= 0 || union_dip.h <= 0 || stage_w_dip <= 0 || stage_h_dip <= 0 {
        return None;
    }
    let b = bleed_dip.max(0);
    let x0 = (union_dip.x - b).clamp(0, stage_w_dip.saturating_sub(1));
    let y0 = (union_dip.y - b).clamp(0, stage_h_dip.saturating_sub(1));
    let x1 = (union_dip.x + union_dip.w + b).clamp(x0 + 1, stage_w_dip);
    let y1 = (union_dip.y + union_dip.h + b).clamp(y0 + 1, stage_h_dip);
    Some(HitRectDip { x: x0, y: y0, w: x1 - x0, h: y1 - y0 })
}

pub fn dip_roi_to_phys_and_dxgi(
    roi_dip: HitRectDip,
    scale: f64,
    stage_origin_phys: (i32, i32),
    monitor_rect_phys: (i32, i32, i32, i32),
) -> Option<(PhysRect, PhysRect)> {
    if roi_dip.w <= 0 || roi_dip.h <= 0 {
        return None;
    }
    let s = scale.max(0.5);
    let (mon_l, mon_t, mon_r, mon_b) = monitor_rect_phys;
    if mon_r <= mon_l || mon_b <= mon_t {
        return None;
    }
    let abs_x0 = stage_origin_phys.0 + ((roi_dip.x as f64) * s).floor() as i32;
    let abs_y0 = stage_origin_phys.1 + ((roi_dip.y as f64) * s).floor() as i32;
    let abs_x1 = stage_origin_phys.0 + (((roi_dip.x + roi_dip.w) as f64) * s).ceil() as i32;
    let abs_y1 = stage_origin_phys.1 + (((roi_dip.y + roi_dip.h) as f64) * s).ceil() as i32;
    let cx0 = abs_x0.clamp(mon_l, mon_r.saturating_sub(1));
    let cy0 = abs_y0.clamp(mon_t, mon_b.saturating_sub(1));
    let cx1 = abs_x1.clamp(cx0 + 1, mon_r);
    let cy1 = abs_y1.clamp(cy0 + 1, mon_b);
    let w = cx1 - cx0;
    let h = cy1 - cy0;
    if w <= 0 || h <= 0 {
        return None;
    }
    Some((
        PhysRect { x: cx0, y: cy0, w, h },
        PhysRect { x: cx0 - mon_l, y: cy0 - mon_t, w, h },
    ))
}

pub fn phys_rect_to_stage_roi_dip(
    abs_roi: PhysRect,
    stage_origin_phys: (i32, i32),
    scale: f64,
) -> HitRectDip {
    let s = scale.max(0.5);
    let x0 = (((abs_roi.x - stage_origin_phys.0) as f64) / s).round() as i32;
    let y0 = (((abs_roi.y - stage_origin_phys.1) as f64) / s).round() as i32;
    let x1 = (((abs_roi.x + abs_roi.w - stage_origin_phys.0) as f64) / s).round() as i32;
    let y1 = (((abs_roi.y + abs_roi.h - stage_origin_phys.1) as f64) / s).round() as i32;
    HitRectDip {
        x: x0,
        y: y0,
        w: (x1 - x0).max(1),
        h: (y1 - y0).max(1),
    }
}

pub fn clamp_dxgi_roi_to_tex(roi: PhysRect, tex_w: u32, tex_h: u32) -> Option<PhysRect> {
    let tw = tex_w as i32;
    let th = tex_h as i32;
    if tw <= 0 || th <= 0 || roi.w <= 0 || roi.h <= 0 {
        return None;
    }
    let x0 = roi.x.clamp(0, tw);
    let y0 = roi.y.clamp(0, th);
    let x1 = (roi.x + roi.w).clamp(x0, tw);
    let y1 = (roi.y + roi.h).clamp(y0, th);
    let w = x1 - x0;
    let h = y1 - y0;
    if w <= 0 || h <= 0 {
        return None;
    }
    Some(PhysRect { x: x0, y: y0, w, h })
}

pub fn compute_stream_target_dims(src_w: u32, src_h: u32, max_pixels: u32) -> (u16, u16) {
    let sw = src_w.max(1) as f64;
    let sh = src_h.max(1) as f64;
    let mut dw = (sw * 0.5).round().max(1.0);
    let mut dh = (sh * 0.5).round().max(1.0);
    let cap = max_pixels.max(64) as f64;
    if dw * dh > cap {
        let k = (cap / (dw * dh)).sqrt();
        dw = (dw * k).floor().max(1.0);
        dh = (dh * k).floor().max(1.0);
    }
    ((dw as u32).clamp(1, u16::MAX as u32) as u16, (dh as u32).clamp(1, u16::MAX as u32) as u16)
}

#[inline]
pub fn rect_intersects_phys(r: (i32, i32, i32, i32), roi: PhysRect) -> bool {
    r.0 < roi.x + roi.w && r.2 > roi.x && r.1 < roi.y + roi.h && r.3 > roi.y
}

pub fn any_rect_intersects_roi(
    dirty_rects: &[(i32, i32, i32, i32)],
    move_dest_rects: &[(i32, i32, i32, i32)],
    roi: PhysRect,
) -> bool {
    dirty_rects.iter().any(|&r| rect_intersects_phys(r, roi))
        || move_dest_rects.iter().any(|&r| rect_intersects_phys(r, roi))
}

pub fn encode_backdrop_frame_packet(meta: &BackdropFrameMeta, rgba: &[u8]) -> Vec<u8> {
    let expected = (meta.pixel_w as usize) * (meta.pixel_h as usize) * 4;
    debug_assert_eq!(rgba.len(), expected);
    let mut out = Vec::with_capacity(BACKDROP_FRAME_HEADER_BYTES + expected);
    out.extend_from_slice(&BACKDROP_FRAME_MAGIC);
    out.extend_from_slice(&meta.version.to_le_bytes());
    out.extend_from_slice(&meta.flags.to_le_bytes());
    out.extend_from_slice(&meta.seq.to_le_bytes());
    out.extend_from_slice(&meta.roi_x_dip.to_le_bytes());
    out.extend_from_slice(&meta.roi_y_dip.to_le_bytes());
    out.extend_from_slice(&meta.roi_w_dip.to_le_bytes());
    out.extend_from_slice(&meta.roi_h_dip.to_le_bytes());
    out.extend_from_slice(&meta.pixel_w.to_le_bytes());
    out.extend_from_slice(&meta.pixel_h.to_le_bytes());
    out.extend_from_slice(rgba);
    out
}

pub fn decode_backdrop_frame_packet(bytes: &[u8]) -> Option<(BackdropFrameMeta, &[u8])> {
    if bytes.len() < BACKDROP_FRAME_HEADER_BYTES || bytes[0..4] != BACKDROP_FRAME_MAGIC {
        return None;
    }
    let version = u16::from_le_bytes([bytes[4], bytes[5]]);
    if version != BACKDROP_FRAME_VERSION {
        return None;
    }
    let flags = u16::from_le_bytes([bytes[6], bytes[7]]);
    let seq = u64::from_le_bytes(bytes[8..16].try_into().ok()?);
    let roi_x_dip = i32::from_le_bytes(bytes[16..20].try_into().ok()?);
    let roi_y_dip = i32::from_le_bytes(bytes[20..24].try_into().ok()?);
    let roi_w_dip = i32::from_le_bytes(bytes[24..28].try_into().ok()?);
    let roi_h_dip = i32::from_le_bytes(bytes[28..32].try_into().ok()?);
    let pixel_w = u16::from_le_bytes([bytes[32], bytes[33]]);
    let pixel_h = u16::from_le_bytes([bytes[34], bytes[35]]);
    if roi_w_dip <= 0 || roi_h_dip <= 0 || pixel_w == 0 || pixel_h == 0 {
        return None;
    }
    let rgba_len = (pixel_w as usize) * (pixel_h as usize) * 4;
    if bytes.len() < BACKDROP_FRAME_HEADER_BYTES + rgba_len {
        return None;
    }
    Some((
        BackdropFrameMeta { version, flags, seq, roi_x_dip, roi_y_dip, roi_w_dip, roi_h_dip, pixel_w, pixel_h },
        &bytes[BACKDROP_FRAME_HEADER_BYTES..BACKDROP_FRAME_HEADER_BYTES + rgba_len],
    ))
}

pub fn downsample_bgra_strided_to_rgba(
    bgra: &[u8],
    row_pitch: usize,
    src_w: u32,
    src_h: u32,
    dst_w: u16,
    dst_h: u16,
    out_rgba: &mut Vec<u8>,
) -> u64 {
    let dw = (dst_w as usize).max(1);
    let dh = (dst_h as usize).max(1);
    let sw = (src_w as usize).max(1);
    let sh = (src_h as usize).max(1);
    let out_len = dw * dh * 4;
    if out_rgba.len() != out_len {
        out_rgba.resize(out_len, 255);
    }
    let mut hash: u64 = 0xcbf29ce484222325;
    let mut di = 0usize;
    if sw == dw && sh == dh {
        // Fast 1:1 path (used by GDI ROI StretchBlt fallback): zero division overhead
        for dy in 0..dh {
            let row_base = dy * row_pitch;
            let hash_row = (dy & 1) == 0;
            for dx in 0..dw {
                let si = row_base + dx * 4;
                if si + 2 < bgra.len() {
                    let b = bgra[si];
                    let g = bgra[si + 1];
                    let r = bgra[si + 2];
                    out_rgba[di] = r;
                    out_rgba[di + 1] = g;
                    out_rgba[di + 2] = b;
                    out_rgba[di + 3] = 255;
                    if hash_row && (dx & 1) == 0 {
                        let q = ((r & 0xFC) as u64)
                            | (((g & 0xFC) as u64) << 8)
                            | (((b & 0xFC) as u64) << 16);
                        hash ^= q;
                        hash = hash.wrapping_mul(0x100000001b3);
                    }
                }
                di += 4;
            }
        }
        return hash;
    }
    // 2x2 box-filter downsampling to suppress shimmer on thin text/lines during scrolling
    let use_box = sw >= 2 && sh >= 2 && (sw > dw || sh > dh);
    for dy in 0..dh {
        let sy0 = ((dy * sh) / dh).min(sh - 1);
        let sy1 = if use_box { (sy0 + 1).min(sh - 1) } else { sy0 };
        let row0 = sy0 * row_pitch;
        let row1 = sy1 * row_pitch;
        let hash_row = (dy & 1) == 0;
        for dx in 0..dw {
            let sx0 = ((dx * sw) / dw).min(sw - 1);
            let sx1 = if use_box { (sx0 + 1).min(sw - 1) } else { sx0 };
            let i00 = row0 + sx0 * 4;
            let i10 = row0 + sx1 * 4;
            let i01 = row1 + sx0 * 4;
            let i11 = row1 + sx1 * 4;
            if i11 + 2 < bgra.len() && i10 + 2 < bgra.len() && i01 + 2 < bgra.len() && i00 + 2 < bgra.len() {
                let (r, g, b) = if use_box {
                    let b = ((bgra[i00] as u32 + bgra[i10] as u32 + bgra[i01] as u32 + bgra[i11] as u32 + 2) >> 2) as u8;
                    let g = ((bgra[i00 + 1] as u32 + bgra[i10 + 1] as u32 + bgra[i01 + 1] as u32 + bgra[i11 + 1] as u32 + 2) >> 2) as u8;
                    let r = ((bgra[i00 + 2] as u32 + bgra[i10 + 2] as u32 + bgra[i01 + 2] as u32 + bgra[i11 + 2] as u32 + 2) >> 2) as u8;
                    (r, g, b)
                } else {
                    (bgra[i00 + 2], bgra[i00 + 1], bgra[i00])
                };
                out_rgba[di] = r;
                out_rgba[di + 1] = g;
                out_rgba[di + 2] = b;
                out_rgba[di + 3] = 255;
                if hash_row && (dx & 1) == 0 {
                    let q = ((r & 0xFC) as u64)
                        | (((g & 0xFC) as u64) << 8)
                        | (((b & 0xFC) as u64) << 16);
                    hash ^= q;
                    hash = hash.wrapping_mul(0x100000001b3);
                }
            }
            di += 4;
        }
    }
    hash
}

#[inline]
fn refresh_after_pause(previous: Option<u64>, current:u64) -> bool {
    previous != Some(current)
}

pub fn should_stream_run(active: bool, bar_visible: bool, overlay_visible: bool, modal_suppress: bool) -> bool {
    active && bar_visible && !overlay_visible && !modal_suppress
}

#[inline]
pub fn dxgi_frame_has_valid_desktop_image(
    prev_has_image: bool,
    last_present_time: i64,
    accumulated_frames: u32,
) -> bool {
    prev_has_image || last_present_time != 0 || accumulated_frames > 0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackdropEngineMode {
    Dxgi,
    GdiFallback,
}

#[derive(Debug, Clone)]
pub struct BackdropEnginePolicy {
    pub mode: BackdropEngineMode,
    pub consecutive_access_lost: u32,
    pub gdi_fallback_until_ms: u64,
    pub logged_fallback: bool,
}

impl Default for BackdropEnginePolicy {
    fn default() -> Self {
        Self::new()
    }
}

impl BackdropEnginePolicy {
    pub const MAX_ACCESS_LOST_BEFORE_FALLBACK: u32 = 5;
    pub const GDI_FALLBACK_PROBE_MS: u64 = 120_000;

    pub fn new() -> Self {
        Self { mode: BackdropEngineMode::Dxgi, consecutive_access_lost: 0, gdi_fallback_until_ms: 0, logged_fallback: false }
    }
    pub fn on_dxgi_ok(&mut self) {
        self.mode = BackdropEngineMode::Dxgi;
        self.consecutive_access_lost = 0;
        self.logged_fallback = false;
    }
    pub fn on_dxgi_access_lost(&mut self, now_ms: u64) -> u64 {
        self.consecutive_access_lost = self.consecutive_access_lost.saturating_add(1);
        if self.consecutive_access_lost >= Self::MAX_ACCESS_LOST_BEFORE_FALLBACK {
            self.mode = BackdropEngineMode::GdiFallback;
            self.gdi_fallback_until_ms = now_ms.saturating_add(Self::GDI_FALLBACK_PROBE_MS);
            return 100;
        }
        match self.consecutive_access_lost {
            1 => 100,
            2 => 250,
            _ => 500,
        }
    }
    pub fn on_dxgi_unsupported(&mut self, now_ms: u64) {
        self.mode = BackdropEngineMode::GdiFallback;
        self.gdi_fallback_until_ms = now_ms.saturating_add(Self::GDI_FALLBACK_PROBE_MS);
    }
    pub fn on_monitor_changed(&mut self) {
        self.mode = BackdropEngineMode::Dxgi;
        self.consecutive_access_lost = 0;
        self.gdi_fallback_until_ms = 0;
    }
    pub fn should_probe_dxgi(&self, now_ms: u64) -> bool {
        self.mode == BackdropEngineMode::GdiFallback && now_ms >= self.gdi_fallback_until_ms
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackdropCapturePrivacyMode {
    /// `hideFromScreenCapture == true`: Bar already holds `WDA_EXCLUDEFROMCAPTURE`,
    /// so DXGI Desktop Duplication captures behind it directly at 60 FPS.
    DirectDxgiExcluded,
    /// `hideFromScreenCapture == false` (default for OBS / remote desktop / screen-share):
    /// NEVER hold sustained `WDA_EXCLUDEFROMCAPTURE` on Bar! Capture behind Bar via Windows
    /// `Magnification.dll` (`MagSetWindowFilterList(MW_FILTERMODE_EXCLUDE, [host, bar_hwnd])`)
    /// woken by DXGI dirty-rect signals so Bar remains 100% `WDA_NONE` visible to viewers.
    ZeroWdaMagnifier,
}

pub fn select_capture_privacy_mode(user_hide_from_capture: bool) -> BackdropCapturePrivacyMode {
    if user_hide_from_capture {
        BackdropCapturePrivacyMode::DirectDxgiExcluded
    } else {
        BackdropCapturePrivacyMode::ZeroWdaMagnifier
    }
}

struct BackdropFrameStore {
    seq: AtomicU64,
    latest_packet: Mutex<Option<Vec<u8>>>,
}

static FRAME_STORE: OnceLock<BackdropFrameStore> = OnceLock::new();
static STREAM_WORKER_STARTED: AtomicBool = AtomicBool::new(false);

fn frame_store() -> &'static BackdropFrameStore {
    FRAME_STORE.get_or_init(|| BackdropFrameStore {
        seq: AtomicU64::new(0),
        latest_packet: Mutex::new(None),
    })
}

pub fn next_frame_seq() -> u64 {
    frame_store().seq.fetch_add(1, Ordering::AcqRel) + 1
}

pub fn store_latest_packet(packet: Vec<u8>) {
    if let Ok(mut guard) = frame_store().latest_packet.lock() {
        *guard = Some(packet);
    }
}

/// Single bar consumer. Move the newest frame into the HTTP response.
pub fn take_latest_packet() -> Option<Vec<u8>> {
    frame_store().latest_packet.lock().ok().and_then(|mut g| g.take())
}

pub fn clear_latest_packet() {
    if let Ok(mut guard) = frame_store().latest_packet.lock() {
        *guard = None;
    }
}

// ==================== Win32 DXGI Desktop Duplication + GDI ROI Engines ====================

use tauri::{AppHandle, Manager};
use windows::core::{BOOL, GUID, Interface};
use windows::Win32::Foundation::{COLORREF, FreeLibrary, HMODULE, HWND, RECT};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_BOX,
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE,
    D3D11_MAP_READ, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory1, IDXGIOutput1, IDXGIOutputDuplication,
    IDXGIResource, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
    DXGI_OUTDUPL_MOVE_RECT,
};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, GetMonitorInfoW,
    MonitorFromWindow, ReleaseDC, SelectObject, SetStretchBltMode, StretchBlt, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, COLORONCOLOR, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, HMONITOR,
    MONITORINFO, MONITOR_DEFAULTTONEAREST, SRCCOPY,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, GetWindowRect, IsWindowVisible,
    PeekMessageW, SetLayeredWindowAttributes, SetWindowDisplayAffinity, SetWindowPos, ShowWindow,
    TranslateMessage, HWND_BOTTOM, LWA_ALPHA, MSG, PM_REMOVE, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOZORDER, SW_SHOWNOACTIVATE, WDA_EXCLUDEFROMCAPTURE, WINDOW_EX_STYLE, WINDOW_STYLE,
    WS_CHILD, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
    WS_VISIBLE,
};

enum DxgiCaptureOutcome {
    Frame { clamped_dxgi_roi: PhysRect, pixel_w: u16, pixel_h: u16 },
    NoChange,
    AccessLost,
    Fatal(String),
}

enum DxgiDirtySignal {
    Dirty,
    NoChange,
    AccessLost,
    Fatal(String),
}

struct ReleaseFrameGuard(IDXGIOutputDuplication);

impl Drop for ReleaseFrameGuard {
    fn drop(&mut self) {
        unsafe { let _ = self.0.ReleaseFrame(); }
    }
}

struct DxgiDuplicatorEngine {
    monitor_rect: (i32, i32, i32, i32),
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    duplication: IDXGIOutputDuplication,
    staging: Option<(ID3D11Texture2D, u32, u32)>,
    dirty_buf: Vec<RECT>,
    move_buf: Vec<DXGI_OUTDUPL_MOVE_RECT>,
    dirty_tuples: Vec<(i32, i32, i32, i32)>,
    move_tuples: Vec<(i32, i32, i32, i32)>,
    rgba_buf: Vec<u8>,
    last_hash: Option<u64>,
    has_desktop_image: bool,
}

impl DxgiDuplicatorEngine {
    fn create_for_monitor(target_hmon: HMONITOR) -> Result<Self, String> {
        let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }
            .map_err(|e| format!("CreateDXGIFactory1 failed: {e}"))?;
        for adapter_idx in 0u32..16 {
            let Ok(adapter) = (unsafe { factory.EnumAdapters1(adapter_idx) }) else {
                break;
            };
            for output_idx in 0u32..16 {
                let Ok(output) = (unsafe { adapter.EnumOutputs(output_idx) }) else {
                    break;
                };
                let Ok(desc) = (unsafe { output.GetDesc() }) else {
                    continue;
                };
                if desc.Monitor != target_hmon {
                    continue;
                }
                let adapter_base: IDXGIAdapter = adapter
                    .cast()
                    .map_err(|e| format!("IDXGIAdapter cast failed: {e}"))?;
                let mut device: Option<ID3D11Device> = None;
                let mut ctx: Option<ID3D11DeviceContext> = None;
                let levels_hi = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
                let create_res = unsafe {
                    D3D11CreateDevice(
                        Some(&adapter_base),
                        D3D_DRIVER_TYPE_UNKNOWN,
                        HMODULE::default(),
                        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                        Some(&levels_hi),
                        D3D11_SDK_VERSION,
                        Some(&mut device),
                        None,
                        Some(&mut ctx),
                    )
                };
                if create_res.is_err() {
                    let levels_lo = [D3D_FEATURE_LEVEL_11_0];
                    unsafe {
                        D3D11CreateDevice(
                            Some(&adapter_base),
                            D3D_DRIVER_TYPE_UNKNOWN,
                            HMODULE::default(),
                            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                            Some(&levels_lo),
                            D3D11_SDK_VERSION,
                            Some(&mut device),
                            None,
                            Some(&mut ctx),
                        )
                    }
                    .map_err(|e| format!("D3D11CreateDevice failed: {e}"))?;
                }
                let device = device.ok_or_else(|| "D3D11 device is none".to_string())?;
                let ctx = ctx.ok_or_else(|| "D3D11 context is none".to_string())?;
                let output1: IDXGIOutput1 = output
                    .cast()
                    .map_err(|e| format!("IDXGIOutput1 cast failed: {e}"))?;
                let duplication: IDXGIOutputDuplication = unsafe { output1.DuplicateOutput(&device) }
                    .map_err(|e| format!("DuplicateOutput failed: {e}"))?;
                let r = desc.DesktopCoordinates;
                return Ok(Self {
                    monitor_rect: (r.left, r.top, r.right, r.bottom),
                    device,
                    ctx,
                    duplication,
                    staging: None,
                    dirty_buf: Vec::with_capacity(64),
                    move_buf: Vec::with_capacity(16),
                    dirty_tuples: Vec::with_capacity(64),
                    move_tuples: Vec::with_capacity(16),
                    rgba_buf: Vec::with_capacity(320 * 64 * 4),
                    last_hash: None,
                    has_desktop_image: false,
                });
            }
        }
        Err("No matching DXGI output found for target HMONITOR".to_string())
    }

    fn invalidate_hash(&mut self) {
        self.last_hash = None;
    }

    fn ensure_staging(&mut self, w: u32, h: u32) -> Result<ID3D11Texture2D, String> {
        if let Some((ref tex, tw, th)) = self.staging {
            if tw == w && th == h {
                return Ok(tex.clone());
            }
        }
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut tex: Option<ID3D11Texture2D> = None;
        unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut tex)) }
            .map_err(|e| format!("CreateTexture2D staging failed: {e}"))?;
        let tex = tex.ok_or_else(|| "CreateTexture2D returned None".to_string())?;
        self.staging = Some((tex.clone(), w, h));
        Ok(tex)
    }

    fn acquire_roi(
        &mut self,
        dxgi_roi: PhysRect,
        timeout_ms: u32,
        force_copy: bool,
    ) -> DxgiCaptureOutcome {
        let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource: Option<IDXGIResource> = None;
        match unsafe { self.duplication.AcquireNextFrame(timeout_ms, &mut frame_info, &mut resource) } {
            Ok(()) => {}
            Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return DxgiCaptureOutcome::NoChange,
            Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST => return DxgiCaptureOutcome::AccessLost,
            Err(e) => return DxgiCaptureOutcome::Fatal(format!("AcquireNextFrame: {e}")),
        }
        let release_guard = ReleaseFrameGuard(self.duplication.clone());

        self.has_desktop_image = dxgi_frame_has_valid_desktop_image(
            self.has_desktop_image,
            frame_info.LastPresentTime,
            frame_info.AccumulatedFrames,
        );
        // Never copy an uninitialized zero/black DXGI desktop texture before DWM has presented
        // at least one desktop image on this duplication session.
        if !self.has_desktop_image {
            return DxgiCaptureOutcome::NoChange;
        }
        if !force_copy && frame_info.AccumulatedFrames == 0 {
            return DxgiCaptureOutcome::NoChange;
        }
        if !force_copy && frame_info.TotalMetadataBufferSize > 0 {
            let total = frame_info.TotalMetadataBufferSize as usize;
            self.move_tuples.clear();
            self.dirty_tuples.clear();

            let move_cap = total.div_ceil(std::mem::size_of::<DXGI_OUTDUPL_MOVE_RECT>()).max(1);
            if self.move_buf.len() < move_cap {
                self.move_buf.resize(move_cap, DXGI_OUTDUPL_MOVE_RECT::default());
            }
            let mut move_bytes = 0u32;
            let move_buf_bytes = (self.move_buf.len() * std::mem::size_of::<DXGI_OUTDUPL_MOVE_RECT>()) as u32;
            let move_ok = unsafe {
                self.duplication.GetFrameMoveRects(move_buf_bytes, self.move_buf.as_mut_ptr(), &mut move_bytes)
            }
            .is_ok();
            if move_ok {
                let cnt = (move_bytes as usize) / std::mem::size_of::<DXGI_OUTDUPL_MOVE_RECT>();
                for m in &self.move_buf[..cnt] {
                    let r = m.DestinationRect;
                    self.move_tuples.push((r.left, r.top, r.right, r.bottom));
                }
            }

            let dirty_cap = total.div_ceil(std::mem::size_of::<RECT>()).max(1);
            if self.dirty_buf.len() < dirty_cap {
                self.dirty_buf.resize(dirty_cap, RECT::default());
            }
            let mut dirty_bytes = 0u32;
            let dirty_buf_bytes = (self.dirty_buf.len() * std::mem::size_of::<RECT>()) as u32;
            let dirty_ok = unsafe {
                self.duplication.GetFrameDirtyRects(dirty_buf_bytes, self.dirty_buf.as_mut_ptr(), &mut dirty_bytes)
            }
            .is_ok();
            if dirty_ok {
                let cnt = (dirty_bytes as usize) / std::mem::size_of::<RECT>();
                for r in &self.dirty_buf[..cnt] {
                    self.dirty_tuples.push((r.left, r.top, r.right, r.bottom));
                }
            }

            if move_ok
                && dirty_ok
                && (!self.dirty_tuples.is_empty() || !self.move_tuples.is_empty())
                && !any_rect_intersects_roi(&self.dirty_tuples, &self.move_tuples, dxgi_roi)
            {
                return DxgiCaptureOutcome::NoChange;
            }
        }

        let Some(res) = resource else {
            return DxgiCaptureOutcome::NoChange;
        };
        let Ok(desktop_tex) = res.cast::<ID3D11Texture2D>() else {
            return DxgiCaptureOutcome::NoChange;
        };
        let mut tex_desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { desktop_tex.GetDesc(&mut tex_desc); }
        let Some(clamped_roi) = clamp_dxgi_roi_to_tex(dxgi_roi, tex_desc.Width, tex_desc.Height) else {
            return DxgiCaptureOutcome::NoChange;
        };
        let w = clamped_roi.w as u32;
        let h = clamped_roi.h as u32;
        let staging = match self.ensure_staging(w, h) {
            Ok(t) => t,
            Err(e) => return DxgiCaptureOutcome::Fatal(e),
        };
        let src_box = D3D11_BOX {
            left: clamped_roi.x as u32,
            top: clamped_roi.y as u32,
            front: 0,
            right: (clamped_roi.x as u32) + w,
            bottom: (clamped_roi.y as u32) + h,
            back: 1,
        };
        unsafe {
            self.ctx.CopySubresourceRegion(&staging, 0, 0, 0, 0, &desktop_tex, 0, Some(&src_box));
        }
        // Release DWM desktop frame lock BEFORE CPU map/downsample so compositor never stalls
        drop(release_guard);

        let (dst_w, dst_h) = compute_stream_target_dims(w, h, MAX_STREAM_PIXELS);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        if let Err(e) = unsafe { self.ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) } {
            return DxgiCaptureOutcome::Fatal(format!("Map staging failed: {e}"));
        }
        let pitch = mapped.RowPitch as usize;
        let slice_len = pitch.saturating_mul(h as usize);
        let hash = if !mapped.pData.is_null() && slice_len >= (w as usize) * 4 {
            let slice = unsafe { std::slice::from_raw_parts(mapped.pData as *const u8, slice_len) };
            downsample_bgra_strided_to_rgba(slice, pitch, w, h, dst_w, dst_h, &mut self.rgba_buf)
        } else {
            0
        };
        unsafe { self.ctx.Unmap(&staging, 0); }
        if !force_copy && self.last_hash == Some(hash) {
            return DxgiCaptureOutcome::NoChange;
        }
        self.last_hash = Some(hash);
        DxgiCaptureOutcome::Frame { clamped_dxgi_roi: clamped_roi, pixel_w: dst_w, pixel_h: dst_h }
    }

    fn wait_for_roi_dirty(&mut self, dxgi_roi: PhysRect, timeout_ms: u32) -> DxgiDirtySignal {
        let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource: Option<IDXGIResource> = None;
        let hr = unsafe { self.duplication.AcquireNextFrame(timeout_ms, &mut frame_info, &mut resource) };
        if let Err(err) = hr {
            let code = err.code();
            if code == DXGI_ERROR_WAIT_TIMEOUT { return DxgiDirtySignal::NoChange; }
            if code == DXGI_ERROR_ACCESS_LOST { return DxgiDirtySignal::AccessLost; }
            return DxgiDirtySignal::Fatal(format!("AcquireNextFrame(signal): {err}"));
        }
        let _release_guard = ReleaseFrameGuard(self.duplication.clone());
        if frame_info.LastPresentTime != 0 || frame_info.AccumulatedFrames > 0 {
            self.has_desktop_image = true;
        }
        if frame_info.AccumulatedFrames == 0 {
            return DxgiDirtySignal::NoChange;
        }
        if frame_info.TotalMetadataBufferSize > 0 {
            let total = frame_info.TotalMetadataBufferSize as usize;
            self.move_tuples.clear();
            self.dirty_tuples.clear();
            let move_cap = total.div_ceil(std::mem::size_of::<DXGI_OUTDUPL_MOVE_RECT>()).max(1);
            if self.move_buf.len() < move_cap { self.move_buf.resize(move_cap, DXGI_OUTDUPL_MOVE_RECT::default()); }
            let mut move_bytes = 0u32;
            let move_ok = unsafe {
                self.duplication.GetFrameMoveRects((self.move_buf.len() * std::mem::size_of::<DXGI_OUTDUPL_MOVE_RECT>()) as u32, self.move_buf.as_mut_ptr(), &mut move_bytes)
            }.is_ok();
            if move_ok {
                let cnt = (move_bytes as usize) / std::mem::size_of::<DXGI_OUTDUPL_MOVE_RECT>();
                for m in &self.move_buf[..cnt] { let r = m.DestinationRect; self.move_tuples.push((r.left, r.top, r.right, r.bottom)); }
            }
            let dirty_cap = total.div_ceil(std::mem::size_of::<RECT>()).max(1);
            if self.dirty_buf.len() < dirty_cap { self.dirty_buf.resize(dirty_cap, RECT::default()); }
            let mut dirty_bytes = 0u32;
            let dirty_ok = unsafe {
                self.duplication.GetFrameDirtyRects((self.dirty_buf.len() * std::mem::size_of::<RECT>()) as u32, self.dirty_buf.as_mut_ptr(), &mut dirty_bytes)
            }.is_ok();
            if dirty_ok {
                let cnt = (dirty_bytes as usize) / std::mem::size_of::<RECT>();
                for r in &self.dirty_buf[..cnt] { self.dirty_tuples.push((r.left, r.top, r.right, r.bottom)); }
            }
            if move_ok && dirty_ok && (!self.dirty_tuples.is_empty() || !self.move_tuples.is_empty()) && !any_rect_intersects_roi(&self.dirty_tuples, &self.move_tuples, dxgi_roi) {
                return DxgiDirtySignal::NoChange;
            }
        }
        DxgiDirtySignal::Dirty
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct MagImageHeader {
    width: u32,
    height: u32,
    format: GUID,
    stride: u32,
    offset: u32,
    cb_size: usize,
}

type MagImageScalingCallbackFn = unsafe extern "system" fn(
    hwnd: HWND,
    srcdata: *mut std::ffi::c_void,
    srcheader: MagImageHeader,
    destdata: *mut std::ffi::c_void,
    destheader: MagImageHeader,
    unclipped: RECT,
    clipped: RECT,
    dirty: *mut std::ffi::c_void,
) -> BOOL;

type MagInitializeFn = unsafe extern "system" fn() -> BOOL;
type MagUninitializeFn = unsafe extern "system" fn() -> BOOL;
type MagSetWindowSourceFn = unsafe extern "system" fn(hwnd: HWND, rect: RECT) -> BOOL;
type MagSetWindowFilterListFn = unsafe extern "system" fn(hwnd: HWND, dw_filter_mode: u32, count: i32, p_hwnd: *const HWND) -> BOOL;
type MagSetImageScalingCallbackFn = unsafe extern "system" fn(hwnd: HWND, cb: Option<MagImageScalingCallbackFn>) -> BOOL;

const MW_FILTERMODE_EXCLUDE: u32 = 0;
const WIC_PIXEL_FORMAT_32BPP_BGR: GUID = GUID::from_u128(0x6fddc324_4e03_4bfe_b185_3d77768dc90e);
const WIC_PIXEL_FORMAT_32BPP_BGRA: GUID = GUID::from_u128(0x6fddc324_4e03_4bfe_b185_3d77768dc90f);
const WIC_PIXEL_FORMAT_32BPP_PBGRA: GUID = GUID::from_u128(0x6fddc324_4e03_4bfe_b185_3d77768dc910);
// Windows 10/11 Magnification.dll commonly tags its 32bpp BGRA surface with GUID_WICPixelFormat32bppRGBA.
const WIC_PIXEL_FORMAT_32BPP_RGBA: GUID = GUID::from_u128(0xf5c7ad2d_6a8d_43dd_a7a8_a29935261ae9);

fn is_supported_mag_32bpp_format(format: GUID) -> bool {
    format == WIC_PIXEL_FORMAT_32BPP_BGRA
        || format == WIC_PIXEL_FORMAT_32BPP_PBGRA
        || format == WIC_PIXEL_FORMAT_32BPP_BGR
        || format == WIC_PIXEL_FORMAT_32BPP_RGBA
}

fn validate_mag_src_header(hdr: &MagImageHeader) -> Option<(usize, usize)> {
    if !is_supported_mag_32bpp_format(hdr.format) || hdr.width == 0 || hdr.height == 0 {
        return None;
    }
    let stride = hdr.stride as usize;
    let min_row = (hdr.width as usize).checked_mul(4)?;
    if stride < min_row {
        return None;
    }
    let needed = stride.checked_mul(hdr.height as usize)?;
    if needed == 0 || needed > isize::MAX as usize {
        return None;
    }
    let offset = hdr.offset as usize;
    let total = offset.checked_add(needed)?;
    if total > isize::MAX as usize {
        return None;
    }
    if hdr.cb_size > 0 && hdr.cb_size < total {
        return None;
    }
    Some((offset, needed))
}

fn pump_thread_messages() {
    unsafe {
        let mut msg = MSG::default();
        for _ in 0..64 {
            if !PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                break;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

struct MagCallbackSlot {
    dst_w: u16,
    dst_h: u16,
    rgba_buf: Vec<u8>,
    hash: u64,
    received: bool,
}

thread_local! {
    static MAG_CB_SLOT: std::cell::RefCell<MagCallbackSlot> = const {
        std::cell::RefCell::new(MagCallbackSlot {
            dst_w: 0,
            dst_h: 0,
            rgba_buf: Vec::new(),
            hash: 0,
            received: false,
        })
    };
}

unsafe extern "system" fn mag_scaling_trampoline(
    _hwnd: HWND,
    srcdata: *mut std::ffi::c_void,
    srcheader: MagImageHeader,
    _destdata: *mut std::ffi::c_void,
    _destheader: MagImageHeader,
    _unclipped: RECT,
    _clipped: RECT,
    _dirty: *mut std::ffi::c_void,
) -> BOOL {
    if srcdata.is_null() {
        return BOOL(1);
    }
    let Some((offset, needed)) = validate_mag_src_header(&srcheader) else {
        return BOOL(1);
    };
    let stride = srcheader.stride as usize;
    let w = srcheader.width;
    let h = srcheader.height;
    let slice = std::slice::from_raw_parts((srcdata as *const u8).add(offset), needed);
    MAG_CB_SLOT.with(|cell| {
        if let Ok(mut slot) = cell.try_borrow_mut() {
            if slot.dst_w > 0 && slot.dst_h > 0 {
                let (dst_w, dst_h) = (slot.dst_w, slot.dst_h);
                let hash = downsample_bgra_strided_to_rgba(slice, stride, w, h, dst_w, dst_h, &mut slot.rgba_buf);
                slot.hash = hash;
                slot.received = true;
            }
        }
    });
    BOOL(1)
}

/// Zero-WDA desktop ROI capturer backed by Windows `Magnification.dll` (`MagSetWindowFilterList`).
/// Excludes `bar_hwnd` ONLY from our own Magnifier capture while keeping `bar_hwnd` at `WDA_NONE`,
/// so remote desktop / OBS / screen-share viewers continue to see the Bar solidly.
struct MagnifierRoiEngine {
    module: HMODULE,
    mag_uninitialize: MagUninitializeFn,
    mag_set_window_source: MagSetWindowSourceFn,
    mag_set_window_filter_list: MagSetWindowFilterListFn,
    mag_set_image_scaling_callback: MagSetImageScalingCallbackFn,
    host_hwnd: HWND,
    mag_hwnd: HWND,
    win_w: i32,
    win_h: i32,
    filtered_bar_raw: isize,
    rgba_buf: Vec<u8>,
    last_hash: Option<u64>,
}

impl MagnifierRoiEngine {
    fn create(bar_hwnd: HWND) -> Result<Self, String> {
        unsafe {
            let dll_name: Vec<u16> = "Magnification.dll\0".encode_utf16().collect();
            let module = LoadLibraryW(windows::core::PCWSTR(dll_name.as_ptr()))
                .map_err(|e| format!("LoadLibraryW(Magnification.dll): {e}"))?;
            macro_rules! load_sym {
                ($name:literal, $ty:ty) => {{
                    match GetProcAddress(module, windows::core::PCSTR(concat!($name, "\0").as_ptr())) {
                        Some(f) => std::mem::transmute::<unsafe extern "system" fn() -> isize, $ty>(f),
                        None => { let _ = FreeLibrary(module); return Err(format!("Missing symbol {}", $name)); }
                    }
                }};
            }
            let mag_initialize: MagInitializeFn = load_sym!("MagInitialize", MagInitializeFn);
            let mag_uninitialize: MagUninitializeFn = load_sym!("MagUninitialize", MagUninitializeFn);
            let mag_set_window_source: MagSetWindowSourceFn = load_sym!("MagSetWindowSource", MagSetWindowSourceFn);
            let mag_set_window_filter_list: MagSetWindowFilterListFn = load_sym!("MagSetWindowFilterList", MagSetWindowFilterListFn);
            let mag_set_image_scaling_callback: MagSetImageScalingCallbackFn = load_sym!("MagSetImageScalingCallback", MagSetImageScalingCallbackFn);
            if !mag_initialize().as_bool() {
                let _ = FreeLibrary(module);
                return Err("MagInitialize returned FALSE".to_string());
            }
            let static_cls: Vec<u16> = "STATIC\0".encode_utf16().collect();
            let host_title: Vec<u16> = "AtpMagBackdropHost\0".encode_utf16().collect();
            let host_ex = WINDOW_EX_STYLE(WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0 | WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0);
            let host_hwnd = match CreateWindowExW(host_ex, windows::core::PCWSTR(static_cls.as_ptr()), windows::core::PCWSTR(host_title.as_ptr()), WINDOW_STYLE(WS_POPUP.0 | WS_VISIBLE.0), 0, 0, 64, 64, None, None, None, None) {
                Ok(h) if !h.0.is_null() => h,
                _ => { let _ = mag_uninitialize(); let _ = FreeLibrary(module); return Err("CreateWindowExW(host) failed".to_string()); }
            };
            let _ = SetLayeredWindowAttributes(host_hwnd, COLORREF(0), 0, LWA_ALPHA);
            let _ = SetWindowDisplayAffinity(host_hwnd, WDA_EXCLUDEFROMCAPTURE);
            let _ = ShowWindow(host_hwnd, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(host_hwnd, Some(HWND_BOTTOM), 0, 0, 64, 64, SWP_NOMOVE | SWP_NOACTIVATE);
            let mag_cls: Vec<u16> = "Magnifier\0".encode_utf16().collect();
            let mag_title: Vec<u16> = "AtpMagBackdropChild\0".encode_utf16().collect();
            let mag_hwnd = match CreateWindowExW(WINDOW_EX_STYLE(0), windows::core::PCWSTR(mag_cls.as_ptr()), windows::core::PCWSTR(mag_title.as_ptr()), WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0), 0, 0, 64, 64, Some(host_hwnd), None, None, None) {
                Ok(h) if !h.0.is_null() => h,
                _ => { let _ = DestroyWindow(host_hwnd); let _ = mag_uninitialize(); let _ = FreeLibrary(module); return Err("CreateWindowExW(Magnifier) failed".to_string()); }
            };
            if !mag_set_image_scaling_callback(mag_hwnd, Some(mag_scaling_trampoline)).as_bool() {
                let _ = DestroyWindow(mag_hwnd); let _ = DestroyWindow(host_hwnd); let _ = mag_uninitialize(); let _ = FreeLibrary(module);
                return Err("MagSetImageScalingCallback failed".to_string());
            }
            let filter_list = [host_hwnd, bar_hwnd];
            if !mag_set_window_filter_list(mag_hwnd, MW_FILTERMODE_EXCLUDE, filter_list.len() as i32, filter_list.as_ptr()).as_bool() {
                let _ = mag_set_image_scaling_callback(mag_hwnd, None); let _ = DestroyWindow(mag_hwnd); let _ = DestroyWindow(host_hwnd); let _ = mag_uninitialize(); let _ = FreeLibrary(module);
                return Err("MagSetWindowFilterList failed".to_string());
            }
            Ok(Self { module, mag_uninitialize, mag_set_window_source, mag_set_window_filter_list, mag_set_image_scaling_callback, host_hwnd, mag_hwnd, win_w: 64, win_h: 64, filtered_bar_raw: bar_hwnd.0 as isize, rgba_buf: Vec::with_capacity(320 * 64 * 4), last_hash: None })
        }
    }
    fn invalidate_hash(&mut self) { self.last_hash = None; }
    fn capture_roi(&mut self, bar_hwnd: HWND, abs_roi: PhysRect, force_emit: bool) -> Option<(u16, u16)> {
        let (w, h) = (abs_roi.w.max(1), abs_roi.h.max(1));
        let (dst_w, dst_h) = compute_stream_target_dims(w as u32, h as u32, MAX_STREAM_PIXELS);
        unsafe {
            let bar_raw = bar_hwnd.0 as isize;
            if bar_raw != self.filtered_bar_raw {
                let filter_list = [self.host_hwnd, bar_hwnd];
                if (self.mag_set_window_filter_list)(self.mag_hwnd, MW_FILTERMODE_EXCLUDE, filter_list.len() as i32, filter_list.as_ptr()).as_bool() {
                    self.filtered_bar_raw = bar_raw;
                } else { return None; }
            }
            if w != self.win_w || h != self.win_h {
                let _ = SetWindowPos(self.host_hwnd, None, 0, 0, w, h, SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER);
                let _ = SetWindowPos(self.mag_hwnd, None, 0, 0, w, h, SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER);
                self.win_w = w; self.win_h = h;
            }
        }
        let mut staged = std::mem::take(&mut self.rgba_buf);
        MAG_CB_SLOT.with(|cell| {
            let mut slot = cell.borrow_mut();
            slot.dst_w = dst_w; slot.dst_h = dst_h; slot.rgba_buf = std::mem::take(&mut staged); slot.hash = 0; slot.received = false;
        });
        let src_rect = RECT { left: abs_roi.x, top: abs_roi.y, right: abs_roi.x.saturating_add(w), bottom: abs_roi.y.saturating_add(h) };
        let ok = unsafe { (self.mag_set_window_source)(self.mag_hwnd, src_rect).as_bool() };
        let (received, hash) = MAG_CB_SLOT.with(|cell| {
            let mut slot = cell.borrow_mut();
            self.rgba_buf = std::mem::take(&mut slot.rgba_buf);
            let out = (slot.received, slot.hash);
            slot.received = false;
            out
        });
        if !ok || !received || self.rgba_buf.len() != (dst_w as usize) * (dst_h as usize) * 4 { return None; }
        if !force_emit && self.last_hash == Some(hash) { return None; }
        self.last_hash = Some(hash);
        Some((dst_w, dst_h))
    }
}

impl Drop for MagnifierRoiEngine {
    fn drop(&mut self) {
        unsafe {
            let _ = (self.mag_set_image_scaling_callback)(self.mag_hwnd, None);
            let _ = DestroyWindow(self.mag_hwnd);
            let _ = DestroyWindow(self.host_hwnd);
            let _ = (self.mag_uninitialize)();
            let _ = FreeLibrary(self.module);
        }
    }
}

struct GdiRoiFallbackEngine {
    mem_dc: HDC,
    bmp: HBITMAP,
    old_obj: HGDIOBJ,
    bits: *const u8,
    w: u16,
    h: u16,
    rgba_buf: Vec<u8>,
    last_hash: Option<u64>,
}

impl GdiRoiFallbackEngine {
    fn new() -> Self {
        Self {
            mem_dc: HDC::default(),
            bmp: HBITMAP::default(),
            old_obj: HGDIOBJ::default(),
            bits: std::ptr::null(),
            w: 0,
            h: 0,
            rgba_buf: Vec::with_capacity(320 * 64 * 4),
            last_hash: None,
        }
    }

    fn invalidate_hash(&mut self) {
        self.last_hash = None;
    }

    fn destroy(&mut self) {
        unsafe {
            if !self.mem_dc.0.is_null() {
                if !self.old_obj.0.is_null() {
                    let _ = SelectObject(self.mem_dc, self.old_obj);
                }
                if !self.bmp.0.is_null() {
                    let _ = DeleteObject(self.bmp.into());
                }
                let _ = DeleteDC(self.mem_dc);
            }
        }
        self.mem_dc = HDC::default();
        self.bmp = HBITMAP::default();
        self.old_obj = HGDIOBJ::default();
        self.bits = std::ptr::null();
        self.w = 0;
        self.h = 0;
    }

    fn ensure(&mut self, screen_dc: HDC, w: u16, h: u16) -> bool {
        if self.w == w && self.h == h && !self.mem_dc.0.is_null() && !self.bmp.0.is_null() && !self.bits.is_null() {
            return true;
        }
        self.destroy();
        unsafe {
            let mem_dc = CreateCompatibleDC(Some(screen_dc));
            if mem_dc.0.is_null() {
                return false;
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w as i32,
                    biHeight: -(h as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    biSizeImage: (w as u32) * (h as u32) * 4,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
            let Ok(bmp) = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0) else {
                let _ = DeleteDC(mem_dc);
                return false;
            };
            if bmp.0.is_null() || bits_ptr.is_null() {
                if !bmp.0.is_null() { let _ = DeleteObject(bmp.into()); }
                let _ = DeleteDC(mem_dc);
                return false;
            }
            let old_obj = SelectObject(mem_dc, bmp.into());
            self.mem_dc = mem_dc;
            self.bmp = bmp;
            self.old_obj = old_obj;
            self.bits = bits_ptr as *const u8;
            self.w = w;
            self.h = h;
            true
        }
    }

    fn capture_roi(&mut self, abs_roi: PhysRect, force_emit: bool) -> Option<(u16, u16)> {
        let (dst_w, dst_h) = compute_stream_target_dims(abs_roi.w.max(1) as u32, abs_roi.h.max(1) as u32, MAX_STREAM_PIXELS);
        let screen_dc = unsafe { GetDC(None) };
        if screen_dc.0.is_null() {
            return None;
        }
        if !self.ensure(screen_dc, dst_w, dst_h) {
            unsafe { let _ = ReleaseDC(None, screen_dc); }
            return None;
        }
        let ok = unsafe {
            let _ = SetStretchBltMode(self.mem_dc, COLORONCOLOR);
            StretchBlt(
                self.mem_dc,
                0,
                0,
                dst_w as i32,
                dst_h as i32,
                Some(screen_dc),
                abs_roi.x,
                abs_roi.y,
                abs_roi.w,
                abs_roi.h,
                SRCCOPY,
            )
            .as_bool()
        };
        unsafe { let _ = ReleaseDC(None, screen_dc); }
        if !ok {
            return None;
        }
        let bgra = unsafe { std::slice::from_raw_parts(self.bits, (dst_w as usize) * (dst_h as usize) * 4) };
        let hash = downsample_bgra_strided_to_rgba(
            bgra,
            (dst_w as usize) * 4,
            dst_w as u32,
            dst_h as u32,
            dst_w,
            dst_h,
            &mut self.rgba_buf,
        );
        if !force_emit && self.last_hash == Some(hash) {
            return None;
        }
        self.last_hash = Some(hash);
        Some((dst_w, dst_h))
    }
}

impl Drop for GdiRoiFallbackEngine {
    fn drop(&mut self) {
        self.destroy();
    }
}

fn query_monitor_rect(hmon: HMONITOR) -> Option<(i32, i32, i32, i32)> {
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(hmon, &mut mi).as_bool() } {
        let r = mi.rcMonitor;
        Some((r.left, r.top, r.right, r.bottom))
    } else {
        None
    }
}

fn ping_webview_frame(bar_win: &tauri::WebviewWindow, seq: u64) {
    let js = format!("window.__ATP_BACKDROP_PING__&&window.__ATP_BACKDROP_PING__({seq});");
    let _ = bar_win.eval(&js);
}

fn stream_still_allowed(bar_hwnd: windows::Win32::Foundation::HWND) -> bool {
    let active = window::is_stage_backdrop_active();
    let bar_visible = unsafe { IsWindowVisible(bar_hwnd).as_bool() };
    let overlay_visible = window::is_pick_overlay_visible();
    let modal_suppress = window::is_native_modal_suppress_topmost();
    should_stream_run(active, bar_visible, overlay_visible, modal_suppress)
}

fn emit_backdrop_frame(
    bar_win: &tauri::WebviewWindow,
    flags: u16,
    actual_roi_dip: HitRectDip,
    pixel_w: u16,
    pixel_h: u16,
    rgba: &[u8],
) {
    let seq = next_frame_seq();
    let meta = BackdropFrameMeta {
        version: BACKDROP_FRAME_VERSION,
        flags,
        seq,
        roi_x_dip: actual_roi_dip.x,
        roi_y_dip: actual_roi_dip.y,
        roi_w_dip: actual_roi_dip.w,
        roi_h_dip: actual_roi_dip.h,
        pixel_w,
        pixel_h,
    };
    store_latest_packet(encode_backdrop_frame_packet(&meta, rgba));
    ping_webview_frame(bar_win, seq);
}

/// Starts the single dedicated DXGI Desktop Duplication + GDI ROI fallback real-time stream worker.
pub fn start_realtime_backdrop_stream(app: AppHandle) {
    if STREAM_WORKER_STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    std::thread::Builder::new()
        .name("atp-backdrop-dxgi".into())
        .spawn(move || {
            let epoch = std::time::Instant::now();
            let mut policy = BackdropEnginePolicy::new();
            let mut dxgi: Option<DxgiDuplicatorEngine> = None;
            let mut mag: Option<MagnifierRoiEngine> = None;
            let mut mag_logged_err = false;
            let mut mag_retry_after_ms: u64 = 0;
            let mut gdi = GdiRoiFallbackEngine::new();
            let mut excl_guard: Option<window::TemporaryExcludeFromCaptureGuard> = None;
            let mut last_privacy_mode = select_capture_privacy_mode(window::is_user_hide_from_capture());
            let mut seen_epoch = None;
            let mut last_roi_dip: Option<HitRectDip> = None;
            let mut last_valid_union: Option<HitRectDip> = None;
            let mut last_hmon_raw: isize = 0;
            let mut last_emit_at: Option<std::time::Instant> = None;

            loop {
                pump_thread_messages();
                let active = window::is_stage_backdrop_active();
                let Some(bar_win) = app.get_webview_window("bar") else {
                    drop(excl_guard.take());
                    mag = None;
                    dxgi = None;
                    clear_latest_packet();
                    std::thread::sleep(std::time::Duration::from_millis(200));
                    continue;
                };
                let Some(bar_hwnd) = window::hwnd_of(&bar_win) else {
                    drop(excl_guard.take());
                    mag = None;
                    dxgi = None;
                    std::thread::sleep(std::time::Duration::from_millis(200));
                    continue;
                };
                let bar_visible = unsafe { IsWindowVisible(bar_hwnd).as_bool() };
                let overlay_visible = window::is_pick_overlay_visible();
                let modal_suppress = window::is_native_modal_suppress_topmost();
                if !should_stream_run(active, bar_visible, overlay_visible, modal_suppress) {
                    seen_epoch = None;
                    drop(excl_guard.take());
                    mag = None;
                    if !active || !bar_visible {
                        dxgi = None;
                        gdi.invalidate_hash();
                        last_roi_dip = None;
                        last_valid_union = None;
                        if !active {
                            clear_latest_packet();
                        }
                    }
                    std::thread::sleep(std::time::Duration::from_millis(if active { 60 } else { 220 }));
                    continue;
                }

                let cur_epoch = window::stage_backdrop_epoch();
                let mut force_emit = false;
                if refresh_after_pause(seen_epoch,cur_epoch) {
                    seen_epoch = Some(cur_epoch);
                    force_emit = true;
                    if let Some(ref mut d) = dxgi {
                        d.invalidate_hash();
                    }
                    if let Some(ref mut m) = mag {
                        m.invalidate_hash();
                    }
                    gdi.invalidate_hash();
                }

                if let Some(u) = window::stage_hit_rects_union_dip() {
                    last_valid_union = Some(u);
                }
                let Some(union_dip) = last_valid_union else {
                    std::thread::sleep(std::time::Duration::from_millis(40));
                    continue;
                };

                let mut stage_rc = RECT::default();
                if unsafe { GetWindowRect(bar_hwnd, &mut stage_rc).is_err() }
                    || stage_rc.right <= stage_rc.left
                    || stage_rc.bottom <= stage_rc.top
                {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                    continue;
                }
                let scale = window::dpi_scale_for_hwnd(bar_hwnd).max(0.5);
                let stage_w_dip = (((stage_rc.right - stage_rc.left) as f64) / scale).round().max(1.0) as i32;
                let stage_h_dip = (((stage_rc.bottom - stage_rc.top) as f64) / scale).round().max(1.0) as i32;
                let Some(roi_dip) = compute_padded_roi_dip(union_dip, stage_w_dip, stage_h_dip, ROI_BLEED_DIP) else {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                    continue;
                };

                let hmon = unsafe { MonitorFromWindow(bar_hwnd, MONITOR_DEFAULTTONEAREST) };
                let hmon_raw = hmon.0 as isize;
                if hmon_raw != last_hmon_raw {
                    last_hmon_raw = hmon_raw;
                    dxgi = None;
                    gdi.invalidate_hash();
                    policy.on_monitor_changed();
                    force_emit = true;
                }

                let roi_changed = last_roi_dip != Some(roi_dip);
                if roi_changed {
                    force_emit = true;
                }

                let privacy_mode = select_capture_privacy_mode(window::is_user_hide_from_capture());
                if privacy_mode != last_privacy_mode {
                    last_privacy_mode = privacy_mode;
                    drop(excl_guard.take());
                    mag = None;
                    if let Some(ref mut d) = dxgi { d.invalidate_hash(); }
                    gdi.invalidate_hash();
                    force_emit = true;
                }
                match privacy_mode {
                    BackdropCapturePrivacyMode::DirectDxgiExcluded => {
                        if excl_guard.is_none() {
                            excl_guard = window::acquire_temporary_capture_exclusion(bar_hwnd, 2);
                            force_emit = true;
                        }
                    }
                    BackdropCapturePrivacyMode::ZeroWdaMagnifier => {
                        // User keeps hideFromScreenCapture=false (OBS / remote desktop / screen-share):
                        // NEVER hold sustained WDA_EXCLUDEFROMCAPTURE on Bar!
                        drop(excl_guard.take());
                    }
                }

                let now_ms = epoch.elapsed().as_millis() as u64;
                if policy.should_probe_dxgi(now_ms) {
                    policy.mode = BackdropEngineMode::Dxgi;
                }

                let mon_rect = dxgi
                    .as_ref()
                    .map(|d| d.monitor_rect)
                    .or_else(|| query_monitor_rect(hmon))
                    .unwrap_or((stage_rc.left, stage_rc.top, stage_rc.right, stage_rc.bottom));
                let Some((abs_roi, dxgi_roi)) = dip_roi_to_phys_and_dxgi(
                    roi_dip,
                    scale,
                    (stage_rc.left, stage_rc.top),
                    mon_rect,
                ) else {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                    continue;
                };

                // Enforce 60 FPS frame rate ceiling (MIN_STREAM_FRAME_INTERVAL_MS = 16ms)
                if let Some(prev_at) = last_emit_at {
                    let elapsed = prev_at.elapsed().as_millis() as u64;
                    if elapsed < MIN_STREAM_FRAME_INTERVAL_MS {
                        std::thread::sleep(std::time::Duration::from_millis(MIN_STREAM_FRAME_INTERVAL_MS - elapsed));
                    }
                }

                let actual_roi_dip = phys_rect_to_stage_roi_dip(abs_roi, (stage_rc.left, stage_rc.top), scale);
                let mut emitted = false;
                if privacy_mode == BackdropCapturePrivacyMode::ZeroWdaMagnifier {
                    if mag.is_none() && now_ms >= mag_retry_after_ms {
                        match MagnifierRoiEngine::create(bar_hwnd) {
                            Ok(eng) => { mag = Some(eng); mag_logged_err = false; }
                            Err(err) => {
                                mag_retry_after_ms = now_ms.saturating_add(5_000);
                                if !mag_logged_err {
                                    mag_logged_err = true;
                                    log::warn!("[backdrop_stream] Zero-WDA Magnifier unavailable ({err}); keeping WDA_NONE without sustained exclusion");
                                }
                            }
                        }
                    }
                    let Some(ref mut mag_eng) = mag else {
                        std::thread::sleep(std::time::Duration::from_millis(120));
                        continue;
                    };
                    let mut should_sample_mag = force_emit;
                    if policy.mode == BackdropEngineMode::Dxgi {
                        if dxgi.is_none() {
                            match DxgiDuplicatorEngine::create_for_monitor(hmon) {
                                Ok(eng) => { dxgi = Some(eng); policy.on_dxgi_ok(); }
                                Err(err) => {
                                    policy.on_dxgi_unsupported(now_ms);
                                    if !policy.logged_fallback {
                                        policy.logged_fallback = true;
                                        log::warn!("[backdrop_stream] DXGI dirty-signal unavailable ({err}); polling Magnifier ROI at 30Hz");
                                    }
                                }
                            }
                        }
                        if let Some(ref mut eng) = dxgi {
                            let timeout_ms = if force_emit { 0 } else { DXGI_IDLE_TIMEOUT_MS };
                            match eng.wait_for_roi_dirty(dxgi_roi, timeout_ms) {
                                DxgiDirtySignal::Dirty => { policy.on_dxgi_ok(); should_sample_mag = true; }
                                DxgiDirtySignal::NoChange => {}
                                DxgiDirtySignal::AccessLost => {
                                    dxgi = None;
                                    let backoff = policy.on_dxgi_access_lost(epoch.elapsed().as_millis() as u64);
                                    std::thread::sleep(std::time::Duration::from_millis(backoff));
                                }
                                DxgiDirtySignal::Fatal(err) => {
                                    dxgi = None;
                                    policy.on_dxgi_unsupported(epoch.elapsed().as_millis() as u64);
                                    if !policy.logged_fallback {
                                        policy.logged_fallback = true;
                                        log::warn!("[backdrop_stream] DXGI dirty-signal fatal ({err}); polling Magnifier ROI at 30Hz");
                                    }
                                }
                            }
                        }
                    } else {
                        should_sample_mag = true;
                    }
                    if should_sample_mag && stream_still_allowed(bar_hwnd) {
                        let sample = mag_eng.capture_roi(bar_hwnd, abs_roi, force_emit);
                        pump_thread_messages();
                        if let Some((pixel_w, pixel_h)) = sample {
                            if !stream_still_allowed(bar_hwnd) {
                                mag = None;
                                continue;
                            }
                            let flag = if policy.mode == BackdropEngineMode::Dxgi { BACKDROP_FLAG_DXGI } else { 0 };
                            emit_backdrop_frame(&bar_win, flag, actual_roi_dip, pixel_w, pixel_h, &mag_eng.rgba_buf);
                            last_roi_dip = Some(roi_dip);
                            last_emit_at = Some(std::time::Instant::now());
                            emitted = true;
                        }
                    }
                    if !emitted && (policy.mode == BackdropEngineMode::GdiFallback || force_emit) {
                        std::thread::sleep(std::time::Duration::from_millis(33));
                    }
                    continue;
                }
                if policy.mode == BackdropEngineMode::Dxgi {
                    if dxgi.is_none() {
                        match DxgiDuplicatorEngine::create_for_monitor(hmon) {
                            Ok(eng) => {
                                dxgi = Some(eng);
                                policy.on_dxgi_ok();
                            }
                            Err(err) => {
                                policy.on_dxgi_unsupported(now_ms);
                                if !policy.logged_fallback {
                                    policy.logged_fallback = true;
                                    log::warn!("[backdrop_stream] DXGI unavailable ({err}); switching to GDI ROI fallback");
                                }
                            }
                        }
                    }
                    if let Some(ref mut eng) = dxgi {
                        // Non-blocking 0ms probe on force_emit keeps dragging over a static desktop
                        // at full 60 FPS (zero wasted 16ms timeout before 0.3ms GDI bridge).
                        let timeout_ms = if force_emit { 0 } else { DXGI_IDLE_TIMEOUT_MS };
                        match eng.acquire_roi(dxgi_roi, timeout_ms, force_emit) {
                            DxgiCaptureOutcome::Frame { clamped_dxgi_roi, pixel_w, pixel_h } => {
                                if !stream_still_allowed(bar_hwnd) {
                                    drop(excl_guard.take());
                                    continue;
                                }
                                policy.on_dxgi_ok();
                                let frame_abs = PhysRect {
                                    x: mon_rect.0 + clamped_dxgi_roi.x,
                                    y: mon_rect.1 + clamped_dxgi_roi.y,
                                    w: clamped_dxgi_roi.w,
                                    h: clamped_dxgi_roi.h,
                                };
                                let frame_roi_dip = phys_rect_to_stage_roi_dip(frame_abs, (stage_rc.left, stage_rc.top), scale);
                                emit_backdrop_frame(&bar_win, BACKDROP_FLAG_DXGI, frame_roi_dip, pixel_w, pixel_h, &eng.rgba_buf);
                                last_roi_dip = Some(roi_dip);
                                last_emit_at = Some(std::time::Instant::now());
                                emitted = true;
                            }
                            DxgiCaptureOutcome::NoChange => {
                                // If Bar itself moved/resized over a 100% static desktop (or DXGI
                                // hasn't presented its first desktop image yet), bridge via GDI (<0.3ms).
                                if force_emit && stream_still_allowed(bar_hwnd) {
                                    if let Some((pixel_w, pixel_h)) = gdi.capture_roi(abs_roi, true) {
                                        if !stream_still_allowed(bar_hwnd) {
                                            drop(excl_guard.take());
                                            continue;
                                        }
                                        emit_backdrop_frame(&bar_win, 0, actual_roi_dip, pixel_w, pixel_h, &gdi.rgba_buf);
                                        last_roi_dip = Some(roi_dip);
                                        last_emit_at = Some(std::time::Instant::now());
                                        emitted = true;
                                    }
                                }
                            }
                            DxgiCaptureOutcome::AccessLost => {
                                dxgi = None;
                                let backoff = policy.on_dxgi_access_lost(epoch.elapsed().as_millis() as u64);
                                if policy.mode == BackdropEngineMode::GdiFallback && !policy.logged_fallback {
                                    policy.logged_fallback = true;
                                    log::warn!("[backdrop_stream] DXGI AccessLost x5; temporarily using GDI ROI fallback");
                                }
                                std::thread::sleep(std::time::Duration::from_millis(backoff));
                            }
                            DxgiCaptureOutcome::Fatal(err) => {
                                dxgi = None;
                                policy.on_dxgi_unsupported(epoch.elapsed().as_millis() as u64);
                                if !policy.logged_fallback {
                                    policy.logged_fallback = true;
                                    log::warn!("[backdrop_stream] DXGI fatal ({err}); switching to GDI ROI fallback");
                                }
                            }
                        }
                    }
                }

                if policy.mode == BackdropEngineMode::GdiFallback && !emitted {
                    if let Some((pixel_w, pixel_h)) = gdi.capture_roi(abs_roi, force_emit) {
                        if !stream_still_allowed(bar_hwnd) {
                            drop(excl_guard.take());
                            continue;
                        }
                        emit_backdrop_frame(&bar_win, 0, actual_roi_dip, pixel_w, pixel_h, &gdi.rgba_buf);
                        last_roi_dip = Some(roi_dip);
                        last_emit_at = Some(std::time::Instant::now());
                    } else {
                        std::thread::sleep(std::time::Duration::from_millis(33));
                    }
                } else if force_emit && !emitted {
                    std::thread::sleep(std::time::Duration::from_millis(40));
                }
            }
        })
        .ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resume_same_epoch_forces_static_desktop_refresh() {
        assert!(!refresh_after_pause(Some(4),4));
        assert!(refresh_after_pause(None,4));
        assert!(refresh_after_pause(Some(4),5));
    }

    #[test]
    fn latest_frame_is_moved_once_and_supersedes_pending_frames() {
        store_latest_packet(vec![1]);
        let latest = vec![2; 256];
        let ptr = latest.as_ptr();
        store_latest_packet(latest);
        let response = take_latest_packet().unwrap();
        assert_eq!(response.as_ptr(), ptr);
        assert_eq!(response.len(), 256);
        assert!(take_latest_packet().is_none());
    }

    #[test]
    fn padded_roi_clamps_within_stage_bounds() {
        let u = HitRectDip { x: 10, y: 1000, w: 740, h: 120 };
        let r = compute_padded_roi_dip(u, 1920, 1080, 48).unwrap();
        assert_eq!(r, HitRectDip { x: 0, y: 952, w: 798, h: 128 });
        assert!(compute_padded_roi_dip(HitRectDip { x: 0, y: 0, w: 0, h: 50 }, 1920, 1080, 48).is_none());
    }

    #[test]
    fn dip_roi_handles_negative_secondary_monitor_coordinates() {
        let roi = HitRectDip { x: 100, y: 200, w: 400, h: 80 };
        let (abs, dxgi) = dip_roi_to_phys_and_dxgi(roi, 1.5, (-1920, 0), (-1920, 0, 0, 1080)).unwrap();
        assert_eq!(abs, PhysRect { x: -1770, y: 300, w: 600, h: 120 });
        assert_eq!(dxgi, PhysRect { x: 150, y: 300, w: 600, h: 120 });
    }

    #[test]
    fn stream_target_dims_respects_half_scale_and_pixel_cap() {
        assert_eq!(compute_stream_target_dims(800, 120, MAX_STREAM_PIXELS), (400, 60));
        let (w, h) = compute_stream_target_dims(2000, 1400, MAX_STREAM_PIXELS);
        assert!((w as u32) * (h as u32) <= MAX_STREAM_PIXELS);
        assert!(w > 100 && h > 100);
    }

    #[test]
    fn dirty_and_move_rect_intersection_filters_outside_updates() {
        let roi = PhysRect { x: 600, y: 900, w: 800, h: 120 };
        assert!(!any_rect_intersects_roi(&[(0, 0, 500, 400)], &[(1500, 0, 1920, 800)], roi));
        assert!(any_rect_intersects_roi(&[(700, 950, 720, 970)], &[], roi));
        assert!(any_rect_intersects_roi(&[], &[(500, 850, 650, 950)], roi));
    }

    #[test]
    fn atpb_v1_packet_round_trips_and_rejects_corrupt_header() {
        let meta = BackdropFrameMeta {
            version: BACKDROP_FRAME_VERSION,
            flags: BACKDROP_FLAG_DXGI,
            seq: 99,
            roi_x_dip: 520,
            roi_y_dip: 910,
            roi_w_dip: 780,
            roi_h_dip: 140,
            pixel_w: 2,
            pixel_h: 2,
        };
        let rgba = vec![10, 20, 30, 255, 40, 50, 60, 255, 70, 80, 90, 255, 1, 2, 3, 255];
        let mut pkt = encode_backdrop_frame_packet(&meta, &rgba);
        assert_eq!(pkt.len(), BACKDROP_FRAME_HEADER_BYTES + 16);
        let (dec_meta, dec_rgba) = decode_backdrop_frame_packet(&pkt).unwrap();
        assert_eq!(dec_meta, meta);
        assert_eq!(dec_rgba, rgba.as_slice());
        pkt[0] = b'X';
        assert!(decode_backdrop_frame_packet(&pkt).is_none());
    }

    #[test]
    fn downsample_bgra_swaps_channels_forces_opaque_alpha_and_hashes_changes() {
        // 2x2 BGRA with pitch=12 (4 padding bytes per row)
        let bgra = vec![
            10, 20, 30, 0,   40, 50, 60, 0,   0, 0, 0, 0,
            70, 80, 90, 0,  100, 110, 120, 0, 0, 0, 0, 0,
        ];
        let mut out = Vec::new();
        let h1 = downsample_bgra_strided_to_rgba(&bgra, 12, 2, 2, 2, 2, &mut out);
        assert_eq!(&out[0..4], &[30, 20, 10, 255]);
        assert_eq!(&out[12..16], &[120, 110, 100, 255]);
        let mut bgra2 = bgra.clone();
        bgra2[2] = 240;
        let h2 = downsample_bgra_strided_to_rgba(&bgra2, 12, 2, 2, 2, 2, &mut out);
        assert_ne!(h1, h2);
    }

    #[test]
    fn engine_policy_backoff_fallback_and_stream_run_guard() {
        assert!(should_stream_run(true, true, false, false));
        assert!(!should_stream_run(true, true, true, false));
        assert!(!should_stream_run(true, true, false, true));
        assert!(!should_stream_run(false, true, false, false));

        let mut p = BackdropEnginePolicy::new();
        assert_eq!(p.on_dxgi_access_lost(1000), 100);
        assert_eq!(p.on_dxgi_access_lost(1200), 250);
        assert_eq!(p.on_dxgi_access_lost(1500), 500);
        assert_eq!(p.on_dxgi_access_lost(2000), 500);
        assert_eq!(p.mode, BackdropEngineMode::Dxgi);
        assert_eq!(p.on_dxgi_access_lost(2500), 100);
        assert_eq!(p.mode, BackdropEngineMode::GdiFallback);
        assert!(!p.should_probe_dxgi(100_000));
        assert!(p.should_probe_dxgi(122_500));
        p.on_monitor_changed();
        assert_eq!(p.mode, BackdropEngineMode::Dxgi);
    }

    #[test]
    fn clamped_phys_roi_recomputes_stage_dip_and_clamps_to_texture() {
        let dip = phys_rect_to_stage_roi_dip(PhysRect { x: -1770, y: 300, w: 450, h: 120 }, (-1920, 0), 1.5);
        assert_eq!(dip, HitRectDip { x: 100, y: 200, w: 300, h: 80 });
        let c = clamp_dxgi_roi_to_tex(PhysRect { x: 1800, y: 1000, w: 300, h: 200 }, 1920, 1080).unwrap();
        assert_eq!(c, PhysRect { x: 1800, y: 1000, w: 120, h: 80 });
        assert!(clamp_dxgi_roi_to_tex(PhysRect { x: 2000, y: 0, w: 100, h: 100 }, 1920, 1080).is_none());
    }

    #[test]
    fn downsample_bgra_box_filter_averages_2x2_quad() {
        let bgra = vec![
            0, 20, 100, 0,   40, 20, 100, 0,
            80, 60, 100, 0, 120, 60, 100, 0,
        ];
        let mut out = Vec::new();
        let _ = downsample_bgra_strided_to_rgba(&bgra, 8, 2, 2, 1, 1, &mut out);
        assert_eq!(out, vec![100, 40, 60, 255]);
    }

    #[test]
    fn privacy_mode_never_holds_sustained_wda_when_user_allows_capture() {
        assert_eq!(select_capture_privacy_mode(false), BackdropCapturePrivacyMode::ZeroWdaMagnifier);
        assert_eq!(select_capture_privacy_mode(true), BackdropCapturePrivacyMode::DirectDxgiExcluded);
    }

    #[test]
    fn dxgi_first_frame_guard_rejects_unpresented_cursor_only_frames() {
        assert!(!dxgi_frame_has_valid_desktop_image(false, 0, 0));
        assert!(dxgi_frame_has_valid_desktop_image(false, 12345, 0));
        assert!(dxgi_frame_has_valid_desktop_image(false, 0, 1));
        assert!(dxgi_frame_has_valid_desktop_image(true, 0, 0));
    }

    #[test]
    fn mag_src_header_validates_format_offset_and_bounds() {
        let base_hdr = |format, offset, cb_size| MagImageHeader {
            width: 2,
            height: 2,
            format,
            stride: 8,
            offset,
            cb_size,
        };

        for fmt in [
            WIC_PIXEL_FORMAT_32BPP_BGRA,
            WIC_PIXEL_FORMAT_32BPP_PBGRA,
            WIC_PIXEL_FORMAT_32BPP_BGR,
            WIC_PIXEL_FORMAT_32BPP_RGBA,
        ] {
            assert_eq!(validate_mag_src_header(&base_hdr(fmt, 0, 16)), Some((0, 16)));
        }

        // Unsupported / 24bpp / zeroed pixel formats must be rejected
        assert_eq!(validate_mag_src_header(&base_hdr(GUID::zeroed(), 0, 16)), None);
        let bgr24 = GUID::from_u128(0x6fddc324_4e03_4bfe_b185_3d77768dc90c);
        assert_eq!(validate_mag_src_header(&base_hdr(bgr24, 0, 16)), None);

        // Non-zero offset must be checked against cb_size
        assert_eq!(
            validate_mag_src_header(&base_hdr(WIC_PIXEL_FORMAT_32BPP_RGBA, 16, 32)),
            Some((16, 16))
        );
        assert_eq!(
            validate_mag_src_header(&base_hdr(WIC_PIXEL_FORMAT_32BPP_RGBA, 16, 24)),
            None
        );

        // Overflow and under-stride rejection
        let overflow_hdr = MagImageHeader {
            width: 2,
            height: u32::MAX,
            format: WIC_PIXEL_FORMAT_32BPP_BGRA,
            stride: u32::MAX,
            offset: 0,
            cb_size: 0,
        };
        assert_eq!(validate_mag_src_header(&overflow_hdr), None);

        // End-to-end trampoline verifies non-zero offset is respected and bad format ignored
        let mut raw = vec![0u8; 32];
        // First 16 bytes are sentinel zeros; bytes 16..32 hold 2x2 BGRA=(10, 20, 30, 0)
        for i in (16..32).step_by(4) {
            raw[i..i + 4].copy_from_slice(&[10, 20, 30, 0]);
        }
        MAG_CB_SLOT.with(|cell| {
            let mut slot = cell.borrow_mut();
            slot.dst_w = 2;
            slot.dst_h = 2;
            slot.rgba_buf.clear();
            slot.received = false;
        });
        let bad_hdr = base_hdr(GUID::zeroed(), 16, 32);
        let _ = unsafe {
            mag_scaling_trampoline(
                HWND::default(),
                raw.as_mut_ptr().cast(),
                bad_hdr,
                std::ptr::null_mut(),
                bad_hdr,
                RECT::default(),
                RECT::default(),
                std::ptr::null_mut(),
            )
        };
        MAG_CB_SLOT.with(|cell| assert!(!cell.borrow().received));

        let good_hdr = base_hdr(WIC_PIXEL_FORMAT_32BPP_RGBA, 16, 32);
        let _ = unsafe {
            mag_scaling_trampoline(
                HWND::default(),
                raw.as_mut_ptr().cast(),
                good_hdr,
                std::ptr::null_mut(),
                good_hdr,
                RECT::default(),
                RECT::default(),
                std::ptr::null_mut(),
            )
        };
        MAG_CB_SLOT.with(|cell| {
            let slot = cell.borrow();
            assert!(slot.received);
            assert_eq!(&slot.rgba_buf[0..4], &[30, 20, 10, 255]);
        });

        // Non-blocking message pump returns cleanly on an empty thread queue
        pump_thread_messages();
    }
}

