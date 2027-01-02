"use client";

import { useCallback, useEffect, useId, useState } from "react";
import { Terminal } from "lucide-react";
import { ClaudeIcon, GeminiIcon, GrokIcon, OpenAIIcon } from "@/components/ui/model-picker";
import { DEFAULT_AI, PROVIDER_HOSTS, PROVIDER_NAMES, loadAi, saveAi, type AiSettings } from "@/lib/ai";
import { agentChip, canChoose, hintParts } from "@/lib/api/agent";
import { loadPrivacy, loadProviders, loadSelection, savePrivacy, type PrivacyStatus, migrateOnce, removeKey, saveKey, saveSelection } from "@/lib/api/ai";
import type { MigrationResult } from "@/lib/api/aiMigrate";
import { RequestError } from "@/lib/api/client";
import { useLive } from "@/lib/api/live";
import type { Provider } from "@/lib/model";
import { Chip, SettingsPage, Switch, useFlash } from "./ui";
import "./models.css";

const MARK: Record<string, (p: { className?: string }) => React.ReactNode> = { anthropic: ClaudeIcon, openai: OpenAIIcon, google: GeminiIcon, xai: GrokIcon };
// Without the binary (pnpm dev, a static host) the page lists the built-in services and can't hold a key.
const DEMO: Provider[] = Object.keys(PROVIDER_HOSTS).map((id) => ({ id, name: PROVIDER_NAMES[id] ?? id, keySaved: false, models: [], local: false, host: PROVIDER_HOSTS[id] }));

const said = (e: unknown) => (e instanceof RequestError ? `${e.what}. ${e.why}.` : "That didn't work. Try again.");

/** What the migration found and did, in words. Never a key. */
function Moved({ r }: { r: MigrationResult }) {
  const name = (id: string) => PROVIDER_NAMES[id] ?? id;
  return (
    <p className="set-note" role="status">
      Found {r.found.length === 1 ? "a key" : `${r.found.length} keys`} saved in this browser ({r.found.map(name).join(", ")}).
      {r.saved.length > 0 && <> Moved {r.saved.map(name).join(", ")} to your keychain and removed {r.saved.length === 1 ? "it" : "them"} from the browser.</>}
      {r.skipped.length > 0 && <> Couldn&apos;t move {r.skipped.map(name).join(", ")}; the browser copy is removed, so enter {r.skipped.length === 1 ? "it" : "them"} again below.</>}
    </p>
  );
}

function KeyForm({ p, onChange }: { p: Provider; onChange: () => void }) {
  const id = useId();
  const [value, setValue] = useState("");
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState("");
  const [bad, setBad] = useState(false);
  const run = async (fn: () => Promise<void>, ok: string) => {
    setBusy(true); setBad(false);
    try { await fn(); setValue(""); setNote(ok); onChange(); }
    catch (e) { setBad(true); setNote(said(e)); }
    finally { setBusy(false); }
  };
  return (
    <form className="set-md-form" onSubmit={(e) => { e.preventDefault(); if (value) void run(() => saveKey(p.id, value), "Stored in your keychain"); }}>
      <label htmlFor={id} className="set-label">{PROVIDER_NAMES[p.id] ?? p.name} API key</label>
      <div className="set-md-row">
        <input id={id} className="set-input is-mono set-md-grow" type="password" autoComplete="off" spellCheck={false} value={value}
          placeholder={p.keySaved ? "Type to replace the saved key" : "Paste a key"} aria-describedby={`${id}-n`}
          disabled={busy || p.locked} onChange={(e) => setValue(e.target.value)} />
        <button type="submit" className="set-btn is-sm is-primary" disabled={busy || p.locked || !value}>Save key</button>
        {p.keySaved && !p.locked && <button type="button" className="set-btn is-sm is-line" disabled={busy} onClick={() => void run(() => removeKey(p.id), "Key removed")}>Remove key</button>}
      </div>
      <p className={`set-note${bad ? " set-md-bad" : ""}`} id={`${id}-n`} role="status">{p.locked ? "Set by the environment (CARTOLINE_AI_KEY). Unset it to change the key here." : note || "Cartoline keeps the key in your system keychain. It isn't shown again."}</p>
    </form>
  );
}

/**
 * Which service Ask would use. The browser holds no key and no endpoint (AI-05, AI-10): a key goes up once to the
 * binary, which keeps it in the keychain, and the page only learns whether one is saved and who controls it.
 */
export default function Models() {
  const live = useLive();
  const [ai, setAi] = useState<AiSettings>(DEFAULT_AI);
  const [providers, setProviders] = useState<Provider[]>(DEMO);
  const [moved, setMoved] = useState<MigrationResult | null>(null);
  const [error, setError] = useState("");
  const [privacy, setPrivacy] = useState<PrivacyStatus | null>(null);
  const [saved, flash] = useFlash();
  const localOnly = privacy?.local_only ?? false;
  const setPriv = (p: { local_only: boolean; acknowledge?: string }) =>
    savePrivacy({ local_only: p.local_only, summaries: privacy?.summaries ?? false, acknowledge: p.acknowledge }).then(setPrivacy, (e) => setError(said(e)));

  // Provider state is read once and kept here; a key write refreshes it.
  const refresh = useCallback(() => { loadProviders().then(setProviders, (e) => setError(said(e))); }, []);
  useEffect(() => {
    setAi(loadAi());
    if (!live) return;
    let on = true;
    // A key found in the old browser entry moves first, so the list below already shows it as saved.
    migrateOnce().then((r) => { if (on) setMoved(r); }).finally(() => { if (on) refresh(); });
    loadSelection().then((s) => { if (on) setAi((a) => ({ ...a, provider: s.provider, model: s.model, tier: s.tier, ultra: s.ultra, models: s.models })); }, () => {});
    loadPrivacy().then((p) => { if (on) setPrivacy(p); }, () => {});
    return () => { on = false; };
  }, [live, refresh]);

  const use = (p: Provider) => {
    const next = { ...ai, provider: p.id, model: p.models[0] ?? ai.model };
    saveAi(next); setAi(next);
    if (!live) { flash(); return; }
    saveSelection({ provider: next.provider, model: next.model, tier: next.tier, ultra: next.ultra, models: next.models }).then(flash, (e) => setError(said(e)));
  };

  const host = privacy?.host?.replace(/^https?:\/\//, "").replace(/:443$/, "");
  const services = providers.filter((p) => !p.agent);
  const agents = providers.filter((p) => p.agent);
  const choose = (p: Provider) => ai.provider !== p.id && (
    <button type="button" className="set-btn is-sm" disabled={!canChoose(p, localOnly)} aria-label={`Choose for Ask: ${PROVIDER_NAMES[p.id] ?? p.name}`} onClick={() => use(p)}>Choose for Ask</button>
  );
  return (
    <SettingsPage title="Models" saves="app" saved={saved}
      intro={<>Choose the AI service that words Ask&apos;s answers. With no key saved, answers come from the map alone and nothing leaves this machine.</>}>
      <div className="set-grid set-md-grid">
        <section className="set-sec" aria-labelledby="set-md-p">
          <h2 id="set-md-p">Services</h2>
          <p className="set-note">Ask uses one service at a time. Cartoline keeps API keys in your system keychain, never in this browser, and never shows one again after you save it.</p>
          {moved && <Moved r={moved} />}
          {privacy && (
            <div className="set-md-priv">
              <div className="set-sec-head"><h3 id="set-md-lo">Keep Ask on this machine</h3><Switch on={localOnly} onChange={(v) => void setPriv({ local_only: v })} labelledBy="set-md-lo" /></div>
              <p className="set-note" role="status">
                {privacy.ask_leaves_machine
                  ? <>Ask sends code-derived text (names, paths, snippets) to {host}.</>
                  : localOnly ? <>Only this machine: services that aren&apos;t on this computer are refused before any connection.</> : <>Nothing leaves this machine. Ask answers from the map alone until you save a key for a service.</>}
                {" "}The index and the editor server only accept connections from this machine.
              </p>
              {privacy.needs_notice && privacy.host && (
                <p className="set-note" role="alert">
                  The first Ask run will send code-derived text to {host}.{" "}
                  <button type="button" className="set-btn is-sm" onClick={() => void setPriv({ local_only: localOnly, acknowledge: privacy.host ?? undefined })}>Understood</button>
                </p>
              )}
            </div>
          )}
          {error && <p className="set-note set-md-bad" role="alert">{error}</p>}
          <ul className="set-md-provs">
            {services.map((p) => {
              const M = MARK[p.id];
              return (
                <li key={p.id}>
                  <span className="set-md-ic" aria-hidden>{M ? <M className="set-md-mark" /> : null}</span>
                  <span><b>{PROVIDER_NAMES[p.id] ?? p.name}</b><small>{p.host ?? PROVIDER_HOSTS[p.id]}</small></span>
                  <span className="set-md-chips">
                    {p.locked ? <Chip tone="warn">Locked by environment</Chip> : p.keySaved ? <Chip tone="ok" dot>Key saved</Chip> : <Chip tone="off">{p.local ? "No key needed" : "No key"}</Chip>}
                    {ai.provider === p.id && <Chip tone="acc">Chosen for Ask</Chip>}
                  </span>
                  <span className="set-actions">{choose(p)}</span>
                  {live && !p.local && <div className="set-md-key"><KeyForm p={p} onChange={refresh} /></div>}
                </li>
              );
            })}
          </ul>
        </section>
        {agents.length > 0 && (
          <section className="set-sec" aria-labelledby="set-md-a">
            <h2 id="set-md-a">Installed agents</h2>
            <p className="set-note">
              Ask can run the claude or codex command you already use, signed in with your own plan, instead of an API key.
              Cartoline gives it no tools of its own and checks every sentence it writes. Its organisation policy applies,
              and Cartoline can&apos;t control where it connects, so keeping Ask on this machine turns it off.
            </p>
            {agents.some((p) => p.agent?.state !== "ready") && (
              <p className="set-note">
                Signed in or installed one just now?{" "}
                <button type="button" className="set-btn is-sm" onClick={refresh}>Check again</button>
              </p>
            )}
            <ul className="set-md-provs">
              {agents.map((p) => {
                const c = agentChip(p.agent!);
                return (
                  <li key={p.id}>
                    <span className="set-md-ic" aria-hidden><Terminal className="set-md-mark" /></span>
                    <span><b>{p.name}</b><small>Uses your plan</small></span>
                    <span className="set-md-chips">
                      <Chip tone={c.tone} dot={c.tone === "ok"}>{c.label}</Chip>
                      {ai.provider === p.id && <Chip tone="acc">Chosen for Ask</Chip>}
                    </span>
                    <span className="set-actions">{choose(p)}</span>
                    {c.note && <p className="set-note set-md-key">{hintParts(c.note).map((b, i) => b.code ? <code key={i} className="set-code">{b.text}</code> : b.text)}</p>}
                  </li>
                );
              })}
            </ul>
          </section>
        )}
      </div>
    </SettingsPage>
  );
}
