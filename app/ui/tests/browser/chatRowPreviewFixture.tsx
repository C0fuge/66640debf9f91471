import { createRoot } from "react-dom/client";
import { App } from "../../src/App";
import type { ChatSummary, CoreChange, CoreRequest, Inventory, ThreadKey, TopicSummary } from "../../src/core";
import { createClient, isChange } from "../../src/core/adapters/client";
import { defaultPreferencesView } from "../../src/preferences/model";
import "../../src/styles.css";

const listeners = new Set<(change: CoreChange) => void>();
const emit = (change: CoreChange) => listeners.forEach(listener => listener(change));
const accounts = ["Alpha", "Beta"];
const activityScenario = new URLSearchParams(location.search).has("activity");
const plugins: Inventory["plugins"] = activityScenario
  ? [
    { pluginId: "telegram", name: "Telegram", brandColor: null, phase: "running", capabilities: { topics: true }, authMethods: [], settingsSchema: null },
    { pluginId: "max", name: "MAX", brandColor: null, phase: "running", capabilities: {}, authMethods: [], settingsSchema: null },
  ]
  : [{ pluginId: "fixture", name: "Fixture", brandColor: null, phase: "stopped", capabilities: {}, authMethods: [], settingsSchema: null }];
const inventory: Inventory = {
  accounts: accounts.map(accountId => ({
    accountId, pluginId: activityScenario ? (accountId === "Alpha" ? "telegram" : "max") : "fixture", label: accountId, enabled: true,
    phase: activityScenario ? "running" : "stopped", state: activityScenario ? "connected" : "disconnected", reconnecting: false,
  })),
  plugins,
  mediaAccess: { saveCopy: false },
  composerAccess: { chooseFile: false },
};
const make = (accountId: string, chatId: string, title: string, fields: Partial<ChatSummary>): ChatSummary => ({
  thread: { accountId, chatId, topicId: null }, title, kind: "group", archived: false,
  pinned: false, muted: false, canPost: true, isForum: false, unreadCount: 7, markedUnread: false,
  lastMessageAt: "1700000000000", lastMessagePreview: "Cached message", lastMessageKind: "text", ...fields,
});
const rows = new Map(accounts.map(account => [account, [
  make(account, "room", account + " Studio", {
    isForum: activityScenario, lastMessageSender: "Sender<sample>", draftPreview: account + " draft<sample> " + "Long message ".repeat(11).trimEnd(),
  }),
  make(account, "outgoing", account + " Outgoing", { lastMessageFromSelf: true }),
  make(account, "media", account + " Photo", { lastMessagePreview: null, lastMessageKind: "photo", lastMessageSender: "Photo<sender>" }),
  make(account, "archived", account + " Archive", { archived: true, draftPreview: "Archived<draft>" }),
  ...(activityScenario ? [make(account, "direct", account + " Direct", { kind: "dm" })] : []),
]]));
const makeTopic = (thread: ThreadKey, topicId: string): TopicSummary => ({
  thread: { ...thread, topicId }, title: topicId === "1" ? "One topic" : "Another topic", iconEmoji: null,
  iconCustomEmojiId: null, iconColor: null, isGeneral: false, pinned: false, closed: false, hidden: false,
  unreadCount: "0", unreadMentions: "0", unreadReactions: "0", lastMessageAt: null, lastMessagePreview: null,
});
let preferences = defaultPreferencesView();
let holdNext: "resolve" | "fail" | null = null;
let release: (() => void) | null = null;
const calls: CoreRequest[] = [];
const success = (value: unknown) => ({ ok: true, value: structuredClone(value) });
const client = createClient(async request => {
  calls.push(request);
  switch (request.method) {
    case "inventory": return success(inventory);
    case "getAppLock": return success({ configured: false, locked: false, idleSeconds: 300, retryAfterMs: 0 });
    case "getAppPreferences": return success(preferences);
    case "getGhostMode": return success({ enabled: activityScenario, deliveryIncomplete: false, limitedPlatforms: [] });
    case "listChats": {
      const current = success(rows.get(request.params.accountId) ?? []);
      const held = holdNext;
      if (held) {
        holdNext = null;
        await new Promise<void>(resolve => { release = resolve; });
        if (held === "fail") return { ok: false, error: { code: "unavailable" } };
      }
      return current;
    }
    case "listChatFolders": return success({ accountId: request.params.accountId, context: "cached-folder-view", status: "cached",
      items: [{ folderId: "folder", title: "Studio folder", emoticon: null, position: "1", kind: "custom", matching: "telegram", isShared: false }] });
    case "listFolderChats": {
      const { accountId, query } = request.params;
      const candidates = rows.get(accountId) ?? [];
      const term = query.trim().toLowerCase();
      const items = candidates.filter(row => row.title?.toLowerCase().includes(term) || row.lastMessagePreview?.toLowerCase().includes(term));
      return success({ ...request.params, items: items.map(chat => ({ chat, folderPinned: false })),
        stats: { known: String(candidates.length), unknown: "0", missingExplicit: "0" }, truncated: false });
    }
    case "listOutbox": return success([]);
    case "getComposerDraft": return success({ thread: request.params.thread, revision: "a".repeat(64), text: "",
      entities: [], replyMessageId: null, reply: null });
    case "history": return success({ items: [], moreOlder: false, moreNewer: false, ownerContext: null });
    case "listChatTopics": return success({ thread: request.params.thread, source: request.params.source,
      items: ["1", "2"].map(id => makeTopic(request.params.thread, id)), nextCursor: null });
    case "getChatTopic": return success(makeTopic(request.params.thread, request.params.thread.topicId ?? "1"));
    case "listRelationshipCategories":
      return success({ revision: "1", categories: [{ id: "1", name: "Studio tag", color: null, rule: "notify", quietHours: null }] });
    case "listRelationshipChats": return success((rows.get(request.params.accountId) ?? []).slice(0, 1));
    default: return { ok: false, error: { code: "unsupported" } };
  }
}, async listener => { listeners.add(listener); return () => { listeners.delete(listener); }; });

Object.assign(window, { chatRowPreviewFixture: {
  calls: () => structuredClone(calls),
  emit,
  activity: (change: unknown) => {
    if (!isChange(change) || change.kind !== "chatActivity") throw new Error("Invalid chat activity fixture");
    emit(change);
  },
  removeAccount: (accountId: string) => {
    inventory.accounts = inventory.accounts.filter(account => account.accountId !== accountId);
    emit({ kind: "accountActivityReset", accountId });
    emit({ kind: "account", accountId });
  },
  setDraft: (accountId: string, draftPreview?: string) => {
    const row = rows.get(accountId)?.[0];
    if (!row) throw new Error("Missing test row");
    if (draftPreview) row.draftPreview = draftPreview;
    else delete row.draftPreview;
    emit({ kind: "composerDraft", ...row.thread });
  },
  setPreferences: (update: Partial<typeof preferences.preferences>) => {
    preferences = { ...preferences, revision: String(Number(preferences.revision) + 1), preferences: { ...preferences.preferences, ...update } };
    emit({ kind: "preferences" });
  },
  holdList: (outcome: "resolve" | "fail" = "resolve") => { holdNext = outcome; },
  listHeld: () => release !== null,
  releaseList: () => { release?.(); release = null; },
} });
createRoot(document.getElementById("root")!).render(<App client={client} />);
