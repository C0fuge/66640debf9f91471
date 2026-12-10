import assert from "node:assert/strict";
import { join } from "node:path";

export async function checkPreviewNavigation({page,screenshotDir,chooseTopic}){
  const button=name=>page.getByRole("button",{name,exact:true}),composer=page.locator('.composer-form textarea');
  const caption=()=>page.locator('.composer-file-review textarea');
  async function ensureFiles(){const disclosure=page.locator('.composer-files .composer-disclosure');
    if(await disclosure.getAttribute('aria-expanded')!=="true")await disclosure.click();
    await caption().waitFor();assert.equal(await disclosure.getAttribute('aria-expanded'),"true");}
  const composerReady=()=>page.waitForFunction(()=>{const element=document.querySelector('.composer-form textarea');return element&&!element.disabled;});
  const scope={accountId:"Alpha",chatId:"chat",topicId:"forum-remote"};
  const preferences=await page.evaluate(()=>structuredClone(window.actionFixture.preferences().preferences));
  const sources=[{name:"Pinned messages",panel:'.pinned-panel',close:"Close panel",refresh:"Refresh pinned messages",read:"pinned"},
    {name:"Shared media",panel:'.shared-media-panel',close:"Close shared media",refresh:"Refresh shared media",read:"media"}];
  const panel=source=>page.locator(source.panel),openButtons=source=>panel(source).getByRole("button",{name:"Open saved message",exact:true});
  const calls=()=>page.evaluate(()=>window.actionFixture.cachedOpenCalls());
  const reads=source=>page.evaluate(read=>read==="pinned"?window.actionFixture.pinnedCalls().length:window.actionFixture.mediaCalls().length,source.read);
  const snapshot=()=>page.evaluate(()=>({heading:document.querySelector('.thread-heading h2').textContent,
    draft:document.querySelector('.composer-form textarea').value,caption:document.querySelector('.composer-file-review textarea').value,
    reply:document.querySelector('.composer-reply')?.textContent??null,outbox:document.querySelectorAll('.composer-outbox-list > li').length,
    warning:document.querySelector('.composer-warning')?.textContent??null,sends:window.actionFixture.sends().length,mutations:window.actionFixture.calls().length}));
  async function ready(source){await page.waitForFunction(selector=>{
    const element=document.querySelector(selector),name=selector==='.pinned-panel'?'Refresh pinned messages':'Search media';
    return element&&[...element.querySelectorAll('button')].some(button=>button.textContent===name&&!button.disabled);
  },source.panel);}
  async function open(source){await button(source.name).scrollIntoViewIfNeeded();await button(source.name).click();await ready(source);
    if(source.read==="media")await panel(source).getByRole("button",{name:"Search media",exact:true}).click();
    await panel(source).getByText("Remote-only preview",{exact:true}).waitFor();await page.waitForFunction(selector=>{
      const element=document.querySelector(selector);return element&&[...element.querySelectorAll('button')].some(button=>button.textContent==='Open saved message'&&!button.disabled);
    },source.panel);}
  async function close(source){await panel(source).getByRole("button",{name:source.close,exact:true}).click();await panel(source).waitFor({state:"hidden"});}
  async function refresh(source){await panel(source).getByRole("button",{name:source.refresh,exact:true}).click();await ready(source);
    await panel(source).getByText("Remote-only preview",{exact:true}).waitFor();}
  async function target(source,expectedTopic){
    await panel(source).waitFor({state:"hidden"});await page.locator('.thread-search-target').waitFor();const request=(await calls()).at(-1).params;
    assert.equal(typeof request.context,"string");assert.match(request.context,/^preview-session-/);assert.equal(request.thread.topicId,expectedTopic);
    await page.waitForFunction(id=>document.activeElement?.getAttribute('data-message-id')===id,request.messageId);
    assert.equal(await page.locator('.thread-search-target').getAttribute('data-message-id'),request.messageId);
    assert.match(await page.locator('.thread-search-target').textContent(),/Alpha real cached body/);
    if (expectedTopic === "forum-remote") {
      assert.equal(request.messageId, "cached-396");
      const album = page.locator(".thread-telegram-album").filter({has:page.locator(".thread-search-target")});
      assert.deepEqual(await album.locator("[data-message-id]").evaluateAll(members=>members.map(member=>member.dataset.messageId)),
        ["album-other", "cached-396"]);
      assert.equal(await album.locator("article").count(), 2);
      await page.waitForFunction(()=> {
        const member = document.querySelector(".thread-search-target");
        const bounds = member?.closest(".thread-stage")?.getBoundingClientRect();
        const rect = member?.getBoundingClientRect();
        return rect && bounds && rect.top < bounds.bottom && rect.bottom > bounds.top;
      });
      if (screenshotDir && source.read === "pinned") {
        const {width} = page.viewportSize();
        await page.screenshot({path:join(screenshotDir,`telegram-album-navigation-${width}.png`),fullPage:true});
      }
    }
    assert.doesNotMatch(await page.locator('.thread-search-target').textContent(),/Preview secret caption/);
    assert.equal(await page.getByText("private preview file.txt",{exact:true}).count(),0,"preview reveal never becomes a History attachment or IO authority");
  }
  const firstOpens=(await calls()).length;
  await page.evaluate(()=>window.actionFixture.previewNavigation(true));
  await composerReady();
  // A deliberate selection of the SAME topic is still a new validation intent.
  // The old key alone cannot rerun its effect: hold the actual addressed reply
  // and prove posting stays denied until this new attempt really completes.
  const topicReads=await page.evaluate(()=>window.actionFixture.getTopicCalls().length);
  await page.evaluate(()=>window.actionFixture.nextTopicGet("hold"));await chooseTopic("Alpha Remote <topic>");
  await page.getByText("Checking cached topic…",{exact:true}).waitFor();assert.equal(await composer.isDisabled(),true);
  await page.waitForFunction(count=>window.actionFixture.getTopicCalls().length===count+1,topicReads);
  await page.evaluate(()=>window.actionFixture.releaseTopicGet());await composerReady();
  assert.equal(await page.getByText("Checking cached topic…",{exact:true}).count(),0);
  await ensureFiles();
  const originalDraft=await composer.inputValue(),originalCaption=await caption().inputValue();
  await page.evaluate(thread=>window.actionFixture.crowdedComposer(thread,true),scope);
  await page.waitForFunction(()=>document.querySelectorAll('.composer-outbox-list > li').length===12);
  const original=await snapshot();
  try{
    for(const source of sources){
      await open(source);assert.equal(await openButtons(source).count(),2);
      for(const text of ["Remote-only preview","Old fixture without proof"]){const row=panel(source).getByRole("listitem").filter({hasText:text});
        assert.equal(await row.getByRole("button",{name:"Open saved message",exact:true}).count(),0,"uncached/old fixture previews receive no Open affordance");}
      assert.equal((await panel(source).textContent()).includes("preview-session-"),false,"opaque context never renders as content");
      assert.equal(await panel(source).getByText("private preview file.txt",{exact:true}).count(),0);
      await panel(source).getByRole("button",{name:"Reveal attachment details",exact:true}).first().click();
      await panel(source).getByRole("button",{name:"Reveal spoiler",exact:true}).first().click();
      const revealed=await panel(source).getByRole("button",{name:"Reveal spoiler",exact:true}).count();
      await page.evaluate(()=>window.actionFixture.nextCachedOpen("error"));const before=(await calls()).length;await openButtons(source).first().click();
      await panel(source).getByText("This message is not saved here.",{exact:true}).waitFor();assert.equal((await calls()).length,before+1);
      assert.equal(await panel(source).getByText("private preview file.txt",{exact:true}).count(),1,"honest failure preserves explicit reveal state");
      assert.equal(await panel(source).getByRole("button",{name:"Reveal spoiler",exact:true}).count(),revealed);
      assert.equal(await openButtons(source).first().isDisabled(),true,"failure requires explicit page refresh, never fresh-owner fallback");
      await refresh(source);assert.equal(await panel(source).getByText("private preview file.txt",{exact:true}).count(),0);
      assert.equal(await panel(source).getByRole("button",{name:"Reveal spoiler",exact:true}).count(),2,"same-result refresh hides caption spoilers");
      if(screenshotDir)await page.screenshot({path:join(screenshotDir,`preview-navigation-${source.read}-desktop.png`),fullPage:true});
      await openButtons(source).first().focus();await page.keyboard.press("Enter");await target(source,"forum-remote");assert.deepEqual(await snapshot(),original);
      await button("Back to latest saved messages").click();await page.locator('.thread-search-target').waitFor({state:"hidden"});
    }
    // The shared actual-open slot belongs to SelectedThread, not either modal.
    await open(sources[0]);await page.evaluate(()=>window.actionFixture.nextCachedOpen("hold"));const heldBefore=(await calls()).length;
    await openButtons(sources[0]).first().click();await page.waitForFunction(count=>window.actionFixture.cachedOpenCalls().length===count+1,heldBefore);
    await close(sources[0]);await button(sources[1].name).click();await ready(sources[1]);
    await panel(sources[1]).getByRole("button",{name:"Search media",exact:true}).click();await panel(sources[1]).getByText("Remote-only preview",{exact:true}).waitFor();
    assert.equal(await openButtons(sources[1]).first().isDisabled(),true);assert.equal((await calls()).length,heldBefore+1);
    await page.evaluate(()=>window.actionFixture.releaseCachedOpen());await page.waitForFunction(()=>[...document.querySelectorAll('.shared-media-panel button')].some(button=>button.textContent==='Open saved message'&&!button.disabled));
    assert.equal(await page.locator('.thread-search-target').count(),0,"disposed pinned success cannot adopt behind the other panel");await close(sources[1]);
    // Actual page reads also stay admitted across close/reopen; settlement must
    // rerender the reopened persistent component without an unrelated event.
    for(const source of sources){
      await open(source);await page.evaluate(read=>read==="pinned"?window.actionFixture.nextPinned("hold"):window.actionFixture.nextMedia("hold"),source.read);
      const count=await reads(source);await panel(source).getByRole("button",{name:source.refresh,exact:true}).click();
      await page.waitForFunction(({read,count})=>(read==="pinned"?window.actionFixture.pinnedCalls().length:window.actionFixture.mediaCalls().length)===count+1,{read:source.read,count});
      await close(source);await button(source.name).click();
      assert.equal(await panel(source).getByRole("button",{name:source.refresh,exact:true}).isDisabled(),true);assert.equal(await reads(source),count+1);
      await page.evaluate(read=>read==="pinned"?window.actionFixture.releasePinned():window.actionFixture.releaseMedia(),source.read);
      await ready(source);assert.equal(await panel(source).getByRole("listitem").count(),0,"old page cannot refill reopened modal");
      await refresh(source);assert.equal(await openButtons(source).count(),2);await close(source);
    }
    // Later explicit History intent wins over a held preview open. Closing the
    // modal alone is not completion of its real admitted request.
    for(const intent of ["Back to latest saved messages","Refresh"]){
      await open(sources[0]);await openButtons(sources[0]).first().click();await target(sources[0],"forum-remote");
      await open(sources[0]);await page.evaluate(()=>window.actionFixture.nextCachedOpen("hold"));const count=(await calls()).length;
      await openButtons(sources[0]).last().click();await page.waitForFunction(count=>window.actionFixture.cachedOpenCalls().length===count+1,count);await close(sources[0]);
      const control=intent==="Refresh"?page.locator('.thread-header').getByRole("button",{name:intent,exact:true}):button(intent);
      await control.scrollIntoViewIfNeeded();await control.click();await page.locator('.thread-search-target').waitFor({state:"hidden"});
      await page.evaluate(()=>window.actionFixture.releaseCachedOpen());await button("Pinned messages").click();await ready(sources[0]);
      await page.waitForFunction(()=>[...document.querySelectorAll('.pinned-panel button')].some(button=>button.textContent==='Open saved message'&&!button.disabled));
      assert.equal(await page.locator('.thread-search-target').count(),0,`late open cannot overwrite ${intent}`);await close(sources[0]);
    }
    // A kind/query edit revokes the issuing result; a late error stays silent.
    await open(sources[1]);await page.evaluate(()=>window.actionFixture.nextCachedOpen("holdError"));await openButtons(sources[1]).first().click();
    await panel(sources[1]).getByRole("textbox",{name:"Search shared media",exact:true}).fill("new literal <query>");
    await page.evaluate(()=>window.actionFixture.releaseCachedOpen());await ready(sources[1]);
    assert.equal(await panel(sources[1]).getByText("This message is not saved here.",{exact:true}).count(),0);assert.equal(await openButtons(sources[1]).count(),0);
    assert.equal(await page.locator('.thread-search-target').count(),0);await close(sources[1]);
    // Malformed and expired proof are distinct from successful empty results.
    await page.evaluate(()=>window.actionFixture.nextPreviewProof("malformed"));await button("Pinned messages").click();
    await panel(sources[0]).getByText(/Refresh pinned messages before loading more/).waitFor();assert.equal(await openButtons(sources[0]).count(),0);
    await page.evaluate(()=>window.actionFixture.nextPreviewProof("expired"));await refresh(sources[0]);await openButtons(sources[0]).first().click();
    await panel(sources[0]).getByText("This saved-message link expired or changed. Refresh previews.",{exact:true}).waitFor();
    assert.equal(await openButtons(sources[0]).first().isDisabled(),true);await close(sources[0]);
    // Actual pending/rejected watch does not issue a preview request or open.
    const watched=await reads(sources[0]);await page.evaluate(()=>window.actionFixture.subscriptionMode("hold"));await button("Pinned messages").click();
    await panel(sources[0]).getByText("Watching account changes…",{exact:true}).waitFor();assert.equal(await reads(sources[0]),watched);await close(sources[0]);
    await page.evaluate(()=>window.actionFixture.releaseSubscriptions());assert.equal(await reads(sources[0]),watched);
    await page.evaluate(()=>window.actionFixture.subscriptionMode("error"));await button("Pinned messages").click();
    await panel(sources[0]).getByText("Could not watch account changes. Close and reopen pinned messages.",{exact:true}).waitFor();
    assert.equal(await reads(sources[0]),watched);assert.equal(await openButtons(sources[0]).count(),0);await close(sources[0]);await page.evaluate(()=>window.actionFixture.subscriptionMode("normal"));
    // Cross-account late response never replaces the other account's real page.
    await open(sources[0]);await page.evaluate(()=>window.actionFixture.nextCachedOpen("hold"));await openButtons(sources[0]).first().click();
    await page.evaluate(()=>document.querySelector('[aria-label="Beta, Fixture, connected"]').click());
    await page.getByRole("button").filter({hasText:"Beta chat"}).click();await page.getByRole("heading",{name:"Beta chat",exact:true}).waitFor();
    await page.evaluate(()=>window.actionFixture.releaseCachedOpen());assert.equal(await page.locator('.thread-search-target').count(),0);
    await button("Alpha, Fixture, connected").click();await page.getByRole("button").filter({hasText:"Alpha chat"}).click();await chooseTopic("Alpha Remote <topic>");await composerReady();await ensureFiles();
    assert.deepEqual(await snapshot(),original);
    // Whole chat remains the parent even when the actual cached target is a
    // topic message; neither panel can rekey the composer or topic picker.
    await page.evaluate(thread=>window.actionFixture.crowdedComposer(thread,false),scope);await button("Whole chat").click();await composerReady();await ensureFiles();
    const whole=await snapshot();
    for(const source of sources){await open(source);await openButtons(source).first().click();await target(source,null);assert.deepEqual(await snapshot(),whole);
      await button("Back to latest saved messages").click();await page.locator('.thread-search-target').waitFor({state:"hidden"});}
    await chooseTopic("Alpha Remote <topic>");await composerReady();await ensureFiles();
    assert.equal(await composer.inputValue(),originalDraft);assert.equal(await caption().inputValue(),originalCaption);
    // Both short RU modals have a genuinely reachable keyboard Open control.
    await page.evaluate(()=>window.actionFixture.externalPreferences({locale:"ru"}));await page.setViewportSize({width:375,height:667});
    for(const source of sources){
      await button(source.read==="pinned"?"Закреплённые сообщения":"Общие вложения").scrollIntoViewIfNeeded();
      await button(source.read==="pinned"?"Закреплённые сообщения":"Общие вложения").click();
      if(source.read==="media"){const search=panel(source).getByRole("button",{name:"Найти вложения",exact:true});await search.click();}
      const control=panel(source).getByRole("button",{name:"Открыть сохранённое сообщение",exact:true}).first();await control.waitFor();
      await page.waitForFunction(selector=>{const element=document.querySelector(selector);return element&&[...element.querySelectorAll('button')].some(button=>button.textContent==='Открыть сохранённое сообщение'&&!button.disabled);},source.panel);
      await control.scrollIntoViewIfNeeded();await control.focus();
      assert.equal(await control.evaluate(element=>{const box=element.getBoundingClientRect(),hit=document.elementFromPoint(box.x+box.width/2,box.y+box.height/2);return !element.disabled&&document.activeElement===element&&(hit===element||element.contains(hit));}),true);
      assert.equal(await panel(source).evaluate(element=>element.scrollWidth<=element.clientWidth+1),true);
      if(screenshotDir)await page.screenshot({path:join(screenshotDir,`preview-navigation-${source.read}-russian-375.png`),fullPage:true});
      const beforeKeyboardOpen=(await calls()).length;await page.keyboard.press("Enter");
      await page.waitForFunction(count=>window.actionFixture.cachedOpenCalls().length===count+1,beforeKeyboardOpen);
      await panel(source).waitFor({state:"hidden"});
      assert.ok(await page.locator('.thread-stage').evaluate(element=>element.clientHeight)>=80,"real saved-message navigation retains a nonzero History viewport beside wrapped RU tools and expanded files");
      await target(source,"forum-remote");
      await button("К последним сохранённым сообщениям").click();await page.locator('.thread-search-target').waitFor({state:"hidden"});
    }
    const admitted=(await calls()).slice(firstOpens);assert.ok(admitted.length>8);assert.ok(admitted.every(call=>typeof call.params.context==="string"&&call.params.context.startsWith("preview-session-")),"every preview attempt keeps its original proof; no null/fresh fallback");
  }finally{
    for(const source of sources)if(await panel(source).count())await panel(source).getByRole("button",{name:source.read==="pinned"?/^(Close panel|Закрыть панель)$/:/^(Close shared media|Закрыть общие вложения)$/,exact:true}).click();
    await page.evaluate(({preferences,scope})=>{window.actionFixture.releasePinned();window.actionFixture.releaseMedia();window.actionFixture.releaseCachedOpen();window.actionFixture.releaseSubscriptions();window.actionFixture.subscriptionMode("normal");
      window.actionFixture.crowdedComposer(scope,false);window.actionFixture.previewNavigation(false);window.actionFixture.externalPreferences(preferences);},{preferences,scope});
    await page.setViewportSize({width:1280,height:900});await page.waitForFunction(locale=>document.documentElement.lang===locale,preferences.locale);
  }
}
