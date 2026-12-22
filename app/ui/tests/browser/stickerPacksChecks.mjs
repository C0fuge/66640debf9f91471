import { chooseAccountAction } from "./accountActions.mjs";
import assert from 'node:assert/strict';
import { join } from 'node:path';
import { loadedStickerVideo } from './stickerPreviewChecks.mjs';

// Synthetic original pack receipts/documents and independent cold journal pages.
// Actual native document IO/SQL ownership are covered by their separate gates.
export async function checkStickerPacks({page,screenshotDir,chooseTopic}){
  const button=name=>page.getByRole('button',{name,exact:true}),packPanel=()=>page.locator('.sticker-packs-panel'),history=()=>page.locator('.sticker-history-panel');
  const packs=()=>packPanel().getByRole('list',{name:'Installed sticker pack observations',exact:true}).locator(':scope > li');
  const choices=()=>packPanel().getByRole('list',{name:'Pack sticker observations',exact:true}).locator(':scope > li');
  const read=()=>packPanel().getByRole('button',{name:/^(Read installed packs|Refresh installed packs)$/}),refresh=()=>packPanel().getByRole('button',{name:'Refresh opened pack',exact:true});
  const savedRead=()=>history().getByRole('button',{name:/^(Read saved attempts|Refresh saved attempts)$/}),savedRows=()=>history().locator('.sticker-choice-list > li');
  const installed=()=>page.evaluate(()=>window.actionFixture.installedPackCalls()),details=()=>page.evaluate(()=>window.actionFixture.packDetailCalls()),past=()=>page.evaluate(()=>window.actionFixture.pastStickerCalls());
  const ready=()=>page.waitForFunction(()=>{const element=document.querySelector('.composer-form textarea');return element&&!element.disabled;});
  const prefs=await page.evaluate(()=>structuredClone(window.actionFixture.preferences().preferences)),scope={accountId:'Alpha',chatId:'chat',topicId:'forum-remote'};
  const snapshot=()=>page.evaluate(()=>({draft:document.querySelector('.composer-form textarea').value,identities:window.actionFixture.stickerSendIdentities('Alpha'),draftState:window.actionFixture.composerDraft({accountId:'Alpha',chatId:'chat',topicId:'forum-remote'}),caption:document.querySelector('.composer-file-review textarea').value,
    heading:document.querySelector('.thread-heading h2').textContent,reply:document.querySelector('.composer-reply')?.textContent??null,outbox:document.querySelectorAll('.composer-outbox-list > li').length,
    warning:document.querySelector('.composer-warning')?.textContent??null,sends:window.actionFixture.sends().length,writes:window.actionFixture.calls().length,media:window.actionFixture.mediaCalls().length,viewer:window.actionFixture.viewerCalls().length}));
  async function files(){const control=page.locator('.composer-files .composer-disclosure');if(await control.getAttribute('aria-expanded')!=='true')await control.click();await page.locator('.composer-file-review textarea').waitFor();}
  async function closePacks(){await packPanel().getByRole('button',{name:/^(Close stickers|Закрыть стикеры)$/}).click();await packPanel().waitFor({state:'hidden'});}
  async function openPacks(composer=false){if(composer){await button("Attach").click();await button("Choose from sticker packs").click();}else await chooseAccountAction(page, "Sticker packs");await packPanel().waitFor();}
  async function load(){await read().click();await packs().getByRole('heading',{name:'Installed <pack> 0',exact:true}).waitFor();}
  async function openFirst(){await packs().first().getByRole('button',{name:'Open sticker pack',exact:true}).click();await choices().getByRole('heading',{name:'Actual pack sticker 0',exact:true}).waitFor();}
  async function detailReady(){await choices().getByRole('heading',{name:'Actual pack sticker 0',exact:true}).waitFor();}
  async function decoded(){await page.waitForFunction(()=>{const image=document.querySelector('.sticker-packs-panel .sticker-static-preview img');return image&&image.complete&&image.naturalWidth===32&&image.naturalHeight===24;});}
  async function openHistory(){await chooseAccountAction(page, "Past sticker attempts");await history().waitFor();}
  async function closeHistory(){await history().getByRole('button',{name:/^(Close|Закрыть)$/}).click();await history().waitFor({state:'hidden'});}
  async function reachable(control){await control.scrollIntoViewIfNeeded();await control.focus();assert.equal(await control.evaluate(element=>{const box=element.getBoundingClientRect(),hit=document.elementFromPoint(box.x+box.width/2,box.y+box.height/2);return !element.disabled&&document.activeElement===element&&(hit===element||element.contains(hit));}),true);}
  await page.evaluate(()=>{window.actionFixture.stickerChoices(true);window.actionFixture.stickerSending(true);window.actionFixture.stickerPreviews(true);window.actionFixture.stickerPacks(true);window.actionFixture.stickerVideos(true);});
  await chooseTopic('Alpha Remote <topic>');await ready();await files();await page.evaluate(scope=>window.actionFixture.crowdedComposer(scope,true),scope);await page.waitForFunction(()=>document.querySelectorAll('.composer-outbox-list > li').length===12);const original=await snapshot();let expectedSnapshot=original;
  try{
    const recent=await page.evaluate(()=>window.actionFixture.stickerListCalls().length),favorites=await page.evaluate(()=>window.actionFixture.stickerFavoriteCalls().length),sends=await page.evaluate(()=>window.actionFixture.stickerSendCalls().length);
    await openPacks();assert.equal((await installed()).length,0);assert.equal((await details()).length,0);await load();assert.equal(await packs().count(),32);
    await packPanel().getByRole('button',{name:'Show more observed packs',exact:true}).click();assert.equal(await packs().count(),64);assert.equal((await installed()).length,1);
    assert.equal(await packPanel().locator('img,audio,video,select').count(),0);await openFirst();assert.equal(await choices().count(),32);await packPanel().getByRole('heading',{name:'Actual detail <title>',exact:true}).waitFor();
    await packPanel().getByText('Observed as not installed',{exact:true}).waitFor();await packPanel().getByText('Observed sticker count: 70',{exact:true}).waitFor();
    let request=(await details()).at(-1);assert.equal(Object.hasOwn(request.params,'sendTarget'),false);assert.match(request.params.packContext,/^installed-pack-proof-/);assert.match(request.params.packId,/^issued-pack-/);
    assert.equal(await packPanel().getByRole('button',{name:/favorites|Send this sticker/}).count(),0);assert.equal(await packPanel().getByRole('combobox').count(),0);
    await packPanel().getByRole('button',{name:'Show more observed stickers',exact:true}).click();assert.equal(await choices().count(),64);assert.equal((await details()).length,1);
    const thumbnails=await page.evaluate(()=>window.actionFixture.thumbnailCalls().length);assert.equal(await packPanel().locator('img').count(),0);await choices().first().getByRole('button',{name:'Load static preview',exact:true}).click();await decoded();
    const thumb=await page.evaluate(()=>window.actionFixture.thumbnailCalls().at(-1));assert.match(thumb.params.previewContext,/^pack-preview-/);assert.match(thumb.params.stickerId,/^issued-pack-document-/);
    assert.equal(await page.evaluate(()=>window.actionFixture.thumbnailCalls().length),thumbnails+1);await packPanel().locator('.sticker-static-preview img').scrollIntoViewIfNeeded();
    if(screenshotDir)await page.screenshot({path:join(screenshotDir,'sticker-pack-selected-desktop.png'),fullPage:true});
    const clips=await page.evaluate(()=>window.actionFixture.clipCalls().length);assert.equal(await packPanel().locator('video').count(),0);
    await choices().nth(2).getByRole('button',{name:'Load video',exact:true}).click();await loadedStickerVideo(page,packPanel());
    assert.equal(await page.evaluate(()=>window.actionFixture.clipCalls().length),clips+1);assert.match(await page.evaluate(()=>window.actionFixture.clipCalls().at(-1).params.clipContext),/^pack-.*-clip$/);
    await refresh().click();await detailReady();assert.equal(await packPanel().locator('img,video').count(),0);assert.equal(await page.evaluate(()=>window.actionFixture.thumbnailStats().live),0);
    assert.deepEqual((await details()).at(-1).params,request.params,'explicit refresh uses the exact original installed receipt, never a reissued detail token');
    // A base capability loss also revokes pack preview authority when no
    // inventory event is emitted; restoring props cannot revive an old proof.
    await page.evaluate(()=>window.actionFixture.nextThumbnail('hold'));await choices().first().getByRole('button',{name:'Load static preview',exact:true}).click();
    const capReads=(await installed()).length+(await details()).length;
    await page.evaluate(()=>window.actionFixture.thumbnailPropsCapability(false));await read().waitFor();await page.waitForFunction(()=>[...document.querySelectorAll('.sticker-packs-panel button')].some(element=>element.textContent==='Read installed packs'&&element.disabled));assert.equal(await choices().count(),0);
    await page.evaluate(()=>window.actionFixture.thumbnailPropsCapability(true));await page.waitForFunction(()=>[...document.querySelectorAll('.sticker-packs-panel button')].some(element=>element.textContent==='Read installed packs'&&!element.disabled));assert.equal(await packs().count(),0);
    await page.evaluate(()=>window.actionFixture.releaseThumbnail());await page.waitForFunction(()=>window.actionFixture.thumbnailStats().live===0);assert.equal(await packPanel().locator('img').count(),0);assert.equal((await installed()).length+(await details()).length,capReads);await load();await openFirst();
    await page.evaluate(()=>window.actionFixture.nextPackDetail('malformed'));await refresh().click();await packPanel().getByRole('status').filter({hasText:'The core could not complete the request.'}).waitFor();assert.equal(await choices().count(),0);assert.equal(await packPanel().getByText('No sticker observations were returned.',{exact:true}).count(),0);
    await refresh().click();await detailReady();await page.evaluate(()=>window.actionFixture.nextPackDetail('hold'));await refresh().click();let detailCount=(await details()).length;
    await packPanel().getByRole('button',{name:'Back to installed packs',exact:true}).click();await packs().getByRole('heading',{name:'Installed <pack> 0',exact:true}).waitFor();assert.equal(await read().isDisabled(),true);
    await page.evaluate(()=>window.actionFixture.releasePackDetail());await page.waitForFunction(()=>[...document.querySelectorAll('.sticker-packs-panel button')].some(element=>element.textContent==='Refresh installed packs'&&!element.disabled));assert.equal((await details()).length,detailCount);assert.equal(await choices().count(),0);
    await page.evaluate(()=>window.actionFixture.nextPackList('readonly'));await load();assert.equal(await packs().getByRole('button',{name:'Open sticker pack',exact:true}).count(),0);await closePacks();
    // Real captured composer target and pack-document proof reuse the existing
    // immutable confirmation/journal. No caption/text/reply consumption or echo.
    await openPacks(true);await load();await openFirst();request=(await details()).at(-1);assert.deepEqual(request.params.sendTarget.thread,scope);assert.ok(request.params.sendTarget.replyTo.ownerContext);
    await choices().first().getByRole('button',{name:'Send this sticker',exact:true}).click();const confirm=packPanel().getByRole('group',{name:'Confirm sticker send',exact:true});await confirm.waitFor();
    await page.waitForFunction(()=>document.querySelector('.sticker-send-confirmation button')===document.activeElement);await confirm.getByRole('button',{name:'Confirm sticker send',exact:true}).click();
    const receipt=packPanel().locator('.sticker-send-receipt').last();await receipt.getByRole('status').filter({hasText:'Sticker attempt admitted.'}).waitFor();
    const intent=await page.evaluate(()=>window.actionFixture.stickerSendCalls().at(-1).params);assert.match(intent.sendContext,/^pack-send-/);assert.match(intent.stickerId,/^issued-pack-document-/);assert.deepEqual(intent.thread,scope);assert.deepEqual(intent.replyTo,request.params.sendTarget.replyTo);
    // Only this explicit send may append an identity; retain every prior intent,
    // including unresolved sends, and compare the exact newly admitted intent.
    expectedSnapshot={...original,identities:[...original.identities,intent]};assert.deepEqual(await snapshot(),expectedSnapshot);
    await page.evaluate(()=>window.actionFixture.nextStickerReceipt('sent'));await receipt.getByRole('button',{name:'Check sticker status',exact:true}).click();await receipt.getByRole('status').filter({hasText:'Sticker send confirmed.'}).waitFor();await closePacks();
    assert.equal(await page.evaluate(()=>window.actionFixture.stickerSendCalls().length),sends+1);assert.equal(await page.evaluate(()=>window.actionFixture.stickerListCalls().length),recent);assert.equal(await page.evaluate(()=>window.actionFixture.stickerFavoriteCalls().length),favorites);assert.deepEqual(await snapshot(),expectedSnapshot);
    // A held installed read survives dialog/account remount without unlocking a
    // second physical read or adopting the old result into the new session.
    await openPacks();await page.evaluate(()=>window.actionFixture.nextPackList('hold'));await read().click();const heldCount=(await installed()).length;await closePacks();
    await button('Beta, Fixture, connected').click();await button('Alpha, Fixture, connected').click();await openPacks();assert.equal(await read().isDisabled(),true);assert.equal((await installed()).length,heldCount);
    await page.evaluate(()=>window.actionFixture.releasePackList());await page.waitForFunction(()=>[...document.querySelectorAll('.sticker-packs-panel button')].some(element=>element.textContent==='Read installed packs'&&!element.disabled));assert.equal(await packs().count(),0);await closePacks();
    await page.getByRole('button').filter({hasText:'Alpha chat'}).click();await chooseTopic('Alpha Remote <topic>');await ready();await files();assert.deepEqual(await snapshot(),expectedSnapshot);
    await openPacks();await load();await openFirst();await choices().first().getByRole('button',{name:'Load static preview',exact:true}).click();await decoded();const localeReads=(await details()).length;
    await page.evaluate(()=>window.actionFixture.externalPreferences({locale:'ru'}));await page.setViewportSize({width:375,height:667});await decoded();assert.equal((await details()).length,localeReads);assert.equal(await packPanel().evaluate(element=>element.scrollWidth<=element.clientWidth+1),true);
    await packPanel().locator('.sticker-static-preview img').scrollIntoViewIfNeeded();if(screenshotDir)await page.screenshot({path:join(screenshotDir,'sticker-pack-selected-russian-375.png'),fullPage:true});
    const closePreview=packPanel().getByRole('button',{name:'Закрыть просмотр',exact:true});await reachable(closePreview);await page.keyboard.press('Enter');assert.equal(await packPanel().locator('img').count(),0);await page.keyboard.press('Escape');await packPanel().waitFor({state:'hidden'});
    await page.evaluate(()=>window.actionFixture.externalPreferences({locale:'en'}));await page.setViewportSize({width:1280,height:900});
    // Cold history is independent of the live composer ledger and native support.
    // Fixed pages are explicit; newer rows stay out of an older high-water view.
    await page.evaluate(()=>{window.actionFixture.coldAccountAvailable('Alpha',false);window.actionFixture.capability('stickers',false);window.actionFixture.capability('stickers.send',false);});
    const beforeHistory=(await past()).length,beforeNative=(await installed()).length+(await details()).length;await openHistory();assert.equal((await past()).length,beforeHistory);await savedRead().click();await savedRows().filter({hasText:'Cold saved <destination> 69'}).waitFor();assert.equal(await savedRows().count(),32);
    assert.equal(await history().getByRole('button',{name:/resend|send|jump|conversation/i}).count(),0);assert.equal(await history().locator('img,audio,video').count(),0);
    await page.evaluate(()=>window.actionFixture.newColdSticker('Alpha'));await history().getByRole('button',{name:'Older saved attempts',exact:true}).click();await savedRows().filter({hasText:'Cold saved <destination> 37'}).waitFor();assert.equal(await savedRows().count(),32);assert.equal(await history().getByText('New cold admission <literal>',{exact:true}).count(),0);
    await history().getByRole('button',{name:'Older saved attempts',exact:true}).click();await savedRows().filter({hasText:'Cold saved <destination> 0'}).waitFor();assert.equal(await savedRows().count(),6);
    await history().getByText('Saved state: refused',{exact:true}).waitFor();await history().getByText('Saved state: unknown',{exact:true}).waitFor();await history().getByText('Saved state: sending',{exact:true}).waitFor();await history().getByText('Created: Saved timestamp: -9223372036854775808',{exact:true}).waitFor();
    assert.equal(await history().getByRole('button',{name:'Older saved attempts',exact:true}).count(),0);assert.equal((await installed()).length+(await details()).length,beforeNative);
    if(screenshotDir)await page.screenshot({path:join(screenshotDir,'sticker-past-attempts-desktop.png'),fullPage:true});
    await savedRead().click();await history().getByText('New cold admission <literal>',{exact:true}).waitFor();assert.equal((await past()).at(-1).params.cursor,null);
    await page.evaluate(()=>window.actionFixture.nextPastSticker('malformed'));await savedRead().click();await history().getByRole('status').filter({hasText:'The core could not complete the request.'}).waitFor();assert.equal(await savedRows().count(),0);assert.equal(await history().getByText('No saved attempts were returned on this page.',{exact:true}).count(),0);
    await savedRead().click();await savedRows().filter({hasText:'New cold admission <literal>'}).waitFor();await page.evaluate(()=>window.actionFixture.externalPreferences({locale:'ru'}));await page.setViewportSize({width:375,height:667});
    await history().getByRole('heading',{name:'Прошлые отправки стикеров',exact:true}).waitFor();assert.equal(await history().evaluate(element=>element.scrollWidth<=element.clientWidth+1),true);
    const olderRu=history().getByRole('button',{name:'Более ранние сохранённые попытки',exact:true});await reachable(olderRu);if(screenshotDir)await page.screenshot({path:join(screenshotDir,'sticker-past-attempts-russian-375.png'),fullPage:true});await page.keyboard.press('Enter');await savedRows().filter({hasText:'Cold saved <destination> 38'}).waitFor();assert.equal(await savedRows().count(),32);
    await closeHistory();await page.evaluate(()=>{window.actionFixture.externalPreferences({locale:'en'});window.actionFixture.coldAccountAvailable('Alpha',true);window.actionFixture.capability('stickers',true);window.actionFixture.capability('stickers.send',true);});await page.setViewportSize({width:1280,height:900});
    await openHistory();await page.evaluate(()=>window.actionFixture.nextPastSticker('hold'));await savedRead().click();const heldPast=(await past()).length;await closeHistory();await button('Beta, Fixture, connected').click();await button('Alpha, Fixture, connected').click();await openHistory();assert.equal(await savedRead().isDisabled(),true);assert.equal((await past()).length,heldPast);
    await page.evaluate(()=>window.actionFixture.releasePastSticker());await page.waitForFunction(()=>[...document.querySelectorAll('.sticker-history-panel button')].some(element=>element.textContent==='Read saved attempts'&&!element.disabled));assert.equal(await savedRows().count(),0);await closeHistory();
    await page.evaluate(()=>window.actionFixture.subscriptionMode('error'));const beforeFailed=(await past()).length;await openHistory();await history().getByText('Could not watch saved attempts. Close and reopen this panel.',{exact:true}).waitFor();assert.equal(await savedRead().isDisabled(),true);assert.equal((await past()).length,beforeFailed);await closeHistory();await page.evaluate(()=>window.actionFixture.subscriptionMode('normal'));
    await page.getByRole('button').filter({hasText:'Alpha chat'}).click();await chooseTopic('Alpha Remote <topic>');await ready();await files();assert.deepEqual(await snapshot(),expectedSnapshot);
    const historyText=await page.evaluate(()=>window.actionFixture.pastStickerCalls().map(call=>call.params));assert.ok(historyText.every(params=>Object.keys(params).sort().join(',')==='accountId,cursor,limit'&&params.limit===32));
  }finally{
    if(await packPanel().count())await closePacks();if(await history().count())await closeHistory();
    await page.evaluate(({scope,prefs})=>{window.actionFixture.releasePackList();window.actionFixture.releasePackDetail();window.actionFixture.releasePastSticker();window.actionFixture.releaseThumbnail();window.actionFixture.releaseThumbnailSource();window.actionFixture.releaseSubscriptions();window.actionFixture.subscriptionMode('normal');window.actionFixture.coldAccountAvailable('Alpha',true);window.actionFixture.crowdedComposer(scope,false);window.actionFixture.stickerVideos(false);window.actionFixture.stickerPacks(false);window.actionFixture.stickerPreviews(false);window.actionFixture.stickerSending(false);window.actionFixture.stickerChoices(false);window.actionFixture.externalPreferences(prefs);},{scope,prefs});await page.setViewportSize({width:1280,height:900});
  }
}
