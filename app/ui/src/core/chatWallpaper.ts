import { closed } from "./groupCreate";
import type { ThreadKey } from "./index";

export const wallpaperPresets = ["dune", "lagoon", "orchard", "dusk", "ember", "slate", "honey", "tide", "thicket", "paper"] as const;
export type WallpaperPreset = typeof wallpaperPresets[number];
export const chatWallpaperMethods = ["getChatWallpaper", "setChatWallpaper", "chooseChatWallpaper"] as const;
export type ChatWallpaperMethod = typeof chatWallpaperMethods[number];
export type WallpaperThread = Omit<ThreadKey, "topicId"> & { topicId: null };
export interface WallpaperImage { mime: "image/png" | "image/jpeg" | "image/webp"; bytesBase64: string }
export interface ChatWallpaperView {
  thread: WallpaperThread;
  revision: string;
  preset: WallpaperPreset | null;
  image: WallpaperImage | null;
}
export interface ChatWallpaperChoice { thread: WallpaperThread; expectedRevision: string }
const imageLimit = 2 * 1024 * 1024;
export const validWallpaperPreset = (value: unknown): value is WallpaperPreset => wallpaperPresets.some(preset => value === preset);

function validId(value: unknown): value is string {
  return typeof value === "string" && value.length > 0 && value.length <= 256
    && !/[\uD800-\uDFFF]/u.test(value) && new TextEncoder().encode(value).length <= 256;
}
export function validWallpaperTarget(accountId: unknown, chatId: unknown): boolean {
  return validId(accountId) && validId(chatId) && !chatId.startsWith("local:");
}
function scope(value: unknown): value is WallpaperThread {
  return closed(value, ["accountId", "chatId", "topicId"])
    && validWallpaperTarget(value.accountId, value.chatId) && value.topicId === null;
}
function revision(value: unknown): value is string {
  return typeof value === "string" && /^[a-f0-9]{64}$/.test(value);
}
function validWallpaperImage(image: unknown): image is WallpaperImage {
  if (!closed(image, ["mime", "bytesBase64"]) || !["image/png", "image/jpeg", "image/webp"].some(mime => mime === image.mime)) return false;
  const encoded = image.bytesBase64;
  if (typeof encoded !== "string" || encoded.length < 4 || encoded.length % 4 !== 0 || encoded.length > Math.ceil(imageLimit / 3) * 4) return false;
  const padding = encoded.endsWith("==") ? 2 : encoded.endsWith("=") ? 1 : 0;
  return encoded.length * 3 / 4 - padding <= imageLimit && !/[^A-Za-z0-9+/]/.test(encoded.slice(0, encoded.length - padding));
}
export function validChatWallpaperParams(method: ChatWallpaperMethod, value: unknown): boolean {
  switch (method) {
    case "getChatWallpaper": return closed(value, ["thread"]) && scope(value.thread);
    case "chooseChatWallpaper": return closed(value, ["thread", "expectedRevision"]) && scope(value.thread) && revision(value.expectedRevision);
    case "setChatWallpaper": return closed(value, ["thread", "expectedRevision", "preset"]) && scope(value.thread)
      && revision(value.expectedRevision) && (value.preset === null || validWallpaperPreset(value.preset));
  }
}
export function validChatWallpaper(value: unknown, thread: WallpaperThread): value is ChatWallpaperView {
  return closed(value, ["thread", "revision", "preset", "image"]) && scope(value.thread)
    && value.thread.accountId === thread.accountId && value.thread.chatId === thread.chatId && revision(value.revision)
    && (value.preset === null || validWallpaperPreset(value.preset))
    && (value.image === null || value.preset === null && validWallpaperImage(value.image));
}
