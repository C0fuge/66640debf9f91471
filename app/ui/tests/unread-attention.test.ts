import { strict as assert } from "node:assert";
import test from "node:test";
import { createClient } from "../src/core/adapters/client";
import type { CoreChange, CoreRequest } from "../src/core";
import { validUnreadAttentionList, validUnreadAttentionParams } from "../src/core/unreadAttention";

const thread = { accountId: "owner", chatId: "forum", topicId: "42" };
const scope = { thread, kind: "mention" } as const;
const ids = ["9", "10"];
const reviewId = "a".repeat(32);
const otherReview = "b".repeat(32);
const ok = (value: unknown) => ({ ok: true, value });
const notRetryable = { code: "unavailable", outcomeUnknown: true, retrySafe: false };

test("attention codecs require exact scope, ordered original IDs and a bounded complete list", () => {
  assert.equal(validUnreadAttentionList({ reviewId, messageIds: ids, complete: true }), true);
  assert.equal(validUnreadAttentionList({ reviewId, messageIds: ["2147483647"], complete: true }), true);
  assert.equal(validUnreadAttentionList({ reviewId, messageIds: [], complete: true }), true);
  for (const messageIds of [["10", "9"], ["9", "9"], ["09"], ["local:9"], ["0"], ["2147483648"], [9]]) {
    assert.equal(validUnreadAttentionList({ reviewId, messageIds, complete: true }), false);
  }
  const cap = Array.from({ length: 200 }, (_, i) => String(i + 1));
  assert.equal(validUnreadAttentionList({ reviewId, messageIds: cap, complete: true }), false);
  assert.equal(validUnreadAttentionList({ reviewId, messageIds: cap, complete: false }), true);
  assert.equal(validUnreadAttentionList({ reviewId, messageIds: cap, complete: false, strange: null }), false);
  assert.equal(validUnreadAttentionParams("openUnreadAttention", { ...scope, reviewId, messageId: "10", limit: 100 }), true);
  assert.equal(validUnreadAttentionParams("openUnreadAttention", { ...scope, reviewId, messageId: "10", limit: 101 }), false);
  assert.equal(validUnreadAttentionParams("markUnreadAttentionRead", { ...scope, reviewId, messageIds: [] }), false);
  assert.equal(validUnreadAttentionList({ messageIds: ids, complete: true }), false);
  assert.equal(validUnreadAttentionList({ reviewId: reviewId.toUpperCase(), messageIds: ids, complete: true }), false);
  assert.equal(validUnreadAttentionParams("openUnreadAttention", { ...scope, messageId: "10", limit: 50 }), false);
  assert.equal(validUnreadAttentionParams("markUnreadAttentionRead", { ...scope, reviewId: "short", messageIds: ids }), false);
  assert.equal(validUnreadAttentionParams("listUnreadAttention", { ...scope, thread: { ...thread, topicId: "local:42" } }), false);
});

test("actual client forwards exact read ACK and treats malformed and lost mutation responses as nonretryable", async () => {
  const calls: CoreRequest[] = [];
  let reply: unknown = ok(null);
  const client = createClient(async request => { calls.push(request); return reply; }, async () => () => {});
  assert.equal(await client.markUnreadAttentionRead!({ ...scope, reviewId, messageIds: ids }), null);
  const expected = { method: "markUnreadAttentionRead", params: { ...scope, reviewId, messageIds: ids } };
  assert.deepEqual(calls, [expected]);
  for (reply of [ok({}), { ...ok(null), extra: true }, null]) {
    await assert.rejects(client.markUnreadAttentionRead!({ ...scope, reviewId, messageIds: ids }), notRetryable);
  }
  assert.deepEqual(calls, Array(4).fill(expected));
  reply = { ok: false, error: { code: "unsupported", message: "Synthetic refusal" } };
  await assert.rejects(client.markUnreadAttentionRead!({ ...scope, reviewId, messageIds: ids }), { code: "unsupported" });
  reply = { ok: false, error: { code: "conflict", message: "Synthetic uncertain reply", outcomeUnknown: true, retrySafe: false } };
  await assert.rejects(client.markUnreadAttentionRead!({ ...scope, reviewId, messageIds: ids }),
    { code: "conflict", outcomeUnknown: true, retrySafe: false });
  await assert.rejects(client.markUnreadAttentionRead!({ ...scope, reviewId, messageIds: ["10", "9"] }), { code: "invalid_request" });
  assert.equal(calls.length, 6);
  reply = ok(null);
  assert.equal(await client.markUnreadAttentionRead!({ ...scope, reviewId: otherReview, messageIds: ids }), null);
  assert.deepEqual(calls.at(-1), { ...expected, params: { ...scope, reviewId: otherReview, messageIds: ids } });
  const lost = createClient(async () => { throw Error("synthetic transport loss"); }, async () => () => {});
  await assert.rejects(lost.markUnreadAttentionRead!({ ...scope, reviewId, messageIds: ids }), notRetryable);
});

test("mismatched and pre-clear targeted client responses cannot replace saved history", async () => {
  let wire: ((value: CoreChange) => void) | null = null;
  let settle: (value: unknown) => void = () => {};
  const request = new Promise(resolve => { settle = resolve; });
  const client = createClient(async () => request, async listen => { wire = listen; return () => {}; });
  const stop = await client.subscribe(() => {});
  const held = client.openUnreadAttention!({ ...scope, reviewId, messageId: "10", limit: 50 });
  (wire as ((value: CoreChange) => void) | null)?.({ kind: "historyClear", accountId: thread.accountId, chatId: thread.chatId });
  settle(ok({ target: "10" }));
  await assert.rejects(held, { code: "conflict" });
  stop();

  const wrong = createClient(async () => ok({ target: "9" }), async () => () => {});
  await assert.rejects(wrong.openUnreadAttention!({ ...scope, reviewId, messageId: "10", limit: 50 }), { code: "unavailable" });
});
