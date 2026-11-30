import type { AccountSessionsView,CoreClient,SessionSummary } from "../../core";
import { isObject } from "../../core/adapters/client";
import { outcomeUnknown } from "../thread/actions";
import { failureText } from "../thread/shared";
const bytes=(value:string)=>new TextEncoder().encode(value).length;
const unicode=(value:string)=>!/[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/u.test(value);
const id=(value:unknown):value is string=>typeof value==="string"&&!!value&&unicode(value)&&bytes(value)<=256;
const text=(value:unknown):value is string=>typeof value==="string"&&unicode(value)&&bytes(value)<=4096;
export const sessionProof=(value:unknown):value is string=>typeof value==="string"&&!!value&&unicode(value)&&bytes(value)<=4096;
export function sessionMillis(value:unknown):value is string{
  return typeof value==="string"&&/^(0|-?[1-9]\d{0,18})$/.test(value)&&BigInt(value)>=-9223372036854775808n&&BigInt(value)<=9223372036854775807n;
}
export function sessionDate(value:string):Date|null{
  if(!sessionMillis(value)||BigInt(value)<-8640000000000000n||BigInt(value)>8640000000000000n)return null;
  return new Date(Number(value));
}
export function validAccountSessions(value:unknown,accountId:string):value is AccountSessionsView{
  if(!isObject(value)||Object.keys(value).length!==3||value.accountId!==accountId||!(value.sessionContext===null||sessionProof(value.sessionContext))
    ||!Array.isArray(value.items)||value.items.length<1||value.items.length>256)return false;
  try{if(bytes(JSON.stringify(value))>128*1024)return false;}catch{return false;}
  const ids=new Set<string>();let current=0;
  for(const row of value.items){
    if(!isObject(row)||Object.keys(row).length!==11||!id(row.sessionId)||ids.has(row.sessionId)
      ||![row.device,row.platform,row.app].every(text)||![row.ip,row.country,row.location].every(value=>value===null||text(value))
      ||![row.createdAt,row.activeAt].every(value=>value===null||sessionMillis(value))||typeof row.current!=="boolean"||!(row.official===null||typeof row.official==="boolean"))return false;
    ids.add(row.sessionId);if(row.current)++current;
  }
  return current===1;
}
export type SessionIntent={accountId:string;sessionContext:string;sessionId:string|null};
export type SessionResult={kind:"confirmed"|"unknown"|"refused";notice:string};
const work=new WeakMap<CoreClient,ReturnType<typeof createWork>>();
export function accountSessionWork(client:CoreClient){let ledger=work.get(client);if(!ledger){ledger=createWork(client);work.set(client,ledger);}return ledger;}
function createWork(client:CoreClient){
  const reads=new Set<string>(),writes=new Set<string>(),listeners=new Set<(accountId:string,write:boolean)=>void>();
  const changed=(accountId:string,write:boolean)=>listeners.forEach(listener=>listener(accountId,write));
  return {
    subscribe(listener:(accountId:string,write:boolean)=>void){listeners.add(listener);return()=>{listeners.delete(listener);};},
    reading(accountId:string){return reads.has(accountId);},writing(accountId:string){return writes.has(accountId);},
    async read(accountId:string,current:()=>boolean):Promise<AccountSessionsView|null>{
      if(reads.has(accountId)||writes.has(accountId)||!current())return null;
      if(reads.size+writes.size>=4)throw {code:"conflict"};reads.add(accountId);changed(accountId,false);
      try{const result=await client.listAccountSessions({accountId});if(!current())return null;
        if(!validAccountSessions(result,accountId))throw {code:"internal"};return result;
      }finally{reads.delete(accountId);changed(accountId,false);}
    },
    async terminate(input:SessionIntent,current:()=>boolean):Promise<SessionResult|null>{
      // Presence is deliberate: undefined must NEVER become all other sessions.
      if(!Object.hasOwn(input,"sessionId")||!(input.sessionId===null||id(input.sessionId))||!sessionProof(input.sessionContext)||!current()||writes.has(input.accountId))return null;
      if(reads.size+writes.size>=4)return {kind:"refused",notice:"Too many session operations are pending. Wait for them to finish."};
      const intent={...input};writes.add(intent.accountId);changed(intent.accountId,true);
      try{const result=await client.terminateAccountSessions(intent);if(result!==null)throw {code:"internal",outcomeUnknown:true};
        return current()?{kind:"confirmed",notice:"Termination confirmed. Refresh for the current session list."}:null;
      }catch(cause){return current()?outcomeUnknown(cause)?{kind:"unknown",notice:"Sessions may have changed. Refresh before another action."}:{kind:"refused",notice:failureText(cause)}:null;}
      finally{writes.delete(intent.accountId);changed(intent.accountId,true);}
    },
  };
}
export function accountSessions(client:CoreClient,accountId:string){
  const ledger=accountSessionWork(client);let epoch=0,origin=0,value:AccountSessionsView|null=null,notice="",stale=true;
  return {
    snapshot:()=>({value,notice,stale,origin,busy:ledger.reading(accountId)}),
    invalidate(){++epoch;++origin;value=null;stale=true;notice="The account changed. Refresh sessions.";},
    previous(){++epoch;stale=true;notice="Previous session observations. Refresh before another action.";},
    origin(){const captured=origin;return()=>captured===origin;},
    current(target:SessionSummary|null){const captured=epoch;return()=>captured===epoch&&!stale&&value!==null&&sessionProof(value.sessionContext)
      &&(target===null||value.items.includes(target)&&!target.current)&&!ledger.reading(accountId)&&!ledger.writing(accountId);},
    async read(){
      if(ledger.reading(accountId)||ledger.writing(accountId))return;const captured=++epoch;++origin;value=null;stale=true;notice="";
      try{const result=await ledger.read(accountId,()=>captured===epoch);if(captured!==epoch||result===null)return;value=result;stale=false;}
      catch(cause){if(captured===epoch)notice=failureText(cause);}
    },
  };
}
export function watchAccountSessions(client:CoreClient,accountId:string,session:ReturnType<typeof accountSessions>,changed:()=>void,available:()=>boolean){
  let disposed=false,watching=false,failed=false,stop:(()=>void)|undefined;const ledger=accountSessionWork(client);
  const unwatch=ledger.subscribe((id,write)=>{if(!disposed&&id===accountId){if(write)session.previous();changed();}});
  async function read(){if(disposed||!watching||!available())return;const pending=session.read();changed();await pending;changed();}
  void(async()=>{try{const unsubscribe=await client.subscribe(change=>{
    if(!disposed&&(change.kind==="reset"||change.kind==="inventory"||change.kind==="storageUnavailable"||change.kind==="account"&&change.accountId===accountId)){session.invalidate();changed();}
  });if(disposed){unsubscribe();return;}stop=unsubscribe;watching=true;changed();await read();}
  catch{if(!disposed){failed=true;watching=false;session.invalidate();changed();}}})();
  return {snapshot:()=>({watching,failed}),read,
    current(target:SessionSummary|null){const current=session.current(target);return()=>!disposed&&watching&&available()&&current();},
    origin(){const current=session.origin();return()=>!disposed&&watching&&available()&&current();},
    dispose(){disposed=true;watching=false;session.invalidate();stop?.();unwatch();},
  };
}
