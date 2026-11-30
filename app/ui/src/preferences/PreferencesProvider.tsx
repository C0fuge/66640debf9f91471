import { createContext,useContext,useEffect,useLayoutEffect,useMemo,useSyncExternalStore,type ReactNode } from "react";
import type { CoreClient } from "../core";
import { LocaleProvider } from "../i18n";
import { defaultPreferences } from "./model";
import { PreferencesStore } from "./store";
import { applyTheme } from "./theme";
const Context=createContext<PreferencesStore|null>(null);
export function PreferencesProvider({client,children}:{client:CoreClient;children:ReactNode}){
  const store=useMemo(()=>new PreferencesStore(client),[client]);const state=useSyncExternalStore(store.subscribe,store.snapshot);
  useEffect(()=>store.connect(),[store]);
  const preferences=state.open?state.draft:state.committed?.preferences??defaultPreferences;
  useLayoutEffect(()=>applyTheme(preferences),[preferences]);
  return <Context.Provider value={store}><LocaleProvider locale={preferences.locale}>{children}</LocaleProvider></Context.Provider>;
}
export function useAppPreferences(){const store=useContext(Context);if(!store)throw Error("PreferencesProvider is missing");
  const state=useSyncExternalStore(store.subscribe,store.snapshot);return {store,state};}
