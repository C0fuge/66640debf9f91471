import assert from "node:assert/strict";
import { test } from "node:test";
import type { CoreRequest } from "../src/core";
import { createNativeClient } from "../src/core/adapters/native";
import { validDownloadDestination } from "../src/core/downloadDestination";

const empty = { askEveryTime: true, folder: null, chooseFolder: true };
const chosen = { askEveryTime: false, folder: { name: "Fixture <downloads> 📁", available: true }, chooseFolder: true };

test("download destination snapshots expose only a bounded folder name and availability", () => {
  assert.equal(validDownloadDestination(empty), true);
  assert.equal(validDownloadDestination(chosen), true);
  assert.equal(validDownloadDestination({ ...chosen, chooseFolder: false, folder: { ...chosen.folder, available: false } }), true);
  for (const invalid of [{ ...chosen, path: "/synthetic/folder" }, { ...chosen, folder: { ...chosen.folder, path: "/synthetic/folder" } },
    { ...chosen, folder: { ...chosen.folder, name: "/synthetic/folder" } }, { ...chosen, folder: { ...chosen.folder, name: ".." } },
    { ...chosen, folder: { ...chosen.folder, name: "x".repeat(256) } }, { ...chosen, folder: { ...chosen.folder, available: "yes" } },
    { ...chosen, chooseFolder: null }, { ...chosen, askEveryTime: 1 }]) assert.equal(validDownloadDestination(invalid), false);
});

test("download folder selection, reset, and prompting send closed requests and accept the current snapshot on cancellation", async () => {
  let value: unknown = empty;
  const calls: CoreRequest[] = [];
  const client = createNativeClient(async (command, args) => {
    assert.equal(command, "core_request");
    calls.push(JSON.parse(String(args.raw)));
    return { ok: true, value };
  });
  assert.deepEqual(await client.getDownloadDestination!({}), empty);
  assert.deepEqual(await client.chooseDownloadFolder!({}), empty);
  value = chosen;
  assert.deepEqual(await client.chooseDownloadFolder!({}), chosen);
  assert.deepEqual(await client.setAskDownloadPath!({ enabled: false }), chosen);
  value = empty;
  assert.deepEqual(await client.clearDownloadFolder!({}), empty);
  assert.deepEqual(calls, [{ method: "getDownloadDestination", params: {} }, { method: "chooseDownloadFolder", params: {} },
    { method: "chooseDownloadFolder", params: {} }, { method: "setAskDownloadPath", params: { enabled: false } }, { method: "clearDownloadFolder", params: {} }]);

  await assert.rejects(client.chooseDownloadFolder!({ path: "/synthetic/folder" } as never), { code: "invalid_request" });
  await assert.rejects(client.setAskDownloadPath!({ enabled: "false" } as never), { code: "invalid_request" });
  assert.equal(calls.length, 5);
  value = { ...chosen, folder: { name: "/synthetic/folder", available: true } };
  await assert.rejects(client.chooseDownloadFolder!({}), { code: "unavailable", outcomeUnknown: true });
  await assert.rejects(client.getDownloadDestination!({}), error => (error as { outcomeUnknown?: boolean }).outcomeUnknown === undefined);
});
