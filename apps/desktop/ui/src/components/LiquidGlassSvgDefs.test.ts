import test from "node:test";
import assert from "node:assert/strict";
import * as React from "react";
import { renderToStaticMarkup } from "react-dom/server";

function withMinimalDomEnv<T>(fn: () => Promise<T> | T): Promise<T> {
  const g = globalThis as Record<string, unknown>;
  const hadWindow = "window" in g;
  const hadDocument = "document" in g;
  const hadReact = "React" in g;
  const prevWindow = g.window;
  const prevDocument = g.document;
  const prevReact = g.React;

  g.window = {
    matchMedia: () => ({ matches: false }),
    addEventListener: () => {},
    removeEventListener: () => {},
    requestAnimationFrame: () => 0,
    cancelAnimationFrame: () => {},
  };
  g.document = {
    documentElement: {
      getAttribute: () => null,
      setAttribute: () => {},
      removeAttribute: () => {},
    },
    body: {},
    querySelectorAll: () => [],
  };
  g.React = React;

  return Promise.resolve()
    .then(fn)
    .finally(() => {
      if (hadWindow) g.window = prevWindow;
      else delete g.window;
      if (hadDocument) g.document = prevDocument;
      else delete g.document;
      if (hadReact) g.React = prevReact;
      else delete g.React;
    });
}

test("LiquidGlassSvgDefs exports a React component and renders hidden SVG defs host", async () => {
  await withMinimalDomEnv(async () => {
    const { LiquidGlassSvgDefs } = await import("./LiquidGlassSvgDefs");
    assert.equal(typeof LiquidGlassSvgDefs, "function");

    const html = renderToStaticMarkup(React.createElement(LiquidGlassSvgDefs));
    assert.match(html, /^<svg\b/, "renders root <svg> element");
    assert.match(html, /data-testid="liquid-glass-svg-host"/, "carries liquid-glass-svg-host testid");
    assert.match(html, /aria-hidden="true"/, "marks SVG host aria-hidden");
    assert.match(html, /focusable="false"/, "marks SVG host non-focusable");
    assert.match(html, /width="0"/, "sets zero width");
    assert.match(html, /height="0"/, "sets zero height");
    assert.match(html, /pointer-events:none/, "disables pointer events on host");
    assert.match(html, /<defs><\/defs>/, "mounts empty <defs> container");
  });
});

test("LiquidGlassSvgDefs renders identically without window/document globals (SSR-safe)", async () => {
  const g = globalThis as Record<string, unknown>;
  const hadWindow = "window" in g;
  const hadDocument = "document" in g;
  const hadReact = "React" in g;
  const prevWindow = g.window;
  const prevDocument = g.document;
  const prevReact = g.React;

  delete g.window;
  delete g.document;
  g.React = React;

  try {
    const { LiquidGlassSvgDefs } = await import("./LiquidGlassSvgDefs");
    const html = renderToStaticMarkup(React.createElement(LiquidGlassSvgDefs));
    assert.match(html, /data-testid="liquid-glass-svg-host"/);
    assert.match(html, /<defs><\/defs>/);
  } finally {
    if (hadWindow) g.window = prevWindow;
    else delete g.window;
    if (hadDocument) g.document = prevDocument;
    else delete g.document;
    if (hadReact) g.React = prevReact;
    else delete g.React;
  }
});

test("UI-01: PositionPumpController stops rAF after idle frames and wakes immediately on motion", async () => {
  const { PositionPumpController } = await import("./LiquidGlassSvgDefs");
  const pump = new PositionPumpController(2);
  assert.equal(pump.shouldContinueAfterTick(true, false), true);
  assert.equal(pump.getIdleFrames(), 0);
  assert.equal(pump.shouldContinueAfterTick(false, false), true);
  assert.equal(pump.getIdleFrames(), 1);
  assert.equal(pump.shouldContinueAfterTick(false, false), false);
  assert.equal(pump.getIdleFrames(), 2);
  assert.equal(pump.shouldContinueAfterTick(false, true), true);
  assert.equal(pump.getIdleFrames(), 0);
  assert.equal(pump.shouldContinueAfterTick(false, false), true);
  assert.equal(pump.shouldContinueAfterTick(false, false), false);
  pump.wake();
  assert.equal(pump.getIdleFrames(), 0);
  assert.equal(pump.shouldContinueAfterTick(false, false), true);
});

test("UI-01: DelegatedPointerTracker routes singleton active binding and releases safely on detach", async () => {
  const { DelegatedPointerTracker } = await import("./LiquidGlassSvgDefs");
  const tracker = new DelegatedPointerTracker<{ id: string }>();
  const a = { id: "pill-a" };
  const b = { id: "pill-b" };
  assert.equal(tracker.current(), null);
  tracker.activate(a);
  assert.equal(tracker.current(), a);
  assert.equal(tracker.release(b), null);
  assert.equal(tracker.current(), a);
  assert.equal(tracker.release(a), a);
  assert.equal(tracker.current(), null);
  tracker.activate(b);
  assert.equal(tracker.release(), b);
  assert.equal(tracker.current(), null);
});

test("UI-05/08b: DisplacementMapCache deduplicates press/idle keys with LRU eviction and clears on unmount", async () => {
  const { DisplacementMapCache, makeDisplacementCacheKey } = await import("./LiquidGlassSvgDefs");
  const kIdle = makeDisplacementCacheKey("pill", 120, 36, 1.0);
  const kPress = makeDisplacementCacheKey("pill", 120, 36, 1.3);
  assert.equal(kIdle, "pill:120x36:1.00");
  assert.equal(kPress, "pill:120x36:1.30");
  assert.notEqual(kIdle, kPress);
  const cache = new DisplacementMapCache(4);
  cache.set("k1", { dataUrl: "data:image/png;base64,1", filterScale: "1.000" });
  cache.set("k2", { dataUrl: "data:image/png;base64,2", filterScale: "2.000" });
  cache.set("k3", { dataUrl: "data:image/png;base64,3", filterScale: "3.000" });
  cache.set("k4", { dataUrl: "data:image/png;base64,4", filterScale: "4.000" });
  assert.equal(cache.get("k1")?.filterScale, "1.000");
  cache.set("k5", { dataUrl: "data:image/png;base64,5", filterScale: "5.000" });
  assert.equal(cache.size, 4);
  assert.equal(cache.get("k2"), undefined, "LRU evicts least recently used entry");
  assert.equal(cache.get("k1")?.dataUrl, "data:image/png;base64,1", "recently touched entry retained");
  cache.clear();
  assert.equal(cache.size, 0, "clear releases all cached entries on unmount");
});
