import { chatNoticeRead } from "./chatNoticeRead";
import type { KeyboardEvent } from "react";
import { useLayoutEffect,useMemo,useRef,useState } from "react";
import { createPortal } from "react-dom";
import type { AccountSummary,ChatSummary,CoreClient,PluginSummary } from "../core";
import { useLocale } from "../i18n";
import { clearHistoryAccess,clearHistorySession,type ClearAction } from "./clearHistory";
import "./clear-history.css";
export function ClearHistoryPanel({client,row,account,plugin,close}:{client:CoreClient;row:ChatSummary;account:AccountSummary;plugin:PluginSummary;close:()=>void}){
 const {t,renderNotice}=useLocale(),root=useRef<HTMLDialogElement>(null),reviewRoot=useRef<HTMLDialogElement>(null),closeButton=useRef<HTMLButtonElement>(null),cancelButton=useRef<HTMLButtonElement>(null),watching=useRef(false);
 const allowed=clearHistoryAccess(client,account,plugin,row),access=useRef(allowed);access.current=allowed;
 const session=useMemo(()=>clearHistorySession(client,{...row.thread},()=>({...access.current,read:access.current.read&&watching.current})),[client,row.thread.accountId,row.thread.chatId,row.thread.topicId]);
 const [,render]=useState(0),[review,setReview]=useState<ClearAction|null>(null),[ack,setAck]=useState(false),[overlap,setOverlap]=useState(false),[watchFailed,setWatchFailed]=useState(false);
 const state=session.snapshot(),unknown=state.receipts.some(r=>r.phase==="unknown");
 useLayoutEffect(()=>{const dialog=root.current!;dialog.showModal();closeButton.current?.focus();return()=>dialog.close();},[]);
 useLayoutEffect(()=>{let active=true,stop:(()=>void)|undefined;session.activate();const noticeRead=chatNoticeRead(row.thread,()=>session.snapshot().reading,listener=>session.subscribe(listener));const stopState=session.subscribe(()=>render(v=>v+1));
  void client.subscribe(change=>{if(active&&noticeRead.consume(change))return;if(active&&(change.kind==="reset"||change.kind==="inventory"||change.kind==="storageUnavailable"||change.kind==="account"&&change.accountId===row.thread.accountId||change.kind==="chatInvalidated"&&change.accountId===row.thread.accountId&&change.chatId===row.thread.chatId||(change.kind==="topics"||change.kind==="historyClear")&&change.accountId===row.thread.accountId&&change.chatId===row.thread.chatId))session.invalidate();})
   .then(value=>{if(!active){value();return;}stop=value;watching.current=true;render(v=>v+1);},()=>{if(active){setWatchFailed(true);session.invalidate();}});
  return()=>{active=false;watching.current=false;stop?.();stopState();noticeRead.dispose();session.dispose();};
 },[client,session,row.thread.accountId,row.thread.chatId]);
 useLayoutEffect(()=>{session.invalidate();setReview(null);setAck(false);setOverlap(false);},[session,allowed.read,allowed.scope]);
 useLayoutEffect(()=>{if(review&&!session.canSubmit(review)){setReview(null);setAck(false);setOverlap(false);closeButton.current?.focus();}},[review,state.stale,state.busy,state.capacityBlocked,session,allowed.scope]);
 useLayoutEffect(()=>{if(!review)return;const dialog=reviewRoot.current!;dialog.showModal();cancelButton.current?.focus();return()=>dialog.close();},[review]);
 function cancel(){session.cancelReview();setReview(null);setAck(false);setOverlap(false);closeButton.current?.focus();}
 function keys(event:KeyboardEvent){if(event.key==="Escape"){event.preventDefault();event.stopPropagation();if(review)cancel();else close();}
  // No form, Enter submission or destructive keyboard shortcut. Native button
  // activation remains available only after deliberately focusing that button.
  if(event.key==="Tab"){const scope=review?reviewRoot.current:root.current,controls=Array.from(scope?.querySelectorAll<HTMLElement>('button:not(:disabled),input:not(:disabled)')??[]).filter(e=>e.getClientRects().length>0),first=controls[0],last=controls.at(-1);
   if(event.shiftKey&&document.activeElement===first){event.preventDefault();last?.focus();}else if(!event.shiftKey&&document.activeElement===last){event.preventDefault();first?.focus();}}
 }
 return createPortal(<dialog ref={root} className="clear-history-panel" aria-modal="true" aria-label={t("Clear chat history")} aria-busy={state.reading||state.busy} onKeyDown={keys} onCancel={event=>{event.preventDefault();if(review)cancel();else close();}}>
  <div inert={review!==null}><header><h2>{t("Clear chat history")}</h2><button ref={closeButton} type="button" onClick={close}>{t("Close")}</button></header>
   <p>{t("Review one whole ordinary private chat or active basic group in Telegram, for this account only.")}</p>
   <button type="button" disabled={!session.canRead()} onClick={()=>{void session.read();}}>{t("Review clear history")}</button>
   {state.reading&&<p role="status">{t("Reading the original chat for review…")}</p>}
   {watchFailed&&<p role="status">{t("Could not watch this action. Close and reopen it.")}</p>}
   {state.notice&&<p role="status">{renderNotice(state.notice)}</p>}
   {state.view&&!state.view.canClear&&<p role="status">{t("History clearing is unavailable for this chat. No action was sent.")}</p>}
   {state.capacityBlocked&&<p role="status">{t("Group action history is full of pending or unknown attempts. New changes are unavailable in this session.")}</p>}
   {session.canReview()&&<button type="button" onClick={()=>{const action=session.review();if(action){setAck(false);setOverlap(false);setReview(action);}}}>{t("Open clear history confirmation")}</button>}
   <section aria-label={t("History clear attempts")} aria-live="polite">{state.receipts.map(receipt=><div className="clear-history-receipt" key={receipt.id}>
    <strong>{t(receipt.phase==="pending"?"History clear pending":receipt.phase==="acknowledged"?"History clear acknowledged":"History clear outcome unknown")}</strong>
    <p dir="auto">{receipt.accountLabel}</p><p dir="auto">Telegram · {receipt.targetLabel}</p><p>{t("Reviewed point: {boundary}",{boundary:receipt.boundaryId})}</p>
    <p>{t(receipt.phase==="pending"?"Telegram completion and the local cache commit are pending. This action is not replayed.":receipt.phase==="acknowledged"?"Telegram acknowledged completion and cached ordinary records through the reviewed point were removed. Later messages are kept.":"Clearing may have partially completed. Existing cached messages may be stale. This outcome stays unknown; it is not retried or repaired automatically.")}</p>
    {receipt.phase!=="acknowledged"&&<button type="button" disabled={!session.canStatus(receipt.id)} onClick={()=>{void session.status(receipt.id);}}>{t("Check original attempt status")}</button>}
   </div>)}</section>
  </div>
  {review&&<dialog ref={reviewRoot} className="clear-history-panel clear-history-review" aria-modal="true" aria-label={t("Confirm clearing this account history")} onCancel={event=>{event.preventDefault();event.stopPropagation();cancel();}}>
   <h3>{t("Confirm clearing this account history")}</h3>
   <div className="clear-history-review-body"><dl><dt>{t("Account")}</dt><dd dir="auto">{review.view.accountLabel}</dd><dt>{t("Platform")}</dt><dd>Telegram</dd><dt>{t("Whole chat")}</dt><dd dir="auto">{review.view.peerLabel}</dd><dt>{t("Chat kind")}</dt><dd>{t(review.view.kind==="dm"?"Private chat":"Basic group")}</dd><dt>{t("Reviewed point")}</dt><dd>{review.view.boundaryId}</dd></dl>
   <p>{t("Clear this account's history in this whole chat through the reviewed point. Messages that arrive later are kept. Other participants keep their copies. Contact Hub cannot undo this.")}</p>
   <p>{t("Cached ordinary message records through this point are removed only after Telegram acknowledges completion and the local transaction commits.")}</p>
   <p>{t("Scheduled messages, retained sending records, downloaded files, exports and backups may remain. This is not secure erasure or a purge across devices.")}</p>
   {unknown&&<><p>{t("An earlier attempt remains unknown. Actual work must settle before a separate fresh review can proceed. A new attempt may clear an overlapping range.")}</p><label><input type="checkbox" checked={overlap} onChange={event=>setOverlap(event.target.checked)}/><span>{t("I reviewed the earlier unknown outcome and want a separate new action.")}</span></label></>}
   <label><input type="checkbox" checked={ack} onChange={event=>setAck(event.target.checked)}/><span>{t("I understand the reviewed scope and that Contact Hub cannot undo this clearing.")}</span></label>
   </div><div className="clear-history-buttons"><button type="button" ref={cancelButton} onClick={cancel}>{t("Cancel")}</button><button type="button" className="clear-history-destructive" disabled={!ack||unknown&&!overlap||!session.canSubmit(review)} onClick={()=>{const original=review;setReview(null);setAck(false);setOverlap(false);void session.perform(original);closeButton.current?.focus();}}>{t("Clear history for this account")}</button></div>
  </dialog>}
 </dialog>,document.body);
}
