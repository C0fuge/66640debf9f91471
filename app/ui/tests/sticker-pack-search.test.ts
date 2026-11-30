import assert from "node:assert/strict";
import test from "node:test";
import type { CoreClient,CoreChange,StickerPackChoices,StickerPackSearch,StickerSendTarget } from "../src/core";
import { stickerPacks,validPackSearch,validStickerPackQuery } from "../src/components/accounts/stickerPacks";
import { watchStickerCatalog } from "../src/components/accounts/stickerCatalogReads";
import { stickerWork } from "../src/components/accounts/stickerChoices";
const accountId="owner",pack={packId:"original-search-p",title:"Literal <found> 😀",shortName:null,count:"18446744073709551615",installed:false};
const view=(query=" literal query "):StickerPackSearch=>({accountId,query,items:[{...pack}],coverage:"prefix",packContext:"original-query-proof"});
const detail=():StickerPackChoices=>({accountId,pack:{...pack},items:[{stickerId:"actual-detail-d",emoji:null,format:"static",width:null,height:null}],coverage:"prefix",clipContext:null,actionContext:null,previewContext:"preview",sendContext:null,managementContext:"manage"});
const core=(value:Partial<CoreClient>)=>value as CoreClient,tick=async()=>{for(let i=0;i<30;++i)await Promise.resolve();};
test("query is exact nonempty scalar Unicode within8192UTF8 bytes, without whitespace/case normalization",()=>{
  for(const value of [" "," a ","Я".repeat(4096),"😀".repeat(2048)])assert.equal(validStickerPackQuery(value),true);
  for(const value of ["","\ud800","\udc00","Я".repeat(4097),"😀".repeat(2049),null])assert.equal(validStickerPackQuery(value),false);
});
test("search exact five-field projection preserves false/null and literal query; hidden suffix and byte overflow refuse whole",()=>{
  const query=" literal query ";assert.equal(validPackSearch(view(),accountId,query),true);assert.equal(validPackSearch({...view(),packContext:null},accountId,query),true);
  for(const value of [{...view(),query:query.trim()},{...view(),packContext:undefined},{...view(),accountId:"other"},{...view(),source:"installed"},{...view(),coverage:"complete"},
    {...view(),items:[pack,pack]},{...view(),items:[{...pack,installed:undefined}]},{...view(),items:[{...pack,count:"18446744073709551616"}]}])assert.equal(validPackSearch(value,accountId,query),false);
  const rows=Array.from({length:200},(_,index)=>({...pack,packId:String(index)}));assert.equal(validPackSearch({...view(),items:rows},accountId,query),true);
  assert.equal(validPackSearch({...view(),items:[...rows,{...pack,packId:"extra"}]},accountId,query),false);
  assert.equal(validPackSearch({...view(),items:rows.map(row=>({...row,title:"x".repeat(4096)}))},accountId,query),false);
});
test("editing/selecting/local paging does no IO; explicit search never becomes installed membership",async()=>{
  const queries:string[]=[],session=stickerPacks(core({searchStickerPacks:async input=>{queries.push(input.query);return {...view(input.query),items:Array.from({length:70},(_,i)=>({...pack,packId:String(i)}))};}}),accountId);
  session.chooseSource("search");session.setQuery(" A ");session.setQuery(" B ");session.setQuery(" A ");assert.deepEqual(queries,[]);assert.equal(session.snapshot().list,null);
  await session.search();assert.deepEqual(queries,[" A "]);assert.equal(session.snapshot().search!.query," A ");assert.equal(session.snapshot().list,null);assert.equal(session.snapshot().packShown,32);
  session.morePacks();assert.equal(session.snapshot().packShown,64);assert.equal(queries.length,1);session.chooseSource("installed");assert.equal(session.snapshot().search,null);assert.equal(session.snapshot().query," A ");assert.equal(queries.length,1);
});
test("Open sends original search p/context plus captured genuine target without a fake installed read or renewed proof",async()=>{
  const calls:unknown[]=[],target:StickerSendTarget={thread:{accountId,chatId:"original",topicId:"topic"},replyTo:null},saved=structuredClone(target);
  const session=stickerPacks(core({searchStickerPacks:async input=>view(input.query),getStickerPackChoices:async request=>{calls.push(request);return {...detail(),sendContext:"target-send"};}}),accountId,target);
  target.thread.chatId="replacement";session.setQuery(" A ");await session.search();const row=session.snapshot().search!.items[0];await session.open({...row});assert.equal(calls.length,0);
  await session.open(row);assert.deepEqual(calls,[{accountId,packId:row.packId,packContext:"original-query-proof",sendTarget:saved}]);assert.equal(session.snapshot().list,null);
  const current=session.sendCurrent(session.snapshot().detail!.items[0]);assert.equal(current(),true);session.previous();assert.equal(current(),false);await session.open(row);assert.equal(calls.length,2,"own send does not renew or replace reusable search receipt on explicit detail refresh");
});
test("held A→B→A search cannot adopt or release actual admission early; another explicit search is required",async()=>{
  let finish!:(value:StickerPackSearch)=>void,calls=0;const session=stickerPacks(core({searchStickerPacks:()=>{++calls;return new Promise(resolve=>{finish=resolve;});}}),accountId);
  session.setQuery("A");const held=session.search();session.setQuery("B");session.setQuery("A");await session.search();assert.equal(calls,1);assert.equal(session.snapshot().busy,true);finish(view("A"));await held;
  assert.equal(session.snapshot().search,null);assert.equal(session.snapshot().busy,false);const fresh=session.search();assert.equal(calls,2);finish(view("A"));await fresh;assert.equal(session.snapshot().search!.query,"A");
});
test("held original Open is fenced by query/source changes even when the next source reuses identical literal IDs",async()=>{
  let finish!:(value:StickerPackChoices)=>void,opens=0;const session=stickerPacks(core({searchStickerPacks:async input=>view(input.query),getStickerPackChoices:()=>{++opens;return new Promise(resolve=>{finish=resolve;});},listInstalledStickerPacks:async()=>({accountId,items:[{...pack}],coverage:"prefix",packContext:"distinct-installed-proof"})}),accountId);
  session.setQuery("A");await session.search();const old=session.snapshot().search!.items[0],held=session.open(old);session.chooseSource("installed");finish(detail());await held;assert.equal(session.snapshot().detail,null);
  await session.read();await session.open(old);assert.equal(opens,1,"same p text is not renewed by a different source row");assert.equal(session.snapshot().list!.packContext,"distinct-installed-proof");
});
test("favorite/manage admission revokes query receipt and held search without automatic requery or old-row healing",async()=>{
  let finish!:(value:StickerPackSearch)=>void,queries=0;const client=core({subscribe:async()=>()=>{},searchStickerPacks:()=>{++queries;return new Promise(resolve=>{finish=resolve;});},setStickerPackInstalled:async()=>null});
  const session=stickerPacks(client,accountId),watch=watchStickerCatalog(client,accountId,session,()=>{},()=>true,()=>{},true);await tick();session.setQuery("A");const held=watch.run(()=>session.search());
  await stickerWork(client).setPack({accountId,packId:pack.packId,managementContext:"actual-proof",installed:true},()=>true);finish(view("A"));await held;assert.equal(session.snapshot().search,null);assert.equal(session.snapshot().query,"A");assert.equal(queries,1);watch.dispose();
});
test("watch before explicit search, failed watch, and actual Close/A→B→A pending lane never auto-query",async()=>{
  let finish!:(value:StickerPackSearch)=>void,queries=0,changes=0;const client=core({subscribe:async()=>()=>{},searchStickerPacks:()=>{++queries;return new Promise(resolve=>{finish=resolve;});}}),old=stickerPacks(client,accountId),one=watchStickerCatalog(client,accountId,old,()=>{},()=>true);
  old.setQuery("A");await one.run(()=>old.search());assert.equal(queries,0);await tick();const held=one.run(()=>old.search());one.dispose();
  const next=stickerPacks(client,accountId),two=watchStickerCatalog(client,accountId,next,()=>{++changes;},()=>true);next.setQuery("A");await tick();await two.run(()=>next.search());assert.equal(queries,1);assert.equal(next.snapshot().busy,true);const before=changes;finish(view("A"));await held;assert.ok(changes>before);assert.equal(next.snapshot().search,null);two.dispose();
  const failed=watchStickerCatalog({...client,subscribe:async()=>{throw Error("private");}},accountId,next,()=>{},()=>true);await tick();await failed.run(()=>next.search());assert.equal(queries,1);assert.equal(failed.snapshot().failed,true);failed.dispose();
});
test("bad echo/refusal never becomes empty success or causes retry; adapter preserves query and read-only failure",async()=>{
  let queries=0;const session=stickerPacks(core({searchStickerPacks:async()=>{++queries;return view("wrong");}}),accountId);session.setQuery("A");await session.search();assert.equal(queries,1);assert.equal(session.snapshot().search,null);assert.notEqual(session.snapshot().notice,"");
  const {createClient}=await import("../src/core/adapters/client"),calls:unknown[]=[];const client=createClient(async request=>{calls.push(request);throw Error("private");},async()=>()=>{});
  await assert.rejects(client.searchStickerPacks({accountId,query:" A "}),cause=>typeof cause==="object"&&cause!==null&&"code" in cause&&cause.code==="unavailable"&&!("outcomeUnknown" in cause));assert.deepEqual(calls,[{method:"searchStickerPacks",params:{accountId,query:" A "}}]);
});


test("explicit query/source replacement fences a held management result without releasing its real lane; own soft invalidation alone does not",async()=>{
  let finish!:(value:null)=>void,writes=0;const client=core({subscribe:async()=>()=>{},searchStickerPacks:async input=>view(input.query),getStickerPackChoices:async()=>detail(),setStickerPackInstalled:()=>{++writes;return new Promise(resolve=>{finish=resolve;});}});
  const session=stickerPacks(client,accountId),watch=watchStickerCatalog(client,accountId,session,()=>{},()=>true,()=>{},true);await tick();session.setQuery("A");await watch.run(()=>session.search());await watch.run(()=>session.open(session.snapshot().search!.items[0]));
  const owner=watch.origin(),source=session.managementOrigin(),work=stickerWork(client),intent={accountId,packId:pack.packId,managementContext:"original-manage",installed:true};
  const held=work.setPack(intent,()=>owner()&&source());assert.equal(source(),true,"own admitted public invalidation preserves earned writer origin");assert.equal(owner(),true);
  session.setQuery("B");session.chooseSource("installed");session.setQuery("A");assert.equal(source(),false);assert.equal(work.writing(accountId),true);
  assert.equal(await work.setPack(intent,()=>true),null);assert.equal(writes,1);finish(null);assert.equal(await held,null);assert.equal(work.writing(accountId),false);assert.equal(session.snapshot().search,null);watch.dispose();
});
