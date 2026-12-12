import React, { useEffect, useRef } from "react";
import {
  BackdropStreamBackpressure,
  type BackdropFrameHeader,
  LIQUID_GLASS_ROLE_PARAMS,
  type LiquidGlassRole,
  computeCanvasSliceSourceRect,
  parseBackdropFramePacket,
  buildBackdropFilterCss,
  buildRefractionLayerFilterCss,
  buildSafeBackdropFilterCss,
  computeIlluminationIntensity,
  computePressStretch,
  computeVolumetricLightScale,
  generateDisplacementMap,
  shouldSyncBackdropOffset,
  springEase,
} from "../liquidGlassEngine";

const SVG_NS = "http://www.w3.org/2000/svg";
const XLINK_NS = "http://www.w3.org/1999/xlink";

const LIQUID_SELECTOR =
  ".liquid-glass-light, .liquid-glass-dark, .liquid-glass-pill-light, .liquid-glass-pill-dark, .liquid-panel-light, .liquid-panel-dark";

const PILL_PRESS_SHADOW_LIGHT =
  "0 2px 5px rgba(15,23,42,0.16), inset 0 -6px 14px rgba(0,0,0,0.13), 0 0 6px 1px rgba(255,255,255,0.22), inset 0 1px 0 rgba(255,255,255,0.92), inset 0 0 8px 1px rgba(255,255,255,0.24)";

const PILL_PRESS_SHADOW_DARK =
  "0 2px 6px rgba(0,0,0,0.34), inset 0 -6px 16px rgba(0,0,0,0.24), 0 0 6px 1px rgba(255,255,255,0.11), inset 0 1px 0 rgba(255,255,255,0.52), inset 0 0 8px 1px rgba(255,255,255,0.14)";

export interface CachedDisplacementEntry {
  dataUrl: string;
  filterScale: string;
}

export function makeDisplacementCacheKey(
  role: LiquidGlassRole,
  cssW: number,
  cssH: number,
  strength: number,
): string {
  return `${role}:${cssW}x${cssH}:${strength.toFixed(2)}`;
}

export class DisplacementMapCache {
  private readonly map = new Map<string, CachedDisplacementEntry>();
  private readonly maxEntries: number;
  constructor(maxEntries = 32) {
    this.maxEntries = Math.max(4, maxEntries);
  }
  get(key: string): CachedDisplacementEntry | undefined {
    const hit = this.map.get(key);
    if (!hit) return undefined;
    this.map.delete(key);
    this.map.set(key, hit);
    return hit;
  }
  set(key: string, value: CachedDisplacementEntry): void {
    this.map.delete(key);
    this.map.set(key, value);
    if (this.map.size > this.maxEntries) {
      const oldest = this.map.keys().next().value;
      if (oldest !== undefined) this.map.delete(oldest);
    }
  }
  get size(): number { return this.map.size; }
  clear(): void { this.map.clear(); }
}

export class PositionPumpController {
  private idleFrames = 0;
  private readonly maxIdleFrames: number;
  constructor(maxIdleFrames = 2) {
    this.maxIdleFrames = Math.max(1, maxIdleFrames);
  }
  wake(): void { this.idleFrames = 0; }
  shouldContinueAfterTick(moved: boolean, hasActiveMotion: boolean): boolean {
    if (moved || hasActiveMotion) { this.idleFrames = 0; return true; }
    this.idleFrames += 1;
    return this.idleFrames < this.maxIdleFrames;
  }
  getIdleFrames(): number { return this.idleFrames; }
}

export class DelegatedPointerTracker<T> {
  private active: T | null = null;
  activate(target: T): void { this.active = target; }
  current(): T | null { return this.active; }
  release(target?: T): T | null {
    if (target !== undefined && this.active !== target) return null;
    const prev = this.active;
    this.active = null;
    return prev;
  }
}

interface GlassBinding {
  id: string;
  filterId: string;
  role: LiquidGlassRole;
  isPill: boolean;
  isDark: boolean;
  el: HTMLElement;
  filterEl: SVGFilterElement;
  feImageEl: SVGFEImageElement;
  feDispEl: SVGFEDisplacementMapElement;
  canvas: HTMLCanvasElement;
  ctx: CanvasRenderingContext2D | null;
  backdropEl: HTMLDivElement;
  sliceEl: HTMLDivElement;
  bgCanvas: HTMLCanvasElement;
  bgCtx: CanvasRenderingContext2D | null;
  glowEl: HTMLSpanElement;
  resizeObserver: ResizeObserver;
  strength: number;
  lastW: number;
  lastH: number;
  lastLeft: number;
  lastTop: number;
  lastRectW: number;
  lastRectH: number;
  lastStrength: number;
  lastRole: LiquidGlassRole;
  rafId: number | null;
  roTimerId: number | null;
  jellyRafId: number | null;
  pointerActive: boolean;
  startX: number;
  startY: number;
  lastK: number;
  cleanupListeners: () => void;
}

function detectRole(el: HTMLElement): {
  role: LiquidGlassRole;
  isPill: boolean;
  isDark: boolean;
} | null {
  const cl = el.classList;
  if (cl.contains("liquid-glass-pill-light")) {
    return { role: "pill", isPill: true, isDark: false };
  }
  if (cl.contains("liquid-glass-pill-dark")) {
    return { role: "pill", isPill: true, isDark: true };
  }
  if (cl.contains("liquid-glass-light")) {
    return { role: "bar", isPill: false, isDark: false };
  }
  if (cl.contains("liquid-glass-dark")) {
    return { role: "bar", isPill: false, isDark: true };
  }
  if (cl.contains("liquid-panel-light")) {
    return { role: "panel", isPill: false, isDark: false };
  }
  if (cl.contains("liquid-panel-dark")) {
    return { role: "panel", isPill: false, isDark: true };
  }
  return null;
}

function isLowSpecActive(el: HTMLElement): boolean {
  return Boolean(el.closest('[data-liquid-low-spec="1"]'));
}

function prefersReducedMotion(): boolean {
  return (
    typeof window !== "undefined" &&
    typeof window.matchMedia === "function" &&
    window.matchMedia("(prefers-reduced-motion: reduce)").matches
  );
}

/**
 * Emits a subtle glass-clipped 420ms specular press ripple inside a pressed glass pill/button.
 * Completely pointer-events: none and self-cleans after 480ms.
 */
function emitVolumetricLight(
  el: HTMLElement,
  registerCleanup?: (cleanup: () => void) => () => void,
  clientX?: number,
  clientY?: number,
): void {
  if (prefersReducedMotion() || isLowSpecActive(el)) return;
  const r = el.getBoundingClientRect();
  if (r.width < 12 || r.height < 12) return;

  const localW = Math.max(12, el.offsetWidth || r.width);
  const localH = Math.max(12, el.offsetHeight || r.height);
  const localX =
    clientX !== undefined && r.width > 0
      ? Math.max(0, Math.min(localW, ((clientX - r.left) / r.width) * localW))
      : localW / 2;
  const localY =
    clientY !== undefined && r.height > 0
      ? Math.max(0, Math.min(localH, ((clientY - r.top) / r.height) * localH))
      : localH / 2;

  const { scaleX, scaleY } = computeVolumetricLightScale(localW, localH);
  const wrap = document.createElement("div");
  wrap.className = "liquid-vl-wrap";
  wrap.setAttribute("aria-hidden", "true");
  wrap.style.left = `${localX.toFixed(1)}px`;
  wrap.style.top = `${localY.toFixed(1)}px`;
  wrap.style.transform = `translate(-50%, -50%) scale(${scaleX.toFixed(4)}, ${scaleY.toFixed(4)})`;

  const core = document.createElement("div");
  core.className = "liquid-vl-core";
  const rays = document.createElement("div");
  rays.className = "liquid-vl-rays";

  wrap.appendChild(core);
  wrap.appendChild(rays);
  el.appendChild(wrap);

  let playRafId: number | null = null;
  let removeTimerId: number | null = null;
  let unregister = () => {};
  const cleanup = () => {
    if (playRafId !== null) { cancelAnimationFrame(playRafId); playRafId = null; }
    if (removeTimerId !== null) { window.clearTimeout(removeTimerId); removeTimerId = null; }
    wrap.remove();
    unregister();
  };
  if (registerCleanup) unregister = registerCleanup(cleanup);
  playRafId = requestAnimationFrame(() => { playRafId = null; wrap.classList.add("is-playing"); });
  removeTimerId = window.setTimeout(() => { removeTimerId = null; cleanup(); }, 480);
}

/**
 * Reactive Liquid Glass Optical Engine — faithful React/TypeScript port of
 * https://github.com/xiaofangstudio/liquid-glass-web (MIT, based on shuding/liquid-glass MIT).
 *
 * Automatically discovers every `.liquid-glass-*` and `.liquid-panel-*` surface in the DOM,
 * synthesizes its exact-size inset-SDF displacement map on an offscreen `<canvas>`, mounts a
 * dedicated `<filter filterUnits="userSpaceOnUse">` synced via `ResizeObserver`, and wires
 * press-thickening, elliptical volumetric light, mutual cross-glass illumination, and damped
 * jelly spring physics — while respecting `[data-liquid-low-spec="1"]` instant fallback.
 */
export const LiquidGlassSvgDefs: React.FC = () => {
  const defsRef = useRef<SVGDefsElement | null>(null);

  useEffect(() => {
    const defs = defsRef.current;
    if (!defs) return;

    const bindings = new Map<HTMLElement, GlassBinding>();
    const displacementCache = new DisplacementMapCache(32);
    const pointerTracker = new DelegatedPointerTracker<GlassBinding>();
    const posPump = new PositionPumpController(2);
    const activeVolumetricCleanups = new Set<() => void>();
    const registerVolumetricCleanup = (fn: () => void) => {
      activeVolumetricCleanups.add(fn);
      return () => {
        activeVolumetricCleanups.delete(fn);
      };
    };
    let urlBackdropSupported: boolean | null = null;
    let nextUid = 0;

    const setLit = (binding: GlassBinding, cx: number, cy: number, intensity: number) => {
      if (intensity <= 0.02 || isLowSpecActive(binding.el)) {
        binding.glowEl.style.opacity = "0";
        return;
      }
      const r = binding.el.getBoundingClientRect();
      if (r.width <= 0 || r.height <= 0) return;
      const lx = ((cx - r.left) / r.width) * 100;
      const ly = ((cy - r.top) / r.height) * 100;
      binding.glowEl.style.setProperty("--lx", `${lx.toFixed(1)}%`);
      binding.glowEl.style.setProperty("--ly", `${ly.toFixed(1)}%`);
      binding.glowEl.style.opacity = Math.min(1, intensity).toFixed(2);
    };

    const illuminateNeighbors = (
      srcEl: HTMLElement,
      cx: number,
      cy: number,
      radius: number,
      base: number,
    ) => {
      bindings.forEach((b) => {
        if (b.el === srcEl) return;
        const r = b.el.getBoundingClientRect();
        if (r.width <= 0 || r.height <= 0) return;
        const intensity = computeIlluminationIntensity(
          cx,
          cy,
          r.left + r.width / 2,
          r.top + r.height / 2,
          radius,
          base,
        );
        setLit(b, cx, cy, intensity);
      });
    };

    const clearAllIllumination = () => {
      bindings.forEach((b) => {
        b.glowEl.style.opacity = "0";
      });
    };

    const rasterizeBinding = (binding: GlassBinding, force = false) => {
      const { el, filterEl, feImageEl, feDispEl, canvas, ctx } = binding;
      if (!el.isConnected) return;

      if (isLowSpecActive(el)) {
        el.style.removeProperty("backdrop-filter");
        el.style.removeProperty("-webkit-backdrop-filter");
        binding.sliceEl.style.removeProperty("filter");
        el.removeAttribute("data-lg-filter");
        binding.glowEl.style.opacity = "0";
        binding.lastW = 0;
        binding.lastH = 0;
        return;
      }

      const cssW = Math.round(el.offsetWidth);
      const cssH = Math.round(el.offsetHeight);
      if (cssW < 4 || cssH < 4) return;

      if (
        !force &&
        binding.lastW > 0 &&
        binding.lastH > 0 &&
        Math.abs(cssW - binding.lastW) < 2 &&
        Math.abs(cssH - binding.lastH) < 2 &&
        binding.strength === binding.lastStrength &&
        binding.role === binding.lastRole
      ) {
        return;
      }

      binding.lastW = cssW;
      binding.lastH = cssH;
      binding.lastStrength = binding.strength;
      binding.lastRole = binding.role;

      const params = LIQUID_GLASS_ROLE_PARAMS[binding.role];
      const cacheKey = makeDisplacementCacheKey(binding.role, cssW, cssH, binding.strength);
      let cached = displacementCache.get(cacheKey);
      if (!cached) {
        const map = generateDisplacementMap(cssW, cssH, {
          rad: params.rad,
          edge: params.edge,
          ref: params.ref,
          strength: binding.strength,
        });
        let dataUrl = "";
        if (ctx) {
          canvas.width = map.width;
          canvas.height = map.height;
          const imgData = ctx.createImageData(map.width, map.height);
          imgData.data.set(map.data);
          ctx.putImageData(imgData, 0, 0);
          dataUrl = canvas.toDataURL("image/png");
        }
        cached = { dataUrl, filterScale: map.filterScale.toFixed(3) };
        if (dataUrl) {
          displacementCache.set(cacheKey, cached);
        }
      }

      if (cached.dataUrl) {
        feImageEl.setAttribute("href", cached.dataUrl);
        feImageEl.setAttributeNS(XLINK_NS, "href", cached.dataUrl);
      }

      filterEl.setAttribute("width", String(cssW));
      filterEl.setAttribute("height", String(cssH));
      feImageEl.setAttribute("width", String(cssW));
      feImageEl.setAttribute("height", String(cssH));
      feDispEl.setAttribute("scale", cached.filterScale);

      const hasDesktopBackdrop =
        document.documentElement.getAttribute("data-atp-has-backdrop") === "1";

      if (hasDesktopBackdrop) {
        // Transparent desktop window mode (Plan A real-time canvas stream + Fix A fallback):
        // Exact 1:1 `cssW × cssH` `.liquid-refract-bg` hosts `.liquid-refract-canvas` (when
        // `data-atp-backdrop-stream="1"`) or falls back to `--atp-backdrop-url` at `-left -top`,
        // applying SVG `feDisplacementMap` via standard `filter:` while outer `backdrop-filter`
        // stays on the safe standard blur chain (never `none`).
        const safeCss = buildSafeBackdropFilterCss(params);
        el.style.backdropFilter = safeCss;
        el.style.setProperty("-webkit-backdrop-filter", safeCss);
        binding.sliceEl.style.filter = buildRefractionLayerFilterCss(
          binding.filterId,
          params,
        );
      } else {
        // Same-page preview mode (or fallback before desktop snapshot arrives):
        // Apply SVG `feDisplacementMap` directly via `backdrop-filter: url(#...)`, with cached
        // engine capability check to avoid per-element forced reflow via `getComputedStyle`.
        binding.sliceEl.style.removeProperty("filter");
        if (urlBackdropSupported === false) {
          const safeCss = buildSafeBackdropFilterCss(params);
          el.style.backdropFilter = safeCss;
          el.style.setProperty("-webkit-backdrop-filter", safeCss);
        } else {
          const fullCss = buildBackdropFilterCss(binding.filterId, params);
          el.style.backdropFilter = fullCss;
          el.style.setProperty("-webkit-backdrop-filter", fullCss);
          if (urlBackdropSupported === null) {
            const computed = window.getComputedStyle(el).backdropFilter;
            urlBackdropSupported = Boolean(computed && computed !== "none");
            if (!urlBackdropSupported) {
              const safeCss = buildSafeBackdropFilterCss(params);
              el.style.backdropFilter = safeCss;
              el.style.setProperty("-webkit-backdrop-filter", safeCss);
            }
          }
        }
      }
      el.setAttribute("data-lg-filter", binding.filterId);
    };

    const scheduleRasterize = (binding: GlassBinding, force = false) => {
      if (binding.rafId !== null) {
        cancelAnimationFrame(binding.rafId);
      }
      binding.rafId = requestAnimationFrame(() => {
        binding.rafId = null;
        rasterizeBinding(binding, force);
      });
    };

    const scheduleResizeRasterize = (binding: GlassBinding) => {
      if (binding.roTimerId !== null) {
        window.clearTimeout(binding.roTimerId);
      }
      binding.roTimerId = window.setTimeout(() => {
        binding.roTimerId = null;
        scheduleRasterize(binding, false);
        wakePosLoop();
        if (sharedHeader) {
          scheduleStreamBlit();
        }
      }, 90);
    };

    const runJellyBack = (binding: GlassBinding, fromK: number) => {
      if (binding.jellyRafId !== null) {
        cancelAnimationFrame(binding.jellyRafId);
        binding.jellyRafId = null;
      }
      if (prefersReducedMotion()) {
        binding.el.style.removeProperty("transform");
        binding.el.style.removeProperty("transform-origin");
        return;
      }
      const start = performance.now();
      const dur = 500;
      const amp = Math.max(0.055, fromK * 1.15);

      const step = (now: number) => {
        const t = Math.min(1, (now - start) / dur);
        const wobble = amp * (1 - springEase(t));
        const sx = 1 + wobble;
        const sy = 1 - wobble * 0.45;
        binding.el.style.transform = `scale(${sx.toFixed(4)}, ${sy.toFixed(4)})`;
        if (t < 1 && binding.el.isConnected) {
          binding.jellyRafId = requestAnimationFrame(step);
        } else {
          binding.jellyRafId = null;
          binding.el.style.removeProperty("transform");
          binding.el.style.removeProperty("transform-origin");
        }
      };

      binding.jellyRafId = requestAnimationFrame(step);
      wakePosLoop();
    };

    const finishPointerInteraction = (binding: GlassBinding) => {
      if (!binding.pointerActive) return;
      binding.pointerActive = false;
      binding.strength = 1.0;
      scheduleRasterize(binding, true);
      clearAllIllumination();

      if (binding.isPill) {
        binding.el.style.removeProperty("box-shadow");
        runJellyBack(binding, binding.lastK);
      }
    };

    const onWindowPointerMove = (e: PointerEvent) => {
      if (e.buttons !== 0) {
        wakePosLoop();
      }
      const binding = pointerTracker.current();
      if (!binding || !binding.pointerActive || isLowSpecActive(binding.el)) return;
      wakePosLoop();
      illuminateNeighbors(
        binding.el,
        e.clientX,
        e.clientY,
        binding.isPill ? 280 : 240,
        binding.isPill ? 0.30 : 0.18,
      );
      if (binding.isPill && !prefersReducedMotion()) {
        const stretch = computePressStretch(
          e.clientX - binding.startX,
          e.clientY - binding.startY,
        );
        binding.lastK = stretch.k;
        binding.el.style.transformOrigin = `${stretch.originX.toFixed(1)}% ${stretch.originY.toFixed(1)}%`;
        binding.el.style.transform = `translate(${stretch.translateX.toFixed(2)}px, ${stretch.translateY.toFixed(2)}px) scale(${stretch.scaleX.toFixed(4)}, ${stretch.scaleY.toFixed(4)})`;
      }
    };

    const onWindowPointerEnd = () => {
      const binding = pointerTracker.release();
      if (binding) {
        finishPointerInteraction(binding);
      }
    };

    const attachElement = (el: HTMLElement) => {
      const detected = detectRole(el);
      if (!detected) return;

      const existing = bindings.get(el);
      if (existing) {
        const changed =
          existing.role !== detected.role ||
          existing.isPill !== detected.isPill ||
          existing.isDark !== detected.isDark;
        if (changed) {
          existing.role = detected.role;
          existing.isPill = detected.isPill;
          existing.isDark = detected.isDark;
          rasterizeBinding(existing, true);
        }
        return;
      }

      const id = `atp-lg-${++nextUid}`;
      const filterId = `${id}_filter`;
      const mapId = `${id}_map`;

      const filterEl = document.createElementNS(SVG_NS, "filter");
      filterEl.setAttribute("id", filterId);
      filterEl.setAttribute("filterUnits", "userSpaceOnUse");
      filterEl.setAttribute("color-interpolation-filters", "sRGB");
      filterEl.setAttribute("x", "0");
      filterEl.setAttribute("y", "0");
      filterEl.setAttribute("width", String(Math.max(2, el.offsetWidth)));
      filterEl.setAttribute("height", String(Math.max(2, el.offsetHeight)));

      const feImageEl = document.createElementNS(SVG_NS, "feImage");
      feImageEl.setAttribute("id", mapId);
      feImageEl.setAttribute("result", mapId);
      feImageEl.setAttribute("preserveAspectRatio", "none");

      const feDispEl = document.createElementNS(SVG_NS, "feDisplacementMap");
      feDispEl.setAttribute("in", "SourceGraphic");
      feDispEl.setAttribute("in2", mapId);
      feDispEl.setAttribute("xChannelSelector", "R");
      feDispEl.setAttribute("yChannelSelector", "G");
      feDispEl.setAttribute("scale", "0");

      filterEl.appendChild(feImageEl);
      filterEl.appendChild(feDispEl);
      defs.appendChild(filterEl);

      const canvas = document.createElement("canvas");
      const ctx = canvas.getContext("2d");

      // Fix A: Exact-size `100% × 100%` screen-aligned desktop backdrop layer behind glass children
      // (`z-index: -1` inside `isolation: isolate`). Uses `background-position: -left -top` so
      // `SourceGraphic` matches `<filter filterUnits="userSpaceOnUse" width=cssW height=cssH>` 1:1.
      const backdropEl = document.createElement("div");
      backdropEl.className = "liquid-refract-backdrop";
      backdropEl.setAttribute("aria-hidden", "true");
      backdropEl.setAttribute("data-atp-desktop-backdrop", "1");
      const sliceEl = document.createElement("div");
      sliceEl.className = "liquid-refract-bg";
      const bgCanvas = document.createElement("canvas");
      bgCanvas.className = "liquid-refract-canvas";
      const bgCtx = bgCanvas.getContext("2d", { alpha: true });
      sliceEl.appendChild(bgCanvas);
      const tintEl = document.createElement("div");
      tintEl.className = "liquid-refract-tint";
      backdropEl.appendChild(sliceEl);
      backdropEl.appendChild(tintEl);
      el.insertBefore(backdropEl, el.firstChild);

      // Mutual illumination overlay (soft-light radial gradient facing light source)
      const glowEl = document.createElement("span");
      glowEl.className = "liquid-lit-glow";
      glowEl.setAttribute("aria-hidden", "true");
      el.appendChild(glowEl);

      const binding: GlassBinding = {
        id,
        filterId,
        role: detected.role,
        isPill: detected.isPill,
        isDark: detected.isDark,
        el,
        filterEl,
        feImageEl,
        feDispEl,
        canvas,
        ctx,
        backdropEl,
        sliceEl,
        bgCanvas,
        bgCtx,
        glowEl,
        resizeObserver: null as unknown as ResizeObserver,
        strength: 1.0,
        lastW: 0,
        lastH: 0,
        lastLeft: Number.NaN,
        lastTop: Number.NaN,
        lastRectW: Number.NaN,
        lastRectH: Number.NaN,
        lastStrength: 1.0,
        lastRole: detected.role,
        rafId: null,
        roTimerId: null,
        jellyRafId: null,
        pointerActive: false,
        startX: 0,
        startY: 0,
        lastK: 0,
        cleanupListeners: () => {},
      };

      const onPointerDown = (e: PointerEvent) => {
        if (isLowSpecActive(el)) return;
        const prevActive = pointerTracker.release();
        if (prevActive && prevActive !== binding) {
          finishPointerInteraction(prevActive);
        }
        binding.pointerActive = true;
        binding.startX = e.clientX;
        binding.startY = e.clientY;
        binding.lastK = 0;
        pointerTracker.activate(binding);
        wakePosLoop();

        // Press thickening: exact docs-算法与参数.md §1.2 (1.3 on pills, 1.2 on bar/panel)
        binding.strength = binding.isPill ? 1.3 : 1.18;
        scheduleRasterize(binding, true);

        // Mutual illumination across neighboring glass surfaces
        illuminateNeighbors(
          el,
          e.clientX,
          e.clientY,
          binding.isPill ? 280 : 240,
          binding.isPill ? 0.34 : 0.20,
        );

        // Jelly squash + elliptical volumetric light on interactive pills/buttons
        if (binding.isPill && !prefersReducedMotion()) {
          if (binding.jellyRafId !== null) {
            cancelAnimationFrame(binding.jellyRafId);
            binding.jellyRafId = null;
          }
          el.style.boxShadow = binding.isDark
            ? PILL_PRESS_SHADOW_DARK
            : PILL_PRESS_SHADOW_LIGHT;
          el.style.transformOrigin = "50% 50%";
          el.style.transform = "scale(1.05, 0.93)";
          emitVolumetricLight(el, registerVolumetricCleanup, e.clientX, e.clientY);
        }
      };

      el.addEventListener("pointerdown", onPointerDown, { passive: true });

      binding.cleanupListeners = () => {
        el.removeEventListener("pointerdown", onPointerDown);
      };

      const ro = new ResizeObserver(() => {
        scheduleResizeRasterize(binding);
      });
      ro.observe(el);
      binding.resizeObserver = ro;

      bindings.set(el, binding);
      rasterizeBinding(binding, true);
    };

    const detachElement = (el: HTMLElement) => {
      const binding = bindings.get(el);
      if (!binding) return;
      bindings.delete(el);
      pointerTracker.release(binding);

      if (binding.rafId !== null) cancelAnimationFrame(binding.rafId);
      if (binding.roTimerId !== null) window.clearTimeout(binding.roTimerId);
      if (binding.jellyRafId !== null) cancelAnimationFrame(binding.jellyRafId);
      binding.resizeObserver.disconnect();
      binding.cleanupListeners();
      binding.filterEl.remove();
      binding.backdropEl.remove();
      binding.glowEl.remove();

      el.style.removeProperty("backdrop-filter");
      el.style.removeProperty("-webkit-backdrop-filter");
      el.style.removeProperty("box-shadow");
      el.style.removeProperty("transform");
      el.style.removeProperty("transform-origin");
      el.removeAttribute("data-lg-filter");
    };

    // Plan A: Global shared offscreen canvas + single-concurrency backpressure stream consumer
    const sharedCanvas = document.createElement("canvas");
    const sharedCtx = sharedCanvas.getContext("2d", { alpha: false });
    let sharedImageData: ImageData | null = null;
    let sharedHeader: BackdropFrameHeader | null = null;
    const backpressure = new BackdropStreamBackpressure();
    let streamBlitRaf: number | null = null;
    let disposed = false;

    const blitBindingCanvas = (b: GlassBinding, r: DOMRect) => {
      if (!sharedHeader || !b.bgCtx || r.width <= 1 || r.height <= 1) return;
      const dstW = Math.max(2, Math.min(512, Math.round(r.width * 0.65)));
      const dstH = Math.max(2, Math.min(512, Math.round(r.height * 0.65)));
      if (b.bgCanvas.width !== dstW || b.bgCanvas.height !== dstH) {
        b.bgCanvas.width = dstW;
        b.bgCanvas.height = dstH;
      }
      const blit = computeCanvasSliceSourceRect(
        { left: r.left, top: r.top, width: r.width, height: r.height },
        sharedHeader,
        dstW,
        dstH,
      );
      if (!blit) {
        b.bgCtx.clearRect(0, 0, dstW, dstH);
        return;
      }
      if (
        blit.dx > 0.5 ||
        blit.dy > 0.5 ||
        blit.dx + blit.dw < dstW - 0.5 ||
        blit.dy + blit.dh < dstH - 0.5
      ) {
        b.bgCtx.clearRect(0, 0, dstW, dstH);
      }
      b.bgCtx.drawImage(
        sharedCanvas,
        blit.sx,
        blit.sy,
        blit.sw,
        blit.sh,
        blit.dx,
        blit.dy,
        blit.dw,
        blit.dh,
      );
    };

    const blitAllStreamBindings = () => {
      if (!sharedHeader) return;
      bindings.forEach((b) => {
        if (!b.el.isConnected) return;
        blitBindingCanvas(b, b.el.getBoundingClientRect());
      });
    };

    const scheduleStreamBlit = () => {
      if (isInputBusy()) {
        deferredBlitPending = true;
        return;
      }
      if (streamBlitRaf !== null || disposed) return;
      streamBlitRaf = requestAnimationFrame(() => {
        streamBlitRaf = null;
        blitAllStreamBindings();
      });
    };

    let imeComposing = false;
    let typingQuietUntil = 0;
    let deferredPingSeq: number | null = null;
    let deferredBlitPending = false;
    let typingFlushTimer: number | null = null;
    const isInputBusy = () => imeComposing || performance.now() < typingQuietUntil;
    const isEditableInputTarget = (target: EventTarget | null) => {
      if (!(target instanceof HTMLElement)) return false;
      const tag = target.tagName;
      if (tag === "TEXTAREA" || tag === "INPUT" || tag === "SELECT") return true;
      return Boolean(
        target.isContentEditable ||
          target.closest('[contenteditable="true"], [contenteditable=""]'),
      );
    };

    const flushDeferredBackdropWork = () => {
      typingFlushTimer = null;
      if (disposed || isInputBusy()) return;
      const root = document.documentElement;
      if (
        deferredPingSeq !== null &&
        root.getAttribute("data-atp-backdrop-wanted") === "1"
      ) {
        const pingSeq = deferredPingSeq;
        deferredPingSeq = null;
        const target = backpressure.onPing(pingSeq);
        if (target !== null) {
          deferredBlitPending = false;
          fetchBackdropFrame(target);
          return;
        }
      }
      deferredPingSeq = null;
      if (deferredBlitPending && sharedHeader) {
        deferredBlitPending = false;
        scheduleStreamBlit();
      }
    };

    const scheduleTypingFlush = (delayMs: number) => {
      if (typingFlushTimer !== null) {
        window.clearTimeout(typingFlushTimer);
      }
      typingFlushTimer = window.setTimeout(flushDeferredBackdropWork, delayMs);
    };

    const onInputCompositionStart = (e: CompositionEvent) => {
      if (!isEditableInputTarget(e.target)) return;
      imeComposing = true;
    };
    const onInputCompositionEnd = (e: CompositionEvent) => {
      if (!isEditableInputTarget(e.target)) return;
      imeComposing = false;
      typingQuietUntil = performance.now() + 140;
      scheduleTypingFlush(160);
    };
    const onInputActivity = (e: Event) => {
      if (!isEditableInputTarget(e.target)) return;
      typingQuietUntil = performance.now() + 260;
      scheduleTypingFlush(280);
    };

    const fetchBackdropFrame = (seq: number) => {
      if (disposed) return;
      const url = `http://atpbackdrop.localhost/frame/${seq}`;
      void fetch(url, { cache: "no-store" })
        .then((res) => (res.status === 200 ? res.arrayBuffer() : null))
        .then((buf) => {
          if (disposed) return;
          const root = document.documentElement;
          if (root.getAttribute("data-atp-backdrop-wanted") !== "1") {
            backpressure.reset();
            return;
          }
          let applied = false;
          if (buf && sharedCtx) {
            const pkt = parseBackdropFramePacket(buf);
            if (pkt) {
              const { pixelW, pixelH } = pkt.header;
              if (sharedCanvas.width !== pixelW || sharedCanvas.height !== pixelH) {
                sharedCanvas.width = pixelW;
                sharedCanvas.height = pixelH;
                sharedImageData = sharedCtx.createImageData(pixelW, pixelH);
              } else if (!sharedImageData) {
                sharedImageData = sharedCtx.createImageData(pixelW, pixelH);
              }
              sharedImageData.data.set(pkt.rgba);
              sharedCtx.putImageData(sharedImageData, 0, 0);
              sharedHeader = pkt.header;
              if (root.getAttribute("data-atp-has-backdrop") !== "1") {
                root.setAttribute("data-atp-has-backdrop", "1");
              }
              if (root.getAttribute("data-atp-backdrop-stream") !== "1") {
                root.setAttribute("data-atp-backdrop-stream", "1");
              }
              scheduleStreamBlit();
              applied = true;
            }
          }
          const nextSeq = backpressure.onFetchComplete(seq, applied);
          if (nextSeq !== null) {
            fetchBackdropFrame(nextSeq);
          }
        })
        .catch(() => {
          if (disposed) return;
          const nextSeq = backpressure.onFetchComplete(seq, false);
          if (nextSeq !== null) {
            fetchBackdropFrame(nextSeq);
          }
        });
    };

    const winWithPing = window as unknown as { __ATP_BACKDROP_PING__?: (seq: number) => void };
    const backdropPingHandler = (seq: number) => {
      if (disposed) return;
      if (document.documentElement.getAttribute("data-atp-backdrop-wanted") !== "1") return;
      if (isInputBusy()) {
        deferredPingSeq = seq;
        return;
      }
      const target = backpressure.onPing(seq);
      if (target !== null) {
        fetchBackdropFrame(target);
      }
    };
    winWithPing.__ATP_BACKDROP_PING__ = backdropPingHandler;

    const syncBackdropPositions = (): boolean => {
      if (document.documentElement.getAttribute("data-atp-has-backdrop") !== "1") {
        return false;
      }
      let anyMoved = false;
      bindings.forEach((b) => {
        if (!b.el.isConnected) return;
        const r = b.el.getBoundingClientRect();
        const posMoved = shouldSyncBackdropOffset(r.left, r.top, b.lastLeft, b.lastTop);
        const sizeMoved =
          Number.isNaN(b.lastRectW) ||
          Math.abs(r.width - b.lastRectW) > 0.4 ||
          Math.abs(r.height - b.lastRectH) > 0.4;
        if (posMoved || (sharedHeader && sizeMoved)) {
          anyMoved = true;
          b.lastLeft = r.left;
          b.lastTop = r.top;
          b.lastRectW = r.width;
          b.lastRectH = r.height;
          if (sharedHeader) {
            blitBindingCanvas(b, r);
          } else {
            b.sliceEl.style.backgroundPosition = `${(-r.left).toFixed(1)}px ${(-r.top).toFixed(1)}px`;
          }
        }
      });
      return anyMoved;
    };

    const hasActiveGlassMotion = (): boolean => {
      if (pointerTracker.current() !== null) return true;
      for (const b of bindings.values()) {
        if (b.jellyRafId !== null) return true;
      }
      return false;
    };

    let posRaf: number | null = null;
    const tickPositions = () => {
      posRaf = null;
      if (
        disposed ||
        bindings.size === 0 ||
        document.documentElement.getAttribute("data-atp-has-backdrop") !== "1"
      ) {
        return;
      }
      const moved = syncBackdropPositions();
      if (posPump.shouldContinueAfterTick(moved, hasActiveGlassMotion())) {
        posRaf = requestAnimationFrame(tickPositions);
      }
    };
    const ensurePosLoop = () => {
      if (
        !disposed &&
        posRaf === null &&
        bindings.size > 0 &&
        document.documentElement.getAttribute("data-atp-has-backdrop") === "1"
      ) {
        posRaf = requestAnimationFrame(tickPositions);
      }
    };
    const wakePosLoop = () => {
      posPump.wake();
      ensurePosLoop();
    };

    const syncAll = () => {
      const liveSet = new Set<HTMLElement>();
      document.querySelectorAll<HTMLElement>(LIQUID_SELECTOR).forEach((el) => {
        liveSet.add(el);
        attachElement(el);
      });

      bindings.forEach((binding, el) => {
        if (!liveSet.has(el) || !el.isConnected) {
          detachElement(el);
        } else {
          // Re-check low-spec state transitions
          const lowSpec = isLowSpecActive(el);
          const hasFilter = el.hasAttribute("data-lg-filter");
          if (lowSpec && hasFilter) {
            rasterizeBinding(binding, true);
          } else if (!lowSpec && !hasFilter) {
            rasterizeBinding(binding, true);
          }
        }
      });
      syncBackdropPositions();
      wakePosLoop();
    };

    window.addEventListener("pointermove", onWindowPointerMove, { passive: true });
    window.addEventListener("pointerup", onWindowPointerEnd, { passive: true });
    window.addEventListener("pointercancel", onWindowPointerEnd, { passive: true });
    window.addEventListener("resize", wakePosLoop, { passive: true });
    window.addEventListener("transitionrun", wakePosLoop, true);
    window.addEventListener("animationstart", wakePosLoop, true);
    window.addEventListener("compositionstart", onInputCompositionStart, true);
    window.addEventListener("compositionend", onInputCompositionEnd, true);
    window.addEventListener("keydown", onInputActivity, true);
    window.addEventListener("input", onInputActivity, true);

    syncAll();

    let syncRaf: number | null = null;
    const scheduleSync = () => {
      if (syncRaf !== null) return;
      syncRaf = requestAnimationFrame(() => {
        syncRaf = null;
        syncAll();
      });
    };

    const nodeMatchesOrContainsGlass = (node: Node | null | undefined): boolean => {
      if (!(node instanceof HTMLElement)) return false;
      if (detectRole(node) !== null) return true;
      return Boolean(node.querySelector(LIQUID_SELECTOR));
    };

    const mo = new MutationObserver((mutations) => {
      for (const m of mutations) {
        if (m.type === "attributes") {
          const t = m.target;
          if (!(t instanceof HTMLElement)) continue;
          if (
            t.classList.contains("liquid-vl-wrap") ||
            t.classList.contains("liquid-refract-backdrop")
          ) {
            continue;
          }
          if (m.attributeName === "data-liquid-low-spec" || detectRole(t) !== null) {
            scheduleSync();
            break;
          }
          continue;
        }
        if (m.type === "childList") {
          let relevant = false;
          for (let i = 0; i < m.addedNodes.length; i++) {
            if (nodeMatchesOrContainsGlass(m.addedNodes[i])) {
              relevant = true;
              break;
            }
          }
          if (!relevant) {
            for (let i = 0; i < m.removedNodes.length; i++) {
              if (nodeMatchesOrContainsGlass(m.removedNodes[i])) {
                relevant = true;
                break;
              }
            }
          }
          if (relevant) {
            scheduleSync();
            break;
          }
        }
      }
    });

    mo.observe(document.body, {
      childList: true,
      subtree: true,
      attributes: true,
      attributeFilter: ["class", "data-liquid-low-spec"],
    });

    const htmlMo = new MutationObserver(() => {
      const root = document.documentElement;
      const wanted = root.getAttribute("data-atp-backdrop-wanted") === "1";
      const hasBackdrop = root.getAttribute("data-atp-has-backdrop") === "1";
      if (!hasBackdrop || !wanted) {
        sharedHeader = null;
        backpressure.reset();
        root.removeAttribute("data-atp-backdrop-stream");
        if (sharedCtx && sharedCanvas.width > 0 && sharedCanvas.height > 0) {
          sharedCtx.clearRect(0, 0, sharedCanvas.width, sharedCanvas.height);
        }
        bindings.forEach((b) => {
          if (b.bgCtx && b.bgCanvas.width > 0 && b.bgCanvas.height > 0) {
            b.bgCtx.clearRect(0, 0, b.bgCanvas.width, b.bgCanvas.height);
          }
        });
      }
      bindings.forEach((b) => {
        b.lastLeft = Number.NaN;
        b.lastTop = Number.NaN;
        b.lastRectW = Number.NaN;
        b.lastRectH = Number.NaN;
        rasterizeBinding(b, true);
      });
      syncBackdropPositions();
      if (sharedHeader) {
        scheduleStreamBlit();
      }
      wakePosLoop();
    });
    htmlMo.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["data-atp-has-backdrop", "data-atp-backdrop-wanted"],
    });

    return () => {
      disposed = true;
      if (winWithPing.__ATP_BACKDROP_PING__ === backdropPingHandler) {
        delete winWithPing.__ATP_BACKDROP_PING__;
      }
      if (streamBlitRaf !== null) cancelAnimationFrame(streamBlitRaf);
      if (syncRaf !== null) cancelAnimationFrame(syncRaf);
      if (posRaf !== null) cancelAnimationFrame(posRaf);
      if (typingFlushTimer !== null) window.clearTimeout(typingFlushTimer);
      window.removeEventListener("pointermove", onWindowPointerMove);
      window.removeEventListener("pointerup", onWindowPointerEnd);
      window.removeEventListener("pointercancel", onWindowPointerEnd);
      window.removeEventListener("resize", wakePosLoop);
      window.removeEventListener("transitionrun", wakePosLoop, true);
      window.removeEventListener("animationstart", wakePosLoop, true);
      window.removeEventListener("compositionstart", onInputCompositionStart, true);
      window.removeEventListener("compositionend", onInputCompositionEnd, true);
      window.removeEventListener("keydown", onInputActivity, true);
      window.removeEventListener("input", onInputActivity, true);
      Array.from(activeVolumetricCleanups).forEach((fn) => fn());
      activeVolumetricCleanups.clear();
      pointerTracker.release();
      displacementCache.clear();
      sharedImageData = null;
      sharedHeader = null;
      sharedCanvas.width = 0;
      sharedCanvas.height = 0;
      mo.disconnect();
      htmlMo.disconnect();
      Array.from(bindings.keys()).forEach((el) => detachElement(el));
    };
  }, []);

  return (
    <svg
      aria-hidden="true"
      focusable="false"
      width="0"
      height="0"
      data-testid="liquid-glass-svg-host"
      style={{
        position: "fixed",
        top: 0,
        left: 0,
        width: 0,
        height: 0,
        pointerEvents: "none",
        overflow: "hidden",
      }}
    >
      <defs ref={defsRef} />
    </svg>
  );
};
