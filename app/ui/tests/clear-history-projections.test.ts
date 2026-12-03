import assert from "node:assert/strict";
import test from "node:test";
import type { CoreChange,CoreClient,HistoryPage,MediaSearchPage,PinnedPage,PinnedPreview,SearchPage,ThreadKey } from "../src/core";
import { createClient } from "../src/core/adapters/client";
import { cachedSearch,watchCachedSearch } from "../src/components/thread/cachedSearch";
import { pinnedPages,watchPinned } from "../src/components/thread/pinnedPages";
import { sharedMedia,watchMedia } from "../src/components/thread/sharedMedia";
import { previewNavigation } from "../src/components/thread/previewNavigation";
import { validCachedMedia,binaryMediaSource,validMediaResource } from "../src/core/mediaSource";
const thread:ThreadKey={accountId:"account",chatId:"42",topicId:null};
const tick=async()=>{for(let index=0;index<10;++index)await Promise.resolve();};
const preview:PinnedPreview={messageId:"123",topicId:null,direction:"in",sentAt:"0",senderName:null,text:"Synthetic cached preview",entities:[],mediaKind:null,attachment:null};
const pinned:PinnedPage={thread,items:[preview],nextCursor:"cursor-one"};
const media:MediaSearchPage={...pinned,kind:"photo",query:null};
const search:SearchPage={hits:[{thread,messageId:"123",sentAt:"0",snippet:"Synthetic cached snippet",snippetHighlights:[]}],nextOffset:32,context:"cached-context",invalidFilters:[]};
function partialCoreClient(methods:Partial<CoreClient>):CoreClient{return Object.assign(createClient(async()=>{throw Error("Unexpected core request");},async()=>()=>{}),methods);}

test("committed clear discards search/pin/media cursors and items while retaining actual pending requests",async()=>{
 const listeners=new Set<(change:CoreChange)=>void>();let hold=false,finishPins!:(p:PinnedPage)=>void,finishMedia!:(p:MediaSearchPage)=>void,finishSearch!:(p:SearchPage)=>void;
 const client=partialCoreClient({subscribe:async(listener:(change:CoreChange)=>void)=>{listeners.add(listener);return()=>{listeners.delete(listener);};},
  listPinnedMessages:async()=>hold?new Promise<PinnedPage>(resolve=>{finishPins=resolve;}):structuredClone(pinned),
  searchMedia:async()=>hold?new Promise<MediaSearchPage>(resolve=>{finishMedia=resolve;}):structuredClone(media),
  search:async()=>hold?new Promise<SearchPage>(resolve=>{finishSearch=resolve;}):structuredClone(search),
 });
 const pins=pinnedPages(client,thread),gallery=sharedMedia(client,thread,"photo"),saved=cachedSearch(client,thread);saved.configure("Synthetic");
 const pw=watchPinned(client,thread,pins,()=>{},()=>true),mw=watchMedia(client,thread,gallery,()=>{},()=>true),sw=watchCachedSearch(client,thread,saved,()=>{});await tick();await mw.read(true);await sw.read(true);
 assert.equal(pins.snapshot().items.length,1);assert.equal(gallery.snapshot().items.length,1);assert.equal(saved.snapshot().items.length,1);
 hold=true;const p=pw.read(false),m=mw.read(false),s=sw.read(false);assert.equal(pins.snapshot().busy,true);
 listeners.forEach(listener=>listener({kind:"historyClear",accountId:"other",chatId:"42"}));assert.equal(saved.snapshot().items.length,1,"another account is preserved");
 listeners.forEach(listener=>listener({kind:"historyClear",accountId:"account",chatId:"42"}));
 for(const state of [pins.snapshot(),gallery.snapshot(),saved.snapshot()]){assert.equal(state.items.length,0);assert.equal(state.stale,true);assert.equal(state.busy,true);}
 assert.equal(pins.snapshot().more,false);assert.equal(gallery.snapshot().more,false);assert.equal(saved.snapshot().more,false);
 finishPins({...pinned,items:[{...preview,messageId:"122"}],nextCursor:null});finishMedia({...media,nextCursor:null});finishSearch({...search,nextOffset:null});await Promise.all([p,m,s]);
 for(const state of [pins.snapshot(),gallery.snapshot(),saved.snapshot()]){assert.equal(state.items.length,0);assert.equal(state.loaded,false);assert.equal(state.busy,false);}
 pw.dispose();mw.dispose();sw.dispose();
});
test("old navigation result cannot restore target, page gaps or focus after committed clear",async()=>{
 let listener!:(change:CoreChange)=>void,finish!:(page:HistoryPage)=>void,adoptions=0;
 const client=partialCoreClient({subscribe:async(callback:(change:CoreChange)=>void)=>{listener=callback;return()=>{};},openCachedMessage:()=>new Promise<HistoryPage>(resolve=>{finish=resolve;})});
 const navigation=previewNavigation(client,thread);await client.subscribe(change=>{if(change.kind==="historyClear")navigation.invalidate();});
 const request=navigation.open("123","cached-context",()=>true,()=>{++adoptions;});assert.equal(navigation.busy(),true);listener({kind:"historyClear",accountId:"account",chatId:"42"});assert.equal(navigation.busy(),true);
 finish({target:"123",ownerContext:{accountId:"account",sessionId:"old",contextToken:"old"},items:[{kind:"gap",gapId:"old-gap"}],moreOlder:true,moreNewer:true});await request;assert.equal(adoptions,0);assert.equal(navigation.busy(),false);
});
test("safe cached media descriptor carries generation and binds the live source to that exact generation",()=>{
 const descriptor={sessionId:"a".repeat(32),kind:"audio" as const,mime:"audio/wav",byteLength:"5",historyGeneration:"12:1"};assert.equal(validCachedMedia(descriptor),true);
 const source=binaryMediaSource(descriptor,new Uint8Array(5));assert.equal(validMediaResource(source,descriptor),true);assert.equal(validMediaResource(source,{...descriptor,historyGeneration:"12:2"}),false);source.dispose();
 assert.equal(validCachedMedia({...descriptor,historyGeneration:"12:01"}),false);assert.equal(validCachedMedia({...descriptor,nativeProof:"secret"}),false);
});
test("sidebar and folder preview responses admitted before clear cannot restore a previous preview",async()=>{
 let listener!:(change:CoreChange)=>void,finish!:(value:unknown)=>void;
 const client=createClient(()=>new Promise(resolve=>{finish=resolve;}),async callback=>{listener=callback;return()=>{};});const stop=await client.subscribe(()=>{});
 const list=client.listChats({accountId:"account",archived:null});listener({kind:"historyClear",accountId:"account",chatId:"42"});finish({ok:true,value:[{lastMessagePreview:"Old cached text"}]});await assert.rejects(list,{code:"conflict"});
 const folder=client.listFolderChats({accountId:"account",folderId:"folder",context:"cached",query:""});listener({kind:"historyClear",accountId:"account",chatId:"42"});finish({ok:true,value:{items:[{chat:{lastMessagePreview:"Old cached text"}}]}});await assert.rejects(folder,{code:"conflict"});stop();
});
