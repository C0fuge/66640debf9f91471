import type { CoreClient,PastStickerReceipt,PastStickerReceiptPage } from "../../core";
import { isObject } from "../../core/adapters/client";
import { failureText } from "../thread/shared";
import { stickerId,stickerProof,stickerText } from "./stickerChoices";
import { stickerCatalogReads } from "./stickerCatalogReads";
const hex=(value:unknown)=>typeof value==="string"&&/^[a-f0-9]{32}$/.test(value);
const nativeId=(value:unknown)=>typeof value==="string"&&/^[1-9]\d{0,9}$/.test(value)&&BigInt(value)<=2147483647n;
export const savedMillis=(value:unknown):value is string=>typeof value==="string"&&/^(0|-?[1-9]\d{0,18})$/.test(value)&&BigInt(value)>=-9223372036854775808n&&BigInt(value)<=9223372036854775807n;
export function validPastStickerReceipt(value:unknown,accountId:string):value is PastStickerReceipt{
  if(!isObject(value)||Object.keys(value).length!==8||!hex(value.sendId)||!isObject(value.thread)||Object.keys(value.thread).length!==3
    ||value.thread.accountId!==accountId||!stickerId(value.thread.chatId)||!(value.thread.topicId===null||stickerId(value.thread.topicId))
    ||!(value.destinationTitle===null||stickerText(value.destinationTitle,4096))||!savedMillis(value.createdAt)||!savedMillis(value.updatedAt)
    ||!(value.messageId===null||nativeId(value.messageId)))return false;
  switch(value.status){
    case "queued":case "sending":return value.messageId===null&&value.errorCode===null;
    case "sent":return nativeId(value.messageId)&&value.errorCode===null;
    case "refused":return value.messageId===null&&["conflict","unavailable","unsupported","invalidResult"].includes(value.errorCode as string);
    case "unknown":return value.messageId===null&&value.errorCode==="outcomeUnknown";
    default:return false;
  }
}
export function validPastStickerPage(value:unknown,accountId:string):value is PastStickerReceiptPage{
  if(!isObject(value)||Object.keys(value).length!==5||value.accountId!==accountId||value.source!=="cachedJournal"||value.historicalOnly!==true
    ||!(value.nextCursor===null||stickerProof(value.nextCursor))||!Array.isArray(value.items)||value.items.length>32)return false;
  try{if(new TextEncoder().encode(JSON.stringify(value)).length>256*1024)return false;}catch{return false;}
  const seen=new Set<string>();return value.items.every(row=>{if(!validPastStickerReceipt(row,accountId)||seen.has(row.sendId))return false;seen.add(row.sendId);return true;});
}
export function stickerReceiptHistory(client:CoreClient,accountId:string){
  const work=stickerCatalogReads(client);let epoch=0,value:PastStickerReceiptPage|null=null,notice="",boundary:string|null=null;
  // Constant memory: detect immediate repeated/two-page cycles; never retain the
  // journal or treat a short page as a completeness statement.
  function invalidate(){++epoch;value=null;boundary=null;notice="Saved sticker attempts changed. Read the saved page again.";}
  return {snapshot:()=>({value,notice,busy:work.busy(accountId)}),invalidate,
    async read(older=false){if(work.busy(accountId))return;const cursor=older?value?.nextCursor:null;if(older&&!stickerProof(cursor))return;
      const original=++epoch,oldBoundary=boundary;value=null;notice="";
      try{const page=await work.run(accountId,()=>client.listStickerSendReceipts({accountId,limit:32,cursor:cursor??null}),()=>original===epoch);
        if(original!==epoch||page===null)return;if(!validPastStickerPage(page,accountId)||page.nextCursor!==null&&(page.nextCursor===cursor||older&&page.nextCursor===oldBoundary))throw {code:"internal"};
        boundary=cursor??null;value=page;
      }catch(cause){if(original===epoch)notice=failureText(cause);}
    },
  };
}
