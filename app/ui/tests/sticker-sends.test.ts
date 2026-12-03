import assert from "node:assert/strict";
import test from "node:test";
import type { CoreClient,StickerChoice,StickerChoicesView,StickerSendIntent,StickerSendReceipt,StickerSendTarget } from "../src/core";
import { createNativeClient } from "../src/core/adapters/native";
import { stickerChoices,validStickerChoices } from "../src/components/accounts/stickerChoices";
import { stickerIntent,stickerSends,validStickerReceipt } from "../src/components/composer/stickerSends";
const accountId="owner",row:StickerChoice={stickerId:"issued",emoji:"Literal <sticker>",format:"static",width:null,height:null};
const target=():StickerSendTarget=>({thread:{accountId,chatId:"chat",topicId:"topic"},replyTo:{messageId:"10",rowKey:"2",ownerContext:{accountId,sessionId:"a".repeat(32),contextToken:"b".repeat(32)}}});
const intent=(requestKey="original-key",owner=accountId):Readonly<StickerSendIntent>=>stickerIntent({...target(),thread:{...target().thread,accountId:owner},replyTo:{...target().replyTo!,ownerContext:{...target().replyTo!.ownerContext,accountId:owner}}},row.stickerId,"original-send-context",requestKey);
const view=(sendContext:string|null="original-send-context"):StickerChoicesView=>({accountId,source:"recent",items:[{...row}],coverage:"prefix",clipContext:null,actionContext:null,previewContext:null,sendContext,choicePackContext:null});
const receipt=(status:StickerSendReceipt["status"]="queued"):StickerSendReceipt=>({requestKey:"original-key",status,sendId:status==="pending"?null:"c".repeat(32),messageId:status==="sent"?"2147483647":null,errorCode:status==="unknown"?"outcomeUnknown":status==="refused"?"unsupported":null});
const core=(value:Partial<CoreClient>)=>value as CoreClient,tick=async()=>{for(let index=0;index<25;++index)await Promise.resolve();};

test("exact five-field receipts preserve observed phase/null invariants and positive native i32",()=>{
  for(const status of ["pending","queued","sending","sent","refused","unknown"] as const)assert.equal(validStickerReceipt(receipt(status),"original-key"),true,status);
  assert.equal(validStickerReceipt({...receipt("unknown"),sendId:null},"original-key"),true);
  for(const value of [{...receipt(),requestKey:"other"},{...receipt(),sendId:null},{...receipt(),messageId:"1"},{...receipt(),errorCode:"conflict"},
    {...receipt("sent"),messageId:"2147483648"},{...receipt("sent"),messageId:"01"},{...receipt("sent"),messageId:"0"},{...receipt("sent"),messageId:1},
    {...receipt("pending"),sendId:"c".repeat(32)},{...receipt("refused"),errorCode:"outcomeUnknown"},{...receipt("unknown"),errorCode:null},{...receipt(),extra:"private"},{...receipt(),status:"done"}])assert.equal(validStickerReceipt(value,"original-key"),false);
});
test("list seventh proof is independent, account-only is always readonly, target is captured before awaits",async()=>{
  assert.equal(validStickerChoices(view(),accountId,"recent"),true);assert.equal(validStickerChoices({...view(),sendContext:undefined},accountId,"recent"),false);
  const calls:unknown[]=[],client=core({listStickerChoices:async params=>{calls.push(params);return view();}}),source=target(),session=stickerChoices(client,accountId,"recent",source);source.thread.chatId="replacement";
  await session.read();const selected=session.snapshot().value!.items[0];assert.equal(session.sendCurrent(selected)(),true);assert.equal(session.current(selected)(),false);assert.equal(session.previewCurrent(selected)(),false);
  assert.deepEqual(calls,[{accountId,source:"recent",sendTarget:target()}]);session.choose("favorites");assert.equal(session.sendCurrent(selected)(),false);
  const accountOnly=stickerChoices(client,accountId);await accountOnly.read();assert.equal(accountOnly.snapshot().value,null);assert.ok(accountOnly.snapshot().notice);
});
test("immutable full identity freezes nested thread/reply and preserves required explicit null",()=>{
  const original=target(),value=stickerIntent(original,row.stickerId,"context","key");original.thread.topicId="changed";original.replyTo!.ownerContext.contextToken="d".repeat(32);
  assert.equal(value.thread.topicId,"topic");assert.equal(value.replyTo!.ownerContext.contextToken,"b".repeat(32));assert.ok(Object.isFrozen(value.replyTo!.ownerContext));
  assert.deepEqual(stickerIntent({...target(),replyTo:null},row.stickerId,"context","key").replyTo,null);
});
test("proof staleness at admission does not discard this same attempt's descriptive queued receipt",async()=>{
  let proof=true,calls=0;const ledger=stickerSends(core({enqueueSticker:async value=>{++calls;assert.equal(proof,false);assert.deepEqual(value,intent());return receipt();}}));
  const record=await ledger.submit(intent(),"Literal <destination>",row,()=>proof,()=>true,()=>{proof=false;});assert.equal(calls,1);assert.equal(record?.receipt?.status,"queued");assert.equal(record?.phase,"returned");
});
test("same account actual admission survives Close/A→B→A, busy does not spend another proof, late receipt never retargets",async()=>{
  let finish!:(value:StickerSendReceipt)=>void,calls=0,spends=0,current=true;const client=core({enqueueSticker:()=>{++calls;return new Promise(resolve=>{finish=resolve;});}}),ledger=stickerSends(client);
  const pending=ledger.submit(intent(),"Original",row,()=>true,()=>current,()=>{++spends;});current=false;ledger.historical(accountId);
  assert.equal(await stickerSends(client).submit(intent("next"),"Other",row,()=>true,()=>true,()=>{++spends;}),null);assert.equal(calls,1);assert.equal(spends,1);assert.equal(ledger.snapshot(accountId).busy,true);
  finish(receipt());await pending;assert.equal(ledger.snapshot(accountId).busy,false);assert.equal(ledger.snapshot(accountId).record?.receipt,null);assert.equal(ledger.snapshot(accountId).record?.phase,"unverified");assert.equal(ledger.snapshot(accountId).record?.intent.thread.chatId,"chat");
});
test("unknown original identity survives a different explicit attempt and its Check cannot adopt the newer identity",async()=>{
  const checks:StickerSendIntent[]=[],client=core({enqueueSticker:async value=>({...receipt(value.requestKey==="original-key"?"unknown":"sent"),requestKey:value.requestKey}),
    getStickerAdmission:async value=>{checks.push(value);return {...receipt("unknown"),requestKey:value.requestKey};}}),ledger=stickerSends(client);
  const old=(await ledger.submit(intent(),"Old destination",row,()=>true,()=>true,()=>{}))!,next=stickerIntent(target(),"different-row","fresh-context","new-key");
  const newer=(await ledger.submit(next,"New destination",{...row,stickerId:"different-row"},()=>true,()=>true,()=>{}))!;
  assert.deepEqual(ledger.snapshot(accountId).records,[old,newer]);assert.equal(old.historical,true);assert.equal(newer.historical,false);await ledger.check(old,()=>true);assert.deepEqual(checks,[intent()]);assert.equal(newer.receipt?.requestKey,"new-key");assert.equal(old.receipt?.requestKey,"original-key");
});
test("sixteen unresolved records have no live eviction and capacity refuses before IO or proof invalidation",async()=>{
  let sends=0,spends=0;const ledger=stickerSends(core({enqueueSticker:async value=>{++sends;return {...receipt("unknown"),requestKey:value.requestKey};},getStickerAdmission:async value=>({...receipt("sent"),requestKey:value.requestKey})}));
  for(let index=0;index<16;++index)await ledger.submit(intent("key-"+index),"Original",row,()=>true,()=>true,()=>{});
  const originals=[...ledger.snapshot(accountId).records];await assert.rejects(ledger.submit(intent("seventeenth"),"Other",row,()=>true,()=>true,()=>{++spends;}));assert.equal(sends,16);assert.equal(spends,0);assert.deepEqual(ledger.snapshot(accountId).records,originals);
  await ledger.check(originals[0],()=>true);await ledger.submit(intent("seventeenth"),"Other",row,()=>true,()=>true,()=>{});assert.equal(sends,17);assert.equal(ledger.snapshot(accountId).records.includes(originals[1]),true);
});
test("bounded terminal history never evicts an unresolved record or releases active work",async()=>{
  const ledger=stickerSends(core({enqueueSticker:async value=>({...receipt(value.requestKey==="unresolved"?"unknown":"sent"),requestKey:value.requestKey})}));
  const old=(await ledger.submit(intent("unresolved"),"Old",row,()=>true,()=>true,()=>{}))!;
  for(let index=0;index<20;++index)await ledger.submit(intent("done-"+index),"Known",row,()=>true,()=>true,()=>{});
  assert.equal(ledger.snapshot(accountId).records.length,9);assert.equal(ledger.snapshot(accountId).records.includes(old),true);assert.equal(old.receipt?.status,"unknown");
});
test("duplicate identity is local receipt only and field order is irrelevant, changed same-key intent conflicts",async()=>{
  let calls=0;const ledger=stickerSends(core({enqueueSticker:async()=>{++calls;return receipt();}}));await ledger.submit(intent(),"Original",row,()=>true,()=>true,()=>{});
  const original=intent(),reordered={replyTo:original.replyTo,requestKey:original.requestKey,sendContext:original.sendContext,stickerId:original.stickerId,thread:original.thread};
  await ledger.submit(reordered,"Ignored",row,()=>true,()=>true,()=>{throw Error("duplicate cannot be admitted");});assert.equal(calls,1);
  for(const changed of [{...original,stickerId:"other"},{...original,sendContext:"other"},{...original,replyTo:null}])await assert.rejects(ledger.submit(changed,"Other",row,()=>true,()=>true,()=>{}));assert.equal(calls,1);
});
test("four actual lanes reject fifth before reservation and do not queue or consume it",async()=>{
  const finishes:((value:StickerSendReceipt)=>void)[]=[],ledger=stickerSends(core({enqueueSticker:()=>new Promise(resolve=>finishes.push(resolve))}));let spent=0;
  const held=Array.from({length:4},(_,index)=>ledger.submit(intent("original-key","owner"+index),"Destination",row,()=>true,()=>true,()=>{}));
  await assert.rejects(ledger.submit(intent(),"Destination",row,()=>true,()=>true,()=>{++spent;}));assert.equal(finishes.length,4);assert.equal(spent,0);finishes.forEach(finish=>finish(receipt()));await Promise.all(held);
});
test("explicit check uses full original identity only and cannot downgrade a known sent result",async()=>{
  const calls:unknown[]=[],ledger=stickerSends(core({enqueueSticker:async()=>receipt(),getStickerAdmission:async value=>{calls.push(value);return calls.length===1?receipt("sent"):receipt("pending");}}));
  const record=(await ledger.submit(intent(),"Original",row,()=>true,()=>true,()=>{}))!;assert.equal(calls.length,0);await ledger.check(record,()=>true);assert.equal(record.receipt?.status,"sent");await ledger.check(record,()=>true);assert.equal(record.receipt?.status,"sent");assert.deepEqual(calls,[intent(),intent()]);
});
test("lookup cannot create an attempt after a missing/malformed/error response, and unproven local admission is not a fake receipt",async()=>{
  for(const response of [null,{}, {...receipt(),requestKey:"foreign"}]){let sends=0,reads=0;const ledger=stickerSends(core({enqueueSticker:async()=>{++sends;throw {code:"unavailable",outcomeUnknown:true};},getStickerAdmission:async()=>{++reads;return response as unknown as StickerSendReceipt;}}));
    const record=(await ledger.submit(intent(),"Original",row,()=>true,()=>true,()=>{}))!;assert.equal(record.receipt,null);assert.equal(record.phase,"unverified");await ledger.check(record,()=>true);assert.equal(record.receipt,null);assert.ok(record.notice);assert.equal(sends,1);assert.equal(reads,1);}
});
test("explicit missing-evidence receipt remains unknown/null instead of masking uncertainty behind an older queued observation",async()=>{
  const ledger=stickerSends(core({enqueueSticker:async()=>receipt(),getStickerAdmission:async()=>({...receipt("unknown"),sendId:null})}));
  const record=(await ledger.submit(intent(),"Original",row,()=>true,()=>true,()=>{}))!;await ledger.check(record,()=>true);assert.equal(record.receipt?.status,"unknown");assert.equal(record.receipt?.sendId,null);
});
test("lost mutation or malformed success stays unknown; definite pre-reservation refusal never fabricates durable ID",async()=>{
  for(const mode of ["lost","malformed","refused"]){const ledger=stickerSends(core({enqueueSticker:async()=>{if(mode==="malformed")return {} as StickerSendReceipt;throw {code:"unsupported",...(mode==="lost"?{outcomeUnknown:true}:{})};}}));
    const record=(await ledger.submit(intent(),"Original",row,()=>true,()=>true,()=>{}))!;assert.equal(record.receipt,null);assert.equal(record.phase,mode==="refused"?"refused":"unverified");}
});
test("actual held receipt read blocks duplicate check until settlement and drops late adoption on origin loss",async()=>{
  let finish!:(value:StickerSendReceipt)=>void,reads=0,active=true;const ledger=stickerSends(core({enqueueSticker:async()=>receipt(),getStickerAdmission:()=>{++reads;return new Promise(resolve=>{finish=resolve;});}}));
  const record=(await ledger.submit(intent(),"Original",row,()=>true,()=>true,()=>{}))!,pending=ledger.check(record,()=>active);active=false;await ledger.check(record,()=>true);assert.equal(reads,1);assert.equal(ledger.snapshot(accountId).reading,true);finish(receipt("sent"));await pending;assert.equal(ledger.snapshot(accountId).reading,false);assert.equal(record.receipt?.status,"queued");
});
test("two adapter methods share the exact immutable identity; only enqueue loss is mutation-unknown",async()=>{
  const calls:unknown[]=[],native=createNativeClient(async(_,args)=>{calls.push(JSON.parse(args.raw as string));return {ok:true,value:null};});await native.enqueueSticker(intent());await native.getStickerAdmission(intent());
  assert.deepEqual(calls,[{method:"enqueueSticker",params:intent()},{method:"getStickerAdmission",params:intent()}]);const lost=createNativeClient(async()=>{throw Error("private");});
  await assert.rejects(lost.enqueueSticker(intent()),cause=>(cause as {outcomeUnknown?:boolean}).outcomeUnknown===true);await assert.rejects(lost.getStickerAdmission(intent()),cause=>(cause as {outcomeUnknown?:boolean}).outcomeUnknown===undefined);await tick();
});
