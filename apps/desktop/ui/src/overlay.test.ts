import test from "node:test";
import assert from "node:assert/strict";

type Listener = (ev: { payload?: Record<string, unknown> }) => void;
interface DrawCall { op: string; args: unknown[]; }

interface FakeElement {
  id: string;
  tagName: string;
  textContent: string;
  offsetWidth: number;
  offsetHeight: number;
  width: number;
  height: number;
  style: Record<string, string>;
  getContext?: (kind: string) => FakeCanvasCtx | null;
  toDataURL?: (mime?: string) => string;
}

interface FakeCanvasCtx {
  calls: DrawCall[];
  [key: string]: unknown;
}

interface OverlayHarnessOptions {
  withTauriEvent?: boolean;
  dpr?: number;
  innerWidth?: number;
  innerHeight?: number;
  offscreenCtxNull?: boolean;
}

interface OverlayHarness {
  listeners: Map<string, Listener>;
  emit(name: string, payload?: Record<string, unknown>): void;
  mainCtx: FakeCanvasCtx;
  canvasEl: FakeElement;
  toastEl: FakeElement;
  bodyChildren: FakeElement[];
  invokes: { cmd: string; args?: Record<string, unknown> }[];
  offscreenCtxs: FakeCanvasCtx[];
  pendingTimers: Map<number, { fn: () => void; delay: number }>;
  pendingRafs: Map<number, (ts: number) => void>;
  setNow(ms: number): void;
  flushRaf(ts?: number): void;
  runNextTimer(): boolean;
  triggerWindowEvent(name: string): void;
  windowListenerCount(name: string): number;
}

const CTX_OPS = [
  "save", "restore", "setTransform", "clearRect", "beginPath", "closePath",
  "moveTo", "lineTo", "arc", "roundRect", "strokeRect", "fill", "stroke",
  "setLineDash", "fillText", "drawImage",
] as const;

function createFakeCtx(): FakeCanvasCtx {
  const calls: DrawCall[] = [];
  const ctx: FakeCanvasCtx = {
    calls,
    measureText: (t: string) => ({ width: t.length * 7 }),
  };
  for (const op of CTX_OPS) {
    ctx[op] = (...args: unknown[]) => calls.push({ op, args });
  }
  return ctx;
}

let cachedOverlaySource: string | null = null;

async function loadOverlaySource(): Promise<string> {
  if (cachedOverlaySource !== null) return cachedOverlaySource;
  const fsSpec: string = "node:fs";
  const fsMod = (await import(fsSpec)) as { readFileSync(path: URL, enc: "utf8"): string };
  cachedOverlaySource = fsMod.readFileSync(new URL("../../src/overlay.js", import.meta.url), "utf8");
  return cachedOverlaySource;
}

async function mountOverlay(opts: OverlayHarnessOptions = {}): Promise<OverlayHarness> {
  const src = await loadOverlaySource();
  const vmSpec: string = "node:vm";
  const vmMod = (await import(vmSpec)) as {
    runInNewContext(code: string, sandbox: Record<string, unknown>, options?: { filename?: string }): void;
  };

  const mainCtx = createFakeCtx();
  const mkEl = (id: string, tagName: string, extra?: Partial<FakeElement>): FakeElement => ({
    id, tagName, textContent: "", offsetWidth: 160, offsetHeight: 28, width: 0, height: 0, style: {}, ...extra,
  });
  const canvasEl = mkEl("cv", "canvas", { offsetWidth: 0, offsetHeight: 0, getContext: () => mainCtx });
  const toastEl = mkEl("toast", "div", { style: { display: "none" } });
  const bodyChildren: FakeElement[] = [];
  const offscreenCtxs: FakeCanvasCtx[] = [];
  const listeners = new Map<string, Listener>();
  const invokes: { cmd: string; args?: Record<string, unknown> }[] = [];
  const pendingTimers = new Map<number, { fn: () => void; delay: number }>();
  const pendingRafs = new Map<number, (ts: number) => void>();
  let nextTimerId = 1;
  let nextRafId = 1;
  let nowMs = 1000;

  class FakeImage {
    width = 400;
    height = 300;
    onload: (() => void) | null = null;
    onerror: (() => void) | null = null;
    set src(val: string) {
      if (val.includes("BROKEN")) this.onerror?.();
      else this.onload?.();
    }
  }

  const fakeDoc = {
    body: {
      appendChild(el: FakeElement) {
        bodyChildren.push(el);
        return el;
      },
    },
    getElementById: (id: string) => (id === "cv" ? canvasEl : id === "toast" ? toastEl : null),
    createElement(tag: string): FakeElement {
      if (tag === "canvas") {
        const offCtx = opts.offscreenCtxNull ? null : createFakeCtx();
        if (offCtx) offscreenCtxs.push(offCtx);
        return mkEl("", "canvas", {
          offsetWidth: 0,
          offsetHeight: 0,
          getContext: () => offCtx,
          toDataURL: () => "data:image/png;base64,COMPOSED",
        });
      }
      return mkEl("", tag);
    },
  };

  const setTimeoutStub = (fn: () => void, delay = 0) => {
    const id = nextTimerId++;
    pendingTimers.set(id, { fn, delay });
    return id;
  };
  const clearTimeoutStub = (id: number) => {
    pendingTimers.delete(id);
  };

  const winListeners = new Map<string, Set<() => void>>();
  const fakeWin: Record<string, unknown> = {
    devicePixelRatio: opts.dpr ?? 1,
    innerWidth: opts.innerWidth ?? 1280,
    innerHeight: opts.innerHeight ?? 720,
    addEventListener: (name: string, fn: () => void) => {
      if (!winListeners.has(name)) winListeners.set(name, new Set());
      winListeners.get(name)!.add(fn);
    },
    removeEventListener: (name: string, fn: () => void) => {
      winListeners.get(name)?.delete(fn);
    },
    setTimeout: setTimeoutStub,
    clearTimeout: clearTimeoutStub,
    requestAnimationFrame: (cb: (ts: number) => void) => {
      const id = nextRafId++;
      pendingRafs.set(id, cb);
      return id;
    },
    cancelAnimationFrame: (id: number) => {
      pendingRafs.delete(id);
    },
    __TAURI__:
      opts.withTauriEvent === false
        ? undefined
        : {
            core: {
              invoke: (cmd: string, args?: Record<string, unknown>) => {
                invokes.push({ cmd, args });
                return Promise.resolve(null);
              },
            },
            event: {
              listen: (name: string, cb: Listener) => {
                listeners.set(name, cb);
                return Promise.resolve(() => {
                  listeners.delete(name);
                });
              },
            },
          },
  };

  vmMod.runInNewContext(
    src,
    {
      window: fakeWin,
      document: fakeDoc,
      Image: FakeImage,
      performance: { now: () => nowMs },
      setTimeout: setTimeoutStub,
      clearTimeout: clearTimeoutStub,
      Math, Number, String, Boolean, Array, Set, console,
    },
    { filename: "overlay.js" },
  );

  return {
    listeners,
    emit(name: string, payload?: Record<string, unknown>) {
      const fn = listeners.get(name);
      assert.ok(fn, `expected listener for ${name}`);
      fn({ payload });
    },
    mainCtx, canvasEl, toastEl, bodyChildren, invokes, offscreenCtxs, pendingTimers, pendingRafs,
    setNow(ms: number) { nowMs = ms; },
    flushRaf(ts?: number) {
      const entries = Array.from(pendingRafs.entries());
      pendingRafs.clear();
      for (const [, cb] of entries) cb(ts ?? nowMs);
    },
    runNextTimer() {
      const first = pendingTimers.entries().next();
      if (first.done) return false;
      const [id, entry] = first.value;
      pendingTimers.delete(id);
      entry.fn();
      return true;
    },
    triggerWindowEvent(name: string) {
      for (const fn of Array.from(winListeners.get(name) ?? [])) fn();
    },
    windowListenerCount(name: string) {
      return winListeners.get(name)?.size ?? 0;
    },
  };
}

test("overlay scales physical coordinates to CSS space and syncs high-DPI canvas", async () => {
  const h = await mountOverlay({ dpr: 2, innerWidth: 1000, innerHeight: 600 });
  h.emit("pen:show", { monitorRect: { x: 1920, y: 100 }, scale: 2, cursor: { x: 2020, y: 200 } });

  assert.equal(h.canvasEl.width, 2000);
  assert.equal(h.canvasEl.height, 1200);
  assert.deepEqual(h.mainCtx.calls.find((c) => c.op === "setTransform")?.args, [2, 0, 0, 2, 0, 0]);

  h.mainCtx.calls.length = 0;
  h.emit("pen:hover", { kind: "element", ok: true, rect: { x: 1960, y: 140, w: 200, h: 100 }, label: "保存" });
  h.flushRaf(1016);

  assert.deepEqual(h.mainCtx.calls.find((c) => c.op === "roundRect")?.args, [20, 20, 100, 50, 6]);
  assert.ok(h.mainCtx.calls.some((c) => c.op === "fillText" && c.args[0] === "保存"));

  // Non-positive or NaN scale falls back to dpr (2) instead of producing NaN/Infinity coords
  h.emit("pen:show", { monitorRect: { x: 0, y: 0 }, scale: 0 });
  h.mainCtx.calls.length = 0;
  h.emit("pen:hover", { kind: "element", ok: true, rect: { x: 40, y: 60, w: 100, h: 80 }, label: "兜底" });
  h.flushRaf(1032);
  assert.deepEqual(h.mainCtx.calls.find((c) => c.op === "roundRect")?.args, [20, 30, 50, 40, 6]);
});

test("classifyBlueGesture distinguishes diagonal box from loop, overshoot, and curved lasso", async () => {
  const h = await mountOverlay();
  h.emit("pen:show", { monitorRect: { x: 0, y: 0 }, scale: 1 });

  h.mainCtx.calls.length = 0;
  h.emit("pen:stroke", { color: "blue", points: [{ x: 10, y: 10 }, { x: 60, y: 50 }, { x: 120, y: 100 }] });
  h.flushRaf(1020);
  assert.ok(h.mainCtx.calls.some((c) => c.op === "fillText" && c.args[0] === "蓝线框选 / 划字"));

  // Closed loop (arcLen >= 36, chord < 24) -> lasso
  h.mainCtx.calls.length = 0;
  h.emit("pen:stroke", { color: "blue", points: [{ x: 20, y: 20 }, { x: 80, y: 20 }, { x: 80, y: 80 }, { x: 25, y: 25 }] });
  h.flushRaf(1040);
  assert.ok(h.mainCtx.calls.some((c) => c.op === "fillText" && c.args[0] === "蓝线圈选 · 元素组"));

  // Reversing overshoot (>26px) -> lasso
  h.emit("pen:clear_stroke");
  h.mainCtx.calls.length = 0;
  h.emit("pen:stroke", { color: "blue", points: [{ x: 10, y: 10 }, { x: 120, y: 10 }, { x: 70, y: 70 }] });
  h.flushRaf(1060);
  assert.ok(h.mainCtx.calls.some((c) => c.op === "fillText" && c.args[0] === "蓝线圈选 · 元素组"));

  // Red doodle stays independent of blue morph
  h.mainCtx.calls.length = 0;
  h.emit("pen:stroke", { color: "red", points: [{ x: 10, y: 10 }, { x: 90, y: 90 }] });
  h.flushRaf(1080);
  assert.ok(h.mainCtx.calls.some((c) => c.op === "fillText" && c.args[0] === "红线涂鸦截图"));
});

test("pen:scan_reveal deduplicates overlapping UI boxes while preserving photo and replacement items", async () => {
  const h = await mountOverlay();
  h.emit("pen:show", { monitorRect: { x: 0, y: 0 }, scale: 1 });
  h.emit("pen:scan_reveal", {
    items: [
      { key: "k1", rect: { x: 100, y: 100, w: 100, h: 100 }, semanticKind: "ui" },
      { key: "k2-overlap", rect: { x: 110, y: 110, w: 100, h: 100 }, semanticKind: "ui" },
      { key: "k3-far", rect: { x: 400, y: 100, w: 80, h: 40 }, semanticKind: "ui" },
    ],
  });
  h.mainCtx.calls.length = 0;
  h.flushRaf(1600);
  assert.equal(h.mainCtx.calls.filter((c) => c.op === "roundRect").length, 2);

  h.emit("pen:scan_reveal", {
    replaceKeys: ["k1"],
    items: [{ key: "k1-new", rect: { x: 102, y: 102, w: 96, h: 96 }, semanticKind: "ui_vlm_fixed" }],
  });
  h.mainCtx.calls.length = 0;
  h.flushRaf(2100);
  assert.equal(h.mainCtx.calls.filter((c) => c.op === "roundRect").length, 2);
});

test("pen:hide preserves same-session snapshot, pen:show clears it, and timers/null-octx are safe", async () => {
  const h = await mountOverlay();
  h.emit("pen:show", { monitorRect: { x: 0, y: 0 }, scale: 1 });
  h.emit("pen:status_hint", { text: "扫描中", cursor: { x: 50, y: 50 }, durationMs: 400 });
  assert.equal(h.bodyChildren.length, 1);
  assert.equal(h.bodyChildren[0].style.display, "block");
  assert.equal(h.pendingTimers.size, 1);

  // Outer timer fires -> schedules tracked 160ms fade timer; rapid re-show cancels fade timer
  assert.equal(h.runNextTimer(), true);
  assert.equal(h.bodyChildren[0].style.opacity, "0");
  assert.equal(h.pendingTimers.size, 1);
  h.emit("pen:status_hint", { text: "已完成", cursor: { x: 60, y: 60 }, phase: "done", durationMs: 400 });
  assert.equal(h.pendingTimers.size, 1);
  assert.equal(h.bodyChildren[0].style.display, "block");

  // Same-session pen:hide -> pen:compose within 3s preserves scan snapshot
  h.emit("pen:scan_reveal", { items: [{ key: "s1", rect: { x: 20, y: 30, w: 80, h: 40 }, semanticKind: "ui" }] });
  h.emit("pen:hide");
  assert.equal(h.bodyChildren[0].style.display, "none");
  assert.equal(h.pendingTimers.size, 0);
  h.setNow(1500);
  h.emit("pen:compose", { id: "cmp-same", pngBase64: "AAAA", originX: 0, originY: 0, color: "red", strokes: [{ x: 10, y: 10 }, { x: 40, y: 40 }], n: 1 });
  assert.equal(h.offscreenCtxs[0].calls.filter((c) => c.op === "roundRect").length, 1);

  // Fixed UI-06: starting a new pen:show clears lastScanSnapshotForCompose so it never leaks across sessions
  h.setNow(1800);
  h.emit("pen:show", { monitorRect: { x: 0, y: 0 }, scale: 1 });
  h.emit("pen:compose", { id: "cmp-new", pngBase64: "AAAA", originX: 0, originY: 0, color: "red", strokes: [{ x: 10, y: 10 }, { x: 40, y: 40 }], n: 1 });
  assert.equal(h.invokes.length, 2);
  assert.equal(h.invokes[1].cmd, "overlay_compose_done");
  assert.equal(h.invokes[1].args?.dataUrl, "data:image/png;base64,COMPOSED");
  assert.equal(h.offscreenCtxs[1].calls.filter((c) => c.op === "roundRect").length, 0);

  h.emit("pen:compose", { id: "cmp-empty", pngBase64: "" });
  assert.equal(h.invokes[2].args?.dataUrl, "");

  // Null offscreen 2d context resolves gracefully with empty dataUrl without throwing
  const hNull = await mountOverlay({ offscreenCtxNull: true });
  hNull.emit("pen:compose", { id: "cmp-null-ctx", pngBase64: "AAAA" });
  assert.equal(hNull.invokes.length, 1);
  assert.equal(hNull.invokes[0].args?.dataUrl, "");
});

test("bindEvents caps retries when Tauri event API is absent and beforeunload cleans up listeners", async () => {
  const h = await mountOverlay({ withTauriEvent: false });
  assert.equal(h.listeners.size, 0);
  assert.equal(h.pendingTimers.size, 1);
  let ran = 0;
  while (h.runNextTimer() && ran < 100) ran += 1;
  assert.equal(ran, 75);
  assert.equal(h.pendingTimers.size, 0);

  const hOk = await mountOverlay();
  await Promise.resolve();
  assert.ok(hOk.listeners.size >= 10);
  assert.equal(hOk.windowListenerCount("resize"), 1);
  hOk.triggerWindowEvent("beforeunload");
  assert.equal(hOk.listeners.size, 0);
  assert.equal(hOk.windowListenerCount("resize"), 0);
});

test("overlay renders all 5 CapturedGeometry shapes across pen:hover, pen:show, pen:picked, pick-captured, and pen:compose", async () => {
  const h = await mountOverlay({ dpr: 2, innerWidth: 1000, innerHeight: 600 });
  h.emit("pen:show", { monitorRect: { x: 100, y: 50 }, scale: 2 });

  // 1. rect via pen:hover
  h.mainCtx.calls.length = 0;
  h.emit("pen:hover", {
    kind: "element",
    ok: true,
    geometry: { shape: "rect", rect: { x: 140, y: 90, w: 200, h: 100 } },
    label: "",
  });
  h.flushRaf(1010);
  assert.deepEqual(
    h.mainCtx.calls.find((c) => c.op === "roundRect")?.args,
    [20, 20, 100, 50, 6],
  );

  // 2. rotated_rect via pen:show (cx=300, cy=250 -> css (100, 100), w=80 -> 40, h=40 -> 20, angle=90 deg)
  h.mainCtx.calls.length = 0;
  h.emit("pen:show", {
    monitorRect: { x: 100, y: 50 },
    scale: 2,
    geometry: { shape: "rotated_rect", cx: 300, cy: 250, w: 80, h: 40, angle_deg: 90 },
    label: "",
  });
  assert.equal(h.mainCtx.calls.filter((c) => c.op === "roundRect" || c.op === "strokeRect").length, 0);
  const rotMoves = h.mainCtx.calls.filter((c) => c.op === "moveTo" || c.op === "lineTo");
  assert.equal(rotMoves.length, 4);
  // At 90 deg, local (-20, -10) maps to (+10, -20) -> (110, 80)
  assert.ok(Math.abs((rotMoves[0].args[0] as number) - 110) < 0.01);
  assert.ok(Math.abs((rotMoves[0].args[1] as number) - 80) < 0.01);
  assert.ok(h.mainCtx.calls.some((c) => c.op === "closePath"));

  // 3. polyline (open vs closed) via pen:hover
  h.mainCtx.calls.length = 0;
  h.emit("pen:hover", {
    kind: "element",
    ok: true,
    geometry: {
      shape: "polyline",
      points: [[120, 70], [220, 70], [260, 150]],
      closed: false,
    },
    label: "",
  });
  h.flushRaf(1020);
  assert.equal(h.mainCtx.calls.filter((c) => c.op === "roundRect" || c.op === "strokeRect").length, 0);
  assert.equal(h.mainCtx.calls.filter((c) => c.op === "closePath").length, 0);
  assert.deepEqual(h.mainCtx.calls.find((c) => c.op === "moveTo")?.args, [10, 10]);
  assert.equal(h.mainCtx.calls.filter((c) => c.op === "lineTo").length, 2);

  h.mainCtx.calls.length = 0;
  h.emit("pen:hover", {
    kind: "element",
    ok: true,
    geometry: {
      shape: "polyline",
      points: [[120, 70], [220, 70], [260, 150]],
      closed: true,
    },
    label: "",
  });
  h.flushRaf(1030);
  assert.equal(h.mainCtx.calls.filter((c) => c.op === "roundRect" || c.op === "strokeRect").length, 0);
  assert.equal(h.mainCtx.calls.filter((c) => c.op === "closePath").length, 1);
  assert.equal(h.mainCtx.calls.filter((c) => c.op === "fill").length, 1);

  // 4. edge_chain_3d via pen:picked: multi-layer electric-blue glow, ZERO 2D box even if rect is present
  h.emit("pen:show", { monitorRect: { x: 0, y: 0 }, scale: 1 });
  h.mainCtx.calls.length = 0;
  h.emit("pen:picked", {
    id: "sw-edge-1",
    n: 1,
    rect: { x: 10, y: 10, w: 32, h: 32 },
    geometry: {
      shape: "edge_chain_3d",
      chains: [[[20, 30], [70, 50], [130, 110]]],
      anchor: [70, 50],
    },
  });
  assert.equal(
    h.mainCtx.calls.filter((c) => c.op === "roundRect" || c.op === "strokeRect").length,
    0,
    "edge_chain_3d must never draw any 2D bounding box",
  );
  // Outer halo + inner glow + crisp core filament => 3 strokes
  assert.equal(h.mainCtx.calls.filter((c) => c.op === "stroke").length, 3);
  assert.ok(h.mainCtx.calls.some((c) => c.op === "moveTo" && c.args[0] === 20 && c.args[1] === 30));

  // 4b. edge_chain_3d with empty chains (SolidWorks point-anchor fallback): tiny glowing dot, ZERO 32x32 box
  h.emit("pen:show", { monitorRect: { x: 0, y: 0 }, scale: 1 });
  h.mainCtx.calls.length = 0;
  h.emit("pen:picked", {
    n: 2,
    mode: "sw_anchor",
    geometry: { shape: "edge_chain_3d", chains: [], anchor: [200, 150] },
  });
  assert.equal(
    h.mainCtx.calls.filter((c) => c.op === "roundRect" || c.op === "strokeRect").length,
    0,
    "empty edge_chain_3d anchor must never draw a 2D box",
  );
  // Anchor outer halo arc + inner dot arc + number badge arc
  assert.ok(h.mainCtx.calls.filter((c) => c.op === "arc").length >= 3);

  // 5. multi_node via pen:picked: draws each node contour + checkmark, NO outer union box
  h.emit("pen:show", { monitorRect: { x: 0, y: 0 }, scale: 1 });
  h.mainCtx.calls.length = 0;
  h.emit("pen:picked", {
    id: "canvas-nodes-1",
    n: 3,
    geometry: {
      shape: "multi_node",
      nodes: [
        { x: 20, y: 20, w: 80, h: 40 },
        { x: 140, y: 20, w: 90, h: 40 },
        { x: 260, y: 90, w: 70, h: 50 },
      ],
    },
  });
  assert.equal(
    h.mainCtx.calls.filter((c) => c.op === "roundRect").length,
    3,
    "multi_node must draw exactly one roundRect per node and no outer union box",
  );
  // 3 checkmark badges + 1 number badge => 4 arc calls, and 3 checkmark moveTo calls
  assert.equal(h.mainCtx.calls.filter((c) => c.op === "arc").length, 4);
  assert.equal(h.mainCtx.calls.filter((c) => c.op === "moveTo").length, 3);

  // 6. Fallback to rect when geometry is absent on pen:picked
  h.emit("pen:show", { monitorRect: { x: 0, y: 0 }, scale: 1 });
  h.mainCtx.calls.length = 0;
  h.emit("pen:picked", {
    id: "fallback-rect-1",
    n: 4,
    rect: { x: 40, y: 50, w: 120, h: 60 },
  });
  assert.deepEqual(
    h.mainCtx.calls.find((c) => c.op === "roundRect")?.args,
    [40, 50, 120, 60, 6],
  );

  // 7. pen:compose also honors CapturedGeometry (edge_chain_3d draws chains, zero strokeRect)
  h.emit("pen:compose", {
    id: "cmp-edge",
    pngBase64: "AAAA",
    originX: 10,
    originY: 20,
    color: "blue",
    geometry: {
      shape: "edge_chain_3d",
      chains: [[[30, 40], [90, 80]]],
      anchor: [60, 60],
    },
    n: 1,
  });
  const offCtx = h.offscreenCtxs[h.offscreenCtxs.length - 1];
  assert.equal(offCtx.calls.filter((c) => c.op === "strokeRect" || c.op === "roundRect").length, 0);
  assert.ok(offCtx.calls.some((c) => c.op === "moveTo" && c.args[0] === 20 && c.args[1] === 20));
  assert.equal(offCtx.calls.filter((c) => c.op === "stroke").length, 3);
});

test("overlay strictly obeys backend gestureMode without lockedLasso latch and falls back when absent", async () => {
  const src = await loadOverlaySource();
  assert.equal(
    src.includes("lockedLasso"),
    false,
    "overlay.js must remove the local one-way lockedLasso state machine",
  );

  const h = await mountOverlay();
  h.emit("pen:show", { monitorRect: { x: 0, y: 0 }, scale: 1 });

  // Curved loop points that local classifier would call 'lasso', but backend mandates gestureMode='box'
  const loopPts = [
    { x: 20, y: 20 },
    { x: 100, y: 20 },
    { x: 100, y: 100 },
    { x: 25, y: 25 },
  ];
  h.mainCtx.calls.length = 0;
  h.emit("pen:stroke", { color: "blue", mode: "blue_select", gestureMode: "box", points: loopPts });
  h.flushRaf(1020);
  assert.ok(h.mainCtx.calls.some((c) => c.op === "fillText" && c.args[0] === "蓝线框选 / 划字"));
  assert.equal(h.mainCtx.calls.some((c) => c.op === "fillText" && c.args[0] === "蓝线圈选 · 元素组"), false);

  // Straight diagonal points that local classifier would call 'box', but backend mandates gestureMode='lasso'
  const diagPts = [
    { x: 10, y: 10 },
    { x: 70, y: 60 },
    { x: 140, y: 120 },
  ];
  h.mainCtx.calls.length = 0;
  h.emit("pen:stroke", { color: "blue", mode: "blue_select", gestureMode: "lasso", points: diagPts });
  h.flushRaf(1040);
  assert.ok(h.mainCtx.calls.some((c) => c.op === "fillText" && c.args[0] === "蓝线圈选 · 元素组"));

  // Subsequent pen:drag with gestureMode='box' on the same continuous stroke MUST switch back to box (no lockedLasso!)
  h.mainCtx.calls.length = 0;
  h.emit("pen:drag", {
    color: "blue",
    mode: "blue_select",
    gestureMode: "box",
    points: [...diagPts, { x: 180, y: 150 }],
  });
  h.flushRaf(1060);
  assert.ok(h.mainCtx.calls.some((c) => c.op === "fillText" && c.args[0] === "蓝线框选 / 划字"));
  assert.equal(h.mainCtx.calls.some((c) => c.op === "fillText" && c.args[0] === "蓝线圈选 · 元素组"), false);

  // When gestureMode is omitted on pen:drag, falls back to local classifyBlueGesture
  h.emit("pen:clear_stroke");
  h.mainCtx.calls.length = 0;
  h.emit("pen:drag", { color: "blue", points: loopPts });
  h.flushRaf(1080);
  assert.ok(h.mainCtx.calls.some((c) => c.op === "fillText" && c.args[0] === "蓝线圈选 · 元素组"));
});

test("overlay removes corresponding highlight on pen:sync_picked and handles race-safe clear", async () => {
  const h = await mountOverlay();
  h.emit("pen:show", { monitorRect: { x: 0, y: 0 }, scale: 1 });

  h.emit("pen:picked", {
    id: "atp-pick-1-1",
    n: 1,
    ownerHwnd: 1001,
    rect: { x: 20, y: 20, w: 80, h: 40 },
  });
  h.mainCtx.calls.length = 0;
  h.emit("pen:picked", {
    id: "atp-pick-2-2",
    n: 2,
    ownerHwnd: 1001,
    rect: { x: 140, y: 20, w: 80, h: 40 },
  });

  const drawnBadges = () =>
    h.mainCtx.calls.filter((c) => c.op === "fillText").map((c) => String(c.args[0]));

  assert.deepEqual(drawnBadges(), ["1", "2"]);

  // Deleting capsule #1 removes highlight #1 AND immediately renumbers surviving #2 -> "1",
  // while keeping any in-flight pick (#3 not yet in activeIds) alive as "2".
  h.mainCtx.calls.length = 0;
  h.emit("pen:picked", {
    id: "atp-pick-3-3",
    n: 3,
    ownerHwnd: 1001,
    rect: { x: 260, y: 20, w: 80, h: 40 },
  });
  h.mainCtx.calls.length = 0;
  h.emit("pen:sync_picked", {
    clearAll: false,
    removedId: "atp-pick-1-1",
    activeIds: ["atp-pick-2-2"],
  });
  assert.deepEqual(drawnBadges(), ["1", "2"]);

  // Late arrival of already-removed id must stay suppressed
  h.mainCtx.calls.length = 0;
  h.emit("pen:picked", {
    id: "atp-pick-1-1",
    n: 1,
    ownerHwnd: 1001,
    rect: { x: 20, y: 20, w: 80, h: 40 },
  });
  assert.deepEqual(drawnBadges(), ["1", "2"]);

  // ClearAll wipes every badge
  h.mainCtx.calls.length = 0;
  h.emit("pen:sync_picked", { clearAll: true, activeIds: [] });
  assert.deepEqual(drawnBadges(), []);
});

test("overlay hides previous app highlights when switching active external window and preserves own-app picks", async () => {
  const h = await mountOverlay();
  h.emit("pen:show", { monitorRect: { x: 0, y: 0 }, scale: 1, activeOwnerHwnd: 1001 });

  h.emit("pen:picked", {
    id: "sw-1",
    n: 1,
    ownerHwnd: 1001,
    ownerIsOwnApp: false,
    rect: { x: 30, y: 30, w: 90, h: 50 },
  });
  h.mainCtx.calls.length = 0;
  h.emit("pen:picked", {
    id: "atp-self",
    n: 9,
    ownerHwnd: 9999,
    ownerIsOwnApp: true,
    rect: { x: 30, y: 110, w: 90, h: 30 },
  });

  const drawnBadges = () =>
    h.mainCtx.calls.filter((c) => c.op === "fillText").map((c) => String(c.args[0]));
  assert.deepEqual(drawnBadges(), ["1", "9"]);

  // Switching active window to another external app (2002) hides SolidWorks #1 immediately
  h.mainCtx.calls.length = 0;
  h.emit("pen:active_window", { ownerHwnd: 2002, ownerPid: 888 });
  assert.deepEqual(drawnBadges(), ["9"]);

  // Picking inside app 2002 renders #2 + own-app #9
  h.mainCtx.calls.length = 0;
  h.emit("pen:picked", {
    id: "ide-2",
    n: 2,
    ownerHwnd: 2002,
    ownerIsOwnApp: false,
    rect: { x: 220, y: 30, w: 90, h: 50 },
  });
  assert.deepEqual(drawnBadges(), ["9", "2"]);

  // Returning to SolidWorks (1001) restores #1 and hides #2
  h.mainCtx.calls.length = 0;
  h.emit("pen:active_window", { ownerHwnd: 1001, ownerPid: 777 });
  assert.deepEqual(drawnBadges(), ["1", "9"]);
});

test("overlay hides and restores marks on same window via pen:picked_visibility (tab switch / scroll / occlusion)", async () => {
  const h = await mountOverlay();
  h.emit("pen:show", { monitorRect: { x: 0, y: 0 }, scale: 1, activeOwnerHwnd: 3003 });

  h.emit("pen:picked", {
    id: "tab1-blue",
    n: 1,
    ownerHwnd: 3003,
    rect: { x: 40, y: 40, w: 120, h: 48 },
  });
  h.mainCtx.calls.length = 0;
  h.emit("pen:picked", {
    id: "tab1-red",
    n: 2,
    ownerHwnd: 3003,
    color: "red",
    mode: "red_doodle",
    strokes: [
      { x: 200, y: 120 },
      { x: 280, y: 160 },
    ],
    rect: { x: 200, y: 120, w: 80, h: 40 },
  });

  const drawnBadges = () =>
    h.mainCtx.calls.filter((c) => c.op === "fillText").map((c) => String(c.args[0]));

  assert.deepEqual(drawnBadges(), ["1", "2"]);

  // Middle-click switched to Tab 2 inside the SAME browser HWND (3003):
  // backend marks both Tab 1 blue box & red stroke hidden while capsules remain intact.
  h.mainCtx.calls.length = 0;
  h.emit("pen:picked_visibility", { hiddenIds: ["tab1-blue", "tab1-red"] });
  assert.deepEqual(drawnBadges(), []);

  // Picking a new element #3 on Tab 2 shows only #3
  h.mainCtx.calls.length = 0;
  h.emit("pen:picked", {
    id: "tab2-blue",
    n: 3,
    ownerHwnd: 3003,
    rect: { x: 80, y: 180, w: 100, h: 40 },
  });
  assert.deepEqual(drawnBadges(), ["3"]);

  // Switching back to Tab 1 restores #1/#2 and hides #3
  h.mainCtx.calls.length = 0;
  h.emit("pen:picked_visibility", { hiddenIds: ["tab2-blue"] });
  assert.deepEqual(drawnBadges(), ["1", "2"]);
});

test("pen:frozen_frame draws frozen backdrop image and pen:hide clears it", async () => {
  const h = await mountOverlay({ dpr: 1, innerWidth: 1280, innerHeight: 720 });
  h.emit("pen:show", {
    monitorRect: { x: 0, y: 0, w: 1280, h: 720 },
    scale: 1,
    cursor: { x: 200, y: 200 },
  });
  h.mainCtx.calls.length = 0;

  h.emit("pen:frozen_frame", {
    dataUrl: "data:image/jpeg;base64,FROZEN",
    originX: 0,
    originY: 0,
    w: 1280,
    h: 720,
    reason: "transient_popup",
  });

  const drawImgCalls = h.mainCtx.calls.filter((c) => c.op === "drawImage");
  assert.equal(drawImgCalls.length, 1, "frozen frame must draw onto overlay canvas");
  assert.ok(
    h.mainCtx.calls.some((c) => c.op === "fillText" && String(c.args[0]).includes("已冻结")),
    "frozen frame indicator pill must render",
  );

  // Hiding clears frozenBackdrop
  h.emit("pen:hide", {});
  h.emit("pen:show", {
    monitorRect: { x: 0, y: 0, w: 1280, h: 720 },
    scale: 1,
    cursor: { x: 200, y: 200 },
  });
  h.mainCtx.calls.length = 0;
  h.emit("pen:hover", { ok: false, kind: "none" });
  assert.equal(
    h.mainCtx.calls.filter((c) => c.op === "drawImage").length,
    0,
    "frozen backdrop must be cleared across pen:hide",
  );
});
