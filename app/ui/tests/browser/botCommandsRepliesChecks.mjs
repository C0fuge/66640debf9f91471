import { chooseAccountAction } from "./accountActions.mjs";
import assert from "node:assert/strict";
import { join } from "node:path";
import { clickVisibleMessageAction,clickVisibleSenderProfile } from "./visibleSender.mjs";

// Synthetic actual History selections and issued purpose contexts. Native root,
// bot identity and cancellation are independently exercised in plugin/App gates.
export async function checkBotCommandsReplies({page,screenshotDir,chooseTopic}){
  const button=name=>page.getByRole("button",{name,exact:true}),profile=()=>page.locator('.profile-card'),lookup=()=>page.locator('.contact-lookup-panel'),reply=()=>page.locator('.message-replies-panel');
  const commands=()=>page.getByRole("region",{name:"Command observations",exact:true}),items=()=>reply().locator('.reply-preview-list > li');
  const composer=page.locator('.composer-form textarea'),caption=()=>page.locator('.composer-file-review textarea'),scope={accountId:"Alpha",chatId:"chat",topicId:"forum-remote"};
  const preferences=await page.evaluate(()=>structuredClone(window.actionFixture.preferences().preferences));
  const commandCalls=()=>page.evaluate(()=>window.actionFixture.botCommandCalls()),replyCalls=()=>page.evaluate(()=>window.actionFixture.messageReplyCalls());
  const composerReady=()=>page.waitForFunction(()=>{const element=document.querySelector('.composer-form textarea');return element&&!element.disabled;});
  async function files(){const disclosure=page.locator('.composer-files .composer-disclosure');if(await disclosure.getAttribute('aria-expanded')!=="true")await disclosure.click();await caption().waitFor();}
  async function latestTopicHistoryReady(){
    // A re-opened topic can land on unread history. Wait for this topic's
    // latest-page read, then use the ordinary Latest control before choosing
    // a virtualized row at the measured bottom.
    const position=allowLatest=>page.waitForFunction(({scope,allowLatest})=>{
      const history=document.querySelector('.thread-scroll'),heading=document.querySelector('.thread-heading h2');
      const call=window.actionFixture.cachedHistoryCalls().at(-1),thread=call?.params.thread;
      const tail=window.actionFixture.cachedHistoryTail(scope);
      if(!history||history.getAttribute('aria-busy')!=="false"||heading?.textContent!=="Alpha Remote <topic>"
        ||thread?.accountId!==scope.accountId||thread.chatId!==scope.chatId||thread.topicId!==scope.topicId||call.params.window.kind!=="latest"
        ||!tail||history.clientHeight<=0)return false;
      const row=[...history.querySelectorAll('[data-message-id]')].find(element=>element.dataset.messageId===tail);
      if(row){
        const clip=history.getBoundingClientRect(),box=row.getBoundingClientRect();
        if(box.height>0&&Math.abs(history.scrollHeight-history.scrollTop-history.clientHeight)<=1&&Math.abs(box.bottom-clip.bottom)<=1)return "bottom";
      }
      return allowLatest&&history.parentElement?.querySelector('.thread-latest')?"above":false;
    },{scope,allowLatest},{timeout:30_000});
    const settled=await position(true);
    const above=await settled.jsonValue()==="above";
    await settled.dispose();
    if(above){
      await button("Latest ↓").click();
      await (await position(false)).dispose();
    }
  }
  const snapshot=()=>page.evaluate(()=>({draft:document.querySelector('.composer-form textarea').value,caption:document.querySelector('.composer-file-review textarea').value,
    heading:document.querySelector('.thread-heading h2').textContent,reply:document.querySelector('.composer-reply')?.textContent??null,outbox:document.querySelectorAll('.composer-outbox-list > li').length,
    warning:document.querySelector('.composer-warning')?.textContent??null,sends:window.actionFixture.sends().length,mutations:window.actionFixture.calls().length}));
  const commandReady=()=>page.waitForFunction(()=>[...document.querySelectorAll('.bot-commands-box button')].some(control=>/^(Check sender commands|Read bot commands|Refresh commands)$/.test(control.textContent)&&!control.disabled));
  const repliesReady=()=>page.waitForFunction(()=>[...document.querySelectorAll('.message-replies-panel button')].some(control=>control.textContent==='Refresh replies'&&!control.disabled));
  async function openProfile(){await composerReady();await clickVisibleSenderProfile(page);await profile().getByRole("heading",{name:"Alpha sender <profile>",exact:true}).waitFor();await commandReady();}
  async function readCommands(mode="normal"){await page.evaluate(mode=>window.actionFixture.nextCommandRead(mode),mode);await commands().getByRole("button",{name:/^(Check sender commands|Read bot commands|Refresh commands)$/}).click();await commandReady();
    // The shared lane settles before commandRead adopts its result. Wait for
    // the actual normal observation before assertions/screenshots at both entry points.
    if(mode==="normal")await commands().getByText("Literal <script> commands & 😀",{exact:true}).waitFor();}
  async function openReplies(){await composerReady();await clickVisibleMessageAction(page,"Check replies");await repliesReady();}
  const closeReplies=()=>reply().getByRole("button",{name:"Close replies",exact:true}).click();
  async function refreshReplies(mode="normal"){await page.evaluate(mode=>window.actionFixture.nextReplyRead(mode),mode);await reply().getByRole("button",{name:"Refresh replies",exact:true}).click();await repliesReady();}
  async function reachable(control){await control.scrollIntoViewIfNeeded();await control.focus();const result=await control.evaluate(element=>{
    const box=element.getBoundingClientRect(),hit=document.elementFromPoint(box.x+box.width/2,box.y+box.height/2);
    return {enabled:!element.disabled,focused:document.activeElement===element,hit:hit===element||element.contains(hit),
      label:element.textContent,active:document.activeElement?.textContent?.slice(0,160),point:{x:box.x+box.width/2,y:box.y+box.height/2},hitLabel:hit?.textContent?.slice(0,160)};});
    const accepted=result.enabled&&result.focused&&result.hit;
    if(!accepted&&screenshotDir)await page.screenshot({path:join(screenshotDir,"reply-discovery-reachability-failure.png"),fullPage:true}).catch(()=>{});
    assert.equal(accepted,true,`actual discovery control accepts keyboard and pointer after ordinary scrolling: ${JSON.stringify(result)}`);}
  await page.evaluate(()=>window.actionFixture.discoveryReads(true));await chooseTopic("Alpha Remote <topic>");await composerReady();await files();
  const initialDraft=await composer.inputValue(),initialCaption=await caption().inputValue();await page.evaluate(scope=>window.actionFixture.crowdedComposer(scope,true),scope);
  await page.waitForFunction(()=>document.querySelectorAll('.composer-outbox-list > li').length===12);const original=await snapshot();
  try{
    const before=(await commandCalls()).length;await openProfile();assert.equal((await commandCalls()).length,before,"sender profile never guesses/fetches bot classification automatically");await readCommands();
    await commands().getByText("Literal <script> commands & 😀",{exact:true}).waitFor();assert.equal(await commands().locator('script,img,a,input').count(),0);
    let call=(await commandCalls()).at(-1);assert.equal(call.params.source.kind,"sender");assert.equal(call.params.source.scope,"private");assert.equal(call.params.source.selection.ownerContext.accountId,"Alpha");
    assert.match(call.params.source.selection.rowKey,/^[1-9]\d*$/);assert.equal(await commands().getByRole("button",{name:/send|insert|retry/i}).count(),0);
    await commands().getByRole("combobox",{name:"Command context",exact:true}).selectOption("conversation");assert.equal((await commandCalls()).length,before+1,"scope choice alone performs no query");await readCommands();
    await commands().getByText("Commands observed for this conversation, not a topic-specific scope.",{exact:true}).waitFor();call=(await commandCalls()).at(-1);assert.equal(call.params.source.thread.topicId,"forum-remote");assert.equal(call.params.source.scope,"conversation");
    for(const mode of ["empty","malformed","foreign","scope","nonbot"]){await readCommands(mode);
      assert.equal(await commands().getByText("The bot returned an empty command list.",{exact:true}).count(),mode==="empty"?1:0);if(mode!=="empty")assert.equal(await commands().getByRole("listitem").count(),0);
    }
    // A scope switch cannot free an actual held command call or adopt its result.
    await page.evaluate(()=>window.actionFixture.nextCommandRead("hold"));await commands().getByRole("button",{name:"Refresh commands",exact:true}).click();const heldCommands=(await commandCalls()).length;
    await commands().getByRole("combobox",{name:"Command context",exact:true}).selectOption("private");assert.equal(await commands().getByRole("button",{name:"Refresh commands",exact:true}).isDisabled(),true);
    await page.evaluate(()=>window.actionFixture.releaseCommandRead());await commandReady();assert.equal(await commands().getByRole("listitem").count(),0);assert.equal((await commandCalls()).length,heldCommands);await readCommands();
    if(screenshotDir){await commands().getByText("Literal <script> commands & 😀",{exact:true}).scrollIntoViewIfNeeded();
      await page.screenshot({path:join(screenshotDir,"sender-command-observations.png"),fullPage:true});}await profile().getByRole("button",{name:"Close profile",exact:true}).click();
    await chooseAccountAction(page, "Find a user or chat");await lookup().getByRole("textbox",{name:"Lookup value",exact:true}).fill("known_bot");await lookup().getByRole("button",{name:"Find",exact:true}).click();await commandReady();
    const lookupWrites=await page.evaluate(()=>window.actionFixture.contactCalls().length);assert.equal(await lookup().locator('.contact-actions').count(),0,"bot read proof does not need contact write proof");await readCommands();
    call=(await commandCalls()).at(-1);assert.equal(call.params.source.kind,"lookup");assert.match(call.params.source.botContext,/^bot-read-proof-/);assert.equal(await page.evaluate(()=>window.actionFixture.contactCalls().length),lookupWrites);
    for(const mode of ["unknown","nonbot","legacy","self","deleted"]){await page.evaluate(mode=>window.actionFixture.botLookupMode(mode),mode);await lookup().getByRole("textbox",{name:"Lookup value",exact:true}).fill("known_bot");await lookup().getByRole("button",{name:"Find",exact:true}).click();
      await page.waitForFunction(()=>[...document.querySelectorAll('.contact-lookup-form button')].some(control=>control.textContent==='Find'&&!control.disabled));assert.equal(await lookup().locator('.bot-commands-box').count(),0);
    }
    await lookup().getByRole("button",{name:"Close lookup",exact:true}).click();
    await page.evaluate(()=>window.actionFixture.botLookupMode("normal"));
    // Reply page carries genuine source selection; it is never a cached History row.
    await openReplies();await items().getByText("Literal remote <reply> 😀",{exact:true}).waitFor();const first=(await replyCalls()).at(-1);
    assert.equal(first.params.limit,32);assert.equal(first.params.cursor,null);assert.equal(first.params.selection.ownerContext.accountId,"Alpha");assert.equal(first.params.thread.topicId,"forum-remote");
    assert.equal(await reply().getByRole("button",{name:/send|join|download|save|open saved/i}).count(),0);await reply().getByRole("button",{name:"Load more replies",exact:true}).click();await repliesReady();
    assert.equal(await items().count(),2);assert.equal((await replyCalls()).at(-1).params.cursor.startsWith("reply-app-cursor-"),true);
    for(const mode of ["empty","short","foreign","child"]){await refreshReplies(mode);
      if(mode==="empty")await reply().getByText("End of the observed reply query.",{exact:true}).waitFor();
      if(mode==="short"){assert.equal(await items().count(),0);assert.equal(await reply().getByRole("button",{name:"Load more replies",exact:true}).isEnabled(),true);}
      if(mode==="foreign"||mode==="child"){assert.equal(await items().count(),0);assert.equal(await reply().getByText("End of the observed reply query.",{exact:true}).count(),0);}
    }
    for(const mode of ["duplicate","cycle","peer"]){await refreshReplies();await page.evaluate(mode=>window.actionFixture.nextReplyRead(mode),mode);await reply().getByRole("button",{name:"Load more replies",exact:true}).click();await repliesReady();assert.equal(await items().count(),1);assert.equal(await reply().getByRole("button",{name:"Load more replies",exact:true}).isDisabled(),true);}
    // Identical immediate refresh must re-hide both text and attachment spoilers.
    await refreshReplies("spoiler");const textSpoiler=reply().getByRole("button",{name:"Reveal spoiler",exact:true});await textSpoiler.click();await reply().getByRole("button",{name:"Reveal attachment details",exact:true}).click();await reply().getByText("Private <reply>.txt",{exact:true}).waitFor();
    await refreshReplies("spoiler");assert.equal(await reply().getByText("Private <reply>.txt",{exact:true}).count(),0);assert.equal(await reply().getByRole("button",{name:"Reveal spoiler",exact:true}).count(),1);
    await refreshReplies("many");for(let index=0;index<7;++index){await page.evaluate(()=>window.actionFixture.nextReplyRead("many"));await reply().getByRole("button",{name:"Load more replies",exact:true}).click();await repliesReady();}
    await reply().getByText("More replies may exist. Refresh to start another review.",{exact:true}).waitFor();assert.equal(await reply().getByRole("button",{name:"Load more replies",exact:true}).isDisabled(),true);await closeReplies();
    // Native discussion peer can differ. The source/composer is not redirected.
    await page.evaluate(()=>window.actionFixture.chatScope("Alpha","channel",null));
    // Parent scope adoption is asynchronous. The old enabled topic composer and
    // aria-busy=false History can still be mounted until this new whole-chat
    // selection replaces them; do not choose/focus a row from that old subtree.
    await page.locator('.thread-heading').getByRole("heading",{name:"Alpha chat",exact:true}).waitFor();
    await page.locator('.thread-heading').getByText("Channel",{exact:true}).waitFor();await composerReady();
    const channelReads=(await replyCalls()).length;await openReplies();await reply().getByText("Replies were returned in a different conversation. This preview does not open it.",{exact:true}).waitFor();
    assert.equal((await replyCalls()).length,channelReads+1);assert.equal((await replyCalls()).at(-1).params.thread.topicId,null,"the one admitted read uses the actually selected whole-chat source");
    assert.equal((await replyCalls()).at(-1).params.selection.ownerContext.accountId,"Alpha");
    assert.equal((await reply().textContent()).includes("actual-discussion-private-id"),false);await closeReplies();await page.evaluate(()=>window.actionFixture.chatScope("Alpha","group",null));await chooseTopic("Alpha Remote <topic>");await composerReady();await files();await latestTopicHistoryReady();
    // Read lane remains occupied across actual account/component replacement.
    const beforeHeldReplies=(await replyCalls()).length;
    await page.evaluate(()=>window.actionFixture.nextReplyRead("hold"));await clickVisibleMessageAction(page,"Check replies",{checkFocusRetention:true});await reply().getByText("Reading replies…",{exact:true}).waitFor();
    assert.equal((await replyCalls()).length,beforeHeldReplies+1,"focus and wheel scrolling never read replies; the ordinary click admits exactly one held read");
    assert.deepEqual((await replyCalls()).at(-1).params.thread,scope,"held read uses the restored topic History source");
    const heldAlpha=(await replyCalls()).filter(call=>call.params.thread.accountId==="Alpha").length;await closeReplies();
    await button("Beta, Fixture, connected").click();await button("Alpha, Fixture, connected").click();await page.getByRole("button").filter({hasText:"Alpha chat"}).click();await chooseTopic("Alpha Remote <topic>");await composerReady();await files();await latestTopicHistoryReady();await clickVisibleMessageAction(page,"Check replies");
    assert.equal(await reply().getByRole("button",{name:"Refresh replies",exact:true}).isDisabled(),true);await page.evaluate(()=>window.actionFixture.releaseReplyRead());await repliesReady();assert.equal(await items().count(),0);
    assert.equal((await replyCalls()).filter(call=>call.params.thread.accountId==="Alpha").length,heldAlpha);await refreshReplies("spoiler");
    const localeReads=(await replyCalls()).length;await page.evaluate(()=>window.actionFixture.externalPreferences({locale:"ru"}));await page.setViewportSize({width:375,height:667});
    const ruReveal=reply().getByRole("button",{name:"Показать сведения о вложении",exact:true});await reachable(ruReveal);await page.keyboard.press("Enter");await reply().getByText("Private <reply>.txt",{exact:true}).waitFor();assert.equal((await replyCalls()).length,localeReads);
    const ruClose=reply().getByRole("button",{name:"Закрыть ответы",exact:true});await reachable(ruClose);
    // A parent locale render must not reattach the revealed attachment's ref
    // and pull focus away from the user's current footer control.
    await page.evaluate(()=>window.actionFixture.externalPreferences({locale:"en"}));const enClose=reply().getByRole("button",{name:"Close replies",exact:true});await enClose.waitFor();
    assert.equal(await enClose.evaluate(element=>document.activeElement===element),true,"revealed attachment does not steal footer focus on a locale render");
    await page.evaluate(()=>window.actionFixture.externalPreferences({locale:"ru"}));await ruClose.waitFor();
    assert.equal(await ruClose.evaluate(element=>document.activeElement===element),true,"footer keeps keyboard focus after restoring Russian");assert.equal((await replyCalls()).length,localeReads);
    if(screenshotDir)await page.screenshot({path:join(screenshotDir,"reply-preview-russian-375.png"),fullPage:true});await page.keyboard.press("Escape");
    await page.evaluate(()=>window.actionFixture.externalPreferences({locale:"en"}));await page.setViewportSize({width:1280,height:900});await composerReady();
    const beforeWatch=(await replyCalls()).length;await page.evaluate(()=>window.actionFixture.subscriptionMode("hold"));await clickVisibleMessageAction(page,"Check replies");await reply().getByText("Watching account changes…",{exact:true}).waitFor();assert.equal((await replyCalls()).length,beforeWatch);await closeReplies();await page.evaluate(()=>window.actionFixture.releaseSubscriptions());
    await page.evaluate(()=>window.actionFixture.subscriptionMode("error"));await clickVisibleMessageAction(page,"Check replies");await reply().getByText("Could not watch the reply source. Close and reopen replies.",{exact:true}).waitFor();assert.equal((await replyCalls()).length,beforeWatch);await closeReplies();await page.evaluate(()=>window.actionFixture.subscriptionMode("normal"));
    assert.deepEqual(await snapshot(),original);
  }finally{
    for(const [container,label] of [[reply(),/^(Close replies|Закрыть ответы)$/],[profile(),/^(Close profile|Закрыть профиль)$/],[lookup(),/^(Close lookup|Закрыть поиск)$/]])if(await container.count())await container.getByRole("button",{name:label,exact:true}).click();
    await page.evaluate(({scope,preferences})=>{window.actionFixture.releaseCommandRead();window.actionFixture.releaseReplyRead();window.actionFixture.releaseSubscriptions();window.actionFixture.subscriptionMode("normal");window.actionFixture.chatScope("Alpha","group",null);
      window.actionFixture.crowdedComposer(scope,false);window.actionFixture.discoveryReads(false);window.actionFixture.externalPreferences(preferences);},{scope,preferences});
    await page.setViewportSize({width:1280,height:900});await composerReady();
  }
  assert.equal(await composer.inputValue(),initialDraft);assert.equal(await caption().inputValue(),initialCaption);
}
