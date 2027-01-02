// Run: pnpm check
import assert from "node:assert/strict";
import { readTarget, writeTarget } from "./target.ts";

assert.deepEqual(readTarget("#code=n12&line=40"), { kind: "code", node: "n12", line: 40 });
assert.deepEqual(readTarget("#commit=abc1234&diff=n7&dsha=ABCDEF12&dmode=split"), { kind: "diff", node: "n7", dsha: "abcdef12", base: undefined, dmode: "split" });
assert.equal(readTarget("#focus=n1"), null);
assert.equal(readTarget("#code=../etc"), null, "an id that isn't one is dropped");
assert.deepEqual(readTarget("#code=n1&line=-3"), { kind: "code", node: "n1", line: undefined });
assert.deepEqual(readTarget("#diff=n1&dsha=zz&base=<x>"), { kind: "diff", node: "n1", dsha: undefined, base: undefined, dmode: undefined });

// the other keys survive, in their order; the overlay's own are replaced or removed
assert.equal(writeTarget("#focus=n1&code=n2&line=3&commit=abcd", { kind: "diff", node: "n2", dsha: "abcd" }), "focus=n1&commit=abcd&diff=n2&dsha=abcd");
assert.equal(writeTarget("focus=n1&diff=n2&dsha=abcd", null), "focus=n1");
assert.equal(writeTarget("", { kind: "code", node: "n9" }), "code=n9");

console.log("code target ok");
