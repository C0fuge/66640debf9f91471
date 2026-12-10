import assert from "node:assert/strict";
import test from "node:test";
import { globalHitKey, openGlobalHit, validGlobalSearchPage } from "../src/components/globalSearch";
import type { ChatSummary, CoreClient, GlobalSearchHit, GlobalSearchPage, HistoryPage } from "../src/core";

const thread = { accountId: "max-owner", chatId: "shared-id", topicId: null };
const context = "b".repeat(32);
const hit: GlobalSearchHit = { thread, messageId: "123", chatTitle: "Chat", sentAt: "0", snippet: "😀 text", snippetHighlights: [{ offset: 0, length: 2 }] };
const params = { accountId: null, query: "text", offset: 0, utcOffsetMinutes: 0 };
const page: GlobalSearchPage = { accountId: null, offset: 0, nextOffset: 16, context, hits: [hit], invalidFilters: [] };
const parent: ChatSummary = { thread, title: "Chat", kind: "dm", unreadCount: 0, archived: true, pinned: false, muted: false, canPost: true,
  isForum: false, lastMessageAt: "0", lastMessagePreview: "text", lastMessageKind: null, markedUnread: false };
const history: HistoryPage = { target: hit.messageId, moreOlder: false, moreNewer: false,
  ownerContext: { accountId: thread.accountId, contextToken: "original", sessionId: "session" },
  items: [{ kind: "message", message: { rowKey: "1", messageId: hit.messageId, topicId: null, direction: "in", text: "actual message",
    sentAt: "0", senderName: null, entities: [], mediaKind: null, edited: false, deleted: false, delivery: null, replyTo: null } }] };
const client = (fields: Partial<CoreClient>): CoreClient => fields as CoreClient;

test("global results distinguish matching IDs on different accounts and validate page scope", () => {
  const second = { ...hit, thread: { ...thread, accountId: "other" } };
  assert.notEqual(globalHitKey(hit), globalHitKey(second));
  assert.equal(validGlobalSearchPage({ ...page, hits: [hit, second] }, params), true);
  for (const invalid of [{ ...page, hits: [hit, hit] }, { ...page, offset: 16 }, { ...page, nextOffset: 17 },
    { ...page, context: null }, { ...page, accountId: "other" },
    { ...page, hits: [{ ...hit, snippetHighlights: [{ offset: 1, length: 1 }] }] }]) {
    assert.equal(validGlobalSearchPage(invalid, params), false);
  }
  assert.equal(validGlobalSearchPage({ ...page, accountId: "other" }, { ...params, accountId: "other" }), false);
});

test("opening a global hit reads and validates the original account and cached row", async () => {
  const calls: unknown[] = [];
  const destination = await openGlobalHit(client({
    listChats: async request => { calls.push(request); return [parent]; },
    openCachedMessage: async request => { calls.push(request); return history; },
  }), hit, context, () => true);
  assert.deepEqual(destination, { parent, topic: null, page: history });
  assert.deepEqual(calls, [{ accountId: thread.accountId, archived: null }, { thread, messageId: hit.messageId, limit: 50, context }]);
  await assert.rejects(openGlobalHit(client({
    listChats: async () => [parent],
    openCachedMessage: async () => ({ ...history, ownerContext: { ...history.ownerContext!, accountId: "other" } }),
  }), hit, context, () => true));
});

test("closing or clearing the search during navigation leaves the current conversation intact", async () => {
  let release!: () => void;
  let current = true;
  let opened = false;
  const waiting = openGlobalHit(client({
    listChats: async () => new Promise(resolve => { release = () => resolve([parent]); }),
    openCachedMessage: async () => { opened = true; return history; },
  }), hit, context, () => current);
  current = false;
  release();
  assert.equal(await waiting, null);
  assert.equal(opened, false);
});
