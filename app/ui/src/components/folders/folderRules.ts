import type { CoreChange,CoreClient,FolderRuleChanges,FolderRuleKind,FolderRules,FolderRulesReceipt,FolderRulesView } from "../../core";
import { folderRuleChanges,folderRuleId,folderRuleKinds,observeFolderRulesAdmissions,supportedFolderExpression,validFolderChanges,validFolderRulesReceipt,validFolderRulesView } from "../../core/folderRules";
export type FolderRulesClient=Pick<CoreClient,"reviewFolderRules"|"discardFolderRules"|"setChatFolderRules"|"folderRulesStatus"|"subscribe">;
export interface FolderRulesReview {view:FolderRulesView;proposed:FolderRules;changes:FolderRuleChanges}
export interface FolderRulesAttempt {id:number;accountId:string;accountLabel:string;folderTitle:string;before:FolderRules;proposed:FolderRules;changes:FolderRuleChanges;attempt:string|null;status:FolderRulesReceipt["status"];checking:boolean}
const ledgers=new WeakMap<object,ReturnType<typeof makeLedger>>();
function makeLedger(client:FolderRulesClient){
 const listeners=new Set<()=>void>(),invalidators=new Set<(id:string|null,except?:object)=>void>(),allowances=new Map<string,number>(),receipts:FolderRulesAttempt[]=[];
 let ready=false,admitting:{id:string;method:string}|null=null,serial=0;
 const changed=()=>listeners.forEach(f=>f());
 const invalidate=(id:string|null,except?:object)=>{invalidators.forEach(f=>f(id,except));changed();};
 observeFolderRulesAdmissions(client.reviewFolderRules,(id,method)=>{if(admitting?.id===id&&admitting.method===method)admitting=null;else invalidate(id);});
 const notice=(event:CoreChange)=>{
  if(event.kind==="folderRulesInvalidated"){
   const remaining=allowances.get(event.accountId)??0;
   if(remaining){if(remaining===1)allowances.delete(event.accountId);else allowances.set(event.accountId,remaining-1);return;}
   invalidate(event.accountId);
  }else if(event.kind==="reset"||event.kind==="inventory"||event.kind==="storageUnavailable"){allowances.clear();invalidate(null);}
  else if(event.kind==="account"){allowances.delete(event.accountId);invalidate(event.accountId);}
  else if(event.kind==="folders")invalidate(event.accountId);
 };
 // One ready subscription and stable attempt history per original client.
 void client.subscribe(notice).then(()=>{ready=true;changed();},()=>{ready=false;invalidate(null);});
 const admit=<T>(id:string,method:string,action:()=>Promise<T>)=>{if([...allowances.values()].reduce((a,b)=>a+b,0)>=64)throw Error("notice capacity");allowances.set(id,(allowances.get(id)??0)+1);const expected={id,method};admitting=expected;try{return action();}finally{if(admitting===expected)admitting=null;}};
 return {get receipts(){return structuredClone(receipts);},changed,get ready(){return ready;},subscribe(f:()=>void){listeners.add(f);return()=>{listeners.delete(f);};},watch(f:(id:string|null,except?:object)=>void){invalidators.add(f);return()=>{invalidators.delete(f);};},
  read(accountId:string,folderId:string,owner:object){invalidate(accountId,owner);return admit(accountId,"reviewFolderRules",()=>client.reviewFolderRules({accountId,folderId}));},
  async apply(review:FolderRulesReview){
   invalidate(review.view.accountId);
   if(receipts.length>=64){const index=receipts.findIndex(r=>r.status==="acknowledged");if(index<0)throw Error("receipt capacity");receipts.splice(index,1);}
   const entry:FolderRulesAttempt={id:++serial,accountId:review.view.accountId,accountLabel:review.view.accountLabel,folderTitle:review.view.folderTitle!,before:structuredClone(review.view.rules!),proposed:structuredClone(review.proposed),changes:structuredClone(review.changes),attempt:null,status:"pending",checking:false};
   receipts.push(entry);changed();
   try{const value=await admit(entry.accountId,"setChatFolderRules",()=>client.setChatFolderRules({accountId:entry.accountId,context:review.view.context!,changes:structuredClone(entry.changes)}));
    if(!validFolderRulesReceipt(value,entry.accountId)||receipts.some(r=>r!==entry&&r.attempt===value.attempt))throw Error();entry.attempt=value.attempt;entry.status=value.status;
   }catch{entry.status="unknown";}finally{changed();}
  },
  async check(receipt:FolderRulesAttempt){const entry=receipts.find(r=>r.id===receipt.id&&r.accountId===receipt.accountId&&r.attempt===receipt.attempt);if(!entry||entry.checking||entry.attempt===null)return;entry.checking=true;changed();
   try{const value=await client.folderRulesStatus({attempt:entry.attempt});if(!validFolderRulesReceipt(value,entry.accountId,entry.attempt)||entry.status!=="pending"&&value.status!==entry.status)throw Error();entry.status=value.status;}catch{/* Pure failed lookup preserves the retained outcome. */}finally{entry.checking=false;changed();}
  },canApply(accountId:string){return !receipts.some(r=>r.accountId===accountId&&r.status==="pending")&&(receipts.length<64||receipts.some(r=>r.status==="acknowledged"));},
 };
}
export function folderRulesLedger(client:FolderRulesClient){const key=client.reviewFolderRules;let ledger=ledgers.get(key);if(!ledger){ledger=makeLedger(client);ledgers.set(key,ledger);}return ledger;}
export function folderRulesEditor(client:FolderRulesClient,accountId:string){const ledger=folderRulesLedger(client),owner={};
 const original={read:client.reviewFolderRules,discard:client.discardFolderRules,apply:client.setChatFolderRules,status:client.folderRulesStatus};
 const current=()=>client.reviewFolderRules===original.read&&client.discardFolderRules===original.discard&&client.setChatFolderRules===original.apply&&client.folderRulesStatus===original.status;
 let epoch=0,busy=false,stale=false,view:FolderRulesView|null=null,draft:FolderRules|null=null,review:FolderRulesReview|null=null,notice="";
 const discard=(source:FolderRulesView|null)=>{if(source?.context)void original.discard({accountId:source.accountId,context:source.context}).catch(()=>{});};
 const revoke=()=>{discard(view);view=null;review=null;draft=null;};
 const changes=()=>view?.rules&&draft?folderRuleChanges(view.rules,draft):{};
 const valid=()=>current()&&!busy&&!stale&&view?.canEdit===true&&view.context!==null&&draft!==null&&view.referenceCounts!==null&&supportedFolderExpression(draft,view.referenceCounts)&&validFolderChanges(changes());
 const invalidate=()=>{++epoch;stale=true;revoke();notice="Read the original folder rules again.";ledger.changed();};
 let unwatch:(()=>void)|null=null;
 return {ledger,attach(){unwatch?.();unwatch=ledger.watch((id,except)=>{if(except!==owner&&(id===null||id===accountId))invalidate();});},invalidate,snapshot:()=>structuredClone({busy,stale,view,draft,review,notice}),
  async read(folderId:string){if(busy||!ledger.ready||!current()||!folderRuleId(folderId))return;const serial=++epoch;revoke();busy=true;stale=false;notice="";ledger.changed();
   try{const value=await ledger.read(accountId,folderId,owner);if(serial!==epoch||!current()){discard(value);return;}if(!validFolderRulesView(value,accountId,folderId)){discard(value);throw Error();}view=structuredClone(value);draft=structuredClone(value.rules);}
   catch{if(serial===epoch){stale=true;notice="Could not read the original folder rules.";}}finally{busy=false;ledger.changed();}
  },
  category(kind:FolderRuleKind,checked:boolean){if(busy||stale||review||!draft||typeof checked!=="boolean"||!folderRuleKinds.includes(kind))return;draft={...draft,includeKinds:folderRuleKinds.filter(k=>k===kind?checked:draft!.includeKinds.includes(k))};ledger.changed();},
  state(key:"excludeMuted"|"excludeRead"|"excludeArchived",checked:boolean){if(busy||stale||review||!draft||typeof checked!=="boolean")return;draft={...draft,[key]:checked};ledger.changed();},
  expressionValid:()=>!!draft&&!!view?.referenceCounts&&supportedFolderExpression(draft,view.referenceCounts),
  canReview:()=>valid()&&ledger.canApply(accountId),
  freeze(){if(!valid()||!view||!draft||!ledger.canApply(accountId))return;review=structuredClone({view,proposed:draft,changes:changes()});ledger.changed();},
  cancel(){review=null;ledger.changed();},
  async apply(){if(!review||!valid()||!ledger.canApply(accountId))return;const frozen=review;review=null;view=null;draft=null;stale=true;++epoch;ledger.changed();await ledger.apply(frozen);},
  dispose(){++epoch;revoke();unwatch?.();unwatch=null;},
 };
}
