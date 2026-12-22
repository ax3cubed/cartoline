// HD-05 fixtures: the real `cartoline serve` on a copy of the golden data folder, and a browser that can reach
// nothing but it. Any request off loopback is aborted and fails the test, so every run doubles as a "nothing leaves
// the machine" check (HD-11).
import { test as base, expect, type BrowserContext, type Page } from "@playwright/test";
import { spawn } from "node:child_process";
// A minimal PATH, so the agents page finds no editor installed on this machine (git stays reachable).
const E2E_PATH = process.platform === "win32" ? process.env.PATH : "/usr/bin:/bin";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

export type Served = { origin: string; token: string; home: string };

/** Starts the binary on a fresh data folder: a copy of the golden one, or an empty one (first run). */
export async function serve(golden = true): Promise<Served & { stop: () => Promise<void> }> {
  const home = mkdtempSync(join(tmpdir(), "cartoline-e2e-w-"));
  if (golden) cpSync(process.env.CARTOLINE_E2E_GOLDEN!, home, { recursive: true });
  else mkdirSync(join(home, "workspaces"));
  const child = spawn(process.env.CARTOLINE_E2E_BIN!, ["serve", "--port", "0"], {
    // HOME too: the folder picker and the registry never see the real one.
    env: { ...process.env, CARTOLINE_HOME: home, HOME: home, USERPROFILE: home, NO_COLOR: "1", PATH: E2E_PATH,
      // Keys land in credentials.toml under the temp folder, never in this machine's keychain.
      CARTOLINE_KEYSTORE: "file" },
    stdio: "ignore",
  });
  const stop = async () => {
    child.kill();
    await new Promise((r) => (child.exitCode !== null ? r(null) : child.once("exit", r)));
    rmSync(home, { recursive: true, force: true });
  };
  const file = join(home, "server.json");
  for (let t = Date.now(); Date.now() - t < 20_000; await new Promise((r) => setTimeout(r, 50))) {
    if (child.exitCode !== null) break;
    if (!existsSync(file)) continue;
    try {
      const s = JSON.parse(readFileSync(file, "utf8"));
      const origin = `http://${s.host}:${s.port}`;
      await fetch(`${origin}/api/version`);
      return { origin, token: s.token, home, stop };
    } catch { /* written but not listening yet */ }
  }
  await stop();
  throw new Error("cartoline serve didn't start");
}

/** The init scripts each test's context was given, so `freshPage` can give a new context the same. */
const inits = new WeakMap<BrowserContext, Parameters<BrowserContext["addInitScript"]>[]>();

const local = (u: URL) => u.hostname === "127.0.0.1" || u.protocol === "data:" || u.protocol === "blob:" || u.protocol === "about:";

export const test = base.extend<{ go: (path: string, on?: Page) => Promise<void>; workspace: string }, { served: Served & { stop: () => Promise<void> } }>({
  served: [async ({}, use) => { const s = await serve(); await use(s); await s.stop(); }, { scope: "worker" }],
  workspace: ["northwind", { option: true }],
  context: async ({ context, workspace }, use) => {
    const off: string[] = [];
    const added: Parameters<BrowserContext["addInitScript"]>[] = [];
    inits.set(context, added);
    const add = context.addInitScript.bind(context);
    context.addInitScript = ((...a: Parameters<BrowserContext["addInitScript"]>) => { added.push(a); return add(...a); }) as BrowserContext["addInitScript"];
    await context.route((u) => !local(u), (r) => { off.push(r.request().url()); return r.abort("blockedbyclient"); });
    await context.addInitScript((ws) => { try { localStorage.setItem("cartoline.workspace", ws); } catch { /* opaque origin */ } }, workspace);
    await use(context);
    expect(off, "requests that tried to leave the machine").toEqual([]);
  },
  /** Opens `path` as `cartoline open` would: the session token rides in the fragment once. */
  go: async ({ page, served }, use) => {
    await use(async (path, on = page) => { await open(on, served, path); });
  },
});

/**
 * Known, not ours: Firefox's content process sometimes crashes while axe's script is evaluated, and after that pages
 * in the same browser crash too (CI, December 2026: a retry on a new page crashed again; Playwright's own retry, in a
 * new browser, passed). So a retry gets a page in a newly launched browser, with the test's viewport, init scripts and
 * network block. That browser closes with the test's context.
 */
export async function freshPage(from: Page): Promise<Page> {
  const old = from.context();
  const browser = await old.browser()!.browserType().launch();
  old.on("close", () => void browser.close());
  const context = await browser.newContext({ viewport: from.viewportSize(), reducedMotion: "reduce" });
  await context.route((u) => !local(u), (r) => r.abort("blockedbyclient"));
  for (const a of inits.get(old) ?? []) await context.addInitScript(...a);
  return context.newPage();
}

export async function open(page: Page, s: Served, path: string) {
  await page.goto(`${s.origin}${path}${path.includes("#") ? "&" : "#"}k=${s.token}`);
}

export { expect };
