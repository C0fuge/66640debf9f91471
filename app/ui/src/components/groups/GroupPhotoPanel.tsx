import { useLayoutEffect,useMemo,useRef,useState } from "react";
import { createPortal } from "react-dom";
import type { AccountSummary,ChatSummary,CoreClient,PluginSummary } from "../../core";
import { groupPhotoRemoveLabel } from "../../i18n/features";
import { useLocale } from "../../i18n";
import { groupPhotoAccess,groupPhotoSession,type PhotoAction } from "./groupPhoto";
import "./group-metadata.css";

export function GroupPhotoPanel({client,row,account,plugin,close}:{client:CoreClient;row:ChatSummary;account:AccountSummary;plugin:PluginSummary;close:()=>void}){
  const {t,renderNotice,locale}=useLocale(),root=useRef<HTMLDialogElement>(null),reviewRoot=useRef<HTMLDialogElement>(null),closeButton=useRef<HTMLButtonElement>(null),cancelButton=useRef<HTMLButtonElement>(null),reviewOpener=useRef<HTMLButtonElement|null>(null),restoreReview=useRef(false);
  const permission=groupPhotoAccess(client,account,plugin,row),access=useRef(permission),watching=useRef(false);access.current=permission;
  const session=useMemo(()=>groupPhotoSession(client,{...row.thread},()=>({...access.current,read:access.current.read&&watching.current})),[client,row.thread.accountId,row.thread.chatId,row.thread.topicId]);
  const [,render]=useState(0),[watchFailed,setWatchFailed]=useState(false),[review,setReview]=useState<PhotoAction|null>(null);
  useLayoutEffect(()=>{const dialog=root.current!;dialog.showModal();return()=>dialog.close();},[]);
  useLayoutEffect(()=>{
    let active=true;session.activate();const stopState=session.subscribe(()=>render(value=>value+1));closeButton.current?.focus();let stop:(()=>void)|undefined;
    void client.subscribe(change=>{if(active&&(change.kind==="reset"||change.kind==="inventory"||change.kind==="storageUnavailable"||change.kind==="account"&&change.accountId===row.thread.accountId||change.kind==="topics"&&change.accountId===row.thread.accountId&&change.chatId===row.thread.chatId))session.invalidate(true);})
      .then(unsubscribe=>{if(!active){unsubscribe();return;}stop=unsubscribe;watching.current=true;render(value=>value+1);},()=>{if(active){setWatchFailed(true);session.invalidate(true);}});
    return()=>{active=false;watching.current=false;stop?.();stopState();session.dispose();};
  },[client,row.thread.accountId,row.thread.chatId,session]);
  useLayoutEffect(()=>{session.invalidate(true);setReview(null);},[session,permission.read,permission.set,permission.scope]);
  const state=session.snapshot();
  useLayoutEffect(()=>{if(review&&!session.reviewMatches(review)){session.cancelReview();restoreReview.current=true;setReview(null);}},[review,state.stale,state.busy,state.view,state.capacityBlocked,session,permission.scope]);
  useLayoutEffect(()=>{if(review){const dialog=reviewRoot.current!;dialog.showModal();cancelButton.current?.focus();return()=>dialog.close();}else if(restoreReview.current){restoreReview.current=false;if(reviewOpener.current?.isConnected&&!reviewOpener.current.disabled)reviewOpener.current.focus();else closeButton.current?.focus();}},[review?.revision]);
  const cancel=()=>{session.cancelReview();restoreReview.current=true;setReview(null);};
  const status=(phase:string)=>phase==="pending"?t("Pending"):phase==="unknown"?t("Outcome unknown"):phase==="acknowledged"?t("Acknowledged"):t("Refused");
  const observed=state.stale?t("Unknown"):state.view?.state==="present"?t("Current group photo present"):state.view?.state==="absent"?t("No current group photo"):t("Current group photo unavailable");
  // The chat column is hidden on mobile while a thread is open. Keep both native
  // dialogs outside that ancestor without replacing their session on resize.
  return createPortal(<dialog ref={root} className="message-action-dialog group-metadata-panel group-photo-panel" aria-modal="true" aria-label={t("Group photo")} aria-busy={state.reading||state.busy}
    onCancel={event=>{event.preventDefault();event.stopPropagation();if(review)cancel();else close();}}
    onKeyDown={event=>{if(event.key==="Escape"){event.stopPropagation();event.preventDefault();if(review)cancel();else close();}
      if(event.key==="Tab"){const scope=review?reviewRoot.current:root.current,controls=Array.from(scope?.querySelectorAll<HTMLElement>('button:not(:disabled),input:not(:disabled)')??[]).filter(element=>element.getClientRects().length>0),first=controls[0],last=controls.at(-1);
        if(event.shiftKey&&document.activeElement===first){event.preventDefault();last?.focus();}else if(!event.shiftKey&&document.activeElement===last){event.preventDefault();first?.focus();}}}}>
    <div inert={review!==null}>
      <header><h2>{t("Group photo")}</h2><button ref={closeButton} type="button" onClick={close}>{t("Close")}</button></header>
      <strong className="group-photo-label" dir="auto">{row.title||t("Group or channel")}</strong><p className="group-photo-label" dir="auto">{account.label||plugin.name}</p>
      <p>{t("Check the current photo of the whole group. Only the owner or an administrator with permission to change group information can remove a supported photo.")}</p>
      <button type="button" disabled={!session.canRead()||!watching.current} onClick={()=>{void session.read();}}>{t("Check current photo")}</button>
      {watchFailed&&<p role="status">{t("Could not watch group photo. Reopen this editor.")}</p>}
      {state.reading&&<p role="status">{t("Checking current group photo…")}</p>}
      {state.busy&&!state.reading&&!state.receipts.some(receipt=>receipt.phase==="pending")&&<p role="status">{t("Another chat info action is pending for this account.")}</p>}
      {state.notice&&<p role="status">{renderNotice(state.notice)}</p>}
      {state.capacityBlocked&&<p role="status">{t("Group action history is full of pending or unknown attempts. New changes are unavailable in this session.")}</p>}
      {state.view&&state.stale&&<p role="status">{t("This photo observation is stale. Check again before removal.")}</p>}
      <p>{t("Fresh observed target")}</p><output className="group-metadata-observed group-photo-label" aria-label={t("Observed photo group")} dir="auto">{state.stale?t("Unknown"):state.view?.title??t("Unknown")}</output>
      <p>{t("Fresh observed value")}</p><output className="group-metadata-observed" aria-label={t("Observed group photo")}>{observed}</output>
      <button type="button" disabled={!session.canReview()} onClick={event=>{const action=session.review();if(action){reviewOpener.current=event.currentTarget;setReview(action);}}}>{t("Remove group photo")}</button>
      {!session.canReview()&&<p>{t("Removal is read-only until a fresh present photo and removal permission are available. An absent or unavailable photo cannot be removed here.")}</p>}
      <div className="group-metadata-receipts" aria-live="polite">{state.receipts.map(receipt=><div key={receipt.id}><strong>{t("Group photo")} · {status(receipt.phase)}</strong><p className="group-photo-label" dir="auto">{receipt.accountLabel}</p><p className="group-photo-label" dir="auto">{receipt.targetLabel}</p><p>{t("Remove group photo")}</p><p>{renderNotice(receipt.notice)}</p></div>)}</div>
    </div>
    {review&&<dialog ref={reviewRoot} className="message-action-dialog group-metadata-panel group-metadata-review group-photo-review" onCancel={event=>{event.preventDefault();event.stopPropagation();cancel();}} aria-modal="true" aria-label={t("Confirm group photo removal")}>
      <h3>{t("Confirm group photo removal")}</h3><p>{t("Remove the current group photo for everyone?")}</p>
      <p>{t("Account")}</p><p className="group-photo-label" aria-label={t("Reviewed photo account")} dir="auto">{review.accountLabel}</p>
      <p>{t("Group or channel")}</p><p className="group-photo-label" aria-label={t("Reviewed photo group")} dir="auto">{review.targetTitle}</p>
      <p>{t("Remove group photo")}</p><p>{t("Other clients may change the group photo during this action. Telegram does not reserve the photo for this review.")}</p>
      {session.unknown()&&<label className="group-new-intent"><input type="checkbox" checked={review.newIntent} onChange={event=>setReview(Object.freeze({...review,newIntent:event.target.checked}))}/><span>{t("I reviewed the earlier unknown outcome and want a separate new action.")}</span></label>}
      <button ref={cancelButton} type="button" onClick={cancel}>{t("Cancel")}</button>
      <button type="button" disabled={!session.canSubmit(review)} onClick={()=>{const submitted=review;setReview(null);void session.perform(submitted);closeButton.current?.focus();}}>{groupPhotoRemoveLabel[locale]}</button>
    </dialog>}
  </dialog>,document.body);
}
