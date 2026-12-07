import { useId, useLayoutEffect, useRef, useState, type FormEvent } from "react";
import { useLocale } from "../../i18n";
import { validForwardReview, type ForwardClient, type ForwardReview, type ForwardSource } from "../../core/messageForward";
import { outcomeUnknown } from "./actions";

export function ForwardMessageDialog({ client, source, available, close }: {
  client: ForwardClient; source: ForwardSource; available: boolean; close: () => void;
}) {
  const { t } = useLocale();
  const heading = useId(), dialog = useRef<HTMLDialogElement>(null);
  const [query, setQuery] = useState("");
  const [request, setRequest] = useState({ query: "" });
  const [review, setReview] = useState<ForwardReview | null>(null);
  const [target, setTarget] = useState("");
  const [state, setState] = useState<"reading" | "ready" | "readError" | "sending" | "sent" | "refused" | "unknown">("reading");
  const pending = useRef(false), finished = useRef(false), mounted = useRef(false);
  useLayoutEffect(() => {
    const modal = dialog.current!;
    const opener = document.activeElement;
    mounted.current = true;
    modal.showModal();
    return () => {
      mounted.current = false;
      modal.close();
      if (opener instanceof HTMLElement && opener.isConnected) opener.focus({preventScroll:true});
    };
  }, []);
  useLayoutEffect(() => {
    if (pending.current || finished.current) return;
    let active = true;
    setReview(null);
    setTarget("");
    if (!available) return;
    setState("reading");
    void client.reviewMessageForward({...source, query:request.query}).then(value => {
      if (!active) return;
      if (!validForwardReview(value, source)) { setState("readError"); return; }
      setReview(value);
      setState("ready");
    }, () => { if (active) setState("readError"); });
    return () => { active = false; };
  }, [client, source, request, available]);

  const terminal = state === "sent" || state === "unknown";
  const canSearch = available && state !== "reading" && state !== "sending" && !terminal;
  const selected = review?.recipients.find(recipient => recipient.chatId === target);
  const canSend = available && state === "ready" && !!selected && !!review?.context && !pending.current;

  function search(event: FormEvent) {
    event.preventDefault();
    if (canSearch) setRequest({query:query.trim()});
  }
  async function send(event: FormEvent) {
    event.preventDefault();
    if (!canSend || !review?.context || !selected || pending.current) return;
    pending.current = true;
    setState("sending");
    try {
      const reply = await client.forwardMessage({thread:source.thread, context:review.context, targetChatId:selected.chatId});
      finished.current = true;
      if (mounted.current) setState(reply === null ? "sent" : "unknown");
    } catch (error) {
      finished.current = outcomeUnknown(error);
      if (mounted.current) setState(finished.current ? "unknown" : "refused");
    } finally { pending.current = false; }
  }

  return <dialog ref={dialog} className="message-action-dialog forward-message-dialog" aria-labelledby={heading}
    onCancel={event => {event.preventDefault(); if (!pending.current) close();}}>
    <h2 id={heading}>{t("Forward message")}</h2>
    {!terminal && <>
      <form className="forward-recipient-search" onSubmit={search}>
        <label>{t("Search recipient chats")}<input type="search" value={query} maxLength={256}
          disabled={!available || state === "sending"} onChange={event => setQuery(event.currentTarget.value)}/></label>
        <button type="submit" disabled={!canSearch}>{t("Search")}</button>
      </form>
      {!available && <p role="status">{t("Forwarding is unavailable for this account.")}</p>}
      {available && state === "reading" && <p role="status">{t("Loading recipient chats…")}</p>}
      {available && state === "readError" && <p role="alert">{t("Could not load recipient chats.")}</p>}
      {available && state === "ready" && !review?.recipients.length && <p role="status">{t("No eligible recipient chats match the search.")}</p>}
      {state === "refused" && <p role="alert">{t("Could not forward the message. Search again to review the available chats.")}</p>}
      {available && review && review.recipients.length > 0 && <form className="forward-recipient-confirm" onSubmit={send}>
        <label>{t("Recipient chat")}<select value={target} disabled={state !== "ready"} required onChange={event => setTarget(event.currentTarget.value)}>
          <option value="" disabled>{t("Choose a recipient chat")}</option>
          {review.recipients.map(recipient => <option key={recipient.chatId} value={recipient.chatId}>
            {review.recipients.some(other => other !== recipient && other.title === recipient.title)
              ? `${recipient.title} · ${recipient.chatId}` : recipient.title}
          </option>)}
        </select></label>
        {review.more && <p>{t("Search to narrow the recipient list.")}</p>}
        <div className="message-action-buttons">
          <button type="button" disabled={state === "sending"} onClick={close}>{t("Cancel")}</button>
          <button type="submit" disabled={!canSend}>{state === "sending" ? t("Forwarding…") : t("Forward message")}</button>
        </div>
      </form>}
    </>}
    {state === "sent" && <p role="status">{t("Message forwarded.")}</p>}
    {state === "unknown" && <p role="alert">{t("The message may already be in the recipient chat. Check that chat before forwarding again.")}</p>}
    {(terminal || !available || !review?.recipients.length) && <div className="message-action-buttons">
      <button type="button" disabled={state === "sending"} onClick={close}>{t("Close")}</button>
    </div>}
  </dialog>;
}
