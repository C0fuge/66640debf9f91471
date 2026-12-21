import { chooseMessageAction } from "./messageMenu.mjs";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { createServer } from "vite";

const { chromium } = createRequire(import.meta.url)("playwright-core");
const server = await createServer({ server: { host: "127.0.0.1", port: 53235, strictPort: false, open: false } });
let browser;
try {
  await server.listen();
  browser = await chromium.launch({ executablePath: process.env.CH_CHROMIUM, headless: true });
  const page = await browser.newPage({ viewport: { width:1280, height:900 }, timezoneId:"America/New_York" });
  page.setDefaultTimeout(10000);
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  await page.route("**/src/main.tsx", route => route.fulfill({
    contentType:"text/javascript", body:'import "/tests/browser/silentTextFixture.tsx";',
  }));
  const base = server.resolvedUrls.local[0];
  const composer = page.locator(".thread-composer"), field = composer.locator("textarea[aria-label]");
  const dialog = page.locator(".schedule-text-dialog"), scope = { accountId:"owner", chatId:"source", topicId:"42" };
  const subsequent = { accountId:"other", chatId:"max-chat", topicId:null };
  const en = { options:"Send options", schedule:"Schedule message", confirm:"Confirm scheduled send", datetime:"Planned local date and time", send:"Send" };
  const ru = { options:"Варианты отправки", schedule:"Запланировать сообщение", confirm:"Подтвердить отложенную отправку",
    datetime:"Местные дата и время отправки", send:"Отправить" };
  const button = name => composer.getByRole("button", { name, exact:true });
  async function openOptions(labels) {
    if (await button(labels.options).getAttribute("aria-expanded") !== "true") await button(labels.options).click();
  }
  const confirm = labels => dialog.getByRole("button", { name:labels.confirm, exact:true });
  const calls = method => page.evaluate(name => window.silentTextFixture.calls().filter(call => call.method === name).map(call => call.params), method);
  const actualDraft = text => page.waitForFunction(value => document.querySelector(".composer-form textarea")?.value === value, text);
  async function open(account = "owner") {
    const back = page.locator(".back-to-chats");
    if (await back.isVisible()) await back.click();
    if (account === "owner") await page.getByRole("button", { name:/^Alpha, Telegram,/ }).click();
    else await page.getByRole("button", { name:/^Beta, MAX,/ }).click();
    await page.locator(`.chat-row[data-chat-id="${account === "owner" ? "source" : "max-chat"}"]`).click();
    await field.waitFor();
  }
  async function setTime(labels, ahead = 3_900_000) {
    const times = await page.evaluate(ahead => {
      const local = new Date(Math.floor((Date.now() + ahead) / 60000) * 60000);
      const pad = x => String(x).padStart(2, "0");
      return { local:`${local.getFullYear()}-${pad(local.getMonth()+1)}-${pad(local.getDate())}T${pad(local.getHours())}:${pad(local.getMinutes())}`,
        unix:String(local.getTime()), iso:local.toISOString() };
    }, ahead);
    await dialog.getByLabel(labels.datetime, { exact:true }).fill(times.local);
    return times;
  }
  async function review(labels) {
    await openOptions(labels);
    await button(labels.schedule).click();
    await dialog.waitFor();
    return setTime(labels);
  }
  const scheduledCalls = () => calls("enqueueText");

  await page.goto(new URL("?schedule", base).href);
  await open();
  await chooseMessageAction(page, "Reply");
  const text = "😀 Review bold";
  await field.fill(text);
  await field.evaluate(input => input.setSelectionRange(10, 14));
  await field.press("Control+B");
  await button(en.send).click({ button:"right" });
  await button(en.schedule).waitFor();
  await button(en.schedule).focus();
  await page.keyboard.down("Enter");
  await dialog.waitFor();
  assert.equal(await dialog.getByLabel(en.datetime, { exact:true }).evaluate(element => document.activeElement === element), true);
  const { unix, iso } = await setTime(en);
  assert.equal(await dialog.locator("time").getAttribute("datetime"), iso);
  await confirm(en).focus();
  await page.keyboard.down("Enter");
  await page.keyboard.down("Enter");
  assert.deepEqual(await scheduledCalls(), []);
  await page.keyboard.up("Enter");
  assert.deepEqual(await scheduledCalls(), []);
  await page.keyboard.press("Enter");
  await composer.getByText("Message accepted for scheduling.", { exact:true }).waitFor();
  await actualDraft("");
  assert.deepEqual(await scheduledCalls(), [{ thread:scope, text, scheduleAt:unix, entities:[{ type:"bold", offset:10, length:4 }],
    replyTo:{ messageId:"41", rowKey:"1", ownerContext:{accountId:"owner",sessionId:"a".repeat(32),contextToken:"b".repeat(32)} } }]);
  assert.equal(await composer.getByLabel("Selected reply").count(), 0);
  await button("Check outbox").click();
  const queue = composer.getByRole("list", { name:"Message outbox" });
  await queue.getByText("Queued", { exact:false }).waitFor();
  assert.equal(await queue.getByText("Scheduled for delivery", { exact:false }).count(), 0);
  assert.equal(await queue.locator("time").getAttribute("datetime"), iso);
  await page.evaluate(() => window.silentTextFixture.scheduleOutcome("sent", null));
  await queue.getByText("Scheduling could not be confirmed for this outbox item.", { exact:true }).waitFor();
  assert.equal(await queue.getByText("Scheduled for delivery", { exact:false }).count(), 0);
  await page.evaluate(() => window.silentTextFixture.scheduleOutcome("sent"));
  await queue.getByText("Scheduled for delivery", { exact:false }).waitFor();
  await button("Open scheduled messages").click();
  const scheduled = page.locator(".scheduled-messages-panel:not(.schedule-text-dialog)");
  await scheduled.waitFor();
  assert.deepEqual(await calls("listScheduledMessages"), []);
  await scheduled.getByRole("button", { name:"Refresh scheduled messages", exact:true }).click();
  await scheduled.getByText(text, { exact:true }).waitFor();
  assert.deepEqual(await calls("listScheduledMessages"), [{ thread:scope }]);
  await scheduled.getByRole("button", { name:"Close scheduled messages", exact:true }).click();

  await field.fill("Cancel this schedule");
  await review(en);
  await setTime(en, 0);
  assert.equal(await confirm(en).isDisabled(), true);
  await page.keyboard.press("Escape");
  await dialog.waitFor({state:"detached"});
  await page.waitForFunction(() => document.activeElement?.classList.contains("composer-send-options"));
  await actualDraft("Cancel this schedule");
  await review(en);
  await page.evaluate(() => window.silentTextFixture.revokeScheduleSource());
  await dialog.waitFor({state:"detached"});
  assert.equal((await scheduledCalls()).length, 1);
  await field.press("Enter");
  await actualDraft("");
  assert.deepEqual((await scheduledCalls()).at(-1), { thread:scope, text:"Cancel this schedule" });

  await page.setViewportSize({ width:375, height:667 });
  await page.goto(new URL("?schedule&ru", base).href);
  await open();
  await field.fill("Черновик отложенного сообщения");
  await review(ru);
  assert.equal(await confirm(ru).evaluate(element => {
    const box = element.getBoundingClientRect();
    return box.left >= 0 && box.right <= innerWidth && box.top >= 0 && box.bottom <= innerHeight
      && element.contains(document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2));
  }), true);
  await page.evaluate(() => window.silentTextFixture.next("unsupported"));
  await confirm(ru).click();
  await composer.getByText("Не удалось запланировать сообщение. Черновик сохранён.", { exact:true }).waitFor();
  await actualDraft("Черновик отложенного сообщения");
  await review(ru);
  await page.evaluate(() => window.silentTextFixture.next("holdLost"));
  await confirm(ru).click();
  await page.waitForFunction(() => window.silentTextFixture.heldSend());
  await open("other");
  await field.fill("Другой черновик");
  assert.equal(await composer.getByText("Постановка сообщения в очередь…", { exact:false }).count(), 0);
  await page.evaluate(() => window.silentTextFixture.releaseSend());
  await actualDraft("Другой черновик");
  await field.evaluate(input => input.setSelectionRange(0, 6));
  await field.press("Control+B");
  await openOptions(ru);
  assert.equal(await button(ru.schedule).isDisabled(), true);
  await field.press("Control+B");
  await review(ru);
  await confirm(ru).click();
  await composer.getByText("Сообщение принято для отложенной отправки.", { exact:true }).waitFor();
  assert.deepEqual((await scheduledCalls()).at(-1).thread, subsequent);
  assert.equal(await button("Открыть отложенные сообщения").count(), 0);
  await open();
  await composer.getByText("Не удалось подтвердить отложенную отправку. Черновик сохранён.", { exact:true }).waitFor();
  await actualDraft("Черновик отложенного сообщения");
  await openOptions(ru);
  assert.equal(await button(ru.schedule).isDisabled(), true);
  assert.equal(await button(ru.send).isDisabled(), true);
  await field.press("Enter");
  await button("Проверить очередь отправки").click();
  assert.equal((await scheduledCalls()).length, 3);

  for (const flag of ["noScheduleSurface", "noScheduleCap"]) {
    await page.goto(new URL("?schedule&" + flag, base).href);
    await open();
    await field.fill("Older account can still send");
    await openOptions(en);
    assert.equal(await button(en.schedule).count(), 0);
    await page.keyboard.press("Escape");
    await button(en.send).click();
    await actualDraft("");
    assert.deepEqual(await scheduledCalls(), [{ thread:scope, text:"Older account can still send" }]);
  }
  assert.deepEqual(errors, []);
  console.log("Explicit scheduled text, exact reply/date, no replay, and existing queue management passed Chromium.");
} finally {
  await browser?.close();
  await server.close();
}
