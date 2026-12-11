import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { createRequire } from "node:module";
import { join } from "node:path";
import { createServer } from "vite";

const { chromium } = createRequire(import.meta.url)("playwright-core");
const server = await createServer({ server: { host: "127.0.0.1", port: 53175, strictPort: false, open: false } });
let browser;
try {
  await server.listen();
  browser = await chromium.launch({ executablePath: process.env.CH_CHROMIUM, headless: true });
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  await page.route("**/src/main.tsx", route => route.fulfill({
    contentType: "text/javascript", body: 'import "/tests/browser/chatRowPreviewFixture.tsx";',
  }));
  await page.goto(new URL("?activity", server.resolvedUrls.local[0]).href);
  const pane = page.locator(".chat-pane");
  const button = name => page.getByRole("button", { name, exact: true });
  const row = id => pane.locator(`.chat-row[data-chat-id="${id}"]`);
  const preview = id => row(id).locator(".preview");
  const listActivity = id => row(id).locator(".chat-activity-label");
  const header = page.locator(".thread-heading");
  const headerActivity = header.locator(".chat-activity-label");
  const calls = () => page.evaluate(() => window.chatRowPreviewFixture.calls());
  const activity = (action, { accountId = "Alpha", chatId = "room", topicId = null, userId = "typing-actor-one",
    lifetime = 6000, actorName } = {}) =>
    page.evaluate(({ action, accountId, chatId, topicId, userId, lifetime, actorName }) => {
      window.chatRowPreviewFixture.activity({
        kind: "chatActivity", action, accountId, chatId, topicId, userId,
        expiresAt: action === "cancel" ? null : String(Date.now() + lifetime),
        ...(actorName === undefined ? {} : { actorName }),
      });
    }, { action, accountId, chatId, topicId, userId, lifetime, actorName });
  const visible = (target, text) => target.getByText(text, { exact: true }).waitFor();
  const absent = target => target.waitFor({ state: "detached" });
  const snapshot = async name => {
    if (!process.env.CH_SCREENSHOT_DIR) return;
    await mkdir(process.env.CH_SCREENSHOT_DIR, { recursive: true });
    await page.screenshot({ path: join(process.env.CH_SCREENSHOT_DIR, name) });
  };
  await visible(preview("room"), "Draft:");
  await row("room").click();
  await visible(header, "Alpha Studio");
  await page.waitForFunction(() => window.chatRowPreviewFixture.calls().some(call => call.method === "history"));
  // With the view already open, inbound activity itself may not read or write.
  const baseline = await calls();
  const firstName = "Alice<sample>";
  const secondName = "نورا";
  await activity("typing", { actorName: firstName });
  await visible(listActivity("room"), firstName + " is typing…");
  await visible(headerActivity, "Typing…");
  assert.equal(await listActivity("room").locator('bdi[dir="auto"]').textContent(), firstName);
  assert.equal(await header.getByText(firstName, { exact: true }).count(), 0);
  assert.doesNotMatch(await row("room").innerHTML(), /typing-actor-one|draft&lt;sample&gt;|Cached message/);
  assert.equal(await listActivity("outgoing").count(), 0);

  await activity("recording_voice", { userId: "typing-actor-two", actorName: secondName });
  await visible(listActivity("room"), secondName + " is recording a voice message…");
  await visible(headerActivity, "Recording a voice message…");
  assert.equal(await listActivity("room").locator("bdi").evaluate(node => getComputedStyle(node).direction), "rtl");
  await activity("cancel", { userId: "typing-actor-two" });
  await visible(listActivity("room"), firstName + " is typing…");
  await visible(headerActivity, "Typing…");

  await activity("typing", { chatId: "direct", actorName: "PrivateDM" });
  await visible(listActivity("direct"), "Typing…");
  assert.doesNotMatch(await row("direct").innerHTML(), /PrivateDM/);
  await activity("cancel", { chatId: "direct" });

  await activity("recording_voice", { userId: "typing-actor-two", actorName: secondName });
  await activity("cancel");
  await visible(listActivity("room"), secondName + " is recording a voice message…");
  await snapshot("chat-activity-en-desktop.png");
  await activity("recording_video", { topicId: "2" });
  await visible(listActivity("room"), "Recording a video message…");
  await visible(headerActivity, "Recording a voice message…");
  assert.deepEqual(await calls(), baseline, "observed names and actions issue no read, presence or send, including in Ghost mode");

  // A forum row can show generic activity across its own topics. Its active
  // header does not blend root chat, sibling topic or another account.
  await button("Topics").click();
  await page.getByRole("button").filter({ hasText: "One topic" }).click();
  await visible(header, "One topic");
  await absent(headerActivity);
  await activity("uploading", { topicId: "1" });
  await visible(headerActivity, "Uploading…");
  await activity("choosing_sticker", { accountId: "Beta", topicId: "1" });
  await activity("cancel", { chatId: "outgoing", topicId: "1" });
  await visible(headerActivity, "Uploading…");
  await activity("cancel", { topicId: "1" });
  await absent(headerActivity);
  await visible(listActivity("room"), "Recording a video message…");
  await button("Whole chat").click();
  await visible(headerActivity, "Recording a voice message…");
  await activity("cancel", { userId: "typing-actor-two" });
  await absent(headerActivity);
  await activity("cancel", { topicId: "2" });
  await visible(preview("room"), "Draft:");

  await button("Archive").click();
  await visible(preview("archived"), "Draft:");
  await activity("playing", { chatId: "archived" });
  await visible(listActivity("archived"), "Playing a game…");
  await absent(headerActivity);
  await button("Folder Studio folder").click();
  await visible(listActivity("archived"), "Playing a game…");
  await activity("speaking");
  await visible(listActivity("room"), "Speaking…");
  await visible(headerActivity, "Speaking…");
  await button("Beta, MAX, connected").click();
  await visible(row("room"), "Beta Studio");
  await absent(listActivity("room"));
  await activity("typing", { accountId: "Beta", actorName: "PrivateMAX" });
  await visible(listActivity("room"), "Typing…");
  assert.doesNotMatch(await row("room").innerHTML(), /PrivateMAX/);
  await button("Alpha, Telegram, connected").click();
  await visible(row("room"), "Alpha Studio");
  await absent(listActivity("room"));
  await absent(listActivity("archived"));

  // Ingestion, review admission and a topic cache read do not revoke
  // either chat's already observed activity.
  await activity("typing");
  await activity("uploading", { chatId: "outgoing" });
  await visible(listActivity("room"), "Typing…");
  await visible(listActivity("outgoing"), "Uploading…");
  const accountReads = (await calls()).filter(call => call.method === "listChats").length;
  await page.evaluate(() => {
    const { emit } = window.chatRowPreviewFixture;
    emit({ kind: "account", accountId: "Alpha" });
    emit({ kind: "accountSignOutInvalidated", accountId: "Alpha" });
    emit({ kind: "chatInvalidated", accountId: "Alpha", chatId: "room" });
    emit({ kind: "topics", accountId: "Alpha", chatId: "outgoing" });
  });
  await page.waitForFunction(count =>
    window.chatRowPreviewFixture.calls().filter(call => call.method === "listChats").length > count, accountReads);
  await visible(listActivity("room"), "Typing…");
  await visible(listActivity("outgoing"), "Uploading…");
  await activity("cancel");
  await absent(listActivity("room"));
  await visible(listActivity("outgoing"), "Uploading…");
  await activity("typing");
  await visible(listActivity("room"), "Typing…");
  await page.evaluate(() => window.chatRowPreviewFixture.emit({ kind: "accountActivityReset", accountId: "Beta" }));
  await visible(listActivity("room"), "Typing…");
  await visible(listActivity("outgoing"), "Uploading…");
  const beforeLifecycle = await calls();
  await page.evaluate(() => window.chatRowPreviewFixture.emit({ kind: "accountActivityReset", accountId: "Alpha" }));
  await absent(listActivity("room"));
  await absent(listActivity("outgoing"));
  assert.deepEqual(await calls(), beforeLifecycle);

  // No local write, read or interaction is needed for an expiry or cancel.
  await activity("typing", { lifetime: 1000 });
  await visible(listActivity("room"), "Typing…");
  const during = await calls();
  await absent(listActivity("room"));
  await visible(preview("room"), "Draft:");
  assert.deepEqual(await calls(), during);
  await activity("playing");
  await activity("speaking", { chatId: "outgoing" });
  await visible(listActivity("room"), "Playing a game…");
  await visible(listActivity("outgoing"), "Speaking…");
  await page.evaluate(() => window.chatRowPreviewFixture.emit({ kind: "historyClear", accountId: "Alpha", chatId: "room" }));
  await absent(listActivity("room"));
  await visible(listActivity("outgoing"), "Speaking…");
  await activity("playing");
  await visible(listActivity("room"), "Playing a game…");
  await page.evaluate(() => window.chatRowPreviewFixture.emit({ kind: "reset" }));
  await absent(listActivity("room"));
  await visible(preview("room"), "Draft:");

  await page.evaluate(() => window.chatRowPreviewFixture.setPreferences({ locale: "ru" }));
  await visible(preview("room"), "Черновик:");
  await page.setViewportSize({ width: 375, height: 667 });
  const russianName = "Мария";
  await activity("recording_voice", { actorName: russianName });
  await visible(listActivity("room"), russianName + " записывает голосовое сообщение…");
  assert.equal(await listActivity("room").locator("bdi").textContent(), russianName);
  const narrowFits = () => row("room").evaluate(element => {
    const rect = element.getBoundingClientRect();
    const text = element.querySelector(".preview"), badge = element.querySelector(".unread");
    return rect.left >= 0 && rect.right <= innerWidth && text.getBoundingClientRect().right <= badge.getBoundingClientRect().left
      && getComputedStyle(text).textOverflow === "ellipsis";
  });
  assert.equal(await narrowFits(), true);
  await snapshot("chat-activity-ru-375.png");
  await page.evaluate(() => window.chatRowPreviewFixture.setPreferences({ streamerMode: true }));
  await visible(listActivity("room"), "Записывает голосовое сообщение…");
  assert.equal(await listActivity("room").locator("bdi").count(), 0);
  assert.doesNotMatch(await pane.innerHTML(), /Мария/);
  assert.equal(await narrowFits(), true);
  assert.doesNotMatch(await pane.innerHTML(), /typing-actor|draft&lt;sample&gt;|Cached message|Sender&lt;sample&gt;/);
  await snapshot("chat-activity-streamer-ru-375.png");
  await page.evaluate(() => window.chatRowPreviewFixture.removeAccount("Alpha"));
  await visible(row("room"), "Beta Studio");
  await absent(listActivity("room"));
  assert.deepEqual(errors, []);
  console.log("Inbound chat activity passed Chromium checks.");
} finally {
  await browser?.close();
  await server.close();
}
