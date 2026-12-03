import type { ClearHistoryReceipt,ClearHistoryReview,CoreChange,CoreClient,CoreRequest,PluginSummary,ThreadKey } from "../../src/core";
export function clearHistoryFixture(plugin:PluginSummary,listeners:Set<(change:CoreChange)=>void>){
 let enabled=false,serial=0,originalApi:PluginSummary["negotiatedApi"],originals:PluginSummary["capabilities"]=null;
 let next:"acknowledged"|"unknown"|"hold"="acknowledged",kind:"dm"|"basicGroup"="dm",release:(()=>void)|undefined;
 const reviews=new Map<string,ClearHistoryReview>(),attempts=new Map<string,ClearHistoryReceipt>(),calls:CoreRequest[]=[],busy=new Set<string>();
 const key=(thread:ThreadKey)=>JSON.stringify([thread.accountId,thread.chatId,thread.topicId]);
 const methods:Pick<CoreClient,"reviewClearHistory"|"clearHistory"|"clearHistoryStatus">={
  async reviewClearHistory(params){calls.push(structuredClone({method:"reviewClearHistory",params}));if(!enabled||params.thread.topicId!==null||busy.has(params.thread.accountId))throw {code:"conflict"};reviews.clear();
   const context="synthetic-app-context-"+(++serial),view:ClearHistoryReview={thread:{...params.thread},accountLabel:"Synthetic Telegram account",peerLabel:kind==="dm"?"Synthetic human chat":"Synthetic basic group",kind,boundaryId:"12345",context,canClear:true};reviews.set(context,view);return structuredClone(view);},
  async clearHistory(params){const view=reviews.get(params.context);reviews.clear();if(!view||key(view.thread)!==key(params.thread)||busy.has(params.thread.accountId))throw {code:"conflict"};calls.push(structuredClone({method:"clearHistory",params}));
   const attempt="safe-attempt-"+(++serial),mode=next;next="acknowledged";const receipt:ClearHistoryReceipt={thread:{...params.thread},attempt,status:"pending"};attempts.set(attempt,receipt);busy.add(params.thread.accountId);
   try{if(mode==="hold")await new Promise<void>(resolve=>{release=resolve;});receipt.status=mode==="unknown"||mode==="hold"?"unknown":"acknowledged";if(receipt.status==="acknowledged")listeners.forEach(listener=>listener({kind:"historyClear",accountId:params.thread.accountId,chatId:params.thread.chatId}));return structuredClone(receipt);}finally{busy.delete(params.thread.accountId);}},
  async clearHistoryStatus(params){calls.push(structuredClone({method:"clearHistoryStatus",params}));const receipt=attempts.get(params.attempt);if(!receipt)throw {code:"not_found"};return structuredClone(receipt);},
 };
 return {methods,controls:{
  clearHistoryEnabled(value:boolean){if(value&&!enabled){originalApi=plugin.negotiatedApi;originals=structuredClone(plugin.capabilities);plugin.negotiatedApi={major:1,minor:11};plugin.capabilities={...plugin.capabilities,"chat.get":true,"chat.clear":{revoke:false,review_profile:1}};}if(!value&&enabled){plugin.negotiatedApi=originalApi;plugin.capabilities=originals;reviews.clear();}enabled=value;listeners.forEach(listener=>listener({kind:"inventory"}));},
  clearHistoryCalls:()=>calls,clearHistoryKind(value:typeof kind){kind=value;},nextClearHistory(value:typeof next){next=value;},releaseClearHistory(){release?.();release=undefined;},
 }};
}
