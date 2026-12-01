import type { CoreClient,ThreadKey } from "../../core";

type Receipt={id:number;thread:ThreadKey;targetLabel:string;phase:"pending"|"acknowledged"|"refused"|"unknown";notice:string};
export type GroupActionReceipt=Receipt&({field:"title"|"about";value:string}|{field:"slowMode";seconds:number}|{field:"inviteLink";operation:"reuse"|"rotate"});
type NewReceipt=Omit<Receipt,"id">&({field:"title"|"about";value:string}|{field:"slowMode";seconds:number}|{field:"inviteLink";operation:"reuse"|"rotate"});
type Draft={title?:string;about?:string;slowMode?:number};
const ledgers=new WeakMap<CoreClient,ReturnType<typeof createLedger>>();
function createLedger(){
  const receipts:GroupActionReceipt[]=[],drafts=new Map<string,Draft>(),listeners=new Set<()=>void>();let serial=0;
  const settled=(value:GroupActionReceipt)=>value.phase==="acknowledged"||value.phase==="refused";
  return {receipts,drafts,listeners,notify:()=>listeners.forEach(listener=>listener()),capacityBlocked:()=>receipts.length>=64&&!receipts.some(settled),
    admit(receipt:NewReceipt){
      if(receipts.length>=64){const index=receipts.findIndex(settled);if(index<0)return null;receipts.splice(index,1);}
      const value:GroupActionReceipt={...receipt,thread:Object.freeze({...receipt.thread}),id:++serial};
      // Attempt intent is immutable; only settlement phase/notice may change.
      for(const field of Object.keys(value))if(field!=="phase"&&field!=="notice")Object.defineProperty(value,field,{writable:false,configurable:false});receipts.push(value);return value;
    }};
}
// All group actions share one bounded history, including after panel remounts.
export function groupActionLedger(client:CoreClient){let ledger=ledgers.get(client);if(!ledger){ledger=createLedger();ledgers.set(client,ledger);}return ledger;}
