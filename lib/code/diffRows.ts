// The diff view's rows (SRV-08 /diff): the server's hunks become numbered rows for the inline view, paired rows for the
// split view, and gap rows for the unchanged lines between hunks, which open by reading those lines through /source.
// Pure, so diffRows.check.ts runs it without a browser. O(rows): at most 5,000 lines a page.
import type { DiffHunk } from "../api/types.gen.ts";

export type Kind = "ctx" | "add" | "del";

/** One line: its kind, its number on each side it is on, and its text without the prefix. */
export interface Line { t: Kind; old?: number; new?: number; text: string }
/** Unchanged lines not sent: old lines `oldFrom..oldTo` are new lines `newFrom..newTo`. */
export interface Gap { t: "gap"; oldFrom: number; oldTo: number; newFrom: number; newTo: number }
/** A hunk's `@@ -a,b +c,d @@` line; `long` when a line in it was cut at 4 KB, `cut` when the group stopped early. */
export interface Header { t: "header"; text: string; long: boolean; cut: boolean }
export type Row = Line | Gap | Header;

/** A split row: the old side on the left, the new on the right; either may be empty (padding). */
export interface Pair { t: "pair"; left?: Line; right?: Line }
export type SplitRow = Pair | Gap | Header;

/** The first line of a range in git's numbering: an empty range names the line before it. */
const first = (start: number, len: number) => (len === 0 ? start + 1 : start);

/** The inline rows of `hunks`, with gap rows between them, before the first and (when `totals` are known and the diff
 *  is whole) after the last. */
export function inlineRows(hunks: DiffHunk[], totals?: { old: number; new: number }): Row[] {
  const rows: Row[] = [];
  let o = 1, n = 1; // the next old and new line not yet shown
  for (const h of hunks) {
    const ho = first(h.old_start, h.old_len), hn = first(h.new_start, h.new_len);
    if (ho > o || hn > n) rows.push({ t: "gap", oldFrom: o, oldTo: ho - 1, newFrom: n, newTo: hn - 1 });
    rows.push({ t: "header", text: `@@ -${h.old_start},${h.old_len} +${h.new_start},${h.new_len} @@`, long: h.long_line, cut: h.truncated });
    let a = ho, b = hn;
    for (const raw of h.lines) {
      const p = raw[0], text = raw.slice(1);
      if (p === "+") rows.push({ t: "add", new: b++, text });
      else if (p === "-") rows.push({ t: "del", old: a++, text });
      else rows.push({ t: "ctx", old: a++, new: b++, text });
    }
    o = ho + h.old_len;
    n = hn + h.new_len;
  }
  if (totals && (o <= totals.old || n <= totals.new) && hunks.length) {
    rows.push({ t: "gap", oldFrom: o, oldTo: totals.old, newFrom: n, newTo: totals.new });
  }
  return rows;
}

/** The split rows: context on both sides, a run of removed lines beside the run of added lines after it, the shorter
 *  side padded. */
export function splitRows(rows: Row[]): SplitRow[] {
  const out: SplitRow[] = [];
  for (let i = 0; i < rows.length;) {
    const r = rows[i];
    if (r.t === "gap" || r.t === "header") { out.push(r); i++; continue; }
    if (r.t === "ctx") { out.push({ t: "pair", left: r, right: r }); i++; continue; }
    const dels: Line[] = [], adds: Line[] = [];
    while (i < rows.length && rows[i].t === "del") dels.push(rows[i++] as Line);
    while (i < rows.length && rows[i].t === "add") adds.push(rows[i++] as Line);
    for (let k = 0; k < Math.max(dels.length, adds.length); k++) out.push({ t: "pair", left: dels[k], right: adds[k] });
  }
  return out;
}

/** How many lines one click opens in a gap. */
export const GAP_STEP = 200;

/** The rows with the gap at `index` opened by `lines` (the unchanged text, from its first line on): up to GAP_STEP
 *  lines become context rows and what is left stays a gap. */
export function openGap(rows: Row[], index: number, lines: string[]): Row[] {
  const g = rows[index];
  if (!g || g.t !== "gap") return rows;
  const k = Math.min(lines.length, GAP_STEP, g.oldTo - g.oldFrom + 1);
  const shown: Row[] = lines.slice(0, k).map((text, j) => ({ t: "ctx", old: g.oldFrom + j, new: g.newFrom + j, text }));
  const rest: Row[] = g.oldFrom + k <= g.oldTo ? [{ t: "gap", oldFrom: g.oldFrom + k, oldTo: g.oldTo, newFrom: g.newFrom + k, newTo: g.newTo }] : [];
  return [...rows.slice(0, index), ...shown, ...rest, ...rows.slice(index + 1)];
}

/** A gap's size in lines, for its label. */
export const gapSize = (g: Gap) => Math.max(g.oldTo - g.oldFrom, g.newTo - g.newFrom) + 1;
