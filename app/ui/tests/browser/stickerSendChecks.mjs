import { chooseAccountAction } from "./accountActions.mjs";
import assert from "node:assert/strict";
import { join } from "node:path";

// Synthetic immutable journal + one synthetic frame count, not MTProto proof.
export async function checkStickerSends({page,screenshotDir,chooseTopic}){
  const panel=()=>page.locator('.sticker-choices-panel'),rows=()=>panel().locator('.sticker-choice-list > li');
  const button=name=>page.getByRole('button',{name,exact:true}),openButton=()=>button('Choose a sticker to send');
  const readButton=()=>panel().getByRole('button',{name:/^(Read stickers|Refresh stickers)$/}),sendButton=()=>rows().first().getByRole('button',{name:'Send this sticker',exact:true});
  const confirm=()=>panel().getByRole('group',{name:'Confirm sticker send',exact:true}),receipts=()=>page.locator('.sticker-send-receipt'),receipt=()=>receipts().last();
  const status=text=>receipt().getByRole('status').filter({hasText:text}),scope={accountId:'Alpha',chatId:'chat',topicId:'forum-remote'};
  const composer=page.locator('.composer-form textarea'),caption=()=>page.locator('.composer-file-review textarea');
  const sends=()=>page.evaluate(()=>window.actionFixture.stickerSendCalls()),checks=()=>page.evaluate(()=>window.actionFixture.stickerReceiptCalls()),frames=()=>page.evaluate(()=>window.actionFixture.stickerFrameCount());
  const lists=()=>page.evaluate(()=>window.actionFixture.stickerListCalls()),preferences=await page.evaluate(()=>structuredClone(window.actionFixture.preferences().preferences));
  const ready=()=>page.waitForFunction(()=>{const element=document.querySelector('.composer-form textarea');return element&&!element.disabled;});
  async function files(){const disclosure=page.locator('.composer-files .composer-disclosure');if(await disclosure.getAttribute('aria-expanded')!=='true')await disclosure.click();await caption().waitFor();}
  async function open(){await button("Attach").click();await openButton().click();await panel().waitFor();}
  async function close(){await panel().getByRole('button',{name:/^(Close stickers|Закрыть стикеры)$/}).click();await panel().waitFor({state:'hidden'});}
  async function read(mode='normal'){await page.evaluate(mode=>window.actionFixture.nextStickerList(mode),mode);await readButton().click();await rows().getByRole('heading').filter({hasText:mode==='long'?'Long literal <sticker>':'Literal <sticker> 😀'}).waitFor();}
  async function choose({long=false}={}){await sendButton().click();await confirm().waitFor();
    // Observe product scrolling/focus only. No locator scrolling or focusing may
    // make an offscreen confirmation pass before its desktop artifact is captured.
    const observed=await page.waitForFunction(long=>{
      const group=document.querySelector('.sticker-send-confirmation'),body=group?.closest('.account-dialog-body'),footer=body?.nextElementSibling;
      const destination=group?.querySelector('.sticker-send-destination'),actions=group?.querySelectorAll('button');if(!body||!destination||actions?.length!==2)return false;
      const clip=body.getBoundingClientRect(),bottom=Math.min(clip.bottom,footer?.getBoundingClientRect().top??innerHeight,innerHeight);
      const visible=element=>{const box=element.getBoundingClientRect(),hit=document.elementFromPoint(box.x+box.width/2,box.y+box.height/2);
        return box.width>0&&box.height>0&&box.top>=Math.max(0,clip.top)-1&&box.bottom<=bottom+1&&box.left>=Math.max(0,clip.left)-1&&box.right<=Math.min(innerWidth,clip.right)+1&&(hit===element||element.contains(hit));};
      const result={destination:long||visible(destination),cancel:visible(actions[0]),confirm:visible(actions[1]),cancelFocused:document.activeElement===actions[0]};
      return Object.values(result).every(Boolean)?result:false;
    },long);assert.deepEqual(await observed.jsonValue(),{destination:true,cancel:true,confirm:true,cancelFocused:true});
  }
  async function submit(mode='normal'){await page.evaluate(mode=>window.actionFixture.nextStickerSend(mode),mode);const before=(await sends()).length;await confirm().getByRole('button',{name:'Confirm sticker send',exact:true}).click();await page.waitForFunction(count=>window.actionFixture.stickerSendCalls().length===count+1,before);}
  async function check(mode='normal'){await page.evaluate(mode=>window.actionFixture.nextStickerReceipt(mode),mode);await receipt().getByRole('button',{name:'Check sticker status',exact:true}).click();}
  async function reachable(control){await control.scrollIntoViewIfNeeded();await control.focus();assert.equal(await control.evaluate(element=>{const box=element.getBoundingClientRect(),hit=document.elementFromPoint(box.x+box.width/2,box.y+box.height/2);return !element.disabled&&document.activeElement===element&&(hit===element||element.contains(hit));}),true);}
  const snapshot=()=>page.evaluate(()=>({draft:document.querySelector('.composer-form textarea').value,caption:document.querySelector('.composer-file-review textarea').value,
    heading:document.querySelector('.thread-heading h2').textContent,reply:document.querySelector('.composer-reply')?.textContent??null,outbox:document.querySelectorAll('.composer-outbox-list > li').length,
    warning:document.querySelector('.composer-warning')?.textContent??null,sends:window.actionFixture.sends().length,writes:window.actionFixture.calls().length,media:window.actionFixture.mediaCalls().length,
    previews:window.actionFixture.thumbnailCalls().length,viewer:window.actionFixture.viewerCalls().length}));
  await page.evaluate(()=>{window.actionFixture.stickerChoices(true);window.actionFixture.stickerSending(true);});await chooseTopic('Alpha Remote <topic>');await ready();await files();
  const draft=await composer.inputValue(),fileCaption=await caption().inputValue();await page.evaluate(scope=>window.actionFixture.crowdedComposer(scope,true),scope);await page.waitForFunction(()=>document.querySelectorAll('.composer-outbox-list > li').length===12);
  const original=await snapshot();
  try{
    // Existing account tools remains browsing-only even with actual send capability.
    await chooseAccountAction(page, "Stickers");await read();assert.equal(await rows().getByRole('button',{name:'Send this sticker',exact:true}).count(),0);assert.equal(Object.hasOwn((await lists()).at(-1).params,'sendTarget'),false);await close();
    const initialLists=(await lists()).length;await open();assert.equal((await lists()).length,initialLists);assert.equal((await sends()).length,0);assert.equal((await checks()).length,0);
    await read('readonly');let request=(await lists()).at(-1);assert.deepEqual(request.params.sendTarget.thread,scope);assert.ok(request.params.sendTarget.replyTo.ownerContext);assert.equal(await rows().getByRole('button',{name:'Add to favorites',exact:true}).count(),0);assert.equal(await panel().locator('img,audio,video').count(),0);
    await choose();await confirm().getByText('Alpha Remote <topic>',{exact:true}).waitFor();await page.keyboard.press('Enter');await confirm().waitFor({state:'hidden'});assert.equal((await sends()).length,0,'default confirmation focus cancels safely without submitting');
    await choose();const sourceReads=(await lists()).length;await panel().getByRole('combobox',{name:'Sticker source',exact:true}).selectOption('favorites');assert.equal(await confirm().count(),0);assert.equal((await lists()).length,sourceReads);assert.equal((await sends()).length,0);
    await panel().getByRole('combobox',{name:'Sticker source',exact:true}).selectOption('recent');await read();await choose();await page.evaluate(scope=>window.actionFixture.stickerSendReply(scope),scope);await panel().waitFor({state:'hidden'});assert.equal((await sends()).length,0);
    await open();await read();assert.equal((await lists()).at(-1).params.sendTarget.replyTo,null,'null reply is explicit, never copied from another draft');await close();await page.evaluate(scope=>window.actionFixture.stickerSendReply(scope,true),scope);
    await open();await read();await choose();if(screenshotDir)await page.screenshot({path:join(screenshotDir,'sticker-send-confirmation-desktop.png'),fullPage:true});await submit();await status('Sticker attempt admitted. Delivery is not yet confirmed.').waitFor();
    request=(await sends()).at(-1);assert.deepEqual(Object.keys(request.params).sort(),['replyTo','requestKey','sendContext','stickerId','thread']);assert.deepEqual(request.params.thread,scope);assert.ok(request.params.replyTo.ownerContext);assert.match(request.params.sendContext,/^sticker-send-/);assert.match(request.params.requestKey,/^[a-f0-9]{32}$/);
    assert.equal(await page.evaluate(()=>window.actionFixture.stickerResultCount()),0,'admission never creates provisional History');assert.equal(await frames(),1);assert.equal((await checks()).length,0);assert.equal(await panel().getByRole('button',{name:/retry|send again/i}).count(),0);
    await page.evaluate(()=>window.actionFixture.expireStickerSendProofs());await check('sent');await status('Sticker send confirmed.').waitFor();assert.deepEqual((await checks()).at(-1).params,request.params);assert.equal((await sends()).length,1);assert.equal(await page.evaluate(()=>window.actionFixture.stickerResultCount()),1);
    await close();await status('Sticker send confirmed.').waitFor();await page.locator('.thread-scroll').focus();await page.keyboard.press('End');await page.getByText('Synthetic actual native sticker result',{exact:true}).waitFor();assert.deepEqual(await snapshot(),original);
    // An unresolved original remains visible/checkable when a later DIFFERENT
    // sticker is explicitly read, selected and submitted. No old identity is lost.
    await open();await read();await choose();await submit('unknown');await status('The sticker may have been sent.').waitFor();const oldUnknown=(await sends()).at(-1).params;
    await read();await rows().nth(1).getByRole('button',{name:'Send this sticker',exact:true}).click();await confirm().waitFor();await submit();await status('Sticker attempt admitted.').waitFor();
    const newIntent=(await sends()).at(-1).params;assert.notEqual(newIntent.stickerId,oldUnknown.stickerId);assert.notEqual(newIntent.requestKey,oldUnknown.requestKey);
    const oldCard=receipts().nth(1),oldFrameCount=await frames(),oldSendCount=(await sends()).length;await oldCard.getByRole('status').filter({hasText:'The sticker may have been sent.'}).waitFor();
    await oldCard.getByRole('button',{name:'Check sticker status',exact:true}).click();assert.deepEqual((await checks()).at(-1).params,oldUnknown);await oldCard.getByRole('status').filter({hasText:'The sticker may have been sent.'}).waitFor();
    assert.equal((await sends()).length,oldSendCount);assert.equal(await frames(),oldFrameCount);await status('Sticker attempt admitted.').waitFor();await check('sent');await status('Sticker send confirmed.').waitFor();
    await oldCard.getByRole('status').filter({hasText:'The sticker may have been sent.'}).waitFor();await close();
    // Lost admission response: explicit lookup with the SAME key/target, never a
    // new enqueue or a similar-history inference, recovers the descriptive receipt.
    await open();await read();await choose();let beforeChecks=(await checks()).length;await submit('lost');await status('The sticker may have been sent.').waitFor();let beforeSends=(await sends()).length;request=(await sends()).at(-1);
    assert.equal((await checks()).length,beforeChecks);await check('missing');await status('The sticker may have been sent.').waitFor();assert.equal((await sends()).length,beforeSends);await check();await status('Sticker attempt admitted.').waitFor();assert.deepEqual((await checks()).at(-1).params,request.params);
    await check('sent');await status('Sticker send confirmed.').waitFor();assert.equal((await sends()).length,beforeSends);await close();
    for(const mode of ['refused','malformed']){await open();await read();await choose();const beforeFrame=await frames();await submit(mode);
      if(mode==='refused'){await status('Sticker send was refused before dispatch.').waitFor();assert.equal(await frames(),beforeFrame);}
      else{await status('The sticker may have been sent.').waitFor();await check('sent');await status('Sticker send confirmed.').waitFor();}
      await close();
    }
    // An actual reservation is visible as pending, remains admitted while the
    // caller/view disappears, and never frees the per-client account lane early.
    await open();await read();await choose();const heldFrames=await frames();await submit('hold');assert.equal(await frames(),heldFrames);beforeSends=(await sends()).length;await status('Submitting one sticker attempt…').waitFor();await check();await status('One sticker admission is still pending.').waitFor();assert.equal(await frames(),heldFrames);request=(await sends()).at(-1);assert.deepEqual((await checks()).at(-1).params,request.params);await close();
    await button('Beta, Fixture, connected').click();await button('Alpha, Fixture, connected').click();await page.getByRole('button').filter({hasText:'Alpha chat'}).click();await chooseTopic('Alpha Remote <topic>');await ready();await files();await button("Attach").click();assert.equal(await openButton().isDisabled(),true);assert.equal((await sends()).length,beforeSends);
    await page.evaluate(()=>window.actionFixture.releaseStickerSend());await page.waitForFunction(()=>[...document.querySelectorAll('.composer-actions [data-attachment-action=sticker] > button')].some(element=>element.textContent==='Choose a sticker to send'&&!element.disabled));await page.keyboard.press('Escape');await check('sent');await status('Sticker send confirmed.').waitFor();assert.equal(await frames(),heldFrames+1);assert.equal((await sends()).length,beforeSends);assert.deepEqual(await snapshot(),original);
    // A held read survives UI removal but late data is not adopted by the new
    // scope. Only another explicit lookup can establish a current observation.
    await page.evaluate(()=>window.actionFixture.nextStickerReceipt('hold'));await receipt().getByRole('button',{name:'Check sticker status',exact:true}).click();beforeChecks=(await checks()).length;
    await button('Beta, Fixture, connected').click();await button('Alpha, Fixture, connected').click();await page.getByRole('button').filter({hasText:'Alpha chat'}).click();await chooseTopic('Alpha Remote <topic>');await ready();await files();assert.equal(await receipt().getByRole('button',{name:'Checking sticker receipt…',exact:true}).isDisabled(),true);
    await page.evaluate(()=>window.actionFixture.releaseStickerReceipt());await receipt().getByRole('button',{name:'Check sticker status',exact:true}).waitFor();assert.equal((await checks()).length,beforeChecks);
    // Failed/delayed catalog watch has no send/read side effect.
    await page.evaluate(()=>window.actionFixture.subscriptionMode('hold'));beforeSends=(await sends()).length;const beforeList=(await lists()).length;await open();await panel().getByText('Watching account changes…',{exact:true}).waitFor();assert.equal(await readButton().isDisabled(),true);await close();await page.evaluate(()=>window.actionFixture.releaseSubscriptions());
    await page.evaluate(()=>window.actionFixture.subscriptionMode('error'));await open();await panel().getByText('Could not watch account changes. Close and reopen stickers.',{exact:true}).waitFor();assert.equal(await readButton().isDisabled(),true);assert.equal((await sends()).length,beforeSends);assert.equal((await lists()).length,beforeList);await close();await page.evaluate(()=>window.actionFixture.subscriptionMode('normal'));
    // Literal destination survives locale change; short mobile layout supports
    // actual normal focus/pointer on one explicit unknown-outcome send.
    const longTitle='Literal <topic> '+('длинное название '.repeat(16));await page.evaluate(title=>window.actionFixture.changeTopic('Alpha','forum-remote',title),longTitle);await page.getByRole('heading',{name:longTitle,exact:true}).waitFor();await ready();
    await open();await read('long');await choose({long:true});const localeLists=(await lists()).length,localeSends=(await sends()).length;await page.evaluate(()=>window.actionFixture.externalPreferences({locale:'ru'}));await page.setViewportSize({width:375,height:667});
    const confirmRu=panel().getByRole('group',{name:'Подтвердить отправку стикера',exact:true});await confirmRu.getByText(longTitle,{exact:true}).waitFor();assert.equal((await lists()).length,localeLists);assert.equal((await sends()).length,localeSends);assert.equal(await panel().evaluate(element=>element.scrollWidth<=element.clientWidth+1),true);
    const submitRu=confirmRu.getByRole('button',{name:'Подтвердить отправку стикера',exact:true});await reachable(submitRu);if(screenshotDir)await page.screenshot({path:join(screenshotDir,'sticker-send-confirmation-russian-375.png'),fullPage:true});await page.evaluate(()=>window.actionFixture.nextStickerSend('unknown'));await page.keyboard.press('Enter');
    await receipt().getByRole('status').filter({hasText:'Стикер мог быть отправлен.'}).waitFor();assert.equal((await sends()).length,localeSends+1);assert.equal(await panel().getByRole('button',{name:/повтор|отправить снова|retry/i}).count(),0);assert.equal(await panel().locator('img,audio,video').count(),0);await close();
    await page.evaluate(()=>{window.actionFixture.externalPreferences({locale:'en'});window.actionFixture.changeTopic('Alpha','forum-remote','Alpha Remote <topic>');});await page.setViewportSize({width:1280,height:900});await page.getByRole('heading',{name:'Alpha Remote <topic>',exact:true}).waitFor();await ready();assert.deepEqual(await snapshot(),original);
  }finally{
    if(await panel().count())await close();await page.evaluate(({scope,preferences})=>{window.actionFixture.releaseStickerSend();window.actionFixture.releaseStickerReceipt();window.actionFixture.releaseSubscriptions();window.actionFixture.subscriptionMode('normal');window.actionFixture.stickerSendReply(scope,true);window.actionFixture.changeTopic('Alpha','forum-remote','Alpha Remote <topic>');window.actionFixture.crowdedComposer(scope,false);window.actionFixture.stickerSending(false);window.actionFixture.stickerChoices(false);window.actionFixture.externalPreferences(preferences);},{scope,preferences});await page.setViewportSize({width:1280,height:900});
  }
  await ready();assert.equal(await composer.inputValue(),draft);assert.equal(await caption().inputValue(),fileCaption);
}
