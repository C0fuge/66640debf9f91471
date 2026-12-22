import { chooseAccountAction } from "./accountActions.mjs";
import assert from "node:assert/strict";
import { join } from "node:path";
import { clickVisibleSenderProfile } from "./visibleSender.mjs";

// Renderer behavior with explicit synthetic Blob resources. Genuine original
// Host/CacheRead/ProfilePhoto purpose/WebKit byte transport has its own App gate.
export async function checkProfilePhotos({page,screenshotDir,chooseTopic,showFiles}){
  const button=name=>page.getByRole("button",{name,exact:true}),card=()=>page.locator('.profile-card'),lookup=()=>page.locator('.contact-lookup-panel');
  const photo=()=>page.locator('.profile-photo'),view=()=>page.locator('.profile-photo-view');
  const calls=()=>page.evaluate(()=>window.actionFixture.profilePhotoCalls().length),closes=()=>page.evaluate(()=>window.actionFixture.viewerCloses().length);
  const stats=()=>page.evaluate(()=>window.actionFixture.viewerResourceStats());
  const preferences=await page.evaluate(()=>structuredClone(window.actionFixture.preferences().preferences));
  async function ready(){await page.waitForFunction(()=>{const input=document.querySelector('.composer-form textarea');return input&&!input.disabled;});}
  async function own(){await button("My profile").click();await card().getByRole("button",{name:"View profile photo",exact:true}).waitFor();}
  async function closeCard(){await card().getByRole("button",{name:/^(Close profile|Закрыть профиль)$/,exact:true}).click();await card().waitFor({state:"hidden"});}
  async function refresh(){await card().getByRole("button",{name:"Refresh profile",exact:true}).click();await photo().getByRole("button",{name:"View profile photo",exact:true}).waitFor();}
  async function open(mode="normal"){await page.evaluate(mode=>window.actionFixture.nextProfilePhoto(mode),mode);await photo().getByRole("button",{name:"View profile photo",exact:true}).click();await view().waitFor();}
  async function image(){await view().locator('img').waitFor();await page.waitForFunction(()=>{const image=document.querySelector('.profile-photo-view img');return image&&image.complete&&image.naturalWidth===320;});}
  async function reachable(control){await control.scrollIntoViewIfNeeded();await control.focus();assert.equal(await control.evaluate(element=>{const box=element.getBoundingClientRect(),hit=document.elementFromPoint(box.x+box.width/2,box.y+box.height/2);return box.width>=44&&box.height>=32&&box.x>=0&&box.right<=innerWidth&&box.y>=0&&box.bottom<=innerHeight&&hit!==null&&(hit===element||element.contains(hit));}),true);}
  const snapshot=()=>page.evaluate(()=>({draft:document.querySelector('.composer-form textarea').value,caption:document.querySelector('.composer-file-review textarea').value,
    heading:document.querySelector('.thread-heading h2').textContent,reply:document.querySelector('.composer-reply')?.textContent??null,
    outbox:document.querySelectorAll('.composer-outbox-list > li').length,sends:window.actionFixture.sends().length,mutations:window.actionFixture.calls().length}));
  await page.evaluate(()=>{window.actionFixture.externalPreferences({locale:"en"});window.actionFixture.cachedViewer(true);window.actionFixture.profilePhotos(true);});
  await page.setViewportSize({width:1280,height:900});await button("Alpha, Fixture, connected").click();await page.getByRole("button").filter({hasText:"Alpha chat"}).click();await chooseTopic("Alpha Remote <topic>");await ready();await showFiles();
  const original=await snapshot(),start=await calls();
  try{
    await page.evaluate(()=>window.actionFixture.subscriptionMode("hold"));await button("My profile").click();await card().waitFor();
    assert.equal(await card().getByRole("button",{name:"View profile photo",exact:true}).count(),0,"delayed watch supplies no photo admission");assert.equal(await calls(),start);
    await page.evaluate(()=>window.actionFixture.releaseSubscriptions());await photo().getByRole("button",{name:"View profile photo",exact:true}).waitFor();await closeCard();
    await page.evaluate(()=>window.actionFixture.subscriptionMode("error"));await button("My profile").click();await card().getByText("Could not watch account changes. Close and reopen the profile.",{exact:true}).waitFor();
    assert.equal(await card().getByRole("button",{name:"View profile photo",exact:true}).count(),0);assert.equal(await calls(),start);await closeCard();await page.evaluate(()=>window.actionFixture.subscriptionMode("normal"));
    await own();assert.equal(await calls(),start,"card read/render never fetches a photo");await photo().getByRole("button",{name:"View profile photo",exact:true}).hover();assert.equal(await calls(),start);
    await open();await image();assert.equal(await calls(),start+1);assert.equal(await photo().getByRole("button",{name:"View profile photo",exact:true}).isDisabled(),true);
    const issued=await page.evaluate(()=>window.actionFixture.profilePhotoCalls().at(-1));assert.deepEqual(Object.keys(issued.params).sort(),["accountId","photoContext"]);assert.match(issued.params.photoContext,/^[a-f0-9]{32}$/);
    assert.equal(await view().locator('script,iframe,a,video,audio').count(),0);assert.equal((await view().textContent()).includes("100"),false);assert.equal((await view().textContent()).includes("blob:"),false);
    await reachable(photo().getByRole("button",{name:"Close photo",exact:true}));
    if(screenshotDir)await page.screenshot({path:join(screenshotDir,"profile-photo-own-en-desktop.png"),fullPage:true});
    const beforeEscape=await closes();await page.keyboard.press("Escape");await view().waitFor({state:"hidden"});assert.equal(await card().count(),1,"Escape closes photo before the card");
    assert.equal(await photo().getByRole("button",{name:"View profile photo",exact:true}).evaluate(element=>document.activeElement===element),true);assert.equal(await closes(),beforeEscape+1);assert.deepEqual(await snapshot(),original);
    await open("empty");await view().getByText("No photo was returned for this request.",{exact:true}).waitFor();assert.equal(await view().locator('img').count(),0);await photo().getByRole("button",{name:"Close photo",exact:true}).click();
    for(const mode of ["unsupported","malformed","foreign","wrongUser","decode"]){const before=await closes();await open(mode);
      await view().getByText(mode==="unsupported"?"A profile photo is unavailable for this user or platform.":mode==="decode"?"This profile photo cannot be displayed by this app.":"Could not load a profile photo for this request.",{exact:true}).waitFor();
      assert.equal(await view().locator('img').count(),0);assert.equal(await page.evaluate(()=>window.actionFixture.viewerLive()),0);
      assert.equal(await closes(),before+(mode==="unsupported"?0:1));assert.equal((await view().textContent()).includes("private"),false);await photo().getByRole("button",{name:"Close photo",exact:true}).click();
    }
    // Closing a card retains the actual reply lane across a fresh own-card read.
    await open("hold");await page.waitForFunction(()=>window.actionFixture.profilePhotoHeld());const heldCalls=await calls();await closeCard();await own();assert.equal(await photo().getByRole("button",{name:"View profile photo",exact:true}).isDisabled(),true);
    const lateClose=await closes();await page.evaluate(()=>window.actionFixture.releaseProfilePhoto());await page.waitForFunction(count=>window.actionFixture.viewerCloses().length===count+1,lateClose);
    assert.equal(await calls(),heldCalls);assert.equal(await view().count(),0);await closeCard();
    // The shared lane also spans delayed source materialization after descriptor issuance.
    await own();const sourceBefore=await stats();await page.evaluate(()=>window.actionFixture.nextViewerSource("hold"));await open();await page.waitForFunction(count=>window.actionFixture.viewerResourceStats().sourceCalls===count+1,sourceBefore.sourceCalls);
    await photo().getByRole("button",{name:"Close photo",exact:true}).click();assert.equal(await photo().getByRole("button",{name:"View profile photo",exact:true}).isDisabled(),true);
    await page.evaluate(()=>window.actionFixture.releaseViewerSource());await page.waitForFunction(count=>{const state=window.actionFixture.viewerResourceStats();return state.created===count+1&&state.disposed===state.created;},sourceBefore.created);
    assert.equal(await view().count(),0);await open();await image();const beforeRefresh=await closes();await refresh();await page.waitForFunction(count=>window.actionFixture.viewerCloses().length===count+1,beforeRefresh);assert.equal(await view().count(),0);await closeCard();
    await ready();await clickVisibleSenderProfile(page);await open();await image();await reachable(photo().getByRole("button",{name:"Close photo",exact:true}));
    if(screenshotDir)await page.screenshot({path:join(screenshotDir,"profile-photo-sender-en-desktop.png"),fullPage:true});await closeCard();
    // Ordinary contact proof and literal long label remain visible, including RU375.
    await page.evaluate(()=>{window.actionFixture.contactManagement(true);window.actionFixture.profilePhotoLongLabel(true);});await chooseAccountAction(page, "Find a user or chat");
    await lookup().getByRole("textbox",{name:"Lookup value",exact:true}).fill("literal_alias");await lookup().getByRole("button",{name:"Find",exact:true}).click();await photo().getByRole("button",{name:"View profile photo",exact:true}).waitFor();
    const lookupReads=await page.evaluate(()=>window.actionFixture.lookupCalls().length);await open();await image();const imageSource=await view().locator('img').getAttribute('src'),localeCalls=await calls();
    await page.evaluate(()=>window.actionFixture.externalPreferences({locale:"ru"}));await page.setViewportSize({width:375,height:667});await reachable(photo().getByRole("button",{name:"Закрыть фото",exact:true}));
    assert.equal(await view().locator('img').getAttribute('src'),imageSource);assert.equal(await calls(),localeCalls);assert.equal(await page.evaluate(()=>window.actionFixture.lookupCalls().length),lookupReads);
    assert.match(await view().textContent(),/Literal <person> & длинное имя/);assert.equal(await view().locator('script,a').count(),0);
    if(screenshotDir)await page.screenshot({path:join(screenshotDir,"profile-photo-contact-ru-375.png"),fullPage:true});
    await page.keyboard.press("Escape");await view().waitFor({state:"hidden"});assert.equal(await lookup().count(),1);
    await page.evaluate(()=>window.actionFixture.nextProfilePhoto("empty"));await photo().getByRole("button",{name:"Посмотреть фото профиля",exact:true}).click();await view().getByText("По этому запросу фото не получено.",{exact:true}).waitFor();
    await reachable(photo().getByRole("button",{name:"Закрыть фото",exact:true}));if(screenshotDir)await page.screenshot({path:join(screenshotDir,"profile-photo-empty-ru-375.png"),fullPage:true});
    await lookup().getByRole("button",{name:"Закрыть поиск",exact:true}).click();await page.evaluate(()=>window.actionFixture.externalPreferences({locale:"en"}));await page.setViewportSize({width:1280,height:900});
    assert.deepEqual(await snapshot(),original);const final=await stats();assert.equal(final.disposed,final.created);assert.equal(final.unsafeRevocations,0,"detach precedes resource disposal");
  }finally{
    await page.evaluate(()=>{window.actionFixture.releaseProfilePhoto();window.actionFixture.releaseViewerSource();window.actionFixture.profilePhotoLongLabel(false);window.actionFixture.profilePhotos(false);window.actionFixture.contactManagement(false);window.actionFixture.cachedViewer(false);});
    await page.evaluate(preferences=>window.actionFixture.externalPreferences(preferences),preferences);await page.setViewportSize({width:1280,height:900});
  }
}
