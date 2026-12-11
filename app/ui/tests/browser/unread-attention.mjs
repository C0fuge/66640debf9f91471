import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { createRequire } from "node:module";
import { join } from "node:path";
import { createServer } from "vite";

const { chromium } = createRequire(import.meta.url)("playwright-core");
const server = await createServer({ server: { host: "127.0.0.1", port: 53720, strictPort: false, open: false } });
let browser;
try {
  await server.listen();
  browser = await chromium.launch({ executablePath: process.env.CH_CHROMIUM, headless: true });
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  page.setDefaultTimeout(5500);
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  await page.route("**/src/main.tsx", route => route.fulfill({
    contentType: "text/javascript", body: 'import "/tests/browser/unreadAttentionFixture.tsx";',
  }));
  const base = server.resolvedUrls.local[0];
  const list = (thread, kind = "mention") => ({ method: "listUnreadAttention", params: { thread, kind } });
  const reviewId = serial => serial.toString(16).padStart(32, "0");
  const open = (thread, messageId, kind = "mention", review = 1) =>
    ({ method: "openUnreadAttention", params: { thread, kind, reviewId: reviewId(review), messageId, limit: 50 } });
  const mark = (thread, messageIds, kind = "mention", review = 1) =>
    ({ method: "markUnreadAttentionRead", params: { thread, kind, reviewId: reviewId(review), messageIds } });
  const group = { accountId: "owner", chatId: "group", topicId: null };
  const chat = id => page.locator(`.chat-row[data-chat-id="${id}"]`).click();
  const thread = page.locator(".thread-pane");
  const mention = (name = /Jump to unread mention/) => thread.getByRole("button", { name });
  const reaction = (name = /Jump to unread reaction/) => thread.getByRole("button", { name });
  const change = (method, param) => page.evaluate(([method, param]) => window.unreadAttention[method](param), [method, param]);
  const requests = () => change("requests");
  const held = () => page.waitForFunction(() => window.unreadAttention.held());
  const focused = id => page.waitForFunction(id => document.activeElement?.dataset.messageId === id, id);
  async function snapshot(locale) {
    if (process.env.CH_SCREENSHOT_DIR) await mkdir(process.env.CH_SCREENSHOT_DIR, { recursive: true });
    for (const width of [1280, 375]) {
      await page.setViewportSize({ width, height: width === 375 ? 667 : 900 });
      const controls = thread.locator(".thread-attention");
      await controls.first().waitFor({ state: "visible" });
      assert.equal(await controls.count(), 2);
      assert.equal(await controls.evaluateAll(buttons => buttons.every(button => {
        const rect = button.getBoundingClientRect();
        const hit = document.elementFromPoint(rect.x + rect.width / 2, rect.y + rect.height / 2);
        return (hit === button || button.contains(hit)) && !button.disabled && rect.width >= 44 && rect.height >= 44
          && rect.x >= 0 && rect.right <= innerWidth && rect.y >= 0 && rect.bottom <= innerHeight;
      })), true);
      if (process.env.CH_SCREENSHOT_DIR) await page.screenshot({ path: join(process.env.CH_SCREENSHOT_DIR, `unread-attention-${locale}-${width}.png`) });
    }
    await page.setViewportSize({ width: 1280, height: 900 });
  }

  await page.goto(base);
  await chat("group");
  await mention().waitFor();
  await page.waitForFunction(() => [...document.querySelectorAll(".thread-attention")].every(button => !button.disabled));
  await snapshot("en");
  assert.deepEqual(await requests(), []);
  await change("hold", "openUnreadAttention");
  await mention().click();
  await held();
  assert.equal(await mention().isDisabled(), true);
  await mention().evaluate(button => button.click());
  assert.deepEqual(await requests(), [list(group), open(group, "61")]);
  await change("release");
  await focused("61");
  assert.deepEqual(await requests(), [list(group), open(group, "61")]);

  await change("hold", "markUnreadAttentionRead");
  await mention().click();
  await held();
  await focused("68");
  assert.deepEqual(await change("markFocus"), ["68"]);
  assert.deepEqual(await requests(), [list(group), open(group, "61"), open(group, "68"), mark(group, ["61", "68"])]);
  assert.equal(await mention().getAttribute("aria-label"), "Jump to unread mention (2)");
  await change("release");
  await mention().waitFor({ state: "detached" });
  await focused("68");

  await change("ghost", true);
  await reaction().click();
  await focused("82");
  await thread.getByText("Unread counts were kept in ghost mode.", { exact: true }).waitFor();
  assert.deepEqual((await requests()).slice(-2), [list(group, "reaction"), open(group, "82", "reaction", 2)]);
  assert.equal(await reaction().getAttribute("aria-label"), "Jump to unread reaction (1)");

  await change("ghost", false);
  await change("refuseList");
  const beforeRefusal = (await requests()).length;
  await reaction().click();
  await thread.getByText("Unread messages could not be opened.", { exact: true }).waitFor();
  assert.deepEqual((await requests()).slice(beforeRefusal), [list(group, "reaction")]);

  await change("incomplete");
  await reaction().click();
  await thread.getByText("Could not verify the full unread list. The unread count was kept.", { exact: true }).waitFor();
  assert.deepEqual((await requests()).slice(-2), [list(group, "reaction"), open(group, "82", "reaction", 3)]);

  await page.goto(new URL("?ru", base).href);
  await chat("group");
  await mention(/Перейти к непрочитанному упоминанию/).waitFor();
  await page.waitForFunction(() => [...document.querySelectorAll(".thread-attention")].every(button => !button.disabled));
  await snapshot("ru");

  await page.goto(base);
  await chat("group");
  await change("hold", "openUnreadAttention");
  await reaction().click();
  await held();
  await page.getByRole("button", { name: "Beta, MAX, connected", exact: true }).click();
  await chat("max-chat");
  await change("release");
  await thread.getByRole("heading", { name: "MAX fixture" }).waitFor();
  await thread.getByText("Cached message 163", { exact: true }).waitFor();
  assert.equal(await thread.locator(".thread-attention").count(), 0);
  assert.equal(await thread.locator("[data-message-id='82']").count(), 0);
  assert.deepEqual(await requests(), [list(group, "reaction"), open(group, "82", "reaction")]);

  await page.goto(base);
  await chat("forum");
  await page.getByRole("button", { name: "Topics", exact: true }).click();
  await page.getByRole("button", { name: /Topic 42/ }).click();
  const topic = { accountId: "owner", chatId: "forum", topicId: "42" };
  await change("hold", "openUnreadAttention");
  await mention().click();
  await held();
  // Native sparse history ingestion can notify the same account/topic before
  // its exact original response has crossed the App boundary.
  await change("observe", { kind: "account", accountId: "owner" });
  await change("observe", { kind: "topics", accountId: "owner", chatId: "forum" });
  await change("hold", "markUnreadAttentionRead");
  await change("release");
  await held();
  assert.deepEqual(await requests(), [list(topic), open(topic, "52"), mark(topic, ["52"])]);
  await page.getByRole("button", { name: "Whole chat", exact: true }).click();
  await change("release", true);
  await page.getByRole("button", { name: "Topics", exact: true }).click();
  await page.getByRole("button", { name: /Topic 42/ }).click();
  await mention().click();
  await thread.getByText("Could not confirm marking these messages read. Check the unread count.", { exact: true }).waitFor();
  assert.deepEqual(await requests(), [list(topic), open(topic, "52"), mark(topic, ["52"]), list(topic), open(topic, "52", "mention", 2)]);
  assert.deepEqual(await change("markFocus"), ["52"]);

  await page.goto(base);
  await chat("group");
  await mention().click();
  await focused("61");
  assert.equal(await change("replaceReview", { thread: group, kind: "mention" }), reviewId(2));
  await mention().click();
  await thread.getByText("Unread messages could not be opened.", { exact: true }).waitFor();
  assert.deepEqual(await requests(), [list(group), open(group, "61"), open(group, "68")]);
  await mention().click();
  await page.waitForFunction(() => window.unreadAttention.requests().length === 5);
  assert.deepEqual((await requests()).slice(-2), [list(group), open(group, "61", "mention", 3)]);
  await focused("61");

  await page.goto(base);
  await chat("group");
  await mention().click();
  await focused("61");
  await change("hold", "getGhostMode");
  await mention().click();
  await held();
  await focused("68");
  await page.locator(".composer-form textarea").click();
  await change("release");
  await page.waitForFunction(() => !document.querySelector(".thread-attention")?.disabled);
  assert.deepEqual(await requests(), [list(group), open(group, "61"), open(group, "68")]);
  assert.deepEqual(await change("markFocus"), []);
  assert.equal(await mention().getAttribute("aria-label"), "Jump to unread mention (2)");

  await page.goto(new URL("?noReactions", base).href);
  await chat("group");
  await mention().waitFor();
  assert.equal(await reaction().count(), 0);
  assert.deepEqual(await requests(), []);
  assert.deepEqual(errors, []);
  console.log("Unread attention browser paths passed (EN/RU, desktop and 375px)");
} finally {
  await browser?.close();
  await server.close();
}
