import { noAccountSignOut } from "./noAccountSignOut";
import { noFolderRules } from "./noFolderRules";
import { noPinnedOrder } from "./noPinnedOrder";
import { noGroupCreate } from "./noGroupCreate";
import { noPhotoUpload } from "./noPhotoUpload";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "../../src/App";
import { defaultPreferencesView } from "../../src/preferences/model";
import type { Attachment, ChatSummary, CoreChange, CoreClient, Message } from "../../src/core";
import "../../src/styles.css";

const plugin = { pluginId: "fixture", name: "Fixture", brandColor: null, phase: "running" as const,
  capabilities: {}, authMethods: [], settingsSchema: null };
const accounts = ["Alpha", "Beta"].map(accountId => ({ accountId, pluginId: "fixture", label: accountId,
  enabled: true, phase: "running" as const, state: "connected", reconnecting: false }));
const requests: string[] = [];
const listeners = new Set<(change: CoreChange) => void>();
const changedNames = new Map<string, string>();
let preferences = defaultPreferencesView();
let quoteSourceMode: "short" | "long" | "spoiler" = "short";
function attachment(values: Partial<Attachment> = {}): Attachment {
  return { kind: "document", name: null, mime: null, bytes: null, width: null, height: null,
    durationSeconds: null, hasSpoiler: false, ...values };
}
function chat(accountId: string): ChatSummary {
  return { thread: { accountId, chatId: "same-chat", topicId: null }, title: `${accountId} media chat`, kind: "group",
    archived: false, pinned: false, muted: false, isForum: null, canPost: true, unreadCount: 0, markedUnread: false,
    lastMessageAt: "0", lastMessagePreview: "Synthetic media", lastMessageKind: "document" };
}
function records(accountId: string): Message[] {
  const quoteSourceText = quoteSourceMode === "long"
    ? ["Photo caption", ...Array.from({ length: 7 }, (_, index) => `Line ${index + 2} of the original caption.`)].join("\n")
    : quoteSourceMode === "spoiler" ? "Concealed source caption" : "Photo caption";
  const base: Message = { rowKey: "1", messageId: "same-id", topicId: null, direction: "in", senderName: "Media sender",
    sentAt: "0", text: "Photo caption", entities: [], mediaKind: "photo", edited: false, deleted: false, delivery: null, replyTo: null };
  return [
    { ...base, text: quoteSourceText,
      entities: quoteSourceMode === "spoiler" ? [{ type: "spoiler", offset: 0, length: quoteSourceText.length }] : [],
      attachment: attachment({ kind: "photo", name: "photo.jpg", mime: "image/jpeg", bytes: "2048", width: 640, height: 480 }) },
    { ...base, rowKey: "2", messageId: "same-secret-id", topicId: "same-topic", direction: "out", senderName: null,
      text: "First spoiler caption", mediaKind: "document", attachment: attachment({ name: changedNames.get(accountId) ?? `${accountId} secret <img src=x onerror=fixture>.txt`, mime: "text/plain", bytes: "9007199254740993", hasSpoiler: true }) },
    { ...base, rowKey: "3", messageId: "second-secret", text: "Second spoiler caption", mediaKind: "document",
      replyTo: accountId === "Beta" ? { chatId: "different-chat", messageId: "same-id" } : null,
      attachment: attachment({ name: "Second hidden name", hasSpoiler: true }) },
    { ...base, rowKey: "4", messageId: "deleted", deleted: true, text: "Deleted caption", mediaKind: "document",
      attachment: attachment({ name: "Deleted hidden name", mime: "Deleted hidden MIME" }) },
    { ...base, rowKey: "5", messageId: "local:fixture", delivery: "sending", replyTo: null, text: "Pending caption", mediaKind: "document",
      attachment: attachment({ name: "Local upload private filename", mime: "Local hidden MIME" }) },
    { ...base, rowKey: "6", messageId: "voice", text: "Voice caption", mediaKind: "voice",
      replyTo: accountId === "Beta" ? { chatId: null, messageId: "same-id" } : null,
      attachment: attachment({ kind: "voice", mime: "audio/ogg", durationSeconds: 65 }) },
  ];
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
  getAppPreferences: async()=>preferences, saveAppPreferences: async()=>{throw {code:"unsupported"};},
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
  startFileSelection: async () => { throw { code: "unsupported" }; },
  listFileStages: async () => ({ sessionId: "0".repeat(32), items: [], nextCursor: null, remainingRequestKeys: 4096 }),
  cancelFileSelection: async () => { throw { code: "unsupported" }; },
  enqueueFile: async () => { throw { code: "unsupported" }; },
  refreshChatFlags: unused, setChatFlag: unused, setChatAutoDelete: unused,
  refreshMessageReactions: unused, setMessageReactions: unused, listMessageReactors: unused,
  startMediaDownload: unused, startMediaSave: unused, cancelMediaJob: unused,
  listMediaJobs: async () => ({ sessionId: "fixture-session", jobs: [], nextCursor: null, remainingRequestKeys: 4096 }),
  votePoll: unused, closePoll: unused, refreshPoll: unused,
  subscribe: async listener => { listeners.add(listener); return () => { listeners.delete(listener); }; },
  inventory: async () => { requests.push("inventory"); return { composerAccess: { chooseFile: false }, mediaAccess: { saveCopy: false }, plugins: [plugin], accounts }; },
  listChats: async ({ accountId }) => { requests.push("listChats"); return [chat(accountId)]; },
  history: async ({ thread }) => { requests.push("history"); return { items: records(thread.accountId).map(message => ({ kind: "message" as const, message })), moreOlder: false, moreNewer: false, ownerContext: null }; },
  listOutbox: async () => { requests.push("listOutbox"); return []; },
  fillGap: unused, enqueueText: unused, editText: unused, deleteMessages: unused, pinMessage: unused,
  unpinMessage: unused, cancelOutbox: unused, retryOutbox: unused, openCachedMessage: unused, search: unused, addAccount: unused,
  getSettings: unused, saveSettings: unused, getAuthStep: unused, beginAuth: unused, submitAuth: unused, cancelAuth: unused,
};
declare global { interface Window { mediaFixture: {
  requests(): string[];
  changeAttachment(accountId: string): void;
  changeQuoteSource(accountId: string, mode: typeof quoteSourceMode): void;
  setStreamer(enabled: boolean): void;
} } }
window.mediaFixture = {
  requests: () => [...requests],
  changeAttachment(accountId) {
    changedNames.set(accountId, `${accountId} replaced secret`);
    listeners.forEach(listener => listener({ kind: "account", accountId }));
  },
  changeQuoteSource(accountId, mode) {
    quoteSourceMode = mode;
    listeners.forEach(listener => listener({ kind: "account", accountId }));
  },
  setStreamer(enabled) {
    preferences = { revision: String(BigInt(preferences.revision) + 1n),
      preferences: { ...preferences.preferences, streamerMode: enabled } };
    listeners.forEach(listener => listener({ kind: "preferences" }));
  },
};
createRoot(document.getElementById("root")!).render(<StrictMode><App client={client} /></StrictMode>);
