import type { AccountSummary,ChatSummary,CoreClient,GroupInviteChoices,GroupMemberInviteView,PluginSummary,ThreadKey } from "../../core";
import { validMemberInviteResult } from "../../core/adapters/client";
import { chatSettingsWork } from "../chatSettingsWork";
import { outcomeUnknown } from "../thread/actions";
import { failureCode,failureText,threadId } from "../thread/shared";
import { groupActionLedger,type GroupActionReceipt } from "./groupActionLedger";

import { inviteHumanLabel,invitePeerId,validGroupInviteChoices,validGroupMemberInvite } from "../../core/groupMemberInvite";
export { inviteHumanLabel,inviteUserId,validGroupInviteChoices,validGroupMemberInvite } from "../../core/groupMemberInvite";

export function groupMemberInviteAccess(client:CoreClient,account:AccountSummary|null|undefined,plugin:PluginSummary|null|undefined,row:ChatSummary){
  const thread=row.thread,api=plugin?.negotiatedApi;
  const live=thread.topicId===null&&invitePeerId(thread.accountId)&&invitePeerId(thread.chatId)&&["group","supergroup"].includes(row.kind)&&thread.accountId===account?.accountId&&account.enabled&&account.phase==="running"&&account.state==="connected"&&!account.reconnecting&&plugin?.pluginId===account.pluginId&&plugin.phase==="running";
  const supported=!!live&&!!api&&Number.isSafeInteger(api.major)&&Number.isSafeInteger(api.minor)&&api.major===1&&api.minor>=4&&["contacts.list","members","members.invite","members.invite.preview"].every(key=>plugin?.capabilities?.[key]===true);
  const read=supported&&typeof client.readGroupInviteChoices==="function"&&typeof client.readGroupMemberInvite==="function";
  return {read,invite:read&&typeof client.inviteGroupMember==="function",accountLabel:inviteHumanLabel(account?.label)?account!.label!:"Selected account",
    // Any actual capability/owner/API change revokes a captured review, even if the remaining gates pass.
    scope:JSON.stringify([account,plugin?.pluginId,plugin?.phase,plugin?.negotiatedApi,plugin?.capabilities])};
}
export type MemberInviteAccess=ReturnType<typeof groupMemberInviteAccess>;
export type MemberInviteAction=Readonly<{thread:ThreadKey;context:string;userId:string;targetTitle:string;userLabel:string;accountLabel:string;kind:"basicGroup"|"supergroup";revision:number;scope:string;newIntent:boolean}>;
type MemberInviteReceipt=Extract<GroupActionReceipt,{field:"memberInvite"}>;
let revisionSerial=0;
export function groupMemberInviteSession(client:CoreClient,originalThread:ThreadKey,access:()=>MemberInviteAccess){
  const thread=Object.freeze({...originalThread}),key=threadId(thread),ledger=groupActionLedger(client),work=chatSettingsWork(client),listeners=new Set<()=>void>();
  let choices:GroupInviteChoices|null=null,view:GroupMemberInviteView|null=null,selected:string|null=null,reading=false,notice="",mounted=false,epoch=0,lifecycle=0,expires=0,timer:ReturnType<typeof setTimeout>|undefined;
  let stopView=()=>{},stopWork=()=>{};
  const changed=()=>listeners.forEach(listener=>listener());
  const receipts=()=>ledger.receipts.filter((receipt):receipt is MemberInviteReceipt=>receipt.field==="memberInvite"&&threadId(receipt.thread)===key);
  const busy=()=>work.busy(thread.accountId)||ledger.receipts.some(receipt=>receipt.thread.accountId===thread.accountId&&receipt.phase==="pending");
  const unknown=()=>receipts().some(receipt=>receipt.phase==="unknown");
  function invalidate(lostIdentity=false){if(lostIdentity)++lifecycle;epoch=++revisionSerial;choices=null;view=null;selected=null;expires=0;clearTimeout(timer);changed();}
  function expire(){if(expires&&Date.now()>=expires)invalidate();}
  function arm(deadline:number){expires=deadline;clearTimeout(timer);timer=setTimeout(()=>invalidate(),Math.max(0,deadline-Date.now()));}
  const canCheck=()=>{expire();return mounted&&access().read&&!busy()&&Date.now()<expires&&!!choices?.choiceContext&&selected!==null&&choices.items.some(item=>item.userId===selected);};
  const canReview=()=>{expire();return mounted&&access().read&&access().invite&&!busy()&&!ledger.capacityBlocked()&&Date.now()<expires&&view?.eligibility==="eligible"&&view.canInvite&&!!view.context;};
  const canSubmit=(action:MemberInviteAction)=>!!action&&!!view&&canReview()&&action.revision===epoch&&action.context===view?.context&&action.userId===view.userId&&action.targetTitle===view.title&&action.userLabel===view.userLabel&&action.kind===view.kind&&action.accountLabel===access().accountLabel&&action.scope===access().scope&&threadId(action.thread)===key&&(!unknown()||action.newIntent===true);
  return {activate(){if(mounted)return;mounted=true;++lifecycle;invalidate();stopView=work.watchView(accountId=>{if(accountId===thread.accountId)invalidate();});stopWork=work.subscribe(accountId=>{if(accountId===thread.accountId)changed();});ledger.listeners.add(changed);},
    subscribe(listener:()=>void){listeners.add(listener);return()=>{listeners.delete(listener);};},
    snapshot(){expire();return {choices,view,selected,draft:ledger.drafts.get(key)?.memberInvite??null,reading,busy:busy(),notice,receipts:receipts(),capacityBlocked:ledger.capacityBlocked()};},
    invalidate,unknown,canCheck,canReview,canSubmit,
    choose(userId:string){expire();if(!mounted||!access().read||busy()||Date.now()>=expires||!choices?.choiceContext)return;const item=choices.items.find(item=>item.userId===userId);if(!item)return;epoch=++revisionSerial;selected=userId;view=null;ledger.drafts.set(key,{...ledger.drafts.get(key),memberInvite:Object.freeze({...item})});ledger.notify();changed();},
    review():MemberInviteAction|null{const allowed=access();return canReview()&&view?.context&&view.title!==null&&view.userLabel!==null&&view.kind!==null?Object.freeze({thread,context:view.context,userId:view.userId,targetTitle:view.title,userLabel:view.userLabel,accountLabel:allowed.accountLabel,kind:view.kind,revision:epoch,scope:allowed.scope,newIntent:false}):null;},
    async read(){
      if(!mounted||!access().read||busy())return;
      invalidate();reading=true;notice="";const identity=lifecycle,scope=access().scope;let original=epoch,deadline=0;changed();
      try{const response=await work.run(thread.accountId,()=>{original=epoch;deadline=Date.now()+60_000;return client.readGroupInviteChoices({thread});});
        if(!mounted||identity!==lifecycle||original!==epoch||!access().read||scope!==access().scope||Date.now()>=deadline)return;
        if(!validGroupInviteChoices(response,thread))throw {code:"internal"};
        choices=structuredClone(response);Object.freeze(choices.thread);choices.items.forEach(Object.freeze);Object.freeze(choices.items);Object.freeze(choices);arm(deadline);
      }catch(cause){if(mounted&&identity===lifecycle&&original===epoch)notice=failureText(cause);}finally{reading=false;changed();}
    },
    async check(){
      if(!canCheck()||!choices?.choiceContext||!selected)return;
      const choiceContext=choices.choiceContext,userId=selected,choiceDeadline=expires,identity=lifecycle,scope=access().scope;reading=true;notice="";let original=epoch,deadline=0;changed();
      try{const response=await work.run(thread.accountId,()=>{original=epoch;const start=Date.now();if(start>=choiceDeadline)throw {code:"conflict"};deadline=start+60_000;return client.readGroupMemberInvite({thread,choiceContext,userId});});
        if(!mounted||identity!==lifecycle||original!==epoch||!access().read||scope!==access().scope||Date.now()>=deadline)return;
        if(!validGroupMemberInvite(response,thread,userId))throw {code:"internal"};view=structuredClone(response);Object.freeze(view.thread);Object.freeze(view);arm(deadline);
      }catch(cause){if(mounted&&identity===lifecycle&&original===epoch)notice=failureText(cause);}finally{reading=false;changed();}
    },
    async perform(action:MemberInviteAction){
      if(!canSubmit(action)||!view?.context)return;
      const {context,userId,targetTitle,userLabel,accountLabel}=action,identity=lifecycle,scope=access().scope;
      const receipt=ledger.admit({thread,field:"memberInvite",operation:"addMember",accountLabel,userLabel,targetLabel:targetTitle,phase:"pending",notice:""});if(!receipt)return;
      ledger.notify();let original=epoch;
      const current=()=>mounted&&identity===lifecycle&&original===epoch&&access().read&&access().invite&&scope===access().scope;
      try{const result=await work.run(thread.accountId,()=>{original=epoch;return client.inviteGroupMember({thread,context,userId});});
        if(!validMemberInviteResult(result)||!current())throw {code:"unavailable",outcomeUnknown:true,retrySafe:false};
        receipt.phase=result.added?"acknowledged":"refused";receipt.notice=result.added?"This person was added and membership checked. Choose and check again before another action.":"Telegram could not add this person.";
      }catch(cause){receipt.phase=!current()||outcomeUnknown(cause)||failureCode(cause)===undefined||failureCode(cause)==="unavailable"?"unknown":"refused";
        receipt.notice=receipt.phase==="unknown"?"This person may have been added. This earlier outcome remains unknown; another addition requires a separate explicit review.":failureText(cause);
      }finally{ledger.notify();changed();}
    },
    dispose(){mounted=false;++lifecycle;invalidate();stopView();stopWork();ledger.listeners.delete(changed);listeners.clear();},
  };
}
