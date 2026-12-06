import { useLayoutEffect,useRef,useState } from "react";
import type { AccountSummary,CoreClient,PluginSummary } from "../../core";
import { accountSignOutSupported } from "../../core/accountSignOut";
import { useLocale } from "../../i18n";
import { AccountDialog } from "./AccountDialog";
import { accountSignOutEditor } from "./accountSignOut";
import "./account-sign-out.css";
export const accountSignOutAvailable=(account:AccountSummary,plugin:PluginSummary)=>account.enabled&&account.phase==="running"&&account.state==="connected"&&!account.reconnecting&&accountSignOutSupported(plugin);
export function AccountSignOutPanel({client,account,available,close}:{client:CoreClient;account:AccountSummary;available:boolean;close:()=>void}){
 const {t}=useLocale();const [,render]=useState(0),[session]=useState(()=>accountSignOutEditor(client,account.accountId));const state=session.snapshot();
 const readButton=useRef<HTMLButtonElement>(null),reviewButton=useRef<HTMLButtonElement>(null),cancel=useRef<HTMLButtonElement>(null),wasReview=useRef(false);
 useLayoutEffect(()=>{session.attach();const stop=session.ledger.subscribe(()=>render(v=>v+1));return()=>{stop();session.dispose();};},[session]);
 useLayoutEffect(()=>{if(state.review)cancel.current?.focus();else if(wasReview.current)(reviewButton.current??readButton.current)?.focus();wasReview.current=!!state.review;},[!!state.review]);
 useLayoutEffect(()=>{if(!available)session.invalidate();},[session,available]);
 const effects=<>
  <p>{t("This targets only this app's current Telegram session. Other devices are not targeted.")}</p>
  <p>{t("The local account will be disabled even if sign-out completion cannot be confirmed.")}</p>
  <p>{t("Successful sign-out clears this app's local session and its saved login details. API and proxy settings, cached chats, history and files stay.")}</p>
  <p>{t("Unknown completion may leave local session material. A separate Enable or Login action may resume an authorization still active on Telegram.")}</p>
 </>;
 return <AccountDialog title={t("Sign out this Telegram session")} subtitle={account.label||account.accountId} close={close}>
  <section className="account-sign-out" onKeyDown={event=>{if(event.key==="Enter")event.preventDefault();if(event.key==="Escape"&&state.review){event.preventDefault();event.stopPropagation();session.cancel();}}}>
   {!account.enabled&&<p role="status">{t("This account is disabled locally.")}</p>}
   {account.state==="auth_required"&&<p role="status">{t("Authentication is required for this account.")}</p>}
   {!state.review&&<>
    {effects}
    <button ref={readButton} type="button" disabled={!available||!session.ledger.ready||state.busy} onClick={()=>void session.read()}>{t("Read account for sign-out")}</button>
    {state.busy&&<p role="status">{t("Reading the original account for sign-out…")}</p>}
    {state.view&&!state.view.canSignOut&&<p role="status">{t("This account has no supported session for sign-out.")}</p>}
    {state.view?.canSignOut&&<div className="account-sign-out-original"><p dir="auto">{state.view.accountLabel}</p><h3 dir="auto">{state.view.userLabel}</h3>
     <button ref={reviewButton} type="button" disabled={!available||!session.canReview()} onClick={()=>session.freeze()}>{t("Review sign-out")}</button>
    </div>}
   </>}
   {state.review&&<div className="account-sign-out-review" role="group" aria-label={t("Review sign-out")}>
    <p dir="auto">{state.review.view.accountLabel}</p><h3 dir="auto">{state.review.view.userLabel}</h3>{effects}
    <div className="account-sign-out-actions"><button ref={cancel} type="button" onClick={()=>session.cancel()}>{t("Cancel review")}</button><button type="button" disabled={!available||!session.canReview()} onClick={()=>void session.apply()}>{t("Sign out and disable locally")}</button></div>
   </div>}
   {state.notice&&<p role="status">{state.notice==="Read the original account for sign-out again."?t("Read the original account for sign-out again."):t("Could not read the original account for sign-out.")}</p>}
   <div className="account-sign-out-receipts">{session.ledger.receipts.filter(r=>r.accountId===account.accountId).map(receipt=><article key={receipt.id}>
    <p dir="auto">{receipt.accountLabel}</p><h3 dir="auto">{receipt.userLabel}</h3>
    <p role="status">{receipt.status==="pending"?t("Telegram sign-out is pending."):receipt.status==="acknowledged"?t("Signed out; local session cleared. Sign-in is required; this account is disabled locally"):t("Sign-out completion could not be confirmed. This attempt cannot be retried; local cleanup may be incomplete.")}</p>
    <button type="button" disabled={receipt.checking||receipt.attempt===null} onClick={()=>void session.ledger.check(receipt)}>{t("Check sign-out attempt")}</button>
   </article>)}</div>
  </section>
 </AccountDialog>;
}
