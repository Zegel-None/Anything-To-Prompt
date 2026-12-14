import type { CommandSelection, CompanyHarnessId, HarnessMatrixDef } from "./commandMatrix";
import { HARNESS_MATRIX } from "./commandMatrix";

export type Target = Pick<CommandSelection, "harness" | "workspace" | "session">;
export interface Shortcut extends Target {
  title: string;
  space: string;
  starred: boolean;
  alias?: string;
  lastUsed: number;
  unavailable?: string;
}
export const targetKey = (t: Target) => JSON.stringify([t.harness, t.workspace, t.session]);
export const sameTarget = (a: Target, b: Target) => targetKey(a) === targetKey(b);
export const isReal = (s: Target) => !!s.workspace && !!s.session && s.session !== "__new__";

export function normalizeRecencyMs(raw: unknown): number {
  if (typeof raw !== "number" || !Number.isFinite(raw) || raw <= 0) return 0;
  // Normalize Unix epoch seconds (e.g. 1_700_000_000) to ms so cross-harness timestamps compare
  // cleanly on one scale while leaving small synthetic unit-test timestamps untouched.
  if (raw >= 1_000_000_000 && raw < 100_000_000_000) return raw * 1000;
  return raw;
}

export function targets(def: HarnessMatrixDef): Shortcut[] {
  return def.workspaces.flatMap((w) =>
    w.sessions
      .map((s) => ({
        harness: def.id,
        workspace: w.id,
        space: w.label,
        session: s.id,
        title: s.label,
        starred: false,
        lastUsed: normalizeRecencyMs(s.updatedAt),
      }))
      .filter(isReal),
  );
}

/**
 * Builds the default Quick Session dropdown sections:
 * - Starred sessions stay pinned at the top in the user's manual order.
 * - Remaining recent slots are sourced directly from each Harness software's live catalog
 *   (`catalog` + freshly fetched cross-harness `liveRows`), sorted by real Harness recency
 *   (`updatedAt` normalized to ms) so conversations created directly inside any Harness app
 *   show up immediately even if never touched from ATP before. Falls back to saved ATP recents
 *   only when no live Harness catalog rows exist.
 */
export function mergeDefaultQuickRows(
  savedRows: Shortcut[],
  catalog: Catalog,
  recentLimit = 10,
  liveRows: Shortcut[] = [],
): { stars: Shortcut[]; recent: Shortcut[] } {
  const liveByKey = new Map<string, Shortcut>();
  for (const def of Object.values(catalog)) {
    for (const row of targets(def)) {
      liveByKey.set(targetKey(row), row);
    }
  }
  // Freshly fetched cross-harness rows take precedence over cached catalog snapshots
  for (const row of liveRows) {
    if (!isReal(row)) continue;
    const norm: Shortcut = { ...row, lastUsed: normalizeRecencyMs(row.lastUsed) };
    liveByKey.set(targetKey(norm), norm);
  }

  const stars = savedRows
    .filter((r) => r.starred)
    .map((r) => {
      const fresh = liveByKey.get(targetKey(r));
      return fresh ? { ...r, title: fresh.title, space: fresh.space } : r;
    });
  const starKeys = new Set(stars.map(targetKey));

  const savedByKey = new Map<string, Shortcut>();
  for (const row of savedRows) {
    savedByKey.set(targetKey(row), row);
  }

  const recentCandidates: Shortcut[] = [];
  if (liveByKey.size > 0) {
    for (const [k, live] of liveByKey.entries()) {
      if (starKeys.has(k)) continue;
      const saved = savedByKey.get(k);
      const harnessTs = normalizeRecencyMs(live.lastUsed);
      const effectiveTs = harnessTs > 0 ? harnessTs : normalizeRecencyMs(saved?.lastUsed);
      recentCandidates.push({
        ...live,
        alias: saved?.alias,
        lastUsed: effectiveTs,
      });
    }
  } else {
    for (const row of savedRows) {
      if (row.starred) continue;
      const k = targetKey(row);
      if (!starKeys.has(k) && normalizeRecencyMs(row.lastUsed) > 0) {
        recentCandidates.push({ ...row, lastUsed: normalizeRecencyMs(row.lastUsed) });
      }
    }
  }

  const recent = recentCandidates
    .sort((a, b) => b.lastUsed - a.lastUsed)
    .slice(0, Math.max(1, recentLimit));

  return { stars, recent };
}

export function describe(t: Target, def: HarnessMatrixDef): Shortcut {
  const ws = def.workspaces.find((w) => w.id === t.workspace);
  return {
    harness: t.harness,
    workspace: t.workspace,
    session: t.session,
    space: ws?.label || t.workspace,
    title: ws?.sessions.find((s) => s.id === t.session)?.label || (isReal(t) ? "未命名对话" : "新对话"),
    starred: false,
    lastUsed: 0,
  };
}

export type Action =
  | { type: "star" | "forget"; row: Shortcut }
  | { type: "use"; row: Shortcut; time: number }
  | { type: "alias" | "missing"; row: Shortcut; text: string }
  | { type: "move"; row: Shortcut; before: Shortcut };

export function changeRows(rows: Shortcut[], action: Action): Shortcut[] {
  const { row } = action;
  if (!isReal(row)) return rows;
  const found = rows.find((r) => sameTarget(r, row));
  const item = { ...(found || row), title: row.title, space: row.space };
  let list = rows.filter((r) => !sameTarget(r, row));
  if (action.type === "move") {
    const index = rows.findIndex((r) => sameTarget(r, action.before) && r.starred);
    if (index < 0 || !item.starred) return rows;
    list.splice(index, 0, item);
  } else if (action.type !== "forget") {
    switch (action.type) {
      case "star":
        item.starred = !item.starred;
        break;
      case "alias":
        item.alias = action.text.trim().slice(0, 40) || undefined;
        break;
      case "use":
        item.lastUsed = action.time;
        delete item.unavailable;
        break;
      case "missing":
        if (!found) return rows;
        item.unavailable = action.text || undefined;
        break;
    }
    if (found) list = rows.map((r) => (r === found ? item : r));
    else list.push(item);
  }
  return [
    ...list.filter((r) => r.starred),
    ...list
      .filter((r) => !r.starred && r.lastUsed > 0)
      .sort((a, b) => b.lastUsed - a.lastUsed)
      .slice(0, 24),
  ];
}

export function resolveExact(def: HarnessMatrixDef, t: Target): Shortcut | undefined {
  if (def.id !== t.harness || !isReal(t)) return;
  return targets(def).find((r) => sameTarget(r, t));
}

export function labelText(row: Shortcut) {
  return [row.alias, row.title, row.space, HARNESS_MATRIX[row.harness].name].filter(Boolean).join(" ");
}

export function matchRows(rows: Shortcut[], query: string, spell: Map<string, string>) {
  const terms = query.toLowerCase().trim().split(/\s+/);
  const score = (text: string, word: string) => {
    if (text.startsWith(word)) return 0;
    if (text.includes(word)) return 1;
    let i = 0;
    for (const c of text) if (word[i] === c && ++i === word.length) return 2;
    return Infinity;
  };
  return rows
    .map((row) => {
      const label = labelText(row);
      const source = (label + " " + (spell.get(label) || "")).toLowerCase();
      return { row, rank: terms.reduce((sum, w) => sum + score(source, w), 0) };
    })
    .filter((x) => Number.isFinite(x.rank))
    .sort((a, b) => a.rank - b.rank)
    .map((x) => x.row);
}

export function acceptedTarget(original: Target, current: Target, assigned?: string) {
  return sameTarget({ ...original, session: assigned || original.session }, current);
}

export interface SessionActivity {
  running: boolean;
  unread: boolean;
  approval?: boolean;
  local?: boolean;
}
export type ActivityMap = Record<string, SessionActivity>;
export function updateActivity(old: ActivityMap, key: string, next?: SessionActivity): ActivityMap {
  const prev = old[key];
  if (!next?.running && !next?.unread) {
    if (!prev) return old;
    const copy = { ...old };
    delete copy[key];
    return copy;
  }
  if (
    prev?.running === next.running &&
    prev.unread === next.unread &&
    prev.local === next.local &&
    prev.approval === next.approval
  )
    return old;
  return { ...old, [key]: next };
}

export function observeActivity(
  old: ActivityMap,
  key: string,
  selected: boolean,
  running: boolean,
  replied: boolean,
) {
  const prev = old[key];
  if (prev?.local && prev.running) return old;
  const unread = !selected && (!!prev?.unread || (!!prev?.running && !running && replied));
  return updateActivity(old, key, { running, unread });
}

export type Catalog = Record<CompanyHarnessId, HarnessMatrixDef>;
