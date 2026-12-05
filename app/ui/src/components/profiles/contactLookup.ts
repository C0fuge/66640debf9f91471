import { photoContext,photoUserId } from "../../core/profilePhotos";
import type { ContactChange,ContactFields,CoreClient,LookupContact,LookupView } from "../../core";
import { isObject } from "../../core/adapters/client";
import { failureText } from "../thread/shared";
import { userProof,userWork } from "./userControls";
const bytes=(value:string)=>new TextEncoder().encode(value).length;
// Reject unpaired UTF-16 surrogates before UTF-8 encoding can replace them.
const unicode=(value:string)=>!/[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/u.test(value);
const id=(value:unknown):value is string=>typeof value==="string"&&!!value&&bytes(value)<=256&&!value.startsWith("local:");
const text=(value:unknown)=>value===null||typeof value==="string"&&unicode(value);
const flag=(value:unknown)=>value===null||typeof value==="boolean";
export function validLookup(value:unknown,accountId:string,mode:"username"|"phone"):value is LookupView{
  if(!isObject(value)||value.accountId!==accountId||!(value.photoContext===null||photoContext(value.photoContext))||!(value.contactContext===null||userProof(value.contactContext)))return false;
  if(!(value.botContext===undefined||value.botContext===null||userProof(value.botContext)))return false;
  if(userProof(value.botContext)&&(!isObject(value.contact)||value.contact.isBot!==true||value.contact.isDeleted===true))return false;
  try{if(bytes(JSON.stringify(value))>128*1024)return false;}catch{return false;}
  if(value.contact===null&&value.conversation===null)return value.contactContext===null&&value.photoContext===null;
  if(value.contact!==null){const p=value.contact;
    return value.conversation===null&&isObject(p)&&id(p.userId)
      &&(value.photoContext===null||photoUserId(p.userId)&&p.isBot===false&&p.isDeleted===false)
      &&[p.displayName,p.firstName,p.lastName,p.username,p.phone].every(text)
      &&[p.isContact,p.isBot,p.isDeleted,p.isVerified,p.isPremium].every(flag)
      &&(value.contactContext===null||typeof p.isContact==="boolean"&&p.isDeleted!==true);
  }
  const p=value.conversation;return mode==="username"&&value.contactContext===null&&value.photoContext===null&&isObject(p)&&id(p.chatId)
    &&(p.kind==="group"||p.kind==="channel")&&text(p.title)&&text(p.username)&&flag(p.isForum);
}
export function validLookupInput(mode:"username"|"phone",value:string){
  return unicode(value)&&(mode==="phone"?/^\+?[0-9]{1,15}$/.test(value)&&bytes(value)<=32
    :bytes(value)<=256&&!!(value.startsWith("@")?value.slice(1):value).trim());
}
export const preserveFields=():ContactFields=>({firstName:{kind:"preserve"},lastName:{kind:"preserve"},phone:{kind:"preserve"}});
export type ContactObservation=Pick<LookupContact,"userId"|"displayName"|"firstName"|"lastName"|"phone"|"isContact">;
export function contactChangeError(change:ContactChange,user:ContactObservation):string|null{
  if(change.kind==="remove")return user.isContact===true?null:"Read the contact again before another action.";
  if(user.isContact!==(change.kind==="edit"))return "Read the contact again before another action.";
  let edited=false;
  for(const field of ["firstName","lastName","phone"] as const){const intent=change.fields[field];
    if(intent.kind==="set"){
      edited=true;
      if(!unicode(intent.value)||(field==="phone"?!validLookupInput("phone",intent.value):!intent.value.trim()||bytes(intent.value)>256))return "Enter a valid nonempty value for every changed field.";
    }else if(change.kind==="edit"&&(typeof user[field]!=="string"||field==="phone"&&!user.phone))
      return "An unavailable existing field cannot be preserved. Supply it explicitly or cancel.";
  }
  if(change.kind==="add"&&change.fields.firstName.kind==="preserve"&&!user.firstName?.trim())return "Enter a first name explicitly for this new contact.";
  if(change.kind==="edit"&&!edited)return "Choose at least one field to change.";
  return null;
}
export function contactLookup(client:CoreClient,accountId:string){
  const ledger=userWork(client);let invalidationSerial=0;const invalidatedUsers=new Map<string,number>();let epoch=0,origin=0,value:LookupView|null=null,notice="",stale=false;
  const hard=()=>{++epoch;++origin;value=null;stale=true;notice="The account changed. Submit a new lookup.";};
  return {
    snapshot:()=>({value,notice,stale,busy:ledger.readingLookup(accountId)}),invalidate:hard,
    edit(){++epoch;++origin;value=null;stale=false;notice="";},
    profileInvalidated(userId:string){invalidatedUsers.set(userId,++invalidationSerial);if(value?.contact?.userId!==userId)return false;++epoch;stale=true;notice="Previous profile observations. Refresh explicitly for current fields.";return true;},
    previous(){++epoch;stale=true;notice="Previous contact observations. Read again before another action.";},
    origin(){const captured=origin;return()=>captured===origin;},
    current(){const captured=epoch;return()=>captured===epoch&&!stale&&value!==null&&!ledger.readingLookup(accountId);},
    async read(mode:"username"|"phone",query:string){
      if(ledger.readingLookup(accountId)||ledger.writing(accountId))return false;
      if(!validLookupInput(mode,query)){notice="Enter a valid username or international phone number.";return false;}
      const captured=++epoch,readInvalidation=invalidationSerial;++origin;value=null;notice="";stale=false;
      try{const result=await ledger.lookup(accountId,mode,query,()=>captured===epoch);if(captured!==epoch||result===null)return true;
        if(!validLookup(result,accountId,mode))throw {code:"internal"};if(result.contact&&(invalidatedUsers.get(result.contact.userId)??0)>readInvalidation)throw {code:"conflict"};value=result;
      }catch(cause){if(captured===epoch)notice=failureText(cause);}return true;
    },
  };
}
export function watchLookup(client:CoreClient,accountId:string,session:ReturnType<typeof contactLookup>,changed:()=>void,available:(mode:"username"|"phone")=>boolean,invalidated:()=>void,photoInvalidated:()=>void=()=>{}){
  let disposed=false,watching=false,failed=false,stop:(()=>void)|undefined;
  const ledger=userWork(client),unwatch=ledger.subscribe((id,write,source,userId)=>{if(!disposed&&id===accountId){if(write){if(source==="ownProfile"&&userId){if(session.profileInvalidated(userId))photoInvalidated();}else{photoInvalidated();session.previous();}}changed();}});
  void(async()=>{try{const unsubscribe=await client.subscribe(change=>{
    if(!disposed&&change.kind==="profileInvalidated"&&change.accountId===accountId){if(session.profileInvalidated(change.userId)){photoInvalidated();changed();}return;}
    if(!disposed&&(change.kind==="reset"||change.kind==="inventory"||change.kind==="storageUnavailable"||change.kind==="account"&&change.accountId===accountId)){photoInvalidated();session.invalidate();invalidated();changed();}
  });if(disposed){unsubscribe();return;}stop=unsubscribe;watching=true;changed();}
  catch{if(!disposed){failed=true;photoInvalidated();session.invalidate();invalidated();changed();}}})();
  return {snapshot:()=>({watching,failed}),
    async read(mode:"username"|"phone",value:string){if(disposed||!watching||!available(mode))return false;photoInvalidated();const pending=session.read(mode,value);changed();const result=await pending;changed();return result;},
    current(){const current=session.current();return()=>!disposed&&watching&&current();},
    origin(){const current=session.origin();return()=>!disposed&&watching&&current();},
    dispose(){disposed=true;watching=false;photoInvalidated();session.invalidate();stop?.();unwatch();},
  };
}
