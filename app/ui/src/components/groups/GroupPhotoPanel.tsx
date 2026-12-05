import { chatNoticeRead } from "../chatNoticeRead";
import { useLayoutEffect,useMemo,useRef,useState } from "react";
import { createPortal } from "react-dom";
import type { AccountSummary,ChatSummary,CoreClient,PluginSummary } from "../../core";
import { groupPhotoRemoveLabel } from "../../i18n/features";
import { useLocale } from "../../i18n";
import { groupPhotoAccess,groupPhotoSession,type PhotoAction } from "./groupPhoto";
import { groupPhotoUploadSession,photoUploadAvailable,type PhotoUploadAction } from "./groupPhotoUpload";
import "./group-metadata.css";

export function GroupPhotoPanel({client,row,account,plugin,close}:{client:CoreClient;row:ChatSummary;account:AccountSummary;plugin:PluginSummary;close:()=>void}){
  const {t,renderNotice,locale}=useLocale(),root=useRef<HTMLDialogElement>(null),reviewRoot=useRef<HTMLDialogElement>(null),uploadRoot=useRef<HTMLDialogElement>(null),uploadCancel=useRef<HTMLButtonElement>(null),closeButton=useRef<HTMLButtonElement>(null),cancelButton=useRef<HTMLButtonElement>(null),reviewOpener=useRef<HTMLButtonElement|null>(null),restoreReview=useRef(false);
  const base=groupPhotoAccess(client,account,plugin,row),permission={...base,upload:photoUploadAvailable(client,base,plugin.negotiatedApi,plugin.capabilities?.["group.photo.upload"])},access=useRef(permission),watching=useRef(false);access.current=permission;
  const session=useMemo(()=>groupPhotoSession(client,{...row.thread},()=>({...access.current,read:access.current.read&&watching.current})),[client,row.thread.accountId,row.thread.chatId,row.thread.topicId]);
  const upload=useMemo(()=>groupPhotoUploadSession(client,{...row.thread},()=>({...access.current,upload:access.current.upload&&watching.current})),[client,row.thread.accountId,row.thread.chatId,row.thread.topicId]);
  const [uploadReview,setUploadReview]=useState<PhotoUploadAction|null>(null);
  const [,render]=useState(0),[watchFailed,setWatchFailed]=useState(false),[review,setReview]=useState<PhotoAction|null>(null);
  useLayoutEffect(()=>{const dialog=root.current!;dialog.showModal();return()=>dialog.close();},[]);
  useLayoutEffect(()=>{
    let active=true;session.activate();const noticeRead=chatNoticeRead(row.thread,()=>session.snapshot().reading||upload.snapshot().reading,listener=>{const a=session.subscribe(listener),b=upload.subscribe(listener);return()=>{a();b();};});const stopState=session.subscribe(()=>render(value=>value+1)),stopUpload=upload.subscribe(()=>render(value=>value+1));closeButton.current?.focus();let stop:(()=>void)|undefined;
    void client.subscribe(change=>{if(active&&noticeRead.consume(change))return;if(active&&(change.kind==="reset"||change.kind==="inventory"||change.kind==="storageUnavailable"||change.kind==="account"&&change.accountId===row.thread.accountId||change.kind==="chatInvalidated"&&change.accountId===row.thread.accountId&&change.chatId===row.thread.chatId||change.kind==="topics"&&change.accountId===row.thread.accountId&&change.chatId===row.thread.chatId)){session.invalidate(true);upload.invalidate(true);}})
      .then(unsubscribe=>{if(!active){unsubscribe();return;}stop=unsubscribe;watching.current=true;upload.activate();render(value=>value+1);},()=>{if(active){setWatchFailed(true);session.invalidate(true);upload.invalidate(true);}});
    return()=>{active=false;watching.current=false;stop?.();stopState();noticeRead.dispose();stopUpload();session.dispose();upload.dispose();};
  },[client,row.thread.accountId,row.thread.chatId,session,upload]);
  useLayoutEffect(()=>{session.invalidate(true);upload.invalidate(true);setReview(null);setUploadReview(null);},[session,upload,permission.read,permission.set,permission.upload,permission.scope]);
  const state=session.snapshot(),uploadState=upload.snapshot();
  useLayoutEffect(()=>{if(uploadReview&&!upload.reviewMatches(uploadReview)){upload.cancelReview();restoreReview.current=true;setUploadReview(null);}},[uploadReview,uploadState.reading,uploadState.busy,uploadState.review,uploadState.capacityBlocked,upload,permission.scope]);
  useLayoutEffect(()=>{if(uploadReview){const dialog=uploadRoot.current!;dialog.showModal();uploadCancel.current?.focus();return()=>dialog.close();}else if(restoreReview.current){restoreReview.current=false;if(reviewOpener.current?.isConnected&&!reviewOpener.current.disabled)reviewOpener.current.focus();else closeButton.current?.focus();}},[uploadReview?.revision]);
  const cancelUpload=()=>{upload.cancelReview();restoreReview.current=true;setUploadReview(null);};
  useLayoutEffect(()=>{if(review&&!session.reviewMatches(review)){session.cancelReview();restoreReview.current=true;setReview(null);}},[review,state.stale,state.busy,state.view,state.capacityBlocked,session,permission.scope]);
  useLayoutEffect(()=>{if(review){const dialog=reviewRoot.current!;dialog.showModal();cancelButton.current?.focus();return()=>dialog.close();}else if(restoreReview.current){restoreReview.current=false;if(reviewOpener.current?.isConnected&&!reviewOpener.current.disabled)reviewOpener.current.focus();else closeButton.current?.focus();}},[review?.revision]);
  const cancel=()=>{session.cancelReview();restoreReview.current=true;setReview(null);};
  const status=(phase:string)=>phase==="pending"?t("Pending"):phase==="unknown"?t("Outcome unknown"):phase==="acknowledged"?t("Acknowledged"):t("Refused");
  const observed=state.stale?t("Unknown"):state.view?.state==="present"?t("Current group photo present"):state.view?.state==="absent"?t("No current group photo"):t("Current group photo unavailable");
  // The chat column is hidden on mobile while a thread is open. Keep both native
  // dialogs outside that ancestor without replacing their session on resize.
  return createPortal(<dialog ref={root} className="message-action-dialog group-metadata-panel group-photo-panel" aria-modal="true" aria-label={t("Group photo")} aria-busy={state.reading||state.busy||uploadState.reading||uploadState.busy}
    onCancel={event=>{event.preventDefault();event.stopPropagation();if(uploadReview)cancelUpload();else if(review)cancel();else close();}}
    onKeyDown={event=>{if(event.key==="Escape"){event.stopPropagation();event.preventDefault();if(uploadReview)cancelUpload();else if(review)cancel();else close();}
      if(event.key==="Tab"){const scope=uploadReview?uploadRoot.current:review?reviewRoot.current:root.current,controls=Array.from(scope?.querySelectorAll<HTMLElement>('button:not(:disabled),input:not(:disabled)')??[]).filter(element=>element.getClientRects().length>0),first=controls[0],last=controls.at(-1);
        if(event.shiftKey&&document.activeElement===first){event.preventDefault();last?.focus();}else if(!event.shiftKey&&document.activeElement===last){event.preventDefault();first?.focus();}}}}>
    <div inert={review!==null||uploadReview!==null}>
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
      <section className="group-photo-upload" aria-label={t("Upload group photo")}>
        <p>{t("Choose a square opaque RGB8 PNG, 160–1024 pixels per side, up to 1 MiB.")}</p>
        <p>{t("Selected copies share a retained limit of 16 with file attachments. Completed uploads retain their copy.")}</p>
        <button type="button" disabled={!upload.canChoose()} onClick={()=>{void upload.choose();}}>{t("Choose image")}</button>
        {!permission.upload&&<p>{t("Photo upload is unavailable for this account or connection. Removal support is separate.")}</p>}
        {uploadState.reading&&<p role="status">{t("Reading selected image…")}</p>}
        {(uploadState.uncertain||uploadState.selection?.state==="choosing"||uploadState.selection?.state==="copying")&&<p role="status">{t("Selection is pending or uncertain. Check only the original selection; no second chooser will open.")}</p>}
        {uploadState.requestKey&&<button type="button" disabled={!upload.canRecover()} onClick={()=>{void upload.recover();}}>{t("Check original selection")}</button>}
        {uploadState.selection?.name&&<p className="group-photo-label" aria-label={t("Selected image name")} dir="auto">{uploadState.selection.name}</p>}
        {uploadState.selection?.size!==null&&uploadState.selection?.size!==undefined&&<p>{uploadState.selection.width} × {uploadState.selection.height} · {uploadState.selection.size} {t("bytes")}</p>}
        {uploadState.image&&<img className="group-photo-selected-image" src={uploadState.image} alt={t("Full selected group image")}/>}
        {uploadState.notice&&<p role="status">{renderNotice(uploadState.notice)}</p>}
        <button type="button" disabled={!upload.canCancel()} onClick={()=>{void upload.cancelSelection();}}>{t("Discard selection")}</button>
        <button type="button" disabled={!upload.canReview()} onClick={event=>{reviewOpener.current=event.currentTarget;void upload.review().then(action=>{if(action)setUploadReview(action);});}}>{t("Review upload")}</button>
      </section>
      <div className="group-metadata-receipts" aria-live="polite">{state.receipts.map(receipt=><div key={receipt.id}><strong>{t("Group photo")} · {status(receipt.phase)}</strong><p className="group-photo-label" dir="auto">{receipt.accountLabel}</p><p className="group-photo-label" dir="auto">{receipt.targetLabel}</p><p>{t(receipt.operation==="set"?"Set photo":receipt.operation==="replace"?"Replace current photo":"Remove group photo")}</p><p>{renderNotice(receipt.notice)}</p></div>)}</div>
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
    {uploadReview&&<dialog ref={uploadRoot} className="message-action-dialog group-metadata-panel group-metadata-review group-photo-review group-photo-upload-review" onCancel={event=>{event.preventDefault();event.stopPropagation();cancelUpload();}} aria-modal="true" aria-label={t(uploadReview.operation==="set"?"Confirm setting group photo":"Confirm replacing group photo")}>
      <h3>{t(uploadReview.operation==="set"?"Confirm setting group photo":"Confirm replacing group photo")}</h3>
      <p>{t("Account")}</p><p className="group-photo-label" aria-label={t("Upload reviewed account")} dir="auto">{uploadReview.accountLabel}</p>
      <p>{t("Group or channel")}</p><p className="group-photo-label" aria-label={t("Upload reviewed group")} dir="auto">{uploadReview.targetTitle}</p>
      <img className="group-photo-selected-image" src={uploadReview.image} alt={t("Full reviewed group image")}/>
      <p className="group-photo-label" aria-label={t("Upload reviewed image name")} dir="auto">{uploadReview.name}</p>
      <p>{uploadReview.width} × {uploadReview.height} · {uploadReview.size} {t("bytes")}</p>
      <p>{t("The full selected image is uploaded without local cropping. Telegram may process the image.")}</p>
      <p>{t("Other clients may change the group photo during this action. Telegram does not reserve the photo for this review.")}</p>
      {upload.unknown()&&<label className="group-new-intent"><input type="checkbox" checked={uploadReview.newIntent} onChange={event=>setUploadReview(Object.freeze({...uploadReview,newIntent:event.target.checked}))}/><span>{t("I reviewed the earlier unknown outcome and want a separate new action.")}</span></label>}
      <button ref={uploadCancel} type="button" onClick={cancelUpload}>{t("Cancel")}</button>
      <button type="button" disabled={!upload.canSubmit(uploadReview)} onClick={()=>{const submitted=uploadReview;setUploadReview(null);void upload.perform(submitted);closeButton.current?.focus();}}>{t(uploadReview.operation==="set"?"Set photo":"Replace current photo")}</button>
    </dialog>}
  </dialog>,document.body);
}
