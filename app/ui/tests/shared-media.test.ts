import assert from "node:assert/strict";
import test from "node:test";
import type { CoreClient, MediaSearchPage, PinnedPreview, PluginSummary, ThreadKey } from "../src/core";
import { mediaKinds, queryValid, sharedMedia, validMediaPage, watchMedia } from "../src/components/thread/sharedMedia";
import { createNativeClient } from "../src/core/adapters/native";
const thread:ThreadKey={accountId:"fixture",chatId:"chat",topicId:null};
const preview=(id:string):PinnedPreview=>({messageId:id,topicId:null,direction:"in",sentAt:"-9223372036854775808",senderName:null,
  text:"Literal <script> & 😀",entities:[],mediaKind:null,attachment:null});
const page=(items:PinnedPreview[]=[],nextCursor:string|null=null):MediaSearchPage=>({thread,kind:"photo",query:null,items,nextCursor});
const core=(searchMedia:CoreClient["searchMedia"])=>({searchMedia} as unknown as CoreClient);
const plugin=(capability:unknown)=>({capabilities:{"media.search":capability}} as unknown as PluginSummary);
const tick=async()=>{for(let index=0;index<5;++index)await Promise.resolve();};

test("media kind support respects exact defaults, explicit empty lists and explicit gif/round",()=>{
  const defaults=["photo","video","music","voice","document","link"];
  for(const cap of [true,{}, {kinds:null}])assert.deepEqual(mediaKinds(plugin(cap)),defaults);
  for(const cap of [false,undefined,{kinds:[]},{kinds:"photo"},{kinds:["photo",3]},{kinds:["photo",null]}])assert.deepEqual(mediaKinds(plugin(cap)),[]);
  assert.deepEqual(mediaKinds(plugin({kinds:["round","gif","photo","photo","future"]})),["photo","gif","round"]);
});
test("explicit media reads preserve literal query/null distinction and short/empty continuations",async()=>{
  const requests:unknown[]=[];
  const session=sharedMedia(core(async params=>{requests.push(params);return {...page([],requests.length===1?"next":null),query:params.query};}),thread,"photo");
  assert.equal(requests.length,0);
  session.configure("photo","  😀  ");await session.read(true);assert.equal(session.snapshot().canLoad,true);
  await session.read(false);assert.equal(session.snapshot().more,false);
  assert.deepEqual(requests,[{thread,kind:"photo",query:"  😀  ",limit:32,cursor:null},{thread,kind:"photo",query:"  😀  ",limit:32,cursor:"next"}]);
  assert.equal(queryValid("😀".repeat(2048)),true);assert.equal(queryValid("😀".repeat(2049)),false);
  assert.equal(validMediaPage({...page(),query:""},thread,"photo",null),false);
});
test("media preview validation rejects foreign scope/filter/query, malformed rows and numeric overflow",()=>{
  for(const bad of [{...page(),thread:{...thread,accountId:"other"}},{...page(),kind:"video"},{...page(),query:""},
    page([{...preview("1"),direction:"unknown"} as unknown as PinnedPreview]),page([{...preview("1"),sentAt:"-0"}]),
    page([{...preview("1"),sentAt:"9223372036854775808"}]),page([{...preview("1"),attachment:{kind:"photo",name:null,mime:null,
      bytes:"18446744073709551616",width:null,height:null,durationSeconds:null,hasSpoiler:false}}])])assert.equal(validMediaPage(bad,thread,"photo",null),false);
  assert.equal(validMediaPage(page([preview("1")]),thread,"photo",null),true);
  const topic={...thread,topicId:"topic"};
  assert.equal(validMediaPage({...page([preview("1")]),thread:topic},topic,"photo",null),false);
  assert.equal(validMediaPage(page([{...preview("1"),attachment:{kind:"document",name:null,mime:null,
    bytes:"18446744073709551615",width:9007199254740991,height:null,durationSeconds:null,hasSpoiler:false}}]),thread,"photo",null),true);
});
test("media paging detects duplicate IDs/cursors and caps reviews after eight pages",async()=>{
  let calls=0;
  const session=sharedMedia(core(async()=>{++calls;return page([preview(String(calls))],String(calls));}),thread,"photo");
  await session.read(true);for(let index=0;index<9;++index)await session.read(false);
  assert.equal(calls,8);assert.equal(session.snapshot().capped,true);assert.equal(session.snapshot().canLoad,false);
  for(const duplicate of ["id","cursor"]) {
    let call=0;const broken=sharedMedia(core(async()=>++call===1?page([preview("1")],"next"):
      page([preview(duplicate==="id"?"1":"2")],duplicate==="cursor"?"next":"last")),thread,"photo");
    await broken.read(true);await broken.read(false);assert.equal(broken.snapshot().stale,true);assert.ok(broken.snapshot().notice);
    assert.deepEqual(broken.snapshot().items.map(item=>item.messageId),["1"]);await broken.read(false);assert.equal(call,2);
  }
});
test("editing filters invalidates late results while retaining one actual pending request",async()=>{
  let complete!:(value:MediaSearchPage)=>void,calls=0;
  const session=sharedMedia(core(()=>{++calls;return new Promise(resolve=>{complete=resolve;});}),thread,"photo");
  const old=session.read(true);session.configure("link","new query");await session.read(true);
  assert.equal(calls,1);assert.equal(session.snapshot().busy,true);assert.equal(session.snapshot().loaded,false);
  complete(page([preview("old")]));await old;
  assert.equal(session.snapshot().busy,false);assert.equal(session.snapshot().items.length,0);assert.equal(session.snapshot().canLoad,false);
});
test("real media watch gates explicit reads, does not auto-search and ignores disposed setup",async()=>{
  let settle!:(stop:()=>void)=>void,calls=0,stops=0;
  const client={searchMedia:async()=>{++calls;return page();},subscribe:()=>new Promise<()=>void>(resolve=>{settle=resolve;})} as unknown as CoreClient;
  const session=sharedMedia(client,thread,"photo"),watch=watchMedia(client,thread,session,()=>{},()=>true);
  await watch.read(true);assert.equal(calls,0);settle(()=>{++stops;});await tick();assert.equal(calls,0,"watch setup never searches implicitly");
  await watch.read(true);assert.equal(calls,1);watch.dispose();assert.equal(stops,1);await watch.read(true);assert.equal(calls,1);
  const pending=watchMedia(client,thread,session,()=>{throw Error("disposed callback");},()=>true);pending.dispose();settle(()=>{++stops;});await tick();assert.equal(stops,2);
  const failedClient={...client,subscribe:async()=>{throw Error("private transport");}};
  const failed=watchMedia(failedClient,thread,session,()=>{},()=>true);await tick();assert.equal(failed.snapshot().failed,true);
  await failed.read(true);assert.equal(calls,1);failed.dispose();
});
test("native searchMedia adapter keeps opaque params and read failure classification",async()=>{
  const requests:unknown[]=[];const client=createNativeClient(async(_,args)=>{requests.push(JSON.parse(args.raw as string));return {ok:true,value:page()};});
  const params={thread,kind:"photo" as const,query:null,limit:32,cursor:null};await client.searchMedia(params);
  assert.deepEqual(requests,[{method:"searchMedia",params}]);
  const lost=createNativeClient(async()=>{throw Error("lost");});await assert.rejects(lost.searchMedia(params),error=>{
    assert.equal((error as {outcomeUnknown?:boolean}).outcomeUnknown,undefined);return true;
  });
});
