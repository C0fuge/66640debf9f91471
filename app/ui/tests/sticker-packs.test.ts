import assert from "node:assert/strict";
import test from "node:test";
import type { CoreChange,CoreClient,InstalledStickerPacks,StickerPackChoices,StickerSendTarget } from "../src/core";
import { stickerPacks,validInstalledPacks,validPackChoices } from "../src/components/accounts/stickerPacks";
import { stickerCatalogReads,watchStickerCatalog } from "../src/components/accounts/stickerCatalogReads";
import { stickerWork } from "../src/components/accounts/stickerChoices";
const accountId="owner",pack={packId:"original-pack",title:"Literal <pack> 😀",shortName:null,count:"18446744073709551615",installed:true};
const item={stickerId:"actual-pack-document",emoji:"<sticker>",format:"static" as const,width:null,height:0};
const list=():InstalledStickerPacks=>({accountId,items:[{...pack}],coverage:"prefix",packContext:"pack-proof"});
const detail=():StickerPackChoices=>({accountId,pack:{...pack,title:"Actual detail title",installed:false,count:null},items:[{...item}],coverage:"prefix",clipContext:null,actionContext:null,previewContext:"preview-only",sendContext:null,managementContext:null});
const core=(value:Partial<CoreClient>)=>value as CoreClient,tick=async()=>{for(let i=0;i<30;++i)await Promise.resolve();};
const target:StickerSendTarget={thread:{accountId,chatId:"original-chat",topicId:"original-topic"},replyTo:null};
test("installed pack and own detail validate their distinct exact safe shapes and canonical u64 observations",()=>{
  assert.equal(validInstalledPacks(list(),accountId),true);assert.equal(validPackChoices(detail(),accountId,pack.packId,false),true);
  for(const value of [{...list(),packContext:undefined},{...list(),source:"recent"},{...list(),items:[pack,pack]},
    {...list(),items:[{...pack,count:"18446744073709551616"}]},{...list(),items:[{...pack,count:"01"}]},{...list(),items:[{...pack,installed:undefined}]},
    {...list(),items:[{...pack,shortName:undefined}]},{...list(),items:[{...pack,title:"\ud800"}]},{...list(),items:[{...pack,path:"private"}]}])assert.equal(validInstalledPacks(value,accountId),false);
  for(const value of [{...detail(),actionContext:"favorite-proof"},{...detail(),previewContext:undefined},{...detail(),sendContext:undefined},{...detail(),sendContext:"unrequested-target"},
    {...detail(),pack:{...pack,packId:"reissued-native-token"}},{...detail(),items:[{...item,isFavorite:true}]},{...detail(),items:[item,item]}])assert.equal(validPackChoices(value,accountId,pack.packId,false),false);
  assert.equal(validPackChoices({...detail(),sendContext:"target-proof"},accountId,pack.packId,true),true);
});
test("whole bounded suffix and byte budgets refuse rather than truncate; local paging performs no RPC",async()=>{
  const rows=Array.from({length:200},(_,i)=>({...pack,packId:String(i)}));assert.equal(validInstalledPacks({...list(),items:rows},accountId),true);
  assert.equal(validInstalledPacks({...list(),items:[...rows,{...pack,packId:"overflow"}]},accountId),false);
  assert.equal(validInstalledPacks({...list(),items:rows.map(row=>({...row,title:"x".repeat(4096)}))},accountId),false);
  let reads=0;const session=stickerPacks(core({listInstalledStickerPacks:async()=>{++reads;return {...list(),items:rows};}}),accountId);
  await session.read();assert.equal(session.snapshot().packShown,32);session.morePacks();assert.equal(session.snapshot().packShown,64);assert.equal(reads,1);
});
test("pack open uses original issued receipt and captured destination, never a Recent/Favorites query or summary join",async()=>{
  const calls:unknown[]=[],original=structuredClone(target),client=core({listInstalledStickerPacks:async()=>list(),getStickerPackChoices:async input=>{calls.push(input);return {...detail(),sendContext:"send-proof"};}}),session=stickerPacks(client,accountId,original);
  original.thread.chatId="replacement";await session.read();const row=session.snapshot().list!.items[0];await session.open({...row});assert.equal(calls.length,0);
  await session.open(row);assert.deepEqual(calls,[{accountId,packId:pack.packId,packContext:"pack-proof",sendTarget:target}]);
  assert.equal(session.snapshot().detail!.pack.installed,false);assert.equal(session.snapshot().detail!.pack.title,"Actual detail title");assert.equal(session.snapshot().detail!.pack.count,null);
  const choice=session.snapshot().detail!.items[0];assert.equal(session.sendCurrent(choice)(),true);assert.equal(session.previewCurrent(choice)(),true);
  session.previous();assert.equal(session.sendCurrent(choice)(),false);assert.equal(session.previewCurrent(choice)(),false);assert.equal(session.snapshot().detail!.pack.title,"Actual detail title");
  await session.open(row);assert.equal(calls.length,2,"manual detail refresh reuses original pack receipt without automatically relisting");
});
test("delayed or failed watch prevents initial reads and opening is never an implicit query",async()=>{
  let ready!:(stop:()=>void)=>void,calls=0,stops=0;const client=core({subscribe:()=>new Promise(resolve=>{ready=resolve;}),listInstalledStickerPacks:async()=>{++calls;return list();}}),session=stickerPacks(client,accountId);
  const watch=watchStickerCatalog(client,accountId,session,()=>{},()=>true);await watch.run(()=>session.read());assert.equal(calls,0);watch.dispose();ready(()=>{++stops;});await tick();assert.equal(stops,1);
  const bad=watchStickerCatalog({...client,subscribe:async()=>{throw Error("private");}},accountId,session,()=>{},()=>true);await tick();await bad.run(()=>session.read());assert.equal(calls,0);assert.equal(bad.snapshot().failed,true);bad.dispose();
});
test("actual held lane survives Close and A→B→A with settlement notification but no old adoption",async()=>{
  let finish!:(value:InstalledStickerPacks)=>void,calls=0,changes=0;const client=core({subscribe:async()=>()=>{},listInstalledStickerPacks:()=>{++calls;return new Promise(resolve=>{finish=resolve;});}});
  const old=stickerPacks(client,accountId),watch=watchStickerCatalog(client,accountId,old,()=>{},()=>true);await tick();const held=watch.run(()=>old.read());watch.dispose();
  const next=stickerPacks(client,accountId),active=watchStickerCatalog(client,accountId,next,()=>{++changes;},()=>true);await tick();await active.run(()=>next.read());assert.equal(calls,1);assert.equal(next.snapshot().busy,true);
  const before=changes;finish(list());await held;assert.ok(changes>before);assert.equal(next.snapshot().busy,false);assert.equal(next.snapshot().list,null);active.dispose();
});
test("back, hard source changes and favorite admission invalidate original pack documents, preferences do not query",async()=>{
  let event!:(value:CoreChange)=>void,finish!:(value:StickerPackChoices)=>void,reads=0,details=0;
  const client=core({subscribe:async next=>{event=next;return()=>{};},listInstalledStickerPacks:async()=>{++reads;return list();},getStickerPackChoices:()=>{++details;return new Promise(resolve=>{finish=resolve;});},setStickerFavorite:async()=>null});
  const session=stickerPacks(client,accountId),watch=watchStickerCatalog(client,accountId,session,()=>{},()=>true,()=>{},true);await tick();await watch.run(()=>session.read());const row=session.snapshot().list!.items[0];
  event({kind:"preferences"});assert.equal(reads,1);assert.notEqual(session.snapshot().list,null);
  const held=watch.run(()=>session.open(row));await stickerWork(client).set({accountId,stickerId:"other-doc",actionContext:"favorite-proof",favorite:true},()=>true);
  finish(detail());await held;assert.equal(session.snapshot().detail,null);assert.equal(reads,1);assert.equal(session.snapshot().list,null);
  await session.open(row);assert.equal(details,1,"known-revoked pack receipt cannot dispatch Open or detail Refresh after favorite admission");
  await watch.run(()=>session.read());assert.equal(reads,2);await session.open(row);assert.equal(details,1,"fresh list does not renew the old row object");
  const reopened=watch.run(()=>session.open(session.snapshot().list!.items[0]));assert.equal(details,2);finish(detail());await reopened;
  assert.equal(session.snapshot().detail!.pack.title,"Actual detail title");
  event({kind:"inventory"});assert.equal(session.snapshot().list,null);watch.dispose();
});
test("four actual client reads bound admission, including distinct accounts, until physical settlement",async()=>{
  const work=stickerCatalogReads(core({})),releases:(()=>void)[]=[];
  const held=Array.from({length:4},(_,i)=>work.run(String(i),()=>new Promise<void>(resolve=>releases.push(resolve)),()=>true));
  await assert.rejects(work.run("fifth",async()=>null,()=>true));assert.equal(await work.run("0",async()=>"never",()=>true),null);
  releases.forEach(release=>release());await Promise.all(held);assert.equal(await work.run("fifth",async()=>"ready",()=>true),"ready");
});

test("all three App74 operations are adapter reads without outcomeUnknown on lost transport",async()=>{
  const {createClient}=await import("../src/core/adapters/client");
  const client=createClient(async()=>{throw Error("private transport detail");},async()=>()=>{});
  for(const request of [()=>client.listInstalledStickerPacks({accountId}),()=>client.getStickerPackChoices({accountId,packId:pack.packId,packContext:"original"}),()=>client.listStickerSendReceipts({accountId,limit:32,cursor:null})]){
    await assert.rejects(request(),cause=>typeof cause==="object"&&cause!==null&&"code" in cause&&cause.code==="unavailable"&&!("outcomeUnknown" in cause));
  }
});
