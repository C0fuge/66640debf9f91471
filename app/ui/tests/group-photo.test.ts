import assert from "node:assert/strict";
import test from "node:test";
import type { AccountSummary,ChatSummary,CoreClient,GroupPhotoView,PluginSummary,ThreadKey } from "../src/core";
import { validGroupPhoto,validPhotoParams } from "../src/core/groupPhoto";
import { groupPhotoAccess,groupPhotoSession,type PhotoAction } from "../src/components/groups/groupPhoto";
import { groupActionLedger } from "../src/components/groups/groupActionLedger";
import { groupJoinRequestsSession } from "../src/components/groups/groupJoinRequests";
import { groupInviteLinkSession } from "../src/components/groups/groupInviteLink";
import { groupMetadataSession } from "../src/components/groups/groupMetadata";
import { chatSettingsWork } from "../src/components/chatSettingsWork";
import { groupPhotoRemoveLabel } from "../src/i18n/features";
const thread:ThreadKey={accountId:"account",chatId:"group",topicId:null};
const account:AccountSummary={accountId:"account",pluginId:"plugin",label:"Human <account>",enabled:true,phase:"running",state:"connected",reconnecting:false};
const plugin:PluginSummary={pluginId:"plugin",name:"Fixture",brandColor:null,phase:"running",negotiatedApi:{major:1,minor:7},capabilities:{"chat.get":true,"group.photo":true},authMethods:[],settingsSchema:null};
const row:ChatSummary={thread,title:"Cached group",kind:"group",archived:false,pinned:false,muted:null,canPost:true,isForum:true,unreadCount:0,markedUnread:null,lastMessageAt:null,lastMessagePreview:null,lastMessageKind:null};
const access={read:true,set:true,accountLabel:"Human <account>",scope:"original-run"},core=(methods:Partial<CoreClient>)=>methods as CoreClient;
const view=(patch:Partial<GroupPhotoView>={}):GroupPhotoView=>({thread:{...thread},context:"private-photo-proof",title:"Fresh <group> & title",kind:"supergroup",state:"present",canRemove:true,...patch});
function session(client:CoreClient,target=thread,getAccess=()=>access){const value=groupPhotoSession(client,target,getAccess);value.activate();return value;}

test("photo gate requires actual UI methods, API 1.7+, literal capabilities and live whole-group account",()=>{
 const client=core({readGroupPhoto:async()=>view(),removeGroupPhoto:async()=>null});assert.equal(groupPhotoAccess(client,account,plugin,row).set,true);
 for(const negotiatedApi of [undefined,null,{major:1,minor:6},{major:2,minor:7},{major:1,minor:7.5}])assert.equal(groupPhotoAccess(client,account,{...plugin,negotiatedApi},row).read,false);
 for(const key of ["chat.get","group.photo"])for(const cap of [false,{},"true",1,null])assert.equal(groupPhotoAccess(client,account,{...plugin,capabilities:{...plugin.capabilities,[key]:cap} as PluginSummary["capabilities"]},row).read,false);
 for(const changed of [{...row,thread:{...thread,topicId:"topic"}},{...row,thread:{...thread,accountId:"foreign"}},{...row,kind:"channel"},{...row,kind:"private"}])assert.equal(groupPhotoAccess(client,account,plugin,changed).read,false);
 for(const changed of [{...account,reconnecting:true},{...account,enabled:false},{...account,state:"disconnected"},{...account,pluginId:"other"}])assert.equal(groupPhotoAccess(client,changed,plugin,row).read,false);
 assert.equal(groupPhotoAccess(core({readGroupPhoto:async()=>view()}),account,plugin,row).read,false);assert.equal(groupPhotoAccess(client,{...account,label:null},plugin,row).set,false);
 assert.deepEqual(groupPhotoRemoveLabel,{en:"Remove",ru:"Удалить"});
});
test("closed photo contract preserves every required null and rejects cache-like extras and foreign topics",()=>{
 assert.equal(validGroupPhoto(view(),thread),true);
 for(const state of ["present","absent","unavailable"] as const)assert.equal(validGroupPhoto(view({state,context:null,canRemove:false}),thread),true);
 assert.equal(validGroupPhoto(view({context:null,title:null,kind:null,state:"unavailable",canRemove:false}),thread),true);
 for(const field of Object.keys(view())){const bad:Partial<GroupPhotoView>={...view()};delete bad[field as keyof GroupPhotoView];assert.equal(validGroupPhoto(bad,thread),false,field);}
 for(const bad of [{...view(),extra:"photo bytes"},{...view(),context:null},{...view(),title:"  "},{...view(),title:null},{...view(),title:thread.chatId},{...view(),kind:null},{...view(),state:"absent"},{...view(),canRemove:"true"},{...view(),thread:{...thread,topicId:"topic"}},{...view(),thread:{accountId:"account",chatId:"group"}},{...view(),title:"\0"}])assert.equal(validGroupPhoto(bad,thread),false);
 for(const params of [{thread:{accountId:"account",chatId:"group"}},{thread:{...thread,topicId:"topic"}},{thread,extra:null},{thread,context:null},{thread,context:"proof",path:null}])assert.equal(validPhotoParams(params,true),false);
 assert.equal(validPhotoParams({thread},false),true);assert.equal(validPhotoParams({thread,context:"proof"},true),true);
});
test("explicit Check retains exact detached result after its own admission invalidates siblings; immutable review only",async()=>{
 let reads=0;const writes:unknown[]=[],source=view(),client=core({readGroupPhoto:async()=>{++reads;return source;},removeGroupPhoto:async params=>{writes.push(params);return null;}}),state=session(client);
 assert.equal(reads,0);assert.equal(state.review(),null);await state.read();source.title="Changed returned object";source.context="replacement";
 assert.equal(state.snapshot().view?.title,"Fresh <group> & title");assert.equal(state.canReview(),true);const action=state.review()!;assert.equal(Object.isFrozen(action),true);assert.equal(Object.isFrozen(action.thread),true);
 for(const changed of [{...action,context:"replacement"},{...action,targetTitle:"Cached group"},{...action,operation:"upload"},{...action,revision:action.revision+1},{...action,thread:{...thread,topicId:"topic"}}])await state.perform(changed as PhotoAction);
 assert.equal(writes.length,0);await state.perform(action);assert.deepEqual(writes,[{thread,context:"private-photo-proof"}]);assert.equal(reads,1);assert.equal(state.snapshot().stale,true);assert.equal(state.snapshot().receipts[0].phase,"acknowledged");
 assert.equal(state.snapshot().receipts[0].notice,"Telegram acknowledged removal; a fresh group read shows no current photo.");await state.perform(action);assert.equal(writes.length,1);state.dispose();
});
test("cancel, sibling admission, capability identity, method replacement and failed Check revoke exact review",async()=>{
 let rejectRead=false,current={...access};const client=core({readGroupPhoto:async()=>{if(rejectRead)throw {code:"unsupported"};return view();},removeGroupPhoto:async()=>null}),state=session(client,thread,()=>current);
 await state.read();const canceled=state.review()!;state.cancelReview();assert.equal(state.canSubmit(canceled),false);assert.equal(state.canReview(),true);
 const sibling=state.review()!;await chatSettingsWork(client).run(thread.accountId,async()=>null);assert.equal(state.canSubmit(sibling),false);
 await state.read();const changed=state.review()!;current={...current,scope:"new-run"};assert.equal(state.canSubmit(changed),false);assert.equal(state.canReview(),false);current={...access};
 rejectRead=true;await state.read();assert.equal(state.canReview(),false);rejectRead=false;await state.read();client.removeGroupPhoto=async()=>null;assert.equal(state.canReview(),false);state.dispose();
});
test("original sixty seconds includes Check latency and cannot be renewed by review creation",async()=>{
 const originalNow=Date.now;let now=1000;Date.now=()=>now;
 try{let finish!:(value:GroupPhotoView)=>void;const client=core({readGroupPhoto:()=>new Promise(resolve=>{finish=resolve;}),removeGroupPhoto:async()=>null}),state=session(client),pending=state.read();now=60_000;finish(view());await pending;assert.equal(state.canReview(),true);const action=state.review()!;now=61_000;assert.equal(state.canSubmit(action),false);state.dispose();
 const expired=session(core({readGroupPhoto:async()=>{now+=60_000;return view();}}));await expired.read();assert.equal(expired.snapshot().view,null);expired.dispose();
 }finally{Date.now=originalNow;}
});
test("readonly present, absence and unavailable never remove; late lifecycle results never adopt authority",async()=>{
 let current=view();const client=core({readGroupPhoto:async()=>current,removeGroupPhoto:async()=>assert.fail("readonly dispatch")}),state=session(client);
 for(const status of ["present","absent","unavailable"] as const){current=view({state:status,context:null,canRemove:false});await state.read();assert.equal(state.snapshot().view?.state,status);assert.equal(state.review(),null);}
 state.dispose();let finish!:(value:GroupPhotoView)=>void;const late=session(core({readGroupPhoto:()=>new Promise(resolve=>{finish=resolve;})})),pending=late.read();late.invalidate(true);finish(view());await pending;assert.equal(late.snapshot().view,null);late.dispose();
});
test("pending actual work survives remount and blocks account actions; unknown survives a later absence",async()=>{
 let finish!:(value:null)=>void,reads=0,writes=0,current=view();const client=core({readGroupPhoto:async()=>{++reads;return current;},removeGroupPhoto:()=>{++writes;return new Promise(resolve=>{finish=resolve;});}}),state=session(client);await state.read();const pending=state.perform(state.review()!);state.dispose();
 const returned=session(client);assert.equal(returned.snapshot().busy,true);assert.equal(returned.snapshot().draft,true);await returned.read();assert.equal(reads,1);assert.equal(writes,1);await assert.rejects(chatSettingsWork(client).run(thread.accountId,async()=>null),{code:"conflict"});
 finish(null);await pending;assert.equal(returned.snapshot().receipts[0].phase,"unknown");current=view({state:"absent",context:null,canRemove:false});await returned.read();assert.equal(returned.snapshot().receipts[0].phase,"unknown");assert.equal(returned.review(),null);assert.equal(writes,1);returned.dispose();
});
test("unknown requires a separate new intent and fresh present review, malformed successes never acknowledge",async()=>{
 for(const result of [undefined,{},true,false,1]){const state=session(core({readGroupPhoto:async()=>view(),removeGroupPhoto:async()=>result as unknown as null}));await state.read();await state.perform(state.review()!);assert.equal(state.snapshot().receipts[0].phase,"unknown");state.dispose();}
 let writes=0;const client=core({readGroupPhoto:async()=>view(),removeGroupPhoto:async()=>{if(++writes===1)throw {code:"unavailable",outcomeUnknown:true,retrySafe:false};return null;}}),state=session(client);await state.read();await state.perform(state.review()!);await state.read();const next=state.review()!;assert.equal(state.canSubmit(next),false);await state.perform(next);assert.equal(writes,1);await state.perform({...next,newIntent:true});assert.equal(writes,2);assert.deepEqual(state.snapshot().receipts.map(receipt=>receipt.phase),["unknown","acknowledged"]);state.dispose();
});
test("ninth-family receipts share all 64 slots without evicting pending/unknown or unrelated drafts",async()=>{
 const client=core({readGroupPhoto:async()=>view(),removeGroupPhoto:async()=>null}),ledger=groupActionLedger(client);ledger.drafts.set(JSON.stringify([thread.accountId,thread.chatId,thread.topicId]),{about:"Unchanged about",slowMode:10});
 for(let index=0;index<64;++index)ledger.admit({thread:{accountId:"other",chatId:String(index),topicId:null},field:"title",value:"Exact",targetLabel:"Other group",phase:index===0?"pending":"unknown",notice:""});
 const protectedIds=ledger.receipts.slice(0,63).map(receipt=>receipt.id),state=session(client);await state.read();assert.equal(state.canReview(),false);ledger.receipts[63].phase="refused";await state.perform(state.review()!);assert.equal(ledger.receipts.length,64);assert.deepEqual(ledger.receipts.slice(0,63).map(receipt=>receipt.id),protectedIds);const receipt=state.snapshot().receipts[0];assert.equal(receipt.accountLabel,"Human <account>");assert.equal(receipt.targetLabel,"Fresh <group> & title");assert.doesNotMatch(JSON.stringify(receipt),/private-photo-proof|context|photo_id|path|bytes/);assert.deepEqual(ledger.drafts.get(JSON.stringify([thread.accountId,thread.chatId,thread.topicId])),{about:"Unchanged about",slowMode:10,photoRemoval:true});state.dispose();
});

test("capacity dismissal revokes its review without changing history or renewing the original observation",async()=>{
 const originalNow=Date.now;let now=1000,reads=0,writes=0;Date.now=()=>now;
 const client=core({readGroupPhoto:async()=>{++reads;return view();},removeGroupPhoto:async()=>{++writes;return null;}}),state=session(client),ledger=groupActionLedger(client);
 try{
  await state.read();const captured=state.review()!,observation=state.snapshot().view;
  for(let index=0;index<64;++index)ledger.admit({thread:{accountId:"other",chatId:String(index),topicId:null},field:"title",value:"Exact "+index,targetLabel:"Other group "+index,phase:index%2===0?"pending":"unknown",notice:"Retained "+index});
  ledger.notify();const full=structuredClone(ledger.receipts),drafts=structuredClone([...ledger.drafts]);assert.equal(full.length,64);assert.equal(state.snapshot().capacityBlocked,true);assert.equal(state.snapshot().stale,false);assert.equal(state.snapshot().busy,false);assert.equal(state.snapshot().view,observation);assert.equal(state.reviewMatches(captured),false);
  // The panel cancels this exact review when capacity invalidates it.
  state.cancelReview();assert.deepEqual(ledger.receipts,full);assert.deepEqual([...ledger.drafts],drafts);assert.equal(reads,1);assert.equal(writes,0);
  ledger.receipts[63].phase="refused";ledger.notify();assert.equal(state.canReview(),true);assert.equal(state.canSubmit(captured),false);await state.perform(captured);assert.equal(writes,0);assert.equal(state.snapshot().view,observation);
  now=60_999;const deliberate=state.review()!;assert.notEqual(deliberate.revision,captured.revision);assert.equal(deliberate.context,captured.context);assert.equal(deliberate.targetTitle,captured.targetTitle);assert.equal(state.canSubmit(deliberate),true);assert.equal(state.canSubmit(captured),false);
  now=61_000;assert.equal(state.canSubmit(deliberate),false,"new review cannot renew the original Check deadline");await state.perform(deliberate);assert.equal(reads,1);assert.equal(writes,0);assert.deepEqual(ledger.receipts,full.map((receipt,index)=>index===63?{...receipt,phase:"refused"}:receipt));assert.deepEqual([...ledger.drafts],drafts);
 }finally{state.dispose();Date.now=originalNow;}
});

test("photo Check and join-request list/selection/pair invalidate in both directions while harmless drafts survive",async()=>{
 const client=core({readGroupPhoto:async()=>view(),removeGroupPhoto:async()=>null,
 readGroupJoinRequests:async()=>({thread,requests:[{userId:"42",userLabel:"Human requester",requestedAt:"2026-12-01T10:20:30Z",about:null}],nextCursor:"cursor",selectionContext:"selection"}),
 checkGroupJoinRequest:async()=>({thread,userId:"42",context:"pair",title:"Fresh group",userLabel:"Human requester",kind:"supergroup",state:"pending",requestedAt:"2026-12-01T10:20:30Z",about:null,canApprove:true,canDecline:true}),answerGroupJoinRequest:async()=>null,
 readGroupInviteLink:async()=>({thread,context:"link-proof",title:"Fresh group",kind:"supergroup",link:"https://t.me/+SyntheticLink",canReuse:true,canRotate:true}),
 readGroupMetadata:async()=>({thread,context:"metadata",title:"Fresh group",about:"About",kind:"supergroup",canEditTitle:true,canEditAbout:true})});
 const photo=session(client),joins=groupJoinRequestsSession(client,thread,()=>access),link=groupInviteLinkSession(client,thread,()=>({read:true,use:true})),metadata=groupMetadataSession(client,thread,"Cached",()=>({read:true,title:true,about:true}));joins.activate();link.activate();metadata.activate();metadata.edit("about","Persistent about");
 await joins.read();joins.choose("42");await joins.check();const pair=joins.review("approve")!;assert.equal(joins.canSubmit(pair),true);await photo.read();assert.equal(photo.canReview(),true);assert.equal(joins.canSubmit(pair),false);assert.equal(joins.snapshot().page,null);assert.equal(joins.snapshot().selected,null);assert.equal(joins.snapshot().view,null);assert.equal(joins.snapshot().draft?.userId,"42");assert.equal(joins.snapshot().draft?.operation,"approve");
 await joins.read();assert.equal(photo.canReview(),false);assert.equal(joins.snapshot().page?.selectionContext,"selection");await photo.read();assert.equal(joins.snapshot().page,null);
 await link.read();assert.equal(link.snapshot().view?.link,"https://t.me/+SyntheticLink");assert.equal(photo.canReview(),false);await photo.read();assert.equal(link.snapshot().view,null);assert.equal(link.snapshot().result,null);
 await metadata.read();assert.equal(photo.canReview(),false);await photo.read();assert.equal(metadata.snapshot().stale,true);assert.equal(metadata.snapshot().draft.about,"Persistent about");photo.dispose();joins.dispose();link.dispose();metadata.dispose();
});
test("shared four actual jobs reject a fifth Check and consume its old view without dispatch or renewal",async()=>{
 let reads=0;const client=core({readGroupPhoto:async()=>{++reads;return view();},removeGroupPhoto:async()=>null}),photo=session(client);await photo.read();assert.equal(photo.canReview(),true);
 const releases:Array<()=>void>=[],pending=Array.from({length:4},(_,index)=>chatSettingsWork(client).run("other-"+index,()=>new Promise<void>(resolve=>{releases.push(resolve);})));await photo.read();assert.equal(photo.canReview(),false);assert.equal(photo.snapshot().stale,true);assert.equal(reads,1);releases.forEach(resolve=>resolve());await Promise.all(pending);photo.dispose();
});
