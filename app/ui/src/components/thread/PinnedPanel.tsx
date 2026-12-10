import { MessagePreview } from "../../preferences/MessagePreview";
import { useLocale } from "../../i18n";
import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { CoreClient, PinnedPreview, ThreadKey } from "../../core";
import { pinnedPages,watchPinned } from "./pinnedPages";
import { cachedPreviewContext,type OpenPreview } from "./previewNavigation";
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

export function PinnedPanel({ client, thread, available, visible, navigationBusy, historyReady, openSaved, close }: {
  client: CoreClient; thread: ThreadKey; available: boolean; visible:boolean;navigationBusy:boolean;historyReady:boolean;openSaved:OpenPreview;close: () => void;
}) {
  const { t, renderNotice, locale } = useLocale();
  const session = useMemo(() => pinnedPages(client, thread), [client, threadId(thread)]);
  const dialog = useRef<HTMLDialogElement>(null),allowed=useRef(false);
  const watch=useRef<{session:typeof session;controller:ReturnType<typeof watchPinned>}|null>(null);
  const [openNotice,setOpenNotice]=useState("");
  const [, render] = useState(0); const heading = useId();
  const state = session.snapshot();
  const currentWatch=watch.current?.session===session?watch.current.controller:null,watching=currentWatch?.snapshot();
  function read(reset:boolean){setOpenNotice("");void currentWatch?.read(reset);}
  useLayoutEffect(()=>{allowed.current=visible&&available;if(!available){session.invalidate();render(value=>value+1);}},[available,visible,session]);
  useLayoutEffect(() => { if(!visible)return;const element=dialog.current!;element.showModal();return()=>element.close(); }, [visible]);
  useEffect(()=>{if(!visible)return;setOpenNotice("");const controller=watchPinned(client,thread,session,()=>render(value=>value+1),()=>allowed.current);
    watch.current={session,controller};return()=>{controller.dispose();if(watch.current?.controller===controller)watch.current=null;};
  },[session,visible]);
  async function open(message:PinnedPreview){
    if(!currentWatch||!cachedPreviewContext(message.cachedContext)||navigationBusy||!historyReady||state.busy)return;
    const current=currentWatch.current(message);if(!current())return;setOpenNotice("");
    const notice=await openSaved(message.messageId,message.cachedContext,current);if(current()&&notice)setOpenNotice(notice);
  }
  if(!visible)return null;
  const disabled=state.busy||!available||!watching?.watching;
  return <dialog ref={dialog} className="message-action-dialog pinned-panel" aria-labelledby={heading}
    onCancel={event => { event.preventDefault(); close(); }}>
    <h2 id={heading}>{t("Pinned messages")}</h2>
    {!watching?.watching&&!watching?.failed&&<p role="status">{t("Watching account changes…")}</p>}
    {watching?.failed&&<p role="status">{t("Could not watch account changes. Close and reopen pinned messages.")}</p>}
    {state.notice && <p role="status">{renderNotice(state.notice)}</p>}
    {openNotice&&!state.stale&&<p role="status">{renderNotice(openNotice)}</p>}
    {state.busy && <p role="status">{t("Loading pinned messages…")}</p>}
    {!state.busy && state.loaded && !state.stale && !state.items.length && <p>{t("No pinned messages were returned.")}</p>}
    <ul className="pinned-preview-list" aria-label={t("Pinned message previews")}>{state.items.map(message => <li key={message.messageId}>
      <div className="thread-secondary" dir="auto">{message.senderName || (message.direction === "out" ? t("You") : t("Message"))}
        {messageDate(message.sentAt, locale) && ` · ${messageDate(message.sentAt, locale)!.time}`}
        {thread.topicId === null && message.topicId !== null && ` · ${t("Topic {id}", { id: message.topicId })}`}</div>
      {message.text && <div dir="auto"><MessagePreview><RichText key={JSON.stringify([state.generation,threadId(thread),message.messageId,message.text,message.entities])} text={message.text} entities={message.entities} /></MessagePreview></div>}
      {(message.attachment || message.mediaKind) && <PinnedAttachment key={JSON.stringify([state.generation,attachmentKey(thread, message)])} message={message} />}
      {!message.text && !message.attachment && !message.mediaKind && <p>{t("Message {id}", { id: message.messageId })}</p>}
      {cachedPreviewContext(message.cachedContext)&&<button type="button" disabled={disabled||state.stale||navigationBusy||!historyReady||!!openNotice} onClick={()=>void open(message)}>{t("Open saved message")}</button>}
    </li>)}</ul>
    {state.capped && <p>{t("More pinned messages may exist. Refresh to start another review.")}</p>}
    <div className="message-action-buttons">
      <button type="button" onClick={close}>{t("Close panel")}</button>
      <button type="button" disabled={disabled} onClick={() => read(true)}>{t("Refresh pinned messages")}</button>
      {state.more && <button type="button" disabled={disabled||!state.canLoad} onClick={() => read(false)}>{t("Load more pinned messages")}</button>}
    </div>
  </dialog>;
}
