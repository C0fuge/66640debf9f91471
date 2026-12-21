import { pressThreadAction, threadAction } from "./threadActions.mjs";
import assert from "node:assert/strict";
import { join } from "node:path";
import { checkCachedAudioPlaylist } from "./cachedAudioPlaylistChecks.mjs";
import { checkPersistentAudio } from "./persistentAudioChecks.mjs";
import { checkCachedGalleryActions } from "./cachedGalleryActionsChecks.mjs";
import { checkCachedImageControls } from "./cachedImageControlsChecks.mjs";
import { checkCachedFullscreen, checkStaleFullscreenSettlement, ownsCachedFullscreen } from "./cachedFullscreenChecks.mjs";

// Explicitly synthetic Blob transport. App FD containment/native scheme/CSP and
// native WebKit seeking have a separate actual native verification gate.
export async function checkCachedMedia({page,screenshotDir,chooseTopic}){
  const button=name=>page.getByRole("button",{name,exact:true}),dialog=()=>page.locator('.cached-media-viewer');
  const composer=page.locator('.composer-form textarea'),caption=()=>page.locator('.composer-file-review textarea');
  const scope={accountId:"Alpha",chatId:"chat",topicId:"forum-remote"},preferences=await page.evaluate(()=>structuredClone(window.actionFixture.preferences().preferences));
  const calls=()=>page.evaluate(()=>window.actionFixture.viewerCalls()),closes=()=>page.evaluate(()=>window.actionFixture.viewerCloses());
  const resources=()=>page.evaluate(()=>window.actionFixture.viewerResourceStats());
  const ready=()=>page.waitForFunction(()=>{const element=document.querySelector('.composer-form textarea');return element&&!element.disabled;});
  async function files(){const disclosure=page.locator('.composer-files .composer-disclosure');if(await disclosure.getAttribute('aria-expanded')!=="true")await disclosure.click();await caption().waitFor();}
  async function bottom(){const scroll=page.locator('.thread-scroll');await scroll.focus();await page.keyboard.press("End");await page.getByText("Synthetic cached uncached caption",{exact:true}).waitFor();}
  const row=id=>page.locator(`[data-message-id="viewer-${id}"]`);
  const openButton=(id,member)=> (member ? row(id).getByRole("listitem",{name:`Attachment ${member}`,exact:true}) : row(id))
    .getByRole("button",{name:"Open saved media",exact:true});
  async function open(id,member){await bottom();const control=openButton(id,member);await control.scrollIntoViewIfNeeded();await control.click();await dialog().waitFor();}
  async function close(){await dialog().getByRole("button",{name:/^(Close viewer|Закрыть просмотр)$/,exact:true}).click();await dialog().waitFor({state:"hidden"});}
  const snapshot=()=>page.evaluate(()=>({draft:document.querySelector('.composer-form textarea').value,caption:document.querySelector('.composer-file-review textarea').value,
    heading:document.querySelector('.thread-heading h2').textContent,reply:document.querySelector('.composer-reply')?.textContent??null,
    outbox:document.querySelectorAll('.composer-outbox-list > li').length,warning:document.querySelector('.composer-warning')?.textContent??null,
    sends:window.actionFixture.sends().length,mutations:window.actionFixture.calls().length}));
  assert.equal(await page.getByRole("button",{name:"Open saved media",exact:true}).count(),0,"ordinary browser transport exposes no cached viewer source");
  await page.evaluate(()=>window.actionFixture.cachedViewer(true));await chooseTopic("Alpha Remote <topic>");await ready();await files();
  const draft=await composer.inputValue(),fileCaption=await caption().inputValue();await page.evaluate(scope=>window.actionFixture.crowdedComposer(scope,true),scope);
  await page.waitForFunction(()=>document.querySelectorAll('.composer-outbox-list > li').length===12);const original=await snapshot();
  try{
    await bottom();assert.equal(await page.locator('img,audio,video').count(),0,"attachment metadata never auto-loads viewer bytes");assert.equal((await calls()).length,0);
    const spoiler=row("spoiler");assert.equal(await spoiler.getByRole("button",{name:"Open saved media",exact:true}).count(),0);
    await spoiler.getByRole("button",{name:"Reveal attachment details",exact:true}).click();assert.equal((await calls()).length,0,"reveal is metadata-only");
    await spoiler.getByRole("button",{name:"Open saved media",exact:true}).waitFor();
    if(await threadAction(page,"Pinned messages").count()){await pressThreadAction(page,"Pinned messages");
      await page.locator('.pinned-panel').waitFor();assert.equal(await page.locator('.pinned-panel').getByRole("button",{name:"Open saved media",exact:true}).count(),0,"a remote preview has no media IO authority");
      await page.locator('.pinned-panel').getByRole("button",{name:"Close panel",exact:true}).click();}
    for(const [kind,tag] of [["image","img"],["audio","audio"],["video","video"]]){
      const beforePlayer=await resources(),beforeOpen=(await calls()).length,beforeClose=(await closes()).length;
      await open(kind);await dialog().locator(tag).waitFor();
      if(kind==="image")await page.waitForFunction(()=>{const image=document.querySelector('.cached-media-viewer img');return image&&image.complete&&image.naturalWidth===32;});
      else await page.waitForFunction(tag=>{const player=document.querySelector('.cached-media-viewer '+tag);return player&&player.readyState>=1;},tag);
      const source=await dialog().locator(tag).getAttribute('src');assert.match(source,/^blob:/,"only fixture-issued Blob source is used in Chromium UX");
      // The real App fixture runs under React StrictMode: newly mounted host
      // refs detach/reattach without another JSX src update. Decoding above
      // must survive that replay using the same live owned resource/session.
      const afterPlayer=await resources();assert.equal(afterPlayer.sourceCalls,beforePlayer.sourceCalls+1);assert.equal(afterPlayer.created,beforePlayer.created+1);
      assert.equal(afterPlayer.disposed,beforePlayer.disposed);assert.equal((await calls()).length,beforeOpen+1);assert.equal((await closes()).length,beforeClose);
      const request=(await calls()).at(-1).params;assert.equal(request.thread.topicId,"forum-remote");assert.equal(request.selection.messageId,"viewer-"+kind);assert.match(request.selection.rowKey,/^2000[0-2]$/);
      assert.equal(request.selection.ownerContext.accountId,"Alpha");assert.match(request.selection.ownerContext.contextToken,/^[a-f0-9]{32}$/);
      assert.equal((await dialog().textContent()).includes("ch-media:"),false);assert.equal((await dialog().textContent()).includes("blob:"),false);assert.equal(await dialog().locator('script,iframe,a').count(),0);
      if(kind==="image"){
        await checkCachedImageControls({page,dialog:dialog(),screenshotDir});
        assert.equal(await dialog().locator('img').getAttribute('src'),source);
        assert.deepEqual(await resources(),afterPlayer,"local image transforms use the same decoded source");
        assert.equal((await calls()).length,beforeOpen+1);
        assert.equal((await closes()).length,beforeClose);
      }else{
        assert.equal(await dialog().getByRole("group",{name:"Image controls",exact:true}).count(),0);
        assert.equal(await dialog().locator(tag).getAttribute('autoplay'),null);
        assert.equal(await dialog().locator(tag).evaluate(element=>element.controls&&element.paused),true,"native player controls do not autoplay");
      }
      if(kind==="video"){
        const video=dialog().locator('video');
        assert.equal(await video.evaluate(element=>{const box=element.getBoundingClientRect();return box.width>=240&&box.height>=160;}),true,
          "even a tiny saved video has room for usable native player controls");
        await video.evaluate(element=>{element.dataset.fixturePlayed="false";element.addEventListener('playing',()=>{element.dataset.fixturePlayed="true";},{once:true});});
        await video.focus();assert.equal(await video.evaluate(element=>document.activeElement===element),true);
        await page.keyboard.press('Space');await page.waitForFunction(()=>document.querySelector('.cached-media-viewer video')?.dataset.fixturePlayed==="true");
        await video.evaluate(element=>element.pause());
      }
      if(kind==="audio") assert.equal(await dialog().getByRole("button",{name:"Full screen",exact:true}).count(),0);
      else {
        const beforeFullscreen=await resources();
        await checkCachedFullscreen({page,dialog:dialog(),kind,screenshotDir});
        assert.deepEqual(await resources(),beforeFullscreen,"fullscreen does not request, recreate or release the original source");
        assert.equal((await calls()).length,beforeOpen+1);assert.equal((await closes()).length,beforeClose);
      }
      assert.deepEqual(await snapshot(),original);if(screenshotDir)await page.screenshot({path:join(screenshotDir,`cached-${kind}-synthetic-desktop.png`),fullPage:true});
      if(kind==="audio"){
        const before=await resources();await page.evaluate(()=>window.actionFixture.externalPreferences({locale:"ru"}));await page.setViewportSize({width:375,height:667});
        assert.equal(await dialog().locator('audio').getAttribute('src'),source);assert.equal(await dialog().locator('audio').evaluate(element=>element.paused&&!element.autoplay&&element.readyState>=1),true);
        assert.equal((await resources()).created,before.created);if(screenshotDir)await page.screenshot({path:join(screenshotDir,"cached-audio-owned-blob-russian-375.png"),fullPage:true});
        await page.evaluate(()=>window.actionFixture.externalPreferences({locale:"en"}));await page.setViewportSize({width:1280,height:900});
      }
      const count=(await closes()).length;
      if(kind==="video") {
        await dialog().getByRole("button",{name:"Full screen",exact:true}).click();
        await ownsCachedFullscreen(page);
        await dialog().getByRole("button",{name:"Close viewer",exact:true}).focus();
        await page.keyboard.press("Space");
        await dialog().waitFor({state:"hidden"});
      } else await close();
      await page.waitForFunction(count=>window.actionFixture.viewerCloses().length===count+1,count);assert.equal(await page.evaluate(()=>window.actionFixture.viewerLive()),0);
      await ownsCachedFullscreen(page,false);
      const after=await resources();assert.equal(after.disposed,after.created);assert.equal(after.unsafeRevocations,0,"player src is detached before every owned URL revocation");
    }
    const galleryBaseline=(await calls()).length,historyBaseline=await page.evaluate(()=>window.actionFixture.topicHistoryCalls().length);
    assert.deepEqual(await page.locator('.thread-telegram-album [data-message-id]').evaluateAll(rows=>rows.map(row=>row.dataset.messageId)),["viewer-image","viewer-video"]);
    const galleryButton=name=>dialog().getByRole("button",{name,exact:true});
    await open("album",2);
    await dialog().getByText("Nested cached video.fixture",{exact:true}).waitFor();
    const firstVideo=dialog().locator('video');await firstVideo.waitFor();
    assert.equal(await firstVideo.evaluate(video=>video.paused&&!video.autoplay),true);
    const nested=(await calls()).at(-1).params;
    assert.match(nested.selection.ownerContext.contextToken,/^[a-f0-9]{32}$/);
    assert.deepEqual(nested,{thread:scope,selection:{messageId:"viewer-album",rowKey:"20003",ownerContext:{accountId:"Alpha",
      sessionId:"a".repeat(32),contextToken:nested.selection.ownerContext.contextToken}},attachmentId:"video:4"});
    const closeBaseline=(await closes()).length;
    await galleryButton("Full screen").click();await ownsCachedFullscreen(page);
    await page.evaluate(()=>window.actionFixture.holdViewerClose());
    await galleryButton("Previous attachment").click();
    await firstVideo.waitFor({state:"detached"});
    await page.waitForFunction(count=>window.actionFixture.viewerCloses().length===count+1,closeBaseline);
    await page.keyboard.press("ArrowLeft");
    assert.equal((await calls()).length,galleryBaseline+1,"actual Close owns the lane while its result is held");
    assert.equal(await page.evaluate(()=>window.actionFixture.viewerLive()),1);
    await ownsCachedFullscreen(page);
    await page.evaluate(()=>window.actionFixture.releaseViewerClose());
    await dialog().getByText("Nested cached photo.fixture",{exact:true}).waitFor();
    await dialog().locator('img').waitFor();
    assert.equal((await calls()).at(-1).params.attachmentId,"photo:4");
    await ownsCachedFullscreen(page);
    await galleryButton("Zoom in").click();await galleryButton("Rotate left").click();
    assert.match(await dialog().locator('img').getAttribute('style'), /rotate\(-90deg\) scale\(1\.5\)/);
    await galleryButton("Close viewer").focus();await page.keyboard.press("PageUp");
    await dialog().getByText("Literal <cached> video.fixture",{exact:true}).waitFor();
    const video=dialog().locator('video');await video.focus();await page.keyboard.press("r");await page.keyboard.press("ArrowLeft");
    assert.equal((await calls()).length,galleryBaseline+3,"arrows on video remain available for native controls");
    await galleryButton("Close viewer").focus();await page.keyboard.press("ArrowUp");
    await dialog().getByText("Literal <cached> image.fixture",{exact:true}).waitFor();
    await dialog().locator('img').waitFor();
    assert.match(await dialog().locator('img').getAttribute('style'), /rotate\(0deg\) scale\(1\)/,"another exact attachment starts upright at fit");
    assert.equal(await galleryButton("Previous attachment").isDisabled(),true);
    await galleryButton("Exit full screen").click();await ownsCachedFullscreen(page,false);
    await page.evaluate(()=>window.actionFixture.externalPreferences({locale:"ru"}));await page.setViewportSize({width:375,height:667});
    const narrowNext=galleryButton("Следующее вложение");await narrowNext.waitFor();
    assert.equal(await narrowNext.evaluate(element=>{
      const box=element.getBoundingClientRect(),hit=document.elementFromPoint(box.x+box.width/2,box.y+box.height/2);
      return box.left>=0&&box.right<=innerWidth&&(hit===element||element.contains(hit));
    }),true);
    if(screenshotDir)await page.screenshot({path:join(screenshotDir,"cached-gallery-russian-375.png"),fullPage:true});
    await page.evaluate(()=>window.actionFixture.externalPreferences({locale:"en"}));await page.setViewportSize({width:1280,height:900});
    await close();
    const galleryCalls=(await calls()).slice(galleryBaseline).map(({params})=>params);
    assert.deepEqual(galleryCalls.map(params=>[params.selection.messageId,params.attachmentId??null]),[
      ["viewer-album","video:4"],["viewer-album","photo:4"],["viewer-video",null],["viewer-image",null],
    ]);
    assert.equal(galleryCalls[0].galleryFingerprint,undefined,"direct open still uses the original direct contract");
    for (const {selection,attachmentId,galleryFingerprint} of galleryCalls.slice(1)) {
      const fingerprint=JSON.parse(galleryFingerprint);
      assert.deepEqual(fingerprint.slice(0,3),[selection.rowKey,selection.messageId,scope.topicId]);
      assert.equal(fingerprint[7][7],false);
      assert.equal(fingerprint[8],attachmentId);
    }
    assert.equal(await page.evaluate(()=>window.actionFixture.topicHistoryCalls().length),historyBaseline,"gallery navigation never expands loaded history");
    await checkStaleFullscreenSettlement({page,dialog:dialog(),open,close});
    await open("album",2);await dialog().locator('video').waitFor();
    await galleryButton("Next attachment").click();
    await dialog().getByText("This attachment is not saved here. Download it explicitly first, then open it again.",{exact:true}).waitFor();
    assert.equal((await calls()).at(-1).params.selection.messageId,"viewer-uncached","a spoiler revealed in the timeline is never opened by the gallery");
    assert.equal(await galleryButton("Next attachment").isDisabled(),true);
    await close();

    await open("image");await dialog().locator('img').waitFor();
    const beforeStale=(await calls()).length,resourcesBeforeStale=await resources(),closeBeforeStale=(await closes()).length;
    await galleryButton("Full screen").click();await ownsCachedFullscreen(page);
    await page.evaluate(()=>window.actionFixture.holdViewerClose());await galleryButton("Next attachment").click();
    await page.waitForFunction(count=>window.actionFixture.viewerCloses().length===count+1,closeBeforeStale);
    await page.evaluate(scope=>{
      window.actionFixture.holdViewerHistory(scope);
      // Same row/owner/key now contains a spoiler, before the held History reply reveals that change.
      window.actionFixture.viewerTargetSpoiler(scope.accountId,"viewer-video",true);
    },scope);
    await page.waitForFunction(()=>window.actionFixture.viewerHistoryHeld());
    await dialog().getByText("History changed during navigation. Wait for it to reload before choosing another attachment.",{exact:true}).waitFor();
    await ownsCachedFullscreen(page,false);
    await page.evaluate(()=>window.actionFixture.releaseViewerClose());
    await dialog().getByText("Opening saved attachment…",{exact:true}).waitFor({state:"hidden"});
    assert.equal(await page.evaluate(()=>window.actionFixture.viewerHistoryHeld()),true,"Close completes before updated history is observed");
    assert.equal((await calls()).length,beforeStale,"invalidation fences the old selector even while its replacement history read is held");
    assert.equal((await resources()).sourceCalls,resourcesBeforeStale.sourceCalls);
    assert.equal(await dialog().locator('img,audio,video').count(),0);
    assert.equal(await page.evaluate(()=>window.actionFixture.viewerLive()),0);
    assert.equal(await galleryButton("Next attachment").isDisabled(),true);
    await page.evaluate(()=>window.actionFixture.releaseViewerHistory());
    await row("video").locator(".thread-attachment-reveal").waitFor({state:"attached"});
    assert.equal(await galleryButton("Next attachment").isDisabled(),true,"fresh history cannot authorize the stale spoiler candidate");
    assert.equal((await calls()).length,beforeStale);
    await close();
    await page.evaluate(()=>window.actionFixture.viewerTargetSpoiler("Alpha","viewer-video",false));
    // A missing cache is a read error; it never enqueues Download or sends a draft.
    const beforeMissing=(await calls()).length;await open("uncached");await dialog().getByText("This attachment is not saved here. Download it explicitly first, then open it again.",{exact:true}).waitFor();
    assert.equal((await calls()).length,beforeMissing+1);assert.equal(await dialog().getByRole("button",{name:/Retry|Download|Save/}).count(),0);assert.equal(await dialog().locator('img,audio,video').count(),0);await close();
    for(const mode of ["unsupported","malformed","decode"]){await page.evaluate(mode=>window.actionFixture.nextViewer(mode),mode);await open("image");
      await dialog().getByRole("status").filter({hasText:mode==="unsupported"?"This saved media format, size or platform is unsupported.":mode==="decode"?"This saved file cannot be displayed or played by this app.":"Could not open this saved attachment."}).waitFor();
      assert.equal(await dialog().locator('img,audio,video').count(),0);assert.equal(await page.evaluate(()=>window.actionFixture.viewerLive()),0);await close();}
    for(const mode of ["wrongLength","wrongMime","badBody","forged","error"]){
      await page.evaluate(mode=>window.actionFixture.nextViewerSource(mode),mode);await open("audio");
      await dialog().getByText(mode==="error"?"Could not open this saved attachment.":"This saved media format, size or platform is unsupported.",{exact:true}).waitFor();
      assert.equal(await dialog().locator('img,audio,video').count(),0);assert.equal(await page.evaluate(()=>window.actionFixture.viewerLive()),0);assert.equal((await resources()).forgedDisposals,0,"unowned callback is never invoked");await close();
    }
    // The real pending lane spans the awaited binary/source materialization.
    const sourceBefore=await resources(),sourceClose=(await closes()).length,sourceOpen=(await calls()).length;
    await page.evaluate(()=>window.actionFixture.nextViewerSource("hold"));await open("audio");await page.waitForFunction(count=>window.actionFixture.viewerResourceStats().sourceCalls===count+1,sourceBefore.sourceCalls);
    await close();await page.waitForFunction(count=>window.actionFixture.viewerCloses().length===count+1,sourceClose);await bottom();assert.equal(await openButton("video").isDisabled(),true);assert.equal((await calls()).length,sourceOpen+1);
    await page.evaluate(()=>window.actionFixture.releaseViewerSource());await page.waitForFunction(count=>{const state=window.actionFixture.viewerResourceStats();return state.created===count+1&&state.disposed===state.created;},sourceBefore.created);
    await page.waitForFunction(()=>[...document.querySelectorAll('[data-message-id="viewer-video"] button')].some(button=>button.textContent==='Open saved media'&&!button.disabled));
    assert.equal(await dialog().count(),0);assert.equal((await closes()).length,sourceClose+1,"late source shares the already requested native Close");
    // A closed modal cannot invent completion of its actual pending open.
    await page.evaluate(()=>window.actionFixture.nextViewer("hold"));const heldBefore=(await calls()).length;await open("image");
    await page.waitForFunction(count=>window.actionFixture.viewerCalls().length===count+1,heldBefore);await close();
    await bottom();assert.equal(await openButton("audio").isDisabled(),true);assert.equal((await calls()).length,heldBefore+1);
    await page.evaluate(()=>window.actionFixture.releaseViewer());await page.waitForFunction(()=>window.actionFixture.viewerLive()===0);
    await page.waitForFunction(()=>[...document.querySelectorAll('[data-message-id="viewer-audio"] button')].some(button=>button.textContent==='Open saved media'&&!button.disabled));
    assert.equal(await dialog().count(),0,"late valid reply is closed, never displayed or automatically reopened");
    // Actual watch setup gates Open; disposing a held setup sends no request.
    const beforeWatch=(await calls()).length;await page.evaluate(()=>window.actionFixture.subscriptionMode("hold"));await open("image");await dialog().getByText("Preparing the cached viewer…",{exact:true}).waitFor();
    assert.equal((await calls()).length,beforeWatch);await page.keyboard.press("Escape");await dialog().waitFor({state:"hidden"});await page.evaluate(()=>window.actionFixture.releaseSubscriptions());assert.equal((await calls()).length,beforeWatch);
    await page.evaluate(()=>window.actionFixture.subscriptionMode("error"));await open("image");await dialog().getByText("Could not watch the cached viewer. Close it and open the attachment again.",{exact:true}).waitFor();assert.equal((await calls()).length,beforeWatch);await close();await page.evaluate(()=>window.actionFixture.subscriptionMode("normal"));
    // Unrelated message/locale/appearance and native stop/restart keep the same
    // local media node/source; targeted metadata and hard reset revoke it.
    await open("image");await dialog().locator('img').waitFor();const stable=await dialog().locator('img').getAttribute('src'),opens=(await calls()).length;
    await page.evaluate(()=>window.actionFixture.viewerUnrelated("Alpha"));assert.equal(await dialog().locator('img').getAttribute('src'),stable);assert.equal((await calls()).length,opens);
    await page.evaluate(()=>{window.actionFixture.accountPhase("Alpha","stopped");window.actionFixture.accountPhase("Alpha","running");});assert.equal(await dialog().locator('img').getAttribute('src'),stable);assert.equal((await calls()).length,opens);
    await page.evaluate(()=>window.actionFixture.externalPreferences({locale:"ru",theme:"sakura"}));await page.setViewportSize({width:375,height:667});
    await dialog().getByRole("heading",{name:"Сохранённое вложение",exact:true}).waitFor();assert.equal(await dialog().locator('img').getAttribute('src'),stable);
    await dialog().getByText("Literal <cached> image.fixture",{exact:true}).waitFor();assert.equal(await dialog().evaluate(element=>element.scrollWidth<=element.clientWidth+1),true);
    const closeRu=dialog().getByRole("button",{name:"Закрыть просмотр",exact:true});await closeRu.scrollIntoViewIfNeeded();await closeRu.focus();
    assert.equal(await closeRu.evaluate(element=>{const box=element.getBoundingClientRect(),hit=document.elementFromPoint(box.x+box.width/2,box.y+box.height/2);return document.activeElement===element&&(hit===element||element.contains(hit));}),true);
    if(screenshotDir)await page.screenshot({path:join(screenshotDir,"cached-image-synthetic-russian-375.png"),fullPage:true});await page.keyboard.press("Escape");await dialog().waitFor({state:"hidden"});
    await page.evaluate(()=>window.actionFixture.externalPreferences({locale:"en"}));await page.setViewportSize({width:1280,height:900});await ready();
    // A new actual History owner proof revokes old bytes even when account,
    // selected row and every visible attachment field stay identical.
    await open("image");await dialog().locator('img').waitFor();const ownerOpens=(await calls()).length,ownerCloses=(await closes()).length;
    await page.evaluate(()=>window.actionFixture.viewerReplaceOwner("Alpha"));
    await dialog().getByText("This saved attachment changed. Close the viewer and open it again.",{exact:true}).waitFor();
    assert.equal(await dialog().locator('img').count(),0);await page.waitForFunction(count=>window.actionFixture.viewerCloses().length===count+1,ownerCloses);
    assert.equal((await calls()).length,ownerOpens,"new owner proof never automatically reopens the old selection");await close();
    await ready();const beforeHeldOwner=(await calls()).length;await page.evaluate(()=>window.actionFixture.nextViewer("hold"));await open("image");
    await page.waitForFunction(count=>window.actionFixture.viewerCalls().length===count+1,beforeHeldOwner);const heldOwnerCalls=beforeHeldOwner+1;
    await page.evaluate(()=>window.actionFixture.viewerReplaceOwner("Alpha"));
    await dialog().getByText("This saved attachment changed. Close the viewer and open it again.",{exact:true}).waitFor();
    await page.evaluate(()=>window.actionFixture.releaseViewer());await page.waitForFunction(()=>window.actionFixture.viewerLive()===0);
    assert.equal(await dialog().locator('img,audio,video').count(),0);assert.equal((await calls()).length,heldOwnerCalls,"late old-owner descriptor is closed rather than displayed");await close();
    // Restore only the synthetic fixture's original proof, preserving all original
    // composer assertions below; production never heals an old owner context.
    await page.evaluate(()=>window.actionFixture.viewerReplaceOwner("Alpha",true));await ready();
    await open("image");await dialog().locator('img').waitFor();await page.evaluate(()=>window.actionFixture.viewerTargetChanged("Alpha","viewer-image"));
    await dialog().getByText("This saved attachment changed. Close the viewer and open it again.",{exact:true}).waitFor();assert.equal(await dialog().locator('img').count(),0);await close();
    await open("video");await dialog().locator('video').waitFor();
    await galleryButton("Full screen").click();await ownsCachedFullscreen(page);
    const resetOpens=(await calls()).length,resetCloses=(await closes()).length,resetResources=await resources();
    await page.evaluate(()=>window.actionFixture.viewerReset());await dialog().waitFor({state:"hidden"});
    await ownsCachedFullscreen(page,false);
    assert.equal(await dialog().count(),0,"hard reset discards the old viewer selection with its history page");
    await page.waitForFunction(count=>window.actionFixture.viewerCloses().length===count+1,resetCloses);
    assert.equal(await page.evaluate(()=>window.actionFixture.viewerLive()),0,"discarding the viewer closes its native media session");
    const afterReset=await resources();assert.equal(afterReset.sourceCalls,resetResources.sourceCalls);assert.equal(afterReset.created,resetResources.created);assert.equal(afterReset.disposed,afterReset.created);
    assert.equal(afterReset.unsafeRevocations,0,"reset detaches the player before revoking its owned URL");
    assert.equal((await calls()).length,resetOpens,"reset never automatically reopens the discarded selection");
    await ready();await page.evaluate(()=>window.actionFixture.nextViewer("hold"));await open("video");const oldAccount=(await calls()).length;
    await page.evaluate(()=>document.querySelector('[aria-label="Beta, Fixture, connected"]').click());await page.getByRole("button").filter({hasText:"Beta chat"}).click();
    await page.evaluate(()=>window.actionFixture.releaseViewer());await page.waitForFunction(()=>window.actionFixture.viewerLive()===0);assert.equal(await dialog().count(),0);assert.equal((await calls()).length,oldAccount);
    await button("Alpha, Fixture, connected").click();await page.getByRole("button").filter({hasText:"Alpha chat"}).click();await chooseTopic("Alpha Remote <topic>");await ready();await files();
    const finalResources=await resources();assert.equal(finalResources.created,finalResources.disposed);assert.equal(finalResources.unsafeRevocations,0);assert.deepEqual(await snapshot(),original);
    await checkCachedGalleryActions({page,scope,open,close,ready,screenshotDir});
    await checkCachedAudioPlaylist({page,scope,ready});
    await checkPersistentAudio({page,scope,ready,chooseTopic,screenshotDir});
    await files();
    assert.deepEqual(await snapshot(),original);
  }finally{
    if(await dialog().count())await close();await page.evaluate(({scope,preferences})=>{window.actionFixture.releaseViewer();window.actionFixture.releaseViewerSource();window.actionFixture.releaseViewerClose();window.actionFixture.releaseViewerHistory();window.actionFixture.releaseSubscriptions();window.actionFixture.subscriptionMode("normal");
      window.actionFixture.crowdedComposer(scope,false);window.actionFixture.cachedViewer(false);window.actionFixture.externalPreferences(preferences);},{scope,preferences});
    await page.setViewportSize({width:1280,height:900});await page.waitForFunction(locale=>document.documentElement.lang===locale,preferences.locale);
  }
  assert.equal(await composer.inputValue(),draft);assert.equal(await caption().inputValue(),fileCaption);
}
