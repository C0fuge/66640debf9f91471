import { useState } from "react";
import type { CoreClient, MessageEditHistoryPage, ReplySelection, ThreadKey } from "../../core";
import { useLocale } from "../../i18n";
import { MessagePreview } from "../../preferences/MessagePreview";
import { AccountDialog } from "../accounts/AccountDialog";
import { messageDate } from "./history";
import { threadId } from "./shared";
import { useAccountReads } from "./useAccountReads";

const rowId = (id: string) => typeof id === "string" && /^[1-9]\d{0,18}$/.test(id) && BigInt(id) <= 9223372036854775807n;
const body = (text: unknown) => text === null || typeof text === "string" && Array.from(text).length <= 4096;

function validPage(page: MessageEditHistoryPage, thread: ThreadKey, selection: ReplySelection, before: string | null) {
  if (!page?.thread || threadId(page.thread) !== threadId(thread) || page.messageId !== selection.messageId
    || page.rowKey !== selection.rowKey || !body(page.currentText) || typeof page.currentTruncated !== "boolean"
    || !Array.isArray(page.entries) || page.entries.length > 16) return false;
  let bound = before;
  for (const entry of page.entries) {
    if (!entry || !rowId(entry.id) || bound !== null && BigInt(entry.id) >= BigInt(bound) || !body(entry.text)
      || typeof entry.truncated !== "boolean" || typeof entry.replacedAt !== "string" || !/^-?\d{1,19}$/.test(entry.replacedAt)) return false;
    bound = entry.id;
  }
  return page.nextBefore === null || page.entries.length > 0 && page.nextBefore === bound;
}

export function EditHistoryPanel({ client, thread, selection, close }: {
  client: CoreClient; thread: ThreadKey; selection: ReplySelection; close: () => void;
}) {
  const { t, locale, renderNotice } = useLocale();
  const [page, setPage] = useState<MessageEditHistoryPage | null>(null);
  async function load(before: string | null, active: () => boolean) {
    const result = await client.listMessageEditHistory?.({thread, selection, before});
    if (!result || !validPage(result, thread, selection, before)) throw {code:"unavailable"};
    if (active()) setPage(previous => before !== null && previous?.nextBefore === before
      ? {...result, entries:[...previous.entries, ...result.entries]} : result);
  }
  const reads = useAccountReads(client, thread.accountId, active => load(null, active));
  function display(text: string | null, truncated: boolean) {
    return <p className="thread-message-body" dir="auto"><MessagePreview>
      {text || t("Empty message")}{truncated && "…"}
    </MessagePreview></p>;
  }
  return <AccountDialog title={t("Edit history")} close={close}>
    {reads.error ? <p role="status">{renderNotice(reads.error)} <button type="button" onClick={reads.reload}>{t("Retry")}</button></p>
      : page && <>
        <h3>{t("Current text")}</h3>
        {display(page.currentText, page.currentTruncated)}
        {!page.entries.length ? <p>{t("No earlier versions are saved.")}</p> : <ol className="thread-edit-versions">
          {page.entries.map(entry => {
            const date = messageDate(entry.replacedAt, locale);
            return <li key={entry.id}>
              {date && <time dateTime={date.iso}>{date.day} {date.time}</time>}
              {display(entry.text, entry.truncated)}
            </li>;
          })}
        </ol>}
        {page.nextBefore && <button type="button" disabled={reads.busy} onClick={() => reads.run(active => load(page.nextBefore, active))}>{t("Load older edits")}</button>}
      </>}
    {reads.busy && !page && <p role="status">{t("Loading edit history…")}</p>}
  </AccountDialog>;
}
