import assert from "node:assert/strict";
import test from "node:test";
import type { AccountSummary,ChatLeaveReceipt,ChatLeaveReview,ChatSummary,CoreChange,CoreClient,CoreRequest,JsonObject,PluginSummary,ThreadKey } from "../src/core";
import { createClient,isChange } from "../src/core/adapters/client";
import { createNativeClient } from "../src/core/adapters/native";
import { createBrowserClient } from "../src/core/adapters/browser";
import { validLeaveParams,validLeaveReceipt,validLeaveReview } from "../src/core/chatLeave";
import { chatLeaveAccess,chatLeaveSession } from "../src/components/chatLeave";
import { groupActionLedger } from "../src/components/groups/groupActionLedger";
import { chatSettingsWork } from "../src/components/chatSettingsWork";
import { chatNoticeRead } from "../src/components/chatNoticeRead";
import { flagSession,flagPermissions } from "../src/components/chatFlags";
import { memberPages,watchMembers } from "../src/components/thread/members";
const thread:ThreadKey={accountId:"account",chatId:"-7",topicId:null};
const token=(n:number)=>n.toString(16).padStart(32,"0");
const review=(patch:Partial<ChatLeaveReview>={}):ChatLeaveReview=>({thread:{...thread},accountLabel:"Synthetic <account>",peerLabel:"Literal <group> & 😀",kind:"basicGroup",context:token(1),canLeave:true,...patch});
const receipt=(status:ChatLeaveReceipt["status"]="acknowledged"):ChatLeaveReceipt=>({thread:{...thread},attempt:token(900),status});
const account:AccountSummary={accountId:"account",pluginId:"telegram",label:"Synthetic",enabled:true,phase:"running",state:"connected",reconnecting:false};
const plugin:PluginSummary={pluginId:"telegram",name:"Telegram",brandColor:null,phase:"running",authMethods:[],settingsSchema:null,negotiatedApi:{major:1,minor:13},capabilities:{"chat.get":true,"chat.leave":{review_profile:1,delete:false,kinds:["basicGroup","supergroup","broadcast"]}}};
const row:ChatSummary={thread,title:"Synthetic",kind:"group",archived:false,pinned:false,muted:false,isForum:false,canPost:true,unreadCount:0,markedUnread:false,lastMessageAt:null,lastMessagePreview:null,lastMessageKind:null};
function fixture(){
 const events=new Set<(change:CoreChange)=>void>(),calls:CoreRequest[]=[],issued=new Set<string>(),sessions:ReturnType<typeof chatLeaveSession>[]=[];
 let serial=0,mode:"normal"|"holdRead"|"holdFinal"|"lost"|"unknown"|"lateNotice"|"lateFinal"="normal",resultStatus:ChatLeaveReceipt["status"]="acknowledged",release:()=>void=()=>{},releaseDiscard:()=>void=()=>{},releaseNotice:()=>void=()=>{},holdDiscard=false;
 const access={read:true,scope:"original-owner"};let time=0;
 const emit=(change:CoreChange)=>events.forEach(listener=>listener(change));
 const notice=()=>emit({kind:"chatInvalidated",accountId:thread.accountId,chatId:thread.chatId});
 const client=Object.assign(createClient(async()=>{throw {code:"unsupported"};},async listener=>{events.add(listener);return()=>{events.delete(listener);};}),{
  async reviewChatLeave(params:{thread:ThreadKey}){calls.push({method:"reviewChatLeave",params});const currentMode=mode;mode="normal";const value=review({context:token(++serial)});issued.add(value.context!);if(currentMode==="lateNotice")releaseNotice=notice;else notice();if(currentMode==="holdRead")await new Promise<void>(resolve=>{release=resolve;});return value;},
  async discardChatLeave(params:{thread:ThreadKey;context:string}):Promise<null>{calls.push({method:"discardChatLeave",params});if(holdDiscard)await new Promise<void>(resolve=>{releaseDiscard=resolve;});issued.delete(params.context);return null;},
  async leaveChat(params:{thread:ThreadKey;context:string}){calls.push({method:"leaveChat",params});assert.equal(issued.delete(params.context),true);const currentMode=mode;mode="normal";if(currentMode==="lateFinal")releaseNotice=notice;else notice();if(currentMode==="holdFinal")await new Promise<void>(resolve=>{release=resolve;});if(currentMode==="lost")throw {code:"unavailable",outcomeUnknown:true};return receipt(currentMode==="unknown"?"unknown":resultStatus);},
  async chatLeaveStatus(params:{attempt:string}){calls.push({method:"chatLeaveStatus",params});return receipt(resultStatus);},
 });
 return {client,calls,issued,access,emit,notice,next(value:typeof mode){mode=value;},release:()=>release(),releaseNotice:()=>releaseNotice(),holdDiscard(){holdDiscard=true;},releaseDiscard(){holdDiscard=false;releaseDiscard();},status(value:typeof resultStatus){resultStatus=value;},advance(value:number){time=value;},
  session(){const state=chatLeaveSession(client,thread,()=>access,()=>time);state.activate();events.add(state.observe);sessions.push(state);return state;},
  dispose(){for(const state of sessions){events.delete(state.observe);state.dispose();}},
 };
}
test("leave requires exact closed fields, required nullable review matrix and original scope",()=>{
 assert.equal(validLeaveReview(review(),thread),true);
 assert.equal(validLeaveReview(review({canLeave:false,context:null,peerLabel:null,kind:null}),thread),true);
 for(const field of Object.keys(review())){const value:Record<string,unknown>={...review()};delete value[field];assert.equal(validLeaveReview(value,thread),false,field);}
 for(const value of [{...review(),extra:null},review({canLeave:false}),review({kind:null}),review({context:null}),review({peerLabel:"\u202eunsafe"}),review({accountLabel:"x".repeat(32769)}),review({thread:{...thread,topicId:"topic"}})])assert.equal(validLeaveReview(value,thread),false);
 for(const value of [{thread,delete:false},{thread,context:token(1),confirmed:true},{thread:{...thread,topicId:"topic"},context:token(1)},{thread,context:"opaque"}])assert.equal(validLeaveParams("leaveChat",value),false);
 assert.equal(validLeaveParams("reviewChatLeave",{thread}),true);assert.equal(validLeaveParams("discardChatLeave",{thread,context:token(1)}),true);
 for(const value of [{...receipt(),context:token(1)},{...receipt(),status:"success"},{...receipt(),attempt:1},{...receipt(),thread:{...thread,topicId:"topic"}}])assert.equal(validLeaveReceipt(value,thread),false);
 assert.equal(isChange({kind:"chatInvalidated",accountId:"account",chatId:"-7"}),true);
 assert.equal(isChange({kind:"chatInvalidated",accountId:"account",chatId:"-7",proof:token(1)}),false);
});
test("live exact API1.13 capability gates whole ordinary groups and channels",()=>{
 const f=fixture();try{
  assert.equal(chatLeaveAccess(f.client,account,plugin,row).read,true);
  const invalidCapabilities:(boolean|JsonObject)[]=[true,{review_profile:1,delete:false},{review_profile:true,delete:false,kinds:["basicGroup","supergroup","broadcast"]},{review_profile:1,delete:true,kinds:["basicGroup","supergroup","broadcast"]},{review_profile:1,delete:false,kinds:["broadcast","supergroup","basicGroup"]},{review_profile:1,delete:false,kinds:["basicGroup","supergroup","broadcast"],extra:true}];
  for(const cap of invalidCapabilities)assert.equal(chatLeaveAccess(f.client,account,{...plugin,capabilities:{...plugin.capabilities,"chat.leave":cap}},row).read,false);
  for(const invalid of [{...plugin,negotiatedApi:{major:1,minor:12}},{...plugin,capabilities:{...plugin.capabilities,"chat.get":false}}])assert.equal(chatLeaveAccess(f.client,account,invalid,row).read,false);
  assert.equal(chatLeaveAccess(f.client,account,plugin,{...row,thread:{...thread,topicId:"topic"}}).read,false);
  assert.equal(chatLeaveAccess(f.client,{...account,reconnecting:true},plugin,row).read,false);
  assert.equal(chatLeaveAccess(f.client,account,plugin,{...row,isForum:true}).read,false);
 }finally{f.dispose();}
});
test("MAX leave requires its own paired API1.17 profile and ordinary group or channel",()=>{
 const f=fixture();try{
  const maxAccount={...account,pluginId:"max"};
  const max:PluginSummary={...plugin,pluginId:"max",negotiatedApi:{major:1,minor:17},capabilities:{"chat.get":true,"chat.leave":{review_profile:2,delete:false,kinds:["basicGroup","broadcast"]}}};
  assert.equal(chatLeaveAccess(f.client,maxAccount,max,row).read,true);
  assert.equal(chatLeaveAccess(f.client,maxAccount,max,{...row,kind:"channel"}).read,true);
  assert.equal(chatLeaveAccess(f.client,maxAccount,max,{...row,kind:"supergroup"}).read,false);
  assert.equal(chatLeaveAccess(f.client,maxAccount,{...max,capabilities:plugin.capabilities},row).read,false);
  assert.equal(chatLeaveAccess(f.client,maxAccount,{...max,negotiatedApi:{major:1,minor:16}},row).read,false);
  assert.equal(chatLeaveAccess(f.client,account,{...plugin,capabilities:max.capabilities},row).read,false);
 }finally{f.dispose();}
});
test("explicit original read consumes one own notice, second external notice fences held result",async()=>{
 const f=fixture(),s=f.session();try{
  assert.equal(f.calls.length,0);f.access.read=false;await s.read();assert.equal(f.calls.length,0);f.access.read=true;
  f.next("holdRead");const reading=s.read();assert.equal(s.snapshot().reading,true);f.notice();f.release();await reading;
  assert.equal(s.review(),null);assert.equal(f.issued.size,0,"late original token discarded exactly");
  await s.read();const action=s.review();assert.ok(action);assert.equal(s.canSubmit(action),true);assert.equal(Object.isFrozen(action.view),true);assert.equal(Object.isFrozen(action.view.thread),true);
  f.emit({kind:"chatInvalidated",accountId:"other",chatId:"-7"});assert.equal(s.canSubmit(action),true);
  f.notice();assert.equal(s.canSubmit(action),false);assert.equal(f.calls.filter(c=>c.method==="leaveChat").length,0);
 }finally{f.dispose();}
});
test("exact old discard completes after a new review without consuming it; disposal cleans only issued context",async()=>{
 const f=fixture(),first=f.session();try{
  await first.read();const old=first.review();assert.ok(old);f.holdDiscard();first.cancelReview();
  const second=f.session();await second.read();const next=second.review();assert.ok(next);assert.notEqual(next.view.context,old.view.context);
  f.releaseDiscard();await Promise.resolve();assert.equal(second.canSubmit(next),true);assert.equal(f.issued.has(next.view.context!),true);
  second.dispose();assert.equal(f.issued.has(next.view.context!),false);
 }finally{f.dispose();}
});
test("one final owns immutable original receipt; unknown persists across close, remount, scope ABA and status",async()=>{
 const f=fixture(),s=f.session();try{
  await s.read();const action=s.review();assert.ok(action);f.next("unknown");await s.perform(action);await s.perform(action);
  assert.equal(f.calls.filter(c=>c.method==="leaveChat").length,1);assert.equal(s.snapshot().receipts[0].phase,"unknown");
  const id=s.snapshot().receipts[0].id;s.dispose();const remount=f.session();assert.equal(remount.snapshot().receipts[0].accountLabel,action.view.accountLabel);
  f.access.scope="replacement";remount.invalidate();f.access.scope="original-owner";assert.equal(remount.snapshot().receipts[0].phase,"unknown");
  f.status("acknowledged");await remount.status(id);assert.equal(remount.snapshot().receipts[0].phase,"unknown");
  assert.equal(f.calls.filter(c=>c.method==="leaveChat").length,1);assert.equal(f.calls.filter(c=>c.method==="chatLeaveStatus").length,1);
 }finally{f.dispose();}
});
test("lost final and external invalidation remain unknown even if original late response is acknowledged",async()=>{
 for(const mode of ["lost","holdFinal"] as const){const f=fixture(),s=f.session();try{
  await s.read();const action=s.review();assert.ok(action);f.next(mode);const pending=s.perform(action);
  if(mode==="holdFinal"){f.notice();f.release();}await pending;
  assert.equal(s.snapshot().receipts[0].phase,"unknown");assert.equal(f.calls.filter(c=>c.method==="leaveChat").length,1);
 }finally{f.dispose();}}
});
test("original deadline/method identity and shared64 ledger refuse new leave without evicting unknown",async()=>{
 const f=fixture(),s=f.session();try{
  await s.read();const action=s.review();assert.ok(action);f.advance(60000);assert.equal(s.canSubmit(action),false);s.cancelReview();
  f.advance(0);await s.read();const next=s.review();assert.ok(next);f.next("unknown");await s.perform(next);
  const ledger=groupActionLedger(f.client);for(let n=1;n<64;n++)assert.equal(ledger.reserveProof({}),true);
  const reads=f.calls.filter(c=>c.method==="reviewChatLeave").length;await s.read();assert.equal(f.calls.filter(c=>c.method==="reviewChatLeave").length,reads);assert.equal(s.snapshot().receipts[0].phase,"unknown");
  const independent=f.session();assert.equal(chatSettingsWork(f.client).busy(thread.accountId),false);assert.equal(independent.canRead(),false);
 }finally{f.dispose();}
});
test("existing scoped getter allows exactly one own notice per actual read transition, never another panel busy",()=>{
 let reading=false;const listeners=new Set<()=>void>();const guard=chatNoticeRead(thread,()=>reading,listener=>{listeners.add(listener);return()=>{listeners.delete(listener);};});
 const event:CoreChange={kind:"chatInvalidated",accountId:thread.accountId,chatId:thread.chatId};
 assert.equal(guard.consume(event),false);reading=true;listeners.forEach(f=>f());assert.equal(guard.consume(event),true);assert.equal(guard.consume(event),false);
 reading=false;listeners.forEach(f=>f());reading=true;listeners.forEach(f=>f());assert.equal(guard.consume({...event,chatId:"other"}),false);assert.equal(guard.consume(event),true);assert.equal(guard.consume(event),false);reading=false;listeners.forEach(f=>f());assert.equal(guard.consume(event),false,"idle views never ignore an external notice");guard.dispose();
});
class Socket {
 protocol="ch-core-v1";sent:Record<string,unknown>[]=[];onopen?:()=>void;onclose?:()=>void;onmessage?:(e:{data:string})=>void;
 send(raw:string){this.sent.push(JSON.parse(raw));}close(){this.onclose?.();}receive(value:unknown){this.onmessage?.({data:JSON.stringify(value)});}open(){this.onopen?.();this.receive({ready:true});}
}
test("socket and Tauri core_request expose four closed operations; malformed response and late ACK cannot heal unknown",async()=>{
 for(const transport of ["socket","tauri"]){const requests:unknown[]=[];let socket:Socket|undefined,stop=()=>{};let value:unknown=review();
  const client=transport==="tauri"?createNativeClient(async(command,args)=>{assert.equal(command,"core_request");assert.deepEqual(Object.keys(args),["raw"]);requests.push(JSON.parse(args.raw as string));return {ok:true,value};}):createBrowserClient("synthetic",()=>{socket=new Socket();return socket as unknown as WebSocket;});
  if(transport==="socket"){const watching=client.subscribe(()=>{});socket!.open();stop=await watching;}
  async function response<T>(pending:Promise<T>,next:unknown){if(socket){requests.push((socket.sent.at(-1) as {request:unknown}).request);socket.receive({id:socket.sent.at(-1)!.id,reply:{ok:true,value:next}});}return pending;}
  try{
   assert.deepEqual(await response(client.reviewChatLeave({thread}),review()),review());
   value=null;assert.equal(await response(client.discardChatLeave({thread,context:token(1)}),null),null);
   value=receipt("unknown");assert.deepEqual(await response(client.leaveChat({thread,context:token(1)}),receipt("unknown")),receipt("unknown"));
   value=receipt("acknowledged");await assert.rejects(response(client.chatLeaveStatus({attempt:token(900)}),receipt("acknowledged")));
   assert.equal(requests.length,4);
  }finally{stop();socket?.close();}
 }
 for(const invalid of [{...review(),context:"proof"},{...review(),kind:null},{...review(),canLeave:false},'{"ok":true,"value":{"thread":{},"attempt":"a","status":"pending","status":"acknowledged"}}']){
  const client=createNativeClient(async()=>typeof invalid==="string"?invalid:{ok:true,value:invalid});await assert.rejects(client.reviewChatLeave({thread}));
 }
});

test("dispose/reactivate fences an original held read and method identity cannot transfer a review",async()=>{
 const f=fixture(),s=f.session();try{
  f.next("holdRead");const original=s.read();s.dispose();s.activate();f.release();await original;assert.equal(s.review(),null);assert.equal(f.issued.size,0);
  await s.read();const next=s.review();assert.ok(next);f.client.reviewChatLeave=async()=>review({context:token(80)});assert.equal(s.canSubmit(next),false);await s.perform(next);assert.equal(f.calls.filter(c=>c.method==="leaveChat").length,0);
 }finally{f.dispose();}
});
test("actual member watcher preserves one own notice but refuses second same-scope late publication",async()=>{
 for(const second of [false,true]){const f=fixture();let release:()=>void=()=>{};f.client.listChatMembers=async()=>{f.notice();await new Promise<void>(resolve=>{release=resolve;});return {thread:{...thread},filter:"all",items:[],total:"0",nextCursor:null};};
  const pages=memberPages(f.client,thread),watcher=watchMembers(f.client,thread,pages,()=>{},()=>true);
  try{await new Promise<void>(resolve=>setImmediate(resolve));assert.equal(pages.snapshot().busy,true);if(second)f.notice();release();await new Promise<void>(resolve=>setImmediate(resolve));assert.equal(pages.snapshot().loaded,!second);assert.equal(pages.snapshot().busy,false);}
  finally{watcher.dispose();f.dispose();}
 }
});

test("guaranteed own leave notice may follow reply; one expectation survives, second external still revokes",async()=>{
 const f=fixture(),s=f.session();try{
  f.next("lateNotice");await s.read();assert.equal(s.review(),null);assert.equal(s.canRead(),false);
  f.releaseNotice();const action=s.review();assert.ok(action);assert.equal(s.canSubmit(action),true);f.notice();assert.equal(s.canSubmit(action),false);
  await s.read();const next=s.review();assert.ok(next);f.next("lateFinal");await s.perform(next);assert.equal(s.snapshot().receipts[0].phase,"acknowledged");assert.equal(s.canRead(),false);f.releaseNotice();assert.equal(s.canRead(),true);
 }finally{f.dispose();}
});

test("pending leave disables related flag refresh after RPC response until original status settles",async()=>{
 const f=fixture();let refreshes=0;f.client.refreshChatFlags=async()=>{++refreshes;throw {code:"unavailable"};};const s=f.session(),flags=flagSession(f.client,"telegram",thread,()=>flagPermissions(plugin,account,thread));try{
  await s.read();const action=s.review();assert.ok(action);f.status("pending");await s.perform(action);assert.equal(flags.state().busy,true);
  await flags.refresh();assert.equal(refreshes,0);f.status("unknown");await s.status(s.snapshot().receipts[0].id);assert.equal(flags.state().busy,false);
 }finally{f.dispose();}
});
