// A small lexical highlighter for the code pane: comments, strings, keywords and numbers, one table per language. No
// dependency: nothing suitable is installed, and the app's CSP (script-src 'self', no wasm-unsafe-eval) rules out
// Shiki's WASM engine. It is loaded with the code pane's own chunk, so the map's bundle doesn't grow.
//
// Linear: each line is scanned once, left to right, with indexOf for the closers; no regex runs over a whole line.
// The lexer's state (inside a block comment or a multi-line string) carries from line to line. It is lexical only:
// after a jump into the middle of a file, a comment or string that opened on a page not yet loaded is coloured as code
// until that page loads, because its opening isn't known.

export type Tok = "c" | "s" | "k" | "n" | "";
/** A token: its kind ("" is plain) and its text. */
export type Token = [Tok, string];

/** Where a line ends: outside anything, or inside a comment or a string that closes with `close`. */
export type State = null | { kind: "c" | "s"; close: string; escapes: boolean };

interface Lang {
  line: string[];
  block: [string, string][];
  /** Quotes that end at the line's end. */
  quotes: string[];
  /** Quotes that may span lines, with whether a backslash escapes in them. */
  multi: [string, string, boolean][];
  keywords: Set<string>;
  /** `$` may start an identifier (JS, PHP, shell). */
  dollar?: boolean;
  /** `'x'` is a char literal and `'a` a lifetime or label (Rust): a quote that isn't a char literal is plain. */
  chars?: boolean;
}

const kw = (s: string) => new Set(s.split(" "));

const JS = kw("abstract as async await break case catch class const continue debugger declare default delete do else enum export extends false finally for from function get if implements import in instanceof interface keyof let new null of private protected public readonly return satisfies set static super switch this throw true try type typeof undefined var void while with yield");
const LANGS: Record<string, Lang> = {
  js: { line: ["//"], block: [["/*", "*/"]], quotes: ['"', "'"], multi: [["`", "`", true]], keywords: JS, dollar: true },
  go: { line: ["//"], block: [["/*", "*/"]], quotes: ['"', "'"], multi: [["`", "`", false]], keywords: kw("break case chan const continue default defer else fallthrough false for func go goto if import interface iota map nil package range return select struct switch true type var") },
  py: { line: ["#"], block: [], quotes: ['"', "'"], multi: [['"""', '"""', true], ["'''", "'''", true]], keywords: kw("and as assert async await break class continue def del elif else except False finally for from global if import in is lambda None nonlocal not or pass raise return self True try while with yield match case") },
  php: { line: ["//", "#"], block: [["/*", "*/"]], quotes: [], multi: [['"', '"', true], ["'", "'", true]], keywords: kw("abstract and array as break case catch class const continue declare default do echo else elseif empty endif endforeach extends false final finally fn for foreach function global if implements include interface instanceof isset list match namespace new null or private protected public readonly require return static switch this throw trait true try use var while yield"), dollar: true },
  rs: { line: ["//"], block: [["/*", "*/"]], quotes: [], multi: [['"', '"', true]], keywords: kw("as async await break const continue crate dyn else enum extern false fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait true type unsafe use where while"), chars: true },
  java: { line: ["//"], block: [["/*", "*/"]], quotes: ['"', "'"], multi: [['"""', '"""', true]], keywords: kw("abstract assert boolean break byte case catch char class const continue default do double else enum extends false final finally float for if implements import instanceof int interface long native new null package private protected public record return short static super switch synchronized this throw throws true try var void volatile while") },
  cs: { line: ["//"], block: [["/*", "*/"]], quotes: ['"', "'"], multi: [], keywords: kw("abstract as async await base bool break case catch class const continue default delegate do double else enum event explicit false finally for foreach get if implicit in int interface internal is lock namespace new null object out override params private protected public readonly record ref return sealed set static string struct switch this throw true try typeof using var virtual void while") },
  json: { line: [], block: [], quotes: ['"'], multi: [], keywords: kw("true false null") },
  yaml: { line: ["#"], block: [], quotes: ['"', "'"], multi: [], keywords: kw("true false null yes no on off") },
  toml: { line: ["#"], block: [], quotes: ['"', "'"], multi: [['"""', '"""', true], ["'''", "'''", false]], keywords: kw("true false") },
  sh: { line: ["#"], block: [], quotes: [], multi: [['"', '"', true], ["'", "'", false]], keywords: kw("if then else elif fi for in do done while until case esac function return local export set unset"), dollar: true },
  md: { line: [], block: [["<!--", "-->"]], quotes: [], multi: [], keywords: new Set() },
};
const EXT: Record<string, string> = {
  ts: "js", tsx: "js", js: "js", jsx: "js", mjs: "js", cjs: "js", mts: "js", cts: "js",
  go: "go", py: "py", pyi: "py", php: "php", rs: "rs", java: "java", kt: "java", cs: "cs",
  json: "json", jsonc: "js", yaml: "yaml", yml: "yaml", toml: "toml", sh: "sh", bash: "sh", zsh: "sh",
  md: "md", mdx: "md",
};

/** The language table for a path, or null for plain text. */
export function langOf(path: string): Lang | null {
  const base = path.split("/").pop() ?? "";
  const dot = base.lastIndexOf(".");
  if (dot < 0) return base === "Dockerfile" || base === "Makefile" ? LANGS.sh : null;
  const id = EXT[base.slice(dot + 1).toLowerCase()];
  return id ? LANGS[id] : null;
}

const isId = (c: number, dollar: boolean) => (c >= 97 && c <= 122) || (c >= 65 && c <= 90) || c === 95 || (c >= 48 && c <= 57) || (dollar && c === 36);
const isDigit = (c: number) => c >= 48 && c <= 57;

/** The index just past the closer `close` from `i`, or -1. With escapes, a backslash skips the next character. */
function closeAt(s: string, i: number, close: string, escapes: boolean): number {
  if (!escapes) { const j = s.indexOf(close, i); return j < 0 ? -1 : j + close.length; }
  for (let j = i; j < s.length; j++) {
    if (s.charCodeAt(j) === 92) { j++; continue; }
    if (s.startsWith(close, j)) return j + close.length;
  }
  return -1;
}

/** The end of a Rust char literal at `i` (a quote), or -1 for a lifetime or label: `'x'`, `'\''`, `'\\'`, `'\n'`,
 *  `'\x7f'`, `'\u{1F600}'`, and a character outside the BMP (two UTF-16 units). */
function charEnd(s: string, i: number): number {
  if (s.charCodeAt(i + 1) === 92) {
    const j = s.indexOf("'", i + 3); // the escaped character itself may be a quote
    return j > 0 && j - i <= 12 ? j + 1 : -1;
  }
  if (s.charCodeAt(i + 2) === 39 && s.charCodeAt(i + 1) !== 39) return i + 3;
  const hi = s.charCodeAt(i + 1);
  if (hi >= 0xd800 && hi <= 0xdbff && s.charCodeAt(i + 3) === 39) return i + 4;
  return -1;
}

/** One line's tokens and the state it leaves for the next. */
export function tokenize(line: string, lang: Lang | null, state: State = null): { tokens: Token[]; state: State } {
  if (!lang) return { tokens: [["", line]], state: null };
  const out: Token[] = [];
  let plain = "";
  const push = (k: Tok, t: string) => { if (plain) { out.push(["", plain]); plain = ""; } if (t) out.push([k, t]); };
  let i = 0;
  if (state) {
    const j = closeAt(line, 0, state.close, state.escapes);
    if (j < 0) return { tokens: [[state.kind, line]], state };
    push(state.kind, line.slice(0, j));
    i = j;
  }
  const n = line.length;
  outer: while (i < n) {
    const c = line.charCodeAt(i);
    for (const l of lang.line) if (line.startsWith(l, i)) { push("c", line.slice(i)); i = n; break outer; }
    for (const [open, close] of lang.block) {
      if (line.startsWith(open, i)) {
        const j = line.indexOf(close, i + open.length);
        if (j < 0) { push("c", line.slice(i)); return { tokens: out, state: { kind: "c", close, escapes: false } }; }
        push("c", line.slice(i, j + close.length)); i = j + close.length; continue outer;
      }
    }
    if (lang.chars && c === 39) {
      const j = charEnd(line, i);
      if (j < 0) plain += "'";
      else push("s", line.slice(i, j));
      i = j < 0 ? i + 1 : j;
      continue;
    }
    for (const [open, close, escapes] of lang.multi) {
      if (line.startsWith(open, i)) {
        const j = closeAt(line, i + open.length, close, escapes);
        if (j < 0) { push("s", line.slice(i)); return { tokens: out, state: { kind: "s", close, escapes } }; }
        push("s", line.slice(i, j)); i = j; continue outer;
      }
    }
    for (const q of lang.quotes) {
      if (line.startsWith(q, i)) {
        const j = closeAt(line, i + 1, q, true);
        const end = j < 0 ? n : j;
        push("s", line.slice(i, end)); i = end; continue outer;
      }
    }
    if (isDigit(c) && !(i > 0 && isId(line.charCodeAt(i - 1), !!lang.dollar))) {
      let j = i + 1;
      while (j < n && (isId(line.charCodeAt(j), false) || line.charCodeAt(j) === 46)) j++;
      push("n", line.slice(i, j)); i = j; continue;
    }
    if (isId(c, !!lang.dollar)) {
      let j = i + 1;
      while (j < n && isId(line.charCodeAt(j), !!lang.dollar)) j++;
      const w = line.slice(i, j);
      if (lang.keywords.has(w)) push("k", w); else plain += w;
      i = j; continue;
    }
    plain += line[i]; i++;
  }
  push("", "");
  return { tokens: out, state: null };
}

/** The tokens of consecutive lines, starting in `state`; returns the state after the last one. */
export function tokenizeLines(lines: string[], lang: Lang | null, state: State = null): { tokens: Token[][]; state: State } {
  const tokens: Token[][] = [];
  let s = state;
  for (const l of lines) { const r = tokenize(l, lang, s); tokens.push(r.tokens); s = r.state; }
  return { tokens, state: s };
}
