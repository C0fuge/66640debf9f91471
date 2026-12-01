import type { GroupMemberBanView,ThreadKey } from "./index";
import { inviteHumanLabel,invitePeerId,inviteUserId } from "./groupMemberInvite";
const exact=(value:unknown,keys:string[]):value is Record<string,unknown>=>value!==null&&typeof value==="object"&&!Array.isArray(value)&&Object.keys(value).length===keys.length&&keys.every(key=>Object.hasOwn(value,key));
const observationLabel=(value:unknown):value is string=>typeof value==="string"&&!/[\u0000-\u001f\u007f\u202a-\u202e\u2066-\u2069]/u.test(value)&&!/[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/u.test(value)&&new TextEncoder().encode(value).length<=32*1024;
export function validGroupMemberBan(value:unknown,thread:ThreadKey,userId:string):value is GroupMemberBanView{
  if(!exact(value,["thread","userId","context","title","userLabel","kind","state","canSet"])||!exact(value.thread,["accountId","chatId","topicId"])||!invitePeerId(thread.accountId)||!invitePeerId(thread.chatId)||thread.topicId!==null||value.thread.accountId!==thread.accountId||value.thread.chatId!==thread.chatId||value.thread.topicId!==null||!inviteUserId(userId)||value.userId!==userId)return false;
  if(!(value.title===null||observationLabel(value.title))||!(value.userLabel===null||observationLabel(value.userLabel))||!(value.kind===null||value.kind==="supergroup")||!["member","permanently_banned","unavailable"].includes(value.state as string)||typeof value.canSet!=="boolean")return false;
  if(!(value.context===null||typeof value.context==="string"&&value.context.length>0&&new TextEncoder().encode(value.context).length<=4096&&!/[\u0000-\u001f\u007f]/u.test(value.context)))return false;
  try{if(new TextEncoder().encode(JSON.stringify(value)).length>128*1024)return false;}catch{return false;}
  // Known observations are useful without authority or complete actionable labels.
  return value.canSet?value.state!=="unavailable"&&value.context!==null&&inviteHumanLabel(value.title)&&inviteHumanLabel(value.userLabel)&&value.kind==="supergroup":value.context===null;
}
