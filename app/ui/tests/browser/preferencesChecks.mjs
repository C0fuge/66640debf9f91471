import assert from "node:assert/strict";
import { join } from "node:path";
import { checkFeatureContrast } from "./featureContrastChecks.mjs";
function wcag(a,b){
  const light=value=>value.match(/[\d.]+/g).slice(0,3).map(Number).map(n=>{const c=n/255;return c<=.04045?c/12.92:((c+.055)/1.055)**2.4;}).reduce((sum,n,i)=>sum+n*[.2126,.7152,.0722][i],0);
  const x=light(a),y=light(b);return (Math.max(x,y)+.05)/(Math.min(x,y)+.05);
}
export async function checkPreferences({page,screenshotDir,chooseTopic,showFiles,composer}){
  const button=name=>page.getByRole("button",{name,exact:true}),dialog=()=>page.locator(".preferences-dialog");
  const save=()=>dialog().getByRole("button",{name:"Save preferences",exact:true});
  const colour=async(name,value)=>{await dialog().getByLabel(name,{exact:true}).evaluate((element,value)=>{
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set.call(element,value);
    element.dispatchEvent(new Event("input",{bubbles:true}));element.dispatchEvent(new Event("change",{bubbles:true}));
  },value);await page.waitForFunction(value=>getComputedStyle(document.documentElement).getPropertyValue(value[0]).trim()===value[1],[name==="Accent colour"?"--accent":name==="Incoming bubble"?"--bubble-in":"--bubble-out",value]);};
  const colours=()=>page.evaluate(()=>{
    const fill=selector=>getComputedStyle(document.querySelector(selector)).backgroundColor;
    return {rail:fill('.account-rail'),surface:fill('.chat-column'),canvas:fill('.thread-column'),header:fill('.thread-header'),avatar:fill('.thread-avatar'),
      incoming:fill('.thread-bubble-in'),outgoing:fill('.thread-bubble-out')};
  });
  await page.keyboard.press("Control+,");
  await dialog().getByRole("heading",{name:"App settings",exact:true}).waitFor();assert.equal(await save().isDisabled(),true);
  const base=await colours();await colour("Accent colour","#000000");assert.deepEqual(await colours(),base,"changing accent cannot tint neutral surfaces, bubbles or avatars");
  await colour("Incoming bubble","#ffffff");const incoming=await colours();
  for(const key of Object.keys(base))if(key!=="incoming")assert.equal(incoming[key],base[key]);
  assert.notEqual(incoming.incoming,base.incoming);
  await dialog().getByRole("combobox",{name:"Theme",exact:true}).selectOption("light");
  const light=await colours();await colour("Accent colour","#ffffff");assert.deepEqual(await colours(),light,"light neutrals remain independent of accent");
  await colour("Incoming bubble","#000000");await colour("Outgoing bubble","#ffffff");
  const ink=await page.evaluate(()=>[...document.querySelectorAll('.thread-bubble')].map(element=>({fill:getComputedStyle(element).backgroundColor,
    ink:getComputedStyle(element).color,meta:getComputedStyle(element.querySelector('.thread-message-meta')).color})));
  for(const item of ink){assert.ok(wcag(item.fill,item.ink)>=4.5,"actual bubble ink has readable contrast");assert.ok(wcag(item.fill,item.meta)>=4.5,"metadata ink follows the actual fill");}
  const edges=await page.locator('.thread-bubble').evaluateAll(elements=>elements.map(element=>Math.round(element.getBoundingClientRect().left)));
  assert.equal(new Set(edges).size,1,"theme/bubble overrides keep both directions left aligned");
  if(screenshotDir)await page.screenshot({path:join(screenshotDir,"preferences-light-preview.png"),fullPage:true});
  await button("Cancel").click();assert.deepEqual(await colours(),base);assert.equal((await page.evaluate(()=>window.actionFixture.preferencesCalls())).length,0,"live preview never auto saves");

  const body=page.locator(".thread-message-body").first(),preview=page.locator(".row-preview-line .preview").first();
  const originalBody=await body.textContent(),originalPreview=await preview.textContent();
  await button("App settings").click();
  await dialog().getByRole("checkbox",{name:"Streamer mode",exact:true}).check();
  assert.equal(await body.textContent(),"Message hidden");
  assert.equal(await preview.textContent(),"Message hidden");
  await button("Cancel").click();
  assert.equal(await body.textContent(),originalBody);
  assert.equal(await preview.textContent(),originalPreview);
  await page.keyboard.press("Control+Shift+S");
  await body.getByText("Message hidden",{exact:true}).waitFor();
  assert.equal((await page.evaluate(()=>window.actionFixture.preferences())).preferences.streamerMode,true);
  await page.keyboard.press("Control+Shift+S");
  await body.getByText(originalBody,{exact:true}).waitFor();

  await button("App settings").click();await dialog().getByRole("combobox",{name:"Theme",exact:true}).selectOption("light");await colour("Outgoing bubble","#000000");
  await save().click();await page.waitForFunction(()=>!document.querySelector('.preferences-dialog fieldset').disabled);
  assert.equal((await page.evaluate(()=>window.actionFixture.preferences())).preferences.theme,"light");await button("Cancel").click();
  await button("App settings").click();await colour("Accent colour","#000000");
  await page.evaluate(()=>window.actionFixture.externalPreferences({theme:"dark",accent:"#112233"}));
  await dialog().getByText("Preferences changed elsewhere. Reread latest before saving.",{exact:true}).waitFor();assert.equal(await save().isDisabled(),true);
  await button("Cancel").click();await page.waitForFunction(()=>document.documentElement.dataset.theme==="dark");
  assert.equal(await page.evaluate(()=>getComputedStyle(document.documentElement).getPropertyValue('--accent').trim()),"#112233","Cancel restores the latest commit, not the opening snapshot");
  await button("App settings").click();await colour("Accent colour","#445566");await page.evaluate(()=>window.actionFixture.preferencesMode("conflict"));await save().click();
  await dialog().getByText("Preferences changed elsewhere. Reread latest before saving.",{exact:true}).waitFor();const conflictCount=(await page.evaluate(()=>window.actionFixture.preferencesCalls())).length;
  assert.equal(await save().isDisabled(),true);await button("Reread latest").click();await page.waitForFunction(()=>![...document.querySelectorAll('.preferences-dialog button')].find(element=>element.textContent==="Save preferences").disabled);
  await save().click();await page.waitForFunction(()=>!document.querySelector('.preferences-dialog fieldset').disabled);assert.equal((await page.evaluate(()=>window.actionFixture.preferencesCalls())).length,conflictCount+1);
  await colour("Accent colour","#778899");await page.evaluate(()=>window.actionFixture.preferencesMode("lost"));await save().click();
  await dialog().getByText("The save response was lost. Reread latest before saving.",{exact:true}).waitFor();const lostCount=(await page.evaluate(()=>window.actionFixture.preferencesCalls())).length;
  assert.equal((await page.evaluate(()=>window.actionFixture.preferences())).preferences.accent,"#778899");assert.equal(await save().isDisabled(),true);
  await button("Reread latest").click();await page.waitForFunction(()=>![...document.querySelectorAll('.preferences-dialog button')].find(element=>element.textContent==="Reread latest").disabled);
  assert.equal(await save().isDisabled(),true);assert.equal((await page.evaluate(()=>window.actionFixture.preferencesCalls())).length,lostCount,"a lost response never triggers stale automatic replay");await button("Cancel").click();

  await chooseTopic("Alpha Remote <topic>");await page.waitForFunction(()=>!document.querySelector('[aria-label="Message"]').disabled);await showFiles();
  await page.getByRole("textbox",{name:"File caption",exact:true}).fill("Preferences preserve file caption");
  const draft=await composer.inputValue(),historyBefore=(await page.evaluate(()=>window.actionFixture.topicHistoryCalls())).length;
  await button("App settings").click();
  assert.equal(await dialog().getByRole("combobox",{name:"Language",exact:true}).count(),1,"RU is exposed only with complete paired feature catalog");
  await dialog().getByRole("combobox",{name:"Language",exact:true}).selectOption("ru");
  await page.getByRole("heading",{name:"Настройки приложения",exact:true}).waitFor();assert.equal(await page.evaluate(()=>document.documentElement.lang),"ru");
  if(screenshotDir)await page.screenshot({path:join(screenshotDir,"preferences-russian-desktop.png"),fullPage:true});
  await page.setViewportSize({width:390,height:844});assert.equal(await dialog().evaluate(element=>element.scrollWidth<=element.clientWidth+1),true);
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1),true);
  if(screenshotDir)await page.screenshot({path:join(screenshotDir,"preferences-russian-mobile.png"),fullPage:true});await page.setViewportSize({width:1280,height:900});
  await dialog().getByRole("button",{name:"Сохранить настройки",exact:true}).click();await page.waitForFunction(()=>!document.querySelector('.preferences-dialog fieldset').disabled);
  await dialog().getByRole("button",{name:"Отмена",exact:true}).click();
  const selectedHeading=page.getByRole("heading",{name:"Alpha Remote <topic>",exact:true});
  await selectedHeading.waitFor();
  assert.ok((await selectedHeading.boundingBox()).width>=160,"localized desktop toolbar leaves a usable actual topic heading");
  assert.equal(await page.getByRole("textbox",{name:"Подпись к файлу",exact:true}).inputValue(),"Preferences preserve file caption");
  await page.setViewportSize({width:390,height:844});await selectedHeading.waitFor();
  assert.ok((await selectedHeading.boundingBox()).width>=160,"mobile topic heading stays visible alongside wrapped RU controls");
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1),true);
  assert.equal(await page.locator('.composer-form textarea').inputValue(),draft);
  assert.equal(await page.getByRole("textbox",{name:"Подпись к файлу",exact:true}).inputValue(),"Preferences preserve file caption");
  if(screenshotDir)await page.screenshot({path:join(screenshotDir,"preferences-russian-topic-mobile.png"),fullPage:true});
  await page.setViewportSize({width:1280,height:900});
  assert.equal(await page.locator('.composer-form textarea').inputValue(),draft);assert.equal((await page.evaluate(()=>window.actionFixture.topicHistoryCalls())).length,historyBefore,"preferences changes do not restart native/history reads");
  assert.equal(await page.locator('.bar-status .status-dot').getAttribute('data-online'),"true","online state does not compare translated strings");
  assert.match(await page.locator('.thread-day').first().textContent(),/[а-я]/i,"date labels follow RU locale");
  await button("Весь чат").click();assert.equal(await page.locator('.composer-form textarea').inputValue(),"Uncertain reply stays");
  assert.equal(await page.getByText(/Your send may have been accepted/).count(),0,"an existing notice rerenders without repeating its operation");
  await button("Настройки приложения").click();await dialog().getByRole("combobox",{name:"Язык",exact:true}).selectOption("en");
  await save().click();await page.waitForFunction(()=>!document.querySelector('.preferences-dialog fieldset').disabled);await button("Cancel").click();
  await page.getByText(/Your send may have been accepted/).waitFor();

  await page.evaluate(()=>window.actionFixture.accountsVisible(false));await page.getByText("No accounts configured",{exact:true}).waitFor();
  const zeroAccountPreferences=await page.evaluate(()=>structuredClone(window.actionFixture.preferences().preferences));
  await button("App settings").click();await page.getByRole("heading",{name:"App settings",exact:true}).waitFor();assert.equal(await save().isDisabled(),true);
  await dialog().getByRole("combobox",{name:"Theme",exact:true}).selectOption("day_blue");await save().click();
  await dialog().getByText("Preferences saved.",{exact:true}).waitFor();await button("Cancel").click();
  await page.getByText("No accounts configured",{exact:true}).waitFor();
  assert.deepEqual((await page.evaluate(()=>window.actionFixture.preferences())).preferences,{...zeroAccountPreferences,theme:"day_blue"},"named palette is persisted with zero configured accounts, preserving the other preferences");
  await button("App settings").click();assert.equal(await dialog().getByRole("combobox",{name:"Theme",exact:true}).inputValue(),"day_blue");
  await dialog().getByRole("combobox",{name:"Theme",exact:true}).selectOption("amoled");await button("Cancel").click();
  await page.waitForFunction(()=>document.documentElement.dataset.palette==="day_blue");
  await page.evaluate(preferences=>window.actionFixture.externalPreferences(preferences),zeroAccountPreferences);
  await page.evaluate(()=>{window.actionFixture.preferenceReadMode("corrupt");window.actionFixture.externalPreferences({theme:"light"});});
  await button("App settings").click();await dialog().getByText("Could not read app preferences. Save is disabled.",{exact:true}).waitFor();assert.equal(await save().isDisabled(),true);
  await button("Reread latest").click();await dialog().getByText("Latest preferences loaded. Review your draft before saving.",{exact:true}).waitFor();await button("Cancel").click();
  await page.evaluate(()=>{window.actionFixture.preferenceReadMode("hold");window.actionFixture.externalPreferences({accent:"#223344"});});
  await page.evaluate(()=>window.actionFixture.externalPreferences({accent:"#334455"}));await page.evaluate(()=>window.actionFixture.releasePreferenceRead());
  await page.waitForFunction(()=>getComputedStyle(document.documentElement).getPropertyValue('--accent').trim()==="#334455");
  await page.evaluate(()=>window.actionFixture.accountsVisible(true));
  await button("Alpha, Fixture, connected").click();await page.getByRole("button").filter({hasText:"Alpha chat"}).click();
  await chooseTopic("Alpha Remote <topic>");await page.waitForFunction(()=>!document.querySelector('[aria-label="Message"]').disabled);await showFiles();
  assert.equal(await page.getByRole("textbox",{name:"File caption",exact:true}).inputValue(),"Preferences preserve file caption");assert.equal(await composer.inputValue(),draft);
  await button("Whole chat").click();await page.evaluate(()=>window.actionFixture.contrastMessages(true));
  try {
    await checkFeatureContrast({page,
      setPreferences:change=>page.evaluate(change=>window.actionFixture.externalPreferences(change),change),
      getPreferences:()=>page.evaluate(()=>window.actionFixture.preferences().preferences),
    });
  } finally {await page.evaluate(()=>window.actionFixture.contrastMessages(false));}
  await checkNotificationPolicy({page,screenshotDir});
}

export async function checkNotificationPolicy({page,screenshotDir}){
  const dialog=page.locator(".preferences-dialog");
  const open=()=>page.getByRole("button",{name:"App settings",exact:true}).click();
  const checkbox=name=>dialog.getByRole("checkbox",{name,exact:true});
  const time=name=>dialog.getByLabel(name,{exact:true});
  const button=name=>dialog.getByRole("button",{name,exact:true});
  const calls=()=>page.evaluate(()=>window.actionFixture.preferencesCalls());
  const settings=()=>page.evaluate(()=>structuredClone(window.actionFixture.preferences()));
  const baseline=await settings();
  const count=(await calls()).length;
  const viewport=page.viewportSize();
  const quiet="Quiet hours",mentions="Notify about mentions and replies in muted chats";
  const start="Quiet hours start",end="Quiet hours end";
  assert.equal(Object.hasOwn(baseline.preferences.notifications,"quietHours"),false);
  assert.equal(Object.hasOwn(baseline.preferences.notifications,"mentionMuted"),false);
  try {
    await open();
    assert.equal(await checkbox(quiet).isChecked(),false);
    assert.equal(await checkbox(mentions).isChecked(),false);
    assert.equal(await time(start).inputValue(),"22:00");
    assert.equal(await time(end).inputValue(),"08:00");
    assert.equal(await time(start).isDisabled(),true);
    assert.equal(await button("Save preferences").isDisabled(),true);
    await checkbox(quiet).check();
    await time(start).fill("23:45");
    await time(end).fill("06:10");
    await checkbox(mentions).check();
    assert.equal((await calls()).length,count,"policy edits remain in the open draft");
    const expected={...baseline.preferences,notifications:{...baseline.preferences.notifications,
      quietHours:{enabled:true,start:"23:45",end:"06:10"},mentionMuted:true}};
    await button("Save preferences").click();
    await dialog.getByText("Preferences saved.",{exact:true}).waitFor();
    assert.deepEqual((await calls()).slice(count),[
      {method:"saveAppPreferences",params:{expectedRevision:baseline.revision,preferences:expected}},
    ]);
    await button("Cancel").click();

    await open();
    assert.equal(await time(start).inputValue(),"23:45");
    assert.equal(await time(end).inputValue(),"06:10");
    assert.equal(await checkbox(mentions).isChecked(),true);
    await dialog.getByRole("combobox",{name:"Language",exact:true}).selectOption("ru");
    await page.setViewportSize({width:390,height:844});
    const ruStart=time("Начало тихих часов"),ruEnd=time("Конец тихих часов");
    const ruMentions=checkbox("Уведомлять об упоминаниях и ответах в заглушённых чатах");
    for (const control of [ruStart,ruEnd,ruMentions]) {
      await control.scrollIntoViewIfNeeded();
      assert.equal(await control.evaluate(element=>{
        element.scrollIntoView({block:"center",inline:"nearest",behavior:"instant"});
        const rect=element.getBoundingClientRect();
        const hit=document.elementFromPoint(rect.x+rect.width/2,rect.y+rect.height/2);
        return rect.left>=0 && rect.right<=innerWidth && rect.top>=0 && rect.bottom<=innerHeight
          && (hit===element || element.contains(hit));
      }),true,"Russian notification controls remain reachable at 390px");
    }
    assert.equal(await dialog.evaluate(element=>element.scrollWidth<=element.clientWidth+1),true);
    await ruMentions.uncheck();
    await ruStart.fill("21:15");
    if(screenshotDir) await page.screenshot({path:join(screenshotDir,"notification-quiet-hours-ru-mobile.png")});
    await button("Отмена").click();
    assert.deepEqual((await settings()).preferences,expected);
    assert.equal((await calls()).length,count+1,"cancelled notification and language preview never reaches the writer");
    await open();
    assert.equal(await time(start).inputValue(),"23:45");
    assert.equal(await checkbox(mentions).isChecked(),true);
    await button("Cancel").click();
  } finally {
    const cancel=dialog.getByRole("button",{name:/^(Cancel|Отмена)$/,exact:true});
    if (await cancel.isVisible()) await cancel.click();
    if (viewport) await page.setViewportSize(viewport);
    await page.evaluate(preferences=>window.actionFixture.externalPreferences(preferences),baseline.preferences);
  }
}
