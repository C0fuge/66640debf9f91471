import type { ChatSummary,CoreChange,CoreClient,CoreRequest,GroupCreateReview,PluginSummary,ThreadKey } from "../../src/core";
import { decodeGroupCreateRefusal,groupCreateUnknown } from "../../src/core/groupCreate";

// Synthetic App seam. The opaque token maps to an actual fixture row identity;
// equal routing IDs after replacement do not satisfy Open.
export function groupCreateFixture(plugin:PluginSummary,listeners:Set<(change:CoreChange)=>void>){
 let enabled=false,serial=0,ttl=0,originalApi:PluginSummary["negotiatedApi"],originalCaps:PluginSummary["capabilities"]=null;
 let next:"normal"|"hold"|"unknown"|"refused"="normal",release:(()=>void)|undefined;
 let chooseError=false,previewError=false,readOnly=false,holdList=false,listPending=false,releaseList:(()=>void)|undefined;
 const calls:CoreRequest[]=[],choices=new Map<string,string>(),reviews=new Map<string,GroupCreateReview>(),rows:ChatSummary[]=[],openings=new Map<string,ChatSummary>();
 const notify=()=>listeners.forEach(listener=>listener({kind:"inventory"}));
 const names=[{userId:"900001",label:"Одинаковое <script> имя & contact "+"длиннаяметка".repeat(7),username:"first_person"},{userId:"900002",label:"Одинаковое <script> имя & contact "+"длиннаяметка".repeat(7),username:"second_person"}];
 const methods:Pick<CoreClient,"readGroupCreateChoices"|"reviewGroupCreate"|"createGroup"|"openCreatedGroup">={
  async readGroupCreateChoices(params){calls.push({method:"readGroupCreateChoices",params:{...params}});choices.clear();reviews.clear();if(!enabled||chooseError)throw {code:"unavailable"};const token="private-create-choice-"+(++serial);choices.set(token,params.accountId);return {accountId:params.accountId,choiceContext:readOnly?null:token,items:structuredClone(names)};},
  async reviewGroupCreate(params){calls.push({method:"reviewGroupCreate",params:{...params}});const original=choices.get(params.choiceContext);choices.clear();reviews.clear();if(!enabled||previewError||original!==params.accountId||!names.some(row=>row.userId===params.userId))throw {code:"unavailable"};const token="private-create-review-"+(++serial),view:GroupCreateReview={accountId:params.accountId,context:readOnly?null:token,title:params.title,userId:params.userId,userLabel:names.find(row=>row.userId===params.userId)!.label,kind:"basicGroup",autoDeleteSeconds:ttl,canCreate:!readOnly};if(view.context)reviews.set(token,view);return {...view};},
  async createGroup(params){calls.push({method:"createGroup",params:{...params}});const view=reviews.get(params.context);reviews.clear();if(!enabled||!view||view.accountId!==params.accountId)throw groupCreateUnknown();const mode=next;next="normal";
   if(mode==="hold")await new Promise<void>(resolve=>{release=resolve;});
   if(mode==="refused")throw decodeGroupCreateRefusal({ok:false,error:{code:"unavailable",message:"The group was not created.",retrySafe:false,groupCreate:{version:1,outcome:"not_created",basis:"telegram_rejected",retrySafe:false}}})!;
   if(mode==="unknown")throw groupCreateUnknown();
   const thread:ThreadKey={accountId:params.accountId,chatId:"-"+(10000+(++serial)),topicId:null},row:ChatSummary={thread,title:view.title,kind:"group",archived:false,pinned:false,muted:false,canPost:true,isForum:false,unreadCount:0,markedUnread:false,lastMessageAt:null,lastMessagePreview:null,lastMessageKind:null};rows.push(row);const openContext="private-created-open-"+(++serial);openings.set(openContext,row);return {thread:{...thread},openContext};
  },
  async openCreatedGroup(params){calls.push({method:"openCreatedGroup",params:{...params}});const row=openings.get(params.openContext);if(!enabled||!row||row.thread.accountId!==params.accountId||!rows.includes(row))throw {code:"not_found"};return {thread:{...row.thread}};},
 };
 return {methods,async listRows(accountId:string,ordinary:ChatSummary[]){
  if(holdList){holdList=false;listPending=true;try{await new Promise<void>(resolve=>{releaseList=resolve;});}finally{listPending=false;}}
  return [...ordinary,...rows.filter(row=>row.thread.accountId===accountId)];
 },controls:{
  groupCreate(value:boolean){if(value&&!enabled){originalApi=plugin.negotiatedApi;originalCaps=structuredClone(plugin.capabilities);plugin.negotiatedApi={major:1,minor:9};plugin.capabilities={...plugin.capabilities,"contacts.list":true,"chat.get":true,"group.create":true,"group.create.preview":true};}if(!value&&enabled){plugin.negotiatedApi=originalApi;plugin.capabilities=originalCaps;choices.clear();reviews.clear();rows.splice(0);openings.clear();}enabled=value;notify();},
  holdGroupCreateList(){holdList=true;},groupCreateListPending:()=>listPending,releaseGroupCreateList(){releaseList?.();releaseList=undefined;},
  groupCreateCalls:()=>calls,groupCreateTTL(value:number){ttl=value;},nextGroupCreate(value:typeof next){next=value;},releaseGroupCreate(){release?.();release=undefined;},
  groupCreateReadMode(error:boolean,preview=false,onlyRead=false){chooseError=error;previewError=preview;readOnly=onlyRead;},
  groupCreateLegacy(){plugin.negotiatedApi={major:1,minor:8};notify();},groupCreateRestore(){plugin.negotiatedApi={major:1,minor:9};notify();},
  groupCreateInvalidate(){choices.clear();reviews.clear();notify();},
  groupCreateReplaceRow(){const row=rows.at(-1);if(row)rows.splice(rows.length-1,1,structuredClone(row));},
 }};
}
