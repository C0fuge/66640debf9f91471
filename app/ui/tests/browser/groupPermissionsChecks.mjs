import assert from "node:assert/strict";
import {join} from "node:path";

export async function checkGroupPermissions({page,screenshotDir,chooseTopic}){
  const pane=()=>page.locator('.chat-pane'),panel=()=>page.getByRole('dialog',{name:'Group permissions',exact:true});
  const flags=()=>page.getByRole('dialog',{name:'Chat preferences for Alpha chat',exact:true});
  const button=(name,scope=panel())=>scope.getByRole('button',{name,exact:true}),toggle=name=>panel().getByRole('switch',{name,exact:true});
  const invite='Ordinary members may invite users',pin='Ordinary members may pin messages',info='Ordinary members may change group info';
  const observed=name=>panel().getByLabel(`Observed default: ${name}`,{exact:true}),review=()=>panel().getByRole('group',{name:'Confirm permission changes',exact:true});
  const counts=()=>page.evaluate(()=>({reads:window.actionFixture.groupPermissionsReads().length,writes:window.actionFixture.groupPermissionsWrites().length}));
  const settled=()=>page.waitForFunction(()=>{const input=document.querySelector('.composer-form textarea'),history=document.querySelector('.thread-scroll');return input&&!input.disabled&&history?.getAttribute('aria-busy')==='false';});
  const idle=()=>page.waitForFunction(()=>document.querySelector('.group-permissions-panel')?.getAttribute('aria-busy')==='false');
  async function files(){const disclosure=page.locator('.composer-files .composer-disclosure');if(await disclosure.count()&&await disclosure.getAttribute('aria-expanded')!=='true')await disclosure.click();await page.getByRole('textbox',{name:'File caption',exact:true}).waitFor();}
  async function open({readable=true}={}){
    if(!await flags().count())await pane().getByRole('button',{name:'Chat preferences for Alpha chat',exact:true}).click();
    await button('Group permissions',flags()).click();await panel().waitFor();
    if(readable)await page.waitForFunction(()=>[...document.querySelectorAll('.group-permissions-panel button')].some(element=>element.textContent==='Read / Refresh permissions'&&!element.disabled));
  }
  async function close(){await button('Close').click();await panel().waitFor({state:'hidden'});}
  async function closeFlags(){if(await flags().count()){await button('Close',flags()).click();await flags().waitFor({state:'hidden'});}}
  async function read(){const before=await counts();await page.evaluate(()=>window.actionFixture.holdGroupPermissionsRead());await button('Read / Refresh permissions').click();
    await page.waitForFunction(()=>document.querySelector('.group-permissions-panel')?.getAttribute('aria-busy')==='true');assert.equal(await button('Read / Refresh permissions').isDisabled(),true);
    await page.evaluate(()=>window.actionFixture.releaseGroupPermissionsRead());await idle();assert.deepEqual(await counts(),{reads:before.reads+1,writes:before.writes});}
  async function confirm(exact){const before=await counts();await page.evaluate(()=>window.actionFixture.nextGroupPermissionsWrite('hold'));await button('Confirm permission changes',review()).click();
    const receipt=panel().locator('.group-metadata-receipts > div').last();await receipt.getByText('Group permissions · Pending',{exact:true}).waitFor();assert.equal(await receipt.locator('pre').textContent(),exact);
    for(const name of [invite,pin,info])assert.equal(await toggle(name).isDisabled(),true);assert.equal(await button('Read / Refresh permissions').isDisabled(),true);
    await page.evaluate(()=>window.actionFixture.releaseGroupPermissionsWrite());await receipt.getByText('Group permissions · Acknowledged',{exact:true}).waitFor();await idle();assert.deepEqual(await counts(),{reads:before.reads,writes:before.writes+1});}
  async function geometry(scope){const failures=await scope.evaluate(element=>{const panelBox=element.getBoundingClientRect(),failures=[];
    for(const control of element.querySelectorAll('button,.group-permission-row label,.group-permission-row p,.group-permission-row output,fieldset > p,.group-new-intent,.group-metadata-review pre,.group-metadata-review p')){
      const box=control.getBoundingClientRect(),style=getComputedStyle(control);if(!box.width||!box.height)continue;
      if(box.left<panelBox.left-1||box.right>panelBox.right+1)failures.push('control escapes panel');
      const left=box.left+parseFloat(style.borderLeftWidth)+parseFloat(style.paddingLeft),right=box.right-parseFloat(style.borderRightWidth)-parseFloat(style.paddingRight),walker=document.createTreeWalker(control,NodeFilter.SHOW_TEXT);
      while(walker.nextNode()){const node=walker.currentNode;if(!node.textContent.trim())continue;const range=document.createRange();range.selectNodeContents(node);
        for(const line of range.getClientRects())if(line.width&&(line.left<left-1||line.right>right+1||line.left<panelBox.left-1||line.right>panelBox.right+1||line.top<box.top-1||line.bottom>box.bottom+1))failures.push(control.textContent);}
    }return failures;});assert.deepEqual(failures,[],'actual label/review text ranges fit their controls and panel');}
  const snapshot=()=>page.evaluate(()=>({heading:document.querySelector('.thread-heading h2')?.textContent,draft:document.querySelector('.composer-form textarea')?.value,
    caption:document.querySelector('.composer-file-review textarea')?.value,reply:document.querySelector('.composer-reply')?.textContent??null,
    outbox:Array.from(document.querySelectorAll('.composer-outbox-list .composer-item-label small[title]')).map(element=>element.getAttribute('title')),
    warning:document.querySelector('.composer-warning')?.textContent??null,sends:window.actionFixture.sends().length,writes:window.actionFixture.calls().length,
    history:window.actionFixture.topicHistoryCalls().length,topic:window.actionFixture.getTopicCalls().length,media:window.actionFixture.mediaCalls().length,viewer:window.actionFixture.viewerCalls().length}));
  const preferences=await page.evaluate(()=>structuredClone(window.actionFixture.preferences().preferences)),scope={accountId:'Alpha',chatId:'chat',topicId:'forum-remote'};
  const originalDraft=await page.locator('.composer-form textarea').inputValue(),originalCaption=await page.locator('.composer-file-review textarea').inputValue();
  await page.evaluate(scope=>{window.actionFixture.groupPermissions(true);window.actionFixture.crowdedComposer(scope,true);},scope);await settled();await files();
  await page.waitForFunction(()=>document.querySelectorAll('.composer-outbox-list > li').length===12);const original=await snapshot(),initial=await counts();
  try{
    await open();await toggle(pin).hover();assert.deepEqual(await counts(),initial,'opening and hover never read or write');assert.equal(await panel().getByLabel('Observed permissions target',{exact:true}).textContent(),'Unknown');
    assert.equal(await panel().getByRole('switch').count(),3);for(const name of [invite,pin,info]){assert.equal(await toggle(name).isDisabled(),true);assert.equal(await observed(name).textContent(),'Fresh observed value: Unknown');}
    await read();assert.equal(await observed(pin).textContent(),'Fresh observed value: Default restricted');assert.equal(await toggle(pin).isChecked(),false);assert.equal(await toggle(invite).isChecked(),true);assert.equal(await button('Review permission changes').isDisabled(),true);
    await toggle(pin).check();await button('Review permission changes').click();assert.equal(await review().getByLabel('Reviewed permissions target',{exact:true}).textContent(),'Fresh <permissions group> & title');
    const exact=`${pin}: Default allowed`;assert.equal(await review().getByLabel('Exact proposed permission changes',{exact:true}).textContent(),exact);assert.equal(await button('Confirm permission changes',review()).evaluate(element=>document.activeElement===element),true);
    await page.keyboard.press('Escape');assert.equal(await button('Review permission changes').evaluate(element=>document.activeElement===element),true);await button('Review permission changes').click();
    await geometry(panel());await button('Confirm permission changes',review()).scrollIntoViewIfNeeded();if(screenshotDir)await page.screenshot({path:join(screenshotDir,'group-permissions-english-desktop.png'),fullPage:true});
    await page.setViewportSize({width:375,height:667});if(await page.locator('.hub').getAttribute('data-thread-open')==='true')await page.locator('.back-to-chats').click();await panel().waitFor();await button('Confirm permission changes',review()).scrollIntoViewIfNeeded();
    assert.equal(await panel().evaluate(element=>element.scrollWidth<=element.clientWidth+1),true);await geometry(panel());
    await button('Confirm permission changes',review()).focus();assert.equal(await button('Confirm permission changes',review()).evaluate(element=>{const box=element.getBoundingClientRect(),hit=document.elementFromPoint(box.x+box.width/2,box.y+box.height/2);return document.activeElement===element&&(hit===element||element.contains(hit));}),true);
    await button('Close').focus();await page.keyboard.press('Shift+Tab');assert.equal(await button('Cancel',review()).evaluate(element=>document.activeElement===element),true);await page.keyboard.press('Tab');assert.equal(await button('Close').evaluate(element=>document.activeElement===element),true);
    await button('Confirm permission changes',review()).scrollIntoViewIfNeeded();if(screenshotDir)await page.screenshot({path:join(screenshotDir,'group-permissions-english-375.png'),fullPage:true});
    await page.evaluate(()=>window.actionFixture.externalPreferences({locale:'ru'}));const ru=page.getByRole('dialog',{name:'Права участников группы',exact:true});await ru.waitFor();assert.equal(await ru.evaluate(element=>element.scrollWidth<=element.clientWidth+1),true);await geometry(ru);
    const ruReview=ru.getByRole('group',{name:'Подтвердить изменения прав',exact:true});assert.equal(await ruReview.getByLabel('Точные предлагаемые изменения прав',{exact:true}).textContent(),'Участники могут закреплять сообщения: Разрешено');
    await ruReview.getByRole('button',{name:'Подтвердить изменения прав',exact:true}).scrollIntoViewIfNeeded();if(screenshotDir)await page.screenshot({path:join(screenshotDir,'group-permissions-russian-375.png'),fullPage:true});
    await page.evaluate(()=>window.actionFixture.externalPreferences({locale:'en'}));await page.setViewportSize({width:1280,height:900});await confirm(exact);
    assert.equal(await observed(pin).textContent(),'Fresh observed value: Default restricted','no requested-value optimism');assert.deepEqual(await page.evaluate(()=>window.actionFixture.groupPermissionsWrites().at(-1).params.permissions),{pin_messages:true});
    assert.deepEqual(await page.evaluate(()=>window.actionFixture.groupPermissionsWrites().at(-1).params.thread),{accountId:'Alpha',chatId:'chat',topicId:null});assert.deepEqual(await snapshot(),original,'permissions preserve topic/composer/cache state');
    await read();assert.equal(await observed(pin).textContent(),'Fresh observed value: Default allowed');await toggle(invite).uncheck();
    await page.evaluate(()=>window.actionFixture.groupPermissionsState('noEvidence'));await read();assert.equal(await toggle(invite).isDisabled(),true);assert.equal(await observed(invite).textContent(),'Fresh observed value: Default allowed');assert.equal(await toggle(invite).isChecked(),false,'readonly fresh read preserves local choice');
    await page.evaluate(()=>window.actionFixture.groupPermissionsState('missing'));await read();assert.equal(await observed(pin).textContent(),'Fresh observed value: Unknown');assert.equal(await toggle(pin).isDisabled(),true);
    await page.evaluate(()=>window.actionFixture.groupPermissionsState('normal'));await read();await button('Review permission changes').click();await page.evaluate(()=>window.actionFixture.nextGroupPermissionsWrite('hold'));const beforePending=await counts();await button('Confirm permission changes',review()).click();await panel().getByText('Group permissions · Pending',{exact:true}).waitFor();
    await close();await closeFlags();await page.getByRole('button',{name:'Beta, Fixture, connected',exact:true}).click();await page.getByRole('button',{name:'Alpha, Fixture, connected',exact:true}).click();await pane().locator('.chat-row').filter({hasText:'Alpha chat'}).click();await chooseTopic('Alpha Remote <topic>');
    await open({readable:false});await panel().getByText('Group permissions · Pending',{exact:true}).waitFor();assert.equal(await button('Read / Refresh permissions').isDisabled(),true);assert.equal((await counts()).writes,beforePending.writes+1);
    await page.evaluate(()=>window.actionFixture.releaseGroupPermissionsWrite());await panel().getByText('Group permissions · Outcome unknown',{exact:true}).waitFor();await idle();await read();await panel().getByText('Group permissions · Outcome unknown',{exact:true}).waitFor();assert.equal(await toggle(invite).isChecked(),false);
    await toggle(info).check();await button('Review permission changes').click();const checkbox=review().getByRole('checkbox',{name:'I reviewed the earlier unknown outcome and want a separate new action.',exact:true});assert.equal(await button('Confirm permission changes',review()).isDisabled(),true);assert.equal(await checkbox.evaluate(element=>document.activeElement===element),true);
    await checkbox.check();await confirm(`${info}: Default allowed`);await panel().getByText('Group permissions · Outcome unknown',{exact:true}).waitFor();assert.equal((await panel().textContent()).includes('private-permissions-proof-'),false);
    await close();assert.equal(await button('Group permissions',flags()).evaluate(element=>document.activeElement===element),true);await closeFlags();
    await pane().locator('.chat-row').filter({hasText:'Alpha chat'}).click();await chooseTopic('Alpha Remote <topic>');await settled();await files();await page.waitForFunction(()=>document.querySelectorAll('.composer-outbox-list > li').length===12);
    const returned=await snapshot();for(const key of ['heading','draft','caption','reply','outbox','warning','sends','writes','media','viewer'])assert.deepEqual(returned[key],original[key],`permissions A-B-A preserves ${key}`);
    // Expanded profile keeps independent media choices and explicit dependencies.
    await page.evaluate(()=>window.actionFixture.groupPermissionsProfile('sending'));await open();await read();assert.equal(await panel().getByRole('switch').count(),14);
    const text='Ordinary members may send text messages',photos='Ordinary members may send photos',stickers='Ordinary members may send stickers, GIFs, games and inline-bot content',previews='Ordinary members may show link previews';
    const dependency='Link previews require text messages. Explicitly allow text or restrict link previews before reviewing.';
    await toggle(text).uncheck();assert.equal(await toggle(previews).isChecked(),true,'no hidden link-preview change');assert.equal(await button('Review permission changes').isDisabled(),true);await panel().getByText(dependency,{exact:true}).waitFor();
    await toggle(previews).uncheck();await panel().getByText(dependency,{exact:true}).waitFor({state:'hidden'});await toggle(photos).uncheck();await toggle(stickers).uncheck();
    for(const name of ['Ordinary members may send videos','Ordinary members may send video messages','Ordinary members may send audio files','Ordinary members may send voice messages','Ordinary members may send files','Ordinary members may send reactions'])assert.equal(await toggle(name).isChecked(),true,'media and reactions have no text dependency');
    await button('Review permission changes').click();const sendingExact=`${text}: Default restricted\n${photos}: Default restricted\n${stickers}: Default restricted\n${previews}: Default restricted`;
    assert.equal(await review().getByLabel('Exact proposed permission changes',{exact:true}).textContent(),sendingExact);
    const beforeProfile=await counts();await page.evaluate(()=>window.actionFixture.groupPermissionsProfile('base'));await review().waitFor({state:'hidden'});assert.equal(await panel().getByRole('switch').count(),3);assert.equal(await button('Review permission changes').isDisabled(),true);
    await read();assert.equal(await button('Review permission changes').isDisabled(),true,'absent sending drafts cannot enter a base patch');assert.deepEqual(await counts(),{reads:beforeProfile.reads+1,writes:beforeProfile.writes});
    await page.evaluate(()=>window.actionFixture.groupPermissionsProfile('sending'));await read();assert.equal(await toggle(stickers).isChecked(),false,'semantic draft survives upgrade');assert.equal(await toggle(text).isChecked(),false);
    for(const form of ['legacyAggregate','mixedStickers','inconsistentLinks']){
      await page.evaluate(form=>window.actionFixture.groupPermissionsState(form),form);await read();assert.equal(await panel().getByRole('switch').count(),3,'unsupported form never guesses sending booleans');
      assert.equal(await observed(stickers).textContent(),'Fresh observed value: Unknown');assert.equal(await button('Review permission changes').isDisabled(),true);assert.equal(await toggle(invite).isDisabled(),false,'base permissions remain writable');
      await panel().getByText("Sending defaults are unavailable for this group's current form. Invite, pin and group-info defaults can still be edited when authorized.",{exact:true}).waitFor();
      await toggle(info).uncheck();await button('Review permission changes').click();assert.equal(await review().getByLabel('Exact proposed permission changes',{exact:true}).textContent(),`${info}: Default restricted`,'unsupported sending drafts never leak into a base review');await button('Cancel',review()).click();await toggle(info).check();
    }
    await page.evaluate(()=>window.actionFixture.groupPermissionsState('readOnly'));await read();assert.equal(await panel().getByRole('switch').count(),14);assert.equal(await toggle(stickers).isDisabled(),true);assert.equal(await toggle(stickers).isChecked(),false,'read-only observation keeps local choice');assert.equal(await observed(stickers).textContent(),'Fresh observed value: Default allowed');
    await close();await closeFlags();await page.getByRole('button',{name:'Beta, Fixture, connected',exact:true}).click();await page.getByRole('button',{name:'Alpha, Fixture, connected',exact:true}).click();await pane().locator('.chat-row').filter({hasText:'Alpha chat'}).click();await chooseTopic('Alpha Remote <topic>');
    await page.evaluate(()=>window.actionFixture.groupPermissionsState('normal'));await open();await read();assert.equal(await toggle(stickers).isChecked(),false,'A-B-A remount keeps the same semantic draft');await button('Review permission changes').click();
    assert.equal(await review().getByLabel('Exact proposed permission changes',{exact:true}).textContent(),sendingExact);await geometry(panel());
    const newAction=review().getByRole('checkbox',{name:'I reviewed the earlier unknown outcome and want a separate new action.',exact:true});await newAction.check();
    await button('Confirm permission changes',review()).scrollIntoViewIfNeeded();if(screenshotDir)await page.screenshot({path:join(screenshotDir,'send-permissions-english-desktop.png'),fullPage:true});
    await page.setViewportSize({width:375,height:667});
    if(await page.locator('.hub').getAttribute('data-thread-open')==='true')await page.locator('.back-to-chats').click();
    await page.locator('.hub[data-thread-open="false"]').waitFor();await panel().waitFor();await geometry(panel());assert.equal(await panel().evaluate(element=>element.scrollWidth<=element.clientWidth+1),true);
    await button('Confirm permission changes',review()).scrollIntoViewIfNeeded();await button('Confirm permission changes',review()).focus();assert.equal(await button('Confirm permission changes',review()).evaluate(element=>{const box=element.getBoundingClientRect(),hit=document.elementFromPoint(box.x+box.width/2,box.y+box.height/2);return document.activeElement===element&&(hit===element||element.contains(hit));}),true);
    await button('Close').focus();await page.keyboard.press('Shift+Tab');assert.equal(await button('Cancel',review()).evaluate(element=>document.activeElement===element),true);await page.keyboard.press('Tab');assert.equal(await button('Close').evaluate(element=>document.activeElement===element),true);
    await button('Confirm permission changes',review()).scrollIntoViewIfNeeded();if(screenshotDir)await page.screenshot({path:join(screenshotDir,'send-permissions-english-375.png'),fullPage:true});
    await page.evaluate(()=>window.actionFixture.externalPreferences({locale:'ru'}));const sendingRu=page.getByRole('dialog',{name:'Права участников группы',exact:true});await sendingRu.waitFor();await geometry(sendingRu);assert.equal(await sendingRu.evaluate(element=>element.scrollWidth<=element.clientWidth+1),true);
    assert.equal(await sendingRu.getByLabel('Точные предлагаемые изменения прав',{exact:true}).textContent(),'Участники могут отправлять текстовые сообщения: Запрещено\nУчастники могут отправлять фотографии: Запрещено\nУчастники могут отправлять стикеры, GIF, игры и контент инлайн-ботов: Запрещено\nУчастники могут показывать предпросмотр ссылок: Запрещено');
    await sendingRu.getByRole('button',{name:'Подтвердить изменения прав',exact:true}).scrollIntoViewIfNeeded();if(screenshotDir)await page.screenshot({path:join(screenshotDir,'send-permissions-russian-375.png'),fullPage:true});
    await page.evaluate(()=>window.actionFixture.externalPreferences({locale:'en'}));await page.setViewportSize({width:1280,height:900});await confirm(sendingExact);
    assert.deepEqual(await page.evaluate(()=>window.actionFixture.groupPermissionsWrites().at(-1).params.permissions),{send_plain:false,send_photos:false,send_sticker_group:false,embed_links:false});
    const lastSending=panel().locator('.group-metadata-receipts > div').last();assert.equal(await lastSending.locator('pre').textContent(),sendingExact);await read();
    await toggle(previews).check();assert.equal(await toggle(text).isChecked(),false,'allowing previews never silently allows text');await panel().getByText(dependency,{exact:true}).waitFor();assert.equal(await button('Review permission changes').isDisabled(),true);
    await toggle(text).check();await button('Review permission changes').click();assert.equal(await review().getByLabel('Exact proposed permission changes',{exact:true}).textContent(),`${text}: Default allowed\n${previews}: Default allowed`);await button('Cancel',review()).click();await toggle(text).uncheck();await toggle(previews).uncheck();
    await page.evaluate(()=>window.actionFixture.groupPermissionsProfile('base'));await read();assert.equal(await lastSending.locator('pre').textContent(),sendingExact,'receipt meanings survive downgrade');
    await close();await closeFlags();
    // The second A-B-A reset also clears chat selection; restore the enclosing scenario.
    await pane().locator('.chat-row').filter({hasText:'Alpha chat'}).click();await chooseTopic('Alpha Remote <topic>');await settled();await files();
    await page.waitForFunction(()=>document.querySelectorAll('.composer-outbox-list > li').length===12);
    const afterSending=await snapshot();for(const key of ['heading','draft','caption','reply','outbox','warning','sends','writes','media','viewer'])assert.deepEqual(afterSending[key],original[key],`sending permissions A-B-A preserves ${key}`);
  }finally{
    // The mobile thread can hide a still-mounted chat preferences panel.
    await page.setViewportSize({width:1280,height:900});
    // Failures during the Russian assertions leave both panels translated.
    for (const selector of ['.group-permissions-panel', '.chat-flags-panel']) {
      const opened=page.locator(selector);
      if(await opened.isVisible()){
        await opened.getByRole('button',{name:/^(Close|Закрыть)$/}).click();
        await opened.waitFor({state:'hidden'});
      }
    }
    await page.evaluate(({scope,preferences})=>{window.actionFixture.releaseGroupPermissionsRead();window.actionFixture.releaseGroupPermissionsWrite();window.actionFixture.crowdedComposer(scope,false);window.actionFixture.groupPermissions(false);window.actionFixture.externalPreferences(preferences);},{scope,preferences});
    await pane().locator('.chat-row').filter({hasText:'Alpha chat'}).click();await chooseTopic('Alpha Remote <topic>');
  }
  // Selecting the whole chat and then its topic remounts the composer with Files collapsed.
  await settled();await files();assert.equal(await page.locator('.composer-form textarea').inputValue(),originalDraft);assert.equal(await page.locator('.composer-file-review textarea').inputValue(),originalCaption);
}
