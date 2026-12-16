import { chatWallpaperMethods, validChatWallpaper, validChatWallpaperParams, validWallpaperTarget, type ChatWallpaperMethod, type WallpaperThread } from "../chatWallpaper";
import { validLocalFolders, validLocalFolderMembership, validLocalFolderPage } from "../localFolders";
import { chatNotificationMethods, validChatNotificationParams, validChatNotificationSound, validChatNotificationView, validNotificationExceptions,
  type ChatNotificationMethod, type SetChatNotificationMode } from "../chatNotifications";
import { fileImportMethods, validFileImportParams, validFileImportReply, validRecordingEnqueue, validRecordingOutcome,
  validScheduledFileRequest, validScheduledFileOutcome, validScheduledAlbumRequest, validScheduledAlbumReceipt,
  validSentAlbumReceipt, type FileImportMethod } from "../fileImport";
import { validChatActivityChange } from "../chatActivity";
import { activityUserId, validLocalActivity } from "../localActivity";
import { validChatPreviewFields } from "../chatPreview";
import { validChatThumbnailDescriptor, validChatThumbnailParams } from "../chatThumbnails";
import { servicePinTarget, validServiceAction } from "../serviceActions";
import { validChannelCommentRequest, validChannelCommentReceipt } from "../channelComments";
import { validConversationRead, validReadScopeToken } from "../conversationRead";
import { downloadDestinationMethods, validDownloadDestination, validDownloadDestinationParams, type DownloadDestinationMethod } from "../downloadDestination";
import { validUnreadAttentionList, validUnreadAttentionParams } from "../unreadAttention";
import { scheduledTime, validTextAcceptance } from "../textSchedule";
import { validForwardBatchRequest, validForwardBatchResult, validForwardReview, validForwardSelectionReviewRequest, type ForwardBatchRequest, type ForwardReviewRequest } from "../messageForward";
import { validPaidReceipt,validPaidReview,paidCount,starAmount,paidToken } from "../paidReactions";
import { isReactionKey } from "../../components/thread/reactions";
import { lockMethods,validLockParams,validLockState } from "../appLock";
import { accountSignOutMethods,validAccountSignOutParams,validAccountSignOutView,validAccountSignOutReceipt,accountSignOutUnknown,invalidateAccountSignOutAuthority,type AccountSignOutMethod } from "../accountSignOut";
import { folderRulesMethods,validFolderRulesParams,validFolderRulesView,validFolderRulesReceipt,folderRulesUnknown,invalidateFolderRulesAuthority,type FolderRulesMethod } from "../folderRules";
import { validPinnedParams,validPinnedView,validPinnedReceipt,pinnedToken,pinnedAccount,pinnedUnknown,invalidatePinnedAuthority } from "../pinnedOrder";
import { chatLeaveMethods,validLeaveParams,validLeaveReview,validLeaveReceipt,leaveUnknown,leaveToken,invalidateLeaveAuthority,type ChatLeaveMethod } from "../chatLeave";
import { ownProfileMethods,validOwnProfileParams,validOwnProfileEdit,validOwnProfileReview,validOwnProfileReceipt,ownProfileUnknown,ownProfileUser,ownProfileToken,type OwnProfileMethod } from "../ownProfile";
import { validProfilePhotoParams,validProfilePhoto,profilePhotoSession } from "../profilePhotos";
import { emojiId, mediaThread, validEmojiDescriptor, validEmojiPack, validEmojiPacks, validEmojiSource } from "../emojiMedia";
import { validGifSearch, validGifSearchPage, validGifSend, validSavedGifDescriptor, validSavedGifSelection, validSavedGifs, validSavedGifsParams } from "../savedGifs";
import { cachedMediaToken, validReactionEffectDescriptor } from "../mediaSource";
import { newerHistoryGeneration,validHistoryGeneration,invalidateClearAuthority,clearHistoryMethods,validClearParams,validClearReceipt,validClearReview,type ClearHistoryMethod } from "../clearHistory";
import { parseUniqueJson } from "./uniqueJson";
import { groupJoinMethods,maxJoinLink,validGroupJoinParams,validGroupJoinReview,validJoinedGroup,validJoinApproval,groupJoinUnknown,decodeGroupJoinRefusal,isGroupJoinRefusal,type GroupJoinMethod } from "../groupJoin";
import { closed,isGroupCreateRefusal,groupCreateMethods,validGroupCreateParams,validGroupCreateChoices,validGroupCreateReview,validCreatedGroup,groupCreateUnknown,decodeGroupCreateRefusal,type GroupCreateMethod } from "../groupCreate";
import { validPhotoUploadFailure,photoUploadMethods,registerPhotoWrapper,validPhotoUploadParams,validPhotoSelection,validPhotoUploadView,validPhotoChunk,type PhotoUploadMethod } from "../groupPhotoUpload";
import { validGroupPhoto,validPhotoParams } from "../groupPhoto";
import { validGroupJoinRequestsPage,validGroupJoinRequest } from "../groupJoinRequests";
import { validGroupMemberAdmin } from "../groupMemberAdmin";
import { validGroupMemberBan } from "../groupMemberBan";
import { validGroupInviteChoices,validGroupMemberInvite } from "../groupMemberInvite";
import {
  matchesRelationshipSave, relationshipMethods, relationshipMutation, sameCategoryIds, validPersonCategories, validRelationshipCategories,
  validRelationshipChats, validRelationshipParams, type RelationshipChats, type RelationshipMethod,
  type SaveRelationshipCategories, type SetPersonCategories,
} from "../relationshipCategories";
import type { CoreChange, CoreClient, CoreFailure, CoreOperations, CoreRequest } from "../index";

export type Request = (request: CoreRequest) => Promise<unknown>;
const reasons: Record<CoreFailure["code"], string> = {
  invalid_request: "The core could not accept this request.",
  not_found: "This item is no longer available.",
  unsupported: "This account does not support that action.",
  conflict: "The item changed. Check its current state and try again.",
  unavailable: "The core is unavailable.",
  internal: "The core could not complete this request.",
};

export function failure(code: CoreFailure["code"]): CoreFailure {
  return { code, message: reasons[code] };
}

export function isObject(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function validCacheUsage(value: unknown): boolean {
  const sizeKeys = ["thumbnailsBytes", "downloadsBytes", "profilePhotosBytes", "totalBytes"] as const;
  const maxBytes = 18446744073709551615n;
  if (!closed(value, [...sizeKeys, "folders", "remaining"])
    || typeof value.remaining !== "number" || !Number.isSafeInteger(value.remaining) || value.remaining < 0
    || !Array.isArray(value.folders)) return false;
  const sizes: bigint[] = [];
  for (const key of sizeKeys) {
    const bytes = value[key];
    if (typeof bytes !== "string" || !/^(0|[1-9]\d{0,19})$/.test(bytes) || BigInt(bytes) > maxBytes) return false;
    sizes.push(BigInt(bytes));
  }
  const indexed = sizes[0] + sizes[1] + sizes[2];
  return sizes[3] >= (indexed > maxBytes ? maxBytes : indexed) && value.folders.every(folder =>
    closed(folder, ["accountId", "name"]) && pinnedAccount(folder.accountId) && typeof folder.name === "string")
    && new Set(value.folders.map(folder => folder.accountId)).size === value.folders.length;
}

export function isChange(value: unknown): value is CoreChange {
  if (isObject(value) && value.kind === "chatActivity") return validChatActivityChange(value);
  if (isObject(value) && value.kind === "localActivityChanged") {
    return closed(value, ["kind", "accountId", "userId"]) && pinnedAccount(value.accountId) && activityUserId(value.userId);
  }
  if (isObject(value) && (value.kind === "accountActivityReset" || value.kind === "accountVoiceCaptureReset")) {
    return closed(value, ["kind", "accountId"]) && pinnedAccount(value.accountId);
  }
  if (isObject(value) && value.kind === "incomingReadTarget") {
    return closed(value, ["kind", "thread", "messageId", "rowKey", "readScopeRevision"]) && mediaThread(value.thread)
      && pinnedAccount(value.messageId) && !value.messageId.startsWith("local:") && emojiId(value.rowKey)
      && validReadScopeToken(value.readScopeRevision);
  }
  if (isObject(value) && value.kind === "composerDraft") return closed(value, ["kind", "accountId", "chatId", "topicId"])
    && pinnedAccount(value.accountId) && pinnedAccount(value.chatId)
    && (value.topicId === null || pinnedAccount(value.topicId));
  if(isObject(value)&&(value.kind==="relationshipCategories"||value.kind==="localFolders"||value.kind==="cacheStorage"))return closed(value,["kind"]);
  if (isObject(value) && (value.kind === "accountSignOutInvalidated" || value.kind === "accountSignOutStarted"))
    return closed(value, ["kind", "accountId"]) && pinnedAccount(value.accountId);
  if(isObject(value)&&value.kind==="folderRulesInvalidated")return closed(value,["kind","accountId"])&&pinnedAccount(value.accountId);
  if(isObject(value)&&value.kind==="pinnedOrderInvalidated")return closed(value,["kind","accountId"])&&pinnedAccount(value.accountId);
  if (isObject(value) && value.kind === "chatWallpaperChanged")
    return closed(value, ["kind", "accountId", "chatId"]) && validWallpaperTarget(value.accountId, value.chatId);
  if (isObject(value) && value.kind === "chatNotificationModeChanged")
    return closed(value, ["kind", "accountId", "chatId"]) && pinnedAccount(value.accountId) && pinnedAccount(value.chatId);
  if(isObject(value)&&value.kind==="chatInvalidated")return closed(value,["kind","accountId","chatId"])&&typeof value.accountId==="string"&&value.accountId.length>0&&new TextEncoder().encode(value.accountId).length<=256&&typeof value.chatId==="string"&&value.chatId.length>0&&new TextEncoder().encode(value.chatId).length<=256;
  if(isObject(value)&&value.kind==="profileInvalidated")return closed(value,["kind","accountId","userId"])&&typeof value.accountId==="string"&&value.accountId.length>0&&new TextEncoder().encode(value.accountId).length<=256&&ownProfileUser(value.userId);
  return isObject(value) && (value.kind === "preferences" || value.kind === "ghostMode" || value.kind === "storageUnavailable" || value.kind === "appLockChanged" || value.kind === "reset" || value.kind === "inventory" ||
    (value.kind === "account" && typeof value.accountId === "string") ||
    (value.kind === "folders" && typeof value.accountId === "string" && value.accountId.length > 0 && new TextEncoder().encode(value.accountId).length <= 256) ||
    ((value.kind === "topics" || value.kind === "historyClear") && typeof value.accountId === "string" && value.accountId.length > 0 && new TextEncoder().encode(value.accountId).length <= 256
      && typeof value.chatId === "string" && value.chatId.length > 0 && new TextEncoder().encode(value.chatId).length <= 256));
}

// This object-returning action is separate from the literal-null setters.
// Preserve exact bytes; validation must never resolve or open a bearer URL.
export function validInviteLink(value:unknown,pluginId?:string):value is string {
  if(typeof value!=="string"||value.length>2048||/\s/.test(value))return false;
  const max=/^https:\/\/max\.ru\/join\/[A-Za-z0-9_-]+$/.test(value);
  const telegram=/^https:\/\/t\.me\/(?:\+|joinchat\/)[A-Za-z0-9_-]+$/.test(value);
  return pluginId===undefined?(telegram||max):pluginId==="max"?max:telegram;
}
export function validInviteResult(value:unknown,pluginId?:string):value is {link:string} {
  return isObject(value)&&Object.keys(value).length===1&&Object.hasOwn(value,"link")&&validInviteLink(value.link,pluginId);
}
// One-person addition has its own decoder; null setters and link objects keep their contracts.
export function validMemberInviteResult(value:unknown):value is {added:boolean} {
  return isObject(value)&&Object.keys(value).length===1&&Object.hasOwn(value,"added")&&typeof value.added==="boolean";
}
export function unpack(reply: unknown, mutation: boolean, nonreplayable = false, invite = false, memberInvite = false, photoUpload = false): unknown {
  if (isObject(reply)) {
    if (reply.ok === true && Object.hasOwn(reply, "value")) {
      if (memberInvite ? !validMemberInviteResult(reply.value) : invite ? !validInviteResult(reply.value) : nonreplayable && reply.value !== null) throw { ...failure("unavailable"), outcomeUnknown: true, retrySafe: false };
      return reply.value;
    }
    if (reply.ok === false && isObject(reply.error)) {
      const code = reply.error.code;
      if (typeof code === "string" && Object.hasOwn(reasons, code)
        && (!Object.hasOwn(reply.error, "outcomeUnknown") || typeof reply.error.outcomeUnknown === "boolean")) {
        throw { ...failure(code as CoreFailure["code"]), ...(reply.error.outcomeUnknown === true ? { outcomeUnknown: true, ...(nonreplayable ? { retrySafe: false } : {}) } : {}),
          ...(photoUpload&&reply.error.retrySafe===false&&reply.error.outcomeUnknown!==true&&validPhotoUploadFailure(reply.error.groupPhotoUpload)?{groupPhotoUpload:{...reply.error.groupPhotoUpload},retrySafe:false}:{}),
          ...(code === "unavailable" && reply.error.reason === "storageUnavailable" ? { reason: "storageUnavailable" } : {}) };
      }
    }
  }
  throw { ...failure("unavailable"), ...(mutation ? { outcomeUnknown: true, ...(nonreplayable ? { retrySafe: false } : {}) } : {}) };
}

const nonreplayableMetadata = new Set<keyof CoreOperations>(["createPoll", "pressBotButton", "joinGroupByLink", "createGroup", "uploadGroupPhoto", "removeGroupPhoto", "setGroupPermissions", "setGroupTitle", "setGroupAbout", "setGroupSlowMode","createChatFolder", "renameChatFolder", "deleteChatFolder", "setChatFolderChats", "setMaxChatFolderRules", "saveLocalFolders", "setLocalFolderMembership"]);
const nonreplayable = (name:keyof CoreOperations)=>name==="markUnreadAttentionRead"||name==="markConversationRead"||name==="sendStagedAlbum"||name==="forwardMessage"||name==="forwardMessageToChats"||name==="setAccountPrivacy"||name==="setAccountTwoFactor"||name==="answerGroupJoinRequest"||name==="setGroupMemberAdmin"||name==="setGroupMemberBan"||name==="inviteGroupMember"||nonreplayableMetadata.has(name)||name==="useGroupInviteLink";
const messageMutations = new Set<keyof CoreOperations>(["markUnreadAttentionRead", "markConversationRead", "forwardMessage", "forwardMessageToChats", "createPoll", "pressBotButton", "joinGroupByLink", "createGroup", "uploadGroupPhoto", "removeGroupPhoto", "answerGroupJoinRequest", "setGroupMemberAdmin", "setGroupMemberBan", "inviteGroupMember", "setGroupPermissions", "useGroupInviteLink", "enqueueText", "editText", "deleteMessages", "pinMessage", "unpinMessage", "votePoll", "closePoll",
  "sendMessagePaidReaction", "startMediaDownload", "startMediaSave", "cancelMediaJob", "setChatFlag", "setChatAutoDelete", "setMessageReactions", "startFileSelection", "cancelFileSelection", "enqueueFile", "sendStagedAlbum",
  "setAccountPrivacy", "setAccountTwoFactor", "setGhostMode", "editScheduledMessage", "deleteScheduledMessage", "sendScheduledMessageNow", "createChatTopic", "editChatTopic", "pinChatTopic", "setUserBlocked", "setContact", "terminateAccountSessions", "setStickerFavorite", "setStickerPackInstalled", "enqueueSticker", "setGroupTitle", "setGroupAbout", "setGroupSlowMode", "createChatFolder", "renameChatFolder", "deleteChatFolder", "setChatFolderChats", "setMaxChatFolderRules", "saveLocalFolders", "setLocalFolderMembership"]);

export function createClient(send: Request, subscribe: CoreClient["subscribe"]): CoreClient {
  const photoWrapperOwner={};
  let transportProjectionEpoch=0;
  let relationshipEpoch=0;
  const accountEpoch=new Map<string,number>();
  const projectionEpoch=new Map<string,number>(),tokens=new Map<string,string>(),forbidden=new Map<string,string>(),cleared=new Set<string>();
  const projectionKey=(thread:{accountId:string;chatId:string})=>JSON.stringify([thread.accountId,thread.chatId]);
  const projectionMethods=new Set<keyof CoreOperations>(["history","sampleHistoryBefore","openCachedMessage","openUnreadAttention","openServicePin","search","listPinnedMessages","searchMedia","openCachedMedia"]);
  // Observe each transport event once before fanout. Some listeners start cached
  // replacement reads synchronously; another subscriber must not fence those
  // fresh reads a second time for the very same reset/clear notification.
  type Observation={listeners:Set<Parameters<CoreClient["subscribe"]>[0]>;ready:ReturnType<CoreClient["subscribe"]>|null};
  let observation:Observation|null=null;
  const observe:CoreClient["subscribe"]=async listener=>{
    const current=observation??={listeners:new Set(),ready:null};current.listeners.add(listener);
    try{
      const stop=await(current.ready??=subscribe(change=>{
        if(observation!==current)return;
        // Reset can replace a lost committed-clear event without disconnecting.
        if(change.kind==="reset")++transportProjectionEpoch;
        if(change.kind==="reset"||change.kind==="relationshipCategories")++relationshipEpoch;
        if(change.kind==="historyClear") {accountEpoch.set(change.accountId,(accountEpoch.get(change.accountId)??0)+1);const key=projectionKey(change);projectionEpoch.set(key,(projectionEpoch.get(key)??0)+1);cleared.add(key);const token=tokens.get(key);if(token)forbidden.set(key,token);}
        current.listeners.forEach(callback=>callback(change));
      }));
      let active=true;
      return()=>{if(!active)return;active=false;current.listeners.delete(listener);if(!current.listeners.size){if(observation===current)observation=null;stop();}};
    }catch(cause){current.listeners.delete(listener);if(observation===current)observation=null;throw cause;}
  };
  const clearReceipts=new Map<string,{thread:Parameters<CoreOperations["reviewClearHistory"]>[0]["thread"];status:"pending"|"acknowledged"|"unknown"}>();
  const maxJoinReviews=new Map<string,string>(),maxJoinOpens=new Map<string,string>();
  function rememberMaxJoin(map:Map<string,string>,token:string,accountId:string){
    if(map.size>=64){const oldest=map.keys().next().value;if(oldest!==undefined)map.delete(oldest);}
    map.set(token,accountId);
  }
  let clearOwner:object,leaveOwner:object,pinnedOwner:object,folderRulesOwner:object,signOutOwner:object;
  const leaveReceipts=new Map<string,{thread:Parameters<CoreOperations["reviewChatLeave"]>[0]["thread"];status:"pending"|"acknowledged"|"unknown"}>();
  const authorityAdmissions=new Set<keyof CoreOperations>(["reviewMessageForward","forwardMessage","forwardMessageToChats","reviewAccountSignOut","signOutAccount","reviewFolderRules","setChatFolderRules","getOwnProfile","getSenderProfile","getMentionProfile","listProfileStories","openProfileStory","lookupUsername","lookupPhone","setUserBlocked","setContact","listAccountSessions","terminateAccountSessions","getAccountPrivacy","setAccountPrivacy","getAccountTwoFactor","setAccountTwoFactor","refreshChatFolders","readFolderManagement","createChatFolder","renameChatFolder","deleteChatFolder","setChatFolderChats","startGroupPhotoSelection","getGroupPhotoSelection","cancelGroupPhotoSelection","discardGroupPhotoSelection","reviewClearHistory","clearHistory","refreshChatFlags","setChatFlag","setChatAutoDelete","readGroupMetadata","setGroupTitle","setGroupAbout","readGroupSlowMode","setGroupSlowMode","readGroupPhoto","removeGroupPhoto","previewGroupPhotoUpload","uploadGroupPhoto","readGroupPermissions","setGroupPermissions","readGroupInviteLink","useGroupInviteLink","readGroupInviteChoices","readGroupMemberInvite","inviteGroupMember","readGroupMemberBan","setGroupMemberBan","readGroupMemberAdmin","setGroupMemberAdmin","readGroupJoinRequests","checkGroupJoinRequest","answerGroupJoinRequest","readGroupCreateChoices","reviewGroupCreate","createGroup","reviewGroupJoin","joinGroupByLink"]);
  authorityAdmissions.add("setMaxChatFolderRules");
  function method<K extends keyof CoreOperations>(name: K) {
    const call=async (params: Parameters<CoreOperations[K]>[0]): Promise<Awaited<ReturnType<CoreOperations[K]>>> => {
      if (downloadDestinationMethods.includes(name as DownloadDestinationMethod)) {
        const method = name as DownloadDestinationMethod;
        const writing = method !== "getDownloadDestination";
        if (!validDownloadDestinationParams(method, params)) throw failure("invalid_request");
        const unavailable = { ...failure("unavailable"), ...(writing ? { outcomeUnknown: true, retrySafe: false } : {}) };
        let reply: unknown;
        try { reply = await send({ method, params: structuredClone(params) } as CoreRequest); }
        catch { throw unavailable; }
        if (!closed(reply, ["ok", "value"]) && !closed(reply, ["ok", "error"])) throw unavailable;
        const value = unpack(reply, writing);
        if (!validDownloadDestination(value)) throw unavailable;
        return structuredClone(value) as Awaited<ReturnType<CoreOperations[K]>>;
      }
      if (name === "sendChannelComment") {
        if (!validChannelCommentRequest(params)) throw { ...failure("invalid_request"), retrySafe: false };
        const input = structuredClone(params);
        const unknown = { ...failure("unavailable"), outcomeUnknown: true, retrySafe: false };
        let reply: unknown;
        try { reply = await send({ method: name, params: input }); }
        catch { throw unknown; }
        if (isObject(reply) && reply.ok === false) {
          const error = reply.error;
          if (!closed(reply, ["ok", "error"]) || !isObject(error) || typeof error.message !== "string"
            || !Object.keys(error).every(key => ["code", "message", "outcomeUnknown", "retrySafe", "reason"].includes(key))
            || (Object.hasOwn(error, "retrySafe") && error.retrySafe !== false)
            || (Object.hasOwn(error, "reason") && error.reason !== "appLocked" && error.reason !== "storageUnavailable")) throw unknown;
        } else if (!closed(reply, ["ok", "value"])) throw unknown;
        let value: unknown;
        try { value = unpack(reply, true); }
        catch (cause) {
          if (isObject(cause)) throw { ...cause, retrySafe: false };
          throw unknown;
        }
        if (!validChannelCommentReceipt(value, input)) throw unknown;
        return structuredClone(value) as Awaited<ReturnType<CoreOperations[K]>>;
      }
      if (name === "enqueueText" && isObject(params) && Object.hasOwn(params, "scheduleAt")) {
        const input = structuredClone(params) as Parameters<CoreOperations["enqueueText"]>[0];
        if (!scheduledTime(input.scheduleAt) || !mediaThread(input.thread) || Object.hasOwn(input, "silent")) {
          throw { ...failure("invalid_request"), retrySafe: false };
        }
        const unknown = { ...failure("unavailable"), outcomeUnknown: true, retrySafe: false };
        let reply: unknown;
        try { reply = await send({ method: name, params: input }); }
        catch { throw unknown; }
        if (!closed(reply, ["ok", "value"]) && !closed(reply, ["ok", "error"])) throw unknown;
        let value: unknown;
        try { value = unpack(reply, true); }
        catch (cause) {
          if (isObject(cause)) throw { ...cause, retrySafe: false };
          throw unknown;
        }
        if (!validTextAcceptance(value, input.thread, input.scheduleAt)) throw unknown;
        return structuredClone(value) as Awaited<ReturnType<CoreOperations[K]>>;
      }
      if (name === "enqueueFile" && isObject(params) && (Object.hasOwn(params, "scheduleAt") || Object.hasOwn(params, "replyTo"))) {
        if (!validScheduledFileRequest(params)) throw { ...failure("invalid_request"), retrySafe: false };
        const input = structuredClone({ ...params });
        const unknown = { ...failure("unavailable"), outcomeUnknown: true, retrySafe: false };
        let reply: unknown;
        try { reply = await send({ method: name, params: input }); }
        catch { throw unknown; }
        if (!closed(reply, ["ok", "value"]) && !closed(reply, ["ok", "error"])) throw unknown;
        let value: unknown;
        try { value = unpack(reply, true); }
        catch (cause) {
          if (isObject(cause)) throw { ...cause, retrySafe: false };
          throw unknown;
        }
        if (!validScheduledFileOutcome(value, input)) throw unknown;
        return structuredClone(value) as Awaited<ReturnType<CoreOperations[K]>>;
      }
      if (name === "sendStagedAlbum") {
        const album = params as Parameters<CoreOperations["sendStagedAlbum"]>[0];
        const scheduled = isObject(album) && Object.hasOwn(album, "scheduleAt");
        const reviewed = scheduled && validScheduledAlbumRequest(album) ? structuredClone(album) : null;
        if (scheduled && reviewed === null) throw { ...failure("invalid_request"), retrySafe: false };
        const input = reviewed ?? album;
        const unknown = { ...failure("unavailable"), outcomeUnknown: true, retrySafe: false };
        let reply: unknown;
        try { reply = await send({ method: name, params: input }); }
        catch { throw unknown; }
        if (scheduled && !closed(reply, ["ok", "value"]) && !closed(reply, ["ok", "error"])) throw unknown;
        let value: unknown;
        try { value = unpack(reply, true); }
        catch (cause) {
          if (isObject(cause)) throw { ...cause, retrySafe: false };
          throw unknown;
        }
        if (!(reviewed ? validScheduledAlbumReceipt(value, reviewed) : validSentAlbumReceipt(value))) throw unknown;
        return structuredClone(value) as Awaited<ReturnType<CoreOperations[K]>>;
      }
      if (name === "enqueueVoice" || name === "enqueueVideoNote") {
        if (!validRecordingEnqueue(params)) throw { ...failure("invalid_request"), retrySafe: false };
        const input = structuredClone(params);
        const unknown = { ...failure("unavailable"), outcomeUnknown: true, retrySafe: false };
        let reply: unknown;
        try { reply = await send({ method: name, params: input }); }
        catch { throw unknown; }
        let value: unknown;
        try { value = unpack(reply, true); }
        catch (cause) {
          if (isObject(cause)) throw { ...cause, retrySafe: false };
          throw unknown;
        }
        if (!closed(reply, ["ok", "value"]) || !validRecordingOutcome(value, input, name === "enqueueVoice" ? "voice" : "video_note")) throw unknown;
        return structuredClone(value) as Awaited<ReturnType<CoreOperations[K]>>;
      }
      if (fileImportMethods.includes(name as FileImportMethod)) {
        const method = name as FileImportMethod;
        if (!validFileImportParams(method, params)) throw { ...failure("invalid_request"), retrySafe: false };
        const input = structuredClone(params);
        const unknown = { ...failure("unavailable"), outcomeUnknown: true, retrySafe: false };
        let reply: unknown;
        try { reply = await send({ method, params: input } as CoreRequest); }
        catch { throw unknown; }
        let value: unknown;
        try { value = unpack(reply, true); }
        catch (cause) {
          if (isObject(cause)) throw { ...cause, retrySafe: false };
          throw unknown;
        }
        if (!closed(reply, ["ok", "value"]) || !validFileImportReply(method, value, input)) throw unknown;
        return structuredClone(value) as Awaited<ReturnType<CoreOperations[K]>>;
      }
      if (name === "reviewMessageForward") {
        const input: unknown = params;
        if (isObject(input) && Object.hasOwn(input, "additionalSources")) {
          if (!validForwardSelectionReviewRequest(input)) throw failure("invalid_request");
          params = structuredClone<ForwardReviewRequest>(input) as typeof params;
        }
      }
      if (name === "forwardMessageToChats") {
        if (!validForwardBatchRequest(params)) throw failure("invalid_request");
        params = structuredClone(params);
      }
      if (name === "enqueueText") {
        const input: unknown = params;
        if (isObject(input) && Object.hasOwn(input, "silent")) {
          if (input.silent !== true) throw failure("invalid_request");
          params = structuredClone(params);
        }
      }
      if (name === "markConversationRead") {
        if (!validConversationRead(params)) throw failure("invalid_request");
        params = structuredClone(params);
      }
      if (name === "openServicePin") {
        const input: unknown = params;
        if (!closed(input, ["thread", "selection", "historyGeneration", "targetMessageId", "limit"])
          || !validConversationRead({ thread: input.thread, selection: input.selection })
          || !validHistoryGeneration(input.historyGeneration) || !servicePinTarget(input.targetMessageId)
          || typeof input.limit !== "number"
          || !Number.isInteger(input.limit) || input.limit < 1 || input.limit > 100) throw failure("invalid_request");
        params = structuredClone(params);
      }
      if (name === "listUnreadAttention" || name === "openUnreadAttention" || name === "markUnreadAttentionRead") {
        if (!validUnreadAttentionParams(name, params)) throw failure("invalid_request");
        params = structuredClone(params);
      }
      if (relationshipMethods.includes(name as RelationshipMethod)) {
        const method = name as RelationshipMethod;
        if (!validRelationshipParams(method, params)) throw failure("invalid_request");
        const input = structuredClone(params);
        const mutation = relationshipMutation(method);
        const admittedRelationships = relationshipEpoch;
        const account = method === "listRelationshipChats" ? (input as RelationshipChats).accountId : null;
        const admittedAccount = account === null ? 0 : accountEpoch.get(account) ?? 0;
        const unavailable = () => ({ ...failure("unavailable"), ...(mutation ? { outcomeUnknown: true, retrySafe: false as const } : {}) });
        let reply: unknown;
        try { reply = await send({ method, params: input } as CoreRequest); }
        catch { throw unavailable(); }
        const value = unpack(reply, mutation);
        if (!mutation && admittedRelationships !== relationshipEpoch
          || account !== null && admittedAccount !== (accountEpoch.get(account) ?? 0)) throw failure("conflict");
        let valid: boolean;
        if (method === "listRelationshipChats") valid = validRelationshipChats(value, input as RelationshipChats);
        else if (method === "listPersonCategories" || method === "setPersonCategories") {
          valid = validPersonCategories(value) && (method === "listPersonCategories"
            || sameCategoryIds(value.categoryIds, (input as SetPersonCategories).categoryIds));
        } else valid = validRelationshipCategories(value) && (method === "listRelationshipCategories"
          || matchesRelationshipSave(value, input as SaveRelationshipCategories));
        if (!valid) throw unavailable();
        return value as Awaited<ReturnType<CoreOperations[K]>>;
      }
      if (chatWallpaperMethods.includes(name as ChatWallpaperMethod)) {
        const method = name as ChatWallpaperMethod;
        if (!validChatWallpaperParams(method, params)) throw failure("invalid_request");
        const input = structuredClone(params);
        const mutation = method !== "getChatWallpaper";
        const unknown = () => ({ ...failure("unavailable"), ...(mutation ? { outcomeUnknown: true, retrySafe: false as const } : {}) });
        let reply: unknown;
        try { reply = await send({ method, params: input } as CoreRequest); }
        catch { throw unknown(); }
        let value: unknown;
        try { value = unpack(reply, mutation); }
        catch (cause) {
          if (mutation && isObject(cause) && cause.outcomeUnknown === true) throw { ...cause, retrySafe: false };
          throw cause;
        }
        if (!closed(reply, ["ok", "value"])) throw unknown();
        if (method === "chooseChatWallpaper" && value === null) return value as Awaited<ReturnType<CoreOperations[K]>>;
        const requested = input as { thread: WallpaperThread; preset?: unknown };
        if (!validChatWallpaper(value, requested.thread)
          || method === "setChatWallpaper" && (value.preset !== requested.preset || value.image !== null)
          || method === "chooseChatWallpaper" && value.image === null) throw unknown();
        return value as Awaited<ReturnType<CoreOperations[K]>>;
      }
      if (chatNotificationMethods.includes(name as ChatNotificationMethod)) {
        const method = name as ChatNotificationMethod;
        if (!validChatNotificationParams(method, params)) throw failure("invalid_request");
        const input = structuredClone(params);
        const chooseSound = method === "chooseChatNotificationSound";
        const resetSound = method === "resetChatNotificationSound";
        const mutation = method === "setChatNotificationMode" || chooseSound || resetSound;
        const unavailable = () => ({ ...failure("unavailable"), ...(mutation ? { outcomeUnknown: true, retrySafe: false as const } : {}) });
        let reply: unknown;
        try { reply = await send({ method, params: input } as CoreRequest); }
        catch { throw unavailable(); }
        let value: unknown;
        try { value = unpack(reply, mutation); }
        catch (cause) {
          if (mutation && isObject(cause) && cause.outcomeUnknown === true) throw { ...cause, retrySafe: false };
          throw cause;
        }
        const thread = (input as SetChatNotificationMode).thread;
        let valid: boolean;
        if (method === "listChatNotificationExceptions") valid = validNotificationExceptions(value);
        else if (method === "getChatNotificationSound" || chooseSound || resetSound) {
          valid = chooseSound && value === null || validChatNotificationSound(value, thread)
            && (!chooseSound || value.customSound) && (!resetSound || !value.customSound);
        } else {
          valid = validChatNotificationView(value, thread, method === "setChatNotificationMode" ? input as SetChatNotificationMode : undefined);
        }
        if (!valid) throw unavailable();
        return value as Awaited<ReturnType<CoreOperations[K]>>;
      }
      if(lockMethods.has(name)) {
        if(!validLockParams(name,params))throw failure("invalid_request");
        const input={...params};
        try {
          const reply:unknown=await send({method:name,params:input} as CoreRequest);
          if(!isObject(reply)||reply.ok!==true||!validLockState(reply.value))throw failure("unavailable");
          return reply.value as Awaited<ReturnType<CoreOperations[K]>>;
        } catch {
          throw failure("unavailable");
        } finally {
          // No receipt, retry cache, diagnostic or persistent store retains secrets.
          if("passcode" in input)input.passcode="";
          if("existingPasscode" in input)input.existingPasscode="";
        }
      }
      const admissionParams:unknown=params;
      if(authorityAdmissions.has(name)||name==="reviewPinnedOrder"||name==="reorderPinnedChats"||name==="openProfilePhoto"||name==="listCommonChats"||name==="listBlockedUsers"||name==="listChatMembers"||name==="reviewChatLeave"||name==="leaveChat"||ownProfileMethods.includes(name)&&name!=="ownProfileUpdateStatus"&&name!=="discardOwnProfileUpdate"||name==="saveSettings"||name==="getAuthStep"||name==="beginAuth"||name==="submitAuth"||name==="cancelAuth"||name==="history"&&isObject(admissionParams)&&isObject(admissionParams.window)&&admissionParams.window.kind==="refresh"){
        const account=isObject(admissionParams)?isObject(admissionParams.thread)?admissionParams.thread.accountId:admissionParams.accountId:null;
        invalidateAccountSignOutAuthority(signOutOwner,typeof account==="string"?account:null,name);
      }

      if(authorityAdmissions.has(name)||name==="openProfilePhoto"||name==="reviewPinnedOrder"||name==="reorderPinnedChats"||name==="listCommonChats"||name==="listBlockedUsers"||name==="listChatMembers"||name==="reviewChatLeave"||name==="leaveChat"||ownProfileMethods.includes(name)&&name!=="ownProfileUpdateStatus"&&name!=="discardOwnProfileUpdate"||name==="history"&&isObject(admissionParams)&&isObject(admissionParams.window)&&admissionParams.window.kind==="refresh"){
        const account=isObject(admissionParams)?isObject(admissionParams.thread)?admissionParams.thread.accountId:admissionParams.accountId:null;
        invalidateFolderRulesAuthority(folderRulesOwner,typeof account==="string"?account:null,name);
      }

      if(authorityAdmissions.has(name)||name==="openProfilePhoto"||name==="listCommonChats"||name==="listBlockedUsers"||name==="listChatMembers"||name==="reviewChatLeave"||name==="leaveChat"||ownProfileMethods.includes(name)&&name!=="ownProfileUpdateStatus"&&name!=="discardOwnProfileUpdate"||name==="history"&&isObject(admissionParams)&&isObject(admissionParams.window)&&admissionParams.window.kind==="refresh"){
        const account=isObject(admissionParams)?isObject(admissionParams.thread)?admissionParams.thread.accountId:admissionParams.accountId:null;
        invalidatePinnedAuthority(pinnedOwner,typeof account==="string"?account:null,name);
      }
      if(name==="reviewChatLeave"||name==="leaveChat"){const account=isObject(admissionParams)&&isObject(admissionParams.thread)?admissionParams.thread.accountId:null;invalidateClearAuthority(clearOwner,typeof account==="string"?account:null);}
      if(authorityAdmissions.has(name)||name==="reviewPinnedOrder"||name==="reorderPinnedChats"||name==="listCommonChats"||name==="listBlockedUsers"||name==="listChatMembers"||ownProfileMethods.includes(name)&&name!=="ownProfileUpdateStatus"&&name!=="discardOwnProfileUpdate"||name==="reviewChatLeave"||name==="leaveChat"||name==="history"&&isObject(admissionParams)&&isObject(admissionParams.window)&&admissionParams.window.kind==="refresh"){
        const account=isObject(admissionParams)?isObject(admissionParams.thread)?admissionParams.thread.accountId:admissionParams.accountId:null;
        invalidateLeaveAuthority(leaveOwner,typeof account==="string"?account:null);
      }
      if(accountSignOutMethods.includes(name as AccountSignOutMethod)){
        const operation=name as AccountSignOutMethod,mutation=operation==="signOutAccount";
        if(operation==="reviewAccountSignOut"||mutation){const account=isObject(admissionParams)?admissionParams.accountId:null;invalidateClearAuthority(clearOwner,typeof account==="string"?account:null);}
        let snapshot:unknown;
        try{snapshot=structuredClone(params);}catch{throw {...failure("invalid_request"),retrySafe:false};}
        if(!validAccountSignOutParams(operation,snapshot))throw {...failure("invalid_request"),retrySafe:false};
        const input=snapshot as {accountId?:string;context?:string;attempt?:string};let reply:unknown;
        try{reply=await send({method:name,params:structuredClone(input)} as CoreRequest);
          if(typeof reply==="string"){if(new TextEncoder().encode(reply).length>132*1024)throw Error();reply=parseUniqueJson(reply);}
        }catch{throw mutation?accountSignOutUnknown():failure("unavailable");}
        if(closed(reply,["ok","error"])&&reply.ok===false&&isObject(reply.error)&&typeof reply.error.code==="string"&&Object.hasOwn(reasons,reply.error.code)){
          const code=reply.error.code as CoreFailure["code"];
          if(mutation&&(reply.error.outcomeUnknown===true||Object.hasOwn(reply.error,"outcomeUnknown")&&typeof reply.error.outcomeUnknown!=="boolean"||Object.hasOwn(reply.error,"retrySafe")&&reply.error.retrySafe!==false||!["invalid_request","conflict","unsupported","not_found"].includes(code)))throw accountSignOutUnknown();
          throw {...failure(code),retrySafe:false};
        }
        if(!closed(reply,["ok","value"])||reply.ok!==true)throw mutation?accountSignOutUnknown():failure("unavailable");
        const value=reply.value,valid=operation==="reviewAccountSignOut"?validAccountSignOutView(value,input.accountId!):operation==="discardAccountSignOut"?value===null:validAccountSignOutReceipt(value,input.accountId,input.attempt);
        if(!valid){if(operation==="reviewAccountSignOut"&&isObject(value)&&pinnedToken(value.context))try{await send({method:"discardAccountSignOut",params:{accountId:input.accountId!,context:value.context}});}catch{/* Only the exact unused context is cleaned. */}throw mutation?accountSignOutUnknown():failure("unavailable");}
        return structuredClone(value) as Awaited<ReturnType<CoreOperations[K]>>;
      }
      if(folderRulesMethods.includes(name as FolderRulesMethod)){
        const operation=name as FolderRulesMethod,mutation=operation==="setChatFolderRules";
        if(operation==="reviewFolderRules"||mutation){const account=isObject(admissionParams)?admissionParams.accountId:null;invalidateClearAuthority(clearOwner,typeof account==="string"?account:null);}
        if(!validFolderRulesParams(operation,params))throw {...failure("invalid_request"),retrySafe:false};
        const input=structuredClone(params) as {accountId?:string;folderId?:string;context?:string;attempt?:string};let reply:unknown;
        try{reply=await send({method:name,params:structuredClone(params)} as CoreRequest);
          if(typeof reply==="string"){if(new TextEncoder().encode(reply).length>132*1024)throw Error();reply=parseUniqueJson(reply);}
        }catch{throw mutation?folderRulesUnknown():failure("unavailable");}
        if(closed(reply,["ok","error"])&&reply.ok===false&&isObject(reply.error)&&typeof reply.error.code==="string"&&Object.hasOwn(reasons,reply.error.code)){
          const code=reply.error.code as CoreFailure["code"];
          if(mutation&&(reply.error.outcomeUnknown===true||!["invalid_request","conflict","unsupported","not_found"].includes(code)))throw folderRulesUnknown();
          throw {...failure(code),retrySafe:false};
        }
        if(!closed(reply,["ok","value"])||reply.ok!==true)throw mutation?folderRulesUnknown():failure("unavailable");
        const value=reply.value,valid=operation==="reviewFolderRules"?validFolderRulesView(value,input.accountId!,input.folderId!):operation==="discardFolderRules"?value===null:validFolderRulesReceipt(value,input.accountId,input.attempt);
        if(!valid){if(operation==="reviewFolderRules"&&isObject(value)&&pinnedToken(value.context))try{await send({method:"discardFolderRules",params:{accountId:input.accountId!,context:value.context}});}catch{/* Only the exact unused context is cleaned. */}throw mutation?folderRulesUnknown():failure("unavailable");}
        return structuredClone(value) as Awaited<ReturnType<CoreOperations[K]>>;
      }
      if(name==="reviewPinnedOrder"||name==="discardPinnedOrder"||name==="reorderPinnedChats"||name==="pinnedOrderStatus"){
        const mutation=name==="reorderPinnedChats";
        if(name==="reviewPinnedOrder"||mutation){
          const account=isObject(admissionParams)?admissionParams.accountId:null;
          invalidatePinnedAuthority(pinnedOwner,typeof account==="string"?account:null,name);
          invalidateClearAuthority(clearOwner,typeof account==="string"?account:null);
        }
        if(!validPinnedParams(name,params))throw {...failure("invalid_request"),retrySafe:false};
        const input:unknown=structuredClone(params);let reply:unknown;
        try{reply=await send({method:name,params:structuredClone(params)} as CoreRequest);
          if(typeof reply==="string"){if(new TextEncoder().encode(reply).length>132*1024)throw Error();reply=parseUniqueJson(reply);}
        }catch{throw mutation?pinnedUnknown():failure("unavailable");}
        if(closed(reply,["ok","error"])&&reply.ok===false&&isObject(reply.error)&&typeof reply.error.code==="string"&&Object.hasOwn(reasons,reply.error.code)){
          const code=reply.error.code as CoreFailure["code"];
          if(mutation&&(reply.error.outcomeUnknown===true||!["invalid_request","conflict","unsupported","not_found"].includes(code)))throw pinnedUnknown();
          throw {...failure(code),retrySafe:false};
        }
        if(!closed(reply,["ok","value"])||reply.ok!==true||!isObject(input))throw mutation?pinnedUnknown():failure("unavailable");
        const value=reply.value;
        const valid=name==="reviewPinnedOrder"?typeof input.accountId==="string"&&validPinnedView(value,input.accountId):name==="discardPinnedOrder"?value===null:validPinnedReceipt(value,typeof input.accountId==="string"?input.accountId:undefined,typeof input.attempt==="string"?input.attempt:undefined);
        if(!valid){if(name==="reviewPinnedOrder"&&isObject(value)&&pinnedToken(value.context)&&typeof input.accountId==="string")try{await send({method:"discardPinnedOrder",params:{accountId:input.accountId,context:value.context}});}catch{/* Exact unused context only. */}throw mutation?pinnedUnknown():failure("unavailable");}
        return structuredClone(value) as Awaited<ReturnType<CoreOperations[K]>>;
      }
      if(chatLeaveMethods.includes(name as ChatLeaveMethod)){
        const operation=name as ChatLeaveMethod,mutation=operation==="leaveChat";
        if(!validLeaveParams(operation,params))throw {...failure("invalid_request"),retrySafe:false};
        const input=structuredClone(params) as {thread?:Parameters<CoreOperations["reviewChatLeave"]>[0]["thread"];context?:string;attempt?:string};
        if(operation==="chatLeaveStatus"&&!leaveReceipts.has(input.attempt!))throw {...failure("not_found"),retrySafe:false};
        if(mutation&&leaveReceipts.size>=64){const settled=[...leaveReceipts].find(([,receipt])=>receipt.status==="acknowledged");if(!settled)throw {...failure("conflict"),retrySafe:false};leaveReceipts.delete(settled[0]);}
        let reply:unknown;
        try{reply=await send({method:name,params:input} as CoreRequest);if(typeof reply==="string"){if(new TextEncoder().encode(reply).length>132*1024)throw Error();reply=parseUniqueJson(reply);}}
        catch{throw mutation?leaveUnknown():failure("unavailable");}
        if(closed(reply,["ok","error"])&&reply.ok===false&&isObject(reply.error)&&typeof reply.error.code==="string"&&Object.hasOwn(reasons,reply.error.code)){
          const code=reply.error.code as CoreFailure["code"];
          if(mutation&&(reply.error.outcomeUnknown===true||!["invalid_request","conflict","unsupported","not_found"].includes(code)))throw leaveUnknown();
          throw {...failure(code),retrySafe:false};
        }
        if(!closed(reply,["ok","value"])||reply.ok!==true)throw mutation?leaveUnknown():failure("unavailable");
        const valid=operation==="reviewChatLeave"?validLeaveReview(reply.value,input.thread!):operation==="discardChatLeave"?reply.value===null:validLeaveReceipt(reply.value,input.thread,input.attempt);
        if(!valid){if(operation==="reviewChatLeave"&&isObject(reply.value)&&leaveToken(reply.value.context))try{await send({method:"discardChatLeave",params:{thread:input.thread!,context:reply.value.context}});}catch{/* Only the issued exact context is cleaned. */}throw mutation?leaveUnknown():failure("unavailable");}
        if(operation==="leaveChat"||operation==="chatLeaveStatus"){
          const result=reply.value as Awaited<ReturnType<CoreOperations["leaveChat"]>>,previous=leaveReceipts.get(result.attempt);
          if(mutation&&previous||previous&&(previous.thread.accountId!==result.thread.accountId||previous.thread.chatId!==result.thread.chatId||previous.status!=="pending"&&previous.status!==result.status))throw mutation?leaveUnknown():failure("unavailable");
          leaveReceipts.set(result.attempt,{thread:{...result.thread},status:result.status});
        }
        return structuredClone(reply.value) as Awaited<ReturnType<CoreOperations[K]>>;
      }
      if(ownProfileMethods.includes(name)){
        const ownName=name as OwnProfileMethod,mutation=ownName==="updateOwnProfile";
        if(!validOwnProfileParams(ownName,params))throw {...failure("invalid_request"),retrySafe:false};
        const input=structuredClone(params) as {accountId?:string;attempt?:string;context?:string};let reply:unknown;
        try{reply=await send({method:name,params:input} as CoreRequest);
          if(typeof reply==="string"){if(new TextEncoder().encode(reply).length>131072)throw Error();reply=parseUniqueJson(reply);}
        }catch{throw mutation?ownProfileUnknown():failure("unavailable");}
        if(closed(reply,["ok","error"])&&reply.ok===false&&isObject(reply.error)&&typeof reply.error.code==="string"&&Object.hasOwn(reasons,reply.error.code)){
          const code=reply.error.code as CoreFailure["code"];
          if(mutation&&(reply.error.outcomeUnknown===true||!["invalid_request","conflict","unsupported","not_found"].includes(code)))throw ownProfileUnknown();
          throw {...failure(code),retrySafe:false};
        }
        if(!closed(reply,["ok","value"])||reply.ok!==true)throw mutation?ownProfileUnknown():failure("unavailable");
        const value=reply.value;
        const valid=ownName==="readOwnProfileEdit"?validOwnProfileEdit(value,input.accountId!)
          :ownName==="reviewOwnProfileUpdate"?validOwnProfileReview(value,input.accountId!)
          :ownName==="discardOwnProfileUpdate"?value===null:validOwnProfileReceipt(value,input.accountId,undefined,input.attempt);
        if(!valid){
          if((ownName==="readOwnProfileEdit"||ownName==="reviewOwnProfileUpdate")&&isObject(value)&&ownProfileToken(value.context))try{await send({method:"discardOwnProfileUpdate",params:{accountId:input.accountId!,context:value.context}});}catch{/* Only the issued opaque context can be discarded. */}
          throw mutation?ownProfileUnknown():failure("unavailable");
        }
        return structuredClone(value) as Awaited<ReturnType<CoreOperations[K]>>;
      }
      if (name === "exportChat") {
        const input = admissionParams;
        if (!closed(input, ["thread", "format"]) || !mediaThread(input.thread)
          || input.thread.chatId.startsWith("local:") || (input.format !== "html" && input.format !== "json"))
          throw failure("invalid_request");
        const unknown = {...failure("unavailable"), outcomeUnknown:true, retrySafe:false};
        let reply: unknown;
        try {
          reply = await send({method:"exportChat", params:structuredClone(input)} as CoreRequest);
          if (typeof reply === "string") {
            if (new TextEncoder().encode(reply).length > 4096) throw Error();
            reply = parseUniqueJson(reply);
          }
        } catch { throw unknown; }
        let value: unknown;
        try { value = unpack(reply, true); }
        catch (error) {
          if (isObject(error) && error.outcomeUnknown === true) throw unknown;
          throw error;
        }
        if (!closed(reply, ["ok", "value"]) || !closed(value, ["status", "messageCount"])
          || !(value.status === "cancelled" && value.messageCount === null
            || value.status === "saved" && typeof value.messageCount === "number" && Number.isInteger(value.messageCount)
            && value.messageCount >= 0 && value.messageCount <= 250000)) throw unknown;
        return structuredClone(value) as Awaited<ReturnType<CoreOperations[K]>>;
      }
      if (name === "listThreadGifs" || name === "searchGifs" || name === "sendGif"
        || name === "listEmojiPacks" || name === "openEmojiPack" || name === "openEmojiMedia") {
        const input: Record<string, unknown> = isObject(params) ? params : {};
        const valid = name === "listThreadGifs" ? closed(input, ["thread"]) && mediaThread(input.thread)
          : name === "searchGifs" ? validGifSearch(params)
          : name === "sendGif" ? validGifSend(params)
          : name === "listEmojiPacks" ? validSavedGifsParams(params)
          : name === "openEmojiPack" ? closed(input, ["accountId", "context", "packId"]) && pinnedAccount(input.accountId)
            && cachedMediaToken(input.context) && cachedMediaToken(input.packId)
          : closed(input, ["accountId", "source"]) && pinnedAccount(input.accountId) && validEmojiSource(input.source, input.accountId);
        if (!valid) throw failure("invalid_request");

        const sending = name === "sendGif";
        const unknown = {...failure("unavailable"), outcomeUnknown:true, retrySafe:false};
        let reply: unknown;
        try {
          reply = await send({method:name, params:structuredClone(params)} as CoreRequest);
          if (typeof reply === "string") {
            if (new TextEncoder().encode(reply).length > 192 * 1024) throw Error();
            reply = parseUniqueJson(reply);
          }
        } catch { throw sending ? unknown : failure("unavailable"); }

        let value: unknown;
        try { value = unpack(reply, sending); }
        catch (error) {
          if (sending && isObject(error) && error.outcomeUnknown === true) throw unknown;
          throw error;
        }
        const descriptor = name === "openEmojiMedia";
        const validValue = name === "listThreadGifs" ? validSavedGifs(value)
          : name === "searchGifs" ? validGifSearchPage(value)
          : name === "sendGif" ? closed(value, ["messageId"]) && emojiId(value.messageId)
          : name === "listEmojiPacks" ? validEmojiPacks(value)
          : name === "openEmojiPack" ? validEmojiPack(value, input.packId)
          : validEmojiDescriptor(value, isObject(input.source) && input.source.kind === "animated");
        if (!closed(reply, ["ok", "value"]) || !validValue) {
          if (descriptor && isObject(value) && cachedMediaToken(value.sessionId)) {
            try { await send({method:"closeCachedMedia",params:{sessionId:value.sessionId}}); }
            catch { /* The original native session expires independently. */ }
          }
          throw sending ? unknown : failure("unavailable");
        }
        return structuredClone(value) as Awaited<ReturnType<CoreOperations[K]>>;
      }
      if (name === "openChatThumbnail") {
        if (!validChatThumbnailParams(params)) throw failure("invalid_request");
        const input = structuredClone(params);
        const admittedTransport = transportProjectionEpoch;
        const chat = projectionKey(input.thread);
        const admittedChat = projectionEpoch.get(chat) ?? 0;
        let reply: unknown;
        try {
          reply = await send({ method: name, params: input });
          if (typeof reply === "string") {
            if (new TextEncoder().encode(reply).length > 16384) throw Error();
            reply = parseUniqueJson(reply);
          }
        } catch { throw failure("unavailable"); }
        const value = unpack(reply, false);
        const valid = closed(reply, ["ok", "value"]) && (value === null || validChatThumbnailDescriptor(value));
        const latest = admittedTransport === transportProjectionEpoch && admittedChat === (projectionEpoch.get(chat) ?? 0);
        if (!valid || !latest) {
          if (isObject(value) && cachedMediaToken(value.sessionId)) {
            try { await send({ method: "closeCachedMedia", params: { sessionId: value.sessionId } }); }
            catch { /* The original native session expires independently. */ }
          }
          throw failure(valid ? "conflict" : "unavailable");
        }
        return structuredClone(value) as Awaited<ReturnType<CoreOperations[K]>>;
      }
      if (name === "listSavedGifs" || name === "openSavedGif") {
        const mode = name === "openSavedGif" && validSavedGifSelection(params) ? params.mode : null;
        if (name === "openSavedGif" ? !mode : !validSavedGifsParams(params)) throw failure("invalid_request");
        let reply: unknown;
        try {
          reply = await send({method: name, params: structuredClone(params)} as CoreRequest);
          if (typeof reply === "string") {
            if (new TextEncoder().encode(reply).length > 16384) throw Error();
            reply = parseUniqueJson(reply);
          }
        } catch { throw failure("unavailable"); }
        const value = unpack(reply, false);
        const valid = mode ? validSavedGifDescriptor(value, mode) : validSavedGifs(value);
        if (!closed(reply, ["ok", "value"]) || !valid) {
          if (mode && isObject(value) && cachedMediaToken(value.sessionId)) {
            try { await send({method: "closeCachedMedia", params: {sessionId: value.sessionId}}); }
            catch { /* Native expiry still bounds the session. */ }
          }
          throw failure("unavailable");
        }
        return structuredClone(value) as Awaited<ReturnType<CoreOperations[K]>>;
      }
      if(name==="openProfilePhoto"){
        if(!validProfilePhotoParams(params))throw failure("invalid_request");
        invalidateClearAuthority(clearOwner,params.accountId);
        const input=Object.freeze({accountId:params.accountId,photoContext:params.photoContext});let reply:unknown;
        try{reply=await send({method:name,params:input} as CoreRequest);
          if(typeof reply==="string"){if(new TextEncoder().encode(reply).length>16384)throw Error();reply=parseUniqueJson(reply);}
        }catch{throw failure("unavailable");}
        const value=unpack(reply,false);
        if(!closed(reply,["ok","value"])||!validProfilePhoto(value,input.accountId)){
          const token=profilePhotoSession(value);
          if(token)try{await send({method:"closeCachedMedia",params:{sessionId:token}});}catch{/* Native revocation still bounds the session. */}
          throw failure("unavailable");
        }
        return structuredClone(value) as Awaited<ReturnType<CoreOperations[K]>>;
      }
      const authorityParams:unknown=params;
      if(authorityAdmissions.has(name)||name==="reviewPinnedOrder"||name==="reorderPinnedChats"||name==="history"&&isObject(authorityParams)&&isObject(authorityParams.window)&&authorityParams.window.kind==="refresh"){
        const account=isObject(authorityParams)?isObject(authorityParams.thread)?authorityParams.thread.accountId:authorityParams.accountId:null;
        invalidateClearAuthority(clearOwner,typeof account==="string"?account:null);
      }
      if(clearHistoryMethods.includes(name as ClearHistoryMethod)){
        if(!validClearParams(name as ClearHistoryMethod,params))throw {...failure("invalid_request"),retrySafe:false};
        const input=structuredClone(params) as {thread?:Parameters<CoreOperations["reviewClearHistory"]>[0]["thread"];context?:string;attempt?:string};
        if(name==="clearHistory"&&clearReceipts.size>=64){const settled=[...clearReceipts].find(([,receipt])=>receipt.status==="acknowledged");if(!settled)throw {...failure("conflict"),retrySafe:false};clearReceipts.delete(settled[0]);}
        if(name==="clearHistoryStatus"&&!clearReceipts.has(input.attempt!))throw {...failure("not_found"),retrySafe:false};
        let reply:unknown;
        try{reply=await send({method:name,params:input} as CoreRequest);if(typeof reply==="string"){if(new TextEncoder().encode(reply).length>128*1024)throw Error();reply=parseUniqueJson(reply);}}catch{throw {...failure("unavailable"),...(name==="clearHistory"?{outcomeUnknown:true}:{}),retrySafe:false};}
        if(!closed(reply,["ok","value"])||reply.ok!==true){
          if(closed(reply,["ok","error"])&&reply.ok===false&&isObject(reply.error)&&typeof reply.error.code==="string"&&Object.hasOwn(reasons,reply.error.code))throw {...failure(reply.error.code as CoreFailure["code"]),...(reply.error.outcomeUnknown===true?{outcomeUnknown:true}:{}),retrySafe:false};
          throw {...failure("unavailable"),...(name==="clearHistory"?{outcomeUnknown:true}:{}),retrySafe:false};
        }
        if(name==="reviewClearHistory"?!validClearReview(reply.value,input.thread!):!validClearReceipt(reply.value,input.thread,input.attempt))throw {...failure("unavailable"),...(name==="clearHistory"?{outcomeUnknown:true}:{}),retrySafe:false};
        if(name!=="reviewClearHistory"){
          const result=reply.value as Awaited<ReturnType<CoreOperations["clearHistory"]>>,previous=clearReceipts.get(result.attempt);
          if(name==="clearHistory"&&previous)throw {...failure("unavailable"),outcomeUnknown:true,retrySafe:false};
          if(previous&&(previous.thread.accountId!==result.thread.accountId||previous.thread.chatId!==result.thread.chatId||previous.status!=="pending"&&previous.status!==result.status))throw {...failure("unavailable"),retrySafe:false};
          clearReceipts.set(result.attempt,{thread:{...result.thread},status:result.status});
        }
        return structuredClone(reply.value) as Awaited<ReturnType<CoreOperations[K]>>;
      }
      if(groupJoinMethods.includes(name as GroupJoinMethod)){
        const operation=name as GroupJoinMethod;
        if(!validGroupJoinParams(operation,params))throw {...failure("invalid_request"),retrySafe:false};
        const input=Object.freeze(structuredClone(params)) as unknown as {accountId:string;link?:string;context?:string;openContext?:string};
        const max=name==="reviewGroupJoin"?maxJoinLink(input.link):input.context!==undefined
          ?maxJoinReviews.get(input.context)===input.accountId:input.openContext!==undefined&&maxJoinOpens.get(input.openContext)===input.accountId;
        if(max&&input.context!==undefined)maxJoinReviews.delete(input.context);
        let reply:unknown;
        try{reply=await send({method:name,params:input} as CoreRequest);}catch{throw name==="joinGroupByLink"?groupJoinUnknown():{...failure("unavailable"),retrySafe:false};}
        try{
          if(name==="joinGroupByLink"){
            const refused=decodeGroupJoinRefusal(reply);if(refused)throw refused;
            if(!closed(reply,["ok","value"])||reply.ok!==true)throw groupJoinUnknown();
            if(validJoinedGroup(reply.value,input.accountId,false,max)){
              if(max)rememberMaxJoin(maxJoinOpens,reply.value.openContext,input.accountId);
            }else if(!(max&&validJoinApproval(reply.value)))throw groupJoinUnknown();
          }else{
            if(!closed(reply,["ok","value"])||reply.ok!==true)throw failure("unavailable");
            if(name==="reviewGroupJoin"){
              if(!validGroupJoinReview(reply.value,input.accountId,max))throw failure("unavailable");
              if(max&&reply.value.context!==null)rememberMaxJoin(maxJoinReviews,reply.value.context,input.accountId);
            }else if(!validJoinedGroup(reply.value,input.accountId,true,max))throw failure("unavailable");
          }
          return structuredClone(reply.value) as Awaited<ReturnType<CoreOperations[K]>>;
        }catch(cause){if(name==="joinGroupByLink")throw isGroupJoinRefusal(cause)?cause:groupJoinUnknown();throw {...failure("unavailable"),retrySafe:false};}
      }
      if(groupCreateMethods.includes(name as GroupCreateMethod)){
        const operation=name as GroupCreateMethod;
        if(!validGroupCreateParams(operation,params))throw {...failure("invalid_request"),retrySafe:false};
        const input=Object.freeze(structuredClone(params)) as unknown as {accountId:string;userId:string;title:string};
        let reply:unknown;
        try{reply=await send({method:name,params:input} as CoreRequest);}catch{throw name==="createGroup"?groupCreateUnknown():{...failure("unavailable"),retrySafe:false};}
        try{
        if(name==="createGroup"){
          const refused=decodeGroupCreateRefusal(reply);if(refused)throw refused;
          if(!closed(reply,["ok","value"])||reply.ok!==true||!validCreatedGroup(reply.value,input.accountId))throw groupCreateUnknown();
        }else{
          if(!closed(reply,["ok","value"])||reply.ok!==true)throw {...failure("unavailable"),retrySafe:false};
          const valid=name==="readGroupCreateChoices"?validGroupCreateChoices(reply.value,input.accountId):name==="reviewGroupCreate"?validGroupCreateReview(reply.value,input):validCreatedGroup(reply.value,input.accountId,true);
          if(!valid)throw {...failure("unavailable"),retrySafe:false};
        }
        return structuredClone(reply.value) as Awaited<ReturnType<CoreOperations[K]>>;
        }catch(cause){if(name==="createGroup")throw isGroupCreateRefusal(cause)?cause:groupCreateUnknown();throw {...failure("unavailable"),retrySafe:false};}
      }
      if((name==="readGroupPhoto"||name==="removeGroupPhoto")&&!validPhotoParams(params,name==="removeGroupPhoto"))throw failure("invalid_request");
      const photoUpload=photoUploadMethods.includes(name as PhotoUploadMethod);
      if(photoUpload&&!validPhotoUploadParams(name as PhotoUploadMethod,params))throw failure("invalid_request");
      if(photoUpload){params=structuredClone(params);Object.freeze((params as {thread:object}).thread);Object.freeze(params);}
      const reactionExtra=name==="getPaidReactionBalance"||name==="refreshMessagePaidReaction"||name==="sendMessagePaidReaction"||name==="openMessageReactionEffect";
      if(reactionExtra){
        const input:unknown=params;
        if(!isObject(input)||!isObject(input.thread)||!paidToken(input.thread.accountId)||!paidToken(input.thread.chatId)||!(input.thread.topicId===null||paidToken(input.thread.topicId))||!paidToken(input.messageId))throw failure("invalid_request");
        if((name==="refreshMessagePaidReaction"||name==="sendMessagePaidReaction")&&(!paidCount(input.count)||typeof input.anonymous!=="boolean"))throw failure("invalid_request");
        if(name==="sendMessagePaidReaction"&&(!paidToken(input.sessionId)||!paidToken(input.confirmationToken)))throw failure("invalid_request");
        if(name==="openMessageReactionEffect"&&(!paidToken(input.sessionId)||!paidToken(input.contextToken)||!isReactionKey(input.key)))throw failure("invalid_request");
        params=structuredClone(params);
      }
      const projectionParams:unknown=params;
      const projectedAccount=(name==="listChats"||name==="listFolderChats")&&isObject(projectionParams)&&typeof projectionParams.accountId==="string"?projectionParams.accountId:null;
      const admittedTransportEpoch=transportProjectionEpoch;
      const admittedAccountEpoch=projectedAccount===null?0:accountEpoch.get(projectedAccount)??0;
      const projected=projectionMethods.has(name)&&isObject(projectionParams)&&isObject(projectionParams.thread)?projectionParams.thread as unknown as {accountId:string;chatId:string}:null;
      const projection=projected?projectionKey(projected):null,admittedEpoch=projection===null?0:projectionEpoch.get(projection)??0;
      let reply: unknown;
      try {
        // The call site's method and parameters share K.
        reply = await send({ method: name, params } as CoreRequest);
      } catch {
        throw { ...failure("unavailable"), ...(messageMutations.has(name) ? { outcomeUnknown: true, ...(nonreplayable(name)||name==="sendMessagePaidReaction" ? { retrySafe: false } : {}) } : {}) };
      }
      if (name === "markUnreadAttentionRead") {
        const error = isObject(reply) && reply.ok === false ? reply.error : null;
        const knownError = closed(reply, ["ok", "error"]) && isObject(error) && typeof error.message === "string"
          && Object.keys(error).every(key => ["code", "message", "outcomeUnknown", "retrySafe", "reason"].includes(key))
          && (!Object.hasOwn(error, "retrySafe") || error.retrySafe === false);
        if (!knownError && !closed(reply, ["ok", "value"])) {
          throw { ...failure("unavailable"), outcomeUnknown: true, retrySafe: false };
        }
      }
      if (name === "forwardMessageToChats" && isObject(reply) && reply.ok === false) {
        const error = reply.error;
        if (!closed(reply, ["ok", "error"]) || !isObject(error) || typeof error.message !== "string"
          || !Object.keys(error).every(key => ["code", "message", "outcomeUnknown", "retrySafe", "reason"].includes(key))
          || (Object.hasOwn(error, "retrySafe") && error.retrySafe !== false)
          || (Object.hasOwn(error, "reason") && error.reason !== "appLocked" && error.reason !== "storageUnavailable")) {
          throw { ...failure("unavailable"), outcomeUnknown: true, retrySafe: false };
        }
      }
      const localFolderMutation = name === "saveLocalFolders" || name === "setLocalFolderMembership";
      let value: unknown;
      try {
        // A batch settles with an ordered receipt, unlike the legacy null ACK.
        value=unpack(reply, messageMutations.has(name), nonreplayable(name) && name !== "forwardMessageToChats" && !localFolderMutation, name==="useGroupInviteLink", name==="inviteGroupMember", name==="uploadGroupPhoto");
      } catch(error) {
        if((name==="sendMessagePaidReaction"||name==="forwardMessageToChats"||localFolderMutation)&&isObject(error)&&error.outcomeUnknown===true) throw {...error,retrySafe:false};
        throw error;
      }
      if ((name === "getCacheUsage" || name === "clearMediaCache") && !validCacheUsage(value)) throw failure("unavailable");
      if(reactionExtra){const input=params as unknown as {count:string;anonymous:boolean};
        const valid=name==="getPaidReactionBalance"?isObject(value)&&Object.keys(value).length===2&&starAmount(value.balance)&&value.currency==="XTR"
          :name==="refreshMessagePaidReaction"?validPaidReview(value,input.count,input.anonymous)
          :name==="openMessageReactionEffect"?validReactionEffectDescriptor(value)
          :validPaidReceipt(value,input.count,input.anonymous);
        if(!valid) {
          if(name==="openMessageReactionEffect"&&isObject(value)&&cachedMediaToken(value.sessionId)) {
            try { await send({method:"closeCachedMedia",params:{sessionId:value.sessionId}}); }
            catch { /* The original native session expires independently. */ }
          }
          throw {...failure("unavailable"),...(name==="sendMessagePaidReaction"?{outcomeUnknown:true,retrySafe:false}:{})};
        }
      }
      if((projectedAccount!==null||projection!==null)&&admittedTransportEpoch!==transportProjectionEpoch)throw failure("conflict");
      if(projectedAccount!==null&&admittedAccountEpoch!==(accountEpoch.get(projectedAccount)??0))throw failure("conflict");
      if(projection!==null){
        if(admittedEpoch!==(projectionEpoch.get(projection)??0))throw failure("conflict");
        const token=isObject(value)?value.historyGeneration:undefined;
        if(token!==undefined&&token!==null&&!validHistoryGeneration(token))throw failure("conflict");
        const previous=forbidden.get(projection);
        if(cleared.has(projection)&&(!validHistoryGeneration(token)||previous!==undefined&&!newerHistoryGeneration(token,previous)))throw failure("conflict");
        if(validHistoryGeneration(token))tokens.set(projection,token);
      }
      if (name === "listUnreadAttention" && (!closed(reply, ["ok", "value"]) || !validUnreadAttentionList(value))) {
        throw failure("unavailable");
      }
      if (name === "openUnreadAttention" && (!closed(reply, ["ok", "value"]) || !isObject(value)
        || value.target !== (params as Parameters<CoreOperations["openUnreadAttention"]>[0]).messageId)) {
        throw failure("unavailable");
      }
      if (name === "openServicePin") {
        const input = params as Parameters<CoreOperations["openServicePin"]>[0];
        if (!closed(reply, ["ok", "value"]) || !isObject(value) || value.target !== input.targetMessageId) throw failure("unavailable");
        if (value.historyGeneration !== input.historyGeneration) throw failure("conflict");
      }
      if ((name === "history" || name === "openCachedMessage" || name === "openUnreadAttention" || name === "openServicePin")
        && isObject(value) && Array.isArray(value.items) && value.items.some(item =>
          isObject(item) && item.kind === "message" && isObject(item.message)
          && Object.hasOwn(item.message, "serviceAction") && !validServiceAction(item.message.serviceAction))) throw failure("unavailable");
      if (name === "listLocalFolders" || name === "saveLocalFolders") {
        if (!validLocalFolders(value)) throw name === "saveLocalFolders"
          ? { ...failure("unavailable"), outcomeUnknown: true, retrySafe: false } : failure("unavailable");
      }
      if (name === "getLocalActivity" && value !== null
        && !validLocalActivity(value, (params as Parameters<CoreOperations["getLocalActivity"]>[0]).thread)) {
        throw failure("unavailable");
      }
      if (name === "clearLocalActivity" && (!closed(reply, ["ok", "value"]) || value !== null)) {
        throw failure("unavailable");
      }
      if (name === "listLocalFolderChats") {
        const input = params as Parameters<CoreOperations["listLocalFolderChats"]>[0];
        if (!validLocalFolderPage(value, input.folderId, input.cursor)) throw failure("unavailable");
      }
      if (name === "getLocalFolderMembership" || name === "setLocalFolderMembership") {
        const input = params as Parameters<CoreOperations["setLocalFolderMembership"]>[0];
        if (!validLocalFolderMembership(value, input.thread)
          || name === "setLocalFolderMembership" && value.folderIds.includes(input.folderId) !== input.member) {
          throw name === "setLocalFolderMembership"
            ? { ...failure("unavailable"), outcomeUnknown: true, retrySafe: false } : failure("unavailable");
        }
      }
      if (name === "listChats" && (!Array.isArray(value) || !value.every(row => isObject(row) && validChatPreviewFields(row)))) throw failure("unavailable");
      if (name === "reviewMessageForward" && !validForwardReview(value, params as ForwardReviewRequest)) throw failure("unavailable");
      if (name === "forwardMessageToChats") {
        if (!closed(reply, ["ok", "value"]) || !validForwardBatchResult(value, (params as ForwardBatchRequest).targetChatIds, (params as ForwardBatchRequest).messageCount)) {
          throw { ...failure("unavailable"), outcomeUnknown: true, retrySafe: false };
        }
        value = structuredClone(value);
      }
      if (name === "getAccountPrivacy" || name === "getAccountTwoFactor") {
        const input = params as {accountId:string};
        if (!isObject(value) || value.accountId !== input.accountId) throw failure("unavailable");
        if (name === "getAccountPrivacy" && (!Array.isArray(value.rules) || value.rules.length > 64 || !value.rules.every(rule =>
          isObject(rule) && typeof rule.key === "string" && typeof rule.label === "string"
          && typeof rule.value === "string" && ["everybody", "contacts", "nobody"].includes(rule.value)
          && Array.isArray(rule.choices) && rule.choices.length > 0 && rule.choices.length <= 3
          && rule.choices.includes(rule.value) && rule.choices.every(choice => ["everybody", "contacts", "nobody"].includes(choice))))) throw failure("unavailable");
        if (name === "getAccountTwoFactor" && (typeof value.enabled !== "boolean"
          || value.hint !== null && typeof value.hint !== "string"
          || value.hasRecoveryEmail !== null && typeof value.hasRecoveryEmail !== "boolean"
          || value.limit !== null && value.limit !== "passport" && value.limit !== "pendingEmail" && value.limit !== "algorithm")) throw failure("unavailable");
      }
      if ((name === "getGhostMode" || name === "setGhostMode") && (!isObject(value) || typeof value.enabled !== "boolean"
        || typeof value.deliveryIncomplete !== "boolean" || !Array.isArray(value.limitedPlatforms)
        || !value.limitedPlatforms.every(platform => typeof platform === "string"))) {
        throw {...failure("unavailable"), ...(name === "setGhostMode" ? {outcomeUnknown:true} : {})};
      }
      if(name==="readGroupPhoto"){const input=params as Parameters<CoreOperations["readGroupPhoto"]>[0];if(!validGroupPhoto(value,input.thread))throw failure("unavailable");}
      if(name==="readGroupInviteChoices"||name==="readGroupMemberInvite"){
        const input=params as Parameters<CoreOperations["readGroupMemberInvite"]>[0];
        if(name==="readGroupInviteChoices"?!validGroupInviteChoices(value,input.thread):!validGroupMemberInvite(value,input.thread,input.userId))throw failure("unavailable");
      }
      if(name==="readGroupJoinRequests"){const input=params as Parameters<CoreOperations["readGroupJoinRequests"]>[0];if(!validGroupJoinRequestsPage(value,input.thread))throw failure("unavailable");}
      if(name==="checkGroupJoinRequest"){const input=params as Parameters<CoreOperations["checkGroupJoinRequest"]>[0];if(!validGroupJoinRequest(value,input.thread,input.userId))throw failure("unavailable");}
      if(name==="readGroupMemberAdmin"){const input=params as Parameters<CoreOperations["readGroupMemberAdmin"]>[0];if(!validGroupMemberAdmin(value,input.thread,input.userId))throw failure("unavailable");}
      if(name==="readGroupMemberBan"){const input=params as Parameters<CoreOperations["readGroupMemberBan"]>[0];if(!validGroupMemberBan(value,input.thread,input.userId))throw failure("unavailable");}
      if(photoUpload){const input=params as {thread:Parameters<CoreOperations["readGroupPhotoSelection"]>[0]["thread"];selection?:string;offset?:number;length?:number};
        const valid=name==="uploadGroupPhoto"?value===null:name==="getGroupPhotoSelection"&&value===null?true:name==="readGroupPhotoSelection"?validPhotoChunk(value,input.selection!,input.offset!,input.length!):name==="previewGroupPhotoUpload"?validPhotoUploadView(value,input.thread,input.selection!):validPhotoSelection(value,input.thread,input.selection);
        if(!valid)throw failure("unavailable");
      }
      return value as Awaited<ReturnType<CoreOperations[K]>>;
    };
    if(photoUploadMethods.includes(name as PhotoUploadMethod))registerPhotoWrapper(name as PhotoUploadMethod,call,photoWrapperOwner);
    return call;
  }
  const client:CoreClient={
    getAppLock:method("getAppLock"),lockApp:method("lockApp"),appLockActivity:method("appLockActivity"),
    unlockApp:method("unlockApp"),configureAppLock:method("configureAppLock"),
    reviewChatLeave:method("reviewChatLeave"),discardChatLeave:method("discardChatLeave"),leaveChat:method("leaveChat"),chatLeaveStatus:method("chatLeaveStatus"),
    reviewClearHistory:method("reviewClearHistory"),clearHistory:method("clearHistory"),clearHistoryStatus:method("clearHistoryStatus"),
    reviewAccountSignOut:method("reviewAccountSignOut"),
    discardAccountSignOut:method("discardAccountSignOut"),
    signOutAccount:method("signOutAccount"),
    accountSignOutStatus:method("accountSignOutStatus"),
    reviewFolderRules:method("reviewFolderRules"),
    discardFolderRules:method("discardFolderRules"),
    setChatFolderRules:method("setChatFolderRules"),
    folderRulesStatus:method("folderRulesStatus"),
    reviewPinnedOrder: method("reviewPinnedOrder"),
    discardPinnedOrder: method("discardPinnedOrder"),
    reorderPinnedChats: method("reorderPinnedChats"),
    pinnedOrderStatus: method("pinnedOrderStatus"),
    readOwnProfileEdit: method("readOwnProfileEdit"),
    reviewOwnProfileUpdate: method("reviewOwnProfileUpdate"),
    updateOwnProfile: method("updateOwnProfile"),
    ownProfileUpdateStatus: method("ownProfileUpdateStatus"),
    discardOwnProfileUpdate: method("discardOwnProfileUpdate"),
    openProfilePhoto: method("openProfilePhoto"),
    getOwnProfile: method("getOwnProfile"),
    getSenderProfile: method("getSenderProfile"),
    getMentionProfile: method("getMentionProfile"),
    listCommonChats: method("listCommonChats"),
    listProfileStories: method("listProfileStories"),
    openProfileStory: method("openProfileStory"),
    listBlockedUsers: method("listBlockedUsers"),
    setUserBlocked: method("setUserBlocked"),
    lookupUsername: method("lookupUsername"),
    lookupPhone: method("lookupPhone"),
    setContact: method("setContact"),
    listAccountSessions: method("listAccountSessions"),
    getAccountPrivacy: method("getAccountPrivacy"),
    setAccountPrivacy: method("setAccountPrivacy"),
    getAccountTwoFactor: method("getAccountTwoFactor"),
    setAccountTwoFactor: method("setAccountTwoFactor"),
    getGhostMode: method("getGhostMode"),
    setGhostMode: method("setGhostMode"),
    terminateAccountSessions: method("terminateAccountSessions"),
    listBotCommands: method("listBotCommands"),
    listMessageReplies: method("listMessageReplies"),
    sendChannelComment: method("sendChannelComment"),
    reviewMessageForward: method("reviewMessageForward"),
    forwardMessage: method("forwardMessage"),
    forwardMessageToChats: method("forwardMessageToChats"),
    listMessageReaders: method("listMessageReaders"),
    listMessageEditHistory: method("listMessageEditHistory"),
    translateMessage: method("translateMessage"),
    transcribeMessage: method("transcribeMessage"),
    pressBotButton: method("pressBotButton"),
    listStickerChoices: method("listStickerChoices"),
    getStickerChoicePack: method("getStickerChoicePack"),
    setStickerPackInstalled: method("setStickerPackInstalled"),
    searchStickerPacks: method("searchStickerPacks"),
    listInstalledStickerPacks: method("listInstalledStickerPacks"),
    getStickerPackChoices: method("getStickerPackChoices"),
    listStickerSendReceipts: method("listStickerSendReceipts"),
    enqueueSticker: method("enqueueSticker"),
    getStickerAdmission: method("getStickerAdmission"),
    openStickerClip: method("openStickerClip"),
    openStickerThumbnail: method("openStickerThumbnail"),
    listSavedGifs: method("listSavedGifs"),
    listThreadGifs: method("listThreadGifs"),
    searchGifs: method("searchGifs"),
    sendGif: method("sendGif"),
    listEmojiPacks: method("listEmojiPacks"),
    openEmojiPack: method("openEmojiPack"),
    openEmojiMedia: method("openEmojiMedia"),
    openSavedGif: method("openSavedGif"),
    setStickerFavorite: method("setStickerFavorite"),
    getAppPreferences: method("getAppPreferences"),
    getLocalActivity: method("getLocalActivity"),
    clearLocalActivity: method("clearLocalActivity"),
    saveAppPreferences: method("saveAppPreferences"),
    getCacheUsage: method("getCacheUsage"),
    clearMediaCache: method("clearMediaCache"),
    getDownloadDestination: method("getDownloadDestination"),
    chooseDownloadFolder: method("chooseDownloadFolder"),
    clearDownloadFolder: method("clearDownloadFolder"),
    setAskDownloadPath: method("setAskDownloadPath"),
    listRelationshipCategories: method("listRelationshipCategories"),
    saveRelationshipCategories: method("saveRelationshipCategories"),
    listPersonCategories: method("listPersonCategories"),
    setPersonCategories: method("setPersonCategories"),
    listRelationshipChats: method("listRelationshipChats"),
    listLocalFolders: method("listLocalFolders"),
    saveLocalFolders: method("saveLocalFolders"),
    listLocalFolderChats: method("listLocalFolderChats"),
    getLocalFolderMembership: method("getLocalFolderMembership"),
    setLocalFolderMembership: method("setLocalFolderMembership"),
    inventory: method("inventory"),
    listChats: method("listChats"),
    listChatFolders: method("listChatFolders"),
    refreshChatFolders: method("refreshChatFolders"),
    listFolderChats: method("listFolderChats"),
    readFolderManagement: method("readFolderManagement"),
    createChatFolder: method("createChatFolder"),
    renameChatFolder: method("renameChatFolder"),
    deleteChatFolder: method("deleteChatFolder"),
    setChatFolderChats: method("setChatFolderChats"),
    setMaxChatFolderRules: method("setMaxChatFolderRules"),
    history: method("history"),
    sampleHistoryBefore: method("sampleHistoryBefore"),
    openCachedMessage: method("openCachedMessage"),
    openServicePin: method("openServicePin"),
    markConversationRead: method("markConversationRead"),
    listUnreadAttention: method("listUnreadAttention"),
    openUnreadAttention: method("openUnreadAttention"),
    markUnreadAttentionRead: method("markUnreadAttentionRead"),
    openCachedMedia: method("openCachedMedia"),
    openChatAvatar: method("openChatAvatar"),
    openChatThumbnail: method("openChatThumbnail"),
    closeCachedMedia: method("closeCachedMedia"),
    listChatTopics: method("listChatTopics"),
    getChatTopic: method("getChatTopic"),
    createChatTopic: method("createChatTopic"),
    editChatTopic: method("editChatTopic"),
    pinChatTopic: method("pinChatTopic"),
    listChatMembers: method("listChatMembers"),
    searchMedia: method("searchMedia"),
    listScheduledMessages: method("listScheduledMessages"),
    editScheduledMessage: method("editScheduledMessage"),
    deleteScheduledMessage: method("deleteScheduledMessage"),
    sendScheduledMessageNow: method("sendScheduledMessageNow"),
    listPinnedMessages: method("listPinnedMessages"),
    fillGap: method("fillGap"),
    enqueueText: method("enqueueText"),
    getComposerDraft: method("getComposerDraft"),
    saveComposerDraft: method("saveComposerDraft"),
    syncComposerDraft: method("syncComposerDraft"),
    editText: method("editText"),
    deleteMessages: method("deleteMessages"),
    pinMessage: method("pinMessage"),
    unpinMessage: method("unpinMessage"),
    createPoll: method("createPoll"),
    votePoll: method("votePoll"),
    closePoll: method("closePoll"),
    refreshPoll: method("refreshPoll"),
    readGroupInviteChoices: method("readGroupInviteChoices"),
    readGroupJoinRequests: method("readGroupJoinRequests"),
    checkGroupJoinRequest: method("checkGroupJoinRequest"),
    answerGroupJoinRequest: method("answerGroupJoinRequest"),
    readGroupMemberAdmin: method("readGroupMemberAdmin"),
    setGroupMemberAdmin: method("setGroupMemberAdmin"),
    readGroupMemberBan: method("readGroupMemberBan"),
    setGroupMemberBan: method("setGroupMemberBan"),
    readGroupMemberInvite: method("readGroupMemberInvite"),
    inviteGroupMember: method("inviteGroupMember"),
    readGroupPermissions: method("readGroupPermissions"),
    setGroupPermissions: method("setGroupPermissions"),
    readGroupInviteLink: method("readGroupInviteLink"),
    useGroupInviteLink: method("useGroupInviteLink"),
    reviewGroupJoin: method("reviewGroupJoin"),
    joinGroupByLink: method("joinGroupByLink"),
    openJoinedGroup: method("openJoinedGroup"),
    readGroupCreateChoices: method("readGroupCreateChoices"),
    reviewGroupCreate: method("reviewGroupCreate"),
    createGroup: method("createGroup"),
    openCreatedGroup: method("openCreatedGroup"),
    startGroupPhotoSelection: method("startGroupPhotoSelection"),
    getGroupPhotoSelection: method("getGroupPhotoSelection"),
    cancelGroupPhotoSelection: method("cancelGroupPhotoSelection"),
    discardGroupPhotoSelection: method("discardGroupPhotoSelection"),
    readGroupPhotoSelection: method("readGroupPhotoSelection"),
    previewGroupPhotoUpload: method("previewGroupPhotoUpload"),
    uploadGroupPhoto: method("uploadGroupPhoto"),
    readGroupPhoto: method("readGroupPhoto"),
    removeGroupPhoto: method("removeGroupPhoto"),
    readGroupSlowMode: method("readGroupSlowMode"),
    setGroupSlowMode: method("setGroupSlowMode"),
    readGroupMetadata: method("readGroupMetadata"),
    setGroupTitle: method("setGroupTitle"),
    setGroupAbout: method("setGroupAbout"),
    getChatWallpaper: method("getChatWallpaper"),
    setChatWallpaper: method("setChatWallpaper"),
    chooseChatWallpaper: method("chooseChatWallpaper"),
    getChatNotificationMode: method("getChatNotificationMode"),
    setChatNotificationMode: method("setChatNotificationMode"),
    getChatNotificationSound: method("getChatNotificationSound"),
    chooseChatNotificationSound: method("chooseChatNotificationSound"),
    resetChatNotificationSound: method("resetChatNotificationSound"),
    listChatNotificationExceptions: method("listChatNotificationExceptions"),
    refreshChatFlags: method("refreshChatFlags"),
    setChatFlag: method("setChatFlag"),
    setChatAutoDelete: method("setChatAutoDelete"),
    getPaidReactionBalance: method("getPaidReactionBalance"),
    refreshMessagePaidReaction: method("refreshMessagePaidReaction"),
    sendMessagePaidReaction: method("sendMessagePaidReaction"),
    openMessageReactionEffect: method("openMessageReactionEffect"),
    refreshMessageReactions: method("refreshMessageReactions"),
    setMessageReactions: method("setMessageReactions"),
    listMessageReactors: method("listMessageReactors"),
    startMediaDownload: method("startMediaDownload"),
    startMediaSave: method("startMediaSave"),
    exportChat: method("exportChat"),
    listMediaJobs: method("listMediaJobs"),
    cancelMediaJob: method("cancelMediaJob"),
    startFileSelection: method("startFileSelection"),
    beginFileImport: method("beginFileImport"),
    appendFileImport: method("appendFileImport"),
    finishFileImport: method("finishFileImport"),
    cancelFileImport: method("cancelFileImport"),
    listFileStages: method("listFileStages"),
    cancelFileSelection: method("cancelFileSelection"),
    enqueueFile: method("enqueueFile"),
    enqueueVoice: method("enqueueVoice"),
    enqueueVideoNote: method("enqueueVideoNote"),
    sendStagedAlbum: method("sendStagedAlbum"),
    listOutbox: method("listOutbox"),
    cancelOutbox: method("cancelOutbox"),
    retryOutbox: method("retryOutbox"),
    search: method("search"),
    searchAll: method("searchAll"),
    addAccount: method("addAccount"),
    getSettings: method("getSettings"),
    saveSettings: method("saveSettings"),
    getAuthStep: method("getAuthStep"),
    beginAuth: method("beginAuth"),
    submitAuth: method("submitAuth"),
    cancelAuth: method("cancelAuth"),
    subscribe:observe,
  };
  clearOwner=client.reviewClearHistory;leaveOwner=client.reviewChatLeave;
  pinnedOwner=client.reviewPinnedOrder;
  folderRulesOwner=client.reviewFolderRules;
  signOutOwner=client.reviewAccountSignOut;
  return client;
}
