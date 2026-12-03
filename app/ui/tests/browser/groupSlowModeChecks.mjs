import assert from "node:assert/strict";
import {join} from "node:path";

export async function checkGroupSlowMode({page,screenshotDir,chooseTopic}){
  const pane=()=>page.locator('.chat-pane'),panel=()=>page.getByRole('dialog',{name:'Group slow mode',exact:true});
  const flags=()=>page.getByRole('dialog',{name:'Chat preferences for Alpha chat',exact:true});
  const button=(name,scope=panel())=>scope.getByRole('button',{name,exact:true}),selector=()=>panel().getByRole('combobox',{name:'Slow mode interval',exact:true});
  const review=()=>panel().getByRole('group',{name:'Confirm slow mode change',exact:true});
  const counts=()=>page.evaluate(()=>({reads:window.actionFixture.groupSlowModeReads().length,writes:window.actionFixture.groupSlowModeWrites().length}));
  const settled=()=>page.waitForFunction(()=>{const input=document.querySelector('.composer-form textarea'),history=document.querySelector('.thread-scroll');return input&&!input.disabled&&history?.getAttribute('aria-busy')==='false';});
  const idle=()=>page.waitForFunction(()=>document.querySelector('.group-slow-mode-panel')?.getAttribute('aria-busy')==='false');
  async function files(){const disclosure=page.locator('.composer-files .composer-disclosure');if(await disclosure.count()&&await disclosure.getAttribute('aria-expanded')!=='true')await disclosure.click();await page.getByRole('textbox',{name:'File caption',exact:true}).waitFor();}
  async function open({readable=true}={}){
    if(!await flags().count())await pane().getByRole('button',{name:'Chat preferences for Alpha chat',exact:true}).click();
    await button('Group slow mode',flags()).click();await panel().waitFor();
    if(readable)await page.waitForFunction(()=>[...document.querySelectorAll('.group-slow-mode-panel button')].some(element=>element.textContent==='Read / Refresh slow mode'&&!element.disabled));
  }
  async function close(){await button('Close').click();await panel().waitFor({state:'hidden'});}
  async function closeFlags(){if(await flags().count()){await button('Close',flags()).click();await flags().waitFor({state:'hidden'});}}
  async function read(){const before=await counts();await page.evaluate(()=>window.actionFixture.holdGroupSlowModeRead());await button('Read / Refresh slow mode').click();
    await page.waitForFunction(()=>document.querySelector('.group-slow-mode-panel')?.getAttribute('aria-busy')==='true');assert.equal(await button('Read / Refresh slow mode').isDisabled(),true);
    await page.evaluate(()=>window.actionFixture.releaseGroupSlowModeRead());await idle();assert.deepEqual(await counts(),{reads:before.reads+1,writes:before.writes});}
  async function confirm(exact){const before=await counts();await page.evaluate(()=>window.actionFixture.nextGroupSlowModeWrite('hold'));await button('Confirm slow mode change',review()).click();
    const receipt=panel().locator('.group-metadata-receipts > div').last();await receipt.getByText('Group slow mode · Pending',{exact:true}).waitFor();assert.equal(await receipt.locator('pre').textContent(),exact);
    assert.equal(await selector().isDisabled(),true);assert.equal(await button('Read / Refresh slow mode').isDisabled(),true);
    await page.evaluate(()=>window.actionFixture.releaseGroupSlowModeWrite());await receipt.getByText('Group slow mode · Acknowledged',{exact:true}).waitFor();await idle();assert.deepEqual(await counts(),{reads:before.reads,writes:before.writes+1});}
  async function geometry(scope){const failures=await scope.evaluate(element=>{const panelBox=element.getBoundingClientRect(),failures=[];
    for(const button of element.querySelectorAll('button')){const box=button.getBoundingClientRect(),style=getComputedStyle(button);if(!box.width||!box.height)continue;
      const left=box.left+parseFloat(style.borderLeftWidth)+parseFloat(style.paddingLeft),right=box.right-parseFloat(style.borderRightWidth)-parseFloat(style.paddingRight),walker=document.createTreeWalker(button,NodeFilter.SHOW_TEXT);
      while(walker.nextNode()){const node=walker.currentNode;if(!node.textContent.trim())continue;const range=document.createRange();range.selectNodeContents(node);
        for(const line of range.getClientRects())if(line.width&&(line.left<left-1||line.right>right+1||line.left<panelBox.left-1||line.right>panelBox.right+1||line.top<box.top-1||line.bottom>box.bottom+1))failures.push(button.textContent);}}
    const select=element.querySelector('select'),box=select.getBoundingClientRect();if(box.left<panelBox.left-1||box.right>panelBox.right+1)failures.push('interval selector escapes');return failures;});assert.deepEqual(failures,[]);}
  const snapshot=()=>page.evaluate(()=>({heading:document.querySelector('.thread-heading h2')?.textContent,draft:document.querySelector('.composer-form textarea')?.value,
    caption:document.querySelector('.composer-file-review textarea')?.value,reply:document.querySelector('.composer-reply')?.textContent??null,
    outbox:Array.from(document.querySelectorAll('.composer-outbox-list .composer-item-label small[title]')).map(element=>element.getAttribute('title')),
    warning:document.querySelector('.composer-warning')?.textContent??null,sends:window.actionFixture.sends().length,writes:window.actionFixture.calls().length,
    history:window.actionFixture.topicHistoryCalls().length,topic:window.actionFixture.getTopicCalls().length,media:window.actionFixture.mediaCalls().length,viewer:window.actionFixture.viewerCalls().length}));
  const preferences=await page.evaluate(()=>structuredClone(window.actionFixture.preferences().preferences)),scope={accountId:'Alpha',chatId:'chat',topicId:'forum-remote'};
  // Photo-upload cleanup reselects this topic, remounting Files collapsed.
  // Open the existing file draft before reading it, as after our own navigation.
  await settled();await files();
  const originalDraft=await page.locator('.composer-form textarea').inputValue(),originalCaption=await page.locator('.composer-file-review textarea').inputValue();
  await page.evaluate(scope=>{window.actionFixture.groupSlowMode(true);window.actionFixture.crowdedComposer(scope,true);},scope);await settled();await files();
  await page.waitForFunction(()=>document.querySelectorAll('.composer-outbox-list > li').length===12);const original=await snapshot(),initial=await counts();
  try{
    await open();await selector().hover();assert.deepEqual(await counts(),initial,'opening and hover never read or write');assert.equal(await panel().getByLabel('Observed slow mode',{exact:true}).textContent(),'Unknown');
    await read();assert.equal(await panel().getByLabel('Observed slow mode',{exact:true}).textContent(),'Off · 0 seconds');assert.equal(await button('Review slow mode change').isDisabled(),true);
    assert.deepEqual(await selector().locator('option').allTextContents(),['Choose an advertised interval','Off','5s','10s','30s','1m','5m','15m','1h']);
    await selector().selectOption('5');await button('Review slow mode change').click();assert.equal(await review().getByLabel('Reviewed slow mode target',{exact:true}).textContent(),'Fresh <slow group> & title');assert.equal(await review().getByLabel('Exact proposed interval',{exact:true}).textContent(),'5s · 5 seconds');
    assert.equal(await button('Confirm slow mode change',review()).evaluate(element=>document.activeElement===element),true);await page.keyboard.press('Escape');assert.equal(await button('Review slow mode change').evaluate(element=>document.activeElement===element),true);
    await button('Review slow mode change').click();await confirm('5s · 5 seconds');assert.equal(await panel().getByLabel('Observed slow mode',{exact:true}).textContent(),'Off · 0 seconds','no requested-value optimism');
    const first=await page.evaluate(()=>window.actionFixture.groupSlowModeWrites().at(-1));assert.deepEqual(first.params.thread,{accountId:'Alpha',chatId:'chat',topicId:null});assert.equal(first.params.seconds,5);
    await read();assert.equal(await panel().getByLabel('Observed slow mode',{exact:true}).textContent(),'5s · 5 seconds');
    await page.evaluate(()=>window.actionFixture.groupSlowModeState('readOnly'));await read();assert.equal(await selector().isDisabled(),true);
    await page.evaluate(()=>window.actionFixture.groupSlowModeState('missing'));await read();assert.equal(await panel().getByLabel('Observed slow mode',{exact:true}).textContent(),'Unknown');assert.equal(await selector().isDisabled(),true);
    await page.evaluate(()=>window.actionFixture.groupSlowModeState('unlisted'));await read();assert.equal(await panel().getByLabel('Observed slow mode',{exact:true}).textContent(),'7 seconds');assert.equal(await selector().locator('option[value="7"]').count(),0);
    await selector().selectOption('0');await button('Review slow mode change').click();assert.equal(await review().getByLabel('Exact proposed interval',{exact:true}).textContent(),'Off · 0 seconds');
    await page.setViewportSize({width:375,height:667});if(await page.locator('.hub').getAttribute('data-thread-open')==='true')await page.locator('.back-to-chats').click();await panel().waitFor();await button('Confirm slow mode change',review()).scrollIntoViewIfNeeded();
    assert.equal(await panel().evaluate(element=>element.scrollWidth<=element.clientWidth+1),true);await button('Confirm slow mode change',review()).focus();assert.equal(await button('Confirm slow mode change',review()).evaluate(element=>{const box=element.getBoundingClientRect(),hit=document.elementFromPoint(box.x+box.width/2,box.y+box.height/2);return document.activeElement===element&&(hit===element||element.contains(hit));}),true);
    await geometry(panel());await button('Close').focus();await page.keyboard.press('Shift+Tab');assert.equal(await button('Cancel',review()).evaluate(element=>document.activeElement===element),true);await page.keyboard.press('Tab');assert.equal(await button('Close').evaluate(element=>document.activeElement===element),true);
    if(screenshotDir)await page.screenshot({path:join(screenshotDir,'group-slow-mode-english-375.png'),fullPage:true});
    await page.evaluate(()=>window.actionFixture.externalPreferences({locale:'ru'}));const ru=page.getByRole('dialog',{name:'Медленный режим группы',exact:true});await ru.waitFor();assert.equal(await ru.evaluate(element=>element.scrollWidth<=element.clientWidth+1),true);await geometry(ru);
    assert.equal(await ru.getByRole('group',{name:'Подтвердить изменение медленного режима',exact:true}).getByLabel('Точный предлагаемый интервал',{exact:true}).textContent(),'Выключено · 0 секунд');
    if(screenshotDir)await page.screenshot({path:join(screenshotDir,'group-slow-mode-russian-375.png'),fullPage:true});
    await page.evaluate(()=>window.actionFixture.externalPreferences({locale:'en'}));await page.setViewportSize({width:1280,height:900});await confirm('Off · 0 seconds');assert.deepEqual(await snapshot(),original,'slow mode preserves topic/composer/cache state without history or topic loads');
    await page.evaluate(()=>window.actionFixture.groupSlowModeState('normal'));await read();await selector().selectOption('10');await button('Review slow mode change').click();await page.evaluate(()=>window.actionFixture.nextGroupSlowModeWrite('hold'));const beforePending=await counts();await button('Confirm slow mode change',review()).click();await panel().getByText('Group slow mode · Pending',{exact:true}).waitFor();
    await close();await closeFlags();await page.getByRole('button',{name:'Beta, Fixture, connected',exact:true}).click();await page.getByRole('button',{name:'Alpha, Fixture, connected',exact:true}).click();await pane().locator('.chat-row').filter({hasText:'Alpha chat'}).click();await chooseTopic('Alpha Remote <topic>');
    await open({readable:false});await panel().getByText('Group slow mode · Pending',{exact:true}).waitFor();assert.equal(await button('Read / Refresh slow mode').isDisabled(),true);assert.equal((await counts()).writes,beforePending.writes+1);
    await page.evaluate(()=>window.actionFixture.releaseGroupSlowModeWrite());await panel().getByText('Group slow mode · Outcome unknown',{exact:true}).waitFor();await idle();await read();await panel().getByText('Group slow mode · Outcome unknown',{exact:true}).waitFor();assert.equal(await selector().inputValue(),'10');
    await selector().selectOption('30');await button('Review slow mode change').click();const checkbox=review().getByRole('checkbox',{name:'I reviewed the earlier unknown outcome and want a separate new action.',exact:true});assert.equal(await button('Confirm slow mode change',review()).isDisabled(),true);assert.equal(await checkbox.evaluate(element=>document.activeElement===element),true);
    await checkbox.check();await confirm('30s · 30 seconds');await panel().getByText('Group slow mode · Outcome unknown',{exact:true}).waitFor();assert.equal((await panel().textContent()).includes('private-slow-proof-'),false);
    await close();await closeFlags();
    // Account navigation clears the selected topic. Restore it through real UI
    // before comparing preserved drafts and dismantling the crowded fixture.
    await pane().locator('.chat-row').filter({hasText:'Alpha chat'}).click();await chooseTopic('Alpha Remote <topic>');await settled();await files();await page.waitForFunction(()=>document.querySelectorAll('.composer-outbox-list > li').length===12);
    const returned=await snapshot();for(const key of ['heading','draft','caption','reply','outbox','warning','sends','writes','media','viewer'])assert.deepEqual(returned[key],original[key],`slow mode A-B-A preserves ${key}`);
  }finally{
    if(await panel().count())await close();await closeFlags();await page.evaluate(({scope,preferences})=>{window.actionFixture.releaseGroupSlowModeRead();window.actionFixture.releaseGroupSlowModeWrite();window.actionFixture.crowdedComposer(scope,false);window.actionFixture.groupSlowMode(false);window.actionFixture.externalPreferences(preferences);},{scope,preferences});await page.setViewportSize({width:1280,height:900});
    await pane().locator('.chat-row').filter({hasText:'Alpha chat'}).click();await chooseTopic('Alpha Remote <topic>');
  }
  // Selecting the whole chat and then its topic remounts the composer with Files collapsed.
  await settled();await files();assert.equal(await page.locator('.composer-form textarea').inputValue(),originalDraft);assert.equal(await page.locator('.composer-file-review textarea').inputValue(),originalCaption);
}
