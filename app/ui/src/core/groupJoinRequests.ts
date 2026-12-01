import type { GroupJoinRequestView,GroupJoinRequestsPage,JoinRequestRow,ThreadKey } from "./index";
import { inviteHumanLabel,invitePeerId,inviteUserId } from "./groupMemberInvite";
const exact=(value:unknown,keys:readonly string[]):value is Record<string,unknown>=>value!==null&&typeof value==="object"&&!Array.isArray(value)&&Object.keys(value).length===keys.length&&keys.every(key=>Object.hasOwn(value,key));
const unicode=(value:string)=>!/[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/u.test(value);
const text=(value:unknown):value is string=>typeof value==="string"&&unicode(value)&&new TextEncoder().encode(value).length<=32*1024;
const label=(value:unknown)=>value===null||text(value)&&!/[\u0000-\u001f\u007f\u202a-\u202e\u2066-\u2069]/u.test(value);
// Bio is literal user content, including whitespace and URL-looking instructions.
// This validator gives it no interpretation or action authority.
const bio=(value:unknown)=>value===null||text(value);
const context=(value:unknown)=>value===null||typeof value==="string"&&value.length>0&&new TextEncoder().encode(value).length<=4096&&!/[\u0000-\u001f\u007f]/u.test(value)&&unicode(value);
const bounded=(value:unknown)=>{try{return new TextEncoder().encode(JSON.stringify(value)).length<=128*1024;}catch{return false;}};
const sameThread=(value:unknown,thread:ThreadKey)=>exact(value,["accountId","chatId","topicId"])&&invitePeerId(thread.accountId)&&invitePeerId(thread.chatId)&&thread.topicId===null&&value.accountId===thread.accountId&&value.chatId===thread.chatId&&value.topicId===null;
export function requestDate(value:unknown):value is string {
 if(typeof value!=="string")return false;
 const match=/^(\d{4})-(\d{2})-(\d{2})[Tt](\d{2}):(\d{2}):(\d{2})(?:\.\d{1,9})?(?:[Zz]|([+-])(\d{2}):(\d{2}))$/.exec(value);if(!match)return false;
 const [,y,m,d,h,minute,second,,offsetH="0",offsetM="0"]=match,year=Number(y),month=Number(m),day=Number(d);
 const days=[31,year%4===0&&(year%100!==0||year%400===0)?29:28,31,30,31,30,31,31,30,31,30,31];
 return month>=1&&month<=12&&day>=1&&day<=days[month-1]&&Number(h)<=23&&Number(minute)<=59&&Number(second)<=59&&Number(offsetH)<=23&&Number(offsetM)<=59&&Number.isFinite(Date.parse(value));
}
export function selectableJoinRequest(value:JoinRequestRow){return inviteUserId(value.userId)&&inviteHumanLabel(value.userLabel)&&requestDate(value.requestedAt);}
export function validGroupJoinRequestsPage(value:unknown,thread:ThreadKey):value is GroupJoinRequestsPage {
 if(!exact(value,["thread","requests","nextCursor","selectionContext"])||!sameThread(value.thread,thread)||!Array.isArray(value.requests)||value.requests.length>32||!context(value.nextCursor)||!context(value.selectionContext)||!bounded(value))return false;
 const ids=new Set<string>();
 for(const row of value.requests){if(!exact(row,["userId","userLabel","requestedAt","about"])||!inviteUserId(row.userId)||ids.has(row.userId)||!label(row.userLabel)||!(row.requestedAt===null||requestDate(row.requestedAt))||!bio(row.about))return false;ids.add(row.userId);}
 // Only an actual empty page is exhaustion. Capacity may remove choice authority.
 return value.requests.length===0?value.nextCursor===null&&value.selectionContext===null:value.nextCursor!==null&&(value.selectionContext===null||value.requests.some(selectableJoinRequest));
}
export function validGroupJoinRequest(value:unknown,thread:ThreadKey,userId:string):value is GroupJoinRequestView {
 if(!exact(value,["thread","userId","context","title","userLabel","kind","state","requestedAt","about","canApprove","canDecline"])||!sameThread(value.thread,thread)||!inviteUserId(userId)||value.userId!==userId||!context(value.context)||!label(value.title)||!label(value.userLabel)||!bio(value.about)||!(value.requestedAt===null||requestDate(value.requestedAt))||!(value.kind===null||value.kind==="supergroup")||!["pending","already_member","unavailable"].includes(value.state as string)||typeof value.canApprove!=="boolean"||typeof value.canDecline!=="boolean"||value.canApprove!==value.canDecline||!bounded(value))return false;
 if(!value.canApprove)return value.context===null;
 return value.context!==null&&value.kind==="supergroup"&&value.state==="pending"&&inviteHumanLabel(value.title)&&inviteHumanLabel(value.userLabel)&&requestDate(value.requestedAt);
}
