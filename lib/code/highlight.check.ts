// Run: pnpm check
import assert from "node:assert/strict";
import { langOf, tokenize, tokenizeLines, type Token } from "./highlight.ts";

const kinds = (t: Token[]) => t.filter(([k]) => k).map(([k, s]) => `${k}:${s}`);
const text = (t: Token[]) => t.map(([, s]) => s).join("");
const ts = langOf("src/app.tsx");

// a line's tokens put back together are the line, and keywords, numbers, strings and comments are found
const line = `export const x = 42; // the answer`;
const r = tokenize(line, ts);
assert.equal(text(r.tokens), line);
assert.deepEqual(kinds(r.tokens), ["k:export", "k:const", "n:42", "c:// the answer"]);
assert.equal(r.state, null);

// escaped quotes stay inside the string
assert.deepEqual(kinds(tokenize(String.raw`const s = "a \" b"; if`, ts).tokens), ["k:const", String.raw`s:"a \" b"`, "k:if"]);
// an unclosed one-line string ends at the line's end and doesn't carry
assert.equal(tokenize(`x = "open`, ts).state, null);

// a block comment and a template literal carry across lines
const block = tokenizeLines(["a /* one", "two", "three */ return 1"], ts);
assert.deepEqual(block.tokens.map(kinds), [["c:/* one"], ["c:two"], ["c:three */", "k:return", "n:1"]]);
assert.equal(block.state, null);
const tpl = tokenizeLines(["const t = `a", "${b} \\` still", "end` + 1"], ts);
assert.deepEqual(tpl.tokens.map(kinds)[1], ["s:${b} \\` still"]);
assert.deepEqual(tpl.tokens.map(kinds)[2], ["s:end`", "n:1"]);

// python triple quotes and # comments; an identifier with digits isn't a number
const py = langOf("a.py");
assert.deepEqual(kinds(tokenize(`def f(x1): # note`, py).tokens), ["k:def", "c:# note"]);
const doc = tokenizeLines([`"""doc`, `still"""`, `pass`], py);
assert.deepEqual(doc.tokens.map(kinds), [[`s:"""doc`], [`s:still"""`], ["k:pass"]]);

// language by extension, and plain text for an unknown one
assert.ok(langOf("main.go") && langOf("lib.rs") && langOf("A.java") && langOf("x.cs") && langOf("c.yaml") && langOf("c.toml") && langOf("run.sh") && langOf("README.md") && langOf("p.json") && langOf("i.php"));
assert.equal(langOf("notes.txt"), null);
assert.equal(langOf("LICENSE"), null);
assert.deepEqual(tokenize("if x", null).tokens, [["", "if x"]], "plain text is one token");
assert.deepEqual(kinds(tokenize("fn main() { let s = \"x\"; }", langOf("a.rs")).tokens), ["k:fn", "k:let", `s:"x"`]);

// Rust: a char literal holding a double quote doesn't open a string, and a lifetime isn't a char
const rs = langOf("lexer.rs");
const lex = tokenizeLines([`if c == '"' {`, `    let s = "x"; // after`], rs);
assert.deepEqual(lex.tokens.map(kinds), [["k:if", `s:'"'`], ["k:let", `s:"x"`, "c:// after"]]);
assert.equal(lex.state, null);
assert.deepEqual(kinds(tokenize(String.raw`match c { '\\' => 1, '\'' => 2, '\u{1F600}' => 3 }`, rs).tokens),
  ["k:match", String.raw`s:'\\'`, "n:1", String.raw`s:'\''`, "n:2", String.raw`s:'\u{1F600}'`, "n:3"]);
assert.deepEqual(kinds(tokenize(`fn f<'a>(x: &'a str) -> char { 'x' }`, rs).tokens), ["k:fn", "s:'x'"]);
assert.equal(text(tokenize(`'a: loop { break 'a; }`, rs).tokens), `'a: loop { break 'a; }`);

// a 64 KB line is tokenised in linear time: a quadratic scan of it would take seconds
const big = `${"const a = 1; ".repeat(5000)}"${"x".repeat(1000)}" // end`;
const t0 = performance.now();
const b = tokenize(big, ts);
const ms = performance.now() - t0;
assert.equal(text(b.tokens), big);
assert.ok(ms < 200, `64 KB took ${ms.toFixed(0)} ms`);

console.log("code highlight ok");
