import { chatNoticeRead } from "../chatNoticeRead";
import { useId,useLayoutEffect,useMemo,useRef,useState } from "react";
import type { AccountSummary,ChatSummary,CoreClient,PluginSummary } from "../../core";
import { useLocale } from "../../i18n";
import { groupSlowModeAccess,groupSlowModeSession,type SlowModeAction } from "./groupSlowMode";
import "./group-metadata.css";

export function GroupSlowModePanel({client,row,account,plugin,close}:{client:CoreClient;row:ChatSummary;account:AccountSummary;plugin:PluginSummary;close:()=>void}){
  const {t,renderNotice,formatNumber}=useLocale(),inputId=useId(),root=useRef<HTMLElement>(null),closeButton=useRef<HTMLButtonElement>(null),confirm=useRef<HTMLButtonElement>(null),newIntentInput=useRef<HTMLInputElement>(null);
  const permission=groupSlowModeAccess(client,account,plugin,row),access=useRef(permission),watching=useRef(false);access.current=permission;
  const session=useMemo(()=>groupSlowModeSession(client,{...row.thread},()=>({...access.current,read:access.current.read&&watching.current})),[client,row.thread.accountId,row.thread.chatId,row.thread.topicId]);
  const [,render]=useState(0),[watchFailed,setWatchFailed]=useState(false),[review,setReview]=useState<SlowModeAction|null>(null),reviewOpener=useRef<HTMLButtonElement|null>(null),restoreReview=useRef(false);
  const choiceSignature=permission.choices.join(",");
  useLayoutEffect(()=>{
    let active=true;session.activate();const noticeRead=chatNoticeRead(row.thread,()=>session.snapshot().reading,listener=>session.subscribe(listener));const stopState=session.subscribe(()=>render(value=>value+1));closeButton.current?.focus();let stop:(()=>void)|undefined;
    void client.subscribe(change=>{if(active&&noticeRead.consume(change))return;if(active&&(change.kind==="reset"||change.kind==="inventory"||change.kind==="storageUnavailable"||change.kind==="account"&&change.accountId===row.thread.accountId||change.kind==="chatInvalidated"&&change.accountId===row.thread.accountId&&change.chatId===row.thread.chatId))session.invalidate(true);})
      .then(unsubscribe=>{if(!active){unsubscribe();return;}stop=unsubscribe;watching.current=true;render(value=>value+1);},()=>{if(active){setWatchFailed(true);session.invalidate(true);}});
    return()=>{active=false;watching.current=false;stop?.();stopState();noticeRead.dispose();session.dispose();};
  },[client,row.thread.accountId,session]);
  useLayoutEffect(()=>{session.invalidate(true);setReview(null);},[session,permission.read,permission.set,choiceSignature]);
  const state=session.snapshot(),fresh=!state.stale&&!!state.view?.context&&permission.set&&watching.current&&!state.busy;
  const observed=state.view?.seconds,value=state.draft??(typeof observed==="number"&&state.view?.choices.includes(observed)?observed:undefined);
  useLayoutEffect(()=>{if(review&&(!fresh||!session.canReview(review.seconds)||review.targetTitle!==state.view?.title)){restoreReview.current=true;setReview(null);}},[review,fresh,state.view,session]);
  useLayoutEffect(()=>{if(review){if(confirm.current?.disabled)newIntentInput.current?.focus();else confirm.current?.focus();}else if(restoreReview.current){restoreReview.current=false;if(reviewOpener.current?.isConnected&&!reviewOpener.current.disabled)reviewOpener.current.focus();else closeButton.current?.focus();}},[review]);
  const cancel=()=>{restoreReview.current=true;setReview(null);};
  const interval=(seconds:number)=>seconds===0?t("Off"):seconds===5?t("5s"):seconds===10?t("10s"):seconds===30?t("30s"):seconds===60?t("1m"):seconds===300?t("5m"):seconds===900?t("15m"):seconds===3600?t("1h"):t("{seconds} seconds",{seconds:formatNumber(seconds)});
  const exact=(seconds:number)=>{const label=interval(seconds),number=t("{seconds} seconds",{seconds:formatNumber(seconds)});return label===number?number:`${label} · ${number}`;};
  const status=(phase:string)=>phase==="pending"?t("Pending"):phase==="unknown"?t("Outcome unknown"):phase==="acknowledged"?t("Acknowledged"):t("Refused");
  return <section ref={root} className="group-metadata-panel group-slow-mode-panel" role="dialog" aria-busy={state.reading||state.busy} aria-modal="true" aria-label={t("Group slow mode")}
    onKeyDown={event=>{if(event.key==="Escape"){event.stopPropagation();if(review)cancel();else close();}
      if(event.key==="Tab"){const controls=Array.from(root.current?.querySelectorAll<HTMLElement>('button:not(:disabled),input:not(:disabled),select:not(:disabled)')??[]).filter(element=>element.getClientRects().length>0),first=controls[0],last=controls.at(-1);
        if(event.shiftKey&&document.activeElement===first){event.preventDefault();last?.focus();}else if(!event.shiftKey&&document.activeElement===last){event.preventDefault();first?.focus();}}}}>
    <header><h2>{t("Group slow mode")}</h2><button ref={closeButton} type="button" onClick={close}>{t("Close")}</button></header>
    <strong dir="auto">{row.title||t("Group or channel")}</strong><p>{account.label||plugin.name}</p>
    <p>{t("Slow mode applies to the whole supergroup, including every forum topic.")}</p>
    <p>{t("Only a fresh creator or ban-users admin observation allows a change. Other members remain read-only.")}</p>
    <p>{t("Other clients may change the same group during an action. This editor cannot reserve or isolate a change.")}</p>
    <button type="button" disabled={!permission.read||!watching.current||state.busy} onClick={()=>{setReview(null);void session.read();}}>{t("Read / Refresh slow mode")}</button>
    {watchFailed&&<p role="status">{t("Could not watch slow mode. Reopen this editor.")}</p>}
    {state.reading&&<p role="status">{t("Reading slow mode…")}</p>}
    {state.busy&&!state.reading&&!state.receipts.some(receipt=>receipt.phase==="pending")&&<p role="status">{t("Another chat info action is pending for this account.")}</p>}
    {state.notice&&<p role="status">{renderNotice(state.notice)}</p>}
    {state.capacityBlocked&&<p role="status">{t("Group action history is full of pending or unknown attempts. New changes are unavailable in this session.")}</p>}
    {state.view&&state.stale&&<p role="status">{t("This slow mode view is stale. Read again before saving.")}</p>}
    <div className="group-metadata-receipts" aria-live="polite">{state.receipts.map(receipt=><div key={receipt.id}><strong>{t("Group slow mode")} · {status(receipt.phase)}</strong><p dir="auto">{receipt.targetLabel}</p><pre>{exact(receipt.seconds)}</pre><p>{renderNotice(receipt.notice)}</p></div>)}</div>
    <p>{t("Fresh observed target")}</p><output className="group-metadata-observed" aria-label={t("Observed slow mode target")} dir="auto">{state.view?.title??t("Unknown")}</output>
    <p>{t("Fresh observed value")}</p><output className="group-metadata-observed" aria-label={t("Observed slow mode")}>{state.view?.seconds==null?t("Unknown"):exact(state.view.seconds)}</output>
    <fieldset disabled={!fresh||!state.view?.canSet||!!review}><legend>{t("New slow mode interval")}</legend>
      <label htmlFor={inputId}>{t("Slow mode interval")}</label><select id={inputId} value={value??""} onChange={event=>{if(event.target.value!=="")session.edit(Number(event.target.value));}}>
        <option value="" disabled>{t("Choose an advertised interval")}</option>{state.view?.choices.map(seconds=><option key={seconds} value={seconds}>{interval(seconds)}</option>)}
      </select>
      <button type="button" disabled={value===undefined||!session.canReview(value)} onClick={event=>{if(value!==undefined&&state.view?.title!==null&&state.view?.title!==undefined&&session.canReview(value)){reviewOpener.current=event.currentTarget;setReview({seconds:value,targetTitle:state.view.title,newIntent:false});}}}>{t("Review slow mode change")}</button>
    </fieldset>
    {!fresh&&<p>{t("Slow mode is read-only until a supported fresh interval and rights observation is available.")}</p>}
    {review&&<div className="group-metadata-review" role="group" aria-label={t("Confirm slow mode change")}>
      <h3>{t("Confirm slow mode change")}</h3><p dir="auto" aria-label={t("Reviewed slow mode target")}>{review.targetTitle}</p>
      <p>{t("Whole supergroup, including every forum topic.")}</p><pre aria-label={t("Exact proposed interval")}>{exact(review.seconds)}</pre>
      {session.unknown()&&<label className="group-new-intent"><input ref={newIntentInput} type="checkbox" checked={review.newIntent} onChange={event=>setReview({...review,newIntent:event.target.checked})}/><span>{t("I reviewed the earlier unknown outcome and want a separate new action.")}</span></label>}
      <button ref={confirm} type="button" disabled={!session.canSubmit(review)} onClick={()=>{const submitted=review;setReview(null);void session.perform(submitted);closeButton.current?.focus();}}>{t("Confirm slow mode change")}</button>
      <button type="button" onClick={cancel}>{t("Cancel")}</button>
    </div>}
  </section>;
}
