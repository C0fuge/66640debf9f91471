import assert from "node:assert/strict";
import test from "node:test";
import type { AccountSummary,ChatSummary,ClearHistoryReceipt,ClearHistoryReview,CoreChange,CoreClient,JsonObject,PluginSummary,ThreadKey } from "../src/core";
import { createClient,isChange } from "../src/core/adapters/client";
import { createBrowserClient } from "../src/core/adapters/browser";
import { createNativeClient } from "../src/core/adapters/native";
import { parseUniqueJson } from "../src/core/adapters/uniqueJson";
import { validClearParams,validClearReceipt,validClearReview } from "../src/core/clearHistory";
import { clearHistoryAccess,clearHistorySession } from "../src/components/clearHistory";
import { groupActionLedger } from "../src/components/groups/groupActionLedger";
import { chatSettingsWork } from "../src/components/chatSettingsWork";
const thread:ThreadKey={accountId:"account",chatId:"42",topicId:null};
const review=(patch:Partial<ClearHistoryReview>={}):ClearHistoryReview=>({thread:{...thread},accountLabel:"Synthetic account",peerLabel:"Synthetic human",kind:"dm",boundaryId:"123",context:"opaque-app-context",canClear:true,...patch});
const receipt=(status:ClearHistoryReceipt["status"]="acknowledged"):ClearHistoryReceipt=>({thread:{...thread},attempt:"safe-attempt",status});
const core=(methods:Partial<CoreClient>)=>({refreshChatFlags:async()=>{throw {code:"unsupported"};},...methods}) as CoreClient;
const access={read:true,scope:"original-owner"};
function session(client:CoreClient,getAccess=()=>access,clock?:()=>number){const state=clearHistorySession(client,thread,getAccess,clock);state.activate();return state;}
class Socket {
 protocol="ch-core-v1";sent:Record<string,unknown>[]=[];onopen?:()=>void;onclose?:()=>void;onmessage?:(e:{data:string})=>void;
 send(raw:string){this.sent.push(JSON.parse(raw));}close(){this.onclose?.();}receive(value:unknown){this.onmessage?.({data:JSON.stringify(value)});}open(){this.onopen?.();this.receive({ready:true});}
}
test("closed review requires all concrete fields or all unavailable nulls, bounded canonical scalars",()=>{
 assert.equal(validClearReview(review(),thread),true);
 assert.equal(validClearReview(review({peerLabel:null,kind:null,boundaryId:null,context:null,canClear:false}),thread),true);
 for(const field of Object.keys(review())){const bad={...review()} as Record<string,unknown>;delete bad[field];assert.equal(validClearReview(bad,thread),false,field);}
 for(const bad of [{...review(),extra:null},review({canClear:false}),review({kind:null}),review({context:null}),review({peerLabel:"\u202eunsafe"}),review({accountLabel:"x".repeat(32769)}),review({thread:{...thread,topicId:"topic"}})])assert.equal(validClearReview(bad,thread),false);
 for(const boundaryId of ["0","01","-1","2147483648","1.0"," 1","1e2",1,true,null])assert.equal(validClearReview({...review(),boundaryId},thread),false);
 for(const params of [{thread,confirmed:true},{thread,boundaryId:"123"},{thread,context:"opaque",revoke:false},{thread,context:"opaque",topicId:null},{thread:{accountId:"account",chatId:"42"}},{thread:{...thread,topicId:"topic"}}])assert.equal(validClearParams("clearHistory",params),false);
 assert.equal(validClearParams("reviewClearHistory",{thread}),true);assert.equal(validClearParams("clearHistory",{thread,context:"opaque"}),true);assert.equal(validClearParams("clearHistoryStatus",{attempt:"safe-attempt"}),true);
 for(const bad of [{...receipt(),confirmed:true},{...receipt(),status:"success"},{...receipt(),attempt:1},{...receipt(),thread:{...thread,topicId:"topic"}},{thread,attempt:"safe-attempt"}])assert.equal(validClearReceipt(bad,thread),false);
});
test("original raw duplicate names and escaped aliases never collapse into consent",()=>{
 for(const raw of ['{"context":"a","context":"b"}','{"thread":{"accountId":"a","accountId":"b"}}','{"context":"a","con\\u0074ext":"b"}','{"ok":true,"value":{"thread":{},"status":"pending","status":"acknowledged"}}'])assert.throws(()=>parseUniqueJson(raw));
 assert.deepEqual(parseUniqueJson('{"a":[1,null,{"context":"opaque"}]}'),{a:[1,null,{context:"opaque"}]});
});
test("socket and Tauri expose only three typed exact operations and retain the same safe receipt",async()=>{
 for(const transport of ["socket","tauri"]){
  const requests:unknown[]=[];let client:CoreClient,stop=()=>{},socket:Socket|undefined;
  if(transport==="tauri")client=createNativeClient(async(command,args)=>{assert.equal(command,"clear_history_request");assert.deepEqual(Object.keys(args),["raw"]);const request=JSON.parse(args.raw as string);requests.push(request);return {ok:true,value:request.method==="reviewClearHistory"?review():receipt()};});
  else{socket=new Socket();client=createBrowserClient("synthetic",()=>socket as unknown as WebSocket);const subscribing=client.subscribe(()=>{});socket.open();stop=await subscribing;}
  async function response<T>(work:Promise<T>,value:unknown){if(socket){requests.push((socket.sent.at(-1) as {request:unknown}).request);socket.receive({id:socket.sent.at(-1)!.id,reply:{ok:true,value}});}return work;}
  assert.deepEqual(await response(client.reviewClearHistory({thread}),review()),review());
  assert.deepEqual(await response(client.clearHistory({thread,context:"opaque-app-context"}),receipt()),receipt());
  assert.deepEqual(await response(client.clearHistoryStatus({attempt:"safe-attempt"}),receipt()),receipt());
  assert.deepEqual(requests,[{method:"reviewClearHistory",params:{thread}},{method:"clearHistory",params:{thread,context:"opaque-app-context"}},{method:"clearHistoryStatus",params:{attempt:"safe-attempt"}}]);
  await assert.rejects(client.clearHistory({thread,context:"opaque",boundaryId:"123"} as Parameters<CoreClient["clearHistory"]>[0]),{code:"invalid_request"});assert.equal(requests.length,3);stop();socket?.close();
 }
});
test("both transports reject malformed required-null results, scalar coercion and raw duplicate receipts",async()=>{
 for(const bad of [review({canClear:false}),{...review(),readId:1},{...review(),boundaryId:123}, {...receipt(),context:"proof"},'{"ok":true,"value":{"thread":{"accountId":"account","chatId":"42","topicId":null},"attempt":"a","status":"pending","status":"acknowledged"}}']){
  const name=typeof bad==="string"||"attempt" in bad?"clearHistory":"reviewClearHistory";
  const native=createNativeClient(async()=>typeof bad==="string"?bad:{ok:true,value:bad});
  await assert.rejects(name==="clearHistory"?native.clearHistory({thread,context:"opaque"}):native.reviewClearHistory({thread}));
  const socket=new Socket(),browser=createBrowserClient("synthetic",()=>socket as unknown as WebSocket),sub=browser.subscribe(()=>{});socket.open();const stop=await sub;
  const result=name==="clearHistory"?browser.clearHistory({thread,context:"opaque"}):browser.reviewClearHistory({thread});
  if(typeof bad==="string")socket.onmessage?.({data:'{"id":"'+socket.sent.at(-1)!.id+'","reply":'+bad+'}'});else socket.receive({id:socket.sent.at(-1)!.id,reply:{ok:true,value:bad}});
  await assert.rejects(result);stop();socket.close();
 }
});
test("gate requires live API1.11 exact self-only capability and whole ordinary chat; no generic delete capability",()=>{
 const account:AccountSummary={accountId:"account",pluginId:"telegram",label:"Synthetic",enabled:true,phase:"running",state:"connected",reconnecting:false};
 const plugin:PluginSummary={pluginId:"telegram",name:"Telegram",brandColor:null,phase:"running",authMethods:[],settingsSchema:null,negotiatedApi:{major:1,minor:11},capabilities:{"chat.get":true,"chat.clear":{revoke:false,review_profile:1}}};
 const row={thread,kind:"private",isForum:false} as ChatSummary,client=core({reviewClearHistory:async()=>review(),clearHistory:async()=>receipt(),clearHistoryStatus:async()=>receipt()});
 assert.equal(clearHistoryAccess(client,account,plugin,row).read,true);
 const invalidCapabilities:(boolean|JsonObject)[]=[true,{revoke:false},{revoke:false,review_profile:true},{revoke:true,review_profile:1},{revoke:false,review_profile:1,extra:true}];
 for(const cap of invalidCapabilities)assert.equal(clearHistoryAccess(client,account,{...plugin,capabilities:{"chat.get":true,"chat.clear":cap}},row).read,false);
 for(const kind of ["channel","supergroup","secret","saved"])assert.equal(clearHistoryAccess(client,account,plugin,{...row,kind}).read,false);
 assert.equal(clearHistoryAccess(client,account,plugin,{...row,thread:{...thread,topicId:"topic"}}).read,false);
 assert.equal(clearHistoryAccess(client,{...account,reconnecting:true},plugin,row).read,false);
 assert.equal(clearHistoryAccess(client,account,{...plugin,negotiatedApi:{major:1,minor:10}},row).read,false);
});
test("exact original review only, cancel consumes context, drift and failed equal replacement revoke without replay",async()=>{
 let reads=0,writes=0,fail=false,current={...access};const client=core({reviewClearHistory:async()=>{++reads;if(fail)throw {code:"unavailable"};return review();},clearHistory:async()=>{++writes;return receipt();}}),state=session(client,()=>current);
 await state.read();const original=state.review()!;await state.perform({...original});assert.equal(writes,0);state.cancelReview();await state.perform(original);assert.equal(writes,0);assert.equal(state.canReview(),false);
 await state.read();const sibling=state.review()!;await chatSettingsWork(client).run(thread.accountId,async()=>null);await state.perform(sibling);assert.equal(writes,0);
 await state.read();const changed=state.review()!;current={read:true,scope:"replacement"};assert.equal(state.canSubmit(changed),false);current={...access};fail=true;await state.read();assert.equal(state.canReview(),false);fail=false;await state.read();await state.perform(state.review()!);assert.equal(writes,1);assert.equal(state.snapshot().receipts[0].phase,"acknowledged");await state.perform(changed);assert.equal(writes,1);assert.equal(reads,5);state.dispose();
});
test("A0 monotonic sixty seconds includes original read latency, review and status never renew it",async()=>{
 let now=1000,release!:(v:ClearHistoryReview)=>void;const client=core({reviewClearHistory:()=>new Promise(resolve=>{release=resolve;})}),state=session(client,()=>access,()=>now),pending=state.read();now=60_999;release(review());await pending;assert.equal(state.canReview(),true);const original=state.review()!;now=61_000;assert.equal(state.canSubmit(original),false);state.dispose();
 now=0;const expired=session(core({reviewClearHistory:async()=>{now=60_000;return review();}}),()=>access,()=>now);await expired.read();assert.equal(expired.snapshot().view,null);expired.dispose();
});
test("shared pending and unknown receipts survive remount/A-B-A; status only observes one original attempt, never heals unknown",async()=>{
 let finish!:(v:ClearHistoryReceipt)=>void,reads=0,writes=0,statuses=0;const client=core({reviewClearHistory:async()=>{++reads;return review();},clearHistory:()=>{++writes;return new Promise(resolve=>{finish=resolve;});},clearHistoryStatus:async({attempt})=>{assert.equal(attempt,"safe-attempt");++statuses;return receipt(statuses===1?"unknown":"acknowledged");}}),first=session(client);
 await first.read();const pending=first.perform(first.review()!);first.dispose();const remount=session(client);assert.equal(remount.snapshot().receipts[0].phase,"pending");await remount.read();assert.equal(reads,1);finish(receipt("pending"));await pending;
 const id=remount.snapshot().receipts[0].id;await remount.status(id);assert.equal(remount.snapshot().receipts[0].phase,"unknown");await remount.status(id);assert.equal(remount.snapshot().receipts[0].phase,"unknown");assert.equal(reads,1);assert.equal(writes,1);remount.dispose();const returned=session(client);await returned.read();assert.equal(returned.snapshot().receipts[0].phase,"unknown");assert.equal(reads,2);returned.dispose();
});
test("lost caller and malformed final never acknowledge; shared family capacity protects pending/unknown receipts",async()=>{
 for(const result of [null,{},true,{...receipt(),status:"success"}]){const state=session(core({reviewClearHistory:async()=>review(),clearHistory:async()=>result as ClearHistoryReceipt}));await state.read();await state.perform(state.review()!);assert.equal(state.snapshot().receipts[0].phase,"unknown");state.dispose();}
 const client=core({reviewClearHistory:async()=>review(),clearHistory:async()=>receipt()}),ledger=groupActionLedger(client);
 for(let index=0;index<63;++index)ledger.admit({thread:{accountId:"other",chatId:String(index),topicId:null},field:"title",value:"safe",targetLabel:"Synthetic",phase:"unknown",notice:""});
 const state=session(client);await state.read();const original=state.review()!;assert.equal(ledger.capacityBlocked(),true);await state.perform(original);assert.equal(ledger.receipts.length,64);assert.equal(ledger.receipts.filter(r=>r.phase==="unknown").length,63);assert.doesNotMatch(JSON.stringify(ledger.history),/opaque-app-context|proof_id|read_id|access_hash/);state.dispose();
});
test("transport admission invalidates clear authority even failed equal getter and malformed sibling",async()=>{
 const client=createClient(async request=>request.method==="reviewClearHistory"?{ok:true,value:review()}:{ok:false,error:{code:"unavailable"}},async()=>()=>{}),state=session(client);
 await state.read();assert.equal(state.canReview(),true);await assert.rejects(client.refreshChatFlags({thread}));assert.equal(state.canReview(),false);
 await state.read();await assert.rejects(client.readGroupPhoto({thread:{...thread,topicId:"topic"}}));assert.equal(state.canReview(),false);state.dispose();
});
test("historyClear rejects delayed generation pages/search/pins/media/navigation/descriptor without native requery",async()=>{
 let listener!:(change:CoreChange)=>void,resolve!:(v:unknown)=>void;
 const client=createClient(()=>new Promise(r=>{resolve=r;}),async callback=>{listener=callback;return()=>{};});const stop=await client.subscribe(()=>{});
 assert.equal(isChange({kind:"historyClear",accountId:"account",chatId:"42"}),true);
 for(const method of ["history","openCachedMessage","search","listPinnedMessages","searchMedia","openCachedMedia"] as const){
  const operation=client[method] as (params:unknown)=>Promise<unknown>;const pending=operation({thread});listener({kind:"historyClear",accountId:"account",chatId:"42"});resolve({ok:true,value:{historyGeneration:"12:0",items:[]}});await assert.rejects(pending,{code:"conflict"});
 }
 const missing=client.history({thread,window:{kind:"latest"},limit:50});resolve({ok:true,value:{items:[]}});await assert.rejects(missing,{code:"conflict"});
 const current=client.history({thread,window:{kind:"latest"},limit:50});resolve({ok:true,value:{historyGeneration:"12:1",items:[]}});await current;
 listener({kind:"historyClear",accountId:"account",chatId:"42"});const old=client.history({thread,window:{kind:"latest"},limit:50});resolve({ok:true,value:{historyGeneration:"12:1",items:[]}});await assert.rejects(old,{code:"conflict"});stop();
});

test("raw App results and safe labels retain byte bounds on both transports",async()=>{
 const raw=JSON.stringify({ok:true,value:review()})+" ".repeat(128*1024);
 const native=createNativeClient(async()=>raw);await assert.rejects(native.reviewClearHistory({thread}));
 const socket=new Socket(),browser=createBrowserClient("synthetic",()=>socket as unknown as WebSocket),sub=browser.subscribe(()=>{});socket.open();const stop=await sub;
 const result=browser.reviewClearHistory({thread});socket.onmessage?.({data:JSON.stringify({id:socket.sent.at(-1)!.id,reply:{ok:true,value:review()}})+" ".repeat(128*1024)});await assert.rejects(result);stop();socket.close();
 assert.equal(validClearReview(review({accountLabel:"я".repeat(16*1024)}),thread),true);assert.equal(validClearReview(review({accountLabel:"я".repeat(16*1024+1)}),thread),false);
});
test("status never accepts a different original thread or heals an irrevocable retained unknown",async()=>{
 let next=receipt("pending"),calls=0;const client=createNativeClient(async()=>{++calls;return {ok:true,value:next};});
 await client.clearHistory({thread,context:"opaque"});next={...receipt("unknown"),thread:{...thread,chatId:"other"}};await assert.rejects(client.clearHistoryStatus({attempt:"safe-attempt"}));next=receipt("unknown");await client.clearHistoryStatus({attempt:"safe-attempt"});next=receipt("acknowledged");await assert.rejects(client.clearHistoryStatus({attempt:"safe-attempt"}));assert.equal(calls,4);
 await assert.rejects(client.clearHistoryStatus({attempt:"replacement-attempt"}),{code:"not_found"});assert.equal(calls,4);
});

test("explicit Cancel consumes locally then issues one existing getter, ignoring late flags without final/status or context adoption",async()=>{
 let getters=0,writes=0,statuses=0,finish!:(value:unknown)=>void;
 const requests:unknown[]=[],client=core({reviewClearHistory:async()=>review(),clearHistory:async()=>{++writes;return receipt();},clearHistoryStatus:async()=>{++statuses;return receipt();},
  refreshChatFlags:params=>{++getters;requests.push(params);return new Promise(resolve=>{finish=resolve as (value:unknown)=>void;});}}),state=session(client);
 await state.read();const original=state.review()!;state.cancelReview();
 assert.equal(getters,1,"getter admission occurs synchronously before Cancel returns");assert.deepEqual(requests,[{thread}]);assert.equal(state.snapshot().view,null);assert.equal(state.canSubmit(original),false);assert.equal(state.snapshot().busy,true);
 state.cancelReview();await state.perform(original);assert.equal(getters,1);assert.equal(writes,0);assert.equal(statuses,0);
 state.dispose();finish({...review(),context:"late getter cannot mint a clear context"});await Promise.resolve();await Promise.resolve();
 const returned=session(client);assert.equal(returned.snapshot().view,null);assert.equal(returned.canReview(),false);assert.equal(getters,1);assert.equal(returned.snapshot().receipts.length,0);returned.dispose();
});
test("abandoning an unused human review revokes once; consumed pending/unknown receipts never cause cancel getters on remount or status",async()=>{
 let getters=0;const client=core({reviewClearHistory:async()=>review(),refreshChatFlags:async()=>{++getters;throw {code:"unsupported"};},clearHistory:async()=>receipt("pending"),clearHistoryStatus:async()=>receipt("unknown")});
 const abandoned=session(client);await abandoned.read();abandoned.review();abandoned.dispose();assert.equal(getters,1);await Promise.resolve();await Promise.resolve();
 const state=session(client);await state.read();await state.perform(state.review()!);assert.equal(getters,1);const id=state.snapshot().receipts[0].id;state.dispose();const remount=session(client);await remount.status(id);assert.equal(remount.snapshot().receipts[0].phase,"unknown");remount.dispose();assert.equal(getters,1);
});
test("Cancel revocation through transport calls existing getter once even when refused, never sending a final or status",async()=>{
 const calls:string[]=[],client=createClient(async request=>{calls.push(request.method);return request.method==="reviewClearHistory"?{ok:true,value:review()}:{ok:false,error:{code:"unsupported"}};},async()=>()=>{}),state=session(client);
 await state.read();state.review();state.cancelReview();assert.deepEqual(calls,["reviewClearHistory","refreshChatFlags"]);await Promise.resolve();await Promise.resolve();assert.equal(state.snapshot().view,null);state.dispose();assert.deepEqual(calls,["reviewClearHistory","refreshChatFlags"]);
});

test("Cancel revocation reaches existing App getter even with four unrelated actual UI jobs held",async()=>{
 let getters=0;const releases:Array<()=>void>=[],client=core({reviewClearHistory:async()=>review(),refreshChatFlags:async()=>{++getters;throw {code:"conflict"};}}),state=session(client);
 await state.read();state.review();const pending=Array.from({length:4},(_,index)=>chatSettingsWork(client).run("unrelated-"+index,()=>new Promise<void>(resolve=>{releases.push(resolve);})));state.cancelReview();
 assert.equal(getters,1);assert.equal(state.snapshot().view,null);releases.forEach(resolve=>resolve());await Promise.all(pending);state.dispose();assert.equal(getters,1);
});
