import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { createRequire } from "node:module";
import { join } from "node:path";
import { createServer } from "vite";

const { chromium } = createRequire(import.meta.url)("playwright-core");
const server = await createServer({ server: { host: "127.0.0.1", port: 0, open: false } });
let browser;
try {
  await server.listen(process.env.CH_TEST_HTTP_PORT ? Number(process.env.CH_TEST_HTTP_PORT) : undefined);
  browser = await chromium.launch({ executablePath: process.env.CH_CHROMIUM, headless: true });
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  await page.route("**/src/main.tsx", route => route.fulfill({
    contentType: "text/javascript", body: 'import "/tests/browser/actionFixture.tsx";',
  }));
  await page.goto(server.resolvedUrls.local[0]);
  const button = (container, name) => container.getByRole("button", { name, exact: true });
  const writes = () => page.evaluate(() => window.actionFixture.notificationModeWrites());
  const soundWrites = () => page.evaluate(() => window.actionFixture.notificationSoundWrites());
  const globalPreferences = () => page.evaluate(() => window.actionFixture.preferences());
  const source = accountId => ({ accountId, chatId: "chat", topicId: null });
  const pane = page.getByRole("dialog", { name: "Chat preferences for Alpha chat", exact: true });
  const preferences = page.getByRole("dialog", { name: /^(App settings|Настройки приложения)$/ });
  const dialog = page.getByRole("dialog", { name: /^(Notification exceptions|Исключения уведомлений)$/ });
  const rows = dialog.locator(".notification-exception-list > li > button");
  const mode = container => container.getByRole("combobox", { name: /^(Notification mode|Режим уведомлений)$/ });
  const save = container => container.getByRole("button", { name: /^(Save notification mode|Сохранить режим уведомлений)$/ });
  const settled = async (container, value) => {
    await container.getByText("Chat notification setting saved.", { exact: true }).waitFor();
    assert.equal(await mode(container).inputValue(), value);
  };
  const press = async control => { await control.focus(); await page.keyboard.press("Enter"); };
  const capture = async filename => {
    if (!process.env.CH_SCREENSHOT_DIR) return;
    await mkdir(process.env.CH_SCREENSHOT_DIR, { recursive: true });
    await page.screenshot({ path: join(process.env.CH_SCREENSHOT_DIR, filename), animations: "disabled" });
  };
  await page.evaluate(() => window.actionFixture.notificationExceptions());

  await press(button(page, "Chat preferences for Alpha chat"));
  const wallpaperDialog = page.getByRole("dialog", { name: "Chat background", exact: true });
  const wallpaperOpener = button(pane, "Chat background");
  const wallpaperWrites = () => page.evaluate(() => window.actionFixture.wallpaperWrites());
  const wallpaperLayer = page.locator(".thread-stage .chat-wallpaper-layer");
  await press(wallpaperOpener);
  await wallpaperDialog.getByRole("radio", { name: "Dune", exact: true }).check();
  assert.deepEqual(await wallpaperWrites(), []);
  await page.keyboard.press("Escape");
  await wallpaperDialog.waitFor({ state: "detached" });
  assert.equal(await wallpaperOpener.evaluate(element => element === document.activeElement), true);
  await press(wallpaperOpener);
  await wallpaperDialog.getByRole("radio", { name: "Dune", exact: true }).check();
  await press(button(wallpaperDialog, "Apply background"));
  await wallpaperDialog.waitFor({ state: "detached" });
  assert.deepEqual((await wallpaperWrites()).at(-1), {
    thread: source("Alpha"), preset: "dune", expectedRevision: "0".repeat(64),
  });
  await press(button(pane, "Close"));
  await page.getByRole("button").filter({ hasText: "Alpha chat" }).click();
  const dune = wallpaperLayer.and(page.locator('[data-wallpaper="dune"]'));
  await dune.waitFor();
  const initialGradient = await dune.evaluate(element => getComputedStyle(element).backgroundImage);
  const darkGradient = await dune.evaluate(element => {
    const original = document.documentElement.dataset.theme;
    document.documentElement.dataset.theme = original === "dark" ? "light" : "dark";
    const opposite = getComputedStyle(element).backgroundImage;
    document.documentElement.dataset.theme = original;
    return opposite;
  });
  assert.notEqual(initialGradient, darkGradient);
  await button(page, "Beta, Fixture, connected").click();
  await page.getByRole("button").filter({ hasText: "Beta chat" }).click();
  await page.getByRole("heading", { name: "Beta chat", exact: true }).waitFor();
  await wallpaperLayer.waitFor({ state: "detached" });
  await button(page, "Alpha, Fixture, connected").click();
  await page.getByRole("button").filter({ hasText: "Alpha chat" }).click();
  await dune.waitFor();
  await page.setViewportSize({ width: 375, height: 650 });
  await page.locator(".back-to-chats").click();
  await button(page, "Chat preferences for Alpha chat").click();
  await wallpaperOpener.click();
  const reset = wallpaperDialog.getByRole("radio", { name: "Use global background", exact: true });
  await reset.check();
  assert.equal(await wallpaperDialog.evaluate(element => element.scrollWidth <= element.clientWidth + 1), true);
  assert.equal(await wallpaperDialog.locator(".chat-wallpaper-grid").evaluate(grid => {
    const [first, second, third] = grid.children;
    const one = first.getBoundingClientRect(), two = second.getBoundingClientRect(), three = third.getBoundingClientRect();
    const swatch = first.querySelector(".chat-wallpaper-swatch");
    return one.top === two.top && two.left > one.left && three.top > one.top
      && getComputedStyle(swatch).backgroundImage !== "none";
  }), true, "wallpaper swatches are visible in a two-column grid at 375px");
  await capture("chat-background-mobile.png");
  await button(wallpaperDialog, "Apply background").click();
  await wallpaperDialog.waitFor({ state: "detached" });
  await page.setViewportSize({ width: 1280, height: 900 });
  await wallpaperLayer.waitFor({ state: "detached" });
  assert.equal((await wallpaperWrites()).at(-1).preset, null);
  const png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGMIzKgEAAJAATOEe/eGAAAAAElFTkSuQmCC";
  await page.evaluate(({ thread, png }) => window.actionFixture.replaceWallpaperImage(thread, { mime: "image/png", bytesBase64: png }),
    { thread: source("Alpha"), png });
  await wallpaperLayer.and(page.locator('img[data-loaded="true"]')).waitFor();
  assert.equal(await wallpaperLayer.evaluate(element => element.naturalWidth), 1);
  await page.evaluate(thread => new Promise(resolve => {
    const failed = event => {
      if (!(event.target instanceof HTMLImageElement) || !event.target.matches(".chat-wallpaper-image")) return;
      document.removeEventListener("error", failed, true);
      resolve();
    };
    document.addEventListener("error", failed, true);
    window.actionFixture.replaceWallpaperImage(thread, { mime: "image/png", bytesBase64: "aW52YWxpZA==" });
  }), source("Alpha"));
  await wallpaperLayer.waitFor({ state: "detached" });
  await mode(pane).selectOption("never");
  assert.deepEqual(await writes(), [], "choosing a mode alone never saves");
  await press(save(pane));
  await settled(pane, "never");
  assert.deepEqual((await writes()).at(-1), { thread: source("Alpha"), mode: "never", expectedMode: "always", expectedRevision: "1".padStart(64, "0") });
  const sound = pane.getByRole("group", { name: "Notification sound", exact: true });
  const chooseSound = button(sound, "Choose a sound…");
  const resetSound = button(sound, "Use the default sound");
  await sound.getByText("Default sound", { exact: true }).waitFor();
  await page.evaluate(() => window.actionFixture.cancelNotificationSound());
  await press(chooseSound);
  await page.waitForFunction(() => window.actionFixture.notificationSoundWrites().length === 1);
  await sound.getByText("Default sound", { exact: true }).waitFor();
  assert.equal(await resetSound.count(), 0);
  await press(chooseSound);
  await sound.getByText("Custom sound", { exact: true }).waitFor();
  await capture("notification-custom-sound.png");
  await press(resetSound);
  await sound.getByText("Default sound", { exact: true }).waitFor();
  assert.equal(await chooseSound.evaluate(element => document.activeElement === element), true);
  const revisions = (await soundWrites()).map(request => request.expectedRevision);
  assert.deepEqual((await soundWrites()).map(request => request.thread), [source("Alpha"), source("Alpha"), source("Alpha")]);
  assert.equal(revisions[0], revisions[1]);
  assert.notEqual(revisions[1], revisions[2]);
  assert.equal((await writes()).length, 1, "sound changes keep the independent notification mode");
  await page.keyboard.press("Escape");
  await pane.waitFor({ state: "detached" });

  const committed = await globalPreferences();
  await button(page, "App settings").click();
  const enabled = preferences.getByRole("checkbox", { name: "Enable notifications", exact: true });
  assert.equal(await enabled.isChecked(), true);
  await enabled.uncheck();
  await preferences.getByRole("searchbox", { name: "Search settings", exact: true }).fill("notification exceptions");
  await button(preferences.getByRole("list", { name: "Matching settings", exact: true }), "Go to Notification exceptions").click();
  const opener = preferences.locator('[data-setting="notification-exceptions"]');
  assert.equal(await opener.evaluate(element => document.activeElement === element), true, "search focuses the settings entry");
  await page.keyboard.press("Enter");
  await dialog.getByText("Muted in messenger", { exact: true }).waitFor();
  await dialog.getByText("Custom sound", { exact: true }).waitFor();
  assert.equal(await dialog.getByRole("checkbox").count(), 0, "observed messenger flags are passive");
  assert.equal(await rows.count(), 2);

  const first = rows.filter({ hasText: "Alpha" });
  const second = rows.filter({ hasText: "Beta" }).filter({ hasText: "Shared private title <literal>" });
  await press(first);
  await mode(dialog).waitFor();
  assert.equal(await mode(dialog).evaluate(element => document.activeElement === element), true, "keyboard selection focuses its loaded editor");
  await mode(dialog).selectOption("default");
  assert.equal((await writes()).length, 1);
  await press(save(dialog));
  await settled(dialog, "default");
  assert.deepEqual((await writes()).at(-1), { thread: source("Alpha"), mode: "default", expectedMode: "never", expectedRevision: "1".padStart(64, "0") });
  assert.equal(await first.getByText("Muted in messenger", { exact: true }).count(), 1);
  assert.equal(await first.getByText("Never notify", { exact: true }).count(), 0);
  assert.deepEqual(await globalPreferences(), committed, "chat Save neither commits nor discards the preference draft");

  await button(dialog, "Load more exceptions").click();
  await dialog.getByText("Older mute-only title", { exact: true }).waitFor();
  assert.deepEqual((await page.evaluate(() => window.actionFixture.notificationExceptionLists())).at(-1), { cursor: "older-page" });
  await page.evaluate(() => window.actionFixture.holdNotificationMode());
  await mode(dialog).selectOption("always");
  await press(save(dialog));
  await page.waitForFunction(() => window.actionFixture.notificationModeHeld());
  await press(second);
  await page.waitForFunction(() => document.querySelector(".notification-exception-detail select:enabled")?.value === "always");
  await page.evaluate(() => window.actionFixture.releaseNotificationMode());
  await page.waitForFunction(() => !window.actionFixture.notificationModeHeld());
  assert.equal(await second.getAttribute("aria-pressed"), "true");
  assert.equal(await save(dialog).isDisabled(), true, "a late save on Alpha cannot become a new Beta draft");
  assert.deepEqual((await writes()).at(-1), { thread: source("Alpha"), mode: "always", expectedMode: "default", expectedRevision: "1".padStart(64, "0") });

  await mode(dialog).selectOption("never");
  await page.evaluate(thread => window.actionFixture.replaceNotificationScope(thread), source("Beta"));
  await dialog.getByText("The chat notification setting changed. Reload before saving.", { exact: true }).waitFor();
  assert.equal((await writes()).length, 3);
  await press(button(dialog, "Reload notification mode"));
  await page.waitForFunction(() => document.querySelector(".notification-exception-detail select:enabled")?.value === "always");
  await capture("notification-exceptions-desktop.png");

  await page.keyboard.press("Escape");
  await dialog.waitFor({ state: "detached" });
  assert.equal(await opener.evaluate(element => document.activeElement === element), true, "closing exceptions returns to the settings entry");
  assert.equal(await enabled.isChecked(), false, "closing exceptions preserves unsaved global preferences");
  await preferences.getByRole("checkbox", { name: "Streamer mode", exact: true }).check();
  await preferences.getByRole("combobox", { name: "Language", exact: true }).selectOption("ru");
  await page.setViewportSize({ width: 375, height: 667 });
  await button(preferences, "Исключения уведомлений").click();
  const anonymousRow = rows.filter({ hasText: "Чат 1" });
  await anonymousRow.waitFor();
  assert.equal(await dialog.getByText("Shared private title <literal>", { exact: true }).count(), 0);
  assert.equal(await anonymousRow.getByText("Аккаунт 1", { exact: true }).count(), 1);
  await press(anonymousRow);
  await mode(dialog).scrollIntoViewIfNeeded();
  assert.equal(await mode(dialog).evaluate(element => {
    const box = element.getBoundingClientRect();
    const hit = document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2);
    return document.activeElement === element && (hit === element || element.contains(hit));
  }), true, "the Russian mode editor is keyboard and pointer reachable at 375px");
  assert.equal(await dialog.evaluate(element => element.scrollWidth <= element.clientWidth + 1), true);
  await capture("notification-exceptions-streamer-mobile-ru.png");
  const chooseSoundMobile = button(dialog.getByRole("group", { name: "Звук уведомлений", exact: true }), "Выбрать звук…");
  await chooseSoundMobile.scrollIntoViewIfNeeded();
  assert.equal(await chooseSoundMobile.evaluate(element => {
    const box = element.getBoundingClientRect();
    const hit = document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2);
    return box.x >= 0 && box.right <= innerWidth && (hit === element || element.contains(hit));
  }), true, "the Russian sound picker is reachable at 375px");
  await capture("notification-custom-sound-mobile-ru.png");
  await page.keyboard.press("Escape");
  await dialog.waitFor({ state: "detached" });
  assert.deepEqual(await globalPreferences(), committed);
  assert.deepEqual(errors, []);
  console.log("Per-chat notification mode and exceptions passed Chromium checks.");
} finally {
  await browser?.close();
  await server.close();
}
