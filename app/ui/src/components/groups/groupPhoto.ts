import type { AccountSummary,ChatSummary,CoreClient,GroupPhotoView,PluginSummary,ThreadKey } from "../../core";
import { photoLabel,validGroupPhoto,validPhotoThread } from "../../core/groupPhoto";
import { chatSettingsWork } from "../chatSettingsWork";
import { outcomeUnknown } from "../thread/actions";
import { failureCode,failureText,threadId } from "../thread/shared";
import { groupActionLedger,type GroupActionReceipt } from "./groupActionLedger";

export function groupPhotoAccess(client:CoreClient,account:AccountSummary|null|undefined,plugin:PluginSummary|null|undefined,row:ChatSummary){
  const api=plugin?.negotiatedApi,thread=row.thread;
  const live=validPhotoThread(thread)&&["group","supergroup"].includes(row.kind)&&thread.accountId===account?.accountId&&account.enabled&&account.phase==="running"&&account.state==="connected"&&!account.reconnecting&&plugin?.pluginId===account.pluginId&&plugin.phase==="running";
  const read=!!live&&!!api&&Number.isSafeInteger(api.major)&&Number.isSafeInteger(api.minor)&&api.major===1&&api.minor>=7&&plugin?.capabilities?.["chat.get"]===true&&plugin?.capabilities?.["group.photo"]===true&&typeof client.readGroupPhoto==="function"&&typeof client.removeGroupPhoto==="function";
  return {read,set:read&&photoLabel(account?.label),accountLabel:photoLabel(account?.label)?account!.label!:"Selected account",scope:JSON.stringify([account,plugin?.pluginId,plugin?.phase,api,plugin?.capabilities,row.kind,row.title])};
}
export type PhotoAccess=ReturnType<typeof groupPhotoAccess>;
export type PhotoAction=Readonly<{thread:ThreadKey;context:string;targetTitle:string;accountLabel:string;operation:"remove";revision:number;scope:string;newIntent:boolean}>;
type PhotoReceipt=Extract<GroupActionReceipt,{field:"photo"}>;
let revisionSerial=0;
export function groupPhotoSession(client:CoreClient,originalThread:ThreadKey,access:()=>PhotoAccess){
  const thread=Object.freeze({...originalThread}),key=threadId(thread),ledger=groupActionLedger(client),work=chatSettingsWork(client),listeners=new Set<()=>void>();
  const methods={read:client.readGroupPhoto,remove:client.removeGroupPhoto};
  const sameMethods=()=>client.readGroupPhoto===methods.read&&client.removeGroupPhoto===methods.remove;
  let view:Readonly<GroupPhotoView>|null=null,stale=true,reading=false,notice="",mounted=false,epoch=0,lifecycle=0,deadline=0,observedScope="",reviewed=false,timer:ReturnType<typeof setTimeout>|undefined;
  let stopView=()=>{},stopWork=()=>{};
  const changed=()=>listeners.forEach(listener=>listener());
  const receipts=()=>ledger.receipts.filter((receipt):receipt is PhotoReceipt=>receipt.field==="photo"&&threadId(receipt.thread)===key);
  const busy=()=>work.busy(thread.accountId)||ledger.receipts.some(receipt=>receipt.thread.accountId===thread.accountId&&receipt.phase==="pending");
  const unknown=()=>receipts().some(receipt=>receipt.phase==="unknown");
  function invalidate(lostIdentity=false){if(lostIdentity)++lifecycle;epoch=++revisionSerial;stale=true;reviewed=false;clearTimeout(timer);changed();}
  const fresh=()=>!stale&&Date.now()<deadline&&observedScope===access().scope&&sameMethods()&&access().read;
  const canRead=()=>mounted&&sameMethods()&&access().read&&!reading&&!busy();
  const canReview=()=>mounted&&sameMethods()&&access().read&&access().set&&fresh()&&!!view?.canRemove&&view.state==="present"&&!!view.context&&photoLabel(view.title)&&!reading&&!busy()&&!ledger.capacityBlocked();
  const canSubmit=(action:PhotoAction)=>!!action&&!!view&&canReview()&&reviewed&&action.operation==="remove"&&action.revision===epoch&&action.context===view.context&&action.targetTitle===view.title&&action.accountLabel===access().accountLabel&&action.scope===access().scope&&threadId(action.thread)===key;
  return {activate(){if(mounted)return;mounted=true;++lifecycle;invalidate();stopView=work.watchView(accountId=>{if(accountId===thread.accountId)invalidate();});stopWork=work.subscribe(accountId=>{if(accountId===thread.accountId)changed();});ledger.listeners.add(changed);},
    subscribe(listener:()=>void){listeners.add(listener);return()=>{listeners.delete(listener);};},
    snapshot:()=>({view,stale:!fresh(),reading,busy:busy(),notice,receipts:receipts(),draft:ledger.drafts.get(key)?.photoRemoval??false,capacityBlocked:ledger.capacityBlocked()}),
    invalidate,canRead,canReview,reviewMatches:canSubmit,canSubmit:(action:PhotoAction)=>canSubmit(action)&&(!unknown()||action.newIntent===true),unknown,
    cancelReview(){reviewed=false;epoch=++revisionSerial;changed();},
    review():PhotoAction|null {if(!canReview()||!view?.context||!photoLabel(view.title))return null;reviewed=true;epoch=++revisionSerial;ledger.drafts.set(key,{...ledger.drafts.get(key),photoRemoval:true});
      return Object.freeze({thread,context:view.context,targetTitle:view.title,accountLabel:access().accountLabel,operation:"remove",revision:epoch,scope:access().scope,newIntent:false});},
    async read(){if(!canRead())return;invalidate();const identity=lifecycle,scope=access().scope,admitted=Date.now();let original=epoch;reading=true;notice="";changed();
      try{const response=await work.run(thread.accountId,()=>{original=epoch;return methods.read.call(client,{thread});});
        if(!mounted||identity!==lifecycle||original!==epoch||!sameMethods()||!access().read||scope!==access().scope||Date.now()>=admitted+60_000)return;
        if(!validGroupPhoto(response,thread))throw {code:"internal"};
        const detached=structuredClone(response);Object.freeze(detached.thread);view=Object.freeze(detached);observedScope=scope;deadline=admitted+60_000;stale=false;timer=setTimeout(()=>invalidate(),Math.max(0,deadline-Date.now()));
      }catch(cause){if(mounted&&identity===lifecycle&&original===epoch)notice=failureText(cause);}finally{reading=false;changed();}
    },
    async perform(action:PhotoAction){if(!canSubmit(action)||unknown()&&action.newIntent!==true)return;const {context,targetTitle,accountLabel}=action,identity=lifecycle,scope=access().scope,originalDeadline=deadline;
      const receipt=ledger.admit({thread,field:"photo",operation:"remove",accountLabel,targetLabel:targetTitle,phase:"pending",notice:""});if(!receipt)return;ledger.notify();let original=epoch;
      const current=()=>mounted&&identity===lifecycle&&original===epoch&&sameMethods()&&access().read&&access().set&&scope===access().scope&&Date.now()<originalDeadline;
      try{if(!current())throw {code:"conflict"};const result=await work.run(thread.accountId,()=>{original=epoch;if(!current())throw {code:"conflict"};return methods.remove.call(client,{thread,context});});
        if(result!==null||!current())throw {code:"unavailable",outcomeUnknown:true,retrySafe:false};receipt.phase="acknowledged";receipt.notice="Telegram acknowledged removal; a fresh group read shows no current photo.";
      }catch(cause){receipt.phase=!current()||outcomeUnknown(cause)||failureCode(cause)===undefined||failureCode(cause)==="unavailable"?"unknown":"refused";
        receipt.notice=receipt.phase==="unknown"?"The group photo may have been removed. This outcome remains unknown and is not retried. Another removal requires a separate new action and fresh review.":"Removal was refused. Check the current photo and deliberately review a new action.";
      }finally{ledger.notify();changed();}
    },
    dispose(){mounted=false;++lifecycle;invalidate();stopView();stopWork();ledger.listeners.delete(changed);listeners.clear();},
  };
}
