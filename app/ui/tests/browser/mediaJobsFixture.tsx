import { noAccountSignOut } from "./noAccountSignOut";
import { noFolderRules } from "./noFolderRules";
import { noPinnedOrder } from "./noPinnedOrder";
import { noGroupCreate } from "./noGroupCreate";
import { noPhotoUpload } from "./noPhotoUpload";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "../../src/App";
import { defaultPreferencesView } from "../../src/preferences/model";
import { blobMediaSource } from "../../src/core/mediaSource";
import type { ChatSummary, CoreChange, CoreClient, CoreRequest, MediaJob, MediaStart, Message, ThreadKey } from "../../src/core";
import "../../src/styles.css";

// Synthetic receipts only: no native chooser, local file, bytes or account access.
const route = new URLSearchParams(location.search);
const albumMode = route.has("album"), olderMode = route.has("older"), oversized = route.has("oversized");
const plugin = { pluginId: "fixture", name: "Fixture", brandColor: null, phase: "running" as const,
  capabilities: { "media.download": true, ...(albumMode ? { "media.attachments": true } : {}),
    ...(olderMode ? { "media.search": true } : {}) }, authMethods: [], settingsSchema: null };
const accounts = ["Alpha", "Beta"].map(accountId => ({ accountId, pluginId: "fixture", label: accountId,
  enabled: true, phase: "running" as "running" | "stopped", state: "connected", reconnecting: false }));
const listeners = new Set<(change: CoreChange) => void>();
const requests: CoreRequest[] = [];
const jobs: MediaJob[] = [];
let saveCopy = albumMode, serial = 0, copies = 0;
let first: { params: MediaStart; reject: (cause: unknown) => void } | null = null;
let firstUsed = albumMode || route.has("inline");
let changeAlbum = false;
let olderCaption = "Album caption";
let completionProof: "normal" | "wrongJob" | "held" | "wrongGeneration" = "normal";
let releaseProof: (() => void) | null = null;
let holdWindowProof = false;
let releaseWindowProof: (() => void) | null = null;
let previewSources = 0;
const deleted = new Set<string>();
const sessionId = "fixture-session";
const generation = "12:1";
const previewSession = "c".repeat(32);
const previewImage = new Blob([Uint8Array.from(atob("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+a0BsAAAAASUVORK5CYII="),
  char => char.charCodeAt(0))], { type: "image/png" });
const ownerContext = (accountId: string) => ({ accountId, sessionId: "a".repeat(32), contextToken: "b".repeat(32) });
const topic = (accountId: string): ThreadKey => ({ accountId, chatId: "same-chat", topicId: "42" });
const equalThread = (a: ThreadKey, b: ThreadKey) => a.accountId === b.accountId && a.chatId === b.chatId && a.topicId === b.topicId;
const emit = (accountId: string) => listeners.forEach(listener => listener({ kind: "account", accountId }));
// Native admission invalidates a sign-out review before dispatching these
// requests, including the list that supplies the download's session ID.
const invalidateSignOutReview = (accountId: string) =>
  listeners.forEach(listener => listener({ kind: "accountSignOutInvalidated", accountId }));
function chat(accountId: string): ChatSummary {
  return { thread: { accountId, chatId: "same-chat", topicId: null }, title: `${accountId} attachments`, kind: "group",
    archived: false, pinned: false, muted: false, isForum: null, canPost: true, unreadCount: 0, markedUnread: false,
    lastMessageAt: "0", lastMessagePreview: "Synthetic attachment", lastMessageKind: "document" };
}
function records(accountId: string): Message[] {
  const message: Message = { rowKey: "1", messageId: "same-message", topicId: "42", direction: "out", senderName: null,
    sentAt: "0", text: `${accountId} download caption`, entities: [], mediaKind: "document", edited: false, deleted: deleted.has(accountId), delivery: null, replyTo: null,
    attachment: { kind: "document", name: "spoiler-fixture.bin", mime: "application/octet-stream", bytes: "7",
      width: null, height: null, durationSeconds: null, hasSpoiler: true } };
  if (albumMode) {
    const photo = { ...message.attachment!, kind: "photo", attachmentId: "photo:14", name: "Album photo.png", mime: "image/png",
      bytes: oversized ? "67108865" : String(previewImage.size), hasSpoiler: false };
    const video = { ...message.attachment!, kind: "video", attachmentId: "video:14", name: "Album video.mp4", mime: "video/mp4", durationSeconds: 11 };
    const neighbor = olderMode ? { ...photo, attachmentId: "photo:15", name: "Older neighbor.png" }
      : changeAlbum ? { ...video, name: "Edited video.mp4" } : video;
    const album = { ...message, rowKey: "5", messageId: "album", direction: "in" as const, senderName: "Fixture sender",
      text: olderCaption, mediaKind: null, attachment: null, attachments: [photo, neighbor] };
    return [{ ...album, rowKey: "6", messageId: "mixed", text: "Mixed album caption", attachments: undefined, attachmentCount: 3 }, album];
  }
  return [message, { ...message, rowKey: "2", messageId: "local:pending", topicId: null, text: "Pending attachment", deleted: false, delivery: "sending", replyTo: null },
    { ...message, rowKey: "3", messageId: "deleted-id", topicId: "42", deleted: true, text: "Deleted attachment" },
    { ...message, rowKey: "4", messageId: "last", topicId: null, direction: "in", senderName: "Fixture sender", deleted: false,
      text: "Last caption", attachment: { ...message.attachment!, hasSpoiler: false } }];
}
for (let i = 1; i <= 17; i++) jobs.unshift({ id: `Alpha-old-${i}`, sessionId, requestKey: `old-${i}`, thread: topic("Alpha"),
  messageId: i === 1 ? "deleted-id" : `previous-${i}`, kind: "download", state: i === 1 ? "running" : "succeeded",
  cancelRequested: false, doneBytes: i === 1 ? "1" : "7", totalBytes: "7", error: null });
function reserve(params: MediaStart, kind: "download" | "save"): MediaJob {
  const job: MediaJob = { ...structuredClone(params), id: `${params.thread.accountId}-new-${++serial}`, kind,
    state: kind === "save" ? "choosing" : "running", cancelRequested: false, doneBytes: "3", totalBytes: "7", error: null };
  jobs.unshift(job);
  return structuredClone(job);
}
const unused = async () => { throw new Error("Unexpected fixture mutation"); };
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
  ...(albumMode ? { cachedMediaSource: async descriptor => { ++previewSources; return blobMediaSource(descriptor, previewImage); } } : {}),
  openCachedMedia: async params => {
    requests.push({ method: "openCachedMedia", params: structuredClone(params) });
    invalidateSignOutReview(params.thread.accountId);
    if (!albumMode || !(params.attachmentId === "photo:14" || olderMode && params.attachmentId === "photo:15")
      || !jobs.some(job => job.state === "succeeded"
      && job.thread.accountId === params.thread.accountId && job.thread.chatId === params.thread.chatId
      && job.messageId === params.selection.messageId && job.attachmentId === params.attachmentId)) {
      throw { code: "not_found" };
    }
    return { sessionId: previewSession, kind: "image", mime: previewImage.type, byteLength: String(previewImage.size),
      historyGeneration: completionProof === "wrongGeneration" ? "12:2" : generation };
  },
  closeCachedMedia: async params => {
    requests.push({ method: "closeCachedMedia", params: structuredClone(params) });
    return null;
  },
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
  searchMedia: async params => {
    if (!olderMode || params.kind !== "photo") return unused();
    invalidateSignOutReview(params.thread.accountId);
    const album = records(params.thread.accountId).at(-1)!;
    return { thread: params.thread, kind: params.kind, query: params.query, nextCursor: null,
      items: [{ ...album, attachment: album.attachments?.[0] ?? null, mediaKind: "photo", cachedContext: "fixture-shared" }] };
  },
  listScheduledMessages: unused,
  editScheduledMessage: unused,
  deleteScheduledMessage: unused,
  sendScheduledMessageNow: unused,
  listPinnedMessages: unused,
  startFileSelection: async () => { throw { code: "unsupported" }; },
  listFileStages: async () => ({ sessionId: "0".repeat(32), items: [], nextCursor: null, remainingRequestKeys: 4096 }),
  cancelFileSelection: async () => { throw { code: "unsupported" }; },
  enqueueFile: async () => { throw { code: "unsupported" }; },
  refreshChatFlags: unused, setChatFlag: unused, setChatAutoDelete: unused,
  refreshMessageReactions: unused, setMessageReactions: unused, listMessageReactors: unused,
  subscribe: async listener => { listeners.add(listener); return () => { listeners.delete(listener); }; },
  inventory: async () => structuredClone({ plugins: [plugin], accounts, composerAccess: { chooseFile: false }, mediaAccess: { saveCopy } }),
  listChats: async ({ accountId }) => [chat(accountId)],
  history: async params => {
    const { thread } = params;
    const messages = records(thread.accountId);
    if (olderMode) requests.push(structuredClone({ method: "history", params }));
    return { items: (olderMode ? messages.slice(0, 1) : messages).map(message => ({ kind: "message" as const, message })),
      moreOlder: false, moreNewer: false, ownerContext: albumMode ? ownerContext(thread.accountId) : null,
      historyGeneration: albumMode ? generation : null };
  },
  listOutbox: async () => [],
  listMediaJobs: async params => {
    requests.push(structuredClone({ method: "listMediaJobs", params }));
    invalidateSignOutReview(params.thread.accountId);
    const filtered = jobs.filter(job => equalThread(job.thread, params.thread));
    const key = JSON.stringify(params.thread);
    let offset = 0;
    if (params.cursor !== null) {
      const decoded = JSON.parse(params.cursor) as [string, number];
      if (decoded[0] !== key) throw { code: "invalid_request" };
      offset = decoded[1];
    }
    const rows = params.requestKey === null ? filtered.slice(offset, offset + 16) : filtered.filter(job => job.requestKey === params.requestKey);
    const result = structuredClone({ sessionId, jobs: rows, nextCursor: params.requestKey === null && offset + 16 < filtered.length ? JSON.stringify([key, offset + 16]) : null,
      remainingRequestKeys: 4096 - jobs.length });
    if (params.requestKey !== null && result.jobs[0]?.state === "succeeded") {
      if (completionProof === "wrongJob") result.jobs[0].id = "different-job";
      if (completionProof === "held") await new Promise<void>(resolve => { releaseProof = resolve; });
    }
    return result;
  },
  startMediaDownload: async params => {
    requests.push(structuredClone({ method: "startMediaDownload", params }));
    invalidateSignOutReview(params.thread.accountId);
    if (!firstUsed) {
      firstUsed = true;
      return new Promise((_resolve, reject) => { first = { params: structuredClone(params), reject }; });
    }
    const job = reserve(params, "download"); emit(params.thread.accountId); return job;
  },
  startMediaSave: async params => {
    requests.push(structuredClone({ method: "startMediaSave", params }));
    const job = reserve(params, "save"); emit(params.thread.accountId); return job;
  },
  cancelMediaJob: async params => {
    requests.push(structuredClone({ method: "cancelMediaJob", params }));
    const job = jobs.find(job => job.id === params.jobId && job.sessionId === params.sessionId && equalThread(job.thread, params.thread));
    if (!job) throw { code: "not_found" };
    job.cancelRequested = true;
    job.state = job.kind === "save" ? "cancelling" : "cancelled";
    emit(params.thread.accountId); return structuredClone(job);
  },
  fillGap: unused, enqueueText: unused, editText: unused, deleteMessages: unused, pinMessage: unused, unpinMessage: unused,
  votePoll: unused, closePoll: unused, refreshPoll: unused, cancelOutbox: unused, retryOutbox: unused, search: unused,
  openCachedMessage: async params => {
    requests.push(structuredClone({ method: "openCachedMessage", params }));
    invalidateSignOutReview(params.thread.accountId);
    const { thread, messageId, context, limit } = params;
    if (!olderMode || messageId !== "album" || thread.topicId !== null || limit !== 50
      || context !== "fixture-shared" && context !== undefined) return unused();
    const message = records(thread.accountId).at(-1)!;
    if (context === undefined && holdWindowProof) {
      holdWindowProof = false;
      await new Promise<void>(resolve => { releaseWindowProof = resolve; });
    }
    return { items: [{ kind: "message", message }], moreOlder: false, moreNewer: true,
      historyGeneration: generation, target: messageId, ownerContext: ownerContext(thread.accountId) };
  },
  addAccount: unused, getSettings: unused, saveSettings: unused, getAuthStep: unused, beginAuth: unused, submitAuth: unused, cancelAuth: unused,
};
const fixture = {
  requests: () => structuredClone(requests), copies: () => copies, previewSources: () => previewSources,
  signOutStarted() { listeners.forEach(listener => listener({ kind: "accountSignOutStarted", accountId: "Alpha" })); },
  editOlderCaption() { olderCaption = "Updated older caption"; emit("Alpha"); },
  loseFirst() { first!.reject({ code: "unavailable", outcomeUnknown: true }); },
  admitFirst() { reserve(first!.params, "download"); }, // No notification: explicit key recovery must find it.
  finishDownload() { const job = jobs.find(job => job.requestKey === first!.params.requestKey)!; job.state = "succeeded"; job.doneBytes = "7"; emit("Alpha"); },
  inlineDownload(state: "running" | "failed" | "succeeded") {
    const job = jobs.find(job => job.thread.accountId === "Alpha" && job.messageId === "same-message")!;
    job.state = state; job.doneBytes = state === "succeeded" ? "7" : "5"; emit("Alpha");
  },
  finishAlbumDownload(attachmentId: string, proof: typeof completionProof = "normal") {
    completionProof = proof;
    const job = jobs.find(job => job.kind === "download" && job.attachmentId === attachmentId)!;
    job.state = "succeeded"; job.doneBytes = "7"; emit(job.thread.accountId);
  },
  proofWaiting: () => releaseProof !== null,
  releaseProof() { releaseProof?.(); releaseProof = null; },
  holdWindowProof() { holdWindowProof = true; },
  windowProofWaiting: () => releaseWindowProof !== null,
  releaseWindowProof() {
    emit("Alpha");
    releaseWindowProof?.();
    releaseWindowProof = null;
  },
  provider(value: boolean) { saveCopy = value; listeners.forEach(listener => listener({ kind: "inventory" })); },
  settleChooser() {
    const job = jobs.find(job => job.kind === "save" && (job.state === "choosing" || job.state === "cancelling"))!;
    if (job.cancelRequested) job.state = "cancelled";
    else { job.state = "succeeded"; job.doneBytes = "7"; copies++; }
    emit(job.thread.accountId);
  },
  offline() { accounts[0].phase = "stopped"; accounts[0].state = "disconnected"; emit("Alpha"); },
  deleteTarget() { deleted.add("Alpha"); emit("Alpha"); },
  editAlbum() { changeAlbum = true; emit("Alpha"); },
  reset() { listeners.forEach(listener => listener({ kind: "reset" })); },
};
declare global { interface Window { mediaJobsFixture: typeof fixture } }
window.mediaJobsFixture = fixture;
createRoot(document.getElementById("root")!).render(<StrictMode><App client={client} /></StrictMode>);
