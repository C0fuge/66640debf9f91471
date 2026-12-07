import { createContext,useContext,useEffect,useLayoutEffect,useMemo,useSyncExternalStore,type ReactNode } from "react";
import type { CoreClient } from "../core";
import { LocaleProvider } from "../i18n";
import { defaultPreferences } from "./model";
import type { PaletteMode } from "./palettes";
import { PreferencesStore } from "./store";
import { applyTheme } from "./theme";
const Context = createContext<{store: PreferencesStore; system: PaletteMode} | null>(null);
const systemQuery = () => typeof window === "undefined" ? undefined : window.matchMedia?.("(prefers-color-scheme: light)");
const systemSnapshot = (): PaletteMode => systemQuery()?.matches ? "light" : "dark";
const defaultSystem = (): PaletteMode => "dark";
function subscribeToSystem(listener: () => void) {
  const query = systemQuery();
  query?.addEventListener("change", listener);
  return () => query?.removeEventListener("change", listener);
}
export function PreferencesProvider({client,children}:{client:CoreClient;children:ReactNode}){
  const store=useMemo(()=>new PreferencesStore(client),[client]);const state=useSyncExternalStore(store.subscribe,store.snapshot);
  useEffect(()=>store.connect(),[store]);
  const preferences=state.open?state.draft:state.committed?.preferences??defaultPreferences;
  const system = useSyncExternalStore(subscribeToSystem, systemSnapshot, defaultSystem);
  const paletteSystem = preferences.theme === "system" ? system : "dark";
  const context = useMemo(() => ({store, system: paletteSystem}), [store, paletteSystem]);
  useLayoutEffect(() => applyTheme(preferences, paletteSystem), [preferences, paletteSystem]);
  return <Context.Provider value={context}><LocaleProvider locale={preferences.locale}>{children}</LocaleProvider></Context.Provider>;
}
export function useAppPreferences() {
  const context = useContext(Context);
  if (!context) throw Error("PreferencesProvider is missing");
  const {store, system} = context;
  const state = useSyncExternalStore(store.subscribe, store.snapshot);
  return {store, state, system};
}
