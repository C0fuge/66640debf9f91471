import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "../../src/App";
import type { ChatSummary, CoreChange, CoreRequest, Inventory } from "../../src/core";
import { createClient } from "../../src/core/adapters/client";
import type { RelationshipCategory } from "../../src/core/relationshipCategories";
import { defaultPreferencesView } from "../../src/preferences/model";
import "../../src/styles.css";

const listeners = new Set<(change: CoreChange) => void>();
const changed = () => listeners.forEach(listener => listener({ kind: "relationshipCategories" }));
const accounts = ["Alpha", "Beta"];
const inventory: Inventory = {
  accounts: accounts.map(accountId => ({
    accountId, pluginId: "fixture", label: accountId, enabled: true, phase: "stopped", state: "disconnected", reconnecting: false,
  })),
  plugins: [{ pluginId: "fixture", name: "Fixture", brandColor: null, phase: "stopped", capabilities: {},
    authMethods: [], settingsSchema: null }],
  mediaAccess: { saveCopy: false },
  composerAccess: { chooseFile: false },
};
const chat = (accountId: string, key: "friend" | "other" | "archived"): ChatSummary => ({
  thread: { accountId, chatId: `${accountId}-${key}`, topicId: null },
  title: `${accountId} ${key}`, kind: "dm", archived: key === "archived", pinned: false, muted: false, canPost: true,
  lastMessageAt: null, lastMessagePreview: null, lastMessageKind: null, unreadCount: 0, markedUnread: false, isForum: false,
});
const rows = new Map(accounts.map(accountId => [accountId, [chat(accountId, "friend"), chat(accountId, "other"), chat(accountId, "archived")]]));
let categories: RelationshipCategory[] = [{ id: "1", name: "friends", color: "#65aadd", rule: "notify", quietHours: null }];
let revision = 1;
let nextId = 1;
const assignments = new Map<string, string[]>();
const revisions = new Map([["Alpha", "a".repeat(64)], ["Beta", "b".repeat(64)]]);
const person = (accountId: string, chatId?: string, userId?: string) =>
  chatId === `${accountId}-friend` || userId === "15" ? "shared" : chatId ?? JSON.stringify([accountId, userId]);
const calls: CoreRequest[] = [];
const catalog = () => ({ categories, revision: String(revision) });
const success = (value: unknown) => ({ ok: true, value: structuredClone(value) });
const failure = (code: string) => ({ ok: false, error: { code } });

const client = createClient(async request => {
  switch (request.method) {
    case "inventory": return success(inventory);
    case "getAppLock": return success({ configured: false, locked: false, idleSeconds: 300, retryAfterMs: 0 });
    case "getAppPreferences": return success(defaultPreferencesView());
    case "getGhostMode": return success({ enabled: false, deliveryIncomplete: false, limitedPlatforms: [] });
    case "listChats": return success(rows.get(request.params.accountId) ?? []);
    case "listChatFolders": return success({ accountId: request.params.accountId, context: null, status: "cached", items: [] });
    case "history": return success({ items: [], moreOlder: false, moreNewer: false, ownerContext: null });
    case "listRelationshipCategories": return success(catalog());
    case "saveRelationshipCategories": {
      calls.push(request);
      if (request.params.revision !== String(revision)) return failure("conflict");
      categories = request.params.categories.map(category => ({ ...category, id: category.id ?? String(++nextId) }));
      const liveIds = new Set(categories.map(category => category.id));
      for (const [personId, ids] of assignments) assignments.set(personId, ids.filter(id => liveIds.has(id)));
      revision++;
      changed();
      return success(catalog());
    }
    case "listPersonCategories":
    case "setPersonCategories": {
      const { accountId, chatId, userId } = request.params;
      const personId = person(accountId, chatId, userId);
      const categoryIds = assignments.get(personId) ?? [];
      const targetRevision = revisions.get(accountId);
      if (request.method === "listPersonCategories") return success({ categoryIds, targetRevision });
      calls.push(request);
      if (request.params.expectedTargetRevision !== targetRevision
        || JSON.stringify(request.params.expectedCategoryIds) !== JSON.stringify(categoryIds)) return failure("conflict");
      assignments.set(personId, request.params.categoryIds);
      changed();
      return success({ categoryIds: request.params.categoryIds, targetRevision });
    }
    case "listRelationshipChats":
      return success((rows.get(request.params.accountId) ?? []).filter(row =>
        (assignments.get(person(row.thread.accountId, row.thread.chatId)) ?? []).includes(request.params.categoryId)));
    default: return failure("unsupported");
  }
}, async listener => { listeners.add(listener); return () => { listeners.delete(listener); }; });
Object.assign(window, { relationshipFixture: {
  calls: () => structuredClone(calls),
  externalEdit: () => { ++revision; changed(); },
  rebind: (accountId: string) => { revisions.set(accountId, "f".repeat(64)); changed(); },
} });
createRoot(document.getElementById("root")!).render(<StrictMode><App client={client} /></StrictMode>);
