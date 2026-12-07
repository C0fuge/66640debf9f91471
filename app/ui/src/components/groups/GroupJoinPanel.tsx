import { useLayoutEffect,useMemo,useRef,useState,type KeyboardEvent } from "react";
import { createPortal } from "react-dom";
import type { AccountSummary,CoreClient,PluginSummary } from "../../core";
import { useLocale } from "../../i18n";
import { groupJoinAccess,groupJoinSession,type JoinAction,type PrepareJoinNavigation } from "./groupJoin";
import type { GroupJoiningReceipt } from "./groupActionLedger";
import "./group-metadata.css";
import "./group-join.css";
export function GroupJoinPanel({client,account,plugin,close,prepareOpenThread}:{client:CoreClient;account:AccountSummary;plugin:PluginSummary;close:()=>void;prepareOpenThread:PrepareJoinNavigation}){
 const {t,renderNotice}=useLocale(),root=useRef<HTMLDialogElement>(null),reviewRoot=useRef<HTMLDialogElement>(null),closeButton=useRef<HTMLButtonElement>(null),cancelButton=useRef<HTMLButtonElement>(null),reviewOpener=useRef<HTMLButtonElement|null>(null),restore=useRef(false),watching=useRef(false);
 const permission=groupJoinAccess(client,account,plugin),access=useRef(permission);access.current=permission;
 const session=useMemo(()=>groupJoinSession(client,account.accountId,()=>({...access.current,read:access.current.read&&watching.current})),[client,account.accountId]);
 const [,render]=useState(0),[review,setReview]=useState<JoinAction|null>(null),[watchFailed,setWatchFailed]=useState(false),[opening,setOpening]=useState(false);
 useLayoutEffect(()=>{const dialog=root.current!;dialog.showModal();closeButton.current?.focus();return()=>dialog.close();},[]);
 useLayoutEffect(()=>{let active=true,stop:(()=>void)|undefined;session.activate();const stopState=session.subscribe(()=>render(value=>value+1));
  void client.subscribe(change=>{if(active&&(change.kind==="reset"||change.kind==="inventory"||change.kind==="storageUnavailable"||change.kind==="account"&&change.accountId===account.accountId||change.kind==="chatInvalidated"&&change.accountId===account.accountId&&session.snapshot().view?.chatId===change.chatId))session.invalidate(true);}).then(unsubscribe=>{if(!active){unsubscribe();return;}stop=unsubscribe;watching.current=true;render(value=>value+1);},()=>{if(active){setWatchFailed(true);session.invalidate(true);}});
  return()=>{active=false;watching.current=false;stop?.();stopState();session.dispose();};
 },[client,account.accountId,session]);
 useLayoutEffect(()=>{session.invalidate(true);},[session,permission.read,permission.scope]);
 const state=session.snapshot();
 useLayoutEffect(()=>{if(review&&!session.reviewMatches(review)){session.cancelReview();restore.current=true;setReview(null);}});
 useLayoutEffect(()=>{if(review){const dialog=reviewRoot.current!;dialog.showModal();cancelButton.current?.focus();return()=>dialog.close();}else if(restore.current){restore.current=false;if(reviewOpener.current?.isConnected&&!reviewOpener.current.disabled)reviewOpener.current.focus();else closeButton.current?.focus();}},[review?.revision]);
 const cancel=()=>{session.cancelReview();restore.current=true;setReview(null);};
 const trap=(event:KeyboardEvent<HTMLDialogElement>,scope:HTMLDialogElement|null)=>{if(event.key==="Escape"){event.preventDefault();event.stopPropagation();if(review)cancel();else close();}
  if(event.key==="Tab"){const controls=Array.from(scope?.querySelectorAll<HTMLElement>('button:not(:disabled),input:not(:disabled),textarea:not(:disabled)')??[]).filter(element=>element.getClientRects().length>0),first=controls[0],last=controls.at(-1);if(event.shiftKey&&document.activeElement===first){event.preventDefault();last?.focus();}else if(!event.shiftKey&&document.activeElement===last){event.preventDefault();first?.focus();}}};
 const open=async(receipt:GroupJoiningReceipt)=>{if(opening)return;setOpening(true);try{const thread=await session.open(receipt,prepareOpenThread);if(thread)close();}catch{session.openNavigationFailed();}finally{setOpening(false);}};
 const status=(phase:GroupJoiningReceipt["phase"])=>t(phase==="pending"?"Pending":phase==="acknowledged"?"Acknowledged":phase==="approvalRequested"?"Approval requested":phase==="refused"?"Refused":"Outcome unknown");
 return <>{createPortal(<dialog ref={root} className="message-action-dialog group-metadata-panel group-join-panel" aria-modal="true" aria-label={t("Join by invite link")} aria-busy={state.reading||state.busy||opening} onCancel={event=>{event.preventDefault();close();}} onKeyDown={event=>trap(event,root.current)}>
  <div inert={review!==null}>
   <header><h2>{t("Join by invite link")}</h2><button ref={closeButton} type="button" onClick={close}>{t("Close")}</button></header>
   <p>{t("Account")}</p><p className="group-join-literal" dir="auto">{permission.accountLabel==="Selected account"?t("Selected account"):permission.accountLabel}</p>
   <label>{t("Private invitation link")}<textarea aria-label={t("Private invitation link")} value={state.link} onChange={event=>session.setLink(event.target.value)} onKeyDown={event=>{if(event.key==="Enter")event.preventDefault();}} autoComplete="off" autoCorrect="off" autoCapitalize="off" spellCheck={false}/></label>
   <p>{t("Enter one exact private invitation link. It is cleared when this form closes or refreshes.")}</p>
   {!permission.read&&<p role="status">{t("Joining is unavailable for this account or connection.")}</p>}
   {watchFailed&&<p role="status">{t("Could not watch joining. Reopen this form.")}</p>}
   {state.reading&&<p role="status">{t("Reading invitation details…")}</p>}
   {state.busy&&!state.reading&&<p role="status">{t("Another chat info action is pending for this account.")}</p>}
   {state.notice&&<p role="status">{renderNotice(state.notice)}</p>}
   {state.capacityBlocked&&<p role="status">{t("Group action history is full of pending or unknown attempts. New changes are unavailable in this session.")}</p>}
   <button type="button" disabled={!session.canReview()} ref={reviewOpener} onClick={()=>{void session.review().then(action=>{if(action)setReview(action);});}}>{t("Review invitation")}</button>
   <button type="button" onClick={()=>session.invalidate()}>{t("Clear invitation")}</button>
   <section className="group-metadata-receipts" aria-live="polite" aria-label={t("Group joining history")}>{state.receipts.map(receipt=><div key={receipt.id}><strong>{t("Join group")} · {status(receipt.phase)}</strong><p className="group-join-literal" dir="auto">{receipt.accountLabel}</p><p className="group-join-literal" dir="auto">{receipt.targetLabel}</p><p>{renderNotice(receipt.notice||"One group join is pending. This action is not retried.")}</p>{receipt.phase==="acknowledged"&&<button type="button" disabled={state.busy||opening||!permission.read} onClick={()=>void open(receipt)}>{t("Open group")}</button>}</div>)}</section>
  </div>
 </dialog>,document.body)}
 {review&&createPortal(<dialog ref={reviewRoot} className="message-action-dialog group-metadata-panel group-join-review" aria-modal="true" aria-label={t("Review invitation")} onCancel={event=>{event.preventDefault();cancel();}} onKeyDown={event=>trap(event,reviewRoot.current)}>
  <h2>{t("Review invitation")}</h2><dl>
   <dt>{t("Account")}</dt><dd className="group-join-literal" dir="auto">{review.accountLabel}</dd>
   <dt>{t("Group title")}</dt><dd className="group-join-literal" dir="auto">{review.title}</dd>
   <dt>{t("Group description")}</dt><dd className="group-join-literal" dir="auto">{review.about}</dd>
   <dt>{t("Group type")}</dt><dd>{t(review.kind==="broadcast"?"Broadcast channel":"Private group")}</dd>
   <dt>{t("Private invitation link")}</dt><dd className="group-join-literal group-join-link" dir="ltr">{review.link}</dd>
  </dl><p>{t(permission.max?"MAX may require approval. Membership begins after approval.":"Telegram may require approval. A sent request does not mean you have joined.")}</p>
  {session.unknown()&&<><p>{t("Membership or a request may already exist. The earlier outcome stays unknown.")}</p><label className="group-new-intent"><input type="checkbox" checked={review.newIntent} onChange={event=>setReview(Object.freeze({...review,newIntent:event.target.checked}))}/><span>{t("I reviewed the earlier unknown outcome and want a separate new action.")}</span></label></>}
  <button ref={cancelButton} type="button" onClick={cancel}>{t("Cancel")}</button><button type="button" disabled={!session.canSubmit(review)} onClick={()=>{const action=review;setReview(null);void session.perform(action).then(receipt=>{if(receipt?.phase==="acknowledged")void open(receipt);});closeButton.current?.focus();}}>{t(review.kind==="broadcast"?"Join channel":"Join group")}</button>
 </dialog>,document.body)}
 </>;
}
