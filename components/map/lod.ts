// Level of detail inside a level, for the WebGL map: zoomed out, the links between two groups (services at module
// level, modules at file level, domains at service level) draw as one line whose width counts them; zoomed in past a
// split mark they draw one by one. Also the edge budget: past MAX_EDGES single lines, the weakest fold into their
// group pair's line, so weight is conserved and the map never draws a hairball. Pure, so `pnpm check` runs it
// (lod.check.ts). Everything here runs inside a cache-miss graph build, never per frame.
import type { Level } from "./levels.ts";

/** Zoom (percent, fit is 50%) past which a level's bundles split into single links. Each level opens bundled at its
 * resting zoom (module 100%, file 220%). The service level has no split: its lines are already one per pair. */
export const SPLIT_AT: Record<Exclude<Level, "service">, number> = { module: 110, file: 300 };
/** Once split, a level stays split until the zoom falls this far under the mark, so a camera resting on it never
 * flickers between the two. */
export const SPLIT_BAND = 0.1;
/** At most this many single lines are drawn; the rest fold into bundles. */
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
  /** Links over the budget with no group pair to fold into (inside one group, or an end in none). */
  dropped: number;
}

export interface BundleOpts {
  /** Whether link `j` is drawn at all (the weak-link rule, both ends drawn). */
  keep?: (j: number) => boolean;
  /** Whether link `j` is in the 30-day highlight. */
  recent?: (j: number) => boolean;
  /** Most single lines; default MAX_EDGES. */
  budget?: number;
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
 * none. Time O(n + L), memory O(G + B + L) with numeric keys (no string per link). A bundle of one link stays that link.
 */
export function bundleBy(c: LinkCols, n: number, groupOf: (i: number) => string | undefined, o: BundleOpts = {}): Bundled {
  const budget = o.budget ?? MAX_EDGES;
  const groups: string[] = [], gix = new Map<string, number>();
  const gid = new Int32Array(n).fill(-1);
  for (let i = 0; i < n; i++) {
    const g = groupOf(i);
    if (g === undefined || g === "") continue;
    let k = gix.get(g);
    if (k === undefined) { k = groups.length; groups.push(g); gix.set(g, k); }
    gid[i] = k;
  }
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
  // the budget: the strongest single lines stay; the rest fold into their pair, made on demand
  let dropped = 0;
  if (fine.length > budget) {
    selectTop(fine, budget, before(c));
    const rest = fine.slice(budget);
    fine = fine.slice(0, budget);
    for (const j of rest) {
      const ga = gid[c.from[j]], gb = gid[c.to[j]];
      if (ga < 0 || gb < 0 || ga === gb) dropped++;
      else fold(j, ga, gb);
    }
  }
  const via = new Map<number, number[]>();
  const seen = new Set<number>();
  bundles.forEach((b, k) => {
    for (const j of b.js) {
      for (const i of [c.from[j], c.to[j]]) {
        const key = k * n + i;
        if (seen.has(key)) continue;
        seen.add(key);
        const arr = via.get(i);
        if (arr) arr.push(k); else via.set(i, [k]);
      }
    }
  });
  return { groups, fine, bundles, via, dropped };
}
