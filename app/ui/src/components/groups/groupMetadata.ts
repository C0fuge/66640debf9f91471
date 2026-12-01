import type { AccountSummary,ChatSummary,CoreClient,GroupMetadataView,PluginSummary,ThreadKey } from "../../core";
import { isObject } from "../../core/adapters/client";
import { chatSettingsWork } from "../chatSettingsWork";
import { outcomeUnknown } from "../thread/actions";
import { failureCode,failureText,threadId } from "../thread/shared";

export type MetadataField="title"|"about";
const unicode=(value:string)=>!/[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/u.test(value);
const text=(value:unknown,max:number):value is string=>typeof value==="string"&&unicode(value)&&!value.includes("\0")&&new TextEncoder().encode(value).length<=max;
const token=(value:unknown):value is string=>text(value,4096)&&value.length>0;
const peerId=(value:unknown):value is string=>text(value,256)&&value.length>0&&!value.startsWith("local:");
export const groupMetadataText=(field:MetadataField,value:string)=>unicode(value)&&!value.includes("\0")&&(field==="title"?value.length>=1&&value.length<=128&&value.trim().length>0:value.length<=255);
export function validGroupMetadata(value:unknown,thread:ThreadKey):value is GroupMetadataView{
  if(!isObject(value)||Object.keys(value).length!==7||!isObject(value.thread)||Object.keys(value.thread).length!==3||!peerId(thread.accountId)||!peerId(thread.chatId)||thread.topicId!==null
    ||value.thread.accountId!==thread.accountId||value.thread.chatId!==thread.chatId||value.thread.topicId!==null
    ||!(value.context===null||token(value.context))||typeof value.canEditTitle!=="boolean"||typeof value.canEditAbout!=="boolean")return false;
  try{if(new TextEncoder().encode(JSON.stringify(value)).length>128*1024)return false;}catch{return false;}
  if(value.title===null||value.about===null||value.kind===null)return value.title===null&&value.about===null&&value.kind===null&&value.context===null&&!value.canEditTitle&&!value.canEditAbout;
  if(!text(value.title,32*1024)||!text(value.about,32*1024)||typeof value.kind!=="string"||!["basicGroup","supergroup","broadcast"].includes(value.kind))return false;
  return value.context===null?!value.canEditTitle&&!value.canEditAbout:value.canEditTitle||value.canEditAbout;
}
export function groupMetadataAccess(client:CoreClient,account:AccountSummary|null|undefined,plugin:PluginSummary|null|undefined,row:ChatSummary){
  const thread=row.thread;
  const live=thread.topicId===null&&peerId(thread.chatId)&&["group","supergroup","channel"].includes(row.kind)&&thread.accountId===account?.accountId
    &&account.enabled&&account.phase==="running"&&account.state==="connected"&&!account.reconnecting&&plugin?.pluginId===account.pluginId&&plugin.phase==="running";
  const has=(key:string)=>plugin?.capabilities?.[key]===true||isObject(plugin?.capabilities?.[key]);
  const read=!!live&&has("chat.get")&&typeof client.readGroupMetadata==="function",edit=read&&has("group.edit");
  return {read,title:edit&&typeof client.setGroupTitle==="function",about:edit&&typeof client.setGroupAbout==="function"};
}
export type MetadataAccess=ReturnType<typeof groupMetadataAccess>;
export type MetadataAction={field:MetadataField;value:string;newIntent:boolean};
export type MetadataReceipt={id:number;thread:ThreadKey;field:MetadataField;value:string;targetLabel:string;phase:"pending"|"acknowledged"|"refused"|"unknown";notice:string};
type Draft={title?:string;about?:string};
const ledgers=new WeakMap<CoreClient,ReturnType<typeof createLedger>>();
function createLedger(){
  const receipts:MetadataReceipt[]=[],drafts=new Map<string,Draft>(),listeners=new Set<()=>void>();let serial=0;
  const settled=(value:MetadataReceipt)=>value.phase==="acknowledged"||value.phase==="refused";
  return {receipts,drafts,listeners,notify:()=>listeners.forEach(listener=>listener()),capacityBlocked:()=>receipts.length>=64&&!receipts.some(settled),
    admit(receipt:Omit<MetadataReceipt,"id">){
      if(receipts.length>=64){const index=receipts.findIndex(settled);if(index<0)return null;receipts.splice(index,1);}
      const value={...receipt,id:++serial};receipts.push(value);return value;
    }};
}
export function groupMetadataLedger(client:CoreClient){let ledger=ledgers.get(client);if(!ledger){ledger=createLedger();ledgers.set(client,ledger);}return ledger;}
export function groupMetadataSession(client:CoreClient,thread:ThreadKey,targetLabel:string,access:()=>MetadataAccess){
  thread={...thread};
  const ledger=groupMetadataLedger(client),work=chatSettingsWork(client),key=threadId(thread),listeners=new Set<()=>void>();
  let view:GroupMetadataView|null=null,stale=true,reading=false,notice="",mounted=false,epoch=0,lifecycle=0,expires=0,timer:ReturnType<typeof setTimeout>|undefined;
  let stopView=()=>{},stopWork=()=>{};
  const changed=()=>listeners.forEach(listener=>listener());
  const currentReceipts=()=>ledger.receipts.filter(receipt=>threadId(receipt.thread)===key);
  const busy=()=>work.busy(thread.accountId)||ledger.receipts.some(receipt=>receipt.thread.accountId===thread.accountId&&receipt.phase==="pending");
  const unknown=(field:MetadataField)=>currentReceipts().some(receipt=>receipt.field===field&&receipt.phase==="unknown");
  function invalidate(lostIdentity=false){if(lostIdentity)++lifecycle;++epoch;stale=true;clearTimeout(timer);changed();}
  function canReview(field:MetadataField,value:string){return mounted&&access().read&&access()[field]&&!stale&&Date.now()<expires&&!!view?.context&&!busy()&&!ledger.capacityBlocked()
    &&view[field]!==null&&view[field]!==value&&(field==="title"?view.canEditTitle:view.canEditAbout)&&groupMetadataText(field,value);}
  return {activate(){if(mounted)return;mounted=true;++lifecycle;invalidate();
      stopView=work.watchView(accountId=>{if(accountId===thread.accountId)invalidate();});stopWork=work.subscribe(accountId=>{if(accountId===thread.accountId)changed();});ledger.listeners.add(changed);},
    subscribe(listener:()=>void){listeners.add(listener);return()=>{listeners.delete(listener);};},
    snapshot:()=>({view,stale:stale||Date.now()>=expires,busy:busy(),reading,notice,draft:ledger.drafts.get(key)??{},receipts:currentReceipts(),capacityBlocked:ledger.capacityBlocked()}),
    edit(field:MetadataField,value:string){if(busy())return;ledger.drafts.set(key,{...ledger.drafts.get(key),[field]:value});ledger.notify();},
    invalidate,unknown,canReview,
    canSubmit(action:MetadataAction){return canReview(action.field,action.value)&&(!unknown(action.field)||action.newIntent===true);},
    async read(){
      if(!mounted||!access().read||busy())return;
      invalidate();reading=true;notice="";expires=Date.now()+60_000;changed();
      // work.run revokes every sibling before dispatch, including this old view.
      let original=epoch;const identity=lifecycle;
      try{const result=await work.run(thread.accountId,()=>{original=epoch;return client.readGroupMetadata({thread});});
        if(!mounted||identity!==lifecycle||original!==epoch||!access().read)return;
        if(!validGroupMetadata(result,thread))throw {code:"internal"};view=structuredClone(result);stale=false;timer=setTimeout(()=>invalidate(),Math.max(0,expires-Date.now()));
      }catch(cause){if(mounted&&identity===lifecycle&&original===epoch)notice=failureText(cause);}finally{reading=false;changed();}
    },
    async perform(action:MetadataAction){
      if(!canReview(action.field,action.value)||unknown(action.field)&&!action.newIntent||!view?.context)return;
      const submitted={...action},context=view.context,identity=lifecycle;
      const receipt=ledger.admit({thread:structuredClone(thread),field:submitted.field,value:submitted.value,targetLabel,phase:"pending",notice:""});if(!receipt)return;
      ledger.notify();
      const current=()=>mounted&&identity===lifecycle&&access().read&&access()[submitted.field];
      try{const result=await work.run(thread.accountId,()=>submitted.field==="title"?client.setGroupTitle({thread,context,title:submitted.value}):client.setGroupAbout({thread,context,about:submitted.value}));
        if(result!==null||!current())throw {code:"unavailable",outcomeUnknown:true};
        receipt.phase="acknowledged";receipt.notice="Group change acknowledged and checked. Read again before another field action.";
      }catch(cause){receipt.phase=!current()||outcomeUnknown(cause)||failureCode(cause)===undefined||failureCode(cause)==="unavailable"?"unknown":"refused";
        receipt.notice=receipt.phase==="unknown"?"The group change may have completed. Read to inspect the current values. This earlier outcome remains unknown; another change requires a separate explicit review.":failureText(cause);
      }finally{ledger.notify();changed();}
    },
    dispose(){mounted=false;++lifecycle;invalidate();stopView();stopWork();ledger.listeners.delete(changed);listeners.clear();},
  };
}
