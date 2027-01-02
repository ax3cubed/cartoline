// Level of detail inside a level, for the WebGL map: zoomed out, the links between two groups (services at module
// level, modules at file level, domains at service level) draw as one line whose width counts them; zoomed in past a
// split mark they draw one by one. Also the edge budget: at most MAX_EDGES lines in all; past it the weakest single
// lines fold into their group pair's line and the lightest bundles are counted, not drawn, so the map never draws a
// hairball and never hides a link without saying how many. Pure, so `pnpm check` runs it
// (lod.check.ts). Everything here runs inside a cache-miss graph build, never per frame.
import type { Level } from "./levels.ts";

/** Zoom (percent, fit is 50%) past which a level's bundles split into single links. Each level opens bundled at its
 * resting zoom (module 100%, file 220%). The service level has no split: its lines are already one per pair. */
export const SPLIT_AT: Record<Exclude<Level, "service">, number> = { module: 110, file: 300 };
/** Once split, a level stays split until the zoom falls this far under the mark, so a camera resting on it never
 * flickers between the two. */
export const SPLIT_BAND = 0.1;
/** At most this many lines are drawn, single lines and bundles together. */
export const MAX_EDGES = 15_000;

/** Whether `level` draws its links one by one at `zoomPct`, given whether it did before. O(1). */
export function splitFor(level: Level, zoomPct: number, prev: boolean): boolean {
  if (level === "service") return true;
  const mark = SPLIT_AT[level];
  return prev ? zoomPct >= mark * (1 - SPLIT_BAND) : zoomPct >= mark;
}

export type LinkLevel = "exact" | "likely" | "guessed";
const RANK: Record<LinkLevel, number> = { guessed: 0, likely: 1, exact: 2 };

/** A slice's link columns, as GraphSlice carries them. */
export interface LinkCols {
  from: ArrayLike<number>;
  to: ArrayLike<number>;
  weight: ArrayLike<number>;
  level: ArrayLike<LinkLevel>;
  score: ArrayLike<number>;
}

/** The links between two groups, as one line. */
export interface Bundle {
  /** Group indices into `Bundled.groups`: from, to. */
  ga: number;
  gb: number;
  /** Summed weight, and how many links it holds. */
  w: number;
  count: number;
  /** The strongest confidence among its links. */
  best: LinkLevel;
  /** Any of its links is in the 30-day highlight. */
  recent: boolean;
  /** Its links, as indices into the columns. */
  js: number[];
}

export interface Bundled {
  /** Group names, interned: a bundle names its ends by index here. */
  groups: string[];
  /** Links drawn one by one: inside one group, with an end in no group, a bundle's only link, or kept by the budget. */
  fine: number[];
  bundles: Bundle[];
  /** Node index -> the bundles holding one of its links: hovering a node lights them. */
  via: Map<number, number[]>;
  /** How many kept links are drawn as no line at all: past the budget with no group pair to fold into, or in a
   * bundle past the bundle budget. The map says so; none is lost without a count. */
  dropped: number;
  /** Those links, as indices into the columns, so a hover can still light the nodes at their ends. */
  rest: number[];
}

export interface BundleOpts {
  /** Whether link `j` is drawn at all (the weak-link rule, both ends drawn). */
  keep?: (j: number) => boolean;
  /** Whether link `j` is in the 30-day highlight. */
  recent?: (j: number) => boolean;
  /** Most lines drawn, single lines and bundles together; default MAX_EDGES. */
  budget?: number;
  /** The groups single lines past the budget fold into, when `groupOf` gives none (a split level keeps its links one
   * by one, but the overflow still folds into its group pair instead of vanishing). Defaults to `groupOf`. */
  foldOf?: (i: number) => string | undefined;
}

/** (score, weight) descending, then index ascending: which single lines the budget keeps. */
const before = (c: LinkCols) => (a: number, b: number) => c.score[b] - c.score[a] || c.weight[b] - c.weight[a] || a - b;

/** Rearranges `xs` so its first `k` items are the `k` smallest under `cmp` (in no order). Average O(n). */
export function selectTop(xs: number[], k: number, cmp: (a: number, b: number) => number): void {
  let lo = 0, hi = xs.length - 1;
  if (k <= 0 || k >= xs.length) return;
  while (lo < hi) {
    const p = xs[(lo + hi) >> 1];
    let i = lo, j = hi;
    while (i <= j) {
      while (cmp(xs[i], p) < 0) i++;
      while (cmp(xs[j], p) > 0) j--;
      if (i <= j) { const t = xs[i]; xs[i] = xs[j]; xs[j] = t; i++; j--; }
    }
    if (k - 1 <= j) hi = j;
    else if (k - 1 >= i) lo = i;
    else return;
  }
}

/**
 * Groups links by the ordered pair of groups their ends sit in. `groupOf(i)` names node `i`'s group, or undefined for
 * none. A bundle of one link stays that link. The budget bounds every line drawn: single lines keep at least half of
 * it, the weakest of the rest fold into their `foldOf` pair, and past the budget the lightest bundles are counted in
 * `dropped` instead of drawn, so `fine.length + bundles.length <= budget` always. Time O(n + L) on average (selection,
 * not a sort), memory O(n + G + B + L) with numeric keys (no string per link).
 */
export function bundleBy(c: LinkCols, n: number, groupOf: (i: number) => string | undefined, o: BundleOpts = {}): Bundled {
  const budget = Math.max(0, o.budget ?? MAX_EDGES);
  const groups: string[] = [], gix = new Map<string, number>();
  const intern = (g: string | undefined) => {
    if (g === undefined || g === "") return -1;
    let k = gix.get(g);
    if (k === undefined) { k = groups.length; groups.push(g); gix.set(g, k); }
    return k;
  };
  const gid = new Int32Array(n);
  for (let i = 0; i < n; i++) gid[i] = intern(groupOf(i));
  let fid = gid;
  if (o.foldOf) { fid = new Int32Array(n); for (let i = 0; i < n; i++) fid[i] = intern(o.foldOf(i)); }
  // pair keys: ga * G + gb, with G fixed now that every group is interned (< 2^53 for any real G)
  const G = groups.length;
  let bundles: Bundle[] = [];
  const pair = new Map<number, number>();
  const fold = (j: number, ga: number, gb: number) => {
    const key = ga * G + gb;
    let b = pair.get(key);
    if (b === undefined) { b = bundles.length; pair.set(key, b); bundles.push({ ga, gb, w: 0, count: 0, best: "guessed", recent: false, js: [] }); }
    const x = bundles[b];
    x.w += c.weight[j]; x.count++; x.js.push(j);
    if (RANK[c.level[j]] > RANK[x.best]) x.best = c.level[j];
    if (o.recent?.(j)) x.recent = true;
  };
  let fine: number[] = [];
  const rest: number[] = [];
  const m = c.from.length;
  for (let j = 0; j < m; j++) {
    if (o.keep && !o.keep(j)) continue;
    const ga = gid[c.from[j]], gb = gid[c.to[j]];
    if (ga < 0 || gb < 0 || ga === gb) fine.push(j);
    else fold(j, ga, gb);
  }
  // a bundle of one link is that link
  if (bundles.some((b) => b.count === 1)) {
    const kept: Bundle[] = [];
    pair.clear();
    for (const b of bundles) {
      if (b.count === 1) { fine.push(b.js[0]); continue; }
      pair.set(b.ga * G + b.gb, kept.length);
      kept.push(b);
    }
    bundles = kept;
  }
  // the budget on single lines: the strongest stay; the rest fold into their pair, made on demand, or are counted.
  // Folding can make new pairs, which take room from the single lines, so this repeats until it holds; the cap only
  // shrinks and never goes under half the budget, so it ends, each pass O(fine) and the first the only large one.
  const half = budget >> 1;
  for (let cap = Math.max(half, budget - bundles.length); fine.length > cap; cap = Math.max(half, budget - bundles.length)) {
    selectTop(fine, cap, before(c));
    for (let t = cap; t < fine.length; t++) {
      const j = fine[t];
      const ga = fid[c.from[j]], gb = fid[c.to[j]];
      if (ga < 0 || gb < 0 || ga === gb) rest.push(j);
      else fold(j, ga, gb);
    }
    fine.length = cap;
  }
  // the budget on bundles: the heaviest stay, in their first-seen order; the rest are counted, not drawn
  const room = budget - fine.length;
  if (bundles.length > room) {
    const order = bundles.map((_, k) => k);
    selectTop(order, room, (a, b) => bundles[b].w - bundles[a].w || bundles[b].count - bundles[a].count || a - b);
    const keep = new Uint8Array(bundles.length);
    for (let t = 0; t < room; t++) keep[order[t]] = 1;
    const kept: Bundle[] = [];
    bundles.forEach((b, k) => { if (keep[k]) kept.push(b); else for (const j of b.js) rest.push(j); });
    bundles = kept;
  }
  // node -> bundles: bundles are visited in index order, so a repeat is always the last entry (no set, no array)
  const via = new Map<number, number[]>();
  const add = (i: number, k: number) => {
    const arr = via.get(i);
    if (!arr) via.set(i, [k]);
    else if (arr[arr.length - 1] !== k) arr.push(k);
  };
  for (let k = 0; k < bundles.length; k++) for (const j of bundles[k].js) { add(c.from[j], k); add(c.to[j], k); }
  return { groups, fine, bundles, via, dropped: rest.length, rest };
}
