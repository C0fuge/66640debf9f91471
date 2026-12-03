import assert from "node:assert/strict";
import test from "node:test";
import type { CachedMediaDescriptor,CoreClient,StickerChoice,StickerChoicesView,StickerPackChoices } from "../src/core";
import { createNativeClient } from "../src/core/adapters/native";
import { blobMediaSource,validMediaResource,validStickerClip } from "../src/core/mediaSource";
import { cachedMediaPlayer } from "../src/components/thread/cachedMediaPlayer";
import { cachedMediaWork,type StickerClipTarget } from "../src/components/thread/cachedMedia";
import { stickerPreview } from "../src/components/accounts/stickerPreview";
import { stickerChoices,stickerWork,validStickerChoices,watchStickerChoices } from "../src/components/accounts/stickerChoices";
import { stickerPacks,validPackChoices } from "../src/components/accounts/stickerPacks";
const accountId="owner",row:StickerChoice={stickerId:"issued-video",emoji:null,format:"video",width:512,height:512};
const descriptor=():CachedMediaDescriptor=>({sessionId:"d".repeat(32),kind:"video",mime:"video/webm",byteLength:"5"});
const target=():StickerClipTarget=>({purpose:"stickerClip",accountId,stickerId:row.stickerId,clipContext:"independent-clip"});
const value=():StickerChoicesView=>({accountId,source:"recent",items:[{...row}],coverage:"prefix",actionContext:"favorite",previewContext:"thumbnail",clipContext:"independent-clip",sendContext:null,choicePackContext:null});
const detail=():StickerPackChoices=>({accountId,pack:{packId:"issued-pack",title:"Observed",shortName:null,count:null,installed:false},items:[{...row}],coverage:"prefix",actionContext:null,previewContext:"thumbnail",clipContext:"pack-clip",sendContext:null,managementContext:null});
const source=(input=descriptor())=>blobMediaSource(input,new Blob([new Uint8Array(Number(input.byteLength))],{type:input.mime}));
const core=(input:Partial<CoreClient>)=>({cachedMediaSource:async(input:CachedMediaDescriptor)=>source(input),closeCachedMedia:async()=>null,...input}) as CoreClient;
const tick=async()=>{for(let i=0;i<30;++i)await Promise.resolve();};

test("clip descriptors are exact bounded WebM video; JSON/TGS/images/other cached purposes are refused",()=>{
  assert.equal(validStickerClip({...descriptor(),byteLength:"8388608"}),true);
  for(const changed of [{...descriptor(),byteLength:"8388609"},{...descriptor(),byteLength:"05"},{...descriptor(),mime:"application/x-tgsticker"},
    {...descriptor(),mime:"video/mp4"},{...descriptor(),kind:"image",mime:"image/png"},{...descriptor(),path:"private"}])assert.equal(validStickerClip(changed),false);
});
test("ninth outer clip proof is required nullable and independent; inner five fields and Video-only current predicate stay exact",async()=>{
  for(const clipContext of [null,"independent"])assert.equal(validStickerChoices({...value(),clipContext},accountId,"recent"),true);
  for(const clipContext of [undefined,"",3]){assert.equal(validStickerChoices({...value(),clipContext},accountId,"recent"),false);assert.equal(validPackChoices({...detail(),clipContext},accountId,null,false),false);}
  const client=core({listStickerChoices:async()=>({...value(),actionContext:null,previewContext:null})}),session=stickerChoices(client,accountId);await session.read();
  const item=session.snapshot().value!.items[0],current=session.clipCurrent(item);assert.equal(current(),true);assert.equal(session.previewCurrent(item)(),false);assert.equal(session.current(item)(),false);
  item.format="animated";assert.equal(current(),false);item.format="video";session.choose("favorites");assert.equal(current(),false);assert.equal(Object.keys(row).length,5);
});
test("explicit selected VIDEO uses only clip proof and the existing owned binary source; animated/static never open",async()=>{
  const requests:unknown[]=[],closed:string[]=[];let history=0,thumbnail=0;const owned=source(),client=core({openStickerClip:async request=>{requests.push(request);return descriptor();},
    openCachedMedia:async()=>{++history;return descriptor();},openStickerThumbnail:async()=>{++thumbnail;return descriptor();},cachedMediaSource:async()=>owned,closeCachedMedia:async({sessionId})=>{closed.push(sessionId);return null;}}),preview=stickerPreview(client);
  assert.equal(requests.length,0);for(const format of ["static","animated"] as const)await preview.open(target(),{...row,format},()=>true);assert.equal(requests.length,0);
  await preview.open(target(),row,()=>true);assert.deepEqual(requests,[{accountId,stickerId:row.stickerId,clipContext:"independent-clip"}]);assert.equal(history+thumbnail,0);
  assert.equal(preview.snapshot().purpose,"stickerClip");assert.match(preview.snapshot().source!,/^blob:/);preview.invalidate();preview.invalidate();assert.deepEqual(closed,[descriptor().sessionId]);assert.equal(validMediaResource(owned,descriptor()),false);
});
test("pending clip descriptor survives lost caller and retains shared actual admission until late Close settles",async()=>{
  let finish!:(value:CachedMediaDescriptor)=>void,close!:(value:null)=>void,opens=0,thumbs=0;
  const client=core({openStickerClip:()=>{++opens;return new Promise(resolve=>{finish=resolve;});},openStickerThumbnail:async()=>{++thumbs;return descriptor();},closeCachedMedia:()=>new Promise(resolve=>{close=resolve;})});
  const old=stickerPreview(client),held=old.open(target(),row,()=>true);old.invalidate();const next=stickerPreview(client);await next.open(target(),row,()=>true);
  await next.open({purpose:"stickerThumbnail",accountId,stickerId:row.stickerId,previewContext:"thumbnail"},row,()=>true);assert.equal(opens,1);assert.equal(thumbs,0);
  finish(descriptor());await tick();assert.equal(cachedMediaWork(client).busy(),true);close(null);await held;assert.equal(cachedMediaWork(client).busy(),false);assert.equal(old.snapshot().source,null);assert.equal(next.snapshot().source,null);
});
test("late source after original revocation is disposed and never adopted; absent source/forged/wrong purpose closes without retry",async()=>{
  let mint!:(value:ReturnType<typeof source>)=>void,closed=0;const client=core({openStickerClip:async()=>descriptor(),cachedMediaSource:()=>new Promise(resolve=>{mint=resolve;}),closeCachedMedia:async()=>{++closed;return null;}}),preview=stickerPreview(client);
  const held=preview.open(target(),row,()=>true);await tick();preview.invalidate();const owned=source();mint(owned);await held;assert.equal(validMediaResource(owned,descriptor()),false);assert.equal(closed,1);assert.equal(preview.snapshot().source,null);
  for(const mode of ["kind","large","forged","absent"]){let opens=0,closes=0,untrusted=0,mints=0;const fake=core({openStickerClip:async()=>{++opens;return mode==="kind"?{...descriptor(),kind:"image",mime:"image/png"}:mode==="large"?{...descriptor(),byteLength:"8388609"}:descriptor();},
      cachedMediaSource:mode==="absent"?undefined:async()=>{++mints;return {url:"https://invalid.invalid",dispose(){++untrusted;}};},closeCachedMedia:async()=>{++closes;return null;}}),view=stickerPreview(fake);
    await view.open(target(),row,()=>true);assert.equal(view.snapshot().source,null);assert.equal(opens,1);assert.equal(closes,1);assert.equal(untrusted,0);assert.equal(mints,mode==="forged"?1:0);assert.ok(view.snapshot().notice);}
});
test("favorite write pauses and detaches video before owned Blob disposal and native Close; reattach never resurrects it",async()=>{
  let attribute:string|null=null;const events:string[]=[],client=core({subscribe:async()=>()=>{},listStickerChoices:async()=>value(),openStickerClip:async()=>descriptor(),
    closeCachedMedia:async()=>{assert.equal(attribute,null);events.push("close");return null;},setStickerFavorite:async()=>{assert.equal(attribute,null);events.push("write");return null;}}),preview=stickerPreview(client),session=stickerChoices(client,accountId),player=cachedMediaPlayer(()=>preview.snapshot().source);
  const watch=watchStickerChoices(client,accountId,session,()=>{},()=>true,()=>{player.clear();preview.invalidate();});await tick();await watch.read();const item=session.snapshot().value!.items[0],current=watch.clipCurrent(item);await preview.open(target(),item,current);
  const element={getAttribute:()=>attribute,setAttribute:(_name:string,value:string)=>{attribute=value;},pause:()=>{events.push("pause");},removeAttribute:()=>{events.push("detach");attribute=null;},load:()=>{events.push("load");}} as unknown as HTMLVideoElement;
  player.retain(element);await stickerWork(client).set({accountId,stickerId:row.stickerId,actionContext:"favorite",favorite:true},watch.origin());
  assert.ok(events.indexOf("pause")<events.indexOf("detach"));assert.ok(events.indexOf("detach")<events.indexOf("close"));assert.ok(events.indexOf("detach")<events.indexOf("write"));assert.equal(current(),false);
  player.retain(null);player.retain(element);assert.equal(attribute,null);watch.dispose();
});
test("pack original clip predicate is revoked by query A→B→A and management admission",async()=>{
  const pack=detail().pack,client=core({listInstalledStickerPacks:async()=>({accountId,items:[pack],coverage:"prefix",packContext:"original-list"}),getStickerPackChoices:async()=>detail(),setStickerPackInstalled:async()=>null}),session=stickerPacks(client,accountId);
  await session.read();await session.open(session.snapshot().list!.items[0]);const item=session.snapshot().detail!.items[0],current=session.clipCurrent(item);assert.equal(current(),true);
  session.setQuery("A");session.setQuery("B");session.setQuery("A");assert.equal(current(),false);
  await session.read();await session.open(session.snapshot().list!.items[0]);const later=session.clipCurrent(session.snapshot().detail!.items[0]);
  let finish!:(value:null)=>void;client.setStickerPackInstalled=()=>new Promise(resolve=>{finish=resolve;});const pending=stickerWork(client).setPack({accountId,packId:pack.packId,managementContext:"manage",installed:true},()=>true);
  assert.equal(later(),false);finish(null);await pending;
});
test("native adapter reuses raw binary media command after one narrow read; read transport loss has no outcomeUnknown",async()=>{
  const calls:unknown[]=[],native=createNativeClient(async(command,args)=>{calls.push({command,args});return command==="cached_media_bytes"?new Uint8Array(5):{ok:true,value:descriptor()};}),request={accountId,stickerId:row.stickerId,clipContext:"clip-only"};
  const result=await native.openStickerClip(request),owned=await native.cachedMediaSource(result);assert.equal(validMediaResource(owned,result),true);owned.dispose();
  assert.deepEqual(calls,[{command:"core_request",args:{raw:JSON.stringify({method:"openStickerClip",params:request})}},{command:"cached_media_bytes",args:{sessionId:result.sessionId,expectedMime:"video/webm",expectedLength:"5"}}]);
  const lost=createNativeClient(async()=>{throw Error("private");});await assert.rejects(lost.openStickerClip(request),cause=>(cause as {outcomeUnknown?:boolean}).outcomeUnknown===undefined);
});
