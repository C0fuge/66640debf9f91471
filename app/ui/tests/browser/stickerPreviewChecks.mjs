import { chooseAccountAction } from "./accountActions.mjs";
import assert from "node:assert/strict";
import { join } from "node:path";

// The shared cloud-generated native fixture supplies genuine VP9 metadata and
// decoder events; this renderer helper does not claim App FD/native transport.
export async function loadedStickerVideo(page,panel){
  const video=panel.locator('.sticker-video-preview video');await video.waitFor();
  await page.waitForFunction(()=>{const element=document.querySelector('.sticker-video-preview video');return element&&element.readyState>=2&&element.videoWidth===512&&element.videoHeight===512&&Number.isFinite(element.duration)&&element.duration>0&&element.duration<=3;});
  assert.equal(await video.evaluate(element=>element.controls&&!element.autoplay&&element.paused&&!element.loop),true);
  assert.match(await video.getAttribute('src'),/^blob:/);return video;
}

// Owned synthetic PNGs exercise actual App components, never native Path/FD IO.
export async function checkStickerPreviews({page,screenshotDir,chooseTopic}){
  const panel=()=>page.locator('.sticker-choices-panel'),rows=()=>panel().locator('.sticker-choice-list > li'),preview=()=>panel().locator('.sticker-static-preview');
  const button=name=>page.getByRole('button',{name,exact:true}),source=()=>panel().getByRole('combobox',{name:'Sticker source',exact:true});
  const readButton=()=>panel().getByRole('button',{name:/^(Read stickers|Refresh stickers)$/}),loadButton=()=>rows().first().getByRole('button',{name:'Load static preview',exact:true});
  const calls=()=>page.evaluate(()=>window.actionFixture.thumbnailCalls()),stats=()=>page.evaluate(()=>window.actionFixture.thumbnailStats()),lists=()=>page.evaluate(()=>window.actionFixture.stickerListCalls().length);
  const composer=page.locator('.composer-form textarea'),caption=()=>page.locator('.composer-file-review textarea'),scope={accountId:'Alpha',chatId:'chat',topicId:'forum-remote'};
  const preferences=await page.evaluate(()=>structuredClone(window.actionFixture.preferences().preferences));
  const ready=()=>page.waitForFunction(()=>{const element=document.querySelector('.composer-form textarea');return element&&!element.disabled;});
  async function files(){const disclosure=page.locator('.composer-files .composer-disclosure');if(await disclosure.getAttribute('aria-expanded')!=='true')await disclosure.click();await caption().waitFor();}
  async function open(){await chooseAccountAction(page, "Stickers");await panel().waitFor();}
  async function close(){await panel().getByRole('button',{name:/^(Close stickers|Закрыть стикеры)$/}).click();await panel().waitFor({state:'hidden'});}
  async function read(mode='normal'){await page.evaluate(mode=>window.actionFixture.nextStickerList(mode),mode);await readButton().click();
    await rows().getByRole('heading').filter({hasText:mode==='many'?'Observed sticker 31':mode==='long'?'Long literal <sticker>':'Literal <sticker> 😀'}).waitFor();}
  async function decoded(){await preview().locator('img').waitFor();await page.waitForFunction(()=>{const image=document.querySelector('.sticker-static-preview img');return image&&image.complete&&image.naturalWidth===32&&image.naturalHeight===24;});}
  async function load(){await loadButton().click();await decoded();}
  async function closePreview(){await preview().getByRole('button',{name:'Close preview',exact:true}).click();await preview().waitFor({state:'hidden'});}
  async function settled(){await page.waitForFunction(()=>[...document.querySelectorAll('.sticker-choice-list button')].some(element=>element.textContent==='Load static preview'&&!element.disabled));}
  async function reachable(control){await control.scrollIntoViewIfNeeded();await control.focus();assert.equal(await control.evaluate(element=>{const box=element.getBoundingClientRect(),hit=document.elementFromPoint(box.x+box.width/2,box.y+box.height/2);return !element.disabled&&document.activeElement===element&&(hit===element||element.contains(hit));}),true);}
  const snapshot=()=>page.evaluate(()=>({draft:document.querySelector('.composer-form textarea').value,identities:window.actionFixture.stickerSendIdentities('Alpha'),draftState:window.actionFixture.composerDraft({accountId:'Alpha',chatId:'chat',topicId:'forum-remote'}),caption:document.querySelector('.composer-file-review textarea').value,
    heading:document.querySelector('.thread-heading h2').textContent,reply:document.querySelector('.composer-reply')?.textContent??null,outbox:document.querySelectorAll('.composer-outbox-list > li').length,
    warning:document.querySelector('.composer-warning')?.textContent??null,sends:window.actionFixture.sends().length,writes:window.actionFixture.calls().length,viewer:window.actionFixture.viewerCalls().length}));
  await page.evaluate(()=>{window.actionFixture.stickerChoices(true);window.actionFixture.stickerPreviews(true);});await chooseTopic('Alpha Remote <topic>');await ready();await files();
  const draft=await composer.inputValue(),fileCaption=await caption().inputValue();await page.evaluate(scope=>window.actionFixture.crowdedComposer(scope,true),scope);
  await page.waitForFunction(()=>document.querySelectorAll('.composer-outbox-list > li').length===12);const original=await snapshot();
  try{
    const beforeList=await lists();await open();assert.equal(await lists(),beforeList);assert.equal((await calls()).length,0);await read();assert.equal(await panel().locator('img,audio,video').count(),0);
    await load();assert.equal(await panel().locator('img').count(),1);assert.equal(await panel().locator('audio,video').count(),0);
    let request=(await calls()).at(-1);assert.deepEqual(Object.keys(request.params).sort(),['accountId','previewContext','stickerId']);assert.equal(request.params.accountId,'Alpha');assert.match(request.params.previewContext,/^sticker-preview-/);assert.match(request.params.stickerId,/^issued-recent-/);
    assert.match(await preview().locator('img').getAttribute('src'),/^blob:/);assert.equal((await panel().textContent()).includes(request.params.previewContext),false);
    await preview().locator('img').scrollIntoViewIfNeeded();if(screenshotDir)await page.screenshot({path:join(screenshotDir,'sticker-static-selected-desktop.png'),fullPage:true});
    const opened=await stats();await closePreview();assert.equal(await loadButton().evaluate(element=>document.activeElement===element),true);assert.equal((await stats()).disposed,opened.disposed+1);assert.equal((await stats()).live,0);
    // Preview proof works without favorite authority; the reverse stays readonly.
    await read('readonly');assert.equal(await rows().getByRole('button',{name:'Add to favorites',exact:true}).count(),0);await load();await closePreview();
    await read('noPreview');assert.equal(await rows().getByRole('button',{name:'Load static preview',exact:true}).count(),0);assert.equal(await rows().getByRole('button',{name:'Add to favorites',exact:true}).count(),2);
    await read('many');const noAuto=(await calls()).length;await panel().getByRole('button',{name:'Show more observed stickers',exact:true}).click();await rows().getByRole('heading',{name:'Observed sticker 63',exact:true}).waitFor();assert.equal((await calls()).length,noAuto);assert.equal(await panel().locator('img').count(),0);
    await source().selectOption('favorites');assert.equal((await calls()).length,noAuto);await read();await load();await read();await preview().waitFor({state:'hidden'});assert.equal((await stats()).live,0,'explicit metadata refresh closes the selected image without loading another');
    // No-inventory prop update: Favorites stays supported but a base-cap drop
    // must irrevocably invalidate the original preview proof/list observation.
    await page.evaluate(()=>window.actionFixture.nextThumbnail('hold'));await loadButton().click();let held=(await calls()).length,reads=await lists();
    await page.evaluate(()=>window.actionFixture.thumbnailPropsCapability(false));await page.waitForFunction(()=>document.querySelector('.sticker-choices-panel option[value="recent"]')?.disabled===true);
    assert.equal(await rows().count(),0);await page.evaluate(()=>window.actionFixture.thumbnailPropsCapability(true));await page.waitForFunction(()=>document.querySelector('.sticker-choices-panel option[value="recent"]')?.disabled===false);
    assert.equal(await rows().count(),0);assert.equal(await lists(),reads);await page.evaluate(()=>window.actionFixture.releaseThumbnail());await page.waitForFunction(()=>window.actionFixture.thumbnailStats().live===0);assert.equal((await calls()).length,held);assert.equal(await panel().locator('img').count(),0);
    await read();await load();await closePreview();
    // Unknown favorite outcome never leaves a live image or reuses its read proof.
    await source().selectOption('recent');await read();await load();await rows().first().getByRole('button',{name:'Add to favorites',exact:true}).click();reads=await lists();held=(await calls()).length;
    await page.evaluate(()=>window.actionFixture.nextStickerWrite('unknown'));await panel().getByRole('group',{name:'Confirm favorite change',exact:true}).getByRole('button',{name:'Confirm favorite change',exact:true}).click();
    await panel().getByRole('status').filter({hasText:'Favorites may have changed.'}).waitFor();assert.equal((await stats()).writesWithAttachedImage,0);assert.equal((await stats()).live,0);assert.equal(await panel().locator('img').count(),0);assert.equal(await loadButton().isDisabled(),true);assert.equal(await lists(),reads);assert.equal((await calls()).length,held);
    for(const [mode,notice] of [['kind','Could not load this static sticker preview.'],['large','Could not load this static sticker preview.'],['missing','No static preview was returned for this sticker.'],['error','Could not load this static sticker preview.'],['decode','This static preview cannot be displayed by this app.']]){
      await read();const before=(await calls()).length;await page.evaluate(mode=>window.actionFixture.nextThumbnail(mode),mode);await loadButton().click();await preview().getByRole('status').filter({hasText:notice}).waitFor();assert.equal((await calls()).length,before+1);assert.equal(await preview().locator('img').count(),0);assert.equal((await stats()).live,0);await closePreview();
    }
    await read();await page.evaluate(()=>window.actionFixture.expireThumbnailProofs());await loadButton().click();await preview().getByRole('status').filter({hasText:'This sticker observation changed or a media preview is busy.'}).waitFor();await closePreview();
    // Closing while actual source creation is held closes the native descriptor,
    // retains the shared lane across remount, and disposes the late owned source.
    await read();await page.evaluate(()=>window.actionFixture.nextThumbnailSource('hold'));const priorSource=await stats();await loadButton().click();await page.waitForFunction(count=>window.actionFixture.thumbnailStats().sourceCalls===count+1,priorSource.sourceCalls);
    await closePreview();assert.equal((await stats()).live,0);await close();await open();await read();assert.equal(await loadButton().isDisabled(),true);
    await page.evaluate(()=>window.actionFixture.releaseThumbnailSource());await settled();assert.equal(await panel().locator('img').count(),0);assert.equal((await stats()).disposed,priorSource.disposed+1);assert.equal((await stats()).unsafeRevocations,0);
    // Held descriptor after source change and A→B→A is never adopted/retried.
    await page.evaluate(()=>window.actionFixture.nextThumbnail('hold'));await loadButton().click();held=(await calls()).length;await source().selectOption('favorites');assert.equal(await panel().locator('img').count(),0);await close();
    await button('Beta, Fixture, connected').click();await button('Alpha, Fixture, connected').click();await page.getByRole('button').filter({hasText:'Alpha chat'}).click();await chooseTopic('Alpha Remote <topic>');await ready();await files();await open();await read();assert.equal(await loadButton().isDisabled(),true);
    await page.evaluate(()=>window.actionFixture.releaseThumbnail());await settled();assert.equal((await calls()).length,held);assert.equal((await stats()).live,0);assert.equal(await panel().locator('img').count(),0);await read('long');await load();
    const localeCalls=(await calls()).length;await page.evaluate(()=>window.actionFixture.externalPreferences({locale:'ru'}));await page.setViewportSize({width:375,height:667});await preview().getByRole('heading',{name:'Статичный просмотр стикера',exact:true}).waitFor();await decoded();
    assert.equal((await calls()).length,localeCalls);assert.equal(await panel().evaluate(element=>element.scrollWidth<=element.clientWidth+1),true);await preview().locator('img').scrollIntoViewIfNeeded();
    if(screenshotDir)await page.screenshot({path:join(screenshotDir,'sticker-static-selected-russian-375.png'),fullPage:true});
    const closeRu=preview().getByRole('button',{name:'Закрыть просмотр',exact:true});await reachable(closeRu);await page.keyboard.press('Enter');assert.equal(await rows().first().getByRole('button',{name:'Загрузить статичный просмотр',exact:true}).evaluate(element=>document.activeElement===element),true);
    await page.keyboard.press('Escape');await panel().waitFor({state:'hidden'});await page.evaluate(()=>window.actionFixture.externalPreferences({locale:'en'}));await page.setViewportSize({width:1280,height:900});await ready();assert.deepEqual(await snapshot(),original);assert.equal((await stats()).unsafeRevocations,0);
    // VIDEO has its independent proof and one explicit selected load. Grid,
    // paging, hover, source metadata, TGS and locale never start clip IO.
    await page.evaluate(()=>window.actionFixture.stickerVideos(true));const clips=()=>page.evaluate(()=>window.actionFixture.clipCalls());const beforeClips=(await clips()).length;
    await open();await read();assert.equal((await clips()).length,beforeClips);assert.equal(await rows().nth(1).getByRole('button',{name:'Load video',exact:true}).count(),0);
    await read('many');await panel().getByRole('button',{name:'Show more observed stickers',exact:true}).click();assert.equal((await clips()).length,beforeClips);await read();
    const loadVideo=()=>rows().first().getByRole('button',{name:'Load video',exact:true});await rows().first().hover();assert.equal((await clips()).length,beforeClips);
    await loadVideo().click();let video=await loadedStickerVideo(page,panel());let clip=(await clips()).at(-1);
    assert.deepEqual(Object.keys(clip.params).sort(),['accountId','clipContext','stickerId']);assert.equal(clip.params.accountId,'Alpha');assert.match(clip.params.clipContext,/^choices-.*-clip$/);
    await reachable(video);await page.keyboard.press('Space');await page.waitForFunction(()=>document.querySelector('.sticker-video-preview video')?.paused===false);
    await page.keyboard.press('Space');await page.waitForFunction(()=>document.querySelector('.sticker-video-preview video')?.paused===true);
    await video.evaluate(element=>{element.currentTime=Math.min(.35,element.duration/2);});await page.waitForFunction(()=>{const element=document.querySelector('.sticker-video-preview video');return element&&!element.seeking&&element.currentTime>0;});
    await panel().getByRole('checkbox',{name:'Loop video',exact:true}).check();assert.equal(await video.evaluate(element=>element.loop),true);
    await closePreview();assert.equal(await loadVideo().evaluate(element=>document.activeElement===element),true);assert.equal((await stats()).live,0);
    // Held source and late descriptor retain the actual common lane and never
    // attach a decoder after Close/source/account replacement.
    await page.evaluate(()=>window.actionFixture.nextThumbnailSource('hold'));const mint=(await stats()).sourceCalls;await loadVideo().click();await page.waitForFunction(count=>window.actionFixture.thumbnailStats().sourceCalls===count+1,mint);
    await closePreview();await close();await open();await read();assert.equal(await loadVideo().isDisabled(),true);await page.evaluate(()=>window.actionFixture.releaseThumbnailSource());await settled();assert.equal(await panel().locator('video').count(),0);
    await page.evaluate(()=>window.actionFixture.nextClip('hold'));await loadVideo().click();const heldClips=(await clips()).length;await source().selectOption('favorites');await close();
    await button('Beta, Fixture, connected').click();await button('Alpha, Fixture, connected').click();await page.getByRole('button').filter({hasText:'Alpha chat'}).click();await chooseTopic('Alpha Remote <topic>');await ready();await files();await open();await read();
    assert.equal(await loadVideo().isDisabled(),true);await page.evaluate(()=>window.actionFixture.releaseClip());await settled();assert.equal((await clips()).length,heldClips);assert.equal(await panel().locator('video').count(),0);assert.equal((await stats()).live,0);
    for(const [mode,notice] of [['kind','Could not load this video sticker.'],['large','Could not load this video sticker.'],['missing','No video was returned for this sticker.'],['error','Could not load this video sticker.'],['decode','This video sticker cannot be played by this app.']]){
      await page.evaluate(mode=>window.actionFixture.nextClip(mode),mode);await loadVideo().click();await preview().getByRole('status').filter({hasText:notice}).waitFor();assert.equal(await preview().locator('video').count(),0);assert.equal((await stats()).live,0);await closePreview();
    }
    await loadVideo().click();await loadedStickerVideo(page,panel());await source().selectOption('favorites');assert.equal(await panel().locator('video').count(),0);assert.equal((await stats()).live,0);await read();
    await loadVideo().click();video=await loadedStickerVideo(page,panel());await rows().first().getByRole('button',{name:'Remove from favorites',exact:true}).click();await panel().getByRole('group',{name:'Confirm favorite change',exact:true}).getByRole('button',{name:'Confirm favorite change',exact:true}).click();
    await panel().getByRole('status').filter({hasText:'Favorite change confirmed.'}).waitFor();assert.equal((await stats()).writesWithAttachedImage,0);assert.equal((await stats()).live,0);assert.equal(await panel().locator('video').count(),0);
    await source().selectOption('recent');await read();await loadVideo().click();video=await loadedStickerVideo(page,panel());const ruClips=(await clips()).length;
    await page.evaluate(()=>window.actionFixture.externalPreferences({locale:'ru'}));await page.setViewportSize({width:375,height:667});await preview().getByRole('heading',{name:'Просмотр видеостикера',exact:true}).waitFor();
    assert.equal((await clips()).length,ruClips);assert.equal(await panel().evaluate(element=>element.scrollWidth<=element.clientWidth+1),true);await reachable(video);await reachable(panel().getByRole('checkbox',{name:'Повторять видео',exact:true}));
    if(screenshotDir)await page.screenshot({path:join(screenshotDir,'sticker-video-russian-375.png'),fullPage:true});
    await reachable(preview().getByRole('button',{name:'Закрыть просмотр',exact:true}));await page.keyboard.press('Enter');assert.equal(await rows().first().getByRole('button',{name:'Загрузить видео',exact:true}).evaluate(element=>document.activeElement===element),true);
    await page.keyboard.press('Escape');await panel().waitFor({state:'hidden'});await page.evaluate(()=>{window.actionFixture.externalPreferences({locale:'en'});window.actionFixture.stickerVideos(false);});await page.setViewportSize({width:1280,height:900});await ready();await files();assert.deepEqual(await snapshot(),original);assert.equal((await stats()).unsafeRevocations,0);

  }finally{
    if(await panel().count())await close();await page.evaluate(({scope,preferences})=>{window.actionFixture.releaseClip();window.actionFixture.releaseThumbnail();window.actionFixture.releaseThumbnailSource();window.actionFixture.stickerVideos(false);window.actionFixture.crowdedComposer(scope,false);window.actionFixture.stickerPreviews(false);window.actionFixture.stickerChoices(false);window.actionFixture.externalPreferences(preferences);},{scope,preferences});await page.setViewportSize({width:1280,height:900});
  }
  await ready();assert.equal(await composer.inputValue(),draft);assert.equal(await caption().inputValue(),fileCaption);
}
