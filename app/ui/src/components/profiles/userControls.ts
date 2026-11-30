import type { BlockedUserSummary,BlockedUsersPage,CommonChatsView,CoreClient,ContactChange,LookupView } from "../../core";
import { isObject } from "../../core/adapters/client";
import { failureText } from "../thread/shared";
import { outcomeUnknown } from "../thread/actions";
export const userProof=(value:unknown):value is string=>typeof value==="string"&&value.length>0&&new TextEncoder().encode(value).length<=4096;
const id=(value:unknown):value is string=>typeof value==="string"&&value.length>0&&new TextEncoder().encode(value).length<=256;
const text=(value:unknown)=>value===null||typeof value==="string",flag=(value:unknown)=>value===null||typeof value==="boolean";
const bounded=(value:unknown)=>{try{return new TextEncoder().encode(JSON.stringify(value)).length<=128*1024;}catch{return false;}};
export function validCommonChats(value:unknown,accountId:string,userId:string):value is CommonChatsView{
  if(!isObject(value)||value.accountId!==accountId||value.userId!==userId||value.coverage!=="prefix"||value.limit!==32
    ||!Array.isArray(value.items)||value.items.length>32||!bounded(value))return false;
  const seen=new Set<string>();return value.items.every(item=>{if(!isObject(item)||!id(item.chatId)||seen.has(item.chatId)
    ||!(item.kind==="group"||item.kind==="channel")||!text(item.title)||!text(item.username)||!flag(item.isForum))return false;seen.add(item.chatId);return true;});
}
export function validBlockedPage(value:unknown,accountId:string):value is BlockedUsersPage{
  if(!isObject(value)||value.accountId!==accountId||!Array.isArray(value.items)||value.items.length>32||!bounded(value)
    ||!(value.nextCursor===null||userProof(value.nextCursor))||!(value.userContext===null||userProof(value.userContext)))return false;
  const seen=new Set<string>();return value.items.every(item=>{if(!isObject(item)||!id(item.userId)||seen.has(item.userId)
    ||![item.displayName,item.firstName,item.lastName,item.username].every(text)||![item.isDeleted,item.isBot].every(flag))return false;seen.add(item.userId);return true;});
}
export type BlockIntent={accountId:string;userId:string;userContext:string;blocked:boolean};
export type BlockResult={kind:"confirmed"|"unknown"|"refused";notice:string};
export type ContactIntent={accountId:string;userId:string;contactContext:string;change:ContactChange};
const ledgers=new WeakMap<CoreClient,ReturnType<typeof createUserWork>>();
export function userWork(client:CoreClient){let value=ledgers.get(client);if(!value){value=createUserWork(client);ledgers.set(client,value);}return value;}
function createUserWork(client:CoreClient){
  const writes=new Map<string,string>(),contactWrites=new Set<string>(),lookups=new Set<string>(),common=new Map<string,string>(),lists=new Set<string>(),listeners=new Set<(accountId:string,write:boolean)=>void>();
  const key=(accountId:string,userId:string)=>JSON.stringify([accountId,userId]),changed=(accountId:string,write:boolean)=>listeners.forEach(listener=>listener(accountId,write));
  return {
    subscribe(listener:(accountId:string,write:boolean)=>void){listeners.add(listener);return()=>{listeners.delete(listener);};},
    writing(accountId:string,userId?:string){return userId===undefined?[...writes.values()].includes(accountId):writes.has(key(accountId,userId));},
    contactWriting(accountId:string){return [...contactWrites].some(target=>writes.get(target)===accountId);},
    readingLookup(accountId:string){return lookups.has(accountId);},
    async lookup(accountId:string,mode:"username"|"phone",value:string,current:()=>boolean):Promise<LookupView|null>{
      if(lookups.has(accountId)||!current())return null;if(lookups.size>=4)throw {code:"conflict"};
      lookups.add(accountId);changed(accountId,false);
      try{const result=mode==="username"?await client.lookupUsername({accountId,username:value}):await client.lookupPhone({accountId,phone:value});return current()?result:null;}
      finally{lookups.delete(accountId);changed(accountId,false);}
    },
    readingCommon(accountId:string,userId:string){return common.has(key(accountId,userId));},
    readingBlocked(accountId:string){return lists.has(accountId);},
    async blocked(accountId:string,cursor:string|null,current:()=>boolean):Promise<BlockedUsersPage|null>{
      if(lists.has(accountId)||!current())return null;if(lists.size>=4)throw {code:"conflict"};
      lists.add(accountId);changed(accountId,false);
      try{const value=await client.listBlockedUsers({accountId,limit:32,cursor});if(!current())return null;
        if(!validBlockedPage(value,accountId))throw {code:"internal"};return value;
      }finally{lists.delete(accountId);changed(accountId,false);}
    },
    async common(accountId:string,userId:string,context:string,current:()=>boolean):Promise<CommonChatsView|null>{
      const target=key(accountId,userId);if(common.has(target)||!userProof(context)||!current())return null;if(common.size>=4)throw {code:"conflict"};
      common.set(target,accountId);changed(accountId,false);
      try{const value=await client.listCommonChats({accountId,userContext:context,limit:32});if(!current())return null;
        if(!validCommonChats(value,accountId,userId))throw {code:"internal"};return value;
      }finally{common.delete(target);changed(accountId,false);}
    },
    async write(input:BlockIntent,current:()=>boolean):Promise<BlockResult|null>{
      const intent={...input};
      const target=key(intent.accountId,intent.userId);if(writes.has(target)||!userProof(intent.userContext)||!current())return null;
      if(writes.size>=4)return {kind:"refused",notice:"Too many user actions are pending. Wait for them to finish."};
      // The ledger retains actual pending identities only, no profile/card payload.
      writes.set(target,intent.accountId);changed(intent.accountId,true);
      try{const result=await client.setUserBlocked({...intent});if(result!==null)throw {code:"internal",outcomeUnknown:true};
        return current()?{kind:"confirmed",notice:"Blocking action confirmed. Refresh to view the current state."}:null;
      }catch(cause){return current()?outcomeUnknown(cause)?{kind:"unknown",notice:"The blocking action may have completed. Refresh before another action."}
        :{kind:"refused",notice:failureText(cause)}:null;
      }finally{writes.delete(target);changed(intent.accountId,true);}
    },
    async contact(input:ContactIntent,current:()=>boolean):Promise<BlockResult|null>{
      const intent=structuredClone(input),target=key(intent.accountId,intent.userId);
      if(writes.has(target)||!userProof(intent.contactContext)||!current())return null;
      if(writes.size>=4)return {kind:"refused",notice:"Too many user actions are pending. Wait for them to finish."};
      writes.set(target,intent.accountId);contactWrites.add(target);changed(intent.accountId,true);
      try{const result=await client.setContact(intent);if(result!==null)throw {code:"internal",outcomeUnknown:true};
        return current()?{kind:"confirmed",notice:"Contact change confirmed. Read again for current details."}:null;
      }catch(cause){return current()?outcomeUnknown(cause)?{kind:"unknown",notice:"The contact change may have completed. Read again before another action."}
        :{kind:"refused",notice:failureText(cause)}:null;
      }finally{contactWrites.delete(target);writes.delete(target);changed(intent.accountId,true);}
    },
  };
}
export interface BlockedRow {user:BlockedUserSummary;context:string|null}
export function blockedPages(client:CoreClient,accountId:string){
  const ledger=userWork(client);
  let rows:BlockedRow[]=[],cursor:string|null=null,pages=0,epoch=0,origin=0,busy=false,loaded=false,stale=false,notice="";
  const cursors=new Set<string>();
  const snapshot=()=>({rows,busy:busy||ledger.readingBlocked(accountId),loaded,stale,notice,more:cursor!==null,capped:cursor!==null&&(pages>=8||rows.length>=256),
    canLoad:!busy&&!ledger.readingBlocked(accountId)&&loaded&&!stale&&cursor!==null&&pages<8&&rows.length<256});
  function previous(){++epoch;stale=true;cursor=null;notice="Previous blocking observations. Refresh before another action.";}
  return {snapshot,previous,
    origin(){const current=origin;return()=>current===origin;},
    current(row:BlockedRow){const current=epoch;return()=>current===epoch&&loaded&&!stale&&rows.includes(row);},
    invalidate(){++origin;++epoch;rows=[];cursor=null;pages=0;loaded=false;stale=true;cursors.clear();notice="The account changed. Refresh blocked users.";},
    async read(reset:boolean){
      if(busy||ledger.readingBlocked(accountId)||!reset&&!snapshot().canLoad)return;const current=++epoch;++origin;const requested=reset?null:cursor,previousRows=reset?[]:rows;
      if(reset){rows=[];cursor=null;pages=0;loaded=false;cursors.clear();}busy=true;notice="";
      try{const value=await ledger.blocked(accountId,requested,()=>current===epoch);if(current!==epoch||value===null)return;
        const ids=new Set(previousRows.map(row=>row.user.userId));for(const user of value.items){if(ids.has(user.userId))throw {code:"conflict"};ids.add(user.userId);}
        if(value.nextCursor!==null&&(value.nextCursor===requested||cursors.has(value.nextCursor)))throw {code:"conflict"};
        if(value.nextCursor!==null)cursors.add(value.nextCursor);rows=[...previousRows,...value.items.map(user=>({user,context:value.userContext}))];
        cursor=value.nextCursor;pages=reset?1:pages+1;loaded=true;stale=false;
      }catch(cause){if(current===epoch){stale=true;notice=failureText(cause);}}finally{busy=false;}
    },
  };
}
export function watchBlocked(client:CoreClient,accountId:string,session:ReturnType<typeof blockedPages>,changed:()=>void,available:()=>boolean){
  let disposed=false,watching=false,failed=false,stop:(()=>void)|undefined;
  const ledger=userWork(client),unwatch=ledger.subscribe((id,write)=>{if(!disposed&&id===accountId){if(write)session.previous();changed();}});
  async function read(reset:boolean){if(disposed||!watching||!available()||ledger.writing(accountId))return;const pending=session.read(reset);changed();await pending;changed();}
  void(async()=>{try{const unsubscribe=await client.subscribe(change=>{
    if(!disposed&&(change.kind==="reset"||change.kind==="inventory"||change.kind==="storageUnavailable"||change.kind==="account"&&change.accountId===accountId)){session.invalidate();changed();}
  });if(disposed){unsubscribe();return;}stop=unsubscribe;watching=true;changed();await read(true);
  }catch{if(!disposed){failed=true;session.invalidate();changed();}}})();
  return {snapshot:()=>({watching,failed}),read,
    origin(){const current=session.origin();return()=>!disposed&&watching&&available()&&current();},
    dispose(){disposed=true;watching=false;session.invalidate();stop?.();unwatch();},
  };
}
