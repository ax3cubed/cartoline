"use client";

// FE-08: the map in WebGL, sigma 4 over graphology, for workspaces past I1's 2,000 drawn elements (the SVG map in
// LiveMap stays below that). One graph per level of detail, swapped as the camera crosses board 00's zoom marks and
// kept for the last 3 levels visited; every level shares one bounding box, so a swap never moves the camera. The
// canvas is aria-hidden: the table (FE-12) is its accessible twin. sigma loads on first use, so pages without a map
// don't carry it.
//
// Readability at scale (20k files, 100k links): hovering or selecting a node lights its own lines and neighbours and
// fades the rest (neighbourhood.ts), through sigma's item state, so a hover touches O(deg) items and never rewrites the
// graph. Zoomed out, the links between two groups draw as one weighted line that splits as the camera zooms in
// (lod.ts). Node and edge styles hold no function values: a function makes sigma re-style every node on each hover
// and pan flag, which is the per-frame O(V) this file must not do.
import { useEffect, useRef, useState } from "react";
import type Graph from "graphology";
import type Sigma from "sigma";
import type { GraphSlice } from "@/lib/api";
import { motionReduced } from "@/lib/theme";
import { renderPng, type GLExport } from "./share";
import { posIn, sizeK, type Alt, type GLMode } from "./glModes";
import type { DomainMap } from "./domains";
import type { MapControls } from "./ModeMap";
import { HIDDEN_BELOW } from "./graphModel";
import { bundleBy, splitFor, SPLIT_AT, type LinkCols } from "./lod";
import { flips, focusSource, litOf, litOfSet, type EdgesOf, type Lit, type PeersOf } from "./neighbourhood";
import { bundleWidth, FILE_R, levelAfter, placed, placeOf, zoomOf, type DiffState, type Layout, type Level } from "./levels";

export interface GLLevel {
  slice: GraphSlice;
  /** Compare (I4): the state of each node and link. */
  diff?: { node: DiffState[]; link: DiffState[] };
  /** The service each node belongs to, for its hue; and the holder a file sits in, for a seat when it has none. */
  service: (i: number) => string;
  holder?: (i: number) => string;
  /** Side by side: nodes this pane leaves out. */
  hide?: boolean[];
  /** The 30-day highlight: links added in the 30 days up to the date shown. */
  recent?: boolean[];
  /** Its other half: links live at the window's start and gone at the date, over this level's nodes (recent.ts). */
  gone?: GraphSlice;
}

/** What is under the pointer. A bundle line carries its count and the two groups it joins, not a link id. */
export interface GLHover {
  kind: "node" | "edge";
  id: string;
  level: Level;
  x: number;
  y: number;
  /** `over`: the line holds links past the edge budget of a split level, so zooming in does not split it. */
  bundle?: { count: number; a: string; b: string; over?: boolean };
  /** A node whose lit links were cut at LIT_CAP: how many are lit of how many. */
  lit?: { shown: number; total: number };
}

export interface WebGLMapProps {
  /** Null while the data loads: sigma starts anyway, so the first level draws as soon as it arrives. */
  levels: Record<Level, GLLevel> | null;
  L: Layout | null;
  /** Hue of a service id (a CSS colour value or var()). */
  hue: (service: string) => string;
  /** The layout: Network is the index's own plane; the others come from `alt` (glModes.ts) and morph from it. */
  mode: GLMode;
  alt: Alt | null;
  /** Domains, for the bundles and names of "group by domain". */
  dm: DomainMap | null;
  group: boolean;
  /** The 30-day highlight is on. */
  recentOn: boolean;
  /** Links under HIDDEN_BELOW (0.30) are drawn too (DESIGN.md: hidden by default). */
  weak?: boolean;
  /** Nodes kept bright by a trace; the rest are dimmed. */
  trace?: Set<string> | null;
  sel: { level: Level; id: string } | null;
  onSelect: (s: { level: Level; id: string } | null) => void;
  onLevel: (l: Level) => void;
  /** Bumped to fly the camera to `sel`. A bump before sigma or the layout is ready flies once they are. */
  focus?: number;
  /** Filled with zoom, fit and fly-to once sigma is up (the keyboard's + and -, Cmd+K). */
  ctl?: MapControls;
  /** False while another view holds `ctl` (the focus view over the map); true again re-arms it. */
  armed?: boolean;
  /** Double click on a node: open its focus (ego) view. */
  onOpen?: (id: string, level: Level) => void;
  /** WebGL lost and not restored: the map offers the table. */
  onLost: (lost: boolean) => void;
  /** Side by side (I4): panes given one holder share one camera. */
  camera?: { cam?: unknown };
  /** FE-17: filled with a PNG renderer once sigma is up. */
  exporter?: GLExport;
  /** FE-17: a link's level; the camera moves to that level's resting zoom when `n` changes. */
  flyLevel?: { level: Level; n: number };
  /** Hover cards: the node or link under the pointer (page coordinates), or null once it leaves. */
  onHover?: (h: GLHover | null) => void;
  /** A line was clicked: its link id at this level (opens the link inspector). */
  onEdge?: (id: string, level: Level) => void;
  /** Right click, long press or the context key on a node. */
  onMenu?: (id: string, level: Level, at: { x: number; y: number }) => void;
  /** Clicking a "+N" module label or disc flies into it: the module id, at the file level. */
  onOpenGroup?: (id: string) => void;
}

/** At most this many files are drawn at once; past it, only the services in view contribute theirs (I1). */
const MAX_FILES = 10_000;
/** sigma's ratio for each level's resting zoom (fit is 50%; levels.ts). */
/** The morph between layouts, and the node count past which it snaps (a frame redraws every node). */
const MORPH_MS = 420;
const MAX_ANIMATED = 3000;
const RATIO: Record<Level, number> = { service: 1, module: 50 / 100, file: 50 / 220 };
/** Past MAX_FILES the file level keeps only what is in view: rebuilt once the camera rests this long, not per frame. */
const SETTLE_MS = 120;
/** The kept area reaches this far past each side of the viewport, so a short pan finds the files already there. */
const CULL_MARGIN = 0.25;
/** What a hover or selection leaves of everything else (DESIGN.md focus). */
const FADED = 0.05;
/** A pointer leaving a node waits this long before the map un-fades, so moving to a neighbour never flickers. */
const LEAVE_MS = 120;
/** Past this share of the drawn lines, the 30-day highlight softens: lime at 0.6 and normal width, not 0.9 and 1.5x. */
const RECENT_LOUD = 0.25;
/** The graphs kept, by level and what they were built from. */
const CACHE = 5;

type Css = (v: string) => string;
/** Tokens as rgb() strings: sigma takes colours, not var(). Read through a hidden element so any CSS colour works. */
const tokens = (): Css => {
  const cs = getComputedStyle(document.documentElement);
  let probe = document.getElementById("lm-gl-probe");
  if (!probe) {
    probe = document.createElement("i");
    probe.id = "lm-gl-probe";
    probe.style.display = "none";
    document.body.appendChild(probe);
  }
  const el = probe;
  const cache = new Map<string, string>();
  return (v) => {
    let c = cache.get(v);
    if (c === undefined) {
      el.style.color = "";
      el.style.color = v.startsWith("--") ? cs.getPropertyValue(v).trim() : v;
      c = getComputedStyle(el).color || "rgb(128, 128, 128)";
      cache.set(v, c);
    }
    return c;
  };
};
const alpha = (rgb: string, a: number) => rgb.replace(/^rgba?\(([^,]+),([^,]+),([^,)]+).*$/, `rgba($1,$2,$3,${a})`);

const DIFF: Record<DiffState, string> = { added: "--up", removed: "--down", changed: "--warn", unchanged: "--edge" };

// Sigma's graph space is y-up; the layout and the SVG map are y-down. Every y crosses here, so both maps agree.
const flipY = (y: number) => -y;
const flipBox = (b: Layout["box"]) => ({ x: b.x, y: [flipY(b.y[1]), flipY(b.y[0])] as [number, number] });

/** What a graph is built from besides its level: the layout mode, the domains, the modules opened in place. */
interface Ctx {
  mode: GLMode;
  alt: Alt | null;
  dm: DomainMap | null;
  /** Group by domain: bundles at service level and the domain names. */
  group: boolean;
  /** The 30-day highlight is on. */
  recentOn: boolean;
  /** Links under HIDDEN_BELOW are drawn. */
  weak: boolean;
  /** Links between groups draw one by one (zoomed in past the level's split mark), not as one line per pair. */
  split: boolean;
  /** Modules whose files are shown in place at module level ("+N"). */
  open: ReadonlySet<string>;
  /** The file level, for the "+N" counts and the files of opened modules. */
  files: GLLevel | null;
}

/** Nodes that are not data: the disc a node sits in, a domain's name, a module's "+N" button. */
const isSat = (id: string) => /^(ctx|dom|agg):/.test(id);
const CLEAR = "rgba(0,0,0,0)";

/** Every node's place and size under a mode (y flipped for sigma). Satellites ride with the nodes they belong to. */
function targets(g: Graph, L: Layout, c: Pick<Ctx, "alt">) {
  const out = new Map<string, { x: number; y: number; size: number }>();
  g.forEachNode((id, a) => {
    if (a.sat === "dom" || a.sat === "agg") return;
    const p = posIn(L, c.alt, a.ref ?? id, a.kind, { x: a.bx, y: a.by }, a.holder);
    out.set(id, { x: p.x, y: flipY(p.y), size: a.r0 * sizeK(c.alt, a.kind) });
  });
  g.forEachNode((id, a) => {
    if (a.sat === "agg") {
      const t = out.get(a.of);
      if (t) out.set(id, { x: t.x + t.size * 0.85, y: t.y + t.size * 0.85, size: Math.max(t.size * 0.3, a.r0 * 0.25) });
    } else if (a.sat === "dom") {
      const ms = (a.members as string[]).map((m) => out.get(m)).filter((x): x is { x: number; y: number; size: number } => !!x);
      if (ms.length) out.set(id, { x: ms.reduce((q, m) => q + m.x, 0) / ms.length, y: Math.max(...ms.map((m) => m.y + m.size)) + a.pad, size: 0.5 });
    }
  });
  return out;
}

function build(GraphCtor: typeof Graph, lv: GLLevel, level: Level, L: Layout, css: Css, hue: (s: string) => string, cull: ((x: number, y: number, r: number) => boolean) | null, c: Ctx) {
  const g = new GraphCtor({ type: "directed", multi: false, allowSelfLoops: false });
  const s = lv.slice, n = s.nodes;
  const lineW = level === "service" ? 0.35 : level === "module" ? 0.12 : 0.035;
  const where = (b: { x: number; y: number; r: number }, id: string, kind: string, holder?: string) => ({ ...posIn(L, c.alt, id, kind, b, holder), r: b.r });
  // context: the level above, as faint discs the nodes sit in
  if (level !== "service") {
    const seen = new Set<string>();
    for (let i = 0; i < n.id.length; i++) {
      const box = level === "module" ? lv.service(i) : lv.holder?.(i);
      if (!box || seen.has(box)) continue;
      seen.add(box);
      const d = L.modules.get(box) ?? L.services.get(box);
      if (!d) continue;
      const kind = L.modules.has(box) ? "module" : "service";
      const q = posIn(L, c.alt, box, kind, d);
      if (cull && !cull(q.x, q.y, d.r)) continue;
      g.addNode(`ctx:${box}`, { x: q.x, y: flipY(q.y), size: d.r * sizeK(c.alt, kind), color: alpha(css(hue(level === "module" ? box : lv.service(i))), 0.08), ring: 0, zIndex: 0, sat: "ctx", ctx: true, label: "", lv0: "hidden", kind, ref: box, bx: d.x, by: d.y, r0: d.r });
    }
  }
  // the top 12 by fan-in get a label
  const fanIn = new Array<number>(n.id.length).fill(0);
  s.links.to.forEach((t, j) => { fanIn[t] += s.links.weight[j]; });
  const top = new Set([...fanIn.keys()].sort((a, b) => fanIn[b] - fanIn[a] || a - b).slice(0, 12));
  let files = 0;
  const drawn = new Set<string>();
  /** Drawn, by node index: the link pass tests ends here instead of by string id. */
  const on = new Uint8Array(n.id.length);
  for (let i = 0; i < n.id.length; i++) {
    const kind = n.kind[i];
    const k = kind === "file" ? "file" : kind === "module" ? "module" : "service";
    // a node the index placed (I2) sits there; the layout seats the rest
    const base = placed(s, i) ? { x: n.x[i], y: n.y[i], r: kind === "file" ? FILE_R : n.size[i] } : placeOf(L, n.id[i], k, lv.holder?.(i));
    const p = where(base, n.id[i], k, lv.holder?.(i));
    if ((cull && !cull(p.x, p.y, p.r)) || lv.hide?.[i]) continue;
    if (kind === "file" && ++files > MAX_FILES) break;
    const st = lv.diff?.node[i];
    const hc = css(hue(lv.service(i)));
    const color = st === "removed" ? alpha(css("--down"), 0.55) : st === "unchanged" ? alpha(hc, 0.35) : st === "added" ? css("--up") : hc;
    const r0 = kind === "file" ? base.r : base.r * (level === "service" ? 0.5 : 0.6);
    const fill = kind === "file" ? color : alpha(color, kind === "service" ? 0.9 : 0.95);
    g.addNode(n.id[i], {
      x: p.x, y: flipY(p.y), size: r0 * sizeK(c.alt, k), color: fill,
      ring: kind === "file" ? 1 : 0, zIndex: 1, kind: k, bx: base.x, by: base.y, r0, holder: lv.holder?.(i),
      label: kind === "file" ? n.name[i].split("/").pop() : n.name[i], lv0: top.has(i) ? "visible" : "hidden", labelColor: css("--text"),
    });
    drawn.add(n.id[i]);
    on[i] = 1;
  }
  // domain names, at service level in the network layout (board 00); `lv0` follows the mode without a rebuild
  const doms: string[] = [];
  if (level === "service" && c.dm) {
    for (const d of c.dm.domains) {
      const members = d.services.filter((x) => g.hasNode(x));
      if (!members.length || (c.dm.domains.length < 2 && d.id === "workspace")) continue;
      g.addNode(`dom:${d.id}`, { x: 0, y: 0, size: 0.5, color: CLEAR, ring: 0, zIndex: 0, sat: "dom", label: d.id.toUpperCase(), labelColor: css(hue(d.services[0])), members, pad: (L.box.y[1] - L.box.y[0]) * 0.03, kind: "dom", lv0: domLabel(c) });
      doms.push(`dom:${d.id}`);
    }
  }
  const eid = (j: number) => s.links.id[j];
  const addEdge = (key: string, a: string, b: string, o: { size: number; color: string; dotted: boolean; dashed?: boolean; lvl?: Level; recent?: boolean; gone?: boolean; count?: number; ga?: string; gb?: string; over?: boolean }) => {
    if (!g.hasNode(a) || !g.hasNode(b) || g.hasEdge(a, b)) return false;
    g.addDirectedEdgeWithKey(key, a, b, {
      size: o.size, color: o.color, lvl: o.lvl, recent: o.recent, gone: o.gone, count: o.count, ga: o.ga, gb: o.gb, over: o.over,
      // DESIGN.md link encoding: exact solid, likely dotted, guessed fainter dotted; removed (compare, 30 days) dashed
      dash: o.dashed ? 6 : o.dotted ? 2 : 1e5, gap: o.dashed ? 4 : o.dotted ? 3 : 1, // solid: one dash longer than any line
    });
    return true;
  };
  // DESIGN.md: links under 0.30 are hidden unless weak links are shown; a line needs both its ends drawn
  const keep = (j: number) => on[s.links.from[j]] === 1 && on[s.links.to[j]] === 1 && (c.weak || s.links.score[j] >= HIDDEN_BELOW);
  const fresh = (j: number) => c.recentOn && !lv.diff && !!lv.recent?.[j];
  // the groups links bundle between: domains at service level (group by domain, between their hubs), and zoomed out
  // past the split mark, services at module level and modules at file level (between the discs drawn for them)
  // past the split mark the level's groups still take the lines over the edge budget, so none vanish uncounted
  let groupOf: ((i: number) => string | undefined) | null = null, endOf: (grp: string) => string | undefined = (grp) => `ctx:${grp}`;
  let foldOf: ((i: number) => string | undefined) | undefined;
  if (level === "service") {
    const dm = c.group ? c.dm : null;
    if (dm) { groupOf = (i) => { const d = dm.domainOf(n.id[i]); return d && dm.hub(d.id) ? d.id : undefined; }; endOf = (grp) => dm.hub(grp); }
  } else {
    const lg = level === "module" ? (i: number) => lv.service(i) || undefined : (i: number) => lv.holder?.(i) || undefined;
    if (c.split) foldOf = lg; else groupOf = lg;
  }
  const B = bundleBy(s.links as LinkCols, n.id.length, groupOf ?? (() => undefined), { keep, recent: fresh, foldOf });
  // DESIGN.md: added in the last 30 days is lime. When recent lines are a large share of what is drawn (a busy month,
  // a young repository) the loud lime turns the map into one green mass, so past RECENT_LOUD it softens. O(E).
  let recentN = 0;
  for (const j of B.fine) if (fresh(j)) recentN++;
  for (const x of B.bundles) if (x.recent) recentN++;
  const loud = recentN <= (B.fine.length + B.bundles.length) * RECENT_LOUD;
  const lime = alpha(css("--up"), loud ? 0.9 : 0.6), limeW = loud ? 1.5 : 1;
  for (const j of B.fine) {
    const st = lv.diff?.link[j];
    const lvl = s.links.level[j];
    const fr = fresh(j);
    const ec = fr ? lime : alpha(css(st ? DIFF[st] : "--edge"), st === "unchanged" ? 0.25 : lvl === "guessed" ? 0.35 : 0.6);
    addEdge(eid(j), n.id[s.links.from[j]], n.id[s.links.to[j]], { size: bundleWidth(s.links.weight[j], lineW) * (fr ? limeW : 1), color: ec, dotted: lvl !== "exact", dashed: st === "removed", recent: fr });
  }
  // a bundle: one line per ordered pair of groups, its width by count; in compare it takes its links' state when
  // they agree, else reads as changed
  // keyed by the interned group indices, never by names: a directory may be called "x>y", and two pairs must never
  // share a key
  const keys: string[] = [];
  const pairs = new Set<number>();
  const G = B.groups.length;
  B.bundles.forEach((x, k) => {
    const ga = B.groups[x.ga], gb = B.groups[x.gb];
    const key = `${level === "service" ? "bundle" : "lod"}:${x.ga}:${x.gb}`;
    keys[k] = key;
    const a = endOf(ga), b = endOf(gb);
    if (!a || !b) return;
    let st: DiffState | undefined;
    if (lv.diff) { st = lv.diff.link[x.js[0]]; for (const j of x.js) if (lv.diff.link[j] !== st) { st = "changed"; break; } }
    const ec = st ? alpha(css(DIFF[st]), st === "unchanged" ? 0.25 : 0.6) : x.recent ? lime : alpha(css("--edge"), x.best === "guessed" ? 0.35 : 0.6);
    if (addEdge(key, a, b, { size: bundleWidth(x.w, lineW), color: ec, dotted: x.best !== "exact", dashed: st === "removed", recent: x.recent, count: x.count, ga, gb, over: !groupOf })) pairs.add(x.ga * G + x.gb);
  });
  // hovering a node lights the bundles it stands behind: node id -> bundle line keys, O(links bundled)
  const via = new Map<string, string[]>();
  for (const [i, ks] of B.via) {
    if (on[i] !== 1) continue;
    const es = ks.map((k) => keys[k]).filter((e) => g.hasEdge(e));
    if (es.length) via.set(n.id[i], es);
  }
  // links drawn as no line of their own (bundled, or past the budget): hovering a node still lights the nodes at their
  // other ends. A CSR index over node indices, built on the first hover of this graph, O(n + links) once, no strings.
  const undrawn = (cb: (j: number) => void) => { for (const x of B.bundles) for (const j of x.js) cb(j); for (const j of B.rest) cb(j); };
  let csr: { off: Int32Array; adj: Int32Array } | null = null;
  const index = new Map<string, number>();
  const peers: PeersOf = (id, cb) => {
    if (!csr) {
      const N = n.id.length, off = new Int32Array(N + 1);
      undrawn((j) => { off[s.links.from[j] + 1]++; off[s.links.to[j] + 1]++; });
      for (let i = 0; i < N; i++) off[i + 1] += off[i];
      const adj = new Int32Array(off[N]), at = off.slice(0, N);
      undrawn((j) => { const a = s.links.from[j], b = s.links.to[j]; adj[at[a]++] = b; adj[at[b]++] = a; });
      for (let i = 0; i < N; i++) if (on[i] === 1) index.set(n.id[i], i);
      csr = { off, adj };
    }
    const i = index.get(id);
    if (i === undefined) return;
    for (let t = csr.off[i]; t < csr.off[i + 1]; t++) if (on[csr.adj[t]] === 1) cb(n.id[csr.adj[t]]);
  };
  const gix = new Map(B.groups.map((x, k) => [x, k] as const));
  // removed in the window: a coral ghost, dashed, where no live line joins the two nodes (or their groups)
  if (c.recentOn && lv.gone && !lv.diff) {
    const gs = lv.gone; // over this level's nodes, so its indices are this slice's
    for (let j = 0; j < gs.links.id.length; j++) {
      const fa = gs.links.from[j], fb = gs.links.to[j];
      if (on[fa] !== 1 || on[fb] !== 1 || (!c.weak && gs.links.score[j] < HIDDEN_BELOW)) continue;
      // only the level's own bundles stand for a pair; past the split a ghost draws even where overflow folded
      const ga = gix.get(groupOf?.(fa) ?? ""), gb = gix.get(groupOf?.(fb) ?? "");
      if (ga !== undefined && gb !== undefined && ga !== gb && pairs.has(ga * G + gb)) continue;
      addEdge(`gone:${gs.links.id[j]}`, gs.nodes.id[fa], gs.nodes.id[fb], { size: bundleWidth(gs.links.weight[j], lineW), color: alpha(css("--down"), 0.6), dotted: false, dashed: true, gone: true });
    }
  }
  // "+N" on a module (board 03): its files, one press away, in place
  if (level === "module" && c.files) {
    const f = c.files, fs = f.slice;
    const count = new Map<string, number>();
    for (let i = 0; i < fs.nodes.id.length; i++) { const h = f.holder?.(i); if (h && drawn.has(h) && !f.hide?.[i]) count.set(h, (count.get(h) ?? 0) + 1); }
    for (const [id, k] of count) {
      const m = g.getNodeAttributes(id);
      if (m.kind !== "module") continue;
      const open = c.open.has(id);
      g.addNode(`agg:${id}`, { x: m.x, y: m.y, size: 1, color: alpha(css("--text"), 0.5), ring: 1, zIndex: 3, sat: "agg", of: id, kind: "agg", r0: m.r0, label: open ? "−" : `+${k}`, labelColor: css("--text"), agg: k, lv0: "visible" });
    }
    if (c.open.size) {
      const placedIn = new Map<number, string>();
      let shown = 0;
      for (let i = 0; i < fs.nodes.id.length && shown < MAX_FILES; i++) {
        const h = f.holder?.(i);
        if (!h || !c.open.has(h) || !drawn.has(h) || f.hide?.[i]) continue;
        const base = placed(fs, i) ? { x: fs.nodes.x[i], y: fs.nodes.y[i], r: FILE_R } : placeOf(L, fs.nodes.id[i], "file", h);
        const p = where(base, fs.nodes.id[i], "file", h);
        // drawn in the text colour: the module under them is the same hue, and a ring of it would not show
        const col = css("--text");
        const id = fs.nodes.id[i];
        if (g.hasNode(id)) continue;
        g.addNode(id, { x: p.x, y: flipY(p.y), size: base.r * 1.5, color: col, ring: 1, zIndex: 2, kind: "file", bx: base.x, by: base.y, r0: base.r * 1.5, holder: h, lvl: "file", label: fs.nodes.name[i].split("/").pop(), labelColor: css("--text"), lv0: "hidden" });
        placedIn.set(i, h);
        shown++;
      }
      // the lines of opened files: to each other, and to the module that holds the other end
      const end = (i: number) => (placedIn.has(i) ? fs.nodes.id[i] : f.holder?.(i) ?? "");
      for (let j = 0; j < fs.links.id.length; j++) {
        const fa = fs.links.from[j], fb = fs.links.to[j];
        if (!placedIn.has(fa) && !placedIn.has(fb)) continue;
        const a = end(fa), b = end(fb);
        if (!a || !b || a === b) continue;
        const both = placedIn.has(fa) && placedIn.has(fb);
        addEdge(both ? fs.links.id[j] : `o:${a}>${b}`, a, b, { size: bundleWidth(fs.links.weight[j], 0.06), color: alpha(css("--edge"), 0.5), dotted: fs.links.level[j] !== "exact", lvl: both ? "file" : undefined });
      }
    }
  }
  // satellites take their places from the nodes they belong to
  for (const [id, t] of targets(g, L, c)) g.mergeNodeAttributes(id, { x: t.x, y: t.y, size: t.size });
  // what the budget left undrawn, for the badge: the map never hides links without saying how many
  return Object.assign(g, { _via: via, _doms: doms, _peers: peers, _hidden: B.dropped }) as Tag;
}

/** A built graph and what the map keeps on it: what it was built from, its bundles by node, its domain names. */
type Tag = Graph & { _of?: unknown; _dm?: unknown; _mode?: GLMode; _alt?: unknown; _via?: Map<string, string[]>; _doms?: string[]; _peers?: PeersOf; _hidden?: number };

/** Domain names show in the network layout with grouping on. */
const domLabel = (c: Pick<Ctx, "mode" | "group">) => (c.mode === "network" && c.group ? "visible" : "hidden");


/** sigma, graphology and sigma's programs, fetched once. LiveMap starts this when the workspace is big enough. */
let libs: Promise<[typeof import("sigma"), typeof import("graphology"), typeof import("sigma/rendering")]> | null = null;
export const loadLibs = () => (libs ??= Promise.all([import("sigma"), import("graphology"), import("sigma/rendering")]));

/** What the map keeps between renders, outside React: a hover or a camera frame never re-renders the page. */
/** sigma with the map's own item state: `faded` (outside what is lit) and `near` (a neighbour of the focus). */
type Sg = Sigma<Record<string, unknown>, Record<string, unknown>, Record<string, unknown>, { faded: boolean; near: boolean }, { faded: boolean }>;

interface St {
  sigma: Sg;
  Graph: typeof Graph;
  level: Level;
  /** The level draws its links one by one (zoomed past its split mark). */
  split: boolean;
  /** The drawn graph keeps only what is in view, so it is rebuilt when the camera rests. */
  culled: boolean;
  cache: Map<string, Graph>;
  css: Css;
  open: Set<string>;
  anim: number;
  settle: number;
  leave: number;
  /** The node under the pointer, the one with the halo, and what is lit on which graph. */
  hover: string | null;
  hl: string | null;
  lit: Lit | null;
  litG: Graph | null;
  emph: () => void;
  flyTo: (id: string, level?: Level) => void;
}

export default function WebGLMap(p: WebGLMapProps) {
  const box = useRef<HTMLDivElement>(null);
  const zoomEl = useRef<HTMLSpanElement>(null);
  const hiddenEl = useRef<HTMLSpanElement>(null);
  const S = useRef<St | null>(null);
  const props = useRef(p);
  props.current = p;
  const [ready, setReady] = useState(0);
  const [failed, setFailed] = useState(false);

  // one sigma per mount
  useEffect(() => {
    let dead = false;
    let sigma: Sigma | null = null;
    (async () => {
      const [{ default: SigmaCtor }, { default: GraphCtor }, R] = await loadLibs();
      if (dead || !box.current) return;
      // Files are rings: a fragment layer that keeps the outer band of the disc (DESIGN.md: hollow for files).
      const ring = {
        name: "ring",
        uniforms: [],
        attributes: [{ name: "fillColor", size: 4 as const, type: WebGL2RenderingContext.UNSIGNED_BYTE, normalized: true, source: "color" }, { name: "ring", size: 1 as const, type: WebGL2RenderingContext.FLOAT, source: "ring" }],
        glsl: `
vec4 layer_ring(vec4 v_fillColor, float v_ring) {
  float w = max(1.5 * context.pixelToUV, 0.22 * context.shapeSize);
  float band = smoothstep(-w - context.aaWidth, -w, context.sdf);
  return vec4(v_fillColor.rgb, v_fillColor.a * mix(1.0, band, v_ring));
}`,
      };
      const css = tokens();
      // FE-19: on touch there is no hover, so labels come from the top level and the selection only
      const touch = window.matchMedia("(hover: none)").matches;
      const fade = { whenState: "faded", then: FADED, else: 1 };
      try {
        sigma = new SigmaCtor(new GraphCtor(), box.current, {
          primitives: {
            nodes: {
              shapes: [R.sdfCircle()], variables: { ring: { type: "number", default: 0 } }, layers: [ring],
              label: { font: { family: getComputedStyle(document.body).fontFamily, weight: "600", size: 12 }, margin: 6 },
            },
            edges: { variables: { dash: { type: "number", default: 1 }, gap: { type: "number", default: 0 } }, layers: [R.layerDashed({ dashSize: { attribute: "dash", default: 1, mode: "pixels" }, gapSize: { attribute: "gap", default: 1, mode: "pixels" }, align: 0 })] },
          },
          // Emphasis is item state: a hover flips O(deg) items and sigma re-styles only those.
          customNodeState: { faded: false, near: false },
          customEdgeState: { faded: false },
          styles: {
            // Rules apply in order and the last one wins. No value here may be a function: that makes sigma classify
            // the styles as graph-state and re-style every node on each hover and pan (asserted below in development).
            nodes: [
              {
                x: { attribute: "x" }, y: { attribute: "y" }, size: { attribute: "size" }, color: { attribute: "color" },
                ring: { attribute: "ring", defaultValue: 0 }, zIndex: { attribute: "zIndex", defaultValue: 1 }, opacity: fade,
                label: { attribute: "label" }, labelColor: { attribute: "labelColor" }, labelSize: 12,
                // what the node shows on its own: the top 12 and the "+N" buttons; domain names by mode; discs never
                labelVisibility: { attribute: "lv0", defaultValue: "hidden" },
                // DESIGN.md focus: the selected node gets a soft accent halo
                backdropVisibility: { whenState: "isHighlighted", then: "visible", else: "hidden" },
                backdropColor: alpha(css("--accent"), 0.18), backdropShadowColor: alpha(css("--accent"), 0.6), backdropShadowBlur: 14, backdropPadding: 4,
                cursor: "pointer",
              },
              { whenState: "near", then: { labelVisibility: "auto" } },
              ...(touch ? [] : [{ whenState: "isHovered", then: { labelVisibility: "visible" } }]),
              { whenState: "isHighlighted", then: { labelVisibility: "visible" } },
              { whenState: "faded", then: { labelVisibility: "hidden" } },
            ],
            edges: { size: { attribute: "size" }, color: { attribute: "color" }, dash: { attribute: "dash", defaultValue: 1 }, gap: { attribute: "gap", defaultValue: 0 }, opacity: fade },
          },
          settings: {
            itemSizesReference: "positions", autoRescale: "once", zoomToSizeRatioFunction: (r: number) => r,
            renderEdgeLabels: false, hideEdgesOnMove: false, minEdgeThickness: 0.6, labelRenderedSizeThreshold: 0,
            minCameraRatio: 0.02, maxCameraRatio: 3, stagePadding: 24, enableEdgeEvents: true,
          },
        } as never);
      } catch {
        props.current.onLost(true);
        setFailed(true);
        return;
      }
      if (process.env.NODE_ENV !== "production") {
        const dep = (sigma as unknown as { internals?: { nodeStyleAnalysis?: { dependency?: string } } }).internals?.nodeStyleAnalysis?.dependency;
        console.assert(dep !== "graph-state", "WebGLMap: a function-valued node style makes every hover and pan re-style the whole graph");
      }
      const { L, camera } = props.current;
      if (L) sigma.setCustomBBox(flipBox(L.box));
      if (camera?.cam) sigma.setCamera(camera.cam as ReturnType<Sigma["getCamera"]>);
      else if (camera) camera.cam = sigma.getCamera();
      const ex = props.current.exporter;
      if (ex) ex.png = () => renderPng(S.current!.sigma as unknown as Sigma, getComputedStyle(document.body).backgroundColor || "#ffffff");
      // the level a node belongs to: files opened in place at module level are files
      const lvOf = (id: string): Level => (S.current!.sigma.getGraph().getNodeAttribute(id, "lvl") as Level | undefined) ?? S.current!.level;

      /**
       * Hover and selection light a node's own lines and neighbours and fade the rest; a trace lights its set. The
       * first focus (and any graph swap) is one pass over the drawn graph; moving to another node flips only the set
       * differences, O(deg(a) + deg(b)). sigma re-styles just the items whose state changed.
       */
      const emph = () => {
        const cur = S.current;
        if (!cur) return;
        const sg = cur.sigma, g = sg.getGraph() as Tag;
        const pr = props.current;
        const swapped = cur.litG !== g;
        // the halo: a diff of one id, O(1)
        const selId = pr.sel && g.hasNode(pr.sel.id) && lvOf(pr.sel.id) === pr.sel.level ? pr.sel.id : null;
        if (swapped || cur.hl !== selId) {
          if (cur.hl && cur.hl !== selId && g.hasNode(cur.hl)) sg.setNodeState(cur.hl, { isHighlighted: false });
          if (selId) sg.setNodeState(selId, { isHighlighted: true });
          cur.hl = selId;
        }
        const hover = cur.hover && g.hasNode(cur.hover) ? cur.hover : null;
        const src = focusSource({ hover, sel: selId, trace: pr.trace });
        // a bundle (it has a count) is no line of the node's own: a domain hub touches every bundle of its domain, but
        // lights only those its own links are in, through `via`, and the bundle's far hub lights as context
        const edgesOf: EdgesOf = (node, cb) => g.forEachEdge(node, (e, a, s, t) => { if (!a.count) cb(e, s, t); });
        const via = g._via;
        const viaOf: EdgesOf | undefined = via && ((node, cb) => { for (const e of via.get(node) ?? []) if (g.hasEdge(e)) cb(e, g.source(e), g.target(e)); });
        const next = !src ? null : src.kind === "node" ? litOf(src.id, edgesOf, viaOf, undefined, g._peers) : litOfSet(src.ids, (id) => g.hasNode(id), edgesOf);
        const f = flips(swapped ? null : cur.lit, next);
        if (swapped || f.mode === "enter" || f.mode === "exit") {
          const faded: string[] = [], near: string[] = [], plain: string[] = [];
          g.forEachNode((id) => (next && !next.nodes.has(id) ? faded : next && id !== next.focus && !next.ctx.has(id) ? near : plain).push(id));
          sg.setNodesState(faded, { faded: true, near: false });
          sg.setNodesState(near, { faded: false, near: true });
          sg.setNodesState(plain, { faded: false, near: false });
          const fadedE: string[] = [], litE: string[] = [];
          g.forEachEdge((e) => (next && !next.edges.has(e) ? fadedE : litE).push(e));
          sg.setEdgesState(fadedE, { faded: true });
          sg.setEdgesState(litE, { faded: false });
        } else if (f.mode === "move" && next) {
          const prev = cur.lit!;
          sg.setNodesState(f.fadeN, { faded: true, near: false });
          sg.setNodesState(f.unfadeN, { faded: false, near: true });
          sg.setEdgesState(f.fadeE, { faded: true });
          sg.setEdgesState(f.unfadeE, { faded: false });
          // the old focus, still lit, is a neighbour now; the new one is lit but not its own neighbour
          if (prev.focus && next.nodes.has(prev.focus)) sg.setNodeState(prev.focus, { near: prev.focus !== next.focus && !next.ctx.has(prev.focus) });
          if (next.focus) sg.setNodeState(next.focus, { near: false });
          // context (a bundle's far end) is lit but no neighbour; a node leaving the context and staying lit is one.
          // O(|ctx|), a handful of discs or hubs.
          for (const id of next.ctx) if (g.hasNode(id)) sg.setNodeState(id, { near: false });
          for (const id of prev.ctx) if (!next.ctx.has(id) && next.nodes.has(id) && id !== next.focus && g.hasNode(id)) sg.setNodeState(id, { near: true });
        }
        cur.lit = next;
        cur.litG = g;
      };

      /** Fly to a node: where it is drawn, else where the layout puts it, at its level's resting zoom. */
      const flyTo = (id: string, level?: Level) => {
        const cur = S.current;
        if (!cur) return;
        const g = cur.sigma.getGraph(), lay = props.current.L;
        const lv: Level = level ?? (g.hasNode(id) ? lvOf(id) : lay?.services.has(id) ? "service" : lay?.modules.has(id) ? "module" : "file");
        const node = g.hasNode(id) ? cur.sigma.getNodeDisplayData(id) : undefined;
        let at = node ? { x: node.x, y: node.y } : undefined;
        if (!at && lay) {
          const pl = posIn(lay, props.current.alt, id, lv, placeOf(lay, id, lv), undefined);
          at = cur.sigma.graphToFramedGraph({ x: pl.x, y: flipY(pl.y) });
        }
        if (at) void cur.sigma.getCamera().animate({ ...at, ratio: RATIO[lv] }, { duration: motionReduced() ? 0 : 400 });
      };

      S.current = { sigma: sigma as unknown as Sg, Graph: GraphCtor, level: "service", split: true, culled: false, cache: new Map(), css, open: new Set(), anim: 0, settle: 0, leave: 0, hover: null, hl: null, lit: null, litG: null, emph, flyTo };
      sigma.on("clickNode", ({ node }) => {
        const cur = S.current!;
        if (node.startsWith("agg:")) { const m = node.slice(4); if (cur.open.has(m)) cur.open.delete(m); else cur.open.add(m); setReady((r) => r + 1); return; }
        props.current.onSelect(isSat(node) ? null : { level: lvOf(node), id: node });
      });
      sigma.on("clickStage", () => props.current.onSelect(null));
      // hover cards, link clicks and the node menu (board 03); the canvas stays aria-hidden, the table is its twin
      const page = (e: { x: number; y: number }) => { const r = box.current!.getBoundingClientRect(); return { x: r.left + e.x, y: r.top + e.y }; };
      sigma.on("enterNode", ({ node, event }) => {
        const cur = S.current!;
        if (isSat(node)) return;
        clearTimeout(cur.leave);
        cur.hover = node;
        emph();
        const l = cur.lit;
        props.current.onHover?.({ kind: "node", id: node, level: lvOf(node), ...page(event), lit: l && l.focus === node && l.truncated ? { shown: l.shown, total: l.total } : undefined });
      });
      sigma.on("leaveNode", () => {
        const cur = S.current!;
        props.current.onHover?.(null);
        clearTimeout(cur.leave);
        cur.leave = window.setTimeout(() => { if (S.current) { S.current.hover = null; emph(); } }, LEAVE_MS);
      });
      const attrs = (edge: string) => S.current!.sigma.getGraph().getEdgeAttributes(edge);
      // a ghost (removed in the last 30 days) is no link of this date: nothing to inspect
      sigma.on("enterEdge", ({ edge, event }) => {
        const a = attrs(edge);
        if (a.gone) return;
        props.current.onHover?.({ kind: "edge", id: edge, level: S.current!.level, ...page(event), bundle: a.count ? { count: a.count as number, a: a.ga as string, b: a.gb as string, over: !!a.over } : undefined });
      });
      sigma.on("leaveEdge", () => props.current.onHover?.(null));
      sigma.on("clickEdge", ({ edge }) => {
        const cur = S.current!, a = attrs(edge);
        if (a.gone) return;
        // a bundle is no link: clicking one zooms to where it splits, over the middle of the two groups
        if (a.count) {
          if (!edge.startsWith("lod:") || cur.level === "service" || a.over) return;
          const g = cur.sigma.getGraph();
          const s = cur.sigma.getNodeDisplayData(g.source(edge)), t = cur.sigma.getNodeDisplayData(g.target(edge));
          if (s && t) void cur.sigma.getCamera().animate({ x: (s.x + t.x) / 2, y: (s.y + t.y) / 2, ratio: 50 / (SPLIT_AT[cur.level] * 1.05) }, { duration: motionReduced() ? 0 : 400 });
          return;
        }
        props.current.onEdge?.(edge, (a.lvl as Level | undefined) ?? cur.level);
      });
      sigma.on("rightClickNode", ({ node, event }) => { event.preventSigmaDefault?.(); event.original?.preventDefault?.(); if (!isSat(node)) props.current.onMenu?.(node, lvOf(node), page(event)); });
      // double click: a disc flies into its group; a node opens its focus view
      sigma.on("doubleClickNode", ({ node, preventSigmaDefault }) => {
        preventSigmaDefault();
        if (node.startsWith("ctx:")) props.current.onOpenGroup?.(node.slice(4));
        else if (!isSat(node)) props.current.onOpen?.(node, lvOf(node));
      });
      sigma.on("webglContextLost", () => props.current.onLost(true));
      sigma.on("webglContextRestored", () => { props.current.onLost(false); S.current?.cache.clear(); setReady((r) => r + 1); });
      const cam = sigma.getCamera();
      if (!camera || camera.cam === cam) cam.setState({ x: 0.5, y: 0.5, ratio: RATIO.service, angle: 0 });
      // Per frame: O(1). A level or split crossing swaps a cached graph; a culled file level rebuilds once the camera
      // rests, never per frame.
      const zoomText = (ratio: number) => { if (zoomEl.current) zoomEl.current.textContent = `${Math.round(zoomOf(ratio))}%`; };
      zoomText(cam.ratio);
      cam.on("updated", (c) => {
        const cur = S.current;
        if (!cur) return;
        zoomText(c.ratio);
        const z = zoomOf(c.ratio);
        const want = levelAfter(c.ratio, cur.level);
        if (want !== cur.level) { cur.level = want; cur.split = splitFor(want, z, false); props.current.onLevel(want); setReady((r) => r + 1); return; }
        const sp = splitFor(cur.level, z, cur.split);
        if (sp !== cur.split) { cur.split = sp; setReady((r) => r + 1); return; }
        if (cur.culled) { clearTimeout(cur.settle); cur.settle = window.setTimeout(() => setReady((r) => r + 1), SETTLE_MS); }
      });
      setReady(1);
    })();
    return () => {
      dead = true;
      const cur = S.current;
      if (cur) { cancelAnimationFrame(cur.anim); clearTimeout(cur.settle); clearTimeout(cur.leave); }
      sigma?.kill();
      S.current = null;
    };
  }, []);

  // theme or contrast changed: colours are read again
  useEffect(() => {
    const mo = new MutationObserver(() => { if (S.current) { S.current.css = tokens(); S.current.cache.clear(); setReady((r) => r + 1); } });
    mo.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme", "data-contrast", "data-hues"] });
    return () => mo.disconnect();
  }, []);

  // the drawn graph: this level's, from the cache when the data hasn't changed
  const { levels, L, hue, sel, trace, focus, mode, alt, dm, group, recentOn, weak = false } = p;
  useEffect(() => {
    const cur = S.current;
    if (!cur || !ready || !levels || !L) return;
    const { sigma } = cur;
    sigma.setCustomBBox(flipBox(L.box));
    const level = cur.level;
    const lv = levels[level];
    let cull: ((x: number, y: number, r: number) => boolean) | null = null;
    // what a graph depends on besides its level: bundled or split, the modules opened in place, the grouping, the
    // highlight and the weak links
    let key = `${level}|${cur.split ? "s" : "b"}${level === "module" ? `|${[...cur.open].sort().join(",")}` : ""}|${group ? "g" : ""}${recentOn ? "r" : ""}${weak ? "w" : ""}`;
    if (level === "file" && lv.slice.nodes.id.length > MAX_FILES) {
      const { width, height } = sigma.getDimensions();
      const mx = width * CULL_MARGIN, my = height * CULL_MARGIN;
      const a = sigma.viewportToGraph({ x: -mx, y: -my }), b = sigma.viewportToGraph({ x: width + mx, y: height + my });
      const [x0, x1, y0, y1] = [Math.min(a.x, b.x), Math.max(a.x, b.x), Math.min(a.y, b.y), Math.max(a.y, b.y)];
      cull = (x, y, r) => x + r >= x0 && x - r <= x1 && flipY(y) + r >= y0 && flipY(y) - r <= y1;
      // the services in view name the culled graph, so panning inside them reuses it; off the network plane a
      // coarse cell of the viewport does, since files sit where the layout puts them and not by service
      key += mode === "network"
        ? `:${[...L.services].filter(([, d]) => cull!(d.x, d.y, d.r)).map(([id]) => id).join(",")}`
        : `:${mode}:${[x0, x1, y0, y1].map((v) => Math.round(v / Math.max(1e-9, (x1 - x0) / 4))).join(",")}`;
    }
    cur.culled = !!cull;
    const tagged = cur.cache.get(key) as Tag | undefined;
    let g = tagged && tagged._of === lv && tagged._dm === dm ? tagged : undefined;
    if (!g) {
      g = build(cur.Graph, lv, level, L, cur.css, hue, cull, { mode, alt, dm, group, recentOn, weak, split: cur.split, open: cur.open, files: levels.file });
      Object.assign(g, { _of: lv, _dm: dm, _mode: mode, _alt: alt });
      cur.cache.delete(key);
      cur.cache.set(key, g);
      while (cur.cache.size > CACHE) cur.cache.delete(cur.cache.keys().next().value!);
    } else {
      // most recently used last, so the LRU drops the oldest
      cur.cache.delete(key);
      cur.cache.set(key, g);
    }
    if (sigma.getGraph() !== g) {
      sigma.setGraph(g);
      // FE-08's gate is timed from the data's arrival to the first drawn level (LiveMap marks the arrival)
      if (g.order && !performance.getEntriesByName("cartoline:map-drawn").length) sigma.once("afterRender", () => performance.mark("cartoline:map-drawn"));
    }
    // the links the edge budget left undrawn: counted where the zoom is shown, so the map never hides them silently
    if (hiddenEl.current) {
      const h = g._hidden ?? 0;
      hiddenEl.current.textContent = h ? `${h.toLocaleString()} ${h === 1 ? "link" : "links"} not drawn · hover a node for its neighbours` : "";
    }
    // domain names follow the mode without a rebuild: O(domains)
    const show = domLabel({ mode, group });
    for (const id of g._doms ?? []) if (g.getNodeAttribute(id, "lv0") !== show) g.setNodeAttribute(id, "lv0", show);
    // the layout changed: this graph moves to it, a visible one in a morph (none under reduced motion)
    const gm = g;
    if (gm._mode !== mode || gm._alt !== alt) {
      gm._mode = mode; gm._alt = alt;
      const T = targets(gm, L, { alt });
      const from = new Map<string, { x: number; y: number; size: number }>();
      gm.forEachNode((id, a) => from.set(id, { x: a.x, y: a.y, size: a.size }));
      cancelAnimationFrame(cur.anim);
      const put = (k: number) => {
        for (const [id, t] of T) {
          const f = from.get(id);
          if (!f || !gm.hasNode(id)) continue;
          gm.mergeNodeAttributes(id, { x: f.x + (t.x - f.x) * k, y: f.y + (t.y - f.y) * k, size: f.size + (t.size - f.size) * k });
        }
        sigma.refresh();
      };
      if (motionReduced() || gm.order > MAX_ANIMATED || sigma.getGraph() !== gm) put(1);
      else {
        const t0 = performance.now();
        const step = (now: number) => {
          const k = Math.min(1, (now - t0) / MORPH_MS);
          put(1 - Math.pow(1 - k, 3));
          if (k < 1) cur.anim = requestAnimationFrame(step);
        };
        cur.anim = requestAnimationFrame(step);
      }
    }
    // a swapped graph takes the emphasis afresh (its state belongs to the old one)
    cur.emph();
  }, [ready, levels, L, hue, mode, alt, dm, group, recentOn, weak]);

  // the selection and a trace: lit and faded as item state, never a graph rewrite
  useEffect(() => { S.current?.emph(); }, [sel?.id, sel?.level, trace]);

  // fly to the selection; a bump that came before sigma or the layout was ready flies once they are
  // starts at the tick this map mounts with: a remount (table and back, side by side, a lost context) keeps the
  // camera it restored instead of flying back to an old pick
  const flown = useRef(p.focus ?? 0);
  useEffect(() => {
    const cur = S.current;
    if (!cur || !focus || focus === flown.current || !sel || !L) return;
    flown.current = focus;
    cur.flyTo(sel.id, sel.level);
    // focus is the trigger; sel is read as it is then
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [focus, ready > 0, !!L]);

  // the host's controls: zoom, fit and fly-to, while no other view holds them
  const { ctl, armed = true } = p;
  useEffect(() => {
    const cur = S.current;
    if (!cur || !ctl || !armed) return;
    const cam = cur.sigma.getCamera();
    const ms = () => (motionReduced() ? 0 : 250);
    const mine: MapControls = {
      zoomBy: (f) => void cam.animate({ ratio: cam.getBoundedRatio(cam.ratio / f) }, { duration: ms() }),
      fit: () => void cam.animate({ x: 0.5, y: 0.5, ratio: RATIO.service, angle: 0 }, { duration: ms() }),
      flyTo: (id) => cur.flyTo(id),
    };
    Object.assign(ctl, mine);
    return () => { for (const k of ["zoomBy", "fit", "flyTo"] as const) if (ctl[k] === mine[k]) ctl[k] = undefined; };
    // ready is the trigger once sigma is up
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ready > 0, ctl, armed]);

  // a link's level: the camera goes to that level's resting zoom
  const fly = p.flyLevel;
  useEffect(() => {
    const cur = S.current;
    if (!cur || !ready || !fly?.n) return;
    void cur.sigma.getCamera().animate({ ratio: RATIO[fly.level] }, { duration: motionReduced() ? 0 : 300 });
    // fly.n is the trigger
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [fly?.n, ready > 0]);

  return (
    <div className="lm-gl" aria-hidden>
      <div ref={box} className="lm-gl-stage" />
      {failed && <p className="lm-note">This browser can&apos;t draw the map in WebGL.</p>}
      <span className="lm-gl-zoom"><span ref={hiddenEl} className="lm-gl-hidden" /><span ref={zoomEl} /></span>
    </div>
  );
}
