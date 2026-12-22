// HD-05 and FE-18: each route renders on the real binary, logs no error and passes an axe scan, in every browser, in
// light, dark and More contrast (the Phase 7 exit gate). No rule is switched off.
import AxeBuilder from "@axe-core/playwright";
import type { Page } from "@playwright/test";
import { expect, test } from "./fixtures";
import { ROUTES, WCAG } from "./routes";

/** Waits until the DOM has not changed for 300 ms (at most 5 s). The ready element can appear while React is still
 *  swapping server HTML for client trees; an axe scan that starts then can read a control between its old and new
 *  children and call it nameless (seen in WebKit on CI: button-name on the sidebar tabs, link-name on workspace links). */
const settled = (page: Page) => page.evaluate(() => new Promise<void>((done) => {
  let t = setTimeout(finish, 300);
  const o = new MutationObserver(() => { clearTimeout(t); t = setTimeout(finish, 300); });
  const cap = setTimeout(finish, 5000);
  function finish() { o.disconnect(); clearTimeout(t); clearTimeout(cap); done(); }
  o.observe(document, { subtree: true, childList: true, attributes: true, characterData: true });
}));

const APPEARANCES = [
  { name: "light", a: { theme: "light", contrast: "standard" } },
  { name: "dark", a: { theme: "dark", contrast: "standard" } },
  { name: "dark, more contrast", a: { theme: "dark", contrast: "more" } },
  { name: "light, more contrast", a: { theme: "light", contrast: "more" } },
];

for (const ap of APPEARANCES) {
  for (const r of ROUTES) {
    test(`${r.path} renders and passes axe (${ap.name})`, async ({ context, go, browserName }) => {
      // Dates are written by lib/date.ts, not the runtime's locale, so the HTML Node renders matches every browser's.
      const errors: string[] = [];
      // Motion off, so axe never samples a colour mid-fade.
      await context.addInitScript((a) => { try { localStorage.setItem("cartoline:appearance", JSON.stringify({ ...a, motion: "reduce" })); } catch { /* opaque origin */ } }, ap.a);
      // Known, not ours: Firefox 1572's content process sometimes crashes while axe's script is evaluated (about one
      // scan in ten, on any route, with or without load). A crashed scan is run once more on a fresh page.
      let page = context.pages()[0];
      const scan = async () => {
        page.on("pageerror", (e) => errors.push(e.message));
        await go(r.path, page);
        await expect(r.ready(page)).toBeVisible();
        await expect(page.locator("html")).toHaveAttribute("data-theme", ap.a.theme);
        await expect(page.locator("html")).toHaveAttribute("data-contrast", ap.a.contrast);
        await settled(page);
        return new AxeBuilder({ page }).withTags(WCAG).analyze();
      };
      // A crashed scan is run again on a fresh page, up to twice: the scans are four times as many now.
      let result = await scan().catch((e: Error) => e);
      for (let n = 0; result instanceof Error && browserName === "firefox" && /Page crashed/.test(result.message) && n < 2; n++) {
        test.info().annotations.push({ type: "retried", description: "Firefox crashed during the axe scan" });
        page = await context.newPage();
        result = await scan().catch((e: Error) => e);
      }
      if (result instanceof Error) throw result;
      const { violations } = result;
      expect(violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(", ")}`)).toEqual([]);
      expect(errors).toEqual([]);
    });
  }
}
