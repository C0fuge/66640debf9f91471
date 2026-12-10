import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { createRequire } from "node:module";
import { join } from "node:path";
import { createServer } from "vite";

const { chromium } = createRequire(import.meta.url)("playwright-core");
const server = await createServer({ server: { host: "127.0.0.1", port: 53174, strictPort: false, open: false } });
let browser;
try {
  await server.listen();
  browser = await chromium.launch({ executablePath: process.env.CH_CHROMIUM, headless: true });
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  await page.route("**/src/main.tsx", route => route.fulfill({
    contentType: "text/javascript", body: 'import "/tests/browser/chatRowPreviewFixture.tsx";',
  }));
  await page.goto(server.resolvedUrls.local[0]);
  const pane = page.locator(".chat-pane");
  const button = name => page.getByRole("button", { name, exact: true });
  const row = id => pane.locator(`.chat-row[data-chat-id="${id}"]`);
  const preview = id => row(id).locator(".preview");
  const heading = id => row(id).locator(".row-title-line strong");
  const query = () => pane.getByRole("searchbox");
  const calls = () => page.evaluate(() => window.chatRowPreviewFixture.calls());
  const snapshot = async name => {
    if (!process.env.CH_SCREENSHOT_DIR) return;
    await mkdir(process.env.CH_SCREENSHOT_DIR, { recursive: true });
    await page.screenshot({ path: join(process.env.CH_SCREENSHOT_DIR, name) });
  };
  async function checkLayout(width) {
    await page.setViewportSize({ width, height: width === 375 ? 667 : 900 });
    for (const id of ["room", "outgoing", "media"]) {
      await row(id).scrollIntoViewIfNeeded();
      assert.equal(await row(id).evaluate(element => {
        const rect = element.getBoundingClientRect();
        const text = element.querySelector(".preview"), badge = element.querySelector(".unread");
        const preview = text.getBoundingClientRect(), unread = badge.getBoundingClientRect();
        const hit = document.elementFromPoint(rect.x + rect.width / 2, rect.y + rect.height / 2);
        return (hit === element || element.contains(hit)) && rect.left >= 0 && rect.right <= innerWidth
          && preview.width > 0 && preview.right <= unread.left && unread.right <= rect.right
          && getComputedStyle(text).textOverflow === "ellipsis"
          && (element.dataset.chatId !== "room" || text.scrollWidth > text.clientWidth);
      }), true, `preview and unread badge fit independently at ${width}px`);
    }
  }

  await heading("room").getByText("Alpha Studio", { exact: true }).waitFor();
  await preview("room").getByText("Draft:", { exact: true }).waitFor();
  assert.match(await preview("room").textContent(), /^Draft: Alpha draft<sample>/);
  assert.equal(await preview("room").getByText("Sender<sample>").count(), 0);
  await preview("outgoing").getByText("You: Cached message", { exact: true }).waitFor();
  assert.equal(await preview("media").textContent(), "Photo<sender>: photo");
  const draftLabel = row("room").locator(".chat-draft-label");
  assert.equal(await draftLabel.evaluate(element => {
    const probe = element.parentElement.appendChild(document.createElement("span"));
    probe.style.color = "var(--accent-text)";
    const matches = getComputedStyle(probe).color === getComputedStyle(element).color;
    probe.remove();
    return matches;
  }), true);
  await checkLayout(1280);
  await snapshot("chat-row-preview-en-desktop.png");

  // Draft text has precedence only in the preview and never joins search.
  await query().fill("draft<sample>");
  await pane.getByText("No matching chats", { exact: true }).waitFor();
  await query().fill("sender<sample>");
  await pane.getByText("No matching chats", { exact: true }).waitFor();
  await query().fill("Cached message");
  await heading("room").waitFor();
  await query().fill("");

  await button("Archive").click();
  assert.equal(await preview("archived").textContent(), "Draft: Archived<draft>");
  await button("Inbox").click();
  const categories = pane.getByRole("combobox", { name: "Relationship category", exact: true });
  await categories.selectOption("1");
  await preview("room").getByText("Draft:", { exact: true }).waitFor();
  assert.equal(await row("outgoing").count(), 0);
  await categories.selectOption("");
  await button("Folder Studio folder").click();
  await preview("room").getByText("Draft:", { exact: true }).waitFor();
  await query().fill("draft<sample>");
  await pane.getByText("No matching saved chats in this folder.", { exact: true }).waitFor();
  assert.equal((await calls()).filter(call => call.method === "listFolderChats").at(-1).params.query, "draft<sample>");
  await query().fill("");
  await preview("room").getByText("Draft:", { exact: true }).waitFor();

  const before = (await calls()).filter(call => ["listChats", "listChatFolders", "listFolderChats", "listRelationshipChats"].includes(call.method));
  await page.evaluate(() => {
    window.chatRowPreviewFixture.emit({ kind: "composerDraft", accountId: "Alpha", chatId: "room", topicId: "topic" });
    window.chatRowPreviewFixture.emit({ kind: "composerDraft", accountId: "Beta", chatId: "room", topicId: null });
  });
  assert.deepEqual((await calls()).filter(call => ["listChats", "listChatFolders", "listFolderChats", "listRelationshipChats"].includes(call.method)), before);
  await page.evaluate(() => window.chatRowPreviewFixture.setDraft("Alpha"));
  await preview("room").getByText("Sender<sample>", { exact: true }).waitFor();
  assert.equal(await preview("room").textContent(), "Sender<sample>: Cached message");
  const after = await calls();
  assert.equal(after.filter(call => call.method === "listChatFolders").length, before.filter(call => call.method === "listChatFolders").length);
  assert.equal(after.filter(call => call.method === "listFolderChats").length, before.filter(call => call.method === "listFolderChats").length + 1);
  assert.equal(after.filter(call => call.method === "listChats").length, before.filter(call => call.method === "listChats").length + 1);
  await page.evaluate(() => window.chatRowPreviewFixture.setDraft("Alpha", "Restored<draft> " + "Long message ".repeat(11).trimEnd()));
  await preview("room").getByText("Draft:", { exact: true }).waitFor();

  await button("Inbox").click();
  await page.evaluate(() => {
    window.chatRowPreviewFixture.holdList();
    window.chatRowPreviewFixture.emit({ kind: "account", accountId: "Alpha" });
  });
  await page.waitForFunction(() => window.chatRowPreviewFixture.listHeld());
  await page.evaluate(() => {
    window.chatRowPreviewFixture.holdList("fail");
    window.chatRowPreviewFixture.setDraft("Alpha");
  });
  await preview("room").getByText("Sender<sample>", { exact: true }).waitFor();
  assert.equal(await preview("room").textContent(), "Sender<sample>: Cached message");
  assert.doesNotMatch(await row("room").innerHTML(), /Restored|Draft:/);
  await button("Archive").click();
  assert.equal(await preview("archived").textContent(), "Draft: Archived<draft>", "an unrelated chat keeps its valid draft");
  await button("Inbox").click();
  await page.evaluate(() => window.chatRowPreviewFixture.releaseList());
  await page.waitForFunction(() => window.chatRowPreviewFixture.listHeld());
  assert.equal(await preview("room").textContent(), "Sender<sample>: Cached message", "the old held snapshot cannot restore the cleared draft");
  await page.evaluate(() => window.chatRowPreviewFixture.releaseList());
  await pane.getByText("Chat updates are offline.", { exact: true }).waitFor();
  assert.equal(await preview("room").textContent(), "Sender<sample>: Cached message", "a failed replacement keeps the ordinary preview and cleared draft");
  await button("Retry").click();
  await pane.getByText("Chat updates are offline.", { exact: true }).waitFor({ state: "hidden" });
  assert.equal(await preview("room").textContent(), "Sender<sample>: Cached message");
  await page.evaluate(() => window.chatRowPreviewFixture.setDraft("Alpha", "Restored<draft> " + "Long message ".repeat(11).trimEnd()));
  await preview("room").getByText("Draft:", { exact: true }).waitFor();

  await page.evaluate(() => {
    window.chatRowPreviewFixture.holdList();
    window.chatRowPreviewFixture.emit({ kind: "historyClear", accountId: "Alpha", chatId: "room" });
  });
  await page.waitForFunction(() => window.chatRowPreviewFixture.listHeld());
  await preview("room").getByText("Loading history…", { exact: true }).waitFor();
  assert.doesNotMatch(await row("room").innerHTML(), /Restored|Sender/);
  await button("Beta, Fixture, stopped").click();
  await heading("room").getByText("Beta Studio", { exact: true }).waitFor();
  await page.evaluate(() => window.chatRowPreviewFixture.releaseList());
  assert.match(await preview("room").textContent(), /^Draft: Beta draft<sample>/);
  assert.doesNotMatch(await pane.innerHTML(), /Restored/);
  await button("Alpha, Fixture, stopped").click();
  await heading("room").getByText("Alpha Studio", { exact: true }).waitFor();

  await page.evaluate(() => window.chatRowPreviewFixture.setPreferences({ locale: "ru" }));
  await preview("room").getByText("Черновик:", { exact: true }).waitFor();
  await preview("outgoing").getByText("Вы: Cached message", { exact: true }).waitFor();
  await checkLayout(375);
  await snapshot("chat-row-preview-ru-375.png");

  await page.evaluate(() => window.chatRowPreviewFixture.setPreferences({ streamerMode: true }));
  await preview("room").getByText("Сообщение скрыто", { exact: true }).waitFor();
  await preview("outgoing").getByText("Сообщение скрыто", { exact: true }).waitFor();
  assert.equal(await preview("media").textContent(), "photo", "existing media hint remains available");
  assert.doesNotMatch(await pane.innerHTML(), /Restored|Sender|sender|Long message|Черновик:|Вы:/);
  await query().fill("Restored<draft>");
  await pane.getByText("Чаты не найдены", { exact: true }).waitFor();
  await query().fill("");
  await button("Папка «Studio folder»").click();
  await preview("room").getByText("Сообщение скрыто", { exact: true }).waitFor();
  assert.doesNotMatch(await pane.innerHTML(), /Restored|Sender|sender|Long message|Черновик:|Вы:/);
  assert.deepEqual(errors, []);
  console.log("Chat row previews passed Chromium checks.");
} finally {
  await browser?.close();
  await server.close();
}
