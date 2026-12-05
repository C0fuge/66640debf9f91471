import { chatNoticeRead } from "../chatNoticeRead";
import { useLayoutEffect,useMemo,useRef,useState } from "react";
import type { AccountSummary,ChatSummary,CoreClient,PluginSummary } from "../../core";
import { useLocale } from "../../i18n";
import { basePermissionKeys,groupPermissionsAccess,groupPermissionsSession,permissionKeys,type PermissionKey,type PermissionPatch,type PermissionsAction } from "./groupPermissions";
import { permissionMeaning } from "./permissionMeaning";
import "./group-metadata.css";

export function GroupPermissionsPanel({client,row,account,plugin,close}:{client:CoreClient;row:ChatSummary;account:AccountSummary;plugin:PluginSummary;close:()=>void}){
  const {t,renderNotice}=useLocale(),root=useRef<HTMLElement>(null),closeButton=useRef<HTMLButtonElement>(null),confirm=useRef<HTMLButtonElement>(null),newIntentInput=useRef<HTMLInputElement>(null);
  const permission=groupPermissionsAccess(client,account,plugin,row),access=useRef(permission),watching=useRef(false);access.current=permission;
  const session=useMemo(()=>groupPermissionsSession(client,row.thread,()=>({...access.current,read:access.current.read&&watching.current})),[client,row.thread.accountId,row.thread.chatId,row.thread.topicId]);
  const [,render]=useState(0),[watchFailed,setWatchFailed]=useState(false),[review,setReview]=useState<PermissionsAction|null>(null),reviewOpener=useRef<HTMLButtonElement|null>(null),restoreReview=useRef(false);
  const keySignature=JSON.stringify(permission.keys);
  useLayoutEffect(()=>{
    let active=true;session.activate();const noticeRead=chatNoticeRead(row.thread,()=>session.snapshot().reading,listener=>session.subscribe(listener));const stopState=session.subscribe(()=>render(value=>value+1));closeButton.current?.focus();let stop:(()=>void)|undefined;
    void client.subscribe(change=>{if(active&&noticeRead.consume(change))return;if(active&&(change.kind==="reset"||change.kind==="inventory"||change.kind==="storageUnavailable"||change.kind==="account"&&change.accountId===row.thread.accountId||change.kind==="chatInvalidated"&&change.accountId===row.thread.accountId&&change.chatId===row.thread.chatId))session.invalidate(true);})
      .then(unsubscribe=>{if(!active){unsubscribe();return;}stop=unsubscribe;watching.current=true;render(value=>value+1);},()=>{if(active){setWatchFailed(true);session.invalidate(true);}});
    return()=>{active=false;watching.current=false;stop?.();stopState();noticeRead.dispose();session.dispose();};
  },[client,row.thread.accountId,session]);
  useLayoutEffect(()=>{session.invalidate(true);setReview(null);},[session,permission.read,permission.set,keySignature]);
  const state=session.snapshot(),fresh=!state.stale&&!!state.view?.context&&permission.set&&watching.current&&!state.busy;
  useLayoutEffect(()=>{if(review&&(!fresh||!session.canSubmit({...review,newIntent:true}))){restoreReview.current=true;setReview(null);}},[review,fresh,state.view,session]);
  useLayoutEffect(()=>{if(review){if(confirm.current?.disabled)newIntentInput.current?.focus();else confirm.current?.focus();}else if(restoreReview.current){restoreReview.current=false;if(reviewOpener.current?.isConnected&&!reviewOpener.current.disabled)reviewOpener.current.focus();else closeButton.current?.focus();}},[review]);
  const cancel=()=>{restoreReview.current=true;setReview(null);};
  const label=(key:PermissionKey)=>t(permissionMeaning[key]);
  const displayedKeys=permission.keys.length===14?permissionKeys:basePermissionKeys;
  const sendingUnavailable=permission.keys.length===14&&!!state.view?.permissions&&state.view.permissions.send_plain===undefined;
  const valueLabel=(value:boolean|undefined)=>value===undefined?t("Unknown"):value?t("Default allowed"):t("Default restricted");
  const patchText=(patch:PermissionPatch)=>permissionKeys.filter(key=>Object.hasOwn(patch,key)).map(key=>`${label(key)}: ${valueLabel(patch[key])}`).join("\n");
  const status=(phase:string)=>phase==="pending"?t("Pending"):phase==="unknown"?t("Outcome unknown"):phase==="acknowledged"?t("Acknowledged"):t("Refused");
  return <section ref={root} className="group-metadata-panel group-permissions-panel" role="dialog" aria-busy={state.reading||state.busy} aria-modal="true" aria-label={t("Group permissions")}
    onKeyDown={event=>{if(event.key==="Escape"){event.stopPropagation();if(review)cancel();else close();}
      if(event.key==="Tab"){const controls=Array.from(root.current?.querySelectorAll<HTMLElement>('button:not(:disabled),input:not(:disabled)')??[]).filter(element=>element.getClientRects().length>0&&!element.closest('fieldset:disabled')),first=controls[0],last=controls.at(-1);
        if(event.shiftKey&&document.activeElement===first){event.preventDefault();last?.focus();}else if(!event.shiftKey&&document.activeElement===last){event.preventDefault();first?.focus();}}}}>
    <header><h2>{t("Group permissions")}</h2><button ref={closeButton} type="button" onClick={close}>{t("Close")}</button></header>
    <strong dir="auto">{row.title||t("Group or channel")}</strong><p>{account.label||plugin.name}</p>
    <p>{t("Edit supported ordinary-member defaults. Individual exceptions and admin rights are not edited.")}</p>
    <p>{t("Defaults apply to the whole group, including forum topics. They do not describe every member's effective permissions.")}</p>
    <p>{t("Other clients may change the same group during an action. This editor cannot reserve or isolate a change.")}</p>
    <button type="button" disabled={!permission.read||!watching.current||state.busy} onClick={()=>{setReview(null);void session.read();}}>{t("Read / Refresh permissions")}</button>
    {watchFailed&&<p role="status">{t("Could not watch group permissions. Reopen this editor.")}</p>}
    {state.reading&&<p role="status">{t("Reading group permissions…")}</p>}
    {state.busy&&!state.reading&&!state.receipts.some(receipt=>receipt.phase==="pending")&&<p role="status">{t("Another chat info action is pending for this account.")}</p>}
    {state.notice&&<p role="status">{renderNotice(state.notice)}</p>}
    {state.capacityBlocked&&<p role="status">{t("Group action history is full of pending or unknown attempts. New changes are unavailable in this session.")}</p>}
    {state.view&&state.stale&&<p role="status">{t("This permissions view is stale. Read again before saving. Local choices are preserved.")}</p>}
    <div className="group-metadata-receipts" aria-live="polite">{state.receipts.map(receipt=><div key={receipt.id}><strong>{t("Group permissions")} · {status(receipt.phase)}</strong><p dir="auto">{receipt.targetLabel}</p><pre>{receipt.meanings.map(entry=>`${t(entry.meaning)}: ${valueLabel(entry.allowed)}`).join("\n")}</pre><p>{renderNotice(receipt.notice)}</p></div>)}</div>
    <p>{t("Fresh observed target")}</p><output className="group-metadata-observed" aria-label={t("Observed permissions target")} dir="auto">{state.view?.title??t("Unknown")}</output>
    <fieldset disabled={!fresh||!state.view?.canSet||!!review}><legend>{t("Ordinary-member defaults")}</legend>
      {permission.keys.length===14&&<p>{t("Sending controls support separate media choices. Stickers, GIFs, games and inline-bot content change together. Link previews require text; reactions do not configure the group's allowed reaction list.")}</p>}
      {sendingUnavailable&&<p role="status">{t("Sending defaults are unavailable for this group's current form. Invite, pin and group-info defaults can still be edited when authorized.")}</p>}
      {displayedKeys.map(key=>{const observed=state.view?.permissions?.[key],chosen=state.draft[key]??observed,unavailable=sendingUnavailable&&!basePermissionKeys.some(base=>base===key);return <div className="group-permission-row" key={key}>
        {unavailable?<p>{label(key)} · {t("Unavailable")}</p>:<label><input type="checkbox" role="switch" checked={chosen??false} disabled={!state.view?.writableKeys.includes(key)} aria-label={label(key)} onChange={event=>session.edit(key,event.target.checked)}/><span>{label(key)}</span></label>}
        <output aria-label={t("Observed default: {permission}",{permission:label(key)})}>{t("Fresh observed value")}: {valueLabel(observed)}</output>
      </div>;})}
      {state.dependency&&<p role="status">{renderNotice(state.dependency)}</p>}
      <button type="button" disabled={!session.canReview(state.patch)} onClick={event=>{const action=session.review();if(action){reviewOpener.current=event.currentTarget;setReview(action);}}}>{t("Review permission changes")}</button>
    </fieldset>
    {!fresh&&<p>{t("Permissions are read-only until supported fresh defaults and complete write authority are available. Public or linked groups can remain read-only.")}</p>}
    {review&&<div className="group-metadata-review" role="group" aria-label={t("Confirm permission changes")}>
      <h3>{t("Confirm permission changes")}</h3><p dir="auto" aria-label={t("Reviewed permissions target")}>{review.targetTitle}</p>
      <p>{t("Whole group, including every forum topic. Only the changes below are requested.")}</p><pre aria-label={t("Exact proposed permission changes")}>{patchText(review.permissions)}</pre>
      {session.unknown()&&<label className="group-new-intent"><input ref={newIntentInput} type="checkbox" checked={review.newIntent} onChange={event=>setReview(Object.freeze({...review,newIntent:event.target.checked}))}/><span>{t("I reviewed the earlier unknown outcome and want a separate new action.")}</span></label>}
      <button ref={confirm} type="button" disabled={!session.canSubmit(review)} onClick={()=>{const submitted=review;setReview(null);void session.perform(submitted);closeButton.current?.focus();}}>{t("Confirm permission changes")}</button>
      <button type="button" onClick={cancel}>{t("Cancel")}</button>
    </div>}
  </section>;
}
