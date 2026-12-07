import { closed } from "./groupCreate";
import { cachedMediaToken, validCachedMedia, validStickerThumbnail } from "./mediaSource";
import { pinnedAccount } from "./pinnedOrder";
import { mediaThread } from "./emojiMedia";
import type { CachedMediaDescriptor, PluginSummary, ThreadKey } from "./index";

export const savedGifListLimit = 100;

export interface SavedGif {
  id: string;
  width: number;
  height: number;
  duration: number;
  mime: "video/mp4";
}

export interface SavedGifs {
  context: string;
  gifs: SavedGif[];
}

export interface GifSearch { accountId: string; query: string; cursor: string | null; thread: ThreadKey | null }
export interface GifSearchPage extends SavedGifs { nextCursor: string | null }
export interface GifSend { thread: ThreadKey; context: string; gifId: string }

export function validGifSearch(value: unknown): value is GifSearch {
  return closed(value, ["accountId", "query", "cursor", "thread"]) && pinnedAccount(value.accountId)
    && typeof value.query === "string" && value.query.trim().length > 0 && !value.query.includes("\0")
    && new TextEncoder().encode(value.query).length <= 512 && (value.cursor === null || cachedMediaToken(value.cursor))
    && (value.thread === null || mediaThread(value.thread) && value.thread.accountId === value.accountId);
}

export function validGifSearchPage(value: unknown): value is GifSearchPage {
  return closed(value, ["context", "gifs", "nextCursor"]) && validSavedGifs({context:value.context, gifs:value.gifs})
    && (value.nextCursor === null || cachedMediaToken(value.nextCursor));
}

export function validGifSend(value: unknown): value is GifSend {
  return closed(value, ["thread", "context", "gifId"]) && mediaThread(value.thread)
    && cachedMediaToken(value.context) && cachedMediaToken(value.gifId);
}

export interface SavedGifSelection {
  accountId: string;
  context: string;
  gifId: string;
  mode: "thumbnail" | "clip";
}

export function savedGifsSupported(plugin: PluginSummary) {
  return plugin.pluginId === "telegram" && plugin.capabilities?.gifs === true;
}

export function validSavedGifsParams(value: unknown): value is { accountId: string } {
  return closed(value, ["accountId"]) && pinnedAccount(value.accountId);
}

export function validSavedGifSelection(value: unknown): value is SavedGifSelection {
  return closed(value, ["accountId", "context", "gifId", "mode"]) && pinnedAccount(value.accountId)
    && cachedMediaToken(value.context) && cachedMediaToken(value.gifId)
    && (value.mode === "thumbnail" || value.mode === "clip");
}

function boundedInteger(value: unknown, min: number, max: number) {
  return typeof value === "number" && Number.isInteger(value) && value >= min && value <= max;
}

export function validSavedGifs(value: unknown): value is SavedGifs {
  if (!closed(value, ["context", "gifs"]) || !cachedMediaToken(value.context)
    || !Array.isArray(value.gifs) || value.gifs.length > savedGifListLimit) return false;
  const ids = new Set<string>();
  for (const gif of value.gifs) {
    if (!closed(gif, ["id", "width", "height", "duration", "mime"]) || !cachedMediaToken(gif.id)
      || ids.has(gif.id) || !boundedInteger(gif.width, 1, 4096) || !boundedInteger(gif.height, 1, 4096)
      || !boundedInteger(gif.duration, 0, 3600) || gif.mime !== "video/mp4") return false;
    ids.add(gif.id);
  }
  return true;
}

export function validSavedGifDescriptor(value: unknown, mode: SavedGifSelection["mode"]): value is CachedMediaDescriptor {
  if (!closed(value, ["sessionId", "kind", "mime", "byteLength"])) return false;
  return mode === "thumbnail" ? validStickerThumbnail(value)
    : validCachedMedia(value) && value.kind === "video" && value.mime === "video/mp4" && BigInt(value.byteLength) <= 16777216n;
}
