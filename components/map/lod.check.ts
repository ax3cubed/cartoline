// The WebGL map's level of detail inside a level: split marks, bundles between groups, and the edge budget. Run with `pnpm check`.
import assert from "node:assert/strict";
import { bundleBy, MAX_EDGES, selectTop, splitFor, type LinkCols, type LinkLevel } from "./lod.ts";
import { owners, rollUp, type Structure } from "./levels.ts";
import { assign } from "./domains.ts";
import type { GraphSlice } from "../../lib/api/types.gen.ts";

// split marks with a dead band: module splits at 110% and stays split down to 99%; file at 300%; service always
{
  assert.equal(splitFor("module", 100, false), false);
  assert.equal(splitFor("module", 110, false), true);
  assert.equal(splitFor("module", 100, true), true, "once split, it holds inside the band");
  assert.equal(splitFor("module", 98.9, true), false);
  assert.equal(splitFor("file", 220, false), false, "the file level opens bundled at its resting zoom");
  assert.equal(splitFor("file", 300, false), true);
  assert.equal(splitFor("file", 271, true), true);
  assert.equal(splitFor("file", 269, true), false);
  assert.equal(splitFor("service", 10, false), true);
}

const cols = (links: [number, number, number, LinkLevel, number][]): LinkCols => ({
  from: links.map((l) => l[0]), to: links.map((l) => l[1]), weight: links.map((l) => l[2]), level: links.map((l) => l[3]), score: links.map((l) => l[4]),
});

// three services: a0 a1 | b0 b1 | c0, and x with no group
{
  const group = ["A", "A", "B", "B", "C", undefined];
  const c = cols([
    [0, 1, 1, "exact", 1], // inside A: single
    [0, 2, 2, "likely", 0.7], // A>B
    [1, 3, 3, "exact", 0.95], // A>B
    [2, 0, 1, "guessed", 0.4], // B>A, its own direction: a bundle of one, so single
    [2, 4, 5, "likely", 0.8], // B>C
    [3, 4, 1, "guessed", 0.35], // B>C
    [4, 5, 1, "exact", 1], // C to no group: single
    [0, 4, 1, "guessed", 0.1], // weak: dropped by keep
  ]);
  const recent = new Set([2]);
  const r = bundleBy(c, 6, (i) => group[i], { keep: (j) => c.score[j] >= 0.3, recent: (j) => recent.has(j) });
  assert.deepEqual(r.groups, ["A", "B", "C"]);
  assert.deepEqual([...r.fine].sort((a, b) => a - b), [0, 3, 6]);
  assert.equal(r.bundles.length, 2);
  const ab = r.bundles.find((b) => r.groups[b.ga] === "A" && r.groups[b.gb] === "B")!;
  assert.deepEqual({ w: ab.w, count: ab.count, best: ab.best, recent: ab.recent, js: ab.js }, { w: 5, count: 2, best: "exact", recent: true, js: [1, 2] });
  const bc = r.bundles.find((b) => r.groups[b.ga] === "B" && r.groups[b.gb] === "C")!;
  assert.deepEqual({ w: bc.w, count: bc.count, best: bc.best, recent: bc.recent }, { w: 6, count: 2, best: "likely", recent: false });
  assert.equal(r.dropped, 0);
  // via: each bundle under both ends of each of its links
  const k = (b: typeof ab) => r.bundles.indexOf(b);
  assert.deepEqual(r.via.get(0), [k(ab)]);
  assert.deepEqual(r.via.get(3), [k(ab), k(bc)].sort((a, b) => a - b));
  assert.deepEqual(r.via.get(4), [k(bc)]);
  assert.equal(r.via.get(5), undefined, "a node with no bundled link has none");
  // no groups: every kept link is single
  const none = bundleBy(c, 6, () => undefined);
  assert.equal(none.bundles.length, 0);
  assert.equal(none.fine.length, 8);
}

// selectTop puts the k smallest first, as a sort would
{
  let seed = 3;
  const rnd = (n: number) => { seed = (seed * 1103515245 + 12345) & 0x7fffffff; return seed % n; };
  for (let t = 0; t < 300; t++) {
    const xs = Array.from({ length: rnd(60) }, () => rnd(20));
    const k = rnd(xs.length + 2);
    const cmp = (a: number, b: number) => a - b;
    const ys = [...xs];
    selectTop(ys, k, cmp);
    if (k > 0 && k < xs.length) assert.deepEqual(ys.slice(0, k).sort(cmp), [...xs].sort(cmp).slice(0, k));
    assert.deepEqual([...ys].sort(cmp), [...xs].sort(cmp), "a permutation");
  }
}

// the budget keeps the strongest single lines by (score, weight); the rest fold into their pair and weight is kept
{
  let seed = 19;
  const rnd = (n: number) => { seed = (seed * 1103515245 + 12345) & 0x7fffffff; return seed % n; };
  const n = 200, m = 3000, G = 10;
  const links: [number, number, number, LinkLevel, number][] = Array.from({ length: m }, () => [rnd(n), rnd(n), 1 + rnd(5), (["exact", "likely", "guessed"] as const)[rnd(3)], rnd(100) / 100]);
  const c = cols(links);
  const groupOf = (i: number) => (i < 20 ? undefined : `g${i % G}`);
  const free = bundleBy(c, n, groupOf, { budget: 1e9 });
  const budget = 200;
  const tight = bundleBy(c, n, groupOf, { budget });
  // the budget bounds every line drawn, and single lines keep at least half of it
  assert.ok(tight.fine.length + tight.bundles.length <= budget, "fine + bundles stay within the budget");
  assert.ok(tight.fine.length >= budget / 2);
  // every kept line is at least as strong as every line it beat
  const kept = new Set(tight.fine);
  const key = (j: number) => [c.score[j], c.weight[j]];
  const worstKept = tight.fine.reduce((w, j) => (c.score[j] < c.score[w] || (c.score[j] === c.score[w] && c.weight[j] < c.weight[w]) ? j : w));
  for (const j of free.fine) if (!kept.has(j)) {
    const [s, w] = key(j), [s0, w0] = key(worstKept);
    assert.ok(s < s0 || (s === s0 && w <= w0), "a dropped or folded line is no stronger than the weakest kept");
  }
  // no link is lost without a count: fine + bundles + rest covers every link exactly once, so weight is conserved
  const total = c.weight as number[];
  const sum = (js: Iterable<number>) => { let t = 0; for (const j of js) t += total[j]; return t; };
  const all = [...tight.fine, ...tight.bundles.flatMap((b) => b.js), ...tight.rest].sort((a, b) => a - b);
  assert.deepEqual(all, [...total.keys()]);
  assert.equal(tight.dropped, tight.rest.length);
  // a folded pair's weight is its links' weights
  for (const b of tight.bundles) assert.equal(b.w, sum(b.js));
  assert.ok(MAX_EDGES >= 10_000);
}

// with services as the groups, pairs weigh what rollUp(service) gives them
{
  const st: Structure = {
    services: [
      { id: "s1", kind: "service", name: "root", path: "", service: "s1" },
      { id: "s2", kind: "service", name: "billing", path: "billing", service: "s2" },
      { id: "s3", kind: "service", name: "shared", path: "shared", service: "s3" },
    ],
    modules: [],
  };
  let seed = 5;
  const rnd = (n: number) => { seed = (seed * 1103515245 + 12345) & 0x7fffffff; return seed % n; };
  const dirs = ["billing", "shared", "tools", "billing/x"];
  const N = 60, M = 400;
  const name = Array.from({ length: N }, (_, i) => `${dirs[rnd(dirs.length)]}/f${i}.ts`);
  const from = Array.from({ length: M }, () => rnd(N)), to = Array.from({ length: M }, () => rnd(N));
  const s: GraphSlice = {
    lod: "file",
    nodes: { id: name.map((_, i) => `n${i}`), kind: name.map(() => "file"), name, parent: name.map(() => -1), children: name.map(() => 0), size: name.map(() => 1), x: name.map(() => 0), y: name.map(() => 0) },
    links: { id: from.map((_, j) => `l${j}`), from, to, kind: from.map(() => "imports"), level: from.map(() => "exact"), score: from.map(() => 1), corrected: from.map(() => false), weight: from.map(() => 1 + rnd(3)), added_seq: from.map(() => 0), removed_seq: from.map(() => -1) },
  };
  const own = owners(s, st);
  const up = rollUp(s, st, "service", own);
  const r = bundleBy(s.links as LinkCols, N, (i) => st.services[own.service[i]]?.id);
  const got = new Map<string, number>();
  for (const b of r.bundles) got.set(`${r.groups[b.ga]}>${r.groups[b.gb]}`, b.w);
  for (const j of r.fine) {
    const a = st.services[own.service[s.links.from[j]]].id, b = st.services[own.service[s.links.to[j]]].id;
    if (a !== b) got.set(`${a}>${b}`, (got.get(`${a}>${b}`) ?? 0) + s.links.weight[j]);
  }
  const want = new Map(up.links.id.map((id, j) => [id, up.links.weight[j]]));
  assert.deepEqual(new Map([...got].sort()), new Map([...want].sort()));
}

// the domain case: the bundles match the map's old per-domain loop on domains.check.ts's fixture
{
  const svc = (id: string, domain?: string) => ({ id, name: id, domain, paths: [id] });
  const dm = assign([svc("a1", "alpha"), svc("a2", "alpha"), svc("a3", "alpha"), svc("b1", "beta"), svc("c1", "gamma")], (id) => ({ a1: 1, a2: 9, a3: 5, b1: 2 } as Record<string, number>)[id] ?? 0);
  const ids = ["a1", "a2", "a3", "b1", "c1"];
  const c = cols([[0, 3, 2, "likely", 0.7], [1, 3, 1, "exact", 1], [3, 2, 4, "likely", 0.8], [0, 1, 1, "exact", 1], [4, 0, 1, "exact", 1], [2, 3, 1, "guessed", 0.4]]);
  // the old loop: links between two domains with hubs, keyed "da>db", a single link stays itself
  const old = new Map<string, { w: number; js: number[] }>();
  for (let j = 0; j < c.from.length; j++) {
    const da = dm.domainOf(ids[c.from[j]])!, db = dm.domainOf(ids[c.to[j]])!;
    if (da.id === db.id || !dm.hub(da.id) || !dm.hub(db.id)) continue;
    const e = old.get(`${da.id}>${db.id}`) ?? { w: 0, js: [] };
    e.w += c.weight[j]; e.js.push(j);
    old.set(`${da.id}>${db.id}`, e);
  }
  const r = bundleBy(c, ids.length, (i) => { const d = dm.domainOf(ids[i]); return d && dm.hub(d.id) ? d.id : undefined; });
  const now = new Map(r.bundles.map((b) => [`${r.groups[b.ga]}>${r.groups[b.gb]}`, { w: b.w, js: b.js }]));
  for (const [k, e] of old) {
    if (e.js.length === 1) assert.ok(r.fine.includes(e.js[0]), `${k}: a single link stays itself`);
    else assert.deepEqual(now.get(k), e, k);
  }
  assert.equal(now.size, [...old.values()].filter((e) => e.js.length > 1).length);
}

// split (no groups drawn) and over budget: the overflow folds into the fold grouping's pairs, never vanishes silently
{
  let seed = 41;
  const rnd = (n: number) => { seed = (seed * 1103515245 + 12345) & 0x7fffffff; return seed % n; };
  const n = 500, m = 4000;
  const c = cols(Array.from({ length: m }, () => [rnd(n), rnd(n), 1, "exact", rnd(100) / 100] as [number, number, number, LinkLevel, number]));
  const holder = (i: number) => `m${i % 25}`;
  const lost = bundleBy(c, n, () => undefined, { budget: 1000 });
  assert.equal(lost.bundles.length, 0);
  assert.equal(lost.dropped, m - 1000, "with nothing to fold into, the overflow is counted");
  const split = bundleBy(c, n, () => undefined, { budget: 1000, foldOf: holder });
  assert.ok(split.fine.length >= 500 && split.fine.length + split.bundles.length <= 1000);
  assert.ok(split.bundles.length > 0, "the overflow folds into holder pairs");
  // only links inside one holder, or past the bundle budget, are counted as not drawn
  const crossing = split.rest.filter((j) => holder(c.from[j]) !== holder(c.to[j])).length;
  assert.ok(crossing === 0 || split.fine.length + split.bundles.length === 1000, "a crossing link goes uncounted only past the bundle budget");
  assert.equal(split.fine.length + split.bundles.reduce((t, b) => t + b.count, 0) + split.dropped, m);
  // every via entry is a bundle holding one of the node's links, listed once, in order
  for (const [i, ks] of split.via) {
    for (let t = 1; t < ks.length; t++) assert.ok(ks[t] > ks[t - 1]);
    for (const k of ks) assert.ok(split.bundles[k].js.some((j) => c.from[j] === i || c.to[j] === i));
  }
}

// scale: 100k links over 20k nodes in 2000 groups (many weak pairs): the bundles are budgeted too
{
  // mulberry32: the LCG above repeats in its low bits, which `i % 2000` would read as structure
  let seed = 29;
  const rnd = (n: number) => {
    seed = (seed + 0x6d2b79f5) | 0;
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return Math.floor((((t ^ (t >>> 14)) >>> 0) / 4294967296) * n);
  };
  const n = 20_000, m = 100_000;
  const from = new Int32Array(m), to = new Int32Array(m), weight = new Float64Array(m), score = new Float64Array(m);
  const level: LinkLevel[] = new Array(m);
  for (let j = 0; j < m; j++) { from[j] = rnd(n); to[j] = rnd(n); weight[j] = 1 + rnd(4); score[j] = rnd(100) / 100; level[j] = "exact"; }
  const names = Array.from({ length: 2000 }, (_, g) => `g${g}`);
  const keep = (j: number) => score[j] >= 0.3;
  for (const [label, o] of [["bundled", {}], ["split", { foldOf: (i: number) => names[i % 2000] }]] as const) {
    const t0 = performance.now();
    const r = label === "bundled" ? bundleBy({ from, to, weight, level, score }, n, (i) => names[i % 2000], { keep }) : bundleBy({ from, to, weight, level, score }, n, () => undefined, { keep, ...o });
    const ms = performance.now() - t0;
    assert.ok(r.fine.length + r.bundles.length <= MAX_EDGES, `${label}: ${r.fine.length} + ${r.bundles.length} lines`);
    assert.ok(ms < 1500, `${label}: bundleBy took ${ms.toFixed(0)} ms`);
    if (process.env.LOD_BENCH) console.log(`lod ${label}: ${ms.toFixed(0)} ms, fine ${r.fine.length}, bundles ${r.bundles.length}, dropped ${r.dropped}`);
  }
}

// scale: 100k links over 20k nodes in 200 groups, well inside one frame budget's order of magnitude
{
  let seed = 23;
  const rnd = (n: number) => { seed = (seed * 1103515245 + 12345) & 0x7fffffff; return seed % n; };
  const n = 20_000, m = 100_000;
  const from = new Int32Array(m), to = new Int32Array(m), weight = new Float64Array(m), score = new Float64Array(m);
  const level: LinkLevel[] = new Array(m);
  for (let j = 0; j < m; j++) { from[j] = rnd(n); to[j] = rnd(n); weight[j] = 1 + rnd(4); score[j] = rnd(100) / 100; level[j] = score[j] >= 0.9 ? "exact" : score[j] >= 0.6 ? "likely" : "guessed"; }
  const names = Array.from({ length: 200 }, (_, g) => `g${g}`);
  const t0 = performance.now();
  const r = bundleBy({ from, to, weight, level, score }, n, (i) => names[i % 200], { keep: (j) => score[j] >= 0.3 });
  const ms = performance.now() - t0;
  assert.ok(r.bundles.length <= 200 * 200);
  assert.ok(r.fine.length + r.bundles.length <= MAX_EDGES);
  assert.ok(ms < 1500, `bundleBy took ${ms.toFixed(0)} ms`);
}

console.log("lod ok");
