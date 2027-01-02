// Ask on an installed agent: the user's own `claude` or `codex`, signed in by the user in a terminal, which the binary
// runs as a text-only model (crates/cartoline-server/src/ai/cli). The page only shows what the binary detected; it never
// names a program, a path or an account, and there is no sign-in button here (G1): signing in happens in a terminal.
import type { CliStatus } from "./types.gen.ts";

export type AgentStatus = CliStatus;

/** The model id that sends no model flag, so the agent uses its own default. */
export const AGENT_DEFAULT: Record<string, string> = { "claude-cli": "claude-default", "codex-cli": "codex-default" };

/** What the agent row's chip says, and the line under it. */
export function agentChip(a: AgentStatus): { tone: "ok" | "warn" | "off"; label: string; note?: string } {
  const note = a.hint ?? undefined;
  switch (a.state) {
    case "ready": return { tone: "ok", label: a.version ? `Ready · ${a.version}` : "Ready" };
    case "not_installed": return { tone: "off", label: "Not installed", note };
    case "not_logged_in": return { tone: "warn", label: "Not signed in", note };
    case "needs_update": return { tone: "warn", label: "Update needed", note };
  }
}

/** A hint split at its backticks: the server writes a command as `claude auth login`, which is set as code, not shown
 * with its backticks. An unmatched backtick stays as text. O(hint). */
export function hintParts(hint: string): { text: string; code: boolean }[] {
  const bits = hint.split("`");
  if (bits.length % 2 === 0) return [{ text: hint, code: false }];
  return bits.map((text, i) => ({ text, code: i % 2 === 1 })).filter((b) => b.text !== "");
}

/** Whether Ask may be pointed at a provider: an agent must be ready, and local-only refuses anything off this machine. */
export const canChoose = (p: { local: boolean; agent?: AgentStatus }, localOnly: boolean) =>
  (!localOnly || p.local) && (!p.agent || p.agent.state === "ready");

const title = (m: string) => m.charAt(0).toUpperCase() + m.slice(1);

/** The picker rows for a ready agent: its default first, and "uses your plan" where a price would go. */
export const agentModels = (id: string, models: string[]) =>
  models.map((m) => ({ id: m, name: m === AGENT_DEFAULT[id] ? "CLI default" : title(m), description: "Uses your plan" }));
