import { useLayoutEffect,useMemo,useRef,useState,type KeyboardEvent } from "react";
import { createPortal } from "react-dom";
import type { AccountSummary,CoreClient,PluginSummary } from "../../core";
import { useLocale } from "../../i18n";
import { groupCreateAccess,groupCreateSession,type CreationAction,type PrepareCreationNavigation } from "./groupCreate";
import type { GroupCreationReceipt } from "./groupActionLedger";
import "./group-metadata.css";
import "./group-create.css";

export function creationDuration(seconds:number,locale:"en"|"ru"){
 if(seconds===0)return locale==="ru"?"Выключено":"Off";
 const units:readonly [number,string,string][]=[[86400,"days","дн."],[3600,"hours","ч."],[60,"minutes","мин."]];
 const value=units.find(([size])=>seconds%size===0);
 return value?`${seconds/value[0]} ${locale==="ru"?value[2]:seconds/value[0]===1?value[1].slice(0,-1):value[1]}`:`${seconds} ${locale==="ru"?"сек.":seconds===1?"second":"seconds"}`;
}
export function GroupCreatePanel({client,account,plugin,close,prepareOpenThread}:{client:CoreClient;account:AccountSummary;plugin:PluginSummary;close:()=>void;prepareOpenThread:PrepareCreationNavigation}){
 const {t,renderNotice,locale}=useLocale(),root=useRef<HTMLDialogElement>(null),reviewRoot=useRef<HTMLDialogElement>(null),closeButton=useRef<HTMLButtonElement>(null),cancelButton=useRef<HTMLButtonElement>(null),reviewOpener=useRef<HTMLButtonElement|null>(null),restore=useRef(false),watching=useRef(false);
 const permission=groupCreateAccess(client,account,plugin),access=useRef(permission);access.current=permission;
 const max=plugin.pluginId==="max";
 const session=useMemo(()=>groupCreateSession(client,account.accountId,()=>({...access.current,read:access.current.read&&watching.current})),[client,account.accountId]);
 const [,render]=useState(0),[review,setReview]=useState<CreationAction|null>(null),[filter,setFilter]=useState(""),[watchFailed,setWatchFailed]=useState(false),[opening,setOpening]=useState(false);
 useLayoutEffect(()=>{const dialog=root.current!;dialog.showModal();closeButton.current?.focus();return()=>dialog.close();},[]);
 useLayoutEffect(()=>{let active=true,stop:(()=>void)|undefined;session.activate();const stopState=session.subscribe(()=>render(value=>value+1));
  void client.subscribe(change=>{if(active&&(change.kind==="reset"||change.kind==="inventory"||change.kind==="storageUnavailable"||change.kind==="account"&&change.accountId===account.accountId))session.invalidate(true);}).then(unsubscribe=>{if(!active){unsubscribe();return;}stop=unsubscribe;watching.current=true;render(value=>value+1);},()=>{if(active){setWatchFailed(true);session.invalidate(true);}});
  return()=>{active=false;watching.current=false;stop?.();stopState();session.dispose();};
 },[client,account.accountId,session]);
 useLayoutEffect(()=>{session.invalidate(true);},[session,permission.read,permission.scope]);
 const state=session.snapshot();
 useLayoutEffect(()=>{if(review&&!session.reviewMatches(review)){session.cancelReview();restore.current=true;setReview(null);}});
 useLayoutEffect(()=>{if(review){const dialog=reviewRoot.current!;dialog.showModal();cancelButton.current?.focus();return()=>dialog.close();}else if(restore.current){restore.current=false;if(reviewOpener.current?.isConnected&&!reviewOpener.current.disabled)reviewOpener.current.focus();else closeButton.current?.focus();}},[review?.revision]);
 const cancel=()=>{session.cancelReview();restore.current=true;setReview(null);};
 const trap=(event:KeyboardEvent<HTMLDialogElement>,scope:HTMLDialogElement|null)=>{if(event.key==="Escape"){event.preventDefault();event.stopPropagation();if(review)cancel();else close();}
  if(event.key==="Tab"){const controls=Array.from(scope?.querySelectorAll<HTMLElement>('button:not(:disabled),input:not(:disabled)')??[]).filter(element=>element.getClientRects().length>0),first=controls[0],last=controls.at(-1);if(event.shiftKey&&document.activeElement===first){event.preventDefault();last?.focus();}else if(!event.shiftKey&&document.activeElement===last){event.preventDefault();first?.focus();}}};
 const open=async(receipt:GroupCreationReceipt)=>{if(opening)return;setOpening(true);try{const thread=await session.open(receipt,prepareOpenThread);if(thread)close();}catch{session.openNavigationFailed();}finally{setOpening(false);}};
 const status=(phase:GroupCreationReceipt["phase"])=>t(phase==="pending"?"Pending":phase==="acknowledged"?"Acknowledged":phase==="refused"?"Refused":"Outcome unknown");
 const term=filter.toLocaleLowerCase(),items=state.choices?.items.filter(row=>row.label.toLocaleLowerCase().includes(term)||row.username?.toLocaleLowerCase().includes(term))??[];
 return <>{createPortal(<dialog ref={root} className="message-action-dialog group-metadata-panel group-create-panel" aria-modal="true" aria-label={t("New group")} aria-busy={state.reading||state.busy||opening} onCancel={event=>{event.preventDefault();close();}} onKeyDown={event=>trap(event,root.current)}>
  <div inert={review!==null}>
   <header><h2>{t("New group")}</h2><button ref={closeButton} type="button" onClick={close}>{t("Close")}</button></header>
   <p>{t("Account")}</p><p className="group-create-literal" dir="auto">{permission.accountLabel=== "Selected account"?t("Selected account"):permission.accountLabel}</p>
   <p>{t("Create a private group with you and one existing contact. No description or photo.")}</p>
   <label>{t("Group title")}<input aria-label={t("Group title")} value={state.draft.title} onChange={event=>session.setTitle(event.target.value)} onKeyDown={event=>{if(event.key==="Enter")event.preventDefault();}} autoComplete="off"/></label>
   <p>{t("Choose a short, nonblank title. Review the exact text before creating the group.")}</p>
   <button type="button" disabled={!session.canChoose()} onClick={()=>{setFilter("");void session.choose();}}>{t("Choose contact")}</button>
   {max&&state.choices&&<p>{t("Choose from contacts saved on this device for this MAX account.")}</p>}
   {state.draft.userLabel&&!state.selected&&<p className="group-create-literal">{t("Saved contact choice")}: <span dir="auto">{state.draft.userLabel}</span></p>}
   {state.choices&&<fieldset><legend>{t("Choose one contact")}</legend>
    <label>{t("Filter contacts")}<input type="search" value={filter} onChange={event=>setFilter(event.target.value)} aria-label={t("Filter contacts")}/></label>
    <ul className="group-create-choices">{items.map(row=><li key={row.userId}><label><input type="radio" name="group-create-contact" checked={state.draft.userId===row.userId} onChange={()=>session.select(row.userId)}/><span><span className="group-create-literal" dir="auto">{row.label}</span>{row.username&&<small className="group-create-literal" dir="auto">@{row.username}</small>}</span></label></li>)}</ul>
    {!items.length&&<p>{t("No matching contacts")}</p>}
   </fieldset>}
   {!permission.read&&<p role="status">{t("Group creation is unavailable for this account or connection.")}</p>}
   {watchFailed&&<p role="status">{t("Could not watch group creation. Reopen this form.")}</p>}
   {state.reading&&<p role="status">{t("Reading group creation details…")}</p>}
   {state.busy&&!state.reading&&<p role="status">{t("Another chat info action is pending for this account.")}</p>}
   {state.notice&&<p role="status">{renderNotice(state.notice)}</p>}
   {state.capacityBlocked&&<p role="status">{t("Group action history is full of pending or unknown attempts. New changes are unavailable in this session.")}</p>}
   <button type="button" disabled={!session.canReview()} onClick={event=>{reviewOpener.current=event.currentTarget;void session.review().then(action=>{if(action)setReview(action);});}}>{t("Review group")}</button>
   <section className="group-metadata-receipts" aria-live="polite" aria-label={t("Group creation history")}>{state.receipts.map(receipt=><div key={receipt.id}><strong>{t("New group")} · {status(receipt.phase)}</strong><p className="group-create-literal" dir="auto">{receipt.accountLabel}</p><p className="group-create-literal" dir="auto">{receipt.targetLabel}</p><p className="group-create-literal" dir="auto">{receipt.userLabel}</p><p>{renderNotice(receipt.notice||"One group creation is pending. This action is not retried.")}</p>{receipt.phase==="acknowledged"&&<button type="button" disabled={state.busy||opening||!permission.read} onClick={()=>void open(receipt)}>{t("Open group")}</button>}</div>)}</section>
  </div>
 </dialog>,document.body)}
 {review&&createPortal(<dialog ref={reviewRoot} className="message-action-dialog group-metadata-panel group-create-review" aria-modal="true" aria-label={t("Review new group")} onCancel={event=>{event.preventDefault();cancel();}} onKeyDown={event=>trap(event,reviewRoot.current)}>
  <h2>{t("Review new group")}</h2><dl>
   <dt>{t("Account")}</dt><dd className="group-create-literal" dir="auto">{review.accountLabel}</dd>
   <dt>{t("Group title")}</dt><dd className="group-create-literal" dir="auto">{review.title}</dd>
   <dt>{t("Contact")}</dt><dd className="group-create-literal" dir="auto">{review.userLabel}</dd>
   <dt>{t("Group type")}</dt><dd>{t("Private group")}</dd>
   {!max&&<><dt>{t("Auto-delete")}</dt><dd>{creationDuration(review.autoDeleteSeconds,locale)}</dd></>}
  </dl><p>{t("This group starts with you and this one person, with no description or photo.")}</p>
  {!max&&<><p>{t("Auto-delete is inherited from this account for this group.")}</p><p>{t("Telegram privacy may prevent adding this person. A group may still be created without them.")}</p></>}
  {session.unknown()&&<><p>{t("A separate new creation can produce a duplicate group. The earlier outcome stays unknown.")}</p><label className="group-new-intent"><input type="checkbox" checked={review.newIntent} onChange={event=>setReview(Object.freeze({...review,newIntent:event.target.checked}))}/><span>{t("I reviewed the earlier unknown outcome and want a separate new action.")}</span></label></>}
  <button ref={cancelButton} type="button" onClick={cancel}>{t("Cancel")}</button><button type="button" disabled={!session.canSubmit(review)} onClick={()=>{const action=review;setReview(null);void session.perform(action).then(receipt=>{if(receipt?.phase==="acknowledged")void open(receipt);});closeButton.current?.focus();}}>{t("Create group")}</button>
 </dialog>,document.body)}
 </>;
}
