import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { createRequire } from "node:module";
import { join } from "node:path";
import { createServer } from "vite";

const { chromium } = createRequire(import.meta.url)("playwright-core");
const server = await createServer({ server: { host: "127.0.0.1", port: 53176, strictPort: false, open: false } });
let browser;
try {
  await server.listen();
  browser = await chromium.launch({ executablePath: process.env.CH_CHROMIUM, headless: true });
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  await page.route("**/src/main.tsx", route => route.fulfill({
    contentType: "text/javascript", body: 'import "/tests/browser/settingsSearchFixture.tsx";',
  }));
  const base = server.resolvedUrls.local[0];
  await page.goto(base);
  const dialog = page.locator(".preferences-dialog");
  const body = dialog.locator(".preferences-body");
  const input = dialog.getByRole("searchbox");
  const results = () => dialog.locator(".settings-search ul");
  const button = name => dialog.getByRole("button", { name, exact: true });
  const check = name => dialog.getByRole("checkbox", { name, exact: true });
  const select = name => dialog.getByRole("combobox", { name, exact: true });
  const preferences = () => page.evaluate(() => window.settingsSearchFixture.preferences());
  const calls = () => page.evaluate(() => window.settingsSearchFixture.calls());
  const open = name => page.getByRole("button", { name, exact: true }).click();
  async function focused(control) {
    assert.equal(await control.evaluate(element => element === document.activeElement), true);
  }
  async function snapshot(locale) {
    if (process.env.CH_SCREENSHOT_DIR) await mkdir(process.env.CH_SCREENSHOT_DIR, { recursive: true });
    for (const width of [1280, 375]) {
      await page.setViewportSize({ width, height: width === 375 ? 667 : 900 });
      await body.evaluate(element => element.scrollTo({ top: 0, behavior: "instant" }));
      const first = results().getByRole("button").first();
      await first.scrollIntoViewIfNeeded();
      assert.equal(await input.evaluate(element => {
        const rect = element.getBoundingClientRect(), box = element.closest("dialog").getBoundingClientRect();
        return rect.top >= box.top && rect.bottom <= box.bottom;
      }), true);
      assert.equal(await first.evaluate(element => {
        const rect = element.getBoundingClientRect(), dialog = element.closest("dialog");
        const box = dialog.getBoundingClientRect();
        const hit = document.elementFromPoint(rect.x + rect.width / 2, rect.y + rect.height / 2);
        return (hit === element || element.contains(hit)) && rect.width > 0 && rect.height >= 36
          && rect.x >= box.x && rect.right <= box.right && box.left >= 0 && box.right <= innerWidth
          && dialog.scrollWidth <= dialog.clientWidth + 1;
      }), true);
      if (process.env.CH_SCREENSHOT_DIR) await page.screenshot({ path: join(process.env.CH_SCREENSHOT_DIR, `settings-search-${locale}-${width}.png`) });
    }
  }
  await open("App settings");
  assert.equal(await input.getAttribute("aria-label"), "Search settings");
  await focused(select("Theme"));
  assert.equal(await results().count(), 0);
  assert.equal(await button("Save preferences").isDisabled(), true);
  await page.setViewportSize({ width: 375, height: 667 });
  const saveButtonTop = (await button("Save preferences").boundingBox()).y;
  assert.ok(saveButtonTop < 667, "Save is visible as soon as the settings open");
  await body.evaluate(element => element.scrollTo({ top: element.scrollHeight, behavior: "instant" }));
  assert.ok(await body.evaluate(element => element.scrollTop > 0), "the settings content scrolls");
  assert.equal((await button("Save preferences").boundingBox()).y, saveButtonTop, "Save stays in place while scrolling");
  await body.evaluate(element => element.scrollTo({ top: 0, behavior: "instant" }));
  await page.waitForFunction(() => window.settingsSearchFixture.calls().some(call => call.method === "inventory")
    && window.settingsSearchFixture.calls().some(call => call.method === "getGhostMode")
    && window.settingsSearchFixture.calls().some(call => call.method === "getCacheUsage"));
  const baseline = await calls();
  await input.fill("private account label");
  await dialog.getByText("No matching settings.", { exact: true }).waitFor();
  assert.equal(await results().count(), 0);
  await button("Clear search").click();
  await focused(input);
  await input.fill("quiet hours");
  assert.deepEqual(await results().getByRole("button").allTextContents(), ["Quiet hours", "Quiet hours start", "Quiet hours end"]);
  await snapshot("en");
  await input.press("ArrowDown");
  await focused(results().getByRole("button", { name: "Go to Quiet hours", exact: true }));
  await page.keyboard.press("Tab");
  await focused(results().getByRole("button", { name: "Go to Quiet hours start", exact: true }));
  await page.keyboard.press("Enter");
  await focused(dialog.locator('[data-setting="quiet-start"]'));
  const time = dialog.getByLabel("Quiet hours start", { exact: true });
  assert.equal(await time.isDisabled(), true, "jumping to a disabled time does not enable quiet hours");
  assert.equal(await button("Save preferences").isDisabled(), true);
  await input.fill("do not disturb");
  await input.press("Enter");
  await focused(check("Quiet hours"));
  await page.keyboard.press("Space");
  await input.fill("quiet hours start");
  await input.press("Enter");
  await focused(time);
  await time.fill("23:45");
  await input.fill("keyboard shortcut");
  await input.press("Enter");
  await focused(check("Send messages with Ctrl+Enter"));
  await page.keyboard.press("Space");
  await input.fill("chat appearance");
  await input.press("Enter");
  await focused(dialog.locator('legend[data-setting="chat-appearance"]'));
  await input.fill("day blue");
  await input.press("Enter");
  await focused(select("Theme"));
  assert.equal(await select("Theme").inputValue(), "dark");
  await input.fill("font");
  await input.press("Enter");
  await focused(dialog.getByRole("slider", { name: "Message text size", exact: true }));
  await input.fill("data and storage");
  await input.press("Enter");
  const downloads = dialog.getByRole("table", { name: "Automatic media download", exact: true });
  const privatePhotos = downloads.getByRole("spinbutton", { name: "Private chats Photos", exact: true });
  await focused(privatePhotos);
  await dialog.getByText(/2048 MiB per file/).waitFor();
  assert.deepEqual(await downloads.getByRole("spinbutton").evaluateAll(inputs => inputs.map(input => input.value)), Array(12).fill("0"));
  await privatePhotos.fill("20");
  await privatePhotos.fill("4001");
  assert.equal(await privatePhotos.inputValue(), "20");
  await input.fill("ghost mode");
  await input.press("Enter");
  await focused(check("Ghost mode"));
  assert.deepEqual(await calls(), baseline, "queries and local jumps/editing never request settings or accounts");
  assert.equal(await check("Ghost mode").isChecked(), false);

  await input.fill("tags");
  await input.press("Enter");
  const categories = button("Manage relationship categories");
  await focused(categories);
  assert.equal(await page.getByRole("dialog", { name: "Relationship categories", exact: true }).count(), 0);
  await page.keyboard.press("Enter");
  const categoryDialog = page.getByRole("dialog", { name: "Relationship categories", exact: true });
  await categoryDialog.getByRole("button", { name: "Sample category", exact: true }).waitFor();
  await categoryDialog.getByRole("button", { name: "Cancel", exact: true }).click();
  await focused(categories);
  assert.equal(await time.inputValue(), "23:45");
  assert.equal(await check("Send messages with Ctrl+Enter").isChecked(), true);

  await select("Language").selectOption("ru");
  await dialog.getByRole("heading", { name: "Настройки приложения", exact: true }).waitFor();
  assert.equal(await input.getAttribute("aria-label"), "Поиск по настройкам");
  await input.fill("Тихие часы");
  await results().getByRole("button", { name: "Перейти к настройке «Тихие часы»", exact: true }).waitFor();
  await snapshot("ru");
  await results().getByRole("button", { name: "Перейти к настройке «Тихие часы»", exact: true }).click();
  await focused(check("Тихие часы"));
  assert.equal(await dialog.getByLabel("Начало тихих часов", { exact: true }).inputValue(), "23:45");
  await input.fill("автозагрузка медиа");
  await input.press("Enter");
  const russianDownloads = dialog.getByRole("table", { name: "Автозагрузка медиа", exact: true });
  const russianPhotos = russianDownloads.getByRole("spinbutton", { name: "Личные чаты Фото", exact: true });
  await focused(russianPhotos);
  await dialog.getByText(/2048 МиБ/).waitFor();
  assert.equal(await russianPhotos.inputValue(), "20");
  assert.equal(await russianDownloads.evaluate(element => {
    const table = element.getBoundingClientRect();
    const dialog = element.closest("dialog");
    const bounds = dialog.getBoundingClientRect();
    return table.left >= bounds.left && table.right <= bounds.right && dialog.scrollWidth <= dialog.clientWidth + 1
      && Array.from(element.querySelectorAll("input")).every(input => {
        const { width, height } = input.getBoundingClientRect();
        return width >= 36 && height >= 36;
      });
  }), true);
  if (process.env.CH_SCREENSHOT_DIR) await page.screenshot({ path: join(process.env.CH_SCREENSHOT_DIR, "settings-auto-download-ru-375.png") });
  await page.evaluate(() => window.settingsSearchFixture.externalPreferences({ accent: "#112233" }));
  await page.waitForFunction(() => Array.from(document.querySelectorAll(".preferences-actions button")).at(-1).disabled);
  assert.equal((await calls()).filter(call => call.method === "saveAppPreferences").length, 0);
  await button("Отмена").click();
  await dialog.waitFor({ state: "detached" });
  assert.equal((await preferences()).preferences.locale, "en");
  assert.equal((await preferences()).preferences.accent, "#112233");
  await open("App settings");
  assert.equal(await input.inputValue(), "");
  assert.equal(await privatePhotos.inputValue(), "0");
  assert.equal(await check("Quiet hours").isChecked(), false);
  assert.equal(await check("Send messages with Ctrl+Enter").isChecked(), false);
  await input.fill("keyboard shortcut");
  await input.press("Enter");
  await focused(check("Send messages with Ctrl+Enter"));
  await page.keyboard.press("Space");
  await page.setViewportSize({ width: 1280, height: 900 });
  await input.fill("auto-download");
  await input.press("Enter");
  await focused(privatePhotos);
  await privatePhotos.fill("50");
  const channelAudio = downloads.getByRole("spinbutton", { name: "Channels Voice messages and music", exact: true });
  await channelAudio.fill("4000");
  if (process.env.CH_SCREENSHOT_DIR) await page.screenshot({ path: join(process.env.CH_SCREENSHOT_DIR, "settings-auto-download-en-1280.png") });
  await button("Save preferences").click();
  await dialog.getByText("Preferences saved.", { exact: true }).waitFor();
  assert.equal((await preferences()).preferences.sendWithCtrlEnter, true);
  assert.deepEqual((await preferences()).preferences.autoDownload, {
    privateChats: { photos: 50, videos: 0, files: 0, audio: 0 },
    groups: { photos: 0, videos: 0, files: 0, audio: 0 },
    channels: { photos: 0, videos: 0, files: 0, audio: 4000 },
  });

  await input.fill("storage usage");
  await input.press("Enter");
  const storage = dialog.getByRole("region", { name: "Storage usage", exact: true });
  const row = label => storage.locator("dl > div").filter({ hasText: label });
  await row("Thumbnails").getByText("1 KiB", { exact: true }).waitFor();
  await row("Downloaded media").getByText("2 MiB", { exact: true }).waitFor();
  await row("Profile photos").getByText("32 B", { exact: true }).waitFor();
  await row("Cache total").getByText("2.5 MiB", { exact: true }).waitFor();
  const cap = storage.getByLabel("Download cache limit (MiB)", { exact: true });
  assert.equal(await cap.inputValue(), "512");
  await cap.fill("0");
  assert.equal((await preferences()).preferences.mediaCacheMiB, undefined);
  await button("Clear thumbnails").click();
  await row("Thumbnails").getByText("0 B", { exact: true }).waitFor();
  assert.equal(await row("Downloaded media").getByText("2 MiB", { exact: true }).count(), 1);
  assert.equal(await row("Profile photos").getByText("32 B", { exact: true }).count(), 1);
  assert.equal(await row("Cache total").getByText("2.5 MiB", { exact: true }).count(), 1);
  assert.deepEqual((await calls()).filter(call => call.method === "clearMediaCache"),
    [{ method: "clearMediaCache", params: { category: "thumbnails" } }]);
  await button("Open cache folder").click();
  assert.deepEqual(await page.evaluate(() => window.settingsSearchFixture.folderOpens()), ["private-alpha"]);
  await button("Save preferences").click();
  await dialog.getByText("Preferences saved.", { exact: true }).waitFor();
  assert.equal((await preferences()).preferences.mediaCacheMiB, 0);
  await page.setViewportSize({ width: 375, height: 667 });
  await storage.scrollIntoViewIfNeeded();
  assert.equal(await dialog.evaluate(element => element.scrollWidth <= element.clientWidth + 1), true);
  if (process.env.CH_SCREENSHOT_DIR) await page.screenshot({ path: join(process.env.CH_SCREENSHOT_DIR, "settings-cache-en-375.png") });

  await page.goto(new URL("?withoutExtras", base).href);
  await open("App settings");
  for (const query of ["ghost mode", "relationship categories"]) {
    await input.fill(query);
    await dialog.getByText("No matching settings.", { exact: true }).waitFor();
  }
  assert.deepEqual(errors, []);
  console.log("Settings search passed Chromium checks.");
} finally {
  await browser?.close();
  await server.close();
}
