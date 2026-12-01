import type { AdminRights,GroupMemberAdminView,ThreadKey } from "./index";
import { inviteHumanLabel,invitePeerId,inviteUserId } from "./groupMemberInvite";
export const adminRightKeys=["change_info","delete_messages","ban_users","invite_users","pin_messages","add_admins","manage_call","manage_topics"] as const;
const exact=(value:unknown,keys:readonly string[]):value is Record<string,unknown>=>value!==null&&typeof value==="object"&&!Array.isArray(value)&&Object.keys(value).length===keys.length&&keys.every(key=>Object.hasOwn(value,key));
export const validAdminRights=(value:unknown):value is AdminRights=>exact(value,adminRightKeys)&&adminRightKeys.every(key=>typeof value[key]==="boolean");
export const emptyAdminRights=():AdminRights=>Object.fromEntries(adminRightKeys.map(key=>[key,false])) as unknown as AdminRights;
const observation=(value:unknown):value is string=>typeof value==="string"&&!/[\u0000-\u001f\u007f\u202a-\u202e\u2066-\u2069]/u.test(value)&&!/[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/u.test(value)&&new TextEncoder().encode(value).length<=32*1024;
export function validGroupMemberAdmin(value:unknown,thread:ThreadKey,userId:string):value is GroupMemberAdminView{
 if(!exact(value,["thread","userId","context","title","userLabel","kind","state","rights","grantable","rank","canSet","canDemote"])||!exact(value.thread,["accountId","chatId","topicId"])||!invitePeerId(thread.accountId)||!invitePeerId(thread.chatId)||thread.topicId!==null||value.thread.accountId!==thread.accountId||value.thread.chatId!==thread.chatId||value.thread.topicId!==null||!inviteUserId(userId)||value.userId!==userId)return false;
 if(![value.title,value.userLabel,value.rank].every(item=>item===null||observation(item))||!(value.kind===null||value.kind==="supergroup")||!["member","admin","unavailable"].includes(value.state as string)||typeof value.canSet!=="boolean"||typeof value.canDemote!=="boolean"||!(value.rights===null||validAdminRights(value.rights))||!(value.grantable===null||validAdminRights(value.grantable)))return false;
 if(!(value.context===null||typeof value.context==="string"&&value.context.length>0&&new TextEncoder().encode(value.context).length<=4096&&!/[\u0000-\u001f\u007f]/u.test(value.context)))return false;
 try{if(new TextEncoder().encode(JSON.stringify(value)).length>128*1024)return false;}catch{return false;}
 if(value.state!=="admin"&&value.rights!==null||value.state==="unavailable"&&(value.canSet||value.canDemote)||value.canDemote&&(!value.canSet||value.state!=="admin"||value.rank!==null))return false;
 if(!value.canSet)return value.context===null&&value.grantable===null&&!value.canDemote;
 if(value.context===null||value.kind!=="supergroup"||!inviteHumanLabel(value.title)||!inviteHumanLabel(value.userLabel)||!validAdminRights(value.grantable))return false;
 if(value.state==="member")return value.rank===null&&value.rights===null&&!value.canDemote;
 const rights=value.rights,grantable=value.grantable;
 return value.state==="admin"&&validAdminRights(rights)&&adminRightKeys.every(key=>!rights[key]||grantable[key]);
}
