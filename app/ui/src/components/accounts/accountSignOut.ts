import type { AccountSignOutReceipt,AccountSignOutView,CoreChange,CoreClient } from "../../core";
import { observeAccountSignOutAdmissions,validAccountSignOutReceipt,validAccountSignOutView } from "../../core/accountSignOut";
export type AccountSignOutClient=Pick<CoreClient,"reviewAccountSignOut"|"discardAccountSignOut"|"signOutAccount"|"accountSignOutStatus"|"subscribe">;
export interface AccountSignOutReview {view:AccountSignOutView}
export interface AccountSignOutAttempt {id:number;accountId:string;accountLabel:string;userLabel:string;attempt:string|null;status:AccountSignOutReceipt["status"];checking:boolean}
const ledgers=new WeakMap<object,ReturnType<typeof makeLedger>>();
const clientLedgers=new WeakMap<object,ReturnType<typeof makeLedger>>();
function makeLedger(client:AccountSignOutClient){
 const original={read:client.reviewAccountSignOut,discard:client.discardAccountSignOut,apply:client.signOutAccount,status:client.accountSignOutStatus};
 const current=()=>client.reviewAccountSignOut===original.read&&client.discardAccountSignOut===original.discard&&client.signOutAccount===original.apply&&client.accountSignOutStatus===original.status;
 const listeners=new Set<()=>void>(),invalidators=new Set<(accountId:string|null,except?:object)=>void>(),allowances=new Map<string,number>(),receipts:AccountSignOutAttempt[]=[];
 let ready=false,admitting:{id:string;method:string}|null=null,serial=0;
 const changed=()=>listeners.forEach(f=>f());
 const invalidate=(id:string|null,except?:object)=>{invalidators.forEach(f=>f(id,except));changed();};
 observeAccountSignOutAdmissions(original.read,(id,method)=>{if(admitting?.id===id&&admitting.method===method)admitting=null;else invalidate(id);});
 const notice=(event:CoreChange)=>{
  if(event.kind==="accountSignOutInvalidated"){
   const remaining=allowances.get(event.accountId)??0;
   if(remaining){if(remaining===1)allowances.delete(event.accountId);else allowances.set(event.accountId,remaining-1);return;}
   invalidate(event.accountId);
  }else if(event.kind==="reset"||event.kind==="inventory"||event.kind==="storageUnavailable"){allowances.clear();invalidate(null);}
  else if(event.kind==="account"||event.kind==="folders"){
   // Lifecycle changes always revoke unused reads. They neither destroy a
   // consumed receipt nor erase its still-undelivered narrow own notice.
   // Only the original final's Host result can acknowledge its completion.
   invalidate(event.accountId);
  }
 };
 void client.subscribe(notice).then(()=>{ready=true;changed();},()=>{ready=false;invalidate(null);});
 const admit=<T>(id:string,method:string,action:()=>Promise<T>)=>{
  if(!current()||[...allowances.values()].reduce((a,b)=>a+b,0)>=64)throw Error("admission unavailable");
  allowances.set(id,(allowances.get(id)??0)+1);const expected={id,method};admitting=expected;
  try{return action();}finally{if(admitting===expected)admitting=null;}
 };
 return {get receipts(){return structuredClone(receipts);},changed,get ready(){return ready&&current();},subscribe(f:()=>void){listeners.add(f);return()=>{listeners.delete(f);};},watch(f:(id:string|null,except?:object)=>void){invalidators.add(f);return()=>{invalidators.delete(f);};},
  read(accountId:string,owner:object){invalidate(accountId,owner);return admit(accountId,"reviewAccountSignOut",()=>original.read({accountId}));},
  async apply(review:AccountSignOutReview){
   if(!current()||!review.view.canSignOut||!review.view.context||!review.view.userLabel)throw Error("invalid review");
   invalidate(review.view.accountId);
   if(receipts.length>=64){const index=receipts.findIndex(r=>r.status==="acknowledged");if(index<0)throw Error("receipt capacity");receipts.splice(index,1);}
   const entry:AccountSignOutAttempt={id:++serial,accountId:review.view.accountId,accountLabel:review.view.accountLabel,userLabel:review.view.userLabel,attempt:null,status:"pending",checking:false};
   receipts.push(entry);changed();
   try{const value=await admit(entry.accountId,"signOutAccount",()=>original.apply({accountId:entry.accountId,context:review.view.context!}));
    if(!validAccountSignOutReceipt(value,entry.accountId)||receipts.some(r=>r!==entry&&r.attempt===value.attempt))throw Error();entry.attempt=value.attempt;entry.status=value.status;
   }catch{entry.status="unknown";}finally{changed();}
  },
  async check(receipt:AccountSignOutAttempt){const entry=receipts.find(r=>r.id===receipt.id&&r.accountId===receipt.accountId&&r.attempt===receipt.attempt);if(!current()||!entry||entry.checking||entry.attempt===null)return;entry.checking=true;changed();
   try{const value=await original.status({attempt:entry.attempt});if(!validAccountSignOutReceipt(value,entry.accountId,entry.attempt)||entry.status!=="pending"&&value.status!==entry.status)throw Error();entry.status=value.status;}catch{/* Pure failed lookup preserves the retained result. */}finally{entry.checking=false;changed();}
  },canApply(accountId:string){return current()&&!receipts.some(r=>r.accountId===accountId&&r.status==="pending")&&(receipts.length<64||receipts.some(r=>r.status==="acknowledged"));},
 };
}
export function accountSignOutLedger(client:AccountSignOutClient){let ledger=clientLedgers.get(client)??ledgers.get(client.reviewAccountSignOut);if(!ledger){ledger=makeLedger(client);ledgers.set(client.reviewAccountSignOut,ledger);}clientLedgers.set(client,ledger);return ledger;}
export const accountSignOutHasAttempts=(client:AccountSignOutClient,accountId:string)=>(clientLedgers.get(client)??ledgers.get(client.reviewAccountSignOut))?.receipts.some(r=>r.accountId===accountId)??false;
export function accountSignOutEditor(client:AccountSignOutClient,accountId:string){const ledger=accountSignOutLedger(client),owner={};
 const original={read:client.reviewAccountSignOut,discard:client.discardAccountSignOut,apply:client.signOutAccount,status:client.accountSignOutStatus};
 const current=()=>client.reviewAccountSignOut===original.read&&client.discardAccountSignOut===original.discard&&client.signOutAccount===original.apply&&client.accountSignOutStatus===original.status;
 let epoch=0,busy=false,stale=false,view:AccountSignOutView|null=null,review:AccountSignOutReview|null=null,notice="";
 const discard=(source:AccountSignOutView|null)=>{if(source?.context)void original.discard({accountId:source.accountId,context:source.context}).catch(()=>{});};
 const revoke=()=>{discard(view);view=null;review=null;};
 const valid=()=>current()&&ledger.ready&&!busy&&!stale&&view?.canSignOut===true&&view.context!==null;
 const invalidate=()=>{++epoch;stale=true;revoke();notice="Read the original account for sign-out again.";ledger.changed();};
 let unwatch:(()=>void)|null=null;
 return {ledger,attach(){unwatch?.();unwatch=ledger.watch((id,except)=>{if(except!==owner&&(id===null||id===accountId))invalidate();});},invalidate,snapshot:()=>structuredClone({busy,stale,view,review,notice}),
  async read(){if(busy||!ledger.ready||!current())return;const serial=++epoch;revoke();busy=true;stale=false;notice="";ledger.changed();
   try{const value=await ledger.read(accountId,owner);if(serial!==epoch||!current()){discard(value);return;}if(!validAccountSignOutView(value,accountId)){discard(value);throw Error();}view=structuredClone(value);}
   catch{if(serial===epoch){stale=true;notice="Could not read the original account for sign-out.";}}finally{busy=false;ledger.changed();}
  },canReview:()=>valid()&&ledger.canApply(accountId),
  freeze(){if(!valid()||!view||!ledger.canApply(accountId))return;review=structuredClone({view});ledger.changed();},
  cancel(){review=null;ledger.changed();},
  async apply(){if(!review||!valid()||!ledger.canApply(accountId))return;const frozen=review;review=null;view=null;stale=true;++epoch;ledger.changed();await ledger.apply(frozen);},
  dispose(){++epoch;revoke();unwatch?.();unwatch=null;},
 };
}
