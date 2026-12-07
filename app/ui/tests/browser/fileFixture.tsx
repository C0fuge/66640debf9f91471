import { noAccountSignOut } from "./noAccountSignOut";
import { noFolderRules } from "./noFolderRules";
import { noPinnedOrder } from "./noPinnedOrder";
import { noGroupCreate } from "./noGroupCreate";
import { noPhotoUpload } from "./noPhotoUpload";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "../../src/App";
import { defaultPreferencesView } from "../../src/preferences/model";
import { draftFor } from "../../src/components/composer/drafts";
import { fileDraft } from "../../src/components/composer/fileIngress";
import type { ChatSummary, CoreChange, CoreClient, CoreRequest, FileStage, OutboxItem, ThreadKey } from "../../src/core";
import "../../src/styles.css";

// Typed receipt fixture only. No files, native dialogs, remote accounts or bytes.
const sessionId = "1".repeat(32);
const plugin = { pluginId: "fixture", name: "Fixture", brandColor: null, phase: "running" as const,
  capabilities: { "send.text": true, "send.file": true, "send.as_file": true, "send.spoiler": true }, authMethods: [], settingsSchema: null };
const accounts = ["Alpha", "Beta"].map(accountId => ({ accountId, pluginId: "fixture", label: accountId,
  enabled: true, phase: "running" as const, state: "connected", reconnecting: false }));
const listeners = new Set<(c: CoreChange) => void>();
const requests: CoreRequest[] = [];
const stages: FileStage[] = [];
let serial = 2, mode: "unknown" | "consumed" = "unknown", hold = false, removalUnknown = false, release: (() => void) | null = null;
const equal = (a: ThreadKey, b: ThreadKey) => JSON.stringify(a) === JSON.stringify(b);
const emit = (accountId: string) => listeners.forEach(l => l({ kind: "account", accountId }));
function chat(accountId: string): ChatSummary {
  return { thread: { accountId, chatId: "chat", topicId: "42" }, title: `${accountId} files`, kind: "group", archived: false,
    pinned: false, muted: false, isForum: null, canPost: true, unreadCount: 0, markedUnread: false, lastMessageAt: "0", lastMessagePreview: null, lastMessageKind: null };
}
const unused = async () => { throw { code: "unsupported" }; };
const client: CoreClient = {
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
  getAppPreferences: async()=>defaultPreferencesView(), saveAppPreferences: async()=>{throw {code:"unsupported"};},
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
    return structuredClone({ plugins: [plugin], accounts, mediaAccess: { saveCopy: false }, composerAccess: { chooseFile: true } });
  },
  listChats: async ({ accountId }) => [chat(accountId)],
  history: async () => ({ items: [], moreOlder: false, moreNewer: false, ownerContext: null }),
  listOutbox: async ({ thread }): Promise<OutboxItem[]> => [
    { kind: "sendFile", id: "previous-file", thread, state: "sending", doneBytes: "5", totalBytes: "12", echoRowKey: null, nextAttemptAt: null, outcomeUnknown: false },
    { kind: "sendFile", id: "failed-file", thread, state: "failed", doneBytes: null, totalBytes: null, echoRowKey: null, nextAttemptAt: null, outcomeUnknown: true },
  ],
  listFileStages: async params => {
    const items = stages.filter(s => equal(s.thread, params.thread) && (params.requestKey === null || s.requestKey === params.requestKey));
    return structuredClone({ sessionId, items: items.slice(0, 16), nextCursor: null, remainingRequestKeys: 4096 - stages.length });
  },
  startFileSelection: async params => {
    requests.push(structuredClone({ method: "startFileSelection", params }));
    const stage: FileStage = { ...params, stageId: (++serial).toString(16).padStart(32, "0"), state: "copying", name: "<report>.txt",
      bytes: "12", copiedBytes: "3", format: "other", outboxId: null, outboxRow: null, error: null };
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
    if (!stage || stage.state !== "ready") throw { code: "conflict" };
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
  fillGap: unused, enqueueText: unused, editText: unused, deleteMessages: unused, pinMessage: unused, unpinMessage: unused,
  refreshChatFlags: unused, setChatFlag: unused, setChatAutoDelete: unused,
  votePoll: unused, closePoll: unused, refreshPoll: unused, refreshMessageReactions: unused, setMessageReactions: unused, listMessageReactors: unused,
  startMediaDownload: unused, startMediaSave: unused, listMediaJobs: unused, cancelMediaJob: unused, openCachedMessage: unused, search: unused,
  addAccount: unused, getSettings: unused, saveSettings: unused, getAuthStep: unused, beginAuth: unused, submitAuth: unused, cancelAuth: unused,
};
declare global { interface Window { fileFixture: {
  requests(): CoreRequest[]; ready(account: string): void; mode(value: "unknown" | "consumed"): void;
  hold(): void; release(): void; capacity(): void; removalUnknown(): void; removalCaption(): string; clearRemovalFixture(): void; storageFailure(): void; reset(): void; draft(): string;
} } }
window.fileFixture = {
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
