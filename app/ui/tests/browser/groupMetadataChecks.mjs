import assert from "node:assert/strict";
import {join} from "node:path";

export async function checkGroupMetadata({page,screenshotDir,chooseTopic}){
  const pane=()=>page.locator('.chat-pane'),panel=()=>page.getByRole('dialog',{name:'Group title and description',exact:true});
  const flags=()=>page.getByRole('dialog',{name:'Chat preferences for Alpha chat',exact:true});
  const button=(name,scope=panel())=>scope.getByRole('button',{name,exact:true});
  const title=()=>panel().getByRole('textbox',{name:'New group title',exact:true}),about=()=>panel().getByRole('textbox',{name:'New group description',exact:true});
  const counts=()=>page.evaluate(()=>({reads:window.actionFixture.groupMetadataReads().length,writes:window.actionFixture.groupMetadataWrites().length}));
  const settled=()=>page.waitForFunction(()=>{const input=document.querySelector('.composer-form textarea'),history=document.querySelector('.thread-scroll');return input&&!input.disabled&&history?.getAttribute('aria-busy')==='false';});
  const idle=()=>page.waitForFunction(()=>document.querySelector('.group-metadata-panel')?.getAttribute('aria-busy')==='false');
  async function files(){
    const disclosure=page.locator('.composer-files .composer-disclosure');
    if(await disclosure.count()&&await disclosure.getAttribute('aria-expanded')!=='true')await disclosure.click();
    await page.getByRole('textbox',{name:'File caption',exact:true}).waitFor();
  }
  async function controlGeometry(scope){
    const failures=await scope.evaluate(element=>{
      const panelBox=element.getBoundingClientRect(),failures=[];
      for(const button of element.querySelectorAll('button')){
        const box=button.getBoundingClientRect(),style=getComputedStyle(button);if(!box.width||!box.height)continue;
        const left=box.left+parseFloat(style.borderLeftWidth)+parseFloat(style.paddingLeft),right=box.right-parseFloat(style.borderRightWidth)-parseFloat(style.paddingRight);
        const walker=document.createTreeWalker(button,NodeFilter.SHOW_TEXT);
        while(walker.nextNode()){
          const node=walker.currentNode;if(!node.textContent.trim())continue;const range=document.createRange();range.selectNodeContents(node);
          for(const line of range.getClientRects())if(line.width&&(line.left<left-1||line.right>right+1||line.left<panelBox.left-1||line.right>panelBox.right+1||line.top<box.top-1||line.bottom>box.bottom+1))failures.push(`button text escapes: ${button.textContent}`);
        }
      }
      const description=element.querySelector('textarea'),box=description.getBoundingClientRect(),next=description.nextElementSibling.getBoundingClientRect();
      if(!description.matches(':disabled')||parseFloat(getComputedStyle(description).minHeight)<100||box.height<100||box.left<panelBox.left-1||box.right>panelBox.right+1||box.bottom>next.top+1)failures.push('disabled description must retain its full height without covering the next label');
      return failures;
    });
    assert.deepEqual(failures,[],'all enabled/disabled button text stays inside its own content box and panel; disabled description retains its readable box');
  }
  async function open({readable=true}={}){
    if(!await flags().count())await pane().getByRole('button',{name:'Chat preferences for Alpha chat',exact:true}).click();
    await button('Group title and description',flags()).click();await panel().waitFor();
    if(readable)await page.waitForFunction(()=>[...document.querySelectorAll('.group-metadata-panel button')].some(element=>element.textContent==='Read / Refresh group info'&&!element.disabled));
  }
  async function close(){await button('Close').click();await panel().waitFor({state:'hidden'});}
  async function closeFlags(){if(await flags().count()){await button('Close',flags()).click();await flags().waitFor({state:'hidden'});}}
  async function read(){
    const before=await counts();await page.evaluate(()=>window.actionFixture.holdGroupMetadataRead());await button('Read / Refresh group info').click();
    await page.waitForFunction(()=>document.querySelector('.group-metadata-panel')?.getAttribute('aria-busy')==='true');
    assert.equal(await button('Read / Refresh group info').isDisabled(),true);await page.evaluate(()=>window.actionFixture.releaseGroupMetadataRead());await idle();
    assert.deepEqual(await counts(),{reads:before.reads+1,writes:before.writes},'one explicit fresh read never writes or retries');
  }
  async function confirm(field,value,{clear=false}={}){
    const before=await counts();await page.evaluate(()=>window.actionFixture.nextGroupMetadataWrite('hold'));await button(clear?'Confirm description clear':'Confirm group change').click();
    const receipt=panel().locator('.group-metadata-receipts > div').last();await receipt.getByText(`${field} · Pending`,{exact:true}).waitFor();assert.equal(await receipt.locator('pre').textContent(),value);
    assert.equal(await title().isDisabled(),true);assert.equal(await about().isDisabled(),true);
    await page.evaluate(()=>window.actionFixture.releaseGroupMetadataWrite());await receipt.getByText(`${field} · Acknowledged`,{exact:true}).waitFor();await idle();
    assert.deepEqual(await counts(),{reads:before.reads,writes:before.writes+1},'confirmation dispatches exactly one field attempt without an automatic reread');
  }
  const snapshot=()=>page.evaluate(()=>({heading:document.querySelector('.thread-heading h2')?.textContent,draft:document.querySelector('.composer-form textarea')?.value,
    caption:document.querySelector('.composer-file-review textarea')?.value,reply:document.querySelector('.composer-reply')?.textContent??null,
    outbox:Array.from(document.querySelectorAll('.composer-outbox-list .composer-item-label small[title]')).map(element=>element.getAttribute('title')),
    warning:document.querySelector('.composer-warning')?.textContent??null,sends:window.actionFixture.sends().length,writes:window.actionFixture.calls().length,
    history:window.actionFixture.topicHistoryCalls().length,topic:window.actionFixture.getTopicCalls().length,media:window.actionFixture.mediaCalls().length,viewer:window.actionFixture.viewerCalls().length}));
  const preferences=await page.evaluate(()=>structuredClone(window.actionFixture.preferences().preferences)),scope={accountId:'Alpha',chatId:'chat',topicId:'forum-remote'};
  const originalDraft=await page.locator('.composer-form textarea').inputValue(),originalCaption=await page.locator('.composer-file-review textarea').inputValue();
  await page.evaluate(scope=>{window.actionFixture.groupMetadata(true);window.actionFixture.crowdedComposer(scope,true);},scope);await settled();await files();
  await page.waitForFunction(()=>document.querySelectorAll('.composer-outbox-list > li').length===12);const original=await snapshot(),initial=await counts();
  try{
    await open();await title().hover();assert.deepEqual(await counts(),initial,'opening, focus and hover never read or write group metadata');
    await read();assert.equal(await panel().getByLabel('Observed group title',{exact:true}).textContent(),'Fresh <group> & title');
    assert.equal(await panel().getByLabel('Observed group description',{exact:true}).textContent(),'Fresh description\nwith exact lines');
    const exactTitle='  New <group> 😀  ';await title().fill(exactTitle);await about().fill('Separate about draft');await button('Review title change').click();
    const review=panel().getByRole('group',{name:'Confirm group change',exact:true});assert.equal(await review.getByLabel('Exact proposed text',{exact:true}).textContent(),exactTitle);await review.getByText('Alpha chat · Group title',{exact:true}).waitFor();
    assert.equal(await button('Confirm group change').evaluate(element=>document.activeElement===element),true);assert.deepEqual(await counts(),{reads:initial.reads+1,writes:initial.writes});
    await page.keyboard.press('Escape');assert.equal(await button('Review title change').evaluate(element=>document.activeElement===element),true);await button('Review title change').click();await confirm('Group title',exactTitle);
    const firstWrite=await page.evaluate(()=>window.actionFixture.groupMetadataWrites().at(-1));assert.deepEqual(firstWrite.params.thread,{accountId:'Alpha',chatId:'chat',topicId:null});assert.equal(firstWrite.params.title,exactTitle);
    assert.equal(await about().inputValue(),'Separate about draft');assert.equal(await button('Review description change').isDisabled(),true,'the other field needs a new explicit read');
    assert.equal(await panel().getByLabel('Observed group title',{exact:true}).textContent(),'Fresh <group> & title','acknowledgement never displays requested text as an observation');
    assert.equal(await pane().getByRole('button',{name:'Chat preferences for Alpha chat',exact:true}).count(),1,'cached chat label remains unchanged');
    await read();assert.equal(await panel().getByLabel('Observed group title',{exact:true}).textContent(),exactTitle);assert.equal(await about().inputValue(),'Separate about draft');
    await button('Review description clear').click();await review.getByText("This explicitly clears the whole group's description.",{exact:true}).waitFor();assert.equal(await review.getByLabel('Exact proposed text',{exact:true}).textContent(),'');await confirm('Group description','',{clear:true});
    assert.equal(await panel().getByLabel('Observed group description',{exact:true}).textContent(),'Fresh description\nwith exact lines');await read();assert.equal(await panel().getByLabel('Observed group description',{exact:true}).textContent(),'Known empty description');
    // Missing authority preserves concrete observed fields, while missing native
    // metadata remains unknown and never becomes an empty description.
    await page.evaluate(()=>window.actionFixture.groupMetadataMode('readOnly'));await read();assert.equal(await title().isDisabled(),true);assert.equal(await about().isDisabled(),true);assert.equal(await panel().getByLabel('Observed group title',{exact:true}).textContent(),exactTitle);
    await page.evaluate(()=>window.actionFixture.groupMetadataMode('missing'));await read();assert.equal(await panel().getByLabel('Observed group description',{exact:true}).textContent(),'Unknown');assert.equal(await button('Review description clear').isDisabled(),true);
    await page.evaluate(()=>window.actionFixture.groupMetadataMode('normal'));await read();await about().fill('Mobile exact\ntext <literal>');
    await page.setViewportSize({width:375,height:667});if(await page.locator('.hub').getAttribute('data-thread-open')==='true')await page.locator('.back-to-chats').click();await panel().waitFor();await button('Review description change').scrollIntoViewIfNeeded();await button('Review description change').click();
    assert.equal(await panel().evaluate(element=>element.scrollWidth<=element.clientWidth+1),true);assert.equal(await review.getByLabel('Exact proposed text',{exact:true}).textContent(),'Mobile exact\ntext <literal>');
    await button('Confirm group change').focus();assert.equal(await button('Confirm group change').evaluate(element=>{const box=element.getBoundingClientRect(),hit=document.elementFromPoint(box.x+box.width/2,box.y+box.height/2);return document.activeElement===element&&(hit===element||element.contains(hit));}),true);
    await controlGeometry(panel());
    if(screenshotDir)await page.screenshot({path:join(screenshotDir,'group-metadata-english-375.png'),fullPage:true});
    await page.evaluate(()=>window.actionFixture.externalPreferences({locale:'ru'}));const ru=page.getByRole('dialog',{name:'Название и описание группы',exact:true});await ru.waitFor();assert.equal(await ru.evaluate(element=>element.scrollWidth<=element.clientWidth+1),true);
    await controlGeometry(ru);
    if(screenshotDir)await page.screenshot({path:join(screenshotDir,'group-metadata-russian-375.png'),fullPage:true});
    await page.keyboard.press('Escape');await page.evaluate(()=>window.actionFixture.externalPreferences({locale:'en'}));await page.setViewportSize({width:1280,height:900});assert.deepEqual(await snapshot(),original,'metadata reads/writes, locale and back navigation preserve the full selected topic/composer and dispatch no history/topic loads');
    // Actual title write survives panel/account replacement, retaining drafts
    // and its original uncertainty after a fresh view of the changed value.
    await read();await title().fill('Uncertain title');await button('Review title change').click();await page.evaluate(()=>window.actionFixture.nextGroupMetadataWrite('hold'));const beforePending=await counts();await button('Confirm group change').click();await panel().getByText('Group title · Pending',{exact:true}).waitFor();
    await close();await closeFlags();await page.getByRole('button',{name:'Beta, Fixture, connected',exact:true}).click();await page.getByRole('button',{name:'Alpha, Fixture, connected',exact:true}).click();await pane().locator('.chat-row').filter({hasText:'Alpha chat'}).click();await chooseTopic('Alpha Remote <topic>');await open({readable:false});
    await panel().getByText('Group title · Pending',{exact:true}).waitFor();assert.equal(await button('Read / Refresh group info').isDisabled(),true);assert.equal((await counts()).writes,beforePending.writes+1);
    await page.evaluate(()=>window.actionFixture.releaseGroupMetadataWrite());await panel().getByText('Group title · Outcome unknown',{exact:true}).waitFor();await idle();await read();await panel().getByText('Group title · Outcome unknown',{exact:true}).waitFor();assert.equal(await title().inputValue(),'Uncertain title');assert.equal(await about().inputValue(),'Mobile exact\ntext <literal>');
    await title().fill('Separate new title');await button('Review title change').click();assert.equal(await button('Confirm group change').isDisabled(),true);await review.getByRole('checkbox',{name:'I reviewed the earlier unknown outcome and want a separate new action.',exact:true}).check();await confirm('Group title','Separate new title');await panel().getByText('Group title · Outcome unknown',{exact:true}).waitFor();
    assert.equal((await panel().textContent()).includes('private-group-proof-'),false);await close();await closeFlags();
    // Account navigation intentionally clears selection. Restore the original
    // scope through real controls before dismantling its crowded draft fixture.
    await pane().locator('.chat-row').filter({hasText:'Alpha chat'}).click();await chooseTopic('Alpha Remote <topic>');await settled();await files();await page.waitForFunction(()=>document.querySelectorAll('.composer-outbox-list > li').length===12);
    const returned=await snapshot();for(const key of ['heading','draft','caption','reply','outbox','warning','sends','writes','media','viewer'])assert.deepEqual(returned[key],original[key],`metadata A-B-A preserves original ${key}`);
  }finally{
    // Successful flow has restored the original thread above; field receipts
    // intentionally remain in the CoreClient ledger for later session views.
    if(await panel().count())await close();await closeFlags();await page.evaluate(({scope,preferences})=>{window.actionFixture.releaseGroupMetadataRead();window.actionFixture.releaseGroupMetadataWrite();window.actionFixture.crowdedComposer(scope,false);window.actionFixture.groupMetadata(false);window.actionFixture.externalPreferences(preferences);},{scope,preferences});await page.setViewportSize({width:1280,height:900});
    await pane().locator('.chat-row').filter({hasText:'Alpha chat'}).click();await chooseTopic('Alpha Remote <topic>');
  }
  // Selecting the whole chat and then its topic remounts the composer with Files collapsed.
  await settled();await files();assert.equal(await page.locator('.composer-form textarea').inputValue(),originalDraft);assert.equal(await page.locator('.composer-file-review textarea').inputValue(),originalCaption);
}
