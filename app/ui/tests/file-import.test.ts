import assert from "node:assert/strict";
import { test } from "node:test";
import { createClient, isChange } from "../src/core/adapters/client";
import { fileImportChunkSize, maxVoiceBytes, validFileImportParams } from "../src/core/fileImport";
import type { CoreRequest, FileStage } from "../src/core";
import { fileImportQueue } from "../src/components/composer/fileImport";
const thread = { accountId: "owner", chatId: "chat", topicId: "topic" };
const scope = { thread, sessionId: "a".repeat(32) };
const target = { ...scope, importId: "b".repeat(32) };
const begin = { ...scope, requestKey: "original", name: "fixture.txt", size: "1" };
const file = (length = 1) => new File([new Uint8Array(length).fill(93)], "fixture.txt");
const requestKey = () => "original";
const ack = (length: number): FileStage => ({ ...scope, stageId: target.importId, requestKey: "original", state: "ready",
  name: "fixture.txt", bytes: String(length), copiedBytes: String(length), format: "other", outboxId: null, outboxRow: null, error: null });
const ok = (value: unknown) => ({ ok: true, value });
const subscribe = async () => () => {};

test("file import wire accepts canonical bounded bytes and exact scope only", () => {
  assert.equal(validFileImportParams("beginFileImport", begin), true);
  for (const change of [{ size: "0" }, { size: "1\n" }, { size: "2147483649" }, { requestKey: "key\n" }, { name: "../file" },
    { name: "x\\file" }, { name: "x\u202ed" }, { path: "hidden" }, { sessionId: scope.sessionId + "\n" }]) {
    assert.equal(validFileImportParams("beginFileImport", { ...begin, ...change }), false);
  }
  assert.equal(validFileImportParams("appendFileImport", { ...target, offset: "0", chunk: "AA==" }), true);
  for (const chunk of ["AA=A", "AB==", "AA", "A===", "AA=\n", "", "AAAA".repeat(fileImportChunkSize / 3 + 1)]) {
    assert.equal(validFileImportParams("appendFileImport", { ...target, offset: "0", chunk }), false);
  }
});

test("renderer stages chunks serially and accepts only the original final FileStage", async () => {
  const size = fileImportChunkSize * 2 + 11;
  const requests: CoreRequest[] = [];
  const client = createClient(async request => {
    requests.push(request);
    if (request.method === "beginFileImport") return ok({ importId: target.importId, nextOffset: "0" });
    if (request.method === "appendFileImport") {
      const length = atob(request.params.chunk).length;
      assert.deepEqual(new Set(atob(request.params.chunk)), new Set(["]"]));
      return ok({ nextOffset: String(Number(request.params.offset) + length) });
    }
    if (request.method === "finishFileImport") return ok(ack(size));
    throw Error("unexpected");
  }, subscribe);
  const transfer = fileImportQueue(client).start([file(size)], "paste", scope, () => true, requestKey)!;
  assert.deepEqual(await transfer.done, { status: "ready", completed: 1 });
  assert.deepEqual(requests.map(request => request.method), ["beginFileImport", "appendFileImport", "appendFileImport", "appendFileImport", "finishFileImport"]);
  assert.deepEqual(requests.flatMap(request => request.method === "appendFileImport" ? [[request.params.offset, atob(request.params.chunk).length]] : []),
    [["0", fileImportChunkSize], [String(fileImportChunkSize), fileImportChunkSize], [String(fileImportChunkSize * 2), 11]]);
});

test("cancellation during original held begin waits for identity, then cleans without copying", async () => {
  let release!: () => void;
  let alive = true;
  const held = new Promise<void>(resolve => { release = resolve; });
  const calls: CoreRequest[] = [];
  const api = createClient(async request => {
    calls.push(request);
    if (request.method === "beginFileImport") { await held; return ok({ importId: target.importId, nextOffset: "0" }); }
    if (request.method === "cancelFileImport") return ok(null);
    throw Error("unexpected");
  }, subscribe);
  const queue = fileImportQueue(api);
  const transfer = queue.start([file()], "drop", scope, () => alive, requestKey)!;
  alive = false;
  transfer.cancel();
  transfer.cancel();
  assert.equal(queue.start([file()], "paste", { ...scope, thread: { ...thread, topicId: "other" } }, () => true), null);
  assert.deepEqual(calls.map(request => request.method), ["beginFileImport"]);
  release();
  assert.deepEqual(await transfer.done, { status: "cancelled", completed: 0 });
  assert.deepEqual(calls.slice(1), [{ method: "cancelFileImport", params: target }]);
});

test("rejects foreign final or nonadvancing append and never retries the original", async () => {
  for (const kind of ["append", "final"]) {
    const calls: CoreRequest[] = [];
    const api = createClient(async request => {
      calls.push(request);
      if (request.method === "beginFileImport") return ok({ importId: target.importId, nextOffset: "0" });
      if (request.method === "appendFileImport") return ok({ nextOffset: kind === "append" ? "0" : "1" });
      if (request.method === "finishFileImport") return ok({ ...ack(1), thread: { ...thread, accountId: "foreign" } });
      if (request.method === "cancelFileImport") return ok(null);
      throw Error("unexpected");
    }, subscribe);
    const transfer = fileImportQueue(api).start([file(), file()], "drop", scope, () => true, requestKey)!;
    assert.deepEqual(await transfer.done, { status: "unknown", completed: 0 });
    assert.deepEqual(calls.map(request => request.method),
      ["beginFileImport", "appendFileImport", ...(kind === "append" ? [] : ["finishFileImport"]), "cancelFileImport"]);
    assert.deepEqual(calls.at(-1), { method: "cancelFileImport", params: target });
  }
});

test("voice file ingress is explicit, bounded and binds the same protected stage", async () => {
  const voice = { ...begin, name: "voice.ogg", purpose: "voice" };
  assert.equal(validFileImportParams("beginFileImport", voice), true);
  for (const change of [{ purpose: false }, { name: "arbitrary.ogg" }, { size: String(maxVoiceBytes + 1) }, { durationMs: 1 }]) {
    assert.equal(validFileImportParams("beginFileImport", { ...voice, ...change }), false);
  }
  const replyTo = { messageId: "original-reply", rowKey: "1",
    ownerContext: { accountId: thread.accountId, sessionId: "9".repeat(32), contextToken: "8".repeat(32) } };
  const input = { ...scope, stageId: target.importId, replyTo };
  const receipt = { ...ack(1), voice: true, state: "verifying" };
  let actual: unknown = receipt;
  let transportLost = false;
  const calls: CoreRequest[] = [];
  const client = createClient(async request => {
    calls.push(request);
    if (transportLost) throw Error("original transport lost");
    return ok(actual);
  }, subscribe);
  assert.deepEqual(await client.enqueueVoice!(input), receipt);
  assert.deepEqual(calls, [{ method: "enqueueVoice", params: input }]);
  await assert.rejects(() => client.enqueueVoice!({ ...input, thread: { ...thread, accountId: "foreign" } }),
    error => (error as { code: string }).code === "invalid_request");
  assert.equal(calls.length, 1);
  for (const forged of [{ voice: undefined }, { stageId: "c".repeat(32) }, { state: "ready" }, { thread: { ...thread, topicId: null } }]) {
    actual = { ...receipt, ...forged };
    await assert.rejects(() => client.enqueueVoice!(input), error => {
      const failure = error as { outcomeUnknown: boolean; retrySafe: boolean };
      return failure.outcomeUnknown === true && failure.retrySafe === false;
    });
  }
  transportLost = true;
  await assert.rejects(() => client.enqueueVoice!(input), error => {
    const failure = error as { outcomeUnknown: boolean; retrySafe: boolean };
    return failure.outcomeUnknown === true && failure.retrySafe === false;
  });
  assert.equal(calls.length, 6);
  assert.equal(isChange({ kind: "accountVoiceCaptureReset", accountId: "owner" }), true);
  assert.equal(isChange({ kind: "accountVoiceCaptureReset", accountId: "owner", chatId: "foreign" }), false);
});
