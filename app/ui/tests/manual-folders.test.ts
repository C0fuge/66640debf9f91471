import assert from "node:assert/strict";
import test from "node:test";
import type { AccountSummary,CoreClient,FolderManagementView,PluginSummary } from "../src/core";
import { folderSession,invalidateNativeFolderView } from "../src/components/folders/folderReads";
import { folderMutationLedger,manualFolderAccess,manualFolderSession,manualFolderTitle,permittedFolderAction,validFolderManagement } from "../src/components/folders/manualFolders";
const account:AccountSummary={accountId:"owner",pluginId:"plugin",label:null,enabled:true,phase:"running",state:"connected",reconnecting:false};
const plugin:PluginSummary={pluginId:"plugin",name:"Fixture",brandColor:null,phase:"running",capabilities:{folders:true,"folders.matching":{},"folders.manage":true,"folders.edit":{}},negotiatedApi:{major:1,minor:3},authMethods:[],settingsSchema:null};
const enabled={read:true,create:true,rename:true,delete:true,delta:true};
const core=(client:Partial<CoreClient>)=>client as CoreClient;
const view=(context="proof",query=""):FolderManagementView=>({accountId:"owner",query,context,canCreate:true,manualFolders:[{folderId:"2",title:"Original",canRename:true,canDelete:true,canSetChats:true,members:[
  {memberId:context+"-pin",title:"Pinned",pinned:true,excluded:false},{memberId:context+"-missing",title:null,pinned:false,excluded:false},{memberId:context+"-excluded",title:"Excluded",pinned:false,excluded:true}]}],choices:[{choiceId:context+"-choice",title:"New choice",kind:"group"}],choicesTruncated:false});
function session(client:CoreClient){const value=manualFolderSession(client,"owner",()=>enabled);value.activate();return value;}

test("manual management uses actual negotiated 1.3, genuine capabilities, live original account and available methods",()=>{
  const client=core({readFolderManagement:async()=>view(),createChatFolder:async()=>null,renameChatFolder:async()=>null,deleteChatFolder:async()=>null,setChatFolderChats:async()=>null});
  assert.deepEqual(manualFolderAccess(client,account,plugin),enabled);
  assert.deepEqual(manualFolderAccess(client,account,{...plugin,pluginId:"other-plugin"}),{read:false,create:false,rename:false,delete:false,delta:false});
  for(const negotiatedApi of [undefined,null,{major:1,minor:2},{major:2,minor:3},{major:1,minor:NaN}])assert.equal(manualFolderAccess(client,account,{...plugin,negotiatedApi}).read,false);
  for(const bad of [false,null,[],"true"]){assert.equal(manualFolderAccess(client,account,{...plugin,capabilities:{...plugin.capabilities,folders:bad} as PluginSummary["capabilities"]}).read,false);}
  for(const change of [{enabled:false},{phase:"stopped" as const},{state:"disconnected"},{reconnecting:true}])assert.equal(manualFolderAccess(client,{...account,...change},plugin).read,false);
  assert.equal(manualFolderAccess(client,account,{...plugin,capabilities:{folders:true,"folders.matching":true,"folders.manage":false,"folders.edit":true}}).delta,true);
  assert.equal(manualFolderAccess(client,account,{...plugin,capabilities:{folders:true,"folders.matching":true,"folders.manage":false,"folders.edit":true}}).create,false);
  assert.equal(manualFolderAccess(core({}),account,plugin).read,false);
});

test("MAX rule changes use only a current explicit folder review and preserve unknown attempts",async()=>{
  const maxAccount={...account,pluginId:"max"},maxPlugin={...plugin,pluginId:"max",capabilities:{...plugin.capabilities,"folders.rules":true}};
  const original={includeKinds:["groups" as const],excludeMuted:false,excludeRead:false};
  const rules={includeKinds:["groups" as const,"channels" as const],excludeMuted:true,excludeRead:false};
  let context="review-one",writes=0;
  const folderId="00000000-0000-4000-8000-000000000001";
  const definition=()=>({...view(context),maxRuleFolders:[{folderId,title:"MAX filters",rules:original}]});
  const client=core({readFolderManagement:async()=>definition(),setMaxChatFolderRules:async params=>{
    ++writes;
    assert.deepEqual(params,{accountId:"owner",folderId,context:"review-one",rules});
    throw {code:"unavailable",outcomeUnknown:true,retrySafe:false};
  }});
  assert.equal(manualFolderAccess(client,account,plugin).rules,undefined);
  const access=manualFolderAccess(client,maxAccount,maxPlugin);assert.equal(access.rules,true);
  const editing=manualFolderSession(client,"owner",()=>access);editing.activate();
  const change={kind:"rules" as const,folderId,rules};
  assert.equal(editing.eligible(change),false);
  await editing.read("");
  assert.equal(editing.eligible({...change,rules:original}),false);
  assert.equal(editing.eligible({...change,folderId:"foreign"}),false);
  assert.equal(editing.eligible(change),true);
  assert.equal(validFolderManagement({...definition(),maxRuleFolders:[{...definition().maxRuleFolders[0],proof:"internal"}]},"owner",""),false);
  assert.equal(writes,0);
  await editing.perform(change);
  assert.equal(editing.snapshot().receipts[0].phase,"unknown");
  context="review-two";
  await editing.read("");
  assert.equal(editing.eligible(change),false);
  await editing.perform(change);assert.equal(writes,1);
  editing.dispose();
});
test("complete issued roster preserves unavailable/pinned/excluded rows and rejects malformed/oversized views",()=>{
  assert.equal(validFolderManagement(view(),"owner",""),true);assert.equal(validFolderManagement({...view(),context:null,canCreate:false},"owner",""),true);
  const original=view();for(const invalid of [{...view(),accountId:"other"},{...view(),query:"other"},{...view(),canCreate:undefined},{...view(),debug:"private"},
    {...view(),manualFolders:[{...view().manualFolders[0],folderId:"1"}]},
    {...view(),manualFolders:[{...view().manualFolders[0],members:[original.manualFolders[0].members[0],original.manualFolders[0].members[0]]}]},
    {...view(),manualFolders:[{...view().manualFolders[0],members:[{memberId:"ambiguous",title:null,pinned:true,excluded:true}]}]},
    {...view(),choices:[...view().choices,...view().choices]},
    {...view(),choices:[{...view().choices[0],title:"x".repeat(256*1024)}]},
    {...view(),manualFolders:[{...view().manualFolders[0],members:Array.from({length:4097},(_,i)=>({memberId:String(i),title:null,pinned:false,excluded:false}))}]}])assert.equal(validFolderManagement(invalid,"owner",""),false);
});
test("titles count UTF-16 units and reject whitespace/malformed Unicode",()=>{
  assert.equal(manualFolderTitle("😀".repeat(6)),true);for(const title of ["😀".repeat(7),"x".repeat(13)," \n",String.fromCharCode(0xd800)])assert.equal(manualFolderTitle(title),false);
});
test("membership changes use explicit current deltas, never a choice prefix replacement or excluded removal",()=>{
  const current=view(),delta={kind:"delta" as const,folderId:"2",addChoiceIds:["proof-choice"],removeMemberIds:["proof-missing"]};
  assert.equal(permittedFolderAction(current,delta,enabled),true);
  for(const change of [{removeMemberIds:["proof-excluded"]},{removeMemberIds:["proof-missing","proof-missing"]},{addChoiceIds:["raw-chat-id"]},{addChoiceIds:["proof-choice","proof-choice"]},{folderId:"0"}])assert.equal(permittedFolderAction(current,{...delta,...change},enabled),false);
  assert.equal(permittedFolderAction(current,{...delta,addChoiceIds:[],removeMemberIds:["proof-pin","proof-missing"]},enabled),false,"last explicit member requires deletion");
  assert.equal(permittedFolderAction(view("fresh"),delta,enabled),false,"reissued member/choice IDs require explicit reselection");
  assert.equal(permittedFolderAction(current,{kind:"create",title:"New",chatChoiceIds:[]},enabled),false);
});
test("management never reads on mount or writes optimistically; native reads revoke siblings before dispatch",async()=>{
  let reads=0,writes=0,cacheReads=0;const client=core({readFolderManagement:async()=>{++reads;return view();},renameChatFolder:async()=>{++writes;return null;},listChatFolders:async()=>{++cacheReads;throw Error();}});
  const first=session(client),other=session(client);assert.equal(reads,0);await first.read("");assert.equal(first.snapshot().stale,false);
  await other.read("");assert.equal(first.snapshot().stale,true);await first.read("");
  await first.perform({kind:"rename",folderId:"2",title:"New"});assert.equal(writes,1);assert.equal(reads,3);assert.equal(cacheReads,0);
  assert.equal(first.snapshot().view?.manualFolders[0].title,"Original");assert.equal(first.snapshot().stale,true);
  assert.equal(first.snapshot().receipts[0].phase,"acknowledged");first.dispose();other.dispose();
});
test("ordinary guarded refresh invalidates management before native read, cached reads do not",async()=>{
  let observed=false;const client=core({readFolderManagement:async()=>view(),listChatFolders:async()=>({accountId:"owner",context:"cached-only",status:"cached",items:[]}),refreshChatFolders:async()=>{observed=management.snapshot().stale;return {accountId:"owner",context:"new-cache",status:"refreshed",items:[]};}});
  const management=session(client);await management.read("");const cached=folderSession(client,"owner");await cached.readCache();assert.equal(management.snapshot().stale,false);
  await cached.refresh(()=>true);assert.equal(observed,true);management.dispose();
});
test("actual pending account lane and unknown target survive A-B-A/remount; fresh views never resolve old uncertainty",async()=>{
  let finish!:(value:null)=>void,reads=0,writes=0;const client=core({readFolderManagement:async()=>view("proof"+(++reads)),deleteChatFolder:()=>{++writes;return new Promise(resolve=>{finish=resolve;});}});
  const original=session(client);await original.read("");const pending=original.perform({kind:"delete",folderId:"2"});assert.equal(original.snapshot().receipts[0].phase,"pending");original.dispose();
  const returned=session(client);assert.equal(returned.snapshot().busy,true);await returned.read("");assert.equal(reads,1);assert.equal(writes,1);
  finish(null);await pending;assert.equal(returned.snapshot().busy,false);assert.equal(returned.snapshot().receipts[0].phase,"unknown");
  await returned.read("");assert.equal(reads,2);assert.equal(returned.eligible({kind:"delete",folderId:"2"}),false);assert.equal(returned.snapshot().receipts[0].phase,"unknown");
  returned.dispose();const remounted=session(client);assert.equal(remounted.snapshot().receipts[0].phase,"unknown");remounted.dispose();
});
test("unknown create receipt survives new read and another panel, and no retry is dispatched",async()=>{
  let writes=0;const client=core({readFolderManagement:async()=>view(),createChatFolder:async()=>{++writes;throw {code:"unavailable",outcomeUnknown:true};}}),first=session(client);
  const action={kind:"create" as const,title:"Create",chatChoiceIds:["proof-choice"]};await first.read("");await first.perform(action);assert.equal(folderMutationLedger(client,"owner").receipts.get("create")?.phase,"unknown");
  await first.read("");await first.perform(action);assert.equal(writes,1);first.dispose();const next=session(client);await next.read("");assert.equal(next.eligible(action),false);next.dispose();
});
test("a competing read cannot adopt a late stale response, and malformed write success is unknown",async()=>{
  let finish!:(value:FolderManagementView)=>void;const client=core({readFolderManagement:()=>new Promise(resolve=>{finish=resolve;})}),first=session(client),pending=first.read("");
  invalidateNativeFolderView(client,"owner");finish(view());await pending;assert.equal(first.snapshot().view,null);assert.equal(first.snapshot().stale,true);first.dispose();
  const malformed=core({readFolderManagement:async()=>view(),setChatFolderChats:async()=>({}) as unknown as null}),other=session(malformed);await other.read("");
  await other.perform({kind:"delta",folderId:"2",addChoiceIds:[],removeMemberIds:["proof-missing"]});assert.equal(other.snapshot().receipts[0].phase,"unknown");other.dispose();
});

test("account receipt capacity evicts only settled receipts and retains all pending/unknown attempts",async()=>{
  let writes=0;const client=core({readFolderManagement:async()=>view(),renameChatFolder:async()=>{++writes;return null;}}),management=session(client),receipts=folderMutationLedger(client,"owner");
  for(let index=0;index<64;++index)receipts.record("unknown-"+index,{kind:"delete",target:String(index+100),title:"Uncertain",phase:"unknown",notice:""});
  assert.equal(receipts.record("overflow",{kind:"delete",target:"overflow",title:"Extra",phase:"pending",notice:""}),false);
  await management.read("");const action={kind:"rename" as const,folderId:"2",title:"New"};
  assert.equal(management.snapshot().capacityBlocked,true);assert.equal(management.eligible(action),false);await management.perform(action);assert.equal(writes,0);assert.equal(receipts.receipts.size,64);
  receipts.receipts.get("unknown-0")!.phase="acknowledged";
  assert.equal(management.eligible(action),true);await management.perform(action);assert.equal(writes,1);assert.equal(receipts.receipts.size,64);assert.equal(receipts.receipts.has("unknown-0"),false);
  for(let index=1;index<64;++index)assert.equal(receipts.receipts.get("unknown-"+index)?.phase,"unknown");
  const replacement={kind:"delete" as const,target:"other",title:"Other",phase:"pending" as const,notice:""};assert.equal(receipts.record("pending",replacement),true);assert.equal(receipts.receipts.size,64);
  assert.equal(receipts.receipts.has(JSON.stringify(["folder","2"])),false,"the newly acknowledged entry is the only removable receipt");
  assert.equal(receipts.record("another",{...replacement,target:"another"}),false);assert.equal(receipts.record("pending",{...replacement,phase:"acknowledged"}),false);assert.equal(receipts.receipts.get("pending")?.phase,"pending");
  management.dispose();const remounted=session(client);assert.equal(remounted.snapshot().capacityBlocked,true);assert.equal(remounted.snapshot().receipts.filter(receipt=>receipt.phase==="unknown").length,63);remounted.dispose();
});
