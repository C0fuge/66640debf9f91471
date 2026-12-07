import { useLayoutEffect, useRef, useState } from "react";
import type { ChatSummary, CoreClient } from "../core";
import { useLocale } from "../i18n";
import { AccountDialog } from "./accounts/AccountDialog";

export function ChatExportButton({client, row, available, className}: {
  client:CoreClient; row:ChatSummary; available:boolean; className?:string;
}) {
  const { t } = useLocale();
  const opener = useRef<HTMLButtonElement>(null);
  const restore = useRef(false);
  const [open, setOpen] = useState(false);
  useLayoutEffect(() => {
    if (!open && restore.current) {
      restore.current = false;
      opener.current?.focus();
    }
  }, [open]);
  if (!available || !client.exportChat || row.thread.chatId.startsWith("local:")) return null;
  return <>
    <button ref={opener} type="button" className={className} aria-haspopup="dialog" onClick={() => setOpen(true)}>
      {t(row.thread.topicId === null ? "Export chat" : "Export topic")}
    </button>
    {open && <ChatExportDialog client={client} row={row} close={() => {
      restore.current = true;
      setOpen(false);
    }}/>}
  </>;
}

function ChatExportDialog({client, row, close}: {client:CoreClient; row:ChatSummary; close:()=>void}) {
  const {t, formatNumber} = useLocale();
  const [format, setFormat] = useState<"html"|"json">("html");
  const [status, setStatus] = useState<"saving"|"cancelled"|"failed"|"unknown"|{count:number}|null>(null);
  const active = useRef(false);
  async function save() {
    if (active.current || !client.exportChat) return;
    active.current = true;
    setStatus("saving");
    try {
      const result = await client.exportChat({thread:row.thread, format});
      setStatus(result.status === "saved" ? {count:result.messageCount} : "cancelled");
    } catch (error) {
      setStatus(error && typeof error === "object" && "outcomeUnknown" in error && error.outcomeUnknown === true
        ? "unknown" : "failed");
    } finally { active.current = false; }
  }

  return <AccountDialog title={t(row.thread.topicId === null ? "Export chat" : "Export topic")} close={close}>
    <p dir="auto">{row.title || row.thread.chatId}</p>
    <p>{t("Export the messages already saved in this app. Attachments are listed by type.")}</p>
    <form onSubmit={event => {event.preventDefault(); void save();}}>
      <div className="chat-setting-field">
        <label>{t("Export format")}{" "}
          <select value={format} disabled={status === "saving"} onChange={event => setFormat(event.target.value === "json" ? "json" : "html")}>
            <option value="html">HTML</option>
            <option value="json">JSON</option>
          </select>
        </label>
      </div>
      <button type="submit" disabled={status === "saving"}>{t("Choose export location")}</button>
    </form>
    {status && <p role="status">{typeof status === "object"
      ? t("Exported {count} messages.", {count:formatNumber(status.count)})
      : t(({
        saving:"Preparing chat export…", cancelled:"Export cancelled.", failed:"Could not export this chat. Check the destination and file name.",
        unknown:"The export may have been saved. Check the selected location.",
      } as const)[status])}</p>}
  </AccountDialog>;
}
