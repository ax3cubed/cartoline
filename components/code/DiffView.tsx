"use client";

// The diff view (SRV-08 /diff): a file at a commit against its first parent (or against `base`), inline or side by side.
// Both modes share one virtualiser: only the rows in view are in the DOM. The server sends at most 5,000 lines a page;
// the next page is asked for when the reader nears the end of the loaded ones. Unchanged lines between hunks are a gap
// row that opens 200 lines at a time, read through /source. What changed inside a changed line is marked for rows in
// view only. Paths and lines are repo text, rendered as text.
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { FileCode, X } from "lucide-react";
import type { CodeDiff } from "@/lib/api";
import { get, getSource, type RequestError } from "@/lib/api/client";
import { wsRoute } from "@/lib/api/live";
import { GAP_STEP, gapSize, inlineRows, openGap, splitRows, type Gap, type Line, type Row, type SplitRow } from "@/lib/code/diffRows";
import { intraline } from "@/lib/code/intraline";
import { lineAt, scrollHeight, shownWidth } from "@/lib/code/pages";
import "./code.css";

const ROW = 20;
const OVERSCAN = 8;
const NEAR_END = 40;
/** Below this width the split view falls back to inline. */
const SPLIT_MIN = 900;
const MODE_KEY = "cartoline:diff";
/** A side's numbers, sign and padding, in px: with the widest line, a side's scroll width. */
const SIDE = 56 + 14 + 20;

export type DiffMode = "inline" | "split";

/** The reader's default mode, remembered on this machine. */
export function savedMode(): DiffMode {
  try { return localStorage.getItem(MODE_KEY) === "split" ? "split" : "inline"; } catch { return "inline"; }
}
export function saveMode(m: DiffMode) {
  try { localStorage.setItem(MODE_KEY, m); } catch { /* storage unavailable */ }
}

const STATUS: Record<CodeDiff["status"], string> = {
  added: "Added", deleted: "Deleted", modified: "Modified", renamed: "Moved", unchanged: "Unchanged",
  binary: "Binary file changed", lfs: "Stored in Git LFS", too_large: "Too large to diff",
};

export interface DiffViewProps {
  ws: string;
  node: string;
  /** The commit the diff is of: the file there against its first parent. */
  commit: string;
  /** Compare against this commit instead of the first parent. */
  base?: string;
  mode: DiffMode;
  onMode: (m: DiffMode) => void;
  /** Open the file at a commit in the code pane. */
  onOpen?: (commit: string) => void;
  /** Show the diff of another commit (for an unchanged file, the one it last changed in). */
  onCommit?: (sha: string) => void;
  onClose?: () => void;
}

export default function DiffView({ ws, node, commit, base, mode, onMode, onOpen, onCommit, onClose }: DiffViewProps) {
  const key = `${ws}\u0000${node}\u0000${commit}\u0000${base ?? ""}`;
  const [d, setD] = useState<CodeDiff | null>(null);
  const [error, setError] = useState<RequestError | null>(null);
  const [loading, setLoading] = useState(false);
  const [opened, setOpened] = useState<{ from: number; lines: string[] }[]>([]);
  const [top, setTop] = useState(0);
  const [height, setHeight] = useState(480);
  const [width, setWidth] = useState(1200);
  const box = useRef<HTMLDivElement>(null);
  const current = useRef("");
  // the index generation the first page came from: a later page from another one (a sync moved "now", or rewrote
  // history) would join two different diffs, so the diff starts over instead
  const gen = useRef<number | null>(null);
  // the request in flight: a new file, commit or start-over aborts it, so a superseded diff stops on the server too
  const flying = useRef<AbortController | null>(null);

  const load = useCallback((cursor?: string | null) => {
    const of = key;
    setLoading(true);
    flying.current?.abort();
    const ctl = new AbortController();
    flying.current = ctl;
    get<CodeDiff>(wsRoute(ws, "diff")!, { node, commit, base, cursor }, { signal: ctl.signal }).then(
      (r) => {
        if (current.current !== of) return;
        if (cursor && gen.current !== null && r.generation !== gen.current) {
          gen.current = null;
          setD(null); setOpened([]);
          load();
          return;
        }
        if (!cursor) gen.current = r.generation;
        setD((prev) => (cursor && prev ? { ...r.data, hunks: [...prev.hunks, ...r.data.hunks] } : r.data));
        setLoading(false);
      },
      (e: RequestError) => { if ((e as Error).name !== "AbortError" && current.current === of) { setError(e); setLoading(false); } },
    );
    // load calls itself to start over; the latest one is always the same function for a key
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ws, node, commit, base, key]);

  useEffect(() => {
    current.current = key;
    setD(null); setError(null); setOpened([]); setTop(0);
    if (box.current) box.current.scrollTop = 0;
    load();
    return () => flying.current?.abort();
  }, [key, load]);

  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    const measure = () => { setHeight(el.clientHeight || 480); setWidth(el.clientWidth || 1200); };
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, [d !== null]);

  const whole = !!d && !d.next_cursor;
  const rows: Row[] = useMemo(() => {
    if (!d) return [];
    const totals = whole && d.old_total != null && d.new_total != null ? { old: d.old_total, new: d.new_total } : undefined;
    let r = inlineRows(d.hunks, totals);
    for (const o of opened) {
      const i = r.findIndex((x) => x.t === "gap" && x.oldFrom === o.from);
      if (i >= 0) r = openGap(r, i, o.lines);
    }
    return r;
  }, [d, whole, opened]);
  const split = mode === "split" && width >= SPLIT_MIN;
  // ponytail: split fits the panel and each side cuts its long lines (both sides must stay in view); Inline scrolls
  // sideways to show them whole. Per-side horizontal scroll if that proves too little.
  // the widest line loaded, so a long line scrolls sideways instead of being clipped. O(rows loaded), once a page
  const widest = useMemo(() => {
    let w = 0;
    for (const r of rows) if (r.t === "add" || r.t === "del" || r.t === "ctx") { const x = shownWidth(r.text); if (x > w) w = x; }
    return w;
  }, [rows]);
  const shown: (Row | SplitRow)[] = useMemo(() => (split ? splitRows(rows) : rows), [rows, split]);
  // a removed line and the added line beside it, for the marks inside them (inline mode)
  const partner = useMemo(() => {
    const m = new Map<number, number>();
    if (split) return m;
    for (let i = 0; i < rows.length;) {
      if (rows[i].t !== "del") { i++; continue; }
      let j = i;
      while (j < rows.length && rows[j].t === "del") j++;
      let k = j;
      while (k < rows.length && rows[k].t === "add") k++;
      for (let x = 0; x < Math.min(j - i, k - j); x++) { m.set(i + x, j + x); m.set(j + x, i + x); }
      i = k;
    }
    return m;
  }, [rows, split]);

  const n = shown.length;
  const first = lineAt(top, height, n, ROW);
  const startRow = Math.max(1, first - OVERSCAN);
  const endRow = Math.min(n, first + Math.ceil(height / ROW) + OVERSCAN);
  const proportional = n * ROW > scrollHeight(n, ROW);
  const blockTop = proportional ? top - (first - startRow) * ROW : (startRow - 1) * ROW;
  useEffect(() => { if (d?.next_cursor && !loading && endRow >= n - NEAR_END) load(d.next_cursor); }, [d, loading, endRow, n, load]);

  const sideCommit = d?.new?.commit.sha ?? d?.old?.commit.sha;
  const open = async (g: Gap) => {
    if (!sideCommit) return;
    const onNew = !!d?.new;
    const from = onNew ? g.newFrom : g.oldFrom;
    const to = Math.min(onNew ? g.newTo : g.oldTo, from + GAP_STEP - 1);
    try {
      const p = await getSource(wsRoute(ws, "source")!, { node, commit: sideCommit, lines: `${from}-${to}` });
      const lines = p.text.split("\n");
      if (p.window && lines.length > p.window[1] - p.window[0] + 1) lines.pop();
      setOpened((o) => [...o, { from: g.oldFrom, lines: lines.map((l) => l.replace(/\r$/, "")) }]);
    } catch (e) { setError(e as RequestError); }
  };

  if (error) return <div className="code-error" role="alert"><b>{error.what}</b><p>{error.why}. {error.try_}.</p></div>;
  if (!d) return <p className="lm-none" aria-busy="true">Loading the diff…</p>;
  const moved = d.old && d.new && d.old.path !== d.new.path;
  const title = moved ? `${d.old!.path} → ${d.new!.path}` : (d.new ?? d.old)?.path ?? "";
  const noHunks = ["binary", "lfs", "too_large", "unchanged"].includes(d.status) || (d.hunks.length === 0 && d.status === "renamed");

  return (
    <div className="diff">
      <div className="code-tools">
        <span className={`diff-status is-${d.status}`}>{STATUS[d.status]}{d.similarity != null && moved ? ` · ${d.similarity}% similar` : ""}</span>
        <span className="diff-path" title={title}>{title}</span>
        {!noHunks && <span className="diff-counts"><b className="diff-plus">+{d.added.toLocaleString()}</b> <b className="diff-minus">−{d.removed.toLocaleString()}</b></span>}
        <div className="lm-seg" role="group" aria-label="Diff layout">
          <button type="button" aria-pressed={mode === "inline"} onClick={() => onMode("inline")}>Inline</button>
          <button type="button" aria-pressed={mode === "split"} onClick={() => onMode("split")} title={width < SPLIT_MIN ? "Shown inline: the panel is too narrow to split" : undefined}>Split</button>
        </div>
        {mode === "split" && !split && <span className="code-msg" role="status">Too narrow to split: drag the panel wider, collapse a side panel or widen the window</span>}
        {onOpen && d.new && <button type="button" className="btn" onClick={() => onOpen(d.new!.commit.sha)}><FileCode size={14} aria-hidden />View file</button>}
        {onClose && <button type="button" className="btn" onClick={onClose} aria-label="Close the diff"><X size={14} aria-hidden /></button>}
      </div>
      {noHunks ? (
        <div className="code-error">
          {d.status === "unchanged" ? (
            <>
              <b>This file didn&apos;t change in this commit</b>
              {d.last_change && <p>It last changed in <code>{d.last_change.sha.slice(0, 7)}</code>. {onCommit && <button type="button" className="btn" onClick={() => onCommit(d.last_change!.sha)}>Show that change</button>}</p>}
            </>
          ) : d.status === "renamed" ? <><b>Moved without an edit</b><p>The content is the same at both paths.</p></>
            : d.status === "binary" ? <><b>Binary file changed</b><p>Only text files have a line diff.</p></>
              : d.status === "lfs" ? <><b>Stored in Git LFS</b><p>The repository holds a pointer, not the file.</p></>
                : <><b>Too large to diff</b><p>Files over 1 MB aren&apos;t diffed. Open the file in your editor.</p></>}
        </div>
      ) : (
        <div ref={box} className={`code-scroll diff-scroll${split ? " is-split" : ""}`} tabIndex={0} role="region" aria-label={`Diff of ${title}`}
          onScroll={(e) => setTop(e.currentTarget.scrollTop)}>
          <div className="code-body" style={{ height: scrollHeight(n, ROW), width: widest && !split ? `calc(${widest}ch + ${SIDE}px + 56px)` : undefined }}>
            <div className="code-block" style={{ top: blockTop }}>
              {shown.slice(startRow - 1, endRow).map((r, k) => {
                const i = startRow - 1 + k;
                if (r.t === "header") return <div key={i} className="diff-head" style={{ height: ROW }}>{r.text}{r.long && " · lines over 4 KB are cut"}{r.cut && " · this change goes on below"}</div>;
                if (r.t === "gap") return <div key={i} className="diff-gap" style={{ height: ROW }}><button type="button" onClick={() => void open(r)}>Show {Math.min(GAP_STEP, gapSize(r)).toLocaleString()} of {gapSize(r).toLocaleString()} unchanged lines</button></div>;
                if (r.t === "pair") return (
                  <div key={i} className="diff-row is-pair" style={{ height: ROW }}>
                    <Cell l={r.left} other={r.right} side="old" />
                    <Cell l={r.right} other={r.left} side="new" />
                  </div>
                );
                const p = partner.get(i);
                const other = p === undefined ? undefined : (rows[p] as Line);
                return <div key={i} className="diff-row" style={{ height: ROW }}><Cell l={r} other={other} side="both" /></div>;
              })}
            </div>
          </div>
        </div>
      )}
      {loading && d && <p className="lm-none" aria-busy="true">Loading more of the diff…</p>}
    </div>
  );
}

/** One line: its numbers, its sign, its text with the changed middle marked when it has a partner. */
function Cell({ l, other, side }: { l?: Line; other?: Line; side: "old" | "new" | "both" }) {
  if (!l) return <div className="diff-cell is-empty" />;
  const sign = l.t === "add" ? "+" : l.t === "del" ? "−" : " ";
  const mark = other && l.t !== "ctx" && other.t !== "ctx" ? intraline(l.t === "del" ? l.text : other.text, l.t === "del" ? other.text : l.text) : null;
  const range = mark ? (l.t === "del" ? mark.a : mark.b) : null;
  return (
    <div className={`diff-cell is-${l.t}`}>
      {side !== "new" && <span className="code-num">{l.old ?? ""}</span>}
      {side !== "old" && <span className="code-num">{l.new ?? ""}</span>}
      <span className="diff-sign" aria-hidden>{sign}</span>
      <code className="code-text">
        {range && range[1] > range[0] ? <>{l.text.slice(0, range[0])}<mark>{l.text.slice(range[0], range[1])}</mark>{l.text.slice(range[1])}</> : l.text}
      </code>
    </div>
  );
}
