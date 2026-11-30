import assert from "node:assert/strict";
import test from "node:test";
import type { CoreClient,PastStickerReceipt,PastStickerReceiptPage,CoreChange } from "../src/core";
import { savedMillis,stickerReceiptHistory,validPastStickerPage } from "../src/components/accounts/stickerReceiptHistory";
import { watchStickerCatalog } from "../src/components/accounts/stickerCatalogReads";
const accountId="owner",row=(sendId="a".repeat(32)):PastStickerReceipt=>({sendId,thread:{accountId,chatId:"original",topicId:null},destinationTitle:"Literal <saved> name",status:"sent",messageId:"2147483647",errorCode:null,createdAt:"0",updatedAt:"-1"});
const page=(nextCursor:string|null=null):PastStickerReceiptPage=>({accountId,source:"cachedJournal",historicalOnly:true,items:[row()],nextCursor});
const core=(value:Partial<CoreClient>)=>value as CoreClient,tick=async()=>{for(let i=0;i<30;++i)await Promise.resolve();};
test("historical exact projection has no intent, proof, navigation or pending state; malformed whole pages never become empty success",()=>{
  assert.equal(validPastStickerPage(page(),accountId),true);assert.equal(validPastStickerPage({...page(),items:[{...row(),status:"unknown",messageId:null,errorCode:"outcomeUnknown"}]},accountId),true);
  for(const value of [{...page(),source:"native"},{...page(),historicalOnly:false},{...page(),nextCursor:undefined},{...page(),items:[row(),row()]},
    {...page(),items:[{...row(),status:"pending",messageId:null}]},{...page(),items:[{...row(),thread:{...row().thread,accountId:"other"}}]},
    {...page(),items:[{...row(),destinationTitle:undefined}]},{...page(),items:[{...row(),requestKey:"never-authority"}]},{...page(),items:[{...row(),messageId:"2147483648"}]},
    {...page(),items:[{...row(),status:"queued"}]},{...page(),items:[{...row(),status:"refused",messageId:null,errorCode:"outcomeUnknown"}]},
    {...page(),items:[{...row(),createdAt:"9223372036854775808"}]},{...page(),items:[{...row(),updatedAt:"-0"}]}])assert.equal(validPastStickerPage(value,accountId),false);
  assert.equal(savedMillis("-9223372036854775808"),true);assert.equal(savedMillis("9223372036854775807"),true);
  assert.equal(validPastStickerPage({...page(),items:Array.from({length:33},(_,i)=>row(i.toString(16).padStart(32,"0")))},accountId),false);
});
test("explicit Older replaces a32-row saved page; Refresh resets nullable cursor without native methods or intent recovery",async()=>{
  const calls:unknown[]=[],session=stickerReceiptHistory(core({listStickerSendReceipts:async input=>{calls.push(input);return input.cursor===null?page("older-original"):{...page(),items:[row("b".repeat(32))]};}}),accountId);
  assert.equal(calls.length,0);await session.read();await session.read(true);assert.equal(session.snapshot().value!.items[0].sendId,"b".repeat(32));assert.equal(session.snapshot().value!.items.length,1);
  await session.read();assert.deepEqual(calls,[{accountId,limit:32,cursor:null},{accountId,limit:32,cursor:"older-original"},{accountId,limit:32,cursor:null}]);
});
test("one/two-page cursor loops refuse the whole returned page with constant metadata and no automatic RPC",async()=>{
  const replies=[page("one"),page("two"),page("one")];let calls=0;const session=stickerReceiptHistory(core({listStickerSendReceipts:async()=>{++calls;return replies.shift()!;}}),accountId);
  await session.read();await session.read(true);await session.read(true);assert.equal(calls,3);assert.equal(session.snapshot().value,null);assert.notEqual(session.snapshot().notice,"");
});
test("old saved page read keeps actual admission across Close/A→B→A and original account/reset fences late result",async()=>{
  let finish!:(value:PastStickerReceiptPage)=>void,calls=0;const client=core({subscribe:async()=>()=>{},listStickerSendReceipts:()=>{++calls;return new Promise(resolve=>{finish=resolve;});}}),old=stickerReceiptHistory(client,accountId),one=watchStickerCatalog(client,accountId,old,()=>{},()=>true);
  await tick();const held=one.run(()=>old.read());one.dispose();const next=stickerReceiptHistory(client,accountId),two=watchStickerCatalog(client,accountId,next,()=>{},()=>true);await tick();await two.run(()=>next.read());assert.equal(calls,1);assert.equal(next.snapshot().busy,true);
  finish(page());await held;assert.equal(next.snapshot().value,null);assert.equal(next.snapshot().busy,false);two.dispose();
});
test("watch before read includes cached offline reads; preferences do not autoload, account storage invalidates without auto-healing",async()=>{
  let change!:(value:CoreChange)=>void,calls=0;const client=core({subscribe:async listener=>{change=listener;return()=>{};},listStickerSendReceipts:async()=>{++calls;return page();}}),session=stickerReceiptHistory(client,accountId),watch=watchStickerCatalog(client,accountId,session,()=>{},()=>true);
  await watch.run(()=>session.read());assert.equal(calls,0);await tick();await watch.run(()=>session.read());assert.equal(calls,1);change({kind:"preferences"});assert.notEqual(session.snapshot().value,null);
  change({kind:"storageUnavailable"});assert.equal(session.snapshot().value,null);assert.equal(calls,1);watch.dispose();
});
