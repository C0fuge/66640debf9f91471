import { adminRightKeys,emptyAdminRights,validAdminRights } from "../../core/groupMemberAdmin";
import type { AdminRights,AccountSummary,ChatSummary,CoreClient,GroupMemberAdminView,MemberFilter,MemberPreview,PluginSummary,ThreadKey } from "../../core";
import { validGroupMemberAdmin } from "../../core/groupMemberAdmin";
import { inviteHumanLabel,invitePeerId,inviteUserId } from "../../core/groupMemberInvite";
import { chatSettingsWork } from "../chatSettingsWork";
import { outcomeUnknown } from "../thread/actions";
import { failureCode,failureText,threadId } from "../thread/shared";
import { memberName } from "../thread/members";
import { groupActionLedger,type GroupActionReceipt } from "./groupActionLedger";
export function groupMemberAdminAccess(client:CoreClient,account:AccountSummary|null|undefined,plugin:PluginSummary|null|undefined,row:ChatSummary){
  const thread=row.thread,api=plugin?.negotiatedApi;
  const live=thread.topicId===null&&invitePeerId(thread.accountId)&&invitePeerId(thread.chatId)&&["group","supergroup"].includes(row.kind)&&thread.accountId===account?.accountId&&account.enabled&&account.phase==="running"&&account.state==="connected"&&!account.reconnecting&&plugin?.pluginId===account.pluginId&&plugin.phase==="running";
  const read=!!live&&!!api&&Number.isSafeInteger(api.major)&&Number.isSafeInteger(api.minor)&&api.major===1&&api.minor>=6&&["members","members.admin","members.admin.preview"].every(key=>plugin?.capabilities?.[key]===true)&&typeof client.readGroupMemberAdmin==="function";
  return {read,set:read&&inviteHumanLabel(account?.label)&&typeof client.setGroupMemberAdmin==="function",accountLabel:inviteHumanLabel(account?.label)?account!.label!:"Selected account",scope:JSON.stringify([account,plugin?.pluginId,plugin?.phase,plugin?.negotiatedApi,plugin?.capabilities])};
}
export function selectableAdminMember(member:MemberPreview,filter:MemberFilter){return (filter==="all"||filter==="admins")&&(member.role==="member"||member.role==="admin")&&inviteUserId(member.userId)&&member.isBot===false&&inviteHumanLabel(memberName(member,""))&&(member.username===null||/^[A-Za-z][A-Za-z0-9_]{0,31}$/.test(member.username));}
export type MemberAdminAccess=ReturnType<typeof groupMemberAdminAccess>;
export type MemberAdminAction=Readonly<{thread:ThreadKey;context:string;userId:string;targetTitle:string;userLabel:string;accountLabel:string;operation:"promote"|"edit"|"demote";before:Readonly<AdminRights>|null;after:Readonly<AdminRights>|null;rank:string|null;revision:number;scope:string;newIntent:boolean}>;
type AdminReceipt=Extract<GroupActionReceipt,{field:"memberAdmin"}>;
let revisionSerial=0;
export function groupMemberAdminSession(client:CoreClient,originalThread:ThreadKey,access:()=>MemberAdminAccess){
  const thread=Object.freeze({...originalThread}),key=threadId(thread),ledger=groupActionLedger(client),work=chatSettingsWork(client),listeners=new Set<()=>void>();
  let draft:AdminRights=emptyAdminRights();
  let view:GroupMemberAdminView|null=null,selected:string|null=null,rows:MemberPreview[]=[],filter:MemberFilter="all",reading=false,notice="",mounted=false,epoch=0,lifecycle=0,expires=0,timer:ReturnType<typeof setTimeout>|undefined;
  let stopView=()=>{},stopWork=()=>{};
  const changed=()=>listeners.forEach(listener=>listener());
  const receipts=()=>ledger.receipts.filter((receipt):receipt is AdminReceipt=>receipt.field==="memberAdmin"&&threadId(receipt.thread)===key);
  const busy=()=>work.busy(thread.accountId)||ledger.receipts.some(receipt=>receipt.thread.accountId===thread.accountId&&receipt.phase==="pending");
  const unknown=()=>receipts().some(receipt=>receipt.phase==="unknown");
  function invalidate(lostIdentity=false){if(lostIdentity)++lifecycle;epoch=++revisionSerial;view=null;expires=0;clearTimeout(timer);changed();}
  function expire(){if(expires&&Date.now()>=expires)invalidate();}
  const canCheck=()=>mounted&&access().read&&!busy()&&selected!==null&&rows.some(item=>item.userId===selected&&selectableAdminMember(item,filter));
  const canReview=()=>{expire();return mounted&&access().read&&access().set&&!busy()&&!ledger.capacityBlocked()&&Date.now()<expires&&!!view?.canSet&&!!view.context&&view.userId===selected;};
  const same=(left:Readonly<AdminRights>|null,right:Readonly<AdminRights>|null)=>left===null?right===null:right!==null&&validAdminRights(left)&&validAdminRights(right)&&adminRightKeys.every(key=>left[key]===right[key]);
  const operationAllowed=(operation:MemberAdminAction["operation"])=>!!view&&["promote","edit","demote"].includes(operation)&&(operation==="demote"?view.canDemote:validAdminRights(draft)&&!!view.grantable&&adminRightKeys.every(key=>!draft[key]||view!.grantable![key])&&(operation==="promote"?view.state==="member":view.state==="admin"&&!same(view.rights,draft)));
  const canSubmit=(action:MemberAdminAction)=>!!action&&!!view&&canReview()&&operationAllowed(action.operation)&&action.revision===epoch&&action.context===view.context&&action.userId===view.userId&&same(action.before,view.rights)&&same(action.after,action.operation==="demote"?null:draft)&&action.rank===view.rank&&action.targetTitle===view.title&&action.userLabel===view.userLabel&&action.accountLabel===access().accountLabel&&action.scope===access().scope&&threadId(action.thread)===key&&(!unknown()||action.newIntent===true);
  return {activate(){if(mounted)return;mounted=true;++lifecycle;selected=null;invalidate();stopView=work.watchView(accountId=>{if(accountId===thread.accountId)invalidate();});stopWork=work.subscribe(accountId=>{if(accountId===thread.accountId)changed();});ledger.listeners.add(changed);},
    subscribe(listener:()=>void){listeners.add(listener);return()=>{listeners.delete(listener);};},
    snapshot(){expire();return {view,selected,draft:ledger.drafts.get(key)?.memberAdmin??null,rights:draft,reading,busy:busy(),notice,receipts:receipts(),capacityBlocked:ledger.capacityBlocked()};},
    invalidate,unknown,canCheck,canReview,canSubmit,
    clearSelection(){selected=null;invalidate();},
    setRows(next:MemberPreview[],nextFilter:MemberFilter){rows=next;filter=nextFilter;selected=null;invalidate();},
    choose(userId:string){if(!mounted||!access().read||busy())return;const item=rows.find(item=>item.userId===userId&&selectableAdminMember(item,filter));if(!item)return;selected=userId;invalidate();ledger.drafts.set(key,{...ledger.drafts.get(key),memberAdmin:Object.freeze({userId,label:memberName(item,""),rights:ledger.drafts.get(key)?.memberAdmin?.userId===userId?ledger.drafts.get(key)!.memberAdmin!.rights:null})});ledger.notify();changed();},
    setRight(name:keyof AdminRights,value:boolean){if(!canReview()||!view?.grantable?.[name]||typeof value!=="boolean")return;draft=Object.freeze({...draft,[name]:value});epoch=++revisionSerial;const saved=ledger.drafts.get(key)?.memberAdmin;if(saved)ledger.drafts.set(key,{...ledger.drafts.get(key),memberAdmin:Object.freeze({...saved,rights:Object.freeze({...draft})})});ledger.notify();changed();},
    useCurrentPrivileges(){if(!canReview()||!view)return;const saved=ledger.drafts.get(key)?.memberAdmin;if(!saved||saved.userId!==selected)return;draft=Object.freeze({...(view.rights??emptyAdminRights())});epoch=++revisionSerial;ledger.drafts.set(key,{...ledger.drafts.get(key),memberAdmin:Object.freeze({...saved,rights:Object.freeze({...draft})})});ledger.notify();changed();},
    review(operation:MemberAdminAction["operation"]=view?.state==="member"?"promote":"edit"):MemberAdminAction|null{return canReview()&&operationAllowed(operation)&&view?.context&&view.title!==null&&view.userLabel!==null?Object.freeze({thread,context:view.context,userId:view.userId,targetTitle:view.title,userLabel:view.userLabel,accountLabel:access().accountLabel,operation,before:view.rights===null?null:Object.freeze({...view.rights}),after:operation==="demote"?null:Object.freeze({...draft}),rank:view.rank,revision:epoch,scope:access().scope,newIntent:false}):null;},
    async check(){if(!canCheck()||!selected)return;const userId=selected,identity=lifecycle,scope=access().scope;reading=true;notice="";let original=epoch,deadline=0;changed();
      try{const response=await work.run(thread.accountId,()=>{original=epoch;deadline=Date.now()+60_000;return client.readGroupMemberAdmin({thread,userId});});
        if(!mounted||identity!==lifecycle||original!==epoch||!access().read||scope!==access().scope||Date.now()>=deadline)return;
        if(!validGroupMemberAdmin(response,thread,userId))throw {code:"internal"};view=structuredClone(response);Object.freeze(view.thread);if(view.rights)Object.freeze(view.rights);if(view.grantable)Object.freeze(view.grantable);Object.freeze(view);const saved=ledger.drafts.get(key)?.memberAdmin;draft=Object.freeze({...((saved?.userId===userId?saved.rights:null)??view.rights??emptyAdminRights())});expires=deadline;timer=setTimeout(()=>invalidate(),Math.max(0,deadline-Date.now()));
      }catch(cause){if(mounted&&identity===lifecycle&&original===epoch)notice=failureText(cause);}finally{reading=false;changed();}
    },
    async perform(action:MemberAdminAction){if(!canSubmit(action))return;const {context,userId,targetTitle,userLabel,accountLabel,operation,before,after,rank}=action,identity=lifecycle,scope=access().scope;
      const receipt=ledger.admit({thread,field:"memberAdmin",operation,accountLabel,userLabel,targetLabel:targetTitle,before,after,beforeBaseAccess:view!.state==="admin",afterBaseAccess:operation!=="demote",rank,phase:"pending",notice:""});if(!receipt)return;ledger.notify();let original=epoch;
      const current=()=>mounted&&identity===lifecycle&&original===epoch&&access().read&&access().set&&scope===access().scope;
      try{const result=await work.run(thread.accountId,()=>{original=epoch;return client.setGroupMemberAdmin({thread,context,userId,admin:operation!=="demote",rights:after===null?null:{...after}});});if(result!==null||!current())throw {code:"unavailable",outcomeUnknown:true,retrySafe:false};receipt.phase="acknowledged";receipt.notice="The administrator change was confirmed.";
      }catch(cause){receipt.phase=!current()||outcomeUnknown(cause)||failureCode(cause)===undefined||failureCode(cause)==="unavailable"?"unknown":"refused";receipt.notice=receipt.phase==="unknown"?"The administrator change may have completed. This earlier outcome remains unknown; another change requires a separate explicit review.":failureText(cause);}finally{ledger.notify();changed();}
    },
    dispose(){mounted=false;++lifecycle;selected=null;invalidate();stopView();stopWork();ledger.listeners.delete(changed);listeners.clear();},
  };
}
