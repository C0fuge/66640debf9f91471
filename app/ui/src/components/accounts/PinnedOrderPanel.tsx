import { useLayoutEffect,useRef,useState } from "react";
import type { AccountSummary,CoreClient,PluginSummary,PinnedOrderItem } from "../../core";
import { pinnedSupported } from "../../core/pinnedOrder";
import { useLocale } from "../../i18n";
import { AccountDialog } from "./AccountDialog";
import { pinnedOrderEditor } from "./pinnedOrder";
import "./pinned-order.css";
export const pinnedOrderAvailable=(account:AccountSummary,plugin:PluginSummary)=>account.enabled&&account.phase==="running"&&account.state==="connected"&&!account.reconnecting&&pinnedSupported(plugin);
export function PinnedOrderPanel({client,account,available,close}:{client:CoreClient;account:AccountSummary;available:boolean;close:()=>void}){
 const {t}=useLocale();const [,render]=useState(0);const [session]=useState(()=>pinnedOrderEditor(client,account.accountId));const state=session.snapshot();
 const readButton=useRef<HTMLButtonElement>(null),cancel=useRef<HTMLButtonElement>(null),reviewButton=useRef<HTMLButtonElement>(null),wasReview=useRef(false);
 useLayoutEffect(()=>{session.attach();const stop=session.ledger.subscribe(()=>render(v=>v+1));return()=>{stop();session.dispose();};},[session]);
 useLayoutEffect(()=>{if(state.review)cancel.current?.focus();else if(wasReview.current)(reviewButton.current??readButton.current)?.focus();wasReview.current=!!state.review;},[!!state.review]);
 useLayoutEffect(()=>{if(!available)session.invalidate();},[session,available]);
 const list=(items:PinnedOrderItem[])=> <ol>{items.map(item=><li key={item.itemId}><span dir="auto">{item.label}</span></li>)}</ol>;
 const cancelReview=()=>session.cancel();
 return <AccountDialog title={t("Order Telegram pinned chats")} subtitle={account.label||account.accountId} close={close}>
  <section className="pinned-order" onKeyDown={event=>{if(event.key==="Enter")event.preventDefault();if(event.key==="Escape"&&state.review){event.preventDefault();event.stopPropagation();cancelReview();}}}>
   <h3>{t("Telegram main list")}</h3>
   <p>{t("Only existing main-list pins are reordered. No chats are unpinned; archive and custom-folder pins are separate.")}</p>
   <p>{t("Another Telegram client may change the list at the same time.")}</p>
   {!state.review&&<>
    <button ref={readButton} type="button" disabled={!available||!session.ledger.ready||state.busy} onClick={()=>void session.read()}>{t("Read original pinned order")}</button>
    {state.busy&&<p role="status">{t("Reading original pinned order…")}</p>}
    {state.view&&!state.view.canReorder&&<p role="status">{t("No supported pinned order is available for review.")}</p>}
    {state.view?.canReorder&&<><h4>{t("Top first")}</h4><ol className="pinned-order-draft">{state.order.map((item,index)=><li key={item.itemId}>
     <span dir="auto">{item.label}</span><div><button type="button" aria-label={`${t("Move up")}: ${item.label}`} disabled={state.stale||index===0} onClick={()=>session.move(index,-1)}>{t("Move up")}</button>
     <button type="button" aria-label={`${t("Move down")}: ${item.label}`} disabled={state.stale||index===state.order.length-1} onClick={()=>session.move(index,1)}>{t("Move down")}</button></div></li>)}</ol>
     <button ref={reviewButton} type="button" disabled={!available||!session.canReview()} onClick={()=>session.freeze()}>{t("Review order")}</button></>}
   </>}
   {state.review&&<div className="pinned-order-review" role="group" aria-label={t("Review order")}>
    <p dir="auto">{state.review.view.accountLabel}</p><h4>{t("Original order")}</h4>{list(state.review.view.items)}<h4>{t("Proposed order")}</h4>{list(state.review.order)}
    <div className="pinned-order-actions"><button ref={cancel} type="button" onClick={cancelReview}>{t("Cancel review")}</button><button type="button" disabled={!available||!session.canReview()} onClick={()=>void session.apply()}>{t("Apply this order")}</button></div>
   </div>}
   {state.notice&&<p role="status">{state.notice==="Read the original pinned order again."?t("Read the original pinned order again."):t("Could not read the original pinned order.")}</p>}
   <div className="pinned-order-receipts">{session.ledger.receipts.filter(r=>r.accountId===account.accountId).map(receipt=><article key={receipt.id}>
    <p dir="auto">{receipt.accountLabel}</p><h4>{t("Submitted order")}</h4>{list(receipt.submitted)}
    <p role="status">{receipt.status==="pending"?t("Telegram pinned order is pending."):receipt.status==="acknowledged"?t("Telegram acknowledged this order"):t("The pinned order outcome is unknown. This attempt cannot be retried.")}</p>
    <button type="button" disabled={receipt.checking||receipt.attempt===null} onClick={()=>void session.ledger.check(receipt)}>{t("Check pinned order attempt")}</button>
   </article>)}</div>
  </section>
 </AccountDialog>;
}
