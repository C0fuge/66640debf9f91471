import { createBrowserClient } from "../src/core/adapters/browser";
import assert from "node:assert/strict";
import test from "node:test";
import type { CoreChange,CoreClient,PinnedOrderReceipt,PinnedOrderView } from "../src/core";
import { createNativeClient } from "../src/core/adapters/native";
import { createClient,isChange } from "../src/core/adapters/client";
import { pinnedSupported,validPinnedView,validPinnedParams,validPinnedReceipt } from "../src/core/pinnedOrder";
import { pinnedOrderEditor,pinnedOrderLedger,type PinnedOrderClient } from "../src/components/accounts/pinnedOrder";
const accountId="synthetic",context="a".repeat(32),attempt="e".repeat(32);
const view=():PinnedOrderView=>({accountId,accountLabel:"Original <account> & 😀",folder:"inbox",context,canReorder:true,items:[{itemId:"b".repeat(32),label:"First <literal>",kind:"user"},{itemId:"c".repeat(32),label:"Second & 😀",kind:"broadcast"}]});
const receipt=(status:PinnedOrderReceipt["status"]="acknowledged"):PinnedOrderReceipt=>({accountId,attempt,status});
const tick=async()=>{for(let i=0;i<20;i++)await Promise.resolve();};
function fixture(){const listeners=new Set<(change:CoreChange)=>void>(),calls:string[]=[],discarded:string[]=[];let source=view(),final:PinnedOrderReceipt["status"]|"lost"="acknowledged",late=false,held:(()=>void)|null=null,hold=false;
 const emit=(change:CoreChange)=>listeners.forEach(f=>f(change));
 const client:PinnedOrderClient={subscribe:async(f:(change:CoreChange)=>void)=>{listeners.add(f);return()=>{listeners.delete(f);};},
  reviewPinnedOrder:async()=>{calls.push("read");const current=structuredClone(source);if(!late)emit({kind:"pinnedOrderInvalidated",accountId});if(hold)await new Promise<void>(resolve=>{held=resolve;});return current;},
  discardPinnedOrder:async(p:{accountId:string;context:string})=>{calls.push("discard");discarded.push(p.context);return null;},
  reorderPinnedChats:async(p:{accountId:string;context:string;itemIds:string[]})=>{calls.push("final");assert.deepEqual(p,{accountId,context,itemIds:[view().items[1].itemId,view().items[0].itemId]});emit({kind:"pinnedOrderInvalidated",accountId});if(final==="lost")throw Error();return receipt(final);},
  pinnedOrderStatus:async()=>{calls.push("status");return receipt(final==="lost"?"unknown":final);},
 };
 const session=pinnedOrderEditor(client,accountId);session.attach();
 return {client,session,calls,discarded,emit,source:(v:PinnedOrderView)=>{source=v;},late:()=>{late=true;},hold:()=>{hold=true;},release:()=>{held?.();},final:(v:typeof final)=>{final=v;}};
}
test("genuine adapter/controller baseline preserves complete top-first order and submits one changed permutation",async()=>{
 const calls:unknown[]=[];const client=createClient(async request=>{calls.push(request);return {ok:true,value:request.method==="reviewPinnedOrder"?view():receipt()};},async()=>()=>{});
 const state=pinnedOrderEditor(client,accountId);state.attach();await tick();assert.deepEqual(calls,[]);await state.read();assert.deepEqual(state.snapshot().order,view().items);assert.equal(state.canReview(),false);
 state.move(0,1);assert.equal(state.canReview(),true);state.freeze();assert.deepEqual(state.snapshot().review?.order.map(i=>i.label),["Second & 😀","First <literal>"]);await state.apply();
 assert.deepEqual(calls,[{method:"reviewPinnedOrder",params:{accountId}},{method:"reorderPinnedChats",params:{accountId,context,itemIds:[view().items[1].itemId,view().items[0].itemId]}}]);assert.equal(state.ledger.receipts[0].status,"acknowledged");state.dispose();
});
test("closed bounds reject extra fields, duplicate opaque items, unsupported kind and lossy false results",()=>{
 assert.equal(validPinnedView(view(),accountId),true);assert.equal(validPinnedView({...view(),canReorder:false,items:[],context:null},accountId),true);
 for(const source of [{...view(),extra:true},{...view(),items:[...view().items,view().items[0]]},{...view(),items:[{...view().items[0],kind:"channel"},view().items[1]]},{...view(),folder:"archive"},{...view(),items:[]},{...view(),canReorder:false},{...view(),accountLabel:"\ud800"},{...view(),accountLabel:"x".repeat(32769)},{...view(),items:Array.from({length:65},(_,i)=>({...view().items[0],itemId:i.toString(16).padStart(32,"0")}))}])assert.equal(validPinnedView(source,accountId),false);
 assert.equal(validPinnedView({...view(),items:Array.from({length:64},(_,i)=>({...view().items[0],itemId:i.toString(16).padStart(32,"0"),label:"😀".repeat(8192)}))},accountId),false);
 assert.equal(validPinnedReceipt({...receipt(),status:"refused"}),false);assert.equal(validPinnedParams("reorderPinnedChats",{accountId,context,itemIds:["b".repeat(32),"b".repeat(32)]}),false);assert.equal(isChange({kind:"pinnedOrderInvalidated",accountId}),true);assert.equal(isChange({kind:"pinnedOrderInvalidated",accountId,context}),false);
 assert.equal(pinnedSupported({pluginId:"x",name:"x",phase:"running",brandColor:null,authMethods:[],settingsSchema:null,negotiatedApi:{major:1,minor:14},capabilities:{"chat.reorder_pinned.preview":true,"chat.reorder_pinned":{review_profile:1,folder:"inbox",force:false}}}),true);
});
test("own notice can arrive after reply; second external event fences held read and exact late cleanup",async()=>{
 const f=fixture();f.late();await tick();await f.session.read();assert.equal(f.session.snapshot().stale,false);f.emit({kind:"pinnedOrderInvalidated",accountId});assert.equal(f.session.snapshot().stale,false);
 f.emit({kind:"pinnedOrderInvalidated",accountId:"unrelated"});assert.equal(f.session.snapshot().stale,false);
 f.emit({kind:"pinnedOrderInvalidated",accountId});assert.equal(f.session.snapshot().stale,true);assert.equal(f.session.snapshot().view,null,"matching external notice synchronously revokes after the delayed own notice was consumed");
 f.hold();f.source({...view(),context:"d".repeat(32)});const held=f.session.read();f.emit({kind:"pinnedOrderInvalidated",accountId});f.emit({kind:"pinnedOrderInvalidated",accountId});f.release();await held;assert.equal(f.session.snapshot().view,null);assert.ok(f.discarded.includes("d".repeat(32)));assert.equal(f.calls.includes("final"),false);f.session.dispose();
});
test("pending disables another final; unknown, ACK and loss survive remount/ABA with only manual pure status",async()=>{
 for(const status of ["pending","unknown","acknowledged","lost"] as const){const f=fixture();f.final(status);await tick();await f.session.read();f.session.move(0,1);f.session.freeze();await f.session.apply();const before=[...f.calls];f.session.dispose();
  f.emit({kind:"account",accountId});f.emit({kind:"reset"});const reopened=pinnedOrderEditor({...f.client},accountId);reopened.attach();assert.equal(pinnedOrderLedger({...f.client}),f.session.ledger);assert.deepEqual(f.calls,before);const row=reopened.ledger.receipts[0];assert.equal(reopened.ledger.receipts[0].status,status==="lost"?"unknown":status);assert.equal(row.accountLabel,view().accountLabel);assert.deepEqual(row.submitted.map(i=>i.itemId),[view().items[1].itemId,view().items[0].itemId]);
  if(status!=="lost"){await reopened.ledger.check(row);assert.equal(f.calls.at(-1),"status");}else assert.equal(row.attempt,null);
  await reopened.read();reopened.move(0,1);assert.equal(reopened.canReview(),status!=="pending");assert.equal(f.calls.filter(v=>v==="final").length,1);assert.equal(reopened.ledger.receipts[0].status,status==="lost"?"unknown":status);reopened.dispose();
 }
});
test("native transport guards snapshot request, reject duplicate/trailing/overbound final and never replay",async()=>{
 const calls:unknown[]=[];let release!:(value:unknown)=>void;const client=createNativeClient(async(command,args)=>{assert.equal(command,"core_request");calls.push(JSON.parse(String(args.raw)));return await new Promise(resolve=>{release=resolve;});});
 const params={accountId,context,itemIds:view().items.map(i=>i.itemId).reverse()};const pending=client.reorderPinnedChats(params);params.itemIds.reverse();assert.deepEqual(calls,[{method:"reorderPinnedChats",params:{accountId,context,itemIds:view().items.map(i=>i.itemId).reverse()}}]);
 release(`{"ok":true,"value":{"accountId":"synthetic","attempt":"${attempt}","status":"acknowledged","status":"unknown"}}`);await assert.rejects(pending,(cause:{outcomeUnknown?:boolean;retrySafe?:boolean})=>cause.outcomeUnknown===true&&cause.retrySafe===false);assert.equal(calls.length,1);
 for(const value of [{ok:true,value:{...receipt(),raw:"private"}}," ".repeat(132*1024+1)]){const malformed=createNativeClient(async()=>value);await assert.rejects(malformed.reorderPinnedChats({accountId,context,itemIds:view().items.map(i=>i.itemId).reverse()}));}
});
test("genuine profile admission fences pinned before await while old status/discard remain pure",async()=>{
 let release!:(value:unknown)=>void;const client=createClient(async request=>request.method==="reviewPinnedOrder"?{ok:true,value:view()}:await new Promise(resolve=>{release=resolve;}),async()=>()=>{});const state=pinnedOrderEditor(client,accountId);state.attach();await tick();await state.read();
 const status=client.ownProfileUpdateStatus({attempt});assert.equal(state.snapshot().stale,false);release({ok:true,value:{accountId,userId:"1",attempt,status:"unknown"}});await status;
 const cleanup=client.discardOwnProfileUpdate({accountId,context});assert.equal(state.snapshot().stale,false);release({ok:true,value:null});await cleanup;
 const genuine=client.getOwnProfile({accountId});assert.equal(state.snapshot().stale,true);release({ok:false,error:{code:"unavailable"}});await assert.rejects(genuine);state.dispose();
});

test("review is an immutable snapshot, caller result mutation and client method replacement cannot substitute order",async()=>{
 const f=fixture();await tick();await f.session.read();f.session.move(0,1);f.session.freeze();const visible=f.session.snapshot();visible.review!.order.reverse();visible.view!.items[0].label="replacement";assert.equal(f.session.snapshot().review!.order[0].label,"Second & 😀");
 f.client.reorderPinnedChats=async()=>receipt();assert.equal(f.session.canReview(),false);await f.session.apply();assert.equal(f.calls.includes("final"),false);f.session.dispose();
});
test("ready subscription precedes explicit read, reset fences held response, no automatic read on reactivation",async()=>{
 let ready!:(stop:()=>void)=>void;const f=fixture();f.session.dispose();const client={...f.client,reviewPinnedOrder:async()=>view(),subscribe:async()=>await new Promise<()=>void>(resolve=>{ready=resolve;})};const state=pinnedOrderEditor(client,accountId);state.attach();await state.read();assert.equal(state.snapshot().view,null);ready(()=>{});await tick();assert.equal(state.snapshot().view,null);await state.read();assert.notEqual(state.snapshot().view,null);state.dispose();state.attach();assert.equal(state.snapshot().view,null);state.dispose();
});
class Socket {
 protocol="ch-core-v1";sent:Record<string,unknown>[]=[];onopen?:()=>void;onclose?:()=>void;onmessage?:(e:{data:string})=>void;
 send(raw:string){this.sent.push(JSON.parse(raw));}close(){this.onclose?.();}receive(value:unknown){this.onmessage?.({data:JSON.stringify(value)});}open(){this.onopen?.();this.receive({ready:true});}
}
test("actual socket and Tauri routes carry exactly four closed operations and retain pure cleanup/status",async()=>{
 for(const transport of ["socket","tauri"]){let socket:Socket|undefined,stop=()=>{},value:unknown=view();const requests:unknown[]=[];
  const client=transport==="tauri"?createNativeClient(async(command,args)=>{assert.equal(command,"core_request");requests.push(JSON.parse(String(args.raw)));return {ok:true,value};}):createBrowserClient("synthetic",()=>{socket=new Socket();return socket as unknown as WebSocket;});
  if(transport==="socket"){const watching=client.subscribe(()=>{});socket!.open();stop=await watching;}
  async function response<T>(pending:Promise<T>,next:unknown){if(socket){requests.push(socket.sent.at(-1)?.request);socket.receive({id:socket.sent.at(-1)?.id,reply:{ok:true,value:next}});}return pending;}
  try{assert.deepEqual(await response(client.reviewPinnedOrder({accountId}),view()),view());value=null;assert.equal(await response(client.discardPinnedOrder({accountId,context}),null),null);value=receipt("pending");assert.deepEqual(await response(client.reorderPinnedChats({accountId,context,itemIds:view().items.map(i=>i.itemId).reverse()}),value),value);value=receipt();assert.deepEqual(await response(client.pinnedOrderStatus({attempt}),value),value);assert.equal(requests.length,4);}finally{stop();socket?.close();}
 }
});
test("second editor's genuine own read fences the first editor even while both use shared notice allowances",async()=>{
 const f=fixture();await tick();await f.session.read();f.session.move(0,1);const other=pinnedOrderEditor(f.client,accountId);other.attach();await other.read();assert.equal(f.session.snapshot().view,null);assert.equal(f.session.canReview(),false);assert.equal(other.snapshot().stale,false);other.dispose();f.session.dispose();
});
test("late old read cleanup cannot revoke a newer review or the consumed unknown receipt",async()=>{
 let release!:(value:unknown)=>void,reads=0;const calls:unknown[]=[],unused=new Set<string>();const newer="d".repeat(32);
 const client=createClient(async request=>{calls.push(structuredClone(request));
  if(request.method==="reviewPinnedOrder"){const token=++reads===1?context:newer;unused.add(token);if(reads===1)return await new Promise(resolve=>{release=resolve;});return {ok:true,value:{...view(),context:token}};}
  if(request.method==="discardPinnedOrder"){unused.delete(request.params.context);return {ok:true,value:null};}
  if(request.method==="reorderPinnedChats"){assert.equal(request.params.context,newer);assert.equal(unused.delete(newer),true);return {ok:true,value:receipt("unknown")};}
  throw Error();
 },async()=>()=>{});
 const old=pinnedOrderEditor(client,accountId);old.attach();await tick();const held=old.read();old.dispose();const current=pinnedOrderEditor(client,accountId);current.attach();await current.read();current.move(0,1);current.freeze();release({ok:true,value:view()});await held;await tick();assert.equal(current.snapshot().review?.view.context,newer);assert.equal(unused.has(newer),true);
 await current.apply();await client.discardPinnedOrder({accountId,context});assert.equal(current.ledger.receipts[0].status,"unknown");assert.equal(current.ledger.receipts[0].attempt,attempt);assert.equal(unused.size,0);assert.equal(calls.length,5);current.dispose();
});
test("finite ledger refuses the 65th attempt before dispatch and never evicts unknown receipts",async()=>{
 const f=fixture();let writes=0;f.client.reorderPinnedChats=async()=>({...receipt("unknown"),attempt:(++writes).toString(16).padStart(32,"0")});const ledger=f.session.ledger;const review={view:view(),order:[...view().items].reverse()};
 for(let index=0;index<64;++index)await ledger.apply(review);const original=ledger.receipts;await assert.rejects(ledger.apply(review));assert.equal(writes,64);assert.deepEqual(ledger.receipts,original);assert.equal(ledger.receipts.length,64);assert.equal(ledger.receipts.every(row=>row.status==="unknown"),true);f.session.dispose();
});
test("one local own admission never suppresses a second synchronous reentrant sibling admission",async()=>{
 let client:CoreClient;const discarded:string[]=[];client=createClient(async request=>{
  if(request.method==="reviewPinnedOrder"){void client.getOwnProfile({accountId}).catch(()=>{});return {ok:true,value:view()};}
  if(request.method==="discardPinnedOrder"){discarded.push(request.params.context);return {ok:true,value:null};}
  return {ok:false,error:{code:"unavailable"}};
 },async()=>()=>{});
 const state=pinnedOrderEditor(client,accountId);state.attach();await tick();await state.read();await tick();assert.equal(state.snapshot().view,null);assert.equal(state.snapshot().stale,true);assert.deepEqual(discarded,[context]);state.dispose();
});
