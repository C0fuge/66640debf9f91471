import type { AccountSignOutReceipt,AccountSignOutView,PluginSummary } from "./index";
import { closed } from "./groupCreate";
import { pinnedAccount,pinnedBounded,pinnedText,pinnedToken } from "./pinnedOrder";
export const accountSignOutMethods=["reviewAccountSignOut","discardAccountSignOut","signOutAccount","accountSignOutStatus"] as const;
export type AccountSignOutMethod=typeof accountSignOutMethods[number];
const userLabel=(v:unknown):v is string=>pinnedText(v)&&v.trim().length>0&&new TextEncoder().encode(v).length<=4096;
export function validAccountSignOutView(v:unknown,accountId:string):v is AccountSignOutView {
 if(!closed(v,["accountId","accountLabel","userLabel","context","canSignOut"])||v.accountId!==accountId||!pinnedAccount(v.accountId)||!pinnedText(v.accountLabel)||!v.accountLabel.trim()||typeof v.canSignOut!=="boolean"||!pinnedBounded(v))return false;
 return v.canSignOut?userLabel(v.userLabel)&&pinnedToken(v.context):v.userLabel===null&&v.context===null;
}
export function validAccountSignOutReceipt(v:unknown,accountId?:string,attempt?:string):v is AccountSignOutReceipt {
 return closed(v,["accountId","attempt","status"])&&pinnedAccount(v.accountId)&&pinnedToken(v.attempt)&&(accountId===undefined||v.accountId===accountId)&&(attempt===undefined||v.attempt===attempt)&&(v.status==="pending"||v.status==="acknowledged"||v.status==="unknown");
}
export function validAccountSignOutParams(name:AccountSignOutMethod,v:unknown){
 if(name==="accountSignOutStatus")return closed(v,["attempt"])&&pinnedToken(v.attempt);
 if(name==="reviewAccountSignOut")return closed(v,["accountId"])&&pinnedAccount(v.accountId);
 return closed(v,["accountId","context"])&&pinnedAccount(v.accountId)&&pinnedToken(v.context);
}
export function accountSignOutSupported(plugin:PluginSummary|null|undefined){const cap=plugin?.capabilities?.sign_out;
 return plugin?.phase==="running"&&plugin.negotiatedApi?.major===1&&Number.isSafeInteger(plugin.negotiatedApi.minor)&&plugin.negotiatedApi.minor>=16&&plugin.capabilities?.["sign_out.preview"]===true&&closed(cap,["review_profile","scope","local_suspend","future_auth_token"])&&cap.review_profile===1&&cap.scope==="current_authorization"&&cap.local_suspend==="disable_cleanup_on_ack"&&cap.future_auth_token==="discard";
}
export const accountSignOutUnknown=()=>({code:"unavailable" as const,message:"Sign-out completion could not be confirmed. This attempt cannot be retried; local cleanup may be incomplete.",outcomeUnknown:true,retrySafe:false as const});
type Admission=(accountId:string|null,method:string)=>void;
const observers=new WeakMap<object,Set<Admission>>();
export function observeAccountSignOutAdmissions(owner:object,callback:Admission){let set=observers.get(owner);if(!set)observers.set(owner,set=new Set());set.add(callback);return()=>{set.delete(callback);};}
export function invalidateAccountSignOutAuthority(owner:object,accountId:string|null,method:string){observers.get(owner)?.forEach(listener=>listener(accountId,method));}
