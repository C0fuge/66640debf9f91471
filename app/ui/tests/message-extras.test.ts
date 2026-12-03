import assert from "node:assert/strict";
import test from "node:test";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import type { CoreChange,CoreClient,Message,MessageReadersView,MessageTranslationView } from "../src/core";
import { createNativeClient } from "../src/core/adapters/native";
import { discoveryWork,watchDiscovery } from "../src/components/thread/discoveryReads";
import { messageExtraTarget,messageExtrasRead,translationLanguage,validMessageReaders,validMessageTranslation } from "../src/components/thread/messageExtras";
import { RichText } from "../src/components/thread/RichText";

const thread={accountId:"owner",chatId:"source",topicId:null},owner={accountId:"owner",sessionId:"a".repeat(32),contextToken:"b".repeat(32)};
const message:Message={rowKey:"1",messageId:"observed",topicId:"stored-topic",direction:"in",senderName:"Literal <sender>",sentAt:"0",text:"A😀B",entities:[],mediaKind:null,
  attachment:null,edited:false,deleted:false,delivery:null,replyTo:null};
const target=(kind:"readers"|"translation"="readers")=>messageExtraTarget(kind,thread,message,owner)!;
const readers=():MessageReadersView=>({source:thread,sourceMessageId:"observed",users:[{userId:"9223372036854775807",name:null,at:null},{userId:"17",name:"Literal <reader>",at:"-1000"}]});
const translated=():MessageTranslationView=>({source:thread,sourceMessageId:"observed",toLanguage:"ru",text:"A😀B <literal>",entities:[{type:"spoiler",offset:1,length:2}],fromLanguage:null});
const core=(values:Partial<CoreClient>)=>values as CoreClient,tick=async()=>{for(let index=0;index<30;++index)await Promise.resolve();};

test("History source is genuine and immutable; translation additionally fences local content without claiming a native text echo",()=>{
  assert.deepEqual(target().selection,{messageId:"observed",rowKey:"1",ownerContext:owner});assert.equal(target().thread.topicId,null);
  for(const changed of [{...message,deleted:true},{...message,rowKey:"0"},{...message,messageId:"local:echo"},{...message,delivery:"sending"},{...message,delivery:"failed"}])assert.equal(messageExtraTarget("readers",thread,changed,owner),null);
  assert.equal(messageExtraTarget("readers",thread,message,null),null);assert.equal(messageExtraTarget("readers",{...thread,topicId:"foreign"},message,owner),null);
  assert.equal(messageExtraTarget("translation",thread,{...message,text:""},owner),null);
  assert.equal(messageExtraTarget("translation",thread,{...message,text:"é".repeat(131073)},owner),null);
  assert.equal(messageExtraTarget("readers",thread,{...message,text:"edited"},owner)!.fingerprint,target().fingerprint);
  assert.notEqual(messageExtraTarget("translation",thread,{...message,text:"edited"},owner)!.fingerprint,target("translation").fingerprint);
  assert.notEqual(messageExtraTarget("translation",thread,{...message,entities:[{type:"bold",offset:0,length:1}]},owner)!.fingerprint,target("translation").fingerprint);
});
test("reader observations are required nullable, unique bounded IDs/dates with no invented empty result",()=>{
  const selection=target().selection;assert.equal(validMessageReaders(readers(),thread,selection),true);assert.equal(validMessageReaders({...readers(),users:[]},thread,selection),true);
  const row=readers().users[0];for(const value of [{...readers(),source:{...thread,accountId:"other"}},{...readers(),sourceMessageId:"replacement"},{...readers(),users:null},
    {...readers(),users:[row,row]},...[{...row,userId:"0"},{...row,userId:"01"},{...row,userId:"9223372036854775808"},{...row,name:undefined},{...row,at:undefined},{...row,at:"-0"},{...row,at:"9223372036854775808"}].map(user=>({...readers(),users:[user]}))])assert.equal(validMessageReaders(value,thread,selection),false);
  const maximum=Array.from({length:4096},(_,index)=>({userId:String(index+1),name:null,at:null}));assert.equal(validMessageReaders({...readers(),users:maximum},thread,selection),true);
  assert.equal(validMessageReaders({...readers(),users:[...maximum,{userId:"5000",name:null,at:null}]},thread,selection),false);
});
test("literal translation target differs from optional observed source tag and preserves genuinely empty text",()=>{
  const selection=target().selection;assert.equal(validMessageTranslation(translated(),thread,selection,"ru"),true);
  for(const tag of ["und","pt-BR","en-001"])assert.equal(validMessageTranslation({...translated(),fromLanguage:tag},thread,selection,"ru"),true);
  assert.equal(validMessageTranslation({...translated(),text:"",entities:[]},thread,selection,"ru"),true);
  for(const language of ["ru-RU","RU","ru ","eng","r","en\0"])assert.equal(translationLanguage(language),false);
  for(const value of [{...translated(),toLanguage:"en"},{...translated(),sourceMessageId:"other"},{...translated(),fromLanguage:undefined},{...translated(),fromLanguage:""},
    {...translated(),fromLanguage:"<en>"},{...translated(),fromLanguage:"-en"},{...translated(),fromLanguage:"a".repeat(129)},{...translated(),text:"\ud800"},{...translated(),text:"é".repeat(131073)}])assert.equal(validMessageTranslation(value,thread,selection,"ru"),false);
});
test("translation validates actual UTF16 boundaries/known styles and optional typed data before the safe renderer",()=>{
  const selection=target().selection;for(const span of [{type:"spoiler",offset:1,length:1},{type:"bold",offset:2,length:1},{type:"bold",offset:0,length:999},
    {type:"rich_future",offset:0,length:1},{type:"pre",offset:0,length:1,language:null},{type:"mention_name",offset:0,length:1,userId:"0"},
    {type:"custom_emoji",offset:1,length:2,customEmojiId:"9223372036854775808"},{type:"blockquote",offset:0,length:1,collapsed:"true"}])assert.equal(validMessageTranslation({...translated(),entities:[span]},thread,selection,"ru"),false);
  assert.equal(validMessageTranslation({...translated(),entities:Array.from({length:1025},()=>({type:"bold",offset:0,length:1}))},thread,selection,"ru"),false);
  assert.equal(validMessageTranslation({...translated(),entities:[{type:"text_url",offset:0,length:1,url:"<literal>"}]},thread,selection,"ru"),true,"unsafe URLs remain literal renderer text, never navigation authority");
});
test("opening a watched panel never starts a read; pending/rejected subscribe prevents explicit work",async()=>{
  let finish!:(stop:()=>void)=>void,calls=0,stops=0;const client=core({subscribe:()=>new Promise(resolve=>{finish=resolve;}),listMessageReaders:async()=>{++calls;return readers();}}),session=messageExtrasRead(client,target());
  const watch=watchDiscovery(client,"owner",()=>session.invalidate(),()=>{},()=>true);await watch.read(()=>session.read());assert.equal(calls,0);watch.dispose();finish(()=>{++stops;});await tick();assert.equal(stops,1);assert.equal(calls,0);
  const failed=watchDiscovery({...client,subscribe:async()=>{throw Error("private");}},"owner",()=>session.invalidate(),()=>{},()=>true);await tick();await failed.read(()=>session.read());assert.equal(failed.snapshot().failed,true);assert.equal(calls,0);failed.dispose();
  const active=watchDiscovery({...client,subscribe:async()=>()=>{}},"owner",()=>session.invalidate(),()=>{},()=>true);await tick();assert.equal(calls,0);active.dispose();
});
test("translation refuses malformed spoiler observations before rendering, retaining actual renderer disclosure for valid text",async()=>{
  const base={...translated(),text:"secret!"},spoiler={type:"spoiler",offset:0,length:6};
  for(const entities of [[spoiler,{type:"bold",offset:0,length:0}],[spoiler,{type:"bold",offset:1,length:6}],
    [spoiler,...Array.from({length:48},()=>({type:"bold",offset:0,length:6}))]]){
    assert.equal(validMessageTranslation({...base,entities},thread,target().selection,"ru"),false);
    const session=messageExtrasRead(core({translateMessage:async()=>({...base,entities})}),target("translation"));await session.read("ru");
    assert.equal(session.snapshot().translation,null);assert.ok(session.snapshot().notice,"whole observation is refused rather than adopted for any fallback");
  }
  const entities=[spoiler,...Array.from({length:47},()=>({type:"bold",offset:0,length:6}))];
  assert.equal(validMessageTranslation({...base,entities},thread,target().selection,"ru"),true);
  // Use the actual safe renderer for an admitted observation; the shared
  // renderer's own malformed-input privacy fallback has a separate regression.
  assert.match(renderToStaticMarkup(createElement(RichText,{text:base.text,entities:[spoiler]})),/thread-spoiler/);
});
test("four shared actual lanes include existing discovery reads and never queue or release on invalidation",async()=>{
  const ledger=discoveryWork(core({})),releases:((value:string)=>void)[]=[],read=(kind:"commands"|"replies"|"readers"|"translation",account:string)=>ledger.run(kind,account,()=>true,()=>new Promise<string>(resolve=>releases.push(resolve)));
  const held=[read("commands","owner"),read("replies","owner"),read("readers","owner"),read("translation","owner")];assert.equal(await read("readers","owner"),null);await assert.rejects(read("readers","other"));
  assert.equal(releases.length,4);releases.forEach(release=>release("settled"));await Promise.all(held);assert.equal(ledger.busy("translation","owner"),false);
});
test("actual reader lane survives Close/A→B→A controller replacement; old response cannot populate new panel or auto reread",async()=>{
  let finish!:(value:MessageReadersView)=>void,calls=0,changes=0;const client=core({subscribe:async()=>()=>{},listMessageReaders:()=>{++calls;return new Promise(resolve=>{finish=resolve;});}}),old=messageExtrasRead(client,target());
  const first=watchDiscovery(client,"owner",()=>old.invalidate(),()=>{},()=>true);await tick();const held=first.read(()=>old.read());first.dispose();
  const next=messageExtrasRead(client,target()),second=watchDiscovery(client,"owner",()=>next.invalidate(),()=>{++changes;},()=>true);await tick();await second.read(()=>next.read());assert.equal(calls,1);assert.equal(next.snapshot().busy,true);
  const before=changes;finish(readers());await held;await tick();assert.ok(changes>before);assert.equal(next.snapshot().busy,false);assert.equal(next.snapshot().readers,null);assert.equal(old.snapshot().readers,null);assert.equal(calls,1);second.dispose();
});
test("editing target language discards held translation but retains actual admission until settlement; no coercion or retry",async()=>{
  let finish!:(value:MessageTranslationView)=>void,calls=0;const client=core({translateMessage:params=>{++calls;assert.equal(params.toLanguage,"ru");return new Promise(resolve=>{finish=resolve;});}}),session=messageExtrasRead(client,target("translation"));
  await session.read("ru-RU");assert.equal(calls,0);const held=session.read("ru");session.invalidate("");await session.read("en");assert.equal(calls,1);assert.equal(session.snapshot().busy,true);finish(translated());await held;assert.equal(session.snapshot().translation,null);assert.equal(session.snapshot().busy,false);assert.equal(calls,1);
});
test("hard source events invalidate results/spoilers, while preferences preserve original result and generation without RPC",async()=>{
  let listener!:(event:CoreChange)=>void,calls=0;const client=core({subscribe:async next=>{listener=next;return()=>{};},translateMessage:async()=>{++calls;return translated();}}),session=messageExtrasRead(client,target("translation"));
  const watch=watchDiscovery(client,"owner",()=>session.invalidate(),()=>{},()=>true,undefined,"source");await tick();await watch.read(()=>session.read("ru"));const before=session.snapshot();listener({kind:"preferences"});assert.equal(session.snapshot().translation,before.translation);assert.equal(session.snapshot().generation,before.generation);assert.equal(calls,1);
  listener({kind:"topics",accountId:"owner",chatId:"source"});assert.equal(session.snapshot().translation,null);assert.ok(session.snapshot().generation>before.generation);assert.equal(calls,1);watch.dispose();
});
test("readers local More shows only32 more observations without native pagination or implicit reads",async()=>{
  let calls=0;const value={...readers(),users:Array.from({length:70},(_,index)=>({userId:String(index+1),name:null,at:null}))},session=messageExtrasRead(core({listMessageReaders:async()=>{++calls;return value;}}),target());
  await session.read();assert.equal(session.snapshot().shown,32);session.more();assert.equal(session.snapshot().shown,64);session.more();assert.equal(session.snapshot().shown,70);assert.equal(calls,1);
  await session.read();assert.equal(session.snapshot().shown,32);assert.equal(calls,2);
});
test("malformed/read-error outputs never become empty success or reveal native error payloads",async()=>{
  for(const malformed of [true,false]){const session=messageExtrasRead(core({listMessageReaders:async()=>{if(malformed)return {...readers(),users:null} as unknown as MessageReadersView;throw {code:"unsupported",message:"private payload"};}}),target());
    await session.read();assert.equal(session.snapshot().readers,null);assert.ok(session.snapshot().notice);assert.doesNotMatch(session.snapshot().notice,/private payload/);}
});
test("both App63 methods are read-only adapter calls with exact original selection and literal language",async()=>{
  const calls:unknown[]=[],client=createNativeClient(async(_,args)=>{calls.push(JSON.parse(args.raw as string));return {ok:true,value:null};}),selection=target().selection;
  await client.listMessageReaders({thread,selection});await client.translateMessage({thread,selection,toLanguage:"ru"});
  assert.deepEqual(calls,[{method:"listMessageReaders",params:{thread,selection}},{method:"translateMessage",params:{thread,selection,toLanguage:"ru"}}]);
  const lost=createNativeClient(async()=>{throw Error("private");});for(const read of [()=>lost.listMessageReaders({thread,selection}),()=>lost.translateMessage({thread,selection,toLanguage:"ru"})])await assert.rejects(read(),error=>(error as {outcomeUnknown?:boolean}).outcomeUnknown===undefined);
});
