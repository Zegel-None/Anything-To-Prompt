import test from "node:test";
import assert from "node:assert/strict";
import {
  buildTurnContextRouter,
  disposeHarnessSession,
  fromBackendHarness,
  isDesktopStageMode,
  isTauriRuntime,
  loadHarnessAvailability,
  loadHarnessLiveMatrix,
  loadHarnessMessages,
  quickSearchBuildCapsule,
  quickSearchOpenPath,
  quickSearchQuery,
  quickSearchRefresh,
  quickSearchStatus,
  reportCapsulesCount,
  sendHarnessPrompt,
  syncHarnessPrefs,
  toBackendHarness,
  type DockStatePushPayload,
  type QuickSearchPageDto,
} from "./tauriBridge";

type InvokeMock = (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;

function withMockWindow(
  winObj: Partial<Window> | undefined,
  fn: () => Promise<void> | void,
): Promise<void> {
  const g = globalThis as unknown as { window?: Partial<Window> };
  const prev = g.window;
  if (winObj === undefined) {
    delete g.window;
  } else {
    g.window = winObj;
  }
  return Promise.resolve()
    .then(fn)
    .finally(() => {
      if (prev === undefined) {
        delete g.window;
      } else {
        g.window = prev;
      }
    });
}

function makeTauriWindow(invoke: InvokeMock): Partial<Window> {
  return {
    location: { search: "" } as Location,
    __TAURI__: {
      core: {
        invoke: invoke as <T = unknown>(
          cmd: string,
          args?: Record<string, unknown>,
        ) => Promise<T>,
      },
    },
  };
}

test("toBackendHarness and fromBackendHarness map all five harnesses symmetrically", () => {
  assert.equal(toBackendHarness("deepseek"), "dsh");
  assert.equal(toBackendHarness("claude"), "claude_code");
  assert.equal(toBackendHarness("codex"), "codex");
  assert.equal(toBackendHarness("antigravity"), "antigravity");
  assert.equal(toBackendHarness("webcodex"), "webcodex");

  assert.equal(fromBackendHarness("dsh"), "deepseek");
  assert.equal(fromBackendHarness("claude_code"), "claude");
  assert.equal(fromBackendHarness("claude-code"), "claude");
  assert.equal(fromBackendHarness("codex"), "codex");
  assert.equal(fromBackendHarness("agy"), "antigravity");
  assert.equal(fromBackendHarness("ANTIGRAVITY"), "antigravity");
  assert.equal(fromBackendHarness("webcodex"), "webcodex");
  assert.equal(fromBackendHarness("webcodex-mcp"), "webcodex");
  assert.equal(fromBackendHarness("unknown-id"), "deepseek");
});

test("runtime detection handles absent window, browser ?mode=desktop, and Tauri runtime", async () => {
  await withMockWindow(undefined, () => {
    assert.equal(isTauriRuntime(), false);
    assert.equal(isDesktopStageMode(), false);
  });

  await withMockWindow({ location: { search: "?mode=desktop" } as Location }, () => {
    assert.equal(isTauriRuntime(), false);
    assert.equal(isDesktopStageMode(), true);
  });

  await withMockWindow(makeTauriWindow(async () => null), () => {
    assert.equal(isTauriRuntime(), true);
    assert.equal(isDesktopStageMode(), true);
  });
});

test("loadHarnessLiveMatrix maps backend catalog/options DTOs without mock fallback", async () => {
  const nowSec = Math.floor(Date.now() / 1000);
  const calls: { cmd: string; args?: Record<string, unknown> }[] = [];

  await withMockWindow(
    makeTauriWindow(async (cmd, args) => {
      calls.push({ cmd, args });
      if (cmd === "harness_load_catalog") {
        return {
          harness: "antigravity",
          available: true,
          groups: [
            {
              workspaceId: "ws-alpha",
              label: "Repo A",
              path: "D:\\RepoA",
              convs: [
                {
                  id: "c-1",
                  title: "Fix bug",
                  updatedAt: nowSec - 120,
                  source: "ag",
                  cwd: "D:\\RepoA",
                  empty: false,
                },
                {
                  id: "c-2",
                  title: "",
                  updatedAt: 0,
                  source: "ag",
                  cwd: "",
                  empty: true,
                },
              ],
            },
            {
              workspaceId: "",
              label: "",
              path: "",
              convs: [
                {
                  id: "c-3",
                  title: "Fallback Cwd",
                  updatedAt: (nowSec - 7200) * 1000,
                  source: "ag",
                  cwd: "D:\\FallbackDir",
                },
              ],
            },
          ],
        };
      }
      if (cmd === "harness_list_options") {
        return {
          harness: "antigravity",
          models: [
            { id: "prov::m1", label: "Model One", desc: "Fast" },
            { id: "prov::m2", label: "Model Two", desc: "" },
            { id: "gemini-pro-orchestrator-neon", label: "Orchestrator (Neon)", desc: "Google Gemini" },
          ],
          efforts: [
            { id: "low", label: "Low", desc: "Quick" },
            { id: "high", label: "High", desc: "Deep" },
          ],
          modes: [
            { id: "ask", label: "Ask", desc: "Confirm tools" },
            { id: "bypass", label: "Full Access", desc: "Unrestricted" },
          ],
          defaultModel: "prov::m1",
          defaultEffort: "high",
          defaultMode: "ask",
          modelMeta: {
            "prov::m1": {
              providerId: "prov",
              providerName: "Provider X",
              efforts: ["low", "custom"],
              defaultEffort: "low",
              badge: "NEW",
            },
            "gemini-pro-orchestrator-neon": {
              providerId: "google",
              providerName: "Google Gemini",
              efforts: [],
            },
          },
          connected: true,
          sourceNote: "live-sync",
        };
      }
      return null;
    }),
    async () => {
      const res = await loadHarnessLiveMatrix("antigravity");
      assert.equal(calls.length, 2);
      assert.equal(res.def.connected, true);
      assert.equal(res.def.sourceNote, "live-sync");
      assert.equal(res.defaultModel, "prov::m1");
      assert.equal(res.defaultEffort, "high");

      assert.equal(res.def.workspaces.length, 2);
      assert.equal(res.workspacePaths["ws-alpha"], "D:\\RepoA");
      assert.equal(res.def.workspaces[0].sessions[0].label, "Fix bug");
      assert.equal(res.def.workspaces[0].sessions[0].empty, false);
      assert.equal(res.def.workspaces[0].sessions[1].label, "未命名对话");
      assert.equal(res.def.workspaces[0].sessions[1].empty, true);
      assert.equal(res.def.workspaces[1].id, "ws-1");
      assert.equal(res.def.workspaces[1].label, "默认工作区");
      assert.equal(res.workspacePaths["ws-1"], "D:\\FallbackDir");

      assert.equal(res.def.models.length, 3);
      assert.equal(res.def.models[0].providerId, "prov");
      assert.equal(res.def.models[0].badge, "NEW");
      assert.equal(res.def.models[0].defaultEffort, "low");
      assert.deepEqual(
        res.def.models[0].efforts.map((e) => e.id),
        ["low", "custom"],
      );
      assert.equal(res.def.models[0].efforts[1].label, "Custom");
      assert.equal(res.def.models[1].note, "Model Two");
      assert.deepEqual(
        res.def.models[1].efforts.map((e) => e.id),
        ["low", "high"],
      );
      assert.deepEqual(res.def.models[2].efforts, []);
      assert.equal(res.def.models[2].defaultEffort, "");

      assert.equal(res.def.permissions.length, 2);
      assert.equal(res.def.permissions[0].elevated, false);
      assert.equal(res.def.permissions[1].elevated, true);
      assert.equal(res.def.defaultPermission, "ask");
    },
  );
});

test("loadHarnessLiveMatrix returns empty live arrays when backend responds empty in Tauri runtime", async () => {
  await withMockWindow(
    makeTauriWindow(async () => null),
    async () => {
      const res = await loadHarnessLiveMatrix("codex");
      assert.deepEqual(res.def.workspaces, []);
      assert.deepEqual(res.def.models, []);
      assert.deepEqual(res.def.permissions, []);
      assert.equal(res.def.connected, false);
    },
  );
});

test("IPC wrappers normalize __new__ session IDs, filter known availability IDs, and handle offline errors", async () => {
  const recorded: { cmd: string; args?: Record<string, unknown> }[] = [];

  await withMockWindow(undefined, async () => {
    const syncRes = await syncHarnessPrefs("codex", { model: "gpt-5" });
    assert.equal(syncRes.ok, false);
    assert.equal(syncRes.error, "not-tauri");

    const disposeRes = await disposeHarnessSession("deepseek", "s-1", "archive");
    assert.equal(disposeRes.ok, false);
    assert.equal(disposeRes.error, "not-tauri");
  });

  await withMockWindow(
    makeTauriWindow(async (cmd, args) => {
      recorded.push({ cmd, args });
      if (cmd === "harness_list_available") {
        return [
          { id: "dsh", label: "DSH", subtitle: "", available: true, running: true, syncNote: "", modelLabel: "", effortLabel: "", accessLabel: "" },
          { id: "claude_code", label: "Claude", subtitle: "", available: true, running: false, syncNote: "", modelLabel: "", effortLabel: "", accessLabel: "" },
          { id: "custom_acp_ignored", label: "Ignored", subtitle: "", available: true, running: false, syncNote: "", modelLabel: "", effortLabel: "", accessLabel: "" },
        ];
      }
      if (cmd === "harness_load_messages") {
        return [
          { id: "", role: "user", text: "hi", streaming: false },
          { id: "m2", role: "assistant", text: "hello", streaming: false },
        ];
      }
      return { harness: "claude_code", sessionId: "" };
    }),
    async () => {
      const avail = await loadHarnessAvailability();
      assert.ok(avail.deepseek?.available);
      assert.ok(avail.claude?.available);
      assert.equal(Object.keys(avail).length, 2);

      assert.equal(await loadHarnessMessages("claude", "__new__"), null);
      const msgs = await loadHarnessMessages("claude", "sess-1");
      assert.deepEqual(msgs, [
        { id: "ext-0", role: "user", text: "hi" },
        { id: "m2", role: "assistant", text: "hello" },
      ]);

      await sendHarnessPrompt({
        harness: "deepseek",
        turnId: "t-1",
        sessionId: "__new__",
        sessionTitle: "  Custom Title  ",
        prompt: "hello",
        attachments: [],
      });
      const sendCall = recorded.find((c) => c.cmd === "harness_send_message");
      assert.ok(sendCall);
      const payload = (sendCall.args as { payload: Record<string, unknown> }).payload;
      assert.equal(payload.harness, "dsh");
      assert.equal(payload.sessionId, null);
      assert.equal(payload.sessionTitle, "Custom Title");

      await syncHarnessPrefs("claude", { sessionId: "__new__", model: "opus" });
      const prefCall = recorded.find((c) => c.cmd === "harness_sync_prefs");
      assert.ok(prefCall);
      assert.equal(prefCall.args?.harness, "claude_code");
      assert.equal(prefCall.args?.sessionId, null);
    },
  );
});

test("Window global declarations support single-object __DSB_DOCK_STATE__ and __ATP_BACKDROP_PING__", async () => {
  let receivedDock: DockStatePushPayload | null = null;
  let receivedSeq = -1;

  const mockWin: Partial<Window> = {
    __DSB_DOCK_STATE__: (state: DockStatePushPayload) => {
      receivedDock = state;
    },
    __ATP_BACKDROP_PING__: (seq: number) => {
      receivedSeq = seq;
    },
  };

  mockWin.__DSB_DOCK_STATE__?.({
    edge: "right",
    collapsed: false,
    vertical: true,
    unread: true,
  });
  mockWin.__ATP_BACKDROP_PING__?.(42);

  assert.deepEqual(receivedDock, {
    edge: "right",
    collapsed: false,
    vertical: true,
    unread: true,
  });
  assert.equal(receivedSeq, 42);
});

test("quickSearch IPC bridges pass offset, limit, kind, and reveal parameters accurately", async () => {
  const recorded: { cmd: string; args?: Record<string, unknown> }[] = [];

  await withMockWindow(undefined, async () => {
    assert.equal(await quickSearchQuery("demo"), null);
    assert.equal(await quickSearchStatus(), null);
    assert.equal(await quickSearchBuildCapsule("D:\\a.txt", "a.txt", "file"), null);
    const openOffline = await quickSearchOpenPath("D:\\a.txt", true);
    assert.deepEqual(openOffline, { ok: false, error: "not-tauri" });
    await quickSearchRefresh();
  });

  const samplePage: QuickSearchPageDto = {
    items: [
      {
        kind: "file",
        name: "bracket.sldprt",
        path: "D:\\CAD\\bracket.sldprt",
        parentDisplay: "D:\\CAD",
        ext: "sldprt",
        score: 2100,
      },
    ],
    total: 42,
    offset: 20,
    limit: 10,
    hasMore: true,
    engineMode: "everything_hybrid",
    indexing: false,
  };

  await withMockWindow(
    makeTauriWindow(async (cmd, args) => {
      recorded.push({ cmd, args });
      if (cmd === "quick_search_query") return samplePage;
      if (cmd === "quick_search_status") {
        return {
          ready: true,
          indexing: false,
          entryCount: 1234,
          lastBuildMs: 42,
          engineMode: "ntfs_hybrid",
          drives: ["C:", "D:"],
        };
      }
      if (cmd === "quick_search_build_capsule") {
        return {
          summaryLabel: "①",
          summaryTitle: "① bracket.sldprt",
          summaryDetail: "D:\\CAD",
          summaryBody: "D:\\CAD\\bracket.sldprt",
          text: "[DSB-PICK #1 | kind=quick_search_file]\n[/DSB-PICK]",
        };
      }
      if (cmd === "quick_search_open_path") {
        if (args?.path === "BAD") throw new Error("not found");
        return null;
      }
      return null;
    }),
    async () => {
      // 1. Default query args & "all" filter normalized to null
      const pageDefault = await quickSearchQuery("bracket");
      assert.deepEqual(pageDefault, samplePage);
      assert.deepEqual(recorded[0], {
        cmd: "quick_search_query",
        args: { query: "bracket", offset: 0, limit: 20, kind: null },
      });

      await quickSearchQuery("bracket", { offset: 20, limit: 10, kind: "all" });
      assert.deepEqual(recorded[1], {
        cmd: "quick_search_query",
        args: { query: "bracket", offset: 20, limit: 10, kind: null },
      });

      await quickSearchQuery("bracket", { offset: 40, limit: 15, kind: "dir" });
      assert.deepEqual(recorded[2], {
        cmd: "quick_search_query",
        args: { query: "bracket", offset: 40, limit: 15, kind: "dir" },
      });

      // 2. Status, build capsule, refresh
      const status = await quickSearchStatus();
      assert.equal(status?.engineMode, "ntfs_hybrid");
      assert.equal(status?.entryCount, 1234);

      const cap = await quickSearchBuildCapsule(
        "D:\\CAD\\bracket.sldprt",
        "bracket.sldprt",
        "file",
      );
      assert.equal(cap?.summaryLabel, "①");
      assert.deepEqual(recorded[4], {
        cmd: "quick_search_build_capsule",
        args: { path: "D:\\CAD\\bracket.sldprt", name: "bracket.sldprt", kind: "file" },
      });

      await quickSearchRefresh();
      assert.deepEqual(recorded[5], { cmd: "quick_search_refresh", args: undefined });

      // 3. Open path with default reveal=false, explicit reveal=true, and error handling
      const openNormal = await quickSearchOpenPath("D:\\CAD\\bracket.sldprt");
      assert.deepEqual(openNormal, { ok: true });
      assert.deepEqual(recorded[6], {
        cmd: "quick_search_open_path",
        args: { path: "D:\\CAD\\bracket.sldprt", reveal: false },
      });

      const openReveal = await quickSearchOpenPath("D:\\CAD\\bracket.sldprt", true);
      assert.deepEqual(openReveal, { ok: true });
      assert.deepEqual(recorded[7], {
        cmd: "quick_search_open_path",
        args: { path: "D:\\CAD\\bracket.sldprt", reveal: true },
      });

      const openErr = await quickSearchOpenPath("BAD", true);
      assert.equal(openErr.ok, false);
      assert.ok(openErr.error?.includes("not found"));
    },
  );
});

test("reportCapsulesCount sends camelCase BarReportPayload keys matching Rust serde rename_all", async () => {
  const recorded: Array<{ cmd: string; args?: Record<string, unknown> }> = [];
  await withMockWindow(
    makeTauriWindow(async (cmd, args) => {
      recorded.push({ cmd, args });
      return null;
    }),
    async () => {
      await reportCapsulesCount(2, true);
      await reportCapsulesCount(0, false);
      await reportCapsulesCount(0, false, {
        removedPickId: "atp-pick-1-1",
        activePickIds: [],
      });
      await reportCapsulesCount(0, false, {
        activePickIds: [],
        clearAll: true,
      });
    },
  );
  assert.equal(recorded.length, 4);
  const firstPayload = (recorded[0].args as { payload: Record<string, unknown> }).payload;
  assert.equal(recorded[0].cmd, "bar_report");
  assert.equal(firstPayload.kind, "capsules");
  assert.equal(firstPayload.capsuleCount, 2);
  assert.equal(firstPayload.afterInsert, true);
  assert.equal("capsule_count" in firstPayload, false);

  const secondPayload = (recorded[1].args as { payload: Record<string, unknown> }).payload;
  assert.equal(secondPayload.kind, "capsules_cleared");
  assert.equal(secondPayload.capsuleCount, 0);
  assert.equal(secondPayload.afterInsert, false);

  const thirdPayload = (recorded[2].args as { payload: Record<string, unknown> }).payload;
  assert.equal(thirdPayload.kind, "capsules");
  assert.equal(thirdPayload.capsuleCount, 0);
  assert.equal(thirdPayload.removedPickId, "atp-pick-1-1");
  assert.deepEqual(thirdPayload.activePickIds, []);
  assert.equal(thirdPayload.clearAllPicks, false);

  const fourthPayload = (recorded[3].args as { payload: Record<string, unknown> }).payload;
  assert.equal(fourthPayload.kind, "capsules_cleared");
  assert.equal(fourthPayload.clearAllPicks, true);
});

test("parseApprovalRequestPayload parses valid HarnessApprovalRequest JSON and rejects malformed input", async () => {
  const { parseApprovalRequestPayload } = await import("./tauriBridge");
  assert.equal(parseApprovalRequestPayload(null), null);
  assert.equal(parseApprovalRequestPayload("not json"), null);
  assert.equal(parseApprovalRequestPayload(JSON.stringify({ harness: "codex" })), null);

  const parsed = parseApprovalRequestPayload(
    JSON.stringify({
      approvalId: "cx-apr-1-2",
      harness: "codex",
      method: "item/commandExecution/requestApproval",
      title: "Codex 请求执行命令",
      command: "cargo test",
      cwd: "D:\\repo",
      reason: "run unit tests",
      diff: null,
    }),
  );
  assert.deepEqual(parsed, {
    approvalId: "cx-apr-1-2",
    harness: "codex",
    method: "item/commandExecution/requestApproval",
    title: "Codex 请求执行命令",
    command: "cargo test",
    cwd: "D:\\repo",
    reason: "run unit tests",
    diff: null,
  });
});

test("respondHarnessApproval sends camelCase approvalId and decision", async () => {
  const { respondHarnessApproval } = await import("./tauriBridge");
  const recorded: Array<{ cmd: string; args?: Record<string, unknown> }> = [];
  await withMockWindow(
    makeTauriWindow(async (cmd, args) => {
      recorded.push({ cmd, args });
      return true;
    }),
    async () => {
      const ok = await respondHarnessApproval("cx-apr-1-2", "accept");
      assert.equal(ok, true);
    },
  );
  assert.deepEqual(recorded, [
    {
      cmd: "harness_respond_approval",
      args: { approvalId: "cx-apr-1-2", decision: "accept" },
    },
  ]);
});

test("getCodexBridgeStatus and setCodexBridgeEnabled invoke app_settings_action cleanly", async () => {
  const { getCodexBridgeStatus, setCodexBridgeEnabled } = await import("./tauriBridge");
  const recorded: Array<{ cmd: string; args?: Record<string, unknown> }> = [];
  await withMockWindow(
    makeTauriWindow(async (cmd, args) => {
      recorded.push({ cmd, args });
      if (args?.action === "codex_bridge_enable") {
        return JSON.stringify({ configured: true, active: false, bridgeExe: "C:\\bin\\atp-codex-bridge.exe" });
      }
      return JSON.stringify({ configured: false, active: false, bridgeExe: "C:\\bin\\atp-codex-bridge.exe" });
    }),
    async () => {
      const st = await getCodexBridgeStatus();
      assert.equal(st?.configured, false);
      const res = await setCodexBridgeEnabled(true);
      assert.equal(res.ok, true);
      assert.equal(res.status?.configured, true);
    },
  );
  assert.deepEqual(recorded, [
    { cmd: "app_settings_action", args: { action: "codex_bridge_status" } },
    { cmd: "app_settings_action", args: { action: "codex_bridge_enable" } },
  ]);
});

test("getAntigravityBridgeStatus and setAntigravityBridgeEnabled invoke app_settings_action cleanly", async () => {
  const { getAntigravityBridgeStatus, setAntigravityBridgeEnabled } = await import("./tauriBridge");
  const recorded: Array<{ cmd: string; args?: Record<string, unknown> }> = [];
  await withMockWindow(
    makeTauriWindow(async (cmd, args) => {
      recorded.push({ cmd, args });
      if (args?.action === "antigravity_bridge_enable") {
        return JSON.stringify({ configured: true, active: true, projectIdValid: true });
      }
      return JSON.stringify({ configured: false, active: false, projectIdValid: true });
    }),
    async () => {
      const st = await getAntigravityBridgeStatus();
      assert.equal(st?.configured, false);
      const res = await setAntigravityBridgeEnabled(true);
      assert.equal(res.ok, true);
      assert.equal(res.status?.configured, true);
      assert.equal(res.status?.active, true);
    },
  );
  assert.deepEqual(recorded, [
    { cmd: "app_settings_action", args: { action: "antigravity_bridge_status" } },
    { cmd: "app_settings_action", args: { action: "antigravity_bridge_enable" } },
  ]);
});

test("getWebCodexBridgeStatus and restartWebCodexBridge invoke app_settings_action cleanly", async () => {
  const { getWebCodexBridgeStatus, restartWebCodexBridge } = await import("./tauriBridge");
  const recorded: Array<{ cmd: string; args?: Record<string, unknown> }> = [];
  await withMockWindow(
    makeTauriWindow(async (cmd, args) => {
      recorded.push({ cmd, args });
      if (args?.action === "webcodex_bridge_restart") {
        return JSON.stringify({
          serverOnline: true,
          proxyOnline: true,
          active: true,
          configured: true,
          projectCount: 3,
          opsScriptPath: "C:\\Work\\WebCodex-MCP\\mcp-ops.ps1",
        });
      }
      return JSON.stringify({
        serverOnline: true,
        proxyOnline: false,
        active: false,
        configured: true,
        projectCount: 3,
      });
    }),
    async () => {
      const st = await getWebCodexBridgeStatus();
      assert.equal(st?.serverOnline, true);
      assert.equal(st?.proxyOnline, false);
      assert.equal(st?.projectCount, 3);
      const res = await restartWebCodexBridge();
      assert.equal(res.ok, true);
      assert.equal(res.status?.proxyOnline, true);
      assert.equal(res.status?.active, true);
    },
  );
  assert.deepEqual(recorded, [
    { cmd: "app_settings_action", args: { action: "webcodex_bridge_status" } },
    { cmd: "app_settings_action", args: { action: "webcodex_bridge_restart" } },
  ]);
});

test("router reports build failure and passes the bounded intent hint", async () => {
  const commands: string[] = [];
  const picks = [{
    seq: 1, badge: "①", title: "target", displayName: "target", kind: "tap",
    intent: "visual" as const, promptText: "fixture", imagePaths: [],
  }];
  let received: unknown;
  await withMockWindow(makeTauriWindow(async (cmd, args) => {
    commands.push(cmd);
    received = args?.picks;
    throw new Error("disk full");
  }), async () => {
    assert.equal(await buildTurnContextRouter("turn-offline", picks), null);
  });
  assert.deepEqual(received, picks);
  assert.deepEqual(commands, ["build_turn_context_router"]);
});
