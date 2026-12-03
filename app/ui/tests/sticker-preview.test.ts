import assert from "node:assert/strict";
import test from "node:test";
import type { CachedMediaDescriptor,CoreClient,StickerChoice,StickerChoicesView } from "../src/core";
import { createNativeClient } from "../src/core/adapters/native";
import { blobMediaSource,nativeImageSource,validMediaResource,validStickerThumbnail } from "../src/core/mediaSource";
import { cachedMediaView,cachedMediaWork,type CachedMediaTarget,type StickerThumbnailTarget } from "../src/components/thread/cachedMedia";
import { cachedMediaPlayer } from "../src/components/thread/cachedMediaPlayer";
import { stickerPreview } from "../src/components/accounts/stickerPreview";
import { stickerChoices,stickerWork,validStickerChoices,watchStickerChoices } from "../src/components/accounts/stickerChoices";
const accountId="owner",item:StickerChoice={stickerId:"issued-row",emoji:"Literal <sticker>",format:"animated",width:null,height:null};
const target=():StickerThumbnailTarget=>({purpose:"stickerThumbnail",accountId,stickerId:item.stickerId,previewContext:"original-preview-proof"});
const descriptor=(sessionId="d".repeat(32)):CachedMediaDescriptor=>({sessionId,kind:"image",mime:"image/png",byteLength:"5"});
const value=():StickerChoicesView=>({accountId,source:"recent",items:[{...item}],coverage:"prefix",clipContext:null,actionContext:"favorite-only-proof",previewContext:"original-preview-proof",sendContext:null,choicePackContext:null});
const core=(values:Partial<CoreClient>)=>({cachedMediaSource:async(input:CachedMediaDescriptor)=>nativeImageSource(input),...values}) as CoreClient;
const tick=async()=>{for(let index=0;index<30;++index)await Promise.resolve();};
const history:CachedMediaTarget={thread:{accountId,chatId:"cached-chat",topicId:null},selection:{messageId:"cached-message",rowKey:"1",ownerContext:{accountId,sessionId:"a".repeat(32),contextToken:"b".repeat(32)}},fingerprint:"original",name:null};

test("thumbnail descriptor is unchanged shape but image-only and at most2MiB, never a path or binary-image extension",()=>{
  for(const mime of ["image/png","image/jpeg","image/webp"])assert.equal(validStickerThumbnail({...descriptor(),mime,byteLength:"2097152"}),true);
  for(const changed of [{...descriptor(),byteLength:"2097153"},{...descriptor(),byteLength:"0"},{...descriptor(),byteLength:"01"},{...descriptor(),mime:"image/gif"},
    {...descriptor(),mime:"image/svg+xml"},{...descriptor(),kind:"audio",mime:"audio/wav"},{...descriptor(),path:"private"},{...descriptor(),sessionId:"../token"}])assert.equal(validStickerThumbnail(changed),false);
});
test("nine outer observations require independent nullable preview proof while inner row stays five fields",async()=>{
  for(const [actionContext,previewContext] of [[null,null],[null,"preview"],["favorite",null],["favorite","preview"]])assert.equal(validStickerChoices({...value(),actionContext,previewContext},accountId,"recent"),true);
  for(const changed of [{...value(),previewContext:undefined},{...value(),previewContext:""},{...value(),previewContext:5}])assert.equal(validStickerChoices(changed,accountId,"recent"),false);
  const client=core({listStickerChoices:async()=>({...value(),actionContext:null})}),session=stickerChoices(client,accountId);await session.read();
  const row=session.snapshot().value!.items[0],current=session.previewCurrent(row);assert.equal(current(),true);assert.equal(session.current(row)(),false,"read proof never becomes favorite authority");
  row.emoji="Changed";assert.equal(current(),false);assert.equal(Object.keys(item).length,5);
});
test("explicit thumbnail operation sends only issued purpose proof and closes its own session idempotently",async()=>{
  const calls:unknown[]=[],closed:string[]=[];let historyCalls=0;const resource=nativeImageSource(descriptor());
  const client=core({openStickerThumbnail:async params=>{calls.push(params);return descriptor();},openCachedMedia:async()=>{++historyCalls;return descriptor();},cachedMediaSource:async()=>resource,closeCachedMedia:async({sessionId})=>{closed.push(sessionId);return null;}});
  const preview=stickerPreview(client);assert.equal(calls.length,0);await preview.open(target(),item,()=>true);
  assert.deepEqual(calls,[{accountId,stickerId:item.stickerId,previewContext:"original-preview-proof"}]);assert.equal(historyCalls,0);assert.equal(preview.snapshot().item?.format,"animated","only the thumbnail is static");
  assert.equal(preview.snapshot().source,"ch-media://localhost/"+descriptor().sessionId);preview.invalidate();preview.invalidate();assert.deepEqual(closed,[descriptor().sessionId]);assert.equal(validMediaResource(resource,descriptor()),false);
});
test("shared actual open lane survives Close/A→B→A and blocks History while a late thumbnail descriptor is held",async()=>{
  let finish!:(input:CachedMediaDescriptor)=>void,opens=0,historyCalls=0;const closed:string[]=[];
  const client=core({openStickerThumbnail:()=>{++opens;return new Promise(resolve=>{finish=resolve;});},openCachedMedia:async()=>{++historyCalls;return descriptor();},closeCachedMedia:async({sessionId})=>{closed.push(sessionId);return null;}});
  const old=stickerPreview(client),pending=old.open(target(),item,()=>true);old.invalidate();const replacement=stickerPreview(client);await replacement.open(target(),item,()=>true);
  await cachedMediaView(client,history).open(()=>true);assert.equal(opens,1);assert.equal(historyCalls,0);assert.equal(cachedMediaWork(client).busy(),true);
  finish(descriptor());await pending;assert.equal(old.snapshot().source,null);assert.equal(replacement.snapshot().source,null);assert.deepEqual(closed,[descriptor().sessionId]);assert.equal(cachedMediaWork(client).busy(),false);
});
test("pending source mint and late close retain admission until actual disposal/Close settle",async()=>{
  let mint!:(input:ReturnType<typeof blobMediaSource>)=>void,close!:(input:null)=>void,closes=0;
  const client=core({openStickerThumbnail:async()=>descriptor(),cachedMediaSource:()=>new Promise(resolve=>{mint=resolve;}),closeCachedMedia:()=>{++closes;return new Promise(resolve=>{close=resolve;});}});
  const preview=stickerPreview(client),pending=preview.open(target(),item,()=>true);await tick();preview.invalidate();assert.equal(closes,1);assert.equal(cachedMediaWork(client).busy(),true);
  const source=blobMediaSource(descriptor(),new Blob([new Uint8Array(5)],{type:"image/png"}));mint(source);await tick();assert.equal(validMediaResource(source,descriptor()),false);assert.equal(cachedMediaWork(client).busy(),true);
  close(null);await pending;assert.equal(closes,1);assert.equal(cachedMediaWork(client).busy(),false);assert.equal(preview.snapshot().source,null);
});
test("an adopted main viewer is preserved when the separate selected thumbnail is opened and closed",async()=>{
  const main=descriptor("c".repeat(32)),thumb=descriptor(),closed:string[]=[];
  const client=core({openCachedMedia:async()=>main,openStickerThumbnail:async()=>thumb,closeCachedMedia:async({sessionId})=>{closed.push(sessionId);return null;}});
  const viewer=cachedMediaView(client,history);await viewer.open(()=>true);const original=viewer.snapshot().source,preview=stickerPreview(client);await preview.open(target(),item,()=>true);preview.invalidate();
  assert.equal(viewer.snapshot().source,original);assert.deepEqual(closed,[thumb.sessionId]);viewer.invalidate();assert.deepEqual(closed,[thumb.sessionId,main.sessionId]);
});
test("wrong kind/size/forged source closes returned token without image-byte IPC, unsafe disposal or auto retry",async()=>{
  for(const mode of ["kind","size","forged"]){let opens=0,mints=0,closes=0,forged=0;const client=core({openStickerThumbnail:async()=>{++opens;return mode==="kind"?{...descriptor(),kind:"audio",mime:"audio/wav"}:mode==="size"?{...descriptor(),byteLength:"2097153"}:descriptor();},
      cachedMediaSource:async()=>{++mints;return {url:"file:///private",dispose(){++forged;}};},closeCachedMedia:async()=>{++closes;return null;}});
    const preview=stickerPreview(client);await preview.open(target(),item,()=>true);assert.equal(preview.snapshot().source,null);assert.equal(opens,1);assert.equal(closes,1);assert.equal(forged,0);assert.equal(mints,["kind","size"].includes(mode)?0:1);assert.ok(preview.snapshot().notice);}
});
test("decoder error clears one owned image and never retries or resurrects it",async()=>{
  let opens=0,closes=0;const resource=nativeImageSource(descriptor()),client=core({openStickerThumbnail:async()=>{++opens;return descriptor();},cachedMediaSource:async()=>resource,closeCachedMedia:async()=>{++closes;return null;}}),preview=stickerPreview(client);
  await preview.open(target(),item,()=>true);preview.decodeFailed();preview.invalidate();assert.equal(opens,1);assert.equal(closes,1);assert.equal(validMediaResource(resource,descriptor()),false);assert.equal(preview.snapshot().source,null);
});
test("admitted favorite write detaches/disposes BEFORE native RPC; busy nonadmission leaves preview and proof intact",async()=>{
  let attribute:string|null=null;const events:string[]=[],pending:((input:null)=>void)[]=[];
  const client=core({subscribe:async()=>()=>{},listStickerChoices:async()=>value(),openStickerThumbnail:async()=>descriptor(),closeCachedMedia:async()=>{events.push("close");return null;},setStickerFavorite:async input=>{
    if(input.accountId!==accountId)return new Promise(resolve=>{pending.push(resolve);});events.push("write");assert.equal(attribute,null);return null;}}),session=stickerChoices(client,accountId),preview=stickerPreview(client);
  const player=cachedMediaPlayer(()=>preview.snapshot().source),watch=watchStickerChoices(client,accountId,session,()=>{},()=>true,()=>{player.clear();preview.invalidate();});await tick();await watch.read();
  const row=session.snapshot().value!.items[0],current=watch.previewCurrent(row);await preview.open(target(),row,current);attribute=preview.snapshot().source;
  player.retain({getAttribute:()=>attribute,setAttribute:(_name:string,value:string)=>{attribute=value;},removeAttribute:()=>{events.push("detach");attribute=null;}} as unknown as HTMLImageElement);
  const ledger=stickerWork(client),intent={accountId,stickerId:item.stickerId,actionContext:"favorite-only-proof",favorite:true};
  const held=Array.from({length:4},(_,index)=>ledger.set({...intent,accountId:"other-"+index},()=>true));assert.equal((await ledger.set(intent,()=>true))?.kind,"busy");assert.equal(current(),true);assert.ok(attribute);
  pending.forEach(resolve=>resolve(null));await Promise.all(held);await ledger.set(intent,watch.origin());assert.equal(current(),false);assert.equal(preview.snapshot().source,null);assert.ok(events.indexOf("detach")<events.indexOf("write"));
  player.retain(null);player.retain({getAttribute:()=>attribute,setAttribute:(_name:string,value:string)=>{attribute=value;},removeAttribute:()=>{attribute=null;}} as unknown as HTMLImageElement);assert.equal(attribute,null,"reattach never resurrects a revoked preview");watch.dispose();
});
test("owner/source/read changes invalidate original preview predicates without automatic image IO",async()=>{
  let calls=0;const client=core({subscribe:async()=>()=>{},listStickerChoices:async()=>value(),openStickerThumbnail:async()=>{++calls;return descriptor();},closeCachedMedia:async()=>null}),session=stickerChoices(client,accountId);
  const watch=watchStickerChoices(client,accountId,session,()=>{},()=>true);await tick();assert.equal(calls,0);await watch.read();const row=session.snapshot().value!.items[0],original=watch.previewCurrent(row);assert.equal(original(),true);
  session.choose("favorites");assert.equal(original(),false);assert.equal(calls,0);watch.dispose();assert.equal(original(),false);
});
test("exact new adapter operation is a read, including transport loss",async()=>{
  const calls:unknown[]=[],native=createNativeClient(async(_,args)=>{calls.push(JSON.parse(args.raw as string));return {ok:true,value:null};});const request={accountId,stickerId:item.stickerId,previewContext:"original-preview-proof"};await native.openStickerThumbnail(request);
  assert.deepEqual(calls,[{method:"openStickerThumbnail",params:request}]);const lost=createNativeClient(async()=>{throw Error("private");});await assert.rejects(lost.openStickerThumbnail(request),cause=>(cause as {outcomeUnknown?:boolean}).outcomeUnknown===undefined);
});
