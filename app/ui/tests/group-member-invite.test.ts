import assert from "node:assert/strict";
import test from "node:test";
import type { AccountSummary,ChatSummary,CoreClient,GroupInviteChoices,GroupMemberInviteView,PluginSummary,ThreadKey } from "../src/core";
import { groupMemberInviteAccess,groupMemberInviteSession,inviteHumanLabel,inviteUserId,validGroupInviteChoices,validGroupMemberInvite } from "../src/components/groups/groupMemberInvite";
import { groupActionLedger } from "../src/components/groups/groupActionLedger";
import { groupInviteLinkSession } from "../src/components/groups/groupInviteLink";
import { groupPermissionsSession } from "../src/components/groups/groupPermissions";
import { groupMetadataSession } from "../src/components/groups/groupMetadata";
import { groupSlowModeSession } from "../src/components/groups/groupSlowMode";
import { validMemberInviteResult } from "../src/core/adapters/client";
import { chatSettingsWork } from "../src/components/chatSettingsWork";

const thread:ThreadKey={accountId:"account",chatId:"group",topicId:null};
const account:AccountSummary={accountId:"account",pluginId:"plugin",label:"Original account",enabled:true,phase:"running",state:"connected",reconnecting:false};
const plugin:PluginSummary={pluginId:"plugin",name:"Messenger",brandColor:null,phase:"running",negotiatedApi:{major:1,minor:4},authMethods:[],settingsSchema:null,capabilities:{"contacts.list":true,members:true,"members.invite":true,"members.invite.preview":true}};
const row={thread,kind:"group"} as ChatSummary;
const access={read:true,invite:true,accountLabel:"Original account",scope:"original-owner"};
const choices=(patch:Partial<GroupInviteChoices>={}):GroupInviteChoices=>({thread,choiceContext:"choice-proof",items:[{userId:"42",label:"Same <name>",username:"first_name"},{userId:"43",label:"Same <name>",username:"second_name"}],...patch});
const view=(patch:Partial<GroupMemberInviteView>={}):GroupMemberInviteView=>({thread,userId:"43",context:"pair-proof",title:"Fresh <group> & title",userLabel:"Fresh <person> & name",kind:"basicGroup",eligibility:"eligible",canInvite:true,...patch});
const core=(methods:Partial<CoreClient>)=>methods as CoreClient;
function session(client:CoreClient,target=thread,allowed=()=>access){const state=groupMemberInviteSession(client,target,allowed);state.activate();return state;}
async function checked(state:ReturnType<typeof session>,userId="43"){await state.read();assert.equal(state.snapshot().selected,null);state.choose(userId);await state.check();}

test("actual API1.4 and all four exact boolean capabilities, all real methods and original live account are required",()=>{
  const client=core({readGroupInviteChoices:async()=>choices(),readGroupMemberInvite:async()=>view(),inviteGroupMember:async()=>({added:true})});
  assert.equal(groupMemberInviteAccess(client,account,plugin,row).invite,true);
  for(const negotiatedApi of [undefined,null,{major:1,minor:3},{major:2,minor:4},{major:1,minor:4.5}])assert.equal(groupMemberInviteAccess(client,account,{...plugin,negotiatedApi},row).read,false);
  for(const cap of ["contacts.list","members","members.invite","members.invite.preview"])for(const value of [false,{},null])assert.equal(groupMemberInviteAccess(client,account,{...plugin,capabilities:{...plugin.capabilities,[cap]:value} as PluginSummary["capabilities"]},row).read,false);
  for(const patch of [{enabled:false},{phase:"starting"},{state:"disconnected"},{reconnecting:true},{accountId:"other"},{pluginId:"other"}])assert.equal(groupMemberInviteAccess(client,{...account,...patch} as AccountSummary,plugin,row).read,false);
  for(const patch of [{phase:"stopped"},{pluginId:"other"}])assert.equal(groupMemberInviteAccess(client,account,{...plugin,...patch} as PluginSummary,row).read,false);
  for(const kind of ["private","channel","self"])assert.equal(groupMemberInviteAccess(client,account,plugin,{...row,kind}).read,false);
  assert.equal(groupMemberInviteAccess(client,account,plugin,{...row,thread:{...thread,topicId:"topic"}}).read,false);
  for(const method of ["readGroupInviteChoices","readGroupMemberInvite","inviteGroupMember"] as const)assert.equal(groupMemberInviteAccess({...client,[method]:undefined} as unknown as CoreClient,account,plugin,row).invite,false);
});
test("strict bounded pair/choice DTOs require explicit nullable fields, canonical positive user IDs and only safe human labels",()=>{
  assert.equal(validGroupInviteChoices(choices(),thread),true);assert.equal(validGroupMemberInvite(view(),thread,"43"),true);
  for(const id of ["0","-1","01","+1","local:1","9223372036854775808",42,null])assert.equal(inviteUserId(id),false);
  for(const label of ["","   ","+123456789", "https://t.me/+private", "local:42", "name\0private", "x\u202ename"])assert.equal(inviteHumanLabel(label),false);
  for(const candidate of [undefined,{...choices(),extra:1},{...choices(),choiceContext:undefined},choices({items:[...choices().items,...choices().items]}),choices({items:Array.from({length:257},(_,index)=>({userId:String(index+1),label:"Person",username:null}))}),choices({items:[{userId:"42",label:"1234",username:null}]}),choices({items:[{...choices().items[0],phone:"private"} as never]}),choices({thread:{...thread,accountId:"other"}})])assert.equal(validGroupInviteChoices(candidate,thread),false);
  for(const candidate of [undefined,{...view(),extra:1},{...view(),title:undefined},view({context:null}),view({title:""}),view({userId:"42"}),view({eligibility:"already_member"}),view({canInvite:false}),view({kind:null}),view({thread:{...thread,topicId:"topic"}})])assert.equal(validGroupMemberInvite(candidate,thread,"43"),false);
  for(const eligibility of ["already_member","unavailable"] as const)assert.equal(validGroupMemberInvite(view({eligibility,context:null,canInvite:false}),thread,"43"),true);
  assert.equal(validGroupMemberInvite(view({eligibility:"unavailable",context:null,canInvite:false,title:null,userLabel:null,kind:null}),thread,"43"),true);
  assert.equal(validGroupInviteChoices(choices({items:Array.from({length:5},(_,index)=>({userId:String(index+1),label:"x".repeat(32*1024),username:null}))}),thread),false,"combined result has its own 128KiB bound");
});
test("opening is pure; explicit exact listed selection precedes check; immutable fresh review alone sends the exact one-person action",async()=>{
  const reads:unknown[]=[],previews:unknown[]=[],writes:unknown[]=[],client=core({readGroupInviteChoices:async input=>{reads.push(input);return choices();},readGroupMemberInvite:async input=>{previews.push(input);return view();},inviteGroupMember:async input=>{writes.push(input);return {added:true};}}),state=session(client);
  assert.equal(reads.length,0);assert.equal(state.review(),null);await state.check();assert.equal(previews.length,0);await state.read();assert.equal(state.snapshot().selected,null);state.choose("99");await state.check();assert.equal(previews.length,0);
  state.choose("42");state.choose("43");await state.check();assert.deepEqual(previews,[{thread,choiceContext:"choice-proof",userId:"43"}]);assert.equal(writes.length,0);
  const action=state.review()!;assert.equal(Object.isFrozen(action),true);assert.equal(Object.isFrozen(action.thread),true);assert.equal(action.userLabel,"Fresh <person> & name");assert.equal(action.accountLabel,"Original account");
  for(const patch of [{userId:"42"},{context:"other"},{targetTitle:"Cached group"},{userLabel:"Cached name"},{accountLabel:"Other account"},{scope:"other"},{thread:{...thread,chatId:"other"}}])await state.perform({...action,...patch});assert.equal(writes.length,0);
  await state.perform(action);assert.deepEqual(writes,[{thread,context:"pair-proof",userId:"43"}]);await state.perform(action);assert.equal(writes.length,1);assert.equal(reads.length,1);assert.equal(previews.length,1);
  const receipt=state.snapshot().receipts[0];assert.equal(receipt.phase,"acknowledged");assert.equal(receipt.userLabel,action.userLabel);assert.equal(receipt.targetLabel,action.targetTitle);assert.equal(receipt.accountLabel,action.accountLabel);assert.equal(receipt.operation,"addMember");
  assert.equal(Object.hasOwn(receipt,"userId"),false);assert.equal(Object.hasOwn(receipt,"context"),false);assert.equal(JSON.stringify(receipt).includes("pair-proof"),false);assert.throws(()=>{receipt.userLabel="renamed";});state.dispose();
});
test("readonly already-member/unavailable observations never synthesize success or mutation",async()=>{
  for(const eligibility of ["already_member","unavailable"] as const){let writes=0;const state=session(core({readGroupInviteChoices:async()=>choices(),readGroupMemberInvite:async()=>view({eligibility,canInvite:false,context:null}),inviteGroupMember:async()=>{++writes;return {added:true};}}));await checked(state);assert.equal(state.snapshot().view?.eligibility,eligibility);assert.equal(state.review(),null);assert.equal(writes,0);assert.equal(state.snapshot().receipts.length,0);state.dispose();}
});
test("eligible read-only pair observations retain fresh labels without App-issued addition authority",async()=>{
  const readOnly=view({canInvite:false,context:null});
  assert.equal(validGroupMemberInvite(readOnly,thread,"43"),true);
  for(const candidate of [view({canInvite:true,context:null}),view({canInvite:false}),{...readOnly,title:null},{...readOnly,userLabel:null},{...readOnly,kind:null},view({eligibility:"already_member"}),view({eligibility:"unavailable"})])assert.equal(validGroupMemberInvite(candidate,thread,"43"),false);
  let response=view(),writes=0;const state=session(core({readGroupInviteChoices:async()=>choices(),readGroupMemberInvite:async()=>response,inviteGroupMember:async()=>{++writes;return {added:true};}}));
  await checked(state);const oldReview=state.review()!;assert.ok(oldReview);response=readOnly;await checked(state);
  assert.deepEqual(state.snapshot().view,readOnly);assert.equal(state.snapshot().view?.title,"Fresh <group> & title");assert.equal(state.snapshot().view?.userLabel,"Fresh <person> & name");assert.equal(state.snapshot().notice,"");
  assert.equal(state.canReview(),false);assert.equal(state.review(),null);assert.equal(state.canSubmit(oldReview),false);await state.perform(oldReview);assert.equal(writes,0);assert.equal(state.snapshot().receipts.length,0);state.dispose();
});
test("selected draft survives remount/filter/A-B-A but no retained or unlisted draft grants selection, check or old review",async()=>{
  let response=choices();const client=core({readGroupInviteChoices:async input=>({...response,thread:input.thread}),readGroupMemberInvite:async input=>view({thread:input.thread})}),original=session(client);await checked(original);const review=original.review()!,draft=original.snapshot().draft;original.dispose();
  const beta=session(client,{...thread,accountId:"beta"});assert.equal(beta.snapshot().draft,null);beta.dispose();const returned=session(client);assert.deepEqual(returned.snapshot().draft,draft);assert.equal(returned.canCheck(),false);await returned.read();assert.equal(returned.snapshot().selected,null);assert.equal(returned.canCheck(),false);assert.equal(returned.canSubmit(review),false);
  response=choices({items:[choices().items[0]]});await returned.read();returned.choose("43");assert.equal(returned.canCheck(),false);assert.deepEqual(returned.snapshot().draft,draft);returned.dispose();
});
test("each actual read has an independent admission-start 60s bound; expired original choices, late results and owner drift grant no proof",async()=>{
  const originalNow=Date.now;let now=originalNow(),finish!:(value:GroupInviteChoices)=>void;Date.now=()=>now;
  const client=core({readGroupInviteChoices:()=>new Promise(resolve=>{finish=resolve;}),readGroupMemberInvite:async()=>view()}),state=session(client);
  try{const late=state.read();now+=60_001;finish(choices());await late;assert.equal(state.snapshot().choices,null);
    const first=state.read();finish(choices());await first;state.choose("43");now+=60_000;await state.check();assert.equal(state.snapshot().view,null);
    const second=state.read();finish(choices());await second;now+=59_000;state.choose("43");await state.check();now+=59_000;assert.ok(state.review(),"pair preview starts its independent original proof life");now+=1000;assert.equal(state.review(),null);
  }finally{state.dispose();Date.now=originalNow;}
  let allowed={...access},resolve!:(value:GroupMemberInviteView)=>void;const drifting=session(core({readGroupInviteChoices:async()=>choices(),readGroupMemberInvite:()=>new Promise(done=>{resolve=done;})}),thread,()=>allowed);await drifting.read();drifting.choose("43");const read=drifting.check();allowed={...allowed,scope:"new-run"};drifting.invalidate(true);resolve(view());await read;assert.equal(drifting.review(),null);drifting.dispose();
});
test("pending stays account-wide after remount; caller loss settles unknown and fresh reads never resolve it; separate new intent is mandatory",async()=>{
  let finish!:(value:{added:boolean})=>void,writes=0,reads=0;const client=core({readGroupInviteChoices:async()=>{++reads;return choices();},readGroupMemberInvite:async()=>view(),inviteGroupMember:()=>{++writes;return new Promise(resolve=>{finish=resolve;});}}),original=session(client);
  await checked(original);const pending=original.perform(original.review()!);original.dispose();const returned=session(client);assert.equal(returned.snapshot().busy,true);assert.equal(returned.snapshot().receipts[0].phase,"pending");await returned.read();assert.equal(reads,1);
  const sibling=session(client,{...thread,chatId:"other"});assert.equal(sibling.snapshot().busy,true);finish({added:true});await pending;assert.equal(returned.snapshot().receipts[0].phase,"unknown");assert.equal(returned.snapshot().busy,false);
  await checked(returned);const next=returned.review()!;assert.equal(returned.canSubmit(next),false);await returned.perform(next);assert.equal(writes,1);const deliberate=returned.perform(Object.freeze({...next,newIntent:true}));finish({added:false});await deliberate;
  assert.deepEqual(returned.snapshot().receipts.map(receipt=>receipt.phase),["unknown","refused"]);assert.equal(returned.snapshot().receipts[1].notice,"Telegram could not add this person.");sibling.dispose();returned.dispose();
});
test("combined five-family 64 receipts retain every pending/unknown; definite settlement alone frees capacity",async()=>{
  const client=core({readGroupInviteChoices:async()=>choices(),readGroupMemberInvite:async()=>view(),inviteGroupMember:async()=>({added:true})}),ledger=groupActionLedger(client);
  for(let index=0;index<64;++index){const common={thread:{...thread,accountId:"other",chatId:String(index)},targetLabel:"Other group",phase:"unknown" as const,notice:""};switch(index%5){case 0:ledger.admit({...common,field:"title",value:"Title"});break;case 1:ledger.admit({...common,field:"slowMode",seconds:5});break;case 2:ledger.admit({...common,field:"inviteLink",operation:"reuse"});break;case 3:ledger.admit({...common,field:"permissions",permissions:{change_info:false}});break;default:ledger.admit({...common,field:"memberInvite",operation:"addMember",accountLabel:"Other account",userLabel:"Other person"});}}
  ledger.receipts[0].phase="pending";const state=session(client);await checked(state);assert.equal(state.review(),null);assert.equal(state.snapshot().capacityBlocked,true);const retained=ledger.receipts.slice(0,63).map(receipt=>receipt.id);ledger.receipts[63].phase="refused";await state.perform(state.review()!);assert.equal(ledger.receipts.length,64);assert.deepEqual(ledger.receipts.slice(0,63).map(receipt=>receipt.id),retained);state.dispose();
});
test("candidate and preview admissions invalidate all sibling group authority and clear link displays while preserving drafts",async()=>{
  const link="https://t.me/+NONFUNCTIONAL_TEST_FIXTURE_ONLY_abc",client=core({readGroupInviteChoices:async()=>choices(),readGroupMemberInvite:async()=>view(),
    readGroupMetadata:async()=>({thread,context:"metadata",title:"Fresh group",about:"About",kind:"basicGroup",canEditTitle:true,canEditAbout:true}),
    readGroupSlowMode:async()=>({thread,context:"slow",title:"Fresh group",seconds:0,choices:[0,5,10,30,60,300,900,3600],canSet:true}),
    readGroupPermissions:async()=>({thread,context:"rights",title:"Fresh group",kind:"basicGroup",permissions:{invite_users:true,pin_messages:true,change_info:true},keys:["invite_users","pin_messages","change_info"],writableKeys:["invite_users","pin_messages","change_info"],canSet:true}),
    readGroupInviteLink:async()=>({thread,context:"link",title:"Fresh group",kind:"basicGroup",link,canReuse:true,canRotate:true}),useGroupInviteLink:async()=>({link})});
  const invite=session(client),metadata=groupMetadataSession(client,thread,"Cached",()=>({read:true,title:true,about:true})),slow=groupSlowModeSession(client,thread,()=>({read:true,set:true,choices:[0,5,10,30,60,300,900,3600]})),permissions=groupPermissionsSession(client,thread,()=>({read:true,set:true,keys:["invite_users","pin_messages","change_info"]})),links=groupInviteLinkSession(client,thread,()=>({read:true,use:true}));
  for(const other of [metadata,slow,permissions,links])other.activate();await metadata.read();metadata.edit("about","Saved about");await permissions.read();permissions.edit("pin_messages",false);await links.read();await links.perform({revoke:false,targetTitle:"Fresh group",revision:links.snapshot().revision,newIntent:false});assert.equal(links.snapshot().result,link);
  await invite.read();assert.equal(links.snapshot().result,null);assert.equal(metadata.snapshot().draft.about,"Saved about");assert.deepEqual(permissions.snapshot().draft,{pin_messages:false});invite.choose("43");await invite.check();assert.ok(invite.review());await chatSettingsWork(client).run(thread.accountId,async()=>null);assert.equal(invite.review(),null);assert.equal(invite.snapshot().draft?.userId,"43");
  for(const other of [invite,metadata,slow,permissions,links])other.dispose();
});
test("malformed possible-dispatch results are unknown, false is refused, true is acknowledged, with exactly one attempt and no cache mutation",async()=>{
  for(const result of [undefined,null,{},true,{added:1},{added:true,extra:1},{added:false},{added:true}]){let writes=0;const state=session(core({readGroupInviteChoices:async()=>choices(),readGroupMemberInvite:async()=>view(),inviteGroupMember:async()=>{++writes;return result as {added:boolean};}}));await checked(state);const action=state.review()!;await state.perform(action);assert.equal(writes,1);assert.equal(state.snapshot().receipts[0].phase,validMemberInviteResult(result)?result.added?"acknowledged":"refused":"unknown");assert.equal(state.review(),null);await state.perform(action);assert.equal(writes,1);state.dispose();}
});
