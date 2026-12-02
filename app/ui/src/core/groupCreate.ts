import type { CoreFailure,GroupCreateChoices,GroupCreateReview,ThreadKey } from "./index";
import { photoLabel,validPhotoThread } from "./groupPhoto";

export const groupCreateMethods=["readGroupCreateChoices","reviewGroupCreate","createGroup","openCreatedGroup"] as const;
export type GroupCreateMethod=typeof groupCreateMethods[number];
export const closed=(v:unknown,keys:readonly string[]):v is Record<string,unknown>=>v!==null&&typeof v==="object"&&!Array.isArray(v)&&Object.keys(v).length===keys.length&&keys.every(k=>Object.hasOwn(v,k));
export const creationLabel=(v:unknown):v is string=>photoLabel(v)&&!/[\u007f-\u009f\u061c\u200e\u200f]/u.test(v);
export const creationAccount=(v:unknown):v is string=>creationLabel(v)&&new TextEncoder().encode(v).length<=256&&!v.startsWith("local:");
export const creationToken=(v:unknown):v is string=>creationLabel(v)&&new TextEncoder().encode(v).length<=4096;
export const creationTitle=(v:unknown):v is string=>creationLabel(v)&&v.length<=128;
export const creationUser=(v:unknown):v is string=>typeof v==="string"&&/^[1-9][0-9]{0,18}$/.test(v)&&BigInt(v)<=9223372036854775807n;
export const creationUsername=(v:unknown):v is string|null=>v===null||typeof v==="string"&&/^[A-Za-z][A-Za-z0-9_]{0,31}$/.test(v);
export function validGroupCreateParams(name:GroupCreateMethod,v:unknown):boolean {
 const keys=name==="readGroupCreateChoices"?["accountId"]:name==="reviewGroupCreate"?["accountId","choiceContext","userId","title"]:name==="createGroup"?["accountId","context"]:["accountId","openContext"];
 return closed(v,keys)&&creationAccount(v.accountId)&&(name==="readGroupCreateChoices"||name==="reviewGroupCreate"&&creationToken(v.choiceContext)&&creationUser(v.userId)&&creationTitle(v.title)||name==="createGroup"&&creationToken(v.context)||name==="openCreatedGroup"&&creationToken(v.openContext));
}
export function validGroupCreateChoices(v:unknown,accountId:string):v is GroupCreateChoices {
 if(!closed(v,["accountId","choiceContext","items"])||v.accountId!==accountId||!(v.choiceContext===null||creationToken(v.choiceContext))||!Array.isArray(v.items)||v.items.length>256)return false;
 const ids=new Set<string>();
 for(const row of v.items){if(!closed(row,["userId","label","username"])||!creationUser(row.userId)||!creationLabel(row.label)||row.label===row.userId||!creationUsername(row.username)||ids.has(row.userId))return false;ids.add(row.userId);}
 try{return new TextEncoder().encode(JSON.stringify(v)).length<=131072;}catch{return false;}
}
export function validGroupCreateReview(v:unknown,p:{accountId:string;userId:string;title:string}):v is GroupCreateReview {
 if(!closed(v,["accountId","context","title","userId","userLabel","kind","autoDeleteSeconds","canCreate"])||v.accountId!==p.accountId||v.userId!==p.userId||v.title!==p.title||!creationTitle(v.title)||!creationUser(v.userId)||!(v.context===null||creationToken(v.context))||!(v.userLabel===null||creationLabel(v.userLabel)&&v.userLabel!==v.userId)||!(v.kind===null||v.kind==="basicGroup")||!(v.autoDeleteSeconds===null||Number.isSafeInteger(v.autoDeleteSeconds)&&(v.autoDeleteSeconds as number)>=0&&(v.autoDeleteSeconds as number)<=2147483647)||typeof v.canCreate!=="boolean")return false;
 return v.canCreate?v.context!==null&&v.userLabel!==null&&v.kind==="basicGroup"&&v.autoDeleteSeconds!==null:v.context===null;
}
export function validCreatedGroup(v:unknown,accountId:string,open:true):v is {thread:ThreadKey};
export function validCreatedGroup(v:unknown,accountId:string,open?:false):v is {thread:ThreadKey;openContext:string};
export function validCreatedGroup(v:unknown,accountId:string,open=false):v is {thread:ThreadKey;openContext?:string} {
 return closed(v,open?["thread"]:["thread","openContext"])&&validPhotoThread(v.thread)&&v.thread.accountId===accountId&&(open||creationToken(v.openContext));
}
const refusals=new WeakSet<object>();
export function groupCreateUnknown():CoreFailure{return {code:"unavailable",message:"A group may have been created. This action is not retried.",outcomeUnknown:true,retrySafe:false};}
// Only the internal transport decoder can mark a positive settled classification.
// A thrown lookalike, generic code or native message cannot become a refusal.
export function decodeGroupCreateRefusal(reply:unknown):CoreFailure|null {
 if(!closed(reply,["ok","error"])||reply.ok!==false||!closed(reply.error,["code","message","retrySafe","groupCreate"]))return null;
 const e=reply.error,g=e.groupCreate;
 if(e.code!=="unavailable"||e.message!=="The group was not created."||e.retrySafe!==false||!closed(g,["version","outcome","basis","retrySafe"])||g.version!==1||g.outcome!=="not_created"||!(g.basis==="not_dispatched"||g.basis==="telegram_rejected")||g.retrySafe!==false)return null;
 const value:CoreFailure=Object.freeze({code:"unavailable",message:"The group was not created.",retrySafe:false,groupCreate:Object.freeze({version:1,outcome:"not_created",basis:g.basis,retrySafe:false})});refusals.add(value);return value;
}
export const isGroupCreateRefusal=(v:unknown):v is CoreFailure=>v!==null&&typeof v==="object"&&refusals.has(v);
