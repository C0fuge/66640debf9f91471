import type { KeyboardEvent } from "react";
import { useLayoutEffect,useMemo,useRef,useState } from "react";
import { createPortal } from "react-dom";
import type { AccountSummary,ChatSummary,CoreClient,PluginSummary } from "../core";
import { useLocale } from "../i18n";
import { chatLeaveAccess,chatLeaveSession,type LeaveAction } from "./chatLeave";
import "./clear-history.css";
import "./chat-leave.css";
export const leaveWarning="Leave this group or channel as this account. You may lose access to its Telegram history and new messages. Returning may require an invitation or approval. Contact Hub will keep its existing cached history and files. This does not delete the group or channel or other participants' messages. There is no automatic rejoin or undo here.";
export function ChatLeavePanel({client,row,account,plugin,close}:{client:CoreClient;row:ChatSummary;account:AccountSummary;plugin:PluginSummary;close:()=>void}){
 const {t,renderNotice}=useLocale(),root=useRef<HTMLDialogElement>(null),closeButton=useRef<HTMLButtonElement>(null),cancelButton=useRef<HTMLButtonElement>(null),watching=useRef(false);
 const max=plugin.pluginId==="max",platform=max?"MAX":"Telegram";
 const allowed=chatLeaveAccess(client,account,plugin,row),access=useRef(allowed);access.current=allowed;
 const session=useMemo(()=>chatLeaveSession(client,{...row.thread},()=>({...access.current,read:access.current.read&&watching.current})),[client,row.thread.accountId,row.thread.chatId,row.thread.topicId]);
 const [,render]=useState(0),[review,setReview]=useState<LeaveAction|null>(null),[ack,setAck]=useState(false),[watchFailed,setWatchFailed]=useState(false);
 const state=session.snapshot();
 useLayoutEffect(()=>{const dialog=root.current!;dialog.showModal();closeButton.current?.focus();return()=>dialog.close();},[]);
 useLayoutEffect(()=>{let active=true,stop:(()=>void)|undefined;session.activate();const stopState=session.subscribe(()=>render(v=>v+1));
  void client.subscribe(change=>{if(active)session.observe(change);}).then(value=>{if(!active){value();return;}stop=value;watching.current=true;render(v=>v+1);},()=>{if(active){setWatchFailed(true);session.invalidate();}});
  return()=>{active=false;watching.current=false;stop?.();stopState();session.dispose();};
 },[client,session]);
 useLayoutEffect(()=>{session.invalidate();setReview(null);setAck(false);},[session,allowed.read,allowed.scope]);
 useLayoutEffect(()=>{if(review&&!session.canSubmit(review)){setReview(null);setAck(false);closeButton.current?.focus();}},[review,state.stale,state.busy,state.capacityBlocked,session,allowed.scope]);
 useLayoutEffect(()=>{if(review)cancelButton.current?.focus();},[review]);
 // A queued own notice can arrive after the reply. Opening still belongs to
 // the same explicit read; it performs no extra getter or automatic mutation.
 useLayoutEffect(()=>{if(!review&&state.view?.canLeave&&!state.reading&&!state.stale){const action=session.review();if(action){setAck(false);setReview(action);}}},[review,state.view,state.reading,state.stale,session]);
 function cancel(){session.cancelReview();setReview(null);setAck(false);closeButton.current?.focus();}
 function keys(event:KeyboardEvent){
  if(event.key==="Escape"){event.preventDefault();event.stopPropagation();if(review)cancel();else close();}
  // Leave has no Enter shortcut, including while its checkbox has focus.
  if(event.key==="Enter"){event.preventDefault();event.stopPropagation();}
  if(event.key==="Tab"){const controls=Array.from(root.current?.querySelectorAll<HTMLElement>('button:not(:disabled),input:not(:disabled)')??[]).filter(e=>e.getClientRects().length>0),first=controls[0],last=controls.at(-1);
   if(event.shiftKey&&document.activeElement===first){event.preventDefault();last?.focus();}else if(!event.shiftKey&&document.activeElement===last){event.preventDefault();first?.focus();}}
 }
 return createPortal(<dialog ref={root} className="clear-history-panel chat-leave-panel" aria-modal="true" aria-label={t("Leave group or channel")} aria-busy={state.reading||state.busy} onKeyDown={keys} onCancel={event=>{event.preventDefault();if(review)cancel();else close();}}>
  <header><h2>{t(review?"Confirm leaving this chat":"Leave group or channel")}</h2><button ref={closeButton} type="button" onClick={close}>{t("Close")}</button></header>
  <div className="chat-leave-body">
   {review?<section className="chat-leave-review" aria-label={t("Reviewed leave")}>
    <dl><dt>{t("Account")}</dt><dd dir="auto">{review.view.accountLabel}</dd><dt>{t("Platform")}</dt><dd>{platform}</dd><dt>{t("Whole chat")}</dt><dd dir="auto">{review.view.peerLabel}</dd><dt>{t("Chat kind")}</dt><dd>{t(review.view.kind==="broadcast"?"Broadcast channel":review.view.kind==="supergroup"?"Supergroup":"Basic group")}</dd></dl>
    <p>{t(max?"Leave this group or channel as this account. You may lose access to its MAX history and new messages. Returning may require an invitation or approval. Contact Hub will keep its existing cached history and files. This does not delete the group or channel or other participants' messages. There is no automatic rejoin or undo here.":leaveWarning)}</p>
    <label><input type="checkbox" checked={ack} onChange={event=>setAck(event.target.checked)}/><span>{t("I understand the reviewed account and chat, and that leaving has no automatic undo.")}</span></label>
   </section>:<>
    <p>{t("Explicitly review the original group or channel before leaving once. Cached history and files are kept.")}</p>
    <button type="button" disabled={!session.canRead()} onClick={()=>{void session.read().then(()=>{const action=session.review();if(action){setAck(false);setReview(action);}});}}>{t("Review leaving this chat")}</button>
    {state.reading&&<p role="status">{t("Reading the original chat for review…")}</p>}
    {watchFailed&&<p role="status">{t("Could not watch this action. Close and reopen it.")}</p>}
    {state.notice&&<p role="status">{renderNotice(state.notice)}</p>}
    {state.view&&!state.view.canLeave&&<p role="status">{t("Leaving is unavailable for this observation. No leave was sent.")}</p>}
    {state.capacityBlocked&&<p role="status">{t("Group action history is full of pending or unknown attempts. New changes are unavailable in this session.")}</p>}
    <section aria-label={t("Chat leave attempts")} aria-live="polite">{state.receipts.map(receipt=><div className="clear-history-receipt chat-leave-receipt" key={receipt.id}>
     <strong>{t(receipt.phase==="pending"?"Chat leave pending":receipt.phase==="acknowledged"?"Chat leave acknowledged":"Chat leave outcome unknown")}</strong>
     <p dir="auto">{receipt.accountLabel}</p><p dir="auto">{platform} · {receipt.targetLabel}</p>
     <p>{t(receipt.phase==="pending"?"One leave is pending. This action is not replayed. Cached history and files are kept.":receipt.phase==="acknowledged"?(max?"MAX confirmed departure. Contact Hub kept its cached history and files.":"Telegram acknowledged this leave. Contact Hub kept its cached history and files. This does not promise permanent membership state on other clients."):"The leave outcome is unknown. This attempt cannot be retried. Cached history and files are kept.")}</p>
     {receipt.phase!=="acknowledged"&&<button type="button" disabled={!session.canStatus(receipt.id)} onClick={()=>{void session.status(receipt.id);}}>{t("Check this leave attempt")}</button>}
    </div>)}</section>
   </>}
  </div>
  {review&&<div className="clear-history-buttons"><button type="button" ref={cancelButton} onClick={cancel}>{t("Cancel")}</button><button type="button" className="clear-history-destructive" disabled={!ack||!session.canSubmit(review)} onClick={()=>{const original=review;setReview(null);setAck(false);void session.perform(original);closeButton.current?.focus();}}>{t(review.view.kind==="broadcast"?"Leave this channel":"Leave this group")}</button></div>}
 </dialog>,document.body);
}
