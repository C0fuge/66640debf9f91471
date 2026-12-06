import type { CoreChange,CoreClient,PinnedOrderItem,PinnedOrderReceipt,PinnedOrderView } from "../../core";
import { observePinnedAdmissions,validPinnedReceipt,validPinnedView } from "../../core/pinnedOrder";
// The controller uses only these four operations and the ready change subscription.
export type PinnedOrderClient=Pick<CoreClient,"reviewPinnedOrder"|"discardPinnedOrder"|"reorderPinnedChats"|"pinnedOrderStatus"|"subscribe">;
export interface PinnedAttempt {id:number;accountId:string;accountLabel:string;original:PinnedOrderItem[];submitted:PinnedOrderItem[];attempt:string|null;status:PinnedOrderReceipt["status"];checking:boolean}
export interface PinnedReview {view:PinnedOrderView;order:PinnedOrderItem[]}
const ledgers=new WeakMap<object,ReturnType<typeof makeLedger>>();
function makeLedger(client:PinnedOrderClient){
 const listeners=new Set<()=>void>(),invalidators=new Set<(id:string|null,except?:object)=>void>(),allowances=new Map<string,number>(),receipts:PinnedAttempt[]=[];
 let ready=false,admitting:{id:string;method:string}|null=null,serial=0;
 const changed=()=>listeners.forEach(f=>f());
 const invalidate=(id:string|null,except?:object)=>{invalidators.forEach(f=>f(id,except));changed();};
 observePinnedAdmissions(client.reviewPinnedOrder,(id,method)=>{if(admitting?.id===id&&admitting.method===method)admitting=null;else invalidate(id);});
 const notice=(event:CoreChange)=>{
  if(event.kind==="pinnedOrderInvalidated"){
   const remaining=allowances.get(event.accountId)??0;
   if(remaining){if(remaining===1)allowances.delete(event.accountId);else allowances.set(event.accountId,remaining-1);return;}
   invalidate(event.accountId);
  }else if(event.kind==="reset"||event.kind==="inventory"||event.kind==="storageUnavailable"){allowances.clear();invalidate(null);}
  else if(event.kind==="account"){allowances.delete(event.accountId);invalidate(event.accountId);}
 };
 // A client owns one ready subscription, including across panel remounts.
 void client.subscribe(notice).then(()=>{ready=true;changed();},()=>{ready=false;invalidate(null);});
 const admit=<T>(id:string,method:string,action:()=>Promise<T>)=>{const count=allowances.get(id)??0;if([...allowances.values()].reduce((a,b)=>a+b,0)>=64)throw Error("notice capacity");allowances.set(id,count+1);const expected={id,method};admitting=expected;try{return action();}finally{if(admitting===expected)admitting=null;}};
 return {get receipts(){return structuredClone(receipts);},changed,get ready(){return ready;},subscribe(f:()=>void){listeners.add(f);return()=>{listeners.delete(f);};},watch(f:(id:string|null,except?:object)=>void){invalidators.add(f);return()=>{invalidators.delete(f);};},
  read(id:string,owner:object){invalidate(id,owner);return admit(id,"reviewPinnedOrder",()=>client.reviewPinnedOrder({accountId:id}));},
  async apply(review:PinnedReview){
   invalidate(review.view.accountId);
   if(receipts.length>=64){const index=receipts.findIndex(r=>r.status==="acknowledged");if(index<0)throw Error("receipt capacity");receipts.splice(index,1);}
   const entry:PinnedAttempt={id:++serial,accountId:review.view.accountId,accountLabel:review.view.accountLabel,original:structuredClone(review.view.items),submitted:structuredClone(review.order),attempt:null,status:"pending",checking:false};
   receipts.push(entry);changed();
   try{const value=await admit(entry.accountId,"reorderPinnedChats",()=>client.reorderPinnedChats({accountId:entry.accountId,context:review.view.context!,itemIds:entry.submitted.map(i=>i.itemId)}));
    if(!validPinnedReceipt(value,entry.accountId)||receipts.some(r=>r!==entry&&r.attempt===value.attempt))throw Error();entry.attempt=value.attempt;entry.status=value.status;
   }catch{entry.status="unknown";}finally{changed();}
  },
  async check(receipt:PinnedAttempt){const entry=receipts.find(r=>r.id===receipt.id&&r.accountId===receipt.accountId&&r.attempt===receipt.attempt);if(!entry||entry.checking||entry.attempt===null)return;entry.checking=true;changed();
   try{const value=await client.pinnedOrderStatus({attempt:entry.attempt});if(!validPinnedReceipt(value,entry.accountId,entry.attempt)||entry.status!=="pending"&&value.status!==entry.status)throw Error();entry.status=value.status;}catch{/* A pure failed lookup never changes retained outcome. */}finally{entry.checking=false;changed();}
  },canApply(accountId:string){return !receipts.some(r=>r.accountId===accountId&&r.status==="pending")&&(receipts.length<64||receipts.some(r=>r.status==="acknowledged"));},
 };
}
export function pinnedOrderLedger(client:PinnedOrderClient){const key=client.reviewPinnedOrder;let ledger=ledgers.get(key);if(!ledger){ledger=makeLedger(client);ledgers.set(key,ledger);}return ledger;}
export function pinnedOrderEditor(client:PinnedOrderClient,accountId:string){const ledger=pinnedOrderLedger(client);
 const owner={};
 const original={read:client.reviewPinnedOrder,discard:client.discardPinnedOrder,apply:client.reorderPinnedChats,status:client.pinnedOrderStatus};
 const current=()=>client.reviewPinnedOrder===original.read&&client.discardPinnedOrder===original.discard&&client.reorderPinnedChats===original.apply&&client.pinnedOrderStatus===original.status;
 let epoch=0,busy=false,stale=false,view:PinnedOrderView|null=null,order:PinnedOrderItem[]=[],review:PinnedReview|null=null,notice="";
 const discard=(source:PinnedOrderView|null)=>{if(source?.context)void original.discard({accountId:source.accountId,context:source.context}).catch(()=>{});};
 const revoke=()=>{discard(view);view=null;review=null;};
 const valid=()=>current()&&!busy&&!stale&&view?.canReorder===true&&view.context!==null&&order.length===view.items.length&&order.some((item,index)=>item.itemId!==view!.items[index].itemId);
 const invalidate=()=>{++epoch;stale=true;revoke();notice="Read the original pinned order again.";ledger.changed();};
 let unwatch:(()=>void)|null=null;
 return {ledger,attach(){unwatch?.();unwatch=ledger.watch((id,except)=>{if(except!==owner&&(id===null||id===accountId))invalidate();});},invalidate,snapshot:()=>structuredClone({busy,stale,view,order,review,notice}),
  async read(){if(busy||!ledger.ready||!current())return;const original=++epoch;revoke();order=[];busy=true;stale=false;notice="";ledger.changed();
   try{const value=await ledger.read(accountId,owner);if(original!==epoch||!current()){discard(value);return;}if(!validPinnedView(value,accountId)){discard(value);throw Error();}view=structuredClone(value);order=structuredClone(value.items);}
   catch{if(original===epoch){stale=true;notice="Could not read the original pinned order.";}}finally{busy=false;ledger.changed();}
  },move(index:number,delta:number){if(busy||stale||review||!view||index<0||index>=order.length||index+delta<0||index+delta>=order.length)return;const next=[...order];[next[index],next[index+delta]]=[next[index+delta],next[index]];order=next;ledger.changed();},
  canReview:()=>valid()&&ledger.canApply(accountId),
  freeze(){if(!valid()||!view||!ledger.canApply(accountId))return;review=structuredClone({view,order});ledger.changed();},
  cancel(){review=null;ledger.changed();},
  async apply(){if(!review||!valid()||!ledger.canApply(accountId))return;const frozen=review;review=null;view=null;order=[];stale=true;++epoch;ledger.changed();await ledger.apply(frozen);},
  dispose(){++epoch;revoke();unwatch?.();unwatch=null;},
 };
}
