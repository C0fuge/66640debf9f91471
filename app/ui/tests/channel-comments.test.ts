import assert from "node:assert/strict";
import test from "node:test";
import type { ChannelCommentReceipt, ChannelCommentRequest, CoreClient, CoreRequest, MessageRepliesView, ReplyPreview } from "../src/core";
import { channelCommentCount, validChannelCommentRequest, validChannelCommentReceipt } from "../src/core/channelComments";
import { createClient } from "../src/core/adapters/client";
import { replyPages, validMessageReplies } from "../src/components/thread/discoveryReads";
import { channelCommentWork } from "../src/components/thread/channelCommentWork";

const thread = { accountId: "owner", chatId: "channel", topicId: null };
const selection = { messageId: "70", rowKey: "1", ownerContext: { accountId: "owner", sessionId: "a".repeat(32), contextToken: "b".repeat(32) } };
const request: ChannelCommentRequest = { thread, selection, context: "c".repeat(32), text: "😀 plain",
  entities: [{ type: "bold", offset: 0, length: 2 }] };
const item: ReplyPreview = { messageId: "81", topicId: null, direction: "out", sentAt: "1700000000000", senderName: null,
  text: request.text, entities: request.entities!, mediaKind: null, attachment: null };
const receipt: ChannelCommentReceipt = { source: thread, sourceMessageId: "70", threadChatId: "discussion", item };
const ok = (value: unknown) => ({ ok: true, value });
const unavailable = { code: "unavailable", outcomeUnknown: true, retrySafe: false };

test("channel comment admission binds an exact original post, token and canonical UTF-16 formatting", () => {
  assert.equal(channelCommentCount(0), true);
  assert.equal(channelCommentCount(-1), false);
  assert.equal(channelCommentCount(1.5), false);
  assert.equal(validChannelCommentRequest(request), true);
  assert.equal(validChannelCommentRequest({ ...request, entities: [{ type: "strike", offset: 0, length: 2 }] }), true);
  for (const value of [
    { ...request, thread: { ...thread, topicId: "42" } },
    { ...request, selection: { ...selection, ownerContext: { ...selection.ownerContext, accountId: "other" } } },
    { ...request, selection: { ...selection, messageId: "local:70" } },
    { ...request, context: "C".repeat(32) },
    { ...request, text: " " },
    { ...request, text: "x".repeat(4097) },
    { ...request, entities: [{ type: "bold", offset: 0, length: 1 }] },
    { ...request, entities: [{ type: "strikethrough", offset: 0, length: 2 }] },
    { ...request, entities: [{ type: "text_url", offset: 0, length: 2, url: "https://example.test" }] },
    { ...request, requestKey: "borrowed" },
  ]) assert.equal(validChannelCommentRequest(value), false);
});

test("only exact detached receipt closes the original actual App send", async () => {
  const calls: CoreRequest[] = [];
  let reply: unknown = ok(receipt);
  const client = createClient(async value => { calls.push(value); return reply; }, async () => () => {});
  assert.deepEqual(await client.sendChannelComment!(request), receipt);
  assert.deepEqual(calls, [{ method: "sendChannelComment", params: request }]);
  assert.equal(validChannelCommentReceipt(receipt, request, "other-discussion"), false);
  assert.equal(validChannelCommentReceipt({ ...receipt, item: { ...item, entities: [
    ...item.entities, { type: "url", offset: 3, length: 5 },
  ] } }, request, "discussion"), true);
  for (reply of [
    ok(null), { ...ok(receipt), extra: true }, ok({ ...receipt, sourceMessageId: "72" }),
    ok({ ...receipt, source: { ...thread, accountId: "other" } }), ok({ ...receipt, item: { ...item, direction: "in" } }),
    ok({ ...receipt, item: { ...item, text: "another comment" } }), ok({ ...receipt, item: { ...item, cachedContext: null } }),
    ok({ ...receipt, item: { ...item, entities: [{ type: "bold", offset: 0, length: 1 }] } }),
    { ok: false, error: { code: "conflict", message: "Invalid envelope", retrySafe: true } },
  ]) await assert.rejects(client.sendChannelComment!(request), unavailable);
  reply = { ok: false, error: { code: "conflict", message: "Original expired" } };
  await assert.rejects(client.sendChannelComment!(request), { code: "conflict", retrySafe: false });
  const lost = createClient(async () => { throw Error("synthetic transport loss"); }, async () => () => {});
  await assert.rejects(lost.sendChannelComment!(request), unavailable);
});

test("initial comment review is consumed once and cannot be replaced by a pagination token", async () => {
  const page: MessageRepliesView = { source: thread, sourceMessageId: selection.messageId, threadChatId: "discussion",
    items: [], nextCursor: "next", commentContext: request.context };
  let reply: MessageRepliesView = page;
  const client = { listMessageReplies: async () => reply } as unknown as CoreClient;
  assert.equal(validMessageReplies({ ...page, commentContext: null }, thread, selection), false);
  const session = replyPages(client, thread, selection);
  await session.read(true);
  const first = session.snapshot().review!;
  assert.equal(first.context, request.context);
  reply = { ...page, items: [{ ...item, messageId: "58" }], nextCursor: "later" };
  delete reply.commentContext;
  await session.read(false);
  assert.equal(session.snapshot().review, first);
  assert.equal(session.consumeComment(first), true);
  assert.equal(session.consumeComment(first), false);
  session.appendComment(first, item);
  assert.deepEqual(session.snapshot().items.map(row => row.messageId), ["58", "81"]);
  reply = { ...page, commentContext: "d".repeat(32) };
  await session.read(false);
  assert.equal(session.currentComment(first), false);
  await session.read(true);
  assert.notEqual(session.snapshot().review, first);
  assert.equal(session.consumeComment(first), false);
});

test("unknown comment receipt survives remount without adopting other accounts or posts", () => {
  const client = {} as CoreClient;
  const work = channelCommentWork(client, thread, selection);
  const finish = work.begin()!;
  assert.equal(work.phase(), "pending");
  assert.equal(work.begin(), null);
  finish(true);
  const replacement = channelCommentWork(client, thread, { ...selection, rowKey: "2",
    ownerContext: { ...selection.ownerContext, contextToken: "d".repeat(32) } });
  assert.equal(replacement.phase(), "unknown");
  assert.equal(replacement.begin(), null);
  assert.equal(channelCommentWork(client, { ...thread, accountId: "other" }, selection).phase(), null);
  assert.equal(channelCommentWork(client, thread, { ...selection, messageId: "71" }).phase(), null);
});
