import { useLocale } from "../../i18n";
import { useId, useLayoutEffect, useRef, useState } from "react";
import type { Message } from "../../core";
import type { MessageAction } from "./actions";

export type ActionSelection = { kind: "edit" | "delete" | "pin" | "unpin"; message: Message; deleteForMe: boolean; caption?: true };

export function MessageActionDialog({ selection, busy, unavailable = false, close, submit }: {
  selection: ActionSelection; busy: boolean; unavailable?: boolean; close: () => void; submit: (action: MessageAction) => void;
}) {
  const { t, renderNotice } = useLocale();
  const ref = useRef<HTMLDialogElement>(null);
  const heading = useId();
  const [text, setText] = useState(selection.message.text ?? "");
  // The user chooses an explicit scope; never silently pick a destructive default.
  const [scope, setScope] = useState("");
  const [silent, setSilent] = useState(false);
  useLayoutEffect(() => {
    const dialog = ref.current!;
    dialog.showModal();
    return () => dialog.close();
  }, []);
  const { kind, message, caption } = selection;
  const title = kind === "edit" ? (caption ? "Edit caption" : "Edit message") : kind === "delete" ? "Delete message" : kind === "pin" ? "Pin message" : "Unpin message";
  const emptyText = kind === "edit" && !caption && !text.trim();
  return <dialog ref={ref} className="message-action-dialog" aria-labelledby={heading}
    onCancel={event => { event.preventDefault(); if (!busy) close(); }}>
    <form onSubmit={event => {
      event.preventDefault();
      if (busy || unavailable || emptyText) return;
      if (kind === "edit") submit({
        kind, messageId: message.messageId, text, entities: text === message.text ? message.entities : [],
        ...(caption ? { caption: true } : {}),
      });
      else if (kind === "delete" && scope) submit({ kind, messageIds: [message.messageId], revoke: scope === "everyone" });
      else if (kind === "pin") submit({ kind, messageId: message.messageId, silent });
      else if (kind === "unpin") submit({ kind, messageId: message.messageId });
    }}>
      <h2 id={heading}>{renderNotice(title)}</h2>
      {unavailable && <p role="status">{t(caption ? "This message changed. Reopen it before editing its caption." : "This saved attachment changed. Open it again before taking another action.")}</p>}
      {kind === "edit" && <><label>{t(caption ? "Caption" : "Message text")}<textarea autoFocus value={text} disabled={busy || unavailable} onChange={event => setText(event.target.value)} /></label>
        {message.entities.length > 0 && text !== message.text && <p>{t("Replacing the text clears its formatting.")}</p>}</>}
      {kind === "delete" && <fieldset disabled={busy || unavailable}><legend>{t("Choose who this deletion affects")}</legend>
        {selection.deleteForMe && <label><input type="radio" name="delete-scope" value="me" checked={scope === "me"} onChange={() => setScope("me")} />{t("Only me")}</label>}
        <label><input type="radio" name="delete-scope" value="everyone" checked={scope === "everyone"} onChange={() => setScope("everyone")} />{t("Everyone")}</label>
        <p>{t("This permanently deletes the selected message from your local history.")}</p>
      </fieldset>}
      {kind === "pin" && <label><input type="checkbox" checked={silent} disabled={busy} onChange={event => setSilent(event.target.checked)} />{t("Pin silently")}</label>}
      {kind === "unpin" && <p>{t("Unpin this message?")}</p>}
      <div className="message-action-buttons"><button type="button" disabled={busy} onClick={close}>{t("Cancel")}</button>
        <button type="submit" disabled={busy || unavailable || kind === "delete" && !scope || emptyText}>{busy ? t("Applying…") : renderNotice(title)}</button></div>
    </form>
  </dialog>;
}
