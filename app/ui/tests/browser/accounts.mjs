// With playwright-core available, run from app/ui: node tests/browser/accounts.mjs.
// CH_CHROMIUM may point to a system Chromium executable.
import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { join, resolve } from "node:path";
import { createRequire } from "node:module";
import { createServer } from "vite";
const { chromium } = createRequire(import.meta.url)("playwright-core");
const server = await createServer({ server: { host: "127.0.0.1", port: 53174, strictPort: false, open: false } });
let browser, page;
const errors = [];
try {
  await server.listen();
  browser = await chromium.launch({ executablePath: process.env.CH_CHROMIUM, headless: true });
  page = await browser.newPage();
  page.on("pageerror", err => errors.push(err.name));
  // Only the fixture entry point is substituted. Vite serves the actual app and styles.
  await page.route("**/src/main.tsx", route => route.fulfill({ contentType: "text/javascript",
    body: 'import "/tests/browser/accountFixture.tsx";' }));
  await page.goto(server.resolvedUrls.local[0]);
  const button = name => page.getByRole("button", { name, exact: true });
  const dialog = page.getByRole("dialog");
  await button("Account settings").click();
  const name = page.getByLabel("Name", { exact: true });
  await name.fill("edited");
  // Keep the actual node, not just a selector, so a failure distinguishes input
  // replacement from a focus move. Only this synthetic nonsecret Name is read.
  await name.evaluate(input => {
    const describe = element => element instanceof Element ? {
      tag: element.tagName, type: element instanceof HTMLInputElement ? element.type : null,
      id: element.id.slice(0, 80),
      label: (element.getAttribute("aria-label") || ("labels" in element ? element.labels?.[0]?.textContent : "") || "").trim().slice(0, 80),
    } : null;
    const safeName = element => element instanceof HTMLInputElement
      ? ["stored", "edited", "changed externally"].includes(element.value) ? element.value : "<unexpected nonsecret Name>" : null;
    const snapshot = () => {
      const current = [...document.querySelectorAll("dialog input")].find(element =>
        element instanceof HTMLInputElement && [...(element.labels ?? [])].some(label => label.textContent.trim() === "Name"));
      return { active: describe(document.activeElement), originalConnected: input.isConnected,
        currentIsOriginal: current === input, activeIsOriginal: document.activeElement === input,
        originalNameValue: safeName(input), currentNameValue: safeName(current),
        openDialogs: document.querySelectorAll("dialog[open]").length };
    };
    const events = [], record = kind => { if (events.length < 64) events.push({ kind, ...snapshot() }); };
    const focused = () => record("focusin"), blurred = () => record("focusout");
    document.addEventListener("focusin", focused); document.addEventListener("focusout", blurred);
    const observer = new MutationObserver(() => record("DOM mutation"));
    observer.observe(document.body, { childList: true, subtree: true, attributes: true, attributeFilter: ["open", "disabled", "inert"] });
    window.__accountFocusTrace = { snapshot, events, cleanup() {
      observer.disconnect(); document.removeEventListener("focusin", focused); document.removeEventListener("focusout", blurred);
    } };
    record("after fill");
  });
  assert.equal(await page.getByLabel("token", { exact: true }).inputValue(), "");
  const beforeRefresh = await page.evaluate(() => {
    const probe = window.__accountFocusTrace, snapshot = probe.snapshot();
    probe.events.push({ kind: "before refresh", ...snapshot }); return snapshot;
  });
  assert.equal(beforeRefresh.originalNameValue, "edited", "The actual Name node must retain the filled text before refresh");
  assert.equal(beforeRefresh.currentIsOriginal, true, "The Name node must not already have been replaced before refresh");
  assert.equal(beforeRefresh.activeIsOriginal, true, "Name must actually be focused before fixture refresh");
  await page.evaluate(() => window.accountFixture.refresh());
  await page.waitForFunction(() => document.activeElement?.value === "edited");
  const refreshed = await page.evaluate(() => window.__accountFocusTrace.snapshot());
  assert.equal(refreshed.openDialogs, 1, "Refresh must not duplicate an account dialog behind another modal");
  assert.equal(refreshed.currentIsOriginal, true, "Refresh must preserve the actual edited Name input");
  assert.equal(refreshed.activeIsOriginal, true, "Refresh must keep focus on that same edited input");
  await button("Save and restart").click();
  await dialog.waitFor({ state: "hidden" });
  assert.deepEqual(await page.evaluate(() => window.accountFixture.saved()), { name: "edited" });
  await button("Account settings").click();
  await page.getByLabel("Clear stored value").check();
  await button("Save and restart").click();
  await dialog.waitFor({ state: "hidden" });
  assert.equal(await page.evaluate(() => window.accountFixture.saved().token), null);

  await button("Sign in").click();
  await page.getByLabel("Sign-in method").selectOption("phone_code");
  assert.equal(await page.evaluate(() => window.accountFixture.begins()), 0);
  await button("Start sign-in").click();
  await page.getByLabel("Phone number").fill("+15550100000");
  await button("Continue").click();
  await page.getByLabel("Sign-in code").fill("12345");
  await page.evaluate(() => window.accountFixture.step("Alpha", "code", "replacement"));
  await page.waitForFunction(() => document.querySelector("dialog input")?.value === "");
  await page.getByLabel("Sign-in code").fill("12345");
  await page.keyboard.press("Escape");
  await dialog.waitFor({ state: "hidden" });
  assert.equal(await button("Sign in").evaluate(el => el === document.activeElement), true);
  await button("Sign in").click();
  assert.equal(await page.getByLabel("Sign-in code").inputValue(), "");
  await page.evaluate(() => window.accountFixture.step("Alpha", "password", "password-step"));
  const password = page.getByLabel("Password", { exact: true });
  await password.fill("fixture-only");
  assert.equal(await password.getAttribute("type"), "password");
  await page.keyboard.press("Control+k");
  assert.equal(await password.evaluate(el => el === document.activeElement), true);
  await page.keyboard.press("Escape");
  await button("Beta, Fixture, sign-in required").click();
  await button("Sign in").click();
  await page.getByLabel("Sign-in method").selectOption("qr");
  await button("Start sign-in").click();
  await page.getByRole("img", { name: "Scan to sign in" }).waitFor();
  assert.equal((await dialog.textContent()).includes("ch-fixture://"), false);
  await button("Cancel sign-in").click();
  await button("Start sign-in").waitFor();
  await page.keyboard.press("Escape");
  await button("Add account").click();
  await page.getByLabel("Account label").fill("Gamma");
  await dialog.getByRole("button", { name: "Add account", exact: true }).click();
  await dialog.waitFor({ state: "hidden" });
  assert.equal(await button("Gamma, Fixture, sign-in required").getAttribute("aria-pressed"), "true");
  assert.deepEqual(errors, []);
  console.log("Account dialogs passed Chromium checks.");
} catch (cause) {
  if (page) {
    const trace = await page.evaluate(() => {
      const probe = window.__accountFocusTrace;
      const active = document.activeElement;
      return { trace: probe ? { final: probe.snapshot(), events: probe.events } : null,
        active: active instanceof Element ? { tag: active.tagName,
          type: active instanceof HTMLInputElement ? active.type : null,
          id: active.id.slice(0, 80), label: (active.getAttribute("aria-label") || "").slice(0, 80) } : null };
    }).catch(() => ({ trace: "page unavailable" }));
    console.error("Account focus diagnostic", JSON.stringify({ ...trace, pageErrors: errors }));
    if (process.env.CH_SCREENSHOT_DIR) {
      try {
        const dir = resolve(process.env.CH_SCREENSHOT_DIR); await mkdir(dir, { recursive: true });
        await page.screenshot({ path: join(dir, "accounts-failure.png"), fullPage: true });
      } catch { /* Preserve the original assertion failure if artifact capture fails. */ }
    }
  }
  throw cause;
} finally {
  await page?.evaluate(() => { window.__accountFocusTrace?.cleanup(); delete window.__accountFocusTrace; }).catch(() => {});
  await browser?.close();
  await server.close();
}
