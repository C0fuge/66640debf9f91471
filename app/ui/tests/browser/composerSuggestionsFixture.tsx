import { createRoot } from "react-dom/client";
import { App } from "../../src/App";
import { createClient } from "../../src/core/adapters/client";
import type { ChatSummary, CoreChange, CoreRequest, HistoryPage, Inventory, MemberPage, MemberPreview, OutboxItem, ThreadKey } from "../../src/core";
import type { ComposerDraftView } from "../../src/core/composerDraft";
import { defaultPreferencesView } from "../../src/preferences/model";
import "../../src/styles.css";

const flags = new URLSearchParams(location.search);
const group: ThreadKey = { accountId: "owner", chatId: "source", topicId: null };
const otherGroup: ThreadKey = { ...group, chatId: "other" };
const max: ThreadKey = { accountId: "max-owner", chatId: "same-looking-group", topicId: null };
const chat = (thread: ThreadKey, title: string): ChatSummary => ({
  thread, title, kind: "group", archived: false, pinned: false, muted: false, canPost: true, isForum: false, unreadCount: 0,
  markedUnread: false, lastMessageAt: "1700000000000", lastMessagePreview: "Saved fixture message", lastMessageKind: "text",
});
const owner = (thread: ThreadKey) => ({ accountId: thread.accountId, sessionId: "a".repeat(32), contextToken: "b".repeat(32) });
const profileMention = { type: "mention_name", offset: 3, length: 22, userId: "9223372036854775807" };
const linkedText = "😀 Alice Without Username";
const linkedMessage = { text: linkedText, entities: [{ type: "spoiler", offset: 0, length: linkedText.length }, profileMention] };
const history = (thread: ThreadKey): HistoryPage => ({
  ownerContext: owner(thread), moreOlder: false, moreNewer: false,
  items: [{ kind: "message", message: { replyTo: null, rowKey: "1", messageId: "41", topicId: null, direction: "in",
    sentAt: "1700000000000", senderName: "Sample sender", text: "Saved fixture message", entities: [], mediaKind: null,
    edited: false, deleted: false, delivery: null,
    ...(flags.has("mention-profile") && thread.accountId === group.accountId && thread.chatId === group.chatId ? linkedMessage : {}) } }],
});
const inventory: Inventory = {
  plugins: [
    { pluginId: "telegram", name: "Telegram", brandColor: null, phase: "running",
      capabilities: { members: true, "contacts.info": true, "send.entities": { types: ["bold", "mention", "mention_name"] }, "send.silent": true }, authMethods: [], settingsSchema: null },
    { pluginId: "max", name: "MAX", brandColor: null, phase: "running",
      capabilities: { members: true, "send.entities": { types: [] } }, authMethods: [], settingsSchema: null },
  ],
  accounts: [
    { accountId: "owner", pluginId: "telegram", label: "Alpha", enabled: true, phase: "running", state: "connected", reconnecting: false },
    { accountId: "max-owner", pluginId: "max", label: "Beta", enabled: true, phase: "running", state: "connected", reconnecting: false },
  ],
  mediaAccess: { saveCopy: false },
  composerAccess: { chooseFile: false, silentText: true },
};
const preferences = defaultPreferencesView();
if (flags.has("ru")) preferences.preferences.locale = "ru";
if (flags.has("ctrl")) preferences.preferences.sendWithCtrlEnter = true;
if (flags.has("streamer")) preferences.preferences.streamerMode = true;

const calls: CoreRequest[] = [];
const listeners = new Set<(change: CoreChange) => void>();
const drafts = new Map<string, ComposerDraftView>();
const draftKey = (thread: ThreadKey) => JSON.stringify([thread.accountId, thread.chatId, thread.topicId]);
const draft = (thread: ThreadKey): ComposerDraftView => drafts.get(draftKey(thread)) ?? {
  thread, revision: "0".repeat(64), text: "", entities: [], replyMessageId: null, reply: null,
};
const member = (userId: string, username: string | null, displayName: string): MemberPreview => ({
  userId, username, displayName, role: "member", firstName: null, lastName: null, isBot: null, isContact: null, rank: null, joinedAt: null,
});
const memberPage = (thread: ThreadKey, items: MemberPreview[], nextCursor: string | null = null): MemberPage => ({
  thread, filter: "all", items, total: null, nextCursor,
});
let nextMembers: "good" | "hold" | "foreign" = "good";
let releaseMembers: ((value: MemberPage) => void) | null = null;
let sent = 0;
const ok = (value: unknown) => ({ ok: true, value: structuredClone(value) });
const client = createClient(async request => {
  calls.push(request);
  switch (request.method) {
    case "inventory": return ok(inventory);
    case "getAppLock": return ok({ configured: false, locked: false, idleSeconds: 300, retryAfterMs: 0 });
    case "getAppPreferences": return ok(preferences);
    case "getGhostMode": return ok({ enabled: false, deliveryIncomplete: false, limitedPlatforms: [] });
    case "listChats": return ok(request.params.accountId === "owner"
      ? [chat(group, "First group"), chat(otherGroup, "Other group")] : [chat(max, "MAX group")]);
    case "listChatFolders": return ok({ accountId: request.params.accountId, context: null, status: "cached", items: [] });
    case "listRelationshipCategories": return ok({ revision: "0", categories: [] });
    case "history": return ok(history(request.params.thread));
    case "getMentionProfile": return ok({
      accountId: group.accountId, photoContext: null, userContext: null, contactContext: null,
      profile: { userId: profileMention.userId, displayName: "Exact linked member", firstName: null, lastName: null,
        username: null, phone: null, bio: null, birthday: null, isBlocked: null, isContact: null,
        isPremium: null, commonChatsCount: null, status: null },
    });
    case "listOutbox": return ok([]);
    case "getComposerDraft": return ok(draft(request.params.thread));
    case "saveComposerDraft": {
      const { thread, edit, expectedRevision } = request.params;
      const previous = draft(thread);
      if (previous.revision !== expectedRevision) return { ok: false, error: { code: "conflict" } };
      const stored: ComposerDraftView = {
        thread, revision: (BigInt("0x" + previous.revision) + 1n).toString(16).padStart(64, "0"),
        text: edit.text, entities: edit.entities, replyMessageId: edit.replyMessageId,
        reply: edit.replyTo ? { ...edit.replyTo, preview: "Saved fixture message", previewLabel: null } : null,
      };
      drafts.set(draftKey(thread), stored);
      return ok(stored);
    }
    case "listChatMembers": {
      const { thread, cursor } = request.params;
      const mode = nextMembers;
      nextMembers = "good";
      if (mode === "hold") return ok(await new Promise<MemberPage>(resolve => { releaseMembers = resolve; }));
      if (mode === "foreign") return ok(memberPage({ ...thread, accountId: "foreign" }, [member("3", "outsider", "False match")]));
      return ok(cursor === null
        ? memberPage(thread, [member("1", "alex", "Alex Sample"), member("2", null, "Alice Without Username")], "native-cursor")
        : memberPage(thread, [member("3", "alice", "Alice Sample"), member("4", "printedname", "Alice Private")]));
    }
    case "enqueueText": {
      const item: OutboxItem = {
        thread: request.params.thread, kind: "sendText", id: "attempt-" + ++sent, state: "queued", outcomeUnknown: false,
        echoRowKey: null, nextAttemptAt: null, doneBytes: null, totalBytes: null,
      };
      return ok(item);
    }
    default: return { ok: false, error: { code: "unsupported" } };
  }
}, async listener => { listeners.add(listener); return () => { listeners.delete(listener); }; });
Object.assign(window, { composerSuggestionsFixture: {
  calls: () => structuredClone(calls),
  draft: () => structuredClone(draft(group)),
  next: (value: typeof nextMembers) => { nextMembers = value; },
  held: () => releaseMembers !== null,
  release: () => { releaseMembers?.(memberPage(group, [member("5", "staleaccount", "Stale member")], "stale-cursor")); releaseMembers = null; },
  lifecycle: () => listeners.forEach(listener => listener({ kind: "accountActivityReset", accountId: "owner" })),
  invalidate: (thread: ThreadKey) => listeners.forEach(listener =>
    listener({ kind: "chatInvalidated", accountId: thread.accountId, chatId: thread.chatId })),
} });
createRoot(document.getElementById("root")!).render(<App client={client} />);
