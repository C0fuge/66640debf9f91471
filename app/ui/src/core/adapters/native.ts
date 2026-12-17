import { clearHistoryMethods,type ClearHistoryMethod } from "../clearHistory";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { createClient, failure, isChange, isObject, unpack } from "./client";
import type { CachedMediaDescriptor, CoreFailure, ThreadKey } from "../index";
import { validCreatedDatabaseBackup, validRestoredDatabaseBackup, type DatabaseBackupReceipt, type NativeDatabaseBackup } from "../databaseBackup";
import { closed } from "../groupCreate";
import { nativeDropId, validNativeDropBounds, validNativeDropNotice, type NativeFileDrop } from "../nativeFileDrop";
import { binaryMediaSource,nativeImageSource,validCachedMedia } from "../mediaSource";

const dropErrors = new Set<CoreFailure["code"]>(["invalid_request", "unsupported", "conflict", "not_found", "unavailable", "internal"]);

function nativeDatabaseBackup(invokeCore: (command: string, args: Record<string, unknown>) => Promise<unknown>): NativeDatabaseBackup {
  async function run<T extends DatabaseBackupReceipt>(method: keyof NativeDatabaseBackup, params: unknown,
    accepted: (value: unknown) => value is T): Promise<T> {
    const unknown = { ...failure("unavailable"), outcomeUnknown: true, retrySafe: false };
    let reply: unknown;
    try { reply = await invokeCore("database_backup_request", { raw: JSON.stringify({ method, params }) }); }
    catch { throw unknown; }
    if (!closed(reply, ["ok", "value"]) && !closed(reply, ["ok", "error"])) throw unknown;
    let value: unknown;
    try { value = unpack(reply, true); }
    catch (cause) {
      if (isObject(cause)) throw { ...cause, retrySafe: false };
      throw unknown;
    }
    if (!accepted(value)) throw unknown;
    return structuredClone(value);
  }
  async function runWithoutParams<T extends DatabaseBackupReceipt>(method: keyof NativeDatabaseBackup, params: unknown,
    accepted: (value: unknown) => value is T): Promise<T> {
    if (!closed(params, [])) throw failure("invalid_request");
    return run(method, {}, accepted);
  }
  return {
    createDatabaseBackup: params => runWithoutParams("createDatabaseBackup", params, validCreatedDatabaseBackup),
    restoreDatabaseBackup: params => runWithoutParams("restoreDatabaseBackup", params, validRestoredDatabaseBackup),
    createIndexedCacheBackup: params => runWithoutParams("createIndexedCacheBackup", params, validCreatedDatabaseBackup),
    restoreIndexedCacheBackup: params => runWithoutParams("restoreIndexedCacheBackup", params, validRestoredDatabaseBackup),
    async createProfileArchive(params) {
      const required = ["includeCache", "includeSessions", "includeCredentials"];
      const includesAppLock = closed(params, [...required, "includeAppLock"]) && params.includeAppLock === true;
      if (!includesAppLock && !closed(params, required)) throw failure("invalid_request");
      const { includeCache, includeSessions, includeCredentials } = params;
      if (typeof includeCache !== "boolean" || typeof includeSessions !== "boolean" || typeof includeCredentials !== "boolean") {
        throw failure("invalid_request");
      }
      return run("createProfileArchive", {
        includeCache, includeSessions, includeCredentials, ...(includesAppLock ? { includeAppLock: true } : {}),
      }, validCreatedDatabaseBackup);
    },
    restoreProfileArchive: params => runWithoutParams("restoreProfileArchive", params, validRestoredDatabaseBackup),
    async restoreProfileArchiveWithSignInData(params) {
      if (!closed(params, ["confirmed"]) || params.confirmed !== true) throw failure("invalid_request");
      return run("restoreProfileArchiveWithSignInData", { confirmed: true }, validRestoredDatabaseBackup);
    },
  };
}

function nativeFileDropAdapter(invokeCore: (command: string, args: Record<string, unknown>) => Promise<unknown>, listenCore: typeof listen): NativeFileDrop {
  let sequence = 0;
  let pasteSequence = 0;
  let document: Promise<string | null> | null = null;
  const documentId = () => document ??= invokeCore("native_file_drop_document", {}).then(value => nativeDropId(value) ? value : null, () => null);
  const unknown = () => ({ ...failure("unavailable"), outcomeUnknown: true, retrySafe: false });
  return {
    listen(listener) {
      return listenCore<unknown>("native-file-drop", ({ payload }) => {
        if (validNativeDropNotice(payload)) listener(payload);
      }, { target: { kind: "WebviewWindow", label: "main" } });
    },
    async arm(scope, bounds) {
      const current = ++sequence;
      const owner = await documentId();
      if (!owner || !validNativeDropBounds(bounds) || !Number.isSafeInteger(current)) return false;
      return await invokeCore("arm_native_file_drop", { ...scope, documentId: owner, sequence: current, bounds }) === true;
    },
    async disarm(viewId) {
      const current = ++sequence;
      const owner = await documentId();
      if (!owner || !Number.isSafeInteger(current)) return false;
      return await invokeCore("disarm_native_file_drop", { viewId, documentId: owner, sequence: current }) === true;
    },
    async setPasteFocus(viewId, focusId, bounds) {
      const current = ++pasteSequence;
      const owner = await documentId();
      if (!owner || !Number.isSafeInteger(current) || (bounds !== null && !validNativeDropBounds(bounds))) return false;
      return await invokeCore("set_native_file_paste_focus", { viewId, focusId, bounds, documentId: owner, sequence: current }) === true;
    },
    async discard(viewId, batchId) {
      const owner = await documentId();
      return !!owner && await invokeCore("discard_native_file_drop_batch", { viewId, batchId, documentId: owner }) === true;
    },
    async stage(scope, dropId, requestKey) {
      const owner = await documentId();
      if (!owner) throw failure("unavailable");
      let reply: unknown;
      try { reply = await invokeCore("stage_native_file_drop", { ...scope, documentId: owner, dropId, requestKey }); }
      catch { throw unknown(); }
      if (closed(reply, ["ok", "value"]) && reply.ok === true) return reply.value;
      if (closed(reply, ["ok", "error"]) && reply.ok === false && isObject(reply.error)
        && typeof reply.error.code === "string" && dropErrors.has(reply.error.code as CoreFailure["code"])) {
        throw { ...failure(reply.error.code as CoreFailure["code"]), retrySafe: false,
          ...(reply.error.outcomeUnknown === true ? { outcomeUnknown: true } : {}) };
      }
      throw unknown();
    },
  };
}

export function createNativeClient(invokeCore: (command: string, args: Record<string, unknown>) => Promise<unknown> = invoke, listenCore: typeof listen = listen) {
  const client=createClient(request => clearHistoryMethods.includes(request.method as ClearHistoryMethod)?invokeCore("clear_history_request",{raw:JSON.stringify(request)}):invokeCore("core_request", {raw:JSON.stringify(request)}), async listener => {
    try {
      const stop = await listenCore<unknown>("core-change", ({ payload }) => {
        listener(isChange(payload) ? payload : { kind: "reset" });
      });
      let active = true;
      return () => {
        if (active) {
          active = false;
          stop();
        }
      };
    } catch {
      throw failure("unavailable");
    }
  });
  return {...client,
    ...(typeof navigator !== "undefined" && navigator.platform.startsWith("Linux") ? {
      ...nativeDatabaseBackup(invokeCore),
      async escapeToTray() { await invokeCore("escape_to_tray", {}); },
      async showAccountCacheFolder(accountId: string) {
        try {
          await invokeCore("show_account_cache_folder", { accountId });
        } catch { throw failure("unavailable"); }
      },
    } : {}),
    nativeFileDrop:nativeFileDropAdapter(invokeCore,listenCore),async onNotificationOpen(listener:(thread:ThreadKey,compose?:boolean)=>void){
    let active=true;
    const take=async()=>{
      try {
        const target = await invokeCore("take_notification_open", {});
        if (!active) return;
        if (validNotificationThread(target)) listener(target);
        else if (closed(target, ["thread", "compose"]) && target.compose === true && validNotificationThread(target.thread)) {
          listener(target.thread, true);
        }
      } catch {}
    };
    const stop=await listenCore("desktop-notification-open",()=>{void take();});
    void take();
    return ()=>{active=false;stop();};
  }, async copyCachedImage(input: CachedMediaDescriptor) {
    if (!validCachedMedia(input) || input.kind !== "image") throw failure("unsupported");
    try {
      await invokeCore("copy_cached_image", { sessionId: input.sessionId });
    } catch { throw failure("unavailable"); }
  }, async showCachedMediaFolder(input: CachedMediaDescriptor) {
    if (!validCachedMedia(input) || input.kind === "animation") throw failure("unsupported");
    try {
      await invokeCore("show_cached_media_folder", { sessionId: input.sessionId });
    } catch { throw failure("unavailable"); }
  }, async cachedMediaSource(input:CachedMediaDescriptor){
    const descriptor={...input};
    if(!validCachedMedia(descriptor))throw failure("unsupported");
    if(descriptor.kind==="image")return nativeImageSource(descriptor);
    let body:unknown;
    try{body=await invokeCore("cached_media_bytes",{sessionId:descriptor.sessionId,expectedMime:descriptor.mime,expectedLength:descriptor.byteLength});}
    catch{throw failure("unavailable");}
    return binaryMediaSource(descriptor,body);
  }};
}

export function validNotificationThread(value:unknown):value is ThreadKey {
  if(!value||typeof value!=="object"||Array.isArray(value))return false;
  const row=value as Record<string,unknown>;
  const id=(v:unknown)=>typeof v==="string"&&v.length>0&&new TextEncoder().encode(v).length<=256;
  return Object.keys(row).length===3&&id(row.accountId)&&id(row.chatId)&&(row.topicId===null||id(row.topicId));
}
