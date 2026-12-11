import assert from "node:assert/strict";
import test from "node:test";
import { createClient } from "../src/core/adapters/client";
import { validServiceAction, legacyServiceAction } from "../src/core/serviceActions";
import { serviceText } from "../src/components/thread/serviceText";
import { groupHistoryRows } from "../src/components/thread/history";
import type { CoreRequest, Message } from "../src/core";
import { translate, type MessageKey, type MessageParams } from "../src/i18n";

const en = (key: MessageKey, params?: MessageParams) => translate("en", key, params);
const ru = (key: MessageKey, params?: MessageParams) => translate("ru", key, params);
const thread = { accountId: "owner", chatId: "group", topicId: null };
const selection = { messageId: "80", rowKey: "2", ownerContext: { accountId: "owner", sessionId: "a".repeat(32), contextToken: "b".repeat(32) } };

test("service actions have a closed bounded shape and never advertise preview pin navigation", () => {
  assert.equal(validServiceAction({ kind: "joined", actorName: "Ada", memberChange: "added" }), true);
  assert.equal(validServiceAction({ kind: "pinned", pinTargetMessageId: "51" }), true);
  assert.equal(validServiceAction({ kind: "pinned", pinTargetMessageId: "51" }, true), false);
  assert.equal(validServiceAction({ kind: "call", fromSelf: true, video: true, durationSeconds: 148 }), true);
  for (const value of [
    { kind: "unrecognized" }, { kind: "joined", memberChange: "removed" }, { kind: "joined", title: "Not a title change" },
    { kind: "call", video: false }, { kind: "call", durationSeconds: -1 }, { kind: "call", durationSeconds: 86401 },
    { kind: "other", extra: {} }, { kind: "other", actorName: "Ada", fromSelf: true },
    { kind: "created", actorName: "x".repeat(257) }, { kind: "pinned", pinTargetMessageId: "local:53" },
  ]) assert.equal(validServiceAction(value), false);
});

test("timeline and legacy previews use localized labels and display only observed names and titles", () => {
  assert.equal(serviceText({ kind: "joined", actorName: "Ada" }, en), "Ada joined the group");
  assert.equal(serviceText({ kind: "left", actorName: "Ada", memberChange: "removed" }, en), "Ada removed a member");
  assert.equal(serviceText({ kind: "call", missed: true, video: true, durationSeconds: 148 }, en), "Missed video call (02:28)");
  assert.equal(serviceText({ kind: "call", fromSelf: true }, ru), "Исходящий звонок");
  assert.equal(serviceText({ kind: "call" }, en, "Ada", "in"), "Incoming call");
  assert.equal(serviceText({ kind: "pinned", fromSelf: true }, ru), "Вы закрепили сообщение");
  assert.equal(serviceText({ kind: "created", title: "<Fixture>" }, en), "Someone created the group «<Fixture>»");
  assert.equal(serviceText({ kind: "topic_edited", actorName: "Ada", title: "New topic" }, en), "Ada edited the topic «New topic»");
  assert.equal(serviceText(legacyServiceAction("action:call", "Ada")!, en), "Call");
  assert.equal(serviceText(legacyServiceAction("action:title_changed", "Ada")!, ru), "Ada изменил(а) название группы");
  assert.equal(serviceText(legacyServiceAction("action:unknown_future_kind", null)!, en), "Service message");
});

test("actual service pin adapter accepts only the original row selection and generation", async () => {
  const calls: CoreRequest[] = [];
  let value: unknown = { target: "52", historyGeneration: "41:7", items: [] };
  const client = createClient(async request => { calls.push(request); return { ok: true, value }; }, async () => () => {});
  const params = { thread, selection, historyGeneration: "41:7", targetMessageId: "52", limit: 50 };
  await client.openServicePin!(params);
  assert.deepEqual(calls, [{ method: "openServicePin", params }]);
  await assert.rejects(client.openServicePin!({ ...params, historyGeneration: "stale" }), { code: "invalid_request" });
  await assert.rejects(client.openServicePin!({ ...params, selection: { ...selection, ownerContext: { ...selection.ownerContext, accountId: "other" } } }), { code: "invalid_request" });
  await assert.rejects(client.openServicePin!({ ...params, targetMessageId: "local:53" }), { code: "invalid_request" });
  assert.equal(calls.length, 1);
  value = { target: "other", historyGeneration: "41:7", items: [] };
  await assert.rejects(client.openServicePin!(params), { code: "unavailable" });
  value = { target: "52", historyGeneration: "41:8", items: [] };
  await assert.rejects(client.openServicePin!(params), { code: "conflict" });
  value = { items: [{ kind: "message", message: { serviceAction: { kind: "call", title: "wrong union" } } }] };
  await assert.rejects(client.history({ thread, window: { kind: "latest" }, limit: 50 }), { code: "unavailable" });
});

test("an isolated service row never groups with neighboring album messages", () => {
  const msg: Message = { messageId: "51", rowKey: "1", topicId: null, direction: "in", senderName: "Ada",
    sentAt: "0", replyTo: null, text: null, entities: [], mediaKind: "photo", groupedId: "album",
    edited: false, deleted: false, delivery: null };
  const rows = [
    msg, { ...msg, rowKey: "2", serviceAction: { kind: "pinned" } as const }, { ...msg, rowKey: "3" },
  ].map(message => ({ item: { kind: "message" as const, message }, day: null }));
  assert.deepEqual(groupHistoryRows(rows).map(group => group.length), [1, 1, 1]);
});
