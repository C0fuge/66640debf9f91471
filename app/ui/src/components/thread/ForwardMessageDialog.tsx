import { useId, useLayoutEffect, useRef, useState, type FormEvent } from "react";
import { useLocale, type MessageKey } from "../../i18n";
import {
  forwardBatchLimit, validForwardBatchResult, validForwardReview,
  type ForwardBatchResult, type ForwardClient, type ForwardRecipient, type ForwardReview, type ForwardSource, type ForwardStatus,
} from "../../core/messageForward";
import { outcomeUnknown } from "./actions";

type ForwardState = "reading" | "ready" | "readError" | "sending" | "sent" | "refused" | "unknown" | "batchDone";
type RecipientResult = { chatId: string; label: string; status: ForwardStatus };

const resultLabels: Record<ForwardStatus, MessageKey> = {
  sent: "Forwarded",
  refused: "Refused",
  unknown: "Not confirmed",
  notAttempted: "Not attempted",
};

function recipientLabel(recipient: ForwardRecipient, recipients: ForwardRecipient[]) {
  return recipients.some(other => other !== recipient && other.title === recipient.title)
    ? `${recipient.title} · ${recipient.chatId}` : recipient.title;
}

function definiteRefusal(error: unknown) {
  return typeof error === "object" && error !== null && "code" in error && typeof error.code === "string"
    && "message" in error && typeof error.message === "string"
    && (!("outcomeUnknown" in error) || error.outcomeUnknown === false)
    && ["invalid_request", "not_found", "conflict", "unsupported", "unavailable"].includes(error.code);
}

export function ForwardMessageDialog({ client, source, available, current, batchForward = false, onBatchAttempt, close }: {
  client: ForwardClient; source: ForwardSource; available: boolean; current?: () => boolean; batchForward?: boolean;
  onBatchAttempt?: (begun: boolean) => void; close: () => void;
}) {
  const { t, formatNumber } = useLocale();
  const heading = useId(), dialog = useRef<HTMLDialogElement>(null), resultHeading = useRef<HTMLHeadingElement>(null);
  const batchSend = batchForward ? client.forwardMessageToChats : undefined;
  const [query, setQuery] = useState("");
  const [request, setRequest] = useState({ query: "" });
  const [review, setReview] = useState<ForwardReview | null>(null);
  const [targets, setTargets] = useState<string[]>([]);
  const [results, setResults] = useState<RecipientResult[]>([]);
  const [state, setState] = useState<ForwardState>("reading");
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
    setTargets([]);
    if (!available || current?.() === false) return;
    setState("reading");
    // Disposed mounts (including StrictMode replay) own no recipient read.
    queueMicrotask(() => {
      if (!active || current?.() === false) return;
      void client.reviewMessageForward({...source, query:request.query}).then(value => {
        if (!active || current?.() === false) return;
        if (!validForwardReview(value, source)) { setState("readError"); return; }
        setReview(structuredClone(value));
        setState("ready");
      }, () => { if (active && current?.() !== false) setState("readError"); });
    });
    return () => { active = false; };
  }, [client, source, request, available, batchSend]);
  useLayoutEffect(() => {
    if (state === "batchDone") resultHeading.current?.focus();
  }, [state]);

  const terminal = state === "sent" || state === "unknown" || state === "batchDone";
  const canSearch = available && state !== "reading" && state !== "sending" && !terminal;
  const selected = review?.recipients.filter(recipient => targets.includes(recipient.chatId)) ?? [];
  const canSend = available && state === "ready" && selected.length > 0 && !!review?.context && !pending.current;

  function search(event: FormEvent) {
    event.preventDefault();
    if (canSearch && !pending.current) setRequest({query:query.trim()});
  }
  function toggle(chatId: string) {
    setTargets(previous => previous.includes(chatId) ? previous.filter(id => id !== chatId)
      : previous.length < forwardBatchLimit ? [...previous, chatId] : previous);
  }
  async function send(event: FormEvent) {
    event.preventDefault();
    if (!canSend || !review?.context || pending.current || current?.() === false) return;
    const context = review.context;
    pending.current = true;
    setState("sending");
    try {
      if (batchSend) {
        const original = selected.map(recipient => ({ chatId: recipient.chatId, label: recipientLabel(recipient, review.recipients) }));
        const targetChatIds = original.map(recipient => recipient.chatId);
        let items: ForwardBatchResult["items"] | null = null;
        try {
          onBatchAttempt?.(true);
          const receipt = await batchSend.call(client, { thread: { ...source.thread }, context, targetChatIds: [...targetChatIds] });
          if (validForwardBatchResult(receipt, targetChatIds)) items = receipt.items;
        } catch (error) {
          if (definiteRefusal(error)) {
            if (mounted.current) {
              onBatchAttempt?.(false);
              setState("refused");
            }
            return;
          }
        }
        finished.current = true;
        if (mounted.current) {
          setResults(original.map((recipient, index) => ({ ...recipient, status: items?.[index].status ?? "unknown" })));
          setState("batchDone");
        }
      } else {
        const reply = await client.forwardMessage({thread:source.thread, context, targetChatId:selected[0].chatId});
        finished.current = true;
        if (mounted.current) setState(reply === null ? "sent" : "unknown");
      }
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
        {batchSend ? <fieldset className="forward-recipients" disabled={state !== "ready"}>
          <legend>{t("Recipient chats")}</legend>
          <div className="forward-recipient-list">
            {review.recipients.map(recipient => {
              const checked = targets.includes(recipient.chatId);
              return <label key={recipient.chatId}>
                <input type="checkbox" checked={checked} disabled={!checked && targets.length >= forwardBatchLimit}
                  onChange={() => toggle(recipient.chatId)}/>
                <bdi>{recipientLabel(recipient, review.recipients)}</bdi>
              </label>;
            })}
          </div>
          <p aria-live="polite">{t("{count} of {limit} chats selected", {
            count: formatNumber(targets.length), limit: formatNumber(forwardBatchLimit),
          })}</p>
        </fieldset> : <label>{t("Recipient chat")}<select value={targets[0] ?? ""} disabled={state !== "ready"} required
          onChange={event => setTargets([event.currentTarget.value])}>
          <option value="" disabled>{t("Choose a recipient chat")}</option>
          {review.recipients.map(recipient => <option key={recipient.chatId} value={recipient.chatId}>
            {recipientLabel(recipient, review.recipients)}
          </option>)}
        </select></label>}
        {review.more && <p>{t("Search to narrow the recipient list.")}</p>}
        <div className="message-action-buttons">
          <button type="button" disabled={state === "sending"} onClick={close}>{t("Cancel")}</button>
          <button type="submit" disabled={!canSend}>{state === "sending" ? t("Forwarding…") : selected.length > 1
            ? t("Forward to {count} chats", {count: formatNumber(selected.length)}) : t("Forward message")}</button>
        </div>
      </form>}
    </>}
    {state === "sent" && <p role="status">{t("Message forwarded.")}</p>}
    {state === "unknown" && <p role="alert">{t("The message may already be in the recipient chat. Check that chat before forwarding again.")}</p>}
    {state === "batchDone" && <>
      <h3 ref={resultHeading} tabIndex={-1}>{t("Forward results")}</h3>
      <ul className="forward-results" aria-label={t("Forward results")}>
        {results.map(item => <li key={item.chatId}><bdi>{item.label}</bdi><span>{t(resultLabels[item.status])}</span></li>)}
      </ul>
      {results.some(item => item.status === "unknown") && <p role="alert">
        {t("Check chats with an unconfirmed result before forwarding again.")}
      </p>}
    </>}
    {(terminal || !available || !review?.recipients.length) && <div className="message-action-buttons">
      <button type="button" disabled={state === "sending"} onClick={close}>{t("Close")}</button>
    </div>}
  </dialog>;
}
