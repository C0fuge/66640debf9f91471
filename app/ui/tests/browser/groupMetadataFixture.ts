import type { CoreChange,CoreClient,CoreRequest,GroupMetadataView,PluginSummary,ThreadKey } from "../../src/core";

// Synthetic original App views only; native rights/full-peer/readback evidence
// has its separate fixture suite. Never update cached chat labels on a setter.
export function groupMetadataFixture(plugin:PluginSummary,listeners:Set<(change:CoreChange)=>void>){
  let enabled=false,serial=0,mode:"normal"|"readOnly"|"missing"="normal",holdRead=false,releaseRead:(()=>void)|undefined;
  let nextWrite:"normal"|"hold"|"unknown"|"refused"="normal",releaseWrite:(()=>void)|undefined;
  const originals=new Map<string,boolean|NonNullable<PluginSummary["capabilities"]>[string]|undefined>();
  const reads:CoreRequest[]=[],writes:CoreRequest[]=[],proofs=new Map<string,GroupMetadataView>(),remote=new Map<string,{title:string;about:string}>(),busy=new Set<string>();
  const key=(thread:ThreadKey)=>JSON.stringify([thread.accountId,thread.chatId,thread.topicId]);
  function state(thread:ThreadKey){let value=remote.get(key(thread));if(!value){value={title:"Fresh <group> & title",about:"Fresh description\nwith exact lines"};remote.set(key(thread),value);}return value;}
  function revoke(accountId:string){for(const [token,view] of proofs)if(view.thread.accountId===accountId)proofs.delete(token);}
  async function write(method:"setGroupTitle"|"setGroupAbout",params:{thread:ThreadKey;context:string;title?:string;about?:string}){
    const proof=proofs.get(params.context),field=method==="setGroupTitle"?"title":"about",value=params[field];
    if(!enabled||mode!=="normal"||busy.has(params.thread.accountId)||!proof||key(proof.thread)!==key(params.thread)||params.thread.topicId!==null||typeof value!=="string"
      ||!(field==="title"?proof.canEditTitle:proof.canEditAbout)||state(params.thread)[field]===value)throw {code:"conflict"};
    revoke(params.thread.accountId);busy.add(params.thread.accountId);writes.push(structuredClone({method,params}) as CoreRequest);
    const reply=nextWrite;nextWrite="normal";
    try{if(reply==="refused")throw {code:"unsupported"};state(params.thread)[field]=value;
      if(reply==="hold")await new Promise<void>(resolve=>{releaseWrite=resolve;});if(reply==="unknown")throw {code:"unavailable",outcomeUnknown:true,retrySafe:false};return null;
    }finally{busy.delete(params.thread.accountId);}
  }
  const methods:Pick<CoreClient,"readGroupMetadata"|"setGroupTitle"|"setGroupAbout">={
    readGroupMetadata:async params=>{
      if(!enabled||params.thread.topicId!==null||busy.has(params.thread.accountId))throw {code:"unsupported"};revoke(params.thread.accountId);reads.push(structuredClone({method:"readGroupMetadata",params}));
      const current=state(params.thread),context="private-group-proof-"+(++serial),editable=mode==="normal";
      const view:GroupMetadataView=mode==="missing"?{thread:{...params.thread},context:null,title:null,about:null,kind:null,canEditTitle:false,canEditAbout:false}
        :{thread:{...params.thread},context:editable?context:null,title:current.title,about:current.about,kind:"supergroup",canEditTitle:editable,canEditAbout:editable};
      if(view.context)proofs.set(view.context,structuredClone(view));if(holdRead){holdRead=false;await new Promise<void>(resolve=>{releaseRead=resolve;});}return view;
    },setGroupTitle:params=>write("setGroupTitle",params),setGroupAbout:params=>write("setGroupAbout",params),
  };
  return {methods,controls:{
    groupMetadata(value:boolean){if(value&&!enabled){for(const cap of ["chat.get","group.edit"]){originals.set(cap,plugin.capabilities?.[cap]);plugin.capabilities={...plugin.capabilities,[cap]:true};}}
      if(!value&&enabled){for(const [cap,original] of originals){if(original===undefined)delete plugin.capabilities![cap];else plugin.capabilities![cap]=original;}originals.clear();proofs.clear();remote.clear();mode="normal";holdRead=false;}
      enabled=value;listeners.forEach(listener=>listener({kind:"inventory"}));},
    groupMetadataReads:()=>reads,groupMetadataWrites:()=>writes,
    holdGroupMetadataRead(){holdRead=true;},releaseGroupMetadataRead(){releaseRead?.();releaseRead=undefined;},
    groupMetadataMode(value:typeof mode){mode=value;},nextGroupMetadataWrite(value:typeof nextWrite){nextWrite=value;},releaseGroupMetadataWrite(){releaseWrite?.();releaseWrite=undefined;},
  }};
}
