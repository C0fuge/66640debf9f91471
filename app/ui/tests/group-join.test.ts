import assert from "node:assert/strict";
import test from "node:test";
import type { AccountSummary,ChatSummary,CoreClient,GroupJoinReview,PluginSummary,ThreadKey } from "../src/core";
import { joinLink,joinChannel,validGroupJoinParams,validGroupJoinReview,validJoinedGroup,groupJoinUnknown,decodeGroupJoinRefusal,isGroupJoinRefusal,JOIN_REFUSED } from "../src/core/groupJoin";
import { groupJoinAccess,groupJoinSession } from "../src/components/groups/groupJoin";
import { prepareCreatedGroupNavigation } from "../src/components/groups/groupCreate";
import { groupActionLedger } from "../src/components/groups/groupActionLedger";
import { chatSettingsWork } from "../src/components/chatSettingsWork";
import { createClient } from "../src/core/adapters/client";
import { createNativeClient } from "../src/core/adapters/native";
import { createBrowserClient } from "../src/core/adapters/browser";
const link="https://t.me/+Synthetic_Only-0070",accountId="account",thread:ThreadKey={accountId,chatId:"-1000000000123",topicId:null};
const review=(patch:Partial<GroupJoinReview>={}):GroupJoinReview=>({accountId,context:"review-proof",chatId:thread.chatId,title:" Literal <script> & group ",about:"Observed <b> about & text",kind:"supergroup",state:"eligible",canJoin:true,...patch});
const refused=()=>({ok:false,error:{code:"unavailable",message:JOIN_REFUSED,retrySafe:false,groupJoin:{version:1,outcome:"not_performed",basis:"telegram_rejected",retrySafe:false}}});
const access={max:false,read:true,accountLabel:"Synthetic <account>",scope:"original-run"};
const core=(v:Partial<CoreClient>)=>v as CoreClient;
function session(client:CoreClient,getAccess=()=>access){const s=groupJoinSession(client,accountId,getAccess);s.activate();return s;}
async function prepared(s:ReturnType<typeof session>){s.setLink(link);return (await s.review())!;}
const defaults=()=>core({reviewGroupJoin:async()=>review(),joinGroupByLink:async()=>({thread,openContext:"opaque-open"}),openJoinedGroup:async()=>({thread}),listChats:async()=>[]});
test("the MAX approval request is terminal without chat navigation",async()=>{
 const maxLink="https://max.ru/join/Synthetic",maxReview=review({chatId:"-42",kind:"broadcast"});
 let joins=0,opens=0;
 const s=session({...defaults(),reviewGroupJoin:async()=>maxReview,joinGroupByLink:async()=>{++joins;return {approvalRequested:true};},openJoinedGroup:async()=>{++opens;return {thread};}},()=>({...access,max:true}));
 s.setLink(link);assert.equal(s.canReview(),false);
 s.setLink(maxLink);const action=await s.review();assert.ok(action);
 const receipt=await s.perform(action);assert.ok(receipt);assert.equal(receipt.phase,"approvalRequested");assert.equal(s.snapshot().busy,false);
 assert.equal(await s.open(receipt,async()=>()=>{}),null);assert.equal(opens,0);assert.equal(joins,1);
 s.dispose();
});
const row=(title="Original row"):ChatSummary=>({thread:{...thread},title,kind:"group",archived:false,pinned:false,muted:false,canPost:true,isForum:false,unreadCount:0,markedUnread:false,lastMessageAt:null,lastMessagePreview:null,lastMessageKind:null});
class Socket {protocol="ch-core-v1";sent:Record<string,unknown>[]=[];onopen?:()=>void;onmessage?:(e:{data:string})=>void;onclose?:()=>void;send(v:string){this.sent.push(JSON.parse(v));}close(){this.onclose?.();}receive(v:unknown){this.onmessage?.({data:JSON.stringify(v)});}authenticate(){this.onopen?.();this.receive({ready:true});}}
async function transports(reply:unknown,run:(client:CoreClient)=>Promise<void>){
 let count=0;await run(createNativeClient(async()=>{++count;return reply;}));assert.equal(count,1);
 const socket=new Socket(),client=createBrowserClient("synthetic-token",()=>socket as unknown as WebSocket),sub=client.subscribe(()=>{});socket.authenticate();const stop=await sub;const pending=run(client),sent=socket.sent.at(-1)!;socket.receive({id:sent.id,reply});await pending;assert.equal(socket.sent.filter(v=>Object.hasOwn(v,"request")).length,1);stop();socket.close();
}
test("literal ASCII links preserve exact bytes and reject every alternative, including final newline",()=>{
 for(const prefix of ["https://t.me/+","https://t.me/joinchat/"]){assert.equal(joinLink(prefix+"A_-09"),true);assert.equal(joinLink(prefix+"x".repeat(2048-prefix.length)),true);assert.equal(joinLink(prefix+"x".repeat(2049-prefix.length)),false);}
 for(const bad of [" "+link,link+" ",link+"\n",link+"\r",link+"/",link+"?a=1",link+"#f",link.replace("https:","http:"),link.replace("t.me","T.me"),link.replace("t.me","t.me:443"),"https://t.me/user","tg://join?invite=Synthetic",link+"%41",link+"Ж",link+"\\x"] )assert.equal(joinLink(bad),false,bad);
 assert.equal(joinChannel("-1000000000001"),true);for(const v of ["-1000000000000","-01000000000001","-1000000000123\n","123"])assert.equal(joinChannel(v),false);
 for(const method of ["reviewGroupJoin","joinGroupByLink","openJoinedGroup"] as const){const p=method==="reviewGroupJoin"?{accountId,link}:method==="joinGroupByLink"?{accountId,context:"proof"}:{accountId,openContext:"open"};assert.equal(validGroupJoinParams(method,p),true);assert.equal(validGroupJoinParams(method,{...p,chatId:thread.chatId}),false);for(const key of Object.keys(p)){const bad={...p} as Record<string,unknown>;delete bad[key];assert.equal(validGroupJoinParams(method,bad),false);}}
});
test("required eight-field matrix and every raw-null combination on both concrete transports",async()=>{
 const allowed=[review(),review({state:"alreadyMember",canJoin:false,context:null}),...[null,""].flatMap(title=>[null,""].map(about=>review({state:"unavailable",canJoin:false,context:null,chatId:null,title,about,kind:null})))];
 for(const value of allowed){assert.equal(validGroupJoinReview(value,accountId),true);await transports({ok:true,value},async client=>assert.deepEqual(await client.reviewGroupJoin({accountId,link}),value));}
 const malformed:unknown[]=[...Object.keys(review()).map(key=>{const bad={...review()} as Record<string,unknown>;delete bad[key];return bad;}),...[{canJoin:false},{context:null},{title:" "},{title:"x\u061c"},{about:null},{about:"x\ud800"},{chatId:null},{chatId:"-123"},{kind:null},{state:"already_member"},{state:"foreign"},{extra:null},{accountId:"other"}].map(p=>({...review(),...p})),review({state:"alreadyMember",context:null,canJoin:true}),review({state:"unavailable",canJoin:false,context:null,kind:null}),review({state:"unavailable",canJoin:false,context:null,chatId:null})];
 for(const value of malformed){assert.equal(validGroupJoinReview(value,accountId),false);await transports({ok:true,value},async client=>assert.rejects(client.reviewGroupJoin({accountId,link}),{code:"unavailable",retrySafe:false}));}
});
test("128KiB is a whole result bound, per-field Unicode bytes stay complete without truncation",async()=>{
 const cap=review({title:"\\".repeat(32768),about:"\\".repeat(32768)});let over=new TextEncoder().encode(JSON.stringify(cap)).length-131072;assert.ok(over>0);cap.about=cap.about!.slice(0,-Math.ceil(over/2));let remaining=131072-new TextEncoder().encode(JSON.stringify(cap)).length;if(remaining)cap.about+="x";assert.equal(new TextEncoder().encode(JSON.stringify(cap)).length,131072);const above={...cap,about:cap.about+"x"};assert.equal(validGroupJoinReview(cap,accountId),true);assert.equal(validGroupJoinReview(above,accountId),false);
 await transports({ok:true,value:cap},async c=>assert.deepEqual(await c.reviewGroupJoin({accountId,link}),cap));await transports({ok:true,value:above},async c=>assert.rejects(c.reviewGroupJoin({accountId,link})));
 assert.equal(validGroupJoinReview(review({about:"界".repeat(10923)}),accountId),false);
});
test("final and Open decode closed threads, exact refusal only, safe unknown for every malformed/thrown error",async()=>{
 await transports({ok:true,value:{thread,openContext:"open"}},async c=>assert.deepEqual(await c.joinGroupByLink({accountId,context:"proof"}),{thread,openContext:"open"}));await transports({ok:true,value:{thread}},async c=>assert.deepEqual(await c.openJoinedGroup({accountId,openContext:"open"}),{thread}));
 for(const reply of [null,{ok:true,value:null},{ok:true,value:{thread}},{ok:true,value:{thread,openContext:"open",extra:null}},{ok:true,value:{thread:{...thread,topicId:"1"},openContext:"open"}},{ok:false,error:{...refused().error,outcomeUnknown:true}},{ok:false,error:{...refused().error,groupJoin:{...refused().error.groupJoin,retrySafe:true}}},{ok:false,error:{code:"unavailable",message:link}},{...refused(),extra:null}])await transports(reply,async c=>assert.rejects(c.joinGroupByLink({accountId,context:"proof"}),groupJoinUnknown()));
 await transports(refused(),async c=>assert.rejects(c.joinGroupByLink({accountId,context:"proof"}),e=>isGroupJoinRefusal(e)));
 const privateRefusal=decodeGroupJoinRefusal(refused())!;assert.equal(isGroupJoinRefusal(structuredClone(privateRefusal)),false);
 for(const cause of [privateRefusal,refused(),{...groupJoinUnknown(),message:link}]){let calls=0;const c=createClient(async()=>{++calls;throw cause;},async()=>()=>{});await assert.rejects(c.joinGroupByLink({accountId,context:"proof"}),groupJoinUnknown());await assert.rejects(c.reviewGroupJoin({accountId,link:link+" "}));assert.equal(calls,1);}
 assert.equal(validJoinedGroup({thread:{...thread,topicId:undefined},openContext:"open"},accountId),false);
});
test("API1.10 actual inventory, literal capabilities and method identities gate access",()=>{
 const account:AccountSummary={accountId,pluginId:"plugin",label:"Account",enabled:true,phase:"running",state:"connected",reconnecting:false},plugin:PluginSummary={pluginId:"plugin",name:"Fixture",brandColor:null,phase:"running",negotiatedApi:{major:1,minor:10},capabilities:{"chat.get":true,"group.join_by_link":true,"group.join_by_link.preview":true},authMethods:[],settingsSchema:null},client=defaults();assert.equal(groupJoinAccess(client,account,plugin).read,true);
 for(const api of [null,undefined,{major:1,minor:9},{major:2,minor:10}])assert.equal(groupJoinAccess(client,account,{...plugin,negotiatedApi:api}).read,false);
 for(const key of Object.keys(plugin.capabilities!))assert.equal(groupJoinAccess(client,account,{...plugin,capabilities:{...plugin.capabilities,[key]:"true"} as PluginSummary["capabilities"]}).read,false);
 assert.equal(groupJoinAccess(client,{...account,reconnecting:true},plugin).read,false);assert.equal(groupJoinAccess(core({}),account,plugin).read,false);
});
test("explicit immutable review only; fixed original admission clock; edits and every sibling invalidate",async()=>{
 const real=Date.now;let now=1000;Date.now=()=>now;
 try{let finish!:(v:GroupJoinReview)=>void;const client={...defaults(),reviewGroupJoin:()=>new Promise<GroupJoinReview>(resolve=>{finish=resolve;})},s=session(client);assert.equal(await s.review(),null);s.setLink(link);const pending=s.review();now=30_000;finish(review());const a=(await pending)!;assert.equal(Object.isFrozen(a),true);now=60_999;assert.equal(s.canSubmit(a),true);now=61_000;assert.equal(s.canSubmit(a),false);s.dispose();}finally{Date.now=real;}
 let current={...access};const client=defaults(),s=session(client,()=>current);
 for(const change of [()=>s.setLink(link+"X"),()=>s.invalidate(true),()=>{current={...current,scope:"new-run"};},()=>chatSettingsWork(client).run(accountId,async()=>null)]){current={...access};const a=await prepared(s);await change();assert.equal(s.canSubmit(a),false);}
 current={...access};const a=await prepared(s);client.joinGroupByLink=async()=>({thread,openContext:"replacement"});assert.equal(s.canSubmit(a),false);s.dispose();
});
test("Already and unavailable never mint a join/Open action or shared secret draft",async()=>{
 for(const value of [review({state:"alreadyMember",canJoin:false,context:null}),review({state:"unavailable",canJoin:false,context:null,chatId:null,kind:null,title:null,about:null})]){let writes=0;const client={...defaults(),reviewGroupJoin:async()=>value,joinGroupByLink:async()=>{++writes;return {thread,openContext:"open"};}},s=session(client);assert.equal(await prepared(s),null);assert.equal(s.snapshot().link,"");assert.equal(s.snapshot().view?.context,null);assert.equal(s.snapshot().receipts.length,0);assert.equal(writes,0);assert.doesNotMatch(JSON.stringify(groupActionLedger(client).history),/Synthetic|Observed|proof/);s.dispose();}
});
test("held pending blocks all account mutation across remount/A-B-A; loss and late success stay permanently unknown",async()=>{
 let finish!:(v:{thread:ThreadKey;openContext:string})=>void,writes=0;const client={...defaults(),joinGroupByLink:()=>{++writes;return new Promise<{thread:ThreadKey;openContext:string}>(resolve=>{finish=resolve;});}},s=session(client),pending=s.perform(await prepared(s));assert.equal(s.snapshot().receipts[0].phase,"pending");s.dispose();const beta=groupJoinSession(client,"beta",()=>access);beta.activate();beta.setLink(link);beta.dispose();const again=session(client);assert.equal(again.snapshot().busy,true);assert.equal(again.snapshot().link,"");assert.equal(again.snapshot().receipts[0].phase,"unknown");await assert.rejects(chatSettingsWork(client).run(accountId,async()=>null),{code:"conflict"});assert.equal(await prepared(again),null);assert.equal(writes,1);finish({thread,openContext:"late"});await pending;assert.equal(again.snapshot().receipts[0].phase,"unknown");assert.equal(again.snapshot().busy,false);assert.equal(await again.open(again.snapshot().receipts[0],async()=>()=>{}),null);again.dispose();
});
test("private refusal and unknown stay distinct; a separate action requires fresh review and acknowledgement",async()=>{
 for(const cause of [decodeGroupJoinRefusal(refused())!,structuredClone(decodeGroupJoinRefusal(refused())!)]){const client={...defaults(),joinGroupByLink:async()=>{throw cause;}},s=session(client),r=(await s.perform(await prepared(s)))!;assert.equal(r.phase,isGroupJoinRefusal(cause)?"refused":"unknown");assert.equal(s.snapshot().link,"");assert.doesNotMatch(JSON.stringify(r),/Synthetic_Only|review-proof|Observed|opaque-open|chatId|about/);const a=await prepared(s);if(r.phase==="unknown"){assert.equal(s.canSubmit(a),false);assert.equal(s.canSubmit({...a,newIntent:true}),true);}s.dispose();}
});
test("same64 ledger shares all eleven families, never evicts pending/unknown or unrelated drafts",()=>{
 const client=defaults(),ledger=groupActionLedger(client),s=session(client);ledger.creationDrafts.set(accountId,{title:"Original creation draft",userId:"123",userLabel:"Contact"});ledger.drafts.set(JSON.stringify(thread),{title:"Original title",about:"Original about"});
 const common={thread,targetLabel:"Target",phase:"unknown" as const,notice:""};
 ledger.admit({...common,field:"title",value:"safe"});ledger.admit({...common,field:"slowMode",seconds:5});ledger.admit({...common,field:"inviteLink",operation:"reuse"});ledger.admit({...common,field:"permissions",permissions:{change_info:false}});ledger.admit({...common,field:"memberInvite",operation:"addMember",accountLabel:"Account",userLabel:"Person"});ledger.admit({...common,field:"memberBan",operation:"unban",accountLabel:"Account",userLabel:"Person",permanentMeaning:true});ledger.admit({...common,field:"memberAdmin",operation:"promote",accountLabel:"Account",userLabel:"Person",before:null,after:null,beforeBaseAccess:false,afterBaseAccess:false,rank:null});ledger.admit({...common,field:"joinRequest",operation:"decline",accountLabel:"Account",userLabel:"Person",meaning:"dismissRequest"});ledger.admit({...common,field:"photo",operation:"remove",accountLabel:"Account"});ledger.admitCreation({accountId,accountLabel:"Account",targetLabel:"Created",userLabel:"Person",phase:"pending",notice:""});for(let i=10;i<64;i++)ledger.admitJoining({accountId,accountLabel:"Account",targetLabel:"Joined",phase:"unknown",notice:""});assert.equal(new Set(ledger.history.map(r=>r.field)).size,11);assert.equal(ledger.history.length,64);assert.equal(ledger.capacityBlocked(),true);assert.equal(ledger.admitJoining({accountId,accountLabel:"Account",targetLabel:"Full",phase:"pending",notice:""}),null);s.setLink(link);assert.equal(s.canReview(),false);s.invalidate(true);assert.deepEqual(ledger.creationDrafts.get(accountId),{title:"Original creation draft",userId:"123",userLabel:"Contact"});assert.deepEqual(ledger.drafts.get(JSON.stringify(thread)),{title:"Original title",about:"Original about"});ledger.receipts[0].phase="refused";assert.ok(ledger.admitJoining({accountId,accountLabel:"Account",targetLabel:"New",phase:"pending",notice:""}));assert.equal(ledger.history.length,64);s.dispose();
});
test("every initial/later Open prepares ordinary rows before pure original-row check then synchronous captured selection",async()=>{
 const events:string[]=[],observed=row();let selected:ChatSummary|null=null;const client={...defaults(),listChats:async()=>{events.push("list");return [observed];},openJoinedGroup:async()=>{events.push("pure-open");return {thread};}},s=session(client),r=(await s.perform(await prepared(s)))!;
 for(let i=0;i<2;i++)assert.deepEqual(await s.open(r,key=>prepareCreatedGroupNavigation(client,key,()=>true,value=>{events.push("select");selected=value;})),thread);assert.deepEqual(events,["list","pure-open","select","list","pure-open","select"]);assert.deepEqual(selected,observed);s.dispose();
});
test("held list same-ID replacement refuses Open and preserves original selection and acknowledged receipt",async()=>{
 const original=row(),replacement=row("Replacement"),previous=row("Previous selected");let actual=original,selected=previous,opens=0,finish!:(v:ChatSummary[])=>void;
 const client={...defaults(),listChats:()=>new Promise<ChatSummary[]>(resolve=>{finish=resolve;}),openJoinedGroup:async()=>{++opens;if(actual!==original)throw Error();return {thread};}},s=session(client),r=(await s.perform(await prepared(s)))!;
 const pending=s.open(r,key=>prepareCreatedGroupNavigation(client,key,()=>true,value=>{selected=value;}));assert.equal(opens,0);actual=replacement;finish([replacement]);assert.equal(await pending,null);assert.equal(opens,1);assert.equal(selected,previous);assert.equal(r.phase,"acknowledged");s.dispose();
});
test("account/run/lifecycle/method drift around final pure Open never selects or changes ACK",async()=>{
 for(const drift of ["account","run","lifecycle","list","open"]){let current={...access},accountCurrent=true,selected=0,finish!:(v:{thread:ThreadKey})=>void,start!:()=>void;const started=new Promise<void>(resolve=>{start=resolve;});const client={...defaults(),listChats:async()=>[row()],openJoinedGroup:()=>{start();return new Promise<{thread:ThreadKey}>(resolve=>{finish=resolve;});}},s=session(client,()=>current),r=(await s.perform(await prepared(s)))!;
 const pending=s.open(r,key=>prepareCreatedGroupNavigation(client,key,()=>accountCurrent,()=>{++selected;}));await started;if(drift==="account")accountCurrent=false;else if(drift==="run")current={...current,scope:"replacement"};else if(drift==="lifecycle")s.invalidate(true);else if(drift==="list")client.listChats=async()=>[row("Replacement")];else client.openJoinedGroup=async()=>({thread});finish({thread});assert.equal(await pending,null,drift);assert.equal(selected,0);assert.equal(r.phase,"acknowledged");s.dispose();}
});
test("sibling photo and joining invalidate both directions without sharing authority",async()=>{
 const {groupPhotoSession}=await import("../src/components/groups/groupPhoto");const photoThread={...thread,chatId:"other"},client={...defaults(),readGroupPhoto:async()=>({thread:photoThread,context:"photo-proof",title:"Photo group",kind:"supergroup" as const,state:"present" as const,canRemove:true}),removeGroupPhoto:async()=>null};const s=session(client),photo=groupPhotoSession(client,photoThread,()=>({...access,set:true}));photo.activate();await photo.read();const photoAction=photo.review()!;assert.equal(photo.canSubmit(photoAction),true);const a=await prepared(s);assert.equal(photo.canSubmit(photoAction),false);await photo.read();assert.equal(s.canSubmit(a),false);s.dispose();photo.dispose();
});
test("expired final success/refusal and connection reset cannot heal unknown or replay the consumed proof",async()=>{
 const real=Date.now;let now=1000;Date.now=()=>now;
 try{for(const deny of [false,true]){let finish!:(v:{thread:ThreadKey;openContext:string})=>void,fail!:(e:unknown)=>void;const client={...defaults(),joinGroupByLink:()=>new Promise<{thread:ThreadKey;openContext:string}>((resolve,reject)=>{finish=resolve;fail=reject;})},s=session(client),pending=s.perform(await prepared(s));now+=60_000;if(deny)fail(decodeGroupJoinRefusal(refused())!);else finish({thread,openContext:"late-open"});const r=(await pending)!;assert.equal(r.phase,"unknown");assert.equal(await s.open(r,async()=>()=>{}),null);s.dispose();}}finally{Date.now=real;}
 const sockets:Socket[]=[],client=createBrowserClient("synthetic-token",()=>{const socket=new Socket();sockets.push(socket);return socket as unknown as WebSocket;}),subscription=client.subscribe(()=>{});sockets[0].authenticate();const stop=await subscription,pending=client.joinGroupByLink({accountId,context:"consumed"});sockets[0].close();await assert.rejects(pending,groupJoinUnknown());stop();const resubscribe=client.subscribe(()=>{});sockets[1].authenticate();const stopAgain=await resubscribe;assert.equal(sockets.flatMap(socket=>socket.sent).filter(value=>Object.hasOwn(value,"request")).length,1);stopAgain();sockets[1].close();
});
test("native transport loss never replays final and exact Open closure rejects extra or missing thread members",async()=>{
 let calls=0;const native=createNativeClient(async()=>{++calls;throw Error("synthetic transport loss");});await assert.rejects(native.joinGroupByLink({accountId,context:"consumed"}),groupJoinUnknown());assert.equal(calls,1);
 for(const value of [{thread,extra:null},{thread:{...thread,extra:null}},{thread:{accountId,chatId:thread.chatId}},{thread:{...thread,chatId:"-123"}},{thread,openContext:"not-an-open-result"}])await transports({ok:true,value},async c=>assert.rejects(c.openJoinedGroup({accountId,openContext:"open"}),{code:"unavailable",retrySafe:false}));
});
