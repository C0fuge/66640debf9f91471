import { useEffect,useId,useLayoutEffect,useMemo,useRef,useState } from "react";
import type { AccountSummary,CoreClient,PluginSummary,SessionSummary } from "../../core";
import { useLocale } from "../../i18n";
import { accountSessions,accountSessionWork,sessionDate,sessionProof,watchAccountSessions,type SessionIntent,type SessionResult } from "./accountSessions";
import "./sessions.css";
export function sessionsAvailable(account:AccountSummary,plugin:PluginSummary){
  return account.enabled&&account.phase==="running"&&account.state==="connected"&&!account.reconnecting&&plugin.phase==="running"&&plugin.capabilities?.sessions===true;
}
function ObservedSession({session}:{session:SessionSummary}){
  const {t,formatDate}=useLocale();
  const time=(value:string|null)=>{if(value===null)return null;const date=sessionDate(value);return date?formatDate(date,{dateStyle:"medium",timeStyle:"short"}):t("Time unavailable");};
  const fields=[["Platform",session.platform],["App",session.app],["IP address",session.ip],["Country",session.country],["Location",session.location],
    ["Created",time(session.createdAt)],["Last active",time(session.activeAt)],["Official app",session.official]] as const;
  return <><h3 dir="auto">{session.device||t("Device name unavailable")}</h3>{session.current&&<p className="session-current">{t("Current session")}</p>}
    <dl className="session-fields">{fields.filter(([,value])=>value!==null).map(([label,value])=><div key={label}><dt>{t(label)}</dt>
      <dd dir="auto">{typeof value==="boolean"?t(value?"Yes":"No"):value}</dd></div>)}</dl></>;
}
export function AccountSessionsPanel({client,account,plugin,available,close}: {
  client:CoreClient;account:AccountSummary;plugin:PluginSummary;available:boolean;close:()=>void;
}){
  const {t,renderNotice}=useLocale(),heading=useId(),dialog=useRef<HTMLDialogElement>(null),allowed=useRef(available);
  const session=useMemo(()=>accountSessions(client,account.accountId),[client,account.accountId]),ledger=useMemo(()=>accountSessionWork(client),[client]);
  const watch=useRef<{session:typeof session;controller:ReturnType<typeof watchAccountSessions>}|null>(null);
  const [,render]=useState(0),[confirmation,setConfirmation]=useState<(SessionIntent&{device:string|null;target:SessionSummary|null})|null>(null),[result,setResult]=useState<SessionResult|null>(null);
  const state=session.snapshot(),controller=watch.current?.session===session?watch.current.controller:null,watching=controller?.snapshot();
  const pending=ledger.writing(account.accountId),disabled=!available||!watching?.watching||state.busy||pending;
  useLayoutEffect(()=>{allowed.current=available;if(!available){session.invalidate();render(value=>value+1);}},[available,session]);
  useLayoutEffect(()=>{setConfirmation(null);setResult(null);},[session,state.origin]);
  useLayoutEffect(()=>{if(state.stale)setConfirmation(null);},[state.stale]);
  useLayoutEffect(()=>{const element=dialog.current!;element.showModal();return()=>element.close();},[]);
  useEffect(()=>{const next=watchAccountSessions(client,account.accountId,session,()=>render(value=>value+1),()=>allowed.current);watch.current={session,controller:next};
    return()=>{next.dispose();if(watch.current?.controller===next)watch.current=null;};},[session]);
  function confirm(target:SessionSummary|null){
    const context=state.value?.sessionContext;if(disabled||!sessionProof(context)||!controller?.current(target)())return;
    setConfirmation({accountId:account.accountId,sessionContext:context,sessionId:target===null?null:target.sessionId,device:target===null?null:target.device,target});
  }
  async function submit(){
    if(!confirmation||disabled||!controller?.current(confirmation.target)())return;
    const current=controller.origin(),{device:_,target:__,...intent}=confirmation;setConfirmation(null);setResult(null);
    const value=await ledger.terminate(intent,current);if(current()&&value)setResult(value);
  }
  return <dialog ref={dialog} className="account-dialog account-sessions-panel" aria-labelledby={heading} onCancel={event=>{event.preventDefault();close();}}>
    <header><h2 id={heading}>{t("Sessions")}</h2></header><div className="account-dialog-body">
      <p className="sessions-context" dir="auto">{account.label||t("Selected account")} · {plugin.name||t("Messenger")}</p>
      {!watching?.watching&&!watching?.failed&&<p role="status">{t("Watching account changes…")}</p>}
      {watching?.failed&&<p role="status">{t("Could not watch account changes. Close and reopen sessions.")}</p>}
      {state.notice&&!watching?.failed&&<p role="status">{renderNotice(state.notice)}</p>}
      {state.busy&&<p role="status">{t("Reading sessions…")}</p>}
      {pending&&<p role="status">{t("Session termination is still pending for this account.")}</p>}
      {result&&<p role="status">{renderNotice(result.notice)}{result.kind==="refused"&&<> {t("Refresh sessions before another action.")}</>}</p>}
      <ul className="account-sessions-list" aria-label={t("Session observations")}>{state.value?.items.map(row=><li key={row.sessionId}>
        <ObservedSession session={row}/>{!row.current&&sessionProof(state.value?.sessionContext)&&<button type="button" disabled={disabled||state.stale} onClick={()=>confirm(row)}>{t("Terminate session")}</button>}
      </li>)}</ul>
      {state.value&&sessionProof(state.value.sessionContext)&&state.value.items.some(row=>!row.current)&&<button type="button" disabled={disabled||state.stale} onClick={()=>confirm(null)}>{t("Terminate all other sessions")}</button>}
      {state.value&&!state.stale&&!state.value.items.some(row=>!row.current)&&<p>{t("Only the current session was returned.")}</p>}
      {confirmation&&<section className="session-confirmation" role="group" aria-label={t("Confirm session termination")}>
        <p>{t(confirmation.sessionId===null?"Terminate all other sessions?":"Terminate this session?")} {confirmation.sessionId!==null&&<strong dir="auto">{confirmation.device||t("Device name unavailable")}</strong>}</p>
        <p>{t(confirmation.sessionId===null?"The list may have changed. All actual other sessions will be terminated, including ones created since this list was read. The current session will stay.":"The current session will stay.")}</p>
        <div><button type="button" onClick={()=>setConfirmation(null)}>{t("Cancel")}</button><button type="button" disabled={disabled||state.stale} onClick={()=>void submit()}>{t("Confirm termination")}</button></div>
      </section>}
    </div><footer><button type="button" onClick={close}>{t("Close sessions")}</button><button type="button" disabled={disabled} onClick={()=>void controller?.read()}>{t("Refresh sessions")}</button></footer>
  </dialog>;
}
