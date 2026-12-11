import assert from "node:assert/strict";
import { test } from "node:test";
import type { CoreRequest, OutboxItem } from "../src/core";
import { createClient } from "../src/core/adapters/client";
import { scheduledTextOutboxStatus, scheduledTime, validSchedulePlan, validTextAcceptance } from "../src/core/textSchedule";
import { captureScheduledDraft, changeOutbox, DraftEntry, sendDraft, sendScheduledDraft } from "../src/components/composer/drafts";

const thread = { accountId:"owner", chatId:"original-chat", topicId:"topic" };
const scheduleAt = () => String(Math.ceil(Date.now() / 1000) * 1000 + 3_600_000);
const receipt = (scheduled: string): OutboxItem => ({
  id:"original-attempt", kind:"sendText", thread, state:"queued", echoRowKey:null, nextAttemptAt:null,
  doneBytes:null, totalBytes:null, outcomeUnknown:false, scheduleAt:scheduled,
});
const replyTo = { messageId:"message", rowKey:"1", ownerContext:{accountId:"owner",sessionId:"a".repeat(32),contextToken:"b".repeat(32)} };
const edit = { text:"😀 hello", entities:[{ type:"bold", offset:3, length:5 }], reply:{ ...replyTo, preview:"Original", previewLabel:null } };
const subscribe = async () => () => {};

test("schedule times are canonical concrete UTC dates at least one minute ahead", () => {
  const now = 1760000000000;
  assert.equal(validSchedulePlan("1760000060000", now), true);
  assert.equal(validSchedulePlan("1760000059000", now), false);
  for (const invalid of [null, 1760000060000, "01760000060000", "1760000060001", "2147483646000", "2147483648000", "2026-01-01T10:00:00Z"]) {
    assert.equal(scheduledTime(invalid), false);
  }
  assert.equal(scheduledTime("2147483647000"), true);
});

test("only the original time and no immediate echo confirm an actual scheduled enqueue", async () => {
  const time = scheduleAt(), input = { thread, text:edit.text, scheduleAt:time, replyTo };
  let actual: unknown = receipt(time);
  const calls: CoreRequest[] = [];
  const client = createClient(async request => { calls.push(request); return { ok:true, value:actual }; }, subscribe);
  assert.deepEqual(await client.enqueueText(input), actual);
  assert.deepEqual(calls, [{ method:"enqueueText", params:input }]);
  for (const wrong of [
    { ...actual as OutboxItem, scheduleAt:undefined }, { ...actual as OutboxItem, scheduleAt:String(Number(time) + 1000) },
    { ...actual as OutboxItem, echoRowKey:"2" }, { ...actual as OutboxItem, thread:{ ...thread, topicId:null } },
  ]) {
    actual = wrong;
    await assert.rejects(() => client.enqueueText(input), error => {
      const failure = error as { outcomeUnknown: boolean; retrySafe: boolean };
      return failure.outcomeUnknown === true && failure.retrySafe === false;
    });
  }
  for (const invalid of [{ ...input, silent:true as const }, { ...input, scheduleAt:null as unknown as string }]) {
    await assert.rejects(() => client.enqueueText(invalid), error => (error as {code:string}).code === "invalid_request");
  }
  assert.equal(calls.length, 5);
  assert.equal(validTextAcceptance({ ...receipt(time), state:"sent", scheduledMessageId:"73" }, thread, time), true);
  assert.equal(validTextAcceptance({ ...receipt(time), scheduledMessageId:"73" }, thread, time), false);
});

test("the decoder and outbox require the same concrete native ID before claiming a schedule was confirmed", async () => {
  const time = scheduleAt(), input = { thread, text:edit.text, scheduleAt:time, replyTo };
  const initial = receipt(time);
  const terminal = { ...initial, state:"sent" } as const;
  const native = { ...terminal, scheduledMessageId:"73" };
  let actual: unknown = native;
  const client = createClient(async () => ({ ok:true, value:actual }), subscribe);
  assert.deepEqual(await client.enqueueText(input), native);
  assert.equal(scheduledTextOutboxStatus(native, thread), "confirmed");
  assert.equal(scheduledTextOutboxStatus({ ...native, scheduledMessageId:"-73" }, thread), "confirmed");
  assert.equal(scheduledTextOutboxStatus(initial, thread), null);
  assert.equal(scheduledTextOutboxStatus({ ...initial, state:"failed", outcomeUnknown:true }, thread), "unconfirmed");
  for (const wrong of [
    terminal,
    { ...terminal, scheduledMessageId:"local:73" },
    { ...terminal, scheduledMessageId:"" },
    { ...terminal, scheduledMessageId:"\ud800" },
    { ...terminal, scheduledMessageId:"ё".repeat(129) },
    { ...terminal, scheduledMessageId:73 },
    { ...native, outcomeUnknown:true },
    { ...native, state:"queued" },
  ]) {
    actual = wrong;
    await assert.rejects(() => client.enqueueText(input), error => {
      const failure = error as { outcomeUnknown: boolean; retrySafe: boolean };
      return failure.outcomeUnknown === true && failure.retrySafe === false;
    });
    assert.equal(scheduledTextOutboxStatus(wrong as OutboxItem, thread), "unconfirmed");
  }
  assert.equal(scheduledTextOutboxStatus(native, { ...thread, topicId:"other-topic" }), "unconfirmed");
  assert.equal(scheduledTextOutboxStatus(native, { ...thread, topicId:null }), "confirmed");
});

test("a lost scheduled admission keeps exact draft/reply and blocks immediate, silent and scheduled replay", async () => {
  const time = scheduleAt(), entry = new DraftEntry();
  entry.update(edit);
  const reviewed = captureScheduledDraft(entry);
  let sent = 0;
  const client = createClient(async request => {
    ++sent;
    assert.deepEqual(request, { method:"enqueueText", params:{ thread, text:edit.text, entities:edit.entities, replyTo, scheduleAt:time } });
    throw new Error("transport lost");
  }, subscribe);
  await sendScheduledDraft(entry, client, thread, reviewed, time);
  assert.deepEqual(captureScheduledDraft(entry), reviewed);
  assert.deepEqual(entry.snapshot().scheduleStatus, { phase:"unknown", scheduleAt:time });
  await sendScheduledDraft(entry, client, thread, reviewed, time);
  await sendDraft(entry, client, thread, async () => {}, true);
  await sendDraft(entry, client, thread, async () => {}, false, "silent");
  await assert.rejects(() => changeOutbox(entry, client, { ...receipt(time), state:"failed" }, "retry", true));
  assert.equal(sent, 1);
});

test("a definitive rejection preserves the draft and an original late receipt cannot clear a newer draft", async () => {
  const time = scheduleAt(), entry = new DraftEntry();
  entry.update(edit);
  const rejected = createClient(async () => ({ ok:false, error:{code:"unsupported"} }), subscribe);
  const reviewed = captureScheduledDraft(entry);
  await sendScheduledDraft(entry, rejected, thread, reviewed, time);
  assert.deepEqual(captureScheduledDraft(entry), reviewed);
  assert.equal(entry.snapshot().scheduleStatus, null);
  let release!: () => void;
  const held = new Promise<void>(resolve => { release = resolve; });
  const accepted = createClient(async () => { await held; return { ok:true, value:receipt(time) }; }, subscribe);
  const pending = sendScheduledDraft(entry, accepted, thread, reviewed, time);
  assert.equal(entry.snapshot().scheduleStatus?.phase, "pending");
  entry.update({ text:"Newer draft" });
  release();
  await pending;
  assert.equal(entry.snapshot().text, "Newer draft");
  assert.deepEqual(entry.snapshot().scheduleStatus, { phase:"accepted", scheduleAt:time });
});

test("a draft read already in flight cannot replace the original during an unknown scheduled admission", async () => {
  const time = scheduleAt();
  let release!: () => void, reads = 0;
  const held = new Promise<void>(resolve => { release = resolve; });
  const client = createClient(async request => {
    if (request.method === "enqueueText") throw new Error("transport lost");
    if (request.method !== "getComposerDraft") throw new Error("unexpected operation");
    const first = ++reads === 1;
    if (!first) await held;
    return { ok:true, value:{ thread, revision:(first ? "a" : "b").repeat(64), replyMessageId:replyTo.messageId,
      ...edit, text:first ? edit.text : "Late draft read" } };
  }, subscribe);
  const entry = new DraftEntry(client, thread);
  await entry.refresh();
  const reviewed = captureScheduledDraft(entry);
  const refresh = entry.refresh();
  await sendScheduledDraft(entry, client, thread, reviewed, time);
  release();
  await refresh;
  assert.deepEqual(captureScheduledDraft(entry), reviewed);
  assert.equal(entry.snapshot().scheduleStatus?.phase, "unknown");
});
