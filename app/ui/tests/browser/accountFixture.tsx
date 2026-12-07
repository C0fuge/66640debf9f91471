import { noAccountSignOut } from "./noAccountSignOut";
import { noFolderRules } from "./noFolderRules";
import { noPinnedOrder } from "./noPinnedOrder";
import { noGroupCreate } from "./noGroupCreate";
import { noPhotoUpload } from "./noPhotoUpload";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "../../src/App";
import { defaultPreferencesView } from "../../src/preferences/model";
import type { AccountSettings, AccountSummary, AuthStep, CoreChange, CoreClient, JsonObject, PluginSummary } from "../../src/core";
import "../../src/styles.css";

const plugin: PluginSummary = {
  pluginId: "fixture", name: "Fixture", brandColor: null, phase: "running",
  capabilities: { "auth.interactive": true }, authMethods: ["phone_code", "qr"],
  settingsSchema: { properties: { name: { type: "string", title: "Name" }, token: { type: "string", "x-secret": true } } },
};
let accounts: AccountSummary[] = ["Alpha", "Beta"].map(id => ({
  accountId: id, label: id, pluginId: "fixture", enabled: true, phase: "running", state: "auth_required", reconnecting: false,
}));
const listeners = new Set<(event: CoreChange) => void>();
let settings: AccountSettings = { values: { name: "stored" }, secretsSet: ["token"] };
let saved: JsonObject | undefined;
let begins = 0;
const steps = new Map<string, AuthStep>();
function publish(accountId: string) { listeners.forEach(f => f({ kind: "account", accountId })); }
function step(accountId: string, kind: string, stepId: string) {
  steps.set(accountId, { flow: "sign_in", stepId, kind, title: null, hint: null, error: null, placeholder: null,
    data: kind === "qr" ? "ch-fixture://scan/test" : null, minLength: null, maxLength: null, expiresAt: null, canResend: false });
  publish(accountId);
}
const unused = async () => { throw new Error("Unexpected thread operation"); };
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
  votePoll: unused, closePoll: unused, refreshPoll: unused,
  editText: unused, deleteMessages: unused, pinMessage: unused, unpinMessage: unused,
  history: unused, fillGap: unused, enqueueText: unused, listOutbox: unused, cancelOutbox: unused, retryOutbox: unused, openCachedMessage: unused, search: unused,
  subscribe: async cb => { listeners.add(cb); return () => { listeners.delete(cb); }; },
  inventory: async () => ({ composerAccess: { chooseFile: false }, mediaAccess: { saveCopy: false }, plugins: [plugin], accounts: accounts.map(a => ({ ...a })) }),
  listChats: async () => [],
  getSettings: async () => settings,
  saveSettings: async ({ values }) => { saved = values; return null; },
  addAccount: async ({ label }) => {
    const id = label || "New";
    accounts = [...accounts, { ...accounts[0], accountId: id, label }];
    publish(id);
    return { accountId: id };
  },
  getAuthStep: async ({ accountId }) => steps.get(accountId) ?? null,
  beginAuth: async ({ accountId, method }) => { begins++; step(accountId, method === "qr" ? "qr" : "phone", "first"); return null; },
  cancelAuth: async ({ accountId }) => { steps.delete(accountId); publish(accountId); return null; },
  submitAuth: async ({ accountId }) => { step(accountId, "code", "next"); return null; },
};
const fixture = {
  refresh() { settings = { ...settings, values: { name: "changed externally" } }; publish("Alpha"); },
  saved: () => saved, begins: () => begins, step,
};
Object.assign(window, { accountFixture: fixture });
createRoot(document.getElementById("root")!).render(<StrictMode><App client={client} /></StrictMode>);
