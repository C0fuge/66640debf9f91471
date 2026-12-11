import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "../../src/App";
import { createClient } from "../../src/core/adapters/client";
import type { ChatSummary, CoreChange, CoreRequest, HistoryPage, Inventory, ReplyPreview, ThreadKey } from "../../src/core";
import { defaultPreferencesView } from "../../src/preferences/model";
import "../../src/styles.css";

const flags = new URLSearchParams(location.search);
const preferences = defaultPreferencesView();
if (flags.has("ru")) preferences.preferences.locale = "ru";
if (flags.has("ctrl")) preferences.preferences.sendWithCtrlEnter = true;
if (flags.has("streamer")) preferences.preferences.streamerMode = true;
const listeners = new Set<(change: CoreChange) => void>();
const emit = (change: CoreChange) => listeners.forEach(listener => listener(change));
const calls: CoreRequest[] = [];
const inventory: Inventory = {
  plugins: [
    { pluginId: "telegram", name: "Telegram", brandColor: null, phase: "running",
      capabilities: { "replies.list": true, "comments.send": !flags.has("readOnly"),
        "send.entities": { types: ["bold", "italic", "underline", "strike", "code", "spoiler"] } }, authMethods: [], settingsSchema: null },
    { pluginId: "max", name: "MAX", brandColor: null, phase: "running",
      capabilities: { "replies.list": true, "comments.send": true, "send.entities": true }, authMethods: [], settingsSchema: null },
  ],
  accounts: [
    { accountId: "owner", pluginId: "telegram", label: "Alpha", enabled: true, phase: "running", state: "connected", reconnecting: false },
    { accountId: "other", pluginId: "max", label: "Beta", enabled: true, phase: "running", state: "connected", reconnecting: false },
  ],
  mediaAccess: { saveCopy: false },
  composerAccess: { chooseFile: false },
};
function chat(chatId: string): ChatSummary {
  const thread = { accountId: chatId === "max-channel" ? "other" : "owner", chatId, topicId: null };
  return { thread, title: "Fixture " + chatId, kind: chatId === "group" ? "group" : "channel",
    archived: false, pinned: false, muted: false, canPost: true, isForum: false, unreadCount: 0,
    markedUnread: false, lastMessageAt: "1700000000000", lastMessagePreview: "Saved fixture message", lastMessageKind: "text" };
}
const history = (thread: ThreadKey): HistoryPage => ({
  ownerContext: { accountId: thread.accountId, sessionId: "a".repeat(32), contextToken: "b".repeat(32) },
  moreOlder: false, moreNewer: false,
  items: [0, 1, 2].map((commentCount, i) => ({ kind: "message", message: { replyTo: null, rowKey: String(1000 + i),
    messageId: String(70 + i), topicId: null, direction: "in", sentAt: String(1700000000000 + i * 1000),
    senderName: "Sample author", text: "Saved " + thread.chatId + " post " + i, entities: [], mediaKind: null,
    commentCount, edited: false, deleted: false, delivery: null } })),
});
const preview = (messageId: string, text: string, direction: ReplyPreview["direction"] = "in"): ReplyPreview => ({
  messageId, topicId: null, direction, sentAt: "1700000000000", senderName: null, text, entities: [], mediaKind: null, attachment: null,
});
const key = (thread: ThreadKey, messageId: string) => JSON.stringify([thread.accountId, thread.chatId, thread.topicId, messageId]);
const reviews = new Map<string, { token: string; discussion: string; used: boolean }>();
const posted = new Map<string, ReplyPreview[]>();
let serial = 0;
let messageNumber = 100;
let next: "hold" | "holdRefuse" | "refuse" | "wrongDiscussion" | null = null;
let release: ((lost: boolean) => void) | null = null;
const refused = { ok: false, error: { code: "unsupported", message: "Synthetic refusal" } };
const ok = (value: unknown) => ({ ok: true, value: structuredClone(value) });
const client = createClient(async request => {
  calls.push(request);
  switch (request.method) {
    case "inventory": return ok(inventory);
    case "getAppLock": return ok({ configured: false, locked: false, idleSeconds: 300, retryAfterMs: 0 });
    case "getAppPreferences": return ok(preferences);
    case "getGhostMode": return ok({ enabled: false, deliveryIncomplete: false, limitedPlatforms: [] });
    case "listChats": return ok(request.params.accountId === "owner" ? [chat("channel"), chat("group")] : [chat("max-channel")]);
    case "listChatFolders": return ok({ accountId: request.params.accountId, context: null, status: "cached", items: [] });
    case "listRelationshipCategories": return ok({ revision: "0", categories: [] });
    case "history": return ok(history(request.params.thread));
    case "listMessageReplies": {
      const { thread, selection, cursor } = request.params;
      const isChannel = thread.chatId !== "group";
      const discussion = isChannel ? "discussion-" + selection.messageId : thread.chatId;
      const scope = key(thread, selection.messageId);
      const token = (++serial).toString(16).padStart(32, "0");
      if (cursor === null) reviews.set(scope, { token, discussion, used: false });
      return ok({
        source: thread, sourceMessageId: selection.messageId, threadChatId: discussion,
        items: cursor !== null ? [preview("54", "Earlier reply")] : [
          ...(selection.messageId === "70" ? [] : [preview("58", "Existing reply")]), ...(posted.get(scope) ?? []),
        ],
        nextCursor: cursor === null && selection.messageId === "72" ? "more-cached" : null,
        // Negative controls deliberately include a well-formed token for MAX
        // and a normal group; neither is an eligible renderer composer.
        ...(cursor === null && !flags.has("noContext") ? { commentContext: token } : {}),
      });
    }
    case "sendChannelComment": {
      const { thread, selection, text, entities, context } = request.params;
      const scope = key(thread, selection.messageId);
      const review = reviews.get(scope);
      if (!review || review.used || review.token !== context) return { ok: false, error: { code: "conflict", message: "Synthetic stale review" } };
      review.used = true;
      const behavior = next;
      next = null;
      if (behavior === "refuse") return refused;
      if (behavior === "hold" || behavior === "holdRefuse") {
        const lost = await new Promise<boolean>(resolve => { release = resolve; });
        if (lost) throw Error("synthetic transport loss");
        if (behavior === "holdRefuse") return refused;
      }
      const item = { ...preview(String(++messageNumber), text, "out"), entities: entities ?? [] };
      posted.set(scope, [...posted.get(scope) ?? [], item]);
      return ok({ source: thread, sourceMessageId: selection.messageId, threadChatId: behavior === "wrongDiscussion" ? "other-discussion" : review.discussion, item });
    }
    case "getComposerDraft": return ok({ thread: request.params.thread, revision: "0".repeat(64), text: "", entities: [], replyMessageId: null, reply: null });
    case "listOutbox": return ok([]);
    default: return refused;
  }
}, async listener => { listeners.add(listener); return () => { listeners.delete(listener); }; });
Object.assign(window, { channelComments: {
  requests: () => structuredClone(calls.filter(call => call.method === "sendChannelComment")),
  calls: () => calls.map(call => call.method),
  review: ({ thread, messageId }: { thread: ThreadKey; messageId: string }) => structuredClone(reviews.get(key(thread, messageId))),
  next: (value: typeof next) => { next = value; },
  held: () => release !== null,
  release: (lost = false) => { const send = release; release = null; send?.(lost); },
  observe: emit,
  streamer: (enabled: boolean) => {
    preferences.revision = String(Number(preferences.revision) + 1);
    preferences.preferences.streamerMode = enabled;
    emit({ kind: "preferences" });
  },
} });
createRoot(document.getElementById("root")!).render(<StrictMode><App client={client} /></StrictMode>);
