import type { FolderReferenceCounts,FolderRuleChanges,FolderRuleKind,FolderRules,FolderRulesReceipt,FolderRulesView,FolderSummary,PluginSummary } from "./index";
import { closed } from "./groupCreate";
import { pinnedAccount,pinnedBounded,pinnedText,pinnedToken } from "./pinnedOrder";
export const folderRuleKinds=["contacts","non_contacts","groups","channels","bots"] as const;
export const folderRuleKeys=["includeKinds","excludeMuted","excludeRead","excludeArchived"] as const;
export const folderRulesMethods=["reviewFolderRules","discardFolderRules","setChatFolderRules","folderRulesStatus"] as const;
export type FolderRulesMethod=typeof folderRulesMethods[number];
export const folderRuleId=(v:unknown):v is string=>typeof v==="string"&&/^[1-9][0-9]{0,9}$/.test(v)&&Number(v)>=2&&Number(v)<=2147483647;
export function validFolderKinds(v:unknown):v is FolderRuleKind[]{return Array.isArray(v)&&v.length<=5&&v.every((kind,index)=>typeof kind==="string"&&folderRuleKinds.includes(kind as FolderRuleKind)&&(index===0||folderRuleKinds.indexOf(v[index-1])<folderRuleKinds.indexOf(kind as FolderRuleKind)));}
export function validFolderRules(v:unknown):v is FolderRules{return closed(v,[...folderRuleKeys])&&validFolderKinds(v.includeKinds)&&typeof v.excludeMuted==="boolean"&&typeof v.excludeRead==="boolean"&&typeof v.excludeArchived==="boolean";}
export function validFolderCounts(v:unknown):v is FolderReferenceCounts{return closed(v,["included","pinned","excluded"])&&[v.included,v.pinned,v.excluded].every(n=>typeof n==="number"&&Number.isInteger(n)&&n>=0&&n<=4096);}
export function supportedFolderExpression(r:FolderRules,c:FolderReferenceCounts){return !(r.includeKinds.length===0&&c.included+c.pinned===0)&&!(r.includeKinds.length===5&&r.excludeArchived&&!r.excludeMuted&&!r.excludeRead&&c.included+c.pinned+c.excluded===0);}
export function validFolderChanges(v:unknown):v is FolderRuleChanges{
 if(v===null||typeof v!=="object"||Array.isArray(v))return false;
 const keys=Object.keys(v),record=v as Record<string,unknown>;
 return keys.length>=1&&keys.length<=4&&keys.every(key=>folderRuleKeys.includes(key as typeof folderRuleKeys[number])&&(key==="includeKinds"?validFolderKinds(record[key]):typeof record[key]==="boolean"));
}
export function folderRuleChanges(before:FolderRules,after:FolderRules):FolderRuleChanges {const changes:FolderRuleChanges={};if(JSON.stringify(before.includeKinds)!==JSON.stringify(after.includeKinds))changes.includeKinds=[...after.includeKinds];for(const key of ["excludeMuted","excludeRead","excludeArchived"] as const)if(before[key]!==after[key])changes[key]=after[key];return changes;}
export function validFolderRulesView(v:unknown,accountId:string,folderId:string):v is FolderRulesView{
 if(!closed(v,["accountId","accountLabel","folderId","folderTitle","rules","referenceCounts","context","canEdit"])||v.accountId!==accountId||!pinnedAccount(v.accountId)||v.folderId!==folderId||!folderRuleId(v.folderId)||!pinnedText(v.accountLabel)||typeof v.canEdit!=="boolean"||!pinnedBounded(v))return false;
 return v.canEdit?pinnedText(v.folderTitle)&&new TextEncoder().encode(v.folderTitle).length<=4096&&pinnedToken(v.context)&&validFolderRules(v.rules)&&validFolderCounts(v.referenceCounts)&&supportedFolderExpression(v.rules,v.referenceCounts):v.folderTitle===null&&v.rules===null&&v.referenceCounts===null&&v.context===null;
}
export function validFolderRulesReceipt(v:unknown,accountId?:string,attempt?:string):v is FolderRulesReceipt{return closed(v,["accountId","attempt","status"])&&pinnedAccount(v.accountId)&&pinnedToken(v.attempt)&&(accountId===undefined||v.accountId===accountId)&&(attempt===undefined||v.attempt===attempt)&&(v.status==="pending"||v.status==="unknown"||v.status==="acknowledged");}
export function validFolderRulesParams(name:FolderRulesMethod,v:unknown){
 if(name==="folderRulesStatus")return closed(v,["attempt"])&&pinnedToken(v.attempt);
 if(name==="reviewFolderRules")return closed(v,["accountId","folderId"])&&pinnedAccount(v.accountId)&&folderRuleId(v.folderId);
 return closed(v,name==="discardFolderRules"?["accountId","context"]:["accountId","context","changes"])&&pinnedAccount(v.accountId)&&pinnedToken(v.context)&&(name==="discardFolderRules"||validFolderChanges(v.changes));
}
export function folderRulesSupported(plugin:PluginSummary|null|undefined){const cap=plugin?.capabilities?.["folders.rules"];return plugin?.phase==="running"&&plugin.negotiatedApi?.major===1&&plugin.negotiatedApi.minor>=15&&plugin.capabilities?.folders===true&&plugin.capabilities?.["folders.matching"]===true&&plugin.capabilities?.["folders.rules.preview"]===true&&closed(cap,["review_profile","fields"])&&cap.review_profile===1&&Array.isArray(cap.fields)&&JSON.stringify(cap.fields)===JSON.stringify(["include_kinds","exclude_muted","exclude_read","exclude_archived"]);}
export const folderRuleCandidate=(f:FolderSummary)=>f.kind==="custom"&&f.matching==="telegram"&&f.isShared===false&&folderRuleId(f.folderId);
export const folderRulesUnknown=()=>({code:"unavailable" as const,message:"The folder rules outcome is unknown. This attempt cannot be retried.",outcomeUnknown:true,retrySafe:false as const});
type Admission=(accountId:string|null,method:string)=>void;
const observers=new WeakMap<object,Set<Admission>>();
export function observeFolderRulesAdmissions(owner:object,callback:Admission){let set=observers.get(owner);if(!set)observers.set(owner,set=new Set());set.add(callback);return()=>{set.delete(callback);};}
export function invalidateFolderRulesAuthority(owner:object,accountId:string|null,method:string){observers.get(owner)?.forEach(listener=>listener(accountId,method));}
