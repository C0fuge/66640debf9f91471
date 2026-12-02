import type { AdminRights,CoreClient,GroupPermissions,ThreadKey } from "../../core";
import { capturedPermissionMeanings } from "./permissionMeaning";

type JoinRequestIntent={field:"joinRequest";operation:"approve"|"decline";accountLabel:string;userLabel:string;meaning:"admitToGroup"|"dismissRequest"};
type AdminIntent={field:"memberAdmin";operation:"promote"|"edit"|"demote";accountLabel:string;userLabel:string;before:Readonly<AdminRights>|null;after:Readonly<AdminRights>|null;beforeBaseAccess:boolean;afterBaseAccess:boolean;rank:string|null};
type PhotoIntent={field:"photo";operation:"remove"|"set"|"replace";accountLabel:string};
type Receipt={id:number;thread:ThreadKey;targetLabel:string;phase:"pending"|"acknowledged"|"refused"|"unknown";notice:string};
export type GroupActionReceipt=Receipt&(PhotoIntent|JoinRequestIntent|AdminIntent|{field:"title"|"about";value:string}|{field:"slowMode";seconds:number}|{field:"inviteLink";operation:"reuse"|"rotate"}|{field:"memberBan";operation:"banPermanently"|"unban";accountLabel:string;userLabel:string;permanentMeaning:true}|{field:"memberInvite";operation:"addMember";accountLabel:string;userLabel:string}|{field:"permissions";permissions:Readonly<Partial<GroupPermissions>>;meanings:ReturnType<typeof capturedPermissionMeanings>});
type NewReceipt=Omit<Receipt,"id">&(PhotoIntent|JoinRequestIntent|AdminIntent|{field:"title"|"about";value:string}|{field:"slowMode";seconds:number}|{field:"inviteLink";operation:"reuse"|"rotate"}|{field:"memberBan";operation:"banPermanently"|"unban";accountLabel:string;userLabel:string;permanentMeaning:true}|{field:"memberInvite";operation:"addMember";accountLabel:string;userLabel:string}|{field:"permissions";permissions:Readonly<Partial<GroupPermissions>>});
type Draft={photoRemoval?:true;joinRequest?:Readonly<{userId:string;label:string;operation:"approve"|"decline"|null}>;memberAdmin?:Readonly<{userId:string;label:string;rights:Readonly<AdminRights>|null}>;title?:string;about?:string;slowMode?:number;permissions?:Readonly<Partial<GroupPermissions>>;memberBan?:Readonly<{userId:string;label:string;username:string|null}>;memberInvite?:Readonly<{userId:string;label:string;username:string|null}>};
const ledgers=new WeakMap<CoreClient,ReturnType<typeof createLedger>>();
function createLedger(){
  const receipts:GroupActionReceipt[]=[],drafts=new Map<string,Draft>(),listeners=new Set<()=>void>();let serial=0;
  const settled=(value:GroupActionReceipt)=>value.phase==="acknowledged"||value.phase==="refused";
  return {receipts,drafts,listeners,notify:()=>listeners.forEach(listener=>listener()),capacityBlocked:()=>receipts.length>=64&&!receipts.some(settled),
    admit(receipt:NewReceipt){
      if(receipts.length>=64){const index=receipts.findIndex(settled);if(index<0)return null;receipts.splice(index,1);}
      const intent=receipt.field==="memberAdmin"?{...receipt,before:receipt.before===null?null:Object.freeze({...receipt.before}),after:receipt.after===null?null:Object.freeze({...receipt.after})}:receipt.field==="permissions"?{...receipt,permissions:Object.freeze({...receipt.permissions}),meanings:capturedPermissionMeanings(receipt.permissions)}:receipt;
      const value:GroupActionReceipt={...intent,thread:Object.freeze({...receipt.thread}),id:++serial};
      // Attempt intent is immutable; only settlement phase/notice may change.
      for(const field of Object.keys(value))if(field!=="phase"&&field!=="notice")Object.defineProperty(value,field,{writable:false,configurable:false});receipts.push(value);return value;
    }};
}
// All group actions share one bounded history, including after panel remounts.
export function groupActionLedger(client:CoreClient){let ledger=ledgers.get(client);if(!ledger){ledger=createLedger();ledgers.set(client,ledger);}return ledger;}
