//! Word / WPS Writer COM adapter (Wave M4 slice `m4-word-excel`).
//!
//! Connects to `Word.Application` (`winword.exe`) or `KWPS.Application` (`wps.exe` / `wpsoffice.exe`)
//! exclusively through the medium-integrity persistent STA broker channel (`BrokerClient::call_office_com`).
//!
//! Design invariants:
//! - **Strictly read-only**: zero selection-mutating COM calls anywhere in COM scripts (never
//!   mutates user caret/selection or marks documents dirty).
//! - **No `exit` in persistent STA scripts**: scripts wrap body in `& { ... }` and use `return` so
//!   the shared PowerShell 5.1 STA host stays alive across requests.
//! - **Built-in `RPC_E_CALL_REJECTED` (0x80010001) retry** for active typing / modal-busy resilience.
//! - **Single Per-Monitor DPI conversion in Rust**: PowerShell returns raw COM screen coordinates
//!   and page geometry in points; Rust projects once to physical screen pixels.

use crate::broker::{BrokerClient, ComScriptReq};
use crate::captures::ScreenRect;
use crate::pick::adapters::office::format_live_edit_guidance;
use crate::pick::adapters::{AdapterContext, AdapterOutput};
use crate::pick::grounding::{dpi_scale_for_point, sanitize_dpi_scale};
use crate::pick::types::CapturedGeometry;
use crate::window::dpi_scale_for_hwnd;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::UI::HiDpi::{
    LogicalToPhysicalPointForPerMonitorDPI, PhysicalToLogicalPointForPerMonitorDPI,
};
use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

const WORD_PAGE_PROBE_TIMEOUT_MS: u64 = 1200;
const WORD_TEXT_PICK_TIMEOUT_MS: u64 = 1600;
const WORD_HOVER_FRESH_MS: u64 = 1800;
const WORD_HOVER_STALE_SERVE_MS: u64 = 3500;
const WORD_HOVER_FAIL_COOLDOWN_MS: u64 = 900;

/// Returns `true` if `exe_name` belongs to WPS Writer (`wps.exe` / `wpsoffice.exe`).
pub fn is_wps_writer_exe(exe_name: &str) -> bool {
    matches!(
        exe_name.trim().to_ascii_lowercase().as_str(),
        "wps.exe" | "wpsoffice.exe"
    )
}

/// Returns `true` if `exe_name` belongs to MS Word (`winword.exe`).
pub fn is_ms_word_exe(exe_name: &str) -> bool {
    exe_name.trim().eq_ignore_ascii_case("winword.exe")
}

/// Strictly maps process executable name to isolated COM ProgIDs to prevent cross-talk
/// when Microsoft Word and WPS Writer are open simultaneously.
pub fn word_com_prog_ids_for_exe(exe_name: &str) -> &'static [&'static str] {
    if is_ms_word_exe(exe_name) {
        &["Word.Application"]
    } else if is_wps_writer_exe(exe_name) {
        &["KWPS.Application", "Kwps.Application"]
    } else {
        &["Word.Application", "KWPS.Application", "Kwps.Application"]
    }
}

/// Canonical cache key inside the persistent STA host `$global:ATP_COM_CACHE`.
pub fn word_com_cache_key(exe_name: &str, target_pid: Option<u32>) -> String {
    let prog = word_com_prog_ids_for_exe(exe_name)[0];
    format!("word:{}:{}", prog, target_pid.unwrap_or(0))
}

/// Determines whether a Word / WPS Writer page is blank.
///
/// A page is considered blank iff:
/// 1. Removing page breaks (`\x0c`), soft line breaks (`\x0b`), CR/LF, zero-width marks,
///    and all Unicode whitespace characters leaves length 0; AND
/// 2. Both `inline_shapes_count` and `shapes_count` on that page are 0.
pub fn is_word_page_blank(
    page_text: &str,
    inline_shapes_count: usize,
    shapes_count: usize,
) -> bool {
    if inline_shapes_count > 0 || shapes_count > 0 {
        return false;
    }
    stripped_word_page_visible_len(page_text) == 0
}

/// Counts visible characters on a Word page after stripping form feeds (`\x0c`),
/// vertical tabs (`\x0b`), line breaks, BOM/ZWSP, and whitespace.
pub fn stripped_word_page_visible_len(page_text: &str) -> usize {
    page_text
        .chars()
        .filter(|&c| {
            !matches!(
                c,
                '\x0c' | '\x0b' | '\r' | '\n' | '\u{feff}' | '\u{200b}' | '\u{200c}' | '\u{200d}'
            ) && !c.is_whitespace()
        })
        .count()
}

/// Formats the refined capsule `display_name` for a Word / WPS Writer page.
///
/// Examples:
/// - `winword.exe`, page 4, non-blank -> `"Word·第4页"`
/// - `winword.exe`, page 4, blank     -> `"Word·第4页(空白页)"`
/// - `wps.exe`, page 4, non-blank     -> `"WPS文字·第4页"`
/// - `wps.exe`, page 4, blank         -> `"WPS文字·第4页(空白页)"`
pub fn format_word_page_display_name(
    exe_name: &str,
    page_number: u32,
    is_blank_page: bool,
) -> String {
    let prefix = if is_wps_writer_exe(exe_name) {
        "WPS文字"
    } else {
        "Word"
    };
    match (page_number, is_blank_page) {
        (n, true) if n > 0 => format!("{prefix}·第{n}页(空白页)"),
        (n, false) if n > 0 => format!("{prefix}·第{n}页"),
        (0, true) => format!("{prefix}·空白页"),
        _ => prefix.to_string(),
    }
}

/// Structured result of probing the exact Word / WPS Writer page under a screen point.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WordPageProbeResult {
    pub prog_id: String,
    pub full_name: String,
    pub doc_name: String,
    pub page_number: u32,
    pub page_count: u32,
    pub is_blank_page: bool,
    pub page_text: String,
    pub page_text_len: usize,
    pub inline_shapes_count: usize,
    pub shapes_count: usize,
    pub page_width_pt: f64,
    pub page_height_pt: f64,
    pub zoom_pct: f64,
    pub page_rect: ScreenRect,
    pub display_name: String,
    pub geometry: CapturedGeometry,
    pub rect_method: String,
}

/// Read-only result of a Word / WPS Writer text drag pick (zero selection mutation).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WordTextPickOutcome {
    pub prog_id: String,
    pub full_name: String,
    pub doc_name: String,
    pub selected_text: String,
    pub page_number: u32,
    pub page_count: u32,
    pub is_blank_page: bool,
    pub paragraph_text: String,
    pub range_start: Option<i32>,
    pub range_end: Option<i32>,
    pub screen_rect: Option<ScreenRect>,
    pub display_name: String,
    pub geometry: Option<CapturedGeometry>,
}

/// Non-blocking hover lookup result for `pick/mod.rs` 18Hz hover inspection on Word / WPS canvas.
#[derive(Debug, Clone, PartialEq)]
pub enum WordHoverLookup {
    /// Cached page geometry is ready and contains the cursor point.
    Page(Box<WordPageProbeResult>),
    /// Async COM probe is in flight; caller may show temporary loading or fallback.
    Loading,
    /// Cursor is outside page paper area or COM probe unavailable.
    Miss,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawPointRect {
    #[serde(default)]
    x: i32,
    #[serde(default)]
    y: i32,
    #[serde(default)]
    w: i32,
    #[serde(default)]
    h: i32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawWordPagePayload {
    #[serde(default)]
    prog_id: String,
    #[serde(default)]
    full_name: String,
    #[serde(default)]
    doc_name: String,
    #[serde(default)]
    page_number: u32,
    #[serde(default)]
    page_count: u32,
    #[serde(default)]
    page_text: String,
    #[serde(default)]
    inline_shapes_count: usize,
    #[serde(default)]
    shapes_count: usize,
    #[serde(default)]
    page_width_pt: f64,
    #[serde(default)]
    page_height_pt: f64,
    #[serde(default)]
    zoom_pct: f64,
    #[serde(default)]
    anchor_left_pt: Option<f64>,
    #[serde(default)]
    anchor_top_pt: Option<f64>,
    #[serde(default)]
    anchor_screen_rect: Option<RawPointRect>,
    #[serde(default)]
    coord_space: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawWordTextPayload {
    #[serde(default)]
    prog_id: String,
    #[serde(default)]
    full_name: String,
    #[serde(default)]
    doc_name: String,
    #[serde(default)]
    selected_text: String,
    #[serde(default)]
    page_number: u32,
    #[serde(default)]
    page_count: u32,
    #[serde(default)]
    page_text: String,
    #[serde(default)]
    inline_shapes_count: usize,
    #[serde(default)]
    shapes_count: usize,
    #[serde(default)]
    paragraph_text: String,
    #[serde(default)]
    range_start: Option<i32>,
    #[serde(default)]
    range_end: Option<i32>,
    #[serde(default)]
    range_screen_rect: Option<RawPointRect>,
    #[serde(default)]
    coord_space: String,
}

fn physical_to_window_logical(hwnd: HWND, x: i32, y: i32, dpi_scale: f64) -> (i32, i32) {
    if !hwnd.0.is_null() {
        let mut pt = POINT { x, y };
        let ok = unsafe { PhysicalToLogicalPointForPerMonitorDPI(Some(hwnd), &mut pt).as_bool() };
        if ok {
            return (pt.x, pt.y);
        }
    }
    let scale = sanitize_dpi_scale(dpi_scale);
    (
        ((x as f64) / scale).round() as i32,
        ((y as f64) / scale).round() as i32,
    )
}

fn scale_screen_rect(rect: ScreenRect, scale: f64) -> ScreenRect {
    let s = sanitize_dpi_scale(scale);
    ScreenRect {
        x: ((rect.x as f64) * s).round() as i32,
        y: ((rect.y as f64) * s).round() as i32,
        w: (((rect.w as f64) * s).round() as i32).max(8),
        h: (((rect.h as f64) * s).round() as i32).max(8),
    }
}

fn window_logical_rect_to_physical(hwnd: HWND, rect: ScreenRect, dpi_scale: f64) -> ScreenRect {
    if !hwnd.0.is_null() {
        let mut tl = POINT {
            x: rect.x,
            y: rect.y,
        };
        let mut br = POINT {
            x: rect.x + rect.w,
            y: rect.y + rect.h,
        };
        let ok1 = unsafe { LogicalToPhysicalPointForPerMonitorDPI(Some(hwnd), &mut tl).as_bool() };
        let ok2 = unsafe { LogicalToPhysicalPointForPerMonitorDPI(Some(hwnd), &mut br).as_bool() };
        if ok1 && ok2 && br.x > tl.x && br.y > tl.y {
            return ScreenRect {
                x: tl.x,
                y: tl.y,
                w: (br.x - tl.x).max(8),
                h: (br.y - tl.y).max(8),
            };
        }
    }
    scale_screen_rect(rect, dpi_scale)
}

fn intersect_rect(a: ScreenRect, b: ScreenRect) -> Option<ScreenRect> {
    let x1 = a.x.max(b.x);
    let y1 = a.y.max(b.y);
    let x2 = (a.x + a.w).min(b.x + b.w);
    let y2 = (a.y + a.h).min(b.y + b.h);
    if x2 > x1 && y2 > y1 {
        Some(ScreenRect {
            x: x1,
            y: y1,
            w: x2 - x1,
            h: y2 - y1,
        })
    } else {
        None
    }
}

fn point_in_rect_tol(pt: (i32, i32), rect: ScreenRect, tol: i32) -> bool {
    pt.0 >= rect.x - tol
        && pt.0 <= rect.x + rect.w + tol
        && pt.1 >= rect.y - tol
        && pt.1 <= rect.y + rect.h + tol
}

fn query_window_rect(hwnd: HWND) -> Option<ScreenRect> {
    if hwnd.0.is_null() {
        return None;
    }
    let mut rc = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rc).is_ok() } && rc.right > rc.left && rc.bottom > rc.top {
        Some(ScreenRect {
            x: rc.left,
            y: rc.top,
            w: rc.right - rc.left,
            h: rc.bottom - rc.top,
        })
    } else {
        None
    }
}

/// Parameters for single Per-Monitor DPI projection of a Word / WPS page paper rectangle.
#[derive(Debug, Clone, Copy)]
pub struct WordPageGeometryInput {
    pub page_width_pt: f64,
    pub page_height_pt: f64,
    pub zoom_pct: f64,
    pub anchor_left_pt: Option<f64>,
    pub anchor_top_pt: Option<f64>,
    pub anchor_screen_xy: Option<(i32, i32)>,
    pub cursor_phys: (i32, i32),
    pub canvas_rect: Option<ScreenRect>,
    pub dpi_scale: f64,
}

/// Computes the exact physical screen rectangle of the current Word / WPS page in Rust
/// (single Per-Monitor DPI conversion — PowerShell emits raw COM coordinates without scaling).
///
/// Returns `(resolved_physical_rect, method_tag)`.
pub fn resolve_word_page_screen_rect(
    root_hwnd: HWND,
    input: WordPageGeometryInput,
    coord_space: &str,
) -> Option<(ScreenRect, &'static str)> {
    let scale = sanitize_dpi_scale(input.dpi_scale);
    let page_w_pt = if input.page_width_pt.is_finite() && input.page_width_pt >= 72.0 {
        input.page_width_pt
    } else {
        595.3 // A4 width in points
    };
    let page_h_pt = if input.page_height_pt.is_finite() && input.page_height_pt >= 72.0 {
        input.page_height_pt
    } else {
        841.9 // A4 height in points
    };
    let zoom = if input.zoom_pct.is_finite() && (10.0..=500.0).contains(&input.zoom_pct) {
        input.zoom_pct / 100.0
    } else {
        1.0
    };

    let pt_to_px_phys = (96.0 / 72.0) * scale * zoom;
    let pt_to_px_logical = (96.0 / 72.0) * zoom;
    let paper_w_phys = (page_w_pt * pt_to_px_phys).round().clamp(60.0, 6000.0) as i32;
    let paper_h_phys = (page_h_pt * pt_to_px_phys).round().clamp(60.0, 8000.0) as i32;
    let paper_w_log = (page_w_pt * pt_to_px_logical).round().clamp(40.0, 6000.0) as i32;
    let paper_h_log = (page_h_pt * pt_to_px_logical).round().clamp(40.0, 8000.0) as i32;

    let mut candidates: Vec<(ScreenRect, &'static str, f64)> = Vec::with_capacity(4);

    if let (Some((gx, gy)), Some(al), Some(at)) = (
        input.anchor_screen_xy,
        input.anchor_left_pt,
        input.anchor_top_pt,
    ) {
        if al.is_finite() && at.is_finite() && al >= -36.0 && at >= -36.0 {
            // Candidate 1: GetPoint returned physical screen pixels (modern MS Word 365 Per-Monitor DPI)
            let phys_rect = ScreenRect {
                x: (gx as f64 - al * pt_to_px_phys).round() as i32,
                y: (gy as f64 - at * pt_to_px_phys).round() as i32,
                w: paper_w_phys,
                h: paper_h_phys,
            };
            let phys_bias = if coord_space == "physical" { -0.25 } else { 0.0 };
            candidates.push((phys_rect, "getpoint_physical", phys_bias));

            // Candidate 2: GetPoint returned 96-DPI logical pixels -> single Per-Monitor DPI mapping in Rust
            if (scale - 1.0).abs() > 0.02 || !root_hwnd.0.is_null() {
                let logical_rect = ScreenRect {
                    x: (gx as f64 - al * pt_to_px_logical).round() as i32,
                    y: (gy as f64 - at * pt_to_px_logical).round() as i32,
                    w: paper_w_log,
                    h: paper_h_log,
                };
                let mapped_hwnd = window_logical_rect_to_physical(root_hwnd, logical_rect, scale);
                let hwnd_bias = if coord_space == "hwnd" { -0.25 } else { 0.02 };
                candidates.push((mapped_hwnd, "getpoint_hwnd_dpi", hwnd_bias));

                if (scale - 1.0).abs() > 0.02 {
                    let mapped_div = scale_screen_rect(logical_rect, scale);
                    let div_bias = if coord_space == "div_dpi" { -0.25 } else { 0.04 };
                    candidates.push((mapped_div, "getpoint_div_dpi", div_bias));
                }
            }
        }
    }

    let mut best: Option<(f64, ScreenRect, &'static str)> = None;
    for (cand, method, bias) in candidates {
        if cand.w < 40 || cand.h < 40 {
            continue;
        }
        let mut score = bias;
        if point_in_rect_tol(input.cursor_phys, cand, 16) {
            score -= 5.0;
        } else {
            let dx = if input.cursor_phys.0 < cand.x {
                (cand.x - input.cursor_phys.0) as f64
            } else if input.cursor_phys.0 > cand.x + cand.w {
                (input.cursor_phys.0 - (cand.x + cand.w)) as f64
            } else {
                0.0
            };
            let dy = if input.cursor_phys.1 < cand.y {
                (cand.y - input.cursor_phys.1) as f64
            } else if input.cursor_phys.1 > cand.y + cand.h {
                (input.cursor_phys.1 - (cand.y + cand.h)) as f64
            } else {
                0.0
            };
            score += 4.0 + (dx + dy) / 200.0;
        }

        if let Some(cv) = input.canvas_rect {
            if let Some(inter) = intersect_rect(cand, cv) {
                let inter_area = (inter.w as f64) * (inter.h as f64);
                let visible_denom =
                    ((cand.w as f64) * (cand.h as f64)).min((cv.w as f64) * (cv.h as f64)).max(1.0);
                let overlap = (inter_area / visible_denom).clamp(0.0, 1.0);
                score += (1.0 - overlap) * 3.0;

                // Single-page print layout centers the sheet horizontally within `_WwG` canvas.
                let cand_cx = cand.x as f64 + cand.w as f64 * 0.5;
                let cv_cx = cv.x as f64 + cv.w as f64 * 0.5;
                score += ((cand_cx - cv_cx).abs() / (cv.w.max(1) as f64)) * 2.0;
            } else {
                score += 20.0;
            }
        }

        if best.is_none_or(|(best_s, _, _)| score < best_s) {
            best = Some((score, cand, method));
        }
    }

    if let Some((_, winner, method)) = best {
        let final_rect = match input.canvas_rect {
            Some(cv) => intersect_rect(winner, cv)
                .filter(|r| r.w >= 40 && r.h >= 40)
                .unwrap_or(winner),
            None => winner,
        };
        return Some((final_rect, method));
    }

    // Fallback when GetPoint is unavailable (e.g. WPS blank margin): synthesize centered paper rect in canvas.
    let cv = input.canvas_rect?;
    if cv.w < 40 || cv.h < 40 {
        return None;
    }
    let w = paper_w_phys.min(cv.w).max(40);
    let h = paper_h_phys.min(cv.h).max(40);
    let x = cv.x + (cv.w - w) / 2;
    let y = if paper_h_phys <= cv.h {
        (input.cursor_phys.1 - h / 2).clamp(cv.y, cv.y + cv.h - h)
    } else {
        cv.y
    };
    Some((ScreenRect { x, y, w, h }, "canvas_centered_fallback"))
}

const WORD_COM_SHARED_HELPERS_PS: &str = r#"
function Invoke-ComRetry([scriptblock]$Action) {
  $delays = @(120, 150, 200)
  for ($attempt = 0; $attempt -le $delays.Count; $attempt++) {
    try {
      return (& $Action)
    } catch {
      $hr = 0
      try { if ($null -ne $_.Exception) { $hr = [int]$_.Exception.HResult } } catch {}
      $msg = if ($null -ne $_.Exception) { [string]$_.Exception.Message } else { [string]$_ }
      $isRejected = ($hr -eq -2147418111) -or ($hr -eq -2147417846) -or ($msg -match '0x80010001|0x8001010A|RPC_E_CALL_REJECTED|rejected by callee')
      if (-not $isRejected -or $attempt -ge $delays.Count) {
        throw
      }
      Start-Sleep -Milliseconds $delays[$attempt]
    }
  }
}

function Get-WordAppCached([string[]]$ProgIds, [string]$CacheKey) {
  if ($null -ne $global:ATP_COM_CACHE -and -not [string]::IsNullOrWhiteSpace($CacheKey) -and $global:ATP_COM_CACHE.ContainsKey($CacheKey)) {
    $entry = $global:ATP_COM_CACHE[$CacheKey]
    if ($null -ne $entry -and $null -ne $entry.app) {
      try {
        $null = Invoke-ComRetry { $entry.app.Documents.Count }
        return $entry
      } catch {
        $global:ATP_COM_CACHE.Remove($CacheKey)
      }
    }
  }
  foreach ($prog in $ProgIds) {
    try {
      $cand = [Runtime.InteropServices.Marshal]::GetActiveObject($prog)
      if ($null -ne $cand) {
        $res = @{ app = $cand; progId = $prog }
        if ($null -ne $global:ATP_COM_CACHE -and -not [string]::IsNullOrWhiteSpace($CacheKey)) {
          $global:ATP_COM_CACHE[$CacheKey] = $res
        }
        return $res
      }
    } catch {}
  }
  return $null
}

function Try-WordRangeFromPointWithSpace($win, [int]$hx, [int]$hy, [int]$px, [int]$py, [int]$lx, [int]$ly) {
  $order = @(@($hx, $hy, 'hwnd'), @($px, $py, 'physical'), @($lx, $ly, 'div_dpi'))
  $seen = @{}
  foreach ($item in $order) {
    $cx = [int]$item[0]; $cy = [int]$item[1]; $sp = [string]$item[2]
    $key = "$cx,$cy"
    if ($seen.ContainsKey($key)) { continue }
    $seen[$key] = $true
    try {
      $obj = Invoke-ComRetry { $win.RangeFromPoint($cx, $cy) }
      if ($null -ne $obj) {
        return @{ obj = $obj; x = $cx; y = $cy; space = $sp }
      }
    } catch {}
  }
  return $null
}

function Try-WordGetPoint($win, $obj) {
  if ($null -eq $win -or $null -eq $obj) { return $null }
  try {
    $rx = [ref]([int]0); $ry = [ref]([int]0); $rw = [ref]([int]0); $rh = [ref]([int]0)
    Invoke-ComRetry { $win.GetPoint($rx, $ry, $rw, $rh, $obj) }
    $gx = [int]$rx.Value; $gy = [int]$ry.Value; $gw = [int]$rw.Value; $gh = [int]$rh.Value
    if ($gx -ne 0 -or $gy -ne 0 -or $gw -ne 0 -or $gh -ne 0) {
      return @{ x = $gx; y = $gy; w = $gw; h = $gh }
    }
  } catch {}
  return $null
}

function Resolve-WordAnchorRange($hitObj) {
  if ($null -eq $hitObj) { return $null }
  try {
    $null = $hitObj.Start
    $null = $hitObj.End
    return $hitObj
  } catch {}
  try {
    if ($null -ne $hitObj.Anchor) { return $hitObj.Anchor }
  } catch {}
  return $null
}

function Get-WordPageStatsReadOnly($doc, $pane, [int]$pageIdx, [int]$pageCount) {
  $pageText = ''
  $inlineCnt = 0
  $shapeCnt = 0
  $pageRng = $null
  try {
    $startRng = Invoke-ComRetry { $doc.Range(0, 0).GoTo(1, 1, $pageIdx) }
    if ($null -ne $startRng) {
      $sPos = [int]$startRng.Start
      $ePos = [int]$doc.Content.End
      if ($pageCount -gt 0 -and $pageIdx -lt $pageCount) {
        try {
          $nextRng = Invoke-ComRetry { $doc.Range(0, 0).GoTo(1, 1, ($pageIdx + 1)) }
          if ($null -ne $nextRng -and [int]$nextRng.Start -ge $sPos) {
            $ePos = [int]$nextRng.Start
          }
        } catch {}
      }
      $pageRng = Invoke-ComRetry { $doc.Range($sPos, $ePos) }
    }
  } catch {}

  if ($null -ne $pageRng) {
    try { $pageText = [string](Invoke-ComRetry { $pageRng.Text }) } catch {}
    try { $inlineCnt = [int](Invoke-ComRetry { $pageRng.InlineShapes.Count }) } catch {}
    try { $shapeCnt = [int](Invoke-ComRetry { $pageRng.ShapeRange.Count }) } catch {}
  }

  # Also inspect Panes(1).Pages(page_idx).Rectangles as read-only backup when GoTo range is empty
  if ([string]::IsNullOrEmpty($pageText) -and $null -ne $pane -and $pageIdx -gt 0) {
    try {
      $pg = Invoke-ComRetry { $pane.Pages.Item($pageIdx) }
      if ($null -ne $pg -and $null -ne $pg.Rectangles) {
        $sb = New-Object System.Text.StringBuilder
        $rcCnt = [Math]::Min([int]$pg.Rectangles.Count, 80)
        for ($ri = 1; $ri -le $rcCnt; $ri++) {
          try {
            $rectItem = $pg.Rectangles.Item($ri)
            $rt = 0; try { $rt = [int]$rectItem.RectangleType } catch {}
            if ($rt -eq 1) {
              $shapeCnt++
            } else {
              $rr = $rectItem.Range
              if ($null -ne $rr) {
                $t = [string]$rr.Text
                if (-not [string]::IsNullOrEmpty($t)) { [void]$sb.Append($t) }
              }
            }
          } catch {}
        }
        $pageText = $sb.ToString()
      }
    } catch {}
  }

  # Count floating Doc.Shapes anchored on this page if ShapeRange returned 0
  if ($shapeCnt -eq 0 -and $pageIdx -gt 0) {
    try {
      $totalShapes = [int](Invoke-ComRetry { $doc.Shapes.Count })
      $limit = [Math]::Min($totalShapes, 200)
      for ($si = 1; $si -le $limit; $si++) {
        try {
          $sh = $doc.Shapes.Item($si)
          if ($null -ne $sh -and $null -ne $sh.Anchor) {
            $spg = [int]$sh.Anchor.Information(3)
            if ($spg -eq $pageIdx) { $shapeCnt++ }
          }
        } catch {}
      }
    } catch {}
  }

  return @{
    pageRange = $pageRng
    pageText = $pageText
    inlineShapesCount = $inlineCnt
    shapesCount = $shapeCnt
  }
}
"#;

const WORD_PAGE_PROBE_BODY_PS: &str = r#"
$entry = Get-WordAppCached $__atp_progs $__atp_cache_key
if ($null -eq $entry) { return }
$app = $entry.app
$usedProgId = [string]$entry.progId

$doc = $null
$win = $null
try { $doc = Invoke-ComRetry { $app.ActiveDocument } } catch {}
try { $win = Invoke-ComRetry { $app.ActiveWindow } } catch {}
if ($null -eq $doc -or $null -eq $win) { return }

$pane = $null
try { $pane = Invoke-ComRetry { $doc.ActiveWindow.Panes.Item(1) } } catch {}
if ($null -eq $pane) {
  try { $pane = Invoke-ComRetry { $win.Panes.Item(1) } } catch {}
}

$pageCount = 0
try { if ($null -ne $pane) { $pageCount = [int](Invoke-ComRetry { $pane.Pages.Count }) } } catch {}
if ($pageCount -le 0) {
  try { $pageCount = [int](Invoke-ComRetry { $doc.ComputeStatistics(2) }) } catch {}
}

$hit = Try-WordRangeFromPointWithSpace $win $__atp_hx $__atp_hy $__atp_px $__atp_py $__atp_lx $__atp_ly
$coordSpace = if ($null -ne $hit) { [string]$hit.space } else { '' }
$anchorRng = if ($null -ne $hit) { Resolve-WordAnchorRange $hit.obj } else { $null }

$pageIdx = 0
if ($null -ne $anchorRng) {
  try { $pageIdx = [int](Invoke-ComRetry { $anchorRng.Information(3) }) } catch {}
}
if ($pageIdx -le 0) {
  try { $pageIdx = [int](Invoke-ComRetry { $app.Selection.Information(3) }) } catch {}
}
if ($pageIdx -le 0 -and $pageCount -gt 0) { $pageIdx = 1 }

# If RangeFromPoint missed (e.g. blank page margin), locate the page closest to cursor vertically via Panes(1).Pages
if ($null -eq $anchorRng -and $pageIdx -gt 0) {
  $bestPage = $pageIdx
  $bestRng = $null
  $bestDist = [double]::MaxValue
  $lo = [Math]::Max(1, $pageIdx - 2)
  $hi = if ($pageCount -gt 0) { [Math]::Min($pageCount, $pageIdx + 3) } else { $pageIdx }
  for ($p = $lo; $p -le $hi; $p++) {
    try {
      $candRng = Invoke-ComRetry { $doc.Range(0, 0).GoTo(1, 1, $p) }
      $ptRc = Try-WordGetPoint $win $candRng
      if ($null -ne $ptRc) {
        $dPhys = [Math]::Abs([double]$ptRc.y - [double]$__atp_py)
        $dHwnd = [Math]::Abs([double]$ptRc.y - [double]$__atp_hy)
        $d = [Math]::Min($dPhys, $dHwnd)
        if ($d -lt $bestDist) {
          $bestDist = $d
          $bestPage = $p
          $bestRng = $candRng
        }
      }
    } catch {}
  }
  $pageIdx = $bestPage
  if ($null -ne $bestRng) {
    $anchorRng = $bestRng
  } else {
    try { $anchorRng = Invoke-ComRetry { $doc.Range(0, 0).GoTo(1, 1, $pageIdx) } } catch {}
  }
}

$pageW = 0.0
$pageH = 0.0
if ($null -ne $pane -and $pageIdx -gt 0) {
  try {
    $pgObj = Invoke-ComRetry { $pane.Pages.Item($pageIdx) }
    if ($null -ne $pgObj) {
      $pageW = [double]$pgObj.Width
      $pageH = [double]$pgObj.Height
    }
  } catch {}
}
if (($pageW -lt 72.0 -or $pageH -lt 72.0) -and $null -ne $anchorRng) {
  try {
    $ps = $anchorRng.PageSetup
    if ($null -ne $ps) {
      $pageW = [double]$ps.PageWidth
      $pageH = [double]$ps.PageHeight
    }
  } catch {}
}
if ($pageW -lt 72.0 -or $pageH -lt 72.0) {
  try {
    $pageW = [double]$doc.PageSetup.PageWidth
    $pageH = [double]$doc.PageSetup.PageHeight
  } catch {}
}

$zoomPct = 100.0
try {
  $zv = [double](Invoke-ComRetry { $win.View.Zoom.Percentage })
  if ($zv -ge 10 -and $zv -le 500) { $zoomPct = $zv }
} catch {}

$anchorScreenRect = $null
$anchorLeftPt = $null
$anchorTopPt = $null
if ($null -ne $anchorRng) {
  $anchorScreenRect = Try-WordGetPoint $win $anchorRng
  try { $anchorLeftPt = [double](Invoke-ComRetry { $anchorRng.Information(5) }) } catch {}
  try { $anchorTopPt = [double](Invoke-ComRetry { $anchorRng.Information(6) }) } catch {}
}

$stats = Get-WordPageStatsReadOnly $doc $pane $pageIdx $pageCount
$pageText = [string]$stats.pageText
if ($pageText.Length -gt 2000) { $pageText = $pageText.Substring(0, 2000) }

$fullName = ''; try { $fullName = [string]$doc.FullName } catch {}
$docName = ''; try { $docName = [string]$doc.Name } catch {}

@{
  progId = $usedProgId
  fullName = $fullName
  docName = $docName
  pageNumber = [int]$pageIdx
  pageCount = [int]$pageCount
  pageText = $pageText
  inlineShapesCount = [int]$stats.inlineShapesCount
  shapesCount = [int]$stats.shapesCount
  pageWidthPt = [Math]::Round($pageW, 2)
  pageHeightPt = [Math]::Round($pageH, 2)
  zoomPct = [Math]::Round($zoomPct, 2)
  anchorLeftPt = $anchorLeftPt
  anchorTopPt = $anchorTopPt
  anchorScreenRect = $anchorScreenRect
  coordSpace = $coordSpace
} | ConvertTo-Json -Compress -Depth 6
"#;

const WORD_TEXT_READONLY_BODY_PS: &str = r#"
$entry = Get-WordAppCached $__atp_progs $__atp_cache_key
if ($null -eq $entry) { return }
$app = $entry.app
$usedProgId = [string]$entry.progId

$doc = $null
$win = $null
try { $doc = Invoke-ComRetry { $app.ActiveDocument } } catch {}
try { $win = Invoke-ComRetry { $app.ActiveWindow } } catch {}
if ($null -eq $doc -or $null -eq $win) { return }

$pane = $null
try { $pane = Invoke-ComRetry { $doc.ActiveWindow.Panes.Item(1) } } catch {}
$pageCount = 0
try { if ($null -ne $pane) { $pageCount = [int](Invoke-ComRetry { $pane.Pages.Count }) } } catch {}
if ($pageCount -le 0) {
  try { $pageCount = [int](Invoke-ComRetry { $doc.ComputeStatistics(2) }) } catch {}
}

$h1 = Try-WordRangeFromPointWithSpace $win $__atp_hx1 $__atp_hy1 $__atp_px1 $__atp_py1 $__atp_lx1 $__atp_ly1
$h2 = Try-WordRangeFromPointWithSpace $win $__atp_hx2 $__atp_hy2 $__atp_px2 $__atp_py2 $__atp_lx2 $__atp_ly2
$r1 = if ($null -ne $h1) { Resolve-WordAnchorRange $h1.obj } else { $null }
$r2 = if ($null -ne $h2) { Resolve-WordAnchorRange $h2.obj } else { $null }
$coordSpace = if ($null -ne $h1) { [string]$h1.space } elseif ($null -ne $h2) { [string]$h2.space } else { '' }

$selText = ''
$paraText = ''
$pageIdx = 0
$rangeStart = $null
$rangeEnd = $null
$rangeRect = $null

if ($null -ne $r1 -and $null -ne $r2) {
  try {
    $s1 = [int]$r1.Start; $e1 = [int]$r1.End
    $s2 = [int]$r2.Start; $e2 = [int]$r2.End
    $s = [Math]::Min($s1, $s2)
    $e = [Math]::Max($e1, $e2)
    if ($e -gt $s) {
      $rng = Invoke-ComRetry { $doc.Range($s, $e) }
      $rangeStart = $s
      $rangeEnd = $e
      $selText = [string](Invoke-ComRetry { $rng.Text })
      try { $pageIdx = [int](Invoke-ComRetry { $rng.Information(3) }) } catch {}
      try { $paraText = [string](Invoke-ComRetry { $rng.Paragraphs.First.Range.Text }) } catch {}
      $rangeRect = Try-WordGetPoint $win $rng
    } else {
      try { $pageIdx = [int](Invoke-ComRetry { $r1.Information(3) }) } catch {}
    }
  } catch {}
} elseif ($null -ne $r1) {
  try { $pageIdx = [int](Invoke-ComRetry { $r1.Information(3) }) } catch {}
}

if ([string]::IsNullOrWhiteSpace($selText)) {
  try {
    $curSel = [string](Invoke-ComRetry { $app.Selection.Text })
    if (-not [string]::IsNullOrWhiteSpace($curSel)) {
      $selText = $curSel
      try { $rangeStart = [int]$app.Selection.Start; $rangeEnd = [int]$app.Selection.End } catch {}
      if ($pageIdx -le 0) {
        try { $pageIdx = [int]$app.Selection.Information(3) } catch {}
      }
    }
  } catch {}
}
if ($pageIdx -le 0) {
  try { $pageIdx = [int](Invoke-ComRetry { $app.Selection.Information(3) }) } catch {}
}

$stats = Get-WordPageStatsReadOnly $doc $pane $pageIdx $pageCount
$pageText = [string]$stats.pageText
if ($pageText.Length -gt 2000) { $pageText = $pageText.Substring(0, 2000) }

$selText = ($selText -replace "`r", "`n").Trim()
if ($selText.Length -gt 3000) { $selText = $selText.Substring(0, 3000) }
$paraText = ($paraText -replace "`r", "`n").Trim()
if ($paraText.Length -gt 400) { $paraText = $paraText.Substring(0, 400) }

$fullName = ''; try { $fullName = [string]$doc.FullName } catch {}
$docName = ''; try { $docName = [string]$doc.Name } catch {}

@{
  progId = $usedProgId
  fullName = $fullName
  docName = $docName
  selectedText = $selText
  pageNumber = [int]$pageIdx
  pageCount = [int]$pageCount
  pageText = $pageText
  inlineShapesCount = [int]$stats.inlineShapesCount
  shapesCount = [int]$stats.shapesCount
  paragraphText = $paraText
  rangeStart = $rangeStart
  rangeEnd = $rangeEnd
  rangeScreenRect = $rangeRect
  coordSpace = $coordSpace
} | ConvertTo-Json -Compress -Depth 6
"#;

fn format_ps_string_array(items: &[&str]) -> String {
    let inner: Vec<String> = items
        .iter()
        .map(|s| format!("'{}'", s.replace('\'', "''")))
        .collect();
    format!("@({})", inner.join(", "))
}

/// Builds the strictly read-only Word / WPS Writer single-page probe script.
pub fn build_word_page_probe_script(
    exe_name: &str,
    pt_hwnd: (i32, i32),
    pt_phys: (i32, i32),
    pt_div: (i32, i32),
    cache_key: &str,
) -> String {
    let progs_ps = format_ps_string_array(word_com_prog_ids_for_exe(exe_name));
    let safe_key = cache_key.replace('\'', "''");
    format!(
        "& {{\n$__atp_progs = {progs_ps}\n$__atp_cache_key = '{safe_key}'\n$__atp_hx = {}; $__atp_hy = {}\n$__atp_px = {}; $__atp_py = {}\n$__atp_lx = {}; $__atp_ly = {}\n{WORD_COM_SHARED_HELPERS_PS}\n{WORD_PAGE_PROBE_BODY_PS}\n}}",
        pt_hwnd.0, pt_hwnd.1, pt_phys.0, pt_phys.1, pt_div.0, pt_div.1
    )
}

/// Builds the strictly read-only Word / WPS Writer text drag pick script (zero selection mutation).
#[allow(clippy::too_many_arguments)]
pub fn build_word_text_readonly_script(
    exe_name: &str,
    hx1: i32,
    hy1: i32,
    px1: i32,
    py1: i32,
    lx1: i32,
    ly1: i32,
    hx2: i32,
    hy2: i32,
    px2: i32,
    py2: i32,
    lx2: i32,
    ly2: i32,
    cache_key: &str,
) -> String {
    let progs_ps = format_ps_string_array(word_com_prog_ids_for_exe(exe_name));
    let safe_key = cache_key.replace('\'', "''");
    format!(
        "& {{\n$__atp_progs = {progs_ps}\n$__atp_cache_key = '{safe_key}'\n$__atp_hx1 = {hx1}; $__atp_hy1 = {hy1}; $__atp_px1 = {px1}; $__atp_py1 = {py1}; $__atp_lx1 = {lx1}; $__atp_ly1 = {ly1}\n$__atp_hx2 = {hx2}; $__atp_hy2 = {hy2}; $__atp_px2 = {px2}; $__atp_py2 = {py2}; $__atp_lx2 = {lx2}; $__atp_ly2 = {ly2}\n{WORD_COM_SHARED_HELPERS_PS}\n{WORD_TEXT_READONLY_BODY_PS}\n}}"
    )
}

/// Parses raw JSON returned by the Word / WPS page probe script and projects page geometry once in Rust.
pub fn parse_word_page_probe_json(
    raw_json: &str,
    root_hwnd: HWND,
    exe_name: &str,
    cursor_phys: (i32, i32),
    canvas_rect: Option<ScreenRect>,
    dpi_scale: f64,
) -> Option<WordPageProbeResult> {
    let trimmed = raw_json.trim();
    if trimmed.is_empty() {
        return None;
    }
    let raw: RawWordPagePayload = serde_json::from_str(trimmed).ok()?;
    if raw.page_number == 0 && raw.doc_name.is_empty() && raw.full_name.is_empty() {
        return None;
    }

    let is_blank = is_word_page_blank(&raw.page_text, raw.inline_shapes_count, raw.shapes_count);
    let page_text_len = stripped_word_page_visible_len(&raw.page_text);
    let eff_exe = if !exe_name.trim().is_empty() {
        exe_name
    } else if raw.prog_id.to_ascii_lowercase().contains("kwps") {
        "wps.exe"
    } else {
        "winword.exe"
    };
    let display_name = format_word_page_display_name(eff_exe, raw.page_number, is_blank);

    let anchor_screen_xy = raw.anchor_screen_rect.map(|r| (r.x, r.y));
    let (page_rect, rect_method) = resolve_word_page_screen_rect(
        root_hwnd,
        WordPageGeometryInput {
            page_width_pt: raw.page_width_pt,
            page_height_pt: raw.page_height_pt,
            zoom_pct: raw.zoom_pct,
            anchor_left_pt: raw.anchor_left_pt,
            anchor_top_pt: raw.anchor_top_pt,
            anchor_screen_xy,
            cursor_phys,
            canvas_rect,
            dpi_scale,
        },
        &raw.coord_space,
    )?;

    let clean_text = raw.page_text.replace('\r', "\n").trim().to_string();
    Some(WordPageProbeResult {
        prog_id: raw.prog_id,
        full_name: raw.full_name,
        doc_name: raw.doc_name,
        page_number: raw.page_number,
        page_count: raw.page_count,
        is_blank_page: is_blank,
        page_text: clean_text,
        page_text_len,
        inline_shapes_count: raw.inline_shapes_count,
        shapes_count: raw.shapes_count,
        page_width_pt: raw.page_width_pt,
        page_height_pt: raw.page_height_pt,
        zoom_pct: raw.zoom_pct,
        page_rect,
        display_name,
        geometry: CapturedGeometry::Rect { rect: page_rect },
        rect_method: rect_method.to_string(),
    })
}

/// Parses raw JSON returned by the read-only Word / WPS text drag pick script.
pub fn parse_word_text_readonly_json(
    raw_json: &str,
    root_hwnd: HWND,
    exe_name: &str,
    dpi_scale: f64,
) -> Option<WordTextPickOutcome> {
    let trimmed = raw_json.trim();
    if trimmed.is_empty() {
        return None;
    }
    let raw: RawWordTextPayload = serde_json::from_str(trimmed).ok()?;
    let is_blank = is_word_page_blank(&raw.page_text, raw.inline_shapes_count, raw.shapes_count);
    let eff_exe = if !exe_name.trim().is_empty() {
        exe_name
    } else if raw.prog_id.to_ascii_lowercase().contains("kwps") {
        "wps.exe"
    } else {
        "winword.exe"
    };
    let display_name = format_word_page_display_name(eff_exe, raw.page_number, is_blank);

    let screen_rect = raw.range_screen_rect.and_then(|r| {
        if r.w < 4 || r.h < 4 {
            return None;
        }
        let sr = ScreenRect {
            x: r.x,
            y: r.y,
            w: r.w,
            h: r.h,
        };
        let phys = match raw.coord_space.as_str() {
            "hwnd" => window_logical_rect_to_physical(root_hwnd, sr, dpi_scale),
            "div_dpi" => scale_screen_rect(sr, dpi_scale),
            _ => sr,
        };
        Some(phys)
    });

    Some(WordTextPickOutcome {
        prog_id: raw.prog_id,
        full_name: raw.full_name,
        doc_name: raw.doc_name,
        selected_text: raw.selected_text,
        page_number: raw.page_number,
        page_count: raw.page_count,
        is_blank_page: is_blank,
        paragraph_text: raw.paragraph_text,
        range_start: raw.range_start,
        range_end: raw.range_end,
        screen_rect,
        display_name,
        geometry: screen_rect.map(|rect| CapturedGeometry::Rect { rect }),
    })
}

/// Synchronous exact probe of the Word / WPS Writer page under physical screen point `(x, y)`
/// via the persistent medium-integrity `OfficeSta` broker channel.
#[allow(clippy::too_many_arguments)]
pub fn probe_word_page_at(
    broker: &BrokerClient,
    root_hwnd: HWND,
    target_pid: Option<u32>,
    exe_name: &str,
    x: i32,
    y: i32,
    canvas_rect: Option<ScreenRect>,
    dpi_scale: f64,
) -> Option<WordPageProbeResult> {
    let scale = sanitize_dpi_scale(dpi_scale);
    let (hx, hy) = physical_to_window_logical(root_hwnd, x, y, scale);
    let lx = ((x as f64) / scale).round() as i32;
    let ly = ((y as f64) / scale).round() as i32;
    let prog_id = word_com_prog_ids_for_exe(exe_name)[0].to_string();
    let cache_key = word_com_cache_key(exe_name, target_pid);
    let script = build_word_page_probe_script(exe_name, (hx, hy), (x, y), (lx, ly), &cache_key);

    let resp = broker.call_office_com(ComScriptReq {
        prog_id,
        target_pid,
        script,
        timeout_ms: WORD_PAGE_PROBE_TIMEOUT_MS,
        cache_key: Some(cache_key),
    });
    if !resp.ok || resp.text.trim().is_empty() {
        if let Some(err) = resp.error {
            log::debug!("word_com::probe_word_page_at failed: {err}");
        }
        return None;
    }

    let eff_canvas = canvas_rect.or_else(|| query_window_rect(root_hwnd));
    parse_word_page_probe_json(&resp.text, root_hwnd, exe_name, (x, y), eff_canvas, scale)
}

/// Strictly read-only Word / WPS Writer text drag selection between physical points `(x1, y1)` and `(x2, y2)`.
/// Never invokes selection-mutating COM calls and preserves user cursor / selection / clean document state.
#[allow(clippy::too_many_arguments)]
pub fn pick_word_text_readonly_com(
    broker: &BrokerClient,
    root_hwnd: HWND,
    target_pid: Option<u32>,
    exe_name: &str,
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
    dpi_scale: f64,
) -> Option<WordTextPickOutcome> {
    let scale = sanitize_dpi_scale(dpi_scale);
    let (hx1, hy1) = physical_to_window_logical(root_hwnd, x1, y1, scale);
    let (hx2, hy2) = physical_to_window_logical(root_hwnd, x2, y2, scale);
    let lx1 = ((x1 as f64) / scale).round() as i32;
    let ly1 = ((y1 as f64) / scale).round() as i32;
    let lx2 = ((x2 as f64) / scale).round() as i32;
    let ly2 = ((y2 as f64) / scale).round() as i32;

    let prog_id = word_com_prog_ids_for_exe(exe_name)[0].to_string();
    let cache_key = word_com_cache_key(exe_name, target_pid);
    let script = build_word_text_readonly_script(
        exe_name, hx1, hy1, x1, y1, lx1, ly1, hx2, hy2, x2, y2, lx2, ly2, &cache_key,
    );

    let resp = broker.call_office_com(ComScriptReq {
        prog_id,
        target_pid,
        script,
        timeout_ms: WORD_TEXT_PICK_TIMEOUT_MS,
        cache_key: Some(cache_key),
    });
    if !resp.ok || resp.text.trim().is_empty() {
        return None;
    }
    parse_word_text_readonly_json(&resp.text, root_hwnd, exe_name, scale)
}

/// Converts a `WordPageProbeResult` into a standard `AdapterOutput` with refined `display_name`
/// (`Word·第N页` / `Word·第N页(空白页)`), `CapturedGeometry::Rect`, and live-edit guidance.
pub fn page_probe_to_adapter_output(
    probe: &WordPageProbeResult,
    exe_name: &str,
) -> AdapterOutput {
    let mut out = AdapterOutput::new("word_com");
    out.display_name = Some(probe.display_name.clone());
    out.geometry = Some(probe.geometry.clone());

    if !probe.full_name.is_empty() {
        out.lines
            .push(format!("office_document_path: {}", probe.full_name));
        if Path::new(&probe.full_name).exists() {
            out.paths.push(probe.full_name.clone());
        }
        out.badge = Path::new(&probe.full_name)
            .file_name()
            .map(|s| s.to_string_lossy().to_string());
    } else if !probe.doc_name.is_empty() {
        out.badge = Some(probe.doc_name.clone());
    }

    if !probe.prog_id.is_empty() {
        out.lines.push(format!("office_prog_id: {}", probe.prog_id));
    }
    if probe.page_number > 0 {
        if probe.page_count > 0 {
            out.lines.push(format!(
                "word_page: {} / {}",
                probe.page_number, probe.page_count
            ));
        } else {
            out.lines.push(format!("word_page: {}", probe.page_number));
        }
    }
    out.lines
        .push(format!("word_is_blank_page: {}", probe.is_blank_page));
    out.lines.push(format!(
        "word_page_objects: inline_shapes={} shapes={}",
        probe.inline_shapes_count, probe.shapes_count
    ));
    if probe.is_blank_page {
        out.lines.push(
            "word_page_summary: 当前页为空白页（剔除分页符与空白符后无文字，且无嵌入式或浮动图形）"
                .to_string(),
        );
    } else if !probe.page_text.is_empty() {
        let preview: String = probe.page_text.chars().take(600).collect();
        out.lines.push(format!("word_page_text:\n{preview}"));
    }

    let doc_id = if !probe.full_name.is_empty() {
        probe.full_name.as_str()
    } else {
        probe.doc_name.as_str()
    };
    let locator = if probe.page_number > 0 {
        format!("{doc_id} | page={}", probe.page_number)
    } else {
        doc_id.to_string()
    };
    out.lines.extend(format_live_edit_guidance(
        "word",
        is_wps_writer_exe(exe_name),
        &locator,
    ));
    out
}

/// Standard deep adapter entry point for Word / WPS Writer (usable by `office::run`, red doodle, etc.).
pub fn run_word_adapter(ctx: &AdapterContext) -> Option<AdapterOutput> {
    let root_hwnd = HWND(ctx.hwnd as *mut std::ffi::c_void);
    let (px, py) = ctx.tap_point.or_else(|| {
        ctx.selection_bbox
            .map(|r| (r.x + r.w / 2, r.y + r.h / 2))
    }).or_else(|| {
        query_window_rect(root_hwnd).map(|r| (r.x + r.w / 2, r.y + r.h / 2))
    })?;

    let dpi_scale = if !root_hwnd.0.is_null() {
        dpi_scale_for_hwnd(root_hwnd)
    } else {
        dpi_scale_for_point(px, py)
    };
    let pid = (ctx.proc_meta.pid != 0).then_some(ctx.proc_meta.pid);
    let probe = probe_word_page_at(
        &ctx.broker,
        root_hwnd,
        pid,
        &ctx.proc_meta.exe_name,
        px,
        py,
        None,
        dpi_scale,
    )?;
    Some(page_probe_to_adapter_output(&probe, &ctx.proc_meta.exe_name))
}

#[derive(Debug, Clone)]
struct WordHoverCacheEntry {
    hwnd_raw: isize,
    win_rect: (i32, i32, i32, i32),
    dpi_milli: i32,
    probe: WordPageProbeResult,
    fetched_at: Instant,
}

fn word_hover_cache() -> &'static Mutex<Option<WordHoverCacheEntry>> {
    static CACHE: OnceLock<Mutex<Option<WordHoverCacheEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

fn word_hover_fail_at() -> &'static Mutex<Option<Instant>> {
    static FAIL: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();
    FAIL.get_or_init(|| Mutex::new(None))
}

static WORD_HOVER_INFLIGHT: AtomicBool = AtomicBool::new(false);

/// Invalidates all cached Word / WPS page hover snapshots (e.g. on scroll or pick commit).
pub fn invalidate_word_hover_cache() {
    if let Ok(mut guard) = word_hover_cache().lock() {
        *guard = None;
    }
}

/// Invalidates the cached Word / WPS page hover snapshot if it belongs to `hwnd_raw`.
pub fn invalidate_word_hover_cache_for_hwnd(hwnd_raw: isize) {
    if let Ok(mut guard) = word_hover_cache().lock() {
        if guard.as_ref().is_some_and(|e| e.hwnd_raw == hwnd_raw) {
            *guard = None;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_word_hover_refresh(
    broker: Arc<BrokerClient>,
    hwnd_raw: isize,
    target_pid: Option<u32>,
    exe_name: String,
    win_rect: ScreenRect,
    canvas_rect: Option<ScreenRect>,
    dpi_scale: f64,
    x: i32,
    y: i32,
) {
    if let Ok(guard) = word_hover_fail_at().lock() {
        if let Some(fail_at) = *guard {
            if fail_at.elapsed() < Duration::from_millis(WORD_HOVER_FAIL_COOLDOWN_MS) {
                return;
            }
        }
    }
    if WORD_HOVER_INFLIGHT
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }

    let win_tuple = (win_rect.x, win_rect.y, win_rect.w, win_rect.h);
    let dpi_milli = (sanitize_dpi_scale(dpi_scale) * 1000.0).round() as i32;
    let _ = std::thread::Builder::new()
        .name("atp-word-hover".to_string())
        .spawn(move || {
            struct ResetFlag;
            impl Drop for ResetFlag {
                fn drop(&mut self) {
                    WORD_HOVER_INFLIGHT.store(false, Ordering::Release);
                }
            }
            let _reset = ResetFlag;

            let root_hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
            if let Some(probe) = probe_word_page_at(
                &broker,
                root_hwnd,
                target_pid,
                &exe_name,
                x,
                y,
                canvas_rect,
                dpi_scale,
            ) {
                if let Ok(mut guard) = word_hover_cache().lock() {
                    *guard = Some(WordHoverCacheEntry {
                        hwnd_raw,
                        win_rect: win_tuple,
                        dpi_milli,
                        probe,
                        fetched_at: Instant::now(),
                    });
                }
                if let Ok(mut guard) = word_hover_fail_at().lock() {
                    *guard = None;
                }
            } else if let Ok(mut guard) = word_hover_fail_at().lock() {
                *guard = Some(Instant::now());
            }
        });
}

/// Non-blocking 18Hz hover lookup for Word / WPS Writer document canvas.
///
/// Designed for `m4-wire` to replace the old `HoverTargetKind::None` block in `pick/mod.rs`:
/// when `WordHoverLookup::Page(page)` is returned, `pick/mod.rs` emits
/// `HoverTargetKind::Background` with `rect: Some(page.page_rect)`,
/// `geometry: Some(page.geometry)`, `label: page.display_name`, and `dwell_allowed: true`,
/// allowing the 1-second dwell ring to lock the single page (including blank pages!).
#[allow(clippy::too_many_arguments)]
pub fn lookup_or_refresh_word_page_hover(
    broker: &Arc<BrokerClient>,
    root_hwnd: HWND,
    target_pid: Option<u32>,
    exe_name: &str,
    win_rect: ScreenRect,
    canvas_rect: Option<ScreenRect>,
    dpi_scale: f64,
    x: i32,
    y: i32,
) -> WordHoverLookup {
    let hwnd_raw = root_hwnd.0 as isize;
    let win_tuple = (win_rect.x, win_rect.y, win_rect.w, win_rect.h);
    let dpi_milli = (sanitize_dpi_scale(dpi_scale) * 1000.0).round() as i32;

    let cached = if let Ok(guard) = word_hover_cache().lock() {
        guard.as_ref().and_then(|entry| {
            if entry.hwnd_raw != hwnd_raw
                || entry.win_rect != win_tuple
                || entry.dpi_milli != dpi_milli
            {
                return None;
            }
            let age = entry.fetched_at.elapsed();
            if age > Duration::from_millis(WORD_HOVER_STALE_SERVE_MS) {
                return None;
            }
            if !point_in_rect_tol((x, y), entry.probe.page_rect, 8) {
                return None;
            }
            let needs_refresh = age > Duration::from_millis(WORD_HOVER_FRESH_MS);
            Some((entry.probe.clone(), needs_refresh))
        })
    } else {
        None
    };

    match cached {
        Some((probe, needs_refresh)) => {
            if needs_refresh {
                spawn_word_hover_refresh(
                    Arc::clone(broker),
                    hwnd_raw,
                    target_pid,
                    exe_name.to_string(),
                    win_rect,
                    canvas_rect,
                    dpi_scale,
                    x,
                    y,
                );
            }
            WordHoverLookup::Page(Box::new(probe))
        }
        None => {
            spawn_word_hover_refresh(
                Arc::clone(broker),
                hwnd_raw,
                target_pid,
                exe_name.to_string(),
                win_rect,
                canvas_rect,
                dpi_scale,
                x,
                y,
            );
            WordHoverLookup::Loading
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_blank_page_detection_handles_whitespace_pagebreak_text_and_shapes() {
        // Pure empty / whitespace / form-feed (\x0c) / CR+LF / NBSP / ideographic space -> blank
        assert!(is_word_page_blank("", 0, 0));
        assert!(is_word_page_blank("   \r\n\t  ", 0, 0));
        assert!(is_word_page_blank("\x0c\r\n", 0, 0));
        assert!(is_word_page_blank("\x0c\x0b \u{00a0}\u{3000}\u{feff}\u{200b}\r\n", 0, 0));

        // Any visible text -> NOT blank
        assert!(!is_word_page_blank("第四章 结语", 0, 0));
        assert!(!is_word_page_blank("\x0c\r\n  A  \r\n", 0, 0));
        assert!(!is_word_page_blank("。", 0, 0));

        // Empty text but contains inline image or floating shape -> NOT blank
        assert!(!is_word_page_blank("\x0c\r\n", 1, 0));
        assert!(!is_word_page_blank("", 0, 1));
        assert!(!is_word_page_blank("   ", 2, 3));
    }

    #[test]
    fn word_display_name_formats_blank_and_non_blank_for_word_and_wps() {
        assert_eq!(
            format_word_page_display_name("winword.exe", 4, true),
            "Word·第4页(空白页)"
        );
        assert_eq!(
            format_word_page_display_name("WINWORD.EXE", 4, false),
            "Word·第4页"
        );
        assert_eq!(
            format_word_page_display_name("wps.exe", 4, true),
            "WPS文字·第4页(空白页)"
        );
        assert_eq!(
            format_word_page_display_name("wpsoffice.exe", 2, false),
            "WPS文字·第2页"
        );
        assert_eq!(
            format_word_page_display_name("winword.exe", 0, true),
            "Word·空白页"
        );
    }

    #[test]
    fn word_prog_ids_strictly_isolate_ms_word_from_wps_writer() {
        assert_eq!(word_com_prog_ids_for_exe("winword.exe"), &["Word.Application"]);
        assert_eq!(word_com_prog_ids_for_exe("WINWORD.EXE"), &["Word.Application"]);
        assert_eq!(
            word_com_prog_ids_for_exe("wps.exe"),
            &["KWPS.Application", "Kwps.Application"]
        );
        assert_eq!(
            word_com_prog_ids_for_exe("wpsoffice.exe"),
            &["KWPS.Application", "Kwps.Application"]
        );
    }

    #[test]
    fn resolves_single_page_rect_with_single_per_monitor_dpi_conversion() {
        // Case 1: MS Word 365 (150% DPI, 100% zoom, A4 595.3 x 841.9pt, physical GetPoint)
        // Expected physical paper size: 1191 x 1684px at (400, 200).
        // Empty paragraph anchor at (90pt, 72pt) -> GetPoint returns (580, 344).
        let canvas = ScreenRect {
            x: 200,
            y: 160,
            w: 1591,
            h: 1900,
        };
        let raw_word_json = serde_json::json!({
            "progId": "Word.Application",
            "fullName": r"D:\docs\report.docx",
            "docName": "report.docx",
            "pageNumber": 4,
            "pageCount": 6,
            "pageText": "\x0c\r\n",
            "inlineShapesCount": 0,
            "shapesCount": 0,
            "pageWidthPt": 595.3,
            "pageHeightPt": 841.9,
            "zoomPct": 100.0,
            "anchorLeftPt": 90.0,
            "anchorTopPt": 72.0,
            "anchorScreenRect": { "x": 580, "y": 344, "w": 0, "h": 24 },
            "coordSpace": "physical"
        })
        .to_string();

        let parsed = parse_word_page_probe_json(
            &raw_word_json,
            HWND::default(),
            "winword.exe",
            (900, 600),
            Some(canvas),
            1.5,
        )
        .expect("should parse Word blank page probe");

        assert_eq!(parsed.page_number, 4);
        assert_eq!(parsed.page_count, 6);
        assert!(parsed.is_blank_page);
        assert_eq!(parsed.display_name, "Word·第4页(空白页)");
        assert_eq!(
            parsed.page_rect,
            ScreenRect {
                x: 400,
                y: 200,
                w: 1191,
                h: 1684
            }
        );
        assert_eq!(
            parsed.geometry,
            CapturedGeometry::Rect {
                rect: parsed.page_rect
            }
        );

        let adapter_out = page_probe_to_adapter_output(&parsed, "winword.exe");
        assert_eq!(
            adapter_out.display_name.as_deref(),
            Some("Word·第4页(空白页)")
        );
        assert_eq!(adapter_out.geometry, Some(parsed.geometry));
        assert!(adapter_out
            .lines
            .iter()
            .any(|l| l.contains("word_is_blank_page: true")));

        // Case 2: WPS Writer returning 96-DPI logical GetPoint at 150% DPI -> single Rust scale
        // Logical paper top-left = (267, 133); anchor (90pt, 72pt) at 96DPI -> (387, 229).
        let raw_wps_json = serde_json::json!({
            "progId": "KWPS.Application",
            "fullName": r"D:\docs\plan.docx",
            "docName": "plan.docx",
            "pageNumber": 2,
            "pageCount": 5,
            "pageText": "第二页正文内容\r",
            "inlineShapesCount": 0,
            "shapesCount": 0,
            "pageWidthPt": 595.3,
            "pageHeightPt": 841.9,
            "zoomPct": 100.0,
            "anchorLeftPt": 90.0,
            "anchorTopPt": 72.0,
            "anchorScreenRect": { "x": 387, "y": 229, "w": 12, "h": 18 },
            "coordSpace": "div_dpi"
        })
        .to_string();

        let wps_parsed = parse_word_page_probe_json(
            &raw_wps_json,
            HWND::default(),
            "wps.exe",
            (900, 600),
            Some(canvas),
            1.5,
        )
        .expect("should parse WPS Writer page probe");

        assert!(!wps_parsed.is_blank_page);
        assert_eq!(wps_parsed.display_name, "WPS文字·第2页");
        assert!((wps_parsed.page_rect.x - 400).abs() <= 2);
        assert!((wps_parsed.page_rect.y - 200).abs() <= 2);
        assert!((wps_parsed.page_rect.w - 1191).abs() <= 2);
        assert!((wps_parsed.page_rect.h - 1684).abs() <= 2);
    }

    #[test]
    fn word_com_scripts_have_zero_select_zero_exit_and_include_rpc_retry() {
        let probe_script = build_word_page_probe_script(
            "winword.exe",
            (500, 400),
            (750, 600),
            (500, 400),
            "word:Word.Application:1234",
        );
        let text_script = build_word_text_readonly_script(
            "wps.exe",
            100,
            200,
            150,
            300,
            100,
            200,
            400,
            220,
            600,
            330,
            400,
            220,
            "word:KWPS.Application:5678",
        );

        for (name, script) in [("probe", &probe_script), ("text", &text_script)] {
            let lower = script.to_ascii_lowercase();
            assert!(
                !lower.contains(".select("),
                "{name} script must never invoke .Select()"
            );
            assert!(
                !lower.contains("exit 0"),
                "{name} script must never call exit 0 inside persistent STA host"
            );
            assert!(
                script.contains("RPC_E_CALL_REJECTED") && script.contains("0x80010001"),
                "{name} script must include RPC_E_CALL_REJECTED retry logic"
            );
            assert!(
                script.contains("ATP_COM_CACHE"),
                "{name} script must reuse persistent STA host ATP_COM_CACHE"
            );
        }

        // Verify strict ProgID isolation in generated scripts
        assert!(probe_script.contains("'Word.Application'"));
        assert!(!probe_script.contains("KWPS.Application"));
        assert!(text_script.contains("'KWPS.Application'"));
        assert!(!text_script.contains("'Word.Application'"));
    }

    #[test]
    fn word_page_with_only_shapes_is_non_blank_and_getpoint_miss_falls_back_to_canvas() {
        let canvas = ScreenRect {
            x: 200,
            y: 160,
            w: 1400,
            h: 900,
        };
        let inline_img_page = serde_json::json!({
            "progId": "Word.Application",
            "fullName": r"D:\docs\figure.docx",
            "docName": "figure.docx",
            "pageNumber": 3,
            "pageCount": 5,
            "pageText": "\x0c\r\n",
            "inlineShapesCount": 1,
            "shapesCount": 0,
            "pageWidthPt": 595.3,
            "pageHeightPt": 841.9,
            "zoomPct": 100.0,
            "anchorLeftPt": null,
            "anchorTopPt": null,
            "anchorScreenRect": null,
            "coordSpace": ""
        })
        .to_string();

        let parsed = parse_word_page_probe_json(
            &inline_img_page,
            HWND::default(),
            "winword.exe",
            (900, 500),
            Some(canvas),
            1.0,
        )
        .expect("fallback rect should resolve inside canvas");
        assert!(!parsed.is_blank_page);
        assert_eq!(parsed.display_name, "Word·第3页");
        assert_eq!(parsed.rect_method, "canvas_centered_fallback");
        assert!(parsed.page_rect.x >= canvas.x);
        assert!(parsed.page_rect.x + parsed.page_rect.w <= canvas.x + canvas.w);
        assert!(parsed.page_rect.w >= 400 && parsed.page_rect.h >= 400);
    }

    #[test]
    fn word_text_readonly_json_and_ps51_getpoint_retry_helper_work() {
        let raw_text_json = serde_json::json!({
            "progId": "Word.Application",
            "fullName": r"D:\docs\contract.docx",
            "docName": "contract.docx",
            "selectedText": "违约责任条款",
            "pageNumber": 2,
            "pageCount": 8,
            "pageText": "第二章 违约责任条款",
            "inlineShapesCount": 0,
            "shapesCount": 0,
            "paragraphText": "第二章 违约责任条款如下",
            "rangeStart": 120,
            "rangeEnd": 126,
            "rangeScreenRect": { "x": 300, "y": 240, "w": 160, "h": 24 },
            "coordSpace": "div_dpi"
        })
        .to_string();
        let parsed = parse_word_text_readonly_json(&raw_text_json, HWND::default(), "winword.exe", 1.5)
            .expect("should parse readonly Word text pick");
        assert_eq!(parsed.selected_text, "违约责任条款");
        assert_eq!(parsed.display_name, "Word·第2页");
        assert!(!parsed.is_blank_page);
        assert_eq!(
            parsed.screen_rect,
            Some(ScreenRect {
                x: 450,
                y: 360,
                w: 240,
                h: 36
            })
        );
        assert!(matches!(parsed.geometry, Some(CapturedGeometry::Rect { .. })));

        // End-to-end PS 5.1 verification of Invoke-ComRetry (0x80010001) + Try-WordGetPoint [ref] out-params
        let mock_ps = format!(
            r#"
{WORD_COM_SHARED_HELPERS_PS}
$script:calls = 0
$mockWin = [pscustomobject]@{{}}
$mockWin | Add-Member -MemberType ScriptMethod -Name GetPoint -Value {{
  param([ref]$l, [ref]$t, [ref]$w, [ref]$h, $obj)
  $script:calls++
  if ($script:calls -eq 1) {{
    throw (New-Object System.Runtime.InteropServices.COMException('Call was rejected by callee (RPC_E_CALL_REJECTED)', -2147418111))
  }}
  $l.Value = 580; $t.Value = 344; $w.Value = 12; $h.Value = 24
}}
$rc = Try-WordGetPoint $mockWin ([pscustomobject]@{{ Start = 0; End = 0 }})
@{{ calls = $script:calls; rect = $rc }} | ConvertTo-Json -Compress -Depth 4
"#
        );
        let out = crate::broker::execute_ps51_local(&mock_ps, 5000)
            .expect("mock PS5.1 Word GetPoint + RPC retry should succeed");
        let v: serde_json::Value = serde_json::from_str(&out).expect("valid JSON");
        assert_eq!(v["calls"].as_i64(), Some(2));
        assert_eq!(v["rect"]["x"].as_i64(), Some(580));
        assert_eq!(v["rect"]["y"].as_i64(), Some(344));
        assert_eq!(v["rect"]["w"].as_i64(), Some(12));
        assert_eq!(v["rect"]["h"].as_i64(), Some(24));
    }
}
