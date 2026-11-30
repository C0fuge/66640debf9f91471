import type { CoreClient,StickerChoice,StickerSendIntent,StickerSendReceipt,StickerSendTarget } from "../../core";
import { stickerWriteLane } from "../accounts/stickerWrites";
import { isObject } from "../../core/adapters/client";
import { outcomeUnknown } from "../thread/actions";
import { failureText,threadId } from "../thread/shared";
const key=(value:unknown):value is string=>typeof value==="string"&&/^[A-Za-z0-9_-]{1,64}$/.test(value);
const hex=(value:unknown):value is string=>typeof value==="string"&&/^[a-f0-9]{32}$/.test(value);
const positiveId=(value:unknown):value is string=>typeof value==="string"&&/^[1-9]\d{0,9}$/.test(value)&&BigInt(value)<=2147483647n;
const errors=new Set(["conflict","unavailable","unsupported","invalidResult"]);
export function validStickerReceipt(value:unknown,requestKey:string):value is StickerSendReceipt{
  if(!isObject(value)||Object.keys(value).length!==5||!key(value.requestKey)||value.requestKey!==requestKey
    ||!(value.sendId===null||hex(value.sendId))||!(value.messageId===null||positiveId(value.messageId)))return false;
  switch(value.status){
    case "pending":return value.sendId===null&&value.messageId===null&&value.errorCode===null;
    case "queued":case "sending":return hex(value.sendId)&&value.messageId===null&&value.errorCode===null;
    case "sent":return hex(value.sendId)&&positiveId(value.messageId)&&value.errorCode===null;
    case "refused":return hex(value.sendId)&&value.messageId===null&&typeof value.errorCode==="string"&&errors.has(value.errorCode);
    case "unknown":return value.messageId===null&&value.errorCode==="outcomeUnknown";
    default:return false;
  }
}
export function stickerIntent(target:StickerSendTarget,stickerId:string,sendContext:string,requestKey:string):Readonly<StickerSendIntent>{
  const intent=structuredClone({...target,stickerId,sendContext,requestKey});Object.freeze(intent.thread);
  if(intent.replyTo){Object.freeze(intent.replyTo.ownerContext);Object.freeze(intent.replyTo);}return Object.freeze(intent);
}
export function sendTargetKey(target:StickerSendTarget){return JSON.stringify([threadId(target.thread),target.replyTo]);}
const intentKey=(value:StickerSendIntent)=>JSON.stringify([value.thread.accountId,value.thread.chatId,value.thread.topicId,value.stickerId,value.sendContext,value.requestKey,
  value.replyTo?[value.replyTo.messageId,value.replyTo.rowKey,value.replyTo.ownerContext.accountId,value.replyTo.ownerContext.sessionId,value.replyTo.ownerContext.contextToken]:null]);
export interface StickerSendRecord {
  intent:Readonly<StickerSendIntent>;label:string|null;item:StickerChoice;historical:boolean;
  phase:"submitting"|"returned"|"unverified"|"refused";receipt:StickerSendReceipt|null;notice:string;
}
const ledgers=new WeakMap<CoreClient,ReturnType<typeof createLedger>>();
export function stickerSends(client:CoreClient){let ledger=ledgers.get(client);if(!ledger){ledger=createLedger(client);ledgers.set(client,ledger);}return ledger;}
function rank(value:StickerSendReceipt){return value.status==="pending"||value.status==="unknown"&&value.sendId===null?0:value.status==="queued"?1:value.status==="sending"?2:3;}
function createLedger(client:CoreClient){
  const lane=stickerWriteLane(client);
  const records=new Map<string,StickerSendRecord>(),writes=new Map<string,StickerSendRecord>(),reads=new Set<string>(),readRecords=new Set<StickerSendRecord>(),listeners=new Set<()=>void>(),changed=()=>listeners.forEach(listener=>listener());
  lane.subscribe(()=>changed());
  const identity=(value:StickerSendIntent)=>JSON.stringify([value.thread.accountId,value.requestKey]);
  const terminal=(record:StickerSendRecord)=>record.phase==="refused"||record.receipt?.status==="sent"||record.receipt?.status==="refused";
  function prune(){const done=[...records].filter(([,record])=>terminal(record)&&writes.get(record.intent.thread.accountId)!==record&&!readRecords.has(record));
    for(const [key] of done.slice(0,Math.max(0,done.length-8)))records.delete(key);
  }
  function adopt(record:StickerSendRecord,value:StickerSendReceipt){
    const old=record.receipt;if(old?.sendId&&value.sendId&&old.sendId!==value.sendId)throw {code:"internal"};
    if(value.status==="unknown"&&value.sendId===null||!old||rank(value)>=rank(old))record.receipt=Object.freeze({...value});record.phase="returned";record.notice="";
  }
  return {subscribe(listener:()=>void){listeners.add(listener);return()=>{listeners.delete(listener);};},
    snapshot(accountId:string){const items=[...records.values()].filter(record=>record.intent.thread.accountId===accountId);return {record:items.at(-1)??null,records:items,busy:writes.has(accountId)||lane.busy(accountId),reading:reads.has(accountId)};},
    historical(accountId:string){for(const record of records.values())if(record.intent.thread.accountId===accountId)record.historical=true;changed();},
    async submit(intent:Readonly<StickerSendIntent>,label:string|null,item:StickerChoice,current:()=>boolean,receiptCurrent:()=>boolean,admitted:()=>void){
      const account=intent.thread.accountId,old=records.get(identity(intent));if(writes.has(account)||!current())return null;
      if(old?.intent.requestKey===intent.requestKey){if(intentKey(old.intent)!==intentKey(intent))throw {code:"conflict"};return old;}
      if(writes.size+reads.size>=4)throw {code:"conflict"};
      if([...records.values()].filter(record=>!terminal(record)).length>=16)throw {code:"conflict",stickerCapacity:true};
      const record:StickerSendRecord={intent:stickerIntent(intent,intent.stickerId,intent.sendContext,intent.requestKey),label,item:structuredClone(item),historical:false,phase:"submitting",receipt:null,notice:""};
      const release=lane.enter(account);if(!release)throw {code:"conflict"};
      for(const record of records.values())if(record.intent.thread.accountId===account)record.historical=true;
      records.set(identity(intent),record);writes.set(account,record);
      try{admitted();changed();const value=await client.enqueueSticker(record.intent);
        if(!receiptCurrent()){record.phase=record.receipt?"returned":"unverified";record.historical=true;return record;}
        if(!validStickerReceipt(value,intent.requestKey))throw {code:"internal",outcomeUnknown:true};adopt(record,value);
      }catch(cause){record.phase=record.receipt?"returned":receiptCurrent()&&!outcomeUnknown(cause)?"refused":"unverified";record.notice=record.phase==="refused"?failureText(cause):"The sticker may have been sent. Check the original receipt; do not send it again.";}
      finally{writes.delete(account);release();prune();changed();}return record;
    },
    async check(record:StickerSendRecord,current:()=>boolean){
      const account=record.intent.thread.accountId;if(reads.has(account)||!current())return;if(writes.size+reads.size>=4)throw {code:"conflict"};
      reads.add(account);readRecords.add(record);record.notice="";changed();
      try{const value=await client.getStickerAdmission(record.intent);if(!current())return;
        if(!validStickerReceipt(value,record.intent.requestKey))throw {code:"internal"};adopt(record,value);
      }catch{if(current())record.notice="Could not verify the original sticker receipt. Do not send it again.";}
      finally{reads.delete(account);readRecords.delete(record);prune();changed();}
    },
  };
}
