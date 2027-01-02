// Run: pnpm check
import assert from "node:assert/strict";
import { MAX_INTRALINE, intraline } from "./intraline.ts";

assert.deepEqual(intraline("const a = 1;", "const a = 22;"), { a: [10, 11], b: [10, 12] }, "the common prefix and suffix are trimmed");
assert.deepEqual(intraline("abc", "abXc"), { a: [2, 2], b: [2, 3] }, "an insertion is an empty range on the old side");
assert.deepEqual(intraline("aaa", "aa"), { a: [2, 3], b: [2, 2] }, "the prefix and suffix never overlap");
assert.equal(intraline("same", "same"), null);
assert.equal(intraline("x".repeat(MAX_INTRALINE + 1), "y"), null, "long lines are left whole");
assert.ok(intraline("x".repeat(MAX_INTRALINE), "y"));

console.log("code intraline ok");
