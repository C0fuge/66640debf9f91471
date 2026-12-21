import { pressThreadAction } from "./threadActions.mjs";
import assert from 'node:assert/strict';
import {join} from 'node:path';

// Real mounted SelectedThread, AccountChats and useFolderViews. Adapter rejection
// is independently covered for socket and Tauri in clear-history-reset.test.ts.
export async function checkClearHistoryReset({page,screenshotDir,chooseTopic}){
 const button=name=>page.getByRole('button',{name,exact:true}),thread=()=>page.locator('.thread-pane'),pane=()=>page.locator('.chat-pane');
 const state=()=>page.evaluate(()=>window.actionFixture.resetFixtureState());
 const clearCalls=()=>page.evaluate(()=>window.actionFixture.clearHistoryCalls().map(call=>call.method));
 const pending=names=>page.waitForFunction(names=>names.every(name=>window.actionFixture.resetFixtureState().pending.includes(name)),names);
 const body=()=>thread().locator('.thread-message-body');
 async function ready(){const generation=(await state()).generation;await body().filter({hasText:`Synthetic reset generation ${generation}`}).waitFor();await page.waitForFunction(()=>document.querySelector('.thread-scroll')?.getAttribute('aria-busy')==='false');}
 async function recover(){await page.evaluate(()=>window.actionFixture.resetFixtureRecover());await ready();}
 async function failReset(){const before=await clearCalls();await page.evaluate(()=>window.actionFixture.resetFixtureLoseClear());await page.waitForFunction(()=>document.querySelectorAll('.thread-bubble').length===0);assert.deepEqual(await clearCalls(),before,'lost-event recovery sends no review, clear or status');}
 async function absent(){
  assert.equal(await thread().locator('.thread-bubble,.thread-search-target,.thread-page-button').count(),0,'old rows, target and gap/older controls stay discarded');
  assert.equal(await page.locator('.thread-pane-cached-focus').count(),0,'cached navigation mode is discarded');
  assert.equal(await button('Back to latest saved messages').count(),0);
  assert.equal(await page.locator('.cached-media-viewer').count(),0,'open media references are discarded');
  assert.equal(await pane().locator('.preview').filter({hasText:/Synthetic reset generation/}).count(),0,'old inbox/folder preview text never restores');
 }
 async function settleFailed(){await page.evaluate(()=>window.actionFixture.resetFixtureRelease());await thread().getByText('History unavailable',{exact:true}).waitFor();await absent();}
 async function pins(){await pressThreadAction(page,'Pinned messages');await page.locator('.pinned-panel').getByRole('button',{name:'Open saved message',exact:true}).waitFor();await page.waitForFunction(()=>[...document.querySelectorAll('.pinned-panel button')].some(element=>element.textContent==='Open saved message'&&!element.disabled));}
 async function openSaved(){await page.locator('.pinned-panel').getByRole('button',{name:'Open saved message',exact:true}).click();}
 let phase='initial reset projections',failed=false;
 async function diagnose(){
  try{
   const context=await page.evaluate(()=>{
    const fixture=window.actionFixture.resetFixtureState();
    return {generation:fixture.generation,pending:fixture.pending,calls:fixture.calls.slice(-20),
     bubbles:document.querySelectorAll('.thread-bubble').length,historyBusy:document.querySelector('.thread-scroll')?.getAttribute('aria-busy'),
     dialogs:[...document.querySelectorAll('dialog[open]')].slice(0,3).map(element=>({className:element.className,modal:element.matches(':modal'),
      statuses:[...element.querySelectorAll('[role="status"]')].slice(0,3).map(status=>status.textContent),
      images:[...element.querySelectorAll('img')].map(image=>({complete:image.complete,width:image.naturalWidth,height:image.naturalHeight}))}))};
   });console.error('Clear history reset failure context before cleanup:',JSON.stringify({phase,...context}));
  }catch(error){console.error('Clear history reset failure context unavailable:',error);}
  if(screenshotDir)try{await page.screenshot({path:join(screenshotDir,'clear-history-reset-failure-before-cleanup.png'),fullPage:true});}catch(error){console.error('Clear history reset failure screenshot unavailable:',error);}
 }
 const initial=await clearCalls();
 await page.evaluate(()=>{window.actionFixture.previewNavigation(true);window.actionFixture.resetFixtureEnabled(true);});
 try{
  await ready();await pane().locator('.preview').filter({hasText:'Synthetic reset generation 1'}).waitFor();
  // Existing unknown receipts alone must keep cached content with its notice.
  await thread().getByText('Cached messages may be stale after an unknown history clear.',{exact:true}).waitFor();assert.equal(await body().count(),1);
  assert.equal(await button('Load missing messages').count(),1);assert.equal(await button('Load earlier messages').count(),1);
  await page.evaluate(()=>window.actionFixture.resetFixtureHold(['history','listChats'],true));await pending(['history','listChats']);
  await failReset();await absent();await settleFailed();await pane().getByText('Chat updates are offline.',{exact:true}).waitFor();
  await recover();await pane().locator('.preview').filter({hasText:'Synthetic reset generation 2'}).waitFor();

  // First establish the actual cached target/focus, then hold another original
  // navigation success. Reset must discard both the displayed page and intent.
  phase='cached target navigation';await pins();await openSaved();await page.locator('.thread-search-target').waitFor();
  await page.waitForFunction(()=>document.activeElement?.getAttribute('data-message-id')==='123');
  await pins();await page.evaluate(()=>window.actionFixture.resetFixtureHold(['openCachedMessage']));await openSaved();await pending(['openCachedMessage']);
  await failReset();await settleFailed();assert.equal(await page.locator('.pinned-panel').count(),0);await recover();

  // An adopted image and both outstanding descriptor/byte stages cross reset.
  phase='adopted image reset';await button('Open saved media').click();await page.locator('.cached-media-viewer img').waitFor();
  await page.waitForFunction(()=>{const image=document.querySelector('.cached-media-viewer img');return image?.complete&&image.naturalWidth===1;});await failReset();await settleFailed();await recover();
  for(const name of ['openCachedMedia','cachedMediaSource']){
   phase=`held ${name} reset`;await page.evaluate(name=>window.actionFixture.resetFixtureHold([name]),name);await button('Open saved media').click();await pending([name]);
   await failReset();await settleFailed();await recover();
  }

  // A folder has displayed old previews and then an original held member read.
  // Its replacement definitions/list fail, so success cannot hide the bug.
  phase='folder projections reset';const folder=()=>pane().getByRole('button',{name:'Folder Synthetic reset folder',exact:true});await folder().waitFor();await folder().click();
  await pane().getByRole('list',{name:'Saved chats in this folder',exact:true}).locator('.preview').waitFor();
  await page.evaluate(()=>window.actionFixture.resetFixtureHold(['listFolderChats']));await pane().getByRole('searchbox',{name:'Search chats',exact:true}).fill('Synthetic');await pending(['listFolderChats']);
  // The cache failure status combines its prefix and nested failure reason.
  // Require the complete known error rather than matching only its text node.
  await failReset();await settleFailed();await pane().locator('.folder-local-status').getByText('Cached folders are unavailable. The connection is unavailable.',{exact:true}).waitFor();
  assert.equal(await pane().getByRole('list',{name:'Saved chats in this folder',exact:true}).locator('li').count(),0);
  await recover();await pane().getByRole('list',{name:'Saved chats in this folder',exact:true}).locator('.preview').filter({hasText:`Synthetic reset generation ${(await state()).generation}`}).waitFor();
  assert.deepEqual(await clearCalls(),initial,'all reset recovery uses cache reads only');
 }catch(error){
  failed=true;console.error('Clear history reset checks failed before cleanup:',error);await diagnose();throw error;
 }finally{
  try{
   const viewer=page.locator('dialog.cached-media-viewer');
   if(await viewer.isVisible()){await viewer.getByRole('button',{name:/^(Close viewer|Закрыть просмотр)$/,exact:true}).click();await viewer.waitFor({state:'hidden'});}
   await page.evaluate(()=>{window.actionFixture.resetFixtureRelease();window.actionFixture.resetFixtureEnabled(false);window.actionFixture.previewNavigation(false);});
   await pane().getByRole('searchbox',{name:'Search chats',exact:true}).fill('');await pane().getByRole('button',{name:'Inbox',exact:true}).click();await chooseTopic('Alpha Remote <topic>');
  }catch(error){if(!failed)throw error;console.error('Clear history reset cleanup also failed; preserving original failure:',error);}
 }
}
