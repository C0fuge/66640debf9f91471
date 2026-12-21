import { chooseMessageAction } from "./messageMenu.mjs";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { createServer } from "vite";

const { chromium } = createRequire(import.meta.url)("playwright-core");
const input = await readFile(new URL("../../../../sdk/python/tests/fixtures/webkitgtk-round-video.mp4", import.meta.url));
const server = await createServer({ server: { host: "127.0.0.1", port: 53233, strictPort: false, open: false } });
let browser;
try {
  await server.listen();
  browser = await chromium.launch({ executablePath: process.env.CH_CHROMIUM, headless: true,
    args: ["--use-fake-ui-for-media-stream", "--use-fake-device-for-media-stream", "--mute-audio"] });
  const page = await browser.newPage({ viewport: { width:1280, height:900 }, permissions:["camera","microphone"] });
  page.setDefaultTimeout(10000);
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  await page.route("**/src/main.tsx", route => route.fulfill({
    contentType:"text/javascript", body:'import "/tests/browser/fileFixture.tsx";',
  }));
  const mime = "video/mp4;codecs=avc1.42001f,mp4a.40.2";
  await page.addInitScript(({ mime, bytes }) => {
    const native = navigator.mediaDevices.getUserMedia.bind(navigator.mediaDevices);
    const observation = window.videoNoteMedia = { inputs:[], tracks:[], square:[], recorders:[] };
    navigator.mediaDevices.getUserMedia = async params => {
      observation.inputs.push(params);
      const stream = await native(params);
      observation.tracks.push(...stream.getTracks());
      return stream;
    };
    if (!new URLSearchParams(location.search).has("fixtureEncoder")) return;
    // Keep genuine Chromium fake camera, microphone, frame crop and MP4 playback.
    // Supply the recorded WebKit bytes where this Chromium build lacks AAC encoding.
    window.MediaRecorder = class {
      static isTypeSupported(type) { return type === mime; }
      constructor(stream, options) {
        this.state = "inactive";
        const [video] = stream.getVideoTracks();
        const { width, height } = video.getSettings();
        observation.recorders.push({ mime:options.mimeType, width, height, audioCount:stream.getAudioTracks().length });
        observation.square.push(video);
      }
      start() { this.state = "recording"; }
      stop() {
        this.state = "inactive";
        queueMicrotask(() => {
          this.ondataavailable?.({ data:new Blob([Uint8Array.from(atob(bytes), char => char.charCodeAt(0))], { type:"video/mp4" }) });
          this.onstop?.();
        });
      }
    };
  }, { mime, bytes:input.toString("base64") });
  const base = server.resolvedUrls.local[0];
  const composer = page.locator(".thread-composer");
  const recording = composer.locator(".composer-voice");
  const control = name => recording.getByRole("button", { name, exact:true });
  const english = { start:"Record a round video message", stop:"Stop recording", send:"Send round video message" };
  const russian = { start:"Записать круглое видео", stop:"Остановить запись", send:"Отправить круглое видео" };
  const calls = method => page.evaluate(name => window.fileFixture.requests()
    .filter(request => request.method === name).map(request => request.params), method);
  const tracksEnded = () => page.waitForFunction(() => window.videoNoteMedia.tracks.length > 0
    && [...window.videoNoteMedia.tracks, ...window.videoNoteMedia.square].every(track => track.readyState === "ended"));
  async function open(account = "Alpha") {
    const back = page.locator(".back-to-chats");
    if (await back.isVisible()) await back.click();
    await page.getByRole("button", { name:new RegExp(`^${account}, Fixture,`) }).click();
    await page.locator(".chat-row").filter({ hasText:`${account} files` }).click();
    await page.getByRole("heading", { name:`${account} files`, exact:true }).waitFor();
  }
  async function review(labels) {
    await control(labels.start).click();
    await control(labels.stop).click();
    await control(labels.send).waitFor();
    await tracksEnded();
    await page.waitForFunction(() => {
      const player = document.querySelector(".composer-voice video:not(.composer-live-camera)");
      return player?.videoWidth === 360 && player.videoHeight === 360 && !player.error;
    });
  }

  await page.goto(new URL("?import&videoNote", base).href);
  await open();
  const canRecord = await page.evaluate(mime => MediaRecorder.isTypeSupported(mime), mime);
  if (!canRecord) {
    assert.equal(await control(english.start).isDisabled(), true);
    await recording.getByText("This browser cannot record round video in the required MP4 format.", { exact:true }).waitFor();
  }
  assert.deepEqual(await page.evaluate(() => window.videoNoteMedia.inputs), []);
  await page.goto(new URL("?import&videoNote&noVideoNoteCap&fixtureEncoder", base).href);
  await open();
  assert.equal(await control(english.start).count(), 0);

  await page.goto(new URL("?import&videoNote&fixtureEncoder", base).href);
  await open();
  await chooseMessageAction(page, "Reply");
  await control(english.start).evaluate(button => button.click());
  assert.deepEqual(await page.evaluate(() => window.videoNoteMedia.inputs), []);
  await control(english.start).click();
  await control(english.stop).waitFor();
  await page.evaluate(() => window.fileFixture.voiceReset("Beta"));
  await control(english.stop).waitFor();
  await page.evaluate(() => window.fileFixture.voiceReset("Alpha"));
  await tracksEnded();
  await control(english.start).waitFor();
  assert.deepEqual(await calls("beginFileImport"), []);
  await review(english);
  assert.deepEqual(await page.evaluate(() => window.videoNoteMedia.recorders), [
    { mime, width:360, height:360, audioCount:1 }, { mime, width:360, height:360, audioCount:1 },
  ]);
  assert.deepEqual(await calls("beginFileImport"), []);
  assert.deepEqual(await calls("enqueueVideoNote"), []);
  await control(english.send).click();
  await recording.getByText("Round video message accepted for processing.", { exact:true }).waitFor();
  const [begin] = await calls("beginFileImport");
  const [finish] = await calls("finishFileImport");
  const thread = { accountId:"Alpha", chatId:"chat", topicId:"42" };
  assert.deepEqual(begin, { thread, sessionId:"1".repeat(32), requestKey:begin.requestKey, name:"video-note.mp4",
    purpose:"video_note", size:String(input.length) });
  assert.deepEqual(await calls("enqueueVideoNote"), [{ thread, sessionId:begin.sessionId, stageId:finish.importId,
    replyTo:{ messageId:"reply-target", rowKey:"1", ownerContext:{accountId:"Alpha",sessionId:"a".repeat(32),contextToken:"b".repeat(32)} } }]);
  assert.deepEqual(Buffer.concat((await calls("appendFileImport")).map(part => Buffer.from(part.chunk, "base64"))), input);
  assert.deepEqual(await calls("enqueueVoice"), []);
  assert.deepEqual(await calls("enqueueFile"), []);

  await page.setViewportSize({ width:375, height:667 });
  await page.goto(new URL("?import&videoNote&fixtureEncoder&ru", base).href);
  await open();
  await review(russian);
  assert.equal(await control(russian.send).evaluate(element => {
    const box = element.getBoundingClientRect();
    return box.left >= 0 && box.right <= innerWidth && box.top >= 0 && box.bottom <= innerHeight
      && element.contains(document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2));
  }), true);
  await page.evaluate(() => { window.fileFixture.holdVoice(); window.fileFixture.loseVoice(); });
  await control(russian.send).click();
  await page.waitForFunction(() => window.fileFixture.voiceHeld());
  await open("Beta");
  assert.equal(await recording.getByText("Отправка круглого видео ещё выполняется.", { exact:true }).count(), 0);
  await page.evaluate(() => window.fileFixture.releaseVoice());
  await open();
  await recording.getByText("Не удалось подтвердить отправку видео. Перед повторной записью проверьте переписку и очередь.", { exact:true }).waitFor();
  assert.equal(await control(russian.start).isDisabled(), true);
  assert.equal((await calls("enqueueVideoNote")).length, 1);
  assert.deepEqual(await calls("enqueueFile"), []);
  assert.deepEqual(errors, []);
  console.log("Round video codec gating, actual synthetic camera crop, protected review and scoped no-replay passed Chromium.");
} finally {
  await browser?.close();
  await server.close();
}
