import type { CachedMediaDescriptor,CoreClient,Message,ReplyOwnerContext,ReplySelection,ThreadKey } from "../../core";
import { isObject } from "../../core/adapters/client";
import { failureCode } from "./shared";

export interface CachedMediaTarget {thread:ThreadKey;selection:ReplySelection;fingerprint:string;name:string|null}
export const cachedMediaToken=(value:unknown):value is string=>typeof value==="string"&&/^[a-f0-9]{32}$/.test(value);
const id=(value:string)=>value.length>0&&new TextEncoder().encode(value).length<=256;
export function cachedMediaFingerprint(message:Message){const a=message.attachment;return JSON.stringify([message.rowKey,message.messageId,message.topicId,message.direction,message.sentAt,
  message.deleted,message.mediaKind,a?[a.kind,a.name,a.mime,a.bytes,a.width,a.height,a.durationSeconds,a.hasSpoiler]:null]);}
export function cachedMediaTarget(thread:ThreadKey,message:Message,owner:ReplyOwnerContext|null):CachedMediaTarget|null{
  if(!owner||owner.accountId!==thread.accountId||!cachedMediaToken(owner.sessionId)||!cachedMediaToken(owner.contextToken)
    ||message.deleted||message.messageId.startsWith("local:")||!id(message.messageId)||["sending","failed"].includes(message.delivery??"")
    ||!(/^[1-9]\d{0,18}$/.test(message.rowKey))||BigInt(message.rowKey)>9223372036854775807n
    ||thread.topicId!==null&&thread.topicId!==message.topicId||!(message.attachment||message.mediaKind))return null;
  return {thread:{...thread},selection:{messageId:message.messageId,rowKey:message.rowKey,ownerContext:{...owner}},
    fingerprint:cachedMediaFingerprint(message),name:message.attachment?.name??null};
}
// A new non-null History observation can prove owner replacement even when all
// visible row fields match. A missing/out-of-window proof proves no replacement.
export function cachedMediaOwnerChanged(target:CachedMediaTarget,observed:ReplyOwnerContext|null|undefined):boolean{
  const original=target.selection.ownerContext;
  return observed!=null&&(observed.accountId!==original.accountId||observed.sessionId!==original.sessionId||observed.contextToken!==original.contextToken);
}
const formats={image:new Set(["image/jpeg","image/png","image/webp"]),audio:new Set(["audio/mp4","audio/webm","audio/ogg","audio/mpeg","audio/wav"]),video:new Set(["video/mp4","video/webm"])};
export function validCachedMedia(value:unknown):value is CachedMediaDescriptor{
  if(!isObject(value)||Object.keys(value).length!==4||!cachedMediaToken(value.sessionId)||!(value.kind==="image"||value.kind==="audio"||value.kind==="video")
    ||typeof value.mime!=="string"||!formats[value.kind].has(value.mime)||typeof value.byteLength!=="string"||!(/^[1-9]\d{0,19}$/).test(value.byteLength))return false;
  return BigInt(value.byteLength)<=67108864n;
}
const lanes=new WeakMap<CoreClient,{busy:boolean;listeners:Set<()=>void>}>();
export function cachedMediaWork(client:CoreClient){
  let lane=lanes.get(client);if(!lane){lane={busy:false,listeners:new Set()};lanes.set(client,lane);}const value=lane;
  return {busy:()=>value.busy,subscribe(listener:()=>void){value.listeners.add(listener);return()=>{value.listeners.delete(listener);};},
    async open(target:CachedMediaTarget){
      if(value.busy)throw {code:"conflict"};value.busy=true;value.listeners.forEach(listener=>listener());
      try{return await client.openCachedMedia({thread:{...target.thread},selection:{...target.selection,ownerContext:{...target.selection.ownerContext}}});}
      finally{value.busy=false;value.listeners.forEach(listener=>listener());}
    }};
}
function mediaSource(client:CoreClient,sessionId:string):string{
  const value=client.cachedMediaUrl?.(sessionId);
  if(value===`ch-media://localhost/${sessionId}`)return value;
  // Only the explicitly supplied fixture adapter owns same-origin Blob sources.
  // No source is taken from JSON/plugin data, names, MIME or paths.
  if(typeof value==="string"&&value.startsWith("blob:")&&typeof location!=="undefined"){
    const url=new URL(value);if(url.origin===location.origin&&!url.search&&!url.hash)return value;
  }
  throw {code:"unsupported"};
}
export function cachedMediaView(client:CoreClient,target:CachedMediaTarget){
  let epoch=0,descriptor:CachedMediaDescriptor|null=null,source:string|null=null,notice="",opening=false;
  const listeners=new Set<()=>void>(),work=cachedMediaWork(client),changed=()=>listeners.forEach(listener=>listener());
  async function revoke(sessionId:string){try{const value=await client.closeCachedMedia({sessionId});return value===null;}catch{return false;}}
  function clear(reason=""){++epoch;source=null;const previous=descriptor;descriptor=null;notice=reason;changed();
    if(previous)void revoke(previous.sessionId);}
  return {
    snapshot:()=>({descriptor,source,notice,busy:opening||work.busy()}),
    subscribe(listener:()=>void){listeners.add(listener);const stop=work.subscribe(listener);return()=>{listeners.delete(listener);stop();};},
    invalidate:clear,
    decodeFailed(){clear("This saved file cannot be displayed or played by this app.");},
    async open(current:()=>boolean){
      if(opening||work.busy()||!current())return;const original=++epoch;opening=true;notice="";changed();
      let opened:unknown;
      try{opened=await work.open(target);
        if(original!==epoch||!current()){if(isObject(opened)&&cachedMediaToken(opened.sessionId))await revoke(opened.sessionId);return;}
        if(!validCachedMedia(opened))throw {code:"internal"};
        const url=mediaSource(client,opened.sessionId);descriptor={...opened};source=url;
      }catch(cause){
        if(isObject(opened)&&cachedMediaToken(opened.sessionId))await revoke(opened.sessionId);
        if(original!==epoch||!current())return;
        switch(failureCode(cause)){
          case "not_found":notice="This attachment is not saved here. Download it explicitly first, then open it again.";break;
          case "conflict":notice="This saved attachment changed or the viewer is busy. Close and open it again.";break;
          case "unsupported":notice="This saved media format, size or platform is unsupported.";break;
          default:notice="Could not open this saved attachment.";
        }
      }finally{opening=false;changed();}
    },
  };
}
