import { chatNoticeRead } from "../chatNoticeRead";
import { useId,useLayoutEffect,useMemo,useRef,useState } from "react";
import type { AccountSummary,ChatSummary,CoreClient,PluginSummary } from "../../core";
import { useLocale } from "../../i18n";
import { groupMetadataAccess,groupMetadataSession,type MetadataAction,type MetadataField } from "./groupMetadata";
import "./group-metadata.css";

export function GroupMetadataPanel({client,row,account,plugin,close}:{client:CoreClient;row:ChatSummary;account:AccountSummary;plugin:PluginSummary;close:()=>void}){
  const {t,renderNotice}=useLocale(),inputId=useId(),root=useRef<HTMLElement>(null),closeButton=useRef<HTMLButtonElement>(null),confirm=useRef<HTMLButtonElement>(null),newIntentInput=useRef<HTMLInputElement>(null);
  const targetLabel=row.title||t("Group or channel"),permission=groupMetadataAccess(client,account,plugin,row),access=useRef(permission),watching=useRef(false);access.current=permission;
  const session=useMemo(()=>groupMetadataSession(client,{...row.thread},targetLabel,()=>({...access.current,read:access.current.read&&watching.current})),[client,row.thread.accountId,row.thread.chatId,row.thread.topicId]);
  const [,render]=useState(0),[watchFailed,setWatchFailed]=useState(false),[review,setReview]=useState<MetadataAction|null>(null),reviewOpener=useRef<HTMLButtonElement|null>(null),restoreReview=useRef(false);
  useLayoutEffect(()=>{
    let active=true;session.activate();const noticeRead=chatNoticeRead(row.thread,()=>session.snapshot().reading,listener=>session.subscribe(listener));const stopState=session.subscribe(()=>render(value=>value+1));closeButton.current?.focus();let stop:(()=>void)|undefined;
    void client.subscribe(change=>{if(active&&noticeRead.consume(change))return;if(active&&(change.kind==="reset"||change.kind==="inventory"||change.kind==="storageUnavailable"||change.kind==="account"&&change.accountId===row.thread.accountId||change.kind==="chatInvalidated"&&change.accountId===row.thread.accountId&&change.chatId===row.thread.chatId))session.invalidate(true);})
      .then(unsubscribe=>{if(!active){unsubscribe();return;}stop=unsubscribe;watching.current=true;render(value=>value+1);},()=>{if(active){setWatchFailed(true);session.invalidate(true);}});
    return()=>{active=false;watching.current=false;stop?.();stopState();noticeRead.dispose();session.dispose();};
  },[client,row.thread.accountId,session]);
  useLayoutEffect(()=>{session.invalidate(true);setReview(null);},[session,permission.read,permission.title,permission.about]);
  const state=session.snapshot(),fresh=!state.stale&&!!state.view?.context&&permission.read&&watching.current&&!state.busy;
  const values={title:state.draft.title??state.view?.title??"",about:state.draft.about??state.view?.about??""};
  useLayoutEffect(()=>{if(review&&(!fresh||!session.canReview(review.field,review.value))){restoreReview.current=true;setReview(null);}},[review,fresh,state.view,session]);
  useLayoutEffect(()=>{if(review){if(confirm.current?.disabled)newIntentInput.current?.focus();else confirm.current?.focus();}else if(restoreReview.current){restoreReview.current=false;if(reviewOpener.current?.isConnected&&!reviewOpener.current.disabled)reviewOpener.current.focus();else closeButton.current?.focus();}},[review]);
  const cancel=()=>{restoreReview.current=true;setReview(null);};
  const name=(field:MetadataField)=>field==="title"?t("Group title"):t("Group description");
  const begin=(field:MetadataField,value:string,opener:HTMLButtonElement)=>{if(session.canReview(field,value)){reviewOpener.current=opener;setReview({field,value,newIntent:false});}};
  const status=(phase:string)=>phase==="pending"?t("Pending"):phase==="unknown"?t("Outcome unknown"):phase==="acknowledged"?t("Acknowledged"):t("Refused");
  return <section ref={root} className="group-metadata-panel" role="dialog" aria-busy={state.reading||state.busy} aria-modal="true" aria-label={t("Group title and description")}
    onKeyDown={event=>{if(event.key==="Escape"){event.stopPropagation();if(review)cancel();else close();}
      if(event.key==="Tab"){const controls=Array.from(root.current?.querySelectorAll<HTMLElement>('button:not(:disabled),input:not(:disabled),textarea:not(:disabled)')??[]).filter(element=>element.getClientRects().length>0),first=controls[0],last=controls.at(-1);
        if(event.shiftKey&&document.activeElement===first){event.preventDefault();last?.focus();}else if(!event.shiftKey&&document.activeElement===last){event.preventDefault();first?.focus();}}}}>
    <header><h2>{t("Group title and description")}</h2><button ref={closeButton} type="button" onClick={close}>{t("Close")}</button></header>
    <strong dir="auto">{targetLabel}</strong><p>{account.label||plugin.name}</p>
    <p>{t("Whole group or channel, including a forum parent. Each field needs its own fresh read and confirmation.")}</p>
    <p>{t("Only confirmed creators and admins allowed to change chat info can edit here. Other members remain read-only.")}</p>
    <p>{t("Other clients may change the same group during an action. This editor cannot reserve or isolate a change.")}</p>
    <button type="button" disabled={!permission.read||!watching.current||state.busy} onClick={()=>{setReview(null);void session.read();}}>{t("Read / Refresh group info")}</button>
    {watchFailed&&<p role="status">{t("Could not watch group info. Reopen this editor.")}</p>}
    {state.reading&&<p role="status">{t("Reading group info…")}</p>}
    {state.busy&&!state.reading&&!state.receipts.some(receipt=>receipt.phase==="pending")&&<p role="status">{t("Another chat info action is pending for this account.")}</p>}
    {state.notice&&<p role="status">{renderNotice(state.notice)}</p>}
    {state.capacityBlocked&&<p role="status">{t("Group action history is full of pending or unknown attempts. New changes are unavailable in this session.")}</p>}
    {state.view&&state.stale&&<p role="status">{t("This group info view is stale. Read again before saving a field.")}</p>}
    <div className="group-metadata-receipts" aria-live="polite">{state.receipts.map(receipt=><div key={receipt.id}><strong>{name(receipt.field)} · {status(receipt.phase)}</strong><pre>{receipt.value}</pre><p>{renderNotice(receipt.notice)}</p></div>)}</div>
    {(["title","about"] as const).map(field=>{
      const observed=state.view?.[field],allowed=field==="title"?state.view?.canEditTitle:state.view?.canEditAbout,disabled=!fresh||!allowed||!permission[field]||!!review;
      return <fieldset key={field} disabled={disabled}><legend>{name(field)}</legend>
        <p>{t("Fresh observed value")}</p><output className="group-metadata-observed" aria-label={field==="title"?t("Observed group title"):t("Observed group description")}>{observed==null?t("Unknown"):observed===""?t(field==="about"?"Known empty description":"Known empty title"):observed}</output>
        <label htmlFor={`${inputId}-${field}`}>{field==="title"?t("New group title"):t("New group description")}</label>
        {field==="title"?<input id={`${inputId}-${field}`} maxLength={128} value={values[field]} onChange={event=>session.edit(field,event.target.value)}/>:<textarea id={`${inputId}-${field}`} maxLength={255} rows={4} value={values[field]} onChange={event=>session.edit(field,event.target.value)}/>}
        <p>{field==="title"?t("Local title limit: 1–128 UTF-16 units, with nonblank text."):t("Local description limit: 0–255 UTF-16 units. Empty text explicitly clears the description.")}</p>
        <button type="button" disabled={!session.canReview(field,values[field])} onClick={event=>begin(field,values[field],event.currentTarget)}>{field==="title"?t("Review title change"):t("Review description change")}</button>
        {field==="about"&&<button type="button" disabled={!session.canReview(field,"")} onClick={event=>{session.edit("about","");begin("about","",event.currentTarget);}}>{t("Review description clear")}</button>}
        {!allowed&&<p>{t("This field is read-only until a supported fresh rights observation is available.")}</p>}
      </fieldset>;
    })}
    {review&&<div className="group-metadata-review" role="group" aria-label={t("Confirm group change")}>
      <h3>{t("Confirm group change")}</h3><p>{targetLabel} · {name(review.field)}</p>
      <p>{t("Exact proposed text")}</p><pre aria-label={t("Exact proposed text")}>{review.value}</pre>
      {review.field==="about"&&review.value===""&&<p>{t("This explicitly clears the whole group's description.")}</p>}
      {session.unknown(review.field)&&<label className="group-new-intent"><input ref={newIntentInput} type="checkbox" checked={review.newIntent} onChange={event=>setReview({...review,newIntent:event.target.checked})}/><span>{t("I reviewed the earlier unknown outcome and want a separate new action.")}</span></label>}
      <button ref={confirm} type="button" disabled={!session.canSubmit(review)} onClick={()=>{const submitted=review;setReview(null);void session.perform(submitted);closeButton.current?.focus();}}>{review.field==="about"&&review.value===""?t("Confirm description clear"):t("Confirm group change")}</button>
      <button type="button" onClick={cancel}>{t("Cancel")}</button>
    </div>}
  </section>;
}
