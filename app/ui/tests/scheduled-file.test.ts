import assert from "node:assert/strict";
import { test } from "node:test";
import type { CoreClient, CoreOperations, CoreRequest, FileStage, Inventory, OutboxItem } from "../src/core";
import { createBrowserClient } from "../src/core/adapters/browser";
import { createNativeClient } from "../src/core/adapters/native";
import { scheduledOutboxStatus } from "../src/core/textSchedule";
import { changeOutbox, DraftEntry } from "../src/components/composer/drafts";
import { changeFile, exactReplySelection, fileAccess, fileAction, fileDraft, fileScheduleReply, invalidatesFileScheduleReview,
  learnFilePage, rememberFileDraft } from "../src/components/composer/fileIngress";

const thread = { accountId: "owner", chatId: "chat", topicId: "topic" };
const sessionId = "1".repeat(32), stageId = "2".repeat(32), outboxId = "3".repeat(32);
const validTime = () => String(Math.ceil(Date.now() / 1000) * 1000 + 3_600_000);
const ready: FileStage = { thread, sessionId, stageId, requestKey: "original-request", name: "file.png", format: "png", bytes: "12",
  copiedBytes: "12", state: "ready", outboxRow: null, outboxId: null, error: null };
const verifying: FileStage = { ...ready, state: "verifying" };
const settled: FileStage = { ...ready, state: "enqueued", outboxId, outboxRow: "present" };
const draft = { caption: "  Caption 😀 ", asFile: true, spoiler: true };
const plan = () => ({ ...draft, scheduleAt: validTime() });
const admissionUnknown = { code: "unavailable", outcomeUnknown: true, retrySafe: false };
const replyTo = { messageId: "123", rowKey: "9", ownerContext: { accountId: thread.accountId, sessionId, contextToken: "a".repeat(32) } };

test("the prepared-file scheduling control needs Telegram 1.19 or newer with stable App negotiation and exact flags", () => {
  const inventory: Inventory = { accounts: [{ accountId: thread.accountId, pluginId: "telegram", label: null,
    enabled: true, phase: "running", state: "connected", reconnecting: false }], plugins: [{ pluginId: "telegram", name: "Telegram",
    phase: "running", brandColor: null, authMethods: [], settingsSchema: null, negotiatedApi: { major: 1, minor: 19 },
    capabilities: { "send.file": true, "send.schedule": true, "send.schedule_file": true } }],
  composerAccess: { chooseFile: true, scheduleFile: true }, mediaAccess: { saveCopy: false } };
  assert.equal(fileAccess(inventory, thread).schedule, true);
  assert.equal(fileAccess(inventory, thread).scheduleFileReply, false);
  inventory.composerAccess.scheduleFileReply = true;
  assert.equal(fileAccess(inventory, thread).scheduleFileReply, true);
  // The App withholds scheduleFile for prerelease negotiations. The projection retains only the major and minor.
  for (const change of [(value: Inventory) => { delete value.composerAccess.scheduleFile; },
    (value: Inventory) => { value.plugins[0].capabilities!["send.schedule_file"] = {}; },
    (value: Inventory) => { delete value.plugins[0].capabilities!["send.schedule"]; },
    (value: Inventory) => { value.plugins[0].negotiatedApi!.minor = 18; },
    (value: Inventory) => { value.plugins[0].negotiatedApi!.minor = 19.5; },
    (value: Inventory) => { value.accounts[0].pluginId = value.plugins[0].pluginId = "max"; },
    (value: Inventory) => { value.accounts[0].reconnecting = true; }]) {
    const updated = structuredClone(inventory);
    change(updated);
    assert.equal(fileAccess(updated, thread).schedule, false);
    assert.equal(fileAccess(updated, thread).scheduleFileReply, false);
  }
  inventory.plugins[0].negotiatedApi!.minor = 20;
  assert.equal(fileAccess(inventory, thread).schedule, true);
  delete inventory.composerAccess.scheduleFile;
  assert.equal(fileAccess(inventory, thread).schedule, false);
});

test("account lifecycle changes and exact chat invalidations close the file schedule review", () => {
  assert.equal(invalidatesFileScheduleReview({ kind: "account", accountId: thread.accountId }, thread), true);
  assert.equal(invalidatesFileScheduleReview({ kind: "accountActivityReset", accountId: thread.accountId }, thread), true);
  assert.equal(invalidatesFileScheduleReview({ kind: "account", accountId: "another" }, thread), false);
  assert.equal(invalidatesFileScheduleReview({ kind: "composerDraft", ...thread }, thread), true);
  assert.equal(invalidatesFileScheduleReview({ kind: "composerDraft", ...thread, topicId: null }, thread), false);
  for (const kind of ["chatInvalidated", "topics", "historyClear"] as const) {
    assert.equal(invalidatesFileScheduleReview({ kind, accountId: thread.accountId, chatId: thread.chatId }, thread), true);
    assert.equal(invalidatesFileScheduleReview({ kind, accountId: "another", chatId: thread.chatId }, thread), false);
    assert.equal(invalidatesFileScheduleReview({ kind, accountId: thread.accountId, chatId: "another" }, thread), false);
  }
});

test("only the exact resolved current reply can be previewed, and a draft read cannot turn it into a no-reply send", async () => {
  const reply = { ...replyTo, preview: "Original reply" };
  const current = { reply, replyMessageId: reply.messageId, pending: false };
  assert.deepEqual(exactReplySelection(reply), replyTo);
  assert.deepEqual(fileScheduleReply(current, thread, true), reply);
  assert.equal(fileScheduleReply(current, thread, false), undefined);
  assert.equal(fileScheduleReply({ ...current, reply: null }, thread, true), undefined);
  assert.equal(fileScheduleReply({ ...current, replyMessageId: "124" }, thread, true), undefined);
  assert.equal(fileScheduleReply(current, { ...thread, accountId: "foreign" }, true), undefined);
  assert.equal(fileScheduleReply({ reply: null, replyMessageId: null, pending: false }, thread, false), null);

  let release!: (value: Awaited<ReturnType<CoreOperations["getComposerDraft"]>>) => void;
  const client = { getComposerDraft: () => new Promise(resolve => { release = resolve; }), saveComposerDraft: async () => {} } as unknown as CoreClient;
  const entry = new DraftEntry(client, thread);
  entry.update({ reply });
  const read = entry.refresh();
  assert.equal(fileScheduleReply(entry.fileScheduleReplySource(), thread, true), undefined);
  release({ thread, revision: "a".repeat(64), text: "", entities: [], replyMessageId: null, reply: null });
  await read;
  assert.equal(fileScheduleReply(entry.fileScheduleReplySource(), thread, true), null);

  const failing = new DraftEntry({ ...client, getComposerDraft: async () => { throw { code: "unavailable" }; } }, thread);
  failing.update({ reply });
  await failing.refresh();
  assert.equal(fileScheduleReply(failing.fileScheduleReplySource(), thread, true), undefined);
});

test("native and browser adapters send a closed request with the original prepared stage and concrete time", async () => {
  const input = { thread, sessionId, stageId, ...plan() };
  for (const transport of ["native", "browser"]) {
    const requests: CoreRequest[] = [];
    let reply: unknown = { ok: true, value: verifying };
    const exchange = (request: CoreRequest) => { requests.push(request); return reply; };
    const socket = {
      protocol: "ch-core-v1", onopen: null as (() => void) | null,
      onmessage: null as ((event: { data: string }) => void) | null, close() {},
      send(data: string) {
        const frame = JSON.parse(data);
        const result = frame.token ? { ready: true } : { id: frame.id, reply: exchange(frame.request) };
        socket.onmessage?.({ data: JSON.stringify(result) });
      },
    };
    const client = transport === "native" ? createNativeClient(async (command, args) => {
      assert.equal(command, "core_request");
      return exchange(JSON.parse(String(args.raw)));
    }) : createBrowserClient("synthetic", () => socket as unknown as WebSocket);
    let stop: (() => void) | undefined;
    if (transport === "browser") {
      const subscribed = client.subscribe(() => {});
      socket.onopen?.();
      stop = await subscribed;
    }
    assert.deepEqual(await client.enqueueFile(input), verifying);
    assert.deepEqual(await client.enqueueFile({ ...input, replyTo }), verifying);
    assert.deepEqual(requests, [{ method: "enqueueFile", params: input }, { method: "enqueueFile", params: { ...input, replyTo } }]);

    for (const invalid of [{ thread, sessionId, stageId, ...draft, replyTo },
      { ...input, scheduleAt: "0" }, { ...input, scheduleAt: `0${input.scheduleAt}` },
      { ...input, scheduleAt: Number(input.scheduleAt) }, { ...input, scheduleAt: String(Number(input.scheduleAt) + 1) },
      { ...input, scheduleAt: "2147483646000" }, { ...input, silent: true }, { ...input, replyTo: null },
      { ...input, replyTo: undefined }, { ...input, replyTo: { ...replyTo, quote: "extra" } },
      { ...input, replyTo: { ...replyTo, ownerContext: { ...replyTo.ownerContext, accountId: "foreign" } } },
      { ...input, stageIds: [stageId] }, { ...input, stageId: "bad" }, { ...input, asFile: null }]) {
      await assert.rejects(client.enqueueFile(invalid as Parameters<CoreOperations["enqueueFile"]>[0]), { code: "invalid_request", retrySafe: false });
    }
    assert.equal(requests.length, 2);
    for (const malformed of [ready, { ...verifying, thread: { ...thread, topicId: null } },
      { ...verifying, voice: true }, { ...verifying, videoNote: true }, { ...verifying, sessionId: outboxId },
      { ...verifying, outboxId }, { ...settled, outboxId: null }]) {
      reply = { ok: true, value: malformed };
      await assert.rejects(client.enqueueFile(input), admissionUnknown);
    }
    stop?.();
  }
});

test("a scheduled stage sends its reviewed reply exactly once without broadening the immediate path", async () => {
  const input = { ...plan(), replyTo };
  const requests: Parameters<CoreClient["enqueueFile"]>[0][] = [];
  const client = { enqueueFile: async (request: Parameters<CoreClient["enqueueFile"]>[0]) => { requests.push(request); return verifying; } } as unknown as CoreClient;
  await assert.rejects(changeFile(client, ready, "send", { ...draft, replyTo }), { code: "invalid_request" });
  await assert.rejects(changeFile(client, ready, "send", { ...input, replyTo: undefined }), { code: "invalid_request" });
  assert.deepEqual(requests, []);
  assert.deepEqual(await changeFile(client, ready, "send", input), verifying);
  await assert.rejects(changeFile(client, ready, "send", { ...input, replyTo: { ...replyTo, messageId: "124" } }), { code: "conflict" });
  await assert.rejects(changeFile(client, ready, "send", draft), { code: "conflict" });
  assert.deepEqual(requests, [{ thread, sessionId, stageId, ...input }]);
});

test("unknown scheduled file admission preserves review data and cannot become an immediate send", async () => {
  const input = plan();
  let count = 0;
  const client = { enqueueFile: async () => { count += 1; throw admissionUnknown; } } as unknown as CoreClient;
  rememberFileDraft(client, ready, draft);
  await assert.rejects(changeFile(client, ready, "send", input), admissionUnknown);
  for (const stage of [ready, verifying, ready]) {
    learnFilePage(client, { sessionId, items: [stage], nextCursor: null, remainingRequestKeys: 1 });
    assert.equal(fileAction(client, stage)?.scheduleAt, input.scheduleAt);
    await assert.rejects(changeFile(client, stage, "send", draft), { code: "conflict" });
  }
  await assert.rejects(changeFile(client, ready, "send", input), { code: "conflict" });
  await assert.rejects(changeFile(client, ready, "cancel"), { code: "conflict" });
  assert.equal(count, 1);
  assert.deepEqual(fileDraft(client, ready), draft);
  learnFilePage(client, { sessionId, items: [settled], nextCursor: null, remainingRequestKeys: 1 });
  assert.equal(fileAction(client, settled), undefined);
  await assert.rejects(changeFile(client, settled, "send", input), { code: "invalid_request" });
});

test("the prepared attachment gate rejects recordings and keeps the original stage through verification", async () => {
  const intent = plan();
  let count = 0;
  const client = { enqueueFile: async () => { count += 1; return verifying; } } as unknown as CoreClient;
  for (const stage of [{ ...ready, voice: true as const }, { ...ready, videoNote: true as const }]) {
    await assert.rejects(changeFile(client, stage, "send", intent), { code: "invalid_request" });
  }
  assert.equal(count, 0);
  assert.deepEqual(await changeFile(client, ready, "send", intent), verifying);
  learnFilePage(client, { sessionId, items: [verifying], nextCursor: null, remainingRequestKeys: 1 });
  assert.equal(fileAction(client, ready)?.scheduleAt, intent.scheduleAt);
  await assert.rejects(changeFile(client, ready, "send", intent), { code: "conflict" });
  learnFilePage(client, { sessionId, items: [settled], nextCursor: null, remainingRequestKeys: 1 });
  assert.equal(fileAction(client, settled), undefined);
  assert.equal(count, 1);
});

test("only a matching scheduled outbox row with a Telegram queue ID can show confirmed scheduling", () => {
  const queued: OutboxItem = { thread, id: outboxId, kind: "sendFile", state: "queued", scheduleAt: validTime(),
    doneBytes: null, totalBytes: null, echoRowKey: null, nextAttemptAt: null, outcomeUnknown: false };
  const sent = { ...queued, state: "sent" as const, scheduledMessageId: "123" };
  assert.equal(scheduledOutboxStatus(queued, thread), null);
  assert.equal(scheduledOutboxStatus({ ...queued, state: "sending", doneBytes: "7", totalBytes: "12" }, thread), null);
  assert.equal(scheduledOutboxStatus(sent, thread), "confirmed");
  assert.equal(scheduledOutboxStatus(sent, { ...thread, topicId: "other" }), "unconfirmed");
  for (const malformed of [{ ...sent, echoRowKey: "1" }, { ...sent, scheduledMessageId: undefined }, { ...sent, scheduledMessageId: "0" },
    { ...sent, scheduledMessageId: "2147483648" }, { ...sent, scheduledMessageId: "local:123" }, { ...sent, scheduleAt: null },
    { ...sent, messageId: "ordinary" }, { ...queued, scheduledMessageId: "123" },
    { ...queued, state: "failed", outcomeUnknown: true }]) {
    assert.equal(scheduledOutboxStatus(malformed as OutboxItem, thread), "unconfirmed");
  }
});

test("generic Outbox cancel does not dispatch for queued or sending scheduled files", async () => {
  const file: OutboxItem = { thread, id: outboxId, kind: "sendFile", state: "queued", scheduleAt: validTime(),
    doneBytes: null, totalBytes: null, echoRowKey: null, nextAttemptAt: null, outcomeUnknown: false };
  const calls: Parameters<CoreClient["cancelOutbox"]>[0][] = [];
  const client = { cancelOutbox: async (target: Parameters<CoreClient["cancelOutbox"]>[0]) => { calls.push(target); } } as unknown as CoreClient;
  for (const item of [file, { ...file, state: "sending" as const }, { ...file, scheduleAt: undefined, scheduledMessageId: "123" }]) {
    await assert.rejects(changeOutbox(new DraftEntry(), client, item, "cancel", false), { code: "unsupported" });
  }
  assert.deepEqual(calls, []);
  const { scheduleAt, ...ordinary } = file;
  await changeOutbox(new DraftEntry(), client, ordinary, "cancel", false);
  await changeOutbox(new DraftEntry(), client, { ...file, kind: "sendText" }, "cancel", false);
  assert.deepEqual(calls, [{ thread, id: outboxId }, { thread, id: outboxId }]);
});
