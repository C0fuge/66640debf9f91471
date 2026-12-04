import assert from "node:assert/strict";
import test from "node:test";
import type { BlockedUsersPage,CommonChatsView,CoreChange,CoreClient,ProfileView } from "../src/core";
import { blockedPages,userProof,userWork,validBlockedPage,validCommonChats,watchBlocked,type BlockIntent } from "../src/components/profiles/userControls";
import { profileRead,validProfile,watchProfile } from "../src/components/profiles/profileRead";
import { createNativeClient } from "../src/core/adapters/native";
const accountId="owner",userId="user",core=(value:Partial<CoreClient>)=>value as CoreClient;
const user=(id=userId)=>({userId:id,displayName:null,firstName:null,lastName:null,username:null,isDeleted:null,isBot:null});
const page=(id=userId,nextCursor:string|null=null,userContext:string|null="proof"):BlockedUsersPage=>({accountId,items:[user(id)],nextCursor,userContext});
const common=():CommonChatsView=>({accountId,userId,items:[{chatId:"group",kind:"group",title:"Literal <group>",username:null,isForum:null}],coverage:"prefix",limit:32});
const intent=(id=userId,account=accountId):BlockIntent=>({accountId:account,userId:id,userContext:"proof",blocked:true});
const tick=async()=>{for(let index=0;index<20;++index)await Promise.resolve();};

test("bounded common prefix validates actual scope/required observations without inventing a complete page",()=>{
  assert.equal(validCommonChats(common(),accountId,userId),true);assert.equal(validCommonChats({...common(),items:[]},accountId,userId),true);
  for(const value of [{...common(),userId:"other"},{...common(),accountId:"other"},{...common(),coverage:"complete"},{...common(),limit:50},
    {...common(),items:[{...common().items[0],isForum:undefined}]},{...common(),items:[common().items[0],common().items[0]]},
    {...common(),items:[{...common().items[0],kind:"dm"}]},{...common(),items:[{...common().items[0],title:"x".repeat(128*1024)}]}])assert.equal(validCommonChats(value,accountId,userId),false);
});
test("blocked ID-only users preserve unknown fields, required nullable proof and reject malformed whole pages",()=>{
  assert.equal(validBlockedPage(page(),accountId),true);assert.equal(validBlockedPage(page(userId,null,null),accountId),true);
  for(const value of [{...page(),userContext:undefined},{...page(),nextCursor:""},{...page(),accountId:"other"},
    {...page(),items:[{...user(),isDeleted:false,isBot:undefined}]},{...page(),items:[user(),user()]},{...page(),userContext:3}])assert.equal(validBlockedPage(value,accountId),false);
  for(const value of [null,undefined,"",3,"é".repeat(2049)])assert.equal(userProof(value),false);
});
test("blocked paging counts empty/short successful pages and keeps a truthful continuation at8-page cap",async()=>{
  let calls=0;const session=blockedPages(core({listBlockedUsers:async params=>{assert.equal(params.limit,32);assert.equal(params.cursor,calls?String(calls):null);
    const count=++calls;return {...page(String(count),String(count)),items:count===1?[]:[user(String(count))]};}}),accountId);
  await session.read(true);assert.equal(session.snapshot().canLoad,true);for(let index=0;index<9;++index)await session.read(false);
  assert.equal(calls,8);assert.equal(session.snapshot().rows.length,7);assert.equal(session.snapshot().more,true);assert.equal(session.snapshot().capped,true);assert.equal(session.snapshot().canLoad,false);
});
test("duplicate IDs/cursor cycles fail while retaining prior observations for explicit refresh",async()=>{
  for(const duplicate of ["id","cursor"]){let calls=0;const session=blockedPages(core({listBlockedUsers:async()=>++calls===1?page("first","next"):
    page(duplicate==="id"?"first":"second",duplicate==="cursor"?"next":"other")}),accountId);
    await session.read(true);await session.read(false);assert.equal(session.snapshot().stale,true);assert.equal(session.snapshot().rows.length,1);
    await session.read(false);assert.equal(calls,2);
  }
});
test("held blocked read retains admission across close and reopened watch until actual settlement rerenders",async()=>{
  let complete!:(value:BlockedUsersPage)=>void,calls=0,changes=0;
  const client=core({subscribe:async()=>()=>{},listBlockedUsers:()=>{++calls;return new Promise(resolve=>{complete=resolve;});}}),session=blockedPages(client,accountId);
  const first=watchBlocked(client,accountId,session,()=>{++changes;},()=>true);await tick();assert.equal(calls,1);first.dispose();
  const second=watchBlocked(client,accountId,session,()=>{++changes;},()=>true);await tick();await second.read(true);assert.equal(calls,1);assert.equal(session.snapshot().busy,true);
  const before=changes;complete(page());await tick();assert.ok(changes>before);assert.equal(session.snapshot().busy,false);assert.equal(session.snapshot().loaded,false);second.dispose();
});
test("a new blocked session after account A to B to A cannot overlap the old A actual read",async()=>{
  let complete!:(value:BlockedUsersPage)=>void,calls=0,changed=0;
  const client=core({subscribe:async()=>()=>{},listBlockedUsers:()=>{++calls;return new Promise(resolve=>{complete=resolve;});}});
  const old=blockedPages(client,accountId),first=watchBlocked(client,accountId,old,()=>{},()=>true);await tick();assert.equal(calls,1);first.dispose();
  const replacement=blockedPages(client,accountId),second=watchBlocked(client,accountId,replacement,()=>{++changed;},()=>true);await tick();
  await second.read(true);assert.equal(calls,1);assert.equal(replacement.snapshot().busy,true);const before=changed;
  complete(page());await tick();assert.ok(changed>before);assert.equal(replacement.snapshot().busy,false);assert.equal(replacement.snapshot().loaded,false);
  assert.equal(replacement.snapshot().rows.length,0,"the old account incarnation cannot populate the new session");second.dispose();
});
test("blocked watch must settle before initial/manual reads; late disposed setup and failure stay read-only",async()=>{
  let settle!:(stop:()=>void)=>void,calls=0,stops=0;
  const client=core({subscribe:()=>new Promise(resolve=>{settle=resolve;}),listBlockedUsers:async()=>{++calls;return page();}}),session=blockedPages(client,accountId);
  const first=watchBlocked(client,accountId,session,()=>{},()=>true);await first.read(true);assert.equal(calls,0);first.dispose();settle(()=>{++stops;});await tick();assert.equal(stops,1);assert.equal(calls,0);
  const failed=watchBlocked({...client,subscribe:async()=>{throw Error("private");}},accountId,session,()=>{},()=>true);await tick();assert.equal(failed.snapshot().failed,true);await failed.read(true);assert.equal(calls,0);failed.dispose();
});
test("same-user card/list writes share one actual admission; captured request cannot change after dispatch",async()=>{
  let complete!:(value:null)=>void,calls=0;const submitted:unknown[]=[];
  const client=core({setUserBlocked:params=>{++calls;submitted.push(params);return new Promise(resolve=>{complete=resolve;});}}),ledger=userWork(client),input=intent();
  const first=ledger.write(input,()=>true);input.accountId="changed";input.blocked=false;
  assert.equal(userWork(client),ledger);assert.equal(ledger.writing(accountId,userId),true);assert.equal(await ledger.write(intent(),()=>true),null);assert.equal(calls,1);
  assert.deepEqual(submitted,[intent()]);complete(null);assert.equal((await first)?.kind,"confirmed");assert.equal(ledger.writing(accountId),false);
});
test("four actual writes stay pending; fifth refusal does not call native or consume its input",async()=>{
  const releases:((value:null)=>void)[]=[],calls:unknown[]=[];
  const ledger=userWork(core({setUserBlocked:params=>{calls.push(params);return new Promise(resolve=>{releases.push(resolve);});}}));
  const pending=Array.from({length:4},(_,index)=>ledger.write(intent(String(index),"account"+index),()=>true));
  assert.equal((await ledger.write(intent("fifth","other"),()=>true))?.kind,"refused");assert.equal(calls.length,4);
  releases.forEach(release=>release(null));await Promise.all(pending);assert.equal((await ledger.write(intent("last","other"),()=>false)),null);assert.equal(calls.length,4);
});
test("unknown marker dominates trusted refusal code; malformed/lost completion never confirms or retries",async()=>{
  for(const mode of ["unknown","malformed","refused"]){let calls=0;const ledger=userWork(core({setUserBlocked:async()=>{++calls;
    if(mode==="malformed")return {} as unknown as null;throw {code:"unsupported",outcomeUnknown:mode==="unknown"};}}));
    assert.equal((await ledger.write(intent(),()=>true))?.kind,mode==="refused"?"refused":"unknown");assert.equal(calls,1);
  }
});
test("common reads retain only actual pending identity across disposal and do not automatically refetch",async()=>{
  let complete!:(value:CommonChatsView)=>void,active=true,calls=0;const ledger=userWork(core({listCommonChats:params=>{++calls;assert.deepEqual(params,{accountId,userContext:"proof",limit:32});return new Promise(resolve=>{complete=resolve;});}}));
  const first=ledger.common(accountId,userId,"proof",()=>active);active=false;assert.equal(ledger.readingCommon(accountId,userId),true);
  assert.equal(await ledger.common(accountId,userId,"new-proof",()=>true),null);complete(common());assert.equal(await first,null);assert.equal(calls,1);assert.equal(ledger.readingCommon(accountId,userId),false);
});
test("write invalidation preserves prior observations and valid own receipt origin, never optimistic blocked flip",async()=>{
  const view:ProfileView={photoContext:null,accountId,userContext:"profile-proof",profile:{userId,displayName:"Literal",firstName:null,lastName:null,username:null,phone:null,bio:null,birthday:null,
    isBlocked:false,isContact:null,isPremium:null,commonChatsCount:null,status:null}};
  const client=core({subscribe:async()=>()=>{},getOwnProfile:async()=>view,setUserBlocked:async()=>null,listCommonChats:async()=>common()});
  const profile=profileRead(client,{kind:"own",accountId}),watch=watchProfile(client,{kind:"own",accountId},profile,()=>{},()=>true);await tick();
  assert.equal(validProfile({...view,userContext:3},accountId),false);assert.equal(validProfile({...view,userContext:undefined},accountId),true);
  const origin=watch.origin();await userWork(client).common(accountId,userId,"profile-proof",watch.current());assert.equal(profile.snapshot().proofStale,false);
  const result=await userWork(client).write(intent(),origin);assert.equal(result?.kind,"confirmed");assert.equal(origin(),true);
  assert.equal(profile.snapshot().value?.profile.isBlocked,false);assert.equal(profile.snapshot().proofStale,true);assert.equal(watch.current()(),false);
  profile.invalidate();assert.equal(origin(),false);watch.dispose();
});
test("hard owner change invalidates late write result; both adapters keep reads read-only and writes unknown on loss",async()=>{
  let complete!:(value:null)=>void,active=true;const ledger=userWork(core({setUserBlocked:()=>new Promise(resolve=>{complete=resolve;})}));
  const pending=ledger.write(intent(),()=>active);active=false;complete(null);assert.equal(await pending,null);
  const requests:unknown[]=[],client=createNativeClient(async(_,args)=>{requests.push(JSON.parse(args.raw as string));return {ok:true,value:null};});
  await client.listCommonChats({accountId,userContext:"proof",limit:32});await client.listBlockedUsers({accountId,limit:32,cursor:null});await client.setUserBlocked(intent());
  assert.deepEqual(requests.map(request=>(request as {method:string}).method),["listCommonChats","listBlockedUsers","setUserBlocked"]);
  const lost=createNativeClient(async()=>{throw Error("lost");});await assert.rejects(lost.setUserBlocked(intent()),cause=>(cause as {outcomeUnknown?:boolean}).outcomeUnknown===true);
  await assert.rejects(lost.listBlockedUsers({accountId,limit:32,cursor:null}),cause=>(cause as {outcomeUnknown?:boolean}).outcomeUnknown===undefined);
});
