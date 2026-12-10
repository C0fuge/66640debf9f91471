import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { createRequire } from "node:module";
import { join } from "node:path";
import { createServer } from "vite";

const { chromium } = createRequire(import.meta.url)("playwright-core");
const server = await createServer({ server: { host: "127.0.0.1", port: 53173, strictPort: false, open: false } });
let browser;
try {
  await server.listen();
  browser = await chromium.launch({ executablePath: process.env.CH_CHROMIUM, headless: true });
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  await page.route("**/src/main.tsx", route => route.fulfill({ contentType: "text/javascript", body: 'import "/tests/browser/relationshipCategoriesFixture.tsx";' }));
  await page.goto(server.resolvedUrls.local[0]);
  const button = (container, name) => container.getByRole("button", { name, exact: true });
  const preferences = page.getByRole("dialog", { name: "App settings", exact: true });
  const dialog = page.getByRole("dialog", { name: "Relationship categories", exact: true });
  const open = async () => {
    await button(page, "App settings").click();
    await button(preferences, "Manage relationship categories").click();
    await button(dialog, "friends").waitFor();
  };
  const snapshot = async name => {
    if (!process.env.CH_SCREENSHOT_DIR) return;
    await mkdir(process.env.CH_SCREENSHOT_DIR, { recursive: true });
    await page.screenshot({ path: join(process.env.CH_SCREENSHOT_DIR, name) });
  };
  await open();
  await button(dialog, "Add relationship category").click();
  await dialog.getByLabel("Category name", { exact: true }).fill("Studio <local>");
  await button(dialog, "Move up").click();
  await dialog.getByLabel("Notification rule", { exact: true }).selectOption("silent");
  await dialog.getByLabel("Category quiet hours", { exact: true }).check();
  await dialog.getByLabel("Quiet hours start", { exact: true }).fill("23:00");
  await dialog.getByLabel("Quiet hours end", { exact: true }).fill("07:00");
  await snapshot("relationship-categories-desktop.png");
  await page.setViewportSize({ width: 390, height: 844 });
  const box = await dialog.boundingBox();
  assert.ok(box && box.x >= 0 && box.x + box.width <= 390 && box.y + box.height <= 844);
  assert.ok(await dialog.evaluate(element => element.scrollWidth <= element.clientWidth + 1));
  await snapshot("relationship-categories-mobile.png");
  await button(dialog, "Save categories").click();
  await dialog.waitFor({ state: "detached" });
  await button(preferences, "Cancel").click();
  await page.setViewportSize({ width: 1280, height: 900 });
  const [saved] = await page.evaluate(() => window.relationshipFixture.calls());
  assert.deepEqual(saved.params.categories.map(({ name }) => name), ["Studio <local>", "friends"]);
  assert.deepEqual(saved.params.categories[0].quietHours, { start: "23:00", end: "07:00" });
  assert.equal(saved.params.categories[0].rule, "silent");

  await button(page, "Chat preferences for Alpha friend").click();
  const first = page.getByRole("dialog", { name: "Chat preferences for Alpha friend", exact: true });
  await first.getByRole("checkbox", { name: "Studio <local>", exact: true }).check();
  await button(first, "Save contact categories").click();
  await button(first, "Close").click();
  const category = () => page.getByRole("combobox", { name: "Relationship category", exact: true });
  await category().selectOption({ label: "Studio <local>" });
  const row = name => page.locator(".chat-row").filter({ hasText: name });
  await row("Alpha friend").waitFor();
  assert.equal(await row("Alpha other").count(), 0);
  await button(page, "Archive").click();
  await page.getByText("No matching chats in this category.", { exact: true }).waitFor();
  await button(page, "Inbox").click();
  await button(page, "Beta, Fixture, stopped").click();
  await row("Beta friend").waitFor();
  assert.equal(await row("Beta other").count(), 0);
  await button(page, "Chat preferences for Beta friend").click();
  const second = page.getByRole("dialog", { name: "Chat preferences for Beta friend", exact: true });
  const sharedTag = second.getByRole("checkbox", { name: "Studio <local>", exact: true });
  await sharedTag.waitFor();
  assert.equal(await sharedTag.isChecked(), true);
  await sharedTag.uncheck();
  await page.evaluate(() => window.relationshipFixture.rebind("Beta"));
  await second.getByText("Categories changed. Reload before saving.", { exact: true }).waitFor();
  assert.equal(await button(second, "Save contact categories").count(), 0);
  await button(second, "Close").click();
  const calls = await page.evaluate(() => window.relationshipFixture.calls());
  assert.deepEqual(calls[1], { method: "setPersonCategories", params: {
    accountId: "Alpha", chatId: "Alpha-friend", expectedCategoryIds: [], categoryIds: ["2"], expectedTargetRevision: "a".repeat(64),
  } });
  assert.equal(calls.length, 2, "switching account or filtering must not write");

  await open();
  await dialog.getByLabel("Category name", { exact: true }).fill("Unsaved name");
  await page.evaluate(() => window.relationshipFixture.externalEdit());
  await dialog.getByText("Categories changed. Reload before saving.", { exact: true }).waitFor();
  assert.equal(await button(dialog, "Save categories").isDisabled(), true);
  await button(dialog, "Cancel").click();
  await button(preferences, "Cancel").click();
  assert.equal((await page.evaluate(() => window.relationshipFixture.calls())).length, 2);
  assert.deepEqual(errors, []);
  console.log("Relationship categories passed Chromium checks.");
} finally {
  await browser?.close();
  await server.close();
}
