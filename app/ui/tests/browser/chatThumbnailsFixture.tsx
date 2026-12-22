import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "../../src/App";
import { createClient } from "../../src/core/adapters/client";
import type { CachedMediaDescriptor, ChatSummary, CoreChange, CoreRequest, Inventory } from "../../src/core";
import { blobMediaSource } from "../../src/core/mediaSource";
import type { ChatThumbnail } from "../../src/core/chatThumbnails";
import { defaultPreferencesView } from "../../src/preferences/model";
import "../../src/styles.css";

type Gate = "open" | "source" | "close" | "snapshot";
const flags = new URLSearchParams(location.search);
const preferences = defaultPreferencesView();
if (flags.has("ru")) preferences.preferences.locale = "ru";
if (flags.has("streamer")) preferences.preferences.streamerMode = true;
let locked = false;
let photoRevision: string | null = "a".repeat(64);
let gate: Gate | null = flags.has("holdOpen") ? "open" : flags.has("holdSource") ? "source" : flags.has("holdClose") ? "close" : null;
const pending = new Map<Gate, () => void>();
const listeners = new Set<(change: CoreChange) => void>();
const emit = (change: CoreChange) => listeners.forEach(listener => listener(change));
const calls: CoreRequest[] = [];
const sources: { id: string; url?: string }[] = [];
const lane: string[] = [];
const inventory: Inventory = {
  plugins: [{ pluginId: "telegram", name: "Telegram", brandColor: null, phase: "running",
    capabilities: null, authMethods: [], settingsSchema: null }],
  accounts: [
    { accountId: "owner", pluginId: "telegram", label: "Alpha", enabled: true, phase: "running", state: "connected", reconnecting: false },
    { accountId: "other", pluginId: "telegram", label: "Beta", enabled: false, phase: "stopped", state: "disconnected", reconnecting: false },
  ],
  mediaAccess: { saveCopy: false }, composerAccess: { chooseFile: false },
};
function chat(chatId: string, thumbnail?: ChatThumbnail, accountId = "owner"): ChatSummary {
  return {
    thread: { accountId, chatId, topicId: null }, title: "Fixture " + chatId, kind: "group",
    archived: chatId === "archive", pinned: false, muted: false, canPost: true, isForum: false,
    unreadCount: chatId === "photo" ? 5 : 0, markedUnread: false,
    lastMessageAt: "1700000000000", lastMessagePreview: "Saved caption " + chatId, lastMessageKind: thumbnail?.kind ?? "text",
    ...(thumbnail ? { lastMessageThumbnail: thumbnail } : {}),
  };
}
const thumb = (id: number, kind: ChatThumbnail["kind"], revision = "a".repeat(64)): ChatThumbnail =>
  ({ messageId: String(100 + id), rowKey: String(id), revision, kind });
const rows = (accountId: string) => {
  if (accountId !== "owner") return [chat("photo", thumb(1, "photo", "c".repeat(64)), accountId)];
  const photo = chat("photo", photoRevision ? thumb(1, "photo", photoRevision) : undefined);
  if (flags.has("single")) return [photo];
  if (flags.has("reentry")) return [photo, ...Array.from({ length: 20 }, (_, index) => chat("plain-" + index))];
  const round = chat("round", thumb(2, "video_note"));
  if (flags.has("holdClose")) return [photo, round];
  return [
    photo,
    round,
    { ...chat("draft", thumb(3, "video")), draftPreview: "Unsent fixture" },
    { ...chat("service"), lastMessagePreview: "Sample Actor", lastMessageKind: "action:joined" },
    chat("miss", thumb(4, "gif")),
    chat("archive", thumb(5, "sticker")),
    ...Array.from({ length: 32 }, (_, index) => index === 6 ? chat("overscan", thumb(7, "video")) : chat("plain-" + index)),
    chat("bottom", thumb(6, "video")),
  ];
};
function gateAt(kind: Gate) {
  if (gate !== kind) return;
  gate = null;
  return new Promise<void>(resolve => { pending.set(kind, resolve); });
}

const canvas = document.createElement("canvas");
canvas.width = 8; canvas.height = 6;
const context = canvas.getContext("2d")!;
context.fillStyle = "#b02922";
context.fillRect(0, 0, 8, 6);
const png = new Promise<Blob>(resolve => canvas.toBlob(blob => resolve(blob!), "image/png"));
const malformedPNG = new Blob(["broken png"], { type: "image/png" });
let serial = 0;
const ok = (value: unknown) => ({ ok: true, value: structuredClone(value) });
const refused = { ok: false, error: { code: "unsupported", message: "Synthetic refusal" } };
const client = createClient(async request => {
  calls.push(request);
  switch (request.method) {
    case "inventory": return ok(inventory);
    case "getAppLock": return ok({ configured: true, locked, idleSeconds: 300, retryAfterMs: 0 });
    case "appLockActivity": return ok({ configured: true, locked, idleSeconds: 300, retryAfterMs: 0 });
    case "getAppPreferences": return ok(preferences);
    case "getGhostMode": return ok({ enabled: true, deliveryIncomplete: false, limitedPlatforms: [] });
    case "listChats": {
      const current = rows(request.params.accountId);
      await gateAt("snapshot");
      return ok(current);
    }
    case "listChatFolders": return ok({ accountId: request.params.accountId, context: "folder-context", status: "cached",
      items: [{ folderId: "1", title: "Camera", emoticon: null, position: "1", kind: "custom", matching: "generic", isShared: false }] });
    case "listFolderChats": {
      const { accountId, folderId, context, query } = request.params;
      const selection = rows(accountId).filter(row => row.thread.chatId === "round");
      return ok({ accountId, folderId, context, query, items: selection.map(chat => ({ chat, folderPinned: false })),
        stats: { known: String(selection.length), unknown: "0", missingExplicit: "0" }, truncated: false });
    }
    case "listRelationshipCategories":
      return ok({ revision: "0", categories: [{ id: "1", name: "Sample label", color: null, rule: "notify", quietHours: null }] });
    case "listRelationshipChats": return ok(rows(request.params.accountId).filter(row => row.thread.chatId === "photo"));
    case "history": {
      const { thread } = request.params;
      const withPhoto = flags.has("history") && thread.chatId === "photo";
      return ok({ items: withPhoto ? [{kind: "message", message: {
        rowKey: flags.has("mismatch") ? "2" : "1", messageId: "101", topicId: null, direction: "in", senderName: "Photo sender",
        sentAt: "1700000000000", text: "Saved photo caption", entities: [], mediaKind: "photo", deleted: false, edited: false,
        delivery: null, replyTo: null, attachment: { kind: "photo", name: "fixture.jpg", mime: "image/jpeg", bytes: "1024",
          width: 8, height: 6, durationSeconds: null, hasSpoiler: flags.has("spoiler") },
      }}] : [], moreOlder: false, moreNewer: false, ...(withPhoto ? {
        ownerContext: { accountId: thread.accountId, sessionId: "a".repeat(32), contextToken: "b".repeat(32) },
        historyGeneration: "1:0",
      } : {}) });
    }
    case "getComposerDraft": return ok({ thread: request.params.thread, revision: "0".repeat(64), text: "", entities: [], replyMessageId: null, reply: null });
    case "listOutbox": return ok([]);
    case "openCachedMedia": {
      const { thread, selection } = request.params;
      if (thread.chatId !== "photo" || selection.messageId !== "101" || selection.rowKey !== "1"
        || selection.ownerContext.accountId !== thread.accountId || flags.has("spoiler")) return refused;
      return ok({ sessionId: (++serial).toString(16).padStart(32, "0"), kind: "image",
        mime: "image/png", byteLength: String((await png).size) });
    }
    case "openChatThumbnail": {
      const { thread } = request.params;
      lane.push("open:" + thread.chatId);
      await gateAt("open");
      if (thread.chatId === "miss") return ok(null);
      const descriptor: CachedMediaDescriptor = { sessionId: (++serial).toString(16).padStart(32, "0"), kind: "image",
        mime: "image/png", byteLength: String(flags.has("badImage") ? malformedPNG.size : (await png).size) };
      if (flags.has("forgedDescriptor")) return ok({ ...descriptor, url: "https://invalid.example/supplied-url" });
      return ok(descriptor);
    }
    case "closeCachedMedia": {
      await gateAt("close");
      lane.push("closed:" + request.params.sessionId);
      return ok(null);
    }
    default: return refused;
  }
}, async listener => { listeners.add(listener); return () => { listeners.delete(listener); }; });
const browserClient = {
  ...client,
  async cachedMediaSource(descriptor: CachedMediaDescriptor) {
    const read: (typeof sources)[number] = { id: descriptor.sessionId };
    sources.push(read);
    await gateAt("source");
    if (flags.has("forgedResource")) return { url: "https://invalid.example/supplied-url", dispose() { throw Error("Must not call this"); } };
    const source = blobMediaSource(descriptor, flags.has("badImage") ? malformedPNG : await png);
    read.url = source.url;
    return source;
  },
};

Object.assign(window, { thumbnails: {
  requests: () => structuredClone(calls.filter(call => call.method === "openChatThumbnail" || call.method === "closeCachedMedia")),
  sources: () => structuredClone(sources),
  lane: () => [...lane],
  typing: (active: boolean) => emit({ kind: "chatActivity", accountId: "owner", chatId: "photo", topicId: null, userId: "42",
    ...(active ? { action: "typing", expiresAt: String(Date.now() + 5000) } as const : { action: "cancel", expiresAt: null } as const) }),
  gate: (value: Gate) => { gate = value; },
  pending: (kind: Gate) => pending.has(kind),
  release: (kind: Gate) => {
    const held = pending.get(kind);
    pending.delete(kind);
    held?.();
  },
  rotate: (revision: string | null) => { photoRevision = revision; },
  observe: emit,
  streamer: () => {
    preferences.revision = String(Number(preferences.revision) + 1);
    preferences.preferences.streamerMode = true;
    emit({ kind: "preferences" });
  },
  lock: () => { locked = true; emit({ kind: "appLockChanged" }); },
} });
createRoot(document.getElementById("root")!).render(<StrictMode><App client={browserClient} /></StrictMode>);
