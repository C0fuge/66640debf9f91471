// Run from app/ui with playwright-core available, alongside the other browser fixtures.
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { createServer } from "vite";

const { chromium } = createRequire(import.meta.url)("playwright-core");
const server = await createServer({ server: { host: "127.0.0.1", port: 53185, open: false, hmr: false } });
let browser;
try {
  await server.listen();
  browser = await chromium.launch({ executablePath: process.env.CH_CHROMIUM, headless: true });
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  page.setDefaultTimeout(9000);
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  await page.route("**/src/main.tsx", route => route.fulfill({ contentType: "text/javascript", body: 'import "/tests/browser/localFoldersFixture.tsx";' }));
  await page.goto(server.resolvedUrls.local[0]);
  const button = name => page.getByRole("button", { name, exact: true });
  const calls = () => page.evaluate(() => window.localFolderFixture.calls());
  const chat = title => page.locator(".chat-row").filter({ hasText: title });
  const manage = button("Manage local folders");
  const editor = page.getByRole("dialog", { name: "Manage local folders" });
  const titles = editor.getByRole("textbox", { name: "Folder title" });
  const openFolder = () => button("Local folder Shared").click();
  await openFolder();
  await chat("telegram chat").waitFor();
  await button("Load more chats").click();
  await chat("max chat").waitFor();
  assert.equal(await page.locator(".chat-row[data-chat-id=same-id]").count(), 2);
  await button("Chat preferences for max chat").click();
  const chatMenu = page.getByRole("dialog", { name: "Chat preferences for max chat" });
  await chatMenu.getByRole("checkbox", { name: "Keep" }).check();
  await page.waitForFunction(() => window.localFolderFixture.calls().some(call => call.method === "setLocalFolderMembership"));
  const [toggle] = (await calls()).filter(call => call.method === "setLocalFolderMembership");
  assert.deepEqual(toggle.params.thread, { accountId: "max", chatId: "same-id", topicId: null });
  await chatMenu.getByRole("button", { name: "Close", exact: true }).click();
  await chat("max chat").focus();
  await page.keyboard.press("Enter");
  await page.getByText("Original max history", { exact: true }).waitFor();
  await page.waitForFunction(() => document.activeElement?.textContent?.includes("max chat"));
  assert.equal(await button("Local folder Shared").getAttribute("aria-pressed"), "true");
  assert.equal(await chat("max chat").getAttribute("aria-current"), "true");
  assert.equal(await chat("telegram chat").getAttribute("aria-current"), null);
  assert.equal((await calls()).filter(call => call.method === "markConversationRead").length, 0);

  await manage.click();
  await titles.first().fill("Discard this");
  await editor.getByRole("button", { name: "Add folder", exact: true }).click();
  await editor.getByRole("button", { name: "Cancel", exact: true }).click();
  await page.waitForFunction(() => document.activeElement?.textContent === "Manage local folders");
  assert.equal((await calls()).filter(call => call.method === "saveLocalFolders").length, 0);
  await manage.click();
  await titles.first().fill("Renamed <local>");
  await editor.getByRole("button", { name: "Move down", exact: true }).first().click();
  await editor.getByRole("button", { name: "Remove", exact: true }).last().click();
  await editor.getByRole("button", { name: "Add folder", exact: true }).click();
  await titles.last().fill("New local");
  if (process.env.CH_LOCAL_FOLDERS_SCREENSHOT) await page.screenshot({ path: process.env.CH_LOCAL_FOLDERS_SCREENSHOT });
  await editor.getByRole("button", { name: "Save folders", exact: true }).click();
  await editor.waitFor({ state: "hidden" });
  await button("Local folder Renamed <local>").waitFor();
  await button("Local folder New local").waitFor();
  assert.deepEqual((await calls()).filter(call => call.method === "saveLocalFolders").map(call => call.params.folders), [[
    { id: "keep", title: "Keep" }, { id: "shared", title: "Renamed <local>" }, { id: null, title: "New local" },
  ]]);

  await page.evaluate(() => window.localFolderFixture.streamer(true));
  await page.getByRole("list", { name: "Saved chats in this folder" }).getByText("Message hidden", { exact: true }).first().waitFor();
  assert.equal(await page.getByText("private preview from telegram", { exact: true }).count(), 0);
  await page.getByRole("searchbox", { name: "Search chats" }).fill("private preview");
  await chat("telegram chat").waitFor({ state: "hidden" });
  assert.deepEqual(errors, []);
  console.log("local folders browser: staged edits, exact cross-account members, focus, streamer preview passed");
} finally {
  await browser?.close();
  await server.close();
}
