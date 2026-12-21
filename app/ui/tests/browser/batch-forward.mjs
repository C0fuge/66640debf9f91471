import { chooseMessageAction, messageTrigger } from "./messageMenu.mjs";
import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { createRequire } from "node:module";
import { join } from "node:path";
import { createServer } from "vite";

const { chromium } = createRequire(import.meta.url)("playwright-core");
const server = await createServer({ server: { host: "127.0.0.1", port: 53177, strictPort: false, open: false } });
let browser;
try {
  await server.listen();
  browser = await chromium.launch({ executablePath: process.env.CH_CHROMIUM, headless: true });
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  await page.route("**/src/main.tsx", route => route.fulfill({
    contentType: "text/javascript", body: 'import "/tests/browser/batchForwardFixture.tsx";',
  }));
  const base = server.resolvedUrls.local[0];
  const dialog = page.locator(".forward-message-dialog");
  const button = name => dialog.getByRole("button", { name, exact: true });
  const input = dialog.getByRole("searchbox");
  const check = name => dialog.getByRole("checkbox", { name, exact: true });
  const resultRows = () => dialog.locator(".forward-results li");
  const calls = () => page.evaluate(() => window.batchForwardFixture.calls());
  const forwards = async () => (await calls()).filter(call => call.method === "forwardMessage" || call.method === "forwardMessageToChats");
  const reviewCalls = async () => (await calls()).filter(call => call.method === "reviewMessageForward");
  const source = page.locator('.thread-row[data-message-id="41"]');
  const openForward = label => chooseMessageAction(page, label, source);
  async function selectSource() {
    await page.locator('.chat-row[data-chat-id="source"]').click();
    await page.getByText("Saved fixture message", { exact: true }).last().waitFor();
  }
  async function snapshot(locale) {
    if (process.env.CH_SCREENSHOT_DIR) await mkdir(process.env.CH_SCREENSHOT_DIR, { recursive: true });
    for (const width of [1280, 375]) {
      await page.setViewportSize({ width, height: width === 375 ? 667 : 900 });
      await dialog.evaluate(element => element.scrollTo({ top: 0, behavior: "instant" }));
      const first = check("Shared name · alpha");
      await first.scrollIntoViewIfNeeded();
      assert.equal(await first.evaluate(element => {
        const rect = element.getBoundingClientRect(), dialog = element.closest("dialog");
        const box = dialog.getBoundingClientRect();
        const hit = document.elementFromPoint(rect.x + rect.width / 2, rect.y + rect.height / 2);
        return (hit === element || element.parentElement.contains(hit))
          && box.left >= 0 && box.right <= innerWidth && dialog.scrollWidth <= dialog.clientWidth + 1;
      }), true);
      const confirm = dialog.locator(".forward-recipient-confirm button[type=submit]");
      assert.equal(await confirm.evaluate(element => {
        const rect = element.getBoundingClientRect(), box = element.closest("dialog").getBoundingClientRect();
        const hit = document.elementFromPoint(rect.x + rect.width / 2, rect.y + rect.height / 2);
        return (hit === element || element.contains(hit)) && rect.height >= 36
          && rect.x >= box.x && rect.right <= box.right && rect.top >= box.top && rect.bottom <= box.bottom;
      }), true);
      if (process.env.CH_SCREENSHOT_DIR) await page.screenshot({ path: join(process.env.CH_SCREENSHOT_DIR, `batch-forward-${locale}-${width}.png`) });
    }
  }

  await page.goto(base);
  await selectSource();
  await openForward("Forward");
  await check("Shared name · alpha").waitFor();
  assert.equal(await button("Forward message").isDisabled(), true);
  assert.equal((await forwards()).length, 0);
  assert.deepEqual((await reviewCalls()).map(call => call.params), [{
    thread: { accountId: "owner", chatId: "source", topicId: null },
    selection: { messageId: "41", rowKey: "1", ownerContext: { accountId: "owner", sessionId: "a".repeat(32), contextToken: "b".repeat(32) } },
    query: "",
  }]);

  // A checkbox never forwards, and editing a query keeps the existing review
  // until the user explicitly searches and clears its stale selection.
  await check("Shared name · beta").focus();
  await page.keyboard.press("Space");
  await input.fill("desk");
  assert.equal(await check("Shared name · beta").isChecked(), true);
  assert.equal((await reviewCalls()).length, 1);
  assert.equal((await forwards()).length, 0);
  await button("Search").click();
  await check("Desk 0").waitFor();
  assert.equal(await dialog.getByRole("checkbox", { checked: true }).count(), 0);
  assert.equal(await button("Forward message").isDisabled(), true);
  await input.fill("");
  await input.press("Enter");
  await check("Shared name · alpha").waitFor();
  const selections = ["Shared name · alpha", "Shared name · beta", "Project room <local>", ...Array.from({ length: 13 }, (_, index) => "Desk " + index)];
  for (const label of selections) await check(label).check();
  assert.equal(await check("Desk 13").isDisabled(), true);
  await check("Desk 12").uncheck();
  assert.equal(await check("Desk 13").isDisabled(), false);
  for (const label of selections.slice(0, -1)) await check(label).uncheck();
  await check("Project room <local>").check();
  await check("Shared name · beta").check();
  await check("Shared name · alpha").check();
  await snapshot("en");
  await page.evaluate(() => window.batchForwardFixture.next("partial", true));
  await button("Forward to 3 chats").click();
  await page.waitForFunction(() => window.batchForwardFixture.held());
  assert.equal(await button("Search").isDisabled(), true);
  assert.equal(await button("Forwarding…").isDisabled(), true);
  assert.equal(await check("Shared name · alpha").isDisabled(), true);
  await page.keyboard.press("Escape");
  assert.equal(await dialog.isVisible(), true);
  assert.deepEqual(await forwards(), [{ method: "forwardMessageToChats", params: {
    thread: { accountId: "owner", chatId: "source", topicId: null }, context: "3".padStart(32, "0"), targetChatIds: ["alpha", "beta", "gamma"],
  } }]);
  await page.evaluate(() => window.batchForwardFixture.release());
  await dialog.getByRole("heading", { name: "Forward results", exact: true }).waitFor();
  assert.deepEqual(await resultRows().allTextContents(), ["Shared name · alphaForwarded", "Shared name · betaNot confirmed", "Project room <local>Not attempted"]);
  assert.equal(await dialog.getByRole("heading", { name: "Forward results", exact: true }).evaluate(element => element === document.activeElement), true);
  assert.equal(await dialog.getByRole("searchbox").count(), 0);
  await button("Close").click();
  await dialog.waitFor({ state: "detached" });
  assert.equal(await messageTrigger(source).evaluate(element => element === document.activeElement), true);

  for (const mode of ["reorder", "lost"]) {
    await openForward("Forward");
    await check("Shared name · alpha").check();
    await check("Shared name · beta").check();
    await page.evaluate(mode => window.batchForwardFixture.next(mode, mode === "lost"), mode);
    const before = (await forwards()).length;
    await button("Forward to 2 chats").click();
    if (mode === "lost") {
      await page.waitForFunction(() => window.batchForwardFixture.held());
      const historyCalls = (await calls()).filter(call => call.method === "history").length;
      await page.evaluate(() => window.batchForwardFixture.reset());
      await page.waitForFunction(count =>
        window.batchForwardFixture.calls().filter(call => call.method === "history").length > count, historyCalls);
      assert.equal(await dialog.isVisible(), true);
      assert.equal(await button("Forwarding…").isDisabled(), true);
      await page.evaluate(() => window.batchForwardFixture.lifecycle());
      assert.equal(await dialog.isVisible(), true);
      await page.evaluate(() => window.batchForwardFixture.release());
    }
    await dialog.getByRole("heading", { name: "Forward results", exact: true }).waitFor();
    if (mode === "lost") {
      await page.evaluate(() => window.batchForwardFixture.reset());
      await dialog.getByRole("heading", { name: "Forward results", exact: true }).waitFor();
    }
    assert.deepEqual(await resultRows().allTextContents(), ["Shared name · alphaNot confirmed", "Shared name · betaNot confirmed"]);
    assert.equal(await dialog.getByRole("searchbox").count(), 0);
    assert.equal((await forwards()).length, before + 1);
    await button("Close").click();
  }
  await openForward("Forward");
  await check("Shared name · alpha").check();
  const unused = (await forwards()).length;
  await page.evaluate(() => window.batchForwardFixture.reset());
  await dialog.waitFor({ state: "detached" });
  assert.equal((await forwards()).length, unused, "a transport reset revokes an unused review");
  await openForward("Forward");
  await check("Shared name · alpha").check();
  await page.evaluate(() => window.batchForwardFixture.connected(false));
  await dialog.getByText("Forwarding is unavailable for this account.", { exact: true }).waitFor();
  assert.equal(await dialog.getByRole("checkbox").count(), 0);
  await page.evaluate(() => window.batchForwardFixture.connected(true));
  await check("Shared name · alpha").waitFor();
  assert.equal(await check("Shared name · alpha").isChecked(), false);
  await page.evaluate(() => window.batchForwardFixture.lifecycle());
  await dialog.waitFor({ state: "detached" });
  await openForward("Forward");
  await check("Shared name · alpha").check();
  await page.evaluate(() => window.batchForwardFixture.next("lost", true));
  await button("Forward message").click();
  await page.waitForFunction(() => window.batchForwardFixture.held());
  await page.evaluate(() => window.batchForwardFixture.reauthenticate());
  await dialog.waitFor({ state: "detached" });
  await page.evaluate(() => window.batchForwardFixture.release());

  await page.goto(new URL("?ru", base).href);
  await selectSource();
  await openForward("Переслать");
  await check("Shared name · alpha").check();
  await check("Shared name · beta").check();
  await snapshot("ru");
  await page.evaluate(() => window.batchForwardFixture.next("refused"));
  await button("Переслать в чаты (2)").click();
  await dialog.getByRole("heading", { name: "Результаты пересылки", exact: true }).waitFor();
  assert.deepEqual(await resultRows().allTextContents(), ["Shared name · alphaПереслано", "Shared name · betaОтклонено"]);

  await page.goto(new URL("?single", base).href);
  await selectSource();
  await openForward("Forward");
  const legacy = dialog.getByRole("combobox", { name: "Recipient chat", exact: true });
  await legacy.selectOption("beta");
  assert.equal(await dialog.getByRole("checkbox").count(), 0);
  await button("Forward message").click();
  await dialog.getByText("Message forwarded.", { exact: true }).waitFor();
  assert.deepEqual(await forwards(), [{ method: "forwardMessage", params: {
    thread: { accountId: "owner", chatId: "source", topicId: null }, context: "1".padStart(32, "0"), targetChatId: "beta",
  } }]);
  await page.goto(new URL("?selection", base).href);
  await selectSource();
  const selectForForwarding = id => chooseMessageAction(page, "Select for forwarding", page.locator(`.thread-row[data-message-id="${id}"]`), true);
  const selectedMessages = page.getByRole("group", { name: "Selected messages", exact: true });
  await selectForForwarding("42");
  await selectedMessages.waitFor();
  await page.keyboard.press("Escape");
  await selectedMessages.waitFor({ state: "hidden" });
  assert.deepEqual(await forwards(), []);
  for (const id of ["42", "41", "43"]) await selectForForwarding(id);
  await selectedMessages.getByText("Selected messages: 3", { exact: true }).waitFor();
  await selectedMessages.getByRole("button", { name: "Forward selected messages", exact: true }).click();
  await check("Shared name · beta").check();
  await check("Shared name · alpha").check();
  await check("Hide sender’s name").check();
  assert.deepEqual(await forwards(), []);
  await snapshot("selected");
  await page.evaluate(() => window.batchForwardFixture.next("partial", true));
  await button("Forward to 2 chats").click();
  await page.waitForFunction(() => window.batchForwardFixture.held());
  const selectedReviews = await reviewCalls();
  assert.equal(selectedReviews.length, 1);
  assert.deepEqual([selectedReviews[0].params.selection.messageId,
    ...selectedReviews[0].params.additionalSources.map(item => item.selection.messageId)], ["42", "41", "43"]);
  assert.deepEqual((await forwards()).map(call => [call.params.context, call.params.targetChatIds, call.params.dropAuthor, call.params.messageCount]), [
    ["1".padStart(32, "0"), ["alpha", "beta"], true, 3],
  ]);
  await page.evaluate(() => window.batchForwardFixture.clearHistory());
  await dialog.waitFor();
  await page.evaluate(() => window.batchForwardFixture.release());
  await dialog.getByRole("heading", { name: "Forward results", exact: true }).waitFor();
  assert.deepEqual(await resultRows().allTextContents(), [
    "Shared name · alpha3 of 3 messages forwarded", "Shared name · beta1 of 3 messages forwarded · Not confirmed",
  ]);
  assert.equal((await forwards()).length, 1);
  await button("Close").click();
  await selectedMessages.waitFor({ state: "detached" });

  await page.goto(new URL("?withLockBoundary", base).href);
  await selectSource();
  await openForward("Forward");
  await check("Shared name · alpha").check();
  await page.evaluate(() => window.batchForwardFixture.next("lost", true));
  await button("Forward message").click();
  await page.waitForFunction(() => window.batchForwardFixture.held());
  await page.evaluate(() => window.batchForwardFixture.locked());
  await page.getByRole("heading", { name: "Contact Hub is locked", exact: true }).waitFor();
  await dialog.waitFor({ state: "detached" });
  await page.evaluate(() => window.batchForwardFixture.release());
  assert.equal((await forwards()).length, 1);
  assert.deepEqual(errors, []);
  console.log("Batch forwarding passed Chromium checks.");
} finally {
  await browser?.close();
  await server.close();
}
