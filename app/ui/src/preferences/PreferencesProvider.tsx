import { createContext,useContext,useEffect,useLayoutEffect,useMemo,useSyncExternalStore,type ReactNode } from "react";
import type { CoreClient } from "../core";
import { LocaleProvider } from "../i18n";
import { defaultPreferences } from "./model";
import { defaultChatAppearance, type ChatAppearance } from "./appearance";
import type { PaletteMode } from "./palettes";
import { PreferencesStore } from "./store";
import { applyTheme } from "./theme";
const Context = createContext<{store: PreferencesStore; system: PaletteMode; appearance: ChatAppearance; streamerMode:boolean; sendWithCtrlEnter:boolean; trackLastSeen:boolean; client: CoreClient} | null>(null);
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
  const appearance = preferences.appearance ?? defaultChatAppearance;
  const streamerMode = !state.committed || (!state.open && !state.ready)
    || preferences.streamerMode === true || (state.saving && state.draft.streamerMode === true);
  const sendWithCtrlEnter = state.committed?.preferences.sendWithCtrlEnter === true;
  const trackLastSeen = state.ready && !streamerMode && state.committed?.preferences.trackLastSeen === true;
  const context = useMemo(() => ({store, system: paletteSystem, appearance, streamerMode, sendWithCtrlEnter, trackLastSeen, client}),
    [store, paletteSystem, appearance, streamerMode, sendWithCtrlEnter, trackLastSeen, client]);
  useLayoutEffect(() => applyTheme(preferences, paletteSystem), [preferences, paletteSystem]);
  return <Context.Provider value={context}><LocaleProvider locale={preferences.locale}>{children}</LocaleProvider></Context.Provider>;
}
export function useAppPreferences() {
  const context = useContext(Context);
  if (!context) throw Error("PreferencesProvider is missing");
  const {store, system,client} = context;
  const state = useSyncExternalStore(store.subscribe, store.snapshot);
  return {store, state, system,client};
}

export function useChatAppearance() {
  return useContext(Context)?.appearance ?? defaultChatAppearance;
}

export function useStreamerMode() {
  return useContext(Context)?.streamerMode ?? false;
}

export function useSendWithCtrlEnter() {
  return useContext(Context)?.sendWithCtrlEnter ?? false;
}

export function useTrackLastSeen() {
  return useContext(Context)?.trackLastSeen ?? false;
}
