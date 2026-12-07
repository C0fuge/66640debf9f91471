import { chatNoticeRead } from "../chatNoticeRead";
import { useLayoutEffect,useMemo,useRef,useState } from "react";
import type { AccountSummary,ChatSummary,CoreClient,PluginSummary } from "../../core";
import { useLocale } from "../../i18n";
import { groupInviteLinkAccess,groupInviteLinkSession,type InviteAction } from "./groupInviteLink";
import "./group-metadata.css";

export function GroupInviteLinkPanel({client,row,account,plugin,close}:{client:CoreClient;row:ChatSummary;account:AccountSummary;plugin:PluginSummary;close:()=>void}){
  const {t,renderNotice}=useLocale(),root=useRef<HTMLElement>(null),closeButton=useRef<HTMLButtonElement>(null),confirm=useRef<HTMLButtonElement>(null),newIntentInput=useRef<HTMLInputElement>(null);
  const permission=groupInviteLinkAccess(client,account,plugin,row),access=useRef(permission),watching=useRef(false);access.current=permission;
  const session=useMemo(()=>groupInviteLinkSession(client,{...row.thread},()=>({...access.current,read:access.current.read&&watching.current}),plugin.pluginId),[client,row.thread.accountId,row.thread.chatId,row.thread.topicId,plugin.pluginId]);
  const [,render]=useState(0),[watchFailed,setWatchFailed]=useState(false),[review,setReview]=useState<InviteAction|null>(null),reviewOpener=useRef<HTMLButtonElement|null>(null),restoreReview=useRef(false);
  useLayoutEffect(()=>{
    let active=true;session.activate();const noticeRead=chatNoticeRead(row.thread,()=>session.snapshot().reading,listener=>session.subscribe(listener));const stopState=session.subscribe(()=>render(value=>value+1));closeButton.current?.focus();let stop:(()=>void)|undefined;
    void client.subscribe(change=>{if(active&&noticeRead.consume(change))return;if(active&&(change.kind==="reset"||change.kind==="inventory"||change.kind==="storageUnavailable"||change.kind==="account"&&change.accountId===row.thread.accountId||change.kind==="chatInvalidated"&&change.accountId===row.thread.accountId&&change.chatId===row.thread.chatId))session.invalidate(true);})
      .then(unsubscribe=>{if(!active){unsubscribe();return;}stop=unsubscribe;watching.current=true;render(value=>value+1);},()=>{if(active){setWatchFailed(true);session.invalidate(true);}});
    return()=>{active=false;watching.current=false;stop?.();stopState();noticeRead.dispose();session.dispose();};
  },[client,row.thread.accountId,session]);
  useLayoutEffect(()=>{session.invalidate(true);setReview(null);},[session,permission.read,permission.use]);
  const state=session.snapshot();
  useLayoutEffect(()=>{if(review&&(!session.canReview(review.revoke)||review.revision!==state.revision||review.targetTitle!==state.view?.title)){restoreReview.current=true;setReview(null);}},[review,state.revision,state.view,state.busy,session]);
  useLayoutEffect(()=>{if(review){if(confirm.current?.disabled)newIntentInput.current?.focus();else confirm.current?.focus();}else if(restoreReview.current){restoreReview.current=false;if(reviewOpener.current?.isConnected&&!reviewOpener.current.disabled)reviewOpener.current.focus();else closeButton.current?.focus();}},[review]);
  const cancel=()=>{restoreReview.current=true;setReview(null);};
  const start=(revoke:boolean,opener:HTMLButtonElement)=>{if(session.canReview(revoke)&&state.view?.title!==null&&state.view?.title!==undefined){reviewOpener.current=opener;setReview({revoke,targetTitle:state.view.title,revision:state.revision,newIntent:false});}};
  const status=(phase:string)=>phase==="pending"?t("Pending"):phase==="unknown"?t("Outcome unknown"):phase==="acknowledged"?t("Acknowledged"):t("Refused");
  return <section ref={root} className="group-metadata-panel group-invite-link-panel" role="dialog" aria-busy={state.reading||state.busy} aria-modal="true" aria-label={t("Group invite link")}
    onKeyDown={event=>{if(event.key==="Escape"){event.stopPropagation();if(review)cancel();else close();}
      if(event.key==="Tab"){const controls=Array.from(root.current?.querySelectorAll<HTMLElement>('button:not(:disabled),input:not(:disabled),output[tabindex="0"]')??[]).filter(element=>element.getClientRects().length>0),first=controls[0],last=controls.at(-1);
        if(event.shiftKey&&document.activeElement===first){event.preventDefault();last?.focus();}else if(!event.shiftKey&&document.activeElement===last){event.preventDefault();first?.focus();}}}}>
    <header><h2>{t("Group invite link")}</h2><button ref={closeButton} type="button" onClick={close}>{t("Close")}</button></header>
    <strong dir="auto">{row.title||t("Group or channel")}</strong><p>{account.label||plugin.name}</p>
    <p>{t("Read only observes an existing permanent link owned by this account. Creation is unavailable here.")}</p>
    <p>{t("Private links are shown as selectable text for at most 60 seconds from the read. Other clients can change them at any time.")}</p>
    <button type="button" disabled={!permission.read||!watching.current||state.busy} onClick={()=>{setReview(null);void session.read();}}>{t("Read / Refresh invite link")}</button>
    {watchFailed&&<p role="status">{t("Could not watch invite links. Reopen this panel.")}</p>}
    {state.reading&&<p role="status">{t("Reading invite link…")}</p>}
    {state.busy&&!state.reading&&!state.receipts.some(receipt=>receipt.phase==="pending")&&<p role="status">{t("Another chat info action is pending for this account.")}</p>}
    {state.notice&&<p role="status">{renderNotice(state.notice)}</p>}
    {state.capacityBlocked&&<p role="status">{t("Group action history is full of pending or unknown attempts. New changes are unavailable in this session.")}</p>}
    <div className="group-metadata-receipts" aria-live="polite">{state.receipts.map(receipt=><div key={receipt.id}><strong>{t("Group invite link")} · {status(receipt.phase)}</strong><p dir="auto">{receipt.targetLabel}</p><p>{receipt.operation==="rotate"?t("Replace and revoke current link"):t("Use current link")}</p><p>{renderNotice(receipt.notice)}</p></div>)}</div>
    <p>{t("Fresh observed target")}</p><output className="group-metadata-observed" aria-label={t("Observed invite target")} dir="auto">{state.view?.title??t("Unknown")}</output>
    <p>{t("Current private invite link")}</p><output className="group-metadata-observed group-invite-secret" tabIndex={state.view?.link?0:undefined} aria-label={t("Observed invite link")} dir="ltr">{state.view?.link??t("Unavailable")}</output>
    {state.result!==null&&<><p>{t("Confirmed private invite link")}</p><output className="group-metadata-observed group-invite-secret" tabIndex={0} aria-label={t("Confirmed invite link")} dir="ltr">{state.result}</output></>}
    <button type="button" disabled={!!review||!session.canReview(false)} onClick={event=>start(false,event.currentTarget)}>{t("Use current link")}</button>
    <button className="group-invite-destructive" type="button" disabled={!!review||!session.canReview(true)} onClick={event=>start(true,event.currentTarget)}>{t("Replace and revoke current link")}</button>
    {!state.view?.link&&<p>{t("No supported current permanent link is available. Creating a missing link is unavailable here.")}</p>}
    {review&&<div className="group-metadata-review" role="group" aria-label={t("Confirm invite action")}>
      <h3>{review.revoke?t("Replace and revoke current link"):t("Use current link")}</h3><p dir="auto" aria-label={t("Reviewed invite target")}>{review.targetTitle}</p>
      <p>{review.revoke?t("The displayed current link will stop admitting users. A replacement permanent link is requested."):t("Confirm this existing current link for this target. No link will be created.")}</p>
      <output className="group-invite-secret" aria-label={t("Reviewed current invite link")} dir="ltr">{state.view?.link}</output>
      {session.unknown()&&<label className="group-new-intent"><input ref={newIntentInput} type="checkbox" checked={review.newIntent} onChange={event=>setReview({...review,newIntent:event.target.checked})}/><span>{t("I reviewed the earlier unknown outcome and want a separate new action.")}</span></label>}
      <button ref={confirm} className={review.revoke?"group-invite-destructive":undefined} type="button" disabled={!session.canSubmit(review)} onClick={()=>{const submitted=review;setReview(null);void session.perform(submitted);closeButton.current?.focus();}}>{review.revoke?t("Confirm replacement and revocation"):t("Confirm use of current link")}</button>
      <button type="button" onClick={cancel}>{t("Cancel")}</button>
    </div>}
  </section>;
}
