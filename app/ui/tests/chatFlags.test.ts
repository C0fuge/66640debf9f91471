import assert from "node:assert/strict";
import test from "node:test";
import type { AccountSummary, ChatFlagContext, CoreClient, PluginSummary } from "../src/core";
import { durationSeconds, finiteMuteUntil, flagPermissions, flagSession } from "../src/components/chatFlags";

const thread = { accountId: "Alpha", chatId: "same", topicId: null };
const account: AccountSummary = { accountId: "Alpha", label: null, pluginId: "fixture", enabled: true, phase: "running", state: "connected", reconnecting: false };
const plugin: PluginSummary = { pluginId: "fixture", name: "Fixture", phase: "running", brandColor: null, capabilities: {
  "chat.get": {}, "chat.flags": true, "chat.pin": {}, "chat.mark_unread": false }, authMethods: [], settingsSchema: null };
const allowed = () => flagPermissions(plugin, account, thread);
const read = (override: Partial<ChatFlagContext> = {}): ChatFlagContext => ({ thread, sessionId: "run", contextToken: "one", pinned: false, markedUnread: null, archived: null, muted: null, muteUntil: null, muteState: "unknown", autoDeleteSeconds: null, canSetMute: false, canSetAutoDelete: false, ...override });
const core = (methods: Partial<CoreClient>) => methods as CoreClient;

test("exact running account and individual live capability gates", () => {
  assert.deepEqual(allowed(), { refresh: true, pinned: true, markedUnread: false, archived: false, muted: false, autoDeleteSeconds: false });
  for (const cap of [false, null, 1, "enabled", [], undefined]) {
    assert.equal(flagPermissions({ ...plugin, capabilities: { ...plugin.capabilities, "chat.get": cap as never } }, account, thread).refresh, false);
  }
  for (const patch of [{ enabled: false }, { phase: "stopped" as const }, { accountId: "Beta" }, { pluginId: "other" }, { reconnecting: true }])
    assert.equal(flagPermissions(plugin, { ...account, ...patch }, thread).refresh, false);
  assert.equal(flagPermissions(plugin, account, { ...thread, topicId: "topic" }).refresh, false);
  assert.equal(flagPermissions({ ...plugin, phase: "stopped" }, account, thread).refresh, false);
});

test("non-connected account state disables fresh review and both new settings even while running", () => {
  const supported = { ...plugin, capabilities: { ...plugin.capabilities, "chat.mute": true, "auto_delete": true } };
  for (const state of [undefined as never, "", "auth_required", "error", "disconnected"]) {
    const permissions = flagPermissions(supported, { ...account, state }, thread);
    assert.equal(permissions.refresh, false);
    assert.equal(permissions.muted, false);
    assert.equal(permissions.autoDeleteSeconds, false);
  }
  const connected = flagPermissions(supported, account, thread);
  assert.equal(connected.refresh, true);
  assert.equal(connected.muted, true);
  assert.equal(connected.autoDeleteSeconds, true);
});

test("write attempts consume proof synchronously and loss survives remount until a matching field read", async () => {
  const writes: unknown[] = [];
  let result = read();
  let lose!: () => void;
  const client = core({ refreshChatFlags: async () => result, setChatFlag: async params => {
    writes.push(params); return new Promise((_, reject) => { lose = () => reject({ outcomeUnknown: true }); });
  } });
  const session = () => flagSession(client, "fixture", thread, allowed);
  const first = session();
  await first.set("pinned", true);
  await first.refresh();
  await first.set("bogus" as never, false);
  await first.set("markedUnread", false);
  const writing = first.set("pinned", true);
  await first.set("pinned", true);
  assert.deepEqual(writes, [{ thread, sessionId: "run", contextToken: "one", flag: "pinned", value: true }]);
  first.invalidate();
  const next = session();
  assert.equal(next.attempt("pinned"), "pending");
  assert.equal(next.state().busy, true);
  await next.refresh();
  lose(); await writing;
  assert.equal(next.attempt("pinned"), "unknown");
  assert.equal(next.state().busy, false);
  assert.equal(flagSession(client, "other", thread, allowed).attempt("pinned"), undefined);
  assert.equal(flagSession(client, "fixture", { ...thread, accountId: "Beta" }, allowed).attempt("pinned"), undefined);
  for (result of [read({ thread: { ...thread, accountId: "Beta" } }), read({ pinned: "false" as never }), read({ pinned: null })]) {
    await next.refresh(); assert.equal(next.attempt("pinned"), "unknown");
  }
  result = read(); await next.refresh(); assert.equal(next.attempt("pinned"), undefined);
});

test("late reads and malformed acknowledgements grant no further authority", async () => {
  let finish!: (result: ChatFlagContext) => void;
  const client = core({ refreshChatFlags: () => new Promise(resolve => { finish = resolve; }), setChatFlag: async () => ({} as never) });
  const session = flagSession(client, "fixture", thread, allowed);
  const late = session.refresh(); session.invalidate(); finish(read()); await late;
  assert.equal(session.state().context, null);
  const current = session.refresh(); finish(read({ pinned: true })); await current;
  await session.set("pinned", false);
  assert.equal(session.attempt("pinned"), "unknown");
  assert.equal(session.state().context, null);
});

test("archive capability is independent and a moved row retains uncertainty until exact review", async () => {
  const permitted = () => flagPermissions({ ...plugin, capabilities: { ...plugin.capabilities, "chat.archive": {} } }, account, thread);
  assert.equal(allowed().archived, false);
  assert.equal(permitted().archived, true);
  let observed = read({ archived: false });
  const writes: unknown[] = [];
  const client = core({ refreshChatFlags: async () => observed, setChatFlag: async params => {
    writes.push(params); throw { code: "unavailable", outcomeUnknown: true };
  } });
  const first = flagSession(client, "fixture", thread, permitted);
  await first.refresh(); await first.set("archived", true); first.invalidate();
  const moved = flagSession(client, "fixture", thread, permitted);
  assert.equal(moved.attempt("archived"), "unknown");
  observed = read({ archived: null }); await moved.refresh(); await moved.set("archived", false);
  assert.equal(moved.attempt("archived"), "unknown");
  observed = read({ archived: true }); await moved.refresh();
  assert.equal(moved.attempt("archived"), undefined);
  assert.deepEqual(writes, [{ thread, sessionId: "run", contextToken: "one", flag: "archived", value: true }]);
});

test("unresolved attempts have bounded admission and exact refresh frees capacity without eviction", async () => {
  let writes = 0;
  const client = core({
    refreshChatFlags: async ({ thread }) => read({ thread }),
    setChatFlag: async () => { writes++; throw { code: "unavailable", outcomeUnknown: true }; },
  });
  const sessions = Array.from({ length: 65 }, (_, i) =>
    flagSession(client, "fixture", { ...thread, chatId: String(i) }, allowed));
  for (const session of sessions) { await session.refresh(); await session.set("pinned", true); }
  assert.equal(writes, 64);
  assert.equal(sessions[64].state().capacityBlocked, true);
  for (const session of sessions.slice(0, 64)) assert.equal(session.attempt("pinned"), "unknown");
  assert.equal(sessions[64].attempt("pinned"), undefined);
  await sessions[0].refresh();
  assert.equal(sessions[0].attempt("pinned"), undefined);
  assert.equal(sessions[64].state().capacityBlocked, false);
  await sessions[64].set("pinned", true);
  assert.equal(writes, 65);
  assert.equal(sessions[64].attempt("pinned"), "unknown");
});

test("mute and auto-delete require genuine independent capabilities and fresh native controls", async () => {
  const full = { ...plugin, capabilities: { ...plugin.capabilities, "chat.mute": {}, "auto_delete": true } };
  const permission = () => flagPermissions(full, account, thread);
  assert.equal(permission().muted, true);
  assert.equal(permission().autoDeleteSeconds, true);
  assert.equal(flagPermissions({ ...full, capabilities: { "chat.get": true, "chat.mute": true, "auto_delete": true } }, account, thread).muted, false);
  assert.equal(flagPermissions({ ...full, capabilities: { "chat.get": true, "setChatAutoDelete": true, "chats.set_auto_delete": true, "chats.set_flags": true } }, account, thread).autoDeleteSeconds, false);
  const writes: unknown[] = [];
  let result = read();
  const client = core({ refreshChatFlags: async () => result, setChatFlag: async p => { writes.push(p); return null; }, setChatAutoDelete: async p => { writes.push(p); return null; } });
  const session = flagSession(client, "fixture", thread, permission);
  await session.refresh(); await session.setMuted(false); await session.setAutoDelete(0);
  assert.equal(writes.length, 0);
  result = read({ muteState: "inherited", canSetMute: true, autoDeleteSeconds: 0, canSetAutoDelete: true });
  await session.refresh(); await session.setMuted(false);
  assert.deepEqual(writes, [{ thread, sessionId: "run", contextToken: "one", flag: "muted", value: false }]);
  await session.setAutoDelete(0); assert.equal(writes.length, 1, "one shared proof permits one action");
  await session.refresh(); await session.setAutoDelete(0);
  assert.deepEqual(writes.at(-1), { thread, sessionId: "run", contextToken: "one", seconds: 0 });
});

test("finite timed mute and bounded custom durations reject invalid input before consuming proof", async () => {
  for (const [value, unit] of [["0", 1], ["-1", 1], ["1.5", 60], ["1e3", 1], ["2147483648", 1], ["1", 10]] as const)
    assert.equal(durationSeconds(value, unit), null);
  assert.equal(durationSeconds("2", 3600), 7200);
  const until = String(Math.floor(Date.now() / 1000) * 1000 + 3600000);
  assert.equal(finiteMuteUntil(until), true);
  for (const value of ["0", "-1", "forever", "2147483648000", String(Date.now() - 1000), until + "0", "+" + until]) assert.equal(finiteMuteUntil(value), false);
  const full = { ...plugin, capabilities: { ...plugin.capabilities, "chat.mute": true, "auto_delete": true } };
  const writes: unknown[] = [];
  const client = core({ refreshChatFlags: async () => read({ muteState: "inherited", canSetMute: true, autoDeleteSeconds: 86400, canSetAutoDelete: true }),
    setChatFlag: async p => { writes.push(p); return null; }, setChatAutoDelete: async p => { writes.push(p); return null; } });
  const session = flagSession(client, "fixture", thread, () => flagPermissions(full, account, thread));
  await session.refresh(); await session.setMuted(true); await session.setMuted(false, until); await session.setMuted(true, "0");
  for (const seconds of [-1, 0.5, 2147483648, NaN, true as never]) await session.setAutoDelete(seconds);
  assert.equal(writes.length, 0);
  await session.setMuted(true, until);
  assert.deepEqual(writes, [{ thread, sessionId: "run", contextToken: "one", flag: "muted", value: true, muteUntil: until }]);
  assert.equal(session.state().context, null);
  await session.refresh(); await session.setAutoDelete(7200);
  assert.deepEqual(writes.at(-1), { thread, sessionId: "run", contextToken: "one", seconds: 7200 });
});

test("A-B-A cannot review or overlap an actual pending job; late completion requires fresh exact observation", async () => {
  const full = { ...plugin, capabilities: { ...plugin.capabilities, "auto_delete": true } };
  const permission = () => flagPermissions(full, account, thread);
  let resolve!: (value: null) => void;
  let reads = 0, writes = 0;
  const client = core({ refreshChatFlags: async ({ thread: target }) => { reads++; return read({ thread: target, autoDeleteSeconds: 0, canSetAutoDelete: true }); },
    setChatAutoDelete: async () => { writes++; return new Promise<null>(r => { resolve = r; }); } });
  const first = flagSession(client, "fixture", thread, permission);
  await first.refresh(); const pending = first.setAutoDelete(60); first.invalidate();
  const other = flagSession(client, "fixture", { ...thread, chatId: "other" }, permission);
  await other.refresh();
  const returned = flagSession(client, "fixture", thread, permission);
  let updates = 0; const stop = returned.subscribe(() => { updates++; });
  assert.equal(returned.state().busy, true); assert.equal(returned.attempt("autoDeleteSeconds"), "pending");
  await returned.refresh(); await returned.setAutoDelete(60);
  assert.equal(reads, 1, "another chat in the same account cannot replace native authority while the actual settings job is pending"); assert.equal(writes, 1);
  assert.equal(other.state().context,null);
  resolve(null); await pending;
  assert.equal(returned.state().busy, false); assert.equal(returned.attempt("autoDeleteSeconds"), "unknown");
  assert.equal(returned.state().context, null); assert.ok(updates > 0);
  await returned.refresh(); assert.equal(returned.attempt("autoDeleteSeconds"), undefined);
  assert.equal(returned.state().context?.autoDeleteSeconds, 0, "fresh observation is retained, never the requested 60");
  stop();
});

test("partial and contradictory settings cannot create authority or clear uncertainty", async () => {
  const full = { ...plugin, capabilities: { ...plugin.capabilities, "chat.mute": true } };
  let result = read({ muteState: "inherited", canSetMute: true });
  const client = core({ refreshChatFlags: async () => result, setChatFlag: async () => { throw { outcomeUnknown: true }; } });
  const session = flagSession(client, "fixture", thread, () => flagPermissions(full, account, thread));
  await session.refresh(); await session.setMuted(false);
  for (const patch of [{ muteState: "unknown" as const, canSetMute: false }, { muted: false }, { muteUntil: "00" }, { canSetMute: undefined as never }, { autoDeleteSeconds: -1 }]) {
    result = read({ muteState: "inherited", canSetMute: true, ...patch });
    await session.refresh(); assert.equal(session.attempt("muted"), "unknown");
  }
  result = read({ muteState: "explicit", muted: false, muteUntil: "0", canSetMute: true });
  await session.refresh(); assert.equal(session.attempt("muted"), undefined);
});
