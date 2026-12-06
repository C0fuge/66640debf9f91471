import type { PinnedOrderItem,PinnedOrderReceipt,PinnedOrderView,PluginSummary } from "./index";
import { closed } from "./groupCreate";
const bytes=(v:string)=>new TextEncoder().encode(v).length;
export const pinnedText=(v:unknown):v is string=>typeof v==="string"&&v.length>0&&bytes(v)<=32768&&!/[\u0000-\u001f\u007f-\u009f\u061c\u200e\u200f\u202a-\u202e\u2066-\u2069\ud800-\udfff]/u.test(v);
export const pinnedAccount=(v:unknown):v is string=>pinnedText(v)&&bytes(v)<=256;
export const pinnedToken=(v:unknown):v is string=>typeof v==="string"&&/^[a-f0-9]{32}$/.test(v);
export const pinnedBounded=(v:unknown)=>{try{return bytes(JSON.stringify(v))<=128*1024;}catch{return false;}};
export function validPinnedItem(v:unknown):v is PinnedOrderItem {
 return closed(v,["itemId","label","kind"])&&pinnedToken(v.itemId)&&pinnedText(v.label)&&(v.kind==="user"||v.kind==="bot"||v.kind==="savedMessages"||v.kind==="basicGroup"||v.kind==="supergroup"||v.kind==="broadcast");
}
export function validPinnedView(v:unknown,accountId:string):v is PinnedOrderView {
 if(!closed(v,["accountId","accountLabel","folder","items","context","canReorder"])||v.accountId!==accountId||!pinnedAccount(v.accountId)||!pinnedText(v.accountLabel)||v.folder!=="inbox"||typeof v.canReorder!=="boolean"||!Array.isArray(v.items)||!pinnedBounded(v))return false;
 return v.canReorder?v.items.length>=2&&v.items.length<=64&&v.items.every(validPinnedItem)&&new Set(v.items.map(i=>i.itemId)).size===v.items.length&&pinnedToken(v.context):v.items.length===0&&v.context===null;
}
export function validPinnedReceipt(v:unknown,accountId?:string,attempt?:string):v is PinnedOrderReceipt {
 return closed(v,["accountId","attempt","status"])&&pinnedAccount(v.accountId)&&pinnedToken(v.attempt)&&(accountId===undefined||v.accountId===accountId)&&(attempt===undefined||v.attempt===attempt)&&(v.status==="pending"||v.status==="unknown"||v.status==="acknowledged");
}
export function pinnedSupported(plugin:PluginSummary|null|undefined){const cap=plugin?.capabilities?.["chat.reorder_pinned"];
 return plugin?.negotiatedApi?.major===1&&plugin.negotiatedApi.minor>=14&&plugin.capabilities?.["chat.reorder_pinned.preview"]===true&&closed(cap,["review_profile","folder","force"])&&cap.review_profile===1&&cap.folder==="inbox"&&cap.force===false;
}
export const pinnedMethods=["reviewPinnedOrder","discardPinnedOrder","reorderPinnedChats","pinnedOrderStatus"] as const;
export function validPinnedParams(name:typeof pinnedMethods[number],v:unknown){
 if(name==="pinnedOrderStatus")return closed(v,["attempt"])&&pinnedToken(v.attempt);
 if(name==="reviewPinnedOrder")return closed(v,["accountId"])&&pinnedAccount(v.accountId);
 return closed(v,name==="discardPinnedOrder"?["accountId","context"]:["accountId","context","itemIds"])&&pinnedAccount(v.accountId)&&pinnedToken(v.context)&&(name==="discardPinnedOrder"||Array.isArray(v.itemIds)&&v.itemIds.length>=2&&v.itemIds.length<=64&&v.itemIds.every(pinnedToken)&&new Set(v.itemIds).size===v.itemIds.length);
}
export const pinnedUnknown=()=>({code:"unavailable" as const,message:"The pinned order outcome is unknown. This attempt cannot be retried.",outcomeUnknown:true,retrySafe:false as const});
type Admission=(accountId:string|null,method:string)=>void;
const observers=new WeakMap<object,Set<Admission>>();
export function observePinnedAdmissions(owner:object,callback:Admission){let set=observers.get(owner);if(!set)observers.set(owner,set=new Set());set.add(callback);return()=>{set.delete(callback);};}
export function invalidatePinnedAuthority(owner:object,accountId:string|null,method:string){observers.get(owner)?.forEach(listener=>listener(accountId,method));}
