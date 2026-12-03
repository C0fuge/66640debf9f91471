import assert from "node:assert/strict";
import test from "node:test";
import type { CoreClient,MemberPage,MemberPreview,ThreadKey } from "../src/core";
import { memberName,memberPages,validMemberPage,watchMembers } from "../src/components/thread/members";
import { createNativeClient } from "../src/core/adapters/native";
import { chatSettingsWork } from "../src/components/chatSettingsWork";
const thread:ThreadKey={accountId:"fixture",chatId:"group",topicId:null};
const member=(id:string):MemberPreview=>({userId:id,role:"member",displayName:null,firstName:null,lastName:null,username:null,
  isBot:null,isContact:null,rank:null,joinedAt:null});
const page=(items:MemberPreview[]=[],nextCursor:string|null=null):MemberPage=>({thread,filter:"all",items,nextCursor,total:null});
const core=(listChatMembers:CoreClient["listChatMembers"])=>({listChatMembers} as unknown as CoreClient);
const tick=async()=>{for(let index=0;index<5;++index)await Promise.resolve();};

test("member previews retain privacy omissions/empty observations and precise native count/time",()=>{
  const minimal=member("deleted-user");assert.equal(memberName(minimal),"Name unavailable");
  assert.equal(memberName({...minimal,displayName:"",firstName:"Literal <first>",lastName:"😀"}),"Literal <first> 😀");
  assert.equal(validMemberPage({...page([{...minimal,isBot:false,joinedAt:"-9223372036854775808"}]),total:"18446744073709551615"},thread,"all"),true);
  assert.equal(validMemberPage(page([{...minimal,displayName:"",rank:"",joinedAt:"9223372036854775807"}]),thread,"all"),true);
});
test("member pages reject wrong scope/filter, provisional identities, missing observations and numeric overflow",()=>{
  for(const bad of [{...page(),thread:{...thread,accountId:"foreign"}},{...page(),thread:{...thread,topicId:"topic"}},
    {...page(),filter:"admins"},{...page(),total:"18446744073709551616"},{...page(),total:"01"},page([{...member("local:echo")}]),
    page([{...member("1"),role:"future"} as unknown as MemberPreview]),page([{...member("1"),rank:undefined} as unknown as MemberPreview]),
    page([{...member("1"),joinedAt:"-0"}]),page([{...member("1"),joinedAt:"9223372036854775808"}])])assert.equal(validMemberPage(bad,thread,"all"),false);
});
test("native totals never imply exhaustion and empty/short pages preserve their continuation",async()=>{
  let calls=0;const session=memberPages(core(async params=>{++calls;assert.equal(params.filter,"all");
    assert.equal(params.cursor,calls===1?null:"next");return {...page(calls===1?[]:[member("1")],calls===1?"next":null),total:"0"};}),thread);
  await session.read(true);assert.equal(session.snapshot().canLoad,true);assert.equal(session.snapshot().total,"0");
  await session.read(false);assert.equal(session.snapshot().more,false);assert.equal(session.snapshot().items.length,1);
});
test("member review caps at eight pages and detects repeated cursors and duplicate IDs",async()=>{
  let calls=0;const session=memberPages(core(async()=>{++calls;return page([member(String(calls))],String(calls));}),thread);
  await session.read(true);for(let index=0;index<9;++index)await session.read(false);
  assert.equal(calls,8);assert.equal(session.snapshot().capped,true);assert.equal(session.snapshot().canLoad,false);
  for(const mode of ["id","cursor"]){
    let count=0;const broken=memberPages(core(async()=>++count===1?page([member("1")],"next"):
      page([member(mode==="id"?"1":"2")],mode==="cursor"?"next":"last")),thread);
    await broken.read(true);await broken.read(false);assert.equal(broken.snapshot().stale,true);assert.ok(broken.snapshot().notice);
    await broken.read(false);assert.equal(count,2);
  }
});
test("filter/run invalidation discards late members and retains one actual pending request",async()=>{
  let complete!:(value:MemberPage)=>void,calls=0;const session=memberPages(core(()=>{++calls;return new Promise(resolve=>{complete=resolve;});}),thread);
  const old=session.read(true);session.configure("admins");await session.read(true);assert.equal(calls,1);assert.equal(session.snapshot().busy,true);
  complete(page([member("old")]));await old;assert.equal(session.snapshot().items.length,0);assert.equal(session.snapshot().busy,false);
  assert.equal(session.snapshot().total,null);assert.equal(session.snapshot().loaded,false);
  const scoped=memberPages(core(async()=>{throw Error("topic membership must never be requested");}),{...thread,topicId:"topic"});
  await scoped.read(true);assert.equal(scoped.snapshot().loaded,false);
});
test("member filter can revoke its own refresh while other account work keeps navigation blocked",async()=>{
  let complete!:(value:MemberPage)=>void;
  const client=core(()=>new Promise(resolve=>{complete=resolve;})),session=memberPages(client,thread),work=chatSettingsWork(client);
  const pending=work.run(thread.accountId,()=>session.read(true),session);
  assert.equal(work.busy(thread.accountId),true);assert.equal(work.busyExcept(thread.accountId,session),false);
  assert.equal(work.busyExcept(thread.accountId,{}),true,"a replacement view cannot bypass the original read");
  session.configure("banned");assert.equal(session.snapshot().busy,true);
  await assert.rejects(work.run(thread.accountId,async()=>null,session),{code:"conflict"});
  complete(page([member("old")]));await pending;
  assert.equal(session.snapshot().filter,"banned");assert.deepEqual(session.snapshot().items,[]);assert.equal(work.busy(thread.accountId),false);
  let finish!:()=>void;const mutation=work.run(thread.accountId,()=>new Promise<void>(resolve=>{finish=resolve;}));
  assert.equal(work.busyExcept(thread.accountId,session),true,"unowned account work still blocks the filter");
  finish();await mutation;assert.equal(work.busyExcept(thread.accountId,session),false);
});
test("member watch activates before initial/manual reads and ignores disposed or rejected setup",async()=>{
  let settle!:(stop:()=>void)=>void,calls=0,stops=0;
  const client={listChatMembers:async()=>{++calls;return page();},subscribe:()=>new Promise<()=>void>(resolve=>{settle=resolve;})} as unknown as CoreClient;
  const session=memberPages(client,thread),watch=watchMembers(client,thread,session,()=>{},()=>true);
  await watch.read(true);assert.equal(calls,0);settle(()=>{++stops;});await tick();assert.equal(calls,1);
  watch.dispose();await watch.read(true);assert.equal(calls,1);assert.equal(stops,1);
  const pending=watchMembers(client,thread,session,()=>{throw Error("disposed");},()=>true);pending.dispose();settle(()=>{++stops;});await tick();assert.equal(stops,2);
  const failed=watchMembers({...client,subscribe:async()=>{throw Error("private native details");}},thread,session,()=>{},()=>true);
  await tick();await failed.read(true);assert.equal(failed.snapshot().failed,true);assert.equal(calls,1);failed.dispose();
});
test("native member adapter exposes only exact thread/filter/cursor read params",async()=>{
  const requests:unknown[]=[];const client=createNativeClient(async(_,args)=>{requests.push(JSON.parse(args.raw as string));return {ok:true,value:page()};});
  const params={thread,filter:"banned" as const,limit:32,cursor:null};await client.listChatMembers(params);
  assert.deepEqual(requests,[{method:"listChatMembers",params}]);
  const lost=createNativeClient(async()=>{throw Error("lost read");});await assert.rejects(lost.listChatMembers(params),error=>{
    assert.equal((error as {outcomeUnknown?:boolean}).outcomeUnknown,undefined);return true;
  });
});
