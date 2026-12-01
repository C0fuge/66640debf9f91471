import type { AccountSummary,ChatSummary,CoreClient,GroupSlowModeView,PluginSummary,ThreadKey } from "../../core";
import { isObject } from "../../core/adapters/client";
import { chatSettingsWork } from "../chatSettingsWork";
import { outcomeUnknown } from "../thread/actions";
import { failureCode,failureText,threadId } from "../thread/shared";
import { groupActionLedger,type GroupActionReceipt } from "./groupActionLedger";

const text=(value:unknown,max:number):value is string=>typeof value==="string"&&!value.includes("\0")&&!/[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/u.test(value)&&new TextEncoder().encode(value).length<=max;
const peerId=(value:unknown):value is string=>text(value,256)&&value.length>0&&!value.startsWith("local:");
const seconds=(value:unknown):value is number=>typeof value==="number"&&Number.isInteger(value)&&value>=0&&value<=2147483647;
// Recognition only. Selectors are populated exclusively from validated fresh
// choices captured from the advertised capability, never from this signature.
export function slowModeChoices(value:unknown):value is number[]{return Array.isArray(value)&&value.length===8&&new Set(value).size===8&&value.every(item=>seconds(item)&&[0,5,10,30,60,300,900,3600].includes(item));}
const sameChoices=(left:number[],right:number[])=>left.length===right.length&&left.every(value=>right.includes(value));
export function validGroupSlowMode(value:unknown,thread:ThreadKey):value is GroupSlowModeView{
  if(!isObject(value)||Object.keys(value).length!==6||!isObject(value.thread)||Object.keys(value.thread).length!==3||!peerId(thread.accountId)||!peerId(thread.chatId)||thread.topicId!==null
    ||value.thread.accountId!==thread.accountId||value.thread.chatId!==thread.chatId||value.thread.topicId!==null
    ||!(value.context===null||text(value.context,4096)&&value.context.length>0)||!(value.title===null||text(value.title,32*1024))
    ||!(value.seconds===null||seconds(value.seconds))||typeof value.canSet!=="boolean"||!Array.isArray(value.choices)||!(value.choices.length===0||slowModeChoices(value.choices)))return false;
  try{if(new TextEncoder().encode(JSON.stringify(value)).length>128*1024)return false;}catch{return false;}
  if(value.canSet)return value.context!==null&&value.title!==null&&value.seconds!==null&&value.choices.length===8;
  return value.context===null;
}
export function groupSlowModeAccess(client:CoreClient,account:AccountSummary|null|undefined,plugin:PluginSummary|null|undefined,row:ChatSummary){
  const thread=row.thread,live=thread.topicId===null&&peerId(thread.chatId)&&["group","supergroup"].includes(row.kind)&&thread.accountId===account?.accountId
    &&account.enabled&&account.phase==="running"&&account.state==="connected"&&!account.reconnecting&&plugin?.pluginId===account.pluginId&&plugin.phase==="running";
  const capability=plugin?.capabilities?.["group.slow_mode"],choices=isObject(capability)&&slowModeChoices(capability.choices)?[...capability.choices]:[];
  const read=!!live&&(plugin?.capabilities?.["chat.get"]===true||isObject(plugin?.capabilities?.["chat.get"]))&&typeof client.readGroupSlowMode==="function";
  return {read,set:read&&choices.length===8&&typeof client.setGroupSlowMode==="function",choices};
}
export type SlowModeAccess=ReturnType<typeof groupSlowModeAccess>;
export type SlowModeAction={seconds:number;targetTitle:string;newIntent:boolean};
type SlowReceipt=Extract<GroupActionReceipt,{field:"slowMode"}>;
export function groupSlowModeSession(client:CoreClient,thread:ThreadKey,access:()=>SlowModeAccess){
  thread={...thread};
  const ledger=groupActionLedger(client),work=chatSettingsWork(client),key=threadId(thread),listeners=new Set<()=>void>();
  let view:GroupSlowModeView|null=null,stale=true,reading=false,notice="",mounted=false,epoch=0,lifecycle=0,expires=0,timer:ReturnType<typeof setTimeout>|undefined;
  let stopView=()=>{},stopWork=()=>{};
  const changed=()=>listeners.forEach(listener=>listener());
  const currentReceipts=()=>ledger.receipts.filter((receipt):receipt is SlowReceipt=>receipt.field==="slowMode"&&threadId(receipt.thread)===key);
  const busy=()=>work.busy(thread.accountId)||ledger.receipts.some(receipt=>receipt.thread.accountId===thread.accountId&&receipt.phase==="pending");
  const unknown=()=>currentReceipts().some(receipt=>receipt.phase==="unknown");
  function invalidate(lostIdentity=false){if(lostIdentity)++lifecycle;++epoch;stale=true;clearTimeout(timer);changed();}
  function canReview(value:number){const allowed=access();return mounted&&allowed.read&&allowed.set&&!stale&&Date.now()<expires&&!!view?.context&&view.canSet&&view.title!==null&&view.seconds!==null
    &&sameChoices(view.choices,allowed.choices)&&view.choices.includes(value)&&seconds(value)&&value!==view.seconds&&!busy()&&!ledger.capacityBlocked();}
  return {activate(){if(mounted)return;mounted=true;++lifecycle;invalidate();
      stopView=work.watchView(accountId=>{if(accountId===thread.accountId)invalidate();});stopWork=work.subscribe(accountId=>{if(accountId===thread.accountId)changed();});ledger.listeners.add(changed);},
    subscribe(listener:()=>void){listeners.add(listener);return()=>{listeners.delete(listener);};},
    snapshot:()=>({view,stale:stale||Date.now()>=expires,busy:busy(),reading,notice,draft:ledger.drafts.get(key)?.slowMode,receipts:currentReceipts(),capacityBlocked:ledger.capacityBlocked()}),
    edit(value:number){if(busy()||!view?.choices.includes(value))return;ledger.drafts.set(key,{...ledger.drafts.get(key),slowMode:value});ledger.notify();},
    invalidate,unknown,canReview,
    canSubmit(action:SlowModeAction){return canReview(action.seconds)&&action.targetTitle===view?.title&&(!unknown()||action.newIntent===true);},
    async read(){
      if(!mounted||!access().read||busy())return;
      invalidate();reading=true;notice="";expires=Date.now()+60_000;changed();let original=epoch;const identity=lifecycle;
      try{const result=await work.run(thread.accountId,()=>{original=epoch;return client.readGroupSlowMode({thread});});
        if(!mounted||identity!==lifecycle||original!==epoch||!access().read)return;
        if(!validGroupSlowMode(result,thread)||result.canSet&&!sameChoices(result.choices,access().choices))throw {code:"internal"};
        view=structuredClone(result);stale=false;timer=setTimeout(()=>invalidate(),Math.max(0,expires-Date.now()));
      }catch(cause){if(mounted&&identity===lifecycle&&original===epoch)notice=failureText(cause);}finally{reading=false;changed();}
    },
    async perform(action:SlowModeAction){
      if(!this.canSubmit(action)||!view?.context)return;
      const submitted={...action},context=view.context,identity=lifecycle;
      const receipt=ledger.admit({thread:structuredClone(thread),field:"slowMode",seconds:submitted.seconds,targetLabel:submitted.targetTitle,phase:"pending",notice:""});if(!receipt)return;
      ledger.notify();const current=()=>mounted&&identity===lifecycle&&access().read&&access().set;
      try{const result=await work.run(thread.accountId,()=>client.setGroupSlowMode({thread,context,seconds:submitted.seconds}));
        if(result!==null||!current())throw {code:"unavailable",outcomeUnknown:true};
        receipt.phase="acknowledged";receipt.notice="Slow mode acknowledged and checked. Read again before another action.";
      }catch(cause){receipt.phase=!current()||outcomeUnknown(cause)||failureCode(cause)===undefined||failureCode(cause)==="unavailable"?"unknown":"refused";
        receipt.notice=receipt.phase==="unknown"?"Slow mode may have changed. Read to inspect the current interval. This earlier outcome remains unknown; another change requires a separate explicit review.":failureText(cause);
      }finally{ledger.notify();changed();}
    },
    dispose(){mounted=false;++lifecycle;invalidate();stopView();stopWork();ledger.listeners.delete(changed);listeners.clear();},
  };
}
