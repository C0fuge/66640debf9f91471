import { openThreadActions, pressThreadAction, threadAction } from "./threadActions.mjs";
import assert from "node:assert/strict";
import { join } from "node:path";

export async function checkScheduledMessages({ page, screenshotDir, chooseTopic }) {
  const button = name => page.getByRole("button", { name, exact: true }), panel = () => page.locator('.scheduled-messages-panel');
  const localButton = name => panel().getByRole("button", { name, exact: true });
  const refresh = () => localButton("Refresh scheduled messages"), calls = () => page.evaluate(() => window.actionFixture.scheduledCalls());
  const scope = { accountId: "Alpha", chatId: "chat", topicId: "forum-remote" };
  const preferences = await page.evaluate(() => structuredClone(window.actionFixture.preferences().preferences));
  const initialHeading = await page.locator('.thread-heading h2').textContent();
  async function files() { const disclosure = page.locator('.composer-files .composer-disclosure'); if (await disclosure.getAttribute('aria-expanded') !== 'true') await disclosure.click(); await page.locator('.composer-file-review textarea').waitFor(); }
  async function open() { await pressThreadAction(page, "Scheduled"); await page.waitForFunction(() => { const element = [...document.querySelectorAll('.scheduled-messages-panel footer button')].find(row => row.textContent === "Refresh scheduled messages"); return element && !element.disabled; }); }
  async function close() { await panel().getByRole("button", { name: /^(Close scheduled messages|Закрыть отложенные сообщения)$/ }).click(); await panel().waitFor({ state: "hidden" }); }
  async function read() { await refresh().click(); await panel().getByText("Literal <scheduled> 😀", { exact: true }).waitFor(); }
  async function select() { await localButton("Select scheduled message 27").click(); }
  async function confirm() { await localButton("Confirm scheduled action").waitFor(); assert.equal(await localButton("Confirm scheduled action").evaluate(element => document.activeElement === element), true); await page.keyboard.press("Enter"); }
  async function idle() { await page.waitForFunction(() => { const element = [...document.querySelectorAll('.scheduled-messages-panel footer button')].find(row => row.textContent === "Refresh scheduled messages"); return element && !element.disabled; }); }
  const snapshot = () => page.evaluate(scope => ({ draft: window.actionFixture.composerDraft(scope), stickerIntents: window.actionFixture.stickerSendIdentities(scope.accountId),
    caption: document.querySelector('.composer-file-review textarea').value, reply: document.querySelector('.composer-reply')?.textContent ?? null,
    sends: window.actionFixture.sends().length, writes: window.actionFixture.calls().length }), scope);
  let original;
  try {
    await chooseTopic("Alpha Remote <topic>"); await files();
    await page.evaluate(scope => { window.actionFixture.scheduledEnabled(true); window.actionFixture.resetScheduled(); window.actionFixture.crowdedComposer(scope, true); }, scope);
    original = await snapshot(); const before = (await calls()).length;
    await openThreadActions(page); await threadAction(page, "Scheduled").hover(); assert.equal((await calls()).length, before);
    await open(); assert.equal((await calls()).length, before, "opening and subscribing never fetches a scheduled queue");
    assert.equal(await refresh().evaluate(element => document.activeElement === element), true);
    await panel().getByText("Whole-chat scheduled queue, including all topics.", { exact: true }).waitFor();
    await read(); assert.equal((await calls()).at(-1).params.thread.topicId, "forum-remote", "topic origin is retained while scope remains chat-wide");
    assert.equal(await panel().locator('script,img').count(), 0, "literal queue text is escaped");
    await select(); assert.equal(await panel().getByRole("textbox", { name: "Scheduled plain text", exact: true }).isDisabled(), false);
    assert.equal(await localButton("Delete scheduled message").isDisabled(), false); assert.equal(await localButton("Send scheduled message now").isDisabled(), false);
    // The fixture advertises only the genuine native scheduled and
    // scheduled.edit capabilities. Losing edit preserves list/delete/send-now.
    await page.evaluate(() => window.actionFixture.scheduledEditing(false)); await read(); await select();
    assert.equal(await panel().getByRole("textbox", { name: "Scheduled plain text", exact: true }).isDisabled(), true);
    assert.equal(await localButton("Review scheduled edit").isDisabled(), true);
    assert.equal(await localButton("Delete scheduled message").isDisabled(), false); assert.equal(await localButton("Send scheduled message now").isDisabled(), false);
    await page.evaluate(() => window.actionFixture.scheduledEditing(true)); await read();
    await localButton("Select scheduled message 28").click(); assert.equal(await localButton("Delete scheduled message").isDisabled(), true);
    await localButton("Select scheduled message 29").click();
    assert.equal(await panel().getByRole("textbox", { name: "Scheduled plain text", exact: true }).isDisabled(), true);
    assert.equal(await panel().getByLabel("Planned local date and time", { exact: true }).isDisabled(), true);
    assert.equal(await localButton("Review scheduled edit").isDisabled(), true);
    assert.equal(await localButton("Delete scheduled message").isDisabled(), false);
    await localButton("Send scheduled message now").click(); await confirm(); await idle();
    assert.equal((await calls()).at(-1).method, "sendScheduledMessageNow");
    assert.equal((await calls()).at(-1).params.selection.scheduledId, "29");
    await read();
    await select(); const text = panel().getByRole("textbox", { name: "Scheduled plain text", exact: true });
    assert.equal(await localButton("Review scheduled edit").isDisabled(), true); await text.fill(""); assert.equal(await localButton("Review scheduled edit").isDisabled(), true);
    await text.fill("Edited <literal> 😀"); await localButton("Review scheduled edit").click(); const cancelled = (await calls()).length;
    await panel().getByText(/Changing the text removes existing formatting/).waitFor();
    await page.keyboard.press("Escape"); await panel().locator('.scheduled-confirmation').waitFor({ state: "hidden" }); assert.equal((await calls()).length, cancelled);
    assert.equal(await localButton("Review scheduled edit").evaluate(element => document.activeElement === element), true);
    await localButton("Review scheduled edit").click(); await confirm(); await idle();
    let last = (await calls()).at(-1); assert.equal(last.method, "editScheduledMessage"); assert.equal(last.params.text, "Edited <literal> 😀"); assert.equal(last.params.scheduleAt, null);
    assert.equal(Object.keys(last.params).length, 4); assert.deepEqual(Object.keys(last.params.selection).sort(), ["actionContext", "scheduledId"]); assert.deepEqual(await snapshot(), original);
    await refresh().click(); await localButton("Select scheduled message 27").waitFor(); await select();
    const planned = await page.evaluate(() => { const date = new Date(Date.now() + 7200000), pad = value => String(value).padStart(2, "0"); return `${date.getFullYear()}-${pad(date.getMonth()+1)}-${pad(date.getDate())}T${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`; });
    await panel().getByLabel("Planned local date and time", { exact: true }).fill(planned); await localButton("Review scheduled edit").click();
    assert.equal(await panel().getByText(/Changing the text removes existing formatting/).count(), 0);
    await confirm(); await idle();
    last = (await calls()).at(-1); assert.equal(last.params.text, null); assert.equal(last.params.scheduleAt, String(new Date(planned).getTime()));
    await page.evaluate(() => window.actionFixture.nextScheduledWrite("lost")); await refresh().click(); await localButton("Select scheduled message 27").waitFor(); await select();
    await localButton("Send scheduled message now").click(); await confirm(); await idle();
    await panel().getByText(/The scheduled action may have completed/).waitFor();
    await page.evaluate(() => window.actionFixture.nextScheduledRead("empty")); await refresh().click(); await panel().getByText("No scheduled messages were returned.", { exact: true }).waitFor();
    await panel().getByText(/disappearance does not confirm delivery/).waitFor(); assert.equal(await panel().getByRole("button", { name: /Retry/ }).count(), 0);
    await page.evaluate(() => { window.actionFixture.resetScheduled(); window.actionFixture.nextScheduledWrite("hold"); }); await read(); await select();
    await localButton("Send scheduled message now").click(); await confirm(); await panel().getByText("Checking scheduled queue action…", { exact: true }).waitFor();
    const held = (await calls()).length; assert.equal(await refresh().isDisabled(), true); await close();
    await button("Beta, Fixture, connected").click(); await page.getByRole("button").filter({ hasText: "Beta chat" }).click();
    await button("Alpha, Fixture, connected").click(); await page.getByRole("button").filter({ hasText: "Alpha chat" }).click(); await chooseTopic("Alpha Remote <topic>"); await files();
    await pressThreadAction(page, "Scheduled"); await panel().getByText("Checking scheduled queue action…", { exact: true }).waitFor(); assert.equal(await refresh().isDisabled(), true);
    assert.equal((await calls()).length, held, "A-B-A cannot release the original held write or retry it");
    await page.evaluate(() => window.actionFixture.releaseScheduled()); await idle(); assert.equal(await localButton("Select scheduled message 27").count(), 0); await close();
    assert.deepEqual(await snapshot(), original);
    await page.evaluate(() => { window.actionFixture.resetScheduled(); window.actionFixture.nextScheduledRead("hold"); }); await open(); await refresh().click(); await close();
    await pressThreadAction(page, "Scheduled"); assert.equal(await refresh().isDisabled(), true); const heldRead = (await calls()).length;
    await page.evaluate(() => window.actionFixture.releaseScheduled()); await idle(); assert.equal((await calls()).length, heldRead); assert.equal(await localButton("Select scheduled message 27").count(), 0);
    await read(); await select(); await localButton("Delete scheduled message").click(); await confirm(); await idle();
    assert.equal((await calls()).at(-1).method, "deleteScheduledMessage"); await panel().getByText("Scheduled action confirmed. Refresh before another action.", { exact: true }).waitFor();
    await page.evaluate(() => { window.actionFixture.resetScheduled(); window.actionFixture.nextScheduledRead("malformed"); }); await refresh().click(); await idle(); assert.equal(await localButton("Select scheduled message 27").count(), 0);
    await read(); await page.evaluate(() => window.actionFixture.scheduledSourceChanged("Alpha")); assert.equal(await localButton("Select scheduled message 27").count(), 0);
    await read(); await select(); await page.evaluate(() => window.actionFixture.externalPreferences({ locale: "ru" })); await page.setViewportSize({ width: 375, height: 667 });
    await panel().getByRole("heading", { name: "Отложенные сообщения", exact: true }).waitFor();
    const ruButton = panel().getByRole("button", { name: "Отправить сейчас", exact: true }); await ruButton.scrollIntoViewIfNeeded(); await ruButton.focus();
    assert.equal(await ruButton.evaluate(element => { const rect = element.getBoundingClientRect(), hit = document.elementFromPoint(rect.x+rect.width/2, rect.y+rect.height/2); return (hit === element || element.contains(hit)) && rect.width >= 24 && rect.height >= 24; }), true);
    await page.keyboard.press("Enter"); await panel().getByRole("button", { name: "Подтвердить действие", exact: true }).waitFor(); await page.keyboard.press("Escape");
    assert.equal(await panel().evaluate(element => element.scrollWidth <= element.clientWidth + 1), true);
    if (screenshotDir) await page.screenshot({ path: join(screenshotDir, "scheduled-russian-375.png"), fullPage: true });
    await page.keyboard.press("Escape"); await panel().waitFor({ state: "hidden" });
    await page.evaluate(() => window.actionFixture.externalPreferences({ locale: "en" })); await files(); assert.deepEqual(await snapshot(), original);
  } finally {
    if (await panel().count()) await close();
    await page.evaluate(({ scope, preferences }) => { window.actionFixture.releaseScheduled(); window.actionFixture.crowdedComposer(scope, false); window.actionFixture.scheduledEnabled(false); window.actionFixture.externalPreferences(preferences); }, { scope, preferences });
    await page.setViewportSize({ width: 1280, height: 900 }); await chooseTopic(initialHeading);
  }
}
