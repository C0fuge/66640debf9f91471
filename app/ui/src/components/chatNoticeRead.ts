import type { CoreChange,ThreadKey } from "../core";
// One original getter admission may notify its own scope. Track the actual
// reader's idle->reading transition, never another panel's shared busy state.
// Ordinary getters need not emit a leave notice at all. Never carry a guessed
// allowance into an idle view: a later external notice must revoke it.
export function chatNoticeRead(thread:ThreadKey,reading:()=>boolean,subscribe:(listener:()=>void)=>()=>void){
 let active=false,remaining=0;
 function sync(){const current=reading();if(current&&!active)remaining=1;if(!current)remaining=0;active=current;}
 const stop=subscribe(sync);sync();
 return {consume(change:CoreChange){sync();if(change.kind==="chatInvalidated"&&change.accountId===thread.accountId&&change.chatId===thread.chatId&&active&&remaining>0){--remaining;return true;}return false;},dispose:stop};
}
