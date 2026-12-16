import { useLocale } from "../../i18n";
import { useId, useLayoutEffect, useRef, useState } from "react";
import type { CoreClient, Message, PluginSummary } from "../../core";
import { messageActions, type MessageAction } from "./actions";

export type ActionSelection = { kind: "edit" | "delete" | "pin" | "unpin"; message: Message; deleteForMe: boolean; caption?: true };

export function MessageActionButtons({ client, plugin, message, disabled, select, reply, profile, forward, forwardSelection }: {
  client: CoreClient; plugin?: PluginSummary | null; message: Message; disabled: boolean; select: (action: ActionSelection) => void;
  reply?: () => void; profile?: () => void; forward?: () => void;
  forwardSelection?: { active: boolean; disabled: boolean; toggle: () => void };
}) {
  const { t } = useLocale();
  const actions = messageActions(client, plugin, message);
  const choose = (kind: ActionSelection["kind"]) => select({
    kind, message, deleteForMe: actions.deleteForMe, ...(kind === "edit" && actions.editCaption ? { caption: true } : {}),
  });
  return <div className="thread-message-actions" aria-label={t("Message actions")}>
    {profile && <button type="button" disabled={disabled} onClick={profile}>{t("View user profile")}</button>}
    {reply && <button type="button" disabled={disabled} onClick={reply}>{t("Reply")}</button>}
    {forward && <button type="button" disabled={disabled} onClick={forward}>{t("Forward")}</button>}
    {forwardSelection && <button type="button" aria-pressed={forwardSelection.active}
      disabled={disabled || forwardSelection.disabled} onClick={forwardSelection.toggle}>{t("Select for forwarding")}</button>}
    {actions.showEdit && <button type="button" disabled={disabled || !actions.edit} onClick={() => choose("edit")}>{t(actions.editCaption ? "Edit caption" : "Edit")}</button>}
    {actions.showDelete && <button type="button" disabled={disabled || !actions.delete} onClick={() => choose("delete")}>{t("Delete")}</button>}
    {message.isPinned ? actions.showUnpin && <button type="button" disabled={disabled || !actions.unpin} onClick={() => choose("unpin")}>{t("Unpin")}</button>
      : actions.showPin && <button type="button" disabled={disabled || !actions.pin} onClick={() => choose("pin")}>{t("Pin")}</button>}
  </div>;
}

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
