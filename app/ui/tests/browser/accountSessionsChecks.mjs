import { chooseAccountAction } from "./accountActions.mjs";
import assert from "node:assert/strict";
import { join } from "node:path";

// Synthetic issued-context UX, not proof of real Telegram authorization IO.
export async function checkAccountSessions({page,screenshotDir,chooseTopic}){
  const button=name=>page.getByRole("button",{name,exact:true}),panel=()=>page.locator('.account-sessions-panel'),rows=()=>panel().locator('.account-sessions-list > li');
  const scope={accountId:"Alpha",chatId:"chat",topicId:"forum-remote"},composer=page.locator('.composer-form textarea'),caption=()=>page.locator('.composer-file-review textarea');
  const preferences=await page.evaluate(()=>structuredClone(window.actionFixture.preferences().preferences));
  const reads=()=>page.evaluate(()=>window.actionFixture.sessionListCalls().filter(call=>call.params.accountId==='Alpha').length),writes=()=>page.evaluate(()=>window.actionFixture.sessionTerminationCalls());
  const composerReady=()=>page.waitForFunction(()=>{const element=document.querySelector('.composer-form textarea');return element&&!element.disabled;});
  async function files(){const disclosure=page.locator('.composer-files .composer-disclosure');if(await disclosure.getAttribute('aria-expanded')!=="true")await disclosure.click();await caption().waitFor();}
  const snapshot=()=>page.evaluate(()=>({draft:document.querySelector('.composer-form textarea').value,caption:document.querySelector('.composer-file-review textarea').value,
    heading:document.querySelector('.thread-heading h2').textContent,reply:document.querySelector('.composer-reply')?.textContent??null,
    outbox:document.querySelectorAll('.composer-outbox-list > li').length,warning:document.querySelector('.composer-warning')?.textContent??null,
    sends:window.actionFixture.sends().length,mutations:window.actionFixture.calls().length}));
  const ready=()=>page.waitForFunction(()=>[...document.querySelectorAll('.account-sessions-panel button')].some(control=>control.textContent==='Refresh sessions'&&!control.disabled));
  async function open(){await chooseAccountAction(page, "Sessions");await ready();}
  const close=()=>panel().getByRole("button",{name:"Close sessions",exact:true}).click();
  async function refresh(mode="normal"){await page.evaluate(mode=>window.actionFixture.nextSessionList(mode),mode);await panel().getByRole("button",{name:"Refresh sessions",exact:true}).click();await ready();}
  const confirmation=()=>panel().getByRole("group",{name:"Confirm session termination",exact:true});
  const single=()=>rows().filter({has:page.getByRole("button",{name:"Terminate session",exact:true})}).first().getByRole("button",{name:"Terminate session",exact:true});
  async function confirm(){await confirmation().getByRole("button",{name:"Confirm termination",exact:true}).click();}
  async function reachable(control){await control.scrollIntoViewIfNeeded();await control.focus();assert.equal(await control.evaluate(element=>{
    const box=element.getBoundingClientRect(),hit=document.elementFromPoint(box.x+box.width/2,box.y+box.height/2);
    return !element.disabled&&document.activeElement===element&&(hit===element||element.contains(hit));}),true,"session control is reachable with actual keyboard focus and pointer");}
  await page.evaluate(()=>window.actionFixture.accountSessions(true));await chooseTopic("Alpha Remote <topic>");await composerReady();await files();
  const initialDraft=await composer.inputValue(),initialCaption=await caption().inputValue();await page.evaluate(scope=>window.actionFixture.crowdedComposer(scope,true),scope);
  await page.waitForFunction(()=>document.querySelectorAll('.composer-outbox-list > li').length===12);const original=await snapshot();
  try{
    const initialReads=await reads();await open();assert.equal(await reads(),initialReads+1);assert.equal(await rows().count(),2);
    const current=rows().filter({hasText:"Current session"});assert.equal(await current.count(),1);assert.equal(await current.getByRole("button").count(),0);
    assert.equal(await rows().locator('script,img,a').count(),0);await rows().getByRole("heading",{name:"Alpha native <device>",exact:true}).waitFor();
    assert.equal((await panel().textContent()).includes("sessions-context-"),false);assert.equal((await panel().textContent()).includes("-9223372036854775808"),false);
    assert.equal(await current.locator('dt').filter({hasText:/^IP address$/}).count(),0,"unknown current IP is not filled");
    await single().click();await confirmation().getByText("The current session will stay.",{exact:true}).waitFor();const beforeCancel=(await writes()).length;
    await confirmation().getByRole("button",{name:"Cancel",exact:true}).click();assert.equal((await writes()).length,beforeCancel);
    if(screenshotDir)await page.screenshot({path:join(screenshotDir,"account-sessions-desktop.png"),fullPage:true});
    const beforeSingleRead=await reads();await single().click();await confirm();await panel().getByText("Termination confirmed. Refresh for the current session list.",{exact:true}).waitFor();
    assert.equal((await writes()).at(-1).params.sessionId,"-9223372036854775808");assert.equal(await reads(),beforeSingleRead,"successful termination never lists automatically");
    assert.equal(await rows().count(),2,"success does not optimistically remove an observed row");assert.equal(await single().isDisabled(),true);
    await refresh();await panel().getByText("Only the current session was returned.",{exact:true}).waitFor();assert.equal(await rows().count(),1);
    // All-other covers real sessions added after the displayed observation.
    await page.evaluate(()=>window.actionFixture.addSyntheticSession("Alpha","9007199254740993"));await refresh();await panel().getByRole("button",{name:"Terminate all other sessions",exact:true}).click();
    await confirmation().getByText("The list may have changed. All actual other sessions will be terminated, including ones created since this list was read. The current session will stay.",{exact:true}).waitFor();
    await page.evaluate(()=>window.actionFixture.addSyntheticSession("Alpha","new-after-read"));await confirm();await panel().getByText("Termination confirmed. Refresh for the current session list.",{exact:true}).waitFor();
    const all=(await writes()).at(-1);assert.ok(Object.hasOwn(all.params,"sessionId"));assert.equal(all.params.sessionId,null);assert.deepEqual(await page.evaluate(()=>window.actionFixture.actualSessionIds("Alpha")),["0"]);
    for(const mode of ["readonly","empty","noCurrent","twoCurrent","duplicate","missing","foreign","error"]){await refresh(mode);
      if(mode==="readonly")assert.equal(await panel().getByRole("button",{name:/^Terminate/}).count(),0);
      else{assert.equal(await rows().count(),0,"invalid native snapshot is not partial/empty successful data");assert.equal(await panel().getByText("Only the current session was returned.",{exact:true}).count(),0);}
    }
    // Definite refusal and malformed/unknown outcomes consume proof without replay.
    for(const mode of ["refused","unknown","malformed"]){await page.evaluate(mode=>window.actionFixture.addSyntheticSession("Alpha","target-"+mode),mode);await refresh();
      await page.evaluate(mode=>window.actionFixture.nextSessionTermination(mode),mode);await single().click();await confirm();
      await panel().getByText(mode==="refused"?"This account does not support this action. Refresh sessions before another action.":"Sessions may have changed. Refresh before another action.",{exact:true}).waitFor();
      assert.equal(await panel().getByRole("button",{name:/retry/i}).count(),0);assert.equal(await single().isDisabled(),true);
    }
    await close();
    // Old actual A list owns its admission across A→B→A, with no late adoption/retry.
    await page.evaluate(()=>window.actionFixture.nextSessionList("hold"));await chooseAccountAction(page, "Sessions");await panel().getByText("Reading sessions…",{exact:true}).waitFor();const heldReads=await reads();await close();
    await button("Beta, Fixture, connected").click();await open();await close();await button("Alpha, Fixture, connected").click();
    await page.getByRole("button").filter({hasText:"Alpha chat"}).click();await chooseTopic("Alpha Remote <topic>");await composerReady();await files();await chooseAccountAction(page, "Sessions");
    assert.equal(await panel().getByRole("button",{name:"Refresh sessions",exact:true}).isDisabled(),true);assert.equal(await reads(),heldReads);
    await page.evaluate(()=>window.actionFixture.releaseSessionList());await ready();assert.equal(await rows().count(),0);assert.equal(await reads(),heldReads);await refresh();
    // Same-account held termination also blocks newly opened panels/read admission.
    await page.evaluate(()=>window.actionFixture.addSyntheticSession("Alpha","held-target"));await refresh();await page.evaluate(()=>window.actionFixture.nextSessionTermination("hold"));await single().click();await confirm();
    await panel().getByText("Session termination is still pending for this account.",{exact:true}).waitFor();const heldWriteCount=(await writes()).length,readCount=await reads();await close();
    await button("Beta, Fixture, connected").click();await open();await close();await button("Alpha, Fixture, connected").click();
    await page.getByRole("button").filter({hasText:"Alpha chat"}).click();await chooseTopic("Alpha Remote <topic>");await composerReady();await files();await chooseAccountAction(page, "Sessions");
    assert.equal(await panel().getByRole("button",{name:"Refresh sessions",exact:true}).isDisabled(),true);assert.equal(await reads(),readCount);
    assert.equal((await writes()).length,heldWriteCount);await page.evaluate(()=>window.actionFixture.releaseSessionTermination());await ready();assert.equal(await rows().count(),0);
    assert.equal(await panel().getByText("Termination confirmed. Refresh for the current session list.",{exact:true}).count(),0,"late old-panel receipt cannot populate replacement panel");
    assert.equal(await reads(),readCount);await refresh();
    // Locale preference changes relabel without relisting; long modal fits375×667.
    await refresh("many");await panel().getByRole("button",{name:"Terminate all other sessions",exact:true}).click();const localeReads=await reads(),localeWrites=(await writes()).length;
    await page.evaluate(()=>window.actionFixture.externalPreferences({locale:"ru"}));await page.setViewportSize({width:375,height:667});
    const ru=panel().getByRole("group",{name:"Подтверждение завершения сессий",exact:true});await ru.getByText("Завершить все другие сессии?",{exact:true}).waitFor();
    const action=ru.getByRole("button",{name:"Подтвердить завершение",exact:true});await reachable(action);assert.equal(await reads(),localeReads);assert.equal((await writes()).length,localeWrites);
    assert.equal(await panel().evaluate(element=>{const box=element.getBoundingClientRect();return box.left>=0&&box.right<=innerWidth&&box.top>=0&&box.bottom<=innerHeight;}),true);
    if(screenshotDir)await page.screenshot({path:join(screenshotDir,"account-sessions-russian-confirm-375.png"),fullPage:true});await page.keyboard.press("Enter");
    await panel().getByText("Завершение подтверждено. Обновите список сессий.",{exact:true}).waitFor();const closeRu=panel().getByRole("button",{name:"Закрыть список сессий",exact:true});await reachable(closeRu);await page.keyboard.press("Escape");
    assert.equal(await panel().count(),0);await page.evaluate(()=>window.actionFixture.externalPreferences({locale:"en"}));await page.setViewportSize({width:1280,height:900});
    // Hard invalidation discards an actual held read and requires manual refresh.
    await page.evaluate(()=>window.actionFixture.nextSessionList("hold"));await chooseAccountAction(page, "Sessions");await panel().getByText("Reading sessions…",{exact:true}).waitFor();
    await page.evaluate(()=>window.actionFixture.invalidateSessions("Alpha"));await panel().getByText("The account changed. Refresh sessions.",{exact:true}).waitFor();
    await page.evaluate(()=>window.actionFixture.releaseSessionList());await ready();assert.equal(await rows().count(),0);await close();
    const beforeWatch=await reads();await page.evaluate(()=>window.actionFixture.subscriptionMode("hold"));await chooseAccountAction(page, "Sessions");await panel().getByText("Watching account changes…",{exact:true}).waitFor();
    assert.equal(await reads(),beforeWatch);assert.equal(await panel().getByRole("button",{name:"Refresh sessions",exact:true}).isDisabled(),true);await close();await page.evaluate(()=>window.actionFixture.releaseSubscriptions());
    await page.evaluate(()=>window.actionFixture.subscriptionMode("error"));await chooseAccountAction(page, "Sessions");await panel().getByText("Could not watch account changes. Close and reopen sessions.",{exact:true}).waitFor();assert.equal(await reads(),beforeWatch);await close();await page.evaluate(()=>window.actionFixture.subscriptionMode("normal"));
    await composerReady();assert.deepEqual(await snapshot(),original);
  }finally{
    if(await panel().count())await panel().getByRole("button",{name:/^(Close sessions|Закрыть список сессий)$/,exact:true}).click();
    await page.evaluate(({scope,preferences})=>{window.actionFixture.releaseSessionList();window.actionFixture.releaseSessionTermination();window.actionFixture.releaseSubscriptions();window.actionFixture.subscriptionMode("normal");
      window.actionFixture.crowdedComposer(scope,false);window.actionFixture.accountSessions(false);window.actionFixture.externalPreferences(preferences);},{scope,preferences});
    await page.setViewportSize({width:1280,height:900});await composerReady();
  }
  assert.equal(await composer.inputValue(),initialDraft);assert.equal(await caption().inputValue(),initialCaption);
}
