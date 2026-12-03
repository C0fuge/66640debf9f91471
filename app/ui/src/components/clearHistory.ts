import type { AccountSummary,ChatSummary,ClearHistoryReview,CoreClient,PluginSummary,ThreadKey } from "../core";
import { closed } from "../core/groupCreate";
import { validClearReceipt,validClearReview,watchClearAuthority } from "../core/clearHistory";
import { validPhotoThread } from "../core/groupPhoto";
import { chatSettingsWork } from "./chatSettingsWork";
import { groupActionLedger,type GroupActionReceipt } from "./groups/groupActionLedger";
import { failureText,threadId } from "./thread/shared";
export function clearHistoryAccess(client:CoreClient,account:AccountSummary,plugin:PluginSummary,row:ChatSummary){
 const api=plugin.negotiatedApi,cap=plugin.capabilities?.["chat.clear"],thread=row.thread;
 const read=validPhotoThread(thread)&&["private","direct","dm","group","basicGroup"].includes(row.kind)&&row.isForum!==true&&account.accountId===thread.accountId&&account.enabled&&account.phase==="running"&&account.state==="connected"&&!account.reconnecting&&plugin.pluginId===account.pluginId&&plugin.phase==="running"&&api?.major===1&&Number.isSafeInteger(api.minor)&&api.minor>=11&&plugin.capabilities?.["chat.get"]===true&&closed(cap,["revoke","review_profile"])&&cap.revoke===false&&cap.review_profile===1&&typeof client.reviewClearHistory==="function"&&typeof client.clearHistory==="function"&&typeof client.clearHistoryStatus==="function"&&typeof client.refreshChatFlags==="function";
 return {read,scope:JSON.stringify([account,plugin.pluginId,plugin.phase,api,plugin.capabilities,row.kind,row.isForum])};
}
export type ClearAccess=ReturnType<typeof clearHistoryAccess>;
export type ClearAction=Readonly<{view:Readonly<ClearHistoryReview>;revision:number}>;
type ClearReceipt=Extract<GroupActionReceipt,{field:"clearHistory"}>;
type LiveAttempt={receipt:ClearReceipt;attempt:string|null;checking:boolean;lost:boolean};
const live=new WeakMap<CoreClient,Map<number,LiveAttempt>>();
const cancelReads=new WeakMap<CoreClient,Map<string,number>>();
export function clearHistorySession(client:CoreClient,original:ThreadKey,access:()=>ClearAccess,now=()=>performance.now()){
 const thread=Object.freeze({...original}),key=threadId(thread),ledger=groupActionLedger(client),work=chatSettingsWork(client),reservation={},listeners=new Set<()=>void>();
 let attempts=live.get(client);if(!attempts){attempts=new Map();live.set(client,attempts);}const retained=attempts;
 let cancellations=cancelReads.get(client);if(!cancellations){cancellations=new Map();cancelReads.set(client,cancellations);}const revoking=cancellations;
 const methods={review:client.reviewClearHistory,clear:client.clearHistory,status:client.clearHistoryStatus,refresh:client.refreshChatFlags},sameMethods=()=>methods.review===client.reviewClearHistory&&methods.clear===client.clearHistory&&methods.status===client.clearHistoryStatus&&methods.refresh===client.refreshChatFlags;
 let mounted=false,epoch=0,reading=false,view:Readonly<ClearHistoryReview>|null=null,action:ClearAction|null=null,deadline=0,scope="",notice="",timer:ReturnType<typeof setTimeout>|undefined,stop=()=>{},stopWork=()=>{},stopAuthority=()=>{};
 const changed=()=>{const ids=new Set(ledger.receipts.map(r=>r.id));for(const [id,item] of retained)if(!ids.has(id)&&item.receipt.phase==="acknowledged")retained.delete(id);listeners.forEach(listener=>listener());};
 const receipts=()=>ledger.receipts.filter((r):r is ClearReceipt=>r.field==="clearHistory"&&threadId(r.thread)===key);
 const busy=()=>revoking.has(thread.accountId)||work.busy(thread.accountId)||ledger.receipts.some(r=>r.thread.accountId===thread.accountId&&r.phase==="pending");
 const fresh=()=>mounted&&sameMethods()&&access().read&&scope===access().scope&&now()<deadline&&view?.canClear===true;
 function invalidate(){++epoch;action=null;view=null;deadline=0;clearTimeout(timer);ledger.releaseProof(reservation);changed();}
 function cancelReview(){
  const unused=view?.canClear===true&&view.context!==null;
  // Consume locally BEFORE this existing getter's synchronous admission revokes
  // the original App/Host/Native clear authority. Never adopt its flags result.
  invalidate();
  if(unused){
   revoking.set(thread.accountId,(revoking.get(thread.accountId)??0)+1);work.invalidateViews(thread.accountId);ledger.notify();
   // This revocation must reach App ingress even when UI job admission is full.
   // App still enforces its original actual4/account lane before doing read work.
   const settled=()=>{const count=(revoking.get(thread.accountId)??1)-1;if(count)revoking.set(thread.accountId,count);else revoking.delete(thread.accountId);ledger.notify();};
   try{void methods.refresh.call(client,{thread}).then(settled,settled);}catch{settled();}
  }
 }
 const canRead=()=>mounted&&sameMethods()&&access().read&&!reading&&!busy()&&!ledger.capacityBlocked();
 const canSubmit=(candidate:ClearAction)=>candidate===action&&fresh()&&!busy()&&!reading;
 function adopt(item:LiveAttempt,result:unknown){
  if(!validClearReceipt(result,thread,item.attempt??undefined))throw Error("Invalid clear receipt");
  item.attempt=result.attempt;
  // An unknown attempt never becomes success through another read or a late reply.
  if(item.lost||item.receipt.phase==="unknown")return;
  item.receipt.phase=result.status;
 }
 return {
  activate(){if(mounted)return;mounted=true;stop=work.watchView(id=>{if(id===thread.accountId)invalidate();});stopWork=work.subscribe(id=>{if(id===thread.accountId)changed();});stopAuthority=watchClearAuthority(client,id=>{if(id===null||id===thread.accountId)invalidate();});ledger.listeners.add(changed);},
  subscribe(listener:()=>void){listeners.add(listener);return()=>{listeners.delete(listener);};},
  snapshot:()=>({view,reading,busy:busy(),notice,receipts:receipts(),capacityBlocked:ledger.capacityBlocked(),stale:!fresh()}),
  invalidate,canRead,canSubmit,
  canReview:()=>fresh()&&!reading&&!busy(),
  review():ClearAction|null{if(!fresh()||reading||busy()||!view)return null;return action??=(Object.freeze({view,revision:++epoch}));},
  cancelReview,
  async read(){if(!canRead())return;invalidate();const originalScope=access().scope,A0=now();let originalEpoch=epoch;reading=true;notice="";changed();
   try{const response=await work.run(thread.accountId,()=>{const pending=methods.review.call(client,{thread});originalEpoch=epoch;return pending;});
    if(!mounted||originalEpoch!==epoch||!sameMethods()||!access().read||originalScope!==access().scope||now()>=A0+60_000)return;
    if(!validClearReview(response,thread))throw {code:"unavailable"};
    const detached=structuredClone(response);Object.freeze(detached.thread);view=Object.freeze(detached);
    if(view.canClear){if(!ledger.reserveProof(reservation)){invalidate();return;}scope=originalScope;deadline=A0+60_000;timer=setTimeout(invalidate,Math.max(0,deadline-now()));}
   }catch(cause){if(mounted&&originalEpoch===epoch)notice=failureText(cause);}finally{reading=false;changed();}
  },
  async perform(candidate:ClearAction){if(!canSubmit(candidate)||!candidate.view.context||!candidate.view.peerLabel||!candidate.view.kind||!candidate.view.boundaryId)return;
   const originalView=candidate.view;
   ledger.releaseProof(reservation);
   const receipt=ledger.admit({thread,field:"clearHistory",operation:"clearSelfHistory",accountLabel:originalView.accountLabel,targetLabel:originalView.peerLabel!,kind:originalView.kind!,boundaryId:originalView.boundaryId!,phase:"pending",notice:""});
   if(!receipt||receipt.field!=="clearHistory"){invalidate();return;}
   const item:LiveAttempt={receipt,attempt:null,checking:false,lost:false};retained.set(receipt.id,item);
   // Consume before sibling invalidation; context is never put into retained receipts.
   const context=originalView.context!;invalidate();ledger.notify();
   try{const result=await work.run(thread.accountId,()=>methods.clear.call(client,{thread,context}));adopt(item,result);}
   catch{item.lost=true;receipt.phase="unknown";}
   finally{ledger.notify();changed();}
  },
  async status(id:number){const item=retained.get(id);if(!item?.attempt||item.checking)return;item.checking=true;changed();
   try{adopt(item,await methods.status.call(client,{attempt:item.attempt}));}catch{/* Read-only failure preserves the original receipt and actual-work uncertainty. */}
   finally{item.checking=false;ledger.notify();changed();}
  },
  canStatus(id:number){const item=retained.get(id);return !!item?.attempt&&!item.checking;},
  dispose(){mounted=false;stop();stopWork();stopAuthority();ledger.listeners.delete(changed);listeners.clear();cancelReview();},
 };
}
