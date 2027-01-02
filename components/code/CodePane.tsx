"use client";

// The code pane (SRV-08 /source): a file at a commit, highlighted, with line numbers. Only the rows in view (and 8 either
// side) are in the DOM, and only the pages around them are fetched, 400 lines or 64 KB at a time, at most two at once,
// 50 ms after the scroll settles; a request the reader scrolled away from is aborted. So a multi-megabyte file opens as
// fast as a small one. The text is repo content: it is rendered as React text, never as HTML, and never sent to Ask.
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { Copy, GitCompare } from "lucide-react";
import type { Repo, SymbolEntry } from "@/lib/api";
import { getSource, type RequestError } from "@/lib/api/client";
import { useRepos, useWsRead, wsRoute } from "@/lib/api/live";
import { Chunks, MAX_SHOWN, PAGE, absPath, lineAt, nextGap, pageFirst, pageOf, readRanges, scrollFor, scrollHeight, toChunk, type Chunk } from "@/lib/code/pages";
import type { State, Token } from "@/lib/code/highlight";
import "./code.css";

const ROW = 20;
const OVERSCAN = 8;
const IN_FLIGHT = 2;
const DEBOUNCE = 50;
/** The gutter and padding left of and right of the text, in px: with the widest line, the scroll width. */
const GUTTER = 56 + 8 + 12;

type Highlighter = typeof import("@/lib/code/highlight");

export interface CodePaneProps {
  ws: string;
  node: string;
  /** The file's path, as the map names it. */
  path: string;
  /** A sha, a date or "" for now: the map's own `at`, so the pane follows time travel. */
  at: string;
  /** The line to show and mark, from `#line=`. */
  line?: number;
  onLine?: (line: number) => void;
  onDiff?: () => void;
  /** The commit the pane resolved `at` to, once its first page arrives: later pages, and Changes, use it. */
  onResolved?: (sha: string) => void;
}

export default function CodePane({ ws, node, path, at, line, onLine, onDiff, onResolved }: CodePaneProps) {
  const key = `${ws}\u0000${node}\u0000${at}`;
  const chunks = useRef(new Chunks());
  // the sha `at` resolved to on the first page: every later page reads that one version
  const pinned = useRef<string | null>(null);
  // the line the pane marked itself (a click on its number): marking it doesn't scroll
  const ownLine = useRef<number | undefined>(undefined);
  const flying = useRef(new Map<number, { to: number; ctl: AbortController }>());
  const [total, setTotal] = useState<number | null>(null);
  const [error, setError] = useState<RequestError | null>(null);
  const [tick, setTick] = useState(0);
  const [top, setTop] = useState(0);
  const [settled, setSettled] = useState(0);
  const [height, setHeight] = useState(480);
  const [hl, setHl] = useState<Highlighter | null>(null);
  const [msg, setMsg] = useState("");
  const box = useRef<HTMLDivElement>(null);
  const repos = useRepos(ws).data as Repo[] | undefined;
  const symbols = useWsRead<SymbolEntry[]>(ws, `nodes/${encodeURIComponent(node)}/symbols`, { at: at || "now" }).data;

  // the highlighter is its own chunk, fetched once the pane is open
  useEffect(() => { let live = true; void import("@/lib/code/highlight").then((m) => { if (live) setHl(m); }); return () => { live = false; }; }, []);

  // a new file or commit starts empty, at its line
  useLayoutEffect(() => {
    for (const f of flying.current.values()) f.ctl.abort();
    flying.current.clear();
    chunks.current = new Chunks();
    pinned.current = null;
    ownLine.current = undefined;
    setTotal(null); setError(null); setTick((t) => t + 1);
    const el = box.current;
    if (el) { el.scrollTop = 0; setTop(0); setSettled(0); }
  }, [key]);

  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    const measure = () => setHeight(el.clientHeight || 480);
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
    // the box is unmounted while an error shows: a new one is measured when it comes back
  }, [error === null]); // eslint-disable-line react-hooks/exhaustive-deps

  // jump to #line once the file's length is known; not when the reader marked that line here
  useEffect(() => {
    const el = box.current;
    if (!el || !line || total === null || line === ownLine.current) return;
    el.scrollTop = scrollFor(Math.max(1, line - 3), el.clientHeight, total, ROW);
    setTop(el.scrollTop); setSettled(el.scrollTop);
  }, [line, total, key]);

  // scrolling renders at once; fetching waits for it to settle
  useEffect(() => { const t = setTimeout(() => setSettled(top), DEBOUNCE); return () => clearTimeout(t); }, [top]);

  const rows = Math.ceil(height / ROW);
  const n = total ?? 0;
  const first = lineAt(top, height, n, ROW);
  const last = Math.min(n, first + rows);

  const fetchRange = useCallback((a: number, b: number) => {
    const ctl = new AbortController();
    flying.current.set(a, { to: b, ctl });
    const of = key;
    // only this request's own entry: an aborted one may finish after a newer one for the same line started
    const done = () => { if (flying.current.get(a)?.ctl === ctl) flying.current.delete(a); };
    getSource(wsRoute(ws, "source")!, { node, commit: pinned.current ?? (at || "now"), lines: `${a}-${b}` }, ctl.signal).then(
      (p) => {
        done();
        if (of !== key) return;
        if (pinned.current === null && p.commit) { pinned.current = p.commit; onResolved?.(p.commit); }
        setTotal(p.total);
        if (p.window) chunks.current.put(toChunk(p.text, p.window, p.truncated));
        setTick((t) => t + 1);
      },
      (e: RequestError) => {
        done();
        if ((e as Error).name === "AbortError" || of !== key) return;
        setError(e);
      },
    );
  }, [ws, node, at, key, onResolved]);

  // what to fetch: the visible lines first, then a page either side while the pane's budget allows
  useEffect(() => {
    if (error) return;
    if (total === null) {
      if (!flying.current.size) { const a = pageFirst(pageOf(line ?? 1)); fetchRange(a, a + PAGE - 1); }
      return;
    }
    const f = lineAt(settled, height, total, ROW);
    const l = Math.min(total, f + rows);
    const ranges = readRanges(chunks.current, f, l, total);
    const [wa, wb] = chunks.current.keep;
    for (const [a, x] of flying.current) if (x.to < wa || a > wb) { x.ctl.abort(); flying.current.delete(a); }
    for (const [from, to] of ranges) {
      let at0 = from;
      while (flying.current.size < IN_FLIGHT) {
        const g = nextGap(chunks.current, at0, to, total);
        if (!g) break;
        const busy = [...flying.current].some(([a, x]) => g[0] >= a && g[0] <= x.to);
        if (!busy) fetchRange(g[0], g[1]);
        at0 = g[1] + 1;
      }
    }
  }, [settled, height, rows, total, tick, error, fetchRange, line]);

  // tokens per chunk, each starting in the state the chunk before it ends in (when that one is loaded)
  const memo = useRef(new Map<number, { from: string; tokens: Token[][]; end: State }>());
  useEffect(() => { memo.current.clear(); }, [key, hl]);
  const tokensOf = useCallback((c: Chunk, depth = 0): { tokens: Token[][]; end: State } | null => {
    if (!hl) return null;
    const prev = depth < 32 ? chunks.current.peek(c.start - 1) : undefined;
    const start = prev ? tokensOf(prev, depth + 1)?.end ?? null : null;
    const lang = hl.langOf(path);
    // the language is part of the key: the path can arrive after the first chunks (a #code= link, before the map's
    // file list loads), and those chunks are tokenized again once it does
    const from = `${lang ?? ""}\u0000${JSON.stringify(start)}`;
    const hit = memo.current.get(c.start);
    if (hit && hit.from === from) return hit;
    const r = hl.tokenizeLines(c.lines, lang, start);
    const v = { from, tokens: r.tokens, end: r.state };
    memo.current.set(c.start, v);
    if (memo.current.size > chunks.current.size + 64) for (const k of memo.current.keys()) if (!chunks.current.has(k)) memo.current.delete(k);
    return v;
  }, [hl, path]);

  const startRow = Math.max(1, first - OVERSCAN);
  const endRow = Math.min(n, last + OVERSCAN);
  const proportional = n * ROW > scrollHeight(n, ROW);
  const blockTop = proportional ? top - (first - startRow) * ROW : (startRow - 1) * ROW;
  const view = useMemo(() => {
    const out: { n: number; text?: string; tokens?: Token[]; cut: boolean }[] = [];
    for (let i = startRow; i <= endRow; i++) {
      const c = chunks.current.peek(i);
      if (!c) { out.push({ n: i, cut: false }); continue; }
      const text = c.lines[i - c.start];
      const tokens = text.length <= MAX_SHOWN ? tokensOf(c)?.tokens[i - c.start] : undefined;
      out.push({ n: i, text, tokens, cut: c.cut === i });
    }
    return out;
    // tick is a new chunk arriving
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [startRow, endRow, tick, tokensOf]);

  const copy = async (what: string) => {
    try { await navigator.clipboard.writeText(what); setMsg(`Copied ${what}`); }
    catch { setMsg("Clipboard access was refused. Select the path above to copy it."); }
  };
  const abs = absPath(path, repos ?? []);
  const mark = (l: number) => { ownLine.current = l; onLine?.(l); };
  const goto = (l: number) => {
    const el = box.current;
    if (!el || total === null) return;
    el.scrollTop = scrollFor(Math.max(1, l - 3), el.clientHeight, total, ROW);
    setTop(el.scrollTop);
    mark(l);
  };
  // the symbol list, built once per answer, not on every render
  const outline = useMemo(() => symbols?.slice(0, 500).map((s) => <option key={s.symbol.id} value={s.start_line}>{s.container ? `${s.container}.` : ""}{s.symbol.name} · line {s.start_line}</option>), [symbols]);
  // wide enough for the widest line loaded, so a long line scrolls sideways instead of being clipped
  const widest = chunks.current.widest;
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const el = box.current;
    if (!el || total === null) return;
    const step = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : e.key === "PageDown" ? rows - 2 : e.key === "PageUp" ? 2 - rows : 0;
    if (e.key === "Home") { e.preventDefault(); goto(1); return; }
    if (e.key === "End") { e.preventDefault(); goto(total); return; }
    if (!step) return;
    e.preventDefault();
    el.scrollTop = scrollFor(Math.max(1, first + step), el.clientHeight, total, ROW);
    setTop(el.scrollTop);
  };

  return (
    <div className="code-pane">
      <div className="code-tools">
        <span className="code-count">{total === null ? "Loading…" : `${total.toLocaleString()} ${total === 1 ? "line" : "lines"}`}</span>
        {symbols && symbols.length > 0 && (
          <label className="code-outline">
            <span className="code-sr">Go to symbol</span>
            <select value="" onChange={(e) => { if (e.target.value) goto(Number(e.target.value)); }}>
              <option value="">Go to symbol…</option>
              {outline}
            </select>
          </label>
        )}
        <button type="button" className="btn" onClick={() => void copy(abs)} title={abs}><Copy size={14} aria-hidden />Copy path</button>
        <button type="button" className="btn" onClick={() => void copy(`${abs}:${line ?? first}`)}>Copy path:line</button>
        {onDiff && <button type="button" className="btn" onClick={onDiff}><GitCompare size={14} aria-hidden />Changes</button>}
        <span className="code-msg" role="status" aria-live="polite">{msg}</span>
      </div>
      {error ? (
        <div className="code-error" role="alert"><b>{error.what}</b><p>{error.why}. {error.try_}.</p></div>
      ) : (
        <div ref={box} className="code-scroll" tabIndex={0} role="region" aria-label={`${path}, ${total ?? "loading"} lines`}
          onScroll={(e) => setTop(e.currentTarget.scrollTop)} onKeyDown={onKeyDown}>
          <div className="code-body" style={{ height: scrollHeight(n, ROW), width: widest ? `calc(${widest}ch + ${GUTTER}px)` : undefined }}>
            <div className="code-block" style={{ top: blockTop }}>
              {view.map((r) => (
                <div key={r.n} className={`code-row${r.n === line ? " is-on" : ""}${r.text === undefined ? " is-loading" : ""}`} style={{ height: ROW }}>
                  <button type="button" tabIndex={-1} className="code-num" onClick={() => mark(r.n)} aria-label={`Line ${r.n}`}>{r.n}</button>
                  <code className="code-text">
                    {r.text === undefined ? null : r.tokens ? r.tokens.map(([k, s], j) => (k ? <span key={j} className={`hl-${k}`}>{s}</span> : s))
                      : r.text.length > MAX_SHOWN ? <>{r.text.slice(0, MAX_SHOWN)}<span className="code-more"> … {(r.text.length - MAX_SHOWN).toLocaleString()} more characters</span></> : r.text}
                    {r.cut && <span className="code-more"> … the rest of this line is over 64 KB and isn&apos;t shown</span>}
                  </code>
                </div>
              ))}
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
