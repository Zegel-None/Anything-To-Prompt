//! PDF deep semantic adapter & WinRT OCR fallback (Wave M4 slice `m4-pdf`).
//!
//! Covers 5 major PDF viewer families on Windows:
//! 1. Adobe Acrobat / Acrobat Reader (`acrobat.exe`, `acrord32.exe`, `acrord64.exe`)
//! 2. SumatraPDF (`sumatrapdf.exe`, `sumatrapdf-prerelease.exe`, etc.)
//! 3. Foxit PDF Reader / Editor (`foxitpdfreader.exe`, `foxitreader.exe`, `foxitpdfeditor.exe`, ...)
//! 4. PDF-XChange Editor / Viewer (`pdfxedit.exe`, `pdfxcview.exe`, `pdfxchange.exe`)
//! 5. Browser built-in PDF viewers (Edge / Chrome / Firefox / Brave / Vivaldi / Opera / Arc / ...)
//!
//! Safety invariants:
//! - Strictly read-only: ZERO selection-mutating COM calls, ZERO synthetic input, ZERO `PrintWindow`.
//! - Local high-precision OCR screenshots exclusively use lock-free DWM screen `BitBlt`
//!   (`crate::captures::capture_screen_rect_rgba`) or reuse caller-supplied `RawScreenCapture`.
//! - UIA probes respect `uia_fast::is_uia_forbidden_for_pid` and strict `IUIAutomation6` timeouts.
//! - OCR unavailability, capture failures, or timeouts degrade gracefully and NEVER panic,
//!   always preserving resolved `.pdf` path, page number, `display_name`, and `geometry`.

use crate::captures::{capture_screen_rect_rgba, RawScreenCapture, ScreenRect};
use crate::pick::adapters::{AdapterContext, AdapterOutput};
use crate::pick::cua_bridge;
use crate::pick::types::{CapturedGeometry, PickGestureKind};
use crate::pick::winrt_ocr::{self, OcrLineItem, OcrResult, OcrStatus};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::Instant;
use url::Url;

/// Default wall-clock WinRT OCR budget (ms) for standalone Blue Box/Lasso PDF fallback.
pub const DEFAULT_PDF_OCR_TIMEOUT_MS: u64 = 900;
/// Bounded OCR budget (ms) when triggered inline inside `try_pdf_adapter` for Box/Lasso selections.
pub const ADAPTER_PDF_OCR_TIMEOUT_MS: u64 = 650;
/// Tight OCR budget (ms) when triggered under Right-button Red Doodle (`RED_ENRICHMENT_BUDGET_MS = 600ms`).
pub const RED_DOODLE_PDF_OCR_TIMEOUT_MS: u64 = 350;
/// Maximum character budget for `display_name` (aligned with `pick::generate_refined_display_name`).
const MAX_DISPLAY_NAME_CHARS: usize = 26;
/// Maximum OCR text length emitted into `AdapterOutput.lines`.
const MAX_OCR_OUTPUT_CHARS: usize = 6000;
/// Hard UIA transaction/connection timeout (ms) for PDF metadata probe.
const PDF_UIA_TIMEOUT_MS: u32 = 120;
/// Hard wall-clock cap (ms) for PDF UIA probe.
const PDF_UIA_WALL_BUDGET_MS: u64 = 160;
/// Maximum single capture edge (pixels) passed to read-only BitBlt for PDF OCR.
const MAX_PDF_CAPTURE_DIM: i32 = 4096;

const ACROBAT_EXES: &[&str] = &["acrobat.exe", "acrord32.exe", "acrord64.exe"];

const FOXIT_EXES: &[&str] = &[
    "foxitpdfreader.exe",
    "foxitreader.exe",
    "foxitpdfeditor.exe",
    "foxitpdfeditorpro.exe",
    "foxitphantompdf.exe",
    "foxitphantom.exe",
];

const PDFXCHANGE_EXES: &[&str] = &[
    "pdfxedit.exe",
    "pdfxcview.exe",
    "pdfxchange.exe",
    "pdfxeditor.exe",
];

const BROWSER_EXES: &[&str] = &[
    "msedge.exe",
    "chrome.exe",
    "firefox.exe",
    "brave.exe",
    "vivaldi.exe",
    "opera.exe",
    "arc.exe",
    "waterfox.exe",
    "zen.exe",
    "chromium.exe",
    "360chrome.exe",
    "qqbrowser.exe",
];

const OTHER_DEDICATED_PDF_EXES: &[&str] = &[
    "wpspdf.exe",
    "pdfgear.exe",
    "cajviewer.exe",
    "okular.exe",
    "evince.exe",
    "xodo.exe",
    "nitropro.exe",
    "nitropdf.exe",
    "sioyek.exe",
];

/// Non-PDF apps whose window titles or command lines can mention `.pdf` incidentally
/// (e.g. a folder named `paper.pdf` in Explorer or a command in Terminal) and must never
/// trigger the generic `.pdf` fallback.
const NON_PDF_EXCLUSION_EXES: &[&str] = &[
    "explorer.exe",
    "code.exe",
    "cursor.exe",
    "antigravity.exe",
    "devenv.exe",
    "idea64.exe",
    "pycharm64.exe",
    "webstorm64.exe",
    "windowsterminal.exe",
    "pwsh.exe",
    "powershell.exe",
    "cmd.exe",
    "notepad.exe",
    "notepad++.exe",
    "winword.exe",
    "excel.exe",
    "powerpnt.exe",
    "visio.exe",
    "outlook.exe",
    "olk.exe",
    "everything.exe",
    "everything64.exe",
    "totalcmd.exe",
    "totalcmd64.exe",
];

/// Classified PDF reader family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PdfReaderKind {
    Acrobat,
    SumatraPdf,
    Foxit,
    PdfXChange,
    BrowserPdf,
    OtherPdf,
}

impl PdfReaderKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Acrobat => "acrobat",
            Self::SumatraPdf => "sumatrapdf",
            Self::Foxit => "foxit",
            Self::PdfXChange => "pdf_xchange",
            Self::BrowserPdf => "browser_pdf",
            Self::OtherPdf => "other_pdf",
        }
    }

    pub fn display_label(self) -> &'static str {
        match self {
            Self::Acrobat => "Adobe Acrobat",
            Self::SumatraPdf => "SumatraPDF",
            Self::Foxit => "Foxit PDF",
            Self::PdfXChange => "PDF-XChange",
            Self::BrowserPdf => "Browser PDF",
            Self::OtherPdf => "PDF Viewer",
        }
    }

    /// Returns `true` for readers whose viewport frequently lacks reliable `UITextPattern`
    /// character ranges (e.g. SumatraPDF MuPDF canvas, Chromium/Edge PDFium, Foxit/PDF-XChange
    /// scanned pages).
    pub fn prefers_ocr_fallback(self) -> bool {
        matches!(
            self,
            Self::SumatraPdf
                | Self::BrowserPdf
                | Self::Acrobat
                | Self::Foxit
                | Self::PdfXChange
                | Self::OtherPdf
        )
    }
}

/// Structured PDF page number info, supporting single-page, facing/two-page spreads,
/// total page counts, and distinct logical page labels (e.g. `iii (3 of 24)`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfPageInfo {
    /// Primary (or left/start) 1-based physical page number.
    pub current_page: u32,
    /// Optional end 1-based page number for facing/two-page spread views (e.g. `2-3 / 24`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spread_end_page: Option<u32>,
    /// Optional total page count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_pages: Option<u32>,
    /// Optional logical page label when different from physical page number (e.g. `"iii"`, `"A-2"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_label: Option<String>,
    /// Origin of this page signal (`"uia"`, `"url_fragment"`, `"window_title"`, `"cmdline"`).
    pub source: String,
}

impl PdfPageInfo {
    /// Compact Chinese page suffix for refined capsule display names (e.g. `"第3页"` or `"第2-3页"`).
    pub fn format_short_cn(&self) -> String {
        match self.spread_end_page {
            Some(end) if end > self.current_page => format!("第{}-{}页", self.current_page, end),
            _ => format!("第{}页", self.current_page),
        }
    }

    /// Detailed page readout for structured `[DSB-PICK]` adapter lines (e.g. `"3 / 24"`, `"2-3 / 24"`, `"iii (3 / 24)"`).
    pub fn format_detail(&self) -> String {
        let range = match self.spread_end_page {
            Some(end) if end > self.current_page => format!("{}-{}", self.current_page, end),
            _ => self.current_page.to_string(),
        };
        let core = match self.total_pages {
            Some(total) if total >= self.current_page => format!("{range} / {total}"),
            _ => range,
        };
        match self.page_label.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(label) if label != self.current_page.to_string() => format!("{label} ({core})"),
            _ => core,
        }
    }
}

/// Resolved PDF document identity synthesized by cross-matching command line arguments,
/// window title, browser URL / address bar, and UIA document metadata.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfDocumentInfo {
    /// Active `.pdf` local disk path when cross-matched or directly known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_path: Option<String>,
    /// Remote `http(s)://` PDF URL when viewed in a browser.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_url: Option<String>,
    /// Clean `.pdf` filename (e.g. `"论文.pdf"` or `"report.pdf"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
    /// Cleaned document title stripped of reader chrome suffixes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doc_title: Option<String>,
    /// How `file_path` was resolved (`"url_file"`, `"title_path"`, `"uia_path"`, `"cmdline_match"`,
    /// `"cmdline_sibling"`, `"cmdline_single"`, `"none"`).
    pub path_source: String,
    /// True when cmdline carried a `.pdf` path that disagreed with the active tab's `.pdf` filename
    /// so we intentionally avoided attributing the wrong file.
    pub cmdline_mismatched: bool,
}

/// Reading-order layout result produced by [`arrange_pdf_ocr_lines`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfTextLayout {
    /// Reconstructed multi-line / multi-column text in natural reading order.
    pub text: String,
    /// Detected column count (`0` if empty, `1` for single column, `2` for dual-column layout).
    pub column_count: u8,
    /// Visual lines in final reading order (same-row fragments merged).
    pub ordered_lines: Vec<OcrLineItem>,
}

/// Outcome status of the PDF OCR fallback pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PdfOcrFallbackStatus {
    /// OCR succeeded and extracted non-empty text.
    Ok,
    /// OCR engine succeeded, but no readable text was found inside the region (e.g. figure/margin).
    EmptyText,
    /// OCR timed out within wall-clock budget (degraded gracefully).
    Timeout,
    /// WinRT `OcrEngine` is unavailable on this machine (degraded gracefully).
    EngineUnavailable,
    /// Local screen BitBlt capture failed or region was degenerate (degraded gracefully).
    CaptureFailed,
    /// OCR engine reported a runtime error (degraded gracefully).
    Error,
    /// OCR was skipped (e.g. `timeout_ms == 0` or UIA text already present).
    Skipped,
}

impl PdfOcrFallbackStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::EmptyText => "empty_text",
            Self::Timeout => "timeout",
            Self::EngineUnavailable => "engine_unavailable",
            Self::CaptureFailed => "capture_failed",
            Self::Error => "error",
            Self::Skipped => "skipped",
        }
    }
}

/// Complete structured output from the PDF Blue Box/Lasso & OCR fallback entrypoints.
/// Always preserves document path/title, page number, `display_name`, and `geometry` even when
/// WinRT OCR is unavailable or times out.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfRegionFallbackResult {
    pub reader: PdfReaderKind,
    pub document: PdfDocumentInfo,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<PdfPageInfo>,
    pub region_rect: ScreenRect,
    pub text: String,
    pub column_count: u8,
    pub ocr_lines: Vec<OcrLineItem>,
    pub ocr_status: PdfOcrFallbackStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ocr_error: Option<String>,
    pub geometry: CapturedGeometry,
    pub display_name: String,
    pub badge: String,
    pub adapter_output: AdapterOutput,
    pub summary_lines: Vec<String>,
}

/// Fast-path exe check for dedicated desktop PDF readers (excludes browsers).
pub fn is_pdf_exe(exe_name: &str) -> bool {
    let lower = normalize_exe_basename(exe_name);
    if lower.is_empty() {
        return false;
    }
    ACROBAT_EXES.contains(&lower.as_str())
        || is_sumatra_exe(&lower)
        || is_foxit_exe(&lower)
        || PDFXCHANGE_EXES.contains(&lower.as_str())
        || OTHER_DEDICATED_PDF_EXES.contains(&lower.as_str())
}

/// Fast-path exe check for browsers that include a built-in PDF viewer (Edge/Chrome/Firefox/...).
pub fn is_browser_exe(exe_name: &str) -> bool {
    let lower = normalize_exe_basename(exe_name);
    BROWSER_EXES.contains(&lower.as_str())
}

fn normalize_exe_basename(exe_name: &str) -> String {
    let trimmed = exe_name.trim().trim_matches('"');
    trimmed
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(trimmed)
        .trim()
        .to_ascii_lowercase()
}

fn is_sumatra_exe(exe_lower: &str) -> bool {
    exe_lower == "sumatrapdf.exe"
        || (exe_lower.starts_with("sumatrapdf") && exe_lower.ends_with(".exe"))
}

fn is_foxit_exe(exe_lower: &str) -> bool {
    FOXIT_EXES.contains(&exe_lower)
        || (exe_lower.starts_with("foxit")
            && (exe_lower.contains("pdf") || exe_lower.contains("reader"))
            && exe_lower.ends_with(".exe"))
}

/// Quick check used by `adapters/mod.rs` and `blue_selection.rs` to test whether a pick context
/// targets a PDF reader or browser PDF viewer without launching OCR.
pub fn matches(ctx: &AdapterContext) -> bool {
    let uia_hint = extract_uia_doc_hint_from_context(ctx);
    let url_hint = extract_url_hint_from_context(ctx);
    if detect_pdf_reader(
        &ctx.proc_meta.exe_name,
        &ctx.window_title,
        &ctx.proc_meta.cmdline,
        url_hint.as_deref(),
        uia_hint.as_deref(),
    )
    .is_some()
    {
        return true;
    }
    // For browsers where the PDF carries an internal metadata title (so `.pdf` is absent from
    // window_title), probe the browser address bar quickly when `hwnd != 0`.
    if is_browser_exe(&ctx.proc_meta.exe_name) && ctx.hwnd != 0 && should_probe_browser_for_pdf(ctx)
    {
        let probe = probe_pdf_uia_metadata(ctx.hwnd, ctx.proc_meta.pid, true);
        return detect_pdf_reader(
            &ctx.proc_meta.exe_name,
            &ctx.window_title,
            &ctx.proc_meta.cmdline,
            probe.browser_url.as_deref(),
            probe.doc_name.as_deref().or(uia_hint.as_deref()),
        )
        .is_some();
    }
    false
}

/// Pure classifier for all 5 PDF reader families + generic `.pdf` viewers.
/// Performs zero Win32 / UIA / filesystem calls so every detection rule is 100% unit-testable.
pub fn detect_pdf_reader(
    exe_name: &str,
    window_title: &str,
    cmdline: &str,
    browser_url: Option<&str>,
    uia_doc_hint: Option<&str>,
) -> Option<PdfReaderKind> {
    let exe = normalize_exe_basename(exe_name);

    if ACROBAT_EXES.contains(&exe.as_str()) {
        return Some(PdfReaderKind::Acrobat);
    }
    if is_sumatra_exe(&exe) {
        return Some(PdfReaderKind::SumatraPdf);
    }
    if is_foxit_exe(&exe) {
        return Some(PdfReaderKind::Foxit);
    }
    if PDFXCHANGE_EXES.contains(&exe.as_str()) {
        return Some(PdfReaderKind::PdfXChange);
    }
    if OTHER_DEDICATED_PDF_EXES.contains(&exe.as_str()) {
        return Some(PdfReaderKind::OtherPdf);
    }

    if BROWSER_EXES.contains(&exe.as_str()) {
        if is_browser_showing_pdf(window_title, cmdline, browser_url, uia_doc_hint) {
            return Some(PdfReaderKind::BrowserPdf);
        }
        return None;
    }

    if NON_PDF_EXCLUSION_EXES.contains(&exe.as_str()) {
        return None;
    }

    // Generic / WPS PDF fallback: title explicitly shows a `.pdf` document or cmdline opens `.pdf`.
    let title_hint = extract_pdf_hint_from_title(window_title, PdfReaderKind::OtherPdf);
    if title_hint.file_name.is_some()
        || title_hint.full_path.is_some()
        || !extract_pdf_paths_from_cmdline(cmdline, None).is_empty()
        || uia_doc_hint.is_some_and(string_looks_like_pdf_doc)
    {
        return Some(PdfReaderKind::OtherPdf);
    }

    None
}

fn is_browser_showing_pdf(
    window_title: &str,
    cmdline: &str,
    browser_url: Option<&str>,
    uia_doc_hint: Option<&str>,
) -> bool {
    // 1. Authoritative browser URL / address bar signal.
    if let Some(raw_url) = browser_url.map(str::trim).filter(|s| !s.is_empty()) {
        if url_points_to_pdf(raw_url) {
            return true;
        }
        // If we got an authoritative non-PDF web URL (e.g. google.com/search?q=foo.pdf),
        // trust the URL and reject false-positive `.pdf` substrings in the page title.
        if looks_like_full_url(raw_url) && !url_could_embed_pdf_viewer(raw_url) {
            return false;
        }
    }

    // 2. UIA Document / PDFium / Chrome PDF extension marker.
    if let Some(doc) = uia_doc_hint.map(str::trim).filter(|s| !s.is_empty()) {
        if string_looks_like_pdf_doc(doc) {
            return true;
        }
    }

    // 3. Browser window title stripped of Chrome/Edge/Firefox/profile/tab-count suffixes.
    let title_hint = extract_pdf_hint_from_title(window_title, PdfReaderKind::BrowserPdf);
    if !is_likely_search_engine_title(window_title)
        && (title_hint.file_name.is_some() || title_hint.full_path.is_some())
    {
        return true;
    }

    // 4. Browser launched directly with a `.pdf` argument (only when no conflicting search title).
    if !is_likely_search_engine_title(window_title)
        && !extract_pdf_paths_from_cmdline(cmdline, None).is_empty()
    {
        return true;
    }

    false
}

fn looks_like_full_url(raw: &str) -> bool {
    let lower = raw.to_ascii_lowercase();
    lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("file://")
        || lower.starts_with("chrome-extension://")
        || lower.starts_with("edge://")
        || lower.starts_with("chrome://")
        || lower.starts_with("about:")
        || (raw.contains('.') && !raw.contains(' ') && raw.contains('/'))
}

fn url_could_embed_pdf_viewer(raw: &str) -> bool {
    let lower = raw.to_ascii_lowercase();
    lower.starts_with("blob:")
        || lower.starts_with("data:application/pdf")
        || lower.contains("mhjfbmdgcfjbbpaeojofohoefgiehjai")
        || lower.contains("pdfviewer")
        || lower.contains("pdf.js")
}

fn url_points_to_pdf(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("data:application/pdf")
        || lower.contains("mhjfbmdgcfjbbpaeojofohoefgiehjai")
    {
        return true;
    }
    if let Some(unwrapped) = unwrap_pdf_extension_url(trimmed) {
        if url_points_to_pdf(&unwrapped) {
            return true;
        }
    }
    let normalized = normalize_url_for_parse(trimmed);
    if let Ok(parsed) = Url::parse(&normalized) {
        let path_lower = percent_decode_utf8(parsed.path()).to_ascii_lowercase();
        if path_lower.ends_with(".pdf") {
            return true;
        }
        // Common academic PDF endpoints such as `https://arxiv.org/pdf/1706.03762`.
        if path_lower.contains("/pdf/") {
            let tail = path_lower.rsplit('/').next().unwrap_or("");
            if !tail.is_empty() && !tail.ends_with(".html") && !tail.ends_with(".htm") {
                return true;
            }
        }
        // Query parameters pointing directly to a PDF file (e.g. `viewer.html?file=doc.pdf`).
        for (k, v) in parsed.query_pairs() {
            let kl = k.to_ascii_lowercase();
            let vl = v.to_ascii_lowercase();
            if matches!(kl.as_str(), "file" | "src" | "url" | "pdf" | "doc")
                && vl.ends_with(".pdf")
            {
                return true;
            }
        }
        return false;
    }

    // Fallback for raw local paths entered in omnibox (`D:\docs\report.pdf#page=2`).
    let without_frag = trimmed.split(['#', '?']).next().unwrap_or(trimmed);
    without_frag.to_ascii_lowercase().ends_with(".pdf")
}

fn unwrap_pdf_extension_url(raw: &str) -> Option<String> {
    let lower = raw.to_ascii_lowercase();
    if !lower.starts_with("chrome-extension://") && !lower.starts_with("extension://") {
        return None;
    }
    for scheme in ["file:///", "file://", "https://", "http://"] {
        if let Some(idx) = lower.find(scheme) {
            return Some(raw[idx..].to_string());
        }
    }
    if let Ok(parsed) = Url::parse(raw) {
        for (k, v) in parsed.query_pairs() {
            if matches!(k.to_ascii_lowercase().as_str(), "file" | "src" | "url") && !v.is_empty() {
                return Some(v.into_owned());
            }
        }
    }
    None
}

fn is_likely_search_engine_title(window_title: &str) -> bool {
    let clean = strip_invisible_chars(window_title).to_ascii_lowercase();
    const SEARCH_MARKERS: &[&str] = &[
        " - google search",
        " - google 搜索",
        " - bing",
        " - 搜索",
        " - 必应",
        "_百度搜索",
        " - 百度",
        " - duckduckgo",
        " - 搜狗搜索",
        " - yahoo search",
    ];
    SEARCH_MARKERS.iter().any(|m| clean.contains(m))
}

fn string_looks_like_pdf_doc(s: &str) -> bool {
    let trimmed = strip_invisible_chars(s);
    let lower = trimmed.to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    if lower.contains("mhjfbmdgcfjbbpaeojofohoefgiehjai")
        || lower == "pdf viewer"
        || lower == "pdf document"
        || lower.contains("application/pdf")
    {
        return true;
    }
    extract_pdf_filename_from_segment(&trimmed).is_some()
}

fn strip_invisible_chars(s: &str) -> String {
    s.chars()
        .filter(|&c| !matches!(c, '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{200E}' | '\u{200F}' | '\u{FEFF}'))
        .collect::<String>()
        .trim()
        .to_string()
}

/// Standard Wave M4 PDF adapter entry point (replaces/enhances `wave_b::try_pdf_adapter`).
///
/// Covers Acrobat / SumatraPDF / Foxit / PDF-XChange / Browser built-in PDF viewers:
/// - Cross-matches `.pdf` disk path across cmdline + window title + browser URL + UIA doc hint.
/// - Extracts current page number (single-page & facing/dual-page spread formats).
/// - When UIA text is empty on a selection box/lasso or red doodle, captures the region via
///   safe read-only BitBlt (`capture_screen_rect_rgba`, NEVER `PrintWindow`) and runs WinRT OCR
///   with dual-column reading-order reconstruction.
/// - Always populates refined `display_name` (e.g. `"论文.pdf·第3页"` or `"report.pdf"`) and
///   `geometry` (`CapturedGeometry::Rect`).
pub fn try_pdf_adapter(ctx: &AdapterContext) -> Option<AdapterOutput> {
    let uia_hint_ctx = extract_uia_doc_hint_from_context(ctx);
    let url_hint_ctx = extract_url_hint_from_context(ctx);
    let is_browser = is_browser_exe(&ctx.proc_meta.exe_name);

    let mut reader = detect_pdf_reader(
        &ctx.proc_meta.exe_name,
        &ctx.window_title,
        &ctx.proc_meta.cmdline,
        url_hint_ctx.as_deref(),
        uia_hint_ctx.as_deref(),
    );

    // Probe UIA metadata once (strictly budgeted) when we have a live window and either:
    // - reader is already identified (to get page number, active doc name, browser URL, doc rect), OR
    // - process is a browser that might be displaying a PDF whose internal title omits `.pdf`.
    let uia_probe = if ctx.hwnd != 0
        && (reader.is_some() || (is_browser && should_probe_browser_for_pdf(ctx)))
    {
        probe_pdf_uia_metadata(ctx.hwnd, ctx.proc_meta.pid, is_browser)
    } else {
        PdfUiaProbe::default()
    };

    let effective_url = uia_probe
        .browser_url
        .as_deref()
        .or(url_hint_ctx.as_deref());
    let effective_uia_doc = uia_probe
        .doc_name
        .as_deref()
        .or(uia_hint_ctx.as_deref());

    if reader.is_none() {
        reader = detect_pdf_reader(
            &ctx.proc_meta.exe_name,
            &ctx.window_title,
            &ctx.proc_meta.cmdline,
            effective_url,
            effective_uia_doc,
        );
    }

    let reader = reader?;

    let doc = resolve_pdf_document_info(
        &ctx.proc_meta.exe_name,
        &ctx.window_title,
        &ctx.proc_meta.cmdline,
        ctx.proc_meta.cwd.as_deref(),
        effective_url,
        effective_uia_doc,
    );

    let page = resolve_pdf_page_info(
        uia_probe.page_raw.as_deref(),
        effective_url,
        &ctx.window_title,
        &ctx.proc_meta.cmdline,
        ctx,
    );

    let target_rect = resolve_pdf_geometry_rect(ctx, uia_probe.doc_rect);

    // Trigger inline read-only BitBlt + WinRT OCR when UIA text is missing on a selection region
    // (Box / Lasso / RedDoodle) or on a scanned/canvas PDF Tap without UIA text.
    let inline_ocr = if let Some(ocr_rect) = resolve_inline_ocr_rect(ctx, reader, target_rect) {
        let timeout_ms = if ctx.is_red_doodle {
            RED_DOODLE_PDF_OCR_TIMEOUT_MS
        } else if ctx.selection_bbox.is_some() {
            ADAPTER_PDF_OCR_TIMEOUT_MS
        } else {
            400
        };
        Some(run_safe_bitblt_ocr_for_rect(ocr_rect, timeout_ms))
    } else {
        None
    };

    Some(assemble_pdf_adapter_output(
        ctx,
        reader,
        &doc,
        page.as_ref(),
        target_rect,
        inline_ocr.as_ref(),
    ))
}

/// Alias matching `adapters::{browser, explorer, ide, terminal, office, solidworks}::run`.
pub fn run(ctx: &AdapterContext) -> Option<AdapterOutput> {
    try_pdf_adapter(ctx)
}

/// Dedicated Blue Box / Lasso PDF OCR fallback using an already-captured `RawScreenCapture`
/// (zero extra BitBlt).
///
/// Intended to be invoked by `blue_selection.rs` whenever UIA foreground sampling +
/// `UITextPattern` return empty inside a PDF viewer (scanned PDFs, SumatraPDF, dual-column
/// PDFium, etc.) so ATP NEVER falls through to `"未检测到前景元素"`.
pub fn extract_pdf_region_from_capture(
    ctx: &AdapterContext,
    raw: &RawScreenCapture,
    region_rect: ScreenRect,
    timeout_ms: u64,
) -> Option<PdfRegionFallbackResult> {
    extract_pdf_region_from_rgba(
        ctx,
        raw.image.as_raw(),
        raw.image.width(),
        raw.image.height(),
        (raw.origin_x, raw.origin_y),
        region_rect,
        timeout_ms,
    )
}

/// Dedicated Blue Box / Lasso / Red Doodle PDF OCR fallback that captures `region_rect` via
/// safe read-only DWM `BitBlt` (`capture_screen_rect_rgba`, strictly NEVER `PrintWindow`) and
/// runs `winrt_ocr::ocr_capture_regions` with dual-column reading-order reconstruction.
pub fn extract_pdf_region_with_safe_bitblt(
    ctx: &AdapterContext,
    region_rect: ScreenRect,
    timeout_ms: u64,
) -> Option<PdfRegionFallbackResult> {
    let (reader, doc, page) = resolve_pdf_context_metadata(ctx)?;
    let ocr_outcome = run_safe_bitblt_ocr_for_rect(region_rect, timeout_ms);
    Some(build_pdf_fallback_result_from_outcome(
        ctx,
        reader,
        doc,
        page,
        region_rect,
        ocr_outcome,
    ))
}

/// Dedicated PDF OCR fallback operating directly on an RGBA8 image buffer + virtual-screen origin.
/// Performs zero screen capture calls and zero Win32 UIA calls when `ctx.hwnd == 0`.
pub fn extract_pdf_region_from_rgba(
    ctx: &AdapterContext,
    rgba: &[u8],
    img_w: u32,
    img_h: u32,
    img_origin: (i32, i32),
    region_rect: ScreenRect,
    timeout_ms: u64,
) -> Option<PdfRegionFallbackResult> {
    let (reader, doc, page) = resolve_pdf_context_metadata(ctx)?;
    let outcome = if region_rect.w < 2 || region_rect.h < 2 {
        PdfOcrRunOutcome {
            layout: PdfTextLayout::default(),
            status: PdfOcrFallbackStatus::CaptureFailed,
            error: Some("selection rect smaller than 2x2 px".to_string()),
        }
    } else if timeout_ms == 0 {
        PdfOcrRunOutcome {
            layout: PdfTextLayout::default(),
            status: PdfOcrFallbackStatus::Timeout,
            error: Some("timeout_ms=0".to_string()),
        }
    } else {
        let local_rect = ScreenRect {
            x: region_rect.x.saturating_sub(img_origin.0),
            y: region_rect.y.saturating_sub(img_origin.1),
            w: region_rect.w,
            h: region_rect.h,
        };
        let mut results = winrt_ocr::ocr_regions(rgba, img_w, img_h, &[local_rect], timeout_ms);
        let mut ocr_res = results.pop().unwrap_or_else(|| OcrResult {
            region_index: 0,
            rect: region_rect,
            text: String::new(),
            lines: Vec::new(),
            status: OcrStatus::Error,
            elapsed_ms: 0,
            error: Some("empty OCR batch result".to_string()),
        });
        ocr_res.rect = region_rect;
        for line in &mut ocr_res.lines {
            line.rect.x = line.rect.x.saturating_add(img_origin.0);
            line.rect.y = line.rect.y.saturating_add(img_origin.1);
        }
        interpret_ocr_result(&ocr_res, region_rect)
    };

    Some(build_pdf_fallback_result_from_outcome(
        ctx,
        reader,
        doc,
        page,
        region_rect,
        outcome,
    ))
}

/// Pure, deterministic assembly helper that converts a pre-computed `OcrResult` (real or mocked)
/// into a complete [`PdfRegionFallbackResult`]. Ideal for unit-testing dual-column ordering and
/// OCR unavailability/timeout graceful degradation without OS OCR dependencies.
pub fn build_pdf_fallback_result_from_ocr(
    ctx: &AdapterContext,
    region_rect: ScreenRect,
    ocr_result: &OcrResult,
    browser_url_override: Option<&str>,
    uia_doc_override: Option<&str>,
    page_hint_override: Option<&str>,
) -> Option<PdfRegionFallbackResult> {
    let url_hint = browser_url_override
        .map(str::to_string)
        .or_else(|| extract_url_hint_from_context(ctx));
    let uia_hint = uia_doc_override
        .map(str::to_string)
        .or_else(|| extract_uia_doc_hint_from_context(ctx));
    let reader = detect_pdf_reader(
        &ctx.proc_meta.exe_name,
        &ctx.window_title,
        &ctx.proc_meta.cmdline,
        url_hint.as_deref(),
        uia_hint.as_deref(),
    )?;
    let doc = resolve_pdf_document_info(
        &ctx.proc_meta.exe_name,
        &ctx.window_title,
        &ctx.proc_meta.cmdline,
        ctx.proc_meta.cwd.as_deref(),
        url_hint.as_deref(),
        uia_hint.as_deref(),
    );
    let page = resolve_pdf_page_info(
        page_hint_override,
        url_hint.as_deref(),
        &ctx.window_title,
        &ctx.proc_meta.cmdline,
        ctx,
    );
    let outcome = interpret_ocr_result(ocr_result, region_rect);
    Some(build_pdf_fallback_result_from_outcome(
        ctx,
        reader,
        doc,
        page,
        region_rect,
        outcome,
    ))
}

#[derive(Debug, Clone)]
struct PdfOcrRunOutcome {
    layout: PdfTextLayout,
    status: PdfOcrFallbackStatus,
    error: Option<String>,
}

fn interpret_ocr_result(ocr_result: &OcrResult, region_rect: ScreenRect) -> PdfOcrRunOutcome {
    match ocr_result.status {
        OcrStatus::Ok => {
            let layout = if !ocr_result.lines.is_empty() {
                arrange_pdf_ocr_lines(&ocr_result.lines, region_rect)
            } else {
                let trimmed = ocr_result.text.trim().to_string();
                if trimmed.is_empty() {
                    PdfTextLayout::default()
                } else {
                    PdfTextLayout {
                        text: trimmed.clone(),
                        column_count: 1,
                        ordered_lines: vec![OcrLineItem {
                            text: trimmed,
                            rect: region_rect,
                        }],
                    }
                }
            };
            if layout.text.trim().is_empty() {
                PdfOcrRunOutcome {
                    layout,
                    status: PdfOcrFallbackStatus::EmptyText,
                    error: None,
                }
            } else {
                PdfOcrRunOutcome {
                    layout,
                    status: PdfOcrFallbackStatus::Ok,
                    error: None,
                }
            }
        }
        OcrStatus::Timeout => PdfOcrRunOutcome {
            layout: PdfTextLayout::default(),
            status: PdfOcrFallbackStatus::Timeout,
            error: ocr_result
                .error
                .clone()
                .or_else(|| Some("WinRT OCR timed out".to_string())),
        },
        OcrStatus::EngineUnavailable => PdfOcrRunOutcome {
            layout: PdfTextLayout::default(),
            status: PdfOcrFallbackStatus::EngineUnavailable,
            error: ocr_result
                .error
                .clone()
                .or_else(|| Some("WinRT OcrEngine unavailable".to_string())),
        },
        OcrStatus::EmptyCrop | OcrStatus::OutOfBounds => PdfOcrRunOutcome {
            layout: PdfTextLayout::default(),
            status: PdfOcrFallbackStatus::CaptureFailed,
            error: ocr_result
                .error
                .clone()
                .or_else(|| Some("OCR crop empty or out of bounds".to_string())),
        },
        OcrStatus::Error => PdfOcrRunOutcome {
            layout: PdfTextLayout::default(),
            status: PdfOcrFallbackStatus::Error,
            error: ocr_result
                .error
                .clone()
                .or_else(|| Some("WinRT OCR error".to_string())),
        },
    }
}

/// Captures `region_rect` using lock-free, read-only DWM `BitBlt` (`capture_screen_rect_rgba`,
/// strictly NEVER `PrintWindow`) and runs `winrt_ocr::ocr_capture_regions`.
fn run_safe_bitblt_ocr_for_rect(region_rect: ScreenRect, timeout_ms: u64) -> PdfOcrRunOutcome {
    if region_rect.w < 4 || region_rect.h < 4 {
        return PdfOcrRunOutcome {
            layout: PdfTextLayout::default(),
            status: PdfOcrFallbackStatus::CaptureFailed,
            error: Some(format!(
                "degenerate PDF capture rect {}x{}",
                region_rect.w, region_rect.h
            )),
        };
    }
    if timeout_ms == 0 {
        return PdfOcrRunOutcome {
            layout: PdfTextLayout::default(),
            status: PdfOcrFallbackStatus::Timeout,
            error: Some("timeout_ms=0".to_string()),
        };
    }
    let cap_w = region_rect.w.min(MAX_PDF_CAPTURE_DIM);
    let cap_h = region_rect.h.min(MAX_PDF_CAPTURE_DIM);
    let clamped_rect = ScreenRect {
        x: region_rect.x,
        y: region_rect.y,
        w: cap_w,
        h: cap_h,
    };
    let raw = match capture_screen_rect_rgba(clamped_rect.x, clamped_rect.y, cap_w, cap_h) {
        Ok(cap) => cap,
        Err(e) => {
            log::warn!("PDF safe BitBlt capture failed: {e:#}");
            return PdfOcrRunOutcome {
                layout: PdfTextLayout::default(),
                status: PdfOcrFallbackStatus::CaptureFailed,
                error: Some(format!("safe BitBlt capture failed: {e}")),
            };
        }
    };

    let mut results = winrt_ocr::ocr_capture_regions(&raw, &[clamped_rect], timeout_ms);
    let ocr_res = results.pop().unwrap_or_else(|| OcrResult {
        region_index: 0,
        rect: clamped_rect,
        text: String::new(),
        lines: Vec::new(),
        status: OcrStatus::Error,
        elapsed_ms: 0,
        error: Some("empty OCR batch result".to_string()),
    });
    interpret_ocr_result(&ocr_res, clamped_rect)
}

fn resolve_pdf_context_metadata(
    ctx: &AdapterContext,
) -> Option<(PdfReaderKind, PdfDocumentInfo, Option<PdfPageInfo>)> {
    let uia_hint_ctx = extract_uia_doc_hint_from_context(ctx);
    let url_hint_ctx = extract_url_hint_from_context(ctx);
    let is_browser = is_browser_exe(&ctx.proc_meta.exe_name);

    let mut reader = detect_pdf_reader(
        &ctx.proc_meta.exe_name,
        &ctx.window_title,
        &ctx.proc_meta.cmdline,
        url_hint_ctx.as_deref(),
        uia_hint_ctx.as_deref(),
    );

    let uia_probe = if ctx.hwnd != 0 && (reader.is_some() || is_browser) {
        probe_pdf_uia_metadata(ctx.hwnd, ctx.proc_meta.pid, is_browser)
    } else {
        PdfUiaProbe::default()
    };

    let effective_url = uia_probe
        .browser_url
        .as_deref()
        .or(url_hint_ctx.as_deref());
    let effective_uia_doc = uia_probe
        .doc_name
        .as_deref()
        .or(uia_hint_ctx.as_deref());

    if reader.is_none() {
        reader = detect_pdf_reader(
            &ctx.proc_meta.exe_name,
            &ctx.window_title,
            &ctx.proc_meta.cmdline,
            effective_url,
            effective_uia_doc,
        );
    }

    let reader = reader?;
    let doc = resolve_pdf_document_info(
        &ctx.proc_meta.exe_name,
        &ctx.window_title,
        &ctx.proc_meta.cmdline,
        ctx.proc_meta.cwd.as_deref(),
        effective_url,
        effective_uia_doc,
    );
    let page = resolve_pdf_page_info(
        uia_probe.page_raw.as_deref(),
        effective_url,
        &ctx.window_title,
        &ctx.proc_meta.cmdline,
        ctx,
    );
    Some((reader, doc, page))
}

fn build_pdf_fallback_result_from_outcome(
    ctx: &AdapterContext,
    reader: PdfReaderKind,
    doc: PdfDocumentInfo,
    page: Option<PdfPageInfo>,
    region_rect: ScreenRect,
    outcome: PdfOcrRunOutcome,
) -> PdfRegionFallbackResult {
    let display_name = format_pdf_display_name(&doc, page.as_ref());
    let badge = doc
        .file_name
        .clone()
        .unwrap_or_else(|| display_name.clone());
    let adapter_output = assemble_pdf_adapter_output(
        ctx,
        reader,
        &doc,
        page.as_ref(),
        Some(region_rect),
        Some(&outcome),
    );
    let geometry = CapturedGeometry::Rect { rect: region_rect };

    let mut summary_lines = Vec::new();
    summary_lines.push(format!("pdf_reader: {}", reader.display_label()));
    if let Some(ref path) = doc.file_path {
        summary_lines.push(format!("pdf_path: {path}"));
    } else if let Some(ref url) = doc.remote_url {
        summary_lines.push(format!("pdf_url: {url}"));
    }
    if let Some(ref p) = page {
        summary_lines.push(format!("pdf_page: {}", p.format_detail()));
    }
    summary_lines.push(format!(
        "pdf_ocr_status: {} (columns={} lines={})",
        outcome.status.as_str(),
        outcome.layout.column_count,
        outcome.layout.ordered_lines.len()
    ));
    if let Some(ref err) = outcome.error {
        summary_lines.push(format!("pdf_ocr_note: {err}"));
    }
    if !outcome.layout.text.is_empty() {
        summary_lines.push("pdf_ocr_text:".to_string());
        summary_lines.push(truncate_chars(&outcome.layout.text, MAX_OCR_OUTPUT_CHARS));
    }

    PdfRegionFallbackResult {
        reader,
        document: doc,
        page,
        region_rect,
        text: outcome.layout.text,
        column_count: outcome.layout.column_count,
        ocr_lines: outcome.layout.ordered_lines,
        ocr_status: outcome.status,
        ocr_error: outcome.error,
        geometry,
        display_name,
        badge,
        adapter_output,
        summary_lines,
    }
}

fn assemble_pdf_adapter_output(
    ctx: &AdapterContext,
    reader: PdfReaderKind,
    doc: &PdfDocumentInfo,
    page: Option<&PdfPageInfo>,
    target_rect: Option<ScreenRect>,
    ocr_outcome: Option<&PdfOcrRunOutcome>,
) -> AdapterOutput {
    let mut out = AdapterOutput::new("pdf");
    let display_name = format_pdf_display_name(doc, page);
    out.display_name = Some(display_name.clone());
    out.badge = doc
        .file_name
        .clone()
        .or_else(|| Some(display_name.clone()));

    if let Some(rect) = target_rect {
        if rect.w > 0 && rect.h > 0 {
            out.geometry = Some(CapturedGeometry::Rect { rect });
            if ctx.hwnd != 0 || ctx.proc_meta.pid != 0 {
                let role = ctx
                    .primary_element
                    .as_ref()
                    .map(|e| e.control_type.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("Document");
                let win_rect = if ctx.hwnd != 0 {
                    query_hwnd_screen_rect(ctx.hwnd)
                } else {
                    None
                };
                out.cua_hint = Some(cua_bridge::build_cua_target_hint_for_region(
                    ctx.proc_meta.pid,
                    ctx.hwnd,
                    rect,
                    ctx.tap_point,
                    win_rect,
                    role,
                    &display_name,
                ));
            }
        }
    }

    out.lines
        .push(format!("pdf_reader: {}", reader.display_label()));

    if let Some(ref p) = doc.file_path {
        out.lines.push(format!("pdf_path: {p}"));
        if Path::new(p).exists() {
            out.paths.push(p.clone());
        }
    }
    if let Some(ref u) = doc.remote_url {
        out.lines.push(format!("pdf_url: {u}"));
    }
    if let Some(ref fname) = doc.file_name {
        if doc.file_path.is_none() {
            out.lines.push(format!("pdf_filename: {fname}"));
        }
    }
    if let Some(ref title) = doc.doc_title {
        if doc.file_name.as_deref() != Some(title.as_str()) {
            out.lines.push(format!("pdf_title: {title}"));
        }
    } else if doc.file_path.is_none() && !ctx.window_title.trim().is_empty() {
        out.lines
            .push(format!("pdf_title: {}", ctx.window_title.trim()));
    }

    if let Some(p) = page {
        out.lines.push(format!("pdf_page: {}", p.format_detail()));
    }

    if let Some(ocr) = ocr_outcome {
        match ocr.status {
            PdfOcrFallbackStatus::Ok => {
                out.lines.push(format!(
                    "pdf_ocr_layout: columns={} lines={}",
                    ocr.layout.column_count,
                    ocr.layout.ordered_lines.len()
                ));
                out.lines.push(format!(
                    "pdf_ocr_text:\n{}",
                    truncate_chars(&ocr.layout.text, MAX_OCR_OUTPUT_CHARS)
                ));
            }
            PdfOcrFallbackStatus::EmptyText => {
                out.lines
                    .push("pdf_ocr_fallback: status=empty_text".to_string());
            }
            PdfOcrFallbackStatus::Skipped => {}
            other => {
                let reason = ocr.error.as_deref().unwrap_or("degraded");
                out.lines.push(format!(
                    "pdf_ocr_fallback: status={} ({reason})",
                    other.as_str()
                ));
            }
        }
    }

    out
}

/// Determines the local screen rectangle to OCR inline inside `try_pdf_adapter`, or `None`
/// when OCR is unnecessary (UIA text already extracted, chrome button tap, or headless `hwnd == 0`).
fn resolve_inline_ocr_rect(
    ctx: &AdapterContext,
    reader: PdfReaderKind,
    target_rect: Option<ScreenRect>,
) -> Option<ScreenRect> {
    if ctx.hwnd == 0 || !reader.prefers_ocr_fallback() {
        return None;
    }
    // Never run body OCR when user explicitly clicked a toolbar button/tab/menu item.
    if ctx.gesture == PickGestureKind::Tap && is_interactive_chrome_element(ctx) {
        return None;
    }
    // Skip inline OCR if UIA already extracted meaningful body text.
    if has_meaningful_uia_text(ctx) {
        return None;
    }
    // Range selections (`Box`, `Lasso`, `RedDoodle`) with a valid selection bbox OCR that exact rect.
    if let Some(bbox) = ctx.selection_bbox {
        if bbox.w >= 8 && bbox.h >= 8
            && matches!(
                ctx.gesture,
                PickGestureKind::Box | PickGestureKind::Lasso | PickGestureKind::RedDoodle
            )
        {
            return Some(bbox);
        }
    }
    // Single-click Tap on a scanned/canvas PDF page with empty UIA text: capture a bounded
    // local paragraph band around `tap_point` clamped inside the document/window rect.
    if ctx.gesture == PickGestureKind::Tap {
        if let Some((tx, ty)) = ctx.tap_point {
            return build_tap_paragraph_band(tx, ty, target_rect);
        }
    }
    None
}

fn build_tap_paragraph_band(
    tap_x: i32,
    tap_y: i32,
    bounds: Option<ScreenRect>,
) -> Option<ScreenRect> {
    let half_w = 280i32;
    let half_h = 72i32;
    let mut x0 = tap_x.saturating_sub(half_w);
    let mut y0 = tap_y.saturating_sub(half_h);
    let mut x1 = tap_x.saturating_add(half_w);
    let mut y1 = tap_y.saturating_add(half_h);

    if let Some(b) = bounds {
        if b.w >= 16 && b.h >= 16 {
            let bx1 = b.x.saturating_add(b.w);
            let by1 = b.y.saturating_add(b.h);
            x0 = x0.max(b.x);
            y0 = y0.max(b.y);
            x1 = x1.min(bx1);
            y1 = y1.min(by1);
        }
    }
    let w = x1 - x0;
    let h = y1 - y0;
    if w >= 16 && h >= 12 {
        Some(ScreenRect { x: x0, y: y0, w, h })
    } else {
        None
    }
}

fn is_interactive_chrome_element(ctx: &AdapterContext) -> bool {
    let Some(el) = ctx.primary_element.as_ref() else {
        return false;
    };
    matches!(
        el.control_type.as_str(),
        "Button"
            | "MenuItem"
            | "TabItem"
            | "Edit"
            | "ComboBox"
            | "CheckBox"
            | "RadioButton"
            | "Slider"
            | "ScrollBar"
            | "ToolBar"
            | "SplitButton"
            | "TreeItem"
    )
}

fn has_meaningful_uia_text(ctx: &AdapterContext) -> bool {
    let is_meaningful = |el: &crate::pick::UiaElementInfo| -> bool {
        if el.text_snippet.trim().chars().count() >= 2 {
            return true;
        }
        if el.control_type == "Text" {
            let n = el.name.trim();
            if n.chars().count() >= 2
                && !is_generic_pdf_container_label(n)
                && !n.to_ascii_lowercase().ends_with(".pdf")
            {
                return true;
            }
        }
        false
    };

    if ctx.primary_element.as_ref().is_some_and(is_meaningful) {
        return true;
    }
    ctx.elements.iter().any(is_meaningful)
}

fn is_generic_pdf_container_label(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    lower.is_empty()
        || matches!(
            lower.as_str(),
            "document"
                | "pdf viewer"
                | "pdf document"
                | "avpageview"
                | "sumatra_pdf_canvas"
                | "page"
                | "canvas"
        )
}

fn should_probe_browser_for_pdf(ctx: &AdapterContext) -> bool {
    if ctx.selection_bbox.is_some() || ctx.is_red_doodle || ctx.primary_element.is_none() {
        return true;
    }
    ctx.primary_element.as_ref().is_some_and(|el| {
        matches!(
            el.control_type.as_str(),
            "Document" | "Pane" | "Custom" | "Group" | "Window" | ""
        ) || el.name.to_ascii_lowercase().contains("pdf")
    })
}

fn resolve_pdf_geometry_rect(
    ctx: &AdapterContext,
    probed_doc_rect: Option<ScreenRect>,
) -> Option<ScreenRect> {
    if let Some(bbox) = ctx.selection_bbox {
        if bbox.w > 0 && bbox.h > 0 {
            return Some(bbox);
        }
    }
    if let Some(ref el) = ctx.primary_element {
        if el.rect.w > 0 && el.rect.h > 0 {
            return Some(el.rect);
        }
    }
    if let Some(doc_rc) = probed_doc_rect {
        if doc_rc.w > 0 && doc_rc.h > 0 {
            return Some(doc_rc);
        }
    }
    if ctx.hwnd != 0 {
        return query_hwnd_screen_rect(ctx.hwnd);
    }
    None
}

// ============================================================================
// Document Path Extraction & Cross-Matching
// ============================================================================

#[derive(Debug, Default)]
struct TitlePdfHint {
    full_path: Option<String>,
    file_name: Option<String>,
    doc_title: Option<String>,
}

/// Cross-matches `.pdf` disk path & document identity across process command line, window title,
/// browser URL / address bar, and UIA document name.
pub fn resolve_pdf_document_info(
    exe_name: &str,
    window_title: &str,
    cmdline: &str,
    cwd: Option<&str>,
    browser_url: Option<&str>,
    uia_doc_hint: Option<&str>,
) -> PdfDocumentInfo {
    let reader = detect_pdf_reader(exe_name, window_title, cmdline, browser_url, uia_doc_hint)
        .unwrap_or(PdfReaderKind::OtherPdf);

    let title_hint = extract_pdf_hint_from_title(window_title, reader);
    let uia_hint = uia_doc_hint
        .map(extract_pdf_hint_from_uia_doc)
        .unwrap_or_default();
    let (url_local_path, remote_url, url_file_name) = browser_url
        .map(extract_pdf_info_from_url)
        .unwrap_or((None, None, None));
    let cmdline_paths = extract_pdf_paths_from_cmdline(cmdline, cwd);

    // Active filename hint from the currently visible tab/document (most authoritative for multi-tab apps).
    let active_file_name = uia_hint
        .file_name
        .clone()
        .or_else(|| title_hint.file_name.clone())
        .or_else(|| url_file_name.clone());
    let doc_title = title_hint
        .doc_title
        .clone()
        .or_else(|| uia_hint.doc_title.clone());

    // Priority 1: Browser `file:///` URL local disk path (always tracks active tab).
    if let Some(path) = url_local_path {
        let fname = file_name_from_path(&path).or(active_file_name);
        return PdfDocumentInfo {
            file_path: Some(path),
            remote_url,
            file_name: fname,
            doc_title,
            path_source: "url_file".to_string(),
            cmdline_mismatched: false,
        };
    }

    // Priority 2: Full disk path embedded directly in active window title or UIA document/tab hint.
    if let Some(path) = uia_hint.full_path {
        let fname = file_name_from_path(&path).or(active_file_name);
        return PdfDocumentInfo {
            file_path: Some(path),
            remote_url,
            file_name: fname,
            doc_title,
            path_source: "uia_path".to_string(),
            cmdline_mismatched: false,
        };
    }
    if let Some(path) = title_hint.full_path {
        let fname = file_name_from_path(&path).or(active_file_name);
        return PdfDocumentInfo {
            file_path: Some(path),
            remote_url,
            file_name: fname,
            doc_title,
            path_source: "title_path".to_string(),
            cmdline_mismatched: false,
        };
    }

    // Priority 3: Cross-match process cmdline `.pdf` candidates against active title / UIA doc hint.
    if !cmdline_paths.is_empty() {
        // 3a. Exact filename match (case-insensitive).
        if let Some(ref target_name) = active_file_name {
            let target_lower = target_name.to_ascii_lowercase();
            if let Some(matched) = cmdline_paths.iter().find(|cand| {
                file_name_from_path(cand)
                    .map(|n| n.to_ascii_lowercase() == target_lower)
                    .unwrap_or(false)
            }) {
                return PdfDocumentInfo {
                    file_path: Some(matched.clone()),
                    remote_url,
                    file_name: file_name_from_path(matched).or(active_file_name),
                    doc_title,
                    path_source: "cmdline_match".to_string(),
                    cmdline_mismatched: false,
                };
            }

            // 3b. Active tab explicitly names a DIFFERENT `.pdf` file than cmdline!
            // Check sibling files in each cmdline PDF's directory (common when opening another PDF
            // from the same folder into an existing Acrobat/SumatraPDF/Foxit instance).
            for cand in &cmdline_paths {
                if let Some(parent) = Path::new(cand).parent() {
                    let sibling = parent.join(target_name);
                    if sibling.exists() {
                        let sib_str = normalize_windows_path(&sibling.to_string_lossy());
                        return PdfDocumentInfo {
                            file_path: Some(sib_str),
                            remote_url,
                            file_name: Some(target_name.clone()),
                            doc_title,
                            path_source: "cmdline_sibling".to_string(),
                            cmdline_mismatched: false,
                        };
                    }
                }
            }

            // Do NOT attribute the wrong cmdline file when the active tab explicitly names another `.pdf`!
            return PdfDocumentInfo {
                file_path: None,
                remote_url,
                file_name: Some(target_name.clone()),
                doc_title,
                path_source: "none".to_string(),
                cmdline_mismatched: true,
            };
        }

        // 3c. No explicit `.pdf` filename in title/UIA (e.g. PDF internal metadata `/Title` like
        // `"Attention Is All You Need"`): try stem match, otherwise accept single cmdline path.
        if let Some(ref dt) = doc_title {
            let norm_dt = normalize_for_stem_match(dt);
            if !norm_dt.is_empty() {
                if let Some(matched) = cmdline_paths.iter().find(|cand| {
                    Path::new(cand)
                        .file_stem()
                        .map(|s| {
                            let ns = normalize_for_stem_match(&s.to_string_lossy());
                            !ns.is_empty() && (ns == norm_dt || norm_dt.contains(&ns) || ns.contains(&norm_dt))
                        })
                        .unwrap_or(false)
                }) {
                    return PdfDocumentInfo {
                        file_path: Some(matched.clone()),
                        remote_url,
                        file_name: file_name_from_path(matched),
                        doc_title,
                        path_source: "cmdline_match".to_string(),
                        cmdline_mismatched: false,
                    };
                }
            }
        }

        // Single cmdline `.pdf` with non-conflicting title (or last opened file for dedicated readers).
        if reader != PdfReaderKind::BrowserPdf || remote_url.is_none() {
            let chosen = if cmdline_paths.len() == 1 {
                cmdline_paths[0].clone()
            } else {
                cmdline_paths[cmdline_paths.len() - 1].clone()
            };
            let fname = file_name_from_path(&chosen);
            return PdfDocumentInfo {
                file_path: Some(chosen),
                remote_url,
                file_name: fname,
                doc_title,
                path_source: "cmdline_single".to_string(),
                cmdline_mismatched: false,
            };
        }
    }

    PdfDocumentInfo {
        file_path: None,
        remote_url,
        file_name: active_file_name,
        doc_title,
        path_source: "none".to_string(),
        cmdline_mismatched: false,
    }
}

/// Extracts all `.pdf` path candidates from a Windows process command line.
pub fn extract_pdf_paths_from_cmdline(cmdline: &str, cwd: Option<&str>) -> Vec<String> {
    let mut out = Vec::new();
    let mut deferred_relative = Vec::new();
    let tokens = tokenize_cmdline(cmdline);

    for (raw_tok, was_quoted) in tokens {
        let trimmed = raw_tok.trim().trim_matches('"').trim_matches('\'');
        if trimmed.is_empty() {
            continue;
        }
        // Handle flag=value forms like `--file=D:\docs\a.pdf`, `/open="D:\a.pdf"`, `--app=file:///D:/a.pdf`.
        let candidate = if trimmed.starts_with('-') || trimmed.starts_with('/') {
            if let Some((_, val)) = trimmed.split_once('=') {
                val.trim().trim_matches('"').trim_matches('\'')
            } else {
                continue;
            }
        } else {
            trimmed
        };

        let lower = candidate.to_ascii_lowercase();
        let is_explicit_abs_or_url = was_quoted
            || lower.starts_with("file://")
            || is_absolute_windows_path(candidate.split('#').next().unwrap_or(candidate));

        if is_explicit_abs_or_url {
            if let Some(resolved) = parse_cmdline_pdf_candidate(candidate, cwd) {
                push_unique_case_insensitive(&mut out, resolved);
            }
        } else if candidate
            .split('#')
            .next()
            .unwrap_or(candidate)
            .to_ascii_lowercase()
            .ends_with(".pdf")
        {
            deferred_relative.push(candidate.to_string());
        }
    }

    // Scan for unquoted Windows paths containing spaces (e.g. `SumatraPDF.exe D:\My Papers\Deep Learning 2026.pdf`)
    // BEFORE resolving bare unquoted tokens, so trailing fragments like `2026.pdf` do not shadow the full path.
    for cand in scan_embedded_windows_pdf_paths(cmdline) {
        push_unique_case_insensitive(&mut out, cand);
    }

    for rel in deferred_relative {
        let rel_lower = rel.to_ascii_lowercase();
        let shadowed_by_abs = out.iter().any(|existing| {
            let ex_lower = existing.to_ascii_lowercase();
            ex_lower.ends_with(&format!(" {rel_lower}"))
                || ex_lower.ends_with(&format!("\\{rel_lower}"))
                || ex_lower.ends_with(&format!("/{rel_lower}"))
        });
        if !shadowed_by_abs {
            if let Some(resolved) = parse_cmdline_pdf_candidate(&rel, cwd) {
                push_unique_case_insensitive(&mut out, resolved);
            }
        }
    }

    out
}

fn parse_cmdline_pdf_candidate(raw: &str, cwd: Option<&str>) -> Option<String> {
    let trimmed = raw.trim().trim_matches('"').trim_matches('\'');
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("file://") {
        let (local, _, _) = extract_pdf_info_from_url(trimmed);
        return local;
    }
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return None;
    }
    let clean = trimmed.split('#').next().unwrap_or(trimmed).trim();
    if !clean.to_ascii_lowercase().ends_with(".pdf") {
        return None;
    }
    if is_absolute_windows_path(clean) {
        return Some(normalize_windows_path(clean));
    }
    if let Some(base) = cwd.map(str::trim).filter(|s| !s.is_empty()) {
        let joined = Path::new(base).join(clean);
        return Some(normalize_windows_path(&joined.to_string_lossy()));
    }
    Some(normalize_windows_path(clean))
}

fn tokenize_cmdline(cmdline: &str) -> Vec<(String, bool)> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut saw_quotes = false;

    for ch in cmdline.chars() {
        if ch == '"' {
            in_quotes = !in_quotes;
            if in_quotes {
                saw_quotes = true;
            } else if !current.is_empty() {
                tokens.push((std::mem::take(&mut current), saw_quotes));
                saw_quotes = false;
            }
        } else if ch.is_whitespace() && !in_quotes {
            if !current.is_empty() {
                tokens.push((std::mem::take(&mut current), saw_quotes));
                saw_quotes = false;
            }
        } else {
            current.push(ch);
        }
    }
    if !current.is_empty() {
        tokens.push((current, saw_quotes));
    }
    tokens
}

fn scan_embedded_windows_pdf_paths(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let lower = text.to_ascii_lowercase();
    let bytes = text.as_bytes();
    let mut search_from = 0usize;

    while let Some(rel_end) = lower[search_from..].find(".pdf") {
        let pdf_end = search_from + rel_end + 4;
        // Verify `.pdf` is at a token boundary (not `.pdfx`).
        if let Some(&next_b) = bytes.get(pdf_end) {
            if next_b.is_ascii_alphanumeric() || next_b == b'_' {
                search_from = pdf_end;
                continue;
            }
        }
        let prefix = &text[..pdf_end];
        // Find the last drive root (`X:\` or `X:/`) or UNC root (`\\`) before `.pdf`.
        if let Some(start) = find_last_windows_root(prefix) {
            let slice = prefix[start..].trim().trim_matches('"').trim_matches('\'');
            if !slice.contains(['"', '<', '>', '|', '*', '?', '\r', '\n']) {
                push_unique_case_insensitive(&mut out, normalize_windows_path(slice));
            }
        }
        search_from = pdf_end;
    }
    out
}

fn find_last_windows_root(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut best: Option<usize> = None;
    let mut i = 0usize;
    while i + 2 < bytes.len() {
        if bytes[i].is_ascii_alphabetic()
            && bytes[i + 1] == b':'
            && (bytes[i + 2] == b'\\' || bytes[i + 2] == b'/')
        {
            let boundary_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            if boundary_ok {
                best = Some(i);
            }
        } else if bytes[i] == b'\\' && bytes[i + 1] == b'\\' && (i == 0 || bytes[i - 1] != b'\\') {
            best = Some(i);
        }
        i += 1;
    }
    best
}

fn is_absolute_windows_path(p: &str) -> bool {
    let b = p.as_bytes();
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/'))
        || p.starts_with(r"\\")
}

fn normalize_windows_path(p: &str) -> String {
    let trimmed = p.trim();
    if is_absolute_windows_path(trimmed) || trimmed.contains('\\') {
        trimmed.replace('/', "\\")
    } else {
        trimmed.to_string()
    }
}

fn file_name_from_path(p: &str) -> Option<String> {
    let trimmed = p.trim();
    if trimmed.is_empty() {
        return None;
    }
    let name = trimmed.rsplit(['\\', '/']).next()?.trim();
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

fn normalize_for_stem_match(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '_' | '-' | '.'))
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn push_unique_case_insensitive(vec: &mut Vec<String>, item: String) {
    let lower = item.to_ascii_lowercase();
    if !vec.iter().any(|existing| existing.to_ascii_lowercase() == lower) {
        vec.push(item);
    }
}

fn extract_pdf_info_from_url(raw_url: &str) -> (Option<String>, Option<String>, Option<String>) {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return (None, None, None);
    }
    if let Some(unwrapped) = unwrap_pdf_extension_url(trimmed) {
        return extract_pdf_info_from_url(&unwrapped);
    }
    if is_absolute_windows_path(trimmed) {
        let clean = trimmed.split(['#', '?']).next().unwrap_or(trimmed);
        if clean.to_ascii_lowercase().ends_with(".pdf") {
            let norm = normalize_windows_path(clean);
            let fname = file_name_from_path(&norm);
            return (Some(norm), None, fname);
        }
        return (None, None, None);
    }

    let normalized = normalize_url_for_parse(trimmed);
    let Ok(parsed) = Url::parse(&normalized) else {
        return (None, None, None);
    };

    match parsed.scheme() {
        "file" => {
            if let Some(local) = decode_file_url_to_windows_path(&parsed) {
                if local.to_ascii_lowercase().ends_with(".pdf") {
                    let fname = file_name_from_path(&local);
                    return (Some(local), None, fname);
                }
            }
            (None, None, None)
        }
        "http" | "https" => {
            if !url_points_to_pdf(&normalized) {
                return (None, None, None);
            }
            let decoded_seg = parsed
                .path_segments()
                .and_then(|mut s| s.rfind(|seg| !seg.is_empty()))
                .map(percent_decode_utf8)
                .filter(|s| !s.is_empty());
            let fname = decoded_seg.map(|seg| {
                if seg.to_ascii_lowercase().ends_with(".pdf") {
                    seg
                } else {
                    format!("{seg}.pdf")
                }
            });
            (None, Some(normalized), fname)
        }
        _ => (None, None, None),
    }
}

fn normalize_url_for_parse(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.contains("://")
        || trimmed.to_ascii_lowercase().starts_with("data:")
        || trimmed.to_ascii_lowercase().starts_with("blob:")
        || trimmed.to_ascii_lowercase().starts_with("about:")
    {
        return trimmed.to_string();
    }
    if trimmed.starts_with("localhost:") || trimmed.starts_with("127.0.0.1:") {
        return format!("http://{trimmed}");
    }
    format!("https://{trimmed}")
}

fn decode_file_url_to_windows_path(parsed: &Url) -> Option<String> {
    if let Ok(path_buf) = parsed.to_file_path() {
        return Some(normalize_windows_path(&path_buf.to_string_lossy()));
    }
    // Fallback for synthetic/non-Windows-native file URL parsing.
    let decoded = percent_decode_utf8(parsed.path());
    let stripped = decoded.strip_prefix('/').unwrap_or(&decoded);
    if is_absolute_windows_path(stripped) {
        return Some(normalize_windows_path(stripped));
    }
    None
}

fn percent_decode_utf8(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_string())
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn extract_pdf_hint_from_uia_doc(raw: &str) -> TitlePdfHint {
    let cleaned = strip_invisible_chars(raw);
    if cleaned.is_empty() || is_generic_pdf_container_label(&cleaned) {
        return TitlePdfHint::default();
    }
    if let Some(full) = scan_embedded_windows_pdf_paths(&cleaned).into_iter().next() {
        let fname = file_name_from_path(&full);
        return TitlePdfHint {
            full_path: Some(full),
            file_name: fname.clone(),
            doc_title: fname,
        };
    }
    let fname = extract_pdf_filename_from_segment(&cleaned);
    TitlePdfHint {
        full_path: None,
        file_name: fname,
        doc_title: Some(cleaned),
    }
}

fn extract_pdf_hint_from_title(window_title: &str, reader: PdfReaderKind) -> TitlePdfHint {
    let mut cleaned = strip_invisible_chars(window_title);
    if cleaned.is_empty() {
        return TitlePdfHint::default();
    }

    // 1. Strip reader application suffix & Edge profile/tab-count tails.
    let _ = reader;
    cleaned = strip_reader_title_suffixes(&cleaned);

    // 2. Strip any explicit embedded page indicator from title (e.g. `- [Page 3 of 12]`).
    let (title_no_page, _) = strip_and_extract_title_page(&cleaned);
    cleaned = title_no_page;

    // 3. Strip status flags (`[Read-Only]`, `(SECURED)`, leading `*`).
    cleaned = strip_title_status_tags(&cleaned);

    if cleaned.is_empty() || is_reader_brand_only(&cleaned) {
        return TitlePdfHint::default();
    }

    // 4. Full disk path directly inside title (e.g. `D:\Papers\report.pdf - SumatraPDF`).
    if let Some(full) = scan_embedded_windows_pdf_paths(&cleaned).into_iter().next() {
        let fname = file_name_from_path(&full);
        return TitlePdfHint {
            full_path: Some(full),
            file_name: fname.clone(),
            doc_title: fname,
        };
    }

    // 5. Extract `.pdf` filename token if present.
    let file_name = extract_pdf_filename_from_segment(&cleaned);
    let doc_title = Some(cleaned);

    TitlePdfHint {
        full_path: None,
        file_name,
        doc_title,
    }
}

fn strip_reader_title_suffixes(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    const SUFFIXES: &[&str] = &[
        // Browsers
        " - google chrome",
        " — google chrome",
        " - microsoft edge",
        " — microsoft edge",
        " - mozilla firefox",
        " — mozilla firefox",
        " - brave",
        " - vivaldi",
        " - opera",
        " - arc",
        " - chromium",
        " - waterfox",
        " - zen browser",
        // Acrobat
        " - adobe acrobat reader (64-bit)",
        " - adobe acrobat reader (32-bit)",
        " - adobe acrobat reader dc",
        " - adobe acrobat reader",
        " - adobe acrobat pro (64-bit)",
        " - adobe acrobat pro (32-bit)",
        " - adobe acrobat pro dc",
        " - adobe acrobat pro",
        " - adobe acrobat dc",
        " - adobe acrobat",
        " - adobe reader",
        // SumatraPDF
        " - sumatrapdf",
        // Foxit
        " - foxit pdf reader",
        " - foxit reader",
        " - foxit pdf editor pro",
        " - foxit pdf editor",
        " - foxit phantompdf",
        " - 福昕pdf阅读器",
        " - 福昕阅读器",
        " - 福昕高级pdf编辑器",
        " - 福昕pdf编辑器",
        // PDF-XChange
        " - pdf-xchange editor plus",
        " - pdf-xchange editor",
        " - pdf-xchange viewer",
        " - pdf-xchange",
        // Other viewers
        " - wps office",
        " - wps pdf",
        " - pdfgear",
        " - okular",
        " - nitro pro",
    ];

    // Iteratively strip known app suffixes and Edge profile / version suffixes.
    for _ in 0..4 {
        let before = s.clone();
        let lower = s.to_ascii_lowercase();

        // Handle SumatraPDF version suffix like ` - SumatraPDF 3.5.2`.
        if let Some(idx) = lower.rfind(" - sumatrapdf ") {
            let tail = lower[idx + " - sumatrapdf ".len()..].trim();
            if tail
                .chars()
                .all(|c| c.is_ascii_digit() || c == '.' || c == '-' || c.is_ascii_alphabetic())
            {
                s = s[..idx].trim().to_string();
                continue;
            }
        }

        let mut stripped = false;
        for suf in SUFFIXES {
            if lower.ends_with(suf) {
                let keep_len = s.len().saturating_sub(suf.len());
                s = s[..keep_len].trim().to_string();
                stripped = true;
                break;
            }
        }
        if stripped {
            continue;
        }

        // Edge profile suffixes exposed between tab title and `- Microsoft Edge`.
        const EDGE_PROFILES: &[&str] = &[
            " - 个人",
            " - personal",
            " - work",
            " - 工作",
            " - inprivate",
            " - guest",
            " - 访客",
        ];
        for prof in EDGE_PROFILES {
            if lower.ends_with(prof) {
                let keep_len = s.len().saturating_sub(prof.len());
                s = s[..keep_len].trim().to_string();
                stripped = true;
                break;
            }
        }
        if stripped {
            continue;
        }
        // ` - Profile 1` / ` - 配置文件 2`
        if let Some(idx) = lower.rfind(" - profile ").or_else(|| lower.rfind(" - 配置文件 "))
        {
            let tail = s[idx..].rsplit(' ').next().unwrap_or("");
            if !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit()) {
                s = s[..idx].trim().to_string();
                continue;
            }
        }
        // Edge multi-tab count tail: `"论文.pdf 和另外 2 个页面"` or `"report.pdf and 3 more pages"`.
        if let Some(idx) = s.rfind(" 和另外 ") {
            if s[idx..].ends_with("个页面") || s[idx..].ends_with("个标签页") {
                s = s[..idx].trim().to_string();
                continue;
            }
        }
        if let Some(idx) = lower.rfind(" and ") {
            let tail = &lower[idx..];
            if tail.ends_with(" more pages") || tail.ends_with(" more page") {
                s = s[..idx].trim().to_string();
                continue;
            }
        }

        if s == before {
            break;
        }
    }

    s
}

fn strip_title_status_tags(raw: &str) -> String {
    let mut s = raw.trim().trim_start_matches('*').trim().to_string();
    const TAGS: &[&str] = &[
        "[read-only]",
        "(read-only)",
        "[只读]",
        "(只读)",
        "(secured)",
        "[secured]",
        "(已加密)",
        "[已加密]",
        "(protected view)",
        "[受保护的视图]",
    ];
    for _ in 0..3 {
        let lower = s.to_ascii_lowercase();
        let mut matched = false;
        for tag in TAGS {
            if lower.ends_with(tag) {
                let keep = s.len().saturating_sub(tag.len());
                s = s[..keep].trim().trim_end_matches('-').trim().to_string();
                matched = true;
                break;
            }
        }
        if !matched {
            break;
        }
    }
    s
}

fn is_reader_brand_only(s: &str) -> bool {
    let lower = s.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "adobe acrobat"
            | "adobe acrobat reader"
            | "adobe acrobat reader (64-bit)"
            | "adobe acrobat pro"
            | "adobe reader"
            | "sumatrapdf"
            | "foxit pdf reader"
            | "foxit reader"
            | "foxit pdf editor"
            | "pdf-xchange editor"
            | "pdf-xchange viewer"
            | "google chrome"
            | "microsoft edge"
            | "mozilla firefox"
            | "福昕pdf阅读器"
            | "福昕阅读器"
    )
}

fn extract_pdf_filename_from_segment(cleaned: &str) -> Option<String> {
    let lower = cleaned.to_ascii_lowercase();
    let idx = lower.rfind(".pdf")?;
    let end = idx + 4;
    // Reject non-extension hits like `.pdfium` or `.pdfx`.
    if let Some(next_ch) = cleaned[end..].chars().next() {
        if next_ch.is_alphanumeric() || next_ch == '_' {
            return None;
        }
    }
    let before = &cleaned[..end];
    // If preceded by `" - "` (e.g. `"Attention Is All You Need - 1706.03762.pdf"`), take the right segment.
    let seg = if let Some(sep) = before.rfind(" - ") {
        &before[sep + 3..]
    } else if let Some(sep) = before.rfind(" — ") {
        &before[sep + " — ".len()..]
    } else {
        before
    };
    let trimmed = seg
        .trim()
        .trim_start_matches(['[', '(', '{', '"', '\'', '*'])
        .trim_end_matches([']', ')', '}', '"', '\''])
        .trim();
    // Take basename if any path separator slipped in.
    let base = trimmed.rsplit(['\\', '/']).next().unwrap_or(trimmed).trim();
    if base.len() <= 4 || !base.to_ascii_lowercase().ends_with(".pdf") {
        return None;
    }
    // Reject obvious query/sentence fragments like `"how to convert .pdf"`.
    let stem = &base[..base.len() - 4];
    if stem.trim().is_empty() || stem.ends_with(' ') {
        return None;
    }
    Some(base.to_string())
}

// ============================================================================
// Page Number Parsing (Single-Column & Dual-Column / Facing Spreads)
// ============================================================================

/// Parses dedicated page indicator text (from UIA page Edit/StatusBar, URL fragment, or title
/// page tag) into structured [`PdfPageInfo`].
///
/// Supports:
/// - Single page: `"3"`, `"3 / 24"`, `"3/24"`, `"Page 3 of 24"`, `"第3页"`, `"第 3 页 / 共 24 页"`
/// - Facing / two-page spread: `"2-3 / 24"`, `"2–3 of 24"`, `"Pages 4-5 of 30"`, `"2, 3 / 24"`,
///   `"第2-3页"`, `"第 2、3 页 / 共 24 页"`
/// - Logical + physical page label: `"iii (3 of 24)"`, `"A-2 (12 / 40)"`
pub fn parse_pdf_page_hint(raw: &str) -> Option<PdfPageInfo> {
    parse_pdf_page_hint_with_source(raw, "uia")
}

fn parse_pdf_page_hint_with_source(raw: &str, source: &str) -> Option<PdfPageInfo> {
    let cleaned = strip_invisible_chars(raw);
    if cleaned.is_empty() || cleaned.len() > 80 {
        return None;
    }

    // 1. Parenthesized logical + physical form: e.g. `iii (3 of 24)` or `A-2 (12 / 40)` or `3 (5 of 24)`.
    if let (Some(lp), Some(rp)) = (cleaned.find('('), cleaned.rfind(')')) {
        if lp > 0 && rp > lp + 1 {
            let prefix = cleaned[..lp].trim();
            let inner = cleaned[lp + 1..rp].trim();
            if let Some(mut inner_info) = parse_page_core(inner, source, false) {
                if !prefix.is_empty()
                    && !prefix.eq_ignore_ascii_case("page")
                    && !prefix.eq_ignore_ascii_case("pages")
                    && prefix.len() <= 16
                {
                    // Distinguish `3 (24)` (current=3, total=24) from `iii (3 of 24)` (label="iii", current=3, total=24).
                    if inner_info.total_pages.is_some() || inner_info.spread_end_page.is_some() {
                        if prefix != inner_info.current_page.to_string() {
                            inner_info.page_label = Some(prefix.to_string());
                        }
                        return Some(inner_info);
                    }
                    // Handle `"3 (24)"` where outer is current page and parenthesized bare int is total.
                    if let (Some(cur), Some(tot)) =
                        (parse_page_u32(prefix), parse_page_u32(inner))
                    {
                        if cur <= tot {
                            return Some(PdfPageInfo {
                                current_page: cur,
                                spread_end_page: None,
                                total_pages: Some(tot),
                                page_label: None,
                                source: source.to_string(),
                            });
                        }
                    }
                }
            }
        }
    }

    // 2. Standard core parser (allows bare integer/spread for dedicated page fields).
    parse_page_core(&cleaned, source, true)
}

fn parse_page_core(raw: &str, source: &str, allow_bare: bool) -> Option<PdfPageInfo> {
    // Normalize dashes and CJK punctuation.
    let norm = raw
        .replace(['–', '—', '−', '~', '～'], "-")
        .replace(['／', '｜'], "/")
        .replace('，', ",")
        .trim()
        .trim_matches(['[', ']', '(', ')'])
        .trim()
        .to_string();
    if norm.is_empty() {
        return None;
    }

    // Pattern A: Chinese page format (`第3页`, `第 2-3 页`, `第3页 / 共24页`, `第3 / 24页`, `第2、3页 共20页`).
    if let Some(di_idx) = norm.find('第') {
        let after_di = norm[di_idx + '第'.len_utf8()..].trim();
        if let Some(info) = parse_chinese_page_tail(after_di, source) {
            return Some(info);
        }
    }

    // Strip optional English leading keywords (`Pages`, `Page`, `p.`, `pg.`).
    let (had_keyword, body) = strip_english_page_prefix(&norm);

    // Pattern B: `<page_spec> / <total>` or `<page_spec> of <total>` or `<page_spec> 共 <total>`.
    if let Some((lhs, rhs)) = split_page_and_total(body) {
        let (cur, spread_end) = parse_page_or_spread(lhs)?;
        let total = parse_total_pages(rhs)?;
        if cur <= total && spread_end.is_none_or(|e| e <= total) {
            return Some(PdfPageInfo {
                current_page: cur,
                spread_end_page: spread_end,
                total_pages: Some(total),
                page_label: None,
                source: source.to_string(),
            });
        }
        return None;
    }

    // Pattern C: `<page_spec>` (allowed if explicit keyword was present OR `allow_bare`).
    if had_keyword || allow_bare {
        if let Some((cur, spread_end)) = parse_page_or_spread(body) {
            return Some(PdfPageInfo {
                current_page: cur,
                spread_end_page: spread_end,
                total_pages: None,
                page_label: None,
                source: source.to_string(),
            });
        }
    }

    None
}

fn parse_chinese_page_tail(after_di: &str, source: &str) -> Option<PdfPageInfo> {
    // Examples:
    // `"3页"` | `"3 页"` | `"2-3页"` | `"2、3页"` | `"3 / 24页"` | `"3页，共24页"` | `"2-3页 / 共24页"`
    let (lhs_part, rhs_part) = if let Some((a, b)) = after_di.split_once('页') {
        (a.trim(), b.trim())
    } else if let Some((a, b)) = after_di.split_once('/') {
        (a.trim(), b.trim())
    } else {
        return None;
    };

    // Case `"3 / 24页"` -> `lhs_part = "3 / 24"`
    if let Some((p_lhs, p_rhs)) = split_page_and_total(lhs_part) {
        let (cur, spread_end) = parse_page_or_spread(p_lhs)?;
        let total = parse_total_pages(p_rhs)?;
        if cur <= total && spread_end.is_none_or(|e| e <= total) {
            return Some(PdfPageInfo {
                current_page: cur,
                spread_end_page: spread_end,
                total_pages: Some(total),
                page_label: None,
                source: source.to_string(),
            });
        }
        return None;
    }

    let (cur, spread_end) = parse_page_or_spread(lhs_part)?;
    let total = if !rhs_part.is_empty() {
        extract_chinese_total(rhs_part)
    } else {
        None
    };
    if let Some(tot) = total {
        if cur > tot || spread_end.is_some_and(|e| e > tot) {
            return None;
        }
    }

    Some(PdfPageInfo {
        current_page: cur,
        spread_end_page: spread_end,
        total_pages: total,
        page_label: None,
        source: source.to_string(),
    })
}

fn extract_chinese_total(rhs: &str) -> Option<u32> {
    let trimmed = rhs
        .trim()
        .trim_start_matches(['/', ',', ' ', '(', '（', ':'])
        .trim();
    let after_gong = trimmed
        .strip_prefix("共")
        .or_else(|| trimmed.strip_prefix("总计"))
        .or_else(|| trimmed.strip_prefix("总"))
        .unwrap_or(trimmed)
        .trim();
    let digits: String = after_gong
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    parse_page_u32(&digits)
}

fn strip_english_page_prefix(s: &str) -> (bool, &str) {
    let lower = s.to_ascii_lowercase();
    for prefix in ["pages:", "pages ", "page:", "page ", "pg.", "pg ", "p.", "p "] {
        if lower.starts_with(prefix) {
            return (true, s[prefix.len()..].trim());
        }
    }
    (false, s.trim())
}

fn split_page_and_total(body: &str) -> Option<(&str, &str)> {
    if let Some((a, b)) = body.split_once('/') {
        return Some((a.trim(), b.trim()));
    }
    let lower = body.to_ascii_lowercase();
    if let Some(idx) = lower.find(" of ") {
        return Some((body[..idx].trim(), body[idx + 4..].trim()));
    }
    if let Some((a, b)) = body.split_once("共") {
        return Some((a.trim(), b.trim()));
    }
    None
}

fn parse_total_pages(rhs: &str) -> Option<u32> {
    let clean = rhs
        .trim()
        .trim_start_matches(['共', ' '])
        .trim_end_matches(['页', ')', ']', ' '])
        .trim();
    let digits: String = clean.chars().take_while(|c| c.is_ascii_digit()).collect();
    parse_page_u32(&digits)
}

fn parse_page_or_spread(lhs: &str) -> Option<(u32, Option<u32>)> {
    let clean = lhs.trim();
    if clean.is_empty() {
        return None;
    }
    // Check two-page / spread separators: `-`, `,`, `、`
    for sep in ['-', ',', '、'] {
        if let Some((a, b)) = clean.split_once(sep) {
            let p1 = parse_page_u32(a.trim())?;
            let p2 = parse_page_u32(b.trim())?;
            if p2 > p1 && (p2 - p1) <= 4 {
                return Some((p1, Some(p2)));
            }
            return None;
        }
    }
    let p = parse_page_u32(clean)?;
    Some((p, None))
}

fn parse_page_u32(s: &str) -> Option<u32> {
    let trimmed = s.trim();
    if trimmed.is_empty() || trimmed.len() > 6 || !trimmed.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let n: u32 = trimmed.parse().ok()?;
    if (1..=50_000).contains(&n) {
        Some(n)
    } else {
        None
    }
}

/// Extracts an explicit page marker from a window title and returns `(title_without_marker, page)`.
/// Strictly avoids mistaking years or version numbers (`Annual_Report_2025.pdf`, `v2.3`) for pages.
fn strip_and_extract_title_page(title: &str) -> (String, Option<PdfPageInfo>) {
    // 1. Bracketed / parenthesized explicit tags: `[Page 3 of 12]`, `(第3页)`, `[3 / 24]`, `(2-3 / 24)`.
    for (open, close) in [('[', ']'), ('(', ')'), ('（', '）')] {
        let mut cursor = title.len();
        while let Some(end_rel) = title[..cursor].rfind(close) {
            let Some(start_rel) = title[..end_rel].rfind(open) else {
                break;
            };
            let inner = &title[start_rel + open.len_utf8()..end_rel];
            if let Some(info) = parse_page_core(inner, "window_title", false) {
                let mut rebuilt = String::new();
                rebuilt.push_str(title[..start_rel].trim_end_matches([' ', '-', '—']));
                let after = title[end_rel + close.len_utf8()..].trim();
                if !after.is_empty() {
                    if !rebuilt.is_empty() {
                        rebuilt.push(' ');
                    }
                    rebuilt.push_str(after);
                }
                return (rebuilt.trim().to_string(), Some(info));
            }
            cursor = start_rel;
        }
    }

    // 2. Trailing ` - Page 3 of 12` / ` - 第3页` segment.
    if let Some(sep_idx) = title.rfind(" - ") {
        let tail = title[sep_idx + 3..].trim();
        if let Some(info) = parse_page_core(tail, "window_title", false) {
            return (title[..sep_idx].trim().to_string(), Some(info));
        }
    }

    (title.to_string(), None)
}

/// Extracts `#page=N` from a browser PDF URL fragment (`file:///...pdf#page=7&zoom=100`).
pub fn extract_page_from_url_fragment(raw_url: &str) -> Option<PdfPageInfo> {
    let frag = raw_url.split('#').nth(1)?;
    for part in frag.split('&') {
        let Some((k, v)) = part.split_once('=') else {
            continue;
        };
        if matches!(k.trim().to_ascii_lowercase().as_str(), "page" | "p") {
            if let Some(page_num) = parse_page_u32(v.trim()) {
                return Some(PdfPageInfo {
                    current_page: page_num,
                    spread_end_page: None,
                    total_pages: None,
                    page_label: None,
                    source: "url_fragment".to_string(),
                });
            }
        }
    }
    None
}

/// Extracts initial page from PDF reader command line flags:
/// - SumatraPDF: `-page 7` or `-page=7`
/// - Acrobat / Foxit / PDF-XChange: `/A "page=7&zoom=100"` or `--page=7`
pub fn extract_page_from_cmdline(cmdline: &str) -> Option<PdfPageInfo> {
    let tokens = tokenize_cmdline(cmdline);
    let mut i = 0usize;
    while i < tokens.len() {
        let tok_lower = tokens[i].0.trim().to_ascii_lowercase();
        if matches!(tok_lower.as_str(), "-page" | "--page" | "/page") {
            if let Some((next, _)) = tokens.get(i + 1) {
                if let Some(p) = parse_page_u32(next) {
                    return Some(PdfPageInfo {
                        current_page: p,
                        spread_end_page: None,
                        total_pages: None,
                        page_label: None,
                        source: "cmdline".to_string(),
                    });
                }
            }
        } else if let Some(val) = tok_lower
            .strip_prefix("-page=")
            .or_else(|| tok_lower.strip_prefix("--page="))
        {
            if let Some(p) = parse_page_u32(val) {
                return Some(PdfPageInfo {
                    current_page: p,
                    spread_end_page: None,
                    total_pages: None,
                    page_label: None,
                    source: "cmdline".to_string(),
                });
            }
        } else if tok_lower == "/a" || tok_lower == "-a" {
            if let Some((next, _)) = tokens.get(i + 1) {
                for kv in next.split('&') {
                    if let Some((k, v)) = kv.split_once('=') {
                        if k.trim().eq_ignore_ascii_case("page") {
                            if let Some(p) = parse_page_u32(v.trim()) {
                                return Some(PdfPageInfo {
                                    current_page: p,
                                    spread_end_page: None,
                                    total_pages: None,
                                    page_label: None,
                                    source: "cmdline".to_string(),
                                });
                            }
                        }
                    }
                }
            }
        }
        i += 1;
    }
    None
}

fn resolve_pdf_page_info(
    uia_page_raw: Option<&str>,
    browser_url: Option<&str>,
    window_title: &str,
    cmdline: &str,
    ctx: &AdapterContext,
) -> Option<PdfPageInfo> {
    // 1. Live UIA page Edit / status indicator (most accurate after scrolling).
    if let Some(raw) = uia_page_raw {
        if let Some(info) = parse_pdf_page_hint_with_source(raw, "uia") {
            return Some(info);
        }
    }
    // 2. Primary element / ancestors carrying an explicit page label (e.g. `Page 3 of 12`).
    if let Some(ref el) = ctx.primary_element {
        for cand in [&el.name, &el.help_text, &el.value] {
            if let Some(info) = parse_page_core(cand, "uia", false) {
                return Some(info);
            }
        }
    }
    // 3. Browser URL `#page=N` fragment.
    if let Some(url) = browser_url {
        if let Some(info) = extract_page_from_url_fragment(url) {
            return Some(info);
        }
    }
    // 4. Window title explicit page tag.
    let (_, title_page) = strip_and_extract_title_page(&strip_invisible_chars(window_title));
    if title_page.is_some() {
        return title_page;
    }
    // 5. Cmdline `/A "page=N"` or `-page N` (lowest priority, initial open page).
    extract_page_from_cmdline(cmdline)
}

// ============================================================================
// Refined Capsule Display Name Formatting
// ============================================================================

/// Builds a concise, prefix-free capsule `display_name` (within 26 chars so downstream
/// `pick::generate_refined_display_name` never truncates away the page number!).
///
/// Examples:
/// - `("论文.pdf", Some(3))` -> `"论文.pdf·第3页"`
/// - `("report.pdf", Some(2..=3))` -> `"report.pdf·第2-3页"`
/// - `("report.pdf", None)` -> `"report.pdf"`
pub fn format_pdf_display_name(doc: &PdfDocumentInfo, page: Option<&PdfPageInfo>) -> String {
    let base = doc
        .file_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            doc.doc_title
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("PDF");

    let Some(page_info) = page else {
        return truncate_pdf_label(base, MAX_DISPLAY_NAME_CHARS);
    };

    let suffix = format!("·{}", page_info.format_short_cn());
    let suffix_chars = suffix.chars().count();
    let base_chars = base.chars().count();

    if base_chars + suffix_chars <= MAX_DISPLAY_NAME_CHARS {
        return format!("{base}{suffix}");
    }

    let budget = MAX_DISPLAY_NAME_CHARS.saturating_sub(suffix_chars).max(6);
    let shortened_base = truncate_pdf_label(base, budget);
    format!("{shortened_base}{suffix}")
}

fn truncate_pdf_label(label: &str, max_chars: usize) -> String {
    let char_count = label.chars().count();
    if char_count <= max_chars {
        return label.to_string();
    }
    // Preserve `.pdf` extension when truncating long filenames (e.g. `Very_Long_…pdf`).
    if label.to_ascii_lowercase().ends_with(".pdf") && max_chars >= 8 {
        let ext = &label[label.len() - 4..];
        let stem = &label[..label.len() - 4];
        let keep_stem = max_chars.saturating_sub(5); // 1 char for '…' + 4 chars for ".pdf"
        let prefix: String = stem.chars().take(keep_stem).collect();
        return format!("{prefix}…{ext}");
    }
    let keep = max_chars.saturating_sub(1);
    let prefix: String = label.chars().take(keep).collect();
    format!("{prefix}…")
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut it = s.chars();
    let collected: String = it.by_ref().take(max_chars).collect();
    if it.next().is_some() {
        format!("{collected}…")
    } else {
        collected
    }
}

// ============================================================================
// Dual-Column & Reading-Order OCR Layout Reconstruction
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LineColumnRole {
    Spanning,
    Left,
    Right,
}

/// Arranges raw `winrt_ocr::OcrLineItem` boxes into natural reading order, automatically detecting
/// two-column academic/magazine PDF layouts (including full-width headers/abstracts/footers
/// sandwiching a dual-column body) and merging same-row line fragments cleanly.
pub fn arrange_pdf_ocr_lines(lines: &[OcrLineItem], region_rect: ScreenRect) -> PdfTextLayout {
    let valid: Vec<OcrLineItem> = lines
        .iter()
        .filter(|l| !l.text.trim().is_empty() && l.rect.w > 0 && l.rect.h > 0)
        .cloned()
        .collect();

    if valid.is_empty() {
        return PdfTextLayout::default();
    }
    if valid.len() == 1 {
        let item = valid[0].clone();
        return PdfTextLayout {
            text: item.text.trim().to_string(),
            column_count: 1,
            ordered_lines: vec![item],
        };
    }

    let median_h = compute_median_height(&valid).max(8);
    let content_left = valid.iter().map(|l| l.rect.x).min().unwrap_or(region_rect.x);
    let content_right = valid
        .iter()
        .map(|l| l.rect.x.saturating_add(l.rect.w))
        .max()
        .unwrap_or(region_rect.x.saturating_add(region_rect.w));
    let content_w = (content_right - content_left).max(1);

    if let Some(split_x) = detect_dual_column_split(&valid, content_left, content_w, median_h) {
        let ordered = arrange_dual_column_bands(&valid, split_x, content_w, median_h);
        let text = join_column_paragraphs(&ordered, median_h);
        let flattened: Vec<OcrLineItem> = ordered.into_iter().flatten().collect();
        return PdfTextLayout {
            text,
            column_count: 2,
            ordered_lines: flattened,
        };
    }

    let merged_rows = merge_and_sort_single_column(&valid, median_h);
    let text = format_single_stream_paragraphs(&merged_rows, median_h);
    PdfTextLayout {
        text,
        column_count: 1,
        ordered_lines: merged_rows,
    }
}

fn compute_median_height(lines: &[OcrLineItem]) -> i32 {
    let mut hs: Vec<i32> = lines.iter().map(|l| l.rect.h.max(1)).collect();
    hs.sort_unstable();
    hs[hs.len() / 2]
}

/// Detects a vertical column gutter `split_x` separating a left column and right column.
/// Excludes wide spanning lines (such as full-width titles/captions) from blocking the gutter,
/// and enforces vertical overlap between left and right bands so single-column layouts with
/// right-aligned headers/dates never falsely split into two columns.
fn detect_dual_column_split(
    lines: &[OcrLineItem],
    content_left: i32,
    content_w: i32,
    median_h: i32,
) -> Option<i32> {
    if lines.len() < 3 || content_w < (median_h * 4).max(80) {
        return None;
    }

    let wide_threshold = ((content_w as f32) * 0.62).round() as i32;
    let narrow: Vec<&OcrLineItem> = lines
        .iter()
        .filter(|l| l.rect.w <= wide_threshold)
        .collect();
    if narrow.len() < 3 {
        return None;
    }

    let min_gutter = ((median_h as f32) * 0.6).round().max(12.0) as i32;
    let mid_min = content_left + ((content_w as f32) * 0.28).round() as i32;
    let mid_max = content_left + ((content_w as f32) * 0.72).round() as i32;
    let content_mid = content_left + content_w / 2;

    // Build candidate split x-coordinates from midpoints between narrow line edges.
    let mut intervals: Vec<(i32, i32)> = narrow
        .iter()
        .map(|l| (l.rect.x, l.rect.x.saturating_add(l.rect.w)))
        .collect();
    intervals.sort_unstable_by_key(|&(l, r)| (l, r));

    // Exact uncovered horizontal gaps in the union of narrow-line x-intervals.
    let mut merged: Vec<(i32, i32)> = Vec::new();
    for (l, r) in intervals {
        if let Some(last) = merged.last_mut() {
            if l <= last.1 {
                last.1 = last.1.max(r);
                continue;
            }
        }
        merged.push((l, r));
    }

    let mut candidate_splits: Vec<i32> = Vec::new();
    for win in merged.windows(2) {
        let gap_start = win[0].1;
        let gap_end = win[1].0;
        let gap_w = gap_end - gap_start;
        let mid = gap_start + gap_w / 2;
        if gap_w >= min_gutter && mid >= mid_min && mid <= mid_max {
            candidate_splits.push(mid);
        }
    }

    // Also probe grid points in `[mid_min, mid_max]` in case a single slightly wider line bridges
    // the exact interval union.
    let step = (content_w / 24).max(8);
    let mut probe_x = mid_min;
    while probe_x <= mid_max {
        candidate_splits.push(probe_x);
        probe_x += step;
    }

    let tol = (median_h / 4).clamp(2, 6);
    let mut best: Option<(i64, i32)> = None;

    for split_x in candidate_splits {
        let mut left_items: Vec<&OcrLineItem> = Vec::new();
        let mut right_items: Vec<&OcrLineItem> = Vec::new();
        let mut crossing = 0usize;

        for item in &narrow {
            let l = item.rect.x;
            let r = item.rect.x.saturating_add(item.rect.w);
            if r <= split_x + tol {
                left_items.push(item);
            } else if l >= split_x - tol {
                right_items.push(item);
            } else {
                crossing += 1;
            }
        }

        if left_items.is_empty() || right_items.is_empty() {
            continue;
        }
        if left_items.len() + right_items.len() < 3 {
            continue;
        }
        // Reject splits cut across by too many narrow lines.
        if crossing * 6 > narrow.len() {
            continue;
        }

        let max_left_r = left_items
            .iter()
            .map(|l| l.rect.x.saturating_add(l.rect.w))
            .max()
            .unwrap_or(split_x);
        let min_right_l = right_items
            .iter()
            .map(|l| l.rect.x)
            .min()
            .unwrap_or(split_x);
        let actual_gap = min_right_l - max_left_r;
        if actual_gap < min_gutter {
            continue;
        }

        // Require vertical overlap between left and right columns so top-right header + bottom-left
        // body in a single-column document is never misclassified as 2-column.
        let left_y0 = left_items.iter().map(|l| l.rect.y).min().unwrap_or(0);
        let left_y1 = left_items
            .iter()
            .map(|l| l.rect.y.saturating_add(l.rect.h))
            .max()
            .unwrap_or(0);
        let right_y0 = right_items.iter().map(|l| l.rect.y).min().unwrap_or(0);
        let right_y1 = right_items
            .iter()
            .map(|l| l.rect.y.saturating_add(l.rect.h))
            .max()
            .unwrap_or(0);
        let y_overlap = left_y1.min(right_y1) - left_y0.max(right_y0);
        if y_overlap <= 0 {
            continue;
        }

        // Count row-level vertical overlap pairs to distinguish real parallel columns from a single
        // stray right-aligned label.
        let mut parallel_pairs = 0usize;
        for li in &left_items {
            let lcy = li.rect.y + li.rect.h / 2;
            if right_items.iter().any(|ri| {
                let rcy = ri.rect.y + ri.rect.h / 2;
                (lcy - rcy).abs() <= median_h * 2
            }) {
                parallel_pairs += 1;
            }
        }
        if parallel_pairs == 0 {
            continue;
        }

        let center_penalty = (split_x - content_mid).abs() as i64;
        let score = (actual_gap as i64) * 100
            + (parallel_pairs as i64) * 200
            - (crossing as i64) * 500
            - center_penalty;
        let refined_split = max_left_r + actual_gap / 2;

        if best.is_none_or(|(best_score, _)| score > best_score) {
            best = Some((score, refined_split));
        }
    }

    best.map(|(_, sx)| sx)
}

/// Partitions lines into vertical bands separated by full-width spanning lines (titles, abstracts,
/// captions, footers). Within each dual-column band, emits all Left column lines top-to-bottom
/// followed by all Right column lines top-to-bottom.
fn arrange_dual_column_bands(
    lines: &[OcrLineItem],
    split_x: i32,
    content_w: i32,
    median_h: i32,
) -> Vec<Vec<OcrLineItem>> {
    let wide_threshold = ((content_w as f32) * 0.62).round() as i32;
    let tol = (median_h / 4).clamp(2, 6);

    let mut spanning: Vec<OcrLineItem> = Vec::new();
    let mut left_all: Vec<OcrLineItem> = Vec::new();
    let mut right_all: Vec<OcrLineItem> = Vec::new();

    for item in lines {
        let l = item.rect.x;
        let r = item.rect.x.saturating_add(item.rect.w);
        let role = if item.rect.w > wide_threshold || (l < split_x - tol && r > split_x + tol) {
            LineColumnRole::Spanning
        } else if l + item.rect.w / 2 < split_x {
            LineColumnRole::Left
        } else {
            LineColumnRole::Right
        };
        match role {
            LineColumnRole::Spanning => spanning.push(item.clone()),
            LineColumnRole::Left => left_all.push(item.clone()),
            LineColumnRole::Right => right_all.push(item.clone()),
        }
    }

    let merged_spanning = merge_and_sort_single_column(&spanning, median_h);
    let mut sections: Vec<Vec<OcrLineItem>> = Vec::new();
    let mut band_start_y = i32::MIN;

    for sp in &merged_spanning {
        let sp_center_y = sp.rect.y + sp.rect.h / 2;
        push_band_columns(
            &left_all,
            &right_all,
            band_start_y,
            sp_center_y,
            median_h,
            &mut sections,
        );
        sections.push(vec![sp.clone()]);
        band_start_y = sp_center_y;
    }

    push_band_columns(
        &left_all,
        &right_all,
        band_start_y,
        i32::MAX,
        median_h,
        &mut sections,
    );

    sections
}

fn push_band_columns(
    left_all: &[OcrLineItem],
    right_all: &[OcrLineItem],
    y_min_excl: i32,
    y_max_incl: i32,
    median_h: i32,
    out_sections: &mut Vec<Vec<OcrLineItem>>,
) {
    let in_band = |item: &OcrLineItem| -> bool {
        let cy = item.rect.y + item.rect.h / 2;
        cy > y_min_excl && cy <= y_max_incl
    };

    let left_band: Vec<OcrLineItem> = left_all.iter().filter(|l| in_band(l)).cloned().collect();
    let right_band: Vec<OcrLineItem> = right_all.iter().filter(|l| in_band(l)).cloned().collect();

    if !left_band.is_empty() {
        out_sections.push(merge_and_sort_single_column(&left_band, median_h));
    }
    if !right_band.is_empty() {
        out_sections.push(merge_and_sort_single_column(&right_band, median_h));
    }
}

/// Groups fragments lying on the same visual row (`|cy_a - cy_b| <= max(4, 0.45 * median_h)`),
/// orders fragments left-to-right within each row, joins them with CJK/ASCII-aware spacing,
/// and returns rows sorted top-to-bottom.
fn merge_and_sort_single_column(lines: &[OcrLineItem], median_h: i32) -> Vec<OcrLineItem> {
    if lines.is_empty() {
        return Vec::new();
    }
    let mut sorted = lines.to_vec();
    sorted.sort_by_key(|l| (l.rect.y + l.rect.h / 2, l.rect.x));

    let row_tol = ((median_h as f32) * 0.45).round().max(4.0) as i32;
    let mut rows: Vec<Vec<OcrLineItem>> = Vec::new();

    for item in sorted {
        let cy = item.rect.y + item.rect.h / 2;
        let placed = if let Some(last_row) = rows.last_mut() {
            let avg_cy: i32 = last_row
                .iter()
                .map(|r| r.rect.y + r.rect.h / 2)
                .sum::<i32>()
                / (last_row.len() as i32);
            if (cy - avg_cy).abs() <= row_tol {
                last_row.push(item.clone());
                true
            } else {
                false
            }
        } else {
            false
        };
        if !placed {
            rows.push(vec![item]);
        }
    }

    let mut merged = Vec::with_capacity(rows.len());
    for mut row in rows {
        row.sort_by_key(|l| l.rect.x);
        if row.len() == 1 {
            if let Some(mut single) = row.pop() {
                single.text = single.text.trim().to_string();
                merged.push(single);
            }
            continue;
        }
        let parts: Vec<&str> = row.iter().map(|r| r.text.trim()).collect();
        let text = winrt_ocr::join_ocr_words(&parts);
        let min_x = row.iter().map(|r| r.rect.x).min().unwrap_or(0);
        let min_y = row.iter().map(|r| r.rect.y).min().unwrap_or(0);
        let max_x = row
            .iter()
            .map(|r| r.rect.x.saturating_add(r.rect.w))
            .max()
            .unwrap_or(min_x);
        let max_y = row
            .iter()
            .map(|r| r.rect.y.saturating_add(r.rect.h))
            .max()
            .unwrap_or(min_y);
        merged.push(OcrLineItem {
            text,
            rect: ScreenRect {
                x: min_x,
                y: min_y,
                w: (max_x - min_x).max(1),
                h: (max_y - min_y).max(1),
            },
        });
    }
    merged.sort_by_key(|l| (l.rect.y, l.rect.x));
    merged
}

fn format_single_stream_paragraphs(lines: &[OcrLineItem], median_h: i32) -> String {
    if lines.is_empty() {
        return String::new();
    }
    let para_gap = ((median_h as f32) * 0.9).round().max(8.0) as i32;
    let mut out = String::new();
    for (idx, line) in lines.iter().enumerate() {
        let t = line.text.trim();
        if t.is_empty() {
            continue;
        }
        if idx > 0 && !out.is_empty() {
            let prev = &lines[idx - 1];
            let gap = line.rect.y - prev.rect.y.saturating_add(prev.rect.h);
            if gap > para_gap {
                out.push_str("\n\n");
            } else {
                out.push('\n');
            }
        }
        out.push_str(t);
    }
    out
}

fn join_column_paragraphs(sections: &[Vec<OcrLineItem>], median_h: i32) -> String {
    sections
        .iter()
        .map(|sec| format_single_stream_paragraphs(sec, median_h))
        .filter(|s| !s.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

// ============================================================================
// Context & Budgeted UIA Metadata Probes (Strictly Read-Only & Timeout-Bounded)
// ============================================================================

#[derive(Debug, Default)]
struct PdfUiaProbe {
    browser_url: Option<String>,
    page_raw: Option<String>,
    doc_name: Option<String>,
    doc_rect: Option<ScreenRect>,
}

fn extract_uia_doc_hint_from_context(ctx: &AdapterContext) -> Option<String> {
    if let Some(ref el) = ctx.primary_element {
        if string_looks_like_pdf_doc(&el.name) {
            return Some(el.name.trim().to_string());
        }
        for anc in &el.ancestors {
            if let Some(name) = extract_quoted_field(anc, "name") {
                if string_looks_like_pdf_doc(name) {
                    return Some(name.to_string());
                }
            }
        }
    }
    for el in &ctx.elements {
        if string_looks_like_pdf_doc(&el.name) {
            return Some(el.name.trim().to_string());
        }
    }
    None
}

fn extract_url_hint_from_context(ctx: &AdapterContext) -> Option<String> {
    if let Some(ref el) = ctx.primary_element {
        for cand in [&el.value, &el.name, &el.help_text] {
            let t = cand.trim();
            if looks_like_full_url(t) {
                return Some(t.to_string());
            }
        }
    }
    None
}

fn extract_quoted_field<'a>(entry: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("{key}=\"");
    let rest = entry.split(&needle).nth(1)?;
    let (val, _) = rest.split_once('"')?;
    let trimmed = val.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

#[cfg(target_os = "windows")]
struct ComMtaGuard(bool);

#[cfg(target_os = "windows")]
impl ComMtaGuard {
    fn init() -> Self {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        Self(hr.is_ok())
    }
}

#[cfg(target_os = "windows")]
impl Drop for ComMtaGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                windows::Win32::System::Com::CoUninitialize();
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn create_pdf_budgeted_uia() -> Option<(uiautomation::UIAutomation, ComMtaGuard)> {
    use windows::core::Interface;
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, CUIAutomation8, ConnectionRecoveryBehaviorOptions_Enabled, IUIAutomation,
        IUIAutomation6,
    };

    let com = ComMtaGuard::init();
    let automation: IUIAutomation = unsafe {
        CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
            .or_else(|_| CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER))
            .ok()?
    };
    if let Ok(auto6) = automation.cast::<IUIAutomation6>() {
        unsafe {
            let _ = auto6.SetConnectionRecoveryBehavior(ConnectionRecoveryBehaviorOptions_Enabled);
            let _ = auto6.SetConnectionTimeout(PDF_UIA_TIMEOUT_MS);
            let _ = auto6.SetTransactionTimeout(PDF_UIA_TIMEOUT_MS);
        }
    }
    Some((uiautomation::UIAutomation::from(automation), com))
}

#[cfg(target_os = "windows")]
fn probe_pdf_uia_metadata(hwnd: isize, pid: u32, is_browser: bool) -> PdfUiaProbe {
    use uiautomation::types::{ControlType, Handle as UiaHandle, TreeScope, UIProperty};

    let mut out = PdfUiaProbe::default();
    if hwnd == 0 || (pid != 0 && crate::pick::uia_fast::is_uia_forbidden_for_pid(pid)) {
        return out;
    }

    let started = Instant::now();
    let Some((automation, _com)) = create_pdf_budgeted_uia() else {
        return out;
    };
    let Ok(root) = automation.element_from_handle(UiaHandle::from(hwnd)) else {
        return out;
    };
    let walker = automation.get_control_view_walker().ok();

    // 1. Scan Edit controls once for BOTH browser address bar URL and PDF page number field.
    if let Ok(edit_cond) = automation.create_property_condition(
        UIProperty::ControlType,
        (ControlType::Edit as i32).into(),
        None,
    ) {
        if let Ok(edits) = root.find_all(TreeScope::Descendants, &edit_cond) {
            for ed in edits.into_iter().take(24) {
                if started.elapsed().as_millis() as u64 >= PDF_UIA_WALL_BUDGET_MS {
                    break;
                }
                let name_lower = ed.get_name().unwrap_or_default().to_ascii_lowercase();
                let aid_lower = ed
                    .get_automation_id()
                    .unwrap_or_default()
                    .to_ascii_lowercase();

                if is_browser && out.browser_url.is_none() {
                    let looks_like_addr = name_lower.contains("address")
                        || name_lower.contains("地址")
                        || name_lower.contains("search or enter")
                        || aid_lower.contains("address")
                        || aid_lower.contains("urlbar")
                        || aid_lower.contains("omnibox");
                    if let Ok(v) = ed.get_property_value(UIProperty::ValueValue) {
                        let val = crate::pick::clean_uia_variant_string(&v.to_string());
                        if !val.is_empty()
                            && (looks_like_addr
                                || val.starts_with("http://")
                                || val.starts_with("https://")
                                || val.starts_with("file:///")
                                || val.starts_with("chrome-extension://"))
                        {
                            out.browser_url = Some(val);
                            if out.page_raw.is_some() {
                                break;
                            }
                            continue;
                        }
                    }
                }

                if out.page_raw.is_none()
                    && (name_lower.contains("page")
                        || name_lower.contains("页")
                        || aid_lower.contains("page"))
                {
                    if let Ok(v) = ed.get_property_value(UIProperty::ValueValue) {
                        let mut val = crate::pick::clean_uia_variant_string(&v.to_string());
                        if !val.is_empty() && val.len() <= 32 {
                            // If Edit only holds current page (e.g. `"3"`), inspect the immediate
                            // next sibling for `"/ 24"` / `"of 24"` / `"共 24 页"`.
                            if !val.contains('/') && !val.to_ascii_lowercase().contains(" of ") {
                                if let Some(ref w) = walker {
                                    if let Ok(next_sib) = w.get_next_sibling(&ed) {
                                        let sib_txt = next_sib.get_name().unwrap_or_default();
                                        let sib_trim = sib_txt.trim();
                                        if (sib_trim.starts_with('/')
                                            || sib_trim.to_ascii_lowercase().starts_with("of ")
                                            || sib_trim.contains('共'))
                                            && sib_trim.len() <= 20
                                        {
                                            val = format!("{val} {sib_trim}");
                                        }
                                    }
                                }
                            }
                            out.page_raw = Some(val);
                            if !is_browser || out.browser_url.is_some() {
                                break;
                            }
                        }
                    }
                }
            }
        }
    }

    // 2. Quick Document control check for active PDF document name & viewport rect.
    if (started.elapsed().as_millis() as u64) < PDF_UIA_WALL_BUDGET_MS {
        if let Ok(doc_cond) = automation.create_property_condition(
            UIProperty::ControlType,
            (ControlType::Document as i32).into(),
            None,
        ) {
            if let Ok(doc_el) = root.find_first(TreeScope::Descendants, &doc_cond) {
                let dname = doc_el.get_name().unwrap_or_default().trim().to_string();
                if !dname.is_empty() {
                    out.doc_name = Some(dname);
                }
                if let Ok(rc) = doc_el.get_bounding_rectangle() {
                    let w = rc.get_right() - rc.get_left();
                    let h = rc.get_bottom() - rc.get_top();
                    if w > 16 && h > 16 {
                        out.doc_rect = Some(ScreenRect {
                            x: rc.get_left(),
                            y: rc.get_top(),
                            w,
                            h,
                        });
                    }
                }
            }
        }
    }

    out
}

#[cfg(not(target_os = "windows"))]
fn probe_pdf_uia_metadata(_hwnd: isize, _pid: u32, _is_browser: bool) -> PdfUiaProbe {
    PdfUiaProbe::default()
}

#[cfg(target_os = "windows")]
fn query_hwnd_screen_rect(hwnd: isize) -> Option<ScreenRect> {
    use std::ffi::c_void;
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

    if hwnd == 0 {
        return None;
    }
    let mut rc = RECT::default();
    let ok = unsafe { GetWindowRect(HWND(hwnd as *mut c_void), &mut rc).is_ok() };
    if !ok {
        return None;
    }
    let w = rc.right - rc.left;
    let h = rc.bottom - rc.top;
    if w > 0 && h > 0 {
        Some(ScreenRect {
            x: rc.left,
            y: rc.top,
            w,
            h,
        })
    } else {
        None
    }
}

#[cfg(not(target_os = "windows"))]
fn query_hwnd_screen_rect(_hwnd: isize) -> Option<ScreenRect> {
    None
}

// ============================================================================
// Unit Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pick::process::ProcessMetadata;
    use crate::pick::UiaElementInfo;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_ctx(exe: &str, title: &str, cmdline: &str) -> AdapterContext {
        AdapterContext {
            hwnd: 0,
            window_title: title.to_string(),
            window_class: String::new(),
            proc_meta: ProcessMetadata {
                pid: 4242,
                exe_name: exe.to_string(),
                cmdline: cmdline.to_string(),
                ..ProcessMetadata::default()
            },
            ..AdapterContext::default()
        }
    }

    fn make_line(text: &str, x: i32, y: i32, w: i32, h: i32) -> OcrLineItem {
        OcrLineItem {
            text: text.to_string(),
            rect: ScreenRect { x, y, w, h },
        }
    }

    #[test]
    fn detects_all_five_pdf_reader_families_and_rejects_non_pdf_false_positives() {
        // 1. Acrobat / Acrobat Reader
        assert_eq!(
            detect_pdf_reader(
                "Acrobat.exe",
                "论文.pdf - Adobe Acrobat Pro (64-bit)",
                "",
                None,
                None
            ),
            Some(PdfReaderKind::Acrobat)
        );
        assert_eq!(
            detect_pdf_reader("AcroRd32.exe", "Adobe Acrobat Reader", "", None, None),
            Some(PdfReaderKind::Acrobat)
        );

        // 2. SumatraPDF
        assert_eq!(
            detect_pdf_reader(
                "SumatraPDF.exe",
                "Attention Is All You Need.pdf - SumatraPDF",
                "",
                None,
                None
            ),
            Some(PdfReaderKind::SumatraPdf)
        );
        assert_eq!(
            detect_pdf_reader(
                "SumatraPDF-prerelease.exe",
                "spec.pdf - SumatraPDF",
                "",
                None,
                None
            ),
            Some(PdfReaderKind::SumatraPdf)
        );

        // 3. Foxit
        assert_eq!(
            detect_pdf_reader(
                "FoxitPDFReader.exe",
                "合同.pdf - 福昕PDF阅读器",
                "",
                None,
                None
            ),
            Some(PdfReaderKind::Foxit)
        );
        assert_eq!(
            detect_pdf_reader("FoxitReader.exe", "spec.pdf - Foxit Reader", "", None, None),
            Some(PdfReaderKind::Foxit)
        );
        assert_eq!(
            detect_pdf_reader(
                "FoxitPDFEditor.exe",
                "plan.pdf - Foxit PDF Editor",
                "",
                None,
                None
            ),
            Some(PdfReaderKind::Foxit)
        );

        // 4. PDF-XChange
        assert_eq!(
            detect_pdf_reader(
                "PDFXEdit.exe",
                "manual.pdf - PDF-XChange Editor",
                "",
                None,
                None
            ),
            Some(PdfReaderKind::PdfXChange)
        );
        assert_eq!(
            detect_pdf_reader(
                "PDFXCview.exe",
                "manual.pdf - PDF-XChange Viewer",
                "",
                None,
                None
            ),
            Some(PdfReaderKind::PdfXChange)
        );

        // 5. Browser built-in PDF viewers (Edge with U+200B, Chrome, Firefox)
        assert_eq!(
            detect_pdf_reader(
                "msedge.exe",
                "论文.pdf 和另外 2 个页面 - 个人 - Microsoft\u{200b} Edge",
                "",
                None,
                None
            ),
            Some(PdfReaderKind::BrowserPdf)
        );
        assert_eq!(
            detect_pdf_reader(
                "chrome.exe",
                "Attention Is All You Need - Google Chrome",
                "",
                Some("https://arxiv.org/pdf/1706.03762.pdf#page=3"),
                None
            ),
            Some(PdfReaderKind::BrowserPdf)
        );
        assert_eq!(
            detect_pdf_reader(
                "msedge.exe",
                "Quarterly Report - Microsoft Edge",
                "",
                Some("file:///D:/Docs/%E8%AE%BA%E6%96%87.pdf#page=5"),
                None
            ),
            Some(PdfReaderKind::BrowserPdf)
        );
        assert_eq!(
            detect_pdf_reader(
                "firefox.exe",
                "architecture.pdf — Mozilla Firefox",
                "",
                None,
                None
            ),
            Some(PdfReaderKind::BrowserPdf)
        );

        // False-positive rejections
        assert_eq!(
            detect_pdf_reader(
                "chrome.exe",
                "how to convert .pdf to word - Google Search - Google Chrome",
                "",
                Some("https://www.google.com/search?q=how+to+convert+.pdf+to+word"),
                None
            ),
            None
        );
        assert_eq!(
            detect_pdf_reader(
                "msedge.exe",
                "report.pdf - Bing - Microsoft Edge",
                "",
                None,
                None
            ),
            None
        );
        assert_eq!(
            detect_pdf_reader("explorer.exe", "report.pdf", "", None, None),
            None
        );
        assert_eq!(
            detect_pdf_reader(
                "windowsterminal.exe",
                "pwsh - cat report.pdf",
                "pwsh.exe report.pdf",
                None,
                None
            ),
            None
        );
    }

    #[test]
    fn cross_matches_cmdline_title_uia_and_browser_file_url_paths() {
        // 1. Exact cross-match with multi-file cmdline (active tab is the second PDF)
        let doc = resolve_pdf_document_info(
            "sumatrapdf.exe",
            "second_paper.pdf - SumatraPDF",
            r#""C:\Program Files\SumatraPDF\SumatraPDF.exe" "D:\Papers\first.pdf" "E:\Archive\second_paper.pdf""#,
            None,
            None,
            Some("second_paper.pdf"),
        );
        assert_eq!(
            doc.file_path.as_deref(),
            Some(r"E:\Archive\second_paper.pdf")
        );
        assert_eq!(doc.file_name.as_deref(), Some("second_paper.pdf"));
        assert_eq!(doc.path_source, "cmdline_match");
        assert!(!doc.cmdline_mismatched);

        // 2. Internal PDF metadata title (no `.pdf` in title) + single cmdline path -> trust cmdline
        let meta_doc = resolve_pdf_document_info(
            "acrobat.exe",
            "Attention Is All You Need - Adobe Acrobat Reader (64-bit)",
            r#""C:\Program Files\Adobe\Acrobat DC\Acrobat\Acrobat.exe" /A "page=3" "D:\Papers\1706.03762.pdf""#,
            None,
            None,
            None,
        );
        assert_eq!(
            meta_doc.file_path.as_deref(),
            Some(r"D:\Papers\1706.03762.pdf")
        );
        assert_eq!(meta_doc.file_name.as_deref(), Some("1706.03762.pdf"));

        // 3. Mismatched active tab vs cmdline -> refuses wrong cmdline path unless sibling exists
        let mismatch = resolve_pdf_document_info(
            "foxitpdfreader.exe",
            "other_doc.pdf - Foxit PDF Reader",
            r#""C:\Foxit\FoxitPDFReader.exe" "Z:\NonExistentDir\first_doc.pdf""#,
            None,
            None,
            None,
        );
        assert!(mismatch.file_path.is_none());
        assert_eq!(mismatch.file_name.as_deref(), Some("other_doc.pdf"));
        assert!(mismatch.cmdline_mismatched);

        // 4. Sibling resolution on real temp directory when user opened a 2nd PDF from same folder
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let tmp_dir = std::env::temp_dir().join(format!("atp-m4-pdf-test-{unique}"));
        fs::create_dir_all(&tmp_dir).unwrap();
        let first_pdf = tmp_dir.join("chapter1.pdf");
        let second_pdf = tmp_dir.join("chapter2.pdf");
        fs::write(&first_pdf, b"%PDF-1.7\n").unwrap();
        fs::write(&second_pdf, b"%PDF-1.7\n").unwrap();
        let cmd = format!(r#""C:\SumatraPDF.exe" "{}""#, first_pdf.display());
        let sib_doc = resolve_pdf_document_info(
            "sumatrapdf.exe",
            "chapter2.pdf - SumatraPDF",
            &cmd,
            None,
            None,
            None,
        );
        assert_eq!(
            sib_doc.file_path.as_deref(),
            Some(second_pdf.to_string_lossy().as_ref())
        );
        assert_eq!(sib_doc.path_source, "cmdline_sibling");
        let _ = fs::remove_dir_all(&tmp_dir);

        // 5. Browser `file:///` URL with UTF-8 percent-encoding (Chinese + spaces) + fragment
        let browser_doc = resolve_pdf_document_info(
            "msedge.exe",
            "论文 2026.pdf - 个人 - Microsoft\u{200b} Edge",
            r#""C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe""#,
            None,
            Some("file:///D:/Papers/%E8%AE%BA%E6%96%87%202026.pdf#page=7"),
            None,
        );
        assert_eq!(
            browser_doc.file_path.as_deref(),
            Some(r"D:\Papers\论文 2026.pdf")
        );
        assert_eq!(browser_doc.file_name.as_deref(), Some("论文 2026.pdf"));
        assert_eq!(browser_doc.path_source, "url_file");

        // 6. Full path directly inside SumatraPDF window title
        let title_path_doc = resolve_pdf_document_info(
            "sumatrapdf.exe",
            r"D:\Work\Specs\design_v3.pdf - SumatraPDF 3.5.2",
            "",
            None,
            None,
            None,
        );
        assert_eq!(
            title_path_doc.file_path.as_deref(),
            Some(r"D:\Work\Specs\design_v3.pdf")
        );
        assert_eq!(title_path_doc.path_source, "title_path");

        // 7. Relative cmdline path resolved via `cwd`
        let rel_doc = resolve_pdf_document_info(
            "sumatrapdf.exe",
            "report.pdf - SumatraPDF",
            r#"SumatraPDF.exe docs\report.pdf"#,
            Some(r"D:\Workspace"),
            None,
            None,
        );
        assert_eq!(
            rel_doc.file_path.as_deref(),
            Some(r"D:\Workspace\docs\report.pdf")
        );
    }

    #[test]
    fn parses_single_and_dual_column_page_formats_and_avoids_year_false_positives() {
        // Single page formats
        let p1 = parse_pdf_page_hint("3").unwrap();
        assert_eq!(p1.current_page, 3);
        assert_eq!(p1.spread_end_page, None);
        assert_eq!(p1.total_pages, None);
        assert_eq!(p1.format_short_cn(), "第3页");

        let p2 = parse_pdf_page_hint("3 / 24").unwrap();
        assert_eq!(p2.current_page, 3);
        assert_eq!(p2.total_pages, Some(24));
        assert_eq!(p2.format_detail(), "3 / 24");

        let p3 = parse_pdf_page_hint("Page 12 of 48").unwrap();
        assert_eq!(p3.current_page, 12);
        assert_eq!(p3.total_pages, Some(48));

        let p4 = parse_pdf_page_hint("第 5 页 / 共 30 页").unwrap();
        assert_eq!(p4.current_page, 5);
        assert_eq!(p4.total_pages, Some(30));

        // Dual-page / facing spread formats
        let s1 = parse_pdf_page_hint("2-3 / 24").unwrap();
        assert_eq!(s1.current_page, 2);
        assert_eq!(s1.spread_end_page, Some(3));
        assert_eq!(s1.total_pages, Some(24));
        assert_eq!(s1.format_short_cn(), "第2-3页");
        assert_eq!(s1.format_detail(), "2-3 / 24");

        let s2 = parse_pdf_page_hint("Pages 4–5 of 32").unwrap();
        assert_eq!(s2.current_page, 4);
        assert_eq!(s2.spread_end_page, Some(5));
        assert_eq!(s2.total_pages, Some(32));

        let s3 = parse_pdf_page_hint("第 6、7 页，共 20 页").unwrap();
        assert_eq!(s3.current_page, 6);
        assert_eq!(s3.spread_end_page, Some(7));
        assert_eq!(s3.total_pages, Some(20));

        // Logical + physical Acrobat notation
        let logi = parse_pdf_page_hint("iii (3 of 24)").unwrap();
        assert_eq!(logi.current_page, 3);
        assert_eq!(logi.total_pages, Some(24));
        assert_eq!(logi.page_label.as_deref(), Some("iii"));
        assert_eq!(logi.format_detail(), "iii (3 / 24)");

        // URL fragment & cmdline flags
        let url_p =
            extract_page_from_url_fragment("file:///D:/paper.pdf#page=7&zoom=125").unwrap();
        assert_eq!(url_p.current_page, 7);
        assert_eq!(url_p.source, "url_fragment");

        let cmd_sumatra =
            extract_page_from_cmdline(r#""SumatraPDF.exe" -page 9 "D:\paper.pdf""#).unwrap();
        assert_eq!(cmd_sumatra.current_page, 9);

        let cmd_acrobat =
            extract_page_from_cmdline(r#""Acrobat.exe" /A "zoom=100&page=14" "D:\paper.pdf""#)
                .unwrap();
        assert_eq!(cmd_acrobat.current_page, 14);

        // Window title page extraction vs year non-match
        let (clean_t, tp) = strip_and_extract_title_page("manual.pdf [Page 3 of 12]");
        assert_eq!(clean_t, "manual.pdf");
        assert_eq!(tp.as_ref().map(|p| p.current_page), Some(3));
        assert_eq!(tp.as_ref().and_then(|p| p.total_pages), Some(12));

        let (year_t, no_p) = strip_and_extract_title_page("Annual_Report_2025.pdf");
        assert_eq!(year_t, "Annual_Report_2025.pdf");
        assert!(no_p.is_none());

        // Invalid page > total rejected
        assert!(parse_pdf_page_hint("30 / 12").is_none());
        assert!(parse_pdf_page_hint("2020-2026 / 3000").is_none());
    }

    #[test]
    fn arranges_dual_column_ocr_lines_with_spanning_header_and_footer_in_reading_order() {
        let region = ScreenRect {
            x: 40,
            y: 20,
            w: 620,
            h: 320,
        };
        // Intentionally interleaved top-to-bottom order (how WinRT OCR returns lines on 2-col PDFs).
        let interleaved = vec![
            make_line("Attention Is All You Need", 80, 30, 520, 24),
            make_line("1. Introduction", 60, 80, 140, 18),
            make_line("3. Model Architecture", 370, 82, 180, 18),
            make_line("Recurrent models typically", 60, 108, 240, 18),
            make_line("Most competitive neural", 370, 110, 230, 18),
            make_line("factor computation along.", 60, 136, 230, 18),
            make_line("sequence transduction.", 370, 138, 225, 18),
            make_line("Figure 1: The Transformer model architecture.", 80, 220, 510, 18),
        ];

        let layout = arrange_pdf_ocr_lines(&interleaved, region);
        assert_eq!(layout.column_count, 2);

        let texts: Vec<&str> = layout
            .ordered_lines
            .iter()
            .map(|l| l.text.as_str())
            .collect();
        assert_eq!(
            texts,
            vec![
                "Attention Is All You Need",
                "1. Introduction",
                "Recurrent models typically",
                "factor computation along.",
                "3. Model Architecture",
                "Most competitive neural",
                "sequence transduction.",
                "Figure 1: The Transformer model architecture.",
            ]
        );
        assert!(layout.text.find("factor computation along.").unwrap()
            < layout.text.find("3. Model Architecture").unwrap());
        assert!(layout.text.find("sequence transduction.").unwrap()
            < layout.text.find("Figure 1:").unwrap());
    }

    #[test]
    fn keeps_single_column_layout_and_merges_same_row_fragments_cleanly() {
        let region = ScreenRect {
            x: 50,
            y: 40,
            w: 540,
            h: 220,
        };
        // Single-column letter with a top-right date (no vertical overlap with body -> must stay 1-col)
        // plus two fragments on the same visual row.
        let lines = vec![
            make_line("2026-04-01", 440, 50, 120, 18),
            make_line("第一段", 60, 95, 70, 18),
            make_line("中文摘要内容", 136, 96, 140, 18),
            make_line("Full width continuation line of the first paragraph.", 60, 120, 480, 18),
            make_line("Second paragraph after gap.", 60, 170, 260, 18),
        ];

        let layout = arrange_pdf_ocr_lines(&lines, region);
        assert_eq!(layout.column_count, 1);
        assert_eq!(layout.ordered_lines.len(), 4);
        assert_eq!(layout.ordered_lines[0].text, "2026-04-01");
        // CJK fragments on the same baseline merge without artificial space.
        assert_eq!(layout.ordered_lines[1].text, "第一段中文摘要内容");
        assert!(layout.text.contains("first paragraph.\n\nSecond paragraph"));
    }

    #[test]
    fn formats_refined_display_name_preserving_page_suffix() {
        let doc_short = PdfDocumentInfo {
            file_name: Some("论文.pdf".to_string()),
            ..Default::default()
        };
        let page3 = parse_pdf_page_hint("3 / 18").unwrap();
        assert_eq!(format_pdf_display_name(&doc_short, Some(&page3)), "论文.pdf·第3页");
        assert_eq!(format_pdf_display_name(&doc_short, None), "论文.pdf");

        let spread = parse_pdf_page_hint("2-3 / 18").unwrap();
        assert_eq!(
            format_pdf_display_name(&doc_short, Some(&spread)),
            "论文.pdf·第2-3页"
        );

        let doc_long = PdfDocumentInfo {
            file_name: Some("Very_Long_Academic_Research_Paper_2026_Final.pdf".to_string()),
            ..Default::default()
        };
        let page12 = parse_pdf_page_hint("12 / 64").unwrap();
        let dn = format_pdf_display_name(&doc_long, Some(&page12));
        assert!(dn.chars().count() <= MAX_DISPLAY_NAME_CHARS);
        assert!(dn.ends_with(".pdf·第12页"), "unexpected display_name: {dn}");
    }

    #[test]
    fn ocr_unavailable_timeout_and_success_all_preserve_path_page_display_name_and_geometry() {
        let bbox = ScreenRect {
            x: 120,
            y: 180,
            w: 580,
            h: 260,
        };
        let mut ctx = make_ctx(
            "sumatrapdf.exe",
            "论文.pdf - SumatraPDF",
            r#""C:\Program Files\SumatraPDF\SumatraPDF.exe" -page 3 "D:\Papers\论文.pdf""#,
        );
        ctx.selection_bbox = Some(bbox);
        ctx.gesture = PickGestureKind::Box;

        // 1. OCR EngineUnavailable -> graceful degradation (no panic, path + page + display_name + geometry intact)
        let unavailable = OcrResult {
            region_index: 0,
            rect: bbox,
            text: String::new(),
            lines: Vec::new(),
            status: OcrStatus::EngineUnavailable,
            elapsed_ms: 2,
            error: Some("WinRT OcrEngine unavailable: missing language pack".to_string()),
        };
        let res_unavail =
            build_pdf_fallback_result_from_ocr(&ctx, bbox, &unavailable, None, None, Some("3 / 15"))
                .expect("must still return PDF fallback result when OCR unavailable");
        assert_eq!(res_unavail.ocr_status, PdfOcrFallbackStatus::EngineUnavailable);
        assert_eq!(res_unavail.document.file_path.as_deref(), Some(r"D:\Papers\论文.pdf"));
        assert_eq!(res_unavail.page.as_ref().map(|p| p.current_page), Some(3));
        assert_eq!(res_unavail.display_name, "论文.pdf·第3页");
        assert_eq!(res_unavail.geometry, CapturedGeometry::Rect { rect: bbox });
        assert_eq!(
            res_unavail.adapter_output.display_name.as_deref(),
            Some("论文.pdf·第3页")
        );
        assert_eq!(
            res_unavail.adapter_output.geometry,
            Some(CapturedGeometry::Rect { rect: bbox })
        );
        assert!(res_unavail
            .adapter_output
            .lines
            .iter()
            .any(|l| l.contains("pdf_path: D:\\Papers\\论文.pdf")));
        assert!(res_unavail
            .adapter_output
            .lines
            .iter()
            .any(|l| l.contains("pdf_page: 3 / 15")));
        assert!(res_unavail
            .adapter_output
            .lines
            .iter()
            .any(|l| l.contains("engine_unavailable")));

        // 2. OCR Timeout -> graceful degradation
        let timed_out = OcrResult {
            region_index: 0,
            rect: bbox,
            text: String::new(),
            lines: Vec::new(),
            status: OcrStatus::Timeout,
            elapsed_ms: 900,
            error: Some("OCR timed out after 900ms".to_string()),
        };
        let res_to =
            build_pdf_fallback_result_from_ocr(&ctx, bbox, &timed_out, None, None, None)
                .expect("must still return PDF fallback result on OCR timeout");
        assert_eq!(res_to.ocr_status, PdfOcrFallbackStatus::Timeout);
        assert_eq!(res_to.page.as_ref().map(|p| p.current_page), Some(3)); // falls back to cmdline `-page 3`
        assert_eq!(res_to.display_name, "论文.pdf·第3页");
        assert_eq!(res_to.geometry, CapturedGeometry::Rect { rect: bbox });

        // 3. Direct RGBA entrypoint with `timeout_ms = 0` degrades cleanly without panicking
        let blank_rgba = vec![255u8; 64 * 64 * 4];
        let res_zero_to = extract_pdf_region_from_rgba(
            &ctx,
            &blank_rgba,
            64,
            64,
            (120, 180),
            ScreenRect {
                x: 120,
                y: 180,
                w: 64,
                h: 64,
            },
            0,
        )
        .expect("timeout_ms=0 must still return valid PDF metadata");
        assert_eq!(res_zero_to.ocr_status, PdfOcrFallbackStatus::Timeout);
        assert_eq!(res_zero_to.display_name, "论文.pdf·第3页");

        // 4. Degenerate rect on BitBlt entrypoint degrades cleanly to CaptureFailed without panicking
        let res_degen = extract_pdf_region_with_safe_bitblt(
            &ctx,
            ScreenRect {
                x: 10,
                y: 10,
                w: 0,
                h: 0,
            },
            300,
        )
        .expect("degenerate capture rect must degrade gracefully");
        assert_eq!(res_degen.ocr_status, PdfOcrFallbackStatus::CaptureFailed);
        assert_eq!(res_degen.display_name, "论文.pdf·第3页");

        // 5. Simulated OCR Ok with interleaved 2-column lines -> clean reading order & AdapterOutput
        let ocr_ok = OcrResult {
            region_index: 0,
            rect: bbox,
            text: "L1\nR1\nL2\nR2".to_string(),
            lines: vec![
                make_line("左栏第一行内容", 140, 200, 220, 20),
                make_line("右栏第一行内容", 420, 202, 220, 20),
                make_line("左栏第二行内容", 140, 230, 210, 20),
                make_line("右栏第二行内容", 420, 232, 215, 20),
            ],
            status: OcrStatus::Ok,
            elapsed_ms: 42,
            error: None,
        };
        let res_ok =
            build_pdf_fallback_result_from_ocr(&ctx, bbox, &ocr_ok, None, None, Some("3 / 15"))
                .expect("OCR ok result");
        assert_eq!(res_ok.ocr_status, PdfOcrFallbackStatus::Ok);
        assert_eq!(res_ok.column_count, 2);
        assert_eq!(
            res_ok.text,
            "左栏第一行内容\n左栏第二行内容\n\n右栏第一行内容\n右栏第二行内容"
        );
        assert!(res_ok
            .adapter_output
            .lines
            .iter()
            .any(|l| l.contains("pdf_ocr_layout: columns=2 lines=4")));
        assert!(res_ok
            .adapter_output
            .lines
            .iter()
            .any(|l| l.contains("左栏第二行内容")));
    }

    #[test]
    fn try_pdf_adapter_populates_display_name_geometry_and_existing_path() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let tmp_dir = std::env::temp_dir().join(format!("atp-m4-pdf-adp-{unique}"));
        fs::create_dir_all(&tmp_dir).unwrap();
        let pdf_file = tmp_dir.join("report.pdf");
        fs::write(&pdf_file, b"%PDF-1.7\n").unwrap();

        let mut ctx = make_ctx(
            "acrobat.exe",
            "report.pdf [Page 4 of 20] - Adobe Acrobat Reader (64-bit)",
            &format!(r#""C:\Adobe\Acrobat.exe" "{}""#, pdf_file.display()),
        );
        ctx.selection_bbox = Some(ScreenRect {
            x: 100,
            y: 120,
            w: 500,
            h: 300,
        });
        ctx.primary_element = Some(UiaElementInfo {
            control_type: "Document".to_string(),
            name: "report.pdf".to_string(),
            rect: ScreenRect {
                x: 80,
                y: 90,
                w: 900,
                h: 700,
            },
            ..UiaElementInfo::default()
        });

        let out = try_pdf_adapter(&ctx).expect("should match Acrobat PDF");
        assert_eq!(out.adapter, "pdf");
        assert_eq!(out.display_name.as_deref(), Some("report.pdf·第4页"));
        assert_eq!(out.badge.as_deref(), Some("report.pdf"));
        assert_eq!(
            out.geometry,
            Some(CapturedGeometry::Rect {
                rect: ScreenRect {
                    x: 100,
                    y: 120,
                    w: 500,
                    h: 300
                }
            })
        );
        assert_eq!(out.paths, vec![pdf_file.to_string_lossy().to_string()]);
        assert!(out.cua_hint.is_some());
        assert_eq!(
            out.cua_hint.as_ref().map(|h| h.delivery_mode.as_str()),
            Some("background")
        );

        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn handles_negative_secondary_monitor_coords_and_unequal_dual_columns() {
        let region = ScreenRect {
            x: -1640,
            y: -120,
            w: 620,
            h: 280,
        };
        // Left column has 4 lines, right column ends early with 2 lines (typical final page of a paper).
        let lines = vec![
            make_line("Left line 1", -1620, -100, 240, 18),
            make_line("Right line 1", -1300, -98, 230, 18),
            make_line("Left line 2", -1620, -72, 235, 18),
            make_line("Right line 2", -1300, -70, 225, 18),
            make_line("Left line 3", -1620, -44, 240, 18),
            make_line("Left line 4", -1620, -16, 180, 18),
        ];

        let layout = arrange_pdf_ocr_lines(&lines, region);
        assert_eq!(layout.column_count, 2);
        let texts: Vec<&str> = layout
            .ordered_lines
            .iter()
            .map(|l| l.text.as_str())
            .collect();
        assert_eq!(
            texts,
            vec![
                "Left line 1",
                "Left line 2",
                "Left line 3",
                "Left line 4",
                "Right line 1",
                "Right line 2",
            ]
        );
    }

    #[test]
    fn try_pdf_adapter_handles_browser_pdf_url_and_red_doodle_metadata() {
        let mut ctx = make_ctx(
            "msedge.exe",
            "Transformer 论文 - 个人 - Microsoft\u{200b} Edge",
            r#""C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe""#,
        );
        ctx.primary_element = Some(UiaElementInfo {
            control_type: "Document".to_string(),
            name: "Transformer.pdf".to_string(),
            value: "https://arxiv.org/pdf/1706.03762.pdf#page=6".to_string(),
            rect: ScreenRect {
                x: 200,
                y: 120,
                w: 800,
                h: 600,
            },
            ..UiaElementInfo::default()
        });
        ctx.gesture = PickGestureKind::RedDoodle;
        ctx.is_red_doodle = true;
        ctx.selection_bbox = Some(ScreenRect {
            x: 260,
            y: 220,
            w: 420,
            h: 180,
        });

        let out = try_pdf_adapter(&ctx).expect("should match Edge built-in PDF viewer");
        assert_eq!(out.display_name.as_deref(), Some("Transformer.pdf·第6页"));
        assert_eq!(
            out.geometry,
            Some(CapturedGeometry::Rect {
                rect: ScreenRect {
                    x: 260,
                    y: 220,
                    w: 420,
                    h: 180
                }
            })
        );
        assert!(out
            .lines
            .iter()
            .any(|l| l == "pdf_url: https://arxiv.org/pdf/1706.03762.pdf#page=6"));
        assert!(out.lines.iter().any(|l| l == "pdf_page: 6"));
    }

    #[test]
    fn extract_cmdline_handles_unquoted_spaces_and_unc_paths() {
        let unquoted = extract_pdf_paths_from_cmdline(
            r"SumatraPDF.exe D:\My Research Papers\Deep Learning 2026.pdf",
            None,
        );
        assert_eq!(
            unquoted,
            vec![r"D:\My Research Papers\Deep Learning 2026.pdf".to_string()]
        );

        let unc = extract_pdf_paths_from_cmdline(
            r#""C:\Foxit\FoxitPDFReader.exe" "\\fileserver\shared\specs\manual.pdf""#,
            None,
        );
        assert_eq!(unc, vec![r"\\fileserver\shared\specs\manual.pdf".to_string()]);
    }

    #[test]
    fn tap_paragraph_band_clamps_inside_document_bounds() {
        let doc = ScreenRect {
            x: 100,
            y: 100,
            w: 400,
            h: 300,
        };
        let band = build_tap_paragraph_band(120, 110, Some(doc)).unwrap();
        assert_eq!(band.x, 100);
        assert_eq!(band.y, 100);
        assert_eq!(band.x + band.w, 400);
        assert_eq!(band.y + band.h, 182);
    }
}
