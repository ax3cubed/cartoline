// What changed inside a changed line: the common start and end of a removed line and the added line beside it are
// trimmed, and the middle of each is marked. O(n) in the line's length, run only for rows in view, and only for lines
// under MAX_INTRALINE characters, so a minified line never costs a frame.

export const MAX_INTRALINE = 500;

/** `[start, end)` of the changed middle of `a` and of `b`, or null when either is too long or they are equal. */
export function intraline(a: string, b: string): { a: [number, number]; b: [number, number] } | null {
  if (a === b || a.length > MAX_INTRALINE || b.length > MAX_INTRALINE) return null;
  let p = 0;
  const max = Math.min(a.length, b.length);
  while (p < max && a.charCodeAt(p) === b.charCodeAt(p)) p++;
  let s = 0;
  while (s < max - p && a.charCodeAt(a.length - 1 - s) === b.charCodeAt(b.length - 1 - s)) s++;
  return { a: [p, a.length - s], b: [p, b.length - s] };
}
