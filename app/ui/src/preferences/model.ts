import { sameChatAppearance, validChatAppearance, type ChatAppearance } from "./appearance";
import { isThemeId,type ThemeId } from "./palettes";
export interface NotificationPreferences {enabled:boolean;reactions:boolean;sound:boolean;excludedAccounts:string[]}
export interface AppPreferences {
  theme: ThemeId; accent: string; incomingBubble: string | null; outgoingBubble: string | null; locale: "en" | "ru"; notifications:NotificationPreferences;
  appearance?: ChatAppearance;
  streamerMode?: boolean;
}
export interface PreferencesView { revision: string; preferences: AppPreferences }
export const defaultPreferences: AppPreferences = {theme:"dark",accent:"#9dd6c4",incomingBubble:null,outgoingBubble:null,locale:"en",notifications:{enabled:true,reactions:true,sound:true,excludedAccounts:[]}};
export const defaultPreferencesView = ():PreferencesView => ({revision:"0",preferences:{...defaultPreferences}});
const object=(value:unknown):value is Record<string,unknown>=>value!==null&&typeof value==="object"&&!Array.isArray(value);
const exact=(value:Record<string,unknown>,keys:string[])=>Object.keys(value).length===keys.length&&keys.every(key=>Object.hasOwn(value,key));
export const rgb=(value:unknown):value is string=>typeof value==="string"&&/^#[0-9a-f]{6}$/.test(value);
export const revision=(value:unknown):value is string=>typeof value==="string"&&/^(0|[1-9]\d{0,19})$/.test(value)&&BigInt(value)<=18446744073709551615n;
export function validNotifications(value:unknown):value is NotificationPreferences {
  return object(value)&&exact(value,["enabled","reactions","sound","excludedAccounts"])
    &&typeof value.enabled==="boolean"&&typeof value.reactions==="boolean"&&typeof value.sound==="boolean"
    &&Array.isArray(value.excludedAccounts)&&value.excludedAccounts.length<=64
    &&value.excludedAccounts.every(id=>typeof id==="string"&&id.length>0&&new TextEncoder().encode(id).length<=256)
    &&new Set(value.excludedAccounts).size===value.excludedAccounts.length;
}
export function validPreferences(value:unknown):value is AppPreferences{
  if (!object(value)) return false;
  const keys = ["theme","accent","incomingBubble","outgoingBubble","locale","notifications"];
  if (Object.hasOwn(value, "appearance")) {
    if (!validChatAppearance(value.appearance)) return false;
    keys.push("appearance");
  }
  if (Object.hasOwn(value, "streamerMode")) {
    if (typeof value.streamerMode !== "boolean") return false;
    keys.push("streamerMode");
  }
  return exact(value, keys)&&isThemeId(value.theme)&&rgb(value.accent)
    &&(value.incomingBubble===null||rgb(value.incomingBubble))&&(value.outgoingBubble===null||rgb(value.outgoingBubble))
    &&(value.locale==="en"||value.locale==="ru")&&validNotifications(value.notifications)
    &&new TextEncoder().encode(JSON.stringify(value)).length<8192;
}
export function validPreferencesView(value:unknown):value is PreferencesView{
  return object(value)&&exact(value,["revision","preferences"])&&revision(value.revision)&&validPreferences(value.preferences)
    &&new TextEncoder().encode(JSON.stringify(value)).length<8192;
}
export function samePreferences(left:AppPreferences,right:AppPreferences){return left.theme===right.theme&&left.accent===right.accent
  &&left.incomingBubble===right.incomingBubble&&left.outgoingBubble===right.outgoingBubble&&left.locale===right.locale
  &&sameChatAppearance(left.appearance,right.appearance)
  &&(left.streamerMode??false)===(right.streamerMode??false)
  &&left.notifications.enabled===right.notifications.enabled&&left.notifications.reactions===right.notifications.reactions
  &&left.notifications.sound===right.notifications.sound&&left.notifications.excludedAccounts.length===right.notifications.excludedAccounts.length
  &&left.notifications.excludedAccounts.every(id=>right.notifications.excludedAccounts.includes(id));}

// Older desktop adapters and persisted payloads have only appearance fields.
export function normalizePreferencesView(value:unknown):PreferencesView|null {
  if(!object(value)||!object(value.preferences))return null;
  const normalized=Object.hasOwn(value.preferences,"notifications")?value:{...value,preferences:{...value.preferences,notifications:{...defaultPreferences.notifications,excludedAccounts:[]}}};
  return validPreferencesView(normalized)?normalized:null;
}
