import assert from "node:assert/strict";
import { test } from "node:test";
import { createBrowserClient } from "../src/core/adapters/browser";
import { createNativeClient } from "../src/core/adapters/native";

const directoryName = "contact-hub-restored-0123456789abcdef";

test("the trusted desktop backup command accepts exact cancelled, created, and restored receipts", async () => {
  const browser = createBrowserClient(null);
  assert.equal(browser.createDatabaseBackup, undefined);
  assert.equal(browser.restoreDatabaseBackup, undefined);
  assert.equal(browser.createIndexedCacheBackup, undefined);
  assert.equal(browser.restoreIndexedCacheBackup, undefined);
  assert.equal(browser.createProfileArchive, undefined);
  assert.equal(browser.restoreProfileArchive, undefined);
  assert.equal(browser.restoreProfileArchiveWithSignInData, undefined);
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

test("indexed backup uses distinct closed desktop operations and keeps the existing receipt shapes", async () => {
  if (process.platform !== "linux") return;
  let value: unknown = { status: "cancelled" };
  const commands: unknown[] = [];
  const native = createNativeClient(async (command, args) => {
    assert.equal(command, "database_backup_request");
    assert.deepEqual(Object.keys(args), ["raw"]);
    commands.push(JSON.parse(String(args.raw)));
    return { ok: true, value };
  });
  assert.deepEqual(await native.createIndexedCacheBackup!({}), value);
  value = { status: "created", directorySynced: false };
  assert.deepEqual(await native.createIndexedCacheBackup!({}), value);
  value = { status: "restored", directoryName, directorySynced: true };
  assert.deepEqual(await native.restoreIndexedCacheBackup!({}), value);
  assert.deepEqual(commands, [{ method: "createIndexedCacheBackup", params: {} }, { method: "createIndexedCacheBackup", params: {} },
    { method: "restoreIndexedCacheBackup", params: {} }]);
  await assert.rejects(native.createIndexedCacheBackup!({ includeCache: true } as never), { code: "invalid_request" });
  await assert.rejects(native.restoreIndexedCacheBackup!({ path: "/synthetic/profile" } as never), { code: "invalid_request" });
  assert.equal(commands.length, 3);

  await assert.rejects(native.createIndexedCacheBackup!({}), { code: "unavailable", outcomeUnknown: true, retrySafe: false });
  value = { status: "restored", directoryName: `/synthetic/${directoryName}`, directorySynced: true };
  await assert.rejects(native.restoreIndexedCacheBackup!({}), { code: "unavailable", outcomeUnknown: true, retrySafe: false });
});

test("profile archive uses explicit create options and a distinct confirmed sign-in restore", async () => {
  if (process.platform !== "linux") return;
  let value: unknown = { status: "cancelled" };
  const commands: unknown[] = [];
  const native = createNativeClient(async (command, args) => {
    assert.equal(command, "database_backup_request");
    assert.deepEqual(Object.keys(args), ["raw"]);
    commands.push(JSON.parse(String(args.raw)));
    return { ok: true, value };
  });
  const options = { includeCache: false, includeSessions: true, includeCredentials: false };
  assert.deepEqual(await native.createProfileArchive!(options), value);
  value = { status: "created", directorySynced: false };
  assert.deepEqual(await native.createProfileArchive!(options), value);
  const withAppLock = { includeCache: false, includeSessions: false, includeCredentials: false, includeAppLock: true } as const;
  assert.deepEqual(await native.createProfileArchive!(withAppLock), value);
  value = { status: "restored", directoryName, directorySynced: true };
  assert.deepEqual(await native.restoreProfileArchive!({}), value);
  assert.deepEqual(await native.restoreProfileArchiveWithSignInData!({ confirmed: true }), value);
  assert.deepEqual(commands, [
    { method: "createProfileArchive", params: options }, { method: "createProfileArchive", params: options },
    { method: "createProfileArchive", params: withAppLock },
    { method: "restoreProfileArchive", params: {} }, { method: "restoreProfileArchiveWithSignInData", params: { confirmed: true } },
  ]);
  for (const bad of [{ includeCache: false, includeSessions: true }, { ...options, includeCredentials: "false" },
    { ...options, folder: "/synthetic/profile" }, { ...options, includeAppLock: false }, { ...options, includeAppLock: null },
    { ...options, includeAppLock: "true" }, { ...options, includeAppLock: undefined }, { ...withAppLock, passcode: "synthetic" }]) {
    await assert.rejects(native.createProfileArchive!(bad as never), { code: "invalid_request" });
  }
  await assert.rejects(native.restoreProfileArchive!({ confirmed: true } as never), { code: "invalid_request" });
  for (const bad of [{}, { confirmed: false }, { confirmed: true, folder: "/synthetic/profile" }]) {
    await assert.rejects(native.restoreProfileArchiveWithSignInData!(bad as never), { code: "invalid_request" });
  }
  assert.equal(commands.length, 5);
  value = { status: "restored", directoryName, directorySynced: true, credential: "synthetic" };
  await assert.rejects(native.restoreProfileArchiveWithSignInData!({ confirmed: true }),
    { code: "unavailable", outcomeUnknown: true, retrySafe: false });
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
