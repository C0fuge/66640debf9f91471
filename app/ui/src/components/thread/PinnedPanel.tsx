import { useLocale } from "../../i18n";
import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { CoreClient, PinnedPreview, ThreadKey } from "../../core";
import { pinnedPages } from "./pinnedPages";
import { threadId } from "./shared";
import { messageDate } from "./history";
import { RichText } from "./RichText";

function attachmentKey(thread: ThreadKey, message: PinnedPreview) {
  const item = message.attachment;
  return JSON.stringify([threadId(thread), message.topicId, message.messageId, message.mediaKind,
    item?.kind, item?.name, item?.mime, item?.bytes, item?.width, item?.height,
    item?.durationSeconds, item?.hasSpoiler]);
}

function focusDetails(element: HTMLParagraphElement | null) { element?.focus({ preventScroll: true }); }

function PinnedAttachment({ message }: { message: PinnedPreview }) {
  const { t } = useLocale();
  const [revealed, setRevealed] = useState(false);
  if (message.attachment?.hasSpoiler && !revealed) return <button type="button"
    className="thread-attachment-reveal" onClick={() => setRevealed(true)}>{t("Reveal attachment details")}</button>;
  return <p dir="auto" ref={message.attachment?.hasSpoiler ? focusDetails : undefined}
    tabIndex={message.attachment?.hasSpoiler ? -1 : undefined}>
    {message.attachment?.name || message.mediaKind || t("Attachment")}
  </p>;
}

export function PinnedPanel({ client, thread, available, close }: {
  client: CoreClient; thread: ThreadKey; available: boolean; close: () => void;
}) {
  const { t, renderNotice, locale } = useLocale();
  const session = useMemo(() => pinnedPages(client, thread), [client, threadId(thread)]);
  const alive = useRef(false), dialog = useRef<HTMLDialogElement>(null);
  const [, render] = useState(0); const heading = useId();
  const state = session.snapshot();
  async function read(reset: boolean) {
    if (!available) return;
    const pending = session.read(reset); render(value => value + 1); await pending;
    if (alive.current) render(value => value + 1);
  }
  useLayoutEffect(() => { dialog.current!.showModal(); return () => dialog.current?.close(); }, []);
  useEffect(() => { alive.current = true; if (available) void read(true); return () => { alive.current = false; }; }, [session]);
  useEffect(() => { if (!available) { session.invalidate(); render(value => value + 1); } }, [available, session]);
  return <dialog ref={dialog} className="message-action-dialog pinned-panel" aria-labelledby={heading}
    onCancel={event => { event.preventDefault(); close(); }}>
    <h2 id={heading}>{t("Pinned messages")}</h2>
    {state.notice && <p role="status">{renderNotice(state.notice)}</p>}
    {state.busy && <p role="status">{t("Loading pinned messages…")}</p>}
    {!state.busy && state.loaded && !state.stale && !state.items.length && <p>{t("No pinned messages were returned.")}</p>}
    <ul className="pinned-preview-list" aria-label={t("Pinned message previews")}>{state.items.map(message => <li key={message.messageId}>
      <div className="thread-secondary" dir="auto">{message.senderName || (message.direction === "out" ? t("You") : t("Message"))}
        {messageDate(message.sentAt, locale) && ` · ${messageDate(message.sentAt, locale)!.time}`}
        {thread.topicId === null && message.topicId !== null && ` · ${t("Topic {id}", { id: message.topicId })}`}</div>
      {message.text && <div dir="auto"><RichText text={message.text} entities={message.entities} /></div>}
      {(message.attachment || message.mediaKind) && <PinnedAttachment key={attachmentKey(thread, message)} message={message} />}
      {!message.text && !message.attachment && !message.mediaKind && <p>{t("Message {id}", { id: message.messageId })}</p>}
    </li>)}</ul>
    {state.capped && <p>{t("More pinned messages may exist. Refresh to start another review.")}</p>}
    <div className="message-action-buttons">
      <button type="button" onClick={close}>{t("Close panel")}</button>
      <button type="button" disabled={state.busy || !available} onClick={() => void read(true)}>{t("Refresh pinned messages")}</button>
      {state.more && <button type="button" disabled={!state.canLoad || !available} onClick={() => void read(false)}>{t("Load more pinned messages")}</button>}
    </div>
  </dialog>;
}
