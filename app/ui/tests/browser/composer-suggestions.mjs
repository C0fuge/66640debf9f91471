import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { createRequire } from "node:module";
import { join } from "node:path";
import { createServer } from "vite";

const { chromium } = createRequire(import.meta.url)("playwright-core");
const server = await createServer({ server: { host: "127.0.0.1", port: 53184, strictPort: false, open: false } });
let browser;
try {
  await server.listen();
  browser = await chromium.launch({ executablePath: process.env.CH_CHROMIUM, headless: true });
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  page.setDefaultTimeout(8000);
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  await page.route("**/src/main.tsx", route => route.fulfill({
    contentType: "text/javascript", body: 'import "/tests/browser/composerSuggestionsFixture.tsx";',
  }));
  const base = server.resolvedUrls.local[0];
  const composer = page.locator(".thread-composer");
  const field = composer.locator("textarea");
  const options = composer.getByRole("listbox");
  const choices = options.getByRole("option");
  const suggestion = (name) => choices.filter({ hasText: name });
  const requests = method => page.evaluate(name => window.composerSuggestionsFixture.calls()
    .filter(call => call.method === name).map(call => call.params), method);
  const sent = () => requests("enqueueText");
  const hold = () => page.evaluate(() => window.composerSuggestionsFixture.next("hold"));
  const body = text => page.waitForFunction(value => document.querySelector(".composer-form textarea")?.value === value, text);
  const open = async (id = "source") => {
    await page.locator(`.chat-row[data-chat-id="${id}"]`).click();
    await page.waitForFunction(() => {
      const field = document.querySelector(".composer-form textarea");
      return field && !field.readOnly;
    });
  };
  const atDesktop = () => page.setViewportSize({ width: 1280, height: 900 });
  const group = { accountId: "owner", chatId: "source", topicId: null };
  const rootRequest = (cursor, thread = group) => ({ thread, filter: "all", limit: 32, cursor });

  async function snapshot(locale) {
    if (process.env.CH_SCREENSHOT_DIR) await mkdir(process.env.CH_SCREENSHOT_DIR, { recursive: true });
    for (const width of [1280, 375]) {
      await page.setViewportSize({ width, height: width === 375 ? 667 : 900 });
      await page.waitForFunction(() => {
        const first = document.querySelector(".composer-suggestions li");
        const field = document.querySelector(".composer-form textarea");
        if (!first || !field) return false;
        const option = first.getBoundingClientRect(), input = field.getBoundingClientRect();
        const hit = document.elementFromPoint(option.x + option.width / 2, option.y + option.height / 2);
        return (hit === first || first.contains(hit)) && option.width >= 160 && option.height >= 34
          && option.left >= 0 && option.right <= innerWidth && option.top >= 0 && option.bottom <= input.top
          && input.left >= 0 && input.right <= innerWidth && input.width >= 130 && input.bottom <= innerHeight;
      });
      if (process.env.CH_SCREENSHOT_DIR) await page.screenshot({ path: join(process.env.CH_SCREENSHOT_DIR, `composer-suggestions-${locale}-${width}.png`) });
    }
  }

  await page.goto(base);
  await open();
  await field.focus();
  assert.deepEqual(await requests("listChatMembers"), []);
  await field.fill("😀 :sm");
  await composer.getByRole("listbox", { name: "Emoji suggestions" }).waitFor();
  await field.evaluate(input => input.setSelectionRange(3, 6));
  await field.press("Control+B");
  await options.waitFor({ state: "hidden" });
  await field.press("End");
  await suggestion(":smile:").waitFor();
  await field.press("ArrowDown");
  await field.press("ArrowUp");
  assert.match(await choices.filter({ hasText: ":smile:" }).getAttribute("aria-selected"), /^true$/);
  await field.press("Enter");
  await body("😀 😄");
  await page.waitForFunction(() => {
    const { text, entities } = window.composerSuggestionsFixture.draft();
    return text === "😀 😄" && entities.some(span => span.type === "bold" && span.offset === 3 && span.length === 2);
  });
  assert.deepEqual(await sent(), []);
  assert.deepEqual(await requests("listChatMembers"), []);

  await field.fill(":sm");
  await options.waitFor();
  await field.press("Tab");
  await body("😄");
  assert.equal(await field.evaluate(node => document.activeElement === node), true);
  await field.fill(":sm");
  await options.waitFor();
  await field.press("Escape");
  await options.waitFor({ state: "hidden" });
  await field.press("ArrowLeft");
  await field.press("ArrowRight");
  assert.equal(await options.count(), 0);
  await field.fill(":unknown_shortcode");
  await composer.getByText("No matching emoji.", { exact: true }).waitFor();
  assert.deepEqual(await sent(), []);

  await field.fill(":sm");
  await options.waitFor();
  await field.dispatchEvent("compositionstart", { data: "" });
  await options.waitFor({ state: "hidden" });
  await field.press("Enter");
  assert.deepEqual(await sent(), []);
  await field.dispatchEvent("compositionend", { data: "" });
  await field.fill("mail@al");
  assert.deepEqual(await requests("listChatMembers"), []);

  await hold();
  await field.fill("@a");
  await composer.getByText("Loading group members…", { exact: true }).waitFor();
  await page.waitForFunction(() => window.composerSuggestionsFixture.held());
  await field.press("l");
  assert.deepEqual(await requests("listChatMembers"), [rootRequest(null)]);
  await open("other");
  await field.fill("@al");
  await suggestion("@alice").waitFor();
  await open();
  await field.fill("@ali");
  assert.deepEqual(await requests("listChatMembers"), [rootRequest(null), rootRequest(null, { ...group, chatId: "other" }),
    rootRequest("native-cursor", { ...group, chatId: "other" })]);
  await page.evaluate(() => window.composerSuggestionsFixture.release());
  await suggestion("@alice").waitFor();
  assert.equal(await suggestion("Stale member").count(), 0);
  await suggestion("Alice Without Username").waitFor();
  assert.deepEqual((await requests("listChatMembers")).slice(-2), [rootRequest(null), rootRequest("native-cursor")]);
  assert.equal((await requests("listChatMembers")).some(request => request.cursor === "stale-cursor"), false);
  await snapshot("en");
  await atDesktop();
  await suggestion("@alice").click();
  await body("@alice ");
  assert.equal(await field.evaluate(node => node.selectionStart), 7);
  await page.waitForFunction(() => window.composerSuggestionsFixture.draft().entities.some(span =>
    span.type === "mention" && span.offset === 0 && span.length === 6));
  assert.deepEqual(await sent(), []);
  await field.press("End");
  await field.press("n");
  await field.evaluate(input => input.setSelectionRange(6, 7));
  await field.press("Backspace");
  await body("@alicen");
  await page.waitForFunction(() => window.composerSuggestionsFixture.draft().text === "@alicen"
    && !window.composerSuggestionsFixture.draft().entities.length);
  await field.fill("@ali");
  await suggestion("@alice").click();
  await body("@alice ");
  await field.evaluate(input => input.setSelectionRange(4, 5));
  await field.press("x");
  await body("@alixe ");
  await page.waitForFunction(() => window.composerSuggestionsFixture.draft().text === "@alixe "
    && !window.composerSuggestionsFixture.draft().entities.length);

  await page.evaluate(() => {
    window.composerSuggestionsFixture.lifecycle();
    window.composerSuggestionsFixture.next("hold");
  });
  await field.fill("@sta");
  await page.waitForFunction(() => window.composerSuggestionsFixture.held());
  await page.evaluate(thread => window.composerSuggestionsFixture.invalidate({ ...thread, chatId: "other" }), group);
  await composer.getByText("Loading group members…", { exact: true }).waitFor();
  await page.evaluate(thread => window.composerSuggestionsFixture.invalidate(thread), group);
  await composer.getByText("Loading group members…", { exact: true }).waitFor({ state: "hidden" });
  await page.evaluate(() => {
    window.composerSuggestionsFixture.release();
    window.composerSuggestionsFixture.next("foreign");
  });
  await field.fill("@out");
  await composer.getByText("Could not load group members.", { exact: true }).waitFor();
  assert.equal(await options.count(), 0);
  assert.deepEqual(await sent(), []);
  await page.getByRole("button", { name: "Beta, MAX, connected", exact: true }).click();
  await open("same-looking-group");
  const requestCount = (await requests("listChatMembers")).length;
  await field.fill("@al");
  assert.equal(await options.count(), 0);
  await field.fill(":sm");
  await suggestion(":smile:").waitFor();
  await field.press("Enter");
  await body("😄");
  assert.deepEqual(await sent(), []);
  assert.equal((await requests("listChatMembers")).length, requestCount);
  assert.equal((await requests("listChatMembers")).some(request => request.cursor === "stale-cursor"), false);

  await page.goto(base);
  await open();
  await field.fill("@with");
  const linkedOption = suggestion("Alice Without Username");
  await linkedOption.waitFor();
  await snapshot("linked");
  await atDesktop();
  await linkedOption.click();
  const linkedText = "Alice Without Username ";
  const linkedEntity = { type: "mention_name", offset: 0, length: linkedText.length - 1, userId: "2" };
  await body(linkedText);
  await page.waitForFunction(entity => window.composerSuggestionsFixture.draft().entities.some(span =>
    span.type === entity.type && span.offset === entity.offset && span.length === entity.length && span.userId === entity.userId), linkedEntity);
  await field.press("Enter");
  await body("");
  assert.deepEqual(await sent(), [{ thread: group, text: linkedText, entities: [linkedEntity] }]);

  await page.goto(new URL("?ru&ctrl", base).href);
  await open();
  await field.fill("@al");
  await composer.getByRole("listbox", { name: "Подсказки участников" }).waitFor();
  await snapshot("ru");
  await atDesktop();
  await field.press("Control+Enter");
  await body("");
  assert.deepEqual(await sent(), [{ thread: group, text: "@al" }]);
  await field.fill(":sm");
  await composer.getByRole("listbox", { name: "Подсказки эмодзи" }).waitFor();
  await field.press("Enter");
  await body("😄");
  assert.equal((await sent()).length, 1);
  await field.fill(":not_found");
  await composer.getByText("Подходящих эмодзи нет.", { exact: true }).waitFor();
  await field.press("Enter");
  await body(":not_found\n");
  assert.equal((await sent()).length, 1);

  await page.goto(new URL("?mention-profile", base).href);
  await open();
  const mention = page.getByRole("button", { name: "Alice Without Username", exact: true });
  const reveal = page.getByRole("button", { name: "Reveal spoiler", exact: true });
  await reveal.waitFor();
  assert.equal(await mention.count(), 0);
  await reveal.click();
  await mention.waitFor();
  assert.deepEqual(await requests("getMentionProfile"), []);
  await mention.focus();
  await mention.press("Enter");
  const profile = page.getByRole("dialog", { name: "User profile", exact: true });
  await profile.getByRole("heading", { name: "Exact linked member", exact: true }).waitFor();
  if (process.env.CH_SCREENSHOT_DIR) {
    await page.setViewportSize({ width: 375, height: 667 });
    await page.screenshot({ path: join(process.env.CH_SCREENSHOT_DIR, "linked-mention-profile-375.png") });
    await atDesktop();
  }
  assert.deepEqual(await requests("getMentionProfile"), [{
    thread: group, selection: { rowKey: "1", messageId: "41", ownerContext: {
      accountId: group.accountId, sessionId: "a".repeat(32), contextToken: "b".repeat(32),
    } }, mention: { offset: 3, length: 22, userId: "9223372036854775807" },
  }]);
  await profile.getByRole("button", { name: "Close profile", exact: true }).click();
  await profile.waitFor({ state: "hidden" });

  await page.goto(new URL("?mention-profile&streamer", base).href);
  await open();
  await page.getByText("Message hidden", { exact: true }).first().waitFor();
  assert.equal(await mention.count(), 0);
  assert.deepEqual(await requests("getMentionProfile"), []);
  await field.fill("@ali");
  await suggestion("@alice").waitFor();
  assert.deepEqual(await choices.allTextContents(), ["@alice"]);
  assert.equal(await composer.getByText("Alice Sample", { exact: true }).count(), 0);
  await field.fill("@with");
  await composer.getByText("No matching members.", { exact: true }).waitFor();
  assert.equal(await suggestion("Alice Without Username").count(), 0);
  await field.fill("@printed");
  await suggestion("@printedname").waitFor();
  assert.deepEqual(await choices.allTextContents(), ["@printedname"]);
  assert.deepEqual(await sent(), []);
  assert.deepEqual(await page.evaluate(() => window.composerSuggestionsFixture.calls()
    .filter(call => /typing|status|presence|online/i.test(call.method) && call.method !== "getAppLock")), []);
  assert.deepEqual(errors, []);
  console.log("Composer suggestions passed Chromium checks.");
} finally {
  await browser?.close();
  await server.close();
}
