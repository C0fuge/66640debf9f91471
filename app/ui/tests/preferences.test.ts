import assert from "node:assert/strict";
import test from "node:test";
import type { CoreChange,CoreClient,PreferencesView } from "../src/core";
import { defaultAutoDownloadPreferences,defaultNotificationChatKinds,defaultPreferences,defaultPreferencesView,defaultQuietHours,defaultTrayPreferences,samePreferences,validPreferences,validPreferencesView } from "../src/preferences/model";
import { defaultChatAppearance } from "../src/preferences/appearance";
import { PreferencesStore } from "../src/preferences/store";
import { contrast,themeTokens } from "../src/preferences/theme";
import { renderAppNotice } from "../src/i18n";
import { isChange } from "../src/core/adapters/client";
const tick=async()=>{for(let index=0;index<30;++index)await Promise.resolve();};
function fixture(){
  let view=defaultPreferencesView(),mode:"normal"|"conflict"|"lost"="normal";const listeners=new Set<(event:CoreChange)=>void>();const saves:unknown[]=[];
  const publish=()=>listeners.forEach(listener=>listener({kind:"preferences"}));
  const client={subscribe:async(listener:(event:CoreChange)=>void)=>{listeners.add(listener);return()=>{listeners.delete(listener);};},
    getAppPreferences:async()=>structuredClone(view),saveAppPreferences:async (params:Parameters<CoreClient["saveAppPreferences"]>[0])=>{
      saves.push(structuredClone(params));
      if(mode==="conflict"){mode="normal";view={revision:String(BigInt(view.revision)+1n),preferences:{...view.preferences,accent:"#aabbcc"}};publish();throw {code:"conflict"};}
      assert.equal(params.expectedRevision,view.revision);view={revision:String(BigInt(view.revision)+1n),preferences:structuredClone(params.preferences)};publish();
      if(mode==="lost"){mode="normal";throw {code:"unavailable"};}return structuredClone(view);
    }} as unknown as CoreClient;
  return {client,saves,get:()=>view,set:(next:PreferencesView)=>{view=next;publish();},mode:(next:typeof mode)=>{mode=next;},
    reset:(next?:PreferencesView)=>{if(next)view=next;listeners.forEach(listener=>listener({kind:"reset"}));}};
}
test("preferences reject arbitrary fields, unnormalized RGB, malformed enums/revisions and preserve full u64",()=>{
  assert.equal(validPreferencesView(defaultPreferencesView()),true);assert.equal(isChange({kind:"preferences"}),true);
  assert.equal(validPreferencesView({...defaultPreferencesView(),revision:"18446744073709551615"}),true);
  for(const bad of [{...defaultPreferences,css:"url(secret)"},{...defaultPreferences,accent:"#ABCDEF"},{...defaultPreferences,incomingBubble:"red"},
    {...defaultPreferences,locale:"unknown"},{...defaultPreferences,theme:undefined}])assert.equal(validPreferences(bad),false);
  for(const bad of [{...defaultPreferencesView(),revision:"01"},{...defaultPreferencesView(),revision:"18446744073709551616"},
    {...defaultPreferencesView(),version:2}])assert.equal(validPreferencesView(bad),false);
});
test("chat appearance snapshots remain backward compatible, bounded, and revisioned", async () => {
  const appearance = {...defaultChatAppearance, avatarShape:"square", bubbleRadius:0, messageTextSize:24, bubbleWidth:55,
    animationDuration:0, compactChatList:true, chatBackground:"dots"} as const;
  assert.equal(samePreferences(defaultPreferences, {...defaultPreferences, appearance:defaultChatAppearance}), true);
  assert.equal(validPreferences({...defaultPreferences, appearance}), true);
  for (const bad of [null, {...appearance,bubbleRadius:29}, {...appearance,animationDuration:50.5},
    {...appearance,chatBackground:"url(notes)"}, {...appearance,external:true}]) {
    assert.equal(validPreferences({...defaultPreferences, appearance:bad}), false);
  }
  const f = fixture(), store = new PreferencesStore(f.client), stop = store.connect();
  await tick();
  store.open();
  store.edit({appearance});
  assert.equal(store.canSave(), true);
  store.cancel();
  assert.equal(store.snapshot().draft.appearance, undefined);
  await tick();
  store.open();
  store.edit({appearance});
  await store.save();
  await tick();
  assert.deepEqual(store.snapshot().committed?.preferences.appearance, appearance);
  store.defaults();
  assert.deepEqual(store.snapshot().draft.appearance, defaultChatAppearance);
  stop();
});
test("read defaults never save; Cancel restores latest committed document rather than opening snapshot",async()=>{
  const f=fixture(),store=new PreferencesStore(f.client),stop=store.connect();await tick();assert.equal(store.snapshot().ready,true);assert.equal(f.saves.length,0);
  store.open();store.edit({accent:"#000000"});f.set({revision:"1",preferences:{...defaultPreferences,theme:"light",accent:"#ffffff"}});await tick();
  assert.equal(store.snapshot().draft.accent,"#000000");assert.equal(store.snapshot().needsReview,true);store.cancel();
  assert.equal(store.snapshot().draft.theme,"light");assert.equal(store.snapshot().draft.accent,"#ffffff");assert.equal(f.saves.length,0);stop();
});
test("restore defaults sends explicit notification opt-outs when committed policy has overrides",async()=>{
  const f=fixture(),store=new PreferencesStore(f.client),stop=store.connect();
  const chatKinds={privateChats:false,groups:true,channels:false};
  const prior={...defaultPreferences.notifications,mentionMuted:true,quietHours:{enabled:true,start:"23:45",end:"06:10"},chatKinds};
  assert.equal(samePreferences(defaultPreferences,{...defaultPreferences,notifications:{...defaultPreferences.notifications,chatKinds:defaultNotificationChatKinds}}),true);
  assert.equal(validPreferences({...defaultPreferences,notifications:prior}),true);
  for(const invalid of [null,{privateChats:false,groups:true},{...chatKinds,channels:"false"},{...chatKinds,unknown:true}]){
    assert.equal(validPreferences({...defaultPreferences,notifications:{...prior,chatKinds:invalid}}),false);
  }
  f.set({revision:"7",preferences:{...defaultPreferences,notifications:prior}});
  await tick();store.open();store.defaults();
  assert.equal(store.canSave(),true);
  await store.save();await tick();
  assert.deepEqual(f.saves,[{expectedRevision:"7",preferences:{...defaultPreferences,
    notifications:{...defaultPreferences.notifications,quietHours:defaultQuietHours,mentionMuted:false,chatKinds:defaultNotificationChatKinds}}}]);
  assert.equal(store.canSave(),false);
  stop();
});
test("automatic read is off for omitted snapshots and changes only after revisioned save", async () => {
  assert.equal(samePreferences(defaultPreferences, { ...defaultPreferences, markReadOnOpen: false }), true);
  assert.equal(validPreferences({ ...defaultPreferences, markReadOnOpen: true }), true);
  assert.equal(validPreferences({ ...defaultPreferences, markReadOnOpen: null }), false);
  assert.equal(validPreferences({ ...defaultPreferences, markReadOnOpen: "true" }), false);
  const f = fixture(), store = new PreferencesStore(f.client), stop = store.connect();
  await tick();
  store.open();
  store.edit({ markReadOnOpen: true });
  assert.equal(store.snapshot().committed?.preferences.markReadOnOpen, undefined);
  store.cancel();
  await tick();
  assert.equal(store.snapshot().draft.markReadOnOpen, undefined);
  store.open();
  store.edit({ markReadOnOpen: true });
  await store.save();
  assert.equal(store.snapshot().committed?.preferences.markReadOnOpen, true);
  store.defaults();
  assert.equal(store.snapshot().draft.markReadOnOpen, false);
  assert.equal(store.snapshot().committed?.preferences.markReadOnOpen, true);
  stop();
});
test("download cache cap defaults to 512 MiB and persists an explicit unlimited value", async () => {
  assert.equal(samePreferences(defaultPreferences, { ...defaultPreferences, mediaCacheMiB: 512 }), true);
  assert.equal(validPreferences({ ...defaultPreferences, mediaCacheMiB: 0 }), true);
  for (const invalid of [-1, 0.5, 100_001, "512", null, undefined]) {
    assert.equal(validPreferences({ ...defaultPreferences, mediaCacheMiB: invalid }), false);
  }
  const f = fixture(), store = new PreferencesStore(f.client), stop = store.connect();
  await tick();
  store.open();
  store.edit({ mediaCacheMiB: 0 });
  await store.save();
  assert.deepEqual(f.saves[0], { expectedRevision: "0", preferences: { ...defaultPreferences, mediaCacheMiB: 0 } });
  store.defaults();
  assert.equal(store.snapshot().draft.mediaCacheMiB, 512);
  assert.equal(store.snapshot().committed?.preferences.mediaCacheMiB, 0);
  stop();
});

test("auto-download limits are strict optional preferences and reset to zero", async () => {
  const defaults = defaultAutoDownloadPreferences;
  const limits = { ...defaults, privateChats: { ...defaults.privateChats, photos: 1 }, channels: { ...defaults.channels, audio: 4000 } };
  assert.equal(samePreferences(defaultPreferences, { ...defaultPreferences, autoDownload: defaults }), true);
  assert.equal(validPreferences({ ...defaultPreferences, autoDownload: limits }), true);
  for (const invalid of [null, undefined, { privateChats: defaults.privateChats }, { ...defaults, other: defaults.groups },
    { ...defaults, groups: { photos: 0, videos: 0, files: 0 } }, { ...defaults, groups: { ...defaults.groups, stickers: 0 } },
    ...[-1, 0.5, 4001, "10", null].map(audio => ({ ...defaults, channels: { ...defaults.channels, audio } }))]) {
    assert.equal(validPreferences({ ...defaultPreferences, autoDownload: invalid }), false);
  }

  const f = fixture(), store = new PreferencesStore(f.client), stop = store.connect();
  await tick();
  store.open();
  assert.equal(store.canSave(), false);
  store.edit({ autoDownload: limits });
  store.cancel();
  await tick();
  assert.equal(store.snapshot().draft.autoDownload, undefined);
  assert.equal(f.saves.length, 0);
  store.open();
  store.edit({ autoDownload: limits });
  await store.save();
  await tick();
  assert.deepEqual(f.saves[0], { expectedRevision: "0", preferences: { ...defaultPreferences, autoDownload: limits } });
  store.edit({ accent: "#112233" });
  await store.save();
  assert.deepEqual(f.get().preferences.autoDownload, limits);
  store.defaults();
  await store.save();
  assert.deepEqual(f.get().preferences.autoDownload, defaults);
  stop();
});
test("local activity is opted in by saving and can be turned off by restoring defaults", async () => {
  const f = fixture(), store = new PreferencesStore(f.client), stop = store.connect();
  await tick();
  assert.equal(samePreferences(defaultPreferences, { ...defaultPreferences, trackLastSeen: false }), true);
  assert.equal(validPreferences({ ...defaultPreferences, trackLastSeen: null }), false);
  store.open();
  store.edit({ trackLastSeen: true });
  assert.equal(store.snapshot().committed?.preferences.trackLastSeen, undefined);
  await store.save();
  assert.equal(store.snapshot().committed?.preferences.trackLastSeen, true);
  store.defaults();
  await store.save();
  assert.equal(store.snapshot().committed?.preferences.trackLastSeen, false);
  stop();
});
test("tray options are committed together, cancelled, and reset to the legacy defaults", async () => {
  const tray = { closeToTray: false, startHidden: true, escapeToTray: true, unreadBadge: false, countMuted: true };
  for (const invalid of [null, { escapeToTray: true }, { ...tray, countMuted: "true" }, { ...tray, icon: true }]) {
    assert.equal(validPreferences({ ...defaultPreferences, tray: invalid }), false);
  }
  assert.equal(samePreferences(defaultPreferences, { ...defaultPreferences, tray: defaultTrayPreferences }), true);
  assert.equal(samePreferences(defaultPreferences, { ...defaultPreferences, tray }), false);

  const f = fixture(), store = new PreferencesStore(f.client), stop = store.connect();
  await tick();
  store.open();
  store.edit({ tray });
  assert.equal(store.snapshot().committed?.preferences.tray, undefined);
  store.cancel();
  await tick();
  assert.equal(store.snapshot().draft.tray, undefined);
  assert.equal(f.saves.length, 0);

  store.open();
  store.edit({ tray });
  await store.save();
  await tick();
  assert.deepEqual(store.snapshot().committed?.preferences.tray, tray);
  store.defaults();
  await store.save();
  await tick();
  assert.deepEqual(store.snapshot().committed?.preferences.tray, defaultTrayPreferences);
  stop();
});
test("streamer shortcut saves once outside settings and the settings preview can be cancelled",async()=>{
  assert.equal(validPreferences({...defaultPreferences,streamerMode:null}),false);
  assert.equal(samePreferences(defaultPreferences,{...defaultPreferences,streamerMode:false}),true);
  const f=fixture(),store=new PreferencesStore(f.client),stop=store.connect();
  await tick();
  store.toggleStreamer();
  store.toggleStreamer();
  await tick();
  assert.equal(f.saves.length,1);
  assert.equal(store.snapshot().committed?.preferences.streamerMode,true);
  store.open();
  store.defaults();
  store.toggleStreamer();
  assert.equal(store.snapshot().draft.streamerMode,false);
  store.cancel();
  await tick();
  assert.equal(store.snapshot().draft.streamerMode,true);
  store.toggleStreamer();
  await tick();
  assert.equal(f.saves.length,2);
  assert.equal(store.snapshot().committed?.preferences.streamerMode,false);
  stop();
});
test("CAS save has exact decimal revision and accepts own commit event before reply",async()=>{
  const f=fixture();f.set({revision:"9007199254740993",preferences:{...defaultPreferences}});
  const store=new PreferencesStore(f.client),stop=store.connect();await tick();store.open();store.edit({accent:"#000000"});await store.save();await tick();
  assert.deepEqual(f.saves,[{expectedRevision:"9007199254740993",preferences:{...defaultPreferences,accent:"#000000"}}]);
  assert.equal(store.snapshot().committed?.revision,"9007199254740994");assert.equal(store.snapshot().needsReview,false);assert.equal(store.canSave(),false);stop();
});
test("a concurrent conflict retains draft and requires acknowledged reread before explicit save",async()=>{
  const f=fixture(),store=new PreferencesStore(f.client),stop=store.connect();await tick();store.open();store.edit({accent:"#000000"});f.mode("conflict");
  await store.save();await tick();assert.equal(store.snapshot().draft.accent,"#000000");assert.equal(store.canSave(),false);assert.equal(f.saves.length,1);
  store.reread();await tick();assert.equal(store.canSave(),true);await store.save();await tick();assert.equal(f.saves.length,2);assert.equal(f.get().preferences.accent,"#000000");stop();
});
test("a lost committed save response rereads actual value without optimistic success or replay",async()=>{
  const f=fixture(),store=new PreferencesStore(f.client),stop=store.connect();await tick();store.open();store.edit({theme:"light"});f.mode("lost");await store.save();await tick();
  assert.equal(f.saves.length,1);assert.equal(store.snapshot().committed?.preferences.theme,"light");assert.equal(store.snapshot().needsReview,true);assert.equal(store.canSave(),false);
  assert.notEqual(store.snapshot().notice,"Preferences saved.");store.reread();await tick();assert.equal(store.canSave(),false);store.cancel();assert.equal(store.snapshot().draft.theme,"light");stop();
});
test("named palette edit preserves custom accent/bubbles and uses the same exact five-field CAS save",async()=>{
  const f=fixture(),original={...defaultPreferences,theme:"night" as const,accent:"#123456",incomingBubble:"#112233",outgoingBubble:"#aabbcc"};
  f.set({revision:"9007199254740993",preferences:original});const store=new PreferencesStore(f.client),stop=store.connect();await tick();
  store.open();store.edit({theme:"sakura"});assert.deepEqual(store.snapshot().draft,{...original,theme:"sakura"});assert.equal(f.saves.length,0);
  store.cancel();assert.deepEqual(store.snapshot().draft,original);await tick();store.open();store.edit({theme:"amoled"});await store.save();await tick();
  assert.deepEqual(f.saves,[{expectedRevision:"9007199254740993",preferences:{...original,theme:"amoled"}}]);
  assert.equal(store.snapshot().committed?.revision,"9007199254740994");stop();
});
test("a delayed old read cannot replace a newer commit, and corrupt authoritative data disables Save",async()=>{
  const f=fixture();let release!:(view:PreferencesView)=>void,calls=0;
  const client={...f.client,getAppPreferences:()=>++calls===1?new Promise<PreferencesView>(resolve=>{release=resolve;}):Promise.resolve(structuredClone(f.get()))};
  const store=new PreferencesStore(client),stop=store.connect();await tick();store.open();store.edit({accent:"#000000"});
  f.set({revision:"1",preferences:{...defaultPreferences,theme:"light"}});release(defaultPreferencesView());await tick();
  assert.equal(store.snapshot().committed?.revision,"1");assert.equal(store.snapshot().draft.accent,"#000000");assert.equal(store.canSave(),false);stop();
  const invalid=new PreferencesStore({...f.client,getAppPreferences:async()=>({...defaultPreferencesView(),version:2}) as unknown as PreferencesView});
  const close=invalid.connect();await tick();invalid.open();invalid.edit({theme:"light"});assert.equal(invalid.snapshot().ready,false);assert.equal(invalid.canSave(),false);close();
});
test("preferences watch must settle before reads; late disposed setup and rejected watches admit no read",async()=>{
  let release!:(stop:()=>void)=>void,calls=0,stops=0;
  const client={subscribe:()=>new Promise<()=>void>(resolve=>{release=resolve;}),getAppPreferences:async()=>{++calls;return defaultPreferencesView();}} as unknown as CoreClient;
  const store=new PreferencesStore(client),stop=store.connect();store.open();store.reread();assert.equal(calls,0);stop();release(()=>{++stops;});await tick();assert.equal(calls,0);assert.equal(stops,1);
  const failed=new PreferencesStore({...client,subscribe:async()=>{throw Error("private details");}});const close=failed.connect();await tick();failed.open();assert.equal(calls,0);assert.equal(failed.canSave(),false);close();
});
test("complete theme maps keep neutral fills/bubbles independent of accent and derive readable ink",()=>{
  for(const theme of ["dark","light"] as const){
    const base=themeTokens({...defaultPreferences,theme});
    for(const accent of ["#000000","#ffffff","#9dd6c4"]){const next=themeTokens({...defaultPreferences,theme,accent});
      for(const key of Object.keys(base))if(!key.startsWith("accent")&&!key.endsWith("-accent"))assert.equal(next[key],base[key],`${theme} neutral ${key} remains independent of accent`);
      assert.ok(contrast(next.accent,next["accent-ink"])>=4.5);assert.ok(contrast(next.surface,next["accent-text"])>=4.5);
    }
    for(const fill of ["#000000","#ffffff"]){const next=themeTokens({...defaultPreferences,theme,incomingBubble:fill});
      for(const key of Object.keys(base))if(!key.startsWith("bubble-in"))assert.equal(next[key],base[key],`incoming override cannot change ${key}`);
      assert.ok(contrast(next["bubble-in"],next["bubble-in-ink"])>=4.5);assert.ok(contrast(next["bubble-in"],next["bubble-in-muted"])>=4.5);
    }
    assert.ok(contrast(base["control-bg"],base.text)>=4.5);assert.ok(contrast(base.surface,base.muted)>=4.5);
    for(let index=0;index<5;++index)assert.ok(contrast(base[`avatar-tone-${index}`],base[`avatar-tone-${index}-ink`])>=4.5);
  }
});
test("existing controlled notices change display language without translating native content",()=>{
  const notice="Preferences changed elsewhere. Reread latest before saving.";
  assert.notEqual(renderAppNotice("ru",notice),notice);assert.equal(renderAppNotice("en",notice),notice);
  assert.equal(renderAppNotice("ru","Literal <native bio> & user text"),"Literal <native bio> & user text");
});

test("transport reset rereads authoritative preferences before allowing another save",async()=>{
  const f=fixture();let reads=0;const client={...f.client,getAppPreferences:async()=>{++reads;return f.client.getAppPreferences({});}};
  const store=new PreferencesStore(client),stop=store.connect();await tick();store.open();store.edit({accent:"#000000"});assert.equal(store.canSave(),true);
  f.reset();assert.equal(store.canSave(),false);await tick();assert.equal(reads,2);assert.equal(store.canSave(),false);
  assert.equal(store.snapshot().draft.accent,"#000000");assert.equal(store.snapshot().needsReview,true);
  store.reread();await tick();assert.equal(store.canSave(),true);assert.equal(f.saves.length,0);stop();
});
test("reset accepts a new authority's lower or equal different revision while preserving draft for explicit review",async()=>{
  for(const revision of ["0","7"]){
    const f=fixture(),old={revision:"7",preferences:{...defaultPreferences,theme:"light" as const}};
    f.set(old);const store=new PreferencesStore(f.client),stop=store.connect();await tick();store.open();store.edit({locale:"ru"});
    const draft=structuredClone(store.snapshot().draft),next={revision,preferences:{...defaultPreferences,accent:"#112233"}};
    f.reset(next);assert.equal(store.snapshot().ready,false);assert.deepEqual(store.snapshot().committed,old);
    assert.deepEqual(store.snapshot().draft,draft);await tick();assert.deepEqual(store.snapshot().committed,next);
    assert.deepEqual(store.snapshot().draft,draft);assert.equal(store.snapshot().needsReview,true);assert.equal(store.canSave(),false);
    store.reread();await tick();assert.equal(store.snapshot().baseRevision,revision);assert.equal(store.canSave(),true);
    store.cancel();assert.deepEqual(store.snapshot().draft,next.preferences);assert.equal(f.saves.length,0);stop();
  }
});
test("reset replaces a clean visible snapshot only after its new authoritative read",async()=>{
  const f=fixture();f.set({revision:"9",preferences:{...defaultPreferences,theme:"light"}});
  const store=new PreferencesStore(f.client),stop=store.connect();await tick();store.open();
  f.reset();await tick();assert.equal(store.snapshot().ready,true);assert.equal(store.snapshot().needsReview,false);
  const next=defaultPreferencesView();f.reset(next);assert.equal(store.snapshot().draft.theme,"light");await tick();
  assert.deepEqual(store.snapshot().committed,next);assert.deepEqual(store.snapshot().draft,next.preferences);
  assert.equal(store.snapshot().baseRevision,"0");assert.equal(store.canSave(),false);assert.equal(f.saves.length,0);stop();
});
test("ordinary preferences events retain revision ordering and cannot replace equal revisions with different values",async()=>{
  const f=fixture(),current={revision:"7",preferences:{...defaultPreferences,theme:"light" as const}};f.set(current);
  const store=new PreferencesStore(f.client),stop=store.connect();await tick();store.open();store.edit({locale:"ru"});
  f.set(defaultPreferencesView());await tick();assert.deepEqual(store.snapshot().committed,current);assert.equal(store.canSave(),false);
  f.set({revision:"7",preferences:{...defaultPreferences}});await tick();assert.deepEqual(store.snapshot().committed,current);
  assert.equal(store.snapshot().ready,false);assert.equal(store.canSave(),false);assert.equal(f.saves.length,0);stop();
});
test("held old-authority reads and pending acknowledgments cannot cross reset",async()=>{
  const f=fixture();f.set({revision:"7",preferences:{...defaultPreferences,theme:"light"}});
  let release!:(value:PreferencesView)=>void,calls=0;
  const client={...f.client,getAppPreferences:()=>++calls===2?new Promise<PreferencesView>(resolve=>{release=resolve;}):Promise.resolve(structuredClone(f.get()))};
  const store=new PreferencesStore(client),stop=store.connect();await tick();store.open();store.edit({locale:"ru"});
  store.reread();await tick();f.reset(defaultPreferencesView());release({revision:"8",preferences:{...defaultPreferences,accent:"#112233"}});await tick();
  assert.deepEqual(store.snapshot().committed,defaultPreferencesView());assert.equal(store.snapshot().draft.locale,"ru");
  assert.equal(store.snapshot().needsReview,true);assert.equal(store.canSave(),false);assert.equal(calls,3);
  store.reread();await tick();assert.equal(store.canSave(),true);assert.equal(f.saves.length,0);stop();
});
test("held old-authority save success or failure cannot update the new authority or finish its save",async()=>{
  for(const outcome of ["success","failure"] as const){
    const f=fixture();f.set({revision:"7",preferences:{...defaultPreferences}});
    const calls:Parameters<CoreClient["saveAppPreferences"]>[0][]=[];
    let releaseOld!:(value:PreferencesView)=>void,rejectOld!:(cause:unknown)=>void,releaseNew!:(value:PreferencesView)=>void;
    const client={...f.client,saveAppPreferences:(params:Parameters<CoreClient["saveAppPreferences"]>[0])=>{
      calls.push(structuredClone(params));return calls.length===1?new Promise<PreferencesView>((resolve,reject)=>{releaseOld=resolve;rejectOld=reject;}):new Promise<PreferencesView>(resolve=>{releaseNew=resolve;});
    }};
    const store=new PreferencesStore(client),stop=store.connect();await tick();store.open();store.edit({locale:"ru"});const oldSave=store.save();
    const draft=structuredClone(store.snapshot().draft);assert.equal(store.snapshot().saving,true);
    f.reset(defaultPreferencesView());await tick();assert.equal(store.snapshot().saving,false);assert.deepEqual(store.snapshot().draft,draft);
    assert.deepEqual(store.snapshot().committed,defaultPreferencesView());assert.equal(store.canSave(),false);assert.equal(calls.length,1);
    store.reread();await tick();assert.equal(store.canSave(),true);const newSave=store.save();assert.equal(store.snapshot().saving,true);
    const pending=store.snapshot();if(outcome==="success")releaseOld({revision:"8",preferences:draft});else rejectOld({code:"conflict"});
    await oldSave;await tick();assert.deepEqual(store.snapshot(),pending);assert.equal(store.snapshot().saving,true);assert.equal(calls.length,2);
    releaseNew({revision:"1",preferences:draft});await newSave;await tick();assert.equal(store.snapshot().committed?.revision,"1");
    assert.equal(store.snapshot().saving,false);assert.equal(store.snapshot().notice,"Preferences saved.");
    assert.deepEqual(calls.map(call=>call.expectedRevision),["7","0"]);stop();
  }
});
