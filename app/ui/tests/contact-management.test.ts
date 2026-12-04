import assert from "node:assert/strict";
import test from "node:test";
import type { ContactChange,CoreChange,CoreClient,LookupView } from "../src/core";
import { contactChangeError,contactLookup,preserveFields,validLookup,validLookupInput,watchLookup } from "../src/components/profiles/contactLookup";
import { userWork,type ContactIntent } from "../src/components/profiles/userControls";
import { createNativeClient } from "../src/core/adapters/native";
const accountId="owner",core=(value:Partial<CoreClient>)=>value as CoreClient;
const view=():LookupView=>({photoContext:null,accountId,contact:{userId:"17",displayName:"Literal <user>",firstName:"Native",lastName:"",username:"primary",phone:null,
  isContact:false,isBot:null,isDeleted:false,isPremium:null,isVerified:null},conversation:null,contactContext:"proof"});
const intent=():ContactIntent=>({accountId,userId:"17",contactContext:"proof",change:{kind:"add",fields:preserveFields()}});
const tick=async()=>{for(let index=0;index<30;++index)await Promise.resolve();};

test("lookup validates required unknown observations, honest unavailable and exactly one safe result branch",()=>{
  assert.equal(validLookup(view(),accountId,"username"),true);assert.equal(validLookup({...view(),contactContext:null},accountId,"phone"),true);
  const chat={chatId:"group",kind:"group",title:null,username:"primary",isForum:null};
  assert.equal(validLookup({photoContext:null,accountId,contact:null,conversation:chat,contactContext:null},accountId,"username"),true);
  assert.equal(validLookup({photoContext:null,accountId,contact:null,conversation:null,contactContext:null},accountId,"phone"),true);
  for(const value of [{...view(),accountId:"foreign"},{...view(),contact:{...view().contact,phone:undefined}},
    {...view(),contact:{...view().contact,isBot:undefined}},{...view(),contact:{...view().contact,isContact:null}},
    {...view(),contact:{...view().contact,isDeleted:true}},{...view(),conversation:chat},{...view(),contactContext:""},
    {...view(),contact:{...view().contact,displayName:"x".repeat(128*1024)}}])assert.equal(validLookup(value,accountId,"username"),false);
  assert.equal(validLookup({photoContext:null,accountId,contact:null,conversation:chat,contactContext:null},accountId,"phone"),false);
});
test("literal input validation has no URL/number guessing or Unicode replacement",()=>{
  for(const value of ["alias","@alias","ё".repeat(128)])assert.equal(validLookupInput("username",value),true);
  for(const value of ["","@"," ","ё".repeat(129),"\ud800"])assert.equal(validLookupInput("username",value),false);
  for(const value of ["+1234567","1","123456789012345"])assert.equal(validLookupInput("phone",value),true);
  for(const value of ["+","+1 234","１２３","https://example.invalid","1".repeat(16),"\udc00"])assert.equal(validLookupInput("phone",value),false);
});
test("explicit field intent distinguishes new initialization, hidden preservation and unknown membership",()=>{
  const user=view().contact!,newContact:ContactChange={kind:"add",fields:preserveFields()};
  assert.equal(contactChangeError(newContact,user),null);assert.ok(contactChangeError(newContact,{...user,firstName:null}));
  assert.ok(contactChangeError(newContact,{...user,isContact:null}));assert.ok(contactChangeError({kind:"remove"},user));
  const existing={...user,isContact:true};assert.equal(contactChangeError({kind:"remove"},existing),null);
  const edit:ContactChange={kind:"edit",fields:{...preserveFields(),firstName:{kind:"set",value:"Literal <new>"}}};
  assert.ok(contactChangeError(edit,existing),"unknown phone is not converted to an empty string");
  assert.equal(contactChangeError({...edit,fields:{...edit.fields,phone:{kind:"set",value:"+123"}}},existing),null);
  for(const value of [""," ","\ud800","ё".repeat(129)])assert.ok(contactChangeError({kind:"add",fields:{...preserveFields(),firstName:{kind:"set",value}}},user));
  assert.ok(contactChangeError({kind:"edit",fields:preserveFields()},{...existing,phone:"123"}));
});
test("lookup waits for real watch registration and never automatically resolves on open, failure or disposal",async()=>{
  let finish!:(stop:()=>void)=>void,calls=0,stops=0;
  const client=core({subscribe:()=>new Promise(resolve=>{finish=resolve;}),lookupUsername:async()=>{++calls;return view();}}),session=contactLookup(client,accountId);
  const watch=watchLookup(client,accountId,session,()=>{},()=>true,()=>{});await watch.read("username","alias");assert.equal(calls,0);
  watch.dispose();finish(()=>{++stops;});await tick();assert.equal(stops,1);assert.equal(calls,0);
  const failed=watchLookup({...client,subscribe:async()=>{throw Error("private");}},accountId,session,()=>{},()=>true,()=>{});await tick();
  await failed.read("username","alias");assert.equal(failed.snapshot().failed,true);assert.equal(calls,0);failed.dispose();
});
test("two lookup sessions after A to B to A share the old actual pending lane until settlement",async()=>{
  let complete!:(value:LookupView)=>void,calls=0,changed=0;
  const client=core({subscribe:async()=>()=>{},lookupPhone:()=>{++calls;return new Promise(resolve=>{complete=resolve;});}});
  const first=contactLookup(client,accountId),old=watchLookup(client,accountId,first,()=>{},()=>true,()=>{});await tick();
  const held=old.read("phone","+123");assert.equal(calls,1);old.dispose();
  const second=contactLookup(client,accountId),current=watchLookup(client,accountId,second,()=>{++changed;},()=>true,()=>{});await tick();
  assert.equal(second.snapshot().busy,true);await current.read("phone","+999");assert.equal(calls,1);const before=changed;
  complete(view());await held;await tick();assert.ok(changed>before);assert.equal(second.snapshot().busy,false);assert.equal(second.snapshot().value,null);assert.equal(calls,1);current.dispose();
});
test("editing or hard account invalidation discards held results without releasing actual admission",async()=>{
  for(const change of ["edit","account"]){let complete!:(value:LookupView)=>void,listener!:(change:CoreChange)=>void;
    const client=core({subscribe:async next=>{listener=next;return()=>{};},lookupUsername:()=>new Promise(resolve=>{complete=resolve;})}),session=contactLookup(client,accountId);
    const watch=watchLookup(client,accountId,session,()=>{},()=>true,()=>{});await tick();const held=watch.read("username","alias");
    if(change==="edit")session.edit();else listener({kind:"account",accountId});assert.equal(session.snapshot().busy,true);
    complete(view());await held;assert.equal(session.snapshot().value,null);assert.equal(session.snapshot().busy,false);watch.dispose();
  }
});
test("four held lookup lanes refuse the fifth without queueing, then release only on actual settlement",async()=>{
  const releases:((value:LookupView)=>void)[]=[],calls:string[]=[];
  const client=core({lookupUsername:params=>{calls.push(params.accountId);return new Promise(resolve=>{releases.push(resolve);});}}),ledger=userWork(client);
  const held=Array.from({length:4},(_,index)=>ledger.lookup("owner"+index,"username","alias",()=>false));
  // A false predicate never admits work at all.
  await Promise.all(held);assert.equal(calls.length,0);
  const pending=Array.from({length:4},(_,index)=>ledger.lookup("owner"+index,"username","alias",()=>true));
  await assert.rejects(ledger.lookup("fifth","username","alias",()=>true));assert.equal(calls.length,4);
  releases.forEach((release,index)=>release({...view(),accountId:"owner"+index}));await Promise.all(pending);
  assert.equal(ledger.readingLookup("owner0"),false);assert.equal(calls.length,4);
});
test("block and contact writes have the SAME actual guard; nested submitted fields remain immutable",async()=>{
  let complete!:(value:null)=>void;const calls:unknown[]=[];
  const client=core({setContact:params=>{calls.push(structuredClone(params));return new Promise(resolve=>{complete=resolve;});},setUserBlocked:async params=>{calls.push(params);return null;}}),ledger=userWork(client),input=intent();
  const held=ledger.contact(input,()=>true);if(input.change.kind!=="remove")input.change.fields.phone={kind:"set",value:"+999"};
  assert.equal(await ledger.write({accountId,userId:"17",userContext:"different",blocked:true},()=>true),null);assert.deepEqual(calls,[intent()]);
  assert.equal(ledger.contactWriting(accountId),true);complete(null);assert.equal((await held)?.kind,"confirmed");assert.equal(ledger.writing(accountId),false);
});
test("a contact action stales an old lookup yet its own receipt origin survives; no optimistic field copy or automatic read",async()=>{
  let calls=0;const client=core({subscribe:async()=>()=>{},lookupUsername:async()=>{++calls;return view();},setContact:async()=>null}),session=contactLookup(client,accountId);
  const watch=watchLookup(client,accountId,session,()=>{},()=>true,()=>{});await tick();await watch.read("username","alias");
  const origin=watch.origin(),before=structuredClone(session.snapshot().value),result=await userWork(client).contact(intent(),origin);
  assert.equal(result?.kind,"confirmed");assert.equal(origin(),true);assert.equal(watch.current()(),false);assert.equal(session.snapshot().stale,true);
  assert.deepEqual(session.snapshot().value,before);assert.equal(calls,1);session.invalidate();assert.equal(origin(),false);watch.dispose();
});
test("contact unknown marker wins; malformed reply and lost waiters never produce replay or stale success",async()=>{
  for(const mode of ["unknown","malformed","refused"]){let calls=0;const ledger=userWork(core({setContact:async()=>{++calls;
    if(mode==="malformed")return {} as unknown as null;throw {code:"unsupported",outcomeUnknown:mode==="unknown"};}}));
    assert.equal((await ledger.contact(intent(),()=>true))?.kind,mode==="refused"?"refused":"unknown");assert.equal(calls,1);
  }
  let finish!:(value:null)=>void,current=true;const ledger=userWork(core({setContact:()=>new Promise(resolve=>{finish=resolve;})})),held=ledger.contact(intent(),()=>current);
  current=false;assert.equal(ledger.writing(accountId),true);finish(null);assert.equal(await held,null);assert.equal(ledger.writing(accountId),false);
});
test("App57 adapter exposes exact params and only setContact is a physical mutation on transport loss",async()=>{
  const calls:unknown[]=[],client=createNativeClient(async(_,args)=>{calls.push(JSON.parse(args.raw as string));return {ok:true,value:null};});
  await client.lookupUsername({accountId,username:"@alias"});await client.lookupPhone({accountId,phone:"+123"});await client.setContact(intent());
  assert.deepEqual(calls,[{method:"lookupUsername",params:{accountId,username:"@alias"}},{method:"lookupPhone",params:{accountId,phone:"+123"}},{method:"setContact",params:intent()}]);
  const lost=createNativeClient(async()=>{throw Error("private phone");});await assert.rejects(lost.setContact(intent()),error=>(error as {outcomeUnknown?:boolean}).outcomeUnknown===true);
  await assert.rejects(lost.lookupPhone({accountId,phone:"+123"}),error=>(error as {outcomeUnknown?:boolean}).outcomeUnknown===undefined);
});
