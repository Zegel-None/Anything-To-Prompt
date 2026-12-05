import test from "node:test";
import assert from "node:assert/strict";
import * as React from "react";
import { renderToStaticMarkup } from "react-dom/server";

interface StubWindowEnv {
  storage: Map<string, string>;
  restore: () => void;
}

function installMinimalBrowserEnv(opts?: {
  prefsRaw?: string | null;
  tauriRuntime?: boolean;
  prefersDark?: boolean;
}): StubWindowEnv {
  const g = globalThis as Record<string, unknown>;
  const hadWindow = "window" in g;
  const hadDocument = "document" in g;
  const hadReact = "React" in g;
  const prevWindow = g.window;
  const prevDocument = g.document;
  const prevReact = g.React;

  const storage = new Map<string, string>();
  if (typeof opts?.prefsRaw === "string") {
    storage.set("atp.desktop.bar.prefs.v1", opts.prefsRaw);
  }

  const fakeWindow: Record<string, unknown> = {
    innerWidth: 1920,
    innerHeight: 1080,
    devicePixelRatio: 1,
    location: { search: "?mode=desktop" },
    localStorage: {
      getItem: (k: string) => storage.get(k) ?? null,
      setItem: (k: string, v: string) => {
        storage.set(k, String(v));
      },
      removeItem: (k: string) => {
        storage.delete(k);
      },
    },
    matchMedia: (query: string) => ({
      matches: Boolean(opts?.prefersDark) && query.includes("dark"),
      media: query,
      addEventListener: () => {},
      removeEventListener: () => {},
    }),
    addEventListener: () => {},
    removeEventListener: () => {},
    setTimeout: globalThis.setTimeout.bind(globalThis),
    clearTimeout: globalThis.clearTimeout.bind(globalThis),
    requestAnimationFrame: () => 0,
    cancelAnimationFrame: () => {},
  };

  if (opts?.tauriRuntime) {
    fakeWindow.__TAURI__ = {
      core: {
        invoke: async () => null,
      },
    };
  }

  const fakeDoc = {
    documentElement: {
      dataset: {} as Record<string, string>,
      style: {
        setProperty: () => {},
        removeProperty: () => {},
      },
      setAttribute: () => {},
      removeAttribute: () => {},
      getAttribute: () => null,
    },
    body: {},
    querySelector: () => null,
    querySelectorAll: () => [],
  };

  g.window = fakeWindow;
  g.document = fakeDoc;
  g.React = React;

  return {
    storage,
    restore: () => {
      if (hadWindow) g.window = prevWindow;
      else delete g.window;
      if (hadDocument) g.document = prevDocument;
      else delete g.document;
      if (hadReact) g.React = prevReact;
      else delete g.React;
    },
  };
}

test("DesktopBarApp exports a React component and renders preview mode defaults cleanly", async () => {
  const env = installMinimalBrowserEnv({ tauriRuntime: false, prefersDark: false });
  try {
    const { DesktopBarApp } = await import("./DesktopBarApp");
    assert.equal(typeof DesktopBarApp, "function");

    const html = renderToStaticMarkup(React.createElement(DesktopBarApp));
    assert.ok(html.length > 500, "rendered markup should be non-trivial");
    assert.match(html, /data-atp-hit=/, "should render desktop hit-test markers");
    assert.match(html, /<textarea\b/, "should render prompt composer textarea");
    // Preview mode boots with PICK_POOL_12.slice(0, 2) refined true-name capsules visible
    assert.match(html, /data-testid="pick-capsule-1"/, "preview mode renders initial capsule 1");
    assert.match(html, /data-testid="pick-capsule-2"/, "preview mode renders initial capsule 2");
    assert.match(html, /①/, "preview mode renders circled badge ①");
    assert.match(html, /重建按钮/, "preview mode renders capsule 1 true name");
    assert.match(html, /②/, "preview mode renders circled badge ②");
    assert.match(html, /502堆栈/, "preview mode renders capsule 2 true name");
    assert.doesNotMatch(html, /(?:按钮|日志|表格|文字|区域)\s*#\d+/, "preview pills omit legacy category #N format");
  } finally {
    env.restore();
  }
});

test("DesktopBarApp respects persisted localStorage prefs (vertical orientation, scheme, harness) and clamps invalid values", async () => {
  const saved = JSON.stringify({
    scheme: "terminal",
    themePreference: "dark",
    orientation: "vertical",
    edge: "bottom", // invalid for vertical; enforceEdgeRule normalizes to a side edge
    horizontalWidth: 9999,
    verticalWidth: 100,
    verticalHeight: 1200,
    harness: "claude",
    pinned: true,
  });
  const env = installMinimalBrowserEnv({ prefsRaw: saved, tauriRuntime: false });
  try {
    const { DesktopBarApp } = await import("./DesktopBarApp");
    const html = renderToStaticMarkup(React.createElement(DesktopBarApp));
    assert.ok(html.length > 500, "vertical terminal markup should render");
    assert.match(html, /#4AF626/i, "terminal dark phosphor accent should be applied");
    assert.match(html, /Claude Code/, "persisted claude harness should be active");
    assert.match(html, /aria-pressed="true"/, "persisted pinned state should be applied");
    assert.match(html, /300px/, "verticalWidth=100 should clamp to minimum 300px");
  } finally {
    env.restore();
  }
});

test("DesktopBarApp falls back to DEFAULT_PREFS safely when localStorage JSON is malformed", async () => {
  const env = installMinimalBrowserEnv({ prefsRaw: "{not-valid-json", tauriRuntime: false });
  try {
    const { DesktopBarApp } = await import("./DesktopBarApp");
    const html = renderToStaticMarkup(React.createElement(DesktopBarApp));
    assert.ok(html.length > 500, "fallback render should succeed");
    assert.match(html, /<textarea\b/, "composer should still render after corrupt prefs");
  } finally {
    env.restore();
  }
});

test("DesktopBarApp in Tauri runtime mode initializes without preview picks or demo messages", async () => {
  const env = installMinimalBrowserEnv({ tauriRuntime: true, prefersDark: true });
  try {
    const { DesktopBarApp } = await import("./DesktopBarApp");
    const html = renderToStaticMarkup(React.createElement(DesktopBarApp));
    assert.ok(html.length > 500, "tauri mode markup should render");
    assert.match(html, /data-atp-hit=/, "tauri mode renders hit-test regions");
    assert.doesNotMatch(
      html,
      /BOM明细表/,
      "tauri mode must not render preview PICK_POOL_12 demo attachments",
    );
  } finally {
    env.restore();
  }
});

test("UI-02: resolveInitialPickSeq starts at 0 in Tauri mode so first pick is #1, and at 2 in preview mode", async () => {
  const { resolveInitialPickSeq } = await import("./DesktopBarApp");
  assert.equal(resolveInitialPickSeq(true), 0);
  assert.equal(resolveInitialPickSeq(true) + 1, 1, "first Tauri pick increments to #1");
  assert.equal(resolveInitialPickSeq(false), 2, "preview mode starts after 2 initial presets");
});

test("UI-03: planCodexStateChange guards non-codex harness and refreshes catalog even on __new__", async () => {
  const { planCodexStateChange } = await import("./DesktopBarApp");

  // Non-codex harness must be ignored completely (no status pollution, no refresh)
  const ignored = planCodexStateChange("antigravity", "sess-1", "writer-locks");
  assert.deepEqual(ignored, {
    ignore: true,
    statusText: null,
    refreshCatalog: false,
    refreshSession: false,
  });

  // Codex on __new__ with reason="catalog" must still refresh catalog while skipping session state
  const catalogOnNew = planCodexStateChange("codex", "__new__", "catalog");
  assert.deepEqual(catalogOnNew, {
    ignore: false,
    statusText: null,
    refreshCatalog: true,
    refreshSession: false,
  });

  // Codex on active session with reason="writer-locks" updates status and refreshes session
  const writerLock = planCodexStateChange("codex", "codex-42", "writer-locks");
  assert.equal(writerLock.ignore, false);
  assert.ok(writerLock.statusText && writerLock.statusText.includes("Codex"));
  assert.equal(writerLock.refreshCatalog, false);
  assert.equal(writerLock.refreshSession, true);
});

test("UI-04: shouldScheduleHitSyncFromMutations ignores liquid glass style churn and triggers on real hit-rect changes", async () => {
  const { shouldScheduleHitSyncFromMutations } = await import("./DesktopBarApp");

  const makeNode = (opts: {
    classes?: string[];
    isHit?: boolean;
    insideDecorative?: boolean;
    insideHit?: boolean;
    containsHit?: boolean;
  }) => ({
    nodeType: 1,
    classList: { contains: (cls: string) => (opts.classes ?? []).includes(cls) },
    hasAttribute: (name: string) => name === "data-atp-hit" && Boolean(opts.isHit),
    closest: (sel: string) => {
      if (sel.includes("liquid-refract")) return opts.insideDecorative ? {} : null;
      if (sel === "[data-atp-hit]") return opts.insideHit ? {} : null;
      return null;
    },
    querySelector: (sel: string) => (sel === "[data-atp-hit]" && opts.containsHit ? {} : null),
  });

  const liquidGlow = makeNode({ classes: ["liquid-lit-glow"], insideHit: true });
  const liquidCanvas = makeNode({ classes: ["liquid-refract-canvas"], insideDecorative: true });
  const hitWindow = makeNode({ isHit: true, containsHit: true });
  const outerShell = makeNode({ containsHit: true });
  const plainLeaf = makeNode({ insideHit: true });

  // High-frequency Liquid Glass attribute & childList mutations must be ignored
  assert.equal(
    shouldScheduleHitSyncFromMutations([
      { type: "attributes", attributeName: "style", target: liquidGlow },
      { type: "attributes", attributeName: "style", target: liquidCanvas },
      { type: "childList", target: hitWindow, addedNodes: [liquidGlow], removedNodes: [] },
    ]),
    false,
  );

  // Inner leaf class/style churn without hit-rect ownership is ignored
  assert.equal(
    shouldScheduleHitSyncFromMutations([
      { type: "attributes", attributeName: "class", target: plainLeaf },
    ]),
    false,
  );

  // Real hit-rect changes trigger sync
  assert.equal(
    shouldScheduleHitSyncFromMutations([
      { type: "attributes", attributeName: "style", target: outerShell },
    ]),
    true,
  );
  assert.equal(
    shouldScheduleHitSyncFromMutations([
      { type: "attributes", attributeName: "data-atp-hit", target: plainLeaf },
    ]),
    true,
  );
  assert.equal(
    shouldScheduleHitSyncFromMutations([
      { type: "childList", target: hitWindow, addedNodes: [plainLeaf], removedNodes: [] },
    ]),
    true,
  );
});

test("UI-09: shouldReportSessionDiagnostic deduplicates identical steady-state payloads", async () => {
  const { shouldReportSessionDiagnostic } = await import("./DesktopBarApp");
  assert.equal(shouldReportSessionDiagnostic(null, "sig-1"), true);
  assert.equal(shouldReportSessionDiagnostic("sig-1", "sig-1"), false);
  assert.equal(shouldReportSessionDiagnostic("sig-1", "sig-2"), true);
});

test("UI-11: buildInitialCatalog clones HARNESS_MATRIX for preview mode so edits reflect without mutating global constant", async () => {
  const { buildInitialCatalog } = await import("./DesktopBarApp");
  const { HARNESS_MATRIX } = await import("./commandMatrix");

  const previewCatalog = buildInitialCatalog(false);
  assert.ok(previewCatalog.antigravity, "preview catalog has antigravity");
  assert.notEqual(previewCatalog.antigravity, HARNESS_MATRIX.antigravity, "cloned def object");
  assert.equal(
    previewCatalog.antigravity.workspaces.length,
    HARNESS_MATRIX.antigravity.workspaces.length,
  );

  // Mutating preview catalog copy must not mutate global HARNESS_MATRIX
  previewCatalog.antigravity.workspaces[0].sessions.pop();
  assert.notEqual(
    previewCatalog.antigravity.workspaces[0].sessions.length,
    HARNESS_MATRIX.antigravity.workspaces[0].sessions.length,
  );

  // Tauri mode still starts with empty live catalogs
  const tauriCatalog = buildInitialCatalog(true);
  assert.equal(tauriCatalog.antigravity?.workspaces.length, 0);
});

test("M2: buildPickAttachmentFromCapturedPayload forwards displayName, subtitle, cuaReady, and geometry", async () => {
  const { buildPickAttachmentFromCapturedPayload } = await import("./DesktopBarApp");

  const rich = buildPickAttachmentFromCapturedPayload(
    {
      id: "pick-rich-1",
      title: "表格：Sheet1!E3:E8",
      displayName: "Sheet1!E3:E8",
      subtitle: "Excel · 6 单元格",
      cuaReady: true,
      geometry: {
        shape: "rotated_rect",
        cx: 120,
        cy: 80,
        w: 200,
        h: 48,
        angle_deg: 12,
      },
      summary: "Sheet1!E3:E8 汇总公式",
      category: "table",
      appName: "Excel",
      kind: "table",
      resolution: "6 单元格",
      imagePaths: ["C:\\temp\\pick.png"],
      promptText: "[DSB-PICK] Sheet1!E3:E8",
    },
    1,
    1700000000000,
  );

  assert.ok(rich, "rich pick payload should produce a PickAttachment");
  assert.equal(rich.id, "pick-rich-1");
  assert.equal(rich.displayName, "Sheet1!E3:E8");
  assert.equal(rich.subtitle, "Excel · 6 单元格");
  assert.equal(rich.cuaReady, true);
  assert.deepEqual(rich.geometry, {
    shape: "rotated_rect",
    cx: 120,
    cy: 80,
    w: 200,
    h: 48,
    angle_deg: 12,
  });
  assert.equal(rich.seq, 1);

  // Accepts displayName-only payload even if legacy title is omitted/empty
  const displayOnly = buildPickAttachmentFromCapturedPayload(
    {
      title: "",
      displayName: "PPT·第4页",
      promptText: "[DSB-PICK] PPT",
    },
    2,
    1700000000000,
  );
  assert.ok(displayOnly);
  assert.equal(displayOnly.title, "PPT·第4页");
  assert.equal(displayOnly.displayName, "PPT·第4页");
  assert.equal(displayOnly.cuaReady, undefined);

  // Rejects completely empty payload
  assert.equal(
    buildPickAttachmentFromCapturedPayload({ title: "", promptText: "" }, 3),
    null,
  );
});
