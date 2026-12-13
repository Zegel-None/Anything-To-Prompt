/**
 * Optical Liquid Glass engine — ported from xiaofangstudio/liquid-glass-web (MIT)
 * and shuding/liquid-glass (MIT, © Shu Ding), with Apple WWDC25 fluid interaction math.
 *
 * Pure mathematical functions (SDF displacement field, normalization, spring physics,
 * elliptical volumetric light envelope, and mutual illumination falloff) kept free of
 * DOM dependencies for deterministic unit testing.
 */

export type LiquidGlassRole = "bar" | "pill" | "panel";

export interface LiquidGlassFilterParams {
  /** Refraction multiplier applied to SVG feDisplacementMap scale (1.05×) */
  ref: number;
  /** Edge refraction ring thickness factor (1.40×) */
  edge: number;
  /** Rounded-rect SDF corner radius in normalized UV space (0.62) */
  rad: number;
  /** White glass tint alpha (0.12) */
  tint: number;
  /** Backdrop blur in px (6px) */
  blur: number;
  /** Backdrop contrast multiplier (default 1.2) */
  contrast: number;
  /** Backdrop brightness multiplier (default 1.05) */
  brightness: number;
  /** Backdrop saturate multiplier (default 1.1) */
  saturate: number;
}

/** User-tuned optical parameters from xiaofangstudio/liquid-glass-web drawer. */
export const DEFAULT_LIQUID_GLASS_PARAMS: Readonly<LiquidGlassFilterParams> = {
  ref: 1.05,
  edge: 1.4,
  rad: 0.62,
  tint: 0.12,
  blur: 6,
  contrast: 1.2,
  brightness: 1.05,
  saturate: 1.1,
};

/**
 * Per-role filter presets: all glass surfaces share the unified optical parameters
 * (ref 1.05×, edge 1.40×, rad 0.62, tint 0.12, blur 6px).
 */
export const LIQUID_GLASS_ROLE_PARAMS: Record<
  LiquidGlassRole,
  Readonly<LiquidGlassFilterParams>
> = {
  bar: DEFAULT_LIQUID_GLASS_PARAMS,
  pill: DEFAULT_LIQUID_GLASS_PARAMS,
  panel: DEFAULT_LIQUID_GLASS_PARAMS,
};

export interface DisplacementMapOptions {
  rad?: number;
  edge?: number;
  ref?: number;
  /** Press-thickening strength: 1.0 at rest, ~1.25–1.3 while pressed */
  strength?: number;
  /** Upper pixel budget for offscreen canvas rasterization (default 90_000) */
  maxPixels?: number;
}

export interface DisplacementMapResult {
  width: number;
  height: number;
  dpi: number;
  data: Uint8ClampedArray;
  /** Half of maximum raw displacement in canvas pixels (exact shuding normalization) */
  maxScale: number;
  /** Final scale attribute value for SVG <feDisplacementMap> in CSS pixels */
  filterScale: number;
}

/** Hermite smoothstep supporting both ascending (a < b) and descending (a > b) edges. */
export function smoothStep(a: number, b: number, t: number): number {
  const denom = b - a;
  if (Math.abs(denom) < 1e-12) {
    return t >= b ? 1 : 0;
  }
  const u = Math.max(0, Math.min(1, (t - a) / denom));
  return u * u * (3 - 2 * u);
}

/**
 * Signed distance field for a centered rounded rectangle in UV space.
 * Note: Must use inset half-extents (0.3, 0.2) rather than (0.5, 0.5) so the
 * displacement field drops smoothly at the rim instead of flattening to 1.0.
 */
export function roundedRectSDF(
  x: number,
  y: number,
  w: number,
  h: number,
  r: number,
): number {
  const qx = Math.abs(x) - w + r;
  const qy = Math.abs(y) - h + r;
  return (
    Math.min(Math.max(qx, qy), 0) +
    Math.hypot(Math.max(qx, 0), Math.max(qy, 0)) -
    r
  );
}

/**
 * Computes offscreen canvas dimensions and effective DPI scale.
 * Bars and pills (<= 90k px) rasterize at exact 1:1 CSS resolution; large panels
 * scale down proportionally while keeping `filterScale = (maxScale / dpi) * ref` invariant.
 */
export function computeCanvasResolution(
  cssWidth: number,
  cssHeight: number,
  maxPixels = 90_000,
): { width: number; height: number; dpi: number } {
  const safeW = Math.max(2, Math.round(cssWidth));
  const safeH = Math.max(2, Math.round(cssHeight));
  const area = safeW * safeH;
  if (area <= maxPixels) {
    return { width: safeW, height: safeH, dpi: 1 };
  }
  const dpi = Math.max(0.35, Math.min(1, Math.sqrt(maxPixels / area)));
  return {
    width: Math.max(2, Math.round(safeW * dpi)),
    height: Math.max(2, Math.round(safeH * dpi)),
    dpi,
  };
}

/**
 * Generates the RGBA displacement map image data and SVG feDisplacementMap `scale`
 * using the exact inset-SDF fragment algorithm from xiaofangstudio/liquid-glass-web.
 */
export function generateDisplacementMap(
  cssWidth: number,
  cssHeight: number,
  options: DisplacementMapOptions = {},
): DisplacementMapResult {
  const rad = options.rad ?? DEFAULT_LIQUID_GLASS_PARAMS.rad;
  const edge = Math.max(0.1, options.edge ?? DEFAULT_LIQUID_GLASS_PARAMS.edge);
  const ref = Math.max(0, options.ref ?? DEFAULT_LIQUID_GLASS_PARAMS.ref);
  const strength = Math.max(0.2, options.strength ?? 1.0);
  const { width, height, dpi } = computeCanvasResolution(
    cssWidth,
    cssHeight,
    options.maxPixels,
  );

  const pixelCount = width * height;
  const data = new Uint8ClampedArray(pixelCount * 4);
  const raw = new Float32Array(pixelCount * 2);

  const edgeThreshold = 0.15 / edge / strength;
  let maxAbs = 0;

  for (let y = 0; y < height; y++) {
    const iy = y / height - 0.5;
    for (let x = 0; x < width; x++) {
      const ix = x / width - 0.5;
      const d = roundedRectSDF(ix, iy, 0.3, 0.2, rad);
      const disp = smoothStep(0.8, 0, d - edgeThreshold);
      const s = smoothStep(0, 1, disp);
      const px = (ix * s + 0.5) * width;
      const py = (iy * s + 0.5) * height;
      const dx = px - x;
      const dy = py - y;
      const absDx = Math.abs(dx);
      const absDy = Math.abs(dy);
      if (absDx > maxAbs) maxAbs = absDx;
      if (absDy > maxAbs) maxAbs = absDy;
      const rawIdx = (y * width + x) * 2;
      raw[rawIdx] = dx;
      raw[rawIdx + 1] = dy;
    }
  }

  // Exact shuding/liquid-glass half-maxScale normalization
  const maxScale = maxAbs * 0.5;

  if (maxScale < 1e-6) {
    for (let i = 0; i < data.length; i += 4) {
      data[i] = 128;
      data[i + 1] = 128;
      data[i + 2] = 0;
      data[i + 3] = 255;
    }
    return {
      width,
      height,
      dpi,
      data,
      maxScale: 0,
      filterScale: 0,
    };
  }

  for (let p = 0; p < pixelCount; p++) {
    const rawIdx = p * 2;
    const outIdx = p * 4;
    const r = (raw[rawIdx] / maxScale + 0.5) * 255;
    const g = (raw[rawIdx + 1] / maxScale + 0.5) * 255;
    data[outIdx] = r;
    data[outIdx + 1] = g;
    data[outIdx + 2] = 0;
    data[outIdx + 3] = 255;
  }

  return {
    width,
    height,
    dpi,
    data,
    maxScale,
    filterScale: (maxScale / dpi) * ref,
  };
}

/**
 * Builds the universally-supported standard CSS `backdrop-filter` fallback chain (NO `url(#...)`).
 * Used when Chromium drops `backdrop-filter: url(#...)` or when desktop backdrop layer handles SVG refraction.
 */
export function buildSafeBackdropFilterCss(
  params: Readonly<LiquidGlassFilterParams> = DEFAULT_LIQUID_GLASS_PARAMS,
): string {
  return `blur(${params.blur}px) contrast(${params.contrast}) brightness(${params.brightness}) saturate(${params.saturate})`;
}

/**
 * Builds the full optical filter chain referencing the per-element SVG `<feDisplacementMap>` filter.
 * Used as `backdrop-filter` in same-page preview (with runtime fallback to `buildSafeBackdropFilterCss`
 * if `getComputedStyle` evaluates to `"none"`), and as standard CSS `filter` on the exact-size
 * `.liquid-refract-bg` desktop snapshot layer in transparent desktop windows.
 */
export function buildBackdropFilterCss(
  filterId: string,
  params: Readonly<LiquidGlassFilterParams> = DEFAULT_LIQUID_GLASS_PARAMS,
): string {
  return `url(#${filterId}) blur(${params.blur}px) contrast(${params.contrast}) brightness(${params.brightness}) saturate(${params.saturate})`;
}

export const buildRefractionLayerFilterCss = buildBackdropFilterCss;

/**
 * Checks whether the screen-aligned desktop backdrop offset needs a `backgroundPosition` sync.
 * Must handle non-finite initial `lastLeft`/`lastTop` (`NaN`) explicitly, since `NaN >= 0.4` is always false!
 */
export function shouldSyncBackdropOffset(
  left: number,
  top: number,
  lastLeft: number,
  lastTop: number,
  thresholdPx = 0.25,
): boolean {
  if (!Number.isFinite(lastLeft) || !Number.isFinite(lastTop)) return true;
  return (
    Math.abs(left - lastLeft) >= thresholdPx ||
    Math.abs(top - lastTop) >= thresholdPx
  );
}

/**
 * Damped jelly spring easing (docs-算法与参数.md §4.2):
 * 1 - exp(-5t) * cos(9t) -> single crisp overshoot within 500ms.
 */
export function springEase(t: number): number {
  const clamped = Math.max(0, Math.min(1, t));
  return 1 - Math.exp(-5 * clamped) * Math.cos(9 * clamped);
}

/**
 * Computes jelly press squash & directional local stretch (docs-算法与参数.md §4.1).
 * Resting press (dx=0, dy=0) produces scale(1.05, 0.93) — wide & flattened, never shrunk.
 * Dragging shifts transform-origin 30% opposite the pointer so the pointer side bulges out.
 */
export function computePressStretch(
  dx: number,
  dy: number,
): {
  originX: number;
  originY: number;
  translateX: number;
  translateY: number;
  scaleX: number;
  scaleY: number;
  k: number;
} {
  const sx = 1.05;
  const sy = 0.93;
  const dist = Math.hypot(dx, dy);
  if (dist < 1e-4) {
    return {
      originX: 50,
      originY: 50,
      translateX: 0,
      translateY: 0,
      scaleX: sx,
      scaleY: sy,
      k: 0,
    };
  }
  const ux = dx / dist;
  const uy = dy / dist;
  const k = Math.min(0.14, dist / 900);
  return {
    originX: 50 - ux * 30,
    originY: 50 - uy * 30,
    translateX: ux * k * 26,
    translateY: uy * k * 26,
    scaleX: sx * (1 + k),
    scaleY: sy * (1 + k * 0.75),
    k,
  };
}

/**
 * Linear distance falloff for mutual cross-glass illumination (docs-算法与参数.md §3).
 */
export function computeIlluminationIntensity(
  srcX: number,
  srcY: number,
  targetCenterX: number,
  targetCenterY: number,
  radius: number,
  base: number,
): number {
  if (radius <= 0 || base <= 0) return 0;
  const d = Math.hypot(targetCenterX - srcX, targetCenterY - srcY);
  return base * Math.max(0, 1 - d / radius);
}

/**
 * Elliptical 2.6× silhouette scale for volumetric light bloom (docs-算法与参数.md §2).
 * Base core element is 900×900px, scaled to match pill/button aspect ratio.
 */
export function computeVolumetricLightScale(
  width: number,
  height: number,
): { scaleX: number; scaleY: number } {
  const safeW = Math.max(24, width);
  const safeH = Math.max(24, height);
  return {
    scaleX: (safeW * 2.6) / 900,
    scaleY: (safeH * 2.6) / 900,
  };
}

export const BACKDROP_FRAME_HEADER_BYTES = 36;
export const BACKDROP_FRAME_VERSION = 1;

export interface BackdropFrameHeader {
  version: number;
  flags: number;
  isDxgi: boolean;
  seq: number;
  roiXDip: number;
  roiYDip: number;
  roiWDip: number;
  roiHDip: number;
  pixelW: number;
  pixelH: number;
}

export interface BackdropFramePacket {
  header: BackdropFrameHeader;
  rgba: Uint8ClampedArray<ArrayBuffer>;
}

export interface CanvasSliceBlitRect {
  sx: number;
  sy: number;
  sw: number;
  sh: number;
  dx: number;
  dy: number;
  dw: number;
  dh: number;
}

/**
 * Parses an ATPB v1 binary backdrop frame (36-byte LE header + tightly packed RGBA8888).
 * Returns a zero-copy Uint8ClampedArray view over the underlying ArrayBuffer.
 */
export function parseBackdropFramePacket(
  buffer: ArrayBuffer,
): BackdropFramePacket | null {
  if (buffer.byteLength < BACKDROP_FRAME_HEADER_BYTES) return null;
  const bytes = new Uint8Array(buffer, 0, 4);
  if (
    bytes[0] !== 0x41 ||
    bytes[1] !== 0x54 ||
    bytes[2] !== 0x50 ||
    bytes[3] !== 0x42
  ) {
    return null;
  }
  const dv = new DataView(buffer);
  const version = dv.getUint16(4, true);
  if (version !== BACKDROP_FRAME_VERSION) return null;
  const flags = dv.getUint16(6, true);
  const seqLo = dv.getUint32(8, true);
  const seqHi = dv.getUint32(12, true);
  const seq = seqHi * 4294967296 + seqLo;
  const roiXDip = dv.getInt32(16, true);
  const roiYDip = dv.getInt32(20, true);
  const roiWDip = dv.getInt32(24, true);
  const roiHDip = dv.getInt32(28, true);
  const pixelW = dv.getUint16(32, true);
  const pixelH = dv.getUint16(34, true);
  if (roiWDip <= 0 || roiHDip <= 0 || pixelW <= 0 || pixelH <= 0) return null;
  const rgbaLen = pixelW * pixelH * 4;
  if (buffer.byteLength < BACKDROP_FRAME_HEADER_BYTES + rgbaLen) return null;
  return {
    header: {
      version,
      flags,
      isDxgi: (flags & 1) !== 0,
      seq,
      roiXDip,
      roiYDip,
      roiWDip,
      roiHDip,
      pixelW,
      pixelH,
    },
    rgba: new Uint8ClampedArray(buffer, BACKDROP_FRAME_HEADER_BYTES, rgbaLen),
  };
}

/**
 * Maps a glass element viewport rect (DIP) onto the ROI-cropped shared backdrop canvas
 * and clamps out-of-bounds edges cleanly to prevent Canvas IndexSizeError.
 */
export function computeCanvasSliceSourceRect(
  elemRect: { left: number; top: number; width: number; height: number },
  header: Pick<
    BackdropFrameHeader,
    'roiXDip' | 'roiYDip' | 'roiWDip' | 'roiHDip' | 'pixelW' | 'pixelH'
  >,
  dstW: number,
  dstH: number,
): CanvasSliceBlitRect | null {
  if (
    elemRect.width <= 0 ||
    elemRect.height <= 0 ||
    header.roiWDip <= 0 ||
    header.roiHDip <= 0 ||
    header.pixelW <= 0 ||
    header.pixelH <= 0 ||
    dstW <= 0 ||
    dstH <= 0
  ) {
    return null;
  }
  const ix0 = Math.max(elemRect.left, header.roiXDip);
  const iy0 = Math.max(elemRect.top, header.roiYDip);
  const ix1 = Math.min(elemRect.left + elemRect.width, header.roiXDip + header.roiWDip);
  const iy1 = Math.min(elemRect.top + elemRect.height, header.roiYDip + header.roiHDip);
  if (ix1 <= ix0 || iy1 <= iy0) return null;

  const sx = Math.max(0, Math.min(header.pixelW - 1, ((ix0 - header.roiXDip) / header.roiWDip) * header.pixelW));
  const sy = Math.max(0, Math.min(header.pixelH - 1, ((iy0 - header.roiYDip) / header.roiHDip) * header.pixelH));
  const sw = Math.max(1e-3, Math.min(header.pixelW - sx, ((ix1 - ix0) / header.roiWDip) * header.pixelW));
  const sh = Math.max(1e-3, Math.min(header.pixelH - sy, ((iy1 - iy0) / header.roiHDip) * header.pixelH));
  const dx = ((ix0 - elemRect.left) / elemRect.width) * dstW;
  const dy = ((iy0 - elemRect.top) / elemRect.height) * dstH;
  const dw = ((ix1 - ix0) / elemRect.width) * dstW;
  const dh = ((iy1 - iy0) / elemRect.height) * dstH;
  return { sx, sy, sw, sh, dx, dy, dw, dh };
}

/**
 * Single-concurrency latest-frame backpressure coordinator: never queues stale frames.
 */
export class BackdropStreamBackpressure {
  private inFlight = false;
  private pendingSeq = 0;
  private renderedSeq = 0;

  onPing(seq: number): number | null {
    if (!Number.isFinite(seq) || seq <= this.renderedSeq) return null;
    if (this.inFlight) {
      if (seq > this.pendingSeq) this.pendingSeq = seq;
      return null;
    }
    this.inFlight = true;
    this.pendingSeq = 0;
    return seq;
  }

  onFetchComplete(fetchedSeq: number, applied: boolean): number | null {
    if (applied && fetchedSeq > this.renderedSeq) {
      this.renderedSeq = fetchedSeq;
    }
    this.inFlight = false;
    if (this.pendingSeq > this.renderedSeq) {
      const next = this.pendingSeq;
      this.pendingSeq = 0;
      this.inFlight = true;
      return next;
    }
    this.pendingSeq = 0;
    return null;
  }

  reset(): void {
    this.inFlight = false;
    this.pendingSeq = 0;
    this.renderedSeq = 0;
  }
}
