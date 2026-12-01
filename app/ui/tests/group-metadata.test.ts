import assert from "node:assert/strict";
import test from "node:test";
import type { AccountSummary,ChatSummary,CoreClient,GroupMetadataView,PluginSummary,ThreadKey } from "../src/core";
import { groupMetadataAccess,groupMetadataLedger,groupMetadataSession,groupMetadataText,validGroupMetadata } from "../src/components/groups/groupMetadata";
import { flagSession } from "../src/components/chatFlags";
import { chatSettingsWork } from "../src/components/chatSettingsWork";
const thread:ThreadKey={accountId:"account",chatId:"group",topicId:null};
const account:AccountSummary={accountId:thread.accountId,pluginId:"plugin",label:"Account",enabled:true,phase:"running",state:"connected",reconnecting:false};
const plugin:PluginSummary={pluginId:"plugin",name:"Fixture",brandColor:null,phase:"running",capabilities:{"chat.get":{},"group.edit":true},authMethods:[],settingsSchema:null};
const row:ChatSummary={thread,title:"Cached group",kind:"group",archived:false,pinned:false,muted:null,canPost:true,isForum:true,unreadCount:0,markedUnread:null,lastMessageAt:null,lastMessagePreview:null,lastMessageKind:null};
const access={read:true,title:true,about:true},core=(methods:Partial<CoreClient>)=>methods as CoreClient;
const view=(patch:Partial<GroupMetadataView>={}):GroupMetadataView=>({thread:{...thread},context:"original-proof",title:"Fresh title",about:"Fresh about",kind:"supergroup",canEditTitle:true,canEditAbout:true,...patch});
function session(client:CoreClient,target=thread){const value=groupMetadataSession(client,target,"Cached group",()=>access);value.activate();return value;}

test("metadata access requires whole original group/channel, genuine caps, matching plugin and live account",()=>{
  const client=core({readGroupMetadata:async()=>view(),setGroupTitle:async()=>null,setGroupAbout:async()=>null});assert.deepEqual(groupMetadataAccess(client,account,plugin,row),access);
  assert.deepEqual(groupMetadataAccess(client,account,{...plugin,capabilities:{"chat.get":true}},row),{read:true,title:false,about:false});
  for(const changed of [{...row,thread:{...thread,topicId:"topic"}},{...row,thread:{...thread,accountId:"foreign"}},{...row,thread:{...thread,chatId:"local:chat"}},{...row,kind:"private"}])assert.equal(groupMetadataAccess(client,account,plugin,changed).read,false);
  for(const changed of [{...account,reconnecting:true},{...account,enabled:false},{...account,state:"disconnected"},{...account,pluginId:"other"}])assert.equal(groupMetadataAccess(client,changed,plugin,row).read,false);
  for(const bad of [false,null,[],"true"]){assert.equal(groupMetadataAccess(client,account,{...plugin,capabilities:{"chat.get":bad} as PluginSummary["capabilities"]},row).read,false);}
  assert.deepEqual(groupMetadataAccess(core({}),account,plugin,row),{read:false,title:false,about:false});
});
test("fresh DTO validates required exact nullable fields without converting unknown description into clear",()=>{
  assert.equal(validGroupMetadata(view(),thread),true);assert.equal(validGroupMetadata(view({about:""}),thread),true);
  assert.equal(validGroupMetadata(view({context:null,canEditTitle:false,canEditAbout:false}),thread),true);
  assert.equal(validGroupMetadata(view({title:null,about:null,kind:null,context:null,canEditTitle:false,canEditAbout:false}),thread),true);
  for(const bad of [{...view(),about:undefined},{...view(),about:null},{...view(),title:null},{...view(),kind:"future"},{...view(),context:null},{...view(),extra:"private"},
    {...view(),thread:{...thread,topicId:"topic"}},{...view(),thread:{...thread,accountId:"other"}},{...view(),about:"x".repeat(32*1024+1)},
    {...view(),about:"\0"},{...view(),about:String.fromCharCode(0xd800)}])assert.equal(validGroupMetadata(bad,thread),false);
});
test("field input bounds count UTF-16, preserve exact whitespace and accept explicit empty about only",()=>{
  assert.equal(groupMetadataText("title","😀".repeat(64)),true);assert.equal(groupMetadataText("title","  Exact title  "),true);assert.equal(groupMetadataText("about",""),true);assert.equal(groupMetadataText("about"," "+"x".repeat(254)),true);
  for(const invalid of ["", " \n", "😀".repeat(65),"bad\0title",String.fromCharCode(0xd800)])assert.equal(groupMetadataText("title",invalid),false);
  for(const invalid of ["x".repeat(256),"bad\0about",String.fromCharCode(0xdc00)])assert.equal(groupMetadataText("about",invalid),false);
});
test("no mount reads, separate exact field attempts, consumed proof and no requested-value/cache optimism",async()=>{
  let reads=0;const writes:unknown[]=[],client=core({readGroupMetadata:async()=>{++reads;return view();},setGroupTitle:async params=>{writes.push(params);return null;},setGroupAbout:async params=>{writes.push(params);return null;}}),state=session(client);
  assert.equal(reads,0);await state.read();assert.equal(state.canReview("title","Fresh title"),false);state.edit("title","  New title  ");state.edit("about","A separate draft");
  await state.perform({field:"title",value:"  New title  ",newIntent:false});assert.deepEqual(writes,[{thread,context:"original-proof",title:"  New title  "}]);assert.equal(reads,1);
  assert.equal(state.snapshot().stale,true);assert.equal(state.snapshot().view?.title,"Fresh title");assert.equal(state.snapshot().view?.about,"Fresh about");assert.equal(state.snapshot().draft.about,"A separate draft");
  await state.perform({field:"about",value:"",newIntent:false});assert.equal(writes.length,1);await state.read();await state.perform({field:"about",value:"",newIntent:false});
  assert.deepEqual(writes[1],{thread,context:"original-proof",about:""});assert.equal(state.snapshot().receipts[1].phase,"acknowledged");state.dispose();
});
test("fresh read-only and missing metadata display no edit proof, and a failed replacement cannot restore old authority",async()=>{
  let result:unknown=view();const client=core({readGroupMetadata:async()=>result as GroupMetadataView}),state=session(client);await state.read();assert.equal(state.canReview("title","New"),true);
  result={...view(),about:null};await state.read();assert.equal(state.snapshot().stale,true);assert.equal(state.canReview("title","New"),false);
  result=view({context:null,canEditTitle:false,canEditAbout:false});await state.read();assert.equal(state.snapshot().view?.about,"Fresh about");assert.equal(state.canReview("about",""),false);state.dispose();
});
test("actual account work survives panel replacement and retains original field unknown/drafts through A-B-A",async()=>{
  let finish!:(value:null)=>void,reads=0;const client=core({readGroupMetadata:async()=>{++reads;return view();},setGroupTitle:()=>new Promise(resolve=>{finish=resolve;})}),original=session(client);await original.read();original.edit("title","Persistent draft");original.edit("about","Unchanged other field draft");
  const pending=original.perform({field:"title",value:"Persistent draft",newIntent:false});assert.equal(original.snapshot().busy,true);original.dispose();
  const returned=session(client);assert.equal(returned.snapshot().busy,true);await returned.read();assert.equal(reads,1);assert.equal(returned.snapshot().draft.title,"Persistent draft");
  finish(null);await pending;assert.equal(returned.snapshot().receipts[0].phase,"unknown");await returned.read();assert.equal(returned.snapshot().receipts[0].phase,"unknown");assert.equal(returned.snapshot().draft.about,"Unchanged other field draft");returned.dispose();
});
test("new observation never resolves unknown; separately reviewed new action appends rather than replaces its receipt",async()=>{
  let writes=0;const client=core({readGroupMetadata:async()=>view(),setGroupAbout:async()=>{if(++writes===1)throw {code:"unavailable",outcomeUnknown:true};return null;}}),state=session(client);
  await state.read();await state.perform({field:"about",value:"First exact attempt",newIntent:false});await state.read();assert.equal(state.unknown("about"),true);
  const next={field:"about" as const,value:"Deliberately new text",newIntent:false};assert.equal(state.canSubmit(next),false);await state.perform(next);assert.equal(writes,1);
  await state.perform({...next,newIntent:true});assert.equal(writes,2);assert.deepEqual(state.snapshot().receipts.map(receipt=>receipt.phase),["unknown","acknowledged"]);state.dispose();
});
test("flag reads/writes and metadata share the same actual account lane and revoke metadata proof before dispatch",async()=>{
  let finish!:(value:null)=>void,seenStale=false;
  const client=core({readGroupMetadata:async()=>view(),refreshChatFlags:async()=>{seenStale=state.snapshot().stale;throw {code:"unsupported"};},setChatFlag:()=>new Promise(resolve=>{finish=resolve;})});
  const state=session(client);await state.read();const flags=flagSession(client,"plugin",thread,()=>({refresh:true,pinned:true,markedUnread:false,archived:false,muted:false,autoDeleteSeconds:false}));await flags.refresh();assert.equal(seenStale,true);
  await state.read();const pending=chatSettingsWork(client).run(thread.accountId,()=>client.setChatFlag({thread,sessionId:"session",contextToken:"proof",flag:"pinned",value:true}));
  assert.equal(state.snapshot().stale,true);assert.equal(state.snapshot().busy,true);assert.equal(state.canReview("about",""),false);await state.read();finish(null);await pending;state.dispose();
});
test("late/malformed reads cannot authorize writes and malformed mutation success remains unknown",async()=>{
  let finish!:(value:GroupMetadataView)=>void;const client=core({readGroupMetadata:()=>new Promise(resolve=>{finish=resolve;})}),state=session(client),pending=state.read();state.invalidate(true);finish(view());await pending;assert.equal(state.snapshot().view,null);state.dispose();
  const malformed=core({readGroupMetadata:async()=>view(),setGroupAbout:async()=>({}) as unknown as null}),other=session(malformed);await other.read();await other.perform({field:"about",value:"",newIntent:false});assert.equal(other.snapshot().receipts[0].phase,"unknown");other.dispose();
});
test("64 CoreClient receipts retain pending/unknown across accounts and evict only acknowledged/refused",async()=>{
  let writes=0;const client=core({readGroupMetadata:async()=>view(),setGroupTitle:async()=>{++writes;return null;}}),ledger=groupMetadataLedger(client);
  for(let index=0;index<64;++index)ledger.admit({thread:{accountId:"other",chatId:String(index),topicId:null},field:"title",value:"Exact",targetLabel:"Other group",phase:index===0?"pending":"unknown",notice:""});
  const state=session(client);await state.read();assert.equal(state.snapshot().capacityBlocked,true);assert.equal(state.canReview("title","New"),false);await state.perform({field:"title",value:"New",newIntent:false});assert.equal(writes,0);
  const protectedIds=ledger.receipts.slice(0,63).map(receipt=>receipt.id);ledger.receipts[63].phase="refused";await state.perform({field:"title",value:"New",newIntent:false});assert.equal(writes,1);assert.equal(ledger.receipts.length,64);assert.deepEqual(ledger.receipts.slice(0,63).map(receipt=>receipt.id),protectedIds);assert.equal(ledger.receipts[0].phase,"pending");state.dispose();
});
