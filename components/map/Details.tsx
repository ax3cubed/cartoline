"use client";

// FE-10: the selected node's details on the index. Header and figures from …/nodes/{id}, the links of the drawn
// slice (each opens the link inspector at file level), "Trace on the map" (…/reach), owners, renames and rewrites
// (G10) and symbols (G11). Names, paths and owners come from the repo: text only.
import { forwardRef, useState } from "react";
import { FileCode, Orbit, Route } from "lucide-react";
import type { FileVersion, GraphSlice, NodeDetail } from "@/lib/api";
import { nodeRoute, useWsRead } from "@/lib/api/live";
import { usePaged } from "@/lib/api/paged";
import History from "../timeline/History";
import LinkInspector from "./LinkInspector";
import SymbolView from "./SymbolView";
import { linked } from "./table";

const KIND: Record<string, string> = { service: "Service", module: "Module", file: "File" };

export interface DetailsProps {
  ws: string;
  /** The `at=` of the drawn slice ("" is now). */
  at: string;
  s: GraphSlice;
  i: number;
  name: (nodeId: string) => string;
  dateOf: (sha: string) => string | undefined;
  onPick: (i: number) => void;
  onOpenId: (nodeId: string) => void;
  onTrace: (nodeId: string) => void;
  /** Opens the node's focus view: the keyboard's way in on the WebGL map, whose canvas takes no focus. */
  onFocusView?: (nodeId: string) => void;
  onJump: (sha: string) => void;
  onClose: () => void;
  /** Open a file's code in the overlay (SRV-08). */
  onCode?: (nodeId: string) => void;
  /** Open a file's diff at a commit. */
  onDiff?: (nodeId: string, sha: string) => void;
  /** Move the map to a commit and open the file's code there. */
  onView?: (nodeId: string, sha: string) => void;
}

const Details = forwardRef<HTMLElement, DetailsProps>(function Details({ ws, at, s, i, name, dateOf, onPick, onOpenId, onTrace, onFocusView, onJump, onClose, onCode, onDiff, onView }, ref) {
  const id = s.nodes.id[i];
  const kind = s.nodes.kind[i];
  const [link, setLink] = useState<{ id: string; of: string } | null>(null);
  const [changesOpen, setChangesOpen] = useState(false);
  const d = useWsRead<NodeDetail>(ws, `nodes/${encodeURIComponent(id)}`, { at: at || "now" }).data;
  const links = linked(s, i);
  const linkOf = (a: number, b: number) => s.links.id[s.links.from.findIndex((f, j) => f === a && s.links.to[j] === b)];
  const file = kind === "file";
  const title = file ? s.nodes.name[i].split("/").pop() : s.nodes.name[i];
  const open = link && link.of === id ? link.id : null;

  return (
    <aside ref={ref} tabIndex={-1} className="lm-panel" aria-label={file ? "Selected file" : `Selected ${kind}`}>
      {open ? (
        <LinkInspector ws={ws} id={open} at={at} name={name} dateOf={dateOf} onBack={() => setLink(null)} onOpen={(n) => { setLink(null); onOpenId(n); }} />
      ) : (
        <>
          <h2>{title}</h2>
          <p className="lm-path">{file ? s.nodes.name[i] : d?.node.path || KIND[kind]}</p>
          {d?.summary && (
            <section className="lm-summary" aria-label="Summary">
              <p><span className="lm-ai-chip">Written by a model</span>{d.summary.stale && <span className="lm-ai-chip">Out of date</span>}</p>
              <p>{d.summary.text}</p>
              <p className="lm-path">{d.summary.model} · from {d.summary.input_count} {d.summary.input_count === 1 ? "file" : "files"} · {d.summary.written_at.slice(0, 10)}</p>
            </section>
          )}
          {d && (
            <dl className="lm-facts">
              <div><dt>Used by</dt><dd>{d.metrics.fan_in}</dd></div>
              <div><dt>Uses</dt><dd>{d.metrics.fan_out}</dd></div>
              <div><dt>Changed links, 90 days</dt><dd>{d.metrics.churn}</dd></div>
              {d.owners.length > 0 && <div className="is-wide"><dt>Owners</dt><dd>{d.owners.join(", ")}</dd></div>}
              {d.added && <div className="is-wide"><dt>First seen</dt><dd><code>{d.added.sha.slice(0, 7)}</code>{dateOf(d.added.sha) ? ` · ${dateOf(d.added.sha)}` : ""}</dd></div>}
            </dl>
          )}
          <List title={file ? "Imports" : "Uses"} ids={links.out} s={s} onPick={onPick} why={file ? (j) => setLink({ id: linkOf(i, j), of: id }) : undefined} />
          <List title={file ? "Imported by" : "Used by"} ids={links.in} s={s} onPick={onPick} why={file ? (j) => setLink({ id: linkOf(j, i), of: id }) : undefined} />
          <div className="lm-actions">
            {file && onCode && <button type="button" className="btn" onClick={() => onCode(id)}><FileCode size={14} aria-hidden /> View code</button>}
            {onFocusView && <button type="button" className="btn" onClick={() => onFocusView(id)}><Orbit size={14} aria-hidden /> Open focus view</button>}
            <button type="button" className="btn" onClick={() => onTrace(id)}><Route size={14} aria-hidden /> Trace on the map</button>
            <button type="button" className="btn" onClick={onClose}>Close</button>
          </div>
          <details className="lm-more">
            <summary>Renames and rewrites</summary>
            <History ws={ws} nodeId={id} kind={kind} dateOf={dateOf} onJump={onJump} />
          </details>
          {file && onDiff && (
            // React mounts a closed <details>' children: the list is read only once it is opened
            <details className="lm-more" onToggle={(e) => { if (e.currentTarget.open) setChangesOpen(true); }}>
              <summary>Changes</summary>
              {changesOpen && <Changes ws={ws} id={id} dateOf={dateOf} onDiff={(sha) => onDiff(id, sha)} onView={onView ? (sha) => onView(id, sha) : undefined} />}
            </details>
          )}
          {file && (
            <details className="lm-more">
              <summary>Symbols</summary>
              <SymbolView ws={ws} id={id} />
            </details>
          )}
        </>
      )}
    </aside>
  );
});
export default Details;

function List({ title, ids, s, onPick, why }: { title: string; ids: number[]; s: GraphSlice; onPick: (i: number) => void; why?: (i: number) => void }) {
  return (
    <section>
      <h3>{title} <span>{ids.length}</span></h3>
      {ids.length === 0 ? <p className="lm-none">None at this date.</p> : (
        <ul>{ids.map((i) => (
          <li key={i} className={why ? "has-why" : undefined}>
            <button type="button" onClick={() => onPick(i)}>{s.nodes.name[i]}</button>
            {why && <button type="button" className="lm-why" onClick={() => why(i)} aria-label={`Why this link: ${s.nodes.name[i]}`}>Why</button>}
          </li>
        ))}</ul>
      )}
    </section>
  );
}

const CHANGE: Record<FileVersion["change"], string> = { added: "Added", modified: "Changed", deleted: "Deleted", renamed: "Moved" };

/** The commits that changed a file, newest first (…/nodes/{id}/versions), 50 at a time. Summaries are repo text. */
function Changes({ ws, id, dateOf, onDiff, onView }: { ws: string; id: string; dateOf: (sha: string) => string | undefined; onDiff: (sha: string) => void; onView?: (sha: string) => void }) {
  const p = usePaged<FileVersion>(ws, nodeRoute(ws, id, "/versions"));
  if (p.error) return <p className="lm-none" role="alert">{p.error.what}.</p>;
  if (p.loading && !p.rows.length) return <p className="lm-none" aria-busy="true">Loading changes…</p>;
  if (!p.rows.length) return <p className="lm-none">No commits changed this file in the index.</p>;
  return (
    <>
      <ul className="lm-changes" aria-label="Commits that changed this file">
        {p.rows.map((v) => (
          <li key={v.commit.sha}>
            <span className="lm-change-head"><code>{v.commit.sha.slice(0, 7)}</code> {CHANGE[v.change]}{v.added != null && <> <b className="lm-plus">+{v.added}</b> <b className="lm-minus">−{v.removed}</b></>}{dateOf(v.commit.sha) ? ` · ${dateOf(v.commit.sha)}` : ""}</span>
            <span className="lm-change-msg" title={v.commit.message}>{v.commit.message}</span>
            {v.old_path && <span className="lm-path">from {v.old_path}</span>}
            <span className="lm-change-act">
              <button type="button" className="lm-why" onClick={() => onDiff(v.commit.sha)}>Diff</button>
              {onView && v.change !== "deleted" && <button type="button" className="lm-why" onClick={() => onView(v.commit.sha)}>View</button>}
            </span>
          </li>
        ))}
      </ul>
      {p.hasMore && <button type="button" className="btn" disabled={p.loadingMore} onClick={p.more}>{p.loadingMore ? "Loading…" : "Show older changes"}</button>}
    </>
  );
}
