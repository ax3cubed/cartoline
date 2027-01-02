// The WebGL map's emphasis: what a hover, a selection or a trace lights, and what changes between two. Run with `pnpm check`.
import assert from "node:assert/strict";
import { flips, focusSource, litOf, litOfSet, type EdgesOf, type Lit } from "./neighbourhood.ts";

/** A tiny graph with graphology's `forEachEdge(node, cb)` shape: lines by key, both directions indexed. */
function graph(lines: [string, string][], nodes: string[] = []) {
  const at = new Map<string, [string, string, string][]>();
  for (const n of nodes) at.set(n, []);
  lines.forEach(([a, b], k) => {
    const e: [string, string, string] = [`e${k}`, a, b];
    for (const x of new Set([a, b])) (at.get(x) ?? at.set(x, []).get(x)!).push(e);
  });
  const edgesOf: EdgesOf = (n, cb) => { for (const [e, a, b] of at.get(n) ?? []) cb(e, a, b); };
  return { edgesOf, has: (id: string) => at.has(id), deg: (n: string) => at.get(n)?.length ?? 0, nodes: [...at.keys()] };
}
const sorted = (s: Iterable<string>) => [...s].sort();

// a star: the hub lights every spoke node and every spoke line
{
  const g = graph([["hub", "a"], ["hub", "b"], ["c", "hub"], ["a", "b"]], ["lone"]);
  const lit = litOf("hub", g.edgesOf);
  assert.deepEqual(sorted(lit.nodes), ["a", "b", "c", "hub"]);
  assert.deepEqual(sorted(lit.edges), ["e0", "e1", "e2"], "a line between two neighbours is not the hub's");
  assert.equal(lit.focus, "hub");
  // an isolated node lights only itself: everything else fades, so it stands out
  const lone = litOf("lone", g.edgesOf);
  assert.deepEqual(sorted(lone.nodes), ["lone"]);
  assert.equal(lone.edges.size, 0);
  // the cap bounds the lines lit
  const many = graph(Array.from({ length: 50 }, (_, i) => ["h", `n${i}`] as [string, string]));
  const capped = litOf("h", many.edgesOf, undefined, 10);
  assert.equal(capped.edges.size, 10);
  assert.ok(capped.nodes.size <= 11);
  // `via`: a member lights the bundle it stands behind and the discs at both ends
  const via: EdgesOf = (n, cb) => { if (n === "a") cb("lod:A>B", "ctx:A", "ctx:B"); };
  const v = litOf("a", g.edgesOf, via);
  assert.ok(v.edges.has("lod:A>B") && v.nodes.has("ctx:A") && v.nodes.has("ctx:B"));
  assert.deepEqual(sorted(v.ctx), ["ctx:A", "ctx:B"], "a bundle's ends light as context, not as neighbours");
  assert.equal(v.truncated, false);
  // a hub past the cap says so, with its full count
  assert.equal(capped.truncated, true);
  assert.equal(capped.total, 50);
  // `peers`: links drawn as no line still light the node at their other end, as a neighbour
  const peers = (n: string, cb: (x: string) => void) => { if (n === "lone") { cb("a"); cb("ctx:A"); } };
  const p = litOf("lone", g.edgesOf, via, undefined, peers);
  assert.deepEqual(sorted(p.nodes), ["a", "ctx:A", "lone"]);
  assert.equal(p.edges.size, 0);
  assert.equal(p.total, 2);
  // a node that is both a bundle's end and a peer is a neighbour
  const both = litOf("a", g.edgesOf, via, undefined, (n, cb) => cb("ctx:A"));
  assert.ok(both.nodes.has("ctx:A") && !both.ctx.has("ctx:A") && both.ctx.has("ctx:B"));
}

// a trace lights its nodes and only the lines with both ends traced; ids not in the graph are skipped
{
  const g = graph([["a", "b"], ["b", "c"], ["c", "d"]]);
  const lit = litOfSet(["a", "b", "c", "gone"], g.has, g.edgesOf);
  assert.deepEqual(sorted(lit.nodes), ["a", "b", "c"]);
  assert.deepEqual(sorted(lit.edges), ["e0", "e1"]);
  assert.equal(lit.focus, null);
}

// hover beats the selection, which beats the trace
{
  assert.deepEqual(focusSource({ hover: "h", sel: "s", trace: ["t"] }), { kind: "node", id: "h" });
  assert.deepEqual(focusSource({ hover: null, sel: "s", trace: ["t"] }), { kind: "node", id: "s" });
  assert.deepEqual(focusSource({ trace: ["t"] }), { kind: "set", ids: ["t"] });
  assert.equal(focusSource({}), null);
}

// flips: enter, exit and none; a move is exactly the set differences
{
  const g = graph([["a", "b"], ["b", "c"]]);
  const A = litOf("a", g.edgesOf), C = litOf("c", g.edgesOf);
  assert.equal(flips(null, null).mode, "none");
  assert.equal(flips(null, A).mode, "enter");
  assert.equal(flips(A, null).mode, "exit");
  assert.equal(flips(A, litOf("a", g.edgesOf)).mode, "none", "the same focus again changes nothing");
  const f = flips(A, C);
  assert.equal(f.mode, "move");
  assert.deepEqual(sorted(f.fadeN), ["a"]);
  assert.deepEqual(sorted(f.unfadeN), ["c"]);
  assert.deepEqual(sorted(f.fadeE), ["e0"]);
  assert.deepEqual(sorted(f.unfadeE), ["e1"]);
}

// property: over random graphs, applying a move's lists to the old lit set gives the new one, and the lists are
// bounded by the two nodes' degrees (never the graph's size)
{
  let seed = 7;
  const rnd = (n: number) => { seed = (seed * 1103515245 + 12345) & 0x7fffffff; return seed % n; };
  const apply = (prev: Lit, f: ReturnType<typeof flips>) => {
    const nodes = new Set(prev.nodes), edges = new Set(prev.edges);
    for (const x of f.fadeN) nodes.delete(x);
    for (const x of f.unfadeN) nodes.add(x);
    for (const x of f.fadeE) edges.delete(x);
    for (const x of f.unfadeE) edges.add(x);
    return { nodes, edges };
  };
  for (let t = 0; t < 1000; t++) {
    const n = 2 + rnd(40), m = rnd(120);
    const g = graph(Array.from({ length: m }, () => [`n${rnd(n)}`, `n${rnd(n)}`] as [string, string]), Array.from({ length: n }, (_, i) => `n${i}`));
    const a = `n${rnd(n)}`, b = `n${rnd(n)}`;
    const A = litOf(a, g.edgesOf), B = litOf(b, g.edgesOf);
    const f = flips(A, B);
    if (f.mode === "none") { assert.deepEqual(sorted(A.nodes), sorted(B.nodes)); continue; }
    const got = apply(A, f);
    assert.deepEqual(sorted(got.nodes), sorted(B.nodes));
    assert.deepEqual(sorted(got.edges), sorted(B.edges));
    assert.ok(f.fadeN.length + f.unfadeN.length <= g.deg(a) + g.deg(b) + 2, "node flips bounded by the degrees");
    assert.ok(f.fadeE.length + f.unfadeE.length <= g.deg(a) + g.deg(b), "line flips bounded by the degrees");
  }
}

console.log("neighbourhood ok");
