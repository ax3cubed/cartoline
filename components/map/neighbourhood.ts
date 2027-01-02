// The WebGL map's emphasis (hover and select light a node's own links and neighbours; the rest fades). Pure, with no
// sigma or graphology import, so `pnpm check` runs it (neighbourhood.check.ts). The graph's own adjacency index is the
// adjacency: `edgesOf` wraps graphology's `forEachEdge(node, cb)`, so nothing is built per hover and a lit set costs
// O(deg). Moving from one node to the next changes only the set differences (`flips`), never the whole graph.

/** Calls `cb` once for each line touching `node`, with the line's two ends. */
export type EdgesOf = (node: string, cb: (edge: string, source: string, target: string) => void) => void;

/** Calls `cb` once for each node linked to `node` by a link drawn as no line of its own (in a bundle, or past the edge
 * budget). */
export type PeersOf = (node: string, cb: (peer: string) => void) => void;

/** What is lit: the focus, its neighbours, and the lines between them. */
export interface Lit {
  /** The focused node, or null for a set (a trace). */
  focus: string | null;
  nodes: Set<string>;
  edges: Set<string>;
  /** Lit as context only: the ends of a bundle the focus stands behind (a disc, a domain's hub), not its neighbours. */
  ctx: Set<string>;
  /** How many of its own links the focus has in all (lines and links drawn as none), how many of them are lit, and
   * whether the cap cut the rest. */
  total: number;
  shown: number;
  truncated: boolean;
}

/** A hover or a selection lights at most this many lines and neighbours; a hub past it lights its first ones and
 * says so (`truncated`). */
export const LIT_CAP = 5000;

/**
 * A node's neighbourhood: itself, every line touching it and the node at each line's other end. `via` adds the lines a
 * node stands behind without touching them (a bundle between the discs that hold it); their ends light as context, not
 * as neighbours. `peers` adds the nodes at the other end of links drawn as no line of their own, so a node whose links
 * were all bundled or budgeted away still shows its neighbours. A node with no links lights alone, so an isolated
 * service stands out instead of vanishing. O(deg), and at most `cap` lines and `cap` peers are kept.
 */
export function litOf(focus: string, edgesOf: EdgesOf, via?: EdgesOf, cap = LIT_CAP, peers?: PeersOf): Lit {
  const nodes = new Set<string>([focus]), edges = new Set<string>(), ctx = new Set<string>();
  let total = 0, truncated = false, np = 0, ne = 0;
  edgesOf(focus, (e, a, b) => {
    total++;
    if (edges.size >= cap) { truncated = true; return; }
    ne++;
    edges.add(e); nodes.add(a); nodes.add(b);
  });
  via?.(focus, (e, a, b) => {
    if (edges.size >= cap) { truncated = true; return; }
    edges.add(e);
    for (const x of [a, b]) if (!nodes.has(x)) { nodes.add(x); ctx.add(x); }
  });
  peers?.(focus, (x) => {
    total++;
    if (np >= cap) { truncated = true; return; }
    np++;
    nodes.add(x);
    ctx.delete(x);
  });
  return { focus, nodes, edges, ctx, total, shown: ne + np, truncated };
}

/** A set of nodes (a trace): the nodes in the graph, and only the lines with both ends in the set. O(sum of deg). */
export function litOfSet(ids: Iterable<string>, has: (id: string) => boolean, edgesOf: EdgesOf, cap = LIT_CAP * 4): Lit {
  const nodes = new Set<string>();
  for (const id of ids) if (has(id)) nodes.add(id);
  const edges = new Set<string>();
  for (const id of nodes) {
    if (edges.size >= cap) break;
    edgesOf(id, (e, a, b) => { if (edges.size < cap && nodes.has(a) && nodes.has(b)) edges.add(e); });
  }
  return { focus: null, nodes, edges, ctx: new Set(), total: edges.size, shown: edges.size, truncated: edges.size >= cap };
}

export type FlipMode = "none" | "enter" | "move" | "exit";

/** What changes between two lit sets. For `move` the lists are the set differences; for `enter` and `exit` the caller
 * makes one pass over the graph, so the lists are empty. */
export interface Flips {
  mode: FlipMode;
  /** Lit before, faded now. */
  fadeN: string[];
  /** Faded before, lit now. */
  unfadeN: string[];
  fadeE: string[];
  unfadeE: string[];
}

const minus = (a: Set<string>, b: Set<string>) => { const out: string[] = []; for (const x of a) if (!b.has(x)) out.push(x); return out; };

export function flips(prev: Lit | null, next: Lit | null): Flips {
  const none: Flips = { mode: "none", fadeN: [], unfadeN: [], fadeE: [], unfadeE: [] };
  if (!prev && !next) return none;
  if (!prev) return { ...none, mode: "enter" };
  if (!next) return { ...none, mode: "exit" };
  const out: Flips = { mode: "move", fadeN: minus(prev.nodes, next.nodes), unfadeN: minus(next.nodes, prev.nodes), fadeE: minus(prev.edges, next.edges), unfadeE: minus(next.edges, prev.edges) };
  if (prev.focus === next.focus && !out.fadeN.length && !out.unfadeN.length && !out.fadeE.length && !out.unfadeE.length) return none;
  return out;
}

export type FocusSource = { kind: "node"; id: string } | { kind: "set"; ids: Iterable<string> } | null;

/** What the map lights: the node under the pointer, else the selection, else a trace, else nothing. */
export function focusSource(o: { hover?: string | null; sel?: string | null; trace?: Iterable<string> | null }): FocusSource {
  if (o.hover) return { kind: "node", id: o.hover };
  if (o.sel) return { kind: "node", id: o.sel };
  if (o.trace) return { kind: "set", ids: o.trace };
  return null;
}
