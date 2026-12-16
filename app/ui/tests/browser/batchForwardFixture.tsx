import { createRoot } from "react-dom/client";
import { App } from "../../src/App";
import { createClient } from "../../src/core/adapters/client";
import type { ChatSummary, CoreChange, CoreClient, CoreRequest, HistoryPage, Inventory } from "../../src/core";
import type { ForwardRecipient, ForwardStatus } from "../../src/core/messageForward";
import { defaultPreferencesView } from "../../src/preferences/model";
import "../../src/styles.css";

const flags = new URLSearchParams(location.search);
const listeners = new Set<(change: CoreChange) => void>();
const emit = (change: CoreChange) => listeners.forEach(listener => listener(change));
const calls: CoreRequest[] = [];
const source = { accountId: "owner", chatId: "source", topicId: null };
const inventory: Inventory = {
  plugins: [{ pluginId: "fixture", name: "Fixture", brandColor: null, phase: "running", capabilities: { forward: true },
    authMethods: [], settingsSchema: null }],
  accounts: [{ accountId: "owner", pluginId: "fixture", label: "Local account", enabled: true, phase: "running",
    state: "connected", reconnecting: false }],
  mediaAccess: { saveCopy: false },
  composerAccess: { chooseFile: false, ...(flags.has("single") ? {} : { batchForward: true as const }) },
};
const chat: ChatSummary = {
  thread: source, title: "Source chat", kind: "dm", archived: false, pinned: false, muted: false, canPost: true,
  isForum: false, unreadCount: 0, markedUnread: false, lastMessageAt: "1700000000000", lastMessagePreview: "Saved fixture message", lastMessageKind: "text",
};
const history: HistoryPage = {
  ownerContext: { accountId: "owner", sessionId: "a".repeat(32), contextToken: "b".repeat(32) },
  moreOlder: false, moreNewer: false,
  items: [{ kind: "message", message: { replyTo: null, rowKey: "1", messageId: "41", topicId: null, direction: "in",
    sentAt: "1700000000000", senderName: "Sample sender", text: "Saved fixture message", entities: [], mediaKind: null,
    edited: false, deleted: false, delivery: null } }],
};
if (flags.has("selection")) {
  const first = history.items[0];
  if (first.kind === "message") for (const index of [2, 3]) history.items.push({
    kind: "message", message: { ...first.message, rowKey: String(index), messageId: String(40 + index),
      text: `Fixture message ${index}`, sentAt: String(1700000000000 + index * 1000) },
  });
}
const recipients: ForwardRecipient[] = [
  { chatId: "alpha", title: "Shared name", kind: "group" },
  { chatId: "beta", title: "Shared name", kind: "dm" },
  { chatId: "gamma", title: "Project room <local>", kind: "channel" },
  ...Array.from({ length: 14 }, (_, index): ForwardRecipient => ({ chatId: "room-" + index, title: "Desk " + index, kind: "group" })),
];
let reviewSerial = 0;
const issued = new Map<string, { recipients: ForwardRecipient[]; count: number }>();
let mode: "partial" | "refused" | "reorder" | "lost" = "partial";
let holdBatch = false;
let locked = false;
let release: (() => void) | null = null;
const preferences = defaultPreferencesView();
if (flags.has("ru")) preferences.preferences.locale = "ru";
const ok = (value: unknown) => ({ ok: true, value: structuredClone(value) });
const adapter = createClient(async request => {
  calls.push(request);
  switch (request.method) {
    case "inventory": return ok(inventory);
    case "appLockActivity":
    case "getAppLock": return ok({ configured: flags.has("withLockBoundary"), locked, idleSeconds: 300, retryAfterMs: 0 });
    case "getAppPreferences": return ok(preferences);
    case "getGhostMode": return ok({ enabled: false, deliveryIncomplete: false, limitedPlatforms: [] });
    case "listChats": return ok(request.params.accountId === "owner" ? [chat] : []);
    case "listChatFolders": return ok({ accountId: "owner", context: null, status: "cached", items: [] });
    case "listRelationshipCategories": return ok({ revision: "0", categories: [] });
    case "history": return ok(history);
    case "listOutbox": return ok([]);
    case "getComposerDraft": return ok({ thread: request.params.thread, revision: "0".repeat(64), text: "",
      entities: [], replyMessageId: null, reply: null });
    case "reviewMessageForward": {
      const current = request.params.query === "desk" ? recipients.slice(3) : recipients;
      const context = (++reviewSerial).toString(16).padStart(32, "0");
      const messageId = request.params.selection.messageId;
      const messageIds = [messageId, ...(request.params.additionalSources ?? []).map(item => item.selection.messageId)];
      issued.set(context, { recipients: current, count: messageIds.length });
      return ok({ accountId: "owner", messageId, recipients: current, context, more: false,
        ...(messageIds.length > 1 ? { messageIds } : {}), ...(flags.has("selection") ? { canDropAuthor: true } : {}) });
    }
    case "forwardMessage": {
      const supplied = issued.get(request.params.context);
      issued.delete(request.params.context);
      return supplied?.recipients.some(row => row.chatId === request.params.targetChatId)
        ? ok(null) : { ok: false, error: { code: "conflict", message: "Invalid synthetic review" } };
    }
    case "forwardMessageToChats": {
      const { context, targetChatIds, messageCount } = request.params;
      const supplied = issued.get(context);
      issued.delete(context);
      if (!supplied || supplied.count !== (messageCount ?? 1) || targetChatIds.some(id => !supplied.recipients.some(row => row.chatId === id))) return { ok: false, error: { code: "conflict", message: "Invalid synthetic review" } };
      if (holdBatch) {
        holdBatch = false;
        await new Promise<void>(resolve => { release = resolve; });
      }
      if (mode === "lost") throw Error("synthetic transport loss");
      const items = targetChatIds.map((chatId, index) => {
        const status: ForwardStatus = index === 0 ? "sent" : index > 1 ? "notAttempted" : mode === "refused" ? "refused" : "unknown";
        return { chatId, status, ...(messageCount === undefined ? {} : {
          forwarded: status === "sent" ? messageCount : status === "unknown" ? 1 : 0,
        }) };
      });
      return ok({ items: mode === "reorder" ? items.reverse() : items });
    }
    default: return { ok: false, error: { code: "unsupported" } };
  }
}, async listener => { listeners.add(listener); return () => { listeners.delete(listener); }; });
// The same-mounted reset scenario has no app-lock boundary. Auth loss is
// separately exercised with the real boundary enabled.
const client: CoreClient = flags.has("withLockBoundary") ? adapter : {
  ...adapter, getAppLock: undefined, lockApp: undefined, unlockApp: undefined,
  configureAppLock: undefined, appLockActivity: undefined,
};
Object.assign(window, { batchForwardFixture: {
  calls: () => structuredClone(calls),
  next: (value: typeof mode, hold = false) => { mode = value; holdBatch = hold; },
  held: () => release !== null,
  release: () => { release?.(); release = null; },
  connected: (connected: boolean) => {
    inventory.accounts[0].state = connected ? "connected" : "disconnected";
    emit({ kind: "account", accountId: "owner" });
  },
  lifecycle: () => emit({ kind: "accountActivityReset", accountId: "owner" }),
  clearHistory: () => emit({ kind: "historyClear", accountId: "owner", chatId: "source" }),
  reauthenticate: () => {
    inventory.accounts[0].state = "auth_required";
    emit({ kind: "account", accountId: "owner" });
  },
  reset: () => emit({ kind: "reset" }),
  locked: () => { locked = true; emit({ kind: "appLockChanged" }); },
} });
createRoot(document.getElementById("root")!).render(<App client={client} />);
