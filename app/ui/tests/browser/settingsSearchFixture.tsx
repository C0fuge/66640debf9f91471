import { createRoot } from "react-dom/client";
import { createClient } from "../../src/core/adapters/client";
import type { AppPreferences, CoreChange, CoreClient, CoreRequest, Inventory } from "../../src/core";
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
function publish(change: Partial<AppPreferences>) {
  preferences = { revision: String(BigInt(preferences.revision) + 1n), preferences: { ...preferences.preferences, ...change } };
  listeners.forEach(listener => listener({ kind: "preferences" }));
}
const ok = (value: unknown) => ({ ok: true, value: structuredClone(value) });
const adapted = createClient(async request => {
  calls.push(request);
  switch (request.method) {
    case "inventory": return ok(inventory);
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
const withoutExtras = new URLSearchParams(location.search).has("withoutExtras");
const client: CoreClient = withoutExtras ? {
  ...adapted, getGhostMode: undefined, setGhostMode: undefined,
  listRelationshipCategories: undefined, saveRelationshipCategories: undefined,
} : adapted;
Object.assign(window, { settingsSearchFixture: {
  calls: () => structuredClone(calls),
  preferences: () => structuredClone(preferences),
  externalPreferences: publish,
} });

function Harness() {
  const { t } = useLocale();
  const { store, state } = useAppPreferences();
  return <main className="hub">
    <header className="app-bar"><button type="button" className="app-settings-button" onClick={store.open} disabled={!state.ready}>{t("App settings")}</button></header>
    <AppSettings client={client}/>
  </main>;
}
createRoot(document.getElementById("root")!).render(<PreferencesProvider client={client}><Harness/></PreferencesProvider>);
