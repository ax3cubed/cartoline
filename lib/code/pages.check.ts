// Run: pnpm check
import assert from "node:assert/strict";
import { Chunks, MAX_CHUNKS, MAX_PX, PAGE, absPath, lineAt, nextGap, pageFirst, pageLast, pageOf, scrollFor, scrollHeight, toChunk, wanted } from "./pages.ts";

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

// the least recently used chunk goes first, and a lookup counts as a use
const lru = new Chunks();
for (let p = 0; p < MAX_CHUNKS; p++) lru.put({ start: pageFirst(p), end: pageLast(p), lines: [] });
assert.ok(lru.at(1), "touch the first");
lru.put({ start: pageFirst(MAX_CHUNKS), end: pageLast(MAX_CHUNKS), lines: [] });
assert.equal(lru.size, MAX_CHUNKS);
assert.ok(lru.has(1), "the touched chunk stays");
assert.ok(!lru.has(pageFirst(1)), "the oldest untouched one went");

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
