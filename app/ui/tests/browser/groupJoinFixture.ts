import type { ChatSummary,CoreChange,CoreClient,GroupJoinReview,PluginSummary,ThreadKey } from "../../src/core";
import { decodeGroupJoinRefusal,groupJoinUnknown,JOIN_REFUSED } from "../../src/core/groupJoin";
export function groupJoinFixture(plugin:PluginSummary,listeners:Set<(change:CoreChange)=>void>){
 let enabled=false,serial=0,originalApi:PluginSummary["negotiatedApi"],originalCaps:PluginSummary["capabilities"]=null;
 let mode:"eligible"|"alreadyMember"|"unavailable"="eligible",next:"normal"|"hold"|"unknown"|"refused"="normal",release:(()=>void)|undefined;
 let holdList=false,listPending=false,releaseList:(()=>void)|undefined;
 // Diagnostic calls retain safe method names only, never invitation parameters.
 const calls:string[]=[],reviews=new Map<string,GroupJoinReview>(),rows:ChatSummary[]=[],openings=new Map<string,ChatSummary>();
 const notify=()=>listeners.forEach(listener=>listener({kind:"inventory"}));
 const title="Закрытая <script> группа & literal "+"длиннаяметка".repeat(8),about="Полное <b> описание & untrusted literal "+"длинныйтекст".repeat(16);
 const methods:Pick<CoreClient,"reviewGroupJoin"|"joinGroupByLink"|"openJoinedGroup">={
  async reviewGroupJoin(params){calls.push("review");reviews.clear();if(!enabled)throw {code:"unavailable"};const context="synthetic-join-review-"+(++serial),view:GroupJoinReview={accountId:params.accountId,context:mode==="eligible"?context:null,chatId:mode==="unavailable"?null:"-1000000000123",title,about,kind:mode==="unavailable"?null:"supergroup",state:mode,canJoin:mode==="eligible"};if(view.context)reviews.set(context,view);return {...view};},
  async joinGroupByLink(params){calls.push("join");const view=reviews.get(params.context);reviews.clear();if(!enabled||!view||view.accountId!==params.accountId)throw groupJoinUnknown();const outcome=next;next="normal";if(outcome==="hold")await new Promise<void>(resolve=>{release=resolve;});if(outcome==="unknown")throw groupJoinUnknown();if(outcome==="refused")throw decodeGroupJoinRefusal({ok:false,error:{code:"unavailable",message:JOIN_REFUSED,retrySafe:false,groupJoin:{version:1,outcome:"not_performed",basis:"telegram_rejected",retrySafe:false}}})!;
   const thread:ThreadKey={accountId:params.accountId,chatId:"-"+(1000000010000+(++serial)),topicId:null},row:ChatSummary={thread,title:view.title!,kind:"group",archived:false,pinned:false,muted:false,canPost:true,isForum:false,unreadCount:0,markedUnread:false,lastMessageAt:null,lastMessagePreview:null,lastMessageKind:null};rows.push(row);const openContext="synthetic-joined-open-"+(++serial);openings.set(openContext,row);return {thread:{...thread},openContext};
  },
  async openJoinedGroup(params){calls.push("open");const row=openings.get(params.openContext);if(!enabled||!row||row.thread.accountId!==params.accountId||!rows.includes(row))throw {code:"not_found"};return {thread:{...row.thread}};},
 };
 return {methods,async listRows(accountId:string,ordinary:ChatSummary[]){
  if(holdList){holdList=false;listPending=true;try{await new Promise<void>(resolve=>{releaseList=resolve;});}finally{listPending=false;}}
  return [...ordinary,...rows.filter(row=>row.thread.accountId===accountId)];
 },controls:{
  groupJoin(value:boolean){if(value&&!enabled){originalApi=plugin.negotiatedApi;originalCaps=structuredClone(plugin.capabilities);plugin.negotiatedApi={major:1,minor:10};plugin.capabilities={...plugin.capabilities,"chat.get":true,"group.join_by_link":true,"group.join_by_link.preview":true};}if(!value&&enabled){plugin.negotiatedApi=originalApi;plugin.capabilities=originalCaps;reviews.clear();rows.splice(0);openings.clear();}enabled=value;notify();},
  groupJoinCalls:()=>calls.slice(),groupJoinMode(value:typeof mode){mode=value;},nextGroupJoin(value:typeof next){next=value;},releaseGroupJoin(){release?.();release=undefined;},
  holdGroupJoinList(){holdList=true;},groupJoinListPending:()=>listPending,releaseGroupJoinList(){releaseList?.();releaseList=undefined;},
  groupJoinInvalidate(){reviews.clear();notify();},groupJoinLegacy(){plugin.negotiatedApi={major:1,minor:9};notify();},groupJoinRestore(){plugin.negotiatedApi={major:1,minor:10};notify();},
  groupJoinReplaceRow(){const row=rows.at(-1);if(row)rows.splice(rows.length-1,1,structuredClone(row));},
 }};
}
