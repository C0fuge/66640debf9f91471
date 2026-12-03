// Remote Chromium only. Actual App, virtualized chat rows and synthetic whole-chat observations.
import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { createRequire } from "node:module";
import { join, resolve } from "node:path";
import { createServer } from "vite";
const { chromium } = createRequire(import.meta.url)("playwright-core");
const server = await createServer({ server: { host: "127.0.0.1", port: 53181, strictPort: false, open: false } });
let browser;
try {
  await server.listen();
  browser = await chromium.launch({ executablePath: process.env.CH_CHROMIUM, headless: true });
  const page = await browser.newPage({ viewport: { width: 1280, height: 1000 } });
  const errors = [];
  page.on("pageerror", error => errors.push(error.name + ": " + error.message));
  await page.route("**/src/main.tsx", route => route.fulfill({ contentType: "text/javascript", body: 'import "/tests/browser/chatFlagFixture.tsx";' }));
  await page.goto(server.resolvedUrls.local[0]);
  const composerBefore = await page.evaluate(() => window.flagFixture.composer());
  const button = name => page.getByRole("button", { name, exact: true });
  const menu = (account = "Alpha", id = 0) => button(`Chat preferences for ${account} dialog ${id}`);
  const dialog = page.getByRole("dialog");
  const control = name => dialog.getByRole("button", { name, exact: true });
  const refresh = () => control("Refresh flags").click();
  const requests = () => page.evaluate(() => window.flagFixture.requests());
  const snap = async file => {
    if (!process.env.CH_SCREENSHOT_DIR) return;
    const dir = resolve(process.env.CH_SCREENSHOT_DIR); await mkdir(dir, { recursive: true });
    await page.screenshot({ path: join(dir, file) });
  };
  await menu().focus(); await menu().press("Enter"); await dialog.waitFor();
  assert.equal(await control("Close").evaluate(el => el === document.activeElement), true);
  assert.deepEqual(await requests(), []);
  await refresh(); await control("Pin chat").waitFor(); await snap("chat-flags-keyboard.png");
  for (const action of ["Pin chat", "Unpin chat", "Mark as unread", "Clear unread mark"]) {
    await control(action).click(); await dialog.getByRole("status").waitFor(); await refresh();
  }
  assert.deepEqual((await requests()).filter(r => r.method === "setChatFlag").map(r => [r.params.flag, r.params.value]),
    [["pinned", true], ["pinned", false], ["markedUnread", true], ["markedUnread", false]]);
  await page.evaluate(() => window.flagFixture.lose());
  await control("Pin chat").evaluate(el => { el.click(); el.click(); });
  await dialog.getByText("Pinned · Outcome unknown").waitFor();
  await page.evaluate(() => window.flagFixture.cache());
  await dialog.press("Escape"); assert.equal(await menu().evaluate(el => el === document.activeElement), true);
  await page.locator(".chat-scroll").evaluate(el => { el.scrollTop = el.scrollHeight; });
  await menu("Alpha", 99).waitFor(); await page.locator(".chat-scroll").evaluate(el => { el.scrollTop = 0; });
  await menu().click(); await dialog.getByText("Pinned · Outcome unknown").waitFor();
  await page.evaluate(() => window.flagFixture.partial(true)); await refresh(); await control("Mark as unread").waitFor();
  await dialog.getByText("Pinned · Outcome unknown").waitFor(); await snap("chat-flags-unknown.png");
  const beforeReset = await requests();
  await page.evaluate(() => { window.flagFixture.partial(false); window.flagFixture.reset(); });
  await dialog.waitFor({ state: "detached" });
  assert.equal(await dialog.count(), 0, "hard reset discards the old chat preference dialog");
  await menu().click(); await dialog.getByText("Pinned · Outcome unknown").waitFor();
  assert.equal(await control("Unpin chat").count(), 0, "reopening does not restore the old flag proof");
  assert.deepEqual(await requests(), beforeReset, "reset and explicit reopening do not refresh flags or replay the unknown write");
  await refresh(); await control("Unpin chat").waitFor();
  await page.evaluate(() => window.flagFixture.delay()); await refresh();
  const count = (await requests()).length;
  await page.getByRole("searchbox").fill("dialog 99"); await dialog.waitFor({ state: "hidden" });
  await button("Beta, Fixture, connected").click(); await menu("Beta").click();
  await page.evaluate(() => window.flagFixture.release());
  assert.equal((await requests()).length, count); assert.equal(await control("Unpin chat").count(), 0);
  await refresh(); await control("Pin chat").waitFor();
  assert.deepEqual((await requests()).at(-1).params.thread, { accountId: "Beta", chatId: "0", topicId: null });
  // Only the committed fixture row moves it between tabs; a lost reply survives that unmount.
  await control("Archive chat").click(); await dialog.waitFor({ state: "hidden" });
  await page.waitForFunction(() => document.activeElement?.id === "chat-filter");
  await button("Archive").click(); await menu("Beta").click(); await refresh();
  await control("Move to inbox").waitFor();
  await page.evaluate(() => window.flagFixture.lose());
  await control("Move to inbox").click(); await dialog.waitFor({ state: "hidden" });
  await button("Inbox").click(); await menu("Beta").click();
  await dialog.getByText("Archived · Outcome unknown").waitFor();
  await refresh(); await control("Archive chat").waitFor();
  await page.evaluate(() => window.flagFixture.disableManual());
  await control("Pin chat").waitFor({ state: "hidden" }); await refresh();
  assert.equal(await control("Mark as unread").isDisabled(), true);
  await control("Close").click(); await button("Archive").click();
  await menu("Beta", 100).click(); await refresh(); await control("Pin chat").waitFor();
  await snap("chat-flags-archive.png");
  // New writes always review an explicit whole-chat value, then consume one proof.
  await dialog.getByText("Inherited setting; effective mute is unknown.", { exact: true }).waitFor();
  await dialog.getByLabel("Mute duration", { exact: true }).fill("2");
  await dialog.getByLabel("Mute duration unit", { exact: true }).selectOption("3600");
  const beforeReview = (await requests()).length;
  await control("Review timed mute").click();
  assert.equal(await control("Confirm chat preference").evaluate(el => el === document.activeElement), true);
  assert.equal((await requests()).length, beforeReview);
  await dialog.press("Escape");
  assert.equal(await control("Review timed mute").evaluate(el => el === document.activeElement), true);
  await control("Review timed mute").click(); await control("Confirm chat preference").click();
  await dialog.getByRole("status").waitFor();
  const mute = (await requests()).at(-1);
  assert.equal(mute.params.flag, "muted"); assert.equal(mute.params.value, true);
  assert.match(mute.params.muteUntil, /^[1-9]\d+$/); assert.equal(Number(mute.params.muteUntil) % 1000, 0);
  assert.equal(await control("Review explicit unmute").isDisabled(), true);
  await refresh(); await dialog.getByText(/^Muted until /).waitFor();
  await control("Review explicit unmute").click(); await control("Confirm chat preference").click();
  await dialog.getByRole("status").waitFor();
  assert.equal(Object.hasOwn((await requests()).at(-1).params, "muteUntil"), false);
  await refresh(); await dialog.getByText("Explicitly unmuted", { exact: true }).waitFor();
  await dialog.getByLabel("Mute using", { exact: true }).selectOption("end");
  const end = new Date(Date.now() + 86400000);
  const localEnd = new Date(end.getTime() - end.getTimezoneOffset() * 60000).toISOString().slice(0, 16);
  await dialog.getByLabel("Local end date and time", { exact: true }).fill(localEnd);
  await control("Review timed mute").click(); await control("Cancel").click();
  await dialog.getByLabel("Custom auto-delete duration", { exact: true }).fill("2");
  await dialog.getByLabel("Auto-delete duration unit", { exact: true }).selectOption("3600");
  await page.evaluate(() => window.flagFixture.delayWrite());
  await control("Review auto-delete timer").click();
  await control("Confirm chat preference").evaluate(el => { el.click(); el.click(); });
  await dialog.getByText("Pending", { exact: true }).waitFor();
  const beforeReturn = (await requests()).length;
  await control("Close").click();
  await button("Alpha, Fixture, connected").click(); await menu("Alpha").click();
  assert.equal(await dialog.getByText("Pending", { exact: true }).count(), 0);
  await control("Close").click(); await button("Beta, Fixture, connected").click();
  await button("Archive").click(); await menu("Beta", 100).click();
  await dialog.getByText("Pending", { exact: true }).waitFor();
  assert.equal(await control("Refresh flags").isDisabled(), true);
  assert.equal((await requests()).length, beforeReturn);
  await page.evaluate(() => window.flagFixture.release());
  await dialog.getByText("Outcome unknown", { exact: true }).waitFor();
  await refresh(); await dialog.getByText("Current timer: 7,200 seconds", { exact: true }).waitFor();
  // The pending A-B-A flow remounted the panel: enter a valid custom timer again.
  await dialog.getByLabel("Custom auto-delete duration", { exact: true }).fill("2");
  await dialog.getByLabel("Auto-delete duration unit", { exact: true }).selectOption("3600");
  await page.evaluate(() => window.flagFixture.lose());
  await control("Review auto-delete off").click(); await control("Confirm chat preference").click();
  await dialog.getByText("Outcome unknown", { exact: true }).waitFor();
  await refresh(); await dialog.getByText("Off", { exact: true }).waitFor();
  await page.evaluate(() => window.flagFixture.readOnly(true)); await refresh();
  assert.equal(await control("Review auto-delete timer").isDisabled(), true);
  assert.equal(await control("Review timed mute").isDisabled(), true);
  await page.evaluate(() => window.flagFixture.readOnly(false)); await refresh();
  await page.evaluate(() => window.flagFixture.disableMute());
  // Wait for the inventory change to invalidate the old proof before reviewing anew.
  await control("Pin chat").waitFor({ state: "hidden" });
  await refresh(); await dialog.getByText("Off", { exact: true }).waitFor();
  assert.equal(await control("Review timed mute").isDisabled(), true);
  assert.equal(await control("Review auto-delete timer").isDisabled(), false);
  assert.deepEqual((await requests()).filter(r => r.method === "setChatAutoDelete").map(r => r.params.seconds), [7200, 0]);
  assert.deepEqual(await page.evaluate(() => window.flagFixture.composer()), composerBefore);

  await page.setViewportSize({ width: 375, height: 740 });
  const mobile = await dialog.evaluate(panel => {
    const rect = panel.getBoundingClientRect();
    const scroller = panel.closest(".chat-pane").querySelector(".chat-scroll").getBoundingClientRect();
    return {
      visible: rect.left >= 0 && rect.right <= innerWidth && rect.top >= 0 && rect.bottom <= innerHeight,
      controlsFit: [...panel.querySelectorAll("button")].every(button => {
        const bounds = button.getBoundingClientRect();
        return bounds.left >= rect.left && bounds.right <= rect.right;
      }),
      chatListFits: scroller.height > 0 && scroller.bottom <= rect.top,
      noPageOverflow: document.documentElement.scrollWidth <= innerWidth,
    };
  });
  assert.deepEqual(mobile, { visible: true, controlsFit: true, chatListFits: true, noPageOverflow: true });
  await snap("chat-flags-mobile.png");
  assert.equal((await requests()).filter(r => r.method === "setChatFlag").length, 9);
  assert.deepEqual((await requests()).filter(r => r.method === "setChatFlag" && r.params.flag === "archived").map(r => r.params.value), [true, false]);
  await page.goto(server.resolvedUrls.local[0] + "?locale=ru");
  await button("Настройки чата «Alpha dialog 0»").click();
  await control("Обновить отметки").click();
  await dialog.getByText("Настройка унаследована; фактическое отключение звука неизвестно.", { exact: true }).waitFor();
  await dialog.getByLabel("Длительность автоудаления", { exact: true }).fill("1");
  await control("Проверить таймер автоудаления").click();
  await control("Подтвердить настройку чата").waitFor();
  // Wrapped header actions must leave a mounted chat row to restore focus to.
  assert.equal(await page.locator(".chat-scroll").evaluate(el => el.getBoundingClientRect().height >= 78), true);
  assert.equal(await button("Настройки чата «Alpha dialog 0»").isVisible(), true);
  await snap("chat-settings-ru-mobile.png");
  await dialog.press("Escape");
  assert.equal(await control("Проверить таймер автоудаления").evaluate(el => el === document.activeElement), true);
  await dialog.press("Escape");
  assert.equal(await button("Настройки чата «Alpha dialog 0»").evaluate(el => el === document.activeElement), true);
  assert.deepEqual(errors, []);
  console.log("Whole-chat preference controls passed Chromium checks.");
} finally { await browser?.close(); await server.close(); }
