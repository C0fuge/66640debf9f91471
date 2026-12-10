import assert from "node:assert/strict";
import test from "node:test";
import type { CoreRequest } from "../src/core";
import { createClient } from "../src/core/adapters/client";
import { validForwardBatchRequest, validForwardBatchResult, type ForwardStatus } from "../src/core/messageForward";

const thread = { accountId: "owner", chatId: "source", topicId: "topic" };
const input = { thread, context: "a".repeat(32), targetChatIds: ["b", "a", "c"] };
const reply = (statuses: ForwardStatus[]) => ({
  items: input.targetChatIds.map((chatId, index) => ({ chatId, status: statuses[index] })),
});
const off = async () => () => {};

test("batch request requires one to sixteen distinct authorized-shape chat IDs and an exact source", () => {
  assert.equal(validForwardBatchRequest(input), true);
  assert.equal(validForwardBatchRequest({ ...input, targetChatIds: Array.from({ length: 16 }, (_, index) => String(index)) }), true);
  for (const invalid of [
    { ...input, extra: true }, { ...input, context: "" }, { ...input, context: "A".repeat(32) },
    { ...input, thread: { ...thread, topicId: undefined } }, { ...input, thread: { ...thread, chatId: "local:source" } },
    { ...input, thread: { ...thread, messageId: "2" } }, { ...input, targetChatIds: [] },
    { ...input, targetChatIds: ["b", "b"] }, { ...input, targetChatIds: ["a", "local:chat"] },
    { ...input, targetChatIds: [null, "b"] }, { ...input, targetChatIds: Array(1) },
    { ...input, targetChatIds: Array.from({ length: 17 }, (_, index) => String(index)) },
  ]) assert.equal(validForwardBatchRequest(invalid), false);
});

test("the ordered forward receipt is exact and a stop cannot be followed by more dispatches", () => {
  for (const statuses of [
    ["sent", "sent", "sent"], ["sent", "refused", "notAttempted"], ["unknown", "notAttempted", "notAttempted"],
  ] as ForwardStatus[][]) assert.equal(validForwardBatchResult(reply(statuses), input.targetChatIds), true);
  const good = reply(["sent", "unknown", "notAttempted"]);
  for (const invalid of [
    null, {}, { ...good, forwarded: 1 }, { items: good.items.slice(1) },
    { items: [...good.items].reverse() }, { items: [good.items[0], good.items[0], good.items[2]] },
    { items: [{ ...good.items[0], messageId: "private" }, ...good.items.slice(1)] }, { items: Array(3) },
    reply(["notAttempted", "notAttempted", "notAttempted"]), reply(["unknown", "sent", "notAttempted"]),
    reply(["refused", "unknown", "notAttempted"]), reply(["sent", "notAttempted", "notAttempted"]),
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
