import assert from "node:assert/strict";
import test from "node:test";
import type { CoreChange,CoreClient,StickerChoice,StickerChoicesView,StickerSource } from "../src/core";
import { createNativeClient } from "../src/core/adapters/native";
import { stickerChoices,stickerWork,validStickerChoices,watchStickerChoices,type StickerIntent } from "../src/components/accounts/stickerChoices";
const account="owner",item=(stickerId="opaque-original"):StickerChoice=>({stickerId,emoji:"Literal <sticker> 😀",format:"static",width:null,height:0});
const view=(source:StickerSource="recent",accountId=account):StickerChoicesView=>({accountId,source,items:[item()],coverage:"prefix",clipContext:null,actionContext:"original-proof",previewContext:null,sendContext:null,choicePackContext:null});
const core=(values:Partial<CoreClient>)=>values as CoreClient,intent=(favorite=true,accountId=account):StickerIntent=>({accountId,stickerId:"opaque-original",actionContext:"original-proof",favorite});
const tick=async()=>{for(let index=0;index<30;++index)await Promise.resolve();};

test("sticker safe projection has exactly five observations and nullable fields, no membership/path/ext authority",()=>{
  assert.equal(validStickerChoices(view(),account,"recent"),true);assert.equal(validStickerChoices({...view("favorites"),actionContext:null},account,"favorites"),true);
  const first=item();for(const value of [{...view(),source:"favorites"},{...view(),coverage:"complete"},{...view(),accountId:"other"},{...view(),actionContext:undefined},{...view(),previewContext:undefined},{...view(),sendContext:undefined},
    {...view(),items:[first,first]},{...view(),items:[{...first,emoji:undefined}]},{...view(),items:[{...first,width:undefined}]},{...view(),items:[{...first,height:9007199254740992}]},
    {...view(),items:[{...first,format:["static"]}]},{...view(),items:[{...first,format:"future"}]},{...view(),items:[{...first,path:"file:///private"}]},{...view(),items:[{...first,isFavorite:false}]},
    {...view(),items:[{...first,emoji:"\ud800"}]},{...view(),items:[{...first,emoji:"é".repeat(2049)}]},{...view(),ext:{path:"private"}}])assert.equal(validStickerChoices(value,account,"recent"),false);
});
test("bounded prefix accepts200 genuine observations but refuses overflow and actual excessive bytes without truncation",()=>{
  const items=Array.from({length:200},(_,index)=>item(String(index)));assert.equal(validStickerChoices({...view(),items},account,"recent"),true);
  assert.equal(validStickerChoices({...view(),items:[...items,item("extra")]},account,"recent"),false);
  assert.equal(validStickerChoices({...view(),items:items.map(row=>({...row,emoji:"x".repeat(4096)}))},account,"recent"),false);
});
test("watch-before-read is explicit, including delayed/rejected setup; merely opening never dispatches",async()=>{
  let finish!:(stop:()=>void)=>void,calls=0,stops=0;const client=core({subscribe:()=>new Promise(resolve=>{finish=resolve;}),listStickerChoices:async()=>{++calls;return view();}}),session=stickerChoices(client,account);
  const watch=watchStickerChoices(client,account,session,()=>{},()=>true);await watch.read();assert.equal(calls,0);watch.dispose();finish(()=>{++stops;});await tick();assert.equal(stops,1);assert.equal(calls,0);
  const denied=watchStickerChoices({...client,subscribe:async()=>{throw Error("private");}},account,session,()=>{},()=>true);await tick();await denied.read();assert.equal(denied.snapshot().failed,true);assert.equal(calls,0);denied.dispose();
  const ready=watchStickerChoices({...client,subscribe:async()=>()=>{}},account,session,()=>{},()=>true);await tick();assert.equal(calls,0);ready.dispose();
});
test("source selection is not a query or a token join; held old source retains real admission until finally",async()=>{
  let finish!:(value:StickerChoicesView)=>void,calls=0;const client=core({listStickerChoices:()=>{++calls;return new Promise(resolve=>{finish=resolve;});}}),session=stickerChoices(client,account);
  const held=session.read();session.choose("favorites");assert.equal(session.snapshot().source,"favorites");await session.read();assert.equal(calls,1);assert.equal(session.snapshot().busy,true);
  finish(view());await held;assert.equal(session.snapshot().value,null);assert.equal(session.snapshot().busy,false);assert.equal(calls,1);
});
test("same account actual read lane persists across Close/A→B→A sessions and publishes settlement to new watch",async()=>{
  let finish!:(value:StickerChoicesView)=>void,calls=0,changes=0;const client=core({subscribe:async()=>()=>{},listStickerChoices:()=>{++calls;return new Promise(resolve=>{finish=resolve;});}}),old=stickerChoices(client,account);
  const first=watchStickerChoices(client,account,old,()=>{},()=>true);await tick();const held=first.read();first.dispose();const next=stickerChoices(client,account),second=watchStickerChoices(client,account,next,()=>{++changes;},()=>true);await tick();await second.read();assert.equal(calls,1);assert.equal(next.snapshot().busy,true);
  const before=changes;finish(view());await held;await tick();assert.ok(changes>before);assert.equal(next.snapshot().value,null);assert.equal(next.snapshot().busy,false);assert.equal(calls,1);second.dispose();
});
test("local More never calls native pagination or claims an end; explicit reread resets the displayed32",async()=>{
  let calls=0;const value={...view(),items:Array.from({length:70},(_,index)=>item(String(index)))},session=stickerChoices(core({listStickerChoices:async()=>{++calls;return value;}}),account);
  await session.read();assert.equal(session.snapshot().shown,32);session.more();assert.equal(session.snapshot().shown,64);session.more();assert.equal(session.snapshot().shown,70);assert.equal(calls,1);await session.read();assert.equal(calls,2);assert.equal(session.snapshot().shown,32);
});
test("accepted desired-state write preserves its own result origin but stales all old choices/proof without automatic reread",async()=>{
  let reads=0,writes=0;const client=core({subscribe:async()=>()=>{},listStickerChoices:async()=>{++reads;return view();},setStickerFavorite:async()=>{++writes;return null;}}),session=stickerChoices(client,account),watch=watchStickerChoices(client,account,session,()=>{},()=>true);await tick();await watch.read();
  const row=session.snapshot().value!.items[0],current=watch.current(row),origin=watch.origin(),before=structuredClone(session.snapshot().value);assert.equal(current(),true);
  const result=await stickerWork(client).set(intent(),origin);assert.equal(result?.kind,"confirmed");assert.equal(origin(),true);assert.equal(current(),false);assert.equal(session.snapshot().stale,true);assert.deepEqual(session.snapshot().value,before);assert.equal(reads,1);
  if(current())await stickerWork(client).set(intent(),origin);assert.equal(writes,1,"stale proof cannot be submitted again by the confirmed selection");watch.dispose();
});
test("immutable false removal is explicit; missing/undefined favorite never becomes a default action",async()=>{
  const calls:StickerIntent[]=[],ledger=stickerWork(core({setStickerFavorite:async value=>{calls.push(value);return null;}}));
  assert.equal(await ledger.set({...intent(),favorite:undefined} as unknown as StickerIntent,()=>true),null);assert.equal(calls.length,0);
  assert.equal((await ledger.set(intent(false),()=>true))?.kind,"confirmed");assert.equal(calls[0].favorite,false);assert.ok(Object.hasOwn(calls[0],"favorite"));
});
test("held write survives close/source/account invalidation and never releases its account guard or adopts late success",async()=>{
  let finish!:(value:null)=>void,calls=0,reads=0,original=true;const client=core({setStickerFavorite:()=>{++calls;return new Promise(resolve=>{finish=resolve;});},listStickerChoices:async()=>{++reads;return view();}}),ledger=stickerWork(client),input=intent();
  const held=ledger.set(input,()=>original);input.favorite=false;original=false;assert.equal(ledger.writing(account),true);assert.equal(await ledger.set(intent(false),()=>true),null);
  await ledger.read(account,"favorites",()=>true);assert.equal(reads,0);finish(null);assert.equal(await held,null);assert.equal(calls,1);assert.equal(ledger.writing(account),false);assert.equal(reads,0);
});
test("write admission invalidates older in-flight list adoption, while local busy nonadmission keeps a proof usable",async()=>{
  let finish!:(value:StickerChoicesView)=>void;const client=core({subscribe:async()=>()=>{},listStickerChoices:()=>new Promise(resolve=>{finish=resolve;}),setStickerFavorite:async()=>null}),session=stickerChoices(client,account),watch=watchStickerChoices(client,account,session,()=>{},()=>true);await tick();const held=watch.read();await stickerWork(client).set(intent(),()=>true);finish(view());await held;assert.equal(session.snapshot().value,null);watch.dispose();
  const releases:((value:null)=>void)[]=[],ledger=stickerWork(core({setStickerFavorite:()=>new Promise(resolve=>releases.push(resolve))}));const pending=Array.from({length:4},(_,index)=>ledger.set(intent(true,"owner"+index),()=>true));
  let events=0;const stop=ledger.subscribe(id=>{if(id===account)++events;});assert.equal((await ledger.set(intent(),()=>true))?.kind,"busy");assert.equal(events,0,"no admission means no proof invalidation");assert.equal(releases.length,4);releases.forEach(release=>release(null));await Promise.all(pending);stop();
});
test("hard owner/cap/run changes discard confirmations/late receipts, preferences preserve current observations",async()=>{
  let listener!:(change:CoreChange)=>void,finish!:(value:null)=>void,reads=0;const client=core({subscribe:async next=>{listener=next;return()=>{};},listStickerChoices:async()=>{++reads;return view();},setStickerFavorite:()=>new Promise(resolve=>{finish=resolve;})}),session=stickerChoices(client,account),watch=watchStickerChoices(client,account,session,()=>{},()=>true);await tick();await watch.read();const before=session.snapshot().value;listener({kind:"preferences"});assert.equal(session.snapshot().value,before);assert.equal(reads,1);
  const original=watch.origin(),held=stickerWork(client).set(intent(),original);listener({kind:"account",accountId:account});assert.equal(original(),false);finish(null);assert.equal(await held,null);assert.equal(session.snapshot().value,null);assert.equal(reads,1);watch.dispose();
});
test("unknown dominates refusal and malformed write success cannot confirm; no error text escapes the fixed notice",async()=>{
  for(const mode of ["unknown","malformed","refused"]){const ledger=stickerWork(core({setStickerFavorite:async()=>{if(mode==="malformed")return {} as unknown as null;throw {code:"unsupported",message:"private",...(mode==="unknown"?{outcomeUnknown:true}:{})};}}));const result=await ledger.set(intent(),()=>true);
    assert.equal(result?.kind,mode==="refused"?"refused":"unknown");assert.doesNotMatch(result!.notice,/private/);}
});
test("read adapter remains read-only and exact write transport preserves unknown and false intent",async()=>{
  const calls:unknown[]=[],client=createNativeClient(async(_,args)=>{calls.push(JSON.parse(args.raw as string));return {ok:true,value:null};});await client.listStickerChoices({accountId:account,source:"favorites"});await client.setStickerFavorite(intent(false));
  assert.deepEqual(calls,[{method:"listStickerChoices",params:{accountId:account,source:"favorites"}},{method:"setStickerFavorite",params:intent(false)}]);
  const lost=createNativeClient(async()=>{throw Error("private");});await assert.rejects(lost.listStickerChoices({accountId:account,source:"recent"}),error=>(error as {outcomeUnknown?:boolean}).outcomeUnknown===undefined);
  await assert.rejects(lost.setStickerFavorite(intent()),error=>(error as {outcomeUnknown?:boolean}).outcomeUnknown===true);
});
