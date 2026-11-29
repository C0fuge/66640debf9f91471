// With playwright-core available, run from app/ui: node tests/browser/actions.mjs.
// Uses the real App/ThreadPane/dialog/Composer and synthetic in-memory CoreClient.
import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { createRequire } from "node:module";
import { join, resolve } from "node:path";
import { createServer } from "vite";
const { chromium } = createRequire(import.meta.url)("playwright-core");
const server = await createServer({ server: { host: "127.0.0.1", port: 53175, strictPort: false, open: false } });
let browser;
let page;
const screenshotDir = process.env.CH_SCREENSHOT_DIR ? resolve(process.env.CH_SCREENSHOT_DIR) : null;
try {
  await server.listen();
  browser = await chromium.launch({ executablePath: process.env.CH_CHROMIUM, headless: true });
  page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  const errors = [];
  page.on("pageerror", error => errors.push(error.name + ": " + error.message));
  await page.route("**/src/main.tsx", route => route.fulfill({ contentType: "text/javascript", body: 'import "/tests/browser/actionFixture.tsx";' }));
  await page.goto(server.resolvedUrls.local[0]);
  const button = name => page.getByRole("button", { name, exact: true });
  const dialog = page.getByRole("dialog");
  const outgoing = () => page.getByRole("article", { name: "You", exact: true }).filter({ hasText: "Alpha" });
  const incoming = () => page.getByRole("article", { name: "Fixture sender", exact: true });
  const calls = () => page.evaluate(() => window.actionFixture.calls());
  await page.getByRole("button").filter({ hasText: "Alpha chat" }).click();
  const composer = page.getByRole("textbox", { name: "Message", exact: true });
  await composer.fill("Alpha draft stays");
  const leftEdges = await page.locator(".thread-bubble").evaluateAll(bubbles => bubbles.map(bubble => bubble.getBoundingClientRect().left));
  assert.equal(new Set(leftEdges.map(left => Math.round(left))).size, 1, "incoming and outgoing messages stay left aligned");
  await outgoing().getByRole("button", { name: "Edit", exact: true }).click();
  await page.getByRole("textbox", { name: "Message text", exact: true }).fill("Alpha replacement 😀");
  if (screenshotDir) {
    await mkdir(screenshotDir, { recursive: true });
    await page.screenshot({ path: join(screenshotDir, "message-action-edit.png"), fullPage: true });
  }
  await dialog.getByRole("button", { name: "Edit message", exact: true }).click();
  await dialog.waitFor({ state: "hidden" });
  await page.getByText("Alpha replacement 😀", { exact: true }).waitFor();
  assert.equal(await composer.inputValue(), "Alpha draft stays");
  assert.deepEqual((await calls())[0], { method: "editText", params: { thread: { accountId: "Alpha", chatId: "chat", topicId: null }, messageId: "outgoing", text: "Alpha replacement 😀", entities: [] } });

  await outgoing().getByRole("button", { name: "Pin", exact: true }).click();
  await page.getByLabel("Pin silently", { exact: true }).check();
  await dialog.getByRole("button", { name: "Pin message", exact: true }).click();
  await dialog.waitFor({ state: "hidden" });
  await outgoing().getByRole("button", { name: "Unpin", exact: true }).click();
  await dialog.getByRole("button", { name: "Unpin message", exact: true }).click();
  await dialog.waitFor({ state: "hidden" });
  assert.equal((await calls())[1].params.silent, true);
  assert.equal((await calls())[2].method, "unpinMessage");

  const provisional = page.getByRole("article", { name: "You", exact: true }).filter({ hasText: "Provisional" });
  assert.equal(await provisional.getByRole("button", { name: "Edit", exact: true }).isDisabled(), true);
  assert.equal(await provisional.getByRole("button", { name: "Delete", exact: true }).isDisabled(), true);
  assert.equal(await incoming().getByRole("button", { name: "Edit", exact: true }).count(), 0);
  await incoming().getByRole("button", { name: "Delete", exact: true }).click();
  assert.equal(await page.getByLabel("Only me", { exact: true }).count(), 0);
  assert.equal(await dialog.getByRole("button", { name: "Delete message", exact: true }).isDisabled(), true);
  await page.keyboard.press("Escape");
  await dialog.waitFor({ state: "hidden" });
  assert.equal(await incoming().getByRole("button", { name: "Delete", exact: true }).evaluate(el => el === document.activeElement), true);

  // A pending Alpha mutation survives a programmatic account switch; its late
  // completion cannot close Beta's dialog or overwrite either composer draft.
  await page.evaluate(() => window.actionFixture.next("hold"));
  await outgoing().getByRole("button", { name: "Pin", exact: true }).click();
  await dialog.getByRole("button", { name: "Pin message", exact: true }).click();
  await page.waitForFunction(() => window.actionFixture.calls().length === 4);
  assert.equal(await dialog.getByRole("button", { name: "Applying…", exact: true }).isDisabled(), true);
  await page.evaluate(() => document.querySelector('[aria-label="Beta, Fixture, connected"]').click());
  await dialog.waitFor({ state: "hidden" });
  await page.getByRole("button").filter({ hasText: "Beta chat" }).click();
  await composer.fill("Beta draft stays");
  const betaOutgoing = page.getByRole("article", { name: "You", exact: true }).filter({ hasText: "Beta original" });
  await betaOutgoing.getByRole("button", { name: "Edit", exact: true }).click();
  await page.evaluate(() => window.actionFixture.release());
  assert.equal(await dialog.isVisible(), true);
  assert.equal(await page.getByRole("textbox", { name: "Message text", exact: true }).inputValue(), "Beta original 😀");
  await page.keyboard.press("Escape");
  assert.equal(await composer.inputValue(), "Beta draft stays");
  await button("Alpha, Fixture, connected").click();
  await page.getByRole("button").filter({ hasText: "Alpha chat" }).click();
  assert.equal(await composer.inputValue(), "Alpha draft stays");

  await page.evaluate(() => { window.actionFixture.capability("delete.for_me", true); window.actionFixture.next("unknown"); });
  await incoming().getByRole("button", { name: "Delete", exact: true }).click();
  await page.getByLabel("Only me", { exact: true }).check();
  await dialog.getByRole("button", { name: "Delete message", exact: true }).click();
  await dialog.waitFor({ state: "hidden" });
  await page.getByText(/The action may have completed/).waitFor();
  assert.equal((await page.locator("body").textContent()).includes("sensitive fixture"), false);
  assert.deepEqual((await calls())[4], { method: "deleteMessages", params: { thread: { accountId: "Alpha", chatId: "chat", topicId: "topic-1" }, messageIds: ["incoming"], revoke: false } });
  assert.equal(await outgoing().getByRole("button", { name: "Edit", exact: true }).isDisabled(), true);
  await page.evaluate(() => window.actionFixture.historyAvailable(false));
  await button("Reload before another action").click();
  await page.getByText("The connection is unavailable.", { exact: true }).waitFor();
  assert.equal(await outgoing().getByRole("button", { name: "Edit", exact: true }).isDisabled(), true);
  await page.evaluate(() => window.actionFixture.historyAvailable(true));
  await button("Reload before another action").click();
  await page.getByText("History reloaded. Review the message before choosing another action.", { exact: true }).waitFor();
  assert.equal(await incoming().count(), 0);
  assert.equal((await calls()).length, 5, "reload must not replay the deletion");
  assert.equal(await composer.inputValue(), "Alpha draft stays");
  await page.evaluate(() => window.actionFixture.capability("send.entities", false));
  await page.waitForFunction(() => [...document.querySelectorAll('.thread-message-actions button')].every(el => el.textContent !== "Edit"));
  await outgoing().getByRole("button", {name:"Reply",exact:true}).click();
  await page.getByLabel("Selected reply", {exact:true}).waitFor();
  assert.equal(await composer.inputValue(),"Alpha draft stays");
  await button("Remove reply").click();
  assert.equal(await composer.inputValue(),"Alpha draft stays");
  await outgoing().getByRole("button", {name:"Reply",exact:true}).click();
  await composer.fill("Reply body <safe> 😀");
  if(screenshotDir)await page.screenshot({path:join(screenshotDir,"message-reply-selected.png"),fullPage:true});
  await page.setViewportSize({width:390,height:844});
  await page.getByLabel("Selected reply",{exact:true}).waitFor();
  assert.equal(await composer.inputValue(),"Reply body <safe> 😀");
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1),true);
  if(screenshotDir)await page.screenshot({path:join(screenshotDir,"message-reply-selected-mobile.png"),fullPage:true});
  await page.setViewportSize({width:1280,height:900});
  await button("Send").click();
  await page.waitForFunction(()=>document.querySelector('[aria-label="Message"]').value==="");
  await page.getByText("Reply to message outgoing",{exact:true}).waitFor();
  assert.equal(await page.getByLabel("Selected reply",{exact:true}).count(),0);
  const sent=await page.evaluate(()=>window.actionFixture.sends());
  assert.equal(sent.length,1);assert.equal(sent[0].params.replyTo.messageId,"outgoing");
  assert.equal("preview" in sent[0].params.replyTo,false);
  await outgoing().getByRole("button", {name:"Reply",exact:true}).click();
  await composer.fill("Uncertain reply stays");
  await page.evaluate(()=>window.actionFixture.next("unknown"));
  await button("Send").click();
  await page.getByText(/Your send may have been accepted/).waitFor();
  assert.equal(await composer.inputValue(),"Uncertain reply stays");
  assert.equal(await page.getByLabel("Selected reply",{exact:true}).count(),1);
  assert.equal((await page.evaluate(()=>window.actionFixture.sends())).length,2);

  // A read-only pinned collection never consumes a text/reply draft, nor reuses
  // a late page in another account or an observably replaced account run.
  const pins = () => page.getByRole("dialog", {name:"Pinned messages",exact:true});
  const pinCalls = () => page.evaluate(()=>window.actionFixture.pinnedCalls());
  const firstPin = account => `${account} pinned <script> & literal 😀`;
  const pinHeader = () => button("Pinned messages");
  assert.equal(await pinHeader().count(),0,"a missing capability hides the collection");
  await page.evaluate(()=>window.actionFixture.capability("pins.list",true));
  await pinHeader().click();
  await pins().getByText(firstPin("Alpha"),{exact:true}).waitFor();
  assert.deepEqual((await pinCalls())[0],{method:"listPinnedMessages",params:{thread:{accountId:"Alpha",chatId:"chat",topicId:null},limit:32,cursor:null}});
  assert.equal(await pins().locator("script").count(),0);
  assert.equal(await pins().getByText("No pinned messages were returned.",{exact:true}).count(),0);
  if(screenshotDir)await page.screenshot({path:join(screenshotDir,"pinned-message-previews.png"),fullPage:true});
  await page.setViewportSize({width:390,height:844});
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1),true);
  const fits = await pins().evaluate(element=>element.scrollWidth<=element.clientWidth+1);
  assert.equal(fits,true,"the panel and its action row fit on mobile");
  if(screenshotDir)await page.screenshot({path:join(screenshotDir,"pinned-message-previews-mobile.png"),fullPage:true});
  await page.setViewportSize({width:1280,height:900});
  await pins().getByRole("button",{name:"Load more pinned messages",exact:true}).click();
  await pins().getByText("report <pin>.txt",{exact:true}).waitFor();
  assert.equal(await pins().getByRole("button",{name:"Load more pinned messages",exact:true}).count(),0);
  const firstCursor=(await pinCalls())[1].params.cursor;
  assert.equal(typeof firstCursor,"string");
  await pins().getByRole("button",{name:"Refresh pinned messages",exact:true}).click();
  await pins().getByText(firstPin("Alpha"),{exact:true}).waitFor();
  await pins().getByText("report <pin>.txt",{exact:true}).waitFor({state:"hidden"});
  await page.evaluate(()=>window.actionFixture.nextPinned("error"));
  await pins().getByRole("button",{name:"Refresh pinned messages",exact:true}).click();
  await pins().getByText(/Refresh pinned messages before loading more/).waitFor();
  assert.equal(await pins().getByRole("button",{name:"Load more pinned messages",exact:true}).isDisabled(),true);
  assert.equal((await page.locator("body").textContent()).includes("sensitive pinned"),false);
  await pins().getByRole("button",{name:"Refresh pinned messages",exact:true}).click();
  await pins().getByRole("button",{name:"Load more pinned messages",exact:true}).waitFor();
  await page.waitForFunction(()=>[...document.querySelectorAll('.pinned-panel button')].some(element=>element.textContent==="Load more pinned messages"&&!element.disabled));
  await page.evaluate(()=>window.actionFixture.nextPinned("hold"));
  const beforeHold=(await pinCalls()).length;
  await pins().getByRole("button",{name:"Refresh pinned messages",exact:true}).click();
  await page.waitForFunction(count=>window.actionFixture.pinnedCalls().length===count,beforeHold+1);
  await page.evaluate(()=>document.querySelector('[aria-label="Beta, Fixture, connected"]').click());
  await pins().waitFor({state:"hidden"});
  await page.getByRole("button").filter({hasText:"Beta chat"}).click();
  await pinHeader().click();
  await pins().getByText(firstPin("Beta"),{exact:true}).waitFor();
  await page.evaluate(()=>window.actionFixture.releasePinned());
  assert.equal(await pins().getByText(firstPin("Alpha"),{exact:true}).count(),0);
  assert.equal(await pins().getByText(firstPin("Beta"),{exact:true}).count(),1);

  await page.evaluate(()=>window.actionFixture.nextPinned("hold"));
  const beforeRunChange=(await pinCalls()).length;
  await pins().getByRole("button",{name:"Refresh pinned messages",exact:true}).click();
  await page.waitForFunction(count=>window.actionFixture.pinnedCalls().length===count,beforeRunChange+1);
  await page.evaluate(()=>window.actionFixture.accountPhase("Beta","stopped"));
  await pins().getByText("The account changed. Refresh pinned messages.",{exact:true}).waitFor();
  assert.equal(await pins().getByRole("listitem").count(),0);
  assert.equal(await pins().getByRole("button",{name:"Refresh pinned messages",exact:true}).isDisabled(),true);
  await page.evaluate(()=>window.actionFixture.accountPhase("Beta","running"));
  await page.waitForFunction(()=>[...document.querySelectorAll('.pinned-panel button')].some(element=>element.textContent==="Refresh pinned messages"&&!element.disabled));
  await page.evaluate(()=>window.actionFixture.releasePinned());
  assert.equal(await pins().getByRole("listitem").count(),0);
  assert.equal(await pins().getByText("No pinned messages were returned.",{exact:true}).count(),0);
  await pins().getByRole("button",{name:"Refresh pinned messages",exact:true}).click();
  await pins().getByText(firstPin("Beta"),{exact:true}).waitFor();
  await page.evaluate(()=>window.actionFixture.capability("pins.list",false));
  await pins().getByText("The account changed. Refresh pinned messages.",{exact:true}).waitFor();
  assert.equal(await pins().getByRole("listitem").count(),0);
  await pins().getByRole("button",{name:"Close panel",exact:true}).click();
  assert.equal(await composer.inputValue(),"Beta draft stays");
  assert.equal(await pinHeader().count(),0);

  await page.evaluate(()=>{window.actionFixture.capability("pins.list",true);window.actionFixture.nextPinned("foreign");});
  await pinHeader().click();
  await pins().getByText(/Refresh pinned messages before loading more/).waitFor();
  assert.equal(await pins().getByText("No pinned messages were returned.",{exact:true}).count(),0);
  await page.evaluate(()=>window.actionFixture.nextPinned("empty"));
  await pins().getByRole("button",{name:"Refresh pinned messages",exact:true}).click();
  await pins().getByText("No pinned messages were returned.",{exact:true}).waitFor();
  await pins().getByRole("button",{name:"Close panel",exact:true}).click();

  const secretName="secret <spoiler>.txt";
  const revealPin=()=>pins().getByRole("button",{name:"Reveal attachment details",exact:true});
  await page.evaluate(name=>window.actionFixture.pinnedAttachment("Beta",name,true),secretName);
  await pinHeader().click();
  await revealPin().waitFor();
  assert.equal(await pins().getByText(secretName,{exact:true}).count(),0,"spoiler filenames are absent until explicit reveal");
  assert.equal(await pins().getByText(firstPin("Beta"),{exact:true}).count(),1,"ordinary captions remain readable");
  assert.equal(await pins().getByRole("button",{name:/Download|Save/}).count(),0,"revealing metadata adds no media IO action");
  if(screenshotDir)await page.screenshot({path:join(screenshotDir,"pinned-spoiler-hidden.png"),fullPage:true});
  await revealPin().click();
  await pins().getByText(secretName,{exact:true}).waitFor();
  // The ID and name stay identical; changed attachment metadata still resets reveal.
  await page.evaluate(name=>window.actionFixture.pinnedAttachment("Beta",name,true,"8"),secretName);
  await pins().getByRole("button",{name:"Refresh pinned messages",exact:true}).click();
  await revealPin().waitFor();
  assert.equal(await pins().getByText(secretName,{exact:true}).count(),0);
  await revealPin().click();
  await pins().getByText(secretName,{exact:true}).waitFor();
  await page.evaluate(name=>window.actionFixture.pinnedAttachment("Beta",name,false,"8"),secretName);
  await pins().getByRole("button",{name:"Refresh pinned messages",exact:true}).click();
  await page.waitForFunction(name=>[...document.querySelectorAll('.pinned-preview-list p')]
    .some(element=>element.textContent?.trim()===name&&!element.hasAttribute("tabindex")),secretName);
  await page.evaluate(name=>window.actionFixture.pinnedAttachment("Beta",name,true,"8"),secretName);
  await pins().getByRole("button",{name:"Refresh pinned messages",exact:true}).click();
  await revealPin().waitFor();
  assert.equal(await pins().getByText(secretName,{exact:true}).count(),0,"restoring spoiler status hides previously revealed details");
  await revealPin().click();
  await pins().getByRole("button",{name:"Close panel",exact:true}).click();
  await pinHeader().click();
  await revealPin().waitFor();
  assert.equal(await pins().getByText(secretName,{exact:true}).count(),0,"closing and reopening does not retain a reveal");
  await revealPin().click();
  await page.evaluate(()=>window.actionFixture.accountPhase("Beta","stopped"));
  await pins().getByText("The account changed. Refresh pinned messages.",{exact:true}).waitFor();
  assert.equal(await pins().getByText(secretName,{exact:true}).count(),0);
  await page.evaluate(()=>window.actionFixture.accountPhase("Beta","running"));
  await page.waitForFunction(()=>[...document.querySelectorAll('.pinned-panel button')]
    .some(element=>element.textContent==="Refresh pinned messages"&&!element.disabled));
  await pins().getByRole("button",{name:"Refresh pinned messages",exact:true}).click();
  await revealPin().waitFor();
  assert.equal(await pins().getByText(secretName,{exact:true}).count(),0,"run invalidation resets revealed metadata");
  await pins().getByRole("button",{name:"Close panel",exact:true}).click();
  await button("Alpha, Fixture, connected").click();
  await page.getByRole("button").filter({hasText:"Alpha chat"}).click();
  assert.equal(await composer.inputValue(),"Uncertain reply stays");
  assert.equal((await calls()).length,5,"pinned previews do not mutate messages");
  assert.equal((await page.evaluate(()=>window.actionFixture.sends())).length,2,"pinned previews do not submit text");
  assert.deepEqual(errors, []);
  console.log("Message actions passed Chromium checks.");
} catch (error) {
  if (page && screenshotDir) {
    await mkdir(screenshotDir, { recursive: true })
      .then(() => page.screenshot({ path: join(screenshotDir, "message-actions-failure.png"), fullPage: true }))
      .catch(() => {});
  }
  throw error;
} finally {
  await browser?.close();
  await server.close();
}
