import assert from "node:assert/strict";
import test from "node:test";
import type { ChatSummary,CoreChange,CoreClient,FileStage,ThreadKey,TopicPage,TopicSummary } from "../src/core";
import { topicChat,topicPages,validTopic,watchSelectedTopic,watchTopics } from "../src/components/thread/topics";
import { draftFor } from "../src/components/composer/drafts";
import { fileDraft,rememberFileDraft } from "../src/components/composer/fileIngress";
import { createNativeClient } from "../src/core/adapters/native";
import { isChange } from "../src/core/adapters/client";
const thread:ThreadKey={accountId:"fixture",chatId:"forum",topicId:null};
const topic=(id="one"):TopicSummary=>({thread:{...thread,topicId:id},title:"Literal <topic> 😀",iconEmoji:null,iconCustomEmojiId:null,iconColor:0,
  isGeneral:false,pinned:false,closed:false,hidden:false,unreadCount:"9223372036854775807",unreadMentions:"0",unreadReactions:"0",lastMessageAt:null,lastMessagePreview:null});
const page=(items:TopicSummary[]=[],nextCursor:string|null=null):TopicPage=>({thread,source:"cache",items,nextCursor});
const core=(methods:Partial<CoreClient>)=>methods as CoreClient;
const tick=async()=>{for(let index=0;index<8;++index)await Promise.resolve();};
test("topic DTO validates exact cached scope, nullable observations and DB-compatible precision",()=>{
  assert.equal(validTopic({...topic(),title:"",lastMessageAt:"-9223372036854775808"},thread),true);
  for(const bad of [{...topic(),thread:{...thread,topicId:null}},{...topic(),thread:{...thread,topicId:"local:echo"}},
    {...topic(),iconColor:16777216},{...topic(),iconEmoji:undefined},{...topic(),unreadCount:"9223372036854775808"},
    {...topic(),unreadMentions:"-1"},{...topic(),lastMessageAt:"-0"}])assert.equal(validTopic(bad,thread),false);
  assert.equal(validTopic(topic(),{...thread,accountId:"foreign"}),false);assert.equal(validTopic(topic(),thread,"other"),false);
});
test("cached/remote pages preserve fresh short continuation, exact source and eight-page review bound",async()=>{
  let calls=0;const session=topicPages(core({listChatTopics:async params=>{++calls;assert.equal(params.limit,32);
    return page([topic(String(calls))],String(calls));}}),thread);
  await session.read(true);for(let index=0;index<10;++index)await session.read(false);
  assert.equal(calls,8);assert.equal(session.snapshot().capped,true);assert.equal(session.snapshot().canLoad,false);
  let repeated=0;const broken=topicPages(core({listChatTopics:async()=>page([topic(String(++repeated))],"same")}),thread);
  await broken.read(true);await broken.read(false);assert.equal(broken.snapshot().stale,true);assert.equal(broken.snapshot().items.length,1);
  for(const bad of [{...page(),source:"remote"},{...page(),thread:{...thread,topicId:"topic"}},page([topic("1"),topic("1")])]){
    const invalid=topicPages(core({listChatTopics:async()=>bad as TopicPage}),thread);await invalid.read(true);
    assert.equal(invalid.snapshot().loaded,false);assert.equal(invalid.snapshot().stale,true);assert.ok(invalid.snapshot().notice);
  }
});
test("source/owner invalidation keeps the actual pending admission and clears stale continuation",async()=>{
  let complete!:(value:TopicPage)=>void,calls=0;
  const session=topicPages(core({listChatTopics:()=>{++calls;return new Promise<TopicPage>(resolve=>{complete=resolve;});}}),thread);
  const pending=session.read(true);session.configure("remote");await session.read(true);assert.equal(calls,1);assert.equal(session.snapshot().busy,true);
  complete(page([topic()]));await pending;assert.equal(session.snapshot().items.length,0);assert.equal(session.snapshot().busy,false);
});
test("topic watch precedes reads, refreshes cached metadata and does not discard its own remote commit event",async()=>{
  let listener!:(change:CoreChange)=>void,calls=0;const client=core({subscribe:async accept=>{listener=accept;return()=>{};},
    listChatTopics:async params=>{++calls;if(params.source==="remote")listener({kind:"topics",accountId:thread.accountId,chatId:thread.chatId});
      return {...page([topic()]),source:params.source};}});
  const session=topicPages(client,thread),watch=watchTopics(client,thread,session,()=>{},()=>true);await tick();assert.equal(calls,1);
  listener({kind:"topics",accountId:thread.accountId,chatId:thread.chatId});await tick();assert.equal(calls,2);
  session.configure("remote");await watch.read(true);assert.equal(session.snapshot().loaded,true);assert.equal(session.snapshot().items.length,1);
  listener({kind:"account",accountId:thread.accountId});assert.equal(session.snapshot().items.length,0);watch.dispose();
});
test("delayed/rejected topic watches refuse manual and initial reads, disposing late setup unsubscribes",async()=>{
  let settle!:(stop:()=>void)=>void,calls=0,stops=0;const client=core({subscribe:()=>new Promise<()=>void>(resolve=>{settle=resolve;}),listChatTopics:async()=>{++calls;return page();}});
  const session=topicPages(client,thread),watch=watchTopics(client,thread,session,()=>{},()=>true);await watch.read(true);assert.equal(calls,0);
  watch.dispose();settle(()=>{++stops;});await tick();assert.equal(calls,0);assert.equal(stops,1);
  const failed=watchTopics({...client,subscribe:async()=>{throw Error("private");}},thread,session,()=>{},()=>true);await tick();await failed.read(true);
  assert.equal(calls,0);assert.equal(failed.snapshot().failed,true);failed.dispose();
});
test("addressed selection drops superseded replies and revalidates only the actual cached topic",async()=>{
  let listener!:(change:CoreChange)=>void,complete!:(value:TopicSummary)=>void,calls=0,invalidations=0;const accepted:TopicSummary[]=[];
  const client=core({subscribe:async accept=>{listener=accept;return()=>{};},getChatTopic:async params=>{
    ++calls;assert.deepEqual(params,{thread:topic().thread});return calls===1?new Promise<TopicSummary>(resolve=>{complete=resolve;}):{...topic(),title:"Updated"};}});
  const stop=watchSelectedTopic(client,topic().thread,value=>accepted.push(value),()=>{throw Error("unexpected");},()=>{++invalidations;});await tick();
  listener({kind:"topics",accountId:thread.accountId,chatId:thread.chatId});assert.equal(calls,1);complete(topic());await tick();
  assert.equal(calls,2);assert.deepEqual(accepted.map(value=>value.title),["Updated"]);assert.equal(invalidations,2);stop();
});
test("effective topic cannot invent posting rights and complete-thread text/reply/file drafts stay separate",()=>{
  const parent={thread,title:"Forum",kind:"group",isForum:true,canPost:null} as unknown as ChatSummary;
  assert.equal(topicChat(parent,topic(),true).canPost,null);assert.equal(topicChat({...parent,canPost:false},topic(),true).canPost,false);
  assert.equal(topicChat({...parent,canPost:true},{...topic(),closed:true},true).canPost,false);assert.equal(topicChat(parent,topic(),false).canPost,false);
  const client=core({});const scopes=[thread,topic().thread,topic("two").thread,{...topic().thread,accountId:"other"}];
  scopes.forEach((scope,index)=>{draftFor(client,scope).update({text:String(index)});rememberFileDraft(client,{thread:scope,sessionId:"0".repeat(32),stageId:"1".repeat(32)} as FileStage,{caption:String(index),asFile:false,spoiler:false});});
  scopes.forEach((scope,index)=>{assert.equal(draftFor(client,scope).snapshot().text,String(index));assert.equal(fileDraft(client,{thread:scope,sessionId:"0".repeat(32),stageId:"1".repeat(32)} as FileStage).caption,String(index));});
});
test("both adapters share strict topics-event validation and exact typed list/get calls",async()=>{
  const event={kind:"topics",accountId:thread.accountId,chatId:thread.chatId};assert.equal(isChange(event),true);
  for(const bad of [{...event,chatId:null},{kind:"topics",accountId:thread.accountId},{...event,accountId:""}])assert.equal(isChange(bad),false);
  const requests:unknown[]=[];const client=createNativeClient(async(_,args)=>{requests.push(args.request);return {ok:true,value:args.request&&typeof args.request==="object"&&"method" in args.request&&args.request.method==="getChatTopic"?topic():page()};});
  await client.listChatTopics({thread,source:"cache",limit:32,cursor:null});await client.getChatTopic({thread:topic().thread});
  assert.deepEqual(requests,[{method:"listChatTopics",params:{thread,source:"cache",limit:32,cursor:null}},{method:"getChatTopic",params:{thread:topic().thread}}]);
});
test("only a successful remote page issues one-use management proof; old cache DTOs still browse",async()=>{
  const session=topicPages(core({listChatTopics:async params=>({...page([topic("2")]),source:params.source,
    ...(params.source==="remote"?{actionContext:"page-proof"}:{})})}),thread);
  await session.read(true);assert.equal(session.snapshot().loaded,true);assert.equal(session.proofFor(),null);
  session.configure("remote");await session.read(true);assert.equal(session.proofFor("2"),"page-proof");
  const generation=session.snapshot().generation;assert.equal(session.consumeProof("foreign"),false);
  assert.equal(session.consumeProof("page-proof"),true);assert.equal(session.consumeProof("page-proof"),false);
  assert.equal(session.snapshot().generation,generation,"own mutation consumption must not invalidate its valid pending reply");
  assert.equal(session.proofFor("2"),null);assert.equal(session.snapshot().canLoad,false);
});
test("cache events stale remote action proof without advancing the mutation generation",async()=>{
  let listener!:(change:CoreChange)=>void;
  const client=core({subscribe:async accept=>{listener=accept;return()=>{};},listChatTopics:async params=>({...page([topic("2")]),source:params.source,
    actionContext:params.source==="remote"?"page-proof":null})});
  const session=topicPages(client,thread),watch=watchTopics(client,thread,session,()=>{},()=>true);await tick();
  session.configure("remote");await watch.read(true);const generation=session.snapshot().generation;
  listener({kind:"topics",accountId:thread.accountId,chatId:thread.chatId});assert.equal(session.proofFor("2"),null);
  assert.equal(session.snapshot().generation,generation);assert.equal(session.snapshot().stale,true);
  listener({kind:"account",accountId:thread.accountId});assert.notEqual(session.snapshot().generation,generation);watch.dispose();
});
test("malformed proof or proof attached to cache never becomes management authority",async()=>{
  for(const [source,proof] of [["cache","wrong"],["remote",3],["remote",""]] as const){
    const session=topicPages(core({listChatTopics:async()=>({...page([topic("2")]),source,actionContext:proof} as unknown as TopicPage)}),thread);
    session.configure(source);await session.read(true);assert.equal(session.snapshot().loaded,false);assert.equal(session.proofFor("2"),null);
  }
});
