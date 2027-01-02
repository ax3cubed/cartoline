// Run: pnpm check
import assert from "node:assert/strict";
import type { DiffHunk } from "../api/types.gen.ts";
import { GAP_STEP, gapSize, inlineRows, openGap, splitRows, type Line, type Row } from "./diffRows.ts";

const hunk = (old_start: number, old_len: number, new_start: number, new_len: number, lines: string[], long_line = false): DiffHunk =>
  ({ old_start, old_len, new_start, new_len, lines, long_line, truncated: false });
const nums = (rows: Row[]) => rows.map((r) => (r.t === "gap" ? `gap ${r.oldFrom}-${r.oldTo}/${r.newFrom}-${r.newTo}` : r.t === "header" ? r.text : `${r.t} ${r.old ?? ""}:${r.new ?? ""} ${r.text}`));

// a modify in the middle: a gap above, the numbered lines, a gap below up to the totals
const mod = inlineRows([hunk(4, 3, 4, 3, [" c", "-d", "+D", " e"])], { old: 20, new: 20 });
assert.deepEqual(nums(mod), ["gap 1-3/1-3", "@@ -4,3 +4,3 @@", "ctx 4:4 c", "del 5: d", "add :5 D", "ctx 6:6 e", "gap 7-20/7-20"]);

// an added file: new numbers only, no gaps
assert.deepEqual(nums(inlineRows([hunk(0, 0, 1, 2, ["+a", "+b"])], { old: 0, new: 2 })), ["@@ -0,0 +1,2 @@", "add :1 a", "add :2 b"]);
// one group over the server's caps comes as pieces over several pages, each header naming its own lines: they join
// with no gap between them (here an added file cut after 2 lines, and a deleted one cut inside its removed run)
assert.deepEqual(nums(inlineRows([hunk(0, 0, 1, 2, ["+a", "+b"]), hunk(0, 0, 3, 1, ["+c"])], { old: 0, new: 3 })),
  ["@@ -0,0 +1,2 @@", "add :1 a", "add :2 b", "@@ -0,0 +3,1 @@", "add :3 c"]);
assert.deepEqual(nums(inlineRows([hunk(1, 2, 0, 0, ["-a", "-b"]), hunk(3, 1, 0, 0, ["-c"])], { old: 3, new: 0 })),
  ["@@ -1,2 +0,0 @@", "del 1: a", "del 2: b", "@@ -3,1 +0,0 @@", "del 3: c"]);
// a deleted file: old numbers only
assert.deepEqual(nums(inlineRows([hunk(1, 2, 0, 0, ["-a", "-b"])], { old: 2, new: 0 })), ["@@ -1,2 +0,0 @@", "del 1: a", "del 2: b"]);
// an insert-only hunk names the line before it, and the lines after shift
assert.deepEqual(nums(inlineRows([hunk(2, 0, 3, 1, ["+x"]), hunk(8, 1, 9, 1, ["-y", "+Y"])])), [
  "gap 1-2/1-2", "@@ -2,0 +3,1 @@", "add :3 x", "gap 3-7/4-8", "@@ -8,1 +9,1 @@", "del 8: y", "add :9 Y",
]);
// no totals (a page with more to come): no trailing gap
assert.equal(inlineRows([hunk(1, 1, 1, 1, ["-a", "+b"])]).at(-1)!.t, "add");

// split: an uneven run pads the shorter side, context sits on both
const split = splitRows(inlineRows([hunk(1, 3, 1, 2, [" k", "-a", "-b", "+A", " z"])]));
const cell = (l?: Line) => (l ? `${l.t}:${l.text}` : "-");
assert.deepEqual(split.map((r) => (r.t === "pair" ? `${cell(r.left)} | ${cell(r.right)}` : r.t)), [
  "header", "ctx:k | ctx:k", "del:a | add:A", "del:b | -", "ctx:z | ctx:z",
]);
const onlyAdds = splitRows(inlineRows([hunk(0, 0, 1, 2, ["+a", "+b"])]));
assert.deepEqual(onlyAdds.map((r) => (r.t === "pair" ? `${cell(r.left)} | ${cell(r.right)}` : r.t)), ["header", "- | add:a", "- | add:b"]);

// a gap opens in steps, numbering its lines on both sides
const rows = inlineRows([hunk(500, 1, 500, 1, ["-x", "+y"])]);
assert.equal(gapSize(rows[0] as never), 499);
const opened = openGap(rows, 0, Array.from({ length: 499 }, (_, i) => `u${i + 1}`));
assert.equal(opened.filter((r) => r.t === "ctx").length, GAP_STEP);
assert.deepEqual(nums(opened.slice(0, 2)), ["ctx 1:1 u1", "ctx 2:2 u2"]);
assert.deepEqual(nums([opened[GAP_STEP]]), [`gap ${GAP_STEP + 1}-499/${GAP_STEP + 1}-499`]);
assert.equal(openGap(rows, 1, ["x"]), rows, "only a gap opens");

// the long-line and cut flags reach the header
const flagged = inlineRows([hunk(1, 1, 1, 1, ["-a", "+b"], true)]);
assert.equal(flagged[0].t === "header" && flagged[0].long, true);

console.log("code diff rows ok");
