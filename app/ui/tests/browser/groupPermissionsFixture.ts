import type { CoreChange,CoreClient,CoreRequest,GroupPermissions,GroupPermissionsView,PluginSummary,ThreadKey } from "../../src/core";
import { basePermissionKeys,permissionKeys,permissionDependency,validPermissionPatch } from "../../src/components/groups/groupPermissions";

// Isolated synthetic App observations. No real account data or native writes.
export function groupPermissionsFixture(plugin:PluginSummary,listeners:Set<(change:CoreChange)=>void>){
  let enabled=false,serial=0,mode:"normal"|"readOnly"|"missing"|"noEvidence"|"legacyAggregate"|"mixedStickers"|"inconsistentLinks"="normal",profile:"base"|"sending"="base",holdRead=false,releaseRead:(()=>void)|undefined;
  let nextWrite:"normal"|"hold"|"unknown"|"refused"="normal",releaseWrite:(()=>void)|undefined;
  const keys=()=>[...(profile==="base"?basePermissionKeys:permissionKeys)],originals=new Map<string,boolean|NonNullable<PluginSummary["capabilities"]>[string]|undefined>();
  const reads:CoreRequest[]=[],writes:CoreRequest[]=[],proofs=new Map<string,GroupPermissionsView>(),remote=new Map<string,GroupPermissions>(),busy=new Set<string>();
  const key=(thread:ThreadKey)=>JSON.stringify([thread.accountId,thread.chatId,thread.topicId]);
  function revoke(accountId:string){for(const [token,view] of proofs)if(view.thread.accountId===accountId)proofs.delete(token);}
  const methods:Pick<CoreClient,"readGroupPermissions"|"setGroupPermissions">={
    readGroupPermissions:async params=>{
      if(!enabled||params.thread.topicId!==null||busy.has(params.thread.accountId))throw {code:"unsupported"};revoke(params.thread.accountId);reads.push(structuredClone({method:"readGroupPermissions",params}));
      const editable=mode==="normal"||["legacyAggregate","mixedStickers","inconsistentLinks"].includes(mode),context="private-permissions-proof-"+(++serial);
      const projectedKeys:readonly string[]=profile==="base"||["legacyAggregate","mixedStickers","inconsistentLinks"].includes(mode)?[...basePermissionKeys]:keys();
      const full:GroupPermissions={invite_users:true,pin_messages:false,change_info:false,send_plain:true,send_photos:true,send_videos:true,send_roundvideos:true,send_audios:true,send_voices:true,send_docs:true,send_sticker_group:true,embed_links:true,send_polls:true,send_reactions:true,...remote.get(key(params.thread))};
      const view:GroupPermissionsView={thread:{...params.thread},context:editable?context:null,title:mode==="missing"?null:"Fresh <permissions group> & title",kind:mode==="missing"?null:"supergroup",
        permissions:mode==="missing"?null:projectedKeys.length===3?{invite_users:full.invite_users,pin_messages:full.pin_messages,change_info:full.change_info}:{...full},keys:keys(),writableKeys:editable?keys().filter(field=>projectedKeys.includes(field)):[],canSet:editable};
      if(view.context)proofs.set(view.context,structuredClone(view));if(holdRead){holdRead=false;await new Promise<void>(resolve=>{releaseRead=resolve;});}return view;
    },
    setGroupPermissions:async params=>{
      const proof=proofs.get(params.context),patch=params.permissions;
      if(!enabled||busy.has(params.thread.accountId)||!proof||key(proof.thread)!==key(params.thread)||!proof.canSet||!proof.permissions||!validPermissionPatch(patch)||Object.keys(patch).some(field=>!proof.writableKeys.includes(field))||permissionDependency(proof.permissions,patch))throw {code:"conflict"};
      revoke(params.thread.accountId);busy.add(params.thread.accountId);writes.push(structuredClone({method:"setGroupPermissions",params}));const reply=nextWrite;nextWrite="normal";
      try{if(reply==="refused")throw {code:"unsupported"};remote.set(key(params.thread),{...remote.get(key(params.thread)),...proof.permissions,...patch});if(reply==="hold")await new Promise<void>(resolve=>{releaseWrite=resolve;});
        if(reply==="unknown")throw {code:"unavailable",outcomeUnknown:true,retrySafe:false};return null;
      }finally{busy.delete(params.thread.accountId);}
    },
  };
  return {methods,controls:{
    groupPermissions(value:boolean){if(value&&!enabled){for(const [cap,replacement] of [["chat.get",true],["group.permissions",{keys:keys()}]] as const){originals.set(cap,plugin.capabilities?.[cap]);plugin.capabilities={...plugin.capabilities,[cap]:replacement};}}
      if(!value&&enabled){for(const [cap,original] of originals){if(original===undefined)delete plugin.capabilities![cap];else plugin.capabilities![cap]=original;}originals.clear();proofs.clear();remote.clear();mode="normal";profile="base";holdRead=false;}
      enabled=value;listeners.forEach(listener=>listener({kind:"inventory"}));},
    groupPermissionsReads:()=>reads,groupPermissionsWrites:()=>writes,
    groupPermissionsProfile(value:typeof profile){profile=value;proofs.clear();if(enabled)plugin.capabilities={...plugin.capabilities,"group.permissions":{keys:keys()}};listeners.forEach(listener=>listener({kind:"inventory"}));},
    holdGroupPermissionsRead(){holdRead=true;},releaseGroupPermissionsRead(){releaseRead?.();releaseRead=undefined;},
    groupPermissionsState(value:typeof mode){mode=value;},nextGroupPermissionsWrite(value:typeof nextWrite){nextWrite=value;},releaseGroupPermissionsWrite(){releaseWrite?.();releaseWrite=undefined;},
  }};
}
