import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { createRequire } from "node:module";
import { join } from "node:path";
import { createServer } from "vite";

const { chromium } = createRequire(import.meta.url)("playwright-core");
const server = await createServer({ server: { host: "127.0.0.1", port: 53227, strictPort: false, open: false } });
let browser;
try {
  await server.listen();
  browser = await chromium.launch({ executablePath: process.env.CH_CHROMIUM, headless: true });
  const page = await browser.newPage({ viewport: { width:1280, height:900 }, permissions: ["clipboard-read", "clipboard-write"] });
  page.setDefaultTimeout(10000);
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  await page.route("**/src/main.tsx", route => route.fulfill({
    contentType:"text/javascript", body:'import "/tests/browser/fileFixture.tsx";',
  }));
  const base = server.resolvedUrls.local[0], exact = { accountId:"Alpha", chatId:"chat", topicId:"42" };
  const doc = "d".repeat(32), id = n => n.toString(16).padStart(32, "0");
  const field = page.locator(".composer-form textarea");
  const panel = page.locator(".composer-file-panel");
  const status = text => panel.getByText(text, { exact:true });
  const unknown = "File import could not be confirmed. Check the prepared files before importing again.";
  const requests = name => page.evaluate(command => window.fileFixture.nativeCommands()
    .filter(entry => entry.command === command).map(entry => entry.args), name);
  const calls = name => page.evaluate(method => window.fileFixture.requests()
    .filter(entry => entry.method === method).map(entry => entry.params), name);
  const stages = () => requests("stage_native_file_drop");
  const emit = notice => page.evaluate(value => window.fileFixture.emitNative(value), notice);
  const finish = () => page.evaluate(() => window.fileFixture.finishNative());
  const pasteFocus = () => page.evaluate(() => window.fileFixture.nativePasteFocus());
  const waitStages = count => page.waitForFunction(count =>
    window.fileFixture.nativeCommands().filter(entry => entry.command === "stage_native_file_drop").length === count, count);
  const waitIdle = () => page.waitForFunction(() => window.fileFixture.nativeArmed()
    && document.querySelector(".composer-file-toolbar button")?.disabled === false);
  const currentArm = async (account = "Alpha") => {
    await page.waitForFunction(account => window.fileFixture.nativeArmed()?.thread.accountId === account, account);
    return page.evaluate(() => window.fileFixture.nativeArmed());
  };
  async function open(account = "Alpha") {
    await page.getByRole("button", { name: new RegExp(`^${account}, Fixture,`) }).click();
    await page.locator(".chat-row").filter({ hasText:`${account} files` }).click();
    await page.getByRole("heading", { name:`${account} files`, exact:true }).waitFor();
    await field.waitFor();
    await currentArm(account);
  }
  async function gesture(arm, n, total = 1, surface = field) {
    const rect = await surface.boundingBox();
    assert.ok(rect);
    return Array.from({ length: total }, (_, index) => ({ viewId:arm.viewId, batchId:id(n),
      dropId:id(n * 16 + index + 900), total, index, x:rect.x + rect.width / 2, y:rect.y + rect.height / 2 }));
  }
  async function screenshot(locale) {
    if (!process.env.CH_SCREENSHOT_DIR) return;
    await mkdir(process.env.CH_SCREENSHOT_DIR, { recursive:true });
    const button = panel.getByRole("button", { name: locale === "ru" ? "Отменить добавление файла" : "Cancel file import", exact:true });
    await button.scrollIntoViewIfNeeded();
    assert.equal(await button.evaluate(element => {
      const box = element.getBoundingClientRect();
      const hit = document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2);
      return element.contains(hit) && box.left >= 0 && box.right <= innerWidth && box.top >= 0 && box.bottom <= innerHeight;
    }), true);
    await page.screenshot({path:join(process.env.CH_SCREENSHOT_DIR,`native-file-drop-${locale}.png`)});
  }

  await page.goto(new URL("?import&nativeDrop", base).href);
  await open();
  const arm = await currentArm();
  assert.deepEqual(arm.thread, exact);
  assert.equal(arm.sessionId, "1".repeat(32));
  assert.equal(arm.documentId, doc);
  assert.equal(await requests("native_file_drop_document").then(values => values.length), 1);
  await field.fill("Keep existing draft");
  const [outside, masked, rawPath, foreign, malformed] = await Promise.all([1, 2, 3, 4, 5].map(async n => (await gesture(arm, n))[0]));
  await emit({ ...outside, y: Math.max(0, arm.bounds.top - 1) });
  await emit({ ...rawPath, path: "blocked fixture path" });
  await emit({ ...foreign, viewId: id(1) });
  await emit({ ...malformed, index:10 });
  await page.evaluate(() => {
    const overlay = document.createElement("dialog");
    overlay.id = "synthetic-drop-blocker";
    overlay.textContent = "Fixture modal";
    document.querySelector(".thread-composer").append(overlay);
    overlay.showModal();
  });
  await emit(masked);
  assert.deepEqual(await stages(), []);
  await page.evaluate(() => document.getElementById("synthetic-drop-blocker").remove());
  assert.ok((await requests("discard_native_file_drop_batch")).some(call => call.batchId === masked.batchId));
  await emit(masked);
  assert.deepEqual(await stages(), []);


  const history = page.locator(".thread-scroll");
  const batch = await gesture(await currentArm(), 6, 2, history);
  assert.ok(batch[0].y >= arm.bounds.top && batch[0].y < arm.bounds.bottom);
  await emit(batch[1]);
  assert.deepEqual(await stages(), []);
  await emit(batch[0]);
  await waitStages(1);
  await status("Preparing dropped file 1 of 2…").waitFor();
  await screenshot("en");
  assert.deepEqual((await stages()).map(stage => stage.dropId), [batch[0].dropId]);
  for (const stage of await stages()) {
    assert.deepEqual(stage, { thread:exact, sessionId:arm.sessionId, documentId:doc, viewId:arm.viewId, requestKey:stage.requestKey, dropId:stage.dropId });
  }
  await page.setViewportSize({width:375,height:667});
  await page.waitForFunction(() => window.fileFixture.nativeArmed()?.bounds.right <= 375);
  assert.ok(batch[0].x > 375, "the admitted desktop point no longer lies in the resized window");
  assert.equal((await currentArm()).viewId, arm.viewId);
  const [later] = await gesture(await currentArm(), 7);
  await emit(later);
  await page.waitForFunction(id => window.fileFixture.nativeCommands().some(call =>
    call.command === "discard_native_file_drop_batch" && call.args.batchId === id), later.batchId);
  await finish();
  await waitStages(2);
  await status("Preparing dropped file 2 of 2…").waitFor();
  await finish();
  await status("Files prepared. Review them before sending.").waitFor();
  await status("desktop-file-2.png").waitFor();
  assert.deepEqual((await stages()).map(stage => stage.dropId), batch.map(file => file.dropId));
  assert.equal(await field.inputValue(), "Keep existing draft");
  assert.deepEqual(await calls("startFileSelection"), []);
  assert.deepEqual(await calls("enqueueFile"), []);
  await page.setViewportSize({width:1280,height:900});
  await page.waitForFunction(() => window.fileFixture.nativeArmed()?.bounds.right > 375);

  await page.evaluate(() => window.fileFixture.failNative());
  const refusal = await gesture(await currentArm(), 8, 2);
  for (const notice of refusal) await emit(notice);
  await status("Could not import the file.").waitFor();
  assert.deepEqual((await stages()).slice(-1).map(stage => stage.dropId), [refusal[0].dropId]);
  assert.ok((await requests("discard_native_file_drop_batch")).some(call => call.batchId === refusal[0].batchId));

  for (const [index, code] of ["unavailable", "conflict"].entries()) {
    await waitIdle();
    const before = (await stages()).length;
    const ready = await status("Ready to send").count();
    await page.evaluate(code => window.fileFixture.failNativeStatus(code), code);
    const offered = await gesture(await currentArm(), 20 + index, 2);
    for (const notice of offered) await emit(notice);
    await waitStages(before + 1);
    await status(unknown).waitFor();
    assert.ok((await requests("discard_native_file_drop_batch")).some(call => call.batchId === offered[0].batchId));
    await finish();
    await status("Ready to send").nth(ready).waitFor();
    assert.deepEqual((await stages()).slice(before).map(stage => stage.dropId), [offered[0].dropId]);
  }

  await waitIdle();
  await page.evaluate(() => window.fileFixture.holdNative());
  const transfer = await gesture(await currentArm(), 9, 2);
  for (const notice of transfer) await emit(notice);
  await page.waitForFunction(() => window.fileFixture.nativeHeld());
  const count = (await stages()).length;
  await open("Beta");
  const successor = await currentArm("Beta");
  assert.notEqual(successor.viewId, arm.viewId);
  assert.ok(successor.sequence > arm.sequence);
  assert.ok((await requests("disarm_native_file_drop")).some(call => call.viewId === arm.viewId));
  assert.equal(await page.evaluate(() => window.fileFixture.nativeHeld()), true);
  await emit(transfer[1]);
  await page.evaluate(() => window.fileFixture.releaseNative());
  assert.equal((await stages()).length, count);
  assert.equal(await status("desktop-file-2.png").count(), 0);

  for (const [index, uncertain] of [false, true].entries()) {
    await waitIdle();
    const before = (await stages()).length;
    const offered = await gesture(await currentArm("Beta"), 22 + index, 2);
    for (const notice of offered) await emit(notice);
    await waitStages(before + 1);
    await status("Preparing dropped file 1 of 2…").waitFor();
    await page.evaluate(uncertain => window.fileFixture.failNativeReceipt(uncertain), uncertain);
    await status(uncertain ? unknown : "Could not import the file.").waitFor();
    assert.deepEqual((await stages()).slice(before).map(stage => stage.dropId), [offered[0].dropId]);
    assert.ok((await requests("discard_native_file_drop_batch")).some(call => call.batchId === offered[0].batchId));
  }
  assert.deepEqual(await calls("enqueueFile"), []);

  await page.goto(new URL("?import&nativeDrop&ru", base).href);
  await open();
  const before = await currentArm();
  await page.setViewportSize({width:375,height:667});
  await page.waitForFunction(() => window.fileFixture.nativeArmed()?.bounds.right <= 375);
  const narrow = await currentArm();
  assert.equal(narrow.viewId, before.viewId);
  assert.ok(narrow.sequence > before.sequence);
  const [one] = await gesture(narrow, 10);
  await emit(one);
  await waitStages(1);
  await status("Подготовка перетащенного файла 1 из 1…").waitFor();
  await screenshot("ru");
  await panel.getByRole("button", {name:"Отменить добавление файла",exact:true}).click();
  await status("Запросы на добавление файлов остановлены. Проверьте подготовленные файлы.").waitFor();
  assert.ok((await requests("disarm_native_file_drop")).some(call => call.viewId === narrow.viewId));
  assert.deepEqual(await calls("beginFileImport"), []);
  assert.deepEqual(await calls("enqueueFile"), []);
  await page.waitForFunction(() => window.fileFixture.nativeArmed()?.thread.accountId === "Alpha"
    && !document.querySelector(".composer-file-toolbar button").disabled);
  await page.evaluate(async () => {
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = 2;
    canvas.getContext("2d").fillRect(0, 0, 2, 2);
    const png = await new Promise(resolve => canvas.toBlob(resolve, "image/png"));
    await navigator.clipboard.write([new ClipboardItem({ "image/png": png })]);
  });
  await field.focus();
  await page.keyboard.press("Control+v");
  await panel.getByText("Файлы подготовлены. Проверьте их перед отправкой.", { exact:true }).waitFor();
  assert.equal((await calls("beginFileImport")).length, 1);
  assert.equal((await stages()).length, 1);

  await page.goto(new URL("?import&nativeDrop", base).href);
  await open();
  const draft = "file:///synthetic/plain%20text.txt";
  await field.focus();
  await page.waitForFunction(() => window.fileFixture.nativePasteFocus());
  await page.evaluate(text => navigator.clipboard.writeText(text), draft);
  await page.keyboard.press("Control+v");
  assert.equal(await field.inputValue(), draft);
  assert.deepEqual(await stages(), []);
  assert.deepEqual(await calls("beginFileImport"), []);

  const originalFocus = await pasteFocus();
  await field.blur();
  await page.waitForFunction(() => window.fileFixture.nativePasteFocus() === null);
  await field.focus();
  await page.waitForFunction(id => window.fileFixture.nativePasteFocus() && window.fileFixture.nativePasteFocus() !== id, originalFocus);
  const pasteView = await currentArm();
  const offer = (focus, batch, total = 1) => Array.from({ length: total }, (_, index) => ({
    viewId: pasteView.viewId, pasteFocusId: focus, batchId: id(batch), dropId: id(batch * 16 + index + 900), total, index,
  }));
  const [stale] = offer(originalFocus, 30);
  await emit(stale);
  assert.ok((await requests("discard_native_file_drop_batch")).some(call => call.batchId === stale.batchId));
  assert.deepEqual(await stages(), []);

  await page.evaluate(() => window.fileFixture.holdNative());
  const pasted = offer(await pasteFocus(), 31, 2);
  for (const notice of pasted) await emit(notice);
  await page.waitForFunction(() => window.fileFixture.nativeHeld());
  await status("Preparing pasted file 1 of 2…").waitFor();
  await field.blur();
  await page.waitForFunction(() => window.fileFixture.nativePasteFocus() === null);
  await page.evaluate(() => window.fileFixture.releaseNative());
  await status("Stopped preparing files. Check the prepared files.").waitFor();
  assert.deepEqual((await stages()).map(stage => stage.dropId), [pasted[0].dropId]);

  await waitIdle();
  await field.focus();
  await page.waitForFunction(() => window.fileFixture.nativePasteFocus());
  const fieldBounds = await field.boundingBox();
  assert.ok(fieldBounds);
  const x = fieldBounds.x + fieldBounds.width / 2, y = fieldBounds.y + fieldBounds.height / 2;
  const focus = await pasteFocus();
  // WebKit's native menu grab emits blur while the textarea remains the active element.
  await field.evaluate(element => {
    const hasFocus = document.hasFocus;
    document.hasFocus = () => false;
    try { element.dispatchEvent(new FocusEvent("blur")); }
    finally { document.hasFocus = hasFocus; }
  });
  assert.equal(await pasteFocus(), focus);
  assert.ok((await requests("set_native_file_paste_focus")).some(call => call.focusId === focus
    && call.bounds.left < x && call.bounds.right > x && call.bounds.top < y && call.bounds.bottom > y));
  const [outsideMenu] = offer(focus, 32);
  await emit({ ...outsideMenu, x, y: fieldBounds.y - 5 });
  const [coveredMenu] = offer(focus, 33);
  await page.evaluate(({ x, y }) => {
    const cover = document.createElement("div");
    cover.id = "fixture-cover-paste-point";
    Object.assign(cover.style, { position: "fixed", zIndex: "10000", left: (x - 5) + "px", top: (y - 5) + "px", width: "10px", height: "10px" });
    document.body.appendChild(cover);
  }, { x, y });
  await emit({ ...coveredMenu, x, y });
  await page.evaluate(() => document.getElementById("fixture-cover-paste-point").remove());
  const discarded = await requests("discard_native_file_drop_batch");
  assert.ok(discarded.some(call => call.batchId === outsideMenu.batchId));
  assert.ok(discarded.some(call => call.batchId === coveredMenu.batchId));
  assert.equal((await stages()).length, 1);
  const [accepted] = offer(focus, 34);
  accepted.x = x;
  accepted.y = y;
  await emit(accepted);
  await waitStages(2);
  await finish();
  await status("Files prepared. Review them before sending.").waitFor();
  assert.equal(await field.inputValue(), draft);
  assert.deepEqual((await stages()).map(stage => stage.dropId), [pasted[0].dropId, accepted.dropId]);
  assert.deepEqual(await calls("enqueueFile"), []);

  assert.deepEqual(errors, []);
  console.log("Native main-webview attachment offers, drop hits, paste focus, and ordered receipt cancellation passed Chromium.");
} finally {
  await browser?.close();
  await server.close();
}
