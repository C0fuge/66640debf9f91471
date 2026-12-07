import type { AccountSummary,ChatSummary,CoreClient,GroupInviteLinkView,PluginSummary,ThreadKey } from "../../core";
import { isObject,validInviteLink,validInviteResult } from "../../core/adapters/client";
import { chatSettingsWork } from "../chatSettingsWork";
import { outcomeUnknown } from "../thread/actions";
import { failureCode,failureText,threadId } from "../thread/shared";
import { groupActionLedger,type GroupActionReceipt } from "./groupActionLedger";

const text=(value:unknown,max:number):value is string=>typeof value==="string"&&!value.includes("\0")&&!/[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/u.test(value)&&new TextEncoder().encode(value).length<=max;
const peerId=(value:unknown):value is string=>text(value,256)&&value.length>0&&!value.startsWith("local:");
export function validGroupInviteLink(value:unknown,thread:ThreadKey,pluginId?:string):value is GroupInviteLinkView{
  if(!isObject(value)||Object.keys(value).length!==7||!["thread","context","title","kind","link","canReuse","canRotate"].every(key=>Object.hasOwn(value,key))||!isObject(value.thread)||Object.keys(value.thread).length!==3||!["accountId","chatId","topicId"].every(key=>Object.hasOwn(value.thread as object,key))||!peerId(thread.accountId)||!peerId(thread.chatId)||thread.topicId!==null
    ||value.thread.accountId!==thread.accountId||value.thread.chatId!==thread.chatId||value.thread.topicId!==null
    ||!(value.context===null||text(value.context,4096)&&value.context.length>0)||!(value.title===null||text(value.title,32*1024))
    ||!(value.kind===null||["basicGroup","supergroup","broadcast"].includes(value.kind as string))||!(value.link===null||validInviteLink(value.link,pluginId))
    ||typeof value.canReuse!=="boolean"||typeof value.canRotate!=="boolean")return false;
  try{if(new TextEncoder().encode(JSON.stringify(value)).length>128*1024)return false;}catch{return false;}
  if(value.link!==null&&(value.title===null||value.kind===null))return false;
  if(value.canReuse||value.canRotate)return value.context!==null&&value.title!==null&&value.kind!==null&&value.link!==null;
  return value.context===null;
}
export function groupInviteLinkAccess(client:CoreClient,account:AccountSummary|null|undefined,plugin:PluginSummary|null|undefined,row:ChatSummary){
  const thread=row.thread,has=(key:string)=>plugin?.capabilities?.[key]===true||isObject(plugin?.capabilities?.[key]);
  const live=thread.topicId===null&&peerId(thread.accountId)&&peerId(thread.chatId)&&["group","supergroup","channel"].includes(row.kind)&&thread.accountId===account?.accountId
    &&account.enabled&&account.phase==="running"&&account.state==="connected"&&!account.reconnecting&&plugin?.pluginId===account.pluginId&&plugin.phase==="running";
  const read=!!live&&has("chat.get")&&has("group.invite_link")&&typeof client.readGroupInviteLink==="function";
  return {read,use:read&&typeof client.useGroupInviteLink==="function"};
}
export type InviteAccess=ReturnType<typeof groupInviteLinkAccess>;
// Review captures an observation revision, never another copy of the secret URL.
export type InviteAction={revoke:boolean;targetTitle:string;revision:number;newIntent:boolean};
type InviteReceipt=Extract<GroupActionReceipt,{field:"inviteLink"}>;
export function groupInviteLinkSession(client:CoreClient,thread:ThreadKey,access:()=>InviteAccess,pluginId?:string){
  thread={...thread};
  const ledger=groupActionLedger(client),work=chatSettingsWork(client),key=threadId(thread),listeners=new Set<()=>void>();
  let view:GroupInviteLinkView|null=null,result:string|null=null,reading=false,notice="",mounted=false,epoch=0,lifecycle=0,expires=0,timer:ReturnType<typeof setTimeout>|undefined;
  let stopView=()=>{},stopWork=()=>{};
  const changed=()=>listeners.forEach(listener=>listener());
  const currentReceipts=()=>ledger.receipts.filter((receipt):receipt is InviteReceipt=>receipt.field==="inviteLink"&&threadId(receipt.thread)===key);
  const busy=()=>work.busy(thread.accountId)||ledger.receipts.some(receipt=>receipt.thread.accountId===thread.accountId&&receipt.phase==="pending");
  const unknown=()=>currentReceipts().some(receipt=>receipt.phase==="unknown");
  function invalidate(lostIdentity=false){if(lostIdentity)++lifecycle;++epoch;view=null;result=null;expires=0;clearTimeout(timer);changed();}
  function expire(){if(expires&&Date.now()>=expires){++epoch;view=null;result=null;expires=0;clearTimeout(timer);}}
  function arm(){clearTimeout(timer);timer=setTimeout(()=>invalidate(),Math.max(0,expires-Date.now()));}
  function canReview(revoke:boolean){expire();return typeof revoke==="boolean"&&mounted&&access().read&&access().use&&Date.now()<expires&&!!view?.context&&view.title!==null&&view.link!==null
    &&(revoke?view.canRotate:view.canReuse)&&!busy()&&!ledger.capacityBlocked();}
  const canSubmit=(action:InviteAction)=>canReview(action.revoke)&&action.revision===epoch&&action.targetTitle===view?.title&&(!unknown()||action.newIntent===true);
  return {activate(){if(mounted)return;mounted=true;++lifecycle;invalidate();
      stopView=work.watchView(accountId=>{if(accountId===thread.accountId)invalidate();});stopWork=work.subscribe(accountId=>{if(accountId===thread.accountId)changed();});ledger.listeners.add(changed);},
    subscribe(listener:()=>void){listeners.add(listener);return()=>{listeners.delete(listener);};},
    snapshot(){expire();return {view,result,revision:epoch,busy:busy(),reading,notice,receipts:currentReceipts(),capacityBlocked:ledger.capacityBlocked()};},
    invalidate,unknown,canReview,canSubmit,
    async read(){
      if(!mounted||!access().read||busy())return;
      invalidate();reading=true;notice="";const deadline=Date.now()+60_000,identity=lifecycle;let original=epoch;changed();
      try{const response=await work.run(thread.accountId,()=>{original=epoch;return client.readGroupInviteLink({thread});});
        if(!mounted||identity!==lifecycle||original!==epoch||!access().read||Date.now()>=deadline)return;
        if(!validGroupInviteLink(response,thread,pluginId))throw {code:"internal"};
        view=structuredClone(response);expires=deadline;arm();
      }catch(cause){if(mounted&&identity===lifecycle&&original===epoch)notice=failureText(cause);}finally{reading=false;changed();}
    },
    async perform(action:InviteAction){
      if(!canSubmit(action)||!view?.context)return;
      const context=view.context,deadline=expires,identity=lifecycle,operation=action.revoke?"rotate":"reuse",revoke=action.revoke;
      const receipt=ledger.admit({thread:{...thread},field:"inviteLink",operation,targetLabel:action.targetTitle,phase:"pending",notice:""});if(!receipt)return;
      ledger.notify();let original=epoch;
      const current=()=>mounted&&identity===lifecycle&&original===epoch&&access().read&&access().use;
      try{const response=await work.run(thread.accountId,()=>{original=epoch;return client.useGroupInviteLink({thread,context,revoke});});
        if(!validInviteResult(response,pluginId)||!current())throw {code:"unavailable",outcomeUnknown:true,retrySafe:false};
        receipt.phase="acknowledged";receipt.notice="Invite action acknowledged and checked. Read again before another action.";
        // Only this action's own admission may preserve its dedicated result.
        // Never refresh the original deadline, even after a delayed response.
        if(Date.now()<deadline){result=response.link;expires=deadline;arm();}
      }catch(cause){receipt.phase=!current()||outcomeUnknown(cause)||failureCode(cause)===undefined||failureCode(cause)==="unavailable"?"unknown":"refused";
        receipt.notice=receipt.phase==="unknown"?"The invite action may have completed. Read to inspect the current link. This earlier outcome remains unknown; another action requires a separate explicit review.":failureText(cause);
      }finally{ledger.notify();changed();}
    },
    dispose(){mounted=false;++lifecycle;invalidate();stopView();stopWork();ledger.listeners.delete(changed);listeners.clear();},
  };
}
