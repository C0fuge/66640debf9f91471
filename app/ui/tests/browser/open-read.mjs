import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { createRequire } from "node:module";
import { join } from "node:path";
import { createServer } from "vite";

const { chromium } = createRequire(import.meta.url)("playwright-core");
const server = await createServer({ server: { host: "127.0.0.1", port: 53726, strictPort: false, open: false } });
let browser;
try {
  await server.listen();
  browser = await chromium.launch({ executablePath: process.env.CH_CHROMIUM, headless: true,
    ignoreDefaultArgs: ["--disable-backgrounding-occluded-windows", "--disable-renderer-backgrounding"] });
  const context = await browser.newContext({ viewport: { width: 1280, height: 900 } });
  const page = await context.newPage();
  page.setDefaultTimeout(7500);
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  await page.route("**/src/main.tsx", route => route.fulfill({
    contentType: "text/javascript", body: 'import "/tests/browser/openReadFixture.tsx";',
  }));
  const base = server.resolvedUrls.local[0];
  const button = name => page.getByRole("button", { name, exact: true });
  const change = (method, param) => page.evaluate(([method, param]) => window.openReadFixture[method](param), [method, param]);
  const requests = () => change("requests");
  const shell = () => page.locator(".chat-row").first().waitFor();
  const open = id => page.locator(`.chat-row[data-chat-id="${id}"]`).click();
  const timeline = page.locator(".thread-scroll");
  const ready = () => page.waitForFunction(() => document.querySelector(".thread-scroll")?.getAttribute("aria-busy") === "false");
  const held = () => page.waitForFunction(() => window.openReadFixture.held());
  const scope = (chatId, topicId = null) => ({ accountId: chatId === "max-direct" ? "other" : "owner", chatId, topicId });
  const mark = button("Mark conversation read");
  const names = {
    en: { settings: "App settings", query: "automatic opening", label: "Mark chats read when opened", save: "Save preferences", saved: "Preferences saved.", cancel: "Cancel" },
    ru: { settings: "Настройки приложения", query: "автоматически при открытии", label: "Отмечать чаты прочитанными при открытии", save: "Сохранить настройки", saved: "Настройки сохранены.", cancel: "Отмена" },
  };
  const dialog = page.locator(".preferences-dialog");
  async function preference(locale, expected, capture = false) {
    const text = names[locale];
    await button(text.settings).click();
    await dialog.getByRole("searchbox").fill(text.query);
    await dialog.locator(".settings-search ul button").filter({ hasText: text.label }).click();
    const check = dialog.getByRole("checkbox", { name: text.label, exact: true });
    assert.equal(await check.isChecked(), expected);
    assert.equal(await check.evaluate(input => document.activeElement === input), true);
    if (capture) {
      if (process.env.CH_SCREENSHOT_DIR) await mkdir(process.env.CH_SCREENSHOT_DIR, { recursive: true });
      for (const width of [1280, 375]) {
        await page.setViewportSize({ width, height: width === 375 ? 667 : 900 });
        await check.locator("..").evaluate(label => label.scrollIntoView({ block: "center", behavior: "instant" }));
        assert.equal(await check.evaluate(input => {
          const label = input.closest("label"), box = label.getBoundingClientRect();
          const hit = document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2);
          return hit && label.contains(hit) && box.x >= 0 && box.right <= innerWidth && box.top >= 0 && box.bottom <= innerHeight;
        }), true);
        if (process.env.CH_SCREENSHOT_DIR) await page.screenshot({ path: join(process.env.CH_SCREENSHOT_DIR, `open-read-${locale}-${width}.png`) });
      }
      await page.setViewportSize({ width: 1280, height: 900 });
    }
    return check;
  }
  async function exactClaim(thread, count = 1) {
    await held();
    const proof = await change("proof", thread);
    const call = (await requests()).at(-1);
    assert.deepEqual(call, { method: "markConversationRead", params: { thread, selection: proof } });
    assert.equal((await requests()).length, count);
    await change("release");
    await ready();
    return proof;
  }

  await page.goto(base);
  await shell();
  await open("first");
  await ready();
  assert.equal(await mark.isEnabled(), true);
  assert.deepEqual(await requests(), []);
  const unchecked = await preference("en", false, true);
  await unchecked.check();
  await dialog.getByRole("button", { name: names.en.cancel, exact: true }).click();
  await open("second");
  await ready();
  assert.deepEqual(await requests(), []);
  assert.deepEqual(await change("saves"), []);

  await (await preference("en", false)).check();
  await dialog.getByRole("button", { name: names.en.save, exact: true }).click();
  await dialog.getByText(names.en.saved, { exact: true }).waitFor();
  await dialog.getByRole("button", { name: names.en.cancel, exact: true }).click();
  assert.equal((await change("preferences")).preferences.markReadOnOpen, true);
  await change("observe", { kind: "account", accountId: "owner" });
  await ready();
  assert.deepEqual(await requests(), [], "enabling while a thread is open never marks it");
  await change("hold", { method: "markConversationRead", chatId: "first" });
  await open("first");
  await exactClaim(scope("first"));
  await change("observe", { kind: "account", accountId: "owner" });
  await ready();
  assert.equal((await requests()).length, 1, "ordinary refresh does not reuse the original open");

  await button("Beta, MAX, connected").click();
  await change("hold", { method: "markConversationRead", chatId: "max-direct" });
  await open("max-direct");
  await exactClaim(scope("max-direct"), 2);

  await page.goto(new URL("?enabled&ru", base).href);
  await shell();
  await preference("ru", true, true);
  await dialog.getByRole("button", { name: names.ru.cancel, exact: true }).click();
  assert.deepEqual(await requests(), []);

  await page.goto(new URL("?enabled&ghost", base).href);
  await open("first");
  await ready();
  assert.deepEqual(await requests(), []);
  await change("ghost", false);
  await ready();
  assert.deepEqual(await requests(), [], "leaving ghost mode does not turn an old open into an automatic read");
  await mark.click();
  await ready();
  assert.equal((await requests()).length, 1, "manual read still works independently");

  await page.goto(new URL("?enabled", base).href);
  await open("targeted");
  await ready();
  assert.deepEqual(await requests(), []);
  await open("long");
  await ready();
  assert.equal(await timeline.locator("[data-message-id='229']").count(), 0, "the current virtual page does not display its exact tail");
  assert.deepEqual(await requests(), []);
  await timeline.focus();
  await page.keyboard.press("Control+End");
  assert.deepEqual(await requests(), [], "scrolling is not a new conversation open");

  await page.goto(new URL("?enabled", base).href);
  await open("forum");
  await ready();
  assert.deepEqual(await requests(), [], "whole forum does not read all topics");
  await button("Topics").click();
  await change("hold", { method: "markConversationRead", chatId: "forum" });
  await button("Open topic Fixture topic 42").click();
  await exactClaim(scope("forum", "42"));

  await page.setViewportSize({ width: 375, height: 667 });
  await page.goto(new URL("?enabled", base).href);
  await change("hold", { method: "history", chatId: "first" });
  await open("first");
  await held();
  await button("Chats").click();
  await change("release");
  // Let the old read settle while the mounted mobile viewport has no rows.
  await page.waitForFunction(() => document.querySelector(".hub")?.dataset.threadOpen === "false"
    && document.querySelector(".thread-scroll")?.getAttribute("aria-busy") === "false"
    && !document.querySelector(".thread-scroll .thread-row"));
  assert.deepEqual(await requests(), []);
  const closedProof = await change("proof", scope("first"));
  await change("hold", { method: "markConversationRead", chatId: "first" });
  await open("first");
  const reopenedProof = await exactClaim(scope("first"));
  assert.notDeepEqual(reopenedProof.ownerContext, closedProof.ownerContext);

  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(new URL("?enabled", base).href);
  await change("hold", { method: "history", chatId: "first" });
  await open("first");
  await held();
  await page.keyboard.press("Control+f");
  await page.locator(".cached-search-panel").waitFor();
  await change("release");
  await ready();
  assert.deepEqual(await requests(), [], "an original reply cannot read behind inline message search");

  await page.goto(new URL("?enabled", base).href);
  await change("hold", { method: "history", chatId: "first" });
  await open("first");
  await held();
  await change("notificationOpen", scope("forum", "42"));
  await page.waitForFunction(() => window.openReadFixture.notificationHeld());
  await change("release");
  await ready();
  await page.getByRole("heading", { name: "Fixture first", exact: true }).waitFor();
  assert.deepEqual(await requests(), [], "same-account notification routing immediately revokes the old open");
  await change("releaseNotification");
  await page.getByRole("heading", { name: "Fixture topic 42", exact: true }).waitFor();
  await ready();
  assert.deepEqual(await requests(), [], "deferred notification targets do not arm an automatic read");
  const notificationEditor = page.locator(".composer-form textarea");
  assert.equal(await notificationEditor.evaluate(editor => document.activeElement === editor), false);
  await change("notificationReply", scope("forum", "42"));
  await page.waitForFunction(() => document.activeElement === document.querySelector(".composer-form textarea"));
  await page.getByRole("heading", { name: "Fixture topic 42", exact: true }).waitFor();
  assert.equal(await notificationEditor.inputValue(), "");
  assert.deepEqual(await requests(), [], "an explicit notification reply only opens the composer");
  assert.deepEqual(await change("enqueues"), []);

  await page.goto(new URL("?enabled", base).href);
  await change("hold", { method: "history", chatId: "first" });
  await open("first");
  await held();
  await button("Passcode").click();
  await page.getByRole("dialog").filter({ hasText: "Passcode" }).waitFor();
  await page.keyboard.press("Escape");
  await change("release");
  await ready();
  assert.deepEqual(await requests(), [], "opening and closing a modal revokes the outstanding open");

  await page.goto(new URL("?enabled", base).href);
  await change("hold", { method: "history", chatId: "first" });
  await open("first");
  await held();
  await page.keyboard.press("Control+l");
  await page.getByRole("heading", { name: "Contact Hub is locked" }).waitFor();
  await change("release");
  await page.getByLabel("Passcode").fill("test");
  await button("Unlock").click();
  await shell();
  assert.deepEqual(await requests(), [], "unlocked shell never adopts an old hidden open");

  await change("hold", { method: "markConversationRead", chatId: "first" });
  await open("first");
  await held();
  await open("second");
  await ready();
  await change("release", true);
  await open("first");
  await ready();
  assert.deepEqual((await requests()).map(call => call.params.thread), [scope("first"), scope("second")]);
  // Live events mark only their own fresh displayed target. A delayed or
  // stale unread badge is independent of the original committed message hint.
  await page.goto(new URL("?enabled", base).href);
  await open("first");
  await page.waitForFunction(() => window.openReadFixture.requests().length === 1);
  await ready();
  await change("hold", { method: "markConversationRead", chatId: "first" });
  const firstLiveHint = await change("arrive", { thread: scope("first"), badge: false });
  await held();
  assert.equal((await requests()).at(-1).params.selection.messageId, "71");
  assert.equal(await timeline.locator("[data-message-id='71']").isVisible(), true);
  await exactClaim(scope("first"), 2);
  await change("observe", firstLiveHint);
  await change("arrive", { thread: scope("second") });
  await change("arrive", { thread: scope("first"), signal: false });
  await ready();
  assert.equal((await requests()).length, 2, "duplicate, foreign and ordinary notices cannot read");
  await change("arrive", { thread: scope("first"), wrongRow: true });
  await ready();
  assert.equal((await requests()).length, 2, "an equal native ID with a different row key cannot read");
  await change("ghost", true);
  await change("arrive", { thread: scope("first") });
  await ready();
  assert.equal((await requests()).length, 2, "live incoming stays unread in ghost mode");
  await change("ghost", false);

  // The actual account subscription serializes History work. The newer exact
  // committed hint supersedes the older one while that earlier page is held.
  await change("hold", { method: "history", chatId: "first" });
  await change("arrive", { thread: scope("first") });
  await held();
  await change("arrive", { thread: scope("first") });
  await change("release");
  await page.waitForFunction(() => window.openReadFixture.requests().length === 3);
  assert.equal((await requests()).at(-1).params.selection.messageId, "76");
  await ready();

  await open("forum");
  await button("Topics").click();
  await button("Open topic Fixture topic 42").click();
  await page.waitForFunction(() => window.openReadFixture.requests().length === 4);
  await ready();
  await change("arrive", { thread: scope("forum", "43") });
  await ready();
  assert.equal((await requests()).length, 4, "incoming from another topic cannot read the active topic");
  await change("arrive", { thread: scope("forum", "42") });
  await page.waitForFunction(() => window.openReadFixture.requests().length === 5);
  await ready();
  assert.deepEqual((await requests()).at(-1).params.thread, scope("forum", "42"));

  // A delayed hint keeps its old original scope revision even when the
  // replacement latest page happens to reuse the message's exact two IDs.
  await open("first");
  await ready();
  const old = await change("arrive", { thread: scope("first"), signal: false });
  await timeline.locator(`[data-message-id="${old.messageId}"]`).waitFor();
  await ready();
  await change("hold", { method: "history", chatId: "first" });
  const readScopeRevision = await change("replaceReadScope", scope("first"));
  await held();
  assert.notEqual(readScopeRevision, old.readScopeRevision);
  await change("observe", old);
  await change("release");
  await ready();
  assert.deepEqual((await change("proof", scope("first"))).messageId, old.messageId);
  assert.deepEqual((await change("proof", scope("first"))).rowKey, old.rowKey);
  assert.equal((await requests()).length, 5, "a prior scope revision cannot read a replacement with equal IDs");
  await change("hold", { method: "markConversationRead", chatId: "first" });
  await change("observe", { ...old, readScopeRevision });
  await exactClaim(scope("first"), 6);

  // Playwright emulates focus on every page by default. Turn that emulation
  // off so switching actual tabs produces Chromium's trusted blur/focus.
  await page.goto(new URL("?enabled", base).href);
  const realFocus = await context.newCDPSession(page);
  await realFocus.send("Emulation.setFocusEmulationEnabled", { enabled: false });
  await page.bringToFront();
  await open("first");
  await page.waitForFunction(() => window.openReadFixture.requests().length === 1);
  await ready();
  const originalScope = await change("readScopeIdentity", scope("first"));
  const background = await context.newPage();
  const backgroundFocus = await context.newCDPSession(background);
  await backgroundFocus.send("Emulation.setFocusEmulationEnabled", { enabled: false });
  await background.bringToFront();
  await page.waitForFunction(() => !document.hasFocus() || document.visibilityState === "hidden", undefined, { polling: 50 });
  await change("arrive", { thread: scope("first") });
  await page.waitForFunction(thread => window.openReadFixture.proof(thread)?.messageId === "71"
    && document.querySelector(".thread-scroll")?.getAttribute("aria-busy") === "false", scope("first"), { polling: 50 });
  assert.equal((await requests()).length, 1, "an incoming message in a hidden window does not send a receipt");
  const backgroundProof = await change("proof", scope("first"));
  assert.equal(await change("readScopeIdentity", scope("first")), originalScope,
    "a new message can keep the exact original conversation");
  await change("hold", { method: "markConversationRead", chatId: "first" });
  await page.bringToFront();
  await held();
  assert.notDeepEqual((await requests()).at(-1).params.selection.ownerContext, backgroundProof.ownerContext);
  await exactClaim(scope("first"), 2);
  await page.evaluate(() => window.dispatchEvent(new FocusEvent("focus")));
  await ready();
  assert.equal((await requests()).length, 2, "ordinary/synthetic focus is not a departure and return");

  await page.keyboard.press("Control+f");
  await page.locator(".cached-search-panel").waitFor();
  await background.bringToFront();
  await page.waitForFunction(() => !document.hasFocus() || document.visibilityState === "hidden", undefined, { polling: 50 });
  await change("arrive", { thread: scope("first") });
  await page.bringToFront();
  await ready();
  assert.equal((await requests()).length, 2, "return with an inline search open does not send");
  await page.keyboard.press("Escape");
  await ready();
  assert.equal((await requests()).length, 2);
  // The account event can load a replacement while the UI still owns its
  // identical selected thread IDs. Restore real focus with that exact
  // latest call held and prove the prior scope cannot authorize the new one.
  await page.goto(new URL("?enabled", base).href);
  await realFocus.send("Emulation.setFocusEmulationEnabled", { enabled: false });
  await page.bringToFront();
  await open("first");
  await page.waitForFunction(() => window.openReadFixture.requests().length === 1);
  await ready();
  const departingScope = await change("readScopeIdentity", scope("first"));
  const departingRow = await change("proof", scope("first"));
  await background.bringToFront();
  await page.waitForFunction(() => !document.hasFocus(), undefined, { polling: 50 });
  await change("replaceReadScope", scope("first"));
  await page.waitForFunction(({ thread, token }) => window.openReadFixture.proof(thread)?.ownerContext.contextToken !== token
    && document.querySelector(".thread-scroll")?.getAttribute("aria-busy") === "false",
  { thread: scope("first"), token: departingRow.ownerContext.contextToken }, { polling: 50 });
  const replacementRow = await change("proof", scope("first"));
  assert.notEqual(await change("readScopeIdentity", scope("first")), departingScope);
  assert.deepEqual([replacementRow.messageId, replacementRow.rowKey], [departingRow.messageId, departingRow.rowKey]);
  await change("hold", { method: "history", chatId: "first" });
  await page.bringToFront();
  await held();
  await change("release");
  await ready();
  assert.equal((await requests()).length, 1, "foreground restoration cannot adopt a replacement scope with equal row IDs");

  await background.close();
  await page.goto(new URL("?paging&ghost", base).href);
  await open("first");
  await ready();
  const older = () => change("olderRequests");
  const earlierButton = button("Load earlier messages");
  assert.equal(await timeline.evaluate(element => element.scrollHeight <= element.clientHeight), true, "fixture starts with a short page");
  assert.deepEqual(await older(), [], "mounting and resting at the top request no earlier page");

  await change("hold", { method: "history", chatId: "first" });
  await timeline.hover();
  await page.mouse.wheel(0, -140);
  await held();
  await button("Loading earlier messages…").waitFor();
  await page.mouse.wheel(0, -140);
  assert.equal((await older()).length, 1, "another gesture while loading adds no request");
  await change("release", true);
  await ready();
  await timeline.focus();
  await page.keyboard.press("ArrowUp");
  assert.equal((await older()).length, 1, "the same failed cursor keeps its manual retry");
  await earlierButton.click();
  await timeline.getByText("Earlier message 60", { exact: true }).waitFor();
  await ready();

  await change("hold", { method: "history", chatId: "first" });
  await timeline.focus();
  await page.keyboard.press("PageUp");
  await held();
  const requestsByWindow = (await older()).map(call => call.params);
  assert.deepEqual(requestsByWindow, ["70", "70", "60"].map(before => ({
    thread: scope("first"), window: { kind: "older", before }, limit: 50,
  })));
  await open("second");
  await ready();
  await change("release");
  await timeline.getByText("Saved second message 70", { exact: true }).waitFor();
  assert.equal(await timeline.getByText(/^Earlier message /).count(), 0, "a late page stays in its original conversation");

  assert.deepEqual(await requests(), [], "paging never marks messages read");

  await page.goto(new URL("?paging&pagingLong&ghost", base).href);
  await open("first");
  await ready();
  await page.waitForFunction(() => document.querySelector(".thread-scroll")?.scrollTop > 100);
  await change("hold", { method: "history", chatId: "first" });
  await timeline.evaluate(element => { element.scrollTop = 0; });
  await held();
  const anchor = timeline.locator('[data-message-id="70"]');
  await anchor.waitFor();
  const anchorOffset = await anchor.evaluate(element => {
    const viewport = element.closest(".thread-scroll");
    const offset = element.getBoundingClientRect().top - viewport.getBoundingClientRect().top;
    return offset >= 0 && offset < viewport.clientHeight ? offset : null;
  });
  assert.notEqual(anchorOffset, null, "opening at unread must not pull the first visible message away while the earlier page is held");
  await change("release");
  await ready();
  await earlierButton.waitFor({ state: "detached" });
  await page.waitForFunction(offset => {
    const viewport = document.querySelector(".thread-scroll");
    const row = viewport?.querySelector('[data-message-id="70"]');
    return row && Math.abs(row.getBoundingClientRect().top - viewport.getBoundingClientRect().top - offset) < 3;
  }, anchorOffset);
  assert.equal((await older()).length, 1);
  assert.deepEqual(await requests(), [], "retaining the reading position sends no acknowledgement");

  await page.setViewportSize({ width: 375, height: 667 });
  const touch = await context.newCDPSession(page);
  await touch.send("Emulation.setTouchEmulationEnabled", { enabled: true });
  await page.goto(new URL("?paging&ghost", base).href);
  await open("first");
  await ready();
  const viewport = await timeline.boundingBox();
  assert.ok(viewport && viewport.height > 140);
  const x = Math.round(viewport.x + viewport.width / 2);
  const y = Math.round(viewport.y + 80);
  await touch.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [{ x, y }] });
  await touch.send("Input.dispatchTouchEvent", { type: "touchMove", touchPoints: [{ x, y: y + 55 }] });
  await touch.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
  await timeline.getByText("Earlier message 60", { exact: true }).waitFor();
  assert.equal((await older()).length, 1, "short touch history loads the preceding batch once");

  assert.deepEqual(errors, []);
  console.log("Conversation read and history paging browser paths passed (EN/RU 1280/375)");
} finally {
  await browser?.close();
  await server.close();
}
