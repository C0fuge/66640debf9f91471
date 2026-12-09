import assert from "node:assert/strict";
import test from "node:test";
import type { AccountSummary,ChatSummary,CoreClient,GroupCreateChoices,GroupCreateReview,PluginSummary,ThreadKey } from "../src/core";
import { creationTitle,validGroupCreateChoices,validGroupCreateReview,validGroupCreateParams,decodeGroupCreateRefusal,isGroupCreateRefusal,groupCreateUnknown } from "../src/core/groupCreate";
import { groupCreateAccess,groupCreateSession,prepareCreatedGroupNavigation } from "../src/components/groups/groupCreate";
import { groupActionLedger } from "../src/components/groups/groupActionLedger";
import { chatSettingsWork } from "../src/components/chatSettingsWork";
import { createClient } from "../src/core/adapters/client";
import { createNativeClient } from "../src/core/adapters/native";
import { createBrowserClient } from "../src/core/adapters/browser";
const account:AccountSummary={accountId:"account",pluginId:"plugin",label:"Human <account>",enabled:true,phase:"running",state:"connected",reconnecting:false};
const plugin:PluginSummary={pluginId:"plugin",name:"Fixture",brandColor:null,phase:"running",negotiatedApi:{major:1,minor:9},capabilities:{"chat.get":true,"contacts.list":true,"group.create":true,"group.create.preview":true},authMethods:[],settingsSchema:null};
const access={read:true,accountLabel:account.label!,scope:"original-run"};
const thread:ThreadKey={accountId:"account",chatId:"-123",topicId:null};
const core=(v:Partial<CoreClient>)=>v as CoreClient;
const choices=():GroupCreateChoices=>({accountId:"account",choiceContext:"private-choice",items:[{userId:"12345",label:"Same <script> person",username:"first_person"},{userId:"67890",label:"Same <script> person",username:"second_person"}]});
const review=(patch:Partial<GroupCreateReview>={}):GroupCreateReview=>({accountId:"account",context:"private-review",title:" Exact <group> & title ",userId:"67890",userLabel:"Fresh <person>",kind:"basicGroup",autoDeleteSeconds:0,canCreate:true,...patch});
const refusal=()=>decodeGroupCreateRefusal({ok:false,error:{code:"unavailable",message:"The group was not created.",retrySafe:false,groupCreate:{version:1,outcome:"not_created",basis:"telegram_rejected",retrySafe:false}}})!;
function session(client:CoreClient,getAccess=()=>access){const s=groupCreateSession(client,"account",getAccess);s.activate();return s;}
async function prepared(s:ReturnType<typeof session>){s.setTitle(review().title);await s.choose();assert.equal(s.canReview(),false,"no automatic selection even with a retained draft");s.select("67890");return s.review();}

test("account gate requires live actual inventory API1.9 and literal caps + all four methods",()=>{
 const client=core({readGroupCreateChoices:async()=>choices(),reviewGroupCreate:async()=>review(),createGroup:async()=>({thread,openContext:"open"}),openCreatedGroup:async()=>({thread})});assert.equal(groupCreateAccess(client,account,plugin).read,true);
 for(const negotiatedApi of [undefined,null,{major:1,minor:8},{major:2,minor:9},{major:1,minor:9.5}])assert.equal(groupCreateAccess(client,account,{...plugin,negotiatedApi}).read,false);
 for(const key of Object.keys(plugin.capabilities!))for(const value of [false,"true",{},1,null])assert.equal(groupCreateAccess(client,account,{...plugin,capabilities:{...plugin.capabilities,[key]:value} as PluginSummary["capabilities"]}).read,false);
 for(const changed of [{...account,reconnecting:true},{...account,enabled:false},{...account,label:null},{...account,state:"disconnected"}])assert.equal(groupCreateAccess(client,changed,plugin).read,false);
 assert.equal(groupCreateAccess(core({}),account,plugin).read,false);
});
test("MAX creation uses the exact API 1.18 review profile with saved contacts",()=>{
 const client=core({readGroupCreateChoices:async()=>choices(),reviewGroupCreate:async()=>review(),createGroup:async()=>({thread,openContext:"open"}),openCreatedGroup:async()=>({thread})});
 const maxAccount={...account,pluginId:"max"};
 const maxPlugin:PluginSummary={...plugin,pluginId:"max",negotiatedApi:{major:1,minor:18},
  capabilities:{"chat.get":true,"group.create.preview":true,"group.create":{kinds:["group"],review_profile:2}}};
 assert.equal(groupCreateAccess(client,maxAccount,maxPlugin).read,true);
 assert.equal(groupCreateAccess(client,maxAccount,{...maxPlugin,negotiatedApi:{major:1,minor:17}}).read,false);
 const invalid:NonNullable<PluginSummary["capabilities"]>[string][]=[
  true,{kinds:["group"]},{kinds:["group","channel"],review_profile:2},{kinds:["group"],review_profile:1},
 ];
 for(const create of invalid)assert.equal(groupCreateAccess(client,maxAccount,{...maxPlugin,
  capabilities:{...maxPlugin.capabilities,"group.create":create}}).read,false);
});
test("literal title UTF16/control/bidi and closed required-null DTO validation",()=>{
 assert.equal(creationTitle("😀".repeat(64)),true);assert.equal(creationTitle("😀".repeat(65)),false);
 for(const title of ["","   ","x\u0085","x\u061c","x\u200e","x\u202e","x\u2066","x\n","x\ud800"])assert.equal(creationTitle(title),false);
 assert.equal(creationTitle(" Exact <b> & title "),true);
 assert.equal(validGroupCreateChoices(choices(),"account"),true);assert.equal(validGroupCreateChoices({...choices(),choiceContext:null},"account"),true);
 for(const field of Object.keys(choices())){const bad={...choices()} as Record<string,unknown>;delete bad[field];assert.equal(validGroupCreateChoices(bad,"account"),false);}
 assert.equal(validGroupCreateChoices({...choices(),items:[...choices().items,choices().items[0]]},"account"),false);
 for(const bad of [{...choices(),extra:null},{...choices(),items:[{userId:"12345",label:"Name",username:null,phone:"hidden"}]},{...choices(),accountId:"other"}])assert.equal(validGroupCreateChoices(bad,"account"),false);
 const input={accountId:"account",title:review().title,userId:"67890"};assert.equal(validGroupCreateReview(review(),input),true);assert.equal(validGroupCreateReview(review({context:null,userLabel:null,kind:null,autoDeleteSeconds:null,canCreate:false}),input),true);
 for(const field of Object.keys(review())){const bad={...review()} as Record<string,unknown>;delete bad[field];assert.equal(validGroupCreateReview(bad,input),false);}
 for(const patch of [{autoDeleteSeconds:false},{autoDeleteSeconds:-1},{autoDeleteSeconds:2147483648},{autoDeleteSeconds:1.5},{canCreate:"true"},{context:null},{title:"trimmed"},{userId:"12345"},{extra:null}])assert.equal(validGroupCreateReview({...review(),...patch},input),false);
 assert.equal(validGroupCreateParams("createGroup",{accountId:"account",context:"proof"}),true);for(const extra of [{title:"x"},{userId:"12345"},{thread},{ttl:0}])assert.equal(validGroupCreateParams("createGroup",{accountId:"account",context:"proof",...extra}),false);
});
test("only explicit choose/radio/review/final; immutable fresh label and explicit TTL0; pure same-row Open every time",async()=>{
 const calls:unknown[]=[],source=choices(),client=core({readGroupCreateChoices:async p=>{calls.push(["choices",p]);return source;},reviewGroupCreate:async p=>{calls.push(["review",p]);return review();},createGroup:async p=>{calls.push(["create",p]);return {thread,openContext:"independent-open"};},openCreatedGroup:async p=>{calls.push(["open",p]);return {thread};}}),s=session(client);
 assert.equal(calls.length,0);assert.equal(await s.review(),null);const a=(await prepared(s))!;assert.equal(a.userLabel,"Fresh <person>");assert.equal(a.autoDeleteSeconds,0);assert.equal(Object.isFrozen(a),true);assert.equal(calls.length,2);
 const receipt=(await s.perform(a))!;assert.equal(receipt.phase,"acknowledged");assert.equal(calls.length,3);await s.perform(a);assert.equal(calls.length,3);assert.deepEqual(await s.open(receipt),thread);assert.deepEqual(await s.open(receipt),thread);
 assert.deepEqual(calls.slice(2),[["create",{accountId:"account",context:"private-review"}],["open",{accountId:"account",openContext:"independent-open"}],["open",{accountId:"account",openContext:"independent-open"}]]);
 assert.doesNotMatch(JSON.stringify(receipt),/private-choice|private-review|independent-open|12345|67890|chatId|phone|hash/);s.dispose();
});
test("request-admission clock includes preview latency once and does not inherit a consumed choice expiry",async()=>{
 const real=Date.now;let now=1000;Date.now=()=>now;
 try{let finish!:(v:GroupCreateReview)=>void;const s=session(core({readGroupCreateChoices:async()=>choices(),reviewGroupCreate:()=>new Promise(resolve=>{finish=resolve;})}));s.setTitle(review().title);await s.choose();s.select("67890");now=50_000;const pending=s.review();now=75_000;finish(review({autoDeleteSeconds:86400}));const a=(await pending)!;assert.equal(a.autoDeleteSeconds,86400);assert.equal(s.canSubmit(a),true);now=109_999;assert.equal(s.canSubmit(a),true);now=110_000;assert.equal(s.canSubmit(a),false);s.dispose();
 const expired=session(core({readGroupCreateChoices:async()=>choices(),reviewGroupCreate:async()=>{now+=60_000;return review();}}));assert.equal(await prepared(expired),null);expired.dispose();
 }finally{Date.now=real;}
});
test("title/selection/scope/method/refresh and every shared sibling admission revoke exact review",async()=>{
 let current={...access},fail=false;const client=core({readGroupCreateChoices:async()=>{if(fail)throw Error();return choices();},reviewGroupCreate:async()=>review()}),s=session(client,()=>current);
 for(const invalidate of [()=>s.setTitle("other"),()=>s.select("12345"),()=>s.invalidate(true),()=>{current={...current,scope:"new-run"};},()=>chatSettingsWork(client).run("account",async()=>null)]){current={...access};const a=(await prepared(s))!;await invalidate();assert.equal(s.canSubmit(a),false);}
 current={...access};const a=(await prepared(s))!;fail=true;await s.choose();assert.equal(s.canSubmit(a),false);assert.equal(s.canReview(),false);fail=false;await prepared(s);client.createGroup=async()=>({thread,openContext:"new"});assert.equal(s.canReview(),false);s.dispose();
});
test("held actual client promise blocks account actions across remount; late result cannot heal unknown",async()=>{
 let finish!:(v:{thread:ThreadKey;openContext:string})=>void,writes=0;const client=core({readGroupCreateChoices:async()=>choices(),reviewGroupCreate:async()=>review(),createGroup:()=>{++writes;return new Promise(resolve=>{finish=resolve;});}}),s=session(client);const pending=s.perform((await prepared(s))!);assert.equal(s.snapshot().receipts[0].phase,"pending");s.dispose();const remount=session(client);
 assert.equal(remount.snapshot().busy,true);assert.equal(remount.snapshot().draft.title,review().title);await assert.rejects(chatSettingsWork(client).run("account",async()=>null),{code:"conflict"});await remount.choose();assert.equal(writes,1);finish({thread,openContext:"late-open"});await pending;assert.equal(remount.snapshot().receipts[0].phase,"unknown");await remount.choose();assert.equal(remount.snapshot().receipts[0].phase,"unknown");assert.equal(await remount.open(remount.snapshot().receipts[0]),null);remount.dispose();
});
test("partial creation unknown persists; separate new action warning acknowledgment then fresh choices/review",async()=>{
 let writes=0;const client=core({readGroupCreateChoices:async()=>choices(),reviewGroupCreate:async()=>review(),createGroup:async()=>{if(++writes===1)throw groupCreateUnknown();return {thread,openContext:"open"};}}),s=session(client);await s.perform((await prepared(s))!);assert.equal(s.snapshot().receipts[0].phase,"unknown");const a=(await prepared(s))!;assert.equal(s.canSubmit(a),false);await s.perform(a);assert.equal(writes,1);await s.perform({...a,newIntent:true});assert.equal(writes,2);assert.deepEqual(s.snapshot().receipts.map(r=>r.phase),["unknown","acknowledged"]);s.dispose();
});
test("strict internal refusal only; forged throws/generic codes/late expiry stay unknown",async()=>{
 assert.equal(isGroupCreateRefusal(refusal()),true);assert.equal(isGroupCreateRefusal(structuredClone(refusal())),false);
 for(const cause of [refusal(),structuredClone(refusal()),{code:"conflict"},{code:"unavailable",message:"The group was not created."}]){const s=session(core({readGroupCreateChoices:async()=>choices(),reviewGroupCreate:async()=>review(),createGroup:async()=>{throw cause;}}));await s.perform((await prepared(s))!);assert.equal(s.snapshot().receipts[0].phase,isGroupCreateRefusal(cause)?"refused":"unknown");s.dispose();}
});
test("stale Open never changes acknowledged receipt or repeats creation; account A-B-A retains independent drafts",async()=>{
 let stale=false,writes=0;const client=core({readGroupCreateChoices:async()=>choices(),reviewGroupCreate:async()=>review(),createGroup:async()=>{++writes;return {thread,openContext:"open"};},openCreatedGroup:async()=>{if(stale)throw Error();return {thread};}}),a=session(client);const r=(await a.perform((await prepared(a))!))!;stale=true;assert.equal(await a.open(r),null);assert.equal(r.phase,"acknowledged");assert.equal(writes,1);a.dispose();const b=groupCreateSession(client,"beta",()=>({...access,accountLabel:"Beta"}));b.activate();b.setTitle("Beta draft");b.dispose();const again=session(client);assert.equal(again.snapshot().draft.title,review().title);assert.equal(again.snapshot().receipts[0],r);assert.equal(again.canReview(),false);again.dispose();
});
test("creation and all nine sibling families compete for the same64 safe entries",async()=>{
 const client=core({readGroupCreateChoices:async()=>choices(),reviewGroupCreate:async()=>review()}),ledger=groupActionLedger(client),s=session(client);
 for(let i=0;i<63;i++){const common={thread:{accountId:"other",chatId:String(i),topicId:null},targetLabel:"Other",phase:i%2?"unknown" as const:"pending" as const,notice:""};switch(i%9){
  case 0:ledger.admit({...common,field:"title",value:"safe"});break;case 1:ledger.admit({...common,field:"slowMode",seconds:5});break;case 2:ledger.admit({...common,field:"inviteLink",operation:"reuse"});break;case 3:ledger.admit({...common,field:"permissions",permissions:{change_info:false}});break;case 4:ledger.admit({...common,field:"memberInvite",operation:"addMember",accountLabel:"Account",userLabel:"Person"});break;case 5:ledger.admit({...common,field:"memberBan",operation:"unban",accountLabel:"Account",userLabel:"Person",permanentMeaning:true});break;case 6:ledger.admit({...common,field:"memberAdmin",operation:"promote",accountLabel:"Account",userLabel:"Person",before:null,after:null,beforeBaseAccess:false,afterBaseAccess:false,rank:null});break;case 7:ledger.admit({...common,field:"joinRequest",operation:"decline",accountLabel:"Account",userLabel:"Person",meaning:"dismissRequest"});break;default:ledger.admit({...common,field:"photo",operation:"remove",accountLabel:"Account"});}}
 ledger.admitCreation({accountId:"other",accountLabel:"Other account",targetLabel:"Other title",userLabel:"Person",phase:"unknown",notice:""});assert.equal(new Set(ledger.history.map(r=>r.field)).size,10);assert.equal(ledger.capacityBlocked(),true);assert.equal(s.canChoose(),false);assert.equal(ledger.receipts.length+ledger.creationReceipts.length,64);assert.equal(ledger.admitCreation({accountId:"account",accountLabel:"Account",targetLabel:"Title",userLabel:"Person",phase:"unknown",notice:""}),null);
 ledger.receipts[62].phase="refused";assert.equal(s.canChoose(),true);assert.ok(ledger.admitCreation({accountId:"account",accountLabel:"Account",targetLabel:"Title",userLabel:"Person",phase:"acknowledged",notice:""}));assert.equal(ledger.receipts.length+ledger.creationReceipts.length,64);assert.equal(ledger.creationReceipts[0].phase,"unknown");s.dispose();
});

// Both concrete transports share the closed decoder and never resend a mutation.
class Socket {protocol="ch-core-v1";sent:Record<string,unknown>[]=[];onopen?:()=>void;onmessage?:(e:{data:string})=>void;onclose?:()=>void;send(v:string){this.sent.push(JSON.parse(v));}close(){this.onclose?.();}receive(v:unknown){this.onmessage?.({data:JSON.stringify(v)});}authenticate(){this.onopen?.();this.receive({ready:true});}}
async function transports(reply:unknown,run:(client:CoreClient)=>Promise<void>){
 let nativeCalls=0;const native=createNativeClient(async()=>{++nativeCalls;return reply;});await run(native);assert.equal(nativeCalls,1);
 const socket=new Socket(),browser=createBrowserClient("synthetic-token",()=>socket as unknown as WebSocket),sub=browser.subscribe(()=>{});socket.authenticate();const stop=await sub;const promise=run(browser);const sent=socket.sent.at(-1)!;socket.receive({id:sent.id,reply});await promise;assert.equal(socket.sent.filter(row=>Object.hasOwn(row,"request")).length,1);stop();socket.close();
}
test("both transports strictly decode success/nulls and exact normalized refusal, no generic failure classification",async()=>{
 await transports({ok:true,value:{thread,openContext:"independent-open"}},async client=>assert.deepEqual(await client.createGroup({accountId:"account",context:"review"}),{thread,openContext:"independent-open"}));
 for(const reply of [{ok:true,value:{thread}},{ok:true,value:{thread:{accountId:"account",chatId:"-123"},openContext:"open"}},{ok:true,value:{thread,openContext:"open",extra:null}},{ok:false,error:{code:"conflict",message:"The group was not created.",retrySafe:false}},null])await transports(reply,async client=>assert.rejects(client.createGroup({accountId:"account",context:"review"}),error=>{assert.deepEqual(error,groupCreateUnknown());return true;}));
 await transports({ok:false,error:{code:"unavailable",message:"The group was not created.",retrySafe:false,groupCreate:{version:1,outcome:"not_created",basis:"not_dispatched",retrySafe:false}}},async client=>assert.rejects(client.createGroup({accountId:"account",context:"review"}),error=>isGroupCreateRefusal(error)));
 await transports({ok:true,value:review({context:null,userLabel:null,kind:null,autoDeleteSeconds:null,canCreate:false})},async client=>assert.deepEqual(await client.reviewGroupCreate({accountId:"account",choiceContext:"choice",userId:"67890",title:review().title}),review({context:null,userLabel:null,kind:null,autoDeleteSeconds:null,canCreate:false})));
});
test("thrown transport lookalike is unknown and invalid input never sends",async()=>{
 let calls=0;const client=createClient(async()=>{++calls;throw refusal();},async()=>()=>{});await assert.rejects(client.createGroup({accountId:"account",context:"review"}),groupCreateUnknown());assert.equal(calls,1);await assert.rejects(client.createGroup({accountId:"account",context:""}));assert.equal(calls,1);
});

test("creation admission invalidates a genuine sibling photo review, and sibling read invalidates creation",async()=>{
 const {groupPhotoSession}=await import("../src/components/groups/groupPhoto");
 const photoThread:ThreadKey={accountId:"account",chatId:"other-group",topicId:null};
 const client=core({readGroupCreateChoices:async()=>choices(),reviewGroupCreate:async()=>review(),createGroup:async()=>({thread,openContext:"open"}),readGroupPhoto:async()=>({thread:photoThread,context:"photo-proof",title:"Photo group",kind:"supergroup",state:"present",canRemove:true}),removeGroupPhoto:async()=>null});
 const creation=session(client),photo=groupPhotoSession(client,photoThread,()=>({read:true,set:true,accountLabel:"Human account",scope:"same-run"}));photo.activate();
 await photo.read();const photoAction=photo.review()!;assert.equal(photo.canSubmit(photoAction),true);await creation.choose();assert.equal(photo.canSubmit(photoAction),false);
 const createAction=(await prepared(creation))!;assert.equal(creation.canSubmit(createAction),true);await photo.read();assert.equal(creation.canSubmit(createAction),false);creation.dispose();photo.dispose();
});
test("expired dispatched result and exact refusal never adopt late or gain an Open route",async()=>{
 const real=Date.now;let now=1000;Date.now=()=>now;
 try{for(const denied of [false,true]){let finish!:(v:{thread:ThreadKey;openContext:string})=>void,fail!:(e:unknown)=>void;const client=core({readGroupCreateChoices:async()=>choices(),reviewGroupCreate:async()=>review(),createGroup:()=>new Promise((resolve,reject)=>{finish=resolve;fail=reject;})}),s=session(client);const a=(await prepared(s))!,pending=s.perform(a);now+=60_000;if(denied)fail(refusal());else finish({thread,openContext:"late"});await pending;assert.equal(s.snapshot().receipts[0].phase,"unknown");assert.equal(await s.open(s.snapshot().receipts[0]),null);s.dispose();}}
 finally{Date.now=real;}
});

function observedCreatedChat(title="Observed original group"):ChatSummary{return {thread:{...thread},title,kind:"group",archived:false,pinned:false,muted:false,canPost:true,isForum:false,unreadCount:0,markedUnread:false,lastMessageAt:null,lastMessagePreview:null,lastMessageKind:null};}
test("ordinary Open lookup finishes before the final pure check and navigation then selects its captured row synchronously",async()=>{
 const events:string[]=[],observed=observedCreatedChat();let selected:ChatSummary|null=null,creates=0;
 const client=core({readGroupCreateChoices:async()=>choices(),reviewGroupCreate:async()=>review(),createGroup:async()=>{++creates;return {thread,openContext:"open"};},listChats:async()=>{events.push("list");return [observed];},openCreatedGroup:async()=>{events.push("pure-open");return {thread};}}),s=session(client),receipt=(await s.perform((await prepared(s))!))!;
 const result=await s.open(receipt,key=>prepareCreatedGroupNavigation(client,key,()=>true,row=>{events.push("select");selected=row;}));assert.deepEqual(result,thread);assert.deepEqual(events,["list","pure-open","select"]);assert.deepEqual(selected,observed);assert.equal(creates,1);assert.equal(receipt.phase,"acknowledged");s.dispose();
});
test("same-ID row replacement during a held ordinary lookup fails final original-row Open, retaining ACK and previous selection",async()=>{
 const original=observedCreatedChat(),replacement=observedCreatedChat("Same-ID replacement");let actual=original,selected=observedCreatedChat("Previous selected group"),creates=0,opens=0,finish!:(rows:ChatSummary[])=>void;
 const previous=selected,client=core({readGroupCreateChoices:async()=>choices(),reviewGroupCreate:async()=>review(),createGroup:async()=>{++creates;return {thread,openContext:"original-open"};},listChats:()=>new Promise(resolve=>{finish=resolve;}),openCreatedGroup:async()=>{++opens;if(actual!==original)throw {code:"not_found"};return {thread};}}),s=session(client),receipt=(await s.perform((await prepared(s))!))!;
 const pending=s.open(receipt,key=>prepareCreatedGroupNavigation(client,key,()=>true,row=>{selected=row;}));assert.equal(opens,0,"final pure check cannot precede unfinished lookup");actual=replacement;finish([replacement]);assert.equal(await pending,null);assert.equal(opens,1);assert.equal(selected,previous);assert.equal(creates,1);assert.equal(receipt.phase,"acknowledged");assert.equal(s.snapshot().receipts[0],receipt);s.dispose();
});
test("original account, lifecycle and captured methods are checked after final pure Open before synchronous navigation",async()=>{
 for(const drift of ["account","scope","lifecycle","open-method","list-method"]){
  let current={...access},accountCurrent=true,selected=0,finish!:(v:{thread:ThreadKey})=>void,started!:()=>void;const admitted=new Promise<void>(resolve=>{started=resolve;});
  const client=core({readGroupCreateChoices:async()=>choices(),reviewGroupCreate:async()=>review(),createGroup:async()=>({thread,openContext:"open"}),listChats:async()=>[observedCreatedChat()],openCreatedGroup:()=>{started();return new Promise(resolve=>{finish=resolve;});}}),s=session(client,()=>current),receipt=(await s.perform((await prepared(s))!))!;
  const pending=s.open(receipt,key=>prepareCreatedGroupNavigation(client,key,()=>accountCurrent,()=>{++selected;}));await admitted;
  if(drift==="account")accountCurrent=false;else if(drift==="scope")current={...current,scope:"replacement-run"};else if(drift==="lifecycle")s.invalidate(true);else if(drift==="open-method")client.openCreatedGroup=async()=>({thread});else client.listChats=async()=>[observedCreatedChat("Replacement")];
  finish({thread});assert.equal(await pending,null,drift);assert.equal(selected,0,drift);assert.equal(receipt.phase,"acknowledged",drift);s.dispose();
 }
});
function unicodeChoicesAtAppCap():GroupCreateChoices{
 const value:GroupCreateChoices={accountId:"account",choiceContext:"private-choice",items:Array.from({length:5},(_,index)=>({userId:String(12345+index),label:index<4?"界".repeat(8500):"界",username:null}))};
 const remaining=131072-new TextEncoder().encode(JSON.stringify(value)).length;assert.ok(remaining>0);value.items[4].label+="Ж".repeat(Math.floor(remaining/2))+(remaining%2?"x":"");return value;
}
test("complete Unicode choices result accepts exact App128KiB and rejects cap+1 directly and on both concrete transports",async()=>{
 const atCap=unicodeChoicesAtAppCap(),above=structuredClone(atCap);above.items[4].label+="x";
 assert.equal(new TextEncoder().encode(JSON.stringify(atCap)).length,131072);assert.equal(new TextEncoder().encode(JSON.stringify(above)).length,131073);assert.equal(atCap.items.length,5);assert.ok(above.items.every(row=>new TextEncoder().encode(row.label).length<=32768),"per-field bounds do not cause the cap+1 refusal");
 assert.equal(validGroupCreateChoices(atCap,"account"),true);assert.equal(validGroupCreateChoices(above,"account"),false);
 await transports({ok:true,value:atCap},async client=>assert.deepEqual(await client.readGroupCreateChoices({accountId:"account"}),atCap));
 await transports({ok:true,value:above},async client=>assert.rejects(client.readGroupCreateChoices({accountId:"account"}),{code:"unavailable",retrySafe:false}));
});
