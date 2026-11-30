import { useEffect,useId,useLayoutEffect,useMemo,useRef,useState } from "react";
import type { AccountSummary,CoreClient,PastStickerReceipt } from "../../core";
import { useLocale } from "../../i18n";
import { stickerReceiptHistory } from "./stickerReceiptHistory";
import { watchStickerCatalog } from "./stickerCatalogReads";
import "./stickers.css";
const statuses={queued:"Saved state: queued",sending:"Saved state: sending",sent:"Saved state: sent",refused:"Saved state: refused",unknown:"Saved state: unknown"} as const;
function SavedAttempt({row}:{row:PastStickerReceipt}){
  const {t,formatDate}=useLocale();
  const time=(value:string)=>{const millis=BigInt(value);return millis>=-8640000000000000n&&millis<=8640000000000000n?formatDate(Number(millis),{dateStyle:"medium",timeStyle:"short"}):t("Saved timestamp: {value}",{value});};
  return <li><h3 dir="auto">{row.destinationTitle??t("Saved destination name unavailable")}</h3>
    {row.thread.topicId!==null&&<p>{t("Saved topic destination")}</p>}<p>{t(statuses[row.status])}</p>
    <p>{t("Created: {value}",{value:time(row.createdAt)})}</p><p>{t("Updated: {value}",{value:time(row.updatedAt)})}</p>
    {row.status==="unknown"&&<p>{t("This saved attempt may have sent a sticker. It cannot be resent here.")}</p>}
  </li>;
}
export function StickerReceiptHistoryPanel({client,account,available,close}:{client:CoreClient;account:AccountSummary;available:boolean;close:()=>void}){
  const {t,renderNotice}=useLocale(),heading=useId(),dialog=useRef<HTMLDialogElement>(null),[,render]=useState(0),allowed=useRef(available);
  const session=useMemo(()=>stickerReceiptHistory(client,account.accountId),[client,account.accountId]);
  const watcher=useRef<{session:typeof session;controller:ReturnType<typeof watchStickerCatalog>}|null>(null),controller=watcher.current?.session===session?watcher.current.controller:null;
  const state=session.snapshot(),watch=controller?.snapshot(),disabled=!available||!watch?.watching||state.busy;
  useLayoutEffect(()=>{allowed.current=available;if(!available){session.invalidate();render(value=>value+1);}},[available,session]);
  useLayoutEffect(()=>{const element=dialog.current!;element.showModal();return()=>element.close();},[]);
  useEffect(()=>{const next=watchStickerCatalog(client,account.accountId,session,()=>render(value=>value+1),()=>allowed.current);watcher.current={session,controller:next};
    return()=>{next.dispose();if(watcher.current?.controller===next)watcher.current=null;};},[client,account.accountId,session]);
  return <dialog ref={dialog} className="account-dialog sticker-choices-panel sticker-history-panel" aria-labelledby={heading} onCancel={event=>{event.preventDefault();close();}}>
    <header><h2 id={heading}>{t("Past sticker attempts")}</h2></header><div className="account-dialog-body">
      <p dir="auto">{account.label||t("Selected account")}</p><p>{t("Historical saved receipts only. Saved states do not describe a running worker. No resend or conversation navigation is available here.")}</p>
      {!watch?.watching&&!watch?.failed&&<p role="status">{t("Watching account changes…")}</p>}
      {watch?.failed&&<p role="status">{t("Could not watch saved attempts. Close and reopen this panel.")}</p>}
      {state.busy&&<p role="status">{t("Reading saved sticker attempts…")}</p>}{state.notice&&!watch?.failed&&<p role="status">{renderNotice(state.notice)}</p>}
      {state.value&&<><ul className="sticker-choice-list" aria-label={t("Saved sticker attempts")}>{state.value.items.map(row=><SavedAttempt key={row.sendId} row={row}/>)}</ul>
        {state.value.items.length===0&&<p>{t("No saved attempts were returned on this page.")}</p>}
        <p>{t("One saved page is shown. Other attempts may exist; refresh starts a new saved snapshot.")}</p></>}
    </div><footer><button type="button" onClick={close}>{t("Close")}</button><button type="button" disabled={disabled} onClick={()=>void controller?.run(()=>session.read())}>{t(state.value?"Refresh saved attempts":"Read saved attempts")}</button>
      {state.value?.nextCursor&&<button type="button" disabled={disabled} onClick={()=>void controller?.run(()=>session.read(true))}>{t("Older saved attempts")}</button>}</footer>
  </dialog>;
}
