// The code pane's pager (SRV-08 /source): which lines to ask for, what is already loaded, and how a scroll position maps
// to a line. Pure, so pages.check.ts runs it without a browser.
//
// A page is 400 lines on a fixed grid (1-400, 401-800, …). The server may cut one short at 64 KB; the rest of that grid
// page is then asked for from the line after the window it sent, so a chunk is keyed by its own first line. At most
// MAX_CHUNKS chunks are kept per pane (about 2 MB), the least recently used dropped first. A file taller than MAX_PX
// pixels scrolls proportionally: the scrollbar maps to a line, not a pixel, so a million-line file still scrolls.

export const PAGE = 400;
export const MAX_CHUNKS = 32;
export const MAX_PX = 15_000_000;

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

/** Loaded chunks, least recently used first. A Map keeps insertion order, so a touch is a delete and a set. */
export class Chunks {
  private m = new Map<number, Chunk>();
  readonly max: number;
  constructor(max = MAX_CHUNKS) { this.max = max; }
  get size() { return this.m.size; }
  put(c: Chunk) {
    this.m.delete(c.start);
    this.m.set(c.start, c);
    while (this.m.size > this.max) this.m.delete(this.m.keys().next().value!);
  }
  /** The chunk holding `line`, marked as used. O(chunks), at most 32. */
  at(line: number): Chunk | undefined {
    for (const c of this.m.values()) {
      if (line >= c.start && line <= c.end) { this.m.delete(c.start); this.m.set(c.start, c); return c; }
    }
    return undefined;
  }
  /** Without marking it used (rendering reads many lines a frame). */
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
