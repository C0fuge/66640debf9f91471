import assert from "node:assert/strict";
import test from "node:test";
import type { CoreOperations, CoreRequest, OutboxItem } from "../src/core";
import { createClient } from "../src/core/adapters/client";
import { DraftEntry, sendDraft } from "../src/components/composer/drafts";

const thread = { accountId: "owner", chatId: "chat", topicId: "topic" };
const accepted: OutboxItem = {
  thread, id: "request", kind: "sendText", state: "queued", outcomeUnknown: false, echoRowKey: null,
  nextAttemptAt: null, doneBytes: null, totalBytes: null,
};
const reply = { messageId: "40", rowKey: "1", ownerContext: { accountId: "owner", sessionId: "a".repeat(32), contextToken: "b".repeat(32) } };
const input = { thread, text: "Original text", entities: [{ type: "bold", offset: 0, length: 8 }], replyTo: reply };
const off = async () => () => {};

test("an explicit silent reply preserves original intent and leaves the next normal request unchanged", async () => {
  const calls: CoreRequest[] = [];
  const client = createClient(async request => { calls.push(request); return { ok: true, value: accepted }; }, off);
  const draft = new DraftEntry();
  draft.update({ text: input.text, entities: input.entities, reply: { ...reply, preview: "Original message" } });
  await sendDraft(draft, client, thread, async () => assert.fail("unexpected recovery"), false, "silent");
  assert.deepEqual(calls[0], { method: "enqueueText", params: { ...input, silent: true } });
  assert.equal(draft.snapshot().text, "");
  assert.equal(draft.snapshot().reply, null);
  draft.update({ text: "Next normal message" });
  await sendDraft(draft, client, thread, async () => assert.fail("unexpected recovery"));
  assert.deepEqual(calls[1], { method: "enqueueText", params: { thread, text: "Next normal message" } });
});

test("a lost silent admission keeps the original reply and text and blocks either retry mode", async () => {
  const calls: CoreRequest[] = [];
  const client = createClient(async request => { calls.push(request); throw Error("synthetic transport loss"); }, off);
  const draft = new DraftEntry();
  draft.update({ text: input.text, entities: input.entities, reply: { ...reply, preview: "Original message" } });
  await sendDraft(draft, client, thread, async () => { draft.update({ uncertain: "review" }); }, false, "silent");
  assert.equal(draft.snapshot().uncertainSilent, true);
  assert.equal(draft.snapshot().text, input.text);
  assert.deepEqual(draft.snapshot().entities, input.entities);
  assert.equal(draft.snapshot().reply?.messageId, reply.messageId);
  await sendDraft(draft, client, thread, async () => assert.fail("must not retry silently"), true, "silent");
  await sendDraft(draft, client, thread, async () => assert.fail("must not retry with sound"), true);
  assert.deepEqual(calls, [{ method: "enqueueText", params: { ...input, silent: true } }]);
});

test("a definite unsupported result is one refusal and malformed explicit flags are rejected locally", async () => {
  const calls: CoreRequest[] = [];
  const client = createClient(async request => { calls.push(request); return { ok: false, error: { code: "unsupported" } }; }, off);
  const draft = new DraftEntry();
  draft.update({ text: input.text, entities: input.entities, reply: { ...reply, preview: "Original message" } });
  await sendDraft(draft, client, thread, async () => assert.fail("definite refusal"), false, "silent");
  assert.equal(draft.snapshot().uncertain, null);
  assert.equal(draft.snapshot().text, input.text);
  assert.deepEqual(calls, [{ method: "enqueueText", params: { ...input, silent: true } }]);
  for (const silent of [false, null, undefined, "true"]) {
    const malformed = { ...input, silent } as Parameters<CoreOperations["enqueueText"]>[0];
    await assert.rejects(client.enqueueText(malformed), { code: "invalid_request" });
  }
  assert.equal(calls.length, 1);
});

test("a quiet acceptance never clears a newer edit in the original conversation", async () => {
  const draft = new DraftEntry();
  draft.update({ text: "First" });
  let accept!: (item: OutboxItem) => void;
  const client = createClient(async () => ({
    ok: true, value: await new Promise<OutboxItem>(resolve => { accept = resolve; }),
  }), off);
  const sending = sendDraft(draft, client, thread, async () => assert.fail("valid receipt"), false, "silent");
  draft.update({ text: "Newer edit" });
  accept(accepted);
  await sending;
  assert.equal(draft.snapshot().text, "Newer edit");
});
