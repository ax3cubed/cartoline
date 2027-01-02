// What the map's code overlay shows, and its hash keys (DESIGN.md, Hash schema): `code=<file id>&line=<n>` for the code
// pane, `diff=<file id>&dsha=<sha>&base=<sha>&dmode=inline|split` for the diff view. Pure, so target.check.ts runs it.
// A link is another person's input: ids and shas are checked for shape, and anything else is dropped.

export interface CodeTarget { kind: "code" | "diff"; node: string; line?: number; dsha?: string; base?: string; dmode?: "inline" | "split" }

const KEYS = ["code", "line", "diff", "dsha", "base", "dmode"];
const ID = /^n\d{1,18}$/;
const SHA = /^[0-9a-f]{4,64}$/;

/** The overlay a hash names, or null. */
export function readTarget(hash: string): CodeTarget | null {
  const p = new URLSearchParams(hash.replace(/^#/, ""));
  const sha = (k: string) => { const v = p.get(k)?.toLowerCase(); return v && SHA.test(v) ? v : undefined; };
  const code = p.get("code"), diff = p.get("diff");
  if (diff && ID.test(diff)) {
    const m = p.get("dmode");
    return { kind: "diff", node: diff, dsha: sha("dsha"), base: sha("base"), dmode: m === "split" || m === "inline" ? m : undefined };
  }
  if (code && ID.test(code)) {
    const line = Number(p.get("line"));
    return { kind: "code", node: code, line: Number.isInteger(line) && line > 0 ? line : undefined };
  }
  return null;
}

/** `hash` with the overlay's keys replaced by `t`'s (or removed), every other key kept in its order. */
export function writeTarget(hash: string, t: CodeTarget | null): string {
  const p = new URLSearchParams(hash.replace(/^#/, ""));
  for (const k of KEYS) p.delete(k);
  if (t?.kind === "code") { p.set("code", t.node); if (t.line) p.set("line", String(t.line)); }
  if (t?.kind === "diff") {
    p.set("diff", t.node);
    if (t.dsha) p.set("dsha", t.dsha);
    if (t.base) p.set("base", t.base);
    if (t.dmode) p.set("dmode", t.dmode);
  }
  return p.toString();
}
