import assert from "node:assert/strict";
import { join } from "node:path";
import { clickVisibleMessageAction } from "./visibleSender.mjs";
import { messageItem, messageTrigger } from "./messageMenu.mjs";

// Synthetic App DTO/History source coverage. Actual Telegram attestation and
// native/App lifetime/storage fences are verified by their independent gates.
export async function checkMessageExtras({page,screenshotDir,chooseTopic}){
  const button=name=>page.getByRole("button",{name,exact:true}),panel=()=>page.locator('.message-extras-panel'),list=()=>panel().locator('.message-reader-list > li');
  const composer=page.locator('.composer-form textarea'),caption=()=>page.locator('.composer-file-review textarea'),scope={accountId:"Alpha",chatId:"chat",topicId:"forum-remote"};
  const preferences=await page.evaluate(()=>structuredClone(window.actionFixture.preferences().preferences));
  const readerCalls=()=>page.evaluate(()=>window.actionFixture.messageReaderCalls()),translationCalls=()=>page.evaluate(()=>window.actionFixture.translationCalls());
  const readerButton=()=>panel().getByRole("button",{name:/^(Read readers|Refresh readers)$/}),translationButton=()=>panel().getByRole("button",{name:/^(Read translation|Refresh translation)$/});
  const ready=()=>page.waitForFunction(()=>{const element=document.querySelector('.composer-form textarea');return element&&!element.disabled;});
  async function files(){const disclosure=page.locator('.composer-files .composer-disclosure');if(await disclosure.getAttribute('aria-expanded')!=="true")await disclosure.click();await caption().waitFor();}
  const snapshot=()=>page.evaluate(()=>({draft:document.querySelector('.composer-form textarea').value,caption:document.querySelector('.composer-file-review textarea').value,
    heading:document.querySelector('.thread-heading h2').textContent,reply:document.querySelector('.composer-reply')?.textContent??null,outbox:document.querySelectorAll('.composer-outbox-list > li').length,
    warning:document.querySelector('.composer-warning')?.textContent??null,sends:window.actionFixture.sends().length,mutations:window.actionFixture.calls().length,profiles:window.actionFixture.profileCalls().length}));
  async function open(kind){await ready();await clickVisibleMessageAction(page,kind==="readers"?"Check readers":"Translate message");await panel().getByRole("heading",{name:kind==="readers"?"Message readers":"Translation from the messenger",exact:true}).waitFor();}
  async function close(){await panel().getByRole("button",{name:/^(Close message read|Закрыть просмотр сообщения)$/,exact:true}).click();await panel().waitFor({state:"hidden"});}
  async function readReaders(mode="normal"){
    await page.evaluate(mode=>window.actionFixture.nextReaderRead(mode),mode);await readerButton().click();
    if(mode==="normal")await panel().getByText("Literal <reader> 😀",{exact:true}).waitFor();
    else if(mode==="many")await panel().getByText("Observed reader 31",{exact:true}).waitFor();
    else if(mode==="empty")await panel().getByText("No readers were returned.",{exact:true}).waitFor();
    else await panel().getByText(mode==="error"?"This account does not support this action.":"The core could not complete the request.",{exact:true}).waitFor();
  }
  async function readTranslation(mode="normal"){
    await page.evaluate(mode=>window.actionFixture.nextTranslationRead(mode),mode);await translationButton().click();
    if(mode==="normal"||mode==="sourceTag")await panel().getByRole("button",{name:"Reveal spoiler",exact:true}).waitFor();
    else if(mode==="plain")await panel().getByText("A😀B <translated> & literal",{exact:true}).waitFor();
    else if(mode==="empty")await panel().getByText("The messenger returned an empty translation.",{exact:true}).waitFor();
    else await panel().getByText(mode==="error"?"This account does not support this action.":"The core could not complete the request.",{exact:true}).waitFor();
  }
  async function reachable(control){await control.scrollIntoViewIfNeeded();await control.focus();assert.equal(await control.evaluate(element=>{
    const box=element.getBoundingClientRect(),hit=document.elementFromPoint(box.x+box.width/2,box.y+box.height/2);
    return !element.disabled&&document.activeElement===element&&(hit===element||element.contains(hit));
  }),true,"real modal control accepts keyboard and pointer after ordinary scrolling");}
  await messageTrigger(page.locator(".thread-bubble").filter({ has: page.locator(".thread-action-trigger:enabled") }).last()).click();
  assert.equal(await messageItem(page, "Check readers").count(), 0);
  assert.equal(await messageItem(page, "Translate message").count(), 0);
  await page.keyboard.press("Escape");
  await page.evaluate(()=>window.actionFixture.messageExtras(true));await chooseTopic("Alpha Remote <topic>");await ready();await files();
  const initialDraft=await composer.inputValue(),initialCaption=await caption().inputValue();await page.evaluate(scope=>window.actionFixture.crowdedComposer(scope,true),scope);
  await page.waitForFunction(()=>document.querySelectorAll('.composer-outbox-list > li').length===12);const original=await snapshot();let changedSource=null;
  try{
    const beforeReaders=(await readerCalls()).length;await open("readers");assert.equal((await readerCalls()).length,beforeReaders,"opening is not an automatic query");await readReaders();
    const call=(await readerCalls()).at(-1);assert.equal(call.params.thread.topicId,"forum-remote");assert.equal(call.params.selection.ownerContext.accountId,"Alpha");assert.match(call.params.selection.rowKey,/^[1-9]\d*$/);
    assert.equal(await list().count(),2);await panel().getByText("Name unavailable",{exact:true}).waitFor();await panel().getByText("Read time unavailable",{exact:true}).waitFor();
    assert.equal((await panel().textContent()).includes("9007199254740993"),false);assert.equal(await list().getByRole("button").count(),0);assert.equal(await panel().locator('script,img,a').count(),0);
    if(screenshotDir)await page.screenshot({path:join(screenshotDir,"message-readers-desktop.png"),fullPage:true});
    await readReaders("many");assert.equal(await list().count(),32);const localCount=(await readerCalls()).length;
    await panel().getByRole("button",{name:"Show more observed readers",exact:true}).click();await panel().getByText("Observed reader 63",{exact:true}).waitFor();assert.equal(await list().count(),64);
    await panel().getByRole("button",{name:"Show more observed readers",exact:true}).click();await panel().getByText("Observed reader 69",{exact:true}).waitFor();assert.equal(await list().count(),70);assert.equal((await readerCalls()).length,localCount);
    assert.equal(await panel().getByRole("button",{name:"Show more observed readers",exact:true}).count(),0);
    for(const mode of ["empty","duplicate","foreign","malformed","error"]){await readReaders(mode);assert.equal(await list().count(),0);assert.equal(await panel().getByText("No readers were returned.",{exact:true}).count(),mode==="empty"?1:0);}
    assert.equal(await panel().getByRole("button",{name:/retry|profile|open|download/i}).count(),0);await close();
    const beforeTranslation=(await translationCalls()).length;await open("translation");const language=panel().getByRole("textbox",{name:"Target language code",exact:true});assert.equal(await language.inputValue(),"");
    assert.equal((await translationCalls()).length,beforeTranslation);for(const invalid of ["ru-RU","RU","eng"]){await language.fill(invalid);assert.equal(await language.inputValue(),invalid);assert.equal(await translationButton().isDisabled(),true);}
    assert.equal((await translationCalls()).length,beforeTranslation);await language.fill("ru");await readTranslation();
    assert.equal((await translationCalls()).at(-1).params.toLanguage,"ru");assert.equal(await panel().locator('script,img,a').count(),0);assert.equal(await panel().getByText("Observed source language",{exact:false}).count(),0);
    const translated=panel().getByRole("region",{name:"Translated text",exact:true});assert.match(await translated.textContent(),/<translated>/);assert.equal(await translated.locator('translated').count(),0);
    if(screenshotDir)await page.screenshot({path:join(screenshotDir,"message-translation-spoiler-desktop.png"),fullPage:true});
    await panel().getByRole("button",{name:"Reveal spoiler",exact:true}).click();assert.equal(await panel().getByRole("button",{name:"Reveal spoiler",exact:true}).count(),0);
    await readTranslation();assert.equal(await panel().getByRole("button",{name:"Reveal spoiler",exact:true}).count(),1,"identical refresh creates a fresh spoiler disclosure");
    await readTranslation("sourceTag");await panel().getByText("pt-BR",{exact:true}).waitFor();
    for(const mode of ["empty","plain","foreign","malformed","split","zero","crossing","deep","error"]){await readTranslation(mode);
      if(!["plain","empty"].includes(mode)){assert.equal(await panel().locator('.message-translation-result').count(),0);assert.equal((await panel().textContent()).includes("private translation spoiler"),false);}
      assert.equal((await panel().textContent()).includes("private translation error"),false);
    }
    // Editing a literal target invalidates adoption without releasing its real lane.
    await page.evaluate(()=>window.actionFixture.nextTranslationRead("hold"));const heldTranslations=(await translationCalls()).length;await translationButton().click();
    await page.waitForFunction(count=>window.actionFixture.translationCalls().length===count+1,heldTranslations);await language.fill("en");assert.equal(await translationButton().isDisabled(),true);
    await page.evaluate(()=>window.actionFixture.releaseTranslationRead());await page.waitForFunction(()=>[...document.querySelectorAll('.message-extras-panel button')].some(control=>control.textContent==='Read translation'&&!control.disabled));
    assert.equal(await panel().locator('.message-translation-result').count(),0);assert.equal((await translationCalls()).length,heldTranslations+1);await readTranslation("plain");assert.equal((await translationCalls()).at(-1).params.toLanguage,"en");
    // Literal source text change prevents a held result from returning to this panel.
    await page.evaluate(()=>window.actionFixture.nextTranslationRead("hold"));const sourceRead=(await translationCalls()).length;await translationButton().click();
    await page.waitForFunction(count=>window.actionFixture.translationCalls().length===count+1,sourceRead);changedSource=(await translationCalls()).at(-1).params.selection.messageId;
    await page.evaluate(messageId=>window.actionFixture.extraSourceEdit("Alpha",messageId),changedSource);await panel().getByText("The message source changed. Close and open this read again.",{exact:true}).waitFor();
    await page.evaluate(()=>window.actionFixture.releaseTranslationRead());await panel().getByText("Reading translation…",{exact:true}).waitFor({state:"hidden"});assert.equal(await panel().locator('.message-translation-result').count(),0);await close();
    await page.evaluate(messageId=>window.actionFixture.extraSourceEdit("Alpha",messageId,true),changedSource);changedSource=null;await ready();
    // Actual pending admission persists across account/component replacement.
    await open("readers");await page.evaluate(()=>window.actionFixture.nextReaderRead("hold"));const heldReaders=(await readerCalls()).length;await readerButton().click();
    await page.waitForFunction(count=>window.actionFixture.messageReaderCalls().length===count+1,heldReaders);await close();await button("Beta, Fixture, connected").click();await button("Alpha, Fixture, connected").click();
    await page.getByRole("button").filter({hasText:"Alpha chat"}).click();await chooseTopic("Alpha Remote <topic>");await ready();await files();await open("readers");assert.equal(await readerButton().isDisabled(),true);
    await page.evaluate(()=>window.actionFixture.releaseReaderRead());await page.waitForFunction(()=>[...document.querySelectorAll('.message-extras-panel button')].some(control=>control.textContent==='Read readers'&&!control.disabled));
    assert.equal(await list().count(),0);assert.equal((await readerCalls()).length,heldReaders+1);await readReaders();await close();
    // Watch installation, including rejection, is required before any read.
    const watchedCalls=(await readerCalls()).length;await page.evaluate(()=>window.actionFixture.subscriptionMode("hold"));await open("readers");await panel().getByText("Watching account changes…",{exact:true}).waitFor();assert.equal(await readerButton().isDisabled(),true);
    assert.equal((await readerCalls()).length,watchedCalls);await close();await page.evaluate(()=>window.actionFixture.releaseSubscriptions());
    await page.evaluate(()=>window.actionFixture.subscriptionMode("error"));await open("readers");await panel().getByText("Could not watch the message source. Close and reopen this read.",{exact:true}).waitFor();assert.equal(await readerButton().isDisabled(),true);
    assert.equal((await readerCalls()).length,watchedCalls);await close();await page.evaluate(()=>window.actionFixture.subscriptionMode("normal"));
    await open("translation");await panel().getByRole("textbox",{name:"Target language code",exact:true}).fill("ru");await readTranslation();const localeCalls=(await translationCalls()).length;
    await page.evaluate(()=>window.actionFixture.externalPreferences({locale:"ru"}));await page.setViewportSize({width:375,height:667});await panel().getByRole("heading",{name:"Перевод из мессенджера",exact:true}).waitFor();
    assert.equal((await translationCalls()).length,localeCalls);assert.equal(await panel().getByRole("textbox",{name:"Код языка перевода",exact:true}).inputValue(),"ru");
    const reveal=panel().getByRole("button",{name:"Показать спойлер",exact:true});await reachable(reveal);await page.keyboard.press("Enter");
    const ruRefresh=panel().getByRole("button",{name:"Обновить перевод",exact:true});await reachable(ruRefresh);await page.keyboard.press("Enter");await panel().getByRole("button",{name:"Показать спойлер",exact:true}).waitFor();
    assert.equal((await translationCalls()).length,localeCalls+1);assert.equal(await panel().evaluate(element=>element.scrollWidth<=element.clientWidth+1),true);
    const ruClose=panel().getByRole("button",{name:"Закрыть просмотр сообщения",exact:true});await reachable(ruClose);if(screenshotDir)await page.screenshot({path:join(screenshotDir,"message-translation-russian-375.png"),fullPage:true});await page.keyboard.press("Escape");await panel().waitFor({state:"hidden"});
    await page.evaluate(()=>window.actionFixture.externalPreferences({locale:"en"}));await page.setViewportSize({width:1280,height:900});await ready();assert.deepEqual(await snapshot(),original);
  }finally{
    if(await panel().count())await close();await page.evaluate(({scope,preferences,changedSource})=>{
      window.actionFixture.releaseReaderRead();window.actionFixture.releaseTranslationRead();window.actionFixture.releaseSubscriptions();window.actionFixture.subscriptionMode("normal");
      if(changedSource)window.actionFixture.extraSourceEdit("Alpha",changedSource,true);window.actionFixture.crowdedComposer(scope,false);window.actionFixture.messageExtras(false);window.actionFixture.externalPreferences(preferences);
    },{scope,preferences,changedSource});await page.setViewportSize({width:1280,height:900});await ready();
  }
  assert.equal(await composer.inputValue(),initialDraft);assert.equal(await caption().inputValue(),initialCaption);
}
