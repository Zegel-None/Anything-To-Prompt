import test from "node:test";
import assert from "node:assert/strict";
import {
  HARNESS_MATRIX,
  disposedSessionKey,
  filterDisposedSessionsFromCatalog,
  mergePendingSessionsIntoCatalog,
  normalizeNewSessionTitle,
  pendingSessionKey,
  upsertOptimisticWorkspace,
} from "./commandMatrix";
import {
  getColumnSyncPolicy,
  getHarnessFooterSyncHint,
  getSessionDisposePolicy,
  resolveHarnessStatusIndicator,
  type ConfigSectionKey,
} from "./harnessSyncPolicy";

const ALL_SECTIONS: ConfigSectionKey[] = [
  "harness",
  "workspace",
  "session",
  "model",
  "effort",
  "permission",
];

test("DSH and Claude Code are bidirectional across all 6 columns", () => {
  for (const harness of ["deepseek", "claude"] as const) {
    for (const sid of ["", "__new__", "existing-session-123"]) {
      for (const sec of ALL_SECTIONS) {
        const policy = getColumnSyncPolicy(harness, sec, sid);
        assert.equal(policy.mode, "bidirectional");
        assert.equal(policy.badge, "双向");
        assert.equal(policy.disabled, false);
        assert.ok(!policy.hideAddWorkspace);
      }
    }
  }
});

test("Antigravity and Codex share identical read-only/new_only rules on model, effort, and permission", () => {
  for (const sec of ["model", "effort", "permission"] as const) {
    // Existing session -> host_to_atp (只读 + disabled) for BOTH Antigravity & Codex
    const agExisting = getColumnSyncPolicy("antigravity", sec, "conv-uuid-1");
    const cxExisting = getColumnSyncPolicy("codex", sec, "thread-uuid-1");
    assert.equal(agExisting.mode, "host_to_atp");
    assert.equal(cxExisting.mode, "host_to_atp");
    assert.equal(agExisting.badge, "只读");
    assert.equal(cxExisting.badge, "只读");
    assert.equal(agExisting.disabled, true);
    assert.equal(cxExisting.disabled, true);

    // __new__ -> new_only (新对话 + enabled) for BOTH Antigravity & Codex
    const agNew = getColumnSyncPolicy("antigravity", sec, "__new__");
    const cxNew = getColumnSyncPolicy("codex", sec, "__new__");
    assert.equal(agNew.mode, "new_only");
    assert.equal(cxNew.mode, "new_only");
    assert.equal(agNew.badge, "新对话");
    assert.equal(cxNew.badge, "新对话");
    assert.equal(agNew.disabled, false);
    assert.equal(cxNew.disabled, false);
  }
});

test("Codex workspace is host_to_atp with hideAddWorkspace while Antigravity workspace is bidirectional", () => {
  const cxWs = getColumnSyncPolicy("codex", "workspace", "__new__");
  assert.equal(cxWs.mode, "host_to_atp");
  assert.equal(cxWs.badge, "只读");
  assert.equal(cxWs.disabled, false);
  assert.equal(cxWs.hideAddWorkspace, true);

  const agWs = getColumnSyncPolicy("antigravity", "workspace", "__new__");
  assert.equal(agWs.mode, "bidirectional");
  assert.equal(agWs.badge, "双向");
  assert.equal(agWs.disabled, false);
  assert.ok(!agWs.hideAddWorkspace);
});

test("Footer hints consistently explain existing-session vs new-session boundaries", () => {
  assert.match(getHarnessFooterSyncHint("antigravity", "conv-1"), /单向同步/);
  assert.match(getHarnessFooterSyncHint("codex", "thread-1"), /单向同步/);
  assert.match(getHarnessFooterSyncHint("antigravity", "__new__"), /新对话/);
  assert.match(getHarnessFooterSyncHint("deepseek", "s1"), /双向/);
  assert.match(getHarnessFooterSyncHint("claude", "s1"), /双向/);
});

test("normalizeNewSessionTitle falls back to default when blank and trims custom text", () => {
  assert.deepEqual(normalizeNewSessionTitle(""), {
    customTitle: "",
    displayLabel: "新对话",
  });
  assert.deepEqual(normalizeNewSessionTitle("   "), {
    customTitle: "",
    displayLabel: "新对话",
  });
  assert.deepEqual(normalizeNewSessionTitle("  液态玻璃交互修复  "), {
    customTitle: "液态玻璃交互修复",
    displayLabel: "液态玻璃交互修复",
  });
});

test("mergePendingSessionsIntoCatalog prepends new session and deduplicates host catalog cleanly", () => {
  const baseDef = HARNESS_MATRIX.antigravity;
  const wsId = baseDef.workspaces[0].id;
  const key = pendingSessionKey("antigravity", wsId);

  // 1. Draft __new__ appears immediately at index 0 with user's custom title
  const withDraft = mergePendingSessionsIntoCatalog(
    { antigravity: baseDef },
    {
      [key]: {
        id: "__new__",
        label: "自定会话名",
        time: "新对话",
        customTitle: "自定会话名",
      },
    },
  );
  assert.equal(withDraft.antigravity?.workspaces[0].sessions[0].id, "__new__");
  assert.equal(withDraft.antigravity?.workspaces[0].sessions[0].label, "自定会话名");

  // 2. Upgraded to real sessionId before host DB lists it -> stays at index 0
  const upgraded = mergePendingSessionsIntoCatalog(
    { antigravity: baseDef },
    {
      [key]: {
        id: "conv-fresh-uuid",
        label: "自定会话名",
        time: "刚刚",
        customTitle: "自定会话名",
      },
    },
  );
  assert.equal(upgraded.antigravity?.workspaces[0].sessions[0].id, "conv-fresh-uuid");

  // 3. When host returns generic placeholder ("对话 convfres"), custom title wins without duplicating
  const hostWithGeneric = {
    ...baseDef,
    workspaces: [
      {
        ...baseDef.workspaces[0],
        sessions: [
          { id: "conv-fresh-uuid", label: "对话 convfres", time: "1m" },
          ...baseDef.workspaces[0].sessions,
        ],
      },
    ],
  };
  const mergedGeneric = mergePendingSessionsIntoCatalog(
    { antigravity: hostWithGeneric },
    {
      [key]: {
        id: "conv-fresh-uuid",
        label: "自定会话名",
        time: "刚刚",
        customTitle: "自定会话名",
      },
    },
  );
  assert.equal(
    mergedGeneric.antigravity?.workspaces[0].sessions.filter(
      (s) => s.id === "conv-fresh-uuid",
    ).length,
    1,
  );
  assert.equal(mergedGeneric.antigravity?.workspaces[0].sessions[0].label, "自定会话名");

  // 4. When host already has a real non-generic title, preserve host title
  const hostWithRealTitle = {
    ...baseDef,
    workspaces: [
      {
        ...baseDef.workspaces[0],
        sessions: [
          { id: "conv-fresh-uuid", label: "宿主生成的正式标题", time: "1m" },
        ],
      },
    ],
  };
  const mergedReal = mergePendingSessionsIntoCatalog(
    { antigravity: hostWithRealTitle },
    {
      [key]: {
        id: "conv-fresh-uuid",
        label: "自定会话名",
        time: "刚刚",
        customTitle: "自定会话名",
      },
    },
  );
  assert.equal(
    mergedReal.antigravity?.workspaces[0].sessions[0].label,
    "宿主生成的正式标题",
  );
});

test("upsertOptimisticWorkspace prepends new folder and avoids duplicates", () => {
  const baseDef = HARNESS_MATRIX.antigravity;
  const added = upsertOptimisticWorkspace(baseDef, "D:\\Work\\BrandNew");
  assert.equal(added.workspaces[0].id, "D:\\Work\\BrandNew");
  assert.equal(added.workspaces[0].label, "BrandNew");
  const deduped = upsertOptimisticWorkspace(added, "d:/work/brandnew/");
  assert.equal(deduped.workspaces.length, added.workspaces.length);
});

test("getSessionDisposePolicy enforces delete for unsent/empty drafts and native archive/delete per harness", () => {
  for (const hid of ["deepseek", "antigravity", "codex", "claude"] as const) {
    const unsent = getSessionDisposePolicy(hid, { id: "__new__", empty: true });
    assert.equal(unsent.action, "delete");
  }

  assert.equal(
    getSessionDisposePolicy("antigravity", { id: "conv-empty", empty: true }).action,
    "delete",
  );
  assert.equal(
    getSessionDisposePolicy("antigravity", { id: "conv-sent", empty: false }).action,
    "archive",
  );
  assert.equal(
    getSessionDisposePolicy("deepseek", { id: "sess-1", empty: false }).action,
    "archive",
  );
  assert.equal(
    getSessionDisposePolicy("codex", { id: "thread-1", empty: false }).action,
    "archive",
  );
  assert.equal(
    getSessionDisposePolicy("claude", { id: "cc-1", empty: false }).action,
    "delete",
  );
});

test("filterDisposedSessionsFromCatalog suppresses recently deleted sessions during watcher settle TTL", () => {
  const base = {
    antigravity: {
      ...HARNESS_MATRIX.antigravity,
      workspaces: [
        {
          id: "ws-1",
          label: "Workspace 1",
          sessions: [
            { id: "conv-del", label: "要删的空对话", time: "刚刚", empty: true },
            { id: "conv-keep", label: "保留对话", time: "5分钟前", empty: false },
          ],
        },
      ],
    },
  };
  const now = 10_000;
  const disposed = { [disposedSessionKey("antigravity", "conv-del")]: now + 4500 };
  const masked = filterDisposedSessionsFromCatalog(base, disposed, now + 500);
  assert.deepEqual(
    masked.antigravity?.workspaces[0].sessions.map((s) => s.id),
    ["conv-keep"],
  );
  const expired = filterDisposedSessionsFromCatalog(base, disposed, now + 5000);
  assert.deepEqual(
    expired.antigravity?.workspaces[0].sessions.map((s) => s.id),
    ["conv-del", "conv-keep"],
  );
});

test("codexBridgeActive unlocks existing Codex model, effort, and permission while keeping workspace and Antigravity read-only", () => {
  for (const sec of ["model", "effort", "permission"] as const) {
    const cxUnlocked = getColumnSyncPolicy("codex", sec, "thread-uuid-1", {
      codexBridgeActive: true,
    });
    assert.equal(cxUnlocked.mode, "bidirectional");
    assert.equal(cxUnlocked.badge, "双向");
    assert.equal(cxUnlocked.disabled, false);

    const agStillLocked = getColumnSyncPolicy("antigravity", sec, "conv-uuid-1", {
      codexBridgeActive: true,
    });
    assert.equal(agStillLocked.mode, "host_to_atp");
    assert.equal(agStillLocked.badge, "只读");
    assert.equal(agStillLocked.disabled, true);
  }

  const cxWsStillReadOnly = getColumnSyncPolicy("codex", "workspace", "thread-uuid-1", {
    codexBridgeActive: true,
  });
  assert.equal(cxWsStillReadOnly.mode, "host_to_atp");
  assert.equal(cxWsStillReadOnly.badge, "只读");
  assert.equal(cxWsStillReadOnly.hideAddWorkspace, true);

  assert.match(
    getHarnessFooterSyncHint("codex", "thread-uuid-1", { codexBridgeActive: true }),
    /共享桥接.*实时双向同步/,
  );
});

test("antigravityBridgeActive unlocks existing Antigravity model, effort, and permission to bidirectional while keeping offline read-only", () => {
  for (const sec of ["model", "effort", "permission"] as const) {
    const agBidirectionalParam = getColumnSyncPolicy("antigravity", sec, "conv-uuid-1", {
      antigravityBridgeActive: true,
    });
    assert.equal(agBidirectionalParam.mode, "bidirectional");
    assert.equal(agBidirectionalParam.badge, "双向");
    assert.equal(agBidirectionalParam.disabled, false);

    const agOfflineReadOnly = getColumnSyncPolicy("antigravity", sec, "conv-uuid-1", {
      antigravityBridgeActive: false,
    });
    assert.equal(agOfflineReadOnly.mode, "host_to_atp");
    assert.equal(agOfflineReadOnly.badge, "只读");
    assert.equal(agOfflineReadOnly.disabled, true);
  }

  for (const sec of ["workspace", "session"] as const) {
    const agBidirectional = getColumnSyncPolicy("antigravity", sec, "conv-uuid-1", {
      antigravityBridgeActive: true,
    });
    assert.equal(agBidirectional.mode, "bidirectional");
    assert.equal(agBidirectional.badge, "双向");
    assert.equal(agBidirectional.disabled, false);
  }

  assert.match(
    getHarnessFooterSyncHint("antigravity", "conv-uuid-1", {
      antigravityBridgeActive: true,
    }),
    /Sidecar.*双向同步/,
  );
});

test("resolveHarnessStatusIndicator separates running from installed standby across all harnesses", () => {
  // Running processes -> green "running"
  assert.deepEqual(
    resolveHarnessStatusIndicator("antigravity", { available: true, running: true }),
    { state: "running", label: "运行中" },
  );
  assert.deepEqual(
    resolveHarnessStatusIndicator("deepseek", { available: true, running: true }),
    { state: "running", label: "运行中 · 本地服务在线" },
  );

  // Installed CLI / Desktop app not running -> "standby" (NOT "running")
  for (const hid of ["claude", "codex", "antigravity", "deepseek"] as const) {
    const res = resolveHarnessStatusIndicator(hid, { available: true, running: false });
    assert.equal(res.state, "standby");
    assert.match(res.label, /未启动 · 已安装/);
  }

  // Unavailable -> "offline"
  assert.deepEqual(
    resolveHarnessStatusIndicator("claude", { available: false, running: false }),
    { state: "offline", label: "未安装或未检测到" },
  );
  assert.deepEqual(
    resolveHarnessStatusIndicator("deepseek", { available: false, running: false }),
    { state: "offline", label: "未启动 · 本地服务未运行" },
  );

  // Fallback when availability DTO has not hydrated yet
  assert.deepEqual(resolveHarnessStatusIndicator("codex", undefined, false), {
    state: "offline",
    label: "未连接或未检测到",
  });
  assert.deepEqual(resolveHarnessStatusIndicator("deepseek", undefined, false), {
    state: "offline",
    label: "未启动 · 本地服务未运行",
  });
  assert.deepEqual(resolveHarnessStatusIndicator("claude", undefined, true), {
    state: "standby",
    label: "已安装 · 状态检测中",
  });
  assert.deepEqual(resolveHarnessStatusIndicator("antigravity", undefined, undefined), {
    state: "preview",
    label: "预览模式",
  });
});
