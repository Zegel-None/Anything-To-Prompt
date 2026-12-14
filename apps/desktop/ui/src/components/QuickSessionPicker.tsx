import {
  useContext,
  useState,
  useEffect,
  useEffectEvent,
  useRef,
  useMemo,
  useLayoutEffect,
  type RefObject,
  type CSSProperties,
} from "react";
import { createPortal } from "react-dom";
import {
  ArrowUpRight,
  Check,
  ChevronDown,
  ChevronRight,
  GripVertical,
  MessageSquare,
  Pencil,
  Plus,
  Search,
  Star,
  X,
} from "lucide-react";
import { HARNESS_MATRIX, type CompanyHarnessId } from "../commandMatrix";
import {
  isReal,
  labelText,
  matchRows,
  mergeDefaultQuickRows,
  sameTarget,
  targetKey,
  targets,
  type Shortcut,
} from "../quickSessions";
import { QuickContext, type QuickModel } from "../useQuickSessions";
import { isTauriRuntime, loadHarnessLiveMatrix, spellSessionLabels } from "../tauriBridge";
import type { InlineCapsuleComposerHandle } from "./InlineCapsuleComposer";
import { CompanyLogo } from "./CompanyLogos";

export function FavoriteButton({ row }: { row: Shortcut }) {
  const q = useContext(QuickContext);
  if (!q || !isReal(row)) return null;
  const saved = q.rows.find((r) => sameTarget(r, row));
  const label = saved?.starred ? "取消收藏" : "收藏对话";
  return (
    <button
      type="button"
      disabled={!q.ready}
      aria-label={label}
      aria-pressed={!!saved?.starred}
      title={label}
      onClick={(e) => {
        e.stopPropagation();
        q.change({ type: "star", row: saved || row });
      }}
      className={
        "grid size-5 shrink-0 place-items-center rounded-md hover:bg-current/10 " +
        (saved?.starred
          ? "text-amber-500"
          : "opacity-35 hover:opacity-100 focus-visible:opacity-100 group-hover:opacity-80")
      }
    >
      <Star size={12} fill={saved?.starred ? "currentColor" : "none"} />
    </button>
  );
}

interface Props {
  editor: RefObject<InlineCapsuleComposerHandle | null>;
  vertical?: boolean;
  canSend: boolean;
  prepare: () => void;
  showAll: () => void;
}

export function QuickSessionPicker(props: Props) {
  const model = useContext(QuickContext);
  return model ? <Picker {...props} q={model} /> : null;
}

function Picker({ q, editor, canSend, prepare, showAll, vertical }: Props & { q: QuickModel }) {
  const anchor = useRef<HTMLButtonElement>(null);
  const popup = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const drag = useRef<Shortcut | null>(null);
  const [query, setQuery] = useState("");
  const [active, setActive] = useState(0);
  const aliasInput = useRef<HTMLInputElement>(null);
  const [editing, setEditing] = useState<Shortcut>();
  const [error, setError] = useState("");
  const [remote, setRemote] = useState<Shortcut[]>([]);
  const [loading, setLoading] = useState(false);
  const spell = useRef(new Map<string, string>());
  const [spellVersion, setSpellVersion] = useState(0);
  const spellQueue = useRef(Promise.resolve());
  const [pos, setPos] = useState<CSSProperties>({});
  const [narrow, setNarrow] = useState(false);
  const current = q.rows.find((r) => sameTarget(r, q.current)) || q.current;
  const { stars, recent } = useMemo(
    () => mergeDefaultQuickRows(q.rows, q.catalog, 12, remote),
    [q.rows, q.catalog, remote],
  );
  const searching = !!query.trim();
  const needsSpell = /[a-z]/i.test(query);
  const pool = useMemo(() => {
    const seen = new Set<string>();
    if (!searching) return [];
    const all = [...q.rows, ...Object.values(q.catalog).flatMap(targets), ...remote];
    return all.filter((r) => !seen.has(targetKey(r)) && seen.add(targetKey(r)));
  }, [searching, q.catalog, q.rows, remote]);
  const results = useMemo(
    () => (searching ? matchRows(pool, query, spell.current) : []),
    [searching, pool, query, spellVersion],
  );
  const list = searching ? results : [...stars, ...recent];
  const [visible, setVisible] = useState(50);
  const close = (focus = false) => {
    q.setOpen(false);
    if (focus) requestAnimationFrame(() => editor.current?.focus());
  };
  const open = () => {
    prepare();
    setError("");
    setActive(0);
    setEditing(undefined);
    setQuery("");
    setVisible(50);
    q.setOpen(true);
  };
  const choosing = useRef(false);
  const pick = async (row: Shortcut, send = false) => {
    if (choosing.current || q.busy) return;
    if (send && !canSend) return;
    const snapshot = send ? JSON.stringify(editor.current?.getSegments()) : "";
    choosing.current = true;
    try {
      const failure = await q.select(row, send);
      if (failure) {
        if (failure === "切换已取消") return;
        if (!q.open) open();
        setError(failure);
        return;
      }
      close(true);
      if (send && snapshot === JSON.stringify(editor.current?.getSegments())) editor.current?.submit();
    } finally {
      choosing.current = false;
    }
  };

  useEffect(() => {
    if (vertical || !anchor.current?.parentElement) return;
    const observer = new ResizeObserver(([entry]) => setNarrow(entry.contentRect.width < 510));
    observer.observe(anchor.current.parentElement);
    return () => observer.disconnect();
  }, [vertical]);

  useEffect(() => {
    if (!q.open || !isTauriRuntime()) return;
    let live = true;
    setLoading(true);
    const ids = Object.keys(HARNESS_MATRIX) as CompanyHarnessId[];
    void Promise.allSettled(
      ids.map(async (id) => targets((await loadHarnessLiveMatrix(id, true)).def)),
    ).then((results) => {
      if (!live) return;
      setRemote(results.flatMap((result) => (result.status === "fulfilled" ? result.value : [])));
      setLoading(false);
    });
    return () => {
      live = false;
    };
  }, [q.open]);

  useEffect(() => {
    if (!q.open || !needsSpell || !isTauriRuntime()) {
      // Never evict a searchable title while its results are visible.
      const cache = spell.current;
      while (cache.size > 8192) cache.delete(cache.keys().next().value!);
      return;
    }
    const labels = Array.from(new Set(pool.map(labelText).filter((s) => /[^\x00-\x7f]/.test(s))));
    let live = true;
    // Serialize overlapping catalog updates and recheck misses after the previous batch.
    spellQueue.current = spellQueue.current
      .then(async () => {
        if (!live) return;
        const cache = spell.current;
        const missing = labels.filter((label) => !cache.has(label));
        for (let i = 0; live && i < missing.length; i += 256) {
          const batch = missing.slice(i, i + 256);
          const pairs = await spellSessionLabels(batch);
          if (!pairs) break;
          pairs.forEach((pair, index) => cache.set(batch[index], pair.join(" ")));
        }
        if (live) setSpellVersion((v) => v + 1);
      })
      .catch(() => {
        /* Plain title and workspace search stay available. */
      });
    return () => {
      live = false;
    };
  }, [q.open, needsSpell, pool]);

  useLayoutEffect(() => {
    if (!q.open) return;
    const position = () => {
      const b = anchor.current?.getBoundingClientRect();
      if (!b) return;
      const width = Math.max(1, Math.min(276, innerWidth - 16));
      const shell = anchor.current?.closest('[data-atp-hit="window"]')?.getBoundingClientRect() || b;
      const side = vertical && Math.max(shell.left, innerWidth - shell.right) > width + 12;
      const x = side ? (shell.left > innerWidth / 2 ? shell.left - width - 8 : shell.right + 8) : b.left;
      const edge = vertical ? b : shell;
      const up = edge.top > innerHeight - edge.bottom;
      const available = side ? innerHeight - 20 : (up ? edge.top : innerHeight - edge.bottom) - 16;
      setPos({
        width,
        left: Math.min(Math.max(8, x), innerWidth - width - 8),
        maxHeight: Math.min(320, Math.max(1, available < 160 ? innerHeight - 16 : available)),
        ...(available < 160
          ? { top: 8, overflowY: "auto" as const }
          : side
            ? { top: Math.max(8, Math.min(b.top, innerHeight - 330)) }
            : up
              ? { bottom: innerHeight - edge.top + 5 }
              : { top: edge.bottom + 5 }),
      });
    };
    position();
    input.current?.focus();
    const outside = (e: PointerEvent) => {
      if (!popup.current?.contains(e.target as Node) && !anchor.current?.contains(e.target as Node))
        q.setOpen(false);
    };
    document.addEventListener("pointerdown", outside, true);
    window.addEventListener("resize", position);
    return () => {
      document.removeEventListener("pointerdown", outside, true);
      window.removeEventListener("resize", position);
    };
  }, [q.open, vertical]);

  const handleKey = useEffectEvent((e: KeyboardEvent) => {
    if (e.isComposing || e.repeat || e.ctrlKey || e.metaKey) return;
    const target = e.target as HTMLElement;
    if (q.open && e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      if (editing) {
        if (aliasInput.current) aliasInput.current.dataset.cancelled = "true";
        setEditing(undefined);
        input.current?.focus();
      } else close(true);
      return;
    }
    if (
      !e.altKey ||
      editing ||
      !target?.closest?.('[data-testid="inline-capsule-composer"],[data-quick-sessions]')
    )
      return;
    if (!q.open && e.key === "ArrowDown") {
      e.preventDefault();
      e.stopPropagation();
      open();
      return;
    }
    if (!/^[0-9]$/.test(e.key)) return;
    const row = e.key === "0" ? q.previous : stars[Number(e.key) - 1];
    if (row) {
      e.preventDefault();
      e.stopPropagation();
      void pick(row);
    }
  });
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => handleKey(e);
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, []);
  useEffect(() => {
    popup.current?.querySelector('[data-selected="true"]')?.scrollIntoView({ block: "nearest" });
  }, [active, q.open]);
  const light = q.polarity === "light";
  const color = light
    ? HARNESS_MATRIX[current.harness].accentLight
    : HARNESS_MATRIX[current.harness].accentDark;
  const heading = (title: string) => (
    <div className="px-2 pt-1 pb-0.5 text-[9.5px] font-semibold tracking-wider opacity-50">{title}</div>
  );
  const renderRow = (r: Shortcut, index: number) => {
    const key = targetKey(r),
      selected = sameTarget(r, current),
      status = q.activity[key],
      running = (selected && q.running) || status?.running;
    const title = r.alias || r.title;
    const hint =
      (status?.approval ? "待审批 · " : status?.unread ? "未读 · " : "") +
      (r.unavailable || HARNESS_MATRIX[r.harness].name + " · " + r.space);
    const moving = !searching && r.starred;
    return (
      <div
        key={key}
        data-selected={index === active}
        className="group flex min-h-8 shrink-0 items-center rounded-md px-1 py-0.5"
        style={{
          background: index === active ? "color-mix(in srgb, " + color + " 12%, transparent)" : undefined,
        }}
        onPointerMove={() => setActive(index)}
        onDragOver={(e) => {
          if (moving && drag.current) e.preventDefault();
        }}
        onDrop={(e) => {
          e.preventDefault();
          if (moving && drag.current) q.change({ type: "move", row: drag.current, before: r });
          drag.current = null;
        }}
      >
        {moving && (
          <span
            className="cursor-grab opacity-40"
            draggable
            title="拖动调整顺序"
            onDragEnd={() => {
              drag.current = null;
            }}
            onDragStart={(e) => {
              drag.current = r;
              e.dataTransfer.setData("text/plain", title);
              e.dataTransfer.effectAllowed = "move";
            }}
          >
            <GripVertical size={12} />
          </span>
        )}
        {editing && sameTarget(editing, r) ? (
          <input
            className="min-w-0 flex-1 rounded border border-current/20 p-1 text-xs"
            autoFocus
            aria-label="快捷名称"
            ref={aliasInput}
            defaultValue={r.alias || ""}
            placeholder="快捷名称，留空恢复原名"
            maxLength={40}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !e.nativeEvent.isComposing) {
                e.preventDefault();
                e.currentTarget.blur();
              }
            }}
            onBlur={(e) => {
              if (e.currentTarget.dataset.cancelled) return;
              q.change({ type: "alias", row: r, text: e.currentTarget.value });
              setEditing(undefined);
            }}
          />
        ) : (
          <button
            type="button"
            className="flex min-w-0 flex-1 items-center gap-1.5 px-1 py-0.5 text-left"
            disabled={q.busy}
            title={r.title + " · " + hint}
            onClick={() => void pick(r)}
            onContextMenu={(e) => {
              if (r.starred) {
                e.preventDefault();
                setEditing(r);
              }
            }}
          >
            <CompanyLogo id={r.harness} className="size-3.5 shrink-0" />
            <span className="min-w-0 flex-1 leading-tight">
              <span className="block truncate text-[11.5px] font-medium leading-[1.25]">{title}</span>
              <span className="block truncate text-[9.5px] leading-[1.2] opacity-55">{hint}</span>
            </span>
            {selected && <Check size={12} color={color} />}
            {(running || status?.unread) && (
              <span
                title={status?.unread ? "未读回复" : "运行中"}
                className={"size-1.5 rounded-full bg-blue-500 " + (running ? "animate-pulse" : "")}
              />
            )}
          </button>
        )}
        {moving && index < 9 && (
          <span className="px-0.5 text-[9.5px] opacity-40 group-hover:hidden group-focus-within:hidden">
            Alt {index + 1}
          </span>
        )}
        {r.starred && (
          <button
            type="button"
            className="hidden size-5 items-center justify-center opacity-65 group-hover:flex group-focus-within:flex"
            aria-label="设置快捷名称"
            title="设置快捷名称"
            onClick={() => setEditing(r)}
          >
            <Pencil size={11} />
          </button>
        )}
        <FavoriteButton row={r} />
        {r.unavailable ? (
          <button
            type="button"
            className="grid size-5 place-items-center"
            title="从快捷列表移除"
            onClick={() => q.change({ type: "forget", row: r })}
          >
            <X size={12} />
          </button>
        ) : (
          canSend &&
          !running && (
            <button
              type="button"
              aria-label={"发送到 " + title}
              title={"切换并发送到 " + title}
              disabled={q.busy}
              className="hidden size-5 items-center justify-center rounded-md group-hover:flex group-focus-within:flex hover:bg-current/10"
              onClick={() => void pick(r, true)}
            >
              <ArrowUpRight size={13} />
            </button>
          )
        )}
      </div>
    );
  };

  return (
    <>
      <button
        type="button"
        ref={anchor}
        aria-expanded={q.open}
        aria-label={"切换对话，当前" + (current.alias || current.title)}
        title={[current.alias, current.title, HARNESS_MATRIX[current.harness].name, current.space, "Alt + ↓"]
          .filter(Boolean)
          .join(" · ")}
        className="flex min-w-0 shrink items-center gap-1 rounded-lg px-1 py-1.5 text-xs hover:bg-current/10"
        style={{ maxWidth: vertical ? 160 : 124 }}
        onClick={() => (q.open ? close(true) : open())}
        onContextMenu={(e) => {
          e.preventDefault();
          open();
        }}
      >
        {narrow ? (
          <MessageSquare size={15} />
        ) : (
          <span className="truncate">{current.alias || current.title}</span>
        )}
        <ChevronDown className="shrink-0 opacity-55" size={12} />
      </button>
      {q.open &&
        createPortal(
          <div
            ref={popup}
            role="dialog"
            aria-label="快捷对话"
            data-atp-hit="popup"
            data-quick-sessions=""
            data-scheme={q.scheme}
            className={
              "pointer-events-auto fixed flex flex-col overflow-hidden border p-1 text-[11.5px] " +
              (light ? "atp-scroll-light" : "atp-scroll-dark")
            }
            style={{
              ...pos,
              zIndex: 2147483000,
              borderColor: light ? "#0002" : "#fff2",
              color: light ? "#1e293b" : "#e2e8f0",
              background:
                q.scheme === "liquid" ? (light ? "#ffffffed" : "#151923ed") : light ? "#fcfcfd" : "#191c22",
              backdropFilter: q.scheme === "liquid" ? "blur(26px)" : undefined,
              fontFamily: q.scheme === "terminal" ? "monospace" : undefined,
              borderRadius: q.scheme === "terminal" ? 4 : 12,
              boxShadow:
                q.scheme === "neumorphism"
                  ? "6px 8px 22px #0003, inset 1px 1px 1px #ffffff44"
                  : "0 12px 36px #0004",
            }}
          >
            <div className="flex items-center gap-1.5 border-b border-current/10 px-2 py-1.5">
              <Search size={13} className="shrink-0 opacity-50" />
              <input
                ref={input}
                value={query}
                onChange={(e) => {
                  setQuery(e.target.value);
                  setActive(0);
                  setVisible(50);
                }}
                placeholder="搜索对话、工作区或拼音"
                className="min-w-0 flex-1 bg-transparent text-[11.5px] outline-none"
                onKeyDown={(e) => {
                  if (e.nativeEvent.isComposing) return;
                  if (e.key === "Enter" && list[active]) {
                    e.preventDefault();
                    void pick(list[active]);
                  }
                  if (e.key === "ArrowDown" || e.key === "ArrowUp") {
                    e.preventDefault();
                    const next = Math.max(
                      0,
                      Math.min(list.length - 1, active + (e.key === "ArrowDown" ? 1 : -1)),
                    );
                    setActive(next);
                    setVisible((n) => Math.max(n, next + 1));
                  }
                }}
              />
              {isReal(current) && <FavoriteButton row={current} />}
              <button
                type="button"
                className="grid size-5 place-items-center rounded-md opacity-65 hover:bg-current/10 hover:opacity-100"
                title="关闭 (Esc)"
                onClick={() => close(true)}
              >
                <X size={13} />
              </button>
            </div>
            {(error || q.problem || q.busy) && (
              <div role="status" className="px-2 pt-1.5 text-[11px]">
                {error || q.problem || "正在确认目标对话…"}
              </div>
            )}
            <div
              className={
                "min-h-0 overflow-y-auto overscroll-contain py-0.5 pr-0.5 " +
                (light ? "atp-scroll-light" : "atp-scroll-dark")
              }
              onScroll={(e) => {
                const el = e.currentTarget;
                if (el.scrollHeight - el.scrollTop - el.clientHeight < 72) setVisible((n) => n + 50);
              }}
            >
              {searching ? (
                <>
                  {heading(loading ? "正在搜索…" : "搜索结果 · " + list.length)}
                  {results.slice(0, visible).map(renderRow)}
                </>
              ) : (
                <>
                  {stars.length > 0 && heading("收藏")}
                  {stars.map(renderRow)}
                  {recent.length > 0 && heading(stars.length > 0 ? "最近使用" : "最近对话")}
                  {recent.map((r, i) => renderRow(r, stars.length + i))}
                </>
              )}
              {!list.length && (
                <div className="px-3 py-4 text-center text-[11px] opacity-60">
                  {searching
                    ? loading
                      ? "正在读取对话目录…"
                      : "没有匹配的对话"
                    : "点星标收藏对话，发送后会在这里显示最近使用"}
                </div>
              )}
            </div>
            <div className="flex shrink-0 items-center justify-between border-t border-current/10 px-0.5 pt-0.5">
              <button
                type="button"
                className="flex items-center gap-1 rounded-md px-2 py-1 text-[11px] hover:bg-current/10"
                disabled={q.busy}
                onClick={() => {
                  close(true);
                  q.create();
                }}
              >
                <Plus size={12} />
                新建对话
              </button>
              <button
                type="button"
                className="flex items-center gap-0.5 rounded-md px-2 py-1 text-[11px] hover:bg-current/10"
                onClick={() => {
                  close();
                  showAll();
                }}
              >
                全部对话
                <ChevronRight size={12} />
              </button>
            </div>
          </div>,
          document.body,
        )}
    </>
  );
}
