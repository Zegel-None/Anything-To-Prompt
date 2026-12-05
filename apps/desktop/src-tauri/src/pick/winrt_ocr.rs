//! Shared Windows WinRT OCR (`Windows.Media.Ocr`) module with isolated COM worker thread,
//! localized region cropping, CJK + Latin text normalization, and strict wall-clock timeouts.
//!
//! # COM Threading Invariant
//! WinRT OCR activation and async execution NEVER run on the caller thread (especially the
//! hover MTA thread `dsb-uia-hover` or any UI/STA thread). Every OCR batch runs on an isolated
//! worker thread initialized with `COINIT_MULTITHREADED` and bounded by a strict wall-clock
//! deadline plus a worker-pool saturation guard.

use crate::captures::{RawScreenCapture, ScreenRect};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

/// Upper bound on concurrent background OCR worker threads so slow/stuck WinRT calls
/// can never leak unbounded OS threads.
const MAX_ACTIVE_OCR_WORKERS: usize = 4;

/// Maximum target edge (pixels) passed into `Windows.Media.Ocr::OcrEngine`
/// (Windows `OcrEngine::MaxImageDimension` is typically 2600px).
const MAX_OCR_BITMAP_DIM: u32 = 2200;

static ACTIVE_OCR_WORKERS: AtomicUsize = AtomicUsize::new(0);

/// Outcome status for an individual OCR region request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OcrStatus {
    /// OCR executed successfully (note: `text` may still be empty if the crop had no text).
    Ok,
    /// Input rectangle had non-positive size or clamped to `< 2x2` pixels.
    EmptyCrop,
    /// Input rectangle lay completely outside the RGBA image bounds.
    OutOfBounds,
    /// Batch wall-clock timeout expired (or `timeout_ms == 0` / worker pool saturated).
    Timeout,
    /// Windows WinRT `OcrEngine` is unavailable (e.g. missing language pack or non-Windows target).
    EngineUnavailable,
    /// Invalid image buffer or runtime bitmap/recognition failure.
    Error,
}

/// Single recognized text line mapped back into the original image coordinate space.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrLineItem {
    pub text: String,
    pub rect: ScreenRect,
}

/// Per-region OCR recognition output, preserving 1:1 index alignment with input `rects`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrResult {
    /// 0-based index into the input `rects` slice.
    pub region_index: usize,
    /// Requested region rectangle (in the caller's coordinate space).
    pub rect: ScreenRect,
    /// Normalized recognized text (lines joined by `\n`, trimmed).
    pub text: String,
    /// Individual recognized lines with image-space bounding boxes.
    #[serde(default)]
    pub lines: Vec<OcrLineItem>,
    /// Recognition status (`Ok` vs graceful degradation states).
    pub status: OcrStatus,
    /// Elapsed wall-clock time spent recognizing this region (milliseconds).
    pub elapsed_ms: u64,
    /// Optional diagnostic/degradation detail when `status != OcrStatus::Ok`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl OcrResult {
    fn failed(region_index: usize, rect: ScreenRect, status: OcrStatus, msg: impl Into<String>) -> Self {
        Self {
            region_index,
            rect,
            text: String::new(),
            lines: Vec::new(),
            status,
            elapsed_ms: 0,
            error: Some(msg.into()),
        }
    }

    pub fn is_ok(&self) -> bool {
        self.status == OcrStatus::Ok
    }
}

/// Clamped crop rectangle in image pixel space `[x0, x1) x [y0, y1)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ClampedCrop {
    x0: u32,
    y0: u32,
    w: u32,
    h: u32,
}

/// Preprocessed BGRA8 buffer ready to hand to `SoftwareBitmap` on the isolated WinRT thread.
#[derive(Debug, Clone)]
struct PreparedCrop {
    region_index: usize,
    crop: ClampedCrop,
    scale_x: f32,
    scale_y: f32,
    pad: u32,
    out_w: u32,
    out_h: u32,
    bgra: Vec<u8>,
}

#[derive(Debug, Clone)]
enum RegionOutcome {
    Ok {
        text: String,
        lines: Vec<OcrLineItem>,
        elapsed_ms: u64,
    },
    Error {
        status: OcrStatus,
        elapsed_ms: u64,
        message: String,
    },
}

#[derive(Debug, Clone)]
enum WorkerMessage {
    Region {
        region_index: usize,
        outcome: RegionOutcome,
    },
    EngineUnavailable(String),
}

struct ActiveWorkerGuard;

impl ActiveWorkerGuard {
    fn try_acquire() -> Option<Self> {
        let mut cur = ACTIVE_OCR_WORKERS.load(Ordering::Acquire);
        loop {
            if cur >= MAX_ACTIVE_OCR_WORKERS {
                return None;
            }
            match ACTIVE_OCR_WORKERS.compare_exchange_weak(
                cur,
                cur + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return Some(Self),
                Err(actual) => cur = actual,
            }
        }
    }
}

impl Drop for ActiveWorkerGuard {
    fn drop(&mut self) {
        ACTIVE_OCR_WORKERS.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Validates and clamps a `ScreenRect` against image dimensions `w x h`.
fn clamp_crop_rect(rect: ScreenRect, img_w: u32, img_h: u32) -> Result<ClampedCrop, (OcrStatus, &'static str)> {
    if rect.w <= 0 || rect.h <= 0 {
        return Err((OcrStatus::EmptyCrop, "empty rect (w <= 0 or h <= 0)"));
    }
    let iw = img_w as i64;
    let ih = img_h as i64;
    let rx0 = rect.x as i64;
    let ry0 = rect.y as i64;
    let rx1 = rx0.saturating_add(rect.w as i64);
    let ry1 = ry0.saturating_add(rect.h as i64);

    if rx1 <= 0 || ry1 <= 0 || rx0 >= iw || ry0 >= ih {
        return Err((OcrStatus::OutOfBounds, "rect outside image bounds"));
    }

    let x0 = rx0.clamp(0, iw) as u32;
    let y0 = ry0.clamp(0, ih) as u32;
    let x1 = rx1.clamp(0, iw) as u32;
    let y1 = ry1.clamp(0, ih) as u32;
    let cw = x1.saturating_sub(x0);
    let ch = y1.saturating_sub(y0);
    if cw < 2 || ch < 2 {
        return Err((OcrStatus::EmptyCrop, "clamped crop smaller than 2x2 px"));
    }

    Ok(ClampedCrop {
        x0,
        y0,
        w: cw,
        h: ch,
    })
}

/// Estimates border background color `(r, g, b)` from perimeter samples so uniform padding
/// never introduces an artificial high-contrast frame around the text crop.
fn estimate_border_rgb(rgba: &[u8], img_w: u32, crop: ClampedCrop) -> (u8, u8, u8) {
    let mut rs = Vec::with_capacity(32);
    let mut gs = Vec::with_capacity(32);
    let mut bs = Vec::with_capacity(32);

    let step_x = (crop.w / 8).max(1);
    let step_y = (crop.h / 8).max(1);
    let x_end = crop.x0 + crop.w - 1;
    let y_end = crop.y0 + crop.h - 1;

    let mut push_px = |px: u32, py: u32| {
        let idx = ((py as usize) * (img_w as usize) + (px as usize)) * 4;
        if idx + 2 < rgba.len() {
            rs.push(rgba[idx]);
            gs.push(rgba[idx + 1]);
            bs.push(rgba[idx + 2]);
        }
    };

    let mut x = crop.x0;
    while x <= x_end {
        push_px(x, crop.y0);
        push_px(x, y_end);
        x = x.saturating_add(step_x);
    }
    let mut y = crop.y0;
    while y <= y_end {
        push_px(crop.x0, y);
        push_px(x_end, y);
        y = y.saturating_add(step_y);
    }

    if rs.is_empty() {
        return (255, 255, 255);
    }
    rs.sort_unstable();
    gs.sort_unstable();
    bs.sort_unstable();
    let mid = rs.len() / 2;
    (rs[mid], gs[mid], bs[mid])
}

/// Crops, scales (upscaling small CJK crops for crisp strokes, downscaling huge crops to stay
/// inside `MAX_OCR_BITMAP_DIM`), pads with border color, and converts RGBA -> BGRA8 premultiplied.
fn prepare_crop_bgra(
    rgba: &[u8],
    img_w: u32,
    region_index: usize,
    crop: ClampedCrop,
) -> Option<PreparedCrop> {
    let cw = crop.w;
    let ch = crop.h;

    let desired_scale: f32 = if cw < 72 || ch < 40 {
        3.0
    } else if cw < 360 || ch < 180 {
        2.0
    } else {
        1.0
    };

    let mut pad = if desired_scale >= 2.0 { 16u32 } else { 8u32 };
    let max_content = MAX_OCR_BITMAP_DIM.saturating_sub(pad * 2).max(64);
    let max_dim = cw.max(ch) as f32;
    let effective_scale = (desired_scale).min(max_content as f32 / max_dim.max(1.0));
    let uw = ((cw as f32 * effective_scale).round() as u32).clamp(2, max_content);
    let uh = ((ch as f32 * effective_scale).round() as u32).clamp(2, max_content);
    if uw + pad * 2 > MAX_OCR_BITMAP_DIM || uh + pad * 2 > MAX_OCR_BITMAP_DIM {
        pad = 4;
    }

    let out_w = uw + pad * 2;
    let out_h = uh + pad * 2;

    let mut sub_rgba = vec![0u8; (cw as usize) * (ch as usize) * 4];
    for row in 0..ch {
        let src_start = (((crop.y0 + row) as usize) * (img_w as usize) + (crop.x0 as usize)) * 4;
        let src_end = src_start + (cw as usize) * 4;
        let dst_start = (row as usize) * (cw as usize) * 4;
        if src_end > rgba.len() {
            return None;
        }
        sub_rgba[dst_start..dst_start + (cw as usize) * 4].copy_from_slice(&rgba[src_start..src_end]);
    }

    let cropped_img = image::RgbaImage::from_raw(cw, ch, sub_rgba)?;
    let resized = if uw == cw && uh == ch {
        cropped_img
    } else {
        image::imageops::resize(&cropped_img, uw, uh, image::imageops::FilterType::CatmullRom)
    };

    let (pad_r, pad_g, pad_b) = estimate_border_rgb(rgba, img_w, crop);
    let total_px = (out_w as usize).checked_mul(out_h as usize)?;
    let mut bgra = vec![0u8; total_px.checked_mul(4)?];
    for chunk in bgra.as_chunks_mut::<4>().0 {
        chunk[0] = pad_b;
        chunk[1] = pad_g;
        chunk[2] = pad_r;
        chunk[3] = 255;
    }

    let raw_resized = resized.as_raw();
    for y in 0..uh {
        let src_row = (y as usize) * (uw as usize) * 4;
        let dst_row = (((y + pad) as usize) * (out_w as usize) + (pad as usize)) * 4;
        for x in 0..uw as usize {
            let si = src_row + x * 4;
            let di = dst_row + x * 4;
            let r = raw_resized[si];
            let g = raw_resized[si + 1];
            let b = raw_resized[si + 2];
            bgra[di] = b;
            bgra[di + 1] = g;
            bgra[di + 2] = r;
            bgra[di + 3] = 255;
        }
    }

    Some(PreparedCrop {
        region_index,
        crop,
        scale_x: uw as f32 / cw as f32,
        scale_y: uh as f32 / ch as f32,
        pad,
        out_w,
        out_h,
        bgra,
    })
}

/// Returns true if `c` is a CJK ideograph, Hiragana, Katakana, or fullwidth CJK punctuation.
#[inline]
fn is_cjk_char(c: char) -> bool {
    matches!(
        c as u32,
        0x3000..=0x303F
            | 0x3040..=0x30FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0xFF00..=0xFFEF
    )
}

/// Joins WinRT OCR words on a single line cleanly for mixed Chinese + English text:
/// - Eliminates WinRT's artificial spaces between individual CJK characters (`"用" "户"` -> `"用户"`).
/// - Preserves spaces between English/ASCII alphanumeric tokens (`"User" "Login"` -> `"User Login"`).
/// - Avoids stray spaces before closing punctuation or after opening punctuation.
pub fn join_ocr_words(words: &[&str]) -> String {
    let mut out = String::new();
    for raw in words {
        let token = raw.trim();
        if token.is_empty() {
            continue;
        }
        if let (Some(prev_ch), Some(next_ch)) = (out.chars().last(), token.chars().next()) {
            let need_space = should_insert_space(prev_ch, next_ch);
            if need_space {
                out.push(' ');
            }
        }
        out.push_str(token);
    }
    out
}

fn should_insert_space(prev: char, next: char) -> bool {
    if prev.is_whitespace() || next.is_whitespace() {
        return false;
    }
    if matches!(prev, '(' | '[' | '{' | '/' | '-' | '（' | '【' | '「' | '『') {
        return false;
    }
    if matches!(
        next,
        ')' | ']' | '}' | ',' | '.' | ':' | ';' | '!' | '?' | '/' | '%' | '）' | '】' | '」' | '』' | '，' | '。' | '：' | '；' | '！' | '？' | '、'
    ) {
        return false;
    }
    if is_cjk_char(prev) && is_cjk_char(next) {
        return false;
    }
    if prev.is_ascii_alphanumeric() && next.is_ascii_alphanumeric() {
        return true;
    }
    if matches!(prev, ',' | ';' | ':' | '.' | '!' | '?') && next.is_ascii_alphanumeric() {
        return true;
    }
    if (is_cjk_char(prev) && next.is_ascii_alphabetic())
        || (prev.is_ascii_alphabetic() && is_cjk_char(next))
    {
        return false;
    }
    false
}

/// Core batch runner parameterized by a worker execution closure so timeout & degradation paths
/// are 100% unit-testable without depending on OS OCR behavior.
fn run_ocr_batch_with_worker<F>(
    rgba: &[u8],
    w: u32,
    h: u32,
    rects: &[ScreenRect],
    timeout_ms: u64,
    worker_fn: F,
) -> Vec<OcrResult>
where
    F: FnOnce(Vec<PreparedCrop>, Instant, Arc<AtomicBool>, mpsc::Sender<WorkerMessage>) + Send + 'static,
{
    if rects.is_empty() {
        return Vec::new();
    }

    if timeout_ms == 0 {
        return rects
            .iter()
            .enumerate()
            .map(|(i, &r)| OcrResult::failed(i, r, OcrStatus::Timeout, "timeout_ms=0"))
            .collect();
    }

    let expected_bytes = (w as usize)
        .checked_mul(h as usize)
        .and_then(|px| px.checked_mul(4));
    let buffer_valid = w > 0
        && h > 0
        && expected_bytes.is_some_and(|need| rgba.len() >= need);
    if !buffer_valid {
        return rects
            .iter()
            .enumerate()
            .map(|(i, &r)| {
                OcrResult::failed(
                    i,
                    r,
                    OcrStatus::Error,
                    format!(
                        "invalid RGBA buffer: w={w} h={h} len={}",
                        rgba.len()
                    ),
                )
            })
            .collect();
    }

    let mut results: Vec<Option<OcrResult>> = vec![None; rects.len()];
    let mut prepared: Vec<PreparedCrop> = Vec::with_capacity(rects.len());

    for (idx, &rect) in rects.iter().enumerate() {
        match clamp_crop_rect(rect, w, h) {
            Ok(crop) => {
                if let Some(prep) = prepare_crop_bgra(rgba, w, idx, crop) {
                    prepared.push(prep);
                } else {
                    results[idx] = Some(OcrResult::failed(
                        idx,
                        rect,
                        OcrStatus::Error,
                        "failed to prepare BGRA crop",
                    ));
                }
            }
            Err((status, reason)) => {
                results[idx] = Some(OcrResult::failed(idx, rect, status, reason));
            }
        }
    }

    if prepared.is_empty() {
        return results
            .into_iter()
            .enumerate()
            .map(|(i, opt)| {
                opt.unwrap_or_else(|| {
                    OcrResult::failed(i, rects[i], OcrStatus::EmptyCrop, "no valid crop")
                })
            })
            .collect();
    }

    let Some(worker_guard) = ActiveWorkerGuard::try_acquire() else {
        for prep in prepared {
            results[prep.region_index] = Some(OcrResult::failed(
                prep.region_index,
                rects[prep.region_index],
                OcrStatus::Timeout,
                "OCR worker pool saturated",
            ));
        }
        return finalize_results(results, rects, timeout_ms);
    };

    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let cancelled = Arc::new(AtomicBool::new(false));
    let worker_cancelled = Arc::clone(&cancelled);
    let (tx, rx) = mpsc::channel::<WorkerMessage>();
    let pending_count = prepared.len();

    let spawn_res = std::thread::Builder::new()
        .name("dsb-winrt-ocr".to_string())
        .spawn(move || {
            let _guard = worker_guard;
            worker_fn(prepared, deadline, worker_cancelled, tx);
        });

    if let Err(e) = spawn_res {
        // Guard was moved into closure only on success; on spawn failure it is already dropped.
        for (i, slot) in results.iter_mut().enumerate() {
            if slot.is_none() {
                *slot = Some(OcrResult::failed(
                    i,
                    rects[i],
                    OcrStatus::Error,
                    format!("failed to spawn OCR worker thread: {e}"),
                ));
            }
        }
        return finalize_results(results, rects, timeout_ms);
    }

    let mut received = 0usize;
    let mut engine_unavailable_msg: Option<String> = None;

    while received < pending_count {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            cancelled.store(true, Ordering::Release);
            break;
        }
        match rx.recv_timeout(remaining) {
            Ok(WorkerMessage::Region {
                region_index,
                outcome,
            }) => {
                received += 1;
                if region_index < results.len() {
                    results[region_index] = Some(match outcome {
                        RegionOutcome::Ok {
                            text,
                            lines,
                            elapsed_ms,
                        } => OcrResult {
                            region_index,
                            rect: rects[region_index],
                            text,
                            lines,
                            status: OcrStatus::Ok,
                            elapsed_ms,
                            error: None,
                        },
                        RegionOutcome::Error {
                            status,
                            elapsed_ms,
                            message,
                        } => OcrResult {
                            region_index,
                            rect: rects[region_index],
                            text: String::new(),
                            lines: Vec::new(),
                            status,
                            elapsed_ms,
                            error: Some(message),
                        },
                    });
                }
            }
            Ok(WorkerMessage::EngineUnavailable(msg)) => {
                engine_unavailable_msg = Some(msg);
                break;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                cancelled.store(true, Ordering::Release);
                break;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                break;
            }
        }
    }

    if let Some(msg) = engine_unavailable_msg {
        for (i, slot) in results.iter_mut().enumerate() {
            if slot.is_none() {
                *slot = Some(OcrResult::failed(
                    i,
                    rects[i],
                    OcrStatus::EngineUnavailable,
                    msg.clone(),
                ));
            }
        }
    }

    finalize_results(results, rects, timeout_ms)
}

fn finalize_results(
    results: Vec<Option<OcrResult>>,
    rects: &[ScreenRect],
    timeout_ms: u64,
) -> Vec<OcrResult> {
    results
        .into_iter()
        .enumerate()
        .map(|(i, slot)| {
            slot.unwrap_or_else(|| {
                OcrResult::failed(
                    i,
                    rects[i],
                    OcrStatus::Timeout,
                    format!("OCR timed out after {timeout_ms}ms"),
                )
            })
        })
        .collect()
}

/// Runs batch WinRT OCR (`Windows.Media.Ocr`) on one or more crop rectangles inside an RGBA8 buffer.
///
/// - Each `rect` in `rects` is in pixel coordinates relative to the top-left `(0, 0)` of `rgba`.
/// - Always executes COM/WinRT initialization and recognition on an isolated worker thread,
///   never touching the caller's COM apartment.
/// - Strictly bounded by `timeout_ms` wall-clock time; regions not completed before deadline
///   degrade gracefully to `OcrStatus::Timeout` without panicking.
/// - Returns a `Vec<OcrResult>` with the exact same length and ordering as `rects`.
pub fn ocr_regions(
    rgba: &[u8],
    w: u32,
    h: u32,
    rects: &[ScreenRect],
    timeout_ms: u64,
) -> Vec<OcrResult> {
    run_ocr_batch_with_worker(rgba, w, h, rects, timeout_ms, execute_winrt_ocr_worker)
}

/// Convenience helper for OCR on a single image-space rectangle.
pub fn ocr_single_region(
    rgba: &[u8],
    w: u32,
    h: u32,
    rect: ScreenRect,
    timeout_ms: u64,
) -> OcrResult {
    ocr_regions(rgba, w, h, &[rect], timeout_ms)
        .into_iter()
        .next()
        .unwrap_or_else(|| OcrResult::failed(0, rect, OcrStatus::Error, "empty batch result"))
}

/// Convenience helper for OCR on virtual-screen rectangles against a `RawScreenCapture`.
/// Translates screen coordinates by `(-raw.origin_x, -raw.origin_y)` into capture-local image
/// space, runs `ocr_regions`, and maps output `rect` and `lines[].rect` back into virtual-screen
/// coordinates.
pub fn ocr_capture_regions(
    raw: &RawScreenCapture,
    screen_rects: &[ScreenRect],
    timeout_ms: u64,
) -> Vec<OcrResult> {
    let local_rects: Vec<ScreenRect> = screen_rects
        .iter()
        .map(|r| ScreenRect {
            x: r.x.saturating_sub(raw.origin_x),
            y: r.y.saturating_sub(raw.origin_y),
            w: r.w,
            h: r.h,
        })
        .collect();

    let mut out = ocr_regions(
        raw.image.as_raw(),
        raw.image.width(),
        raw.image.height(),
        &local_rects,
        timeout_ms,
    );

    for (idx, item) in out.iter_mut().enumerate() {
        if let Some(&orig_rect) = screen_rects.get(idx) {
            item.rect = orig_rect;
        }
        for line in &mut item.lines {
            line.rect.x = line.rect.x.saturating_add(raw.origin_x);
            line.rect.y = line.rect.y.saturating_add(raw.origin_y);
        }
    }
    out
}

/// Probes whether Windows WinRT `OcrEngine` can be instantiated on an isolated COM MTA thread.
pub fn is_winrt_ocr_available() -> bool {
    #[cfg(target_os = "windows")]
    {
        let (tx, rx) = mpsc::channel::<bool>();
        let spawn = std::thread::Builder::new()
            .name("dsb-winrt-ocr-probe".to_string())
            .spawn(move || {
                let _com = ComMtaGuard::init();
                let ok = windows::Media::Ocr::OcrEngine::TryCreateFromUserProfileLanguages().is_ok();
                let _ = tx.send(ok);
            });
        if spawn.is_err() {
            return false;
        }
        rx.recv_timeout(Duration::from_millis(500)).unwrap_or(false)
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

#[cfg(target_os = "windows")]
struct ComMtaGuard {
    should_uninit: bool,
}

#[cfg(target_os = "windows")]
impl ComMtaGuard {
    fn init() -> Self {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        // Pair CoUninitialize ONLY when CoInitializeEx succeeded (S_OK / S_FALSE).
        Self {
            should_uninit: hr.is_ok(),
        }
    }
}

#[cfg(target_os = "windows")]
impl Drop for ComMtaGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe {
                windows::Win32::System::Com::CoUninitialize();
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn execute_winrt_ocr_worker(
    crops: Vec<PreparedCrop>,
    deadline: Instant,
    cancelled: Arc<AtomicBool>,
    tx: mpsc::Sender<WorkerMessage>,
) {
    use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::DataWriter;

    let _com = ComMtaGuard::init();

    let engine = match OcrEngine::TryCreateFromUserProfileLanguages() {
        Ok(eng) => eng,
        Err(e) => {
            let _ = tx.send(WorkerMessage::EngineUnavailable(format!(
                "WinRT OcrEngine unavailable: {e}"
            )));
            return;
        }
    };

    for prep in crops {
        if cancelled.load(Ordering::Acquire) || Instant::now() >= deadline {
            break;
        }
        let started = Instant::now();
        let outcome = (|| -> Result<(String, Vec<OcrLineItem>), String> {
            let writer = DataWriter::new().map_err(|e| format!("DataWriter::new: {e}"))?;
            writer
                .WriteBytes(&prep.bgra)
                .map_err(|e| format!("DataWriter::WriteBytes: {e}"))?;
            let buffer = writer
                .DetachBuffer()
                .map_err(|e| format!("DataWriter::DetachBuffer: {e}"))?;
            let bitmap = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
                &buffer,
                BitmapPixelFormat::Bgra8,
                prep.out_w as i32,
                prep.out_h as i32,
                BitmapAlphaMode::Premultiplied,
            )
            .map_err(|e| format!("SoftwareBitmap::CreateCopyWithAlphaFromBuffer: {e}"))?;

            let op = engine
                .RecognizeAsync(&bitmap)
                .map_err(|e| format!("OcrEngine::RecognizeAsync: {e}"))?;
            let ocr_res = op
                .join()
                .map_err(|e| format!("RecognizeAsync::join: {e}"))?;

            let mut parsed_lines: Vec<(f32, OcrLineItem)> = Vec::new();
            if let Ok(lines) = ocr_res.Lines() {
                for line in lines {
                    let Ok(words) = line.Words() else {
                        continue;
                    };
                    let mut word_texts: Vec<String> = Vec::new();
                    let mut min_x = f32::MAX;
                    let mut min_y = f32::MAX;
                    let mut max_x = f32::MIN;
                    let mut max_y = f32::MIN;

                    for word in words {
                        if let Ok(wt) = word.Text() {
                            let s = wt.to_string();
                            let trimmed = s.trim();
                            if !trimmed.is_empty() {
                                word_texts.push(trimmed.to_string());
                            }
                        }
                        if let Ok(br) = word.BoundingRect() {
                            min_x = min_x.min(br.X);
                            min_y = min_y.min(br.Y);
                            max_x = max_x.max(br.X + br.Width);
                            max_y = max_y.max(br.Y + br.Height);
                        }
                    }

                    let refs: Vec<&str> = word_texts.iter().map(String::as_str).collect();
                    let line_text = join_ocr_words(&refs);
                    if line_text.is_empty() {
                        continue;
                    }

                    let line_rect = if min_x <= max_x && min_y <= max_y {
                        let pad_f = prep.pad as f32;
                        let inv_sx = if prep.scale_x > 0.0 {
                            1.0 / prep.scale_x
                        } else {
                            1.0
                        };
                        let inv_sy = if prep.scale_y > 0.0 {
                            1.0 / prep.scale_y
                        } else {
                            1.0
                        };
                        let lx0 = ((min_x - pad_f) * inv_sx).clamp(0.0, prep.crop.w as f32);
                        let ly0 = ((min_y - pad_f) * inv_sy).clamp(0.0, prep.crop.h as f32);
                        let lx1 = ((max_x - pad_f) * inv_sx).clamp(lx0, prep.crop.w as f32);
                        let ly1 = ((max_y - pad_f) * inv_sy).clamp(ly0, prep.crop.h as f32);
                        ScreenRect {
                            x: prep.crop.x0 as i32 + lx0.floor() as i32,
                            y: prep.crop.y0 as i32 + ly0.floor() as i32,
                            w: (lx1 - lx0).ceil().max(1.0) as i32,
                            h: (ly1 - ly0).ceil().max(1.0) as i32,
                        }
                    } else {
                        ScreenRect {
                            x: prep.crop.x0 as i32,
                            y: prep.crop.y0 as i32,
                            w: prep.crop.w as i32,
                            h: prep.crop.h as i32,
                        }
                    };

                    parsed_lines.push((
                        if min_y.is_finite() { min_y } else { 0.0 },
                        OcrLineItem {
                            text: line_text,
                            rect: line_rect,
                        },
                    ));
                }
            }

            parsed_lines.sort_by(|a, b| {
                a.0.partial_cmp(&b.0)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });

            let items: Vec<OcrLineItem> = parsed_lines.into_iter().map(|(_, item)| item).collect();
            let text = if items.is_empty() {
                ocr_res
                    .Text()
                    .map(|t| t.to_string().trim().to_string())
                    .unwrap_or_default()
            } else {
                items
                    .iter()
                    .map(|l| l.text.as_str())
                    .collect::<Vec<_>>()
                    .join("\n")
            };

            Ok((text, items))
        })();

        let elapsed_ms = started.elapsed().as_millis() as u64;
        let msg = match outcome {
            Ok((text, lines)) => WorkerMessage::Region {
                region_index: prep.region_index,
                outcome: RegionOutcome::Ok {
                    text,
                    lines,
                    elapsed_ms,
                },
            },
            Err(message) => WorkerMessage::Region {
                region_index: prep.region_index,
                outcome: RegionOutcome::Error {
                    status: OcrStatus::Error,
                    elapsed_ms,
                    message,
                },
            },
        };
        if tx.send(msg).is_err() {
            break;
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn execute_winrt_ocr_worker(
    _crops: Vec<PreparedCrop>,
    _deadline: Instant,
    _cancelled: Arc<AtomicBool>,
    tx: mpsc::Sender<WorkerMessage>,
) {
    let _ = tx.send(WorkerMessage::EngineUnavailable(
        "WinRT OCR is only supported on Windows".to_string(),
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid_rgba(w: u32, h: u32, r: u8, g: u8, b: u8) -> Vec<u8> {
        let mut buf = vec![0u8; (w as usize) * (h as usize) * 4];
        for px in buf.as_chunks_mut::<4>().0 {
            px[0] = r;
            px[1] = g;
            px[2] = b;
            px[3] = 255;
        }
        buf
    }

    #[test]
    fn empty_rects_returns_empty_immediately() {
        let img = solid_rgba(64, 64, 255, 255, 255);
        let res = ocr_regions(&img, 64, 64, &[], 500);
        assert!(res.is_empty());
    }

    #[test]
    fn zero_timeout_degrades_gracefully_without_panicking() {
        let img = solid_rgba(100, 80, 240, 240, 240);
        let rects = [
            ScreenRect {
                x: 10,
                y: 10,
                w: 40,
                h: 24,
            },
            ScreenRect {
                x: 50,
                y: 30,
                w: 40,
                h: 24,
            },
        ];
        let res = ocr_regions(&img, 100, 80, &rects, 0);
        assert_eq!(res.len(), 2);
        for (i, item) in res.iter().enumerate() {
            assert_eq!(item.region_index, i);
            assert_eq!(item.status, OcrStatus::Timeout);
            assert!(item.text.is_empty());
            assert!(item.error.is_some());
        }
    }

    #[test]
    fn invalid_buffer_and_boundary_rects_do_not_panic() {
        // Zero dimensions / truncated buffer
        let tiny = vec![255u8; 10];
        let rect = ScreenRect {
            x: 0,
            y: 0,
            w: 20,
            h: 20,
        };
        let bad = ocr_regions(&tiny, 50, 50, &[rect], 200);
        assert_eq!(bad.len(), 1);
        assert_eq!(bad[0].status, OcrStatus::Error);

        let zero_dim = ocr_regions(&[], 0, 0, &[rect], 200);
        assert_eq!(zero_dim.len(), 1);
        assert_eq!(zero_dim[0].status, OcrStatus::Error);

        // Empty crop & completely out-of-bounds crops (no WinRT thread needed!)
        let img = solid_rgba(100, 100, 255, 255, 255);
        let rects = [
            ScreenRect {
                x: 10,
                y: 10,
                w: 0,
                h: 20,
            },
            ScreenRect {
                x: 10,
                y: 10,
                w: 20,
                h: -5,
            },
            ScreenRect {
                x: -60,
                y: 10,
                w: 40,
                h: 20,
            },
            ScreenRect {
                x: 120,
                y: 10,
                w: 40,
                h: 20,
            },
            ScreenRect {
                x: 99,
                y: 99,
                w: 10,
                h: 10,
            },
        ];
        let res = ocr_regions(&img, 100, 100, &rects, 300);
        assert_eq!(res.len(), 5);
        assert_eq!(res[0].status, OcrStatus::EmptyCrop);
        assert_eq!(res[1].status, OcrStatus::EmptyCrop);
        assert_eq!(res[2].status, OcrStatus::OutOfBounds);
        assert_eq!(res[3].status, OcrStatus::OutOfBounds);
        assert_eq!(res[4].status, OcrStatus::EmptyCrop); // clamped 1x1 < 2x2
    }

    #[test]
    fn partial_out_of_bounds_rect_clamps_cleanly() {
        let clamped = clamp_crop_rect(
            ScreenRect {
                x: -10,
                y: -5,
                w: 40,
                h: 30,
            },
            100,
            100,
        )
        .expect("partially overlapping rect should clamp");
        assert_eq!(
            clamped,
            ClampedCrop {
                x0: 0,
                y0: 0,
                w: 30,
                h: 25
            }
        );

        let right_clipped = clamp_crop_rect(
            ScreenRect {
                x: 80,
                y: 70,
                w: 60,
                h: 50,
            },
            100,
            100,
        )
        .expect("bottom-right overlapping rect should clamp");
        assert_eq!(
            right_clipped,
            ClampedCrop {
                x0: 80,
                y0: 70,
                w: 20,
                h: 30
            }
        );
    }

    #[test]
    fn worker_timeout_returns_partial_results_and_cancels_cleanly() {
        let img = solid_rgba(120, 80, 250, 250, 250);
        let rects = [
            ScreenRect {
                x: 5,
                y: 5,
                w: 40,
                h: 30,
            },
            ScreenRect {
                x: 60,
                y: 5,
                w: 40,
                h: 30,
            },
        ];

        let started = Instant::now();
        let res = run_ocr_batch_with_worker(
            &img,
            120,
            80,
            &rects,
            60,
            |crops, _deadline, cancelled, tx| {
                // First region finishes immediately
                let _ = tx.send(WorkerMessage::Region {
                    region_index: crops[0].region_index,
                    outcome: RegionOutcome::Ok {
                        text: "节点一".to_string(),
                        lines: vec![],
                        elapsed_ms: 2,
                    },
                });
                // Second region simulates a slow hang that exceeds the 60ms timeout
                for _ in 0..20 {
                    if cancelled.load(Ordering::Acquire) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(15));
                }
            },
        );
        let elapsed = started.elapsed();

        assert_eq!(res.len(), 2);
        assert_eq!(res[0].status, OcrStatus::Ok);
        assert_eq!(res[0].text, "节点一");
        assert_eq!(res[1].status, OcrStatus::Timeout);
        assert!(res[1].text.is_empty());
        assert!(
            elapsed < Duration::from_millis(250),
            "caller should enforce timeout quickly, took {:?}",
            elapsed
        );
    }

    #[test]
    fn worker_engine_unavailable_degrades_all_pending_regions() {
        let img = solid_rgba(100, 60, 255, 255, 255);
        let rects = [
            ScreenRect {
                x: 5,
                y: 5,
                w: 30,
                h: 20,
            },
            ScreenRect {
                x: 50,
                y: 5,
                w: 30,
                h: 20,
            },
        ];

        let res = run_ocr_batch_with_worker(
            &img,
            100,
            60,
            &rects,
            300,
            |_crops, _deadline, _cancelled, tx| {
                let _ = tx.send(WorkerMessage::EngineUnavailable(
                    "no OCR language packs installed".to_string(),
                ));
            },
        );

        assert_eq!(res.len(), 2);
        assert!(res.iter().all(|r| r.status == OcrStatus::EngineUnavailable));
        assert!(res.iter().all(|r| r.text.is_empty()));
    }

    #[test]
    fn join_ocr_words_handles_cjk_english_and_mixed_punctuation() {
        assert_eq!(join_ocr_words(&["用", "户", "登", "录"]), "用户登录");
        assert_eq!(join_ocr_words(&["User", "Login", "Flow"]), "User Login Flow");
        assert_eq!(
            join_ocr_words(&["第", "1", "步", ":", "Auth", "Service"]),
            "第1步: Auth Service"
        );
        assert_eq!(
            join_ocr_words(&["API", "(", "v2", ")", ",", "Ready"]),
            "API(v2), Ready"
        );
    }

    #[test]
    #[ignore = "requires live Windows WinRT OcrEngine language pack"]
    fn live_winrt_ocr_smoke_test() {
        let img = solid_rgba(160, 80, 255, 255, 255);
        let res = ocr_single_region(
            &img,
            160,
            80,
            ScreenRect {
                x: 10,
                y: 10,
                w: 140,
                h: 60,
            },
            1500,
        );
        assert!(
            matches!(res.status, OcrStatus::Ok | OcrStatus::EngineUnavailable),
            "unexpected status: {:?}",
            res
        );
    }
}
