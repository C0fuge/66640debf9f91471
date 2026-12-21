import { clickVisibleMessageAction } from "./visibleSender.mjs";
import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { createRequire } from "node:module";
import { join } from "node:path";
import { createServer } from "vite";

const { chromium } = createRequire(import.meta.url)("playwright-core");
const server = await createServer({ server: { host: "127.0.0.1", port: 53734, strictPort: false, open: false } });
let browser;
try {
  await server.listen();
  browser = await chromium.launch({ executablePath: process.env.CH_CHROMIUM, headless: true });
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  page.setDefaultTimeout(7500);
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  await page.route("**/src/main.tsx", route => route.fulfill({
    contentType: "text/javascript", body: 'import "/tests/browser/channelCommentsFixture.tsx";',
  }));
  const base = server.resolvedUrls.local[0];
  const button = name => page.getByRole("button", { name, exact: true });
  const dialog = page.locator(".message-replies-panel");
  const field = dialog.locator(".channel-comment-entry textarea");
  const send = () => dialog.getByRole("button", { name: "Send comment", exact: true });
  const call = (method, param) => page.evaluate(([method, param]) => window.channelComments[method](param), [method, param]);
  const requests = () => call("requests");
  const review = (messageId = "70") => call("review", { thread, messageId });
  const chat = id => page.locator(`.chat-row[data-chat-id="${id}"]`).click();
  const open = async (label = "Leave a comment") => { await button(label).click(); await dialog.waitFor(); };
  const close = () => dialog.getByRole("button", { name: "Close comments", exact: true }).click();
  const refresh = () => dialog.getByRole("button", { name: "Refresh comments", exact: true }).click();
  const held = () => page.waitForFunction(() => window.channelComments.held());
  const thread = { accountId: "owner", chatId: "channel", topicId: null };
  const selection = (messageId = "70") => ({ messageId, rowKey: String(1000 + Number(messageId) - 70),
    ownerContext: { accountId: "owner", sessionId: "a".repeat(32), contextToken: "b".repeat(32) } });
  async function capture(locale, label) {
    if (process.env.CH_SCREENSHOT_DIR) await mkdir(process.env.CH_SCREENSHOT_DIR, { recursive: true });
    const target = dialog.getByRole("button", { name: label, exact: true });
    for (const width of [1280, 375]) {
      await page.setViewportSize({ width, height: width === 375 ? 667 : 900 });
      assert.equal(await target.evaluate(element => {
        const box = element.getBoundingClientRect(), panel = element.closest("dialog").getBoundingClientRect();
        const hit = document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2);
        return (hit === element || element.contains(hit)) && !element.disabled && box.height >= 44 && box.width > 30
          && panel.left >= 0 && panel.right <= innerWidth && box.right <= panel.right && box.bottom <= innerHeight;
      }), true);
      if (process.env.CH_SCREENSHOT_DIR) await page.screenshot({ path: join(process.env.CH_SCREENSHOT_DIR, `channel-comments-${locale}-${width}.png`) });
    }
    await page.setViewportSize({ width: 1280, height: 900 });
  }

  await page.goto(base);
  await chat("channel");
  await open();
  await dialog.getByText("No comments yet", { exact: true }).waitFor();
  await field.fill("Hi 😀 finish");
  await field.evaluate(input => input.setSelectionRange(3, 5));
  await field.press("Control+B");
  await field.evaluate(input => input.setSelectionRange(6, 12));
  await field.press("Control+Shift+X");
  await capture("en", "Send comment");
  assert.deepEqual(await requests(), []);
  const original = await review();
  await call("next", "hold");
  await send().click();
  await held();
  await dialog.getByText("Sending comment…", { exact: true }).waitFor();
  assert.equal(await dialog.locator(".channel-comment-echo strong").textContent(), "😀");
  assert.equal(await send().isDisabled(), true);
  assert.deepEqual(await requests(), [{ method: "sendChannelComment", params: {
    thread, selection: selection(), context: original.token, text: "Hi 😀 finish",
    entities: [{ type: "bold", offset: 3, length: 2 }, { type: "strike", offset: 6, length: 6 }],
  } }]);
  await call("release");
  await dialog.getByText("Comment sent.", { exact: true }).waitFor();
  assert.equal(await dialog.locator(".channel-comment-echo").count(), 0);
  assert.equal(await field.inputValue(), "");
  assert.equal(await dialog.locator(".reply-preview-list li").count(), 1);
  assert.equal(await dialog.locator(".reply-preview-list strong").textContent(), "😀");
  assert.equal(await dialog.locator(".reply-preview-list s").textContent(), "finish");
  assert.equal(await page.locator(".thread-scroll").getByText("Hi 😀 finish", { exact: true }).count(), 0);
  assert.equal((await call("calls")).includes("enqueueText"), false);

  await field.fill("Please keep this draft");
  assert.equal(await send().isDisabled(), true, "one review can send only once");
  await refresh();
  await page.waitForFunction(() => !document.querySelector(".channel-comment-entry button")?.disabled);
  await call("next", "refuse");
  await send().click();
  await dialog.getByText("Could not send this comment. Your draft was kept.", { exact: true }).waitFor();
  assert.equal(await field.inputValue(), "Please keep this draft");
  assert.equal(await send().isDisabled(), true);
  assert.notEqual((await requests())[1].params.context, original.token);
  assert.equal(await dialog.locator(".reply-preview-list li").count(), 1);
  await close();

  await open("2 comments");
  await field.fill("Scoped pagination");
  const paged = await review("72");
  await dialog.getByRole("button", { name: "Load more comments", exact: true }).click();
  await dialog.getByText("Earlier reply", { exact: true }).waitFor();
  await send().click();
  await dialog.getByText("Comment sent.", { exact: true }).waitFor();
  assert.deepEqual((await requests()).at(-1).params, { thread, selection: selection("72"), context: paged.token, text: "Scoped pagination" });
  await close();

  await open("1 comment");
  await field.fill("Original held post");
  await call("next", "hold");
  await send().click();
  await held();
  await close();
  await open("2 comments");
  await field.fill("Replacement draft");
  await call("release", true);
  await page.waitForFunction(() => !window.channelComments.held());
  assert.equal(await dialog.getByText("Original held post", { exact: true }).count(), 0);
  assert.equal(await field.inputValue(), "Replacement draft");
  assert.equal(await dialog.getByText(/comment could not be confirmed/).count(), 0);
  await close();
  await open("1 comment");
  await dialog.getByText("The comment could not be confirmed. Check this discussion before sending again.", { exact: true }).waitFor();
  await refresh();
  assert.equal(await send().isDisabled(), true);
  assert.equal((await requests()).length, 4);
  await close();

  await open("2 comments");
  await field.fill("Mismatched linked receipt");
  await call("next", "wrongDiscussion");
  await send().click();
  await dialog.getByText("The comment could not be confirmed. Check this discussion before sending again.", { exact: true }).waitFor();
  assert.equal(await field.inputValue(), "Mismatched linked receipt");
  assert.equal(await dialog.locator(".reply-preview-list").getByText("Mismatched linked receipt").count(), 0);
  await close();

  await chat("group");
  assert.equal(await page.locator(".thread-comments").count(), 0);
  await clickVisibleMessageAction(page, "Check replies");
  await dialog.getByRole("heading", { name: "Reply preview" }).waitFor();
  assert.equal(await field.count(), 0);
  await dialog.getByRole("button", { name: "Close replies", exact: true }).click();
  await button("Beta, MAX, connected").click();
  await chat("max-channel");
  assert.equal(await page.locator(".thread-comments").count(), 0);
  await clickVisibleMessageAction(page, "Check replies");
  await dialog.getByRole("heading", { name: "Reply preview" }).waitFor();
  assert.equal(await field.count(), 0);

  for (const flag of ["readOnly", "noContext"]) {
    await page.goto(new URL("?" + flag, base).href);
    await chat("channel");
    await open();
    await dialog.getByText("No comments yet", { exact: true }).waitFor();
    assert.equal(await field.count(), 0);
    assert.deepEqual(await requests(), []);
  }

  await page.goto(base);
  await chat("channel");
  await open();
  await field.fill("Held before original owner replacement");
  await call("next", "hold");
  await send().click();
  await held();
  await call("observe", { kind: "accountVoiceCaptureReset", accountId: "owner" });
  await dialog.getByText("The reply source changed. Refresh replies.", { exact: true }).waitFor();
  await call("release");
  await page.waitForFunction(() => !document.querySelector(".channel-comment-echo"));
  assert.equal(await dialog.getByText("Comment sent.", { exact: true }).count(), 0);
  assert.equal(await dialog.locator(".reply-preview-list li").count(), 0);
  await refresh();
  await dialog.locator(".reply-preview-list").getByText("Held before original owner replacement", { exact: true }).waitFor();
  assert.equal((await requests()).length, 1);

  async function streamerDraft(text) {
    await page.goto(new URL("?streamer", base).href);
    await chat("channel");
    await open();
    await field.fill(text);
    await field.evaluate(input => input.select());
    await field.press("Control+B");
    await dialog.locator(".composer-formatting summary").click();
    assert.equal(await field.inputValue(), text, "an editable streamer draft stays visible");
    await dialog.locator(".channel-comment-format-preview").getByText(text, { exact: true }).waitFor();
  }
  async function maskedSubmission(text) {
    assert.equal(await field.inputValue(), "");
    assert.equal(await dialog.locator(".channel-comment-format-preview").count(), 0);
    assert.deepEqual(await page.evaluate(text => ({
      visible: document.body.innerText.includes(text),
      textNode: document.body.textContent.includes(text),
      control: Array.from(document.querySelectorAll("input,textarea")).some(element => element.value.includes(text)),
    }), text), { visible: false, textNode: false, control: false });
  }
  const lostDraft = "Private streamer draft held to loss";
  await streamerDraft(lostDraft);
  await call("next", "hold");
  await send().click();
  await held();
  await dialog.getByText("Sending comment…", { exact: true }).waitFor();
  await maskedSubmission(lostDraft);
  await call("observe", { kind: "accountVoiceCaptureReset", accountId: "owner" });
  await dialog.getByText("The reply source changed. Refresh replies.", { exact: true }).waitFor();
  await maskedSubmission(lostDraft);
  await call("release", true);
  await dialog.getByText("The comment could not be confirmed. Check this discussion before sending again.", { exact: true }).waitFor();
  await maskedSubmission(lostDraft);
  await call("streamer", false);
  await page.waitForFunction(text => document.querySelector(".channel-comment-entry textarea")?.value === text, lostDraft);
  assert.equal(await field.evaluate(input => input.readOnly), true);
  assert.equal((await requests()).length, 1);

  const refusedDraft = "Private streamer draft kept on refusal";
  await streamerDraft(refusedDraft);
  await call("next", "holdRefuse");
  await send().click();
  await held();
  await maskedSubmission(refusedDraft);
  await call("release");
  await dialog.getByText("Could not send this comment. Your draft was kept.", { exact: true }).waitFor();
  assert.equal(await field.inputValue(), refusedDraft);
  assert.equal(await field.evaluate(input => input.readOnly), false);
  await dialog.locator(".channel-comment-format-preview").getByText(refusedDraft, { exact: true }).waitFor();
  assert.equal(await send().isDisabled(), true, "refusal restores editing without renewing the spent review");

  await page.goto(new URL("?ru&ctrl", base).href);
  await chat("channel");
  await open("2 комментария");
  await field.fill("Текст");
  await field.press("Enter");
  assert.equal(await field.inputValue(), "Текст\n");
  assert.deepEqual(await requests(), []);
  await capture("ru", "Отправить комментарий");
  await field.press("Control+Enter");
  await dialog.getByText("Комментарий отправлен.", { exact: true }).waitFor();
  assert.equal((await requests()).at(-1).params.text, "Текст\n");
  assert.deepEqual(errors, []);
  console.log("Detached channel comment browser paths passed (EN/RU, desktop and 375px)");
} finally {
  await browser?.close();
  await server.close();
}
