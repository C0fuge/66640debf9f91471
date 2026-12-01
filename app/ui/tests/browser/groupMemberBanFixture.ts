import type { CoreChange,CoreClient,CoreRequest,GroupMemberBanView,MemberPage,PluginSummary,ThreadKey } from "../../src/core";
export function groupMemberBanFixture(plugin:PluginSummary,listeners:Set<(change:CoreChange)=>void>){
  let enabled=false,serial=0,state:"member"|"permanently_banned"|"unavailable"="member",readOnly=false,next:"normal"|"hold"|"unknown"|"refused"|"object"="normal",release:(()=>void)|undefined;
  let originalApi:PluginSummary["negotiatedApi"],originals:PluginSummary["capabilities"]=null;
  const pairs=new Map<string,GroupMemberBanView>(),reads:CoreRequest[]=[],writes:CoreRequest[]=[];
  const key=(thread:ThreadKey)=>JSON.stringify([thread.accountId,thread.chatId,thread.topicId]);
  const methods:Pick<CoreClient,"readGroupMemberBan"|"setGroupMemberBan">={
    async readGroupMemberBan(params){if(!enabled||params.thread.topicId!==null||!["42","43"].includes(params.userId))throw {code:"unsupported"};pairs.clear();reads.push(structuredClone({method:"readGroupMemberBan",params}));const canSet=state!=="unavailable"&&!readOnly;
      const value:GroupMemberBanView={thread:{...params.thread},userId:params.userId,context:canSet?"private-member-ban-"+(++serial):null,title:"Fresh <ban group> & title",userLabel:"Fresh <ban person> & name",kind:"supergroup",state,canSet};if(value.context)pairs.set(value.context,structuredClone(value));return value;},
    async setGroupMemberBan(params){const pair=pairs.get(params.context);if(!enabled||!pair||key(pair.thread)!==key(params.thread)||pair.userId!==params.userId||params.banned!==(pair.state==="member"))throw {code:"conflict"};pairs.clear();writes.push(structuredClone({method:"setGroupMemberBan",params}));const mode=next;next="normal";
      if(mode==="hold")await new Promise<void>(resolve=>{release=resolve;});if(mode==="unknown")throw {code:"unavailable",outcomeUnknown:true,retrySafe:false};if(mode==="refused")throw {code:"conflict"};if(mode==="object")return {} as unknown as null;return null;},
  };
  return {methods,list(params:Parameters<CoreClient["listChatMembers"]>[0]):MemberPage|null{if(!enabled)return null;return {thread:{...params.thread},filter:params.filter,items:[42,43].map(userId=>({userId:String(userId),displayName:"Same <member> & name",firstName:null,lastName:null,username:userId===42?"first_member":"second_member",role:params.filter==="banned"?"banned":"member",isBot:false,isContact:false,rank:null,joinedAt:null})),total:"2",nextCursor:null};},controls:{
    groupMemberBan(value:boolean){if(value&&!enabled){originalApi=plugin.negotiatedApi;originals=structuredClone(plugin.capabilities);plugin.negotiatedApi={major:1,minor:5};plugin.capabilities={...plugin.capabilities,members:true,"members.ban":true,"members.ban.preview":true};}if(!value&&enabled){plugin.negotiatedApi=originalApi;plugin.capabilities=originals;pairs.clear();state="member";readOnly=false;next="normal";}enabled=value;listeners.forEach(listener=>listener({kind:"inventory"}));},
    groupMemberBanReads:()=>reads,groupMemberBanWrites:()=>writes,groupMemberBanState(value:typeof state,onlyRead=false){state=value;readOnly=onlyRead;},nextMemberBanWrite(value:typeof next){next=value;},releaseMemberBanWrite(){release?.();release=undefined;},memberBanApi(minor:number){plugin.negotiatedApi={major:1,minor};pairs.clear();listeners.forEach(listener=>listener({kind:"inventory"}));},
  }};
}
