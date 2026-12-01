import assert from "node:assert/strict";
import test from "node:test";
import type { AccountSummary,ChatSummary,CoreClient,GroupMemberBanView,MemberPreview,PluginSummary,ThreadKey } from "../src/core";
import { validGroupMemberBan } from "../src/core/groupMemberBan";
import { groupMemberBanAccess,groupMemberBanSession,selectableBanMember } from "../src/components/groups/groupMemberBan";
import { groupActionLedger } from "../src/components/groups/groupActionLedger";
import { chatSettingsWork } from "../src/components/chatSettingsWork";
const thread:ThreadKey={accountId:"account",chatId:"group",topicId:null},access={read:true,set:true,accountLabel:"Original account",scope:"original-owner"};
const account:AccountSummary={accountId:"account",pluginId:"plugin",label:"Original account",enabled:true,phase:"running",state:"connected",reconnecting:false};
const plugin:PluginSummary={pluginId:"plugin",name:"Messenger",brandColor:null,phase:"running",negotiatedApi:{major:1,minor:5},authMethods:[],settingsSchema:null,capabilities:{members:true,"members.ban":true,"members.ban.preview":true}};
const row={thread,kind:"supergroup"} as ChatSummary;
const member=(patch:Partial<MemberPreview>={}):MemberPreview=>({userId:"43",role:"member",displayName:"Listed <member>",firstName:null,lastName:null,username:"member_name",isBot:false,isContact:false,rank:null,joinedAt:null,...patch});
const view=(patch:Partial<GroupMemberBanView>={}):GroupMemberBanView=>({thread,userId:"43",context:"pair-proof",title:"Fresh <group>",userLabel:"Fresh <person>",kind:"supergroup",state:"member",canSet:true,...patch});
const core=(methods:Partial<CoreClient>)=>methods as CoreClient;
function session(client:CoreClient){const state=groupMemberBanSession(client,thread,()=>access);state.activate();state.setRows([member(),member({userId:"42"})],"all");return state;}
async function checked(state:ReturnType<typeof session>){state.choose("43");await state.check();}
test("requires actual API1.5, all exact boolean capabilities and original running owner",()=>{
 const client=core({readGroupMemberBan:async()=>view(),setGroupMemberBan:async()=>null});assert.equal(groupMemberBanAccess(client,account,plugin,row).set,true);
 for(const negotiatedApi of [undefined,null,{major:1,minor:4},{major:2,minor:5},{major:1,minor:5.1}])assert.equal(groupMemberBanAccess(client,account,{...plugin,negotiatedApi},row).read,false);
 for(const cap of ["members","members.ban","members.ban.preview"])for(const value of [false,{},null])assert.equal(groupMemberBanAccess(client,account,{...plugin,capabilities:{...plugin.capabilities,[cap]:value} as PluginSummary["capabilities"]},row).read,false);
 for(const patch of [{enabled:false},{phase:"starting"},{state:"disconnected"},{reconnecting:true},{accountId:"other"},{pluginId:"other"}])assert.equal(groupMemberBanAccess(client,{...account,...patch} as AccountSummary,plugin,row).read,false);
 for(const kind of ["private","channel","self"])assert.equal(groupMemberBanAccess(client,account,plugin,{...row,kind}).read,false);
 assert.equal(groupMemberBanAccess(client,account,plugin,{...row,thread:{...thread,topicId:"topic"}}).read,false);
});
test("exact bounded DTO retains known read-only states without proof; rejects foreign/unsafe/missing-null observations",()=>{
 assert.equal(validGroupMemberBan(view(),thread,"43"),true);
 for(const state of ["member","permanently_banned","unavailable"] as const)assert.equal(validGroupMemberBan(view({state,canSet:false,context:null,title:null,userLabel:null,kind:null}),thread,"43"),true);
 for(const value of [{...view(),extra:1},{...view(),context:undefined},view({context:null}),view({canSet:false}),view({state:"unavailable"}),view({userId:"42"}),view({kind:null}),view({title:"12345"}),view({userLabel:"name\u202e"}),view({thread:{...thread,topicId:"topic"}})])assert.equal(validGroupMemberBan(value,thread,"43"),false);
});
test("safe blank read-only labels remain observations and cannot review or write, including a stale reviewed action",async()=>{
 for(const state of ["member","permanently_banned","unavailable"] as const)for(const blank of ["","   ","\u00a0\u2003"])for(const labels of [{title:blank},{userLabel:blank},{title:blank,userLabel:blank}]){
  const readOnly=view({...labels,state,canSet:false,context:null});assert.equal(validGroupMemberBan(readOnly,thread,"43"),true);
  let response=view(),writes=0;const sessionState=session(core({readGroupMemberBan:async()=>response,setGroupMemberBan:async()=>{++writes;return null;}}));
  try{await checked(sessionState);const reviewed=sessionState.review()!;assert.ok(reviewed);response=readOnly;await sessionState.check();
   assert.deepEqual(sessionState.snapshot().view,readOnly);assert.equal(sessionState.snapshot().notice,"");assert.equal(sessionState.canReview(),false);assert.equal(sessionState.review(),null);assert.equal(sessionState.canSubmit(reviewed),false);
   await sessionState.perform(reviewed);assert.equal(writes,0);assert.deepEqual(sessionState.snapshot().receipts,[]);
  }finally{sessionState.dispose();}
 }
});
test("read-only label tolerance preserves unsafe text limits and actionable label and authority requirements",()=>{
 for(const key of ["title","userLabel"])for(const label of ["name\n","name\u007f","name\u202e","name\u2066","name\ud800","name\udc00","я".repeat(16*1024+1)])assert.equal(validGroupMemberBan({...view({canSet:false,context:null}),[key]:label},thread,"43"),false);
 for(const key of ["title","userLabel"])for(const label of ["","   ","\u00a0\u2003","12345","local:43","https://t.me/person"])assert.equal(validGroupMemberBan({...view(),[key]:label},thread,"43"),false);
 for(const patch of [{canSet:true,context:null},{canSet:false,context:"pair-proof"},{canSet:"false",context:null},{canSet:0,context:null},{canSet:undefined,context:null},{canSet:false,context:undefined},{canSet:false,context:null,title:undefined},{canSet:false,context:null,userLabel:undefined}])assert.equal(validGroupMemberBan({...view(),...patch},thread,"43"),false);
});
test("only named ordinary All or Banned rows select; no opening, hover or arbitrary ID authority; exact immutable reviewed operation",async()=>{
 for(const role of ["admin","owner","restricted","left"] as const)assert.equal(selectableBanMember(member({role}),"all"),false);
 for(const patch of [{displayName:null},{isBot:null},{isBot:true},{userId:"opaque"},{rank:"rank"}])assert.equal(selectableBanMember(member(patch),"all"),false);
 const reads:unknown[]=[],writes:unknown[]=[],client=core({readGroupMemberBan:async input=>{reads.push(input);return view();},setGroupMemberBan:async input=>{writes.push(input);return null;}}),state=session(client);
 assert.equal(state.snapshot().selected,null);await state.check();state.choose("99");await state.check();assert.equal(reads.length,0);await checked(state);const action=state.review()!;assert.equal(writes.length,0);assert.ok(Object.isFrozen(action)&&Object.isFrozen(action.thread));
 for(const patch of [{userId:"42"},{context:"other"},{banned:false},{userLabel:"Cached"},{targetTitle:"Cached"},{accountLabel:"Other"},{scope:"other"},{thread:{...thread,chatId:"other"}}])await state.perform({...action,...patch});assert.equal(writes.length,0);
 await state.perform(action);await state.perform(action);assert.deepEqual(reads,[{thread,userId:"43"}]);assert.deepEqual(writes,[{thread,userId:"43",context:"pair-proof",banned:true}]);const receipt=state.snapshot().receipts[0];assert.equal(receipt.phase,"acknowledged");assert.equal(receipt.userLabel,"Fresh <person>");assert.equal(receipt.accountLabel,"Original account");assert.equal(receipt.permanentMeaning,true);assert.ok(!JSON.stringify(receipt).includes("pair-proof"));assert.equal(Object.hasOwn(receipt,"userId"),false);state.dispose();
});
test("fresh native pair state chooses unban regardless of list role, with no reinvite/list refresh",async()=>{
 const writes:unknown[]=[],state=session(core({readGroupMemberBan:async()=>view({state:"permanently_banned"}),setGroupMemberBan:async input=>{writes.push(input);return null;}}));await checked(state);assert.equal(state.review()?.banned,false);await state.perform(state.review()!);assert.deepEqual(writes,[{thread,context:"pair-proof",userId:"43",banned:false}]);assert.match(state.snapshot().receipts[0].notice,/not added back/);state.dispose();
});
test("selection, refresh/filter, expiry and sibling admissions revoke authority while retaining only selection drafts",async()=>{
 const client=core({readGroupMemberBan:async()=>view(),setGroupMemberBan:async()=>null}),state=session(client);await checked(state);let action=state.review()!;state.choose("42");assert.equal(state.canSubmit(action),false);await checked(state);action=state.review()!;state.setRows([member({role:"banned"})],"banned");assert.equal(state.canSubmit(action),false);assert.equal(state.snapshot().draft?.label,"Listed <member>");await checked(state);await chatSettingsWork(client).run(thread.accountId,async()=>null);assert.equal(state.review(),null);state.dispose();const remount=session(client);assert.equal(remount.snapshot().selected,null);assert.equal(remount.snapshot().draft?.userId,"43");assert.equal(remount.review(),null);remount.dispose();
});
test("null alone acknowledges; every malformed possible-dispatch result stays permanently unknown and needs fresh explicit new action",async()=>{
 for(const result of [undefined,{},false,true,{added:true},{link:"https://t.me/+fixture"},null]){let writes=0;const state=session(core({readGroupMemberBan:async()=>view(),setGroupMemberBan:async()=>{++writes;return result as null;}}));await checked(state);const action=state.review()!;await state.perform(action);assert.equal(state.snapshot().receipts[0].phase,result===null?"acknowledged":"unknown");await state.perform(action);assert.equal(writes,1);if(result!==null){await checked(state);const fresh=state.review()!;assert.equal(state.canSubmit(fresh),false);assert.equal(state.canSubmit({...fresh,newIntent:true}),true);}state.dispose();}
});
test("pending retains shared work through remount and late settlement; caller loss remains unknown",async()=>{
 let finish!:(value:null)=>void;const client=core({readGroupMemberBan:async()=>view(),setGroupMemberBan:()=>new Promise(resolve=>{finish=resolve;})}),state=session(client);await checked(state);const pending=state.perform(state.review()!);state.dispose();const returned=session(client);assert.equal(returned.snapshot().busy,true);assert.equal(returned.snapshot().receipts[0].phase,"pending");finish(null);await pending;assert.equal(returned.snapshot().receipts[0].phase,"unknown");assert.equal(returned.snapshot().draft?.userId,"43");returned.dispose();
});
test("same six-family combined64 ledger never evicts unknown or pending; only settled receipts free space",async()=>{
 const client=core({readGroupMemberBan:async()=>view(),setGroupMemberBan:async()=>null}),ledger=groupActionLedger(client);
 for(let index=0;index<64;++index){const common={thread:{...thread,accountId:"other"},targetLabel:"Other group",phase:"unknown" as const,notice:""};switch(index%6){case 0:ledger.admit({...common,field:"title",value:"Title"});break;case 1:ledger.admit({...common,field:"slowMode",seconds:5});break;case 2:ledger.admit({...common,field:"inviteLink",operation:"reuse"});break;case 3:ledger.admit({...common,field:"permissions",permissions:{change_info:false}});break;case 4:ledger.admit({...common,field:"memberInvite",operation:"addMember",accountLabel:"Account",userLabel:"Person"});break;default:ledger.admit({...common,field:"memberBan",operation:"unban",accountLabel:"Account",userLabel:"Person",permanentMeaning:true});}}
 const state=session(client);await checked(state);assert.equal(state.review(),null);ledger.receipts[63].phase="refused";await state.perform(state.review()!);assert.equal(ledger.receipts.length,64);assert.equal(ledger.receipts[0].id,1);assert.equal(ledger.receipts[63].field,"memberBan");state.dispose();
});
test("original preview admission starts sixty seconds, including a held read, and cannot be renewed by response arrival",async()=>{
 const clock=Date.now;let now=1000,finish!:(value:GroupMemberBanView)=>void;Date.now=()=>now;
 const state=session(core({readGroupMemberBan:()=>new Promise(resolve=>{finish=resolve;}),setGroupMemberBan:async()=>null}));
 try{state.choose("43");const late=state.check();now+=60_000;finish(view());await late;assert.equal(state.review(),null);assert.equal(state.snapshot().view,null);
  const timely=state.check();now+=59_000;finish(view());await timely;assert.ok(state.review());now+=1000;assert.equal(state.review(),null);assert.equal(state.snapshot().draft?.userId,"43");
 }finally{state.dispose();Date.now=clock;}
});
test("owner scope changes revoke checks and reviewed labels rather than adopting new identity",async()=>{
 let scope="original",finish!:(value:GroupMemberBanView)=>void;const client=core({readGroupMemberBan:()=>new Promise(resolve=>{finish=resolve;}),setGroupMemberBan:async()=>null}),state=groupMemberBanSession(client,thread,()=>({...access,scope}));state.activate();state.setRows([member()],"all");state.choose("43");const pending=state.check();scope="replacement";finish(view());await pending;assert.equal(state.snapshot().view,null);state.dispose();
});
