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
    assert.match(
      html,
      /data-testid="inline-capsule-composer"/,
      "should render inline capsule composer textbox",
    );
    // Preview mode boots with PICK_POOL_12.slice(0, 2) refined true-name capsules visible
    assert.match(html, /data-testid="pick-capsule-1"/, "preview mode renders initial capsule 1");
    assert.match(html, /data-testid="pick-capsule-2"/, "preview mode renders initial capsule 2");
    assert.match(html, /①/, "preview mode renders circled badge ①");
    assert.match(html, /重建按钮/, "preview mode renders capsule 1 true name");
    assert.match(html, /②/, "preview mode renders circled badge ②");
    assert.match(html, /502堆栈/, "preview mode renders capsule 2 true name");
    assert.doesNotMatch(html, /(?:按钮|日志|表格|文字|区域)\s*#\d+/, "preview pills omit legacy category #N format");
    assert.doesNotMatch(html, /data-testid="quick-search-toggle"/, "always-on inline search removes quick-search toggle button");
    assert.doesNotMatch(html, /打开全盘秒搜/, "bar omits legacy quick-search open button aria label");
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
    assert.match(
      html,
      /data-testid="inline-capsule-composer"/,
      "composer should still render after corrupt prefs",
    );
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

test("resolveCapturedPickSeq and buildPickAttachmentFromCapturedPayload honor Rust #N after sequence resets", async () => {
  const { resolveCapturedPickSeq, buildPickAttachmentFromCapturedPayload } = await import("./DesktopBarApp");
  assert.equal(
    resolveCapturedPickSeq(
      {
        title: "① 理线梳.SLDPRT",
        promptText: "[DSB-PICK #1 badge=① kind=red_screenshot]\n[/DSB-PICK]",
      },
      12,
    ),
    1,
  );
  assert.equal(
    resolveCapturedPickSeq({ title: "③ 草图4·直线", promptText: "" }, 12),
    3,
  );
  assert.equal(resolveCapturedPickSeq({ title: "按钮", promptText: "raw" }, 12), 12);

  const built = buildPickAttachmentFromCapturedPayload(
    {
      title: "① 理线梳.SLDPRT",
      displayName: "理线梳.SLDPRT",
      promptText: "[DSB-PICK #1 badge=① kind=red_screenshot]\n[/DSB-PICK]",
    },
    12,
    1700000000000,
  );
  assert.ok(built);
  assert.equal(built.seq, 1);
  assert.equal(built.id, "pick-1700000000000-1");
});

test("deduplicateExcelCapsuleDisplayName suffixes cross-file E5 with (1)/(2), reuses same-file label, and fills gaps", async () => {
  const { deduplicateExcelCapsuleDisplayName } = await import("./DesktopBarApp");
  const makeExcelPick = (id: string, displayName: string, docPath: string, subtitle: string) => ({
    id,
    title: displayName,
    displayName,
    subtitle,
    appName: "WPS 表格",
    kind: "table" as const,
    resolution: "已截取",
    accentColor: "#2563EB",
    promptText: `[DSB-PICK #1]\noffice_document_path: ${docPath}\noffice_workbook: book.xlsx\nexcel_address: ${displayName}\n[/DSB-PICK]`,
  });

  const p1 = makeExcelPick("p1", "E5", String.raw`D:\work\A.xlsx`, "WPS表格 · A.xlsx");
  const p2In = makeExcelPick("p2", "E5", String.raw`D:\work\B.xlsx`, "WPS表格 · B.xlsx");
  const p2Name = deduplicateExcelCapsuleDisplayName([p1], p2In);
  assert.equal(p2Name, "E5(1)");
  const p2 = { ...p2In, displayName: p2Name };

  const p3In = makeExcelPick("p3", "E5", String.raw`D:\work\C.xlsx`, "WPS表格 · C.xlsx");
  const p3Name = deduplicateExcelCapsuleDisplayName([p1, p2], p3In);
  assert.equal(p3Name, "E5(2)");
  const p3 = { ...p3In, displayName: p3Name };

  // Re-picking E5 from File 2 reuses E5(1)
  const p2Repeat = makeExcelPick("p2b", "E5", String.raw`D:\work\B.xlsx`, "WPS表格 · B.xlsx");
  assert.equal(deduplicateExcelCapsuleDisplayName([p1, p2, p3], p2Repeat), "E5(1)");

  // Deleting E5(1) and picking File 4 reuses the lowest available suffix E5(1)
  const p4In = makeExcelPick("p4", "E5", String.raw`D:\work\D.xlsx`, "WPS表格 · D.xlsx");
  assert.equal(deduplicateExcelCapsuleDisplayName([p1, p3], p4In), "E5(1)");

  // Non-Excel capsules pass through untouched
  const nonExcel = {
    id: "ppt1",
    title: "第6页缩略图",
    displayName: "第6页缩略图",
    subtitle: "WPS 演示",
    appName: "WPS 演示",
    kind: "region" as const,
    resolution: "已截取",
    accentColor: "#D97706",
    promptText: "[DSB-PICK #2]\nwindow_title: 汇报.pptx\n[/DSB-PICK]",
  };
  assert.equal(deduplicateExcelCapsuleDisplayName([p1, nonExcel], nonExcel), "第6页缩略图");
});

test("per-harness conversation memory persists and restores last workspace/session across restarts and harness switches", async () => {
  const {
    upsertHarnessSelectionMemory,
    buildRestoredSelection,
    resolveCatalogRefreshSelection,
  } = await import("./DesktopBarApp");
  const { HARNESS_MATRIX } = await import("./commandMatrix");

  // Save Antigravity session without overwriting when transient boot/empty state arrives
  let mem = upsertHarnessSelectionMemory({}, "antigravity", "ws-a", "sess-a2");
  assert.deepEqual(mem.antigravity, { workspace: "ws-a", session: "sess-a2" });
  mem = upsertHarnessSelectionMemory(mem, "antigravity", "", "__new__", false);
  assert.deepEqual(mem.antigravity, { workspace: "ws-a", session: "sess-a2" });

  // Explicit new session with allowNew=true overwrites saved choice
  mem = upsertHarnessSelectionMemory(mem, "codex", "ws-c", "__new__", true);
  assert.deepEqual(mem.codex, { workspace: "ws-c", session: "__new__" });

  // Before catalog arrives (empty tauri catalog), restored selection still holds saved workspace/session
  const emptyCat = {
    antigravity: { ...HARNESS_MATRIX.antigravity, workspaces: [] },
    codex: { ...HARNESS_MATRIX.codex, workspaces: [] },
  };
  const restoredBoot = buildRestoredSelection("antigravity", emptyCat, mem);
  assert.equal(restoredBoot.workspace, "ws-a");
  assert.equal(restoredBoot.session, "sess-a2");

  // When catalog refreshes, saved session is preserved instead of falling back to ws.sessions[0]
  const liveDef = {
    ...HARNESS_MATRIX.antigravity,
    workspaces: [
      {
        id: "ws-other",
        label: "Other",
        sessions: [{ id: "sess-other-1", label: "Other 1", time: "now" }],
      },
      {
        id: "ws-a",
        label: "Work A",
        sessions: [
          { id: "sess-a1", label: "A1", time: "now" },
          { id: "sess-a2", label: "A2", time: "1h" },
        ],
      },
    ],
  };
  const refreshBoot = resolveCatalogRefreshSelection({
    hid: "antigravity",
    prev: restoredBoot,
    def: liveDef,
    workspacePaths: {},
    saved: mem.antigravity,
    sessionChosen: false,
  });
  assert.equal(refreshBoot.selection.workspace, "ws-a");
  assert.equal(refreshBoot.selection.session, "sess-a2");
  assert.equal(refreshBoot.nextSessionChosen, true);

  // Even if workspace id was empty in memory, session id locates matching workspace on refresh
  const bySession = resolveCatalogRefreshSelection({
    hid: "antigravity",
    prev: { ...restoredBoot, workspace: "", session: "__new__" },
    def: liveDef,
    workspacePaths: {},
    saved: { session: "sess-a2" },
    sessionChosen: false,
  });
  assert.equal(bySession.selection.workspace, "ws-a");
  assert.equal(bySession.selection.session, "sess-a2");

  // Deleted/stale saved session cleanly falls back to newest session in that workspace
  const missingFallback = resolveCatalogRefreshSelection({
    hid: "antigravity",
    prev: { ...restoredBoot, workspace: "ws-a", session: "deleted-sess" },
    def: liveDef,
    workspacePaths: {},
    saved: { workspace: "ws-a", session: "deleted-sess" },
    sessionChosen: true,
  });
  assert.equal(missingFallback.selection.workspace, "ws-a");
  assert.equal(missingFallback.selection.session, "sess-a1");
});

test("shouldScheduleHitSyncFromMutations ignores TEXTAREA and INPUT inline attribute churn during typing", async () => {
  const { shouldScheduleHitSyncFromMutations } = await import("./DesktopBarApp");
  const textareaNode = {
    nodeType: 1,
    tagName: "TEXTAREA",
    classList: { contains: () => false },
    hasAttribute: () => false,
    closest: () => null,
    querySelector: () => ({}),
  };
  assert.equal(
    shouldScheduleHitSyncFromMutations([
      { type: "attributes", attributeName: "style", target: textareaNode },
      { type: "attributes", attributeName: "class", target: textareaNode },
    ]),
    false,
  );
});

test("applyPickPatchToList updates matching capsule in-place on pick-updated", async () => {
  const { applyPickPatchToList } = await import("./DesktopBarApp");
  const prev = [
    {
      id: "cap-sw-ui-1-100",
      title: "① 按钮 · 识别中…",
      displayName: "识别中…",
      subtitle: "SolidWorks",
      summary: "① 按钮 · 识别中…",
      appName: "①",
      kind: "button" as const,
      resolution: "已截取",
      accentColor: "#2563EB",
      imagePaths: ["C:\\tmp\\1.png"],
      promptText: "[DSB-PICK #1] label=\"按钮 · 识别中…\"",
    },
    {
      id: "cap-other-2",
      title: "② 草图1·直线 4mm",
      displayName: "草图1·直线 4mm",
      appName: "②",
      kind: "region" as const,
      resolution: "SolidWorks · 零件1",
      accentColor: "#059669",
      imagePaths: [],
      promptText: "[DSB-PICK #2]",
    },
  ];
  const next = applyPickPatchToList(prev, {
    id: "cap-sw-ui-1-100",
    title: "① 线性草图阵列",
    displayName: "线性草图阵列",
    summary: "① 线性草图阵列",
    promptText: "[DSB-PICK #1] label=\"线性草图阵列\"",
  });
  assert.equal(next.length, 2);
  assert.equal(next[0].displayName, "线性草图阵列");
  assert.equal(next[0].title, "① 线性草图阵列");
  assert.equal(next[0].promptText, "[DSB-PICK #1] label=\"线性草图阵列\"");
  assert.deepEqual(next[1], prev[1]);
});

test("renumberPickAttachments strictly compacts surviving capsules 1..N across title, seq, appName, summary, and DSB-PICK promptText", async () => {
  const { renumberPickAttachments } = await import("./DesktopBarApp");
  const fifthSurviving = {
    id: "atp-pick-5-5",
    title: "⑤ 倒角1 C10mm",
    displayName: "倒角1 C10mm",
    subtitle: "SolidWorks · 零件1",
    summary: "⑤ 倒角1 C10mm",
    seq: 5,
    appName: "⑤",
    kind: "region" as const,
    resolution: "SolidWorks · 零件1",
    accentColor: "#D97706",
    promptText:
      "[DSB-PICK #5 badge=⑤ | kind=solidworks_target]\nSolidWorks 目标: 零件1\n[/DSB-PICK]",
  };
  const compacted = renumberPickAttachments([fifthSurviving]);
  assert.equal(compacted.length, 1);
  assert.equal(compacted[0].seq, 1);
  assert.equal(compacted[0].title, "① 倒角1 C10mm");
  assert.equal(compacted[0].summary, "① 倒角1 C10mm");
  assert.equal(compacted[0].appName, "①");
  assert.match(
    compacted[0].promptText ?? "",
    /^\[DSB-PICK #1 badge=① \| kind=solidworks_target\]/,
  );

  // Adding a second item yields strict left-to-right 1, 2 ordering
  const secondIncoming = {
    id: "atp-pick-6-2",
    title: "② 拉伸1·边",
    displayName: "拉伸1·边",
    subtitle: "SolidWorks · 零件1",
    summary: "② 拉伸1·边",
    seq: 2,
    appName: "②",
    kind: "region" as const,
    resolution: "SolidWorks · 零件1",
    accentColor: "#059669",
    promptText: "[DSB-PICK #2 | kind=solidworks_target]\n[/DSB-PICK]",
  };
  const both = renumberPickAttachments([...compacted, secondIncoming]);
  assert.deepEqual(
    both.map((p) => [p.seq, p.title]),
    [
      [1, "① 倒角1 C10mm"],
      [2, "② 拉伸1·边"],
    ],
  );
});
