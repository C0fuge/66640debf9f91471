import { chooseAccountAction } from "./accountActions.mjs";
import assert from "node:assert/strict";
import { join } from "node:path";
import { clickVisibleSenderProfile } from "./visibleSender.mjs";

// Synthetic transport/proof UX only. Actual native resolution/cooldown/ACK and
// original-owner job lifetime are verified by separate App/plugin cloud tests.
export async function checkContactManagement({page,screenshotDir,chooseTopic}){
  const button=name=>page.getByRole("button",{name,exact:true}),panel=()=>page.locator('.contact-lookup-panel'),profile=()=>page.locator('.profile-card');
  const composer=page.locator('.composer-form textarea'),caption=()=>page.locator('.composer-file-review textarea'),scope={accountId:"Alpha",chatId:"chat",topicId:"forum-remote"};
  const preferences=await page.evaluate(()=>structuredClone(window.actionFixture.preferences().preferences));
  const reads=()=>page.evaluate(()=>window.actionFixture.lookupCalls().length),writes=()=>page.evaluate(()=>window.actionFixture.contactCalls());
  const composerReady=()=>page.waitForFunction(()=>{const element=document.querySelector('.composer-form textarea');return element&&!element.disabled;});
  async function files(){const disclosure=page.locator('.composer-files .composer-disclosure');if(await disclosure.getAttribute('aria-expanded')!=="true")await disclosure.click();await caption().waitFor();}
  const snapshot=()=>page.evaluate(()=>({draft:document.querySelector('.composer-form textarea').value,caption:document.querySelector('.composer-file-review textarea').value,
    heading:document.querySelector('.thread-heading h2').textContent,reply:document.querySelector('.composer-reply')?.textContent??null,
    outbox:document.querySelectorAll('.composer-outbox-list > li').length,warning:document.querySelector('.composer-warning')?.textContent??null,
    sends:window.actionFixture.sends().length,mutations:window.actionFixture.calls().length}));
  const ready=()=>page.waitForFunction(()=>{const control=document.querySelector('.contact-lookup-form button[type=submit]');return control&&!control.disabled;});
  async function open(){await chooseAccountAction(page, "Find a user or chat");await ready();}
  const close=()=>panel().getByRole("button",{name:"Close lookup",exact:true}).click();
  async function lookup(mode="normal",value="@active_alias"){
    await page.evaluate(mode=>window.actionFixture.nextLookup(mode),mode);await panel().getByRole("textbox",{name:"Lookup value",exact:true}).fill(value);
    await panel().getByRole("button",{name:"Find",exact:true}).click();await ready();
  }
  const result=()=>panel().getByRole("region",{name:"Lookup result",exact:true}),actions=()=>panel().getByRole("region",{name:"Contact actions",exact:true});
  const confirmation=()=>page.getByRole("group",{name:"Confirm contact change",exact:true});
  async function changedField(container,field,value){await container.getByRole("combobox",{name:field+" intent",exact:true}).selectOption("set");await container.getByRole("textbox",{name:"New "+field,exact:true}).fill(value);}
  async function confirm(){await confirmation().getByRole("button",{name:"Confirm contact change",exact:true}).click();}
  async function reachable(control){await control.scrollIntoViewIfNeeded();await control.focus();assert.equal(await control.evaluate(element=>{
    const box=element.getBoundingClientRect(),hit=document.elementFromPoint(box.x+box.width/2,box.y+box.height/2);
    return !element.disabled&&document.activeElement===element&&(hit===element||element.contains(hit));}),true,"contact control accepts real focus/pointer after ordinary scrolling");}
  await page.evaluate(()=>window.actionFixture.contactManagement(true));await chooseTopic("Alpha Remote <topic>");await composerReady();await files();
  const originalDraft=await composer.inputValue(),originalCaption=await caption().inputValue();await page.evaluate(scope=>window.actionFixture.crowdedComposer(scope,true),scope);
  await page.waitForFunction(()=>document.querySelectorAll('.composer-outbox-list > li').length===12);const original=await snapshot();
  try{
    const before=await reads();await open();assert.equal(await reads(),before,"opening does not resolve or import anything");await lookup();
    await result().getByRole("heading",{name:"Alpha native <contact>",exact:true}).waitFor();assert.equal(await result().locator('script,img').count(),0);
    assert.equal(await panel().getByRole("textbox",{name:"Lookup value",exact:true}).inputValue(),"");assert.equal(await result().getByText("primary_alias",{exact:true}).count(),1,"native primary alias may differ from query");
    const beforeAdd=(await writes()).length;await actions().getByRole("button",{name:"Add contact",exact:true}).click();
    assert.deepEqual(await actions().getByRole("combobox").evaluateAll(elements=>elements.map(element=>element.value)),["preserve","preserve","preserve"]);
    await actions().getByRole("button",{name:"Review contact change",exact:true}).click();await confirmation().getByRole("button",{name:"Cancel",exact:true}).click();assert.equal((await writes()).length,beforeAdd);
    await changedField(actions(),"First name","Literal <new contact>");await actions().getByRole("button",{name:"Review contact change",exact:true}).click();await confirm();
    await panel().getByText("Contact change confirmed. Read again for current details.",{exact:true}).waitFor();assert.equal(await reads(),before+1,"a write completion never refreshes lookup");
    const first=(await writes()).at(-1);assert.equal(first.params.contactContext.startsWith("contact-context-"),true);assert.equal(first.params.userId,"resolved-private-id");
    assert.deepEqual(first.params.change,{kind:"add",fields:{firstName:{kind:"set",value:"Literal <new contact>"},lastName:{kind:"preserve"},phone:{kind:"preserve"}}});
    const firstName=()=>result().locator('.profile-fields > div').filter({has:page.locator('dt',{hasText:/^First name$/})}).locator('dd');assert.equal(await firstName().textContent(),"Observed","requested values do not optimistically replace observed fields");
    await lookup();assert.equal(await firstName().textContent(),"Literal <new contact>");await actions().getByRole("button",{name:"Edit contact",exact:true}).click();
    await changedField(actions(),"First name","Edited literal");await actions().getByText("An unavailable existing field cannot be preserved. Supply it explicitly or cancel.",{exact:true}).waitFor();
    assert.equal(await actions().getByRole("button",{name:"Review contact change",exact:true}).isDisabled(),true);await changedField(actions(),"Phone","+70011122233");
    await actions().getByRole("button",{name:"Review contact change",exact:true}).click();assert.equal((await confirmation().textContent()).includes("+70011122233"),false,"confirmation heading/notices do not publish a phone");await confirm();
    await panel().getByText("Contact change confirmed. Read again for current details.",{exact:true}).waitFor();await lookup();
    await actions().getByRole("button",{name:"Remove contact",exact:true}).click();await confirmation().getByText("Chats and messages will stay.",{exact:true}).waitFor();await confirm();
    await panel().getByText("Contact change confirmed. Read again for current details.",{exact:true}).waitFor();assert.deepEqual((await writes()).at(-1).params.change,{kind:"remove"});
    for(const mode of ["group","empty","foreign","dual","self","unknown","deleted"]){await lookup(mode);
      if(mode==="group"){await result().getByRole("heading",{name:"Literal <native group>",exact:true}).waitFor();assert.equal(await result().getByRole("button").count(),0);}
      if(mode==="empty")await result().getByText("Not found or unavailable.",{exact:true}).waitFor();
      if(mode==="foreign"||mode==="dual")assert.equal(await result().count(),0,"malformed results never become empty success");
      if(["self","unknown","deleted"].includes(mode))assert.equal(await actions().count(),0,"only explicit known nonself proof permits a write");
    }
    const phone="+79999999999",beforePhoneWrites=(await writes()).length;await panel().getByRole("combobox",{name:"Lookup by",exact:true}).selectOption("phone");
    await page.evaluate(()=>window.actionFixture.resetPhoneWindow());await lookup("hidden",phone);assert.equal((await result().textContent()).includes(phone),false);
    assert.equal(await result().locator('.profile-fields dt').filter({hasText:/^Phone$/}).count(),0,"hidden native phone stays absent");
    assert.equal(await page.evaluate(phone=>location.href.includes(phone)||JSON.stringify(Object.entries(localStorage)).includes(phone),phone),false);
    const phoneReads=await reads();await lookup("normal",phone);assert.equal(await reads(),phoneReads,"synthetic native attempt cooldown refuses without queue or auto retry");assert.equal((await writes()).length,beforePhoneWrites);
    await close();await page.evaluate(()=>window.actionFixture.resetPhoneWindow());
    // Actual pending lookup survives close and A→B→A remount; no implicit re-read.
    await open();await page.evaluate(()=>window.actionFixture.nextLookup("hold"));await panel().getByRole("textbox",{name:"Lookup value",exact:true}).fill("held_alias");await panel().getByRole("button",{name:"Find",exact:true}).click();
    const heldReads=await reads();await close();await button("Beta, Fixture, connected").click();await open();assert.equal(await reads(),heldReads);await close();
    await button("Alpha, Fixture, connected").click();await page.getByRole("button").filter({hasText:"Alpha chat"}).click();await chooseTopic("Alpha Remote <topic>");await composerReady();await files();await chooseAccountAction(page, "Find a user or chat");
    assert.equal(await panel().getByRole("button",{name:"Find",exact:true}).isDisabled(),true);await page.evaluate(()=>window.actionFixture.releaseLookup());await ready();assert.equal(await result().count(),0);assert.equal(await reads(),heldReads);
    // An admitted contact write blocks sibling user controls until real settlement.
    await lookup();await actions().getByRole("button",{name:"Add contact",exact:true}).click();await actions().getByRole("button",{name:"Review contact change",exact:true}).click();
    await page.evaluate(()=>window.actionFixture.nextContactWrite("hold"));await confirm();const heldWrites=(await writes()).length;await close();
    await composerReady();await clickVisibleSenderProfile(page);
    await profile().getByText("A user action is still pending for this account.",{exact:true}).waitFor();assert.equal(await profile().getByRole("button",{name:"Refresh profile",exact:true}).isDisabled(),true);
    assert.equal((await writes()).length,heldWrites);await profile().getByRole("button",{name:"Close profile",exact:true}).click();await page.evaluate(()=>window.actionFixture.releaseContactWrite());
    await open();assert.equal(await result().count(),0);await lookup();await actions().getByRole("button",{name:"Remove contact",exact:true}).click();
    await page.evaluate(()=>window.actionFixture.nextContactWrite("unknown"));await confirm();await panel().getByText("The contact change may have completed. Read again before another action.",{exact:true}).waitFor();
    await panel().getByRole("region",{name:"Unconfirmed contact change",exact:true}).waitFor();assert.equal(await panel().getByRole("button",{name:/retry/i}).count(),0);
    const unknownReads=await reads();assert.equal(await actions().getByRole("button",{name:"Remove contact",exact:true}).isDisabled(),true);assert.equal(await reads(),unknownReads);
    await lookup();await actions().getByRole("button",{name:"Add contact",exact:true}).click();await actions().getByRole("button",{name:"Review contact change",exact:true}).click();
    // Locale change relabels an open immutable confirmation; keyboard/pointer at375.
    const localeCalls=(await writes()).length;await page.evaluate(()=>window.actionFixture.externalPreferences({locale:"ru"}));await page.setViewportSize({width:375,height:667});
    const ru=page.getByRole("group",{name:"Подтвердить изменение контакта",exact:true});await ru.getByText("Alpha native <contact>",{exact:true}).waitFor();
    const ruAction=ru.getByRole("button",{name:"Подтвердить изменение контакта",exact:true});await reachable(ruAction);assert.equal((await writes()).length,localeCalls);
    if(screenshotDir)await page.screenshot({path:join(screenshotDir,"contact-lookup-russian-confirm-375.png"),fullPage:true});await page.keyboard.press("Enter");
    await panel().getByText("Изменение контакта подтверждено. Прочитайте данные снова, чтобы увидеть текущее состояние.",{exact:true}).waitFor();await panel().getByRole("button",{name:"Закрыть поиск",exact:true}).click();
    await page.evaluate(()=>window.actionFixture.externalPreferences({locale:"en"}));await page.setViewportSize({width:1280,height:900});
    // Existing sender profile independently issues contact authority; own stays read-only.
    await composerReady();await clickVisibleSenderProfile(page);await profile().getByRole("button",{name:"Remove contact",exact:true}).waitFor();await profile().getByRole("button",{name:"Remove contact",exact:true}).click();
    await confirmation().getByText("Chats and messages will stay.",{exact:true}).waitFor();await confirmation().getByRole("button",{name:"Cancel",exact:true}).click();
    if(screenshotDir)await page.screenshot({path:join(screenshotDir,"contact-sender-profile.png"),fullPage:true});await profile().getByRole("button",{name:"Close profile",exact:true}).click();
    await button("My profile").click();await profile().getByRole("heading",{name:"Alpha owner <profile>",exact:true}).waitFor();assert.equal(await profile().locator('.contact-actions').count(),0);await profile().getByRole("button",{name:"Close profile",exact:true}).click();
    // Delayed/rejected watch is read-only, even on explicit submission.
    const watchedReads=await reads();await page.evaluate(()=>window.actionFixture.subscriptionMode("hold"));await chooseAccountAction(page, "Find a user or chat");assert.equal(await panel().getByRole("button",{name:"Find",exact:true}).isDisabled(),true);await close();await page.evaluate(()=>window.actionFixture.releaseSubscriptions());
    await page.evaluate(()=>window.actionFixture.subscriptionMode("error"));await chooseAccountAction(page, "Find a user or chat");await panel().getByText("Could not watch account changes. Close and reopen lookup.",{exact:true}).waitFor();assert.equal(await reads(),watchedReads);await close();await page.evaluate(()=>window.actionFixture.subscriptionMode("normal"));
    assert.deepEqual(await snapshot(),original);
  }finally{
    if(await panel().count())await panel().getByRole("button",{name:/^(Close lookup|Закрыть поиск)$/,exact:true}).click();
    if(await profile().count())await profile().getByRole("button",{name:/^(Close profile|Закрыть профиль)$/,exact:true}).click();
    await page.evaluate(({scope,preferences})=>{window.actionFixture.releaseLookup();window.actionFixture.releaseContactWrite();window.actionFixture.releaseSubscriptions();window.actionFixture.subscriptionMode("normal");
      window.actionFixture.crowdedComposer(scope,false);window.actionFixture.contactManagement(false);window.actionFixture.externalPreferences(preferences);},{scope,preferences});
    await page.setViewportSize({width:1280,height:900});await composerReady();
  }
  assert.equal(await composer.inputValue(),originalDraft);assert.equal(await caption().inputValue(),originalCaption);
}
