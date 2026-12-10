import assert from "node:assert/strict";
import test from "node:test";
import type { CoreChange, CoreRequest } from "../src/core";
import { createClient, isChange } from "../src/core/adapters/client";
import { validRelationshipCategories, validRelationshipDraft } from "../src/core/relationshipCategories";

const row = { id: "9223372036854775807", name: "Synthetic category", color: "#123456",
  rule: "silent" as const, quietHours: { start: "22:00", end: "08:00" } };
const view = { categories: [row], revision: "5" };

test("relationship wire preserves order, nullable properties, i64 IDs, and overnight hours", async () => {
  const draft = { revision: "5", categories: [{ ...row, id: null, color: null }, row] };
  const stored = { revision: "6", categories: [{ ...draft.categories[0], id: "1" }, row] };
  const requests: CoreRequest[] = [];
  const client = createClient(async request => { requests.push(request); return { ok: true, value: stored }; }, async () => () => {});
  assert.equal(validRelationshipDraft(draft), true);
  assert.equal(validRelationshipCategories(view), true);
  assert.deepEqual(await client.saveRelationshipCategories!(draft), stored);
  assert.deepEqual(requests, [{ method: "saveRelationshipCategories", params: draft }]);
  assert.equal(validRelationshipDraft({ ...draft, revision: "05" }), false);
  assert.equal(validRelationshipDraft({ ...draft, categories: [row, row] }), false);
  assert.equal(validRelationshipDraft({ ...draft, categories: [{ ...row, quietHours: { start: "24:00", end: "08:00" } }] }), false);
});

test("contact mutation sends exact cached target and expected IDs, refusing malformed or mismatched replies", async () => {
  const params = { accountId: "account-a", chatId: "separate-platform-chat", categoryIds: [row.id], expectedCategoryIds: ["1"],
    expectedTargetRevision: "a".repeat(64) };
  let calls = 0;
  const client = createClient(async request => {
    calls++;
    assert.deepEqual(request, { method: "setPersonCategories", params });
    return { ok: true, value: { categoryIds: [], targetRevision: "b".repeat(64) } };
  }, async () => () => {});
  await assert.rejects(client.setPersonCategories!(params), { outcomeUnknown: true, retrySafe: false });
  await assert.rejects(client.setPersonCategories!({ ...params, expectedCategoryIds: ["1", "1"] }), { code: "invalid_request" });
  await assert.rejects(client.setPersonCategories!({ ...params, expectedTargetRevision: "a".repeat(63) }), { code: "invalid_request" });
  await assert.rejects(client.listPersonCategories!({ ...params, userId: "2" } as never), { code: "invalid_request" });
  assert.equal(calls, 1);
});

test("chat category response rejects foreign accounts and held reads predate relationship invalidation", async () => {
  let publish!: (change: CoreChange) => void;
  let finish!: (value: unknown) => void;
  const client = createClient(async request => {
    if (request.method === "listRelationshipCategories") return new Promise(resolve => { finish = resolve; });
    return { ok: true, value: [{ thread: { accountId: "foreign", chatId: "room", topicId: null }, archived: false }] };
  }, async callback => { publish = callback; return () => {}; });
  const stop = await client.subscribe(() => {});
  const request = client.listRelationshipCategories!({});
  publish({ kind: "relationshipCategories" });
  finish({ ok: true, value: view });
  await assert.rejects(request, { code: "conflict" });
  await assert.rejects(client.listRelationshipChats!({ accountId: "owner", archived: false, categoryId: row.id }), { code: "unavailable" });
  assert.equal(isChange({ kind: "relationshipCategories" }), true);
  assert.equal(isChange({ kind: "relationshipCategories", extra: true }), false);
  stop();
});
