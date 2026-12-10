import { validChatPreviewFields } from "../../core/chatPreview";
import type { ChatSummary,CoreClient,FolderCacheView,FolderChatsView,FolderSummary,PluginSummary } from "../../core";
import { isObject } from "../../core/adapters/client";
import { failureCode,failureText } from "../thread/shared";
const bytes=(value:string)=>new TextEncoder().encode(value).length;
const unicode=(value:string)=>!/[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/u.test(value);
const text=(value:unknown,max:number):value is string=>typeof value==="string"&&value.length<=max&&unicode(value)&&bytes(value)<=max;
const id=(value:unknown):value is string=>text(value,256)&&value.length>0;
export const folderContext=(value:unknown):value is string=>text(value,4096)&&value.length>0;
export const folderQuery=(value:string)=>text(value,4096);
export function folderRefreshCapability(plugin:PluginSummary|null|undefined){
  const has=(key:string)=>plugin?.capabilities?.[key]===true||isObject(plugin?.capabilities?.[key]);
  return has("folders")&&has("folders.matching");
}
const uint=(value:unknown):value is string=>typeof value==="string"&&/^(0|[1-9]\d{0,19})$/.test(value)&&BigInt(value)<=18446744073709551615n;
const millis=(value:unknown)=>typeof value==="string"&&/^(0|-[1-9]\d{0,18}|[1-9]\d{0,18})$/.test(value)&&BigInt(value)>=-9223372036854775808n&&BigInt(value)<=9223372036854775807n;
const nullableBool=(value:unknown)=>value===null||typeof value==="boolean";
const bounded=(value:unknown,max:number)=>{try{return bytes(JSON.stringify(value))<=max;}catch{return false;}};
export const nativeInbox=(folder:FolderSummary)=>folder.folderId==="0"&&folder.kind==="default"&&folder.matching==="telegram"&&folder.title===""&&folder.isShared===false;
export const supportedFolder=(folder:FolderSummary)=>["custom","chatlist"].includes(folder.kind)&&["generic","telegram"].includes(folder.matching);
export function validFolderCache(value:unknown,accountId:string,status:"cached"|"refreshed"):value is FolderCacheView{
  if(!isObject(value)||Object.keys(value).length!==4||value.accountId!==accountId||value.status!==status||!(value.context===null||folderContext(value.context))
    ||!Array.isArray(value.items)||value.items.length>128||!bounded(value,256*1024))return false;
  const seen=new Set<string>();return value.items.every(row=>{
    if(!isObject(row)||Object.keys(row).length!==7||!id(row.folderId)||seen.has(row.folderId)||!text(row.title,4096)||!(row.emoticon===null||text(row.emoticon,256))
      ||!(row.position===null||uint(row.position))||!id(row.kind)||!id(row.matching)||!nullableBool(row.isShared))return false;
    seen.add(row.folderId);return true;
  });
}
function chat(value:unknown,accountId:string):value is ChatSummary{
  return isObject(value)&&isObject(value.thread)&&value.thread.accountId===accountId&&id(value.thread.chatId)&&value.thread.topicId===null
    &&(value.title===null||text(value.title,1024*1024))&&id(value.kind)&&typeof value.archived==="boolean"
    &&[value.pinned,value.muted,value.canPost,value.isForum,value.markedUnread].every(nullableBool)
    &&typeof value.unreadCount==="number"&&Number.isSafeInteger(value.unreadCount)&&value.unreadCount>=0
    &&[value.unreadMentions,value.unreadReactions].every(count=>count===undefined||typeof count==="number"&&Number.isSafeInteger(count)&&count>=0)
    &&validChatPreviewFields(value)&&(value.lastMessageAt===null||millis(value.lastMessageAt))&&[value.lastMessagePreview,value.lastMessageKind].every(value=>value===null||text(value,1024*1024));
}
export function validFolderChats(value:unknown,accountId:string,folderId:string,context:string,query:string):value is FolderChatsView{
  if(!isObject(value)||Object.keys(value).length!==7||value.accountId!==accountId||value.folderId!==folderId||value.context!==context||value.query!==query
    ||typeof value.truncated!=="boolean"||!isObject(value.stats)||Object.keys(value.stats).length!==3||![value.stats.known,value.stats.unknown,value.stats.missingExplicit].every(uint)
    ||!Array.isArray(value.items)||value.items.length>200||!bounded(value,1024*1024)||BigInt(value.stats.known as string)<BigInt(value.items.length))return false;
  let unpinned=false;const seen=new Set<string>();return value.items.every(row=>{
    if(!isObject(row)||Object.keys(row).length!==2||typeof row.folderPinned!=="boolean"||!chat(row.chat,accountId)||seen.has(row.chat.thread.chatId)||row.folderPinned&&unpinned)return false;
    if(!row.folderPinned)unpinned=true;seen.add(row.chat.thread.chatId);return true;
  });
}
// Every explicit native definitions read consumes the previous management view.
const nativeViews=new WeakMap<CoreClient,Map<string,Set<()=>void>>>();
export function watchNativeFolderView(client:CoreClient,accountId:string,listener:()=>void){
  let accounts=nativeViews.get(client);if(!accounts){accounts=new Map();nativeViews.set(client,accounts);}
  let listeners=accounts.get(accountId);if(!listeners){listeners=new Set();accounts.set(accountId,listeners);}listeners.add(listener);
  return()=>{listeners!.delete(listener);};
}
export function invalidateNativeFolderView(client:CoreClient,accountId:string){nativeViews.get(client)?.get(accountId)?.forEach(listener=>listener());}
type Kind="cache"|"members"|"refresh";
const ledgers=new WeakMap<CoreClient,ReturnType<typeof createWork>>();
export function folderWork(client:CoreClient){let work=ledgers.get(client);if(!work){work=createWork();ledgers.set(client,work);}return work;}
function createWork(){
  const pending=new Set<string>(),listeners=new Set<(accountId:string)=>void>(),key=(accountId:string,kind:Kind)=>JSON.stringify([accountId,kind]);
  return {busy:(accountId:string,kind:Kind)=>pending.has(key(accountId,kind)),subscribe(listener:(accountId:string)=>void){listeners.add(listener);return()=>{listeners.delete(listener);};},
    async run<T>(accountId:string,kind:Kind,current:()=>boolean,read:()=>Promise<T>):Promise<T|null>{
      const identity=key(accountId,kind);if(pending.has(identity)||!current())return null;if(pending.size>=4)throw {code:"conflict"};pending.add(identity);listeners.forEach(listener=>listener(accountId));
      try{const value=await read();return current()?value:null;}finally{pending.delete(identity);listeners.forEach(listener=>listener(accountId));}
    },
  };
}
export function folderSession(client:CoreClient,accountId:string){
  const work=folderWork(client),listeners=new Set<()=>void>(),changed=()=>listeners.forEach(listener=>listener());
  let hard=0,cacheEpoch=0,memberEpoch=0,cache:FolderCacheView|null=null,members:FolderChatsView|null=null,cacheStale=true,cacheNeeded=true,membersNeeded=false;
  let selected:string|null=null,query="",cacheNotice="",memberNotice="",refreshNotice="",refreshing=false;
  function clearMembers(){++memberEpoch;members=null;memberNotice="";membersNeeded=selected!==null;}
  function adopt(value:FolderCacheView){cache=value;cacheStale=false;clearMembers();}
  return {subscribe(listener:()=>void){listeners.add(listener);return()=>{listeners.delete(listener);};},
    snapshot:()=>({cache,members,cacheStale,cacheNotice,memberNotice,refreshNotice,selected,query,cacheNeeded,membersNeeded,
      cacheBusy:work.busy(accountId,"cache"),membersBusy:work.busy(accountId,"members"),refreshBusy:refreshing||work.busy(accountId,"refresh")}),
    invalidate(){++hard;++cacheEpoch;cache=null;cacheStale=true;cacheNeeded=true;cacheNotice="";refreshNotice="";clearMembers();changed();},
    folderChanged(){++cacheEpoch;cacheStale=true;cacheNeeded=true;clearMembers();changed();},
    scope(folderId:string|null,nextQuery:string){if(folderId!==selected||nextQuery!==query){selected=folderId;query=nextQuery;clearMembers();changed();}},
    reloadCached(){cacheNeeded=true;changed();},
    membersChanged(){if(selected!==null){clearMembers();changed();}},
    async readCache(){
      if(work.busy(accountId,"cache")||work.busy(accountId,"refresh")||refreshing)return;
      cacheNeeded=false;const epoch=++cacheEpoch,original=hard;cacheNotice="";changed();
      try{const value=await work.run(accountId,"cache",()=>original===hard&&epoch===cacheEpoch,()=>client.listChatFolders({accountId}));if(value===null||original!==hard||epoch!==cacheEpoch)return;
        if(!validFolderCache(value,accountId,"cached"))throw {code:"internal"};adopt(value);
      }catch(cause){if(original===hard&&epoch===cacheEpoch){cacheStale=true;cacheNotice=failureText(cause);}}
      finally{changed();}
    },
    async readMembers(){
      if(work.busy(accountId,"members")||work.busy(accountId,"refresh")||refreshing||cacheStale||!folderContext(cache?.context)||selected===null)return;
      const folderId=selected,context=cache.context,requested=query,original=hard,epoch=++memberEpoch;membersNeeded=false;members=null;memberNotice="";
      if(!folderQuery(requested)){memberNotice="Chat search is too long.";changed();return;}
      if(!cache.items.some(row=>row.folderId===folderId)){changed();return;}
      changed();try{const value=await work.run(accountId,"members",()=>original===hard&&epoch===memberEpoch,()=>client.listFolderChats({accountId,folderId,context,query:requested}));
        if(value===null||original!==hard||epoch!==memberEpoch)return;if(!validFolderChats(value,accountId,folderId,context,requested))throw {code:"internal"};members=value;
      }catch(cause){if(original===hard&&epoch===memberEpoch)memberNotice=failureCode(cause)==="unsupported"?"Matching this folder is not supported with the saved data.":failureText(cause);}
      finally{changed();}
    },
    async refresh(current:()=>boolean){
      if(refreshing||work.busy(accountId,"refresh")||cacheStale||!folderContext(cache?.context)||!current())return;
      const context=cache.context,original=hard;refreshing=true;++cacheEpoch;cacheNeeded=false;refreshNotice="";clearMembers();changed();
      invalidateNativeFolderView(client,accountId);
      const active=()=>original===hard&&current();
      try{const value=await work.run(accountId,"refresh",active,()=>client.refreshChatFolders({accountId,context}));if(value===null||!active())return;
        if(!validFolderCache(value,accountId,"refreshed"))throw {code:"internal"};++cacheEpoch;cacheNeeded=false;adopt(value);refreshNotice="Folder definitions refreshed from the messenger.";
      }catch(cause){if(active())refreshNotice=failureText(cause);}
      finally{refreshing=false;changed();}
    },
  };
}
export function watchFolders(client:CoreClient,accountId:string,session:ReturnType<typeof folderSession>,changed:()=>void,canRefresh:()=>boolean){
  let disposed=false,watching=false,failed=false,stop:(()=>void)|undefined;
  function pump(){if(disposed||!watching)return;const state=session.snapshot();if(state.refreshBusy)return;
    if(state.cacheNeeded&&!state.cacheBusy){void session.readCache();return;}
    if(!state.cacheStale&&state.membersNeeded&&!state.membersBusy&&folderContext(state.cache?.context))void session.readMembers();
  }
  const unwatch=folderWork(client).subscribe(id=>{if(!disposed&&id===accountId){changed();pump();}}),unstate=session.subscribe(()=>{if(!disposed){changed();pump();}});
  void(async()=>{try{const unsubscribe=await client.subscribe(change=>{
    if(disposed)return;if(change.kind==="folders"&&change.accountId===accountId)session.folderChanged();
    else if(change.kind==="composerDraft"&&change.accountId===accountId&&change.topicId===null)session.membersChanged();
    else if(change.kind==="reset"||change.kind==="inventory"||change.kind==="storageUnavailable"||(change.kind==="account"||change.kind==="historyClear")&&change.accountId===accountId)session.invalidate();
  });if(disposed){unsubscribe();return;}stop=unsubscribe;watching=true;changed();pump();}
  catch{if(!disposed){failed=true;watching=false;session.invalidate();changed();}}})();
  return {snapshot:()=>({watching,failed}),pump,
    refresh(){if(disposed||!watching||!canRefresh())return Promise.resolve();return session.refresh(()=>!disposed&&watching&&canRefresh());},
    dispose(){disposed=true;watching=false;session.invalidate();stop?.();unwatch();unstate();},
  };
}
