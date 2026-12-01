import type { CoreChange,CoreClient,GroupInviteLinkView,PluginSummary,ThreadKey } from "../../src/core";
// Nonfunctional isolated bearer-shaped fixture strings; never use real invitations.
export const fakeInviteLink="https://t.me/+NONFUNCTIONAL_TEST_FIXTURE_ONLY_"+"x".repeat(128);
export const fakeReplacementLink="https://t.me/joinchat/NONFUNCTIONAL_TEST_FIXTURE_ONLY_"+"y".repeat(128);
export function groupInviteLinkFixture(plugin:PluginSummary,listeners:Set<(change:CoreChange)=>void>){
  let enabled=false,serial=0,mode:"normal"|"missing"|"readOnly"="normal",holdRead=false,releaseRead:(()=>void)|undefined;
  let nextAction:"normal"|"hold"|"unknown"|"refused"="normal",releaseAction:(()=>void)|undefined;
  const originals=new Map<string,boolean|NonNullable<PluginSummary["capabilities"]>[string]|undefined>(),proofs=new Map<string,GroupInviteLinkView>(),remote=new Map<string,string>(),busy=new Set<string>();
  const reads:ThreadKey[]=[],actions:{thread:ThreadKey;revoke:boolean}[]=[];
  const key=(thread:ThreadKey)=>JSON.stringify([thread.accountId,thread.chatId,thread.topicId]);
  function revoke(accountId:string){for(const [token,view] of proofs)if(view.thread.accountId===accountId)proofs.delete(token);}
  const methods:Pick<CoreClient,"readGroupInviteLink"|"useGroupInviteLink">={
    readGroupInviteLink:async({thread})=>{
      if(!enabled||thread.topicId!==null||busy.has(thread.accountId))throw {code:"unsupported"};revoke(thread.accountId);reads.push({...thread});
      const available=mode==="normal",context="synthetic-invite-proof-"+(++serial);
      const view:GroupInviteLinkView={thread:{...thread},context:available?context:null,title:"Fresh <invite group> & title",kind:"supergroup",link:available?remote.get(key(thread))??fakeInviteLink:null,canReuse:available,canRotate:available};
      if(view.context)proofs.set(view.context,structuredClone(view));if(holdRead){holdRead=false;await new Promise<void>(resolve=>{releaseRead=resolve;});}return view;
    },
    useGroupInviteLink:async params=>{
      const proof=proofs.get(params.context),{thread}=params;
      if(!enabled||busy.has(thread.accountId)||typeof params.revoke!=="boolean"||!proof||key(proof.thread)!==key(thread))throw {code:"conflict"};
      revoke(thread.accountId);busy.add(thread.accountId);actions.push({thread:{...thread},revoke:params.revoke});const reply=nextAction;nextAction="normal";
      try{if(reply==="refused")throw {code:"unsupported"};const link=params.revoke?(proof.link===fakeInviteLink?fakeReplacementLink:fakeInviteLink):proof.link!;remote.set(key(thread),link);
        if(reply==="hold")await new Promise<void>(resolve=>{releaseAction=resolve;});if(reply==="unknown")throw {code:"unavailable",outcomeUnknown:true,retrySafe:false};return {link};
      }finally{busy.delete(thread.accountId);}
    },
  };
  return {methods,controls:{
    groupInviteLink(value:boolean){if(value&&!enabled){for(const cap of ["chat.get","group.invite_link"]){originals.set(cap,plugin.capabilities?.[cap]);plugin.capabilities={...plugin.capabilities,[cap]:true};}}
      if(!value&&enabled){for(const [cap,original] of originals){if(original===undefined)delete plugin.capabilities![cap];else plugin.capabilities![cap]=original;}originals.clear();proofs.clear();remote.clear();mode="normal";holdRead=false;}
      enabled=value;listeners.forEach(listener=>listener({kind:"inventory"}));},
    groupInviteReads:()=>reads,groupInviteActions:()=>actions,
    holdGroupInviteRead(){holdRead=true;},releaseGroupInviteRead(){releaseRead?.();releaseRead=undefined;},
    groupInviteState(value:typeof mode){mode=value;},nextGroupInviteAction(value:typeof nextAction){nextAction=value;},releaseGroupInviteAction(){releaseAction?.();releaseAction=undefined;},
  }};
}
