import { validProfilePhoto,profilePhotoSession,validProfilePhotoDescriptor } from "../../core/profilePhotos";
import { type EmojiSource, validEmojiDescriptor } from "../../core/emojiMedia";
import { validSavedGifDescriptor,type SavedGifSelection } from "../../core/savedGifs";
import type { CachedMediaDescriptor,CachedMediaSource,CoreChange,CoreClient,HistoryPage,Message,ReplyOwnerContext,ReplySelection,ThreadKey } from "../../core";
import { isObject } from "../../core/adapters/client";
import { failureCode, threadId } from "./shared";
import { albumAttachments, selectAlbumAttachment } from "./albumAttachments";
import { cachedMediaToken,validCachedMedia,validStickerThumbnail,validStickerClip,validMediaResource,disposeMediaResource } from "../../core/mediaSource";
export { cachedMediaToken,validCachedMedia } from "../../core/mediaSource";

type CachedAudioKind = "voice" | "music";
export interface CachedMediaTarget {thread:ThreadKey;selection:ReplySelection;fingerprint:string;name:string|null;attachmentId?:string;audioKind?:CachedAudioKind}
export interface StickerThumbnailTarget {purpose:"stickerThumbnail";accountId:string;stickerId:string;previewContext:string}
export interface ProfilePhotoTarget {purpose:"profilePhoto";accountId:string;userId:string;photoContext:string}
export interface StickerClipTarget {purpose:"stickerClip";accountId:string;stickerId:string;clipContext:string}
export interface EmojiMediaTarget {purpose:"emoji";accountId:string;source:EmojiSource}
type CachedMediaOpenTarget = CachedMediaTarget & {galleryFingerprint?: string; historyGeneration?: string};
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
// Gallery switches also send this normalized History tuple to the native cache reader.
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
  const audioKind = attachment?.kind;
  return {thread:{...thread},selection:{messageId:message.messageId,rowKey:message.rowKey,ownerContext:{...owner}},
    fingerprint:cachedMediaFingerprint(message,attachmentId),name:attachment?.name??null,attachmentId,
    ...(audioKind === "voice" || audioKind === "music" ? {audioKind} : {})};
}
// A new non-null History observation can prove owner replacement even when all
// visible row fields match. A missing/out-of-window proof proves no replacement.
export function cachedMediaOwnerChanged(target:CachedMediaTarget,observed:ReplyOwnerContext|null|undefined):boolean{
  const original=target.selection.ownerContext;
  return observed!=null&&(observed.accountId!==original.accountId||observed.sessionId!==original.sessionId||observed.contextToken!==original.contextToken);
}
export function cachedMediaObserved(target: CachedMediaTarget, page: HistoryPage | null, requireRow = false): boolean {
  const owner = page?.ownerContext;
  if (cachedMediaOwnerChanged(target, owner) || requireRow && !owner) return false;
  const rows = page?.items.filter(item => item.kind === "message" && item.message.messageId === target.selection.messageId);
  if (!rows?.length) return !requireRow;
  const row = rows[0];
  if (rows.length !== 1 || row.kind !== "message") return false;
  const observed = cachedMediaTarget(target.thread, row.message, owner ?? target.selection.ownerContext, target.attachmentId);
  return observed?.fingerprint === target.fingerprint;
}

export function cachedMediaScopeInvalidated(thread: ThreadKey, change: CoreChange) {
  return change.kind === "reset" || change.kind === "storageUnavailable"
    || change.kind === "accountSignOutInvalidated" && change.accountId === thread.accountId
    || (change.kind === "historyClear" || change.kind === "chatInvalidated")
      && change.accountId === thread.accountId && change.chatId === thread.chatId;
}

export function cachedMediaMessage(target: CachedMediaTarget, page: HistoryPage | null) {
  if (!page || !cachedMediaObserved(target, page, true)) return null;
  const row = page.items[galleryRow(target, page)];
  return row?.kind === "message" ? row.message : null;
}

// Scope the gallery's authority to a History request started after the last
// relevant change. A response started before that change cannot clear the fence.
export function cachedGalleryHistory(thread: ThreadKey) {
  let revision = 0;
  const pages = new WeakMap<HistoryPage, number>();
  const listeners = new Set<() => void>();
  function invalidate() {
    ++revision;
    listeners.forEach(listener => listener());
  }
  return {
    invalidate,
    observe(change: CoreChange) {
      if (change.kind === "reset" || change.kind === "storageUnavailable"
        || change.kind === "account" && change.accountId === thread.accountId
        || (change.kind === "topics" || change.kind === "historyClear")
          && change.accountId === thread.accountId && change.chatId === thread.chatId) invalidate();
    },
    revision: () => revision,
    record(page: HistoryPage, captured: number | null) {
      if (captured !== null) pages.set(page, captured);
      return page;
    },
    current(page: HistoryPage | null) {
      return page !== null && (pages.get(page) ?? 0) === revision;
    },
    subscribe(listener: () => void) {
      listeners.add(listener);
      return () => { listeners.delete(listener); };
    },
  };
}

function galleryRow(target: CachedMediaTarget, page: HistoryPage) {
  return page.items.findIndex(item => item.kind === "message"
    && item.message.messageId === target.selection.messageId && item.message.rowKey === target.selection.rowKey);
}

function audioNeighbors(original: CachedMediaTarget, page: HistoryPage, index: number, step: -1 | 1) {
  const row = page.items[index];
  if (!original.audioKind || row?.kind !== "message") return [];
  const neighbors: CachedMediaTarget[] = [];
  for (let at = index + step; at >= 0 && at < page.items.length; at += step) {
    const item = page.items[at];
    if (item.kind === "gap" || item.message.topicId !== row.message.topicId) break;
    const { message } = item;
    const attachment = message.attachment;
    if (message.deleted || (attachment?.kind ?? message.mediaKind) !== original.audioKind) continue;
    // A hidden or unobserved track of the same kind ends this run. Other
    // kinds can sit between tracks without becoming part of the playlist.
    if (attachment?.hasSpoiler !== false) break;
    const target = cachedMediaTarget(original.thread, message, page.ownerContext);
    if (target?.audioKind !== original.audioKind) break;
    neighbors.push(target);
  }
  return neighbors;
}

export function cachedMediaMoveObserved(from: CachedMediaTarget, to: CachedMediaTarget, page: HistoryPage | null) {
  if (!page || threadId(from.thread) !== threadId(to.thread)
    || !cachedMediaObserved(from, page, true) || !cachedMediaObserved(to, page, true)) return false;
  const first = galleryRow(from, page), last = galleryRow(to, page);
  const start = page.items[first], end = page.items[last];
  if (start?.kind !== "message" || end?.kind !== "message" || start.message.topicId !== end.message.topicId) return false;
  if (from.audioKind || to.audioKind) {
    if (from.audioKind !== to.audioKind || first === last) return false;
    const [neighbor] = audioNeighbors(from, page, first, last > first ? 1 : -1);
    return neighbor?.fingerprint === to.fingerprint;
  }
  return !page.items.slice(Math.min(first, last), Math.max(first, last)).some(item => item.kind === "gap");
}

const isGalleryMedia = (kind: string | null | undefined) => kind === "photo" || kind === "video";
export function cachedMediaGallery(original: CachedMediaTarget, page: HistoryPage | null): CachedMediaTarget[] {
  if (!page?.ownerContext || !cachedMediaObserved(original, page, true)) return [];
  const originalIndex = galleryRow(original, page);
  const row = page.items[originalIndex];
  if (row?.kind !== "message") return [];
  const attachment = original.attachmentId === undefined ? row.message.attachment : selectAlbumAttachment(row.message, original.attachmentId);
  if (original.audioKind) {
    return [...audioNeighbors(original, page, originalIndex, -1).reverse(), original, ...audioNeighbors(original, page, originalIndex, 1)];
  }
  if (!isGalleryMedia(attachment?.kind ?? row.message.mediaKind)) return [];
  // Use only the observed run containing the clicked row. A gap requires an
  // explicit History load outside the viewer and cannot connect two runs.
  let first = originalIndex, last = originalIndex;
  while (first > 0 && page.items[first - 1].kind !== "gap") --first;
  while (last + 1 < page.items.length && page.items[last + 1].kind !== "gap") ++last;
  return page.items.slice(first, last + 1).flatMap(item => {
    if (item.kind !== "message" || item.message.topicId !== row.message.topicId) return [];
    const message = item.message;
    const album = albumAttachments(message);
    if (!album.length && !message.attachment && (message.attachmentCount ?? 0) >= 2) return [];
    const members = album.length ? album.map(attachment => ({ attachment, id: attachment.attachmentId }))
      : [{ attachment: message.attachment, id: undefined }];
    return members.flatMap(({ attachment, id }) => {
      if (!isGalleryMedia(attachment?.kind ?? message.mediaKind)) return [];
      const target = cachedMediaTarget(original.thread, message, page.ownerContext, id);
      if (!target) return [];
      // The starting item may have been explicitly revealed. Navigation never
      // supplies revelation authority for any other attachment.
      if (target.fingerprint === original.fingerprint) return [original];
      return attachment?.hasSpoiler ? [] : [target];
    });
  });
}

// Gallery replacements and handoffs need positive acknowledgement. Other consumers
// keep their existing best-effort, one-shot disposal interface.
type SessionClose = {
  (): Promise<void>;
  (confirmed: true): Promise<boolean>;
};

const lanes=new WeakMap<CoreClient,{busy:boolean;listeners:Set<()=>void>}>();
export function cachedMediaWork(client:CoreClient){
  let lane=lanes.get(client);if(!lane){lane={busy:false,listeners:new Set()};lanes.set(client,lane);}const value=lane;
  const changed=()=>value.listeners.forEach(listener=>listener());
  return {busy:()=>value.busy,subscribe(listener:()=>void){value.listeners.add(listener);return()=>{value.listeners.delete(listener);};},
    async closeForHandoff(close: SessionClose, retire: () => void) {
      if (value.busy) return false;
      value.busy = true;
      changed();
      try { retire(); return await close(true); }
      finally { value.busy = false; changed(); }
    },
    async open(target:CachedMediaOpenTarget|CachedMediaPurpose,current:()=>boolean,onDescriptor:(close:SessionClose)=>void,onEmpty?:()=>void,beforeOpen?:()=>Promise<boolean>){
      if(value.busy)throw {code:"conflict"};value.busy=true;value.listeners.forEach(listener=>listener());
      let opened:unknown,resource:unknown,nativeId:string|null=null,closing:Promise<boolean>|null=null;
      function close(confirmed: true): Promise<boolean>;
      function close(): Promise<void>;
      function close(confirmed?: true) {
        closing ??= (async () => {
          if (nativeId === null) return true;
          try { return await client.closeCachedMedia({sessionId:nativeId}) === null; }
          catch { return false; }
        })();
        return confirmed ? closing : closing.then(() => {});
      }
      try{
        if (beforeOpen && (!await beforeOpen() || !current())) return null;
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
          ...(target.attachmentId===undefined?{}:{attachmentId:target.attachmentId}),
          ...(target.galleryFingerprint===undefined?{}:{galleryFingerprint:target.galleryFingerprint})});
        if(isObject(opened)&&cachedMediaToken(opened.sessionId))nativeId=opened.sessionId;
        if(!validCachedMedia(opened)||"purpose" in target&&!validPurposeDescriptor(target,opened))throw {code:"internal"};
        if (!("purpose" in target) && target.historyGeneration !== undefined && opened.historyGeneration !== target.historyGeneration) {
          throw { code: "conflict" };
        }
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
export function cachedMediaView(client:CoreClient,initialTarget:CachedMediaTarget){
  let epoch=0,descriptor:CachedMediaDescriptor|null=null,resource:CachedMediaSource|null=null,closeSession:SessionClose|null=null,notice="",opening=false;
  let retired: SessionClose | null = null, target = initialTarget, navigationBlocked = false, missing = false;
  const listeners=new Set<()=>void>(),work=cachedMediaWork(client),changed=()=>listeners.forEach(listener=>listener());
  // UI boundaries pause/remove src/load BEFORE calling invalidate/decodeFailed.
  // Unadopted late resources have never been attached to a player element.
  function detach() {
    const previous = resource;
    retired = closeSession ?? retired;
    resource = null; descriptor = null; closeSession = null;
    disposeMediaResource(previous);
  }
  function clear(reason=""){++epoch;detach();notice=reason;missing=false;changed();if(retired)void retired();}
  async function load(input: CachedMediaTarget, current: () => boolean, clearPlayer?: () => void, historyGeneration?: string) {
    if (opening || work.busy() || !current() || (clearPlayer ? navigationBlocked : !!descriptor)) return;
    const original=++epoch;opening=true;notice="";missing=false;
    const active=()=>original===epoch&&current();
    if (clearPlayer) { clearPlayer(); detach(); }
    changed();
    // Reserve the shared lane before waiting for the actual Close. A new
    // descriptor is requested only after the previous session acknowledged.
    const beforeOpen = clearPlayer && (async () => {
      if (retired && !await retired(true)) {
        if (active()) {
          notice = "Could not close the previous attachment. Close the viewer and open it again.";
          navigationBlocked = true;
        }
        return false;
      }
      retired = null;
      if (!active()) return false;
      target = input;
      changed();
      return true;
    });
    const request = clearPlayer || historyGeneration !== undefined ? { ...input, galleryFingerprint: input.fingerprint, historyGeneration } : input;
    try{const opened=await work.open(request,active,close=>{closeSession=close;},undefined,beforeOpen);
      if(opened===null)return;
      if(!active()){disposeMediaResource(opened.resource);await opened.close();return;}
      descriptor=opened.descriptor;resource=opened.resource;closeSession=opened.close;
    }catch(cause){
      if(!active())return;retired=closeSession??retired;closeSession=null;
      switch(failureCode(cause)){
        case "not_found":
          missing=historyGeneration===undefined;
          notice=missing?"This attachment is not saved here. Download it explicitly first, then open it again.":"Could not open this saved attachment.";
          break;
        case "conflict":notice="This saved attachment changed or the viewer is busy. Close and open it again.";break;
        case "unsupported":notice="This saved media format, size or platform is unsupported.";break;
        default:notice="Could not open this saved attachment.";
      }
    }finally{opening=false;changed();}
  }
  return {
    snapshot:()=>({target,descriptor,source:resource?.url??null,notice,busy:opening||work.busy(),navigationBlocked,missing}),
    subscribe(listener:()=>void){listeners.add(listener);const stop=work.subscribe(listener);return()=>{listeners.delete(listener);stop();};},
    invalidate:clear,
    closeForHandoff(clearPlayer: () => void) {
      if (opening || !descriptor || !resource || !closeSession) return Promise.resolve(false);
      return work.closeForHandoff(closeSession, () => {
        ++epoch;
        clearPlayer();
        detach();
        changed();
      });
    },
    decodeFailed(){clear("This saved file cannot be displayed or played by this app.");},
    open:(current:()=>boolean)=>load(target,current),
    openDownloaded:(historyGeneration:string,current:()=>boolean)=>load(target,current,undefined,historyGeneration),
    move:(next:CachedMediaTarget,current:()=>boolean,clearPlayer:()=>void)=>load(next,current,clearPlayer),
  };
}
