use crate::captures::{capture_screen_rect_rgba, ScreenRect};
use crate::pick::probe;
use image::RgbaImage;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HWND;

/// Short 4s TTL for Hit-Map entries (shortened from 20s) to prevent stale ghost boxes after
/// window content changes or tab switches; visual caches also re-validate pixel fingerprints.
pub const HITMAP_TTL: Duration = Duration::from_secs(4);
const HITMAP_MAX_CONTAINERS: usize = 48;
/// Fast-hit window (ms) during which cached visual Hit-Maps serve without re-sampling live
/// screen pixels; between this window and `HITMAP_TTL`, a lightweight pixel fingerprint check
/// immediately evicts stale tab-switch ghost boxes.
pub const VISUAL_FINGERPRINT_FRESH_MS: u64 = 400;
/// Hard wall-clock timeout for isolated STA MSAA snapshots (never blocks `dsb-uia-hover` MTA).
pub const MSAA_STA_TIMEOUT: Duration = Duration::from_millis(200);
const MSAA_MAX_CONCURRENT_WORKERS: usize = 2;
const MSAA_SLOW_COOLDOWN: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HitMapSource {
    MsaaSnapshot,
    StaticVisual,
    ExternalBoxProvider,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainerLayoutKind {
    Auto,
    HorizontalRibbon,
    VerticalIconStrip,
    TreeOrMenuRows,
    IconCardGrid,
}

impl ContainerLayoutKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ContainerLayoutKind::Auto => "auto",
            ContainerLayoutKind::HorizontalRibbon => "horizontal_ribbon",
            ContainerLayoutKind::VerticalIconStrip => "vertical_icon_strip",
            ContainerLayoutKind::TreeOrMenuRows => "tree_or_menu_rows",
            ContainerLayoutKind::IconCardGrid => "icon_card_grid",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "horizontal_ribbon" => ContainerLayoutKind::HorizontalRibbon,
            "vertical_icon_strip" => ContainerLayoutKind::VerticalIconStrip,
            "tree_or_menu_rows" => ContainerLayoutKind::TreeOrMenuRows,
            "icon_card_grid" => ContainerLayoutKind::IconCardGrid,
            _ => ContainerLayoutKind::Auto,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HitMapEntry {
    pub rect: ScreenRect,
    pub label: String,
    pub description: String,
    pub role: String,
    pub source: HitMapSource,
    /// True when this element is a dropdown trigger (`▾`), top menu-bar header, or cascading submenu row (`▸`).
    #[serde(default)]
    pub is_expandable: bool,
    /// Safe trigger coordinate (chevron / menu header / submenu row center) for drawer exploration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger_pt: Option<(i32, i32)>,
    /// Optional MSAA/UIA default action verb (e.g., "Press", "Open", "Check").
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub default_action: String,
}

#[derive(Debug, Clone)]
pub struct ContainerHitMap {
    pub container_hwnd: isize,
    pub container_rect: ScreenRect,
    pub fingerprint_rect: ScreenRect,
    pub visual_hash: u64,
    pub entries: Vec<HitMapEntry>,
    pub built_at: Instant,
    pub validated_at: Instant,
    pub source: HitMapSource,
}

type HitMapCacheKey = (isize, HitMapSource);

static HITMAP_CACHE: OnceLock<Mutex<HashMap<HitMapCacheKey, ContainerHitMap>>> = OnceLock::new();

fn cache_lock() -> &'static Mutex<HashMap<HitMapCacheKey, ContainerHitMap>> {
    HITMAP_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Default)]
struct MsaaAsyncTracker {
    inflight: HashSet<isize>,
    slow_cooldowns: HashMap<isize, Instant>,
}

static MSAA_TRACKER: OnceLock<Mutex<MsaaAsyncTracker>> = OnceLock::new();
static MSAA_WORKERS_ACTIVE: AtomicUsize = AtomicUsize::new(0);

fn msaa_tracker() -> &'static Mutex<MsaaAsyncTracker> {
    MSAA_TRACKER.get_or_init(|| Mutex::new(MsaaAsyncTracker::default()))
}

/// Inspects a single detected UI button rect inside `img` (origin `ox, oy`) to determine whether it
/// carries a genuine dropdown chevron (`▾`), submenu arrow (`▸`), or sits as a top-left menu-bar
/// trigger (e.g., SolidWorks `SOLIDWORKS Design ▸`, `New ▾`, `Fillet ▾`).
/// Strictly verifies isolated triangular geometry so plain executable buttons (Save/Print/Close/text)
/// are NEVER falsely clicked!
pub fn detect_expandable_trigger_in_rgba(
    img: &RgbaImage,
    ox: i32,
    oy: i32,
    rect: ScreenRect,
    win_rect: ScreenRect,
) -> Option<(i32, i32)> {
    let iw = img.width() as i32;
    let ih = img.height() as i32;
    let lx0 = (rect.x - ox).clamp(0, iw);
    let ly0 = (rect.y - oy).clamp(0, ih);
    let lx1 = (rect.x + rect.w - ox).clamp(lx0, iw);
    let ly1 = (rect.y + rect.h - oy).clamp(ly0, ih);
    let rw = lx1 - lx0;
    let rh = ly1 - ly0;
    if rw < 10 || rh < 10 {
        return None;
    }

    // Estimate local background from the 4 corners of the box (median-like pick of brightest/most common corner)
    let corners = [
        img.get_pixel(lx0 as u32, ly0 as u32).0,
        img.get_pixel((lx1 - 1).max(lx0) as u32, ly0 as u32).0,
        img.get_pixel(lx0 as u32, (ly1 - 1).max(ly0) as u32).0,
        img.get_pixel((lx1 - 1).max(lx0) as u32, (ly1 - 1).max(ly0) as u32).0,
    ];
    let mut bg = (corners[0][0], corners[0][1], corners[0][2]);
    let mut best_agree = 0usize;
    for c in &corners {
        let agree = corners
            .iter()
            .filter(|o| {
                (c[0] as i32 - o[0] as i32).abs()
                    + (c[1] as i32 - o[1] as i32).abs()
                    + (c[2] as i32 - o[2] as i32).abs()
                    <= 30
            })
            .count();
        if agree > best_agree {
            best_agree = agree;
            bg = (c[0], c[1], c[2]);
        }
    }
    let is_fg = |px: i32, py: i32| -> bool {
        if px < 0 || py < 0 || px >= iw || py >= ih {
            return false;
        }
        let p = img.get_pixel(px as u32, py as u32).0;
        ((p[0] as i32 - bg.0 as i32).abs()
            + (p[1] as i32 - bg.1 as i32).abs()
            + (p[2] as i32 - bg.2 as i32).abs())
            >= 42
    };

    // Helper: checks if foreground pixels inside `[sx0..sx1) x [sy0..sy1)` form a compact
    // downward (`▾`) or right-pointing (`▸`) triangle (NOT a dense icon or text stroke).
    let is_compact_chevron = |sx0: i32, sx1: i32, sy0: i32, sy1: i32, allow_right: bool| -> Option<(i32, i32)> {
        if sx1 <= sx0 || sy1 <= sy0 {
            return None;
        }
        let mut min_x = sx1;
        let mut max_x = sx0;
        let mut min_y = sy1;
        let mut max_y = sy0;
        let mut cnt = 0i32;
        for py in sy0..sy1 {
            for px in sx0..sx1 {
                if is_fg(px, py) {
                    min_x = min_x.min(px);
                    max_x = max_x.max(px + 1);
                    min_y = min_y.min(py);
                    max_y = max_y.max(py + 1);
                    cnt += 1;
                }
            }
        }
        let cw = max_x - min_x;
        let ch = max_y - min_y;
        if !(4..=48).contains(&cnt) || !(3..=13).contains(&cw) || !(2..=13).contains(&ch) {
            return None;
        }
        // Check downward triangle `▾`: top half row span >= bottom half row span + 2
        let mid_y = (min_y + max_y) / 2;
        let mut top_max_w = 0i32;
        let mut bot_min_w = cw;
        for py in min_y..max_y {
            let mut row_w = 0i32;
            for px in min_x..max_x {
                if is_fg(px, py) {
                    row_w += 1;
                }
            }
            if py < mid_y {
                top_max_w = top_max_w.max(row_w);
            } else if row_w > 0 {
                bot_min_w = bot_min_w.min(row_w);
            }
        }
        if cw >= ch && ch <= 9 && top_max_w >= bot_min_w + 2 {
            return Some((ox + (min_x + max_x) / 2, oy + (min_y + max_y) / 2));
        }
        // Check right-pointing triangle `▸`: left half col span >= right half col span + 2
        if allow_right && ch >= cw && cw <= 9 {
            let mid_x = (min_x + max_x) / 2;
            let mut left_max_h = 0i32;
            let mut right_min_h = ch;
            for px in min_x..max_x {
                let mut col_h = 0i32;
                for py in min_y..max_y {
                    if is_fg(px, py) {
                        col_h += 1;
                    }
                }
                if px < mid_x {
                    left_max_h = left_max_h.max(col_h);
                } else if col_h > 0 {
                    right_min_h = right_min_h.min(col_h);
                }
            }
            if left_max_h >= right_min_h + 2 {
                return Some((ox + (min_x + max_x) / 2, oy + (min_y + max_y) / 2));
            }
        }
        None
    };

    // 1. Standalone narrow chevron button (e.g., `▾` strip beside New/Save/Fillet)
    //    MUST contain ONLY a compact chevron glyph (never a regular 20x20 toolbar icon!)
    if (10..=24).contains(&rw) && (14..=44).contains(&rh) {
        if let Some(pt) = is_compact_chevron(lx0 + 1, lx1 - 1, ly0 + 1, ly1 - 1, true) {
            return Some(pt);
        }
        return None;
    }

    // 2. Bottom-center `▾` chevron on tall split ribbon buttons (Fillet, Linear Pattern, Reference Geometry)
    if rh >= 56 && rw >= 34 {
        let bx0 = lx0 + rw / 4;
        let bx1 = lx1 - rw / 4;
        let by0 = (ly1 - 16).max(ly0 + rh * 2 / 3);
        let by1 = (ly1 - 1).max(by0 + 1);
        // Require a clean horizontal gap above the chevron separating caption text from `▾`
        let gap_y0 = (by0 - 5).max(ly0);
        let mut has_gap = false;
        for py in gap_y0..by0 {
            if (bx0..bx1).all(|px| !is_fg(px, py)) {
                has_gap = true;
                break;
            }
        }
        if has_gap {
            if let Some(pt) = is_compact_chevron(bx0, bx1, by0, by1, false) {
                return Some(pt);
            }
        }
    }

    // 3. Right-edge `▾` or `▸` chevron (e.g., `SOLIDWORKS Design ▸`, `Options ▾`, cascading menu items)
    if rw >= 36 && rh >= 18 {
        let rx0 = (lx1 - 16).max(lx0 + rw * 2 / 3);
        let rx1 = (lx1 - 1).max(rx0 + 1);
        let ry0 = ly0 + 2;
        let ry1 = (ly1 - 2).max(ry0 + 1);
        // Require a clean vertical gap (>= 3 empty columns) separating text/icon from the chevron
        let gx0 = (rx0 - 6).max(lx0);
        let empty_cols = (gx0..rx0)
            .filter(|&px| (ry0..ry1).all(|py| !is_fg(px, py)))
            .count();
        if empty_cols >= 3 {
            if let Some(pt) = is_compact_chevron(rx0, rx1, ry0, ry1, true) {
                return Some(pt);
            }
        }
    }

    // 4. Top-left menu bar logo/trigger (e.g., SolidWorks top-left `SOLIDWORKS Design ▸`)
    if (rect.y - win_rect.y).abs() <= 46
        && (rect.x - win_rect.x) <= 140
        && (90..=240).contains(&rw)
        && (18..=42).contains(&rh)
    {
        return Some((rect.x + rect.w - 10, rect.y + rect.h / 2));
    }

    None
}

/// Legacy compatibility stub: external OmniParser/ONNX `VisualBoxProvider` registry has been
/// removed (always returns `None`).
pub fn active_visual_box_provider_name() -> Option<String> {
    None
}

/// Legacy compatibility stub: external OmniParser/ONNX `VisualBoxProvider` registry has been
/// removed (always returns empty).
pub fn detect_with_registered_box_provider(
    _image: &RgbaImage,
    _origin_x: i32,
    _origin_y: i32,
) -> Vec<ScreenRect> {
    Vec::new()
}

pub fn invalidate_all_hitmaps() {
    if let Ok(mut g) = cache_lock().lock() {
        g.clear();
    }
}

pub fn invalidate_hitmap_for_hwnd(hwnd_raw: isize) {
    if let Ok(mut g) = cache_lock().lock() {
        g.retain(|(h, _), _| *h != hwnd_raw);
    }
}

/// Invalidates visual & external box caches after mouse-wheel scroll while keeping native metadata.
pub fn invalidate_visual_hitmaps_only() {
    if let Ok(mut g) = cache_lock().lock() {
        g.retain(|(_, src), _| *src == HitMapSource::MsaaSnapshot);
    }
}

/// Iron Law 4 (anti-speckle & sliver gate) with explicit per-monitor `dpi_scale`.
/// Rejects `< 14x14dip` micro-fragments, scrollbar/splitter vertical slivers, razor-thin
/// horizontal dividers, extreme aspect-ratio strips, and giant backdrop shells (>80% container).
pub fn is_plausible_visual_control_rect_with_dpi(
    rect: ScreenRect,
    container_rect: ScreenRect,
    dpi_scale: f64,
) -> bool {
    if !crate::pick::fusion::is_valid_visual_atom_rect(rect, dpi_scale) {
        return false;
    }
    if container_rect.w > 0 && container_rect.h > 0 {
        let scale = crate::pick::grounding::sanitize_dpi_scale(dpi_scale);
        let min_container_area = (40_000.0 * scale * scale).round() as i64;
        let c_area = (container_rect.w as i64) * (container_rect.h as i64);
        let r_area = (rect.w as i64) * (rect.h as i64);
        if c_area >= min_container_area && r_area * 100 >= c_area * 80 {
            return false;
        }
    }
    true
}

/// Universal geometric sanity filter for visual / static-visual Hit-Map boxes at `1.0x` DPI
/// (`>= 14x14px` floor, sliver rejection, and giant backdrop shell rejection).
pub fn is_plausible_visual_control_rect(rect: ScreenRect, container_rect: ScreenRect) -> bool {
    is_plausible_visual_control_rect_with_dpi(rect, container_rect, 1.0)
}

#[inline]
fn dpi_scale_for_rect(rect: ScreenRect) -> f64 {
    crate::pick::grounding::dpi_scale_for_point(
        rect.x.saturating_add(rect.w / 2),
        rect.y.saturating_add(rect.h / 2),
    )
}

/// Lightweight read-only visual card border / elevated-surface detector over an `RgbaImage`.
/// Samples 8 evenly spaced points along each of the 4 sides of `card_rect` (comparing 3px outside
/// vs border stroke & 5px interior fill) and returns `true` when at least 3 sides exhibit a crisp
/// border or elevated card fill, enabling `uia_logic::resolve_padded_card_whitespace` on unnamed
/// Tailwind/React cards without false-locking blank spacers or single divider lines.
pub fn has_visual_card_border_in_rgba(
    img: &RgbaImage,
    origin_x: i32,
    origin_y: i32,
    card_rect: ScreenRect,
) -> bool {
    if card_rect.w < 24 || card_rect.h < 24 {
        return false;
    }
    let iw = img.width() as i32;
    let ih = img.height() as i32;
    if iw < 16 || ih < 16 {
        return false;
    }
    let lx0 = card_rect.x - origin_x;
    let ly0 = card_rect.y - origin_y;
    let lx1 = lx0 + card_rect.w;
    let ly1 = ly0 + card_rect.h;
    if lx1 <= 0 || ly1 <= 0 || lx0 >= iw || ly0 >= ih {
        return false;
    }

    let pix_diff_strong = |ax: i32, ay: i32, bx: i32, by: i32| -> Option<bool> {
        if ax < 0 || ay < 0 || ax >= iw || ay >= ih || bx < 0 || by < 0 || bx >= iw || by >= ih {
            return None;
        }
        let a = img.get_pixel(ax as u32, ay as u32).0;
        let b = img.get_pixel(bx as u32, by as u32).0;
        let dr = (a[0] as i32 - b[0] as i32).abs();
        let dg = (a[1] as i32 - b[1] as i32).abs();
        let db = (a[2] as i32 - b[2] as i32).abs();
        let max_ch = dr.max(dg).max(db);
        let l1 = dr + dg + db;
        Some(max_ch >= 12 || l1 >= 24)
    };

    const SAMPLES: i32 = 8;
    let x_span = (card_rect.w * 8 / 10).max(8);
    let x_start = lx0 + (card_rect.w - x_span) / 2;
    let y_span = (card_rect.h * 8 / 10).max(8);
    let y_start = ly0 + (card_rect.h - y_span) / 2;
    let mut bordered_sides = 0usize;

    // Top & bottom edges
    for (out_y, edge_y, in_y) in [
        (ly0 - 3, ly0, ly0 + 5),
        (ly1 + 2, ly1 - 1, ly1 - 6),
    ] {
        let mut valid = 0usize;
        let mut hits = 0usize;
        for i in 0..SAMPLES {
            let sx = x_start + (x_span * i) / (SAMPLES - 1).max(1);
            let edge_hit = pix_diff_strong(sx, out_y, sx, edge_y);
            let fill_hit = pix_diff_strong(sx, out_y, sx, in_y);
            if edge_hit.is_some() || fill_hit.is_some() {
                valid += 1;
                if edge_hit == Some(true) || fill_hit == Some(true) {
                    hits += 1;
                }
            }
        }
        if valid >= 4 && hits * 10 >= valid * 6 {
            bordered_sides += 1;
        }
    }

    // Left & right edges
    for (out_x, edge_x, in_x) in [
        (lx0 - 3, lx0, lx0 + 5),
        (lx1 + 2, lx1 - 1, lx1 - 6),
    ] {
        let mut valid = 0usize;
        let mut hits = 0usize;
        for i in 0..SAMPLES {
            let sy = y_start + (y_span * i) / (SAMPLES - 1).max(1);
            let edge_hit = pix_diff_strong(out_x, sy, edge_x, sy);
            let fill_hit = pix_diff_strong(out_x, sy, in_x, sy);
            if edge_hit.is_some() || fill_hit.is_some() {
                valid += 1;
                if edge_hit == Some(true) || fill_hit == Some(true) {
                    hits += 1;
                }
            }
        }
        if valid >= 4 && hits * 10 >= valid * 6 {
            bordered_sides += 1;
        }
    }

    bordered_sides >= 3
}

/// Freshness state of a cached `ContainerHitMap` under the 4s `HITMAP_TTL` and lightweight
/// region pixel fingerprint validation policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitMapFingerprintStatus {
    /// Within `VISUAL_FINGERPRINT_FRESH_MS` (or unhashed MSAA snapshot within `HITMAP_TTL`).
    Fresh,
    /// Past `VISUAL_FINGERPRINT_FRESH_MS` and within `HITMAP_TTL`: re-verify `probe_rect` pixels
    /// against `expected_hash` before serving cached boxes.
    NeedsFingerprintCheck {
        probe_rect: ScreenRect,
        expected_hash: u64,
    },
    /// Past `HITMAP_TTL` (4s) or container geometry changed — evict and rebuild.
    StaleOrExpired,
}

/// Computes a bounded representative probe rectangle inside `region` (at most `512x160`) for
/// sub-millisecond read-only BitBlt pixel fingerprint validation.
pub fn compute_fingerprint_probe_rect(region: ScreenRect) -> ScreenRect {
    if region.w <= 0 || region.h <= 0 {
        return region;
    }
    if region.w <= 512 && region.h <= 160 {
        return region;
    }
    let pw = region.w.min(512);
    let ph = region.h.min(160);
    let px = region.x + (region.w - pw) / 2;
    let py = region.y + (region.h - ph) / 3;
    ScreenRect {
        x: px,
        y: py,
        w: pw,
        h: ph,
    }
}

/// Pure freshness classifier for a cached `ContainerHitMap`.
pub fn evaluate_hitmap_freshness(
    map: &ContainerHitMap,
    expected_rect: Option<ScreenRect>,
    now: Instant,
) -> HitMapFingerprintStatus {
    if let Some(rc) = expected_rect {
        if map.container_rect != rc {
            return HitMapFingerprintStatus::StaleOrExpired;
        }
    }
    if now.saturating_duration_since(map.built_at) > HITMAP_TTL {
        return HitMapFingerprintStatus::StaleOrExpired;
    }
    if map.visual_hash != 0
        && map.fingerprint_rect.w >= 8
        && map.fingerprint_rect.h >= 8
        && now.saturating_duration_since(map.validated_at)
            > Duration::from_millis(VISUAL_FINGERPRINT_FRESH_MS)
    {
        return HitMapFingerprintStatus::NeedsFingerprintCheck {
            probe_rect: map.fingerprint_rect,
            expected_hash: map.visual_hash,
        };
    }
    HitMapFingerprintStatus::Fresh
}

/// Pure fingerprint match predicate: returns `false` (evict ghost boxes!) when both cached and
/// live region pixel fingerprints are present and differ.
pub fn is_region_fingerprint_valid(cached_hash: u64, live_hash: u64) -> bool {
    cached_hash == 0 || live_hash == 0 || cached_hash == live_hash
}

fn sample_live_region_fingerprint(probe_rect: ScreenRect) -> Option<u64> {
    if probe_rect.w < 8 || probe_rect.h < 8 {
        return None;
    }
    let cap = capture_screen_rect_rgba(probe_rect.x, probe_rect.y, probe_rect.w, probe_rect.h).ok()?;
    let h = compute_region_pixel_fingerprint_in_rect(
        &cap.image,
        cap.origin_x,
        cap.origin_y,
        probe_rect,
    );
    if h == 0 {
        None
    } else {
        Some(h)
    }
}

fn get_cached_entries_with_container(
    hwnd_raw: isize,
    source: HitMapSource,
) -> Option<(ScreenRect, Vec<HitMapEntry>)> {
    let now = Instant::now();
    let check_req = {
        let mut g = cache_lock().lock().ok()?;
        let status = {
            let m = g.get(&(hwnd_raw, source))?;
            evaluate_hitmap_freshness(m, None, now)
        };
        match status {
            HitMapFingerprintStatus::Fresh => {
                let m = g.get(&(hwnd_raw, source))?;
                return Some((m.container_rect, m.entries.clone()));
            }
            HitMapFingerprintStatus::StaleOrExpired => {
                g.remove(&(hwnd_raw, source));
                return None;
            }
            HitMapFingerprintStatus::NeedsFingerprintCheck {
                probe_rect,
                expected_hash,
            } => (probe_rect, expected_hash),
        }
    };

    // Perform lightweight read-only DWM BitBlt fingerprint check OUTSIDE the cache lock.
    let (probe_rect, expected_hash) = check_req;
    let live_hash = sample_live_region_fingerprint(probe_rect);

    let mut g = cache_lock().lock().ok()?;
    let m = g.get_mut(&(hwnd_raw, source))?;
    if m.built_at.elapsed() > HITMAP_TTL {
        g.remove(&(hwnd_raw, source));
        return None;
    }
    if let Some(lh) = live_hash {
        if !is_region_fingerprint_valid(expected_hash, lh) {
            // Content under this HWND changed (e.g., tab switch) -> immediately evict ghost boxes!
            g.remove(&(hwnd_raw, source));
            return None;
        }
    }
    m.validated_at = Instant::now();
    Some((m.container_rect, m.entries.clone()))
}

/// Fast read-only lookup across cached Hit-Map sources for `(hwnd_raw, x, y)`.
/// Enforces the 4s `HITMAP_TTL` and lightweight region pixel fingerprint validation on visual
/// caches while preserving native MSAA/Win32 semantic labels via `fusion`.
pub fn lookup_cached_any_source(hwnd_raw: isize, x: i32, y: i32) -> Option<HitMapEntry> {
    let dpi_scale = crate::pick::grounding::dpi_scale_for_point(x, y);
    let ext = get_cached_entries_with_container(hwnd_raw, HitMapSource::ExternalBoxProvider)
        .and_then(|(cr, v)| {
            let filtered: Vec<HitMapEntry> = v
                .into_iter()
                .filter(|e| is_plausible_visual_control_rect_with_dpi(e.rect, cr, dpi_scale))
                .collect();
            find_entry_at(&filtered, x, y)
        });
    let msaa = get_cached_entries(hwnd_raw, HitMapSource::MsaaSnapshot)
        .and_then(|v| find_entry_at(&v, x, y));
    let stat = get_cached_entries_with_container(hwnd_raw, HitMapSource::StaticVisual)
        .and_then(|(cr, v)| {
            let filtered: Vec<HitMapEntry> = v
                .into_iter()
                .filter(|e| is_plausible_visual_control_rect_with_dpi(e.rect, cr, dpi_scale))
                .collect();
            find_entry_at(&filtered, x, y)
        });

    let mut best = ext.or(msaa.clone()).or(stat.clone())?;
    for cand in [msaa, stat].into_iter().flatten() {
        let best_area = (best.rect.w.max(1) as i64) * (best.rect.h.max(1) as i64);
        let cand_area = (cand.rect.w.max(1) as i64) * (cand.rect.h.max(1) as i64);
        let best_is_compact_ext = best.source == HitMapSource::ExternalBoxProvider
            && best.rect.w <= 240
            && best.rect.h <= 120;
        let can_split = !best_is_compact_ext && best_area >= cand_area * 4;
        if can_split {
            best = cand;
        } else if crate::pick::fusion::should_borrow_semantic_label(best.rect, cand.rect) {
            // Additive semantic preservation guarded by fusion IoU/containment: never alter geometry!
            if best.label.is_empty() && !cand.label.is_empty() {
                best.label = cand.label;
            }
            if best.description.is_empty() && !cand.description.is_empty() {
                best.description = cand.description;
            }
            if best.default_action.is_empty() && !cand.default_action.is_empty() {
                best.default_action = cand.default_action;
            }
            if !best.is_expandable && cand.is_expandable {
                best.is_expandable = true;
                best.trigger_pt = cand.trigger_pt;
            }
        }
    }
    Some(best)
}

pub fn get_cached_entries(hwnd_raw: isize, source: HitMapSource) -> Option<Vec<HitMapEntry>> {
    get_cached_entries_with_container(hwnd_raw, source).map(|(_, entries)| entries)
}

fn rect_contains_pt(r: ScreenRect, x: i32, y: i32, pad: i32) -> bool {
    crate::pick::uia_logic::rect_contains_point_padded(r, x, y, pad)
}

/// Picks the tightest (smallest-area) entry containing `(x, y)`.
pub fn find_entry_at(entries: &[HitMapEntry], x: i32, y: i32) -> Option<HitMapEntry> {
    for pad in [0i32, 2i32] {
        let mut best: Option<(&HitMapEntry, i64)> = None;
        for e in entries {
            if !rect_contains_pt(e.rect, x, y, pad) {
                continue;
            }
            let area = (e.rect.w as i64) * (e.rect.h as i64);
            if best.is_none_or(|(_, ba)| area < ba) {
                best = Some((e, area));
            }
        }
        if let Some((e, _)) = best {
            return Some(e.clone());
        }
    }
    None
}

/// Lightweight quantized 16x8 RGB FNV-1a pixel fingerprint over `target_rect` clipped inside
/// `img` (origin `(origin_x, origin_y)`). Used to detect tab switches / content mutations and
/// immediately invalidate stale visual Hit-Map ghost boxes.
pub fn compute_region_pixel_fingerprint_in_rect(
    img: &RgbaImage,
    origin_x: i32,
    origin_y: i32,
    target_rect: ScreenRect,
) -> u64 {
    let iw = img.width() as i32;
    let ih = img.height() as i32;
    if iw <= 0 || ih <= 0 || target_rect.w <= 0 || target_rect.h <= 0 {
        return 0;
    }
    let lx0 = (target_rect.x - origin_x).clamp(0, iw);
    let ly0 = (target_rect.y - origin_y).clamp(0, ih);
    let lx1 = (target_rect.x + target_rect.w - origin_x).clamp(lx0, iw);
    let ly1 = (target_rect.y + target_rect.h - origin_y).clamp(ly0, ih);
    let cw = (lx1 - lx0) as u32;
    let ch = (ly1 - ly0) as u32;
    if cw == 0 || ch == 0 {
        return 0;
    }
    let mut hash: u64 = 0xcbf29ce484222325;
    hash ^= ((cw as u64) << 32) | (ch as u64);
    hash = hash.wrapping_mul(0x100000001b3);
    let step_x = (cw / 16).max(1);
    let step_y = (ch / 8).max(1);
    let mut dy = step_y / 2;
    while dy < ch {
        let mut dx = step_x / 2;
        while dx < cw {
            let p = img.get_pixel(lx0 as u32 + dx, ly0 as u32 + dy);
            let q = ((p[0] as u64 >> 3) << 10) | ((p[1] as u64 >> 3) << 5) | (p[2] as u64 >> 3);
            hash ^= q;
            hash = hash.wrapping_mul(0x100000001b3);
            dx += step_x;
        }
        dy += step_y;
    }
    if hash == 0 {
        1
    } else {
        hash
    }
}

pub fn compute_region_pixel_fingerprint(img: &RgbaImage) -> u64 {
    compute_region_pixel_fingerprint_in_rect(
        img,
        0,
        0,
        ScreenRect {
            x: 0,
            y: 0,
            w: img.width() as i32,
            h: img.height() as i32,
        },
    )
}

fn compute_image_sample_hash(img: &RgbaImage) -> u64 {
    compute_region_pixel_fingerprint(img)
}

fn store_hitmap(map: ContainerHitMap) {
    let key = (map.container_hwnd, map.source);
    if let Ok(mut g) = cache_lock().lock() {
        if g.len() >= HITMAP_MAX_CONTAINERS && !g.contains_key(&key) {
            if let Some(oldest_key) = g
                .iter()
                .min_by_key(|(_, v)| v.built_at)
                .map(|(k, _)| *k)
            {
                g.remove(&oldest_key);
            }
        }
        g.insert(key, map);
    }
}

/// Merges newly scanned entries into the cached Hit-Map for `(hwnd_raw, source)`, deduplicating
/// near-identical rects while preserving existing entries outside the newly brushed sub-region.
pub fn merge_entries_into_hitmap(
    hwnd_raw: isize,
    container_rect: ScreenRect,
    source: HitMapSource,
    new_entries: Vec<HitMapEntry>,
) {
    merge_entries_into_hitmap_with_fingerprint(
        hwnd_raw,
        container_rect,
        compute_fingerprint_probe_rect(container_rect),
        0,
        source,
        new_entries,
    );
}

fn merge_entries_into_hitmap_with_fingerprint(
    hwnd_raw: isize,
    container_rect: ScreenRect,
    fingerprint_rect: ScreenRect,
    visual_hash: u64,
    source: HitMapSource,
    new_entries: Vec<HitMapEntry>,
) {
    if new_entries.is_empty() {
        return;
    }
    if let Ok(mut g) = cache_lock().lock() {
        let key = (hwnd_raw, source);
        if g.len() >= HITMAP_MAX_CONTAINERS && !g.contains_key(&key) {
            if let Some(oldest_key) = g
                .iter()
                .min_by_key(|(_, v)| v.built_at)
                .map(|(k, _)| *k)
            {
                g.remove(&oldest_key);
            }
        }
        let now = Instant::now();
        let entry = g.entry(key).or_insert_with(|| ContainerHitMap {
            container_hwnd: hwnd_raw,
            container_rect,
            fingerprint_rect,
            visual_hash,
            entries: Vec::new(),
            built_at: now,
            validated_at: now,
            source,
        });
        entry.container_rect = container_rect;
        if visual_hash != 0 {
            entry.fingerprint_rect = fingerprint_rect;
            entry.visual_hash = visual_hash;
        }
        entry.built_at = now;
        entry.validated_at = now;
        let is_visual_src = matches!(
            source,
            HitMapSource::ExternalBoxProvider | HitMapSource::StaticVisual
        );
        let dpi_scale = dpi_scale_for_rect(container_rect);
        for ne in new_entries {
            if is_visual_src
                && !is_plausible_visual_control_rect_with_dpi(ne.rect, container_rect, dpi_scale)
            {
                continue;
            }
            if let Some(ex) = entry.entries.iter_mut().find(|ex| {
                crate::pick::fusion::rect_iou(ex.rect, ne.rect)
                    >= crate::pick::fusion::VISUAL_NMS_IOU_THRESHOLD
            }) {
                if ex.label.is_empty() && !ne.label.is_empty() {
                    ex.label = ne.label;
                }
                if ex.description.is_empty() && !ne.description.is_empty() {
                    ex.description = ne.description;
                }
                if ex.default_action.is_empty() && !ne.default_action.is_empty() {
                    ex.default_action = ne.default_action;
                }
            } else {
                entry.entries.push(ne);
            }
        }
    }
}

/// Collects cached visual Hit-Map entries whose rectangles intersect `region` and fall inside
/// `win_rect` (read-only, zero Win32 calls) for multimodal UIA+Visual fusion in Blue Selection.
pub fn collect_cached_visual_entries_in_rect(
    root_hwnd_raw: isize,
    win_rect: ScreenRect,
    region: ScreenRect,
) -> Vec<HitMapEntry> {
    let Ok(g) = cache_lock().lock() else {
        return Vec::new();
    };
    let dpi_scale = dpi_scale_for_rect(region);
    let mut out = Vec::new();
    for ((hwnd_raw, src), map) in g.iter() {
        if !matches!(
            src,
            HitMapSource::ExternalBoxProvider | HitMapSource::StaticVisual
        ) {
            continue;
        }
        if map.built_at.elapsed() > HITMAP_TTL {
            continue;
        }
        let belongs_to_win = *hwnd_raw == root_hwnd_raw
            || crate::pick::fusion::rect_containment_ratio(map.container_rect, win_rect) >= 0.50;
        if !belongs_to_win
            || crate::pick::fusion::rect_intersection_area_i64(map.container_rect, region) <= 0
        {
            continue;
        }
        for e in &map.entries {
            if !is_plausible_visual_control_rect_with_dpi(e.rect, map.container_rect, dpi_scale) {
                continue;
            }
            if crate::pick::fusion::rect_intersection_area_i64(e.rect, region) > 0
                && crate::pick::fusion::rect_containment_ratio(e.rect, win_rect) >= 0.50
            {
                out.push(e.clone());
            }
        }
    }
    out
}

fn lookup_cached(
    hwnd_raw: isize,
    container_rect: ScreenRect,
    source: HitMapSource,
) -> Option<ContainerHitMap> {
    let g = cache_lock().lock().ok()?;
    let m = g.get(&(hwnd_raw, source))?;
    if m.built_at.elapsed() > HITMAP_TTL {
        return None;
    }
    if m.container_rect != container_rect {
        return None;
    }
    Some(m.clone())
}

#[derive(Debug, Clone)]
pub enum MsaaLookup {
    Hit(HitMapEntry),
    EmptyMargin,
    Unsupported,
}

fn filter_probe_msaa_items(
    items: Vec<probe::ProbeMsaaItem>,
    container_rect: ScreenRect,
) -> Vec<HitMapEntry> {
    let dpi_scale = dpi_scale_for_rect(container_rect);
    let min_px = crate::pick::grounding::dip_to_px(
        crate::pick::fusion::MIN_VISUAL_ATOM_DIM_DIP,
        dpi_scale,
    )
    .max(1);
    let max_w_px = crate::pick::grounding::dip_to_px(620, dpi_scale);
    let max_h_px = crate::pick::grounding::dip_to_px(220, dpi_scale);
    items
        .into_iter()
        .filter(|it| {
            it.rect.w >= min_px
                && it.rect.h >= min_px
                && it.rect.w <= max_w_px
                && it.rect.h <= max_h_px
                && it.rect.x >= container_rect.x - 4
                && it.rect.y >= container_rect.y - 4
                && it.rect.x + it.rect.w <= container_rect.x + container_rect.w + 4
                && it.rect.y + it.rect.h <= container_rect.y + container_rect.h + 4
        })
        .map(|it| {
            let is_expandable = matches!(
                it.role.as_str(),
                "ButtonDropDown" | "ButtonMenu" | "ButtonDropDownGrid"
            );
            let trigger_pt = if is_expandable {
                Some((it.rect.x + it.rect.w / 2, it.rect.y + it.rect.h - 6))
            } else {
                None
            };
            HitMapEntry {
                rect: it.rect,
                label: it.name,
                description: it.description,
                role: it.role,
                source: HitMapSource::MsaaSnapshot,
                is_expandable,
                trigger_pt,
                default_action: it.default_action,
            }
        })
        .collect()
}

/// Executes potentially blocking STA/MSAA work on an isolated worker thread with a hard
/// wall-clock timeout so the caller thread (especially `dsb-uia-hover` MTA) is NEVER stalled
/// and its COM apartment mode is NEVER switched to `COINIT_APARTMENTTHREADED`.
pub fn run_isolated_sta_with_timeout<T: Send + 'static>(
    thread_name: &str,
    timeout: Duration,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    if timeout.is_zero() {
        return None;
    }
    let (tx, rx) = mpsc::channel();
    let spawn_res = std::thread::Builder::new()
        .name(thread_name.to_string())
        .spawn(move || {
            let res = work();
            let _ = tx.send(res);
        });
    if spawn_res.is_err() {
        return None;
    }
    rx.recv_timeout(timeout).ok()
}

/// Schedules a deduplicated, bounded-concurrency STA background MSAA probe for `container_hwnd`.
/// Returns immediately (`< 0.05ms`) — NEVER calls MSAA synchronously or switches COM apartment on
/// the `dsb-uia-hover` MTA thread.
fn schedule_async_msaa_snapshot(container_hwnd: HWND, container_rect: ScreenRect) {
    let hwnd_raw = container_hwnd.0 as isize;
    if hwnd_raw == 0 {
        return;
    }
    let now = Instant::now();
    {
        let Ok(mut tr) = msaa_tracker().lock() else {
            return;
        };
        tr.slow_cooldowns
            .retain(|_, ts| now.saturating_duration_since(*ts) < MSAA_SLOW_COOLDOWN);
        if tr.inflight.contains(&hwnd_raw) || tr.slow_cooldowns.contains_key(&hwnd_raw) {
            return;
        }
        if MSAA_WORKERS_ACTIVE.fetch_add(1, Ordering::AcqRel) >= MSAA_MAX_CONCURRENT_WORKERS {
            MSAA_WORKERS_ACTIVE.fetch_sub(1, Ordering::AcqRel);
            return;
        }
        tr.inflight.insert(hwnd_raw);
    }

    let spawn_res = std::thread::Builder::new()
        .name("atp-msaa-sta".to_string())
        .spawn(move || {
            struct MsaaSlotGuard(isize);
            impl Drop for MsaaSlotGuard {
                fn drop(&mut self) {
                    if let Ok(mut tr) = msaa_tracker().lock() {
                        tr.inflight.remove(&self.0);
                    }
                    MSAA_WORKERS_ACTIVE.fetch_sub(1, Ordering::AcqRel);
                }
            }
            let _guard = MsaaSlotGuard(hwnd_raw);
            let t0 = Instant::now();
            let hw = HWND(hwnd_raw as *mut std::ffi::c_void);
            let (items, _count, _elapsed) =
                probe::probe_container_msaa_children(hw, container_rect);
            if t0.elapsed() > MSAA_STA_TIMEOUT {
                if let Ok(mut tr) = msaa_tracker().lock() {
                    tr.slow_cooldowns.insert(hwnd_raw, Instant::now());
                }
                return;
            }
            let entries = filter_probe_msaa_items(items, container_rect);
            let done_at = Instant::now();
            store_hitmap(ContainerHitMap {
                container_hwnd: hwnd_raw,
                container_rect,
                fingerprint_rect: ScreenRect {
                    x: 0,
                    y: 0,
                    w: 0,
                    h: 0,
                },
                visual_hash: 0,
                entries,
                built_at: done_at,
                validated_at: done_at,
                source: HitMapSource::MsaaSnapshot,
            });
        });

    if spawn_res.is_err() {
        if let Ok(mut tr) = msaa_tracker().lock() {
            tr.inflight.remove(&hwnd_raw);
        }
        MSAA_WORKERS_ACTIVE.fetch_sub(1, Ordering::AcqRel);
    }
}

/// L2: Non-blocking hover lookup into the cached MSAA Hit-Map.
/// STRICTLY NEVER invokes untimeouted MSAA synchronously on the caller thread (`dsb-uia-hover`
/// MTA) and NEVER calls `CoInitializeEx(COINIT_APARTMENTTHREADED)` on `dsb-uia-hover`. On cache
/// miss, schedules a deduplicated background STA task and returns immediately so hover falls
/// through to 0ms `StaticVisualHitMap` with zero stall.
pub fn lookup_or_build_msaa(
    container_hwnd: HWND,
    container_rect: ScreenRect,
    x: i32,
    y: i32,
) -> MsaaLookup {
    let hwnd_raw = container_hwnd.0 as isize;
    if hwnd_raw == 0 {
        return MsaaLookup::Unsupported;
    }
    if let Some(cached) = lookup_cached(hwnd_raw, container_rect, HitMapSource::MsaaSnapshot) {
        if cached.entries.is_empty() {
            return MsaaLookup::Unsupported;
        }
        return match find_entry_at(&cached.entries, x, y) {
            Some(e) => MsaaLookup::Hit(e),
            None => MsaaLookup::EmptyMargin,
        };
    }

    schedule_async_msaa_snapshot(container_hwnd, container_rect);
    MsaaLookup::Unsupported
}

/// Builds container MSAA entries inside an isolated dedicated STA worker thread with a hard
/// `MSAA_STA_TIMEOUT` (200ms) ceiling so callers (including MTA threads) never change COM
/// apartment mode and never block indefinitely on hung legacy windows.
pub fn build_msaa_entries(container_hwnd: HWND, container_rect: ScreenRect) -> Vec<HitMapEntry> {
    let hwnd_raw = container_hwnd.0 as isize;
    if hwnd_raw == 0 {
        return Vec::new();
    }
    let now = Instant::now();
    {
        let Ok(mut tr) = msaa_tracker().lock() else {
            return Vec::new();
        };
        tr.slow_cooldowns
            .retain(|_, ts| now.saturating_duration_since(*ts) < MSAA_SLOW_COOLDOWN);
        if tr.slow_cooldowns.contains_key(&hwnd_raw) {
            return Vec::new();
        }
        if MSAA_WORKERS_ACTIVE.fetch_add(1, Ordering::AcqRel) >= MSAA_MAX_CONCURRENT_WORKERS {
            MSAA_WORKERS_ACTIVE.fetch_sub(1, Ordering::AcqRel);
            return Vec::new();
        }
    }

    let res = run_isolated_sta_with_timeout("atp-msaa-sta", MSAA_STA_TIMEOUT, move || {
        struct ActiveGuard;
        impl Drop for ActiveGuard {
            fn drop(&mut self) {
                MSAA_WORKERS_ACTIVE.fetch_sub(1, Ordering::AcqRel);
            }
        }
        let _guard = ActiveGuard;
        let hw = HWND(hwnd_raw as *mut std::ffi::c_void);
        let (items, _count, _elapsed) = probe::probe_container_msaa_children(hw, container_rect);
        filter_probe_msaa_items(items, container_rect)
    });

    match res {
        Some(entries) => entries,
        None => {
            if let Ok(mut tr) = msaa_tracker().lock() {
                tr.slow_cooldowns.insert(hwnd_raw, Instant::now());
            }
            Vec::new()
        }
    }
}

#[inline]
fn channel_diff_rgb(p: &[u8; 4], bg: (u8, u8, u8)) -> i32 {
    (p[0] as i32 - bg.0 as i32)
        .abs()
        .max((p[1] as i32 - bg.1 as i32).abs())
        .max((p[2] as i32 - bg.2 as i32).abs())
}

type BgColorBins = HashMap<(u8, u8, u8), (u32, u64, u64, u64)>;
type PairedColumnSpan = (usize, usize, Option<Vec<(usize, usize)>>);

fn estimate_row_backgrounds(img: &RgbaImage) -> Vec<(u8, u8, u8)> {
    let w = img.width();
    let h = img.height();
    let step_x = (w / 320).clamp(1, 4);
    let mut row_bg = Vec::with_capacity(h as usize);
    let mut bins: BgColorBins = HashMap::new();
    for y in 0..h {
        bins.clear();
        let mut x = 0u32;
        while x < w {
            let p = img.get_pixel(x, y);
            let key = (p[0] >> 4, p[1] >> 4, p[2] >> 4);
            let e = bins.entry(key).or_insert((0, 0, 0, 0));
            e.0 += 1;
            e.1 += p[0] as u64;
            e.2 += p[1] as u64;
            e.3 += p[2] as u64;
            x += step_x;
        }
        if let Some((_, (cnt, sr, sg, sb))) = bins.iter().max_by_key(|(_, v)| v.0) {
            let c = (*cnt).max(1) as u64;
            row_bg.push(((sr / c) as u8, (sg / c) as u8, (sb / c) as u8));
        } else {
            row_bg.push((242, 242, 242));
        }
    }
    row_bg
}

fn estimate_col_backgrounds(img: &RgbaImage) -> Vec<(u8, u8, u8)> {
    let w = img.width();
    let h = img.height();
    let step_y = (h / 240).clamp(1, 4);
    let mut col_bg = Vec::with_capacity(w as usize);
    let mut bins: BgColorBins = HashMap::new();
    for x in 0..w {
        bins.clear();
        let mut y = 0u32;
        while y < h {
            let p = img.get_pixel(x, y);
            let key = (p[0] >> 4, p[1] >> 4, p[2] >> 4);
            let e = bins.entry(key).or_insert((0, 0, 0, 0));
            e.0 += 1;
            e.1 += p[0] as u64;
            e.2 += p[1] as u64;
            e.3 += p[2] as u64;
            y += step_y;
        }
        if let Some((_, (cnt, sr, sg, sb))) = bins.iter().max_by_key(|(_, v)| v.0) {
            let c = (*cnt).max(1) as u64;
            col_bg.push(((sr / c) as u8, (sg / c) as u8, (sb / c) as u8));
        } else {
            col_bg.push((242, 242, 242));
        }
    }
    col_bg
}

fn find_vertical_subbands(
    fg: &[bool],
    w: usize,
    sy0: usize,
    sy1: usize,
    x0: usize,
    x1: usize,
    min_gap: usize,
) -> Vec<(usize, usize)> {
    let mut bands = Vec::new();
    let mut in_v = false;
    let mut vs = 0usize;
    let mut vgap = 0usize;
    for y in sy0..sy1 {
        let mut ri = 0usize;
        let row_off = y * w;
        for x in x0..x1 {
            if fg[row_off + x] {
                ri += 1;
            }
        }
        if ri >= 2 {
            if !in_v {
                vs = y;
                in_v = true;
            }
            vgap = 0;
        } else if in_v {
            vgap += 1;
            if vgap >= min_gap {
                let ve = y + 1 - vgap;
                if ve.saturating_sub(vs) >= 6 {
                    bands.push((vs, ve));
                }
                in_v = false;
                vgap = 0;
            }
        }
    }
    if in_v {
        let ve = sy1.saturating_sub(vgap);
        if ve.saturating_sub(vs) >= 6 {
            bands.push((vs, ve));
        }
    }
    bands
}

/// Detects a small downward dropdown chevron (`▾`) near the bottom-center of a tall ribbon button
/// (like SolidWorks `圆角 ▾`, `异型孔向导 ▾`, `线性阵列 ▾`).
fn detect_bottom_chevron(
    fg: &[bool],
    w: usize,
    bx0: usize,
    bx1: usize,
    by0: usize,
    by1: usize,
) -> Option<(usize, usize)> {
    let bw = bx1.saturating_sub(bx0);
    let bh = by1.saturating_sub(by0);
    if bw < 24 || bh < 56 {
        return None;
    }
    // Look in the bottom 20px strip, horizontally centered
    let scan_y0 = by1.saturating_sub(18).max(by0 + bh * 2 / 3);
    let scan_y1 = by1.saturating_sub(2);
    let mid_x = (bx0 + bx1) / 2;
    let cx0 = mid_x.saturating_sub(10).max(bx0 + 4);
    let cx1 = (mid_x + 10).min(bx1.saturating_sub(4));
    if scan_y1 <= scan_y0 || cx1 <= cx0 {
        return None;
    }
    // Check there is a clean empty gap just above the chevron (separating caption text from `▾`)
    let gap_y0 = scan_y0.saturating_sub(5).max(by0);
    let mut has_gap_above = false;
    for y in gap_y0..scan_y0 {
        let mut ink = 0usize;
        for x in cx0..cx1 {
            if fg[y * w + x] {
                ink += 1;
            }
        }
        if ink == 0 {
            has_gap_above = true;
            break;
        }
    }
    if !has_gap_above {
        return None;
    }
    // Count a small compact triangular cluster (4..36 foreground pixels, width 3..11, height 2..7)
    let mut min_x = cx1;
    let mut max_x = cx0;
    let mut min_y = scan_y1;
    let mut max_y = scan_y0;
    let mut count = 0usize;
    for y in scan_y0..scan_y1 {
        for x in cx0..cx1 {
            if fg[y * w + x] {
                min_x = min_x.min(x);
                max_x = max_x.max(x + 1);
                min_y = min_y.min(y);
                max_y = max_y.max(y + 1);
                count += 1;
            }
        }
    }
    let cw = max_x.saturating_sub(min_x);
    let ch = max_y.saturating_sub(min_y);
    if (4..=40).contains(&count) && (3..=12).contains(&cw) && (2..=8).contains(&ch) {
        Some(((min_x + max_x) / 2, (min_y + max_y) / 2))
    } else {
        None
    }
}

/// Detects a small right-pointing submenu arrow (`▸`) near the right edge of a menu row.
fn detect_right_submenu_arrow(
    fg: &[bool],
    w: usize,
    row_x0: usize,
    row_x1: usize,
    row_y0: usize,
    row_y1: usize,
) -> bool {
    let rw = row_x1.saturating_sub(row_x0);
    let rh = row_y1.saturating_sub(row_y0);
    if rw < 60 || rh < 14 {
        return false;
    }
    let ax0 = row_x1.saturating_sub(24).max(row_x0 + rw * 3 / 4);
    let ax1 = row_x1.saturating_sub(3);
    if ax1 <= ax0 {
        return false;
    }
    // Verify a clean gap (at least 6px) immediately to the left of the arrow cluster
    let gap_x0 = ax0.saturating_sub(8).max(row_x0);
    let mut empty_cols = 0usize;
    for x in gap_x0..ax0 {
        let mut ink = 0usize;
        for y in row_y0..row_y1 {
            if fg[y * w + x] {
                ink += 1;
            }
        }
        if ink == 0 {
            empty_cols += 1;
        }
    }
    if empty_cols < 4 {
        return false;
    }
    let mut min_x = ax1;
    let mut max_x = ax0;
    let mut min_y = row_y1;
    let mut max_y = row_y0;
    let mut count = 0usize;
    for y in (row_y0 + 2)..row_y1.saturating_sub(2) {
        for x in ax0..ax1 {
            if fg[y * w + x] {
                min_x = min_x.min(x);
                max_x = max_x.max(x + 1);
                min_y = min_y.min(y);
                max_y = max_y.max(y + 1);
                count += 1;
            }
        }
    }
    let cw = max_x.saturating_sub(min_x);
    let ch = max_y.saturating_sub(min_y);
    (4..=45).contains(&count) && (2..=9).contains(&cw) && (4..=14).contains(&ch)
}

/// Automatically classifies a container's UI geometry from its dimensions, class name, and popup flag.
pub fn classify_container_layout(
    rect: ScreenRect,
    class_hint: &str,
    is_popup_menu: bool,
) -> ContainerLayoutKind {
    let cls = class_hint.to_ascii_lowercase();
    if is_popup_menu
        || cls == "#32768"
        || cls.contains("popup")
        || cls.contains("systreeview32")
        || cls.contains("menu")
    {
        return ContainerLayoutKind::TreeOrMenuRows;
    }
    if rect.w <= 76 && rect.h >= rect.w * 2 && rect.h >= 80 {
        return ContainerLayoutKind::VerticalIconStrip;
    }
    if cls.contains("syslistview32") && rect.w >= 140 && rect.h >= 140 {
        return ContainerLayoutKind::IconCardGrid;
    }
    if cls.contains("toolbar")
        || cls.contains("afx:toolbar")
        || cls.contains("afxcontrolbar")
        || cls.contains("rebarwindow32")
        || (rect.w >= rect.h * 2 && rect.h <= 180)
    {
        return ContainerLayoutKind::HorizontalRibbon;
    }
    if rect.h > rect.w && rect.w >= 140 && rect.w <= 420 {
        return ContainerLayoutKind::TreeOrMenuRows;
    }
    if rect.w >= 180 && rect.h >= 180 {
        return ContainerLayoutKind::IconCardGrid;
    }
    ContainerLayoutKind::HorizontalRibbon
}

/// Layout 1 — Horizontal Ribbon / Toolbar (verified 39/39 on real SolidWorks 2026 CommandManager).
pub fn segment_horizontal_ribbon_entries(
    img: &RgbaImage,
    origin_x: i32,
    origin_y: i32,
) -> Vec<HitMapEntry> {
    let w = img.width() as usize;
    let h = img.height() as usize;
    if w < 24 || h < 16 {
        return Vec::new();
    }

    let row_bg = estimate_row_backgrounds(img);
    let mut fg = vec![false; w * h];
    let mut row_ink = vec![0usize; h];
    for (y, &bg) in row_bg.iter().enumerate() {
        let mut rc = 0usize;
        let row_off = y * w;
        for x in 0..w {
            let p = img.get_pixel(x as u32, y as u32).0;
            if channel_diff_rgb(&p, bg) >= 20 {
                fg[row_off + x] = true;
                rc += 1;
            }
        }
        row_ink[y] = rc;
    }

    for (y, ink) in row_ink.iter_mut().enumerate() {
        if *ink * 10 >= w * 7 {
            let row_off = y * w;
            for x in 0..w {
                fg[row_off + x] = false;
            }
            *ink = 0;
        }
    }

    let mut bg_strips: Vec<(usize, usize)> = Vec::new();
    let mut s0 = 0usize;
    for y in 1..h {
        let prev = row_bg[y - 1];
        let cur = row_bg[y];
        let jump = (cur.0 as i32 - prev.0 as i32)
            .abs()
            .max((cur.1 as i32 - prev.1 as i32).abs())
            .max((cur.2 as i32 - prev.2 as i32).abs());
        if jump >= 18 {
            if y.saturating_sub(s0) >= 14 {
                bg_strips.push((s0, y));
            }
            s0 = y;
        }
    }
    if h.saturating_sub(s0) >= 14 {
        bg_strips.push((s0, h));
    }
    if bg_strips.is_empty() {
        bg_strips.push((0, h));
    }

    let mut strips: Vec<(usize, usize)> = Vec::new();
    for (bs0, bs1) in bg_strips {
        if bs1 - bs0 <= 120 {
            strips.push((bs0, bs1));
            continue;
        }
        let min_ink = (w / 140).max(2);
        let mut cur_s = bs0;
        let mut in_b = false;
        let mut gap = 0usize;
        for (y, &ink) in row_ink.iter().enumerate().take(bs1).skip(bs0) {
            if ink >= min_ink {
                if !in_b {
                    cur_s = y;
                    in_b = true;
                }
                gap = 0;
            } else if in_b {
                gap += 1;
                if gap >= 8 {
                    let end = y + 1 - gap;
                    if end.saturating_sub(cur_s) >= 14 {
                        strips.push((cur_s, end));
                    }
                    in_b = false;
                    gap = 0;
                }
            }
        }
        if in_b {
            let end = bs1.saturating_sub(gap);
            if end.saturating_sub(cur_s) >= 14 {
                strips.push((cur_s, end));
            }
        }
    }

    let mut out = Vec::new();
    for (sy0, sy1) in strips {
        let sh = sy1.saturating_sub(sy0);
        if !(14..=220).contains(&sh) {
            continue;
        }

        let mut col_ink = vec![0usize; w];
        for y in sy0..sy1 {
            let row_off = y * w;
            for x in 0..w {
                if fg[row_off + x] {
                    col_ink[x] += 1;
                }
            }
        }

        let orig_cols = col_ink.clone();
        for x in 0..w {
            if orig_cols[x] * 100 >= sh * 55 {
                let lc = (x >= 2 && orig_cols[x - 2] <= 2)
                    || (x >= 3 && orig_cols[x - 3] <= 2 && orig_cols[x - 1] * 100 >= sh * 55);
                let rc = (x + 2 < w && orig_cols[x + 2] <= 2)
                    || (x + 3 < w && orig_cols[x + 3] <= 2 && orig_cols[x + 1] * 100 >= sh * 55);
                if lc && rc {
                    col_ink[x] = 0;
                    for y in sy0..sy1 {
                        fg[y * w + x] = false;
                    }
                }
            }
        }

        let mut raw_cols: Vec<(usize, usize)> = Vec::new();
        let mut in_c = false;
        let mut cs = 0usize;
        let mut gap = 0usize;
        for (x, &ci) in col_ink.iter().enumerate() {
            if ci >= 2 {
                if !in_c {
                    cs = x;
                    in_c = true;
                }
                gap = 0;
            } else if in_c {
                gap += 1;
                if gap >= 5 {
                    let ce = x + 1 - gap;
                    if ce.saturating_sub(cs) >= 8 {
                        raw_cols.push((cs, ce));
                    }
                    in_c = false;
                    gap = 0;
                }
            }
        }
        if in_c {
            let ce = w.saturating_sub(gap);
            if ce.saturating_sub(cs) >= 8 {
                raw_cols.push((cs, ce));
            }
        }

        let mut paired: Vec<PairedColumnSpan> = Vec::new();
        let mut idx = 0usize;
        while idx < raw_cols.len() {
            let (c0, c1) = raw_cols[idx];
            let cw = c1 - c0;
            if idx + 1 < raw_cols.len() && sh >= 56 && cw <= 28 {
                let (nc0, nc1) = raw_cols[idx + 1];
                let gap_lr = nc0.saturating_sub(c1);
                if gap_lr <= 12 {
                    let rvb = find_vertical_subbands(&fg, w, sy0, sy1, nc0, nc1, 3);
                    if matches!(rvb.len(), 2 | 3)
                        && rvb.iter().all(|&(vs, ve)| (10..=28).contains(&(ve - vs)))
                    {
                        paired.push((c0, nc1, Some(rvb)));
                        idx += 2;
                        continue;
                    }
                }
            }
            if let Some(prev) = paired.last_mut() {
                if prev.2.is_none()
                    && cw <= 14
                    && c0.saturating_sub(prev.1) <= 6
                    && c1.saturating_sub(prev.0) <= 280
                {
                    prev.1 = c1;
                    idx += 1;
                    continue;
                }
            }
            paired.push((c0, c1, None));
            idx += 1;
        }

        let is_top_menu_strip = sy0 <= 36 && sh <= 36;
        for (c0, c1, stacked_vbands) in paired {
            if let Some(vbands) = stacked_vbands {
                let n_rows = vbands.len();
                for r_idx in 0..n_rows {
                    let ry0 = sy0 + (sh * r_idx) / n_rows;
                    let ry1 = sy0 + (sh * (r_idx + 1)) / n_rows;
                    let mut tx0 = c1;
                    let mut tx1 = c0;
                    let mut ty0 = ry1;
                    let mut ty1 = ry0;
                    for y in ry0..ry1 {
                        let row_off = y * w;
                        for x in c0..c1 {
                            if fg[row_off + x] {
                                tx0 = tx0.min(x);
                                tx1 = tx1.max(x + 1);
                                ty0 = ty0.min(y);
                                ty1 = ty1.max(y + 1);
                            }
                        }
                    }
                    if tx1 > tx0 && ty1 > ty0 {
                        let pad_y = if n_rows >= 3 { 1 } else { 2 };
                        let row_min_y = ry0.max(sy0 + 1);
                        let row_max_y = ry1.min(sy1.saturating_sub(1));
                        let bx0 = tx0.saturating_sub(3);
                        let bx1 = (tx1 + 4).min(w);
                        let by0 = ty0.saturating_sub(pad_y).max(row_min_y);
                        let by1 = (ty1 + pad_y).min(row_max_y.max(by0 + 1));
                        let bw = (bx1 - bx0) as i32;
                        let bh = (by1 - by0) as i32;
                        if (14..=360).contains(&bw) && (14..=192).contains(&bh) {
                            out.push(HitMapEntry {
                                rect: ScreenRect {
                                    x: origin_x + bx0 as i32,
                                    y: origin_y + by0 as i32,
                                    w: bw,
                                    h: bh,
                                },
                                label: String::new(),
                                description: String::new(),
                                role: "Button".to_string(),
                                source: HitMapSource::StaticVisual,
                                is_expandable: false,
                                trigger_pt: None,
                                default_action: String::new(),
                            });
                        }
                    }
                }
            } else {
                let vb = find_vertical_subbands(&fg, w, sy0, sy1, c0, c1, 3);
                if vb.is_empty() {
                    continue;
                }
                let is_bridged_stacked = sh >= 56
                    && ((c1 - c0) >= 48 || ((14..48).contains(&(c1 - c0)) && vb.len() == 3))
                    && matches!(vb.len(), 2 | 3)
                    && vb.iter().all(|&(vs, ve)| (12..=28).contains(&(ve - vs)));
                if is_bridged_stacked {
                    let pad_y = if vb.len() >= 3 { 1 } else { 2 };
                    for (r_idx, &(vs, ve)) in vb.iter().enumerate() {
                        let part_top = if r_idx == 0 {
                            sy0 + 1
                        } else {
                            (vb[r_idx - 1].1 + vs) / 2
                        };
                        let part_bot = if r_idx + 1 >= vb.len() {
                            sy1.saturating_sub(1)
                        } else {
                            (ve + vb[r_idx + 1].0) / 2
                        };
                        let mut tx0 = c1;
                        let mut tx1 = c0;
                        for y in vs..ve {
                            let row_off = y * w;
                            for x in c0..c1 {
                                if fg[row_off + x] {
                                    tx0 = tx0.min(x);
                                    tx1 = tx1.max(x + 1);
                                }
                            }
                        }
                        if tx1 > tx0 {
                            let bx0 = tx0.saturating_sub(3);
                            let bx1 = (tx1 + 4).min(w);
                            let by0 = vs.saturating_sub(pad_y).max(part_top);
                            let by1 = (ve + pad_y).min(part_bot.max(by0 + 1));
                            let bw = (bx1 - bx0) as i32;
                            let bh = (by1 - by0) as i32;
                            if (14..=360).contains(&bw) && (14..=192).contains(&bh) {
                                out.push(HitMapEntry {
                                    rect: ScreenRect {
                                        x: origin_x + bx0 as i32,
                                        y: origin_y + by0 as i32,
                                        w: bw,
                                        h: bh,
                                    },
                                    label: String::new(),
                                    description: String::new(),
                                    role: "Button".to_string(),
                                    source: HitMapSource::StaticVisual,
                                    is_expandable: false,
                                    trigger_pt: None,
                                    default_action: String::new(),
                                });
                            }
                        }
                    }
                    continue;
                }
                let bx0 = c0.saturating_sub(4);
                let bx1 = (c1 + 4).min(w);
                let (by0, by1) = if sh >= 56 {
                    (sy0 + 2, sy1.saturating_sub(2).max(sy0 + 16))
                } else {
                    (
                        vb[0].0.saturating_sub(2).max(sy0),
                        (vb[vb.len() - 1].1 + 2).min(sy1),
                    )
                };
                let bw = (bx1 - bx0) as i32;
                let bh = (by1 - by0) as i32;
                if (14..=360).contains(&bw) && (14..=192).contains(&bh) {
                    let chev = detect_bottom_chevron(&fg, w, bx0, bx1, by0, by1);
                    let (is_expandable, trigger_pt, role) = if let Some((cx, cy)) = chev {
                        (
                            true,
                            Some((origin_x + cx as i32, origin_y + cy as i32)),
                            "SplitButton".to_string(),
                        )
                    } else if is_top_menu_strip && (24..=140).contains(&bw) {
                        (
                            true,
                            Some((
                                origin_x + ((bx0 + bx1) / 2) as i32,
                                origin_y + ((by0 + by1) / 2) as i32,
                            )),
                            "MenuItem".to_string(),
                        )
                    } else {
                        (false, None, "Button".to_string())
                    };
                    out.push(HitMapEntry {
                        rect: ScreenRect {
                            x: origin_x + bx0 as i32,
                            y: origin_y + by0 as i32,
                            w: bw,
                            h: bh,
                        },
                        label: String::new(),
                        description: String::new(),
                        role,
                        source: HitMapSource::StaticVisual,
                        is_expandable,
                        trigger_pt,
                        default_action: String::new(),
                    });
                }
            }
        }
    }

    out
}

/// Backward-compatible rect-only wrapper for Horizontal Ribbon segmentation.
pub fn segment_static_toolbar_buttons_in_rgba(
    img: &RgbaImage,
    origin_x: i32,
    origin_y: i32,
) -> Vec<ScreenRect> {
    segment_horizontal_ribbon_entries(img, origin_x, origin_y)
        .into_iter()
        .map(|e| e.rect)
        .collect()
}

/// Layout 2 — Vertical Icon Strip (e.g., SolidWorks Right Task Pane narrow edge bar, PS/Blender side toolbars).
pub fn segment_vertical_icon_strip_entries(
    img: &RgbaImage,
    origin_x: i32,
    origin_y: i32,
) -> Vec<HitMapEntry> {
    let w = img.width() as usize;
    let h = img.height() as usize;
    if w < 14 || h < 28 {
        return Vec::new();
    }
    let col_bg = estimate_col_backgrounds(img);
    let mut fg = vec![false; w * h];
    let mut row_ink = vec![0usize; h];
    for y in 0..h {
        let mut rc = 0usize;
        for (x, &bg) in col_bg.iter().enumerate() {
            let p = img.get_pixel(x as u32, y as u32).0;
            if channel_diff_rgb(&p, bg) >= 20 {
                fg[y * w + x] = true;
                rc += 1;
            }
        }
        row_ink[y] = rc;
    }
    // Clear thin horizontal divider lines
    let orig_rows = row_ink.clone();
    for y in 0..h {
        if orig_rows[y] * 10 >= w * 6 {
            let up_clear = y >= 2 && orig_rows[y - 2] <= 2;
            let dn_clear = y + 2 < h && orig_rows[y + 2] <= 2;
            if up_clear && dn_clear {
                row_ink[y] = 0;
            }
        }
    }

    let mut out = Vec::new();
    let mut in_r = false;
    let mut rs = 0usize;
    let mut gap = 0usize;
    for (y, &ri) in row_ink.iter().enumerate() {
        if ri >= 2 {
            if !in_r {
                rs = y;
                in_r = true;
            }
            gap = 0;
        } else if in_r {
            gap += 1;
            if gap >= 4 {
                let re = y + 1 - gap;
                if re.saturating_sub(rs) >= 10 {
                    let by0 = rs.saturating_sub(3);
                    let by1 = (re + 3).min(h);
                    let bw = w.saturating_sub(2).max(14) as i32;
                    let bh = (by1 - by0) as i32;
                    if (14..=96).contains(&bw) && (14..=96).contains(&bh) {
                        out.push(HitMapEntry {
                            rect: ScreenRect {
                                x: origin_x + 1,
                                y: origin_y + by0 as i32,
                                w: bw,
                                h: bh,
                            },
                            label: String::new(),
                            description: String::new(),
                            role: "Button".to_string(),
                            source: HitMapSource::StaticVisual,
                            is_expandable: false,
                            trigger_pt: None,
                            default_action: String::new(),
                        });
                    }
                }
                in_r = false;
                gap = 0;
            }
        }
    }
    if in_r {
        let re = h.saturating_sub(gap);
        if re.saturating_sub(rs) >= 10 {
            let by0 = rs.saturating_sub(3);
            let by1 = (re + 3).min(h);
            let bw = w.saturating_sub(2).max(14) as i32;
            let bh = (by1 - by0) as i32;
            if (14..=96).contains(&bw) && (14..=96).contains(&bh) {
                out.push(HitMapEntry {
                    rect: ScreenRect {
                        x: origin_x + 1,
                        y: origin_y + by0 as i32,
                        w: bw,
                        h: bh,
                    },
                    label: String::new(),
                    description: String::new(),
                    role: "Button".to_string(),
                    source: HitMapSource::StaticVisual,
                    is_expandable: false,
                    trigger_pt: None,
                    default_action: String::new(),
                });
            }
        }
    }
    out
}

/// Layout 3 — Tree Rows & Popup Menu Lists (SolidWorks FeatureManager `SysTreeView32`, Design Library tree,
/// and 1st/2nd/3rd-level dropdown popup menus `#32768` / `Afx:` / `BCGP`).
pub fn segment_tree_or_menu_rows_entries(
    img: &RgbaImage,
    origin_x: i32,
    origin_y: i32,
    is_popup_menu: bool,
) -> Vec<HitMapEntry> {
    let w = img.width() as usize;
    let h = img.height() as usize;
    if w < 40 || h < 18 {
        return Vec::new();
    }
    let row_bg = estimate_row_backgrounds(img);
    let mut fg = vec![false; w * h];
    let mut row_ink = vec![0usize; h];
    // Ignore 2px outer border frame common on popup menus & tree panes
    let x_start = 3usize.min(w);
    let x_end = w.saturating_sub(3).max(x_start);
    let inner_w = x_end.saturating_sub(x_start).max(1);
    for (y, &bg) in row_bg.iter().enumerate() {
        let mut rc = 0usize;
        let row_off = y * w;
        for x in x_start..x_end {
            let p = img.get_pixel(x as u32, y as u32).0;
            if channel_diff_rgb(&p, bg) >= 22 {
                fg[row_off + x] = true;
                rc += 1;
            }
        }
        row_ink[y] = rc;
    }

    // Clear 1-2px horizontal menu separators (wide thin horizontal rule)
    let orig = row_ink.clone();
    for y in 0..h {
        if orig[y] * 10 >= inner_w * 5 {
            let up_thin = y >= 2 && orig[y - 2] * 10 < inner_w * 4;
            let dn_thin = y + 2 < h && orig[y + 2] * 10 < inner_w * 4;
            if up_thin && dn_thin {
                row_ink[y] = 0;
                for x in x_start..x_end {
                    fg[y * w + x] = false;
                }
            }
        }
    }

    let mut rows: Vec<(usize, usize)> = Vec::new();
    let mut in_r = false;
    let mut rs = 0usize;
    let mut gap = 0usize;
    for (y, &ink) in row_ink.iter().enumerate().take(h.saturating_sub(2)).skip(2) {
        if ink >= 3 {
            if !in_r {
                rs = y;
                in_r = true;
            }
            gap = 0;
        } else if in_r {
            gap += 1;
            if gap >= 3 {
                let re = y + 1 - gap;
                if re.saturating_sub(rs) >= 8 {
                    rows.push((rs, re));
                }
                in_r = false;
                gap = 0;
            }
        }
    }
    if in_r {
        let re = h.saturating_sub(2 + gap);
        if re.saturating_sub(rs) >= 8 {
            rows.push((rs, re));
        }
    }

    let mut out = Vec::new();
    for (rs, re) in rows {
        let raw_h = re - rs;
        // If a single contiguous band is taller than 2 normal rows (e.g. tight icons touching vertically),
        // split uniformly by typical tree/menu row pitch (~22px)
        let sub_rows: Vec<(usize, usize)> = if raw_h > 44 && raw_h <= 400 {
            let n = ((raw_h as f32) / 22.0).round().max(2.0) as usize;
            (0..n)
                .map(|i| (rs + (raw_h * i) / n, rs + (raw_h * (i + 1)) / n))
                .collect()
        } else {
            vec![(rs, re)]
        };

        for (y0, y1) in sub_rows {
            let by0 = y0.saturating_sub(2).max(1);
            let by1 = (y1 + 2).min(h.saturating_sub(1));
            let bh = (by1 - by0) as i32;
            if !(14..=46).contains(&bh) {
                continue;
            }
            // For popup menus, span full clean inner width; for FeatureTree rows, snap tightly to content + clean margin
            let (bx0, bx1) = if is_popup_menu {
                (x_start, x_end)
            } else {
                let mut tx0 = x_end;
                let mut tx1 = x_start;
                for y in y0..y1 {
                    let row_off = y * w;
                    for x in x_start..x_end {
                        if fg[row_off + x] {
                            tx0 = tx0.min(x);
                            tx1 = tx1.max(x + 1);
                        }
                    }
                }
                if tx1 <= tx0 {
                    continue;
                }
                (tx0.saturating_sub(6).max(2), (tx1 + 10).min(x_end))
            };
            let bw = (bx1 - bx0) as i32;
            if !(24..=640).contains(&bw) {
                continue;
            }
            let has_submenu = is_popup_menu && detect_right_submenu_arrow(&fg, w, bx0, bx1, by0, by1);
            let trigger_pt = if has_submenu {
                Some((
                    origin_x + ((bx0 + bx1) / 2) as i32,
                    origin_y + ((by0 + by1) / 2) as i32,
                ))
            } else {
                None
            };
            out.push(HitMapEntry {
                rect: ScreenRect {
                    x: origin_x + bx0 as i32,
                    y: origin_y + by0 as i32,
                    w: bw,
                    h: bh,
                },
                label: String::new(),
                description: String::new(),
                role: if is_popup_menu {
                    "MenuItem".to_string()
                } else {
                    "TreeItem".to_string()
                },
                source: HitMapSource::StaticVisual,
                is_expandable: has_submenu,
                trigger_pt,
                default_action: String::new(),
            });
        }
    }
    out
}

/// Layout 4 — 2D Icon Card Grid (e.g., SolidWorks Design Library `Favorites / ANSI / GB / ISO / SKF`,
/// file thumbnail galleries, asset browsers).
pub fn segment_icon_card_grid_entries(
    img: &RgbaImage,
    origin_x: i32,
    origin_y: i32,
) -> Vec<HitMapEntry> {
    let w = img.width() as usize;
    let h = img.height() as usize;
    if w < 60 || h < 60 {
        return Vec::new();
    }
    let row_bg = estimate_row_backgrounds(img);
    let mut fg = vec![false; w * h];
    let mut row_ink = vec![0usize; h];
    for (y, &bg) in row_bg.iter().enumerate() {
        let mut rc = 0usize;
        let row_off = y * w;
        for x in 0..w {
            let p = img.get_pixel(x as u32, y as u32).0;
            if channel_diff_rgb(&p, bg) >= 20 {
                fg[row_off + x] = true;
                rc += 1;
            }
        }
        row_ink[y] = rc;
    }

    // Step 1: Segment horizontal card rows (gap >= 5px, then merge icon band + caption band below it)
    let mut raw_bands: Vec<(usize, usize)> = Vec::new();
    let mut in_b = false;
    let mut bs = 0usize;
    let mut gap = 0usize;
    for (y, &ri) in row_ink.iter().enumerate() {
        if ri >= 4 {
            if !in_b {
                bs = y;
                in_b = true;
            }
            gap = 0;
        } else if in_b {
            gap += 1;
            if gap >= 5 {
                let be = y + 1 - gap;
                if be.saturating_sub(bs) >= 8 {
                    raw_bands.push((bs, be));
                }
                in_b = false;
                gap = 0;
            }
        }
    }
    if in_b {
        let be = h.saturating_sub(gap);
        if be.saturating_sub(bs) >= 8 {
            raw_bands.push((bs, be));
        }
    }

    // Merge icon row (24..72px) + caption row (8..26px) separated by <= 14px gap
    let mut card_rows: Vec<(usize, usize)> = Vec::new();
    let mut i = 0usize;
    while i < raw_bands.len() {
        let (r0, r1) = raw_bands[i];
        let rh = r1 - r0;
        if i + 1 < raw_bands.len() {
            let (nr0, nr1) = raw_bands[i + 1];
            let nrh = nr1 - nr0;
            let vgap = nr0.saturating_sub(r1);
            if (20..=80).contains(&rh) && (8..=30).contains(&nrh) && vgap <= 14 {
                card_rows.push((r0, nr1));
                i += 2;
                continue;
            }
        }
        card_rows.push((r0, r1));
        i += 1;
    }

    // Step 2: Inside each card row, project columns (gap >= 8px between adjacent cards)
    let mut out = Vec::new();
    for (ry0, ry1) in card_rows {
        let rh = ry1 - ry0;
        if !(24..=160).contains(&rh) {
            continue;
        }
        let mut col_ink = vec![0usize; w];
        for y in ry0..ry1 {
            let row_off = y * w;
            for x in 0..w {
                if fg[row_off + x] {
                    col_ink[x] += 1;
                }
            }
        }
        let mut in_c = false;
        let mut cs = 0usize;
        let mut cgap = 0usize;
        for (x, &ci) in col_ink.iter().enumerate() {
            if ci >= 2 {
                if !in_c {
                    cs = x;
                    in_c = true;
                }
                cgap = 0;
            } else if in_c {
                cgap += 1;
                if cgap >= 8 {
                    let ce = x + 1 - cgap;
                    if ce.saturating_sub(cs) >= 20 {
                        let bx0 = cs.saturating_sub(5);
                        let bx1 = (ce + 5).min(w);
                        let by0 = ry0.saturating_sub(4);
                        let by1 = (ry1 + 4).min(h);
                        let bw = (bx1 - bx0) as i32;
                        let bh = (by1 - by0) as i32;
                        if (24..=240).contains(&bw) && (24..=180).contains(&bh) {
                            out.push(HitMapEntry {
                                rect: ScreenRect {
                                    x: origin_x + bx0 as i32,
                                    y: origin_y + by0 as i32,
                                    w: bw,
                                    h: bh,
                                },
                                label: String::new(),
                                description: String::new(),
                                role: "GridItem".to_string(),
                                source: HitMapSource::StaticVisual,
                                is_expandable: false,
                                trigger_pt: None,
                                default_action: String::new(),
                            });
                        }
                    }
                    in_c = false;
                    cgap = 0;
                }
            }
        }
        if in_c {
            let ce = w.saturating_sub(cgap);
            if ce.saturating_sub(cs) >= 20 {
                let bx0 = cs.saturating_sub(5);
                let bx1 = (ce + 5).min(w);
                let by0 = ry0.saturating_sub(4);
                let by1 = (ry1 + 4).min(h);
                let bw = (bx1 - bx0) as i32;
                let bh = (by1 - by0) as i32;
                if (24..=240).contains(&bw) && (24..=180).contains(&bh) {
                    out.push(HitMapEntry {
                        rect: ScreenRect {
                            x: origin_x + bx0 as i32,
                            y: origin_y + by0 as i32,
                            w: bw,
                            h: bh,
                        },
                        label: String::new(),
                        description: String::new(),
                        role: "GridItem".to_string(),
                        source: HitMapSource::StaticVisual,
                        is_expandable: false,
                        trigger_pt: None,
                        default_action: String::new(),
                    });
                }
            }
        }
    }
    out
}

/// Segments left slide-thumbnail strips (e.g., WPS Presentation / PowerPoint `"wps-slide-thumbs"`)
/// into individual thumbnail cards using far-left gutter background estimation, vertical band
/// projection, tight column occupancy, and active border chroma detection.
pub fn segment_slide_thumbnail_strip_entries(
    img: &RgbaImage,
    origin_x: i32,
    origin_y: i32,
) -> Vec<HitMapEntry> {
    let w = img.width() as usize;
    let h = img.height() as usize;
    if w < 80 || h < 80 {
        return Vec::new();
    }

    // 1. Sample far-left gutter margin to estimate strip background color robustly in both Light
    // (#F2F3F5) and Dark themes without being poisoned by wide white slide cards.
    let gx0 = 3usize.min(w.saturating_sub(1));
    let gx1 = 12usize.min((w / 10).max(4)).min(w);
    let gy0 = (h / 10).min(h.saturating_sub(1));
    let gy1 = ((h * 9) / 10).max(gy0 + 1).min(h);
    let mut rs = Vec::new();
    let mut gs = Vec::new();
    let mut bs = Vec::new();
    let mut sy = gy0;
    while sy < gy1 {
        for sx in gx0..gx1 {
            let p = img.get_pixel(sx as u32, sy as u32).0;
            rs.push(p[0]);
            gs.push(p[1]);
            bs.push(p[2]);
        }
        sy += 4;
    }
    let gutter_bg = if rs.is_empty() {
        (242u8, 243u8, 245u8)
    } else {
        rs.sort_unstable();
        gs.sort_unstable();
        bs.sort_unstable();
        let mid = rs.len() / 2;
        (rs[mid], gs[mid], bs[mid])
    };

    // 2. Scan rows across x = 15%..85% to detect vertical slide thumbnail card bands.
    let sx0 = (w * 15) / 100;
    let sx1 = ((w * 85) / 100).max(sx0 + 1).min(w);
    let span_x = sx1 - sx0;
    let mut active_rows = vec![false; h];
    for (y, flag) in active_rows.iter_mut().enumerate() {
        let mut diff_cnt = 0usize;
        for x in sx0..sx1 {
            let p = img.get_pixel(x as u32, y as u32).0;
            if channel_diff_rgb(&p, gutter_bg) >= 8 {
                diff_cnt += 1;
            }
        }
        *flag = diff_cnt * 100 >= span_x * 40;
    }

    let max_card_h = ((w as i32 * 120) / 100).max(260);
    let mut raw_bands: Vec<(usize, usize)> = Vec::new();
    let mut in_band = false;
    let mut band_start = 0usize;
    let mut gap = 0usize;
    for (y, &active) in active_rows.iter().enumerate() {
        if active {
            if !in_band {
                band_start = y;
                in_band = true;
            }
            gap = 0;
        } else if in_band {
            gap += 1;
            if gap >= 5 {
                let band_end = y + 1 - gap;
                let bh = band_end.saturating_sub(band_start) as i32;
                if (40..=max_card_h).contains(&bh) {
                    raw_bands.push((band_start, band_end));
                }
                in_band = false;
                gap = 0;
            }
        }
    }
    if in_band {
        let band_end = h.saturating_sub(gap);
        let bh = band_end.saturating_sub(band_start) as i32;
        if (40..=max_card_h).contains(&bh) {
            raw_bands.push((band_start, band_end));
        }
    }

    // 3. Tighten horizontal bounds per vertical band using >=60% column occupancy.
    let mut cards: Vec<(usize, usize, i32, i32)> = Vec::new();
    for (by0, by1) in raw_bands {
        let bh = by1 - by0;
        let mut best_run: Option<(usize, usize)> = None;
        let mut cur_start: Option<usize> = None;
        for x in 0..w {
            let mut col_cnt = 0usize;
            for y in by0..by1 {
                let p = img.get_pixel(x as u32, y as u32).0;
                if channel_diff_rgb(&p, gutter_bg) >= 8 {
                    col_cnt += 1;
                }
            }
            let col_active = col_cnt * 100 >= bh * 60;
            if col_active {
                if cur_start.is_none() {
                    cur_start = Some(x);
                }
            } else if let Some(cs) = cur_start.take() {
                if best_run.is_none_or(|(bs, be)| x - cs > be - bs) {
                    best_run = Some((cs, x));
                }
            }
        }
        if let Some(cs) = cur_start {
            if best_run.is_none_or(|(bs, be)| w - cs > be - bs) {
                best_run = Some((cs, w));
            }
        }
        let Some((bx0, bx1)) = best_run else {
            continue;
        };
        let card_w = (bx1 - bx0) as i32;
        let card_h = bh as i32;
        let max_card_w = ((w * 94) / 100) as i32;
        if card_w < 60 || card_w > max_card_w {
            continue;
        }
        let aspect = card_w as f32 / card_h.max(1) as f32;
        if !(0.55..=2.6).contains(&aspect) {
            continue;
        }
        cards.push((bx0, by0, card_w, card_h));
    }

    if cards.is_empty() {
        return Vec::new();
    }

    // 4. Compute 2px outer perimeter mean chroma per card to locate the active highlight border.
    let mut chromas: Vec<f32> = Vec::with_capacity(cards.len());
    for &(bx0, by0, card_w, card_h) in &cards {
        let cw = card_w as usize;
        let ch = card_h as usize;
        let mut sum = 0f64;
        let mut cnt = 0usize;
        for dy in 0..ch {
            let y = (by0 + dy) as u32;
            let on_y_ring = dy < 2 || dy >= ch.saturating_sub(2);
            for dx in 0..cw {
                if !on_y_ring && dx >= 2 && dx < cw.saturating_sub(2) {
                    continue;
                }
                let x = (bx0 + dx) as u32;
                let p = img.get_pixel(x, y).0;
                let max_c = p[0].max(p[1]).max(p[2]) as i32;
                let min_c = p[0].min(p[1]).min(p[2]) as i32;
                sum += (max_c - min_c) as f64;
                cnt += 1;
            }
        }
        let mean_chroma = if cnt > 0 { (sum / cnt as f64) as f32 } else { 0.0 };
        chromas.push(mean_chroma);
    }

    let mut sorted_chromas = chromas.clone();
    sorted_chromas.sort_by(|a, b| a.total_cmp(b));
    let median_chroma = sorted_chromas[sorted_chromas.len() / 2];
    let active_idx = chromas
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| a.total_cmp(b))
        .and_then(|(idx, &max_c)| {
            if max_c >= 45.0 && (cards.len() == 1 || max_c >= median_chroma + 25.0) {
                Some(idx)
            } else {
                None
            }
        });

    cards
        .into_iter()
        .enumerate()
        .map(|(idx, (bx0, by0, card_w, card_h))| {
            let description = match active_idx {
                Some(a) => format!("slide_thumbnail:pos={idx};active={a}"),
                None => format!("slide_thumbnail:pos={idx}"),
            };
            HitMapEntry {
                rect: ScreenRect {
                    x: origin_x + bx0 as i32,
                    y: origin_y + by0 as i32,
                    w: card_w,
                    h: card_h,
                },
                label: format!("幻灯片缩略图 #{}", idx + 1),
                description,
                role: "SlideThumbnail".to_string(),
                source: HitMapSource::StaticVisual,
                is_expandable: false,
                trigger_pt: None,
                default_action: String::new(),
            }
        })
        .collect()
}

/// Resolves a semantic page label (`"第6页缩略图"`) from `slide_thumbnail:pos=<p>;active=<a>`
/// metadata using the cached active slide `(slide_index, slide_count)`.
pub fn resolve_slide_thumbnail_label(
    description: &str,
    active_slide: Option<(i32, i32)>,
) -> Option<String> {
    let rest = description.strip_prefix("slide_thumbnail:")?;
    let mut pos: Option<i32> = None;
    let mut active: Option<i32> = None;
    for part in rest.split(';') {
        if let Some(v) = part.strip_prefix("pos=") {
            pos = v.parse::<i32>().ok();
        } else if let Some(v) = part.strip_prefix("active=") {
            active = v.parse::<i32>().ok();
        }
    }
    let pos = pos?;
    let active = active?;
    let (slide_index, slide_count) = active_slide?;
    if slide_index < 1 {
        return None;
    }
    let page = slide_index + (pos - active);
    if page >= 1 && (slide_count <= 0 || page <= slide_count) {
        Some(format!("第{}页缩略图", page))
    } else {
        None
    }
}

/// Unified 4-layout static visual dispatcher.
pub fn segment_container_auto_in_rgba(
    img: &RgbaImage,
    origin_x: i32,
    origin_y: i32,
    class_hint: &str,
    is_popup_menu: bool,
    forced_layout: ContainerLayoutKind,
) -> (ContainerLayoutKind, Vec<HitMapEntry>) {
    if class_hint.eq_ignore_ascii_case("wps-slide-thumbs") {
        return (
            ContainerLayoutKind::IconCardGrid,
            segment_slide_thumbnail_strip_entries(img, origin_x, origin_y),
        );
    }
    let rect = ScreenRect {
        x: origin_x,
        y: origin_y,
        w: img.width() as i32,
        h: img.height() as i32,
    };
    let layout = if forced_layout == ContainerLayoutKind::Auto {
        classify_container_layout(rect, class_hint, is_popup_menu)
    } else {
        forced_layout
    };
    let entries = match layout {
        ContainerLayoutKind::HorizontalRibbon | ContainerLayoutKind::Auto => {
            segment_horizontal_ribbon_entries(img, origin_x, origin_y)
        }
        ContainerLayoutKind::VerticalIconStrip => {
            segment_vertical_icon_strip_entries(img, origin_x, origin_y)
        }
        ContainerLayoutKind::TreeOrMenuRows => {
            segment_tree_or_menu_rows_entries(img, origin_x, origin_y, is_popup_menu)
        }
        ContainerLayoutKind::IconCardGrid => {
            segment_icon_card_grid_entries(img, origin_x, origin_y)
        }
    };
    (layout, entries)
}

/// Captures live, overlay-free pixels for `rect` without sending synchronous `PrintWindow` to
/// non-allowlisted external applications. Because the ATP overlay carries `WDA_EXCLUDEFROMCAPTURE`,
/// lock-free DWM screen `BitBlt` reads fresh live UI pixels immediately (preventing stale session
/// snapshots from hiding tab switches).
fn capture_live_clean_region(
    root_hwnd: HWND,
    rect: ScreenRect,
) -> Option<(RgbaImage, i32, i32)> {
    if rect.w < 16 || rect.h < 16 {
        return None;
    }
    if crate::captures::is_print_window_unsafe_hwnd(root_hwnd) {
        if let Ok(cap) = capture_screen_rect_rgba(rect.x, rect.y, rect.w, rect.h) {
            return Some((cap.image, cap.origin_x, cap.origin_y));
        }
        let fallback_snap = crate::pick::scout::current_fallback_snapshot();
        return crate::pick::scout::capture_clean_region_no_overlay(
            root_hwnd,
            rect,
            fallback_snap.as_deref(),
        );
    }
    let fallback_snap = crate::pick::scout::current_fallback_snapshot();
    if let Some(triple) = crate::pick::scout::capture_clean_region_no_overlay(
        root_hwnd,
        rect,
        fallback_snap.as_deref(),
    ) {
        return Some(triple);
    }
    let cap = capture_screen_rect_rgba(rect.x, rect.y, rect.w, rect.h).ok()?;
    Some((cap.image, cap.origin_x, cap.origin_y))
}

/// L3: Static visual Hit-Map lookup/builder for any container (all 4 layouts supported).
pub fn lookup_or_build_static_visual_with_hint(
    container_hwnd: HWND,
    container_rect: ScreenRect,
    class_hint: &str,
    is_popup_menu: bool,
    forced_layout: ContainerLayoutKind,
    x: i32,
    y: i32,
) -> Option<HitMapEntry> {
    let hwnd_raw = container_hwnd.0 as isize;
    // Serve from fresh, fingerprint-validated cache (<0.1ms) when still valid.
    if let Some(hit) = lookup_cached_any_source(hwnd_raw, x, y) {
        return Some(hit);
    }

    // Lightweight 4-Layout Static Visual segmentation on a live overlay-free BitBlt region
    // (caching both compact containers and large-container tiles with pixel fingerprints).
    let cap_rect = if (container_rect.w <= 2600 && container_rect.h <= 480)
        || (container_rect.w <= 640 && container_rect.h <= 1600)
        || is_popup_menu
    {
        container_rect
    } else {
        let gx = x.div_euclid(512) * 512;
        let gy = y.div_euclid(256) * 256;
        let tx0 = (gx - 128).max(container_rect.x);
        let ty0 = (gy - 64).max(container_rect.y);
        let tx1 = (gx + 640).min(container_rect.x + container_rect.w);
        let ty1 = (gy + 320).min(container_rect.y + container_rect.h);
        ScreenRect {
            x: tx0,
            y: ty0,
            w: (tx1 - tx0).max(0),
            h: (ty1 - ty0).max(0),
        }
    };
    if cap_rect.w < 16 || cap_rect.h < 16 {
        return None;
    }

    let root_hwnd = unsafe {
        let r = windows::Win32::UI::WindowsAndMessaging::GetAncestor(
            container_hwnd,
            windows::Win32::UI::WindowsAndMessaging::GA_ROOT,
        );
        if r.0.is_null() { container_hwnd } else { r }
    };
    let (img, ox, oy) = capture_live_clean_region(root_hwnd, cap_rect)?;
    let fp_rect = compute_fingerprint_probe_rect(cap_rect);
    let vhash = compute_region_pixel_fingerprint_in_rect(&img, ox, oy, fp_rect);
    let (_layout, raw_entries) = segment_container_auto_in_rgba(
        &img,
        ox,
        oy,
        class_hint,
        is_popup_menu,
        forced_layout,
    );
    let dpi_scale = crate::pick::grounding::dpi_scale_for_point(x, y);
    let entries: Vec<HitMapEntry> = raw_entries
        .into_iter()
        .filter(|e| is_plausible_visual_control_rect_with_dpi(e.rect, container_rect, dpi_scale))
        .collect();

    let hit = find_entry_at(&entries, x, y);
    let now = Instant::now();
    if cap_rect == container_rect {
        store_hitmap(ContainerHitMap {
            container_hwnd: hwnd_raw,
            container_rect,
            fingerprint_rect: fp_rect,
            visual_hash: vhash,
            entries,
            built_at: now,
            validated_at: now,
            source: HitMapSource::StaticVisual,
        });
    } else if !entries.is_empty() {
        merge_entries_into_hitmap_with_fingerprint(
            hwnd_raw,
            container_rect,
            fp_rect,
            vhash,
            HitMapSource::StaticVisual,
            entries,
        );
    }
    hit
}

pub fn lookup_or_build_static_visual(
    container_hwnd: HWND,
    container_rect: ScreenRect,
    x: i32,
    y: i32,
) -> Option<HitMapEntry> {
    lookup_or_build_static_visual_with_hint(
        container_hwnd,
        container_rect,
        "",
        false,
        ContainerLayoutKind::Auto,
        x,
        y,
    )
}

const SUBBAND_FAST_HIT_MS: u64 = VISUAL_FINGERPRINT_FRESH_MS;

#[derive(Debug)]
enum SubbandCacheDecision {
    FreshServe(Option<HitMapEntry>),
    VerifyHash {
        prev_hash: u64,
        prev_built_at: Instant,
        prev_entries: Vec<HitMapEntry>,
    },
    Rebuild,
}

fn classify_subband_cache_decision(
    cached: Option<&ContainerHitMap>,
    subband_rect: ScreenRect,
    x: i32,
    y: i32,
) -> SubbandCacheDecision {
    let Some(m) = cached else {
        return SubbandCacheDecision::Rebuild;
    };
    if m.container_rect != subband_rect {
        return SubbandCacheDecision::Rebuild;
    }
    if m.built_at.elapsed() > HITMAP_TTL {
        return SubbandCacheDecision::Rebuild;
    }
    if m.validated_at.elapsed() <= Duration::from_millis(SUBBAND_FAST_HIT_MS) {
        return SubbandCacheDecision::FreshServe(find_entry_at(&m.entries, x, y));
    }
    SubbandCacheDecision::VerifyHash {
        prev_hash: m.visual_hash,
        prev_built_at: m.built_at,
        prev_entries: m.entries.clone(),
    }
}

pub fn lookup_or_build_static_visual_subband(
    root_hwnd: HWND,
    cache_key_id: isize,
    subband_rect: ScreenRect,
    class_hint: &str,
    forced_layout: ContainerLayoutKind,
    x: i32,
    y: i32,
) -> Option<HitMapEntry> {
    if subband_rect.w < 16 || subband_rect.h < 16 {
        return None;
    }
    let decision = if let Ok(g) = cache_lock().lock() {
        let cached = g.get(&(cache_key_id, HitMapSource::StaticVisual));
        classify_subband_cache_decision(cached, subband_rect, x, y)
    } else {
        SubbandCacheDecision::Rebuild
    };
    let verify_state = match decision {
        SubbandCacheDecision::FreshServe(hit) => return hit,
        SubbandCacheDecision::VerifyHash {
            prev_hash,
            prev_built_at,
            prev_entries,
        } => Some((prev_hash, prev_built_at, prev_entries)),
        SubbandCacheDecision::Rebuild => None,
    };

    let (img, ox, oy) = capture_live_clean_region(root_hwnd, subband_rect)?;
    let fp_rect = compute_fingerprint_probe_rect(subband_rect);
    let vhash = compute_image_sample_hash(&img);

    if let Some((prev_hash, prev_built_at, prev_entries)) = verify_state {
        if prev_hash == vhash {
            let hit = find_entry_at(&prev_entries, x, y);
            store_hitmap(ContainerHitMap {
                container_hwnd: cache_key_id,
                container_rect: subband_rect,
                fingerprint_rect: fp_rect,
                visual_hash: vhash,
                entries: prev_entries,
                built_at: prev_built_at,
                validated_at: Instant::now(),
                source: HitMapSource::StaticVisual,
            });
            return hit;
        }
    }

    let (_layout, raw_entries) = segment_container_auto_in_rgba(
        &img,
        ox,
        oy,
        class_hint,
        false,
        forced_layout,
    );
    let dpi_scale = crate::pick::grounding::dpi_scale_for_point(x, y);
    let entries: Vec<HitMapEntry> = raw_entries
        .into_iter()
        .filter(|e| is_plausible_visual_control_rect_with_dpi(e.rect, subband_rect, dpi_scale))
        .collect();
    let hit = find_entry_at(&entries, x, y);
    let now = Instant::now();
    store_hitmap(ContainerHitMap {
        container_hwnd: cache_key_id,
        container_rect: subband_rect,
        fingerprint_rect: fp_rect,
        visual_hash: vhash,
        entries,
        built_at: now,
        validated_at: now,
        source: HitMapSource::StaticVisual,
    });
    hit
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn make_synthetic_toolbar(dark: bool) -> RgbaImage {
        let bg = if dark {
            Rgba([38, 40, 46, 255])
        } else {
            Rgba([242, 243, 245, 255])
        };
        let tab_bg = if dark {
            Rgba([20, 22, 26, 255])
        } else {
            Rgba([210, 212, 216, 255])
        };
        let icon_fg = if dark {
            Rgba([110, 185, 255, 255])
        } else {
            Rgba([32, 118, 210, 255])
        };
        let text_fg = if dark {
            Rgba([225, 228, 234, 255])
        } else {
            Rgba([35, 38, 44, 255])
        };
        let sep = if dark {
            Rgba([72, 75, 84, 255])
        } else {
            Rgba([196, 199, 206, 255])
        };

        let mut img = RgbaImage::from_pixel(420, 104, bg);
        for y in 81..104 {
            for x in 0..420 {
                img.put_pixel(x, y, tab_bg);
            }
        }
        for &(bx0, bx1) in &[(14u32, 66u32), (84, 136)] {
            let ix0 = bx0 + (bx1 - bx0).saturating_sub(30) / 2;
            for y in 8..38 {
                for x in ix0..(ix0 + 30) {
                    img.put_pixel(x, y, icon_fg);
                }
            }
            for y in 44..54 {
                for x in bx0..bx1 {
                    if (x - bx0) % 5 != 4 {
                        img.put_pixel(x, y, text_fg);
                    }
                }
            }
        }
        // Draw downward chevron `▾` under tall button 2
        for x in 107..=113 {
            img.put_pixel(x, 66, text_fg);
        }
        for x in 108..=112 {
            img.put_pixel(x, 67, text_fg);
        }
        for x in 109..=111 {
            img.put_pixel(x, 68, text_fg);
        }
        img.put_pixel(110, 69, text_fg);

        for y in 6..74 {
            img.put_pixel(148, y, sep);
        }
        for &(ry0, ry1) in &[(4u32, 22u32), (30, 48), (56, 74)] {
            for y in ry0..ry1 {
                for x in 160..180 {
                    img.put_pixel(x, y, icon_fg);
                }
            }
            for y in (ry0 + 3)..(ry1 - 3) {
                for x in 186..244 {
                    if (x - 186) % 5 != 4 {
                        img.put_pixel(x, y, text_fg);
                    }
                }
            }
        }
        for &(tx0, tx1) in &[(14u32, 58u32), (74, 120)] {
            for y in 86..98 {
                for x in tx0..tx1 {
                    if (x - tx0) % 5 != 4 {
                        img.put_pixel(x, y, text_fg);
                    }
                }
            }
        }
        img
    }

    #[test]
    fn static_segmenter_splits_tall_stacked_and_tabs_with_zero_interior_flicker() {
        for dark in [false, true] {
            let img = make_synthetic_toolbar(dark);
            let entries = segment_horizontal_ribbon_entries(&img, 100, 50);
            assert_eq!(entries.len(), 7, "expected 7 entries (dark={dark})");
            assert!(
                entries[1].is_expandable && entries[1].trigger_pt.is_some(),
                "tall button 2 with ▾ chevron must be flagged expandable"
            );

            let stacked_mid = find_entry_at(&entries, 100 + 170, 50 + 38)
                .expect("middle stacked button icon hit");
            assert!(stacked_mid.rect.w >= 75 && stacked_mid.rect.h <= 30);
            for (px, py) in [
                (100 + 165, 50 + 38),
                (100 + 175, 50 + 38),
                (100 + 190, 50 + 38),
                (100 + 215, 50 + 38),
                (100 + 238, 50 + 38),
            ] {
                let h = find_entry_at(&entries, px, py).expect("hit inside stacked button");
                assert_eq!(h.rect, stacked_mid.rect);
            }
        }
    }

    #[test]
    fn vertical_strip_tree_menu_and_card_grid_layouts_all_segment_cleanly() {
        let bg = Rgba([245, 246, 248, 255]);
        let fg = Rgba([36, 40, 48, 255]);
        let icon = Rgba([38, 120, 210, 255]);

        // 1. Vertical icon strip (32x160 with 4 icons)
        let mut vimg = RgbaImage::from_pixel(32, 160, bg);
        for i in 0..4u32 {
            let y0 = 8 + i * 36;
            for y in y0..(y0 + 22) {
                for x in 5..27 {
                    vimg.put_pixel(x, y, icon);
                }
            }
        }
        let v_entries = segment_vertical_icon_strip_entries(&vimg, 0, 0);
        assert_eq!(v_entries.len(), 4, "vertical strip should find 4 icons");

        // 2. Popup menu with 3 rows, row #2 carrying a right-pointing `▸` submenu arrow
        let mut mimg = RgbaImage::from_pixel(180, 96, bg);
        for i in 0..3u32 {
            let y0 = 8 + i * 28;
            for y in y0..(y0 + 14) {
                for x in 14..96 {
                    if x % 4 != 3 {
                        mimg.put_pixel(x, y, fg);
                    }
                }
            }
        }
        // Right-pointing `▸` triangle on row #2 (y=36..50, x=162..167)
        for dy in 0..7u32 {
            let span = if dy <= 3 { dy + 1 } else { 7 - dy };
            for dx in 0..span {
                mimg.put_pixel(162 + dx, 39 + dy, fg);
            }
        }
        let m_entries = segment_tree_or_menu_rows_entries(&mimg, 0, 0, true);
        assert_eq!(m_entries.len(), 3, "popup menu should find 3 rows");
        assert!(!m_entries[0].is_expandable);
        assert!(m_entries[1].is_expandable, "row 2 with ▸ arrow must be expandable");
        assert!(!m_entries[2].is_expandable);

        // 3. 2D Icon Card Grid (3 cols x 2 rows = 6 cards)
        let mut gimg = RgbaImage::from_pixel(300, 180, bg);
        for r in 0..2u32 {
            let y0 = 10 + r * 82;
            for c in 0..3u32 {
                let x0 = 16 + c * 92;
                for y in y0..(y0 + 36) {
                    for x in (x0 + 10)..(x0 + 50) {
                        gimg.put_pixel(x, y, icon);
                    }
                }
                for y in (y0 + 42)..(y0 + 54) {
                    for x in x0..(x0 + 62) {
                        if x % 4 != 3 {
                            gimg.put_pixel(x, y, fg);
                        }
                    }
                }
            }
        }
        let g_entries = segment_icon_card_grid_entries(&gimg, 0, 0);
        assert_eq!(g_entries.len(), 6, "2D card grid should find 6 cards");
    }

    #[test]
    fn msaa_and_static_caches_never_evict_each_other() {
        let hwnd = 0x123456isize;
        let rc = ScreenRect { x: 0, y: 0, w: 800, h: 80 };
        invalidate_hitmap_for_hwnd(hwnd);

        let now = Instant::now();
        store_hitmap(ContainerHitMap {
            container_hwnd: hwnd,
            container_rect: rc,
            fingerprint_rect: rc,
            visual_hash: 0,
            entries: vec![],
            built_at: now,
            validated_at: now,
            source: HitMapSource::MsaaSnapshot,
        });
        store_hitmap(ContainerHitMap {
            container_hwnd: hwnd,
            container_rect: rc,
            fingerprint_rect: rc,
            visual_hash: 42,
            entries: vec![HitMapEntry {
                rect: ScreenRect { x: 10, y: 5, w: 60, h: 70 },
                label: String::new(),
                description: String::new(),
                role: "Button".to_string(),
                source: HitMapSource::StaticVisual,
                is_expandable: false,
                trigger_pt: None,
                default_action: String::new(),
            }],
            built_at: now,
            validated_at: now,
            source: HitMapSource::StaticVisual,
        });

        assert!(lookup_cached(hwnd, rc, HitMapSource::MsaaSnapshot).is_some());
        let st = lookup_cached(hwnd, rc, HitMapSource::StaticVisual).expect("static preserved");
        assert_eq!(st.entries.len(), 1);
        invalidate_hitmap_for_hwnd(hwnd);
    }

    #[test]
    fn expandable_trigger_detector_hits_chevrons_and_ignores_plain_buttons() {
        let bg = Rgba([242, 243, 245, 255]);
        let fg = Rgba([35, 38, 44, 255]);
        let icon = Rgba([32, 118, 210, 255]);
        let mut img = RgbaImage::from_pixel(320, 120, bg);
        let win_rc = ScreenRect { x: 0, y: 0, w: 1280, h: 800 };

        // 1. Tall button with bottom `▾` chevron (x=10..66, y=20..92)
        for y in 26..56 {
            for x in 24..52 {
                img.put_pixel(x, y, icon);
            }
        }
        for x in 35..=41 {
            img.put_pixel(x, 82, fg);
        }
        for x in 36..=40 {
            img.put_pixel(x, 83, fg);
        }
        for x in 37..=39 {
            img.put_pixel(x, 84, fg);
        }
        img.put_pixel(38, 85, fg);
        assert!(
            detect_expandable_trigger_in_rgba(
                &img,
                0,
                0,
                ScreenRect { x: 10, y: 20, w: 56, h: 72 },
                win_rc,
            )
            .is_some(),
            "tall ribbon button with bottom ▾ must trigger"
        );

        // 2. Standalone narrow `▾` strip (x=80..96, y=30..58)
        for x in 85..=91 {
            img.put_pixel(x, 42, fg);
        }
        for x in 86..=90 {
            img.put_pixel(x, 43, fg);
        }
        for x in 87..=89 {
            img.put_pixel(x, 44, fg);
        }
        img.put_pixel(88, 45, fg);
        assert!(
            detect_expandable_trigger_in_rgba(
                &img,
                0,
                0,
                ScreenRect { x: 80, y: 30, w: 16, h: 28 },
                win_rc,
            )
            .is_some(),
            "standalone narrow ▾ strip must trigger"
        );

        // 3. Plain 20x20 toolbar icon (e.g. Save/Print) — MUST NOT trigger!
        for y in 34..48 {
            for x in 114..128 {
                img.put_pixel(x, y, icon);
            }
        }
        assert!(
            detect_expandable_trigger_in_rgba(
                &img,
                0,
                0,
                ScreenRect { x: 110, y: 30, w: 22, h: 22 },
                win_rc,
            )
            .is_none(),
            "plain square icon button MUST NOT falsely trigger dropdown click"
        );

        // 4. Plain button with right-edge `▸` separated by gap (x=150..240, y=60..86)
        for y in 66..80 {
            for x in 158..208 {
                img.put_pixel(x, y, fg);
            }
        }
        for dy in 0..7u32 {
            let span = if dy <= 3 { dy + 1 } else { 7 - dy };
            for dx in 0..span {
                img.put_pixel(228 + dx, 69 + dy, fg);
            }
        }
        assert!(
            detect_expandable_trigger_in_rgba(
                &img,
                0,
                0,
                ScreenRect { x: 150, y: 60, w: 90, h: 26 },
                win_rc,
            )
            .is_some(),
            "button with right-edge ▸ must trigger"
        );
    }

    #[test]
    fn visual_control_rect_guard_drops_narrow_slivers_and_backdrops_keeps_real_buttons() {
        let win = ScreenRect { x: 0, y: 0, w: 1920, h: 1080 };
        // Scrollbar / divider slivers seen in real dumps (20x83, 26x83, 33x83) -> rejected
        assert!(!is_plausible_visual_control_rect(ScreenRect { x: 100, y: 200, w: 20, h: 83 }, win));
        assert!(!is_plausible_visual_control_rect(ScreenRect { x: 100, y: 200, w: 26, h: 83 }, win));
        assert!(!is_plausible_visual_control_rect(ScreenRect { x: 100, y: 200, w: 33, h: 83 }, win));
        // Razor-thin horizontal divider & micro-fragment -> rejected
        assert!(!is_plausible_visual_control_rect(ScreenRect { x: 0, y: 50, w: 400, h: 6 }, win));
        assert!(!is_plausible_visual_control_rect(ScreenRect { x: 0, y: 50, w: 6, h: 6 }, win));
        // Giant backdrop (>80% of container) -> rejected
        assert!(!is_plausible_visual_control_rect(ScreenRect { x: 0, y: 0, w: 1900, h: 1000 }, win));
        // Legitimate toolbar / icon / text buttons -> accepted
        assert!(is_plausible_visual_control_rect(ScreenRect { x: 643, y: 85, w: 24, h: 24 }, win));
        assert!(is_plausible_visual_control_rect(ScreenRect { x: 1212, y: 85, w: 68, h: 52 }, win));
        assert!(is_plausible_visual_control_rect(ScreenRect { x: 200, y: 100, w: 120, h: 34 }, win));
        // Legitimate compact vertical button (28x64) must survive
        assert!(is_plausible_visual_control_rect(ScreenRect { x: 10, y: 200, w: 28, h: 64 }, win));
    }

    #[test]
    fn subband_cache_decision_handles_gaps_resize_and_hash_revalidation() {
        let band = ScreenRect { x: 0, y: 70, w: 1920, h: 80 };
        let btn = HitMapEntry {
            rect: ScreenRect { x: 40, y: 80, w: 50, h: 56 },
            label: "粘贴".to_string(),
            description: String::new(),
            default_action: String::new(),
            role: "Button".to_string(),
            source: HitMapSource::StaticVisual,
            is_expandable: false,
            trigger_pt: None,
        };
        let now = Instant::now();
        let fresh_map = ContainerHitMap {
            container_hwnd: -999,
            container_rect: band,
            fingerprint_rect: compute_fingerprint_probe_rect(band),
            visual_hash: 0x1234,
            entries: vec![btn],
            built_at: now,
            validated_at: now,
            source: HitMapSource::StaticVisual,
        };
        match classify_subband_cache_decision(Some(&fresh_map), band, 60, 100) {
            SubbandCacheDecision::FreshServe(Some(e)) => assert_eq!(e.label, "粘贴"),
            other => panic!("expected FreshServe(Some), got {other:?}"),
        }
        match classify_subband_cache_decision(Some(&fresh_map), band, 15, 100) {
            SubbandCacheDecision::FreshServe(None) => {}
            other => panic!("expected FreshServe(None) on gap, got {other:?}"),
        }
        let resized = ScreenRect { x: 100, y: 70, w: 1600, h: 80 };
        match classify_subband_cache_decision(Some(&fresh_map), resized, 120, 100) {
            SubbandCacheDecision::Rebuild => {}
            other => panic!("expected Rebuild on resize, got {other:?}"),
        }
        let aged_ts = Instant::now() - Duration::from_millis(SUBBAND_FAST_HIT_MS + 100);
        let aged = ContainerHitMap {
            built_at: aged_ts,
            validated_at: aged_ts,
            ..fresh_map.clone()
        };
        match classify_subband_cache_decision(Some(&aged), band, 60, 100) {
            SubbandCacheDecision::VerifyHash { prev_hash, .. } => assert_eq!(prev_hash, 0x1234),
            other => panic!("expected VerifyHash after fresh window, got {other:?}"),
        }
    }

    #[test]
    fn hitmap_short_ttl_and_region_fingerprint_evict_stale_tab_switch_ghosts() {
        assert_eq!(HITMAP_TTL, Duration::from_secs(4));
        assert!(active_visual_box_provider_name().is_none());

        let tab_a = make_synthetic_toolbar(false);
        let mut tab_b = make_synthetic_toolbar(false);
        // Simulate switching ribbon tabs: alter pixels inside the sampled region
        for y in 12..52u32 {
            for x in 150..260u32 {
                tab_b.put_pixel(x, y, Rgba([220, 60, 40, 255]));
            }
        }
        let region = ScreenRect { x: 100, y: 50, w: 420, h: 104 };
        let fp_rect = compute_fingerprint_probe_rect(region);
        let hash_a = compute_region_pixel_fingerprint_in_rect(&tab_a, 100, 50, fp_rect);
        let hash_b = compute_region_pixel_fingerprint_in_rect(&tab_b, 100, 50, fp_rect);
        assert_ne!(hash_a, 0);
        assert_ne!(hash_a, hash_b, "tab switch must alter lightweight region pixel fingerprint");
        assert!(is_region_fingerprint_valid(hash_a, hash_a));
        assert!(!is_region_fingerprint_valid(hash_a, hash_b));

        let now = Instant::now();
        let fresh = ContainerHitMap {
            container_hwnd: -777,
            container_rect: region,
            fingerprint_rect: fp_rect,
            visual_hash: hash_a,
            entries: vec![],
            built_at: now,
            validated_at: now,
            source: HitMapSource::StaticVisual,
        };
        assert_eq!(
            evaluate_hitmap_freshness(&fresh, Some(region), now),
            HitMapFingerprintStatus::Fresh
        );

        let needs_check_at = now + Duration::from_millis(VISUAL_FINGERPRINT_FRESH_MS + 50);
        assert_eq!(
            evaluate_hitmap_freshness(&fresh, Some(region), needs_check_at),
            HitMapFingerprintStatus::NeedsFingerprintCheck {
                probe_rect: fp_rect,
                expected_hash: hash_a,
            }
        );

        let expired_at = now + HITMAP_TTL + Duration::from_millis(1);
        assert_eq!(
            evaluate_hitmap_freshness(&fresh, Some(region), expired_at),
            HitMapFingerprintStatus::StaleOrExpired
        );
    }

    #[test]
    fn msaa_isolation_enforces_timeout_and_never_blocks_hover_on_cache_miss() {
        // Isolated STA runner returns fast results cleanly
        let fast = run_isolated_sta_with_timeout("test-msaa-fast", Duration::from_millis(200), || 42);
        assert_eq!(fast, Some(42));

        // Isolated STA runner enforces hard timeout when worker stalls
        let t0 = Instant::now();
        let slow = run_isolated_sta_with_timeout("test-msaa-slow", Duration::from_millis(30), || {
            std::thread::sleep(Duration::from_millis(180));
            99
        });
        assert_eq!(slow, None);
        assert!(t0.elapsed() < Duration::from_millis(150));

        // Hover lookup on null/uncached HWND returns immediately without blocking
        let t1 = Instant::now();
        let res = lookup_or_build_msaa(
            HWND::default(),
            ScreenRect { x: 0, y: 0, w: 200, h: 40 },
            50,
            20,
        );
        assert!(matches!(res, MsaaLookup::Unsupported));
        assert!(t1.elapsed() < Duration::from_millis(20));
    }

    #[test]
    fn visual_control_rect_guard_enforces_14dip_floor_and_sliver_rejection_across_dpi() {
        let win_1x = ScreenRect { x: 0, y: 0, w: 1920, h: 1080 };
        let win_4k = ScreenRect { x: 0, y: 0, w: 3840, h: 2160 };

        // 1.0x DPI: 13x13 speckle rejected, 14x14 minimum passes
        assert!(!is_plausible_visual_control_rect_with_dpi(
            ScreenRect { x: 100, y: 100, w: 13, h: 13 },
            win_1x,
            1.0
        ));
        assert!(!is_plausible_visual_control_rect_with_dpi(
            ScreenRect { x: 100, y: 100, w: 10, h: 28 },
            win_1x,
            1.0
        ));
        assert!(is_plausible_visual_control_rect_with_dpi(
            ScreenRect { x: 100, y: 100, w: 14, h: 14 },
            win_1x,
            1.0
        ));

        // 1.5x DPI: 14dip == 21px -> 20x20 rejected, 22x22 accepted
        assert!(!is_plausible_visual_control_rect_with_dpi(
            ScreenRect { x: 100, y: 100, w: 20, h: 20 },
            win_4k,
            1.5
        ));
        assert!(is_plausible_visual_control_rect_with_dpi(
            ScreenRect { x: 100, y: 100, w: 22, h: 22 },
            win_4k,
            1.5
        ));

        // 2.0x DPI: 14dip == 28px -> 24x24 (12x12dip) rejected, 28x28 accepted
        assert!(!is_plausible_visual_control_rect_with_dpi(
            ScreenRect { x: 100, y: 100, w: 24, h: 24 },
            win_4k,
            2.0
        ));
        assert!(is_plausible_visual_control_rect_with_dpi(
            ScreenRect { x: 100, y: 100, w: 28, h: 28 },
            win_4k,
            2.0
        ));

        // Thin horizontal divider (240x14 at 1x) & thin vertical scrollbar (18x180 at 1x) rejected
        assert!(!is_plausible_visual_control_rect_with_dpi(
            ScreenRect { x: 100, y: 100, w: 240, h: 14 },
            win_1x,
            1.0
        ));
        assert!(!is_plausible_visual_control_rect_with_dpi(
            ScreenRect { x: 100, y: 100, w: 18, h: 180 },
            win_1x,
            1.0
        ));
    }

    #[test]
    fn visual_card_border_detector_distinguishes_cards_from_blank_spacers() {
        let page_bg = Rgba([243, 244, 246, 255]);
        let white = Rgba([255, 255, 255, 255]);
        let border = Rgba([208, 213, 221, 255]);

        // 1. Uniform blank background -> no visual border
        let blank = RgbaImage::from_pixel(300, 200, white);
        let card = ScreenRect { x: 40, y: 30, w: 180, h: 120 };
        assert!(!has_visual_card_border_in_rgba(&blank, 0, 0, card));

        // 2. Single top horizontal divider only (1/4 sides) -> NOT a bordered card
        let mut single_line = blank.clone();
        for x in 40..220u32 {
            single_line.put_pixel(x, 30, border);
        }
        assert!(!has_visual_card_border_in_rgba(&single_line, 0, 0, card));

        // 3. 1px bordered white card on white page -> detected
        let mut bordered = blank.clone();
        for x in 40..220u32 {
            bordered.put_pixel(x, 30, border);
            bordered.put_pixel(x, 149, border);
        }
        for y in 30..150u32 {
            bordered.put_pixel(40, y, border);
            bordered.put_pixel(219, y, border);
        }
        assert!(has_visual_card_border_in_rgba(&bordered, 0, 0, card));

        // 4. Borderless white card on subtle #f3f4f6 gray surface -> detected
        let mut elevated = RgbaImage::from_pixel(300, 200, page_bg);
        for y in 30..150u32 {
            for x in 40..220u32 {
                elevated.put_pixel(x, y, white);
            }
        }
        assert!(has_visual_card_border_in_rgba(&elevated, 0, 0, card));
    }

    #[test]
    fn slide_thumbnail_strip_segments_all_cards_and_resolves_page_numbers() {
        for dark in [false, true] {
            let gutter = if dark {
                Rgba([30, 30, 32, 255])
            } else {
                Rgba([242, 243, 245, 255])
            };
            let card_bg = if dark {
                Rgba([45, 45, 48, 255])
            } else {
                Rgba([255, 255, 255, 255])
            };
            let neutral_border = if dark {
                Rgba([88, 88, 94, 255])
            } else {
                Rgba([206, 210, 218, 255])
            };
            let active_border = Rgba([249, 115, 22, 255]); // #F97316 highlight
            let content_ink = Rgba([59, 130, 246, 255]);
            let num_ink = if dark {
                Rgba([160, 160, 165, 255])
            } else {
                Rgba([100, 100, 105, 255])
            };

            let mut img = RgbaImage::from_pixel(388, 1124, gutter);
            // Simulate top tab strip ("大纲 | 幻灯片") within y=0..50 — narrow pill/text only,
            // plus a thin separator at y=58 (dropped cleanly by min height 40 / aspect filter).
            for x in 180..360u32 {
                img.put_pixel(x, 58, neutral_border);
            }

            // Draw 6 thumbnail cards: x=54..326 (272px), h=155px, gap=16px starting at y=68
            for idx in 0..6u32 {
                let y0 = 68 + idx * (155 + 16);
                let border = if idx == 0 {
                    active_border
                } else {
                    neutral_border
                };
                // Left slide number indicator around x=28..38
                for ny in (y0 + 12)..(y0 + 24) {
                    for nx in 28..36u32 {
                        img.put_pixel(nx, ny, num_ink);
                    }
                }
                for dy in 0..155u32 {
                    for dx in 0..272u32 {
                        let px = 54 + dx;
                        let py = y0 + dy;
                        let is_ring = dx < 2 || dx >= 270 || dy < 2 || dy >= 153;
                        let color = if is_ring {
                            border
                        } else if (40..120).contains(&dx) && (30..55).contains(&dy) {
                            content_ink
                        } else {
                            card_bg
                        };
                        img.put_pixel(px, py, color);
                    }
                }
            }

            let (_layout, entries) = segment_container_auto_in_rgba(
                &img,
                0,
                185,
                "wps-slide-thumbs",
                false,
                ContainerLayoutKind::IconCardGrid,
            );
            assert_eq!(entries.len(), 6, "dark={dark} should detect all 6 cards");
            for (idx, entry) in entries.iter().enumerate() {
                assert!(
                    (260..=280).contains(&entry.rect.w) && (150..=160).contains(&entry.rect.h),
                    "card {idx} rect={:?}",
                    entry.rect
                );
                let resolved = resolve_slide_thumbnail_label(&entry.description, Some((6, 20)))
                    .expect("active card 0 == slide 6 should resolve page numbers");
                assert_eq!(resolved, format!("第{}页缩略图", 6 + idx));
            }
        }
    }

    #[test]
    fn narrow_three_row_icon_column_splits_without_row_overlap() {
        let bg = Rgba([247, 247, 248, 255]);
        let icon = Rgba([40, 118, 205, 255]);
        let fg = Rgba([34, 38, 46, 255]);
        let mut img = RgbaImage::from_pixel(240, 92, bg);

        // Column 1: 3 stacked icon-only 22x20 icons inside a narrow 24px column (e.g. SolidWorks Sketch bar)
        for row in 0..3u32 {
            let y0 = 6 + row * 28;
            for y in y0..(y0 + 20) {
                for x in 16..38u32 {
                    img.put_pixel(x, y, icon);
                }
            }
        }

        // Column 2: 3 stacked icon+text rows (wide 110px bridged with thin separator)
        for row in 0..3u32 {
            let y0 = 6 + row * 28;
            for y in y0..(y0 + 18) {
                for x in 72..178u32 {
                    if (x < 90) || (x > 96 && x % 4 != 3) {
                        img.put_pixel(x, y, fg);
                    }
                }
            }
        }

        let entries = segment_horizontal_ribbon_entries(&img, 100, 40);
        let col1_hits: Vec<_> = entries
            .iter()
            .filter(|e| e.rect.x <= 125 && e.rect.x + e.rect.w >= 120)
            .collect();
        assert_eq!(col1_hits.len(), 3, "narrow 3-icon column must split into 3 separate buttons: {col1_hits:?}");
        for hit in &col1_hits {
            assert!(hit.rect.h <= 28, "icon row height must be compact button size, got {:?}", hit.rect);
        }

        let col2_hits: Vec<_> = entries
            .iter()
            .filter(|e| e.rect.x >= 165 && e.rect.x <= 190)
            .collect();
        assert_eq!(col2_hits.len(), 3, "3 stacked ribbon buttons must stay 3 distinct rows");
        for pair in col2_hits.windows(2) {
            assert!(
                pair[0].rect.y + pair[0].rect.h <= pair[1].rect.y,
                "adjacent stacked rows must never vertically overlap: {:?} vs {:?}",
                pair[0].rect,
                pair[1].rect
            );
        }
    }
}
