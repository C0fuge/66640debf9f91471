import { openThreadActions, pressThreadAction } from "./threadActions.mjs";
import assert from "node:assert/strict";
import { join } from "node:path";

// Own page so the mounted timeline observes the same account and topic events
// as the app without inheriting read state or plugin capabilities from other tests.
export async function checkConversationRead({ browser, url, screenshotDir }) {
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  const button = name => page.getByRole("button", { name, exact: true });
  const mark = button("Mark conversation read");
  const ack = page.getByText("Read status updated.", { exact: true });
  const unknown = page.getByText("The read update could not be confirmed.", { exact: true });
  const stale = page.getByText("Saved history changed. Reload it before marking the conversation read.", { exact: true });
  const scope = { accountId: "Alpha", chatId: "chat", topicId: "forum-remote" };
  const calls = () => page.evaluate(() => window.actionFixture.conversationReadCalls());
  const remoteCount = () => page.evaluate(() => window.actionFixture.nativeReadCalls().length);
  const done = () => page.evaluate(() => window.actionFixture.completedConversationRead());
  const seed = () => page.evaluate(scope => window.actionFixture.seedConversationRead(scope), scope);
  const ready = () => page.waitForFunction(() => Array.from(document.querySelectorAll(".thread-header button"))
    .some(element => element.getAttribute("aria-label") === "Mark conversation read" && !element.disabled));
  const picker = page.locator(".topic-picker");
  async function remoteTopic(refresh = false) {
    await button("Topics").click();
    await picker.locator(".topic-choice").first().waitFor();
    if (refresh) await picker.getByRole("button", { name: "Refresh topics", exact: true }).click();
    const topic = picker.getByRole("button", { name: "Open topic Alpha Remote <topic>", exact: true });
    if (!refresh) {
      for (let index = 0; index < 8 && await topic.count() === 0; ++index) {
        const count = await picker.locator(".topic-choice").count();
        await picker.getByRole("button", { name: "Load more topics", exact: true }).click();
        await picker.locator(".topic-choice").nth(count).waitFor();
      }
    }
    await topic.click();
    await page.getByRole("heading", { name: "Alpha Remote <topic>", exact: true }).waitFor();
  }
  async function delayedMark() {
    await ready();
    await page.evaluate(() => window.actionFixture.nextConversationRead("hold"));
    await mark.click();
    await page.waitForFunction(() => window.actionFixture.pendingConversationRead());
    assert.equal(await mark.isDisabled(), true);
  }
  async function finishHeld() {
    const before = await done();
    await page.evaluate(() => window.actionFixture.releaseConversationRead());
    await page.waitForFunction(before => window.actionFixture.completedConversationRead() === before + 1, before);
  }
  try {
    await page.route("**/src/main.tsx", route => route.fulfill({ contentType: "text/javascript", body: 'import "/tests/browser/actionFixture.tsx";' }));
    await page.goto(url);
    await page.getByRole("button").filter({ hasText: "Alpha chat" }).click();
    await page.getByRole("heading", { name: "Alpha chat", exact: true }).waitFor();
    assert.equal(await mark.count(), 0);
    await page.evaluate(() => window.actionFixture.enableConversationRead());
    const whole = { ...scope, topicId: null };
    const anchor = await page.evaluate(thread => window.actionFixture.seedConversationRead(thread), whole);
    await ready();
    const first = await page.evaluate(thread => window.actionFixture.conversationReadProof(thread), whole);
    const chatRow = page.locator(".chat-row").filter({ hasText: "Alpha chat" });
    const unreadCount = chatRow.getByLabel("1 unread", { exact: true });
    await unreadCount.waitFor();
    await page.evaluate(() => window.actionFixture.holdReadChatSummary());
    await mark.click();
    await ack.waitFor();
    const waitForNewProof = (thread, previous) => page.waitForFunction(({thread,previous}) => {
      const token = window.actionFixture.conversationReadProof(thread)?.ownerContext.contextToken;
      return token && token !== previous;
    }, {thread,previous});
    await waitForNewProof(whole, first.ownerContext.contextToken);
    await page.waitForFunction(() => window.actionFixture.readChatSummaryHeld()
      && document.querySelector('.thread-scroll')?.getAttribute('aria-busy') === 'false');
    assert.equal(await unreadCount.isVisible(), true, "the old unread summary is still displayed");
    assert.equal(await mark.isDisabled(), true, "the fresh proof cannot use the same unread summary consumed by the ACK");
    await page.evaluate(() => window.actionFixture.releaseReadChatSummary());
    await unreadCount.waitFor({ state: "hidden" });
    assert.equal(await mark.isDisabled(), true, "zero unread and no manual mark stay ineligible with the fresh proof");
    assert.deepEqual((await calls())[0].params, { thread: whole, selection: first });
    const beforeUnread = await page.evaluate(thread => window.actionFixture.conversationReadProof(thread), whole);

    await button("Chat preferences for Alpha chat").click();
    const flags = page.getByRole("dialog", { name: "Chat preferences for Alpha chat", exact: true });
    await flags.getByRole("button", { name: "Refresh flags", exact: true }).click();
    await flags.getByRole("button", { name: "Mark as unread", exact: true }).click();
    await flags.getByText("Request acknowledged. Refresh flags to review.", { exact: true }).waitFor();
    await flags.getByRole("button", { name: "Close", exact: true }).click();
    const manualUnread = chatRow.getByLabel("Unread", { exact: true });
    await manualUnread.waitFor();
    await waitForNewProof(whole, beforeUnread.ownerContext.contextToken);
    const unreadProof = await page.evaluate(thread => window.actionFixture.conversationReadProof(thread), whole);
    assert.deepEqual({ messageId: unreadProof.messageId, rowKey: unreadProof.rowKey }, anchor);
    assert.equal((await calls()).length, 1, "marking unread and observing a new proof send no read update");
    await ready();
    await mark.click();
    await ack.waitFor();
    await manualUnread.waitFor({ state: "hidden" });
    assert.equal(await remoteCount(), 2);
    assert.deepEqual((await calls())[1].params, { thread: whole, selection: unreadProof });
    await waitForNewProof(whole, unreadProof.ownerContext.contextToken);
    await page.waitForFunction(() => document.querySelector('.thread-scroll')?.getAttribute('aria-busy') === 'false');
    assert.equal(await mark.isDisabled(), true);
    const topicCallStart = (await calls()).length, topicRemoteStart = await remoteCount();
    const topicCalls = async () => (await calls()).slice(topicCallStart);
    await page.evaluate(() => {
      window.actionFixture.enableForum("Alpha"); window.actionFixture.enableForum("Beta");
      window.actionFixture.capability("topics", true);
    });
    await button("Topics").waitFor();
    assert.equal(await mark.count(), 0, "whole forum has no blanket read action");
    await remoteTopic(true);
    const expectedAnchor = await seed();
    await ready();
    const history = page.locator(".thread-scroll");
    await history.focus(); await page.keyboard.press("End"); await page.keyboard.press("Home");
    assert.deepEqual(await topicCalls(), [], "viewing and scrolling send no read update");

    await page.evaluate(scope => window.actionFixture.shapeConversationReadHistory(scope, "tailGap"), scope);
    await button("Load missing messages").waitFor();
    assert.equal(await mark.isDisabled(), true);
    await page.evaluate(scope => window.actionFixture.shapeConversationReadHistory(scope, "targeted"), scope);
    await button("Load missing messages").waitFor({ state: "hidden" });
    assert.equal(await mark.isDisabled(), true);
    await page.evaluate(scope => window.actionFixture.shapeConversationReadHistory(scope, "earlierGap"), scope);
    await button("Load missing messages").waitFor(); await ready();
    assert.deepEqual(await topicCalls(), []);

    const selection = await page.evaluate(scope => window.actionFixture.conversationReadProof(scope), scope);
    assert.deepEqual({ messageId: selection.messageId, rowKey: selection.rowKey }, expectedAnchor);
    await page.evaluate(() => window.actionFixture.nextConversationRead("stale"));
    await mark.click(); await stale.waitFor();
    assert.equal(await mark.isDisabled(), true);
    assert.equal(await remoteCount() - topicRemoteStart, 0);
    assert.deepEqual((await topicCalls())[0], { method: "markConversationRead", params: { thread: scope, selection } });
    await button("Reload history").click(); await ready();
    const refreshedProof = await page.evaluate(scope => window.actionFixture.conversationReadProof(scope), scope);
    assert.notEqual(refreshedProof.ownerContext.contextToken, selection.ownerContext.contextToken);
    assert.equal((await topicCalls()).length, 1, "fresh proof never triggers a retry on its own");
    await page.evaluate(scope => window.actionFixture.shapeConversationReadHistory(scope, null), scope);
    await button("Load missing messages").waitFor({ state: "hidden" });
    await ready();

    await page.waitForFunction(() => [...document.querySelectorAll(".thread-header button")].some(
      candidate => candidate.textContent === "Ghost mode" && !candidate.disabled));
    await page.keyboard.press("Control+Shift+g");
    await openThreadActions(page);
    await page.getByRole("button", { name: "Ghost mode", pressed: true, exact: true }).waitFor();
    const topicProof = await page.evaluate(thread => window.actionFixture.conversationReadProof(thread), scope);
    await mark.click(); await ack.waitFor();
    await waitForNewProof(scope, topicProof.ownerContext.contextToken);
    await page.waitForFunction(() => document.querySelector('.thread-scroll')?.getAttribute('aria-busy') === 'false');
    assert.equal(await mark.isDisabled(), true, "a cleared topic count also vetoes a fresh proof");
    assert.equal(await remoteCount() - topicRemoteStart, 0, "ghost keeps the explicit operation local in the Core fixture");
    assert.equal((await topicCalls()).length, 2);
    await pressThreadAction(page, "Ghost mode");
    await page.getByRole("button", { name: "Ghost mode", pressed: false, exact: true }).waitFor();
    await seed(); await ready();
    const unknownProof = await page.evaluate(thread => window.actionFixture.conversationReadProof(thread), scope);
    await page.evaluate(() => window.actionFixture.nextConversationRead("unknown"));
    await mark.click(); await unknown.waitFor();
    assert.equal(await ack.count(), 0);
    await pressThreadAction(page, "Refresh");
    await waitForNewProof(scope, unknownProof.ownerContext.contextToken);
    await page.waitForFunction(() => document.querySelector('.thread-scroll')?.getAttribute('aria-busy') === 'false');
    const afterUnknown = await page.evaluate(thread => window.actionFixture.conversationReadProof(thread), scope);
    assert.deepEqual([afterUnknown.messageId, afterUnknown.rowKey], [unknownProof.messageId, unknownProof.rowKey]);
    assert.equal(await mark.isDisabled(), true, "a new proof alone cannot replay an uncertain update for the same anchor");
    assert.equal((await topicCalls()).length, 3);
    assert.equal(await remoteCount() - topicRemoteStart, 1);

    await seed(); await delayedMark();
    await button("Whole chat").click();
    await page.getByRole("heading", { name: "Alpha chat", exact: true }).waitFor();
    await finishHeld();
    assert.equal(await ack.count(), 0, "late original-topic ACK cannot publish in whole chat");
    assert.equal(await mark.count(), 0);
    await remoteTopic();
    await seed(); await delayedMark();
    await button("Beta, Fixture, connected").click();
    await page.getByRole("button").filter({ hasText: "Beta chat" }).click();
    await page.getByRole("heading", { name: "Beta chat", exact: true }).waitFor();
    await finishHeld();
    assert.equal(await ack.count(), 0, "late Alpha ACK cannot publish in Beta");
    assert.equal(await mark.count(), 0);
    assert.equal((await topicCalls()).length, 5);
    assert.deepEqual((await topicCalls()).map(call => call.params.thread), Array(5).fill(scope));

    await button("Alpha, Fixture, connected").click();
    await page.getByRole("button").filter({ hasText: "Alpha chat" }).click();
    await remoteTopic();
    await seed(); await ready();
    await page.evaluate(() => window.actionFixture.accountPhase("Alpha", "stopped"));
    await button("Alpha, Fixture, stopped").waitFor();
    assert.equal(await mark.isDisabled(), true);
    await page.evaluate(() => window.actionFixture.accountPhase("Alpha", "running"));
    await ready();
    await page.setViewportSize({ width: 375, height: 667 });
    await page.evaluate(() => window.actionFixture.externalPreferences({ locale: "ru" }));
    const narrow = button("Отметить переписку прочитанной");
    await narrow.scrollIntoViewIfNeeded();
    assert.equal(await narrow.evaluate(element => {
      const box = element.getBoundingClientRect();
      const hit = document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2);
      return box.left >= 0 && box.right <= innerWidth && (hit === element || element.contains(hit));
    }), true);
    if (screenshotDir) await page.screenshot({ path: join(screenshotDir, "mark-conversation-read-ru-375.png"), fullPage: true });
    assert.deepEqual(errors, []);
  } finally { await page.evaluate(() => window.actionFixture?.releaseReadChatSummary()).catch(() => {}); await page.close(); }
}
