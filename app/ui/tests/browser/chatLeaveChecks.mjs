import assert from "node:assert/strict";
import {join} from "node:path";
// Synthetic App/client fixture only. No account or messenger is contacted.
export async function checkChatLeave({page,screenshotDir,chooseTopic}){
 const panel=()=>page.locator('dialog.chat-leave-panel'),flags=()=>page.locator('.chat-flags-panel');
 const names={en:{open:"Leave group or channel",read:"Review leaving this chat",cancel:"Cancel",close:"Close",ack:"I understand the reviewed account and chat, and that leaving has no automatic undo.",group:"Leave this group",channel:"Leave this channel",status:"Check this leave attempt",pending:"Chat leave pending",unknown:"Chat leave outcome unknown",done:"Chat leave acknowledged"},ru:{open:"Выход из группы или канала",read:"Проверить выход из чата",cancel:"Отмена",close:"Закрыть",ack:"Я проверил аккаунт и чат и понимаю, что автоматической отмены выхода нет.",group:"Покинуть эту группу",channel:"Покинуть этот канал",status:"Проверить эту попытку выхода",pending:"Выход из чата выполняется",unknown:"Результат выхода из чата неизвестен",done:"Выход из чата подтверждён"}};
 let language="en";const n=()=>names[language],button=(name,scope=panel())=>scope.getByRole('button',{name,exact:true});
 const calls=()=>page.evaluate(()=>window.actionFixture.chatLeaveCalls().map(call=>call.method));
 const back=async()=>{if(await page.locator('.hub').getAttribute('data-thread-open')==='true'&&await page.locator('.back-to-chats').isVisible())await page.locator('.back-to-chats').click();};
 async function open(){await back();await page.locator('.chat-pane').getByRole('button',{name:/^(Chat preferences for Alpha chat|Настройки чата «Alpha chat»)$/}).click();await button(n().open,flags()).click();await panel().waitFor();await page.waitForFunction(()=>[...document.querySelectorAll('dialog.chat-leave-panel button')].some(b=>/^(Review leaving this chat|Проверить выход из чата)$/.test(b.textContent)));}
 async function close(){if(await panel().count()){await button(n().close).click();await panel().waitFor({state:'hidden'});}await back();if(await flags().isVisible()){await button(n().close,flags()).click();await flags().waitFor({state:'hidden'});}}
 async function languageTo(locale,width){language=locale;await page.evaluate(locale=>window.actionFixture.externalPreferences({locale}),locale);await page.setViewportSize({width,height:width===375?667:900});}
 async function capture(stage){for(const locale of ['en','ru']){
  await languageTo(locale,locale==='en'?1280:375);
  const isReview=stage==='review'||stage==='channel-review',safe=isReview?button(n().cancel):button(n().close);
  if(isReview)await panel().getByRole('checkbox').scrollIntoViewIfNeeded();else await panel().locator('.chat-leave-receipt').last().scrollIntoViewIfNeeded();
  await safe.focus();assert.equal(await safe.evaluate(element=>{const box=element.getBoundingClientRect();return box.width>=44&&box.height>=32&&box.x>=0&&box.right<=innerWidth&&box.y>=0&&box.bottom<=innerHeight;}),true);
  assert.equal(await panel().evaluate(element=>element.scrollWidth<=element.clientWidth+1),true);
  if(screenshotDir)await page.screenshot({path:join(screenshotDir,`chat-leave-${stage}-${locale==='en'?'en-desktop':'ru-375'}.png`),fullPage:true});
 }await languageTo('en',1280);}
 async function read(){await button(n().read).click();await panel().locator('.chat-leave-review').waitFor();await button(n().cancel).waitFor();}
 const preferences=await page.evaluate(()=>structuredClone(window.actionFixture.preferences().preferences));
 const originalDraft=await page.locator('.composer-form textarea').inputValue(),originalCaption=await page.locator('.composer-file-review textarea').count()?await page.locator('.composer-file-review textarea').inputValue():null;
 const originalSends=await page.evaluate(()=>window.actionFixture.sends().length),originalMutations=await page.evaluate(()=>window.actionFixture.calls().length);
 try{
  await languageTo('en',1280);await page.evaluate(()=>{window.actionFixture.chatLeaveTarget(true);window.actionFixture.chatLeaveEnabled(true);});
  await open();const initial=await calls();assert.equal(initial.length,0);await button(n().read).hover();await button(n().close).focus();await page.keyboard.press('Enter');assert.equal((await calls()).length,0);
  await read();assert.match(await panel().textContent(),/Original <group> & название/);assert.equal(await panel().getByRole('checkbox').isChecked(),false);assert.equal(await button(n().group).isDisabled(),true);assert.equal(await button(n().cancel).evaluate(element=>element===document.activeElement),true);
  await page.keyboard.press('Enter');assert.equal((await calls()).filter(method=>method==='leaveChat').length,0);await capture('review');
  await page.keyboard.press('Escape');await panel().locator('.chat-leave-review').waitFor({state:'hidden'});assert.equal(await panel().count(),1);assert.equal((await calls()).filter(method=>method==='leaveChat').length,0);
  await read();await page.evaluate(()=>window.actionFixture.nextChatLeave('hold'));await panel().getByRole('checkbox').check();await button(n().group).click();await panel().getByText(n().pending,{exact:true}).waitFor();assert.equal(await button(n().read).isDisabled(),true);await capture('pending');
  await page.evaluate(()=>window.actionFixture.settleChatLeave('unknown'));await button(n().status).click();await panel().getByText(n().unknown,{exact:true}).waitFor();await capture('unknown');
  const beforeClose=await calls();await close();await open();await panel().getByText(n().unknown,{exact:true}).waitFor();assert.deepEqual(await calls(),beforeClose,'remount does not query or replay');
  await button(n().status).click();assert.equal((await calls()).filter(method=>method==='leaveChat').length,1);
  // New explicit human review is independent of the retained unknown attempt.
  await page.evaluate(()=>{window.actionFixture.chatLeaveKind('broadcast');window.actionFixture.chatScope('Alpha','channel',null);});
  await read();assert.equal(await button(n().channel).isDisabled(),true);await capture('channel-review');await panel().getByRole('checkbox').check();await button(n().channel).click();await panel().getByText(n().done,{exact:true}).waitFor();await capture('ack');
  assert.equal((await calls()).filter(method=>method==='leaveChat').length,2);assert.equal(await page.evaluate(()=>window.actionFixture.sends().length),originalSends);assert.equal(await page.evaluate(()=>window.actionFixture.calls().length),originalMutations);
  // A real second event fences a held original read; late context is discarded.
  await page.evaluate(()=>window.actionFixture.nextChatLeave('holdRead'));await button(n().read).click();await page.evaluate(()=>{window.actionFixture.invalidateChatLeave({accountId:'Alpha',chatId:'chat',topicId:null});window.actionFixture.releaseChatLeave();});await page.waitForFunction(()=>![...document.querySelectorAll('dialog.chat-leave-panel')].some(element=>element.getAttribute('aria-busy')==='true'));
  assert.equal(await panel().locator('.chat-leave-review').count(),0);assert.equal((await calls()).filter(method=>method==='leaveChat').length,2);
 }finally{
  if(await panel().count())await button(n().close).click();await back();if(await flags().isVisible())await button(n().close,flags()).click();
  await page.evaluate(preferences=>{window.actionFixture.releaseChatLeave();window.actionFixture.chatLeaveEnabled(false);window.actionFixture.chatLeaveTarget(false);window.actionFixture.externalPreferences(preferences);},preferences);await page.setViewportSize({width:1280,height:900});await back();await page.locator('.chat-pane .chat-row').filter({hasText:'Alpha chat'}).click();await chooseTopic('Alpha Remote <topic>');
  await page.waitForFunction(()=>document.querySelector('.composer-form textarea')&&!document.querySelector('.composer-form textarea').disabled);assert.equal(await page.locator('.composer-form textarea').inputValue(),originalDraft);if(originalCaption!==null&&await page.locator('.composer-file-review textarea').count())assert.equal(await page.locator('.composer-file-review textarea').inputValue(),originalCaption);
 }
}
