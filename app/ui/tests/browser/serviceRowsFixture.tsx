import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "../../src/App";
import { createClient } from "../../src/core/adapters/client";
import type { ChatSummary, CoreChange, CoreRequest, HistoryPage, Inventory, Message, ThreadKey, TopicSummary } from "../../src/core";
import { defaultPreferencesView } from "../../src/preferences/model";
import "../../src/styles.css";

const flags = new URLSearchParams(location.search);
const preferences = defaultPreferencesView();
if (flags.has("ru")) preferences.preferences.locale = "ru";
if (flags.has("streamer")) preferences.preferences.streamerMode = true;
const listeners = new Set<(change: CoreChange) => void>();
const emit = (change: CoreChange) => listeners.forEach(listener => listener(change));
const calls: CoreRequest[] = [];
const owner = "owner";
const forum: ThreadKey = { accountId: owner, chatId: "forum", topicId: null };
const inventory: Inventory = {
  plugins: [{
    pluginId: "telegram", name: "Telegram", brandColor: null, phase: "running",
    capabilities: { topics: true, "replies.list": true, "reactions.send": true, "messages.delete": true },
    authMethods: [], settingsSchema: null,
  }],
  accounts: [
    { accountId: owner, pluginId: "telegram", label: "Alpha", enabled: true, phase: "running", state: "connected", reconnecting: false },
    { accountId: "other", pluginId: "telegram", label: "Beta", enabled: true, phase: "running", state: "connected", reconnecting: false },
  ],
  mediaAccess: { saveCopy: false },
  composerAccess: { chooseFile: false, ...(flags.has("cached") ? {} : { servicePin: true }) },
};
const titleChange = { kind: "title_changed", actorName: "Private Actor", title: "Private Title" } as const;
function chat(accountId: string, chatId: string): ChatSummary {
  return {
    thread: { accountId, chatId, topicId: null }, title: "Fixture " + chatId, kind: "group", archived: false,
    pinned: false, muted: false, canPost: true, isForum: chatId === "forum", unreadCount: chatId === "group" ? 2 : 0,
    markedUnread: false, lastMessageAt: "1700000000000",
    lastMessagePreview: chatId === "legacy" ? "Legacy Actor" : null, lastMessageKind: chatId === "legacy" ? "action:left" : "text",
    ...(chatId === "group" || chatId === "draft" ? { lastMessageServiceAction: titleChange } : {}),
    ...(chatId === "draft" ? { draftPreview: "Unsent note" } : {}),
  };
}
const topic: TopicSummary = {
  thread: { ...forum, topicId: "42" }, title: "Topic 42", iconEmoji: null, iconCustomEmojiId: null, iconColor: null,
  isGeneral: false, pinned: false, closed: false, hidden: false, unreadCount: "0", unreadMentions: "0",
  unreadReactions: "0", lastMessageAt: null, lastMessagePreview: null,
};
const ownerContext = (thread: ThreadKey) => ({ accountId: thread.accountId, sessionId: "a".repeat(32), contextToken: "b".repeat(32) });
const message = (thread: ThreadKey, messageId: string, rowKey: string, edit: Partial<Message> = {}): Message => ({
  messageId, rowKey, topicId: thread.topicId, direction: "in", senderName: "A sender", text: "Ordinary message",
  sentAt: "1700000000000", replyTo: null, entities: [], mediaKind: null, edited: false, deleted: false, delivery: null, ...edit,
});
const olderPinTarget = (thread: ThreadKey) => message(thread, "71", "1", { text: "Original pin target", sentAt: "1699913600000" });
function history(thread: ThreadKey): HistoryPage {
  const hasPin = thread.chatId === "group" || thread.chatId === "forum";
  const pin = message(thread, "80", "3", {
    topicId: thread.chatId === "forum" ? "42" : null, text: "Raw native service text must not appear",
    serviceAction: { kind: "pinned", fromSelf: true, pinTargetMessageId: "71" },
  });
  const messages = [
    ...(hasPin && flags.has("cached") && !flags.has("noTarget") ? [olderPinTarget(thread)] : []),
    message(thread, "79", "2", { direction: "out" }),
    ...(hasPin ? [pin] : []),
    message(thread, "81", "4", { serviceAction: titleChange }),
    message(thread, "82", "5", { direction: "out", serviceAction: { kind: "call", missed: true, video: true, durationSeconds: 148 } }),
  ];
  return {
    ownerContext: ownerContext(thread), historyGeneration: "491:5", moreOlder: false, moreNewer: false,
    items: messages.map(message => ({ kind: "message", message })),
  };
}
let holdNext = false;
let release: ((value: "valid" | "changedGeneration" | "changedTopic") => void) | null = null;
const refused = { ok: false, error: { code: "unsupported", message: "Synthetic refusal" } };
const ok = (value: unknown) => ({ ok: true, value: structuredClone(value) });
const client = createClient(async request => {
  calls.push(request);
  switch (request.method) {
    case "inventory": return ok(inventory);
    case "getAppLock": return ok({ configured: false, locked: false, idleSeconds: 300, retryAfterMs: 0 });
    case "getAppPreferences": return ok(preferences);
    case "getGhostMode": return ok({ enabled: true, deliveryIncomplete: false, limitedPlatforms: [] });
    case "listChats": return ok(request.params.accountId === owner
      ? ["group", "forum", "legacy", "draft"].map(id => chat(owner, id)) : [chat("other", "group")]);
    case "listChatFolders": return ok({ accountId: request.params.accountId, context: null, status: "cached", items: [] });
    case "listRelationshipCategories": return ok({ revision: "0", categories: [] });
    case "listChatTopics": return ok({ thread: forum, items: [topic], source: request.params.source, nextCursor: null });
    case "getChatTopic": return ok(topic);
    case "history": return ok(history(request.params.thread));
    case "openServicePin":
    case "openCachedMessage": {
      const { thread } = request.params;
      const behavior = holdNext ? await new Promise<Parameters<NonNullable<typeof release>>[0]>(resolve => {
        holdNext = false;
        release = resolve;
      }) : "valid";
      const returnedTopic = behavior === "changedTopic" ? "other-topic" : thread.topicId;
      return ok({
        ownerContext: ownerContext(thread), historyGeneration: behavior === "changedGeneration" ? "491:6" : "491:5",
        moreOlder: false, moreNewer: true, target: "71",
        items: [{ kind: "message", message: olderPinTarget({ ...thread, topicId: returnedTopic }) }],
      });
    }
    case "getComposerDraft": return ok({ thread: request.params.thread, revision: "0".repeat(64), text: "", entities: [], replyMessageId: null, reply: null });
    case "listOutbox": return ok([]);
    default: return refused;
  }
}, async listener => { listeners.add(listener); return () => { listeners.delete(listener); }; });
Object.assign(window, { serviceRows: {
  requests: () => structuredClone(calls.filter(call => call.method === "openServicePin" || call.method === "openCachedMessage")),
  calls: () => calls.map(call => call.method),
  hold: () => { holdNext = true; },
  held: () => release !== null,
  release: (behavior: Parameters<NonNullable<typeof release>>[0] = "valid") => {
    const complete = release;
    release = null;
    complete?.(behavior);
  },
  observe: emit,
} });
createRoot(document.getElementById("root")!).render(<StrictMode><App client={client} /></StrictMode>);
