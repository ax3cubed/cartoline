// The code pane's pager (SRV-08 /source): which lines to ask for, what is already loaded, and how a scroll position maps
// to a line. Pure, so pages.check.ts runs it without a browser.
//
// A page is 400 lines on a fixed grid (1-400, 401-800, …). The server may cut one short at 64 KB; the rest of that grid
// page is then asked for from the line after the window it sent, so a chunk is keyed by its own first line. A pane
// keeps at most MAX_CHARS characters (about 4 MB as UTF-16) and MAX_CHUNKS chunks, whatever the lines' lengths. The
// chunks overlapping the lines the viewport wants are never dropped; past the budget the chunk farthest from them
// goes first, and the pane stops reading ahead once the budget is spent, so the loaded set settles instead of
// evicting what it just read. A file taller than MAX_PX pixels scrolls proportionally: the scrollbar maps to a line,
// not a pixel, so a million-line file still scrolls.

export const PAGE = 400;
export const MAX_CHARS = 2_000_000;
export const MAX_CHUNKS = 256;
export const MAX_PX = 15_000_000;
/** A line longer than this shows its start and how much was left out. */
export const MAX_SHOWN = 4000;

export type Truncated = "lines" | "bytes" | "line";

/** Lines `start..end` (1-based, inclusive) as the server sent them. `cut` marks a line over 64 KB that was clipped. */
export interface Chunk { start: number; end: number; lines: string[]; cut?: number }

/** The grid page a line is on (0-based), and that page's first and last line. */
export const pageOf = (line: number) => Math.floor((Math.max(1, line) - 1) / PAGE);
export const pageFirst = (p: number) => p * PAGE + 1;
export const pageLast = (p: number) => (p + 1) * PAGE;

/** Splits a window's text into its lines: the server's text ends with a newline unless it is the file's last line. */
export function toChunk(text: string, window: [number, number], truncated: Truncated | null): Chunk {
  const [start, end] = window;
  const lines = text.split("\n");
  if (lines.length > end - start + 1) lines.pop(); // the newline after the last line
  for (let i = 0; i < lines.length; i++) if (lines[i].endsWith("\r")) lines[i] = lines[i].slice(0, -1);
  return { start, end, lines, cut: truncated === "line" ? start : undefined };
}

/** How wide a line shows, in characters: a tab is up to 8, a line past MAX_SHOWN shows its start and a note. */
export function shownWidth(line: string): number {
  if (line.length > MAX_SHOWN) return MAX_SHOWN + 40;
  let w = line.length;
  for (let i = line.indexOf("\t"); i >= 0; i = line.indexOf("\t", i + 1)) w += 7;
  return w;
}

/** A chunk's size in characters. O(lines). */
const charsOf = (c: Chunk) => c.lines.reduce((n, l) => n + l.length + 1, 0);

/**
 * Loaded chunks, bounded in characters and in count. `keep` is the line range the viewport wants: a chunk overlapping
 * it is never dropped. Past the budget, the chunk farthest from `keep` goes first. Each operation is O(chunks), at
 * most MAX_CHUNKS.
 */
export class Chunks {
  private m = new Map<number, Chunk>();
  private sizes = new Map<number, number>();
  private chars = 0;
  /** The widest line loaded so far, in characters (see shownWidth): the pane's scroll width. Never shrinks. */
  widest = 0;
  keep: [number, number] = [1, 0];
  readonly maxChars: number;
  readonly maxChunks: number;
  constructor(maxChars = MAX_CHARS, maxChunks = MAX_CHUNKS) { this.maxChars = maxChars; this.maxChunks = maxChunks; }
  get size() { return this.m.size; }
  /** Characters held. */
  get held() { return this.chars; }
  /** At the budget: read what is in view, nothing more ahead. */
  get full() { return this.chars >= this.maxChars || this.m.size >= this.maxChunks; }
  put(c: Chunk) {
    this.drop(c.start);
    const n = charsOf(c);
    this.m.set(c.start, c);
    this.sizes.set(c.start, n);
    this.chars += n;
    for (const l of c.lines) { const w = shownWidth(l); if (w > this.widest) this.widest = w; }
    while (this.chars > this.maxChars || this.m.size > this.maxChunks) {
      const [a, b] = this.keep;
      let far: number | null = null, dist = -1;
      for (const d of this.m.values()) {
        if (d.end >= a && d.start <= b) continue;
        const x = d.end < a ? a - d.end : d.start - b;
        if (x > dist) { dist = x; far = d.start; }
      }
      if (far === null) break; // all of it is wanted: held until the viewport moves
      this.drop(far);
    }
  }
  private drop(start: number) {
    if (!this.m.delete(start)) return;
    this.chars -= this.sizes.get(start) ?? 0;
    this.sizes.delete(start);
  }
  /** The chunk holding `line`. */
  peek(line: number): Chunk | undefined {
    for (const c of this.m.values()) if (line >= c.start && line <= c.end) return c;
    return undefined;
  }
  line(n: number): string | undefined {
    const c = this.peek(n);
    return c ? c.lines[n - c.start] : undefined;
  }
  has(start: number) { return this.m.has(start); }
  all(): Chunk[] { return [...this.m.values()]; }
}

/**
 * The next request that fills lines `from..to`: the first line not loaded, up to the end of its grid page or the next
 * loaded line, whichever is first. `null` when all of them are loaded (or past the end).
 */
export function nextGap(chunks: Chunks, from: number, to: number, total: number): [number, number] | null {
  const hi = Math.min(to, total);
  let line = Math.max(1, from);
  while (line <= hi) {
    const c = chunks.peek(line);
    if (!c) {
      let end = Math.min(hi, pageLast(pageOf(line)));
      for (const d of chunks.all()) if (d.start > line && d.start <= end) end = d.start - 1;
      return [line, end];
    }
    line = c.end + 1;
  }
  return null;
}

/** The lines a viewport wants loaded: the visible ones and one page either side. */
export function wanted(first: number, last: number, total: number): [number, number] {
  return [Math.max(1, first - PAGE), Math.min(total, last + PAGE)];
}

/**
 * What a viewport showing `first..last` reads, in order: the visible lines, then (while the budget allows) the wanted
 * range around them. Sets the chunks' `keep` to the wanted range, so reading never drops what is in view.
 */
export function readRanges(chunks: Chunks, first: number, last: number, total: number): [number, number][] {
  const w = wanted(first, last, total);
  chunks.keep = w;
  return chunks.full ? [[first, last]] : [[first, last], w];
}

/** The scroll area's height for `total` rows of `rowH` px: real up to MAX_PX, then capped. */
export const scrollHeight = (total: number, rowH: number) => Math.min(total * rowH, MAX_PX);

/** The first visible line (1-based) at `scrollTop`. Proportional once the file is taller than MAX_PX. */
export function lineAt(scrollTop: number, viewport: number, total: number, rowH: number): number {
  if (total <= 0) return 1;
  if (total * rowH <= MAX_PX) return Math.min(total, Math.floor(scrollTop / rowH) + 1);
  const rows = Math.max(1, Math.floor(viewport / rowH));
  const range = Math.max(1, MAX_PX - viewport);
  const f = Math.min(1, Math.max(0, scrollTop / range));
  return Math.min(total, Math.round(f * Math.max(0, total - rows)) + 1);
}

/** The scrollTop that shows `line` first: the inverse of lineAt. */
export function scrollFor(line: number, viewport: number, total: number, rowH: number): number {
  if (total * rowH <= MAX_PX) return (Math.max(1, line) - 1) * rowH;
  const rows = Math.max(1, Math.floor(viewport / rowH));
  const span = Math.max(1, total - rows);
  return ((Math.max(1, line) - 1) / span) * Math.max(1, MAX_PX - viewport);
}

/** The file's absolute path on this machine, for "Copy path": a multi-repo index names a file `<repo>/<path>`. */
export function absPath(file: string, repos: { name: string; path: string }[]): string {
  if (repos.length === 1) return `${repos[0].path.replace(/\/$/, "")}/${file}`;
  const r = repos.find((x) => file.startsWith(`${x.name}/`));
  return r ? `${r.path.replace(/\/$/, "")}/${file.slice(r.name.length + 1)}` : file;
}
