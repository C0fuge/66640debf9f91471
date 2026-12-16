import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { createRequire } from "node:module";
import { join } from "node:path";
import { createServer } from "vite";

const { chromium } = createRequire(import.meta.url)("playwright-core");
const server = await createServer({ server: { host: "127.0.0.1", port: 53247, strictPort: false, open: false } });
let browser;
try {
  await server.listen();
  browser = await chromium.launch({ executablePath: process.env.CH_CHROMIUM, headless: true });
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  page.setDefaultTimeout(10000);
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  await page.route("**/src/main.tsx", route => route.fulfill({ contentType: "text/javascript", body: 'import "/tests/browser/settingsSearchFixture.tsx";' }));
  const base = server.resolvedUrls.local[0];
  const calls = method => page.evaluate(name => window.settingsSearchFixture.calls().filter(call => call.method === name), method);
  const open = async (location, title = "App settings") => {
    await page.goto(new URL(location, base).href);
    await page.getByRole("button", { name: title, exact: true }).click();
  };
  async function snapshot(name) {
    if (!process.env.CH_SCREENSHOT_DIR) return;
    await mkdir(process.env.CH_SCREENSHOT_DIR, { recursive: true });
    await page.screenshot({ path: join(process.env.CH_SCREENSHOT_DIR, name) });
  }

  const dialog = page.locator(".preferences-dialog");
  const download = dialog.getByRole("region", { name: "Download folder", exact: true });
  const choose = download.getByRole("button", { name: "Choose download folder", exact: true });
  const ask = download.getByRole("checkbox", { name: "Ask where to save each file", exact: true });
  const clear = download.getByRole("button", { name: "Clear download folder", exact: true });
  await open("?desktopStorage");
  await download.getByText("No download folder selected.", { exact: true }).waitFor();
  assert.equal(await ask.isChecked(), true);
  assert.equal(await ask.evaluate(node => {
    const box = node.getBoundingClientRect();
    const label = node.closest("label").getBoundingClientRect();
    return box.width <= 24 && box.height <= 24 && label.height <= 64;
  }), true, "the checkbox keeps its own dimensions next to its label");
  assert.equal(await clear.count(), 0);
  await dialog.getByRole("searchbox").fill("download folder");
  await dialog.getByRole("button", { name: "Go to Download folder", exact: true }).click();
  assert.equal(await choose.evaluate(node => node === document.activeElement), true);
  await choose.evaluate(node => node.click());
  assert.deepEqual(await calls("chooseDownloadFolder"), []);

  await page.evaluate(() => window.settingsSearchFixture.chooseDownloadOutcome("cancel"));
  await choose.click();
  await download.getByText("No download folder selected.", { exact: true }).waitFor();
  assert.equal((await calls("chooseDownloadFolder")).length, 1);
  await page.evaluate(() => window.settingsSearchFixture.chooseDownloadOutcome("fail"));
  await choose.click();
  await download.getByText("Could not confirm the download setting change.", { exact: true }).waitFor();
  assert.equal((await calls("chooseDownloadFolder")).length, 2);
  await page.evaluate(() => window.settingsSearchFixture.chooseDownloadOutcome("choose"));
  await choose.click();
  await download.getByText("Fixture <downloads>", { exact: true }).waitFor();
  await ask.uncheck();
  assert.deepEqual(await calls("setAskDownloadPath"), [{ method: "setAskDownloadPath", params: { enabled: false } }]);
  assert.equal(await ask.isChecked(), false);
  await page.evaluate(() => window.settingsSearchFixture.markDownloadUnavailable());
  await download.getByText(/Folder unavailable/).waitFor();
  await download.scrollIntoViewIfNeeded();
  await snapshot("download-destination-settings.png");
  await clear.click();
  await download.getByText("No download folder selected.", { exact: true }).waitFor();
  assert.deepEqual(await calls("clearDownloadFolder"), [{ method: "clearDownloadFolder", params: {} }]);
  assert.deepEqual(await calls("saveAppPreferences"), []);

  const backup = dialog.getByRole("region", { name: "Database backup", exact: true });
  const create = backup.getByRole("button", { name: "Create database backup", exact: true });
  const restore = backup.getByRole("button", { name: "Restore database backup", exact: true });
  const proceed = backup.getByRole("button", { name: "Choose backup and destination", exact: true });
  const backupCalls = () => page.evaluate(() => window.settingsSearchFixture.backupCalls());
  const backupOutcome = outcome => page.evaluate(value => window.settingsSearchFixture.backupOutcome(value), outcome);
  await dialog.getByRole("searchbox").fill("database backup");
  await dialog.getByRole("button", { name: "Go to Database backup", exact: true }).click();
  assert.equal(await create.evaluate(node => node === document.activeElement), true);
  await create.evaluate(node => node.click());
  assert.deepEqual(await backupCalls(), []);
  await backupOutcome("cancel");
  await create.click();
  await backup.getByText("Backup operation cancelled.", { exact: true }).waitFor();
  await backupOutcome("fail");
  await create.click();
  await backup.getByText("Could not create the database backup.", { exact: true }).waitFor();
  await backupOutcome("unsynced");
  await create.click();
  await backup.getByText("Database backup created. Directory sync could not be confirmed.", { exact: true }).waitFor();
  assert.equal((await backupCalls()).length, 3);

  await restore.click();
  await backup.getByText(/where to create a new profile/).waitFor();
  const cancel = backup.getByRole("button", { name: "Cancel", exact: true });
  assert.equal(await cancel.evaluate(node => node === document.activeElement), true);
  await cancel.click();
  assert.equal(await proceed.count(), 0);
  assert.equal((await backupCalls()).length, 3);
  await restore.click();
  await proceed.evaluate(node => node.click());
  assert.equal((await backupCalls()).length, 3);
  await proceed.scrollIntoViewIfNeeded();
  await snapshot("database-backup-restore-review.png");
  await backupOutcome("success");
  await proceed.click();
  await backup.getByText("Database restored into contact-hub-restored-0123456789abcdef. Accounts are disabled in this profile.", { exact: true }).waitFor();
  assert.deepEqual(await backupCalls(), [{ method: "createDatabaseBackup", params: {} }, { method: "createDatabaseBackup", params: {} },
    { method: "createDatabaseBackup", params: {} }, { method: "restoreDatabaseBackup", params: {} }]);
  await backupOutcome("lost");
  await restore.click();
  await proceed.click();
  await backup.getByText("Could not confirm the backup operation. Check the selected location before trying again.", { exact: true }).waitFor();
  assert.equal((await backupCalls()).length, 5);

  await open("?desktopStorage&browserStorage");
  await download.getByText("No download folder selected.", { exact: true }).waitFor();
  assert.equal(await choose.count(), 0);
  assert.equal(await ask.isEnabled(), true);
  assert.equal(await backup.count(), 0);
  await dialog.getByRole("searchbox").fill("database backup");
  await dialog.getByText("No matching settings.", { exact: true }).waitFor();

  await open("?desktopStorage&ru", "Настройки приложения");
  await page.setViewportSize({ width: 375, height: 667 });
  await dialog.getByRole("region", { name: "Папка загрузок", exact: true }).getByRole("checkbox", {
    name: "Спрашивать, куда сохранять каждый файл", exact: true,
  }).waitFor();
  const createRu = dialog.getByRole("region", { name: "Резервная копия базы данных", exact: true }).getByRole("button", {
    name: "Создать резервную копию базы данных", exact: true,
  });
  await createRu.scrollIntoViewIfNeeded();
  assert.equal(await createRu.evaluate(node => {
    const box = node.getBoundingClientRect();
    const settings = node.closest("dialog");
    return box.x >= 0 && box.right <= innerWidth && settings.scrollWidth <= settings.clientWidth + 1;
  }), true);
  await snapshot("desktop-storage-settings-ru-mobile.png");
  assert.deepEqual(errors, []);
  console.log("Storage settings passed Chromium checks.");
} finally {
  await browser?.close();
  await server.close();
}
