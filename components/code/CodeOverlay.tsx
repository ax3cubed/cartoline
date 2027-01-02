"use client";

// The map's code overlay (SRV-08): the selected file's code or its changes, over the canvas and left of the sidebar, so
// the map stays visible beside it. Loaded with next/dynamic, so the map's own bundle doesn't carry it. It reads only
// the target and the map's `at`, never the graph, so it adds no work to a map frame. Esc closes it; the grip on its
// left edge resizes it, and the width is remembered on this machine. Below 1180 px wide it covers the whole canvas.
import { memo, useCallback, useEffect, useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import { X } from "lucide-react";
import type { CodeTarget } from "@/lib/code/target";
import CodePane from "./CodePane";
import DiffView, { saveMode, savedMode, type DiffMode } from "./DiffView";
import "./code.css";

const WIDTH_KEY = "cartoline:code-w";
const MIN_W = 360;

export interface CodeOverlayProps {
  ws: string;
  target: CodeTarget;
  /** The file's path, as the map names it. */
  path: string;
  /** The map's `at` ("" is now): the code pane follows time travel. */
  at: string;
  /** The map's commit, when it shows one: the default commit of a diff. */
  sha: string;
  onChange: (t: CodeTarget | null) => void;
  /** Move the map to a commit (the code pane then shows the file there). */
  onJump?: (sha: string) => void;
}

const SPLIT_W = 940;

function CodeOverlay({ ws, target, path, at, sha, onChange, onJump }: CodeOverlayProps) {
  const [width, setWidth] = useState(720);
  // the commit the code pane resolved the map's `at` to ("now" or a date): Changes shows that commit's diff
  const [resolved, setResolved] = useState<{ key: string; sha: string } | null>(null);
  const onResolved = useCallback((s: string) => setResolved({ key: `${target.node}\u0000${at}`, sha: s }), [target.node, at]);
  const [mode, setMode] = useState<DiffMode>("inline");
  const drag = useRef<{ x: number; w: number } | null>(null);
  const self = useRef<HTMLElement>(null);

  useEffect(() => {
    setMode(savedMode());
    try { const w = Number(localStorage.getItem(WIDTH_KEY)); if (w >= MIN_W) setWidth(w); } catch { /* storage unavailable */ }
  }, []);
  // focus moves in when the overlay opens, and back to where it was (View code, a search pick) when it closes
  useEffect(() => {
    const from = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    self.current?.focus({ preventScroll: true });
    return () => {
      const now = document.activeElement;
      if (from?.isConnected && (!now || now === document.body)) from.focus({ preventScroll: true });
    };
  }, []);

  const diffMode = target.dmode ?? mode;
  // split needs room (DiffView's SPLIT_MIN): the panel grows into the map for it, as far as the map allows, without
  // saving that width as the user's own
  useEffect(() => {
    if (target.kind !== "diff" || diffMode !== "split") return;
    const room = (self.current?.parentElement?.clientWidth ?? 0) - 48;
    setWidth((w) => (w < SPLIT_W && room > w ? Math.min(SPLIT_W, room) : w));
  }, [target.kind, diffMode]);
  const setDiffMode = (m: DiffMode) => { setMode(m); saveMode(m); onChange({ ...target, dmode: m }); };
  const onKeyDown = (e: KeyboardEvent) => {
    if (e.key !== "Escape") return;
    e.stopPropagation();
    onChange(null);
  };
  const down = (e: PointerEvent<HTMLDivElement>) => { e.currentTarget.setPointerCapture(e.pointerId); drag.current = { x: e.clientX, w: width }; };
  const move = (e: PointerEvent<HTMLDivElement>) => {
    const d = drag.current;
    if (!d) return;
    const max = (self.current?.parentElement?.clientWidth ?? 1600) - 48;
    setWidth(Math.max(MIN_W, Math.min(max, d.w + d.x - e.clientX)));
  };
  const up = () => { if (!drag.current) return; drag.current = null; try { localStorage.setItem(WIDTH_KEY, String(Math.round(width))); } catch { /* storage unavailable */ } };
  const gripKey = (e: KeyboardEvent<HTMLDivElement>) => {
    const k = e.key === "ArrowLeft" ? 40 : e.key === "ArrowRight" ? -40 : 0;
    if (k) { e.preventDefault(); setWidth((w) => Math.max(MIN_W, w + k)); }
  };
  const name = path.split("/").pop() ?? path;
  const here = resolved && resolved.key === `${target.node}\u0000${at}` ? resolved.sha : "";
  // the diff's commit: the one asked for, else the map's commit, else what its date or "now" resolved to, else the
  // date itself (the server resolves it the same way)
  const commit = target.dsha || sha || here || at || "now";

  return (
    <section ref={self} tabIndex={-1} className="code-overlay" style={{ width }} aria-label={`${target.kind === "code" ? "Code" : "Changes"} of ${name}`} onKeyDown={onKeyDown}>
      <div className="code-grip" role="separator" aria-orientation="vertical" aria-label="Resize the code panel" aria-valuenow={Math.round(width)} tabIndex={0}
        onPointerDown={down} onPointerMove={move} onPointerUp={up} onPointerCancel={up} onKeyDown={gripKey} />
      <div className="code-head">
        <h2 title={path}>{name}</h2>
        <p title={path}>{path.slice(0, Math.max(0, path.length - name.length - 1))}</p>
        <div className="lm-seg" role="group" aria-label="Show">
          <button type="button" aria-pressed={target.kind === "code"} onClick={() => onChange({ kind: "code", node: target.node })}>Code</button>
          <button type="button" aria-pressed={target.kind === "diff"} onClick={() => onChange({ kind: "diff", node: target.node, dsha: target.dsha })}>Changes</button>
        </div>
        <button type="button" className="btn" onClick={() => onChange(null)} aria-label="Close the code panel" title="Close (Esc)"><X size={14} aria-hidden /></button>
      </div>
      {target.kind === "code" ? (
        <CodePane ws={ws} node={target.node} path={path} at={at} line={target.line}
          onLine={(line) => onChange({ ...target, line })} onDiff={() => onChange({ kind: "diff", node: target.node, dsha: sha || here || undefined })}
          onResolved={onResolved} />
      ) : (
        <DiffView ws={ws} node={target.node} commit={commit} base={target.base} mode={diffMode} onMode={setDiffMode}
          onOpen={(c) => { if (c !== sha) onJump?.(c); onChange({ kind: "code", node: target.node }); }}
          onCommit={(s) => onChange({ ...target, dsha: s })} />
      )}
    </section>
  );
}

/** Memoized: the map re-renders on every hover, and the overlay's props don't change with it. */
export default memo(CodeOverlay);
