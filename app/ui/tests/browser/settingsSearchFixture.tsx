import { createRoot } from "react-dom/client";
import { AppLockBoundary } from "../../src/components/AppLock";
import { createClient } from "../../src/core/adapters/client";
import { createNativeClient } from "../../src/core/adapters/native";
import type { AppPreferences, CacheCategory, CacheUsage, CoreChange, CoreClient, CoreRequest, Inventory } from "../../src/core";
import type { DownloadDestination } from "../../src/core/downloadDestination";
import type { NativeDatabaseBackup } from "../../src/core/databaseBackup";
import { useLocale } from "../../src/i18n";
import { AppSettings } from "../../src/preferences/AppSettings";
import { PreferencesProvider, useAppPreferences } from "../../src/preferences/PreferencesProvider";
import { defaultPreferencesView } from "../../src/preferences/model";
import "../../src/styles.css";

const listeners = new Set<(change: CoreChange) => void>();
const calls: CoreRequest[] = [];
const inventory: Inventory = {
  accounts: [{ accountId: "private-alpha", pluginId: "fixture", label: "Private account label",
    enabled: true, phase: "stopped", state: "disconnected", reconnecting: false }],
  plugins: [{ pluginId: "fixture", name: "Fixture", brandColor: null, phase: "stopped", capabilities: {},
    authMethods: [], settingsSchema: null }],
  mediaAccess: { saveCopy: false },
  composerAccess: { chooseFile: false },
};
let preferences = defaultPreferencesView();
const storageOptions = new URLSearchParams(location.search);
if (storageOptions.has("ru")) preferences.preferences.locale = "ru";
const appLock = { configured: storageOptions.get("appLock") === "configured", locked: false, idleSeconds: 0, retryAfterMs: 0 };
let download: DownloadDestination = { askEveryTime: true, folder: null, chooseFolder: !storageOptions.has("browserStorage") };
let chooseDownloadOutcome: "choose" | "cancel" | "fail" = "choose";
let backupOutcome: "success" | "cancel" | "fail" | "unsynced" | "lost" = "success";
const backupCalls: { method: keyof NativeDatabaseBackup; params: Record<string, unknown> }[] = [];
const cacheColumns = { thumbnails: "thumbnailsBytes", downloads: "downloadsBytes", profilePhotos: "profilePhotosBytes" } as const;
const extraCacheBytes = 512 * 1024;
const cacheUsage: CacheUsage = {
  thumbnailsBytes: "1024", downloadsBytes: "2097152", profilePhotosBytes: "32",
  totalBytes: String(1024 + 2097152 + 32 + extraCacheBytes),
  folders: [{ accountId: "private-alpha", name: "Synthetic account" }], remaining: 0,
};
function clearCache(category: CacheCategory) {
  cacheUsage[cacheColumns[category]] = "0";
  cacheUsage.totalBytes = String(Object.values(cacheColumns).reduce((total, key) => total + Number(cacheUsage[key]), extraCacheBytes));
  return cacheUsage;
}
function publish(change: Partial<AppPreferences>) {
  preferences = { revision: String(BigInt(preferences.revision) + 1n), preferences: { ...preferences.preferences, ...change } };
  listeners.forEach(listener => listener({ kind: "preferences" }));
}
const ok = (value: unknown) => ({ ok: true, value: structuredClone(value) });
const nativeBackup = createNativeClient(async (command, args) => {
  if (command !== "database_backup_request" || Object.keys(args).length !== 1 || typeof args.raw !== "string") throw Error("Unexpected native backup command");
  const call = JSON.parse(args.raw) as (typeof backupCalls)[number];
  backupCalls.push(call);
  if (backupOutcome === "lost") throw Error("Synthetic lost acknowledgement");
  if (backupOutcome === "fail") return { ok: false, error: { code: "unavailable" } };
  if (backupOutcome === "cancel") return ok({ status: "cancelled" });
  const directorySynced = backupOutcome !== "unsynced";
  return call.method === "createDatabaseBackup" || call.method === "createIndexedCacheBackup" || call.method === "createProfileArchive"
    ? ok({ status: "created", directorySynced })
    : ok({ status: "restored", directoryName: "contact-hub-restored-0123456789abcdef", directorySynced });
});
const adapted = createClient(async request => {
  calls.push(request);
  switch (request.method) {
    case "inventory": return ok(inventory);
    case "getAppLock":
    case "appLockActivity": return ok(appLock);
    case "getCacheUsage": return ok(cacheUsage);
    case "clearMediaCache": return ok(clearCache(request.params.category));
    case "getDownloadDestination": return ok(download);
    case "chooseDownloadFolder": {
      if (chooseDownloadOutcome === "fail") return { ok: false, error: { code: "unavailable" } };
      if (chooseDownloadOutcome === "choose") download = { ...download, folder: { name: "Fixture <downloads>", available: true } };
      return ok(download);
    }
    case "clearDownloadFolder":
      download = { ...download, folder: null };
      return ok(download);
    case "setAskDownloadPath":
      download = { ...download, askEveryTime: request.params.enabled };
      return ok(download);
    case "getAppPreferences": return ok(preferences);
    case "saveAppPreferences": {
      if (request.params.expectedRevision !== preferences.revision) return { ok: false, error: { code: "conflict" } };
      publish(request.params.preferences);
      return ok(preferences);
    }
    case "getGhostMode": return ok({ enabled: false, deliveryIncomplete: false, limitedPlatforms: [] });
    case "listRelationshipCategories":
      return ok({ revision: "1", categories: [{ id: "1", name: "Sample category", color: null, rule: "notify", quietHours: null }] });
    default: return { ok: false, error: { code: "unsupported" } };
  }
}, async listener => { listeners.add(listener); return () => { listeners.delete(listener); }; });
const withoutExtras = storageOptions.has("withoutExtras");
const folderOpens: string[] = [];
const destinationOps = storageOptions.has("desktopStorage") ? adapted : {
  ...adapted, getDownloadDestination: undefined, chooseDownloadFolder: undefined, clearDownloadFolder: undefined, setAskDownloadPath: undefined,
};
const backupOps = storageOptions.has("desktopStorage") && !storageOptions.has("browserStorage") ? {
  createDatabaseBackup: nativeBackup.createDatabaseBackup, restoreDatabaseBackup: nativeBackup.restoreDatabaseBackup,
  ...(storageOptions.has("indexedArchive") ? { createIndexedCacheBackup: nativeBackup.createIndexedCacheBackup,
    restoreIndexedCacheBackup: nativeBackup.restoreIndexedCacheBackup } : {}),
  ...(storageOptions.has("profileArchive") ? { createProfileArchive: nativeBackup.createProfileArchive,
    restoreProfileArchive: nativeBackup.restoreProfileArchive,
    restoreProfileArchiveWithSignInData: nativeBackup.restoreProfileArchiveWithSignInData } : {}),
} : {};
const client: CoreClient = withoutExtras ? {
  ...destinationOps, getGhostMode: undefined, setGhostMode: undefined,
  listRelationshipCategories: undefined, saveRelationshipCategories: undefined,
  getCacheUsage: undefined, clearMediaCache: undefined,
} : { ...destinationOps, ...backupOps, async showAccountCacheFolder(accountId) { folderOpens.push(accountId); } };
Object.assign(window, { settingsSearchFixture: {
  calls: () => structuredClone(calls),
  folderOpens: () => [...folderOpens],
  preferences: () => structuredClone(preferences),
  externalPreferences: publish,
  chooseDownloadOutcome: (outcome: typeof chooseDownloadOutcome) => { chooseDownloadOutcome = outcome; },
  backupOutcome: (outcome: typeof backupOutcome) => { backupOutcome = outcome; },
  backupCalls: () => structuredClone(backupCalls),
  markDownloadUnavailable: () => {
    if (download.folder) download = { ...download, folder: { ...download.folder, available: false } };
    listeners.forEach(listener => listener({ kind: "preferences" }));
  },
} });

function Harness() {
  const { t } = useLocale();
  const { store, state } = useAppPreferences();
  return <main className="hub">
    <header className="app-bar"><button type="button" className="app-settings-button" onClick={store.open} disabled={!state.ready}>{t("App settings")}</button></header>
    <AppSettings client={client}/>
  </main>;
}
const harness = <PreferencesProvider client={client}><Harness/></PreferencesProvider>;
createRoot(document.getElementById("root")!).render(storageOptions.has("appLock")
  ? <AppLockBoundary client={client}>{harness}</AppLockBoundary> : harness);
