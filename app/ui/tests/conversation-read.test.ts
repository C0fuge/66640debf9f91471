import assert from "node:assert/strict";
import test from "node:test";
import type { AccountSummary, ChatSummary, CoreRequest, HistoryPage, Message, PluginSummary, ThreadKey } from "../src/core";
import { createClient, isChange } from "../src/core/adapters/client";
import { conversationReadSupport, latestConversationRead, validConversationRead } from "../src/core/conversationRead";

const thread: ThreadKey = { accountId: "owner", chatId: "chat", topicId: "topic" };
const ownerContext = { accountId: "owner", sessionId: "a".repeat(32), contextToken: "b".repeat(32) };
const incoming: Message = { messageId: "incoming", rowKey: "4", topicId: "topic", direction: "in", senderName: null,
  sentAt: "4", text: null, entities: [], mediaKind: null, edited: false, deleted: false, delivery: null, replyTo: null };
const item = (message: Message) => ({ kind: "message" as const, message });
const gap = { kind: "gap" as const, gapId: "7" };
const readSelection = { messageId: incoming.messageId, rowKey: incoming.rowKey, ownerContext: { ...ownerContext, contextToken: "c".repeat(32) } };
const page: HistoryPage = { ownerContext, readSelection, moreOlder: true, moreNewer: false, items: [gap, item(incoming),
  item({ ...incoming, direction: "out", rowKey: "5", messageId: "outgoing" }),
  item({ ...incoming, rowKey: "6", messageId: "local:provisional" }),
  item({ ...incoming, rowKey: "7", messageId: "deleted", deleted: true })] };
const params = { thread, selection: readSelection };

test("read target comes from a proved current tail and preserves the exact last incoming row", () => {
  assert.equal(latestConversationRead(thread, page, "telegram")?.selection, page.readSelection);
  for (const invalid of [{ ...page, items: [...page.items, gap] }, { ...page, target: "incoming" },
    { ...page, moreNewer: true }, { ...page, readSelection: undefined }, { ...page, readSelection: { ...readSelection, ownerContext } }, { ...page, ownerContext: null }, { ...page, ownerContext: { ...ownerContext, accountId: "other" } },
    { ...page, items: [item({ ...incoming, rowKey: "9223372036854775808" })] },
    { ...page, items: [item({ ...incoming, topicId: "other" })] },
    { ...page, timestampHistory: "partial" as const }]) {
    assert.equal(latestConversationRead(thread, invalid, "telegram"), null);
  }
  const maxThread = { ...thread, topicId: null };
  const maxPage = { ...page, items: [item({ ...incoming, topicId: null })] };
  assert.deepEqual(latestConversationRead(maxThread, { ...maxPage, timestampHistory: "partial" }, "max"), { ...params, thread: maxThread });
  assert.equal(latestConversationRead(maxThread, { ...maxPage, timestampHistory: "noProgress" }, "max"), null);
});

test("read capability belongs to exact account and a supported topic or nonforum chat", () => {
  const chat = { thread, isForum: true } as ChatSummary;
  const account: AccountSummary = { accountId: "owner", pluginId: "telegram", label: null, enabled: true, phase: "running", state: "connected", reconnecting: false };
  const plugin: PluginSummary = { pluginId: "telegram", name: "Fixture", brandColor: null, phase: "running", capabilities: { read_receipts: true }, authMethods: [], settingsSchema: null };
  assert.equal(conversationReadSupport(chat, account, plugin), true);
  assert.equal(conversationReadSupport({ ...chat, thread: { ...thread, topicId: null } }, account, plugin), false);
  assert.equal(conversationReadSupport(chat, { ...account, accountId: "foreign" }, plugin), false);
  assert.equal(conversationReadSupport(chat, account, { ...plugin, capabilities: { read_receipts: {} } }), false);
  assert.equal(conversationReadSupport(chat, { ...account, pluginId: "max" }, { ...plugin, pluginId: "max" }), false);
  assert.equal(conversationReadSupport({ ...chat, isForum: null, thread: { ...thread, topicId: null } }, { ...account, pluginId: "max" }, { ...plugin, pluginId: "max" }), true);
});

test("typed adapter sends only one exact read update and admits a null ACK only", async () => {
  const sent: CoreRequest[] = [];
  let response: unknown = { ok: true, value: null };
  const client = createClient(async request => { sent.push(request); if (response instanceof Error) throw response; return response; }, async () => () => {});
  assert.equal(await client.markConversationRead!(params), null);
  assert.deepEqual(sent, [{ method: "markConversationRead", params }]);
  const wrong = { ...params, selection: { ...params.selection, ownerContext: { ...ownerContext, accountId: "other" } } };
  assert.equal(validConversationRead(wrong), false);
  await assert.rejects(client.markConversationRead!(wrong), { code: "invalid_request" });
  assert.equal(sent.length, 1);
  response = { ok: false, error: { code: "conflict" } };
  await assert.rejects(client.markConversationRead!(params), { code: "conflict" });
  for (const uncertain of [new Error("lost"), { ok: true, value: {} }, { ok: false, error: { code: "unavailable", outcomeUnknown: true } }]) {
    const before: number = sent.length;
    response = uncertain;
    await assert.rejects(client.markConversationRead!(params), { code: "unavailable", outcomeUnknown: true, retrySafe: false });
    assert.equal(sent.length, before + 1);
  }
});


test("live incoming hint is a minimal exact scope and original cached row", () => {
  const hint = { kind: "incomingReadTarget", thread: { accountId: "owner", chatId: "peer", topicId: null }, messageId: "301", rowKey: "44", readScopeRevision: "a".repeat(64) };
  assert.equal(isChange(hint), true);
  assert.equal(isChange({ ...hint, thread: { ...hint.thread, topicId: "42" } }), true);
  assert.equal(isChange({ ...hint, messageId: "local:301" }), false);
  assert.equal(isChange({ ...hint, rowKey: "01" }), false);
  assert.equal(isChange({ ...hint, readScopeRevision: undefined }), false);
  assert.equal(isChange({ ...hint, readScopeRevision: "A".repeat(64) }), false);
  assert.equal(isChange({ ...hint, readScopeRevision: "a".repeat(63) }), false);
  assert.equal(isChange({ ...hint, thread: { accountId: "owner", chatId: "peer" } }), false);
  assert.equal(isChange({ ...hint, ownerContext: {} }), false);
  assert.equal(isChange({ ...hint, thread: { ...hint.thread, unrelated: true } }), false);
});
