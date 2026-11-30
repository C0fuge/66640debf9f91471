import type { CoreClient,InstalledStickerPacks,StickerChoice,StickerPackChoices,StickerPackSummary,StickerSendTarget,StickerPackSearch } from "../../core";
import { isObject } from "../../core/adapters/client";
import { failureText } from "../thread/shared";
import { stickerId,stickerProof,stickerText,stickerWork,validStickerItem } from "./stickerChoices";
import { stickerCatalogReads } from "./stickerCatalogReads";
const u64=(value:unknown)=>typeof value==="string"&&/^(0|[1-9]\d{0,19})$/.test(value)&&BigInt(value)<=18446744073709551615n;
const within=(value:unknown)=>{try{return new TextEncoder().encode(JSON.stringify(value)).length<=128*1024;}catch{return false;}};
export function validPackSummary(value:unknown):value is StickerPackSummary{
  return isObject(value)&&Object.keys(value).length===5&&stickerId(value.packId)&&stickerText(value.title,4096)
    &&(value.shortName===null||stickerText(value.shortName,4096))&&(value.count===null||u64(value.count))&&(value.installed===null||typeof value.installed==="boolean");
}
export function validInstalledPacks(value:unknown,accountId:string):value is InstalledStickerPacks{
  if(!isObject(value)||Object.keys(value).length!==4||value.accountId!==accountId||value.coverage!=="prefix"||!(value.packContext===null||stickerProof(value.packContext))
    ||!Array.isArray(value.items)||value.items.length>200||!within(value))return false;
  const seen=new Set<string>();return value.items.every(row=>{if(!validPackSummary(row)||seen.has(row.packId))return false;seen.add(row.packId);return true;});
}
export const validStickerPackQuery=(value:unknown):value is string=>stickerText(value,8192)&&value.length>0;
export function validPackSearch(value:unknown,accountId:string,query:string):value is StickerPackSearch{
  if(!isObject(value)||Object.keys(value).length!==5||value.accountId!==accountId||value.query!==query||!validStickerPackQuery(value.query)||value.coverage!=="prefix"||!(value.packContext===null||stickerProof(value.packContext))
    ||!Array.isArray(value.items)||value.items.length>200||!within(value))return false;
  const seen=new Set<string>();return value.items.every(row=>{if(!validPackSummary(row)||seen.has(row.packId))return false;seen.add(row.packId);return true;});
}
export function validPackChoices(value:unknown,accountId:string,packId:string|null,hasTarget:boolean):value is StickerPackChoices{
  if(!isObject(value)||Object.keys(value).length!==9||value.accountId!==accountId||!validPackSummary(value.pack)||packId!==null&&value.pack.packId!==packId||value.coverage!=="prefix"||value.actionContext!==null
    ||!(value.managementContext===null||stickerProof(value.managementContext))||value.pack.installed===null&&value.managementContext!==null
    ||!(value.clipContext===null||stickerProof(value.clipContext))||!(value.previewContext===null||stickerProof(value.previewContext))||!(value.sendContext===null||stickerProof(value.sendContext))||!hasTarget&&value.sendContext!==null
    ||!Array.isArray(value.items)||value.items.length>200||!within(value))return false;
  const seen=new Set<string>();return value.items.every(row=>{if(!validStickerItem(row)||seen.has(row.stickerId))return false;seen.add(row.stickerId);return true;});
}
export interface AssociatedPackSelection {stickerId:string;choicePackContext:string;current:()=>boolean;origin:()=>boolean}
export function stickerPacks(client:CoreClient,accountId:string,sendTarget?:StickerSendTarget,choice?:AssociatedPackSelection){
  const work=stickerCatalogReads(client),favorites=stickerWork(client),target=sendTarget?structuredClone(sendTarget):undefined;
  let epoch=0,detailEpoch=0,managementScope=0,list:InstalledStickerPacks|null=null,search:StickerPackSearch|null=null,query="",detail:StickerPackChoices|null=null,selected:StickerPackSummary|null=null;
  let shown=32,packShown=32,stale=true,notice="",viewKind:"installed"|"choice"|"search"=choice?"choice":"installed",associationUnavailable=false;
  function previous(){++detailEpoch;stale=true;if(detail)notice="Previous sticker observations. Read again before another change.";}
  function invalidate(){++epoch;previous();list=null;search=null;detail=null;selected=null;associationUnavailable=false;shown=32;packShown=32;notice="The account or sticker source changed. Read stickers again.";}
  function clearDetail(){++detailEpoch;detail=null;selected=null;associationUnavailable=false;shown=32;stale=true;notice="";}
  return {snapshot:()=>({list,search,query,detail,selected,shown,packShown,stale,notice,epoch,detailEpoch,viewKind,associationUnavailable,busy:work.busy(accountId)}),invalidate,previous,
    // Favorite admission revokes the installed receipt as well as its documents.
    // Own send previous() above is narrower: its reusable pack receipt survives.
    favoriteChanged:invalidate,
    back:clearDetail,more(){shown=Math.min(detail?.items.length??0,shown+32);},morePacks(){packShown=Math.min((viewKind==="search"?search:list)?.items.length??0,packShown+32);},
    chooseSource(source:"installed"|"search"){if(viewKind!==source){++managementScope;invalidate();viewKind=source;notice="";}},
    setQuery(value:string){if(value!==query){++managementScope;query=value;invalidate();viewKind="search";notice="";}},
    async search(){if(work.busy(accountId)||favorites.writing(accountId))return;if(!validStickerPackQuery(query)){notice="Enter a nonempty pack query of at most 8192 UTF-8 bytes.";return;}
      if(viewKind!=="search")++managementScope;invalidate();viewKind="search";notice="";const original=epoch,requested=query;
      try{const result=await work.run(accountId,()=>client.searchStickerPacks({accountId,query:requested}),()=>original===epoch&&query===requested);
        if(original!==epoch||query!==requested||result===null)return;if(!validPackSearch(result,accountId,requested))throw {code:"internal"};search=result;
      }catch(cause){if(original===epoch&&query===requested)notice=failureText(cause);}
    },
    canInspect:()=>choice!==undefined&&choice.current(),
    managementOrigin(){const captured=managementScope;return()=>captured===managementScope;},
    managementCurrent():()=>boolean{const original=epoch,doc=detailEpoch,value=detail,proof=detail?.managementContext,stamp=JSON.stringify(detail?.pack);
      return()=>original===epoch&&doc===detailEpoch&&(viewKind!=="choice"||choice?.origin()===true)&&!stale&&detail!==null&&value===detail&&typeof detail.pack.installed==="boolean"&&stickerProof(proof)
        &&detail.managementContext===proof&&JSON.stringify(detail.pack)===stamp&&!work.busy(accountId)&&!favorites.writing(accountId);},
    async inspect(){if(!choice||!choice.current()||work.busy(accountId)||favorites.writing(accountId))return;if(viewKind!=="choice")++managementScope;invalidate();viewKind="choice";notice="";
      const original=epoch,doc=detailEpoch;let dispatched=false;const current=()=>original===epoch&&doc===detailEpoch&&choice.current();
      try{const result=await work.run(accountId,()=>{dispatched=true;return client.getStickerChoicePack({accountId,stickerId:choice.stickerId,choicePackContext:choice.choicePackContext,...(target?{sendTarget:structuredClone(target)}:{})});},current);
        if(!current()||!dispatched)return;if(result===null){associationUnavailable=true;return;}
        if(!validPackChoices(result,accountId,null,target!==undefined))throw {code:"internal"};detail=result;selected=result.pack;stale=false;
      }catch(cause){if(original===epoch&&doc===detailEpoch)notice=failureText(cause);}
    },
    clipCurrent(row:StickerChoice):()=>boolean{const original=epoch,doc=detailEpoch,value=detail,proof=detail?.clipContext,stamp=JSON.stringify(row);
      return()=>row.format==="video"&&original===epoch&&doc===detailEpoch&&(viewKind!=="choice"||choice?.origin()===true)&&!stale&&detail!==null&&value===detail&&stickerProof(proof)&&detail?.clipContext===proof&&detail.items.includes(row)&&JSON.stringify(row)===stamp&&!work.busy(accountId)&&!favorites.writing(accountId);},
    previewCurrent(row:StickerChoice):()=>boolean{const original=epoch,doc=detailEpoch,value=detail,proof=detail?.previewContext,stamp=JSON.stringify(row);
      return()=>original===epoch&&doc===detailEpoch&&(viewKind!=="choice"||choice?.origin()===true)&&!stale&&detail!==null&&value===detail&&stickerProof(proof)&&detail?.previewContext===proof&&detail.items.includes(row)&&JSON.stringify(row)===stamp&&!work.busy(accountId)&&!favorites.writing(accountId);},
    sendCurrent(row:StickerChoice):()=>boolean{const original=epoch,doc=detailEpoch,value=detail,proof=detail?.sendContext,stamp=JSON.stringify(row);
      return()=>target!==undefined&&original===epoch&&doc===detailEpoch&&(viewKind!=="choice"||choice?.origin()===true)&&!stale&&detail!==null&&value===detail&&stickerProof(proof)&&detail?.sendContext===proof&&detail.items.includes(row)&&JSON.stringify(row)===stamp&&!work.busy(accountId)&&!favorites.writing(accountId);},
    async read(){if(work.busy(accountId)||favorites.writing(accountId))return;if(viewKind!=="installed")++managementScope;invalidate();viewKind="installed";notice="";const original=epoch;
      try{const result=await work.run(accountId,()=>client.listInstalledStickerPacks({accountId}),()=>original===epoch);if(original!==epoch||result===null)return;
        if(!validInstalledPacks(result,accountId))throw {code:"internal"};list=result;
      }catch(cause){if(original===epoch)notice=failureText(cause);}
    },
    async open(row:StickerPackSummary){const catalog=viewKind==="search"?search:list;
      if(work.busy(accountId)||favorites.writing(accountId)||!catalog?.items.includes(row)||!stickerProof(catalog.packContext))return;
      const original=epoch,source=viewKind,requested=query,receipt=catalog,proof=catalog.packContext,stamp=JSON.stringify(row);clearDetail();selected=row;const doc=detailEpoch;
      try{const result=await work.run(accountId,()=>client.getStickerPackChoices({accountId,packId:row.packId,packContext:proof,...(target?{sendTarget:structuredClone(target)}:{})}),()=>original===epoch&&doc===detailEpoch);
        if(original!==epoch||doc!==detailEpoch||viewKind!==source||(viewKind==="search"?search:list)!==receipt||query!==requested||JSON.stringify(row)!==stamp||result===null)return;
        if(!validPackChoices(result,accountId,row.packId,target!==undefined))throw {code:"internal"};detail=result;stale=false;
      }catch(cause){if(original===epoch&&doc===detailEpoch)notice=failureText(cause);}
    },
  };
}
