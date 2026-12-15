import { validChatPreviewFields } from "./chatPreview";
import { mediaThread } from "./emojiMedia";
import { closed } from "./groupCreate";
import { pinnedAccount } from "./pinnedOrder";
import type { ChatSummary, ThreadKey } from "./index";

export const LOCAL_FOLDER_LIMIT = 256;
export const LOCAL_FOLDER_TITLE_LIMIT = 128;
export const LOCAL_FOLDER_QUERY_LIMIT = 256;

export interface LocalFolder { id: string; title: string }
export interface LocalFolderEdit { id: string | null; title: string }
export interface LocalFoldersView { revision: string; folders: LocalFolder[] }
export interface LocalFolderPage { folderId: string; items: ChatSummary[]; nextCursor: string | null }
export interface LocalFolderMembershipView { thread: ThreadKey; revision: string; folderIds: string[] }
export type LocalFolderMethod = "listLocalFolders" | "saveLocalFolders" | "listLocalFolderChats"
  | "getLocalFolderMembership" | "setLocalFolderMembership";

const revision = (value: unknown) => typeof value === "string" && /^[0-9a-f]{64}$/.test(value);
const folderId = (value: unknown): value is string => pinnedAccount(value) && !/\p{Cc}/u.test(value);
const wholeChat = (value: unknown): value is ThreadKey => mediaThread(value) && value.topicId === null;
export const localFolderTitle = (value: string) => value.trim().length > 0
  && Array.from(value.trim()).length <= LOCAL_FOLDER_TITLE_LIMIT && !/\p{Cc}/u.test(value.trim());

export function validLocalFolders(value: unknown): value is LocalFoldersView {
  return closed(value, ["revision", "folders"]) && revision(value.revision)
    && Array.isArray(value.folders) && value.folders.length <= LOCAL_FOLDER_LIMIT
    && value.folders.every(folder => closed(folder, ["id", "title"]) && folderId(folder.id) && typeof folder.title === "string")
    && new Set(value.folders.map(folder => folder.id)).size === value.folders.length;
}

export function validLocalFolderMembership(value: unknown, thread: ThreadKey): value is LocalFolderMembershipView {
  return closed(value, ["thread", "revision", "folderIds"]) && revision(value.revision)
    && wholeChat(value.thread) && value.thread.accountId === thread.accountId && value.thread.chatId === thread.chatId
    && Array.isArray(value.folderIds) && value.folderIds.length <= LOCAL_FOLDER_LIMIT && value.folderIds.every(folderId)
    && new Set(value.folderIds).size === value.folderIds.length;
}

export function validLocalFolderPage(value: unknown, id: string, cursor: string | null): value is LocalFolderPage {
  if (!closed(value, ["folderId", "items", "nextCursor"]) || value.folderId !== id
    || !Array.isArray(value.items) || value.items.length > 100
    || value.nextCursor !== null && (typeof value.nextCursor !== "string" || !value.nextCursor.length
      || value.nextCursor.length > 256 || !value.items.length || value.nextCursor === cursor)) return false;
  const seen = new Set<string>();
  return value.items.every(row => {
    if (!row || typeof row !== "object" || !wholeChat(row.thread) || typeof row.archived !== "boolean"
      || row.title !== null && typeof row.title !== "string" || !validChatPreviewFields(row)) return false;
    const key = JSON.stringify([row.thread.accountId, row.thread.chatId]);
    if (seen.has(key)) return false;
    seen.add(key);
    return true;
  });
}
