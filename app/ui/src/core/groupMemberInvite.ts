import type { GroupInviteChoices,GroupMemberInviteView,ThreadKey } from "./index";
const isObject=(value:unknown):value is Record<string,unknown>=>value!==null&&typeof value==="object"&&!Array.isArray(value);

const text=(value:unknown,max:number):value is string=>typeof value==="string"&&!/[\u0000-\u001f\u007f\u202a-\u202e\u2066-\u2069]/u.test(value)&&!/[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/u.test(value)&&new TextEncoder().encode(value).length<=max;
export const inviteHumanLabel=(value:unknown):value is string=>text(value,32*1024)&&value.trim().length>0&&!/^(?:[+\d\s().-]+|local:.*)$/u.test(value)&&!/(?:https?:\/\/|tg:\/\/|t\.me\/)/iu.test(value);
export const inviteUserId=(value:unknown):value is string=>typeof value==="string"&&/^[1-9]\d{0,18}$/.test(value)&&BigInt(value)<=9223372036854775807n;
export const invitePeerId=(value:unknown):value is string=>text(value,256)&&value.length>0&&!value.startsWith("local:");
const exact=(value:unknown,keys:string[]):value is Record<string,unknown>=>isObject(value)&&Object.keys(value).length===keys.length&&keys.every(key=>Object.hasOwn(value,key));
const context=(value:unknown)=>value===null||text(value,4096)&&value.length>0;
const bounded=(value:unknown)=>{try{return new TextEncoder().encode(JSON.stringify(value)).length<=128*1024;}catch{return false;}};
const sameThread=(value:unknown,thread:ThreadKey)=>exact(value,["accountId","chatId","topicId"])&&invitePeerId(thread.accountId)&&invitePeerId(thread.chatId)&&thread.topicId===null&&value.accountId===thread.accountId&&value.chatId===thread.chatId&&value.topicId===null;
export function validGroupInviteChoices(value:unknown,thread:ThreadKey):value is GroupInviteChoices{
  if(!exact(value,["thread","choiceContext","items"])||!sameThread(value.thread,thread)||!context(value.choiceContext)||!Array.isArray(value.items)||value.items.length>256||!bounded(value))return false;
  const ids=new Set<string>();
  return value.items.every(item=>{if(!exact(item,["userId","label","username"])||!inviteUserId(item.userId)||ids.has(item.userId)||!inviteHumanLabel(item.label)||!(item.username===null||text(item.username,32*1024)&&/^[A-Za-z][A-Za-z0-9_]{0,31}$/.test(item.username)))return false;ids.add(item.userId);return true;});
}
export function validGroupMemberInvite(value:unknown,thread:ThreadKey,userId:string):value is GroupMemberInviteView{
  if(!exact(value,["thread","userId","context","title","userLabel","kind","eligibility","canInvite"])||!sameThread(value.thread,thread)||!inviteUserId(userId)||value.userId!==userId||!context(value.context)||!(value.title===null||inviteHumanLabel(value.title))||!(value.userLabel===null||inviteHumanLabel(value.userLabel))||!(value.kind===null||value.kind==="basicGroup"||value.kind==="supergroup")||!["eligible","already_member","unavailable"].includes(value.eligibility as string)||typeof value.canInvite!=="boolean"||!bounded(value))return false;
  // Native eligibility may remain known when App cannot issue pair authority.
  return value.eligibility==="eligible"?value.title!==null&&value.userLabel!==null&&value.kind!==null&&(value.canInvite?value.context!==null:value.context===null):!value.canInvite&&value.context===null;
}
