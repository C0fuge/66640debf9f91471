import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { createRequire } from "node:module";
import { join } from "node:path";
import { createServer } from "vite";

const { chromium } = createRequire(import.meta.url)("playwright-core");
const server = await createServer({ server: { host: "127.0.0.1", port: 53735, strictPort: false, open: false } });
let browser;
try {
  await server.listen();
  browser = await chromium.launch({ executablePath: process.env.CH_CHROMIUM, headless: true });
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  page.setDefaultTimeout(7500);
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  await page.route("**/src/main.tsx", route => route.fulfill({
    contentType: "text/javascript", body: 'import "/tests/browser/serviceRowsFixture.tsx";',
  }));
  const base = server.resolvedUrls.local[0];
  const goto = flags => page.goto(new URL(flags, base).href);
  const row = id => page.locator(`.chat-row[data-chat-id="${id}"]`);
  const message = id => page.locator(`.thread-row[data-message-id="${id}"]`);
  const button = name => page.getByRole("button", { name, exact: true });
  const pin = () => button("Open pinned message");
  const description = async locator => locator.evaluate(element =>
    document.getElementById(element.getAttribute("aria-describedby"))?.textContent);
  const call = (method, param) => page.evaluate(([method, param]) => window.serviceRows[method](param), [method, param]);
  const requests = () => call("requests");
  const held = () => page.waitForFunction(() => window.serviceRows.held());
  const group = { accountId: "owner", chatId: "group", topicId: null };
  const expected = (thread = group) => ({ method: "openServicePin", params: {
    thread, selection: { messageId: "80", rowKey: "3", ownerContext: {
      accountId: thread.accountId, sessionId: "a".repeat(32), contextToken: "b".repeat(32),
    } }, historyGeneration: "491:5", targetMessageId: "71", limit: 50,
  } });
  async function capture(locale, label) {
    if (process.env.CH_SCREENSHOT_DIR) await mkdir(process.env.CH_SCREENSHOT_DIR, { recursive: true });
    const target = button(label);
    for (const width of [1280, 375]) {
      await page.setViewportSize({ width, height: width === 375 ? 667 : 900 });
      await target.scrollIntoViewIfNeeded();
      const bounds = await target.evaluate(element => {
        const box = element.getBoundingClientRect();
        const viewport = element.closest(".thread-scroll").getBoundingClientRect();
        const hit = document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2);
        return (hit === element || element.contains(hit)) && !element.disabled && box.height >= 44 && box.width > 30
          && Math.abs(box.x + box.width / 2 - viewport.x - viewport.width / 2) <= 1
          && box.left >= viewport.left && box.right <= viewport.right
          && box.top >= viewport.top && box.bottom <= viewport.bottom && box.right <= innerWidth;
      });
      assert.equal(bounds, true, locale + " service pin geometry at " + width);
      if (process.env.CH_SCREENSHOT_DIR) await page.screenshot({ path: join(process.env.CH_SCREENSHOT_DIR, `service-rows-${locale}-${width}.png`) });
    }
    await page.setViewportSize({ width: 1280, height: 900 });
  }

  await goto("");
  await row("group").getByText("Private Actor changed the group name to «Private Title»", { exact: true }).waitFor();
  await row("legacy").getByText("Legacy Actor left the group", { exact: true }).waitFor();
  await row("draft").getByText("Draft: Unsent note", { exact: true }).waitFor();
  assert.equal(await row("draft").getByText(/Private Actor/).count(), 0, "draft has priority");
  await row("group").click();
  await pin().waitFor();
  assert.equal(await description(pin()), "You pinned a message");
  await message("82").getByText("Missed video call (02:28)", { exact: true }).waitFor();
  await message("81").getByText("Private Actor changed the group name to «Private Title»", { exact: true }).waitFor();
  assert.equal(await message("80").locator(".thread-bubble, .thread-message-actions, time").count(), 0);
  assert.equal(await message("79").locator(".thread-bubble").count(), 1);
  assert.equal(await page.locator(".thread-virtual .thread-day").count(), 1);
  await message("80").getByRole("separator", { name: "Unread messages" }).waitFor();
  assert.equal(await page.getByText("Raw native service text must not appear").count(), 0);
  await capture("en", "Open pinned message");
  assert.deepEqual(await requests(), [], "rendering and resizing never read the pin target");

  await call("hold");
  await pin().focus();
  await page.keyboard.press("Enter");
  await held();
  assert.deepEqual(await requests(), [expected()]);
  await call("observe", { kind: "account", accountId: "owner" });
  await call("release");
  await message("71").getByText("Original pin target").waitFor();
  await page.waitForFunction(() => document.activeElement?.dataset.messageId === "71");
  await button("Back to latest saved messages").click();
  await pin().waitFor();

  await call("hold");
  await pin().click();
  await held();
  await call("release", "changedGeneration");
  await page.getByText("This saved-message link expired or changed. Refresh previews.", { exact: true }).waitFor();
  assert.equal(await message("71").count(), 0);

  await call("hold");
  await pin().click();
  await held();
  await row("forum").click();
  await message("80").getByText("You pinned a message", { exact: true }).waitFor();
  assert.equal(await pin().count(), 0, "aggregate forum cannot use a different exact topic");
  await call("release");
  await button("Topics").click();
  await page.getByRole("button", { name: /Topic 42/ }).click();
  await pin().click();
  await message("71").getByText("Original pin target").waitFor();
  assert.deepEqual((await requests()).at(-1), expected({ accountId: "owner", chatId: "forum", topicId: "42" }));
  assert.equal((await call("calls")).some(method => /^(mark|delete|enqueue)/u.test(method)), false, "no read receipt or mutation, including in Ghost mode");

  await button("Back to latest saved messages").click();
  await pin().waitFor();
  await call("hold");
  await pin().click();
  await held();
  await call("release", "changedTopic");
  await page.getByText("Could not open this saved message.", { exact: true }).waitFor();
  assert.equal(await message("71").count(), 0, "another topic cannot replace the original selected history");

  const exactTopic = { accountId: "owner", chatId: "forum", topicId: "42" };
  await call("hold");
  await pin().click();
  await held();
  await call("observe", { kind: "topics", accountId: "owner", chatId: "forum" });
  await call("release");
  await page.locator('.thread-scroll[aria-busy="false"]').waitFor();
  assert.equal(await message("71").count(), 0, "an exact chat Topics invalidation vetoes a held original pin page");
  assert.notEqual(await page.evaluate(() => document.activeElement?.dataset.messageId), "71");
  assert.deepEqual((await requests()).at(-1), expected(exactTopic));

  await call("hold");
  await pin().click();
  await held();
  await call("observe", { kind: "topics", accountId: "owner", chatId: "different-forum" });
  await call("release");
  await page.waitForFunction(() => document.activeElement?.dataset.messageId === "71");
  assert.deepEqual((await requests()).at(-1), expected(exactTopic));

  await goto("?cached");
  await row("group").click();
  await pin().click();
  await page.waitForFunction(() => document.activeElement?.dataset.messageId === "71");
  assert.deepEqual(await requests(), [{ method: "openCachedMessage", params: { thread: group, messageId: "71", limit: 50 } }]);

  await button("Back to latest saved messages").click();
  await pin().waitFor();
  await call("hold");
  await pin().click();
  await held();
  await call("observe", { kind: "account", accountId: "owner" });
  await call("release");
  await pin().waitFor();
  assert.equal(await button("Back to latest saved messages").count(), 0, "cached fallback cannot adopt across invalidation");

  await goto("?cached&noTarget");
  await row("group").click();
  await message("80").getByText("You pinned a message", { exact: true }).waitFor();
  assert.equal(await pin().count(), 0);
  assert.deepEqual(await requests(), []);

  await goto("?streamer");
  await row("group").click();
  await pin().waitFor();
  assert.equal(await description(pin()), "Message hidden");
  const privateData = ["Private Actor", "Private Title", "Legacy Actor", "Unsent note"];
  assert.equal(await page.evaluate(data => data.every(value =>
    !document.body.textContent.includes(value)
    && !Array.from(document.querySelectorAll("[title]")).some(element => element.title.includes(value))), privateData), true, "streamer masks inbox and timeline service text");

  await goto("?ru");
  await row("group").getByText("Private Actor изменил(а) название группы на «Private Title»", { exact: true }).waitFor();
  await row("group").click();
  await message("82").getByText("Пропущенный видеозвонок (02:28)", { exact: true }).waitFor();
  assert.equal(await description(button("Открыть закреплённое сообщение")), "Вы закрепили сообщение");
  await capture("ru", "Открыть закреплённое сообщение");
  await button("Открыть закреплённое сообщение").click();
  await page.waitForFunction(() => document.activeElement?.dataset.messageId === "71");
  assert.deepEqual(await requests(), [expected()]);
  assert.deepEqual(errors, []);
  console.log("Scoped service rows and pin browser paths passed (EN/RU, desktop and 375px)");
} finally {
  await browser?.close();
  await server.close();
}
