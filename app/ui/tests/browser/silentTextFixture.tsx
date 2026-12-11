import { createRoot } from "react-dom/client";
import { App } from "../../src/App";
import { createClient } from "../../src/core/adapters/client";
import type { ChatSummary, CoreChange, CoreRequest, FileStage, HistoryPage, Inventory, OutboxItem, ThreadKey } from "../../src/core";
import type { ComposerDraftView } from "../../src/core/composerDraft";
import { defaultPreferencesView } from "../../src/preferences/model";
import "../../src/styles.css";

const flags = new URLSearchParams(location.search);
const listeners = new Set<(change: CoreChange) => void>();
const emit = (change: CoreChange) => listeners.forEach(listener => listener(change));
const calls: CoreRequest[] = [];
const schedule = flags.has("schedule");
const telegram = { accountId: "owner", chatId: "source", topicId: schedule ? "42" : null };
const max = { accountId: "other", chatId: "max-chat", topicId: null };
const inventory: Inventory = {
  plugins: [
    { pluginId: "telegram", name: "Telegram", brandColor: null, phase: "running",
      capabilities: { "send.silent": flags.has("objectCapability") ? {} : true, "send.entities": true, "polls.create": true,
        ...(schedule && !flags.has("noScheduleCap") ? { "send.schedule": true, scheduled: true } : {}) },
      authMethods: [], settingsSchema: null },
    { pluginId: "max", name: "MAX", brandColor: null, phase: "running",
      capabilities: schedule && !flags.has("noScheduleCap") ? { "send.schedule": true, "send.entities": true } : {},
      authMethods: [], settingsSchema: null },
  ],
  accounts: [
    { accountId: "owner", pluginId: "telegram", label: "Alpha", enabled: true, phase: "running", state: "connected", reconnecting: false },
    { accountId: "other", pluginId: "max", label: "Beta", enabled: true, phase: "running", state: "connected", reconnecting: false },
  ],
  mediaAccess: { saveCopy: false },
  composerAccess: { chooseFile: false, ...(flags.has("older") ? {} : { silentText: true as const }),
    ...(schedule && !flags.has("noScheduleSurface") ? { scheduleText: true as const } : {}) },
};
const makeChat = (thread: ThreadKey, title: string): ChatSummary => ({
  thread, title, kind: "dm", archived: false, pinned: false, muted: false, canPost: true, isForum: false, unreadCount: 0,
  markedUnread: false, lastMessageAt: "1700000000000", lastMessagePreview: "Saved fixture message", lastMessageKind: "text",
});
const owner = (thread: ThreadKey) => ({ accountId: thread.accountId, sessionId: "a".repeat(32), contextToken: "b".repeat(32) });
const history = (thread: ThreadKey): HistoryPage => ({
  ownerContext: owner(thread), moreOlder: false, moreNewer: false,
  items: [{ kind: "message", message: { replyTo: null, rowKey: "1", messageId: "41", topicId: thread.topicId, direction: "in",
    sentAt: "1700000000000", senderName: "Sample sender", text: "Saved fixture message", entities: [], mediaKind: null,
    edited: false, deleted: false, delivery: null } }],
});
const preferences = defaultPreferencesView();
if (flags.has("ru")) preferences.preferences.locale = "ru";
if (flags.has("ctrl")) preferences.preferences.sendWithCtrlEnter = true;
const draftValues = new Map<string, ComposerDraftView>();
const draftKey = (thread: ThreadKey) => JSON.stringify([thread.accountId, thread.chatId, thread.topicId]);
const draft = (thread: ThreadKey): ComposerDraftView => draftValues.get(draftKey(thread)) ?? {
  thread, revision: "0".repeat(64), text: "", entities: [], replyMessageId: null, reply: null,
};
let next: "accept" | "unsupported" | "lost" | "hold" | "holdLost" = "accept";
let releaseSend: (() => void) | null = null;
let releaseOutbox: (() => void) | null = null;
let holdOutbox = false;
let holdFile = false;
let releaseFile: (() => void) | null = null;
let hasFile = false;
let sent = 0;
const queued: { row: OutboxItem; text: string }[] = [];
const file: FileStage = {
  thread: telegram, sessionId: "1".repeat(32), stageId: "2".repeat(32), requestKey: "synthetic",
  state: "ready", name: "prepared.txt", bytes: "7", copiedBytes: "7", format: "other",
  outboxId: null, outboxRow: null, error: null,
};
const ok = (value: unknown) => ({ ok: true, value: structuredClone(value) });
const client = createClient(async request => {
  calls.push(request);
  switch (request.method) {
    case "inventory": return ok(inventory);
    case "getAppLock": return ok({ configured: false, locked: false, idleSeconds: 300, retryAfterMs: 0 });
    case "getAppPreferences": return ok(preferences);
    case "getGhostMode": return ok({ enabled: false, deliveryIncomplete: false, limitedPlatforms: [] });
    case "listChats": return ok(request.params.accountId === "owner" ? [makeChat(telegram, "Telegram fixture")] : [makeChat(max, "MAX fixture")]);
    case "listChatFolders": return ok({ accountId: request.params.accountId, context: null, status: "cached", items: [] });
    case "listRelationshipCategories": return ok({ revision: "0", categories: [] });
    case "history": return ok(history(request.params.thread));
    case "listFileStages": {
      if (holdFile && request.params.thread.accountId === "owner") {
        holdFile = false;
        await new Promise<void>(resolve => { releaseFile = resolve; });
      }
      return ok({ sessionId: file.sessionId, items: hasFile && request.params.thread.accountId === "owner" ? [file] : [],
        nextCursor: null, remainingRequestKeys: 8 });
    }
    case "listOutbox": {
      if (holdOutbox && request.params.thread.accountId === "owner") {
        holdOutbox = false;
        await new Promise<void>(resolve => { releaseOutbox = resolve; });
      }
      return ok(queued.filter(item => draftKey(item.row.thread) === draftKey(request.params.thread)).map(item => item.row));
    }
    case "listScheduledMessages": {
      if (!schedule) return { ok:false, error:{ code:"unsupported" } };
      return ok({ thread:request.params.thread, coverage:"complete", actionContext:null,
        items:queued.filter(item => item.row.thread.accountId === request.params.thread.accountId && item.row.state === "sent")
          .map(({ row,text }) => ({ scheduledId:row.scheduledMessageId, scheduledAt:row.scheduleAt,
            text, mediaKind:null, unsupportedReason:null, canManage:false })) });
    }
    case "getComposerDraft": return ok(draft(request.params.thread));
    case "saveComposerDraft": {
      const { thread, edit, expectedRevision } = request.params;
      const previous = draft(thread);
      if (previous.revision !== expectedRevision) return { ok: false, error: { code: "conflict" } };
      const revision = (BigInt("0x" + previous.revision) + 1n).toString(16).padStart(64, "0");
      const stored: ComposerDraftView = {
        thread, revision, text: edit.text, entities: edit.entities, replyMessageId: edit.replyMessageId,
        reply: edit.replyTo ? { ...edit.replyTo, preview: "Saved fixture message", previewLabel: null } : null,
      };
      draftValues.set(draftKey(thread), stored);
      return ok(stored);
    }
    case "enqueueText": {
      const mode = next;
      next = "accept";
      if (mode === "unsupported") return { ok: false, error: { code: "unsupported" } };
      if (mode === "lost") throw Error("synthetic transport loss");
      if (mode === "hold" || mode === "holdLost") await new Promise<void>(resolve => { releaseSend = resolve; });
      if (mode === "holdLost") throw Error("synthetic transport loss after original request");
      const accepted: OutboxItem = {
        thread: request.params.thread, kind: "sendText", id: "attempt-" + ++sent, state: "queued", outcomeUnknown: false,
        echoRowKey: null, nextAttemptAt: null, doneBytes: null, totalBytes: null,
        ...(request.params.scheduleAt ? { scheduleAt:request.params.scheduleAt } : {}),
      };
      if (accepted.scheduleAt) queued.push({ row:accepted, text:request.params.text });
      return ok(accepted);
    }
    default: return { ok: false, error: { code: "unsupported" } };
  }
}, async listener => { listeners.add(listener); return () => { listeners.delete(listener); }; });
Object.assign(window, { silentTextFixture: {
  calls: () => structuredClone(calls),
  next: (value: typeof next) => { next = value; },
  heldSend: () => releaseSend !== null,
  ownerDraft: () => draft(telegram).text,
  releaseSend: () => { releaseSend?.(); releaseSend = null; },
  scheduleOutcome: (mode: "sent" | "failed", id: string | null = "73") => {
    const newest = queued.at(-1);
    if (!newest) throw Error("Missing synthetic scheduled attempt");
    newest.row.state = mode;
    if (mode === "sent" && id !== null) newest.row.scheduledMessageId = id;
    else if (mode === "sent") delete newest.row.scheduledMessageId;
    else newest.row.outcomeUnknown = true;
    emit({ kind: "account", accountId: newest.row.thread.accountId });
  },
  revokeScheduleSource: () => emit({ kind: "accountVoiceCaptureReset", accountId: "owner" }),
  pauseOutbox: () => { holdOutbox = true; emit({ kind: "account", accountId: "owner" }); },
  heldOutbox: () => releaseOutbox !== null,
  releaseOutbox: () => { releaseOutbox?.(); releaseOutbox = null; },
  file: (value: boolean, hold = false) => { hasFile = value; holdFile = hold; emit({ kind: "account", accountId: "owner" }); },
  heldFile: () => releaseFile !== null,
  releaseFile: () => { releaseFile?.(); releaseFile = null; },
} });
createRoot(document.getElementById("root")!).render(<App client={client} />);
