// The WebGL map's emphasis (hover and select light a node's own links and neighbours; the rest fades). Pure, with no
// sigma or graphology import, so `pnpm check` runs it (neighbourhood.check.ts). The graph's own adjacency index is the
// adjacency: `edgesOf` wraps graphology's `forEachEdge(node, cb)`, so nothing is built per hover and a lit set costs
// O(deg). Moving from one node to the next changes only the set differences (`flips`), never the whole graph.

/** Calls `cb` once for each line touching `node`, with the line's two ends. */
export type EdgesOf = (node: string, cb: (edge: string, source: string, target: string) => void) => void;

/** What is lit: the focus, its neighbours, and the lines between them. */
export interface Lit {
  /** The focused node, or null for a set (a trace). */
  focus: string | null;
  nodes: Set<string>;
  edges: Set<string>;
}

/** A hover or a selection lights at most this many lines; a hub past it lights its first ones. */
export const LIT_CAP = 5000;

/**
 * A node's neighbourhood: itself, every line touching it and the node at each line's other end. `via` adds the lines a
 * node stands behind without touching them (a bundle between the discs that hold it), and the discs at their ends. A
 * node with no lines lights alone, so an isolated service stands out instead of vanishing. O(deg).
 */
export function litOf(focus: string, edgesOf: EdgesOf, via?: EdgesOf, cap = LIT_CAP): Lit {
  const nodes = new Set<string>([focus]), edges = new Set<string>();
  const take = (e: string, a: string, b: string) => {
    if (edges.size >= cap) return;
    edges.add(e); nodes.add(a); nodes.add(b);
  };
  edgesOf(focus, take);
  via?.(focus, take);
  return { focus, nodes, edges };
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
  return { focus: null, nodes, edges };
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
