import { groupActionLedger } from "./groups/groupActionLedger";
import { chatSettingsWork } from "./chatSettingsWork";
import type { AccountSummary, ChatFlag, ChatFlagContext, CoreClient, PluginSummary, ThreadKey } from "../core";

export const chatFlags = ["pinned", "markedUnread", "archived"] as const;
type Setting = ChatFlag | "muted" | "autoDeleteSeconds";
const settings: Setting[] = [...chatFlags, "muted", "autoDeleteSeconds"];
const object = (v: unknown): v is Record<string, unknown> => v !== null && typeof v === "object" && !Array.isArray(v);
const millis = (v: unknown): v is string => typeof v === "string" && /^(0|-?[1-9]\d*)$/.test(v) && Number.isSafeInteger(Number(v)) && Math.abs(Number(v)) <= 8640000000000000;
export const ttlSeconds = (v: unknown): v is number => typeof v === "number" && Number.isInteger(v) && v >= 0 && v <= 2147483647;
export function durationSeconds(text: string, unit: number): number | null {
  if (!/^[1-9]\d*$/.test(text) || ![1, 60, 3600, 86400].includes(unit)) return null;
  const seconds = Number(text) * unit;
  return ttlSeconds(seconds) && seconds > 0 ? seconds : null;
}
export function finiteMuteUntil(value: unknown, now = Date.now()): value is string {
  return millis(value) && Number(value) > now && Number(value) % 1000 === 0 && Number(value) <= 2147483647000;
}
export function flagPermissions(plugin: PluginSummary | null | undefined, account: AccountSummary | null | undefined, thread: ThreadKey) {
  const active = thread.topicId === null && !!thread.chatId && !thread.chatId.startsWith("local:") &&
    account?.accountId === thread.accountId && account.enabled === true && account.phase === "running" && account.state === "connected" && !account.reconnecting &&
    plugin?.pluginId === account.pluginId && plugin.phase === "running";
  const caps = plugin?.capabilities;
  const has = (key: string) => !!active && object(caps) && Object.hasOwn(caps, key) && (caps[key] === true || object(caps[key]));
  const refresh = has("chat.get");
  const write = refresh && has("chat.flags");
  return { refresh, pinned: write && has("chat.pin"), markedUnread: write && has("chat.mark_unread"), archived: write && has("chat.archive"),
    muted: write && has("chat.mute"), autoDeleteSeconds: refresh && has("auto_delete") };
}

function matches(value: unknown, target: ThreadKey): value is ChatFlagContext {
  return object(value) && object(value.thread) && value.thread.accountId === target.accountId &&
    value.thread.chatId === target.chatId && value.thread.topicId === null && target.topicId === null &&
    typeof value.sessionId === "string" && !!value.sessionId &&
    (value.contextToken === null || typeof value.contextToken === "string" && !!value.contextToken) &&
    chatFlags.every(flag => value[flag] === null || typeof value[flag] === "boolean") &&
    typeof value.canSetMute === "boolean" && typeof value.canSetAutoDelete === "boolean" &&
    (value.autoDeleteSeconds === null || ttlSeconds(value.autoDeleteSeconds)) &&
    (value.muteState === "explicit" ? typeof value.muted === "boolean" && (millis(value.muteUntil) || value.muted === true && value.muteUntil === null) :
      (value.muteState === "inherited" || value.muteState === "unknown" && !value.canSetMute) && value.muted === null && value.muteUntil === null);
}

type Attempt = { state: "pending" | "unknown" };
const maxAttempts = 64;
type Ledger = { attempts: Map<string, Attempt>; listeners: Set<() => void> };
const ledgers = new WeakMap<CoreClient, Ledger>();
export function flagSession(client: CoreClient, pluginId: string, thread: ThreadKey, permissions: () => ReturnType<typeof flagPermissions>) {
  const shared = ledgers.get(client) ?? { attempts: new Map<string, Attempt>(), listeners: new Set<() => void>() };
  ledgers.set(client, shared);
  const work=chatSettingsWork(client),groups=groupActionLedger(client);
  const ledger = shared.attempts;
  const notify = () => shared.listeners.forEach(listener => listener());
  const key = (flag: Setting) => JSON.stringify([pluginId, thread.accountId, thread.chatId, flag]);
  const pending = () => settings.some(flag => ledger.get(key(flag))?.state === "pending");
  let generation = 0;
  let context: ChatFlagContext | null = null;
  let reading = false;
  let message = "";
  const busy = () => reading || pending() || work.busy(thread.accountId) || groups.receipts.some(receipt=>receipt.field==="chatLeave"&&receipt.thread.accountId===thread.accountId&&receipt.phase==="pending");
  const observed = (field: Setting, result: ChatFlagContext) => field === "muted" ? result.muteState !== "unknown" : result[field] !== null;
  async function submit(field: Setting, send: (proof: { sessionId: string; contextToken: string }) => Promise<null>) {
    if (busy() || !permissions()[field] || !context?.contextToken || !observed(field, context) ||
      field === "muted" && !context.canSetMute || field === "autoDeleteSeconds" && !context.canSetAutoDelete ||
      ledger.has(key(field)) || ledger.size >= maxAttempts) return;
    const { sessionId, contextToken } = context;
    context = null;
    message = "";
    const current = ++generation;
    const attempt: Attempt = { state: "pending" };
    ledger.set(key(field), attempt);
    notify();
    try {
      if (await work.run(thread.accountId,()=>send({ sessionId, contextToken })) !== null) throw Error();
      if (current === generation && permissions()[field]) {
        ledger.delete(key(field));
        message = "Request acknowledged. Refresh flags to review.";
      } else attempt.state = "unknown";
    } catch (error) {
      if (current === generation && permissions()[field] && object(error) && typeof error.code === "string" && error.outcomeUnknown !== true) {
        ledger.delete(key(field));
        message = "Request declined. Refresh flags to review.";
      } else {
        attempt.state = "unknown";
        if (current === generation) message = "Refresh flags to check the outcome.";
      }
    } finally { notify(); }
  }
  return {
    subscribe(listener: () => void) { shared.listeners.add(listener);groups.listeners.add(listener); const stop=work.subscribe(id=>{if(id===thread.accountId)listener();}); return () => { shared.listeners.delete(listener);groups.listeners.delete(listener);stop(); }; },
    state: () => ({ context, reading, busy: busy(), message, capacityBlocked: ledger.size >= maxAttempts }),
    attempt: (flag: Setting) => ledger.get(key(flag))?.state,
    invalidate() { generation++; context = null; reading = false; message = ""; },
    async refresh() {
      if (busy() || !permissions().refresh) return;
      const current = ++generation;
      reading = true;
      context = null;
      message = "";
      try {
        const result = await work.run(thread.accountId,()=>client.refreshChatFlags({ thread }));
        if (current !== generation || !permissions().refresh) return;
        if (!matches(result, thread)) throw Error();
        context = result;
        for (const flag of settings) if (observed(flag, result) && ledger.get(key(flag))?.state === "unknown") ledger.delete(key(flag));
      } catch {
        if (current === generation) message = "Could not refresh flags.";
      } finally {
        if (current === generation) reading = false;
        notify();
      }
    },
    async set(flag: ChatFlag, value: boolean) {
      if (!chatFlags.includes(flag) || !context || typeof context[flag] !== "boolean" || value !== !context[flag]) return;
      await submit(flag, proof => client.setChatFlag({ thread, ...proof, flag, value }));
    },
    async setMuted(value: boolean, muteUntil?: string) {
      if (value ? !finiteMuteUntil(muteUntil) : muteUntil !== undefined) return;
      await submit("muted", proof => client.setChatFlag(value ? { thread, ...proof, flag: "muted", value: true, muteUntil: muteUntil! } :
        { thread, ...proof, flag: "muted", value: false }));
    },
    async setAutoDelete(seconds: number) {
      if (!ttlSeconds(seconds)) return;
      await submit("autoDeleteSeconds", proof => client.setChatAutoDelete({ thread, ...proof, seconds }));
    },
  };
}
