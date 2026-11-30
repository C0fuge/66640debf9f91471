import assert from "node:assert/strict";
import { join } from "node:path";

export async function checkUserControls({page,screenshotDir,chooseTopic}){
  const button=name=>page.getByRole("button",{name,exact:true}),profile=()=>page.locator('.profile-card'),blocked=()=>page.locator('.blocked-users-panel');
  const composer=page.locator('.composer-form textarea'),caption=()=>page.locator('.composer-file-review textarea');
  const scope={accountId:"Alpha",chatId:"chat",topicId:"forum-remote"},preferences=await page.evaluate(()=>structuredClone(window.actionFixture.preferences().preferences));
  const writes=()=>page.evaluate(()=>window.actionFixture.userControlCalls()),profileReads=()=>page.evaluate(()=>window.actionFixture.profileCalls().length),blockedReads=()=>page.evaluate(()=>window.actionFixture.blockedCalls());
  const snapshot=()=>page.evaluate(()=>({draft:document.querySelector('.composer-form textarea').value,caption:document.querySelector('.composer-file-review textarea').value,
    heading:document.querySelector('.thread-heading h2').textContent,reply:document.querySelector('.composer-reply')?.textContent??null,
    outbox:document.querySelectorAll('.composer-outbox-list > li').length,warning:document.querySelector('.composer-warning')?.textContent??null,
    sends:window.actionFixture.sends().length,mutations:window.actionFixture.calls().length}));
  const composerReady=()=>page.waitForFunction(()=>{const element=document.querySelector('.composer-form textarea');return element&&!element.disabled;});
  async function files(){const disclosure=page.locator('.composer-files .composer-disclosure');if(await disclosure.getAttribute('aria-expanded')!=="true")await disclosure.click();await caption().waitFor();}
  async function profileReady(){await page.waitForFunction(()=>{const element=document.querySelector('.profile-card');return element&&element.querySelector('h3')&&[...element.querySelectorAll('button')].some(button=>button.textContent==='Refresh profile'&&!button.disabled);});}
  async function openSender(){
    await composerReady();
    // The first mounted row can be offscreen overscan. Scrolling that row during
    // a responsive remeasure may legitimately unmount it; choose a real visible
    // control only after the actual History read and dialog close have settled.
    const observed=await page.waitForFunction(()=>{
      const history=document.querySelector('.thread-scroll');if(!history||history.getAttribute('aria-busy')!=="false")return false;
      const clip=history.getBoundingClientRect();
      for(const control of history.querySelectorAll('.thread-message-actions button')){
        if(control.disabled||control.textContent.trim()!=="View user profile")continue;
        const box=control.getBoundingClientRect(),x=box.x+box.width/2,y=box.y+box.height/2;
        if(box.width<=0||box.height<=0||box.left<Math.max(clip.left,0)||box.right>Math.min(clip.right,innerWidth)
          ||box.top<Math.max(clip.top,0)||box.bottom>Math.min(clip.bottom,innerHeight))continue;
        const hit=document.elementFromPoint(x,y),row=control.closest('[data-message-id]');
        if(row?.dataset.messageId&&(hit===control||control.contains(hit)))return row.dataset.messageId;
      }
      return false;
    });
    const messageId=await observed.jsonValue();await observed.dispose();
    const control=page.locator('.thread-scroll').locator(`[data-message-id=${JSON.stringify(messageId)}]`).getByRole("button",{name:"View user profile",exact:true});
    await control.focus();assert.equal(await control.evaluate(element=>{
      const box=element.getBoundingClientRect(),hit=document.elementFromPoint(box.x+box.width/2,box.y+box.height/2);
      return !element.disabled&&document.activeElement===element&&(hit===element||element.contains(hit));
    }),true,"actual visible History profile button is enabled, keyboard focused and unobstructed");
    await control.click();await profileReady();
  }
  async function refreshProfile(){await profile().getByRole("button",{name:"Refresh profile",exact:true}).click();await profileReady();}
  const closeProfile=()=>profile().getByRole("button",{name:"Close profile",exact:true}).click();
  const commonButton=()=>profile().getByRole("button",{name:/^(Common chats|Refresh common chats)$/});
  const blockField=()=>profile().locator('.profile-fields > div').filter({has:page.locator('dt',{hasText:/^Blocked$/})}).locator('dd');
  const confirm=()=>page.getByRole("group",{name:"Confirm blocking change",exact:true});
  async function blockedReady(){await page.waitForFunction(()=>[...document.querySelectorAll('.blocked-users-panel button')].some(button=>button.textContent==='Refresh blocked users'&&!button.disabled));}
  async function openBlocked(){await button("Blocked users").click();await blockedReady();}
  async function refreshBlocked(){await blocked().getByRole("button",{name:"Refresh blocked users",exact:true}).click();await blockedReady();}
  const closeBlocked=()=>blocked().getByRole("button",{name:"Close blocked users",exact:true}).click();
  async function reachable(control){await control.scrollIntoViewIfNeeded();await control.focus();assert.equal(await control.evaluate(element=>{
    const box=element.getBoundingClientRect(),hit=document.elementFromPoint(box.x+box.width/2,box.y+box.height/2);
    return !element.disabled&&document.activeElement===element&&(hit===element||element.contains(hit));}),true,"real keyboard control is enabled, focused and unobstructed after ordinary scrolling");}
  await page.evaluate(()=>window.actionFixture.userControls(true));await chooseTopic("Alpha Remote <topic>");await composerReady();await files();
  const initialDraft=await composer.inputValue(),initialCaption=await caption().inputValue();
  await page.evaluate(scope=>window.actionFixture.crowdedComposer(scope,true),scope);await page.waitForFunction(()=>document.querySelectorAll('.composer-outbox-list > li').length===12);
  const original=await snapshot();
  try{
    await button("My profile").click();await profileReady();assert.equal(await profile().getByRole("button",{name:/^(Common chats|Block user|Unblock user)$/}).count(),0,"own card never exposes user authority");await closeProfile();
    await openSender();const beforeCommon=await page.evaluate(()=>window.actionFixture.commonCalls().length);
    await commonButton().click();await profile().getByText("Literal common <script> group",{exact:true}).waitFor();
    await profile().getByText("Up to 32 common chats; the list may be incomplete.",{exact:true}).waitFor();
    assert.equal(await profile().locator('script,a,img').count(),0);assert.equal(await profile().getByRole("button",{name:/Open chat|Load more common|End/}).count(),0);
    assert.equal((await profile().textContent()).includes("uncached-common-private-id"),false);assert.equal((await page.evaluate(()=>window.actionFixture.commonCalls())).length,beforeCommon+1);
    assert.equal(await blockField().textContent(),"No");const beforeCancel=(await writes()).length;await profile().getByRole("button",{name:"Block user",exact:true}).click();
    await confirm().getByText("Alpha sender <profile>",{exact:true}).waitFor();await confirm().getByRole("button",{name:"Cancel",exact:true}).click();assert.equal((await writes()).length,beforeCancel);
    const readsBeforeWrite=await profileReads();await profile().getByRole("button",{name:"Block user",exact:true}).click();await confirm().getByRole("button",{name:"Confirm block",exact:true}).click();
    await profile().getByText("Blocking action confirmed. Refresh to view the current state.",{exact:true}).waitFor();
    assert.equal(await blockField().textContent(),"No","confirmed write does not optimistically flip observed profile state");assert.equal(await profileReads(),readsBeforeWrite,"confirmation does not auto-refresh");
    assert.equal((await writes()).at(-1).params.blocked,true);assert.match((await writes()).at(-1).params.userContext,/^user-context-/);assert.equal(await profile().getByRole("button",{name:"Block user",exact:true}).isDisabled(),true);
    assert.deepEqual(await snapshot(),original);
    await refreshProfile();assert.equal(await blockField().textContent(),"Yes");await page.evaluate(()=>window.actionFixture.nextUserWrite("unknown"));
    await profile().getByRole("button",{name:"Unblock user",exact:true}).click();const unknownReads=await profileReads();await confirm().getByRole("button",{name:"Confirm unblock",exact:true}).click();
    await profile().getByText("The blocking action may have completed. Refresh before another action.",{exact:true}).waitFor();
    assert.equal(await blockField().textContent(),"Yes");assert.equal(await profileReads(),unknownReads);assert.equal(await profile().getByRole("button",{name:/Retry/}).count(),0);await refreshProfile();assert.equal(await blockField().textContent(),"No");
    await page.evaluate(()=>window.actionFixture.nextUserWrite("refused"));await profile().getByRole("button",{name:"Block user",exact:true}).click();await confirm().getByRole("button",{name:"Confirm block",exact:true}).click();
    await profile().getByText("Refresh before another blocking action.",{exact:false}).waitFor();assert.equal(await blockField().textContent(),"No");await refreshProfile();
    // Unknown blocked state permits the read-only prefix, never a false-state toggle.
    await page.evaluate(()=>window.actionFixture.controlsProfileMode("unknown"));await refreshProfile();assert.equal(await commonButton().count(),1);assert.equal(await profile().getByRole("button",{name:/^(Block user|Unblock user)$/}).count(),0);
    for(const mode of ["self","noIdentity","legacy"]){await page.evaluate(mode=>window.actionFixture.controlsProfileMode(mode),mode);await refreshProfile();
      assert.equal(await profile().getByRole("button",{name:/^(Common chats|Block user|Unblock user)$/}).count(),0,"self/unknown identity/old fixture has no proof affordance");}
    await page.evaluate(()=>window.actionFixture.controlsProfileMode("normal"));await refreshProfile();
    // Common prefix actual admission survives a disposed card and a new card.
    await page.evaluate(()=>window.actionFixture.nextCommon("hold"));await commonButton().click();await profile().getByText("Reading common chats…",{exact:true}).waitFor();
    const heldCommon=await page.evaluate(()=>window.actionFixture.commonCalls().length);await closeProfile();await openSender();assert.equal(await commonButton().isDisabled(),true);
    await page.evaluate(()=>window.actionFixture.releaseCommon());await page.waitForFunction(()=>[...document.querySelectorAll('.profile-card button')].some(button=>button.textContent==='Common chats'&&!button.disabled));
    assert.equal(await page.evaluate(()=>window.actionFixture.commonCalls().length),heldCommon);assert.equal(await profile().getByText("Literal common <script> group",{exact:true}).count(),0);
    await page.evaluate(()=>window.actionFixture.nextCommon("empty"));await commonButton().click();await profile().getByText("No common chats were returned.",{exact:true}).waitFor();await profile().getByText("Up to 32 common chats; the list may be incomplete.",{exact:true}).waitFor();
    // Card→list pending write is shared even when its original card is closed.
    await page.evaluate(()=>window.actionFixture.nextUserWrite("hold"));await profile().getByRole("button",{name:"Block user",exact:true}).click();await confirm().getByRole("button",{name:"Confirm block",exact:true}).click();
    await profile().getByText("A blocking action is still pending for this account.",{exact:true}).waitFor();const listBefore=(await blockedReads()).length;await closeProfile();await button("Blocked users").click();
    await blocked().getByText("A blocking action is still pending for this account.",{exact:true}).waitFor();assert.equal(await blocked().getByRole("button",{name:"Refresh blocked users",exact:true}).isDisabled(),true);assert.equal((await blockedReads()).length,listBefore);
    await page.evaluate(()=>window.actionFixture.releaseUserWrite());await blockedReady();assert.equal((await blockedReads()).length,listBefore,"write settlement never auto-reads the new panel");
    assert.equal(await blocked().getByText("Blocking action confirmed. Refresh to view the current state.",{exact:true}).count(),0,"closed card's receipt cannot appear in another panel");await refreshBlocked();
    const senderRow=()=>blocked().getByRole("listitem").filter({hasText:"Alpha sender <profile>"});await senderRow().waitFor();const listCount=(await blockedReads()).length;
    await senderRow().getByRole("button",{name:"Unblock user",exact:true}).click();await confirm().getByRole("button",{name:"Confirm unblock",exact:true}).click();
    await blocked().getByText("Blocking action confirmed. Refresh to view the current state.",{exact:true}).waitFor();assert.equal(await senderRow().count(),1,"confirmed unblock retains its previous observed row");assert.equal((await blockedReads()).length,listCount);
    assert.equal((await writes()).at(-1).params.blocked,false);assert.equal(await senderRow().getByRole("button",{name:"Unblock user",exact:true}).isDisabled(),true);await refreshBlocked();assert.equal(await senderRow().count(),0);
    await blocked().getByRole("button",{name:"Load more blocked users",exact:true}).click();await blocked().getByText("Name unavailable",{exact:true}).waitFor();
    const unknownRow=blocked().getByRole("listitem").filter({hasText:"Name unavailable"});assert.equal(await unknownRow.getByText(/Deleted account|Bot:/).count(),0,"ID-only native user does not invent false observations");
    assert.equal((await blocked().textContent()).includes("id-only-private-user"),false);assert.equal(await blocked().locator('script,a,img,input').count(),0);
    if(screenshotDir)await page.screenshot({path:join(screenshotDir,"blocked-users-desktop.png"),fullPage:true});
    for(const mode of ["readonly","short","many","foreign","self"]){await page.evaluate(mode=>window.actionFixture.nextBlocked(mode),mode);await refreshBlocked();
      if(mode==="readonly")assert.equal(await blocked().getByRole("button",{name:"Unblock user",exact:true}).count(),0);
      if(mode==="short"){assert.equal(await blocked().getByRole("listitem").count(),0);assert.equal(await blocked().getByRole("button",{name:"Load more blocked users",exact:true}).count(),1);}
      if(mode==="many"){for(let index=0;index<7;++index){await page.evaluate(()=>window.actionFixture.nextBlocked("many"));await blocked().getByRole("button",{name:"Load more blocked users",exact:true}).click();await blockedReady();}
        await blocked().getByText("Review limit reached. More blocked users may exist; refresh to start again.",{exact:true}).waitFor();assert.equal(await blocked().getByRole("button",{name:"Load more blocked users",exact:true}).isDisabled(),true);}
      if(mode==="foreign"||mode==="self")assert.equal(await blocked().getByText("No blocked users were returned in this page.",{exact:true}).count(),0,"malformed/unsupported page is not empty success");
    }
    // A→B→A destroys the visible A session, but not its actual read lane.
    await page.evaluate(()=>window.actionFixture.nextBlocked("hold"));await blocked().getByRole("button",{name:"Refresh blocked users",exact:true}).click();
    const alphaReads=(await blockedReads()).filter(call=>call.params.accountId==='Alpha').length;
    await page.evaluate(()=>document.querySelector('[aria-label="Beta, Fixture, connected"]').click());await page.getByRole("button").filter({hasText:"Beta chat"}).click();await openBlocked();await closeBlocked();
    await button("Alpha, Fixture, connected").click();await page.getByRole("button").filter({hasText:"Alpha chat"}).click();await chooseTopic("Alpha Remote <topic>");await composerReady();await files();await button("Blocked users").click();
    assert.equal(await blocked().getByRole("button",{name:"Refresh blocked users",exact:true}).isDisabled(),true);assert.equal((await blockedReads()).filter(call=>call.params.accountId==='Alpha').length,alphaReads);
    await page.evaluate(()=>window.actionFixture.releaseBlocked());await blockedReady();assert.equal(await blocked().getByRole("listitem").count(),0);await refreshBlocked();await closeBlocked();assert.deepEqual(await snapshot(),original);
    // Delayed/failed account watch stays read-only and never admits initial work.
    const beforeWatch=(await blockedReads()).length;await page.evaluate(()=>window.actionFixture.subscriptionMode("hold"));await button("Blocked users").click();await blocked().getByText("Watching account changes…",{exact:true}).waitFor();assert.equal((await blockedReads()).length,beforeWatch);await closeBlocked();await page.evaluate(()=>window.actionFixture.releaseSubscriptions());
    await page.evaluate(()=>window.actionFixture.subscriptionMode("error"));await button("Blocked users").click();await blocked().getByText("Could not watch account changes. Close and reopen blocked users.",{exact:true}).waitFor();assert.equal((await blockedReads()).length,beforeWatch);await closeBlocked();await page.evaluate(()=>window.actionFixture.subscriptionMode("normal"));
    // Nullable fallback is translated at render time, not captured in the intent.
    await openBlocked();await blocked().getByRole("button",{name:"Load more blocked users",exact:true}).click();await blocked().getByText("Name unavailable",{exact:true}).waitFor();
    await blocked().getByRole("listitem").filter({hasText:"Name unavailable"}).getByRole("button",{name:"Unblock user",exact:true}).click();
    const beforeLocale=(await writes()).length;await page.evaluate(()=>window.actionFixture.externalPreferences({locale:"ru"}));await page.setViewportSize({width:375,height:667});
    const ruConfirm=page.getByRole("group",{name:"Подтверждение блокировки",exact:true});await ruConfirm.getByText("Имя недоступно",{exact:true}).waitFor();
    const action=ruConfirm.getByRole("button",{name:"Подтвердить разблокировку",exact:true});await reachable(action);assert.equal((await writes()).length,beforeLocale,"locale preview never submits a confirmation");
    if(screenshotDir)await page.screenshot({path:join(screenshotDir,"blocked-users-russian-confirm-375.png"),fullPage:true});
    await page.keyboard.press("Enter");await blocked().getByText("Действие подтверждено. Обновите данные, чтобы увидеть текущее состояние.",{exact:true}).waitFor();
    await blocked().getByRole("button",{name:"Закрыть список блокировок",exact:true}).click();
    await page.evaluate(()=>window.actionFixture.externalPreferences({locale:"en"}));await page.setViewportSize({width:1280,height:900});await openSender();
    await profile().getByRole("button",{name:"Block user",exact:true}).click();await page.evaluate(()=>window.actionFixture.externalPreferences({locale:"ru"}));await page.setViewportSize({width:375,height:667});
    const ruProfile=profile().getByRole("group",{name:"Подтверждение блокировки",exact:true});await ruProfile.getByText("Alpha sender <profile>",{exact:true}).waitFor();
    const cancel=ruProfile.getByRole("button",{name:"Отмена",exact:true});await reachable(cancel);await page.keyboard.press("Enter");assert.equal(await ruProfile.count(),0);
    if(screenshotDir)await page.screenshot({path:join(screenshotDir,"profile-blocking-russian-375.png"),fullPage:true});await profile().getByRole("button",{name:"Закрыть профиль",exact:true}).click();
  }finally{
    for(const element of [profile(),blocked()])if(await element.count())await element.getByRole("button",{name:/^(Close profile|Close blocked users|Закрыть профиль|Закрыть список блокировок)$/,exact:true}).click();
    await page.evaluate(({scope,preferences})=>{window.actionFixture.releaseUserWrite();window.actionFixture.releaseCommon();window.actionFixture.releaseBlocked();window.actionFixture.releaseSubscriptions();window.actionFixture.subscriptionMode("normal");
      window.actionFixture.crowdedComposer(scope,false);window.actionFixture.userControls(false);window.actionFixture.externalPreferences(preferences);},{scope,preferences});
    await page.setViewportSize({width:1280,height:900});await page.waitForFunction(locale=>document.documentElement.lang===locale,preferences.locale);
  }
  assert.equal(await composer.inputValue(),initialDraft);assert.equal(await caption().inputValue(),initialCaption);
}
