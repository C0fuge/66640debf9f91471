import type { CoreClient,InstalledStickerPacks,StickerChoice,StickerPackChoices,StickerPackSummary,StickerSendTarget } from "../../core";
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
export function validPackChoices(value:unknown,accountId:string,packId:string,hasTarget:boolean):value is StickerPackChoices{
  if(!isObject(value)||Object.keys(value).length!==7||value.accountId!==accountId||!validPackSummary(value.pack)||value.pack.packId!==packId||value.coverage!=="prefix"||value.actionContext!==null
    ||!(value.previewContext===null||stickerProof(value.previewContext))||!(value.sendContext===null||stickerProof(value.sendContext))||!hasTarget&&value.sendContext!==null
    ||!Array.isArray(value.items)||value.items.length>200||!within(value))return false;
  const seen=new Set<string>();return value.items.every(row=>{if(!validStickerItem(row)||seen.has(row.stickerId))return false;seen.add(row.stickerId);return true;});
}
export function stickerPacks(client:CoreClient,accountId:string,sendTarget?:StickerSendTarget){
  const work=stickerCatalogReads(client),favorites=stickerWork(client),target=sendTarget?structuredClone(sendTarget):undefined;
  let epoch=0,detailEpoch=0,list:InstalledStickerPacks|null=null,detail:StickerPackChoices|null=null,selected:StickerPackSummary|null=null;
  let shown=32,packShown=32,stale=true,notice="";
  function previous(){++detailEpoch;stale=true;if(detail)notice="Previous sticker observations. Read again before another change.";}
  function invalidate(){++epoch;previous();list=null;detail=null;selected=null;shown=32;packShown=32;notice="The account or sticker source changed. Read stickers again.";}
  function clearDetail(){++detailEpoch;detail=null;selected=null;shown=32;stale=true;notice="";}
  return {snapshot:()=>({list,detail,selected,shown,packShown,stale,notice,epoch,detailEpoch,busy:work.busy(accountId)}),invalidate,previous,
    // Favorite admission revokes the installed receipt as well as its documents.
    // Own send previous() above is narrower: its reusable pack receipt survives.
    favoriteChanged:invalidate,
    back:clearDetail,more(){shown=Math.min(detail?.items.length??0,shown+32);},morePacks(){packShown=Math.min(list?.items.length??0,packShown+32);},
    previewCurrent(row:StickerChoice){const original=epoch,doc=detailEpoch,value=detail,proof=detail?.previewContext,stamp=JSON.stringify(row);
      return()=>original===epoch&&doc===detailEpoch&&!stale&&detail!==null&&value===detail&&stickerProof(proof)&&detail?.previewContext===proof&&detail.items.includes(row)&&JSON.stringify(row)===stamp&&!work.busy(accountId)&&!favorites.writing(accountId);},
    sendCurrent(row:StickerChoice){const original=epoch,doc=detailEpoch,value=detail,proof=detail?.sendContext,stamp=JSON.stringify(row);
      return()=>target!==undefined&&original===epoch&&doc===detailEpoch&&!stale&&detail!==null&&value===detail&&stickerProof(proof)&&detail?.sendContext===proof&&detail.items.includes(row)&&JSON.stringify(row)===stamp&&!work.busy(accountId)&&!favorites.writing(accountId);},
    async read(){if(work.busy(accountId)||favorites.writing(accountId))return;invalidate();notice="";const original=epoch;
      try{const result=await work.run(accountId,()=>client.listInstalledStickerPacks({accountId}),()=>original===epoch);if(original!==epoch||result===null)return;
        if(!validInstalledPacks(result,accountId))throw {code:"internal"};list=result;
      }catch(cause){if(original===epoch)notice=failureText(cause);}
    },
    async open(row:StickerPackSummary){if(work.busy(accountId)||favorites.writing(accountId)||!list?.items.includes(row)||!stickerProof(list.packContext))return;
      const original=epoch,receipt=list,proof=list.packContext,stamp=JSON.stringify(row);clearDetail();selected=row;const doc=detailEpoch;
      try{const result=await work.run(accountId,()=>client.getStickerPackChoices({accountId,packId:row.packId,packContext:proof,...(target?{sendTarget:structuredClone(target)}:{})}),()=>original===epoch&&doc===detailEpoch);
        if(original!==epoch||doc!==detailEpoch||list!==receipt||JSON.stringify(row)!==stamp||result===null)return;
        if(!validPackChoices(result,accountId,row.packId,target!==undefined))throw {code:"internal"};detail=result;stale=false;
      }catch(cause){if(original===epoch&&doc===detailEpoch)notice=failureText(cause);}
    },
  };
}
