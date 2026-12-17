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
  assert.equal(await backup.getByRole("checkbox", { name: "Include indexed media cache", exact: true }).count(), 0);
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

  await open("?desktopStorage&indexedArchive");
  const includeCache = backup.getByRole("checkbox", { name: "Include indexed media cache", exact: true });
  const createArchive = backup.getByRole("button", { name: "Create backup archive", exact: true });
  const restoreArchive = backup.getByRole("button", { name: "Choose backup archive and destination", exact: true });
  await dialog.getByRole("searchbox").fill("indexed media cache");
  await dialog.getByRole("button", { name: "Go to Include indexed media cache", exact: true }).click();
  assert.equal(await includeCache.evaluate(node => node === document.activeElement), true);
  assert.equal(await includeCache.isChecked(), false);
  assert.equal(await createArchive.count(), 0);
  await includeCache.check();
  assert.deepEqual(await backupCalls(), [], "including cache only changes the mode of the next explicit create action");
  await backupOutcome("cancel");
  await createArchive.click();
  await backup.getByText("Backup operation cancelled.", { exact: true }).waitFor();
  await backupOutcome("success");
  await createArchive.click();
  await backup.getByText("Backup archive created.", { exact: true }).waitFor();
  await includeCache.uncheck();
  await create.click();
  await backup.getByText("Database backup created.", { exact: true }).waitFor();

  await restore.click();
  await restoreArchive.waitFor();
  await proceed.waitFor();
  await restoreArchive.evaluate(node => node.click());
  assert.equal((await backupCalls()).length, 3, "the restore review and untrusted clicks do not open a picker");
  await restoreArchive.scrollIntoViewIfNeeded();
  await snapshot("indexed-cache-archive-review.png");
  await restoreArchive.click();
  await backup.getByText("Backup archive restored into contact-hub-restored-0123456789abcdef. Accounts are disabled in this profile.", { exact: true }).waitFor();
  await backupOutcome("fail");
  await restore.click();
  await restoreArchive.click();
  await backup.getByText("Could not restore the backup archive.", { exact: true }).waitFor();
  assert.deepEqual(await backupCalls(), [{ method: "createIndexedCacheBackup", params: {} }, { method: "createIndexedCacheBackup", params: {} },
    { method: "createDatabaseBackup", params: {} }, { method: "restoreIndexedCacheBackup", params: {} }, { method: "restoreIndexedCacheBackup", params: {} }]);

  await open("?desktopStorage&indexedArchive&profileArchive&appLock=unconfigured");
  const sessions = backup.getByRole("checkbox", { name: "Include account sessions", exact: true });
  const credentials = backup.getByRole("checkbox", { name: "Include saved sign-in credentials", exact: true });
  const createProfile = backup.getByRole("button", { name: "Create profile archive", exact: true });
  const ordinaryProfile = backup.getByRole("button", { name: "Choose profile archive and destination", exact: true });
  const includeAppLock = backup.getByRole("checkbox", { name: "Include App Lock passcode verifier", exact: true });
  const reviewSignIn = backup.getByRole("button", { name: "Restore archive with sign-in data or App Lock…", exact: true });
  const confirmSignIn = backup.getByRole("button", { name: "Confirm and choose archive and destination", exact: true });
  assert.equal(await includeCache.isChecked(), false);
  assert.equal(await sessions.isChecked(), false);
  assert.equal(await credentials.isChecked(), false);
  assert.equal(await includeAppLock.count(), 0);
  await create.waitFor();
  await dialog.getByRole("searchbox").fill("saved sign-in credentials");
  await dialog.getByRole("button", { name: "Go to Include saved sign-in credentials", exact: true }).click();
  assert.equal(await credentials.evaluate(node => node === document.activeElement), true);
  await includeCache.check();
  await sessions.check();
  await backup.getByText(/This archive is unencrypted/).waitFor();
  await createProfile.evaluate(node => node.click());
  assert.deepEqual(await backupCalls(), []);
  await backupOutcome("cancel");
  await createProfile.click();
  await backup.getByText("Backup operation cancelled.", { exact: true }).waitFor();
  await includeCache.uncheck();
  await sessions.uncheck();
  await credentials.check();
  await backupOutcome("success");
  await createProfile.click();
  await backup.getByText("Backup archive created.", { exact: true }).waitFor();

  await restore.click();
  await backup.getByRole("button", { name: "Choose cache archive and destination", exact: true }).waitFor();
  await backupOutcome("fail");
  await ordinaryProfile.click();
  await backup.getByText("Could not restore the backup archive.", { exact: true }).waitFor();
  await restore.click();
  await reviewSignIn.evaluate(node => node.click());
  assert.equal(await confirmSignIn.count(), 0);
  await reviewSignIn.click();
  await backup.getByText(/If it contains a verifier, the restored profile starts locked and uses the same passcode/).waitFor();
  await backup.getByText(/It may contain reusable account sessions, saved credentials, or an App Lock passcode verifier/).waitFor();
  await backup.getByText(/Accounts in the restored profile start disabled/).waitFor();
  assert.equal(await backup.getByText(/This archive is unencrypted/).count(), 0);
  assert.equal(await cancel.evaluate(node => node === document.activeElement), true);
  await confirmSignIn.evaluate(node => node.click());
  assert.equal((await backupCalls()).length, 3);
  await cancel.click();
  assert.equal(await confirmSignIn.count(), 0);
  assert.equal((await backupCalls()).length, 3);

  await restore.click();
  await reviewSignIn.click();
  await confirmSignIn.scrollIntoViewIfNeeded();
  await snapshot("profile-archive-sign-in-review.png");
  await backupOutcome("success");
  await confirmSignIn.click();
  await backup.getByText("Backup archive restored into contact-hub-restored-0123456789abcdef. Accounts are disabled in this profile.", { exact: true }).waitFor();
  assert.deepEqual(await backupCalls(), [
    { method: "createProfileArchive", params: { includeCache: true, includeSessions: true, includeCredentials: false } },
    { method: "createProfileArchive", params: { includeCache: false, includeSessions: false, includeCredentials: true } },
    { method: "restoreProfileArchive", params: {} }, { method: "restoreProfileArchiveWithSignInData", params: { confirmed: true } },
  ]);

  await open("?desktopStorage&profileArchive&appLock=configured");
  assert.equal(await includeAppLock.isChecked(), false);
  await dialog.getByRole("searchbox").fill("App Lock passcode verifier");
  await dialog.getByRole("button", { name: "Go to Include App Lock passcode verifier", exact: true }).click();
  assert.equal(await includeAppLock.evaluate(node => node === document.activeElement), true);
  await includeAppLock.check();
  await backup.getByText(/Copies a passcode verifier into the unencrypted archive/).waitFor();
  await createProfile.scrollIntoViewIfNeeded();
  await snapshot("profile-archive-app-lock.png");
  assert.deepEqual(await backupCalls(), []);
  await createProfile.click();
  await backup.getByText("Backup archive created.", { exact: true }).waitFor();
  await includeAppLock.uncheck();
  await create.click();
  await backup.getByText("Database backup created.", { exact: true }).waitFor();
  assert.deepEqual(await backupCalls(), [
    { method: "createProfileArchive", params: { includeCache: false, includeSessions: false, includeCredentials: false, includeAppLock: true } },
    { method: "createDatabaseBackup", params: {} },
  ]);

  await open("?desktopStorage&browserStorage&indexedArchive&profileArchive&appLock=configured");
  await download.getByText("No download folder selected.", { exact: true }).waitFor();
  assert.equal(await choose.count(), 0);
  assert.equal(await ask.isEnabled(), true);
  assert.equal(await backup.count(), 0);
  await dialog.getByRole("searchbox").fill("database backup");
  await dialog.getByText("No matching settings.", { exact: true }).waitFor();

  await open("?desktopStorage&ru&indexedArchive&profileArchive&appLock=configured", "Настройки приложения");
  await page.setViewportSize({ width: 375, height: 667 });
  await dialog.getByRole("region", { name: "Папка загрузок", exact: true }).getByRole("checkbox", {
    name: "Спрашивать, куда сохранять каждый файл", exact: true,
  }).waitFor();
  const createRu = dialog.getByRole("region", { name: "Резервная копия базы данных", exact: true }).getByRole("button", {
    name: "Создать резервную копию базы данных", exact: true,
  });
  await dialog.getByRole("checkbox", { name: "Включить учтённые файлы медиакэша", exact: true }).waitFor();
  await dialog.getByRole("checkbox", { name: "Включить сеансы аккаунтов", exact: true }).waitFor();
  await dialog.getByRole("checkbox", { name: "Включить сохранённые данные для входа", exact: true }).waitFor();
  await dialog.getByRole("checkbox", { name: "Включить данные проверки пароля приложения", exact: true }).waitFor();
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
