import type { CoreChange,CoreRequest,OwnProfileChange,OwnProfileEditView,OwnProfileFields,OwnProfileReceipt,OwnProfileReview,PluginSummary } from "../../src/core";
import { ownProfileAfter,ownProfileChanges,validOwnProfileChange } from "../../src/core/ownProfile";
export function ownProfileFixture(plugin:PluginSummary,listeners:Set<(event:CoreChange)=>void>,revokePhotos:(accountId:string,userId:string)=>void){
  let enabled=false,serial=0,next:"normal"|"holdRead"|"holdReview"|"holdFinal"|"unknown"|"refused"|"lost"|"malformed"="normal",release:(()=>void)|undefined;
  let originalProfile:NonNullable<PluginSummary["capabilities"]>[string]|undefined;
  let originalApi:PluginSummary["negotiatedApi"],originalCapability:NonNullable<PluginSummary["capabilities"]>[string]|undefined;
  const calls:CoreRequest[]=[],discarded:string[]=[],tokens=new Map<string,OwnProfileEditView|OwnProfileReview>(),receipts=new Map<string,OwnProfileReceipt>();
  const fields:OwnProfileFields={firstName:"Literal <own> & 😀",lastName:"Original surname",bio:"Original bio"};
  const token=()=> (++serial+0x800000).toString(16).padStart(32,"0");
  function invalidate(accountId:string){revokePhotos(accountId,"100");listeners.forEach(listener=>listener({kind:"profileInvalidated",accountId,userId:"100"}));}
  async function hold(mode:typeof next){if(mode==="holdRead"||mode==="holdReview"||mode==="holdFinal")await new Promise<void>(resolve=>{release=resolve;});}
  return {
    calls:()=>calls,discarded:()=>discarded,held:()=>release!==undefined,next(mode:typeof next){next=mode;},release(){release?.();release=undefined;},
    enable(value:boolean){if(value&&!enabled){originalProfile=plugin.capabilities?.profile;originalApi=plugin.negotiatedApi;originalCapability=plugin.capabilities?.["profile.edit"];}enabled=value;tokens.clear();
      if(value){plugin.negotiatedApi={major:1,minor:12};plugin.capabilities={...plugin.capabilities,profile:true,"profile.edit":{review_profile:1,fields:["first_name","last_name","bio"]}};}
      else{plugin.negotiatedApi=originalApi;if(originalProfile===undefined)delete plugin.capabilities!.profile;else plugin.capabilities!.profile=originalProfile;if(originalCapability===undefined)delete plugin.capabilities!["profile.edit"];else plugin.capabilities!["profile.edit"]=originalCapability;}
      listeners.forEach(listener=>listener({kind:"inventory"}));},
    invalidate,
    async read(params:{accountId:string}):Promise<OwnProfileEditView>{calls.push({method:"readOwnProfileEdit",params});if(!enabled)throw {code:"unsupported"};
      const mode=next;next="normal";const value:OwnProfileEditView={...params,userId:"100",accountLabel:"Original <account> & длинное имя ".repeat(4),profile:{...fields},context:token(),canEdit:true};tokens.set(value.context!,value);invalidate(params.accountId);await hold(mode);return structuredClone(value);},
    async review(params:{accountId:string;context:string;change:OwnProfileChange}):Promise<OwnProfileReview>{calls.push({method:"reviewOwnProfileUpdate",params:structuredClone(params)});const source=tokens.get(params.context);tokens.delete(params.context);
      if(!source||!("profile" in source)||!source.profile||source.accountId!==params.accountId||!validOwnProfileChange(params.change))throw {code:"conflict"};
      const before=source.profile,after=ownProfileAfter(before,params.change),changedFields=ownProfileChanges(before,after);if(!changedFields.length)throw {code:"conflict"};
      const value:OwnProfileReview={accountId:params.accountId,userId:"100",accountLabel:source.accountLabel,before,after,changedFields,context:token()};tokens.set(value.context,value);const mode=next;next="normal";invalidate(params.accountId);await hold(mode);return structuredClone(value);},
    async update(params:{accountId:string;context:string}):Promise<OwnProfileReceipt>{calls.push({method:"updateOwnProfile",params:{...params}});const source=tokens.get(params.context);tokens.delete(params.context);if(!source||!("after" in source)||source.accountId!==params.accountId)throw {code:"conflict"};
      const mode=next;next="normal";const value:OwnProfileReceipt={attempt:token(),accountId:params.accountId,userId:"100",status:mode==="unknown"?"unknown":mode==="refused"?"refused":"acknowledged"};receipts.set(value.attempt,value);invalidate(params.accountId);await hold(mode);
      if(mode==="lost")throw {code:"unavailable",outcomeUnknown:true,retrySafe:false};if(mode==="malformed")return {...value,userId:"101"};return {...value};},
    async status(params:{attempt:string}):Promise<OwnProfileReceipt>{calls.push({method:"ownProfileUpdateStatus",params});const value=receipts.get(params.attempt);if(!value)throw {code:"not_found"};return {...value};},
    async discard(params:{accountId:string;context:string}):Promise<null>{calls.push({method:"discardOwnProfileUpdate",params});const value=tokens.get(params.context);if(value?.accountId===params.accountId){tokens.delete(params.context);discarded.push(params.context);}return null;},
  };
}
