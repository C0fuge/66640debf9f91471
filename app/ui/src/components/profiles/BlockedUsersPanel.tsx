import { useEffect,useId,useLayoutEffect,useMemo,useRef,useState } from "react";
import type { AccountSummary,CoreClient,PluginSummary } from "../../core";
import { useLocale } from "../../i18n";
import { blockedPages,userProof,userWork,watchBlocked,type BlockIntent,type BlockResult,type BlockedRow } from "./userControls";
import "./profile.css";

export function BlockedUsersPanel({client,account,plugin,visible,available,close}: {
  client:CoreClient;account:AccountSummary;plugin:PluginSummary;visible:boolean;available:boolean;close:()=>void;
}){
  const {t,renderNotice}=useLocale(),heading=useId(),dialog=useRef<HTMLDialogElement>(null),allowed=useRef(false);
  const session=useMemo(()=>blockedPages(client,account.accountId),[client,account.accountId]),ledger=useMemo(()=>userWork(client),[client]);
  const watch=useRef<{session:typeof session;controller:ReturnType<typeof watchBlocked>}|null>(null);
  const [,render]=useState(0),[result,setResult]=useState<BlockResult|null>(null),[confirmation,setConfirmation]=useState<(BlockIntent&{name:string|null;row:BlockedRow})|null>(null);
  const state=session.snapshot(),currentWatch=watch.current?.session===session?watch.current.controller:null,watching=currentWatch?.snapshot();
  useLayoutEffect(()=>{allowed.current=visible&&available;if(!available){session.invalidate();setConfirmation(null);setResult(null);render(value=>value+1);}},[visible,available,session]);
  useLayoutEffect(()=>{if(!visible)return;const element=dialog.current!;element.showModal();return()=>element.close();},[visible]);
  useEffect(()=>{if(!visible)return;setResult(null);setConfirmation(null);const controller=watchBlocked(client,account.accountId,session,()=>render(value=>value+1),()=>allowed.current);
    watch.current={session,controller};return()=>{controller.dispose();if(watch.current?.controller===controller)watch.current=null;};
  },[visible,session]);
  useEffect(()=>{if(state.stale)setConfirmation(null);},[state.stale]);
  const pending=ledger.writing(account.accountId),disabled=!available||!watching?.watching||state.busy||pending;
  function read(reset:boolean){setConfirmation(null);setResult(null);void currentWatch?.read(reset);}
  async function submit(){
    if(!confirmation||disabled||!currentWatch||!session.current(confirmation.row)())return;
    const current=currentWatch.origin(),{name:_,row:__,...intent}=confirmation;setConfirmation(null);setResult(null);
    const value=await ledger.write(intent,current);if(current()&&value)setResult(value);
  }
  if(!visible)return null;
  return <dialog ref={dialog} className="account-dialog blocked-users-panel" aria-labelledby={heading} onCancel={event=>{event.preventDefault();close();}}>
    <header><h2 id={heading}>{t("Blocked users")}</h2></header><div className="account-dialog-body">
      <p dir="auto">{account.label||t("Selected account")} · {plugin.name||t("Messenger")}</p>
      {!watching?.watching&&!watching?.failed&&<p role="status">{t("Watching account changes…")}</p>}
      {watching?.failed&&<p role="status">{t("Could not watch account changes. Close and reopen blocked users.")}</p>}
      {state.notice&&!watching?.failed&&<p role="status">{renderNotice(state.notice)}</p>}
      {result&&<p role="status">{renderNotice(result.notice)}{result.kind==="refused"&&<> {t("Refresh before another blocking action.")}</>}</p>}
      {pending&&<p role="status">{t("A blocking action is still pending for this account.")}</p>}
      {state.busy&&<p role="status">{t("Reading blocked users…")}</p>}
      {!state.busy&&state.loaded&&!state.stale&&!state.rows.length&&<p>{t("No blocked users were returned in this page.")}</p>}
      <ul className="blocked-users-list" aria-label={t("Blocked user observations")}>{state.rows.map(row=><li key={row.user.userId}>
        <strong dir="auto">{row.user.displayName||t("Name unavailable")}</strong>
        {row.user.username!==null&&<span dir="auto">{t("Username")}: {row.user.username}</span>}
        {row.user.isDeleted!==null&&<span>{t("Deleted account")}: {t(row.user.isDeleted?"Yes":"No")}</span>}
        {row.user.isBot!==null&&<span>{t("Bot")}: {t(row.user.isBot?"Yes":"No")}</span>}
        {userProof(row.context)&&<button type="button" disabled={disabled||state.stale} onClick={()=>setConfirmation({accountId:account.accountId,userId:row.user.userId,userContext:row.context!,blocked:false,
          name:row.user.displayName,row})}>{t("Unblock user")}</button>}
      </li>)}</ul>
      {confirmation&&<section className="user-block-confirmation" role="group" aria-label={t("Confirm blocking change")}>
        <p>{t("Unblock this user?")} <strong dir="auto">{confirmation.name||t("Name unavailable")}</strong></p><div>
          <button type="button" onClick={()=>setConfirmation(null)}>{t("Cancel")}</button>
          <button type="button" disabled={disabled||state.stale} onClick={()=>void submit()}>{t("Confirm unblock")}</button></div></section>}
      {state.capped&&<p>{t("Review limit reached. More blocked users may exist; refresh to start again.")}</p>}
      {state.loaded&&!state.stale&&!state.more&&<p>{t("End of the current blocked-user results.")}</p>}
    </div><footer><button type="button" onClick={close}>{t("Close blocked users")}</button>
      <button type="button" disabled={disabled} onClick={()=>read(true)}>{t("Refresh blocked users")}</button>
      {state.more&&<button type="button" disabled={disabled||!state.canLoad} onClick={()=>read(false)}>{t("Load more blocked users")}</button>}</footer>
  </dialog>;
}
