import type { CoreClient,PluginSummary,StickerChoice,StickerChoicesView,StickerSource,StickerSendTarget } from "../../core";
import { isObject } from "../../core/adapters/client";
import { outcomeUnknown } from "../thread/actions";
import { stickerWriteLane } from "./stickerWrites";
import { failureText } from "../thread/shared";
const bytes=(value:string)=>new TextEncoder().encode(value).length;
const unicode=(value:string)=>!/[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/u.test(value);
const text=(value:unknown,limit:number):value is string=>typeof value==="string"&&value.length<=limit&&unicode(value)&&bytes(value)<=limit;
export const stickerId=(value:unknown):value is string=>text(value,256)&&value.length>0;
const id=stickerId;
export const stickerText=text;
export const stickerCapability=(plugin:PluginSummary|null|undefined,key:string)=>plugin?.capabilities?.[key]===true||isObject(plugin?.capabilities?.[key]);
export const stickerProof=(value:unknown):value is string=>text(value,4096)&&value.length>0;
const dimension=(value:unknown)=>value===null||typeof value==="number"&&Number.isSafeInteger(value)&&value>=0;
export function validStickerItem(row:unknown):row is StickerChoice{
  return isObject(row)&&Object.keys(row).length===5&&id(row.stickerId)&&(row.emoji===null||text(row.emoji,4096))
    &&(row.format==="static"||row.format==="animated"||row.format==="video")&&dimension(row.width)&&dimension(row.height);
}
export function validStickerChoices(value:unknown,accountId:string,source:StickerSource):value is StickerChoicesView{
  if(!isObject(value)||Object.keys(value).length!==9||value.accountId!==accountId||value.source!==source||value.coverage!=="prefix"
    ||!(value.choicePackContext===null||stickerProof(value.choicePackContext))||!(value.actionContext===null||stickerProof(value.actionContext))||!(value.clipContext===null||stickerProof(value.clipContext))||!(value.previewContext===null||stickerProof(value.previewContext))||!(value.sendContext===null||stickerProof(value.sendContext))||!Array.isArray(value.items)||value.items.length>200)return false;
  try{if(bytes(JSON.stringify(value))>128*1024)return false;}catch{return false;}
  const seen=new Set<string>();return value.items.every(row=>{
    if(!validStickerItem(row)||seen.has(row.stickerId))return false;
    seen.add(row.stickerId);return true;
  });
}
export type StickerIntent={accountId:string;stickerId:string;actionContext:string;favorite:boolean};
export type StickerPackIntent={accountId:string;packId:string;managementContext:string;installed:boolean};
export type StickerResult={kind:"busy"|"confirmed"|"unknown"|"refused";notice:string};
const ledgers=new WeakMap<CoreClient,ReturnType<typeof createWork>>();
export function stickerWork(client:CoreClient){let work=ledgers.get(client);if(!work){work=createWork(client);ledgers.set(client,work);}return work;}
function createWork(client:CoreClient){
  // Pending identities are negative admission only, never cached row authority.
  const lane=stickerWriteLane(client);
  const reads=new Set<string>(),writes=new Set<string>(),listeners=new Set<(accountId:string,write:boolean)=>void>();
  const kinds=new Map<string,"favorite"|"pack">();
  const changed=(accountId:string,write:boolean)=>listeners.forEach(listener=>listener(accountId,write));
  lane.subscribe(id=>changed(id,false));
  async function mutate(accountId:string,kind:"favorite"|"pack",current:()=>boolean,call:()=>Promise<null>,confirmed:string,unknown:string):Promise<StickerResult|null>{
    if(writes.has(accountId)||!current())return null;
    if(reads.size+writes.size>=4)return {kind:"busy",notice:"Too many sticker operations are pending. Wait for them to finish."};
    const release=lane.enter(accountId);if(!release)return {kind:"busy",notice:"Another sticker write is pending. Wait for it to finish."};
    writes.add(accountId);kinds.set(accountId,kind);changed(accountId,true);
    try{const value=await call();if(value!==null)throw {code:"internal",outcomeUnknown:true};return current()?{kind:"confirmed",notice:confirmed}:null;}
    catch(cause){return current()?outcomeUnknown(cause)?{kind:"unknown",notice:unknown}:{kind:"refused",notice:failureText(cause)}:null;}
    finally{writes.delete(accountId);kinds.delete(accountId);release();changed(accountId,true);}
  }
  return {subscribe(listener:(accountId:string,write:boolean)=>void){listeners.add(listener);return()=>{listeners.delete(listener);};},
    operation:(accountId:string)=>kinds.get(accountId)??null,
    reading:(accountId:string)=>reads.has(accountId),writing:(accountId:string)=>writes.has(accountId)||lane.busy(accountId),
    async read(accountId:string,source:StickerSource,current:()=>boolean,sendTarget?:StickerSendTarget):Promise<StickerChoicesView|null>{
      if(reads.has(accountId)||lane.busy(accountId)||!current())return null;if(reads.size+writes.size>=4)throw {code:"conflict"};
      reads.add(accountId);changed(accountId,false);try{const value=await client.listStickerChoices({accountId,source,...(sendTarget?{sendTarget:structuredClone(sendTarget)}:{})});if(!current())return null;
        if(!validStickerChoices(value,accountId,source)||!sendTarget&&value.sendContext!==null)throw {code:"internal"};return value;
      }finally{reads.delete(accountId);changed(accountId,false);}
    },
    async set(input:StickerIntent,current:()=>boolean):Promise<StickerResult|null>{
      if(!id(input.accountId)||!id(input.stickerId)||!stickerProof(input.actionContext)||typeof input.favorite!=="boolean")return null;
      const intent=Object.freeze({...input});return mutate(intent.accountId,"favorite",current,()=>client.setStickerFavorite(intent),
        "Favorite change confirmed. Read stickers again for current observations.","Favorites may have changed. Read stickers again before another change.");
    },
    async setPack(input:StickerPackIntent,current:()=>boolean):Promise<StickerResult|null>{
      if(!id(input.accountId)||!id(input.packId)||!stickerProof(input.managementContext)||typeof input.installed!=="boolean")return null;
      const intent=Object.freeze({...input});return mutate(intent.accountId,"pack",current,()=>client.setStickerPackInstalled(intent),
        "Requested pack state confirmed. Read installed packs for current observations.","The pack state may have changed. Read installed packs before another change.");
    },
  };
}
export function stickerChoices(client:CoreClient,accountId:string,initial:StickerSource="recent",sendTarget?:StickerSendTarget){
  const target=sendTarget?structuredClone(sendTarget):undefined;
  const ledger=stickerWork(client);let source=initial,epoch=0,origin=0,shown=32,value:StickerChoicesView|null=null,stale=true,notice="";
  function invalidate(reason="The account or sticker source changed. Read stickers again."){++epoch;++origin;value=null;shown=32;stale=true;notice=reason;}
  return {snapshot:()=>({source,value,stale,notice,shown,origin,busy:ledger.reading(accountId)}),
    invalidate,
    choose(next:StickerSource){if(next!==source){source=next;invalidate("");}},
    previous(){++epoch;stale=true;if(value)notice="Previous sticker observations. Read again before another change.";},
    more(){if(value)shown=Math.min(value.items.length,shown+32);},
    origin(){const captured=origin;return()=>captured===origin;},
    current(row:StickerChoice){const captured=epoch,fingerprint=JSON.stringify(row);return()=>captured===epoch&&!stale&&value!==null&&value.source===source
      &&stickerProof(value.actionContext)&&value.items.includes(row)&&JSON.stringify(row)===fingerprint&&!ledger.reading(accountId)&&!ledger.writing(accountId);},
    clipCurrent(row:StickerChoice){const captured=epoch,proof=value?.clipContext,fingerprint=JSON.stringify(row);return()=>row.format==="video"&&captured===epoch&&!stale&&value!==null&&value.source===source
      &&stickerProof(proof)&&value.clipContext===proof&&value.items.includes(row)&&JSON.stringify(row)===fingerprint&&!ledger.reading(accountId)&&!ledger.writing(accountId);},
    previewCurrent(row:StickerChoice){const captured=epoch,proof=value?.previewContext,fingerprint=JSON.stringify(row);return()=>captured===epoch&&!stale&&value!==null&&value.source===source
      &&stickerProof(proof)&&value.previewContext===proof&&value.items.includes(row)&&JSON.stringify(row)===fingerprint&&!ledger.reading(accountId)&&!ledger.writing(accountId);},
    packCurrent(row:StickerChoice){const captured=epoch,proof=value?.choicePackContext,stamp=JSON.stringify(row);return()=>captured===epoch&&!stale&&value!==null
      &&stickerProof(proof)&&value.choicePackContext===proof&&value.items.includes(row)&&JSON.stringify(row)===stamp&&!ledger.reading(accountId)&&!ledger.writing(accountId);},
    sendCurrent(row:StickerChoice){const captured=epoch,proof=value?.sendContext,fingerprint=JSON.stringify(row);return()=>target!==undefined&&captured===epoch&&!stale&&value!==null
      &&stickerProof(proof)&&value.sendContext===proof&&value.items.includes(row)&&JSON.stringify(row)===fingerprint&&!ledger.reading(accountId)&&!ledger.writing(accountId);},
    async read(){if(ledger.reading(accountId)||ledger.writing(accountId))return;invalidate("");const captured=epoch,requested=source;
      try{const result=await ledger.read(accountId,requested,()=>captured===epoch,target);if(captured!==epoch||result===null)return;value=result;stale=false;}
      catch(cause){if(captured===epoch)notice=failureText(cause);}
    },
  };
}
export function watchStickerChoices(client:CoreClient,accountId:string,session:ReturnType<typeof stickerChoices>,changed:()=>void,available:()=>boolean,invalidated:()=>void=()=>{}){
  let disposed=false,watching=false,failed=false,stop:(()=>void)|undefined;
  const unwatch=stickerWork(client).subscribe((id,write)=>{if(!disposed&&id===accountId){if(write){invalidated();session.previous();}changed();}});
  async function read(){if(disposed||!watching||!available())return;const pending=session.read();changed();await pending;changed();}
  void(async()=>{try{const unsubscribe=await client.subscribe(change=>{
    if(!disposed&&(change.kind==="reset"||change.kind==="inventory"||change.kind==="storageUnavailable"||change.kind==="account"&&change.accountId===accountId)){invalidated();session.invalidate();changed();}
  });if(disposed){unsubscribe();return;}stop=unsubscribe;watching=true;changed();}
  catch{if(!disposed){failed=true;watching=false;session.invalidate();changed();}}})();
  return {snapshot:()=>({watching,failed}),read,
    current(row:StickerChoice){const current=session.current(row);return()=>!disposed&&watching&&available()&&current();},
    clipCurrent(row:StickerChoice){const current=session.clipCurrent(row);return()=>!disposed&&watching&&available()&&current();},
    previewCurrent(row:StickerChoice){const current=session.previewCurrent(row);return()=>!disposed&&watching&&available()&&current();},
    packCurrent(row:StickerChoice){const current=session.packCurrent(row);return()=>!disposed&&watching&&available()&&current();},
    sendCurrent(row:StickerChoice){const current=session.sendCurrent(row);return()=>!disposed&&watching&&available()&&current();},
    origin(){const current=session.origin();return()=>!disposed&&watching&&available()&&current();},
    dispose(){disposed=true;watching=false;invalidated();session.invalidate();stop?.();unwatch();},
  };
}
