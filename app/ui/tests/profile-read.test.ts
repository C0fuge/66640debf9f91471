import assert from "node:assert/strict";
import test from "node:test";
import type { CoreClient, Message, ProfileView, ThreadKey } from "../src/core";
import { profileRead, senderSelection, validProfile, watchProfile } from "../src/components/profiles/profileRead";
import { createNativeClient } from "../src/core/adapters/native";
const thread: ThreadKey = {accountId:"fixture",chatId:"chat",topicId:null};
const owner = {accountId:thread.accountId,sessionId:"a".repeat(32),contextToken:"b".repeat(32)};
const view = (): ProfileView => ({photoContext:null,accountId:thread.accountId,profile:{userId:"private-user",displayName:"",
  firstName:null,lastName:null,username:null,phone:null,bio:"Literal <script> & 😀",birthday:"--02-29",
  isBlocked:false,isContact:null,isPremium:null,commonChatsCount:"18446744073709551615",
  status:{state:"future-native-state",lastSeenAt:"-9223372036854775808",until:"9223372036854775807"}}});
const core = (read:CoreClient["getOwnProfile"]) => ({getOwnProfile:read} as CoreClient);
const target = {kind:"own" as const,accountId:thread.accountId};

test("profile observations preserve null, false, hidden year and full decimal precision",()=>{
  assert.equal(validProfile(view(),thread.accountId),true);
  assert.equal(validProfile({...view(),profile:{...view().profile,status:null}},thread.accountId),true);
});
test("missing, foreign, null and malformed profiles never become a successful card",async()=>{
  for (const invalid of [{...view(),accountId:"foreign"},{...view(),profile:null},
    {...view(),profile:{...view().profile,phone:undefined}},
    {...view(),profile:{...view().profile,commonChatsCount:"18446744073709551616"}},
    {...view(),profile:{...view().profile,commonChatsCount:"01"}},
    {...view(),profile:{...view().profile,status:{state:"offline",lastSeenAt:"-0",until:null}}}]) {
    const session=profileRead(core(async()=>invalid as ProfileView),target);
    await session.read();assert.equal(session.snapshot().value,null);assert.ok(session.snapshot().notice);
  }
});
test("a linked mention accepts the exact account and user without sender action contexts", async () => {
  const mention = { offset: 3, length: 8, userId: "9223372036854775807" };
  const selection = { messageId: "native", rowKey: "1", ownerContext: owner };
  const exact = { ...view(), profile: { ...view().profile, userId: mention.userId } };
  for (const [result, expected] of [
    [exact, exact], [view(), null], [{ ...exact, photoContext: "a".repeat(32) }, null],
  ] as const) {
    const client = { ...core(async () => view()), getMentionProfile: async (params: Parameters<NonNullable<CoreClient["getMentionProfile"]>>[0]) => {
      assert.deepEqual(params, { thread, selection, mention });
      return result;
    } };
    const session = profileRead(client, { kind: "mention", thread, selection, mention });
    await session.read();
    assert.deepEqual(session.snapshot().value, expected);
  }
});
test("refresh failures discard stale observations and never render native error details",async()=>{
  let calls=0;
  const session=profileRead(core(async()=>{if(++calls===1)return view();throw {code:"unsupported",message:"private path"};}),target);
  await session.read();assert.ok(session.snapshot().value);
  await session.read();assert.equal(session.snapshot().value,null);assert.equal(session.snapshot().notice.includes("private path"),false);
});
test("only one read per panel is admitted; invalidation and close discard a late old-run result",async()=>{
  let complete!:(value:ProfileView)=>void, calls=0;
  const session=profileRead(core(()=>{++calls;return new Promise(resolve=>{complete=resolve;});}),target);
  const pending=session.read();await session.read();assert.equal(calls,1);
  session.invalidate();complete(view());await pending;
  assert.equal(session.snapshot().value,null);assert.equal(session.snapshot().busy,false);
  assert.ok(session.snapshot().notice);
});
test("sender selection retains original history authority and permits actual topic message in whole-chat",()=>{
  const message={rowKey:"1",messageId:"native",topicId:"topic",deleted:false,delivery:null} as Message;
  assert.deepEqual(senderSelection(thread,message,owner),{rowKey:"1",messageId:"native",ownerContext:owner});
  for (const changed of [{...message,deleted:true},{...message,messageId:"local:echo"},
    {...message,rowKey:"9223372036854775808"},{...message,delivery:"sending"}]) assert.equal(senderSelection(thread,changed,owner),null);
  assert.equal(senderSelection({...thread,topicId:"other"},message,owner),null);
  assert.equal(senderSelection(thread,message,{...owner,accountId:"foreign"}),null);
  assert.equal(senderSelection(thread,message,null),null);
});
test("both native profile operations are typed reads with exact scope and opaque history selection",async()=>{
  const requests:unknown[]=[];
  const client=createNativeClient(async(_,args)=>{requests.push(JSON.parse(args.raw as string));return {ok:true,value:view()};});
  await client.getOwnProfile({accountId:thread.accountId});
  const selection={messageId:"native",rowKey:"1",ownerContext:owner};
  await client.getSenderProfile({thread,selection});
  assert.deepEqual(requests,[{method:"getOwnProfile",params:{accountId:thread.accountId}}, {method:"getSenderProfile",params:{thread,selection}}]);
  const lost=createNativeClient(async()=>{throw new Error("lost read");});
  await assert.rejects(lost.getOwnProfile({accountId:thread.accountId}),error=>{assert.equal((error as {outcomeUnknown?:boolean}).outcomeUnknown,undefined);return true;});
});

test("profile reads wait for active subscription, including explicit Refresh while setup is delayed",async()=>{
  let subscribed!:(stop:()=>void)=>void, listener!:Parameters<CoreClient["subscribe"]>[0], calls=0, stopped=0;
  const client={getOwnProfile:async()=>{++calls;return view();},subscribe:(accept:typeof listener)=>{
    listener=accept;return new Promise<()=>void>(resolve=>{subscribed=resolve;});
  }} as unknown as CoreClient;
  const session=profileRead(client,target);
  const watch=watchProfile(client,target,session,()=>{},()=>true);
  await watch.read();assert.equal(calls,0);assert.equal(watch.snapshot().watching,false);
  listener({kind:"reset"});assert.equal(calls,0);
  subscribed(()=>{++stopped;});
  for(let index=0;index<5;++index)await Promise.resolve();
  assert.equal(watch.snapshot().watching,true);assert.equal(calls,1);assert.ok(session.snapshot().value);
  listener({kind:"inventory"});assert.equal(session.snapshot().value,null);assert.equal(calls,1,"watch changes invalidate without auto refresh");
  await watch.read();assert.equal(calls,2);
  watch.dispose();assert.equal(stopped,1);await watch.read();assert.equal(calls,2);
});
test("rejected profile subscription disables initial and explicit reads without exposing native error",async()=>{
  let calls=0;
  const client={getOwnProfile:async()=>{++calls;return view();},subscribe:async()=>{throw Error("private subscribe transport");}} as unknown as CoreClient;
  const session=profileRead(client,target),watch=watchProfile(client,target,session,()=>{},()=>true);
  for(let index=0;index<5;++index)await Promise.resolve();
  assert.deepEqual(watch.snapshot(),{watching:false,failed:true});
  await watch.read();assert.equal(calls,0);assert.equal(session.snapshot().value,null);
  assert.equal(session.snapshot().notice.includes("private"),false);watch.dispose();
});
test("disposed profile watch ignores late rejection and unsubscribes late successful setup",async()=>{
  for(const rejectLate of [true,false]) {
    let settle!:(stop:()=>void)=>void,reject!:(cause:unknown)=>void,calls=0,changes=0,stops=0;
    const client={getOwnProfile:async()=>{++calls;return view();},subscribe:()=>new Promise<()=>void>((resolve,fail)=>{settle=resolve;reject=fail;})} as unknown as CoreClient;
    const session=profileRead(client,target),watch=watchProfile(client,target,session,()=>{++changes;},()=>true);
    watch.dispose();const before=changes;
    if(rejectLate)reject(Error("late old subscription"));else settle(()=>{++stops;});
    for(let index=0;index<5;++index)await Promise.resolve();
    assert.equal(changes,before);assert.equal(calls,0);assert.equal(watch.snapshot().watching,false);
    assert.equal(stops,rejectLate?0:1);assert.equal(session.snapshot().value,null);
  }
});
