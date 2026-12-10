import { noAccountSignOut } from "./noAccountSignOut";
import { noFolderRules } from "./noFolderRules";
import { noPinnedOrder } from "./noPinnedOrder";
import { noGroupCreate } from "./noGroupCreate";
import { noPhotoUpload } from "./noPhotoUpload";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "../../src/App";
import { defaultPreferencesView } from "../../src/preferences/model";
import type { ChatSummary, CoreChange, CoreClient, CoreRequest, Message, PluginSummary, PollSnapshot, ThreadKey } from "../../src/core";
import "../../src/styles.css";
const plugin: PluginSummary = { pluginId: "fixture", name: "Fixture", brandColor: null, phase: "running", authMethods: [], settingsSchema: null,
  capabilities: { "polls.vote": true, "polls.close": true, "messages.get": true } };
const accounts = ["Alpha", "Beta"].map(accountId => ({ accountId, label: accountId, pluginId: "fixture", enabled: true, phase: "running" as const, state: "connected", reconnecting: false }));
const listeners = new Set<(event: CoreChange) => void>();
const calls: CoreRequest[] = [];
let mode: "normal" | "unknown" | "missing" | "hold" = "normal";
let release: (() => void) | undefined;
function snapshot(quiz: boolean): PollSnapshot {
  return { id: quiz ? "quiz" : "poll", question: quiz ? "Unanswered quiz" : "Literal <question>", options: [
    { id: "b:AA", text: "First <answer>", votes: null, chosen: quiz ? null : false, correct: null },
    { id: "b:_w", text: "Second", votes: "18446744073709551615", chosen: quiz ? null : false, correct: null }],
    totalVoters: null, closed: false, multiple: false, quiz, anonymous: false, closeAt: null, solution: null, solutionEntities: [] };
}
const records = new Map<string, Message[]>();
for (const account of accounts) records.set(account.accountId, [false, true].map((quiz, index) => ({
  rowKey: String(index + 1), messageId: quiz ? "quiz" : "older", topicId: "topic-1", direction: "out", senderName: null,
  sentAt: String(index), text: null, entities: [], mediaKind: null, poll: snapshot(quiz), edited: false, deleted: false, delivery: "sent", replyTo: null,
})));
function chat(accountId: string): ChatSummary {
  return { thread: { accountId, chatId: "chat", topicId: null }, title: accountId + " chat", kind: "group", archived: false, pinned: false,
    muted: false, isForum: null, canPost: true, unreadCount: 0, markedUnread: false, lastMessageAt: "0", lastMessagePreview: "Synthetic polls", lastMessageKind: null };
}
function target(thread: ThreadKey, id: string) {
  const row = records.get(thread.accountId)!.find(row => row.messageId === id)!;
  if (!row || thread.chatId !== "chat" || row.topicId !== thread.topicId) throw Error("Wrong poll target");
  return row;
}
const unused = async () => { throw Error("Unexpected fixture operation"); };
async function pollCall(request: CoreRequest) {
  calls.push(structuredClone(request));
  const params = request.params as { thread: ThreadKey; messageId: string; optionIds?: string[] };
  const row = target(params.thread, params.messageId);
  const next = mode; mode = "normal";
  if (next === "hold") await new Promise<void>(resolve => { release = resolve; });
  if (request.method === "votePoll") row.poll!.options.forEach(option => { option.chosen = params.optionIds!.includes(option.id); });
  if (request.method === "closePoll") row.poll!.closed = true;
  if (next === "unknown") throw { code: "unavailable", outcomeUnknown: true, message: "sensitive fixture error" };
  listeners.forEach(listener => listener({ kind: "account", accountId: params.thread.accountId }));
  return { poll: next === "missing" ? null : structuredClone(row.poll!) };
}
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
  startFileSelection: async () => { throw { code: "unsupported" }; },
  listFileStages: async () => ({ sessionId: "0".repeat(32), items: [], nextCursor: null, remainingRequestKeys: 4096 }),
  cancelFileSelection: async () => { throw { code: "unsupported" }; },
  enqueueFile: async () => { throw { code: "unsupported" }; },
  refreshChatFlags: unused, setChatFlag: unused, setChatAutoDelete: unused,
  refreshMessageReactions: unused, setMessageReactions: unused, listMessageReactors: unused,
  startMediaDownload: unused, startMediaSave: unused, cancelMediaJob: unused,
  listMediaJobs: async () => ({ sessionId: "fixture-session", jobs: [], nextCursor: null, remainingRequestKeys: 4096 }),
  subscribe: async listener => { listeners.add(listener); return () => { listeners.delete(listener); }; },
  inventory: async () => structuredClone({ composerAccess: { chooseFile: false }, mediaAccess: { saveCopy: false }, plugins: [plugin], accounts }), listChats: async ({ accountId }) => [chat(accountId)],
  history: async ({ thread }) => ({ items: structuredClone(records.get(thread.accountId)!).map(message => ({ kind: "message" as const, message })), moreOlder: false, moreNewer: false, ownerContext: null }),
  listOutbox: async () => [],
  votePoll: params => pollCall({ method: "votePoll", params }), closePoll: params => pollCall({ method: "closePoll", params }), refreshPoll: params => pollCall({ method: "refreshPoll", params }),
  createPoll: async params => { calls.push(structuredClone({ method:"createPoll", params })); return null; },
  editText: unused, deleteMessages: unused, pinMessage: unused, unpinMessage: unused, fillGap: unused, enqueueText: unused, cancelOutbox: unused, retryOutbox: unused,
  openCachedMessage: unused, search: unused, addAccount: unused, getSettings: unused, saveSettings: unused, getAuthStep: unused, beginAuth: unused, submitAuth: unused, cancelAuth: unused,
};
Object.assign(window, { pollFixture: { calls: () => calls, next(value: typeof mode) { mode = value; }, release() { release?.(); release = undefined; },
  enableCreation() {
    plugin.capabilities = {...plugin.capabilities, "polls.create":{anonymous:true,multiple:true,quiz:true,max_options:4}};
    listeners.forEach(listener => listener({kind:"inventory"}));
  },
} });
createRoot(document.getElementById("root")!).render(<StrictMode><App client={client} /></StrictMode>);
