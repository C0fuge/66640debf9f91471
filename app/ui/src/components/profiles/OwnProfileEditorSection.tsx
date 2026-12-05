import { useEffect,useId,useImperativeHandle,useLayoutEffect,useMemo,useRef,useState,type Ref } from "react";
import type { CoreClient } from "../../core";
import { ownProfileFields,validOwnProfileChange } from "../../core/ownProfile";
import { useLocale } from "../../i18n";
import { ownProfileEditor,watchOwnProfileEditor } from "./ownProfile";
import { userWork } from "./userControls";
export interface OwnProfileEditorHandle {close():boolean;invalidate():void}
const labels={firstName:"First name",lastName:"Last name",bio:"Bio"} as const;
const receiptNotices={pending:"Profile changes are pending. This attempt cannot be repeated.",acknowledged:"Telegram acknowledged these profile changes and a full read confirmed them. Read explicitly before another edit.",refused:"This profile change attempt was refused and cannot be retried.",unknown:"The profile change outcome is unknown. This attempt cannot be retried."} as const;
export function OwnProfileEditorSection({ref,client,accountId,userId,available,fresh,current}:{
  ref?:Ref<OwnProfileEditorHandle>;client:CoreClient;accountId:string;userId:string;available:boolean;fresh:boolean;current:()=>boolean;
}){
  const {t,renderNotice}=useLocale(),prefix=useId(),button=useRef<HTMLButtonElement>(null),readButton=useRef<HTMLButtonElement>(null),reviewFocus=useRef(false),restore=useRef(false),[,render]=useState(0);
  const session=useMemo(()=>ownProfileEditor(client,accountId,userId),[client,accountId,userId]),ledger=useMemo(()=>userWork(client),[client]);
  const allowed=useRef({available,current});allowed.current={available,current};
  const watch=useRef<ReturnType<typeof watchOwnProfileEditor>|null>(null),state=session.snapshot(),receipts=ledger.ownProfileReceipts(accountId,userId);
  const watching=watch.current?.snapshot(),busy=state.busy||ledger.writing(accountId),canRead=available&&watching?.watching&&!busy;
  useEffect(()=>{const controller=watchOwnProfileEditor(client,accountId,userId,session,()=>render(value=>value+1),()=>allowed.current.available&&allowed.current.current());watch.current=controller;
    return()=>{controller.dispose();if(watch.current===controller)watch.current=null;};},[client,accountId,userId,session]);
  useLayoutEffect(()=>{if(!available)session.invalidate();},[available,session]);
  useLayoutEffect(()=>{if(restore.current&&!state.requested){restore.current=false;const card=button.current?.closest('.profile-card');
    const fallback=card?.querySelector<HTMLButtonElement>('footer button:not(:disabled)');(button.current&&!button.current.disabled?button.current:fallback)?.focus();}},[state.requested,busy,fresh]);
  useLayoutEffect(()=>{if(reviewFocus.current&&!state.review&&!busy){reviewFocus.current=false;readButton.current?.focus();}},[state.review,busy]);
  function close(){if(state.review){reviewFocus.current=true;session.cancelReview();render(value=>value+1);return true;}const opened=session.close();restore.current=opened;render(value=>value+1);return opened;}
  useImperativeHandle(ref,()=>({close,invalidate(){session.invalidate();render(value=>value+1);}}),[session,state.review]);
  function edit(field:typeof ownProfileFields[number],kind:"preserve"|"set"|"clear",value=""){
    const change=structuredClone(state.change);if(field==="firstName"&&kind==="clear")return;
    if(field==="firstName")change.firstName=kind==="set"?{kind,value}:{kind:"preserve"};else change[field]=kind==="set"?{kind,value}:{kind};session.edit(change);render(value=>value+1);
  }
  const valid=validOwnProfileChange(state.change),canReview=canRead&&session.canReview(),view=state.view;
  return <section className="own-profile-editor" aria-label={t("Own profile editing")}>
    {fresh&&<button ref={button} type="button" disabled={!available||!watching?.watching||!fresh||busy||state.requested} onClick={()=>{session.start();render(value=>value+1);}}>{t("Edit my name and bio")}</button>}
    {state.requested&&<div className="own-profile-fields">
      <h3>{t("My name and bio")}</h3>
      <p>{t("Read the original profile explicitly, choose changes, then review them before saving once.")}</p>
      {watching?.failed&&<p role="status">{t("Could not watch account changes. Close and reopen the profile.")}</p>}
      {state.busy&&<p role="status">{t("Working on this profile request…")}</p>}
      {state.notice&&<p role="status">{renderNotice(state.notice)}</p>}
      {view&&<><p className="profile-context" dir="auto">{view.accountLabel}</p>
        {view.profile&&<section aria-label={t(state.stale?"Previous profile fields":"Observed profile fields")}>
          <h4>{t(state.stale?"Previous profile fields":"Observed profile fields")}</h4>
          <dl className="profile-fields">{ownProfileFields.map(field=><div key={field}><dt>{t(labels[field])}</dt><dd dir="auto">{view.profile![field]||t("Empty")}</dd></div>)}</dl>
        </section>}
      </>}
      {!state.review&&<>
        <button ref={readButton} type="button" disabled={!canRead} onClick={()=>void watch.current?.read()}>{t("Read my profile fields")}</button>
        {view?.profile&&<div role="group" aria-label={t("Choose own profile changes")}>
          <p>{t("Preserve keeps the original observation. Clear explicitly removes the last name or bio.")}</p>
          {ownProfileFields.map(field=><div className="own-profile-field" key={field}>
            <label htmlFor={`${prefix}-${field}-intent`}>{t(labels[field])}</label>
            <select id={`${prefix}-${field}-intent`} aria-label={t("{field} intent",{field:t(labels[field])})} disabled={!canRead||!view.canEdit||state.stale} value={state.change[field].kind}
              onChange={event=>edit(field,event.target.value as "preserve"|"set"|"clear")}>
              <option value="preserve">{t("Preserve")}</option><option value="set">{t("Set explicitly")}</option>{field!=="firstName"&&<option value="clear">{t("Clear explicitly")}</option>}
            </select>
            {state.change[field].kind==="set"&&(field==="bio"?<textarea id={`${prefix}-${field}`} aria-label={t("New {field}",{field:t(labels[field])})} autoComplete="off" spellCheck={false} disabled={!canRead||state.stale}
              value={(state.change[field] as {kind:"set";value:string}).value} onChange={event=>edit(field,"set",event.target.value)}/>
              :<input id={`${prefix}-${field}`} type="text" aria-label={t("New {field}",{field:t(labels[field])})} autoComplete="off" spellCheck={false} disabled={!canRead||state.stale}
                value={(state.change[field] as {kind:"set";value:string}).value} onChange={event=>edit(field,"set",event.target.value)}/>)}
          </div>)}
          {!valid&&<p role="status">{t("Use nonempty changes within 64 name units or 70 bio units; choose Clear explicitly for removal.")}</p>}
          <button type="button" disabled={!canReview} onClick={()=>void watch.current?.confirm()}>{t("Review my profile changes")}</button>
        </div>}
      </>}
      {state.review&&<section className="own-profile-review" role="group" aria-label={t("Review my profile changes")}>
        <h4>{t("Review my profile changes")}</h4><p dir="auto">{state.review.accountLabel}</p>
        <p>{t("These exact choices will be sent once. Other clients can still change this profile.")}</p>
        <table><thead><tr><th>{t("Field")}</th><th>{t("Before")}</th><th>{t("After")}</th></tr></thead><tbody>
          {state.review.changedFields.map(field=><tr key={field}><th>{t(labels[field])}</th><td dir="auto">{state.review!.before[field]||t("Empty")}</td><td dir="auto">{state.review!.after[field]||t("Empty")}</td></tr>)}
        </tbody></table>
        {state.review.changedFields.some(field=>field!=="firstName"&&state.review!.after[field]==="")&&<p role="status">{t("The selected last name or bio will be cleared.")}</p>}
        <div className="own-profile-buttons"><button type="button" onClick={()=>{reviewFocus.current=true;session.cancelReview();render(value=>value+1);}}>{t("Cancel review")}</button>
          <button type="button" disabled={!canRead} onClick={()=>void watch.current?.submit()}>{t("Save my profile changes")}</button></div>
      </section>}
      <button type="button" onClick={()=>{session.close();restore.current=true;render(value=>value+1);}}>{t("Close profile editor")}</button>
    </div>}
    {receipts.length>0&&<section className="own-profile-receipts" aria-label={t("Profile change attempts")}>
      <h4>{t("Profile change attempts")}</h4>
      {receipts.map(row=><div key={row.localId} className="own-profile-receipt"><p dir="auto">{row.accountLabel}</p><p role="status">{t(receiptNotices[row.status])}</p>
        {row.attempt!==null?<button type="button" disabled={row.checking||state.busy} onClick={()=>void ledger.ownProfileStatus(row.localId)}>{t("Check this profile attempt")}</button>
          :row.status==="unknown"&&<p>{t("No receipt was received. This attempt cannot be checked or retried.")}</p>}
      </div>)}
    </section>}
  </section>;
}
