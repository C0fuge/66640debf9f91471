import type { AccountSummary,ChatSummary,CoreClient,GroupPermissions,GroupPermissionsView,PluginSummary,ThreadKey } from "../../core";
import { isObject } from "../../core/adapters/client";
import { chatSettingsWork } from "../chatSettingsWork";
import { outcomeUnknown } from "../thread/actions";
import { failureCode,failureText,threadId } from "../thread/shared";
import { groupActionLedger,type GroupActionReceipt } from "./groupActionLedger";

export const permissionKeys=Object.freeze(["invite_users","pin_messages","change_info"] as const);
export type PermissionKey=keyof GroupPermissions;
export type PermissionPatch=Readonly<Partial<GroupPermissions>>;
const text=(value:unknown,max:number):value is string=>typeof value==="string"&&!value.includes("\0")&&!/[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/u.test(value)&&new TextEncoder().encode(value).length<=max;
const peerId=(value:unknown):value is string=>text(value,256)&&value.length>0&&!value.startsWith("local:");
// Recognize the supported set but retain the actual advertised order.
export function groupPermissionKeys(value:unknown):value is string[]{return Array.isArray(value)&&value.length===3&&new Set(value).size===3&&value.every(key=>typeof key==="string"&&permissionKeys.some(known=>known===key));}
export function validPermissionPatch(value:unknown):value is PermissionPatch{return isObject(value)&&Object.keys(value).length>=1&&Object.keys(value).length<=3&&Object.entries(value).every(([key,allowed])=>permissionKeys.some(known=>known===key)&&typeof allowed==="boolean");}
export function validGroupPermissions(value:unknown,thread:ThreadKey):value is GroupPermissionsView{
  if(!isObject(value)||Object.keys(value).length!==7||!["thread","context","title","kind","permissions","keys","canSet"].every(key=>Object.hasOwn(value,key))
    ||!isObject(value.thread)||Object.keys(value.thread).length!==3||!["accountId","chatId","topicId"].every(key=>Object.hasOwn(value.thread as object,key))
    ||!peerId(thread.accountId)||!peerId(thread.chatId)||thread.topicId!==null||value.thread.accountId!==thread.accountId||value.thread.chatId!==thread.chatId||value.thread.topicId!==null
    ||!(value.context===null||text(value.context,4096)&&value.context.length>0)||typeof value.canSet!=="boolean"||!Array.isArray(value.keys)||!(value.keys.length===0||groupPermissionKeys(value.keys)))return false;
  try{if(new TextEncoder().encode(JSON.stringify(value)).length>128*1024)return false;}catch{return false;}
  if(value.permissions===null)return value.kind===null&&value.title===null&&value.context===null&&!value.canSet;
  if(!validPermissionPatch(value.permissions)||Object.keys(value.permissions).length!==3||!text(value.title,32*1024)||!["basicGroup","supergroup"].includes(value.kind as string))return false;
  return value.canSet?value.context!==null&&value.keys.length===3:value.context===null;
}
const sameKeys=(left:string[],right:string[])=>left.length===right.length&&left.every((key,index)=>key===right[index]);
export function groupPermissionsAccess(client:CoreClient,account:AccountSummary|null|undefined,plugin:PluginSummary|null|undefined,row:ChatSummary){
  const thread=row.thread,capability=plugin?.capabilities?.["group.permissions"];
  const live=thread.topicId===null&&peerId(thread.accountId)&&peerId(thread.chatId)&&["group","supergroup"].includes(row.kind)&&thread.accountId===account?.accountId
    &&account.enabled&&account.phase==="running"&&account.state==="connected"&&!account.reconnecting&&plugin?.pluginId===account.pluginId&&plugin.phase==="running";
  const keys=isObject(capability)&&Object.keys(capability).length===1&&groupPermissionKeys(capability.keys)?[...capability.keys]:[];
  const read=!!live&&(plugin?.capabilities?.["chat.get"]===true||isObject(plugin?.capabilities?.["chat.get"]))&&isObject(capability)&&typeof client.readGroupPermissions==="function";
  return {read,set:read&&keys.length===3&&typeof client.setGroupPermissions==="function",keys};
}
export type PermissionsAccess=ReturnType<typeof groupPermissionsAccess>;
export type PermissionsAction=Readonly<{permissions:PermissionPatch;targetTitle:string;revision:number;newIntent:boolean}>;
// Revisions are unique across panel instances, so remounts cannot adopt an old review.
let revisionSerial=0;
type PermissionsReceipt=Extract<GroupActionReceipt,{field:"permissions"}>;
export function groupPermissionsSession(client:CoreClient,originalThread:ThreadKey,access:()=>PermissionsAccess){
  const thread=Object.freeze({...originalThread}),ledger=groupActionLedger(client),work=chatSettingsWork(client),key=threadId(thread),listeners=new Set<()=>void>();
  let view:GroupPermissionsView|null=null,stale=true,reading=false,notice="",mounted=false,epoch=0,lifecycle=0,expires=0,timer:ReturnType<typeof setTimeout>|undefined;
  let stopView=()=>{},stopWork=()=>{};
  const changed=()=>listeners.forEach(listener=>listener());
  const currentReceipts=()=>ledger.receipts.filter((receipt):receipt is PermissionsReceipt=>receipt.field==="permissions"&&threadId(receipt.thread)===key);
  const busy=()=>work.busy(thread.accountId)||ledger.receipts.some(receipt=>receipt.thread.accountId===thread.accountId&&receipt.phase==="pending");
  const unknown=()=>currentReceipts().some(receipt=>receipt.phase==="unknown");
  function invalidate(lostIdentity=false){if(lostIdentity)++lifecycle;epoch=++revisionSerial;stale=true;expires=0;clearTimeout(timer);if(view)view={...view,context:null,canSet:false};changed();}
  function expire(){if(expires&&Date.now()>=expires)invalidate();}
  function changes():PermissionPatch{
    const draft=ledger.drafts.get(key)?.permissions,patch:Partial<GroupPermissions>={};
    if(view?.permissions&&draft)for(const field of permissionKeys)if(typeof draft[field]==="boolean"&&draft[field]!==view.permissions[field])patch[field]=draft[field];
    return Object.freeze(patch);
  }
  function canReview(patch:PermissionPatch){expire();const allowed=access();return mounted&&allowed.read&&allowed.set&&!stale&&Date.now()<expires&&!!view?.context&&view.canSet&&view.title!==null&&view.permissions!==null
    &&sameKeys(view.keys,allowed.keys)&&validPermissionPatch(patch)&&Object.entries(patch).every(([field,value])=>value!==view!.permissions![field as PermissionKey])&&!busy()&&!ledger.capacityBlocked();}
  const canSubmit=(action:PermissionsAction)=>canReview(action.permissions)&&action.revision===epoch&&action.targetTitle===view?.title&&(!unknown()||action.newIntent===true);
  return {activate(){if(mounted)return;mounted=true;++lifecycle;invalidate();
      stopView=work.watchView(accountId=>{if(accountId===thread.accountId)invalidate();});stopWork=work.subscribe(accountId=>{if(accountId===thread.accountId)changed();});ledger.listeners.add(changed);},
    subscribe(listener:()=>void){listeners.add(listener);return()=>{listeners.delete(listener);};},
    snapshot(){expire();return {view,stale,busy:busy(),reading,notice,draft:ledger.drafts.get(key)?.permissions??{},patch:changes(),receipts:currentReceipts(),capacityBlocked:ledger.capacityBlocked()};},
    edit(field:PermissionKey,allowed:boolean){if(busy()||!permissionKeys.includes(field)||typeof allowed!=="boolean")return;ledger.drafts.set(key,{...ledger.drafts.get(key),permissions:Object.freeze({...ledger.drafts.get(key)?.permissions,[field]:allowed})});ledger.notify();},
    invalidate,unknown,canReview,canSubmit,
    review():PermissionsAction|null{const permissions=changes();return canReview(permissions)&&view?.title!==null&&view?.title!==undefined?Object.freeze({permissions,targetTitle:view.title,revision:epoch,newIntent:false}):null;},
    async read(){
      if(!mounted||!access().read||busy())return;
      invalidate();reading=true;notice="";const deadline=Date.now()+60_000,identity=lifecycle;let original=epoch;changed();
      try{const response=await work.run(thread.accountId,()=>{original=epoch;return client.readGroupPermissions({thread});});
        if(!mounted||identity!==lifecycle||original!==epoch||!access().read||Date.now()>=deadline)return;
        if(!validGroupPermissions(response,thread)||!sameKeys(response.keys,access().keys))throw {code:"internal"};
        view=structuredClone(response);Object.freeze(view.thread);Object.freeze(view.keys);if(view.permissions)Object.freeze(view.permissions);Object.freeze(view);stale=false;expires=deadline;timer=setTimeout(()=>invalidate(),Math.max(0,deadline-Date.now()));
      }catch(cause){if(mounted&&identity===lifecycle&&original===epoch)notice=failureText(cause);}finally{reading=false;changed();}
    },
    async perform(action:PermissionsAction){
      if(!canSubmit(action)||!view?.context)return;
      const submitted=Object.freeze({...action,permissions:Object.freeze({...action.permissions})}),context=view.context,identity=lifecycle;
      const receipt=ledger.admit({thread,field:"permissions",permissions:submitted.permissions,targetLabel:submitted.targetTitle,phase:"pending",notice:""});if(!receipt)return;
      ledger.notify();let original=epoch;
      const current=()=>mounted&&identity===lifecycle&&original===epoch&&access().read&&access().set;
      try{const result=await work.run(thread.accountId,()=>{original=epoch;return client.setGroupPermissions({thread,context,permissions:submitted.permissions});});
        if(result!==null||!current())throw {code:"unavailable",outcomeUnknown:true,retrySafe:false};
        receipt.phase="acknowledged";receipt.notice="Group permissions acknowledged and checked. Read again before another action.";
      }catch(cause){receipt.phase=!current()||outcomeUnknown(cause)||failureCode(cause)===undefined||failureCode(cause)==="unavailable"?"unknown":"refused";
        receipt.notice=receipt.phase==="unknown"?"Group permissions may have changed. Read to inspect the defaults. This earlier outcome remains unknown; another change requires a separate explicit review.":failureText(cause);
      }finally{ledger.notify();changed();}
    },
    dispose(){mounted=false;++lifecycle;invalidate();stopView();stopWork();ledger.listeners.delete(changed);listeners.clear();},
  };
}
