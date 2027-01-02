// Run: pnpm check
import assert from "node:assert/strict";
import { Chunks, MAX_CHARS, MAX_PX, MAX_SHOWN, PAGE, absPath, lineAt, nextGap, pageFirst, pageLast, pageOf, readRanges, scrollFor, scrollHeight, shownWidth, toChunk, wanted } from "./pages.ts";

// the grid
assert.equal(pageOf(1), 0);
assert.equal(pageOf(400), 0);
assert.equal(pageOf(401), 1);
assert.deepEqual([pageFirst(2), pageLast(2)], [801, 1200]);

// a window's text becomes its lines; the last line of a file may have no newline, CRLF loses its CR
assert.deepEqual(toChunk("a\nb\n", [1, 2], null).lines, ["a", "b"]);
assert.deepEqual(toChunk("a\nb", [1, 2], null).lines, ["a", "b"]);
assert.deepEqual(toChunk("a\n\n", [1, 2], null).lines, ["a", ""]);
assert.deepEqual(toChunk("a\r\nb\r\n", [5, 6], null).lines, ["a", "b"]);
assert.equal(toChunk("xxxx", [3, 3], "line").cut, 3, "a clipped long line is marked");

// a byte-cut page: the follow-up starts after the window the server sent, not at the next grid page
const c = new Chunks();
c.put({ start: 1, end: 150, lines: Array.from({ length: 150 }, (_, i) => `l${i + 1}`) });
assert.deepEqual(nextGap(c, 1, 400, 10_000), [151, 400]);
c.put({ start: 151, end: 400, lines: Array.from({ length: 250 }, (_, i) => `l${i + 151}`) });
assert.equal(nextGap(c, 1, 400, 10_000), null, "the grid page is whole");
assert.equal(c.line(151), "l151");
assert.deepEqual(nextGap(c, 300, 900, 10_000), [401, 800], "one grid page at a time");
assert.deepEqual(nextGap(c, 300, 900, 500), [401, 500], "never past the end");
c.put({ start: 601, end: 800, lines: [] });
assert.deepEqual(nextGap(c, 401, 900, 10_000), [401, 600], "stops before a loaded chunk");

// the visible page and one either side
assert.deepEqual(wanted(1000, 1040, 5000), [600, 1440]);
assert.deepEqual(wanted(1, 40, 100), [1, 100]);

// over the budget, the chunk farthest from the wanted lines goes first, and wanted ones stay
const far = new Chunks(1000, 100);
far.keep = [401, 800];
for (const p of [0, 1, 2, 3]) far.put({ start: pageFirst(p), end: pageLast(p), lines: Array.from({ length: PAGE }, () => "x") });
assert.ok(far.held <= 1000, `${far.held} characters held`);
assert.ok(far.has(401), "the wanted chunk stays");
assert.ok(!far.has(1201), "the farthest went first");
const pinned = new Chunks(10, 100);
pinned.keep = [1, 800];
pinned.put({ start: 1, end: 400, lines: Array.from({ length: PAGE }, () => "y") });
pinned.put({ start: 401, end: 800, lines: Array.from({ length: PAGE }, () => "y") });
assert.equal(pinned.size, 2, "wanted chunks are held past the budget");
assert.ok(pinned.full, "and the pane stops reading ahead");

// the widest line sets the scroll width: tabs count 8, a line past MAX_SHOWN counts its shown start
assert.equal(shownWidth("abc"), 3);
assert.equal(shownWidth("\tx"), 9);
assert.equal(shownWidth("z".repeat(MAX_SHOWN + 5)), MAX_SHOWN + 40);
far.put({ start: 5000, end: 5000, lines: ["w".repeat(120)] });
assert.ok(far.widest >= 120);

// a file whose pages the server cuts at 64 KB: 2,500 lines of 3 KB (7.5 MB), and 50 lines of 100 KB. Reading settles:
// the visible lines load and stay, and the reads stop instead of evicting and re-reading forever
const simulate = (lineLen: number, lines: number, first: number, rows: number) => {
  const c = new Chunks();
  const serve = (a: number, b: number) => {
    // the server's window: at most 400 lines and 64 KB, one over-long line cut on its own
    let end = a;
    let bytes = Math.min(lineLen, 65536);
    while (end < b && end - a + 1 < PAGE && bytes + lineLen <= 65536) { end++; bytes += lineLen; }
    const n = Math.min(lineLen, 65536);
    c.put({ start: a, end, lines: Array.from({ length: end - a + 1 }, () => "q".repeat(n)) });
  };
  const last = Math.min(lines, first + rows);
  let reads = 0;
  for (;;) {
    let g: [number, number] | null = null;
    for (const [a, b] of readRanges(c, first, last, lines)) { g = nextGap(c, a, b, lines); if (g) break; }
    if (!g) break;
    serve(g[0], g[1]);
    assert.ok(++reads < 500, `reads settle (${lineLen}-character lines)`);
  }
  for (let i = first; i <= last; i++) assert.ok(c.line(i) !== undefined, `line ${i} is loaded`);
  assert.ok(c.held <= MAX_CHARS + 80 * 65537, `${c.held} characters held`);
  return reads;
};
simulate(3000, 2500, 1, 40);
simulate(3000, 2500, 1200, 40);
simulate(100_000, 50, 1, 40);
simulate(40, 100_000, 50_000, 40);

// scrolling: exact below the cap, proportional above it, and the two directions agree
const rowH = 20;
assert.equal(scrollHeight(1000, rowH), 20_000);
assert.equal(lineAt(200, 600, 1000, rowH), 11);
assert.equal(scrollFor(11, 600, 1000, rowH), 200);
const huge = 5_000_000; // 100M px of rows
assert.equal(scrollHeight(huge, rowH), MAX_PX);
for (const line of [1, 2, 1234, 2_500_000, huge - 100]) {
  const top = scrollFor(line, 600, huge, rowH);
  assert.ok(top >= 0 && top <= MAX_PX, `${line} maps inside the scroll area`);
  assert.ok(Math.abs(lineAt(top, 600, huge, rowH) - line) <= 1, `${line} round-trips`);
}
assert.equal(lineAt(MAX_PX, 600, huge, rowH), huge - 600 / rowH + 1, "the bottom shows the last lines");
assert.equal(PAGE, 400);

// copy path: one repo keeps bare paths, several prefix the repo's name
assert.equal(absPath("src/a.ts", [{ name: "app", path: "/w/app/" }]), "/w/app/src/a.ts");
assert.equal(absPath("web/src/a.ts", [{ name: "api", path: "/w/api" }, { name: "web", path: "/w/web" }]), "/w/web/src/a.ts");
assert.equal(absPath("x/a.ts", [{ name: "api", path: "/w/api" }, { name: "web", path: "/w/web" }]), "x/a.ts");

console.log("code pages ok");
