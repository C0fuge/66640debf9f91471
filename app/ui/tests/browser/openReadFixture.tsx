import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "../../src/App";
import { createClient } from "../../src/core/adapters/client";
import type { ChatSummary, CoreChange, CoreRequest, HistoryPage, Inventory, ReplySelection, ThreadKey, TopicSummary } from "../../src/core";
import { defaultPreferencesView } from "../../src/preferences/model";
import "../../src/styles.css";

const flags = new URLSearchParams(location.search);
let preferences = defaultPreferencesView();
if (flags.has("ru")) preferences.preferences.locale = "ru";
if (flags.has("enabled")) preferences.preferences.markReadOnOpen = true;
const listeners = new Set<(change: CoreChange) => void>();
const emit = (change: CoreChange) => listeners.forEach(listener => listener(change));
const calls: CoreRequest[] = [];
const notificationOpens = new Set<(thread: ThreadKey, compose?: boolean) => void>();
let holdNotification = false;
let releaseNotification: (() => void) | null = null;
const original = (chatId: string): ThreadKey => ({ accountId: chatId === "max-direct" ? "other" : "owner", chatId, topicId: null });
const forum = original("forum");
const inventory: Inventory = {
  plugins: [
    { pluginId: "telegram", name: "Telegram", brandColor: null, phase: "running",
      capabilities: { read_receipts: true, topics: true }, authMethods: [], settingsSchema: null },
    { pluginId: "max", name: "MAX", brandColor: null, phase: "running",
      capabilities: { read_receipts: true }, authMethods: [], settingsSchema: null },
  ],
  accounts: [
    { accountId: "owner", pluginId: "telegram", label: "Alpha", enabled: true, phase: "running", state: "connected", reconnecting: false },
    { accountId: "other", pluginId: "max", label: "Beta", enabled: true, phase: "running", state: "connected", reconnecting: false },
  ],
  mediaAccess: { saveCopy: false },
  composerAccess: { chooseFile: false },
};
const key = (thread: ThreadKey) => JSON.stringify([thread.accountId, thread.chatId, thread.topicId]);
const cleared = new Set<string>();
const arrivals = new Map<string, number>();
const readIncarnations = new Map<string, number>();
const readScopeIdentity = (thread: ThreadKey) => (readIncarnations.get(key(thread)) ?? 1).toString(16).padStart(64, "0");
const readScopeRevision = (thread: ThreadKey) =>
  ((readIncarnations.get(key(thread)) ?? 1) * 100000 + (arrivals.get(key(thread)) ?? 0)).toString(16).padStart(64, "0");
const unread = (thread: ThreadKey) => cleared.has(key(thread)) ? 0 : thread.chatId === "long" ? 160 : 1;
const chat = (chatId: string): ChatSummary => {
  const thread = original(chatId);
  return { thread, title: "Fixture " + chatId, kind: chatId === "forum" ? "group" : "dm",
    archived: false, pinned: false, muted: false, canPost: true, isForum: chatId === "forum",
    unreadCount: unread(thread), markedUnread: false, lastMessageAt: "1700000000000",
    lastMessagePreview: "Saved fixture message", lastMessageKind: "text" };
};
const topic = (topicId: string): TopicSummary => {
  const thread = { ...forum, topicId };
  return { thread, title: "Fixture topic " + topicId, iconEmoji: null, iconCustomEmojiId: null, iconColor: null,
    isGeneral: false, pinned: false, closed: false, hidden: false, unreadCount: String(unread(thread)), unreadMentions: "0", unreadReactions: "0",
    lastMessageAt: null, lastMessagePreview: null };
};
const proofs = new Map<string, ReplySelection>();
let proofId = 0;
const history = (thread: ThreadKey): HistoryPage => {
  const size = thread.chatId === "long" ? 160 : thread.chatId === "first" && flags.has("pagingLong") ? 35 : 1;
  const count = size + (arrivals.get(key(thread)) ?? 0);
  const items = Array.from({ length: count }, (_, i) => {
    const id = String(70 + i);
    return { kind: "message" as const, message: { replyTo: null, rowKey: String(1000 + i), messageId: id,
      topicId: thread.topicId, direction: "in" as const, sentAt: String(1700000000000 + i * 1000),
      senderName: "Sample sender", text: "Saved " + thread.chatId + " message " + id, entities: [],
      mediaKind: null, edited: false, deleted: false, delivery: null } };
  });
  const ownerContext = { accountId: thread.accountId, sessionId: "a".repeat(32), contextToken: "b".repeat(32) };
  const last = items[items.length - 1].message;
  const readSelection = { messageId: last.messageId, rowKey: last.rowKey,
    ownerContext: { ...ownerContext, contextToken: (++proofId).toString(16).padStart(32, "0") } };
  proofs.set(key(thread), readSelection);
  return { ownerContext, readSelection, readScopeRevision: readScopeRevision(thread), readScopeIdentity: readScopeIdentity(thread), moreOlder: false, moreNewer: false, target: thread.chatId === "targeted" ? last.messageId : null,
    items, ...(thread.accountId === "other" ? { timestampHistory: "partial" as const } : {}) };
};
let locked = false;
let ghost = flags.has("ghost");
let hold: { method: "history" | "markConversationRead"; chatId?: string } | null = null;
let release: ((lose: boolean) => void) | null = null;
const refused = { ok: false, error: { code: "unsupported", message: "Synthetic refusal" } };
const ok = (value: unknown) => ({ ok: true, value: structuredClone(value) });
const client = createClient(async request => {
  calls.push(request);
  if ((request.method === "history" || request.method === "markConversationRead") && request.method === hold?.method
    && (!hold.chatId || request.params.thread.chatId === hold.chatId)) {
    hold = null;
    const lost = await new Promise<boolean>(resolve => { release = resolve; });
    if (lost) throw Error("synthetic transport loss");
  }
  switch (request.method) {
    case "inventory": return ok(inventory);
    case "getAppLock": case "appLockActivity": return ok({ configured: true, locked, idleSeconds: 300, retryAfterMs: 0 });
    case "lockApp": locked = true; return ok({ configured: true, locked, idleSeconds: 300, retryAfterMs: 0 });
    case "unlockApp": locked = false; return ok({ configured: true, locked, idleSeconds: 300, retryAfterMs: 0 });
    case "getAppPreferences": return ok(preferences);
    case "saveAppPreferences": {
      if (request.params.expectedRevision !== preferences.revision) return { ok: false, error: { code: "conflict" } };
      preferences = { revision: String(Number(preferences.revision) + 1), preferences: request.params.preferences };
      emit({ kind: "preferences" });
      return ok(preferences);
    }
    case "getGhostMode": return ok({ enabled: ghost, deliveryIncomplete: false, limitedPlatforms: [] });
    case "listChats": return ok(request.params.accountId === "owner" ? ["first", "second", "forum", "targeted", "long"].map(chat) : [chat("max-direct")]);
    case "listChatFolders": return ok({ accountId: request.params.accountId, context: null, status: "cached", items: [] });
    case "listRelationshipCategories": return ok({ revision: "0", categories: [] });
    case "listChatTopics": return ok({ thread: forum, items: [topic("42"), topic("43")], source: request.params.source, nextCursor: null });
    case "getChatTopic": {
      if (holdNotification) {
        holdNotification = false;
        await new Promise<void>(resolve => { releaseNotification = resolve; });
      }
      return ok(topic(request.params.thread.topicId ?? "42"));
    }
    case "history": {
      const { thread, window } = request.params;
      const page = history(thread);
      if (!flags.has("paging") || thread.chatId !== "first") return ok(page);
      if (window.kind !== "older") return ok({ ...page, moreOlder: true });
      const anchor = page.items[0];
      if (anchor.kind !== "message" || (window.before !== "70" && window.before !== "60")) return refused;
      const short = window.before === "70" && !flags.has("pagingLong");
      const items = Array.from({ length: short ? 1 : 24 }, (_, index) => {
        const id = short ? 60 : 30 + index;
        return { kind: "message", message: { ...anchor.message, rowKey: String(100 + id), messageId: String(id),
          text: "Earlier message " + id, sentAt: String(1699999900000 + id * 1000) } };
      });
      return ok({ ...page, items, moreOlder: short, moreNewer: true });
    }
    case "markConversationRead": {
      const { thread, selection } = request.params;
      if (JSON.stringify(selection) !== JSON.stringify(proofs.get(key(thread)))) {
        return { ok: false, error: { code: "conflict", message: "Synthetic stale latest proof" } };
      }
      cleared.add(key(thread));
      emit({ kind: "account", accountId: thread.accountId });
      return ok(null);
    }
    case "getComposerDraft": return ok({ thread: request.params.thread, revision: "0".repeat(64), text: "", entities: [], replyMessageId: null, reply: null });
    case "listOutbox": return ok([]);
    default: return refused;
  }
}, async listener => { listeners.add(listener); return () => { listeners.delete(listener); }; });
client.onNotificationOpen = async listener => { notificationOpens.add(listener); return () => { notificationOpens.delete(listener); }; };
Object.assign(window, { openReadFixture: {
  notificationOpen: (thread: ThreadKey) => {
    holdNotification = true;
    notificationOpens.forEach(listener => listener(thread));
  },
  notificationReply: (thread: ThreadKey) => { notificationOpens.forEach(listener => listener(thread, true)); },
  enqueues: () => structuredClone(calls.filter(call => call.method === "enqueueText")),
  notificationHeld: () => releaseNotification !== null,
  releaseNotification: () => { const send = releaseNotification; releaseNotification = null; send?.(); },
  arrive: ({ thread, signal = true, wrongRow = false, badge = true }: {
    thread: ThreadKey; signal?: boolean; wrongRow?: boolean; badge?: boolean;
  }) => {
    const next = (arrivals.get(key(thread)) ?? 0) + 1;
    arrivals.set(key(thread), next);
    if (badge) cleared.delete(key(thread));
    const offset = (thread.chatId === "long" ? 159 : 0) + next;
    emit({ kind: "account", accountId: thread.accountId });
    if (thread.topicId !== null) emit({ kind: "topics", accountId: thread.accountId, chatId: thread.chatId });
    const hint = { kind: "incomingReadTarget" as const, thread, readScopeRevision: readScopeRevision(thread),
      messageId: String(70 + offset), rowKey: String((wrongRow ? 2000 : 1000) + offset) };
    if (signal) emit(hint);
    return hint;
  },
  readScopeIdentity,
  replaceReadScope: (thread: ThreadKey) => {
    readIncarnations.set(key(thread), (readIncarnations.get(key(thread)) ?? 1) + 1);
    cleared.delete(key(thread));
    emit({ kind: "account", accountId: thread.accountId });
    return readScopeRevision(thread);
  },
  requests: () => structuredClone(calls.filter(call => call.method === "markConversationRead")),
  olderRequests: () => structuredClone(calls.filter(call => call.method === "history" && call.params.window.kind === "older")),
  saves: () => structuredClone(calls.filter(call => call.method === "saveAppPreferences")),
  preferences: () => structuredClone(preferences),
  proof: (thread: ThreadKey) => structuredClone(proofs.get(key(thread))),
  hold: (value: typeof hold) => { hold = value; },
  held: () => release !== null,
  release: (lose = false) => { const send = release; release = null; send?.(lose); },
  ghost: (value: boolean) => { ghost = value; emit({ kind: "ghostMode" }); },
  observe: emit,
} });
createRoot(document.getElementById("root")!).render(<StrictMode><App client={client} /></StrictMode>);
