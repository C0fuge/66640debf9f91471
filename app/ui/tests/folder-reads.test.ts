import assert from "node:assert/strict";
import test from "node:test";
import type { ChatSummary,CoreChange,CoreClient,FolderCacheView,FolderChatsView,FolderSummary,PluginSummary } from "../src/core";
import { createNativeClient } from "../src/core/adapters/native";
import { isChange } from "../src/core/adapters/client";
import { folderRefreshCapability,folderSession,folderWork,nativeInbox,supportedFolder,validFolderCache,validFolderChats,watchFolders } from "../src/components/folders/folderReads";
const account="owner",folder=(folderId="folder"):FolderSummary=>({folderId,title:"Literal <folder>",emoticon:null,position:"1",kind:"custom",matching:"telegram",isShared:null});
const inbox=():FolderSummary=>({...folder("0"),title:"",position:"2",kind:"default",isShared:false});
const cache=(context="original",status:"cached"|"refreshed"="cached"):FolderCacheView=>({accountId:account,context,status,items:[folder(),inbox()]});
const chat=(chatId="known"):ChatSummary=>({thread:{accountId:account,chatId,topicId:null},title:"Known <chat>",kind:"group",archived:true,pinned:false,muted:null,canPost:null,isForum:null,unreadCount:0,markedUnread:null,lastMessageAt:null,lastMessagePreview:null,lastMessageKind:null});
const page=(context="original",query=""):FolderChatsView=>({accountId:account,folderId:"folder",context,query,items:[{chat:chat(),folderPinned:true}],stats:{known:"1",unknown:"9007199254740993",missingExplicit:"2"},truncated:false});
const core=(values:Partial<CoreClient>)=>values as CoreClient,tick=async()=>{for(let index=0;index<40;++index)await Promise.resolve();};
test("enabled folder capability accepts true and a parameter object, but not false/null/array or missing matching",()=>{
  const plugin=(folders:unknown,matching:unknown)=>({capabilities:{folders,"folders.matching":matching}} as unknown as PluginSummary);
  for(const [folders,matching] of [[true,true],[{},{}],[true,{}],[{},true]])assert.equal(folderRefreshCapability(plugin(folders,matching)),true);
  for(const value of [false,null,undefined,[],"true"])assert.equal(folderRefreshCapability(plugin(value,true)),false);
  assert.equal(folderRefreshCapability(plugin({},undefined)),false);assert.equal(folderRefreshCapability(null),false);
});

test("cache view preserves literal unsupported semantics, nullable sharing, default position and no fabricated remote Inbox",()=>{
  assert.equal(validFolderCache(cache(),account,"cached"),true);assert.equal(validFolderCache({...cache(),context:null,items:[]},account,"cached"),true);
  assert.equal(nativeInbox(inbox()),true);assert.equal(nativeInbox({...inbox(),kind:"custom"}),false);assert.equal(nativeInbox({...inbox(),matching:"generic"}),false);assert.equal(nativeInbox({...inbox(),title:"Custom"}),false);
  const unknown={...folder(),kind:"future",matching:"future"};assert.equal(validFolderCache({...cache(),items:[unknown]},account,"cached"),true);assert.equal(supportedFolder(unknown),false);
  for(const value of [{...cache(),accountId:"other"},{...cache(),status:"refreshed"},{...cache(),context:undefined},{...cache(),items:[folder(),folder()]},
    {...cache(),items:[{...folder(),position:"-1"}]},{...cache(),items:[{...folder(),position:"18446744073709551616"}]},{...cache(),items:[{...folder(),isShared:undefined}]},
    {...cache(),items:[{...folder(),rules:{private:true}}]},{...cache(),items:[{...folder(),title:"é".repeat(2049)}]}])assert.equal(validFolderCache(value,account,"cached"),false);
});
test("complete cache bounds reject malformed suffix and oversized definitions rather than presenting a partial folder bar",()=>{
  const items=Array.from({length:128},(_,index)=>folder(String(index)));assert.equal(validFolderCache({...cache(),items},account,"cached"),true);
  assert.equal(validFolderCache({...cache(),items:[...items,folder("extra")]},account,"cached"),false);
  assert.equal(validFolderCache({...cache(),items:items.map(item=>({...item,title:"x".repeat(4096)}))},account,"cached"),false);
});
test("scoped known chats are original-account cached rows with exact context/query and separate monotonic folder pins",()=>{
  assert.equal(validFolderChats(page(),account,"folder","original",""),true);assert.equal(page().items[0].chat.archived,true);assert.equal(page().items[0].chat.pinned,false);
  const unpinned={chat:chat("second"),folderPinned:false};for(const value of [{...page(),context:"other"},{...page(),query:"changed"},{...page(),folderId:"replacement"},
    {...page(),items:[{chat:{...chat(),thread:{accountId:"foreign",chatId:"known",topicId:null}},folderPinned:false}]},
    {...page(),items:[{chat:{...chat(),thread:{...chat().thread,topicId:"fake-topic"}},folderPinned:false}]},
    {...page(),items:[unpinned,page().items[0]]},{...page(),items:[page().items[0],page().items[0]]},{...page(),stats:{...page().stats,unknown:"-0"}},
    {...page(),stats:{...page().stats,missingExplicit:2}},{...page(),stats:{...page().stats,known:"0"}},{...page(),truncated:undefined}])assert.equal(validFolderChats(value,account,"folder","original",""),false);
  assert.equal(validFolderChats({...page(),items:[],stats:{known:"0",unknown:"3",missingExplicit:"4"}},account,"folder","original",""),true,"unknown/missing do not fabricate known rows");
});
test("offline initial cache read waits for actual subscription and never invokes native refresh",async()=>{
  let calls=0,refreshes=0;const client=core({subscribe:async()=>()=>{},listChatFolders:async()=>{++calls;return cache();},refreshChatFolders:async()=>{++refreshes;return cache("new","refreshed");}}),session=folderSession(client,account);
  const watch=watchFolders(client,account,session,()=>{},()=>false);await tick();assert.equal(calls,1);assert.equal(refreshes,0);assert.equal(session.snapshot().cache?.status,"cached");await watch.refresh();assert.equal(refreshes,0);watch.dispose();
});
test("delayed/rejected watch setup cannot start cached or native reads, and late disposed setup releases its watcher",async()=>{
  let finish!:(stop:()=>void)=>void,calls=0,stops=0;const client=core({subscribe:()=>new Promise(resolve=>{finish=resolve;}),listChatFolders:async()=>{++calls;return cache();},refreshChatFolders:async()=>{++calls;return cache("new","refreshed");}}),session=folderSession(client,account);
  const watch=watchFolders(client,account,session,()=>{},()=>true);session.reloadCached();await watch.refresh();assert.equal(calls,0);watch.dispose();finish(()=>{++stops;});await tick();assert.equal(stops,1);assert.equal(calls,0);
  const denied=watchFolders({...client,subscribe:async()=>{throw Error("private");}},account,folderSession(client,account),()=>{},()=>true);await tick();await denied.refresh();assert.equal(denied.snapshot().failed,true);assert.equal(calls,0);denied.dispose();
});
test("own committed folders event is soft: it coalesces local work without invalidating a valid guarded refresh result",async()=>{
  let listener!:(change:CoreChange)=>void,finish!:(value:FolderCacheView)=>void,calls=0,refreshes=0;const client=core({subscribe:async next=>{listener=next;return()=>{};},listChatFolders:async()=>{++calls;return cache();},refreshChatFolders:()=>{++refreshes;return new Promise(resolve=>{finish=resolve;});}}),session=folderSession(client,account),watch=watchFolders(client,account,session,()=>{},()=>true);await tick();
  const pending=watch.refresh();listener({kind:"folders",accountId:account});listener({kind:"folders",accountId:account});assert.equal(session.snapshot().refreshBusy,true);assert.equal(calls,1);
  finish(cache("new","refreshed"));await pending;await tick();assert.equal(session.snapshot().cache?.context,"new");assert.equal(session.snapshot().cache?.status,"refreshed");assert.equal(calls,1);assert.equal(refreshes,1);watch.dispose();
});
test("a cached reply started before guarded refresh cannot downgrade its newer context or refreshed status",async()=>{
  let finish!:(value:FolderCacheView)=>void,calls=0;const client=core({subscribe:async()=>()=>{},listChatFolders:async()=>++calls===1?cache():new Promise(resolve=>{finish=resolve;}),refreshChatFolders:async()=>cache("new","refreshed")}),session=folderSession(client,account),watch=watchFolders(client,account,session,()=>{},()=>true);await tick();session.reloadCached();await tick();assert.equal(session.snapshot().cacheBusy,true);
  await watch.refresh();assert.equal(session.snapshot().cache?.context,"new");finish(cache());await tick();assert.equal(session.snapshot().cache?.context,"new");assert.equal(session.snapshot().cache?.status,"refreshed");watch.dispose();
});
test("lifecycle account reset revokes late native result while preferences are not a read or a new generation",async()=>{
  let listener!:(change:CoreChange)=>void,finish!:(value:FolderCacheView)=>void,calls=0;const client=core({subscribe:async next=>{listener=next;return()=>{};},listChatFolders:async()=>{++calls;return cache();},refreshChatFolders:()=>new Promise(resolve=>{finish=resolve;})}),session=folderSession(client,account),watch=watchFolders(client,account,session,()=>{},()=>true);await tick();listener({kind:"preferences"});assert.equal(calls,1);
  const pending=watch.refresh();listener({kind:"account",accountId:account});finish(cache("late","refreshed"));await pending;await tick();assert.equal(session.snapshot().cache?.status,"cached");assert.notEqual(session.snapshot().cache?.context,"late");assert.equal(session.snapshot().refreshNotice,"");watch.dispose();
});
test("local query changes coalesce only the latest scope while held real member admission stays occupied",async()=>{
  let finish!:(value:FolderChatsView)=>void;const queries:string[]=[],client=core({subscribe:async()=>()=>{},listChatFolders:async()=>cache(),listFolderChats:params=>{queries.push(params.query);return queries.length===1?new Promise(resolve=>{finish=resolve;}):Promise.resolve(page(params.context,params.query));}}),session=folderSession(client,account),watch=watchFolders(client,account,session,()=>{},()=>false);await tick();session.scope("folder","first");await tick();session.scope("folder","second");session.scope("folder","last");assert.equal(queries.length,1);assert.equal(session.snapshot().membersBusy,true);
  finish(page("original","first"));await tick();assert.deepEqual(queries,["first","last"]);assert.equal(session.snapshot().members?.query,"last");assert.equal(session.snapshot().members?.items[0].chat.archived,true);watch.dispose();
});
test("unknown context and overlong query never fabricate a local empty result or call scoped/native APIs",async()=>{
  let calls=0;const client=core({subscribe:async()=>()=>{},listChatFolders:async()=>({...cache(),context:null}),listFolderChats:async()=>{++calls;return page();}}),session=folderSession(client,account),watch=watchFolders(client,account,session,()=>{},()=>false);session.scope("folder","");await tick();assert.equal(calls,0);assert.equal(session.snapshot().members,null);watch.dispose();
  const full={...client,listChatFolders:async()=>cache()},next=folderSession(full,account),ready=watchFolders(full,account,next,()=>{},()=>false);await tick();next.scope("folder","é".repeat(2049));await tick();assert.equal(calls,0);assert.equal(next.snapshot().members,null);assert.match(next.snapshot().memberNotice,/too long/);ready.dispose();
});
test("real pending cache and refresh lanes survive disposed/new account views and old receipts cannot populate replacement sessions",async()=>{
  let finish!:(value:FolderCacheView)=>void,calls=0;const client=core({subscribe:async()=>()=>{},listChatFolders:async()=>{++calls;return cache();},refreshChatFolders:()=>new Promise(resolve=>{finish=resolve;})}),old=folderSession(client,account),first=watchFolders(client,account,old,()=>{},()=>true);await tick();const pending=first.refresh();first.dispose();
  const replacement=folderSession(client,account),second=watchFolders(client,account,replacement,()=>{},()=>true);await tick();assert.equal(calls,1);assert.equal(replacement.snapshot().refreshBusy,true);finish(cache("late","refreshed"));await pending;await tick();assert.equal(calls,2);assert.equal(replacement.snapshot().cache?.status,"cached");assert.notEqual(replacement.snapshot().cache?.context,"late");second.dispose();
});
test("shared four actual folder lanes never queue a fifth native call or release a canceled view's admission early",async()=>{
  const releases:((value:string)=>void)[]=[],work=folderWork(core({})),read=(id:string,kind:"cache"|"members"|"refresh")=>work.run(id,kind,()=>true,()=>new Promise<string>(resolve=>releases.push(resolve)));
  const held=[read("one","cache"),read("one","members"),read("one","refresh"),read("two","cache")];assert.equal(await read("one","refresh"),null);await assert.rejects(read("two","refresh"));assert.equal(releases.length,4);releases.forEach(release=>release("settled"));await Promise.all(held);assert.equal(work.busy("one","refresh"),false);
});
test("folders event and exact three adapters are read-only, with no altered legacy listChats wire shape",async()=>{
  assert.equal(isChange({kind:"folders",accountId:account}),true);assert.equal(isChange({kind:"folders",accountId:""}),false);assert.equal(isChange({kind:"folders",accountId:1}),false);
  const calls:unknown[]=[],client=createNativeClient(async(_,args)=>{const request=JSON.parse(args.raw as string);calls.push(request);return {ok:true,value:request.method==="listChats"?[]:null};});await client.listChatFolders({accountId:account});await client.refreshChatFolders({accountId:account,context:"original"});await client.listFolderChats({accountId:account,folderId:"folder",context:"original",query:" literal "});await client.listChats({accountId:account,archived:null});
  assert.deepEqual(calls,[{method:"listChatFolders",params:{accountId:account}},{method:"refreshChatFolders",params:{accountId:account,context:"original"}},{method:"listFolderChats",params:{accountId:account,folderId:"folder",context:"original",query:" literal "}},{method:"listChats",params:{accountId:account,archived:null}}]);
  const lost=createNativeClient(async()=>{throw Error("private");});for(const read of [()=>lost.listChatFolders({accountId:account}),()=>lost.refreshChatFolders({accountId:account,context:"original"}),()=>lost.listFolderChats({accountId:account,folderId:"folder",context:"original",query:""})])await assert.rejects(read(),error=>(error as {outcomeUnknown?:boolean}).outcomeUnknown===undefined);
});
