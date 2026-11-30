import { createContext,useContext,useMemo,type ReactNode } from "react";
import * as features from "./features";
const { featureMessages } = features;
export const localeSelectionReady = "featureLocaleComplete" in features && features.featureLocaleComplete === true;
import { shellMessages } from "./shell";
import type { Locale,MessageParams } from "./types";
export type { Locale,MessageCatalog,MessageParams } from "./types";
const messages = {...shellMessages,...featureMessages};
export type MessageKey = keyof typeof messages;
const Context=createContext<Locale>("en");
export function LocaleProvider({locale,children}:{locale:Locale;children:ReactNode}){
  return <Context.Provider value={locale}>{children}</Context.Provider>;
}
export function translate(locale:Locale,key:MessageKey,params:MessageParams={}){
  return messages[key][locale].replace(/\{([A-Za-z][A-Za-z0-9]*)\}/g,(literal:string,name:string)=>Object.hasOwn(params,name)?String(params[name]):literal);
}
// Only app-owned notice state belongs here. Never pass native/platform payloads,
// names, messages, bios or connector-provided labels to this static catalog.
export function renderAppNotice(locale:Locale,value:string){
  if(Object.hasOwn(messages,value))return messages[value as MessageKey][locale];
  return value;
}
export function useLocale(){
  const locale=useContext(Context);
  return useMemo(()=>({locale,t:(key:MessageKey,params?:MessageParams)=>translate(locale,key,params),
    renderNotice:(value:string)=>renderAppNotice(locale,value),
    formatDate:(value:Date|number,options?:Intl.DateTimeFormatOptions)=>new Intl.DateTimeFormat(locale==="ru"?"ru-RU":"en-US",options).format(value),
    formatNumber:(value:number|bigint,options?:Intl.NumberFormatOptions)=>new Intl.NumberFormat(locale==="ru"?"ru-RU":"en-US",options).format(value),
  }),[locale]);
}
