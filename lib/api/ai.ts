// AI-10: providers, keys and the Ask selection over the local API, and the one-time move of keys out of the old
// localStorage entry (G4). A key goes up once and is never read back: the page learns `key_saved` and where it lives.
import type { KeyWrite, Migrated, Privacy, PrivacyStatus, Provider as ApiProvider, Selection } from "./types.gen.ts";
import { authHeaders, get, OFFLINE, RequestError, send } from "./client.ts";
import { expire, setUp } from "./session.ts";
import type { Provider } from "../model.ts";
import { migrateLegacyKeys, type MigrationResult } from "./aiMigrate.ts";

const AI = "/api/v1/ai";
export type { PrivacyStatus, Selection };

export const toProvider = (p: ApiProvider): Provider => ({
  id: p.id, name: p.name, keySaved: p.key_saved, models: p.models, local: p.local,
  source: p.key_source, locked: p.locked, host: p.base_url ? p.base_url.replace(/^https?:\/\//, "") : undefined,
  ...(p.cli ? { agent: p.cli } : {}),
});

export const loadProviders = () => get<ApiProvider[]>(`${AI}/providers`).then((r) => r.data.map(toProvider));
export const loadSelection = () => get<Selection>(`${AI}/selection`).then((r) => r.data);
export const saveSelection = (s: Selection) => send<Selection>("PUT", `${AI}/selection`, s);

// AI-20: the local-only switch and the two facts the server computed.
export const loadPrivacy = () => get<PrivacyStatus>(`${AI}/privacy`).then((r) => r.data);
export const savePrivacy = (p: Privacy) => send<PrivacyStatus>("PUT", `${AI}/privacy`, p);

/** PUT and DELETE …/key answer 204, so they can't go through `send`, which reads the envelope. */
async function keyCall(method: "PUT" | "DELETE", id: string, body?: KeyWrite): Promise<void> {
  let res: Response;
  try {
    res = await fetch(`${AI}/providers/${encodeURIComponent(id)}/key`, {
      method, credentials: "omit", cache: "no-store", referrerPolicy: "no-referrer",
      headers: { ...authHeaders(), "X-Cartoline": "1", ...(body ? { "Content-Type": "application/json" } : {}) },
      body: body ? JSON.stringify(body) : undefined,
    });
  } catch { setUp(false); throw OFFLINE; }
  setUp(true);
  if (res.ok) return;
  if (res.status === 401) expire();
  const e = (await res.json().catch(() => null))?.error;
  throw e ? new RequestError(e.code, e.what, e.why, e.try, res.status) : new RequestError("internal", `the server answered ${res.status}`, "the response wasn't the API's error shape", "retry, then check the server log", res.status);
}
export const saveKey = (id: string, key: string) => keyCall("PUT", id, { key });
export const removeKey = (id: string) => keyCall("DELETE", id);

// ---------- the old localStorage entry (the logic is in ./aiMigrate.ts) ----------

let once: Promise<MigrationResult | null> | undefined;
/** Once per page load, whichever screen asks first. */
export const migrateOnce = () => (once ??= migrateLegacyKeys(localStorage, (b) => send<Migrated>("POST", `${AI}/migrate`, b)).catch(() => { once = undefined; return null; }));
