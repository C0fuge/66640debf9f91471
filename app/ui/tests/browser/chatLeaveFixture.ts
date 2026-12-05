import type { ChatLeaveReceipt,ChatLeaveReview,CoreChange,CoreClient,CoreRequest,PluginSummary,ThreadKey } from "../../src/core";
export function chatLeaveFixture(plugin:PluginSummary,listeners:Set<(change:CoreChange)=>void>){
 let enabled=false,serial=0,originalApi:PluginSummary["negotiatedApi"],originals:PluginSummary["capabilities"]=null;
 let next:"acknowledged"|"unknown"|"hold"|"holdRead"|"lost"="acknowledged",kind:"basicGroup"|"supergroup"|"broadcast"="basicGroup",release:(()=>void)|undefined;
 const tokens=new Map<string,ChatLeaveReview>(),attempts=new Map<string,ChatLeaveReceipt>(),calls:CoreRequest[]=[];
 const key=(thread:ThreadKey)=>JSON.stringify([thread.accountId,thread.chatId,thread.topicId]);
 const token=()=> (++serial+0x900000).toString(16).padStart(32,"0");
 const invalidate=(thread:ThreadKey)=>listeners.forEach(listener=>listener({kind:"chatInvalidated",accountId:thread.accountId,chatId:thread.chatId}));
 const methods:Pick<CoreClient,"reviewChatLeave"|"discardChatLeave"|"leaveChat"|"chatLeaveStatus">={
  async reviewChatLeave(params){calls.push(structuredClone({method:"reviewChatLeave",params}));if(!enabled||params.thread.topicId!==null)throw {code:"unsupported"};tokens.clear();
   const mode=next;next="acknowledged";const value:ChatLeaveReview={thread:{...params.thread},accountLabel:"Original <account> & длинное имя ".repeat(2),peerLabel:"Original <group> & название ".repeat(2),kind,context:token(),canLeave:true};tokens.set(value.context!,value);invalidate(params.thread);if(mode==="holdRead")await new Promise<void>(resolve=>{release=resolve;});return structuredClone(value);},
  async discardChatLeave(params){calls.push(structuredClone({method:"discardChatLeave",params}));const original=tokens.get(params.context);if(original&&key(original.thread)===key(params.thread))tokens.delete(params.context);return null;},
  async leaveChat(params){const value=tokens.get(params.context);tokens.delete(params.context);if(!value||key(value.thread)!==key(params.thread))throw {code:"conflict"};calls.push(structuredClone({method:"leaveChat",params}));
   const mode=next;next="acknowledged";const receipt:ChatLeaveReceipt={thread:{...params.thread},attempt:token(),status:mode==="unknown"?"unknown":mode==="hold"?"pending":"acknowledged"};attempts.set(receipt.attempt,receipt);invalidate(params.thread);if(mode==="hold")return {...receipt};if(mode==="lost")throw {code:"unavailable",outcomeUnknown:true};return structuredClone(receipt);},
  async chatLeaveStatus(params){calls.push(structuredClone({method:"chatLeaveStatus",params}));const value=attempts.get(params.attempt);if(!value)throw {code:"not_found"};return structuredClone(value);},
 };
 return {methods,controls:{
  chatLeaveEnabled(value:boolean){if(value&&!enabled){originalApi=plugin.negotiatedApi;originals=structuredClone(plugin.capabilities);}enabled=value;tokens.clear();if(value){plugin.negotiatedApi={major:1,minor:13};plugin.capabilities={...plugin.capabilities,"chat.get":true,"chat.leave":{review_profile:1,delete:false,kinds:["basicGroup","supergroup","broadcast"]}};}else{plugin.negotiatedApi=originalApi;plugin.capabilities=originals;}listeners.forEach(listener=>listener({kind:"inventory"}));},
  chatLeaveCalls:()=>calls,chatLeaveKind(value:typeof kind){kind=value;},nextChatLeave(value:typeof next){next=value;},releaseChatLeave(){release?.();release=undefined;},
  settleChatLeave(status:"acknowledged"|"unknown"){for(const receipt of attempts.values())if(receipt.status==="pending")receipt.status=status;},invalidateChatLeave:invalidate,
 }};
}
