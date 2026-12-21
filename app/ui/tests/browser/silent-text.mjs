import { chooseMessageAction } from "./messageMenu.mjs";
import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { createRequire } from "node:module";
import { join } from "node:path";
import { createServer } from "vite";

const { chromium } = createRequire(import.meta.url)("playwright-core");
const server = await createServer({ server: { host: "127.0.0.1", port: 53178, strictPort: false, open: false } });
let browser;
try {
  await server.listen();
  browser = await chromium.launch({ executablePath: process.env.CH_CHROMIUM, headless: true });
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  await page.route("**/src/main.tsx", route => route.fulfill({
    contentType: "text/javascript", body: 'import "/tests/browser/silentTextFixture.tsx";',
  }));
  const base = server.resolvedUrls.local[0];
  const composer = page.locator(".thread-composer");
  const field = composer.locator(".composer-form textarea");
  const button = name => composer.getByRole("button", { name, exact: true });
  const options = locale => button(locale === "ru" ? "Варианты отправки" : "Send options");
  const openOptions = async (locale = "en") => {
    if (await options(locale).getAttribute("aria-expanded") !== "true") await options(locale).click();
  };
  const silent = (name = "Send without sound") => button(name);
  const sent = () => page.evaluate(() => window.silentTextFixture.calls().filter(call => call.method === "enqueueText").map(call => call.params));
  const owner = { accountId: "owner", sessionId: "a".repeat(32), contextToken: "b".repeat(32) };
  const thread = { accountId: "owner", chatId: "source", topicId: null };
  const scopeReply = { messageId: "41", rowKey: "1", ownerContext: owner };
  const body = text => page.waitForFunction(value => document.querySelector(".composer-form textarea")?.value === value, text);
  const open = async (id = "source") => page.locator(`.chat-row[data-chat-id="${id}"]`).click();
  async function snapshot(locale) {
    if (process.env.CH_SCREENSHOT_DIR) await mkdir(process.env.CH_SCREENSHOT_DIR, { recursive: true });
    for (const width of [1280, 375]) {
      await page.setViewportSize({ width, height: width === 375 ? 667 : 900 });
      await openOptions(locale);
      assert.equal(await options(locale).evaluate(element => {
        const rect = element.getBoundingClientRect(), form = element.closest("form");
        const message = form.querySelector("textarea").getBoundingClientRect();
        const send = form.querySelector(".composer-send").getBoundingClientRect();
        const quiet = form.querySelector(".composer-send-silent");
        const action = quiet.getBoundingClientRect();
        const hit = document.elementFromPoint(action.x + action.width / 2, action.y + action.height / 2);
        return quiet.contains(hit) && !quiet.disabled && action.height >= 36 && rect.width >= 38 && rect.height >= 38
          && message.right <= send.left && send.right <= rect.left && rect.right <= innerWidth && message.width >= 130
          && action.left >= 0 && action.right <= innerWidth && action.top >= 0 && action.bottom <= rect.top;
      }), true);
      if (process.env.CH_SCREENSHOT_DIR) await page.screenshot({ path: join(process.env.CH_SCREENSHOT_DIR, `silent-text-${locale}-${width}.png`) });
    }
  }

  await page.goto(base);
  await open();
  assert.equal(await silent().count(), 0);
  await openOptions();
  assert.equal(await silent().isDisabled(), true);
  await page.keyboard.press("Escape");
  assert.equal(await options("en").evaluate(element => document.activeElement === element), true);
  await field.fill("Ordinary keyboard");
  await field.press("Enter");
  await body("");
  assert.deepEqual(await sent(), [{ thread, text: "Ordinary keyboard" }]);
  await field.fill("Quiet bold");
  await field.evaluate(element => element.setSelectionRange(6, 10));
  await field.press("Control+B");
  await snapshot("en");
  await silent().focus();
  await page.keyboard.press("Space");
  await body("");
  assert.deepEqual((await sent()).at(-1), { thread, text: "Quiet bold", entities: [{ type: "bold", offset: 6, length: 4 }], silent: true });
  await page.setViewportSize({ width: 1280, height: 900 });

  await chooseMessageAction(page, "Reply");
  await field.fill("Quiet reply");
  const messages = (await sent()).length;
  await openOptions();
  await silent().click();
  await body("");
  assert.deepEqual((await sent()).at(-1), { thread, text: "Quiet reply", replyTo: scopeReply, silent: true });
  assert.equal((await sent()).length, messages + 1);
  assert.equal(await composer.getByLabel("Selected reply").count(), 0);

  await field.fill("Wait for current outbox");
  await page.evaluate(() => {
    window.silentTextFixture.pauseOutbox();
    document.querySelector(".composer-send-silent").click();
  });
  await page.waitForFunction(() => window.silentTextFixture.heldOutbox() && document.querySelector(".composer-send-silent").disabled);
  assert.equal((await sent()).length, messages + 1);
  await page.evaluate(() => window.silentTextFixture.releaseOutbox());
  await page.waitForFunction(() => !document.querySelector(".composer-send-silent").disabled);
  await button("Attach").click();
  await button("Create poll").click();
  await page.waitForFunction(() => document.querySelector(".composer-send-silent").disabled);
  await composer.locator(".composer-poll").getByRole("button", { name: "Cancel", exact: true }).click();
  await page.waitForFunction(() => !document.querySelector(".composer-send-silent").disabled);
  await page.evaluate(() => window.silentTextFixture.file(true, true));
  await page.waitForFunction(() => window.silentTextFixture.heldFile() && document.querySelector(".composer-send-silent").disabled);
  await page.evaluate(() => window.silentTextFixture.releaseFile());
  await composer.getByRole("button", { name: /Files · 1/ }).waitFor();
  await page.waitForFunction(() => document.querySelector(".composer-send-silent").disabled);
  await page.evaluate(() => window.silentTextFixture.file(false));
  await page.waitForFunction(() => !document.querySelector(".composer-send-silent").disabled);
  assert.equal((await sent()).length, messages + 1);

  await chooseMessageAction(page, "Reply");
  await field.fill("Keep reply on refusal");
  await page.evaluate(() => window.silentTextFixture.next("unsupported"));
  await openOptions();
  await silent().click();
  await composer.getByText("Silent text is unavailable in this conversation. Your draft was kept.", { exact: true }).waitFor();
  assert.equal(await field.inputValue(), "Keep reply on refusal");
  assert.equal(await composer.getByLabel("Selected reply").count(), 1);
  assert.deepEqual((await sent()).at(-1), { thread, text: "Keep reply on refusal", replyTo: scopeReply, silent: true });
  assert.equal((await sent()).length, messages + 2);

  await field.fill("Keep reply on loss");
  await page.evaluate(() => window.silentTextFixture.next("lost"));
  await openOptions();
  await silent().click();
  await composer.getByText("The silent send may have been accepted. Check the conversation and outbox.", { exact: true }).waitFor();
  await button("Discard draft").waitFor();
  assert.equal(await button("Send again anyway").count(), 0);
  await openOptions();
  assert.equal(await silent().isDisabled(), true);
  assert.equal(await button("Send").isDisabled(), true);
  assert.equal(await field.inputValue(), "Keep reply on loss");
  assert.equal(await composer.getByLabel("Selected reply").count(), 1);
  await field.press("Enter");
  assert.equal((await sent()).length, messages + 3);
  await button("Discard draft").click();
  await body("");

  await field.fill("Held original");
  await page.waitForFunction(() => window.silentTextFixture.ownerDraft() === "Held original");
  await page.evaluate(() => window.silentTextFixture.next("hold"));
  await openOptions();
  await silent().click();
  await page.waitForFunction(() => window.silentTextFixture.heldSend());
  await page.getByRole("button", { name: "Beta, MAX, connected", exact: true }).click();
  await open("max-chat");
  await field.fill("Unrelated MAX draft");
  assert.equal(await silent().count(), 0);
  await page.evaluate(() => window.silentTextFixture.releaseSend());
  await page.waitForFunction(() => window.silentTextFixture.ownerDraft() === "");
  assert.equal(await field.inputValue(), "Unrelated MAX draft");
  assert.deepEqual((await sent()).at(-1), { thread, text: "Held original", silent: true });

  await page.goto(new URL("?ru&ctrl", base).href);
  await open();
  await field.fill("Тихий текст");
  await snapshot("ru");
  await field.press("Enter");
  await body("Тихий текст\n");
  assert.equal((await sent()).length, 0);
  await field.press("Control+Enter");
  await body("");
  assert.deepEqual(await sent(), [{ thread, text: "Тихий текст\n" }]);
  await field.fill("Отправка без звука");
  await openOptions("ru");
  await silent("Отправить без звука").click();
  await body("");
  assert.deepEqual((await sent()).at(-1), { thread, text: "Отправка без звука", silent: true });
  assert.equal((await sent()).length, 2);

  for (const flag of ["older", "objectCapability"]) {
    await page.goto(new URL("?" + flag, base).href);
    await open();
    await field.fill("Legacy ordinary");
    assert.equal(await options("en").count(), 0);
    assert.equal(await silent().count(), 0);
    await button("Send").click();
    await body("");
    assert.deepEqual(await sent(), [{ thread, text: "Legacy ordinary" }]);
  }
  assert.deepEqual(errors, []);
  console.log("Explicit silent text passed Chromium checks.");
} finally {
  await browser?.close();
  await server.close();
}
