import type { CachedMediaDescriptor, CoreOperations } from "./index";
import { closed } from "./groupCreate";
import { validPhotoThread } from "./groupPhoto";
import { validStickerThumbnail } from "./mediaSource";
import { pinnedAccount } from "./pinnedOrder";

export interface ChatThumbnail {
  messageId: string;
  rowKey: string;
  revision: string;
  kind: "photo" | "video" | "gif" | "video_note" | "sticker";
}

export function validChatThumbnail(value: unknown): value is ChatThumbnail {
  return closed(value, ["messageId", "rowKey", "revision", "kind"])
    && pinnedAccount(value.messageId) && !value.messageId.startsWith("local:")
    && typeof value.rowKey === "string" && /^[1-9][0-9]{0,18}$/.test(value.rowKey) && BigInt(value.rowKey) <= 9223372036854775807n
    && typeof value.revision === "string" && /^[0-9a-f]{64}$/.test(value.revision)
    && (value.kind === "photo" || value.kind === "video" || value.kind === "gif" || value.kind === "video_note" || value.kind === "sticker");
}

export function validChatThumbnailParams(value: unknown): value is Parameters<CoreOperations["openChatThumbnail"]>[0] {
  return closed(value, ["thread", "thumbnail"]) && validPhotoThread(value.thread) && validChatThumbnail(value.thumbnail);
}

export function validChatThumbnailDescriptor(value: unknown): value is CachedMediaDescriptor {
  return validStickerThumbnail(value) && !Object.hasOwn(value, "historyGeneration");
}
