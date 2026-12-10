import { MessagePreview } from "../../preferences/MessagePreview";
import { useEffect,useId,useLayoutEffect,useMemo,useRef,useState } from "react";
import type { CoreClient,ReplyPreview,ReplySelection,ThreadKey } from "../../core";
import { useLocale } from "../../i18n";
import { attachmentFacts } from "./AttachmentSummary";
import { RichText } from "./RichText";
import { replyPages,watchDiscovery } from "./discoveryReads";
import { threadId } from "./shared";
import "./discovery.css";
function focusRevealedAttachment(element:HTMLDivElement|null){
  element?.focus({preventScroll:true});
}
function ReplyAttachment({message}:{message:ReplyPreview}){
  const {t,locale}=useLocale(),[revealed,setRevealed]=useState(false),attachment=message.attachment;
  if(attachment?.hasSpoiler&&!revealed)return <button type="button" onClick={()=>setRevealed(true)}>{t("Reveal attachment details")}</button>;
  // Transfer focus when disclosure mounts, without taking it back on a later
  // locale/parent render after the user moves to a footer control.
  return <div className="thread-attachment" dir="auto" tabIndex={attachment?.hasSpoiler?-1:undefined} ref={attachment?.hasSpoiler?focusRevealedAttachment:undefined}>
    <strong>{attachment?.name||t("Attachment")}</strong>{attachment&&<span className="thread-attachment-facts">{attachmentFacts(attachment,locale).join(" · ")}</span>}</div>;
}
export function MessageRepliesPanel({client,thread,selection,available,title,context,close}: {
  client:CoreClient;thread:ThreadKey;selection:ReplySelection;available:boolean;title:string|null;context:string;close:()=>void;
}){
  const {t,renderNotice}=useLocale(),heading=useId(),dialog=useRef<HTMLDialogElement>(null),allowed=useRef(available),[,render]=useState(0);
  const key=JSON.stringify([thread,selection]),session=useMemo(()=>replyPages(client,thread,selection),[client,key]);
  const watch=useRef<{session:typeof session;controller:ReturnType<typeof watchDiscovery>}|null>(null),state=session.snapshot();
  const controller=watch.current?.session===session?watch.current.controller:null,watching=controller?.snapshot();
  useLayoutEffect(()=>{allowed.current=available;if(!available){session.invalidate();render(value=>value+1);}},[available,session]);
  useLayoutEffect(()=>{const element=dialog.current!;element.showModal();return()=>element.close();},[]);
  useEffect(()=>{const next=watchDiscovery(client,thread.accountId,()=>session.invalidate(),()=>render(value=>value+1),()=>allowed.current,()=>session.read(true),thread.chatId);
    watch.current={session,controller:next};return()=>{next.dispose();if(watch.current?.controller===next)watch.current=null;};},[session]);
  const disabled=!available||!watching?.watching||state.busy;
  return <dialog ref={dialog} className="account-dialog message-replies-panel" aria-labelledby={heading} onCancel={event=>{event.preventDefault();close();}}>
    <header><h2 id={heading}>{t("Reply preview")}</h2></header><div className="account-dialog-body">
      <p dir="auto">{context} · {title||t("Conversation")}</p><p>{t("This preview does not open a conversation or mark messages read.")}</p>
      {!watching?.watching&&!watching?.failed&&<p role="status">{t("Watching account changes…")}</p>}
      {watching?.failed&&<p role="status">{t("Could not watch the reply source. Close and reopen replies.")}</p>}
      {state.busy&&<p role="status">{t("Reading replies…")}</p>}
      {state.notice&&!watching?.failed&&<p role="status">{renderNotice(state.notice)}</p>}
      {state.chatId!==null&&state.chatId!==thread.chatId&&<p>{t("Replies were returned in a different conversation. This preview does not open it.")}</p>}
      {!state.busy&&state.loaded&&!state.stale&&state.items.length===0&&<p>{t("No reply previews were returned in this page.")}</p>}
      <ul className="reply-preview-list" aria-label={t("Reply observations")}>{state.items.map(message=><li key={message.messageId}>
        <p dir="auto">{message.senderName||t(message.direction==="out"?"You":"Message")}</p>
        {message.text&&<div dir="auto"><MessagePreview><RichText key={JSON.stringify([state.generation,threadId(thread),message.messageId,message.text,message.entities])} text={message.text} entities={message.entities}/></MessagePreview></div>}
        {(message.attachment||message.mediaKind)&&<ReplyAttachment key={JSON.stringify([state.generation,threadId(thread),message.messageId,message.mediaKind,message.attachment])} message={message}/>}
        {!message.text&&!message.mediaKind&&!message.attachment&&<p>{t("No text preview")}</p>}
      </li>)}</ul>
      {state.loaded&&!state.stale&&!state.more&&<p>{t("End of the observed reply query.")}</p>}
      {state.capped&&<p>{t("More replies may exist. Refresh to start another review.")}</p>}
    </div><footer><button type="button" onClick={close}>{t("Close replies")}</button><button type="button" disabled={disabled} onClick={()=>void controller?.read(()=>session.read(true))}>{t("Refresh replies")}</button>
      {state.more&&<button type="button" disabled={disabled||!state.canLoad} onClick={()=>void controller?.read(()=>session.read(false))}>{t("Load more replies")}</button>}</footer>
  </dialog>;
}
