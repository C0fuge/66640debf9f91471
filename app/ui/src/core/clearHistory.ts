import type { ClearHistoryReceipt,ClearHistoryReview,ThreadKey } from "./index";
import { closed,creationAccount,creationLabel,creationToken } from "./groupCreate";
import { validPhotoThread } from "./groupPhoto";
export const clearHistoryMethods=["reviewClearHistory","clearHistory","clearHistoryStatus"] as const;
export type ClearHistoryMethod=typeof clearHistoryMethods[number];
export const validHistoryGeneration=(v:unknown):v is string=>typeof v==="string"&&/^[1-9][0-9]{0,18}:(0|[1-9][0-9]{0,18})$/.test(v)&&BigInt(v.split(":")[0])<=9223372036854775807n&&BigInt(v.split(":")[1])<=9223372036854775807n;
export const newerHistoryGeneration=(v:string,previous:string)=>{const [incarnation,generation]=v.split(":"),[oldIncarnation,oldGeneration]=previous.split(":");return incarnation!==oldIncarnation||BigInt(generation)>BigInt(oldGeneration);};
export const clearBoundary=(v:unknown):v is string=>typeof v==="string"&&/^[1-9][0-9]{0,9}$/.test(v)&&BigInt(v)<=2147483647n;
export const sameClearThread=(v:unknown,t:ThreadKey):v is ThreadKey=>validPhotoThread(v)&&v.accountId===t.accountId&&v.chatId===t.chatId&&t.topicId===null;
export function boundedClearResult(v:unknown){try{return new TextEncoder().encode(JSON.stringify(v)).length<=128*1024;}catch{return false;}}
export function validClearParams(name:ClearHistoryMethod,v:unknown):boolean {
 if(name==="clearHistoryStatus")return closed(v,["attempt"])&&creationToken(v.attempt);
 return closed(v,name==="clearHistory"?["thread","context"]:["thread"])&&validPhotoThread(v.thread)&&(name!=="clearHistory"||creationToken(v.context));
}
export function validClearReview(v:unknown,t:ThreadKey):v is ClearHistoryReview {
 if(!closed(v,["thread","accountLabel","peerLabel","kind","boundaryId","context","canClear"])||!sameClearThread(v.thread,t)||!creationLabel(v.accountLabel)||!boundedClearResult(v))return false;
 if(v.canClear===false)return v.peerLabel===null&&v.kind===null&&v.boundaryId===null&&v.context===null;
 return v.canClear===true&&creationLabel(v.peerLabel)&&(v.kind==="dm"||v.kind==="basicGroup")&&clearBoundary(v.boundaryId)&&creationToken(v.context);
}
export function validClearReceipt(v:unknown,t?:ThreadKey,attempt?:string):v is ClearHistoryReceipt {
 return closed(v,["thread","attempt","status"])&&validPhotoThread(v.thread)&&creationAccount(v.thread.accountId)&&(!t||sameClearThread(v.thread,t))&&creationToken(v.attempt)&&(attempt===undefined||v.attempt===attempt)&&["pending","acknowledged","unknown"].includes(v.status as string)&&boundedClearResult(v);
}

// Transport-local admission signal: it carries scope only, never proof material.
const authorityListeners=new WeakMap<object,Set<(accountId:string|null)=>void>>();
export function watchClearAuthority(client:{reviewClearHistory:object},listener:(accountId:string|null)=>void){const key=client.reviewClearHistory;let set=authorityListeners.get(key);if(!set){set=new Set();authorityListeners.set(key,set);}const group=set;group.add(listener);return()=>{group.delete(listener);};}
export function invalidateClearAuthority(owner:object,accountId:string|null){authorityListeners.get(owner)?.forEach(listener=>listener(accountId));}
