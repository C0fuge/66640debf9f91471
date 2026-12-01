import type { CoreChange,CoreClient,CoreRequest,GroupInviteChoices,GroupMemberInviteView,PluginSummary,ThreadKey } from "../../src/core";

// Synthetic pair proofs exercise UI ownership only; these methods never call Telegram.
export function groupMemberInviteFixture(plugin:PluginSummary,listeners:Set<(change:CoreChange)=>void>){
  let enabled=false,serial=0,mode:"eligible"|"already_member"|"unavailable"|"renamed"|"malformed"="eligible",candidateMode:"normal"|"empty"|"unsafe"|"tooMany"="normal";
  let nextWrite:"added"|"missing"|"hold"|"unknown"|"malformed"="added",releaseWrite:(()=>void)|undefined;
  let originalApi:PluginSummary["negotiatedApi"],originals:PluginSummary["capabilities"]=null;
  const choices=new Map<string,GroupInviteChoices>(),pairs=new Map<string,GroupMemberInviteView>(),busy=new Set<string>(),reads:CoreRequest[]=[],previews:CoreRequest[]=[],writes:CoreRequest[]=[];
  const key=(thread:ThreadKey)=>JSON.stringify([thread.accountId,thread.chatId,thread.topicId]);
  function revoke(accountId:string){for(const map of [choices,pairs])for(const [token,value] of map)if(value.thread.accountId===accountId)map.delete(token);}
  const methods:Pick<CoreClient,"readGroupInviteChoices"|"readGroupMemberInvite"|"inviteGroupMember">={
    async readGroupInviteChoices(params){
      if(!enabled||params.thread.topicId!==null||busy.has(params.thread.accountId))throw {code:"unsupported"};revoke(params.thread.accountId);reads.push(structuredClone({method:"readGroupInviteChoices",params}));
      const value:GroupInviteChoices={thread:{...params.thread},choiceContext:"private-contact-choice-"+(++serial),items:candidateMode==="empty"?[]:[{userId:"42",label:"Same <contact> & name",username:"first_contact"},{userId:"43",label:"Same <contact> & name",username:"second_contact"}]};
      if(candidateMode==="unsafe")value.items[0].label="+123456789";
      if(candidateMode==="tooMany")value.items=Array.from({length:257},(_,index)=>({userId:String(index+1),label:"Contact",username:null}));
      choices.set(value.choiceContext!,structuredClone(value));return value;
    },
    async readGroupMemberInvite(params){
      const choice=choices.get(params.choiceContext);if(!enabled||busy.has(params.thread.accountId)||!choice||key(choice.thread)!==key(params.thread)||!choice.items.some(item=>item.userId===params.userId))throw {code:"conflict"};
      revoke(params.thread.accountId);previews.push(structuredClone({method:"readGroupMemberInvite",params}));const eligible=mode==="eligible"||mode==="renamed",context="private-member-pair-"+(++serial);
      const value:GroupMemberInviteView={thread:{...params.thread},userId:params.userId,context:eligible?context:null,title:mode==="renamed"?"Renamed <group>":"Fresh <member group> & title",userLabel:mode==="renamed"?"Renamed <person>":"Fresh <chosen person> & name",kind:"basicGroup",eligibility:eligible?"eligible":mode==="already_member"?"already_member":"unavailable",canInvite:eligible};
      if(mode==="malformed")(value as unknown as Record<string,unknown>).phone="private synthetic phone";if(value.context)pairs.set(context,structuredClone(value));return value;
    },
    async inviteGroupMember(params){
      const pair=pairs.get(params.context);if(!enabled||busy.has(params.thread.accountId)||!pair||key(pair.thread)!==key(params.thread)||pair.userId!==params.userId)throw {code:"conflict"};
      revoke(params.thread.accountId);busy.add(params.thread.accountId);writes.push(structuredClone({method:"inviteGroupMember",params}));const reply=nextWrite;nextWrite="added";
      try{if(reply==="hold")await new Promise<void>(resolve=>{releaseWrite=resolve;});if(reply==="unknown")throw {code:"unavailable",outcomeUnknown:true,retrySafe:false};if(reply==="malformed")return {added:1} as unknown as {added:boolean};return {added:reply!=="missing"};}finally{busy.delete(params.thread.accountId);}
    },
  };
  return {methods,controls:{
    groupMemberInvite(value:boolean){if(value&&!enabled){originalApi=plugin.negotiatedApi;originals=structuredClone(plugin.capabilities);plugin.negotiatedApi={major:1,minor:4};plugin.capabilities={...plugin.capabilities,"contacts.list":true,members:true,"members.invite":true,"members.invite.preview":true};}
      if(!value&&enabled){plugin.capabilities=originals;plugin.negotiatedApi=originalApi;choices.clear();pairs.clear();mode="eligible";candidateMode="normal";nextWrite="added";}enabled=value;listeners.forEach(listener=>listener({kind:"inventory"}));},
    groupMemberInviteReads:()=>reads,groupMemberInvitePreviews:()=>previews,groupMemberInviteWrites:()=>writes,
    groupMemberInviteMode(value:typeof mode){mode=value;},groupMemberInviteCandidates(value:typeof candidateMode){candidateMode=value;},
    nextMemberInviteWrite(value:typeof nextWrite){nextWrite=value;},releaseMemberInviteWrite(){releaseWrite?.();releaseWrite=undefined;},
    memberInviteApi(minor:number){plugin.negotiatedApi={major:1,minor};choices.clear();pairs.clear();listeners.forEach(listener=>listener({kind:"inventory"}));},
  }};
}
