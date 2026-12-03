import type { ChatSummary,CoreChange,CoreClient,HistoryPage,Message,PinnedPage,PinnedPreview,ThreadKey } from "../../src/core";
import { blobMediaSource } from "../../src/core/mediaSource";

// Original successes are captured before reset and released afterwards. This
// fixture deliberately bypasses adapters to exercise mounted UI adoption too.
export function clearHistoryResetFixture(client:CoreClient,listeners:Set<(change:CoreChange)=>void>){
 const original={history:client.history,listChats:client.listChats,listChatFolders:client.listChatFolders,listFolderChats:client.listFolderChats,
  listPinnedMessages:client.listPinnedMessages,openCachedMessage:client.openCachedMessage,openCachedMedia:client.openCachedMedia,cachedMediaSource:client.cachedMediaSource};
 let enabled=false,failed=false,generation=1;
 const holds=new Set<string>(),pending:{name:string;finish:()=>void}[]=[],calls:string[]=[];
 const bytes=Uint8Array.from(atob("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGNwaPj/HwAFggK/465+UQAAAABJRU5ErkJggg=="),c=>c.charCodeAt(0));
 const text=()=>`Synthetic reset generation ${generation}`;
 function message(thread:ThreadKey):Message{return {rowKey:"123",messageId:"123",topicId:thread.topicId,direction:"in",senderName:"Synthetic reset sender",sentAt:"0",text:text(),entities:[],
  mediaKind:"photo",attachment:{kind:"photo",name:"Synthetic reset saved image",mime:"image/png",bytes:String(bytes.length),width:1,height:1,durationSeconds:null,hasSpoiler:false},edited:false,deleted:false,delivery:null,replyTo:null};}
 function chat(accountId:string):ChatSummary{return {thread:{accountId,chatId:"chat",topicId:null},title:accountId+" chat",kind:"group",archived:false,pinned:false,muted:false,isForum:true,canPost:true,unreadCount:0,markedUnread:false,lastMessageAt:"0",lastMessagePreview:text(),lastMessageKind:null};}
 function history(thread:ThreadKey,target:string|null=null):HistoryPage{return {historyGeneration:`12:${generation}`,target,ownerContext:{accountId:thread.accountId,sessionId:"a".repeat(32),contextToken:"b".repeat(32)},
  items:[{kind:"message",message:message(thread)},{kind:"gap",gapId:"synthetic-old-gap"}],moreOlder:true,moreNewer:target!==null};}
 function pinned(thread:ThreadKey):PinnedPage{const row=message(thread),preview:PinnedPreview={messageId:row.messageId,topicId:row.topicId,direction:row.direction,sentAt:row.sentAt,senderName:row.senderName,text:row.text,entities:row.entities,mediaKind:row.mediaKind,attachment:row.attachment??null,cachedContext:"synthetic-reset-preview"};return {historyGeneration:`12:${generation}`,thread,items:[preview],nextCursor:"synthetic-old-cursor"};}
 async function project<T>(name:string,value:T):Promise<T>{calls.push(name);if(failed)throw {code:"unavailable"};if(holds.delete(name))await new Promise<void>(finish=>pending.push({name,finish}));return value;}
 const wrapped:typeof original={
  history:params=>enabled?project("history",history(params.thread)):original.history(params),
  listChats:params=>enabled?project("listChats",[chat(params.accountId)]):original.listChats(params),
  listChatFolders:params=>enabled?project("listChatFolders",{accountId:params.accountId,context:"synthetic-reset-folders",status:"cached",items:[{folderId:"reset-folder",title:"Synthetic reset folder",emoticon:null,position:"1",kind:"custom",matching:"generic",isShared:false}]}):original.listChatFolders(params),
  listFolderChats:params=>enabled?project("listFolderChats",{...params,truncated:false,stats:{known:"1",unknown:"0",missingExplicit:"0"},items:[{chat:chat(params.accountId),folderPinned:false}]}):original.listFolderChats(params),
  listPinnedMessages:params=>enabled?project("listPinnedMessages",pinned(params.thread)):original.listPinnedMessages(params),
  openCachedMessage:params=>enabled?project("openCachedMessage",history(params.thread,params.messageId)):original.openCachedMessage(params),
  openCachedMedia:params=>enabled?project("openCachedMedia",{historyGeneration:`12:${generation}`,sessionId:"d".repeat(32),kind:"image",mime:"image/png",byteLength:String(bytes.length)}):original.openCachedMedia(params),
  // Image fixtures use the trusted Blob factory; binaryMediaSource rejects images.
  cachedMediaSource:async descriptor=>{if(!enabled){if(!original.cachedMediaSource)throw {code:"unsupported"};return original.cachedMediaSource(descriptor);}await project("cachedMediaSource",null);return blobMediaSource(descriptor,new Blob([bytes],{type:descriptor.mime}));},
 };
 return {
  resetFixtureEnabled(value:boolean){if(value&&!enabled){for(const name of Object.keys(original) as (keyof typeof original)[])Object.assign(original,{[name]:client[name]});Object.assign(client,wrapped);}else if(!value&&enabled)Object.assign(client,original);enabled=value;failed=false;holds.clear();generation=1;listeners.forEach(listener=>listener({kind:"account",accountId:"Alpha"}));},
  resetFixtureHold(names:string[],reload=false){names.forEach(name=>holds.add(name));if(reload)listeners.forEach(listener=>listener({kind:"account",accountId:"Alpha"}));},
  resetFixtureLoseClear(){failed=true;listeners.forEach(listener=>listener({kind:"reset"}));},
  resetFixtureRelease(){pending.splice(0).forEach(item=>item.finish());},
  resetFixtureRecover(){failed=false;++generation;listeners.forEach(listener=>listener({kind:"account",accountId:"Alpha"}));},
  resetFixtureState:()=>({calls:[...calls],pending:pending.map(item=>item.name),generation}),
 };
}
