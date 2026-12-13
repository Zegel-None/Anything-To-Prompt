import test from "node:test";
import assert from "node:assert/strict";
import {
  acceptedTarget,
  changeRows,
  labelText,
  matchRows,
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
