import { chooseAccountAction, accountActionToggle, openAccountActions } from "./accountActions.mjs";
import assert from "node:assert/strict";
import { join } from "node:path";

// Synthetic issued document receipts/context generations only. Native TL and
// actual App owner/job/one-shot semantics are independently verified in CI.
export async function checkStickerChoices({page,screenshotDir,chooseTopic}){
  const button=name=>page.getByRole("button",{name,exact:true}),panel=()=>page.locator('.sticker-choices-panel'),rows=()=>panel().locator('.sticker-choice-list > li');
  const source=()=>panel().getByRole("combobox",{name:"Sticker source",exact:true}),readButton=()=>panel().getByRole("button",{name:/^(Read stickers|Refresh stickers)$/});
  const confirmation=()=>panel().getByRole("group",{name:"Confirm favorite change",exact:true});
  const lists=()=>page.evaluate(()=>window.actionFixture.stickerListCalls()),writes=()=>page.evaluate(()=>window.actionFixture.stickerFavoriteCalls());
  const composer=page.locator('.composer-form textarea'),caption=()=>page.locator('.composer-file-review textarea'),scope={accountId:"Alpha",chatId:"chat",topicId:"forum-remote"};
  const preferences=await page.evaluate(()=>structuredClone(window.actionFixture.preferences().preferences));
  const ready=()=>page.waitForFunction(()=>{const element=document.querySelector('.composer-form textarea');return element&&!element.disabled;});
  async function files(){const disclosure=page.locator('.composer-files .composer-disclosure');if(await disclosure.getAttribute('aria-expanded')!=="true")await disclosure.click();await caption().waitFor();}
  const snapshot=()=>page.evaluate(()=>({draft:document.querySelector('.composer-form textarea').value,caption:document.querySelector('.composer-file-review textarea').value,
    heading:document.querySelector('.thread-heading h2').textContent,reply:document.querySelector('.composer-reply')?.textContent??null,outbox:document.querySelectorAll('.composer-outbox-list > li').length,
    warning:document.querySelector('.composer-warning')?.textContent??null,sends:window.actionFixture.sends().length,messageWrites:window.actionFixture.calls().length,
    profiles:window.actionFixture.profileCalls().length,media:window.actionFixture.mediaCalls().length,viewer:window.actionFixture.viewerCalls().length}));
  async function open(){await chooseAccountAction(page, "Stickers");await panel().getByRole("heading",{name:"Stickers",exact:true}).waitFor();}
  async function close(){await panel().getByRole("button",{name:/^(Close stickers|Закрыть стикеры)$/,exact:true}).click();await panel().waitFor({state:"hidden"});}
  async function select(value){if(await source().inputValue()!==value)await source().selectOption(value);}
  async function read(mode="normal",expected=mode){await page.evaluate(mode=>window.actionFixture.nextStickerList(mode),mode);const before=(await lists()).length;await readButton().click();
    await page.waitForFunction(count=>window.actionFixture.stickerListCalls().length===count+1,before);
    if(expected==="empty")await panel().getByText("No sticker observations were returned.",{exact:true}).waitFor();
    else if(["normal","readonly"].includes(expected))await rows().getByRole("heading",{name:"Literal <sticker> 😀",exact:true}).waitFor();
    else if(expected==="many"||expected==="max")await rows().getByRole("heading",{name:"Observed sticker 31",exact:true}).waitFor();
    else if(expected==="long")await rows().getByRole("heading").filter({hasText:"Long literal <sticker>"}).waitFor();
    else await panel().getByRole("status").filter({hasText:expected==="error"?"This account does not support this action.":"The core could not complete the request."}).waitFor();
  }
  async function confirmFirst(favorite){await rows().first().getByRole("button",{name:favorite?"Add to favorites":"Remove from favorites",exact:true}).click();await confirmation().waitFor();}
  async function write(mode="normal"){await page.evaluate(mode=>window.actionFixture.nextStickerWrite(mode),mode);await confirmation().getByRole("button",{name:"Confirm favorite change",exact:true}).click();
    await panel().getByRole("status").filter({hasText:mode==="normal"?"Favorite change confirmed.":mode==="refused"?"This account does not support this action.":"Favorites may have changed."}).waitFor();
  }
  async function reachable(control){await control.scrollIntoViewIfNeeded();await control.focus();assert.equal(await control.evaluate(element=>{
    const box=element.getBoundingClientRect(),hit=document.elementFromPoint(box.x+box.width/2,box.y+box.height/2);return !element.disabled&&document.activeElement===element&&(hit===element||element.contains(hit));
  }),true,"actual sticker control accepts focus and pointer after normal scrolling");}
  const actions=await openAccountActions(page);assert.equal(await actions.getByRole("button",{name:"Stickers",exact:true}).count(),0);await accountActionToggle(page).click();await page.evaluate(()=>window.actionFixture.stickerChoices(true));await chooseTopic("Alpha Remote <topic>");await ready();await files();
  const initialDraft=await composer.inputValue(),initialCaption=await caption().inputValue();await page.evaluate(scope=>window.actionFixture.crowdedComposer(scope,true),scope);
  await page.waitForFunction(()=>document.querySelectorAll('.composer-outbox-list > li').length===12);const original=await snapshot();
  try{
    const initial=(await lists()).length;await open();assert.equal((await lists()).length,initial,"opening does not query");assert.equal(await source().inputValue(),"recent");await read();
    assert.equal(await rows().count(),2);assert.equal((await lists()).at(-1).params.source,"recent");assert.equal(await panel().locator('img,audio,video,canvas,a').count(),0);
    assert.equal((await panel().textContent()).includes("issued-recent-"),false);await panel().getByText("Recent observations do not show whether a sticker is already a favorite.",{exact:true}).waitFor();
    const beforeConfirm=(await writes()).length;await confirmFirst(true);await confirmation().getByRole("button",{name:"Cancel",exact:true}).click();assert.equal((await writes()).length,beforeConfirm);
    await confirmFirst(true);await select("favorites");assert.equal(await confirmation().count(),0);assert.equal((await writes()).length,beforeConfirm);assert.equal((await lists()).length,initial+1,"source changes do not query or retarget confirmation");
    await select("recent");await read();const firstReceipt=(await lists()).length,oldItems=await rows().count();await confirmFirst(true);await write();
    let call=(await writes()).at(-1);assert.equal(call.params.favorite,true);assert.equal(call.params.accountId,"Alpha");assert.match(call.params.stickerId,/^issued-recent-/);assert.ok(call.params.actionContext);
    assert.equal((await lists()).length,firstReceipt);assert.equal(await rows().count(),oldItems);assert.equal(await rows().getByRole("button",{name:"Remove from favorites",exact:true}).count(),0);
    assert.equal(await rows().first().getByRole("button",{name:"Add to favorites",exact:true}).isDisabled(),true,"spent observation cannot be replayed");
    if(screenshotDir)await page.screenshot({path:join(screenshotDir,"sticker-favorite-confirmed-desktop.png"),fullPage:true});
    await select("favorites");await read();await panel().getByText("These stickers were observed in favorites.",{exact:true}).waitFor();assert.equal(await rows().count(),1);
    await confirmFirst(false);const removeReads=(await lists()).length;await write();call=(await writes()).at(-1);assert.equal(call.params.favorite,false);assert.match(call.params.stickerId,/^issued-favorites-/);
    assert.equal(await rows().count(),1,"confirmed removal does not optimistically delete an observation");assert.equal((await lists()).length,removeReads);await read("normal","empty");assert.equal(await rows().count(),0);
    await select("recent");await read();await confirmFirst(true);const unknownReads=(await lists()).length;await write("unknown");assert.equal((await lists()).length,unknownReads);assert.equal(await rows().first().getByRole("button",{name:"Add to favorites",exact:true}).isDisabled(),true);
    assert.equal(await panel().getByRole("button",{name:/retry|send|play|download|preview|open saved/i}).count(),0);
    for(const mode of ["refused","malformed"]){await read();await confirmFirst(true);const before=(await lists()).length;await write(mode);assert.equal((await lists()).length,before);assert.equal(await rows().first().getByRole("button",{name:"Add to favorites",exact:true}).isDisabled(),true);}
    await read("readonly");await panel().getByText("These sticker observations are read-only.",{exact:true}).waitFor();assert.equal(await rows().getByRole("button").count(),0);
    await read();await confirmFirst(true);const capReads=(await lists()).length,capWrites=(await writes()).length;
    await page.evaluate(()=>window.actionFixture.capability("stickers.favorites",false));
    // Wait for the App to adopt the new inventory. Checking the native option
    // avoids Playwright retargeting the check to the enclosing label's select.
    await page.waitForFunction(()=>document.querySelector('.sticker-choices-panel option[value="favorites"]')?.disabled===true);
    assert.equal(await source().locator('option[value="favorites"]').evaluate(option=>option.matches(':disabled')),true);assert.equal((await lists()).length,capReads);
    assert.equal(await confirmation().count(),0,"capability loss invalidates the live immutable confirmation");assert.equal((await writes()).length,capWrites);
    await read();await panel().getByText("These sticker observations are read-only.",{exact:true}).waitFor();assert.equal(await rows().getByRole("button").count(),0);
    const restoreReads=(await lists()).length;await page.evaluate(()=>window.actionFixture.capability("stickers.favorites",true));
    await page.waitForFunction(()=>document.querySelector('.sticker-choices-panel option[value="favorites"]')?.disabled===false);
    assert.equal((await lists()).length,restoreReads);assert.equal((await writes()).length,capWrites);assert.equal(await confirmation().count(),0,"restoring capability never restores the old confirmation/proof");
    for(const mode of ["empty","duplicate","foreign","malformed","path","error"]){await read(mode);assert.equal(await rows().count(),0);assert.equal(await panel().getByText("No sticker observations were returned.",{exact:true}).count(),mode==="empty"?1:0);assert.equal((await panel().textContent()).includes("private-sticker"),false);}
    await read("many");const localReads=(await lists()).length;assert.equal(await rows().count(),32);await panel().getByRole("button",{name:"Show more observed stickers",exact:true}).click();await rows().getByRole("heading",{name:"Observed sticker 63",exact:true}).waitFor();assert.equal(await rows().count(),64);
    await panel().getByRole("button",{name:"Show more observed stickers",exact:true}).click();await rows().getByRole("heading",{name:"Observed sticker 69",exact:true}).waitFor();assert.equal(await rows().count(),70);assert.equal((await lists()).length,localReads);
    await read("max");const maxReads=(await lists()).length;for(let index=0;index<6;++index){await panel().getByRole("button",{name:"Show more observed stickers",exact:true}).click();await rows().getByRole("heading",{name:"Observed sticker "+Math.min(63+32*index,199),exact:true}).waitFor();}
    assert.equal(await rows().count(),200);assert.equal((await lists()).length,maxReads);assert.equal(await panel().getByRole("button",{name:"Show more observed stickers",exact:true}).count(),0);assert.equal(await panel().getByText(/end|complete catalog/i).count(),0);
    // Original receipt expiry rejects an explicit attempt; it never aliases a new document.
    await read();await confirmFirst(true);await page.evaluate(()=>window.actionFixture.revokeStickerProof("Alpha"));const expiredWrites=(await writes()).length;
    await confirmation().getByRole("button",{name:"Confirm favorite change",exact:true}).click();await panel().getByRole("status").filter({hasText:"The item changed before the action completed."}).waitFor();assert.equal((await writes()).length,expiredWrites);assert.equal(await rows().first().getByRole("button",{name:"Add to favorites",exact:true}).isDisabled(),true);
    // A source change cannot free/adopt an actual held read or trigger a second query.
    await page.evaluate(()=>window.actionFixture.nextStickerList("hold"));const heldSource=(await lists()).length;await readButton().click();await page.waitForFunction(count=>window.actionFixture.stickerListCalls().length===count+1,heldSource);
    await select("favorites");assert.equal(await readButton().isDisabled(),true);await page.evaluate(()=>window.actionFixture.releaseStickerList());await page.waitForFunction(()=>[...document.querySelectorAll('.sticker-choices-panel button')].some(control=>control.textContent==='Read stickers'&&!control.disabled));
    assert.equal(await rows().count(),0);assert.equal((await lists()).length,heldSource+1);await read();await close();
    // Persistent actual account lane survives component removal A→B→A.
    await open();await page.evaluate(()=>window.actionFixture.nextStickerList("hold"));const heldReads=(await lists()).length;await readButton().click();await page.waitForFunction(count=>window.actionFixture.stickerListCalls().length===count+1,heldReads);await close();
    await button("Beta, Fixture, connected").click();await button("Alpha, Fixture, connected").click();await page.getByRole("button").filter({hasText:"Alpha chat"}).click();await chooseTopic("Alpha Remote <topic>");await ready();await files();await open();assert.equal(await readButton().isDisabled(),true);
    await page.evaluate(()=>window.actionFixture.releaseStickerList());await page.waitForFunction(()=>[...document.querySelectorAll('.sticker-choices-panel button')].some(control=>control.textContent==='Read stickers'&&!control.disabled));assert.equal(await rows().count(),0);assert.equal((await lists()).length,heldReads+1);await read();
    await confirmFirst(true);await page.evaluate(()=>window.actionFixture.nextStickerWrite("hold"));const heldWrites=(await writes()).length,heldWriteReads=(await lists()).length;await confirmation().getByRole("button",{name:"Confirm favorite change",exact:true}).click();
    await page.waitForFunction(count=>window.actionFixture.stickerFavoriteCalls().length===count+1,heldWrites);await close();await open();await panel().getByText("A favorite change is still pending for this account.",{exact:true}).waitFor();assert.equal(await readButton().isDisabled(),true);
    await page.evaluate(()=>window.actionFixture.releaseStickerWrite());await page.waitForFunction(()=>[...document.querySelectorAll('.sticker-choices-panel button')].some(control=>control.textContent==='Read stickers'&&!control.disabled));assert.equal((await lists()).length,heldWriteReads);assert.equal(await rows().count(),0);assert.equal(await panel().getByText(/Favorite change confirmed/).count(),0);await close();
    const watchReads=(await lists()).length;await page.evaluate(()=>window.actionFixture.subscriptionMode("hold"));await open();await panel().getByText("Watching account changes…",{exact:true}).waitFor();assert.equal(await readButton().isDisabled(),true);await close();await page.evaluate(()=>window.actionFixture.releaseSubscriptions());
    await page.evaluate(()=>window.actionFixture.subscriptionMode("error"));await open();await panel().getByText("Could not watch account changes. Close and reopen stickers.",{exact:true}).waitFor();assert.equal(await readButton().isDisabled(),true);assert.equal((await lists()).length,watchReads);await close();await page.evaluate(()=>window.actionFixture.subscriptionMode("normal"));
    // Literal observation/immutable intent stay attached while locale/geometry change.
    await open();await read("long");await confirmFirst(true);const literal=await confirmation().getByRole("heading").textContent(),localeReads=(await lists()).length;
    await page.evaluate(()=>window.actionFixture.externalPreferences({locale:"ru"}));await page.setViewportSize({width:375,height:667});await panel().getByRole("heading",{name:"Стикеры",exact:true}).waitFor();assert.equal(await panel().locator('.sticker-confirmation h3').textContent(),literal);assert.equal((await lists()).length,localeReads);
    assert.equal(await panel().evaluate(element=>element.scrollWidth<=element.clientWidth+1),true);const confirmRu=panel().getByRole("group",{name:"Подтвердить изменение избранного",exact:true}).getByRole("button",{name:"Подтвердить изменение избранного",exact:true});await reachable(confirmRu);
    if(screenshotDir)await page.screenshot({path:join(screenshotDir,"sticker-favorite-confirmation-russian-375.png"),fullPage:true});await page.keyboard.press("Enter");await panel().getByRole("status").filter({hasText:"Изменение избранного подтверждено."}).waitFor();assert.equal((await writes()).at(-1).params.favorite,true);assert.equal((await lists()).length,localeReads);
    const closeRu=panel().getByRole("button",{name:"Закрыть стикеры",exact:true});await reachable(closeRu);await page.keyboard.press("Escape");await panel().waitFor({state:"hidden"});await page.evaluate(()=>window.actionFixture.externalPreferences({locale:"en"}));await page.setViewportSize({width:1280,height:900});await ready();assert.deepEqual(await snapshot(),original);
  }finally{
    if(await panel().count())await close();await page.evaluate(({scope,preferences})=>{window.actionFixture.releaseStickerList();window.actionFixture.releaseStickerWrite();window.actionFixture.releaseSubscriptions();window.actionFixture.subscriptionMode("normal");window.actionFixture.crowdedComposer(scope,false);window.actionFixture.stickerChoices(false);window.actionFixture.externalPreferences(preferences);},{scope,preferences});
    await page.setViewportSize({width:1280,height:900});await ready();
  }
  assert.equal(await composer.inputValue(),initialDraft);assert.equal(await caption().inputValue(),initialCaption);
}
