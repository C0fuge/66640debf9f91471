import type { AlbumAttachment, Message } from "../../core";

export function isAttachmentId(value: unknown): value is string {
  if (typeof value !== "string" || value.length > 80) return false;
  const [kind, number, extra] = value.split(":");
  if (extra !== undefined || (kind !== "photo" && kind !== "video")
    || number === undefined || !/^-?[1-9][0-9]{0,18}$/.test(number)) return false;
  const id = BigInt(number);
  return id >= -(1n << 63n) && id < (1n << 63n);
}

export function albumAttachments(message: Message): readonly AlbumAttachment[] {
  const items = message.attachments;
  if (message.attachment || !Array.isArray(items) || items.length < 2 || items.length > 10) return [];
  if (items.some(item => !item || !isAttachmentId(item.attachmentId) || typeof item.hasSpoiler !== "boolean"
    || !item.attachmentId.startsWith(`${item.kind}:`)
    || [item.name, item.mime, item.bytes].some(value => value !== null && typeof value !== "string")
    || [item.width, item.height, item.durationSeconds].some(value => value !== null && typeof value !== "number"))) return [];
  return new Set(items.map(item => item.attachmentId)).size === items.length ? items : [];
}

export function selectAlbumAttachment(message: Message, attachmentId: string): AlbumAttachment | undefined {
  return albumAttachments(message).find(item => item.attachmentId === attachmentId);
}
