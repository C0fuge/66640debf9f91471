import type { CoreChange,CoreClient,CoreRequest,GroupPhotoView,PluginSummary,ThreadKey } from "../../src/core";

// Synthetic App seam only: no image data, native session, avatar/cache or file path.
export function groupPhotoFixture(plugin:PluginSummary,listeners:Set<(change:CoreChange)=>void>){
 let enabled=false,serial=0,originalApi:PluginSummary["negotiatedApi"],originals:PluginSummary["capabilities"]=null;
 let title="Fresh <photo group> & title",state:GroupPhotoView["state"]="present",readOnly=false;
 let next:"normal"|"hold"|"unknown"|"refused"|"object"="normal",release:(()=>void)|undefined;
 let holdRead=false,releaseRead:(()=>void)|undefined;
 const proofs=new Map<string,GroupPhotoView>(),reads:CoreRequest[]=[],writes:CoreRequest[]=[],busy=new Set<string>();
 const key=(thread:ThreadKey)=>JSON.stringify([thread.accountId,thread.chatId,thread.topicId]);
 const revoke=(accountId:string)=>{for(const [token,value] of proofs)if(value.thread.accountId===accountId)proofs.delete(token);};
 const methods:Pick<CoreClient,"readGroupPhoto"|"removeGroupPhoto">={
 async readGroupPhoto(params){if(!enabled||params.thread.topicId!==null||busy.has(params.thread.accountId))throw {code:"unsupported"};revoke(params.thread.accountId);reads.push(structuredClone({method:"readGroupPhoto",params}));
 const canRemove=state==="present"&&!readOnly,value:GroupPhotoView={thread:{...params.thread},context:canRemove?"private-photo-proof-"+(++serial):null,title,kind:"supergroup",state,canRemove};
 if(value.context)proofs.set(value.context,structuredClone(value));if(holdRead){holdRead=false;await new Promise<void>(resolve=>{releaseRead=resolve;});}return value;},
 async removeGroupPhoto(params){const proof=proofs.get(params.context);if(!enabled||busy.has(params.thread.accountId)||!proof||key(proof.thread)!==key(params.thread)||!proof.canRemove||state!=="present")throw {code:"conflict"};revoke(params.thread.accountId);busy.add(params.thread.accountId);writes.push(structuredClone({method:"removeGroupPhoto",params}));const mode=next;next="normal";
 try{if(mode==="refused")throw {code:"conflict"};state="absent";if(mode==="hold")await new Promise<void>(resolve=>{release=resolve;});if(mode==="unknown")throw {code:"unavailable",outcomeUnknown:true,retrySafe:false};if(mode==="object")return {} as unknown as null;return null;}finally{busy.delete(params.thread.accountId);}},
 };
 return {methods,controls:{
 groupPhoto(value:boolean){if(value&&!enabled){originalApi=plugin.negotiatedApi;originals=structuredClone(plugin.capabilities);plugin.negotiatedApi={major:1,minor:7};plugin.capabilities={...plugin.capabilities,"chat.get":true,"group.photo":true};}if(!value&&enabled){plugin.negotiatedApi=originalApi;plugin.capabilities=originals;proofs.clear();next="normal";state="present";readOnly=false;title="Fresh <photo group> & title";holdRead=false;}enabled=value;listeners.forEach(listener=>listener({kind:"inventory"}));},
 groupPhotoReads:()=>reads,groupPhotoWrites:()=>writes,groupPhotoState(value:typeof state,onlyRead=false){state=value;readOnly=onlyRead;},groupPhotoTitle(value:string){title=value;},
 nextGroupPhotoWrite(value:typeof next){next=value;},releaseGroupPhotoWrite(){release?.();release=undefined;},holdGroupPhotoRead(){holdRead=true;},releaseGroupPhotoRead(){releaseRead?.();releaseRead=undefined;},
 }};
}
