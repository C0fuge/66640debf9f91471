import { noAccountSignOut } from "./noAccountSignOut";
import { noFolderRules } from "./noFolderRules";
import { noPinnedOrder } from "./noPinnedOrder";
import { noGroupCreate } from "./noGroupCreate";
import { noPhotoUpload } from "./noPhotoUpload";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "../../src/App";
import { defaultPreferencesView } from "../../src/preferences/model";
import type { ChatSummary, CoreClient, CoreChange, CoreRequest, ThreadKey, PluginSummary, ChatFlagContext, FileStage } from "../../src/core";
import { draftFor } from "../../src/components/composer/drafts";
import { fileDraft, rememberFileDraft } from "../../src/components/composer/fileIngress";
import "../../src/styles.css";

const accounts = ["Alpha", "Beta"].map(accountId => ({ accountId, pluginId: "fixture", label: accountId, enabled: true,
  phase: "running" as const, state: "connected", reconnecting: false }));
const plugin: PluginSummary = { pluginId: "fixture", name: "Fixture", phase: "running", capabilities: {
  "chat.get": {}, "chat.flags": true, "chat.pin": true, "chat.mark_unread": {}, "chat.archive": true, "chat.mute": {}, "auto_delete": true }, authMethods: [], settingsSchema: null, brandColor: null };
const listeners = new Set<(change: CoreChange) => void>();
const requests: CoreRequest[] = [];
let delayed = false, delayedWrite = false, lose = false, partial = false, readOnly = false;
let release = () => {};
const emit = (change: CoreChange) => listeners.forEach(f => f(change));
const flags = new Map<string, { pinned: boolean; markedUnread: boolean; archived: boolean }>();
const current = (t: ThreadKey) => flags.get(JSON.stringify(t)) ?? { pinned: false, markedUnread: false, archived: t.chatId === "100" };
type Settings = Pick<ChatFlagContext, "muted" | "muteUntil" | "muteState" | "autoDeleteSeconds">;
const settings = new Map<string, Settings>();
const currentSettings = (thread: ThreadKey): Settings => settings.get(JSON.stringify(thread)) ?? {
  muted: null, muteUntil: null, muteState: "inherited", autoDeleteSeconds: 0,
};
const finishWrite = async () => {
  if (delayedWrite) { delayedWrite = false; await new Promise<void>(resolve => { release = resolve; }); }
};
const writeResult = () => { if (lose) { lose = false; throw { code: "unavailable", outcomeUnknown: true }; } return null; };
const draftThread: ThreadKey = { accountId: "Alpha", chatId: "0", topicId: null };
const stage: FileStage = { thread: draftThread, sessionId: "1".repeat(32), stageId: "2".repeat(32), requestKey: "caption-intent",
  state: "admissionUnknown", name: "synthetic.txt", bytes: "12", copiedBytes: "12", format: "other", outboxId: "3".repeat(32), outboxRow: "missing",
  error: { code: "unavailable", reason: "admissionUnknown", outcomeUnknown: true } };
const unused = async () => { throw Error("Unexpected fixture operation"); };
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
  getAppPreferences: async()=>{ const view = defaultPreferencesView();
    if (new URLSearchParams(location.search).get("locale") === "ru") view.preferences.locale = "ru"; return view; }, saveAppPreferences: async()=>{throw {code:"unsupported"};},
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
  subscribe: async cb => { listeners.add(cb); return () => { listeners.delete(cb); }; },
  inventory: async () => structuredClone({ accounts, plugins: [plugin], composerAccess: { chooseFile: false }, mediaAccess: { saveCopy: false } }),
  listChats: async ({ accountId }) => Array.from({ length: 101 }, (_, i): ChatSummary => ({
    thread: { accountId, chatId: String(i), topicId: null }, title: `${accountId} dialog ${i}`,
    ...current({ accountId, chatId: String(i), topicId: null }),
    kind: "channel", isForum: null, canPost: false, muted: null, unreadCount: 7,
    lastMessageAt: null, lastMessagePreview: null, lastMessageKind: null })),
  refreshChatFlags: async params => {
    requests.push({ method: "refreshChatFlags", params });
    const data = { ...params, sessionId: "run", contextToken: String(requests.length), ...current(params.thread),
      pinned: partial ? null : current(params.thread).pinned, ...currentSettings(params.thread), canSetMute: !readOnly, canSetAutoDelete: !readOnly };
    if (delayed) { delayed = false; await new Promise<void>(resolve => { release = resolve; }); }
    return data;
  },
  setChatFlag: async params => {
    requests.push({ method: "setChatFlag", params });
    await finishWrite();
    if (params.flag === "muted") settings.set(JSON.stringify(params.thread), { ...currentSettings(params.thread), muteState: "explicit",
      muted: params.value, muteUntil: params.value ? params.muteUntil : "0" });
    else flags.set(JSON.stringify(params.thread), { ...current(params.thread), [params.flag]: params.value });
    emit({ kind: "account", accountId: params.thread.accountId });
    return writeResult();
  },
  setChatAutoDelete: async params => {
    requests.push({ method: "setChatAutoDelete", params });
    await finishWrite();
    settings.set(JSON.stringify(params.thread), { ...currentSettings(params.thread), autoDeleteSeconds: params.seconds });
    return writeResult();
  },
  history: async () => ({ items: [], moreOlder: false, moreNewer: false, ownerContext: null }), listOutbox: async () => [],
  listFileStages: async () => ({ sessionId: "run", items: [], nextCursor: null, remainingRequestKeys: 4096 }),
  listMediaJobs: async () => ({ sessionId: "run", jobs: [], nextCursor: null, remainingRequestKeys: 4096 }),
  startFileSelection: unused, cancelFileSelection: unused, enqueueFile: unused, startMediaDownload: unused, startMediaSave: unused,
  cancelMediaJob: unused, editText: unused, deleteMessages: unused, pinMessage: unused, unpinMessage: unused, votePoll: unused,
  closePoll: unused, refreshPoll: unused, refreshMessageReactions: unused, setMessageReactions: unused, listMessageReactors: unused,
  enqueueText: unused, fillGap: unused, cancelOutbox: unused, retryOutbox: unused, openCachedMessage: unused, search: unused, getSettings: unused,
  saveSettings: unused, addAccount: unused, getAuthStep: unused, beginAuth: unused, cancelAuth: unused, submitAuth: unused,
};
draftFor(client, draftThread).update({ text: "Retained text", pending: true, uncertain: "unverified", error: "Unresolved text intent",
  reply: { messageId: "message", rowKey: "1", ownerContext: { accountId: "Alpha", sessionId: "1".repeat(32), contextToken: "2".repeat(32) }, preview: "Retained reply" } });
rememberFileDraft(client, stage, { caption: "Retained caption", asFile: true, spoiler: true });
Object.assign(window, { flagFixture: { requests: () => structuredClone(requests), delay: () => { delayed = true; },
  release: () => release(), delayWrite: () => { delayedWrite = true; },
  readOnly: (value: boolean) => { readOnly = value; },
  composer: () => structuredClone({ draft: draftFor(client, draftThread).snapshot(), file: fileDraft(client, stage) }),
  disableMute: () => { plugin.capabilities!["chat.mute"] = false; emit({ kind: "inventory" }); },
  lose: () => { lose = true; }, partial: (v: boolean) => { partial = v; },
  reset: () => emit({ kind: "reset" }), cache: () => emit({ kind: "account", accountId: "Alpha" }),
  disableManual: () => { plugin.capabilities!["chat.mark_unread"] = false; emit({ kind: "inventory" }); } } });
createRoot(document.getElementById("root")!).render(<StrictMode><App client={client} /></StrictMode>);
