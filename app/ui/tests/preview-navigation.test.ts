import assert from "node:assert/strict";
import test from "node:test";
import type { CoreChange,CoreClient,HistoryPage,PinnedPage,PinnedPreview,ThreadKey } from "../src/core";
import { cachedPreviewContext,previewNavigation } from "../src/components/thread/previewNavigation";
import { pinnedPages,validPinnedPage,watchPinned } from "../src/components/thread/pinnedPages";
import { sharedMedia,watchMedia } from "../src/components/thread/sharedMedia";
const thread:ThreadKey={accountId:"fixture",chatId:"chat",topicId:null};
const preview=(context?:string|null):PinnedPreview=>({messageId:"message",topicId:"topic",direction:"in",sentAt:"0",senderName:null,
  text:"Remote preview only",entities:[],mediaKind:null,attachment:null,...(context===undefined?{}:{cachedContext:context})});
const page=(context?:string|null):PinnedPage=>({thread,items:[preview(context)],nextCursor:null});
const history=():HistoryPage=>({target:"message",ownerContext:{accountId:"fixture",sessionId:"session",contextToken:"owner"},moreOlder:false,moreNewer:false,
  items:[{kind:"message",message:{rowKey:"41",messageId:"message",topicId:"topic",direction:"in",sentAt:"0",senderName:null,
    text:"Actual stored body",entities:[],mediaKind:null,edited:false,deleted:false,delivery:null,replyTo:null}}]});
const core=(value:Partial<CoreClient>)=>value as CoreClient;
const tick=async()=>{for(let index=0;index<16;++index)await Promise.resolve();};

test("preview cache proof is optional nullable, opaque and bounded; malformed proof cannot enable navigation",()=>{
  for(const context of [undefined,null,"original-preview", "é".repeat(2048)])assert.equal(validPinnedPage(page(context),thread),true);
  for(const context of ["",false,3,"é".repeat(2049),{},[]]){
    assert.equal(cachedPreviewContext(context),false);assert.equal(validPinnedPage({...page(),items:[{...preview(),cachedContext:context}]},thread),false);
  }
});
test("preview open passes the exact proof/selected parent and adopts only real owned History",async()=>{
  const calls:unknown[]=[],adopted:HistoryPage[]=[];
  const session=previewNavigation(core({openCachedMessage:async params=>{calls.push(params);return history();}}),thread);
  assert.equal(await session.open("message","original-preview",()=>true,value=>adopted.push(value)),null);
  assert.deepEqual(calls,[{thread,messageId:"message",limit:50,context:"original-preview"}]);assert.equal(adopted.length,1);
  const item=adopted[0].items[0];assert.equal(item.kind,"message");if(item.kind==="message")assert.equal(item.message.text,"Actual stored body");assert.equal(session.busy(),false);
});
test("one shared actual open survives close/reopen invalidation and rejects stale success or failure",async()=>{
  for(const fail of [false,true]){
    let complete!:(value:HistoryPage)=>void,reject!:(cause:unknown)=>void,calls=0,adopted=0;
    const session=previewNavigation(core({openCachedMessage:()=>{++calls;return new Promise<HistoryPage>((resolve,no)=>{complete=resolve;reject=no;});}}),thread);
    const pending=session.open("message","old-proof",()=>true,()=>{++adopted;});assert.equal(session.busy(),true);
    session.invalidate();await session.open("message","new-proof",()=>true,()=>{++adopted;});assert.equal(calls,1);assert.equal(session.busy(),true);
    if(fail)reject({code:"not_found"});else complete(history());assert.equal(await pending,null);assert.equal(session.busy(),false);assert.equal(adopted,0);
  }
});
test("newer navigation or panel predicate supersedes a held open without inventing settlement",async()=>{
  let complete!:(value:HistoryPage)=>void,epoch=0,adopted=0;
  const session=previewNavigation(core({openCachedMessage:()=>new Promise(resolve=>{complete=resolve;})}),thread);
  const original=epoch,pending=session.open("message","proof",()=>epoch===original,()=>{++adopted;});++epoch;
  assert.equal(session.busy(),true);complete(history());assert.equal(await pending,null);assert.equal(adopted,0);
});
test("missing/expired/malformed saved page fails honestly with no fresh-read retry or cache substitute",async()=>{
  for(const [code,notice] of [["not_found","This message is not saved here."],["conflict","This saved-message link expired or changed. Refresh previews."],
    ["unavailable","Saved messages cannot be opened right now."],["malformed","Could not open this saved message."]]){
    let calls=0,adopted=0;const session=previewNavigation(core({openCachedMessage:async params=>{
      ++calls;assert.equal(params.context,"proof");if(code==="malformed")return {...history(),items:[]};throw {code,detail:"private native error"};
    }}),thread);
    assert.equal(await session.open("message","proof",()=>true,()=>{++adopted;}),notice);assert.equal(calls,1);assert.equal(adopted,0);
  }
});
test("actual pinned watch precedes initial fetch and old disposed setup/rejected watch never reads",async()=>{
  let settle!:(stop:()=>void)=>void,reads=0,stops=0;
  const client=core({subscribe:()=>new Promise(resolve=>{settle=resolve;}),listPinnedMessages:async()=>{++reads;return page("proof");}});
  const session=pinnedPages(client,thread),watch=watchPinned(client,thread,session,()=>{},()=>true);
  await watch.read(true);assert.equal(reads,0);settle(()=>{++stops;});await tick();assert.equal(reads,1);assert.equal(watch.current(session.snapshot().items[0])(),true);
  watch.dispose();assert.equal(stops,1);assert.equal(session.snapshot().items.length,0);
  const late=watchPinned(client,thread,session,()=>{},()=>true);late.dispose();settle(()=>{++stops;});await tick();assert.equal(stops,2);assert.equal(reads,1);
  const failed=watchPinned(core({...client,subscribe:async()=>{throw {detail:"private watch"};}}),thread,session,()=>{},()=>true);await tick();
  assert.equal(failed.snapshot().failed,true);await failed.read(true);assert.equal(reads,1);failed.dispose();
});
test("pinned close/reopen and account invalidation preserve actual pending read and reject its late error",async()=>{
  let reject!:(error:unknown)=>void,calls=0,listener!:(event:CoreChange)=>void;
  const client=core({subscribe:async next=>{listener=next;return()=>{};},listPinnedMessages:()=>{++calls;return new Promise((_,no)=>{reject=no;});}});
  const session=pinnedPages(client,thread),watch=watchPinned(client,thread,session,()=>{},()=>true);await tick();assert.equal(calls,1);
  listener({kind:"account",accountId:thread.accountId});assert.equal(session.snapshot().busy,true);watch.dispose();
  const reopened=watchPinned(client,thread,session,()=>{},()=>true);await tick();await reopened.read(true);assert.equal(calls,1);
  reject({code:"unavailable"});await tick();assert.equal(session.snapshot().busy,false);assert.equal(session.snapshot().loaded,false);
  assert.equal(session.snapshot().notice,"The account changed. Refresh pinned messages.");reopened.dispose();
});
test("preview identity predicates revoke on same-result refresh, filter edits or hard lifecycle only",async()=>{
  const pins=pinnedPages(core({listPinnedMessages:async()=>page("proof")}),thread);await pins.read(true);
  const original=pins.current(pins.snapshot().items[0]),generation=pins.snapshot().generation;await pins.read(true);
  assert.equal(original(),false);assert.ok(pins.snapshot().generation>generation);
  const media=sharedMedia(core({searchMedia:async()=>({...page("proof"),kind:"photo",query:null})}),thread,"photo");await media.read(true);
  const current=media.current(media.snapshot().items[0]);media.configure("photo","changed");assert.equal(current(),false);
});
test("disposed media reader still publishes actual settlement to its reopened shared session",async()=>{
  const mediaPage=()=>({...page("proof"),kind:"photo" as const,query:null});
  let complete!:(value:ReturnType<typeof mediaPage>)=>void,calls=0,changed=0;
  const client=core({subscribe:async()=>()=>{},searchMedia:()=>{++calls;return new Promise(resolve=>{complete=resolve;});}});
  const session=sharedMedia(client,thread,"photo"),first=watchMedia(client,thread,session,()=>{++changed;},()=>true);await tick();
  const pending=first.read(true);assert.equal(session.snapshot().busy,true);first.dispose();
  const second=watchMedia(client,thread,session,()=>{++changed;},()=>true);await tick();await second.read(true);assert.equal(calls,1);
  const before=changed;complete(mediaPage());await pending;assert.ok(changed>before,"actual settlement invalidates the visible persistent component");
  assert.equal(session.snapshot().busy,false);assert.equal(session.snapshot().items.length,0);second.dispose();
});
