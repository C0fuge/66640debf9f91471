import { createRoot } from "react-dom/client";
import { App } from "../../src/App";
import { createClient } from "../../src/core/adapters/client";
import type { ChatSummary, CoreChange, CoreRequest, HistoryPage, Inventory, ThreadKey, TopicSummary, UnreadAttentionScope } from "../../src/core";
import { defaultPreferencesView } from "../../src/preferences/model";
import "../../src/styles.css";

const flags = new URLSearchParams(location.search);
const preferences = defaultPreferencesView();
if (flags.has("ru")) preferences.preferences.locale = "ru";
const listeners = new Set<(change: CoreChange) => void>();
const emit = (change: CoreChange) => listeners.forEach(listener => listener(change));
const calls: CoreRequest[] = [];
const telegram: ThreadKey = { accountId: "owner", chatId: "group", topicId: null };
const forum: ThreadKey = { accountId: "owner", chatId: "forum", topicId: null };
const max: ThreadKey = { accountId: "other", chatId: "max-chat", topicId: null };
const inventory: Inventory = {
  plugins: [
    { pluginId: "telegram", name: "Telegram", brandColor: null, phase: "running",
      capabilities: { "mentions.unread": true, "reactions.unread": !flags.has("noReactions"), topics: true },
      authMethods: [], settingsSchema: null },
    { pluginId: "max", name: "MAX", brandColor: null, phase: "running", capabilities: {},
      authMethods: [], settingsSchema: null },
  ],
  accounts: [
    { accountId: "owner", pluginId: "telegram", label: "Alpha", enabled: true, phase: "running", state: "connected", reconnecting: false },
    { accountId: "other", pluginId: "max", label: "Beta", enabled: true, phase: "running", state: "connected", reconnecting: false },
  ],
  mediaAccess: { saveCopy: false },
  composerAccess: { chooseFile: false, unreadAttention: true },
};
let mentions = 2;
let topicMentions = 1;
let ghost = false;
let hold: "openUnreadAttention" | "markUnreadAttentionRead" | "getGhostMode" | null = null;
let release: ((lose: boolean) => void) | null = null;
let nextListFails = false;
let listComplete = true;
let reviewNumber = 0;
const reviewKey = (scope: UnreadAttentionScope) => JSON.stringify([scope.thread.accountId, scope.thread.chatId, scope.thread.topicId, scope.kind]);
const reviews = new Map<string, string>();
function replaceReview(scope: UnreadAttentionScope) {
  const reviewId = (++reviewNumber).toString(16).padStart(32, "0");
  reviews.set(reviewKey(scope), reviewId);
  return reviewId;
}
const makeChat = (thread: ThreadKey, title: string): ChatSummary => ({
  thread, title, kind: "group", archived: false, pinned: false, muted: false, canPost: true, isForum: thread.chatId === "forum",
  unreadCount: 0, unreadMentions: thread.chatId === "group" ? mentions : 1, unreadReactions: 1,
  markedUnread: false, lastMessageAt: "1700000000000", lastMessagePreview: "Latest fixture", lastMessageKind: "text",
});
const topic = (topicId: string): TopicSummary => ({
  thread: { ...forum, topicId }, title: "Topic " + topicId, iconEmoji: null, iconCustomEmojiId: null, iconColor: null,
  isGeneral: false, pinned: false, closed: false, hidden: false, unreadCount: "0", unreadMentions: String(topicMentions),
  unreadReactions: "1", lastMessageAt: null, lastMessagePreview: null,
});
const history = (thread: ThreadKey, target?: string): HistoryPage => ({
  ownerContext: { accountId: thread.accountId, sessionId: "a".repeat(32), contextToken: "b".repeat(32) },
  moreOlder: false, moreNewer: target !== undefined, target: target ?? null,
  items: Array.from({ length: 64 }, (_, offset) => {
    const id = target === undefined ? String(100 + offset) : String(Number(target) - 25 + offset);
    return { kind: "message" as const, message: { replyTo: null, rowKey: thread.chatId + "-" + id, messageId: id,
      topicId: thread.topicId, direction: "in" as const, sentAt: String(1700000000000 + offset * 1000),
      senderName: "Sample sender", text: (target === id ? "Attention target " : "Cached message ") + id, entities: [],
      mediaKind: null, edited: false, deleted: false, delivery: null } };
  }),
});
const invalid = { ok: false, error: { code: "unsupported", message: "Synthetic refusal" } };
const ok = (value: unknown) => ({ ok: true, value: structuredClone(value) });
const markFocus: (string | null)[] = [];
const client = createClient(async request => {
  calls.push(request);
  if (request.method === "markUnreadAttentionRead") markFocus.push((document.activeElement as HTMLElement)?.dataset.messageId ?? null);
  if (request.method === hold && (request.method !== "getGhostMode" || (document.activeElement as HTMLElement)?.dataset.messageId)) {
    hold = null;
    const lost = await new Promise<boolean>(resolve => { release = resolve; });
    if (lost) throw Error("synthetic transport loss");
  }
  switch (request.method) {
    case "inventory": return ok(inventory);
    case "getAppLock": return ok({ configured: false, locked: false, idleSeconds: 300, retryAfterMs: 0 });
    case "getAppPreferences": return ok(preferences);
    case "getGhostMode": return ok({ enabled: ghost, deliveryIncomplete: false, limitedPlatforms: [] });
    case "listChats": return ok(request.params.accountId === "owner" ? [makeChat(telegram, "Group fixture"), makeChat(forum, "Forum fixture")] : [makeChat(max, "MAX fixture")]);
    case "listChatFolders": return ok({ accountId: request.params.accountId, context: null, status: "cached", items: [] });
    case "listRelationshipCategories": return ok({ revision: "0", categories: [] });
    case "listChatTopics": return ok({ thread: forum, items: [topic("42"), topic("43")], source: request.params.source, nextCursor: null });
    case "getChatTopic": return ok(topic(request.params.thread.topicId ?? "42"));
    case "history": return ok(history(request.params.thread));
    case "listUnreadAttention": {
      if (nextListFails) { nextListFails = false; return invalid; }
      const { thread, kind } = request.params;
      return ok({ reviewId: replaceReview(request.params), messageIds: kind === "reaction" ? ["82"] : thread.chatId === "forum" ? ["52"] : ["61", "68"], complete: listComplete });
    }
    case "openUnreadAttention": {
      if (reviews.get(reviewKey(request.params)) !== request.params.reviewId) {
        return { ok: false, error: { code: "conflict", message: "Synthetic stale original review" } };
      }
      return ok(history(request.params.thread, request.params.messageId));
    }
    case "markUnreadAttentionRead": {
      if (reviews.get(reviewKey(request.params)) !== request.params.reviewId) {
        return { ok: false, error: { code: "conflict", message: "Synthetic stale original review" } };
      }
      reviews.delete(reviewKey(request.params));
      if (request.params.kind === "mention") {
        if (request.params.thread.topicId !== null) topicMentions = 0;
        else mentions = 0;
        emit({ kind: "account", accountId: "owner" });
      }
      return ok(null);
    }
    case "getComposerDraft": return ok({ thread: request.params.thread, revision: "0".repeat(64), text: "", entities: [], replyMessageId: null, reply: null });
    case "listOutbox": return ok([]);
    default: return invalid;
  }
}, async listener => { listeners.add(listener); return () => { listeners.delete(listener); }; });
Object.assign(window, { unreadAttention: {
  requests: () => structuredClone(calls.filter(call =>
    call.method === "listUnreadAttention" || call.method === "openUnreadAttention" || call.method === "markUnreadAttentionRead")),
  markFocus: () => markFocus.slice(),
  observe: emit,
  replaceReview,
  hold: (value: typeof hold) => { hold = value; },
  held: () => release !== null,
  release: (lose = false) => { const send = release; release = null; send?.(lose); },
  ghost: (value: boolean) => { ghost = value; emit({ kind: "ghostMode" }); },
  incomplete: () => { listComplete = false; },
  refuseList: () => { nextListFails = true; },
} });
createRoot(document.getElementById("root")!).render(<App client={client} />);
