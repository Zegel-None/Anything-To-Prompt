import test from "node:test";
import assert from "node:assert/strict";
import {
  acceptedTarget,
  updateActivity,
  observeActivity,
  type ActivityMap,
  changeRows,
  labelText,
  matchRows,
  mergeDefaultQuickRows,
  resolveExact,
  sameTarget,
  targetKey,
  type Shortcut,
} from "./quickSessions";
import { HARNESS_MATRIX } from "./commandMatrix";
import { SessionTurns } from "./sessionTurns";

const a: Shortcut = {
  harness: "codex",
  workspace: "w",
  space: "工程",
  session: "one",
  title: "机械设计",
  lastUsed: 0,
  starred: false,
};
const b: Shortcut = { ...a, harness: "claude" };
const c: Shortcut = { ...a, workspace: "w2" };

test("same titles and IDs do not cross harness or workspace boundaries", () => {
  assert.equal(new Set([a, b, c].map(targetKey)).size, 3);
  const def = {
    ...HARNESS_MATRIX.codex,
    workspaces: [{ id: "w", label: "工程", sessions: [{ id: "one", label: a.title, time: "now" }] }],
  };
  assert.equal(resolveExact(def, a)?.session, "one");
  assert.equal(resolveExact(def, b), undefined);
  assert.equal(resolveExact(def, c), undefined);
  assert.equal(acceptedTarget(a, c), false);
  assert.equal(acceptedTarget({ ...a, session: "__new__" }, a, "one"), true);
  assert.equal(acceptedTarget({ ...a, session: "__new__" }, c, "one"), false);
});

test("stable favorites, aliases, recency, disposal and explicit removal", () => {
  let rows: Shortcut[] = [];
  const star = (row: Shortcut) => {
    rows = changeRows(rows, { type: "star", row });
  };
  star({ ...a, session: "__new__" });
  assert.deepEqual(rows, []);
  star(a);
  star(b);
  rows = changeRows(rows, { type: "alias", row: a, text: "  CAD  " });
  rows = changeRows(rows, { type: "use", row: b, time: 1 });
  rows = changeRows(rows, { type: "use", row: a, time: 2 });
  assert.deepEqual(
    rows.map((r) => r.harness),
    ["codex", "claude"],
  );
  rows = changeRows(rows, { type: "move", row: rows[1], before: rows[0] });
  assert.equal(rows[1].alias, "CAD");
  star(b);
  star(a);
  assert.equal(rows[0].lastUsed, 2);
  rows = changeRows(rows, { type: "missing", row: a, text: "已归档" });
  assert.equal(rows[0].unavailable, "已归档");
  rows = changeRows(rows, { type: "forget", row: a });
  assert.equal(rows.length, 1);
  assert.ok(sameTarget(rows[0], b));
});

test("quick search ranks aliases and matches workspace, pinyin and initials", () => {
  const alias = { ...b, alias: "Studio" };
  const spell = new Map([[labelText(a), "jixiesheji jxsj"]]);
  assert.equal(matchRows([a, alias], "studio", spell)[0].harness, "claude");
  assert.equal(matchRows([a, alias], "工程 Codex", spell).length, 1);
  for (const word of ["jxsj", "jixie", "jxshj"]) assert.equal(matchRows([a], word, spell).length, 1);
});

test("activity outlives eight cached replies without masking external restarts", () => {
  const ledger = new SessionTurns();
  let state: ActivityMap = {};
  for (let i = 0; i < 9; i++) {
    const id = String(i);
    const target = { ...a, session: id };
    ledger.park(
      target,
      { origin: { ...target, model: "", permission: "", effort: "" }, accepted: true, id, userId: id },
      [],
    );
    state = updateActivity(state, id, { running: true, local: true, unread: false });
    assert.equal(observeActivity(state, id, false, false, true), state);
    ledger.receive({ turnId: id, harness: "codex", kind: "completed" });
    state = updateActivity(state, id, { running: false, unread: true });
  }
  assert.equal(ledger.resume({ ...a, session: "0" }), undefined);
  state = observeActivity(state, "0", false, true, false);
  assert.equal(state["0"].running, true);
  state = updateActivity(state, "0", { ...state["0"], unread: false });
  assert.equal(state["0"].running, true);
  state = updateActivity(state, "1", { ...state["1"], unread: false });
  assert.equal(state["1"], undefined);
});

test("background turns isolate deltas, approvals, replacement and late events", () => {
  const ledger = new SessionTurns();
  ledger.park(
    a,
    { origin: { ...a, model: "", permission: "", effort: "" }, accepted: true, id: "t", userId: "u" },
    [],
  );
  const evt = { turnId: "t", harness: "codex", kind: "delta" as const, text: "A" };
  assert.equal(ledger.receive({ ...evt, harness: "claude_code" }), undefined);
  assert.equal(ledger.receive({ ...evt, turnId: "other" }), undefined);
  ledger.receive(evt);
  ledger.receive({ ...evt, text: "B" });
  assert.equal(ledger.find(a)?.messages[0].text, "AB");
  ledger.receive({ ...evt, kind: "replace", text: "replacement" });
  ledger.receive({
    ...evt,
    kind: "approval_request",
    text: JSON.stringify({ approvalId: "1", harness: "codex", title: "demo", method: "test" }),
  });
  assert.equal(ledger.find(a)?.approval?.approvalId, "1");
  ledger.receive({ ...evt, kind: "completed" });
  assert.equal(ledger.receive(evt), undefined);
  assert.equal(ledger.resume(c), undefined);
  const restored = ledger.resume(a);
  assert.equal(restored?.approval, null);
  assert.equal(restored?.messages[0].text, "replacement");
  assert.equal(ledger.find(a), undefined);
});

test("default quick rows show live recent conversations and keep favorites pinned on top", () => {
  const catalog = {
    ...HARNESS_MATRIX,
    antigravity: {
      ...HARNESS_MATRIX.antigravity,
      workspaces: [
        {
          id: "ws-1",
          label: "DemoSpace",
          sessions: [
            { id: "s-old", label: "旧对话", time: "昨天", updatedAt: 1000 },
            { id: "s-new", label: "最新对话", time: "刚刚", updatedAt: 5000 },
            { id: "__new__", label: "新对话", time: "实时", updatedAt: 9999 },
          ],
        },
      ],
    },
    codex: { ...HARNESS_MATRIX.codex, workspaces: [] },
    deepseek: { ...HARNESS_MATRIX.deepseek, workspaces: [] },
    claude: { ...HARNESS_MATRIX.claude, workspaces: [] },
    webcodex: { ...HARNESS_MATRIX.webcodex, workspaces: [] },
  };

  const noFav = mergeDefaultQuickRows([], catalog, 6);
  assert.equal(noFav.stars.length, 0);
  assert.deepEqual(
    noFav.recent.map((r) => r.session),
    ["s-new", "s-old"],
  );

  const favRow: Shortcut = {
    harness: "antigravity",
    workspace: "ws-1",
    space: "DemoSpace",
    session: "s-old",
    title: "旧对话",
    starred: true,
    lastUsed: 1000,
  };
  const withFav = mergeDefaultQuickRows([favRow], catalog, 6);
  assert.deepEqual(
    withFav.stars.map((r) => r.session),
    ["s-old"],
  );
  assert.deepEqual(
    withFav.recent.map((r) => r.session),
    ["s-new"],
  );
});

test("default quick rows rank freshly created native Harness conversations ahead of older ATP history", () => {
  const emptyCatalog = {
    ...HARNESS_MATRIX,
    antigravity: { ...HARNESS_MATRIX.antigravity, workspaces: [] },
    codex: { ...HARNESS_MATRIX.codex, workspaces: [] },
    deepseek: { ...HARNESS_MATRIX.deepseek, workspaces: [] },
    claude: { ...HARNESS_MATRIX.claude, workspaces: [] },
    webcodex: { ...HARNESS_MATRIX.webcodex, workspaces: [] },
  };
  const oldAtpUsed: Shortcut = {
    harness: "antigravity",
    workspace: "ws-1",
    space: "OldProj",
    session: "atp-old",
    title: "昨天通过ATP聊过的",
    starred: false,
    lastUsed: 1_790_000_000_000, // ms
  };
  // Fresh conversation created directly in Codex (never touched via ATP; timestamp in seconds!)
  const freshNativeCodex: Shortcut = {
    harness: "codex",
    workspace: "ws-cx",
    space: "CodexApp",
    session: "codex-brand-new",
    title: "刚刚在Codex新建的对话",
    starred: false,
    lastUsed: 1_797_000_000, // Unix seconds -> normalized to 1_797_000_000_000 ms
  };
  const freshNativeDsh: Shortcut = {
    harness: "deepseek",
    workspace: "ws-dsh",
    space: "DshApp",
    session: "dsh-recent",
    title: "两分钟前DSH聊过的",
    starred: false,
    lastUsed: 1_796_999_880_000, // ms
  };
  const merged = mergeDefaultQuickRows(
    [oldAtpUsed],
    emptyCatalog,
    10,
    [freshNativeDsh, freshNativeCodex],
  );
  assert.deepEqual(
    merged.recent.map((r) => r.session),
    ["codex-brand-new", "dsh-recent"],
  );
});
