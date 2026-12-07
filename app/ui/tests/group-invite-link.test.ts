import assert from "node:assert/strict";
import test from "node:test";
import type { AccountSummary,ChatSummary,CoreClient,GroupInviteLinkView,PluginSummary,ThreadKey } from "../src/core";
import { groupInviteLinkAccess,groupInviteLinkSession,validGroupInviteLink } from "../src/components/groups/groupInviteLink";
import { groupActionLedger } from "../src/components/groups/groupActionLedger";
import { groupMetadataSession } from "../src/components/groups/groupMetadata";
import { groupSlowModeSession } from "../src/components/groups/groupSlowMode";
import { flagSession } from "../src/components/chatFlags";
import { chatSettingsWork } from "../src/components/chatSettingsWork";
import { validInviteLink } from "../src/core/adapters/client";
// Deliberately nonfunctional synthetic hashes, never invitations to a live chat.
const link="https://t.me/+NONFUNCTIONAL_TEST_FIXTURE_ONLY_"+"x".repeat(128),replacement="https://t.me/joinchat/NONFUNCTIONAL_TEST_FIXTURE_ONLY_"+"y".repeat(128);
const thread:ThreadKey={accountId:"account",chatId:"group",topicId:null};
const account:AccountSummary={accountId:thread.accountId,pluginId:"plugin",label:"Account",enabled:true,phase:"running",state:"connected",reconnecting:false};
const plugin:PluginSummary={pluginId:"plugin",name:"Fixture",brandColor:null,phase:"running",capabilities:{"chat.get":{},"group.invite_link":true},authMethods:[],settingsSchema:null};
const row:ChatSummary={thread,title:"Cached group",kind:"group",archived:false,pinned:false,muted:null,canPost:true,isForum:true,unreadCount:0,markedUnread:null,lastMessageAt:null,lastMessagePreview:null,lastMessageKind:null};
const access={read:true,use:true},core=(methods:Partial<CoreClient>)=>methods as CoreClient;
const view=(patch:Partial<GroupInviteLinkView>={}):GroupInviteLinkView=>({thread:{...thread},context:"original-invite-proof",title:"Fresh <group> & title",kind:"supergroup",link,canReuse:true,canRotate:true,...patch});
function session(client:CoreClient,target=thread){const state=groupInviteLinkSession(client,target,()=>access);state.activate();return state;}
const action=(state:ReturnType<typeof session>,revoke=false,newIntent=false)=>({revoke,newIntent,targetTitle:state.snapshot().view?.title??"",revision:state.snapshot().revision});

test("invite gates require actual chat.get/invite methods, live whole group/channel and no unrelated edit right",()=>{
  const client=core({readGroupInviteLink:async()=>view(),useGroupInviteLink:async()=>({link})});assert.deepEqual(groupInviteLinkAccess(client,account,plugin,row),access);
  for(const kind of ["group","supergroup","channel"])assert.equal(groupInviteLinkAccess(client,account,plugin,{...row,kind}).use,true);
  for(const cap of [false,null,undefined])assert.equal(groupInviteLinkAccess(client,account,{...plugin,capabilities:{"chat.get":true,"group.invite_link":cap} as PluginSummary["capabilities"]},row).read,false);
  for(const changed of [{...row,thread:{...thread,topicId:"topic"}},{...row,thread:{...thread,accountId:"foreign"}},{...row,thread:{...thread,chatId:"local:chat"}},{...row,kind:"private"}])assert.equal(groupInviteLinkAccess(client,account,plugin,changed).read,false);
  for(const changed of [{...account,reconnecting:true},{...account,enabled:false},{...account,state:"disconnected"},{...account,pluginId:"other"}])assert.equal(groupInviteLinkAccess(client,changed,plugin,row).read,false);
  assert.deepEqual(groupInviteLinkAccess(core({}),account,plugin,row),{read:false,use:false});
  assert.equal(groupInviteLinkAccess(core({readGroupInviteLink:async()=>view()}),account,plugin,row).use,false);
});
test("required nullable view rejects partial, oversized, malformed and cached-looking observations",()=>{
  assert.equal(validGroupInviteLink(view(),thread),true);
  assert.equal(validGroupInviteLink(view({context:null,link:null,canReuse:false,canRotate:false}),thread),true);
  assert.equal(validGroupInviteLink(view({context:null,canReuse:false,canRotate:false}),thread),true,"capacity may expose fresh link without authority");
  assert.equal(validGroupInviteLink(view({context:null,title:null,kind:null,link:null,canReuse:false,canRotate:false}),thread),true);
  for(const bad of [{...view(),link:undefined},{...view(),link:""},{...view(),context:null},{...view(),title:null},{...view(),kind:null},{...view(),canReuse:1},
    {...view(),thread:{...thread,topicId:"topic"}},{...view(),extra:"private"},{...view(),context:""},{...view(),title:"\0"},{...view(),title:String.fromCharCode(0xd800)},
    {...view(),title:"x".repeat(32*1024+1)},{...view(),context:"proof",canReuse:false,canRotate:false}])assert.equal(validGroupInviteLink(bad,thread),false);
});
test("raw bounded URL syntax never normalizes, resolves or accepts alternate link routes",()=>{
  assert.equal(validInviteLink(link),true);assert.equal(validInviteLink(replacement),true);
  const max="https://max.ru/join/SYNTHETIC_2";
  assert.equal(validInviteLink(max,"max"),true);
  assert.equal(validInviteLink(link,"max"),false);
  assert.equal(validInviteLink(max,"telegram"),false);
  assert.equal(validGroupInviteLink(view({link:max}),thread,"max"),true);
  assert.equal(validGroupInviteLink(view({link:max}),thread,"telegram"),false);
  for(const value of ["https://max.ru/SYNTHETIC","https://max.ru/join/SYNTHETIC#foo","https://max.ru.evil.invalid/join/SYNTHETIC"])
    assert.equal(validInviteLink(value),false);
  for(const value of ["https://t.me/username","http://t.me/+fake","https://T.ME/+fake","https://t.me:443/+fake","https://user@t.me/+fake","https://t.me/+fake/","https://t.me/+fake?x=1","https://t.me/+fake#x","https://t.me/+f%61ke","https://t.me/+fäke","https://t.me/+fake\n","https://t.me/+fake\0","https://t.me\\+fake","tg://join?invite=fake","https://t.me.evil.invalid/+fake","https://t.me/+"+"x".repeat(2048),null,true])assert.equal(validInviteLink(value),false);
});
test("mount is pure; explicit reuse/rotate carry literal intent and consume one original revision with no implicit read",async()=>{
  let reads=0;const writes:unknown[]=[],client=core({readGroupInviteLink:async()=>{++reads;return view();},useGroupInviteLink:async params=>{writes.push(params);return {link:params.revoke?replacement:link};}}),state=session(client);
  assert.equal(reads,0);await state.read();const review=action(state);assert.equal(state.canSubmit(review),true);
  await state.perform({...review,revoke:1 as unknown as boolean});await state.perform({...review,targetTitle:"Cached group"});await state.perform({...review,revision:0});assert.equal(writes.length,0);
  await state.perform(review);assert.deepEqual(writes,[{thread,context:"original-invite-proof",revoke:false}]);assert.equal(state.snapshot().view,null);assert.equal(state.snapshot().result,link);assert.equal(reads,1);
  await state.perform(review);assert.equal(writes.length,1);await state.read();assert.equal(state.snapshot().result,null);await state.perform(action(state,true));assert.equal(writes.length,2);assert.equal(state.snapshot().result,replacement);
  const ledger=groupActionLedger(client);assert.equal(JSON.stringify(ledger.receipts).includes(link),false);assert.equal(JSON.stringify(ledger).includes("original-invite-proof"),false);assert.deepEqual(state.snapshot().receipts.map(receipt=>receipt.operation),["reuse","rotate"]);
  assert.throws(()=>{state.snapshot().receipts[0].operation="rotate";},TypeError);state.dispose();
});
test("failed or missing new observations clear both secret displays rather than revive an old link",async()=>{
  let response:unknown=view();const state=session(core({readGroupInviteLink:async()=>response as GroupInviteLinkView,useGroupInviteLink:async()=>({link})}));await state.read();await state.perform(action(state));assert.equal(state.snapshot().result,link);
  response={};await state.read();assert.equal(state.snapshot().result,null);assert.equal(state.snapshot().view,null);
  response=view({context:null,link:null,canReuse:false,canRotate:false});await state.read();assert.equal(state.snapshot().view?.link,null);assert.equal(state.canReview(false),false);state.dispose();
});
test("original read-start deadline covers delayed reads and delayed action result without renewal",async t=>{
  t.mock.timers.enable({apis:["Date","setTimeout"],now:1000});
  let readFinish!:(value:GroupInviteLinkView)=>void,writeFinish!:(value:{link:string})=>void;
  const state=session(core({readGroupInviteLink:()=>new Promise(resolve=>{readFinish=resolve;}),useGroupInviteLink:()=>new Promise(resolve=>{writeFinish=resolve;})}));
  const read=state.read();t.mock.timers.tick(40_000);readFinish(view());await read;assert.equal(state.snapshot().view?.link,link);
  const write=state.perform(action(state,true));assert.equal(state.snapshot().view,null);t.mock.timers.tick(19_999);writeFinish({link:replacement});await write;assert.equal(state.snapshot().result,replacement);
  t.mock.timers.tick(1);assert.equal(state.snapshot().result,null);assert.equal(state.snapshot().view,null);assert.equal(state.canReview(true),false);
  const late=state.read();t.mock.timers.tick(60_000);readFinish(view());await late;assert.equal(state.snapshot().view,null);state.dispose();
});
test("account/settings invalidation, identity loss and unmount erase secrets including late action adoption",async()=>{
  let finish!:(value:{link:string})=>void;
  const client=core({readGroupInviteLink:async()=>view(),useGroupInviteLink:()=>new Promise(resolve=>{finish=resolve;})}),state=session(client);
  await state.read();await chatSettingsWork(client).run(thread.accountId,async()=>null);assert.equal(state.snapshot().view,null);
  await state.read();const pending=state.perform(action(state,true));state.invalidate(true);finish({link:replacement});await pending;assert.equal(state.snapshot().result,null);assert.equal(state.snapshot().receipts[0].phase,"unknown");
  await state.read();state.dispose();assert.equal(state.snapshot().view,null);const returned=session(client);assert.equal(returned.snapshot().view,null);assert.equal(returned.snapshot().result,null);returned.dispose();
});
test("pending/unknown safe attempt survives remount and A-B-A; earlier outcome needs separate explicit new intent",async()=>{
  let finish!:(value:{link:string})=>void,writes=0,reads=0;
  const client=core({readGroupInviteLink:async()=>{++reads;return view();},useGroupInviteLink:()=>{++writes;return writes===1?new Promise(resolve=>{finish=resolve;}):Promise.resolve({link:replacement});}}),state=session(client);
  await state.read();const pending=state.perform(action(state,true));state.dispose();const beta=session(client,{accountId:"other",chatId:"group",topicId:null}),returned=session(client);
  assert.equal(returned.snapshot().busy,true);assert.equal(returned.snapshot().receipts[0].operation,"rotate");await returned.read();assert.equal(reads,1);finish({link:replacement});await pending;
  assert.equal(returned.snapshot().receipts[0].phase,"unknown");assert.equal(returned.snapshot().result,null);await returned.read();assert.equal(returned.canSubmit(action(returned)),false);await returned.perform(action(returned));assert.equal(writes,1);
  await returned.perform(action(returned,false,true));assert.equal(writes,2);assert.deepEqual(returned.snapshot().receipts.map(receipt=>receipt.phase),["unknown","acknowledged"]);beta.dispose();returned.dispose();
});
test("invite uses shared settings/metadata/slow-mode lane and combined bounded receipt capacity without losing drafts",async()=>{
  let finish!:(value:{link:string})=>void;
  const client=core({readGroupInviteLink:async()=>view(),useGroupInviteLink:()=>new Promise(resolve=>{finish=resolve;}),readGroupMetadata:async()=>({thread,context:"meta",title:"Fresh",about:"About",kind:"supergroup",canEditTitle:true,canEditAbout:true}),
    readGroupSlowMode:async()=>({thread,context:"slow",title:"Fresh",seconds:0,choices:[0,5,10,30,60,300,900,3600],canSet:true}),refreshChatFlags:async()=>{throw {code:"unsupported"};}});
  const state=session(client),metadata=groupMetadataSession(client,thread,"Cached",()=>({read:true,title:true,about:true})),slow=groupSlowModeSession(client,thread,()=>({read:true,set:true,choices:[0,5,10,30,60,300,900,3600]}));metadata.activate();slow.activate();metadata.edit("about","Keep my draft");
  await state.read();await metadata.read();assert.equal(state.snapshot().view,null);await state.read();await slow.read();assert.equal(state.snapshot().view,null);
  await state.read();const flags=flagSession(client,"plugin",thread,()=>({refresh:true,pinned:true,markedUnread:false,archived:false,muted:false,autoDeleteSeconds:false}));await flags.refresh();assert.equal(state.snapshot().view,null);
  await state.read();const pending=state.perform(action(state));assert.equal(metadata.snapshot().busy,true);assert.equal(slow.snapshot().stale,true);await assert.rejects(chatSettingsWork(client).run(thread.accountId,async()=>null),{code:"conflict"});assert.equal(metadata.snapshot().draft.about,"Keep my draft");finish({link});await pending;
  const ledger=groupActionLedger(client);for(let index=0;index<63;++index)ledger.admit({thread:{accountId:"other",chatId:String(index),topicId:null},field:"inviteLink",operation:"reuse",targetLabel:"Other",phase:index===0?"pending":"unknown",notice:""});
  ledger.receipts[0].phase="unknown";await state.read();assert.equal(state.snapshot().capacityBlocked,true);assert.equal(state.canReview(false),false);
  ledger.receipts[0].phase="refused";assert.equal(state.canReview(false),true);const protectedIds=ledger.receipts.slice(1).map(receipt=>receipt.id),next=state.perform(action(state));finish({link});await next;assert.deepEqual(ledger.receipts.slice(0,63).map(receipt=>receipt.id),protectedIds);
  assert.equal(ledger.drafts.get(JSON.stringify([thread.accountId,thread.chatId,thread.topicId]))?.about,"Keep my draft");state.dispose();metadata.dispose();slow.dispose();
});
test("malformed object success is unknown; sanitized refusals retain no error payload or secret",async()=>{
  for(const response of [null,{},true,{link:""},{link,extra:"private"}]){
    const state=session(core({readGroupInviteLink:async()=>view(),useGroupInviteLink:async()=>response as {link:string}}));await state.read();await state.perform(action(state));assert.equal(state.snapshot().receipts[0].phase,"unknown");assert.equal(state.snapshot().result,null);state.dispose();
  }
  const state=session(core({readGroupInviteLink:async()=>view(),useGroupInviteLink:async()=>{throw {code:"unsupported",message:link};}}));await state.read();await state.perform(action(state,true));assert.equal(state.snapshot().receipts[0].phase,"refused");assert.equal(JSON.stringify(state.snapshot().receipts).includes(link),false);assert.equal(state.snapshot().view,null);state.dispose();
});
