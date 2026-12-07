import type { CoreFailure,GroupJoinReview,ThreadKey } from "./index";
import { closed,creationAccount,creationToken } from "./groupCreate";
export const groupJoinMethods=["reviewGroupJoin","joinGroupByLink","openJoinedGroup"] as const;
export type GroupJoinMethod=typeof groupJoinMethods[number];
export const joinLink=(v:unknown):v is string=>typeof v==="string"&&v.length<=2048&&!/\s/.test(v)&&/^https:\/\/t\.me\/(?:\+|joinchat\/)[A-Za-z0-9_-]+$/.test(v);
export const maxJoinLink=(v:unknown):v is string=>typeof v==="string"&&v.length<=2048&&!/\s/.test(v)&&/^https:\/\/max\.ru\/join\/[A-Za-z0-9_-]+$/.test(v);
export const joinText=(v:unknown):v is string=>typeof v==="string"&&!/[\u0000-\u001f\u007f-\u009f\u061c\u200e\u200f\u202a-\u202e\u2066-\u2069]/u.test(v)&&!/[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/u.test(v)&&new TextEncoder().encode(v).length<=32768;
export const joinChannel=(v:unknown):v is string=>typeof v==="string"&&!/\s/.test(v)&&/^-[1-9][0-9]{0,19}$/.test(v)&&-BigInt(v)>1000000000000n&&-BigInt(v)<=1000000000000n+9223372036854775807n;
const maxChat=(v:unknown):v is string=>typeof v==="string"&&!/\s/.test(v)&&/^-?[1-9][0-9]{0,18}$/.test(v)&&BigInt(v)>=-9223372036854775808n&&BigInt(v)<=9223372036854775807n;
const chatFor=(v:unknown,max=false)=>max?maxChat(v):joinChannel(v);
export function joinBudget(v:unknown){try{return new TextEncoder().encode(JSON.stringify(v)).length<=131072;}catch{return false;}}
export function validGroupJoinParams(name:GroupJoinMethod,v:unknown){
 return closed(v,name==="reviewGroupJoin"?["accountId","link"]:name==="joinGroupByLink"?["accountId","context"]:["accountId","openContext"])&&creationAccount(v.accountId)&&(name==="reviewGroupJoin"?(joinLink(v.link)||maxJoinLink(v.link)):creationToken(name==="joinGroupByLink"?v.context:v.openContext));
}
export function validGroupJoinReview(v:unknown,accountId:string,max=false):v is GroupJoinReview{
 if(!closed(v,["accountId","context","chatId","title","about","kind","state","canJoin"])||v.accountId!==accountId||!creationAccount(v.accountId)||!joinBudget(v)||!(v.title===null||joinText(v.title))||!(v.about===null||joinText(v.about)))return false;
 if(v.state==="unavailable")return v.canJoin===false&&v.context===null&&v.chatId===null&&v.kind===null;
 if(v.state!=="eligible"&&v.state!=="alreadyMember")return false;
 return v.canJoin===(v.state==="eligible")&&chatFor(v.chatId,max)&&joinText(v.title)&&v.title.trim().length>0&&joinText(v.about)&&(max?v.kind==="basicGroup"||v.kind==="broadcast":v.kind==="supergroup")&&(v.state==="eligible"?creationToken(v.context):v.context===null);
}
export function validJoinedGroup(v:unknown,accountId:string,open:true,max?:boolean):v is {thread:ThreadKey};
export function validJoinedGroup(v:unknown,accountId:string,open?:false,max?:boolean):v is {thread:ThreadKey;openContext:string};
export function validJoinedGroup(v:unknown,accountId:string,open=false,max?:boolean):v is {thread:ThreadKey;openContext?:string}{
 return closed(v,open?["thread"]:["thread","openContext"])&&joinBudget(v)&&closed(v.thread,["accountId","chatId","topicId"])&&v.thread.accountId===accountId&&creationAccount(v.thread.accountId)&&chatFor(v.thread.chatId,max)&&v.thread.topicId===null&&(open||creationToken(v.openContext));
}
export function validJoinApproval(v:unknown):v is {approvalRequested:true}{return closed(v,["approvalRequested"])&&v.approvalRequested===true;}
const refusals=new WeakSet<object>();
export const JOIN_UNKNOWN="Joining may have occurred or a request may have been sent. This action is not retried.";
export const JOIN_REFUSED="This action did not join the group.";
export function groupJoinUnknown():CoreFailure{return {code:"unavailable",message:JOIN_UNKNOWN,outcomeUnknown:true,retrySafe:false};}
// Only a validated transport reply grants this private classification. Throws,
// copied DTOs and matching text cannot establish original settled refusal.
export function decodeGroupJoinRefusal(reply:unknown):CoreFailure|null{
 if(!closed(reply,["ok","error"])||reply.ok!==false||!closed(reply.error,["code","message","retrySafe","groupJoin"])||!joinBudget(reply))return null;
 const e=reply.error,g=e.groupJoin;
 if(e.code!=="unavailable"||e.message!==JOIN_REFUSED||e.retrySafe!==false||!closed(g,["version","outcome","basis","retrySafe"])||g.version!==1||g.outcome!=="not_performed"||!(g.basis==="not_dispatched"||g.basis==="telegram_rejected")||g.retrySafe!==false)return null;
 const value:CoreFailure=Object.freeze({code:"unavailable",message:JOIN_REFUSED,retrySafe:false,groupJoin:Object.freeze({version:1,outcome:"not_performed",basis:g.basis,retrySafe:false})});refusals.add(value);return value;
}
export const isGroupJoinRefusal=(v:unknown):v is CoreFailure=>v!==null&&typeof v==="object"&&refusals.has(v);
