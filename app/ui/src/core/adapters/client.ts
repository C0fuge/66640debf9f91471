import { accountSignOutMethods,validAccountSignOutParams,validAccountSignOutView,validAccountSignOutReceipt,accountSignOutUnknown,invalidateAccountSignOutAuthority,type AccountSignOutMethod } from "../accountSignOut";
import { folderRulesMethods,validFolderRulesParams,validFolderRulesView,validFolderRulesReceipt,folderRulesUnknown,invalidateFolderRulesAuthority,type FolderRulesMethod } from "../folderRules";
import { validPinnedParams,validPinnedView,validPinnedReceipt,pinnedToken,pinnedAccount,pinnedUnknown,invalidatePinnedAuthority } from "../pinnedOrder";
import { chatLeaveMethods,validLeaveParams,validLeaveReview,validLeaveReceipt,leaveUnknown,leaveToken,invalidateLeaveAuthority,type ChatLeaveMethod } from "../chatLeave";
import { ownProfileMethods,validOwnProfileParams,validOwnProfileEdit,validOwnProfileReview,validOwnProfileReceipt,ownProfileUnknown,ownProfileUser,ownProfileToken,type OwnProfileMethod } from "../ownProfile";
import { validProfilePhotoParams,validProfilePhoto,profilePhotoSession } from "../profilePhotos";
import { validSavedGifDescriptor, validSavedGifSelection, validSavedGifs, validSavedGifsParams } from "../savedGifs";
import { cachedMediaToken } from "../mediaSource";
import { newerHistoryGeneration,validHistoryGeneration,invalidateClearAuthority,clearHistoryMethods,validClearParams,validClearReceipt,validClearReview,type ClearHistoryMethod } from "../clearHistory";
import { parseUniqueJson } from "./uniqueJson";
import { groupJoinMethods,validGroupJoinParams,validGroupJoinReview,validJoinedGroup,groupJoinUnknown,decodeGroupJoinRefusal,isGroupJoinRefusal,type GroupJoinMethod } from "../groupJoin";
import { closed,isGroupCreateRefusal,groupCreateMethods,validGroupCreateParams,validGroupCreateChoices,validGroupCreateReview,validCreatedGroup,groupCreateUnknown,decodeGroupCreateRefusal,type GroupCreateMethod } from "../groupCreate";
import { validPhotoUploadFailure,photoUploadMethods,registerPhotoWrapper,validPhotoUploadParams,validPhotoSelection,validPhotoUploadView,validPhotoChunk,type PhotoUploadMethod } from "../groupPhotoUpload";
import { validGroupPhoto,validPhotoParams } from "../groupPhoto";
import { validGroupJoinRequestsPage,validGroupJoinRequest } from "../groupJoinRequests";
import { validGroupMemberAdmin } from "../groupMemberAdmin";
import { validGroupMemberBan } from "../groupMemberBan";
import { validGroupInviteChoices,validGroupMemberInvite } from "../groupMemberInvite";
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

export function isChange(value: unknown): value is CoreChange {
  if(isObject(value)&&value.kind==="accountSignOutInvalidated")return closed(value,["kind","accountId"])&&pinnedAccount(value.accountId);
  if(isObject(value)&&value.kind==="folderRulesInvalidated")return closed(value,["kind","accountId"])&&pinnedAccount(value.accountId);
  if(isObject(value)&&value.kind==="pinnedOrderInvalidated")return closed(value,["kind","accountId"])&&pinnedAccount(value.accountId);
  if(isObject(value)&&value.kind==="chatInvalidated")return closed(value,["kind","accountId","chatId"])&&typeof value.accountId==="string"&&value.accountId.length>0&&new TextEncoder().encode(value.accountId).length<=256&&typeof value.chatId==="string"&&value.chatId.length>0&&new TextEncoder().encode(value.chatId).length<=256;
  if(isObject(value)&&value.kind==="profileInvalidated")return closed(value,["kind","accountId","userId"])&&typeof value.accountId==="string"&&value.accountId.length>0&&new TextEncoder().encode(value.accountId).length<=256&&ownProfileUser(value.userId);
  return isObject(value) && (value.kind === "preferences" || value.kind === "storageUnavailable" || value.kind === "reset" || value.kind === "inventory" ||
    (value.kind === "account" && typeof value.accountId === "string") ||
    (value.kind === "folders" && typeof value.accountId === "string" && value.accountId.length > 0 && new TextEncoder().encode(value.accountId).length <= 256) ||
    ((value.kind === "topics" || value.kind === "historyClear") && typeof value.accountId === "string" && value.accountId.length > 0 && new TextEncoder().encode(value.accountId).length <= 256
      && typeof value.chatId === "string" && value.chatId.length > 0 && new TextEncoder().encode(value.chatId).length <= 256));
}

// This object-returning action is separate from the literal-null setters.
// Preserve exact bytes; validation must never resolve or open a bearer URL.
export function validInviteLink(value:unknown):value is string {
  return typeof value==="string"&&value.length<=2048&&!/\s/.test(value)&&/^https:\/\/t\.me\/(?:\+|joinchat\/)[A-Za-z0-9_-]+$/.test(value);
}
export function validInviteResult(value:unknown):value is {link:string} {
  return isObject(value)&&Object.keys(value).length===1&&Object.hasOwn(value,"link")&&validInviteLink(value.link);
}
// One-person addition has its own decoder; null setters and link objects keep their contracts.
export function validMemberInviteResult(value:unknown):value is {added:boolean} {
  return isObject(value)&&Object.keys(value).length===1&&Object.hasOwn(value,"added")&&typeof value.added==="boolean";
}
function unpack(reply: unknown, mutation: boolean, nonreplayable = false, invite = false, memberInvite = false, photoUpload = false): unknown {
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

const nonreplayableMetadata = new Set<keyof CoreOperations>(["joinGroupByLink", "createGroup", "uploadGroupPhoto", "removeGroupPhoto", "setGroupPermissions", "setGroupTitle", "setGroupAbout", "setGroupSlowMode","createChatFolder", "renameChatFolder", "deleteChatFolder", "setChatFolderChats"]);
const nonreplayable = (name:keyof CoreOperations)=>name==="answerGroupJoinRequest"||name==="setGroupMemberAdmin"||name==="setGroupMemberBan"||name==="inviteGroupMember"||nonreplayableMetadata.has(name)||name==="useGroupInviteLink";
const messageMutations = new Set<keyof CoreOperations>(["joinGroupByLink", "createGroup", "uploadGroupPhoto", "removeGroupPhoto", "answerGroupJoinRequest", "setGroupMemberAdmin", "setGroupMemberBan", "inviteGroupMember", "setGroupPermissions", "useGroupInviteLink", "enqueueText", "editText", "deleteMessages", "pinMessage", "unpinMessage", "votePoll", "closePoll",
  "startMediaDownload", "startMediaSave", "cancelMediaJob", "setChatFlag", "setChatAutoDelete", "setMessageReactions", "startFileSelection", "cancelFileSelection", "enqueueFile",
  "editScheduledMessage", "deleteScheduledMessage", "sendScheduledMessageNow", "createChatTopic", "editChatTopic", "pinChatTopic", "setUserBlocked", "setContact", "terminateAccountSessions", "setStickerFavorite", "setStickerPackInstalled", "enqueueSticker", "setGroupTitle", "setGroupAbout", "setGroupSlowMode", "createChatFolder", "renameChatFolder", "deleteChatFolder", "setChatFolderChats"]);

export function createClient(send: Request, subscribe: CoreClient["subscribe"]): CoreClient {
  const photoWrapperOwner={};
  let transportProjectionEpoch=0;
  const accountEpoch=new Map<string,number>();
  const projectionEpoch=new Map<string,number>(),tokens=new Map<string,string>(),forbidden=new Map<string,string>(),cleared=new Set<string>();
  const projectionKey=(thread:{accountId:string;chatId:string})=>JSON.stringify([thread.accountId,thread.chatId]);
  const projectionMethods=new Set<keyof CoreOperations>(["history","openCachedMessage","search","listPinnedMessages","searchMedia","openCachedMedia"]);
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
        if(change.kind==="historyClear") {accountEpoch.set(change.accountId,(accountEpoch.get(change.accountId)??0)+1);const key=projectionKey(change);projectionEpoch.set(key,(projectionEpoch.get(key)??0)+1);cleared.add(key);const token=tokens.get(key);if(token)forbidden.set(key,token);}
        current.listeners.forEach(callback=>callback(change));
      }));
      let active=true;
      return()=>{if(!active)return;active=false;current.listeners.delete(listener);if(!current.listeners.size){if(observation===current)observation=null;stop();}};
    }catch(cause){current.listeners.delete(listener);if(observation===current)observation=null;throw cause;}
  };
  const clearReceipts=new Map<string,{thread:Parameters<CoreOperations["reviewClearHistory"]>[0]["thread"];status:"pending"|"acknowledged"|"unknown"}>();
  let clearOwner:object,leaveOwner:object,pinnedOwner:object,folderRulesOwner:object,signOutOwner:object;
  const leaveReceipts=new Map<string,{thread:Parameters<CoreOperations["reviewChatLeave"]>[0]["thread"];status:"pending"|"acknowledged"|"unknown"}>();
  const authorityAdmissions=new Set<keyof CoreOperations>(["reviewAccountSignOut","signOutAccount","reviewFolderRules","setChatFolderRules","getOwnProfile","getSenderProfile","lookupUsername","lookupPhone","setUserBlocked","setContact","listAccountSessions","terminateAccountSessions","refreshChatFolders","readFolderManagement","createChatFolder","renameChatFolder","deleteChatFolder","setChatFolderChats","startGroupPhotoSelection","getGroupPhotoSelection","cancelGroupPhotoSelection","discardGroupPhotoSelection","reviewClearHistory","clearHistory","refreshChatFlags","setChatFlag","setChatAutoDelete","readGroupMetadata","setGroupTitle","setGroupAbout","readGroupSlowMode","setGroupSlowMode","readGroupPhoto","removeGroupPhoto","previewGroupPhotoUpload","uploadGroupPhoto","readGroupPermissions","setGroupPermissions","readGroupInviteLink","useGroupInviteLink","readGroupInviteChoices","readGroupMemberInvite","inviteGroupMember","readGroupMemberBan","setGroupMemberBan","readGroupMemberAdmin","setGroupMemberAdmin","readGroupJoinRequests","checkGroupJoinRequest","answerGroupJoinRequest","readGroupCreateChoices","reviewGroupCreate","createGroup","reviewGroupJoin","joinGroupByLink"]);
  function method<K extends keyof CoreOperations>(name: K) {
    const call=async (params: Parameters<CoreOperations[K]>[0]): Promise<Awaited<ReturnType<CoreOperations[K]>>> => {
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
        const input=Object.freeze(structuredClone(params)) as unknown as {accountId:string};
        let reply:unknown;
        try{reply=await send({method:name,params:input} as CoreRequest);}catch{throw name==="joinGroupByLink"?groupJoinUnknown():{...failure("unavailable"),retrySafe:false};}
        try{
          if(name==="joinGroupByLink"){
            const refused=decodeGroupJoinRefusal(reply);if(refused)throw refused;
            if(!closed(reply,["ok","value"])||reply.ok!==true||!validJoinedGroup(reply.value,input.accountId))throw groupJoinUnknown();
          }else if(!closed(reply,["ok","value"])||reply.ok!==true||(name==="reviewGroupJoin"?!validGroupJoinReview(reply.value,input.accountId):!validJoinedGroup(reply.value,input.accountId,true)))throw {...failure("unavailable"),retrySafe:false};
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
        throw { ...failure("unavailable"), ...(messageMutations.has(name) ? { outcomeUnknown: true, ...(nonreplayable(name) ? { retrySafe: false } : {}) } : {}) };
      }
      const value=unpack(reply, messageMutations.has(name), nonreplayable(name), name==="useGroupInviteLink", name==="inviteGroupMember", name==="uploadGroupPhoto");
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
    listCommonChats: method("listCommonChats"),
    listBlockedUsers: method("listBlockedUsers"),
    setUserBlocked: method("setUserBlocked"),
    lookupUsername: method("lookupUsername"),
    lookupPhone: method("lookupPhone"),
    setContact: method("setContact"),
    listAccountSessions: method("listAccountSessions"),
    terminateAccountSessions: method("terminateAccountSessions"),
    listBotCommands: method("listBotCommands"),
    listMessageReplies: method("listMessageReplies"),
    listMessageReaders: method("listMessageReaders"),
    translateMessage: method("translateMessage"),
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
    openSavedGif: method("openSavedGif"),
    setStickerFavorite: method("setStickerFavorite"),
    getAppPreferences: method("getAppPreferences"),
    saveAppPreferences: method("saveAppPreferences"),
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
    history: method("history"),
    openCachedMessage: method("openCachedMessage"),
    openCachedMedia: method("openCachedMedia"),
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
    editText: method("editText"),
    deleteMessages: method("deleteMessages"),
    pinMessage: method("pinMessage"),
    unpinMessage: method("unpinMessage"),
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
    refreshChatFlags: method("refreshChatFlags"),
    setChatFlag: method("setChatFlag"),
    setChatAutoDelete: method("setChatAutoDelete"),
    refreshMessageReactions: method("refreshMessageReactions"),
    setMessageReactions: method("setMessageReactions"),
    listMessageReactors: method("listMessageReactors"),
    startMediaDownload: method("startMediaDownload"),
    startMediaSave: method("startMediaSave"),
    listMediaJobs: method("listMediaJobs"),
    cancelMediaJob: method("cancelMediaJob"),
    startFileSelection: method("startFileSelection"),
    listFileStages: method("listFileStages"),
    cancelFileSelection: method("cancelFileSelection"),
    enqueueFile: method("enqueueFile"),
    listOutbox: method("listOutbox"),
    cancelOutbox: method("cancelOutbox"),
    retryOutbox: method("retryOutbox"),
    search: method("search"),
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
