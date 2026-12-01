import assert from "node:assert/strict";
import test from "node:test";
import type { AccountSummary,ChatSummary,CoreClient,GroupSlowModeView,PluginSummary,ThreadKey } from "../src/core";
import { groupSlowModeAccess,groupSlowModeSession,slowModeChoices,validGroupSlowMode } from "../src/components/groups/groupSlowMode";
import { groupMetadataLedger,groupMetadataSession } from "../src/components/groups/groupMetadata";
import { flagSession } from "../src/components/chatFlags";
import { chatSettingsWork } from "../src/components/chatSettingsWork";
const thread:ThreadKey={accountId:"account",chatId:"group",topicId:null},choices=[0,5,10,30,60,300,900,3600];
const account:AccountSummary={accountId:thread.accountId,pluginId:"plugin",label:"Account",enabled:true,phase:"running",state:"connected",reconnecting:false};
const plugin:PluginSummary={pluginId:"plugin",name:"Fixture",brandColor:null,phase:"running",capabilities:{"chat.get":{},"group.slow_mode":{choices}},authMethods:[],settingsSchema:null};
const row:ChatSummary={thread,title:"Cached group",kind:"group",archived:false,pinned:false,muted:null,canPost:true,isForum:true,unreadCount:0,markedUnread:null,lastMessageAt:null,lastMessagePreview:null,lastMessageKind:null};
const access={read:true,set:true,choices},core=(methods:Partial<CoreClient>)=>methods as CoreClient;
const view=(patch:Partial<GroupSlowModeView>={}):GroupSlowModeView=>({thread:{...thread},context:"original-slow-proof",title:"Fresh <group> & title",seconds:0,choices:[...choices],canSet:true,...patch});
function session(client:CoreClient,target=thread){const value=groupSlowModeSession(client,target,()=>access);value.activate();return value;}
const action=(seconds:number,newIntent=false)=>({seconds,targetTitle:"Fresh <group> & title",newIntent});

test("slow mode gates on real methods and exact advertised eight choices, independently of group.edit",()=>{
  const client=core({readGroupSlowMode:async()=>view(),setGroupSlowMode:async()=>null});assert.deepEqual(groupSlowModeAccess(client,account,plugin,row),access);
  for(const cap of [true,false,{},null,{choices:choices.slice(1)},{choices:[...choices,5]},{choices:[0,5,10,30,60,300,900,true]},{choices:[0,5,10,30,60,300,900,7]}]){
    const result=groupSlowModeAccess(client,account,{...plugin,capabilities:{"chat.get":true,"group.slow_mode":cap} as PluginSummary["capabilities"]},row);
    assert.equal(result.read,true);assert.equal(result.set,false);assert.deepEqual(result.choices,[]);
  }
  for(const changed of [{...row,thread:{...thread,topicId:"topic"}},{...row,thread:{...thread,accountId:"foreign"}},{...row,thread:{...thread,chatId:"local:chat"}},{...row,kind:"private"},{...row,kind:"channel"}])assert.equal(groupSlowModeAccess(client,account,plugin,changed).read,false);
  for(const changed of [{...account,reconnecting:true},{...account,enabled:false},{...account,state:"disconnected"},{...account,pluginId:"other"}])assert.equal(groupSlowModeAccess(client,changed,plugin,row).read,false);
  assert.equal(slowModeChoices([...choices].reverse()),true);assert.equal(groupSlowModeAccess(core({}),account,plugin,row).read,false);
});
test("required direct DTO distinguishes null, off and an unlisted known interval without inventing selector choices",()=>{
  for(const seconds of [0,5,7,2147483647])assert.equal(validGroupSlowMode(view({seconds}),thread),true);
  assert.equal(validGroupSlowMode(view({seconds:null,context:null,canSet:false,choices:[]}),thread),true);
  assert.equal(validGroupSlowMode(view({seconds:0,context:null,canSet:false,choices:[]}),thread),true);
  for(const bad of [{...view(),seconds:undefined},{...view(),seconds:true},{...view(),seconds:-1},{...view(),seconds:2147483648},{...view(),seconds:0.5},{...view(),title:null},
    {...view(),context:null},{...view(),choices:[...choices,7]},{...view(),choices:[]},{...view(),thread:{...thread,topicId:"topic"}},{...view(),extra:"private"},
    {...view(),title:"\0"},{...view(),title:String.fromCharCode(0xd800)},{...view(),title:"x".repeat(32*1024+1)}])assert.equal(validGroupSlowMode(bad,thread),false);
});
test("explicit fresh read, literal target and exact advertised seconds; no mount read, noop, custom, optimism or automatic reread",async()=>{
  let reads=0;const writes:unknown[]=[],client=core({readGroupSlowMode:async()=>{++reads;return view({seconds:7});},setGroupSlowMode:async params=>{writes.push(params);return null;}}),state=session(client);
  assert.equal(reads,0);await state.read();assert.equal(state.snapshot().view?.seconds,7);assert.equal(state.canReview(7),false);assert.equal(state.canReview(5),true);
  await state.perform({...action(5),targetTitle:"Cached group"});assert.equal(writes.length,0);state.edit(5);await state.perform(action(5));
  assert.deepEqual(writes,[{thread,context:"original-slow-proof",seconds:5}]);assert.equal(reads,1);assert.equal(state.snapshot().stale,true);assert.equal(state.snapshot().view?.seconds,7);
  assert.equal(state.snapshot().receipts[0].targetLabel,"Fresh <group> & title");assert.equal(state.snapshot().receipts[0].seconds,5);assert.equal(state.snapshot().draft,5);
  await state.perform(action(0));assert.equal(writes.length,1);await state.read();await state.perform(action(0));assert.equal(writes.length,2);state.dispose();
});
test("failed/read-only/unknown observations revoke authority; capabilities and late lifecycle changes cannot rehydrate it",async()=>{
  let result:unknown=view();const client=core({readGroupSlowMode:async()=>result as GroupSlowModeView}),state=session(client);await state.read();assert.equal(state.canReview(5),true);
  result={...view(),seconds:true};await state.read();assert.equal(state.canReview(5),false);assert.equal(state.snapshot().stale,true);
  result=view({seconds:null,context:null,canSet:false});await state.read();assert.equal(state.snapshot().view?.seconds,null);assert.equal(state.canReview(0),false);state.dispose();
  let finish!:(value:GroupSlowModeView)=>void;const late=session(core({readGroupSlowMode:()=>new Promise(resolve=>{finish=resolve;})})),pending=late.read();late.invalidate(true);finish(view());await pending;assert.equal(late.snapshot().view,null);late.dispose();
});
test("actual slow attempt, original target/seconds and draft survive A-B-A/remount without duplicate pending admission",async()=>{
  let finish!:(value:null)=>void,reads=0,writes=0;const client=core({readGroupSlowMode:async()=>{++reads;return view();},setGroupSlowMode:()=>{++writes;return new Promise(resolve=>{finish=resolve;});}}),original=session(client);
  await original.read();original.edit(5);const pending=original.perform(action(5));original.dispose();
  const beta=session(client,{accountId:"other",chatId:"group",topicId:null}),returned=session(client);assert.equal(returned.snapshot().busy,true);assert.equal(returned.snapshot().draft,5);
  await returned.read();await returned.perform(action(10));assert.equal(reads,1);assert.equal(writes,1);assert.equal(returned.snapshot().receipts[0].seconds,5);
  finish(null);await pending;assert.equal(returned.snapshot().receipts[0].phase,"unknown");await returned.read();assert.equal(returned.snapshot().receipts[0].phase,"unknown");
  await returned.perform(action(10));assert.equal(writes,1);beta.dispose();returned.dispose();
});
test("an earlier unknown is retained after read and only a deliberate separately confirmed action can append a new receipt",async()=>{
  let writes=0;const client=core({readGroupSlowMode:async()=>view(),setGroupSlowMode:async()=>{if(++writes===1)throw {code:"unavailable",outcomeUnknown:true,retrySafe:false};return null;}}),state=session(client);
  await state.read();await state.perform(action(5));await state.read();assert.equal(state.unknown(),true);assert.equal(state.canSubmit(action(10)),false);await state.perform(action(10));assert.equal(writes,1);
  await state.perform(action(10,true));assert.equal(writes,2);assert.deepEqual(state.snapshot().receipts.map(receipt=>receipt.phase),["unknown","acknowledged"]);state.dispose();
});
test("metadata/slow/flag operations use one actual nonwaiting lane, invalidate siblings, preserve drafts and drain until actual settlement",async()=>{
  let finish!:(value:null)=>void;const client=core({readGroupSlowMode:async()=>view(),readGroupMetadata:async()=>({thread,context:"metadata",title:"Fresh",about:"About",kind:"supergroup",canEditTitle:true,canEditAbout:true}),
    refreshChatFlags:async()=>{throw {code:"unsupported"};},setGroupSlowMode:()=>new Promise(resolve=>{finish=resolve;})});
  const slow=session(client),metadata=groupMetadataSession(client,thread,"Cached",()=>({read:true,title:true,about:true}));metadata.activate();metadata.edit("about","Persistent about");await metadata.read();assert.equal(metadata.canReview("title","New"),true);
  await slow.read();assert.equal(metadata.snapshot().stale,true);const flags=flagSession(client,"plugin",thread,()=>({refresh:true,pinned:true,markedUnread:false,archived:false,muted:false,autoDeleteSeconds:false}));await flags.refresh();assert.equal(slow.snapshot().stale,true);
  await slow.read();const pending=slow.perform(action(5));assert.equal(metadata.snapshot().busy,true);await assert.rejects(chatSettingsWork(client).run(thread.accountId,async()=>null),{code:"conflict"});
  await metadata.read();assert.equal(metadata.snapshot().draft.about,"Persistent about");finish(null);await pending;assert.equal(metadata.snapshot().busy,false);slow.dispose();metadata.dispose();
});
test("combined 64 group receipts never evict pending/unknown and only evict definite outcomes",async()=>{
  let writes=0;const client=core({readGroupSlowMode:async()=>view(),setGroupSlowMode:async()=>{++writes;return null;}}),ledger=groupMetadataLedger(client);
  for(let index=0;index<64;++index)ledger.admit({thread:{accountId:"other",chatId:String(index),topicId:null},field:"title",value:"Exact",targetLabel:"Other group",phase:index===0?"pending":"unknown",notice:""});
  const state=session(client);await state.read();assert.equal(state.snapshot().capacityBlocked,true);assert.equal(state.canReview(5),false);await state.perform(action(5));assert.equal(writes,0);
  const protectedIds=ledger.receipts.slice(0,63).map(receipt=>receipt.id);ledger.receipts[63].phase="refused";await state.perform(action(5));assert.equal(writes,1);assert.equal(ledger.receipts.length,64);assert.deepEqual(ledger.receipts.slice(0,63).map(receipt=>receipt.id),protectedIds);assert.equal(ledger.receipts[0].phase,"pending");state.dispose();
});
test("malformed success remains unknown and definite refusals consume the original view",async()=>{
  for(const result of [{},true]){const state=session(core({readGroupSlowMode:async()=>view(),setGroupSlowMode:async()=>result as unknown as null}));await state.read();await state.perform(action(5));assert.equal(state.snapshot().receipts[0].phase,"unknown");assert.equal(state.canReview(10),false);state.dispose();}
  const state=session(core({readGroupSlowMode:async()=>view(),setGroupSlowMode:async()=>{throw {code:"unsupported"};}}));await state.read();await state.perform(action(5));assert.equal(state.snapshot().receipts[0].phase,"refused");assert.equal(state.canReview(10),false);state.dispose();
});
