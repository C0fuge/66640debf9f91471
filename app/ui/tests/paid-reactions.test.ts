import assert from 'node:assert/strict';
import test from 'node:test';
import {createElement} from 'react';
import {renderToStaticMarkup} from 'react-dom/server';
import type {CoreClient} from '../src/core';
import {createClient} from '../src/core/adapters/client';
import {paidCount,validPaidReview,validPaidReceipt} from '../src/core/paidReactions';
import {PaidReactionControls} from '../src/components/thread/PaidReactionControls';
const thread={accountId:'fixture',chatId:'channel:10',topicId:null};
const input={thread,messageId:'20',count:'3',anonymous:true};
const quote=()=>({sessionId:'session',confirmationToken:'token',expiresAt:String(Date.now()+10000),balance:'12',currency:'XTR',cost:'3',count:'3',anonymous:true});
const receipt={snapshot:{items:[]},receipt:{count:'3',anonymous:true,myCount:'7'}};

test('paid quote is exact cost/count/identity, fresh, affordable and closed',()=>{
 assert.equal(validPaidReview(quote(),'3',true),true);
 for(const value of [{...quote(),currency:'USD'},{...quote(),count:'4'},{...quote(),anonymous:false},{...quote(),cost:'4'},{...quote(),balance:'2'},{...quote(),expiresAt:'1'},{...quote(),extra:true}])assert.equal(validPaidReview(value,'3',true),false);
 for(const count of ['','0','01','-1','1.5','2147483648'])assert.equal(paidCount(count),false);
});
test('only actual paid receipt evidence is confirmed',()=>{
 assert.equal(validPaidReceipt(receipt,'3',true),true);
 for(const value of [{snapshot:null,receipt:receipt.receipt},{...receipt,receipt:{count:'3',anonymous:true}},{...receipt,receipt:{...receipt.receipt,myCount:'2'}},{...receipt,receipt:{...receipt.receipt,count:'4'}}])assert.equal(validPaidReceipt(value,'3',true),false);
});
test('adapter validates paid cost and malformed send does not become an acceptance',async()=>{
 const calls:unknown[]=[];let response:unknown=quote();
 const client=createClient(async request=>{calls.push(request);return {ok:true,value:response};},async()=>()=>{});
 assert.deepEqual(await client.refreshMessagePaidReaction!(input),response);
 response={...quote(),cost:'4'};
 await assert.rejects(client.refreshMessagePaidReaction!(input));
 response={};
 await assert.rejects(client.sendMessagePaidReaction!({...input,sessionId:'session',confirmationToken:'token'}),error=>(error as {outcomeUnknown?:boolean}).outcomeUnknown===true);
 assert.equal(calls.length,3,'no automatic retry');
});
test('mounting paid controls sends nothing; count and identity start explicitly unset',()=>{
 let calls=0;
 const client={getPaidReactionBalance:async()=>{calls++;return {balance:'1',currency:'XTR'};}} as unknown as CoreClient;
 const markup=renderToStaticMarkup(createElement(PaidReactionControls,{client,thread,messageId:'20',available:true}));
 assert.match(markup,/Choose identity explicitly/);assert.match(markup,/value=""/);assert.doesNotMatch(markup,/Confirm payment|Reported balance/);assert.equal(calls,0);
});
