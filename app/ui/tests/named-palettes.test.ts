import assert from "node:assert/strict";
import test from "node:test";
import { defaultPreferences,validPreferences } from "../src/preferences/model";
import { accentPresets,accentNames,namedPalettes,paletteMode,themeIds } from "../src/preferences/palettes";
import { contrast,themeTokens } from "../src/preferences/theme";
import { translate } from "../src/i18n";

const fills:Record<typeof themeIds[number],readonly string[]>={
  dark:["#20252a","#191d21","#292f35","#303c41"],light:["#ffffff","#f2f4f6","#ffffff","#e2eee8"],
  day:["#ffffff","#9bbe8f","#ffffff","#effdde"],day_blue:["#ffffff","#74b4e0","#ffffff","#def1fd"],
  sakura:["#fff8fb","#f3cddc","#ffffff","#ffe1ec"],sunrise:["#fffaf3","#f2cf9f","#ffffff","#ffe8c7"],
  lavender:["#faf8ff","#cfc0ee","#ffffff","#e7ddff"],night:["#17212b","#0e1621","#182533","#2b5278"],
  night_green:["#282e33","#18191d","#33393f","#2a2f33"],midnight_violet:["#1b1726","#120f1c","#241e33","#4b3a7d"],
  deep_forest:["#151d19","#0e1512","#1c2822","#285a42"],ocean:["#0f1c25","#09131a","#152631","#145877"],
  rose_night:["#1e1519","#150e11","#281c22","#662a45"],amoled:["#000000","#000000","#161616","#1f4270"],
};
// Frozen pre-ADR35 compatibility roles: these are not approximations of Day/Night.
const classic = {
  dark:{surface:"#20252a",text:"#e9edef",muted:"#abb3b8",border:"#343a40",canvas:"#191d21",rail:"#171b1e",selected:"#30383b",quiet:"#8e999e",
    "avatar-tone-0":"#3d4856","avatar-tone-0-ink":"#c2d4ed","avatar-tone-1":"#46414e","avatar-tone-1-ink":"#dbcae7","avatar-tone-2":"#4b423b","avatar-tone-2-ink":"#e5cbb7","avatar-tone-3":"#364a47","avatar-tone-3-ink":"#c0dfd5","avatar-tone-4":"#4c3e43","avatar-tone-4-ink":"#edccd6",
    "rail-active":"#22282c","rail-hover":"#2a3034","avatar-surface":"#30383d","avatar-border":"#424b50","thread-avatar-surface":"#292f35","control-bg":"#191d21","control-border":"#495058",overlay:"#0b0e12b8",shadow:"#00000066",
    "danger-bg":"#342a2a","danger-border":"#684848","danger-text":"#f3b2a6","warning-bg":"#342d2c","warning-border":"#51433f","warning-text":"#e4cbc2","success-text":"#9dd6b0","status-offline":"#899194","status-online":"#86be9e","bubble-in":"#292f35","bubble-out":"#303c41"},
  light:{surface:"#ffffff",text:"#172126",muted:"#4e5e67",border:"#cbd3d8",canvas:"#f2f4f6",rail:"#e9edf0",selected:"#e3e9ed",quiet:"#5d6d76",
    "avatar-tone-0":"#dbe6f2","avatar-tone-0-ink":"#263e5d","avatar-tone-1":"#e9e0ef","avatar-tone-1-ink":"#513a62","avatar-tone-2":"#eee1d5","avatar-tone-2-ink":"#5f432e","avatar-tone-3":"#dcece6","avatar-tone-3-ink":"#295448","avatar-tone-4":"#efdde4","avatar-tone-4-ink":"#63364a",
    "rail-active":"#dce3e8","rail-hover":"#e0e7ec","avatar-surface":"#dbe3e8","avatar-border":"#aab9c3","thread-avatar-surface":"#e3e8ed","control-bg":"#f7f9fa","control-border":"#9aa9b3",overlay:"#17212b80",shadow:"#17212b33",
    "danger-bg":"#ffedeb","danger-border":"#c08078","danger-text":"#8b291f","warning-bg":"#fff2dd","warning-border":"#b89251","warning-text":"#6b4918","success-text":"#256540","status-offline":"#6d7b82","status-online":"#347249","bubble-in":"#ffffff","bubble-out":"#e2eee8"},
};
test("classic dark/light preserve every preexisting base token exactly",()=>{
  for(const theme of ["dark","light"] as const){const tokens=themeTokens({...defaultPreferences,theme});
    for(const [key,value] of Object.entries(classic[theme]))assert.equal(tokens[key],value,`${theme} compatibility ${key}`);
  }
});
test("fixed palette IDs and system retain five-field validation and canonical identity",()=>{
  assert.equal(themeIds.length,14);assert.equal(new Set(themeIds).size,14);
  for(const theme of themeIds)assert.equal(validPreferences({...defaultPreferences,theme}),true,theme);
  assert.equal(validPreferences({...defaultPreferences,theme:"system"}),true);
  for(const theme of ["auto","Night","night-green","lagoon","ember","url(secret)","",null,3])assert.equal(validPreferences({...defaultPreferences,theme}),false);
  assert.equal(validPreferences({...defaultPreferences,palette:"night"}),false);
  assert.notDeepEqual(themeTokens({...defaultPreferences,theme:"dark"}),themeTokens({...defaultPreferences,theme:"night"}));
  assert.notDeepEqual(themeTokens({...defaultPreferences,theme:"light"}),themeTokens({...defaultPreferences,theme:"day"}));
});
test("all complete maps preserve exact source fills and supply legible real control/canvas/bubble inks",()=>{
  const keys=Object.keys(themeTokens(defaultPreferences)).sort();
  for(const theme of themeIds){
    const tokens=themeTokens({...defaultPreferences,theme});assert.deepEqual(Object.keys(tokens).sort(),keys);
    assert.deepEqual([tokens.surface,tokens.canvas,tokens["bubble-in"],tokens["bubble-out"]],fills[theme],theme);
    for(const fill of [tokens.surface,tokens.canvas,tokens.selected,tokens["control-bg"]]){
      assert.ok(contrast(fill,tokens.text)>=4.5,`${theme} text on ${fill}`);
      assert.ok(contrast(fill,tokens.muted)>=4.5,`${theme} muted text on ${fill}`);
      assert.ok(contrast(fill,tokens["accent-text"])>=4.5,`${theme} focus on ${fill}`);
    }
    for(const direction of ["in","out"]){const fill=tokens[`bubble-${direction}`];
      for(const role of ["ink","muted","accent"])assert.ok(contrast(fill,tokens[`bubble-${direction}-${role}`])>=4.5,`${theme} ${direction} ${role}`);
    }
    for(let index=0;index<5;++index)assert.ok(contrast(tokens[`avatar-tone-${index}`],tokens[`avatar-tone-${index}-ink`])>=4.5);
    if(theme!=="dark"&&theme!=="light"){
      const source=namedPalettes[theme];assert.equal(tokens.rail,source.surface);
      for(const key of ["selected","rail-active","control-bg","thread-avatar-surface"])assert.equal(tokens[key],source.selected);
      for(const fill of [tokens.surface,tokens.selected])assert.ok(contrast(tokens["control-border"],fill)>=3);
      assert.equal(paletteMode(theme),source.mode);
      assert.ok(translate("ru",source.label).length>0);assert.equal(translate("en",source.label),source.label);
    }
  }
});
test("all eight presets and custom black/white change only the five accent roles for every palette",()=>{
  const accents=new Set(["accent","accent-ink","accent-text","bubble-in-accent","bubble-out-accent"]);
  for(const theme of themeIds){
    const baseline=themeTokens({...defaultPreferences,theme}),presets=accentPresets(theme);
    assert.equal(presets.length,8);assert.equal(new Set(presets).size,8);
    for(const accent of [...presets,"#000000","#ffffff"]){const tokens=themeTokens({...defaultPreferences,theme,accent});
      for(const key of Object.keys(baseline))if(!accents.has(key))assert.equal(tokens[key],baseline[key],`${theme}/${accent} cannot change ${key}`);
      assert.equal(tokens.accent,accent);assert.ok(contrast(accent,tokens["accent-ink"])>=4.5);
      for(const key of ["surface","canvas","rail","selected","control-bg"])assert.ok(contrast(tokens[key],tokens["accent-text"])>=4.5);
      for(const direction of ["in","out"])assert.ok(contrast(tokens[`bubble-${direction}`],tokens[`bubble-${direction}-accent`])>=4.5);
    }
  }
  assert.deepEqual(accentNames,["Blue","Green","Pink","Orange","Purple","Red","Slate","Yellow"]);
  assert.deepEqual(accentPresets("day"),["#45bce7","#52b440","#d46c99","#df8a49","#9978c8","#c55245","#687b98","#dea922"]);
  assert.deepEqual(accentPresets("night"),["#58bfe8","#466f42","#aa6084","#a46d3c","#917bbd","#ab5149","#697b97","#9b834b"]);
  assert.deepEqual(accentPresets("ocean"),["#60a8e7","#4e9c57","#ca7896","#cc925c","#a58ed2","#d27570","#7b8799","#cbac67"]);
});
test("each black/white bubble override changes only its own roles across all palettes",()=>{
  for(const theme of themeIds)for(const direction of ["in","out"] as const)for(const fill of ["#000000","#ffffff"]){
    const base=themeTokens({...defaultPreferences,theme});
    const next=themeTokens({...defaultPreferences,theme,...(direction==="in"?{incomingBubble:fill}:{outgoingBubble:fill})});
    for(const key of Object.keys(base))if(!key.startsWith(`bubble-${direction}`))assert.equal(next[key],base[key],`${theme}: ${key}`);
    assert.equal(next[`bubble-${direction}`],fill);
    for(const role of ["ink","muted","accent"])assert.ok(contrast(fill,next[`bubble-${direction}-${role}`])>=4.5);
    for(let tone=0;tone<5;++tone)assert.ok(contrast(fill,next[`bubble-${direction}-quote-${tone}`])>=4.5);
  }
});
