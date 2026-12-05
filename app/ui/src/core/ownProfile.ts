import type { OwnProfileChange,OwnProfileEditView,OwnProfileFields,OwnProfileReceipt,OwnProfileReview,PluginSummary } from "./index";
const object=(value:unknown):value is Record<string,unknown>=>value!==null&&typeof value==="object"&&!Array.isArray(value);
const closed=(value:unknown,keys:readonly string[]):value is Record<string,unknown>=>object(value)&&Object.keys(value).length===keys.length&&keys.every(key=>Object.hasOwn(value,key));
export const ownProfileToken=(value:unknown):value is string=>typeof value==="string"&&/^[a-f0-9]{32}$/.test(value);
export const ownProfileUser=(value:unknown):value is string=>typeof value==="string"&&/^[1-9]\d{0,18}$/.test(value)&&BigInt(value)<=9223372036854775807n;
const unicode=(value:string)=>!/[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/u.test(value);
const text=(value:unknown,limit=32768):value is string=>typeof value==="string"&&unicode(value)&&!value.includes("\0")&&new TextEncoder().encode(value).length<=limit;
const account=(value:unknown):value is string=>text(value,256)&&value.length>0;
const bounded=(value:unknown)=>{try{return new TextEncoder().encode(JSON.stringify(value)).length<=131072;}catch{return false;}};
export const ownProfileFields=["firstName","lastName","bio"] as const;
export function validOwnProfileFields(value:unknown):value is OwnProfileFields{return closed(value,ownProfileFields)&&ownProfileFields.every(key=>text(value[key]))&&!!(value.firstName as string).trim();}
export function validOwnProfileChange(value:unknown):value is OwnProfileChange{
  return closed(value,ownProfileFields)&&ownProfileFields.every(key=>{const intent=value[key];
    return closed(intent,["kind"])&&(intent.kind==="preserve"||key!=="firstName"&&intent.kind==="clear")
      ||closed(intent,["kind","value"])&&intent.kind==="set"&&text(intent.value)&&intent.value.length>0&&intent.value.length<=(key==="bio"?70:64)&&(key!=="firstName"||!!intent.value.trim());
  });
}
export const preserveOwnProfile=():OwnProfileChange=>({firstName:{kind:"preserve"},lastName:{kind:"preserve"},bio:{kind:"preserve"}});
export function ownProfileAfter(before:OwnProfileFields,change:OwnProfileChange):OwnProfileFields{return Object.fromEntries(ownProfileFields.map(key=>[key,change[key].kind==="preserve"?before[key]:change[key].kind==="clear"?"":(change[key] as {kind:"set";value:string}).value])) as unknown as OwnProfileFields;}
export function ownProfileChanges(before:OwnProfileFields,after:OwnProfileFields){return ownProfileFields.filter(key=>before[key]!==after[key]);}
export function ownProfileSupported(plugin:PluginSummary|null|undefined){const cap=plugin?.capabilities?.["profile.edit"];
  return plugin?.phase==="running"&&plugin.capabilities?.profile===true&&plugin.negotiatedApi?.major===1&&plugin.negotiatedApi.minor>=12&&closed(cap,["review_profile","fields"])&&cap.review_profile===1&&Array.isArray(cap.fields)&&JSON.stringify(cap.fields)==='["first_name","last_name","bio"]';
}
export type OwnProfileMethod="readOwnProfileEdit"|"reviewOwnProfileUpdate"|"updateOwnProfile"|"ownProfileUpdateStatus"|"discardOwnProfileUpdate";
export const ownProfileMethods:readonly string[]=["readOwnProfileEdit","reviewOwnProfileUpdate","updateOwnProfile","ownProfileUpdateStatus","discardOwnProfileUpdate"];
export function validOwnProfileParams(method:OwnProfileMethod,value:unknown){
  if(method==="readOwnProfileEdit")return closed(value,["accountId"])&&account(value.accountId);
  if(method==="ownProfileUpdateStatus")return closed(value,["attempt"])&&ownProfileToken(value.attempt);
  if(!closed(value,method==="reviewOwnProfileUpdate"?["accountId","context","change"]:["accountId","context"])||!account(value.accountId)||!ownProfileToken(value.context))return false;
  return method!=="reviewOwnProfileUpdate"||validOwnProfileChange(value.change);
}
export function validOwnProfileEdit(value:unknown,accountId:string):value is OwnProfileEditView{
  if(!closed(value,["accountId","userId","accountLabel","profile","context","canEdit"])||value.accountId!==accountId||!text(value.accountLabel)||!bounded(value)||typeof value.canEdit!=="boolean")return false;
  if(value.canEdit)return ownProfileUser(value.userId)&&ownProfileToken(value.context)&&validOwnProfileFields(value.profile);
  return value.context===null&&(value.userId===null||ownProfileUser(value.userId))&&(value.profile===null||validOwnProfileFields(value.profile));
}
export function validOwnProfileReview(value:unknown,accountId:string,userId?:string):value is OwnProfileReview{
  if(!closed(value,["accountId","userId","accountLabel","before","after","changedFields","context"])||value.accountId!==accountId||!ownProfileUser(value.userId)||userId!==undefined&&value.userId!==userId||!text(value.accountLabel)||!validOwnProfileFields(value.before)||!validOwnProfileFields(value.after)||!ownProfileToken(value.context)||!bounded(value))return false;
  const changes=ownProfileChanges(value.before,value.after);return changes.length>0&&JSON.stringify(changes)===JSON.stringify(value.changedFields);
}
export function validOwnProfileReceipt(value:unknown,accountId?:string,userId?:string,attempt?:string):value is OwnProfileReceipt{
  return closed(value,["attempt","accountId","userId","status"])&&ownProfileToken(value.attempt)&&account(value.accountId)&&ownProfileUser(value.userId)&&(accountId===undefined||value.accountId===accountId)&&(userId===undefined||value.userId===userId)&&(attempt===undefined||value.attempt===attempt)&&["pending","acknowledged","refused","unknown"].includes(value.status as string);
}
export const ownProfileUnknown=()=>({code:"unavailable" as const,message:"The profile change outcome is unknown. This attempt cannot be retried.",outcomeUnknown:true,retrySafe:false as const});
