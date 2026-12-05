import type { ChatLeaveReceipt,ChatLeaveReview,ThreadKey } from "./index";
import { closed,creationAccount,creationLabel } from "./groupCreate";
import { validPhotoThread } from "./groupPhoto";
export const chatLeaveMethods=["reviewChatLeave","discardChatLeave","leaveChat","chatLeaveStatus"] as const;
export type ChatLeaveMethod=typeof chatLeaveMethods[number];
export const leaveToken=(v:unknown):v is string=>typeof v==="string"&&/^[0-9a-f]{32}$/.test(v);
export const leaveThread=(v:unknown):v is ThreadKey=>validPhotoThread(v)&&creationAccount(v.accountId);
export const sameLeaveThread=(v:unknown,t:ThreadKey):v is ThreadKey=>leaveThread(v)&&t.topicId===null&&v.accountId===t.accountId&&v.chatId===t.chatId;
function bounded(v:unknown){try{return new TextEncoder().encode(JSON.stringify(v)).length<=128*1024;}catch{return false;}}
export function validLeaveParams(name:ChatLeaveMethod,v:unknown):boolean {
 if(name==="chatLeaveStatus")return closed(v,["attempt"])&&leaveToken(v.attempt);
 return closed(v,name==="reviewChatLeave"?["thread"]:["thread","context"])&&leaveThread(v.thread)&&(name==="reviewChatLeave"||leaveToken(v.context));
}
export function validLeaveReview(v:unknown,t:ThreadKey):v is ChatLeaveReview {
 if(!closed(v,["thread","accountLabel","peerLabel","kind","context","canLeave"])||!sameLeaveThread(v.thread,t)||!creationLabel(v.accountLabel)||!bounded(v))return false;
 return v.canLeave===false?v.peerLabel===null&&v.kind===null&&v.context===null:
  v.canLeave===true&&creationLabel(v.peerLabel)&&["basicGroup","supergroup","broadcast"].includes(v.kind as string)&&leaveToken(v.context);
}
export function validLeaveReceipt(v:unknown,t?:ThreadKey,attempt?:string):v is ChatLeaveReceipt {
 return closed(v,["thread","attempt","status"])&&leaveThread(v.thread)&&(!t||sameLeaveThread(v.thread,t))&&leaveToken(v.attempt)&&(attempt===undefined||v.attempt===attempt)&&["pending","acknowledged","unknown"].includes(v.status as string)&&bounded(v);
}
export const leaveUnknown=()=>({code:"unavailable" as const,message:"The leave outcome is unknown. This attempt cannot be retried.",outcomeUnknown:true as const,retrySafe:false as const});
// Transport-local scope invalidation carries no remote authority or proof.
const listeners=new WeakMap<object,Set<(accountId:string|null)=>void>>();
export function watchLeaveAuthority(client:{reviewChatLeave:object},listener:(accountId:string|null)=>void){const key=client.reviewChatLeave;let group=listeners.get(key);if(!group){group=new Set();listeners.set(key,group);}const owned=group;owned.add(listener);return()=>{owned.delete(listener);};}
export function invalidateLeaveAuthority(owner:object,accountId:string|null){listeners.get(owner)?.forEach(listener=>listener(accountId));}
