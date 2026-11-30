import assert from "node:assert/strict";
import test from "node:test";
import type { CoreChange,CoreClient,StickerChoicesView,StickerPackChoices,StickerSendTarget,StickerSendReceipt } from "../src/core";
import { stickerChoices,stickerWork,validStickerChoices,type StickerPackIntent } from "../src/components/accounts/stickerChoices";
import { stickerPacks,validPackChoices } from "../src/components/accounts/stickerPacks";
import { watchStickerCatalog } from "../src/components/accounts/stickerCatalogReads";
import { stickerIntent,stickerSends } from "../src/components/composer/stickerSends";
const accountId="owner",row={stickerId:"actual-d",emoji:"literal <sticker>",format:"static" as const,width:null,height:null};
const choices=():StickerChoicesView=>({accountId,source:"recent",items:[{...row}],coverage:"prefix",clipContext:null,actionContext:null,previewContext:null,sendContext:null,choicePackContext:"independent-choice-pack"});
const detail=(installed:boolean|null=false):StickerPackChoices=>({accountId,pack:{packId:"original-mapped-p",title:"Actual <pack>",shortName:null,count:null,installed},items:[{...row}],coverage:"prefix",clipContext:null,actionContext:null,previewContext:null,sendContext:null,managementContext:installed===null?null:"one-use-management"});
const core=(value:Partial<CoreClient>)=>value as CoreClient,tick=async()=>{for(let i=0;i<30;++i)await Promise.resolve();};
const intent=(installed=true):StickerPackIntent=>({accountId,packId:"original-mapped-p",managementContext:"one-use-management",installed});
const target:StickerSendTarget={thread:{accountId,chatId:"chat",topicId:null},replyTo:null};
test("strict required ninth contexts are purpose-specific; unknown installed never grants management",()=>{
  assert.equal(validStickerChoices(choices(),accountId,"recent"),true);assert.equal(validPackChoices(detail(),accountId,null,false),true);assert.equal(validPackChoices(detail(null),accountId,null,false),true);
  for(const value of [{...choices(),choicePackContext:undefined},{...choices(),choicePackContext:3},{...choices(),managementContext:"wrong"}])assert.equal(validStickerChoices(value,accountId,"recent"),false);
  for(const value of [{...detail(),managementContext:undefined},{...detail(),managementContext:false},{...detail(null),managementContext:"unearned"},{...detail(),choicePackContext:"wrong"}])assert.equal(validPackChoices(value,accountId,null,false),false);
});
test("selected association uses only its issued d and independent proof, captures target, and null is unavailable without fake detail",async()=>{
  const calls:unknown[]=[],captured=structuredClone(target);let associated:StickerPackChoices|null=null,live=true;
  const client=core({getStickerChoicePack:async request=>{calls.push(request);return associated;}}),selection={stickerId:row.stickerId,choicePackContext:"original-choice-proof",current:()=>live,origin:()=>live};
  const session=stickerPacks(client,accountId,captured,selection);captured.thread.chatId="replacement";assert.equal(calls.length,0);
  await session.inspect();assert.equal(session.snapshot().associationUnavailable,true);assert.equal(session.snapshot().detail,null);
  assert.deepEqual(calls,[{accountId,stickerId:row.stickerId,choicePackContext:"original-choice-proof",sendTarget:target}]);
  associated=detail();await session.inspect();assert.equal(session.snapshot().detail!.pack.packId,"original-mapped-p");assert.equal(session.snapshot().list,null,"no fake installed-list membership");
  live=false;await session.inspect();assert.equal(calls.length,2,"old association cannot be healed by another read");
});
test("late associated result is fenced by source revocation and real pending lane persists until settlement",async()=>{
  let finish!:(value:StickerPackChoices|null)=>void,calls=0,live=true;
  const client=core({getStickerChoicePack:()=>{++calls;return new Promise(resolve=>{finish=resolve;});}}),selection={stickerId:row.stickerId,choicePackContext:"proof",current:()=>live,origin:()=>live};
  const old=stickerPacks(client,accountId,undefined,selection),held=old.inspect();live=false;old.invalidate();const next=stickerPacks(client,accountId,undefined,selection);
  await next.inspect();assert.equal(calls,1);assert.equal(next.snapshot().busy,true);finish(detail());await held;assert.equal(old.snapshot().detail,null);assert.equal(next.snapshot().detail,null);assert.equal(next.snapshot().busy,false);
});
test("false is explicit uninstall; missing/null boolean never defaults; desired intent is immutable while held",async()=>{
  let finish!:(value:null)=>void;const calls:StickerPackIntent[]=[],ledger=stickerWork(core({setStickerPackInstalled:request=>{calls.push(request);return new Promise(resolve=>{finish=resolve;});}}));
  assert.equal(await ledger.setPack({...intent(),installed:undefined} as unknown as StickerPackIntent,()=>true),null);assert.equal(await ledger.setPack({...intent(),installed:null} as unknown as StickerPackIntent,()=>true),null);assert.equal(calls.length,0);
  const input=intent(false),held=ledger.setPack(input,()=>true);input.installed=true;assert.equal(calls[0].installed,false);assert.equal(Object.isFrozen(calls[0]),true);finish(null);assert.equal((await held)?.kind,"confirmed");
});
test("own soft invalidation revokes entire installed/choice authority but preserves the writer original result",async()=>{
  let event!:(value:CoreChange)=>void;const client=core({subscribe:async listener=>{event=listener;return()=>{};},getStickerChoicePack:async()=>detail(),setStickerPackInstalled:async()=>null});
  const selected={stickerId:row.stickerId,choicePackContext:"proof",current:()=>true,origin:()=>true},session=stickerPacks(client,accountId,undefined,selected),watch=watchStickerCatalog(client,accountId,session,()=>{},()=>true,()=>{},true);
  await tick();await watch.run(()=>session.inspect());const proof=session.managementCurrent(),origin=watch.origin();assert.equal(proof(),true);
  const result=await stickerWork(client).setPack(intent(),origin);assert.equal(result?.kind,"confirmed");assert.equal(origin(),true);assert.equal(proof(),false);assert.equal(session.snapshot().detail,null);assert.equal(session.snapshot().list,null);
  event({kind:"inventory"});assert.equal(origin(),false);watch.dispose();
});
test("management↔favorite actual pending exclusion is reciprocal, Busy does not invalidate or dispatch another write",async()=>{
  let finish!:(value:null)=>void,favorites=0,management=0,events=0;const client=core({setStickerPackInstalled:()=>{++management;return new Promise(resolve=>{finish=resolve;});},setStickerFavorite:async()=>{++favorites;return null;}}),work=stickerWork(client);
  const held=work.setPack(intent(),()=>true),stop=work.subscribe((_,write)=>{if(write)++events;});assert.equal(await work.set({accountId,stickerId:row.stickerId,actionContext:"favorite",favorite:true},()=>true),null);
  assert.equal(events,0);assert.equal(favorites,0);finish(null);await held;stop();assert.equal(management,1);
  let release!:(value:null)=>void;const other=stickerWork(core({setStickerFavorite:()=>new Promise(resolve=>{release=resolve;}),setStickerPackInstalled:async()=>{++management;return null;}}));
  const favorite=other.set({accountId,stickerId:row.stickerId,actionContext:"favorite",favorite:false},()=>true);assert.equal(await other.setPack(intent(),()=>true),null);assert.equal(management,1);release(null);await favorite;
});
test("send↔management negative admission survives Close, consumes no losing proof and preserves original send checks",async()=>{
  let finishSend!:(value:StickerSendReceipt)=>void,finishPack!:(value:null)=>void,sends=0,packs=0,live=true;
  const client=core({enqueueSticker:()=>{++sends;return new Promise(resolve=>{finishSend=resolve;});},setStickerPackInstalled:()=>{++packs;return new Promise(resolve=>{finishPack=resolve;});},getStickerAdmission:async value=>({requestKey:value.requestKey,status:"unknown",sendId:null,messageId:null,errorCode:"outcomeUnknown"})});
  const ledger=stickerSends(client),work=stickerWork(client),send=stickerIntent(target,row.stickerId,"send-proof","original-key");
  const held=ledger.submit(send,"destination",row,()=>true,()=>live,()=>{});let invalidations=0;const stop=work.subscribe((_,write)=>{if(write)++invalidations;});
  assert.equal((await work.setPack(intent(),()=>true))?.kind,"busy");assert.equal(packs,0);assert.equal(invalidations,0);live=false;assert.equal(ledger.snapshot(accountId).busy,true);
  finishSend({requestKey:send.requestKey,status:"unknown",sendId:null,messageId:null,errorCode:"outcomeUnknown"});await held;const original=ledger.snapshot(accountId).record!;
  const pack=work.setPack(intent(),()=>true);assert.equal(packs,1);await assert.rejects(ledger.submit(stickerIntent(target,"different","fresh","different-key"),"destination",row,()=>true,()=>true,()=>{}));assert.equal(sends,1);
  finishPack(null);await pack;assert.equal(ledger.snapshot(accountId).records.includes(original),true);await ledger.check(original,()=>true);assert.deepEqual(original.intent,send);stop();
});
test("unknown/malformed/definite refusal are distinct and hard disposal suppresses late write adoption",async()=>{
  for(const [call,kind] of [[async()=>{throw {code:"unavailable",outcomeUnknown:true};},"unknown"],[async()=>({}) as unknown as null,"unknown"],[async()=>{throw {code:"unsupported"};},"refused"]] as const){
    assert.equal((await stickerWork(core({setStickerPackInstalled:call})).setPack(intent(),()=>true))?.kind,kind);
  }
  let finish!:(value:null)=>void,live=true;const work=stickerWork(core({setStickerPackInstalled:()=>new Promise(resolve=>{finish=resolve;})})),held=work.setPack(intent(),()=>live);live=false;
  assert.equal(work.writing(accountId),true);finish(null);assert.equal(await held,null);assert.equal(work.writing(accountId),false);
});

test("favorite↔send is the third reciprocal actual-write ordering, with truthful pending kind and retained unknown handles",async()=>{
  let finishSend!:(value:StickerSendReceipt)=>void,finishFavorite!:(value:null)=>void,calls=0,admissions=0;
  const client=core({enqueueSticker:()=>{++calls;return new Promise(resolve=>{finishSend=resolve;});},setStickerFavorite:()=>new Promise(resolve=>{finishFavorite=resolve;})}),work=stickerWork(client),ledger=stickerSends(client);
  const send=stickerIntent(target,row.stickerId,"send-proof","kept-original"),held=ledger.submit(send,null,row,()=>true,()=>true,()=>{});
  assert.equal(work.operation(accountId),null);assert.equal(work.writing(accountId),true);assert.equal((await work.set({accountId,stickerId:row.stickerId,actionContext:"favorite",favorite:true},()=>true))?.kind,"busy");
  finishSend({requestKey:send.requestKey,status:"unknown",sendId:null,messageId:null,errorCode:"outcomeUnknown"});await held;
  const favorite=work.set({accountId,stickerId:row.stickerId,actionContext:"favorite",favorite:true},()=>true);assert.equal(work.operation(accountId),"favorite");
  await assert.rejects(ledger.submit(stickerIntent(target,"new-d","new-proof","new-key"),null,row,()=>true,()=>true,()=>{++admissions;}));assert.equal(calls,1);assert.equal(admissions,0);
  finishFavorite(null);await favorite;assert.equal(work.operation(accountId),null);assert.deepEqual(ledger.snapshot(accountId).record!.intent,send);
});
test("selected pack read stays ordinary on lost transport while desired-state write is outcomeUnknown",async()=>{
  const {createClient}=await import("../src/core/adapters/client"),client=createClient(async()=>{throw Error("private");},async()=>()=>{});
  await assert.rejects(client.getStickerChoicePack({accountId,stickerId:row.stickerId,choicePackContext:"proof"}),cause=>typeof cause==="object"&&cause!==null&&"code" in cause&&cause.code==="unavailable"&&!("outcomeUnknown" in cause));
  await assert.rejects(client.setStickerPackInstalled(intent(false)),cause=>typeof cause==="object"&&cause!==null&&"outcomeUnknown" in cause&&cause.outcomeUnknown===true);
});
