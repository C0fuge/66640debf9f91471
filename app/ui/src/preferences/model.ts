import { sameChatAppearance, validChatAppearance, type ChatAppearance } from "./appearance";
import { isThemeId,type ThemeId } from "./palettes";
export interface QuietHours { enabled: boolean; start: string; end: string }
export interface NotificationChatKinds { privateChats: boolean; groups: boolean; channels: boolean }
export interface NotificationPreferences {
  enabled: boolean;
  reactions: boolean;
  sound: boolean;
  excludedAccounts: string[];
  quietHours?: QuietHours;
  mentionMuted?: boolean;
  chatKinds?: NotificationChatKinds;
}
export const defaultQuietHours: QuietHours = { enabled: false, start: "22:00", end: "08:00" };
export const defaultNotificationChatKinds: NotificationChatKinds = { privateChats: true, groups: true, channels: true };
export const defaultTrayPreferences = {
  closeToTray: true, startHidden: false, escapeToTray: false, unreadBadge: true, countMuted: false,
};
export type TrayPreferences = typeof defaultTrayPreferences;
const trayKeys = Object.keys(defaultTrayPreferences) as (keyof TrayPreferences)[];
export const autoDownloadChatKinds = ["privateChats", "groups", "channels"] as const;
export const autoDownloadMediaKinds = ["photos", "videos", "files", "audio"] as const;
export const maximumAutoDownloadMiB = 4000;
export const defaultMediaCacheMiB = 512;
export const maximumMediaCacheMiB = 100_000;
export const validMediaCacheMiB = (value: unknown): value is number =>
  typeof value === "number" && Number.isInteger(value) && value >= 0 && value <= maximumMediaCacheMiB;
export type AutoDownloadPreferences = Record<typeof autoDownloadChatKinds[number], Record<typeof autoDownloadMediaKinds[number], number>>;
export const defaultAutoDownloadPreferences: AutoDownloadPreferences = {
  privateChats: { photos: 0, videos: 0, files: 0, audio: 0 },
  groups: { photos: 0, videos: 0, files: 0, audio: 0 },
  channels: { photos: 0, videos: 0, files: 0, audio: 0 },
};
export interface AppPreferences {
  theme: ThemeId; accent: string; incomingBubble: string | null; outgoingBubble: string | null; locale: "en" | "ru"; notifications:NotificationPreferences;
  appearance?: ChatAppearance;
  streamerMode?: boolean;
  sendWithCtrlEnter?: boolean;
  markReadOnOpen?: boolean;
  trackLastSeen?: boolean;
  tray?: TrayPreferences;
  autoDownload?: AutoDownloadPreferences;
  mediaCacheMiB?: number;
}
export interface PreferencesView { revision: string; preferences: AppPreferences }
export const defaultPreferences: AppPreferences = {theme:"dark",accent:"#9dd6c4",incomingBubble:null,outgoingBubble:null,locale:"en",notifications:{enabled:true,reactions:true,sound:true,excludedAccounts:[]}};
export const defaultPreferencesView = ():PreferencesView => ({revision:"0",preferences:{...defaultPreferences}});
const object=(value:unknown):value is Record<string,unknown>=>value!==null&&typeof value==="object"&&!Array.isArray(value);
const exact=(value:Record<string,unknown>,keys:readonly string[])=>Object.keys(value).length===keys.length&&keys.every(key=>Object.hasOwn(value,key));
export const rgb=(value:unknown):value is string=>typeof value==="string"&&/^#[0-9a-f]{6}$/.test(value);
export const revision=(value:unknown):value is string=>typeof value==="string"&&/^(0|[1-9]\d{0,19})$/.test(value)&&BigInt(value)<=18446744073709551615n;
export const validNotificationTime = (value: unknown): value is string =>
  typeof value === "string" && value.length === 5 && /^(?:[01][0-9]|2[0-3]):[0-5][0-9]$/.test(value);

export function validAutoDownloadLimit(value: unknown): value is number {
  return typeof value === "number" && Number.isInteger(value) && value >= 0 && value <= maximumAutoDownloadMiB;
}

function validAutoDownload(value: unknown): value is AutoDownloadPreferences {
  return object(value) && exact(value, autoDownloadChatKinds) && autoDownloadChatKinds.every(chat => {
    const limits = value[chat];
    return object(limits) && exact(limits, autoDownloadMediaKinds) && autoDownloadMediaKinds.every(media => validAutoDownloadLimit(limits[media]));
  });
}

export function validNotifications(value:unknown):value is NotificationPreferences {
  if (!object(value)) return false;
  const keys = ["enabled", "reactions", "sound", "excludedAccounts"];
  if (Object.hasOwn(value, "quietHours")) {
    const hours = value.quietHours;
    if (!object(hours) || !exact(hours, ["enabled", "start", "end"]) || typeof hours.enabled !== "boolean"
      || !validNotificationTime(hours.start) || !validNotificationTime(hours.end)) return false;
    keys.push("quietHours");
  }
  if (Object.hasOwn(value, "mentionMuted")) {
    if (typeof value.mentionMuted !== "boolean") return false;
    keys.push("mentionMuted");
  }
  if (Object.hasOwn(value, "chatKinds")) {
    const kinds = value.chatKinds;
    if (!object(kinds) || !exact(kinds, ["privateChats", "groups", "channels"])
      || !Object.values(kinds).every(choice => typeof choice === "boolean")) return false;
    keys.push("chatKinds");
  }
  return exact(value, keys)&&typeof value.enabled==="boolean"&&typeof value.reactions==="boolean"&&typeof value.sound==="boolean"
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
  if (Object.hasOwn(value, "tray")) {
    const tray = value.tray;
    if (!object(tray) || !exact(tray, trayKeys) || !trayKeys.every(key => typeof tray[key] === "boolean")) return false;
    keys.push("tray");
  }
  if (Object.hasOwn(value, "autoDownload")) {
    if (!validAutoDownload(value.autoDownload)) return false;
    keys.push("autoDownload");
  }
  if (Object.hasOwn(value, "mediaCacheMiB")) {
    if (!validMediaCacheMiB(value.mediaCacheMiB)) return false;
    keys.push("mediaCacheMiB");
  }
  for (const key of ["sendWithCtrlEnter", "markReadOnOpen", "trackLastSeen"]) {
    if (!Object.hasOwn(value, key)) continue;
    if (typeof value[key] !== "boolean") return false;
    keys.push(key);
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
export function samePreferences(left:AppPreferences,right:AppPreferences){
  const leftHours = left.notifications.quietHours ?? defaultQuietHours;
  const rightHours = right.notifications.quietHours ?? defaultQuietHours;
  const leftKinds = left.notifications.chatKinds ?? defaultNotificationChatKinds;
  const rightKinds = right.notifications.chatKinds ?? defaultNotificationChatKinds;
  const leftDownloads = left.autoDownload ?? defaultAutoDownloadPreferences;
  const rightDownloads = right.autoDownload ?? defaultAutoDownloadPreferences;
  return left.theme===right.theme&&left.accent===right.accent
  &&left.incomingBubble===right.incomingBubble&&left.outgoingBubble===right.outgoingBubble&&left.locale===right.locale
  &&sameChatAppearance(left.appearance,right.appearance)
  &&(left.mediaCacheMiB ?? defaultMediaCacheMiB) === (right.mediaCacheMiB ?? defaultMediaCacheMiB)
  &&(left.streamerMode??false)===(right.streamerMode??false)
  &&(left.sendWithCtrlEnter??false)===(right.sendWithCtrlEnter??false)
  &&(left.markReadOnOpen??false)===(right.markReadOnOpen??false)
  &&(left.trackLastSeen??false)===(right.trackLastSeen??false)
  &&trayKeys.every(key=>(left.tray??defaultTrayPreferences)[key]===(right.tray??defaultTrayPreferences)[key])
  &&autoDownloadChatKinds.every(chat => autoDownloadMediaKinds.every(media => leftDownloads[chat][media] === rightDownloads[chat][media]))
  &&left.notifications.enabled===right.notifications.enabled&&left.notifications.reactions===right.notifications.reactions
  &&(left.notifications.mentionMuted??false)===(right.notifications.mentionMuted??false)
  &&leftKinds.privateChats===rightKinds.privateChats&&leftKinds.groups===rightKinds.groups&&leftKinds.channels===rightKinds.channels
  &&leftHours.enabled===rightHours.enabled&&leftHours.start===rightHours.start&&leftHours.end===rightHours.end
  &&left.notifications.sound===right.notifications.sound&&left.notifications.excludedAccounts.length===right.notifications.excludedAccounts.length
  &&left.notifications.excludedAccounts.every(id=>right.notifications.excludedAccounts.includes(id));}

// Older desktop adapters and persisted payloads have only appearance fields.
export function normalizePreferencesView(value:unknown):PreferencesView|null {
  if(!object(value)||!object(value.preferences))return null;
  const normalized=Object.hasOwn(value.preferences,"notifications")?value:{...value,preferences:{...value.preferences,notifications:{...defaultPreferences.notifications,excludedAccounts:[]}}};
  return validPreferencesView(normalized)?normalized:null;
}
