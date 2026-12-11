import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { createClient } from "../src/core/adapters/client";
import { maxVideoNoteBytes, validFileImportParams } from "../src/core/fileImport";
import { validVideoNoteInit } from "../src/core/videoNoteRecording";
import type { CoreRequest } from "../src/core";

const capture = readFileSync(new URL("../../../sdk/python/tests/fixtures/webkitgtk-round-video.mp4", import.meta.url));

test("exact synthetic WebKit initialization is square AVC baseline and AAC-LC", () => {
  assert.equal(validVideoNoteInit(capture), true);
  const alter = (find: string | Buffer, relative: number, byte: number) => {
    const changed = Buffer.from(capture);
    const offset = capture.indexOf(find);
    assert.ok(offset > 0);
    changed[offset + relative] = byte;
    assert.equal(validVideoNoteInit(changed), false);
  };
  alter("avc1", 0, "x".charCodeAt(0));
  alter("avc1", 28, 0);
  alter("avcC", 5, 100);
  alter("mp4a", 0, "x".charCodeAt(0));
  alter(Buffer.from([0x05, 0x02, 0x12, 0x08]), 2, 0x2a);
  alter("moof", 0, "x".charCodeAt(0));
  assert.equal(validVideoNoteInit(capture.subarray(0, 512)), false);
});

test("video-note admission requires an original marked stage and preserves transport uncertainty", async () => {
  const thread = { accountId: "owner", chatId: "chat", topicId: "original-topic" };
  const scope = { thread, sessionId: "a".repeat(32) };
  const begin = { ...scope, requestKey: "original", name: "video-note.mp4", purpose: "video_note", size: String(capture.length) };
  assert.equal(validFileImportParams("beginFileImport", begin), true);
  for (const change of [{ purpose: "video" }, { name: "voice.ogg" }, { size: String(maxVideoNoteBytes + 1) }]) {
    assert.equal(validFileImportParams("beginFileImport", { ...begin, ...change }), false);
  }
  const input = { ...scope, stageId: "b".repeat(32), replyTo: null };
  const receipt = { ...scope, stageId: input.stageId, requestKey: begin.requestKey, state: "verifying", videoNote: true,
    name: begin.name, bytes: begin.size, copiedBytes: begin.size, format: "mp4", outboxId: null, outboxRow: null, error: null };
  const requests: CoreRequest[] = [];
  let actual: unknown = receipt;
  const client = createClient(async request => {
    requests.push(request);
    if (actual === null) throw new Error("transport lost");
    return { ok: true, value: actual };
  }, async () => () => {});
  assert.deepEqual(await client.enqueueVideoNote!(input), receipt);
  for (const wrong of [
    { ...receipt, videoNote: undefined, voice: true }, { ...receipt, voice: true },
    { ...receipt, thread: { ...thread, topicId: "foreign-topic" } }, null,
  ]) {
    actual = wrong;
    await assert.rejects(() => client.enqueueVideoNote!(input), error => {
      const failure = error as { outcomeUnknown: boolean; retrySafe: boolean };
      return failure.outcomeUnknown === true && failure.retrySafe === false;
    });
  }
  assert.deepEqual(requests, Array.from({ length: 5 }, () => ({ method: "enqueueVideoNote", params: input })));
});
