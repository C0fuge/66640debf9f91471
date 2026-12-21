import { chooseMessageAction } from "./messageMenu.mjs";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { createServer } from "vite";

const { chromium } = createRequire(import.meta.url)("playwright-core");
const server = await createServer({ server: { host: "127.0.0.1", port: 53231, strictPort: false, open: false } });
let browser;
try {
  await server.listen();
  browser = await chromium.launch({ executablePath: process.env.CH_CHROMIUM, headless: true,
    args: ["--use-fake-ui-for-media-stream", "--use-fake-device-for-media-stream", "--mute-audio"] });
  const page = await browser.newPage({ viewport: { width:1280, height:900 }, permissions: ["microphone"] });
  page.setDefaultTimeout(10000);
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  await page.addInitScript(() => {
    const native = navigator.mediaDevices.getUserMedia.bind(navigator.mediaDevices);
    const observed = window.voiceMedia = { tracks:[], calls:0, hold:false, release:null };
    navigator.mediaDevices.getUserMedia = async params => {
      if (!params.audio || params.video !== false) throw Error("non-audio capture requested");
      ++observed.calls;
      const stream = await native(params);
      observed.tracks.push(...stream.getTracks());
      if (observed.hold) {
        observed.hold = false;
        await new Promise(resolve => { observed.release = resolve; });
        observed.release = null;
      }
      return stream;
    };
  });
  await page.route("**/src/main.tsx", route => route.fulfill({
    contentType:"text/javascript", body:'import "/tests/browser/fileFixture.tsx";',
  }));
  const base = server.resolvedUrls.local[0];
  const composer = page.locator(".thread-composer");
  const voice = composer.locator(".composer-voice");
  const field = composer.locator(".composer-form textarea");
  const button = name => voice.getByRole("button", { name, exact:true });
  const en = { start:"Record a voice message", stop:"Stop recording", send:"Send voice message", cancel:"Cancel voice recording" };
  const ru = { start:"Записать голосовое сообщение", stop:"Остановить запись", send:"Отправить голосовое сообщение", cancel:"Отменить запись" };
  const calls = method => page.evaluate(name => window.fileFixture.requests()
    .filter(request => request.method === name).map(request => request.params), method);
  const tracksEnded = () => page.waitForFunction(() => window.voiceMedia.tracks.length > 0
    && window.voiceMedia.tracks.every(track => track.readyState === "ended"));
  const noTransfer = async () => {
    assert.deepEqual(await calls("beginFileImport"), []);
    assert.deepEqual(await calls("enqueueVoice"), []);
  };
  async function open(account = "Alpha") {
    await page.getByRole("button", { name: new RegExp(`^${account}, Fixture,`) }).click();
    await page.locator(".chat-row").filter({ hasText:`${account} files` }).click();
    await page.getByRole("heading", { name:`${account} files`, exact:true }).waitFor();
    await field.waitFor();
  }
  async function record(labels, holdStopEnter = false) {
    await button(labels.start).click();
    await button(labels.stop).waitFor();
    await page.waitForFunction(() => {
      const displayed = document.querySelector(".composer-voice time")?.textContent;
      return !!displayed && displayed !== "0:00";
    });
    if (holdStopEnter) {
      await button(labels.stop).focus();
      await page.keyboard.down("Enter");
    } else await button(labels.stop).click();
    await button(labels.send).waitFor();
    await tracksEnded();
    await page.waitForFunction(() => {
      const audio = document.querySelector(".composer-voice audio");
      return audio?.readyState >= HTMLMediaElement.HAVE_METADATA && !audio.error;
    });
    const audio = voice.locator("audio");
    await audio.evaluate(element => element.play());
    await page.waitForFunction(() => document.querySelector(".composer-voice audio")?.currentTime > 0);
    await audio.evaluate(element => element.pause());
  }

  await page.goto(new URL("?import&voice", base).href);
  await open();
  await button(en.start).evaluate(element => element.click());
  assert.equal(await page.evaluate(() => window.voiceMedia.calls), 0);
  await chooseMessageAction(page, "Reply");
  await field.fill("Keep the reply draft");

  await page.evaluate(() => { window.voiceMedia.hold = true; });
  await button(en.start).click();
  await page.waitForFunction(() => window.voiceMedia.release !== null);
  await page.evaluate(() => window.fileFixture.voiceReset("Beta"));
  await voice.getByText("Opening microphone…", { exact:true }).waitFor();
  await page.evaluate(() => window.fileFixture.voiceReset("Alpha"));
  await button(en.start).waitFor();
  await page.evaluate(() => window.voiceMedia.release());
  await tracksEnded();
  await noTransfer();

  await button(en.start).click();
  await button(en.stop).waitFor();
  await page.evaluate(() => {
    window.fileFixture.announce("Alpha");
    window.fileFixture.voiceReset("Beta");
  });
  await voice.getByText("Recording voice message…", { exact:true }).waitFor();
  assert.equal(await page.evaluate(() => window.voiceMedia.tracks.at(-1).readyState), "live");
  await page.keyboard.press("Escape");
  await button(en.start).waitFor();
  await tracksEnded();
  await noTransfer();

  await record(en);
  assert.equal(await field.inputValue(), "Keep the reply draft");
  await noTransfer();
  await page.evaluate(() => window.fileFixture.holdImport("append"));
  await button(en.send).click();
  await page.waitForFunction(() => window.fileFixture.importHeld());
  await open("Beta");
  await page.waitForFunction(() => window.fileFixture.requests().some(request => request.method === "cancelFileImport"));
  assert.deepEqual(await calls("enqueueVoice"), []);
  await page.evaluate(() => window.fileFixture.releaseImport());
  await page.waitForFunction(() => !window.fileFixture.importHeld());
  assert.equal((await calls("appendFileImport")).length, 1);
  assert.notEqual(await field.inputValue(), "Keep the reply draft");

  await open();
  assert.equal(await field.inputValue(), "Keep the reply draft");
  const startsBeforeReview = (await calls("beginFileImport")).length;
  await record(en, true);
  assert.equal(await button(en.send).evaluate(element => element === document.activeElement), true);
  await page.keyboard.down("Enter");
  await page.keyboard.down("Enter");
  assert.equal((await calls("beginFileImport")).length, startsBeforeReview);
  assert.deepEqual(await calls("enqueueVoice"), []);
  await page.keyboard.up("Enter");
  assert.equal((await calls("beginFileImport")).length, startsBeforeReview);
  await page.evaluate(() => window.fileFixture.holdVoice());
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => window.fileFixture.voiceHeld());
  assert.equal((await calls("beginFileImport")).length, startsBeforeReview + 1);
  await open("Beta");
  assert.equal(await voice.getByText("The original voice send is still pending.", { exact:true }).count(), 0);
  await open();
  const pending = voice.getByText("The original voice send is still pending.", { exact:true });
  await pending.waitFor();
  assert.equal(await button(en.start).isDisabled(), true);
  await page.evaluate(() => window.fileFixture.releaseVoice());
  await pending.waitFor({state:"detached"});
  await page.waitForFunction(() => document.querySelector(".composer-voice-start")?.disabled === false);
  const [send] = await calls("enqueueVoice");
  assert.equal((await calls("enqueueVoice")).length, 1);
  const started = (await calls("beginFileImport")).at(-1);
  const finished = (await calls("finishFileImport")).at(-1);
  const thread = { accountId:"Alpha", chatId:"chat", topicId:"42" };
  assert.deepEqual(started, { thread, sessionId:"1".repeat(32), requestKey:started.requestKey,
    name:"voice.ogg", size:started.size, purpose:"voice" });
  assert.deepEqual(send, { thread, sessionId:started.sessionId, stageId:finished.importId,
    replyTo:{ messageId:"reply-target", rowKey:"1", ownerContext:{accountId:"Alpha",sessionId:"a".repeat(32),contextToken:"b".repeat(32)} } });
  const opus = Buffer.concat((await calls("appendFileImport")).filter(chunk => chunk.importId === finished.importId)
    .map(chunk => Buffer.from(chunk.chunk, "base64")));
  assert.equal(String(opus.length), started.size);
  assert.equal(opus.subarray(0, 4).toString("ascii"), "OggS");
  assert.notEqual(opus.indexOf("OpusHead"), -1);
  assert.deepEqual(await calls("enqueueFile"), []);
  assert.deepEqual(await calls("enqueueText"), []);

  await page.setViewportSize({ width:375, height:667 });
  await page.goto(new URL("?import&voice&voiceLock&ru", base).href);
  await open();
  await record(ru);
  assert.equal(await button(ru.send).evaluate(element => {
    const box = element.getBoundingClientRect();
    return box.left >= 0 && box.right <= innerWidth && box.top >= 0 && box.bottom <= innerHeight
      && element.contains(document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2));
  }), true);
  await noTransfer();
  await page.evaluate(() => { window.fileFixture.loseVoice(); window.fileFixture.holdVoice(); });
  await button(ru.send).click();
  await page.waitForFunction(() => window.fileFixture.voiceHeld());
  await page.keyboard.press("Control+l");
  await page.getByRole("heading", { name:"Contact Hub is locked", exact:true }).waitFor();
  assert.equal(await voice.count(), 0);
  await page.evaluate(() => window.fileFixture.releaseVoice());
  await page.waitForFunction(() => !window.fileFixture.voiceHeld());
  await page.getByLabel("Passcode", { exact:true }).fill("2468");
  await page.getByRole("button", { name:"Unlock", exact:true }).click();
  await open();
  await voice.getByText("Не удалось подтвердить отправку голосового сообщения. Перед повторной записью проверьте переписку и очередь.", { exact:true }).waitFor();
  assert.equal(await button(ru.start).isDisabled(), true);
  await button("Проверить отправку голосового сообщения").click();
  assert.equal(await button(ru.send).count(), 0);
  assert.equal((await calls("enqueueVoice")).length, 1);
  assert.deepEqual(await calls("cancelFileImport"), []);
  assert.deepEqual(await calls("enqueueFile"), []);

  for (const search of ["?import", "?import&voice&noVoiceCap"]) {
    await page.goto(new URL(search, base).href);
    await open();
    assert.equal(await button(en.start).count(), 0);
    assert.equal(await page.evaluate(() => window.voiceMedia.calls), 0);
  }
  assert.deepEqual(errors, []);
  console.log("Explicit voice recording, real synthetic microphone, scoped cancellation and no replay passed Chromium.");
} finally {
  await browser?.close();
  await server.close();
}
