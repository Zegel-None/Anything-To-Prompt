import test from "node:test";
import assert from "node:assert/strict";
import {
  DEFAULT_LIQUID_GLASS_PARAMS,
  LIQUID_GLASS_ROLE_PARAMS,
  buildBackdropFilterCss,
  buildRefractionLayerFilterCss,
  buildSafeBackdropFilterCss,
  computeCanvasResolution,
  computeIlluminationIntensity,
  computePressStretch,
  computeVolumetricLightScale,
  generateDisplacementMap,
  roundedRectSDF,
  shouldSyncBackdropOffset,
  smoothStep,
  springEase,
} from "./liquidGlassEngine";

test("smoothStep handles ascending and descending ranges accurately", () => {
  assert.equal(smoothStep(0, 1, -0.5), 0);
  assert.equal(smoothStep(0, 1, 0), 0);
  assert.equal(smoothStep(0, 1, 0.5), 0.5);
  assert.equal(smoothStep(0, 1, 1), 1);
  assert.equal(smoothStep(0, 1, 1.5), 1);

  // Descending range used in xiaofangstudio/liquid-glass-web: smoothStep(0.8, 0, ...)
  assert.equal(smoothStep(0.8, 0, 0.8), 0);
  assert.equal(smoothStep(0.8, 0, 0), 1);
  assert.ok(Math.abs(smoothStep(0.8, 0, 0.4) - 0.5) < 1e-6);
});

test("roundedRectSDF is negative inside and positive outside with symmetry", () => {
  const center = roundedRectSDF(0, 0, 0.3, 0.2, 0.6);
  const corner = roundedRectSDF(0.5, 0.5, 0.3, 0.2, 0.6);
  const symA = roundedRectSDF(0.25, -0.35, 0.3, 0.2, 0.6);
  const symB = roundedRectSDF(-0.25, 0.35, 0.3, 0.2, 0.6);

  assert.ok(center < 0, `expected center SDF < 0, got ${center}`);
  assert.ok(corner > 0, `expected corner SDF > 0, got ${corner}`);
  assert.ok(Math.abs(symA - symB) < 1e-9);
});

test("generateDisplacementMap produces flat center and strong bezel refraction (avoids 0.5/0.5 plastic trap)", () => {
  const map = generateDisplacementMap(300, 80);
  assert.equal(map.width, 300);
  assert.equal(map.height, 80);
  assert.equal(map.dpi, 1);
  assert.equal(map.data.length, 300 * 80 * 4);
  assert.ok(map.filterScale > 10, `expected strong filterScale, got ${map.filterScale}`);

  // Center pixel should have neutral displacement (~128, ~128)
  const cx = Math.floor(map.width / 2);
  const cy = Math.floor(map.height / 2);
  const cIdx = (cy * map.width + cx) * 4;
  assert.ok(Math.abs(map.data[cIdx] - 128) <= 3, `center R=${map.data[cIdx]}`);
  assert.ok(Math.abs(map.data[cIdx + 1] - 128) <= 3, `center G=${map.data[cIdx + 1]}`);
  assert.equal(map.data[cIdx + 2], 0);
  assert.equal(map.data[cIdx + 3], 255);

  // Left mid-bezel bends inward (> 135) and corner bezel bends strongly (> 200)
  const edgeIdx = (cy * map.width + 2) * 4;
  assert.ok(
    map.data[edgeIdx] > 135,
    `expected inward left-edge R deflection > 135, got ${map.data[edgeIdx]}`,
  );
  const cornerIdx = (2 * map.width + 2) * 4;
  assert.ok(
    map.data[cornerIdx] > 200 && map.data[cornerIdx + 1] > 180,
    `expected strong corner refraction, got R=${map.data[cornerIdx]} G=${map.data[cornerIdx + 1]}`,
  );
});

test("press thickening (strength = 1.3) measurably increases optical refraction", () => {
  const rest = generateDisplacementMap(220, 64, { strength: 1.0 });
  const pressed = generateDisplacementMap(220, 64, { strength: 1.3 });

  assert.notEqual(pressed.filterScale, rest.filterScale);
  assert.ok(
    pressed.filterScale > rest.filterScale,
    `expected pressed filterScale (${pressed.filterScale}) > rest (${rest.filterScale})`,
  );
});

test("large panel downsampling keeps filterScale invariant", () => {
  const res = computeCanvasResolution(860, 320, 90_000);
  assert.ok(res.dpi < 1);
  assert.ok(res.width * res.height <= 95_000);

  const fullRes = generateDisplacementMap(860, 320, { maxPixels: 1_000_000 });
  const budgeted = generateDisplacementMap(860, 320, { maxPixels: 90_000 });
  const relDiff =
    Math.abs(fullRes.filterScale - budgeted.filterScale) / fullRes.filterScale;
  assert.ok(
    relDiff < 0.03,
    `expected downsampled filterScale (${budgeted.filterScale}) within 3% of full (${fullRes.filterScale})`,
  );
});

test("buildBackdropFilterCss carries SVG url() and buildSafeBackdropFilterCss provides url-free fallback", () => {
  assert.equal(DEFAULT_LIQUID_GLASS_PARAMS.ref, 1.05);
  assert.equal(DEFAULT_LIQUID_GLASS_PARAMS.edge, 1.4);
  assert.equal(DEFAULT_LIQUID_GLASS_PARAMS.rad, 0.62);
  assert.equal(DEFAULT_LIQUID_GLASS_PARAMS.tint, 0.12);
  assert.equal(DEFAULT_LIQUID_GLASS_PARAMS.blur, 6);

  // Url-free standard fallback never drops in any Chromium build
  const safeCss = buildSafeBackdropFilterCss(DEFAULT_LIQUID_GLASS_PARAMS);
  assert.equal(safeCss, "blur(6px) contrast(1.2) brightness(1.05) saturate(1.1)");
  assert.ok(!safeCss.includes("url("));

  // Full optical filter carries per-element SVG feDisplacementMap
  const refractCss = buildBackdropFilterCss("atp-lg-1_filter", DEFAULT_LIQUID_GLASS_PARAMS);
  assert.equal(
    refractCss,
    "url(#atp-lg-1_filter) blur(6px) contrast(1.2) brightness(1.05) saturate(1.1)",
  );
  const panelCss = buildRefractionLayerFilterCss("atp-lg-2_filter", LIQUID_GLASS_ROLE_PARAMS.panel);
  assert.equal(
    panelCss,
    "url(#atp-lg-2_filter) blur(6px) contrast(1.2) brightness(1.05) saturate(1.1)",
  );
});

test("springEase starts at 0, overshoots > 1, and settles near 1", () => {
  assert.equal(springEase(0), 0);
  assert.ok(springEase(0.35) > 1.0, `expected spring overshoot at t=0.35, got ${springEase(0.35)}`);
  assert.ok(Math.abs(springEase(1) - 1) < 0.02, `expected spring near 1 at t=1, got ${springEase(1)}`);
});

test("computePressStretch produces wide-flattened squash and opposite-side origin shift", () => {
  const restPress = computePressStretch(0, 0);
  assert.equal(restPress.scaleX, 1.05);
  assert.equal(restPress.scaleY, 0.93);
  assert.equal(restPress.originX, 50);
  assert.equal(restPress.originY, 50);

  const rightPull = computePressStretch(90, 0);
  assert.ok(rightPull.originX < 50, "origin should shift left when pulled right");
  assert.ok(rightPull.translateX > 0);
  assert.ok(rightPull.scaleX > 1.05);
});

test("computeIlluminationIntensity and computeVolumetricLightScale follow reference formulas", () => {
  assert.equal(computeIlluminationIntensity(100, 100, 100, 100, 600, 1.0), 1.0);
  assert.equal(computeIlluminationIntensity(100, 100, 400, 100, 600, 1.0), 0.5);
  assert.equal(computeIlluminationIntensity(100, 100, 800, 100, 600, 1.0), 0);

  const vl = computeVolumetricLightScale(180, 44);
  assert.ok(Math.abs(vl.scaleX - (180 * 2.6) / 900) < 1e-6);
  assert.ok(Math.abs(vl.scaleY - (44 * 2.6) / 900) < 1e-6);
});

test("shouldSyncBackdropOffset always updates on initial NaN coords and rejects sub-threshold jitter", () => {
  assert.equal(shouldSyncBackdropOffset(320, 640, Number.NaN, Number.NaN), true);
  assert.equal(shouldSyncBackdropOffset(320, 640, 320, Number.NaN), true);
  assert.equal(shouldSyncBackdropOffset(320.1, 640.1, 320, 640), false);
  assert.equal(shouldSyncBackdropOffset(325, 640, 320, 640), true);
  assert.equal(shouldSyncBackdropOffset(320, 638, 320, 640), true);
});
