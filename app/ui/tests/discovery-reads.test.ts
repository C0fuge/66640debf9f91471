import assert from "node:assert/strict";
import test from "node:test";
import type { BotCommandSource,BotCommandsView,CoreChange,CoreClient,MessageRepliesView,ReplyPreview } from "../src/core";
import { commandRead,discoveryWork,replyPages,validBotCommands,validMessageReplies,watchDiscovery } from "../src/components/thread/discoveryReads";
import { validLookup } from "../src/components/profiles/contactLookup";
import { createNativeClient } from "../src/core/adapters/native";
const thread={accountId:"owner",chatId:"source",topicId:null},selection={messageId:"root",rowKey:"1",ownerContext:{accountId:"owner",sessionId:"a".repeat(32),contextToken:"b".repeat(32)}};
const source:BotCommandSource={kind:"sender",thread,selection,scope:"private"},core=(value:Partial<CoreClient>)=>value as CoreClient;
const commands=(scope:"private"|"conversation"="private"):BotCommandsView=>({accountId:"owner",scope,sourceChatId:scope==="private"?null:"source",commands:[{command:"help",description:"Literal <commands>"}]});
const preview=(messageId="reply"):ReplyPreview=>({messageId,topicId:null,direction:"in",sentAt:"0",senderName:null,text:"A😀B",entities:[],mediaKind:null,attachment:null});
const page=(nextCursor:string|null=null,items=[preview()]):MessageRepliesView=>({source:thread,sourceMessageId:"root",threadChatId:"different-discussion",items,nextCursor});
const tick=async()=>{for(let index=0;index<30;++index)await Promise.resolve();};

test("command source selects exact private/conversation output without classifying sender or rewriting native strings",()=>{
  assert.equal(validBotCommands(commands(),source),true);assert.equal(validBotCommands({...commands(),commands:[]},source),true);
  assert.equal(validBotCommands(commands("conversation"),{...source,scope:"conversation"}),true);
  const lookup:BotCommandSource={kind:"lookup",accountId:"owner",botContext:"read-proof"};assert.equal(validBotCommands(commands(),lookup),true);
  for(const value of [{...commands(),scope:"conversation"},{...commands(),accountId:"foreign"},{...commands(),sourceChatId:"invented"},
    {...commands(),commands:null},{...commands(),commands:[{command:"",description:"literal"}]},{...commands(),commands:[commands().commands[0],commands().commands[0]]},
    {...commands(),commands:[{command:"help",description:"é".repeat(2049)}]}])assert.equal(validBotCommands(value,source),false);
});
test("lookup bot proof is independent of contact editing but only an actual observed bot can carry it",()=>{
  const contact={userId:"17",displayName:null,firstName:null,lastName:null,username:null,phone:null,isContact:null,isBot:true,isDeleted:false,isVerified:null,isPremium:null};
  const value={photoContext:null,accountId:"owner",contact,conversation:null,contactContext:null,botContext:"different-read-proof"};assert.equal(validLookup(value,"owner","username"),true);
  assert.equal(validLookup({...value,botContext:undefined},"owner","username"),true);
  for(const changed of [{...value,botContext:3},{...value,contact:{...contact,isBot:null}},{...value,contact:{...contact,isBot:false}},{...value,contact:{...contact,isDeleted:true}}])assert.equal(validLookup(changed,"owner","username"),false);
});
test("reply preview binds original source and real different peer without cache row/navigation authority",()=>{
  assert.equal(validMessageReplies(page(),thread,selection),true);assert.equal(validMessageReplies(page("native-wrapped",[]),thread,selection),true);
  for(const value of [{...page(),source:{...thread,accountId:"other"}},{...page(),sourceMessageId:"child"},{...page(),threadChatId:null},
    page(null,[{...preview(),rowKey:"1"} as ReplyPreview]),page(null,[{...preview(),cachedContext:"borrowed"} as ReplyPreview]),page(null,[{...preview(),direction:"unknown"} as unknown as ReplyPreview]),
    page(null,[{...preview(),sentAt:"-0"}]),page(null,[preview(),preview()]),{...page(),nextCursor:""}])assert.equal(validMessageReplies(value,thread,selection),false);
});
test("UTF16 reply entities refuse out-of-range or split-surrogate spans instead of showing a different preview",()=>{
  assert.equal(validMessageReplies(page(null,[{...preview(),entities:[{type:"spoiler",offset:1,length:2}]}]),thread,selection),true);
  for(const span of [{type:"spoiler",offset:1,length:1},{type:"bold",offset:2,length:1},{type:"bold",offset:0,length:9}])assert.equal(validMessageReplies(page(null,[{...preview(),entities:[span]}]),thread,selection),false);
});
test("shared actual four read lanes survive source changes and keep commands/replies reads bounded without queue",async()=>{
  const ledger=discoveryWork(core({})),releases:((value:string)=>void)[]=[],calls:string[]=[];
  const read=(kind:"commands"|"replies",account:string)=>ledger.run(kind,account,()=>true,()=>{calls.push(account);return new Promise<string>(resolve=>{releases.push(resolve);});});
  const held=[read("commands","one"),read("replies","one"),read("commands","two"),read("replies","two")];
  assert.equal(await read("commands","one"),null);await assert.rejects(read("replies","third"));assert.equal(calls.length,4);
  releases.forEach(release=>release("settled"));await Promise.all(held);assert.equal(ledger.busy("commands","one"),false);
});
test("old sender/private call retains account lane after close while a replacement conversation read stays manual",async()=>{
  let finish!:(value:BotCommandsView)=>void,calls=0,changed=0;
  const client=core({subscribe:async()=>()=>{},listBotCommands:()=>{++calls;return new Promise(resolve=>{finish=resolve;});}}),first=commandRead(client,source);
  const old=watchDiscovery(client,"owner",()=>first.invalidate(),()=>{},()=>true);await tick();const held=old.read(()=>first.read());old.dispose();
  const nextSource={...source,scope:"conversation"} as BotCommandSource,replacement=commandRead(client,nextSource),watch=watchDiscovery(client,"owner",()=>replacement.invalidate(),()=>{++changed;},()=>true);await tick();await watch.read(()=>replacement.read());
  assert.equal(calls,1);assert.equal(replacement.snapshot().busy,true);const before=changed;finish(commands());await held;await tick();assert.ok(changed>before);
  assert.equal(replacement.snapshot().busy,false);assert.equal(replacement.snapshot().value,null);assert.equal(calls,1);watch.dispose();
});
test("commands hide/hard invalidation discards late reply and does not replay; locale event is not a new read",async()=>{
  let finish!:(value:BotCommandsView)=>void,listener!:(event:CoreChange)=>void,calls=0;
  const client=core({subscribe:async next=>{listener=next;return()=>{};},listBotCommands:()=>{++calls;return new Promise(resolve=>{finish=resolve;});}}),session=commandRead(client,source);
  const watch=watchDiscovery(client,"owner",()=>session.invalidate(),()=>{},()=>true);await tick();assert.equal(calls,0);const held=watch.read(()=>session.read());session.hide();finish(commands());await held;assert.equal(session.snapshot().value,null);
  listener({kind:"preferences"});assert.equal(calls,1);watch.dispose();
});
test("watch-before-read prevents explicit command and initial reply work during pending/failed setup",async()=>{
  let finish!:(stop:()=>void)=>void,calls=0,stops=0;
  const client=core({subscribe:()=>new Promise(resolve=>{finish=resolve;}),listMessageReplies:async()=>{++calls;return page();}}),session=replyPages(client,thread,selection);
  const watch=watchDiscovery(client,"owner",()=>session.invalidate(),()=>{},()=>true,()=>session.read(true));await watch.read(()=>session.read(true));assert.equal(calls,0);watch.dispose();finish(()=>{++stops;});await tick();assert.equal(stops,1);assert.equal(calls,0);
  const failed=watchDiscovery({...client,subscribe:async()=>{throw Error("private");}},"owner",()=>session.invalidate(),()=>{},()=>true,()=>session.read(true));await tick();assert.equal(failed.snapshot().failed,true);assert.equal(calls,0);failed.dispose();
});
test("reply review retains empty/short continuation at eight-page budget without inventing completion",async()=>{
  let calls=0;const session=replyPages(core({listMessageReplies:async params=>{assert.equal(params.limit,32);assert.equal(params.cursor,calls?String(calls):null);const current=++calls;return page(String(current),current===1?[]:[preview(String(current))]);}}),thread,selection);
  await session.read(true);for(let index=0;index<9;++index)await session.read(false);assert.equal(calls,8);assert.equal(session.snapshot().items.length,7);assert.equal(session.snapshot().more,true);assert.equal(session.snapshot().capped,true);assert.equal(session.snapshot().canLoad,false);
});
test("reply duplicate IDs, cursor cycles and peer replacement fail while preserving prior observed rows",async()=>{
  for(const mode of ["id","cursor","peer"]){let calls=0;const session=replyPages(core({listMessageReplies:async()=>++calls===1?page("next"):mode==="id"?page("other"):mode==="cursor"?page("next",[preview("new")]):{...page(null,[preview("new")]),threadChatId:"changed-discussion"}}),thread,selection);
    await session.read(true);await session.read(false);assert.equal(session.snapshot().stale,true);assert.equal(session.snapshot().items.length,1);await session.read(false);assert.equal(calls,2);
  }
});
test("actual held reply read survives A panel replacement without late adoption or automatic work",async()=>{
  let finish!:(value:MessageRepliesView)=>void,calls=0;const client=core({subscribe:async()=>()=>{},listMessageReplies:()=>{++calls;return new Promise(resolve=>{finish=resolve;});}});
  const old=replyPages(client,thread,selection),first=watchDiscovery(client,"owner",()=>old.invalidate(),()=>{},()=>true,()=>old.read(true));await tick();first.dispose();
  const next=replyPages(client,thread,selection),second=watchDiscovery(client,"owner",()=>next.invalidate(),()=>{},()=>true,()=>next.read(true));await tick();assert.equal(calls,1);assert.equal(next.snapshot().busy,true);
  finish(page());await tick();assert.equal(next.snapshot().loaded,false);assert.equal(next.snapshot().busy,false);assert.equal(calls,1);second.dispose();
});
test("both App61 operations are read-only transport failures and preserve the exact explicit source/nullable cursor",async()=>{
  const calls:unknown[]=[],client=createNativeClient(async(_,args)=>{calls.push(JSON.parse(args.raw as string));return {ok:true,value:null};});await client.listBotCommands({source});await client.listMessageReplies({thread,selection,limit:32,cursor:null});
  assert.deepEqual(calls,[{method:"listBotCommands",params:{source}},{method:"listMessageReplies",params:{thread,selection,limit:32,cursor:null}}]);
  const lost=createNativeClient(async()=>{throw Error("private");});for(const operation of [()=>lost.listBotCommands({source}),()=>lost.listMessageReplies({thread,selection,limit:32,cursor:null})])await assert.rejects(operation(),error=>(error as {outcomeUnknown?:boolean}).outcomeUnknown===undefined);
});
