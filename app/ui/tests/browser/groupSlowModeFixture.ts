import type { CoreChange,CoreClient,CoreRequest,GroupSlowModeView,PluginSummary,ThreadKey } from "../../src/core";

// Synthetic direct App observations: no real account, cache mutation or replay.
export function groupSlowModeFixture(plugin:PluginSummary,listeners:Set<(change:CoreChange)=>void>){
  let enabled=false,serial=0,mode:"normal"|"readOnly"|"missing"|"unlisted"="normal",holdRead=false,releaseRead:(()=>void)|undefined;
  let nextWrite:"normal"|"hold"|"unknown"|"refused"="normal",releaseWrite:(()=>void)|undefined;
  const choices=[0,5,10,30,60,300,900,3600],originals=new Map<string,boolean|NonNullable<PluginSummary["capabilities"]>[string]|undefined>();
  const reads:CoreRequest[]=[],writes:CoreRequest[]=[],proofs=new Map<string,GroupSlowModeView>(),remote=new Map<string,number>(),busy=new Set<string>();
  const key=(thread:ThreadKey)=>JSON.stringify([thread.accountId,thread.chatId,thread.topicId]);
  function revoke(accountId:string){for(const [token,view] of proofs)if(view.thread.accountId===accountId)proofs.delete(token);}
  const methods:Pick<CoreClient,"readGroupSlowMode"|"setGroupSlowMode">={
    readGroupSlowMode:async params=>{
      if(!enabled||params.thread.topicId!==null||busy.has(params.thread.accountId))throw {code:"unsupported"};revoke(params.thread.accountId);reads.push(structuredClone({method:"readGroupSlowMode",params}));
      const editable=mode==="normal"||mode==="unlisted",context="private-slow-proof-"+(++serial);
      const view:GroupSlowModeView={thread:{...params.thread},context:editable?context:null,title:mode==="missing"?null:"Fresh <slow group> & title",
        seconds:mode==="missing"?null:mode==="unlisted"?7:remote.get(key(params.thread))??0,choices:[...choices],canSet:editable};
      if(view.context)proofs.set(view.context,structuredClone(view));if(holdRead){holdRead=false;await new Promise<void>(resolve=>{releaseRead=resolve;});}return view;
    },
    setGroupSlowMode:async params=>{
      const proof=proofs.get(params.context);
      if(!enabled||busy.has(params.thread.accountId)||!proof||key(proof.thread)!==key(params.thread)||!proof.canSet||!proof.choices.includes(params.seconds)||proof.seconds===params.seconds)throw {code:"conflict"};
      revoke(params.thread.accountId);busy.add(params.thread.accountId);writes.push(structuredClone({method:"setGroupSlowMode",params}));const reply=nextWrite;nextWrite="normal";
      try{if(reply==="refused")throw {code:"unsupported"};remote.set(key(params.thread),params.seconds);if(reply==="hold")await new Promise<void>(resolve=>{releaseWrite=resolve;});
        if(reply==="unknown")throw {code:"unavailable",outcomeUnknown:true,retrySafe:false};return null;
      }finally{busy.delete(params.thread.accountId);}
    },
  };
  return {methods,controls:{
    groupSlowMode(value:boolean){if(value&&!enabled){for(const [cap,replacement] of [["chat.get",true],["group.slow_mode",{choices}]] as const){originals.set(cap,plugin.capabilities?.[cap]);plugin.capabilities={...plugin.capabilities,[cap]:replacement};}}
      if(!value&&enabled){for(const [cap,original] of originals){if(original===undefined)delete plugin.capabilities![cap];else plugin.capabilities![cap]=original;}originals.clear();proofs.clear();remote.clear();mode="normal";holdRead=false;}
      enabled=value;listeners.forEach(listener=>listener({kind:"inventory"}));},
    groupSlowModeReads:()=>reads,groupSlowModeWrites:()=>writes,
    holdGroupSlowModeRead(){holdRead=true;},releaseGroupSlowModeRead(){releaseRead?.();releaseRead=undefined;},
    groupSlowModeState(value:typeof mode){mode=value;},nextGroupSlowModeWrite(value:typeof nextWrite){nextWrite=value;},releaseGroupSlowModeWrite(){releaseWrite?.();releaseWrite=undefined;},
  }};
}
