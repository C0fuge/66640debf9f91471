import assert from "node:assert/strict";
import { join } from "node:path";
import { clickVisibleSenderProfile } from "./visibleSender.mjs";

// Synthetic renderer regression/capture cases. No messenger account is contacted.
export async function checkOwnProfile({page,screenshotDir,chooseTopic,showFiles}){
  const button=name=>page.getByRole("button",{name,exact:true}),card=()=>page.locator('.profile-card'),editor=()=>page.locator('.own-profile-editor');
  const calls=()=>page.evaluate(()=>window.actionFixture.ownProfileCalls().map(call=>call.method));
  const profileReads=()=>page.evaluate(()=>window.actionFixture.profileCalls().length);
  const snapshot=()=>page.evaluate(()=>({draft:document.querySelector('.composer-form textarea').value,caption:document.querySelector('.composer-file-review textarea').value,
    heading:document.querySelector('.thread-heading h2').textContent,reply:document.querySelector('.composer-reply')?.textContent??null,
    outbox:document.querySelectorAll('.composer-outbox-list > li').length,sends:window.actionFixture.sends().length,mutations:window.actionFixture.calls().length}));
  async function own(){await button("My profile").click();await card().waitFor();await card().getByRole("button",{name:"Refresh profile",exact:true}).waitFor();await page.waitForFunction(()=>!document.querySelector('.profile-card')?.textContent.includes('Loading profile…'));}
  async function close(){await card().getByRole("button",{name:/^(Close profile|Закрыть профиль)$/,exact:true}).click();await card().waitFor({state:"hidden"});}
  async function begin(){const trigger=editor().getByRole("button",{name:"Edit my name and bio",exact:true});if(await trigger.count()&&!await trigger.isDisabled())await trigger.click();await editor().getByRole("button",{name:"Read my profile fields",exact:true}).click();await editor().getByRole("combobox",{name:"Bio intent",exact:true}).waitFor();}
  async function selectBio(value){await editor().getByRole("combobox",{name:"Bio intent",exact:true}).selectOption("set");await editor().getByRole("textbox",{name:"New Bio",exact:true}).fill(value);}
  async function capture(name){if(screenshotDir)await page.screenshot({path:join(screenshotDir,name),fullPage:true});}
  async function reachable(control){await control.scrollIntoViewIfNeeded();await control.focus();assert.equal(await control.evaluate(element=>{const box=element.getBoundingClientRect(),hit=document.elementFromPoint(box.x+box.width/2,box.y+box.height/2);return box.width>=44&&box.height>=32&&box.x>=0&&box.right<=innerWidth&&box.y>=0&&box.bottom<=innerHeight&&hit!==null&&(hit===element||element.contains(hit));}),true);}
  const preferences=await page.evaluate(()=>structuredClone(window.actionFixture.preferences().preferences));
  await page.evaluate(()=>{window.actionFixture.externalPreferences({locale:"en"});window.actionFixture.ownProfileEnabled(true);window.actionFixture.cachedViewer(true);window.actionFixture.profilePhotos(true);});
  await page.setViewportSize({width:1280,height:900});await button("Alpha, Fixture, connected").click();await page.getByRole("button").filter({hasText:"Alpha chat"}).click();await chooseTopic("Alpha Remote <topic>");
  await page.waitForFunction(()=>{const input=document.querySelector('.composer-form textarea');return input&&!input.disabled;});await showFiles();const original=await snapshot();
  try{
    // StrictMode watch setup, main-card reads, focus/hover/Enter and locale do not issue edit IO.
    const initial=await calls();await own();await editor().getByRole("button",{name:"Edit my name and bio",exact:true}).waitFor();assert.deepEqual(await calls(),initial);
    const trigger=editor().getByRole("button",{name:"Edit my name and bio",exact:true});await trigger.hover();await trigger.focus();await page.keyboard.press("Enter");assert.deepEqual(await calls(),initial);
    await editor().getByRole("button",{name:"Read my profile fields",exact:true}).click();await editor().getByRole("combobox",{name:"Bio intent",exact:true}).waitFor();
    const readCount=await profileReads();await selectBio("Changed <bio> & 😀");await page.keyboard.press("Enter");assert.equal((await calls()).filter(method=>method==="updateOwnProfile").length,0);
    await reachable(editor().getByRole("button",{name:"Review my profile changes",exact:true}));await capture("own-profile-edit-en-desktop.png");
    const editCalls=await calls();await page.evaluate(()=>window.actionFixture.externalPreferences({locale:"ru"}));await page.setViewportSize({width:375,height:667});await reachable(editor().getByRole("button",{name:"Проверить изменения моего профиля",exact:true}));await capture("own-profile-edit-ru-375.png");assert.deepEqual(await calls(),editCalls);await page.evaluate(()=>window.actionFixture.externalPreferences({locale:"en"}));await page.setViewportSize({width:1280,height:900});
    await editor().getByRole("button",{name:"Review my profile changes",exact:true}).click();await editor().locator('.own-profile-review').waitFor();assert.match(await editor().locator('.own-profile-review').textContent(),/Changed <bio> & 😀/);
    assert.equal(await editor().getByRole("textbox").count(),0,"review is immutable");assert.equal(await editor().getByRole("button",{name:"Save my profile changes",exact:true}).evaluate(element=>element===document.activeElement),false);
    await capture("own-profile-review-en-desktop.png");const reviewedCalls=await calls();await page.evaluate(()=>window.actionFixture.externalPreferences({locale:"ru"}));await page.setViewportSize({width:375,height:667});
    await reachable(editor().getByRole("button",{name:"Отменить проверку",exact:true}));await capture("own-profile-review-ru-375.png");assert.deepEqual(await calls(),reviewedCalls);
    await page.keyboard.press("Escape");assert.equal(await editor().locator('.own-profile-review').count(),0);assert.equal(await card().count(),1);assert.equal((await calls()).filter(method=>method==="updateOwnProfile").length,0);
    await page.evaluate(()=>window.actionFixture.externalPreferences({locale:"en"}));await page.setViewportSize({width:1280,height:900});await begin();
    await editor().getByRole("combobox",{name:"Last name intent",exact:true}).selectOption("clear");await editor().getByRole("combobox",{name:"Bio intent",exact:true}).selectOption("clear");
    await capture("own-profile-clear-edit-en-desktop.png");await editor().getByRole("button",{name:"Review my profile changes",exact:true}).click();await editor().getByText("The selected last name or bio will be cleared.",{exact:true}).waitFor();await reachable(editor().getByRole("button",{name:"Cancel review",exact:true}));await capture("own-profile-clear-review-en-desktop.png");
    await page.evaluate(()=>window.actionFixture.externalPreferences({locale:"ru"}));await page.setViewportSize({width:375,height:667});await reachable(editor().getByRole("button",{name:"Сохранить изменения моего профиля",exact:true}));await capture("own-profile-clear-review-ru-375.png");
    await page.evaluate(()=>window.actionFixture.externalPreferences({locale:"en"}));await page.setViewportSize({width:1280,height:900});await page.evaluate(()=>window.actionFixture.nextOwnProfile("unknown"));
    await editor().getByRole("button",{name:"Save my profile changes",exact:true}).click();await editor().getByText("The profile change outcome is unknown. This attempt cannot be retried.",{exact:true}).waitFor();
    assert.equal(await profileReads(),readCount,"explicit edit IO never refreshes the normal profile optimistically");await capture("own-profile-unknown-en-desktop.png");
    const finalCalls=await calls();await close();await own();await editor().getByText("The profile change outcome is unknown. This attempt cannot be retried.",{exact:true}).waitFor();assert.deepEqual(await calls(),finalCalls,"remount never checks or retries receipt");
    await editor().getByRole("button",{name:"Check this profile attempt",exact:true}).click();assert.equal((await calls()).filter(method=>method==="updateOwnProfile").length,1);assert.equal((await calls()).filter(method=>method==="ownProfileUpdateStatus").length,1);
    await page.evaluate(()=>window.actionFixture.externalPreferences({locale:"ru"}));await page.setViewportSize({width:375,height:667});await reachable(editor().getByRole("button",{name:"Проверить эту попытку",exact:true}));await capture("own-profile-unknown-ru-375.png");
    await close();await page.evaluate(()=>window.actionFixture.externalPreferences({locale:"en"}));await page.setViewportSize({width:1280,height:900});
    // A held photo source is detached and disposed exactly once by the edit admission event.
    await own();const sourceBefore=await page.evaluate(()=>window.actionFixture.viewerResourceStats().sourceCalls);await page.evaluate(()=>window.actionFixture.nextViewerSource("hold"));await card().getByRole("button",{name:"View profile photo",exact:true}).click();
    await page.waitForFunction(count=>window.actionFixture.viewerResourceStats().sourceCalls===count+1,sourceBefore);
    await begin();assert.equal(await page.locator('.profile-photo-view').count(),0);await page.evaluate(()=>window.actionFixture.releaseViewerSource());
    await page.waitForFunction(()=>{const stats=window.actionFixture.viewerResourceStats();return stats.disposed===stats.created;});assert.equal(await page.evaluate(()=>window.actionFixture.viewerResourceStats().unsafeRevocations),0);
    // External same-self event consumes the editor proof, leaves its exact draft previous, no hidden read.
    await selectBio("Keep this exact draft <literal>");const beforeExternal=await calls(),beforeExternalReads=await profileReads();await page.evaluate(()=>window.actionFixture.invalidateOwnProfile("Alpha"));
    assert.equal(await editor().getByRole("textbox",{name:"New Bio",exact:true}).inputValue(),"Keep this exact draft <literal>");assert.equal(await editor().getByRole("button",{name:"Review my profile changes",exact:true}).isDisabled(),true);
    assert.equal((await calls()).filter(method=>method!=="discardOwnProfileUpdate").length,beforeExternal.filter(method=>method!=="discardOwnProfileUpdate").length);assert.equal(await profileReads(),beforeExternalReads);
    await close();await clickVisibleSenderProfile(page);assert.equal(await page.locator('.own-profile-editor').count(),0,"sender never receives own editor");await close();
    assert.deepEqual(await snapshot(),original);
  }finally{
    if(await card().count())await close();await page.evaluate(()=>{window.actionFixture.releaseOwnProfile();window.actionFixture.releaseViewerSource();window.actionFixture.releaseProfilePhoto();window.actionFixture.ownProfileEnabled(false);window.actionFixture.profilePhotos(false);window.actionFixture.cachedViewer(false);});
    await page.evaluate(preferences=>window.actionFixture.externalPreferences(preferences),preferences);await page.setViewportSize({width:1280,height:900});
  }
}
