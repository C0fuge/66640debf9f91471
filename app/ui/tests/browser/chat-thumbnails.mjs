import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { createRequire } from "node:module";
import { join } from "node:path";
import { createServer } from "vite";

const { chromium } = createRequire(import.meta.url)("playwright-core");
const server = await createServer({ server: { host: "127.0.0.1", port: 53736, strictPort: false, open: false } });
let browser;
try {
  await server.listen();
  browser = await chromium.launch({ executablePath: process.env.CH_CHROMIUM, headless: true });
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  page.setDefaultTimeout(7500);
  const errors = [], external = [];
  page.on("pageerror", error => errors.push(error.message));
  await page.route("https://invalid.example/**", route => { external.push(route.request().url()); return route.abort(); });
  await page.route("**/src/main.tsx", route => route.fulfill({
    contentType: "text/javascript", body: 'import "/tests/browser/chatThumbnailsFixture.tsx";',
  }));
  const base = server.resolvedUrls.local[0];
  const goto = flags => page.goto(new URL(flags, base).href);
  const row = id => page.locator(`.chat-row[data-chat-id="${id}"]`);
  const button = name => page.getByRole("button", { name, exact: true });
  const image = id => row(id).locator('.chat-mini-preview[data-ready="true"] img');
  const expectImage = async id => { await image(id).waitFor(); return image(id); };
  const call = (method, param) => page.evaluate(([method, param]) => window.thumbnails[method](param), [method, param]);
  const requests = () => call("requests");
  const opens = async () => (await requests()).filter(request => request.method === "openChatThumbnail");
  const waitClose = id => page.waitForFunction(id => window.thumbnails.requests().some(request =>
    request.method === "closeCachedMedia" && request.params.sessionId === id), id);
  const sessionId = number => number.toString(16).padStart(32, "0");
  const held = kind => page.waitForFunction(kind => window.thumbnails?.pending(kind) === true, kind);
  const photo = (accountId = "owner", revision = "a".repeat(64)) => ({ method: "openChatThumbnail", params: {
    thread: { accountId, chatId: "photo", topicId: null },
    thumbnail: { messageId: "101", rowKey: "1", revision, kind: "photo" },
  } });

  async function capture(locale) {
    if (process.env.CH_SCREENSHOT_DIR) await mkdir(process.env.CH_SCREENSHOT_DIR, { recursive: true });
    for (const width of [1280, 375]) {
      await page.setViewportSize({ width, height: width === 375 ? 667 : 900 });
      for (const [id, round] of [["photo", false], ["round", true]]) {
        const thumb = await expectImage(id);
        const geometry = await thumb.evaluate(element => {
          const box = element.getBoundingClientRect();
          const holder = element.parentElement;
          const row = element.closest(".chat-row");
          const bounds = row.getBoundingClientRect();
          const caption = row.querySelector(".preview").getBoundingClientRect();
          const hit = document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2);
          return {
            width: box.width, height: box.height, decoded: element.complete && element.naturalWidth === 8 && element.naturalHeight === 6,
            beforeCaption: box.right < caption.left && caption.width > 0,
            inside: bounds.left <= box.left && box.right <= innerWidth && box.bottom <= innerHeight && row.contains(hit),
            radius: getComputedStyle(holder).borderRadius, overlay: !!holder.querySelector(".chat-mini-play"),
          };
        });
        assert.deepEqual(geometry, { width: 18, height: 18, decoded: true, beforeCaption: true,
          inside: true, radius: round ? "50%" : "2px", overlay: round }, locale + " " + id + " " + width);
      }
      if (process.env.CH_SCREENSHOT_DIR) await page.screenshot({ path: join(process.env.CH_SCREENSHOT_DIR, `chat-thumbnails-${locale}-${width}.png`) });
    }
    await page.setViewportSize({ width: 1280, height: 900 });
  }

  await goto("");
  await capture("en");
  await waitClose(sessionId(2));
  assert.deepEqual((await opens()).find(request => request.params.thread.chatId === "photo"), photo());
  assert.equal(await row("draft").locator(".chat-mini-preview").count(), 0, "draft text retains the ordinary preview");
  await row("draft").getByText("Draft: Unsent fixture", { exact: true }).waitFor();
  await row("service").getByText("Sample Actor joined the group", { exact: true }).waitFor();
  assert.equal(await row("service").locator(".chat-mini-preview").count(), 0);
  await row("miss").getByText("Saved caption miss", { exact: true }).waitFor();
  assert.equal(await row("miss").locator("img").count(), 0);
  await row("overscan").waitFor({ state: "attached" });
  assert.equal((await opens()).some(request => request.params.thread.chatId === "overscan" || request.params.thread.chatId === "bottom"),
    false, "invisible overscan cannot read local bytes");
  await call("typing", true);
  await row("photo").getByText("Typing…", { exact: true }).waitFor();
  assert.equal(await row("photo").locator(".chat-mini-preview").count(), 0, "currently observed activity takes precedence");
  await call("typing", false);
  await page.locator(".chat-scroll").evaluate(scroll => { scroll.scrollTop = scroll.scrollHeight; });
  await expectImage("bottom");
  await button("Archive").click();
  await expectImage("archive");
  await button("Folder Camera").click();
  await expectImage("round");
  await button("Inbox").click();
  await page.getByRole("combobox", { name: "Relationship category" }).selectOption("1");
  await expectImage("photo");
  assert.equal(await row("round").count(), 0);
  await row("photo").focus();
  await page.keyboard.press("Enter");
  await page.locator(".thread-pane .thread-heading").getByText("Fixture photo", { exact: true }).waitFor();

  await goto("?ru");
  await capture("ru");

  const historyThumbnail = page.locator('.thread-bubble .history-media-preview');
  await goto("?single&history");
  await expectImage("photo");
  await waitClose(sessionId(1));
  await row("photo").click();
  const renderedPhoto = historyThumbnail.locator('img');
  await renderedPhoto.waitFor();
  await waitClose(sessionId(2));
  assert.deepEqual(await opens(), [photo(), photo()], "the exact latest row reuses only its bounded local preview");
  await page.setViewportSize({width:375,height:667});
  assert.equal(await renderedPhoto.evaluate(element => {
    const box = element.getBoundingClientRect();
    return element.naturalWidth === 8 && element.naturalHeight === 6 && box.width >= 100 && box.left >= 0 && box.right <= innerWidth;
  }), true, "inline photo is decoded and contained on a narrow screen");
  if (process.env.CH_SCREENSHOT_DIR) await page.screenshot({path:join(process.env.CH_SCREENSHOT_DIR,"thread-latest-photo-375.png")});
  const openPhoto = button("Open saved media");
  assert.equal(await openPhoto.count(), 1, "the ready thumbnail replaces the text action");
  await openPhoto.press("Enter");
  const viewer = page.locator(".cached-media-viewer");
  await viewer.locator(".cached-image-canvas img").waitFor();
  await viewer.locator(".cached-media-close").click();
  await viewer.waitFor({ state: "hidden" });
  await waitClose(sessionId(3));
  await call("streamer");
  await historyThumbnail.waitFor({state:"detached"});
  assert.equal((await opens()).length, 2);
  await page.setViewportSize({width:1280,height:900});

  for (const flagged of ["spoiler", "mismatch"]) {
    await goto("?single&history&" + flagged);
    await expectImage("photo");
    await waitClose(sessionId(1));
    await row("photo").click();
    await page.getByText("Saved photo caption", {exact:true}).waitFor();
    assert.equal(await historyThumbnail.count(), 0, flagged + " cannot render an inline preview");
    assert.deepEqual(await opens(), [photo()]);
  }

  await goto("?holdClose");
  await held("close");
  assert.equal((await opens()).length, 1, "a second actual open waits for the first image session's close");
  await call("release", "close");
  await expectImage("photo");
  await expectImage("round");
  const paced = await call("lane");
  const secondOpen = paced.findIndex((event, index) => index > 0 && event.startsWith("open:"));
  assert.equal(secondOpen, 2, "first session settles before a second row starts");
  assert.equal(paced[1], "closed:" + sessionId(1));

  async function scrollPastRetainedPhoto() {
    await row("photo").evaluate(element => new Promise(resolve => {
      const viewport = element.closest(".chat-scroll");
      element.dataset.thumbnailOrigin = "retained";
      const observer = new IntersectionObserver(([entry]) => {
        if (entry.isIntersecting) return;
        observer.disconnect();
        resolve();
      }, { root: viewport });
      observer.observe(element);
      viewport.scrollTop = 180;
    }));
    assert.equal(await row("photo").getAttribute("data-thumbnail-origin"), "retained", "overscan retains the exact row");
  }

  async function returnToRetainedPhoto() {
    await page.locator(".chat-scroll").evaluate(scroll => { scroll.scrollTop = 0; });
    assert.equal(await row("photo").getAttribute("data-thumbnail-origin"), "retained");
  }

  await goto("?reentry&holdOpen");
  await held("open");
  await scrollPastRetainedPhoto();
  await call("release", "open");
  await waitClose(sessionId(1));
  assert.deepEqual(await opens(), [photo()]);
  assert.deepEqual(await call("sources"), [], "an offscreen original response cannot open media bytes");
  assert.equal(await row("photo").locator("img").count(), 0);
  await returnToRetainedPhoto();
  await expectImage("photo");
  await waitClose(sessionId(2));
  assert.deepEqual(await requests(), [
    photo(), { method: "closeCachedMedia", params: { sessionId: sessionId(1) } },
    photo(), { method: "closeCachedMedia", params: { sessionId: sessionId(2) } },
  ]);

  await goto("?reentry&holdSource");
  await held("source");
  await scrollPastRetainedPhoto();
  await returnToRetainedPhoto();
  assert.deepEqual(await opens(), [photo()], "visible re-entry waits for the original source");
  assert.equal(await row("photo").locator("img").count(), 0);
  await call("release", "source");
  await expectImage("photo");
  await waitClose(sessionId(2));
  assert.deepEqual(await requests(), [
    photo(), { method: "closeCachedMedia", params: { sessionId: sessionId(1) } },
    photo(), { method: "closeCachedMedia", params: { sessionId: sessionId(2) } },
  ]);
  assert.equal(await image("photo").getAttribute("src"), (await call("sources"))[1].url);

  await goto("?single&holdOpen");
  await held("open");
  await call("gate", "snapshot");
  await call("rotate", "b".repeat(64));
  await call("observe", { kind: "account", accountId: "owner" });
  await held("snapshot");
  await call("release", "open");
  await waitClose(sessionId(1));
  assert.deepEqual(await opens(), [photo()]);
  assert.deepEqual(await call("sources"), [], "obsolete descriptor is closed before requesting a resource");
  assert.equal(await row("photo").locator("img").count(), 0);
  await call("release", "snapshot");
  await expectImage("photo");
  assert.deepEqual(await opens(), [photo(), photo("owner", "b".repeat(64))]);

  await goto("?single&holdOpen");
  await held("open");
  await call("rotate", null);
  await call("observe", { kind: "historyClear", accountId: "owner", chatId: "photo" });
  await row("photo").getByText("Saved caption photo", { exact: true }).waitFor();
  await call("release", "open");
  await waitClose(sessionId(1));
  assert.deepEqual(await call("sources"), []);
  assert.equal(await row("photo").locator(".chat-mini-preview").count(), 0);

  await goto("?single&holdOpen");
  await held("open");
  await page.getByRole("button", { name: /Beta, Telegram/ }).click();
  await row("photo").waitFor();
  assert.deepEqual(await opens(), [photo()], "old account's held open still owns the paced lane");
  await call("release", "open");
  await expectImage("photo");
  assert.deepEqual(await opens(), [photo(), photo("other", "c".repeat(64))]);
  assert.deepEqual((await call("sources")).map(source => source.id), [sessionId(2)]);

  await goto("?single&holdSource");
  await held("source");
  await call("streamer");
  await row("photo").getByText("Message hidden", { exact: true }).waitFor();
  await waitClose(sessionId(1));
  await call("release", "source");
  await page.waitForFunction(() => window.thumbnails.sources().every(source => !!source.url));
  assert.equal(await row("photo").locator(".chat-mini-preview").count(), 0);
  assert.deepEqual(await opens(), [photo()]);
  assert.equal(await page.evaluate(async () => {
    const [source] = window.thumbnails.sources();
    try { await fetch(source.url); return false; } catch { return true; }
  }), true, "late local blob is disposed after masking");

  await goto("?streamer");
  await row("photo").getByText("Message hidden", { exact: true }).waitFor();
  assert.equal(await page.locator(".chat-mini-preview").count(), 0);
  assert.deepEqual(await opens(), []);
  assert.deepEqual(await call("sources"), []);

  await goto("?single&holdOpen");
  await held("open");
  await call("lock");
  await page.locator(".app-lock-screen").waitFor();
  await call("release", "open");
  await waitClose(sessionId(1));
  assert.equal(await page.locator(".chat-mini-preview").count(), 0);
  assert.deepEqual(await call("sources"), []);

  for (const [flag, count] of [["forgedDescriptor", 0], ["forgedResource", 1], ["badImage", 1]]) {
    await goto("?single&" + flag);
    await waitClose(sessionId(1));
    await row("photo").getByText("Saved caption photo", { exact: true }).waitFor();
    assert.equal(await row("photo").locator("img").count(), 0);
    assert.deepEqual(await opens(), [photo()]);
    assert.equal((await call("sources")).length, count);
  }

  assert.deepEqual(external, [], "untrusted URLs never become image requests");
  assert.deepEqual(errors, []);
  console.log("Scoped cached chat thumbnails passed in Chromium (EN/RU, desktop and 375px)");
} finally {
  await browser?.close();
  await server.close();
}
