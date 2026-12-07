import type { AdminRights,CoreClient,GroupPermissions,ThreadKey } from "../../core";
import { capturedPermissionMeanings } from "./permissionMeaning";

type JoinRequestIntent={field:"joinRequest";operation:"approve"|"decline";accountLabel:string;userLabel:string;meaning:"admitToGroup"|"dismissRequest"};
type AdminIntent={field:"memberAdmin";operation:"promote"|"edit"|"demote";accountLabel:string;userLabel:string;before:Readonly<AdminRights>|null;after:Readonly<AdminRights>|null;beforeBaseAccess:boolean;afterBaseAccess:boolean;rank:string|null};
type PhotoIntent={field:"photo";operation:"remove"|"set"|"replace";accountLabel:string};
type LeaveIntent={field:"chatLeave";operation:"leave";accountLabel:string;kind:"basicGroup"|"supergroup"|"broadcast"};
type ClearIntent={field:"clearHistory";operation:"clearSelfHistory";accountLabel:string;kind:"dm"|"basicGroup";boundaryId:string};
type Receipt={id:number;thread:ThreadKey;targetLabel:string;phase:"pending"|"acknowledged"|"refused"|"unknown";notice:string};
export type GroupActionReceipt=Receipt&(LeaveIntent|ClearIntent|PhotoIntent|JoinRequestIntent|AdminIntent|{field:"title"|"about";value:string}|{field:"slowMode";seconds:number}|{field:"inviteLink";operation:"reuse"|"rotate"}|{field:"memberBan";operation:"banPermanently"|"unban";accountLabel:string;userLabel:string;permanentMeaning:true}|{field:"memberInvite";operation:"addMember";accountLabel:string;userLabel:string}|{field:"permissions";permissions:Readonly<Partial<GroupPermissions>>;meanings:ReturnType<typeof capturedPermissionMeanings>});
type NewReceipt=Omit<Receipt,"id">&(LeaveIntent|ClearIntent|PhotoIntent|JoinRequestIntent|AdminIntent|{field:"title"|"about";value:string}|{field:"slowMode";seconds:number}|{field:"inviteLink";operation:"reuse"|"rotate"}|{field:"memberBan";operation:"banPermanently"|"unban";accountLabel:string;userLabel:string;permanentMeaning:true}|{field:"memberInvite";operation:"addMember";accountLabel:string;userLabel:string}|{field:"permissions";permissions:Readonly<Partial<GroupPermissions>>});
type Draft={photoRemoval?:true;joinRequest?:Readonly<{userId:string;label:string;operation:"approve"|"decline"|null}>;memberAdmin?:Readonly<{userId:string;label:string;rights:Readonly<AdminRights>|null}>;title?:string;about?:string;slowMode?:number;permissions?:Readonly<Partial<GroupPermissions>>;memberBan?:Readonly<{userId:string;label:string;username:string|null}>;memberInvite?:Readonly<{userId:string;label:string;username:string|null}>};
export type GroupCreationReceipt={id:number;field:"creation";accountId:string;accountLabel:string;targetLabel:string;userLabel:string;operation:"createPrivateGroup";phase:"pending"|"acknowledged"|"refused"|"unknown";notice:string};
export type GroupJoiningReceipt={id:number;field:"joining";accountId:string;accountLabel:string;targetLabel:string;operation:"join";phase:"pending"|"acknowledged"|"approvalRequested"|"refused"|"unknown";notice:string};
const ledgers=new WeakMap<CoreClient,ReturnType<typeof createLedger>>();
function createLedger(){
  const proofs=new Set<object>();
  const entries:(GroupActionReceipt|GroupCreationReceipt|GroupJoiningReceipt)[]=[],drafts=new Map<string,Draft>(),listeners=new Set<()=>void>();let serial=0;
  const creationDrafts=new Map<string,{title:string;userId:string|null;userLabel:string|null}>();
  const receipts=()=>entries.filter((r):r is GroupActionReceipt=>r.field!=="creation"&&r.field!=="joining");
  const reserve=()=>{if(entries.length+proofs.size<64)return true;const index=entries.findIndex(settled);if(index<0)return false;entries.splice(index,1);return true;};
  const settled=(value:GroupActionReceipt|GroupCreationReceipt|GroupJoiningReceipt)=>value.phase==="acknowledged"||value.phase==="refused"||value.phase==="approvalRequested";
  return {reserveProof(owner:object){if(proofs.has(owner))return true;if(!reserve())return false;proofs.add(owner);return true;},releaseProof(owner:object){proofs.delete(owner);},get history(){return entries.slice();},get receipts(){return receipts();},get creationReceipts(){return entries.filter((r):r is GroupCreationReceipt=>r.field==="creation");},get joiningReceipts(){return entries.filter((r):r is GroupJoiningReceipt=>r.field==="joining");},creationDrafts,drafts,listeners,
    admitJoining(receipt:Omit<GroupJoiningReceipt,"id"|"field"|"operation">){if(!reserve())return null;const value:GroupJoiningReceipt={...receipt,id:++serial,field:"joining",operation:"join"};for(const field of Object.keys(value))if(field!=="phase"&&field!=="notice")Object.defineProperty(value,field,{writable:false,configurable:false});entries.push(value);return value;},
    admitCreation(receipt:Omit<GroupCreationReceipt,"id"|"field"|"operation">){if(!reserve())return null;const value:GroupCreationReceipt={...receipt,id:++serial,field:"creation",operation:"createPrivateGroup"};for(const field of Object.keys(value))if(field!=="phase"&&field!=="notice")Object.defineProperty(value,field,{writable:false,configurable:false});entries.push(value);return value;},
    notify:()=>listeners.forEach(listener=>listener()),capacityBlocked:()=>entries.length+proofs.size>=64&&!entries.some(settled),
    admit(receipt:NewReceipt){
      if(!reserve())return null;
      const intent=receipt.field==="memberAdmin"?{...receipt,before:receipt.before===null?null:Object.freeze({...receipt.before}),after:receipt.after===null?null:Object.freeze({...receipt.after})}:receipt.field==="permissions"?{...receipt,permissions:Object.freeze({...receipt.permissions}),meanings:capturedPermissionMeanings(receipt.permissions)}:receipt;
      const value:GroupActionReceipt={...intent,thread:Object.freeze({...receipt.thread}),id:++serial};
      // Attempt intent is immutable; only settlement phase/notice may change.
      for(const field of Object.keys(value))if(field!=="phase"&&field!=="notice")Object.defineProperty(value,field,{writable:false,configurable:false});entries.push(value);return value;
    }};
}
// All group actions share one bounded history, including after panel remounts.
export function groupActionLedger(client:CoreClient){let ledger=ledgers.get(client);if(!ledger){ledger=createLedger();ledgers.set(client,ledger);}return ledger;}
