import {checkManualFolders} from "./manualFolderChecks.mjs";
import assert from "node:assert/strict";
import { join } from "node:path";

// Real App/virtualized list/composer, synthetic original cache snapshots only.
// Native folder matching, atomic SQL and job lifetime have separate cloud tests.
export async function checkFolders({page,screenshotDir,chooseTopic}){
  const pane=()=>page.locator('.chat-pane'),button=name=>page.getByRole('button',{name,exact:true});
  const folder=title=>pane().getByRole('button',{name:`Folder ${title}`,exact:true});
  const status=()=>pane().locator('.folder-local-status'),query=()=>pane().getByRole('searchbox',{name:'Search chats',exact:true});
  const list=()=>pane().getByRole('list',{name:'Saved chats in this folder',exact:true});
  const refresh=()=>pane().getByRole('button',{name:'Refresh folders from messenger',exact:true});
  const counts=()=>page.evaluate(()=>({cache:window.actionFixture.folderCacheCalls().length,members:window.actionFixture.folderMemberCalls().length,native:window.actionFixture.folderRefreshCalls().length}));
  const composer=page.locator('.composer-form textarea'),caption=()=>page.locator('.composer-file-review textarea');
  const ready=()=>page.waitForFunction(()=>{const input=document.querySelector('.composer-form textarea');return input&&!input.disabled;});
  async function files(){const disclosure=page.locator('.composer-files .composer-disclosure');if(await disclosure.getAttribute('aria-expanded')!=='true')await disclosure.click();await caption().waitFor();}
  async function reachable(control){await control.waitFor();await page.waitForFunction(element=>element?.isConnected&&!element.disabled,await control.elementHandle());await control.scrollIntoViewIfNeeded();await control.focus();assert.equal(await control.evaluate(element=>{
    const box=element.getBoundingClientRect(),hit=document.elementFromPoint(box.x+box.width/2,box.y+box.height/2);
    return !element.disabled&&document.activeElement===element&&(hit===element||element.contains(hit));
  }),true,'folder control takes focus and pointer after normal scrolling');}
  async function select(title){const control=folder(title);await reachable(control);await page.keyboard.press('Enter');}
  async function known(count){await status().getByText(`Known saved chats: ${count}`,{exact:true}).waitFor();}
  const snapshot=()=>page.evaluate(()=>({heading:document.querySelector('.thread-heading h2').textContent,draft:document.querySelector('.composer-form textarea').value,
    caption:document.querySelector('.composer-file-review textarea').value,reply:document.querySelector('.composer-reply')?.textContent??null,
    outbox:document.querySelectorAll('.composer-outbox-list > li').length,warning:document.querySelector('.composer-warning')?.textContent??null,
    sends:window.actionFixture.sends().length,writes:window.actionFixture.calls().length,history:window.actionFixture.topicHistoryCalls().length,
    topic:window.actionFixture.getTopicCalls().length,media:window.actionFixture.mediaCalls().length,viewer:window.actionFixture.viewerCalls().length}));
  const preferences=await page.evaluate(()=>structuredClone(window.actionFixture.preferences().preferences)),scope={accountId:'Alpha',chatId:'chat',topicId:'forum-remote'};
  await page.evaluate(()=>window.actionFixture.folders(true));await folder('Literal <folder> & one').waitFor();
  await chooseTopic('Alpha Remote <topic>');await ready();await files();
  const originalDraft=await composer.inputValue(),originalCaption=await caption().inputValue();
  await page.evaluate(scope=>window.actionFixture.crowdedComposer(scope,true),scope);await page.waitForFunction(()=>document.querySelectorAll('.composer-outbox-list > li').length===12);
  const original=await snapshot(),initial=await counts();
  assert.notEqual(original.draft,originalDraft,'the crowded fixture deliberately replaces the draft until its finally cleanup');
  try{
    assert.equal(initial.native,0,'mount and local inventory reads never refresh native definitions');
    const order=await pane().locator('.chat-folders > button').allTextContents();assert.deepEqual(order.slice(0,3),['Literal <folder> & one','Inbox','Partial <folder>']);assert.equal(order.at(-1),'Archive');
    assert.equal(await folder('Future <folder>').isDisabled(),true);assert.equal(await pane().locator('.chat-folders script').count(),0);
    await select('Literal <folder> & one');await known(2);await list().getByRole('button').filter({hasText:'Archived cached chat'}).waitFor();
    assert.equal(await list().locator('.chat-row').count(),2);assert.deepEqual(await list().locator('.row-title-line strong').allTextContents(),['Pinned cached chat','Archived cached chat']);
    assert.equal(await list().getByLabel('Pinned in this folder',{exact:true}).count(),1);assert.equal(await list().getByLabel('Pinned',{exact:true}).count(),1,'folder pins do not overwrite global pins');
    await status().getByText('Membership unknown for 0 cached chats.',{exact:true}).waitFor();await status().getByText('Referenced chats not saved here: 1',{exact:true}).waitFor();
    assert.equal(await list().getByText('Excluded cached chat',{exact:true}).count(),0);assert.equal(await pane().getByText('Alpha chat',{exact:true}).count(),0);
    assert.deepEqual(await snapshot(),original,'a selected topic outside the folder stays selected with all drafts/jobs');
    await query().fill('Archived');await known(2);await page.waitForFunction(()=>document.querySelectorAll('.chat-list .chat-row').length===1);
    assert.equal((await page.evaluate(()=>window.actionFixture.folderMemberCalls())).at(-1).params.query,'Archived');
    await select('Generic <folder>');await known(2);assert.equal(await query().inputValue(),'Archived');await query().fill('');await known(2);await list().getByText('Local-source cached chat',{exact:true}).waitFor();
    await select('Partial <folder>');await known(1);await status().getByText('Membership unknown for 4 cached chats.',{exact:true}).waitFor();
    await select('Empty <folder>');await known(0);await pane().getByText('No known saved chats in this folder.',{exact:true}).waitFor();
    await select('Generic dynamic <folder>');await status().getByText('Matching this folder is not supported with the saved data.',{exact:true}).waitFor();assert.equal(await pane().getByText('No known saved chats in this folder.',{exact:true}).count(),0);
    await select('Literal <folder> & one');await known(2);await page.evaluate(()=>window.actionFixture.nextFolderMembers('foreign'));await query().fill('cached');
    await status().getByText('The core could not complete the request.',{exact:true}).waitFor();assert.equal(await list().locator('.chat-row').count(),0,'malformed scope does not become an empty success');
    await query().fill('');await known(2);assert.equal((await counts()).native,initial.native);
    // Latest query is coalesced behind the actual old read, never adopted from it.
    await page.evaluate(()=>window.actionFixture.nextFolderMembers('hold'));let before=await counts();await query().fill('Pinned');
    await page.waitForFunction(count=>window.actionFixture.folderMemberCalls().length===count+1,before.members);await query().fill('Archived');assert.equal((await counts()).members,before.members+1);
    await page.evaluate(()=>window.actionFixture.releaseFolderMembers());await known(2);await list().getByText('Archived cached chat',{exact:true}).waitFor();assert.equal(await list().getByText('Pinned cached chat',{exact:true}).count(),0);
    await query().fill('');await known(2);before=await counts();await refresh().click();
    await pane().getByText('Refreshed folder definitions',{exact:true}).waitFor();await known(2);assert.equal((await counts()).native,before.native+1);assert.equal((await counts()).cache,before.cache,'own committed folders event does not overwrite guarded refresh with older cache');
    assert.equal((await pane().textContent()).includes('folder-observation-'),false);assert.deepEqual(await snapshot(),original);
    if(screenshotDir)await page.screenshot({path:join(screenshotDir,'cached-folders-partial-desktop.png'),fullPage:true});
    // Query/prefix counts stay distinct, including an honestly truncated result.
    await page.evaluate(()=>window.actionFixture.nextFolderMembers('many'));await query().fill('Bounded');await known(201);await status().getByText('Only a bounded set of matching saved chats is shown. Narrow your search.',{exact:true}).waitFor();
    assert.equal(await list().locator('li').first().getAttribute('aria-setsize'),'200');await query().fill('');await known(2);
    await page.evaluate(()=>window.actionFixture.nextFolderRefresh('error'));await refresh().click();await status().getByText('The connection is unavailable.',{exact:true}).waitFor();assert.equal(await folder('Literal <folder> & one').isDisabled(),false);
    // Deleting definitions changes only the filter, never the selected thread.
    await query().fill('Archived');await known(2);await page.evaluate(()=>window.actionFixture.nextFolderRefresh('remove'));await refresh().click();await folder('Literal <folder> & one').waitFor({state:'hidden'});
    await page.waitForFunction(()=>[...document.querySelectorAll('.chat-folders button')].some(element=>element.textContent==='Inbox'&&element.getAttribute('aria-pressed')==='true'));
    assert.equal(await query().inputValue(),'Archived');assert.deepEqual(await snapshot(),original);await query().fill('');
    await page.evaluate(()=>window.actionFixture.nextFolderRefresh('noDefault'));await refresh().click();await pane().getByText('Refreshed folder definitions',{exact:true}).waitFor();assert.equal(await pane().getByRole('button',{name:'Inbox',exact:true}).count(),1);
    // Stopped accounts retain cached definitions but cannot start native refresh.
    const offline=await counts();await page.evaluate(()=>window.actionFixture.accountPhase('Alpha','stopped'));await refresh().waitFor({state:'hidden'});await select('Partial <folder>');await known(1);assert.equal((await counts()).native,offline.native);
    await page.evaluate(()=>window.actionFixture.accountPhase('Alpha','running'));await ready();await refresh().waitFor();await select('Generic <folder>');await known(2);
    const localeSnapshot=await snapshot(),locale=await counts();await page.evaluate(()=>window.actionFixture.externalPreferences({locale:'ru'}));await page.setViewportSize({width:375,height:667});await page.locator('.back-to-chats').click();
    const ru=pane().getByRole('button',{name:'Папка «Generic <folder>»',exact:true});await reachable(ru);await page.keyboard.press('Enter');await status().getByText('Известные сохранённые чаты: 2',{exact:true}).waitFor();
    const ruSearch=pane().getByRole('searchbox',{name:'Поиск чатов',exact:true});await ruSearch.fill('Local-source');await status().getByText('Известные сохранённые чаты: 2',{exact:true}).waitFor();await pane().getByText('Local-source cached chat',{exact:true}).waitFor();
    assert.equal(await pane().evaluate(element=>element.scrollWidth<=element.clientWidth+1),true);await reachable(pane().getByRole('button',{name:'Обновить папки из мессенджера',exact:true}));assert.equal((await counts()).native,locale.native);
    if(screenshotDir)await page.screenshot({path:join(screenshotDir,'cached-folders-russian-375.png'),fullPage:true});
    await ruSearch.fill('');await page.evaluate(()=>window.actionFixture.externalPreferences({locale:'en'}));await page.setViewportSize({width:1280,height:900});await ready();assert.deepEqual(await snapshot(),localeSnapshot);
    await page.evaluate(()=>window.actionFixture.folderObjectCapabilities());await page.waitForFunction(()=>[...document.querySelectorAll('.folder-cache-controls button')].some(element=>element.textContent==='Refresh folders from messenger'&&!element.disabled));
    const objectCalls=await counts();await refresh().click();await pane().getByText('Refreshed folder definitions',{exact:true}).waitFor();assert.equal((await counts()).native,objectCalls.native+1,'parameter-object capabilities allow an explicit refresh');
    // Actual native admission survives A→B→A. Its old receipt never becomes a
    // refreshed new panel; only a subsequent ordinary local read can adopt.
    await page.evaluate(()=>window.actionFixture.nextFolderRefresh('hold'));before=await counts();await refresh().click();await page.waitForFunction(count=>window.actionFixture.folderRefreshCalls().length===count+1,before.native);
    await button('Beta, Fixture, connected').click();await button('Alpha, Fixture, connected').click();await refresh().waitFor();assert.equal(await refresh().isDisabled(),true);assert.equal((await counts()).native,before.native+1);
    await page.evaluate(()=>window.actionFixture.releaseFolderRefresh());await pane().getByText('Cached folder definitions',{exact:true}).waitFor();await page.waitForFunction(()=>[...document.querySelectorAll('.folder-cache-controls button')].some(element=>element.textContent==='Refresh folders from messenger'&&!element.disabled));assert.equal((await counts()).native,before.native+1);
    await select('Generic <folder>');await known(2);await page.evaluate(()=>window.actionFixture.nextFolderMembers('hold'));before=await counts();await query().fill('Local-source');
    await page.waitForFunction(count=>window.actionFixture.folderMemberCalls().length===count+1,before.members);await button('Beta, Fixture, connected').click();await button('Alpha, Fixture, connected').click();
    await select('Generic <folder>');assert.equal((await counts()).members,before.members+1,'a replacement account view cannot duplicate the actual held local member read');
    assert.equal(await list().locator('.chat-row').count(),0);await page.evaluate(()=>window.actionFixture.releaseFolderMembers());await known(2);await list().getByText('Local-source cached chat',{exact:true}).waitFor();
    // Both local and remote folder reads wait for the actual new watcher. A
    // rejected watcher is an explicit unavailable view, never an empty success.
    await button('Beta, Fixture, connected').click();await reachable(folder('Generic <folder>'));before=await counts();await page.evaluate(()=>window.actionFixture.subscriptionMode('hold'));await button('Alpha, Fixture, connected').click();
    assert.equal((await counts()).cache,before.cache);assert.equal(await refresh().isDisabled(),true);await page.evaluate(()=>{window.actionFixture.subscriptionMode('normal');window.actionFixture.releaseSubscriptions();});
    await page.waitForFunction(count=>window.actionFixture.folderCacheCalls().length>count,before.cache);await folder('Generic <folder>').waitFor();
    await button('Beta, Fixture, connected').click();await reachable(folder('Generic <folder>'));before=await counts();await page.evaluate(()=>window.actionFixture.subscriptionMode('error'));await button('Alpha, Fixture, connected').click();
    await status().getByText('Could not watch folder changes. Reopen this account view.',{exact:true}).waitFor();assert.equal((await counts()).cache,before.cache);assert.equal(await refresh().isDisabled(),true);
    await page.evaluate(()=>window.actionFixture.subscriptionMode('normal'));await button('Beta, Fixture, connected').click();await button('Alpha, Fixture, connected').click();
    await pane().getByRole('button').filter({hasText:'Alpha chat'}).click();await chooseTopic('Alpha Remote <topic>');await ready();await files();
    // The crowded fixture is STILL active here. Navigation must preserve that
    // actual long draft/reply/outbox, not restore the pre-fixture short draft.
    const returned=await snapshot();for(const key of ['heading','draft','caption','reply','outbox','warning','sends','writes','media','viewer'])
      assert.deepEqual(returned[key],original[key],`A→B→A preserves the active crowded composer ${key}`);
    await checkManualFolders({page,screenshotDir,snapshot});
    // The manual scenario deliberately switches accounts to exercise an actual
    // pending write. App account navigation clears selection, so restore this
    // outer scenario's parent/topic through the real UI before ending its
    // crowded-composer fixture and checking the original shorter drafts.
    await pane().getByRole('button').filter({hasText:'Alpha chat'}).click();await chooseTopic('Alpha Remote <topic>');await ready();await files();
    const restored=await snapshot();for(const key of ['heading','draft','caption','reply','outbox','warning','sends','writes','media','viewer'])
      assert.deepEqual(restored[key],original[key],`manual-management account navigation preserves the original crowded composer ${key}`);
  }finally{
    await page.evaluate(({scope,preferences})=>{window.actionFixture.releaseFolderMembers();window.actionFixture.releaseFolderRefresh();window.actionFixture.subscriptionMode('normal');window.actionFixture.releaseSubscriptions();window.actionFixture.crowdedComposer(scope,false);window.actionFixture.accountPhase('Alpha','running');window.actionFixture.folders(false);window.actionFixture.externalPreferences(preferences);},{scope,preferences});
    await page.setViewportSize({width:1280,height:900});
  }
  await ready();assert.equal(await composer.inputValue(),originalDraft);assert.equal(await caption().inputValue(),originalCaption);
}
