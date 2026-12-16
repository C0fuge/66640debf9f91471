import assert from "node:assert/strict";
import { test } from "node:test";
import { createBrowserClient } from "../src/core/adapters/browser";
import { createNativeClient } from "../src/core/adapters/native";

const directoryName = "contact-hub-restored-0123456789abcdef";

test("the trusted desktop backup command accepts exact cancelled, created, and restored receipts", async () => {
  const browser = createBrowserClient(null);
  assert.equal(browser.createDatabaseBackup, undefined);
  assert.equal(browser.restoreDatabaseBackup, undefined);
  if (process.platform !== "linux") return;

  let value: unknown = { status: "cancelled" };
  const commands: unknown[] = [];
  const native = createNativeClient(async (command, args) => {
    assert.equal(command, "database_backup_request");
    assert.deepEqual(Object.keys(args), ["raw"]);
    commands.push(JSON.parse(String(args.raw)));
    return { ok: true, value };
  });
  assert.deepEqual(await native.createDatabaseBackup!({}), value);
  assert.deepEqual(await native.restoreDatabaseBackup!({}), value);
  value = { status: "created", directorySynced: true };
  assert.deepEqual(await native.createDatabaseBackup!({}), value);
  value = { status: "restored", directoryName, directorySynced: false };
  assert.deepEqual(await native.restoreDatabaseBackup!({}), value);
  assert.deepEqual(commands, [{ method: "createDatabaseBackup", params: {} }, { method: "restoreDatabaseBackup", params: {} },
    { method: "createDatabaseBackup", params: {} }, { method: "restoreDatabaseBackup", params: {} }]);
  await assert.rejects(native.restoreDatabaseBackup!({ path: "/synthetic/profile" } as never), { code: "invalid_request" });
  assert.equal(commands.length, 4);
});

test("backup failures and malformed receipts never expose raw paths or confirm a different operation", async () => {
  if (process.platform !== "linux") return;
  let reply: unknown;
  const native = createNativeClient(async () => reply);
  const unknown = { code: "unavailable", outcomeUnknown: true, retrySafe: false };
  for (const bad of [{ status: "created", directorySynced: true }, { status: "restored", directoryName: "/synthetic/restore", directorySynced: true },
    { status: "restored", directoryName: `../${directoryName}`, directorySynced: true }, { status: "restored", directoryName },
    { status: "restored", directoryName, directorySynced: true, path: "/synthetic/restore" }, { status: "cancelled", path: "/synthetic/source" }]) {
    reply = { ok: true, value: bad };
    await assert.rejects(native.restoreDatabaseBackup!({}), unknown);
  }
  reply = { ok: false, error: { code: "unavailable", message: "Internal path: /synthetic/source" } };
  await assert.rejects(native.createDatabaseBackup!({}), { code: "unavailable", message: "The core is unavailable.", retrySafe: false });
  const lost = createNativeClient(async () => { throw Error("/synthetic/path"); });
  await assert.rejects(lost.createDatabaseBackup!({}), unknown);
});
