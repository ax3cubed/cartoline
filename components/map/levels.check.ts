// FE-08 and FE-09: the zoom-to-level rule, bundle widths, roll-ups, layout and compare. Run with `pnpm check`.
import assert from "node:assert/strict";
import { bundleWidth, compare, hasLayout, layout, levelAfter, levelFor, owners, placeOf, rollUp, type Structure } from "./levels.ts";
import type { GraphSlice } from "../../lib/api/types.gen.ts";

// zoom to level (board 00): fit is 50%; service below 60%, module 60–140%, file above
assert.equal(levelFor(1), "service");
assert.equal(levelFor(50 / 59.9), "service");
assert.equal(levelFor(50 / 60), "module");
assert.equal(levelFor(50 / 140), "module");
assert.equal(levelFor(50 / 141), "file");
assert.equal(levelFor(0.05), "file");

// hysteresis: a level changes only once the zoom is 6% past a mark, either way
{
  const at = (pct: number) => 50 / pct;
  assert.equal(levelAfter(at(61), "service"), "service", "just past 60% stays at service");
  assert.equal(levelAfter(at(63.7), "service"), "module");
  assert.equal(levelAfter(at(59), "module"), "module", "just under 60% stays at module");
  assert.equal(levelAfter(at(56.3), "module"), "service");
  assert.equal(levelAfter(at(145), "module"), "module", "just past 140% stays at module");
  assert.equal(levelAfter(at(148.5), "module"), "file");
  assert.equal(levelAfter(at(135), "file"), "file", "just under 140% stays at file");
  assert.equal(levelAfter(at(131), "file"), "module");
  assert.equal(levelAfter(at(40), "file"), "service", "a jump across both marks lands where levelFor says");
  assert.equal(levelAfter(at(300), "service"), "file");
  // away from the marks, or already at the level levelFor names, it is levelFor
  for (const pct of [10, 30, 50, 55, 66, 100, 130, 150, 220, 400, 60, 140]) {
    for (const lv of ["service", "module", "file"] as const) {
      const near = Math.abs(pct - 60) <= 60 * 0.06 || Math.abs(pct - 140) <= 140 * 0.06;
      if (!near) assert.equal(levelAfter(at(pct), lv), levelFor(at(pct)), `${pct}% from ${lv}`);
    }
    assert.equal(levelAfter(at(pct), levelFor(at(pct))), levelFor(at(pct)));
  }
}

// bundle width: proportional to the square root of the count, never under one link's width
assert.equal(bundleWidth(1), 1);
assert.equal(bundleWidth(9, 2), 6);
assert.equal(bundleWidth(0), 1);

let seed = 11;
const rnd = (n: number) => { seed = (seed * 1103515245 + 12345) & 0x7fffffff; return seed % n; };
const st: Structure = {
  services: [
    { id: "s1", kind: "service", name: "root", path: "", service: "s1" },
    { id: "s2", kind: "service", name: "billing", path: "billing", service: "s2" },
    { id: "s3", kind: "service", name: "shared", path: "shared", service: "s3" },
  ],
  modules: [
    { id: "m1", kind: "module", name: "pay", path: "billing/src/pay", service: "s2" },
    { id: "m2", kind: "module", name: "inv", path: "billing/src/inv", service: "s2" },
    { id: "m3", kind: "module", name: "ev", path: "shared/ev", service: "s3" },
    { id: "m4", kind: "module", name: "auth", path: "auth/src", service: "s1" },
  ],
};
const dirs = ["billing/src/pay", "billing/src/inv", "billing", "shared/ev", "shared", "auth/src", "auth", "tools"];

function slice(n: number, m: number, tag = ""): GraphSlice {
  const name = Array.from({ length: n }, (_, i) => `${dirs[rnd(dirs.length)]}/f${i}${tag}.ts`);
  const from = Array.from({ length: m }, () => rnd(n)), to = Array.from({ length: m }, () => rnd(n));
  return {
    lod: "file",
    nodes: { id: name.map((_, i) => `n${i}`), kind: name.map(() => "file"), name, parent: name.map(() => -1), children: name.map(() => 0), size: name.map(() => 1), x: name.map(() => 0), y: name.map(() => 0) },
    links: { id: from.map((_, j) => `l${j}`), from, to, kind: from.map(() => "imports"), level: from.map(() => "exact"), score: from.map(() => 1), corrected: from.map(() => false), weight: from.map(() => 1), added_seq: from.map((_, j) => j), removed_seq: from.map(() => -1) },
  };
}

// every file has an owner; a module's files belong to that module's service
{
  const s = slice(40, 0);
  const own = owners(s, st);
  s.nodes.name.forEach((p, i) => {
    assert.ok(own.service[i] >= 0, `${p} has a service`);
    if (p.startsWith("billing/src/pay/")) { assert.equal(st.modules[own.module[i]].id, "m1"); assert.equal(st.services[own.service[i]].id, "s2"); }
    if (p.startsWith("auth/src/")) assert.equal(st.services[own.service[i]].id, "s1", "a module's service wins over the path");
    if (p.startsWith("tools/")) { assert.equal(own.module[i], -1); assert.equal(st.services[own.service[i]].id, "s1"); }
  });
}

// property: a bundle's count is the sum of its member links, and every link crossing two holders is in one bundle
for (let t = 0; t < 200; t++) {
  const s = slice(1 + rnd(50), rnd(150));
  const own = owners(s, st);
  for (const level of ["service", "module"] as const) {
    const r = rollUp(s, st, level, own);
    const holder = (f: number) => (level === "module" && own.module[f] >= 0 ? st.modules[own.module[f]].id : st.services[own.service[f]].id);
    const want = new Map<string, number>();
    s.links.from.forEach((a, j) => {
      const x = holder(a), y = holder(s.links.to[j]);
      if (x !== y) want.set(`${x}>${y}`, (want.get(`${x}>${y}`) ?? 0) + 1);
    });
    const got = new Map(r.links.id.map((id, j) => [id, r.links.weight[j]]));
    assert.deepEqual(got, want, `${level} bundles equal their member links`);
    assert.equal(r.nodes.size.reduce((a, b) => a + b, 0), s.nodes.id.length, `${level} sizes count every file once`);
    r.links.from.forEach((a, j) => assert.notEqual(a, r.links.to[j], "no link inside one node"));
  }
}

// layout: the same input gives the same positions; files sit inside their module's disc; no two services overlap
{
  const s = slice(300, 0);
  const a = layout(s, st), b = layout(structuredClone(s), structuredClone(st));
  assert.deepEqual([...a.files], [...b.files], "deterministic");
  assert.deepEqual([...a.services], [...b.services]);
  const own = owners(s, st);
  s.nodes.id.forEach((id, f) => {
    const m = own.module[f];
    if (m < 0) return;
    const d = a.modules.get(st.modules[m].id)!, p = a.files.get(id)!;
    assert.ok(Math.hypot(p.x - d.x, p.y - d.y) <= d.r + 1e-9, `${id} inside its module`);
  });
  const sv = [...a.services.values()];
  for (let i = 0; i < sv.length; i++) for (let j = i + 1; j < sv.length; j++) assert.ok(Math.hypot(sv[i].x - sv[j].x, sv[i].y - sv[j].y) >= sv[i].r + sv[j].r - 1e-9, "services don't overlap");
  // a file gone by now still gets a seat inside its holder
  const gone = placeOf(a, "n-gone", "file", "m1"), d = a.modules.get("m1")!;
  assert.ok(Math.hypot(gone.x - d.x, gone.y - d.y) <= d.r, "a gone file sits in its module");
}

// stored positions (I2): the index's discs and file places win; with none, the fallback above lays out
{
  const s = slice(60, 0);
  assert.equal(hasLayout(s), false, "a slice at 0, 0 has no layout");
  s.nodes.x = s.nodes.id.map((_, i) => (i === 3 ? 0 : 100 + i));
  s.nodes.y = s.nodes.id.map((_, i) => (i === 3 ? 0 : -i));
  assert.ok(hasLayout(s));
  const lv = (lod: "service" | "module", ids: string[]): GraphSlice => ({
    lod,
    nodes: { id: ids, kind: ids.map(() => lod), name: ids, parent: ids.map(() => -1), children: ids.map(() => 0), size: ids.map((_, i) => 10 + i), x: ids.map((_, i) => 1000 * (i + 1)), y: ids.map(() => 7) },
    links: { id: [], from: [], to: [], kind: [], level: [], score: [], corrected: [], weight: [], added_seq: [], removed_seq: [] },
  });
  const served = { service: lv("service", ["s1", "s2", "s3"]), module: lv("module", ["m1", "m2", "m3", "m4"]) };
  const a = layout(s, st, undefined, served), b = layout(structuredClone(s), structuredClone(st), undefined, structuredClone(served));
  assert.deepEqual([...a.files], [...b.files], "deterministic");
  assert.deepEqual(a.services.get("s2"), { x: 2000, y: 7, r: 11 }, "a service sits on the index's disc");
  assert.deepEqual(a.modules.get("m4"), { x: 4000, y: 7, r: 13 }, "a module sits on the index's disc");
  assert.deepEqual(a.box, { x: [1000 - 10, 3000 + 12], y: [7 - 12, 7 + 12] }, "the box is the index's services");
  assert.deepEqual(a.files.get("n5"), { x: 105, y: -5 }, "a placed file sits where the index put it");
  // a file the index hasn't placed gets a seat in its holder's disc from the index
  const own = owners(s, st), p = a.files.get("n3")!;
  const d = own.module[3] >= 0 ? a.modules.get(st.modules[own.module[3]].id)! : a.services.get(st.services[own.service[3]].id)!;
  assert.ok(Math.hypot(p.x - d.x, p.y - d.y) <= d.r, "an unplaced file sits in its holder");
  // served levels without positions leave the fallback in charge
  const flat = { service: lv("service", ["s1"]), module: lv("module", []) };
  flat.service.nodes.x = [0];
  flat.service.nodes.y = [0];
  assert.deepEqual([...layout(s, st, undefined, flat).services], [...layout(s, st).services], "no stored discs: the fallback's");
}

// compare: added, removed, changed and unchanged by id
{
  const A = slice(20, 30), B = structuredClone(A);
  // B drops file 0 (and its links), adds a file and a link, and doubles one link's weight
  const keep = B.links.from.map((f, j) => f !== 0 && B.links.to[j] !== 0);
  const cut = <T,>(xs: T[]) => xs.filter((_, j) => keep[j]);
  B.links = { id: cut(B.links.id), from: cut(B.links.from), to: cut(B.links.to), kind: cut(B.links.kind), level: cut(B.links.level), score: cut(B.links.score), corrected: cut(B.links.corrected), weight: cut(B.links.weight), added_seq: cut(B.links.added_seq), removed_seq: cut(B.links.removed_seq) };
  B.nodes.id[0] = "n-new";
  B.links.id.push("l-new"); B.links.from.push(1); B.links.to.push(2); B.links.kind.push("imports"); B.links.level.push("exact"); B.links.score.push(1); B.links.corrected.push(false); B.links.weight.push(1); B.links.added_seq.push(99); B.links.removed_seq.push(-1);
  if (B.links.id.length > 1) B.links.weight[0] = 2;
  const c = compare(A, B);
  const st2 = (id: string) => c.node[c.slice.nodes.id.indexOf(id)];
  assert.equal(st2("n-new"), "added");
  assert.equal(st2("n0"), "removed");
  assert.equal(c.link[c.slice.links.id.indexOf("l-new")], "added");
  assert.equal(c.slice.links.id.length, new Set([...A.links.id, ...B.links.id]).size, "the union of both");
  for (let j = 0; j < A.links.id.length; j++) if (!keep[j]) assert.equal(c.link[c.slice.links.id.indexOf(A.links.id[j])], "removed");
  const same = compare(A, A);
  assert.ok(same.node.every((x) => x === "unchanged") && same.link.every((x) => x === "unchanged"), "a slice compared with itself is unchanged");
}

console.log("levels ok");
