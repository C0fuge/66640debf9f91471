import { chooseMessageAction } from "./messageMenu.mjs";
import assert from "node:assert/strict";
import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createServer } from "vite";

const { chromium } = createRequire(import.meta.url)("playwright-core");
const server = await createServer({ server: { host: "127.0.0.1", port: 53224, strictPort: false, open: false } });
const disposable = await mkdtemp(join(tmpdir(), "ch-synthetic-file-import-"));
let browser;
try {
  const size = 2 * 48 * 1024 + 17;
  const bytes = Buffer.alloc(size, 73);
  const local = join(disposable, "drop-fixture.txt");
  await writeFile(local, bytes, { mode: 0o600 });
  const image = join(disposable, "drop-fixture.png");
  const secondImage = join(disposable, "second-fixture.png");
  const fixtureImage = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVQIHWP4z8DwHwAFgAI/ScLttAAAAABJRU5ErkJggg==", "base64");
  await writeFile(image, fixtureImage, { mode: 0o600 });
  await writeFile(secondImage, fixtureImage, { mode: 0o600 });

  await server.listen();
  browser = await chromium.launch({ executablePath: process.env.CH_CHROMIUM, headless: true });
  const context = await browser.newContext({ viewport: { width:1280, height:900 }, permissions: ["clipboard-read", "clipboard-write"] });
  const page = await context.newPage();
  const cdp = await context.newCDPSession(page);
  page.setDefaultTimeout(10000);
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  await page.route("**/src/main.tsx", route => route.fulfill({
    contentType:"text/javascript", body:'import "/tests/browser/fileFixture.tsx";',
  }));
  const base = server.resolvedUrls.local[0];
  const composer = page.locator(".thread-composer");
  const field = composer.locator(".composer-form textarea");
  const panel = composer.locator(".composer-file-panel");
  const status = (text) => panel.getByText(text, { exact: true });
  const calls = method => page.evaluate(name => window.fileFixture.requests()
    .filter(request => request.method === name).map(request => request.params), method);
  const held = () => page.waitForFunction(() => window.fileFixture.importHeld());
  const release = () => page.evaluate(() => window.fileFixture.releaseImport());
  const hold = step => page.evaluate(step => window.fileFixture.holdImport(step), step);
  const scope = { accountId:"Alpha", chatId:"chat", topicId:"42" };

  async function open(account = "Alpha") {
    await page.getByRole("button", { name: new RegExp(`^${account}, Fixture,`) }).click();
    await page.locator(".chat-row").filter({ hasText:`${account} files` }).click();
    await page.getByRole("heading", { name:`${account} files`, exact:true }).waitFor();
    await page.waitForFunction(() => {
      const field = document.querySelector(".composer-form textarea");
      const choose = document.querySelector(".composer-file-toolbar button");
      return field && !field.readOnly && choose && !choose.disabled;
    });
  }
  async function pasteImage({ includeText = false } = {}) {
    await page.evaluate(async includeText => {
      const canvas = document.createElement("canvas");
      canvas.width = canvas.height = 4;
      const paint = canvas.getContext("2d");
      paint.fillStyle = "#24693c";
      paint.fillRect(0, 0, 4, 4);
      const png = await new Promise(resolve => canvas.toBlob(resolve, "image/png"));
      await navigator.clipboard.write([new ClipboardItem(includeText ? {
        "image/png": png, "text/plain": new Blob(["Ignore synthetic accompanying text"], { type: "text/plain" }),
      } : { "image/png": png })]);
    }, includeText);
    await field.focus();
    await page.keyboard.press("Control+v");
  }
  async function dropTo(surface, ...files) {
    await surface.scrollIntoViewIfNeeded();
    const box = await surface.boundingBox();
    assert.ok(box);
    const data = { items: [], files, dragOperationsMask: 1 };
    const position = { x: box.x + box.width / 2, y: box.y + box.height / 2, data };
    for (const type of ["dragEnter", "dragOver", "drop"]) await cdp.send("Input.dispatchDragEvent", { type, ...position });
  }
  const drop = (...files) => dropTo(field, ...files);
  async function snapshot(locale) {
    if (!process.env.CH_SCREENSHOT_DIR) return;
    await mkdir(process.env.CH_SCREENSHOT_DIR, { recursive: true });
    const control = panel.getByRole("button", { name: locale === "ru" ? "Отменить добавление файла" : "Cancel file import", exact: true });
    await control.scrollIntoViewIfNeeded();
    assert.equal(await control.evaluate(element => {
      const box = element.getBoundingClientRect();
      const hit = document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2);
      return box.left >= 0 && box.right <= innerWidth && box.top >= 0 && box.bottom <= innerHeight
        && (hit === element || element.contains(hit));
    }), true);
    await page.screenshot({path:join(process.env.CH_SCREENSHOT_DIR,`file-import-${locale}.png`)});
  }

  await page.goto(new URL("?import&silentAlbum", base).href);
  await open();
  await chooseMessageAction(page, "Reply");
  await field.fill("Hello ");
  await page.evaluate(() => navigator.clipboard.writeText("world"));
  await field.focus();
  await page.keyboard.press("Control+v");
  await page.waitForFunction(() => document.querySelector(".composer-form textarea")?.value === "Hello world");
  await field.evaluate(input => input.setSelectionRange(6, 11));
  await field.press("Control+b");
  assert.deepEqual(await calls("beginFileImport"), []);
  await field.evaluate(input => {
    const data = new DataTransfer();
    data.items.add(new File(["forged"], "synthetic.txt", { type: "text/plain" }));
    input.dispatchEvent(new ClipboardEvent("paste", { bubbles:true, cancelable:true, clipboardData:data }));
    input.dispatchEvent(new DragEvent("drop", { bubbles:true, cancelable:true, dataTransfer:data }));
  });
  assert.deepEqual(await calls("beginFileImport"), []);
  await hold("append");
  await pasteImage({ includeText:true });
  await held();
  await status("Preparing pasted file 1 of 1…").waitFor();
  assert.equal(await field.inputValue(), "Hello world");
  assert.deepEqual(await calls("enqueueFile"), []);
  assert.deepEqual(await calls("startFileSelection"), []);
  await snapshot("en");
  await release();
  await status("Files prepared. Review them before sending.").waitFor();
  await status("Ready to send").waitFor();
  const [pasted] = await calls("beginFileImport");
  assert.deepEqual(pasted, { thread:scope, sessionId:"1".repeat(32), requestKey:pasted.requestKey, name:"image.png", size:pasted.size });
  const png = Buffer.from((await calls("appendFileImport"))[0].chunk, "base64");
  assert.deepEqual(Array.from(png.subarray(0,8)), [137,80,78,71,13,10,26,10]);

  await dropTo(page.locator(".thread-scroll"), image);
  await panel.getByText("drop-fixture.png", {exact:true}).waitFor();
  const stages = panel.getByLabel("Add to album", {exact:true});
  assert.equal(await stages.count(), 2);
  await stages.nth(1).check();
  await stages.nth(0).check();
  assert.deepEqual(await calls("sendStagedAlbum"), []);
  assert.equal(await panel.getByRole("button", { name: "Schedule album", exact: true }).count(), 0);
  await panel.getByRole("checkbox", { name: "Send without sound", exact: true }).check();
  await panel.getByRole("checkbox", { name: "Use selected reply", exact: true }).check();
  await panel.getByRole("button", {name:"Send album", exact:true}).click();
  await panel.getByText("Album sent", {exact:true}).first().waitFor();
  assert.deepEqual((await calls("sendStagedAlbum")).map(call => call.stageIds), [(await calls("finishFileImport")).map(call => call.importId)]);
  assert.equal((await calls("sendStagedAlbum"))[0].silent, true);
  const albumReply = (await calls("sendStagedAlbum"))[0].replyTo;
  assert.equal(albumReply.messageId, "reply-target");
  assert.equal(albumReply.rowKey, "1");
  assert.equal(albumReply.ownerContext.accountId, scope.accountId);

  await field.focus();
  await field.press("Enter");
  await page.waitForFunction(() => window.fileFixture.requests().some(request => request.method === "enqueueText"));
  assert.deepEqual((await calls("enqueueText"))[0], { thread:scope, text:"Hello world", entities:[{type:"bold",offset:6,length:5}],
    replyTo:{ messageId:"reply-target", rowKey:"1", ownerContext:{accountId:"Alpha",sessionId:"a".repeat(32),contextToken:"b".repeat(32)} } });

  await drop(local);
  await panel.getByText("drop-fixture.txt", {exact:true}).waitFor();
  const chunks = (await calls("appendFileImport")).slice(-3);
  assert.deepEqual(chunks.map(chunk => chunk.offset), ["0", "49152", "98304"]);
  assert.deepEqual(Buffer.concat(chunks.map(chunk => Buffer.from(chunk.chunk, "base64"))), bytes);
  assert.deepEqual(await calls("enqueueFile"), []);

  await hold("append");
  await drop(local, image);
  await held();
  const beginBefore = (await calls("beginFileImport")).length;
  const appendBefore = (await calls("appendFileImport")).length;
  const heldImport = (await calls("appendFileImport")).at(-1);
  await open("Beta");
  await page.waitForFunction(() => window.fileFixture.requests().some(request => request.method === "cancelFileImport"));
  const [cancel] = await calls("cancelFileImport");
  assert.deepEqual(cancel, { thread:scope, sessionId:heldImport.sessionId, importId:heldImport.importId });
  assert.equal(await page.evaluate(() => window.fileFixture.importHeld()), true);
  await pasteImage();
  assert.equal((await calls("beginFileImport")).length, beginBefore);
  await release();
  await page.waitForFunction(() => !window.fileFixture.importHeld());
  assert.equal((await calls("appendFileImport")).length, appendBefore);
  assert.equal((await calls("beginFileImport")).length, beginBefore);
  assert.equal(await panel.locator(".composer-file-stage").count(), 0);

  await page.goto(new URL("?import&ru", base).href);
  await open();
  await page.setViewportSize({width:375,height:667});
  await hold("finish");
  await drop(image);
  await held();
  await status("Подготовка перетащенного файла 1 из 1…").waitFor();
  await snapshot("ru");
  await panel.getByRole("button", {name:"Отменить добавление файла",exact:true}).click();
  await page.waitForFunction(() => window.fileFixture.requests().some(request => request.method === "cancelFileImport"));
  await status("Отмена добавления файла…").waitFor();
  assert.equal(await page.evaluate(() => window.fileFixture.importHeld()), true);
  await release();
  await status("Добавление файла отменено.").waitFor();
  assert.equal((await calls("finishFileImport")).length, 1);
  assert.equal((await calls("cancelFileImport")).length, 1);
  assert.deepEqual(await calls("enqueueFile"), []);

  await page.goto(new URL("?import", base).href);
  await page.setViewportSize({width:1280,height:900});
  await open();
  await page.evaluate(() => window.fileFixture.loseFinish());
  await pasteImage();
  await status("File import could not be confirmed. Check the prepared files before importing again.").waitFor();
  assert.deepEqual((await calls("finishFileImport")).map(call => call.importId), (await calls("cancelFileImport")).map(call => call.importId));
  assert.equal((await calls("beginFileImport")).length, 1);

  await page.goto(new URL("?import&silentAlbum&scheduleAlbum", base).href);
  await open();
  await chooseMessageAction(page, "Reply");
  await field.fill("Keep the separate draft");
  const readyAlbumFiles = () => panel.locator(".composer-file-stage").filter({ hasText: "Ready to send" });
  async function prepareAlbum() {
    await drop(image, secondImage);
    for (const name of ["second-fixture.png", "drop-fixture.png"]) {
      await readyAlbumFiles().filter({ hasText: name }).getByRole("checkbox", { name: "Add to album", exact: true }).check();
    }
  }
  await prepareAlbum();
  await panel.getByRole("checkbox", { name: "Use selected reply", exact: true }).check();
  const scheduledCaption = "  <literal album caption> 😀  ";
  await panel.getByLabel("Album caption", { exact: true }).fill(scheduledCaption);
  const schedule = panel.getByRole("button", { name: "Schedule album", exact: true });
  const silent = panel.getByRole("checkbox", { name: "Send without sound", exact: true });
  await silent.check();
  assert.equal(await schedule.isDisabled(), true);
  await silent.uncheck();
  const review = page.getByRole("dialog", { name: "Schedule album", exact: true });
  const planned = await page.evaluate(() => {
    const time = new Date(Math.floor((Date.now() + 3600000) / 60000) * 60000);
    const pad = number => String(number).padStart(2, "0");
    return { local: `${time.getFullYear()}-${pad(time.getMonth() + 1)}-${pad(time.getDate())}T${pad(time.getHours())}:${pad(time.getMinutes())}`,
      unix: String(time.getTime()), iso: time.toISOString() };
  });
  const confirm = review.getByRole("button", { name: "Confirm scheduled send", exact: true });
  const dateInput = review.getByLabel("Planned local date and time", { exact: true });
  await schedule.click();
  await dateInput.fill("2000-01-01T10:00");
  assert.equal(await confirm.isDisabled(), true);
  await review.getByRole("button", { name: "Cancel", exact: true }).click();
  assert.deepEqual(await calls("sendStagedAlbum"), []);
  await schedule.click();
  await page.evaluate(() => window.fileFixture.cycleFileAccount("Alpha"));
  await review.waitFor({ state: "hidden" });
  assert.deepEqual(await calls("sendStagedAlbum"), []);
  await schedule.click();
  await dateInput.fill(planned.local);
  assert.deepEqual(await review.locator("ol li").allTextContents(), ["second-fixture.png", "drop-fixture.png"]);
  assert.equal(await review.locator(".scheduled-confirmation p").textContent(), scheduledCaption);
  assert.match(await review.getByLabel("Selected reply").textContent(), /Source message for reply/);
  assert.equal(await review.locator("time").getAttribute("datetime"), planned.iso);
  await confirm.evaluate(button => button.click());
  assert.deepEqual(await calls("sendStagedAlbum"), []);
  if (process.env.CH_SCREENSHOT_DIR) {
    await mkdir(process.env.CH_SCREENSHOT_DIR, { recursive: true });
    await page.screenshot({ path: join(process.env.CH_SCREENSHOT_DIR, "scheduled-album-review.png") });
  }
  await confirm.click();
  const accepted = panel.locator("p[role=status]").filter({ hasText: "Album scheduled" });
  await accepted.waitFor();
  assert.equal(await accepted.locator("time").getAttribute("datetime"), planned.iso);
  const stagedAlbum = await calls("finishFileImport");
  assert.deepEqual(await calls("sendStagedAlbum"), [{ thread: scope, sessionId: "1".repeat(32),
    stageIds: [stagedAlbum[1].importId, stagedAlbum[0].importId], caption: scheduledCaption, scheduleAt: planned.unix,
    replyTo: { messageId: "reply-target", rowKey: "1", ownerContext: { accountId: "Alpha", sessionId: "a".repeat(32), contextToken: "b".repeat(32) } } }]);
  assert.equal(await field.inputValue(), "Keep the separate draft");

  await prepareAlbum();
  await panel.getByRole("checkbox", { name: "Use selected reply", exact: true }).check();
  await page.evaluate(() => window.fileFixture.loseAlbumSchedule());
  await schedule.click();
  await dateInput.fill(planned.local);
  await confirm.click();
  const unknown = panel.locator("p[role=status]").filter({ hasText: "Could not confirm album scheduling." });
  await unknown.waitFor();
  assert.match(await composer.getByLabel("Selected reply").textContent(), /Source message for reply/);
  await panel.getByRole("button", { name: "Reload file status", exact: true }).click();
  assert.equal((await calls("sendStagedAlbum")).length, 2);
  assert.deepEqual(await calls("enqueueFile"), []);
  assert.equal(await readyAlbumFiles().count(), 2);
  for (const row of await readyAlbumFiles().all()) {
    assert.equal(await row.getByRole("button", { name: "Send file", exact: true }).isDisabled(), true);
    assert.equal(await row.getByRole("checkbox", { name: "Add to album", exact: true }).isDisabled(), true);
  }

  await page.goto(base);
  await open();
  await pasteImage();
  assert.deepEqual(await calls("beginFileImport"), []);
  await page.getByRole("button", {name:"Attach",exact:true}).click();
  assert.equal(await page.getByRole("button", {name:"Choose file",exact:true}).isEnabled(), true);
  await page.keyboard.press("Escape");
  assert.deepEqual(errors, []);
  console.log("Trusted clipboard, browser file drop, scoped cancellation and explicit file review passed Chromium.");
} finally {
  await browser?.close();
  await server.close();
  await rm(disposable, {recursive:true,force:true});
}
