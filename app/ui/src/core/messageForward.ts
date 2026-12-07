import type { CoreClient, CoreOperations, ReplySelection, ThreadKey } from "./index";

export interface ForwardRecipient {chatId: string; title: string; kind: "dm" | "group" | "channel"}
export interface ForwardReview {
  accountId: string;
  messageId: string;
  recipients: ForwardRecipient[];
  context: string | null;
  more: boolean;
}
export interface ForwardSource {thread: ThreadKey; selection: ReplySelection}

export type ForwardClient = CoreClient & Pick<CoreOperations, "reviewMessageForward" | "forwardMessage">;

export function forwardSupported(client: CoreClient): client is ForwardClient {
  return typeof client.reviewMessageForward === "function" && typeof client.forwardMessage === "function";
}

function object(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}
function identifier(value: unknown): value is string {
  return typeof value === "string" && value.length > 0 && !value.startsWith("local:")
    && new TextEncoder().encode(value).length <= 256 && !/[\u0000-\u001f\u007f]/u.test(value);
}
function recipient(value: unknown): value is ForwardRecipient {
  return object(value) && Object.keys(value).length === 3 && identifier(value.chatId)
    && typeof value.title === "string" && value.title.length > 0 && new TextEncoder().encode(value.title).length <= 1024
    && (value.kind === "dm" || value.kind === "group" || value.kind === "channel");
}
export function validForwardReview(value: unknown, source: ForwardSource): value is ForwardReview {
  if (!object(value) || Object.keys(value).length !== 5 || value.accountId !== source.thread.accountId
    || value.messageId !== source.selection.messageId || typeof value.more !== "boolean"
    || !Array.isArray(value.recipients) || value.recipients.length > 100 || !value.recipients.every(recipient)) return false;
  return new Set(value.recipients.map(row => row.chatId)).size === value.recipients.length
    && (value.recipients.length === 0 ? value.context === null && !value.more
      : typeof value.context === "string" && /^[a-f0-9]{32}$/u.test(value.context));
}
