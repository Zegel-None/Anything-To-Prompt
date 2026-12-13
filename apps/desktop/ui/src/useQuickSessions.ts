import { createContext, useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { CommandSelection, ThemePolarity, SchemeId } from "./commandMatrix";
import {
  changeRows,
  describe,
  isReal,
  sameTarget,
  targetKey,
  targets,
  type Shortcut,
  type Action,
  type SessionActivity,
  type Catalog,
} from "./quickSessions";
import { quickSessionStore, type HarnessSyncPushPayload, toBackendHarness } from "./tauriBridge";

export function useQuickSessions(native: boolean, selection: CommandSelection, catalog: Catalog) {
  const [rows, setRows] = useState<Shortcut[]>([]);
  const [open, setOpen] = useState(false);
  const [ready, setReady] = useState(!native);
  const [problem, setProblem] = useState("");
  const readFailed = useRef(false);
  const [activity, setActivity] = useState<Record<string, SessionActivity>>({});
  const [local, setLocal] = useState<Record<string, SessionActivity>>({});
  const markLocal = useCallback((row: import("./quickSessions").Target, state?: SessionActivity) => {
    setLocal((old) => {
      const next = { ...old };
      if (state) next[targetKey(row)] = state;
      else delete next[targetKey(row)];
      return next;
    });
  }, []);
  const [previous, setPrevious] = useState<Shortcut>();
  const current = useMemo(() => describe(selection, catalog[selection.harness]), [catalog, selection]);
  const prior = useRef<Shortcut>(current);
  const data = useRef<Shortcut[]>([]);
  const queued = useRef<Action[]>([]);
  const loaded = useRef(!native);
  const writer = useRef(Promise.resolve());

  const persist = useCallback(
    (next: Shortcut[]) => {
      data.current = next;
      setRows(next);
      if (!native) return;
      writer.current = writer.current.then(async () => {
        const saved = await quickSessionStore(next);
        setProblem(saved ? "" : "未能保存快捷对话，本次更改仅在内存中生效");
      });
    },
    [native],
  );
  const change = useCallback(
    (a: Action) => {
      if (readFailed.current) return;
      if (!loaded.current) {
        queued.current.push(a);
        return;
      }
      persist(changeRows(data.current, a));
    },
    [persist],
  );

  useEffect(() => {
    if (!native) return;
    let alive = true;
    void quickSessionStore().then((saved) => {
      if (!alive) return;
      if (!saved) {
        readFailed.current = true;
        setProblem("读取快捷对话失败，已保留原文件");
        return;
      }
      loaded.current = true;
      setReady(true);
      data.current = saved;
      setRows(saved);
      if (queued.current.length) persist(queued.current.splice(0).reduce(changeRows, saved));
    });
    return () => {
      alive = false;
    };
  }, [native, persist]);

  useEffect(() => {
    if (!sameTarget(prior.current, current) && isReal(prior.current)) setPrevious(prior.current);
    prior.current = current;
    const key = targetKey(current);
    setActivity((old) => (old[key]?.unread ? { ...old, [key]: { ...old[key], unread: false } } : old));
  }, [current]);

  const observe = useCallback((p: HarnessSyncPushPayload, selected: CommandSelection) => {
    const matches = data.current.filter(
      (r) => toBackendHarness(r.harness) === p.harness && r.session === p.sessionId,
    );
    const target =
      matches.find((r) => r.workspace === p.workspaceId) ||
      (matches.length === 1 ? matches[0] : undefined);
    if (!target) return;
    const key = targetKey(target);
    setActivity((old) => {
      const running = !!p.running;
      const unread =
        !sameTarget(selected, target) &&
        (!!old[key]?.unread ||
          (!!old[key]?.running && !running && p.messages?.at(-1)?.role === "assistant"));
      if (old[key]?.running === running && old[key]?.unread === unread) return old;
      return { ...old, [key]: { running, unread } };
    });
  }, []);

  const saved = useMemo(() => {
    const live = new Map(
      Object.values(catalog)
        .flatMap(targets)
        .map((row) => [targetKey(row), row]),
    );
    return rows.map((r) => {
      const fresh = live.get(targetKey(r));
      return fresh ? { ...r, title: fresh.title, space: fresh.space } : r;
    });
  }, [catalog, rows]);
  return {
    open,
    setOpen,
    rows: saved,
    ready,
    problem,
    activity: { ...activity, ...local },
    markLocal,
    previous,
    current,
    change,
    observe,
    catalog,
  };
}

export type QuickModel = ReturnType<typeof useQuickSessions> & {
  busy: boolean;
  running: boolean;
  scheme: SchemeId;
  polarity: ThemePolarity;
  select: (row: Shortcut, send: boolean) => Promise<string | null>;
  create: () => void;
};
export const QuickContext = createContext<QuickModel | null>(null);
