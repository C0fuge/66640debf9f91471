import assert from "node:assert/strict";
import { join } from "node:path";

// Expected source colors are independent of the production registry. Exercise
// the actual App while a real cached-message target and topic/file drafts exist.
const palettes = [
  ["dark","dark","#20252a","#191d21","#292f35","#303c41"],
  ["light","light","#ffffff","#f2f4f6","#ffffff","#e2eee8"],
  ["day","light","#ffffff","#9bbe8f","#ffffff","#effdde"],
  ["day_blue","light","#ffffff","#74b4e0","#ffffff","#def1fd"],
  ["sakura","light","#fff8fb","#f3cddc","#ffffff","#ffe1ec"],
  ["sunrise","light","#fffaf3","#f2cf9f","#ffffff","#ffe8c7"],
  ["lavender","light","#faf8ff","#cfc0ee","#ffffff","#e7ddff"],
  ["night","dark","#17212b","#0e1621","#182533","#2b5278"],
  ["night_green","dark","#282e33","#18191d","#33393f","#2a2f33"],
  ["midnight_violet","dark","#1b1726","#120f1c","#241e33","#4b3a7d"],
  ["deep_forest","dark","#151d19","#0e1512","#1c2822","#285a42"],
  ["ocean","dark","#0f1c25","#09131a","#152631","#145877"],
  ["rose_night","dark","#1e1519","#150e11","#281c22","#662a45"],
  ["amoled","dark","#000000","#000000","#161616","#1f4270"],
];
const rgb = value => `rgb(${[1,3,5].map(index=>parseInt(value.slice(index,index+2),16)).join(", ")})`;
function contrast(left,right) {
  const luminance=value=>value.match(/[\d.]+/g).slice(0,3).map(Number).map(number=>{
    const channel=number/255;return channel<=.04045?channel/12.92:((channel+.055)/1.055)**2.4;
  }).reduce((sum,value,index)=>sum+value*[.2126,.7152,.0722][index],0);
  const a=luminance(left),b=luminance(right);return (Math.max(a,b)+.05)/(Math.min(a,b)+.05);
}
export async function checkNamedPalettes({page,screenshotDir}) {
  const dialog=()=>page.locator('.preferences-dialog');
  const button=name=>page.getByRole("button",{name,exact:true});
  const original=await page.evaluate(()=>structuredClone(window.actionFixture.preferences().preferences));
  const scope=()=>page.evaluate(()=>({heading:document.querySelector('.thread-heading h2').textContent,
    target:document.querySelector('.thread-search-target')?.getAttribute('data-message-id'),
    draft:document.querySelector('.composer-form textarea').value,
    caption:document.querySelector('.composer-file-review textarea').value,
    query:document.querySelector('.cached-search-form input').value,
    ids:[...document.querySelectorAll('[data-result-id]')].map(element=>element.dataset.resultId),
    history:window.actionFixture.cachedHistoryCalls().length,search:window.actionFixture.cachedSearchCalls().length,
    open:window.actionFixture.cachedOpenCalls().length,topics:window.actionFixture.topicCalls().length,
    selected:window.actionFixture.getTopicCalls().length,sends:window.actionFixture.sends().length,mutations:window.actionFixture.calls().length,
  }));
  const before=await scope();assert.ok(before.target);assert.ok(before.ids.length);
  const saves=()=>page.evaluate(()=>window.actionFixture.preferencesCalls().length);
  const waitPalette=id=>page.waitForFunction(id=>document.documentElement.dataset.palette===id,id);
  const open=async()=>{await button("App settings").click();await dialog().getByRole("combobox",{name:"Theme",exact:true}).waitFor();};
  const colour=async(name,value)=>{
    await dialog().getByLabel(name,{exact:true}).evaluate((element,value)=>{
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set.call(element,value);
      element.dispatchEvent(new Event("input",{bubbles:true}));element.dispatchEvent(new Event("change",{bubbles:true}));
    },value);
    const key=name==="Accent colour"?"--accent":name==="Incoming bubble"?"--bubble-in":"--bubble-out";
    await page.waitForFunction(([key,value])=>getComputedStyle(document.documentElement).getPropertyValue(key).trim()===value,[key,value]);
  };
  const tokens=()=>page.evaluate(()=>{
    const style=document.documentElement.style;return Object.fromEntries([...style].filter(key=>key.startsWith('--')).map(key=>[key,style.getPropertyValue(key)]));
  });
  const withoutAccent=values=>Object.fromEntries(Object.entries(values).filter(([key])=>!["--accent","--accent-ink","--accent-text","--bubble-in-accent","--bubble-out-accent"].includes(key)));
  async function saveEnglish(){await dialog().getByRole("button",{name:"Save preferences",exact:true}).click();
    await page.waitForFunction(()=>!document.querySelector('.preferences-dialog fieldset').disabled);
    await dialog().getByText("Preferences saved.",{exact:true}).waitFor();}
  async function actualColors(expected) {
    const actual=await page.evaluate(()=>{
      const style=selector=>getComputedStyle(document.querySelector(selector));
      const bubbles=[...document.querySelectorAll('.thread-bubble')].map(element=>({
        fill:getComputedStyle(element).backgroundColor,ink:getComputedStyle(element).color,
        meta:getComputedStyle(element.querySelector('.thread-message-meta')).color,
        direction:element.classList.contains('thread-bubble-out')?'out':'in',left:Math.round(element.getBoundingClientRect().left),
      }));
      return {mode:document.documentElement.dataset.theme,palette:document.documentElement.dataset.palette,
        scheme:document.documentElement.style.colorScheme,surface:style('.chat-column').backgroundColor,
        canvas:style('.thread-column').backgroundColor,rail:style('.account-rail').backgroundColor,
        text:style('.thread-heading h2').color,header:style('.thread-header').backgroundColor,bubbles,
        input:{ink:style('.composer-form textarea').color,fill:style('.composer-form textarea').backgroundColor},
        target:{ink:style('.thread-search-target').outlineColor,width:parseFloat(style('.thread-search-target').outlineWidth)},
      };
    });
    const [id,mode,surface,canvas,incoming,outgoing]=expected;
    assert.equal(actual.palette,id);assert.equal(actual.mode,mode);assert.equal(actual.scheme,mode);
    assert.equal(actual.surface,rgb(surface));assert.equal(actual.rail,rgb(surface=== "#20252a"?"#171b1e":id==="light"?"#e9edf0":surface));assert.equal(actual.canvas,rgb(canvas));
    assert.ok(contrast(actual.text,actual.header)>=4.5);assert.ok(contrast(actual.input.ink,actual.input.fill)>=4.5);
    assert.equal(new Set(actual.bubbles.map(bubble=>bubble.left)).size,1,"both message directions keep one left edge");
    assert.deepEqual([...new Set(actual.bubbles.map(bubble=>bubble.direction))].sort(),["in","out"],"actual cached history includes both directions");
    for(const bubble of actual.bubbles){assert.equal(bubble.fill,rgb(bubble.direction==="in"?incoming:outgoing));
      assert.ok(contrast(bubble.fill,bubble.ink)>=4.5);assert.ok(contrast(bubble.fill,bubble.meta)>=4.5);}
    assert.ok(actual.target.width>=2&&contrast(actual.target.ink,actual.canvas)>=4.5,"actual target outline is readable on this palette canvas");
  }
  try {
    await page.evaluate(()=>window.actionFixture.externalPreferences({locale:"en",accent:"#123456"}));
    await page.waitForFunction(()=>document.documentElement.lang==="en");await open();
    const countBefore=await saves();
    await colour("Incoming bubble","#112233");await colour("Outgoing bubble","#aabbcc");
    await dialog().getByRole("combobox",{name:"Theme",exact:true}).selectOption("sakura");await waitPalette("sakura");
    assert.equal(await dialog().getByLabel("Incoming bubble",{exact:true}).inputValue(),"#112233");
    assert.equal(await dialog().getByLabel("Outgoing bubble",{exact:true}).inputValue(),"#aabbcc");
    assert.equal(await dialog().getByLabel("Accent colour",{exact:true}).inputValue(),"#123456");
    assert.equal(await saves(),countBefore,"previewing palette/bubble/accent never saves automatically");
    await dialog().getByLabel("Use default incoming bubble",{exact:true}).check();
    await dialog().getByLabel("Use default outgoing bubble",{exact:true}).check();
    for(const expected of palettes){
      const [id]=expected;await dialog().getByRole("combobox",{name:"Theme",exact:true}).selectOption(id);await waitPalette(id);
      assert.equal(await dialog().getByLabel("Accent colour",{exact:true}).inputValue(),"#123456","changing suggestions preserves the current custom RGB");
      assert.match(await dialog().locator('.preferences-accent-selection').textContent(),/Custom/);
      const neutral=withoutAccent(await tokens()),swatches=dialog().getByRole("group",{name:"Accent suggestions",exact:true}).getByRole("button");
      assert.equal(await swatches.count(),8);
      for(let index=0;index<8;++index){
        const swatch=swatches.nth(index);await swatch.focus();await page.keyboard.press(index%2===0?"Enter":"Space");
        assert.equal(await swatch.getAttribute('aria-pressed'),"true","keyboard selects a real labeled accent button");
        assert.equal(await dialog().locator('.preferences-swatch[aria-pressed=true]').count(),1);
        assert.deepEqual(withoutAccent(await tokens()),neutral,`${id}: preset cannot tint a neutral/bubble/metadata/avatar role`);
        const focus=await swatch.evaluate(element=>{const style=getComputedStyle(element);return {ink:style.outlineColor,fill:style.backgroundColor,width:parseFloat(style.outlineWidth),active:document.activeElement===element};});
        assert.ok(focus.active&&focus.width>=2&&contrast(focus.ink,focus.fill)>=4.5,"preset has readable actual keyboard focus");
      }
      for(const accent of ["#000000","#ffffff"]){await colour("Accent colour",accent);
        assert.deepEqual(withoutAccent(await tokens()),neutral);assert.equal(await dialog().locator('.preferences-swatch[aria-pressed=true]').count(),0);}
      await colour("Accent colour","#123456");await saveEnglish();
      const persisted=await page.evaluate(()=>window.actionFixture.preferences().preferences);
      assert.deepEqual(persisted,{
        theme:id,accent:"#123456",incomingBubble:null,outgoingBubble:null,locale:"en",streamerMode:Boolean(original.streamerMode),
        notifications:{enabled:true,reactions:true,sound:true,excludedAccounts:[]},
      });
      await button("Cancel").click();await actualColors(expected);assert.deepEqual(await scope(),before,"appearance save preserves current topic, real focus/session, native reads and all draft/job state");
      if(screenshotDir)await page.screenshot({path:join(screenshotDir,`palette-${id}-desktop.png`),fullPage:true});
      await open();assert.equal(await dialog().getByRole("combobox",{name:"Theme",exact:true}).inputValue(),id,"reopening reads the same saved ID without an alias");
    }
    await dialog().getByRole("combobox",{name:"Theme",exact:true}).selectOption("sakura");await waitPalette("sakura");
    await dialog().getByRole("button",{name:"Use palette accent",exact:true}).click();
    assert.equal(await dialog().getByLabel("Accent colour",{exact:true}).inputValue(),"#e0457b","native accent requires its separate explicit action");
    await button("Cancel").click();await waitPalette("amoled");
    assert.equal(await page.evaluate(()=>window.actionFixture.preferences().preferences.accent),"#123456","Cancel drops unsaved palette/native-accent preview");
    await page.emulateMedia({colorScheme:"light"});
    await open();
    const systemSelector=dialog().getByRole("combobox",{name:"Theme",exact:true});
    const beforeSystemSave=await saves();
    await systemSelector.selectOption({label:"Follow system theme"});await waitPalette("light");
    await actualColors(palettes[1]);
    assert.equal(await saves(),beforeSystemSave,"system preview does not save");
    if(screenshotDir)await page.screenshot({path:join(screenshotDir,"palette-system-settings-desktop.png"),fullPage:true});
    await saveEnglish();
    await button("Cancel").click();
    assert.equal(await page.evaluate(()=>window.actionFixture.preferences().preferences.theme),"system");
    const afterSystemSave=await saves();
    await page.emulateMedia({colorScheme:"dark"});await waitPalette("dark");
    await actualColors(palettes[0]);
    assert.equal(await saves(),afterSystemSave,"system theme updates without another save");
    assert.deepEqual(await scope(),before,"system theme keeps the current chat and drafts");
    await open();await dialog().getByRole("combobox",{name:"Language",exact:true}).selectOption("ru");
    await page.setViewportSize({width:375,height:667});
    const selector=dialog().getByRole("combobox",{name:"Тема оформления",exact:true});
    await selector.selectOption("rose_night");await waitPalette("rose_night");
    assert.equal(await selector.locator('option:checked').textContent(),"Розовая ночь");
    assert.equal(await dialog().getByRole("group",{name:"Готовые акценты",exact:true}).getByRole("button").count(),8);
    const ruSwatch=dialog().getByRole("button",{name:"Серо-синий",exact:true});await ruSwatch.focus();await page.keyboard.press("Enter");
    assert.equal(await ruSwatch.getAttribute('aria-pressed'),"true");
    assert.equal(await dialog().evaluate(element=>element.scrollWidth<=element.clientWidth+1&&element.getBoundingClientRect().bottom<=innerHeight),true);
    assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1),true);
    const save=dialog().getByRole("button",{name:"Сохранить настройки",exact:true});await save.scrollIntoViewIfNeeded();
    assert.equal(await save.evaluate(element=>{const box=element.getBoundingClientRect(),hit=document.elementFromPoint(box.x+box.width/2,box.y+box.height/2);return hit===element||element.contains(hit);}),true);
    if(screenshotDir)await page.screenshot({path:join(screenshotDir,"palette-russian-settings-375.png"),fullPage:true});
    await save.click();await dialog().getByText("Настройки сохранены.",{exact:true}).waitFor();await button("Отмена").click();
    await actualColors(palettes.find(value=>value[0]==="rose_night"));assert.deepEqual(await scope(),before);
    if(screenshotDir)await page.screenshot({path:join(screenshotDir,"palette-russian-topic-search-files-375.png"),fullPage:true});
  } finally {
    if(await dialog().count())await dialog().getByRole("button",{name:/^(Cancel|Отмена)$/,exact:true}).click();
    await page.evaluate(preferences=>window.actionFixture.externalPreferences(preferences),original);
    await page.emulateMedia({colorScheme:null});
    await page.setViewportSize({width:1280,height:900});await page.waitForFunction(locale=>document.documentElement.lang===locale,original.locale);
  }
  assert.deepEqual(await scope(),before);
}
