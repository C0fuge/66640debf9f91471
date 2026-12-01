import assert from "node:assert/strict";
import {join} from "node:path";

// Extend the existing real App/composer folder scenario with the exact five App
// methods. These checks do not claim native runtime readiness.
export async function checkManualFolders({page,screenshotDir,snapshot}){
  const pane=()=>page.locator('.chat-pane'),dialog=()=>page.getByRole('dialog',{name:'Manage manual folders',exact:true});
  const button=(name,scope=dialog())=>scope.getByRole('button',{name,exact:true});
  const counts=()=>page.evaluate(()=>({reads:window.actionFixture.manualFolderReads().length,writes:window.actionFixture.manualFolderWrites().length}));
  const open=async({readable=true}={})=>{
    await button('Manage manual folders',pane()).click();await dialog().waitFor();
    if(readable)await page.waitForFunction(()=>[...document.querySelectorAll('.manual-folders-panel button')].some(element=>element.textContent==='Read / Refresh manual folders'&&!element.disabled));
  };
  const read=async()=>{await button('Read / Refresh manual folders').click();await dialog().getByRole('group',{name:'Choose chats to add',exact:true}).waitFor();};
  const clearDrafts=async()=>{
    const checks=dialog().locator('.manual-folder-drafts input[type=checkbox]');
    // Clearing removes the row itself; uncheck() would verify its state through
    // a first() locator now pointing at the next still-checked draft instead.
    for(let remaining=await checks.count();remaining>0;--remaining){
      assert.equal(await checks.first().isChecked(),true);await checks.first().click();
      await page.waitForFunction(count=>document.querySelectorAll('.manual-folder-drafts input[type=checkbox]').length===count,remaining-1);
      assert.equal(await checks.count(),remaining-1,'each ordinary click clears exactly one draft selection');
    }
    assert.equal(await checks.count(),0);
  };
  const confirm=async()=>{await button('Confirm folder action').click();await dialog().getByText('Acknowledged',{exact:false}).first().waitFor();};
  const beforeSetup=await snapshot(),initial=await counts();
  // The preceding read-only folder scenario deliberately removed this cached
  // definition. Start this scenario with matching cached and remote originals,
  // so its no-drop/no-optimistic-update assertions observe an existing tab.
  await page.evaluate(()=>{window.actionFixture.folders(true);window.actionFixture.manualFolders(true);});
  await pane().getByRole('button',{name:'Folder Literal <folder> & one',exact:true}).waitFor();
  // Enabling these fixtures publishes inventory/account events. The selected
  // topic and local history deliberately recheck them; await their real settled
  // UI signals before measuring request counts for folder actions.
  await page.waitForFunction(()=>{
    const composer=document.querySelector('.composer-form textarea'),history=document.querySelector('.thread-scroll');
    return composer&&!composer.disabled&&history?.getAttribute('aria-busy')==='false';
  });
  const original=await snapshot();
  const {history:setupHistory,topic:setupTopic,...stateBeforeSetup}=beforeSetup;
  const {history:readyHistory,topic:readyTopic,...stateAfterSetup}=original;
  assert.deepEqual(stateAfterSetup,stateBeforeSetup,'inventory setup preserves the original selected topic, all drafts/reply/file caption and unresolved outbox state');
  try{
    await open();assert.deepEqual(await counts(),initial,'opening and focusing manual management performs no read or write');
    await read();assert.equal((await counts()).reads,initial.reads+1);assert.equal((await counts()).writes,initial.writes);
    await dialog().getByText('Only a bounded set of saved chat choices is shown. Narrow your search.',{exact:true}).waitFor();
    await dialog().getByLabel('Manual folder',{exact:true}).selectOption({label:'Literal <folder> & one'});
    const roster=()=>dialog().getByRole('group',{name:'Choose explicit members to remove',exact:true});
    assert.equal(await roster().getByRole('checkbox',{name:'Excluded reference · Excluded (read-only)',exact:true}).isDisabled(),true);
    await roster().getByRole('checkbox',{name:'Unavailable chat',exact:true}).check();
    await dialog().getByLabel('Filter displayed members',{exact:true}).fill('Pinned');
    await roster().getByRole('checkbox',{name:'Pinned cached chat · Pinned',exact:true}).check();
    await dialog().getByLabel('Filter displayed members',{exact:true}).fill('nothing');assert.equal(await roster().getByRole('checkbox').count(),0);
    assert.equal(await dialog().locator('.manual-folder-drafts input:checked').count(),2,'local member filter preserves other removal drafts');
    await dialog().getByLabel('Filter displayed members',{exact:true}).fill('');
    await dialog().getByRole('checkbox',{name:'New saved choice',exact:true}).check();
    await button('Review membership changes').click();assert.equal((await counts()).writes,initial.writes,'review does not dispatch');
    assert.equal(await button('Confirm folder action').evaluate(element=>document.activeElement===element),true);
    await page.keyboard.press('Escape');assert.equal(await button('Review membership changes').evaluate(element=>document.activeElement===element),true,'Escape cancels review and returns focus');
    await button('Review membership changes').click();await confirm();
    let writes=await page.evaluate(()=>window.actionFixture.manualFolderWrites());assert.equal(writes.at(-1).method,'setChatFolderChats');assert.equal(writes.at(-1).params.removeMemberIds.length,2);assert.equal(writes.at(-1).params.addChoiceIds.length,1);
    assert.equal((await counts()).reads,initial.reads+1,'acknowledgement never auto-refreshes or reissues a proof');
    assert.equal(await pane().getByRole('button',{name:'Folder Literal <folder> & one',exact:true}).count(),1);
    await read();await dialog().getByText('Previous selections are drafts only. Clear them and explicitly reselect from the fresh view.',{exact:true}).waitFor();
    assert.equal(await button('Review membership changes').isDisabled(),true,'new read cannot reuse issued IDs');await clearDrafts();
    await dialog().getByLabel('Folder title',{exact:true}).fill('Renamed');await button('Review folder rename').click();await confirm();
    assert.equal(await pane().getByRole('button',{name:'Folder Renamed',exact:true}).count(),0,'rename never optimistically upserts the cached tab');
    await read();await dialog().getByLabel('New folder title',{exact:true}).fill('Created');await dialog().getByRole('checkbox',{name:'Other saved choice',exact:true}).check();
    await button('Review folder creation').click();await confirm();assert.equal((await page.evaluate(()=>window.actionFixture.manualFolderWrites())).at(-1).method,'createChatFolder');
    await read();await clearDrafts();
    // Searching is explicit, bounded and invalidates the previous identities.
    const beforeSearch=await counts();await dialog().getByLabel('Search saved chat choices',{exact:true}).fill('Other');assert.deepEqual(await counts(),beforeSearch);
    await read();
    const searchedChoices=dialog().getByRole('group',{name:'Choose chats to add',exact:true});
    assert.equal(await searchedChoices.getByRole('checkbox',{name:'New saved choice',exact:true}).count(),0);
    assert.equal(await searchedChoices.getByRole('checkbox',{name:'Other saved choice',exact:true}).count(),1);
    assert.equal(await roster().getByRole('checkbox',{name:'New saved choice',exact:true}).count(),1,'choice search preserves the complete issued member roster, including the previously added chat');
    assert.equal(await roster().getByRole('checkbox',{name:'Excluded reference · Excluded (read-only)',exact:true}).count(),1);
    await button('Close').click();await pane().getByRole('button',{name:'Refresh folders from messenger',exact:true}).click();await pane().getByRole('button',{name:'Folder Renamed',exact:true}).waitFor();
    await pane().getByRole('button',{name:'Folder Renamed',exact:true}).click();await open();await read();await dialog().getByLabel('Manual folder',{exact:true}).selectOption({label:'Renamed'});
    // Inspect the changed management surface at both mobile locales, with focus
    // and hit testing after ordinary scrolling.
    await page.setViewportSize({width:375,height:667});
    // A selected topic keeps the mobile shell on its thread screen. Navigate
    // back through the real control to reveal the still-mounted chat panel.
    await page.locator('.back-to-chats').click();
    await dialog().waitFor();
    assert.equal(await dialog().evaluate(element=>element.scrollWidth<=element.clientWidth+1),true);
    await button('Review folder deletion').scrollIntoViewIfNeeded();await button('Review folder deletion').focus();
    assert.equal(await button('Review folder deletion').evaluate(element=>{const box=element.getBoundingClientRect(),hit=document.elementFromPoint(box.x+box.width/2,box.y+box.height/2);return document.activeElement===element&&(hit===element||element.contains(hit));}),true);
    if(screenshotDir)await page.screenshot({path:join(screenshotDir,'manual-folders-english-375.png'),fullPage:true});
    await page.evaluate(()=>window.actionFixture.externalPreferences({locale:'ru'}));
    const ru=page.getByRole('dialog',{name:'Управление ручными папками',exact:true});await ru.waitFor();assert.equal(await ru.evaluate(element=>element.scrollWidth<=element.clientWidth+1),true);
    if(screenshotDir)await page.screenshot({path:join(screenshotDir,'manual-folders-russian-375.png'),fullPage:true});
    await page.evaluate(()=>window.actionFixture.externalPreferences({locale:'en'}));await page.setViewportSize({width:1280,height:900});
    const beforeDelete=await snapshot();
    assert.deepEqual(beforeDelete,original,'mobile back navigation and locale checks preserve selection and do not load topic/history');
    await button('Review folder deletion').click();await confirm();assert.equal(await pane().getByRole('button',{name:'Folder Renamed',exact:true}).count(),1,'delete leaves cached definitions untouched');
    await button('Close').click();await pane().getByRole('button',{name:'Refresh folders from messenger',exact:true}).click();await pane().getByRole('button',{name:'Folder Renamed',exact:true}).waitFor({state:'hidden'});
    // The refreshed cache removes the tab first; AccountChats then applies its
    // effect-driven folder-filter fallback. Await that actual selected state.
    await pane().getByRole('button',{name:'Inbox',exact:true,pressed:true}).waitFor();
    assert.equal(await pane().getByRole('button',{name:'Inbox',exact:true}).getAttribute('aria-pressed'),'true');
    const afterDelete=await snapshot();
    assert.equal(afterDelete.history,beforeDelete.history,'confirmed folder deletion and definition refresh dispatch no history load');
    assert.equal(afterDelete.topic,beforeDelete.topic,'confirmed folder deletion and definition refresh dispatch no selected-topic load');
    assert.deepEqual(afterDelete,original,'deletion changes only folder filter, preserving the selected topic, all drafts/reply/file caption and unresolved sends');
    // Actual create remains pending through closing and A→B→A. Its old receipt
    // becomes unknown and a fresh view cannot authorize a repeated creation.
    await open();await read();await dialog().getByLabel('New folder title',{exact:true}).fill('Uncertain');await dialog().getByRole('checkbox',{name:'New saved choice',exact:true}).check();
    await page.evaluate(()=>window.actionFixture.nextManualFolderWrite('hold'));await button('Review folder creation').click();const beforePending=await counts();await button('Confirm folder action').click();
    await dialog().getByText('Pending',{exact:false}).first().waitFor();await button('Close').click();
    await page.getByRole('button',{name:'Beta, Fixture, connected',exact:true}).click();await page.getByRole('button',{name:'Alpha, Fixture, connected',exact:true}).click();
    // A held request survives the remount, so opening must not await read permission.
    await open({readable:false});await dialog().getByText('Pending',{exact:false}).first().waitFor();
    assert.equal(await button('Read / Refresh manual folders').isDisabled(),true);assert.equal((await counts()).writes,beforePending.writes+1);
    await page.evaluate(()=>window.actionFixture.releaseManualFolderWrite());await dialog().getByText('Outcome unknown',{exact:false}).first().waitFor();await read();
    await dialog().getByLabel('New folder title',{exact:true}).fill('Uncertain');await dialog().getByRole('checkbox',{name:'New saved choice',exact:true}).check();assert.equal(await button('Review folder creation').isDisabled(),true);assert.equal((await counts()).writes,beforePending.writes+1);
    assert.equal((await dialog().textContent()).includes('private-issued-'),false,'opaque IDs and contexts never appear as text');
    await button('Close').click();
    const cachedTabs=await pane().locator('.chat-folders button').allTextContents();
    await page.evaluate(()=>window.actionFixture.manualFolderVersion(2));
    // Inventory delivery and React rendering complete after the fixture event.
    await pane().getByRole('button',{name:'Manage manual folders',exact:true}).waitFor({state:'hidden'});
    assert.equal(await pane().getByRole('button',{name:'Manage manual folders',exact:true}).count(),0,'old negotiated API hides mutation entry');
    assert.deepEqual(await pane().locator('.chat-folders button').allTextContents(),cachedTabs,'old negotiated API retains cached folder tabs');
  }finally{
    if(await dialog().count())await button('Close').click();await page.evaluate(()=>{window.actionFixture.releaseManualFolderWrite();window.actionFixture.manualFolders(false);window.actionFixture.externalPreferences({locale:'en'});});await page.setViewportSize({width:1280,height:900});
  }
}
