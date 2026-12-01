import type { AccountSummary,ChatSummary,CoreClient,GroupMemberBanView,MemberFilter,MemberPreview,PluginSummary,ThreadKey } from "../../core";
import { validGroupMemberBan } from "../../core/groupMemberBan";
import { inviteHumanLabel,invitePeerId,inviteUserId } from "../../core/groupMemberInvite";
import { chatSettingsWork } from "../chatSettingsWork";
import { outcomeUnknown } from "../thread/actions";
import { failureCode,failureText,threadId } from "../thread/shared";
import { memberName } from "../thread/members";
import { groupActionLedger,type GroupActionReceipt } from "./groupActionLedger";
export function groupMemberBanAccess(client:CoreClient,account:AccountSummary|null|undefined,plugin:PluginSummary|null|undefined,row:ChatSummary){
  const thread=row.thread,api=plugin?.negotiatedApi;
  const live=thread.topicId===null&&invitePeerId(thread.accountId)&&invitePeerId(thread.chatId)&&["group","supergroup"].includes(row.kind)&&thread.accountId===account?.accountId&&account.enabled&&account.phase==="running"&&account.state==="connected"&&!account.reconnecting&&plugin?.pluginId===account.pluginId&&plugin.phase==="running";
  const read=!!live&&!!api&&Number.isSafeInteger(api.major)&&Number.isSafeInteger(api.minor)&&api.major===1&&api.minor>=5&&["members","members.ban","members.ban.preview"].every(key=>plugin?.capabilities?.[key]===true)&&typeof client.readGroupMemberBan==="function";
  return {read,set:read&&typeof client.setGroupMemberBan==="function",accountLabel:inviteHumanLabel(account?.label)?account!.label!:"Selected account",scope:JSON.stringify([account,plugin?.pluginId,plugin?.phase,plugin?.negotiatedApi,plugin?.capabilities])};
}
export function selectableBanMember(member:MemberPreview,filter:MemberFilter){return (filter==="all"&&member.role==="member"||filter==="banned"&&member.role==="banned")&&inviteUserId(member.userId)&&member.isBot===false&&member.rank===null&&inviteHumanLabel(memberName(member,""))&&(member.username===null||/^[A-Za-z][A-Za-z0-9_]{0,31}$/.test(member.username));}
export type MemberBanAccess=ReturnType<typeof groupMemberBanAccess>;
export type MemberBanAction=Readonly<{thread:ThreadKey;context:string;userId:string;targetTitle:string;userLabel:string;accountLabel:string;banned:boolean;revision:number;scope:string;newIntent:boolean}>;
type BanReceipt=Extract<GroupActionReceipt,{field:"memberBan"}>;
let revisionSerial=0;
export function groupMemberBanSession(client:CoreClient,originalThread:ThreadKey,access:()=>MemberBanAccess){
  const thread=Object.freeze({...originalThread}),key=threadId(thread),ledger=groupActionLedger(client),work=chatSettingsWork(client),listeners=new Set<()=>void>();
  let view:GroupMemberBanView|null=null,selected:string|null=null,rows:MemberPreview[]=[],filter:MemberFilter="all",reading=false,notice="",mounted=false,epoch=0,lifecycle=0,expires=0,timer:ReturnType<typeof setTimeout>|undefined;
  let stopView=()=>{},stopWork=()=>{};
  const changed=()=>listeners.forEach(listener=>listener());
  const receipts=()=>ledger.receipts.filter((receipt):receipt is BanReceipt=>receipt.field==="memberBan"&&threadId(receipt.thread)===key);
  const busy=()=>work.busy(thread.accountId)||ledger.receipts.some(receipt=>receipt.thread.accountId===thread.accountId&&receipt.phase==="pending");
  const unknown=()=>receipts().some(receipt=>receipt.phase==="unknown");
  function invalidate(lostIdentity=false){if(lostIdentity)++lifecycle;epoch=++revisionSerial;view=null;expires=0;clearTimeout(timer);changed();}
  function expire(){if(expires&&Date.now()>=expires)invalidate();}
  const canCheck=()=>mounted&&access().read&&!busy()&&selected!==null&&rows.some(item=>item.userId===selected&&selectableBanMember(item,filter));
  const canReview=()=>{expire();return mounted&&access().read&&access().set&&!busy()&&!ledger.capacityBlocked()&&Date.now()<expires&&!!view?.canSet&&!!view.context&&view.userId===selected;};
  const canSubmit=(action:MemberBanAction)=>!!action&&!!view&&canReview()&&action.revision===epoch&&action.context===view.context&&action.userId===view.userId&&action.banned===(view.state==="member")&&action.targetTitle===view.title&&action.userLabel===view.userLabel&&action.accountLabel===access().accountLabel&&action.scope===access().scope&&threadId(action.thread)===key&&(!unknown()||action.newIntent===true);
  return {activate(){if(mounted)return;mounted=true;++lifecycle;selected=null;invalidate();stopView=work.watchView(accountId=>{if(accountId===thread.accountId)invalidate();});stopWork=work.subscribe(accountId=>{if(accountId===thread.accountId)changed();});ledger.listeners.add(changed);},
    subscribe(listener:()=>void){listeners.add(listener);return()=>{listeners.delete(listener);};},
    snapshot(){expire();return {view,selected,draft:ledger.drafts.get(key)?.memberBan??null,reading,busy:busy(),notice,receipts:receipts(),capacityBlocked:ledger.capacityBlocked()};},
    invalidate,unknown,canCheck,canReview,canSubmit,
    clearSelection(){selected=null;invalidate();},
    setRows(next:MemberPreview[],nextFilter:MemberFilter){rows=next;filter=nextFilter;selected=null;invalidate();},
    choose(userId:string){if(!mounted||!access().read||busy())return;const item=rows.find(item=>item.userId===userId&&selectableBanMember(item,filter));if(!item)return;selected=userId;invalidate();ledger.drafts.set(key,{...ledger.drafts.get(key),memberBan:Object.freeze({userId,label:memberName(item,""),username:item.username})});ledger.notify();changed();},
    review():MemberBanAction|null{return canReview()&&view?.context&&view.title!==null&&view.userLabel!==null?Object.freeze({thread,context:view.context,userId:view.userId,targetTitle:view.title,userLabel:view.userLabel,accountLabel:access().accountLabel,banned:view.state==="member",revision:epoch,scope:access().scope,newIntent:false}):null;},
    async check(){if(!canCheck()||!selected)return;const userId=selected,identity=lifecycle,scope=access().scope;reading=true;notice="";let original=epoch,deadline=0;changed();
      try{const response=await work.run(thread.accountId,()=>{original=epoch;deadline=Date.now()+60_000;return client.readGroupMemberBan({thread,userId});});
        if(!mounted||identity!==lifecycle||original!==epoch||!access().read||scope!==access().scope||Date.now()>=deadline)return;
        if(!validGroupMemberBan(response,thread,userId))throw {code:"internal"};view=structuredClone(response);Object.freeze(view.thread);Object.freeze(view);expires=deadline;timer=setTimeout(()=>invalidate(),Math.max(0,deadline-Date.now()));
      }catch(cause){if(mounted&&identity===lifecycle&&original===epoch)notice=failureText(cause);}finally{reading=false;changed();}
    },
    async perform(action:MemberBanAction){if(!canSubmit(action))return;const {context,userId,targetTitle,userLabel,accountLabel,banned}=action,identity=lifecycle,scope=access().scope;
      const receipt=ledger.admit({thread,field:"memberBan",operation:banned?"banPermanently":"unban",accountLabel,userLabel,targetLabel:targetTitle,permanentMeaning:true,phase:"pending",notice:""});if(!receipt)return;ledger.notify();let original=epoch;
      const current=()=>mounted&&identity===lifecycle&&original===epoch&&access().read&&access().set&&scope===access().scope;
      try{const result=await work.run(thread.accountId,()=>{original=epoch;return client.setGroupMemberBan({thread,context,userId,banned});});if(result!==null||!current())throw {code:"unavailable",outcomeUnknown:true,retrySafe:false};receipt.phase="acknowledged";receipt.notice=banned?"The permanent ban was confirmed. No expiry is scheduled.":"The unban was confirmed. This person was not added back.";
      }catch(cause){receipt.phase=!current()||outcomeUnknown(cause)||failureCode(cause)===undefined||failureCode(cause)==="unavailable"?"unknown":"refused";receipt.notice=receipt.phase==="unknown"?"The ban change may have completed. This earlier outcome remains unknown; another change requires a separate explicit review.":failureText(cause);}finally{ledger.notify();changed();}
    },
    dispose(){mounted=false;++lifecycle;selected=null;invalidate();stopView();stopWork();ledger.listeners.delete(changed);listeners.clear();},
  };
}
