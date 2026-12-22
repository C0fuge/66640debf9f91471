import { chooseAccountAction } from "./accountActions.mjs";
import assert from 'node:assert/strict';
import { join } from 'node:path';

// Synthetic original d→Option<p> receipts and target-only writes. This does not
// substitute for actual native Archive, original-reference or drain evidence.
export async function checkStickerPackManagement({page,screenshotDir,chooseTopic}){
  const button=name=>page.getByRole('button',{name,exact:true}),source=()=>page.locator('.sticker-choices-panel:not(.sticker-packs-panel)'),pack=()=>page.locator('.sticker-packs-panel');
  const rows=()=>source().locator('.sticker-choice-list > li'),readSource=()=>source().getByRole('button',{name:/^(Read stickers|Refresh stickers)$/});
  const readSelected=()=>pack().getByRole('button',{name:'Read selected pack',exact:true}),readInstalled=()=>pack().getByRole('button',{name:/^(Read installed packs|Refresh installed packs)$/});
  const confirm=()=>pack().getByRole('group',{name:'Confirm pack change',exact:true}),associated=()=>page.evaluate(()=>window.actionFixture.associatedPackCalls()),writes=()=>page.evaluate(()=>window.actionFixture.packManagementCalls());
  const lists=()=>page.evaluate(()=>window.actionFixture.stickerListCalls()),installed=()=>page.evaluate(()=>window.actionFixture.installedPackCalls()),stats=()=>page.evaluate(()=>window.actionFixture.packManagementStats());
  const prefs=await page.evaluate(()=>structuredClone(window.actionFixture.preferences().preferences)),scope={accountId:'Alpha',chatId:'chat',topicId:'forum-remote'};
  const ready=()=>page.waitForFunction(()=>{const element=document.querySelector('.composer-form textarea');return element&&!element.disabled;});
  async function files(){const disclosure=page.locator('.composer-files .composer-disclosure');if(await disclosure.getAttribute('aria-expanded')!=='true')await disclosure.click();await page.locator('.composer-file-review textarea').waitFor();}
  const snapshot=()=>page.evaluate(()=>({draft:document.querySelector('.composer-form textarea').value,caption:document.querySelector('.composer-file-review textarea').value,heading:document.querySelector('.thread-heading h2').textContent,
    reply:document.querySelector('.composer-reply')?.textContent??null,warning:document.querySelector('.composer-warning')?.textContent??null,outbox:document.querySelectorAll('.composer-outbox-list > li').length,
    receipts:[...document.querySelectorAll('.composer-stickers .sticker-send-receipt')].map(element=>element.textContent),sends:window.actionFixture.stickerSendCalls().length,frames:window.actionFixture.stickerFrameCount(),textSends:window.actionFixture.sends().length}));
  async function openSource(){await chooseAccountAction(page, "Stickers");await source().waitFor();}
  async function load(mode='normal'){await page.evaluate(mode=>window.actionFixture.nextStickerList(mode),mode);await readSource().click();await rows().getByRole('heading',{name:'Literal <sticker> 😀',exact:true}).waitFor();}
  async function closeSource(){await source().getByRole('button',{name:/^(Close stickers|Закрыть стикеры)$/}).click();await source().waitFor({state:'hidden'});}
  async function closePack(){await pack().getByRole('button',{name:/^(Close stickers|Закрыть стикеры)$/}).click();await pack().waitFor({state:'hidden'});}
  async function inspect(index=0){const before=(await associated()).length;await rows().nth(index).getByRole('button',{name:'Associated pack',exact:true}).click();await pack().waitFor();assert.equal((await associated()).length,before,'opening does not auto-read');}
  async function detail(mode='normal',title='Associated <ordinary pack>'){await page.evaluate(mode=>window.actionFixture.nextAssociated(mode),mode);await readSelected().click();await pack().getByRole('heading',{name:title,exact:true}).waitFor();}
  async function choose(action='Install this pack'){await pack().getByRole('button',{name:action,exact:true}).click();await confirm().waitFor();await page.waitForFunction(()=>document.querySelector('.sticker-pack-confirmation button')===document.activeElement);}
  async function submit(mode='normal'){await page.evaluate(mode=>window.actionFixture.nextPackManagement(mode),mode);const before=(await writes()).length;await confirm().getByRole('button',{name:'Confirm pack change',exact:true}).click();await page.waitForFunction(count=>window.actionFixture.packManagementCalls().length===count+1,before);}
  async function confirmGeometry(){const observed=await page.waitForFunction(()=>{
    const group=document.querySelector('.sticker-pack-confirmation'),body=group?.closest('.account-dialog-body'),warning=group?.querySelector('.pack-install-warning'),actions=group?.querySelectorAll('button');if(!body||!warning||actions?.length!==2)return false;
    const clip=body.getBoundingClientRect();const visible=element=>{const box=element.getBoundingClientRect(),hit=document.elementFromPoint(box.x+box.width/2,box.y+box.height/2);return box.top>=Math.max(0,clip.top)-1&&box.bottom<=Math.min(innerHeight,clip.bottom)+1&&box.left>=0&&box.right<=innerWidth+1&&(hit===element||element.contains(hit));};
    return visible(warning)&&visible(actions[0])&&visible(actions[1])&&document.activeElement===actions[0];
  });assert.equal(await observed.jsonValue(),true);}
  await page.evaluate(()=>{window.actionFixture.stickerChoices(true);window.actionFixture.stickerSending(true);window.actionFixture.stickerPreviews(true);window.actionFixture.stickerPacks(true);window.actionFixture.packManagement(true);});
  await chooseTopic('Alpha Remote <topic>');await ready();await files();await page.evaluate(scope=>window.actionFixture.crowdedComposer(scope,true),scope);await page.waitForFunction(()=>document.querySelectorAll('.composer-outbox-list > li').length===12);const original=await snapshot();
  try{
    await openSource();await load('readonly');assert.equal(await rows().getByRole('button',{name:'Add to favorites',exact:true}).count(),0);await inspect();await detail();
    let request=(await associated()).at(-1);assert.deepEqual(Object.keys(request.params).sort(),['accountId','choicePackContext','stickerId']);assert.match(request.params.choicePackContext,/^choice-pack-/);assert.match(request.params.stickerId,/^issued-recent-/);assert.equal(await pack().getByRole('button',{name:/favorites/}).count(),0);
    await pack().getByRole('button',{name:'Install this pack',exact:true}).waitFor();assert.equal((await pack().textContent()).includes(request.params.choicePackContext),false);await closePack();
    // The genuinely issued second d has None association, not an empty or
    // uninstalled pack. No synthetic native pack read is issued for this case.
    const native=(await stats()).associatedNativeReads;await inspect(1);await readSelected().click();await pack().getByText('The associated pack is unavailable for this sticker observation.',{exact:true}).waitFor();assert.equal((await stats()).associatedNativeReads,native);assert.equal(await pack().getByRole('button',{name:/^(Install|Remove) this pack$/}).count(),0);await closePack();
    for(const mode of ['unknown','readonly']){await inspect();await detail(mode);assert.equal(await pack().getByRole('button',{name:/^(Install|Remove) this pack$/}).count(),0);await closePack();}
    await inspect();await page.evaluate(()=>window.actionFixture.nextAssociated('malformed'));await readSelected().click();await pack().getByText('The core could not complete the request.',{exact:true}).waitFor();assert.equal(await pack().getByText('The associated pack is unavailable for this sticker observation.',{exact:true}).count(),0);await closePack();
    await inspect();await detail();await pack().getByRole('list',{name:'Pack sticker observations',exact:true}).locator('li').first().getByRole('button',{name:'Load static preview',exact:true}).click();
    await page.waitForFunction(()=>{const image=document.querySelector('.sticker-packs-panel img');return image&&image.complete&&image.naturalWidth===32;});
    await choose();await confirmGeometry();const beforeCancel=(await writes()).length;await page.keyboard.press('Enter');await confirm().waitFor({state:'hidden'});assert.equal((await writes()).length,beforeCancel);
    await choose();await confirmGeometry();await confirm().getByText('Telegram may archive older sticker packs when this pack is installed. This view cannot list affected packs.',{exact:true}).waitFor();
    if(screenshotDir)await page.screenshot({path:join(screenshotDir,'sticker-pack-install-confirmation-desktop.png'),fullPage:true});
    const beforeReads={associated:(await associated()).length,installed:(await installed()).length,choices:(await lists()).length};await submit('archive');await pack().getByText('Requested pack state confirmed. Read installed packs for current observations.',{exact:true}).waitFor();
    let write=(await writes()).at(-1);assert.deepEqual(Object.keys(write.params).sort(),['accountId','installed','managementContext','packId']);assert.equal(write.params.installed,true);assert.match(write.params.managementContext,/^pack-management-/);assert.match(write.params.packId,/^original-associated-pack-/);
    assert.equal((await stats()).writesWithAttachedImage,0);assert.equal(await page.evaluate(()=>window.actionFixture.thumbnailStats().live),0);assert.equal(await pack().locator('img').count(),0);assert.equal(await pack().getByRole('button',{name:/retry|unarchive|send again/i}).count(),0);
    assert.deepEqual({associated:(await associated()).length,installed:(await installed()).length,choices:(await lists()).length},beforeReads);assert.equal(await readSelected().isDisabled(),true,'old choice proof cannot revive after management admission');
    await readInstalled().click();const installedRow=pack().getByRole('list',{name:'Installed sticker pack observations',exact:true}).locator('li').filter({hasText:'Associated <ordinary pack>'});await installedRow.getByRole('heading',{name:'Associated <ordinary pack>',exact:true}).waitFor();
    await installedRow.getByRole('button',{name:'Open sticker pack',exact:true}).click();await pack().getByText('Observed as installed',{exact:true}).waitFor();await choose('Remove this pack');assert.equal(await confirm().locator('.pack-install-warning').count(),0);await submit('unknown');
    await pack().getByText('The pack state may have changed. Read installed packs before another change.',{exact:true}).waitFor();assert.equal((await writes()).at(-1).params.installed,false);assert.equal(await pack().getByRole('button',{name:/retry|install this pack|remove this pack/i}).count(),0);await closePack();assert.equal(await rows().first().getByRole('button',{name:'Associated pack',exact:true}).isDisabled(),true);await closeSource();assert.deepEqual(await snapshot(),original);
    await openSource();await load();await page.evaluate(()=>window.actionFixture.subscriptionMode('error'));const deniedReads=(await associated()).length;await inspect();await pack().getByText('Could not watch account changes. Close and reopen stickers.',{exact:true}).waitFor();assert.equal(await readSelected().isDisabled(),true);assert.equal((await associated()).length,deniedReads);await closePack();await closeSource();await page.evaluate(()=>window.actionFixture.subscriptionMode('normal'));
    // Held associated read: Close/new selection does not unlock an actual lane,
    // and releasing an old result never auto-adopts or dispatches another read.
    await openSource();await load();await inspect();await page.evaluate(()=>window.actionFixture.nextAssociated('hold'));await readSelected().click();const heldRead=(await associated()).length;await closePack();await inspect();assert.equal(await readSelected().isDisabled(),true);await page.evaluate(()=>window.actionFixture.releaseAssociated());
    await page.waitForFunction(()=>[...document.querySelectorAll('.sticker-packs-panel button')].some(element=>element.textContent==='Read selected pack'&&!element.disabled));assert.equal((await associated()).length,heldRead);assert.equal(await pack().getByRole('heading',{name:'Associated <ordinary pack>',exact:true}).count(),0);await closePack();await closeSource();
    // One real pending write persists across dialog/account removal; neither the
    // reopened metadata panel nor composer can admit a concurrent new write.
    await openSource();await load();await inspect();await detail();await choose();await submit('hold');await pack().getByText('A sticker write is still pending for this account.',{exact:true}).waitFor();const heldWrite=(await writes()).length;await closePack();await closeSource();
    await button("Attach").click();
    assert.equal(await button("Choose a sticker to send").isDisabled(),true);
    await page.keyboard.press("Escape");
    await button('Beta, Fixture, connected').click();await button('Alpha, Fixture, connected').click();await chooseAccountAction(page, "Sticker packs");await pack().getByText('A sticker write is still pending for this account.',{exact:true}).waitFor();assert.equal(await readInstalled().isDisabled(),true);
    await page.evaluate(()=>window.actionFixture.releasePackManagement());await page.waitForFunction(()=>[...document.querySelectorAll('.sticker-packs-panel button')].some(element=>element.textContent==='Read installed packs'&&!element.disabled));assert.equal((await writes()).length,heldWrite);assert.equal(await pack().getByText('Requested pack state confirmed. Read installed packs for current observations.',{exact:true}).count(),0,'old closed writer result is not adopted by replacement view');await closePack();
    await page.getByRole('button').filter({hasText:'Alpha chat'}).click();await chooseTopic('Alpha Remote <topic>');await ready();await files();assert.deepEqual(await snapshot(),original);
    // A new explicit reread observes installed=true; refusal and malformed result
    // remain distinct, and no automatic read/retry follows either outcome.
    for(const mode of ['refused','malformed']){await openSource();await load();await inspect();await detail();await choose('Remove this pack');const before=(await associated()).length;await submit(mode);
      await pack().getByText(mode==='refused'?'This account does not support this action. Read installed packs before another change.':'The pack state may have changed. Read installed packs before another change.',{exact:true}).waitFor();assert.equal((await associated()).length,before);await closePack();await closeSource();}
    // Composer-origin discovery preserves the genuine reply/destination and
    // renders one shared confirmation, never a second inert parent copy.
    await button('Attach').click();await button('Choose a sticker to send').click();await source().waitFor();await load();await inspect();await detail();
    const composerRead=(await associated()).at(-1).params;assert.deepEqual(composerRead.sendTarget.thread,scope);assert.ok(composerRead.sendTarget.replyTo.ownerContext);
    await pack().getByRole('list',{name:'Pack sticker observations',exact:true}).locator('li').first().getByRole('button',{name:'Send this sticker',exact:true}).click();
    await page.locator('.sticker-send-confirmation').waitFor();assert.equal(await page.locator('.sticker-send-confirmation').count(),1);await page.waitForFunction(()=>document.querySelector('.sticker-send-confirmation button')===document.activeElement);
    const beforeCancelSend=await page.evaluate(()=>window.actionFixture.stickerSendCalls().length);await page.keyboard.press('Enter');await page.locator('.sticker-send-confirmation').waitFor({state:'hidden'});assert.equal(await page.evaluate(()=>window.actionFixture.stickerSendCalls().length),beforeCancelSend);await closePack();await closeSource();assert.deepEqual(await snapshot(),original);
    // A fresh observed install confirmation retains a long literal title while
    // locale/short-viewport layout changes. Neither change performs any IO.
    const longTitle='Literal <pack> '+('длинное название '.repeat(12));await page.evaluate(title=>window.actionFixture.associatedPackTitle(title),longTitle);
    await openSource();await load();await inspect();await detail('normal',longTitle);await choose();const readsBeforeLocale=(await associated()).length,writesBeforeLocale=(await writes()).length;
    await page.evaluate(()=>window.actionFixture.externalPreferences({locale:'ru'}));await page.setViewportSize({width:375,height:667});const ru=pack().getByRole('group',{name:'Подтвердить изменение набора',exact:true});await ru.getByText(longTitle,{exact:true}).waitFor();
    await confirmGeometry();assert.equal((await associated()).length,readsBeforeLocale);assert.equal((await writes()).length,writesBeforeLocale);assert.equal(await pack().evaluate(element=>element.scrollWidth<=element.clientWidth+1),true);
    if(screenshotDir)await page.screenshot({path:join(screenshotDir,'sticker-pack-install-confirmation-russian-375.png'),fullPage:true});
    const submitRu=ru.getByRole('button',{name:'Подтвердить изменение набора',exact:true});await submitRu.focus();assert.equal(await submitRu.evaluate(element=>{const box=element.getBoundingClientRect(),hit=document.elementFromPoint(box.x+box.width/2,box.y+box.height/2);return document.activeElement===element&&(hit===element||element.contains(hit));}),true);
    await page.evaluate(()=>window.actionFixture.nextPackManagement('unknown'));await page.keyboard.press('Enter');await pack().getByText('Состояние набора могло измениться. Загрузите установленные наборы перед следующим изменением.',{exact:true}).waitFor();assert.equal((await writes()).length,writesBeforeLocale+1);assert.equal(await pack().getByRole('button',{name:/повтор|retry/i}).count(),0);await closePack();await closeSource();
    await page.evaluate(()=>window.actionFixture.externalPreferences({locale:'en'}));await page.setViewportSize({width:1280,height:900});await ready();assert.deepEqual(await snapshot(),original);
  }finally{
    if(await pack().count())await closePack();if(await source().count())await closeSource();
    await page.evaluate(({scope,prefs})=>{window.actionFixture.associatedPackTitle('Associated <ordinary pack>');window.actionFixture.releaseAssociated();window.actionFixture.releasePackManagement();window.actionFixture.releaseSubscriptions();window.actionFixture.subscriptionMode('normal');window.actionFixture.crowdedComposer(scope,false);window.actionFixture.packManagement(false);window.actionFixture.stickerPacks(false);window.actionFixture.stickerPreviews(false);window.actionFixture.stickerSending(false);window.actionFixture.stickerChoices(false);window.actionFixture.externalPreferences(prefs);},{scope,prefs});await page.setViewportSize({width:1280,height:900});
  }
}
