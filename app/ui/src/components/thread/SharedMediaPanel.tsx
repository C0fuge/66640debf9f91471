import { MessagePreview } from "../../preferences/MessagePreview";
import { useLocale } from "../../i18n";
import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { AccountSummary, CoreClient, MediaSearchKind, PinnedPreview, PluginSummary, ThreadKey } from "../../core";
import { attachmentFacts, MediaKindIcon } from "./AttachmentSummary";
import { messageDate } from "./history";
import { RichText } from "./RichText";
import { mediaKinds, queryValid, sharedMedia, watchMedia } from "./sharedMedia";
import { threadId } from "./shared";
import { cachedPreviewContext,type OpenPreview } from "./previewNavigation";

const labels: Record<MediaSearchKind, string> = {photo:"Photos", video:"Videos", music:"Music", voice:"Voice messages",
  document:"Documents", link:"Links", gif:"GIFs", round:"Video notes"};
function PreviewAttachment({message}: {message:PinnedPreview}) {
  const { t, renderNotice, locale } = useLocale();
  const [revealed,setRevealed]=useState(false),attachment=message.attachment;
  if (attachment?.hasSpoiler && !revealed) return <button type="button" className="thread-attachment-reveal"
    onClick={()=>setRevealed(true)}>{t("Reveal attachment details")}</button>;
  const facts = attachment ? attachmentFacts(attachment, locale) : [];
  return <div className="attachment-card">
    <MediaKindIcon kind={attachment?.kind ?? message.mediaKind ?? "other"} />
    <div className="thread-attachment" dir="auto" tabIndex={attachment?.hasSpoiler ? -1 : undefined}
      ref={attachment?.hasSpoiler ? element => element?.focus({preventScroll:true}) : undefined}>
      <strong>{attachment?.name || (message.mediaKind && Object.hasOwn(labels,message.mediaKind) ? renderNotice(labels[message.mediaKind as MediaSearchKind]) : t("Attachment"))}</strong>
      {facts.length > 0 && <span className="thread-attachment-facts">{facts.join(" · ")}</span>}
    </div>
  </div>;
}
export function SharedMediaPanel({client, thread, account, plugin, title, available, visible, navigationBusy, historyReady, openSaved, close}: {
  client:CoreClient;thread:ThreadKey;account?:AccountSummary|null;plugin?:PluginSummary|null;title:string|null;
  available:boolean;visible:boolean;navigationBusy:boolean;historyReady:boolean;openSaved:OpenPreview;close:()=>void;
}) {
  const { t, renderNotice, locale } = useLocale();
  const kinds=mediaKinds(plugin), kindsKey=kinds.join(",");
  const [kind,setKind]=useState<MediaSearchKind>(kinds[0]??"photo"),[query,setQuery]=useState("");
  const [,render]=useState(0),heading=useId(),filterId=useId(),queryId=useId();
  const [openNotice,setOpenNotice]=useState("");
  const session=useMemo(()=>sharedMedia(client,thread,kinds[0]??"photo"),[client,threadId(thread)]);
  const watch=useRef<{session:typeof session;controller:ReturnType<typeof watchMedia>}|null>(null);
  const dialog=useRef<HTMLDialogElement>(null),allowed=useRef(false);
  const eligible=available&&kinds.includes(kind)&&queryValid(query===""?null:query);
  const currentWatch=watch.current?.session===session?watch.current.controller:null;
  const watching=currentWatch?.snapshot(),state=session.snapshot();
  useLayoutEffect(()=>{allowed.current=visible&&eligible;if(!available){session.invalidate();render(value=>value+1);}},[available,eligible,session,visible]);
  useLayoutEffect(()=>{if(!visible)return;const element=dialog.current!;element.showModal();return()=>element.close();},[visible]);
  useEffect(()=>{
    if(!visible)return;setOpenNotice("");
    const controller=watchMedia(client,thread,session,()=>render(value=>value+1),()=>allowed.current);
    watch.current={session,controller};
    return()=>{controller.dispose();if(watch.current?.controller===controller)watch.current=null;};
  },[session,visible]);
  useEffect(()=>{
    if(!kinds.includes(kind)&&kinds.length){setKind(kinds[0]);session.configure(kinds[0],query===""?null:query);render(value=>value+1);}
  },[kindsKey,kind,session]);
  function configure(nextKind:MediaSearchKind,nextQuery:string){
    setOpenNotice("");setKind(nextKind);setQuery(nextQuery);session.configure(nextKind,nextQuery===""?null:nextQuery);render(value=>value+1);
  }
  async function open(message:PinnedPreview){
    if(!currentWatch||!cachedPreviewContext(message.cachedContext)||navigationBusy||!historyReady||state.busy)return;
    const current=currentWatch.current(message);if(!current())return;setOpenNotice("");
    const notice=await openSaved(message.messageId,message.cachedContext,current);if(current()&&notice)setOpenNotice(notice);
  }
  function read(reset:boolean){setOpenNotice("");void currentWatch?.read(reset);}
  if(!visible)return null;
  const disabled=!eligible||!watching?.watching||state.busy;
  return <dialog ref={dialog} className="message-action-dialog shared-media-panel" aria-labelledby={heading}
    onCancel={event=>{event.preventDefault();close();}}>
    <h2 id={heading}>{t("Shared media")}</h2>
    <p className="thread-secondary" dir="auto">{account?.label||t("Selected account")} · {plugin?.name||t("Messenger")} · {title||t("Conversation")}</p>
    <form className="shared-media-filters" onSubmit={event=>{event.preventDefault();if(!disabled)read(true);}}>
      <div className="shared-media-field"><label htmlFor={filterId}>{t("Media type")}</label>
        <select id={filterId} value={kind} disabled={!kinds.length}
          onChange={event=>configure(event.target.value as MediaSearchKind,query)}>{kinds.map(value=><option key={value} value={value}>{renderNotice(labels[value])}</option>)}</select>
      </div>
      <div className="shared-media-field"><label htmlFor={queryId}>{t("Search shared media")}</label>
        <input id={queryId} value={query} onChange={event=>configure(kind,event.target.value)} />
      </div>
      {!queryValid(query) && <p role="status">{t("Use a shorter search query.")}</p>}
      <button type="submit" disabled={disabled}>{t("Search media")}</button>
    </form>
    {!watching?.watching&&!watching?.failed&&<p role="status">{t("Watching account changes…")}</p>}
    {watching?.failed&&<p role="status">{t("Could not watch account changes. Close and reopen shared media.")}</p>}
    {state.busy&&<p role="status">{t("Searching shared media…")}</p>}
    {state.notice&&!watching?.failed&&<p role="status">{renderNotice(state.notice)}</p>}
    {openNotice&&!state.stale&&<p role="status">{renderNotice(openNotice)}</p>}
    {!state.busy&&!state.loaded&&!state.notice&&<p>{t("Choose a media type and search.")}</p>}
    {!state.busy&&state.loaded&&!state.stale&&!state.items.length&&<p>{t("No shared media was returned.")}</p>}
    <ul className="pinned-preview-list shared-media-results" aria-label={t("Shared media previews")}>{state.items.map(message=><li key={message.messageId}>
      <div className="thread-secondary" dir="auto">{message.senderName||(message.direction==="out"?t("You"):t("Message"))}
        {messageDate(message.sentAt, locale)&&` · ${messageDate(message.sentAt, locale)!.time}`}</div>
      {message.text&&<div dir="auto"><MessagePreview><RichText key={JSON.stringify([state.generation,threadId(thread),message.messageId,message.text,message.entities])} text={message.text} entities={message.entities}/></MessagePreview></div>}
      {(message.attachment||message.mediaKind)&&<PreviewAttachment key={JSON.stringify([state.generation,threadId(thread),message.messageId,message.attachment,message.mediaKind])} message={message}/>}
      {!message.text&&!message.attachment&&!message.mediaKind&&<p>{t("No text preview")}</p>}
      {cachedPreviewContext(message.cachedContext)&&<button type="button" disabled={disabled||state.stale||navigationBusy||!historyReady||!!openNotice} onClick={()=>void open(message)}>{t("Open saved message")}</button>}
    </li>)}</ul>
    {state.loaded&&!state.stale&&!state.more&&<p>{t("End of shared media results.")}</p>}
    {state.capped&&<p>{t("More results may exist. Refresh to start another review.")}</p>}
    <div className="message-action-buttons"><button type="button" onClick={close}>{t("Close shared media")}</button>
      <button type="button" disabled={disabled} onClick={()=>read(true)}>{t("Refresh shared media")}</button>
      {state.more&&<button type="button" disabled={disabled||!state.canLoad} onClick={()=>read(false)}>{t("Load more media")}</button>}</div>
  </dialog>;
}
