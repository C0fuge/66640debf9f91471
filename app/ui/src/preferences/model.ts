import { isThemeId,type ThemeId } from "./palettes";
export interface AppPreferences {
  theme: ThemeId; accent: string; incomingBubble: string | null; outgoingBubble: string | null; locale: "en" | "ru";
}
export interface PreferencesView { revision: string; preferences: AppPreferences }
export const defaultPreferences: AppPreferences = {theme:"dark",accent:"#9dd6c4",incomingBubble:null,outgoingBubble:null,locale:"en"};
export const defaultPreferencesView = ():PreferencesView => ({revision:"0",preferences:{...defaultPreferences}});
const object=(value:unknown):value is Record<string,unknown>=>value!==null&&typeof value==="object"&&!Array.isArray(value);
const exact=(value:Record<string,unknown>,keys:string[])=>Object.keys(value).length===keys.length&&keys.every(key=>Object.hasOwn(value,key));
export const rgb=(value:unknown):value is string=>typeof value==="string"&&/^#[0-9a-f]{6}$/.test(value);
export const revision=(value:unknown):value is string=>typeof value==="string"&&/^(0|[1-9]\d{0,19})$/.test(value)&&BigInt(value)<=18446744073709551615n;
export function validPreferences(value:unknown):value is AppPreferences{
  return object(value)&&exact(value,["theme","accent","incomingBubble","outgoingBubble","locale"])
    &&isThemeId(value.theme)&&rgb(value.accent)
    &&(value.incomingBubble===null||rgb(value.incomingBubble))&&(value.outgoingBubble===null||rgb(value.outgoingBubble))
    &&(value.locale==="en"||value.locale==="ru");
}
export function validPreferencesView(value:unknown):value is PreferencesView{
  return object(value)&&exact(value,["revision","preferences"])&&revision(value.revision)&&validPreferences(value.preferences)
    &&new TextEncoder().encode(JSON.stringify(value)).length<1024;
}
export function samePreferences(left:AppPreferences,right:AppPreferences){return left.theme===right.theme&&left.accent===right.accent
  &&left.incomingBubble===right.incomingBubble&&left.outgoingBubble===right.outgoingBubble&&left.locale===right.locale;}
