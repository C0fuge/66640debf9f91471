import assert from "node:assert/strict";
import test from "node:test";
import type { AccountSessionsView,CoreChange,CoreClient,SessionSummary } from "../src/core";
import { accountSessions,accountSessionWork,sessionDate,sessionMillis,validAccountSessions,watchAccountSessions,type SessionIntent } from "../src/components/accounts/accountSessions";
import { createNativeClient } from "../src/core/adapters/native";
const accountId="owner",core=(value:Partial<CoreClient>)=>value as CoreClient;
const row=(sessionId="-9223372036854775808",current=false):SessionSummary=>({sessionId,current,device:"Literal <device>",platform:"Native platform",app:"Native <app>",ip:null,country:"",location:null,createdAt:"0",activeAt:null,official:false});
const view=():AccountSessionsView=>({accountId,items:[row("current",true),row()],sessionContext:"proof"});
const intent=(sessionId:string|null="-9223372036854775808",account=accountId):SessionIntent=>({accountId:account,sessionContext:"proof",sessionId});
const tick=async()=>{for(let index=0;index<30;++index)await Promise.resolve();};

test("sessions validate exact eleven observed fields, nullable unknown and one genuine current row",()=>{
  assert.equal(validAccountSessions(view(),accountId),true);assert.equal(validAccountSessions({...view(),sessionContext:null},accountId),true);
  assert.equal(validAccountSessions({...view(),items:[row("current",true)]},accountId),true);
  for(const value of [{...view(),accountId:"foreign"},{...view(),items:[]},{...view(),items:[row()]},{...view(),items:[row("one",true),row("two",true)]},
    {...view(),items:[row("same",true),row("same")]},{...view(),items:[row("current",true),{...row(),official:undefined}]},
    {...view(),items:[row("current",true),{...row(),current:null}]},{...view(),items:[row("current",true),{...row(),device:null}]},
    {...view(),items:[row("current",true),{...row(),ip:undefined}]},{...view(),items:[row("current",true),{...row(),ext:{private:"not permitted"}}]},
    {...view(),items:[row("current",true),{...row(),device:"é".repeat(2049)}]},{...view(),items:[row("current",true),{...row(),app:"\ud800"}]},
    {...view(),sessionContext:undefined}])assert.equal(validAccountSessions(value,accountId),false);
});
test("session times retain canonical signed64 milliseconds without lossy number coercion",()=>{
  for(const value of ["0","-1","9223372036854775807","-9223372036854775808"])assert.equal(sessionMillis(value),true);
  for(const value of [null,"-0","01","1.0","+1","9223372036854775808","-9223372036854775809"])assert.equal(sessionMillis(value),false);
  assert.equal(sessionDate("0")?.toISOString(),"1970-01-01T00:00:00.000Z");assert.equal(sessionDate("9223372036854775807"),null);
  assert.equal(validAccountSessions({...view(),items:[row("current",true),{...row(),activeAt:"-9223372036854775808"}]},accountId),true);
});
test("whole list bounds refuse too many rows or too many actual bytes rather than truncating",()=>{
  const items=Array.from({length:256},(_,index)=>row(String(index),index===0));assert.equal(validAccountSessions({...view(),items},accountId),true);
  assert.equal(validAccountSessions({...view(),items:[...items,row("extra")]},accountId),false);
  assert.equal(validAccountSessions({...view(),items:items.map(item=>({...item,device:"x".repeat(4096)}))},accountId),false);
});
test("required nullable termination never turns omitted or undefined target into all others",async()=>{
  const calls:SessionIntent[]=[],ledger=accountSessionWork(core({terminateAccountSessions:async params=>{calls.push(params);return null;}}));
  assert.equal(await ledger.terminate({accountId,sessionContext:"proof"} as SessionIntent,()=>true),null);
  assert.equal(await ledger.terminate({...intent(),sessionId:undefined} as unknown as SessionIntent,()=>true),null);
  assert.equal(calls.length,0);assert.equal((await ledger.terminate(intent(null),()=>true))?.kind,"confirmed");assert.equal(calls[0].sessionId,null);assert.ok(Object.hasOwn(calls[0],"sessionId"));
});
test("watch registration must settle before initial or explicit reads and stale setup disposes honestly",async()=>{
  let finish!:(stop:()=>void)=>void,calls=0,stops=0;
  const client=core({subscribe:()=>new Promise(resolve=>{finish=resolve;}),listAccountSessions:async()=>{++calls;return view();}}),session=accountSessions(client,accountId);
  const held=watchAccountSessions(client,accountId,session,()=>{},()=>true);await held.read();assert.equal(calls,0);held.dispose();finish(()=>{++stops;});await tick();assert.equal(calls,0);assert.equal(stops,1);
  const failed=watchAccountSessions({...client,subscribe:async()=>{throw Error("private");}},accountId,session,()=>{},()=>true);await tick();await failed.read();assert.equal(failed.snapshot().failed,true);assert.equal(calls,0);failed.dispose();
});
test("actual list admission survives old A panel disposal and a new A session without automatic reread",async()=>{
  let finish!:(value:AccountSessionsView)=>void,calls=0,changed=0;
  const client=core({subscribe:async()=>()=>{},listAccountSessions:()=>{++calls;return new Promise(resolve=>{finish=resolve;});}});
  const old=accountSessions(client,accountId),first=watchAccountSessions(client,accountId,old,()=>{},()=>true);await tick();assert.equal(calls,1);first.dispose();
  const replacement=accountSessions(client,accountId),second=watchAccountSessions(client,accountId,replacement,()=>{++changed;},()=>true);await tick();await second.read();
  assert.equal(calls,1);assert.equal(replacement.snapshot().busy,true);const before=changed;finish(view());await tick();assert.ok(changed>before);
  assert.equal(replacement.snapshot().busy,false);assert.equal(replacement.snapshot().value,null);assert.equal(calls,1);second.dispose();
});
test("an admitted write stales old observations while preserving its own immutable receipt origin",async()=>{
  let calls=0;const client=core({subscribe:async()=>()=>{},listAccountSessions:async()=>{++calls;return view();},terminateAccountSessions:async()=>null});
  const session=accountSessions(client,accountId),watch=watchAccountSessions(client,accountId,session,()=>{},()=>true);await tick();const before=structuredClone(session.snapshot().value),target=session.snapshot().value!.items[1];
  assert.equal(watch.current(session.snapshot().value!.items[0])(),false);assert.equal(watch.current(target)(),true);
  const origin=watch.origin(),result=await accountSessionWork(client).terminate(intent(),origin);assert.equal(result?.kind,"confirmed");assert.equal(origin(),true);
  assert.equal(session.snapshot().stale,true);assert.deepEqual(session.snapshot().value,before);assert.equal(calls,1);assert.equal(watch.current(target)(),false);
  session.invalidate();assert.equal(origin(),false);watch.dispose();
});
test("held write survives close and remount; same account list/new write stay unavailable until actual settlement",async()=>{
  let finish!:(value:null)=>void,calls=0,reads=0;
  const client=core({subscribe:async()=>()=>{},listAccountSessions:async()=>{++reads;return view();},terminateAccountSessions:()=>{++calls;return new Promise(resolve=>{finish=resolve;});}}),ledger=accountSessionWork(client);
  let original=true;const input=intent(),held=ledger.terminate(input,()=>original);input.sessionId=null;assert.equal(ledger.writing(accountId),true);original=false;
  const session=accountSessions(client,accountId),watch=watchAccountSessions(client,accountId,session,()=>{},()=>true);await tick();await watch.read();
  assert.equal(reads,0);assert.equal(await ledger.terminate(intent(null),()=>true),null);assert.equal(calls,1);finish(null);assert.equal(await held,null);await tick();assert.equal(reads,0);assert.equal(ledger.writing(accountId),false);
  await watch.read();assert.equal(reads,1);watch.dispose();
});
test("termination invalidates a previously admitted held list instead of adopting an old action context",async()=>{
  let finish!:(value:AccountSessionsView)=>void;
  const client=core({subscribe:async()=>()=>{},listAccountSessions:()=>new Promise(resolve=>{finish=resolve;}),terminateAccountSessions:async()=>null});
  const session=accountSessions(client,accountId),watch=watchAccountSessions(client,accountId,session,()=>{},()=>true);await tick();
  await accountSessionWork(client).terminate(intent(null),()=>true);finish(view());await tick();assert.equal(session.snapshot().value,null);assert.equal(session.snapshot().stale,true);watch.dispose();
});
test("hard lifecycle change discards late confirmation and unrelated preferences do not relist",async()=>{
  let listener!:(change:CoreChange)=>void,finish!:(value:null)=>void,calls=0;
  const client=core({subscribe:async next=>{listener=next;return()=>{};},listAccountSessions:async()=>{++calls;return view();},terminateAccountSessions:()=>new Promise(resolve=>{finish=resolve;})});
  const session=accountSessions(client,accountId),watch=watchAccountSessions(client,accountId,session,()=>{},()=>true);await tick();listener({kind:"preferences"});assert.equal(calls,1);
  const original=watch.origin(),held=accountSessionWork(client).terminate(intent(),original);listener({kind:"account",accountId});assert.equal(original(),false);finish(null);assert.equal(await held,null);assert.equal(calls,1);watch.dispose();
});
test("four actual session operations bound the client ledger with no waiting fifth request",async()=>{
  const releases:((value:null)=>void)[]=[],calls:string[]=[],ledger=accountSessionWork(core({terminateAccountSessions:params=>{calls.push(params.accountId);return new Promise(resolve=>{releases.push(resolve);});}}));
  const pending=Array.from({length:4},(_,index)=>ledger.terminate(intent(null,"owner"+index),()=>true));assert.equal((await ledger.terminate(intent(null,"fifth"),()=>true))?.kind,"refused");assert.equal(calls.length,4);
  releases.forEach(release=>release(null));await Promise.all(pending);assert.equal(ledger.writing("owner0"),false);
});
test("unknown marker dominates refusal and malformed null-success contract cannot confirm or replay",async()=>{
  for(const mode of ["unknown","refused","malformed"]){let calls=0;const ledger=accountSessionWork(core({terminateAccountSessions:async()=>{++calls;
    if(mode==="malformed")return {} as unknown as null;throw {code:"unsupported",outcomeUnknown:mode==="unknown"};}}));
    assert.equal((await ledger.terminate(intent(),()=>true))?.kind,mode==="refused"?"refused":"unknown");assert.equal(calls,1);
  }
});
test("App59 adapter keeps list read-only and sends explicit-null target unchanged with mutation unknown on loss",async()=>{
  const calls:unknown[]=[],client=createNativeClient(async(_,args)=>{calls.push(JSON.parse(args.raw as string));return {ok:true,value:null};});
  await client.listAccountSessions({accountId});await client.terminateAccountSessions(intent(null));
  assert.deepEqual(calls,[{method:"listAccountSessions",params:{accountId}},{method:"terminateAccountSessions",params:intent(null)}]);
  const lost=createNativeClient(async()=>{throw Error("private IP/device");});await assert.rejects(lost.terminateAccountSessions(intent()),error=>(error as {outcomeUnknown?:boolean}).outcomeUnknown===true);
  await assert.rejects(lost.listAccountSessions({accountId}),error=>(error as {outcomeUnknown?:boolean}).outcomeUnknown===undefined);
});
