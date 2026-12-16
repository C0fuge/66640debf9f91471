import assert from "node:assert/strict";
import test from "node:test";
import type { CoreRequest } from "../src/core";
import { createClient } from "../src/core/adapters/client";
import { validForwardBatchRequest, validForwardBatchResult, validForwardReview, validForwardSelectionReviewRequest, type ForwardStatus } from "../src/core/messageForward";

const thread = { accountId: "owner", chatId: "source", topicId: "topic" };
const input = { thread, context: "a".repeat(32), targetChatIds: ["b", "a", "c"] };
const reply = (statuses: ForwardStatus[]) => ({
  items: input.targetChatIds.map((chatId, index) => ({ chatId, status: statuses[index] })),
});
const off = async () => () => {};

test("batch request requires one to sixteen distinct authorized-shape chat IDs and an exact source", () => {
  assert.equal(validForwardBatchRequest(input), true);
  assert.equal(validForwardBatchRequest({ ...input, dropAuthor: true, messageCount: 2 }), true);
  assert.equal(validForwardBatchRequest({ ...input, targetChatIds: Array.from({ length: 16 }, (_, index) => String(index)) }), true);
  for (const invalid of [
    { ...input, extra: true }, { ...input, dropAuthor: false }, { ...input, dropAuthor: null }, { ...input, messageCount: 1 }, { ...input, messageCount: "2" }, { ...input, context: "" }, { ...input, context: "A".repeat(32) },
    { ...input, thread: { ...thread, topicId: undefined } }, { ...input, thread: { ...thread, chatId: "local:source" } },
    { ...input, thread: { ...thread, messageId: "2" } }, { ...input, targetChatIds: [] },
    { ...input, targetChatIds: ["b", "b"] }, { ...input, targetChatIds: ["a", "local:chat"] },
    { ...input, targetChatIds: [null, "b"] }, { ...input, targetChatIds: Array(1) },
    { ...input, targetChatIds: Array.from({ length: 17 }, (_, index) => String(index)) },
  ]) assert.equal(validForwardBatchRequest(invalid), false);
});

test("forward review only accepts literal optional author-hiding capability", () => {
  const source = { thread, selection: { messageId: "2", rowKey: "1", ownerContext: {
    accountId: thread.accountId, sessionId: "a".repeat(32), contextToken: "b".repeat(32),
  } } };
  const review = { accountId: thread.accountId, messageId: "2", recipients: [{ chatId: "a", title: "A", kind: "dm" }],
    context: input.context, more: false };
  assert.equal(validForwardReview(review, source), true);
  assert.equal(validForwardReview({ ...review, canDropAuthor: true }, source), true);
  for (const canDropAuthor of [false, null, "true", { enabled: true }]) {
    assert.equal(validForwardReview({ ...review, canDropAuthor }, source), false);
  }
});

test("one review binds the original ordered selection and every recipient count is exact", () => {
  const ownerContext = { accountId: thread.accountId, sessionId: "a".repeat(32), contextToken: "b".repeat(32) };
  const first = { thread, selection: { messageId: "42", rowKey: "2", ownerContext } };
  const last = { thread: { ...thread, topicId: "elsewhere" }, selection: { messageId: "41", rowKey: "1", ownerContext } };
  const request = { ...first, query: "", additionalSources: [last] };
  assert.equal(validForwardSelectionReviewRequest(request), true);
  for (const additionalSources of [[], [first], [{ ...last, thread: { ...last.thread, chatId: "foreign" } }]]) {
    assert.equal(validForwardSelectionReviewRequest({ ...request, additionalSources }), false);
  }
  const observation = { accountId: thread.accountId, messageId: "42", messageIds: ["42", "41"], recipients: [], context: null, more: false };
  assert.equal(validForwardReview(observation, request), true);
  assert.equal(validForwardReview(observation, first), false);
  assert.equal(validForwardReview({ ...observation, messageIds: ["41", "42"] }, request), false);
  const partial = { items: [
    { chatId: "b", status: "sent", forwarded: 2 }, { chatId: "a", status: "notAttempted", forwarded: 1 },
    { chatId: "c", status: "notAttempted", forwarded: 0 },
  ] };
  assert.equal(validForwardBatchResult(partial, input.targetChatIds, 2), true);
  assert.equal(validForwardBatchResult(partial, input.targetChatIds), false);
  assert.equal(validForwardBatchResult({ items: [partial.items[0], partial.items[1], { ...partial.items[2], forwarded: 1 }] },
    input.targetChatIds, 2), false);
});

test("the ordered forward receipt is exact and a stop cannot be followed by more dispatches", () => {
  for (const statuses of [
    ["sent", "sent", "sent"], ["sent", "notAttempted", "notAttempted"], ["sent", "refused", "notAttempted"], ["unknown", "notAttempted", "notAttempted"],
  ] as ForwardStatus[][]) assert.equal(validForwardBatchResult(reply(statuses), input.targetChatIds), true);
  const good = reply(["sent", "unknown", "notAttempted"]);
  for (const invalid of [
    null, {}, { ...good, forwarded: 1 }, { items: good.items.slice(1) },
    { items: [...good.items].reverse() }, { items: [good.items[0], good.items[0], good.items[2]] },
    { items: [{ ...good.items[0], messageId: "private" }, ...good.items.slice(1)] }, { items: Array(3) },
    reply(["notAttempted", "notAttempted", "notAttempted"]), reply(["unknown", "sent", "notAttempted"]),
    reply(["refused", "unknown", "notAttempted"]), reply(["sent", "notAttempted", "unknown"]),
  ]) assert.equal(validForwardBatchResult(invalid, input.targetChatIds), false);
});

test("forward batch adapter snapshots input, reports lost and malformed finals unknown, and leaves the single ACK intact", async () => {
  const calls: CoreRequest[] = [];
  let respond: unknown = { ok: true, value: reply(["sent", "unknown", "notAttempted"]) };
  const client = createClient(async request => { calls.push(request); return respond; }, off);
  assert.ok(client.forwardMessageToChats && client.forwardMessage);
  const editable = structuredClone(input);
  const success = client.forwardMessageToChats(editable);
  editable.targetChatIds.reverse();
  editable.thread.chatId = "other";
  assert.deepEqual(await success, reply(["sent", "unknown", "notAttempted"]));
  assert.deepEqual(calls, [{ method: "forwardMessageToChats", params: input }]);
  await assert.rejects(client.forwardMessageToChats({ ...input, targetChatIds: ["a", "a"] }), { code: "invalid_request" });
  assert.equal(calls.length, 1);
  for (const bad of [
    { ok: true, value: null }, { ok: true, value: { items: [] } }, { ok: true, value: reply(["sent", "sent", "sent"]), extra: true },
    { ok: false, error: { code: "unavailable", message: "Loss", outcomeUnknown: "yes" } },
    { ok: false, error: { code: "unavailable", message: "Loss", outcomeUnknown: true, retrySafe: false } },
    { ok: false, error: { code: "conflict" } },
    { ok: false, error: { code: "conflict", message: "Mismatch", retrySafe: true } },
    { ok: false, error: { code: "conflict", message: "Mismatch", extra: true } },
    undefined,
  ]) {
    respond = bad;
    await assert.rejects(client.forwardMessageToChats(input), { code: "unavailable", outcomeUnknown: true, retrySafe: false });
  }
  respond = { ok: false, error: { code: "conflict", message: "Mismatch" } };
  await assert.rejects(client.forwardMessageToChats(input), error =>
    (error as {code: string; outcomeUnknown?: true}).code === "conflict" && !("outcomeUnknown" in (error as object)));
  respond = { ok: true, value: null };
  assert.equal(await client.forwardMessage({ thread, context: input.context, targetChatId: "b" }), null);

  const lost = createClient(async () => { throw Error("synthetic transport loss"); }, off);
  assert.ok(lost.forwardMessageToChats);
  await assert.rejects(lost.forwardMessageToChats(input), { code: "unavailable", outcomeUnknown: true, retrySafe: false });
});
