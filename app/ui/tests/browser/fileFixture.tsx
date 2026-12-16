import { noAccountSignOut } from "./noAccountSignOut";
import { noFolderRules } from "./noFolderRules";
import { noPinnedOrder } from "./noPinnedOrder";
import { noGroupCreate } from "./noGroupCreate";
import { noPhotoUpload } from "./noPhotoUpload";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "../../src/App";
import { createNativeClient } from "../../src/core/adapters/native";
import type { listen } from "@tauri-apps/api/event";
import type { NativeDropBounds, NativeDropNotice } from "../../src/core/nativeFileDrop";
import { defaultPreferencesView } from "../../src/preferences/model";
import { draftFor } from "../../src/components/composer/drafts";
import { fileDraft } from "../../src/components/composer/fileIngress";
import type { ChatSummary, CoreChange, CoreClient, CoreRequest, FileStage, OutboxItem, PluginSummary, ThreadKey } from "../../src/core";
import { recordingStageKind, type BeginFileImport, type FileImportTarget, type RecordingEnqueue } from "../../src/core/fileImport";
import "../../src/styles.css";

const options = new URLSearchParams(location.search);
const importSupport = options.has("import");
const nativeSupport = options.has("nativeDrop");
const voiceSupport = options.has("voice");
const videoNoteSupport = options.has("videoNote");
const voiceLock = options.has("voiceLock");
const silentFileSupport = options.has("silentFile");
const silentAlbumSupport = options.has("silentAlbum");
const scheduledFileReplySupport = options.has("scheduleFileReply");
const scheduledFileSupport = options.has("scheduleFile") || scheduledFileReplySupport;
const scheduledAlbumSupport = options.has("scheduleAlbum");

// Typed synthetic receipts. The import scenario alone receives disposable fixture bytes.
const sessionId = "1".repeat(32);
const plugin: PluginSummary = { pluginId: importSupport || scheduledFileSupport || scheduledAlbumSupport ? "telegram" : "fixture", name: "Fixture", brandColor: null, phase: "running",
  capabilities: { "send.text": true, "send.file": true, "send.as_file": true, "send.spoiler": true,
    ...(importSupport || scheduledFileSupport || scheduledAlbumSupport ? { "send.album": { layout: "grouped_messages", max: 10 } } : {}),
    ...(importSupport ? { "send.entities": { types: ["bold", "mention"] } } : {}),
    ...(scheduledFileSupport ? { "send.schedule": true, "send.schedule_file": true } : {}),
    ...(scheduledAlbumSupport ? { "send.schedule": true, "send.schedule_album": true } : {}),
    ...(silentFileSupport || silentAlbumSupport ? { "send.silent": true } : {}),
    ...(voiceSupport && !options.has("noVoiceCap") ? { "send.voice": true } : {}),
    ...(videoNoteSupport && !options.has("noVideoNoteCap") ? { "send.video_note": true } : {}) },
  ...(scheduledAlbumSupport || scheduledFileSupport || importSupport ? { negotiatedApi: { major: 1, minor: scheduledAlbumSupport ? 20 : scheduledFileSupport ? 19 : 17 } } : {}),
  authMethods: [], settingsSchema: null };
const accounts = ["Alpha", "Beta"].map(accountId => ({ accountId, pluginId: plugin.pluginId, label: accountId,
  enabled: true, phase: "running" as const, state: "connected", reconnecting: false }));
const listeners = new Set<(c: CoreChange) => void>();
const requests: CoreRequest[] = [];
const stages: FileStage[] = [];
const scheduledFiles = new Map<FileStage, OutboxItem>();
let loseFileSchedule = false;
let loseAlbumSchedule = false;
let fileReplyGateway = scheduledFileReplySupport;
const imports = new Map<string, { start: BeginFileImport; bytes: number[] }>();
let holdImportStep: "begin" | "append" | "finish" | null = null;
let releaseImport: (() => void) | null = null;
let lostFinish = false;
let lostVoice = false;
let holdVoice = false;
let releaseVoice: (() => void) | null = null;
let locked = false;
const lockView = () => ({ configured: true, locked, idleSeconds: 300, retryAfterMs: 0 });
const publishLock = () => listeners.forEach(listener => listener({ kind: "appLockChanged" }));
function transferPause(step: typeof holdImportStep) {
  if (holdImportStep !== step) return Promise.resolve();
  holdImportStep = null;
  return new Promise<void>(resolve => { releaseImport = resolve; });
}
function matchedImport(target: FileImportTarget) {
  const item = imports.get(target.importId);
  if (!item || item.start.sessionId !== target.sessionId || !equal(item.start.thread, target.thread)) throw { code: "conflict" };
  return item;
}

let serial = 2, mode: "unknown" | "consumed" = "unknown", hold = false, removalUnknown = false, release: (() => void) | null = null;
const equal = (a: ThreadKey, b: ThreadKey) => JSON.stringify(a) === JSON.stringify(b);
const nativeCommands: { command: string; args: Record<string, unknown> }[] = [];
const nativeHandlers = new Set<(value: unknown) => void>();
const nativeDocument = "d".repeat(32);
let armed: { thread: ThreadKey; sessionId: string; viewId: string; bounds: NativeDropBounds } | null = null;
let sequence = 0, failNative = false, holdNative = false;
let pasteSequence = 0, pasteFocus: string | null = null;
let nativeStatusFailure: "unavailable" | "conflict" | null = null;
let releaseNative: (() => void) | null = null;
const nativeTargets = new Map<string, { viewId: string; batchId: string; index: number; pasteFocusId?: string }>();
const nativeStages = new Map<string, { stage: FileStage; viewId: string; pasteFocusId?: string }>();
const mockNativeListen: typeof listen = async (event, listener, options) => {
  if (event !== "native-file-drop" || JSON.stringify(options?.target) !== JSON.stringify({ kind: "WebviewWindow", label: "main" })) {
    throw Error("wrong native event target");
  }
  const callback = (value: unknown) => listener({ event, id: 1, payload: value as never });
  nativeHandlers.add(callback);
  return () => { nativeHandlers.delete(callback); };
};
const native = createNativeClient(async (command, args) => {
  nativeCommands.push(structuredClone({ command, args }));
  if (command === "native_file_drop_document") return nativeDocument;
  if (args.documentId !== nativeDocument || typeof args.viewId !== "string") throw Error("wrong native document");
  if (command === "arm_native_file_drop" || command === "disarm_native_file_drop") {
    if (typeof args.sequence !== "number" || args.sequence <= sequence) return false;
    sequence = args.sequence;
    if (command === "arm_native_file_drop") {
      armed = args as unknown as NonNullable<typeof armed>;
    } else if (armed?.viewId === args.viewId) {
      armed = null;
      pasteFocus = null;
      for (const [id, file] of nativeTargets) if (file.viewId === args.viewId) nativeTargets.delete(id);
      for (const { stage, viewId } of nativeStages.values()) {
        if (viewId === args.viewId && stage.state === "copying") stage.state = "cancelled";
      }
    }
    return true;
  }
  if (command === "set_native_file_paste_focus") {
    if (typeof args.sequence !== "number" || args.sequence <= pasteSequence) return false;
    pasteSequence = args.sequence;
    if (armed?.viewId !== args.viewId) return false;
    const next = typeof args.focusId === "string" ? args.focusId : null;
    if (pasteFocus === next) return true;
    for (const [id, file] of nativeTargets) if (file.pasteFocusId && file.pasteFocusId === pasteFocus) nativeTargets.delete(id);
    for (const record of nativeStages.values()) {
      if (record.pasteFocusId && record.pasteFocusId === pasteFocus && record.stage.state === "copying") record.stage.state = "cancelled";
    }
    pasteFocus = next;
    return true;
  }
  if (command === "discard_native_file_drop_batch") {
    for (const [id, file] of nativeTargets) if (file.viewId === args.viewId && file.batchId === args.batchId) nativeTargets.delete(id);
    return true;
  }
  if (command === "stage_native_file_drop") {
    const target = nativeTargets.get(String(args.dropId));
    if (!target || !armed || target.viewId !== armed.viewId || armed.viewId !== args.viewId
      || target.pasteFocusId !== undefined && target.pasteFocusId !== pasteFocus
      || args.sessionId !== sessionId || !equal(args.thread as ThreadKey, armed.thread) || typeof args.requestKey !== "string"
      || [...nativeTargets.values()].some(file => file.batchId === target.batchId && file.index < target.index)) {
      return { ok:false, error:{ code:"conflict" } };
    }
    nativeTargets.delete(String(args.dropId));
    if (failNative) { failNative = false; return { ok:false, error:{ code:"conflict" } }; }
    const stage: FileStage = { thread: structuredClone(armed.thread), sessionId, requestKey: args.requestKey,
      stageId: (++serial).toString(16).padStart(32, "0"), state: "copying", name: `desktop-file-${target.index + 1}.png`,
      bytes: "7", copiedBytes: "0", format: "png", outboxId: null, outboxRow: null, error: null };
    nativeStages.set(stage.stageId, { stage, viewId: armed.viewId, pasteFocusId: target.pasteFocusId });
    stages.unshift(stage);
    emit(stage.thread.accountId);
    if (holdNative) {
      holdNative = false;
      await new Promise<void>(resolve => { releaseNative = resolve; });
    }
    return { ok:true, value:structuredClone(stage) };
  }
  throw Error("unexpected native command");
}, mockNativeListen);

const emit = (accountId: string) => listeners.forEach(l => l({ kind: "account", accountId }));
function chat(accountId: string): ChatSummary {
  return { thread: { accountId, chatId: "chat", topicId: "42" }, title: `${accountId} files`, kind: "group", archived: false,
    pinned: false, muted: false, isForum: null, canPost: true, unreadCount: 0, markedUnread: false, lastMessageAt: "0", lastMessagePreview: null, lastMessageKind: null };
}
const unused = async () => { throw { code: "unsupported" }; };
async function enqueueRecording(method: "enqueueVoice" | "enqueueVideoNote", params: RecordingEnqueue) {
  requests.push(structuredClone({ method, params }));
  const stage = stages.find(row => row.stageId === params.stageId && row.sessionId === params.sessionId && equal(row.thread, params.thread));
  if (!stage || stage.state !== "ready" || recordingStageKind(stage) !== (method === "enqueueVoice" ? "voice" : "video_note")) {
    throw { code: "conflict" };
  }
  if (holdVoice) {
    holdVoice = false;
    await new Promise<void>(resolve => { releaseVoice = resolve; });
    releaseVoice = null;
  }
  stage.outboxId = (++serial).toString(16).padStart(32, "0");
  if (lostVoice) {
    lostVoice = false;
    stage.state = "admissionUnknown";
    stage.outboxRow = "missing";
    stage.error = { code: "unavailable", reason: "admissionUnknown", outcomeUnknown: true };
    emit(params.thread.accountId);
    throw { code: "unavailable", outcomeUnknown: true };
  }
  stage.state = "enqueued";
  stage.outboxRow = "present";
  emit(params.thread.accountId);
  return structuredClone(stage);
}

const client: CoreClient = {
  ...(voiceLock ? {
    getAppLock: async () => lockView(),
    appLockActivity: async () => lockView(),
    lockApp: async () => { locked = true; publishLock(); return lockView(); },
    unlockApp: async ({ passcode }: { passcode: string }) => {
      if (passcode !== "2468") throw { code: "conflict" };
      locked = false;
      publishLock();
      return lockView();
    },
    configureAppLock: async () => lockView(),
  } : {}),
  ...(nativeSupport ? { nativeFileDrop: native.nativeFileDrop } : {}),
  ...noPinnedOrder,
  ...noFolderRules,
  ...noAccountSignOut,
  ...noGroupCreate,
  ...noPhotoUpload,
  readGroupPhoto: async () => { throw Error("Unexpected photo read"); },
  removeGroupPhoto: async () => { throw Error("Unexpected photo removal"); },
  readGroupInviteChoices: async () => { throw Error("Unexpected member invite choices"); },
  readGroupMemberInvite: async () => { throw Error("Unexpected member invite preview"); },
  readGroupMemberAdmin: async () => { throw Error("Unexpected member admin preview"); },
  readGroupJoinRequests: async () => { throw Error("Unexpected requests read"); },
  checkGroupJoinRequest: async () => { throw Error("Unexpected request check"); },
  answerGroupJoinRequest: async () => { throw Error("Unexpected request answer"); },
  setGroupMemberAdmin: async () => { throw Error("Unexpected member admin mutation"); },
  readGroupMemberBan: async () => { throw Error("Unexpected member ban preview"); },
  setGroupMemberBan: async () => { throw Error("Unexpected member ban mutation"); },
  inviteGroupMember: async () => { throw Error("Unexpected member invite mutation"); },
  readGroupPermissions: async () => { throw Error("Unexpected permissions read"); },
  setGroupPermissions: async () => { throw Error("Unexpected permissions write"); },
  readGroupInviteLink: async () => { throw Error("Unexpected invite read"); },
  useGroupInviteLink: async () => { throw Error("Unexpected invite action"); },
  readGroupSlowMode: async () => { throw Error("Unexpected slow mode read"); },
  setGroupSlowMode: async () => { throw Error("Unexpected slow mode write"); },
  readGroupMetadata: async () => { throw Error("Unexpected group metadata read"); },
  setGroupTitle: async () => { throw Error("Unexpected group title change"); },
  setGroupAbout: async () => { throw Error("Unexpected group description change"); },
  openCachedMedia: async () => { throw Error("Unexpected cached-media fixture read"); },
  closeCachedMedia: async () => { throw Error("Unexpected cached-media fixture close"); },
  listCommonChats: async () => { throw Error("Unexpected common-chat fixture read"); },
  listBlockedUsers: async () => { throw Error("Unexpected blocked-user fixture read"); },
  listBotCommands: async () => { throw Error("Unexpected bot command read"); },
  listMessageReplies: async () => { throw Error("Unexpected message replies read"); },
  listMessageReaders: async () => { throw Error("Unexpected message readers read"); },
  translateMessage: async () => { throw Error("Unexpected message translation read"); },
  getStickerChoicePack: async () => { throw Error("Unexpected selected sticker pack read"); },
  setStickerPackInstalled: async () => { throw Error("Unexpected sticker pack mutation"); },
  searchStickerPacks: async () => { throw Error("Unexpected sticker pack search"); },
  listInstalledStickerPacks: async () => { throw Error("Unexpected installed sticker pack read"); },
  getStickerPackChoices: async () => { throw Error("Unexpected addressed sticker pack read"); },
  listStickerSendReceipts: async () => { throw Error("Unexpected cached sticker receipt read"); },
  enqueueSticker: async () => { throw Error("Unexpected sticker send admission"); },
  getStickerAdmission: async () => { throw Error("Unexpected sticker admission read"); },
  openStickerClip: async () => { throw Error("Unexpected sticker clip read"); },
  listSavedGifs: async () => { throw Error("Unexpected saved GIF list"); },
  openSavedGif: async () => { throw Error("Unexpected saved GIF read"); },
  openStickerThumbnail: async () => { throw Error("Unexpected sticker thumbnail read"); },
  listStickerChoices: async () => { throw Error("Unexpected sticker choices read"); },
  listChatFolders: async ({accountId}) => ({accountId,context:null,status:"cached",items:[]}),
  readFolderManagement: async () => { throw Error("Unexpected manual folder read"); },
  createChatFolder: async () => { throw Error("Unexpected manual folder create"); },
  renameChatFolder: async () => { throw Error("Unexpected manual folder rename"); },
  deleteChatFolder: async () => { throw Error("Unexpected manual folder delete"); },
  setChatFolderChats: async () => { throw Error("Unexpected manual folder membership change"); },
  refreshChatFolders: async () => { throw Error("Unexpected native folder refresh"); },
  listFolderChats: async () => { throw Error("Unexpected scoped folder cache read"); },
  setStickerFavorite: async () => { throw Error("Unexpected sticker favorite write"); },
  listAccountSessions: async () => { throw Error("Unexpected session list"); },
  terminateAccountSessions: async () => { throw Error("Unexpected session termination"); },
  lookupUsername: async () => { throw Error("Unexpected contact lookup"); },
  lookupPhone: async () => { throw Error("Unexpected phone lookup"); },
  setContact: async () => { throw Error("Unexpected contact write"); },
  setUserBlocked: async () => { throw Error("Unexpected blocked-user fixture write"); },
  createChatTopic: unused, editChatTopic: unused, pinChatTopic: unused,
  getAppPreferences: async()=> {
    const view = defaultPreferencesView();
    if (options.has("ru")) view.preferences.locale = "ru";
    return view;
  }, saveAppPreferences: async()=>{throw {code:"unsupported"};},
  reviewChatLeave:unused,discardChatLeave:unused,leaveChat:unused,chatLeaveStatus:unused,
  readOwnProfileEdit:unused,reviewOwnProfileUpdate:unused,updateOwnProfile:unused,ownProfileUpdateStatus:unused,discardOwnProfileUpdate:unused,
  openProfilePhoto: unused, getOwnProfile: unused, getSenderProfile: unused,
  listChatTopics: unused, getChatTopic: unused,
  listChatMembers: unused,
  searchMedia: unused,
  listScheduledMessages: unused,
  editScheduledMessage: unused,
  deleteScheduledMessage: unused,
  sendScheduledMessageNow: unused,
  listPinnedMessages: unused,
  subscribe: async listener => { listeners.add(listener); return () => { listeners.delete(listener); }; },
  inventory: async () => {
    if (new URLSearchParams(location.search).has("storageFailed")) throw { code: "unavailable", reason: "storageUnavailable" };
    return structuredClone({ plugins: [plugin], accounts, mediaAccess: { saveCopy: false }, composerAccess: { chooseFile: true,
      ...(importSupport ? { importFile: true as const } : {}), ...(voiceSupport ? { voiceUpload: true as const } : {}),
      ...(videoNoteSupport ? { videoNoteUpload: true as const } : {}), ...(silentFileSupport ? { silentFile: true as const } : {}),
      ...(scheduledFileSupport ? { scheduleFile: true as const } : {}),
      ...(fileReplyGateway ? { scheduleFileReply: true as const } : {}),
      ...(scheduledAlbumSupport ? { scheduleAlbum: true as const } : {}), ...(silentAlbumSupport ? { silentAlbum: true as const } : {}),
      ...(silentAlbumSupport || scheduledAlbumSupport ? { albumReply: true as const } : {}) } });
  },
  listChats: async ({ accountId }) => [chat(accountId)],
  history: async ({ thread }) => ({ items: importSupport ? [{ kind: "message", message: { rowKey: "1", messageId: "reply-target", topicId: thread.topicId,
    direction: "in", senderName: "Fixture sender", text: "Source message for reply", sentAt: "42", entities: [], mediaKind: null,
    edited: false, deleted: false, delivery: null, replyTo: null } }] : [], moreOlder: false, moreNewer: false,
    ownerContext: importSupport ? { accountId: thread.accountId, sessionId: "a".repeat(32), contextToken: "b".repeat(32) } : null }),
  listOutbox: async ({ thread }): Promise<OutboxItem[]> => [
    ...structuredClone([...scheduledFiles].filter(([stage]) => equal(stage.thread, thread) && stage.state === "enqueued").map(([, item]) => item)),
    { kind: "sendFile", id: "previous-file", thread, state: "sending", doneBytes: "5", totalBytes: "12", echoRowKey: null, nextAttemptAt: null, outcomeUnknown: false },
    { kind: "sendFile", id: "failed-file", thread, state: "failed", doneBytes: null, totalBytes: null, echoRowKey: null, nextAttemptAt: null, outcomeUnknown: true },
  ],
  listFileStages: async params => {
    const items = stages.filter(s => equal(s.thread, params.thread) && (params.requestKey === null || s.requestKey === params.requestKey));
    if (nativeStatusFailure && params.requestKey !== null
      && items.some(item => item.state === "copying" && nativeStages.has(item.stageId))) {
      const code = nativeStatusFailure;
      nativeStatusFailure = null;
      throw { code };
    }
    return structuredClone({ sessionId, items: items.slice(0, 16), nextCursor: null, remainingRequestKeys: 4096 - stages.length });
  },
  beginFileImport: async params => {
    requests.push(structuredClone({ method: "beginFileImport", params }));
    if (!importSupport || imports.size || params.sessionId !== sessionId || !equal(params.thread, chat(params.thread.accountId).thread)) throw { code: "conflict" };
    const importId = (++serial).toString(16).padStart(32, "0");
    imports.set(importId, { start: structuredClone(params), bytes: [] });
    await transferPause("begin");
    return { importId, nextOffset: "0" };
  },
  appendFileImport: async params => {
    requests.push(structuredClone({ method: "appendFileImport", params }));
    await transferPause("append");
    const item = matchedImport(params);
    const bytes = atob(params.chunk);
    if (params.offset !== String(item.bytes.length) || bytes.length < 1 || bytes.length > 48 * 1024) throw { code: "conflict" };
    for (const byte of bytes) item.bytes.push(byte.charCodeAt(0));
    return { nextOffset: String(item.bytes.length) };
  },
  finishFileImport: async params => {
    requests.push(structuredClone({ method: "finishFileImport", params }));
    const item = matchedImport(params);
    if (item.start.size !== String(item.bytes.length)) throw { code: "conflict" };
    imports.delete(params.importId);
    const png = item.bytes.slice(0, 8).join(",") === "137,80,78,71,13,10,26,10";
    const voice = item.start.purpose === "voice";
    const videoNote = item.start.purpose === "video_note";
    if (voice && (!voiceSupport || item.start.name !== "voice.ogg" || item.bytes.slice(0, 4).join(",") !== "79,103,103,83")) {
      throw { code: "invalid_request" };
    }
    if (videoNote && (!videoNoteSupport || item.start.name !== "video-note.mp4" || item.bytes.slice(4, 8).join(",") !== "102,116,121,112")) {
      throw { code: "invalid_request" };
    }
    const stage: FileStage = { thread: params.thread, sessionId, requestKey: item.start.requestKey, stageId: params.importId, state: "ready",
      name: item.start.name, bytes: item.start.size, copiedBytes: item.start.size, format: png ? "png" : videoNote ? "mp4" : "other",
      outboxId: null, outboxRow: null, error: null, ...(voice ? { voice: true as const } : {}),
      ...(videoNote ? { videoNote: true as const } : {}) };
    stages.unshift(stage);
    emit(params.thread.accountId);
    await transferPause("finish");
    if (lostFinish) { lostFinish = false; throw { code: "unavailable", outcomeUnknown: true }; }
    return structuredClone(stage);
  },
  cancelFileImport: async params => {
    requests.push(structuredClone({ method: "cancelFileImport", params }));
    if (imports.has(params.importId)) { matchedImport(params); imports.delete(params.importId); }
    else {
      const stage = stages.find(row => row.stageId === params.importId && row.sessionId === params.sessionId && equal(row.thread, params.thread));
      if (!stage || stage.state !== "ready") throw { code: "conflict" };
      stage.state = "cancelled";
    }
    emit(params.thread.accountId);
    return null;
  },
  enqueueVoice: params => enqueueRecording("enqueueVoice", params),
  enqueueVideoNote: params => enqueueRecording("enqueueVideoNote", params),
  sendStagedAlbum: async params => {
    requests.push(structuredClone({ method: "sendStagedAlbum", params }));
    const selected = params.stageIds.map(id => {
      const stage = stages.find(row => row.stageId === id && row.sessionId === params.sessionId && equal(row.thread, params.thread));
      if (!stage || stage.state !== "ready" || recordingStageKind(stage)) throw { code: "conflict" };
      return stage;
    });
    if (params.scheduleAt !== undefined) {
      if (!scheduledAlbumSupport || params.silent) throw { code: "unsupported" };
      if (loseAlbumSchedule) { loseAlbumSchedule = false; throw { code: "unavailable", outcomeUnknown: true }; }
    }
    for (const stage of selected) stage.state = "albumSent";
    emit(params.thread.accountId);
    if (params.scheduleAt !== undefined) return { status: "scheduled", scheduleAt: params.scheduleAt,
      scheduledMessageIds: selected.map((_, index) => String(600 + index)) };
    return { status: "sent", messageId: "album-ack" };
  },
  startFileSelection: async params => {
    requests.push(structuredClone({ method: "startFileSelection", params }));
    const stage: FileStage = { ...params, stageId: (++serial).toString(16).padStart(32, "0"), state: "copying", name: scheduledFileSupport ? "<report>.png" : "<report>.txt",
      bytes: "12", copiedBytes: "3", format: scheduledFileSupport ? "png" : "other", outboxId: null, outboxRow: null, error: null };
    stages.unshift(stage); emit(params.thread.accountId);
    if (hold) {
      hold = false;
      return new Promise(resolve => { release = () => { stage.state = "ready"; stage.copiedBytes = "12"; emit(stage.thread.accountId); resolve(structuredClone(stage)); }; });
    }
    throw { code: "unavailable", outcomeUnknown: true }; // A real retained receipt recovers this lost reply.
  },
  enqueueFile: async params => {
    requests.push(structuredClone({ method: "enqueueFile", params }));
    const stage = stages.find(s => s.stageId === params.stageId && equal(s.thread, params.thread) && s.sessionId === params.sessionId);
    if (!stage || stage.state !== "ready" || recordingStageKind(stage)) throw { code: "conflict" };
    if (params.scheduleAt !== undefined) {
      if (!scheduledFileSupport || params.silent || params.replyTo && !fileReplyGateway) throw { code: "unsupported" };
      if (loseFileSchedule) { loseFileSchedule = false; throw { code: "unavailable", outcomeUnknown: true }; }
      stage.state = "verifying";
      scheduledFiles.set(stage, { kind: "sendFile", id: (++serial).toString(16).padStart(32, "0"), thread: stage.thread,
        state: "queued", scheduleAt: params.scheduleAt, doneBytes: null, totalBytes: null, echoRowKey: null, nextAttemptAt: null, outcomeUnknown: false });
      emit(stage.thread.accountId);
      return structuredClone(stage);
    }
    if (Object.hasOwn(params, "replyTo")) throw { code: "invalid_request" };
    stage.outboxId = (serial + 100).toString(16).padStart(32, "0"); stage.outboxRow = "missing";
    stage.state = mode === "unknown" ? "admissionUnknown" : "enqueued";
    stage.error = mode === "unknown" ? { code: "unavailable", reason: "admissionUnknown", outcomeUnknown: true } : null;
    emit(stage.thread.accountId);
    if (mode === "unknown") throw { code: "unavailable", outcomeUnknown: true };
    return structuredClone(stage);
  },
  cancelFileSelection: async params => {
    requests.push(structuredClone({ method: "cancelFileSelection", params }));
    const stage = stages.find(s => s.stageId === params.stageId && equal(s.thread, params.thread));
    if (!stage || !["ready", "copying", "choosing"].includes(stage.state)) throw { code: "conflict" };
    if (removalUnknown) {
      removalUnknown = false;stage.state = "failed";stage.error = { code: "unavailable", reason: "storage", outcomeUnknown: true };
      emit(stage.thread.accountId);throw { code: "unavailable", outcomeUnknown: true };
    }
    stage.state = "cancelled"; emit(stage.thread.accountId); return structuredClone(stage);
  },
  retryOutbox: unused, cancelOutbox: unused,
  enqueueText: async params => {
    requests.push(structuredClone({ method: "enqueueText", params }));
    if (!importSupport) return unused();
    return { thread: params.thread, kind: "sendText", id: "text-ack", state: "queued", echoRowKey: null,
      nextAttemptAt: null, doneBytes: null, totalBytes: null, outcomeUnknown: false };
  },
  fillGap: unused, editText: unused, deleteMessages: unused, pinMessage: unused, unpinMessage: unused,
  refreshChatFlags: unused, setChatFlag: unused, setChatAutoDelete: unused,
  votePoll: unused, closePoll: unused, refreshPoll: unused, refreshMessageReactions: unused, setMessageReactions: unused, listMessageReactors: unused,
  startMediaDownload: unused, startMediaSave: unused, listMediaJobs: unused, cancelMediaJob: unused, openCachedMessage: unused, search: unused,
  addAccount: unused, getSettings: unused, saveSettings: unused, getAuthStep: unused, beginAuth: unused, submitAuth: unused, cancelAuth: unused,
};
declare global { interface Window { fileFixture: {
  requests(): CoreRequest[]; ready(account: string): void; mode(value: "unknown" | "consumed"): void;
  advanceFileSchedule(state: "queued" | "sending" | "sent"): void; loseFileSchedule(): void; cycleFileAccount(accountId: string): void;
  loseAlbumSchedule(): void;
  fileReplyAvailable(value: boolean): void; clearFileReply(): void; notifyFileReplyRead(): void;
  hold(): void; release(): void; capacity(): void; removalUnknown(): void; removalCaption(): string; clearRemovalFixture(): void; storageFailure(): void; reset(): void; draft(): string;
  holdImport(step: "begin" | "append" | "finish"): void; importHeld(): boolean; releaseImport(): void; loseFinish(): void;
  loseVoice(): void; holdVoice(): void; voiceHeld(): boolean; releaseVoice(): void; voiceReset(accountId: string): void; announce(accountId: string): void;
  nativeCommands(): typeof nativeCommands; nativeArmed(): typeof armed; nativePasteFocus(): typeof pasteFocus;
  emitNative(value: unknown): void; finishNative(): void; holdNative(): void; nativeHeld(): boolean; releaseNative(): void; failNative(): void;
  failNativeStatus(code: NonNullable<typeof nativeStatusFailure>): void; failNativeReceipt(outcomeUnknown: boolean): void;

} } }
window.fileFixture = {
  advanceFileSchedule(state) {
    for (const [stage, item] of scheduledFiles) {
      if (item.state === "sent") continue;
      stage.state = "enqueued";
      stage.outboxId = item.id;
      stage.outboxRow = "present";
      item.state = state;
      if (state === "sent") item.scheduledMessageId = "123";
      emit(stage.thread.accountId);
    }
  },
  loseFileSchedule() { loseFileSchedule = true; },
  loseAlbumSchedule() { loseAlbumSchedule = true; },
  fileReplyAvailable(value) { fileReplyGateway = value; listeners.forEach(listener => listener({ kind: "inventory" })); },
  clearFileReply() { draftFor(client, chat("Alpha").thread).update({ reply: null }); },
  notifyFileReplyRead() { listeners.forEach(listener => listener({ kind: "composerDraft", ...chat("Alpha").thread })); },
  cycleFileAccount(accountId) {
    const account = accounts.find(row => row.accountId === accountId);
    if (!account) throw Error("Missing synthetic account");
    account.state = "disconnected";
    emit(accountId);
    account.state = "connected";
    emit(accountId);
  },
  nativeCommands() { return structuredClone(nativeCommands); },
  nativeArmed() { return armed ? structuredClone(armed) : null; },
  nativePasteFocus() { return pasteFocus; },
  emitNative(value) {
    const notice = value as NativeDropNotice;
    if (notice && typeof notice.dropId === "string") nativeTargets.set(notice.dropId,
      { viewId: notice.viewId, batchId: notice.batchId, index: notice.index, pasteFocusId: notice.pasteFocusId });
    nativeHandlers.forEach(listener => listener(value));
  },
  finishNative() {
    const item = [...nativeStages.values()].find(record => record.stage.state === "copying");
    if (item) { item.stage.state = "ready"; item.stage.copiedBytes = "7"; emit(item.stage.thread.accountId); }
  },
  holdNative() { holdNative = true; },
  nativeHeld() { return releaseNative !== null; },
  releaseNative() { releaseNative?.(); releaseNative = null; },
  failNative() { failNative = true; },
  failNativeStatus(code) { nativeStatusFailure = code; },
  failNativeReceipt(outcomeUnknown) {
    const item = [...nativeStages.values()].find(record => record.stage.state === "copying");
    if (!item) throw Error("missing original native transfer");
    item.stage.state = "failed";
    item.stage.error = { code: "unavailable", reason: "storage", outcomeUnknown };
    emit(item.stage.thread.accountId);
  },

  holdImport(step) { holdImportStep = step; },
  importHeld() { return releaseImport !== null; },
  releaseImport() { releaseImport?.(); releaseImport = null; },
  loseFinish() { lostFinish = true; },
  loseVoice() { lostVoice = true; },
  holdVoice() { holdVoice = true; },
  voiceHeld() { return releaseVoice !== null; },
  releaseVoice() { releaseVoice?.(); },
  voiceReset(accountId) { listeners.forEach(listener => listener({ kind: "accountVoiceCaptureReset", accountId })); },
  announce(accountId) { emit(accountId); },
  removalUnknown() { removalUnknown = true; },
  removalCaption() { const stage = stages.find(s => s.state === "failed" && s.error?.reason === "storage"); return stage ? fileDraft(client, stage).caption : ""; },
  // A separate synthetic scenario starts after the retained-removal assertions.
  clearRemovalFixture() { const n = stages.findIndex(s => s.state === "failed" && s.error?.reason === "storage"); if (n >= 0) stages.splice(n, 1);emit("Alpha"); },
  storageFailure() { listeners.forEach(listener => listener({ kind: "storageUnavailable" })); },
  reset() { listeners.forEach(listener => listener({ kind: "reset" })); },
  draft: () => draftFor(client, chat("Alpha").thread).snapshot().text,
  requests: () => structuredClone(requests),
  ready(account) { const s = stages.find(s => s.thread.accountId === account && s.state === "copying"); if (s) { s.state = "ready"; s.copiedBytes = "12"; emit(account); } },
  mode(value) { mode = value; }, hold() { hold = true; }, release() { release?.(); release = null; },
  capacity() {
    const s = stages.find(s => s.thread.accountId === "Alpha" && s.state === "ready");
    if (s) { s.state = "failed"; s.error = { code: "conflict", reason: "capacity", outcomeUnknown: false }; emit("Alpha"); }
  },
};
createRoot(document.getElementById("root")!).render(<StrictMode><App client={client} /></StrictMode>);
