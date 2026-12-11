import { validChatThumbnail } from "./chatThumbnails";
import { validServiceAction } from "./serviceActions";

function previewText(value: unknown): value is string {
  return typeof value === "string" && value.length > 0 && value.length <= 512
    && !/[\uD800-\uDFFF]|^[\p{White_Space}\uFEFF]|[\p{White_Space}\uFEFF]$/u.test(value)
    && Array.from(value).length <= 256;
}

export function validChatPreviewFields(row: Record<string, unknown>): boolean {
  return (!Object.hasOwn(row, "lastMessageServiceAction") || validServiceAction(row.lastMessageServiceAction, true))
    && (!Object.hasOwn(row, "lastMessageThumbnail") || validChatThumbnail(row.lastMessageThumbnail)
      && row.lastMessageThumbnail.kind === row.lastMessageKind && !Object.hasOwn(row, "lastMessageServiceAction"))
    && (row.draftPreview === undefined || previewText(row.draftPreview))
    && (row.lastMessageSender === undefined || row.kind === "group" && previewText(row.lastMessageSender))
    && (row.lastMessageFromSelf === undefined || row.kind === "group" && row.lastMessageFromSelf === true && row.lastMessageSender === undefined);
}
