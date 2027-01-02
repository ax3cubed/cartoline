// AI-10: the move of keys out of localStorage["cartoline:ai"]. Run: pnpm check
import assert from "node:assert/strict";
import { findLegacyKeys, LEGACY_KEY, migrateLegacyKeys } from "./aiMigrate.ts";

const store = (v?: string) => {
  const m = new Map<string, string>(v === undefined ? [] : [[LEGACY_KEY, v]]);
  return { getItem: (k: string) => m.get(k) ?? null, setItem: (k: string, x: string) => void m.set(k, x), m };
};
const fake = "not-a-real-key";

assert.equal(findLegacyKeys(null), null);
assert.equal(findLegacyKeys("{"), null);
assert.equal(findLegacyKeys('{"provider":"openai","model":"m"}'), null);

const s = store(JSON.stringify({ provider: "openai", model: "gpt", tier: 2, apiKey: fake, keys: { anthropic: fake, xai: fake } }));
const sent: unknown[] = [];
const r = await migrateLegacyKeys(s, async (b) => { sent.push(b); return { saved: ["anthropic", "openai"], skipped: ["xai"] }; });
assert.deepEqual(sent, [{ keys: [{ provider: "anthropic", key: fake }, { provider: "xai", key: fake }, { provider: "openai", key: fake }] }]);
assert.deepEqual(r, { found: ["anthropic", "xai", "openai"], saved: ["anthropic", "openai"], skipped: ["xai"] });
// no key field is left, the rest of the entry is
assert.deepEqual(JSON.parse(s.m.get(LEGACY_KEY)!), { provider: "openai", model: "gpt", tier: 2 });
assert.ok(!s.m.get(LEGACY_KEY)!.includes(fake));
// a second run finds nothing and posts nothing
assert.equal(await migrateLegacyKeys(s, async () => { throw new Error("posted"); }), null);

// a failed post leaves the entry for the next load
const t = store(JSON.stringify({ apiKey: fake }));
await assert.rejects(migrateLegacyKeys(t, async () => { throw new Error("offline"); }));
assert.ok(t.m.get(LEGACY_KEY)!.includes(fake));

// empty key fields are dropped without a request
const u = store(JSON.stringify({ apiKey: "", keys: {} }));
assert.deepEqual(await migrateLegacyKeys(u, async () => { throw new Error("posted"); }), { found: [], saved: [], skipped: [] });
assert.equal(u.m.get(LEGACY_KEY), "{}");

// Installed agents: the chip for each state, no key form, and choosing only when ready and not local-only.
{
  const { agentChip, agentModels, canChoose, hintParts } = await import("./agent.ts");
  assert.deepEqual(hintParts("run `codex login` in a terminal"), [
    { text: "run ", code: false }, { text: "codex login", code: true }, { text: " in a terminal", code: false },
  ]);
  assert.deepEqual(hintParts("a ` stray"), [{ text: "a ` stray", code: false }]);
  assert.deepEqual(agentChip({ state: "ready", version: "2.1.358" }), { tone: "ok", label: "Ready · 2.1.358" });
  assert.equal(agentChip({ state: "not_installed" }).label, "Not installed");
  const out = agentChip({ state: "not_logged_in", hint: "run `claude auth login` in a terminal" });
  assert.equal(out.label, "Not signed in");
  assert.ok(out.note?.includes("claude auth login"));
  assert.equal(agentChip({ state: "needs_update", version: "1.0.0", hint: "update it" }).label, "Update needed");
  const p = { local: false, agent: { state: "ready" as const, version: "2.1.358" } };
  assert.equal(canChoose(p, false), true);
  assert.equal(canChoose(p, true), false, "local-only refuses an agent");
  assert.equal(canChoose({ ...p, agent: { state: "not_logged_in" } }, false), false);
  assert.equal(canChoose({ local: true }, true), true);
  assert.equal(canChoose({ local: false }, true), false);
  assert.deepEqual(agentModels("claude-cli", ["claude-default", "sonnet"]).map((m) => m.name), ["CLI default", "Sonnet"]);
  assert.ok(agentModels("codex-cli", ["codex-default"]).every((m) => m.description === "Uses your plan"));
}
