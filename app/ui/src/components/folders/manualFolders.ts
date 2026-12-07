import { observeFolderRulesAdmissions,validFolderKinds } from "../../core/folderRules";
import type { AccountSummary,CoreClient,FolderManagementView,MaxFolderRules,PluginSummary } from "../../core";
import { isObject } from "../../core/adapters/client";
import { outcomeUnknown } from "../thread/actions";
import { failureCode,failureText } from "../thread/shared";
import { folderContext,folderQuery,folderWork,invalidateNativeFolderView,watchNativeFolderView } from "./folderReads";

const bytes=(value:string)=>new TextEncoder().encode(value).length;
const unicode=(value:string)=>!/[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/u.test(value);
const text=(value:unknown,max:number):value is string=>typeof value==="string"&&unicode(value)&&bytes(value)<=max;
const id=(value:unknown):value is string=>text(value,4096)&&value.length>0;
const keys=(value:Record<string,unknown>,count:number)=>Object.keys(value).length===count;
const title=(value:unknown)=>value===null||text(value,256*1024);
export const manualFolderTitle=(value:string)=>value.length<=12&&value.trim().length>0&&unicode(value);
export function validMaxFolderRules(value:unknown):value is MaxFolderRules {
  return isObject(value)&&keys(value,3)&&validFolderKinds(value.includeKinds)
    &&typeof value.excludeMuted==="boolean"&&typeof value.excludeRead==="boolean";
}
function sameMaxFolderRules(left:MaxFolderRules,right:MaxFolderRules){
  return left.excludeMuted===right.excludeMuted&&left.excludeRead===right.excludeRead
    &&left.includeKinds.length===right.includeKinds.length&&left.includeKinds.every((kind,index)=>kind===right.includeKinds[index]);
}
export function validFolderManagement(value:unknown,accountId:string,query:string):value is FolderManagementView{
  if(!isObject(value)||!keys(value,Object.hasOwn(value,"maxRuleFolders")?8:7)||value.accountId!==accountId||value.query!==query||!folderQuery(query)
    ||!(value.context===null||folderContext(value.context))||typeof value.canCreate!=="boolean"||typeof value.choicesTruncated!=="boolean"
    ||!Array.isArray(value.manualFolders)||value.manualFolders.length>128||!Array.isArray(value.choices)||value.choices.length>200)return false;
  try{if(bytes(JSON.stringify(value))>256*1024)return false;}catch{return false;}
  if(Object.hasOwn(value,"maxRuleFolders")){
    const seen=new Set<string>();
    if(!Array.isArray(value.maxRuleFolders)||value.maxRuleFolders.length>128||!value.maxRuleFolders.every(folder=>{
      if(!isObject(folder)||!keys(folder,3)||!id(folder.folderId)||seen.has(folder.folderId)||!text(folder.title,4096)||!validMaxFolderRules(folder.rules))return false;
      seen.add(folder.folderId);return true;
    }))return false;
  }
  const folders=new Set<string>(),choices=new Set<string>();let members=0;
  return value.manualFolders.every(folder=>{
    if(!isObject(folder)||!keys(folder,6)||!id(folder.folderId)||["0","1"].includes(folder.folderId)||folders.has(folder.folderId)||!text(folder.title,4096)
      ||![folder.canRename,folder.canDelete,folder.canSetChats].every(flag=>typeof flag==="boolean")||!Array.isArray(folder.members)||folder.members.length>4096)return false;
    folders.add(folder.folderId);members+=folder.members.length;if(members>16384)return false;
    const ids=new Set<string>();return folder.members.every(member=>{
      if(!isObject(member)||!keys(member,4)||!id(member.memberId)||ids.has(member.memberId)||!title(member.title)
        ||typeof member.pinned!=="boolean"||typeof member.excluded!=="boolean"||member.pinned&&member.excluded)return false;
      ids.add(member.memberId);return true;
    });
  })&&value.choices.every(choice=>{
    if(!isObject(choice)||!keys(choice,3)||!id(choice.choiceId)||choices.has(choice.choiceId)||!title(choice.title)||!text(choice.kind,256)||!choice.kind)return false;
    choices.add(choice.choiceId);return true;
  });
}
export function manualFolderAccess(client:CoreClient,account:AccountSummary|null|undefined,plugin:PluginSummary|null|undefined){
  const has=(key:string)=>plugin?.capabilities?.[key]===true||isObject(plugin?.capabilities?.[key]);
  const api=plugin?.negotiatedApi;
  const live=account?.enabled===true&&account.phase==="running"&&account.state==="connected"&&!account.reconnecting&&plugin?.phase==="running"&&plugin.pluginId===account.pluginId
    &&api?.major===1&&Number.isSafeInteger(api.minor)&&api.minor>=3&&has("folders")&&has("folders.matching");
  const manage=live&&has("folders.manage"),edit=live&&has("folders.edit");
  const rules=live&&account?.pluginId==="max"&&plugin?.capabilities?.["folders.rules"]===true&&typeof client.setMaxChatFolderRules==="function";
  return {read:live&&(manage||edit||rules)&&typeof client.readFolderManagement==="function",
    create:manage&&typeof client.createChatFolder==="function",rename:manage&&typeof client.renameChatFolder==="function",
    delete:manage&&typeof client.deleteChatFolder==="function",delta:edit&&typeof client.setChatFolderChats==="function",...(rules?{rules}:{})};
}
export type ManualFolderAccess=ReturnType<typeof manualFolderAccess>;
export type FolderAction={kind:"create";title:string;chatChoiceIds:string[]}|{kind:"rename";folderId:string;title:string}
  |{kind:"delete";folderId:string}|{kind:"delta";folderId:string;addChoiceIds:string[];removeMemberIds:string[]}
  |{kind:"rules";folderId:string;rules:MaxFolderRules};
export type FolderReceipt={kind:FolderAction["kind"];target:string|null;title:string;phase:"pending"|"acknowledged"|"unknown"|"refused";notice:string};
const ledgers=new WeakMap<CoreClient,Map<string,ReturnType<typeof ledger>>>();
function ledger(){
  const receipts=new Map<string,FolderReceipt>(),listeners=new Set<()=>void>();
  const settled=(receipt:FolderReceipt)=>receipt.phase==="acknowledged"||receipt.phase==="refused";
  const canRecord=(key:string)=>{const current=receipts.get(key);return current?settled(current):receipts.size<64||[...receipts.values()].some(settled);};
  return {receipts,listeners,canRecord,capacityBlocked:()=>receipts.size>=64&&![...receipts.values()].some(settled),
    record(key:string,receipt:FolderReceipt){
      if(!canRecord(key))return false;
      if(!receipts.has(key)&&receipts.size>=64){const oldest=[...receipts].find(([,value])=>settled(value));if(oldest)receipts.delete(oldest[0]);}
      receipts.set(key,receipt);return true;
    },changed:()=>listeners.forEach(listener=>listener())};
}
export function folderMutationLedger(client:CoreClient,accountId:string){
  let accounts=ledgers.get(client);if(!accounts){accounts=new Map();ledgers.set(client,accounts);}
  let state=accounts.get(accountId);if(!state){state=ledger();accounts.set(accountId,state);}return state;
}
const targetKey=(action:FolderAction)=>action.kind==="create"?"create":JSON.stringify(["folder",action.folderId]);
const unique=(values:string[])=>new Set(values).size===values.length;
export function permittedFolderAction(view:FolderManagementView|null,action:FolderAction,access:ManualFolderAccess){
  if(!view||!folderContext(view.context)||!access.read||!access[action.kind])return false;
  const choice=(values:string[])=>values.length<=128&&unique(values)&&values.every(id=>view.choices.some(choice=>choice.choiceId===id));
  if(action.kind==="create")return view.canCreate&&manualFolderTitle(action.title)&&action.chatChoiceIds.length>0&&choice(action.chatChoiceIds);
  if(action.kind==="rules"){
    const folder=view.maxRuleFolders?.find(folder=>folder.folderId===action.folderId);
    return !!folder&&validMaxFolderRules(action.rules)&&!sameMaxFolderRules(folder.rules,action.rules);
  }
  const folder=view.manualFolders.find(folder=>folder.folderId===action.folderId);if(!folder)return false;
  if(action.kind==="rename")return folder.canRename&&manualFolderTitle(action.title)&&action.title!==folder.title;
  if(action.kind==="delete")return folder.canDelete;
  const remove=action.removeMemberIds;
  return folder.canSetChats&&choice(action.addChoiceIds)&&remove.length<=128&&unique(remove)&&action.addChoiceIds.length+remove.length>0
    &&remove.every(id=>!action.addChoiceIds.includes(id)&&folder.members.some(member=>member.memberId===id&&!member.excluded))
    &&folder.members.filter(member=>!member.excluded).length-remove.length+action.addChoiceIds.length>0;
}
// Views belong to one panel. Actual attempts belong to the client/account and
// survive panel replacement; a later read cannot turn an unknown into success.
export function manualFolderSession(client:CoreClient,accountId:string,access:()=>ManualFolderAccess){
  const mutations=folderMutationLedger(client,accountId),work=folderWork(client),listeners=new Set<()=>void>();
  let view:FolderManagementView|null=null,stale=true,readBusy=false,notice="",epoch=0,lifecycle=0,disposed=true,expires=0;
  let expiry:ReturnType<typeof setTimeout>|undefined;
  let ownRuleNotices=0,admitting:string|null=null,stopRules=()=>{};
  const ruleNotices=typeof client.reviewFolderRules==="function";
  function call<T>(method:string,action:()=>Promise<T>){if(ruleNotices){if(ownRuleNotices>=64)throw {code:"conflict"};++ownRuleNotices;}admitting=method;try{return action();}finally{admitting=null;}}
  const changed=()=>listeners.forEach(listener=>listener());
  const invalidate=()=>{++epoch;stale=true;clearTimeout(expiry);changed();};
  let stopNative=()=>{},stopWork=()=>{};
  function ready(){return !disposed&&access().read;}
  function busy(){return work.busy(accountId,"refresh")||[...mutations.receipts.values()].some(receipt=>receipt.phase==="pending");}
  function blocked(action:FolderAction){const receipt=mutations.receipts.get(targetKey(action));return receipt?.phase==="pending"||receipt?.phase==="unknown";}
  function eligible(action:FolderAction){return ready()&&!stale&&Date.now()<expires&&!busy()&&!blocked(action)&&mutations.canRecord(targetKey(action))&&permittedFolderAction(view,action,access());}
  return {activate(){if(!disposed)return;disposed=false;++lifecycle;invalidate();
      if(ruleNotices)stopRules=observeFolderRulesAdmissions(client.reviewFolderRules,(id,method)=>{if((id===null||id===accountId)&&method!==admitting)invalidate();});
      stopNative=watchNativeFolderView(client,accountId,invalidate);stopWork=work.subscribe(id=>{if(id===accountId)changed();});mutations.listeners.add(changed);},
    subscribe(listener:()=>void){listeners.add(listener);return()=>{listeners.delete(listener);};},
    snapshot:()=>({view,stale:stale||Date.now()>=expires,busy:busy(),readBusy,notice,capacityBlocked:mutations.capacityBlocked(),receipts:[...mutations.receipts.values()]}),
    invalidate(lostIdentity=false){if(lostIdentity){++lifecycle;ownRuleNotices=0;}invalidate();},
    folderRulesNotice(){if(ownRuleNotices>0){--ownRuleNotices;return;}invalidate();},
    eligible,
    async read(query:string){
      if(!ready()||busy()||!folderQuery(query))return;
      invalidateNativeFolderView(client,accountId);const original=++epoch,identity=lifecycle;readBusy=true;notice="";expires=Date.now()+60_000;changed();
      const current=()=>ready()&&original===epoch&&identity===lifecycle;
      try{const result=await work.run(accountId,"refresh",current,()=>call("readFolderManagement",()=>client.readFolderManagement({accountId,query})));
        if(result===null||!current())return;if(!validFolderManagement(result,accountId,query))throw {code:"internal"};
        view=structuredClone(result);stale=false;expiry=setTimeout(invalidate,Math.max(0,expires-Date.now()));notice=result.context===null?"Manual folder context unavailable. Read again before editing.":"";
      }catch(cause){if(current())notice=failureText(cause);}finally{readBusy=false;changed();}
    },
    async perform(action:FolderAction){
      if(!eligible(action)||!view?.context)return;
      const submitted=structuredClone(action),context=view.context,identity=lifecycle;
      const folder=action.kind==="create"?null:(action.kind==="rules"?view.maxRuleFolders:view.manualFolders)?.find(folder=>folder.folderId===action.folderId);
      const receipt:FolderReceipt={kind:action.kind,target:action.kind==="create"?null:action.folderId,title:action.kind==="create"?action.title:folder!.title,phase:"pending",notice:""};
      if(!mutations.record(targetKey(action),receipt))return;invalidateNativeFolderView(client,accountId);mutations.changed();
      const current=()=>!disposed&&identity===lifecycle&&access().read;
      const method=submitted.kind==="create"?"createChatFolder":submitted.kind==="rename"?"renameChatFolder":submitted.kind==="delete"?"deleteChatFolder":submitted.kind==="rules"?"setMaxChatFolderRules":"setChatFolderChats";
      try{const result=await work.run(accountId,"refresh",()=>true,()=>call(method,async()=>({value:submitted.kind==="create"?await client.createChatFolder({accountId,context,title:submitted.title,chatChoiceIds:submitted.chatChoiceIds})
          :submitted.kind==="rename"?await client.renameChatFolder({accountId,context,folderId:submitted.folderId,title:submitted.title})
          :submitted.kind==="delete"?await client.deleteChatFolder({accountId,context,folderId:submitted.folderId})
          :submitted.kind==="rules"?await client.setMaxChatFolderRules?.({accountId,context,folderId:submitted.folderId,rules:submitted.rules})
          :await client.setChatFolderChats({accountId,context,folderId:submitted.folderId,addChoiceIds:submitted.addChoiceIds,removeMemberIds:submitted.removeMemberIds})})));
        if(result===null||result.value!==null||!current())throw {code:"unavailable",outcomeUnknown:true};
        receipt.phase="acknowledged";receipt.notice="Folder action acknowledged. Explicitly refresh folder definitions for the list, and read a new management view before editing.";
      }catch(cause){receipt.phase=!current()||outcomeUnknown(cause)||failureCode(cause)===undefined||failureCode(cause)==="unavailable"?"unknown":"refused";
        receipt.notice=receipt.phase==="unknown"?"The folder action may have completed. Check the messenger. This attempt cannot be retried; a new view does not resolve it.":failureText(cause);
      }finally{mutations.changed();changed();}
    },
    dispose(){disposed=true;++lifecycle;ownRuleNotices=0;invalidate();stopRules();stopNative();stopWork();mutations.listeners.delete(changed);listeners.clear();},
  };
}
