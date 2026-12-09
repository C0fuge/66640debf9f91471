import { validProfilePhoto,profilePhotoSession,validProfilePhotoDescriptor } from "../../core/profilePhotos";
import { type EmojiSource, validEmojiDescriptor } from "../../core/emojiMedia";
import { validSavedGifDescriptor,type SavedGifSelection } from "../../core/savedGifs";
import type { CachedMediaDescriptor,CachedMediaSource,CoreClient,Message,ReplyOwnerContext,ReplySelection,ThreadKey } from "../../core";
import { isObject } from "../../core/adapters/client";
import { failureCode } from "./shared";
import { selectAlbumAttachment } from "./albumAttachments";
import { cachedMediaToken,validCachedMedia,validStickerThumbnail,validStickerClip,validMediaResource,disposeMediaResource } from "../../core/mediaSource";
export { cachedMediaToken,validCachedMedia } from "../../core/mediaSource";

export interface CachedMediaTarget {thread:ThreadKey;selection:ReplySelection;fingerprint:string;name:string|null;attachmentId?:string}
export interface StickerThumbnailTarget {purpose:"stickerThumbnail";accountId:string;stickerId:string;previewContext:string}
export interface ProfilePhotoTarget {purpose:"profilePhoto";accountId:string;userId:string;photoContext:string}
export interface StickerClipTarget {purpose:"stickerClip";accountId:string;stickerId:string;clipContext:string}
export interface EmojiMediaTarget {purpose:"emoji";accountId:string;source:EmojiSource}
type CachedMediaPurpose = EmojiMediaTarget | StickerThumbnailTarget | StickerClipTarget | ProfilePhotoTarget | (SavedGifSelection & {purpose:"savedGif"});
function validPurposeDescriptor(target:CachedMediaPurpose,value:CachedMediaDescriptor){
  switch(target.purpose){
    case "profilePhoto": return validProfilePhotoDescriptor(value);
    case "stickerClip": return validStickerClip(value);
    case "stickerThumbnail": return validStickerThumbnail(value);
    case "savedGif": return validSavedGifDescriptor(value,target.mode);
    case "emoji": return validEmojiDescriptor(value,target.source.kind==="animated");
  }
}
const id=(value:string)=>value.length>0&&new TextEncoder().encode(value).length<=256;
export function cachedMediaFingerprint(message:Message,attachmentId?:string){
  const a=attachmentId===undefined?message.attachment:selectAlbumAttachment(message,attachmentId);
  const fingerprint=[message.rowKey,message.messageId,message.topicId,message.direction,message.sentAt,message.deleted,message.mediaKind,
    a?[a.kind,a.name,a.mime,a.bytes,a.width,a.height,a.durationSeconds,a.hasSpoiler]:null];
  if(attachmentId!==undefined)fingerprint.push(attachmentId);
  return JSON.stringify(fingerprint);
}
export function cachedMediaTarget(thread:ThreadKey,message:Message,owner:ReplyOwnerContext|null,attachmentId?:string):CachedMediaTarget|null{
  const attachment=attachmentId===undefined?message.attachment:selectAlbumAttachment(message,attachmentId);
  if(!owner||owner.accountId!==thread.accountId||!cachedMediaToken(owner.sessionId)||!cachedMediaToken(owner.contextToken)
    ||message.deleted||message.messageId.startsWith("local:")||!id(message.messageId)||["sending","failed"].includes(message.delivery??"")
    ||!(/^[1-9]\d{0,18}$/.test(message.rowKey))||BigInt(message.rowKey)>9223372036854775807n
    ||thread.topicId!==null&&thread.topicId!==message.topicId||!(attachment||attachmentId===undefined&&message.mediaKind))return null;
  return {thread:{...thread},selection:{messageId:message.messageId,rowKey:message.rowKey,ownerContext:{...owner}},
    fingerprint:cachedMediaFingerprint(message,attachmentId),name:attachment?.name??null,attachmentId};
}
// A new non-null History observation can prove owner replacement even when all
// visible row fields match. A missing/out-of-window proof proves no replacement.
export function cachedMediaOwnerChanged(target:CachedMediaTarget,observed:ReplyOwnerContext|null|undefined):boolean{
  const original=target.selection.ownerContext;
  return observed!=null&&(observed.accountId!==original.accountId||observed.sessionId!==original.sessionId||observed.contextToken!==original.contextToken);
}
const lanes=new WeakMap<CoreClient,{busy:boolean;listeners:Set<()=>void>}>();
export function cachedMediaWork(client:CoreClient){
  let lane=lanes.get(client);if(!lane){lane={busy:false,listeners:new Set()};lanes.set(client,lane);}const value=lane;
  return {busy:()=>value.busy,subscribe(listener:()=>void){value.listeners.add(listener);return()=>{value.listeners.delete(listener);};},
    async open(target:CachedMediaTarget|CachedMediaPurpose,current:()=>boolean,onDescriptor:(close:()=>Promise<void>)=>void,onEmpty?:()=>void){
      if(value.busy)throw {code:"conflict"};value.busy=true;value.listeners.forEach(listener=>listener());
      let opened:unknown,resource:unknown,nativeId:string|null=null,closing:Promise<void>|null=null;
      const close=()=>closing??=(async()=>{if(nativeId!==null)try{await client.closeCachedMedia({sessionId:nativeId});}catch{/* Native ownership is still revoked/expired independently. */}})();
      try{
        if("purpose" in target&&target.purpose==="profilePhoto"){
          const result=await client.openProfilePhoto({accountId:target.accountId,photoContext:target.photoContext});
          nativeId=profilePhotoSession(result);
          if(!validProfilePhoto(result,target.accountId,target.userId))throw {code:"internal"};
          if(result.descriptor===null){if(current())onEmpty?.();return null;}
          opened=result.descriptor;
        }else if("purpose" in target&&target.purpose==="savedGif"){
          opened=await client.openSavedGif({accountId:target.accountId,context:target.context,gifId:target.gifId,mode:target.mode});
        }else if("purpose" in target&&target.purpose==="emoji"){
          opened=await client.openEmojiMedia?.({accountId:target.accountId,source:target.source});
        }else if("purpose" in target){
          opened=target.purpose==="stickerClip"
            ?await client.openStickerClip({accountId:target.accountId,stickerId:target.stickerId,clipContext:target.clipContext})
            :await client.openStickerThumbnail({accountId:target.accountId,stickerId:target.stickerId,previewContext:target.previewContext});
        }else opened=await client.openCachedMedia({thread:{...target.thread},selection:{...target.selection,ownerContext:{...target.selection.ownerContext}},
          ...(target.attachmentId===undefined?{}:{attachmentId:target.attachmentId})});
        if(isObject(opened)&&cachedMediaToken(opened.sessionId))nativeId=opened.sessionId;
        if(!validCachedMedia(opened)||"purpose" in target&&!validPurposeDescriptor(target,opened))throw {code:"internal"};
        const descriptor=Object.freeze({...opened});if(!current()){await close();return null;}onDescriptor(close);
        if(typeof client.cachedMediaSource!=="function")throw {code:"unsupported"};
        resource=await client.cachedMediaSource(descriptor);
        if(!validMediaResource(resource,descriptor))throw {code:"unsupported"};
        if(!current()){disposeMediaResource(resource);await close();return null;}
        return {descriptor,resource,close};
      }catch(cause){disposeMediaResource(resource);await close();throw cause;}
      finally{value.busy=false;value.listeners.forEach(listener=>listener());}
    }};
}
export function cachedMediaView(client:CoreClient,target:CachedMediaTarget){
  let epoch=0,descriptor:CachedMediaDescriptor|null=null,resource:CachedMediaSource|null=null,closeSession:(()=>Promise<void>)|null=null,notice="",opening=false;
  const listeners=new Set<()=>void>(),work=cachedMediaWork(client),changed=()=>listeners.forEach(listener=>listener());
  // UI boundaries pause/remove src/load BEFORE calling invalidate/decodeFailed.
  // Unadopted late resources have never been attached to a player element.
  function clear(reason=""){++epoch;const previous=resource,close=closeSession;resource=null;descriptor=null;closeSession=null;notice=reason;changed();
    disposeMediaResource(previous);if(close)void close();}
  return {
    snapshot:()=>({descriptor,source:resource?.url??null,notice,busy:opening||work.busy()}),
    subscribe(listener:()=>void){listeners.add(listener);const stop=work.subscribe(listener);return()=>{listeners.delete(listener);stop();};},
    invalidate:clear,
    decodeFailed(){clear("This saved file cannot be displayed or played by this app.");},
    async open(current:()=>boolean){
      if(opening||work.busy()||descriptor||!current())return;const original=++epoch;opening=true;notice="";changed();
      const active=()=>original===epoch&&current();
      try{const opened=await work.open(target,active,close=>{closeSession=close;});
        if(opened===null)return;
        if(!active()){disposeMediaResource(opened.resource);await opened.close();return;}
        descriptor=opened.descriptor;resource=opened.resource;closeSession=opened.close;
      }catch(cause){
        if(!active())return;closeSession=null;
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
