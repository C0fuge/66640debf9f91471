import assert from "node:assert/strict";
import { test } from "node:test";
import type { CoreClient, CoreOperations, CoreRequest, FileStage, Inventory, StagedAlbumReceipt } from "../src/core";
import { createNativeClient } from "../src/core/adapters/native";
import { changeFile, fileAccess, fileAction, learnFilePage, scheduleStagedAlbum } from "../src/components/composer/fileIngress";
import type { ScheduledAlbumRequest } from "../src/core/fileImport";

const thread = { accountId: "owner", chatId: "chat", topicId: "42" };
const sessionId = "a".repeat(32);
const stageIds = ["c".repeat(32), "b".repeat(32)];
const stages = stageIds.map((stageId, index): FileStage => ({ thread, sessionId, stageId, requestKey: null, name: `image-${index}.png`,
  state: "ready", bytes: "12", copiedBytes: "12", format: "png", outboxId: null, outboxRow: null, error: null }));
const replyTo = { messageId: "123", rowKey: "1", ownerContext: { accountId: thread.accountId, sessionId, contextToken: "d".repeat(32) } };
const album = { thread, sessionId, stageIds, caption: "  Caption 😀 ", replyTo };
const plan = (): ScheduledAlbumRequest => ({ ...album, scheduleAt: String(Math.ceil(Date.now() / 1000) * 1000 + 3_600_000) });
const receipt = ({ scheduleAt }: ScheduledAlbumRequest) => ({ status: "scheduled" as const, scheduleAt, scheduledMessageIds: ["602", "601"] });
const read = (items: FileStage[]) => ({ sessionId, items, nextCursor: null, remainingRequestKeys: 1 });

test("schedule album needs stable Telegram 1.20 or newer, grouped support and App opt-in", () => {
  const inventory: Inventory = { accounts: [{ accountId: thread.accountId, pluginId: "telegram", label: null,
    enabled: true, phase: "running", state: "connected", reconnecting: false }], plugins: [{ pluginId: "telegram", name: "Telegram",
    phase: "running", brandColor: null, authMethods: [], settingsSchema: null, negotiatedApi: { major: 1, minor: 20 },
    capabilities: { "send.file": true, "send.schedule": true, "send.schedule_album": true, "send.album": { layout: "grouped_messages", max: 10 } } }],
  composerAccess: { chooseFile: true, scheduleAlbum: true }, mediaAccess: { saveCopy: false } };
  assert.equal(fileAccess(inventory, thread).scheduleAlbum, true);
  for (const change of [(value: Inventory) => { delete value.composerAccess.scheduleAlbum; },
    (value: Inventory) => { delete value.plugins[0].capabilities!["send.schedule"]; },
    (value: Inventory) => { value.plugins[0].capabilities!["send.schedule_album"] = {}; },
    (value: Inventory) => { value.plugins[0].capabilities!["send.album"] = { layout: "single_message", max: 10 }; },
    (value: Inventory) => { value.plugins[0].negotiatedApi!.minor = 19; },
    (value: Inventory) => { value.plugins[0].negotiatedApi!.minor = 20.5; },
    (value: Inventory) => { value.plugins[0].pluginId = value.accounts[0].pluginId = "max"; },
    (value: Inventory) => { value.accounts[0].reconnecting = true; }]) {
    const changed = structuredClone(inventory);
    change(changed);
    assert.equal(fileAccess(changed, thread).scheduleAlbum, false);
  }
  inventory.plugins[0].negotiatedApi!.minor = 21;
  assert.equal(fileAccess(inventory, thread).scheduleAlbum, true);
});

test("the wire keeps ordinary receipts and requires the exact time, count and ordered IDs for a scheduled album", async () => {
  const input = plan();
  const scheduled = receipt(input);
  const ordinary = { status: "sent", messageId: "ordinary-album-id" };
  const requests: CoreRequest[] = [];
  let wire: unknown = { ok: true, value: ordinary };
  const client = createNativeClient(async (command, args) => {
    assert.equal(command, "core_request");
    requests.push(JSON.parse(String(args.raw)));
    return wire;
  });
  const send = client.sendStagedAlbum!;
  assert.deepEqual(await send({ ...album, silent: true }), ordinary);
  wire = { ok: true, value: scheduled };
  assert.deepEqual(await send(input), scheduled);
  assert.deepEqual(requests, [{ method: "sendStagedAlbum", params: { ...album, silent: true } }, { method: "sendStagedAlbum", params: input }]);

  for (const invalid of [{ ...input, silent: true }, { ...input, scheduleAt: "0" }, { ...input, scheduleAt: undefined },
    { ...input, scheduleAt: Number(input.scheduleAt) }, { ...input, scheduleAt: String(Number(input.scheduleAt) + 1) },
    { ...input, stageIds: [stageIds[0], stageIds[0]] }, { ...input, stageIds: [stageIds[0]] },
    { ...input, stageIds: [stageIds[0], "bad"] }, { ...input, stageIds: new Array(2) },
    { ...input, replyTo: null }, { ...input, replyTo: { ...replyTo, quote: "extra" } },
    { ...input, replyTo: { ...replyTo, ownerContext: { ...replyTo.ownerContext, accountId: "foreign" } } }]) {
    await assert.rejects(send(invalid as Parameters<CoreOperations["sendStagedAlbum"]>[0]), { code: "invalid_request", retrySafe: false });
  }
  assert.equal(requests.length, 2);
  await assert.rejects(send(album), { code: "unavailable", outcomeUnknown: true, retrySafe: false });
  for (const wrong of [ordinary, { ...scheduled, messageId: "ordinary-id" }, { ...scheduled, scheduleAt: String(Number(input.scheduleAt) + 1000) },
    { ...scheduled, scheduledMessageIds: ["601"] }, { ...scheduled, scheduledMessageIds: ["601", "601"] },
    { ...scheduled, scheduledMessageIds: ["601", "2147483648"] }, { ...scheduled, scheduledMessageIds: ["601", "0602"] },
    { ...scheduled, scheduledMessageIds: ["601", "local:602"] }]) {
    wire = { ok: true, value: wrong };
    await assert.rejects(send(input), { code: "unavailable", outcomeUnknown: true, retrySafe: false });
  }
});

test("lost album scheduling locks every original stage through stale ready and pending reads", async () => {
  const input = plan();
  let calls = 0;
  const client = { sendStagedAlbum: async () => { calls += 1; throw new Error("lost transport"); } } as unknown as CoreClient;
  await assert.rejects(scheduleStagedAlbum(client, [stages[1], stages[0]], input), { code: "invalid_request" });
  await assert.rejects(scheduleStagedAlbum(client, [{ ...stages[0], videoNote: true }, stages[1]], input), { code: "invalid_request" });
  await assert.rejects(scheduleStagedAlbum(client, stages, input), { outcomeUnknown: true });
  learnFilePage(client, read(stages.map(stage => ({ ...stage, state: "albumSending" }))));
  learnFilePage(client, read(stages));
  for (const stage of stages) {
    assert.equal(fileAction(client, stage)?.scheduleAt, input.scheduleAt);
    await assert.rejects(changeFile(client, stage, "send"), { code: "conflict" });
    await assert.rejects(changeFile(client, stage, "cancel"), { code: "conflict" });
  }
  await assert.rejects(scheduleStagedAlbum(client, stages, input), { code: "conflict" });
  const unknown = stages.map((stage): FileStage => ({ ...stage, state: "albumUnknown" }));
  learnFilePage(client, read(unknown));
  await assert.rejects(scheduleStagedAlbum(client, unknown, input), { code: "invalid_request" });
  assert.equal(calls, 1);
});

test("a matching album receipt stays bound to its exact attempt and a definite refusal releases the stages", async () => {
  const input = plan();
  const client = { sendStagedAlbum: async () => { throw { code: "unsupported" }; } } as unknown as CoreClient;
  await assert.rejects(scheduleStagedAlbum(client, stages, input), { code: "unsupported" });
  assert.equal(fileAction(client, stages[0]), undefined);
  let finish!: (value: StagedAlbumReceipt) => void;
  client.sendStagedAlbum = () => new Promise(resolve => { finish = resolve; });
  const pending = scheduleStagedAlbum(client, stages, input);
  await assert.rejects(scheduleStagedAlbum(client, stages, input), { code: "conflict" });
  for (const stage of stages) assert.equal(fileAction(client, stage)?.pending, true);
  const known = receipt(input);
  finish(known);
  assert.deepEqual(await pending, known);
  for (const stage of stages) assert.equal(fileAction(client, stage)?.acknowledged, true);
  learnFilePage(client, read(stages.map(stage => ({ ...stage, state: "cancelled" }))));
  for (const stage of stages) assert.equal(fileAction(client, stage), undefined);
});
