import { closed } from "./groupCreate";
import { cachedMediaToken, validCachedMedia, validStickerThumbnail } from "./mediaSource";
import { pinnedAccount } from "./pinnedOrder";
import type { CachedMediaDescriptor, PluginSummary } from "./index";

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
