import assert from "node:assert/strict";
import test from "node:test";
import type { CoreClient, ScheduledMessagesView, ScheduledRow, ThreadKey } from "../src/core";
import { ScheduledMessages, localScheduledTime, parseScheduledTime, scheduledMessagesFor, scheduledText, validScheduledView, whenOnlineScheduledTime } from "../src/components/thread/scheduledMessages";
import { validSchedulePlan } from "../src/core/textSchedule";
import { createNativeClient } from "../src/core/adapters/native";
import { draftFor } from "../src/components/composer/drafts";
const thread: ThreadKey = { accountId: "fixture", chatId: "-100123", topicId: "2" };
const row = (): ScheduledRow => ({ scheduledId: "27", scheduledAt: String(Math.floor(Date.now() / 1000) * 1000 + 3600000), text: "Literal <scheduled> 😀", mediaKind: null, unsupportedReason: null, canManage: true });
const view = (): ScheduledMessagesView => ({ thread, items: [row()], coverage: "complete", actionContext: "original-proof" });
const core = (methods: Partial<CoreClient>) => methods as CoreClient;
const current = () => true;
async function selected(manager: ScheduledMessages) { await manager.refresh(current); manager.select("27"); }

test("complete exact queue shapes reject overflow, duplicates, foreign origins, extra keys and invented writable nulls", () => {
  const page = view(); assert.equal(validScheduledView(page, thread), true);
  assert.equal(validScheduledView({ ...page, items: [{ ...row(), text: null, scheduledAt: null, canManage: false, unsupportedReason: "unavailableTime" }] }, thread), true);
  const photo = { ...row(), text: null, mediaKind: "photo" };
  assert.equal(validScheduledView({ ...page, items: [{ ...photo, canEdit: false }] }, thread), true);
  for (const invalid of [{ ...page, coverage: "prefix" }, { ...page, rowKey: "27" }, { ...page, thread: { ...thread, topicId: null } },
    { ...page, items: [row(), row()] }, { ...page, items: Array.from({ length: 129 }, (_, index) => ({ ...row(), scheduledId: String(index + 1) })) },
    { ...page, items: [{ ...row(), text: "x".repeat(128 * 1024) }] }, { ...page, items: [{ ...row(), text: null }] },
    { ...page, items: [photo] }, { ...page, items: [{ ...photo, canEdit: true }] }, { ...page, items: [{ ...row(), canEdit: "true" }] },
    { ...page, items: [{ ...row(), scheduledAt: null }] }, { ...page, items: [{ ...row(), scheduledAt: "2147483646000" }] },
    { ...page, items: [{ ...row(), scheduledAt: "2000000000001" }] }, { ...page, items: [{ ...row(), scheduledId: "2147483648" }] },
    { ...page, items: [{ ...row(), rowKey: "history-collision" }] }, { ...page, items: [{ ...row(), unsupportedReason: "unsupportedMessage" }] }]) assert.equal(validScheduledView(invalid, thread), false);
});
test("plain text and local time conversions are strict and preserve whole seconds", () => {
  assert.equal(scheduledText("😀".repeat(4096)), true); for (const text of ["", "x".repeat(4097), "\ud800"]) assert.equal(scheduledText(text), false);
  const value = row().scheduledAt!; assert.equal(parseScheduledTime(localScheduledTime(value)), value);
  for (const local of ["bad", "2026-02-31T12:00", "2026-12-01T12:00:00.001"]) assert.equal(parseScheduledTime(local), null);
});
test("construct, selection and draft changes cause no IO; explicit refresh and selection are required", async () => {
  let reads = 0, writes = 0;
  const manager = new ScheduledMessages(core({ listScheduledMessages: async () => { ++reads; return view(); }, deleteScheduledMessage: async () => { ++writes; return null; } }), thread);
  manager.select("27"); manager.draft({ text: "not a queue action" }); await manager.perform({ kind: "delete" }, current);
  assert.equal(reads, 0); assert.equal(writes, 0);
  await manager.refresh(current); assert.equal(manager.canAct("delete"), false); manager.select("27"); assert.equal(manager.canAct("delete"), true);
  await manager.perform({ kind: "delete" }, current); await manager.perform({ kind: "delete" }, current);
  assert.equal(writes, 1); assert.equal(manager.canAct("delete"), false);
});
test("native media can be deleted or sent now from the original selection, while edits stay read-only", async () => {
  const photo = { ...row(), text: null, mediaKind: "photo", canEdit: false };
  const original = { ...view(), items: [photo] }, calls: unknown[] = [];
  let reads = 0;
  const manager = new ScheduledMessages(core({
    listScheduledMessages: async () => { ++reads; return original; },
    editScheduledMessage: async params => { calls.push(["edit", params]); return null; },
    deleteScheduledMessage: async params => { calls.push(["delete", params]); return null; },
    sendScheduledMessageNow: async params => { calls.push(["sendNow", params]); return null; },
  }), thread);
  for (const kind of ["delete", "sendNow"] as const) {
    await selected(manager);
    manager.draft({ text: "New caption" });
    assert.equal(manager.canAct("edit"), false);
    assert.equal(manager.edit(), null);
    await manager.perform({ kind: "edit", text: "New caption", scheduleAt: null }, current);
    assert.equal(manager.canAct(kind), true);
    await manager.perform({ kind }, current);
    assert.equal(manager.canAct(kind), false);
  }
  const params = { thread, selection: { scheduledId: "27", actionContext: "original-proof" } };
  assert.equal(reads, 2);
  assert.deepEqual(calls, [["delete", params], ["sendNow", params]]);
});
test("when-online queue rows can only send now or delete from an original direct chat review", async () => {
  const dm = { ...thread, chatId: "120", topicId: null };
  const online = { ...row(), scheduledAt: whenOnlineScheduledTime, canEdit: false };
  const original = { ...view(), thread: dm, items: [online] };
  assert.equal(validScheduledView(original, dm), true);
  assert.equal(validSchedulePlan(whenOnlineScheduledTime, 0), false);
  assert.equal(parseScheduledTime(localScheduledTime(whenOnlineScheduledTime)), null);
  for (const invalid of [{ ...online, canEdit: true }, { ...online, canEdit: undefined }, { ...online, mediaKind: "other" }]) {
    assert.equal(validScheduledView({ ...original, items: [invalid] }, dm), false);
  }
  for (const invalid of [thread, { ...dm, topicId: "2" }, { ...dm, chatId: "0120" }]) {
    assert.equal(validScheduledView({ ...original, thread: invalid }, invalid), false);
  }
  const calls: unknown[] = [];
  const manager = new ScheduledMessages(core({
    listScheduledMessages: async () => original,
    editScheduledMessage: async params => { calls.push(["edit", params]); return null; },
    deleteScheduledMessage: async params => { calls.push(["delete", params]); return null; },
    sendScheduledMessageNow: async params => { calls.push(["sendNow", params]); return null; },
  }), dm);
  for (const kind of ["delete", "sendNow"] as const) {
    await selected(manager);
    assert.equal(manager.snapshot().localTime, "");
    assert.equal(manager.canAct("edit"), false);
    assert.equal(manager.edit(), null);
    await manager.perform({ kind: "edit", text: "replacement", scheduleAt: null }, current);
    await manager.perform({ kind }, current);
    assert.equal(manager.canAct(kind), false);
  }
  const params = { thread: dm, selection: { scheduledId: "27", actionContext: "original-proof" } };
  assert.deepEqual(calls, [["delete", params], ["sendNow", params]]);
});
test("text-only and date-only edits always submit both nullable fields and preserve origin thread", async () => {
  const calls: unknown[] = [], original = view();
  const manager = new ScheduledMessages(core({ listScheduledMessages: async () => original, editScheduledMessage: async params => { calls.push(params); return null; } }), thread);
  await selected(manager); manager.draft({ text: "Changed <literal>" });
  assert.deepEqual(manager.edit(), { kind: "edit", text: "Changed <literal>", scheduleAt: null });
  await manager.perform(manager.edit()!, current);
  await selected(manager); const planned = String(Number(original.items[0].scheduledAt!) + 600000); manager.draft({ localTime: localScheduledTime(planned) });
  await manager.perform(manager.edit()!, current);
  assert.deepEqual(calls, [{ thread, selection: { scheduledId: "27", actionContext: "original-proof" }, text: "Changed <literal>", scheduleAt: null },
    { thread, selection: { scheduledId: "27", actionContext: "original-proof" }, text: null, scheduleAt: planned }]);
  await selected(manager); assert.equal(manager.edit(), null); manager.draft({ localTime: localScheduledTime(String(Math.floor(Date.now()/1000)*1000)) }); assert.equal(manager.edit(), null);
});
test("failed explicit refresh revokes every prior account view, including different chat/topic proofs", async () => {
  let fail = false, writes = 0;
  const client = core({ listScheduledMessages: async params => { if (fail) throw { code: "unsupported" }; return { ...view(), thread: params.thread }; }, deleteScheduledMessage: async () => { ++writes; return null; } });
  const one = scheduledMessagesFor(client, thread), two = scheduledMessagesFor(client, { ...thread, chatId: "other", topicId: null });
  await selected(one); assert.equal(one.canAct("delete"), true); await selected(two); assert.equal(one.canAct("delete"), false); assert.equal(two.canAct("delete"), true);
  fail = true; await one.refresh(current); await two.perform({ kind: "delete" }, current); assert.equal(two.canAct("delete"), false); assert.equal(writes, 0);
});
test("held actual writes fence same-account reads/writes through A-B-A while other accounts remain independent", async () => {
  let finish!: (value: null) => void, reads = 0, writes = 0;
  const client = core({ listScheduledMessages: async params => { ++reads; return { ...view(), thread: params.thread }; }, sendScheduledMessageNow: () => { ++writes; return new Promise(resolve => { finish = resolve; }); } });
  const manager = scheduledMessagesFor(client, thread); await selected(manager);
  const pending = manager.perform({ kind: "sendNow" }, current); manager.invalidate();
  const reopened = scheduledMessagesFor(client, { ...thread }), sibling = scheduledMessagesFor(client, { ...thread, topicId: "3" });
  assert.equal(reopened, manager); assert.equal(sibling.snapshot().busy, true);
  await reopened.refresh(current); await sibling.refresh(current); await reopened.perform({ kind: "sendNow" }, current);
  assert.equal(reads, 1); assert.equal(writes, 1);
  const other = scheduledMessagesFor(client, { ...thread, accountId: "other" }); await selected(other); assert.equal(reads, 2);
  finish(null); await pending; assert.equal(manager.snapshot().busy, false); assert.equal(sibling.snapshot().busy, false); assert.equal(manager.snapshot().unknown, true);
  assert.doesNotMatch(manager.snapshot().notice, /confirmed/);
});
test("late held reads cannot restore consumed rows after source change or release their work early", async () => {
  let finish!: (value: ScheduledMessagesView) => void, reads = 0;
  const client = core({ listScheduledMessages: () => { ++reads; return new Promise(resolve => { finish = resolve; }); } }), manager = scheduledMessagesFor(client, thread);
  const pending = manager.refresh(current); manager.invalidate(); await scheduledMessagesFor(client, thread).refresh(current); assert.equal(reads, 1); assert.equal(manager.snapshot().busy, true);
  finish(view()); await pending; assert.equal(manager.snapshot().loaded, false); assert.equal(manager.canAct("delete"), false); assert.equal(manager.snapshot().busy, false);
});
test("uncertainty stays honest through a fresh empty queue; malformed success is unknown; typed refusal is definite", async () => {
  for (const result of ["lost", "malformed", "refused"]) {
    let reads = 0, writes = 0;
    const manager = new ScheduledMessages(core({ listScheduledMessages: async () => ++reads === 1 ? view() : { ...view(), items: [] }, deleteScheduledMessage: async () => {
      ++writes; if (result === "lost") throw { code: "unavailable", outcomeUnknown: true }; if (result === "refused") throw { code: "unsupported" }; return {} as unknown as null;
    } }), thread);
    await selected(manager); await manager.perform({ kind: "delete" }, current); assert.equal(manager.snapshot().unknown, result !== "refused");
    await manager.refresh(current); assert.equal(manager.snapshot().unknown, result !== "refused"); assert.equal(writes, 1); assert.equal(manager.canAct("delete"), false);
  }
});
test("queue actions preserve composer text, reply identity and unresolved intent by reference", async () => {
  const client = core({ listScheduledMessages: async () => view(), deleteScheduledMessage: async () => { throw { code: "unavailable", outcomeUnknown: true }; } }), draft = draftFor(client, thread);
  draft.update({ text: "Prepared composer", uncertain: "review", reply: { messageId: "27", rowKey: "history-27", ownerContext: { accountId: thread.accountId, sessionId: "original", contextToken: "opaque" }, preview: "Original reply" } });
  const before = draft.snapshot(), manager = scheduledMessagesFor(client, thread); await selected(manager); await manager.perform({ kind: "delete" }, current); await manager.refresh(current);
  assert.equal(draft.snapshot(), before); assert.equal(draft.snapshot().reply, before.reply);
});
test("all native transport adapters classify lost scheduled writes unknown once with exact parameters", async () => {
  const calls: unknown[] = [], client = createNativeClient(async (_, args) => { calls.push(JSON.parse(args.raw as string)); throw Error("lost"); }), selection = { scheduledId: "27", actionContext: "original-proof" };
  for (const call of [() => client.editScheduledMessage({ thread, selection, text: "Edited", scheduleAt: null }), () => client.deleteScheduledMessage({ thread, selection }), () => client.sendScheduledMessageNow({ thread, selection })])
    await assert.rejects(call(), cause => (cause as { outcomeUnknown?: boolean }).outcomeUnknown === true);
  assert.equal(calls.length, 3);
});
test("malformed adapter envelopes mark writes uncertain and list failure remains a read", async () => {
  const { createClient } = await import("../src/core/adapters/client");
  const calls: unknown[] = [], client = createClient(async request => { calls.push(request); return { ok: true }; }, async () => () => {});
  const selection = { scheduledId: "27", actionContext: "proof" };
  for (const call of [() => client.editScheduledMessage({ thread, selection, text: null, scheduleAt: row().scheduledAt }), () => client.deleteScheduledMessage({ thread, selection }), () => client.sendScheduledMessageNow({ thread, selection })])
    await assert.rejects(call(), cause => (cause as { outcomeUnknown?: boolean }).outcomeUnknown === true);
  await assert.rejects(client.listScheduledMessages({ thread }), cause => !(cause as { outcomeUnknown?: boolean }).outcomeUnknown);
  assert.equal(calls.length, 4);
});
