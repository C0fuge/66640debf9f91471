import assert from 'node:assert/strict';
import {join} from 'node:path';
export async function checkClearHistory({page,screenshotDir,chooseTopic}){
 const panel=()=>page.locator('dialog.clear-history-panel:not(.clear-history-review)'),review=()=>page.locator('dialog.clear-history-review');
 const flags=()=>page.locator('.chat-flags-panel');
 const button=(name,scope=panel())=>scope.getByRole('button',{name,exact:true});
 const names={en:{open:'Clear chat history',read:'Review clear history',confirm:'Open clear history confirmation',cancel:'Cancel',close:'Close',clear:'Clear history for this account',ack:'I understand the reviewed scope and that Contact Hub cannot undo this clearing.',unknown:'History clear outcome unknown',status:'Check original attempt status'},ru:{open:'Очистить историю чата',read:'Проверить очистку истории',confirm:'Открыть подтверждение очистки истории',cancel:'Отмена',close:'Закрыть',clear:'Очистить историю для этого аккаунта',ack:'Я понимаю проверенный объём очистки и то, что Contact Hub не сможет её отменить.',unknown:'Результат очистки истории неизвестен',status:'Проверить статус исходной попытки'}};
 let language='en';const n=()=>names[language];
 const counts=()=>page.evaluate(()=>{const calls=window.actionFixture.clearHistoryCalls();return {reviews:calls.filter(c=>c.method==='reviewClearHistory').length,writes:calls.filter(c=>c.method==='clearHistory').length,status:calls.filter(c=>c.method==='clearHistoryStatus').length};});
 const back=async()=>{if(await page.locator('.hub').getAttribute('data-thread-open')==='true'&&await page.locator('.back-to-chats').isVisible())await page.locator('.back-to-chats').click();};
 async function open({pending=false}={}){await back();await page.locator('.chat-pane').getByRole('button',{name:/^(Chat preferences for Alpha chat|Настройки чата «Alpha chat»)$/}).click();await button(n().open,flags()).click();await panel().waitFor();if(!pending)await page.waitForFunction(()=>[...document.querySelectorAll('dialog.clear-history-panel:not(.clear-history-review) button')].some(b=>/^(Review clear history|Проверить очистку истории)$/.test(b.textContent)&&!b.disabled));}
 async function close({cleanup=false}={}){
  const cancelName=cleanup?/^(Cancel|Отмена)$/:n().cancel,closeName=cleanup?/^(Close|Закрыть)$/:n().close;
  if(await review().isVisible()){await button(cancelName,review()).click();await review().waitFor({state:'hidden'});}
  if(await panel().isVisible()){await button(closeName).click();await panel().waitFor({state:'hidden'});}
  // The modal is portalled to body; its desktop opener can be hidden after a
  // mobile resize. Return through the real navigation before closing flags.
  if(await flags().count()){
   await back();if(!cleanup)await flags().waitFor({state:'visible'});
   if(await flags().isVisible()){await button(closeName,flags()).click();await flags().waitFor({state:'hidden'});}
  }
 }
 async function read(){await button(n().read).click();await button(n().confirm).waitFor();}
 async function humanReview(){await button(n().confirm).click();await review().waitFor();assert.equal(await review().evaluate(e=>e.matches(':modal')),true);assert.equal(await button(n().cancel,review()).evaluate(e=>document.activeElement===e),true,'Cancel receives initial focus');assert.equal(await review().getByRole('checkbox',{name:n().ack,exact:true}).isChecked(),false);assert.equal(await button(n().clear,review()).isDisabled(),true);}
 async function geometry(scope){const result=await scope.evaluate(element=>{const box=element.getBoundingClientRect();return {fits:box.left>=0&&box.right<=innerWidth+1&&box.top>=0&&box.bottom<=innerHeight+1,horizontal:element.scrollWidth<=element.clientWidth+1,visible:box.width>0&&box.height>0};});assert.deepEqual(result,{fits:true,horizontal:true,visible:true});}
 async function hit(control){await control.scrollIntoViewIfNeeded();assert.equal(await control.evaluate(e=>{const r=e.getBoundingClientRect(),at=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return r.height>=44&&(at===e||e.contains(at));}),true,'44px action is hittable');}
 async function capture(name,scope){await geometry(scope);if(screenshotDir)await page.screenshot({path:join(screenshotDir,name),fullPage:true});}
 async function diagnose(){
  try{
   const context=await page.evaluate(()=>({
    locale:document.documentElement.lang,threadOpen:document.querySelector('.hub')?.getAttribute('data-thread-open'),viewport:{width:innerWidth,height:innerHeight},
    panels:[...document.querySelectorAll('dialog.clear-history-panel,.chat-flags-panel')].slice(0,3).map(element=>{
     const box=element.getBoundingClientRect();return {className:element.className,open:element.open,modal:element.matches(':modal'),box:{x:box.x,y:box.y,width:box.width,height:box.height},
      buttons:[...element.querySelectorAll('button')].slice(0,6).map(control=>({text:control.textContent,disabled:control.disabled}))};
    })
   }));console.error('Clear history failure context before cleanup:',JSON.stringify(context));
  }catch(error){console.error('Clear history failure context unavailable:',error);}
  if(screenshotDir)try{await page.screenshot({path:join(screenshotDir,'clear-history-failure-before-cleanup.png'),fullPage:true});}catch(error){console.error('Clear history failure screenshot unavailable:',error);}
 }
 const preferences=await page.evaluate(()=>structuredClone(window.actionFixture.preferences().preferences));
 await page.evaluate(()=>{window.actionFixture.clearHistoryTarget(true);window.actionFixture.clearHistoryEnabled(true);});
 let failed=false;
 try{
  // The six FIRST changed-surface captures use only private synthetic labels.
  for(const locale of ['en','ru']){
   language=locale;await page.evaluate(locale=>window.actionFixture.externalPreferences({locale}),locale);await page.setViewportSize({width:1280,height:900});await open();const initial=await counts();await read();await humanReview();
   assert.equal((await review().textContent()).includes('Synthetic Telegram account'),true);assert.equal((await review().textContent()).includes('Synthetic human chat'),true);assert.equal((await review().textContent()).includes('12345'),true);
   await capture(`clear-history-${locale}-desktop-human-review.png`,review());await page.keyboard.press('Enter');await review().waitFor({state:'hidden'});assert.equal((await counts()).writes,initial.writes,'Enter on initial Cancel sends no clear');
   await read();await humanReview();await page.setViewportSize({width:375,height:812});await capture(`clear-history-${locale}-375-human-review.png`,review());
   await hit(button(n().cancel,review()));await hit(button(n().clear,review()));const ack=review().getByRole('checkbox',{name:n().ack,exact:true});await ack.scrollIntoViewIfNeeded();await ack.check();await page.keyboard.press('Enter');assert.equal((await counts()).writes,initial.writes,'checkbox Enter does not submit');await review().evaluate(e=>e.querySelector('.clear-history-review-body').scrollTop=0);
   if(await review().getByRole('checkbox').count()===2)await review().getByRole('checkbox').first().check();assert.equal(await button(n().clear,review()).isEnabled(),true);await page.evaluate(()=>window.actionFixture.nextClearHistory('unknown'));await button(n().clear,review()).click();await panel().getByText(n().unknown,{exact:true}).first().waitFor();
   if(locale==='ru'){
    const closeControl=button('Закрыть');assert.equal(await closeControl.textContent(),'Закрыть');
    assert.equal(await closeControl.evaluate(element=>{const box=element.getBoundingClientRect(),style=getComputedStyle(element);return innerWidth===375&&style.whiteSpace==='nowrap'&&element.scrollWidth<=element.clientWidth+1&&box.left>=0&&box.right<=innerWidth;}),true,'Russian mobile Close stays unbroken and inside the viewport');
    await hit(closeControl);
   }
   await capture(`clear-history-${locale}-375-unknown.png`,panel());const beforeStatus=await counts();await button(n().status).first().click();assert.deepEqual(await counts(),{...beforeStatus,status:beforeStatus.status+1},'status only reads original receipt');
   await close();await open();await panel().getByText(n().unknown,{exact:true}).first().waitFor();assert.equal((await counts()).writes,initial.writes+1,'remount retains unknown without replay');
   await read();await humanReview();assert.equal(await button(n().clear,review()).isDisabled(),true,'new intent remains unchecked');await button(n().cancel,review()).click();await close();
  }
  await page.setViewportSize({width:1280,height:900});language='en';await page.evaluate(()=>window.actionFixture.externalPreferences({locale:'en'}));
  await open();await read();await humanReview();for(const box of await review().getByRole('checkbox').all())await box.check();await page.evaluate(()=>window.actionFixture.nextClearHistory('hold'));const beforePending=await counts();await button(n().clear,review()).click();await panel().getByText('History clear pending',{exact:true}).waitFor();await close();
  await page.getByRole('button',{name:'Beta, Fixture, connected',exact:true}).click();await page.getByRole('button',{name:'Alpha, Fixture, connected',exact:true}).click();await open({pending:true});await panel().getByText('History clear pending',{exact:true}).waitFor();assert.equal(await button(n().read).isDisabled(),true);assert.equal((await counts()).writes,beforePending.writes+1,'A-B-A never duplicates final');await page.evaluate(()=>window.actionFixture.releaseClearHistory());await page.waitForFunction(()=>document.querySelector('dialog.clear-history-panel:not(.clear-history-review)')?.getAttribute('aria-busy')==='false');await close();
  await page.setViewportSize({width:1280,height:900});language='en';await page.evaluate(()=>window.actionFixture.externalPreferences({locale:'en'}));await open();await read();await humanReview();await page.evaluate(()=>window.actionFixture.capability('chat.get',false));await review().waitFor({state:'hidden'});await close();await page.evaluate(()=>window.actionFixture.capability('chat.get',true));
 }catch(error){
  failed=true;console.error('Clear history checks failed before cleanup:',error);await diagnose();throw error;
 }finally{
  try{
   await close({cleanup:true});await page.evaluate(preferences=>{window.actionFixture.releaseClearHistory();window.actionFixture.clearHistoryEnabled(false);window.actionFixture.clearHistoryTarget(false);window.actionFixture.externalPreferences(preferences);},preferences);await page.setViewportSize({width:1280,height:900});await back();await page.locator('.chat-pane .chat-row').filter({hasText:'Alpha chat'}).click();await chooseTopic('Alpha Remote <topic>');
  }catch(error){if(!failed)throw error;console.error('Clear history cleanup also failed; preserving original failure:',error);}
 }
}
