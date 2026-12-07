import type { AccountSummary,ChatLeaveReview,ChatSummary,CoreChange,CoreClient,PluginSummary,ThreadKey } from "../core";
import { closed } from "../core/groupCreate";
import { leaveThread,leaveToken,validLeaveReceipt,validLeaveReview,watchLeaveAuthority } from "../core/chatLeave";
import { chatSettingsWork } from "./chatSettingsWork";
import { groupActionLedger,type GroupActionReceipt } from "./groups/groupActionLedger";
import { failureText,threadId } from "./thread/shared";
export function chatLeaveAccess(client:CoreClient,account:AccountSummary,plugin:PluginSummary,row:ChatSummary){
 const api=plugin.negotiatedApi,cap=plugin.capabilities?.["chat.leave"],max=plugin.pluginId==="max";
 const kinds=max?["basicGroup","broadcast"]:["basicGroup","supergroup","broadcast"];
 const read=leaveThread(row.thread)&&["group","channel",...kinds].includes(row.kind)&&row.isForum!==true&&account.accountId===row.thread.accountId&&account.enabled&&account.phase==="running"&&account.state==="connected"&&!account.reconnecting&&plugin.pluginId===account.pluginId&&plugin.phase==="running"&&api?.major===1&&Number.isSafeInteger(api.minor)&&api.minor>=(max?17:13)&&plugin.capabilities?.["chat.get"]===true&&closed(cap,["review_profile","delete","kinds"])&&cap.review_profile===(max?2:1)&&cap.delete===false&&Array.isArray(cap.kinds)&&cap.kinds.length===kinds.length&&cap.kinds.every((value,index)=>value===kinds[index])&&[client.reviewChatLeave,client.discardChatLeave,client.leaveChat,client.chatLeaveStatus].every(method=>typeof method==="function");
 return {read,scope:JSON.stringify([account,plugin.pluginId,plugin.phase,api,plugin.capabilities,row.kind,row.isForum])};
}
export type LeaveAccess=ReturnType<typeof chatLeaveAccess>;
export type LeaveAction=Readonly<{view:Readonly<ChatLeaveReview>;revision:number}>;
type LeaveReceipt=Extract<GroupActionReceipt,{field:"chatLeave"}>;
type Attempt={receipt:LeaveReceipt;attempt:string|null;checking:boolean;lost:boolean};
const live=new WeakMap<CoreClient,Map<number,Attempt>>();
export const hasChatLeaveAttempts=(client:CoreClient,thread:ThreadKey)=>groupActionLedger(client).receipts.some(r=>r.field==="chatLeave"&&threadId(r.thread)===threadId(thread));
export function chatLeaveSession(client:CoreClient,original:ThreadKey,access:()=>LeaveAccess,now=()=>performance.now()){
 const thread=Object.freeze({...original}),key=threadId(thread),ledger=groupActionLedger(client),work=chatSettingsWork(client),reservation={},listeners=new Set<()=>void>();
 let attempts=live.get(client);if(!attempts){attempts=new Map();live.set(client,attempts);}const retained=attempts;
 const methods={review:client.reviewChatLeave,discard:client.discardChatLeave,leave:client.leaveChat,status:client.chatLeaveStatus};
 const sameMethods=()=>methods.review===client.reviewChatLeave&&methods.discard===client.discardChatLeave&&methods.leave===client.leaveChat&&methods.status===client.chatLeaveStatus;
 let mounted=false,epoch=0,reading=false,writing=false,invoking=false,ownNotice=0,view:Readonly<ChatLeaveReview>|null=null,action:LeaveAction|null=null,scope="",deadline=0,notice="",timer:ReturnType<typeof setTimeout>|undefined,stop=()=>{},stopWork=()=>{},stopAuthority=()=>{};
 const changed=()=>{const ids=new Set(ledger.receipts.map(r=>r.id));for(const [id,item] of retained)if(!ids.has(id)&&item.receipt.phase==="acknowledged")retained.delete(id);listeners.forEach(listener=>listener());};
 const receipts=()=>ledger.receipts.filter((r):r is LeaveReceipt=>r.field==="chatLeave"&&threadId(r.thread)===key);
 const busy=()=>work.busy(thread.accountId)||ledger.receipts.some(r=>r.thread.accountId===thread.accountId&&r.phase==="pending");
 const discard=(context:unknown)=>{if(leaveToken(context))try{void methods.discard.call(client,{thread,context}).catch(()=>{});}catch{/* Exact local cleanup is best effort. */}};
 function invalidate(){++epoch;discard(view?.context);view=null;action=null;deadline=0;clearTimeout(timer);ledger.releaseProof(reservation);changed();}
 function consumed(){++epoch;view=null;action=null;deadline=0;clearTimeout(timer);ledger.releaseProof(reservation);changed();}
 const fresh=()=>mounted&&ownNotice===0&&sameMethods()&&access().read&&scope===access().scope&&now()<deadline&&view?.canLeave===true;
 const canRead=()=>mounted&&ownNotice===0&&sameMethods()&&access().read&&!reading&&!writing&&!busy()&&!ledger.capacityBlocked();
 const canSubmit=(candidate:LeaveAction)=>candidate===action&&fresh()&&!busy()&&!reading&&!writing;
 function losePending(){for(const item of retained.values())if(threadId(item.receipt.thread)===key&&item.receipt.phase==="pending"){item.lost=true;item.receipt.phase="unknown";}ledger.notify();}
 function adopt(item:Attempt,result:unknown){
  if(!validLeaveReceipt(result,thread,item.attempt??undefined))throw Error("Invalid leave receipt");
  item.attempt=result.attempt;
  if(item.lost||item.receipt.phase==="unknown")return;
  item.receipt.phase=result.status;
 }
 return {
  activate(){if(mounted)return;mounted=true;stop=work.watchView(id=>{if(id===thread.accountId&&!invoking)invalidate();});stopWork=work.subscribe(id=>{if(id===thread.accountId)changed();});stopAuthority=watchLeaveAuthority(client,id=>{if((id===null||id===thread.accountId)&&!invoking){invalidate();losePending();}});ledger.listeners.add(changed);},
  subscribe(listener:()=>void){listeners.add(listener);return()=>{listeners.delete(listener);};},
  snapshot:()=>({view,reading,busy:busy(),notice,receipts:receipts(),capacityBlocked:ledger.capacityBlocked(),stale:!fresh()}),
  invalidate,canRead,canSubmit,
  observe(change:CoreChange){
   const exact=change.kind==="chatInvalidated"&&change.accountId===thread.accountId&&change.chatId===thread.chatId;
   if(exact&&ownNotice>0){--ownNotice;changed();return;}
   if(change.kind==="reset"||change.kind==="inventory"||change.kind==="storageUnavailable"||change.kind==="account"&&change.accountId===thread.accountId||exact||(change.kind==="topics"||change.kind==="historyClear")&&change.accountId===thread.accountId&&change.chatId===thread.chatId){ownNotice=0;invalidate();losePending();}
  },
  review():LeaveAction|null{if(!fresh()||reading||busy()||!view)return null;return action??=Object.freeze({view,revision:++epoch});},
  cancelReview:invalidate,
  async read(){if(!canRead())return;invalidate();if(!ledger.reserveProof(reservation))return;const originalScope=access().scope,A0=now(),originalEpoch=epoch;reading=true;ownNotice=0;notice="";changed();
   try{invoking=true;let pending:Promise<ChatLeaveReview>;try{pending=work.run(thread.accountId,()=>{ownNotice=1;return methods.review.call(client,{thread});},reservation);}finally{invoking=false;}
    const response:unknown=await pending;
    const context=typeof response==="object"&&response!==null&&!Array.isArray(response)&&"context" in response?response.context:undefined;
    if(!mounted||originalEpoch!==epoch||!sameMethods()||!access().read||originalScope!==access().scope||now()>=A0+60_000){discard(context);return;}
    if(!validLeaveReview(response,thread)){discard(context);throw {code:"unavailable"};}
    const detached=structuredClone(response);Object.freeze(detached.thread);view=Object.freeze(detached);
    if(view.canLeave){scope=originalScope;deadline=A0+60_000;timer=setTimeout(invalidate,Math.max(0,deadline-now()));}
    else ledger.releaseProof(reservation);
   }catch(cause){ownNotice=0;if(mounted&&originalEpoch===epoch)notice=failureText(cause);}finally{reading=false;if(!view?.canLeave)ledger.releaseProof(reservation);changed();}
  },
  async perform(candidate:LeaveAction){if(!canSubmit(candidate)||!candidate.view.context||!candidate.view.peerLabel||!candidate.view.kind)return;
   const originalView=candidate.view,context=originalView.context!;ledger.releaseProof(reservation);
   const receipt=ledger.admit({thread,field:"chatLeave",operation:"leave",accountLabel:originalView.accountLabel,targetLabel:originalView.peerLabel!,kind:originalView.kind!,phase:"pending",notice:""});
   if(!receipt||receipt.field!=="chatLeave"){invalidate();return;}
   const item:Attempt={receipt,attempt:null,checking:false,lost:false};retained.set(receipt.id,item);
   consumed();writing=true;ownNotice=0;notice="";ledger.notify();
   try{invoking=true;let pending:Promise<unknown>;try{pending=work.run(thread.accountId,()=>{ownNotice=1;return methods.leave.call(client,{thread,context});},reservation);}finally{invoking=false;}adopt(item,await pending);}
   catch{ownNotice=0;discard(context);item.lost=true;receipt.phase="unknown";}finally{writing=false;ledger.notify();changed();}
  },
  async status(id:number){const item=retained.get(id);if(!item?.attempt||item.checking)return;item.checking=true;changed();
   try{adopt(item,await methods.status.call(client,{attempt:item.attempt}));}catch{/* Lookup failure cannot heal/replay the original outcome. */}finally{item.checking=false;ledger.notify();changed();}
  },
  canStatus(id:number){const item=retained.get(id);return !!item?.attempt&&!item.checking;},
  dispose(){mounted=false;ownNotice=0;stop();stopWork();stopAuthority();ledger.listeners.delete(changed);invalidate();listeners.clear();},
 };
}
