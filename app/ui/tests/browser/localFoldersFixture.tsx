import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "../../src/App";
import { createClient } from "../../src/core/adapters/client";
import type { ChatSummary, CoreChange, CoreRequest, Inventory, ThreadKey } from "../../src/core";
import { defaultPreferencesView } from "../../src/preferences/model";
import "../../src/styles.css";

const listeners = new Set<(change: CoreChange) => void>();
const emit = (kind: "localFolders" | "preferences") => listeners.forEach(callback => callback({ kind }));
const calls: CoreRequest[] = [];
const plugins = [{ pluginId: "telegram", name: "Telegram" }, { pluginId: "max", name: "MAX" }];
const inventory: Inventory = {
  plugins: plugins.map(plugin => ({ ...plugin, brandColor: null, phase: "running", capabilities: { read_receipts: true },
    authMethods: [], settingsSchema: null })),
  accounts: plugins.map(({ pluginId }) => ({ accountId: pluginId, pluginId, label: `${pluginId} account`, enabled: true,
    phase: "running", state: "connected", reconnecting: false })),
  mediaAccess: { saveCopy: false }, composerAccess: { chooseFile: false },
};
const chats: ChatSummary[] = inventory.accounts.map(account => ({
  thread: { accountId: account.accountId, chatId: "same-id", topicId: null }, title: `${account.pluginId} chat`,
  kind: "dm", archived: account.pluginId === "max", pinned: false, muted: false, canPost: true, isForum: false,
  unreadCount: 1, markedUnread: false, lastMessageAt: "1700000000000", lastMessagePreview: `private preview from ${account.pluginId}`,
  lastMessageKind: "text",
}));
const prefs = defaultPreferencesView();
prefs.preferences.markReadOnOpen = true;
let revision = 1;
let folders = [{ id: "shared", title: "Shared" }, { id: "keep", title: "Keep" }, { id: "drop", title: "Drop" }];
const members = new Set(chats.map(chat => `${chat.thread.accountId}:shared`));
const token = () => revision.toString(16).padStart(64, "0");
const definitions = () => ({ revision: token(), folders });
const membership = (thread: ThreadKey) => ({ thread, revision: token(), folderIds: folders.map(folder => folder.id)
  .filter(id => members.has(`${thread.accountId}:${id}`)) });
const ok = (value: unknown) => ({ ok: true, value: structuredClone(value) });
const failure = (code: "unsupported" | "conflict") => ({ ok: false, error: { code, message: "Fixture failure" } });
const client = createClient(async request => {
  calls.push(request);
  switch (request.method) {
    case "inventory": return ok(inventory);
    case "appLockActivity": case "getAppLock": return ok({ configured: false, locked: false, idleSeconds: 300, retryAfterMs: 0 });
    case "getAppPreferences": return ok(prefs);
    case "getGhostMode": return ok({ enabled: false, deliveryIncomplete: false, limitedPlatforms: [] });
    case "listRelationshipCategories": return ok({ revision: "0", categories: [] });
    case "listChats": return ok(chats.filter(chat => chat.thread.accountId === request.params.accountId));
    case "listChatFolders": return ok({ accountId: request.params.accountId, context: null, status: "cached", items: [] });
    case "listLocalFolders": return ok(definitions());
    case "saveLocalFolders": {
      if (request.params.revision !== token()) return failure("conflict");
      folders = request.params.folders.map((folder, index) => ({ ...folder, id: folder.id ?? `created-${index}` }));
      ++revision;
      emit("localFolders");
      return ok(definitions());
    }
    case "listLocalFolderChats": {
      const { folderId, cursor, query } = request.params;
      const matching = chats.filter(chat => members.has(`${chat.thread.accountId}:${folderId}`)
        && `${chat.title} ${chat.lastMessagePreview}`.includes(query));
      const index = cursor === null ? 0 : 1;
      return ok({ folderId, items: matching.slice(index, index + 1), nextCursor: matching.length > index + 1 ? "page-2" : null });
    }
    case "getLocalFolderMembership": return ok(membership(request.params.thread));
    case "setLocalFolderMembership": {
      const { revision: before, thread, folderId, member } = request.params;
      if (before !== token() || thread.chatId !== "same-id" || thread.topicId !== null) return failure("conflict");
      if (member) members.add(`${thread.accountId}:${folderId}`);
      else members.delete(`${thread.accountId}:${folderId}`);
      ++revision;
      emit("localFolders");
      return ok(membership(thread));
    }
    case "history": {
      const { accountId } = request.params.thread;
      const ownerContext = { accountId, sessionId: "a".repeat(32), contextToken: "b".repeat(32) };
      return ok({ ownerContext, moreOlder: false, moreNewer: false,
        readSelection: { ownerContext: { ...ownerContext, contextToken: "c".repeat(32) }, messageId: "42", rowKey: "1" },
        items: [{ kind: "message", message: { replyTo: null, rowKey: "1", messageId: "42", topicId: null, direction: "in",
          sentAt: "1700000000000", senderName: "Fixture", text: `Original ${accountId} history`, entities: [], mediaKind: null,
          edited: false, deleted: false, delivery: null } }] });
    }
    case "listOutbox": return ok([]);
    case "getComposerDraft": return ok({ thread: request.params.thread, revision: "0".repeat(64), text: "", entities: [], replyMessageId: null, reply: null });
    case "markConversationRead": return ok(null);
    default: return failure("unsupported");
  }
}, async callback => { listeners.add(callback); return () => { listeners.delete(callback); }; });

Object.assign(window, { localFolderFixture: {
  calls: () => calls,
  streamer(value: boolean) { prefs.preferences.streamerMode = value; prefs.revision = String(Number(prefs.revision) + 1); emit("preferences"); },
} });
createRoot(document.getElementById("root")!).render(<StrictMode><App client={client}/></StrictMode>);
