import assert from "node:assert/strict";
import test from "node:test";
import type { CoreClient, PinnedPage, PinnedPreview, ThreadKey } from "../src/core";
import { pinnedPages } from "../src/components/thread/pinnedPages";
import { createNativeClient } from "../src/core/adapters/native";

const thread:ThreadKey={accountId:"fixture",chatId:"chat",topicId:null};
const preview=(id:string):PinnedPreview=>({messageId:id,topicId:null,direction:"in",sentAt:"0",senderName:null,
  text:"Literal <script> text 😀",entities:[],mediaKind:null,attachment:null});
const core=(call:CoreClient["listPinnedMessages"])=>({listPinnedMessages:call} as CoreClient);
const page=(items:PinnedPreview[],nextCursor:string|null=null):PinnedPage=>({thread,items,nextCursor});

test("pinned reads retain short-page continuation and stop at the explicit review budget",async()=>{
  let calls=0;
  const session=pinnedPages(core(async params=>{
    assert.equal(params.limit,32);assert.deepEqual(params.thread,thread);
    assert.equal(params.cursor,calls===0?null:String(calls));
    ++calls;return page([preview(String(calls))],String(calls));
  }),thread);
  await session.read(true);
  assert.equal(session.snapshot().items[0].text,"Literal <script> text 😀");
  assert.equal(session.snapshot().canLoad,true);
  for(let index=0;index<8;index++)await session.read(false);
  assert.equal(calls,8);assert.equal(session.snapshot().items.length,8);
  assert.equal(session.snapshot().more,true);assert.equal(session.snapshot().capped,true);
  assert.equal(session.snapshot().canLoad,false);
});

test("foreign or malformed pinned responses never become an empty successful snapshot",async()=>{
  for(const result of [{...page([]),thread:{...thread,accountId:"other"}},
    {...page([]),thread:{accountId:thread.accountId,chatId:thread.chatId}},
    {...page([]),items:[{...preview("1"),entities:null}]},
    {...page([]),items:[{...preview("1"),messageId:"local:echo"}]},
    {...page([]),items:[{...preview("1"),direction:["in"]}]},
    {...page([]),items:[{...preview("1"),sentAt:"9223372036854775808"}]},
    {...page([]),items:[{...preview("1"),attachment:{kind:"document",name:"file"}}]},
    {...page([]),items:[{...preview("1"),entities:[{type:"custom_emoji",offset:0,length:1,customEmojiId:{}}]}]}]){
    const session=pinnedPages(core(async()=>result as PinnedPage),thread);
    await session.read(true);assert.equal(session.snapshot().loaded,false);
    assert.equal(session.snapshot().stale,true);assert.ok(session.snapshot().notice);
  }
});

test("valid i64 timestamps and u64 attachment byte counts retain decimal precision",async()=>{
  const session=pinnedPages(core(async()=>page([{...preview("1"),sentAt:"-9223372036854775808",
    attachment:{kind:"document",name:"<literal>.txt",mime:null,bytes:"18446744073709551615",
      width:null,height:null,durationSeconds:null,hasSpoiler:false}}, {...preview("2"),sentAt:"9223372036854775807"}])),thread);
  await session.read(true);assert.equal(session.snapshot().loaded,true);
  assert.equal(session.snapshot().items[0].attachment?.bytes,"18446744073709551615");
});

test("changed pages preserve reviewed rows and require an explicit refresh",async()=>{
  let calls=0;
  const session=pinnedPages(core(async()=>++calls===1?page([preview("1")],"next"):
    calls===2?page([preview("1")],"later"):page([preview("2")])),thread);
  await session.read(true);await session.read(false);
  assert.equal(session.snapshot().stale,true);assert.deepEqual(session.snapshot().items.map(row=>row.messageId),["1"]);
  await session.read(false);assert.equal(calls,2);
  await session.read(true);assert.equal(calls,3);assert.equal(session.snapshot().stale,false);
  assert.deepEqual(session.snapshot().items.map(row=>row.messageId),["2"]);
});

test("a late old-run pinned reply cannot populate an invalidated panel",async()=>{
  let complete!:(value:PinnedPage)=>void;let calls=0;
  const session=pinnedPages(core(()=>{++calls;return new Promise(resolve=>{complete=resolve;});}),thread);
  const pending=session.read(true);await session.read(true);assert.equal(calls,1);
  session.invalidate();complete(page([preview("old")]));await pending;
  assert.equal(session.snapshot().loaded,false);assert.equal(session.snapshot().items.length,0);
  assert.equal(session.snapshot().stale,true);assert.equal(session.snapshot().busy,false);
});

test("invalidating a loaded account discards its rows and refuses a delayed next page",async()=>{
  let calls=0,complete!:(value:PinnedPage)=>void;
  const session=pinnedPages(core(async()=>++calls===1?page([preview("old-first")],"next"):
    new Promise(resolve=>{complete=resolve;})),thread);
  await session.read(true);const pending=session.read(false);
  session.invalidate();assert.equal(session.snapshot().items.length,0);assert.equal(session.snapshot().loaded,false);
  complete(page([preview("old-second")]));await pending;
  assert.equal(session.snapshot().items.length,0);assert.equal(session.snapshot().more,false);
});

test("a topic preview cannot accept a whole-chat result for another topic",async()=>{
  const topic={...thread,topicId:"topic"};
  const session=pinnedPages(core(async()=>({thread:topic,items:[preview("1")],nextCursor:null})),topic);
  await session.read(true);assert.equal(session.snapshot().loaded,false);assert.equal(session.snapshot().stale,true);
});

test("native pinned preview operation is typed as a read with exact scope and cursor",async()=>{
  const requests:unknown[]=[];
  const client=createNativeClient(async(_,args)=>{requests.push(JSON.parse(args.raw as string));return {ok:true,value:page([])};});
  await client.listPinnedMessages({thread,limit:32,cursor:null});
  assert.deepEqual(requests,[{method:"listPinnedMessages",params:{thread,limit:32,cursor:null}}]);
  const lost=createNativeClient(async()=>{throw new Error("synthetic lost read");});
  await assert.rejects(lost.listPinnedMessages({thread,limit:32,cursor:null}),error=>{
    assert.equal((error as {outcomeUnknown?:boolean}).outcomeUnknown,undefined);return true;
  });
});
